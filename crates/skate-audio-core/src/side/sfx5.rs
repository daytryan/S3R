//! Game-side audio ports, fifth batch: refreshes of parameter blocks from the sound objects'
//! getters (posted under the audio mutex), the getter-driven splice groups and sounds of two
//! owners, a pair toggle, the bound-timing levels posted to three modules, the listener-relative
//! tracking block and the per-player node sync. Every `bl` and `bctrl` goes through [`call`];
//! frame locals that callees read are written at the original's frame addresses in its order.
//! Float branches follow the interpreter: an unordered compare takes `bge`/`ble`/`bne` only.

use super::leaves::{self, ATTRIB_CACHE, ROOT, ZERO};
use super::sfx4::{clamp, copy_block, held};
use super::sounds::{ask, post_node};
use super::{call, csis, objects, sfx3, sounds};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// Rodata singles: 1.0, -1.0, 1/32767, -1/32767, 1/4096, 0.0054932, 3.6, 0.08, 0.26, 0.05.
const ONE: u32 = 0x8231_A844;
const MINUS_ONE: u32 = 0x8216_DEE0;
const PER_TOP: u32 = 0x822F_8898;
const MINUS_PER_TOP: u32 = 0x822F_9124;
const PER_4096: u32 = 0x822F_890C;
const SPREAD: u32 = 0x822F_8C64;
const KMH: u32 = 0x822F_8628;
const SLOPE: u32 = 0x8208_EDA4;
const SKID_CAP: u32 = 0x8208_ECFC;
const TWENTIETH: u32 = 0x8216_5A00;
/// Rodata singles: -90, 500, 1000, 2000, 3000, 10000, 32767.
const MINUS_NINETY: u32 = 0x822F_9018;
const FIVE_HUNDRED: u32 = 0x820B_D5C4;
const THOUSAND: u32 = 0x8225_6FE8;
const TWO_THOUSAND: u32 = 0x822F_9120;
const THREE_THOUSAND: u32 = 0x8209_97A8;
const TEN_THOUSAND: u32 = 0x8211_61A0;
const FULL_SCALE: u32 = 0x8217_47FC;

/// `[0x830CFDBC]`: the framework object (its byte `+0x68` mutes `sub_824DCF08`'s first level).
const LOCK_OWNER: u32 = 0x830C_FDBC;
/// `*(0x830CFDD4)`: the listener, its position the first vector.
const LISTENER: u32 = 0x830C_FDD4;
/// `[0x830CFDDC]`: the table of 64-bit collection keys, indexed by slot + 0x37CF.
const SLOT_KEYS: u32 = 0x830C_FDDC;
const WORLD: u32 = 0x8308_3C38;

const OWNER_MOVING: u32 = 0x824C_72F0;
const SKID_SURFACE: u32 = 0x824C_7388;
const OPEN_PAIR: u32 = 0x824C_EAF0;
const PUBLISH_PAIR: u32 = 0x824C_EE00;
const RELEASE_SLOT: u32 = 0x824C_EF60;
const BIND_TIMING: u32 = 0x824D_2F88;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const ANY_EARLY: u32 = 0x8297_5BF0;
const TICK_VOICES: u32 = 0x8297_5B08;
const FREE_WITH_CHILDREN: u32 = 0x8248_36B8;
const RELEASE_FIRST: u32 = 0x8248_9058;
const SCALED_COUNT: u32 = 0x824B_EA80;
const TICK_AND_POST: u32 = 0x8249_8140;
const ADVANCE_LISTED: u32 = 0x828D_EE58;
const UPDATE_ACTIVE_SLOT: u32 = 0x824F_8068;
const KIND_SLOT: u32 = 0x824A_9DC8;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const ASSIGN_COLLECTION: u32 = 0x82B6_D218;
const PLAYER_FIELD: u32 = 0x824F_2630;
const PLAYER_SCALE: u32 = 0x824A_9E48;

/// A word through `extsw ; std ; lfd ; fcfid ; frsp`.
fn single(word: u64) -> f64 {
    fp::word_to_single(word as u32)
}

// ------------------------------------------------------------------------------ parameter blocks

/// `sub_824DCF08(this)`: while `[this+0x1C]` is on (byte `+0x34`), refill the block at `[+0x28]` by
/// the player's (`[+0x20]`) mode `+4`. Mode 0: getters 0x3C(2) (0 while byte
/// `[0x830CFDBC]+0x68` is set) and 0x3C(7), both times the player's `+8` and truncated, 0x38(1),
/// 0x40(3); any other: 0x3C(4), 0x3C(8) (scaled the same), 0x38(5), 0x40(6). They go to `+8`/`+0xC`
/// (0..=0x7FFF), `+0x14` (0..=0x2000), `+0x18` (0..=25000); `+0x10` is the player's `+0x10` when
/// its `+0xC` is 1, else 0x34(0) (0..=0xFFFF). Then post it; while the player's byte `+0x14` is set,
/// `+0x2C` gains `[+0x10]+0x3C` and, once above the player's `+0x18`, `[+0x1C]`'s virtual 0x1C runs.
pub(crate) fn refresh_mode_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u8(g.u32(at(0x1C))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    let scaled = |g: &Guest, value: u64| -> Result<u32> {
        let rate = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(8))?;
        Ok(fp::fctiwz_low_word(fp::mul_single(single(value), rate)))
    };
    let first_mode = g.u32(g.u32(at(0x20))?.wrapping_add(4))? == 0;
    let (first, second, third) = if first_mode {
        let value = ask(cpu, g, game, this, 0x3C, 2, FRAME)?;
        let level = scaled(g, value)?;
        let muted = g.u8(g.u32(LOCK_OWNER)?.wrapping_add(0x68))? != 0;
        let value = ask(cpu, g, game, this, 0x3C, 7, FRAME)?;
        let second = scaled(g, value)?;
        (if muted { 0 } else { level }, second, ask(cpu, g, game, this, 0x38, 1, FRAME)?)
    } else {
        let value = ask(cpu, g, game, this, 0x3C, 4, FRAME)?;
        let first = scaled(g, value)?;
        let value = ask(cpu, g, game, this, 0x3C, 8, FRAME)?;
        let second = scaled(g, value)?;
        (first, second, ask(cpu, g, game, this, 0x38, 5, FRAME)?)
    };
    let fourth = ask(cpu, g, game, this, 0x40, if first_mode { 3 } else { 6 }, FRAME)?;
    let block = |g: &Guest| g.u32(at(0x28));
    g.set_u32(block(g)?.wrapping_add(8), clamp(first, 0x7FFF))?;
    g.set_u32(block(g)?.wrapping_add(0xC), clamp(second, 0x7FFF))?;
    g.set_u32(block(g)?.wrapping_add(0x14), clamp(third as u32, 0x2000))?;
    g.set_u32(block(g)?.wrapping_add(0x18), clamp(fourth as u32, 0x61A8))?;
    let player = g.u32(at(0x20))?;
    let size = if g.u32(player.wrapping_add(0xC))? == 1 {
        g.u32(player.wrapping_add(0x10))?
    } else {
        ask(cpu, g, game, this, 0x34, 0, FRAME)? as u32
    };
    g.set_u32(block(g)?.wrapping_add(0x10), clamp(size, 0xFFFF))?;
    let node = block(g)?;
    post_node(cpu, g, game, node, FRAME)?;
    let player = g.u32(at(0x20))?;
    if g.u8(player.wrapping_add(0x14))? == 0 {
        return Ok(());
    }
    let step = fp::load_single(g, g.u32(at(0x10))?.wrapping_add(0x3C))?;
    let elapsed = fp::add_single(step, fp::load_single(g, at(0x2C))?);
    fp::store_single(g, at(0x2C), elapsed)?;
    if elapsed > fp::load_single(g, player.wrapping_add(0x18))? {
        let object = g.u32(at(0x1C))?;
        let target = g.u32(g.u32(object)?.wrapping_add(0x1C))?;
        call(cpu, g, game, target, FRAME, &[u64::from(object)])?;
    }
    Ok(())
}

