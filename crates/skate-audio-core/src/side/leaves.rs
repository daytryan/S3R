//! Small game-side helpers with no calls of their own, ported from the disassembly.
//!
//! Float ports here run in the mode the game side's entry points set (the guest's scalar mode:
//! flush-to-zero and denormals-are-zero, round to nearest), as the interpreter ran them.

use crate::{Guest, Result, fp};

/// `lis r10,-0x7dea ; lfs f1,0x5a10(r10)`: the rodata zero.
pub(crate) const ZERO: u32 = 0x8216_5A10;

/// `sub_824EF458(object, key)`: the level kept for `key` (a 64-bit Attrib key) in the object's
/// table of `[+0x4D0]` 40-byte entries from `+0x20`; 0.0 when no entry has it. An entry found past
/// the thirtieth reads the first entry's level instead (the original clamps the index to 0).
pub(crate) fn keyed_level(g: &Guest, object: u32, key: u64) -> Result<f64> {
    let zero = fp::load_single(g, ZERO)?;
    let count = g.u32(object.wrapping_add(0x4D0))? as i32;
    let mut i = 0i32;
    while i < count {
        if g.u64(object.wrapping_add(0x20).wrapping_add(0x28 * i as u32))? == key {
            // subfc/subfe/and: i below 30 keeps i, else 0; the level is the next entry's first word.
            let k = if (i as u32) < 30 { i as u32 } else { 0 };
            return fp::load_single(g, object.wrapping_add(40 * (k + 1)));
        }
        i += 1;
    }
    Ok(zero)
}

/// `sub_82481E10(count, xs, ys, x)`: the piecewise-linear curve through `count` points. Below the
/// first point the first value; at or past the last (or NaN) the last value; else the segment's
/// interpolation, or its right value when the segment's width is not above 0 (or is NaN).
pub(crate) fn curve(g: &Guest, count: u32, xs: u32, ys: u32, x: f64) -> Result<f64> {
    let at = |table: u32, k: u32| table.wrapping_add(k.wrapping_mul(4));
    if x < fp::load_single(g, xs)? {
        return fp::load_single(g, ys);
    }
    let last = count.wrapping_sub(1);
    if !(x < fp::load_single(g, at(xs, last))?) {
        return fp::load_single(g, at(ys, last));
    }
    let n = count as i32;
    let mut k = 1i32;
    while k < n {
        let right = fp::load_single(g, at(xs, k as u32))?;
        if x < right {
            let (k, left) = (k as u32, fp::load_single(g, at(xs, k as u32 - 1))?);
            let width = fp::sub_single(right, left);
            if !(width > fp::load_single(g, ZERO)?) {
                return fp::load_single(g, at(ys, k));
            }
            let low = fp::load_single(g, at(ys, k - 1))?;
            let into = fp::sub_single(x, left);
            let rise = fp::sub_single(fp::load_single(g, at(ys, k))?, low);
            return Ok(fp::fmadd_single(fp::div_single(rise, width), into, low));
        }
        k += 1;
    }
    fp::load_single(g, ys)
}

/// `sub_82B6CC78(out, instance)`: a counted reference `{instance, [instance+0x24], 0, unbound}`;
/// with an instance, its count at `+4` goes up by one (an atomic add on the console).
pub(crate) fn instance_ref(g: &mut Guest, out: u32, instance: u32) -> Result<()> {
    g.set_u32(out, instance)?;
    g.set_u32(out.wrapping_add(4), 0)?;
    g.set_u32(out.wrapping_add(8), 0)?;
    g.set_u32(out.wrapping_add(12), 0)?;
    if instance == 0 {
        return Ok(());
    }
    if g.u32(instance.wrapping_add(0x28))? == 0 {
        g.set_u32(out.wrapping_add(12), 1)?;
    }
    g.set_u32(out.wrapping_add(4), g.u32(instance.wrapping_add(0x24))?)?;
    let count = g.u32(instance.wrapping_add(4))?;
    g.set_u32(instance.wrapping_add(4), count.wrapping_add(1))
}

/// `lis r9,-0x7dfa ; lfs f13,0x3a48(r9)`: 0.001.
const THOUSANDTH: u32 = 0x8206_3A48;
/// `lis r10,-0x7de9 ; lfs f0,-0x2120(r10)`: -1.0.
const MINUS_ONE: u32 = 0x8216_DEE0;
/// `lis r9,-0x7dfa ; lfs f0,0x41a8(r9)`: 0.1.
const TENTH: u32 = 0x8206_41A8;
/// The zero block a missing Attrib field is read from.
pub(crate) const NO_FIELD: u32 = 0x830D_0850;
/// `*(0x830CFDA4)`: the game's Attrib instance cache (holders at `+0x18`, `+0x38`, ...).
pub(crate) const ATTRIB_CACHE: u32 = 0x830C_FDA4;
/// `*(0x830CFDC4)`: the audio root.
pub(crate) const ROOT: u32 = 0x830C_FDC4;

