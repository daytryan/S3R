//! Game-side SFX helpers ported from the disassembly, beside [`super::leaves`]: the 3DObjPos angle
//! helpers, the SFX-collection and AudioSurfaceMap readers, the board's slewed intensity and the
//! clothing, player-slot and record bookkeeping. Frame scratch only the original reads back is not
//! reproduced, except the counted references `sub_8248CDC8` builds in a frame slot below `sp` (and
//! `sub_824A2198`'s vector merge through that slot); constants splatted through a frame assume it
//! is 16-byte aligned, as every frame here is a multiple of 16.

use core::arch::x86_64::*;

use super::leaves::{ATTRIB_CACHE, ROOT, ZERO, add_channel, bind, field_or_zero, latch, latch_b, may_play, table_word};
use crate::game::Game;
use crate::grain::board::{DEFAULT_KEY, grain_for_surface};
use crate::mathlib::{Image, Trig};
use crate::{Guest, Result, fp, vmx};

/// `sub_8248CDC8`'s class: the SFX collections it binds.
const SFX_CLASS: u64 = 0xF0CE_F367_088E_FFF8;
/// `*(0x83083C38)`: the game world (its audio frame records from `+0x2F070`).
const WORLD: u32 = 0x8308_3C38;
/// `*(0x830CFDD4)`: the listener, its position at `+0`.
pub(crate) const LISTENER: u32 = 0x830C_FDD4;
/// The 3DObjPos scratch the angle helpers read: `+0` the facing, `+0x10` the emitter (horizontal).
pub(crate) const OBJPOS: u32 = 0x8309_A620;
/// `*(0x82FDE288)`: the mode the `sub_824A8250` pair keys on.
const MODE: u32 = 0x82FD_E288;
/// Rodata: 0.0001 (the shortest length an angle takes), 65535.0 and 1/2π (the angle scale), ±1.0,
/// 0.24 (the intensity scale), 1000.0 and π/180.
const EPSILON: u32 = 0x8209_BE90;
const ANGLE_SCALE: u32 = 0x822F_8960;
const INV_TWO_PI: u32 = 0x822F_8904;
const ONE: u32 = 0x8231_A844;
pub(crate) const MINUS_ONE: u32 = 0x8216_DEE0;
const INTENSITY_SCALE: u32 = 0x8209_3D8C;
const THOUSAND: u32 = 0x8225_6FE8;
const DEGREE: u32 = 0x8206_D110;

// ------------------------------------------------------------------------------ vector helpers

/// A word in every lane (`lvlx128 ; vspltw128 0`, or a frame splat).
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn splat(word: u32) -> __m128 {
    _mm_castsi128_ps(_mm_set1_epi32(word as i32))
}

/// Guest element `i` of `v` (element 0 is SSE lane 3, as `lvx128` loads it).
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn element(v: __m128, i: usize) -> f32 {
    let mut lanes = [0f32; 4];
    unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), v) };
    lanes[3 - i]
}

/// `vspltw128 vD,v,i`.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn spl(v: __m128, i: usize) -> __m128 {
    unsafe { _mm_set1_ps(element(v, i)) }
}

/// Every lane of a compare is set (`vcmp*fp128.` and CR6's "all" bit).
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn all(mask: __m128) -> bool {
    _mm_movemask_ps(mask) == 0xF
}

/// `vsel`: `b` where `mask` is set, else `a`.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn select(a: __m128, b: __m128, mask: __m128) -> __m128 {
    unsafe { _mm_castsi128_ps(vmx::vsel(_mm_castps_si128(a), _mm_castps_si128(b), _mm_castps_si128(mask))) }
}

/// `s · rsqrt(s)`, 0 where `s == 0`: `vrsqrtefp` refined twice by `x + (x·½)(1 − s·x²)`
/// (`vmulfp128`, `vnmsubfp`, `vmaddfp`, two roundings each), then `vcmpeqfp128 0,s ; vsel`.
#[target_feature(enable = "sse4.1")]
unsafe fn length_of_square(s: __m128) -> __m128 {
    unsafe {
        let (zero, one, half) = (_mm_setzero_ps(), _mm_set1_ps(1.0), _mm_set1_ps(0.5));
        let mut x = vmx::vrsqrtefp(s);
        for _ in 0..2 {
            let error = vmx::vnmsubfp(s, vmx::vmulfp(x, x), one);
            x = vmx::vmaddfp(vmx::vmulfp(x, half), error, x);
        }
        select(vmx::vmulfp(s, x), zero, vmx::vcmpeqfp(zero, s))
    }
}

/// `vcmpeqfp128.` of two splatted singles, CR6's all-equal bit (the vector unit's equality).
pub(crate) fn equal_singles(a: u32, b: u32) -> bool {
    // The interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe { all(vmx::vcmpeqfp(splat(a), splat(b))) }
}

/// The bits of `|a − b|` over the first three elements (`vsubfp128`, `vmsum3fp128`,
/// [`length_of_square`]), element 0 as `stvx128` then `lfs`/`stfs` pass it on.
#[target_feature(enable = "sse4.1")]
pub(crate) unsafe fn distance(a: __m128, b: __m128) -> u32 {
    unsafe {
        let d = vmx::vsubfp(a, b);
        element(length_of_square(vmx::vmsum3fp(d, d)), 0).to_bits()
    }
}

