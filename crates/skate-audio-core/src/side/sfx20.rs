//! File 20: the library leaves under the timed-event callbacks — the bounded formatter
//! (`sub_82AEABB0`/`sub_82AEB3B0`) with its digit writers, the heap registry and allocator setup, the
//! EASTL sort of 12-byte records, and the smaller leaves around them.

use super::call;
use crate::fp::{fctidz, load_double};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

// ------------------------------------------------------------------ digit writers

/// `sub_82AE8CB8(out, value)`: the decimal digits of a positive `value` (its low word) at `out`, the
/// higher ones first (recursing on `value / 10`); nothing for 0 or less. Returns the end.
pub(crate) fn decimal_digits(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value_raw: u64) -> Result<u64> {
    let value = value_raw as u32 as i32;
    if value <= 0 {
        return Ok(out);
    }
    let end = call(cpu, g, game, 0x82AE_8CB8, 0x60, &[out, u64::from((value / 10) as u32)])?;
    g.set_u8(end as u32, (value % 10) as u8 + b'0')?;
    Ok(end.wrapping_add(1))
}

/// `sub_82AE8D28(out, value)`: [`decimal_digits`] for a signed 64-bit `value`.
pub(crate) fn decimal_digits_i64(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value_raw: u64) -> Result<u64> {
    let value = value_raw as i64;
    if value <= 0 {
        return Ok(out);
    }
    let end = call(cpu, g, game, 0x82AE_8D28, 0x60, &[out, (value / 10) as u64])?;
    g.set_u8(end as u32, (value % 10) as u8 + b'0')?;
    Ok(end.wrapping_add(1))
}

/// `sub_82AEA9D0(out, value)`: [`decimal_digits`] for an unsigned 64-bit `value`.
pub(crate) fn decimal_digits_u64(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value: u64) -> Result<u64> {
    if value == 0 {
        return Ok(out);
    }
    let end = call(cpu, g, game, 0x82AE_A9D0, 0x60, &[out, value / 10])?;
    g.set_u8(end as u32, (value % 10) as u8 + b'0')?;
    Ok(end.wrapping_add(1))
}

/// `sub_82AE8DA8(out, value, base)`: the digits of the unsigned low word of `value` in `base` ('0' +
/// digit, recursing on `value / base`; a zero base divides to 0). Returns the end.
pub(crate) fn digits_in_base(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value_raw: u64, base_raw: u64) -> Result<u64> {
    let (value, base) = (value_raw as u32, base_raw as u32);
    if value == 0 {
        return Ok(out);
    }
    let quotient = value.checked_div(base).unwrap_or(0);
    let end = call(cpu, g, game, 0x82AE_8DA8, 0x70, &[out, u64::from(quotient), base_raw])?;
    let digit = value.wrapping_sub(quotient.wrapping_mul(base));
    g.set_u8(end as u32, (digit as u8).wrapping_add(b'0'))?;
    Ok(end.wrapping_add(1))
}

/// The hex digits of `value` at `out`, recursing (`own`) on `value >> 4` first; ten and up from
/// `letters + 10` ('A' for 0x37, 'a' for 0x57). Returns the end.
fn hex_digits(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, own: u32, out: u64, value: u64, letters: u8) -> Result<u64> {
    if value == 0 {
        return Ok(out);
    }
    let end = call(cpu, g, game, own, 0x60, &[out, value >> 4])?;
    let nibble = (value & 0xF) as u8;
    g.set_u8(end as u32, nibble + if nibble < 10 { b'0' } else { letters })?;
    Ok(end.wrapping_add(1))
}

/// `sub_82AE8E10(out, value)`: the upper-case hex digits of the low word of `value`; returns the end.
pub(crate) fn hex_digits_upper(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value: u64) -> Result<u64> {
    hex_digits(cpu, g, game, 0x82AE_8E10, out, u64::from(value as u32), 0x37)
}

/// `sub_82AE8E68(out, value)`: the lower-case hex digits of the low word of `value`; returns the end.
pub(crate) fn hex_digits_lower(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value: u64) -> Result<u64> {
    hex_digits(cpu, g, game, 0x82AE_8E68, out, u64::from(value as u32), 0x57)
}

/// `sub_82AEAAA8(out, value)`: the upper-case hex digits of all 64 bits of `value`; returns the end.
pub(crate) fn hex_digits_upper_u64(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value: u64) -> Result<u64> {
    hex_digits(cpu, g, game, 0x82AE_AAA8, out, value, 0x37)
}

/// `sub_82AEAB08(out, value)`: the lower-case hex digits of all 64 bits of `value`; returns the end.
pub(crate) fn hex_digits_lower_u64(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, value: u64) -> Result<u64> {
    hex_digits(cpu, g, game, 0x82AE_AB08, out, value, 0x57)
}

/// The most negative number's text: '-' and the image string at `text` after its first byte, to
/// its NUL, then a NUL.
fn most_negative(g: &mut Guest, out: u32, text: u32) -> Result<()> {
    g.set_u8(out, b'-')?;
    let mut k = 1u32;
    loop {
        let byte = g.u8(text.wrapping_add(k))?;
        if byte == 0 {
            return g.set_u8(out.wrapping_add(k), 0);
        }
        g.set_u8(out.wrapping_add(k), byte)?;
        k = k.wrapping_add(1);
    }
}

/// "0" and its NUL at `out`.
fn zero_text(g: &mut Guest, out: u32) -> Result<()> {
    g.set_u8(out, b'0')?;
    g.set_u8(out.wrapping_add(1), 0)
}

/// `sub_82AE9408(value, out, base)`: the low word of `value` as text at `out`: in base 10 signed
/// (-2147483648 copied from 0x8212B960, others '-' and [`decimal_digits`] of the negation), in any
/// other base unsigned ([`digits_in_base`]); "0" for 0. Returns `out`.
pub(crate) fn int_to_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, value_raw: u64, out_raw: u64, base_raw: u64) -> Result<u64> {
    let (mut value, mut cursor) = (value_raw, out_raw);
    let decimal = base_raw as u32 == 10;
    if (value as u32 as i32) < 0 && decimal {
        if value as u32 == 0x8000_0000 {
            most_negative(g, out_raw as u32, 0x8212_B960)?;
            return Ok(out_raw);
        }
        g.set_u8(cursor as u32, b'-')?;
        cursor = cursor.wrapping_add(1);
        value = value.wrapping_neg();
    }
    if value as u32 == 0 {
        zero_text(g, cursor as u32)?;
        return Ok(out_raw);
    }
    let digits = if decimal { 0x82AE_8CB8 } else { 0x82AE_8DA8 };
    let end = call(cpu, g, game, digits, 0x60, &[cursor, value, base_raw])?;
    g.set_u8(end as u32, 0)?;
    Ok(out_raw)
}

/// `sub_82AE94F0(value, out)`: the signed 64-bit `value` as decimal text at `out`
/// (-9223372036854775808 copied from 0x8212B96C, others '-' and [`decimal_digits_i64`]); returns `out`.
pub(crate) fn i64_to_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, value_raw: u64, out_raw: u64) -> Result<u64> {
    let (mut value, mut cursor) = (value_raw, out_raw);
    if (value as i64) < 0 {
        if value == 1 << 63 {
            most_negative(g, out_raw as u32, 0x8212_B96C)?;
            return Ok(out_raw);
        }
        g.set_u8(cursor as u32, b'-')?;
        cursor = cursor.wrapping_add(1);
        value = value.wrapping_neg();
    }
    if value == 0 {
        zero_text(g, cursor as u32)?;
        return Ok(out_raw);
    }
    let end = call(cpu, g, game, 0x82AE_8D28, 0x60, &[cursor, value])?;
    g.set_u8(end as u32, 0)?;
    Ok(out_raw)
}

/// `sub_82AEAA48(value, out)`: the unsigned 64-bit `value` as decimal text at `out`
/// ([`decimal_digits_u64`]); returns `out`.
pub(crate) fn u64_to_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, value: u64, out_raw: u64) -> Result<u64> {
    if value == 0 {
        zero_text(g, out_raw as u32)?;
        return Ok(out_raw);
    }
    let end = call(cpu, g, game, 0x82AE_A9D0, 0x60, &[out_raw, value])?;
    g.set_u8(end as u32, 0)?;
    Ok(out_raw)
}

// ------------------------------------------------------------------ floating point

/// The scale table at 0x822F8600: 0.1 (`+0x70`), 0.0 (`+0x100`), 1.0 (`+0x108`), ±2^63 (`+0x228`,
/// `+0x230`) and 10.0 (`+0x238`), read as the original's `lfd`s do.
const SCALES: u32 = 0x822F_8600;

/// `sub_82AE9A88(cursor_at, value, carry, place, depth_at)` (`value` in f1): writes the decimal digit
/// of `value` (its integer part modulo 10 when inside ±2^63, else 0; plus `carry` when set, which a
/// 10 keeps and anything else spends) through the cursor at `cursor_at`, after the digits of
/// `value / 10` (recursing while `value` is not below 10 or `place` - 1 >= 0, with 0.1 times `value`; a spent
/// carry of 1 on a 0 digit writes a leading '1' instead), with a '.' before it when `place` - 1 is 0.
/// `[depth_at]` counts the levels; past 45 it stops and returns the cursor. Returns the cursor after.
pub(crate) fn fraction_digits(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, cursor_at_raw: u64, carry_raw: u64, place_raw: u64, depth_at_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let value = cpu.f[1];
    let (cursor_at, depth_at) = (cursor_at_raw as u32, depth_at_raw as u32);
    let depth = g.u32(depth_at)?.wrapping_add(1);
    let place = place_raw.wrapping_sub(1);
    g.set_u32(depth_at, depth)?;
    if depth as i32 > 0x2D {
        return Ok(u64::from(g.u32(cursor_at)?));
    }
    let mut digit = if value > load_double(g, SCALES + 0x228)? || value < load_double(g, SCALES + 0x230)? {
        0
    } else {
        fctidz(value).max(0) as u64 % 10
    };
    let mut carry = carry_raw;
    if carry as u32 != 0 {
        digit = (carry as u32 as i32 as u64).wrapping_add(digit);
        if digit == 10 {
            digit = 0;
        } else {
            carry = 0;
        }
    }
    // fcmpu/bge: not below 10.0, which a NaN is not either.
    if !(value < load_double(g, SCALES + 0x238)?) || place as u32 as i32 >= 0 {
        cpu.f[1] = value * load_double(g, SCALES + 0x70)?;
        let unread = cpu.r[4]; // r4 is not an argument; the callee never reads it
        call(cpu, g, game, 0x82AE_9A88, FRAME, &[cursor_at_raw, unread, carry, place, depth_at_raw])?;
    } else if digit == 0 && carry as u32 == 1 {
        put_char(g, cursor_at, b'1')?;
    }
    if place as u32 == 0 {
        put_char(g, cursor_at, b'.')?;
    }
    let cursor = g.u32(cursor_at)?;
    g.set_u8(cursor, (digit as u8).wrapping_add(b'0'))?;
    let next = u64::from(g.u32(cursor_at)?) + 1;
    g.set_u32(cursor_at, next as u32)?;
    Ok(next)
}

/// `[[cursor_at]]` = `byte`, then the cursor steps on.
fn put_char(g: &mut Guest, cursor_at: u32, byte: u8) -> Result<()> {
    g.set_u8(g.u32(cursor_at)?, byte)?;
    let cursor = g.u32(cursor_at)?;
    g.set_u32(cursor_at, cursor.wrapping_add(1))
}

