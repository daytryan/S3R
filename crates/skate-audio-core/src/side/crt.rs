//! The C runtime and kernel helpers the audio code reaches: `rand`, the per-thread data it keeps
//! its seed in, and the thread's last error. `r13` holds the processor control region: `+0x100` the
//! current thread (`+0x14C` its id, `+0x160` its last error), `+0x150` nonzero when no thread keeps
//! an error.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const TLS_INDEX: u32 = 0x82FB_5700;
const TLS_GET: u32 = 0x82F9_CB74;
const TLS_SET: u32 = 0x82F9_CB84;
const CALLOC: u32 = 0x82F5_6C20;
const FREE: u32 = 0x82F5_36E8;
const GET_LAST_ERROR: u32 = 0x82EE_1B68;
const SET_LAST_ERROR: u32 = 0x82EE_63B0;
const THREAD_ID: u32 = 0x82EE_25C8;
const THREAD_DATA: u32 = 0x82F5_7C70;
const THREAD_DATA_OR_NULL: u32 = 0x82F5_7BA0;
/// The runtime's fatal exit (`_amsg_exit`).
const FATAL: u32 = 0x82F5_1D20;
/// The table pointer every new thread data starts with at `+0x5C`.
const INITIAL_TABLE: u32 = 0x8205_31A0;
/// `_mtinit`'s callees and data ([`mtinit`], the CRT start-up).
const INIT_POINTERS: u32 = 0x82F5_1FD8;
const INIT_LOCKS: u32 = 0x82F5_C888;
const TLS_ALLOC: u32 = 0x82F9_CBB4;
const THREAD_NOTIFY: u32 = 0x82EE_76E0;
const NOTIFY_NODE: u32 = 0x8306_63F8;
/// The runtime's 36 locks, 8 bytes each: the critical section, its kind (1 = made at start-up).
const LOCKS: u32 = 0x82FB_59C0;

/// The current thread, or `None` when the control region has none to keep an error on.
fn thread(cpu: &Cpu, g: &Guest) -> Result<Option<u32>> {
    let pcr = cpu.r[13] as u32;
    if g.u32(pcr.wrapping_add(0x150))? != 0 {
        return Ok(None);
    }
    g.u32(pcr.wrapping_add(0x100)).map(Some)
}

/// `sub_82EE6248` (and its thunk `sub_82EE63B0`): SetLastError(r3).
pub(crate) fn set_last_error(cpu: &Cpu, g: &mut Guest) -> Result<()> {
    match thread(cpu, g)? {
        Some(thread) => g.set_u32(thread.wrapping_add(0x160), cpu.r[3] as u32),
        None => Ok(()),
    }
}

/// `sub_82EE6298` (and its thunk `sub_82EE1B68`): GetLastError(), 0 without a thread.
pub(crate) fn last_error(cpu: &mut Cpu, g: &Guest) -> Result<()> {
    cpu.r[3] = match thread(cpu, g)? {
        Some(thread) => u64::from(g.u32(thread.wrapping_add(0x160))?),
        None => 0,
    };
    Ok(())
}

/// `sub_82EE25C8`: GetCurrentThreadId().
pub(crate) fn thread_id(cpu: &mut Cpu, g: &Guest) -> Result<()> {
    let thread = g.u32((cpu.r[13] as u32).wrapping_add(0x100))?;
    cpu.r[3] = u64::from(g.u32(thread.wrapping_add(0x14C))?);
    Ok(())
}

/// `sub_82F57BA0`: the thread's runtime data (`_getptd_noexit`), or 0. Made on first use: the TLS
/// slot `[0x82FB5700]` holds 1 while 0xC4 zeroed bytes are taken from calloc, then the block (rand
/// seed 1, `+0x5C` the initial table, the thread id, -1). The last error is kept across.
pub(crate) fn thread_data_or_null(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let error = call(cpu, g, game, GET_LAST_ERROR, FRAME, &[])?;
    let index = u64::from(g.u32(TLS_INDEX)?);
    let data = match call(cpu, g, game, TLS_GET, FRAME, &[index])? {
        0 => make_thread_data(cpu, g, game, FRAME)?,
        1 => 0,
        data => data,
    };
    call(cpu, g, game, SET_LAST_ERROR, FRAME, &[error])?;
    cpu.r[3] = data;
    Ok(())
}

fn make_thread_data(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<u64> {
    let index = u64::from(g.u32(TLS_INDEX)?);
    if call(cpu, g, game, TLS_SET, frame, &[index, 1])? as u32 == 0 {
        return Ok(0);
    }
    let data = call(cpu, g, game, CALLOC, frame, &[1, 0xC4])?;
    let index = u64::from(g.u32(TLS_INDEX)?);
    if data == 0 {
        call(cpu, g, game, TLS_SET, frame, &[index, 0])?;
        return Ok(0);
    }
    if call(cpu, g, game, TLS_SET, frame, &[index, data])? as u32 == 0 {
        call(cpu, g, game, FREE, frame, &[data])?;
        return Ok(0);
    }
    let at = data as u32;
    g.set_u32(at.wrapping_add(0x14), 1)?;
    g.set_u32(at.wrapping_add(0x5C), INITIAL_TABLE)?;
    let id = call(cpu, g, game, THREAD_ID, frame, &[])?;
    g.set_u32(at, id as u32)?;
    g.set_u32(at.wrapping_add(4), u32::MAX)?;
    Ok(data)
}

/// `sub_82F57C70`: `_getptd`, the runtime's fatal exit (code 0x10) when there is none.
pub(crate) fn thread_data(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let data = call(cpu, g, game, THREAD_DATA_OR_NULL, FRAME, &[])?;
    if data == 0 {
        call(cpu, g, game, FATAL, FRAME, &[0x10])?;
    }
    cpu.r[3] = data;
    Ok(())
}

/// `sub_82F4EAF0`: `rand()`: the thread's seed (`+0x14`) times 0x343FD plus 0x269EC3, bits 16..30
/// of the new seed.
pub(crate) fn rand(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let data = call(cpu, g, game, THREAD_DATA, 0x60, &[])? as u32;
    let seed = g.u32(data.wrapping_add(0x14))?.wrapping_mul(0x343FD).wrapping_add(0x269EC3);
    g.set_u32(data.wrapping_add(0x14), seed)?;
    cpu.r[3] = u64::from((seed >> 16) & 0x7FFF);
    Ok(())
}

/// `sub_82F54200`: `_errno()`: the thread data's error slot (`+8`), or the static one (its `lis`
/// sign-extends: `0xFFFFFFFF82FB5520`).
pub(crate) fn errno(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let data = call(cpu, g, game, THREAD_DATA_OR_NULL, 0x60, &[])?;
    cpu.r[3] = if data as u32 == 0 { 0xFFFF_FFFF_82FB_5520 } else { data.wrapping_add(8) };
    Ok(())
}

/// `sub_82AE89B0(a, b)`: `strcmp` on signed chars: 1, 0 or -1 (the tail's `subfc`/`subfe` give -1
/// whenever the first difference is below, sign bits and all).
pub(crate) fn strcmp_signed(g: &Guest, mut a: u32, mut b: u32) -> Result<u64> {
    let mut x = g.u8(a)? as i8;
    while x != 0 && x == g.u8(b)? as i8 {
        a = a.wrapping_add(1);
        b = b.wrapping_add(1);
        x = g.u8(a)? as i8;
    }
    let y = g.u8(b)? as i8;
    Ok(if x > y { 1 } else if x == y { 0 } else { u64::MAX })
}

/// A lock-free queue's counted pointer: the node in the high word, the bumped count (31 bits) low.
fn counted(node: u32, old: u64) -> u64 {
    (u64::from(node) << 32) + (old.wrapping_add(1) & 0x7FFF_FFFF)
}

/// `sub_82F37BC0(queue, out)`: pop from the system's lock-free queue (counted pointers: free list
/// `+0`, tail `+8`, head `+0x10`; nodes: next `+0`, payload doubleword `+8`, reused as the free
/// link). An empty queue returns 0x102. A lagging tail is moved on first. The payload goes to `out`,
/// the old head node onto the free list, and with a waiter object (`+0x1C`) the count `+0x18` goes
/// up; at or below 0 the waiter is signalled (`sub_82F383A8(waiter, 1)`). Returns 0.
///
/// The guest runs on one thread here, so every `ldarx`/`stdcx.` pair succeeds on the value just
/// read and the retry loops collapse.
pub(crate) fn queue_pop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, queue: u32, out: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let (tail_at, head_at) = (queue.wrapping_add(8), queue.wrapping_add(0x10));
    let head_node = loop {
        let head = g.u64(head_at)?;
        let tail = g.u64(tail_at)?;
        let head_node = (head >> 32) as u32;
        let next = g.u32(head_node)?;
        if head_node == (tail >> 32) as u32 {
            if next == 0 {
                return Ok(0x102);
            }
            g.set_u64(tail_at, counted(next, tail))?;
            continue;
        }
        // shortcut: a head with no next while the tail differs only exists mid-push on another
        // thread; single-threaded it would spin forever, as the original would.
        if next == 0 {
            continue;
        }
        let payload = g.u64(next.wrapping_add(8))?;
        g.set_u64(head_at, counted(next, head))?;
        g.set_u64(out, payload)?;
        break head_node;
    };
    let free = g.u64(queue)?;
    g.set_u32(head_node.wrapping_add(8), (free >> 32) as u32)?;
    g.set_u64(queue, counted(head_node, free))?;
    let waiter = g.u32(queue.wrapping_add(0x1C))?;
    if waiter != 0 {
        let count = g.u32(queue.wrapping_add(0x18))?.wrapping_add(1);
        g.set_u32(queue.wrapping_add(0x18), count)?;
        if count as i32 <= 0 {
            let waiter = g.u32(queue.wrapping_add(0x1C))?;
            call(cpu, g, game, 0x82F3_83A8, FRAME, &[u64::from(waiter), 1])?;
        }
    }
    Ok(0)
}