/// `|v|` over elements 0 and 1 (`vmulfp128`, `vspltw128` 0 and 1, `vaddfp128`).
#[target_feature(enable = "sse4.1")]
unsafe fn planar_length(v: __m128) -> __m128 {
    unsafe {
        let squares = vmx::vmulfp(v, v);
        length_of_square(vmx::vaddfp(spl(squares, 0), spl(squares, 1)))
    }
}

/// `1/x`: `vrefp` refined twice by `r + r(1 − r·x)`.
#[target_feature(enable = "sse4.1")]
unsafe fn reciprocal(x: __m128) -> __m128 {
    unsafe {
        let one = _mm_set1_ps(1.0);
        let mut r = vmx::vrefp(x);
        for _ in 0..2 {
            r = vmx::vmaddfp(r, vmx::vnmsubfp(r, x, one), r);
        }
        r
    }
}

/// The shared body of `sub_824AE178` / `sub_824AE418`: the angle between `dir` and `rel` over their
/// first two elements, `fctiwz(acos(clamp(d̂·r̂, ±1)) × 65535 × 1/2π)` (acos `sub_82453298`), and the
/// cross term `r̂₀d̂₁ − r̂₁d̂₀` in every lane; `None` when either is shorter than 0.0001.
#[target_feature(enable = "sse4.1")]
unsafe fn plane_angle(g: &Guest, dir: __m128, rel: __m128) -> Result<Option<(u32, __m128)>> {
    unsafe {
        let epsilon = splat(g.u32(EPSILON)?);
        let (dir_length, rel_length) = (planar_length(dir), planar_length(rel));
        if !all(vmx::vcmpgefp(rel_length, epsilon)) || !all(vmx::vcmpgefp(dir_length, epsilon)) {
            return Ok(None);
        }
        let rel = vmx::vmulfp(reciprocal(rel_length), rel);
        let dir = vmx::vmulfp(reciprocal(dir_length), dir);
        let products = vmx::vmulfp(rel, dir);
        let dot = vmx::vaddfp(spl(products, 0), spl(products, 1));
        let clamped = vmx::vminfp(splat(g.u32(ONE)?), vmx::vmaxfp(splat(g.u32(MINUS_ONE)?), dot));
        let angle = vmx::vmulfp(crate::mixmap::inputs::acos(clamped), splat(g.u32(ANGLE_SCALE)?));
        let turns = vmx::vmulfp(splat(g.u32(INV_TWO_PI)?), angle);
        let cross = vmx::vsubfp(vmx::vmulfp(spl(rel, 0), spl(dir, 1)), vmx::vmulfp(spl(rel, 1), spl(dir, 0)));
        Ok(Some((fp::fctiwz_low_word(f64::from(element(turns, 0))), cross)))
    }
}

/// `lvx128` then `stvx128`: the 16-byte block holding `src` into the block holding `dst`.
fn copy_block(g: &mut Guest, dst: u32, src: u32) -> Result<()> {
    let (dst, src) = (dst & !15, src & !15);
    g.set_u64(dst, g.u64(src)?)?;
    g.set_u64(dst.wrapping_add(8), g.u64(src.wrapping_add(8))?)
}

// ------------------------------------------------------------------------------------- ports

/// `sub_824AE178(frame)`: the angle (0..=65535) from the frame's direction (`+0`) to the 3DObjPos
/// emitter seen from the frame's origin (`+0x10`), mirrored (`65535 − a`) when the cross term is
/// positive; 0 when either vector is too short.
pub(crate) fn emitter_angle(g: &Guest, frame: u32) -> Result<u32> {
    // The interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let zero = splat(g.u32(ZERO)?);
        let dir = vmx::lvx128_ps(g, frame)?;
        let rel = vmx::vsubfp(vmx::lvx128_ps(g, OBJPOS + 0x10)?, vmx::lvx128_ps(g, frame.wrapping_add(0x10))?);
        Ok(match plane_angle(g, dir, rel)? {
            Some((a, cross)) if all(vmx::vcmpgtfp(cross, zero)) => 0xFFFF_u32.wrapping_sub(a),
            Some((a, _)) => a,
            None => 0,
        })
    }
}

/// `sub_824AE418(frame, previous)`: how far the 3DObjPos facing (`+0`) has turned from `previous`:
/// its angle against `origin − emitter` (mirrored when the cross term is negative, 0 when too
/// short), then `|a − previous|`, plus 0x10000 when that is negative.
pub(crate) fn facing_turn(g: &Guest, frame: u32, previous: u32) -> Result<u32> {
    let a = unsafe {
        let zero = splat(g.u32(ZERO)?);
        let facing = vmx::lvx128_ps(g, OBJPOS)?;
        let rel = vmx::vsubfp(vmx::lvx128_ps(g, frame.wrapping_add(0x10))?, vmx::lvx128_ps(g, OBJPOS + 0x10)?);
        match plane_angle(g, facing, rel)? {
            Some((a, cross)) if all(vmx::vcmpgtfp(zero, cross)) => 0xFFFF_u32.wrapping_sub(a),
            Some((a, _)) => a,
            None => 0,
        }
    };
    let (a, previous) = (a as i32, previous as i32);
    let turn = if a > previous { a.wrapping_sub(previous) } else { previous.wrapping_sub(a) };
    Ok((if turn < 0 { turn.wrapping_add(0x1_0000) } else { turn }) as u32)
}

