//! Game-side SFX ports, third batch: the surface and contact sound pickers, the tuning and
//! parameter blocks a voice takes from the world's records, the emitter bookkeeping around the
//! 3DObjPos blocks and the octree, a sound system's message handler, and the record syncs that keep
//! a list of live voices in step with the world. Calls through the guest go through [`super::call`]
//! with the original's frame size (calls to ported functions that call out themselves included, so
//! their frames sit where the original's did). Frame locals a callee or a later read sees are kept
//! at the original's frame address (entry `sp` − frame + offset), bytes the original leaves unwritten
//! there included; vectors read through a frame assume it is 16-byte aligned.

use core::arch::x86_64::*;

use super::leaves::{self, ATTRIB_CACHE, NO_FIELD, ROOT, ZERO};
use super::{call, objects, sfx, sfx2, spatial};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// `*(0x83083C38)`: the game world; its audio frame records from `+0x2F070`.
const WORLD: u32 = 0x8308_3C38;
/// `*(0x830CFDDC)`: the game, its per-player keys at `+0x1BE78` (`(index + 0x37CF)×8`).
const GAME: u32 = 0x830C_FDDC;
/// `*(0x82FDE288)`: the game mode the tunings key on.
const MODE: u32 = 0x82FD_E288;
/// `*(0x830CFDBC)`: the audio framework (the bus root): `+8` its system, `+0xC` its class list.
const BUS_ROOT: u32 = 0x830C_FDBC;
/// The 3DObjPos angle blocks `sub_824AE6E0` measures.
const NEAR_BLOCK: u32 = 0x8309_A6D0;
const FAR_BLOCK: u32 = 0x8309_A650;
/// Rodata: 1.0, 3.6, 0.5, π/2, 4194304.0 (singles) and the double 0.0.
const ONE: u32 = 0x8231_A844;
const KMH: u32 = 0x822F_8628;
const QUARTER_TURN: u32 = 0x8216_3F98;
const DOUBLE_ZERO: u32 = 0x822F_8700;
/// The "unset" parameter word the mixer's parameter blocks carry.
const UNSET: u32 = 0x7FF7_FFF1;
/// The classes of `sub_82483768` (the per-player collections) and of the root's override.
const PLAYER_CLASS: u64 = 0xD3B2_C1F3_6DA3_B433;
const OVERRIDE_CLASS: u64 = 0x11A6_3187_8B23_9355;
/// `sub_828DEE58`: advance a clock and pass the step down a list (a port that calls out).
const ADVANCE_LISTED: u32 = 0x828D_EE58;

// ------------------------------------------------------------------------------ shared steps

/// Field `key` (element `index`) of the collection the Attrib cache's holder at `offset` points at.
fn cache_field(g: &Guest, game: &Game, offset: u32, key: u64, index: u32) -> Result<u32> {
    leaves::field_or_zero(g, game, g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(offset))?, key, index)
}

/// Virtual `slot` of `object` (`[[object]+slot]`): `object` in r3, `rest` from r4. Returns r3.
fn virtual_call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, object: u64, slot: u32, rest: &[u64], frame: u32) -> Result<u64> {
    let target = g.u32(g.u32(object as u32)?.wrapping_add(slot))?;
    let mut args = [object; 3];
    args[1..=rest.len()].copy_from_slice(rest);
    call(cpu, g, game, target, frame, &args[..=rest.len()])
}

/// The registered class tagged `tag` on the list from `link` (class = link − 0x20, tag at `+0x24`,
/// next at `+0`), or 0.
fn class_tagged(g: &Guest, mut link: u32, tag: u32) -> Result<u32> {
    while link != 0 {
        let class = link.wrapping_sub(0x20);
        let next = g.u32(link)?;
        if g.u32(class.wrapping_add(0x24))? == tag {
            return Ok(class);
        }
        link = next;
    }
    Ok(0)
}

/// The per-player collection for `index` (key at `[0x830CFDDC] + (index + 0x37CF)×8`, or
/// `0xD7EDBD36_2D7D2152` when 0), bound at `local` (`sub_82483768`).
fn player_collection(g: &mut Guest, game: &mut Game, index: u32, local: u32) -> Result<u32> {
    let mut key = g.u64(g.u32(GAME)?.wrapping_add(index.wrapping_add(0x37CF) << 3))?;
    if key == 0 {
        key = 0xD7ED_BD36_2D7D_2152;
    }
    leaves::bind(g, game, local, PLAYER_CLASS, key)?;
    g.u32(local)
}

/// The root's override: byte `+0x234` set, the `0x11A63187_8B239355` collection keyed by its
/// `+0x238` (referenced at `local`) with the byte field `0x373A7788_791235C9` (`sub_82484358`) set,
/// and the owner (`[object+0x1C]`) live (byte `+0x48`) with `+0x40` clear.
fn override_on(g: &mut Guest, game: &mut Game, object: u32, local: u32) -> Result<bool> {
    let root = g.u32(ROOT)?;
    if g.u8(root.wrapping_add(0x234))? == 0 {
        return Ok(false);
    }
    let key = g.u64(root.wrapping_add(0x238))?;
    let collection = leaves::collection_of(g, game, OVERRIDE_CLASS, key)?;
    leaves::instance_ref(g, local, collection)?;
    if g.u8(leaves::field_or_zero(g, game, local, 0x373A_7788_7912_35C9, 0)?)? == 0 {
        return Ok(false);
    }
    let owner = g.u32(object.wrapping_add(0x1C))?;
    Ok(g.u8(owner.wrapping_add(0x48))? != 0 && g.u32(owner.wrapping_add(0x40))? == 0)
}

/// `(i as i32) < (limit as i32)` the way the originals spell it (`subfc ; eqv ; srwi ; addze`).
fn below(i: u32, limit: u32) -> bool {
    (i as i32) < (limit as i32)
}

/// `vperm128 v,v,v` of the block at `src` by the control at `0x822FB8B0`: (x, z, x, x).
fn flatten(g: &Guest, src: u32) -> Result<[u8; 16]> {
    const CONTROL: u32 = 0x822F_B8B0;
    let mut out = [0u8; 16];
    for (i, byte) in (0u32..).zip(out.iter_mut()) {
        *byte = g.u8((src & !15).wrapping_add(u32::from(g.u8(CONTROL + i)? & 15)))?;
    }
    Ok(out)
}

/// `lvx128` then `stvx128`: the 16-byte block holding `src` into the block holding `dst`.
fn copy_block(g: &mut Guest, dst: u32, src: u32) -> Result<()> {
    let block = g.span(src & !15, 16)?.to_vec();
    g.set_span(dst & !15, &block)
}

/// A vector from sixteen guest bytes (element 0 is SSE lane 3, as `lvx128` loads it).
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn vector(b: [u8; 16]) -> __m128 {
    let w = |i: usize| i32::from_be_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]);
    _mm_castsi128_ps(_mm_set_epi32(w(0), w(1), w(2), w(3)))
}

/// `1/√s` lane by lane: `vrsqrtefp` refined twice by `x + (x·½)(1 − s·x²)`, no zero guard.
#[target_feature(enable = "sse4.1")]
pub(crate) unsafe fn rsqrt(s: __m128) -> __m128 {
    unsafe {
        let (one, half) = (_mm_set1_ps(1.0), _mm_set1_ps(0.5));
        let mut x = vmx::vrsqrtefp(s);
        for _ in 0..2 {
            let error = vmx::vnmsubfp(s, vmx::vmulfp(x, x), one);
            x = vmx::vmaddfp(vmx::vmulfp(x, half), error, x);
        }
        x
    }
}

