//! Round 24 (file 24): the speech, sequencer and queue helpers and the callbacks the ported code
//! still reached. The speech tables' string append and releases (`sub_82480EF0`, `sub_8275D1C0`,
//! `sub_824AD5E0`, `sub_824A5E40`) and the speech voice update (`sub_824D9AD8`); the handle lookup
//! and timer callback (`sub_8257E930`, `sub_8257D8C0`, `sub_82653078`); the u64 partial sort; the
//! fade-out and output-channel posts; the Q15 shaping curve; the message system's slot fill, item
//! choice, voice slot pick and variadic post; the EventSequencer's tables and the formatter's pair
//! vector; the CRT's extended lock-free queue, `_vsnprintf` and the semaphore, handle, sleep and
//! wctomb tails; and the callbacks ported code stores as function pointers. Every `bl`, `bctrl` and
//! tail `b` goes through [`call`] with the registers the callee reads, and stores are made in the
//! originals' order.

use super::call;
use crate::fp;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
const MEMMOVE: u32 = 0x82F4_DC60;
/// The audio board singleton (these callers expect it made).
const BOARD: u32 = 0x830C_FEEC;
/// `[SOUND]` is the sound system: its `+0x1C` record holds the lock owner at `+8` and the item block
/// at `+0xC`; its three streams are at `+8`.
const SOUND: u32 = 0x8308_46B0;
/// The EventSequencer's allocator object: virtual 0 allocates `(size, name, 1)`, virtual 1 frees
/// `(block, size, name)`.
const SEQUENCER_HEAP: u32 = 0x8308_4650;
/// `"EventSequencer::stl"`, as `lis`/`addi` leave it.
const STL_NAME: u64 = 0xFFFF_FFFF_8231_D0D8;
/// The message system's group counts (a word each); its 16 voice slots are the 0x14-byte records
/// from `+0x40` (start time `+0`, busy byte `+6`, group byte `+7`, record `+8`).
const VOICES: u32 = 0x8306_FE60;
/// The shaping curve's table (Q15 words).
const CURVE_TABLE: u32 = 0x82FD_C7B0;

// ---------------------------------------------------------------- small shared shapes

/// `words` to consecutive words from `at`.
fn put_words(g: &mut Guest, at: u32, words: &[u32]) -> Result<()> {
    for (k, &word) in (0u32..).zip(words) {
        g.set_u32(at.wrapping_add(4 * k), word)?;
    }
    Ok(())
}

/// An 8-byte entry copied as the originals do: the first word, then the second.
fn copy_entry(g: &mut Guest, from: u32, to: u32) -> Result<()> {
    let word = g.u32(from)?;
    g.set_u32(to, word)?;
    let word = g.u32(from.wrapping_add(4))?;
    g.set_u32(to.wrapping_add(4), word)
}