/// `sub_824A1608(_, key)`: the word field `0x6D18B8674D7E5337` of SFX collection `key` (or the
/// zero block's), through a counted reference in the frame slot.
pub(crate) fn sfx_word(g: &mut Guest, game: &mut Game, key: u64, sp: u32) -> Result<u32> {
    let slot = sp.wrapping_sub(0x30); // addi r3,r1,0x50 in the 0x80-byte frame
    bind(g, game, slot, SFX_CLASS, key)?;
    g.u32(field_or_zero(g, game, slot, 0x6D18_B867_4D7E_5337, 0)?)
}

/// `sub_824A2438(_, key)`: whether SFX collection `key`'s field `0x99FD793BC30CF0FA` names (its
/// doubleword `+8`) one of the 24 keys at `0x8302E298`.
pub(crate) fn sfx_listed(g: &mut Guest, game: &mut Game, key: u64, sp: u32) -> Result<u32> {
    let slot = sp.wrapping_sub(0x30);
    bind(g, game, slot, SFX_CLASS, key)?;
    let named = g.u64(field_or_zero(g, game, slot, 0x99FD_793B_C30C_F0FA, 0)?.wrapping_add(8))?;
    for i in 0..24u32 {
        if g.u64(0x8302_E298 + 8 * i)? == named {
            return Ok(1);
        }
    }
    Ok(0)
}

/// `sub_824C82A8(object, truck)`: the truck's surface. 14 (none) while the owner's `+0x155` is set,
/// or while the local player's latch (own `+0x48`, `sub_824CA688`) is up and the truck's flag
/// (`+0x1D0` for the primary truck `+0x5DC`, else `+0x1D3`) is clear; else the AudioSurfaceMap word
/// `+4` of the owner's surface (`+0x26C` primary, `+0x278` other), 3 for one past 0x8E.
pub(crate) fn truck_surface(g: &mut Guest, game: &Game, object: u32, truck: u32) -> Result<u32> {
    let at = |offset: u32| object.wrapping_add(offset);
    let primary = |g: &Guest| -> Result<bool> { Ok(truck == g.u32(at(0x5DC))?) };
    if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? != 0 && latch(g, object)? as u8 != 0 {
        let flag = if primary(g)? { 0x1D0 } else { 0x1D3 };
        if g.u8(g.u32(at(0x24))?.wrapping_add(flag))? == 0 {
            return Ok(14);
        }
    }
    let owner = g.u32(at(0x24))?;
    if g.u8(owner.wrapping_add(0x155))? != 0 {
        return Ok(14);
    }
    let surface = g.u32(owner.wrapping_add(if primary(g)? { 0x26C } else { 0x278 }))?;
    if surface as i32 >= 0x8F {
        return Ok(3);
    }
    table_word(g, game, surface, 4)
}

/// `sub_824B6E80(object)`: refresh the object from its game record (index `[[object+0x20]+0x44]`
/// into the world's 0x220-byte records at `+0x2F070`, counted at `+0xC`): the three vectors at
/// `+0xF0` to `+0x30`, the distance from the listener to `+0x60`, then the record's flag bits and
/// two singles.
pub(crate) fn refresh_from_record(g: &mut Guest, object: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    let source = g.u32(at(0x20))?;
    if source == 0 {
        return Ok(());
    }
    let index = g.u32(source.wrapping_add(0x44))? as i32;
    let records = g.u32(WORLD)?.wrapping_add(0x2_F070);
    if index == -1 || index >= g.u32(records.wrapping_add(0xC))? as i32 {
        return Ok(());
    }
    let record = records.wrapping_add((index as u32).wrapping_mul(0x220));
    for k in 0..3 {
        copy_block(g, at(0x30 + 0x10 * k), record.wrapping_add(0xF0 + 0x10 * k))?;
    }
    let length = unsafe { distance(vmx::lvx128_ps(g, at(0x30))?, vmx::lvx128_ps(g, g.u32(LISTENER)?)?) };
    g.set_u32(at(0x60), length)?;
    // (field, record word, shift, mask): the one-bit flags are bytes, the 7-bit fields words
    // (`+0x80` is `lhz +0x198 ; clrlwi 31`, bit 16 of the word).
    const FIELDS: [(u32, u32, u32, u32); 18] = [
        (0x64, 0x18C, 9, 1),
        (0x65, 0x18C, 8, 1),
        (0x66, 0x188, 4, 1),
        (0x70, 0x18C, 18, 0x7F),
        (0x67, 0x188, 3, 1),
        (0x74, 0x18C, 11, 0x7F),
        (0x68, 0x18C, 10, 1),
        (0x6C, 0x18C, 25, 0x7F),
        (0x78, 0x184, 31, 1),
        (0x80, 0x198, 16, 1),
        (0x81, 0x198, 15, 1),
        (0x82, 0x198, 9, 1),
        (0x83, 0x184, 5, 1),
        (0x84, 0x198, 13, 1),
        (0x85, 0x188, 23, 1),
        (0x86, 0x188, 30, 1),
        (0x87, 0x198, 3, 1),
        (0x88, 0x198, 2, 1),
    ];
    for (field, word, shift, mask) in FIELDS {
        let value = (g.u32(record.wrapping_add(word))? >> shift) & mask;
        if mask == 1 {
            g.set_u8(at(field), value as u8)?;
        } else {
            g.set_u32(at(field), value)?;
        }
    }
    g.set_u32(at(0x7C), g.u32(record.wrapping_add(0x16C))?)?;
    g.set_u32(at(0x8C), g.u32(record.wrapping_add(0x158))?)
}