/// The originals' vector length: `s · (1/√s)` lane by lane with [`rsqrt`], kept 0 where `s` is 0
/// (`vcmpeqfp` then `vsel`).
#[target_feature(enable = "sse4.1")]
pub(crate) unsafe fn length(s: __m128) -> __m128 {
    unsafe {
        let at_zero = _mm_castps_si128(vmx::vcmpeqfp(_mm_setzero_ps(), s));
        let length = _mm_castps_si128(vmx::vmulfp(s, rsqrt(s)));
        _mm_castsi128_ps(vmx::vsel(length, _mm_setzero_si128(), at_zero))
    }
}

// ------------------------------------------------------------------------------ leaf ports

/// `sub_824A7FA0(this)`: copy the two tuning records (`+0x1B8F8` and `+0x1B95C`, when set) into
/// their blocks at `+0x1B8A0` and `+0x1B904`: `+8`/`+0xC` its `+0x20`/`+0x24`, `+0` its count
/// `+0x1C` times the mode tuning ([`sfx::mode_tuning_a`] / [`sfx::mode_tuning_b`]) truncated, and
/// `+0x10..+0x18` its `+0x28..+0x30` (record read again after the tuning). Then, with a source at
/// `+0x1BAE0`, fill the three voice blocks at `+0x1B968`, `+0x1B9C8` and `+0x1BA28` from it (the
/// first word of the first from [`sfx2::flow_word`]).
pub(crate) fn sync_tunings(g: &mut Guest, game: &Game, this: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let tunings: [(u32, u32, fn(&Guest, &Game, u32) -> Result<f64>); 2] =
        [(0x1_B8F8, 0x1_B8A0, sfx::mode_tuning_a), (0x1_B95C, 0x1_B904, sfx::mode_tuning_b)];
    for (link, base, tuning) in tunings {
        let record = g.u32(at(link))?;
        if record == 0 {
            continue;
        }
        let block = |offset: u32| at(base + offset);
        g.set_u32(block(8), g.u32(record.wrapping_add(0x20))?)?;
        g.set_u32(block(0xC), g.u32(record.wrapping_add(0x24))?)?;
        let count = g.u32(record.wrapping_add(0x1C))?;
        let scale = tuning(g, game, this)?;
        let record = g.u32(at(link))?;
        g.set_u32(block(0), fp::fctiwz_low_word(fp::mul_single(scale, fp::word_to_single(count))))?;
        for k in 0..3 {
            g.set_u32(block(0x10 + 4 * k), g.u32(record.wrapping_add(0x28 + 4 * k))?)?;
        }
    }
    let source = g.u32(at(0x1_BAE0))?;
    if source == 0 {
        return Ok(());
    }
    let word = |g: &Guest, offset: u32| g.u32(source.wrapping_add(offset));
    g.set_u32(at(0x1_B9D0), 0)?;
    g.set_u32(at(0x1_B9D4), word(g, 0x58)?)?;
    let first = word(g, 0x1C)?;
    g.set_u32(at(0x1_B9D8), 0)?;
    g.set_u32(at(0x1_B9C8), first)?;
    g.set_u32(at(0x1_B9E0), 0)?;
    g.set_u32(at(0x1_B970), 0)?;
    g.set_u32(at(0x1_B9DC), 0x61A8)?;
    g.set_u32(at(0x1_B974), 0x1000)?;
    let flow = sfx2::flow_word(g, source)?;
    g.set_u32(at(0x1_B968), flow)?;
    g.set_u32(at(0x1_B978), 0)?;
    g.set_u32(at(0x1_B97C), 0x61A8)?;
    g.set_u32(at(0x1_B980), 0)?;
    g.set_u32(at(0x1_BA30), 0)?;
    g.set_u32(at(0x1_BA34), word(g, 0x58)?)?;
    g.set_u32(at(0x1_BA28), word(g, 0x50)?)?;
    g.set_u32(at(0x1_BA38), 0)?;
    g.set_u32(at(0x1_BA3C), 0x61A8)?;
    g.set_u32(at(0x1_BA40), 0)?;
    g.set_u32(at(0x1_BA90), 0)?;
    g.set_u32(at(0x1_BA94), word(g, 0x58)?)?;
    g.set_u32(at(0x1_BA88), word(g, 0x54)?)?;
    g.set_u32(at(0x1_BA98), 0)?;
    g.set_u32(at(0x1_BA9C), 0x61A8)?;
    g.set_u32(at(0x1_BAA0), 0)
}

/// `sub_824CFFA8` / `sub_824D0188()`: a random word between the low and high fields of the fixed
/// collection ([`objects::bind_fixed`], referenced at `sp - 0x90 + 0x50`): `low + draw % (high −
/// low)` with the original's `divwu ; mullw ; subf ; add` (all 64 bits kept), or 50 unless `high`
/// is above `low` (signed).
pub(crate) fn random_between(g: &mut Guest, game: &mut Game, low_key: u64, high_key: u64, sp: u32) -> Result<u64> {
    let local = sp.wrapping_sub(0x90).wrapping_add(0x50);
    for (offset, word) in [(0, 0), (4, NO_FIELD), (8, 0), (0xC, 0)] {
        g.set_u32(local.wrapping_add(offset), word)?;
    }
    objects::bind_fixed(g, game, local)?;
    let collection = g.u32(local)?;
    let low = g.u32(objects::field(g, game, collection, low_key)?)?;
    let high = g.u32(objects::field(g, game, collection, high_key)?)?;
    if high as i32 <= low as i32 {
        return Ok(0x32);
    }
    let draw = crate::grain::rng::next(g)?;
    let span = high.wrapping_sub(low);
    let product = (i64::from((draw / span) as i32) * i64::from(span as i32)) as u64;
    Ok(u64::from(draw).wrapping_sub(product).wrapping_add(u64::from(low)))
}

/// `sub_82976FF0(kind, x)`: a fade curve of `x` clamped to 0..=1 (NaN kept): kind 0 `1 − cos(x·π/2)`,
/// 1 its square, 3 `cos((x − 1)·π/2)`, 4 its square, any other `x`. The cosine is `sub_82473930`
/// ([`crate::grain::fss::cosine4`]) on a splat, element 0 read back.
pub(crate) fn fade_curve(g: &Guest, kind: u32, x: f64) -> Result<f64> {
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    let x = if x < zero {
        zero
    } else if x > one {
        one
    } else {
        x
    };
    let quarter = fp::load_single(g, QUARTER_TURN)?;
    let cosine = |angle: f64| -> Result<f64> {
        let lanes = crate::grain::fss::cosine4(g, [fp::single_to_bits(angle); 4])?;
        Ok(fp::single_from_bits(lanes[3]))
    };
    // `stfs ; lvlx128 ; vspltw128 ; stvx128 ; lfs`: the difference round-trips as a single.
    let fall = |angle: f64| -> Result<f64> { Ok(fp::single_from_bits(fp::single_to_bits(fp::sub_single(one, cosine(angle)?)))) };
    Ok(match kind {
        0 => fall(fp::mul_single(x, quarter))?,
        1 => {
            let v = fall(fp::mul_single(x, quarter))?;
            fp::mul_single(v, v)
        }
        3 => cosine(fp::mul_single(fp::sub_single(x, one), quarter))?,
        4 => {
            let v = cosine(fp::mul_single(fp::sub_single(x, one), quarter))?;
            fp::mul_single(v, v)
        }
        _ => x,
    })
}