/// `sub_82F38280(queue, out)`: one entry from a checked lock-free queue (`'LfQu'` at `+0x40`) as an
/// HRESULT. A missing or unchecked queue is `E_INVALIDARG`. With a wait block (`[+0x4C]`, flag 8)
/// the waiting pop `sub_82F37D78(queue, local, [+8], [+0x18], bit 5, [+0x10], bit 7)`, else
/// [`queue_pop`], into an 8-byte local (zeroed first). 0 stores the payload's high word to `out`
/// (when given); 0x102 is 0x80310002, other positive codes 0x8007xxxx, negative ones pass through.
pub(crate) fn queue_pop_checked(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, queue: u32, out: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(local, 0)?;
    g.set_u32(local.wrapping_add(4), 0)?;
    if queue == 0 || g.u32(queue.wrapping_add(0x40))? != 0x4C66_5175 {
        return Ok(0xFFFF_FFFF_8007_0057);
    }
    let wait = g.u32(queue.wrapping_add(0x4C))?;
    let flags = if wait != 0 { g.u32(wait)? } else { 0 };
    let result = if flags & 8 != 0 {
        let word = |g: &Guest, offset: u32| g.u32(wait.wrapping_add(offset)).map(u64::from);
        let args = [
            u64::from(queue),
            u64::from(local),
            word(g, 8)?,
            word(g, 0x18)?,
            u64::from((flags >> 5) & 1),
            word(g, 0x10)?,
            u64::from((flags >> 7) & 1),
        ];
        call(cpu, g, game, 0x82F3_7D78, FRAME, &args)?
    } else {
        call(cpu, g, game, 0x82F3_7BC0, FRAME, &[u64::from(queue), u64::from(local)])?
    };
    let code = result as u32;
    if code == 0 {
        if out != 0 {
            let word = g.u32(local)?;
            g.set_u32(out, word)?;
        }
        return Ok(0);
    }
    if code == 0x102 {
        return Ok(0xFFFF_FFFF_8031_0002);
    }
    if code as i32 > 0 {
        return Ok(0x8007_0000 | u64::from(code & 0xFFFF));
    }
    Ok(result)
}

/// `sub_82F55098(key, base, count, width, compare)`: the runtime's `bsearch`. A null base with a
/// count, a zero width or no compare function sets errno to 22 (`_errno()`), reports through
/// `_invalid_parameter(0, 0, 0, 0, 0)` and returns 0. Otherwise it halves `[base, base + (count -
/// 1) × width]` around `compare(key, element)` (signed low word) and returns the match or 0.
pub(crate) fn bsearch(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, key: u64, base: u32, count: u32, width: u32, compare: u32) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    const ERRNO: u32 = 0x82F5_4200;
    const INVALID_PARAMETER: u32 = 0x82F5_8630;
    let mut hi = count.wrapping_sub(1).wrapping_mul(width).wrapping_add(base);
    if (base == 0 && count != 0) || width == 0 || compare == 0 {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, 0x16)?;
        call(cpu, g, game, INVALID_PARAMETER, FRAME, &[0, 0, 0, 0, 0])?;
        return Ok(0);
    }
    let (mut lo, mut num) = (base, count);
    if lo > hi {
        return Ok(0);
    }
    loop {
        let half = num >> 1;
        if half == 0 {
            break;
        }
        let odd = num & 1 != 0;
        let mid = (if odd { half } else { half - 1 }).wrapping_mul(width).wrapping_add(lo);
        let order = call(cpu, g, game, compare, FRAME, &[key, u64::from(mid)])? as i32;
        if order == 0 {
            return Ok(u64::from(mid));
        }
        if order < 0 {
            hi = mid.wrapping_sub(width);
            num = if odd { half } else { half - 1 };
        } else {
            lo = mid.wrapping_add(width);
            num = half;
        }
        if lo > hi {
            return Ok(0);
        }
    }
    if num == 0 {
        return Ok(0);
    }
    let order = call(cpu, g, game, compare, FRAME, &[key, u64::from(lo)])? as u32;
    Ok(if order == 0 { u64::from(lo) } else { 0 })
}

// ------------------------------------------------------------------------------- printf

const ERRNO: u32 = 0x82F5_4200;
const INVALID_PARAMETER: u32 = 0x82F5_8630;
const FLSBUF: u32 = 0x82F5_9060;

