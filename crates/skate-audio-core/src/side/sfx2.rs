//! Game-side SFX ports, second batch, beside [`super::sfx`]: Attrib-keyed readers and binds, the
//! cooldown-table check, surface and id classifiers, and the objects that hand levels to their
//! listener (virtual 8 of `[+0xC]`), post parameters to a mixer system's command ring inside the
//! framework lock, or call through vtables. Calls through the guest go through [`super::call`] with
//! the original's frame size, and r3 is handed to a virtual lock as the original leaves it. Frame
//! scratch only the original reads back is not reproduced, except the counted references the binds
//! build below `sp` and the id array `sub_824F2460` passes by address; vectors read through a frame
//! assume it is 16-byte aligned, as every frame here is a multiple of 16.

use core::arch::x86_64::*;

use super::leaves::{self, ATTRIB_CACHE, NO_FIELD, ROOT, ZERO};
use super::{call, objects, sfx};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// `*(0x83083C38)`: the game world; its audio frame records from `+0x2F070`.
const WORLD: u32 = 0x8308_3C38;
/// `*(0x830CFDD4)`: the listener.
const LISTENER: u32 = 0x830C_FDD4;
/// `[[LOCK_OWNER]+8]`: the framework object whose `+0x54`/`+0x58` virtuals (or, when null, the
/// hosted enter/leave on its `+0x60`) bracket ring posts.
const LOCK_OWNER: u32 = 0x830C_FDBC;
const ENTER_CRITICAL: u32 = 0x82F9_CB44;
const LEAVE_CRITICAL: u32 = 0x82F9_CB54;
/// The ring commands: publish a parameter (`sub_82B463A8`) and release a module (`sub_82B49238`).
const PUBLISH: u32 = 0x82B4_63A8;
const RELEASE: u32 = 0x82B4_9238;
/// Rodata singles: 1.0, -1.0, 0.5, 0.7, 4.0, 3.6, 32767.0, 1/32767 and 0.001; and the double 0.3.
const ONE: u32 = 0x8231_A844;
const MINUS_ONE: u32 = 0x8216_DEE0;
const HALF: u32 = 0x8209_975C;
const SHARE: u32 = 0x8211_61AC;
const FOUR: u32 = 0x8225_7308;
const KMH: u32 = 0x822F_8628;
const TOP: u32 = 0x8217_47FC;
const PER_TOP: u32 = 0x822F_8898;
const THOUSANDTH: u32 = 0x8206_3A48;
const WEIGHT: u32 = 0x822F_8D58;
/// The classes bound by `sub_82482580` / `sub_824977C8`, `sub_824A1250` and `sub_8248CDC8`.
const INDEXED_CLASS: u64 = 0xD40C_B4C0_FFE4_5676;
const RANGE_CLASS: u64 = 0x39A2_DE02_3291_2CE5;
const SFX_CLASS: u64 = 0xF0CE_F367_088E_FFF8;

// ------------------------------------------------------------------------------ shared steps

/// An Attrib field of `collection` by `key`, element `index`, or the shared empty field.
fn field(g: &Guest, game: &Game, collection: u32, key: u64, index: u32) -> Result<u32> {
    if collection == 0 {
        return Ok(NO_FIELD);
    }
    let at = game.attrib.attribute(g, collection, key, index)?;
    Ok(if at == 0 { NO_FIELD } else { at })
}

/// The Attrib cache's holder at `offset` (`[[0x830CFDA4]+offset]`).
fn holder(g: &Guest, offset: u32) -> Result<u32> {
    g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(offset))
}

/// Virtual `slot` of `object` (`[[object]+slot]`): `object` in r3, `rest` from r4. Returns r3.
fn virtual_call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, object: u64, slot: u32, rest: &[u64], frame: u32) -> Result<u64> {
    let target = g.u32(g.u32(object as u32)?.wrapping_add(slot))?;
    let mut args = [object; 3];
    args[1..=rest.len()].copy_from_slice(rest);
    call(cpu, g, game, target, frame, &args[..=rest.len()])
}

/// Virtual 8 of the listener at `this+0xC` with `(listener, id, value)`, when there is one.
fn tell(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, id: u64, value: u64, frame: u32) -> Result<()> {
    let listener = g.u32(this.wrapping_add(0xC))?;
    if listener != 0 {
        virtual_call(cpu, g, game, u64::from(listener), 8, &[id, value], frame)?;
    }
    Ok(())
}

/// `fmuls ; fctiwz`, clamped to 0..=32767: a level as the listener takes it.
fn level_word(level: f64, scale: f64) -> u64 {
    (fp::fctiwz_low_word(fp::mul_single(level, scale)) as i32).clamp(0, 0x7FFF) as u64
}

/// The framework object whose lock brackets ring posts (`[[0x830CFDBC]+8]`).
fn framework(g: &Guest) -> Result<u32> {
    g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))
}

/// Enter `owner`'s lock: its virtual `+0x54` with `r3` (what the original has in r3 there), or the
/// hosted enter on `[owner+0x60]` when null. Returns r3 after.
fn enter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, owner: u32, r3: u64, frame: u32) -> Result<u64> {
    match g.u32(owner.wrapping_add(0x54))? {
        0 => {
            let section = g.u32(owner.wrapping_add(0x60))?;
            call(cpu, g, game, ENTER_CRITICAL, frame, &[u64::from(section)])
        }
        enter => call(cpu, g, game, enter, frame, &[r3]),
    }
}

/// Leave it: virtual `+0x58`, or the hosted leave.
fn leave(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, owner: u32, r3: u64, frame: u32) -> Result<u64> {
    match g.u32(owner.wrapping_add(0x58))? {
        0 => {
            let section = g.u32(owner.wrapping_add(0x60))?;
            call(cpu, g, game, LEAVE_CRITICAL, frame, &[u64::from(section)])
        }
        leave => call(cpu, g, game, leave, frame, &[r3]),
    }
}

/// Post `{PUBLISH, module, 0, value}` to the ring of the module's system (`[module+8]`: base
/// `+0x30`, offset `+0xCC`) and call the module's notifier (`+4`) with `(module, 0)` and `value` in
/// f1 when it has one. Returns r3 as the original leaves it: the notifier's result, else `module`.
fn publish(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, module: u32, value: f64, frame: u32) -> Result<u64> {
    let system = g.u32(module.wrapping_add(8))?;
    let offset = g.u32(system.wrapping_add(0xCC))?;
    let at = g.u32(system.wrapping_add(0x30))?.wrapping_add(offset);
    g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(0x10))?;
    fp::store_single(g, at.wrapping_add(0xC), value)?;
    g.set_u32(at, PUBLISH)?;
    g.set_u32(at.wrapping_add(4), module)?;
    g.set_u32(at.wrapping_add(8), 0)?;
    let notifier = g.u32(module.wrapping_add(4))?;
    if notifier == 0 {
        return Ok(u64::from(module));
    }
    cpu.f[1] = value;
    call(cpu, g, game, notifier, frame, &[u64::from(module), 0])
}