/// `sub_824C7A20(this)`: the block at `[this+0x508]`. When the owner is not moving
/// (`sub_824C72F0`) it is dropped ([`csis::drop_node`]). Otherwise: the skid counter `+0x5EC` rises
/// by 5 (to at most 45) while the owner's (`[+0x24]`) byte `+0x2B2` is set, else falls by 15 when
/// positive and is floored at 0; then `+0x20` = the owner's speed `+0xD0` × 0.08 held to 0..=1 ×
/// 10000 (0..=10000), `+0x14` 0x38(3) (0..=0x2000), `+4` 0x7FFF, `+8` 0x3C(4), `+0x10` 0x34(0)
/// (0..=0x10000), `+0xC` 0x3C(13), `+0x18`/`+0x1C` 0x40(11)/0x40(12) (0..=25000), `+0x2C` the counter
/// less the owner's `+0xE8` × -90 truncated (0..=90), `+0x28` the skid surface (`sub_824C7388`,
/// 0..=4), `+0x44` 0x3C(20) when `[+0x10]+0x48` is set, else 0 (the others 0..=0x7FFF); then post.
pub(crate) fn refresh_moving_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = |offset: u32| this.wrapping_add(offset);
    let first = g.u32(at(0x508))?;
    if first == 0 {
        return Ok(());
    }
    if call(cpu, g, game, OWNER_MOVING, FRAME, &[u64::from(this)])? as u8 == 0 {
        return csis::drop_node(cpu, g, game, at(0x508), FRAME);
    }
    let owner = g.u32(at(0x24))?;
    let speed = fp::load_single(g, owner.wrapping_add(0xD0))?;
    let skidding = g.u8(owner.wrapping_add(0x2B2))? != 0;
    let counter = g.u32(at(0x5EC))?;
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    let rate = held(fp::mul_single(speed, fp::load_single(g, SLOPE)?), zero, one);
    let curve = fp::fctiwz_low_word(fp::mul_single(rate, fp::load_single(g, TEN_THOUSAND)?));
    if skidding {
        let counter = counter.wrapping_add(5);
        g.set_u32(at(0x5EC), counter)?;
        if counter as i32 > 0x2D {
            g.set_u32(at(0x5EC), 0x2D)?;
        }
    } else if counter != 0 {
        if counter as i32 > 0 {
            g.set_u32(at(0x5EC), counter.wrapping_sub(0xF))?;
        }
        if (g.u32(at(0x5EC))? as i32) < 0 {
            g.set_u32(at(0x5EC), 0)?;
        }
    }
    g.set_u32(first.wrapping_add(0x20), clamp(curve, 0x2710))?;
    let block = |g: &Guest| g.u32(at(0x508));
    let value = ask(cpu, g, game, this, 0x38, 3, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x14), clamp(value as u32, 0x2000))?;
    g.set_u32(block(g)?.wrapping_add(4), 0x7FFF)?;
    let value = ask(cpu, g, game, this, 0x3C, 4, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(8), clamp(value as u32, 0x7FFF))?;
    let value = ask(cpu, g, game, this, 0x34, 0, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x10), clamp(value as u32, 0x1_0000))?;
    let value = ask(cpu, g, game, this, 0x3C, 0xD, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0xC), clamp(value as u32, 0x7FFF))?;
    let low = ask(cpu, g, game, this, 0x40, 0xB, FRAME)?;
    let high = ask(cpu, g, game, this, 0x40, 0xC, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x18), clamp(low as u32, 0x61A8))?;
    g.set_u32(block(g)?.wrapping_add(0x1C), clamp(high as u32, 0x61A8))?;
    let counter = g.u32(at(0x5EC))?;
    let turn = fp::load_single(g, g.u32(at(0x24))?.wrapping_add(0xE8))?;
    let turn = fp::fctiwz_low_word(fp::mul_single(turn, fp::load_single(g, MINUS_NINETY)?));
    g.set_u32(block(g)?.wrapping_add(0x2C), clamp(counter.wrapping_sub(turn), 0x5A))?;
    let surface = call(cpu, g, game, SKID_SURFACE, FRAME, &[u64::from(this)])?;
    g.set_u32(block(g)?.wrapping_add(0x28), clamp(surface as u32, 4))?;
    let mut value = 0;
    if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? != 0 {
        value = ask(cpu, g, game, this, 0x3C, 0x14, FRAME)?;
    }
    g.set_u32(block(g)?.wrapping_add(0x44), clamp(value as u32, 0x7FFF))?;
    let node = block(g)?;
    post_node(cpu, g, game, node, FRAME)
}