/// `sub_82AE9BF0(out, value, precision)` (`value` in f1): `value` in fixed point with `precision`
/// decimals at `out`. An exponent field of 0x7FE and up that is not an infinity gives "#NAN"; a
/// value below 0 gets '-' and is negated. The value is scaled by 10^precision and its
/// digits written by [`fraction_digits`] (rounding up when the next digit is 5 or more) through a
/// cursor kept in the caller's home for r3 (`sp + 0x14` on entry); more than 45 levels give '?',
/// '.' and `precision` '?'s instead. Returns the cursor (at the NUL).
pub(crate) fn fixed_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, precision_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let value = cpu.f[1];
    let home = (cpu.r[1] as u32).wrapping_add(0x14);
    g.set_u32(home, out_raw as u32)?;
    let bits = value.to_bits();
    let mut start = out_raw as u32;
    if bits & 0x7FE0_0000_0000_0000 == 0x7FE0_0000_0000_0000 && bits != 0xFFF0_0000_0000_0000 && bits != 0x7FF0_0000_0000_0000 {
        g.set_u8(start, b'#')?;
        let at = g.u32(home)?;
        for (k, byte) in b"NAN\0".iter().enumerate() {
            g.set_u8(at.wrapping_add(1 + k as u32), *byte)?;
        }
        return Ok(u64::from(at) + 4);
    }
    let mut value = value;
    if value < load_double(g, SCALES + 0x100)? {
        value = -value;
        g.set_u8(start, b'-')?;
        start = g.u32(home)?.wrapping_add(1);
        g.set_u32(home, start)?;
    }
    let ten = load_double(g, SCALES + 0x238)?;
    let mut scale = load_double(g, SCALES + 0x108)?;
    if precision_raw as u32 != 0 {
        for _ in 0..precision_raw as u32 {
            scale *= ten;
        }
    }
    let value = scale * value;
    let next = fctidz(value * ten) as u64;
    let carry = u64::from(next % 10 >= 5);
    let depth_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(depth_at, 0)?;
    cpu.f[1] = value;
    let unread = cpu.r[4]; // r4 is not an argument; the callee never reads it
    let end = call(cpu, g, game, 0x82AE_9A88, FRAME, &[u64::from(home), unread, carry, precision_raw, u64::from(depth_at)])?;
    let depth = g.u32(depth_at)?;
    g.set_u32(home, end as u32)?;
    if depth as i32 > 0x2D {
        g.set_u8(start, b'?')?;
        if precision_raw as u32 as i32 > 0 {
            g.set_u8(start.wrapping_add(1), b'.')?;
            for k in 0..precision_raw as u32 {
                g.set_u8(start.wrapping_add(2 + k), b'?')?;
            }
            g.set_u8(start.wrapping_add(precision_raw as u32).wrapping_add(2), 0)?;
        } else {
            g.set_u8(start.wrapping_add(1), 0)?;
        }
    }
    let at = g.u32(home)?;
    g.set_u8(at, 0)?;
    Ok(u64::from(g.u32(home)?))
}

/// `sub_82AE9DC8`/`sub_82AE9E58`: [`fixed_text`] of the decimal mantissa (`sub_82AE9930`, into the
/// frame at `+0x58`/`+0x50`; it leaves r3 = `out`), `letter` and the exponent ([`int_to_text`],
/// base 10), or "??" for the exponent 999 (then the answer is 999).
fn exponent_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, precision_raw: u64, letter: u8) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (exponent_at, mantissa_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x58));
    let out = call(cpu, g, game, 0x82AE_9930, FRAME, &[out_raw, u64::from(mantissa_at), u64::from(exponent_at)])?;
    cpu.f[1] = load_double(g, mantissa_at)?;
    let end = call(cpu, g, game, 0x82AE_9BF0, FRAME, &[out, u64::from(mantissa_at), precision_raw])?;
    let exponent = g.u32(exponent_at)?;
    g.set_u8(end as u32, letter)?;
    let after = end.wrapping_add(1);
    if exponent == 0x3E7 {
        for (k, byte) in b"??\0".iter().enumerate() {
            g.set_u8((after as u32).wrapping_add(k as u32), *byte)?;
        }
        return Ok(u64::from(exponent));
    }
    call(cpu, g, game, 0x82AE_9408, FRAME, &[u64::from(exponent), after, 10])
}

/// `sub_82AE9DC8(out, value, precision)` (`value` in f1): `value` as `d.ddde<exponent>`.
pub(crate) fn exponent_text_lower(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, precision: u64) -> Result<u64> {
    exponent_text(cpu, g, game, out, precision, b'e')
}

/// `sub_82AE9E58(out, value, precision)` (`value` in f1): `value` as `d.dddE<exponent>`.
pub(crate) fn exponent_text_upper(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, precision: u64) -> Result<u64> {
    exponent_text(cpu, g, game, out, precision, b'E')
}

/// Clears trailing '0's back from `end - 1`, then a '.' left bare; the first cleared byte.
fn trim_zeros(g: &mut Guest, end: u64) -> Result<u64> {
    let mut at = end.wrapping_sub(1);
    let mut last = end;
    let mut byte = g.u8(at as u32)?;
    while byte == b'0' {
        last = at;
        g.set_u8(at as u32, 0)?;
        at = at.wrapping_sub(1);
        byte = g.u8(at as u32)?;
    }
    if byte == b'.' {
        last = at;
        g.set_u8(at as u32, 0)?;
    }
    Ok(last)
}

/// `sub_82AE9EE8(out, value, precision, upper)` (`value` in f1): `%g`: the decimal exponent
/// (`sub_82AE9930`) decides. From -4 to below `precision` the fixed text of `value` ([`fixed_text`])
/// with its trailing zeros (and a bare '.') cleared, answering the untrimmed end; otherwise the
/// mantissa's fixed text, trimmed the same way, then 'e' ('E' when the low byte of `upper` is set)
/// and the exponent ([`int_to_text`]) or "??" for 999 (answering where the letter went).
pub(crate) fn general_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, precision_raw: u64, upper_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let value = cpu.f[1];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (exponent_at, mantissa_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x58));
    let out = call(cpu, g, game, 0x82AE_9930, FRAME, &[out_raw, u64::from(mantissa_at), u64::from(exponent_at)])?;
    let exponent = g.u32(exponent_at)? as i32;
    if exponent >= -4 && exponent < precision_raw as u32 as i32 {
        cpu.f[1] = value;
        let end = call(cpu, g, game, 0x82AE_9BF0, FRAME, &[out, u64::from(mantissa_at), precision_raw])?;
        trim_zeros(g, end)?;
        return Ok(end);
    }
    cpu.f[1] = load_double(g, mantissa_at)?;
    let end = call(cpu, g, game, 0x82AE_9BF0, FRAME, &[out, u64::from(mantissa_at), precision_raw])?;
    let at = trim_zeros(g, end)?;
    g.set_u8(at as u32, if upper_raw as u8 != 0 { b'E' } else { b'e' })?;
    let after = at.wrapping_add(1);
    if exponent == 0x3E7 {
        for (k, byte) in b"??\0".iter().enumerate() {
            g.set_u8((after as u32).wrapping_add(k as u32), *byte)?;
        }
        return Ok(at);
    }
    call(cpu, g, game, 0x82AE_9408, FRAME, &[exponent as u32 as u64, after, 10])
}

// ------------------------------------------------------------------ the bounded formatter

/// `sub_82AEABB0(out, size, format, ...)`: bounded `snprintf`: r6..r10 go to their homes in the
/// caller's frame (`sp + 0x28`..`+0x48`), where the variadic list starts; a zero `size` answers -1,
/// otherwise [`bounded_format`]`(out, size, format, list, size)`.
pub(crate) fn bounded_printf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let home = cpu.r[1] as u32;
    for (k, reg) in (6..=10).enumerate() {
        g.set_u64(home.wrapping_add(0x28 + 8 * k as u32), cpu.r[reg])?;
    }
    let list = home.wrapping_add(0x28);
    g.set_u32(home.wrapping_sub(FRAME).wrapping_add(0x50), list)?;
    let (out, size, format) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    if size as u32 == 0 {
        return Ok(u64::MAX);
    }
    call(cpu, g, game, 0x82AE_B3B0, FRAME, &[out, size, format, u64::from(list), size])
}

/// Fills `buffer` with the hex digits of `value` (`own` for all but the last, then that one from
/// `letters + 10`) and a NUL, or with "0" when it is 0.
#[allow(clippy::too_many_arguments)]
fn hex_text(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, buffer: u32, own: u32, value: u64, letters: u8) -> Result<()> {
    if value == 0 {
        return zero_text(g, buffer);
    }
    let end = call(cpu, g, game, own, frame, &[u64::from(buffer), value >> 4])?;
    let nibble = (value & 0xF) as u8;
    g.set_u8(end as u32, nibble + if nibble < 10 { b'0' } else { letters })?;
    g.set_u8((end as u32).wrapping_add(1), 0)
}

