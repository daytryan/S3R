//! Game-side audio ports, fourth batch: the per-frame sound record (`sub_827A1B78`, its bit fields
//! packed with the original's own `rlwimi`/`rlwinm` steps and every intermediate store kept), the
//! stop of an instance by id, and three refreshes of parameter blocks redelivered under the
//! audio mutex. Every `bl` and `bctrl` goes through [`call`]; frame locals are written at the
//! original's frame addresses in its store order.

use core::arch::x86_64::*;

use super::leaves::{ATTRIB_CACHE, NO_FIELD, ZERO};
use super::{call, objects, sfx};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// `1.0`, `0.5`, `0.25`, `0.1`, `-0.1`, `-0.9` in rodata.
const ONE: u32 = 0x8231_A844;
const HALF: u32 = 0x8209_975C;
const QUARTER: u32 = 0x820C_6D98;
const TENTH: u32 = 0x8206_41A8;
const MINUS_TENTH: u32 = 0x8207_268C;
const MINUS_NINE_TENTHS: u32 = 0x822F_8E94;
/// `32767.0`, `10000.0`, `1000.0`, `500.0`, `166.66667`, `3.6`, `0.08` in rodata.
const FULL_SCALE: u32 = 0x8217_47FC;
const TEN_THOUSAND: u32 = 0x8211_61A0;
const THOUSAND: u32 = 0x8225_6FE8;
const FIVE_HUNDRED: u32 = 0x820B_D5C4;
const SIXTH_THOUSAND: u32 = 0x822F_9408;
const KMH: u32 = 0x822F_8628;
const SLOPE: u32 = 0x8208_EDA4;

/// The audio mutex handle (`[0x830684F0]`) and its kernel wrappers, and `sub_828E2D18`.
const MUTEX: u32 = 0x8306_84F0;
const WAIT: u32 = 0x82ED_FEC0;
const RELEASE: u32 = 0x82ED_FF50;
const REDELIVER: u32 = 0x828E_2D18;
/// `memcpy` (the CRT one at `0x82F52B30`).
const MEMCPY: u32 = 0x82F5_2B30;
/// `sub_824B23C8` (whether the owner may play) and `sub_824C97B8` / `sub_824C82A8`.
const MAY_PLAY: u32 = 0x824B_23C8;
const CACHE_SINGLE: u32 = 0x824C_97B8;
const TRUCK_SURFACE: u32 = 0x824C_82A8;
/// The world (`[0x83083C38]`).
const WORLD: u32 = 0x8308_3C38;

// ------------------------------------------------------------------------------ shared steps

/// `MASK(mb, me)` of the 32-bit rotate forms (bit 0 = `0x8000_0000`), wrapping when `mb > me`.
const fn mask(mb: u32, me: u32) -> u32 {
    let (high, low) = (u32::MAX >> mb, u32::MAX << (31 - me));
    if mb <= me { high & low } else { high | low }
}

/// `rlwimi ra,rs,sh,mb,me` on the low word: `rs` rotated, inserted into `ra` under the mask.
const fn rlwimi(ra: u32, rs: u32, sh: u32, mb: u32, me: u32) -> u32 {
    let m = mask(mb, me);
    (rs.rotate_left(sh) & m) | (ra & !m)
}

/// `rlwinm ra,rs,sh,mb,me` on the low word.
const fn rlwinm(rs: u32, sh: u32, mb: u32, me: u32) -> u32 {
    rs.rotate_left(sh) & mask(mb, me)
}

/// `addic ; subfe`: 1 when `x` is non-zero.
fn nonzero(x: u32) -> u32 {
    u32::from(x != 0)
}

/// `addi -k ; cntlzw ; rlwinm 27,31,31`: 1 when `x == k`.
fn equals(x: u32, k: u32) -> u32 {
    u32::from(x == k)
}

fn word(g: &Guest, base: u32, offset: u32) -> Result<u32> {
    g.u32(base.wrapping_add(offset))
}

fn byte(g: &Guest, base: u32, offset: u32) -> Result<u32> {
    Ok(u32::from(g.u8(base.wrapping_add(offset))?))
}

/// `lfs ; stfs`: a bit copy.
fn copy_word(g: &mut Guest, dst: u32, src: u32) -> Result<()> {
    let w = g.u32(src)?;
    g.set_u32(dst, w)
}

/// `lvx128 ; stvx128`: the 16-byte block holding `src` into the block holding `dst`.
pub(crate) fn copy_block(g: &mut Guest, dst: u32, src: u32) -> Result<()> {
    let block = g.span(src & !15, 16)?.to_vec();
    g.set_span(dst & !15, &block)
}

/// `stvx128` of a vector whose four elements are `w`.
fn store_splat(g: &mut Guest, at: u32, w: u32) -> Result<()> {
    let at = at & !15;
    for i in 0..4 {
        g.set_u32(at + 4 * i, w)?;
    }
    Ok(())
}

/// Element `i` of the vector `lvx128` loads from `ea`.
fn element(g: &Guest, ea: u32, i: u32) -> Result<u32> {
    g.u32((ea & !15).wrapping_add(4 * i))
}

/// The bits of `|v|` over the first three elements of the block at `ea` (`vmsum3fp128` with
/// itself, the refined `vrsqrtefp128` and its zero select: [`sfx::distance`] from the origin).
fn length(g: &Guest, ea: u32) -> Result<u32> {
    // The interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe { Ok(sfx::distance(vmx::lvx128_ps(g, ea)?, _mm_setzero_ps())) }
}

/// `vmsum3fp128` of the blocks at `a` and `b`, stored to `out` with `stvx128` and read back as
/// element 0 (`lfs`).
fn dot_into(g: &mut Guest, out: u32, a: u32, b: u32) -> Result<u32> {
    // The interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let d = vmx::vmsum3fp(vmx::lvx128_ps(g, a)?, vmx::lvx128_ps(g, b)?);
        vmx::stvx128_ps(g, out, d)?;
    }
    g.u32(out)
}

/// `lfs ; fabs`.
fn abs_single(g: &Guest, base: u32, offset: u32) -> Result<f64> {
    Ok(fp::abs_double(fp::load_single(g, base.wrapping_add(offset))?))
}

/// `vcmpgtfp128.` of two splatted singles, CR6's all-true bit.
fn greater(a: u32, b: u32) -> bool {
    // The interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let (a, b) = (_mm_castsi128_ps(_mm_set1_epi32(a as i32)), _mm_castsi128_ps(_mm_set1_epi32(b as i32)));
        _mm_movemask_ps(vmx::vcmpgtfp(a, b)) == 0xF
    }
}

/// `fctiwz ; stfd ; lwz +4`: `x` truncated to a word through the frame slot (the interpreter's
/// `fctiwz` leaves the high word zero, so the spill is the word zero-extended).
fn spill(g: &mut Guest, slot: u32, x: f64) -> Result<u32> {
    let w = fp::fctiwz_low_word(x);
    g.set_u64(slot, u64::from(w))?;
    Ok(w)
}

/// `fneg ; fsel ; fsubs ; fsel`: `x` held to `0..=hi` by the original's selects.
pub(crate) fn held(x: f64, zero: f64, hi: f64) -> f64 {
    let low = fp::fsel(fp::neg_double(x), zero, x);
    fp::fsel(fp::sub_single(hi, low), low, hi)
}

/// `cmpwi 0 ; bge ; cmpwi hi ; ble`: `v` held to `0..=hi` as signed words.
pub(crate) fn clamp(v: u32, hi: u32) -> u32 {
    if (v as i32) < 0 {
        0
    } else if v as i32 > hi as i32 {
        hi
    } else {
        v
    }
}

/// Virtual `slot` of `object` (`[[object]+slot]`): `object` in r3, `rest` from r4. Returns r3.
fn virtual_call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, object: u64, slot: u32, rest: &[u64], frame: u32) -> Result<u64> {
    let target = g.u32(g.u32(object as u32)?.wrapping_add(slot))?;
    let mut args = [object; 3];
    args[1..=rest.len()].copy_from_slice(rest);
    call(cpu, g, game, target, frame, &args[..=rest.len()])
}