/// `sub_824CC7D8(this)`: the block at `[this+0x24]`, kept only while the player's (`[+0x20]`)
/// byte `+0x14C` or, with the bus configured (`[[+0x1C]+0x48]`) and `+0x14C` clear, byte `+0x136`
/// is set, and its mode (`+0x15C`; 0x22 by `+0x136`) is still `+0x34`; otherwise it is dropped
/// ([`csis::drop_node`]). The player's motion `+0x1E0` is copied to the frame (`sp+0x60`); each of
/// its first three elements, `|x|` over a span field × 1000 truncated (at most 1000; 0 below the
/// floor field's word; fields of `[[0x830CFDA4]+0x48]`) goes to `+0x28`, `+0x24`, `+0x20`, and the
/// player's `+0xDC` × 500 truncated to `+0x2C` (all 0..=1000). Then `+0x14` 0x38(2) (0..=0x2000),
/// `+4` 0x3C(1), `+0x10` 0x34(0) (0..=0x10000), `+8` 0x7FFF, `+0xC` 0, `+0x18` 0x40(3)
/// (0..=25000), `+0x1C` 0, `+0x44` whether the player's byte `+0xE0` is clear, `+0x6C` 0x3C(6) when
/// `[+0x10]+0x48` is set (else 0), `+0x54` 0x3C(8), `+0x5C` 0x3C(7) (0..=0x7FFF), `+0x34` this
/// object's `+0x48` (0..=1000); then post it.
pub(crate) fn refresh_motion_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    /// (element offset in the frame, floor key, span key).
    const AXES: [(u32, u64, u64); 3] = [
        (0x60, 0x5C73_CF6A_0D50_C8D8, 0x1494_BB20_854C_155C),
        (0x64, 0xEE15_7886_DE5D_3C97, 0x02D3_9586_635F_B1A3),
        (0x68, 0x9A03_1662_5B63_CD99, 0x8EDB_ACCB_A6FE_46AD),
    ];
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let player = g.u32(at(0x20))?;
    let primary = g.u8(player.wrapping_add(0x14C))? != 0;
    let mut mode = g.u32(player.wrapping_add(0x15C))?;
    let mut secondary = 0;
    if !primary && g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))? != 0 {
        secondary = g.u8(player.wrapping_add(0x136))?;
    }
    if secondary != 0 {
        mode = 0x22;
    }
    let active = primary || secondary != 0;
    if !active || mode != g.u32(at(0x34))? {
        return csis::drop_node(cpu, g, game, at(0x24), FRAME);
    }
    if g.u32(at(0x24))? == 0 {
        return Ok(());
    }
    copy_block(g, sp.wrapping_add(0x60), player.wrapping_add(0x1E0))?;
    let thousand = fp::load_single(g, THOUSAND)?;
    let mut levels = [0u32; 3];
    for (level, (offset, floor_key, span_key)) in levels.iter_mut().zip(AXES) {
        let holder = |g: &Guest| -> Result<u32> { g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x48)) };
        let floor = leaves::field_or_zero(g, game, holder(g)?, floor_key, 0)?;
        let span = leaves::field_or_zero(g, game, holder(g)?, span_key, 0)?;
        let x = fp::abs_double(fp::load_single(g, sp.wrapping_add(offset))?);
        let floor = g.u32(floor)?;
        let w = fp::fctiwz_low_word(fp::mul_single(fp::div_single(x, fp::load_single(g, span)?), thousand));
        let w = if w as i32 > 1000 { 1000 } else { w };
        // `subf ; xoris ; addc ; subfe ; and`: kept unless below the floor (signed).
        *level = if (w as i32) < (floor as i32) { 0 } else { w };
    }
    let player = g.u32(at(0x20))?;
    let block = |g: &Guest| g.u32(at(0x24));
    let spin = fp::mul_single(fp::load_single(g, player.wrapping_add(0xDC))?, fp::load_single(g, FIVE_HUNDRED)?);
    for (offset, level) in [(0x28, levels[0]), (0x24, levels[1]), (0x20, levels[2]), (0x2C, fp::fctiwz_low_word(spin))] {
        g.set_u32(block(g)?.wrapping_add(offset), clamp(level, 1000))?;
    }
    let value = ask(cpu, g, game, this, 0x38, 2, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x14), clamp(value as u32, 0x2000))?;
    let value = ask(cpu, g, game, this, 0x3C, 1, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(4), clamp(value as u32, 0x7FFF))?;
    let value = ask(cpu, g, game, this, 0x34, 0, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x10), clamp(value as u32, 0x1_0000))?;
    g.set_u32(block(g)?.wrapping_add(8), 0x7FFF)?;
    g.set_u32(block(g)?.wrapping_add(0xC), 0)?;
    let value = ask(cpu, g, game, this, 0x40, 3, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x18), clamp(value as u32, 0x61A8))?;
    g.set_u32(block(g)?.wrapping_add(0x1C), 0)?;
    let clear = g.u8(g.u32(at(0x20))?.wrapping_add(0xE0))? == 0;
    g.set_u32(block(g)?.wrapping_add(0x44), u32::from(clear))?;
    let mut value = 0;
    if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? != 0 {
        value = ask(cpu, g, game, this, 0x3C, 6, FRAME)?;
    }
    g.set_u32(block(g)?.wrapping_add(0x6C), clamp(value as u32, 0x7FFF))?;
    let value = ask(cpu, g, game, this, 0x3C, 8, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x54), clamp(value as u32, 0x7FFF))?;
    let value = ask(cpu, g, game, this, 0x3C, 7, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x5C), clamp(value as u32, 0x7FFF))?;
    let limit = g.u32(at(0x48))?;
    g.set_u32(block(g)?.wrapping_add(0x34), clamp(limit, 1000))?;
    let node = block(g)?;
    post_node(cpu, g, game, node, FRAME)
}

/// `sub_824E7CB0(this)`: while the bus is configured (`[[this+0x1C]+0x48]`), with the player's
/// (`[+0x20]`) speed `+0xD0`: the block at `[+0x24]` (when set) gets `+4` this `+0x2C` (0..=0x7FFF),
/// `+8` 0x34(0) (0..=0xFFFF), `+0xC` 0x38(2) (0..=0x2000), `+0x1C` 0, `+0x20` 0x3C(1)
/// (0..=0x7FFF), `+0x10` (speed × 3.6 − `+0x34`) / (`+0x38` − `+0x34`) held to 0..=1 × 1000
/// (0..=1000), then is posted. With byte `+0x80` set, the four words at `[+0x64]` become 0x3C(5) /
/// 32767 × `+0x84` / 32767, 0x38(3) / 4096, 0 and (speed × 3.6 − `+0x88`) / (`+0x8C` − `+0x88`)
/// held (by way of the frame). Then, with the speed now `+0xD4`, the block at `[+0x28]` (when set)
/// the same from `+0x30`, 0x38(3), 0x3C(4) and `+0x3C`/`+0x40` (`+0x44`/`+0x48` while the
/// player's byte `+0x2A4` is set), without `+8`; then posted.
pub(crate) fn refresh_speed_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xE0;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    if g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))? == 0 {
        return Ok(());
    }
    let speed = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(0xD0))?;
    let (thousand, kmh, one, zero) =
        (fp::load_single(g, THOUSAND)?, fp::load_single(g, KMH)?, fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    // `fmsubs ; fsubs ; fdivs` then held to 0..=1: where `speed` km/h sits between `low` and `high`.
    let between = |speed: f64, low: f64, high: f64| {
        held(fp::div_single(fp::fmsub_single(speed, kmh, low), fp::sub_single(high, low)), zero, one)
    };
    let first = g.u32(at(0x24))?;
    if first != 0 {
        g.set_u32(first.wrapping_add(4), clamp(g.u32(at(0x2C))?, 0x7FFF))?;
        let block = |g: &Guest| g.u32(at(0x24));
        let value = ask(cpu, g, game, this, 0x34, 0, FRAME)?;
        g.set_u32(block(g)?.wrapping_add(8), clamp(value as u32, 0xFFFF))?;
        let value = ask(cpu, g, game, this, 0x38, 2, FRAME)?;
        g.set_u32(block(g)?.wrapping_add(0xC), clamp(value as u32, 0x2000))?;
        g.set_u32(block(g)?.wrapping_add(0x1C), 0)?;
        let value = ask(cpu, g, game, this, 0x3C, 1, FRAME)?;
        g.set_u32(block(g)?.wrapping_add(0x20), clamp(value as u32, 0x7FFF))?;
        let b = block(g)?;
        let ratio = between(speed, fp::load_single(g, at(0x34))?, fp::load_single(g, at(0x38))?);
        g.set_u32(b.wrapping_add(0x10), clamp(fp::fctiwz_low_word(fp::mul_single(ratio, thousand)), 1000))?;
        let node = block(g)?;
        post_node(cpu, g, game, node, FRAME)?;
    }
    if g.u8(at(0x80))? != 0 {
        let ratio = between(speed, fp::load_single(g, at(0x88))?, fp::load_single(g, at(0x8C))?);
        g.set_u32(local(0x68), 0)?;
        fp::store_single(g, local(0x6C), ratio)?;
        let value = ask(cpu, g, game, this, 0x3C, 5, FRAME)?;
        let inverse = fp::load_single(g, PER_TOP)?;
        let gain = fp::mul_single(fp::load_single(g, at(0x84))?, fp::mul_single(single(value), inverse));
        fp::store_single(g, local(0x60), fp::mul_single(gain, inverse))?;
        let value = ask(cpu, g, game, this, 0x38, 3, FRAME)?;
        let out = g.u32(at(0x64))?;
        fp::store_single(g, local(0x64), fp::mul_single(single(value), fp::load_single(g, PER_4096)?))?;
        let words = [g.u32(local(0x6C))?, g.u32(local(0x60))?, g.u32(local(0x64))?, g.u32(local(0x68))?];
        for (offset, word) in [(8, words[3]), (4, words[2]), (0, words[1]), (0xC, words[0])] {
            g.set_u32(out.wrapping_add(offset), word)?;
        }
    }
    let speed = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(0xD4))?;
    let second = g.u32(at(0x28))?;
    if second == 0 {
        return Ok(());
    }
    g.set_u32(second.wrapping_add(4), clamp(g.u32(at(0x30))?, 0x7FFF))?;
    let block = |g: &Guest| g.u32(at(0x28));
    let value = ask(cpu, g, game, this, 0x38, 3, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0xC), clamp(value as u32, 0x2000))?;
    g.set_u32(block(g)?.wrapping_add(0x1C), 0)?;
    let value = ask(cpu, g, game, this, 0x3C, 4, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x20), clamp(value as u32, 0x7FFF))?;
    let alternate = g.u8(g.u32(at(0x20))?.wrapping_add(0x2A4))? != 0;
    let (low, high) = if alternate { (0x44, 0x48) } else { (0x3C, 0x40) };
    let ratio = between(speed, fp::load_single(g, at(low))?, fp::load_single(g, at(high))?);
    g.set_u32(block(g)?.wrapping_add(0x10), clamp(fp::fctiwz_low_word(fp::mul_single(ratio, thousand)), 1000))?;
    let node = block(g)?;
    post_node(cpu, g, game, node, FRAME)
}