/// Post `{RELEASE, module}` to the ring of the module's system (`[module+0x10]`).
fn release(g: &mut Guest, module: u32) -> Result<()> {
    let system = g.u32(module.wrapping_add(0x10))?;
    let offset = g.u32(system.wrapping_add(0xCC))?;
    let at = g.u32(system.wrapping_add(0x30))?.wrapping_add(offset);
    g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(8))?;
    g.set_u32(at, RELEASE)?;
    g.set_u32(at.wrapping_add(4), module)
}

/// `stvx128` to the frame and `lfs` of its first word: guest element 0, widened by its bits.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn first(v: __m128) -> f64 {
    fp::single_from_bits(_mm_extract_ps::<3>(v) as u32)
}

/// A vector from guest elements 0..=3 (element 0 is SSE lane 3, as `lvx128` loads it).
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn vector(e: [u32; 4]) -> __m128 {
    _mm_castsi128_ps(_mm_set_epi32(e[0] as i32, e[1] as i32, e[2] as i32, e[3] as i32))
}

// ------------------------------------------------------------------------------ leaf ports

/// `sub_82482580(this, key)`: point the reference `this` at the `0xD40CB4C0_FFE45676` collection
/// keyed `key` ([`objects::assign_collection`]).
pub(crate) fn point_at(g: &mut Guest, game: &mut Game, this: u32, key: u64) -> Result<()> {
    let collection = leaves::collection_of(g, game, INDEXED_CLASS, key)?;
    objects::assign_collection(g, this, collection)
}

/// `sub_82493690`'s keys, by surface class 1..=7, for modes 1/3/5 with kind 2, those modes with
/// another kind, the other modes with kind 2, and the rest.
const SURFACE_KEYS: [[u64; 7]; 4] = [
    [
        0xF8DC_5242_ECDD_251E,
        0x2F15_A576_57F4_6419,
        0x64C5_D156_8CC2_30C7,
        0xB17D_B39A_B5D8_E2A9,
        0x2A48_57B6_917A_6DA5,
        0x0AE1_D8B3_B204_AD4F,
        0x84DC_3A5A_C20F_8BAB,
    ],
    [
        0xAB20_E146_838D_7C78,
        0x3BBE_87D4_AD06_3373,
        0x4C9E_A044_EBE2_FDF1,
        0xB7E9_3C9B_41D3_623E,
        0x04B9_1290_FBDC_9B0C,
        0x2EAB_3B3B_F179_220E,
        0x8782_6DD0_C10E_F899,
    ],
    [
        0x8555_FF5F_7BBC_9A91,
        0xC73B_4B7C_3E75_036A,
        0xBAA1_E01C_C885_DDB8,
        0xFED8_9B4D_0E22_EE7F,
        0xE327_E0FE_1D34_B2C9,
        0xBD7C_C72E_ED7A_1F8E,
        0x35B7_9DF4_BE6A_E58E,
    ],
    [
        0x834C_9CF1_9DCD_F2E9,
        0x26E8_5F53_65DC_A946,
        0x9B5C_C5F7_18BB_378C,
        0x8EFD_80E6_E75E_6030,
        0x8B4D_0DCD_88C6_9351,
        0xA41C_2767_8531_2BBC,
        0x0730_458A_1980_12BB,
    ],
];
/// Its flagged keys, for surface class 3 and 4, in the same order.
const FLAGGED_KEYS: [[u64; 2]; 4] = [
    [0x530A_7EFC_3304_6E1E, 0xA1EF_70EA_F73E_5EF7],
    [0x867E_209A_CD37_725B, 0xCE7A_E03E_0CCC_6177],
    [0xCA06_A591_0C60_AB99, 0x3ACF_F1FA_0DD4_2376],
    [0xB4B4_2D93_7519_4F70, 0x39A4_6D66_ECDC_F93F],
];

/// `sub_82493690(kind, surface, mode, flag, out)`: the word of the cache's `+0x5C` holder at a key
/// picked by `kind` (2 or not), `mode` (1, 3, 5 or not) and the surface's class (word `+0x18` of
/// its table entry, [`leaves::table_word`]). Unflagged, `*out` = 7 and class 1..=7 picks one of
/// seven keys; flagged, `*out` = 0 and class 3 or 4 one of two. Any other class is -1 (all 64 bits).
pub(crate) fn surface_word(g: &mut Guest, game: &Game, kind: u32, surface: u32, mode: u32, flag: u32, out: u32) -> Result<u64> {
    let class = leaves::table_word(g, game, surface, 0x18)?;
    let set = usize::from(!matches!(mode as i32, 1 | 3 | 5)) * 2 + usize::from(kind as i32 != 2);
    let key = if flag == 0 {
        g.set_u32(out, 7)?;
        match class.wrapping_sub(1) {
            i @ 0..=6 => SURFACE_KEYS[set][i as usize],
            _ => return Ok(u64::MAX),
        }
    } else {
        g.set_u32(out, 0)?;
        match class as i32 {
            3 => FLAGGED_KEYS[set][0],
            4 => FLAGGED_KEYS[set][1],
            _ => return Ok(u64::MAX),
        }
    };
    Ok(u64::from(g.u32(leaves::field_or_zero(g, game, holder(g, 0x5C)?, key, 0)?)?))
}

/// `sub_824BA390(object, alternate)`: the class of the surface under the owner (`[+0x20]`; its
/// `+0x274` when the low byte of `alternate` is set, else `+0x26C`), word `+0x14` of its table
/// entry; 0 for surfaces 0x8F and up and, with `alternate`, for class 1.
pub(crate) fn contact_class(g: &Guest, game: &Game, object: u32, alternate: u32) -> Result<u32> {
    let alternate = alternate & 0xFF != 0;
    let owner = g.u32(object.wrapping_add(0x20))?;
    let surface = g.u32(owner.wrapping_add(if alternate { 0x274 } else { 0x26C }))?;
    if surface as i32 >= 0x8F {
        return Ok(0);
    }
    let class = leaves::table_word(g, game, surface, 0x14)?;
    Ok(if alternate && class as i32 == 1 { 0 } else { class })
}

/// `sub_824BCBA0(this, kind, _, a, b, c, d, x)`: the impact ids for `kind` 0..=5 into `*a`, `*b`,
/// `*c`, and `*a`'s special surface ([`sfx::special_surface`]) into `*d`. Kind 0 leaves `*b`: `*a` =
/// 0x61, `*c` = 0x70 when the owner's (`[+0x20]`) byte `+0x251` is set, else 0x6E, and byte `+0x196`
/// is set when `x` is above field `0xFC2CACAA_802A674F` of the cache's `+0x2C` holder while
/// the owner's byte `+0x2A4` is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn impact_ids(g: &mut Guest, game: &Game, this: u32, kind: u32, a: u32, b: u32, c: u32, d: u32, x: f64) -> Result<()> {
    let (first, second, third) = match kind {
        0 => {
            g.set_u32(a, 0x61)?;
            let threshold = fp::load_single(g, leaves::field_or_zero(g, game, holder(g, 0x2C)?, 0xFC2C_ACAA_802A_674F, 0)?)?;
            if x > threshold && g.u8(g.u32(this.wrapping_add(0x20))?.wrapping_add(0x2A4))? != 0 {
                g.set_u8(this.wrapping_add(0x196), 1)?;
            }
            let owner = g.u32(this.wrapping_add(0x20))?;
            let id = g.u32(a)?;
            g.set_u32(c, if g.u8(owner.wrapping_add(0x251))? != 0 { 0x70 } else { 0x6E })?;
            return g.set_u32(d, sfx::special_surface(g, id)?);
        }
        1 => (0x62, 0x6D, 0x6E),
        2 | 3 => (0x64, 0x6B, 0x6F),
        4 | 5 => (0x63, 0x6C, 0x6F),
        _ => return Ok(()),
    };
    g.set_u32(a, first)?;
    g.set_u32(b, second)?;
    g.set_u32(c, third)?;
    g.set_u32(d, sfx::special_surface(g, first)?)
}