/// `_invalid_parameter` after errno 22, as the runtime's validation does (`sub_82F54200` then
/// `sub_82F58630(0, 0, 0, 0, 0)`); `frame` is how far below `r1` the caller's frame sits.
pub(crate) fn invalid_argument(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<()> {
    let errno = call(cpu, g, game, ERRNO, frame, &[])? as u32;
    g.set_u32(errno, 0x16)?;
    call(cpu, g, game, INVALID_PARAMETER, frame, &[0, 0, 0, 0, 0]).map(drop)
}

/// `sub_82F59238(ch, stream, written)`: one character to a stream. A string stream (`_flag` 0x40)
/// without a base only counts it; otherwise `_cnt` drops and the byte goes to `_ptr` (advanced), or
/// through `_flsbuf` (`sub_82F59060`) once `_cnt` runs out. `*written` becomes -1 when that fails,
/// else counts one more. `base` is how far below `r1` the caller's frame sits (its own is 0x60).
pub(crate) fn write_char(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, ch: u64, stream: u32, written: u32, base: u32) -> Result<()> {
    if g.u32(stream.wrapping_add(0xC))? & 0x40 != 0 && g.u32(stream.wrapping_add(8))? == 0 {
        let count = g.u32(written)?.wrapping_add(1);
        return g.set_u32(written, count);
    }
    let left = g.u32(stream.wrapping_add(4))?.wrapping_sub(1);
    g.set_u32(stream.wrapping_add(4), left)?;
    let result = if (left as i32) < 0 {
        call(cpu, g, game, FLSBUF, base + 0x60, &[ch as u8 as i8 as i64 as u64, u64::from(stream)])? as u32
    } else {
        let at = g.u32(stream)?;
        g.set_u8(at, ch as u8)?;
        let next = g.u32(stream)?.wrapping_add(1);
        g.set_u32(stream, next)?;
        u32::from(ch as u8)
    };
    if result == u32::MAX {
        g.set_u32(written, u32::MAX)
    } else {
        let count = g.u32(written)?.wrapping_add(1);
        g.set_u32(written, count)
    }
}

/// `sub_82F592D0(text, len, stream, written)`: `len` bytes of `text` through [`write_char`]; one that
/// fails with errno 42 (EILSEQ) is followed by a '?', any other failure ends it. A string stream
/// without a base only adds `len` to `*written`. `base` as for [`write_char`] (its own frame 0x80).
pub(crate) fn write_string(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, text: u32, len: i32, stream: u32, written: u32, base: u32) -> Result<()> {
    if g.u32(stream.wrapping_add(0xC))? & 0x40 != 0 && g.u32(stream.wrapping_add(8))? == 0 {
        let count = g.u32(written)?.wrapping_add(len as u32);
        return g.set_u32(written, count);
    }
    let mut left = len;
    let mut at = text;
    while left > 0 {
        let ch = g.u8(at)?;
        at = at.wrapping_add(1);
        left -= 1;
        write_char(cpu, g, game, u64::from(ch), stream, written, base + 0x80)?;
        if g.u32(written)? == u32::MAX {
            let errno = call(cpu, g, game, ERRNO, base + 0x80, &[])? as u32;
            if g.u32(errno)? as i32 != 0x2A {
                return Ok(());
            }
            write_char(cpu, g, game, 0x3F, stream, written, base + 0x80)?;
        }
    }
    Ok(())
}

/// The next 8-byte argument slot of a `va_list`, advancing it.
fn next_slot(args: &mut u32) -> u32 {
    let slot = args.wrapping_add(7) & !7;
    *args = slot.wrapping_add(8);
    slot
}

/// `sub_82F59370(stream, format, locale, args)`: the runtime's `_output`, MSVC's printf state
/// machine (`__lookuptable` at `0x82052E90`: a character's class in the low nibble, the next state
/// for class × 8 + state in the high one). Its frame is reproduced where pointers into it escape or
/// later conversions can see it: the count at `+0x50` and the text length at `+0x54` (written
/// through by the writers and `wctomb_s`), the prefix at `+0x58`, the conversion buffer at `+0x90`
/// (integer digits run down from `+0x28F`), the float argument at `+0x80`, and the word at `+0x70`
/// that seeds the text pointer before any conversion sets it. Floats go through the runtime's
/// conversion table (`[0x82FB5B20]`, then `[0x82FB5B2C]` / `[0x82FB5B28]`), `%n` asks
/// `sub_82F4EA98`, a precision above 163 borrows a heap buffer (`sub_82F551B0`, freed after), and
/// the stdout/stderr streams go through `_vsnprintf` into the frame's `+0x290` and
/// `sub_82EE24E8` instead. Returns the count (-1 on a failed validation).
pub(crate) fn output(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, stream: u32, format: u32, args: u32) -> Result<u64> {
    const FRAME: u32 = 0x530;
    const LOOKUP: u32 = 0x8205_2E90;
    const LOCALE: u64 = 0x82FB_58B8;
    const CONVERT: u32 = 0x82FB_5B08;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let count_at = local(0x50);
    let length_at = local(0x54);
    if stream == 0 {
        invalid_argument(cpu, g, game, FRAME)?;
        return Ok(u64::MAX);
    }
    if g.u32(stream.wrapping_add(0xC))? & 0x40 == 0 {
        let fd = call(cpu, g, game, 0x82F5_A4B8, FRAME, &[u64::from(stream)])? as i32;
        let info = |g: &Guest| -> Result<u32> {
            Ok(if fd == -1 || fd == -2 {
                0x82FB_58F8
            } else {
                g.u32(0x830E_F8E0u32.wrapping_add(((fd >> 5) as u32).wrapping_mul(4)))?.wrapping_add((fd as u32 & 31) * 0x48)
            })
        };
        if g.u8(info(g)?.wrapping_add(0x28))? & 0xFE != 0 || g.u8(info(g)?.wrapping_add(0x28))? & 1 != 0 {
            invalid_argument(cpu, g, game, FRAME)?;
            return Ok(u64::MAX);
        }
    }
    if format == 0 {
        invalid_argument(cpu, g, game, FRAME)?;
        return Ok(u64::MAX);
    }
    let iob = call(cpu, g, game, 0x82F5_3EF0, FRAME, &[])? as u32;
    let debug = stream == iob.wrapping_add(0x20) || {
        let iob = call(cpu, g, game, 0x82F5_3EF0, FRAME, &[])? as u32;
        stream == iob.wrapping_add(0x40)
    };
    if debug {
        let text = local(0x290);
        let mut count = call(cpu, g, game, 0x82F4_FCE0, FRAME, &[u64::from(text), 0x200, u64::from(format), u64::from(args)])?;
        if count as u32 == u32::MAX {
            count = 0x1FF;
            g.set_u8(local(0x48F), 0)?;
        }
        call(cpu, g, game, 0x82EE_24E8, FRAME, &[u64::from(text)])?;
        return Ok(count);
    }
    let mut args = args;
    let mut at = format;
    let mut ch = g.u8(at)?;
    let mut count: u64 = 0;
    g.set_u32(count_at, 0)?;
    g.set_u32(length_at, 0)?;
    if ch == 0 {
        return Ok(0);
    }
    let seed = g.u32(local(0x70))?;
    let (mut flags, mut precision, mut capexp, mut text) = (0u32, 0u64, u64::from(seed), seed);
    let (mut fldwidth, mut prefixlen, mut no_output, mut hexadd) = (0i32, 0i32, 0i32, 0u32);
    let (mut state, mut wide, mut heap, mut radix) = (0u32, false, 0u64, 0u64);
    let mut textlen = 0i32;
    loop {
        if (count as u32 as i32) < 0 {
            return Ok(count);
        }
        let c = i32::from(ch as i8);
        let class = if (0x20..=0x78).contains(&c) { u32::from(g.u8(LOOKUP.wrapping_add(c as u32 - 0x20))?) & 0xF } else { 0 };
        state = (i32::from(g.u8(LOOKUP.wrapping_add((class * 8).wrapping_add(state)))? as i8) >> 4) as u32;
        let mut normal = state == 0;
        let mut convert = false;
        match state {
            1 => {
                flags = 0;
                precision = u64::MAX;
                capexp = 0;
                no_output = 0;
                fldwidth = 0;
                wide = false;
                prefixlen = 0;
            }
            2 => match c {
                0x20 => flags |= 2,
                0x23 => flags |= 0x80,
                0x2B => flags |= 1,
                0x2D => flags |= 4,
                0x30 => flags |= 8,
                _ => {}
            },
            3 => {
                if c == 0x2A {
                    let value = g.u32(next_slot(&mut args).wrapping_add(4))?;
                    fldwidth = value as i32;
                    if fldwidth < 0 {
                        flags |= 4;
                        fldwidth = fldwidth.wrapping_neg();
                    }
                } else {
                    fldwidth = fldwidth.wrapping_mul(10).wrapping_add(c).wrapping_sub(0x30);
                }
            }
            4 => precision = 0,
            5 => {
                if c == 0x2A {
                    precision = u64::from(g.u32(next_slot(&mut args).wrapping_add(4))?);
                    if (precision as i32) < 0 {
                        precision = u64::MAX;
                    }
                } else {
                    precision = precision.wrapping_mul(10).wrapping_add(c as i64 as u64).wrapping_sub(0x30);
                }
            }
            6 => match c {
                0x49 => {
                    let next = i32::from(g.u8(at.wrapping_add(1))? as i8);
                    if next == 0x36 && g.u8(at.wrapping_add(2))? == 0x34 {
                        at = at.wrapping_add(2);
                        flags |= 0x8000;
                    } else if next == 0x33 && g.u8(at.wrapping_add(2))? == 0x32 {
                        at = at.wrapping_add(2);
                        flags &= !0x8000;
                    } else if ![0x64, 0x69, 0x6F, 0x75, 0x78, 0x58].contains(&next) {
                        state = 0;
                        normal = true;
                    }
                }
                0x68 => flags |= 0x20,
                0x6C => {
                    if g.u8(at.wrapping_add(1))? == 0x6C {
                        at = at.wrapping_add(1);
                        flags |= 0x1000;
                    } else {
                        flags |= 0x10;
                    }
                }
                0x77 => flags |= 0x800,
                _ => {}
            },
            7 => convert = true,
            _ => {}
        }
        if normal {
            wide = false;
            let lead = call(cpu, g, game, 0x82F5_D798, FRAME, &[u64::from(ch), LOCALE])?;
            if lead as u32 != 0 {
                write_char(cpu, g, game, u64::from(ch), stream, count_at, FRAME)?;
                at = at.wrapping_add(1);
                ch = g.u8(at)?;
                if ch == 0 {
                    invalid_argument(cpu, g, game, FRAME)?;
                    return Ok(u64::MAX);
                }
            }
            write_char(cpu, g, game, u64::from(ch), stream, count_at, FRAME)?;
            count = u64::from(g.u32(count_at)?);
        }
        if convert {
            let mut kind = c;
            let mut int = false;
            let mut emit = true;
            if kind == 0x43 || kind == 0x53 {
                if flags & 0x830 == 0 {
                    flags |= 0x800;
                }
                kind += 0x20;
            }
            match kind {
                0x63 => {
                    let slot = next_slot(&mut args);
                    if flags & 0x810 != 0 {
                        let unit = g.u16(slot.wrapping_add(6))?;
                        let failed = call(cpu, g, game, 0x82F6_28C0, FRAME, &[u64::from(length_at), u64::from(local(0x90)), 0x200, u64::from(unit)])?;
                        if failed as u32 != 0 {
                            no_output = 1;
                        }
                    } else {
                        let value = g.u32(slot.wrapping_add(4))?;
                        g.set_u32(length_at, 1)?;
                        g.set_u8(local(0x90), value as u8)?;
                    }
                    textlen = g.u32(length_at)? as i32;
                    text = local(0x90);
                }
                0x5A => {
                    let string = g.u32(next_slot(&mut args).wrapping_add(4))?;
                    let body = if string != 0 { g.u32(string.wrapping_add(4))? } else { 0 };
                    if body == 0 {
                        text = g.u32(0x8205_2E84)?;
                        let mut end = text;
                        while g.u8(end)? != 0 {
                            end = end.wrapping_add(1);
                        }
                        textlen = end.wrapping_sub(text) as i32;
                    } else {
                        text = body;
                        let length = i32::from(g.u16(string)? as i16);
                        if flags & 0x800 != 0 {
                            wide = true;
                            textlen = length / 2;
                        } else {
                            wide = false;
                            textlen = length;
                        }
                    }
                    g.set_u32(length_at, textlen as u32)?;
                }
                0x73 => {
                    let mut most = if precision as i32 == -1 { 0x7FFF_FFFF } else { precision as i32 };
                    let slot = next_slot(&mut args);
                    text = g.u32(slot.wrapping_add(4))?;
                    if flags & 0x810 != 0 {
                        if text == 0 {
                            text = g.u32(0x8205_2E88)?;
                        }
                        wide = true;
                        let mut end = text;
                        while most != 0 {
                            let unit = g.u16(end)?;
                            most = most.wrapping_sub(1);
                            if unit == 0 {
                                break;
                            }
                            end = end.wrapping_add(2);
                        }
                        textlen = (end.wrapping_sub(text) as i32) >> 1;
                    } else {
                        if text == 0 {
                            text = g.u32(0x8205_2E84)?;
                        }
                        let mut end = text;
                        while most != 0 {
                            let byte = g.u8(end)?;
                            most = most.wrapping_sub(1);
                            if byte == 0 {
                                break;
                            }
                            end = end.wrapping_add(1);
                        }
                        textlen = end.wrapping_sub(text) as i32;
                    }
                    g.set_u32(length_at, textlen as u32)?;
                }
                0x6E => {
                    let target = g.u32(next_slot(&mut args).wrapping_add(4))?;
                    if call(cpu, g, game, 0x82F4_EA98, FRAME, &[])? as u32 == 0 {
                        invalid_argument(cpu, g, game, FRAME)?;
                        return Ok(u64::MAX);
                    }
                    if flags & 0x20 != 0 {
                        g.set_u16(target, count as u16)?;
                    } else {
                        g.set_u32(target, count as u32)?;
                    }
                    no_output = 1;
                    emit = false;
                }
                0x41 | 0x45 | 0x47 | 0x61 | 0x65 | 0x66 | 0x67 => {
                    let mut letter = kind;
                    if kind < 0x60 {
                        letter = i32::from((kind + 0x20) as u8 as i8);
                        capexp = 1;
                    }
                    flags |= 0x40;
                    let (mut buffer, mut size) = (local(0x90), 0x200u64);
                    if (precision as i32) < 0 {
                        precision = 6;
                    } else if precision as i32 == 0 {
                        if letter == 0x67 {
                            precision = 1;
                        }
                    } else {
                        if precision as i32 > 0x200 {
                            precision = 0x200;
                        }
                        if precision as i32 > 0xA3 {
                            let want = precision.wrapping_add(0x15D);
                            heap = call(cpu, g, game, 0x82F5_51B0, FRAME, &[want])?;
                            if heap != 0 {
                                buffer = heap as u32;
                                size = want;
                            } else {
                                precision = 0xA3;
                            }
                        }
                    }
                    let slot = next_slot(&mut args);
                    let bits = g.u64(slot)?;
                    g.set_u64(local(0x80), bits)?;
                    let converter = g.u32(CONVERT.wrapping_add(0x18))?;
                    let letter64 = letter as i64 as u64;
                    call(cpu, g, game, converter, FRAME, &[u64::from(local(0x80)), u64::from(buffer), size, letter64, precision, capexp, LOCALE])?;
                    let alternate = flags & 0x80 != 0;
                    if alternate && precision as i32 == 0 {
                        let force_point = g.u32(CONVERT.wrapping_add(0x24))?;
                        call(cpu, g, game, force_point, FRAME, &[u64::from(buffer), LOCALE])?;
                    }
                    if letter == 0x67 && !alternate {
                        let crop = g.u32(CONVERT.wrapping_add(0x20))?;
                        call(cpu, g, game, crop, FRAME, &[u64::from(buffer), LOCALE])?;
                    }
                    if g.u8(buffer)? == 0x2D {
                        flags |= 0x100;
                        buffer = buffer.wrapping_add(1);
                    }
                    text = buffer;
                    let mut end = text;
                    while g.u8(end)? != 0 {
                        end = end.wrapping_add(1);
                    }
                    textlen = end.wrapping_sub(text) as i32;
                    g.set_u32(length_at, textlen as u32)?;
                }
                0x64 | 0x69 => {
                    flags |= 0x40;
                    radix = 10;
                    int = true;
                }
                0x75 => {
                    radix = 10;
                    int = true;
                }
                0x70 | 0x58 | 0x78 => {
                    if kind == 0x70 {
                        precision = 8;
                    }
                    hexadd = if kind == 0x78 { 0x27 } else { 7 };
                    radix = 16;
                    if flags & 0x80 != 0 {
                        g.set_u8(local(0x59), (hexadd + 0x51) as u8)?;
                        g.set_u8(local(0x58), 0x30)?;
                        prefixlen = 2;
                    }
                    int = true;
                }
                0x6F => {
                    radix = 8;
                    if flags & 0x80 != 0 {
                        flags |= 0x200;
                    }
                    int = true;
                }
                _ => {}
            }
            if int {
                let slot = next_slot(&mut args);
                let mut number = if flags & 0x9000 != 0 {
                    g.u64(slot)?
                } else if flags & 0x20 != 0 {
                    let word = g.u32(slot.wrapping_add(4))?;
                    if flags & 0x40 != 0 { word as u16 as i16 as i64 as u64 } else { u64::from(word as u16) }
                } else if flags & 0x40 != 0 {
                    g.u32(slot.wrapping_add(4))? as i32 as i64 as u64
                } else {
                    u64::from(g.u32(slot.wrapping_add(4))?)
                };
                if flags & 0x40 != 0 && (number as i64) < 0 {
                    number = number.wrapping_neg();
                    flags |= 0x100;
                }
                if flags & 0x9000 == 0 {
                    number &= 0xFFFF_FFFF;
                }
                if (precision as i32) < 0 {
                    precision = 1;
                } else {
                    flags &= !8;
                    if precision as i32 > 0x200 {
                        precision = 0x200;
                    }
                }
                if number == 0 {
                    prefixlen = 0;
                }
                let end = local(0x28F);
                let mut digit_at = end;
                loop {
                    let more = precision as i32 > 0;
                    precision = precision.wrapping_sub(1);
                    if !more && number == 0 {
                        break;
                    }
                    let digit = number % radix;
                    number /= radix;
                    let mut byte = (digit as u32).wrapping_add(0x30);
                    if byte as i32 > 0x39 {
                        byte = byte.wrapping_add(hexadd);
                    }
                    g.set_u8(digit_at, byte as u8)?;
                    digit_at = digit_at.wrapping_sub(1);
                }
                textlen = end.wrapping_sub(digit_at) as i32;
                text = digit_at.wrapping_add(1);
                g.set_u32(length_at, textlen as u32)?;
                if flags & 0x200 != 0 && (textlen == 0 || g.u8(text)? != 0x30) {
                    text = text.wrapping_sub(1);
                    g.set_u8(text, 0x30)?;
                    textlen += 1;
                    g.set_u32(length_at, textlen as u32)?;
                }
            }
            if emit && no_output == 0 {
                if flags & 0x40 != 0 {
                    let sign = if flags & 0x100 != 0 {
                        Some(0x2D)
                    } else if flags & 1 != 0 {
                        Some(0x2B)
                    } else if flags & 2 != 0 {
                        Some(0x20)
                    } else {
                        None
                    };
                    if let Some(sign) = sign {
                        g.set_u8(local(0x58), sign)?;
                        prefixlen = 1;
                    }
                }
                let padding = fldwidth.wrapping_sub(textlen).wrapping_sub(prefixlen);
                let pad = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, byte: u64, track: bool, count: &mut u64| -> Result<()> {
                    let mut left = padding;
                    while left > 0 {
                        left -= 1;
                        write_char(cpu, g, game, byte, stream, count_at, FRAME)?;
                        let now = g.u32(count_at)?;
                        if track {
                            *count = u64::from(now);
                        }
                        if now == u32::MAX {
                            break;
                        }
                    }
                    Ok(())
                };
                if flags & 0xC == 0 {
                    pad(cpu, g, game, 0x20, false, &mut count)?;
                }
                write_string(cpu, g, game, local(0x58), prefixlen, stream, count_at, FRAME)?;
                if flags & 8 != 0 && flags & 4 == 0 {
                    pad(cpu, g, game, 0x30, false, &mut count)?;
                }
                let length = g.u32(length_at)? as i32;
                let mut failed = false;
                if wide && length > 0 {
                    let mut unit_at = text;
                    let mut left = length;
                    loop {
                        let unit = g.u16(unit_at)?;
                        unit_at = unit_at.wrapping_add(2);
                        left -= 1;
                        let result = call(cpu, g, game, 0x82F6_28C0, FRAME, &[u64::from(local(0x70)), u64::from(local(0x74)), 6, u64::from(unit)])?;
                        let made = g.u32(local(0x70))?;
                        if result as u32 != 0 || made == 0 {
                            failed = true;
                            break;
                        }
                        write_string(cpu, g, game, local(0x74), made as i32, stream, count_at, FRAME)?;
                        if left == 0 {
                            break;
                        }
                    }
                } else {
                    write_string(cpu, g, game, text, length, stream, count_at, FRAME)?;
                }
                if failed {
                    count = u64::MAX;
                    g.set_u32(count_at, u32::MAX)?;
                } else {
                    count = u64::from(g.u32(count_at)?);
                }
                if (count as u32 as i32) >= 0 && flags & 4 != 0 {
                    pad(cpu, g, game, 0x20, true, &mut count)?;
                }
            }
            if heap as u32 != 0 {
                call(cpu, g, game, 0x82F5_36E8, FRAME, &[heap])?;
                heap = 0;
            }
        }
        at = at.wrapping_add(1);
        ch = g.u8(at)?;
        if ch == 0 {
            return Ok(count);
        }
        textlen = g.u32(length_at)? as i32;
    }
}

/// `sub_82F4DD20(buffer, format, ...)`: the runtime's `sprintf`. The variable arguments are homed in
/// the caller's `+0x20` on; a null buffer or format sets errno 22, reports and returns -1. Otherwise
/// [`output`] writes through a string stream in the frame at `+0x60` (`_ptr` and `_base` the buffer,
/// `_cnt` 0x7FFFFFFF, `_flag` 0x42) and the text is terminated (through `_flsbuf` if the count ran
/// out). Returns what [`output`] returned.
pub(crate) fn sprintf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let regs = cpu.r;
    let caller = regs[1] as u32;
    let stream = caller.wrapping_sub(FRAME).wrapping_add(0x60);
    for (slot, reg) in (0u32..).zip(5..=10) {
        g.set_u64(caller.wrapping_add(0x20 + 8 * slot), regs[reg])?;
    }
    let (buffer, format) = (regs[3] as u32, regs[4] as u32);
    if format == 0 || buffer == 0 {
        invalid_argument(cpu, g, game, FRAME)?;
        return Ok(u64::MAX);
    }
    for (offset, word) in [(8, buffer), (0, buffer), (0xC, 0x42), (4, 0x7FFF_FFFF)] {
        g.set_u32(stream.wrapping_add(offset), word)?;
    }
    let args = caller.wrapping_add(0x20);
    let count = call(cpu, g, game, 0x82F5_9370, FRAME, &[u64::from(stream), regs[4], 0, u64::from(args)])?;
    let left = g.u32(stream.wrapping_add(4))?.wrapping_sub(1);
    g.set_u32(stream.wrapping_add(4), left)?;
    if (left as i32) < 0 {
        call(cpu, g, game, FLSBUF, FRAME, &[0, u64::from(stream)])?;
    } else {
        let end = g.u32(stream)?;
        g.set_u8(end, 0)?;
    }
    Ok(count)
}