/// `sub_824D6478(this)`: when the block at `[this+0x2C]` exists. The sensor's (`[+0x1C]`) `+0x94`
/// is kept at `+0x38` and, × 0.05 held to 0..=1 × 32767 (0..=0x7FFF), goes to the `+0xC` object
/// as id 0 ([`objects::tell`]). The sweep `+0x3C` advances by `+0x54` × `+0x40` × the owner's
/// (`[+0x10]`) level (kept at `+0x44`), turning `+0x40` to -1 above `+0x50` and to 1 below its
/// negation. The tracked value `+0x34` moves toward `+0x38` × `+0x4C` over the first multiple of
/// `+0x64` (1..=`+0x68`) above `+0x38`, plus the sweep, clamped to `+0x48..=+0x4C`: in one step
/// within ±(`+0x60` × level), else by `+0x58`/`+0x5C` times that step (`+0x74`/`+0x78` = 3); then
/// it is clamped again. The block gets `+4` the tracked value (0..=10000), `+8`/`+0xC` getters
/// 0x3C(3)/0x3C(4) less their share of `+0x70` × the cosine between the sensor's facing (`+0x70`)
/// and its offset from the listener (`+0x30`) × -1/32767, `+0x10`/`+0x14` 0x3C(5), `+0x34`
/// 0x3C(9) (all 0..=0x7FFF), `+0x18`/`+0x1C` 0x34(0)/0x34(1) (0..=0x10000), `+0x20` 0x34(2)
/// (0..=0xFFFF), `+0x24` 0x38(6) (0..=0x3FFF), `+0x28` 0x40(7) and `+0x2C` 0x40(8) (0..=25000),
/// `+0x40` the sensor's `+0x90` × 3000 (±0x7FFF), `+0x48` 1 / -1 while `+0x78` / `+0x74` count
/// down (else 0), `+0x38` the kept `+0x38` × 2000 (0..=0x7FFF); then it is posted.
pub(crate) fn refresh_tracking_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    if g.u32(at(0x2C))? == 0 {
        return Ok(());
    }
    let reading = fp::load_single(g, g.u32(at(0x1C))?.wrapping_add(0x94))?;
    let scaled = fp::mul_single(reading, fp::load_single(g, TWENTIETH)?);
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    fp::store_single(g, at(0x38), reading)?;
    let level = fp::fctiwz_low_word(fp::mul_single(held(scaled, zero, one), fp::load_single(g, FULL_SCALE)?));
    objects::tell(cpu, g, game, this, 0, u64::from(clamp(level, 0x7FFF)), FRAME)?;

    let rate = fp::mul_single(fp::load_single(g, at(0x54))?, fp::load_single(g, at(0x40))?);
    let (sweep, edge) = (fp::load_single(g, at(0x3C))?, fp::load_single(g, at(0x50))?);
    let minus_one = fp::load_single(g, MINUS_ONE)?;
    let owner_level = fp::load_single(g, g.u32(at(0x10))?.wrapping_add(0x3C))?;
    fp::store_single(g, at(0x44), owner_level)?;
    let sweep = fp::fmadd_single(rate, owner_level, sweep);
    fp::store_single(g, at(0x3C), sweep)?;
    if sweep > edge {
        fp::store_single(g, at(0x40), minus_one)?;
    } else if sweep < fp::neg_double(edge) {
        fp::store_single(g, at(0x40), one)?;
    }

    let mut boundary = zero;
    if g.u32(at(0x68))? as i32 >= 1 {
        let (width, value) = (fp::load_single(g, at(0x64))?, fp::load_single(g, at(0x38))?);
        let mut k = 1u32;
        loop {
            boundary = fp::mul_single(fp::word_to_single(k), width);
            if value < boundary {
                break;
            }
            k = k.wrapping_add(1);
            if k as i32 > g.u32(at(0x68))? as i32 {
                break;
            }
        }
    }
    let high = fp::load_single(g, at(0x4C))?;
    let span = fp::mul_single(fp::load_single(g, at(0x38))?, high);
    let sweep = fp::load_single(g, at(0x3C))?;
    let step = fp::mul_single(fp::load_single(g, at(0x60))?, fp::load_single(g, at(0x44))?);
    let low = fp::load_single(g, at(0x48))?;
    let target = fp::add_single(fp::div_single(span, boundary), sweep);
    let target = if target > low { if target < high { target } else { high } } else { low };
    let current = fp::load_single(g, at(0x34))?;
    let delta = fp::sub_single(target, current);
    if delta > fp::neg_double(step) {
        if delta < step {
            fp::store_single(g, at(0x34), target)?;
        } else {
            fp::store_single(g, at(0x34), fp::fmadd_single(fp::load_single(g, at(0x58))?, step, current))?;
            g.set_u32(at(0x74), 3)?;
        }
    } else {
        fp::store_single(g, at(0x34), fp::nmsub_single(fp::load_single(g, at(0x5C))?, step, current))?;
        g.set_u32(at(0x78), 3)?;
    }
    let tracked = fp::load_single(g, at(0x34))?;
    if !(tracked > low) {
        fp::store_single(g, at(0x34), low)?;
    } else if !(tracked < high) {
        fp::store_single(g, at(0x34), high)?;
    }

    let near = ask(cpu, g, game, this, 0x3C, 3, FRAME)?;
    let far = ask(cpu, g, game, this, 0x3C, 4, FRAME)?;
    let shared = ask(cpu, g, game, this, 0x3C, 5, FRAME)?;
    let block = |g: &Guest| g.u32(at(0x2C));
    let tracked = fp::fctiwz_low_word(fp::load_single(g, at(0x34))?);
    g.set_u32(block(g)?.wrapping_add(4), clamp(tracked, 0x2710))?;
    let count = single(u64::from(g.u32(at(0x70))?));
    let sensor = g.u32(at(0x1C))?;
    let listener = g.u32(LISTENER)?;
    // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
    let cosine = unsafe {
        let position = vmx::lvx128_ps(g, sensor.wrapping_add(0x30))?;
        let facing = vmx::lvx128_ps(g, sensor.wrapping_add(0x70))?;
        let away = vmx::vsubfp(position, vmx::lvx128_ps(g, listener)?);
        let facing = vmx::vmulfp(facing, sfx3::rsqrt(vmx::vmsum3fp(facing, facing)));
        let away = vmx::vmulfp(away, sfx3::rsqrt(vmx::vmsum3fp(away, away)));
        vmx::stvx128_ps(g, sp.wrapping_add(0x50), vmx::vmsum3fp(away, facing))?;
        fp::load_single(g, sp.wrapping_add(0x50))?
    };
    let share = fp::mul_single(count, cosine);
    let negated = fp::mul_single(share, minus_one);
    let k = fp::load_single(g, MINUS_PER_TOP)?;
    let far_cut = fp::fctiwz_low_word(fp::mul_single(fp::mul_single(single(far), share), k));
    let near_cut = fp::fctiwz_low_word(fp::mul_single(fp::mul_single(negated, single(near)), k));
    let far_level = (far as u32).wrapping_sub(far_cut);
    // `subf.`: the record form compares the low word, as the interpreter does.
    let near_level = (near as u32).wrapping_sub(near_cut);
    let b = g.u32(at(0x2C))?;
    g.set_u32(b.wrapping_add(8), clamp(near_level, 0x7FFF))?;
    g.set_u32(block(g)?.wrapping_add(0xC), clamp(far_level, 0x7FFF))?;
    g.set_u32(block(g)?.wrapping_add(0x10), clamp(shared as u32, 0x7FFF))?;
    g.set_u32(block(g)?.wrapping_add(0x14), clamp(shared as u32, 0x7FFF))?;
    let value = ask(cpu, g, game, this, 0x3C, 9, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x34), clamp(value as u32, 0x7FFF))?;
    for (id, offset, hi) in [(0, 0x18, 0x1_0000), (1, 0x1C, 0x1_0000), (2, 0x20, 0xFFFF)] {
        let value = ask(cpu, g, game, this, 0x34, id, FRAME)?;
        g.set_u32(block(g)?.wrapping_add(offset), clamp(value as u32, hi))?;
    }
    let width = single(ask(cpu, g, game, this, 0x38, 6, FRAME)?);
    let low = ask(cpu, g, game, this, 0x40, 7, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x24), clamp(fp::fctiwz_low_word(width), 0x3FFF))?;
    g.set_u32(block(g)?.wrapping_add(0x28), clamp(fp::fctiwz_low_word(single(low)), 0x61A8))?;
    let value = ask(cpu, g, game, this, 0x40, 8, FRAME)?;
    g.set_u32(block(g)?.wrapping_add(0x2C), clamp(value as u32, 0x61A8))?;
    let tilt = fp::load_single(g, g.u32(at(0x1C))?.wrapping_add(0x90))?;
    let b = block(g)?;
    let tilt = fp::fctiwz_low_word(fp::mul_single(tilt, fp::load_single(g, THREE_THOUSAND)?));
    g.set_u32(b.wrapping_add(0x40), (tilt as i32).clamp(-0x7FFF, 0x7FFF) as u32)?;
    if g.u32(at(0x78))? as i32 > 0 {
        g.set_u32(block(g)?.wrapping_add(0x48), 1)?;
        let left = g.u32(at(0x78))?;
        g.set_u32(at(0x78), left.wrapping_sub(1))?;
    } else if g.u32(at(0x74))? as i32 > 0 {
        g.set_u32(block(g)?.wrapping_add(0x48), u32::MAX)?;
        let left = g.u32(at(0x74))?;
        g.set_u32(at(0x74), left.wrapping_sub(1))?;
    } else {
        g.set_u32(block(g)?.wrapping_add(0x48), 0)?;
    }
    let kept = fp::load_single(g, at(0x38))?;
    let b = block(g)?;
    let kept = fp::fctiwz_low_word(fp::mul_single(kept, fp::load_single(g, TWO_THOUSAND)?));
    g.set_u32(b.wrapping_add(0x38), clamp(kept, 0x7FFF))?;
    let node = block(g)?;
    post_node(cpu, g, game, node, FRAME)
}