/// `sub_82AEB3B0(out, size, format, list, limit)`: the bounded formatter behind [`bounded_printf`].
/// Up to `size` - 1 bytes go to `out` (the count left is kept in the caller's home for r4,
/// `sp + 0x1C` on entry; the count written in the frame at `+0x54`), then a NUL. A conversion reads
/// its flags, width and precision (`sub_82AEA008`, `sub_82AEA0A0`, `sub_82AEA108` into the frame at
/// `+0x58` right-align, `+0x50` zero-pad, `+0x60`, `+0x5C`), an optional "I64", and its letter:
/// `d`/`i`, `u`, `o`, `x`/`X`, `p` (eight upper-case digits), `c`, `s`/`S` (wide), `e`/`E`, `f`, `g`/`G`
/// (the digit writers above, into the frame at `+0x70`), `%`, `n` (stores the count), any other
/// letter only consuming its 8-byte slot. Text goes out through `sub_82AEA180` (no width),
/// `sub_82AEA438` (right-aligned) or `sub_82AEA2A0`; a negative `d` with zero-padding and a width
/// gets its '-' first. Answers the count, or -1 when it passed `limit`, the format was cut short or
/// the space ran out.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bounded_format(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, size_raw: u64, format_raw: u64, list_raw: u64, limit_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x170;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    let (remaining_at, count_at, buffer) = (at(0x18C), at(0x54), at(0x70));
    let (mut out, mut remaining, mut format, mut list) = (out_raw, size_raw, format_raw, list_raw);
    let mut count = 0u64;
    g.set_u32(count_at, 0)?;
    if format as u32 != 0 {
        if g.u8(format as u32)? == 0 {
            g.set_u8(out as u32, 0)?;
            return Ok(0);
        }
        remaining = remaining.wrapping_sub(1);
        let mut ch = g.u8(format as u32)?;
        g.set_u32(remaining_at, remaining as u32)?;
        while remaining as u32 != 0 {
            if ch != b'%' {
                count = count.wrapping_add(1);
                g.set_u8(out as u32, ch)?;
                remaining = remaining.wrapping_sub(1);
                g.set_u32(count_at, count as u32)?;
                out = out.wrapping_add(1);
                g.set_u32(remaining_at, remaining as u32)?;
                format = format.wrapping_add(1);
            } else {
                let p = call(cpu, g, game, 0x82AE_A008, FRAME, &[format.wrapping_add(1), u64::from(at(0x58)), u64::from(at(0x50))])?;
                let p = call(cpu, g, game, 0x82AE_A0A0, FRAME, &[p, u64::from(at(0x60))])?;
                format = call(cpu, g, game, 0x82AE_A108, FRAME, &[p, u64::from(at(0x5C))])?;
                let mut wide64 = false;
                if g.u8(format as u32)? == b'I' {
                    format = format.wrapping_add(1);
                    if g.u8(format as u32)? == b'6' {
                        format = format.wrapping_add(1);
                        if g.u8(format as u32)? == b'4' {
                            format = format.wrapping_add(1);
                            wide64 = true;
                        }
                    }
                }
                let letter = g.u8(format as u32)?;
                let right = g.u8(at(0x58))?;
                let (mut emit, mut wide, mut zero, mut text) = (true, 0u64, 0u64, u64::from(buffer));
                let slot = (list as u32).wrapping_add(7) & !7;
                let next = u64::from(slot) + 8;
                let word = |g: &Guest| -> Result<u64> { Ok(u64::from(g.u32(slot.wrapping_add(4))?)) };
                match letter {
                    b'%' => {
                        count = count.wrapping_add(1);
                        g.set_u8(out as u32, b'%')?;
                        remaining = remaining.wrapping_sub(1);
                        g.set_u32(count_at, count as u32)?;
                        out = out.wrapping_add(1);
                        g.set_u32(remaining_at, remaining as u32)?;
                        emit = false;
                    }
                    b'e' | b'E' | b'f' | b'g' | b'G' => {
                        let precision = u64::from(g.u32(at(0x5C))?);
                        list = next;
                        cpu.f[1] = load_double(g, slot)?;
                        let (target, upper) = match letter {
                            b'e' => (0x82AE_9DC8, None),
                            b'E' => (0x82AE_9E58, None),
                            b'f' => (0x82AE_9BF0, None),
                            b'g' => (0x82AE_9EE8, Some(0)),
                            _ => (0x82AE_9EE8, Some(1)),
                        };
                        // r4 is 0 here and none of the four reads it.
                        match upper {
                            Some(upper) => call(cpu, g, game, target, FRAME, &[u64::from(buffer), 0, precision, upper])?,
                            None => call(cpu, g, game, target, FRAME, &[u64::from(buffer), 0, precision])?,
                        };
                    }
                    b's' | b'S' => {
                        zero = u64::from(g.u8(at(0x50))?);
                        wide = u64::from(letter == b'S');
                        list = next;
                        text = word(g)?;
                    }
                    b'X' | b'x' => {
                        list = next;
                        let (own32, own64, letters) = if letter == b'X' { (0x82AE_8E10, 0x82AE_AAA8, 0x37) } else { (0x82AE_8E68, 0x82AE_AB08, 0x57) };
                        if wide64 {
                            hex_text(cpu, g, game, FRAME, buffer, own64, g.u64(slot)?, letters)?;
                        } else {
                            hex_text(cpu, g, game, FRAME, buffer, own32, word(g)?, letters)?;
                        }
                        zero = u64::from(g.u8(at(0x50))?);
                    }
                    b'c' => {
                        g.set_u8(buffer.wrapping_add(1), 0)?;
                        list = next;
                        g.set_u8(buffer, word(g)? as u8)?;
                    }
                    b'd' | b'i' => {
                        zero = u64::from(g.u8(at(0x50))?);
                        list = next;
                        let mut value = if wide64 { g.u64(slot)? } else { word(g)? };
                        let negative = if wide64 { (value as i64) < 0 } else { (value as u32 as i32) < 0 };
                        let width = g.u32(at(0x60))?;
                        if zero != 0 && right != 0 && width as i32 > 0 && negative && remaining as u32 != 0 {
                            count = count.wrapping_add(1);
                            g.set_u8(out as u32, b'-')?;
                            remaining = remaining.wrapping_sub(1);
                            g.set_u32(count_at, count as u32)?;
                            g.set_u32(at(0x60), width.wrapping_sub(1))?;
                            value = value.wrapping_neg();
                            g.set_u32(remaining_at, remaining as u32)?;
                            out = out.wrapping_add(1);
                        }
                        if wide64 {
                            call(cpu, g, game, 0x82AE_94F0, FRAME, &[value, u64::from(buffer)])?;
                        } else {
                            call(cpu, g, game, 0x82AE_9408, FRAME, &[value, u64::from(buffer), 10])?;
                        }
                    }
                    b'u' => {
                        list = next;
                        if wide64 {
                            call(cpu, g, game, 0x82AE_AA48, FRAME, &[g.u64(slot)?, u64::from(buffer)])?;
                        } else {
                            call(cpu, g, game, 0x82AE_94F0, FRAME, &[word(g)?, u64::from(buffer)])?;
                        }
                        zero = u64::from(g.u8(at(0x50))?);
                    }
                    b'o' => {
                        list = next;
                        let value = word(g)?;
                        if value as u32 == 0 {
                            zero = u64::from(g.u8(at(0x50))?);
                            zero_text(g, buffer)?;
                        } else {
                            let end = call(cpu, g, game, 0x82AE_8DA8, FRAME, &[u64::from(buffer), value, 8])?;
                            zero = u64::from(g.u8(at(0x50))?);
                            g.set_u8(end as u32, 0)?;
                        }
                    }
                    b'p' => {
                        list = next;
                        hex_text(cpu, g, game, FRAME, buffer, 0x82AE_8E10, word(g)?, 0x37)?;
                        pad_eight(g, buffer)?;
                    }
                    b'n' => {
                        g.set_u32(word(g)? as u32, count as u32)?;
                        list = next;
                        emit = false;
                    }
                    _ => {
                        text = word(g)?;
                        list = next;
                        emit = false;
                    }
                }
                if g.u8(format as u32)? != 0 {
                    format = format.wrapping_add(1);
                }
                if emit {
                    let width = u64::from(g.u32(at(0x60))?);
                    let (left_at, written_at) = (u64::from(remaining_at), u64::from(count_at));
                    out = if width as u32 == 0 {
                        call(cpu, g, game, 0x82AE_A180, FRAME, &[out, text, left_at, written_at, wide])?
                    } else if right != 0 {
                        call(cpu, g, game, 0x82AE_A438, FRAME, &[out, text, left_at, written_at, width, wide, zero])?
                    } else {
                        call(cpu, g, game, 0x82AE_A2A0, FRAME, &[out, text, left_at, written_at, width, wide])?
                    };
                    count = u64::from(g.u32(count_at)?);
                    remaining = u64::from(g.u32(remaining_at)?);
                    if (limit_raw as u32 as i32) < count as u32 as i32 {
                        count = u64::MAX;
                        break;
                    }
                }
            }
            ch = g.u8(format as u32)?;
            if ch == 0 {
                break;
            }
        }
    }
    g.set_u8(out as u32, 0)?;
    if g.u8(format as u32)? != 0 || remaining as u32 == 0 {
        count = u64::MAX;
    }
    Ok(count)
}

/// `%p`'s padding: the text at `buffer` moved right (NUL included) and led by '0's to eight digits.
fn pad_eight(g: &mut Guest, buffer: u32) -> Result<()> {
    let mut length = 0u32;
    while g.u8(buffer.wrapping_add(length))? != 0 {
        length = length.wrapping_add(1);
    }
    if length as i32 >= 8 {
        return Ok(());
    }
    let shift = 8u32.wrapping_sub(length);
    for k in (0..=length).rev() {
        let byte = g.u8(buffer.wrapping_add(k))?;
        g.set_u8(buffer.wrapping_add(shift).wrapping_add(k), byte)?;
    }
    for k in 0..shift {
        g.set_u8(buffer.wrapping_add(k), b'0')?;
    }
    Ok(())
}

// ------------------------------------------------------------------ the heap registry

const MEMSET: u32 = 0x82F5_2040;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
/// The registry's one instance and the word keeping it once made.
const REGISTRY: u64 = 0xFFFF_FFFF_830D_4DC0;
const REGISTRY_AT: u32 = 0x8308_3CA0;
/// The 25 heap descriptions (0x14 bytes each) and the 77 named heaps (0x1C bytes, name first).
const HEAP_SPECS: u64 = 0xFFFF_FFFF_82FD_F420;
const NAMED_HEAPS: u64 = 0xFFFF_FFFF_82FD_F618;

/// The guest's `divwu`/`mullw`/`subf` remainder as the full register: a zero divisor divides to 0
/// (its `twi` only warns) and `mullw` multiplies the sign-extended words.
fn guest_rem(a: u32, n: u32) -> u64 {
    let quotient = a.checked_div(n).unwrap_or(0);
    u64::from(a).wrapping_sub((i64::from(quotient as i32) * i64::from(n as i32)) as u64)
}

/// `sub_828AAA00()`: the heap registry, made on first use: under its guard bit (`[0x830D8920]`
/// bit 0) the map is built (`sub_828AAFE8`), both cursors (`+0x7D8`, `+0x7DC`) cleared, the 77
/// heaps numbered (`sub_828AAA98`) and the destructor 0x82F9A358 registered (`sub_82F4D978`); the
/// registry is then kept at 0x83083CA0. Answers that word when already kept, else the
/// sign-extended address.
pub(crate) fn heap_registry(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x70;
    const GUARD: u32 = 0x830D_8920;
    let kept = g.u32(REGISTRY_AT)?;
    if kept != 0 {
        return Ok(u64::from(kept));
    }
    let guard = g.u32(GUARD)?;
    if guard & 1 == 0 {
        g.set_u32(GUARD, guard | 1)?;
        call(cpu, g, game, 0x828A_AFE8, FRAME, &[REGISTRY])?;
        g.set_u32(REGISTRY as u32 + 0x7D8, 0)?;
        g.set_u32(REGISTRY as u32 + 0x7DC, 0)?;
        call(cpu, g, game, 0x828A_AA98, FRAME, &[REGISTRY])?;
        call(cpu, g, game, 0x82F4_D978, FRAME, &[0xFFFF_FFFF_82F9_A358])?;
    }
    g.set_u32(REGISTRY_AT, REGISTRY as u32)?;
    Ok(REGISTRY)
}

/// `sub_828AAA98(registry)`: numbers the 77 named heaps: each name's FNV-1 hash (basis 0x84222325,
/// prime 0x01000193) is looked up (`sub_826C4688(sp+0x60, registry, sp+0x50)`) and, when missing,
/// inserted as {hash, 0} (`sub_828AB300(sp+0x68, registry, sp+0x58)`); the node's value `+4`
/// becomes the heap's index.
pub(crate) fn number_heaps(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, registry_raw: u64) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let registry = registry_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    for index in 0..0x4Du32 {
        let mut cursor = g.u32((NAMED_HEAPS as u32).wrapping_add(0x1C * index))?;
        let mut hash = 0x8422_2325u32;
        let mut byte = g.u8(cursor)?;
        while byte != 0 {
            hash = hash.wrapping_mul(0x0100_0193) ^ u32::from(byte);
            cursor = cursor.wrapping_add(1);
            byte = g.u8(cursor)?;
        }
        g.set_u32(at(0x50), hash)?;
        call(cpu, g, game, 0x826C_4688, FRAME, &[u64::from(at(0x60)), registry_raw, u64::from(at(0x50))])?;
        let end_at = g.u32(registry.wrapping_add(4))?.wrapping_add(g.u32(registry.wrapping_add(8))? << 2);
        let end = g.u32(end_at)?;
        let mut node = g.u32(at(0x60))?;
        if node == end {
            g.set_u32(at(0x58), hash)?;
            g.set_u32(at(0x5C), 0)?;
            call(cpu, g, game, 0x828A_B300, FRAME, &[u64::from(at(0x68)), registry_raw, u64::from(at(0x58))])?;
            node = g.u32(at(0x68))?;
        }
        g.set_u32(node.wrapping_add(4), index)?;
    }
    Ok(())
}