/// `sub_828EA7F0(this, object)`: file `object` in the emitter octree of `[this+0x48]`: its box is
/// its centre (`+8..+0x10`) ± the largest of its three reaches (`+0x14..+0x1C`, a later one only
/// when larger), built in the original's frame (`sp - 0x90 + 0x60`, low corner then high); its
/// slot is popped from the free list at `+0x17B4` or else the counter at `+0x17B0`, and `object`
/// goes in at `+(slot + 0x10)×4` before [`spatial::insert`].
pub(crate) fn add_emitter(g: &mut Guest, this: u32, object: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    let mut reach = fp::load_single(g, at(0x14))?;
    for offset in [0x18, 0x1C] {
        let r = fp::load_single(g, at(offset))?;
        if r > reach {
            reach = r;
        }
    }
    let frame = sp.wrapping_sub(0x90);
    let bounds = frame.wrapping_add(0x60);
    for (lane, offset) in (0u32..).zip([8, 0xC, 0x10]) {
        let c = fp::load_single(g, at(offset))?;
        fp::store_single(g, bounds.wrapping_add(4 * lane), fp::sub_single(c, reach))?;
        fp::store_single(g, bounds.wrapping_add(0x10 + 4 * lane), fp::add_single(c, reach))?;
    }
    g.set_u32(bounds.wrapping_add(0xC), 0)?;
    g.set_u32(bounds.wrapping_add(0x1C), 0)?;
    let tree = g.u32(this.wrapping_add(0x48))?;
    let free = tree.wrapping_add(0x17B4);
    let (begin, end) = (g.u32(free)?, g.u32(free.wrapping_add(4))?);
    let count = (end.wrapping_sub(begin) as i32) >> 2;
    let slot = if count != 0 {
        let slot = g.u32(begin.wrapping_add((count << 2) as u32).wrapping_sub(4))?;
        g.set_u32(free.wrapping_add(4), end.wrapping_sub(4))?;
        slot
    } else {
        let slot = g.u32(tree.wrapping_add(0x17B0))?;
        g.set_u32(tree.wrapping_add(0x17B0), slot.wrapping_add(1))?;
        slot
    };
    g.set_u32(tree.wrapping_add(slot.wrapping_add(0x10) << 2), object)?;
    let octree = g.u32(tree.wrapping_add(0x10))?;
    spatial::insert(g, octree, slot, bounds, frame)
}

/// A cue's entry `[bank+0x28] + (id & 0xFF)×0x148` when its slot is below `[bank+0x2C]` (signed)
/// and its tag (`+0`) is `id`.
fn cue_entry(g: &Guest, bank: u32, id: u32) -> Result<Option<u32>> {
    let slot = id & 0xFF;
    if slot as i32 >= g.u32(bank.wrapping_add(0x2C))? as i32 {
        return Ok(None);
    }
    let entry = g.u32(bank.wrapping_add(0x28))?.wrapping_add(slot.wrapping_mul(0x148));
    Ok((g.u32(entry)? == id).then_some(entry))
}

/// `sub_82B328E8(this, message, data)`, messages 1 to 4 (0 and 5 are
/// [`crate::device::sndplayer_configure`]'s): 1 and 4 post `{0x82B33210, this}` and `{0x82B33238,
/// this, data[0..8], data[0xC]}` to the system's ring (`[this+8]`: base `+0x30`, offset `+0xCC`);
/// 2 and 3 answer queries into `data` (unset words 0x7FF7FFF1 beside each value).
pub(crate) fn system_message(g: &mut Guest, this: u32, message: u32, data: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let datum = |offset: u32| data.wrapping_add(offset);
    let system = g.u32(at(8))?;
    let reserve = |g: &mut Guest, size: u32| -> Result<u32> {
        let offset = g.u32(system.wrapping_add(0xCC))?;
        let record = g.u32(system.wrapping_add(0x30))?.wrapping_add(offset);
        g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(size))?;
        Ok(record)
    };
    match message {
        1 => {
            let record = reserve(g, 8)?;
            g.set_u32(record, 0x82B3_3210)?;
            g.set_u32(record.wrapping_add(4), this)
        }
        2 => {
            let value = fp::load_single(g, datum(4))?;
            let edge = fp::load_single(g, at(0x34))?;
            let on = value < edge || {
                let near = value == edge
                    || (!(value > fp::load_single(g, at(0x1C0))?) && value > fp::load_single(g, at(0x1C4))?);
                near && fp::load_double(g, at(0x40))? == fp::load_double(g, DOUBLE_ZERO)?
            };
            fp::store_single(g, datum(0xC), fp::load_single(g, if on { ONE } else { ZERO })?)?;
            g.set_u32(datum(8), UNSET)
        }
        3 => cue_state(g, this, data),
        4 => {
            let record = reserve(g, 0x18)?;
            g.set_u32(record, 0x82B3_3238)?;
            g.set_u32(record.wrapping_add(4), this)?;
            g.set_u64(record.wrapping_add(8), g.u64(datum(0))?)?;
            fp::store_single(g, record.wrapping_add(0x10), fp::load_single(g, datum(0xC))?)
        }
        _ => Ok(()),
    }
}