// ------------------------------------------------------------------------------ posted levels

/// `sub_824CDD28(this, index, on, flag)`. With `*flag` clear and `on` (low byte) set: set the
/// flag; the player's (`[+0x20]`) speed `+0xD0` over field `0x4890392C_91829954` of
/// `[[0x830CFDA4]+0x50]` × 3.6, held to 0..=1 (at most 0.26 for index 2), opens the pair
/// (`sub_824CEAF0(this, index, a, b, x × (1 − that))` from `+0x24`/`+0x2C`/`+0x34` or, by the
/// toggle `+0x60` it flips, `+0x28`/`+0x30`/`+0x38`); then, while `[+0x10]+0x48` is set, 0x3C(4)
/// / 32767 is posted as id 0 to `[[+0x40]+0xC]` ([`objects::post`]) inside the bus lock. With the
/// flag set, the slot `[this + (index + 0x15)×4]`: released (`sub_824CEF60`) and the flag cleared
/// when `on` is clear, released when its byte `+0x47` is 2, else published (`sub_824CEE00`) with
/// 0x3C(1) (or 0x3C(5)/(6)/(7) by the player's `+0x154`/`+0x134`/`+0x2F8`) / 32767 and 0x38(2) /
/// 4096.
pub(crate) fn toggle_pair(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u64, on: u64, flag: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    const RATIO_KEY: u64 = 0x4890_392C_9182_9954;
    let at = |offset: u32| this.wrapping_add(offset);
    let on = on as u8 != 0;
    let inverse = |g: &Guest| fp::load_single(g, PER_TOP);
    if g.u8(flag)? == 0 {
        if !on {
            return Ok(());
        }
        g.set_u8(flag, 1)?;
        let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x50))?;
        let ratio = fp::load_single(g, leaves::field_or_zero(g, game, holder, RATIO_KEY, 0)?)?;
        let speed = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(0xD0))?;
        let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
        let mut share = held(fp::mul_single(fp::div_single(speed, ratio), fp::load_single(g, KMH)?), zero, one);
        if index as u32 == 2 {
            let cap = fp::load_single(g, SKID_CAP)?;
            if share > cap {
                share = cap;
            }
        }
        let first = g.u8(at(0x60))? != 0;
        let (a, b, x) = if first { (0x24, 0x2C, 0x34) } else { (0x28, 0x30, 0x38) };
        let (a, b, x) = (g.u32(at(a))?, g.u32(at(b))?, fp::load_single(g, at(x))?);
        g.set_u8(at(0x60), u8::from(!first))?;
        cpu.f[1] = fp::mul_single(x, fp::sub_single(one, share));
        call(cpu, g, game, OPEN_PAIR, FRAME, &[u64::from(this), index, u64::from(a), u64::from(b)])?;
        if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? == 0 {
            return Ok(());
        }
        let value = ask(cpu, g, game, this, 0x3C, 4, FRAME)?;
        let level = fp::mul_single(single(value), inverse(g)?);
        objects::lock(cpu, g, game, objects::ENTER, value, FRAME)?;
        let module = g.u32(g.u32(at(0x40))?.wrapping_add(0xC))?;
        let r3 = objects::post(cpu, g, game, module, 0, level, FRAME)?;
        return objects::lock(cpu, g, game, objects::LEAVE, r3, FRAME);
    }
    let slot = g.u32(this.wrapping_add((index as u32).wrapping_add(0x15) << 2))?;
    if !on {
        if slot != 0 {
            call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(this), index])?;
        }
        return g.set_u8(flag, 0);
    }
    if slot == 0 {
        return Ok(());
    }
    if g.u8(slot.wrapping_add(0x47))? == 2 {
        return call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(this), index]).map(drop);
    }
    let value = ask(cpu, g, game, this, 0x3C, 1, FRAME)?;
    let player = g.u32(at(0x20))?;
    let mut level = fp::mul_single(single(value), inverse(g)?);
    let alternate = if g.u8(player.wrapping_add(0x154))? != 0 {
        Some(5)
    } else if g.u8(player.wrapping_add(0x134))? != 0 {
        Some(6)
    } else if g.u8(player.wrapping_add(0x2F8))? != 0 {
        Some(7)
    } else {
        None
    };
    if let Some(id) = alternate {
        let value = ask(cpu, g, game, this, 0x3C, id, FRAME)?;
        level = fp::mul_single(single(value), inverse(g)?);
    }
    let value = ask(cpu, g, game, this, 0x38, 2, FRAME)?;
    cpu.f[2] = fp::mul_single(single(value), fp::load_single(g, PER_4096)?);
    cpu.f[1] = level;
    call(cpu, g, game, PUBLISH_PAIR, FRAME, &[u64::from(this), index]).map(drop)
}