/// A getter of `this`: virtual `slot` with `id` in r4, the low word of its r3.
fn get(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32, id: u64, frame: u32) -> Result<u32> {
    Ok(virtual_call(cpu, g, game, u64::from(this), slot, &[id], frame)? as u32)
}

/// When the block's first word is set, redeliver it (`sub_828E2D18(first, block + 4)`) between a
/// wait forever on the audio mutex and its release (the handle read before each).
fn redeliver(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, block: u32, frame: u32) -> Result<()> {
    let first = g.u32(block)?;
    if first == 0 {
        return Ok(());
    }
    let handle = g.u32(MUTEX)?;
    call(cpu, g, game, WAIT, frame, &[u64::from(handle), u64::MAX])?;
    call(cpu, g, game, REDELIVER, frame, &[u64::from(first), u64::from(block.wrapping_add(4))])?;
    let handle = g.u32(MUTEX)?;
    call(cpu, g, game, RELEASE, frame, &[u64::from(handle)])?;
    Ok(())
}

// ------------------------------------------------------------------------------ the record

/// The class of the per-id sound tables, and the facing threshold's key in `[this+0x20]`.
const SOUND_CLASS: u64 = 0x6918_4699_84A8_C596;
const FACING_KEY: u64 = 0xFCF7_49D0_2961_9398;

/// A surface word as the record keeps it: one less, 0x8F when it was 0 or lands outside 0..=0x8F.
fn surface_id(v: u32) -> u32 {
    if v == 0 {
        return 0x8F;
    }
    let id = v.wrapping_sub(1);
    if id as i32 > 0x8F || (id as i32) < 0 { 0x8F } else { id }
}