/// `sub_824EF4C8(object)`: one step of a bounded random walk. A draw in -1000..=1000 thousandths
/// of the span `[+0x10] - [+0x14]` moves `+0xC` (clamped to `±[+0x10]`); the walk then folds the
/// sum with `+8` back inside `[+0x18] ± [+0x1C]`, reversing `+0xC` at each wall, and stores it in `+8`.
pub(crate) fn wander(g: &mut Guest, object: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    let draw = crate::grain::rng::next(g)?; // bl 0x82a8af10
    let low = fp::load_single(g, at(0x14))?;
    let high = fp::load_single(g, at(0x10))?;
    let span = fp::sub_single(high, low);
    let unit = fp::load_single(g, THOUSANDTH)?;
    let zero = fp::load_single(g, ZERO)?;
    // The magic division is draw / 2001 for every word; the rest is draw mod 2001, less 1000.
    let k = i64::from((draw % 2001) as i32 - 1000);
    let step = fp::mul_single(span, fp::mul_single(fp::frsp(fp::fcfid(k)), unit));
    let moved = if step < zero { fp::sub_single(step, low) } else { fp::add_single(low, step) };
    let rate = fp::add_single(moved, fp::load_single(g, at(0xC))?);
    fp::store_single(g, at(0xC), rate)?;
    let floor = fp::neg_double(high);
    let ceiling = fp::load_single(g, at(0x10))?;
    let (half, centre, value) = (fp::load_single(g, at(0x1C))?, fp::load_single(g, at(0x18))?, fp::load_single(g, at(8))?);
    let top = fp::add_single(centre, half);
    let raised = fp::fsel(fp::sub_single(floor, rate), floor, rate);
    let rate = fp::fsel(fp::sub_single(ceiling, raised), raised, ceiling);
    fp::store_single(g, at(0xC), rate)?;
    let mut next = fp::add_single(rate, value);
    if next > top {
        let over = fp::sub_single(next, top);
        fp::store_single(g, at(0xC), fp::mul_single(rate, fp::load_single(g, MINUS_ONE)?))?;
        next = fp::sub_single(top, over);
    } else {
        let bottom = fp::sub_single(centre, half);
        if next < bottom {
            let under = fp::sub_single(bottom, next);
            fp::store_single(g, at(0xC), fp::mul_single(rate, fp::load_single(g, MINUS_ONE)?))?;
            next = fp::add_single(under, bottom);
        }
    }
    let bottom = fp::sub_single(centre, half);
    let held = fp::fsel(fp::sub_single(bottom, next), bottom, next);
    fp::store_single(g, at(8), fp::fsel(fp::sub_single(top, held), held, top))
}

/// `sub_82491DF0(low, high)`: `low` plus one of eleven tenths of `high - low`, at random.
pub(crate) fn random_step(g: &mut Guest, low: f64, high: f64) -> Result<f64> {
    let draw = crate::grain::rng::next(g)?; // bl 0x82a8af10
    let span = fp::sub_single(high, low);
    let tenth = fp::load_single(g, TENTH)?;
    let k = fp::frsp(fp::fcfid(i64::from((draw % 11) as i32)));
    Ok(fp::fmadd_single(fp::mul_single(k, span), tenth, low))
}

/// `sub_82B69B08(class key, collection key)`: the vault collection's object, or 0.
pub(crate) fn collection_of(g: &mut Guest, game: &mut crate::game::Game, class: u64, key: u64) -> Result<u32> {
    if game.attrib.class(g, &mut *game.heap, class)? == 0 {
        return Ok(0);
    }
    game.attrib.collection(g, &mut *game.heap, class, key)
}

/// Field `key`'s element `index` in the collection `[holder]` points at, or the zero block.
pub(crate) fn field_or_zero(g: &Guest, game: &crate::game::Game, holder: u32, key: u64, index: u32) -> Result<u32> {
    let object = g.u32(holder)?;
    if object != 0 {
        let at = game.attrib.attribute(g, object, key, index)?;
        if at != 0 {
            return Ok(at);
        }
    }
    Ok(NO_FIELD)
}

/// `sub_824B2268` / `sub_827A0F58`: 2 when `x` is at or above field `upper`'s single (or NaN), 1 at
/// or above field `lower`'s (or NaN), else 0, both read from the collection `[holder]`.
pub(crate) fn tier(g: &Guest, game: &crate::game::Game, holder: u32, upper: u64, lower: u64, x: f64) -> Result<u32> {
    if !(x < fp::load_single(g, field_or_zero(g, game, holder, upper, 0)?)?) {
        return Ok(2);
    }
    Ok(u32::from(!(x < fp::load_single(g, field_or_zero(g, game, holder, lower, 0)?)?)))
}

/// `sub_82B6D050(ref)`: a reference marked stale (`+0xC` bit 0) moves to its collection's parent,
/// taking a count on it; the old collection's release is a no-op for vault collections.
pub(crate) fn rebind_to_parent(g: &mut Guest, reference: u32) -> Result<()> {
    if g.u32(reference.wrapping_add(0xC))? & 1 == 0 {
        return Ok(());
    }
    let parent = g.u32(g.u32(reference)?.wrapping_add(0x10))?;
    g.set_u32(reference, parent)?;
    if parent != 0 {
        g.set_u32(reference.wrapping_add(4), g.u32(parent.wrapping_add(0x24))?)?;
        let count = g.u32(parent.wrapping_add(4))?;
        g.set_u32(parent.wrapping_add(4), count.wrapping_add(1))?;
    } else {
        g.set_u32(reference.wrapping_add(4), 0)?;
    }
    let flags = g.u32(reference.wrapping_add(0xC))?;
    g.set_u32(reference.wrapping_add(0xC), flags & !1)
}

/// `sub_824C97B8(index)`: element `index` of a single field from the cache's `+0x38` holder, or 0.
pub(crate) fn cache_single(g: &Guest, game: &crate::game::Game, index: u32) -> Result<f64> {
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x38))?;
    let object = g.u32(holder)?;
    if object != 0 {
        let at = game.attrib.attribute(g, object, 0x880C_82E8_EF64_7EC4, index)?;
        if at != 0 {
            return fp::load_single(g, at);
        }
    }
    fp::load_single(g, NO_FIELD)
}

/// `sub_824CA688(object)`: the latch at `+0x5E0`, set while `[+0x24]+0x154` is, cleared once
/// `[+0x24]+0xC8` is 0 or 4.
pub(crate) fn latch(g: &mut Guest, object: u32) -> Result<u32> {
    let owner = g.u32(object.wrapping_add(0x24))?;
    if g.u8(owner.wrapping_add(0x154))? != 0 {
        g.set_u8(object.wrapping_add(0x5E0), 1)?;
        return Ok(1);
    }
    if g.u8(object.wrapping_add(0x5E0))? != 0 {
        let state = g.u32(owner.wrapping_add(0xC8))? as i32;
        if state == 0 || state == 4 {
            g.set_u8(object.wrapping_add(0x5E0), 0)?;
        }
    }
    Ok(u32::from(g.u8(object.wrapping_add(0x5E0))?))
}

/// `sub_82EEEA98(out, ms)`: `-10000 * ms` as a 64-bit relative time (100 ns units) into `out`, and
/// `out` back; `ms == -1` (infinite) stores nothing and returns 0.
pub(crate) fn relative_time(g: &mut Guest, out: u64, ms: u64) -> Result<u64> {
    if ms as u32 as i32 == -1 {
        return Ok(0);
    }
    g.set_u64(out as u32, (ms & 0xFFFF_FFFF).wrapping_mul((-10000i64) as u64))?;
    Ok(out)
}