/// `sub_82F54238`: `__doserrno()`: the thread data's slot `+0xC`, or the static one (its `lis`
/// sign-extends: `0xFFFFFFFF82FB5524`).
pub(crate) fn doserrno(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let data = call(cpu, g, game, THREAD_DATA_OR_NULL, 0x60, &[])?;
    cpu.r[3] = if data as u32 == 0 { 0xFFFF_FFFF_82FB_5524 } else { data.wrapping_add(0xC) };
    Ok(())
}

/// `sub_82F5C978(n)`: `_unlock(n)`: leave the runtime's lock `n` (`[0x82FB59C0 + 8n]`, a tail call
/// into `RtlLeaveCriticalSection`).
pub(crate) fn unlock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, n: u32) -> Result<()> {
    let lock = g.u32(0x82FB_59C0u32.wrapping_add(n << 3))?;
    call(cpu, g, game, 0x82F9_CB54, 0, &[u64::from(lock)]).map(drop)
}

/// `sub_82F4D978(x)`: -1 (all 64 bits) when `sub_82F4D870(x)` gives 0, else 0.
pub(crate) fn failed_to_minus_one(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, x: u64) -> Result<u64> {
    Ok(if call(cpu, g, game, 0x82F4_D870, 0x60, &[x])? as u32 != 0 { 0 } else { u64::MAX })
}