/// `sub_824C8588(object)`: the owner's slewed intensity `+0x488`. The owner's (`[+0x24]`) `|+0x60|`
/// (first three elements) × 0.24, floored at 0 and capped by the primary truck's (`+0x5DC`) layout
/// `+0x54`, times the owner's `+0xCC`, clamped to ±cap and zeroed while either latch
/// (`sub_824CA688`, `sub_824CA6E0`) is up, moves from the old value by at most the truck's rise
/// (`0x281FF01081475899`) or fall (`0x63764B8C7EB9EC9B`) step. Returns its magnitude.
pub(crate) fn slewed_intensity(g: &mut Guest, game: &Game, object: u32) -> Result<f64> {
    let at = |offset: u32| object.wrapping_add(offset);
    let owner = g.u32(at(0x24))?;
    let speed = unsafe {
        let v = vmx::lvx128_ps(g, owner.wrapping_add(0x60))?;
        element(length_of_square(vmx::vmsum3fp(v, v)), 0)
    };
    // The primary truck's counted reference: `+0` its collection, `+4` its layout.
    let reference = at(0xB8).wrapping_add(g.u32(at(0x5DC))? << 4);
    let zero = fp::load_single(g, ZERO)?;
    let cap = fp::load_single(g, g.u32(reference.wrapping_add(4))?.wrapping_add(0x54))?;
    let scaled = fp::mul_single(f64::from(speed), fp::load_single(g, INTENSITY_SCALE)?);
    let floored = fp::fsel(fp::neg_double(scaled), zero, scaled);
    let capped = fp::fsel(fp::sub_single(cap, floored), floored, cap);
    let mut level = fp::mul_single(capped, fp::load_single(g, owner.wrapping_add(0xCC))?);
    if level > cap {
        level = cap;
    }
    let floor = fp::mul_single(cap, fp::load_single(g, MINUS_ONE)?);
    if level < floor {
        level = floor;
    }
    if latch(g, object)? as u8 != 0 || latch_b(g, object)? as u8 != 0 {
        level = zero;
    }
    let previous = fp::load_single(g, at(0x488))?;
    let key = if level > previous { 0x281F_F010_8147_5899 } else { 0x6376_4B8C_7EB9_EC9B };
    let step = fp::load_single(g, field_or_zero(g, game, reference, key, 0)?)?;
    if fp::sub_single(level, previous) > step {
        level = fp::add_single(previous, step);
    } else if fp::sub_single(previous, level) > step {
        level = fp::sub_single(previous, step);
    }
    fp::store_single(g, at(0x488), level)?;
    Ok(fp::abs_double(level))
}

/// `sub_824DC2B0(object, kind, ms, sliding)`: the body-slide inputs from the audio state
/// `[object+0x20]`. Each of six parts whose slide (`+0x210 + 4i`) is not zero (nor NaN) sets
/// `*sliding`, raises the type-4 flag with `+0x251`, and gives its material (`+0x230 + 4i`) when
/// non-zero — parts 0 and 1 always, the rest only while none was given. `*ms` = `fctiwz(+0xD4 /
/// divisor × 1000)` (field `0x787171ECD02DBBC3` of the cache's `+0x24` holder); `*kind` = 2 without
/// a material (or past 0x8F), else 4 when flagged, else the AudioSurfaceMap word `+0x28` of
/// material − 1.
pub(crate) fn body_slide(g: &mut Guest, game: &Game, object: u32, kind: u32, ms: u32, sliding: u32) -> Result<()> {
    let state = g.u32(object.wrapping_add(0x20))?;
    let zero = fp::load_single(g, ZERO)?;
    let speed = fp::load_single(g, state.wrapping_add(0xD4))?;
    let (mut material, mut flagged) = (0u32, false);
    for part in 0..6u32 {
        if !(fp::abs_double(fp::load_single(g, state.wrapping_add(0x210 + 4 * part))?) > zero) {
            continue;
        }
        g.set_u8(sliding, 1)?;
        flagged |= g.u8(state.wrapping_add(0x251))? != 0;
        let given = g.u32(state.wrapping_add(0x230 + 4 * part))?;
        if given != 0 && (part < 2 || material == 0) {
            material = given;
        }
    }
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x24))?;
    let divisor = fp::load_single(g, field_or_zero(g, game, holder, 0x7871_71EC_D02D_BBC3, 0)?)?;
    let thousand = fp::load_single(g, THOUSAND)?;
    g.set_u32(ms, fp::fctiwz_low_word(fp::mul_single(fp::div_single(speed, divisor), thousand)))?;
    let index = material.wrapping_sub(1) as i32;
    g.set_u32(kind, 2)?;
    if material == 0 || !(0..0x8F).contains(&index) {
        return Ok(());
    }
    if flagged {
        return g.set_u32(kind, 4);
    }
    g.set_u32(kind, table_word(g, game, index as u32, 0x28)?)
}