/// `sub_827A1B78(this, object, record, flag)`: fill the sound record at `record` for `object`
/// from its context (`[object+0x710]`'s virtual 0x5C): the flag words at `+0x94..+0xAC` bit field
/// by bit field (each step stored as the original stores it), the copied vector blocks, extents,
/// surface ids (`+0x1B4..`), the per-id table entry (`sub_82DA4E98` / `sub_82B69B08`), the four
/// tiers (`sub_827A0F58`), the pair tables merged in the frame (`sub_82DA1570`), the facing
/// tests and the linked emitter's flags (`[object+0x724]+0x70`). The original keeps r7 across
/// `sub_82D2D908` and `sub_82DA4E98` (neither touches it); the port puts it in r7 and reads it
/// back the same way.
pub(crate) fn build_record(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, object: u32, rec: u32, flag: u32) -> Result<()> {
    const FRAME: u32 = 0x3A0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = sp.wrapping_add(0x50);
    let at = |offset: u32| rec.wrapping_add(offset);

    // The context and the object's kind (virtual 0x2C).
    let base = if object != 0 { object.wrapping_add(4) } else { 0 };
    let owner = if base != 0 { base.wrapping_sub(4) } else { 0 };
    let holder = if owner != 0 { word(g, owner, 0x710)? } else { 0 };
    let ctx = virtual_call(cpu, g, game, u64::from(holder), 0x5C, &[], FRAME)? as u32;
    let kind = virtual_call(cpu, g, game, u64::from(object), 0x2C, &[], FRAME)? as u32;

    // +0x98: the flag at bit 31 and the kind at bits 16-19 ([object+0x784] for kind 6).
    let w = rlwinm(rlwinm(g.u32(at(0x98))?, 0, 1, 31), 0, 16, 11) | (((nonzero(flag & 0xFF) << 15) | (kind & 0xF)) << 16);
    g.set_u32(at(0x98), w)?;
    if rlwinm(w, 0, 12, 15) == 0x6_0000 {
        let w = rlwimi(w, word(g, object, 0x784)?, 16, 12, 15);
        g.set_u32(at(0x98), w)?;
    }
    let w = g.u32(at(0x98))?;
    let marked = if rlwinm(w, 0, 0, 0) != 0 { ctx } else { 0 };
    let seven = equals(word(g, word(g, ctx, 0x40)?, 0)?, 7);
    let cleared = rlwinm(rlwimi(w, seven, 24, 7, 7), 0, 2, 0);
    g.set_u32(at(0x98), cleared)?;
    cpu.r[7] = u64::from(cleared);
    let hundreds = call(cpu, g, game, 0x82D2_D908, FRAME, &[u64::from(word(g, word(g, ctx, 0x1C)?, 0x10)?)])?;
    if hundreds as u32 as i32 == 0x1F4 {
        g.set_u32(at(0x98), cpu.r[7] as u32 | 0x4000_0000)?;
    }
    let w = rlwinm(g.u32(at(0x98))?, 0, 23, 15);
    g.set_u32(at(0x98), w)?;
    copy_block(g, rec, word(g, ctx, 0x24)?.wrapping_add(0x40))?;
    copy_block(g, at(0x10), word(g, ctx, 0x14)?.wrapping_add(0x50))?;
    copy_block(g, at(0x20), word(g, ctx, 0x24)?.wrapping_add(0x10))?;
    copy_block(g, at(0x30), word(g, ctx, 0)?.wrapping_add(0x90))?;
    copy_block(g, at(0x40), word(g, ctx, 0)?.wrapping_add(0x80))?;
    copy_block(g, at(0x50), word(g, ctx, 4)?.wrapping_add(0x50))?;

    let w98 = g.u32(at(0x98))?;
    let mut w94 = g.u32(at(0x94))?;
    let wa0 = g.u32(at(0xA0))?;
    let w98 = rlwimi(w98, word(g, word(g, ctx, 0x18)?, 0)?, 20, 9, 11);
    g.set_u32(at(0x98), w98)?;
    w94 = rlwimi(w94, byte(g, word(g, ctx, 0x1C)?, 0x37)?, 30, 1, 1);
    g.set_u32(at(0x94), w94)?;
    w94 = rlwimi(w94, byte(g, word(g, ctx, 0x1C)?, 0x38)?, 29, 2, 2);
    g.set_u32(at(0x94), w94)?;
    let wa0 = rlwimi(wa0, byte(g, word(g, ctx, 0x1C)?, 0x39)?, 31, 0, 0);
    g.set_u32(at(0xA0), wa0)?;
    copy_word(g, at(0x68), word(g, ctx, 4)?.wrapping_add(0xA4))?;
    // |[ctx+0x24]+0x10| (with the sign cleared) through the frame.
    let distance = length(g, word(g, ctx, 0x24)?.wrapping_add(0x10))? & 0x7FFF_FFFF;
    store_splat(g, local, distance)?;
    g.set_u32(at(0x6C), distance)?;
    copy_word(g, at(0x88), word(g, ctx, 4)?.wrapping_add(0xB8))?;
    copy_word(g, at(0x64), word(g, ctx, 0x20)?.wrapping_add(0x108))?;
    let quarter = fp::load_single(g, QUARTER)?;
    let w98 = rlwinm(g.u32(at(0x98))?, 0, 9, 7);
    for (base, offset, sh, bit) in [(8, 0x1B6, 31, 0), (0x1C, 0x34, 28, 3), (0x1C, 0x36, 27, 4), (0x1C, 0x3C, 26, 5), (0x28, 0xD0, 25, 6)] {
        w94 = rlwimi(w94, byte(g, word(g, ctx, base)?, offset)?, sh, bit, bit);
        g.set_u32(at(0x94), w94)?;
    }
    g.set_u32(at(0x60), word(g, word(g, ctx, 0x28)?, 0x1C)?)?;
    copy_word(g, at(0x70), word(g, ctx, 0x28)?.wrapping_add(0x20))?;
    let w94 = rlwinm(g.u32(at(0x94))?, 0, 8, 6);
    copy_word(g, at(0x74), word(g, ctx, 0x28)?.wrapping_add(0x14))?;
    copy_word(g, at(0x78), word(g, ctx, 8)?.wrapping_add(0xB0))?;
    copy_word(g, at(0x7C), word(g, ctx, 8)?.wrapping_add(0xB8))?;
    copy_word(g, at(0x80), word(g, ctx, 8)?.wrapping_add(0xC8))?;
    // |[ctx+0x14]+0x120| through the frame.
    let distance = length(g, word(g, ctx, 0x14)?.wrapping_add(0x120))?;
    store_splat(g, local, distance)?;
    g.set_u32(at(0x8C), distance)?;
    // +0x90: the mean of [ctx+0x14]+0x230..0x23C (summed from the top).
    let d14 = word(g, ctx, 0x14)?;
    let (a, b) = (fp::load_single(g, d14.wrapping_add(0x23C))?, fp::load_single(g, d14.wrapping_add(0x238))?);
    let (c, d) = (fp::load_single(g, d14.wrapping_add(0x234))?, fp::load_single(g, d14.wrapping_add(0x230))?);
    let w94_cleared = rlwinm(w94, 0, 9, 7);
    g.set_u32(at(0xB4), u32::MAX)?;
    g.set_u32(at(0x94), w94)?;
    g.set_u32(at(0xB8), u32::MAX)?;
    g.set_u32(at(0x98), w98)?;
    g.set_u32(at(0x94), w94_cleared)?;
    let sum = fp::add_single(fp::add_single(fp::add_single(a, b), c), d);
    fp::store_single(g, at(0x90), fp::mul_single(sum, quarter))?;

    // The per-id table entry for [[ctx+0x3C]+0x98] (unless -1): +0xB4/+0xB8 and bit 8.
    let id = word(g, word(g, ctx, 0x3C)?, 0x98)?;
    if id as i32 != -1 {
        g.set_u32(at(0x94), w94_cleared | 0x0100_0000)?;
        cpu.r[7] = u64::from(id);
        let name = call(cpu, g, game, 0x82DA_4E98, FRAME, &[u64::from(id)])?;
        let w = rlwimi(g.u32(at(0x98))?, equals(cpu.r[7] as u32, 0xEA), 23, 8, 8);
        g.set_u32(at(0x98), w)?;
        let key = call(cpu, g, game, 0x82B6_9B68, FRAME, &[name])?;
        let collection = call(cpu, g, game, 0x82B6_9B08, FRAME, &[SOUND_CLASS, key])?;
        if collection as u32 != 0 {
            call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(local), collection])?;
            let layout = match g.u32(local.wrapping_add(4))? {
                0 => NO_FIELD,
                layout => layout,
            };
            let instance = g.u32(local)?;
            if instance != 0 {
                let first = word(g, layout, 0xA4)?;
                let w = g.u32(at(0x94))?;
                g.set_u32(at(0xB4), first)?;
                g.set_u32(at(0xB8), word(g, layout, 0xAC)?)?;
                let w = rlwimi(w, nonzero(byte(g, layout, 0xB0)?), 23, 8, 8);
                g.set_u32(at(0x94), w)?;
                call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(instance)])?;
            }
        }
    }

    // +0xC0 and bit 11 of +0xA8 from the last entry of the list at [ctx+0x3C]+0x10A8.
    g.set_u64(at(0xC0), 0)?;
    let wa8 = rlwinm(g.u32(at(0xA8))?, 0, 21, 19);
    g.set_u32(at(0xA8), wa8)?;
    let list = word(g, ctx, 0x3C)?.wrapping_add(0x10A8);
    let count = g.u32(list)?;
    if count as i32 > 0 {
        let end = list.wrapping_add(count.wrapping_mul(0xC8));
        let wa8 = rlwimi(wa8, u32::from(g.u8(end.wrapping_sub(4))?), 11, 20, 20);
        g.set_u32(at(0xA8), wa8)?;
        let last = g.u64(end.wrapping_sub(0x28))?;
        g.set_u64(at(0xC0), last)?;
    }
    // Bit 9 of +0xA8 unless the up component of [ctx+8]+0x90 (vmsum3fp with (0, 1, 0), in the
    // frame) is below the threshold field.
    let w = g.u32(at(0xA8))?;
    let b3925 = byte(g, word(g, ctx, 0x3C)?, 0x3925)?;
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    let w = rlwimi(w, b3925, 10, 21, 21);
    fp::store_single(g, local, zero)?;
    fp::store_single(g, local.wrapping_add(4), one)?;
    let w = rlwinm(w, 0, 23, 21);
    fp::store_single(g, local.wrapping_add(8), zero)?;
    g.set_u32(local.wrapping_add(0xC), 0)?;
    g.set_u32(at(0xA8), w)?;
    let d8 = word(g, ctx, 8)?;
    let collection = word(g, this, 0x20)?;
    let up = dot_into(g, local, local, d8.wrapping_add(0x90))?;
    let threshold = fp::load_single(g, objects::field(g, game, collection, FACING_KEY)?)?;
    if !(fp::single_from_bits(up) < threshold) {
        let w = g.u32(at(0xA8))? | 0x200;
        g.set_u32(at(0xA8), w)?;
    }
    // +0xBC from |[[ctx+0x3C]+0x3018]|.
    let v = word(g, word(g, ctx, 0x3C)?, 0x3018)? as i32;
    let magnitude = if v < 0 { v.wrapping_neg() } else { v };
    let code = match magnitude {
        3 => 1,
        4 => 2,
        5 => 4,
        m if m > 5 => 8,
        _ => 0,
    };
    g.set_u32(at(0xBC), code)?;
    for offset in [0xD0, 0xE0, 0xF0, 0x100] {
        copy_block(g, at(offset), word(g, ctx, 0)?.wrapping_add(offset))?;
    }

    // Four flags of [ctx+0x28]+0x44.. into +0x94, each with its tier when set.
    let d28 = word(g, ctx, 0x28)?;
    for (flag, value, sh, bit, tier_sh, tier_mb) in [(0x44, 0x34, 22, 9, 17, 13), (0x45, 0x38, 21, 10, 15, 15), (0x46, 0x3C, 20, 11, 13, 17), (0x47, 0x40, 19, 12, 11, 19)] {
        let w = rlwimi(g.u32(at(0x94))?, byte(g, d28, flag)?, sh, bit, bit);
        g.set_u32(at(0x94), w)?;
        if rlwinm(w, 0, bit, bit) != 0 {
            cpu.f[1] = fp::load_single(g, d28.wrapping_add(value))?;
            let tier = call(cpu, g, game, 0x827A_0F58, FRAME, &[u64::from(this)])? as u32;
            let w = rlwimi(g.u32(at(0x94))?, tier, tier_sh, tier_mb, tier_mb + 1);
            g.set_u32(at(0x94), w)?;
        }
    }
    copy_word(g, at(0x84), sfx::MINUS_ONE)?;
    if byte(g, word(g, ctx, 8)?, 0x1B8)? != 0 {
        copy_word(g, at(0x84), word(g, ctx, 0x28)?.wrapping_add(0x18))?;
    }
    copy_block(g, at(0x110), word(g, ctx, 0x28)?)?;
    let src = word(g, ctx, 0x28)?.wrapping_add(0x5C);
    call(cpu, g, game, MEMCPY, FRAME, &[u64::from(at(0x140)), u64::from(src), 0x74])?;
    let mut w = g.u32(at(0x94))?;
    for (base, offset, sh, bit) in [(0x1C, 0x3B, 5, 26), (0x14, 0x257, 4, 27), (0x18, 0xD91, 10, 21), (0x18, 0xD92, 9, 22), (0x18, 0xD93, 8, 23)] {
        w = rlwimi(w, nonzero(byte(g, word(g, ctx, base)?, offset)?), sh, bit, bit);
        g.set_u32(at(0x94), w)?;
    }

    // Surface ids and their companions from [ctx+0x18].
    for i in 0..4 {
        let d18 = word(g, ctx, 0x18)?;
        g.set_u32(at(0x1B4 + 4 * i), surface_id(word(g, d18, 0xD70 + 4 * i)?))?;
        let d18 = word(g, ctx, 0x18)?;
        g.set_u32(at(0x1C4 + 4 * i), word(g, d18, 0xD80 + 4 * i)?)?;
    }
    for i in 0..3 {
        let d18 = word(g, ctx, 0x18)?;
        g.set_u32(at(0x1D4 + 4 * i), surface_id(word(g, d18, 4 + 4 * i)?))?;
    }
    g.set_u32(at(0x200), surface_id(word(g, word(g, ctx, 0x28)?, 0x28)?))?;
    let wac = g.u32(at(0xAC))?;
    let w94 = g.u32(at(0x94))?;
    copy_word(g, at(0x1E0), word(g, ctx, 0x18)?.wrapping_add(0x14))?;
    copy_word(g, at(0x1E4), word(g, ctx, 0x28)?.wrapping_add(0x24))?;
    let wac = rlwimi(wac, equals(word(g, word(g, ctx, 0x18)?, 0x10)?, 0xC), 28, 3, 3);
    g.set_u32(at(0xAC), wac)?;
    let reloaded = g.u32(at(0xAC))?;
    let b258 = nonzero(byte(g, word(g, ctx, 0x14)?, 0x258)?);
    let mut wac = rlwinm(reloaded, 0, 5, 3);
    let w94 = rlwimi(w94, b258, 7, 24, 24);
    g.set_u32(at(0x94), w94)?;
    let b259 = nonzero(byte(g, word(g, ctx, 0x14)?, 0x259)?);
    g.set_u32(at(0xAC), wac)?;
    let w94 = rlwimi(w94, b259, 6, 25, 25);
    g.set_u32(at(0x94), w94)?;
    if word(g, word(g, ctx, 0x1C)?, 0x10)? as i32 == 0x1F7 {
        wac |= 0x0800_0000;
        g.set_u32(at(0xAC), wac)?;
    }

    // Absolute extents of [ctx+0x14]+0xC0..0xF8, the larger of each pair.
    let larger = |x: f64, y: f64| fp::fsel(fp::sub_single(x, y), x, y);
    let d14 = word(g, ctx, 0x14)?;
    fp::store_single(g, at(0x120), abs_single(g, d14, 0xC4)?)?;
    let d14 = word(g, ctx, 0x14)?;
    fp::store_single(g, at(0x124), abs_single(g, d14, 0xD4)?)?;
    let d14 = word(g, ctx, 0x14)?;
    let (d, a, b, c) = (abs_single(g, d14, 0xD8)?, abs_single(g, d14, 0xC0)?, abs_single(g, d14, 0xC8)?, abs_single(g, d14, 0xD0)?);
    fp::store_single(g, at(0x128), larger(a, b))?;
    fp::store_single(g, at(0x134), larger(c, d))?;
    let d14 = word(g, ctx, 0x14)?;
    let (f0, e8, f8, e0) = (abs_single(g, d14, 0xF0)?, abs_single(g, d14, 0xE8)?, abs_single(g, d14, 0xF8)?, abs_single(g, d14, 0xE0)?);
    fp::store_single(g, at(0x12C), larger(e0, e8))?;
    fp::store_single(g, at(0x130), larger(f0, f8))?;
    for (src, dst) in [(0x130, 0x138), (0x140, 0x13C)] {
        let v = element(g, word(g, ctx, 0x14)?.wrapping_add(src), 1)? & 0x7FFF_FFFF;
        store_splat(g, local, v)?;
        g.set_u32(at(dst), v)?;
    }

    // Bits 29 and 28 of +0x98, +0xC8/+0xCA and bit 7 of +0x9C.
    let a = if byte(g, word(g, ctx, 0x48)?, 0x133)? != 0 { 1 } else { nonzero(byte(g, word(g, ctx, 8)?, 0x1C2)?) };
    let w98 = rlwimi(g.u32(at(0x98))?, a, 29, 2, 2);
    g.set_u32(at(0x98), w98)?;
    let b = if byte(g, word(g, ctx, 0x48)?, 0x132)? != 0 { 1 } else { nonzero(byte(g, word(g, ctx, 8)?, 0x1C1)?) };
    let w98 = rlwimi(w98, b, 28, 3, 3);
    let w9c = g.u32(at(0x9C))?;
    g.set_u32(at(0x98), w98)?;
    g.set_u16(at(0xC8), word(g, word(g, ctx, 0x48)?, 0x38)? as u16)?;
    g.set_u16(at(0xCA), word(g, word(g, ctx, 0x48)?, 0x34)? as u16)?;
    let w9c = rlwimi(w9c, nonzero(byte(g, word(g, ctx, 8)?, 0x1C0)?), 7, 24, 24);
    g.set_u32(at(0x9C), w9c)?;
    if rlwinm(w9c, 0, 24, 24) == 0x80 {
        g.set_u16(at(0xC8), word(g, word(g, ctx, 8)?, 0xE0)? as u16)?;
        g.set_u16(at(0xCA), word(g, word(g, ctx, 8)?, 0xE0)? as u16)?;
    }
    // Bits 25-27 of +0x98 from [ctx+0x28]+0xD3..0xD5.
    let d28 = word(g, ctx, 0x28)?;
    let (on, side, alternate) = (byte(g, d28, 0xD4)?, byte(g, d28, 0xD3)?, byte(g, d28, 0xD5)?);
    let mode = if on != 0 {
        if side == 0 { 4 } else { 2 }
    } else if alternate != 0 {
        if side == 0 { 5 } else { 3 }
    } else {
        1
    };
    let w = rlwimi(g.u32(at(0x98))?, mode, 25, 4, 6);
    g.set_u32(at(0x98), w)?;
    let d28 = word(g, ctx, 0x28)?;
    let w9c = g.u32(at(0x9C))?;
    let wa4 = g.u32(at(0xA4))?;
    let wa0 = g.u32(at(0xA0))?;
    let v2c = word(g, d28, 0x2C)?;
    let half = fp::load_single(g, HALF)?;
    let w9c = rlwimi(w9c, v2c, 2, 27, 29);
    g.set_u32(at(0x9C), w9c)?;
    let w9c = rlwimi(word(g, word(g, ctx, 0x28)?, 0x30)?, w9c, 0, 0, 29);
    g.set_u32(at(0x9C), w9c)?;
    let wa4 = rlwimi(wa4, byte(g, word(g, ctx, 0x48)?, 0x137)?, 1, 30, 30);
    g.set_u32(at(0xA4), wa4)?;
    let d48 = word(g, ctx, 0x48)?;
    let reloaded = g.u32(at(0xA4))?;
    let wa4 = rlwimi(byte(g, d48, 0x135)?, reloaded, 0, 0, 30);
    g.set_u32(at(0xA4), wa4)?;
    let wa0 = rlwimi(byte(g, word(g, ctx, 0x48)?, 0x136)?, wa0, 0, 0, 30);
    g.set_u32(at(0xA0), wa0)?;
    copy_block(g, at(0x1F0), word(g, ctx, 0)?.wrapping_add(0x50))?;
    let x = fp::load_single(g, word(g, ctx, 4)?.wrapping_add(0xC8))?;
    // `fcmpu ; bge`: an unordered compare takes the `bge` (its LT bit is clear), so NaN gives 0.
    let below = u32::from(x < half);
    let w94 = rlwimi(g.u32(at(0x94))?, below, 3, 28, 28);
    let mut wa0 = rlwinm(g.u32(at(0xA0))?, 0, 31, 15);
    g.set_u32(at(0x94), w94)?;
    let w94 = rlwimi(w94, nonzero(byte(g, word(g, ctx, 0x14)?, 0x25A)?), 1, 30, 30);
    g.set_u32(at(0x94), w94)?;
    let w94 = rlwimi(w94, nonzero(byte(g, word(g, ctx, 0x14)?, 0x25B)?), 2, 29, 29);
    g.set_u32(at(0x94), w94)?;
    let b42 = byte(g, word(g, ctx, 0x1C)?, 0x42)?;
    g.set_u32(at(0xA0), wa0)?;
    let w94 = rlwimi(nonzero(b42), w94, 0, 0, 30);
    g.set_u32(at(0x94), w94)?;
    let v88 = word(g, word(g, ctx, 0x3C)?, 0x88)?;
    if v88 as i32 > 0 {
        wa0 = rlwimi(wa0, v88, 1, 16, 30);
        g.set_u32(at(0xA0), wa0)?;
    }
    let d3c = word(g, ctx, 0x3C)?;
    let (wa0, wa4, wa8) = (g.u32(at(0xA0))?, g.u32(at(0xA4))?, g.u32(at(0xA8))?);
    let v8c = word(g, d3c, 0x8C)?;
    g.set_u32(at(0xA0), rlwimi(wa0, v8c, 16, 1, 15))?;
    let wa4 = rlwimi(wa4, word(g, word(g, ctx, 0x3C)?, 0)?, 2, 15, 29);
    g.set_u32(at(0xA4), wa4)?;
    let v24 = word(g, word(g, ctx, 0x3C)?, 0x24)?;
    g.set_u32(at(0xA8), rlwinm((v24 << 17) | (wa8 & 0x7FFF), 0, 17, 14))?;

    // The pair tables: copied into the frame and merged twice, then two of their words tested.
    let d3c = word(g, ctx, 0x3C)?;
    let table = if byte(g, d3c, 0x3932)? != 0 { d3c.wrapping_add(0x1CE0) } else { d3c.wrapping_add(0x2688) };
    let pairs = sp.wrapping_add(0x70);
    call(cpu, g, game, MEMCPY, FRAME, &[u64::from(pairs), u64::from(table.wrapping_add(0xC8)), 0x2A8])?;
    call(cpu, g, game, 0x82DA_1570, FRAME, &[u64::from(pairs), u64::from(table.wrapping_add(0x370))])?;
    call(cpu, g, game, 0x82DA_1570, FRAME, &[u64::from(pairs), u64::from(table.wrapping_add(0x618))])?;
    if g.u32(sp.wrapping_add(0x248))? != 0 {
        let w = g.u32(at(0xA8))? | 0x1_0000;
        g.set_u32(at(0xA8), w)?;
    }
    if g.u32(sp.wrapping_add(0xB0))? != 0 {
        let w = g.u32(at(0xA8))? | 0x8000;
        g.set_u32(at(0xA8), w)?;
    }
    let src = word(g, ctx, 0x10)?.wrapping_add(0x10C);
    for i in 0..6 {
        let w = g.u32(src.wrapping_add(4 * i))?;
        g.set_u32(local.wrapping_add(4 * i), w)?;
    }
    let first = g.u32(local)?;
    let wa8 = g.u32(at(0xA8))?;
    let w98 = g.u32(at(0x98))?;
    let wa4 = g.u32(at(0xA4))?;
    let mut w98 = rlwinm(w98, 0, 24, 22);
    let wa8 = rlwimi(wa8, equals(first, 0), 14, 17, 17);
    g.set_u32(at(0xA8), wa8)?;
    let wa8 = rlwimi(wa8, byte(g, word(g, ctx, 0x3C)?, 0x3941)?, 13, 18, 18);
    g.set_u32(at(0xA8), wa8)?;
    let wa8 = rlwimi(wa8, nonzero(word(g, word(g, ctx, 0x3C)?, 0x7C)?), 12, 19, 19);
    g.set_u32(at(0xA8), wa8)?;
    let v10 = word(g, word(g, ctx, 0x3C)?, 0x10)?;
    g.set_u32(at(0x98), w98)?;
    g.set_u32(at(0xA4), rlwimi(wa4, v10, 17, 0, 14))?;
    if word(g, word(g, ctx, 0x1C)?, 0x10)? as i32 == 0x68 {
        w98 |= 0x100;
        g.set_u32(at(0x98), w98)?;
    }
    let mut w98 = rlwinm(g.u32(at(0x98))?, 0, 25, 23);
    g.set_u32(at(0x98), w98)?;
    if marked != 0 && byte(g, word(g, marked, 0x48)?, 0x130)? != 0 {
        w98 |= 0x80;
        g.set_u32(at(0x98), w98)?;
    }
    let w98 = g.u32(at(0x98))?;
    g.set_u16(at(0x208), 0)?;
    let mut w98 = rlwinm(w98, 0, 26, 24);
    g.set_u32(at(0x98), w98)?;
    if byte(g, word(g, ctx, 8)?, 0x1C3)? != 0 {
        w98 |= 0x40;
        g.set_u32(at(0x98), w98)?;
        g.set_u16(at(0x208), word(g, word(g, ctx, 8)?, 0xE4)? as u16)?;
    }

    // Bits 5-6 of +0x9C: the facing of +0x1F0 against [ctx+0x20]+0x50 (in the frame).
    let d1c = word(g, ctx, 0x1C)?;
    let w98 = g.u32(at(0x98))?;
    let w9c = g.u32(at(0x9C))?;
    let w94 = g.u32(at(0x94))?;
    let mut w9c = rlwinm(w9c, 0, 27, 24);
    let b50 = byte(g, d1c, 0x50)?;
    let tenth = fp::load_single(g, TENTH)?;
    g.set_u32(at(0x9C), w9c)?;
    let w98 = rlwimi(w98, b50, 5, 26, 26);
    g.set_u32(at(0x98), w98)?;
    if (w94 & 0x20 != 0 || w98 & 0x4000_0000 != 0) && w94 & 0x100 != 0 && (g.u32(at(0x1DC))? as i32) < 0x5E {
        let d20 = word(g, ctx, 0x20)?;
        let facing = fp::single_from_bits(dot_into(g, local, at(0x1F0), d20.wrapping_add(0x50))?);
        // `bge` / `bge` / `ble` skips: a NaN takes all three (clear LT/GT bits), so sets neither.
        if facing < fp::load_single(g, MINUS_NINE_TENTHS)? {
            w9c = rlwimi(w9c, 1, 5, 25, 26);
            g.set_u32(at(0x9C), w9c)?;
        } else if facing < tenth && facing > fp::load_single(g, MINUS_TENTH)? {
            w9c = rlwimi(w9c, 1, 6, 25, 26);
            g.set_u32(at(0x9C), w9c)?;
        }
    }
    // +0xA8 from [ctx+0x34] and [ctx+0x30], +0x210, bits 31-30 of +0xAC.
    let d34 = word(g, ctx, 0x34)?;
    let wa8 = rlwimi(g.u32(at(0xA8))?, byte(g, d34, 0x3B)?, 7, 24, 24);
    g.set_u32(at(0xA8), wa8)?;
    let wa8 = rlwimi(wa8, byte(g, word(g, ctx, 0x34)?, 0x38)?, 6, 25, 25);
    g.set_u32(at(0xA8), wa8)?;
    let mut wa8 = rlwimi(wa8, byte(g, word(g, ctx, 0x34)?, 0x39)?, 5, 26, 26);
    g.set_u32(at(0xA8), wa8)?;
    if wa8 & 0x20 == 0 {
        let d34 = word(g, ctx, 0x34)?;
        if byte(g, d34, 0x40)? != 0 {
            if byte(g, d34, 0x3C)? != 0 && byte(g, word(g, ctx, 0x18)?, 0xD94)? != 0 {
                wa8 |= 0x20;
                g.set_u32(at(0xA8), wa8)?;
            }
            if !(fp::load_single(g, at(0x1B0))? < tenth) {
                let w = g.u32(at(0xA8))? | 0x20;
                g.set_u32(at(0xA8), w)?;
            }
        }
    }
    let d34 = word(g, ctx, 0x34)?;
    let wa8 = g.u32(at(0xA8))?;
    let wac = g.u32(at(0xAC))?;
    let wa8 = rlwimi(wa8, byte(g, d34, 0x3C)?, 4, 27, 27);
    g.set_u32(at(0xA8), wa8)?;
    let d34 = word(g, ctx, 0x34)?;
    let (v20, v24) = (word(g, d34, 0x20)?, word(g, d34, 0x24)?);
    g.set_u32(at(0x210), v24)?;
    let wa8 = rlwimi(wa8, equals(v20, 1), 1, 30, 30);
    g.set_u32(at(0xA8), wa8)?;
    let d30 = word(g, ctx, 0x30)?;
    let wa8 = rlwimi(wa8, byte(g, d30, 0x70)?, 3, 28, 28);
    g.set_u32(at(0xA8), wa8)?;
    let wa8 = rlwimi(wa8, byte(g, d30, 0x71)?, 2, 29, 29);
    g.set_u32(at(0xA8), wa8)?;
    let wa8 = rlwimi(byte(g, word(g, ctx, 0x34)?, 0x3D)?, wa8, 0, 0, 30);
    g.set_u32(at(0xA8), wa8)?;
    let wac = rlwimi(wac, byte(g, word(g, ctx, 0x34)?, 0x3E)?, 31, 0, 0);
    g.set_u32(at(0xAC), wac)?;
    let wac = rlwimi(wac, byte(g, word(g, ctx, 0x1C)?, 0x51)?, 30, 1, 1);
    g.set_u32(at(0xAC), wac)?;
    // Bit 29 of +0xAC: [ctx+0x1C]+0x20 above element 1 of [ctx+0x14]+0x80, +0x70 or +0x20; the
    // row (x, 0, 0, 0) goes to the frame before each test.
    if wac & 0x4000_0000 != 0 {
        let d1c = word(g, ctx, 0x1C)?;
        let d14 = word(g, ctx, 0x14)?;
        let current = g.u32(at(0xAC))?;
        let x = g.u32(d1c.wrapping_add(0x20))?;
        let mut wac = rlwinm(current, 0, 3, 1);
        g.set_u32(local, x)?;
        g.set_u32(local.wrapping_add(4), 0)?;
        g.set_u32(local.wrapping_add(8), 0)?;
        let limits = [element(g, d14.wrapping_add(0x80), 1)?, element(g, d14.wrapping_add(0x70), 1)?, element(g, d14.wrapping_add(0x20), 1)?];
        g.set_u32(local.wrapping_add(0xC), 0)?;
        g.set_u32(at(0xAC), wac)?;
        let mut over = greater(x, limits[0]);
        for &limit in &limits[1..] {
            if over {
                break;
            }
            g.set_u32(local, x)?;
            for k in 1..4 {
                g.set_u32(local.wrapping_add(4 * k), 0)?;
            }
            over = greater(x, limit);
        }
        if over {
            wac |= 0x2000_0000;
            g.set_u32(at(0xAC), wac)?;
        }
    }
    copy_word(g, at(0x20C), word(g, ctx, 0x34)?)?;

    // The linked emitter ([object+0x724]+0x70): its flag word's top bits into +0x98 and +0x9C.
    let link = match word(g, object, 0x724)? {
        0 => 0,
        p => p.wrapping_add(0x70),
    };
    let w9c = rlwinm(g.u32(at(0x9C))?, 0, 24, 21);
    let w98 = rlwinm(g.u32(at(0x98))?, 0, 29, 26);
    g.set_u32(at(0x9C), w9c)?;
    g.set_u32(at(0x98), w98)?;
    let w9c = rlwinm(w9c, 0, 22, 20);
    g.set_u32(at(0x9C), w9c)?;
    copy_word(g, at(0x204), word(g, ctx, 0x14)?.wrapping_add(0x204))?;
    if link == 0 {
        return Ok(());
    }
    let w9c = rlwimi(w9c, word(g, g.u32(link)?, 0x24)? >> 31, 9, 22, 22);
    g.set_u32(at(0x9C), w9c)?;
    let w9c = rlwimi(w9c, word(g, g.u32(link)?, 0x24)? >> 30, 8, 23, 23);
    g.set_u32(at(0x9C), w9c)?;
    let mut w9c = rlwinm(w9c, 0, 14, 6);
    let flags = word(g, g.u32(link)?, 0x24)?;
    g.set_u32(at(0x9C), w9c)?;
    let w98 = rlwimi(w98, flags >> 28, 4, 27, 27);
    g.set_u32(at(0x98), w98)?;
    let p = g.u32(link)?;
    if rlwinm(word(g, p, 0x24)?, 4, 31, 31) != 0 {
        w9c = rlwimi(w9c, word(g, p, 8)?, 18, 7, 13);
        g.set_u32(at(0x9C), w9c)?;
    }
    let p = g.u32(link)?;
    let w98 = g.u32(at(0x98))?;
    let mut w9c = rlwinm(g.u32(at(0x9C))?, 0, 21, 13);
    let flags = word(g, p, 0x24)?;
    g.set_u32(at(0x9C), w9c)?;
    g.set_u32(at(0x98), rlwimi(w98, flags >> 27, 3, 28, 28))?;
    let p = g.u32(link)?;
    if rlwinm(word(g, p, 0x24)?, 5, 31, 31) != 0 {
        w9c = rlwimi(w9c, word(g, p, 0x10)?, 11, 14, 20);
        g.set_u32(at(0x9C), w9c)?;
    }
    let p = g.u32(link)?;
    let w9c = g.u32(at(0x9C))?;
    let flags = word(g, p, 0x24)?;
    let w9c = rlwimi(w9c, flags >> 26, 10, 21, 21) & 0x01FF_FFFF;
    g.set_u32(at(0x9C), w9c)?;
    let p = g.u32(link)?;
    if rlwinm(word(g, p, 0x24)?, 6, 31, 31) != 0 {
        g.set_u32(at(0x9C), rlwimi(w9c, word(g, p, 0x20)?, 25, 0, 6))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ instances

/// The sound system (`[0x8307762C]`: lock virtuals `+0x54`/`+0x58`, command ring `+0x30`/`+0xCC`)
/// and its instance list (`[0x83036F54]`, linked at `+0x50`, the id at `link - 0x14`).
const SYSTEM: u32 = 0x8307_762C;
const INSTANCES: u32 = 0x8303_6F54;
/// The ring command an instance stop posts.
const STOPPED: u32 = 0x82B1_DC00;

/// `sub_82B1DCD0(id)`: inside the sound system's lock, find instance `id` (-10 when there is
/// none). For each of its `[+0xA]` voice records (from `instance + [+0x1C]`, each
/// `([+0x27] + [+0x24] + 0xF) * 4` bytes): unlink it (`sub_828E2D78(record+4, record+0xC)`) and
/// retire every grain on its chain (`[+0x38]`, biased by `[+0x34]`: flag `+0xC` set, then
/// `sub_82B1C150`). Hand `[+0x48]` to `[[SYSTEM]+0x24]`'s virtual 0xC, set `+0x44`, post
/// `{STOPPED, 0, id}` to the ring. Returns 0. The leave gets r3 as the last call left it.
pub(crate) fn stop_instance(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u32) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    let system = g.u32(SYSTEM)?;
    let r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, system, objects::ENTER, r3, FRAME)?;
    let mut link = g.u32(INSTANCES)?;
    let node = loop {
        if link == 0 {
            let r3 = cpu.r[3];
            objects::lock_at(cpu, g, game, system, objects::LEAVE, r3, FRAME)?;
            return Ok(-10i64 as u64);
        }
        let node = link.wrapping_sub(0x50);
        if g.u32(link.wrapping_sub(0x14))? == id {
            break node;
        }
        link = g.u32(node.wrapping_add(0x50))?;
    };
    let mut record = g.u32(node.wrapping_add(0x1C))?.wrapping_add(node);
    if g.u16(node.wrapping_add(0xA))? != 0 {
        let mut done = 0u32;
        loop {
            call(cpu, g, game, 0x828E_2D78, FRAME, &[u64::from(record.wrapping_add(4)), u64::from(record.wrapping_add(0xC))])?;
            let mut grain = g.u32(record.wrapping_add(0x38))?;
            while grain != 0 {
                let bias = g.u32(record.wrapping_add(0x34))?;
                let next = g.u32(grain)?;
                let voice = bias.wrapping_add(grain);
                g.set_u32(voice.wrapping_add(0xC), 1)?;
                call(cpu, g, game, 0x82B1_C150, FRAME, &[u64::from(voice)])?;
                grain = next;
            }
            let size = (u32::from(g.u8(record.wrapping_add(0x27))?) + u32::from(g.u8(record.wrapping_add(0x24))?) + 0xF) << 2;
            done += 1;
            let count = u32::from(g.u16(node.wrapping_add(0xA))?);
            record = record.wrapping_add(size);
            if (done as i32) >= (count as i32) {
                break;
            }
        }
    }
    let handoff = g.u32(node.wrapping_add(0x48))?;
    if handoff != 0 {
        let target = word(g, g.u32(SYSTEM)?, 0x24)?;
        virtual_call(cpu, g, game, u64::from(target), 0xC, &[u64::from(handoff), 0], FRAME)?;
    }
    g.set_u32(node.wrapping_add(0x44), 1)?;
    let base = g.u32(system.wrapping_add(0x30))?;
    let offset = g.u32(system.wrapping_add(0xCC))?;
    g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(0xC))?;
    let slot = base.wrapping_add(offset);
    g.set_u32(slot, STOPPED)?;
    g.set_u32(slot.wrapping_add(4), 0)?;
    g.set_u32(slot.wrapping_add(8), id)?;
    let r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, system, objects::LEAVE, r3, FRAME)?;
    Ok(0)
}