/// `sub_82B328E8`'s message 3: for the first of the `[+0x1D6]` (byte) cue slots (0x30 apart from
/// `this + [+0x1D0]` (half)) whose single `+0xC` equals `data+4` and whose state byte `+0x2E` is
/// neither 0 nor 4, the voice (`[+0x60] + i×0x50`) state byte `+0x49` answers: 0 sets `data+0x14`
/// to 1.0; 1 or 2 puts its position (`+0x18`, plus the cue's `+0x10` or its bank entry's `+0x138`)
/// at `data+0xC` and sets `data+0x14` to 1.0 while it plays. Each slot passed over zeroes the answer.
fn cue_state(g: &mut Guest, this: u32, data: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let datum = |offset: u32| data.wrapping_add(offset);
    let count = g.u8(at(0x1D6))?;
    let target = fp::load_single(g, datum(4))?;
    if count == 0 {
        return Ok(());
    }
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    let mut i = 0u32;
    loop {
        let slot = this.wrapping_add(u32::from(g.u16(at(0x1D0))?)).wrapping_add(i.wrapping_mul(0x30));
        if fp::load_single(g, slot.wrapping_add(0xC))? == target && !matches!(g.u8(slot.wrapping_add(0x2E))?, 0 | 4) {
            let voice = g.u32(at(0x60))?.wrapping_add(i.wrapping_mul(0x50));
            match g.u8(voice.wrapping_add(0x49))? {
                0 => {
                    g.set_u32(datum(0x10), UNSET)?;
                    fp::store_single(g, datum(0x14), one)?;
                    g.set_u32(datum(8), UNSET)?;
                    return fp::store_single(g, datum(0xC), zero);
                }
                1 | 2 => {
                    g.set_u32(datum(8), UNSET)?;
                    fp::store_single(g, datum(0xC), fp::word_to_single(g.u32(voice.wrapping_add(0x18))?))?;
                    fp::store_single(g, datum(0x14), zero)?;
                    g.set_u32(datum(0x10), UNSET)?;
                    let cue = g.u32(voice.wrapping_add(0x28))?;
                    let playing = |g: &mut Guest| -> Result<()> {
                        g.set_u32(datum(0x10), UNSET)?;
                        fp::store_single(g, datum(0x14), one)
                    };
                    if cue == 0 {
                        return playing(g);
                    }
                    let own = (g.u32(slot.wrapping_add(0x18))? as i32) >= 0
                        && fp::frsp(fp::fcfid(i64::from(i))) == fp::load_single(g, at(0x34))?;
                    let position = if own {
                        let offset = fp::word_to_single(g.u32(cue.wrapping_add(0x10))?);
                        fp::add_single(offset, fp::load_single(g, datum(0xC))?)
                    } else {
                        let id = g.u32(voice.wrapping_add(0x2C))?;
                        let offset = match cue_entry(g, g.u32(cue.wrapping_add(8))?, id)? {
                            Some(entry) if g.u32(entry.wrapping_add(4))? != 0 => g.u32(entry.wrapping_add(0x138))?,
                            _ => 0,
                        };
                        fp::add_single(fp::load_single(g, datum(0xC))?, fp::word_to_single(offset))
                    };
                    fp::store_single(g, datum(0xC), position)?;
                    g.set_u32(datum(8), UNSET)?;
                    let bank = g.u32(g.u32(voice.wrapping_add(0x28))?.wrapping_add(8))?;
                    if let Some(entry) = cue_entry(g, bank, g.u32(voice.wrapping_add(0x2C))?)? {
                        if g.u32(entry.wrapping_add(4))? as i32 == 3 {
                            return playing(g);
                        }
                    }
                    if g.u32(bank.wrapping_add(0x54))? as i32 == 2 {
                        return playing(g);
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
        fp::store_single(g, datum(0xC), zero)?;
        g.set_u32(datum(8), UNSET)?;
        g.set_u32(datum(0x10), UNSET)?;
        i += 1;
        fp::store_single(g, datum(0x14), zero)?;
        if i >= u32::from(g.u8(at(0x1D6))?) {
            return Ok(());
        }
    }
}

/// `sub_82497BF8(id, kind, surface)`: a word of sound `id`'s entry in the cache's `+0x40` table
/// ([`leaves::table_word`]): kind 0 `+0x30`, kind 2 `+0x40`, else by the surface's class
/// ([`sfx2::id_class`]; surface 0x8F counts as class 0): `+0x34`, `+0x38` (1) or `+0x3C`.
pub(crate) fn surface_table_word(g: &Guest, game: &Game, id: u32, kind: u32, surface: u32) -> Result<u32> {
    let offset = match kind as i32 {
        0 => 0x30,
        2 => 0x40,
        _ if surface as i32 == 0x8F => 0x34,
        _ => match sfx2::id_class(g, game, surface)? as i32 {
            0 => 0x34,
            1 => 0x38,
            _ => 0x3C,
        },
    };
    leaves::table_word(g, game, id, offset)
}

/// `sub_824BA3F0(object, a, b, kind_out, state_out)`: the contact sound. `*state_out` = the
/// contact state ([`sfx2::contact_state`]), kept for `a` above 2 or `b` below 2 (else 0), picks the
/// word of the cache's `+0x18` holder field (element `3a + b`) for states 0..=3; `*kind_out` is 0,
/// or 8 when the root's override is on ([`override_on`], referenced at `sp - 0xB0 + 0x50`), which
/// answers field `0x146DA30C_1BE8FBC5` (element `b`) instead.
#[allow(clippy::too_many_arguments)]
pub(crate) fn contact_sound(g: &mut Guest, game: &mut Game, object: u32, a: u32, b: u32, kind_out: u32, state_out: u32, sp: u32) -> Result<u32> {
    const KEYS: [u64; 4] = [0x5A93_802D_11B0_0173, 0xA0F8_6FEE_A9C2_412F, 0x797E_C345_0249_9EC3, 0xAB0D_9205_8B42_93A7];
    let state = sfx2::contact_state(g, game, object)?;
    g.set_u32(state_out, state)?;
    let state = if a as i32 > 2 || (b as i32) < 2 { state } else { 0 };
    g.set_u32(kind_out, 0)?;
    let mut word = 0;
    if let Some(&key) = KEYS.get(state as usize) {
        word = g.u32(cache_field(g, game, 0x18, key, a.wrapping_mul(3).wrapping_add(b))?)?;
    }
    if !override_on(g, game, object, sp.wrapping_sub(0xB0).wrapping_add(0x50))? {
        return Ok(word);
    }
    g.set_u32(kind_out, 8)?;
    g.u32(cache_field(g, game, 0x18, 0x146D_A30C_1BE8_FBC5, b)?)
}

/// `sub_824B9AD8(object, index, kind_out, flag_out)`: like [`contact_sound`] by element `index`:
/// states 0-1 read field `0x3C1E3B96_5A93594A` (`*flag_out` = 0), states 2-3 `0x84DFABF7_6D821DEC`
/// (`*flag_out` = 1); the override answers `0x056E4140_53859F6E`.
pub(crate) fn contact_sound_indexed(g: &mut Guest, game: &mut Game, object: u32, index: u32, kind_out: u32, flag_out: u32, sp: u32) -> Result<u32> {
    let state = sfx2::contact_state(g, game, object)?;
    g.set_u32(kind_out, 0)?;
    let mut word = 0;
    if state <= 3 {
        let (key, flag) = if state <= 1 { (0x3C1E_3B96_5A93_594A, 0) } else { (0x84DF_ABF7_6D82_1DEC, 1) };
        word = g.u32(cache_field(g, game, 0x18, key, index)?)?;
        g.set_u32(flag_out, flag)?;
    }
    if !override_on(g, game, object, sp.wrapping_sub(0xB0).wrapping_add(0x50))? {
        return Ok(word);
    }
    g.set_u32(kind_out, 8)?;
    g.u32(cache_field(g, game, 0x18, 0x056E_4140_5385_9F6E, index)?)
}

/// `sub_824C0350(this, alternate, kind_out)`: the speed sound, from the `0x923CCB46_EF5BF5BA`
/// collection keyed `0x109E63A9_F198B562` (referenced at `sp - 0xA0 + 0x50`): by the owner's
/// (`[+0x20]`) speed `+0xD0` × 3.6 against two thresholds, one of three words (the second set with
/// the low byte of `alternate`). The root's override ([`override_on`], at `sp - 0xA0 + 0x60`) sets
/// `*kind_out` = 8 and answers field `0x86E68FAC_CCA89F76` instead.
pub(crate) fn speed_sound(g: &mut Guest, game: &mut Game, this: u32, alternate: u32, kind_out: u32, sp: u32) -> Result<u32> {
    let frame = sp.wrapping_sub(0xA0);
    let speed = fp::mul_single(fp::load_single(g, g.u32(this.wrapping_add(0x20))?.wrapping_add(0xD0))?, fp::load_single(g, KMH)?);
    let collection = leaves::collection_of(g, game, 0x923C_CB46_EF5B_F5BA, 0x109E_63A9_F198_B562)?;
    let local = frame.wrapping_add(0x50);
    leaves::instance_ref(g, local, collection)?;
    if override_on(g, game, this, frame.wrapping_add(0x60))? {
        let collection = g.u32(local)?;
        g.set_u32(kind_out, 8)?;
        return g.u32(objects::field(g, game, collection, 0x86E6_8FAC_CCA8_9F76)?);
    }
    let alternate = alternate & 0xFF != 0;
    let collection = g.u32(local)?;
    let word = |g: &Guest, key: u64| -> Result<u32> { g.u32(objects::field(g, game, collection, key)?) };
    let single = |g: &Guest, key: u64| -> Result<f64> { fp::load_single(g, objects::field(g, game, collection, key)?) };
    let pick = |plain: u64, alternate_key: u64| if alternate { alternate_key } else { plain };
    let slow = word(g, pick(0x102F_3F03_B6B8_F544, 0xC8AD_6743_FE48_41F3))?;
    if speed > single(g, 0xF60C_C341_DB01_452A)? {
        return word(g, pick(0x72B9_F4DE_2D0A_DC07, 0x47CC_07A8_59D6_A8C5));
    }
    if speed > single(g, 0x61AE_1666_FE7D_F49D)? {
        return word(g, pick(0xF3C8_2D6F_8211_1158, 0x0F52_513C_0394_2C24));
    }
    Ok(slow)
}

/// `sub_824A9E48(index)`: the mode's (`[0x82FDE288]` 1, 2 or other) scale from player `index`'s
/// collection ([`player_collection`], referenced at `sp - 0x80 + 0x50`), 1.0 without one.
pub(crate) fn player_scale(g: &mut Guest, game: &mut Game, index: u32, sp: u32) -> Result<f64> {
    let collection = player_collection(g, game, index, sp.wrapping_sub(0x80).wrapping_add(0x50))?;
    if collection == 0 {
        return fp::load_single(g, ONE);
    }
    let key = match g.u32(MODE)? as i32 {
        1 => 0x4AF1_DF0A_644F_4694,
        2 => 0x2C70_5900_DE13_A594,
        _ => 0x2087_A329_0483_BB4F,
    };
    fp::load_single(g, objects::field(g, game, collection, key)?)
}

// ------------------------------------------------------------------------------ ports that call out

/// `sub_824AEB28(this)`: with a position (`+0x20`): clear `+0x38` and `0x83082924`; write the
/// listener's (`[0x830CFDD4]`) blocks flattened to (x, z, x, x) ([`flatten`]) into the 3DObjPos
/// angle blocks, near = facing (`+0x20`) at `+0` and the position (`+0`) less the facing scaled to
/// unit planar length (refined `vrsqrtefp`, unguarded) times `+0x70` at `+0x10`, far = `+0x60` and
/// `+0x40`; copy the listener's `+0` and (reloading the listener) `+0x40` to `+0x40` and `+0x50`;
/// then place the emitter (`sub_824AE6E0`).
pub(crate) fn listener_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    if g.u32(this.wrapping_add(0x20))? == 0 {
        return Ok(());
    }
    let me = cpu.r[3];
    g.set_u32(this.wrapping_add(0x38), 0)?;
    let listener = g.u32(sfx::LISTENER)?;
    let position = flatten(g, listener)?;
    g.set_span(NEAR_BLOCK + 0x10, &position)?;
    let facing = flatten(g, listener.wrapping_add(0x20))?;
    g.set_span(NEAR_BLOCK, &facing)?;
    let reach = g.u32(this.wrapping_add(0x70))?;
    g.set_u32(0x8308_2924, 0)?;
    unsafe {
        let (p, f) = (vector(position), vector(facing));
        let squares = vmx::vmulfp(f, f);
        let element = |i: i32| match i {
            0 => _mm_castsi128_ps(vmx::vspltw128::<{ vmx::SPLAT_W0 }>(_mm_castps_si128(squares))),
            _ => _mm_castsi128_ps(vmx::vspltw128::<{ vmx::SPLAT_W1 }>(_mm_castps_si128(squares))),
        };
        let unit = vmx::vmulfp(f, rsqrt(vmx::vaddfp(element(0), element(1))));
        let scaled = vmx::vmulfp(unit, _mm_castsi128_ps(_mm_set1_epi32(reach as i32)));
        vmx::stvx128_ps(g, NEAR_BLOCK + 0x10, vmx::vsubfp(p, scaled))?;
    }
    let far = flatten(g, listener.wrapping_add(0x40))?;
    g.set_span(FAR_BLOCK + 0x10, &far)?;
    let far = flatten(g, listener.wrapping_add(0x60))?;
    g.set_span(FAR_BLOCK, &far)?;
    copy_block(g, this.wrapping_add(0x40), listener)?;
    let listener = g.u32(sfx::LISTENER)?;
    copy_block(g, this.wrapping_add(0x50), listener.wrapping_add(0x40))?;
    call(cpu, g, game, 0x824A_E6E0, 0x90, &[me])?;
    Ok(())
}

/// `sub_824AEC70(this)`: the emitter's flags to its sound (`+0xC`, [`objects::tell`]). Without a
/// position (`+0x20`): ids 3, 1, 2, 0 get 0, -1.0, 0, -1.0 and id 15 its own value (sound's
/// virtual 0xC) with bit 0 cleared. With one: id 15 gets it with bit 0 set (all 64 bits of the
/// answer), id 11 the word `+0x38`, then `this`'s virtual 0x34(0) and, with a target at `+0x24`,
/// the approach tracking (`sub_824AEE60`).
pub(crate) fn emitter_flags(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let me = cpu.r[3];
    let flags = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game| -> Result<u64> {
        let sound = g.u32(this.wrapping_add(0xC))?;
        if sound == 0 {
            return Ok(0);
        }
        virtual_call(cpu, g, game, u64::from(sound), 0xC, &[0xF], FRAME)
    };
    if g.u32(this.wrapping_add(0x20))? == 0 {
        let minus_one = u64::from(g.u32(sfx::MINUS_ONE)?);
        for (id, value) in [(3, 0), (1, minus_one), (2, 0), (0, minus_one)] {
            objects::tell(cpu, g, game, this, id, value, FRAME)?;
        }
        let value = flags(cpu, g, game)?;
        return objects::tell(cpu, g, game, this, 0xF, value & 0xFFFF_FFFE, FRAME);
    }
    let value = flags(cpu, g, game)?;
    objects::tell(cpu, g, game, this, 0xF, value | 1, FRAME)?;
    let level = u64::from(g.u32(this.wrapping_add(0x38))?);
    objects::tell(cpu, g, game, this, 0xB, level, FRAME)?;
    virtual_call(cpu, g, game, me, 0x34, &[0], FRAME)?;
    if g.u32(this.wrapping_add(0x24))? != 0 {
        call(cpu, g, game, 0x824A_EE60, FRAME, &[me])?;
    }
    Ok(())
}

/// `sub_824DF468(this)`: ids 0-6 to the sound as 0 ([`objects::tell`]), then the id before the
/// surface group ([`sfx2::surface_group`], 1..=7) as 32767.
pub(crate) fn push_group(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    for id in 0..7 {
        objects::tell(cpu, g, game, this, id, 0, FRAME)?;
    }
    let group = sfx2::surface_group(g, this)?;
    if (1..=7).contains(&group) {
        objects::tell(cpu, g, game, this, u64::from(group - 1), 0x7FFF, FRAME)?;
    }
    Ok(())
}

/// `sub_824D20E8`'s and `sub_824D21D0`'s arguments by the surface's indexed word (0..=9).
pub(crate) const SURFACE_CALLS_A: ([u64; 10], u64) = ([0xD, 0xE, 0xF, 0x10, 0x11, 0x12, 0xC, 0x13, 0x14, 0x15], 0x14);
pub(crate) const SURFACE_CALLS_B: ([u64; 10], u64) = ([3, 4, 5, 6, 7, 8, 2, 9, 0xA, 0xB], 0xA);

/// The indexed word of `surface` ([`objects::indexed_word`] at the caller's `sp`), 8 from 0x8F up.
fn surface_word(g: &mut Guest, game: &mut Game, surface: u32, sp: u32) -> Result<u32> {
    if surface as i32 >= 0x8F {
        return Ok(8);
    }
    objects::indexed_word(g, game, surface, sp)
}

/// `sub_824D20E8` / `sub_824D21D0(this, surface)`: `this`'s virtual 0x3C with the table's argument
/// for the surface's indexed word (the fallback above 9); r3 is the virtual's.
pub(crate) fn surface_virtual(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, surface: u32, (table, fallback): ([u64; 10], u64)) -> Result<()> {
    const FRAME: u32 = 0x60;
    let me = cpu.r[3];
    let word = surface_word(g, game, surface, (cpu.r[1] as u32).wrapping_sub(FRAME))?;
    let arg = table.get(word as usize).copied().unwrap_or(fallback);
    virtual_call(cpu, g, game, me, 0x3C, &[arg], FRAME)?;
    Ok(())
}

/// `sub_824D22B8(this, surface)`: `this`'s virtual 0x38 with 0x16 when the surface's indexed word
/// is 9, else 1; r3 is the virtual's.
pub(crate) fn surface_virtual_flag(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, surface: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let me = cpu.r[3];
    let arg = if surface as i32 >= 0x8F {
        1
    } else if objects::indexed_word(g, game, surface, (cpu.r[1] as u32).wrapping_sub(FRAME))? as i32 == 9 {
        0x16
    } else {
        1
    };
    virtual_call(cpu, g, game, me, 0x38, &[arg], FRAME)?;
    Ok(())
}

/// `sub_82491108(manager, bus, configure)`: bus `bus`'s module word (`[[manager + (bus +
/// 0x10F)×4]]`), configuring the bus first (`sub_824916E8`) when the low byte of `configure` is
/// set; bus 8 is the framework's (`[[[0x830CFDBC]+0x2C]]`).
pub(crate) fn bus_module(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, manager: u32, bus: u32, configure: u32) -> Result<u32> {
    if bus as i32 == 8 {
        return g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0x2C))?);
    }
    if configure & 0xFF != 0 {
        let (r3, r4) = (cpu.r[3], cpu.r[4]);
        call(cpu, g, game, 0x8249_16E8, 0x70, &[r3, r4])?;
    }
    g.u32(g.u32(manager.wrapping_add(bus.wrapping_add(0x10F) << 2))?)
}