/// `sub_824898C8(system)`: the "x3" predicate — flag `0x2000` of the world's `+0x2F0D0`, or the
/// system's `+0x3A4` with the root's byte `+0x1DC`, or the system's mode `+0x424` being 8.
pub(crate) fn x3_mode(g: &Guest, system: u32) -> Result<u32> {
    if g.u32(g.u32(WORLD)?.wrapping_add(0x2_F0D0))? & 0x2000 != 0 {
        return Ok(1);
    }
    if g.u8(system.wrapping_add(0x3A4))? != 0 && g.u8(g.u32(ROOT)?.wrapping_add(0x1DC))? != 0 {
        return Ok(1);
    }
    Ok(u32::from(g.u32(system.wrapping_add(0x424))? as i32 == 8))
}

/// `sub_824A8250(object)`: a single of the cache's `+0x2C` holder, by the mode (1, 2, other) and the
/// root's `+0x414`; element 1 when the object's `+0x1B89C` is 0x24, 2 when it is 0x1F.
pub(crate) fn mode_tuning_a(g: &Guest, game: &Game, object: u32) -> Result<f64> {
    let index = match g.u32(object.wrapping_add(0x1_B89C))? as i32 {
        0x24 => 1,
        0x1F => 2,
        _ => 0,
    };
    let flag = g.u8(g.u32(ROOT)?.wrapping_add(0x414))? != 0;
    let key = match (g.u32(MODE)? as i32, flag) {
        (1, true) => 0xCAD1_FAC3_8891_DA18,
        (1, false) => 0xCCC1_8F67_7B89_6049,
        (2, true) => 0xE0F2_6347_7B89_1647,
        (2, false) => 0x7A9D_965C_3AE7_BB73,
        (_, true) => 0x60E0_221F_D3D6_F04B,
        (_, false) => 0x49AE_841B_E63F_9EB7,
    };
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x2C))?;
    fp::load_single(g, field_or_zero(g, game, holder, key, index)?)
}

/// `sub_824A83C8(object)`: a single of the cache's `+0x2C` holder, by the mode (1, 2, other);
/// element 1 when the object's `+0x1B900` is 0x1E, 2 when it is 0x1F.
pub(crate) fn mode_tuning_b(g: &Guest, game: &Game, object: u32) -> Result<f64> {
    let index = match g.u32(object.wrapping_add(0x1_B900))? as i32 {
        0x1E => 1,
        0x1F => 2,
        _ => 0,
    };
    let key = match g.u32(MODE)? as i32 {
        1 => 0x42E0_2E2F_6A88_E009,
        2 => 0x1108_BFEC_83F5_12E6,
        _ => 0xF0B8_2620_0D2E_52A4,
    };
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x2C))?;
    fp::load_single(g, field_or_zero(g, game, holder, key, index)?)
}

/// `sub_824A6960(object)`: retire the object's two 20-byte slots at `+0x1BDE4` and `+0x1BDF8`
/// (`{state, -1, player index, offset, 0}`, state 0x68 free). A slot whose player record
/// (`[object + 8 + 4·index] + offset`) is not busy (`+0x426`, none without a player) is reset; state
/// 0x63 first drops the object's pending flag `+0x1BE0C` (with `+0x1BE14`: `+0x1BE18` = 20; with
/// `+0x1BE15`: the record's `+0x484`), and the record's `+0x472` is cleared either way.
pub(crate) fn retire_slots(g: &mut Guest, object: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    for slot in [at(0x1_BDE4), at(0x1_BDF8)] {
        let state = g.u32(slot)? as i32;
        if state == 0x68 {
            continue;
        }
        // (player, record), re-read after every store as the original does.
        let record = |g: &Guest| -> Result<(u32, u32)> {
            let player = g.u32(object.wrapping_add(g.u32(slot.wrapping_add(8))?.wrapping_add(2) << 2))?;
            Ok((player, player.wrapping_add(g.u32(slot.wrapping_add(0xC))?)))
        };
        let (player, base) = record(g)?;
        if player != 0 && g.u8(base.wrapping_add(0x426))? != 0 {
            continue;
        }
        if state == 0x63 && g.u8(at(0x1_BE0C))? != 0 {
            if g.u8(at(0x1_BE14))? != 0 {
                g.set_u8(at(0x1_BE14), 0)?;
                g.set_u32(at(0x1_BE18), 0x14)?;
            }
            if g.u8(at(0x1_BE15))? != 0 {
                g.set_u8(record(g)?.1.wrapping_add(0x484), 0)?;
                g.set_u8(at(0x1_BE15), 0)?;
            }
            g.set_u8(at(0x1_BE0C), 0)?;
        }
        g.set_u8(record(g)?.1.wrapping_add(0x472), 0)?;
        for (k, word) in [0x68, u32::MAX, 0, 0, 0].into_iter().enumerate() {
            g.set_u32(slot.wrapping_add(4 * k as u32), word)?;
        }
    }
    Ok(())
}