/// `sub_824B23C8(object)`: whether the object may play. Its own `[+0x10]+0x48` flag, or no list at
/// the root's `[+0x294]`, defers to `+0x2AC`; else the list from `+0x10` (linked by `+4`): no
/// flagged entry is 1, else the first flagged entry's `+0x54` being 0.
pub(crate) fn may_play(g: &Guest, object: u32) -> Result<u32> {
    let own = g.u32(object.wrapping_add(0x10))?;
    if g.u8(own.wrapping_add(0x48))? != 0 {
        return g.u32(object.wrapping_add(0x2AC));
    }
    let list = g.u32(g.u32(ROOT)?.wrapping_add(0x294))?;
    if list == 0 {
        return g.u32(object.wrapping_add(0x2AC));
    }
    let mut entry = g.u32(list.wrapping_add(0x10))?;
    while entry != 0 {
        if g.u8(entry.wrapping_add(0x48))? != 0 {
            return Ok(u32::from(g.u32(entry.wrapping_add(0x54))? == 0));
        }
        entry = g.u32(entry.wrapping_add(4))?;
    }
    Ok(1)
}

/// `sub_8248D368(object)`: clear the object's six channels (three singles, a byte and a word each)
/// and its header, then mark it ready (`+0x78`).
pub(crate) fn clear_channels(g: &mut Guest, object: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    let zero = fp::load_single(g, ZERO)?;
    g.set_u32(at(0x70), 0)?;
    g.set_u32(at(0x6C), 0)?;
    fp::store_single(g, at(0x74), zero)?;
    fp::store_single(g, at(0), zero)?;
    for i in 0..6 {
        fp::store_single(g, at(0x1C + 4 * i), zero)?;
        fp::store_single(g, at(0x34 + 4 * i), zero)?;
        fp::store_single(g, at(0x04 + 4 * i), zero)?;
        g.set_u8(at(0x4C + i), 0)?;
        g.set_u32(at(0x54 + 4 * i), 0)?;
    }
    g.set_u8(at(0x78), 1)
}

/// `sub_8248CDC8` / `sub_824D2F88(out, key)`: a counted reference to collection `key` of `class`,
/// pointing at the zero block when the collection has no data.
pub(crate) fn bind(g: &mut Guest, game: &mut crate::game::Game, out: u32, class: u64, key: u64) -> Result<()> {
    let collection = collection_of(g, game, class, key)?;
    instance_ref(g, out, collection)?;
    if g.u32(out.wrapping_add(4))? == 0 {
        g.set_u32(out.wrapping_add(4), NO_FIELD)?;
    }
    Ok(())
}

/// `sub_824B2350(object, index, x)`: a slot's new value. When `x` is positive, or the slot's flag at
/// `+0x1D0` or the object's `+0x155` is set, the slot's tier ([`tier`] of its previous value) goes
/// into word `0x70 + index` and `x` replaces the value at word `0x3D + index`.
pub(crate) fn set_slot(g: &mut Guest, game: &crate::game::Game, object: u32, index: u32, x: f64) -> Result<()> {
    let zero = fp::load_single(g, ZERO)?;
    if !(x > zero) && g.u8(object.wrapping_add(index).wrapping_add(0x1D0))? == 0 && g.u8(object.wrapping_add(0x155))? == 0 {
        return Ok(());
    }
    let value = object.wrapping_add(index.wrapping_add(0x3D) << 2);
    let previous = fp::load_single(g, value)?;
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x18))?;
    let level = tier(g, game, holder, 0x6D3D_91A9_BA7A_DCDC, 0x2A70_BB8A_3825_74E4, previous)?; // bl 0x824b2268
    fp::store_single(g, value, x)?;
    g.set_u32(object.wrapping_add(index.wrapping_add(0x70) << 2), level)
}

/// `sub_82494CD8` / `sub_82494F58(i)`: word `offset` of entry `i` (clamped to 0x5E outside 0..0x5E)
/// of the cache's `+0x40` table field.
pub(crate) fn table_word(g: &Guest, game: &crate::game::Game, i: u32, offset: u32) -> Result<u32> {
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x40))?;
    let index = if (0..0x5E).contains(&(i as i32)) { i } else { 0x5E };
    g.u32(field_or_zero(g, game, holder, 0x4CA6_0755_8B1C_F440, index)?.wrapping_add(offset))
}

/// `sub_824A1560(object)`: the 64-bit word at the game object's `+0x2F0B0`, or 0 when the object's
/// `+0x1C` is clear, the session's mode (`[0x830CFDE4]+0x448`) is 5 or the root's state at `+0x37C`
/// is 0x12..=0x14.
pub(crate) fn session_word(g: &Guest, object: u32) -> Result<u64> {
    if g.u32(object.wrapping_add(0x1C))? == 0 {
        return Ok(0);
    }
    // ldu/stdu: five doublewords to the red zone; only the first word is read back.
    if g.u32(g.u32(0x830C_FDE4)?.wrapping_add(0x448))? as i32 == 5 {
        return Ok(0);
    }
    if matches!(g.u32(g.u32(ROOT)?.wrapping_add(0x37C))? as i32, 0x12..=0x14) {
        return Ok(0);
    }
    let at = g.u32(0x8308_3C38)?.wrapping_add(0x3_0000).wrapping_sub(0xF50);
    if at == 0 {
        return Ok(0);
    }
    g.u64(at)
}

/// `lis r9,-0x7df3 ; lfs f0,0x71e8(r9)`: 0.01, the floor a zero or negative weight is raised to.
const HUNDREDTH: u32 = 0x820D_71E8;

