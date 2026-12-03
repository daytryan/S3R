//! Game-side audio ports, ninth batch: the six wheels' impact collisions, the state-driven parameter
//! blocks at `+0x24`/`+0x28`, the timed events posted while a player is in the air or has landed, and
//! the two voice records built from virtual getters. Every `bl` and `bctrl` goes through [`call`]
//! (callees that are not ported run interpreted) or an existing native helper; every register a
//! callee reads is passed explicitly with the value the original has there; frame scratch that a
//! callee reads (through a pointer or as stack arguments) sits at the original's frame addresses.
//! Float branches follow the interpreter: an unordered compare takes `bge`/`ble`/`bne` only.

use super::leaves::{self, ATTRIB_CACHE, ROOT};
use super::{call, sfx4, sounds};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// Rodata singles 0.0, 1.0, 32767 and 2.0, and the per-32767 scale.
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const FULL_SCALE: u32 = 0x8217_47FC;
const TWO: u32 = 0x8206_0C50;
const PER_TOP: u32 = 0x822F_8898;
/// The world (its record pointers at `+0x2F078` and `+0x2FCB4`).
const WORLD: u32 = 0x8308_3C38;
/// The listener the events of `sub_824AA858` go to.
const EVENT_SINK: u32 = 0x830C_FDDC;

const ENTRY_BAND: u32 = 0x8249_7088;
const ENTRY_LEVEL: u32 = 0x8249_6F50;
const ENTRY_LEVEL_WORD: u32 = 0x8249_6C58;
const QUEUE_COLLISION: u32 = 0x8248_6EF0;
const BAND_BOUNDS: u32 = 0x824B_CCF8;
const INDEXED_WORD: u32 = 0x8249_4E18;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const INSTANCE_REF: u32 = 0x82B6_CC78;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const CSIS_ALLOC: u32 = 0x828E_2730;
const RUN_CALLBACKS: u32 = 0x828E_2C78;
const CSIS_FREE: u32 = 0x828E_27B0;
const CLEAR_EVENT: u32 = 0x8248_1D80;
const POST_EVENT: u32 = 0x824A_A858;
const POST_BLANK: u32 = 0x824A_9900;
const MEMCPY: u32 = 0x82F5_2B30;

/// Whether `owner` has `+0x48` set and `+0x40` zero.
pub(crate) fn idle(g: &Guest, owner: u32) -> Result<bool> {
    Ok(g.u8(owner.wrapping_add(0x48))? != 0 && g.u32(owner.wrapping_add(0x40))? == 0)
}

/// The single at the Attrib field `key` of the cache holder at `+holder`.
pub(crate) fn cache_single(g: &Guest, game: &Game, holder: u32, key: u64) -> Result<f64> {
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(holder))?;
    fp::load_single(g, leaves::field_or_zero(g, game, holder, key, 0)?)
}

/// The word at the Attrib field `key` of the cache holder at `+holder`.
pub(crate) fn cache_word(g: &Guest, game: &Game, holder: u32, key: u64) -> Result<u32> {
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(holder))?;
    g.u32(leaves::field_or_zero(g, game, holder, key, 0)?)
}

/// Virtual 8 of the object at `+0xC` (when there is one) with `(ident, value)`.
pub(crate) fn tell(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, ident: u64, value: u64, frame: u32) -> Result<()> {
    let object = g.u32(this.wrapping_add(0xC))?;
    if object != 0 {
        let target = g.u32(g.u32(object)?.wrapping_add(8))?;
        call(cpu, g, game, target, frame, &[u64::from(object), ident, value])?;
    }
    Ok(())
}

/// `sub_82496C58(root + 0x1D0, a, b, c)` with `f1..f3` and r10 0: a row's level word.
pub(crate) fn level_word(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, [a, b, c]: [u64; 3], (lo, hi, x): (f64, f64, f64), frame: u32) -> Result<u64> {
    let root = g.u32(ROOT)?;
    (cpu.f[1], cpu.f[2], cpu.f[3]) = (lo, hi, x);
    cpu.r[10] = 0;
    call(cpu, g, game, ENTRY_LEVEL_WORD, frame, &[u64::from(root.wrapping_add(0x1D0)), a, b, c])
}

/// `sub_82486EF0(root, a, b, c, d, vector, e, f)`: the player's vector `+0x30` copied to the frame at
/// `sp+at`, the stack bytes `+0x57` the owner's (`+0x1C`) idle flag, `+0x5F` 0 and `+0x67` `on`.
#[allow(clippy::too_many_arguments)]
fn queue(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sp: u32, at: u32, on: u8, [a, b, c, d, e, f]: [u64; 6], frame: u32) -> Result<()> {
    let idle = idle(g, g.u32(this.wrapping_add(0x1C))?)?;
    let player = g.u32(this.wrapping_add(0x20))?;
    let root = g.u32(ROOT)?;
    g.set_u8(sp.wrapping_add(0x57), u8::from(idle))?;
    g.set_u8(sp.wrapping_add(0x5F), 0)?;
    g.set_u8(sp.wrapping_add(0x67), on)?;
    let vector = sp.wrapping_add(at);
    sfx4::copy_block(g, vector, player.wrapping_add(0x30))?;
    call(cpu, g, game, QUEUE_COLLISION, frame, &[u64::from(root), a, b, c, d, u64::from(vector), e, f]).map(drop)
}