/// `sub_828AAB60()`: the next of the 25 heap descriptions (0x14 bytes from 0x82FDF420) by the
/// registry's cursor `+0x7DC` (counted up); 0 past the last.
pub(crate) fn next_heap_spec(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    let registry = call(cpu, g, game, 0x828A_AA00, 0x60, &[])? as u32;
    let cursor = g.u32(registry.wrapping_add(0x7DC))?;
    if cursor >= 0x19 {
        return Ok(0);
    }
    g.set_u32(registry.wrapping_add(0x7DC), cursor + 1)?;
    Ok(HEAP_SPECS + u64::from(cursor) * 0x14)
}

/// `sub_828AABC8()`: the next of the 77 named heaps (0x1C bytes from 0x82FDF618) by the
/// registry's cursor `+0x7D8` (counted up); 0 past the last.
pub(crate) fn next_named_heap(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    let registry = call(cpu, g, game, 0x828A_AA00, 0x60, &[])? as u32;
    let cursor = g.u32(registry.wrapping_add(0x7D8))?;
    if cursor >= 0x4D {
        return Ok(0);
    }
    g.set_u32(registry.wrapping_add(0x7D8), cursor + 1)?;
    Ok(NAMED_HEAPS + u64::from(cursor) * 0x1C)
}

/// `sub_828AAFE8(this)`: constructs the registry's fixed hash map: the table over the bucket
/// count `sub_82B0E8F0(97)` gives (`sub_828AB158(this, buckets, sp+0x60)`, the node pool described
/// in the frame as {0, 0, 0, -, 0, 0x480, 0xC, this + 0x3C}), the rehash policy {10000.0, 2.0, 0} at
/// `+0x10` (staged at frame `+0x50` for `sub_82B0E9E0(sp+0x50, count)`, whose bucket count above
/// `+8` rehashes through `sub_828AB430`), and the pool of 12-byte nodes over `+0x1C4`..`+0x644`
/// chained from `+0x1C` (`+0x2C` start, `+0x30` end, `+0x34` node size). Answers `this`.
pub(crate) fn construct_registry_map(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    for (offset, word) in [(0x60, 0), (0x64, 0), (0x68, 0), (0x70, 0), (0x74, 0x480), (0x78, 0xC), (0x7C, this.wrapping_add(0x3C))] {
        g.set_u32(at(offset), word)?;
    }
    // The original's r5 (the description) survives sub_82B0E8F0 into sub_828AB158.
    let buckets = call(cpu, g, game, 0x82B0_E8F0, FRAME, &[0x61])?;
    call(cpu, g, game, 0x828A_B158, FRAME, &[this_raw, buckets, u64::from(at(0x60))])?;
    g.set_u32(at(0x58), 0)?;
    g.set_u32(this.wrapping_add(0x18), 0)?;
    let count = g.u32(this.wrapping_add(0xC))?;
    for (k, constant) in [0x8211_61A0u32, 0x8206_0C50].into_iter().enumerate() {
        let word = g.u32(constant)?;
        g.set_u32(at(0x50 + 4 * k as u32), word)?;
        g.set_u32(this.wrapping_add(0x10 + 4 * k as u32), word)?;
    }
    let wanted = call(cpu, g, game, 0x82B0_E9E0, FRAME, &[u64::from(at(0x50)), u64::from(count)])?;
    let buckets = g.u32(this.wrapping_add(8))?;
    if (wanted as u32) > buckets {
        call(cpu, g, game, 0x828A_B430, FRAME, &[this_raw, wanted, u64::from(buckets)])?;
    }
    let pool = this_raw.wrapping_add(0x1C4) as u32;
    if pool != 0 {
        let end = pool.wrapping_add(0x474);
        let mut node = pool.wrapping_add(3) & !3;
        g.set_u32(this.wrapping_add(0x1C), node)?;
        while node < end {
            let next = node.wrapping_add(0xC);
            g.set_u32(node, next)?;
            node = next;
        }
        g.set_u32(node, 0)?;
    }
    g.set_u32(this.wrapping_add(0x2C), pool)?;
    g.set_u32(this.wrapping_add(0x34), 0xC)?;
    g.set_u32(this.wrapping_add(0x30), pool.wrapping_add(0x480))?;
    Ok(this_raw)
}

/// `sub_828AB300(out, table, pair)`: inserts the 8-byte `pair` (key first) unless its key is
/// there: the bucket is key % bucket count (`+8`; a zero count divides to 0) over `+4`, chained
/// through `+8`. A found node answers {node, bucket, 0}; otherwise `sub_82B0EAB0(sp+0x50,
/// table + 0x10, buckets, count, 1)` says whether to grow, the node comes from the pool `+0x1C`
/// (`sub_824344F0`; the pair copied in unless 0, its link cleared after the answer is read), the
/// table is rehashed to the new size (`sub_828AB430`) when asked, and the node goes to the head of
/// its bucket with the count `+0xC` up: {node, bucket, 1}. Answers `out`.
pub(crate) fn insert_pair(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, table_raw: u64, pair_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let (out, table, pair) = (out_raw as u32, table_raw as u32, pair_raw as u32);
    let grow_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let key = g.u32(pair)?;
    let buckets = g.u32(table.wrapping_add(8))?;
    let mut slot = (guest_rem(key, buckets) as u32) << 2;
    let bucket = g.u32(table.wrapping_add(4))?.wrapping_add(slot);
    let mut node = g.u32(bucket)?;
    while node != 0 {
        if key == g.u32(node)? {
            g.set_u32(out, node)?;
            g.set_u32(out.wrapping_add(4), bucket)?;
            g.set_u8(out.wrapping_add(8), 0)?;
            return Ok(out_raw);
        }
        node = g.u32(node.wrapping_add(8))?;
    }
    let count = g.u32(table.wrapping_add(0xC))?;
    call(cpu, g, game, 0x82B0_EAB0, FRAME, &[u64::from(grow_at), table_raw.wrapping_add(0x10), u64::from(buckets), u64::from(count), 1])?;
    let made = call(cpu, g, game, 0x8243_44F0, FRAME, &[table_raw.wrapping_add(0x1C)])? as u32;
    if made != 0 {
        for offset in [0, 4] {
            let word = g.u32(pair.wrapping_add(offset))?;
            g.set_u32(made.wrapping_add(offset), word)?;
        }
    }
    let grow = g.u8(grow_at)?;
    g.set_u32(made.wrapping_add(8), 0)?;
    if grow != 0 {
        let size = g.u32(grow_at.wrapping_add(4))?;
        slot = (guest_rem(key, size) as u32) << 2;
        call(cpu, g, game, 0x828A_B430, FRAME, &[table_raw, u64::from(size)])?;
    }
    let heads = g.u32(table.wrapping_add(4))?;
    g.set_u32(out, made)?;
    g.set_u8(out.wrapping_add(8), 1)?;
    let first = g.u32(heads.wrapping_add(slot))?;
    g.set_u32(made.wrapping_add(8), first)?;
    let heads = g.u32(table.wrapping_add(4))?;
    g.set_u32(heads.wrapping_add(slot), made)?;
    let (heads, count) = (g.u32(table.wrapping_add(4))?, g.u32(table.wrapping_add(0xC))?);
    g.set_u32(table.wrapping_add(0xC), count.wrapping_add(1))?;
    g.set_u32(out.wrapping_add(4), heads.wrapping_add(slot))?;
    Ok(out_raw)
}

// ------------------------------------------------------------------ small leaves

/// `sub_828D92A0(path)`: the name hash of `path` with every '/' made '\\', copied into the frame
/// at `+0x50` (`sub_82B73AC0(copy, length)`); 0 for an empty path. The answer is the hash's r3.
pub(crate) fn path_hash(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, path_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x160;
    let copy = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let from = (path_raw as u32).wrapping_sub(copy);
    let mut end = copy;
    let mut byte = g.u8(path_raw as u32)?;
    while byte != 0 {
        g.set_u8(end, if byte == b'/' { b'\\' } else { byte })?;
        end = end.wrapping_add(1);
        byte = g.u8(from.wrapping_add(end))?;
    }
    g.set_u8(end, 0)?;
    if g.u8(copy)? == 0 {
        return Ok(0);
    }
    let mut length = 0u32;
    while g.u8(copy.wrapping_add(length))? != 0 {
        length = length.wrapping_add(1);
    }
    call(cpu, g, game, 0x82B7_3AC0, FRAME, &[u64::from(copy), u64::from(length)])
}

/// `sub_8298E3D0(a, b)`: the current heap's (`sub_828AAF88`) virtual 1 with (heap, a, 0, 0, b, 0).
/// The answer is that call's r3.
pub(crate) fn current_heap_call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, a: u64, b: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let heap = call(cpu, g, game, 0x828A_AF88, FRAME, &[])?;
    let target = g.u32(g.u32(heap as u32)?.wrapping_add(4))?;
    call(cpu, g, game, target, FRAME, &[heap, a, 0, 0, b, 0])
}

/// `sub_8298E430(this, a, b, c, owner)`: with a callback at `owner + 0xEA6C`, this's virtual 5
/// (the arguments still in r4..r7) and then the callback with its answer, `a`, `b`, `c` and the
/// word at `owner + 0xEA70` (read before); virtual 5 of `[owner + 0xEA64]` when set; then this's
/// virtual 12 (`this`, 0). Answers 0.
#[allow(clippy::too_many_arguments)]
pub(crate) fn forward_to_callback(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, a: u64, b: u64, c: u64, owner_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let this = this_raw as u32;
    let callback_at = owner_raw.wrapping_add(0xEA6C) as u32;
    if g.u32(callback_at)? != 0 {
        let target = g.u32(g.u32(this)?.wrapping_add(0x14))?;
        let context = g.u32(owner_raw.wrapping_add(0xEA70) as u32)?;
        let answer = call(cpu, g, game, target, FRAME, &[this_raw, a, b, c, owner_raw])?;
        let callback = g.u32(callback_at)?;
        call(cpu, g, game, callback, FRAME, &[answer, a, b, c, u64::from(context)])?;
    }
    let other = g.u32(owner_raw.wrapping_add(0xEA64) as u32)?;
    if other != 0 {
        let target = g.u32(g.u32(other)?.wrapping_add(0x14))?;
        call(cpu, g, game, target, FRAME, &[u64::from(other)])?;
    }
    let target = g.u32(g.u32(this)?.wrapping_add(0x30))?;
    call(cpu, g, game, target, FRAME, &[this_raw, 0])?;
    Ok(0)
}