/// `sub_82F54190(error)`: the C errno for an OS error: the 45 (error, errno) pairs at `0x82FB53B8`,
/// then EACCES (13) for 0x13..=0x24, ENOEXEC (8) for 0xBC..=0xCA, else EINVAL (22).
pub(crate) fn errno_from_oserr(g: &Guest, error: u32) -> Result<u64> {
    for i in 0..0x2Du32 {
        let pair = 0x82FB_53B8 + 8 * i;
        if g.u32(pair)? == error {
            return Ok(u64::from(g.u32(pair + 4)?));
        }
    }
    Ok(match error {
        0x13..=0x24 => 0xD,
        0xBC..=0xCA => 8,
        _ => 0x16,
    })
}

/// `sub_82F54270(error)`: `_dosmaperr`: `_doserrno` (the thread data's `+0xC`, or the static
/// `0x82FB5524`) = `error`, then `errno` (`+8`, or the static `0x82FB5520`) = its C errno
/// (`sub_82F54190`), which stays in r3.
pub(crate) fn dosmaperr(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, error: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let data = call(cpu, g, game, THREAD_DATA_OR_NULL, FRAME, &[])? as u32;
    let doserrno = if data == 0 { 0x82FB_5524 } else { data.wrapping_add(0xC) };
    g.set_u32(doserrno, error as u32)?;
    let data = call(cpu, g, game, THREAD_DATA_OR_NULL, FRAME, &[])? as u32;
    let errno = if data == 0 { 0x82FB_5520 } else { data.wrapping_add(8) };
    let mapped = call(cpu, g, game, 0x82F5_4190, FRAME, &[error])?;
    g.set_u32(errno, mapped as u32)
}