/// One more hit in band `band`'s counter (`+0x1BC + 4 * band`) while the owner (`+0x1C`) is on and
/// the band is below 3.
fn count_band(g: &mut Guest, this: u32, band: u64) -> Result<()> {
    if g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))? != 0 && (band as i32) < 3 {
        let at = this.wrapping_add((band as u32).wrapping_add(0x6F) << 2);
        g.set_u32(at, g.u32(at)?.wrapping_add(1))?;
    }
    Ok(())
}

/// `sub_824BC188(this, x)`: the object at `+0xC` gets virtual 8 with (7, 0) and (8, the world
/// record's `+0x18` at full scale, 0 unless its `+0x10` is set); `+0x1A4`..`+0x1A6` follow the record
/// and the player's `+0x2A4` (a player with both `+0x2A4` and `+0x2A5` set stops here). Then each of
/// the six wheels moving (player `+0x1F0 + 4k` above 0) with its cooldown (`+0x104 + 4k`) not above 0
/// gets [`wheel_impacts`]; every cooldown above 0 drops by the player's `+0xDC` held to 1. Last, the
/// counts at `+0x19C` and `+0x1A0` drop by one while positive.
pub(crate) fn wheel_collisions(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, x: f64) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    tell(cpu, g, game, this, 7, 0, FRAME)?;
    let record = g.u32(g.u32(WORLD)?.wrapping_add(0x2_FCB4))?;
    let level = if g.u8(record.wrapping_add(0x10))? != 0 {
        let scaled = fp::fctiwz_low_word(fp::mul_single(fp::load_single(g, record.wrapping_add(0x18))?, fp::load_single(g, FULL_SCALE)?));
        u64::from((scaled as i32).clamp(0, 0x7FFF) as u32)
    } else {
        0
    };
    tell(cpu, g, game, this, 8, level, FRAME)?;
    let slot = g.u32(WORLD)?.wrapping_add(0x2_FCB4);
    if g.u8(g.u32(slot)?.wrapping_add(0x10))? != 0 && g.u8(at(0x1A5))? == 0 {
        g.set_u8(at(0x1A4), 1)?;
    }
    let record = g.u32(slot)?;
    let player = g.u32(at(0x20))?;
    g.set_u8(at(0x1A5), u8::from(g.u8(record.wrapping_add(0x10))? != 0))?;
    let held = g.u8(player.wrapping_add(0x2A4))?;
    if held == 0 {
        g.set_u8(at(0x1A6), 1)?;
    } else if g.u8(player.wrapping_add(0x2A5))? != 0 {
        return Ok(());
    }
    let (one, zero) = (fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    for k in 0..6u32 {
        let speed = fp::load_single(g, g.u32(at(0x20))?.wrapping_add((k + 0x7C) << 2))?;
        let cooldown = at((k + 0x41) << 2);
        if speed > zero && !(fp::load_single(g, cooldown)? > zero) {
            wheel_impacts(cpu, g, game, this, k, x, speed, held, sp)?;
        }
        let left = fp::load_single(g, cooldown)?;
        if left > zero {
            let step = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(0xDC))?;
            let step = if step > one { one } else { step };
            fp::store_single(g, cooldown, fp::sub_single(left, step))?;
        }
    }
    for offset in [0x19C, 0x1A0] {
        let count = g.u32(at(offset))?;
        g.set_u32(at(offset), if count as i32 > 0 { count.wrapping_sub(1) } else { count })?;
    }
    Ok(())
}

