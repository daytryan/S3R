//! Round 41 (file 27): the DMix mixer's per-frame level code and the stream pool's release. The
//! mixer's frame (`sub_8294F5E8`): the frame time, the parameter slots' shaped values and levels,
//! the sub-mix gains, the 3D mixes (`sub_82951658`), the event mixes (`sub_82950250`) with their
//! envelopes (`sub_82951440`, `sub_82951148`, `sub_82950D40`), the sub- and master-mix sums and the
//! master controls (`sub_8294FC88`); the gain-to-level lookup (`sub_8294AF70`), the shaped fraction
//! (`sub_8294B5F8`), a mix setting (`sub_8294BCC0`) and three DMix destructors; the stream pool's
//! release (`sub_82B47DA8` and its scheduler process `sub_82B476C0`) and a stream's (`sub_82B49238`,
//! `sub_82B48F28`, `sub_82B49438`). The level and amplitude tables the originals read inline are
//! [`level_of`] and [`amplitude_of`]. Every `bl`, `bctrl` and tail `b` goes through [`call`] with the
//! registers the callee reads; single-precision steps use the [`fp`] helpers in the original's
//! order, and float branches follow the original (an unordered compare takes `ble`, `bge` and `bne`,
//! which test a bit `fcmpu` leaves clear, and none of `blt`, `bgt`, `beq`).

use super::call;
use super::leaves::ZERO;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// `sub_8294B668(x, kind)`: the Q15 shaping curve.
const SHAPE: u32 = 0x8294_B668;
/// `sub_8294B4D8(cents)`: a pitch in cents as a ratio (f1).
const CENTS_TO_RATIO: u32 = 0x8294_B4D8;
/// [`shaped_fraction`] and [`gain_to_level`], reached through [`call`] as the originals reach them.
const SHAPED_FRACTION: u32 = 0x8294_B5F8;
const GAIN_TO_LEVEL: u32 = 0x8294_AF70;
/// The table [`level_of`] reads, and the one [`amplitude_of`] reads backwards.
const LEVELS: u32 = 0x82FD_BFB0;
const AMPLITUDES: u32 = 0x82FD_BFAC;
/// 1.0, 32767.0, 1/32767 and 16.666 (a frame in ms).
const ONE: u32 = 0x8231_A844;
const FULL_SCALE: u32 = 0x8217_47FC;
const PER_FULL_SCALE: u32 = 0x822F_8898;
const SHORT_SPAN: u32 = 0x822F_8ADC;
/// The floor of a level: -100 dB in hundredths.
const SILENT: u32 = -10000i32 as u32;

// ---------------------------------------------------------------- shared steps

/// `mullw` then `srawi 15`: the low words' Q15 product.
fn q15(a: u32, b: u32) -> u32 {
    ((a as i32).wrapping_mul(b as i32) >> 15) as u32
}

/// The level (hundredths of a dB) of a Q15 amplitude, the lookup the mixers inline: k = leading
/// zeros - 17 puts the amplitude in [0x4000 >> k, 0x8000 >> k) for k in 0..=14, and its place there,
/// scaled to 0..=0x1FF, picks a word of the table at 0x82FDBFB0, less 602·(k + 1). 0 and anything
/// from 0x8000 up are [`SILENT`].
fn level_of(g: &Guest, amplitude: u32) -> Result<u32> {
    let k = amplitude.leading_zeros().wrapping_sub(17);
    if k > 14 {
        return Ok(SILENT);
    }
    let above = amplitude - (0x4000 >> k);
    // Below 0x200 the original builds the offset with `rlwimi`, whose kept low bits (all ones) are
    // the index's own: the top of the step.
    let index = if k <= 5 { above >> (5 - k) } else { (above << (k - 5)) + (1 << (k - 5)) - 1 };
    Ok(g.u32(LEVELS.wrapping_add(index << 2))?.wrapping_sub(602 * (k + 1)))
}

/// The Q15 amplitude of a level (hundredths of a dB), the lookup the mixers inline: q = level /
/// -602 halvings (`divw`) and the rest r = level - 602·trunc(level / 602) (the multiply-high form);
/// the word at 0x82FDBFAC - 4·(-r) shifted right q (arithmetic), 0 past 15 halvings. A positive
/// level reads past the table, as the original does.
fn amplitude_of(g: &Guest, level: u32) -> Result<u32> {
    let level = level as i32;
    let halvings = level.wrapping_div(-602) as u32;
    let floor = (((i64::from(level) * 0x1B37_484B) >> 32) as i32) >> 6;
    let whole = floor.wrapping_add(((floor as u32) >> 31) as i32);
    let rest = level.wrapping_sub(whole.wrapping_mul(602));
    if halvings > 15 {
        return Ok(0);
    }
    let word = g.u32(AMPLITUDES.wrapping_sub((rest.wrapping_neg() as u32) << 2))?;
    Ok(((word as i32) >> halvings) as u32)
}

/// A level held to -10000..=0 (`cmpwi`, then the `addic`/`srwi`/`subfze`/`and` that keeps only a
/// level at or below 0).
fn clamp_level(level: u32) -> u32 {
    match level as i32 {
        l if l < -10000 => SILENT,
        l if l > 0 => 0,
        _ => level,
    }
}

/// The originals' counted loops: `body(k)` for k = 0, 1, ... while k is below the signed word at
/// `count`, read before the first pass and after each.
fn each(g: &mut Guest, count: u32, mut body: impl FnMut(&mut Guest, u32) -> Result<()>) -> Result<()> {
    let mut k = 0u32;
    while (k as i32) < (g.u32(count)? as i32) {
        body(g, k)?;
        k = k.wrapping_add(1);
    }
    Ok(())
}

/// The low half of `value` into the 16-bit field `field` of `block`: the word at 4·(field >> 1),
/// its high half for an odd field and its low half for an even one, the other half kept.
fn put_field(g: &mut Guest, block: u32, field: u32, value: u32) -> Result<()> {
    let at = block.wrapping_add((field >> 1) << 2);
    let keep = 0xFFFFu32 << ((field.wrapping_sub(1) & 1) << 4);
    let word = ((value & 0xFFFF) << ((field & 1) << 4)) | (g.u32(at)? & keep);
    g.set_u32(at, word)
}

/// [`shaped_fraction`] through [`call`]: `kind` in r3, `x` in f1; its f1.
fn shape(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, kind: u32, x: f64) -> Result<f64> {
    cpu.f[1] = x;
    call(cpu, g, game, SHAPED_FRACTION, frame, &[u64::from(kind)])?;
    Ok(cpu.f[1])
}

/// Unlink `node` (`+0` next, `+4` previous) from the list whose first node is the word at `head`.
fn unlink(g: &mut Guest, head: u32, node: u32) -> Result<()> {
    if g.u32(head)? == node {
        let next = g.u32(node)?;
        g.set_u32(head, next)?;
    }
    let previous = g.u32(node.wrapping_add(4))?;
    if previous != 0 {
        let next = g.u32(node)?;
        g.set_u32(previous, next)?;
    }
    let next = g.u32(node)?;
    if next != 0 {
        let previous = g.u32(node.wrapping_add(4))?;
        g.set_u32(next.wrapping_add(4), previous)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- small DMix pieces

/// `sub_8294AF70(x)`: the level of the linear gain x (f1) as the mixers keep it: for x above 1.0 the
/// level ([`level_of`]) of 32767 / x times -1.993157, else (NaN too) that of x × 32767 times 1.993157,
/// made a word (`fctiwz`).
pub(crate) fn gain_to_level(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let x = cpu.f[1];
    let one = fp::load_single(g, ONE)?;
    let full = fp::load_single(g, FULL_SCALE)?;
    let (amplitude, scale) = if !(x > one) {
        (fp::mul_single(x, full), fp::load_single(g, 0x822F_8AE4)?)
    } else {
        (fp::div_single(full, x), fp::load_single(g, 0x822F_8AE0)?)
    };
    let level = level_of(g, fp::fctiwz_low_word(amplitude))?;
    cpu.r[3] = u64::from(fp::fctiwz_low_word(fp::mul_single(fp::word_to_single(level), scale)));
    Ok(())
}

/// `sub_8294B5F8(kind, x)`: the shaping curve on a fraction: x (f1) × 32767 made a word, shaped by
/// `sub_8294B668(word, kind)` for a kind up to 9 (0 past it), then × 1/32767 (f1).
pub(crate) fn shaped_fraction(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let kind = cpu.r[3];
    let shaped = if kind as u32 > 9 {
        0
    } else {
        let word = fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::load_single(g, FULL_SCALE)?));
        call(cpu, g, game, SHAPE, FRAME, &[u64::from(word), kind])?
    };
    cpu.f[1] = fp::mul_single(fp::word_to_single(shaped as u32), fp::load_single(g, PER_FULL_SCALE)?);
    Ok(())
}