/// `sub_824BA310(object)`: 2 when the owner's (`[+0x20]`) surface `+0x26C`, below 0x8F, has a
/// nonzero word `+8` in its table entry, plus 1 when the owner may play ([`leaves::may_play`]).
pub(crate) fn contact_state(g: &Guest, game: &Game, object: u32) -> Result<u32> {
    let surface = g.u32(g.u32(object.wrapping_add(0x20))?.wrapping_add(0x26C))?;
    let word = if (surface as i32) < 0x8F { leaves::table_word(g, game, surface, 8)? } else { 0 };
    let sounding = if word == 0 { 0 } else { 2 };
    let playing = leaves::may_play(g, g.u32(object.wrapping_add(0x20))?)? != 0;
    Ok(sounding + u32::from(playing))
}

/// `sub_824977C8(index, mode)`: entry `index` of the table at `0x8302D6F0` (16-byte entries) keys a
/// `0xD40CB4C0_FFE45676` collection; its fields' word `+0x30` over 32767, or with `mode` above 1
/// its field `0x9D6068AB_16703650` over 32767. 0.0 for a negative index. The reference lives in
/// the original's frame (`sp - 0x90 + 0x50`).
pub(crate) fn indexed_level(g: &mut Guest, game: &mut Game, index: u32, mode: u32, sp: u32) -> Result<f64> {
    if (index as i32) < 0 {
        return fp::load_single(g, ZERO);
    }
    let key = g.u64(0x8302_D6F0u32.wrapping_add(index << 4))?;
    let local = sp.wrapping_sub(0x90).wrapping_add(0x50);
    for (offset, word) in [(0, 0), (4, NO_FIELD), (8, 0), (0xC, 0)] {
        g.set_u32(local.wrapping_add(offset), word)?;
    }
    let collection = leaves::collection_of(g, game, INDEXED_CLASS, key)?;
    objects::assign_collection(g, local, collection)?;
    let scale = fp::load_single(g, PER_TOP)?;
    let collection = g.u32(local)?;
    let level = fp::mul_single(fp::word_to_single(g.u32(g.u32(local.wrapping_add(4))?.wrapping_add(0x30))?), scale);
    if mode as i32 <= 1 {
        return Ok(level);
    }
    let word = g.u32(field(g, game, collection, 0x9D60_68AB_1670_3650, 0)?)?;
    Ok(fp::mul_single(fp::word_to_single(word), scale))
}

/// `sub_824A1980(_, key)`: a random point between the singles at `+4` and `+0xC` of the
/// `0x39A2DE02_32912CE5` collection keyed `key`: `low + (high - low) × (draw % 1000 × 0.001)`, fused
/// (the draw from `sub_82A8AF10`). The reference lives in the original's frame (`sp - 0x80 + 0x50`).
pub(crate) fn random_in_range(g: &mut Guest, game: &mut Game, key: u64, sp: u32) -> Result<f64> {
    let draw = crate::grain::rng::next(g)?;
    let fraction = fp::mul_single(fp::word_to_single(draw % 1000), fp::load_single(g, THOUSANDTH)?);
    let local = sp.wrapping_sub(0x80).wrapping_add(0x50);
    leaves::bind(g, game, local, RANGE_CLASS, key)?;
    let layout = g.u32(local.wrapping_add(4))?;
    let (low, high) = (fp::load_single(g, layout.wrapping_add(4))?, fp::load_single(g, layout.wrapping_add(0xC))?);
    Ok(fp::fmadd_single(fp::sub_single(high, low), fraction, low))
}

/// `sub_824A1728(_, key, index)`: the doubleword at `+8` of element `index` of field
/// `0x5CA06CA0_86D8F953` of the `0x39A2DE02_32912CE5` collection keyed `key` (of the empty field
/// when there is none). The reference lives in the original's frame (`sp - 0x80 + 0x50`).
pub(crate) fn range_word(g: &mut Guest, game: &mut Game, key: u64, index: u32, sp: u32) -> Result<u64> {
    let local = sp.wrapping_sub(0x80).wrapping_add(0x50);
    leaves::bind(g, game, local, RANGE_CLASS, key)?;
    let collection = g.u32(local)?;
    g.u64(field(g, game, collection, 0x5CA0_6CA0_86D8_F953, index)?.wrapping_add(8))
}

/// `sub_82489118(object)`: a random free one of five slots (bytes `+0x368..=+0x36C`, all freed
/// first when none is), marked used; its word from the table at `0x8302D490`.
pub(crate) fn pick_unused(g: &mut Guest, object: u32) -> Result<u32> {
    const TABLE: u32 = 0x8302_D490;
    let slots = object.wrapping_add(0x368);
    let mut free = 0u32;
    for i in 0..5 {
        if g.u8(slots.wrapping_add(i))? == 0 {
            free += 1;
        }
    }
    if free == 0 {
        g.fill(slots, 0, 5)?;
        free = 5;
    }
    let pick = crate::grain::rng::next(g)? % free;
    let mut seen = 0u32;
    for i in 0..5u32 {
        if g.u8(slots.wrapping_add(i))? == 0 {
            if seen == pick {
                g.set_u8(slots.wrapping_add(i), 1)?;
                return g.u32(TABLE.wrapping_add(i << 2));
            }
            seen += 1;
        }
    }
    g.u32(TABLE)
}

/// `sub_824A8C78`'s sorted id tables by kind: (table, last index, stride, base).
const TIMER_TABLES: [(u32, i32, u32, u32); 4] = [
    (0x8224_CB80, 0x48, 0x49, 0x4EDE),
    (0x8224_CCB8, 0x50, 0x51, 0x216),
    (0x8224_C9C8, 0x2C, 0x2D, 0x22FE),
    (0x8224_CA80, 0x3E, 0x3F, 0x3546),
];