/// `sub_8248D3C0(object, a, b, ms)`: append a channel (at most five): weight `ms / 1000` (0.01 when
/// not positive), the singles `b` and `a`, its word and byte cleared; the first channel also copies
/// `+0x1C` into `+0x74`. Returns the new count, or -1 when full.
pub(crate) fn add_channel(g: &mut Guest, object: u32, a: f64, b: f64, ms: u64) -> Result<u64> {
    let at = |offset: u32| object.wrapping_add(offset);
    let count = |g: &Guest| g.u32(at(0x6C));
    if count(g)? as i32 == 5 {
        return Ok(u64::MAX);
    }
    let weight = fp::mul_single(fp::frsp(fp::fcfid(i64::from(ms as u32 as i32))), fp::load_single(g, THOUSANDTH)?);
    let zero = fp::load_single(g, ZERO)?;
    fp::store_single(g, at(count(g)?.wrapping_add(1) << 2), weight)?;
    let slot = at(count(g)?.wrapping_add(1) << 2);
    if !(fp::load_single(g, slot)? > zero) {
        fp::store_single(g, slot, fp::load_single(g, HUNDREDTH)?)?;
    }
    fp::store_single(g, at(count(g)?.wrapping_add(0xD) << 2), b)?;
    fp::store_single(g, at(count(g)?.wrapping_add(7) << 2), a)?;
    g.set_u32(at(count(g)?.wrapping_add(0x15) << 2), 0)?;
    g.set_u8(at(count(g)?.wrapping_add(0x4C)), 0)?;
    let n = count(g)?;
    g.set_u8(at(0x78), 0)?;
    if n == 0 {
        fp::store_single(g, at(0x74), fp::load_single(g, at(0x1C))?)?;
    }
    g.set_u32(at(0x6C), n.wrapping_add(1))?;
    Ok(u64::from(n) + 1)
}

/// `sub_824C6B30(object, index)`: the object's level against field `index` of the cache's `+0x38`
/// holder (45 for -1), as 0..=10000: `clamp(level / reference * 3.6, 0, 1) * 10000`, truncated.
pub(crate) fn level_permyriad(g: &Guest, game: &crate::game::Game, object: u32, index: u32) -> Result<u32> {
    let owner = g.u32(object.wrapping_add(0x24))?;
    let mut level = fp::load_single(g, owner.wrapping_add(0xD0))?;
    if g.u8(object.wrapping_add(0x408))? == 0 {
        level = fp::mul_single(fp::load_single(g, object.wrapping_add(0x404))?, level);
    }
    let reference = if index as i32 == -1 { fp::load_single(g, 0x8225_6FE4)? } else { cache_single(g, game, index)? };
    let ratio = fp::div_single(level, reference);
    let zero = fp::load_single(g, ZERO)?;
    let scaled = fp::mul_single(ratio, fp::load_single(g, 0x822F_8628)?); // 3.6
    let one = fp::load_single(g, 0x8231_A844)?;
    let floored = fp::fsel(fp::neg_double(scaled), zero, scaled);
    let clamped = fp::fsel(fp::sub_single(one, floored), floored, one);
    Ok(fp::fctiwz_low_word(fp::mul_single(clamped, fp::load_single(g, 0x8211_61A0)?))) // 10000
}

/// `sub_824C72F0(object)`: whether the owner (`[+0x24]`) counts as moving: with `+0xE8` positive,
/// state `+0xC0` == 4 when `+0x155` is set, else not while `+0x2CC` and `+0x134` both are, else
/// `+0x15C` is -1 or 0x23; otherwise `+0x2B2` set or the object's `+0x5EC` positive.
pub(crate) fn owner_moving(g: &Guest, object: u32) -> Result<u32> {
    let owner = g.u32(object.wrapping_add(0x24))?;
    let byte = |offset: u32| g.u8(owner.wrapping_add(offset));
    // fcmpu ; ble: a NaN speed counts as not above 0.
    if !(fp::load_single(g, owner.wrapping_add(0xE8))? > fp::load_single(g, ZERO)?) {
        if byte(0x2B2)? != 0 {
            return Ok(1);
        }
        return Ok(u32::from(g.u32(object.wrapping_add(0x5EC))? as i32 > 0));
    }
    if byte(0x155)? != 0 {
        return Ok(u32::from(g.u32(owner.wrapping_add(0xC0))? == 4));
    }
    if byte(0x2CC)? != 0 && byte(0x134)? != 0 {
        return Ok(0);
    }
    Ok(u32::from(matches!(g.u32(owner.wrapping_add(0x15C))? as i32, -1 | 0x23)))
}

/// `sub_824CA6E0(object)`: the latch at `+0x5E1`, set while `[+0x24]+0x174` is, cleared once both
/// `[+0x24]+0x268` and `+0x267` are set.
pub(crate) fn latch_b(g: &mut Guest, object: u32) -> Result<u32> {
    let owner = g.u32(object.wrapping_add(0x24))?;
    if g.u8(owner.wrapping_add(0x174))? != 0 {
        g.set_u8(object.wrapping_add(0x5E1), 1)?;
        return Ok(1);
    }
    if g.u8(object.wrapping_add(0x5E1))? != 0 && g.u8(owner.wrapping_add(0x268))? != 0 && g.u8(owner.wrapping_add(0x267))? != 0 {
        g.set_u8(object.wrapping_add(0x5E1), 0)?;
    }
    Ok(u32::from(g.u8(object.wrapping_add(0x5E1))?))
}

/// `sub_82975BF0(object)`: 1 when any of the first `[[+0x54]+7]` pointers from `+4` names an entry
/// whose `+0x4C` is below 4.
pub(crate) fn any_early(g: &Guest, object: u32) -> Result<u32> {
    let n = i32::from(g.u8(g.u32(object.wrapping_add(0x54))?.wrapping_add(7))?);
    for i in 0..n.max(0) as u32 {
        let entry = g.u32(object.wrapping_add(4 + 4 * i))?;
        if entry != 0 && g.u32(entry.wrapping_add(0x4C))? < 4 {
            return Ok(1);
        }
    }
    Ok(0)
}

/// `sub_82B69CE8(ref)`: the reference's collection, looked up (class `+0`, key `+8`) and counted the
/// first time; 0 when either key is 0 or the vault has none.
pub(crate) fn resolve(g: &mut Guest, game: &mut crate::game::Game, reference: u32) -> Result<u32> {
    let key = g.u64(reference.wrapping_add(8))?;
    if key == 0 {
        return Ok(0);
    }
    if g.u32(reference.wrapping_add(0x10))? == 0 {
        let class = g.u64(reference)?;
        if class == 0 || game.attrib.class(g, &mut *game.heap, class)? == 0 {
            return Ok(0);
        }
        let collection = game.attrib.collection(g, &mut *game.heap, class, key)?;
        g.set_u32(reference.wrapping_add(0x10), collection)?;
        if collection != 0 {
            let count = g.u32(collection.wrapping_add(4))?;
            g.set_u32(collection.wrapping_add(4), count.wrapping_add(1))?;
        }
    }
    g.u32(reference.wrapping_add(0x10))
}