/// `sub_824E1950()`: the class (0..=11) of the root's game flow `+0x1D4`; flow 4 splits on the
/// root's state `+0x37C`, flows 0x17..=0x19 on its byte `+0x1DC`.
pub(crate) fn flow_class(g: &Guest) -> Result<u32> {
    let root = g.u32(ROOT)?;
    let flag = g.u8(root.wrapping_add(0x1DC))? != 0;
    Ok(match g.u32(root.wrapping_add(0x1D4))? as i32 {
        0 => 11,
        4 => match g.u32(root.wrapping_add(0x37C))? as i32 {
            7 | 0x27..=0x29 | 0x2E | 0x30 => 7,
            2 | 8 | 0xF => 6,
            _ => 1,
        },
        3 => 2,
        0x19 => if flag { 6 } else { 3 },
        0x17 => if flag { 7 } else { 3 },
        // The original's r3 is 0x1_0000_0001 here (`rlwinm 0,0,30 ; addi 3`); callers read the word.
        0x18 => if flag { 1 } else { 3 },
        2 | 5 | 0x1A => 3,
        0x10 => 1,
        0xF | 0x12 => 5,
        6 => 0,
        0xC | 0xD => 4,
        0x13 | 0x15 => 8,
        0x14 => 9,
        0x1B => 10,
        _ => 11,
    })
}

/// `sub_824C1BA8(out, v, degrees)`: rotate `v` about Y by `degrees` (× π/180; the image's cosine and
/// sine rounded to single): `x' = c·x − s·z` and `z' = c·z + s·x` into elements 0 and 2 of `v`'s
/// block, which is then copied to `out`'s. `r3` stays `out`.
pub(crate) fn rotate_y(g: &mut Guest, out: u32, v: u32, degrees: u32) -> Result<()> {
    let (x, z) = (fp::load_single(g, v)?, fp::load_single(g, v.wrapping_add(8))?);
    let angle = fp::mul_single(fp::word_to_single(degrees), fp::load_single(g, DEGREE)?);
    // The original asks for each twice, of the same angle.
    let c = fp::frsp(Trig::cosine(&mut Image, g, angle)?);
    let s = fp::frsp(Trig::sine(&mut Image, g, angle)?);
    let block = v & !15;
    fp::store_single(g, block, fp::fmsub_single(c, x, fp::mul_single(s, z)))?;
    fp::store_single(g, block.wrapping_add(8), fp::fmadd_single(c, z, fp::mul_single(s, x)))?;
    copy_block(g, out, v)
}

/// `sub_824A2198(object, source)`: take `source`'s parameters. Without a source `+0x100` is cleared.
/// When the source record's id (`[[source]]`) differs from `+0x100`: the id to `+0xD0`; from SFX
/// collection `[source+0x18]` the doubleword `+8` of field `0x442A158E27F2B5AD` to `+0xD8`, its
/// layout's `+4` to `+0xE0` and field `0x463B21BB46415616` to `+0xE4`; the record's `+0x20` to
/// `+0xE8` and `+8..+0x14` into the vector at `+0xF0` (merged through the frame slot); the id to
/// `+0x100`. Then `[source+0xC]` to `+0xEC`.
pub(crate) fn take_params(g: &mut Guest, game: &mut Game, object: u32, source: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    if source == 0 {
        return g.set_u32(at(0x100), 0);
    }
    let record = |g: &Guest| g.u32(source);
    if g.u32(record(g)?)? != g.u32(at(0x100))? {
        let slot = sp.wrapping_sub(0x40); // addi r3,r1,0x50 in the 0x90-byte frame
        let key = g.u64(source.wrapping_add(0x18))?;
        bind(g, game, slot, SFX_CLASS, key)?;
        g.set_u32(at(0xD0), g.u32(record(g)?)?)?;
        g.set_u64(at(0xD8), g.u64(field_or_zero(g, game, slot, 0x442A_158E_27F2_B5AD, 0)?.wrapping_add(8))?)?;
        g.set_u32(at(0xE0), g.u32(g.u32(slot.wrapping_add(4))?.wrapping_add(4))?)?;
        g.set_u32(at(0xE4), g.u32(field_or_zero(g, game, slot, 0x463B_21BB_4641_5616, 0)?)?)?;
        g.set_u32(at(0xE8), g.u32(record(g)?.wrapping_add(0x20))?)?;
        // `lvx` the vector into the slot, `stfs` one element, `lvx`/`stvx` it back, three times.
        copy_block(g, slot, at(0xF0))?;
        for (k, offset) in [(0, 8), (4, 0xC), (8, 0x10)] {
            g.set_u32(slot.wrapping_add(k), g.u32(record(g)?.wrapping_add(offset))?)?;
            copy_block(g, at(0xF0), slot)?;
        }
        g.set_u32(at(0x100), g.u32(record(g)?)?)?;
    }
    g.set_u32(at(0xEC), g.u32(source.wrapping_add(0xC))?)
}