/// The timer slot of `id` in `sub` for `kind` 0..=3: `sub × stride + base` plus `id`'s index in the
/// kind's sorted table (a signed binary search; 0 when absent).
fn timer_slot(g: &Guest, kind: u32, sub: u32, id: u32) -> Result<u32> {
    let (table, last, stride, base) = TIMER_TABLES[kind as usize];
    let (mut low, mut high, mut found) = (0i32, last, 0u32);
    while low <= high {
        let mid = (low + high) / 2;
        let entry = g.u32(table.wrapping_add((mid as u32) << 2))? as i32;
        if (id as i32) > entry {
            low = mid + 1;
        } else if (id as i32) < entry {
            high = mid - 1;
        } else {
            found = mid as u32;
            break;
        }
    }
    Ok(sub.wrapping_mul(stride).wrapping_add(found).wrapping_add(base))
}

/// `sub_824A8C78(object, kind, sub, id, gap, cooldown, list, count)`: 1 when enough time has passed
/// on the clock `[[+0x1C]+8]+8` (a double) since the single in `id`'s timer slot (at least `gap`),
/// since `sub`'s cooldown slot (at least `cooldown`, checked only when `cooldown` is above 0) and
/// since each listed id's slot (more than its single; 8-byte `{id, single}` records, ids 0, 0x126,
/// 0x207E, 0x81DD and 0x60B0 skipped). 0 for a kind above 3.
#[allow(clippy::too_many_arguments)]
pub(crate) fn timers_ready(g: &Guest, object: u32, kind: u32, sub: u32, id: u32, gap: f64, cooldown: f64, list: u32, count: u32) -> Result<u32> {
    if kind > 3 {
        return Ok(0);
    }
    let since = |g: &Guest, slot: u32| -> Result<f64> {
        let clock = g.u32(g.u32(object.wrapping_add(0x1C))?.wrapping_add(8))?;
        Ok(fp::load_double(g, clock.wrapping_add(8))? - fp::load_single(g, object.wrapping_add(slot << 2))?)
    };
    if since(g, timer_slot(g, kind, sub, id)?)? < gap {
        return Ok(0);
    }
    if cooldown > fp::load_single(g, ZERO)? {
        let slot = sub.wrapping_add([0x6DBE, 0x6C86, 0x6CEE, 0x6D56][kind as usize]);
        if since(g, slot)? < cooldown {
            return Ok(0);
        }
    }
    for i in 0..(count as i32).max(0) as u32 {
        let record = list.wrapping_add(i << 3);
        let listed = g.u32(record)?;
        if matches!(listed, 0 | 0x126 | 0x207E | 0x81DD | 0x60B0) {
            continue;
        }
        let limit = fp::load_single(g, record.wrapping_add(4))?;
        if !(since(g, timer_slot(g, kind, sub, listed)?)? > limit) {
            return Ok(0);
        }
    }
    Ok(1)
}

/// `sub_824F1A38(this)`: the first object on the list at `+0x10` (linked by `+4`) whose byte
/// `+0x34` is clear, or 0.
pub(crate) fn first_idle(g: &Guest, this: u32) -> Result<u32> {
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? == 0 {
            return Ok(node);
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    Ok(0)
}

/// `sub_824A1CF0(_, key)`: whether there is an SFX collection (class `0xF0CEF367_088EFFF8`) keyed
/// `key`. The reference lives in the original's frame (`sp - 0x70 + 0x50`).
pub(crate) fn sfx_exists(g: &mut Guest, game: &mut Game, key: u64, sp: u32) -> Result<u32> {
    let local = sp.wrapping_sub(0x70).wrapping_add(0x50);
    leaves::bind(g, game, local, SFX_CLASS, key)?;
    Ok(u32::from(g.u32(local)? != 0))
}

/// `sub_824DF390(object)`: the sound group of the current entry's kind (word `+0x30` of
/// `[object + [+0x1A4]×0xB8 + 0x20]`, 1..=24), 0 outside.
pub(crate) fn surface_group(g: &Guest, object: u32) -> Result<u32> {
    const GROUPS: [u8; 24] = [5, 5, 5, 5, 5, 1, 1, 1, 2, 3, 6, 6, 2, 2, 6, 6, 2, 2, 7, 7, 4, 6, 7, 7];
    let index = g.u32(object.wrapping_add(0x1A4))?;
    let entry = g.u32(object.wrapping_add(index.wrapping_mul(0xB8)).wrapping_add(0x20))?;
    let kind = g.u32(entry.wrapping_add(0x30))?.wrapping_sub(1);
    Ok(if kind > 0x17 { 0 } else { u32::from(GROUPS[kind as usize]) })
}

/// `sub_824E1868(this)`: the word for the game flow's class ([`sfx::flow_class`]): classes 0..=10
/// read `+0x24, +0x28, +0x2C, +0x30, +0x34, +0x20, +0x38, +0x3C, +0x44, +0x48, +0x4C`, others `+0x40`.
pub(crate) fn flow_word(g: &Guest, this: u32) -> Result<u32> {
    const OFFSETS: [u32; 11] = [0x24, 0x28, 0x2C, 0x30, 0x34, 0x20, 0x38, 0x3C, 0x44, 0x48, 0x4C];
    let fallback = g.u32(this.wrapping_add(0x40))?;
    match sfx::flow_class(g)? {
        class @ 0..=10 => g.u32(this.wrapping_add(OFFSETS[class as usize])),
        _ => Ok(fallback),
    }
}

/// `sub_82497910(id)`: the class of sound id `id`: fixed for 0x5F..=0x71 except 0x6E..=0x70, else
/// word `+0x1C` of its entry in the cache's `+0x40` table ([`leaves::table_word`]).
pub(crate) fn id_class(g: &Guest, game: &Game, id: u32) -> Result<u32> {
    // By `id - 0x5F`; `None` reads the table.
    const CLASSES: [Option<u32>; 19] = [
        Some(1),
        Some(2),
        Some(1),
        Some(0),
        Some(1),
        Some(1),
        Some(1),
        Some(1),
        Some(0),
        Some(1),
        Some(1),
        Some(1),
        Some(0),
        Some(0),
        Some(0),
        None,
        None,
        None,
        Some(1),
    ];
    match CLASSES.get(id.wrapping_sub(0x5F) as usize) {
        Some(&Some(class)) => Ok(class),
        _ => leaves::table_word(g, game, id, 0x1C),
    }
}

// ------------------------------------------------------------------------------ ports that call out

/// `sub_824EE720(this)`: hand the listener (`+0xC`, virtual 8) five levels, each 0 or 32767: with
/// the root's byte `+0x35B` set and the world record's (`[0x83083C38]+0x2F070`) single below 1.0,
/// ids 0/3 get 32767/0 when the root's byte `+0x35C` is set and `+0x1C` is clear, else
/// 0/32767 with `+0x1C` and `+0x1D` set; otherwise 0/0 and `+0x1C` cleared. `+0x1D` is cleared
/// unless the record's `[+8]` has flag 0x20 at `+0x94`; then id 4 is `+0x1D`, id 1 whether the
/// root's `+0x4AC` is 1, and id 2 whether its `+0x37C` is 0x1F with byte `+0x1DC` set.
pub(crate) fn push_state_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    const ON: u64 = 0x7FFF;
    let root = g.u32(ROOT)?;
    let record = g.u32(WORLD)?.wrapping_add(0x2_F070);
    if g.u8(root.wrapping_add(0x35B))? != 0 && fp::load_single(g, record)? < fp::load_single(g, ONE)? {
        if g.u8(root.wrapping_add(0x35C))? != 0 && g.u8(this.wrapping_add(0x1C))? == 0 {
            tell(cpu, g, game, this, 0, ON, FRAME)?;
            tell(cpu, g, game, this, 3, 0, FRAME)?;
        } else {
            tell(cpu, g, game, this, 0, 0, FRAME)?;
            tell(cpu, g, game, this, 3, ON, FRAME)?;
            g.set_u8(this.wrapping_add(0x1C), 1)?;
            g.set_u8(this.wrapping_add(0x1D), 1)?;
        }
    } else {
        tell(cpu, g, game, this, 0, 0, FRAME)?;
        tell(cpu, g, game, this, 3, 0, FRAME)?;
        g.set_u8(this.wrapping_add(0x1C), 0)?;
    }
    let state = g.u32(record.wrapping_add(8))?;
    if state == 0 || g.u32(state.wrapping_add(0x94))? & 0x20 == 0 {
        g.set_u8(this.wrapping_add(0x1D), 0)?;
    }
    let held = if g.u8(this.wrapping_add(0x1D))? != 0 { ON } else { 0 };
    tell(cpu, g, game, this, 4, held, FRAME)?;
    let single = if g.u32(g.u32(ROOT)?.wrapping_add(0x4AC))? as i32 == 1 { ON } else { 0 };
    tell(cpu, g, game, this, 1, single, FRAME)?;
    let root = g.u32(ROOT)?;
    // The original copies `root+0x1D4..0x1E4` to its frame and tests the byte from `+0x1DC`.
    let menu = if g.u32(root.wrapping_add(0x37C))? as i32 == 0x1F && g.u8(root.wrapping_add(0x1DC))? != 0 { ON } else { 0 };
    tell(cpu, g, game, this, 2, menu, FRAME)
}