/// `sub_82975498(object, key)`: forget `key`. In the 60 fixed 36-byte slots from `+0x5A8` (key at
/// `+4`) the slot is cleared (`+0`, `+4`, and `0xFF` at `+8`) and the count at `+0xE1C` drops; else in
/// the `[+0xE18]` packed entries from `+8` the entry is cleared and the rest move down one.
pub(crate) fn forget(g: &mut Guest, object: u32, key: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    for i in 0..60 {
        let slot = at(0x5A8 + 36 * i);
        if g.u32(slot + 4)? == key {
            g.set_u32(slot, 0)?;
            g.set_u32(slot + 4, 0)?;
            g.set_u8(slot + 8, 0xFF)?;
            let count = g.u32(at(0xE1C))?;
            return g.set_u32(at(0xE1C), count.wrapping_sub(1));
        }
    }
    let mut j = 0u32;
    while (j as i32) < g.u32(at(0xE18))? as i32 {
        let entry = at(8 + 36 * j);
        if g.u32(entry + 4)? == key {
            g.set_u32(entry + 4, 0)?;
            g.set_u8(entry + 8, 0xFF)?;
            g.set_u32(entry, 0)?;
            let mut k = j + 1;
            while (k as i32) < g.u32(at(0xE18))? as i32 {
                for w in 0..9 {
                    g.set_u32(at(8 + 36 * (k - 1) + 4 * w), g.u32(at(8 + 36 * k + 4 * w))?)?;
                }
                k += 1;
            }
            let count = g.u32(at(0xE18))?;
            return g.set_u32(at(0xE18), count.wrapping_sub(1));
        }
        j += 1;
    }
    Ok(())
}

/// `sub_82F4DE20(dst, src, n)`: `strncpy`.
pub(crate) fn strncpy(g: &mut Guest, dst: u32, src: u32, n: u32) -> Result<()> {
    let (mut d, mut s, mut n) = (dst, src, n);
    if n == 0 {
        return Ok(());
    }
    loop {
        let b = g.u8(s)?;
        s = s.wrapping_add(1);
        g.set_u8(d, b)?;
        d = d.wrapping_add(1);
        if b == 0 {
            break;
        }
        n -= 1;
        if n == 0 {
            return Ok(());
        }
    }
    for k in 0..n - 1 {
        g.set_u8(d.wrapping_add(k), 0)?;
    }
    Ok(())
}

/// `sub_82A828B8(a, b)`: the low word of the doubleword at `a` against `[b+0xC]`, unsigned: 1 above,
/// else 0 or -1 from `subfc`'s carry, which comes from the low words (as the interpreter's: a 64-bit
/// key with high bits set is not "at least" a larger low word).
pub(crate) fn compare_stamp(g: &Guest, a: u32, b: u32) -> Result<u64> {
    let (x, y) = (g.u64(a)? as u32, g.u32(b.wrapping_add(0xC))?);
    Ok(if x > y { 1 } else if x >= y { 0 } else { u64::MAX })
}

/// `sub_8298F930(request)`: a file request's status from its state (`+0x10C`) and failure byte
/// (`+0x141`): state 4 is 2 (done) or 3 (failed), state 3 is 1 or 3, state 5 is 3, else 0.
pub(crate) fn request_status(g: &Guest, request: u32) -> Result<u32> {
    let failed = g.u8(request.wrapping_add(0x141))? != 0;
    Ok(match g.u32(request.wrapping_add(0x10C))? as i32 {
        4 => 2 + u32::from(failed),
        3 => if failed { 3 } else { 1 },
        5 => 3,
        _ => 0,
    })
}

/// `sub_82AD4850(index, item, bucket, slot, counted)`: push item `item` onto list `slot` of bucket
/// `bucket` (`[index+0x2C]`, 32 bytes each: heads from `+8`, counts from `+0x18`); the item's 8-byte
/// record in `[index+0x30]` gets `{0, next, bucket, slot, counted}`. Counted items raise the
/// list's byte count, which stops at 255. Returns 0.
pub(crate) fn push_item(g: &mut Guest, index: u32, item: u32, bucket: u32, slot: u32, counted: u32) -> Result<()> {
    let buckets = g.u32(index.wrapping_add(0x2C))?;
    let records = g.u32(index.wrapping_add(0x30))?;
    let entry = buckets.wrapping_add(bucket << 5);
    let record = records.wrapping_add(item << 3);
    let head = entry.wrapping_add(slot.wrapping_add(4) << 1);
    g.set_u16(record, 0)?;
    g.set_u16(record.wrapping_add(2), 0xFFFF)?;
    g.set_u16(record.wrapping_add(4), bucket as u16)?;
    g.set_u8(record.wrapping_add(6), slot as u8)?;
    g.set_u8(record.wrapping_add(7), counted as u8)?;
    g.set_u16(record.wrapping_add(2), g.u16(head)?)?;
    g.set_u16(head, item as u16)?;
    if counted != 0 {
        let count = entry.wrapping_add(slot).wrapping_add(0x18);
        let n = g.u8(count)?;
        if n < 0xFF {
            g.set_u8(count, n + 1)?;
        }
    }
    Ok(())
}

/// `sub_82DA4E98(id)`: the name pointer of one of 332 ids (24-byte rows from `0x820862BC`), or the
/// image's "INVALID".
pub(crate) fn id_name(g: &Guest, id: u32) -> Result<u32> {
    if (0..0x14C).contains(&(id as i32)) {
        return g.u32(0x8208_62BC + 24 * id);
    }
    Ok(0x8208_81C8)
}