/// `sub_824CEAF0(this, index, a, b, x)`: open slot `index` (unless `+(index + 0x15)×4` is set),
/// inside the framework lock: build a five-module graph (`sub_82B48C48`, descriptors at
/// `sp - 0x150 + 0x60`) of the registered SnP1, Rch0, Rsp0, Gai0 and Sen0 classes, keep it at
/// `+(index + 0x15)×4` and its `+0x50` at `+(index + 0x12)×4`; configure the player (`[+0x50]`,
/// virtual 4 with id 5) from its class defaults (`sub_82B46260`) with `x`, `a`, `b` and the
/// fixed words; publish 0.0 / 1.0 to the pair (`sub_824CEE00`); configure the send (`[+0x60]`, id
/// 0) to the first bus `[[+0x40]]`. Both parameter blocks live in the original's frame.
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_pair(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u32, a: u32, b: u32, x: f64) -> Result<()> {
    const FRAME: u32 = 0x150;
    let slot = this.wrapping_add(index.wrapping_add(0x15) << 2);
    if g.u32(slot)? != 0 {
        return Ok(());
    }
    let (me, index_reg) = (cpu.r[3], cpu.r[4]);
    let frame = (cpu.r[1] as u32).wrapping_sub(FRAME);
    objects::lock(cpu, g, game, objects::ENTER, me, FRAME)?;
    let root = g.u32(BUS_ROOT)?;
    let head = g.u32(g.u32(root.wrapping_add(0xC))?)?;
    let mut classes = [0u32; 5];
    for (class, tag) in classes.iter_mut().zip([0x536E_5031, 0x5263_6830, 0x5273_7030, 0x4761_6930, 0x5365_6E30]) {
        *class = class_tagged(g, head, tag)?;
    }
    let [player, _, _, _, send] = classes;
    let descriptors = frame.wrapping_add(0x60);
    for (i, class) in (0u32..).zip(classes) {
        let at = descriptors.wrapping_add(12 * i);
        g.set_u32(at, 0)?;
        g.set_u32(at.wrapping_add(4), class)?;
        g.set_u8(at.wrapping_add(8), 1)?;
    }
    let system = u64::from(g.u32(root.wrapping_add(8))?);
    let graph = call(cpu, g, game, 0x82B4_8C48, FRAME, &[system, 1, 5, u64::from(descriptors)])? as u32;
    let pair = this.wrapping_add(index.wrapping_add(0x12) << 2);
    g.set_u32(slot, graph)?;
    g.set_u32(pair, graph.wrapping_add(0x50))?;
    let params = frame.wrapping_add(0xA0);
    crate::classes::class_defaults(g, player, 5, params)?;
    g.set_u64(params.wrapping_add(0x10), x.to_bits())?;
    g.set_u32(params.wrapping_add(0x24), a)?;
    g.set_u32(params.wrapping_add(0x2C), b)?;
    g.set_u32(params.wrapping_add(0x1C), 0)?;
    let one = fp::load_single(g, ONE)?;
    let zero_double = g.u64(DOUBLE_ZERO)?;
    fp::store_single(g, params.wrapping_add(0x3C), one)?;
    g.set_u64(params, zero_double)?;
    g.set_u32(params.wrapping_add(0x20), 0x7FF7_FFF4)?;
    g.set_u64(params.wrapping_add(8), zero_double)?;
    g.set_u32(params.wrapping_add(0x28), 0x7FF7_FFF4)?;
    g.set_u32(params.wrapping_add(0x38), UNSET)?;
    g.set_u32(params.wrapping_add(0x18), 0x7FF7_FFF3)?;
    let module = g.u32(g.u32(pair)?)?;
    virtual_call(cpu, g, game, u64::from(module), 4, &[5, u64::from(params)], FRAME)?;
    cpu.f[1] = fp::load_single(g, ZERO)?;
    cpu.f[2] = one;
    call(cpu, g, game, 0x824C_EE00, FRAME, &[me, index_reg])?;
    let sends = frame.wrapping_add(0x50);
    crate::classes::class_defaults(g, send, 0, sends)?;
    let bus = g.u32(g.u32(this.wrapping_add(0x40))?)?;
    let module = g.u32(g.u32(pair)?.wrapping_add(0x10))?;
    g.set_u32(sends, 0x7FF7_FFF4)?;
    g.set_u32(sends.wrapping_add(4), bus)?;
    // r4 is still the `li r4,0` before `sub_82B46260` (its port leaves the registers).
    let r3 = virtual_call(cpu, g, game, u64::from(module), 4, &[0, u64::from(sends)], FRAME)?;
    objects::lock(cpu, g, game, objects::LEAVE, r3, FRAME)
}