// ------------------------------------------------------------------------------ parameter blocks

/// The level field of `[this+0x24]`'s collection that `sub_824C1F18` scales by 32767.
const LEVEL_KEY: u64 = 0x2F29_F403_8486_3C8C;

/// `sub_824C1F18`'s slew: `target` moved at most 100 from `previous` (signed words).
fn slew(target: u32, previous: u32) -> u32 {
    let (t, p) = (target as i32, previous as i32);
    if t > p && t.wrapping_sub(p) > 100 {
        p.wrapping_add(100) as u32
    } else if t < p && p.wrapping_sub(t) > 100 {
        p.wrapping_sub(100) as u32
    } else {
        target
    }
}

/// `sub_824C1F18(this)`: when `[this+0x10]` is enabled (byte `+0x34`), refresh the four blocks at
/// `[this+0x34..0x40]`: the getters (virtuals 0x34-0x40; level id 6 instead of 1 when
/// `sub_824B23C8` says 1) clamped into `+8..+0x1C`, `+4` = 32767, the speed curve of
/// `[[this+0x20]+0xD0]` at `+0x24`, the play state at `+0x30`, the slewed `[[this+0x20]+0xCC]`
/// (kept at `this+0x98`) at `+0x40`, the 32767 scalings at `+0x44`/`+0x4C`, two flags at
/// `+0x48`/`+0x34`, `[[this+0x28]+0x10]` at `+0x38`; then redeliver each.
pub(crate) fn refresh_four_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x100;
    if byte(g, word(g, this, 0x10)?, 0x34)? == 0 {
        return Ok(());
    }
    let slot = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let full = fp::load_single(g, FULL_SCALE)?;
    let thousand = fp::load_single(g, THOUSAND)?;
    let scale = fp::load_single(g, TEN_THOUSAND)?;
    let one = fp::load_single(g, ONE)?;
    let zero = fp::load_single(g, ZERO)?;
    let slope = fp::load_single(g, SLOPE)?;
    let half = fp::load_single(g, HALF)?;
    for i in 0..4 {
        let entry = this.wrapping_add(0x34 + 4 * i);
        let mut level = get(cpu, g, game, this, 0x3C, 1, FRAME)?;
        if call(cpu, g, game, MAY_PLAY, FRAME, &[u64::from(word(g, this, 0x20)?)])? as u32 as i32 == 1 {
            level = get(cpu, g, game, this, 0x3C, 6, FRAME)?;
        }
        let p34 = get(cpu, g, game, this, 0x34, 0, FRAME)?;
        let p38 = get(cpu, g, game, this, 0x38, 2, FRAME)?;
        let p3c = get(cpu, g, game, this, 0x3C, 5, FRAME)?;
        let p40a = get(cpu, g, game, this, 0x40, 3, FRAME)?;
        let p40b = get(cpu, g, game, this, 0x40, 4, FRAME)?;
        let owner = word(g, this, 0x20)?;
        let block = g.u32(entry)?;
        let speed = fp::load_single(g, owner.wrapping_add(0xD0))?;
        g.set_u32(block.wrapping_add(4), 0x7FFF)?;
        let block = g.u32(entry)?;
        let curve = spill(g, slot, fp::mul_single(held(fp::mul_single(fp::sub_single(speed, half), slope), zero, one), scale))?;
        g.set_u32(block.wrapping_add(8), clamp(level, 0x7FFF))?;
        for (offset, value, hi) in [(0xC, p3c, 0x7FFF), (0x18, p40a, 0x61A8), (0x1C, p40b, 0x61A8), (0x10, p34, 0x1_0000), (0x14, p38, 0x2000), (0x24, curve, 0x2710)] {
            let block = g.u32(entry)?;
            g.set_u32(block.wrapping_add(offset), clamp(value, hi))?;
        }
        let playing = call(cpu, g, game, MAY_PLAY, FRAME, &[u64::from(word(g, this, 0x20)?)])? as u32;
        let block = g.u32(entry)?;
        g.set_u32(block.wrapping_add(0x30), clamp(playing, 1))?;
        let owner = word(g, this, 0x20)?;
        let previous = word(g, this, 0x98)?;
        let target = spill(g, slot, fp::mul_single(fp::load_single(g, owner.wrapping_add(0xCC))?, thousand))?;
        let slewed = slew(target, previous);
        g.set_u32(this.wrapping_add(0x98), slewed)?;
        let magnitude = if (slewed as i32) < 0 { slewed.wrapping_neg() } else { slewed };
        let block = g.u32(entry)?;
        g.set_u32(block.wrapping_add(0x40), clamp(magnitude, 0x3E8))?;
        let source = word(g, this, 0x28)?;
        let block = g.u32(entry)?;
        let scaled = spill(g, slot, fp::mul_single(fp::load_single(g, source)?, full))?;
        g.set_u32(block.wrapping_add(0x44), clamp(scaled, 0x7FFF))?;
        let owner = word(g, this, 0x20)?;
        let on = byte(g, owner, 0x154)? != 0 || byte(g, owner, 0x153)? != 0;
        let block = g.u32(entry)?;
        g.set_u32(block.wrapping_add(0x48), u32::from(on))?;
        let field = objects::field(g, game, word(g, this, 0x24)?, LEVEL_KEY)?;
        let value = fp::load_single(g, field)?;
        let block = g.u32(entry)?;
        let scaled = spill(g, slot, fp::mul_single(value, full))?;
        g.set_u32(block.wrapping_add(0x4C), clamp(scaled, 0x7FFF))?;
        let owner = word(g, this, 0x20)?;
        let on = byte(g, owner, 0x14D)? != 0 || byte(g, owner, 0x14E)? != 0;
        let block = g.u32(entry)?;
        g.set_u32(block.wrapping_add(0x34), u32::from(on))?;
        let source = word(g, this, 0x28)?;
        let block = g.u32(entry)?;
        g.set_u32(block.wrapping_add(0x38), clamp(word(g, source, 0x10)?, 0xF))?;
        let block = g.u32(entry)?;
        redeliver(cpu, g, game, block, FRAME)?;
    }
    Ok(())
}