/// One wheel `k` of [`wheel_collisions`] moving at `speed`. `sub_824BDA90(this, x)`; the player's
/// `+0x250` (with `held`) sets `+0x197`; its `+0x254` and `+0x258` past fields `0x7503A1AD_356BFCCD`
/// and `0x359EC8EF_52598AA8` (cache `+0x2C`) set `+0x198`/`+0x199` (with `held`) and 5 at
/// `+0x19C`/`+0x1A0`. `sub_824BCBA0` names the impact rows (frame `+0x74`, `+0x70`, `+0x78`, `+0x80`,
/// 0x8F each first); the row `[player+0x230+4k] - 1` (0x8F when out of 0..=0x8F) is the second. Both
/// rows get a band (`sub_82497088`, 3 from 0x8F up; the owner's counters count bands below 3); unless
/// both are 3: the cooldown restarts from field `0x6DD85F43_C1B6E6AA` (cache `+0x24`), the pick row
/// (`+0x80`) asks `sub_824BFBE0`, and a collision is queued with both level words; band-2 rows queue a
/// scaled second one. The speed feeds the running mean at `+0x1CC` (count `+0x1D8`) and the maxima at
/// `+0x1D0`/`+0x1D4`. The `+0x70` row queues alone; the `+0x78` row and the pick row (when picked)
/// queue with their `sub_824BCCF8` bands (not 3; the `+0x78` row not when it is at least 1 and the
/// speed is past its bound). Last `sub_824BCEB0(this, k, _, second, band, speed, lo, hi)`.
#[allow(clippy::too_many_arguments)]
fn wheel_impacts(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, k: u32, x: f64, speed: f64, held: u8, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let zero = fp::load_single(g, ZERO)?;
    for offset in [0x74, 0x70, 0x78, 0x80] {
        g.set_u32(local(offset), 0x8F)?;
    }
    cpu.f[1] = x;
    call(cpu, g, game, 0x824B_DA90, FRAME, &[u64::from(this)])?;
    let player = g.u32(at(0x20))?;
    if g.u8(player.wrapping_add(0x250))? != 0 && held != 0 {
        g.set_u8(at(0x197), 1)?;
    }
    for (offset, key, flag, count) in [(0x254, 0x7503_A1AD_356B_FCCD, 0x198, 0x19C), (0x258, 0x359E_C8EF_5259_8AA8, 0x199, 0x1A0)] {
        let value = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(offset))?;
        if value > cache_single(g, game, 0x2C, key)? {
            if held != 0 {
                g.set_u8(at(flag), 1)?;
            }
            g.set_u32(at(count), 5)?;
        }
    }
    cpu.f[1] = speed;
    let r5 = cpu.r[5];
    call(cpu, g, game, 0x824B_CBA0, FRAME, &[u64::from(this), u64::from(k), r5, u64::from(local(0x74)), u64::from(local(0x70)), u64::from(local(0x78)), u64::from(local(0x80))])?;
    let wheel = g.u32(g.u32(at(0x20))?.wrapping_add((k + 0x8C) << 2))?;
    let second = if wheel == 0 {
        0x8F
    } else {
        let row = wheel.wrapping_sub(1);
        if row as i32 > 0x8F || (row as i32) < 0 { 0x8F } else { u64::from(row) }
    };
    let first = g.u32(local(0x74))?;
    let band = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, row: u64| -> Result<Option<u64>> {
        fp::store_single(g, local(0x74), zero)?;
        fp::store_single(g, local(0x88), zero)?;
        if row as i32 >= 0x8F {
            return Ok(None);
        }
        cpu.f[1] = speed;
        let r4 = cpu.r[4];
        call(cpu, g, game, ENTRY_BAND, FRAME, &[row, r4, u64::from(local(0x74)), u64::from(local(0x88)), 0]).map(Some)
    };
    let (band1, lo, hi) = match band(cpu, g, game, u64::from(first))? {
        Some(band) => (band, fp::load_single(g, local(0x74))?, fp::load_single(g, local(0x88))?),
        None => (3, zero, zero),
    };
    count_band(g, this, band1)?;
    let band2 = band(cpu, g, game, second)?.unwrap_or(3);
    count_band(g, this, band2)?;
    if band1 as i32 == 3 && band2 as i32 == 3 {
        return Ok(());
    }
    let restart = cache_word(g, game, 0x24, 0x6DD8_5F43_C1B6_E6AA)?;
    let pick = g.u32(local(0x80))?;
    fp::store_single(g, at((k + 0x41) << 2), fp::word_to_single(restart))?;
    cpu.f[1] = speed;
    let picked = call(cpu, g, game, 0x824B_FBE0, FRAME, &[u64::from(this), u64::from(pick)])?;
    let first = u64::from(first);
    let word1 = if first as i32 >= 0x8F { 0 } else { level_word(cpu, g, game, [first, second, band1], (lo, hi, speed), FRAME)? };
    let word2 = if second as i32 >= 0x8F {
        0
    } else {
        let bounds = (fp::load_single(g, local(0x74))?, fp::load_single(g, local(0x88))?, speed);
        level_word(cpu, g, game, [second, first, band2], bounds, FRAME)?
    };
    let on = g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))?;
    queue(cpu, g, game, this, sp, 0xC0, on, [first, second, band1, band2, word1, word2], FRAME)?;
    if band1 as i32 >= 0 && g.u8(at(0x1A6))? != 0 && g.u8(g.u32(at(0x20))?.wrapping_add(0x2A4))? != 0 {
        call(cpu, g, game, 0x824B_F5F8, FRAME, &[u64::from(this)])?;
        g.set_u8(at(0x1A6), 0)?;
    }
    let edged = [band1, band2].map(|band| if band as i32 == 2 { 1u64 } else { 3 });
    if edged != [3, 3] {
        call(cpu, g, game, ENTRY_LEVEL, FRAME, &[first, 0])?;
        let scaled1 = fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::word_to_single(word1 as u32)));
        call(cpu, g, game, ENTRY_LEVEL, FRAME, &[second, 0])?;
        let scaled2 = fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::word_to_single(word2 as u32)));
        queue(cpu, g, game, this, sp, 0xF0, 0, [first, second, edged[0], edged[1], u64::from(scaled1), u64::from(scaled2)], FRAME)?;
    }
    let samples = g.u32(at(0x1D8))?;
    if samples == 0 {
        fp::store_single(g, at(0x1CC), speed)?;
        g.set_u32(at(0x1D8), 1)?;
    } else {
        let next = samples.wrapping_add(1);
        let mean = fp::load_single(g, at(0x1CC))?;
        g.set_u32(at(0x1D8), next)?;
        let total = fp::fmadd_single(fp::word_to_single(samples), mean, speed);
        fp::store_single(g, at(0x1CC), fp::div_single(total, fp::word_to_single(next)))?;
    }
    let mean = fp::load_single(g, at(0x1CC))?;
    if mean > fp::load_single(g, at(0x1D0))? {
        fp::store_single(g, at(0x1D0), mean)?;
    }
    if speed > fp::load_single(g, at(0x1D4))? {
        fp::store_single(g, at(0x1D4), speed)?;
    }
    let alone = g.u32(local(0x70))?;
    if alone != 0x8F {
        let word = if first as i32 >= 0x8F { 0 } else { level_word(cpu, g, game, [first, second, 0], (lo, hi, speed), FRAME)? };
        queue(cpu, g, game, this, sp, 0xD0, 0, [u64::from(alone), 0x8F, 0, 0, word, 0], FRAME)?;
    }
    let bounded = g.u32(local(0x78))?;
    if bounded != 0x8F {
        fp::store_single(g, local(0x80), zero)?;
        g.set_u32(local(0x70), 3)?;
        fp::store_single(g, local(0x78), zero)?;
        cpu.f[1] = speed;
        let r6 = cpu.r[6];
        let bounded = u64::from(bounded);
        call(cpu, g, game, BAND_BOUNDS, FRAME, &[u64::from(this), first, bounded, r6, u64::from(local(0x70)), u64::from(local(0x80)), u64::from(local(0x78))])?;
        let upper = fp::load_single(g, local(0x78))?;
        let band = g.u32(local(0x70))?;
        let past = band as i32 >= 1 && speed > upper;
        if !past && band as i32 != 3 {
            let band = u64::from(band);
            let word = if bounded as i32 >= 0x8F {
                0
            } else {
                let lower = fp::load_single(g, local(0x80))?;
                level_word(cpu, g, game, [bounded, second, band], (lower, upper, speed), FRAME)?
            };
            queue(cpu, g, game, this, sp, 0xE0, 0, [bounded, 0x8F, band, 0, word, 0], FRAME)?;
        }
    }
    if pick != 0x8F && picked as u8 != 0 {
        fp::store_single(g, local(0x80), zero)?;
        g.set_u32(local(0x78), 3)?;
        fp::store_single(g, local(0x70), zero)?;
        cpu.f[1] = speed;
        let r6 = cpu.r[6];
        let pick = u64::from(pick);
        call(cpu, g, game, BAND_BOUNDS, FRAME, &[u64::from(this), first, pick, r6, u64::from(local(0x78)), u64::from(local(0x80)), u64::from(local(0x70))])?;
        let band = g.u32(local(0x78))?;
        if band as i32 != 3 {
            let band = u64::from(band);
            let word = if pick as i32 >= 0x8F {
                0
            } else {
                let bounds = (fp::load_single(g, local(0x80))?, fp::load_single(g, local(0x70))?, speed);
                level_word(cpu, g, game, [pick, second, band], bounds, FRAME)?
            };
            queue(cpu, g, game, this, sp, 0x100, 0, [pick, 0x8F, band, 0, word, 0], FRAME)?;
        }
    }
    (cpu.f[1], cpu.f[2], cpu.f[3]) = (speed, lo, hi);
    let r5 = cpu.r[5];
    call(cpu, g, game, 0x824B_CEB0, FRAME, &[u64::from(this), u64::from(k), r5, second, band1]).map(drop)
}