/// `sub_824A61C0` / `sub_824A6258(object, any)`: whether the player `[object+0xC]` is in state
/// `want` (`+0x428`: 3 and 2) while active (`+0x426`) and, unless `any`, not held (`+0x470`).
pub(crate) fn player_in_state(g: &Guest, object: u32, any: u32, want: i32) -> Result<u32> {
    let player = g.u32(object.wrapping_add(0xC))?;
    if player == 0 || g.u8(player.wrapping_add(0x426))? == 0 {
        return Ok(0);
    }
    if any as u8 == 0 && g.u8(player.wrapping_add(0x470))? != 0 {
        return Ok(0);
    }
    Ok(u32::from(g.u32(player.wrapping_add(0x428))? as i32 == want))
}

/// `sub_824C7388(object)`: the skid surface, word `+0xC` of the AudioSurfaceMap entry for the
/// owner's `+0x26C` (0 for a surface past 0x8E).
pub(crate) fn skid_surface(g: &Guest, game: &Game, object: u32) -> Result<u32> {
    let surface = g.u32(g.u32(object.wrapping_add(0x24))?.wrapping_add(0x26C))?;
    if surface as i32 >= 0x8F {
        return Ok(0);
    }
    table_word(g, game, surface, 0xC)
}

/// `sub_824C2428(object, wheel, transition)`: the wheel's AudioSurfaceMap seams entry (`+0x20`), or
/// with `transition` its transition entry (`+0x24`) plus 5, for the state's (`[object+0x20]`)
/// surface word `0x9B + wheel`; 0 for a surface past 0x8E.
pub(crate) fn wheel_seams(g: &Guest, game: &Game, object: u32, wheel: u32, transition: u32) -> Result<u32> {
    let state = g.u32(object.wrapping_add(0x20))?;
    let surface = g.u32(state.wrapping_add(wheel.wrapping_add(0x9B) << 2))?;
    if surface as i32 >= 0x8F {
        return Ok(0);
    }
    if transition as u8 == 0 {
        return table_word(g, game, surface, 0x20);
    }
    Ok(table_word(g, game, surface, 0x24)?.wrapping_add(5))
}

/// `sub_824A2030(_, source)`: `[[source+0x14]+0x40]+8` = SFX collection `[source+0x18]`'s layout
/// `+4` shaped by its curve field `0xF209C093F40A4CCC` against `x` = `[source+0xC]`: 0 →
/// `(1 − x)²`, 1 → `1 − x`, else 1.
pub(crate) fn shaped_level(g: &mut Guest, game: &mut Game, source: u32, sp: u32) -> Result<()> {
    let target = g.u32(g.u32(source.wrapping_add(0x14))?.wrapping_add(0x40))?;
    let slot = sp.wrapping_sub(0x30); // addi r3,r1,0x50 in the 0x80-byte frame
    let key = g.u64(source.wrapping_add(0x18))?;
    bind(g, game, slot, SFX_CLASS, key)?;
    let curve = g.u32(field_or_zero(g, game, slot, 0xF209_C093_F40A_4CCC, 0)?)? as i32;
    let x = fp::load_single(g, source.wrapping_add(0xC))?;
    let one = fp::load_single(g, ONE)?;
    let shape = match curve {
        0 => {
            let rest = fp::sub_single(one, x);
            fp::mul_single(rest, rest)
        }
        1 => fp::sub_single(one, x),
        _ => one,
    };
    let level = fp::load_single(g, g.u32(slot.wrapping_add(4))?.wrapping_add(4))?;
    fp::store_single(g, target.wrapping_add(8), fp::mul_single(level, shape))
}

/// `sub_824C8370(object, surface, a, b)`: the grain collection key for `surface` on the owner's
/// wheels (soft when `sub_824B23C8` is 1), its two grain slots stored to `*a` and `*b`; the default
/// key, storing nothing, for a surface without grains ([`grain_for_surface`]).
pub(crate) fn surface_grain(g: &mut Guest, object: u32, surface: u32, a: u32, b: u32) -> Result<u64> {
    let soft = may_play(g, g.u32(object.wrapping_add(0x24))?)? as i32 == 1;
    let Some(choice) = grain_for_surface(surface, soft) else {
        return Ok(DEFAULT_KEY);
    };
    g.set_u32(a, choice.slots.0)?;
    g.set_u32(b, choice.slots.1)?;
    Ok(choice.key)
}