/// One of `sub_824C9948`'s two blocks (`[this+at]`): level (virtual 0x3C, id `first`) at `+0x30`
/// with `+4` = 32767, virtuals 0x34(0) / 0x38(8) at `+8`/`+0xC`, the speed over the cached
/// single `tier` (`sub_824C97B8`) times 3.6, held to 0..1, times 10000 at `+0x10`, `+0x18` = 0,
/// the truck surface (`sub_824C82A8`, retried with the other side on 0xE; 0xD from byte
/// `[this+0x24]+0x155` when both are 0xE) at `+0x1C`, a flag at `+0x20`, virtuals 0x3C(0x13) /
/// 0x40(0x11) / 0x40(0x12) at `+0x24`/`+0x28`/`+0x2C`; then redeliver it.
#[allow(clippy::too_many_arguments)]
fn refresh_pair_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, at: u32, first: u64, tier: u64, speed: f64, slot: u32) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let level = get(cpu, g, game, this, 0x3C, first, FRAME)?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(4), 0x7FFF)?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0x30), clamp(level, 0x7FFF))?;
    let p34 = get(cpu, g, game, this, 0x34, 0, FRAME)?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(8), clamp(p34, 0x1_0000))?;
    let p38 = get(cpu, g, game, this, 0x38, 8, FRAME)?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0xC), clamp(p38, 0x2000))?;
    call(cpu, g, game, CACHE_SINGLE, FRAME, &[tier])?;
    let ratio = fp::div_single(speed, cpu.f[1]);
    let b = word(g, this, at)?;
    let (kmh, zero, one, scale) = (fp::load_single(g, KMH)?, fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?, fp::load_single(g, TEN_THOUSAND)?);
    let curve = spill(g, slot, fp::mul_single(held(fp::mul_single(ratio, kmh), zero, one), scale))?;
    g.set_u32(b.wrapping_add(0x10), clamp(curve, 0x2710))?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0x18), 0)?;
    let side = word(g, this, 0x5DC)?;
    let mut surface = call(cpu, g, game, TRUCK_SURFACE, FRAME, &[u64::from(this), u64::from(side)])? as u32;
    let mut both = false;
    if surface as i32 == 0xE {
        let other = equals(word(g, this, 0x5DC)?, 0);
        surface = call(cpu, g, game, TRUCK_SURFACE, FRAME, &[u64::from(this), u64::from(other)])? as u32;
        both = surface as i32 == 0xE;
    }
    if !both {
        let b = word(g, this, at)?;
        g.set_u32(b.wrapping_add(0x1C), clamp(surface, 0xD))?;
    } else if byte(g, word(g, this, 0x24)?, 0x155)? != 0 {
        let b = word(g, this, at)?;
        g.set_u32(b.wrapping_add(0x1C), 0xD)?;
    }
    let owner = word(g, this, 0x24)?;
    let on = byte(g, owner, 0x154)? != 0 || byte(g, owner, 0x153)? != 0;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0x20), u32::from(on))?;
    let level = get(cpu, g, game, this, 0x3C, 0x13, FRAME)?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0x24), clamp(level, 0x7FFF))?;
    let p40a = get(cpu, g, game, this, 0x40, 0x11, FRAME)?;
    let p40b = get(cpu, g, game, this, 0x40, 0x12, FRAME)?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0x28), clamp(p40a, 0x61A8))?;
    let b = word(g, this, at)?;
    g.set_u32(b.wrapping_add(0x2C), clamp(p40b, 0x61A8))?;
    let b = word(g, this, at)?;
    redeliver(cpu, g, game, b, FRAME)
}