/// `sub_828EC208(this, x)`: configure the gain module (`[[this]+8]`, virtual 4 with id 0) from the
/// GaF0 class defaults (`sub_82B46260`, class found in the system's registry `sub_82481B08`) with
/// `x` at `+0xC`, then `x` to `+8` and 1 to `+0x14`. The block lives at `sp - 0x90 + 0x50`.
pub(crate) fn set_gain(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, x: f64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let system = u64::from(g.u32(0x8307_762C)?);
    let registry = call(cpu, g, game, 0x8248_1B08, FRAME, &[system])? as u32;
    let class = class_tagged(g, g.u32(registry)?, 0x4761_4630)?;
    let params = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    crate::classes::class_defaults(g, class, 0, params)?;
    fp::store_single(g, params.wrapping_add(0xC), x)?;
    for offset in [8, 0x10, 0x18] {
        g.set_u32(params.wrapping_add(offset), UNSET)?;
    }
    let one = fp::load_single(g, ONE)?;
    fp::store_single(g, params.wrapping_add(0x14), one)?;
    g.set_u64(params, g.u64(DOUBLE_ZERO)?)?;
    fp::store_single(g, params.wrapping_add(0x1C), one)?;
    let gain = g.u32(this)?;
    if gain != 0 {
        let module = g.u32(gain.wrapping_add(8))?;
        // r4 is still the `li r4,0` before `sub_82B46260`.
        virtual_call(cpu, g, game, u64::from(module), 4, &[0, u64::from(params)], FRAME)?;
    }
    fp::store_single(g, this.wrapping_add(8), x)?;
    g.set_u32(this.wrapping_add(0x14), 1)
}