/// `sub_82990238(this, name, a, b)`: constructs a named allocator (vtable 0x823177E4): the
/// allocator at `+0x18` (`sub_82B13E68(this+0x18, 0, 0, 1)`), the name string at `+0x530` (its
/// inline buffer `+0x540`..`+0x5C0`, assigned by `sub_8271E710`), the allocator's init with `a`
/// and `b` (`sub_82B13FF8`), byte `+0x485` cleared, options 1 = 1 and 0 = 1 (`sub_82B14388`), the
/// hook {0x829901D0, this} at `+0x4C4`, and `+4`..`+0x14` = {0, 0, b, 0, 0} (each an atomic
/// exchange). Answers `this`.
pub(crate) fn construct_named_allocator(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, name: u64, a: u64, b: u64) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let this = this_raw as u32;
    let allocator = this_raw.wrapping_add(0x18);
    g.set_u32(this, 0x8231_77E4)?;
    call(cpu, g, game, 0x82B1_3E68, FRAME, &[allocator, 0, 0, 1])?;
    let text = this_raw.wrapping_add(0x530);
    let buffer = this.wrapping_add(0x540);
    g.set_u32(this.wrapping_add(0x534), buffer)?;
    g.set_u32(this.wrapping_add(0x530), buffer)?;
    g.set_u32(this.wrapping_add(0x538), buffer.wrapping_add(0x80))?;
    g.set_u8(buffer, 0)?;
    g.set_u32(this.wrapping_add(0x5C0), 0)?;
    g.set_u32(this.wrapping_add(0x5C4), 0)?;
    call(cpu, g, game, 0x8271_E710, FRAME, &[text, name])?;
    call(cpu, g, game, 0x82B1_3FF8, FRAME, &[allocator, a, b, 0, 0, 0, 0])?;
    g.set_u8(this.wrapping_add(0x485), 0)?;
    call(cpu, g, game, 0x82B1_4388, FRAME, &[allocator, 1, 1])?;
    call(cpu, g, game, 0x82B1_4388, FRAME, &[allocator, 1, 0])?;
    g.set_u32(this.wrapping_add(0x4C8), this)?;
    g.set_u32(this.wrapping_add(0x4C4), 0x8299_01D0)?;
    for (offset, word) in [(4, 0), (8, 0), (0xC, b as u32), (0x10, 0), (0x14, 0)] {
        g.set_u32(this.wrapping_add(offset), word)?;
    }
    Ok(this_raw)
}

// ------------------------------------------------------------------ the sort of 12-byte records

// The eastl sort of 12-byte records keyed (unsigned) by their middle word: `sub_82991BF8` (sort),
// `sub_82991D08` (introsort loop), `sub_82991EF8` (partial sort) and `sub_82992068` (adjust heap);
// the insertion sort `sub_82991E78` is already native. Each is followed step for step, so equal
// keys end up in the original's order and every store happens as it does there.

/// Copies the 12-byte record at `from` to `to` a word at a time.
fn copy_record(g: &mut Guest, to: u32, from: u32) -> Result<()> {
    for offset in [0, 4, 8] {
        let word = g.u32(from.wrapping_add(offset))?;
        g.set_u32(to.wrapping_add(offset), word)?;
    }
    Ok(())
}

/// `sub_82991BF8(first, last)`: eastl `sort`: the introsort loop (`sub_82991D08`, depth
/// 2·floor(log2 n), -2 for fewer than one record), then the insertion sort (`sub_82991E78`) of the
/// first 28 records and the unguarded insertion of the rest, or of all when there are no more.
pub(crate) fn sort_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, first_raw: u64, last_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (first, last) = (first_raw as u32, last_raw as u32);
    if first == last {
        return Ok(());
    }
    let count = (last_raw.wrapping_sub(first_raw) as u32 as i32) / 12;
    let (mut bits, mut rest) = (0u32, count);
    while rest != 0 {
        rest >>= 1;
        bits = bits.wrapping_add(1);
    }
    call(cpu, g, game, 0x8299_1D08, FRAME, &[first_raw, last_raw, u64::from(bits << 1).wrapping_sub(2)])?;
    if count <= 0x1C {
        return call(cpu, g, game, 0x8299_1E78, FRAME, &[first_raw, last_raw]).map(drop);
    }
    call(cpu, g, game, 0x8299_1E78, FRAME, &[first_raw, first_raw.wrapping_add(0x150)])?;
    let mut at = first.wrapping_add(0x150);
    while at != last {
        let key = g.u32(at.wrapping_add(4))?;
        let mut previous = g.u32(at.wrapping_sub(8))?;
        let (word0, word2) = (g.u32(at)?, g.u32(at.wrapping_add(8))?);
        let mut hole = at;
        while key < previous {
            let from = hole.wrapping_sub(12);
            copy_record(g, hole, from)?;
            hole = from;
            previous = g.u32(hole.wrapping_sub(8))?;
        }
        at = at.wrapping_add(12);
        g.set_u32(hole, word0)?;
        g.set_u32(hole.wrapping_add(4), key)?;
        g.set_u32(hole.wrapping_add(8), word2)?;
    }
    Ok(())
}

/// `sub_82991D08(first, last, depth)`: eastl `introsort_loop`: while more than 28 records remain
/// and depth is left, partition around the median (by key) of the first, middle and last records
/// (its outer words staged at frame `+0x50`/`+0x58`), recurse on the upper part with one less depth
/// and go on with the lower part. With no depth left (exactly 0) what remains is partial-sorted
/// (`sub_82991EF8`); a negative depth leaves it.
pub(crate) fn introsort_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, first_raw: u64, last_raw: u64, depth_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let first = first_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let count = |last: u64| (last.wrapping_sub(first_raw) as u32 as i32) / 12;
    let (mut last_raw, mut depth) = (last_raw, depth_raw);
    if count(last_raw) > 0x1C {
        while depth as u32 as i32 > 0 {
            let last = last_raw as u32;
            let middle = first.wrapping_add(((count(last_raw) / 2) as u32).wrapping_mul(12));
            let end = last.wrapping_sub(12);
            let (a, b, c) = (g.u32(first.wrapping_add(4))?, g.u32(middle.wrapping_add(4))?, g.u32(end.wrapping_add(4))?);
            let pick = if a < b {
                if b < c { middle } else if a < c { end } else { first }
            } else if a < c {
                first
            } else if b < c {
                end
            } else {
                middle
            };
            let (word0, word2, pivot) = (g.u32(pick)?, g.u32(pick.wrapping_add(8))?, g.u32(pick.wrapping_add(4))?);
            g.set_u32(sp.wrapping_add(0x50), word0)?;
            g.set_u32(sp.wrapping_add(0x58), word2)?;
            let (mut low, mut high) = (first_raw, last);
            loop {
                while g.u32((low as u32).wrapping_add(4))? < pivot {
                    low = low.wrapping_add(12);
                }
                high = high.wrapping_sub(12);
                while pivot < g.u32(high.wrapping_add(4))? {
                    high = high.wrapping_sub(12);
                }
                let at = low as u32;
                if at >= high {
                    break;
                }
                let (h0, l0, l1, l2) = (g.u32(high)?, g.u32(at)?, g.u32(at.wrapping_add(4))?, g.u32(at.wrapping_add(8))?);
                g.set_u32(at, h0)?;
                for offset in [4, 8] {
                    let word = g.u32(high.wrapping_add(offset))?;
                    g.set_u32(at.wrapping_add(offset), word)?;
                }
                low = low.wrapping_add(12);
                for (offset, word) in [(0, l0), (4, l1), (8, l2)] {
                    g.set_u32(high.wrapping_add(offset), word)?;
                }
            }
            depth = depth.wrapping_sub(1);
            call(cpu, g, game, 0x8299_1D08, FRAME, &[low, last_raw, depth])?;
            last_raw = low;
            if count(last_raw) <= 0x1C {
                break;
            }
        }
    }
    if depth as u32 == 0 {
        call(cpu, g, game, 0x8299_1EF8, FRAME, &[first_raw, last_raw, last_raw])?;
    }
    Ok(())
}