/// `sub_824C9948(this)`: the blocks at `[this+0x518]` (level id 7, cached single 0) and
/// `[this+0x51C]` (id 9, single 3), each when set ([`refresh_pair_block`]); the speed
/// `[[this+0x24]+0xD0]` is read once on entry.
pub(crate) fn refresh_pair_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let slot = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let d24 = word(g, this, 0x24)?;
    let first = word(g, this, 0x518)?;
    let speed = fp::load_single(g, d24.wrapping_add(0xD0))?;
    if first != 0 {
        refresh_pair_block(cpu, g, game, this, 0x518, 7, 0, speed, slot)?;
    }
    if word(g, this, 0x51C)? != 0 {
        refresh_pair_block(cpu, g, game, this, 0x51C, 9, 3, speed, slot)?;
    }
    Ok(())
}

/// The ratio field of the Attrib cache's `+0x44` collection that `sub_824DD6F0` divides by.
const RATIO_KEY: u64 = 0x5A49_D603_680E_E3FF;

/// `sub_824DD6F0(this)`: refresh the block at `[this+0x24]` (getters 0x3C(2) / 0x34(0) /
/// 0x38(1), scalings of `[this+0x20]+0xDC/+0xE0/+0xEC/+0xF0/+0x104`, and the world state at
/// `[[0x83083C38]+0x2FCB4]`: `+0x30` from `+0x18` when `+0x10`, `+0x34`/`+0x38` from `+0xA8`
/// when `+0xA4`) and the one at `[this+0x28]` (`+4` = 32767, getters 0x3C(4/5/6/3), and
/// `[[this+0x20]+0xD4]` over the ratio field held to 0..1 times 10000 at `+0x34`), each when
/// set, each redelivered.
pub(crate) fn refresh_world_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let slot = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let scale = fp::load_single(g, TEN_THOUSAND)?;
    let zero = fp::load_single(g, ZERO)?;
    if word(g, this, 0x24)? != 0 {
        for (getter, id, offset, hi) in [(0x3C, 2, 4, 0x7FFF), (0x34, 0, 0x10, 0xFFFF), (0x38, 1, 0x14, 0x2000)] {
            let value = get(cpu, g, game, this, getter, id, FRAME)?;
            let b = word(g, this, 0x24)?;
            g.set_u32(b.wrapping_add(offset), clamp(value, hi))?;
        }
        let five_hundred = fp::load_single(g, FIVE_HUNDRED)?;
        let owner = word(g, this, 0x20)?;
        let b = word(g, this, 0x24)?;
        let x = fp::load_single(g, owner.wrapping_add(0xDC))?;
        let w = spill(g, slot, fp::mul_single(x, five_hundred))?;
        g.set_u32(b.wrapping_add(0x2C), clamp(w, 0x3E8))?;
        let b = word(g, this, 0x24)?;
        let owner = word(g, this, 0x20)?;
        g.set_u32(b.wrapping_add(0x3C), clamp(equals(byte(g, owner, 0xE0)?, 0), 1))?;
        let thousand = fp::load_single(g, THOUSAND)?;
        for (src, dst) in [(0xEC, 0x20), (0xF0, 0x24)] {
            let owner = word(g, this, 0x20)?;
            let b = word(g, this, 0x24)?;
            let x = fp::load_single(g, owner.wrapping_add(src))?;
            let w = spill(g, slot, fp::mul_single(x, thousand))?;
            g.set_u32(b.wrapping_add(dst), clamp(w, 0x2710))?;
        }
        let owner = word(g, this, 0x20)?;
        let rate = fp::load_single(g, SIXTH_THOUSAND)?;
        let b = word(g, this, 0x24)?;
        let x = fp::mul_single(fp::load_single(g, owner.wrapping_add(0x104))?, rate);
        let w = spill(g, slot, held(x, zero, thousand))?;
        g.set_u32(b.wrapping_add(0x28), clamp(w, 0x2710))?;
        let world = g.u32(WORLD)?;
        let b = word(g, this, 0x24)?;
        let state = word(g, world, 0x2_FCB4)?;
        g.set_u32(b.wrapping_add(0x34), 0)?;
        let b = word(g, this, 0x24)?;
        g.set_u32(b.wrapping_add(0x30), 0)?;
        if byte(g, state, 0x10)? != 0 {
            let x = fp::load_single(g, state.wrapping_add(0x18))?;
            let b = word(g, this, 0x24)?;
            let w = spill(g, slot, fp::mul_single(x, thousand))?;
            g.set_u32(b.wrapping_add(0x30), clamp(w, 0x3E8))?;
        }
        if byte(g, state, 0xA4)? != 0 {
            let b = word(g, this, 0x24)?;
            g.set_u32(b.wrapping_add(0x34), 1)?;
            let x = fp::load_single(g, state.wrapping_add(0xA8))?;
            let b = word(g, this, 0x24)?;
            let w = spill(g, slot, fp::mul_single(x, scale))?;
            g.set_u32(b.wrapping_add(0x38), clamp(w, 0x2710))?;
        }
        let b = word(g, this, 0x24)?;
        redeliver(cpu, g, game, b, FRAME)?;
    }
    let b = word(g, this, 0x28)?;
    if b == 0 {
        return Ok(());
    }
    g.set_u32(b.wrapping_add(4), 0x7FFF)?;
    for (id, offset) in [(4, 0x20), (5, 0x24), (6, 0x38), (3, 0x2C)] {
        let value = get(cpu, g, game, this, 0x3C, id, FRAME)?;
        let b = word(g, this, 0x28)?;
        g.set_u32(b.wrapping_add(offset), clamp(value, 0x7FFF))?;
    }
    let cache = g.u32(ATTRIB_CACHE)?;
    let owner = word(g, this, 0x20)?;
    let holder = word(g, cache, 0x44)?;
    let speed = fp::load_single(g, owner.wrapping_add(0xD4))?;
    let field = objects::field(g, game, g.u32(holder)?, RATIO_KEY)?;
    let ratio = fp::div_single(speed, fp::load_single(g, field)?);
    let b = word(g, this, 0x28)?;
    let one = fp::load_single(g, ONE)?;
    let w = spill(g, slot, fp::mul_single(held(ratio, zero, one), scale))?;
    g.set_u32(b.wrapping_add(0x34), clamp(w, 0x2710))?;
    let b = word(g, this, 0x28)?;
    redeliver(cpu, g, game, b, FRAME)
}