/// Whether the getter `getter` (given the frame reference at `local`) reads a set byte in the
/// root's collection (class `0x11A63187_8B239355`, key `[root+0x238]`) while the root's `+0x234` is
/// set; the collection is released.
fn root_flag(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, getter: u32, local: u32, frame: u32) -> Result<bool> {
    let root = g.u32(ROOT)?;
    if g.u8(root.wrapping_add(0x234))? == 0 {
        return Ok(false);
    }
    let key = g.u64(root.wrapping_add(0x238))?;
    let collection = call(cpu, g, game, COLLECTION_OF, frame, &[0x11A6_3187_8B23_9355, key])?;
    call(cpu, g, game, INSTANCE_REF, frame, &[u64::from(local), collection])?;
    let flag = call(cpu, g, game, getter, frame, &[u64::from(local)])?;
    let set = g.u8(flag as u32)? != 0;
    let bound = g.u32(local)?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, frame, &[u64::from(bound)])?;
    }
    Ok(set)
}

/// The player's surface row word: `sub_82494E18([player+0x2B4])`, 4 for row 0x8F.
fn surface_word(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, player: u32, frame: u32) -> Result<u64> {
    let index = g.u32(player.wrapping_add(0x2B4))?;
    if index == 0x8F { Ok(4) } else { call(cpu, g, game, INDEXED_WORD, frame, &[u64::from(index)]) }
}

/// `sub_824C39E0(this)`: while the player (`+0x20`) has `+0x155` set and the block at `+0x24` exists:
/// on a change of the player's state (`+0xC0`, kept at `+0x38`) to 0 a block is made at `+0x28` when
/// missing ([`make_state_block`]); from 0 to another state the one at `+0x28` is freed and
/// `sub_824C4138(this, 1)` told. Then both blocks at `+0x24`/`+0x28` (when present) get their words
/// (`+0x20` the clamped `+0x8C`, `+4` 0x7FFF, `+8` the level of virtual 0x3C(1) by the row gain of
/// `sub_824C2D00`, `+0xC`/`+0x40` virtual 0x3C(5)/(6), `+0x18`/`+0x1C` virtual 0x40(3)/(4), `+0x10`
/// virtual 0x34(0), `+0x14` virtual 0x38(2), `+0x2C` the state kind or 1) and are posted. Always
/// ends with `sub_824C42A8(this)`.
pub(crate) fn sync_state_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let player = g.u32(this.wrapping_add(0x20))?;
    if g.u8(player.wrapping_add(0x155))? != 0 && g.u32(this.wrapping_add(0x24))? != 0 {
        state_blocks(cpu, g, game, this, player)?;
    }
    call(cpu, g, game, 0x824C_42A8, FRAME, &[u64::from(this)]).map(drop)
}