/// `sub_82991EF8(first, middle, last)`: eastl `partial_sort`: make a heap of [first, middle), take
/// each later record whose key is below the top's into it (the top's words go to its place), then
/// sort the heap by popping. Every `sub_82992068` call gets its value record from the frame's
/// `+0x50`, staged after the moved record's first two words are written.
pub(crate) fn partial_sort_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, first_raw: u64, middle_raw: u64, last_raw: u64) -> Result<()> {
    const FRAME: u32 = 0xA0;
    const ADJUST: u32 = 0x8299_2068;
    let (first, middle, last) = (first_raw as u32, middle_raw as u32, last_raw as u32);
    let value = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let len = (middle_raw.wrapping_sub(first_raw) as u32 as i32) / 12;
    let read = |g: &mut Guest, at: u32| -> Result<[u32; 3]> { Ok([g.u32(at)?, g.u32(at.wrapping_add(4))?, g.u32(at.wrapping_add(8))?]) };
    let stage = |g: &mut Guest, words: [u32; 3]| -> Result<()> {
        for (k, word) in words.into_iter().enumerate() {
            g.set_u32(value.wrapping_add(4 * k as u32), word)?;
        }
        Ok(())
    };
    // The top's words go to `at` (the last after staging `words`).
    let take_top = |g: &mut Guest, at: u32, words: [u32; 3]| -> Result<()> {
        for offset in [0, 4] {
            let word = g.u32(first.wrapping_add(offset))?;
            g.set_u32(at.wrapping_add(offset), word)?;
        }
        let word = g.u32(first.wrapping_add(8))?;
        stage(g, words)?;
        g.set_u32(at.wrapping_add(8), word)
    };
    if len >= 2 {
        let mut parent = ((len - 2) >> 1) + 1;
        let mut at = first.wrapping_add((parent as u32).wrapping_mul(12));
        loop {
            at = at.wrapping_sub(12);
            parent -= 1;
            let words = read(g, at)?;
            stage(g, words)?;
            call(cpu, g, game, ADJUST, FRAME, &[first_raw, parent as u64, u64::from(len as u32), parent as u64, u64::from(value)])?;
            if parent == 0 {
                break;
            }
        }
    }
    let mut at = middle;
    while at < last {
        if g.u32(at.wrapping_add(4))? < g.u32(first.wrapping_add(4))? {
            let words = read(g, at)?;
            take_top(g, at, words)?;
            call(cpu, g, game, ADJUST, FRAME, &[first_raw, 0, u64::from(len as u32), 0, u64::from(value)])?;
        }
        at = at.wrapping_add(12);
    }
    if len > 1 {
        let (mut count, mut at) = (len, middle.wrapping_sub(12));
        loop {
            let words = read(g, at)?;
            take_top(g, at, words)?;
            call(cpu, g, game, ADJUST, FRAME, &[first_raw, 0, u64::from(count as u32).wrapping_sub(1), 0, u64::from(value)])?;
            at = at.wrapping_sub(12);
            count = (at.wrapping_add(12).wrapping_sub(first) as i32) / 12;
            if count <= 1 {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `sub_82992068(first, top, len, hole, value)`: eastl `adjust_heap`: the hole sinks to a leaf
/// through the larger children (the right one unless its key is below the left one's), takes the
/// lone left child at the end, then the record at `value` rises from there while its key is above
/// the parent's (not past `top`); its three words are read before any is placed.
pub(crate) fn adjust_heap_records(g: &mut Guest, first_raw: u64, top_raw: u64, len_raw: u64, hole_raw: u64, value_raw: u64) -> Result<()> {
    let first = first_raw as u32;
    let (top, len, value) = (top_raw as u32 as i32, len_raw as u32 as i32, value_raw as u32);
    let at = |i: i32| first.wrapping_add((i as u32).wrapping_mul(12));
    let mut hole = hole_raw as u32 as i32;
    let mut child = hole.wrapping_add(1).wrapping_mul(2);
    while child < len {
        if g.u32(at(child).wrapping_add(4))? < g.u32(at(child).wrapping_sub(8))? {
            child = child.wrapping_sub(1);
        }
        copy_record(g, at(hole), at(child))?;
        hole = child;
        child = child.wrapping_add(1).wrapping_mul(2);
    }
    if child == len {
        copy_record(g, at(hole), at(child).wrapping_sub(12))?;
        hole = child.wrapping_sub(1);
    }
    let mut parent = hole.wrapping_sub(1) >> 1;
    if hole > top {
        let key = g.u32(value.wrapping_add(4))?;
        while g.u32(at(parent).wrapping_add(4))? < key {
            copy_record(g, at(hole), at(parent))?;
            hole = parent;
            parent = parent.wrapping_sub(1) >> 1;
            if hole <= top {
                break;
            }
        }
    }
    let words = [g.u32(value)?, g.u32(value.wrapping_add(4))?, g.u32(value.wrapping_add(8))?];
    for (k, word) in words.into_iter().enumerate() {
        g.set_u32(at(hole).wrapping_add(4 * k as u32), word)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ the general allocator

// EA's dlmalloc-based general allocator: fast bins from `+8`, the 127 small bins from `+0x30`
// (each `+8`/`+0xC` linking), the top at `+0x440`, the segment list at `+0x460`, the page size at
// `+0x4D4`, the lock at `+0x4E4` (entered with its count `+0x1C` up, left with it down).

/// Stores `(offset, bytes, value)` into `this` in order.
fn put_fields(g: &mut Guest, this: u32, fields: &[(u32, u8, u32)]) -> Result<()> {
    for &(offset, bytes, value) in fields {
        let at = this.wrapping_add(offset);
        match bytes {
            1 => g.set_u8(at, value as u8)?,
            4 => g.set_u32(at, value)?,
            _ => g.set_u64(at, u64::from(value))?,
        }
    }
    Ok(())
}

/// Leaves the allocator lock `lock` (its count down first) when there is one.
fn release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, lock: u32) -> Result<()> {
    if lock == 0 {
        return Ok(());
    }
    let count = g.u32(lock.wrapping_add(0x1C))?.wrapping_sub(1);
    g.set_u32(lock.wrapping_add(0x1C), count)?;
    call(cpu, g, game, LEAVE, frame, &[u64::from(lock)]).map(drop)
}

/// The fields `sub_82B13E68` sets after its memset, in its order ((offset, bytes, value); 8 bytes
/// is a cleared doubleword).
const ALLOCATOR_FIELDS: [(u32, u8, u32); 50] = [
    (0x430, 8, 0), (0x438, 8, 0), (0x440, 4, 0), (0x444, 4, 0), (0x448, 8, 0), (0x450, 8, 0), (0x458, 8, 0),
    (0x460, 8, 0), (0x46D, 1, 1), (0x474, 1, 9), (0x475, 1, 0xA), (0x468, 4, 0), (0x46C, 1, 0), (0x470, 4, 0),
    (0x478, 4, 0), (0x47C, 4, 0), (0x480, 4, 0), (0x484, 1, 0), (0x488, 4, 0), (0x48C, 4, 0), (0x490, 4, 0),
    (0x494, 4, 0), (0x498, 1, 0), (0x49C, 4, 0), (0x4A0, 4, 0), (0x4A4, 4, 0), (0x4A8, 4, 0), (0x4AC, 4, 0),
    (0x4B0, 4, 0), (0x4B4, 4, 0x100), (0x4C8, 4, 0), (0x4CC, 4, 0), (0x4D0, 4, 0), (0x4D4, 4, 0x1000),
    (0x4D8, 4, 0x0100_0000), (0x4DC, 4, 0x0040_0000), (0x4E0, 1, 0), (0x4E4, 4, 0), (0x4E8, 8, 0),
    (0x4F0, 8, 0), (0x4F8, 8, 0), (0x500, 8, 0), (0x508, 1, 0xDD), (0x509, 1, 0xDE), (0x50C, 1, 0xFE),
    (0x4B8, 4, 0x82B1_5688), (0x50A, 1, 0xCD), (0x50B, 1, 0xAB), (0x510, 4, 0), (0x514, 1, 0),
];

/// `sub_82B13E68(this, base, size, flag)`: constructs the general allocator: byte `+0` and the
/// fast bins cleared, the small bins zeroed (`sub_82F52040(this+0x30, 0, 0x400)`), the defaults set
/// (page 0x1000, granularity 16 MB, trim threshold 4 MB, the fill bytes 0xDD/0xDE/0xCD/0xAB/0xFE,
/// the hook 0x82B15688 and {this, 0x82B19418, this} at `+0x4BC`), then `sub_82B13FF8(this, base,
/// size, flag, 0, 0, 0)`. Answers `this`.
pub(crate) fn construct_allocator(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, base: u64, size: u64, flag: u64) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    let this = this_raw as u32;
    put_fields(g, this, &[(0, 1, 0), (4, 4, 0), (8, 8, 0), (0x10, 8, 0), (0x18, 8, 0), (0x20, 8, 0), (0x28, 8, 0)])?;
    call(cpu, g, game, MEMSET, FRAME, &[this_raw.wrapping_add(0x30), 0, 0x400])?;
    put_fields(g, this, &ALLOCATOR_FIELDS)?;
    put_fields(g, this, &[(0x4BC, 4, this), (0x4C0, 4, 0x82B1_9418), (0x4C4, 4, this)])?;
    call(cpu, g, game, 0x82B1_3FF8, FRAME, &[this_raw, base, size, flag, 0, 0, 0])?;
    Ok(this_raw)
}

/// `sub_82B13FF8(this, base, size, c, d, e, f)`: the allocator's init, once (byte `+0` set): the
/// lock made (option 0 = 1, `sub_82B14388`) and held (`sub_82B13AE8` into the frame at `+0x50`),
/// the fast bins cleared (`+4` = 0x40 first), the small bins zeroed (`sub_82F52040`) and each
/// pointed at itself, the top and bookkeeping reset (`+4` = 0x48 keeping bit 0; 0x10000/0x20000 at
/// `+0x490`/`+0x494`, 0x40000/0x10000/0x1000 at `+0x4C8`/`+0x4CC`/`+0x4D4`), then the lock left
/// (read before those stores). A `base` or `size` goes in through `sub_82B17498(this, base, size, c,
/// d, e, f)`; the first call (byte `+0x514`) also runs the hooks chained from `[0x83084590]` (each
/// `(this, 1, [node+4])`, next `+8`). Answers 1.
#[allow(clippy::too_many_arguments)]
pub(crate) fn init_allocator(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, base: u64, size: u64, c: u64, d: u64, e: u64, f: u64) -> Result<u64> {
    const FRAME: u32 = 0xB0;
    let this = this_raw as u32;
    let held_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    if g.u8(this)? == 0 {
        g.set_u8(this, 1)?;
        call(cpu, g, game, 0x82B1_4388, FRAME, &[this_raw, 1, 0])?;
        let lock = g.u32(this.wrapping_add(0x4E4))?;
        call(cpu, g, game, 0x82B1_3AE8, FRAME, &[u64::from(held_at), u64::from(lock)])?;
        put_fields(g, this, &[(4, 4, 0x40), (8, 8, 0), (0x10, 8, 0), (0x18, 8, 0), (0x20, 8, 0), (0x28, 8, 0)])?;
        let bins = this_raw.wrapping_add(0x30);
        call(cpu, g, game, MEMSET, FRAME, &[bins, 0, 0x400])?;
        let mut bin = bins as u32;
        for _ in 0..0x7F {
            g.set_u32(bin.wrapping_add(8), bin)?;
            g.set_u32(bin.wrapping_add(0xC), bin)?;
            bin = bin.wrapping_add(8);
        }
        let top_bin = this.wrapping_add(0x448);
        put_fields(g, this, &[
            (0x430, 8, 0), (0x438, 8, 0), (0x440, 4, bins as u32), (0x444, 4, 0), (0x448, 8, 0), (0x450, 8, 0),
            (0x458, 8, 0), (0x460, 8, 0), (0x460, 4, top_bin), (0x464, 4, top_bin), (0x468, 4, 0), (0x46C, 1, 0),
            (0x488, 4, 0), (0x48C, 4, 0), (0x490, 4, 0x1_0000), (0x494, 4, 0x2_0000), (0x498, 1, 0),
        ])?;
        let lock = g.u32(held_at)?;
        let flags = (g.u32(this.wrapping_add(4))? & 1) | 0x48;
        let list = this.wrapping_add(0x49C);
        put_fields(g, this, &[
            (4, 4, flags), (0x49C, 4, 0), (0x4A0, 4, 0), (0x4A4, 4, 0), (0x4A8, 4, 0), (0x4A4, 4, list), (0x4A8, 4, list),
            (0x4C8, 4, 0x4_0000), (0x4CC, 4, 0x1_0000), (0x4D4, 4, 0x1000),
        ])?;
        let top = g.u32(this.wrapping_add(0x440))?;
        g.set_u32(this.wrapping_add(0x4D0), top)?;
        release(cpu, g, game, FRAME, lock)?;
    }
    if base as u32 != 0 || size as u32 != 0 {
        call(cpu, g, game, 0x82B1_7498, FRAME, &[this_raw, base, size, c, d, e, f])?;
    }
    if g.u8(this.wrapping_add(0x514))? == 0 {
        g.set_u8(this.wrapping_add(0x514), 1)?;
        let mut node = g.u32(0x8308_4590)?;
        while node != 0 {
            let (context, hook) = (g.u32(node.wrapping_add(4))?, g.u32(node)?);
            call(cpu, g, game, hook, FRAME, &[this_raw, 1, u64::from(context)])?;
            node = g.u32(node.wrapping_add(8))?;
        }
    }
    Ok(1)
}

/// `(value, at least one page)` rounded up to the page `+0x4D4` (a zero page masks to 0).
fn round_to_page(g: &Guest, this: u32, value: u32) -> Result<(u32, u32)> {
    let page = g.u32(this.wrapping_add(0x4D4))?;
    let at_least = value.max(page);
    Ok((at_least, at_least.wrapping_add(page).wrapping_sub(1) & !page.wrapping_sub(1)))
}

/// `sub_82B14388(this, value, option)`: sets an allocator option through the 13-entry jump table
/// at 0x82B143BC (no bounds check): 0 makes the lock at `+0x4E8` (`sub_82B13B78`, kept at `+0x4E4`)
/// when `value` is set and there is none, else drops it (entered and counted up, then cleared,
/// counted down and left); 1 does nothing; 2, 10 and 11 set the bytes `+0x46D`, `+0x498` and
/// `+0x4E0` to `value != 0`; 3 sets the granularity `+0x4D8` and 4 the trim threshold `+0x4DC`
/// (`value`, at least a page, rounded up to the page; 0 is 16 MB and 4 MB; the threshold is stored
/// unrounded first and capped at the granularity last); 5 consolidates (`sub_82B17040`) under the
/// lock (held in the frame at `+0x50`) and sets the fast-bin limit in `+4` (bit 0 kept;
/// (min(value, 0x50) + 11) & !7, at least 16; nothing for 0); 6, 7, 8, 9 and 12 store `value` at
/// `+0x4C8`, `+0x4CC`, `+0x494`, `+0x490` and `+0x4B4`.
pub(crate) fn set_allocator_option(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, value_raw: u64, option_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = this_raw as u32;
    let value = value_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    match option_raw as u32 {
        0 if value != 0 => {
            if g.u32(field(0x4E4))? == 0 {
                let lock = call(cpu, g, game, 0x82B1_3B78, FRAME, &[this_raw.wrapping_add(0x4E8)])?;
                g.set_u32(field(0x4E4), lock as u32)?;
            }
        }
        0 => {
            let lock = g.u32(field(0x4E4))?;
            if lock != 0 {
                call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)])?;
                let count = g.u32(lock.wrapping_add(0x1C))?.wrapping_add(1);
                g.set_u32(lock.wrapping_add(0x1C), count)?;
                let held = g.u32(field(0x4E4))?;
                g.set_u32(field(0x4E4), 0)?;
                let count = g.u32(held.wrapping_add(0x1C))?.wrapping_sub(1);
                g.set_u32(held.wrapping_add(0x1C), count)?;
                call(cpu, g, game, LEAVE, FRAME, &[u64::from(held)])?;
            }
        }
        1 => {}
        2 => g.set_u8(field(0x46D), u8::from(value != 0))?,
        3 => {
            let granularity = if value == 0 { 0x0100_0000 } else { round_to_page(g, this, value)?.1 };
            g.set_u32(field(0x4D8), granularity)?;
        }
        4 if value == 0 => g.set_u32(field(0x4DC), 0x0040_0000)?,
        4 => {
            let (at_least, rounded) = round_to_page(g, this, value)?;
            let granularity = g.u32(field(0x4D8))?;
            g.set_u32(field(0x4DC), at_least)?;
            g.set_u32(field(0x4DC), rounded)?;
            if rounded > granularity {
                g.set_u32(field(0x4DC), granularity)?;
            }
        }
        5 => {
            let held_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
            let lock = g.u32(field(0x4E4))?;
            call(cpu, g, game, 0x82B1_3AE8, FRAME, &[u64::from(held_at), u64::from(lock)])?;
            call(cpu, g, game, 0x82B1_7040, FRAME, &[this_raw])?;
            let kept = g.u32(field(4))? & 1;
            let limit = if value == 0 {
                0
            } else {
                let bytes = value.min(0x50).wrapping_add(0xB);
                if bytes > 0x10 { bytes & !7 } else { 0x10 }
            };
            g.set_u32(field(4), kept | limit)?;
            let lock = g.u32(held_at)?;
            release(cpu, g, game, FRAME, lock)?;
        }
        6 => g.set_u32(field(0x4C8), value)?,
        7 => g.set_u32(field(0x4CC), value)?,
        8 => g.set_u32(field(0x494), value)?,
        9 => g.set_u32(field(0x490), value)?,
        10 => g.set_u8(field(0x498), u8::from(value != 0))?,
        11 => g.set_u8(field(0x4E0), u8::from(value != 0))?,
        12 => g.set_u32(field(0x4B4), value)?,
        option => return Err(crate::Error::new(0x82B1_4388, format!("option {option} is past the jump table"))),
    }
    Ok(())
}

/// Unlinks the free `chunk` from its bin: `[fd+0xC] = bk`, then `[bk+8] = fd` (both read again).
fn unlink_chunk(g: &mut Guest, chunk: u32) -> Result<()> {
    let (forward, back) = (g.u32(chunk.wrapping_add(8))?, g.u32(chunk.wrapping_add(0xC))?);
    g.set_u32(forward.wrapping_add(0xC), back)?;
    let (back, forward) = (g.u32(chunk.wrapping_add(0xC))?, g.u32(chunk.wrapping_add(8))?);
    g.set_u32(back.wrapping_add(8), forward)
}

/// `sub_82B17040(this)`: dlmalloc `malloc_consolidate`: with the fast-bin limit `+4` set, each fast
/// bin from `this + 8` through `this + ((+4 >> 1) & 0x7FFFFFFC)` is emptied and its chunks
/// (chained by `+0xC`) are merged with their free neighbours (the previous one by its `prev_size`,
/// the next one unless in use; each unlinked) and put at the front of the unsorted bin (`+0x30`),
/// or made the top (`+0x440`, with `+0x468` = top + ((its size >> 1) & 0x3FFFFFFC)) when it or its
/// next chunk is the top; bit 0 of `+4` is then cleared. Without a limit the allocator is
/// initialised instead (`sub_82B13FF8(this, 0, 0, 1, 0, 0, 0)`).
pub(crate) fn consolidate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<()> {
    let this = this_raw as u32;
    let limit = g.u32(this.wrapping_add(4))?;
    if limit == 0 {
        return call(cpu, g, game, 0x82B1_3FF8, 0x70, &[this_raw, 0, 0, 1, 0, 0, 0]).map(drop);
    }
    let unsorted = this.wrapping_add(0x30);
    let last = this.wrapping_add((limit >> 1) & 0x7FFF_FFFC);
    let mut bin = this.wrapping_add(8);
    loop {
        let mut chunk = g.u32(bin)?;
        if chunk != 0 {
            g.set_u32(bin, 0)?;
            while chunk != 0 {
                let head = g.u32(chunk.wrapping_add(4))?;
                let later = g.u32(chunk.wrapping_add(0xC))?;
                let head = head & 0x7FFF_FFFB;
                let mut size = head & 0x7FFF_FFF8;
                g.set_u32(chunk.wrapping_add(4), head)?;
                let next = size.wrapping_add(chunk);
                let next_size = g.u32(next.wrapping_add(4))? & 0x7FFF_FFF8;
                if head & 1 == 0 {
                    let previous_size = g.u32(chunk)?;
                    chunk = chunk.wrapping_sub(previous_size);
                    size = previous_size.wrapping_add(size);
                    g.set_u32(chunk.wrapping_add(4), size | 1)?;
                    g.set_u32(next, size)?;
                    unlink_chunk(g, chunk)?;
                }
                if g.u32(next_size.wrapping_add(next).wrapping_add(4))? & 1 != 0 {
                    let word = g.u32(next.wrapping_add(4))?;
                    g.set_u32(next, size)?;
                    g.set_u32(next.wrapping_add(4), word & !1)?;
                } else {
                    size = next_size.wrapping_add(size);
                    unlink_chunk(g, next)?;
                    g.set_u32(chunk.wrapping_add(4), size | 1)?;
                    g.set_u32(size.wrapping_add(chunk), size)?;
                }
                let top = g.u32(this.wrapping_add(0x440))?;
                if chunk == top || next == top {
                    put_fields(g, this, &[(0x440, 4, chunk)])?;
                    put_fields(g, chunk, &[(0xC, 4, chunk), (4, 4, size | 1), (8, 4, chunk)])?;
                    g.set_u32(size.wrapping_add(chunk), size)?;
                    let top = g.u32(this.wrapping_add(0x440))?;
                    let end = ((g.u32(top.wrapping_add(4))? >> 1) & 0x3FFF_FFFC).wrapping_add(top);
                    g.set_u32(this.wrapping_add(0x468), end)?;
                } else {
                    let first = g.u32(unsorted.wrapping_add(0xC))?;
                    put_fields(g, chunk, &[(8, 4, unsorted), (0xC, 4, first)])?;
                    g.set_u32(unsorted.wrapping_add(0xC), chunk)?;
                    g.set_u32(first.wrapping_add(8), chunk)?;
                }
                chunk = later;
            }
        }
        let done = bin == last;
        bin = bin.wrapping_add(4);
        if done {
            break;
        }
    }
    let word = g.u32(this.wrapping_add(4))?;
    g.set_u32(this.wrapping_add(4), word & !1)
}

/// Sets up the first chunk of the segment record at `record` (its chunk at `[record]`, the record
/// `size` bytes): chunk `prev_size` 0, size = ((record - chunk + size) | `low`) & 0x7FFFFFF8 less 9,
/// rounded down to 8, with the `low` flags (& 0x80000007), its foot, and the fence posts {8, 8, 9}
/// after it. Returns the chunk.
fn first_chunk(g: &mut Guest, record: u32, size: u32, low: u32) -> Result<u32> {
    let chunk = g.u32(record)?;
    let head = record.wrapping_sub(chunk).wrapping_add(size) | low;
    g.set_u32(chunk, 0)?;
    let usable = ((head & 0x7FFF_FFF8).wrapping_sub(9)) & !7;
    let fence = usable.wrapping_add(chunk);
    g.set_u32(chunk.wrapping_add(4), (head & 0x8000_0007) | usable)?;
    g.set_u32(usable.wrapping_add(chunk), usable)?;
    put_fields(g, fence, &[(4, 4, 8), (8, 4, 8), (0xC, 4, 9)])?;
    Ok(chunk)
}

/// `sub_82B17498(this, base, size, c, d, e, f)`: adds memory under the lock (`+0x4E4`): a `base`
/// block of at least 64 bytes, its size cut to whole pages (when not one already) and to 16 bytes,
/// becomes a segment record (its chunk at `base + 0x27` rounded down to 8, {size, size} at `+4`, the
/// flag bytes {0, c, c, d} at `+0xC`, `e` and `f` at `+0x10`, linked into the list at `+0x460` with
/// `+0x1C` = this + 0x448) whose first chunk is made current (`sub_82B14778(this, chunk, top is not
/// the first bin)`); with no `base`, `size` rounded up to the page is asked of `sub_82B17688` and its
/// chunk made current (`sub_82B14778(this, chunk, 1)`). Answers 1, or 0 when too small, empty or
/// refused.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_core(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, base_raw: u64, size_raw: u64, c: u64, d: u64, e: u64, f: u64) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    const SET_CURRENT: u32 = 0x82B1_4778;
    let this = this_raw as u32;
    let lock = g.u32(this.wrapping_add(0x4E4))?;
    if lock != 0 {
        call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)])?;
        let count = g.u32(lock.wrapping_add(0x1C))?.wrapping_add(1);
        g.set_u32(lock.wrapping_add(0x1C), count)?;
    }
    let base = base_raw as u32;
    let added = if base != 0 {
        let mut size = size_raw as u32;
        if size >= 0x40 {
            let page = g.u32(this.wrapping_add(0x4D4))?;
            if guest_rem(size, page) as u32 != 0 {
                size &= !page.wrapping_sub(1);
            }
            if size & 0xF != 0 {
                size &= !0xF;
            }
            let bins = this.wrapping_add(0x448);
            put_fields(g, base, &[
                (4, 4, size), (8, 4, size), (0xD, 1, c as u32), (0xC, 1, 0), (0, 4, base.wrapping_add(0x27) & !7),
                (0x1C, 4, bins), (0xE, 1, c as u32), (0xF, 1, d as u32), (0x10, 4, e as u32), (0x14, 4, f as u32),
            ])?;
            let segments = g.u32(this.wrapping_add(0x460))?;
            g.set_u32(base.wrapping_add(0x18), segments)?;
            g.set_u32(this.wrapping_add(0x460), base)?;
            let older = g.u32(base.wrapping_add(0x18))?;
            g.set_u32(older.wrapping_add(0x1C), base)?;
            let chunk = first_chunk(g, base, size, 1)?;
            let top = g.u32(this.wrapping_add(0x440))?;
            let not_first = u64::from(this.wrapping_add(0x30) != top);
            call(cpu, g, game, SET_CURRENT, FRAME, &[this_raw, u64::from(chunk), not_first])?;
            true
        } else {
            false
        }
    } else if size_raw as u32 != 0 {
        let page = u64::from(g.u32(this.wrapping_add(0x4D4))?);
        let wanted = page.wrapping_add(size_raw).wrapping_sub(1) & !page.wrapping_sub(1);
        let chunk = call(cpu, g, game, 0x82B1_7688, FRAME, &[this_raw, wanted])?;
        if chunk as u32 != 0 {
            call(cpu, g, game, SET_CURRENT, FRAME, &[this_raw, chunk, 1])?;
        }
        chunk as u32 != 0
    } else {
        false
    };
    release(cpu, g, game, FRAME, lock)?;
    Ok(u64::from(added))
}