/// `sub_82494840(x, a, b)`: the cache's `+0x88` thresholds (elements 0 and 1 of field
/// `0xE12AF885D3C3A168`) pick a band for `x` — above the first, above the second,
/// else the lowest — whose two words from the `+0x5C` holder go to `*a` and `*b`.
pub(crate) fn band_words(g: &mut Guest, game: &Game, x: f64, a: u32, b: u32) -> Result<()> {
    const BANDS: [(u64, u64); 3] = [
        (0x9D6D_2863_CFE9_08C4, 0x6771_7E23_88A8_36ED),
        (0xEC33_99A4_9055_DD8D, 0xE420_F7DD_48E0_1E0E),
        (0x6B61_C043_E53C_44CB, 0xF029_2A62_D280_EB40),
    ];
    let holder = |g: &Guest, offset: u32| -> Result<u32> { g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(offset)) };
    let threshold =
        |g: &Guest, i: u32| -> Result<f64> { fp::load_single(g, field_or_zero(g, game, holder(g, 0x88)?, 0xE12A_F885_D3C3_A168, i)?) };
    let word = |g: &Guest, key: u64| -> Result<u32> { g.u32(field_or_zero(g, game, holder(g, 0x5C)?, key, 0)?) };
    let band = if x > threshold(g, 0)? {
        0
    } else if x > threshold(g, 1)? {
        1
    } else {
        2
    };
    let (key_a, key_b) = BANDS[band];
    g.set_u32(a, word(g, key_a)?)?;
    g.set_u32(b, word(g, key_b)?)
}

/// `sub_824C0B90(kind, index, alternate)`: word `index` of a field of the cache's `+0x6C` holder,
/// picked by `kind` (0, 1, 3, other; 3 only without `alternate`) and `alternate`.
pub(crate) fn tuning_word(g: &Guest, game: &Game, kind: u32, index: u32, alternate: u32) -> Result<u32> {
    let key = match (alternate as i32 != 0, kind as i32) {
        (false, 0) => 0x6F13_3132_EF3F_8063,
        (false, 1) => 0xE518_088F_4E61_203A,
        (false, 3) => 0x3AC5_AA2D_2010_B49C,
        (false, _) => 0x4CFF_3685_5CA0_4B6F,
        (true, 0) => 0xDB56_9526_76D7_122E,
        (true, 1) => 0x0ACF_CB7E_532B_7A0B,
        (true, _) => 0x7EA3_7827_E422_8614,
    };
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x6C))?;
    g.u32(field_or_zero(g, game, holder, key, index)?)
}

/// `sub_8248D498(object, value, ms)`: when the object has a channel, append one from 0 to `value`
/// over `ms` ([`add_channel`]), set the byte at `+0x4B + count` and return the count; else -1.
pub(crate) fn add_chained(g: &mut Guest, object: u32, value: f64, ms: u64) -> Result<u64> {
    let count = object.wrapping_add(0x6C);
    if g.u32(count)? == 0 {
        return Ok(u64::MAX);
    }
    let zero = fp::load_single(g, ZERO)?;
    add_channel(g, object, zero, value, ms)?;
    g.set_u8(object.wrapping_add(g.u32(count)?).wrapping_add(0x4B), 1)?;
    Ok(u64::from(g.u32(count)?))
}

/// `sub_824B81F0(object)`: set word `+0x3C` of `[[object+0xC]+0xC]` when both links exist.
pub(crate) fn flag_grandchild(g: &mut Guest, object: u32) -> Result<()> {
    let child = g.u32(object.wrapping_add(0xC))?;
    if child == 0 {
        return Ok(());
    }
    let grandchild = g.u32(child.wrapping_add(0xC))?;
    if grandchild == 0 {
        return Ok(());
    }
    g.set_u32(grandchild.wrapping_add(0x3C), 1)
}

/// `sub_824AEC60(object)`: detach the 3DObjPos emitter (`+0x20` and `+0x1C` cleared).
pub(crate) fn detach_emitter(g: &mut Guest, object: u32) -> Result<()> {
    g.set_u32(object.wrapping_add(0x20), 0)?;
    g.set_u32(object.wrapping_add(0x1C), 0)
}

/// `sub_824BFB70(id)`: with the root's `+0x35B` set, ids 0x61..=0x65 are surfaces 0x66..=0x6A;
/// anything else is 0x8F (none).
pub(crate) fn special_surface(g: &Guest, id: u32) -> Result<u32> {
    let k = id.wrapping_sub(0x61);
    Ok(if g.u8(g.u32(ROOT)?.wrapping_add(0x35B))? != 0 && k <= 4 { 0x66 + k } else { 0x8F })
}

/// `sub_82487610(object)`: the object's state `+0x250` from the highest of three levels
/// `[0x830CFDCC] + 0xCB2C + 100·i` (indices at `0x8302CEFC`; floored at 0): 1 → 4, 2 → 3, 3 → 5,
/// and 0 turns 5 into 1. Returns the state.
pub(crate) fn level_state(g: &mut Guest, object: u32) -> Result<u32> {
    let base = g.u32(0x830C_FDCC)?;
    let mut highest = 0i32;
    for k in 0..3u32 {
        let i = g.u32(0x8302_CEFC + 4 * k)?;
        highest = highest.max(g.u32(base.wrapping_add(i.wrapping_mul(100)).wrapping_add(0xCB2C))? as i32);
    }
    let state = object.wrapping_add(0x250);
    let current = g.u32(state)?;
    let next = match highest {
        1 => 4,
        2 => 3,
        3 => 5,
        0 if current as i32 == 5 => 1,
        _ => return Ok(current),
    };
    g.set_u32(state, next)?;
    Ok(next)
}