/// `sub_824D42C8(this)`: unless the kind `+0x40` is 0: the timing bound by the key `+0x30`
/// (`sub_824D2F88` into the frame at `sp+0x60`) scales 0x3C(0) / 32767. Kinds 2 and 3 with a
/// block at `[+0x4C]` set its `+4` and `+0x24` to 0x3C(1) × `+0x74` truncated (0..=0x7FFF) and post
/// it. Then, inside the bus lock, the three modules of `[+0x38]` get, as id 0 ([`objects::post`]),
/// the scaled level (`+0xC`), 0x38(2) / 4096 (`+8`) and 0x40(3) (`+0x10`). The bound collection is
/// released after (`sub_82B69978`).
pub(crate) fn post_bound_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    if g.u32(at(0x40))? == 0 {
        return Ok(());
    }
    let value = ask(cpu, g, game, this, 0x3C, 0, FRAME)?;
    let key = g.u64(at(0x30))?;
    let level = fp::mul_single(single(value), fp::load_single(g, PER_TOP)?);
    call(cpu, g, game, BIND_TIMING, FRAME, &[u64::from(sp.wrapping_add(0x60)), key])?;
    let timing = g.u32(sp.wrapping_add(0x64))?;
    let kind = g.u32(at(0x40))? as i32;
    let level = fp::mul_single(fp::load_single(g, timing)?, level);
    if (kind == 3 || kind == 2) && g.u32(at(0x4C))? != 0 {
        let value = ask(cpu, g, game, this, 0x3C, 1, FRAME)?;
        let gain = fp::fctiwz_low_word(fp::mul_single(fp::load_single(g, at(0x74))?, single(value)));
        g.set_u32(g.u32(at(0x4C))?.wrapping_add(4), clamp(gain, 0x7FFF))?;
        g.set_u32(g.u32(at(0x4C))?.wrapping_add(0x24), clamp(gain, 0x7FFF))?;
        let node = g.u32(at(0x4C))?;
        post_node(cpu, g, game, node, FRAME)?;
    }
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, objects::ENTER, r3, FRAME)?;
    let module = |g: &Guest, offset: u32| -> Result<u32> { g.u32(g.u32(at(0x38))?.wrapping_add(offset)) };
    objects::post(cpu, g, game, module(g, 0xC)?, 0, level, FRAME)?;
    let value = ask(cpu, g, game, this, 0x38, 2, FRAME)?;
    let pitch = fp::mul_single(single(value), fp::load_single(g, PER_4096)?);
    objects::post(cpu, g, game, module(g, 8)?, 0, pitch, FRAME)?;
    let value = ask(cpu, g, game, this, 0x40, 3, FRAME)?;
    let r3 = objects::post(cpu, g, game, module(g, 0x10)?, 0, single(value), FRAME)?;
    objects::lock(cpu, g, game, objects::LEAVE, r3, FRAME)?;
    let bound = g.u32(sp.wrapping_add(0x60))?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ splice groups

/// Whether a splice group still has a voice ([`ANY_EARLY`], low byte).
fn alive(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, group: u32, frame: u32) -> Result<bool> {
    Ok(call(cpu, g, game, ANY_EARLY, frame, &[u64::from(group)])? as u8 != 0)
}

/// The rest of a `sub_824BE1B8` group's params (`sp+0x70` and `+0x84` already set): getter 0x38(1)
/// / 4096 at `+0x74`, 0x34(0) × 0.0054932 at `+0x78`, the owner's (`[+0x10]`) level at `+0x7C` and
/// at `+0x80` 1 when `bus` and the bus is configured (`[[+0x1C]+0x48]`), else 0; then tick the
/// group at `this + slot` from them ([`TICK_VOICES`]).
fn tick_group(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32, bus: bool, sp: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let local = |offset: u32| sp.wrapping_add(offset);
    let value = ask(cpu, g, game, this, 0x38, 1, FRAME)?;
    fp::store_single(g, local(0x74), fp::mul_single(single(value), fp::load_single(g, PER_4096)?))?;
    let value = ask(cpu, g, game, this, 0x34, 0, FRAME)?;
    let configured = bus && g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))? != 0;
    fp::store_single(g, local(0x7C), fp::load_single(g, g.u32(this.wrapping_add(0x10))?.wrapping_add(0x3C))?)?;
    fp::store_single(g, local(0x78), fp::mul_single(single(value), fp::load_single(g, SPREAD)?))?;
    fp::store_single(g, local(0x80), fp::load_single(g, if configured { ONE } else { ZERO })?)?;
    let group = g.u32(this.wrapping_add(slot))?;
    call(cpu, g, game, TICK_VOICES, FRAME, &[u64::from(group), u64::from(local(0x70))]).map(drop)
}

/// A `sub_824BE1B8` group at `this + slot` led by getter 0x3C(`id`) / 32767: freed with its
/// children and cleared once spent, else ticked ([`tick_group`]).
#[allow(clippy::too_many_arguments)]
fn getter_group(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32, id: u64, bus: bool, sp: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let group = g.u32(this.wrapping_add(slot))?;
    if group == 0 {
        return Ok(());
    }
    if !alive(cpu, g, game, group, FRAME)? {
        call(cpu, g, game, FREE_WITH_CHILDREN, FRAME, &[u64::from(group)])?;
        return g.set_u32(this.wrapping_add(slot), 0);
    }
    fp::store_single(g, sp.wrapping_add(0x84), fp::load_single(g, ONE)?)?;
    let value = ask(cpu, g, game, this, 0x3C, id, FRAME)?;
    fp::store_single(g, sp.wrapping_add(0x70), fp::mul_single(single(value), fp::load_single(g, PER_TOP)?))?;
    tick_group(cpu, g, game, this, slot, bus, sp)
}

/// A `sub_824BE1B8` bank at `this + base` (`-4` its group, `+0..+8` the count's arguments, `+0xC`
/// a list): once spent, the group is freed with its children, the list released
/// (`sub_82489058`) and the bank reset to 0, 5, 3, 0, 0, 0; else it is ticked ([`tick_group`]) led
/// by the scaled count (`sub_824BEA80(this, +0, kind or +4, +8)`) / 32767.
fn bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, base: u32, kind: Option<u32>, sp: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let at = |offset: u32| this.wrapping_add(base).wrapping_add(offset);
    let slot = base.wrapping_sub(4);
    let group = g.u32(this.wrapping_add(slot))?;
    if group == 0 {
        return Ok(());
    }
    if !alive(cpu, g, game, group, FRAME)? {
        call(cpu, g, game, FREE_WITH_CHILDREN, FRAME, &[u64::from(group)])?;
        call(cpu, g, game, RELEASE_FIRST, FRAME, &[u64::from(at(0xC))])?;
        for (offset, word) in [(-4i32, 0), (4, 3), (0, 5), (8, 0), (0xC, 0), (0x10, 0)] {
            g.set_u32(at(offset as u32), word)?;
        }
        return Ok(());
    }
    let third = g.u32(at(8))?;
    let second = match kind {
        Some(kind) => kind,
        None => g.u32(at(4))?,
    };
    fp::store_single(g, sp.wrapping_add(0x84), fp::load_single(g, ONE)?)?;
    let first = g.u32(at(0))?;
    let count = call(cpu, g, game, SCALED_COUNT, FRAME, &[u64::from(this), u64::from(first), u64::from(second), u64::from(third)])?;
    fp::store_single(g, sp.wrapping_add(0x70), fp::mul_single(single(count), fp::load_single(g, PER_TOP)?))?;
    tick_group(cpu, g, game, this, slot, true, sp)
}

