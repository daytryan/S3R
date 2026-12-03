//! Game-side audio ports, seventh batch: a whoosh info handed to its queue, ten kind-picked levels
//! posted under the bus lock, a table entry's word, a list's first node freed, one more parameter
//! block ([`F058`]), a level block refreshed, a cache word picked by the player's state, five
//! getter-driven sounds ticked, and two CRT helpers (`pow`'s infinite cases, `_copysign`). Every
//! `bl` and `bctrl` goes through [`call`]. Float branches follow the interpreter: an unordered
//! compare takes `bge`/`ble`/`bne` only.

use super::csis::{Block, W::{A, K}};
use super::leaves::{self, ATTRIB_CACHE, NO_FIELD, ROOT};
use super::{call, heaps, objects, sfx4, sounds};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// Rodata single 100; rodata doubles 1.0, 0.0, +inf, the indefinite NaN and -0.0.
const HUNDRED: u32 = 0x820E_D57C;
const D_ONE: u32 = 0x8201_0108;
const D_ZERO: u32 = 0x8201_00F8;
const D_INF: u32 = 0x82FB_58C0;
const D_IND: u32 = 0x82FB_58C8;
const D_NEG_ZERO: u32 = 0x82FB_58E0;
const VOICE_HEAP: u32 = 0x8303_6220;
/// The table `sub_824975D8` and `sub_824967F8` read too (16 bytes: kind, .., key at `+8`).
const TABLE: u32 = 0x8302_D6E8;

const ALLOC: u32 = 0x828A_AE90;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const ASSIGN_COLLECTION: u32 = 0x82B6_D218;
const INSTANCE_REF: u32 = 0x82B6_CC78;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const INTEGER_KIND: u32 = 0x82F5_2448;

/// `sub_824AF368`.
pub(crate) const F058: Block = Block {
    slot: 0x8302_F058,
    key: 0x8302_D6D4,
    words: &[
        (0xC, K(0x1000)), (8, K(0)), (4, K(0)), (0x10, K(25000)), (0x14, K(0)), (0x18, K(0)), (0x1C, K(0x7FFF)),
        (0x20, K(0)), (0x24, K(0)), (0x28, K(1)), (0x2C, A(0, 0x7FFF)), (0x34, K(0)), (0x30, K(8)), (0x38, K(0)),
        (0x3C, A(1, 3)),
    ],
};

/// `sub_82488050(this, word, vector, value)`: a 0x30-byte whoosh info ("tWnooshInfo" from the voice
/// heap): the doubleword `word` at `+0`, the 16 bytes at `vector` at `+0x10`, `value` (f1) as a
/// single at `+0x20`; handed to the queue at `+0x2B8` (its virtual 0xC, then the returned
/// object's virtual 0xC: 1). Without a queue or a returned object the info is freed: 0.
pub(crate) fn queue_whoosh(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, word: u64, vector: u32) -> Result<u32> {
    const FRAME: u32 = 0x90;
    let value = cpu.f[1];
    let heap = g.u32(VOICE_HEAP)?;
    let info = call(cpu, g, game, ALLOC, FRAME, &[0x30, u64::from(heap), 0x8224_D580, 1])?;
    let at = info as u32;
    g.set_u64(at, word)?;
    sfx4::copy_block(g, at.wrapping_add(0x10), vector)?;
    fp::store_single(g, at.wrapping_add(0x20), value)?;
    let queue = g.u32(this.wrapping_add(0x2B8))?;
    if queue != 0 {
        let target = g.u32(g.u32(queue)?.wrapping_add(0xC))?;
        let next = call(cpu, g, game, target, FRAME, &[u64::from(queue), info])?;
        if next as u32 != 0 {
            let target = g.u32(g.u32(next as u32)?.wrapping_add(0xC))?;
            call(cpu, g, game, target, FRAME, &[next, info])?;
            return Ok(1);
        }
    }
    heaps::free_current(cpu, g, game, info, FRAME)?;
    Ok(0)
}