/// The body of [`sync_state_blocks`].
fn state_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, player: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let state = g.u32(player.wrapping_add(0xC0))?;
    let kind: u64 = match state {
        1 | 2 | 4 => 0,
        5 => 3,
        _ => 2,
    };
    let previous = g.u32(at(0x38))?;
    if state != previous {
        if state == 0 {
            if g.u32(at(0x28))? == 0 {
                make_state_block(cpu, g, game, this, player, kind, sp)?;
            }
        } else if previous == 0 {
            let block = g.u32(at(0x28))?;
            if block != 0 {
                let callbacks = g.u32(block)?;
                if callbacks != 0 {
                    call(cpu, g, game, RUN_CALLBACKS, FRAME, &[u64::from(callbacks)])?;
                }
                call(cpu, g, game, CSIS_FREE, FRAME, &[u64::from(block)])?;
                g.set_u32(at(0x28), 0)?;
                call(cpu, g, game, 0x824C_4138, FRAME, &[u64::from(this), 1])?;
            }
        }
        g.set_u32(at(0x38), state)?;
    }
    let player = g.u32(at(0x20))?;
    let word = surface_word(cpu, g, game, player, FRAME)?;
    call(cpu, g, game, 0x824C_2D00, FRAME, &[word, kind])?;
    let gain = cpu.f[1];
    let asked = sounds::ask(cpu, g, game, this, 0x3C, 1, FRAME)?;
    let level = fp::fctiwz_low_word(fp::mul_single(fp::word_to_single(asked as u32), gain));
    let pitch = sounds::ask(cpu, g, game, this, 0x34, 0, FRAME)?;
    let spread = sounds::ask(cpu, g, game, this, 0x38, 2, FRAME)?;
    let clamp = |value: u64, high: i32| (value as i32).clamp(0, high) as u32;
    for k in 0..2u32 {
        let slot = at((k + 9) << 2);
        let block = g.u32(slot)?;
        if block == 0 {
            continue;
        }
        g.set_u32(block.wrapping_add(0x20), clamp(u64::from(g.u32(at(0x8C))?), 0x2710))?;
        g.set_u32(g.u32(slot)?.wrapping_add(4), 0x7FFF)?;
        g.set_u32(g.u32(slot)?.wrapping_add(8), clamp(u64::from(level), 0x7FFF))?;
        let value = sounds::ask(cpu, g, game, this, 0x3C, 5, FRAME)?;
        g.set_u32(g.u32(slot)?.wrapping_add(0xC), clamp(value, 0x7FFF))?;
        let value = if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? != 0 { sounds::ask(cpu, g, game, this, 0x3C, 6, FRAME)? } else { 0 };
        g.set_u32(g.u32(slot)?.wrapping_add(0x40), clamp(value, 0x7FFF))?;
        let near = sounds::ask(cpu, g, game, this, 0x40, 3, FRAME)?;
        let far = sounds::ask(cpu, g, game, this, 0x40, 4, FRAME)?;
        g.set_u32(g.u32(slot)?.wrapping_add(0x18), clamp(near, 0x61A8))?;
        g.set_u32(g.u32(slot)?.wrapping_add(0x1C), clamp(far, 0x61A8))?;
        g.set_u32(g.u32(slot)?.wrapping_add(0x10), clamp(pitch, 0x1_0000))?;
        g.set_u32(g.u32(slot)?.wrapping_add(0x14), clamp(spread, 0x2000))?;
        if k == 0 {
            g.set_u32(g.u32(at(0x24))?.wrapping_add(0x2C), clamp(kind, 3))?;
        } else if state == 0 {
            g.set_u32(g.u32(slot)?.wrapping_add(0x2C), 1)?;
        }
        let block = g.u32(slot)?;
        sounds::post_node(cpu, g, game, block, FRAME)?;
    }
    Ok(())
}

/// The block [`state_blocks`] makes at `+0x28` (`sub_828E2730(0x48)`, 0 when that fails) and sets up
/// with `sub_824AF8C8(block, [+0x8C], word, 1, scale, root flag, idle, asked)` plus the stack words
/// `sp+0x54` (virtual 0x3C(6) while the owner `+0x10` is on, else 0) and `sp+0x5C` (the word of
/// `sub_824B7A40`'s field of the cache's `+0x8C`). `word` is the player's surface row word, `scale`
/// field `0x58070BF5_11809903` of collection class `0x049861E8_F9A8D16B` keyed by the row's key at
/// `0x82249F90` (row 4 from 0xE up) at full scale. Then `sub_824C3FC8(this, 1, word, kind)`.
fn make_state_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, player: u32, kind: u64, sp: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let at = |offset: u32| this.wrapping_add(offset);
    let local = sp.wrapping_add(0x60);
    let word = surface_word(cpu, g, game, player, FRAME)?;
    let row = if (word as i32) < 0xE { word as u32 } else { 4 };
    let key = g.u64(0x8224_9F90_u32.wrapping_add(row << 3))?;
    let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[0x0498_61E8_F9A8_D16B, key])?;
    call(cpu, g, game, INSTANCE_REF, FRAME, &[u64::from(local), collection])?;
    let instance = g.u32(local)?;
    let field = leaves::field_or_zero(g, game, local, 0x5807_0BF5_1180_9903, 0)?;
    let scale = fp::fctiwz_low_word(fp::mul_single(fp::load_single(g, field)?, fp::load_single(g, FULL_SCALE)?));
    if instance != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(instance)])?;
    }
    let (asked, value) = if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? != 0 {
        (1, sounds::ask(cpu, g, game, this, 0x3C, 6, FRAME)?)
    } else {
        (0, 0)
    };
    let flagged = root_flag(cpu, g, game, 0x8248_43B0, local, FRAME)?;
    let idle = idle(g, g.u32(at(0x10))?)?;
    let block = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x48])?;
    let made = if block as u32 != 0 {
        let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x8C))?;
        let field = call(cpu, g, game, 0x824B_7A40, FRAME, &[u64::from(holder)])? as u32;
        let stack = g.u32(field)?;
        let span = g.u32(at(0x8C))?;
        g.set_u32(sp.wrapping_add(0x54), value as u32)?;
        g.set_u32(sp.wrapping_add(0x5C), stack)?;
        let args = [block, u64::from(span), word, 1, u64::from(scale), u64::from(flagged), u64::from(idle), asked];
        call(cpu, g, game, 0x824A_F8C8, FRAME, &args)?
    } else {
        0
    };
    g.set_u32(at(0x28), made as u32)?;
    call(cpu, g, game, 0x824C_3FC8, FRAME, &[u64::from(this), 1, word, kind]).map(drop)
}