/// Part of `sub_82F37480` and `sub_82F37748`: pop a node off the queue's free list `[queue]`; 0
/// when empty (counted pointers as in [`queue_pop`]).
fn queue_pop_free(g: &mut Guest, queue: u32) -> Result<u32> {
    loop {
        let head = g.u64(queue)?;
        let node = (head >> 32) as u32;
        if node == 0 {
            return Ok(0);
        }
        let next = g.u32(node.wrapping_add(8))?;
        if g.u64(queue)? == head {
            g.set_u64(queue, counted(next, head))?;
            return Ok(node);
        }
    }
}

/// Part of `sub_82F37480` and `sub_82F37748`: `node` takes `value` at `+8`, `+0` = 0 and its tag
/// `+4` bumped, and is linked after the tail `[queue+8]` (a lagging tail is moved on first), the
/// tail then swung to it; with an event `[queue+0x24]` and a positive waiter count `+0x20`,
/// `sub_82F383A8(event, 1)` signals it.
fn queue_link(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, queue: u32, node: u32, value: u64, frame: u32) -> Result<()> {
    g.set_u64(node.wrapping_add(8), value)?;
    g.set_u32(node, 0)?;
    let tag = g.u32(node.wrapping_add(4))?;
    g.set_u32(node.wrapping_add(4), (tag & 0x7FFF_FFFF).wrapping_add(1))?;
    let tail_at = queue.wrapping_add(8);
    loop {
        let tail = g.u64(tail_at)?;
        let last = (tail >> 32) as u32;
        let link = g.u64(last)?;
        if g.u64(tail_at)? != tail {
            continue;
        }
        let next = (link >> 32) as u32;
        if next != 0 {
            if g.u64(tail_at)? == tail {
                g.set_u64(tail_at, counted(next, tail))?;
            }
            continue;
        }
        if g.u64(last)? != link {
            continue;
        }
        g.set_u64(last, counted(node, link))?;
        if g.u64(tail_at)? == tail {
            g.set_u64(tail_at, counted(node, tail))?;
        }
        break;
    }
    let event = g.u32(queue.wrapping_add(0x24))?;
    if event != 0 && g.u32(queue.wrapping_add(0x20))? as i32 > 0 {
        call(cpu, g, game, 0x82F3_83A8, frame, &[u64::from(event), 1])?;
    }
    Ok(())
}

/// Part of `sub_82F37480` and `sub_82F37748`: a fresh node for an empty free list,
/// `sub_82F36A58(queue)` when `[queue+0x34]` is set, else 0.
fn queue_grow(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, queue: u64, frame: u32) -> Result<u32> {
    if g.u32((queue as u32).wrapping_add(0x34))? as i32 == 0 {
        return Ok(0);
    }
    Ok(call(cpu, g, game, 0x82F3_6A58, frame, &[queue])? as u32)
}

/// `sub_82F37480(queue, value)`: push `value` onto the lock-free queue. A node comes off the free
/// list ([`queue_pop_free`]; with a waiter object `+0x1C`, the budget `+0x18` is taken first and
/// given back on failure) or from [`queue_grow`]; none returns 0. The node is linked
/// ([`queue_link`]). Returns 1.
pub(crate) fn queue_push(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (this_raw, value) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let node = if g.u32(this.wrapping_add(0x1C))? == 0 {
        match queue_pop_free(g, this)? {
            0 => queue_grow(cpu, g, game, this_raw, FRAME)?,
            node => node,
        }
    } else {
        let budget = this.wrapping_add(0x18);
        let left = g.u32(budget)?.wrapping_sub(1);
        g.set_u32(budget, left)?;
        let mut node = if (left as i32) < 0 { 0 } else { queue_pop_free(g, this)? };
        if node == 0 {
            node = queue_grow(cpu, g, game, this_raw, FRAME)?;
            if node == 0 {
                let left = g.u32(budget)?.wrapping_add(1);
                g.set_u32(budget, left)?;
            }
        }
        node
    };
    if node == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    queue_link(cpu, g, game, this, node, value, FRAME)?;
    cpu.r[3] = 1;
    Ok(())
}

/// Part of `sub_82F37748` and `sub_82F37D78`: one wait on `handle`: `wait(context, handle, timeout,
/// extra)` when given, else `sub_82F38400(handle, timeout, extra)`, or 0x102 at once with neither a
/// wait nor a timeout.
fn queue_wait(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u32, (context, wait, timeout, extra): (u64, u64, u64, u64), frame: u32) -> Result<u64> {
    if wait as u32 != 0 {
        return call(cpu, g, game, wait as u32, frame, &[context, u64::from(handle), timeout, extra]);
    }
    if timeout as u32 == 0 {
        return Ok(0x102);
    }
    call(cpu, g, game, 0x82F3_8400, frame, &[u64::from(handle), timeout, extra])
}