/// `sub_8248D770(this, source)`: inside the bus lock ([`objects::lock`]), post ([`objects::post`],
/// id 0) ten singles of `source` by its kind `k = [source]`, each to `[[this + 4n] + slot]`:
/// `+4` to n 0xD (slot 4 for kind 0, else 8); `+8` to n k+0xE (8); `+0x18`/`+0x14` to n 2k+0x12
/// (0x10/0xC), `+0x20`/`+0x1C` to 2k+0x13 (0x10/0xC), `+0x24`/`+0x28` to 2k+0x16 (4/0x14), and
/// `+0x3C`/`+0x40` to 2k+0x17 (4/0x14).
pub(crate) fn post_kind_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, source: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, objects::ENTER, r3, FRAME)?;
    let kind = g.u32(source)?;
    let twice = kind << 1;
    let posts = [
        (4, 0xD, if kind == 0 { 4 } else { 8 }),
        (8, kind.wrapping_add(0xE), 8),
        (0x18, twice.wrapping_add(0x12), 0x10),
        (0x14, twice.wrapping_add(0x12), 0xC),
        (0x20, twice.wrapping_add(0x13), 0x10),
        (0x1C, twice.wrapping_add(0x13), 0xC),
        (0x24, twice.wrapping_add(0x16), 4),
        (0x28, twice.wrapping_add(0x16), 0x14),
        (0x3C, twice.wrapping_add(0x17), 4),
        (0x40, twice.wrapping_add(0x17), 0x14),
    ];
    let mut r3 = 0;
    for (from, n, slot) in posts {
        let value = fp::load_single(g, source.wrapping_add(from))?;
        let module = g.u32(g.u32(this.wrapping_add(n << 2))?.wrapping_add(slot))?;
        r3 = objects::post(cpu, g, game, module, 0, value, FRAME)?;
    }
    objects::lock(cpu, g, game, objects::LEAVE, r3, FRAME)
}

/// `sub_824972B0(index, flag, kind_out, out)`: entry `index` of the table at `0x8302D6E8` (entry 0
/// outside 0..0x8F), its collection referenced in the original's frame at `+0x50` as
/// `sub_824967F8` does. `kind_out` gets the kind; `out`, by kind: 0, the data's `+0x40` when
/// `flag`'s low byte is set, else field `0x897F422F_517DB598`; 1, `+0x50`, else field
/// `0xCD4584FA_CA7BD43C`; 2, the word at `sub_824825D0`'s field, else field `0x897F422F_517DB598`;
/// other kinds leave it. The collection is released.
pub(crate) fn table_entry_word(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, index: u32, flag: u32, kind_out: u32, out: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let index = if (0..0x8F).contains(&(index as i32)) { index } else { 0 };
    let reference = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let entry = TABLE.wrapping_add(index << 4);
    for (offset, word) in [(0, 0), (8, 0), (0xC, 0), (4, NO_FIELD)] {
        g.set_u32(reference.wrapping_add(offset), word)?;
    }
    let key = g.u64(entry.wrapping_add(8))?;
    let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[0xD40C_B4C0_FFE4_5676, key])?;
    call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(reference), collection])?;
    let kind = g.u32(entry)?;
    g.set_u32(kind_out, kind)?;
    let bound = g.u32(reference)?;
    let flagged = flag as u8 != 0;
    let word = match kind {
        0 | 1 if flagged => Some(g.u32(g.u32(reference.wrapping_add(4))?.wrapping_add(if kind == 0 { 0x40 } else { 0x50 }))?),
        2 if flagged => {
            let at = call(cpu, g, game, 0x8248_25D0, FRAME, &[u64::from(reference)])?;
            Some(g.u32(at as u32)?)
        }
        0 | 2 => Some(g.u32(objects::field(g, game, bound, 0x897F_422F_517D_B598)?)?),
        1 => Some(g.u32(objects::field(g, game, bound, 0xCD45_84FA_CA7B_D43C)?)?),
        _ => None,
    };
    if let Some(word) = word {
        g.set_u32(out, word)?;
    }
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