/// `sub_824B2088(this, a, b)`: how much the listener faces (`[0x830CFDD4]+0x20`) the direction
/// `a`, into `+0x2A8` (stored after each step, as the original does): `d = 1 − (clamp(a·l, ±1) + 1)
/// × 0.5`, then `0.7d + 0.3·a.y·d + 0.3·|b·l|·d` (fused steps), clamped to 0..=1; ×32767 as level 3
/// to the listener (virtual 8 of `+0xC`). Dot products are `vmsum3fp128`; the `(0, 1, 0)` vector
/// is built in the original's frame from rodata 0.0 and 1.0.
pub(crate) fn facing_level(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, a: u32, b: u32) -> Result<()> {
    let level_at = this.wrapping_add(0x2A8);
    let single = |g: &Guest, at: u32| fp::load_single(g, at);
    let (zero, one, minus_one, half, share, top) = (single(g, ZERO)?, single(g, ONE)?, single(g, MINUS_ONE)?, single(g, HALF)?, single(g, SHARE)?, single(g, TOP)?);
    let weight = fp::load_double(g, WEIGHT)?;
    let ear = unsafe { vmx::lvx128_ps(g, g.u32(LISTENER)?.wrapping_add(0x20))? };
    let up = unsafe { vector([g.u32(ZERO)?, g.u32(ONE)?, g.u32(ZERO)?, 0]) };
    let dot = |g: &Guest, at: u32, with: __m128| -> Result<f64> { unsafe { Ok(first(vmx::vmsum3fp(vmx::lvx128_ps(g, at)?, with))) } };
    let toward = dot(g, a, ear)?;
    let toward = fp::fsel(fp::sub_single(minus_one, toward), minus_one, toward);
    let toward = fp::fsel(fp::sub_single(one, toward), toward, one);
    let facing = fp::nmsub_single(fp::add_single(toward, one), half, one);
    fp::store_single(g, level_at, facing)?;
    let level = fp::mul_single(facing, share);
    fp::store_single(g, level_at, level)?;
    let rise = fp::frsp(dot(g, a, up)? * weight);
    let level = fp::fmadd_single(rise, facing, level);
    fp::store_single(g, level_at, level)?;
    let side = fp::frsp(fp::abs_double(dot(g, b, ear)?) * weight);
    let level = fp::fmadd_single(side, facing, level);
    fp::store_single(g, level_at, level)?;
    let level = fp::fsel(fp::neg_double(level), zero, level);
    let level = fp::fsel(fp::sub_single(one, level), level, one);
    fp::store_single(g, level_at, level)?;
    tell(cpu, g, game, this, 3, level_word(level, top), 0x90)
}

/// `sub_82488278(this, current)`: the first item on the owner's (`[+0x1E8]`) ring at `+0x80`
/// (items at `+8`, keyed by the doubleword at `+0x18`) other than `current` whose state (owner's
/// virtual 0x18) is 5, if the owner's virtual 0x5C says yes for it (low byte); else 0.
pub(crate) fn other_playing(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, current: u32) -> Result<u32> {
    const FRAME: u32 = 0x90;
    let owner = g.u32(this.wrapping_add(0x1E8))?;
    if owner == 0 {
        return Ok(0);
    }
    let head = owner.wrapping_add(0x80);
    let mut node = g.u32(head)?;
    while node != head {
        let item = g.u32(node.wrapping_add(8))?;
        let key = g.u64(item.wrapping_add(0x18))?;
        let state = virtual_call(cpu, g, game, u64::from(owner), 0x18, &[key], FRAME)?;
        if state as u32 as i32 == 5 && current != item {
            let key = g.u64(item.wrapping_add(0x18))?;
            let yes = virtual_call(cpu, g, game, u64::from(owner), 0x5C, &[key], FRAME)?;
            return Ok(if yes as u8 != 0 { item } else { 0 });
        }
        node = g.u32(node)?;
    }
    Ok(0)
}

/// `sub_824CA738(this)`: the slope levels. Both `+0x5E4` and `+0x5E8` are zeroed; when the primary
/// truck's (`+0x5DC`) word `(+0x5DC + 0x14A)×4` is 1, the owner's (`[+0x24]`) slope `+0x2C8` over
/// its reference's (`+0xB8 + truck×16`) field `0x57A78D3B_E8D47BB3` (below 0) or
/// `0x8DD4C3FC_8DAF4059` (above 0), clamped to 0..=1, goes to the first or second. Both ×32767 go
/// to the listener as levels 2 and 3.
pub(crate) fn slope_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let truck = g.u32(this.wrapping_add(0x5DC))?;
    let zero = fp::load_single(g, ZERO)?;
    fp::store_single(g, this.wrapping_add(0x5E4), zero)?;
    fp::store_single(g, this.wrapping_add(0x5E8), zero)?;
    if g.u32(this.wrapping_add(truck.wrapping_add(0x14A) << 2))? as i32 == 1 {
        let slope = fp::load_single(g, g.u32(this.wrapping_add(0x24))?.wrapping_add(0x2C8))?;
        let side = if slope < zero {
            Some((0x5E4, 0x57A7_8D3B_E8D4_7BB3))
        } else if slope > zero {
            Some((0x5E8, 0x8DD4_C3FC_8DAF_4059))
        } else {
            None
        };
        if let Some((at, key)) = side {
            let reference = this.wrapping_add(truck << 4).wrapping_add(0xB8);
            let ratio = fp::div_single(slope, fp::load_single(g, leaves::field_or_zero(g, game, reference, key, 0)?)?);
            let one = fp::load_single(g, ONE)?;
            let ratio = fp::fsel(fp::neg_double(ratio), zero, ratio);
            fp::store_single(g, this.wrapping_add(at), fp::fsel(fp::sub_single(one, ratio), ratio, one))?;
        }
    }
    let top = fp::load_single(g, TOP)?;
    let level = level_word(fp::load_single(g, this.wrapping_add(0x5E4))?, top);
    tell(cpu, g, game, this, 2, level, FRAME)?;
    let level = level_word(fp::load_single(g, this.wrapping_add(0x5E8))?, top);
    tell(cpu, g, game, this, 3, level, FRAME)
}