/// `sub_82F37748(queue, value, context, wait, spin, timeout, extra)`: push `value` like
/// [`queue_push`], returning 0 once linked. Out of nodes without a waiter object `+0x1C`: 0x102.
/// With one, after the budget and [`queue_grow`], a set `spin` retries the free list (the original
/// spins up to 1000 times with backoff; nothing else runs meanwhile, so one try decides), then it
/// waits ([`queue_wait`] on `[+0x1C]`): a nonzero result gives the budget back and is returned; zero
/// retries the free list and waits again.
pub(crate) fn queue_push_wait(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let (this_raw, value, context, wait, spin, timeout, extra) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7] as u32, cpu.r[8], cpu.r[9]);
    let this = this_raw as u32;
    let node = if g.u32(this.wrapping_add(0x1C))? == 0 {
        let node = match queue_pop_free(g, this)? {
            0 => queue_grow(cpu, g, game, this_raw, FRAME)?,
            node => node,
        };
        if node == 0 {
            cpu.r[3] = 0x102;
            return Ok(());
        }
        node
    } else {
        let budget = this.wrapping_add(0x18);
        let left = g.u32(budget)?.wrapping_sub(1);
        g.set_u32(budget, left)?;
        let mut node = if (left as i32) < 0 { 0 } else { queue_pop_free(g, this)? };
        if node == 0 {
            node = queue_grow(cpu, g, game, this_raw, FRAME)?;
        }
        if node == 0 && spin as i32 != 0 {
            node = queue_pop_free(g, this)?;
        }
        while node == 0 {
            let handle = g.u32(this.wrapping_add(0x1C))?;
            let status = queue_wait(cpu, g, game, handle, (context, wait, timeout, extra), FRAME)?;
            if status as u32 != 0 {
                let left = g.u32(budget)?.wrapping_add(1);
                g.set_u32(budget, left)?;
                cpu.r[3] = status;
                return Ok(());
            }
            node = queue_pop_free(g, this)?;
        }
        node
    };
    queue_link(cpu, g, game, this, node, value, FRAME)?;
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_82F37D78(queue, out, context, wait, spin, timeout, extra)`: a [`queue_pop`] that waits.
/// Without a waiter object `[+0x24]` it is one pop. Otherwise an empty queue (0x102), counted as a
/// waiter (`+0x20`) meanwhile, waits ([`queue_wait`] on `[+0x24]`) and pops again until a pop gives
/// something other than 0x102 or a wait fails; that result is returned. The original first re-pops
/// up to 1000 times when `spin` is set; an empty pop writes nothing and nothing else runs, so those
/// retries cannot succeed here.
pub(crate) fn queue_pop_wait(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (queue_raw, out, context, wait, timeout, extra) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[8], cpu.r[9]);
    let queue = queue_raw as u32;
    let pop = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game| call(cpu, g, game, 0x82F3_7BC0, FRAME, &[queue_raw, out]);
    let waiter = g.u32(queue.wrapping_add(0x24))?;
    let mut status = pop(cpu, g, game)?;
    if waiter == 0 || status as u32 != 0x102 {
        cpu.r[3] = status;
        return Ok(());
    }
    let waiters = queue.wrapping_add(0x20);
    let count = g.u32(waiters)?.wrapping_add(1);
    g.set_u32(waiters, count)?;
    status = pop(cpu, g, game)?;
    while status as u32 == 0x102 {
        let handle = g.u32(queue.wrapping_add(0x24))?;
        let result = queue_wait(cpu, g, game, handle, (context, wait, timeout, extra), FRAME)?;
        if result as u32 != 0 {
            status = result;
            break;
        }
        status = pop(cpu, g, game)?;
    }
    let count = g.u32(waiters)?.wrapping_sub(1);
    g.set_u32(waiters, count)?;
    cpu.r[3] = status;
    Ok(())
}

/// `sub_82F37F48(queue, position)`: one push onto a checked lock-free queue (`'LfQu'` at `+0x40`)
/// as an HRESULT; the counterpart of [`queue_pop_checked`]. A missing or unchecked queue is
/// `E_INVALIDARG`. The value is `position << 32`. With a wait block (`[+0x4C]`, flag 4) the waiting
/// push `sub_82F37748(queue, value, [+4], [+0x14], bit 4, [+0xC], bit 6)`: 0 is 0, 0x102 is
/// 0x80310001, other positive codes 0x8007xxxx, negative ones pass through. Else
/// `sub_82F37480(queue, value)`: nonzero is 0, zero 0x80310001.
pub(crate) fn queue_push_checked(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const FULL: u64 = 0xFFFF_FFFF_8031_0001;
    let (queue_raw, position) = (cpu.r[3], cpu.r[4]);
    let queue = queue_raw as u32;
    let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(local.wrapping_add(4), 0)?;
    g.set_u32(local, position as u32)?;
    if queue == 0 || g.u32(queue.wrapping_add(0x40))? != 0x4C66_5175 {
        cpu.r[3] = 0xFFFF_FFFF_8007_0057;
        return Ok(());
    }
    let value = u64::from(position as u32) << 32;
    let block = g.u32(queue.wrapping_add(0x4C))?;
    let flags = if block != 0 { g.u32(block)? } else { 0 };
    if block == 0 || flags & 4 == 0 {
        let pushed = call(cpu, g, game, 0x82F3_7480, FRAME, &[queue_raw, value])?;
        cpu.r[3] = if pushed as u32 != 0 { 0 } else { FULL };
        return Ok(());
    }
    let word = |g: &Guest, offset: u32| g.u32(block.wrapping_add(offset)).map(u64::from);
    let args = [queue_raw, value, word(g, 4)?, word(g, 0x14)?, u64::from((flags >> 4) & 1), word(g, 0xC)?, u64::from((flags >> 6) & 1)];
    let status = call(cpu, g, game, 0x82F3_7748, FRAME, &args)?;
    cpu.r[3] = match status as u32 {
        0 => 0,
        0x102 => FULL,
        code if code as i32 > 0 => 0x8007_0000 | u64::from(code & 0xFFFF),
        _ => status,
    };
    Ok(())
}

/// `sub_82F36A58(queue)`: grow the queue's node pool by `[+0x30]` nodes of 16 bytes (at most the
/// allowance `+0x34` when that is not negative, which is reduced; an allowance of 0 returns 0).
/// `sub_82F36888([+0x48], +0x28, bytes, +0x3C)` allocates them (none zeroes the allowance and
/// returns 0); `+0x38` counts them, all but the first go onto the free list, and with a waiter
/// object `[+0x1C]` the budget `+0x18` grows by the batch: when it was below -1,
/// `sub_82F383A8(object, min(-old - 1, batch - 1))` wakes waiters. Returns the first node.
pub(crate) fn queue_grow_pool(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    let mut batch = g.u32(this.wrapping_add(0x30))?;
    let allowance_at = this.wrapping_add(0x34);
    let allowance = g.u32(allowance_at)?;
    if allowance as i32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    if allowance as i32 > 0 {
        if batch as i32 > allowance as i32 {
            batch = allowance;
        }
        g.set_u32(allowance_at, allowance.wrapping_sub(batch))?;
    }
    let bytes = batch << 4;
    let heap = g.u32(this.wrapping_add(0x48))?;
    let args = [u64::from(heap), u64::from(this.wrapping_add(0x28)), u64::from(bytes), u64::from(this.wrapping_add(0x3C))];
    let block = call(cpu, g, game, 0x82F3_6888, FRAME, &args)?;
    if block as u32 == 0 {
        g.set_u32(allowance_at, 0)?;
        cpu.r[3] = block;
        return Ok(());
    }
    let count_at = this.wrapping_add(0x38);
    let count = g.u32(count_at)?.wrapping_add(batch);
    g.set_u32(count_at, count)?;
    let rest = u64::from(batch).wrapping_sub(1);
    let mut node = block.wrapping_add(u64::from(bytes));
    for _ in 0..rest as u32 {
        node = node.wrapping_sub(0x10);
        loop {
            let head = g.u64(this)?;
            g.set_u32((node as u32).wrapping_add(8), (head >> 32) as u32)?;
            if g.u64(this)? == head {
                g.set_u64(this, counted(node as u32, head))?;
                break;
            }
        }
    }
    let first = node.wrapping_sub(0x10);
    if g.u32(this.wrapping_add(0x1C))? != 0 {
        let budget = this.wrapping_add(0x18);
        let old = g.u32(budget)?;
        g.set_u32(budget, old.wrapping_add(batch))?;
        if (old as i32) < -1 && rest as u32 as i32 > 0 {
            let waiting = !u64::from(old);
            let wake = if waiting as u32 as i32 > rest as u32 as i32 { rest } else { waiting };
            let object = g.u32(this.wrapping_add(0x1C))?;
            call(cpu, g, game, 0x82F3_83A8, FRAME, &[u64::from(object), wake])?;
        }
    }
    cpu.r[3] = first;
    Ok(())
}

/// `sub_82F36888(heap, list, bytes, tracker)`: an `sub_82F367C8` block of `bytes` plus an 8-byte
/// trailer `{next, raw}` linking it onto the counted block list `[list]` (for freeing later).
/// Returns the block, or 0 for a size ≤ 0, an overflow or a failed allocation.
pub(crate) fn queue_alloc_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (heap, list, bytes_raw, tracker) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5], cpu.r[6]);
    let bytes = bytes_raw as u32 as i32;
    let total = bytes_raw.wrapping_add(8);
    if bytes <= 0 || total as u32 == 0 || (total as u32 as i32) < bytes {
        cpu.r[3] = 0;
        return Ok(());
    }
    let raw_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let block = call(cpu, g, game, 0x82F3_67C8, FRAME, &[heap, u64::from(raw_at), total, tracker])?;
    if block as u32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let raw = g.u32(raw_at)?;
    let trailer = block.wrapping_add(bytes_raw) as u32;
    g.set_u32(trailer.wrapping_add(4), raw)?;
    loop {
        let head = g.u64(list)?;
        g.set_u32(trailer, (head >> 32) as u32)?;
        if g.u64(list)? == head {
            g.set_u64(list, counted(trailer, head))?;
            break;
        }
    }
    cpu.r[3] = block;
    Ok(())
}

/// `sub_82F367C8(heap, out, size, tracker)`: an aligned `sub_82F36648` block. Sizes up to 0x40
/// align to their next power of two, bigger ones to 0x80, unless the heap's own alignment `[heap]`
/// (8 without a heap) already covers it. `out` takes the raw block; returns it rounded up (0, with
/// `out` = 0, for a size ≤ 0).
pub(crate) fn aligned_alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (heap, out, size_raw, tracker) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5], cpu.r[6]);
    let size = size_raw as u32;
    let fail = |cpu: &mut Cpu, g: &mut Guest| -> Result<()> {
        g.set_u32(out, 0)?;
        cpu.r[3] = 0;
        Ok(())
    };
    if size as i32 <= 0 {
        return fail(cpu, g);
    }
    let mut align = 0x80u32;
    if size <= 0x40 {
        let mut half = 0x40u32;
        loop {
            align = half;
            half >>= 1;
            if size > half {
                break;
            }
        }
    }
    let natural = if heap as u32 != 0 { g.u32(heap as u32)? } else { 8 };
    if align <= natural {
        align = 1;
    }
    let total = u64::from(align).wrapping_add(size_raw);
    if total as u32 as i32 <= 1 || align as i32 <= 0 {
        return fail(cpu, g);
    }
    let raw = call(cpu, g, game, 0x82F3_6648, FRAME, &[heap, total.wrapping_sub(1), tracker])?;
    g.set_u32(out, raw as u32)?;
    let align = u64::from(align);
    cpu.r[3] = (align.wrapping_sub(raw) & align.wrapping_sub(1)).wrapping_add(raw);
    Ok(())
}

/// `sub_82F36648(heap, size, tracker)`: allocate `size` bytes (0 for a size ≤ 0): from `heap`'s
/// function `[+8]` with its context `[+4]`, or without a heap from the process heap
/// (`sub_82EE4688(sub_82EE5B28(), 0, size)`). A tracker word grows by `size` (with a heap, even on
/// failure) or by the block's real size `sub_82EE3900(process heap, 0, block)` when positive.
pub(crate) fn heap_alloc_tracked(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (heap, size, tracker) = (cpu.r[3] as u32, cpu.r[4], cpu.r[5] as u32);
    if size as u32 as i32 <= 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let add = |g: &mut Guest, amount: u32| -> Result<()> {
        let total = g.u32(tracker)?.wrapping_add(amount);
        g.set_u32(tracker, total)
    };
    if heap != 0 {
        let function = g.u32(heap.wrapping_add(8))?;
        let context = g.u32(heap.wrapping_add(4))?;
        let block = call(cpu, g, game, function, FRAME, &[u64::from(context), size])?;
        if tracker != 0 {
            add(g, size as u32)?;
        }
        cpu.r[3] = block;
        return Ok(());
    }
    let process = call(cpu, g, game, 0x82EE_5B28, FRAME, &[])?;
    let block = call(cpu, g, game, 0x82EE_4688, FRAME, &[process, 0, size])?;
    if block as u32 != 0 && tracker != 0 {
        let real = call(cpu, g, game, 0x82EE_3900, FRAME, &[process, 0, block])?;
        if real as u32 as i32 > 0 {
            add(g, real as u32)?;
        }
    }
    cpu.r[3] = block;
    Ok(())
}

/// `sub_82F383A8(semaphore, count)`: `sub_82EE2670(semaphore, count, 0)`; 0 on success, else the
/// last error (`sub_82EE1B68`) as an HRESULT (positive codes 0x8007xxxx, others as they are).
pub(crate) fn release_semaphore(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (handle, count) = (cpu.r[3], cpu.r[4]);
    if call(cpu, g, game, 0x82EE_2670, FRAME, &[handle, count, 0])? as u32 != 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let error = call(cpu, g, game, 0x82EE_1B68, FRAME, &[])?;
    cpu.r[3] = if error as u32 as i32 > 0 { 0x8007_0000 | (error & 0xFFFF) } else { error };
    Ok(())
}

/// `sub_82F57DE0`: `_mtinit`, the runtime's thread set-up in the CRT start-up: the encoded pointers
/// (`sub_82F51FD8`), the preallocated locks (`sub_82F5C888`), a TLS slot into `[0x82FB5700]`
/// (import `sub_82F9CBB4`, stored before it is checked), and the main thread's data: 0xC4 zeroed
/// bytes from calloc made the slot's value, then rand seed 1, `+0x5C` the initial table, the thread
/// id and -1, as [`thread_data_or_null`] makes them. Last, the thread-notify node 0x830663F8 gets
/// its routine 0x82F61478 and is registered (`sub_82EE76E0`). Returns 1.
/// shortcut: a failed step stops instead of `_mtterm` (`sub_82F57B40`) and 0: this runtime's TLS slots and calloc do not fail, and the start-up ends on that 0 anyway; port `_mtterm` if one ever can.
pub(crate) fn mtinit(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let failed = || crate::Error::new(0x82F5_7DE0, "_mtinit: the runtime's thread set-up failed");
    call(cpu, g, game, INIT_POINTERS, FRAME, &[])?;
    if call(cpu, g, game, INIT_LOCKS, FRAME, &[])? as u32 == 0 {
        return Err(failed());
    }
    let index = call(cpu, g, game, TLS_ALLOC, FRAME, &[])? as u32;
    g.set_u32(TLS_INDEX, index)?;
    if index == u32::MAX {
        return Err(failed());
    }
    let data = call(cpu, g, game, CALLOC, FRAME, &[1, 0xC4])?;
    let index = u64::from(g.u32(TLS_INDEX)?);
    if data == 0 || call(cpu, g, game, TLS_SET, FRAME, &[index, data])? as u32 == 0 {
        return Err(failed());
    }
    let at = data as u32;
    g.set_u32(at.wrapping_add(0x14), 1)?;
    g.set_u32(at.wrapping_add(0x5C), INITIAL_TABLE)?;
    let id = call(cpu, g, game, THREAD_ID, FRAME, &[])?;
    g.set_u32(at, id as u32)?;
    g.set_u32(at.wrapping_add(4), u32::MAX)?;
    g.set_u32(NOTIFY_NODE.wrapping_add(8), 0x82F6_1478)?;
    call(cpu, g, game, THREAD_NOTIFY, FRAME, &[u64::from(NOTIFY_NODE), 1])?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82F51FD8`: `_init_pointers`: the runtime's encoded handler pointers start out 0