/// `sub_824AD560(list)`: [`objects::erase_node`] for the first node `[list]`, the node going back
/// to the allocator as 16 bytes (`r5` 0x10, not 0xC). r3 is what the allocator's virtual leaves.
pub(crate) fn erase_first(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, list: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let node = g.u32(list)?;
    g.set_u32(g.u32(node.wrapping_add(4))?, g.u32(node)?)?;
    g.set_u32(g.u32(node)?.wrapping_add(4), g.u32(node.wrapping_add(4))?)?;
    let owner = g.u32(g.u32(g.u32(0x830C_FEEC)?.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    let allocator = owner.wrapping_add(0x5F4);
    let target = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
    call(cpu, g, game, target, FRAME, &[u64::from(allocator), u64::from(node), 0x10])?;
    let count = list.wrapping_add(8);
    g.set_u32(count, g.u32(count)?.wrapping_sub(1))
}

/// `sub_824ED9E8(this)`: when there is a block at `+0x20`: its `+4` gets this's virtual 0x3C
/// (with 0) held to 0..=0x7FFF, its `+0x20` the single `+0x1C` × 100 truncated and held to
/// 0..=100, then it is posted ([`sounds::post_node`]). r3 is left as the original leaves it.
pub(crate) fn refresh_level_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    if g.u32(this.wrapping_add(0x20))? == 0 {
        return Ok(());
    }
    let level = sounds::ask(cpu, g, game, this, 0x3C, 0, FRAME)?;
    // The clamp is done in r3, which the original returns when the block has no list to post.
    cpu.r[3] = if (level as i32) < 0 { 0 } else if (level as i32) > 0x7FFF { 0x7FFF } else { level };
    let block = g.u32(this.wrapping_add(0x20))?;
    g.set_u32(block.wrapping_add(4), cpu.r[3] as u32)?;
    let percent = fp::fctiwz_low_word(fp::mul_single(fp::load_single(g, this.wrapping_add(0x1C))?, fp::load_single(g, HUNDRED)?));
    let block = g.u32(this.wrapping_add(0x20))?;
    g.set_u32(block.wrapping_add(0x20), sfx4::clamp(percent, 100))?;
    let block = g.u32(this.wrapping_add(0x20))?;
    sounds::post_node(cpu, g, game, block, FRAME)
}

/// `sub_824EFD78(this, out)`: a word of the Attrib cache's `+0x78` collection (each field read
/// through [`leaves::field_or_zero`]). When the root's `+0x234` is set, its collection (class
/// `0x11A63187_8B239355`, key `[root+0x238]`, referenced in the original's frame at `+0x50`) is
/// checked for the flag of `sub_82484358`, then released. Flag set and the owner (`+0x1C`) with
/// `+0x48` set and `+0x40` 0: `*out` = 8, and field `0x6A1BD81F_0F459809` when the player (`+0x20`)
/// has both `+0x134` and `+0x322`, else `0xC6FEA249_8636C742`. Otherwise: field
/// `0xD0D24AA6_5CC74CC3` (read first) without the player's `+0x134`, else `0x000DC7C5_EDA21360`
/// with its `+0x322`, else `0xD7D7A208_143BC0A4`.
pub(crate) fn pick_cache_word(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, out: u32) -> Result<u32> {
    const FRAME: u32 = 0xA0;
    let word = |g: &Guest, game: &Game, key: u64| -> Result<u32> {
        let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x78))?;
        g.u32(leaves::field_or_zero(g, game, holder, key, 0)?)
    };
    let base = word(g, game, 0xD0D2_4AA6_5CC7_4CC3)?;
    let root = g.u32(ROOT)?;
    let mut flagged = false;
    if g.u8(root.wrapping_add(0x234))? != 0 {
        let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
        let key = g.u64(root.wrapping_add(0x238))?;
        let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[0x11A6_3187_8B23_9355, key])?;
        call(cpu, g, game, INSTANCE_REF, FRAME, &[u64::from(local), collection])?;
        let flag = call(cpu, g, game, 0x8248_4358, FRAME, &[u64::from(local)])?;
        flagged = g.u8(flag as u32)? != 0;
        let bound = g.u32(local)?;
        if bound != 0 {
            call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
        }
    }
    let both = |g: &Guest, player: u32| -> Result<bool> { Ok(g.u8(player.wrapping_add(0x134))? != 0 && g.u8(player.wrapping_add(0x322))? != 0) };
    if flagged {
        let owner = g.u32(this.wrapping_add(0x1C))?;
        if g.u8(owner.wrapping_add(0x48))? != 0 && g.u32(owner.wrapping_add(0x40))? == 0 {
            g.set_u32(out, 8)?;
            let value = word(g, game, 0xC6FE_A249_8636_C742)?;
            let player = g.u32(this.wrapping_add(0x20))?;
            return if both(g, player)? { word(g, game, 0x6A1B_D81F_0F45_9809) } else { Ok(value) };
        }
    }
    let player = g.u32(this.wrapping_add(0x20))?;
    if g.u8(player.wrapping_add(0x134))? == 0 {
        return Ok(base);
    }
    word(g, game, if g.u8(player.wrapping_add(0x322))? != 0 { 0x000D_C7C5_EDA2_1360 } else { 0xD7D7_A208_143B_C0A4 })
}