/// `sub_824BE1B8(this)`: tick or free this object's splice groups, all with params built at
/// `sp+0x70` ([`tick_group`]): `+0x3C` led by 0x3C(2) × a field of `[[0x830CFDA4]+0x18]`
/// (`0x8BF3668C_F7994CD4`, or `0x212B6F75_D11AA39B` once `+0x44` is set; element `+0x40`)
/// truncated, / 32767 (spent: freed, `sub_82489058(this+0x48)`, `+0x3C..=+0x4C` zeroed); `+0x60`
/// led by 0x3C(7) (no bus level); the four banks at `+0x90 + 0x18k` and the one at `+0xF0` (kind
/// 2) ([`bank`]); `+0x34` and `+0x38` led by 0x3C(12) / 0x3C(13); then the sound at `+0x1F0`
/// ([`sounds::tick_getter_sound_in`], getters 3, 1, 15). Last, a positive `+0x7C` falls by the
/// owner's (`[+0x10]`) level.
pub(crate) fn tick_groups(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let group = g.u32(at(0x3C))?;
    if group != 0 {
        if !alive(cpu, g, game, group, FRAME)? {
            call(cpu, g, game, FREE_WITH_CHILDREN, FRAME, &[u64::from(group)])?;
            call(cpu, g, game, RELEASE_FIRST, FRAME, &[u64::from(at(0x48))])?;
            for offset in [0x3C, 0x40, 0x44, 0x48, 0x4C] {
                g.set_u32(at(offset), 0)?;
            }
        } else {
            let value = ask(cpu, g, game, this, 0x3C, 2, FRAME)?;
            let key = if g.u32(at(0x44))? == 0 { 0x8BF3_668C_F799_4CD4 } else { 0x212B_6F75_D11A_A39B };
            let index = g.u32(at(0x40))?;
            let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x18))?;
            let scale = fp::load_single(g, leaves::field_or_zero(g, game, holder, key, index)?)?;
            let truncated = fp::fctiwz_low_word(fp::mul_single(single(value), scale));
            fp::store_single(g, sp.wrapping_add(0x84), fp::load_single(g, ONE)?)?;
            let led = fp::mul_single(fp::word_to_single(truncated), fp::load_single(g, PER_TOP)?);
            fp::store_single(g, sp.wrapping_add(0x70), led)?;
            tick_group(cpu, g, game, this, 0x3C, true, sp)?;
        }
    }
    getter_group(cpu, g, game, this, 0x60, 7, false, sp)?;
    for k in 0..4 {
        bank(cpu, g, game, this, 0x90 + 0x18 * k, None, sp)?;
    }
    bank(cpu, g, game, this, 0xF0, Some(2), sp)?;
    getter_group(cpu, g, game, this, 0x34, 0xC, true, sp)?;
    getter_group(cpu, g, game, this, 0x38, 0xD, true, sp)?;
    sounds::tick_getter_sound_in(cpu, g, game, this, 0x1F0, [3, 1, 15], FRAME, 0x70)?;
    let left = fp::load_single(g, at(0x7C))?;
    if left > fp::load_single(g, ZERO)? {
        let level = fp::load_single(g, g.u32(at(0x10))?.wrapping_add(0x3C))?;
        fp::store_single(g, at(0x7C), fp::sub_single(left, level))?;
    }
    Ok(())
}

/// One sound of `sub_824C42A8` in `slot`: once its group (`+4`) has no voice left it is destroyed
/// (virtual 0 with 1) and cleared; otherwise it is ticked and posted (`sub_82498140`) with params
/// at `params`: 0x3C(1) / 32767 × the single at `this + scales`, 0x38(2) / 4096 × the one 8 after,
/// 0x34(0) × 0.0054932, the owner's level, 0, 1; and the value 0x3C(5) / 32767.
fn scaled_sound(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32, scales: u32, params: u32) -> Result<()> {
    const FRAME: u32 = 0x130;
    let at = |offset: u32| this.wrapping_add(offset);
    let sound = g.u32(at(slot))?;
    if sound == 0 {
        return Ok(());
    }
    // `sub_82975BF0` keeps r6 (the 0 it tests) and r7 (the sound) as the original relies on.
    let group = g.u32(sound.wrapping_add(4))?;
    if group == 0 || !alive(cpu, g, game, group, FRAME)? {
        let target = g.u32(g.u32(sound)?)?;
        call(cpu, g, game, target, FRAME, &[u64::from(sound), 1])?;
        return g.set_u32(at(slot), 0);
    }
    let inverse = fp::load_single(g, PER_TOP)?;
    let value = ask(cpu, g, game, this, 0x3C, 1, FRAME)?;
    let first = fp::mul_single(fp::load_single(g, at(scales))?, fp::mul_single(single(value), inverse));
    let value = ask(cpu, g, game, this, 0x34, 0, FRAME)?;
    let spread = fp::mul_single(single(value), fp::load_single(g, SPREAD)?);
    let value = ask(cpu, g, game, this, 0x38, 2, FRAME)?;
    let scale = fp::load_single(g, at(scales.wrapping_add(8)))?;
    let level = fp::load_single(g, g.u32(at(0x10))?.wrapping_add(0x3C))?;
    let local = |offset: u32| params.wrapping_add(offset);
    fp::store_single(g, local(0xC), level)?;
    fp::store_single(g, local(0x14), fp::load_single(g, ONE)?)?;
    fp::store_single(g, local(0), first)?;
    fp::store_single(g, local(8), spread)?;
    fp::store_single(g, local(0x10), fp::load_single(g, ZERO)?)?;
    fp::store_single(g, local(4), fp::mul_single(scale, fp::mul_single(single(value), fp::load_single(g, PER_4096)?)))?;
    let value = ask(cpu, g, game, this, 0x3C, 5, FRAME)?;
    let sound = g.u32(at(slot))?;
    let words = [g.u64(local(0))?, g.u64(local(8))?, g.u64(local(0x10))?];
    cpu.f[1] = fp::mul_single(single(value), inverse);
    call(cpu, g, game, TICK_AND_POST, FRAME, &[u64::from(sound), words[0], words[1], words[2]]).map(drop)
}