/// `sub_824F4108(this, dt)`: pick up to five of the world's records (`[0x83083C38] + 0x2F070`:
/// count `+0xDC` to `this+0x24`, 0x60-byte records from `[+0xD8]`) into an id array in the
/// original's frame (`sp - 0xF0 + 0x80`): every flagged one (byte `+0x20`, unbounded as the
/// original's `stwu`), then the loudest (`+0x40`) other than the last flagged, then the farthest
/// from the origin (position `+0x10`, skipped at x = z = 0) other than those, then any left in
/// order. Live objects on the list at `+0x10` (byte `+0x34`, id `+0x44`) claim their id or are
/// retired (virtual 0x1C); each id left goes to virtual 0xC of `this`'s virtual 0xC(0), by
/// address. Then `dt` to `+0x214` and the list advances (`sub_828DEE58`).
pub(crate) fn sync_nearest(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let me = cpu.r[3];
    let ids = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x80);
    let id_at = |k: i32| ids.wrapping_add((k as u32) << 2);
    g.fill(ids, 0, 0x14)?;
    let world = g.u32(WORLD)?.wrapping_add(0x2_F070);
    let count = g.u32(world.wrapping_add(0xDC))?;
    g.set_u32(this.wrapping_add(0x24), count)?;
    let wanted = (count as i32).clamp(0, 5);
    let record = |g: &Guest, i: i32| -> Result<u32> { Ok(g.u32(world.wrapping_add(0xD8))?.wrapping_add((i as u32).wrapping_mul(0x60))) };
    let (mut taken, mut flagged) = (0i32, -1i32);
    if count as i32 > 0 {
        let mut at = g.u32(world.wrapping_add(0xD8))?;
        for i in 0..g.u32(this.wrapping_add(0x24))? {
            if at != 0 && g.u8(at.wrapping_add(0x20))? != 0 {
                g.set_u32(id_at(taken), g.u32(at)?)?;
                flagged = i as i32;
                taken += 1;
            }
            at = at.wrapping_add(0x60);
        }
    }
    let zero = fp::load_single(g, ZERO)?;
    let mut loudest = -1i32;
    if taken < wanted && count as i32 > 0 {
        let (mut top, mut pick) = (zero, 0u32);
        for i in 0..g.u32(this.wrapping_add(0x24))? as i32 {
            if i == flagged {
                continue;
            }
            let at = record(g, i)?;
            if at != 0 {
                let level = fp::load_single(g, at.wrapping_add(0x40))?;
                if level > top {
                    (top, loudest, pick) = (level, i, at);
                }
            }
        }
        if pick != 0 && loudest != -1 {
            g.set_u32(id_at(taken), g.u32(pick)?)?;
            taken += 1;
        }
    }
    let mut farthest = -1i32;
    if taken < wanted && count as i32 > 0 {
        let zero_bits = g.u32(ZERO)?;
        let bound = g.u32(this.wrapping_add(0x24))? as i32;
        let (mut top, mut pick, mut i) = (zero, 0u32, 0i32);
        loop {
            if i != flagged && i != loudest {
                let at = record(g, i)?;
                if at != 0 {
                    let block = at.wrapping_add(0x10) & !15;
                    let origin = sfx::equal_singles(g.u32(block)?, zero_bits) && sfx::equal_singles(g.u32(block + 8)?, zero_bits);
                    if !origin {
                        let length = unsafe { sfx::distance(vmx::lvx128_ps(g, block)?, _mm_setzero_ps()) };
                        let length = fp::single_from_bits(length);
                        if length > top {
                            (top, farthest, pick) = (length, i, at);
                        }
                    }
                }
            }
            i += 1;
            if i >= bound {
                break;
            }
        }
        if pick != 0 && farthest != -1 {
            g.set_u32(id_at(taken), g.u32(pick)?)?;
            taken += 1;
        }
    }
    let mut i = 0i32;
    while taken < wanted {
        if i != flagged && i != loudest && i != farthest {
            let at = record(g, i)?;
            if at != 0 {
                g.set_u32(id_at(taken), g.u32(at)?)?;
                taken += 1;
            }
        }
        i += 1;
    }
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? != 0 {
            let id = g.u32(node.wrapping_add(0x44))?;
            let mut claimed = false;
            for k in 0..wanted {
                if g.u32(id_at(k))? == id {
                    g.set_u32(id_at(k), 0)?;
                    claimed = true;
                    break;
                }
            }
            if !claimed {
                virtual_call(cpu, g, game, u64::from(node), 0x1C, &[], FRAME)?;
            }
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    if g.u32(this.wrapping_add(0x24))? as i32 > 0 {
        for k in 0..wanted {
            if g.u32(id_at(k))? != 0 {
                let spawner = virtual_call(cpu, g, game, me, 0xC, &[0], FRAME)?;
                if spawner as u32 != 0 {
                    virtual_call(cpu, g, game, spawner, 0xC, &[u64::from(id_at(k))], FRAME)?;
                }
            }
        }
    }
    fp::store_single(g, this.wrapping_add(0x214), dt)?;
    cpu.f[1] = dt;
    call(cpu, g, game, ADVANCE_LISTED, FRAME, &[me])?;
    Ok(())
}