/// `sub_82A829B0(header)`: an archive's kind from its magic: 0 `EB`, 3 `Viv4`, 4 `ViV4`, 1 `BIG`,
/// 2 `C0FB`, else 5.
pub(crate) fn archive_kind(g: &Guest, header: u32) -> Result<u32> {
    let half = g.u16(header)?;
    if half == 0x4542 {
        return Ok(0);
    }
    let word = g.u32(header)?;
    Ok(match word {
        0x5669_7634 => 3,
        0x5669_5634 => 4,
        _ if word & 0xFFFF_FF00 == 0x4249_4700 => 1,
        _ if half == 0xC0FB => 2,
        _ => 5,
    })
}

/// `sub_82B6D848(node, offset, collection)`: an Attrib node's element count: 0 when absent, 1 when
/// not an array, else the array header's count, found inline in the layout (`0x10`), through the
/// collection's class layout (`0x20`) or at the node's data.
pub(crate) fn node_count(g: &Guest, node: u32, offset: u32, collection: u32) -> Result<u32> {
    let flags = g.u8(node.wrapping_add(0xF))?;
    if flags & 0x80 == 0 {
        return Ok(0);
    }
    if flags & 2 == 0 {
        return Ok(1);
    }
    let data = g.u32(node.wrapping_add(8))?;
    let array = if flags & 0x10 != 0 {
        data.wrapping_add(offset)
    } else if flags & 0x20 != 0 {
        let layout = g.u32(g.u32(g.u32(collection.wrapping_add(0x20))?.wrapping_add(8))?.wrapping_add(0x38))?;
        layout.wrapping_add(data)
    } else {
        data
    };
    Ok(u32::from(g.u16(array.wrapping_add(2))?))
}

/// `sub_82F52448(x)`: 0 when `x` is not an integer (or is denormal, infinite or NaN), 1 when odd, 2
/// when even. Spills `x` into its caller's frame at `sp + 0x10`, as the original does.
pub(crate) fn integer_kind(g: &mut Guest, x: f64, sp: u32) -> Result<u32> {
    g.set_u64(sp.wrapping_add(0x10), x.to_bits())?;
    let bits = x.to_bits();
    if (bits >> 48) & 0x7FF0 == 0 && bits & 0x000F_FFFF_FFFF_FFFF != 0 {
        return Ok(0);
    }
    if fp::fcfid(fp::fctid(x)) != x {
        return Ok(0);
    }
    let half = x * fp::load_double(g, 0x8201_0288)?;
    Ok(if fp::fcfid(fp::fctid(half)) != half { 1 } else { 2 })
}

/// `sub_82F59EB8(x, e)`: `x` with its exponent field set to `e + 0x3FE` (the top halfword rebuilt
/// from `(e + 0x3FE) << 4` and the sign and top mantissa bits). Spills `x` at `sp + 0x10`.
pub(crate) fn with_exponent(g: &mut Guest, x: f64, e: u64, sp: u32) -> Result<f64> {
    g.set_u64(sp.wrapping_add(0x10), x.to_bits())?;
    let top = ((e.wrapping_add(0x3FE) << 4) as u16) | ((x.to_bits() >> 48) as u16 & 0x800F);
    Ok(f64::from_bits((u64::from(top) << 48) | (x.to_bits() & 0x0000_FFFF_FFFF_FFFF)))
}

/// `sub_82DA1570(a, b)`: for each of five 0x88-byte entries and each 0x44-byte half, every pair
/// listed in `b`'s half (8-byte `{key, value}`, count at `+0x40`) is removed from `a`'s half by key,
/// the last pair moving into its place.
pub(crate) fn remove_pairs(g: &mut Guest, a: u32, b: u32) -> Result<()> {
    for entry in 0..5u32 {
        for half in 0..2u32 {
            let offset = 0x88 * entry + 0x44 * half;
            let (list, gone) = (a.wrapping_add(offset), b.wrapping_add(offset));
            let count_at = list.wrapping_add(0x40);
            let n = g.u32(gone.wrapping_add(0x40))?;
            for j in 0..n {
                let count = g.u32(count_at)?;
                let key = g.u32(gone.wrapping_add(8 * j))?;
                if count == 0 {
                    continue;
                }
                let mut i = 0u32;
                let found = loop {
                    if g.u32(list.wrapping_add(8 * i))? == key {
                        break true;
                    }
                    i += 1;
                    if i >= g.u32(count_at)? {
                        break false;
                    }
                };
                if !found {
                    continue;
                }
                let last = count.wrapping_sub(1);
                g.set_u32(count_at, last)?;
                if i < last {
                    let slot = list.wrapping_add(8 * i);
                    g.set_u32(slot, g.u32(list.wrapping_add(last.wrapping_mul(8)))?)?;
                    let tail = list.wrapping_add(g.u32(count_at)?.wrapping_mul(8));
                    g.set_u32(slot.wrapping_add(4), g.u32(tail.wrapping_add(4))?)?;
                }
            }
        }
    }
    Ok(())
}

/// `sub_82B6CCD8(out, reference)`: an instance reference (see [`instance_ref`]) to the collection
/// `reference` resolves to.
pub(crate) fn instance_from_reference(
    g: &mut Guest,
    game: &mut crate::game::Game,
    out: u32,
    reference: u32,
) -> Result<()> {
    let collection = resolve(g, game, reference)?;
    instance_ref(g, out, collection)
}

/// `sub_82D2D908(x)`: `x` (signed) floored to a hundred within 100..=700, or 0 below 100.
pub(crate) fn hundreds_tier(x: u32) -> u32 {
    for tier in [700, 600, 500, 400, 300, 200] {
        if (x as i32) >= tier {
            return tier as u32;
        }
    }
    // subf ; xoris ; addc ; subfe ; and: the carry of `(x - 100) + 0x80000064` selects 0, else 100.
    if u64::from(x.wrapping_sub(100)) + 0x8000_0064 > 0xFFFF_FFFF { 0 } else { 100 }
}