/// (`sub_82F5DBD8` 0x83066678, `sub_82F5DB28` 0x83066674, `sub_82F58620` 0x830EF9E0, `sub_82F58520`
/// 0x83066404; `sub_82B61BB8` sets nothing), `sub_82F5D920` points 0x83066670 at 0x82F5D870, and the
/// exit hook `[0x82FB505C]` (what `_amsg_exit` calls) is 0x82F51FB8.
pub(crate) fn init_pointers(g: &mut Guest) -> Result<()> {
    for at in [0x8306_6678, 0x8306_6674, 0x830E_F9E0, 0x8306_6404] {
        g.set_u32(at, 0)?;
    }
    g.set_u32(0x8306_6670, 0x82F5_D870)?;
    g.set_u32(0x82FB_505C, 0x82F5_1FB8)
}

/// `sub_82F5C888`: `_mtinitlocks`: each of the 36 runtime locks at 0x82FB59C0 (8 bytes: its critical
/// section, its kind) of kind 1 takes the next static critical section from 0x83066430 (0x1C bytes
/// each), set up with spin count 4000 (`sub_82F5DB40`); one that fails clears its slot and the
/// answer is 0. Returns 1.
pub(crate) fn mtinitlocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let mut section = 0x8306_6430u32;
    for k in 0..36u32 {
        let slot = LOCKS.wrapping_add(8 * k);
        if g.u32(slot.wrapping_add(4))? as i32 != 1 {
            continue;
        }
        g.set_u32(slot, section)?;
        let made = call(cpu, g, game, 0x82F5_DB40, FRAME, &[u64::from(section), 0xFA0])? as u32;
        section = section.wrapping_add(0x1C);
        if made == 0 {
            g.set_u32(slot, 0)?;
            cpu.r[3] = 0;
            return Ok(());
        }
    }
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82EE76E0(node, add)`: under the critical section 0x82FAB2F0 (imports `sub_82F9CB44` and
/// `sub_82F9CB54`), link `node` last on the thread-notify list 0x82FAB30C (`add` nonzero), or unlink
/// it.
pub(crate) fn thread_notify(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, node: u32, add: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    const SECTION: u32 = 0x82FA_B2F0;
    const HEAD: u32 = 0x82FA_B30C;
    call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(SECTION)])?;
    if add != 0 {
        let last = g.u32(HEAD + 4)?;
        g.set_u32(node, HEAD)?;
        g.set_u32(node.wrapping_add(4), last)?;
        g.set_u32(last, node)?;
        g.set_u32(HEAD + 4, node)?;
    } else {
        let (next, prev) = (g.u32(node)?, g.u32(node.wrapping_add(4))?);
        g.set_u32(prev, next)?;
        g.set_u32(next.wrapping_add(4), prev)?;
    }
    call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(SECTION)]).map(drop)
}