/// `sub_8294BCC0(this, index, kind)`: a 16-bit setting from the word table `[this+0xC]`: half
/// `index & 1` (from the low end) of word `index >> 1`. Kind 1 takes it signed as cents
/// (`sub_8294B4D8`) and returns the ratio × 4096 made a word; kind 3 the half; kinds 0, 2 and 4 its
/// low 15 bits; a higher kind or a missing table 0.
pub(crate) fn mix_setting(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let table = g.u32((cpu.r[3] as u32).wrapping_add(0xC))?;
    if table == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let index = cpu.r[4] as u32;
    let word = g.u32(table.wrapping_add((((index as i32) >> 1) as u32) << 2))?;
    let half = ((word as i32) >> ((index & 1) << 4)) as u32;
    cpu.r[3] = match cpu.r[5] as u32 {
        1 => {
            let mut cents = u64::from(half & 0xFFFF);
            if cents & 0x8000 != 0 {
                cents |= 0xFFFF_0000;
            }
            call(cpu, g, game, CENTS_TO_RATIO, FRAME, &[cents])?;
            u64::from(fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::load_single(g, 0x822F_889C)?)))
        }
        3 => u64::from(half & 0xFFFF),
        0 | 2 | 4 => u64::from(half & 0x7FFF),
        _ => 0,
    };
    Ok(())
}