/// `sub_824C42A8(this)`: the four sounds at `+0x3C..=+0x48` ([`scaled_sound`]), in the order
/// `+0x3C`, `+0x44`, `+0x40`, `+0x48`, scaled by the singles at `+0x64`, `+0x68`, `+0x7C`,
/// `+0x80` (and 8 after each); params at `sp+0x90` for the first of each pair, `sp+0xB0` for the
/// second.
pub(crate) fn tick_scaled_sounds(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x130;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 0..2 {
        scaled_sound(cpu, g, game, this, 0x3C + 4 * k, 0x64 + 0x18 * k, sp.wrapping_add(0x90))?;
        scaled_sound(cpu, g, game, this, 0x44 + 4 * k, 0x68 + 0x18 * k, sp.wrapping_add(0xB0))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ player nodes

/// `sub_824F7D10(this)`: after `sub_828DEE58(this)` (its `f1` passed on) and
/// `sub_824F8068(this, count)` (`count` = `[0x83083C38]+0x2F07C` while the root's `+0x230` is 1,
/// else 0), each of the `count` 0x220-byte player records from `[0x83083C38]+0x2F160`: the first
/// node on the list at `[+0x10]` (linked through `+4`) that is on (`+0x34`) with the record's
/// channel (bits 16..19 of `+0x98`) as its `+0x40` is kept when its `+0x4C`/`+0x50` still hold
/// the record's slot (bits 9..15 of `+0x98`, or `sub_824A9DC8` of `+0x214` and bit 8 of `+0xA8`
/// when `+0x214` is positive) and `+0x214`: it takes the record's index (`+0x44`), top bit
/// (`+0x48`) and first 16 bytes (`+0x80`). Otherwise that node is stopped (virtual 0x1C) and
/// virtual 0xC of `this` makes one for the record, whose own virtual 0xC gets the record's
/// parameters built in the frame at `sp+0x50`: channel, index, top bit, slot, `+0x214`, five
/// fields of `[+0x24]` rebound to the slot's collection (keys at `[0x830CFDDC]`), one more and
/// `[[+0x28]+4]`, a single of `[+0x24]`, the slot's scale (`sub_824A9E48`), 2 and the record's
/// first 16 bytes.
pub(crate) fn sync_player_nodes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x120;
    const CLASS: u64 = 0xD3B2_C1F3_6DA3_B433;
    const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
    const GAIN_KEY: u64 = 0xA272_15A9_0913_5B62;
    const GETTERS: [(u32, u32); 5] = [(0x8248_3A88, 0x64), (0x8248_3980, 0x68), (0x8248_3A30, 0x6C), (0x8248_3928, 0x70), (0x8248_39D8, 0x74)];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let collection = this.wrapping_add(0x24);
    call(cpu, g, game, ADVANCE_LISTED, FRAME, &[u64::from(this)])?;
    let root = g.u32(ROOT)?;
    let players = g.u32(WORLD)?.wrapping_add(0x2_F070);
    let selected = g.u32(root.wrapping_add(0x230))?;
    let listed = g.u32(players.wrapping_add(0xC))?;
    let count = if selected == 1 { listed } else { 0 };
    call(cpu, g, game, UPDATE_ACTIVE_SLOT, FRAME, &[u64::from(this), u64::from(count)])?;
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    // The slot a record plays in (its `+0x214`, when positive, picks one through `sub_824A9DC8`).
    let slot_of = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, record: u32| -> Result<(u64, u32)> {
        let extra = g.u32(record.wrapping_add(0x214))?;
        let slot = u64::from((g.u32(record.wrapping_add(0x98))? >> 9) & 0x7F);
        if (extra as i32) <= 0 {
            return Ok((slot, extra));
        }
        let alternate = (g.u32(record.wrapping_add(0xA8))? >> 8) & 1;
        Ok((call(cpu, g, game, KIND_SLOT, FRAME, &[slot, u64::from(extra), u64::from(alternate)])?, extra))
    };
    for index in 0..(count as i32).max(0) as u32 {
        let record = players.wrapping_add(0xF0).wrapping_add(index.wrapping_mul(0x220));
        let mut node = g.u32(this.wrapping_add(0x10))?;
        while node != 0 {
            if g.u8(node.wrapping_add(0x34))? != 0 && g.u32(node.wrapping_add(0x40))? == (g.u32(record.wrapping_add(0x98))? >> 16) & 0xF {
                break;
            }
            node = g.u32(node.wrapping_add(4))?;
        }
        if node != 0 {
            let (slot, extra) = slot_of(cpu, g, game, record)?;
            if g.u32(node.wrapping_add(0x4C))? == slot as u32 && g.u32(node.wrapping_add(0x50))? == extra {
                g.set_u32(node.wrapping_add(0x44), index)?;
                let top = g.u32(record.wrapping_add(0x98))? >> 31;
                g.set_u8(node.wrapping_add(0x48), top as u8)?;
                copy_block(g, node.wrapping_add(0x80), record)?;
                continue;
            }
            let target = g.u32(g.u32(node)?.wrapping_add(0x1C))?;
            call(cpu, g, game, target, FRAME, &[u64::from(node), u64::from(extra)])?;
        }
        let target = g.u32(g.u32(this)?.wrapping_add(0xC))?;
        let made = call(cpu, g, game, target, FRAME, &[u64::from(this), u64::from(record)])?;
        if made as u32 == 0 {
            continue;
        }
        g.set_u32(local(0x50), u32::MAX)?;
        fp::store_single(g, local(0x84), zero)?;
        g.set_u8(local(0x58), 0)?;
        fp::store_single(g, local(0x88), one)?;
        g.set_u32(local(0x5C), 0x27)?;
        g.set_u32(local(0x60), u32::MAX)?;
        g.fill(local(0x90) & !15, 0, 16)?;
        for offset in (0x64..=0x80).step_by(4) {
            g.set_u32(local(offset), 0)?;
        }
        g.set_u32(local(0x8C), 2)?;
        g.set_u32(local(0x54), index)?;
        let top = g.u32(record.wrapping_add(0x98))? >> 31;
        g.set_u8(local(0x58), top as u8)?;
        let channel = u32::from(g.u16(record.wrapping_add(0x98))?) & 0xF;
        g.set_u32(local(0x50), channel)?;
        let (slot, _) = slot_of(cpu, g, game, record)?;
        g.set_u32(local(0x5C), slot as u32)?;
        let extra = g.u32(record.wrapping_add(0x214))?;
        g.set_u32(local(0x60), extra)?;
        let keys = g.u32(SLOT_KEYS)?;
        copy_block(g, local(0x90), record)?;
        let key = match g.u64(keys.wrapping_add((slot as u32).wrapping_add(0x37CF) << 3))? {
            0 => DEFAULT_KEY,
            key => key,
        };
        let bound = call(cpu, g, game, COLLECTION_OF, FRAME, &[CLASS, key])?;
        call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(collection), bound])?;
        let field = call(cpu, g, game, PLAYER_FIELD, FRAME, &[u64::from(collection)])? as u32;
        let word = g.u32(field)?;
        let link = g.u32(this.wrapping_add(0x28))?;
        g.set_u32(local(0x7C), word)?;
        let word = g.u32(link.wrapping_add(4))?;
        g.set_u32(local(0x80), word)?;
        let gain = fp::load_single(g, objects::field(g, game, g.u32(collection)?, GAIN_KEY)?)?;
        fp::store_single(g, local(0x84), gain)?;
        for (getter, offset) in GETTERS {
            let at = call(cpu, g, game, getter, FRAME, &[u64::from(collection)])? as u32;
            let word = g.u32(at)?;
            g.set_u32(local(offset), word)?;
        }
        let slot = g.u32(local(0x5C))?;
        call(cpu, g, game, PLAYER_SCALE, FRAME, &[u64::from(slot)])?;
        fp::store_single(g, local(0x88), cpu.f[1])?;
        let target = g.u32(g.u32(made as u32)?.wrapping_add(0xC))?;
        call(cpu, g, game, target, FRAME, &[made, u64::from(local(0x50))])?;
    }
    Ok(())
}