/// `sub_82B17688(this, size)`: a new segment of at least `size` bytes: the request rounded up to
/// the page (`+0x4D4`), raised to the granularity (`+0x4D8`, rounded likewise), is asked of the
/// system (16 MB through `sub_82EE2528(0x1000000, -1, 0, 0x80000004)`, any other size through
/// `sub_82F551B0`), three quarters of the size again while that fails and stays at least the
/// request; then `sub_82B17B40(this, size, sp+0x50)` gives one (its size back in the frame, the
/// segment flagged 3 instead of 1). The segment's record (its chunk at `+0x27` rounded down to 8,
/// {size, size} at `+4`, the flag bytes {flag bit 1, the list's tail differs from `+0x448`, 1, the
/// same} at `+0xC`, `+0x10`/`+0x14` cleared) goes at the front of the list `+0x460` (byte `+0x46C`
/// set when its tail `+0x464` is not the new head) with its first chunk set up. Answers the chunk,
/// or 0.
pub(crate) fn allocate_core(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, size_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    let this = this_raw as u32;
    let page = g.u32(this.wrapping_add(0x4D4))?;
    let granularity = g.u32(this.wrapping_add(0x4D8))?;
    let mask = !u64::from(page).wrapping_sub(1);
    let wanted = u64::from(page).wrapping_add(size_raw).wrapping_sub(1) & mask;
    let first_try = if (wanted as u32) < granularity {
        u64::from(granularity).wrapping_add(u64::from(page)).wrapping_sub(1) & mask
    } else {
        wanted
    };
    let mut size = first_try;
    let (segment, low) = loop {
        let got = if size as u32 == 0x0100_0000 {
            call(cpu, g, game, 0x82EE_2528, FRAME, &[0x0100_0000, u64::MAX, 0, 0xFFFF_FFFF_8000_0004])?
        } else {
            call(cpu, g, game, 0x82F5_51B0, FRAME, &[size])?
        };
        if got as u32 != 0 {
            break (got as u32, 1u32);
        }
        let low = size as u32;
        size = u64::from(low.wrapping_add(low << 1) >> 2);
        if (size as u32) < (wanted as u32) {
            let out = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
            g.set_u32(out, first_try as u32)?;
            let got = call(cpu, g, game, 0x82B1_7B40, FRAME, &[this_raw, first_try, u64::from(out)])?;
            if got as u32 == 0 {
                return Ok(0);
            }
            size = u64::from(g.u32(out)?);
            break (got as u32, 3);
        }
    };
    let size = size as u32;
    let bins = this.wrapping_add(0x448);
    put_fields(g, segment, &[(4, 4, size), (8, 4, size), (0xC, 1, (low >> 1) & 1), (0, 4, segment.wrapping_add(0x27) & !7)])?;
    let apart = u32::from(bins != g.u32(this.wrapping_add(0x464))?);
    put_fields(g, segment, &[(0x10, 4, 0), (0x14, 4, 0), (0x1C, 4, bins), (0xE, 1, 1), (0xD, 1, apart), (0xF, 1, apart)])?;
    let segments = g.u32(this.wrapping_add(0x460))?;
    g.set_u32(segment.wrapping_add(0x18), segments)?;
    g.set_u32(this.wrapping_add(0x460), segment)?;
    let older = g.u32(segment.wrapping_add(0x18))?;
    g.set_u32(older.wrapping_add(0x1C), segment)?;
    if g.u32(this.wrapping_add(0x464))? != g.u32(this.wrapping_add(0x460))? {
        g.set_u8(this.wrapping_add(0x46C), 1)?;
    }
    Ok(u64::from(first_chunk(g, segment, size, low)?))
}