/// `sub_8294BBF0(this, flags)`: the DMixIO object's destructor: vtable 0x82316B54; with flags bit 0
/// the object goes back to the current heap (`sub_828AAF88`, its virtual 0xC with the object and 0).
/// Returns this.
pub(crate) fn destroy_io_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    g.set_u32(this_raw as u32, 0x8231_6B54)?;
    if cpu.r[4] & 1 != 0 {
        let heap = call(cpu, g, game, 0x828A_AF88, FRAME, &[])?;
        let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
        call(cpu, g, game, free, FRAME, &[heap, this_raw, 0])?;
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// A DMix destructor `(this, flags)` whose block goes back through `sub_8294B858`: `vtable` to `+0`,
/// then with flags bit 0 `sub_8294B858(this)`. Returns this.
fn destroy_dmix_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, vtable: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    g.set_u32(this_raw as u32, vtable)?;
    if cpu.r[4] & 1 != 0 {
        call(cpu, g, game, 0x8294_B858, FRAME, &[this_raw])?;
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_8294C500(this, flags)`: the "NFSMixMap" destructor (vtable 0x82316B78, freed by
/// `sub_8294B858` with flags bit 0). Returns this.
pub(crate) fn destroy_mix_map(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_dmix_block(cpu, g, game, 0x8231_6B78)
}

/// `sub_82951D58(this, flags)`: the "NFSMixMapState" destructor (vtable 0x82316B84, freed by
/// `sub_8294B858` with flags bit 0). Returns this.
pub(crate) fn destroy_map_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_dmix_block(cpu, g, game, 0x8231_6B84)
}

// ---------------------------------------------------------------- the mixer's frame

/// `sub_8294F5E8(this, seconds, frame)`: the mixer's frame. `+0x230` takes the old `+0x22C`, `+0x84`
/// the seconds (f1), `+0x22C` them × 29.97, `+0x88` × 1000 (ms), `+0x7C` the old `+0x80` and `+0x80`
/// the frame (r5). Each parameter slot (16 bytes from `[+0x184]`, `[+0xD0]` of them) takes at `+0xC`
/// its value `[[+4]]` shaped by its kind (the low nibble of `+0`; `sub_8294B668`, 0 past 9) and at
/// `+8` that one's level ([`level_of`]). Each sub-mix pair (8 bytes from `[+0x190]`, `[+0x1D0]` of
/// them: an entry and a holder) puts at the holder's `+8` the Q15 product of (the entry's `+8` plus
/// the level of 0x7FFF less its gain `+0xC` scaled by 0x7FFF less the slot `[holder]`'s shaped value)
/// and the values its words `[holder+4]` point at (as many as the byte `+4` of the entry's record).
/// Then the 3D mixes (`sub_82951658`) and the event mixes (`sub_82950250`). Each sub-mix sum (pairs
/// from `[+0x1B4]`, `[+0x1D8]`) with a word list totals the values its `[entry+8] & 0xFF` words point
/// at into `+4`, held to the record's `+4` (its high half & 0x7FFF down to its low half as a negative
/// word). Each master mix (pairs from `[+0x1C0]`, `[+0x1DC]`) puts at `+8` the record's signed half
/// `+4` plus the values of its words when its block `[holder+0x10]` is live (bit 0 of `+0x3C`), else
/// -10000. Then the master controls (`sub_8294FC88`).
pub(crate) fn update_mixer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let seconds = cpu.f[1];
    let previous = g.u32(at(0x80))?;
    g.set_u32(at(0x230), g.u32(at(0x22C))?)?;
    fp::store_single(g, at(0x84), seconds)?;
    let ms = fp::mul_single(seconds, fp::load_single(g, 0x8225_6FE8)?);
    let frames = fp::mul_single(seconds, fp::load_single(g, 0x822F_8F00)?);
    fp::store_single(g, at(0x22C), frames)?;
    fp::store_single(g, at(0x88), ms)?;
    g.set_u32(at(0x7C), previous)?;
    g.set_u32(at(0x80), cpu.r[5] as u32)?;
    let slots = g.u32(at(0x184))?;
    each(g, at(0xD0), |g, k| {
        let slot = slots.wrapping_add(k << 4);
        let kind = u32::from(g.u8(slot)?) & 0xF;
        let shaped = if kind > 9 {
            0
        } else {
            let value = g.u32(g.u32(slot.wrapping_add(4))?)?;
            call(cpu, g, game, SHAPE, FRAME, &[u64::from(value), u64::from(kind)])? as u32
        };
        g.set_u32(slot.wrapping_add(0xC), shaped)?;
        let level = level_of(g, shaped)?;
        g.set_u32(slot.wrapping_add(8), level)
    })?;
    let pairs = g.u32(at(0x190))?;
    each(g, at(0x1D0), |g, k| {
        let pair = pairs.wrapping_add(k << 3);
        let holder = g.u32(pair.wrapping_add(4))?;
        let entry = g.u32(pair)?;
        let slot = g.u32(holder)?;
        let scaled = q15(0x7FFFu32.wrapping_sub(g.u32(slot.wrapping_add(0xC))?), g.u32(entry.wrapping_add(0xC))?);
        let level = level_of(g, 0x7FFFu32.wrapping_sub(scaled))?;
        let total = g.u32(entry.wrapping_add(8))?.wrapping_add(level);
        let mut product = 0x7FFF;
        let words = g.u32(holder.wrapping_add(4))?;
        if words != 0 {
            let count = g.u8(g.u32(entry)?.wrapping_add(4))?;
            for n in 0..u32::from(count) {
                product = q15(g.u32(g.u32(words.wrapping_add(n << 2))?)?, product);
            }
        }
        g.set_u32(holder.wrapping_add(8), q15(product, total))
    })?;
    call(cpu, g, game, 0x8295_1658, FRAME, &[this_raw])?;
    call(cpu, g, game, 0x8295_0250, FRAME, &[this_raw])?;
    let pairs = g.u32(at(0x1B4))?;
    each(g, at(0x1D8), |g, k| {
        let pair = pairs.wrapping_add(k << 3);
        let sum = g.u32(pair.wrapping_add(4))?;
        let entry = g.u32(pair)?;
        if g.u32(sum)? == 0 {
            return Ok(());
        }
        let count = g.u32(entry.wrapping_add(8))? & 0xFF;
        g.set_u32(sum.wrapping_add(4), 0)?;
        let words = g.u32(sum)?;
        for n in 0..count {
            let value = g.u32(g.u32(words.wrapping_add(n << 2))?)?;
            let total = g.u32(sum.wrapping_add(4))?.wrapping_add(value);
            g.set_u32(sum.wrapping_add(4), total)?;
        }
        let range = g.u32(g.u32(entry)?.wrapping_add(4))?;
        let high = (range >> 16) & 0x7FFF;
        if (g.u32(sum.wrapping_add(4))? as i32) > (high as i32) {
            g.set_u32(sum.wrapping_add(4), high)?;
        }
        let low = range | 0xFFFF_0000;
        if (g.u32(sum.wrapping_add(4))? as i32) < (low as i32) {
            g.set_u32(sum.wrapping_add(4), low)?;
        }
        Ok(())
    })?;
    let pairs = g.u32(at(0x1C0))?;
    each(g, at(0x1DC), |g, k| {
        let pair = pairs.wrapping_add(k << 3);
        let holder = g.u32(pair.wrapping_add(4))?;
        let entry = g.u32(pair)?;
        let block = g.u32(holder.wrapping_add(0x10))?;
        if g.u32(block.wrapping_add(0x3C))? & 1 == 0 {
            return g.set_u32(holder.wrapping_add(8), SILENT);
        }
        let half = u32::from(g.u16(g.u32(entry)?.wrapping_add(4))?);
        g.set_u32(holder.wrapping_add(8), half)?;
        if half & 0x8000 != 0 {
            g.set_u32(holder.wrapping_add(8), half | 0xFFFF_0000)?;
        }
        if g.u32(g.u32(pair.wrapping_add(4))?.wrapping_add(4))? == 0 {
            return Ok(());
        }
        let count = g.u32(entry.wrapping_add(8))? & 0xFF;
        let words = g.u32(holder.wrapping_add(4))?;
        for n in 0..count {
            let value = g.u32(g.u32(words.wrapping_add(n << 2))?)?;
            let total = value.wrapping_add(g.u32(holder.wrapping_add(8))?);
            g.set_u32(holder.wrapping_add(8), total)?;
        }
        Ok(())
    })?;
    call(cpu, g, game, 0x8294_FC88, FRAME, &[this_raw]).map(drop)
}

/// The bit of the curve kind in a 3D row's second word for each quadrant of the mix value.
const QUADRANT_CURVE: [u32; 4] = [28, 16, 24, 20];

/// `sub_82951658(this)`: the 3D mixes. On a new frame (`+0x80` not `+0x7C`) each shared entry (20
/// bytes from `[+0x1A4]`, `[+0x164]` of them) takes at `+4` the first of its record's rows (the low
/// nibble of the record's first byte counts them, 24 bytes each from `+4`) whose low nibble is the
/// frame, else the first one of nibble 0 (like the original, a record without one spins here), with
/// `+0xC` the old frame, `+8` the frame and `+0x10` 0. Then each mix pair (8 bytes from `[+0x1A0]`,
/// `[+0x1D4]` of them: the entry and a 64-byte block): with its input `[block+4]` live (bit 0 of
/// `+0x3C`), the row's axis (bits 12..15 of its first word: 0 the input's `+4`, 1 its `+0`, else
/// -1.0) and value (bits 8..11: 0 its `+0xC`, 1 its `+8`, else 0, kept at `+8`) give a position in
/// two ranges (quadrant q = bits 14..15 of the value: the pairs of singles at `+0x20 + 8q` and the
/// next one round). Past both ends: `+0xC` -10000, `+0x10` and `+0x14` 0. Otherwise each range's
/// fraction × 32767 is shaped (`sub_8294B668` with the row's kind for the quadrant, 0 past 9; the
/// second 0x7FFF while the value sits on the quadrant's edge), mixed by twice the value's place in
/// the quadrant into `+0x10`, with its level ([`level_of`]) at `+0xC`. A row with a reach (the low
/// half of its second word) then tracks the axis: `+0x1C` the change of the position `+0x18` (1.0
/// first while it is 0.0), and `+0x14` eases a fifth of the way toward the level of reach / (the
/// input's `+0x34` or `+0x38` plus reach) (`sub_8294AF70`), or 0.0 once after the input's reset bit
/// (31 or 30 of `+0x3C`, cleared). A dead input gives `+0xC` -10000 and `+0x10`, `+8`, `+0x14` 0.
pub(crate) fn update_3d_mixes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u32(at(0x80))? != g.u32(at(0x7C))? {
        let entries = g.u32(at(0x1A4))?;
        each(g, at(0x164), |g, k| {
            let entry = entries.wrapping_add(k.wrapping_mul(0x14));
            let record = g.u32(entry)?;
            let mut wanted = g.u32(at(0x80))?;
            let rows = u32::from(g.u8(record)?) & 0xF;
            loop {
                let mut row = record.wrapping_add(4);
                for _ in 0..rows {
                    if u32::from(g.u8(row)?) & 0xF == wanted {
                        g.set_u32(entry.wrapping_add(4), row)?;
                        g.set_u32(entry.wrapping_add(0xC), g.u32(at(0x7C))?)?;
                        g.set_u32(entry.wrapping_add(8), g.u32(at(0x80))?)?;
                        return g.set_u32(entry.wrapping_add(0x10), 0);
                    }
                    row = row.wrapping_add(0x18);
                }
                wanted = 0;
            }
        })?;
    }
    let pairs = g.u32(at(0x1A0))?;
    let (full, ease) = (fp::load_single(g, FULL_SCALE)?, fp::load_single(g, 0x8208_EA7C)?);
    let (minus_one, one, zero) = (fp::load_single(g, 0x8216_DEE0)?, fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    each(g, at(0x1D4), |g, k| {
        let pair = pairs.wrapping_add(k << 3);
        let block = g.u32(pair.wrapping_add(4))?;
        let input = g.u32(block.wrapping_add(4))?;
        let field = |offset: u32| block.wrapping_add(offset);
        if g.u32(input.wrapping_add(0x3C))? & 1 == 0 {
            for (offset, value) in [(0xC, SILENT), (0x10, 0), (8, 0), (0x14, 0)] {
                g.set_u32(field(offset), value)?;
            }
            return Ok(());
        }
        let row = g.u32(g.u32(pair)?.wrapping_add(4))?;
        let (word, curves) = (g.u32(row)?, g.u32(row.wrapping_add(4))?);
        let axis = (word >> 12) & 0xF;
        let position = match axis {
            0 => fp::load_single(g, input.wrapping_add(4))?,
            1 => fp::load_single(g, input)?,
            _ => minus_one,
        };
        let value = match (word >> 8) & 0xF {
            0 => g.u32(input.wrapping_add(0xC))?,
            1 => g.u32(input.wrapping_add(8))?,
            _ => 0,
        };
        g.set_u32(field(8), value)?;
        let quadrant = (value >> 14) & 3;
        let place = value.wrapping_sub(quadrant << 14);
        let kind = (curves >> QUADRANT_CURVE[quadrant as usize]) & 0xF;
        let (near_at, far_at) = (field(0x20 + 8 * quadrant), field(0x20 + 8 * ((quadrant + 1) & 3)));
        let (near_low, near_high) = (fp::load_single(g, near_at)?, fp::load_single(g, near_at.wrapping_add(4))?);
        let (far_low, far_high) = (fp::load_single(g, far_at)?, fp::load_single(g, far_at.wrapping_add(4))?);
        if position > near_high && position > far_high {
            g.set_u32(field(0xC), SILENT)?;
            g.set_u32(field(0x10), 0)?;
            return g.set_u32(field(0x14), 0);
        }
        let (mut near, mut far) = (position, position);
        if near < near_low {
            near = near_low;
        }
        if far < far_low {
            far = far_low;
        }
        if near > near_high {
            near = near_high;
        }
        if far > far_high {
            far = far_high;
        }
        let near = fp::div_single(fp::sub_single(near, near_low), fp::sub_single(near_high, near_low));
        let far = fp::div_single(fp::sub_single(far, far_low), fp::sub_single(far_high, far_low));
        let near = fp::fctiwz_low_word(fp::mul_single(near, full));
        let far = fp::fctiwz_low_word(fp::mul_single(far, full));
        let near = if kind > 9 { 0 } else { call(cpu, g, game, SHAPE, FRAME, &[u64::from(near), u64::from(kind)])? as u32 };
        let far = if place == 0 {
            0x7FFF
        } else if kind > 9 {
            0
        } else {
            call(cpu, g, game, SHAPE, FRAME, &[u64::from(far), u64::from(kind)])? as u32
        };
        let twice = place << 1;
        g.set_u32(field(0x10), q15(0x7FFFu32.wrapping_sub(twice), near).wrapping_add(q15(twice, far)))?;
        let level = level_of(g, g.u32(field(0x10))?)?;
        g.set_u32(field(0xC), level)?;
        let reach = g.u32(row.wrapping_add(4))? & 0xFFFF;
        if reach == 0 {
            return Ok(());
        }
        let reach = fp::word_to_single(reach);
        let input = g.u32(field(4))?;
        let flags = g.u32(input.wrapping_add(0x3C))?;
        // Axis 1 tracks the input's `+0`, reset by bit 31, over `+0x34`; any other its `+4`, bit 30, `+0x38`.
        let (moved_at, reset, spread_at) = if axis == 1 { (0, 0x8000_0000, 0x34) } else { (4, 0x4000_0000, 0x38) };
        let moved = fp::load_single(g, input.wrapping_add(moved_at))?;
        let target = if flags & reset != 0 {
            g.set_u32(input.wrapping_add(0x3C), flags & !reset)?;
            zero
        } else {
            let mut spread = fp::add_single(fp::load_single(g, input.wrapping_add(spread_at))?, reach);
            if !(spread > zero) {
                spread = reach;
            }
            cpu.f[1] = fp::div_single(reach, spread);
            fp::word_to_single(call(cpu, g, game, GAIN_TO_LEVEL, FRAME, &[])? as u32)
        };
        if fp::load_single(g, field(0x1C))? == zero {
            fp::store_single(g, field(0x1C), one)?;
        }
        let last = fp::load_single(g, field(0x18))?;
        let change = if !(moved > last) { fp::sub_single(last, moved) } else { fp::sub_single(moved, last) };
        fp::store_single(g, field(0x1C), change)?;
        fp::store_single(g, field(0x18), moved)?;
        let eased = g.u32(field(0x14))?;
        let step = fp::fctiwz_low_word(fp::mul_single(fp::sub_single(target, fp::word_to_single(eased)), ease));
        g.set_u32(field(0x14), eased.wrapping_sub(step))
    })
}

/// `sub_82950250(this)`: the event mixes (pairs from `[+0x194]`, `[+0x1E0]` of them: an entry
/// {record, level, gain} and a 48-byte block, see [`Envelope`]). A block that is idle (`+0`) with its
/// trigger `[[+0x10]]` off is cleared (with `+0x18` -10000 for a record with bit 9). Otherwise its
/// time `+4` grows by the frame's ms (`this+0x88`), its envelope steps by the record's kind (the low
/// nibble of its first byte: 0 `sub_82951440`, 1 `sub_82951148`, 3 `sub_82950D40`) and `+0x18`
/// takes the level ([`level_of`]) of: with bit 9, the envelope value `+0x1C`; for a positive bias (the
/// low half of the record's `+4`) the value scaled by the gain, less the gain, plus 0x7FFF (then plus
/// the entry's level); else 0x7FFF less the scaled value. With patch words (`+0x14`, the record's
/// byte `+4` of them), their values' Q15 product then scales `+0x18`: as a level through its
/// amplitude ([`amplitude_of`]) with bit 9, else directly.
pub(crate) fn update_event_mixes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let this = cpu.r[3] as u32;
    let pairs = g.u32(this.wrapping_add(0x194))?;
    let zero = fp::load_single(g, ZERO)?;
    each(g, this.wrapping_add(0x1E0), |g, k| {
        let pair_raw = u64::from(pairs) + 8 * u64::from(k);
        let pair = pair_raw as u32;
        let block = g.u32(pair.wrapping_add(4))?;
        let entry = g.u32(pair)?;
        let field = |offset: u32| block.wrapping_add(offset);
        if g.u32(block)? == 0 && g.u32(g.u32(field(0x10))?)? == 0 {
            fp::store_single(g, field(4), zero)?;
            g.set_u32(field(8), 0)?;
            fp::store_single(g, field(0xC), zero)?;
            g.set_u32(block, 0)?;
            g.set_u32(field(0x1C), 0)?;
            g.set_u32(field(0x18), 0)?;
            if g.u32(g.u32(entry)?)? & 0x200 != 0 {
                g.set_u32(field(0x18), SILENT)?;
            }
            return Ok(());
        }
        let time = fp::add_single(fp::load_single(g, this.wrapping_add(0x88))?, fp::load_single(g, field(4))?);
        fp::store_single(g, field(4), time)?;
        let envelope = match u32::from(g.u8(g.u32(g.u32(pair)?)?)?) & 0xF {
            0 => Some(0x8295_1440),
            1 => Some(0x8295_1148),
            3 => Some(0x8295_0D40),
            _ => None,
        };
        if let Some(envelope) = envelope {
            call(cpu, g, game, envelope, FRAME, &[pair_raw])?;
        }
        let record = g.u32(entry)?;
        let bias = g.u32(record.wrapping_add(4))? as u16 as i16;
        let fixed = g.u32(record)? & 0x200 != 0;
        let level = if fixed {
            level_of(g, g.u32(field(0x1C))?)?
        } else {
            let gain = g.u32(entry.wrapping_add(8))?;
            let scaled = q15(g.u32(field(0x1C))?, gain);
            if bias > 0 {
                level_of(g, scaled.wrapping_sub(gain).wrapping_add(0x7FFF))?.wrapping_add(g.u32(entry.wrapping_add(4))?)
            } else {
                level_of(g, 0x7FFFu32.wrapping_sub(scaled))?
            }
        };
        g.set_u32(field(0x18), level)?;
        let block = g.u32(pair.wrapping_add(4))?;
        let words = g.u32(block.wrapping_add(0x14))?;
        if words == 0 {
            return Ok(());
        }
        let count = g.u8(g.u32(g.u32(pair)?)?.wrapping_add(4))?;
        let mut product = 0x7FFF;
        for n in 0..u32::from(count) {
            product = q15(g.u32(g.u32(words.wrapping_add(n << 2))?)?, product);
        }
        if fixed {
            let amplitude = amplitude_of(g, g.u32(block.wrapping_add(0x18))?)?;
            let level = level_of(g, q15(amplitude, product))?;
            return g.set_u32(block.wrapping_add(0x18), level);
        }
        let block = g.u32(pair.wrapping_add(4))?;
        let level = g.u32(block.wrapping_add(0x18))?;
        g.set_u32(block.wrapping_add(0x18), q15(level, product))
    })
}

/// `sub_8294FC88(this)`: the master controls. Each master pair (8 bytes from `[+0x1C0]`, `[+0x1DC]`
/// of them: an entry whose `+0xC` is its control list, and a slot with the base `+8`, the direct
/// sources `[+0xC]` and the 64-byte block `+0x10`) runs its list: a header (mode = bits 24..27, count
/// = the low 5 bits), then words naming a 16-bit field of the block (bits 26..30, see [`put_field`]),
/// a source (bits 21..25) and a signed delta (the low half). With the block dead (bit 0 of `+0x3C`)
/// only the first word's field is written: 0 for mode 1, 25000 for mode 2, else -10000. Otherwise
/// each word's field takes, from a direct source (below the entry's direct count, the high half of
/// `+8`, & 0x1F) whose record `[+4]` is the parameter block: with the word's bit 31 that block's
/// `+8`; else by mode, 1 its `+0x14` + base + delta to 2400 at most (0 under -4800), 2 base + delta
/// held to -10000..=0, 0 and 4 the amplitude ([`amplitude_of`]) of its `+0xC` + base + delta held so,
/// others the base. Without a direct source the base + delta: 1 held to -4800..=2400, 2 as cents
/// (held to -10000..=0, `sub_8294B4D8`) × 25000 made a word, 0 and 4 the amplitude of it held,
/// others held to 0..=25000.
pub(crate) fn write_master_controls(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let this = cpu.r[3] as u32;
    let pairs = g.u32(this.wrapping_add(0x1C0))?;
    let scale = fp::load_single(g, 0x8211_61A4)?;
    each(g, this.wrapping_add(0x1DC), |g, k| {
        let pair = pairs.wrapping_add(k << 3);
        let cursor = g.u32(g.u32(pair)?.wrapping_add(0xC))?;
        let block = g.u32(g.u32(pair.wrapping_add(4))?.wrapping_add(0x10))?;
        let header = g.u32(cursor)?;
        let mode = (header >> 24) & 0xF;
        let mut word_at = cursor.wrapping_add(4);
        if g.u32(block.wrapping_add(0x3C))? & 1 == 0 {
            let value = match mode {
                1 => 0,
                2 => 25000,
                _ => SILENT,
            };
            return put_field(g, block, (g.u32(word_at)? >> 26) & 0x1F, value);
        }
        for _ in 0..header & 0x1F {
            let word = g.u32(word_at)?;
            word_at = word_at.wrapping_add(4);
            let entry = g.u32(pair)?;
            let slot = g.u32(pair.wrapping_add(4))?;
            let source = (word >> 21) & 0x1F;
            let direct = u32::from(g.u16(entry.wrapping_add(8))?) & 0x1F;
            let block = g.u32(slot.wrapping_add(0x10))?;
            let delta = word as u16 as i16 as i64 as u64;
            let value = if source < direct {
                let record = g.u32(g.u32(slot.wrapping_add(0xC))?.wrapping_add(source << 2))?;
                if word & 0x8000_0000 != 0 {
                    g.u32(g.u32(record.wrapping_add(4))?.wrapping_add(8))? & 0xFFFF
                } else {
                    // The parameter block's word at `at` + base + delta.
                    let sum = |g: &Guest, at: u32| -> Result<u32> {
                        let own = g.u32(g.u32(record.wrapping_add(4))?.wrapping_add(at))?;
                        Ok(own.wrapping_add(g.u32(slot.wrapping_add(8))?).wrapping_add(delta as u32))
                    };
                    match mode {
                        1 => match sum(g, 0x14)? {
                            s if (s as i32) > 2400 => 2400,
                            s if (s as i32) >= -4800 => s,
                            _ => 0,
                        },
                        2 => clamp_level(g.u32(slot.wrapping_add(8))?.wrapping_add(delta as u32)),
                        0 | 4 => amplitude_of(g, clamp_level(sum(g, 0xC)?))?,
                        _ => g.u32(slot.wrapping_add(8))?,
                    }
                }
            } else {
                let sum = u64::from(g.u32(slot.wrapping_add(8))?).wrapping_add(delta);
                let low = sum as u32;
                match mode {
                    1 => match low as i32 {
                        s if s > 2400 => 2400,
                        s if s < -4800 => -4800i32 as u32,
                        _ => low,
                    },
                    2 => {
                        // `li r3, -10000` is sign-extended; a level kept as it is keeps the sum's 64 bits.
                        let cents = match low as i32 {
                            s if s < -10000 => -10000i64 as u64,
                            s if s > 0 => 0,
                            _ => sum,
                        };
                        call(cpu, g, game, CENTS_TO_RATIO, FRAME, &[cents])?;
                        fp::fctiwz_low_word(fp::mul_single(cpu.f[1], scale))
                    }
                    0 | 4 => amplitude_of(g, clamp_level(low))?,
                    _ => match low as i32 {
                        s if s < 0 => 0,
                        s if s > 25000 => 25000,
                        _ => low,
                    },
                }
            };
            put_field(g, block, (word >> 26) & 0x1F, value)?;
        }
        Ok(())
    })
}

// ---------------------------------------------------------------- the event mixes' envelopes

/// An event mix's envelope, read from its pair (`[pair]` the entry, `[pair+4]` the block) the way
/// `sub_82951440`, `sub_82951148` and `sub_82950D40` read it first. The block: `+0` the state, `+4`
/// the time (ms), `+8` the value the current span starts from, `+0xC` the time it started, `+0x10`
/// the trigger, `+0x1C` the value (Q15), `+0x20`, `+0x24`, `+0x28` and `+0x2C` the attack, decay,
/// sustain and release ends. The entry's record gives the curve kinds (bits 12..15 of `+0xC`,
/// `+0x10`, `+0x14`), the sustain value (the high half of `+0x14`) and its first word's hold (bit 8)
/// and retrigger (bit 10) flags.
struct Envelope {
    block: u32,
    frame: u32,
    attack: u32,
    decay: u32,
    release: u32,
    sustain: u32,
    on: bool,
    hold: bool,
    retrigger: bool,
    zero: f64,
    one: f64,
    short: f64,
}

impl Envelope {
    fn read(g: &Guest, pair: u32, frame: u32) -> Result<Self> {
        let block = g.u32(pair.wrapping_add(4))?;
        let record = g.u32(g.u32(pair)?)?;
        let word = |offset: u32| g.u32(record.wrapping_add(offset));
        let (first, release) = (word(0)?, word(0x14)?);
        Ok(Envelope {
            block,
            frame,
            attack: (word(0xC)? >> 12) & 0xF,
            decay: (word(0x10)? >> 12) & 0xF,
            release: (release >> 12) & 0xF,
            sustain: ((release as i32) >> 16) as u32,
            on: g.u32(g.u32(block.wrapping_add(0x10))?)? != 0,
            hold: first & 0x100 != 0,
            retrigger: first & 0x400 != 0,
            zero: fp::load_single(g, ZERO)?,
            one: fp::load_single(g, ONE)?,
            short: fp::load_single(g, SHORT_SPAN)?,
        })
    }

    fn at(&self, offset: u32) -> u32 {
        self.block.wrapping_add(offset)
    }

    fn float(&self, g: &Guest, offset: u32) -> Result<f64> {
        fp::load_single(g, self.at(offset))
    }

    /// Begin span `state` from its start: the time and its start 0.0, `+8` = `from`.
    fn begin(&self, g: &mut Guest, state: u32, from: u32) -> Result<()> {
        fp::store_single(g, self.at(4), self.zero)?;
        g.set_u32(self.block, state)?;
        fp::store_single(g, self.at(0xC), self.zero)?;
        g.set_u32(self.at(8), from)
    }

    /// Jump to span `state` (ending at `+span`) with the progress carried over: `+8` takes the value
    /// `+0x1C`, the time and its start the part (end - time) / end of the new span; with `short`, an
    /// `end` under 16.666 puts them at the new span's end.
    fn carry_over(&self, g: &mut Guest, state: u32, end: f64, span: u32, short: bool) -> Result<()> {
        g.set_u32(self.block, state)?;
        let value = g.u32(self.at(0x1C))?;
        if short && end < self.short {
            let length = g.u32(self.at(span))?;
            g.set_u32(self.at(0xC), length)?;
            g.set_u32(self.at(4), length)?;
            return g.set_u32(self.at(8), value);
        }
        let time = self.float(g, 4)?;
        let length = self.float(g, span)?;
        g.set_u32(self.at(8), value)?;
        let start = fp::mul_single(fp::div_single(fp::sub_single(end, time), end), length);
        fp::store_single(g, self.at(0xC), start)?;
        fp::store_single(g, self.at(4), start)
    }

    /// The envelope ran out: the block back to 0.
    fn reset(&self, g: &mut Guest) -> Result<()> {
        fp::store_single(g, self.at(4), self.zero)?;
        fp::store_single(g, self.at(0xC), self.zero)?;
        for offset in [8, 0, 0x1C, 0x18] {
            g.set_u32(self.at(offset), 0)?;
        }
        Ok(())
    }

    /// The progress (time - start) / (end - start) of the span from `+0xC`; the elapsed time itself
    /// for a span that is not positive.
    fn progress(&self, g: &Guest, end: f64, time: f64) -> Result<f64> {
        let start = self.float(g, 0xC)?;
        let (span, elapsed) = (fp::sub_single(end, start), fp::sub_single(time, start));
        Ok(if !(span > self.zero) { elapsed } else { fp::div_single(elapsed, span) })
    }

    /// The attack: `+0x1C` rises from `+8` toward 0x7FFF by the shaped progress.
    fn rise(&self, cpu: &mut Cpu, g: &mut Guest, game: &mut Game, end: f64, time: f64) -> Result<()> {
        let x = self.progress(g, end, time)?;
        let from = g.u32(self.at(8))?;
        let y = shape(cpu, g, game, self.frame, self.attack, x)?;
        let up = fp::fctiwz_low_word(fp::mul_single(y, fp::word_to_single(0x7FFFu32.wrapping_sub(from))));
        g.set_u32(self.at(0x1C), up.wrapping_add(from))
    }

    /// A fall over the span to `end`: the curve `kind` of the remaining progress
    /// (`sub_8294B5F8(kind, 1 - progress)`) and the value `+8` it starts from.
    fn falling(&self, cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u32, end: f64, time: f64) -> Result<(f64, u32)> {
        let x = self.progress(g, end, time)?;
        let from = g.u32(self.at(8))?;
        Ok((shape(cpu, g, game, self.frame, kind, fp::sub_single(self.one, x))?, from))
    }

    /// The release of the hold envelopes: `+0x1C` falls from `+8` by 1 less the shaped remaining
    /// progress.
    fn fall(&self, cpu: &mut Cpu, g: &mut Guest, game: &mut Game, end: f64, time: f64) -> Result<()> {
        let (y, from) = self.falling(cpu, g, game, self.release, end, time)?;
        let fallen = fp::fctiwz_low_word(fp::mul_single(fp::sub_single(self.one, y), fp::word_to_single(from)));
        g.set_u32(self.at(0x1C), from.wrapping_sub(fallen))
    }
}

/// `sub_82951440(pair)`: an attack-release [`Envelope`], stepped until it settles. State 0 starts the
/// attack (1); in the attack `+0x1C` rises ([`Envelope::rise`]; 0x7FFF at once for an attack end of
/// 0.0) until the time reaches `+0x20`, which begins the release (4) from 0x7FFF. In the release (any
/// other state) the envelope resets once the time reaches `+0x2C`, restarts the attack with the
/// progress carried over while on with the retrigger bit, and otherwise falls from `+8` by the shaped
/// remaining progress (`sub_8294B5F8(release kind, 1 - progress)` of `+8`).
pub(crate) fn step_attack_release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let env = Envelope::read(g, cpu.r[3] as u32, 0x70)?;
    loop {
        let state = g.u32(env.block)?;
        if state <= 1 {
            if state == 0 {
                g.set_u32(env.block, 1)?;
            }
            let (end, time) = (env.float(g, 0x20)?, env.float(g, 4)?);
            if time < end {
                if end == env.zero {
                    return g.set_u32(env.at(0x1C), 0x7FFF);
                }
                return env.rise(cpu, g, game, end, time);
            }
            env.begin(g, 4, 0x7FFF)?;
            continue;
        }
        let (end, time) = (env.float(g, 0x2C)?, env.float(g, 4)?);
        if !(time < end) {
            return env.reset(g);
        }
        if !env.on || !env.retrigger {
            let (y, from) = env.falling(cpu, g, game, env.release, end, time)?;
            let fallen = fp::fctiwz_low_word(fp::mul_single(y, fp::word_to_single(from)));
            return g.set_u32(env.at(0x1C), from.wrapping_sub(fallen));
        }
        env.carry_over(g, 1, end, 0x20, true)?;
    }
}

/// `sub_82951148(pair)`: an attack-hold-release [`Envelope`], stepped until it settles. State 0
/// starts the attack (1). In the attack a hold envelope that is off goes straight to the release
/// (4) with the progress carried over; otherwise `+0x1C` rises (0x7FFF at once for an attack end of
/// 0.0) until the time reaches `+0x20`, which begins the sustain (3) at 0x7FFF. The sustain keeps
/// `+0x1C` at 0x7FFF while a hold envelope is on (its time held at 0.0) or, without the hold bit,
/// until the time passes `+0x28`; then the release begins from 0x7FFF. In the release (any other
/// state) the envelope resets once the time reaches `+0x2C`, restarts the attack while on with the
/// retrigger bit, and otherwise falls ([`Envelope::fall`]).
pub(crate) fn step_attack_hold_release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let env = Envelope::read(g, cpu.r[3] as u32, 0x80)?;
    loop {
        match g.u32(env.block)? {
            state @ (0 | 1) => {
                if state == 0 {
                    g.set_u32(env.block, 1)?;
                }
                if env.hold && !env.on {
                    let end = env.float(g, 0x20)?;
                    env.carry_over(g, 4, end, 0x2C, true)?;
                    continue;
                }
                let (end, time) = (env.float(g, 0x20)?, env.float(g, 4)?);
                if time < end {
                    if end == env.zero {
                        return g.set_u32(env.at(0x1C), 0x7FFF);
                    }
                    return env.rise(cpu, g, game, end, time);
                }
                env.begin(g, 3, 0x7FFF)?;
            }
            3 => {
                let held = if env.hold { env.on } else { !(env.float(g, 4)? > env.float(g, 0x28)?) };
                if !held {
                    env.begin(g, 4, 0x7FFF)?;
                    continue;
                }
                g.set_u32(env.at(0x1C), 0x7FFF)?;
                if env.hold {
                    fp::store_single(g, env.at(4), env.zero)?;
                }
                return Ok(());
            }
            _ => {
                let (end, time) = (env.float(g, 0x2C)?, env.float(g, 4)?);
                if !(time < end) {
                    return env.reset(g);
                }
                if !env.on || !env.retrigger {
                    return env.fall(cpu, g, game, end, time);
                }
                env.carry_over(g, 1, end, 0x20, true)?;
            }
        }
    }
}

/// `sub_82950D40(pair)`: an ADSR [`Envelope`], stepped until it settles. State 0 starts the attack
/// (1). In the attack a hold envelope that is off goes straight to the release (4) with the
/// progress carried over; otherwise `+0x1C` rises (0x7FFF at once for an attack end up to 16.666)
/// until the time reaches `+0x20`, which begins the decay (2) from 0x7FFF. In the decay a hold
/// envelope that is off goes to the release with the progress carried over (no short-span case);
/// otherwise `+0x1C` falls toward the sustain value by 1 less the shaped remaining progress until the
/// time passes `+0x24`, which begins the sustain (3) at the sustain value. The sustain keeps `+0x1C`
/// at the sustain value as in [`step_attack_hold_release`], then begins the release from it. In the
/// release (above 3) the envelope resets once the time reaches `+0x2C`, restarts the attack while on
/// with the retrigger bit, and otherwise falls ([`Envelope::fall`]).
pub(crate) fn step_adsr(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let env = Envelope::read(g, cpu.r[3] as u32, 0xA0)?;
    loop {
        match g.u32(env.block)? {
            state @ (0 | 1) => {
                if state == 0 {
                    g.set_u32(env.block, 1)?;
                }
                if env.hold && !env.on {
                    let end = env.float(g, 0x20)?;
                    env.carry_over(g, 4, end, 0x2C, true)?;
                    continue;
                }
                let (end, time) = (env.float(g, 0x20)?, env.float(g, 4)?);
                if time < end {
                    if !(end > env.short) {
                        return g.set_u32(env.at(0x1C), 0x7FFF);
                    }
                    return env.rise(cpu, g, game, end, time);
                }
                env.begin(g, 2, 0x7FFF)?;
            }
            2 => {
                if env.hold && !env.on {
                    let end = env.float(g, 0x24)?;
                    env.carry_over(g, 4, end, 0x2C, false)?;
                    continue;
                }
                // The original tests a hold envelope that is off once more (0x82950ED8) before this:
                // the same registers, so never taken after the test above.
                let (end, time) = (env.float(g, 0x24)?, env.float(g, 4)?);
                if !(time > end) {
                    let (y, from) = env.falling(cpu, g, game, env.decay, end, time)?;
                    let toward = fp::word_to_single(env.sustain.wrapping_sub(from));
                    let step = fp::fctiwz_low_word(fp::mul_single(fp::sub_single(env.one, y), toward));
                    return g.set_u32(env.at(0x1C), step.wrapping_add(from));
                }
                env.begin(g, 3, env.sustain)?;
            }
            3 => {
                let held = if env.hold { env.on } else { !(env.float(g, 4)? > env.float(g, 0x28)?) };
                if !held {
                    env.begin(g, 4, env.sustain)?;
                    continue;
                }
                g.set_u32(env.at(0x1C), env.sustain)?;
                if env.hold {
                    fp::store_single(g, env.at(4), env.zero)?;
                }
                return Ok(());
            }
            _ => {
                let (end, time) = (env.float(g, 0x2C)?, env.float(g, 4)?);
                if !(time < end) {
                    return env.reset(g);
                }
                if !env.on || !env.retrigger {
                    return env.fall(cpu, g, game, end, time);
                }
                env.carry_over(g, 1, end, 0x20, true)?;
            }
        }
    }
}

// ---------------------------------------------------------------- the stream pool

/// `sub_82B47DA8(this)`: begin releasing the stream pool `[this+4]`, once (bit 2 of its byte
/// `+0x31`): each of its streams (byte `+0x30` of them, 0x20 bytes from `[pool+4]`) whose byte
/// `+0x1A` is set has its stop hook `[+0xC]` called with `[+0x10]`; the "StreamPool Release" process
/// ([`release_pool_step`]) is registered (`sub_82481BE0([pool], pool + 0x14, 0x82B476C0, pool, name,
/// 1, 1)`), the owner's count `[[pool] + 0x104]` grows and the bit is set. Returns 8.
pub(crate) fn begin_pool_release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let pool = g.u32((cpu.r[3] as u32).wrapping_add(4))?;
    let at = |offset: u32| pool.wrapping_add(offset);
    if g.u8(at(0x31))? & 4 == 0 {
        let mut k = 0u32;
        while k < u32::from(g.u8(at(0x30))?) {
            let stream = g.u32(at(4))?.wrapping_add(k << 5);
            if g.u8(stream.wrapping_add(0x1A))? != 0 {
                let hook = g.u32(stream.wrapping_add(0xC))?;
                let context = g.u32(stream.wrapping_add(0x10))?;
                call(cpu, g, game, hook, FRAME, &[u64::from(context)])?;
            }
            k += 1;
        }
        let owner = g.u32(pool)?;
        let (process, name) = (0xFFFF_FFFF_82B4_76C0, 0xFFFF_FFFF_820E_D864);
        call(cpu, g, game, 0x8248_1BE0, FRAME, &[u64::from(owner), u64::from(pool) + 0x14, process, u64::from(pool), name, 1, 1])?;
        let owner = g.u32(pool)?;
        let count = g.u32(owner.wrapping_add(0x104))?;
        g.set_u32(owner.wrapping_add(0x104), count.wrapping_add(1))?;
        let flags = g.u8(at(0x31))?;
        g.set_u8(at(0x31), flags | 4)?;
    }
    cpu.r[3] = 8;
    Ok(())
}

/// `sub_82B476C0(pool)`: the "StreamPool Release" process. Nothing while one of the pool's streams
/// (byte `+0x30` of them, 0x20 bytes from `[pool+4]`) still has a read in flight
/// (`[[[stream+0x14]+8]+0x54]`). Otherwise, with bit 1 of the byte `+0x31`: each stream's handle
/// `[+0x14]` is closed (`sub_82EC0B60`), the pool's node `+0xC` leaves the list at 0x830BDEDC, its
/// process is detached (`sub_82B489D0([pool], pool + 0x14)`), the owner's count `[[pool] + 0x104]`
/// drops and the pool is freed (virtual 0xC of `[pool+8]`, else of the owner's allocator `[[pool] +
/// 0x24]`, with the pool and 0). With bit 0 instead: each stream's file `[[+0x14]+8]` with a pending
/// read `+0x190` (bit 0 of `+4` clear) has its cancel request at `+0x1A0` filled in and issued
/// (`sub_82A89620`, then `sub_82A87E78(request, 0x8224C708)`), and `+0x190` and the byte `+0x90`
/// cleared; then the byte `+0x31` clears, the count drops and the process is detached.
pub(crate) fn release_pool_step(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let pool_raw = cpu.r[3];
    let pool = pool_raw as u32;
    let at = |offset: u32| pool.wrapping_add(offset);
    let handle = |g: &Guest, k: u32| -> Result<u32> { g.u32(g.u32(at(4))?.wrapping_add(k << 5).wrapping_add(0x14)) };
    let mut k = 0u32;
    while k < u32::from(g.u8(at(0x30))?) {
        let file = g.u32(handle(g, k)?.wrapping_add(8))?;
        if g.u32(file.wrapping_add(0x54))? != 0 {
            return Ok(());
        }
        k += 1;
    }
    let flags = g.u8(at(0x31))?;
    if flags & 2 != 0 {
        let mut k = 0u32;
        while k < u32::from(g.u8(at(0x30))?) {
            let stream = handle(g, k)?;
            call(cpu, g, game, 0x82EC_0B60, FRAME, &[u64::from(stream)])?;
            k += 1;
        }
        unlink(g, 0x830B_DEDC, at(0xC))?;
        let owner = g.u32(pool)?;
        call(cpu, g, game, 0x82B4_89D0, FRAME, &[u64::from(owner), pool_raw.wrapping_add(0x14)])?;
        let owner = g.u32(pool)?;
        let count = g.u32(owner.wrapping_add(0x104))?;
        g.set_u32(owner.wrapping_add(0x104), count.wrapping_sub(1))?;
        let allocator = match g.u32(at(8))? {
            0 => g.u32(g.u32(pool)?.wrapping_add(0x24))?,
            own => own,
        };
        let free = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
        return call(cpu, g, game, free, FRAME, &[u64::from(allocator), pool_raw, 0]).map(drop);
    }
    if flags & 1 == 0 {
        return Ok(());
    }
    let mut k = 0u32;
    while k < u32::from(g.u8(at(0x30))?) {
        let file = g.u32(handle(g, k)?.wrapping_add(8))?;
        let pending = g.u32(file.wrapping_add(0x190))?;
        if pending != 0 && g.u32(file.wrapping_add(4))? & 1 == 0 {
            cancel_read(cpu, g, game, FRAME, file, pending)?;
        }
        k += 1;
    }
    let owner = g.u32(pool)?;
    g.set_u8(at(0x31), 0)?;
    let count = g.u32(owner.wrapping_add(0x104))?;
    g.set_u32(owner.wrapping_add(0x104), count.wrapping_sub(1))?;
    let owner = g.u32(pool)?;
    call(cpu, g, game, 0x82B4_89D0, FRAME, &[u64::from(owner), pool_raw.wrapping_add(0x14)]).map(drop)
}

/// [`release_pool_step`]'s cancel of the read `pending` of `file`: the request at `+0x1A0` gets
/// `+0x1B4` the read, the completion 0x82B61BB8 at `+0x1BC`, the read's target `[pending+8]` at
/// `+0x1E0` and 0x82A877B0 at `+0x1E4`, the rest 0; it is issued (`sub_82A89620(target, request, 0)`,
/// r6..r11 as the original leaves them) and waited on (`sub_82A87E78(request, 0x8224C708)`).
fn cancel_read(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, file: u32, pending: u32) -> Result<()> {
    let at = |offset: u32| file.wrapping_add(offset);
    g.set_u32(at(0x1A8), 0)?;
    g.set_u32(at(0x1B4), pending)?;
    g.set_u8(at(0x1AC), 0)?;
    g.set_u8(at(0x1AD), 0)?;
    g.set_u32(at(0x1B0), 0)?;
    g.set_u32(at(0x1B8), 0)?;
    g.set_u32(at(0x1BC), 0x82B6_1BB8)?;
    g.set_u64(at(0x1C0), 0)?;
    g.set_u64(at(0x1C8), 0)?;
    g.set_u32(at(0x1D0), 0)?;
    g.set_u64(at(0x1D8), 0)?;
    let target = u64::from(g.u32(pending.wrapping_add(8))?);
    g.set_u32(at(0x1E0), target as u32)?;
    g.set_u32(at(0x1E4), 0x82A8_77B0)?;
    g.set_u32(at(0x1E8), 0)?;
    g.set_u32(at(0x1EC), 0)?;
    let request = u64::from(file) + 0x1A0;
    // r6..r11 hold what the stores above used: the target, the two handlers, their `lis` halves, the read.
    let (r7, r8, r9, r10) = (0xFFFF_FFFF_82A8_77B0, 0xFFFF_FFFF_82B6_1BB8, 0xFFFF_FFFF_82A8_0000, 0xFFFF_FFFF_82B6_0000);
    call(cpu, g, game, 0x82A8_9620, frame, &[target, request, 0, target, r7, r8, r9, r10, u64::from(pending)])?;
    call(cpu, g, game, 0x82A8_7E78, frame, &[request, 0xFFFF_FFFF_8224_C708])?;
    g.set_u32(at(0x190), 0)?;
    g.set_u8(at(0x90), 0)
}

/// `sub_82B49238(this)`: release the stream `[this+4]` (`sub_82B48F28(stream, 0)`). Returns 8.
pub(crate) fn release_held_stream(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let stream = g.u32((cpu.r[3] as u32).wrapping_add(4))?;
    call(cpu, g, game, 0x82B4_8F28, 0x60, &[u64::from(stream), 0])?;
    cpu.r[3] = 8;
    Ok(())
}

/// `sub_82B48F28(this, keep_linked)`: release a stream. Each of its sounds (byte `+0x44` of them at
/// `+0x50`) is stopped (virtual 0, then virtual 0xC with 0). Unless `keep_linked` (low byte), its node
/// `+0x1C` leaves the owner's (`[+0x10]`) list for its kind (byte `+0x47`): 1 the one at `+0x14`, 3 at
/// `+0x1C`; and when it was not among the owner's active streams (`sub_82B49438`), 2 the one at
/// `+0x10`, 4 at `+0x18`, 5 at `+0x20`. Then the stream goes back to the owner's allocator `[+0x24]`
/// (its virtual 0xC with the stream and 0).
pub(crate) fn release_stream(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let keep_linked = cpu.r[4] as u8 != 0;
    let mut k = 0u32;
    while k < u32::from(g.u8(at(0x44))?) {
        let sound = g.u32(at(0x50 + (k << 2)))?;
        if sound != 0 {
            let stop = g.u32(g.u32(sound)?)?;
            call(cpu, g, game, stop, FRAME, &[u64::from(sound)])?;
            let sound = g.u32(at(0x50 + (k << 2)))?;
            let release = g.u32(g.u32(sound)?.wrapping_add(0xC))?;
            call(cpu, g, game, release, FRAME, &[u64::from(sound), 0])?;
        }
        k += 1;
    }
    if !keep_linked {
        let head = match g.u8(at(0x47))? {
            1 => Some(0x14),
            3 => Some(0x1C),
            _ => None,
        };
        if let Some(head) = head {
            unlink(g, g.u32(at(0x10))?.wrapping_add(head), at(0x1C))?;
        }
        if call(cpu, g, game, 0x82B4_9438, FRAME, &[this_raw])? as u8 == 0 {
            let head = match g.u8(at(0x47))? {
                2 => Some(0x10),
                4 => Some(0x18),
                5 => Some(0x20),
                _ => None,
            };
            if let Some(head) = head {
                unlink(g, g.u32(at(0x10))?.wrapping_add(head), at(0x1C))?;
            }
        }
    }
    let allocator = g.u32(g.u32(at(0x10))?.wrapping_add(0x24))?;
    let free = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
    call(cpu, g, game, free, FRAME, &[u64::from(allocator), this_raw, 0]).map(drop)
}

/// `sub_82B49438(this)`: take the stream out of its owner's active list (`[[+0x10] + 0x6C]`, 8 bytes
/// an entry, the half `+0x118` counting them): the count drops and the entries after it move down
/// (`sub_82F4DC60`). 1 when it was there, else 0.
pub(crate) fn drop_active_stream(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3] as u32;
    let owner = g.u32(this.wrapping_add(0x10))?;
    let count = u32::from(g.u16(owner.wrapping_add(0x118))?);
    let mut found = None;
    if count != 0 {
        let list = g.u32(owner.wrapping_add(0x6C))?;
        for k in 0..count {
            if g.u32(list.wrapping_add(k << 3))? == this {
                found = Some(k);
                break;
            }
        }
    }
    let Some(index) = found else {
        cpu.r[3] = 0;
        return Ok(());
    };
    let owner = g.u32(this.wrapping_add(0x10))?;
    let count = g.u16(owner.wrapping_add(0x118))?;
    g.set_u16(owner.wrapping_add(0x118), count.wrapping_sub(1))?;
    let owner = g.u32(this.wrapping_add(0x10))?;
    let list = g.u32(owner.wrapping_add(0x6C))?;
    let left = u32::from(g.u16(owner.wrapping_add(0x118))?);
    let entry = u64::from(list) + u64::from(index << 3);
    call(cpu, g, game, 0x82F4_DC60, FRAME, &[entry, entry + 8, u64::from(left.wrapping_sub(index) << 3)])?;
    cpu.r[3] = 1;
    Ok(())
}