/// `sub_824F0E50(this)`: [`sounds::tick_getter_sound_in`] (frame 0x120) for `+0x28` (getters 1, 2,
/// 7; params at `+0x90`), `+0x30` (3, 4, 7; `+0xB0`), `+0x2C` and `+0x34` the same, then `+0x38`
/// (5, 6, 7; `+0xB0`).
pub(crate) fn tick_getter_sounds_28(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x120;
    for k in [0, 4] {
        sounds::tick_getter_sound_in(cpu, g, game, this, 0x28 + k, [1, 2, 7], FRAME, 0x90)?;
        sounds::tick_getter_sound_in(cpu, g, game, this, 0x30 + k, [3, 4, 7], FRAME, 0xB0)?;
    }
    sounds::tick_getter_sound_in(cpu, g, game, this, 0x38, [5, 6, 7], FRAME, 0xB0)
}

/// `sub_82F524B8(x, y, out)`: `pow`'s infinite cases, the double result to `*out`. `y` = +inf:
/// +inf for `|x|` > 1, 0 below 1, else 1 (a NaN `x` too); `y` = -inf: 0, +inf, else the
/// indefinite NaN with 1 returned. Otherwise `x` = +inf: +inf for `y` > 0, else `fsel(y, 1, 0)`;
/// `x` = -inf: for `y` > 0 +inf (-inf when `y` is an odd integer, `sub_82F52448`), for `y` < 0
/// 0 (-0 when odd), else 1. Neither infinite leaves `*out`. Returns 0 but in the indefinite case.
/// Spills `y` and `x` at `sp+0x18` / `sp+0x10` (the caller's frame), as the original does.
pub(crate) fn pow_infinite(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let (x, y, sp) = (cpu.f[1], cpu.f[2], cpu.r[1] as u32);
    g.set_u64(sp.wrapping_add(0x18), y.to_bits())?;
    g.set_u64(sp.wrapping_add(0x10), x.to_bits())?;
    // Some(negative) for an infinity, by its two words as the original compares them.
    let infinite = |v: f64| match ((v.to_bits() >> 32) as u32, v.to_bits() as u32) {
        (0x7FF0_0000, 0) => Some(false),
        (0xFFF0_0000, 0) => Some(true),
        _ => None,
    };
    let (one, zero, inf) = (fp::load_double(g, D_ONE)?, fp::load_double(g, D_ZERO)?, fp::load_double(g, D_INF)?);
    let ax = fp::abs_double(x);
    let (result, flag) = match (infinite(y), infinite(x)) {
        (Some(false), _) => (if ax > one { inf } else if ax < one { zero } else { one }, 0),
        (Some(true), _) if ax > one => (zero, 0),
        (Some(true), _) if ax < one => (inf, 0),
        (Some(true), _) => (fp::load_double(g, D_IND)?, 1),
        (None, Some(false)) => (if y > zero { inf } else { fp::fsel(y, one, zero) }, 0),
        (None, Some(true)) => {
            cpu.f[1] = y;
            let odd = call(cpu, g, game, INTEGER_KIND, FRAME, &[])? as u32 == 1;
            let result = if y > zero {
                if odd { fp::neg_double(inf) } else { inf }
            } else if y < zero {
                if odd { fp::load_double(g, D_NEG_ZERO)? } else { zero }
            } else {
                one
            };
            (result, 0)
        }
        (None, None) => return Ok(0),
    };
    g.set_u64(out, result.to_bits())?;
    Ok(flag)
}

/// `sub_82F56648(x, y)`: `_copysign`, `x` with `y`'s sign bit. Spills `y` and `x` at `sp+0x18` /
/// `sp+0x10` (the caller's frame), as the original does.
pub(crate) fn copysign(g: &mut Guest, x: f64, y: f64, sp: u32) -> Result<f64> {
    g.set_u64(sp.wrapping_add(0x18), y.to_bits())?;
    g.set_u64(sp.wrapping_add(0x10), x.to_bits())?;
    Ok(f64::from_bits((x.to_bits() & 0x7FFF_FFFF_FFFF_FFFF) | (y.to_bits() & 0x8000_0000_0000_0000)))
}