/// `sub_82974F48(this, desc, buffer, a, b, slot)`: hand a descriptor's records to slot `slot` (a
/// signed byte) of `this`: the slot's five words (`this + (slot + 181) * 20`), each of the
/// descriptor's `[+0xC]` 36-byte items pointed at its run of 72-byte entries, and `slot` stamped
/// into every entry (`+2`) and item (`+6`).
pub(crate) fn mount_slot(g: &mut Guest, this: u32, desc: u32, buffer: u32, a: u32, b: u32, slot: u32) -> Result<()> {
    let field = |offset: u32| desc.wrapping_add(offset);
    let s = slot as u8 as i8 as i32 as u32;
    let (f14, f10, n) = (g.u32(field(0x14))?, g.u32(field(0x10))?, g.u32(field(0xC))?);
    let entry = this.wrapping_add(s.wrapping_add(181).wrapping_mul(20));
    let mut cursor =
        buffer.wrapping_add(f10.wrapping_mul(2).wrapping_add(n).wrapping_mul(36)).wrapping_add(f14.wrapping_mul(24));
    g.set_u32(entry.wrapping_add(0xC), buffer)?;
    let n = g.u32(field(0xC))?;
    g.set_u32(entry, b)?;
    g.set_u32(entry.wrapping_add(4), a)?;
    g.set_u32(entry.wrapping_add(8), desc)?;
    g.set_u32(entry.wrapping_add(0x10), buffer.wrapping_add(n.wrapping_mul(36)))?;
    let row = this.wrapping_add(s.wrapping_mul(20));
    let mut i = 0u32;
    while (i as i32) < g.u32(field(0xC))? as i32 {
        let item = g.u32(row.wrapping_add(0xE30))?.wrapping_add(i.wrapping_mul(0x24));
        let runs = g.u8(item.wrapping_add(7))?;
        g.set_u32(item.wrapping_add(0x20), cursor)?;
        if runs != 0 {
            let mut j = 0u32;
            loop {
                let count = g.u8(cursor.wrapping_add(8))?;
                g.set_u32(cursor, cursor.wrapping_add(0xC))?;
                if count != 0 {
                    let (mut k, mut offset) = (0u32, 0u32);
                    loop {
                        let base = g.u32(cursor)?;
                        k += 1;
                        g.set_u8(base.wrapping_add(offset).wrapping_add(2), slot as u8)?;
                        offset = offset.wrapping_add(0x48);
                        if (k as i32) >= i32::from(g.u8(cursor.wrapping_add(8))?) {
                            break;
                        }
                    }
                }
                let count = g.u8(cursor.wrapping_add(8))?;
                j += 1;
                let base = g.u32(cursor)?;
                let runs = g.u8(item.wrapping_add(7))?;
                cursor = base.wrapping_add(u32::from(count) * 72);
                if (j as i32) >= i32::from(runs) {
                    break;
                }
            }
        }
        i += 1;
        g.set_u8(item.wrapping_add(6), slot as u8)?;
    }
    Ok(())
}

/// `sub_82F59EE0(x)`: `x`'s biased exponent less 1022 (`frexp`'s exponent for a normal `x`), sign
/// extended. Spills `x` at `sp+0x10` in the caller's frame, as the original does.
pub(crate) fn exponent_of(g: &mut Guest, x: f64, sp: u32) -> Result<u64> {
    g.set_u64(sp.wrapping_add(0x10), x.to_bits())?;
    let field = (x.to_bits() >> 52) as u32 & 0x7FF;
    Ok(i64::from(field.wrapping_sub(0x3FE) as u16 as i16) as u64)
}

/// `sub_82F59FB8(x, exponent)`: `frexp`. Zero (by the constant at `0x820100F8`) comes back as it is
/// with exponent 0; a denormal is first shifted up to normal in the spill at `sp+0x10` (the caller's
/// frame), the same stores as the original; anything else keeps its sign and mantissa under the
/// exponent 0x3FE (NaN and infinity included, which the original does not single out).
pub(crate) fn frexp(g: &mut Guest, x: f64, exponent: u32, sp: u32) -> Result<f64> {
    let spill = sp.wrapping_add(0x10);
    g.set_u64(spill, x.to_bits())?;
    let zero = f64::from_bits(g.u64(0x8201_00F8)?);
    if x == zero {
        g.set_u32(exponent, 0)?;
        return Ok(x);
    }
    let mut top = u32::from(g.u16(spill)?);
    let field = top & 0x7FF0;
    let (e, bits) = if field == 0 && (g.u32(spill)? & 0xF_FFFF != 0 || g.u32(spill.wrapping_add(4))? != 0) {
        let mut e = (-0x3FD_i32) as u32;
        let negative = x < zero;
        if top & 0x10 == 0 {
            let (mut hi, mut lo) = (g.u32(spill)?, g.u32(spill.wrapping_add(4))?);
            loop {
                hi <<= 1;
                g.set_u32(spill, hi)?;
                if lo & 0x8000_0000 != 0 {
                    hi |= 1;
                    g.set_u32(spill, hi)?;
                }
                top = u32::from(g.u16(spill)?);
                lo <<= 1;
                e = e.wrapping_sub(1);
                if top & 0x10 != 0 {
                    break;
                }
            }
            g.set_u32(spill.wrapping_add(4), lo)?;
        }
        top &= 0xFFEF;
        g.set_u16(spill, top as u16)?;
        if negative {
            top |= 0x8000;
            g.set_u16(spill, top as u16)?;
        }
        (e, g.u64(spill)?)
    } else {
        ((field >> 4).wrapping_sub(0x3FE), x.to_bits())
    };
    let top = ((bits >> 48) as u16 & 0x800F) | 0x3FE0;
    g.set_u32(exponent, e)?;
    Ok(f64::from_bits((u64::from(top) << 48) | (bits & 0x0000_FFFF_FFFF_FFFF)))
}

/// `sub_82F5D798(c)`: bit 0x8000 of the locale's character-type entry for byte `c`.
pub(crate) fn ctype_high(g: &Guest, c: u32) -> Result<u32> {
    let table = g.u32(g.u32(0x82FB_58B8)?.wrapping_add(0xC8))?;
    Ok(u32::from(g.u16(table.wrapping_add((c << 1) & 0x1FE))?) & 0x8000)
}

/// `sub_82A82918(this)`: an archive's entry count: `[[this]+4]` when it is attached directly, else
/// read from the header at `[this+8]` by the kind of `[this+0xC]` (a u16 at `+4` for kind 2, a word
/// at `+8` for kinds 1, 3 and 4, otherwise 0).
pub(crate) fn archive_count(g: &Guest, this: u32) -> Result<u32> {
    let direct = g.u32(this)?;
    if direct != 0 {
        return g.u32(direct.wrapping_add(4));
    }
    match archive_kind(g, g.u32(this.wrapping_add(0xC))?)? {
        2 => Ok(u32::from(g.u16(g.u32(this.wrapping_add(8))?.wrapping_add(4))?)),
        1 | 3 | 4 => g.u32(g.u32(this.wrapping_add(8))?.wrapping_add(8)),
        _ => Ok(0),
    }
}