/// `sub_824F2460(this, dt)`: every 4 s of the clock at `+0x20` (advanced by `dt`, single): the up
/// to 4 ids of the world's records (`[0x83083C38]+0x2F070`: count `+0x34`, stored to `+0x1C`; ids
/// at `+0xC` of 0x20-byte entries from `[+0x30]`) are matched against the busy objects on the list
/// at `+0x10` (byte `+0x34`, id `+0x40`): a matched id is dropped, an unmatched object gets virtual
/// 0x1C; each id left goes to virtual 0xC of the object `this`'s virtual 0xC (`(this, 0)`)
/// returns, by address. Then the list advances by `dt` ([`objects::advance_listed`]) and the byte
/// at `0x83082928` is cleared. The ids live in the original's frame (`sp - 0x90 + 0x50`).
pub(crate) fn sync_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let me = cpu.r[3];
    let elapsed = fp::add_single(dt, fp::load_single(g, this.wrapping_add(0x20))?);
    fp::store_single(g, this.wrapping_add(0x20), elapsed)?;
    if elapsed < fp::load_single(g, FOUR)? {
        return Ok(());
    }
    let ids = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.fill(ids, 0, 16)?;
    let records = g.u32(WORLD)?.wrapping_add(0x2_F070);
    let count = g.u32(records.wrapping_add(0x34))?;
    g.set_u32(this.wrapping_add(0x1C), count)?;
    let n = (count as i32).clamp(0, 4) as u32;
    let mut record = g.u32(records.wrapping_add(0x30))?;
    for i in 0..n {
        if record != 0 {
            let id = g.u32(record.wrapping_add(0xC))?;
            g.set_u32(ids.wrapping_add(i << 2), id)?;
        }
        record = record.wrapping_add(0x20);
    }
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? != 0 {
            let id = g.u32(node.wrapping_add(0x40))?;
            let mut matched = false;
            for i in 0..n {
                let slot = ids.wrapping_add(i << 2);
                if g.u32(slot)? == id {
                    g.set_u32(slot, 0)?;
                    matched = true;
                    break;
                }
            }
            if !matched {
                virtual_call(cpu, g, game, u64::from(node), 0x1C, &[], FRAME)?;
            }
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    if g.u32(this.wrapping_add(0x1C))? as i32 > 0 {
        for i in 0..n {
            let slot = ids.wrapping_add(i << 2);
            if g.u32(slot)? != 0 {
                let target = virtual_call(cpu, g, game, me, 0xC, &[0], FRAME)?;
                if target as u32 != 0 {
                    virtual_call(cpu, g, game, target, 0xC, &[u64::from(slot)], FRAME)?;
                }
            }
        }
    }
    // `bl sub_828DEE58` from inside this frame, `f1 = dt`.
    let sp = cpu.r[1];
    cpu.r[1] = sp.wrapping_sub(u64::from(FRAME));
    cpu.f[1] = dt;
    let advanced = objects::advance_listed(cpu, g, game, this, dt);
    cpu.r[1] = sp;
    advanced?;
    if g.u8(0x8308_2928)? != 0 {
        g.set_u8(0x8308_2928, 0)?;
    }
    Ok(())
}

/// `sub_82496138(this)`: inside the framework lock, publish the word `[+0x18]+0x38` over 32767 as
/// parameter 0 of the module `[[+0x168]+4]` ([`publish`]); nothing unless both pointers are set.
pub(crate) fn publish_level(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    if g.u32(this.wrapping_add(0x168))? == 0 || g.u32(this.wrapping_add(0x18))? == 0 {
        return Ok(());
    }
    let r3 = cpu.r[3];
    let owner = framework(g)?;
    enter(cpu, g, game, owner, r3, FRAME)?;
    let level = g.u32(g.u32(this.wrapping_add(0x18))?.wrapping_add(0x38))?;
    let module = g.u32(g.u32(this.wrapping_add(0x168))?.wrapping_add(4))?;
    let value = fp::mul_single(fp::word_to_single(level), fp::load_single(g, PER_TOP)?);
    let r3 = publish(cpu, g, game, module, value, FRAME)?;
    let owner = framework(g)?;
    leave(cpu, g, game, owner, r3, FRAME)?;
    Ok(())
}

/// `sub_824CAEC0(this)`: while `[+0x10]+0x48` is set, inside the framework lock: from the owner's
/// (`[+0x24]`) speed `+0xD0` × 3.6, the level `+0x5FC` scaled over `+0x5F0..+0x5F4` (0 below,
/// full at or above) and the share `+0x618` falling from 1 to `+0x608` over `+0x600..+0x604` (left
/// as it is below); a level that changed goes to `+0x614` and is published to the module `+0x10`
/// of each of the four entries at `+0x4A8` (0x18 apart) that is set ([`publish`]).
pub(crate) fn speed_publish(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x48))? == 0 {
        return Ok(());
    }
    let at = |offset: u32| this.wrapping_add(offset);
    let r3 = cpu.r[3];
    let owner = framework(g)?;
    let mut r3 = enter(cpu, g, game, owner, r3, FRAME)?;
    let speed = fp::mul_single(fp::load_single(g, g.u32(at(0x24))?.wrapping_add(0xD0))?, fp::load_single(g, KMH)?);
    let full = fp::load_single(g, at(0x5F4))?;
    let mut level = fp::load_single(g, ZERO)?;
    if !(speed < full) {
        level = fp::load_single(g, at(0x5FC))?;
    } else {
        let start = fp::load_single(g, at(0x5F0))?;
        if !(speed < start) {
            let ratio = fp::div_single(fp::sub_single(speed, start), fp::sub_single(full, start));
            level = fp::mul_single(ratio, fp::load_single(g, at(0x5FC))?);
        }
    }
    let high = fp::load_single(g, at(0x604))?;
    if !(speed < high) {
        fp::store_single(g, at(0x618), fp::load_single(g, at(0x608))?)?;
    } else {
        let low = fp::load_single(g, at(0x600))?;
        if !(speed < low) {
            let span = fp::div_single(fp::sub_single(speed, low), fp::sub_single(high, low));
            let one = fp::load_single(g, ONE)?;
            let drop = fp::sub_single(one, fp::load_single(g, at(0x608))?);
            fp::store_single(g, at(0x618), fp::nmsub_single(span, drop, one))?;
        }
    }
    if level != fp::load_single(g, at(0x614))? {
        fp::store_single(g, at(0x614), level)?;
        for k in 0..4 {
            let entry = g.u32(at(0x4A8 + 0x18 * k))?;
            if entry != 0 {
                let module = g.u32(entry.wrapping_add(0x10))?;
                let value = fp::load_single(g, at(0x614))?;
                r3 = publish(cpu, g, game, module, value, FRAME)?;
            }
        }
    }
    let owner = framework(g)?;
    leave(cpu, g, game, owner, r3, FRAME)?;
    Ok(())
}