/// Virtual 3 of the board's allocator `[[[BOARD] + 4] + 0xC1B4] + 0x5F4` with `(block, size)`.
fn board_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, block: u64, size: u64) -> Result<()> {
    let table = g.u32(g.u32(g.u32(BOARD)?.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    let allocator = u64::from(table).wrapping_add(0x5F4);
    let free = g.u32(g.u32(allocator as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, free, frame, &[allocator, block, size]).map(drop)
}

/// The first item of the list `[block]` (each item's node at its `+0x20`, the next node first)
/// whose tag `+0x24` is `tag`, as `node - 0x20`; 0 when none.
fn first_tagged(g: &Guest, block: u32, tag: u32) -> Result<u64> {
    let mut node = g.u32(block)?;
    while node != 0 {
        let item = u64::from(node).wrapping_sub(0x20);
        node = g.u32(node)?;
        if g.u32((item as u32).wrapping_add(0x24))? == tag {
            return Ok(item);
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------- speech tables

/// `sub_8275D1C0(string, block)`: an EASTL string's buffer goes back to the current heap
/// (`sub_828AAF88()`'s virtual 3 with `(block, 0)`) unless it is null or the string's `+0x10`.
pub(crate) fn free_string_buffer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (string, block) = (cpu.r[3] as u32, cpu.r[4]);
    if block as u32 == 0 || block as u32 == g.u32(string.wrapping_add(0x10))? {
        return Ok(());
    }
    let heap = call(cpu, g, game, 0x828A_AF88, FRAME, &[])?;
    let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, free, FRAME, &[heap, block, 0]).map(drop)
}

/// `sub_82480EF0(this, first, last)`: append the bytes `[first, last)` to an EASTL string (`+0`
/// begin, `+4` end, `+8` capacity end, allocator `+0xC`). With room: all but the first byte go
/// after the end (`sub_82F4DC60`), the terminator after them, the first byte at the old end, and the
/// end grows. Otherwise a buffer of max(2 × the capacity (8 for 8 or less), the new size) + 1 bytes
/// from `sub_823D0F70(+0xC, bytes, 0)` takes the old text, the range and a terminator; the old
/// buffer goes to `sub_8275D1C0` when it held more than one byte, and the three pointers are
/// replaced. Returns `this`.
pub(crate) fn append_range(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (this_raw, first, last) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let this = this_raw as u32;
    if first as u32 != last as u32 {
        let count = last.wrapping_sub(first);
        let (begin, end, capacity_end) = (g.u32(this)?, g.u32(this.wrapping_add(4))?, g.u32(this.wrapping_add(8))?);
        let size = (count as u32).wrapping_add(end.wrapping_sub(begin));
        let capacity = capacity_end.wrapping_sub(begin).wrapping_sub(1);
        if size <= capacity {
            call(cpu, g, game, MEMMOVE, FRAME, &[u64::from(end) + 1, first.wrapping_add(1), last.wrapping_sub(first.wrapping_add(1))])?;
            let end = g.u32(this.wrapping_add(4))?;
            g.set_u8(end.wrapping_add(count as u32), 0)?;
            let (end, byte) = (g.u32(this.wrapping_add(4))?, g.u8(first as u32)?);
            g.set_u8(end, byte)?;
            let end = g.u32(this.wrapping_add(4))?;
            g.set_u32(this.wrapping_add(4), end.wrapping_add(count as u32))?;
        } else {
            let grown = if capacity > 8 { capacity << 1 } else { 8 };
            let bytes = u64::from(grown.max(size)) + 1;
            let fresh = call(cpu, g, game, 0x823D_0F70, FRAME, &[this_raw.wrapping_add(0xC), bytes, 0])?;
            let (begin, end) = (g.u32(this)?, g.u32(this.wrapping_add(4))?);
            let kept = u64::from(end).wrapping_sub(u64::from(begin));
            call(cpu, g, game, MEMMOVE, FRAME, &[fresh, u64::from(begin), kept])?;
            let tail = kept.wrapping_add(fresh);
            call(cpu, g, game, MEMMOVE, FRAME, &[tail, first, count])?;
            let new_end = tail.wrapping_add(count);
            g.set_u8(new_end as u32, 0)?;
            let (begin, capacity_end) = (g.u32(this)?, g.u32(this.wrapping_add(8))?);
            let held = u64::from(capacity_end).wrapping_sub(u64::from(begin));
            if held as u32 as i32 > 1 {
                call(cpu, g, game, 0x8275_D1C0, FRAME, &[this_raw, u64::from(begin), held])?;
            }
            g.set_u32(this, fresh as u32)?;
            g.set_u32(this.wrapping_add(4), new_end as u32)?;
            g.set_u32(this.wrapping_add(8), fresh.wrapping_add(bytes) as u32)?;
        }
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824AD5E0(node)`: release a 0x128-byte speech map node: the string at `+0x14` frees its
/// buffer (`sub_8275D1C0`) when it held more than one byte, then the node goes back to the board
/// allocator ([`board_free`]).
pub(crate) fn release_map_node(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let node_raw = cpu.r[3];
    let node = node_raw as u32;
    let (begin, capacity_end) = (g.u32(node.wrapping_add(0x14))?, g.u32(node.wrapping_add(0x1C))?);
    let held = u64::from(capacity_end).wrapping_sub(u64::from(begin));
    if held as u32 as i32 > 1 {
        call(cpu, g, game, 0x8275_D1C0, FRAME, &[node_raw.wrapping_add(0x14), u64::from(begin), held])?;
    }
    board_free(cpu, g, game, FRAME, node_raw, 0x128)
}

/// Release the list node before `next` (`[next + 4]`): unlinked (`[prev] = next`, then
/// `[next + 4] = prev`, both read again), back to the board allocator ([`board_free`], 12 bytes),
/// and the list's count `+8` down.
fn release_list_node(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, list: u32, next: u32) -> Result<()> {
    let node = g.u32(next.wrapping_add(4))?;
    let (prev, after) = (g.u32(node.wrapping_add(4))?, g.u32(node)?);
    g.set_u32(prev, after)?;
    let (after, prev) = (g.u32(node)?, g.u32(node.wrapping_add(4))?);
    g.set_u32(after.wrapping_add(4), prev)?;
    board_free(cpu, g, game, frame, u64::from(node), 0xC)?;
    let count = g.u32(list.wrapping_add(8))?.wrapping_sub(1);
    g.set_u32(list.wrapping_add(8), count)
}

/// `sub_824A5E40(this, key, value)`: drop `key` from the speech tables. Its entry in the map at
/// `+0x1BD78` (found by `sub_82657938` through the caller's home slot for r4, which it stores) is
/// erased (`sub_82B0EF70`, the count `+0x1BD8C` down first) and released (`sub_824AD5E0`); the first
/// node of the list `+0x1BD94` holding `value` and every node of the list `+0x1BD68` whose record
/// has `key` at `+8` are released ([`release_list_node`]); each such record goes to the state heap's
/// board allocator (`[0x830BD600]`, virtual 3 with 0), the board made first when there is none
/// (`board_singleton`).
pub(crate) fn drop_speech_key(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let (this_raw, key, value) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let this = this_raw as u32;
    let caller = cpu.r[1] as u32;
    let (found_at, home) = (caller.wrapping_sub(FRAME).wrapping_add(0x50), caller.wrapping_add(0x1C));
    g.set_u32(home, key as u32)?;
    let map = this_raw.wrapping_add(0x1_BD78);
    call(cpu, g, game, 0x8265_7938, FRAME, &[u64::from(found_at), map, u64::from(home)])?;
    let found = g.u32(found_at)?;
    if found != this.wrapping_add(0x1_BD7C) {
        let size_at = this.wrapping_add(0x1_BD8C);
        let size = g.u32(size_at)?.wrapping_sub(1);
        g.set_u32(size_at, size)?;
        call(cpu, g, game, 0x82B0_EF70, FRAME, &[u64::from(found), map.wrapping_add(4)])?;
        call(cpu, g, game, 0x824A_D5E0, FRAME, &[u64::from(found)])?;
    }
    let list = this.wrapping_add(0x1_BD94);
    let mut node = g.u32(list)?;
    while node != list {
        let held = g.u32(node.wrapping_add(8))?;
        node = g.u32(node)?;
        if held == value as u32 {
            release_list_node(cpu, g, game, FRAME, list, node)?;
            break;
        }
    }
    let list = this.wrapping_add(0x1_BD68);
    let mut node = g.u32(list)?;
    while node != list {
        let record = g.u32(node.wrapping_add(8))?;
        node = g.u32(node)?;
        if g.u32(record.wrapping_add(8))? == key as u32 {
            release_list_node(cpu, g, game, FRAME, list, node)?;
            let board = super::sounds::board_singleton(cpu, g, game, FRAME)?;
            let (table, heap) = (g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?, g.u32(0x830B_D600)?);
            let allocator = u64::from(table).wrapping_add(u64::from(heap).wrapping_mul(0x6C)).wrapping_add(0xC);
            let free = g.u32(g.u32(allocator as u32)?.wrapping_add(0xC))?;
            call(cpu, g, game, free, FRAME, &[allocator, u64::from(record), 0])?;
        }
    }
    Ok(())
}

/// `extsw ; fcfid ; frsp ; fmuls` by the single at `scale`, as the stored bits.
fn scaled_word(g: &Guest, word: u32, scale: u32) -> Result<u32> {
    Ok(fp::single_to_bits(fp::mul_single(fp::word_to_single(word), fp::load_single(g, scale)?)))
}

/// `sub_824D9AD8(this)`: the speech voice `+0x94`. Still playing (`sub_82975BF0`'s low byte set), it
/// gets `sub_82975B08(voice, record)` with the record at `sp+0x60` = {`+0x34` × 1/32767, `+0x40` ×
/// 1/4096, `+0x3C` × 0.0054932 (each word made a single), `[[this+0x10] + 0x3C]`, 0.0, 1.0}.
/// Finished, it is released (`sub_824836B8`) and `+0x94` cleared; with a source `+0x20` the next line
/// is queued, `sub_824AB6C8([0x830CFDDC], [src+0x54], record, 0x40, [src+0x40], [this+0x74], byte
/// [this+0x78], 0)` with the record {`[src+0x60]`, `[src+0x58]`, 1 when `[src+0x94]` > `[src+0x9C]`
/// else 2, `[src+0x5C]`, `[src+0x78]`, `[src+0x7C]`, 0 × 4}, its answer to `+0x28`. The voice is
/// read back from r7 after `sub_82975BF0`, as the original keeps it there.
pub(crate) fn update_speech_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let record = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x60);
    let voice = g.u32(at(0x94))?;
    if voice == 0 {
        return Ok(());
    }
    cpu.r[7] = u64::from(voice);
    let playing = call(cpu, g, game, 0x8297_5BF0, FRAME, &[u64::from(voice)])?;
    let voice = cpu.r[7];
    if playing as u8 != 0 {
        let (x34, x40, x3c) = (g.u32(at(0x34))?, g.u32(at(0x40))?, g.u32(at(0x3C))?);
        let words = [
            scaled_word(g, x34, 0x822F_8898)?,
            scaled_word(g, x40, 0x822F_890C)?,
            scaled_word(g, x3c, 0x822F_8C64)?,
            g.u32(g.u32(at(0x10))?.wrapping_add(0x3C))?,
            g.u32(0x8216_5A10)?,
            g.u32(0x8231_A844)?,
        ];
        put_words(g, record, &words)?;
        return call(cpu, g, game, 0x8297_5B08, FRAME, &[voice, u64::from(record)]).map(drop);
    }
    call(cpu, g, game, 0x8248_36B8, FRAME, &[voice])?;
    let source = g.u32(at(0x20))?;
    g.set_u32(at(0x94), 0)?;
    if source == 0 {
        return Ok(());
    }
    let src = |offset: u32| source.wrapping_add(offset);
    let order = if fp::load_single(g, src(0x94))? > fp::load_single(g, src(0x9C))? { 1 } else { 2 };
    let words = [g.u32(src(0x60))?, g.u32(src(0x58))?, order, g.u32(src(0x5C))?, g.u32(src(0x78))?, g.u32(src(0x7C))?, 0, 0, 0, 0];
    put_words(g, record, &words)?;
    let (queue, line, speaker) = (g.u32(0x830C_FDDC)?, g.u32(src(0x54))?, g.u32(src(0x40))?);
    let (owner, flag) = (g.u32(at(0x74))?, g.u8(at(0x78))?);
    let args = [u64::from(queue), u64::from(line), u64::from(record), 0x40, u64::from(speaker), u64::from(owner), u64::from(flag), 0];
    let id = call(cpu, g, game, 0x824A_B6C8, FRAME, &args)?;
    g.set_u32(at(0x28), id as u32)
}

// ---------------------------------------------------------------- handles and the timer callback

/// `sub_825E7628(_, block)`: a queue's free callback: a tail call of virtual 3 of the allocator
/// `[0x83084440]` with `(block, 0)`.
pub(crate) fn free_to_allocator_83084440(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let allocator = g.u32(0x8308_4440)?;
    let free = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
    let block = cpu.r[4];
    call(cpu, g, game, free, 0, &[u64::from(allocator), block, 0]).map(drop)
}

/// `sub_8257E930(table, handle, out)`: entry `(handle & 0xFF) - 1` of the 8-byte entries
/// `[+0xC, +0x10)`, when it is inside and its first word is nonzero and equal to `handle` above the
/// low byte: its second word to `out` and 1; else 0.
pub(crate) fn lookup_handle(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (table, handle, out) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32);
    cpu.r[3] = 0;
    let index = (handle & 0xFF).wrapping_sub(1);
    let (end, begin) = (g.u32(table.wrapping_add(0x10))?, g.u32(table.wrapping_add(0xC))?);
    if index >= (end.wrapping_sub(begin) as i32 >> 3) as u32 {
        return Ok(());
    }
    let entry = begin.wrapping_add(index << 3);
    let word = g.u32(entry)?;
    if word == 0 || (word ^ handle) & 0xFFFF_FF00 != 0 {
        return Ok(());
    }
    let value = g.u32(entry.wrapping_add(4))?;
    cpu.r[3] = 1;
    g.set_u32(out, value)
}

/// `sub_8257D8C0(this, handle)`: under the lock at 0x830B7F90, `sub_8257E930(this + 0x1C, handle,
/// sp+0x50)` (the slot cleared first); found, the `+0x18` of the found word's `+4`, else 0.
pub(crate) fn handle_target(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const LOCK: u64 = 0xFFFF_FFFF_830B_7F90;
    let (this_raw, handle) = (cpu.r[3], cpu.r[4]);
    let out = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(out, 0)?;
    call(cpu, g, game, ENTER, FRAME, &[LOCK])?;
    let found = call(cpu, g, game, 0x8257_E930, FRAME, &[this_raw.wrapping_add(0x1C), handle, u64::from(out)])?;
    call(cpu, g, game, LEAVE, FRAME, &[LOCK])?;
    cpu.r[3] = if found as u8 == 0 { 0 } else { u64::from(g.u32(g.u32(g.u32(out)?.wrapping_add(4))?.wrapping_add(0x18))?) };
    Ok(())
}

/// `sub_82653078(this)`: a timer callback: nothing without the handle `[+0]`; in a mode (`+0x3C`)
/// other than 1, state `+8` = 3. In mode 1, state 4 and the 0x38-byte message 0x577F33D8 ({id, 0,
/// 0x38, 0}, then as doublewords the `+0x38` of the handle's target (`sub_8257D8C0([+0x44],
/// handle)`), `+0x10`, `+0x18`, `+0x28` and the sign-extended `+0x20`) at `sp+0x60` is copied into
/// the queue `[[0x83083BCC] + 0x94] + 0x58` under its lock `+0x10` (`sub_82B938D8(record, &[queue +
/// 4], 2)`, the word at `sp+0x50`).
pub(crate) fn timer_fired(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let handle = g.u32(this)?;
    if handle == 0 {
        return Ok(());
    }
    if g.u32(at(0x3C))? != 1 {
        return g.set_u32(at(8), 3);
    }
    let owner = g.u32(at(0x44))?;
    let target = call(cpu, g, game, 0x8257_D8C0, FRAME, &[u64::from(owner), u64::from(handle)])? as u32;
    let stamp = g.u64(target.wrapping_add(0x38))?;
    let second = g.u64(at(0x18))?;
    g.set_u32(at(8), 4)?;
    let (word, first, third) = (g.u32(at(0x20))?, g.u64(at(0x10))?, g.u64(at(0x28))?);
    let queue = u64::from(g.u32(g.u32(0x8308_3BCC)?.wrapping_add(0x94))?).wrapping_add(0x58);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let record = sp.wrapping_add(0x60);
    put_words(g, record, &[0x577F_33D8, 0, 0x38, 0])?;
    for (offset, value) in [(0x10, stamp), (0x18, first), (0x20, second), (0x28, third), (0x30, word as i32 as i64 as u64)] {
        g.set_u64(record.wrapping_add(offset), value)?;
    }
    let lock = queue.wrapping_add(0x10);
    call(cpu, g, game, ENTER, FRAME, &[lock])?;
    let tail = g.u32((queue as u32).wrapping_add(4))?;
    g.set_u32(sp.wrapping_add(0x50), tail)?;
    call(cpu, g, game, 0x82B9_38D8, FRAME, &[u64::from(record), u64::from(sp.wrapping_add(0x50)), 2])?;
    call(cpu, g, game, LEAVE, FRAME, &[lock]).map(drop)
}

// ---------------------------------------------------------------- the u64 partial sort

/// `sub_828A4A08(base, top, len, hole, value_at)`: `std::__adjust_heap` over u64 keys (a max-heap,
/// unsigned): the hole sinks to a leaf through the larger children (the lone last child too), then
/// `[value_at]` rises from there while the hole is above `top` and the parent is smaller, and is
/// stored (read again) at the hole. Indices are signed words.
pub(crate) fn adjust_heap(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (base, top, len) = (cpu.r[3] as u32, cpu.r[4] as u32 as i32, cpu.r[5] as u32 as i32);
    let (mut hole, value_at) = (cpu.r[6] as u32 as i32, cpu.r[7] as u32);
    let slot = |index: i32| base.wrapping_add((index as u32) << 3);
    let mut child = ((hole as u32).wrapping_add(1) << 1) as i32;
    while child < len {
        if g.u64(slot(child))? < g.u64(slot(child).wrapping_sub(8))? {
            child = child.wrapping_sub(1);
        }
        let moved = g.u64(slot(child))?;
        g.set_u64(slot(hole), moved)?;
        hole = child;
        child = ((child as u32).wrapping_add(1) << 1) as i32;
    }
    if child == len {
        let moved = g.u64(slot(child).wrapping_sub(8))?;
        g.set_u64(slot(hole), moved)?;
        hole = child.wrapping_sub(1);
    }
    let mut parent = hole.wrapping_sub(1) >> 1;
    if hole > top {
        let value = g.u64(value_at)?;
        loop {
            let above = g.u64(slot(parent))?;
            if above >= value {
                break;
            }
            g.set_u64(slot(hole), above)?;
            hole = parent;
            parent = parent.wrapping_sub(1) >> 1;
            if hole <= top {
                break;
            }
        }
    }
    let value = g.u64(value_at)?;
    g.set_u64(slot(hole), value)
}

/// `sub_828A4900(first, middle, last)`: `std::partial_sort` over u64 keys with `sub_828A4A08` (the
/// value being placed passed through `sp+0x50`): a max-heap of `[first, middle)`, each smaller key of
/// `[middle, last)` swapped with the top and sunk, then the heap sorted (each top to the back).
pub(crate) fn partial_sort(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    const ADJUST: u32 = 0x828A_4A08;
    let (first_raw, middle_raw, last) = (cpu.r[3], cpu.r[4], cpu.r[5] as u32);
    let first = first_raw as u32;
    let value_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let len = ((middle_raw.wrapping_sub(first_raw) as u32 as i32) >> 3) as i64 as u64;
    if len as i32 >= 2 {
        let mut parent = (((len.wrapping_sub(2) as u32 as i32) >> 1) as i64 as u64).wrapping_add(1);
        let mut at = first.wrapping_add((parent as u32) << 3);
        loop {
            at = at.wrapping_sub(8);
            let value = g.u64(at)?;
            parent = parent.wrapping_sub(1);
            g.set_u64(value_at, value)?;
            call(cpu, g, game, ADJUST, FRAME, &[first_raw, parent, len, parent, u64::from(value_at)])?;
            if parent as u32 == 0 {
                break;
            }
        }
    }
    let mut cursor = middle_raw;
    if (middle_raw as u32) < last {
        loop {
            let (key, top) = (g.u64(cursor as u32)?, g.u64(first)?);
            if key < top {
                g.set_u64(value_at, key)?;
                g.set_u64(cursor as u32, top)?;
                call(cpu, g, game, ADJUST, FRAME, &[first_raw, 0, len, 0, u64::from(value_at)])?;
            }
            cursor = cursor.wrapping_add(8);
            if cursor as u32 >= last {
                break;
            }
        }
    }
    if len as i32 > 1 {
        let back = 8u64.wrapping_sub(first_raw);
        let (mut count, mut at) = (len, middle_raw.wrapping_sub(8));
        loop {
            let (value, top) = (g.u64(at as u32)?, g.u64(first)?);
            g.set_u64(value_at, value)?;
            g.set_u64(at as u32, top)?;
            call(cpu, g, game, ADJUST, FRAME, &[first_raw, 0, count.wrapping_sub(1), 0, u64::from(value_at)])?;
            at = at.wrapping_sub(8);
            count = ((back.wrapping_add(at) as u32 as i32) >> 3) as i64 as u64;
            if count as i32 <= 1 {
                break;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- fade-out, output channel, curve

/// `sub_828EC2F8(this, f1)`: start a fade-out over `f1`: `+8` = f1, state `+0x14` = 3; the class
/// defaults (`sub_82B46260(item, 0, sp+0x50)`) of the first 'GaF0' (0x47614630) item of the shared
/// block of `[0x8307762C]` (`sub_82481B08`; class 0 without one), then {the double at 0x822F8700,
/// 0x7FF7FFF1, f1, 0x7FF7FFF1, 0.0, 0x7FF7FFF1, 1.0} over them; with a player `[+0]`, its `+8`
/// object's virtual 1 gets (r4 as `sub_82B46260` leaves it, `sp+0x50`).
pub(crate) fn start_fade_out(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    const MARK: u32 = 0x7FF7_FFF1;
    let (this, time) = (cpu.r[3] as u32, cpu.f[1]);
    fp::store_single(g, this.wrapping_add(8), time)?;
    g.set_u32(this.wrapping_add(0x14), 3)?;
    let system = g.u32(0x8307_762C)?;
    let block = call(cpu, g, game, 0x8248_1B08, FRAME, &[u64::from(system)])? as u32;
    let params = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let item = first_tagged(g, block, 0x4761_4630)?;
    call(cpu, g, game, 0x82B4_6260, FRAME, &[item, 0, u64::from(params)])?;
    let span = g.u64(0x822F_8700)?;
    g.set_u64(params, span)?;
    let (zero, one) = (g.u32(0x8216_5A10)?, g.u32(0x8231_A844)?);
    put_words(g, params.wrapping_add(8), &[MARK, fp::single_to_bits(time), MARK, zero, MARK, one])?;
    let player = g.u32(this)?;
    if player == 0 {
        return Ok(());
    }
    let object = g.u32(player.wrapping_add(8))?;
    let method = g.u32(g.u32(object)?.wrapping_add(4))?;
    cpu.r[5] = u64::from(params);
    call(cpu, g, game, method, FRAME, &[u64::from(object)]).map(drop)
}

/// `sub_82C5EA50(output, channel)`: under the sound system's lock (the hooks `+0x54`/`+0x58` of
/// `[[[SOUND] + 0x1C] + 8]`, given the registers as they are, else its critical section `+0x60`): the
/// class defaults (`sub_82B46260(item, 0, sp+0x50)`) of the first 'Sen0' (0x53656E30) item of
/// `[[[SOUND] + 0x1C] + 0xC]` (class 0 without one), {0x7FF7FFF4, channel} over their first two
/// words, and `[[output+0x430] + 4·[output+0x28]]`'s virtual 1 gets (r4 as `sub_82B46260` leaves
/// it, `sp+0x50`).
pub(crate) fn set_output_channel(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (output, channel) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let params = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let system = g.u32(g.u32(g.u32(SOUND)?.wrapping_add(0x1C))?.wrapping_add(8))?;
    let lock = g.u32(system.wrapping_add(0x54))?;
    if lock == 0 {
        let section = g.u32(system.wrapping_add(0x60))?;
        call(cpu, g, game, ENTER, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, lock, FRAME, &[])?;
    }
    let block = g.u32(g.u32(g.u32(SOUND)?.wrapping_add(0x1C))?.wrapping_add(0xC))?;
    let item = first_tagged(g, block, 0x5365_6E30)?;
    call(cpu, g, game, 0x82B4_6260, FRAME, &[item, 0, u64::from(params)])?;
    g.set_u32(params.wrapping_add(4), channel)?;
    g.set_u32(params, 0x7FF7_FFF4)?;
    let (index, table) = (g.u32(output.wrapping_add(0x28))?, g.u32(output.wrapping_add(0x430))?);
    let target = g.u32(table.wrapping_add(index << 2))?;
    let method = g.u32(g.u32(target)?.wrapping_add(4))?;
    cpu.r[5] = u64::from(params);
    call(cpu, g, game, method, FRAME, &[u64::from(target)])?;
    let system = g.u32(g.u32(g.u32(SOUND)?.wrapping_add(0x1C))?.wrapping_add(8))?;
    let unlock = g.u32(system.wrapping_add(0x58))?;
    if unlock == 0 {
        let section = g.u32(system.wrapping_add(0x60))?;
        call(cpu, g, game, LEAVE, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, unlock, FRAME, &[])?;
    }
    Ok(())
}

/// `li r8, 0x3FF ; rlwimi r8, x, 9, 18, 21`: the curve's interpolation fraction.
fn curve_fraction(x: u64) -> u64 {
    u64::from((x as u32).rotate_left(9) & 0x3C00 | 0x3FF)
}

/// `mullw` then `srawi 15`: the low words' product, its low word shifted right 15, sign-extended.
fn q15_product(a: u64, b: u64) -> u64 {
    ((a as u32 as i32).wrapping_mul(b as u32 as i32) >> 15) as i64 as u64
}

/// `sub_8294B668(x, kind)`: the Q15 shaping curve, through the jump table at 0x8294B68C (no bounds
/// check; a kind past it is an error here): 0 the table at 0x82FDC7B0 interpolated (0 for `x >> 6`
/// outside 0..0x1FE or a zero entry), 2 its square, 4 the mirrored table (`0x7FFF - table[0x1FF -
/// (x >> 6)]`, no range check), 6 its square, 8 `0x7FFF - x`; each odd kind is kind - 1 of
/// `0x7FFF - x`. The recursion goes through [`call`]; the result keeps the original's 64 bits.
pub(crate) fn shape_curve(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    const SELF: u32 = 0x8294_B668;
    let x = cpu.r[3];
    let inverse = 0x7FFFu64.wrapping_sub(x);
    // `slwi r0, r4, 2` indexes the table, so the two top bits of the word drop out.
    let kind = (cpu.r[4] as u32) & 0x3FFF_FFFF;
    cpu.r[3] = match kind {
        0 => {
            let index = (x as u32 as i32) >> 6;
            let at = CURVE_TABLE.wrapping_add((index as u32) << 2);
            let low = if (0..0x1FF).contains(&index) { g.u32(at)? } else { 0 };
            if low == 0 {
                0
            } else {
                let high = g.u32(at.wrapping_add(4))?;
                q15_product(u64::from(high).wrapping_sub(u64::from(low)), curve_fraction(x)).wrapping_add(u64::from(low))
            }
        }
        4 => {
            let index = 0x1FFu64.wrapping_sub(((x as u32 as i32) >> 6) as i64 as u64);
            let at = CURVE_TABLE.wrapping_add((index as u32) << 2);
            let low = 0x7FFFu64.wrapping_sub(u64::from(g.u32(at)?));
            let high = 0x7FFFu64.wrapping_sub(u64::from(g.u32(at.wrapping_add(4))?));
            q15_product(high.wrapping_sub(low), curve_fraction(x)).wrapping_add(low)
        }
        2 | 6 => {
            let y = call(cpu, g, game, SELF, FRAME, &[x, u64::from(kind - 2)])?;
            q15_product(y, y)
        }
        8 => inverse,
        1 | 3 | 5 | 7 | 9 => call(cpu, g, game, SELF, FRAME, &[inverse, u64::from(kind - 1)])?,
        _ => return Err(crate::Error::new(SELF, format!("curve kind {kind} jumps past the table"))),
    };
    Ok(())
}

// ---------------------------------------------------------------- the message system

/// Whether every member of `group` (signed byte `+4` of them, 8 bytes each from `+0xC`) that
/// references a word (byte `+0` 0xFF, byte `+2` not 0xFF and with bit 7) finds it set: word
/// `byte +2 & 0x7F` of the table at `item + 4·byte [item+4] + ((byte [item+2] >> 2) + 3 & !3) + 8`
/// (not looked at when that address is 0).
fn members_ready(g: &Guest, item_raw: u64, group: u32) -> Result<bool> {
    let item = item_raw as u32;
    let members = g.u8(group.wrapping_add(4))? as i8 as i32;
    for m in 0..members.max(0) as u32 {
        let member = group.wrapping_add(0xC + 8 * m);
        if g.u8(member)? != 0xFF {
            continue;
        }
        let reference = g.u8(member.wrapping_add(2))?;
        if reference == 0xFF || reference & 0x80 == 0 {
            continue;
        }
        let headers = u32::from(g.u8(item.wrapping_add(4))?) << 2;
        let words = (u32::from(g.u8(item.wrapping_add(2))? >> 2) + 3) & !3;
        let table = item_raw.wrapping_add(u64::from(headers)).wrapping_add(u64::from(words)).wrapping_add(8) as u32;
        if table != 0 && g.u32(table.wrapping_add(u32::from(reference & 0x7F) << 2))? == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `sub_82972D70(state, item, message, mode)`: fill the state's 0x10-byte slots, one per group of
/// `item` (`byte [item+2] >> 2` of them, stored at `+0xC0`): 0 for more than 12 groups, for kind
/// (`byte [item+2] & 3`) 3, for kind 1 unless `mode` is 2 and for kind 2 when it is. After
/// `sub_82972B60(item)`, up to 200 rounds: each group (at `item + 4·byte [item+8+g]`) whose members
/// are ready ([`members_ready`]; else the round is not done) and whose slot is not done (`+0xD`)
/// gets `+0xA` = `byte [state+0xC1]`, `sub_82972380(group, message, slot)` and
/// `sub_82972660(state, item, slot, group, message)` (either 0 answers 0), then `+0xD` = 1 and
/// `+0xB` = the count. Returns 1 while rounds were left (0 after the 200th, even when it finished).
pub(crate) fn fill_group_slots(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let (state_raw, item_raw, message, mode) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let (state, item) = (state_raw as u32, item_raw as u32);
    let header = g.u8(item.wrapping_add(2))?;
    let (groups, kind, two) = (u32::from(header >> 2), header & 3, mode as u32 == 2);
    if groups > 12 || kind == 3 || (kind == 1 && !two) || (kind == 2 && two) {
        cpu.r[3] = 0;
        return Ok(());
    }
    call(cpu, g, game, 0x8297_2B60, FRAME, &[item_raw])?;
    g.set_u8(state.wrapping_add(0xC0), groups as u8)?;
    let mut rounds = 200i32;
    while rounds > 0 {
        rounds -= 1;
        let mut done = true;
        for index in 0..groups {
            let group = item_raw.wrapping_add(u64::from(g.u8(item.wrapping_add(8 + index))?) << 2);
            let slot = state_raw.wrapping_add(u64::from(index) << 4);
            if !members_ready(g, item_raw, group as u32)? {
                done = false;
                continue;
            }
            let at = |offset: u32| (slot as u32).wrapping_add(offset);
            if g.u8(at(0xD))? != 0 {
                continue;
            }
            let order = g.u8(state.wrapping_add(0xC1))?;
            g.set_u8(at(0xA), order)?;
            if call(cpu, g, game, 0x8297_2380, FRAME, &[group, message, slot])? as u32 == 0 {
                cpu.r[3] = 0;
                return Ok(());
            }
            let count = call(cpu, g, game, 0x8297_2660, FRAME, &[state_raw, item_raw, slot, group, message])?;
            if count as u32 == 0 {
                cpu.r[3] = 0;
                return Ok(());
            }
            g.set_u8(at(0xD), 1)?;
            g.set_u8(at(0xB), count as u8)?;
        }
        if done {
            break;
        }
    }
    cpu.r[3] = u64::from(rounds != 0);
    Ok(())
}

/// The offset in a message record of item `index`'s halfword in its code table: past the header
/// tables (bytes `+6`, `+7`, `+8`: `(3·((+8 >> 4) + 1)) & !3`, `(2·((+7 + 7) >> 3)·(+6) + 3) & !3`,
/// `(2·(+6) + 3) & !3`, `(3·(+7 + 1)) & !3`) and 8 halfwords.
fn code_offset(g: &Guest, record: u32, index: u32) -> Result<u32> {
    let byte = |offset: u32| -> Result<u32> { Ok(u32::from(g.u8(record.wrapping_add(offset))?)) };
    let (b6, b7, b8) = (byte(6)?, byte(7)?, byte(8)?);
    let a = (((b8 >> 4) + 1) * 3) & !3;
    let b = (((((b7 + 7) as i32 >> 3) as u32).wrapping_mul(b6) << 1).wrapping_add(3)) & !3;
    let c = ((b6 << 1) + 3) & !3;
    let d = ((b7 + 1) * 3) & !3;
    Ok(a.wrapping_add(b).wrapping_add(c).wrapping_add(d).wrapping_add((index + 8) << 1))
}

/// `sub_82973CB8(message, arg)`: play a message. Its record (`sub_829711D0` of `{[message]}` at
/// `sp+0x50`; none answers 0) and slot entry (`sub_82971160(sp+0x50, sp+0x54)`; none answers 0) give
/// the group `[entry+4]` and its mode `[0x8306FDA4 + 4·group]`; mode 1 needs bit 0 of the record's
/// byte `+0xA` (else mode 0), and then a second lookup's `[[entry] + 0x14]` halfword is the parts
/// hint. Then the layout answers (`sub_82974940`, the no-bits at `sp+0x58`), the items' weighted
/// order (`sub_82972980` into `sp+0x230`), -1 for no items (byte `+6`), and with bit 3 of `+0xA` the
/// code mask (`sub_82973A40`). Each item in order (an index past the count ends it) is tried: a
/// percentage roll (`sub_82974050`) under its byte `+1`, its masks (`sub_82973BD8`), its row
/// (`sub_82974AA0`), with bit 3 its code-table halfword ([`code_offset`]) equal to the mask, its
/// slots filled (`sub_82972D70` into `sp+0x60`, the done bytes and `+0xC0`/`+0xC1` cleared first,
/// above 0) and its parts picked (`sub_82973170`); a pick (low word nonzero) fills the voice record
/// (`sub_82973800`) and is the answer. 0 when no item takes.
pub(crate) fn play_message(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x3C0;
    let (message_raw, arg) = (cpu.r[3], cpu.r[4]);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let head = g.u32(message_raw as u32)?;
    g.set_u32(local(0x58), 0)?;
    g.set_u32(local(0x50), head)?;
    let record_raw = call(cpu, g, game, 0x8297_11D0, FRAME, &[u64::from(local(0x50))])?;
    let record = record_raw as u32;
    if record == 0 || call(cpu, g, game, 0x8297_1160, FRAME, &[u64::from(local(0x50)), u64::from(local(0x54))])? as u32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let group = g.u32(g.u32(local(0x54))?.wrapping_add(4))?;
    let mut mode = g.u32(0x8306_FDA4u32.wrapping_add(group << 2))?;
    let mut hint = 0u16;
    if mode == 1 {
        if g.u8(record.wrapping_add(0xA))? & 1 == 0 {
            mode = 0;
        } else if call(cpu, g, game, 0x8297_1160, FRAME, &[u64::from(local(0x50)), u64::from(local(0x54))])? as u32 != 0 {
            hint = g.u16(g.u32(g.u32(local(0x54))?)?.wrapping_add(0x14))?;
        }
    }
    let yes = call(cpu, g, game, 0x8297_4940, FRAME, &[u64::from(local(0x50)), record_raw, message_raw, u64::from(local(0x58))])?;
    call(cpu, g, game, 0x8297_2980, FRAME, &[record_raw, u64::from(local(0x230))])?;
    let count = u32::from(g.u8(record.wrapping_add(6))?);
    if count == 0 {
        cpu.r[3] = u64::MAX;
        return Ok(());
    }
    let coded = g.u8(record.wrapping_add(0xA))? & 8 != 0;
    let mask = if coded { call(cpu, g, game, 0x8297_3A40, FRAME, &[record_raw, message_raw])? } else { 0 };
    let no = g.u32(local(0x58))?;
    let (mut picked, mut i) = (0u64, 0u32);
    while i < count {
        let index = u32::from(g.u8(local(0x230).wrapping_add(i))?);
        if index >= count {
            break;
        }
        i += 1;
        let item = record_raw.wrapping_add(u64::from(g.u16(record.wrapping_add((index + 6) << 1))?) << 2);
        let roll = call(cpu, g, game, 0x8297_4050, FRAME, &[])?;
        if (((roll as u32) >> 16) * 100) >> 16 >= u32::from(g.u8((item as u32).wrapping_add(1))?) {
            continue;
        }
        if call(cpu, g, game, 0x8297_3BD8, FRAME, &[record_raw, item, message_raw])? as u32 == 0 {
            continue;
        }
        if call(cpu, g, game, 0x8297_4AA0, FRAME, &[record_raw, u64::from(index), yes, u64::from(no)])? as u32 == 0 {
            continue;
        }
        if coded && u32::from(g.u16(record.wrapping_add(code_offset(g, record, index)?))?) != mask as u32 & 0xFFFF {
            continue;
        }
        g.set_u8(local(0x121), 0)?;
        g.set_u8(local(0x120), 0)?;
        for k in 0..12 {
            g.set_u8(local(0x6D + 0x10 * k), 0)?;
        }
        let filled = call(cpu, g, game, 0x8297_2D70, FRAME, &[u64::from(local(0x60)), item, message_raw, u64::from(mode)])?;
        if filled as u32 as i32 <= 0 {
            continue;
        }
        picked = call(cpu, g, game, 0x8297_3170, FRAME, &[u64::from(local(0x50)), u64::from(local(0x60)), item, u64::from(hint)])?;
        if picked as u32 != 0 {
            let args = [u64::from(local(0x60)), u64::from(group), record_raw, item, u64::from(index), message_raw, arg];
            call(cpu, g, game, 0x8297_3800, FRAME, &args)?;
            break;
        }
    }
    cpu.r[3] = picked;
    Ok(())
}

/// `sub_82971340(limit, kind)`: a voice slot to use: the first free one (busy byte 0); else, with
/// the time from the clock hook `[0x83084324]` (called with 0; 0 without one), the first whose
/// record's length (halfword `+2`, when set) has run out, released (`sub_82971C78`); else the first
/// of group `kind` whose record's priority (halfword `+4`) is at most `limit`, taken over (busy byte
/// cleared, the group's count down); else -1.
pub(crate) fn take_voice_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (limit, kind) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let slot = |k: u32| VOICES.wrapping_add(0x40 + 0x14 * k);
    for k in 0..16 {
        if g.u8(slot(k).wrapping_add(6))? == 0 {
            cpu.r[3] = u64::from(k);
            return Ok(());
        }
    }
    let clock = g.u32(0x8308_4324)?;
    let now = if clock == 0 { 0 } else { call(cpu, g, game, clock, FRAME, &[0])? };
    // The original also compares each slot with the address before the table, which never matches.
    for k in 0..16 {
        let length = u32::from(g.u16(g.u32(slot(k).wrapping_add(8))?.wrapping_add(2))?);
        if length != 0 && (now as u32).wrapping_sub(g.u32(slot(k))?) > length {
            call(cpu, g, game, 0x8297_1C78, FRAME, &[u64::from(k)])?;
            cpu.r[3] = u64::from(k);
            return Ok(());
        }
    }
    for k in 0..16 {
        let record = g.u32(slot(k).wrapping_add(8))?;
        let group = g.u8(slot(k).wrapping_add(7))?;
        if u32::from(g.u16(record.wrapping_add(4))?) <= limit && u32::from(group) == kind {
            g.set_u8(slot(k).wrapping_add(6), 0)?;
            let count_at = VOICES.wrapping_add(u32::from(group) << 2);
            let count = g.u32(count_at)?.wrapping_sub(1);
            g.set_u32(count_at, count)?;
            cpu.r[3] = u64::from(k);
            return Ok(());
        }
    }
    cpu.r[3] = u64::MAX;
    Ok(())
}

/// `sub_829717A0(magic, id, count, ...)`: `sub_829716B0`'s sibling with a magic word: r6..r10 go to
/// the caller's parameter area (`+0x28..`, as the prologue homes them); with the allocator
/// `[0x83084314]` set, a block of `count + 1` words takes `id` and the low words of the `count`
/// 8-byte argument slots, and goes to `sub_82971480(block, magic)`; a zero result frees the block
/// (`[0x83084318]` when set). Returns that result, or 0 without an allocator or a block.
pub(crate) fn post_message_with_magic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let caller = cpu.r[1] as u32;
    let (magic, id, count_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    for (k, register) in (6..=10usize).enumerate() {
        g.set_u64(caller.wrapping_add(0x28 + 8 * k as u32), cpu.r[register])?;
    }
    let allocate = g.u32(0x8308_4314)?;
    if allocate == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let size = (count_raw as u32).wrapping_add(1) << 2;
    let block = call(cpu, g, game, allocate, FRAME, &[u64::from(size)])?;
    if block as u32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    g.set_u32(block as u32, id as u32)?;
    let count = count_raw as u32 as i32;
    if count >= 1 {
        let mut slot = caller.wrapping_add(0x28);
        for i in 0..count as u32 {
            slot = (slot.wrapping_add(7) & !7).wrapping_add(8);
            let word = g.u32(slot.wrapping_sub(4))?;
            g.set_u32((block as u32).wrapping_add(4 * (i + 1)), word)?;
        }
    }
    let result = call(cpu, g, game, 0x8297_1480, FRAME, &[block, magic])?;
    if result as u32 == 0 {
        let free = g.u32(0x8308_4318)?;
        if free != 0 {
            call(cpu, g, game, free, FRAME, &[block])?;
        }
    }
    cpu.r[3] = result;
    Ok(())
}

/// `sub_82C5F338(request)`: queue a 36-byte read request (9 words) on the stream entry whose id
/// (`+0x5C` of the two 0xCC-byte entries from `+0x58`, when their byte `+0x58` is set) is the
/// request's `+0x10`: the entries of the three streams `[[SOUND] + 8 + 4·s]` are searched, the found
/// stream's again, and the request is appended at `+0x70 + 36·n` (`n` = `+0x6C`, counted up after).
/// Nothing when no entry matches.
pub(crate) fn queue_read_request(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let request = cpu.r[3] as u32;
    let streams = g.u32(SOUND)?;
    let (mut key, mut found) = (0, None);
    'search: for s in 0..3u32 {
        let stream = g.u32(streams.wrapping_add(8 + 4 * s))?;
        for k in 0..2u32 {
            let entry = stream.wrapping_add(0x58 + 0xCC * k);
            if g.u8(entry)? != 0 {
                key = g.u32(request.wrapping_add(0x10))?;
                if g.u32(entry.wrapping_add(4))? == key {
                    found = Some(s);
                    break 'search;
                }
            }
        }
    }
    let Some(s) = found else { return Ok(()) };
    let stream = g.u32(streams.wrapping_add((s + 2) << 2))?;
    for k in 0..2u32 {
        let entry = stream.wrapping_add(0xCC * k);
        if g.u8(entry.wrapping_add(0x58))? != 0 && g.u32(entry.wrapping_add(0x5C))? == key {
            let to = entry.wrapping_add(0x70).wrapping_add(g.u32(entry.wrapping_add(0x6C))?.wrapping_mul(36));
            for w in 0..9u32 {
                let word = g.u32(request.wrapping_add(4 * w))?;
                g.set_u32(to.wrapping_add(4 * w), word)?;
            }
            let count = g.u32(entry.wrapping_add(0x6C))?;
            return g.set_u32(entry.wrapping_add(0x6C), count.wrapping_add(1));
        }
    }
    Ok(())
}

/// `sub_82C5F310(request)`: the message system's read hook (`[0x8306FDCC]`): `sub_82C5F338(request)`,
/// then 1.
pub(crate) fn read_hook(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    call(cpu, g, game, 0x82C5_F338, 0x60, &[])?;
    cpu.r[3] = 1;
    Ok(())
}

// ---------------------------------------------------------------- the EventSequencer

/// Virtual 0 of [`SEQUENCER_HEAP`]: `size` bytes named `name` (flag 1).
fn sequencer_alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, size: u64, name: u64) -> Result<u64> {
    let heap = g.u32(SEQUENCER_HEAP)?;
    let alloc = g.u32(g.u32(heap)?)?;
    call(cpu, g, game, alloc, frame, &[u64::from(heap), size, name, 1])
}

/// `sub_82B944B8(vector, n)`: reserve `n` 8-byte entries in an EventSequencer vector ({begin, end,
/// capacity end}): above the capacity, a block of `n` × 8 bytes ("EventSequencer::stl", none for 0)
/// takes the entries (each copy skipped for a null destination), the old block goes back to the
/// allocator (virtual 1, its capacity in bytes) and the three pointers are replaced.
pub(crate) fn reserve_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (vector, n) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let begin = g.u32(vector)?;
    if n <= (g.u32(vector.wrapping_add(8))?.wrapping_sub(begin) as i32 >> 3) as u32 {
        return Ok(());
    }
    let end = g.u32(vector.wrapping_add(4))?;
    let fresh = if n == 0 { 0 } else { sequencer_alloc(cpu, g, game, FRAME, u64::from(n << 3), STL_NAME)? };
    if begin != end {
        let delta = u64::from(begin).wrapping_sub(fresh);
        let mut to = fresh;
        loop {
            if to as u32 != 0 {
                copy_entry(g, delta.wrapping_add(to) as u32, to as u32)?;
            }
            to = to.wrapping_add(8);
            if delta.wrapping_add(to) as u32 == end {
                break;
            }
        }
    }
    let old = g.u32(vector)?;
    if old != 0 {
        let heap = g.u32(SEQUENCER_HEAP)?;
        let bytes = ((g.u32(vector.wrapping_add(8))?.wrapping_sub(old) as i32 >> 3) as u32) << 3;
        let free = g.u32(g.u32(heap)?.wrapping_add(4))?;
        call(cpu, g, game, free, FRAME, &[u64::from(heap), u64::from(old), u64::from(bytes), STL_NAME])?;
    }
    let (end, begin) = (g.u32(vector.wrapping_add(4))?, g.u32(vector)?);
    g.set_u32(vector, fresh as u32)?;
    g.set_u32(vector.wrapping_add(8), u64::from(n << 3).wrapping_add(fresh) as u32)?;
    let used = ((end.wrapping_sub(begin) as i32 >> 3) as u32) << 3;
    g.set_u32(vector.wrapping_add(4), u64::from(used).wrapping_add(fresh) as u32)
}

/// `sub_82B92A08(count, dictionary)`: the EventSequencer's tables, each from [`SEQUENCER_HEAP`] (a
/// null block leaves 0 at its global): with `dictionary` (low byte) a 0x20-byte
/// "EventSequencer::Dictionary" (vtable 0x8231D1E4, an empty list {next, prev, size} at `+8`) at
/// 0x83077FD4, else 0 there; a 0x14-byte "EventSequencer::DataMap" vector of `count` entries
/// (`sub_82B944B8`, `+0x10` 0) at 0x83084668; 0x8308465C and 0x83084660 (0.0) cleared; and a
/// 0x1C-byte "EventSequencer::DataMap" block with an empty list at `+4` at 0x83084664.
pub(crate) fn init_event_sequencer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const DATA_MAP: u64 = 0xFFFF_FFFF_8231_D160;
    let (count, dictionary) = (cpu.r[3], cpu.r[4] as u8);
    let made = if dictionary == 0 { 0 } else { sequencer_alloc(cpu, g, game, FRAME, 0x20, 0xFFFF_FFFF_8231_D178)? as u32 };
    if made == 0 {
        g.set_u32(0x8307_7FD4, 0)?;
    } else {
        let tree = made.wrapping_add(8);
        put_words(g, tree, &[0, 0, 0, 0])?;
        put_words(g, tree, &[tree, tree, 0])?;
        g.set_u8(made.wrapping_add(0x14), 0)?;
        g.set_u32(made.wrapping_add(0x18), 0)?;
        g.set_u32(0x8307_7FD4, made)?;
        g.set_u32(made, 0x8231_D1E4)?;
    }
    let map = sequencer_alloc(cpu, g, game, FRAME, 0x14, DATA_MAP)?;
    if map as u32 == 0 {
        g.set_u32(0x8308_4668, 0)?;
    } else {
        put_words(g, map as u32, &[0, 0, 0])?;
        call(cpu, g, game, 0x82B9_44B8, FRAME, &[map, count])?;
        g.set_u32((map as u32).wrapping_add(0x10), 0)?;
        g.set_u32(0x8308_4668, map as u32)?;
    }
    g.set_u32(0x8308_465C, 0)?;
    let zero = g.u32(0x8216_5A10)?;
    g.set_u32(0x8308_4660, zero)?;
    let list = sequencer_alloc(cpu, g, game, FRAME, 0x1C, DATA_MAP)? as u32;
    if list == 0 {
        return g.set_u32(0x8308_4664, 0);
    }
    let anchor = list.wrapping_add(4);
    put_words(g, anchor, &[0, 0, 0, 0])?;
    put_words(g, anchor, &[anchor, anchor, 0])?;
    g.set_u8(list.wrapping_add(0x10), 0)?;
    g.set_u32(0x8308_4664, list)?;
    g.set_u32(list.wrapping_add(0x14), 0)
}

/// `sub_82B94840(at, value)`: insert the 8-byte `[value]` before `at` in the formatter's pair vector
/// at 0x83036F80 ({begin, end, capacity end}). With room: the last entry is copied one past the end
/// (when the end is set), the rest of `[at, end - 8)` moves up one entry from the back, `[value]`
/// (one entry further on when it lay in `[at, end)`) goes to `at`, and the end grows. Full, the
/// inlined growth has no allocator: the entries before `at`, the value (only when `at` is not the
/// begin) and the rest are copied to a buffer at 0 (each copy skipped for a null destination, not
/// once the cursor has moved off 0), and the vector becomes {0, that end, 2 × the count (1 for 0) ×
/// 8}.
pub(crate) fn insert_pair(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    const VECTOR: u32 = 0x8303_6F80;
    let (at, value) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let end = g.u32(VECTOR + 4)?;
    if end != g.u32(VECTOR + 8)? {
        let source = if value < at || value >= end { value } else { value.wrapping_add(8) };
        let mut to = end;
        if end != 0 {
            copy_entry(g, end.wrapping_sub(8), end)?;
            to = g.u32(VECTOR + 4)?;
        }
        let mut from = to.wrapping_sub(8);
        while from != at {
            from = from.wrapping_sub(8);
            to = to.wrapping_sub(8);
            copy_entry(g, from, to)?;
        }
        copy_entry(g, source, at)?;
        let end = g.u32(VECTOR + 4)?;
        return g.set_u32(VECTOR + 4, end.wrapping_add(8));
    }
    let begin = g.u32(VECTOR)?;
    let count = end.wrapping_sub(begin) as i32 >> 3;
    let capacity = if count == 0 { 1 } else { (count as u32) << 1 };
    let (mut to, mut last) = (0u32, end);
    if begin != at {
        let mut from = begin;
        loop {
            if to != 0 {
                copy_entry(g, from, to)?;
            }
            from = from.wrapping_add(8);
            to = to.wrapping_add(8);
            if from == at {
                break;
            }
        }
        if to != 0 {
            copy_entry(g, value, to)?;
        }
        last = g.u32(VECTOR + 4)?;
    }
    let mut dest = to.wrapping_add(8);
    if at != last {
        let mut from = at;
        loop {
            if dest != 0 {
                copy_entry(g, from, dest)?;
            }
            from = from.wrapping_add(8);
            dest = dest.wrapping_add(8);
            if from == last {
                break;
            }
        }
    }
    g.set_u32(VECTOR + 4, dest)?;
    g.set_u32(VECTOR, 0)?;
    g.set_u32(VECTOR + 8, capacity << 3)
}

/// `sub_82D5DAD8(out, tree, key)`: find the 64-bit `[key]` in an EASTL map (anchor `tree + 4`, root
/// `+0xC`, nodes {right, left, ..} with the key at `+0x10`): the lowest node whose key is not below
/// it goes to `out` when `[key]` is not below that node's key, else the anchor. r3 stays `out`.
pub(crate) fn map_find_u64(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (out, tree, key_at) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32);
    let anchor = tree.wrapping_add(4);
    let mut found = anchor;
    let mut node = g.u32(tree.wrapping_add(0xC))?;
    if node != 0 {
        let key = g.u64(key_at)?;
        while node != 0 {
            if g.u64(node.wrapping_add(0x10))? < key {
                node = g.u32(node)?;
            } else {
                found = node;
                node = g.u32(node.wrapping_add(4))?;
            }
        }
    }
    if found != anchor && g.u64(key_at)? >= g.u64(found.wrapping_add(0x10))? {
        return g.set_u32(out, found);
    }
    g.set_u32(out, anchor)
}

// ---------------------------------------------------------------- allocator and stream callbacks

/// `sub_8298E380(size)`: `size` bytes, 16-aligned, from the current heap (`sub_828AAF88()`'s
/// virtual 1 with `(size, 0, 0, 0x10, 0)`).
pub(crate) fn heap_alloc_16(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let size = cpu.r[3];
    let heap = call(cpu, g, game, 0x828A_AF88, FRAME, &[])?;
    let alloc = g.u32(g.u32(heap as u32)?.wrapping_add(4))?;
    call(cpu, g, game, alloc, FRAME, &[heap, size, 0, 0, 0x10, 0]).map(drop)
}

/// `sub_829901D0(_, a, b, this)`: a named allocator's report hook: `+0xC` and `+0x10` read through
/// atomic adds of 0 (each a load and a store back), then a tail call of `[this+0x5C0]` with
/// `(this, a, b, [+0xC] - [+0x10], [this+0x5C4])`.
pub(crate) fn allocator_report(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[6];
    let this = this_raw as u32;
    let budget = g.u32(this.wrapping_add(0xC))?;
    g.set_u32(this.wrapping_add(0xC), budget)?;
    let used = g.u32(this.wrapping_add(0x10))?;
    g.set_u32(this.wrapping_add(0x10), used)?;
    let (function, context) = (g.u32(this.wrapping_add(0x5C0))?, g.u32(this.wrapping_add(0x5C4))?);
    let (a, b) = (cpu.r[4], cpu.r[5]);
    let left = u64::from(budget).wrapping_sub(u64::from(used));
    call(cpu, g, game, function, 0, &[this_raw, a, b, left, u64::from(context)]).map(drop)
}

/// `sub_82A81E98(out, size, format, ...)`: r6..r10 go to the caller's parameter area (`+0x28..`, as
/// the prologue homes them); -1 for a zero size, else `sub_82AEB3B0(out, size, format, args, size)`
/// with the arguments from there.
pub(crate) fn format_bounded(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let caller = cpu.r[1] as u32;
    for (k, register) in (6..=10usize).enumerate() {
        g.set_u64(caller.wrapping_add(0x28 + 8 * k as u32), cpu.r[register])?;
    }
    let (out, size, format) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    if size as u32 == 0 {
        cpu.r[3] = u64::MAX;
        return Ok(());
    }
    call(cpu, g, game, 0x82AE_B3B0, FRAME, &[out, size, format, u64::from(caller.wrapping_add(0x28)), size]).map(drop)
}

/// `sub_82B15688(this)`: the general allocator's abort hook: its message `[+0xC]` (when set), then
/// the text at 0x82124954, to `sub_82EE24E8` (OutputDebugString); then a trap, which warns and
/// continues.
pub(crate) fn allocator_abort(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let message = g.u32((cpu.r[3] as u32).wrapping_add(0xC))?;
    if message != 0 {
        call(cpu, g, game, 0x82EE_24E8, FRAME, &[u64::from(message)])?;
    }
    call(cpu, g, game, 0x82EE_24E8, FRAME, &[0xFFFF_FFFF_8212_4954]).map(drop)
}

/// `sub_82B19418(text)`: the general allocator's message hook: a tail call of `sub_82EE24E8(text)`
/// (OutputDebugString) when `text` is set.
pub(crate) fn print_message(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    if cpu.r[3] as u32 == 0 {
        return Ok(());
    }
    call(cpu, g, game, 0x82EE_24E8, 0, &[]).map(drop)
}

/// `sub_82EBF918(_, size, _, _, _, _, out)`: a stream's read-size callback: 1 with `[out]` = 0x800
/// when `size` (low word) is at least 0x800, else 0.
pub(crate) fn sector_read_size(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    if (cpu.r[4] as u32) < 0x800 {
        cpu.r[3] = 0;
        return Ok(());
    }
    cpu.r[3] = 1;
    g.set_u32(cpu.r[9] as u32, 0x800)
}

// ---------------------------------------------------------------- the CRT

/// `sub_82EE24A8(ms, alertable)`: `SleepEx` (`sub_82EEE988(ms, alertable & 0xFF)`): 0xC0
/// (WAIT_IO_COMPLETION) when it answered that, else 0.
pub(crate) fn sleep_alertable(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (ms, alertable) = (cpu.r[3], cpu.r[4] & 0xFF);
    let woke = call(cpu, g, game, 0x82EE_E988, 0x60, &[ms, alertable])?;
    cpu.r[3] = if woke as u32 == 0xC0 { 0xC0 } else { 0 };
    Ok(())
}

/// `sub_82F38388()`: a semaphore with count 0 and maximum 0x7FFFFFFF (`sub_82EE25D8(0, 0,
/// 0x7FFFFFFF, 0)`, a tail call).
pub(crate) fn new_semaphore(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    call(cpu, g, game, 0x82EE_25D8, 0, &[0, 0, 0x7FFF_FFFF, 0]).map(drop)
}

/// `sub_82F383A0(handle)`: a tail call of `sub_82EDE948` (CloseHandle).
pub(crate) fn close_handle(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    call(cpu, g, game, 0x82ED_E948, 0, &[]).map(drop)
}

/// `sub_82F628C0(a, b, c, d)`: `sub_82F627A0(a, b, c, d, 0)` (wctomb_s with the default locale), a
/// tail call.
pub(crate) fn wctomb_s_default(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    cpu.r[7] = 0;
    call(cpu, g, game, 0x82F6_27A0, 0, &[]).map(drop)
}

/// `sub_82F4FCE0(out, size, format, args)`: `_vsnprintf`: `sub_82F4FBF0(out, size, format, 0,
/// args)`, a tail call.
pub(crate) fn vsnprintf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (out, size, format, args) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    call(cpu, g, game, 0x82F4_FBF0, 0, &[out, size, format, 0, args]).map(drop)
}

/// `sub_82F4FBF0(out, size, format, locale, args)`: `_vsnprintf_l`. A null `format`, or a null `out`
/// with a size, sets errno 22 (`sub_82F54200`) and calls the invalid-parameter handler
/// (`sub_82F58630(0, 0, 0, 0, 0)`) for -1. Otherwise a string stream in the frame ({out, size capped
/// at 0x7FFFFFFF, out, 0x42} at `sp+0x50`) is printed into (`sub_82F59370(stream, format, locale,
/// args)`) and, with an `out`, terminated: its count taken down one, a 0 at its pointer while that
/// stays at least 0, else `sub_82F59060(0, stream)`. Returns the printed count.
pub(crate) fn vsnprintf_l(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (out_raw, size, format, locale, args) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]);
    let out = out_raw as u32;
    if format as u32 == 0 || (size as u32 != 0 && out == 0) {
        let errno = call(cpu, g, game, 0x82F5_4200, FRAME, &[])?;
        g.set_u32(errno as u32, 0x16)?;
        call(cpu, g, game, 0x82F5_8630, FRAME, &[0, 0, 0, 0, 0])?;
        cpu.r[3] = u64::MAX;
        return Ok(());
    }
    let stream = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    put_words(g, stream, &[out, (size as u32).min(0x7FFF_FFFF), out, 0x42])?;
    let printed = call(cpu, g, game, 0x82F5_9370, FRAME, &[u64::from(stream), format, locale, args])?;
    if out != 0 {
        let left = g.u32(stream.wrapping_add(4))?.wrapping_sub(1);
        g.set_u32(stream.wrapping_add(4), left)?;
        if (left as i32) < 0 {
            call(cpu, g, game, 0x82F5_9060, FRAME, &[0, u64::from(stream)])?;
        } else {
            let at = g.u32(stream)?;
            g.set_u8(at, 0)?;
        }
    }
    cpu.r[3] = printed;
    Ok(())
}

/// `sub_82F37038(initial, max, waitable, counted, context, align, alloc, free, extra)`: create a
/// lock-free queue ("LfQu", 0x4C665175 at `+0x40`) as `sub_82F36C08` does, with `extra` (the ninth
/// argument, at the caller's `+0x54`) more bytes: the block is `extra + 0x60` bytes and `+0x4C`
/// points at the extra space (`+0x60`) when there is some. The allocator record {align (1 for 0),
/// context, alloc, free} at `sp+0x60` needs both functions and a power-of-two alignment, else 0; the
/// block comes from `sub_82F367C8(record, &block, size, &cookie)`, its first 0x50 bytes cleared,
/// the block at `+0x44`, the cookie at `+0x3C`, the record copied to `+0x50` (`+0x48` points at it).
/// `initial` is clamped to [16, 0x1000000] and to `max` (clamped to 0x7FFFFFE; not above 0 means
/// unlimited: -1 and no count semaphore), to `+0x30` / `+0x34`; the semaphores `+0x24` (`waitable`)
/// and `+0x1C` (`counted`) come from `sub_82F38388`. The 16-byte nodes (the count taken from `+0x34`
/// unless unlimited, added to `+0x38`) come from `sub_82F36888(record, +0x28, bytes, +0x3C)`; all but
/// the first go on the tagged free list `+0` (node in the high word, a 31-bit counter in the low,
/// each node's `+8` the old head's node), the count `+0x18` is raised by them (waiters on `+0x1C`
/// released, `sub_82F383A8`), and the first becomes the dummy at `+8`/`+0x10` (the count lowered by
/// one when counted). One thread runs, so every reservation holds. A failure closes the semaphores
/// made and frees the block ([`queue_extra_failed`]). Returns the queue or 0.
pub(crate) fn create_queue_extra(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let (initial, max, waitable, counted) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let (context, align, alloc, free) = (cpu.r[7] as u32, cpu.r[8] as u32, cpu.r[9] as u32, cpu.r[10] as u32);
    let align = if align == 0 { 1 } else { align };
    let caller = cpu.r[1] as u32;
    let sp = caller.wrapping_sub(FRAME);
    let record = sp.wrapping_add(0x60);
    put_words(g, record, &[align, context, alloc, free])?;
    if alloc == 0 || free == 0 || align.wrapping_sub(1) & align != 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let extra = g.u32(caller.wrapping_add(0x54))?;
    g.set_u32(sp.wrapping_add(0x50), 0)?;
    let args = [u64::from(record), u64::from(sp.wrapping_add(0x58)), u64::from(extra) + 0x60, u64::from(sp.wrapping_add(0x50))];
    let queue_raw = call(cpu, g, game, 0x82F3_67C8, FRAME, &args)?;
    let queue = queue_raw as u32;
    if queue == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let at = |offset: u32| queue.wrapping_add(offset);
    for k in 0..10 {
        g.set_u64(at(8 * k), 0)?;
    }
    let words = [g.u32(record)?, g.u32(record.wrapping_add(4))?, g.u32(record.wrapping_add(8))?, g.u32(record.wrapping_add(0xC))?];
    let (block, cookie) = (g.u32(sp.wrapping_add(0x58))?, g.u32(sp.wrapping_add(0x50))?);
    g.set_u32(at(0x44), block)?;
    g.set_u32(at(0x3C), cookie)?;
    g.set_u32(at(0x48), at(0x50))?;
    put_words(g, at(0x50), &words)?;
    if extra != 0 {
        g.set_u32(at(0x4C), at(0x60))?;
    }
    let mut initial = (initial as u32 as i32).clamp(0x10, 0x0100_0000);
    let mut max = max as u32 as i32;
    let mut counted = counted as u32 != 0;
    if max >= 0x07FF_FFFF {
        max = 0x07FF_FFFE;
        initial = initial.min(max);
    } else if max > 0 {
        initial = initial.min(max);
    } else {
        max = -1;
        counted = false;
    }
    g.set_u32(at(0x30), initial as u32)?;
    g.set_u32(at(0x34), max as u32)?;
    for (wanted, offset) in [(waitable as u32 != 0, 0x24), (counted, 0x1C)] {
        if wanted {
            let old = g.u32(at(offset))?;
            let made = call(cpu, g, game, 0x82F3_8388, FRAME, &[u64::from(old)])?;
            g.set_u32(at(offset), made as u32)?;
            if made as u32 == 0 {
                return queue_extra_failed(cpu, g, game, queue, block);
            }
        }
    }
    let mut count = g.u32(at(0x30))? as i32;
    let left = g.u32(at(0x34))? as i32;
    if left == 0 {
        return queue_extra_failed(cpu, g, game, queue, block);
    }
    if left > 0 {
        count = count.min(left);
        g.set_u32(at(0x34), left.wrapping_sub(count) as u32)?;
    }
    let bytes = (count as u32) << 4;
    let record_at = g.u32(at(0x48))?;
    let args = [u64::from(record_at), queue_raw.wrapping_add(0x28), u64::from(bytes), queue_raw.wrapping_add(0x3C)];
    let nodes = call(cpu, g, game, 0x82F3_6888, FRAME, &args)?;
    if nodes as u32 == 0 {
        g.set_u32(at(0x34), 0)?;
        return queue_extra_failed(cpu, g, game, queue, block);
    }
    let total = g.u32(at(0x38))?.wrapping_add(count as u32);
    g.set_u32(at(0x38), total)?;
    let spare = u64::from(count as u32).wrapping_sub(1);
    let mut node = u64::from(bytes).wrapping_add(nodes);
    let mut pushes = spare as u32;
    while pushes != 0 {
        node = node.wrapping_sub(0x10);
        let head = g.u64(queue)?;
        g.set_u32((node as u32).wrapping_add(8), (head >> 32) as u32)?;
        g.set_u64(queue, (u64::from(node as u32) << 32) | (head.wrapping_add(1) & 0x7FFF_FFFF))?;
        pushes -= 1;
    }
    let first = node.wrapping_sub(0x10) as u32;
    if g.u32(at(0x1C))? != 0 {
        let old = g.u32(at(0x18))?;
        g.set_u32(at(0x18), old.wrapping_add(count as u32))?;
        if (old as i32) < -1 && (spare as u32 as i32) > 0 {
            let waiting = !u64::from(old);
            let release = if (waiting as u32 as i32) <= (spare as u32 as i32) { waiting } else { spare };
            let semaphore = g.u32(at(0x1C))?;
            call(cpu, g, game, 0x82F3_83A8, FRAME, &[u64::from(semaphore), release])?;
        }
    }
    if first == 0 {
        return queue_extra_failed(cpu, g, game, queue, block);
    }
    if g.u32(at(0x1C))? != 0 {
        let count = g.u32(at(0x18))?.wrapping_sub(1);
        g.set_u32(at(0x18), count)?;
    }
    g.set_u32(first, 0)?;
    g.set_u32(first.wrapping_add(4), 0)?;
    g.set_u32(at(0x10), first)?;
    g.set_u32(at(0x14), 0)?;
    g.set_u32(at(8), first)?;
    g.set_u32(at(0xC), 0)?;
    g.set_u32(at(0x40), 0x4C66_5175)?;
    cpu.r[3] = queue_raw;
    Ok(())
}

/// [`create_queue_extra`]'s failure (its three tails in one: the semaphores not made are still 0):
/// close the semaphores `+0x24` and `+0x1C` that were made (`sub_82F383A0`), free the block through
/// the record `[+0x48]` (its `free(context, block)`; with no record the original's error path,
/// `sub_82EE5B28` twice and `sub_82EE4F50(r3, 0, block)`), and return 0.
fn queue_extra_failed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, queue: u32, block: u32) -> Result<()> {
    const FRAME: u32 = 0xD0;
    for offset in [0x24u32, 0x1C] {
        let handle = g.u32(queue.wrapping_add(offset))?;
        if handle != 0 {
            call(cpu, g, game, 0x82F3_83A0, FRAME, &[u64::from(handle)])?;
        }
    }
    let record = g.u32(queue.wrapping_add(0x48))?;
    if record == 0 {
        call(cpu, g, game, 0x82EE_5B28, FRAME, &[])?;
        call(cpu, g, game, 0x82EE_5B28, FRAME, &[])?;
        let last = cpu.r[3];
        call(cpu, g, game, 0x82EE_4F50, FRAME, &[last, 0, u64::from(block)])?;
    } else {
        let function = g.u32(record.wrapping_add(0xC))?;
        let context = g.u32(record.wrapping_add(4))?;
        call(cpu, g, game, function, FRAME, &[u64::from(context), u64::from(block)])?;
    }
    cpu.r[3] = 0;
    Ok(())
}