/// Post event `event` (`sub_824AA858([0x830CFDDC], event, sp+0x100)`): its 0x84-byte block in the
/// frame is cleared (`sub_82481D80`) and then filled by `fill`.
fn post_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, event: u64, sp: u32, frame: u32, fill: impl FnOnce(&mut Guest, u32) -> Result<()>) -> Result<()> {
    let block = sp.wrapping_add(0x100);
    call(cpu, g, game, CLEAR_EVENT, frame, &[u64::from(block)])?;
    fill(g, block)?;
    let sink = g.u32(EVENT_SINK)?;
    call(cpu, g, game, POST_EVENT, frame, &[u64::from(sink), event, u64::from(block)]).map(drop)
}

/// The player's stance word for an event (`+0x3C`): 4 in state 5, else 2 without `+0xC4`, 1 with it.
fn stance(g: &Guest, player: u32) -> Result<u32> {
    Ok(if g.u32(player.wrapping_add(0xC0))? == 5 { 4 } else { u32::from(g.u8(player.wrapping_add(0xC4))? == 0) + 1 })
}

/// `sub_824A9900(id, ..)` with an all-zero argument block: the frame's `+0xC0..+0xF8` and
/// `+0x90..+0xB8` cleared, `+0xD0..+0xF8` copied to the stack arguments at `+0x60`, and r4..r10 the
/// doublewords at `+0x90..+0xB0`, `+0xC0`, `+0xC8`.
pub(crate) fn post_blank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u64, sp: u32, frame: u32) -> Result<()> {
    let local = |offset: u32| sp.wrapping_add(offset);
    for offset in (0xC0..0xF8).step_by(4).chain((0x90..0xB8).step_by(4)) {
        g.set_u32(local(offset), 0)?;
    }
    call(cpu, g, game, MEMCPY, frame, &[u64::from(local(0x60)), u64::from(local(0xD0)), 0x28])?;
    let args = [id, g.u64(local(0x90))?, g.u64(local(0x98))?, g.u64(local(0xA0))?, g.u64(local(0xA8))?, g.u64(local(0xB0))?, g.u64(local(0xC0))?, g.u64(local(0xC8))?];
    call(cpu, g, game, POST_BLANK, frame, &args).map(drop)
}

/// `sub_824C45D0(this, dt)`: while the owner (`+0x10`) is on. In the air (player `+0x155`): once the
/// timer `+0x90` reaches fields `0xA1C441E1_6307FE2B`, `0x400FFD51_25CCBEC2` and
/// `0xCAF506C5_AE525B60` (cache `+0x2C`) post event 0x6062 (keeping the player's `+0x2C0` at
/// `+0x98`), `sub_824A9900(0x2058)` and event 0x6063, once each (`+0x96`, `+0x94`, `+0x95`); while
/// `+0xA4` is clear, a pending `+0xA0` counts `+0x9C` up, and once that count reaches field
/// `0x51821A98_CB33F6EF` event 0x6066 is posted (`+0xA4`); the timer adds `dt`. Landed after 0x6062
/// with the player's `+0xC8` positive and `+0x2C0` moved on: `sub_824A9900(0x2059)` once the gap
/// reaches field `0x5D1F4823_2B718E47`, event 0x6064 with the tier (4, 2, 1) the gap reaches among
/// fields `0x2BC9F935_6CC0A364`, `0x0206F371_7969CC28`, `0xBEF1F62E_0D740754`, and a reset; a
/// non-positive `+0xC8` sets `+0xA0` instead. The world record (`[0x83083C38] + 0x2F078`) with bit 5
/// of `+0x94` or bit 30 of `+0x98` set, a landing before 0x6062, or the owner off resets everything.
pub(crate) fn post_air_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let reset = if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? == 0 {
        true
    } else {
        let player = g.u32(at(0x20))?;
        let shown = g.u8(at(0x96))?;
        if g.u8(player.wrapping_add(0x155))? != 0 {
            air_events(cpu, g, game, this, shown, dt, sp)?;
            false
        } else if shown == 0 {
            true
        } else {
            landing_events(cpu, g, game, this, player, sp)?
        }
    };
    if reset {
        g.set_u8(at(0x94), 0)?;
        g.set_u8(at(0x95), 0)?;
        g.set_u8(at(0x96), 0)?;
        g.set_u32(at(0x98), 0)?;
        g.set_u32(at(0x9C), 1)?;
        let zero = fp::load_single(g, ZERO)?;
        g.set_u32(at(0xA0), 0)?;
        fp::store_single(g, at(0x90), zero)?;
        g.set_u32(at(0xA4), 0)?;
    }
    Ok(())
}