/// `sub_824C0AB8(this)`: zero `+0x1CC..+0x1D8` while the world's `[+0x2FCB4]+0x10` byte is clear,
/// then `+0x1D0 / +0x150` × 32767, clamped to 0..=32767, as level 9 to the listener.
pub(crate) fn push_ratio(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let zero = fp::load_single(g, ZERO)?;
    let active = g.u32(g.u32(WORLD)?.wrapping_add(0x2_FCB4))?;
    if g.u8(active.wrapping_add(0x10))? == 0 {
        for offset in [0x1CC, 0x1D0, 0x1D4] {
            fp::store_single(g, at(offset), zero)?;
        }
        g.set_u32(at(0x1D8), 0)?;
    }
    let top = fp::load_single(g, TOP)?;
    let ratio = fp::mul_single(fp::div_single(fp::load_single(g, at(0x1D0))?, fp::load_single(g, at(0x150))?), top);
    let ratio = fp::fsel(fp::neg_double(ratio), zero, ratio);
    let ratio = fp::fsel(fp::sub_single(top, ratio), ratio, top);
    let level = (fp::fctiwz_low_word(ratio) as i32).clamp(0, 0x7FFF) as u64;
    tell(cpu, g, game, this, 9, level, 0x60)
}

/// `sub_824D1E00(this)`: levels 0 and 1 to the listener as 0; then, while the owner's
/// (`[+0x20]`) byte `+0x34` is set and `+0x28` or `+0x48` is, level 0 as 32767 and level 1 by the
/// kind picked from the pair `[+0x24]+8`/`+0xC` (the other one when either is 3, else the larger):
/// 20000 for 1, 32767 for 2, else 10000.
pub(crate) fn push_grind(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    tell(cpu, g, game, this, 0, 0, FRAME)?;
    tell(cpu, g, game, this, 1, 0, FRAME)?;
    if g.u8(g.u32(this.wrapping_add(0x20))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    if g.u32(this.wrapping_add(0x28))? == 0 && g.u32(this.wrapping_add(0x48))? == 0 {
        return Ok(());
    }
    tell(cpu, g, game, this, 0, 0x7FFF, FRAME)?;
    let pair = g.u32(this.wrapping_add(0x24))?;
    let first = g.u32(pair.wrapping_add(8))?;
    let kind = if first as i32 == 3 {
        g.u32(pair.wrapping_add(0xC))?
    } else {
        let second = g.u32(pair.wrapping_add(0xC))?;
        let pair = g.u32(this.wrapping_add(0x24))?;
        if second as i32 == 3 || g.u32(pair.wrapping_add(8))? as i32 > g.u32(pair.wrapping_add(0xC))? as i32 { first } else { second }
    };
    let level = match kind as i32 {
        1 => 20000,
        2 => 0x7FFF,
        _ => 10000,
    };
    tell(cpu, g, game, this, 1, level, FRAME)
}

/// `sub_824CEE00(this, index, a, b)`: when slot `+(index + 0x15)×4` is set, inside the framework
/// lock, publish `a` to the module `+0xC` and `b` to the module `+8` of the pair at
/// `[+(index + 0x12)×4]` ([`publish`]).
pub(crate) fn publish_pair(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u32, a: f64, b: f64) -> Result<()> {
    const FRAME: u32 = 0x90;
    if g.u32(this.wrapping_add(index.wrapping_add(0x15) << 2))? == 0 {
        return Ok(());
    }
    let r3 = cpu.r[3];
    let owner = framework(g)?;
    enter(cpu, g, game, owner, r3, FRAME)?;
    let pair = this.wrapping_add(index.wrapping_add(0x12) << 2);
    let module = g.u32(g.u32(pair)?.wrapping_add(0xC))?;
    publish(cpu, g, game, module, a, FRAME)?;
    let module = g.u32(g.u32(pair)?.wrapping_add(8))?;
    let r3 = publish(cpu, g, game, module, b, FRAME)?;
    let owner = framework(g)?;
    leave(cpu, g, game, owner, r3, FRAME)?;
    Ok(())
}

/// `sub_824BEA80(this, a, b, kind)`: `this`'s (r3, as the caller left it) virtual 0x3C of 3,
/// scaled by element `3a + b` of the cache's `+0x18` holder field for `kind` 0..=3 (1.0 for another
/// kind), truncated.
pub(crate) fn scaled_count(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, a: u32, b: u32, kind: u32) -> Result<u32> {
    const KEYS: [u64; 4] = [0xCEA5_AFA8_BA17_0B07, 0x951A_D537_1803_0327, 0x068C_8C5E_BEC1_B45F, 0x6823_F491_0A18_82AD];
    let me = cpu.r[3];
    let count = virtual_call(cpu, g, game, me, 0x3C, &[3], 0x80)?;
    let scale = match KEYS.get(kind as usize) {
        Some(&key) => fp::load_single(g, leaves::field_or_zero(g, game, holder(g, 0x18)?, key, a.wrapping_mul(3).wrapping_add(b))?)?,
        None => fp::load_single(g, ONE)?,
    };
    Ok(fp::fctiwz_low_word(fp::mul_single(fp::word_to_single(count as u32), scale)))
}

/// `sub_824C1DF8(this, wheel, flag, transition)`: a wheel's contact entry `[+(wheel + 0xD)×4]`:
/// `+0x28` whether the low byte of `flag` is set, `+0x20` 2 when the wheel's toggle (byte `+0x44 +
/// wheel`) was clear else 1, the toggle flipped, `+0x2C` its seams ([`sfx::wheel_seams`], 0..=8)
/// and `+0x30` whether the owner may play ([`leaves::may_play`]); then level 0 as 32767 to the
/// listener.
pub(crate) fn wheel_contact(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, wheel: u32, flag: u32, transition: u32) -> Result<()> {
    let entry = this.wrapping_add(wheel.wrapping_add(0xD) << 2);
    let toggle = this.wrapping_add(wheel).wrapping_add(0x44);
    g.set_u32(g.u32(entry)?.wrapping_add(0x28), u32::from(flag & 0xFF != 0))?;
    let was_clear = g.u8(toggle)? == 0;
    g.set_u32(g.u32(entry)?.wrapping_add(0x20), u32::from(was_clear) + 1)?;
    let clear = g.u8(toggle)? == 0;
    g.set_u8(toggle, u8::from(clear))?;
    let seams = sfx::wheel_seams(g, game, this, wheel, transition)?;
    let playing = leaves::may_play(g, g.u32(this.wrapping_add(0x20))?)?;
    g.set_u32(g.u32(entry)?.wrapping_add(0x2C), (seams as i32).clamp(0, 8) as u32)?;
    g.set_u32(g.u32(entry)?.wrapping_add(0x30), (playing as i32).clamp(0, 1) as u32)?;
    tell(cpu, g, game, this, 0, 0x7FFF, 0x70)
}

/// `sub_824C4D50(this)`: inside the framework lock, release the modules at `+4`, `+0xC` and
/// `+0x14` ([`release`]); then zero `+0..+0x18`.
pub(crate) fn release_three(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let r3 = cpu.r[3];
    let owner = framework(g)?;
    let r3 = enter(cpu, g, game, owner, r3, FRAME)?;
    for offset in [4, 0xC, 0x14] {
        let module = g.u32(this.wrapping_add(offset))?;
        if module != 0 {
            release(g, module)?;
        }
    }
    let owner = framework(g)?;
    leave(cpu, g, game, owner, r3, FRAME)?;
    g.fill(this, 0, 0x18)
}

/// `sub_824F1818(this)`: the first idle object on the list at `+0x10` ([`first_idle`]), else the
/// one with the lowest `+0x40` (unsigned, below 0xFFFFFFFF), stopped through its virtual 0x1C; 0
/// when there is neither.
pub(crate) fn claim_idle(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<u32> {
    let idle = first_idle(g, this)?;
    if idle != 0 {
        return Ok(idle);
    }
    let (mut oldest, mut stamp) = (0u32, u32::MAX);
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        let at = g.u32(node.wrapping_add(0x40))?;
        if at < stamp {
            stamp = at;
            oldest = node;
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    if oldest == 0 {
        return Ok(0);
    }
    virtual_call(cpu, g, game, u64::from(oldest), 0x1C, &[], 0x60)?;
    Ok(oldest)
}

/// `sub_82481B08(system)`: the system's shared block at `+0x38`, made on first use inside the
/// system's own lock (`+0x54`/`+0x58`/`+0x60`): virtual 4 of the allocator `[0x8307762C]`'s heap
/// (`+0x24`) with `(0x14, 0, 0, 0x10, 0)`, its words `+0..+0xC` zeroed and the allocator at `+0x10`.
pub(crate) fn shared_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, system: u32) -> Result<u32> {
    const FRAME: u32 = 0x70;
    let slot = system.wrapping_add(0x38);
    if g.u32(slot)? != 0 {
        return g.u32(slot);
    }
    let r3 = cpu.r[3];
    enter(cpu, g, game, system, r3, FRAME)?;
    let allocator = g.u32(0x8307_762C)?;
    let heap = g.u32(allocator.wrapping_add(0x24))?;
    let target = g.u32(g.u32(heap)?.wrapping_add(4))?;
    let block = call(cpu, g, game, target, FRAME, &[u64::from(heap), 0x14, 0, 0, 0x10, 0])?;
    let at = block as u32;
    if at != 0 {
        g.set_u32(at, 0)?;
        g.set_u32(at.wrapping_add(4), 0)?;
        g.set_u32(at.wrapping_add(8), 0)?;
        g.set_u32(at.wrapping_add(0x10), allocator)?;
        g.set_u32(at.wrapping_add(0xC), 0)?;
    }
    g.set_u32(slot, at)?;
    leave(cpu, g, game, system, block, FRAME)?;
    g.u32(slot)
}

/// `sub_82489058(this)`: inside the framework lock, release the module at `+0` ([`release`]) and
/// clear it.
pub(crate) fn release_first(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let r3 = cpu.r[3];
    let owner = framework(g)?;
    let r3 = enter(cpu, g, game, owner, r3, FRAME)?;
    let module = g.u32(this)?;
    if module != 0 {
        release(g, module)?;
        g.set_u32(this, 0)?;
    }
    let owner = framework(g)?;
    leave(cpu, g, game, owner, r3, FRAME)?;
    Ok(())
}

/// `sub_824CEF60(this, index)`: when slot `+(index + 0x15)×4` is set, release its module inside the
/// framework lock ([`release`]) and clear the slot.
pub(crate) fn release_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let slot = this.wrapping_add(index.wrapping_add(0x15) << 2);
    if g.u32(slot)? == 0 {
        return Ok(());
    }
    let r3 = cpu.r[3];
    let owner = framework(g)?;
    let r3 = enter(cpu, g, game, owner, r3, FRAME)?;
    let module = g.u32(slot)?;
    release(g, module)?;
    let owner = framework(g)?;
    leave(cpu, g, game, owner, r3, FRAME)?;
    g.set_u32(slot, 0)
}

/// `sub_824B6D50(this)`: flag `[[+0xC]+0xC]+0x3C` when both are set, zero the vectors at `+0x50`,
/// `+0x40` and `+0x30` (rodata 0.0 in elements 0-2, a zero word in 3, through the frame), and when
/// there is a target at `+0x1C` call its virtuals 0x38, 0x3C and 0x40 with `this + 0x30`, `+0x40`
/// and `+0x50`.
pub(crate) fn reset_vectors(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let me = cpu.r[3];
    let child = g.u32(this.wrapping_add(0xC))?;
    if child != 0 {
        let grandchild = g.u32(child.wrapping_add(0xC))?;
        if grandchild != 0 {
            g.set_u32(grandchild.wrapping_add(0x3C), 1)?;
        }
    }
    let zero = g.u32(ZERO)?.to_be_bytes();
    let mut block = [0u8; 16];
    for word in block.chunks_exact_mut(4).take(3) {
        word.copy_from_slice(&zero);
    }
    for offset in [0x50, 0x40, 0x30] {
        g.set_span(this.wrapping_add(offset) & !15, &block)?;
    }
    if g.u32(this.wrapping_add(0x1C))? == 0 {
        return Ok(());
    }
    for (slot, offset) in [(0x38, 0x30), (0x3C, 0x40), (0x40, 0x50)] {
        let target = g.u32(this.wrapping_add(0x1C))?;
        virtual_call(cpu, g, game, u64::from(target), slot, &[me.wrapping_add(offset)], FRAME)?;
    }
    Ok(())
}

/// `sub_824F2238(this, record)`: the first idle object on the list at `+0x10` ([`first_idle`]),
/// else, when `record` has bit 31 of `+0x98`, the list's first object stopped through its virtual
/// 0x1C; else 0.
pub(crate) fn idle_or_steal(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, record: u32) -> Result<u32> {
    let idle = first_idle(g, this)?;
    if idle != 0 {
        return Ok(idle);
    }
    let head = g.u32(this.wrapping_add(0x10))?;
    if record == 0 || g.u32(record.wrapping_add(0x98))? & 0x8000_0000 == 0 || head == 0 {
        return Ok(0);
    }
    virtual_call(cpu, g, game, u64::from(head), 0x1C, &[], 0x60)?;
    Ok(head)
}