// ------------------------------------------------------------------ the rest

/// `sub_82B93E68(table, index)`: removes slot `index` of the open-addressing table (16-byte slots
/// {key, value} from `[+0]`, `+4` slots, `+8` entries; an empty slot's value points at itself): 0
/// when past the slots or empty; otherwise the slot is emptied (value at itself, key 0), the count
/// goes down and the probe chain is mended (`sub_82B94298(table, key % slots, index)`, then
/// `sub_82B94298(table, n, n)` while its answer `n` is a slot). Answers the removed value.
pub(crate) fn remove_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, table_raw: u64, index_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    const MEND: u32 = 0x82B9_4298;
    let (table, index) = (table_raw as u32, index_raw as u32);
    if index >= g.u32(table.wrapping_add(4))? {
        return Ok(0);
    }
    let slot = g.u32(table)?.wrapping_add(index << 4);
    let value = g.u32(slot.wrapping_add(8))?;
    if value == slot {
        return Ok(0);
    }
    let key = g.u64(slot)? as u32;
    g.set_u32(slot.wrapping_add(8), slot)?;
    g.set_u64(slot, 0)?;
    let slots = g.u32(table.wrapping_add(4))?;
    let left = u64::from(g.u32(table.wrapping_add(8))?).wrapping_sub(1);
    g.set_u32(table.wrapping_add(8), left as u32)?;
    let home = guest_rem(key, slots);
    let mut next = call(cpu, g, game, MEND, FRAME, &[table_raw, home, index_raw, left, u64::from(slots)])?;
    while (next as u32) < g.u32(table.wrapping_add(4))? {
        next = call(cpu, g, game, MEND, FRAME, &[table_raw, next, next])?;
    }
    Ok(u64::from(value))
}

/// `sub_82BD0818(this, entry)`: whether the database named by `entry`'s collection (`[[entry+0x10]]`,
/// field 0xD7BB2B160CAF8ED6 through `sub_82B72420`; the empty field 0x830D0850 without one) is in
/// this's map (`[this+0x127C8]`): "data\db/" plus the field's text (`+0x18`) is built as a string in
/// the frame at `+0x60` (`sub_824AD3F0`, `sub_82480EF0`), its name hash (`sub_828D92A0`) staged at
/// `+0x50` and looked up (`sub_82D5DAD8(sp+0x58, map+4, sp+0x50)`, the node its answer points at
/// against the map's end `map+8`). The string's block goes back (`sub_8275D1C0`) when it has more
/// than one byte. Answers 1 or 0.
pub(crate) fn has_database(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, entry_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x190;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    let string = u64::from(at(0x60));
    let collection = g.u32(g.u32((entry_raw as u32).wrapping_add(0x10))?)?;
    let mut field = 0x830D_0850u32;
    if collection != 0 {
        let found = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0xD7BB_2B16_0CAF_8ED6, 0])? as u32;
        if found != 0 {
            field = found;
        }
    }
    call(cpu, g, game, 0x824A_D3F0, FRAME, &[string, 0xFFFF_FFFF_820D_262C])?;
    let text = g.u32(field.wrapping_add(0x18))?;
    let mut length = 0u32;
    while g.u8(text.wrapping_add(length))? != 0 {
        length = length.wrapping_add(1);
    }
    call(cpu, g, game, 0x8248_0EF0, FRAME, &[string, u64::from(text), u64::from(length) + u64::from(text)])?;
    let begin = g.u32(at(0x60))?;
    let map = g.u32(this_raw.wrapping_add(0x1_27C8) as u32)?;
    let hash = call(cpu, g, game, 0x828D_92A0, FRAME, &[u64::from(begin)])?;
    g.set_u64(at(0x50), hash)?;
    let found_at = call(cpu, g, game, 0x82D5_DAD8, FRAME, &[u64::from(at(0x58)), u64::from(map) + 4, u64::from(at(0x50))])?;
    let node = g.u32(found_at as u32)?;
    let found = u64::from(map.wrapping_add(8) != node);
    let (begin, capacity) = (g.u32(at(0x60))?, g.u32(at(0x68))?);
    let bytes = u64::from(capacity).wrapping_sub(u64::from(begin));
    if bytes as u32 as i32 > 1 {
        call(cpu, g, game, 0x8275_D1C0, FRAME, &[string, u64::from(begin), bytes])?;
    }
    Ok(found)
}

/// `sub_82D09530(this)`: constructs an object (vtable 0x82326188) with two lists (`+0x10`/`+0x14`
/// and `+0x20`/`+0x24`, each tail set to its head) and a critical section at `+0x30`
/// (`sub_82F9CB64`), every other field cleared. Answers `this`.
pub(crate) fn construct_locked_lists(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    let this = this_raw as u32;
    put_fields(g, this, &[(0, 4, 0x8232_6188), (0x10, 4, 0), (0x14, 4, 0), (0x18, 4, 0), (0x20, 4, 0), (0x24, 4, 0), (0x28, 4, 0)])?;
    call(cpu, g, game, 0x82F9_CB64, 0x70, &[this_raw.wrapping_add(0x30)])?;
    put_fields(g, this, &[(0x50, 4, 0), (0x54, 4, 0), (0x58, 4, 0), (0x60, 4, 0), (0x64, 4, 0), (0x68, 4, 0), (0x70, 4, 0), (0x74, 4, 0), (0x78, 4, 0)])?;
    for head in [0x10, 0x20] {
        let word = g.u32(this.wrapping_add(head))?;
        g.set_u32(this.wrapping_add(head + 4), word)?;
    }
    put_fields(g, this, &[
        (0xC, 1, 0), (0x82, 1, 0), (0x83, 1, 0), (0x84, 4, 0), (0x88, 4, 0), (0x8C, 4, 0), (0x90, 4, 0), (0x94, 4, 0),
        (8, 4, 0), (0x98, 4, 0), (0x9C, 1, 0),
    ])?;
    Ok(this_raw)
}

/// `sub_82F5FF28()`: the `__finally` funclet of `_lock_fhandle` (`sub_82F5FE60`), run with that
/// function's frame in r31: lock 10 is left (`sub_82F5C978(10)`), then its r3 (`fd` from the
/// caller's home, `+0x94`) and r29 (`+0x50`) are reloaded and r11 = 0x830EF8E0 (the descriptor
/// table). Answers the reloaded r3.
pub(crate) fn lock_fhandle_finally(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    call(cpu, g, game, 0x82F5_C978, 0x60, &[0xA])?;
    let frame = cpu.r[31] as u32;
    cpu.r[29] = u64::from(g.u32(frame.wrapping_add(0x50))?);
    cpu.r[11] = 0xFFFF_FFFF_830E_F8E0;
    Ok(u64::from(g.u32(frame.wrapping_add(0x94))?))
}