/// `sub_824F2890(this, dt)`: sync the voices (the list at `+0x10`) with the world's voice records
/// (`[0x83083C38] + 0x2F070`: count `+0x3C` to `this+0x1C`, zeroed in root modes 0x12-0x14 or
/// unless the root's `+0x230` is 1; at most 15; 0x14-byte records from `[+0x38]`). Each record with
/// a nonzero `+0xC` and class bits (`& 0x3F80`) below 0x3400 is unpacked into a 0x60-byte entry in
/// the original's frame (`sp - 0x680 + 0x60`, entries pre-filled as the original's constructor
/// does, bytes `+0xB` and `+0x10..+0x13` left as the frame held them) with its player's
/// `0x02D9BFDA_94A8B35E` field (collection at `sp - 0x680 + 0x50`). Live voices (byte `+0x34`)
/// take their entry by id (`+0x40`) and its fields, or are retired (virtual 0x1C); each new entry
/// goes to virtual 0xC of `this`'s virtual 0xC(0), by address. Then the list advances.
pub(crate) fn sync_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x680;
    let me = cpu.r[3];
    let frame = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let entry = |j: u32| frame.wrapping_add(0x60).wrapping_add(j.wrapping_mul(0x60));
    let (zero_bits, one_bits) = (g.u32(ZERO)?, g.u32(ONE)?);
    for j in 0..15 {
        let e = entry(j);
        let at = |offset: u32| e.wrapping_add(offset);
        g.set_u32(at(0xC), zero_bits)?;
        g.set_u32(at(0), 0)?;
        g.set_u32(at(0x54), zero_bits)?;
        g.set_u8(at(4), 0)?;
        g.set_u32(at(0x58), one_bits)?;
        for offset in [6, 5, 7, 8, 9, 0xA] {
            g.set_u8(at(offset), 0)?;
        }
        g.set_u32(at(0x38), 0)?;
        g.set_u32(at(0x14), 0x68)?;
        for k in 0..8 {
            g.set_u32(at(0x18 + 4 * k), 0)?;
        }
        g.set_u32(at(0x3C), 0)?;
        g.set_u32(at(0x40), 0)?;
        g.set_u32(at(0x44), 1)?;
        g.set_u32(at(0x48), 0x44)?;
        g.set_u32(at(0x4C), 0x8F)?;
        g.set_u32(at(0x50), 0x8F)?;
        g.set_u32(at(0x5C), zero_bits)?;
    }
    let world = g.u32(WORLD)?.wrapping_add(0x2_F070);
    g.set_u32(this.wrapping_add(0x1C), g.u32(world.wrapping_add(0x3C))?)?;
    if matches!(g.u32(g.u32(ROOT)?.wrapping_add(0x37C))? as i32, 0x12..=0x14) {
        g.set_u32(this.wrapping_add(0x1C), 0)?;
    }
    if g.u32(g.u32(ROOT)?.wrapping_add(0x230))? as i32 != 1 {
        g.set_u32(this.wrapping_add(0x1C), 0)?;
    }
    let wanted = (g.u32(this.wrapping_add(0x1C))? as i32).clamp(0, 15) as u32;
    let limit = g.u32(cache_field(g, game, 0x2C, 0x5336_4DFA_09A4_99DD, 0)?)?;
    let threshold = fp::load_single(g, cache_field(g, game, 0x2C, 0x7F0F_FDF7_A905_77C6, 0)?)?;
    for j in 0..wanted {
        let record = g.u32(world.wrapping_add(0x38))?.wrapping_add(j.wrapping_mul(0x14));
        if record == 0 || g.u32(record.wrapping_add(0xC))? == 0 || g.u32(record)? & 0x3F80 >= 0x3400 {
            continue;
        }
        let e = entry(j);
        let at = |offset: u32| e.wrapping_add(offset);
        let bits = |g: &Guest, offset: u32| g.u32(record.wrapping_add(offset));
        g.set_u8(at(6), 1)?;
        g.set_u32(at(0), bits(g, 0xC)?)?;
        g.set_u32(at(0x48), bits(g, 0)? & 0x7F)?;
        let kind = (bits(g, 4)? >> 25) & 0x1F;
        g.set_u32(at(0x38), if kind < 0x12 && kind != 0 { 1 << (kind - 1) } else { 0 })?;
        g.set_u32(at(0x14), (bits(g, 0)? >> 7) & 0x7F)?;
        g.set_u8(at(9), (bits(g, 0)? >> 30) as u8 & 1)?;
        g.set_u8(at(0xA), (bits(g, 0)? >> 15) as u8 & 1)?;
        g.set_u32(at(0x50), (bits(g, 0)? >> 23) & 0x7F)?;
        g.set_u32(at(0x4C), u32::from(g.u16(record)?) & 0x7F)?;
        g.set_u32(at(0xC), bits(g, 0x10)?)?; // lfs ; stfs: a bit copy
        g.set_u8(at(0x10), (bits(g, 4)? >> 17) as u8 & 1)?;
        g.set_u8(at(7), (bits(g, 0)? >> 14) as u8 & 1)?;
        g.set_u8(at(4), u8::from(below(j, limit)))?;
        g.set_u8(at(5), u8::from(fp::load_single(g, record.wrapping_add(8))? < threshold))?;
        g.set_u32(at(0x54), bits(g, 8)?)?;
        let player = (bits(g, 4)? >> 18) & 0x7F;
        if player >= 0x68 {
            continue;
        }
        let collection = player_collection(g, game, player, frame.wrapping_add(0x50))?;
        g.set_u32(at(0x1C), g.u32(objects::field(g, game, collection, 0x02D9_BFDA_94A8_B35E)?)?)?;
    }
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? != 0 {
            let id = g.u32(node.wrapping_add(0x40))?;
            let mut found = None;
            for j in 0..wanted {
                if g.u32(entry(j))? == id {
                    found = Some(j);
                    break;
                }
            }
            match found {
                Some(j) => {
                    let e = entry(j);
                    let at = |offset: u32| e.wrapping_add(offset);
                    let to = |offset: u32| node.wrapping_add(offset);
                    let kind = g.u32(at(0x48))?;
                    g.set_u8(at(6), 0)?;
                    g.set_u32(to(0x88), kind)?;
                    for (from, into) in [(0x1C, 0x5C), (0x38, 0x78), (0x54, 0x94)] {
                        g.set_u32(to(into), g.u32(at(from))?)?;
                    }
                    for (from, into) in [(9, 0x49), (0xA, 0x4A)] {
                        g.set_u8(to(into), g.u8(at(from))?)?;
                    }
                    for (from, into) in [(0x50, 0x90), (0x4C, 0x8C), (0xC, 0x4C)] {
                        g.set_u32(to(into), g.u32(at(from))?)?;
                    }
                    for (from, into) in [(0x10, 0x50), (7, 0x47)] {
                        g.set_u8(to(into), g.u8(at(from))?)?;
                    }
                    g.set_u8(to(0x44), u8::from(below(j, limit)))?;
                    g.set_u8(to(0x45), u8::from(fp::load_single(g, at(0x54))? < threshold))?;
                }
                None => {
                    virtual_call(cpu, g, game, u64::from(node), 0x1C, &[], FRAME)?;
                }
            }
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    if g.u32(this.wrapping_add(0x1C))? as i32 > 0 {
        for j in 0..wanted {
            if g.u8(entry(j).wrapping_add(6))? != 0 {
                let spawner = virtual_call(cpu, g, game, me, 0xC, &[0], FRAME)?;
                if spawner as u32 != 0 {
                    virtual_call(cpu, g, game, spawner, 0xC, &[u64::from(entry(j))], FRAME)?;
                }
            }
        }
    }
    cpu.f[1] = dt;
    call(cpu, g, game, ADVANCE_LISTED, FRAME, &[me])?;
    Ok(())
}