/// [`post_air_events`] in the air; `shown` is `+0x96` as read on entry.
fn air_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, shown: u8, dt: f64, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    let at = |offset: u32| this.wrapping_add(offset);
    let reached = |g: &Guest, game: &Game, key: u64| -> Result<bool> {
        let limit = cache_single(g, game, 0x2C, key)?;
        Ok(!(fp::load_single(g, at(0x90))? < limit))
    };
    if shown == 0 && reached(g, game, 0xA1C4_41E1_6307_FE2B)? {
        let player = g.u32(at(0x20))?;
        g.set_u32(at(0x98), g.u32(player.wrapping_add(0x2C0))?)?;
        post_event(cpu, g, game, 0x6062, sp, FRAME, |g, block| g.set_u32(block.wrapping_add(0x3C), stance(g, player)?))?;
        g.set_u8(at(0x96), 1)?;
    }
    if g.u8(at(0x94))? == 0 && reached(g, game, 0x400F_FD51_25CC_BEC2)? {
        post_blank(cpu, g, game, 0x2058, sp, FRAME)?;
        g.set_u8(at(0x94), 1)?;
    }
    if g.u8(at(0x95))? == 0 && reached(g, game, 0xCAF5_06C5_AE52_5B60)? {
        post_event(cpu, g, game, 0x6063, sp, FRAME, |g, block| g.set_u32(block.wrapping_add(0x3C), stance(g, g.u32(at(0x20))?)?))?;
        g.set_u8(at(0x95), 1)?;
    }
    if g.u32(at(0xA4))? == 0 {
        if g.u32(at(0xA0))? != 0 {
            let count = g.u32(at(0x9C))?;
            g.set_u32(at(0xA0), 0)?;
            g.set_u32(at(0x9C), count.wrapping_add(1))?;
        }
        let limit = cache_word(g, game, 0x2C, 0x5182_1A98_CB33_F6EF)?;
        let count = g.u32(at(0x9C))?;
        if !(fp::word_to_single(count) < fp::word_to_single(limit)) {
            post_event(cpu, g, game, 0x6066, sp, FRAME, |_, _| Ok(()))?;
            g.set_u32(at(0xA4), 1)?;
        }
    }
    let timer = fp::add_single(dt, fp::load_single(g, at(0x90))?);
    fp::store_single(g, at(0x90), timer)
}

/// [`post_air_events`] after landing with `+0x96` set; whether to reset.
fn landing_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, player: u32, sp: u32) -> Result<bool> {
    const FRAME: u32 = 0x1E0;
    let at = |offset: u32| this.wrapping_add(offset);
    let mut reset = false;
    if (g.u32(player.wrapping_add(0xC8))? as i32) <= 0 {
        g.set_u32(at(0xA0), 1)?;
    } else {
        let now = g.u32(player.wrapping_add(0x2C0))?;
        let then = g.u32(at(0x98))?;
        if now != then {
            let gap = now.wrapping_sub(then) as i32;
            if !(gap < cache_word(g, game, 0x2C, 0x5D1F_4823_2B71_8E47)? as i32) {
                post_blank(cpu, g, game, 0x2059, sp, FRAME)?;
            }
            let low = cache_word(g, game, 0x2C, 0xBEF1_F62E_0D74_0754)? as i32;
            let middle = cache_word(g, game, 0x2C, 0x0206_F371_7969_CC28)? as i32;
            let high = cache_word(g, game, 0x2C, 0x2BC9_F935_6CC0_A364)? as i32;
            let tier = if gap >= high {
                Some(4)
            } else if gap >= middle {
                Some(2)
            } else if gap >= low {
                Some(1)
            } else {
                None
            };
            if let Some(tier) = tier {
                post_event(cpu, g, game, 0x6064, sp, FRAME, |g, block| g.set_u32(block.wrapping_add(0x34), tier))?;
            }
            reset = true;
        }
    }
    let record = g.u32(g.u32(WORLD)?.wrapping_add(0x2_F078))?;
    let (falling, crashed) = if record != 0 {
        ((g.u32(record.wrapping_add(0x94))? >> 5) & 1, (g.u32(record.wrapping_add(0x98))? >> 30) & 1)
    } else {
        (0, 0)
    };
    Ok(reset || falling != 0 || crashed != 0)
}