/// `sub_82A81F00(this, header)`: attach an archive header: `+8` always, then by kind: kind 0 sets
/// `+0` (and, with flag 0x40 at the header's `+8`, the three table pointers at `+0x10..+0x18`),
/// any other kind `+0xC`. Returns the kind.
pub(crate) fn attach_archive(g: &mut Guest, this: u32, header: u32) -> Result<u32> {
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(8), header)?;
    let kind = archive_kind(g, header)?;
    if kind != 0 {
        g.set_u32(at(0xC), header)?;
        g.set_u32(this, 0)?;
        return Ok(kind);
    }
    g.set_u32(this, header)?;
    g.set_u32(at(0xC), 0)?;
    if (g.u16(header.wrapping_add(8))? >> 6) & 1 != 0 {
        let p = g.u32(header.wrapping_add(0x10))?.wrapping_add(g.u32(header.wrapping_add(0xC))?).wrapping_add(header);
        let first = g.u32(p)?;
        g.set_u32(at(0x10), p.wrapping_add(4))?;
        let q = first.wrapping_add(p);
        g.set_u32(at(0x14), q.wrapping_add(8))?;
        let second = g.u32(q.wrapping_add(4))?;
        g.set_u32(at(0x18), second.wrapping_add(first).wrapping_add(p).wrapping_add(0xC))?;
    }
    Ok(kind)
}

/// `sub_828DCA10(this, a, b, c, flag)`: claim the first of 16 28-byte slots at `this+0x30254` whose
/// first word is 0 (16 when none is: the original then writes past them) and fill it; then clear
/// the first byte of all 80 64-byte names at `this+0x2EE54`. Returns the slot.
pub(crate) fn claim_slot(g: &mut Guest, this: u32, a: u32, b: u32, c: u32, flag: u32) -> Result<u32> {
    let mut i = 0u32;
    while i < 16 && g.u32(this.wrapping_add(0x3_0254 + 28 * i))? != 0 {
        i += 1;
    }
    let slot = this.wrapping_add(i * 28);
    g.set_u32(slot.wrapping_add(0x3_0254), 1)?;
    g.set_u32(slot.wrapping_add(0x3_0260), c)?;
    g.set_u32(slot.wrapping_add(0x3_0264), b)?;
    g.fill(slot.wrapping_add(0x3_0258), 0, 5)?;
    g.set_u32(slot.wrapping_add(0x3_0268), a)?;
    g.set_u8(slot.wrapping_add(0x3_026C), flag as u8)?;
    for k in 0..80 {
        g.set_u8(this.wrapping_add(0x2_EE54 + 0x40 * k), 0)?;
    }
    Ok(i)
}

/// `sub_828DCB88(this, slot, backward, name)`: an entry of slot `slot` (see [`claim_slot`]; its
/// count at `+0xC`, used flags from `+4`, names at `this+0x2EE54 + (slot*5 + j)*64`): the unused
/// one named `name`, else (no name, or none matches) the first unused one, or the last when
/// `backward`. -1 when there is none, or when the list at `this+0x2EE1C` already holds
/// `{slot + 0x20, j}`. Registers are 64-bit: `j` is returned as the original leaves it.
pub(crate) fn find_entry(g: &Guest, this: u32, slot: u32, backward: u32, name: u32) -> Result<u64> {
    let base = this.wrapping_add(slot.wrapping_add(0x1B83).wrapping_mul(28));
    let n = u64::from(g.u32(base.wrapping_add(0xC))?);
    let used = |g: &Guest, j: u64| g.u8(base.wrapping_add(4).wrapping_add(j as u32));
    let low = |v: u64| v as u32 as i32;
    let mut j = n;
    if name != 0 {
        j = 0;
        while low(j) < low(n) {
            if used(g, j)? == 0 {
                let mut a = this.wrapping_add(0x2_EE54).wrapping_add(slot.wrapping_mul(5).wrapping_add(j as u32) << 6);
                let mut b = name;
                let difference = loop {
                    let (x, y) = (g.u8(a)?, g.u8(b)?);
                    let d = i32::from(x) - i32::from(y);
                    if x == 0 {
                        break d;
                    }
                    a = a.wrapping_add(1);
                    b = b.wrapping_add(1);
                    if d != 0 {
                        break d;
                    }
                };
                if difference == 0 {
                    break;
                }
            }
            j += 1;
        }
    }
    if low(j) == low(n) {
        if backward as i32 == 0 {
            j = 0;
            while low(j) < low(n) && used(g, j)? != 0 {
                j += 1;
            }
            if low(j) == low(n) {
                return Ok(u64::MAX);
            }
        } else {
            j = n.wrapping_sub(1);
            while low(j) > -1 && used(g, j)? != 0 {
                j = j.wrapping_sub(1);
            }
            if low(j) == -1 {
                return Ok(u64::MAX);
            }
        }
    }
    let head = this.wrapping_add(0x2_EE1C);
    let key = slot.wrapping_add(0x20);
    let mut node = g.u32(head)?;
    while node != head {
        let data = g.u32(node.wrapping_add(8))?;
        if g.u32(data)? == key && g.u32(data.wrapping_add(4))? == j as u32 {
            return Ok(u64::MAX);
        }
        node = g.u32(node)?;
    }
    Ok(j)
}

/// `sub_824A9DC8(_, kind, alt)`: the sound slot for `kind` 1-3, any other kind the default; the
/// second set when `alt`'s low byte is clear.
pub(crate) fn kind_slot(kind: u32, alt: u8) -> u64 {
    match (alt != 0, kind as i32) {
        (true, 1) => 0x5A,
        (true, 2) => 0x5B,
        (true, 3) => 0x5C,
        (true, _) => 0x59,
        (false, 1) => 0x5E,
        (false, 2) => 0x5F,
        (false, 3) => 0x5D,
        (false, _) => 0x60,
    }
}