/// `sub_824E8928(this)`: while the block at `+0x24` exists with `+0x34` set, for both records k
/// (0x34 bytes at `+0x34 + 0x34k`) a parameter block is built in the frame at `+0x50` and handed to
/// `sub_82492580` with the entry `[[+0x28+4k] + 4*([block+0x90] + 0xC)]`, whether `+0x30+k` was clear,
/// and the record; `+0x30+k` is set and the block copied into the record. The block: virtual
/// 0x3C(1) (0x3C(7)/(0xA) with the root's `+0x414`, 0x3C(4) for k=1 without) as a single by field
/// `0x9E411F36_BBEB61E1`/`0xA875B2E1_84C343CE` of the block's collection (`+0x80`) per 32767; virtual
/// 0x40(3) (0x3C(9)/(0xC) or 0x40(6)); 2; 0; the held single `+0xA4+4k` (refreshed from
/// `[+0x1C]+0x50+4k` when the countdown `+0x9C+4k` runs out, which restarts from field
/// `0xCFDEBEDF_121C9071` of the cache's `+0x58`); virtual 0x40(2) (0x3C(8)/(0xB) or 0x40(5));
/// `sub_824B5E68`/`sub_824B5F70(block, k, virtual 0x34(0))`; field `0xDE9BF5C1_0AB2C866`/
/// `0x5965DAB3_1AC804E1`; `[+0x1C]+0x58+4k`; byte 6; the 0x34 value; 6.
pub(crate) fn build_pair_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x160;
    let at = |offset: u32| this.wrapping_add(offset);
    let block = g.u32(at(0x24))?;
    if block == 0 || g.u8(block.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let (two, per_top, zero) = (fp::load_single(g, TWO)?, fp::load_single(g, PER_TOP)?, fp::load_single(g, ZERO)?);
    let single = |value: u64| fp::word_to_single(value as u32);
    for k in 0..2u32 {
        let late = k == 1;
        let block = g.u32(at(0x24))?;
        fp::store_single(g, local(0x58), two)?;
        fp::store_single(g, local(0x5C), zero)?;
        g.set_u8(local(0x78), 6)?;
        g.set_u32(local(0x80), 6)?;
        let key = if late { 0xA875_B2E1_84C3_43CE } else { 0x9E41_1F36_BBEB_61E1 };
        let scale = fp::load_single(g, leaves::field_or_zero(g, game, block.wrapping_add(0x80), key, 0)?)?;
        let busy = g.u8(g.u32(ROOT)?.wrapping_add(0x414))? != 0;
        let mut value = single(sounds::ask(cpu, g, game, this, 0x3C, 1, FRAME)?);
        if busy || late {
            let arg = if busy { if late { 0xA } else { 7 } } else { 4 };
            value = single(sounds::ask(cpu, g, game, this, 0x3C, arg, FRAME)?);
        }
        fp::store_single(g, local(0x50), fp::mul_single(fp::mul_single(value, scale), per_top))?;
        let value = single(sounds::ask(cpu, g, game, this, 0x40, 3, FRAME)?);
        fp::store_single(g, local(0x54), value)?;
        if busy || late {
            let (slot, arg) = if busy { (0x3C, if late { 0xC } else { 9 }) } else { (0x40, 6) };
            let value = single(sounds::ask(cpu, g, game, this, slot, arg, FRAME)?);
            fp::store_single(g, local(0x54), value)?;
        }
        let countdown = at((k + 0x27) << 2);
        let kept = at((k + 0x29) << 2);
        let left = g.u32(countdown)?;
        if left as i32 > 0 {
            g.set_u32(countdown, left.wrapping_sub(1))?;
            let held = fp::load_single(g, kept)?;
            fp::store_single(g, local(0x60), held)?;
        } else {
            let fresh = fp::load_single(g, g.u32(at(0x1C))?.wrapping_add((k + 0x14) << 2))?;
            fp::store_single(g, local(0x60), fresh)?;
            let restart = cache_word(g, game, 0x58, 0xCFDE_BEDF_121C_9071)?;
            g.set_u32(countdown, restart.wrapping_sub(1))?;
            fp::store_single(g, kept, fresh)?;
        }
        let value = single(sounds::ask(cpu, g, game, this, 0x40, 2, FRAME)?);
        fp::store_single(g, local(0x64), value)?;
        if busy || late {
            let (slot, arg) = if busy { (0x3C, if late { 0xB } else { 8 }) } else { (0x40, 5) };
            let value = single(sounds::ask(cpu, g, game, this, slot, arg, FRAME)?);
            fp::store_single(g, local(0x64), value)?;
        }
        let shared = sounds::ask(cpu, g, game, this, 0x34, 0, FRAME)?;
        let block = g.u32(at(0x24))?;
        call(cpu, g, game, 0x824B_5E68, FRAME, &[u64::from(block), u64::from(k), shared])?;
        fp::store_single(g, local(0x68), cpu.f[1])?;
        let block = g.u32(at(0x24))?;
        call(cpu, g, game, 0x824B_5F70, FRAME, &[u64::from(block), u64::from(k), shared])?;
        fp::store_single(g, local(0x6C), cpu.f[1])?;
        let block = g.u32(at(0x24))?;
        let key = if late { 0x5965_DAB3_1AC8_04E1 } else { 0xDE9B_F5C1_0AB2_C866 };
        let field = leaves::field_or_zero(g, game, block.wrapping_add(0x80), key, 0)?;
        let owner = g.u32(at(0x1C))?;
        g.set_u32(local(0x7C), shared as u32)?;
        let limit = fp::load_single(g, field)?;
        fp::store_single(g, local(0x70), limit)?;
        let spread = fp::load_single(g, owner.wrapping_add((k + 0x16) << 2))?;
        fp::store_single(g, local(0x74), spread)?;
        let block = g.u32(at(0x24))?;
        let flag = at(0x30 + k);
        let fresh = g.u8(flag)? == 0;
        let entries = g.u32(at((k + 0xA) << 2))?;
        let entry = g.u32(entries.wrapping_add(g.u32(block.wrapping_add(0x90))?.wrapping_add(0xC) << 2))?;
        let record = this.wrapping_add((k + 1) * 0x34);
        call(cpu, g, game, 0x8249_2580, FRAME, &[u64::from(entry), u64::from(local(0x50)), u64::from(fresh), u64::from(record)])?;
        g.set_u8(flag, 1)?;
        call(cpu, g, game, MEMCPY, FRAME, &[u64::from(record), u64::from(local(0x50)), 0x34])?;
    }
    Ok(())
}
