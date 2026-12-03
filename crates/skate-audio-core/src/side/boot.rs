//! Game-side audio ports: the one-time set-up the audio boot runs outside the DMix mixer (the
//! message system, the Attrib collections, the registries and their tables, the pair sort, the
//! timed events). Every `bl`, `bctrl` and tail branch goes through [`call`] (callees that are not
//! ported run interpreted), with the registers the original has there.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// `sub_82974D28(this)`: bind the message system's banks. Byte `+4` = 1; under the lock
/// `[0x8307762C]` (its enter hook `+0x54`, called with `this` in r3 as the original leaves it, else
/// `RtlEnterCriticalSection` on `+0x60`) the bank list (`sub_82481B08`) takes the tables 0x82FD2DF0
/// and 0x82FD2358 (`sub_82B46770`); then, for each code, the first bank (list node - 0x20) whose
/// `+0x24` is the code goes to its field (0 for none): "SnP1" `+0x107C`, "Rsp0" `+0x1080`, "TSt0"
/// `+0x1084`, "Pn21" `+0x108C`, "Sen0" `+0x1094`, "Gai0" `+0x1088`, "Rou0" `+0x1090`. Then the
/// lock's leave hook `+0x58` (with the last table call's r3) or `RtlLeaveCriticalSection`.
pub(crate) fn bind_message_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const CODES: [(u32, u32); 7] = [
        (0x536E_5031, 0x107C),
        (0x5273_7030, 0x1080),
        (0x5453_7430, 0x1084),
        (0x506E_3231, 0x108C),
        (0x5365_6E30, 0x1094),
        (0x4761_6930, 0x1088),
        (0x526F_7530, 0x1090),
    ];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u8(this.wrapping_add(4), 1)?;
    let lock = g.u32(0x8307_762C)?;
    let enter = g.u32(lock.wrapping_add(0x54))?;
    if enter == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, enter, FRAME, &[this_raw])?;
    }
    let lock = g.u32(0x8307_762C)?;
    let list = call(cpu, g, game, 0x8248_1B08, FRAME, &[u64::from(lock)])?;
    call(cpu, g, game, 0x82B4_6770, FRAME, &[list, 0xFFFF_FFFF_82FD_2DF0])?;
    let last = call(cpu, g, game, 0x82B4_6770, FRAME, &[list, 0xFFFF_FFFF_82FD_2358])?;
    for (code, offset) in CODES {
        let mut node = g.u32(list as u32)?;
        let mut found = 0u32;
        while node != 0 {
            let bank = node.wrapping_sub(0x20);
            let next = g.u32(node)?;
            if g.u32(bank.wrapping_add(0x24))? == code {
                found = bank;
                break;
            }
            node = next;
        }
        g.set_u32(this.wrapping_add(offset), found)?;
    }
    let lock = g.u32(0x8307_762C)?;
    let leave = g.u32(lock.wrapping_add(0x58))?;
    if leave == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, leave, FRAME, &[last]).map(drop)
    }
}

/// `sub_828D9FC0(this, arg, out)`: the keys of `this`'s Attrib collection that pass
/// `sub_828DA3E0(found, key, arg)` (found = `this` looked up in the Attrib database `[0x83084614]`
/// by `sub_82B6BC30`), appended to the vector `out` ({begin, end, capacity}; emptied first; when
/// full it grows through `sub_82557348`). The keys are gathered (`sub_828D9F38`) into a frame
/// vector at `+0x50`, whose block goes back to the board allocator `+0x588` afterwards (virtual
/// 0xC, its size rounded down to 8 bytes).
pub(crate) fn filter_collection_keys(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (this_raw, arg, out_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let out = out_raw as u32;
    let begin = g.u32(out)?;
    g.set_u32(out.wrapping_add(4), begin)?;
    let database = g.u32(0x8308_4614)?;
    let found = call(cpu, g, game, 0x82B6_BC30, FRAME, &[u64::from(database), this_raw])?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 0..3u32 {
        g.set_u32(sp + 0x50 + 4 * k, 0)?;
    }
    call(cpu, g, game, 0x828D_9F38, FRAME, &[this_raw, u64::from(sp + 0x50)])?;
    let (first, last) = (g.u32(sp + 0x50)?, g.u32(sp + 0x54)?);
    let mut at = first;
    while at != last {
        let key = g.u64(at)?;
        let keep = call(cpu, g, game, 0x828D_A3E0, FRAME, &[found, key, arg])?;
        if keep as u8 != 0 {
            let (end, capacity) = (g.u32(out.wrapping_add(4))?, g.u32(out.wrapping_add(8))?);
            if end < capacity {
                g.set_u32(out.wrapping_add(4), end.wrapping_add(8))?;
                if end != 0 {
                    let key = g.u64(at)?;
                    g.set_u64(end, key)?;
                }
            } else {
                call(cpu, g, game, 0x8255_7348, FRAME, &[out_raw, u64::from(end), u64::from(at)])?;
            }
        }
        at = at.wrapping_add(8);
    }
    if first != 0 {
        let capacity = g.u32(sp + 0x58)?;
        let bytes = (((capacity.wrapping_sub(first) as i32) >> 3) as u32) << 3;
        let board = g.u32(0x830C_FEEC)?;
        let holder = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
        let allocator = u64::from(holder) + 0x588;
        let function = g.u32(g.u32(holder.wrapping_add(0x588))?.wrapping_add(0xC))?;
        call(cpu, g, game, function, FRAME, &[allocator, u64::from(first), u64::from(bytes)])?;
    }
    Ok(())
}

/// The registry lookup that `sub_828E3358` and `sub_828E3148` share. The nodes from `[0x830BBE50]`
/// (linked by `+0`) keep below the node a group half (`-0x10`), an entry count half (`-count_at`)
/// and the entries (`[node - entries_at]`, `stride` bytes each: a name pointer at `kind_at - 4`,
/// a kind half at `kind_at`). The first entry whose kind (half `query+6`) and name (`[query]`, a
/// strcmp) match, in a node of the query's group (half `query+4`) on the first pass and in any
/// node on the second, goes to `[out]` with its word at `kind_at` to `[out+4]` (0); none gives -5.
fn find_registered(g: &mut Guest, out: u32, query: u32, count_at: u32, entries_at: u32, stride: u32, kind_at: u32) -> Result<u64> {
    let head = g.u32(0x830B_BE50)?;
    for any_group in [false, true] {
        let mut node = head;
        if node == 0 {
            continue;
        }
        let group = g.u16(query.wrapping_add(4))? as i16;
        while node != 0 {
            let node_group = g.u16(node.wrapping_sub(0x10))? as i16;
            let entries = g.u32(node.wrapping_sub(entries_at))?;
            let count = g.u16(node.wrapping_sub(count_at))?;
            if node_group == group || any_group {
                let kind = g.u16(query.wrapping_add(6))? as i16;
                for j in 0..u32::from(count) {
                    let entry = entries.wrapping_add(j.wrapping_mul(stride));
                    if g.u16(entry.wrapping_add(kind_at))? as i16 != kind {
                        continue;
                    }
                    let (mut name, mut wanted) = (g.u32(entry.wrapping_add(kind_at - 4))?, g.u32(query)?);
                    let same = loop {
                        let (a, b) = (g.u8(wanted)?, g.u8(name)?);
                        if a == 0 || a != b {
                            break a == b;
                        }
                        wanted = wanted.wrapping_add(1);
                        name = name.wrapping_add(1);
                    };
                    if same {
                        g.set_u32(out, entry)?;
                        let value = g.u32(entry.wrapping_add(kind_at))?;
                        g.set_u32(out.wrapping_add(4), value)?;
                        return Ok(0);
                    }
                }
            }
            node = g.u32(node)?;
        }
    }
    Ok((-5i64) as u64)
}

/// `sub_828E3358(out, query)`: [`find_registered`] over the 16-byte entries (count `-0x12`,
/// entries `[-4]`, kind `+0xC`).
pub(crate) fn find_registered_wide(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    cpu.r[3] = find_registered(g, cpu.r[3] as u32, cpu.r[4] as u32, 0x12, 4, 16, 0xC)?;
    Ok(())
}

/// `sub_828E3148(out, query)`: [`find_registered`] over the 12-byte entries (count `-0x16`,
/// entries `[-0xC]`, kind `+8`).
pub(crate) fn find_registered_narrow(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    cpu.r[3] = find_registered(g, cpu.r[3] as u32, cpu.r[4] as u32, 0x16, 0xC, 12, 8)?;
    Ok(())
}

/// The pointer-vector insert (eastl `vector::insert(pos, value)`) that `sub_829916E8` (any vector),
/// `sub_828DF858` (the vector at 0x830BBE20) and `sub_828DF9C0` (at 0x830BBE00) share. With room, the last word is copied up
/// one, the rest of the tail moves by `sub_82F4DC60` and `[value]` goes to `pos` (read one word
/// later when `value` lies in the moved part). When full, a block twice as big (one word for an
/// empty vector) comes from the vector allocator (`sub_823D0F70` on `+0xC`); the head, `[value]`
/// and the tail are copied into it, and the old block goes back to the current heap
/// (`sub_828AAF88`, virtual 0xC). r3 is what the last call returned.
fn insert_pointer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, vector: u64, pos_raw: u64, value_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (pos, value, at) = (pos_raw as u32, value_raw as u32, vector as u32);
    let mut end = g.u32(at.wrapping_add(4))?;
    if end != g.u32(at.wrapping_add(8))? {
        let source = if value < pos || value >= end { value_raw } else { value_raw.wrapping_add(4) };
        if end != 0 {
            let last = g.u32(end.wrapping_sub(4))?;
            g.set_u32(end, last)?;
            end = g.u32(at.wrapping_add(4))?;
        }
        let bytes = u64::from(end).wrapping_sub(4).wrapping_sub(pos_raw);
        let whole = u64::from((((bytes as u32 as i32) >> 2) as u32) << 2);
        call(cpu, g, game, 0x82F4_DC60, FRAME, &[u64::from(end).wrapping_sub(whole), pos_raw, bytes])?;
        let word = g.u32(source as u32)?;
        g.set_u32(pos, word)?;
        let end = g.u32(at.wrapping_add(4))?;
        return g.set_u32(at.wrapping_add(4), end.wrapping_add(4));
    }
    let begin = g.u32(at)?;
    let count = ((end.wrapping_sub(begin) as i32) >> 2) as u32;
    let capacity = if count == 0 { 1 } else { count << 1 };
    let (block, begin) = if capacity == 0 {
        (0, begin)
    } else {
        let block = call(cpu, g, game, 0x823D_0F70, FRAME, &[vector.wrapping_add(0xC), u64::from(capacity << 2), 0])?;
        (block, g.u32(at)?)
    };
    let head = pos_raw.wrapping_sub(u64::from(begin));
    let copied = call(cpu, g, game, 0x82F4_DC60, FRAME, &[block, u64::from(begin), head])?;
    let slot = copied.wrapping_add(u64::from((((head as u32 as i32) >> 2) as u32) << 2));
    if slot as u32 != 0 {
        let word = g.u32(value)?;
        g.set_u32(slot as u32, word)?;
    }
    let end = g.u32(at.wrapping_add(4))?;
    let tail = u64::from(end).wrapping_sub(pos_raw);
    let moved = call(cpu, g, game, 0x82F4_DC60, FRAME, &[slot.wrapping_add(4), pos_raw, tail])?;
    let old = g.u32(at)?;
    let new_end = moved.wrapping_add(u64::from((((tail as u32 as i32) >> 2) as u32) << 2));
    if old != 0 {
        let heap = call(cpu, g, game, 0x828A_AF88, FRAME, &[])?;
        let function = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
        call(cpu, g, game, function, FRAME, &[heap, u64::from(old), 0])?;
    }
    g.set_u32(at, block as u32)?;
    g.set_u32(at.wrapping_add(4), new_end as u32)?;
    g.set_u32(at.wrapping_add(8), (capacity << 2).wrapping_add(block as u32))
}

/// `sub_829916E8(vector, pos, value)`: [`insert_pointer`].
pub(crate) fn insert_vector_pointer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (vector, pos, value) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    insert_pointer(cpu, g, game, vector, pos, value)
}

/// `sub_828DF858(pos, value)`: [`insert_pointer`] on the vector at 0x830BBE20.
pub(crate) fn insert_registry_pointer_20(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (pos, value) = (cpu.r[3], cpu.r[4]);
    insert_pointer(cpu, g, game, 0xFFFF_FFFF_830B_BE20, pos, value)
}

/// `sub_828DF9C0(pos, value)`: [`insert_pointer`] on the vector at 0x830BBE00.
pub(crate) fn insert_registry_pointer_00(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (pos, value) = (cpu.r[3], cpu.r[4]);
    insert_pointer(cpu, g, game, 0xFFFF_FFFF_830B_BE00, pos, value)
}

/// Register `count` tables, each under the lock `[0x830684F0]` (`sub_82EDFEC0` with -1, then
/// `sub_82EDFF50`): `callee(k)(table, entry)` for the tables from `tables` and the entries from
/// `entries`, 8 bytes apart. Returns the results ORed together, the first `spilled` of them through
/// 32-bit frame slots (their high words dropped) as the original keeps them.
#[allow(clippy::too_many_arguments)]
fn register_tables(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, count: u64, tables: u64, entries: u64, callee: fn(u64) -> u32, spilled: u64) -> Result<()> {
    let mut all = 0u64;
    for k in 0..count {
        let function = callee(k);
        let lock = g.u32(0x8306_84F0)?;
        call(cpu, g, game, 0x82ED_FEC0, frame, &[u64::from(lock), u64::MAX])?;
        let result = call(cpu, g, game, function, frame, &[tables + 8 * k, entries + 8 * k])?;
        let lock = g.u32(0x8306_84F0)?;
        call(cpu, g, game, 0x82ED_FF50, frame, &[u64::from(lock)])?;
        all |= if k < spilled { u64::from(result as u32) } else { result };
    }
    cpu.r[3] = all;
    Ok(())
}

/// `sub_82482460()`: [`register_tables`] for the five tables from 0x8302F038 (entries from
/// 0x8302D6B4).
pub(crate) fn register_tables_5(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    register_tables(cpu, g, game, 0x90, 5, 0xFFFF_FFFF_8302_F038, 0xFFFF_FFFF_8302_D6B4, |_| 0x828E_3250, 0)
}

/// `sub_82483530()`: [`register_tables`] for the seven tables from 0x8302EEC8 (entries from
/// 0x8302D544).
pub(crate) fn register_tables_7(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    register_tables(cpu, g, game, 0xA0, 7, 0xFFFF_FFFF_8302_EEC8, 0xFFFF_FFFF_8302_D544, |_| 0x828E_3250, 0)
}

/// `sub_824832A8()`: [`register_tables`] for the twelve tables from 0x8302EF18 (entries from
/// 0x8302D594), the last one through `sub_828E3358`.
pub(crate) fn register_tables_12(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    register_tables(cpu, g, game, 0xC0, 12, 0xFFFF_FFFF_8302_EF18, 0xFFFF_FFFF_8302_D594, |k| if k == 11 { 0x828E_3358 } else { 0x828E_3250 }, 0)
}

/// `sub_82483C08()`: [`register_tables`] for the 23 tables from 0x8302EF80 (entries from
/// 0x8302D5FC): the first through `sub_828E3148`, the next seven through `sub_828E3250`, the rest
/// through `sub_828E3358`; the first five results pass through the frame.
pub(crate) fn register_tables_23(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    fn callee(k: u64) -> u32 {
        match k {
            0 => 0x828E_3148,
            1..=7 => 0x828E_3250,
            _ => 0x828E_3358,
        }
    }
    register_tables(cpu, g, game, 0x100, 23, 0xFFFF_FFFF_8302_EF80, 0xFFFF_FFFF_8302_D5FC, callee, 5)
}

/// The registry push-back (eastl `vector::push_back(value)`) that `sub_828DE928`, `sub_828DE850`,
/// `sub_828DE998` and `sub_828DE8C0` share. `value` is homed in the caller's frame (`+0x14`), as
/// the original stores it; with room the end moves up a word and takes it (a null end only moves);
/// when full, `grow` inserts it at the end: `sub_829916E8(vector, end, &value)` for `None`, else
/// that function with (end, &value). r3 keeps `value` or what the insert returned.
fn push_registry_pointer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, vector: u64, grow: Option<u32>) -> Result<()> {
    const FRAME: u32 = 0x60;
    let value = cpu.r[3];
    let home = (cpu.r[1] as u32).wrapping_add(0x14);
    g.set_u32(home, value as u32)?;
    let at = vector as u32;
    let end = g.u32(at.wrapping_add(4))?;
    if end < g.u32(at.wrapping_add(8))? {
        g.set_u32(at.wrapping_add(4), end.wrapping_add(4))?;
        if end != 0 {
            g.set_u32(end, value as u32)?;
        }
        return Ok(());
    }
    match grow {
        None => call(cpu, g, game, 0x8299_16E8, FRAME, &[vector, u64::from(end), u64::from(home)]),
        Some(function) => call(cpu, g, game, function, FRAME, &[u64::from(end), u64::from(home)]),
    }
    .map(drop)
}

/// `sub_828DE928(value)`: [`push_registry_pointer`] on the vector at 0x830BBE10.
pub(crate) fn push_registry_10(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    push_registry_pointer(cpu, g, game, 0xFFFF_FFFF_830B_BE10, None)
}

/// `sub_828DE850(value)`: [`push_registry_pointer`] on the vector at 0x830BBDF0.
pub(crate) fn push_registry_f0(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    push_registry_pointer(cpu, g, game, 0xFFFF_FFFF_830B_BDF0, None)
}

/// `sub_828DE998(value)`: [`push_registry_pointer`] on the vector at 0x830BBE00 (full: `sub_828DF9C0`).
pub(crate) fn push_registry_00(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    push_registry_pointer(cpu, g, game, 0xFFFF_FFFF_830B_BE00, Some(0x828D_F9C0))
}

/// `sub_828DE8C0(value)`: [`push_registry_pointer`] on the vector at 0x830BBE20 (full: `sub_828DF858`).
pub(crate) fn push_registry_20(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    push_registry_pointer(cpu, g, game, 0xFFFF_FFFF_830B_BE20, Some(0x828D_F858))
}

/// `sub_828DBC40(this)`: vtable 0x8231631C, then wait until the byte `+4` is set (`sub_82EE24A8(1,
/// 1)` between looks, as long as it takes, as the original does), then vtable 0x82322378.
pub(crate) fn wait_until_done(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3] as u32;
    g.set_u32(this, 0x8231_631C)?;
    while g.u8(this.wrapping_add(4))? == 0 {
        call(cpu, g, game, 0x82EE_24A8, FRAME, &[1, 1])?;
    }
    g.set_u32(this, 0x8232_2378)
}

/// `sub_82EC0A10(a, b, c, d, e)`: 0x228 bytes from the filesystem allocator `[0x8308454C]`
/// (virtual 1: size, "rw::core::filesystem::Manager::Allocate", 0, 4, 0), built by
/// `sub_82EC05C0(block, a, b, c, d, e)`; returns that object `+0x38` (the word at 0x38 when the
/// allocation failed, as the original reads it).
pub(crate) fn make_file_manager_item(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let args = [cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]];
    let allocator = g.u32(0x8308_454C)?;
    let function = g.u32(g.u32(allocator)?.wrapping_add(4))?;
    let block = call(cpu, g, game, function, FRAME, &[u64::from(allocator), 0x228, 0xFFFF_FFFF_8213_9AC4, 0, 4, 0])?;
    if block as u32 == 0 {
        cpu.r[3] = u64::from(g.u32(0x38)?);
        return Ok(());
    }
    let made = call(cpu, g, game, 0x82EC_05C0, FRAME, &[block, args[0], args[1], args[2], args[3], args[4]])?;
    cpu.r[3] = u64::from(g.u32((made as u32).wrapping_add(0x38))?);
    Ok(())
}

// The eastl sort of 8-byte pairs keyed (unsigned) by their first word: `sub_82B94998` (sort),
// `sub_82B94D68` (introsort loop), `sub_82B94FE8` (partial sort), `sub_82B952E0` (adjust heap) and
// `sub_82B94EA0` (insertion sort). Each is followed step for step, so equal keys end up in the
// original's order and every store happens as it does there.

/// `sub_82B94EA0(first, last)`: insertion sort: each pair moves down past the pairs before it whose
/// key is larger (each moved pair's key, then its value).
pub(crate) fn insertion_sort_pairs(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let (first, last) = (cpu.r[3] as u32, cpu.r[4] as u32);
    if first == last || first.wrapping_add(8) == last {
        return Ok(());
    }
    let mut i = first.wrapping_add(8);
    loop {
        let (key, value) = (g.u32(i)?, g.u32(i.wrapping_add(4))?);
        let mut hole = i;
        while hole != first {
            let previous = g.u32(hole.wrapping_sub(8))?;
            if key >= previous {
                break;
            }
            g.set_u32(hole, previous)?;
            let moved = g.u32(hole.wrapping_sub(4))?;
            g.set_u32(hole.wrapping_add(4), moved)?;
            hole = hole.wrapping_sub(8);
        }
        i = i.wrapping_add(8);
        g.set_u32(hole, key)?;
        g.set_u32(hole.wrapping_add(4), value)?;
        if i == last {
            return Ok(());
        }
    }
}

/// `sub_82B952E0(first, top, len, hole, value)`: eastl `adjust_heap`: the hole sinks to a leaf
/// through the larger children (the right one unless its key is below the left one's), takes the
/// lone left child at the end, then the pair at `value` rises from there while its key is above
/// the parent's (not past `top`).
pub(crate) fn adjust_heap_pairs(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let first = cpu.r[3] as u32;
    let (top, len, mut hole, value) = (cpu.r[4] as u32 as i32, cpu.r[5] as u32 as i32, cpu.r[6] as u32 as i32, cpu.r[7] as u32);
    let at = |i: i32| first.wrapping_add((i as u32) << 3);
    let copy = |g: &mut Guest, to: u32, from: u32| -> Result<()> {
        let key = g.u32(from)?;
        g.set_u32(to, key)?;
        let word = g.u32(from.wrapping_add(4))?;
        g.set_u32(to.wrapping_add(4), word)
    };
    let mut child = hole.wrapping_add(1) << 1;
    while child < len {
        if g.u32(at(child))? < g.u32(at(child.wrapping_sub(1)))? {
            child = child.wrapping_sub(1);
        }
        let to = at(hole);
        hole = child;
        copy(g, to, at(child))?;
        child = child.wrapping_add(1) << 1;
    }
    if child == len {
        let to = at(hole);
        hole = child.wrapping_sub(1);
        copy(g, to, at(child).wrapping_sub(8))?;
    }
    let mut parent = hole.wrapping_sub(1) >> 1;
    if hole > top {
        loop {
            let key = g.u32(at(parent))?;
            if key >= g.u32(value)? {
                break;
            }
            let to = at(hole);
            hole = parent;
            let more = parent > top;
            g.set_u32(to, key)?;
            let word = g.u32(at(parent).wrapping_add(4))?;
            g.set_u32(to.wrapping_add(4), word)?;
            parent = parent.wrapping_sub(1) >> 1;
            if !more {
                break;
            }
        }
    }
    copy(g, at(hole), value)
}

/// `sub_82B94FE8(first, middle, last)`: eastl `partial_sort`: make a heap of [first, middle), take
/// each later pair whose key is below the top into it (the top goes to the pair's place), then
/// sort the heap by popping. Every `sub_82B952E0` call gets its value from the frame's `+0x50`.
pub(crate) fn partial_sort_pairs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (first_raw, middle_raw, last_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let (first, middle, last) = (first_raw as u32, middle_raw as u32, last_raw as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let len = ((middle.wrapping_sub(first) as i32) >> 3) as u32;
    let adjust = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, top: u32, len: u32, key: u32, word: u32| -> Result<()> {
        g.set_u32(sp + 0x50, key)?;
        g.set_u32(sp + 0x54, word)?;
        call(cpu, g, game, 0x82B9_52E0, FRAME, &[first_raw, u64::from(top), u64::from(len), u64::from(top), u64::from(sp + 0x50)]).map(drop)
    };
    if len as i32 >= 2 {
        let mut parent = (len.wrapping_sub(2) as i32 >> 1) as u32;
        let mut at = first.wrapping_add(parent.wrapping_add(1) << 3);
        loop {
            at = at.wrapping_sub(8);
            let (key, word) = (g.u32(at)?, g.u32(at.wrapping_add(4))?);
            adjust(cpu, g, game, parent, len, key, word)?;
            if parent == 0 {
                break;
            }
            parent = parent.wrapping_sub(1);
        }
    }
    let mut at = middle;
    while at < last {
        let key = g.u32(at)?;
        let top = g.u32(first)?;
        if key < top {
            let word = g.u32(at.wrapping_add(4))?;
            g.set_u32(at, top)?;
            let top_word = g.u32(first.wrapping_add(4))?;
            g.set_u32(at.wrapping_add(4), top_word)?;
            adjust(cpu, g, game, 0, len, key, word)?;
        }
        at = at.wrapping_add(8);
    }
    if len as i32 > 1 {
        let mut count = len;
        let mut at = middle.wrapping_sub(8);
        loop {
            let top = g.u32(first)?;
            let (key, word) = (g.u32(at)?, g.u32(at.wrapping_add(4))?);
            g.set_u32(at, top)?;
            let top_word = g.u32(first.wrapping_add(4))?;
            g.set_u32(at.wrapping_add(4), top_word)?;
            adjust(cpu, g, game, 0, count.wrapping_sub(1), key, word)?;
            at = at.wrapping_sub(8);
            count = ((at.wrapping_add(8).wrapping_sub(first) as i32) >> 3) as u32;
            if count as i32 <= 1 {
                break;
            }
        }
    }
    Ok(())
}

/// `sub_82B94D68(first, last, depth)`: eastl `introsort_loop`: while more than 28 pairs remain and
/// depth is left, partition around the median (by key) of the first, middle and last pairs,
/// recurse on the upper part with one less depth and go on with the lower part. With no depth
/// left (exactly 0), what remains is partial-sorted (`sub_82B94FE8`); a negative depth leaves it.
pub(crate) fn introsort_pairs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let first_raw = cpu.r[3];
    let first = first_raw as u32;
    let (mut last_raw, mut depth) = (cpu.r[4], cpu.r[5]);
    loop {
        let last = last_raw as u32;
        if ((last.wrapping_sub(first) & !7) as i32) <= 0xE0 || depth as u32 as i32 <= 0 {
            break;
        }
        let count = (last.wrapping_sub(first) as i32) >> 3;
        let middle = first.wrapping_add(((count / 2) as u32) << 3);
        let (a, b, c) = (g.u32(first)?, g.u32(middle)?, g.u32(last.wrapping_sub(8))?);
        let pick = if a < b {
            if b < c { middle } else if a < c { last.wrapping_sub(8) } else { first }
        } else if a < c {
            first
        } else if b < c {
            last.wrapping_sub(8)
        } else {
            middle
        };
        let pivot = g.u32(pick)?;
        let (mut low, mut high) = (first, last);
        loop {
            let mut key = g.u32(low)?;
            while key < pivot {
                low = low.wrapping_add(8);
                key = g.u32(low)?;
            }
            high = high.wrapping_sub(8);
            while pivot < g.u32(high)? {
                high = high.wrapping_sub(8);
            }
            if low >= high {
                break;
            }
            let other = g.u32(high)?;
            let word = g.u32(low.wrapping_add(4))?;
            g.set_u32(low, other)?;
            let other_word = g.u32(high.wrapping_add(4))?;
            g.set_u32(low.wrapping_add(4), other_word)?;
            low = low.wrapping_add(8);
            g.set_u32(high, key)?;
            g.set_u32(high.wrapping_add(4), word)?;
        }
        depth = depth.wrapping_sub(1);
        call(cpu, g, game, 0x82B9_4D68, FRAME, &[u64::from(low), last_raw, depth])?;
        last_raw = u64::from(low);
    }
    if depth as u32 == 0 {
        call(cpu, g, game, 0x82B9_4FE8, FRAME, &[first_raw, last_raw, last_raw])?;
    }
    Ok(())
}

/// `sub_82B94998(first, last)`: eastl `sort`: the introsort loop (`sub_82B94D68`, depth 2·floor(log2
/// n), -2 for fewer than one pair), then the insertion sort (`sub_82B94EA0`) of the first 28 pairs
/// and the unguarded insertion of the rest, or of all when there are no more than 28.
pub(crate) fn sort_pairs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (first_raw, last_raw) = (cpu.r[3], cpu.r[4]);
    let (first, last) = (first_raw as u32, last_raw as u32);
    if first == last {
        return Ok(());
    }
    let count = (last.wrapping_sub(first) as i32) >> 3;
    let mut bits = 0u32;
    let mut rest = count;
    while rest != 0 {
        rest >>= 1;
        bits = bits.wrapping_add(1);
    }
    let depth = u64::from(bits << 1).wrapping_sub(2);
    call(cpu, g, game, 0x82B9_4D68, FRAME, &[first_raw, last_raw, depth])?;
    if count <= 0x1C {
        return call(cpu, g, game, 0x82B9_4EA0, FRAME, &[first_raw, last_raw]).map(drop);
    }
    let start = first.wrapping_add(0xE0);
    call(cpu, g, game, 0x82B9_4EA0, FRAME, &[first_raw, first_raw.wrapping_add(0xE0)])?;
    let mut i = start;
    while i != last {
        let (key, value) = (g.u32(i)?, g.u32(i.wrapping_add(4))?);
        let mut hole = i;
        let mut previous = g.u32(hole.wrapping_sub(8))?;
        while key < previous {
            g.set_u32(hole, previous)?;
            let moved = g.u32(hole.wrapping_sub(4))?;
            g.set_u32(hole.wrapping_add(4), moved)?;
            hole = hole.wrapping_sub(8);
            previous = g.u32(hole.wrapping_sub(8))?;
        }
        i = i.wrapping_add(8);
        g.set_u32(hole, key)?;
        g.set_u32(hole.wrapping_add(4), value)?;
    }
    Ok(())
}

/// `sub_824A4488(this)`: for each collection key of the Attrib class 0x8DAAF4BDCF82DA94 named by the
/// hash of "default" (`sub_82B73AC0`, gathered by `sub_828DA2C8` into a frame vector at `+0x50`):
/// the collection (class via `sub_82B6BC30`, collection via `sub_82B6DE10`, its count `+4` taken)
/// whose field 0x83A22DD9978C45DC (`sub_82B72420`; the empty field 0x830D0850 when missing) has a
/// clear first byte goes to `sub_824A4618(this, sub_824A49E0(key))`; a taken collection is
/// released (`sub_82B69978`). The vector's block then goes back to the board allocator `+0x588`.
pub(crate) fn add_default_collections(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    const CLASS: u64 = 0x8DAA_F4BD_CF82_DA94;
    let this_raw = cpu.r[3];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 0..3u32 {
        g.set_u32(sp + 0x50 + 4 * k, 0)?;
    }
    let hash = call(cpu, g, game, 0x82B7_3AC0, FRAME, &[0xFFFF_FFFF_8224_E920, 7])?;
    call(cpu, g, game, 0x828D_A2C8, FRAME, &[CLASS, hash, u64::from(sp + 0x50)])?;
    let (first, last) = (g.u32(sp + 0x50)?, g.u32(sp + 0x54)?);
    let mut at = first;
    while at != last {
        let key = g.u64(at)?;
        let database = g.u32(0x8308_4614)?;
        let class = call(cpu, g, game, 0x82B6_BC30, FRAME, &[u64::from(database), CLASS])?;
        let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, 0x82B6_DE10, FRAME, &[class, key])? };
        let mut field = 0x830D_0850u64;
        if collection as u32 != 0 {
            let count = (collection as u32).wrapping_add(4);
            let taken = g.u32(count)?.wrapping_add(1);
            g.set_u32(count, taken)?;
            let found = call(cpu, g, game, 0x82B7_2420, FRAME, &[collection, 0x83A2_2DD9_978C_45DC, 0])?;
            if found as u32 != 0 {
                field = found;
            }
        }
        if g.u8(field as u32)? == 0 {
            let key = g.u64(at)?;
            let made = call(cpu, g, game, 0x824A_49E0, FRAME, &[key])?;
            call(cpu, g, game, 0x824A_4618, FRAME, &[this_raw, made])?;
        }
        if collection as u32 != 0 {
            call(cpu, g, game, 0x82B6_9978, FRAME, &[collection])?;
        }
        at = at.wrapping_add(8);
    }
    if first != 0 {
        let capacity = g.u32(sp + 0x58)?;
        let bytes = (((capacity.wrapping_sub(first) as i32) >> 3) as u32) << 3;
        let board = g.u32(0x830C_FEEC)?;
        let holder = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
        let function = g.u32(g.u32(holder.wrapping_add(0x588))?.wrapping_add(0xC))?;
        call(cpu, g, game, function, FRAME, &[u64::from(holder) + 0x588, u64::from(first), u64::from(bytes)])?;
    }
    Ok(())
}

/// `sub_82971F00(seed, handler)`: start the message system, when both hooks `[0x83084314]` and
/// `[0x83084318]` are set (else 0). The globals around 0x8306FDA0 and 0x83084328 take their start
/// values in the original's order: the dispatch record 0x8306FDCC (0x82C5F310, then four zeros),
/// `handler`, the two callbacks 0x829716B0 / 0x829717A0, `seed`; the generator is seeded
/// (`sub_82974130(seed)`); 8 channel blocks of 0xA4 bytes from 0x8306FFE8 (0xDEADBEEF at `+0xA0`,
/// cleared head, 12 slot records of -1, -1, 0xFFFF); the tables at 0x8306FDA4, 0x8306FE20,
/// 0x8306FDE0 and 0x8306FE60; 16 queue entries of 0x14 bytes from 0x8306FEA0, each live item
/// first handed to the hook `[0x83084318]`. Returns 1.
pub(crate) fn start_message_system(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (seed, handler) = (cpu.r[3], cpu.r[4]);
    if g.u32(0x8308_4314)? == 0 || g.u32(0x8308_4318)? == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let mut hook = g.u32(0x8308_4318)?;
    g.set_u32(0x8306_FDCC, 0x82C5_F310)?;
    for offset in [4u32, 8, 0xC, 0x10] {
        g.set_u32(0x8306_FDCC + offset, 0)?;
    }
    g.set_u32(0x8306_FDA0, handler as u32)?;
    g.set_u32(0x8308_433C, 0x8297_16B0)?;
    g.set_u32(0x8306_FFE0, seed as u32)?;
    g.set_u32(0x8308_4340, 0x8297_17A0)?;
    call(cpu, g, game, 0x8297_4130, FRAME, &[seed])?;
    for block in 0..8u32 {
        let at = 0x8306_FFE8 + 0xA4 * block;
        g.set_u32(at + 0xA0, 0xDEAD_BEEF)?;
        g.set_u32(at, 0)?;
        g.set_u32(at + 4, 0)?;
        for byte in 8..0xCu32 {
            g.set_u8(at + byte, 0)?;
        }
        g.set_u32(at + 0xC, 0)?;
        let mut slot = at + 0xE;
        for _ in 0..12 {
            g.set_u32(slot + 2, 0xFFFF_FFFF)?;
            g.set_u16(slot + 0xA, 0xFFFF)?;
            g.set_u32(slot + 6, 0xFFFF_FFFF)?;
            slot += 0xC;
            g.set_u16(slot, 0)?;
        }
    }
    g.set_u32(0x8306_FDC4, 0)?;
    for k in 0..8u32 {
        g.set_u32(0x8306_FDA4 + 4 * k, 0)?;
    }
    for k in 0..8u32 {
        g.set_u32(0x8306_FE20 + 8 * k, 0)?;
        g.set_u32(0x8306_FE24 + 8 * k, 0)?;
    }
    for k in 0..8u32 {
        g.set_u16(0x8306_FDE0 + 8 * k, 0xFFFF)?;
        g.set_u32(0x8306_FDE4 + 8 * k, 0)?;
    }
    for at in [0x8308_432Cu32, 0x8308_4334, 0x8308_4338, 0x8308_4330] {
        g.set_u32(at, 0)?;
    }
    for k in 0..8u32 {
        g.set_u32(0x8306_FE60 + 4 * k, 0)?;
        g.set_u32(0x8306_FE80 + 4 * k, 0xFFFF_FFFF)?;
    }
    for entry in 0..16u32 {
        let at = 0x8306_FEA4 + 0x14 * entry;
        let item = g.u32(at + 8)?;
        g.set_u8(at + 2, 0)?;
        g.set_u16(at, 0)?;
        g.set_u32(at - 4, 0)?;
        g.set_u32(at + 4, 0)?;
        g.set_u32(at + 0xC, 0xDEAD_BEEF)?;
        g.set_u8(at + 3, 0xFF)?;
        if item != 0 && hook != 0 {
            let function = g.u32(0x8308_4318)?;
            call(cpu, g, game, function, FRAME, &[u64::from(item)])?;
            hook = g.u32(0x8308_4318)?;
        }
        g.set_u32(at + 8, 0)?;
    }
    g.set_u32(0x8306_FDC8, 0)?;
    g.set_u16(0x8306_FD9C, 0)?;
    g.set_u32(0x8308_4328, 0x0178_9A34)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82495288(this, context)`: schedule the object's two timed events and reset its slots. Each
/// event is built in the frame (`+0x60`, 0x34 bytes cleared by `sub_82AE8798`: callback, `this`,
/// 0x823D0F58 at `+0x20`, the key at `+0x24`, the next id from the counter 0x82FCB154 at `+0x28`,
/// 0 at `+0x2C`), with `[context+4]` at the frame's `+0x50`, and scheduled (`sub_82B93A30`) under
/// the context's lock (`+0x10`); the result goes to `sub_82380948(this+0x10 or +0x14, ...)`. The
/// first event calls 0x824955A8 with key 0x34FF4A33, the second 0x82495E18 with 0xB705E93B. Then
/// ten 0x20-byte slots from `+0x20` ({0, 5, 0, 0, 1.0, three zero bytes}), `sub_82495F10(this)`,
/// and the bytes `+0x16C` and `+0x174`, `+0x170` and the float `+0x160` cleared.
pub(crate) fn start_object_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    const ONE: u32 = 0x3F80_0000;
    let (this_raw, context_raw) = (cpu.r[3], cpu.r[4]);
    let (this, context) = (this_raw as u32, context_raw as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let lock = context_raw.wrapping_add(0x10);
    for (callback, key, player) in [(0x8249_55A8u32, 0x34FF_4A33u32, 0x10u64), (0x8249_5E18, 0xB705_E93B, 0x14)] {
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[lock])?;
        let time = g.u32(context.wrapping_add(4))?;
        g.set_u32(sp + 0x84, 0)?;
        call(cpu, g, game, 0x82AE_8798, FRAME, &[u64::from(sp + 0x60), 0, 0x34])?;
        let id = g.u32(0x82FC_B154)?;
        g.set_u32(sp + 0x64, this)?;
        g.set_u32(sp + 0x50, time)?;
        g.set_u32(sp + 0x8C, 0)?;
        g.set_u32(sp + 0x80, 0x823D_0F58)?;
        g.set_u32(sp + 0x84, key)?;
        g.set_u32(sp + 0x60, callback)?;
        g.set_u32(sp + 0x88, id)?;
        g.set_u32(0x82FC_B154, id.wrapping_add(1))?;
        let event = call(cpu, g, game, 0x82B9_3A30, FRAME, &[u64::from(sp + 0x60), u64::from(sp + 0x50)])?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[lock])?;
        call(cpu, g, game, 0x8238_0948, FRAME, &[this_raw.wrapping_add(player), event])?;
    }
    for slot in 0..10u32 {
        let at = this.wrapping_add(0x20 + 0x20 * slot);
        g.set_u64(at, 0)?;
        g.set_u32(at.wrapping_add(8), 5)?;
        g.set_u32(at.wrapping_add(0xC), 0)?;
        g.set_u32(at.wrapping_add(0x10), 0)?;
        g.set_u32(at.wrapping_add(0x14), ONE)?;
        for byte in 0x18..0x1Bu32 {
            g.set_u8(at.wrapping_add(byte), 0)?;
        }
    }
    call(cpu, g, game, 0x8249_5F10, FRAME, &[this_raw])?;
    g.set_u8(this.wrapping_add(0x16C), 0)?;
    g.set_u32(this.wrapping_add(0x170), 0)?;
    g.set_u8(this.wrapping_add(0x174), 0)?;
    g.set_u32(this.wrapping_add(0x160), 0)
}

/// `sub_824A6C58(this)`: fill the four cast tables of `this` from the Attrib class
/// 0x9C1F48F5D637E275. Per cast ("maincast", "livingworld", "cameraman", "announcer", in that
/// order): its table of `last + 1` keys is cleared; the class's keys named by the cast's hash
/// (`sub_82B73AC0`) are gathered (`sub_828D9FC0`) into the frame vector at `+0x50`; each key's
/// collection (found as in `sub_824A4488`, taken and released around the lookup) gives the cast's
/// field (the empty field 0x830D0850 when missing), and a value below the cast's limit is looked up
/// (binary search, signed) in the cast's sorted id list: the key goes to the table slot of the id's
/// index, slot 0 when the id is not listed. The vector's block then goes back to the board
/// allocator `+0x588`.
pub(crate) fn fill_cast_tables(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    const CLASS: u64 = 0x9C1F_48F5_D637_E275;
    // (name, its length, field, limit, sorted ids, last index, table offset in `this`)
    const CASTS: [(u64, u64, u64, i32, u32, i32, u32); 4] = [
        (0xFFFF_FFFF_8224_E988, 8, 0x0AAB_37BD_4EDC_0E9C, 0x126, 0x8224_CB80, 0x48, 0x610),
        (0xFFFF_FFFF_8224_E994, 0xB, 0xDA6D_AA7F_751F_F754, 0x207E, 0x8224_CCB8, 0x50, 0x388),
        (0xFFFF_FFFF_8224_E9A0, 9, 0x390A_B006_B377_28C8, 0x81DD, 0x8224_C9C8, 0x2C, 0x220),
        (0xFFFF_FFFF_8224_E9AC, 9, 0x5CBC_DEC8_6563_A5CD, 0x60B0, 0x8224_CA80, 0x3E, 0x28),
    ];
    let this = cpu.r[3] as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let mut begin = 0u32;
    for (k, (name, length, field_key, limit, ids, last, table)) in CASTS.into_iter().enumerate() {
        let table = this.wrapping_add(table);
        for slot in 0..=last as u32 {
            g.set_u64(table.wrapping_add(8 * slot), 0)?;
        }
        if k == 0 {
            for word in 0..3u32 {
                g.set_u32(sp + 0x50 + 4 * word, 0)?;
            }
        }
        let hash = call(cpu, g, game, 0x82B7_3AC0, FRAME, &[name, length])?;
        call(cpu, g, game, 0x828D_9FC0, FRAME, &[CLASS, hash, u64::from(sp + 0x50)])?;
        let end = g.u32(sp + 0x54)?;
        begin = g.u32(sp + 0x50)?;
        let mut at = begin;
        while at != end {
            let key = g.u64(at)?;
            let database = g.u32(0x8308_4614)?;
            let class = call(cpu, g, game, 0x82B6_BC30, FRAME, &[u64::from(database), CLASS])?;
            let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, 0x82B6_DE10, FRAME, &[class, key])? };
            let mut field = 0x830D_0850u32;
            if collection as u32 != 0 {
                let count = (collection as u32).wrapping_add(4);
                let taken = g.u32(count)?.wrapping_add(1);
                g.set_u32(count, taken)?;
                let found = call(cpu, g, game, 0x82B7_2420, FRAME, &[collection, field_key, 0])?;
                if found as u32 != 0 {
                    field = found as u32;
                }
            }
            let value = g.u32(field)? as i32;
            if value < limit {
                let (mut low, mut high, mut index) = (0i32, last, 0i32);
                loop {
                    let middle = (low + high) / 2;
                    let id = g.u32(ids.wrapping_add(4 * middle as u32))? as i32;
                    if value == id {
                        index = middle;
                        break;
                    }
                    if value > id {
                        low = middle + 1;
                    } else {
                        high = middle - 1;
                    }
                    if low > high {
                        break;
                    }
                }
                let key = g.u64(at)?;
                g.set_u64(table.wrapping_add(8 * index as u32), key)?;
            }
            if collection as u32 != 0 {
                call(cpu, g, game, 0x82B6_9978, FRAME, &[collection])?;
            }
            at = at.wrapping_add(8);
        }
    }
    if begin != 0 {
        let capacity = g.u32(sp + 0x58)?;
        let bytes = (((capacity.wrapping_sub(begin) as i32) >> 3) as u32) << 3;
        let board = g.u32(0x830C_FEEC)?;
        let holder = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
        let function = g.u32(g.u32(holder.wrapping_add(0x588))?.wrapping_add(0xC))?;
        call(cpu, g, game, function, FRAME, &[u64::from(holder) + 0x588, u64::from(begin), u64::from(bytes)])?;
    }
    Ok(())
}

/// `sub_8248D2A0()`: push 0x8302CD1C and the thirteen 12-byte records from 0x8302CD80 onto the
/// registry vector at 0x830BBE00 (`sub_828DE998`).
pub(crate) fn push_registry_00_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    call(cpu, g, game, 0x828D_E998, FRAME, &[0xFFFF_FFFF_8302_CD1C])?;
    for k in 0..13u64 {
        call(cpu, g, game, 0x828D_E998, FRAME, &[0xFFFF_FFFF_8302_CD80 + 0xC * k])?;
    }
    Ok(())
}

/// `sub_8248D1D8()`: push the fourteen 16-byte records from 0x8302CE1C onto the registry vector at
/// 0x830BBE20 (`sub_828DE8C0`).
pub(crate) fn push_registry_20_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    for k in 0..14u64 {
        call(cpu, g, game, 0x828D_E8C0, FRAME, &[0xFFFF_FFFF_8302_CE1C + 0x10 * k])?;
    }
    Ok(())
}

/// `sub_82B47910(owner, count, stride, base, holder, flags)`: allocate an item block from the
/// holder's allocator (`[holder+0x24]`, virtual 4, alignment 16): a header rounded so that `count`
/// 32-byte entries fit after it (`(count * 32 + 0x47) & !15` bytes) plus `count * stride` bytes of
/// data, 0x34 bytes when that is 0. The block: `+0` holder, `+4` the entries (8-aligned from
/// `+0x3B`), `+8`, `+0x14` and `+0x24` 0, `+0x20` "Unknown", byte `+0x28` 3, `+0x2C` owner, byte
/// `+0x30` count, byte `+0x31` 0. Each entry gets a cleared byte `+0x1A` and half `+0x18`, and at
/// `+0x14` the item `sub_82EC0A10(base + 3, data, stride, flags, 1)` makes over its `stride` bytes
/// of the 16-aligned data after the entries. The block's link `+0xC` then heads the list at
/// 0x830BDEDC (`+0x10` cleared, the old head's back link `+4` set). Returns the block, 0 when the
/// allocation fails.
pub(crate) fn make_item_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (owner, count, stride, base, holder, flags) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5], cpu.r[6], cpu.r[7] as u32, cpu.r[8]);
    let spread = count << 5;
    let product = (count as i32 as i64).wrapping_mul(stride as u32 as i32 as i64) as u64;
    let mut size = product.wrapping_add(u64::from(spread.wrapping_add(0x47) & 0xFFFF_FFF0));
    if size as u32 == 0 {
        size = 0x34;
    }
    let allocator = g.u32(holder.wrapping_add(0x24))?;
    let function = g.u32(g.u32(allocator)?.wrapping_add(4))?;
    let block_raw = call(cpu, g, game, function, FRAME, &[u64::from(allocator), size, 0, 0, 0x10, 0])?;
    let block = block_raw as u32;
    if block == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let entries = block.wrapping_add(0x3B) & 0xFFFF_FFF8;
    g.set_u32(block.wrapping_add(0x14), 0)?;
    g.set_u32(block.wrapping_add(0x20), 0x820E_D908)?;
    g.set_u32(block.wrapping_add(0x24), 0)?;
    g.set_u8(block.wrapping_add(0x28), 3)?;
    g.set_u32(block.wrapping_add(4), entries)?;
    g.set_u32(block, holder)?;
    g.set_u32(block.wrapping_add(8), 0)?;
    g.set_u8(block.wrapping_add(0x30), count as u8)?;
    g.set_u32(block.wrapping_add(0x2C), owner as u32)?;
    g.set_u8(block.wrapping_add(0x31), 0)?;
    let mut data = u64::from(entries.wrapping_add(spread).wrapping_add(0xF) & 0xFFFF_FFF0);
    if count as i32 > 0 {
        let (mut remaining, mut offset) = (count, 0u32);
        loop {
            let entry = g.u32(block.wrapping_add(4))?.wrapping_add(offset);
            g.set_u8(entry.wrapping_add(0x1A), 0)?;
            let entry = g.u32(block.wrapping_add(4))?.wrapping_add(offset);
            g.set_u16(entry.wrapping_add(0x18), 0)?;
            let item = call(cpu, g, game, 0x82EC_0A10, FRAME, &[base.wrapping_add(3), data, stride, flags, 1])?;
            let entry = g.u32(block.wrapping_add(4))?.wrapping_add(offset);
            g.set_u32(entry.wrapping_add(0x14), item as u32)?;
            remaining = remaining.wrapping_sub(1);
            data = data.wrapping_add(stride);
            offset = offset.wrapping_add(0x20);
            if remaining == 0 {
                break;
            }
        }
    }
    let link = block.wrapping_add(0xC);
    let head = g.u32(0x830B_DEDC)?;
    g.set_u32(block.wrapping_add(0x10), 0)?;
    g.set_u32(link, head)?;
    let head = g.u32(0x830B_DEDC)?;
    if head != 0 {
        g.set_u32(head.wrapping_add(4), link)?;
    }
    g.set_u32(0x830B_DEDC, link)?;
    cpu.r[3] = block_raw;
    Ok(())
}

/// `sub_8248CE88()`: push 46 records onto the registry vector at 0x830BBE10 (`sub_828DE928`), then
/// 22 onto the one at 0x830BBDF0 (`sub_828DE850`), in the original's order.
pub(crate) fn push_registry_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    const REGISTRY_10: [u32; 46] = [
        0x8302_D100, 0x8302_D0D0, 0x8302_D120, 0x8302_D0F0, 0x8302_D0E0, 0x8302_D110, 0x8302_D210, 0x8302_D130,
        0x8302_D140, 0x8302_D150, 0x8302_D160, 0x8302_D170, 0x8302_D180, 0x8302_D190, 0x8302_D1A0, 0x8302_D1C0,
        0x8302_D1B0, 0x8302_D1D0, 0x8302_D1E0, 0x8302_D1F0, 0x8302_D200, 0x8302_D220, 0x8302_D230, 0x8302_D240,
        0x8302_D250, 0x8302_D260, 0x8302_D270, 0x8302_D280, 0x8302_D290, 0x8302_D2A0, 0x8302_D2B0, 0x8302_D2C0,
        0x8302_D2D0, 0x8302_D2E0, 0x8302_D2F0, 0x8302_D300, 0x8302_D310, 0x8302_D320, 0x8302_D330, 0x8302_D340,
        0x8302_D350, 0x8302_D360, 0x8302_D370, 0x8302_D380, 0x8302_D390, 0x8302_D3A0,
    ];
    const REGISTRY_F0: [u32; 22] = [
        0x8302_CF90, 0x8302_CFC0, 0x8302_CFE0, 0x8302_CF70, 0x8302_CF80, 0x8302_D000, 0x8302_D010, 0x8302_CFF0,
        0x8302_CFA0, 0x8302_CFB0, 0x8302_CFD0, 0x8302_D020, 0x8302_D030, 0x8302_D040, 0x8302_D050, 0x8302_D060,
        0x8302_D070, 0x8302_D080, 0x8302_D0A0, 0x8302_D090, 0x8302_D0C0, 0x8302_D0B0,
    ];
    for record in REGISTRY_10 {
        call(cpu, g, game, 0x828D_E928, FRAME, &[0xFFFF_FFFF_0000_0000 | u64::from(record)])?;
    }
    for record in REGISTRY_F0 {
        call(cpu, g, game, 0x828D_E850, FRAME, &[0xFFFF_FFFF_0000_0000 | u64::from(record)])?;
    }
    Ok(())
}

/// `sub_828DC158(this, name, group, index, owner, slot)`: the 100-byte bank record
/// `group * 40 + index` of `this` (from `+0xC`). A record whose state `+0` is 1 (loaded) gets its
/// use count `+8` raised. Otherwise the file `name` is read (`sub_8298F430([0x830CFEE4], name, 1,
/// 16, request, the board allocator [0x83036220])`) through the request in the frame (`+0x50`:
/// 0x8231631C, the done byte, data, size), waited for (`sub_82EE24A8(1, 1)` until the done byte is
/// set) and the record filled: state and use count 1, data `+0x4C`, size `+0x50`, `name` (63
/// characters, `sub_82F4DE20`) at `+0xC` with byte `+0x4B` cleared, `owner` at `+4`; then the bank
/// is placed (`sub_828DC660(this, record, slot)`) and the request's wait run (`sub_828DBC40`).
/// Returns the record's data `+0x4C`.
pub(crate) fn load_bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (this, name, group, index, owner, slot) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7], cpu.r[8]);
    let row = u64::from((group as u32).wrapping_mul(5) << 3);
    let record_raw = row.wrapping_add(index).wrapping_mul(100).wrapping_add(this).wrapping_add(0xC);
    let record = record_raw as u32;
    if g.u32(record)? == 1 {
        let uses = g.u32(record.wrapping_add(8))?.wrapping_add(1);
        cpu.r[3] = u64::from(g.u32(record.wrapping_add(0x4C))?);
        return g.set_u32(record.wrapping_add(8), uses);
    }
    let request = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    g.set_u32(request, 0x8231_631C)?;
    g.set_u8(request + 4, 0)?;
    g.set_u32(request + 8, 0)?;
    let board = g.u32(0x830C_FEEC)?;
    let fs = g.u32(0x830C_FEE4)?;
    let base = g.u32(board.wrapping_add(4))?;
    let which = g.u32(0x8303_6220)?;
    let holder = g.u32(base.wrapping_add(0xC1B4))?;
    let allocator = u64::from(holder).wrapping_add(u64::from(which).wrapping_mul(0x6C)).wrapping_add(0xC);
    call(cpu, g, game, 0x8298_F430, FRAME, &[u64::from(fs), name, 1, 0x10, u64::from(request), allocator])?;
    while g.u8(request + 4)? == 0 {
        call(cpu, g, game, 0x82EE_24A8, FRAME, &[1, 1])?;
    }
    let (data, size) = (g.u32(request + 8)?, g.u32(request + 0xC)?);
    g.set_u32(record, 1)?;
    g.set_u32(record.wrapping_add(8), 1)?;
    g.set_u32(record.wrapping_add(0x4C), data)?;
    g.set_u32(record.wrapping_add(0x50), size)?;
    call(cpu, g, game, 0x82F4_DE20, FRAME, &[record_raw.wrapping_add(0xC), name, 0x3F])?;
    g.set_u32(record.wrapping_add(4), owner as u32)?;
    g.set_u8(record.wrapping_add(0x4B), 0)?;
    call(cpu, g, game, 0x828D_C660, FRAME, &[this, record_raw, slot])?;
    call(cpu, g, game, 0x828D_BC40, FRAME, &[u64::from(request)])?;
    cpu.r[3] = u64::from(g.u32(record.wrapping_add(0x4C))?);
    Ok(())
}

/// `sub_824859B0(this)`: load and install the audio projects, registering their tables. Each
/// project (`sub_8298ED88(path, [0x830CFDBC] + 0x70, 0, 1, 16)`) is kept at its offset of `this`,
/// installed (`sub_828E2818`) and followed by its registration: a function called with the
/// registers the install leaves, or `sub_828E3250(table, entry)` pairs, each under the lock
/// `[0x830684F0]` (`sub_82EDFEC0` with -1, then `sub_82EDFF50`).
pub(crate) fn load_audio_projects(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const HIGH: u64 = 0xFFFF_FFFF_0000_0000;
    enum Then {
        Call(u32),
        Register(&'static [(u32, u32)]),
    }
    const PROJECTS: [(u32, u32, Then); 9] = [
        (0x8224_CDFC, 0x1F8, Then::Call(0x8248_2780)), // SK8_AEMS_skateboard
        (0x8224_CEE4, 0x200, Then::Call(0x8248_3530)), // SK8_AEMS_Foley
        (0x8224_CF04, 0x204, Then::Call(0x8248_32A8)), // Sk8_Emitters_Project
        (0x8224_CF28, 0x208, Then::Register(&[(0x8302_EF78, 0x8302_D5F4)])), // SK8_AEMS_rolling
        (0x8224_CF48, 0x1FC, Then::Register(&[(0x8302_EF00, 0x8302_D57C), (0x8302_EF08, 0x8302_D584), (0x8302_EF10, 0x8302_D58C)])), // AEMS_TRAFFIC
        (0x8224_CF64, 0x20C, Then::Register(&[(0x8302_EEB0, 0x8302_D52C), (0x8302_EEB8, 0x8302_D534), (0x8302_EEC0, 0x8302_D53C)])), // SK8_AEMS_Crowds
        (0x8224_CF84, 0x210, Then::Call(0x8248_3C08)), // Sk8_AEMS_MoveableObjects
        (0x8224_CFAC, 0x214, Then::Call(0x8248_2460)), // Sk8_moments
        (0x8224_CFC8, 0x218, Then::Register(&[(0x8302_F060, 0x8302_D6DC)])), // AEMS_Calibrate
    ];
    let this = cpu.r[3] as u32;
    for (path, offset, then) in PROJECTS {
        let allocator = u64::from(g.u32(0x830C_FDBC)?) + 0x70;
        let project = call(cpu, g, game, 0x8298_ED88, FRAME, &[HIGH | u64::from(path), allocator, 0, 1, 0x10])?;
        g.set_u32(this.wrapping_add(offset), project as u32)?;
        call(cpu, g, game, 0x828E_2818, FRAME, &[project])?;
        match then {
            Then::Call(function) => {
                call(cpu, g, game, function, FRAME, &[])?;
            }
            Then::Register(pairs) => {
                for &(table, entry) in pairs {
                    let lock = g.u32(0x8306_84F0)?;
                    call(cpu, g, game, 0x82ED_FEC0, FRAME, &[u64::from(lock), u64::MAX])?;
                    call(cpu, g, game, 0x828E_3250, FRAME, &[HIGH | u64::from(table), HIGH | u64::from(entry)])?;
                    let lock = g.u32(0x8306_84F0)?;
                    call(cpu, g, game, 0x82ED_FF50, FRAME, &[u64::from(lock)])?;
                }
            }
        }
    }
    Ok(())
}

/// `sub_828EB9A8(this)`: reset the object. An existing `+0x10` is renewed
/// (`sub_82AD6BA0(it, 1500, this + 0x20)`); otherwise the bounds at `+0x20` / `+0x30` become
/// (-1, -1, -1, 0) / (1, 1, 1, 0), each widened outwards by the span times the margin at 0x822F8F6C
/// (built in the frame and moved through the vector unit as the original does). Then `+0x17B0` is
/// cleared, `+0x17B8` takes `+0x17B4` and the 0x1770 bytes from `+0x40` are cleared
/// (`sub_82F52040`).
pub(crate) fn reset_bounds(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{load_single, store_single};
    use crate::vmx;
    use core::arch::x86_64::*;
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let old = g.u32(this.wrapping_add(0x10))?;
    if old != 0 {
        let renewed = call(cpu, g, game, 0x82AD_6BA0, FRAME, &[u64::from(old), 0x5DC, this_raw.wrapping_add(0x20)])?;
        g.set_u32(this.wrapping_add(0x10), renewed as u32)?;
    } else {
        let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
        let minus_one = load_single(g, 0x8216_DEE0)?;
        for k in 0..3u32 {
            store_single(g, sp + 0x50 + 4 * k, minus_one)?;
        }
        g.set_u32(sp + 0x5C, 0)?;
        let one = load_single(g, 0x8231_A844)?;
        for k in 0..3u32 {
            store_single(g, sp + 0x60 + 4 * k, one)?;
        }
        g.set_u32(sp + 0x6C, 0)?;
        let (low_at, high_at) = (this.wrapping_add(0x20), this.wrapping_add(0x30));
        unsafe {
            let low = vmx::lvx128_ps(g, sp + 0x50)?;
            vmx::stvx128_ps(g, low_at, low)?;
            let high = vmx::lvx128_ps(g, sp + 0x60)?;
            vmx::stvx128_ps(g, high_at, high)?;
            let low = vmx::lvx128_ps(g, low_at)?;
            let margin = _mm_castsi128_ps(_mm_shuffle_epi32::<{ vmx::SPLAT_W0 }>(vmx::lvlx128(g, 0x822F_8F6C)?));
            let widen = vmx::vmulfp(vmx::vsubfp(high, low), margin);
            vmx::stvx128_ps(g, low_at, vmx::vsubfp(low, widen))?;
            vmx::stvx128_ps(g, high_at, vmx::vaddfp(high, widen))?;
        }
    }
    g.set_u32(this.wrapping_add(0x17B0), 0)?;
    let kept = g.u32(this.wrapping_add(0x17B4))?;
    g.set_u32(this.wrapping_add(0x17B8), kept)?;
    call(cpu, g, game, 0x82F5_2040, FRAME, &[this_raw.wrapping_add(0x40), 0, 0x1770]).map(drop)
}

/// `sub_82F36C08(initial, max, waitable, counted, context, align, alloc, free)`: create a lock-free
/// queue ("LfQu", 0x4C665175 at `+0x40`). The allocator record {align (1 for 0), context, alloc,
/// free}, built in the frame, needs both functions and a power-of-two alignment, else 0. The 0x60
/// bytes come from `sub_82F367C8(record, &block, 0x60, &cookie)`: the first 0x50 cleared, the
/// record copied to `+0x50` (`+0x48` points at it), the block at `+0x44`, the cookie at `+0x3C`.
/// `initial` is clamped to [16, 0x1000000] and to `max` (itself clamped to 0x7FFFFFE; a `max` not
/// above 0 means unlimited: -1 and no count semaphore); they go to `+0x30` / `+0x34`. The semaphores
/// `+0x24` (`waitable`) and `+0x1C` (`counted`) come from `sub_82F38388`. The nodes (16 bytes, the
/// count taken from the maximum `+0x34` unless unlimited, added to `+0x38`) come from
/// `sub_82F36888(record, +0x28, bytes, +0x3C)`; all but the first go on the free list `+0` (a tagged
/// head: the node in the high word, a 31-bit counter in the low; each node's `+8` the old head's
/// node), the count `+0x18` is raised by them (waiters on `+0x1C` released through `sub_82F383A8`),
/// and the first node becomes the dummy at the head `+8` and the tail `+0x10` (the count lowered by
/// one when counted). The interpreter runs one thread, so every reservation holds. A failure closes
/// the semaphores made and frees the block ([`queue_failed`]). Returns the queue or 0.
pub(crate) fn create_queue(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let (initial, max, waitable, counted) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let (context, align, alloc, free) = (cpu.r[7] as u32, cpu.r[8] as u32, cpu.r[9] as u32, cpu.r[10] as u32);
    let align = if align == 0 { 1 } else { align };
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let record = sp + 0x60;
    for (k, word) in [align, context, alloc, free].into_iter().enumerate() {
        g.set_u32(record + 4 * k as u32, word)?;
    }
    if alloc == 0 || free == 0 || align.wrapping_sub(1) & align != 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    g.set_u32(sp + 0x50, 0)?;
    let queue_raw = call(cpu, g, game, 0x82F3_67C8, FRAME, &[u64::from(record), u64::from(sp + 0x58), 0x60, u64::from(sp + 0x50)])?;
    let queue = queue_raw as u32;
    if queue == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let at = |offset: u32| queue.wrapping_add(offset);
    for k in 0..10u32 {
        g.set_u64(at(8 * k), 0)?;
    }
    let block = g.u32(sp + 0x58)?;
    for k in 0..4u32 {
        let word = g.u32(record + 4 * k)?;
        g.set_u32(at(0x50 + 4 * k), word)?;
    }
    g.set_u32(at(0x44), block)?;
    let cookie = g.u32(sp + 0x50)?;
    g.set_u32(at(0x3C), cookie)?;
    g.set_u32(at(0x48), at(0x50))?;
    let mut initial = (initial as i32).clamp(0x10, 0x0100_0000);
    let mut max = max as i32;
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
    for (wanted, offset) in [(waitable as u32 != 0, 0x24u32), (counted, 0x1C)] {
        if wanted {
            let old = g.u32(at(offset))?;
            let made = call(cpu, g, game, 0x82F3_8388, FRAME, &[u64::from(old)])?;
            g.set_u32(at(offset), made as u32)?;
            if made as u32 == 0 {
                return queue_failed(cpu, g, game, queue, block);
            }
        }
    }
    let mut count = g.u32(at(0x30))? as i32;
    let left = g.u32(at(0x34))? as i32;
    if left == 0 {
        return queue_failed(cpu, g, game, queue, block);
    }
    if left > 0 {
        count = count.min(left);
        g.set_u32(at(0x34), left.wrapping_sub(count) as u32)?;
    }
    let bytes = (count as u32) << 4;
    let record_at = g.u32(at(0x48))?;
    let nodes = call(cpu, g, game, 0x82F3_6888, FRAME, &[u64::from(record_at), queue_raw.wrapping_add(0x28), u64::from(bytes), queue_raw.wrapping_add(0x3C)])?;
    if nodes as u32 == 0 {
        g.set_u32(at(0x34), 0)?;
        return queue_failed(cpu, g, game, queue, block);
    }
    let made = g.u32(at(0x38))?.wrapping_add(count as u32);
    g.set_u32(at(0x38), made)?;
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
        return queue_failed(cpu, g, game, queue, block);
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

/// [`create_queue`]'s failure: close the semaphores `+0x24` and `+0x1C` that were made
/// (`sub_82F383A0`), free the block through the record `[+0x48]` (its `free(context, block)`; with no
/// record the original's error path, `sub_82EE5B28` twice and `sub_82EE4F50(r3, 0, block)`), and
/// return 0.
fn queue_failed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, queue: u32, block: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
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

/// `sub_825E7578(this)`: `sub_82F38050(record, this)` with a record built in the frame (`+0x50`,
/// 0x34 bytes cleared through `+0x83`: the size 0x34 at `+0x1C`, the callbacks 0x825E75F0 and
/// 0x825E7628 at `+0x28` / `+0x2C`). Returns `this`.
pub(crate) fn init_from_callbacks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this = cpu.r[3];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 0..6u32 {
        g.set_u64(sp + 0x50 + 8 * k, 0)?;
    }
    g.set_u32(sp + 0x80, 0)?;
    g.set_u32(sp + 0x6C, 0x34)?;
    g.set_u32(sp + 0x78, 0x825E_75F0)?;
    g.set_u32(sp + 0x7C, 0x825E_7628)?;
    call(cpu, g, game, 0x82F3_8050, FRAME, &[u64::from(sp + 0x50), this])?;
    cpu.r[3] = this;
    Ok(())
}

/// `sub_824A12B8(this, ...)`: construct the swap-bank object: the base (`sub_828E9B10`, given this
/// function's other arguments as they are), the vtable
/// 0x822FBDC8, its fields cleared (the four floats from `+0xE0` to 0.0, `+0x104` -1, `+0x648` 3),
/// then the 0x3E800-byte "SwapBank" block (`sub_828AAC28(size, [0x83036220], name, 1)`) handed to
/// `sub_828DCA10([0x830CFDCC], block, 0xC800, 5, 1)`, whose result goes to `+0x104`; five slots get
/// -1 at `+0x620`, 0 at `+0x634` and a cleared byte `+0x11D` (0x100 apart). Returns `this`.
pub(crate) fn construct_swap_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{load_single, store_single};
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    call(cpu, g, game, 0x828E_9B10, FRAME, &[this_raw])?;
    g.set_u32(at(0xC0), 0)?;
    g.set_u32(at(0), 0x822F_BDC8)?;
    g.set_u32(at(0xD0), 0)?;
    let zero = load_single(g, 0x8216_5A10)?;
    store_single(g, at(0xE0), zero)?;
    g.set_u64(at(0xD8), 0)?;
    for offset in [0xE4u32, 0xE8, 0xEC] {
        store_single(g, at(offset), zero)?;
    }
    g.set_u64(at(0x110), 0)?;
    g.set_u32(at(0x100), 0)?;
    g.set_u32(at(0x104), 0xFFFF_FFFF)?;
    g.set_u64(at(0x108), 0)?;
    g.set_u32(at(0x118), 0)?;
    g.set_u8(at(0x11C), 0)?;
    g.set_u32(at(0x648), 3)?;
    let which = g.u32(0x8303_6220)?;
    let banks = g.u32(0x830C_FDCC)?;
    let block = call(cpu, g, game, 0x828A_AC28, FRAME, &[0x3_E800, u64::from(which), 0xFFFF_FFFF_8217_4AFC, 1])?;
    let pool = call(cpu, g, game, 0x828D_CA10, FRAME, &[u64::from(banks), block, 0xC800, 5, 1])?;
    g.set_u32(at(0x104), pool as u32)?;
    for k in 0..5u32 {
        g.set_u32(at(0x620 + 4 * k), 0xFFFF_FFFF)?;
        g.set_u8(at(0x11D + 0x100 * k), 0)?;
        g.set_u32(at(0x634 + 4 * k), 0)?;
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824869D0()`: load the two metal banks through [`load_bank`] on `[0x830CFDCC]`: the bank
/// named by the field 0xD350CEE3E48B9C26 of the Attrib collection `sub_82B69B08(0x11A631878B239355,
/// 0xD7EDBD362D7D2152)` (taken into the frame by `sub_82B6CC78`; the empty field 0x830D0850 when
/// missing) as record (0, 1) owner 2 slot 0, and "data/audio/Skate_Metal.bnk" as (0, 2) owner 2
/// slot 1; the collection is then released (`sub_82B69978`).
pub(crate) fn load_metal_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let found = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x11A6_3187_8B23_9355, 0xD7ED_BD36_2D7D_2152])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(sp + 0x50), found])?;
    let collection = g.u32(sp + 0x50)?;
    let mut field = 0x830D_0850u32;
    if collection != 0 {
        let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0xD350_CEE3_E48B_9C26, 0])?;
        if at as u32 != 0 {
            field = at as u32;
        }
    }
    let name = g.u32(field)?;
    let banks = g.u32(0x830C_FDCC)?;
    call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(banks), u64::from(name), 0, 1, 2, 0])?;
    let banks = g.u32(0x830C_FDCC)?;
    call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(banks), 0xFFFF_FFFF_8224_CFF8, 0, 2, 2, 1])?;
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_82F38050(attributes, out)`: create a lock-free queue from its attributes (0x34 bytes, the
/// size at `+0x1C`) into `[out]`. No `out`, a wrong size, or an allocator `+0x28` without its free
/// `+0x2C` gives E_INVALIDARG (0x80070057); `[out]` is cleared first. No attributes: [`create_queue`]
/// with the defaults (0, 0, no semaphores, context 0, alignment 16, the default allocator 0x82F37F28 /
/// 0x82F37F38). Otherwise the initial `+0x20` and maximum `+0x24`, the flag bits 3 (waitable) and 2
/// (counted) and the allocator (its context `+0x30`, or the default): a flag in 0x1F0 or a set word
/// at `+4` to `+0x18` goes through `sub_82F37038` (the 0x1C bytes as its ninth argument, then copied
/// to the queue's `[+0x4C]` by `sub_82F52B30`), else [`create_queue`]. No queue gives 0x80070008;
/// else `[out]` = the queue and 0.
pub(crate) fn create_queue_from_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const INVALID: u64 = 0xFFFF_FFFF_8007_0057;
    const NO_MEMORY: u64 = 0xFFFF_FFFF_8007_0008;
    const ALLOC: u64 = 0xFFFF_FFFF_82F3_7F28;
    const FREE: u64 = 0xFFFF_FFFF_82F3_7F38;
    let (attributes_raw, out) = (cpu.r[3], cpu.r[4] as u32);
    let attributes = attributes_raw as u32;
    if out == 0 {
        cpu.r[3] = INVALID;
        return Ok(());
    }
    g.set_u32(out, 0)?;
    let queue = if attributes == 0 {
        call(cpu, g, game, 0x82F3_6C08, FRAME, &[0, 0, 0, 0, 0, 0x10, ALLOC, FREE])?
    } else {
        let at = |offset: u32| attributes.wrapping_add(offset);
        if g.u32(at(0x1C))? != 0x34 {
            cpu.r[3] = INVALID;
            return Ok(());
        }
        let (mut alloc, mut free, mut context) = (ALLOC, FREE, 0);
        let custom = g.u32(at(0x28))?;
        if custom != 0 {
            let custom_free = g.u32(at(0x2C))?;
            if custom_free == 0 {
                cpu.r[3] = INVALID;
                return Ok(());
            }
            context = u64::from(g.u32(at(0x30))?);
            (alloc, free) = (u64::from(custom), u64::from(custom_free));
        }
        let flags = g.u32(at(0))?;
        let mut extended = flags & 0x1F0 != 0;
        for offset in [0x14u32, 0xC, 0x18, 0x10, 4, 8] {
            extended = extended || g.u32(at(offset))? != 0;
        }
        let (initial, max) = (u64::from(g.u32(at(0x20))?), u64::from(g.u32(at(0x24))?));
        let (waitable, counted) = (u64::from((flags >> 3) & 1), u64::from((flags >> 2) & 1));
        let args = [initial, max, waitable, counted, context, 0x10, alloc, free];
        if extended {
            let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
            g.set_u32(sp + 0x54, 0x1C)?;
            let queue = call(cpu, g, game, 0x82F3_7038, FRAME, &args)?;
            if queue as u32 != 0 {
                let copy = g.u32((queue as u32).wrapping_add(0x4C))?;
                call(cpu, g, game, 0x82F5_2B30, FRAME, &[u64::from(copy), attributes_raw, 0x1C])?;
            }
            queue
        } else {
            call(cpu, g, game, 0x82F3_6C08, FRAME, &args)?
        }
    };
    if queue as u32 == 0 {
        cpu.r[3] = NO_MEMORY;
        return Ok(());
    }
    g.set_u32(out, queue as u32)?;
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_828E9B10(this, source, owner, b, c)`: construct the emitter base: `+8` owner, `+0xC` b,
/// `+0x10` c, the vtable 0x82316568, the empty lists `+0x28` and `+0x80` (pointing at themselves),
/// `+0x38` 2, `+0xA0` -1, byte `+0xB8` 1, the floats `+0x40`, `+0x44` and `+0xA4` 0.0, the rest
/// cleared; `this` becomes the singleton at 0x83083EDC. The 0x2F40-byte "mEmitterVolumeTree"
/// (`sub_828AAE90(size, [0x83036220], name, 1)`) gets the vtable 0x823165D0 and its node list at
/// `+0x17B4` over the 0x1770 bytes from `+0x17C8`, is reset (`sub_828EB9A8`) and goes to `+0x48`
/// (0 when the allocation fails); `sub_828DCA10(owner, source, 0x64000, 5, 0)` goes to `+0x14`.
/// Returns `this`.
pub(crate) fn construct_emitter_base(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{load_single, store_single};
    const FRAME: u32 = 0x80;
    let (this_raw, source, owner, b, c) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(0xC), b as u32)?;
    g.set_u32(at(8), owner as u32)?;
    g.set_u32(at(0x10), c as u32)?;
    g.set_u32(at(0x18), 0)?;
    g.set_u32(at(0), 0x8231_6568)?;
    g.set_u32(at(0x1C), 0)?;
    g.set_u64(at(0x20), 0)?;
    g.set_u32(at(0x28), at(0x28))?;
    g.set_u32(at(0x2C), at(0x28))?;
    let zero = load_single(g, 0x8216_5A10)?;
    g.set_u32(at(0x30), 0)?;
    store_single(g, at(0x40), zero)?;
    store_single(g, at(0x44), zero)?;
    g.set_u32(at(0x38), 2)?;
    g.set_u32(at(0x3C), 0)?;
    g.set_u32(at(0x48), 0)?;
    g.set_u8(at(0x4C), 0)?;
    g.set_u32(at(0x78), 0)?;
    g.set_u32(at(0x7C), 0)?;
    g.set_u32(at(0x88), 0)?;
    g.set_u32(at(0x80), at(0x80))?;
    g.set_u32(at(0x84), at(0x80))?;
    g.set_u64(at(0x90), 0)?;
    g.set_u8(at(0xB8), 1)?;
    g.set_u32(0x8308_3EDC, this)?;
    let which = g.u32(0x8303_6220)?;
    let tree_raw = call(cpu, g, game, 0x828A_AE90, FRAME, &[0x2F40, u64::from(which), 0xFFFF_FFFF_8217_4324, 1])?;
    let tree = tree_raw as u32;
    if tree != 0 {
        let nodes = tree.wrapping_add(0x17C8);
        g.set_u32(tree.wrapping_add(0x10), 0)?;
        g.set_u32(tree.wrapping_add(0x17B0), 0)?;
        g.set_u32(tree, 0x8231_65D0)?;
        for offset in [0x17C4u32, 0x17B8, 0x17B4] {
            g.set_u32(tree.wrapping_add(offset), nodes)?;
        }
        g.set_u32(tree.wrapping_add(0x17BC), nodes.wrapping_add(0x1770))?;
        g.set_u32(tree.wrapping_add(0x2F38), 0)?;
        call(cpu, g, game, 0x828E_B9A8, FRAME, &[tree_raw])?;
    }
    g.set_u32(at(0x48), tree)?;
    let manager = g.u32(at(8))?;
    let pool = call(cpu, g, game, 0x828D_CA10, FRAME, &[u64::from(manager), source, 0x6_4000, 5, 0])?;
    g.set_u32(at(0x14), pool as u32)?;
    for k in 0..10u32 {
        g.set_u32(at(0x50 + 4 * k), 0)?;
    }
    store_single(g, at(0xA4), zero)?;
    g.set_u32(at(0x98), 0)?;
    g.set_u32(at(0x9C), 0)?;
    g.set_u32(at(0xA0), 0xFFFF_FFFF)?;
    g.set_u8(at(0xA8), 0)?;
    g.set_u32(at(0xAC), 0)?;
    g.set_u64(at(0xB0), 0)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_82C5BC40(this, owner)`: reset the object for `owner` (`+0x488`): its fields cleared (-1 at
/// `+0x5C`, `+0x128`, `+0x414`), and for each of its two channels k (their fields 2 or 4 bytes
/// apart: the halves from `+0x418`, -1 at `+0x41C` and `+0x428`, cleared words at `+0x438`,
/// `+0x450`, `+0x460`, the floats 0.0 at `+0x468` and `+0x47C`, cleared bytes at `+0x426`, `+0x470`
/// to `+0x478` and `+0x484`) the channel `[0x830846B0]`'s virtual 0x18 gives for `(owner, k)` is
/// bound by `sub_82C5C318(this, channel, k)`. Then -1 at `+0x1F8`, `+0x200`, `+0x304`, `+0x30C` and
/// 0 at `+0x1FC`, `+0x308`. Returns `this`.
pub(crate) fn reset_channels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{load_single, store_single};
    const FRAME: u32 = 0xB0;
    const NONE: u32 = 0xFFFF_FFFF;
    let (this_raw, owner) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(0x488), owner as u32)?;
    g.set_u8(at(0x58), 0)?;
    g.set_u32(at(0x5C), NONE)?;
    for offset in [0x60u32, 0x64, 0x68, 0x6C] {
        g.set_u32(at(offset), 0)?;
    }
    let zero = load_single(g, 0x8216_5A10)?;
    g.set_u8(at(0x124), 0)?;
    g.set_u32(at(0x128), NONE)?;
    for offset in [0x12Cu32, 0x130, 0x134, 0x138, 0x410] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u32(at(0x414), NONE)?;
    for k in 0..2u32 {
        g.set_u16(at(0x418 + 2 * k), 0)?;
        store_single(g, at(0x468 + 4 * k), zero)?;
        g.set_u32(at(0x41C + 4 * k), NONE)?;
        for offset in [0x484u32, 0x426, 0x470, 0x472, 0x474, 0x476, 0x478] {
            g.set_u8(at(offset + k), 0)?;
        }
        for offset in [0x438u32, 0x460, 0x450] {
            g.set_u32(at(offset + 4 * k), 0)?;
        }
        g.set_u32(at(0x428 + 4 * k), NONE)?;
        store_single(g, at(0x47C + 4 * k), zero)?;
        let source = g.u32(0x8308_46B0)?;
        let function = g.u32(g.u32(source)?.wrapping_add(0x18))?;
        let channel = call(cpu, g, game, function, FRAME, &[u64::from(source), owner, u64::from(k)])?;
        call(cpu, g, game, 0x82C5_C318, FRAME, &[this_raw, channel, u64::from(k)])?;
    }
    for (offset, value) in [(0x1F8u32, NONE), (0x1FC, 0), (0x200, NONE), (0x304, NONE), (0x308, 0), (0x30C, NONE)] {
        g.set_u32(at(offset), value)?;
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_82487A60(this)`: set up the audio banks: "data/audio/sk8_menu.bnk" ([`load_bank`] on
/// `[0x830CFDCC]`: record (0, 0), owner 2, slot 5); on the first call (`+0x254` clear)
/// `sub_82486FE0([+0x248], &0x6400)` (the value in the frame) and `+0x254` / `+0x250` set; then
/// `sub_82486AC8(this)`, [`load_metal_banks`], `sub_82488120(this)`, `sub_82486100(this,
/// [[0x8306707C] + 0x90])` (a doubleword), the virtual 0x10 of `[0x830CFDE4]` with 1,
/// [`add_default_collections`] of `[0x830CFDDC]`, and a 0xF000-byte "SwapBank" block
/// (`sub_828AAC28(size, [0x83036220], name, 1)`) made a pool (`sub_828DCA10([0x830CFDCC], block,
/// 0x7800, 2, 1)`) at `[0x830CFDDC] + 0x1BDB4` (`+0x1BDB8` cleared). `+0x2C` is then set to 1.
/// Returns the pool.
pub(crate) fn init_audio_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let banks = g.u32(0x830C_FDCC)?;
    call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(banks), 0xFFFF_FFFF_8224_D538, 0, 0, 2, 5])?;
    if g.u32(this.wrapping_add(0x254))? == 0 {
        let size = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
        let player = g.u32(this.wrapping_add(0x248))?;
        g.set_u32(size, 0x6400)?;
        call(cpu, g, game, 0x8248_6FE0, FRAME, &[u64::from(player), u64::from(size)])?;
        g.set_u32(this.wrapping_add(0x254), 1)?;
        g.set_u32(this.wrapping_add(0x250), 1)?;
    }
    call(cpu, g, game, 0x8248_6AC8, FRAME, &[this_raw])?;
    call(cpu, g, game, 0x8248_69D0, FRAME, &[])?;
    call(cpu, g, game, 0x8248_8120, FRAME, &[this_raw])?;
    let settings = g.u32(0x8306_707C)?;
    let value = g.u64(settings.wrapping_add(0x90))?;
    call(cpu, g, game, 0x8248_6100, FRAME, &[this_raw, value])?;
    let object = g.u32(0x830C_FDE4)?;
    let function = g.u32(g.u32(object)?.wrapping_add(0x10))?;
    call(cpu, g, game, function, FRAME, &[u64::from(object), 1])?;
    let collections = g.u32(0x830C_FDDC)?;
    call(cpu, g, game, 0x824A_4488, FRAME, &[u64::from(collections)])?;
    let collections = g.u32(0x830C_FDDC)?;
    let which = g.u32(0x8303_6220)?;
    let banks = g.u32(0x830C_FDCC)?;
    let block = call(cpu, g, game, 0x828A_AC28, FRAME, &[0xF000, u64::from(which), 0xFFFF_FFFF_8217_4AFC, 1])?;
    let pool = call(cpu, g, game, 0x828D_CA10, FRAME, &[u64::from(banks), block, 0x7800, 2, 1])?;
    g.set_u32(collections.wrapping_add(0x1_BDB4), pool as u32)?;
    g.set_u32(collections.wrapping_add(0x1_BDB8), 0)?;
    g.set_u32(this.wrapping_add(0x2C), 1)
}

/// `sub_82B93250()`: register the formatter's extension handlers, once (byte 0x8308466C; it and
/// 0x8308465B are set after). A pair vector at 0x83036F80 with room for fewer than 16 pairs is
/// first moved by the original's reserve: begin 0, capacity 0x80, each pair copied to `8 * k` except
/// where that is 0 (its null check). Then the handlers for "eE", "eS", "eT", "eA" and "el"
/// (`sub_82B931E0(code, handler)`) and the pairs sorted ([`sort_pairs`]).
pub(crate) fn register_format_handlers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const VECTOR: u32 = 0x8303_6F80;
    const HANDLERS: [(u64, u64); 5] = [
        (0x6545_2020, 0xFFFF_FFFF_82B9_2EC8),
        (0x6553_2020, 0xFFFF_FFFF_82B9_2F58),
        (0x6554_2020, 0xFFFF_FFFF_82B9_2FD8),
        (0x6541_2020, 0xFFFF_FFFF_82B9_3068),
        (0x656C_2020, 0xFFFF_FFFF_82B9_30F0),
    ];
    if g.u8(0x8308_466C)? != 0 {
        return Ok(());
    }
    let (begin, capacity) = (g.u32(VECTOR)?, g.u32(VECTOR + 8)?);
    if (((capacity.wrapping_sub(begin) as i32) >> 3) as u32) < 0x10 {
        let end = g.u32(VECTOR + 4)?;
        let (mut from, mut to) = (begin, 0u32);
        while from != end {
            if to != 0 {
                let first = g.u32(from)?;
                g.set_u32(to, first)?;
                let second = g.u32(from.wrapping_add(4))?;
                g.set_u32(to.wrapping_add(4), second)?;
            }
            from = from.wrapping_add(8);
            to = to.wrapping_add(8);
        }
        let (end, begin) = (g.u32(VECTOR + 4)?, g.u32(VECTOR)?);
        let count = (end.wrapping_sub(begin) as i32) >> 3;
        g.set_u32(VECTOR, 0)?;
        g.set_u32(VECTOR + 8, 0x80)?;
        g.set_u32(VECTOR + 4, (count as u32) << 3)?;
    }
    for (code, handler) in HANDLERS {
        call(cpu, g, game, 0x82B9_31E0, FRAME, &[code, handler])?;
    }
    let (begin, end) = (g.u32(VECTOR)?, g.u32(VECTOR + 4)?);
    call(cpu, g, game, 0x82B9_4998, FRAME, &[u64::from(begin), u64::from(end)])?;
    g.set_u8(0x8308_466C, 1)?;
    g.set_u8(0x8308_465B, 1)
}

/// `sub_82488120(this)`: load the body banks ([`load_bank`] on `[0x830CFDCC]`, owner 1, slot 0):
/// Bodyslide (0xC, 1), Foley_Cloth (0, 6), fstep_livingworld (0x10, 1), fstep_skateshoe1_sm
/// (0x10, 0) and Tazer (0x10, 2); then the object of the table 0x8302EEC8
/// ([`add_registered_object`]) at `+0x34C`.
pub(crate) fn load_body_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    // (name, group, index)
    const BANKS: [(u32, u64, u64); 5] = [
        (0x8224_D58C, 0xC, 1),
        (0x8224_D5A8, 0, 6),
        (0x8224_D5C4, 0x10, 1),
        (0x8224_D5E8, 0x10, 0),
        (0x8224_D60C, 0x10, 2),
    ];
    let this = cpu.r[3] as u32;
    for (name, group, index) in BANKS {
        let banks = g.u32(0x830C_FDCC)?;
        call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(banks), 0xFFFF_FFFF_0000_0000 | u64::from(name), group, index, 1, 0])?;
    }
    let object = add_registered_object(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EEC8, 0xFFFF_FFFF_8302_D544)?;
    g.set_u32(this.wrapping_add(0x34C), object)
}

/// `sub_82B92160(this, total, size)`: construct an "EventSys::MemoryPool": `+0` the heap
/// `[0x83084650]`, `+4` size, the free queue `+0x18` ([`init_from_callbacks`]), the counters `+0x1C`
/// to `+0x28` cleared; elements of `(size + 0x1F) & !15` bytes (`+8`), as many as fit in `total`
/// (`divwu`: none for a 0 element), their bytes `+0xC`, allocated by the heap's virtual 0 (`heap,
/// bytes, name, 1`) into `+0x10` with the end at `+0x14`; each element is pushed on the queue
/// (`sub_82F37F48([+0x18], element)`). Returns `this`.
pub(crate) fn construct_event_pool(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (this_raw, total, size) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(4), size)?;
    let heap = g.u32(0x8308_4650)?;
    g.set_u32(at(0), heap)?;
    call(cpu, g, game, 0x825E_7578, FRAME, &[this_raw.wrapping_add(0x18)])?;
    for offset in [0x1Cu32, 0x20, 0x24, 0x28] {
        g.set_u32(at(offset), 0)?;
    }
    let element = size.wrapping_add(0x1F) & 0xFFFF_FFF0;
    let count = if element == 0 { 0 } else { total / element };
    g.set_u32(at(8), element)?;
    let bytes = (element as i32 as i64).wrapping_mul(count as i32 as i64) as u64;
    g.set_u32(at(0xC), bytes as u32)?;
    let heap = g.u32(at(0))?;
    let function = g.u32(g.u32(heap)?)?;
    let block = call(cpu, g, game, function, FRAME, &[u64::from(heap), bytes, 0xFFFF_FFFF_8231_D0EC, 1])?;
    let used = g.u32(at(0xC))?;
    g.set_u32(at(0x10), block as u32)?;
    g.set_u32(at(0x14), used.wrapping_add(block as u32))?;
    let (mut node, mut left) = (block, count);
    while left != 0 {
        let queue = g.u32(at(0x18))?;
        call(cpu, g, game, 0x82F3_7F48, FRAME, &[u64::from(queue), node])?;
        let element = g.u32(at(8))?;
        left -= 1;
        node = u64::from(element).wrapping_add(node);
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_82484ED8(this)`: the audio boot. `+0x3BC` = 1; the projects ([`load_audio_projects`]), the
/// registry records (`sub_8248CE88`, `sub_8248D1D8`, `sub_8248D2A0`), `sub_82C5EC20([0x830CFDDC])`,
/// the timed events of `+0x40` ([`start_object_events`] with `+0x258`), the bank
/// "data/audio/emitter_utility.abk" ([`load_bank`]: (0, 5), owner 1, slot 0). An emitter at
/// `+0x1E8` takes the 32 bytes at `[0x830CEB84] + 0xEE20` (copied into the frame through the vector
/// unit) by its virtual 8, then `+0x1C` = 3. Then `sub_824AD380` when `[0x830CFDD4]` is clear (with
/// the registers the original has there), `sub_8248A5C8(this)`, `sub_82487A60(this)`,
/// `sub_82484FE8(this)`, and byte `+0x28` = 1.
pub(crate) fn boot_audio(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::vmx;
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(0x3BC), 1)?;
    call(cpu, g, game, 0x8248_59B0, FRAME, &[this_raw])?;
    for function in [0x8248_CE88u32, 0x8248_D1D8, 0x8248_D2A0] {
        call(cpu, g, game, function, FRAME, &[])?;
    }
    let collections = g.u32(0x830C_FDDC)?;
    call(cpu, g, game, 0x82C5_EC20, FRAME, &[u64::from(collections)])?;
    call(cpu, g, game, 0x8249_5288, FRAME, &[this_raw.wrapping_add(0x40), this_raw.wrapping_add(0x258)])?;
    let banks = g.u32(0x830C_FDCC)?;
    call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(banks), 0xFFFF_FFFF_8224_CEA8, 0, 5, 1, 0])?;
    let emitter = g.u32(this.wrapping_add(0x1E8))?;
    cpu.r[3] = u64::from(emitter);
    if emitter != 0 {
        let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
        let source = g.u32(0x830C_EB84)?.wrapping_add(0xEE20);
        unsafe {
            let low = vmx::lvx128(g, source)?;
            vmx::stvx128(g, sp + 0x50, low)?;
            let high = vmx::lvx128(g, source.wrapping_add(0x10))?;
            vmx::stvx128(g, sp + 0x60, high)?;
        }
        let function = g.u32(g.u32(emitter)?.wrapping_add(8))?;
        call(cpu, g, game, function, FRAME, &[u64::from(emitter), u64::from(sp + 0x50)])?;
        let emitter = g.u32(this.wrapping_add(0x1E8))?;
        g.set_u32(emitter.wrapping_add(0x1C), 3)?;
        (cpu.r[3], cpu.r[4]) = (u64::from(emitter), 3);
    }
    let ready = g.u32(0x830C_FDD4)?;
    cpu.r[11] = u64::from(ready);
    if ready == 0 {
        call(cpu, g, game, 0x824A_D380, FRAME, &[])?;
    }
    for function in [0x8248_A5C8u32, 0x8248_7A60, 0x8248_4FE8] {
        call(cpu, g, game, function, FRAME, &[this_raw])?;
    }
    g.set_u8(this.wrapping_add(0x28), 1)
}

/// `sub_826D5500()`: create the audio singletons, each from `sub_828AAD30(size, heap, name, 0x101,
/// alignment)` on the heap of the "Singleton" category (`sub_82476088`): `sub_826DD3A8`;
/// `[0x830CFDE8]` = `sub_82A3FD78()`; TheSpeechSystem (0x1C1B8 bytes, alignment 8) at
/// `[0x830CFDDC]`, built by `sub_824A3C28`; `[0x830CFDD8]` = `sub_82A3FD78()`;
/// TheAudioAssetManager (0x30418 bytes, alignment 4) at `[0x830CFDCC]`, built by `sub_828DBD98`;
/// `[0x830CFDC8]` = `sub_82A3FD78()`; the manager's `+0` the file system `[0x830CFEE4]`, `+4`
/// `[0x830CFDBC] + 0x70`, `+8` `[[0x830CFDBC] + 0x54]`; `sub_82528410`; the virtual 4 of
/// `[0x830CFDE4]`; TheAudioSystem (0x890 bytes, alignment 16) at `[0x830CFDC4]`, built by
/// `sub_824845B8`; `[0x830CFDC0]` = `sub_82A3FD78()`; `sub_824AD380`.
pub(crate) fn create_audio_singletons(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const SINGLETON: u64 = 0xFFFF_FFFF_822F_BB54;
    let category = u64::from((cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50);
    let make = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64, name: u64, align: u64| -> Result<u64> {
        let found = call(cpu, g, game, 0x8247_6088, FRAME, &[category, SINGLETON])?;
        let heap = g.u32(found as u32)?;
        call(cpu, g, game, 0x828A_AD30, FRAME, &[size, u64::from(heap), name, 0x101, align])
    };
    call(cpu, g, game, 0x826D_D3A8, FRAME, &[])?;
    let current = call(cpu, g, game, 0x82A3_FD78, FRAME, &[])?;
    g.set_u32(0x830C_FDE8, current as u32)?;
    let speech = make(cpu, g, game, 0x1_C1B8, 0xFFFF_FFFF_8218_A7E8, 8)?;
    g.set_u32(0x830C_FDDC, speech as u32)?;
    if speech as u32 != 0 {
        call(cpu, g, game, 0x824A_3C28, FRAME, &[speech])?;
    }
    let current = call(cpu, g, game, 0x82A3_FD78, FRAME, &[])?;
    g.set_u32(0x830C_FDD8, current as u32)?;
    let assets = make(cpu, g, game, 0x3_0418, 0xFFFF_FFFF_8218_A7A4, 4)?;
    g.set_u32(0x830C_FDCC, assets as u32)?;
    if assets as u32 != 0 {
        call(cpu, g, game, 0x828D_BD98, FRAME, &[assets])?;
    }
    let current = call(cpu, g, game, 0x82A3_FD78, FRAME, &[])?;
    let manager = g.u32(0x830C_FDCC)?;
    let fs = g.u32(0x830C_FEE4)?;
    g.set_u32(0x830C_FDC8, current as u32)?;
    g.set_u32(manager, fs)?;
    let manager = g.u32(0x830C_FDCC)?;
    let files = g.u32(0x830C_FDBC)?;
    g.set_u32(manager.wrapping_add(4), files.wrapping_add(0x70))?;
    let files = g.u32(0x830C_FDBC)?;
    let manager = g.u32(0x830C_FDCC)?;
    let value = g.u32(files.wrapping_add(0x54))?;
    g.set_u32(manager.wrapping_add(8), value)?;
    call(cpu, g, game, 0x8252_8410, FRAME, &[current])?;
    let object = g.u32(0x830C_FDE4)?;
    let vtable = g.u32(object)?;
    let function = g.u32(vtable.wrapping_add(4))?;
    call(cpu, g, game, function, FRAME, &[u64::from(object), u64::from(vtable)])?;
    let system = make(cpu, g, game, 0x890, 0xFFFF_FFFF_8218_A788, 0x10)?;
    g.set_u32(0x830C_FDC4, system as u32)?;
    if system as u32 != 0 {
        call(cpu, g, game, 0x8248_45B8, FRAME, &[system])?;
    }
    let current = call(cpu, g, game, 0x82A3_FD78, FRAME, &[])?;
    g.set_u32(0x830C_FDC0, current as u32)?;
    call(cpu, g, game, 0x824A_D380, FRAME, &[current]).map(drop)
}

/// `sub_82B925F8(config)`: start the event system. `[0x83084650]` = the heap `[config]`; the pool
/// at `[0x83084654]` (0x2C "Unnamed" bytes from the virtual 8 of `sub_828AAF88()`, built by
/// [`construct_event_pool`] with `[config+8]`, `[config+0xC]`; 0 when the allocation fails); ten
/// "EventSys::Internal::Queue"s (0x18 bytes from the heap's virtual 0) at 0x830792F0 (`+0` the
/// pool, `+4` 0, `+8` -1, `+0xC` 0, `+0x10` the index, the queue `+0x14` by
/// [`init_from_callbacks`]; 0 when one fails); byte 0x830845E2 = 1; `sub_82B92808(k)` for k up to
/// 10, the counter carried in r4 across the calls as the original keeps it; the formatter's
/// handlers ([`register_format_handlers`]); `sub_82B92A08([config+0x10], byte [config+0x15] == 0)`
/// with byte 0x8308465A set when `[config+0x10]` is above 0; and with byte `[config+0x14]` set, the
/// 0x2C-byte "Hermes::System" (`+0` to `+0xC` cleared, `sub_82B94170(it, 0x40F)`, the empty list
/// `+0x14`, `+0x1C` to `+0x24` cleared) at 0x83084678 (0 when the allocation fails), and byte
/// 0x83084659 = 1.
pub(crate) fn start_event_system(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    const HEAP: u32 = 0x8308_4650;
    const POOL: u32 = 0x8308_4654;
    let config = cpu.r[3] as u32;
    let heap = g.u32(config)?;
    g.set_u32(HEAP, heap)?;
    let current = call(cpu, g, game, 0x828A_AF88, FRAME, &[])?;
    let function = g.u32(g.u32(current as u32)?.wrapping_add(8))?;
    let block = call(cpu, g, game, function, FRAME, &[current, 0x2C, 0xFFFF_FFFF_8215_F340, 1])?;
    let pool = if block as u32 != 0 {
        let (total, size) = (g.u32(config.wrapping_add(8))?, g.u32(config.wrapping_add(0xC))?);
        call(cpu, g, game, 0x82B9_2160, FRAME, &[block, u64::from(total), u64::from(size)])? as u32
    } else {
        0
    };
    g.set_u32(POOL, pool)?;
    for k in 0..10u32 {
        let heap = g.u32(HEAP)?;
        let function = g.u32(g.u32(heap)?)?;
        let queue_raw = call(cpu, g, game, function, FRAME, &[u64::from(heap), 0x18, 0xFFFF_FFFF_8231_D144, 1])?;
        let queue = queue_raw as u32;
        if queue != 0 {
            let pool = g.u32(POOL)?;
            g.set_u32(queue.wrapping_add(4), 0)?;
            g.set_u32(queue.wrapping_add(8), 0xFFFF_FFFF)?;
            g.set_u32(queue, pool)?;
            g.set_u32(queue.wrapping_add(0xC), 0)?;
            g.set_u32(queue.wrapping_add(0x10), k)?;
            call(cpu, g, game, 0x825E_7578, FRAME, &[queue_raw.wrapping_add(0x14)])?;
        }
        g.set_u32(0x8307_92F0 + 4 * k, queue)?;
    }
    cpu.r[4] = 0;
    g.set_u8(0x8308_45E2, 1)?;
    loop {
        let k = cpu.r[4];
        call(cpu, g, game, 0x82B9_2808, FRAME, &[k])?;
        cpu.r[4] = cpu.r[4].wrapping_add(1);
        if cpu.r[4] as u32 as i32 >= 10 {
            break;
        }
    }
    call(cpu, g, game, 0x82B9_3250, FRAME, &[])?;
    let count = g.u32(config.wrapping_add(0x10))?;
    cpu.r[3] = u64::from(count);
    if count as i32 > 0 {
        let quiet = g.u8(config.wrapping_add(0x15))? == 0;
        call(cpu, g, game, 0x82B9_2A08, FRAME, &[u64::from(count), u64::from(quiet)])?;
        g.set_u8(0x8308_465A, 1)?;
    }
    if g.u8(config.wrapping_add(0x14))? == 0 {
        return Ok(());
    }
    let heap = g.u32(HEAP)?;
    let function = g.u32(g.u32(heap)?)?;
    let hermes_raw = call(cpu, g, game, function, FRAME, &[u64::from(heap), 0x2C, 0xFFFF_FFFF_8231_D1B8, 1])?;
    let hermes = hermes_raw as u32;
    if hermes != 0 {
        for offset in [0u32, 4, 8, 0xC] {
            g.set_u32(hermes.wrapping_add(offset), 0)?;
        }
        call(cpu, g, game, 0x82B9_4170, FRAME, &[hermes_raw, 0x40F])?;
        let list = hermes.wrapping_add(0x14);
        g.set_u32(list, list)?;
        g.set_u32(hermes.wrapping_add(0x18), list)?;
        g.set_u32(hermes.wrapping_add(0x1C), 0)?;
        g.set_u32(hermes.wrapping_add(0x20), 0)?;
        g.set_u32(0x8308_4678, hermes)?;
        g.set_u32(hermes.wrapping_add(0x24), 0)?;
    } else {
        g.set_u32(0x8308_4678, 0)?;
    }
    g.set_u8(0x8308_4659, 1)
}

/// `sub_82974BD0(this)`: construct the message system's tables: the vtable 0x8231718C; 40 and 60
/// channel records of 0x24 bytes from `+8` and `+0x5A8` (two cleared words, the byte 0xFF, then the
/// floats 1.0, 1.0, 0.0, 0.016, 1.0, 1.0 from `+0xC`); the 0x258 bytes from `+0xE24`, the words
/// `+0xE18` / `+0xE1C` and the bytes `+4` / `+0xE20` cleared; `this` becomes the singleton at
/// 0x83084348.
pub(crate) fn construct_message_tables(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    use crate::fp::{load_single, store_single};
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(0), 0x8231_718C)?;
    let (rate, zero, one) = (load_single(g, 0x821A_4CBC)?, load_single(g, 0x8216_5A10)?, load_single(g, 0x8231_A844)?);
    for (first, count) in [(8u32, 40u32), (0x5A8, 60)] {
        for k in 0..count {
            let record = at(first + 0x24 * k);
            g.set_u32(record, 0)?;
            g.set_u32(record.wrapping_add(4), 0)?;
            g.set_u8(record.wrapping_add(8), 0xFF)?;
            for (offset, value) in [(0xCu32, one), (0x10, one), (0x14, zero), (0x18, rate), (0x1C, one), (0x20, one)] {
                store_single(g, record.wrapping_add(offset), value)?;
            }
        }
    }
    for k in 0..0x258 / 4 {
        g.set_u32(at(0xE24 + 4 * k), 0)?;
    }
    g.set_u32(at(0xE18), 0)?;
    g.set_u32(at(0xE1C), 0)?;
    g.set_u8(at(4), 0)?;
    g.set_u8(at(0xE20), 0)?;
    g.set_u32(0x8308_4348, this)
}

/// `sub_82C5EC20(this)`: set up the speech system. Three 0x48C-byte "SpeechInstance"s from
/// [`current_board_allocator`] (virtual 8, alignment 1), each reset for its index
/// ([`reset_channels`]), at `+8` (0 for a
/// failed one); under the lock `[[+0x1C] + 8]` (its hooks `+0x54` / `+0x58` with r3 as the original
/// leaves it, else the critical section `+0x60`) the 'Spch' item block ([`make_item_block`]: 3 x
/// 0x40000 bytes, base 1, holder `[0x8307762C]`, flags 0x10000) at `+4`; the message hooks
/// 0x82C5EBC0 / 0x82C5EBD8 at 0x83084314 / 0x83084318; the message system started
/// ([`start_message_system`] with the sign-extended `sub_82F4EFD8(0)` and 44100); the 0xABE0-byte
/// "SpeechBank" (flags 0x1000001) at `+0x14` and 0x8308432C, cleared, with 0x157C at 0x83084334;
/// 0x83084324 = `[+0x18]`. Returns the speech bank.
pub(crate) fn set_up_speech(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this = cpu.r[3] as u32;
    for k in 0..3u32 {
        let alloc = current_board_allocator(cpu, g, game, FRAME)?;
        let function = g.u32(g.u32(alloc as u32)?.wrapping_add(8))?;
        let instance = call(cpu, g, game, function, FRAME, &[alloc, 0x48C, 0xFFFF_FFFF_820B_A8FC, 1])?;
        let made = if instance as u32 != 0 {
            call(cpu, g, game, 0x82C5_BC40, FRAME, &[instance, u64::from(k)])?
        } else {
            cpu.r[3] = 0;
            0
        };
        g.set_u32(this.wrapping_add(8 + 4 * k), made as u32)?;
    }
    let lock = g.u32(g.u32(this.wrapping_add(0x1C))?.wrapping_add(8))?;
    let enter = g.u32(lock.wrapping_add(0x54))?;
    if enter == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, enter, FRAME, &[])?;
    }
    let holder = g.u32(0x8307_762C)?;
    let block = call(cpu, g, game, 0x82B4_7910, FRAME, &[0x5370_6368, 3, 0x4_0000, 1, u64::from(holder), 0x1_0000])?;
    let owner = g.u32(this.wrapping_add(0x1C))?;
    g.set_u32(this.wrapping_add(4), block as u32)?;
    let lock = g.u32(owner.wrapping_add(8))?;
    let leave = g.u32(lock.wrapping_add(0x58))?;
    if leave == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, leave, FRAME, &[])?;
    }
    g.set_u32(0x8308_4314, 0x82C5_EBC0)?;
    g.set_u32(0x8308_4318, 0x82C5_EBD8)?;
    let seed = call(cpu, g, game, 0x82F4_EFD8, FRAME, &[0])?;
    call(cpu, g, game, 0x8297_1F00, FRAME, &[seed as u32 as i32 as i64 as u64, 0xAC44])?;
    let alloc = current_board_allocator(cpu, g, game, FRAME)?;
    let function = g.u32(g.u32(alloc as u32)?.wrapping_add(8))?;
    let bank = call(cpu, g, game, function, FRAME, &[alloc, 0xABE0, 0xFFFF_FFFF_820B_A90C, 0x0100_0001])? as u32;
    g.set_u32(this.wrapping_add(0x14), bank)?;
    g.set_u32(0x8308_4334, 0x157C)?;
    g.set_u32(0x8308_432C, bank)?;
    if bank != 0 {
        for k in 0..0x157C * 2 {
            g.set_u32(bank.wrapping_add(4 * k), 0)?;
        }
    }
    let value = g.u32(this.wrapping_add(0x18))?;
    g.set_u32(0x8308_4324, value)
}

/// Allocate an 8-byte object (`sub_828E2730(8)`) and add it to `table` under the registry lock
/// `[0x830684F0]` (`sub_828E2B48(table, object + 4, object)`; when that fails the table is
/// registered first, `sub_828E3250(table, entry)` under the lock, and `sub_828E2AF0` adds it).
/// Returns the object, 0 when the allocation fails.
fn add_registered_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, table: u64, entry: u64) -> Result<u32> {
    let object_raw = call(cpu, g, game, 0x828E_2730, frame, &[8])?;
    let object = object_raw as u32;
    if object == 0 {
        return Ok(0);
    }
    let lock = g.u32(0x8306_84F0)?;
    call(cpu, g, game, 0x82ED_FEC0, frame, &[u64::from(lock), u64::MAX])?;
    let added = call(cpu, g, game, 0x828E_2B48, frame, &[table, object_raw.wrapping_add(4), object_raw])?;
    let lock = g.u32(0x8306_84F0)?;
    call(cpu, g, game, 0x82ED_FF50, frame, &[u64::from(lock)])?;
    if (added as i32) < 0 {
        let lock = g.u32(0x8306_84F0)?;
        call(cpu, g, game, 0x82ED_FEC0, frame, &[u64::from(lock), u64::MAX])?;
        call(cpu, g, game, 0x828E_3250, frame, &[table, entry])?;
        let lock = g.u32(0x8306_84F0)?;
        call(cpu, g, game, 0x82ED_FF50, frame, &[u64::from(lock)])?;
        call(cpu, g, game, 0x828E_2AF0, frame, &[table, object_raw.wrapping_add(4), object_raw])?;
    }
    Ok(object)
}

/// `sub_82486AC8(this)`: load the board banks ([`load_bank`] on `[0x830CFDCC]`; (group, index),
/// owner, slot): board_scrapes (3, 0x21), Brd_Squeaks (3, 0x1A), Common (3, 0x1B), FOOT_DRAG
/// (2, 0), Rolling_Rattles (3, 0x1C), Seams_Bank (5, 0), sense_of_speed (0xE, 0), owner 1 slot 0;
/// the banks named by the fields 0x6C857ADC9613515C and 0xBFC14570F894C8E0 of the Attrib collection
/// `sub_82B69B08(0x11A631878B239355, 0xD7EDBD362D7D2152)` (taken into the frame by `sub_82B6CC78`;
/// the empty field 0x830D0850 when missing) as (3, 0x22) and (3, 0x23), owner 1 slot 0; the object
/// of the table 0x8302EEA8 ([`add_registered_object`]) at `+0x350`; then CellPhone_Rings (0xB, 0)
/// slot 6, sk8_foley (0, 8) slot 7 and Sk82_Whsh_Bys (0, 7) slot 3, owner 2; the collection is
/// released (`sub_82B69978`).
pub(crate) fn load_board_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    const HIGH: u64 = 0xFFFF_FFFF_0000_0000;
    // (name, group, index, owner, slot)
    const FIRST: [[u64; 5]; 7] = [
        [HIGH | 0x8224_D014, 3, 0x21, 1, 0],
        [HIGH | 0x8224_D034, 3, 0x1A, 1, 0],
        [HIGH | 0x8224_D050, 3, 0x1B, 1, 0],
        [HIGH | 0x8224_D068, 2, 0, 1, 0],
        [HIGH | 0x8224_D084, 3, 0x1C, 1, 0],
        [HIGH | 0x8224_D0A4, 5, 0, 1, 0],
        [HIGH | 0x8224_D0C0, 0xE, 0, 1, 0],
    ];
    const LAST: [[u64; 5]; 3] = [
        [HIGH | 0x8224_D0E0, 0xB, 0, 2, 6],
        [HIGH | 0x8224_D100, 0, 8, 2, 7],
        [HIGH | 0x8224_D11C, 0, 7, 2, 3],
    ];
    let load = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, [name, group, index, owner, slot]: [u64; 5]| -> Result<u64> {
        let banks = g.u32(0x830C_FDCC)?;
        call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(banks), name, group, index, owner, slot])
    };
    let this = cpu.r[3] as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for bank in FIRST {
        load(cpu, g, game, bank)?;
    }
    let found = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x11A6_3187_8B23_9355, 0xD7ED_BD36_2D7D_2152])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(sp + 0x50), found])?;
    let collection = g.u32(sp + 0x50)?;
    for (key, index) in [(0x6C85_7ADC_9613_515Cu64, 0x22u64), (0xBFC1_4570_F894_C8E0, 0x23)] {
        let mut field = 0x830D_0850u32;
        if collection != 0 {
            let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), key, 0])?;
            if at as u32 != 0 {
                field = at as u32;
            }
        }
        let name = g.u32(field)?;
        load(cpu, g, game, [u64::from(name), 3, index, 1, 0])?;
    }
    let object = add_registered_object(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EEA8, 0xFFFF_FFFF_8302_D524)?;
    g.set_u32(this.wrapping_add(0x350), object)?;
    for bank in LAST {
        load(cpu, g, game, bank)?;
    }
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_8248A5C8(this)`: schedule the audio manager's five timed events, once (byte `+0x348`, set
/// after). Per event the bound callback {function, 0} goes to the frame's `+0x50`, the scheduler's
/// lock is taken (`sub_82A40368(sched + 0x10, 0x822559A8)`, sched = `[[0x830CFD94] + 0xDC] +
/// 0x30`), the request built and scheduled ([`schedule_request`], the time `sched + 4`), the lock's
/// count `+0x30` lowered and its section left (`sub_82F9CB54`), and the event kept by
/// `sub_82380948(this + offset, it)`.
pub(crate) fn schedule_manager_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xE0;
    // (function, key, offset in `this`)
    const EVENTS: [(u32, u32, u64); 5] = [
        (0x82B6_1BB8, 0x92CC_9BBD, 0x304),
        (0x8248_C470, 0xCFCC_4109, 0x32C),
        (0x8248_C5B8, 0x33B3_4DCC, 0x330),
        (0x8248_B918, 0x85DA_01E5, 0x334),
        (0x8248_BA80, 0x12B7_35EC, 0x308),
    ];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    if g.u8(this.wrapping_add(0x348))? != 0 {
        return Ok(());
    }
    let when = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    for (function, key, offset) in EVENTS {
        let manager = g.u32(0x830C_FD94)?;
        g.set_u32(when, function)?;
        g.set_u32(when + 4, 0)?;
        let sched = u64::from(g.u32(manager.wrapping_add(0xDC))?) + 0x30;
        call(cpu, g, game, 0x82A4_0368, FRAME, &[sched + 0x10, 0xFFFF_FFFF_8225_59A8])?;
        let event = schedule_request(cpu, g, game, FRAME, this, key, (sched as u32).wrapping_add(4))?;
        let count_at = (sched as u32).wrapping_add(0x30);
        let count = g.u32(count_at)?.wrapping_sub(1);
        g.set_u32(count_at, count)?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[sched + 0x10])?;
        call(cpu, g, game, 0x8238_0948, FRAME, &[this_raw.wrapping_add(offset), event])?;
    }
    g.set_u8(this.wrapping_add(0x348), 1)
}

/// The current board allocator, `[[[0x830CFEEC] + 4] + 0xC1B4] + 0x6C * [0x83036220] + 0xC` (the
/// board made by `sub_828AB0E8` first when `[0x830CFEEC]` is not set yet).
fn current_board_allocator(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<u64> {
    let which = g.u32(0x8303_6220)?;
    let mut board = g.u32(0x830C_FEEC)?;
    if board == 0 {
        call(cpu, g, game, 0x828A_B0E8, frame, &[])?;
        board = g.u32(0x830C_FEEC)?;
    }
    let holder = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    Ok(u64::from(holder).wrapping_add(u64::from(which).wrapping_mul(0x6C)).wrapping_add(0xC))
}

/// `sub_824845B8(this)`: construct TheAudioSystem, in the original's four runs of stores, each
/// before its call: the vtables 0x822FBE30 / 0x822FBEC8 / 0x822FBDC0 at `+0` / `+4` / `+0x40`,
/// `+0x1B8` 0x8F, the 16 bytes at `+0x1C0` (vector-aligned) cleared, then `sub_82481A10(+0x258,
/// "Audio", 9)`; the vtable 0x8230C738 at `+0x258`, `+0x424` 7, `+0x464` 1 (its old value in r3
/// for a lock hook), `+0x468` 0x7FFF, 0x68 at `+0x47C` and three more, thirty 0x20-byte records
/// from `+0x4C0` ({0, three 0.0 floats, three 0x8F, 0}); under the lock `[[0x830CFDBC] + 8]` (hooks
/// `+0x54` / `+0x58`, else its critical section `+0x60`) its time `+8` (a doubleword) to `+0x30`;
/// the "BigFile_AEMS_SwapBlock" (0x480000 bytes) and "BigFile_EmittersHdr" (0x6400) blocks
/// (`sub_828AAC28(size, [0x83036220], name, 16)`) at `+0x24C` / `+0x248`, the 14 words from
/// `+0x290` cleared; the 0x650-byte "EmitterSystem" from [`current_board_allocator`] built by
/// [`construct_swap_banks`] (`+0x24C`, `[0x830CFDCC]`, `[0x830CFEE4]`, `[0x830CFDBC] + 0x70`) at
/// `+0x1E8` (its `+0x648` 3); the instance `+0x3EC` bound (`sub_82B6D218`) to the Attrib collection
/// 0xD7EDBD362D7D2152 of the class 0x8876E0B556740E36 (0 when missing); the third run (`+0x44C`
/// keeps its bits 0 and 2) and `sub_82489B38(this)`; the last run, `this` at 0x830828EC and
/// `[0x830CFDCC]` at 0x830828F0, and `sub_82485E20(this)`. Returns `this`.
pub(crate) fn construct_audio_system(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{load_single, store_single};
    const FRAME: u32 = 0xB0;
    const NONE: u32 = 0xFFFF_FFFF;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let zero = load_single(g, 0x8216_5A10)?;
    for offset in [0xCu32, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x2C, 0x50, 0x54, 0x1A8, 0x1E4, 0x1E8, 0x1F4, 0x244, 0x250, 0x254] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u32(at(0), 0x822F_BE30)?;
    g.set_u32(at(4), 0x822F_BEC8)?;
    g.set_u32(at(8), NONE)?;
    g.set_u8(at(0x28), 0)?;
    g.set_u32(at(0x40), 0x822F_BDC0)?;
    g.set_u32(at(0x1B8), 0x8F)?;
    let cleared = at(0x1C0) & !0xF;
    for k in 0..4u32 {
        g.set_u32(cleared.wrapping_add(4 * k), 0)?;
    }
    store_single(g, at(0x1EC), zero)?;
    store_single(g, at(0x1F0), zero)?;
    call(cpu, g, game, 0x8248_1A10, FRAME, &[this_raw.wrapping_add(0x258), 0xFFFF_FFFF_822F_BC74, 9])?;
    g.set_u32(at(0x258), 0x8230_C738)?;
    for offset in (0x2C8u32..=0x2D8).step_by(4).chain((0x2E0..=0x344).step_by(4)) {
        g.set_u32(at(offset), 0)?;
    }
    for offset in [0x34Cu32, 0x350, 0x354, 0x364, 0x3EC, 0x3F0, 0x3F4, 0x3F8, 0x428, 0x460, 0x480, 0x484, 0x48C, 0x490, 0x498, 0x49C, 0x4A4, 0x4A8] {
        g.set_u32(at(offset), 0)?;
    }
    for offset in (0x358u32..=0x35D).chain(0x41C..=0x421).chain([0x378, 0x434, 0x440, 0x4BC]) {
        g.set_u8(at(offset), 0)?;
    }
    g.set_u64(at(0x370), 0)?;
    g.set_u64(at(0x438), 0)?;
    store_single(g, at(0x430), zero)?;
    store_single(g, at(0x4B8), zero)?;
    g.set_u32(at(0x424), 7)?;
    g.set_u8(at(0x42C), 1)?;
    let held = g.u32(at(0x464))?;
    g.set_u32(at(0x464), 1)?;
    g.set_u32(at(0x468), 0x7FFF)?;
    for offset in [0x47Cu32, 0x488, 0x494, 0x4A0] {
        g.set_u32(at(offset), 0x68)?;
    }
    for k in 0..30u32 {
        let record = at(0x4C0 + 0x20 * k);
        g.set_u32(record, 0)?;
        g.set_u32(record.wrapping_add(0x1C), 0)?;
        for j in 0..3u32 {
            store_single(g, record.wrapping_add(4 + 4 * j), zero)?;
            g.set_u32(record.wrapping_add(0x10 + 4 * j), 0x8F)?;
        }
    }
    g.set_u8(at(0x880), 0)?;
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let enter = g.u32(lock.wrapping_add(0x54))?;
    if enter == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, enter, FRAME, &[u64::from(held), 0xFFFF_FFFF_8230_C738])?;
    }
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let time = g.u64(lock.wrapping_add(8))?;
    g.set_u64(at(0x30), time)?;
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let leave = g.u32(lock.wrapping_add(0x58))?;
    if leave == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, leave, FRAME, &[])?;
    }
    for (size, name, offset) in [(0x48_0000u64, 0xFFFF_FFFF_8224_CE80u64, 0x24Cu32), (0x6400, 0xFFFF_FFFF_8224_CCA4, 0x248)] {
        let which = g.u32(0x8303_6220)?;
        let block = call(cpu, g, game, 0x828A_AC28, FRAME, &[size, u64::from(which), name, 0x10])?;
        g.set_u32(at(offset), block as u32)?;
    }
    for k in 0..14u32 {
        g.set_u32(at(0x290 + 4 * k), 0)?;
    }
    let allocator = current_board_allocator(cpu, g, game, FRAME)?;
    let function = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
    let emitters = call(cpu, g, game, function, FRAME, &[allocator, 0x650, 0xFFFF_FFFF_8224_CE98, 1])?;
    let emitters = if emitters as u32 != 0 {
        let files = g.u32(0x830C_FDBC)?;
        let banks = g.u32(0x830C_FDCC)?;
        let swap = g.u32(at(0x24C))?;
        let fs = g.u32(0x830C_FEE4)?;
        call(cpu, g, game, 0x824A_12B8, FRAME, &[emitters, u64::from(swap), u64::from(banks), u64::from(fs), u64::from(files) + 0x70])?
    } else {
        cpu.r[3] = 0;
        0
    };
    g.set_u32(at(0x1E8), emitters as u32)?;
    if emitters as u32 != 0 {
        g.set_u32((emitters as u32).wrapping_add(0x648), 3)?;
    }
    let database = g.u32(0x8308_4614)?;
    let class = call(cpu, g, game, 0x82B6_BC30, FRAME, &[u64::from(database), 0x8876_E0B5_5674_0E36])?;
    let collection = if class as u32 != 0 {
        call(cpu, g, game, 0x82B6_DE10, FRAME, &[class, 0xD7ED_BD36_2D7D_2152])?
    } else {
        0
    };
    call(cpu, g, game, 0x82B6_D218, FRAME, &[this_raw.wrapping_add(0x3EC), collection])?;
    let flags = g.u8(at(0x44C))?;
    for offset in [0x3ADu32, 0x380, 0x414, 0x39C, 0x3A4, 0x3AC, 0x3AE, 0x3AF, 0x3B0, 0x3B1, 0x3B8, 0x3E5, 0x441, 0x36D] {
        g.set_u8(at(offset), 0)?;
    }
    for offset in [0x384u32, 0x388, 0x38C] {
        store_single(g, at(offset), zero)?;
    }
    for offset in [0x408u32, 0x410, 0x3A0, 0x3A8, 0x3BC, 0x3C0, 0x3C4, 0x3C8, 0x3CC, 0x3D0, 0x3D4, 0x3D8, 0x3DC, 0x3E0, 0x448, 0x46C, 0x4AC] {
        g.set_u32(at(offset), 0)?;
    }
    for offset in [0x40Cu32, 0x444, 0x470, 0x474, 0x478] {
        g.set_u32(at(offset), 0x68)?;
    }
    g.set_u32(at(0x37C), 0x37)?;
    g.set_u64(at(0x400), u64::MAX)?;
    g.set_u32(at(0x394), NONE)?;
    g.set_u8(at(0x390), 1)?;
    g.set_u32(at(0x3E8), 8)?;
    g.set_u8(at(0x44C), flags & 5)?;
    g.set_u32(at(0x4B0), 0xB)?;
    g.set_u8(at(0x4B4), 1)?;
    call(cpu, g, game, 0x8248_9B38, FRAME, &[this_raw])?;
    for offset in [0x368u32, 0x369, 0x36A, 0x36B, 0x36C, 0x1DC, 0x240] {
        g.set_u8(at(offset), 0)?;
    }
    store_single(g, at(0x1E0), zero)?;
    store_single(g, at(0x45C), zero)?;
    g.set_u32(at(0x1D4), 0)?;
    g.set_u32(at(0x1D8), 0)?;
    g.set_u32(0x8308_28EC, this)?;
    let banks = g.u32(0x830C_FDCC)?;
    g.set_u32(0x8308_28F0, banks)?;
    call(cpu, g, game, 0x8248_5E20, FRAME, &[this_raw])?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824A3C28(this)`: construct TheSpeechSystem. The original's first run of stores (vtable
/// 0x822FBD80, the callback 0x824A4E90 at `+0x18`, the settings records from `+0x1B898`, the empty
/// lists, the Attrib instance's empty field 0x830D0850) is written as the bytes it leaves, from the
/// tables below (taken from the disassembly), with `[0x830CFDBC]` / `[0x830CFEE4]` at `+0x1C` /
/// `+0x20` and `this` at 0x830846B0. The instance `+0x1BAE4` is bound (`sub_82B6D218`) to the
/// Attrib collection 0xD7EDBD362D7D2152 of the class 0xB29C3B2C13D96482 (0 when missing); the 104
/// rows of four tables and four float columns (`[+0x858, +0x8B98)` and `[+0x8BF8, +0x1B898)`) are
/// cleared, `+0x1BD2C` / `+0x1BD38` cleared, `+0x1BD30` / `+0x1BD3C` -1, `+0x1BE70` 0; then
/// `sub_824A9778(this)` and the cast tables ([`fill_cast_tables`]). Returns `this`.
pub(crate) fn construct_speech_system(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    const ZEROED: [(u32, u32); 37] = [
        (0x24, 0x1), (0x1BAF8, 0x1F), (0x1BB28, 0x1D), (0x1BB48, 0x2), (0x1BB4C, 0xF), (0x1BB6C, 0x1D),
        (0x1BB8C, 0x2), (0x1BB90, 0xF), (0x1BBB0, 0x1D), (0x1BBD0, 0x2), (0x1BBD4, 0xF), (0x1BBF4, 0x1D),
        (0x1BC14, 0x2), (0x1BC18, 0xF), (0x1BC38, 0x1D), (0x1BC58, 0x2), (0x1BC5C, 0xF), (0x1BC7C, 0x1D),
        (0x1BC9C, 0x2), (0x1BCA0, 0xF), (0x1BCC0, 0x1D), (0x1BCE0, 0x2), (0x1BCE4, 0xF), (0x1BD04, 0x1D),
        (0x1BD24, 0x2), (0x1BD28, 0x4), (0x1BD34, 0x4), (0x1BD70, 0x4), (0x1BD84, 0xC), (0x1BD9C, 0x4),
        (0x1BDAC, 0x4), (0x1BDC0, 0xC), (0x1BDD0, 0xB), (0x1BE10, 0x6), (0x1BE48, 0x4), (0x1BE58, 0x4),
        (0x1BE68, 0x4),
    ];
    const BYTES: [(u32, &[u8]); 37] = [
        (0x0, &[0x82, 0x2F, 0xBD, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x82, 0x4A, 0x4E, 0x90]),
        (0x1B898, &[0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00, 0x00, 0x00, 0x47, 0xBB, 0x80, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00]),
        (0x1B8D4, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00]),
        (0x1B8E0, &[0xFF, 0xFF, 0xFF, 0xFF, 0x00]),
        (0x1B8E8, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00]),
        (0x1B8F8, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00, 0x00, 0x00, 0x47, 0xBB, 0x80, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00]),
        (0x1B938, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00]),
        (0x1B944, &[0xFF, 0xFF, 0xFF, 0xFF, 0x00]),
        (0x1B94C, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00]),
        (0x1B95C, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00, 0x00, 0x00, 0x47, 0xBB, 0x80, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00]),
        (0x1B99C, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00]),
        (0x1B9A8, &[0xFF, 0xFF, 0xFF, 0xFF, 0x00]),
        (0x1B9B0, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00]),
        (0x1B9C0, &[0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00, 0x00, 0x00, 0x47, 0xBB, 0x80, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00]),
        (0x1B9FC, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00]),
        (0x1BA08, &[0xFF, 0xFF, 0xFF, 0xFF, 0x00]),
        (0x1BA10, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00]),
        (0x1BA20, &[0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00, 0x00, 0x00, 0x47, 0xBB, 0x80, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00]),
        (0x1BA5C, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00]),
        (0x1BA68, &[0xFF, 0xFF, 0xFF, 0xFF, 0x00]),
        (0x1BA70, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00]),
        (0x1BA80, &[0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x00, 0x00, 0x00, 0x47, 0xBB, 0x80, 0x00, 0x3F, 0x80, 0x00, 0x00, 0x40, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00]),
        (0x1BABC, &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01, 0x00]),
        (0x1BAC8, &[0xFF, 0xFF, 0xFF, 0xFF, 0x00]),
        (0x1BAD0, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x77, 0x00, 0x00, 0x01]),
        (0x1BAE0, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x83, 0x0D, 0x08, 0x50, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BB18, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BB5C, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BBA0, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BBE4, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BC28, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BC6C, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BCB0, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BCF4, &[0x00, 0x00, 0x00, 0x00, 0x42, 0xC8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BD40, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00]),
        (0x1BDE4, &[0x00, 0x00, 0x00, 0x68, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x68, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
        (0x1BE18, &[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x27, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x27, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x27, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]),
    ];
    const LIST_HEADS: [u32; 7] = [0x1BD68, 0x1BD7C, 0x1BD94, 0x1BDA4, 0x1BE40, 0x1BE50, 0x1BE60];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, len) in ZEROED {
        g.fill(at(offset), 0, len)?;
    }
    for (offset, bytes) in BYTES {
        g.set_span(at(offset), bytes)?;
    }
    for head in LIST_HEADS {
        g.set_u32(at(head), at(head))?;
        g.set_u32(at(head + 4), at(head))?;
    }
    let files = g.u32(0x830C_FDBC)?;
    g.set_u32(at(0x1C), files)?;
    let fs = g.u32(0x830C_FEE4)?;
    g.set_u32(at(0x20), fs)?;
    g.set_u32(0x8308_46B0, this)?;
    let database = g.u32(0x8308_4614)?;
    let class = call(cpu, g, game, 0x82B6_BC30, FRAME, &[u64::from(database), 0xB29C_3B2C_13D9_6482])?;
    let collection = if class as u32 != 0 {
        call(cpu, g, game, 0x82B6_DE10, FRAME, &[class, 0xD7ED_BD36_2D7D_2152])?
    } else {
        0
    };
    call(cpu, g, game, 0x82B6_D218, FRAME, &[this_raw.wrapping_add(0x1_BAE4), collection])?;
    g.fill(at(0x858), 0, 0x8B98 - 0x858)?;
    g.fill(at(0x8BF8), 0, 0x1_B898 - 0x8BF8)?;
    for (offset, value) in [(0x1_BD2Cu32, 0u32), (0x1_BD38, 0), (0x1_BD30, 0xFFFF_FFFF), (0x1_BD3C, 0xFFFF_FFFF), (0x1_BE70, 0)] {
        g.set_u32(at(offset), value)?;
    }
    call(cpu, g, game, 0x824A_9778, FRAME, &[this_raw])?;
    call(cpu, g, game, 0x824A_6C58, FRAME, &[this_raw])?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// The timed-event request [`schedule_manager_events`] and [`schedule_system_events`] build under
/// their scheduler's lock, with the bound callback {function, 0} already at the frame's `+0x50`: the
/// time `[time_at]`; the 0x34-byte request at the frame's `+0x60` cleared (`sub_82AE8798`) and filled
/// (the callback read back from `+0x50` at `+0`, `this` at `+8`, the thunk 0x82632D00 at `+0x20`,
/// `key` at `+0x24`, the next id from the counter 0x82FCB154 at `+0x28`, 0 at `+0x2C`); the time
/// record {time, 0} at `+0x50`; scheduled by `sub_82B93A30`. Returns the event.
fn schedule_request(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this: u32, key: u32, time_at: u32) -> Result<u64> {
    let sp = (cpu.r[1] as u32).wrapping_sub(frame);
    let (when, request) = (sp + 0x50, sp + 0x60);
    let time = g.u32(time_at)?;
    g.set_u32(request + 0x24, 0)?;
    call(cpu, g, game, 0x82AE_8798, frame, &[u64::from(request), 0, 0x34])?;
    let bound = g.u64(when)?;
    g.set_u32(request + 8, this)?;
    g.set_u32(when, time)?;
    g.set_u32(request + 0x2C, 0)?;
    let id = g.u32(0x82FC_B154)?;
    g.set_u32(request + 0x24, key)?;
    g.set_u32(request + 0x20, 0x8263_2D00)?;
    g.set_u64(request, bound)?;
    g.set_u32(request + 0x28, id)?;
    g.set_u32(0x82FC_B154, id.wrapping_add(1))?;
    call(cpu, g, game, 0x82B9_3A30, frame, &[u64::from(request), u64::from(when)])
}

/// `sub_82489B38(this)`: schedule the audio system's eighteen timed events on its own scheduler
/// `+0x258` (byte `+0x348` cleared first). Per event the bound callback {function, 0} goes to the
/// frame's `+0x50`, the scheduler's critical section `+0x268` is entered (`sub_82F9CB44`), the
/// request is built and scheduled ([`schedule_request`], the time `+0x25C`), the section left
/// (`sub_82F9CB54`) and the event kept by `sub_82380948(this + offset, it)`.
pub(crate) fn schedule_system_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    // (function, key, offset in `this`)
    const EVENTS: [(u32, u32, u64); 18] = [
        (0x8248_AA10, 0x8ED1_F150, 0x2F4),
        (0x8248_B178, 0x9703_D2A4, 0x2E0),
        (0x8248_AA00, 0xE617_0A35, 0x2E4),
        (0x8248_B248, 0xAA86_8679, 0x2E8),
        (0x8248_BA20, 0x7505_2452, 0x2EC),
        (0x82B6_1BB8, 0xC62C_7217, 0x2F8),
        (0x8248_C268, 0x8502_58F2, 0x30C),
        (0x8248_C218, 0x875C_CE08, 0x310),
        (0x8248_C000, 0xAA07_EB62, 0x314),
        (0x8248_C380, 0xC9AF_30D5, 0x318),
        (0x8248_C398, 0x7B11_9E4A, 0x31C),
        (0x82B6_1BB8, 0x0D07_20C2, 0x320),
        (0x82B6_1BB8, 0x3896_C078, 0x324),
        (0x82B6_1BB8, 0x14D9_0F8E, 0x328),
        (0x8248_C988, 0x9680_45F2, 0x338),
        (0x8248_BFC8, 0x667D_F414, 0x33C),
        (0x82B6_1BB8, 0xF3C5_F35C, 0x340),
        (0x8248_CBD8, 0x9EAC_5FD3, 0x344),
    ];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u8(this.wrapping_add(0x348), 0)?;
    let when = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let section = this_raw.wrapping_add(0x268);
    for (function, key, offset) in EVENTS {
        g.set_u32(when + 4, 0)?;
        g.set_u32(when, function)?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[section])?;
        let event = schedule_request(cpu, g, game, FRAME, this, key, this.wrapping_add(0x25C))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[section])?;
        call(cpu, g, game, 0x8238_0948, FRAME, &[this_raw.wrapping_add(offset), event])?;
    }
    Ok(())
}

/// `sub_82C5EBC0(size)`: the speech messages' allocation hook (installed by [`set_up_speech`]): a
/// tail call of `sub_828AAC28(size, [0x83036220], "SpeechAlloc", 1)`.
pub(crate) fn speech_alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let size = cpu.r[3];
    let which = g.u32(0x8303_6220)?;
    call(cpu, g, game, 0x828A_AC28, 0, &[size, u64::from(which), 0xFFFF_FFFF_820B_A8F0, 1]).map(drop)
}

/// `sub_82C5EBD8(block)`: the speech messages' free hook: the current heap (`sub_828AAF88`, called
/// with `block` in r3 as the original leaves it) frees `block` by its virtual 0xC (`heap, block,
/// 0`).
pub(crate) fn speech_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let block = cpu.r[3];
    let heap = call(cpu, g, game, 0x828A_AF88, FRAME, &[block])?;
    let function = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, function, FRAME, &[heap, block, 0]).map(drop)
}

/// The first bank in the list from `head` (nodes linked by `+0`, each bank 0x20 below its node)
/// whose code `+0x24` is `code`; 0 for none.
fn find_bank(g: &mut Guest, head: u32, code: u32) -> Result<u32> {
    let mut node = head;
    while node != 0 {
        let bank = node.wrapping_sub(0x20);
        let next = g.u32(node)?;
        if g.u32(bank.wrapping_add(0x24))? == code {
            return Ok(bank);
        }
        node = next;
    }
    Ok(0)
}

/// Copy the first 8 bytes of each of `bank`'s records (byte `+0x29` of them, 0x28 bytes apart from
/// `[bank+0x14]`) to `to`, 8 bytes apart (the original's doubleword loop).
fn copy_bank_params(g: &mut Guest, bank: u32, to: u32) -> Result<()> {
    let count = u32::from(g.u8(bank.wrapping_add(0x29))?);
    let records = g.u32(bank.wrapping_add(0x14))?;
    for i in 0..count {
        let value = g.u64(records.wrapping_add(8 + 0x28 * i))?;
        g.set_u64(to.wrapping_add(8 * i), value)?;
    }
    Ok(())
}

/// Queue a parameter change on `node`'s system (`[node+8]`): the 16-byte entry at the ring
/// `[sys+0x30] + [sys+0xCC]` (which then advances by 16) takes {0x82B463A8, node, param, value};
/// then `node`'s callback `+4`, if any, runs with (node, param) and the value in f1 (callers that
/// load f1 unconditionally, as the original does with `lfs f1`, set it themselves).
fn queue_param(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, node: u64, param: u64, value: f64) -> Result<()> {
    use crate::fp::store_single;
    let n = node as u32;
    let sys = g.u32(n.wrapping_add(8))?;
    let offset = g.u32(sys.wrapping_add(0xCC))?;
    let base = g.u32(sys.wrapping_add(0x30))?;
    g.set_u32(sys.wrapping_add(0xCC), offset.wrapping_add(0x10))?;
    let entry = base.wrapping_add(offset);
    store_single(g, entry.wrapping_add(0xC), value)?;
    g.set_u32(entry, 0x82B4_63A8)?;
    g.set_u32(entry.wrapping_add(4), n)?;
    g.set_u32(entry.wrapping_add(8), param as u32)?;
    let callback = g.u32(n.wrapping_add(4))?;
    if callback != 0 {
        cpu.f[1] = value;
        call(cpu, g, game, callback, frame, &[node, param])?;
    }
    Ok(())
}

/// `sub_82C5C318(this, style, k)`: bind speech channel k to its voice style (`+4 * (k + 0x7C)`;
/// style 3 stops there). Under the speech lock (`[[[0x830846B0] + 0x1C] + 8]`: hooks `+0x54` /
/// `+0x58` with the registers the original has there, else its critical section `+0x60`) the
/// banks "SnP1", "Rch0", "Rsp0", "Gai0", "HI20", "LI20", "Pn21", "Sen0", "PI20" are found in the
/// list `[[[speech + 0x1C] + 0xC]]`; the SnP1 and Pn21 parameters are copied to the frame
/// (`+0x50` and `+0x110`, [`copy_bank_params`]) with {0x7FF7FFF1, 5.0} over the first and
/// {0x7FF7FFF1, 0.0} over the third Pn21 one. For styles 0 (stereo), 1 (6-channel) and 2
/// (distance-based) the node list in the frame (`+0x60`, 12-byte {params, bank, kind} entries) is
/// built into a patch (`sub_82B48C48([[speech + 0x1C] + 8], 0, count, list)`; its nodes `+0x50` at
/// `+4 * (k + 0x10C)`, the patch at `+4 * (k + 0x10E)`, the style's name at the patch's `+0x14`),
/// the channel's node indices go to its 0x2C-byte record (`+0x2C * k`), the style's parameters are
/// queued ([`queue_param`]), and the node `+0x28` gets {0x7FF7FFF4, the style's level} by its
/// virtual 4 after `sub_82B46260(Sen0, 0, record)`; the distance style first runs
/// `sub_82C5E2D8(this, k)`. Then every style: `sub_82B46260(Sen0, 0, record)`, the record
/// {0x7FF7FFF4, the speech system's virtual 0x20} to the node `+0x20` by its virtual 4.
pub(crate) fn bind_voice_style(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{load_single, store_single};
    const FRAME: u32 = 0x1A0;
    const LEVEL: u32 = 0x7FF7_FFF4;
    let (this_raw, style, k_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let (this, k) = (this_raw as u32, k_raw as u32);
    let at = |offset: u32| this.wrapping_add(offset);
    let style_slot = at(k.wrapping_add(0x7C) << 2);
    g.set_u32(style_slot, style as u32)?;
    if style as u32 as i32 == 3 {
        return Ok(());
    }
    let lock = g.u32(g.u32(g.u32(0x8308_46B0)?.wrapping_add(0x1C))?.wrapping_add(8))?;
    let enter = g.u32(lock.wrapping_add(0x54))?;
    if enter == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, enter, FRAME, &[])?;
    }
    let speech = g.u32(0x8308_46B0)?;
    let head = g.u32(g.u32(g.u32(speech.wrapping_add(0x1C))?.wrapping_add(0xC))?)?;
    let [snp1, rch0, rsp0, gai0, hi20, li20, pn21, sen0, pi20] = {
        let mut banks = [0u32; 9];
        for (bank, code) in banks.iter_mut().zip([0x536E_5031u32, 0x5263_6830, 0x5273_7030, 0x4761_6930, 0x4849_3230, 0x4C49_3230, 0x506E_3231, 0x5365_6E30, 0x5049_3230]) {
            *bank = find_bank(g, head, code)?;
        }
        banks
    };
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (snp1_params, pn21_params, list) = (sp + 0x50, sp + 0x110, sp + 0x60);
    copy_bank_params(g, snp1, snp1_params)?;
    g.set_u32(snp1_params, 0x7FF7_FFF1)?;
    let five = load_single(g, 0x821F_1790)?;
    store_single(g, snp1_params + 4, five)?;
    copy_bank_params(g, pn21, pn21_params)?;
    let style = g.u32(style_slot)?;
    g.set_u32(sp + 0x120, 0x7FF7_FFF1)?;
    let zero = load_single(g, 0x8216_5A10)?;
    store_single(g, sp + 0x124, zero)?;
    let record = at(k.wrapping_mul(0x2C));
    let nodes_slot = at(k.wrapping_add(0x10C) << 2);
    let patch_slot = at(k.wrapping_add(0x10E) << 2);
    let system = g.u32(speech.wrapping_add(0x1C))?;
    if style < 3 {
        // (params, bank, kind) per node; the stereo and 6-channel lists differ in their kinds.
        let near = if style == 1 { 6 } else { 2 };
        let entries: Vec<(u32, u32, u8)> = if style == 2 {
            vec![(snp1_params, snp1, 2), (0, rch0, 2), (0, rsp0, 2), (0, pi20, 2), (0, sen0, 2), (0, gai0, 2), (0, hi20, 2), (0, li20, 2), (0, sen0, 2), (pn21_params, pn21, 6), (0, sen0, 6)]
        } else {
            vec![(snp1_params, snp1, near), (0, rch0, near), (0, rsp0, near), (0, gai0, near), (0, hi20, near), (0, li20, near), (0, sen0, near), (pn21_params, pn21, 6), (0, sen0, 6)]
        };
        for (i, &(params, bank, kind)) in entries.iter().enumerate() {
            let entry = list + 12 * i as u32;
            g.set_u32(entry, params)?;
            g.set_u32(entry + 4, bank)?;
            g.set_u8(entry + 8, kind)?;
        }
        if style != 2 {
            for word in 0..6u32 {
                g.set_u32(sp + 0xCC + 4 * word, 0)?;
            }
        }
        let indices: [u32; 11] = if style == 2 { [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xA] } else { [0, 1, 2, 0xFFFF_FFFF, 0xFFFF_FFFF, 3, 4, 5, 6, 7, 8] };
        for (i, index) in indices.into_iter().enumerate() {
            g.set_u32(record + 4 * i as u32, index)?;
        }
        let owner = g.u32(system.wrapping_add(8))?;
        let patch = call(cpu, g, game, 0x82B4_8C48, FRAME, &[u64::from(owner), 0, entries.len() as u64, u64::from(list)])? as u32;
        g.set_u32(nodes_slot, patch.wrapping_add(0x50))?;
        g.set_u32(patch_slot, patch)?;
        let name = [0x820B_A864u32, 0x820B_A888, 0x820B_A8B0][style as usize];
        g.set_u32(patch.wrapping_add(0x14), name)?;
        let node_at = |g: &mut Guest, index_at: u32| -> Result<u64> {
            let index = g.u32(record.wrapping_add(index_at))?;
            let nodes = g.u32(nodes_slot)?;
            Ok(u64::from(g.u32(nodes.wrapping_add(index << 2))?))
        };
        if style == 2 {
            let node = node_at(g, 0xC)?;
            let three = load_single(g, 0x8206_3B08)?;
            cpu.f[1] = three;
            queue_param(cpu, g, game, FRAME, node, 2, three)?;
            call(cpu, g, game, 0x82C5_E2D8, FRAME, &[this_raw, k_raw])?;
        } else if style == 1 {
            let node = node_at(g, 0x24)?;
            queue_param(cpu, g, game, FRAME, node, 1, zero)?;
            let node = node_at(g, 0x24)?;
            let thousand = load_single(g, 0x8225_6FE8)?;
            cpu.f[1] = thousand;
            queue_param(cpu, g, game, FRAME, node, 2, thousand)?;
        }
        let level_record = sp + [0xE8u32, 0xF8, 0x100][style as usize];
        call(cpu, g, game, 0x82B4_6260, FRAME, &[u64::from(sen0), 0, u64::from(level_record)])?;
        let speech = g.u32(0x8308_46B0)?;
        let node = node_at(g, 0x28)?;
        let holder = g.u32(speech.wrapping_add(0x1C))?;
        let level = if style == 0 { g.u32(g.u32(holder.wrapping_add(0x24))?)? } else { g.u32(g.u32(holder.wrapping_add(8))?.wrapping_add(0x34))? };
        g.set_u32(level_record, LEVEL)?;
        g.set_u32(level_record + 4, level)?;
        let function = g.u32(g.u32(node as u32)?.wrapping_add(4))?;
        call(cpu, g, game, function, FRAME, &[node, 0, u64::from(level_record)])?;
    }
    let tail = sp + 0xF0;
    call(cpu, g, game, 0x82B4_6260, FRAME, &[u64::from(sen0), 0, u64::from(tail)])?;
    let speech = g.u32(0x8308_46B0)?;
    let function = g.u32(g.u32(speech)?.wrapping_add(0x20))?;
    let value = call(cpu, g, game, function, FRAME, &[u64::from(speech)])?;
    g.set_u32(tail + 4, value as u32)?;
    g.set_u32(tail, LEVEL)?;
    let index = g.u32(record.wrapping_add(0x20))?;
    let nodes = g.u32(nodes_slot)?;
    let node = g.u32(nodes.wrapping_add(index << 2))?;
    let function = g.u32(g.u32(node)?.wrapping_add(4))?;
    call(cpu, g, game, function, FRAME, &[u64::from(node), 0, u64::from(tail)])?;
    let lock = g.u32(g.u32(g.u32(0x8308_46B0)?.wrapping_add(0x1C))?.wrapping_add(8))?;
    let leave = g.u32(lock.wrapping_add(0x58))?;
    if leave == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, leave, FRAME, &[]).map(drop)
    }
}

/// `sub_824344F0(pool)`: take a block from the pool: its free list `+0` (popped), else a fresh one
/// from its allocator (`sub_823D0F70(pool + 0xC, [pool+0x18], 0)`); a block raises the live count
/// `+4` and, past it, the high-water mark `+8`. Returns the block (0 when there is none).
pub(crate) fn pool_take(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let pool_raw = cpu.r[3];
    let pool = pool_raw as u32;
    let head = g.u32(pool)?;
    let block = if head != 0 {
        let next = g.u32(head)?;
        g.set_u32(pool, next)?;
        cpu.r[3] = u64::from(head);
        head
    } else {
        let size = g.u32(pool.wrapping_add(0x18))?;
        call(cpu, g, game, 0x823D_0F70, FRAME, &[pool_raw.wrapping_add(0xC), u64::from(size), 0])? as u32
    };
    if block != 0 {
        let live = g.u32(pool.wrapping_add(4))?.wrapping_add(1);
        let most = g.u32(pool.wrapping_add(8))?;
        g.set_u32(pool.wrapping_add(4), live)?;
        if live > most {
            g.set_u32(pool.wrapping_add(8), live)?;
        }
    }
    Ok(())
}

/// `sub_828A47D8(first, last, depth)`: the introsort loop over doublewords (unsigned). While more
/// than 28 remain and `depth` is above 0: the pivot is the median of the first, middle and last
/// (the original's comparisons), the range is partitioned by its unguarded scans and swaps, the
/// right part sorted by `sub_828A47D8(split, last, depth - 1)` and the loop goes on with the left.
/// Then, with `depth` at 0, the rest is heap-sorted (`sub_828A4900(first, last, last)`).
pub(crate) fn introsort_u64(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let first_raw = cpu.r[3];
    let first = first_raw as u32;
    let (mut last, mut depth) = (cpu.r[4], cpu.r[5]);
    let wide = |last: u64| ((last as u32).wrapping_sub(first) & 0xFFFF_FFF8) as i32 > 0xE0;
    while wide(last) && depth as u32 as i32 > 0 {
        let end = last as u32;
        let mid = (((end.wrapping_sub(first) as i32) >> 3) / 2) as u32;
        let (first_at, mid_at, last_at) = (first, first.wrapping_add(mid << 3), end.wrapping_sub(8));
        let (a, c) = (g.u64(first_at)?, g.u64(last_at)?);
        let b = g.u64(mid_at)?;
        let pick = if a < b {
            if b < c {
                mid_at
            } else if a < c {
                last_at
            } else {
                first_at
            }
        } else if a < c {
            first_at
        } else if b < c {
            last_at
        } else {
            mid_at
        };
        let pivot = g.u64(pick)?;
        let (mut low, mut high) = (first, end);
        loop {
            let mut value = g.u64(low)?;
            while value < pivot {
                low = low.wrapping_add(8);
                value = g.u64(low)?;
            }
            loop {
                high = high.wrapping_sub(8);
                if g.u64(high)? <= pivot {
                    break;
                }
            }
            if low >= high {
                break;
            }
            let other = g.u64(high)?;
            g.set_u64(low, other)?;
            low = low.wrapping_add(8);
            g.set_u64(high, value)?;
        }
        depth = depth.wrapping_sub(1);
        call(cpu, g, game, 0x828A_47D8, FRAME, &[u64::from(low), last, depth])?;
        last = u64::from(low);
    }
    if depth as u32 == 0 {
        call(cpu, g, game, 0x828A_4900, FRAME, &[first_raw, last, last])?;
    }
    Ok(())
}

/// `sub_82632D00(arg, bound)`: the timed events' bound-call thunk (the request's `+0x20`, see
/// [`schedule_request`]): tail-call `[bound]` with (`[bound+8] + [bound+4]`, `arg`).
pub(crate) fn call_bound_member(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (arg, bound) = (cpu.r[3], cpu.r[4] as u32);
    let target = g.u32(bound)?;
    let this = u64::from(g.u32(bound.wrapping_add(8))?) + u64::from(g.u32(bound.wrapping_add(4))?);
    call(cpu, g, game, target, 0, &[this, arg]).map(drop)
}

/// `sub_824955A8(this, message)`: an object's start event (scheduled by [`start_object_events`]): a
/// tail branch to `sub_824955B8(this, [message+0x10] (doubleword), byte [message+0x18])`.
pub(crate) fn object_start_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, message) = (cpu.r[3], cpu.r[4] as u32);
    let flag = g.u8(message.wrapping_add(0x18))?;
    let key = g.u64(message.wrapping_add(0x10))?;
    call(cpu, g, game, 0x8249_55B8, 0, &[this, key, u64::from(flag)]).map(drop)
}

/// `sub_82495E18(this, message)`: an object's stop event: a tail branch to
/// `sub_82495E20(this, [message+0x10] (doubleword))`.
pub(crate) fn object_stop_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this = cpu.r[3];
    let key = g.u64((cpu.r[4] as u32).wrapping_add(0x10))?;
    call(cpu, g, game, 0x8249_5E20, 0, &[this, key]).map(drop)
}

/// `sub_824955B8(this, key, flag)`: an object's start. The collection of class 0x5831CB95F3E90598
/// that `key` names is bound into the frame's `+0x50` (`sub_82489A20`; nothing more without one).
/// With `[this+0x18]` set: from its record (`[+0x54]`) the count `+8` and the float `+4`; the
/// words at `sub_82489A88` (a second count) and `sub_82489AE0` (a speech kind); the bytes of the
/// fields 0x9574DCC8B216CE79 (a world flag) and 0xBF45D439FAC71A2E (`sub_82B72420`, the zero block
/// 0x830D0850 when missing). A count above 0 queues kind 5 (`sub_82495828(this, key, 5, count, -,
/// flag, byte)` with the float in f1); a second count, with `+0x160` not above 0 and byte `+0x174`
/// set, queues kind 2 with it and sets `+0x160` to the word field 0x9DAD777AFEA4E73C times 0.001.
/// Speech kind 2 or 1 posts speech event 0x4B2 or 0x4B7 (`sub_824ACBC0([0x830CFDDC], id, 0)`)
/// when the low byte of `sub_82487ED0` is 0; the world flag, with the world's (`[0x830CFDE4]`)
/// `+0x4B4` 4 and `+0x470` 9, sets its `+0x5E4` to 2. Then `sub_82496258(this, key)` and
/// `sub_82495B78(this, key)`. The collection is released (`sub_82B69978`).
pub(crate) fn start_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{fcfid, frsp, load_single, mul_single, store_single};
    const FRAME: u32 = 0xC0;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let (this_raw, key, flag) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let this = this_raw as u32;
    let binding = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    call(cpu, g, game, 0x8248_9A20, FRAME, &[u64::from(binding), key])?;
    let collection = g.u32(binding)?;
    if collection == 0 {
        return Ok(());
    }
    if g.u32(this.wrapping_add(0x18))? != 0 {
        let field = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, name: u64| -> Result<u32> {
            let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), name, 0])? as u32;
            Ok(if at == 0 { ZERO_BLOCK } else { at })
        };
        let record = g.u32(binding + 4)?;
        let count = g.u32(record.wrapping_add(8))?;
        let at = call(cpu, g, game, 0x8248_9A88, FRAME, &[u64::from(binding)])? as u32;
        let second = g.u32(at)?;
        let at = call(cpu, g, game, 0x8248_9AE0, FRAME, &[u64::from(binding)])? as u32;
        let speech_kind = g.u32(at)?;
        let at = field(cpu, g, game, 0x9574_DCC8_B216_CE79)?;
        let world_flag = g.u8(at)?;
        let float = load_single(g, record.wrapping_add(4))?;
        let at = field(cpu, g, game, 0xBF45_D439_FAC7_1A2E)?;
        let byte = g.u8(at)?;
        if count as i32 > 0 {
            cpu.f[1] = float;
            let r7 = cpu.r[7];
            call(cpu, g, game, 0x8249_5828, FRAME, &[this_raw, key, 5, u64::from(count), r7, flag, u64::from(byte)])?;
        }
        if second != 0 {
            let zero = load_single(g, 0x8216_5A10)?;
            if !(load_single(g, this.wrapping_add(0x160))? > zero) && g.u8(this.wrapping_add(0x174))? != 0 {
                cpu.f[1] = float;
                let r7 = cpu.r[7];
                call(cpu, g, game, 0x8249_5828, FRAME, &[this_raw, key, 2, u64::from(second), r7, flag, u64::from(byte)])?;
                let at = field(cpu, g, game, 0x9DAD_777A_FEA4_E73C)?;
                let raw = g.u32(at)? as i32;
                let thousandth = load_single(g, 0x8206_3A48)?;
                store_single(g, this.wrapping_add(0x160), mul_single(frsp(fcfid(i64::from(raw))), thousandth))?;
            }
        }
        if speech_kind == 2 || speech_kind == 1 {
            let speech = g.u32(0x830C_FDDC)?;
            let ready = call(cpu, g, game, 0x8248_7ED0, FRAME, &[])?;
            if ready as u8 == 0 {
                let id = if speech_kind == 2 { 0x4B2 } else { 0x4B7 };
                call(cpu, g, game, 0x824A_CBC0, FRAME, &[u64::from(speech), id, 0])?;
            }
        }
        if world_flag != 0 {
            let world = g.u32(0x830C_FDE4)?;
            if g.u32(world.wrapping_add(0x4B4))? == 4 && g.u32(world.wrapping_add(0x470))? == 9 {
                g.set_u32(world.wrapping_add(0x5E4), 2)?;
            }
        }
        call(cpu, g, game, 0x8249_6258, FRAME, &[this_raw, key])?;
        call(cpu, g, game, 0x8249_5B78, FRAME, &[this_raw, key])?;
    }
    call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)]).map(drop)
}

/// `sub_8248B178(this, message)`: a tail branch to `sub_824A4EE8([0x830CFDDC], [message+0x10],
/// [message+0x14], 0, [message+0x18])`: play the speech the message names.
pub(crate) fn play_speech_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let message = cpu.r[4] as u32;
    let extra = g.u32(message.wrapping_add(0x18))?;
    let id = g.u32(message.wrapping_add(0x14))?;
    let kind = g.u32(message.wrapping_add(0x10))?;
    let speech = g.u32(0x830C_FDDC)?;
    call(cpu, g, game, 0x824A_4EE8, 0, &[u64::from(speech), u64::from(kind), u64::from(id), 0, u64::from(extra)]).map(drop)
}

/// `sub_8248AA00(this, message)`: a tail branch to `sub_8248AD20(this, [message+0x10], [message+0x18]
/// (doubleword))`.
pub(crate) fn system_event_ad20(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, message) = (cpu.r[3], cpu.r[4] as u32);
    let value = g.u64(message.wrapping_add(0x18))?;
    let id = g.u32(message.wrapping_add(0x10))?;
    call(cpu, g, game, 0x8248_AD20, 0, &[this, u64::from(id), value]).map(drop)
}

/// `sub_8248B248(this, message)`: a tail branch to `sub_8248B258(this, [message+0x10], [message+0x18]
/// (doubleword))`.
pub(crate) fn system_event_b258(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, message) = (cpu.r[3], cpu.r[4] as u32);
    let value = g.u64(message.wrapping_add(0x18))?;
    let id = g.u32(message.wrapping_add(0x10))?;
    call(cpu, g, game, 0x8248_B258, 0, &[this, u64::from(id), value]).map(drop)
}

/// `sub_8248BA20(this, message)`: by `[message+0x10]` (above 3: nothing), a tail call of the speech
/// system's (`[0x830CFDDC]`) virtual 8 with 0 for 0 and 1, with 1 for 2 and 3.
pub(crate) fn speech_switch_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let state = g.u32((cpu.r[4] as u32).wrapping_add(0x10))?;
    if state > 3 {
        return Ok(());
    }
    let speech = g.u32(0x830C_FDDC)?;
    let function = g.u32(g.u32(speech)?.wrapping_add(8))?;
    call(cpu, g, game, function, 0, &[u64::from(speech), u64::from(state >= 2)]).map(drop)
}

/// `sub_8248C218(this, message)`: the six words at `message + 0x10` to the frame's `+0x50`, posted
/// to the speech system as `sub_824ACD00([0x830CFDDC], [message+0x28], sp+0x50)`.
pub(crate) fn speech_request_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let message = cpu.r[4] as u32;
    let block = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    for k in 0..6u32 {
        let word = g.u32(message.wrapping_add(0x10 + 4 * k))?;
        g.set_u32(block + 4 * k, word)?;
    }
    let id = g.u32(message.wrapping_add(0x28))?;
    let speech = g.u32(0x830C_FDDC)?;
    call(cpu, g, game, 0x824A_CD00, FRAME, &[u64::from(speech), u64::from(id), u64::from(block)]).map(drop)
}

/// `sub_8248BFC8(this, message)`: with `[message+0x14]` 0 and `[message+0x18]` above 0, `this+0x45C`
/// takes the double at `[[0x830CFDBC] + 8] + 8` as a single.
pub(crate) fn note_clock_event(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (this, message) = (cpu.r[3] as u32, cpu.r[4] as u32);
    if g.u32(message.wrapping_add(0x14))? != 0 || g.u32(message.wrapping_add(0x18))? as i32 <= 0 {
        return Ok(());
    }
    let clock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let time = crate::fp::load_double(g, clock.wrapping_add(8))?;
    crate::fp::store_single(g, this.wrapping_add(0x45C), time)
}

/// `sub_8248CBD8(this, message)`: a tail branch to `sub_8249C558([0x830CFDE4], 3 if byte
/// [message+0x14] is set else 1, [message+0x10], 0)` on the world.
pub(crate) fn world_state_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let message = cpu.r[4] as u32;
    let flag = g.u8(message.wrapping_add(0x14))?;
    let value = g.u32(message.wrapping_add(0x10))?;
    let world = g.u32(0x830C_FDE4)?;
    call(cpu, g, game, 0x8249_C558, 0, &[u64::from(world), if flag == 0 { 1 } else { 3 }, u64::from(value), 0]).map(drop)
}

/// `sub_8248B918(this, message)`: when the world's (`[0x830CFDE4]`) virtual 0x14 (called with the
/// message still in r4) returns a set low byte, `sub_8249E498(world, 0xB, 0)`; then byte `+0x3AD` =
/// 1 when byte `+0x3AC` is set.
pub(crate) fn world_ready_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let world = g.u32(0x830C_FDE4)?;
    let function = g.u32(g.u32(world)?.wrapping_add(0x14))?;
    let ready = call(cpu, g, game, function, FRAME, &[u64::from(world)])?;
    if ready as u8 != 0 {
        call(cpu, g, game, 0x8249_E498, FRAME, &[u64::from(world), 0xB, 0])?;
    }
    if g.u8(this.wrapping_add(0x3AC))? != 0 {
        g.set_u8(this.wrapping_add(0x3AD), 1)?;
    }
    Ok(())
}

/// `sub_8248C380(this, message)`: a tail branch to `sub_824AB590([0x830CFDDC], [message+0x14],
/// [message+0x10])`: queue speech by id.
pub(crate) fn queue_speech_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let message = cpu.r[4] as u32;
    let id = g.u32(message.wrapping_add(0x10))?;
    let key = g.u32(message.wrapping_add(0x14))?;
    let speech = g.u32(0x830C_FDDC)?;
    call(cpu, g, game, 0x824A_B590, 0, &[u64::from(speech), u64::from(key), u64::from(id)]).map(drop)
}

/// `sub_8248C398(this, message)`: unless the state `+0x3E8` is 2, 4 or 5, the three slots at `+0x47C`
/// (`{id, 0, 0}` each, 0x68 the empty id; the first id cleared to 0) take the ids
/// `[message+0x10]`, `+0x14` and `+0x18` (at `+0x488`, `+0x494`, `+0x4A0`), and `+0x46C` counts 1
/// plus each id that is not 0x68.
pub(crate) fn set_slots_event(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (this, message) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let state = g.u32(this.wrapping_add(0x3E8))?;
    if state == 2 || state == 4 || state == 5 {
        return Ok(());
    }
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, value) in [(0x480, 0), (0x484, 0), (0x47C, 0x68), (0x488, 0x68), (0x48C, 0), (0x490, 0), (0x494, 0x68), (0x498, 0), (0x49C, 0), (0x4A0, 0x68), (0x4A4, 0), (0x4A8, 0), (0x47C, 0)] {
        g.set_u32(at(offset), value)?;
    }
    let mut count = 1u32;
    g.set_u32(at(0x46C), count)?;
    for (k, slot) in [0x488u32, 0x494, 0x4A0].into_iter().enumerate() {
        let id = g.u32(message.wrapping_add(0x10 + 4 * k as u32))?;
        g.set_u32(at(slot), id)?;
        count += u32::from(id != 0x68);
        g.set_u32(at(0x46C), count)?;
    }
    Ok(())
}

/// `sub_8248C470(this, message)`: the registry (`[[[0x830CFD94] + 0xDC] + 0x148]`, its virtual 0x14)
/// finds the entry for the doubleword `[message+0x10]` (put at the frame's `+0x50`); with one, its
/// collection's (`+0x14`) kind (`sub_824639E8`) 7, 0x27, 0x28, 0x29, 0x2E or 0x30 and byte
/// `[message+0x18]` set, the 0x2C-byte message {0x875CCE08, 0, 0x2C, 0, six zero words, 0x810A}
/// built at `+0x80` is posted under the critical section `+0x268` (`sub_82B938D8(it, sp+0x50, 9)`,
/// the frame's `+0x50` word now the time `+0x25C`).
pub(crate) fn speech_cue_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let (this_raw, message) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let key = g.u64(message.wrapping_add(0x10))?;
    g.set_u64(sp + 0x50, key)?;
    let registry = g.u32(g.u32(g.u32(0x830C_FD94)?.wrapping_add(0xDC))?.wrapping_add(0x148))?;
    let function = g.u32(g.u32(registry)?.wrapping_add(0x14))?;
    let found = call(cpu, g, game, function, FRAME, &[u64::from(registry), u64::from(sp + 0x50)])? as u32;
    if found == 0 {
        return Ok(());
    }
    let collection = g.u32(found.wrapping_add(0x14))?;
    let at = call(cpu, g, game, 0x8246_39E8, FRAME, &[u64::from(collection)])? as u32;
    let flag = g.u8(message.wrapping_add(0x18))?;
    let kind = g.u32(at)?;
    if flag == 0 || ![7, 0x27, 0x28, 0x29, 0x2E, 0x30].contains(&kind) {
        return Ok(());
    }
    for k in 0..6u32 {
        g.set_u32(sp + 0x60 + 4 * k, 0)?;
    }
    for (offset, value) in [(0x80, 0x875C_CE08), (0x84, 0), (0x88, 0x2C), (0x8C, 0)] {
        g.set_u32(sp + offset, value)?;
    }
    for k in 0..6u32 {
        g.set_u32(sp + 0x90 + 4 * k, 0)?;
    }
    g.set_u32(sp + 0xA8, 0x810A)?;
    let section = this_raw.wrapping_add(0x268);
    call(cpu, g, game, 0x82F9_CB44, FRAME, &[section])?;
    let time = g.u32(this.wrapping_add(0x25C))?;
    g.set_u32(sp + 0x50, time)?;
    call(cpu, g, game, 0x82B9_38D8, FRAME, &[u64::from(sp + 0x80), u64::from(sp + 0x50), 9])?;
    call(cpu, g, game, 0x82F9_CB54, FRAME, &[section]).map(drop)
}

/// `sub_8248C268(this, message)`: the 0x84-byte block at `message + 0x10` copied to the frame's
/// `+0x50` (`sub_82F52B30`), its `+0x20` word then 5, or 6 when the audio system's (`[0x830CFDC4]`)
/// byte `+0x441` is set; a block whose first word is 0 takes 1 or 2 there for the state `+0x40C`
/// 0x23 or 0x24. Event `[message+0x94]` 0x6047 goes to the speech system (`sub_824AA550(
/// [0x830CFDDC], id, sp+0x50)`) as 0x6047, 0x6006 and 0x6008, but only while the clock (`[[
/// 0x830CFDBC] + 8] + 8`) is within 2.0 of the time noted at `+0x45C`; any other event goes as itself.
pub(crate) fn speech_setting_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::{abs_double, frsp, load_double, load_single, sub_single};
    const FRAME: u32 = 0xF0;
    let (this, message) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let block = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let id = g.u32(message.wrapping_add(0x94))?;
    call(cpu, g, game, 0x82F5_2B30, FRAME, &[u64::from(block), u64::from(message.wrapping_add(0x10)), 0x84])?;
    let first = g.u32(block)?;
    let system = g.u32(0x830C_FDC4)?;
    let mode = if g.u8(system.wrapping_add(0x441))? != 0 { 6 } else { 5 };
    g.set_u32(block + 0x20, mode)?;
    if first == 0 {
        match g.u32(this.wrapping_add(0x40C))? {
            0x23 => g.set_u32(block, 1)?,
            0x24 => g.set_u32(block, 2)?,
            _ => {}
        }
    }
    let post = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u32| -> Result<()> {
        let speech = g.u32(0x830C_FDDC)?;
        call(cpu, g, game, 0x824A_A550, FRAME, &[u64::from(speech), u64::from(id), u64::from(block)]).map(drop)
    };
    if id != 0x6047 {
        return post(cpu, g, game, id);
    }
    let noted = load_single(g, this.wrapping_add(0x45C))?;
    let clock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let now = frsp(load_double(g, clock.wrapping_add(8))?);
    if !(abs_double(sub_single(now, noted)) < load_single(g, 0x8206_0C50)?) {
        return Ok(());
    }
    for id in [0x6047, 0x6006, 0x6008] {
        post(cpu, g, game, id)?;
    }
    Ok(())
}

/// `sub_8248C000(this, message)`: the 0x38-byte block at `message + 0x20` copied to the frame's
/// `+0x70`. With the state `+0x40C` below 0x68 and the block's first two words 0: the Attrib
/// instance at `+0x50` ({0, the zero block 0x830D0850, 0, 0}) is bound (`sub_824837D0`) to the
/// state's key in the speech system's table (`[0x830CFDDC] + 0x1BE78 + 8·state`, 0xD7EDBD362D7D2152
/// when 0) and the block's two words become its fields (`sub_82483A88`, `sub_82483980`). Event
/// `[message+0x58]` 0x11F is posted only for the first node of the list `[[+0x2A4] + 0x10]` (next
/// `+4`) whose `+0x54` is the state and whose target `+0xA4` is set, and only when the message's
/// position (`+0x10`) is under 10.0 from the target's (`+0x30`) ([`super::sfx::distance`]); any
/// other event is posted as is: `sub_824AC560([0x830CFDDC], event, state, sp+0x70, 2, 0)`. The
/// instance is then released (`sub_82B69978`). Otherwise the event goes with `[message+0x5C]` in
/// place of the state, unless that is 0x68.
pub(crate) fn speech_line_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xE0;
    let (this, message) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (binding, block) = (sp + 0x50, sp + 0x70);
    let event = g.u32(message.wrapping_add(0x58))?;
    call(cpu, g, game, 0x82F5_2B30, FRAME, &[u64::from(block), u64::from(message.wrapping_add(0x20)), 0x38])?;
    let state = g.u32(this.wrapping_add(0x40C))?;
    let other = g.u32(message.wrapping_add(0x5C))?;
    let post = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, event: u32, value: u32| -> Result<()> {
        let speech = g.u32(0x830C_FDDC)?;
        call(cpu, g, game, 0x824A_C560, FRAME, &[u64::from(speech), u64::from(event), u64::from(value), u64::from(block), 2, 0]).map(drop)
    };
    if state as i32 >= 0x68 || g.u32(block)? != 0 || g.u32(block + 4)? != 0 {
        return if other == 0x68 { Ok(()) } else { post(cpu, g, game, event, other) };
    }
    let speech = g.u32(0x830C_FDDC)?;
    g.set_u32(binding, 0)?;
    g.set_u32(binding + 8, 0)?;
    g.set_u32(binding + 0xC, 0)?;
    g.set_u32(binding + 4, 0x830D_0850)?;
    let mut key = g.u64(speech.wrapping_add(state.wrapping_add(0x37CF) << 3))?;
    if key == 0 {
        key = 0xD7ED_BD36_2D7D_2152;
    }
    call(cpu, g, game, 0x8248_37D0, FRAME, &[u64::from(binding), key])?;
    let at = call(cpu, g, game, 0x8248_3A88, FRAME, &[u64::from(binding)])? as u32;
    let word = g.u32(at)?;
    g.set_u32(block, word)?;
    let at = call(cpu, g, game, 0x8248_3980, FRAME, &[u64::from(binding)])? as u32;
    let word = g.u32(at)?;
    g.set_u32(block + 4, word)?;
    if event != 0x11F {
        post(cpu, g, game, event, state)?;
    } else {
        let owner = g.u32(this.wrapping_add(0x2A4))?;
        if owner != 0 {
            let mut node = g.u32(owner.wrapping_add(0x10))?;
            let here = unsafe { crate::vmx::lvx128_ps(g, message.wrapping_add(0x10))? };
            let mut near = None;
            while node != 0 {
                if g.u32(node.wrapping_add(0x54))? == state {
                    let target = g.u32(node.wrapping_add(0xA4))?;
                    if target != 0 {
                        let there = unsafe { crate::vmx::lvx128_ps(g, target.wrapping_add(0x30))? };
                        let bits = unsafe { super::sfx::distance(here, there) };
                        for k in 0..4 {
                            g.set_u32(sp + 0x60 + 4 * k, bits)?;
                        }
                        near = Some(crate::fp::single_from_bits(bits));
                        break;
                    }
                }
                node = g.u32(node.wrapping_add(4))?;
            }
            if let Some(distance) = near {
                if distance < crate::fp::load_single(g, 0x8219_63E4)? {
                    post(cpu, g, game, 0x11F, state)?;
                }
            }
        }
    }
    let bound = g.u32(binding)?;
    if bound != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

/// `sub_8248AA10(this, message)`: the audio settings the collection of class 0x1FCCED72C8A5FE81
/// keyed `[message+0x10]` holds (`sub_82B69B08`, bound at the frame's `+0x50` by `sub_82B6CC78`;
/// each field from `sub_82B72420`, the zero block 0x830D0850 when missing or without one): the word
/// 0x79948D742323546E to `+0x4AC`; a nonzero word 0x82807031E3C54B0A to `+0x4B0`, then given to the
/// world (`sub_82499468([0x830CFDE4], 2, it)`) and `+0x428` = 1 for 4 or 5 (read back), else 0; the
/// byte 0xC776DA2C14C2E21E to byte `+0x42C`, `+0x430` = 1.0 when it turns on; a set byte
/// 0xAD26F2F77FAAFC4D clears `+0x1D4`, `+0x1D8`, byte `+0x1DC` and `+0x1E0` (0.0). The collection is
/// released (`sub_82B69978`).
pub(crate) fn audio_settings_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let (this, message) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let binding = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let key = g.u64(message.wrapping_add(0x10))?;
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x1FCC_ED72_C8A5_FE81, key])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(binding), reference])?;
    let collection = g.u32(binding)?;
    let field = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, name: u64| -> Result<u32> {
        if collection == 0 {
            return Ok(ZERO_BLOCK);
        }
        let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), name, 0])? as u32;
        Ok(if at == 0 { ZERO_BLOCK } else { at })
    };
    let at = field(cpu, g, game, 0x7994_8D74_2323_546E)?;
    let word = g.u32(at)?;
    g.set_u32(this.wrapping_add(0x4AC), word)?;
    let at = field(cpu, g, game, 0x8280_7031_E3C5_4B0A)?;
    let mode = g.u32(at)?;
    if mode != 0 {
        g.set_u32(this.wrapping_add(0x4B0), mode)?;
        let world = g.u32(0x830C_FDE4)?;
        call(cpu, g, game, 0x8249_9468, FRAME, &[u64::from(world), 2, u64::from(mode)])?;
        let mode = g.u32(this.wrapping_add(0x4B0))?;
        g.set_u32(this.wrapping_add(0x428), u32::from(mode == 5 || mode == 4))?;
    }
    let at = field(cpu, g, game, 0xC776_DA2C_14C2_E21E)?;
    let was = g.u8(this.wrapping_add(0x42C))?;
    let on = g.u8(at)?;
    if was == 0 && on != 0 {
        let one = g.u32(0x8231_A844)?;
        g.set_u32(this.wrapping_add(0x430), one)?;
    }
    g.set_u8(this.wrapping_add(0x42C), on)?;
    let at = field(cpu, g, game, 0xAD26_F2F7_7FAA_FC4D)?;
    if g.u8(at)? != 0 {
        g.set_u32(this.wrapping_add(0x1D4), 0)?;
        g.set_u32(this.wrapping_add(0x1D8), 0)?;
        g.set_u8(this.wrapping_add(0x1DC), 0)?;
        let zero = g.u32(0x8216_5A10)?;
        g.set_u32(this.wrapping_add(0x1E0), zero)?;
    }
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_8248C988(this, message)`: a speech state change to `[message+0x10]`. The 0x84-byte settings
/// block at the frame's `+0x60` is cleared (`sub_82481D80`); the collection of class
/// 0xD3B2C1F36DA3B433 keyed by the state's key in the speech system's table (`[0x830CFDDC] +
/// 0x1BE78 + 8·state`, 0xD7EDBD362D7D2152 when 0) is assigned to the instance at `+0x50` ({0, the
/// zero block 0x830D0850, 0, 0}; `sub_82B69B08`, `sub_82B6D218`) and its words 0x90B7031571716686
/// and 0x14B23B4527AF919E go to the block's `+0x2C` and `+8`. The same state again (`+0x444`) is
/// event 0x604A when `sub_82A8AF10() % 100` is at most 15; otherwise event 0x6038 is applied first
/// (`sub_824AA378(speech, 0x6038, sub_82489638(this), block)`). A speech voice `[speech+0xC]` stops
/// voice 0 (`sub_82C5E1D8`), the event is posted (`sub_824AA858(speech, event, block)`), `+0x444`
/// takes the state and the collection is released (`sub_82B69978`).
pub(crate) fn speech_state_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x120;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let (this, message) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (binding, block) = (sp + 0x50, sp + 0x60);
    let state = g.u32(message.wrapping_add(0x10))?;
    call(cpu, g, game, 0x8248_1D80, FRAME, &[u64::from(block)])?;
    let speech = g.u32(0x830C_FDDC)?;
    g.set_u32(binding + 4, ZERO_BLOCK)?;
    g.set_u32(binding, 0)?;
    g.set_u32(binding + 8, 0)?;
    g.set_u32(binding + 0xC, 0)?;
    let mut key = g.u64(speech.wrapping_add(state.wrapping_add(0x37CF) << 3))?;
    if key == 0 {
        key = 0xD7ED_BD36_2D7D_2152;
    }
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0xD3B2_C1F3_6DA3_B433, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(binding), reference])?;
    let collection = g.u32(binding)?;
    let field = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, name: u64| -> Result<u32> {
        if collection == 0 {
            return Ok(ZERO_BLOCK);
        }
        let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), name, 0])? as u32;
        Ok(if at == 0 { ZERO_BLOCK } else { at })
    };
    let at = field(cpu, g, game, 0x90B7_0315_7171_6686)?;
    let word = g.u32(at)?;
    g.set_u32(block + 0x2C, word)?;
    let at = field(cpu, g, game, 0x14B2_3B45_27AF_919E)?;
    let word = g.u32(at)?;
    let previous = g.u32(this.wrapping_add(0x444))?;
    g.set_u32(block + 8, word)?;
    let again = previous == state && {
        let roll = call(cpu, g, game, 0x82A8_AF10, FRAME, &[])? as u32;
        (roll % 100) as i32 <= 15
    };
    let event = if again {
        0x604A
    } else {
        let value = call(cpu, g, game, 0x8248_9638, FRAME, &[u64::from(this)])?;
        let speech = g.u32(0x830C_FDDC)?;
        call(cpu, g, game, 0x824A_A378, FRAME, &[u64::from(speech), 0x6038, value, u64::from(block)])?;
        0x6038
    };
    let voice = g.u32(g.u32(0x830C_FDDC)?.wrapping_add(0xC))?;
    if voice != 0 {
        call(cpu, g, game, 0x82C5_E1D8, FRAME, &[u64::from(voice), 0])?;
    }
    let speech = g.u32(0x830C_FDDC)?;
    call(cpu, g, game, 0x824A_A858, FRAME, &[u64::from(speech), event, u64::from(block)])?;
    g.set_u32(this.wrapping_add(0x444), state)?;
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_82489770(mask)`: the index of a single setting bit: 4 → 1, 8 → 2, 0x10 → 3, 0x20 → 4, 0x40
/// → 5, 0x80 → 6, 0x100 → 7, 0x200 → 8, 0x400 → 9, 0x800 → 10, 0x1000 → 11, 0x2000 → 12; else 0.
pub(crate) fn setting_bit_index(cpu: &mut Cpu, _g: &mut Guest, _game: &mut Game) -> Result<()> {
    cpu.r[3] = match cpu.r[3] as u32 as i32 {
        4 => 1,
        8 => 2,
        0x10 => 3,
        0x20 => 4,
        0x40 => 5,
        0x80 => 6,
        0x100 => 7,
        0x200 => 8,
        0x400 => 9,
        0x800 => 10,
        0x1000 => 11,
        0x2000 => 12,
        _ => 0,
    };
    Ok(())
}

/// `sub_82489638(this)`: the setting step between the bits `[this+0x354]` and `[this+0x408]` (with
/// both set: [`setting_bit_index`] of the first minus the second's, plus 1, or plus 13 when the
/// first is lower; else 0). With the settings record `[0x83083C38] + 0x2F0B0`, the Attrib instance
/// its `+0x18` names is bound at the frame's `+0x50` (`sub_82D14160`) and, when the step - 1 is
/// below the length of its list field 0xFC19949149740049 (`sub_82B6CDF8` into `+0x60`, then
/// `sub_82B6D848`), that element's word is the result instead (the zero block's when missing);
/// the instance is released (`sub_82B69978`).
pub(crate) fn setting_step(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    const LIST: u64 = 0xFC19_9491_4974_0049;
    let this = cpu.r[3] as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let instance = sp + 0x50;
    let mut step = 0u64;
    let first = g.u32(this.wrapping_add(0x354))?;
    if first != 0 {
        let second = g.u32(this.wrapping_add(0x408))?;
        if second != 0 {
            let x = call(cpu, g, game, 0x8248_9770, FRAME, &[u64::from(first)])?;
            let y = call(cpu, g, game, 0x8248_9770, FRAME, &[u64::from(second)])?;
            let difference = x.wrapping_sub(y);
            step = difference.wrapping_add(if (x as i32) < (y as i32) { 0xD } else { 1 });
        }
    }
    let record = g.u32(0x8308_3C38)?.wrapping_add(0x2_F0B0);
    if record != 0 {
        let key = g.u64(record.wrapping_add(0x18))?;
        call(cpu, g, game, 0x82D1_4160, FRAME, &[u64::from(instance), key])?;
        let index = step.wrapping_sub(1);
        let view = call(cpu, g, game, 0x82B6_CDF8, FRAME, &[u64::from(sp + 0x60), u64::from(instance), LIST])? as u32;
        let node = g.u32(view.wrapping_add(8))?;
        let length = if node == 0 {
            0
        } else {
            let pair = g.u32(view)?;
            let (low, high) = (g.u32(pair)?, g.u32(pair.wrapping_add(4))?);
            call(cpu, g, game, 0x82B6_D848, FRAME, &[u64::from(node), u64::from(high), u64::from(low)])?
        };
        if (index as i32) < (length as i32) {
            let collection = g.u32(instance)?;
            let at = if collection == 0 {
                ZERO_BLOCK
            } else {
                match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), LIST, index])? as u32 {
                    0 => ZERO_BLOCK,
                    at => at,
                }
            };
            step = u64::from(g.u32(at)?);
        }
        let collection = g.u32(instance)?;
        if collection != 0 {
            call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
        }
    }
    cpu.r[3] = step;
    Ok(())
}

/// `sub_824AA550(this, id, block)`: a speech settings event. The event record at the frame's
/// `+0x70` is {0x23, or 0x24 when `[block]` is not 1; halfword 0 (`+6`, `+7` left as the stack holds
/// them); id; 1; 3}. The collection of class 0x9C1F48F5D637E275 keyed by the id's key (ids 0x6000 to
/// 0x60AF by their slot in the 63 sorted ids at 0x8224CA80, binary search, else slot 0: `[this +
/// 8·(slot + 5)]`; 0xD7EDBD362D7D2152 when 0) is assigned to the instance at `+0x60`
/// (`sub_82B69B08`, `sub_82B6D218`). When `sub_824AABD0` allows (asked with byte `+0x30` of the
/// field 0xD675AF88AC03844D clear): up to ten {word, float} pairs of the list field
/// 0xDBFE1D553D1BE6F0 (`sub_82481F20` long) go to `+0x90`, `sub_824A8C78(this, 3, kind, id, -, -,
/// pairs, count)` (f1, f2 = that field's `+0x18`, `+8`) and `sub_824A75F0(key)` decide whether the
/// line starts (`sub_824A73F0(this, 1, key, 3, 0, sub_824A61C0(this, 1))`) and is reported
/// (`sub_824AAC40(id, block)`); the record goes on the recent list (`sub_824A7980`) and, for id -1,
/// is retired (`sub_824A7B28`). The collection is released (`sub_82B69978`).
pub(crate) fn post_speech_settings(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x130;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    const SETTINGS: u64 = 0xD675_AF88_AC03_844D;
    let (this_raw, id_raw, block_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (instance, record, pairs) = (sp + 0x60, sp + 0x70, sp + 0x90);
    let kind: u32 = if g.u32(block_raw as u32)? == 1 { 0x23 } else { 0x24 };
    g.set_u32(record + 8, id_raw as u32)?;
    g.set_u32(record + 0x10, 3)?;
    g.set_u16(record + 4, 0)?;
    for k in 0..4 {
        g.set_u32(instance + 4 * k, 0)?;
    }
    g.set_u32(record + 0xC, 1)?;
    g.set_u32(record, kind)?;
    let low = (id_raw as u32 & 0xFFFF) as i32;
    let mut key = 0;
    if (0x6000..0x60B0).contains(&low) {
        let (mut lo, mut hi, mut slot) = (0i32, 0x3Ei32, 0i32);
        loop {
            let mid = (lo + hi) / 2;
            let id = g.u32(0x8224_CA80u32.wrapping_add((mid as u32) << 2))? as i32;
            if low > id {
                lo = mid + 1;
            } else if low < id {
                hi = mid - 1;
            } else {
                slot = mid;
                break;
            }
            if lo > hi {
                break;
            }
        }
        key = g.u64(this.wrapping_add(((slot + 5) as u32) << 3))?;
    }
    if key == 0 {
        key = 0xD7ED_BD36_2D7D_2152;
    }
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x9C1F_48F5_D637_E275, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(instance), reference])?;
    let field = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, name: u64, index: u64| -> Result<u32> {
        let collection = g.u32(instance)?;
        if collection == 0 {
            return Ok(ZERO_BLOCK);
        }
        let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), name, index])? as u32;
        Ok(if at == 0 { ZERO_BLOCK } else { at })
    };
    let at = field(cpu, g, game, SETTINGS, 0)?;
    let quiet = g.u8(at.wrapping_add(0x30))? == 0;
    let allowed = call(cpu, g, game, 0x824A_ABD0, FRAME, &[u64::from(quiet)])?;
    if allowed as u8 != 0 {
        let mut count = call(cpu, g, game, 0x8248_1F20, FRAME, &[u64::from(instance)])?;
        if count as i32 > 10 {
            count = 10;
        }
        let mut k = 0u32;
        while (k as i32) < (count as i32) {
            let at = field(cpu, g, game, 0xDBFE_1D55_3D1B_E6F0, u64::from(k))?;
            let pair = g.u64(at)?;
            g.set_u64(sp + 0x50, pair)?;
            g.set_u32(pairs + 8 * k, (pair >> 32) as u32)?;
            g.set_u32(pairs + 8 * k + 4, pair as u32)?;
            k += 1;
        }
        let settings = field(cpu, g, game, SETTINGS, 0)?;
        let second = field(cpu, g, game, SETTINGS, 0)?;
        cpu.f[2] = crate::fp::load_single(g, settings.wrapping_add(8))?;
        cpu.f[1] = crate::fp::load_single(g, second.wrapping_add(0x18))?;
        let (r7, r8) = (cpu.r[7], cpu.r[8]);
        let ready = call(cpu, g, game, 0x824A_8C78, FRAME, &[this_raw, 3, u64::from(kind), id_raw, r7, r8, u64::from(pairs), count])?;
        if ready as u8 != 0 && call(cpu, g, game, 0x824A_75F0, FRAME, &[key])? as u8 != 0 {
            let player = call(cpu, g, game, 0x824A_61C0, FRAME, &[this_raw, 1])?;
            call(cpu, g, game, 0x824A_73F0, FRAME, &[this_raw, 1, key, 3, 0, player])?;
            call(cpu, g, game, 0x824A_AC40, FRAME, &[id_raw, block_raw])?;
        }
        call(cpu, g, game, 0x824A_7980, FRAME, &[this_raw, u64::from(record)])?;
        if id_raw as u32 as i32 == -1 {
            call(cpu, g, game, 0x824A_7B28, FRAME, &[this_raw, u64::from(record)])?;
        }
    }
    let collection = g.u32(instance)?;
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_82D140F0(out, instance)`: `out` refers (`sub_82B6CCD8`) to the field 0x24491BF00316AA45 of
/// the collection `[instance]` (`sub_82B72420`; the zero block 0x830D0850 when missing or without
/// one); returns `out`.
pub(crate) fn instance_of_field(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    const ZERO_BLOCK: u64 = 0xFFFF_FFFF_830D_0850;
    let (out, instance) = (cpu.r[3], cpu.r[4] as u32);
    let collection = g.u32(instance)?;
    let at = if collection == 0 {
        ZERO_BLOCK
    } else {
        match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0x2449_1BF0_0316_AA45, 0])? {
            0 => ZERO_BLOCK,
            at => at,
        }
    };
    call(cpu, g, game, 0x82B6_CCD8, FRAME, &[out, at])?;
    cpu.r[3] = out;
    Ok(())
}

/// `sub_8248ABE8(key)`: the bank set of the level collection `key` names (`sub_82D14160` at the
/// frame's `+0x50`; 0 without one): its field 0xBCC42BA112868865 (the zero block when missing) holds
/// a counted reference `+0x10` (its count `+4` raised) and the key `+8` of a collection of class
/// 0xF35366A61ECC673D (`sub_82B69B08`, bound over `+0x50` by `sub_82B6CC78`), whose word
/// 0x7A62C24F8EE38B07 is the result. The three collections are released (`sub_82B69978`).
pub(crate) fn level_bank_set(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let key = cpu.r[3];
    let binding = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    call(cpu, g, game, 0x82D1_4160, FRAME, &[u64::from(binding), key])?;
    let level = g.u32(binding)?;
    if level == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let at = match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(level), 0xBCC4_2BA1_1286_8865, 0])? as u32 {
        0 => ZERO_BLOCK,
        at => at,
    };
    let counted = g.u32(at.wrapping_add(0x10))?;
    let inner = g.u64(at.wrapping_add(8))?;
    if counted != 0 {
        let count = g.u32(counted.wrapping_add(4))?.wrapping_add(1);
        g.set_u32(counted.wrapping_add(4), count)?;
    }
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0xF353_66A6_1ECC_673D, inner])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(binding), reference])?;
    let set = g.u32(binding)?;
    let at = if set == 0 {
        ZERO_BLOCK
    } else {
        match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(set), 0x7A62_C24F_8EE3_8B07, 0])? as u32 {
            0 => ZERO_BLOCK,
            at => at,
        }
    };
    let banks = g.u32(at)?;
    for collection in [set, counted] {
        if collection != 0 {
            call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
        }
    }
    call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(level)])?;
    cpu.r[3] = u64::from(banks);
    Ok(())
}

/// `sub_824F3850(this)`: for each listener of the list `+0x10` (next `+4`) with byte `+0x34` set and
/// a stream `+0x24`: `sub_824E05F8(stream)` and the listener's virtual 0x1C. Then `+0x30` (a
/// doubleword) is cleared and the audio system's levels reset (`sub_824879C8([0x830CFDC4])`).
pub(crate) fn release_listeners(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let mut listener = g.u32(this.wrapping_add(0x10))?;
    while listener != 0 {
        let active = g.u8(listener.wrapping_add(0x34))?;
        let stream = g.u32(listener.wrapping_add(0x24))?;
        if active != 0 && stream != 0 {
            call(cpu, g, game, 0x824E_05F8, FRAME, &[u64::from(stream)])?;
            let function = g.u32(g.u32(listener)?.wrapping_add(0x1C))?;
            call(cpu, g, game, function, FRAME, &[u64::from(listener)])?;
        }
        listener = g.u32(listener.wrapping_add(4))?;
    }
    g.set_u64(this.wrapping_add(0x30), 0)?;
    let system = g.u32(0x830C_FDC4)?;
    call(cpu, g, game, 0x8248_79C8, FRAME, &[u64::from(system)]).map(drop)
}

/// `sub_8248AD20(this, which, key)`: a game-state event for the collection of class
/// 0x8876E0B556740E36 keyed `key` (`sub_82B69B08`, bound at the frame's `+0x50` by `sub_82B6CC78`;
/// its field instance at `+0x60` by [`instance_of_field`]), whose kind word 0x02B828CCDB4785E4 (the
/// zero block's when missing) is kept; unless byte `+0x3E5` is set its bank set is
/// [`level_bank_set`]`(key)`. By `which`: 0 calls this's virtual 0x2C with (0x77B044DC217D905E, 0);
/// 2 keeps the key at `+0x438` when the byte field 0xB2B79D0B0E1D8866 is set (and, with a bank set,
/// loads its level banks: `sub_824876F0(this, key)`), then byte `+0x35A` = 1; 5 (with a bank set:
/// [`release_listeners`]`([+0x2AC])`, `sub_82487168(this, 0)`) tells the world
/// (`sub_8249E1E8([0x830CFDE4], 0xC, 0, kind)`), calls `[+0x1E8]`'s virtual 0x14 with `[+0x354]` and
/// clears `+0x354`, byte `+0x358`, `+0x438` and byte `+0x35A`; 6 sets byte `+0x390` and `+0x38C` =
/// 0.0; anything else nothing. Both instances are released (`sub_82B69978`).
pub(crate) fn game_state_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let (this_raw, which, key) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5]);
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (binding, fields) = (sp + 0x50, sp + 0x60);
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x8876_E0B5_5674_0E36, key])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(binding), reference])?;
    call(cpu, g, game, 0x82D1_40F0, FRAME, &[u64::from(fields), u64::from(binding)])?;
    let collection = g.u32(fields)?;
    let field = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, name: u64| -> Result<u32> {
        if collection == 0 {
            return Ok(ZERO_BLOCK);
        }
        let at = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), name, 0])? as u32;
        Ok(if at == 0 { ZERO_BLOCK } else { at })
    };
    let at = field(cpu, g, game, 0x02B8_28CC_DB47_85E4)?;
    let kind = g.u32(at)?;
    let banks = if g.u8(this.wrapping_add(0x3E5))? != 0 { 0 } else { call(cpu, g, game, 0x8248_ABE8, FRAME, &[key])? as u32 };
    match which {
        0 => {
            let function = g.u32(g.u32(this)?.wrapping_add(0x2C))?;
            call(cpu, g, game, function, FRAME, &[this_raw, 0x77B0_44DC_217D_905E, 0])?;
        }
        2 => {
            let at = field(cpu, g, game, 0xB2B7_9D0B_0E1D_8866)?;
            if g.u8(at)? != 0 {
                g.set_u64(this.wrapping_add(0x438), key)?;
                if banks != 0 {
                    call(cpu, g, game, 0x8248_76F0, FRAME, &[this_raw, key])?;
                }
            }
            g.set_u8(this.wrapping_add(0x35A), 1)?;
        }
        5 => {
            if banks != 0 {
                let listeners = g.u32(this.wrapping_add(0x2AC))?;
                call(cpu, g, game, 0x824F_3850, FRAME, &[u64::from(listeners)])?;
                call(cpu, g, game, 0x8248_7168, FRAME, &[this_raw, 0])?;
            }
            let world = g.u32(0x830C_FDE4)?;
            call(cpu, g, game, 0x8249_E1E8, FRAME, &[u64::from(world), 0xC, 0, u64::from(kind)])?;
            let (object, value) = (g.u32(this.wrapping_add(0x1E8))?, g.u32(this.wrapping_add(0x354))?);
            let function = g.u32(g.u32(object)?.wrapping_add(0x14))?;
            call(cpu, g, game, function, FRAME, &[u64::from(object), u64::from(value)])?;
            g.set_u32(this.wrapping_add(0x354), 0)?;
            g.set_u8(this.wrapping_add(0x358), 0)?;
            g.set_u64(this.wrapping_add(0x438), 0)?;
            g.set_u8(this.wrapping_add(0x35A), 0)?;
        }
        6 => {
            g.set_u8(this.wrapping_add(0x390), 1)?;
            let zero = g.u32(0x8216_5A10)?;
            g.set_u32(this.wrapping_add(0x38C), zero)?;
        }
        _ => {}
    }
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    let bound = g.u32(binding)?;
    if bound != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

/// `sub_824E05F8(this)`: free the two callback blocks `+0x28` and `+0x2C` (each one's callbacks
/// first, `sub_828E2C78([block])` when set, then `sub_828E27B0(block)`; the slot cleared), then
/// clear the doubleword `+0x60` of `[+0x1C]` when it is set.
pub(crate) fn free_stream_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    for slot in [0x28u32, 0x2C] {
        let block = g.u32(this.wrapping_add(slot))?;
        if block != 0 {
            let callbacks = g.u32(block)?;
            if callbacks != 0 {
                call(cpu, g, game, 0x828E_2C78, FRAME, &[u64::from(callbacks)])?;
            }
            call(cpu, g, game, 0x828E_27B0, FRAME, &[u64::from(block)])?;
            g.set_u32(this.wrapping_add(slot), 0)?;
        }
    }
    let owner = g.u32(this.wrapping_add(0x1C))?;
    if owner != 0 {
        g.set_u64(owner.wrapping_add(0x60), 0)?;
    }
    Ok(())
}

/// `sub_8249E1E8(world, which, arg, value)`: a world (music system) state change. Nothing unless
/// the world's virtual 0x14 (called with the arguments still in r4..r6) returns a set low byte,
/// `+0x470` is not 5 and `+0x4B4` is 4. By `which`: 1 calls virtual 0x38 and clears bytes `+0x4A0`
/// and `+0x1E4`; 2 clears byte `+0x655`, starts the world when byte `+0x1E4` is clear (virtual 0x38,
/// then byte `+0x1E4` = 1), calls `sub_82959E98([+0x14])`, clears byte `+0x4A0` and calls
/// `sub_8249F5A8(world, arg, 1)`; 9 and 11 set byte `+0x4A0` for value 0x1A (-1 counting as 0x37)
/// and, with that byte clear, call virtual 0x10 with 3; 10, when "MusicSystem::ChallengeSystemTrigger"
/// is held (`sub_82956AF8(name, 0x7FFFFFFF)`), sends `sub_82959FF0(0x14000001, 0, 3000, word
/// 0x1A32CF6742ED4205 of the collection `+0x410` (the zero block's when missing), 1)` and lets it go
/// (`sub_82956C18`); 12 calls virtual 0x10 with 2, sets byte `+0x4A0` and clears byte `+0x655`; 13
/// calls virtual 0x38 and virtual 0x10 with 4, then `sub_82959E98([+0x14])` and `sub_8249F5A8(world,
/// arg, 2)`; 14 calls virtual 0x10 with 3 and sets byte `+0x655` of `[0x830CFDE4]` when the audio
/// system's (`[0x830CFDC4]`) doubleword `+0x438` is set; 3 to 8 and the rest nothing.
pub(crate) fn world_state_change(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let (world_raw, which, arg, value) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5], cpu.r[6] as u32);
    let world = world_raw as u32;
    let virtual_call = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, args: &[u64]| -> Result<u64> {
        let function = g.u32(g.u32(world)?.wrapping_add(slot))?;
        call(cpu, g, game, function, FRAME, args)
    };
    let ready = virtual_call(cpu, g, game, 0x14, &[world_raw])?;
    if ready as u8 == 0 || g.u32(world.wrapping_add(0x470))? == 5 || g.u32(world.wrapping_add(0x4B4))? != 4 {
        return Ok(());
    }
    let value = if value as i32 == -1 { 0x37 } else { value };
    match which {
        1 => {
            virtual_call(cpu, g, game, 0x38, &[world_raw])?;
            g.set_u8(world.wrapping_add(0x4A0), 0)?;
            g.set_u8(world.wrapping_add(0x1E4), 0)?;
        }
        2 => {
            let started = g.u8(world.wrapping_add(0x1E4))?;
            g.set_u8(world.wrapping_add(0x655), 0)?;
            if started == 0 {
                virtual_call(cpu, g, game, 0x38, &[world_raw])?;
                g.set_u8(world.wrapping_add(0x1E4), 1)?;
            }
            let player = g.u32(world.wrapping_add(0x14))?;
            call(cpu, g, game, 0x8295_9E98, FRAME, &[u64::from(player)])?;
            g.set_u8(world.wrapping_add(0x4A0), 0)?;
            call(cpu, g, game, 0x8249_F5A8, FRAME, &[world_raw, arg, 1])?;
        }
        9 | 11 => {
            if value == 0x1A {
                g.set_u8(world.wrapping_add(0x4A0), 1)?;
            }
            if g.u8(world.wrapping_add(0x4A0))? == 0 {
                virtual_call(cpu, g, game, 0x10, &[world_raw, 3])?;
            }
        }
        10 => {
            let held = call(cpu, g, game, 0x8295_6AF8, FRAME, &[0xFFFF_FFFF_8224_E784, 0x7FFF_FFFF])?;
            if held as u32 != 0 {
                let collection = g.u32(world.wrapping_add(0x410))?;
                let at = if collection == 0 {
                    ZERO_BLOCK
                } else {
                    match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0x1A32_CF67_42ED_4205, 0])? as u32 {
                        0 => ZERO_BLOCK,
                        at => at,
                    }
                };
                let word = g.u32(at)?;
                call(cpu, g, game, 0x8295_9FF0, FRAME, &[0x1400_0001, 0, 0xBB8, u64::from(word), 1])?;
                call(cpu, g, game, 0x8295_6C18, FRAME, &[])?;
            }
        }
        12 => {
            virtual_call(cpu, g, game, 0x10, &[world_raw, 2])?;
            g.set_u8(world.wrapping_add(0x4A0), 1)?;
            g.set_u8(world.wrapping_add(0x655), 0)?;
        }
        13 => {
            virtual_call(cpu, g, game, 0x38, &[world_raw])?;
            virtual_call(cpu, g, game, 0x10, &[world_raw, 4])?;
            let player = g.u32(world.wrapping_add(0x14))?;
            call(cpu, g, game, 0x8295_9E98, FRAME, &[u64::from(player)])?;
            call(cpu, g, game, 0x8249_F5A8, FRAME, &[world_raw, arg, 2])?;
        }
        14 => {
            virtual_call(cpu, g, game, 0x10, &[world_raw, 3])?;
            let system = g.u32(0x830C_FDC4)?;
            if g.u64(system.wrapping_add(0x438))? != 0 {
                let target = g.u32(0x830C_FDE4)?;
                g.set_u8(target.wrapping_add(0x655), 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// `sub_8249E498(world, kind, key)`: a world (music system) cue. Nothing while `+0x470` is 5 or
/// `+0x4B4` is not 4. `+0x570` takes the doubleword `+8` of the field 0xE6EE8734584B1523 of the
/// collection `key` names (`sub_82D14160` at the frame's `+0x50`; its counted reference `+0x10`
/// raised and released, the collection released), or 0xD7EDBD362D7D2152 for key 0. The 0x14-byte
/// request at `+0x50` is {0xF, -1, 0.0, byte 0, 0}, or the world's current one (`+0x450`) when the
/// state `+0x448` is 6; then (kinds above 2 stop here unless the state is 6) its first words are
/// `kind` and the key's low word. Unless the world is in 6 twice over (`+0x470` and `+0x448`) with
/// the same request at `+0x478` (kind, float `+0x480`, byte `+0x484`, word `+0x47C`), the state goes
/// to 6 (`sub_824831A8(world + 0x448, 6)`), the request to `+0x450` and byte `+0x3FC` to 0.
pub(crate) fn world_music_cue(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::fp::load_single;
    const FRAME: u32 = 0x90;
    const ZERO_BLOCK: u32 = 0x830D_0850;
    let (world_raw, kind, key) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5]);
    let world = world_raw as u32;
    let record = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    if g.u32(world.wrapping_add(0x470))? == 5 || g.u32(world.wrapping_add(0x4B4))? != 4 {
        return Ok(());
    }
    if key == 0 {
        g.set_u64(world.wrapping_add(0x570), 0xD7ED_BD36_2D7D_2152)?;
    } else {
        call(cpu, g, game, 0x82D1_4160, FRAME, &[u64::from(record), key])?;
        let collection = g.u32(record)?;
        if collection != 0 {
            let at = match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0xE6EE_8734_584B_1523, 0])? as u32 {
                0 => ZERO_BLOCK,
                at => at,
            };
            let counted = g.u32(at.wrapping_add(0x10))?;
            let inner = g.u64(at.wrapping_add(8))?;
            if counted != 0 {
                let count = g.u32(counted.wrapping_add(4))?.wrapping_add(1);
                g.set_u32(counted.wrapping_add(4), count)?;
            }
            g.set_u64(world.wrapping_add(0x570), inner)?;
            if counted != 0 {
                call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(counted)])?;
            }
            call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
        }
    }
    let state = g.u32(world.wrapping_add(0x448))?;
    g.set_u8(record + 0xC, 0)?;
    g.set_u32(record, 0xF)?;
    g.set_u32(record + 4, 0xFFFF_FFFF)?;
    let zero = g.u32(0x8216_5A10)?;
    g.set_u32(record + 8, zero)?;
    g.set_u32(record + 0x10, 0)?;
    if state == 6 {
        for k in 0..5 {
            let word = g.u32(world.wrapping_add(0x450 + 4 * k))?;
            g.set_u32(record + 4 * k, word)?;
        }
    } else if kind as i32 > 2 {
        return Ok(());
    }
    let mode = g.u32(world.wrapping_add(0x470))?;
    let low = key as u32;
    g.set_u32(record, kind)?;
    g.set_u32(record + 4, low)?;
    if mode == 6 && state == 6 {
        let same = g.u32(world.wrapping_add(0x478))? == kind
            && load_single(g, world.wrapping_add(0x480))? == load_single(g, record + 8)?
            && g.u8(world.wrapping_add(0x484))? == g.u8(record + 0xC)?
            && g.u32(world.wrapping_add(0x47C))? == low;
        if same {
            return Ok(());
        }
    }
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(world.wrapping_add(0x448)), 6])?;
    for k in 0..5 {
        let word = g.u32(record + 4 * k)?;
        g.set_u32(world.wrapping_add(0x450 + 4 * k), word)?;
    }
    if state != 6 {
        // The request's bytes after its flag byte (`+0xD..+0x10`) are never written: padding.
        crate::shadow::undefined(g, world.wrapping_add(0x45D), 3);
    }
    g.set_u8(world.wrapping_add(0x3FC), 0)
}

/// `sub_8249C558(world, kind, value, key)`: a world (music system) request. Nothing unless the
/// world's virtual 0x14 (the arguments still in r4..r6) returns a set low byte, nor while `+0x4B4`
/// is 2, or 7 with a key. Value -1 is kind 4 with value 0. The record at the frame's `+0x50` is
/// {value, byte 0}. Kind 1 stops the playing piece (virtual 0x54 with (0, -1)) unless `key` is the
/// one playing (`[[+0x420] + 0x18]`, 0 without one) and clears `+0x568`; kind 2 plays `key`
/// (virtual 0x54 with (key, 0), virtual 0x50 with (0, 1)), clears `+0x568` and takes
/// `sub_8249A270(world)` as the value; kind 3 copies the record to `+0x478` with its first word 0;
/// kind 4 makes the value 0. Unless the world is in 7 twice over (`+0x470`, `+0x448`) with `+0x478`
/// the value, the state goes to 7 (`sub_824831A8(world + 0x448, 7)`), byte `+0x3FC` to 0 and the
/// record to `+0x450`.
pub(crate) fn world_music_request(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (world_raw, kind, value, key) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let world = world_raw as u32;
    let record = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let virtual_call = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, args: &[u64]| -> Result<u64> {
        let function = g.u32(g.u32(world)?.wrapping_add(slot))?;
        call(cpu, g, game, function, FRAME, args)
    };
    let ready = virtual_call(cpu, g, game, 0x14, &[world_raw])?;
    if ready as u8 == 0 {
        return Ok(());
    }
    let state = g.u32(world.wrapping_add(0x4B4))?;
    if state == 2 || (state == 7 && key != 0) {
        return Ok(());
    }
    let (kind, mut value) = if value as u32 as i32 == -1 { (4, 0) } else { (kind, value) };
    g.set_u8(record + 4, 0)?;
    g.set_u32(record, value as u32)?;
    match (kind as u32).wrapping_sub(1) {
        0 => {
            let current = g.u32(world.wrapping_add(0x420))?;
            let playing = if current != 0 { g.u64(current.wrapping_add(0x18))? } else { 0 };
            if key != playing {
                virtual_call(cpu, g, game, 0x54, &[world_raw, 0, u64::MAX])?;
            }
            g.set_u32(world.wrapping_add(0x568), 0)?;
        }
        1 => {
            virtual_call(cpu, g, game, 0x54, &[world_raw, key, 0])?;
            virtual_call(cpu, g, game, 0x50, &[world_raw, 0, 1])?;
            value = call(cpu, g, game, 0x8249_A270, FRAME, &[world_raw])?;
            g.set_u32(world.wrapping_add(0x568), 0)?;
            g.set_u32(record, value as u32)?;
        }
        2 => {
            let pair = g.u64(record)?;
            g.set_u64(world.wrapping_add(0x478), pair)?;
            g.set_u32(world.wrapping_add(0x478), 0)?;
            // The record's bytes after its flag byte are never written: padding.
            crate::shadow::undefined(g, world.wrapping_add(0x47D), 3);
        }
        3 => {
            value = 0;
            g.set_u32(record, 0)?;
        }
        _ => {}
    }
    if g.u32(world.wrapping_add(0x470))? == 7
        && g.u32(world.wrapping_add(0x448))? == 7
        && g.u32(world.wrapping_add(0x478))? == value as u32
    {
        return Ok(());
    }
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(world.wrapping_add(0x448)), 7])?;
    let pair = g.u64(record)?;
    g.set_u8(world.wrapping_add(0x3FC), 0)?;
    g.set_u64(world.wrapping_add(0x450), pair)?;
    crate::shadow::undefined(g, world.wrapping_add(0x455), 3);
    Ok(())
}

// ------------------------------------------------------------------- the game-state objects

/// One store of a game-state factory's own set-up.
#[derive(Clone, Copy)]
pub(crate) enum Store {
    /// `stw` of a word.
    Word(u32, u32),
    /// `stb` of a byte.
    Byte(u32, u8),
    /// `stfs` of the 0.0 at 0x82165A10 (its bits copied).
    Zero(u32),
    /// `stfs` of the 1.0 at 0x8231A844 (its bits copied).
    One(u32),
    /// `std` of 0.
    Double(u32),
    /// `stvx128` of a zero vector at the offset, rounded down to 16 bytes.
    Vector(u32),
}

use Store::{Byte, Double, One, Vector, Word, Zero};

/// A game-state factory: the object's size, class record (its pool word at `+4`), vtable and own
/// stores in the original's order.
pub(crate) struct GameState {
    size: u64,
    class: u32,
    vtable: u32,
    stores: &'static [Store],
}

/// The game-state factories (`sub_824F8808` and its siblings): the object from the state heap
/// (`sub_828AAE90(size, [0x83036220], [class + 4], 1)`; 0 when that fails, by its low word), the
/// shared state fields cleared (`+4` to `+0x14`, `+0x20`, `+0x24`, `+0x2C` and `+0x30` 0; `+0x38`
/// and `+0x3C` 0.0), its vtable at `+0`, then its own stores. Returns the object (all 64 bits).
fn make_game_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, state: &GameState) -> Result<u64> {
    let heap = g.u32(0x8303_6220)?;
    let pool = g.u32(state.class.wrapping_add(4))?;
    let object = call(cpu, g, game, 0x828A_AE90, frame, &[state.size, u64::from(heap), u64::from(pool), 1])?;
    if object as u32 == 0 {
        return Ok(0);
    }
    let at = |offset: u32| (object as u32).wrapping_add(offset);
    let (zero, one) = (g.u32(0x8216_5A10)?, g.u32(0x8231_A844)?);
    for offset in [4u32, 8, 0xC, 0x10, 0x14, 0x20, 0x24, 0x2C, 0x30] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u32(at(0x38), zero)?;
    g.set_u32(at(0x3C), zero)?;
    g.set_u32(at(0), state.vtable)?;
    for store in state.stores {
        match *store {
            Word(offset, value) => g.set_u32(at(offset), value)?,
            Byte(offset, value) => g.set_u8(at(offset), value)?,
            Zero(offset) => g.set_u32(at(offset), zero)?,
            One(offset) => g.set_u32(at(offset), one)?,
            Double(offset) => g.set_u64(at(offset), 0)?,
            Vector(offset) => g.fill(at(offset) & !0xF, 0, 16)?,
        }
    }
    Ok(object)
}

/// A game-state factory port: the object in r3.
pub(crate) fn new_game_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, state: &GameState) -> Result<()> {
    cpu.r[3] = make_game_state(cpu, g, game, 0x60, state)?;
    Ok(())
}

pub(crate) const STATE_824F8808: GameState = GameState { size: 0x50, class: 0x8302_CE1C, vtable: 0x822F_D520, stores: &[Word(0x44, 0)] };
pub(crate) const STATE_824F89C8: GameState = GameState { size: 0x48, class: 0x8302_CE2C, vtable: 0x822F_D570, stores: &[Word(0x44, 0)] };
pub(crate) const STATE_824F8BE0: GameState = GameState { size: 0x40, class: 0x8302_CE3C, vtable: 0x822F_D478, stores: &[] };
pub(crate) const STATE_824F8CA0: GameState = GameState { size: 0x40, class: 0x8302_CE4C, vtable: 0x822F_D4A4, stores: &[] };
pub(crate) const STATE_824F8D60: GameState = GameState {
    size: 0x58,
    class: 0x8302_CE5C,
    vtable: 0x822F_D62C,
    stores: &[Word(0x40, u32::MAX), Word(0x44, 0), Byte(0x48, 0), Word(0x4C, 0x27), Word(0x50, u32::MAX)],
};
pub(crate) const STATE_824F8FA8: GameState = GameState { size: 0x44, class: 0x8302_CE6C, vtable: 0x822F_D30C, stores: &[Word(0x40, 0)] };
pub(crate) const STATE_824F9380: GameState = GameState { size: 0x44, class: 0x8302_CE8C, vtable: 0x822F_D4D0, stores: &[Word(0x40, 0)] };
pub(crate) const STATE_824F9598: GameState = GameState {
    size: 0x70,
    class: 0x8302_CE9C,
    vtable: 0x822F_D21C,
    stores: &[Word(0x40, 2), Word(0x44, 0), Double(0x60), Double(0x68)],
};
pub(crate) const STATE_824F9678: GameState = GameState { size: 0x50, class: 0x8302_CEAC, vtable: 0x822F_D2BC, stores: &[Word(0x44, 0)] };
pub(crate) const STATE_824F9790: GameState = GameState {
    size: 0xA0,
    class: 0x8302_CEBC,
    vtable: 0x822F_D3AC,
    stores: &[
        Word(0x80, 0), Word(0x88, 0), Word(0x8C, 0), Word(0x84, 0x830D_0850), Word(0x90, u32::MAX), Word(0x40, 0),
        Word(0x44, 0), Zero(0x48), Word(0x54, 0), Zero(0x4C), Double(0x58), Zero(0x50),
    ],
};
pub(crate) const STATE_824F9AA8: GameState = GameState { size: 0x60, class: 0x8302_CECC, vtable: 0x822F_D3FC, stores: &[] };
pub(crate) const STATE_824F9C50: GameState = GameState {
    size: 0x78,
    class: 0x8302_CEDC,
    vtable: 0x822F_D44C,
    stores: &[
        One(0x70), Zero(0x74), Word(0x40, u32::MAX), Word(0x44, u32::MAX), Byte(0x48, 1), Word(0x4C, 0x68), Word(0x50, 0),
        Word(0x54, 0), Word(0x58, 0), Word(0x5C, 0), Word(0x60, 0), Word(0x64, 0), Word(0x68, 0), Word(0x6C, 0),
    ],
};
pub(crate) const STATE_824F9E48: GameState = GameState {
    size: 0xA0,
    class: 0x8302_CEEC,
    vtable: 0x822F_D26C,
    stores: &[
        Word(0x90, 0), Zero(0x74), One(0x78), Word(0x40, u32::MAX), Word(0x44, 0), Byte(0x48, 0), Word(0x4C, 0x27),
        Word(0x50, u32::MAX), Word(0x54, 0), Word(0x58, 0), Word(0x5C, 0), Word(0x60, 0), Word(0x64, 0), Word(0x68, 0),
        Word(0x6C, 0), Word(0x70, 0), Word(0x7C, 2), Vector(0x80), Zero(0x94),
    ],
};

/// `sub_824F90A0()`: the game-state object of class 0x8302CE7C (0xA8 bytes, vtable 0x822FD338)
/// whose `+0x40` is built by `sub_824F2688`, then `+0xA0` and `+0xA4` cleared.
pub(crate) fn new_game_state_90a0(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const STATE: GameState = GameState { size: 0xA8, class: 0x8302_CE7C, vtable: 0x822F_D338, stores: &[] };
    let object = make_game_state(cpu, g, game, FRAME, &STATE)?;
    if object as u32 != 0 {
        call(cpu, g, game, 0x824F_2688, FRAME, &[object.wrapping_add(0x40)])?;
        g.set_u32((object as u32).wrapping_add(0xA0), 0)?;
        g.set_u32((object as u32).wrapping_add(0xA4), 0)?;
    }
    cpu.r[3] = object;
    Ok(())
}

/// The `CSTATEMGR_*` init virtuals' children: `count` times a registry child (`sub_828DEC20(this)`)
/// and its virtual 1 (`+4`) with `flags`. The answer is the last virtual's (all 64 bits).
fn add_children(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, count: u32, flags: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let mut answer = 0;
    for _ in 0..count {
        let child = call(cpu, g, game, 0x828D_EC20, FRAME, &[this_raw])?;
        let function = g.u32(g.u32(child as u32)?.wrapping_add(4))?;
        answer = call(cpu, g, game, function, FRAME, &[child, flags])?;
    }
    Ok(answer)
}

/// The plain `CSTATEMGR_*` init virtuals (`sub_824F17B8` and the others the port lines name):
/// `+0x1C` and `+0x20` -1 first when `marks` is set, [`add_children`]`(count, flags)`, byte `+0x18`
/// = 1 and, with `zero_at` set, the 0.0 at 0x82165A10 to that offset. The answer is the last
/// child's virtual's.
pub(crate) fn init_children(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, count: u32, flags: u64, marks: bool, zero_at: Option<u32>) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    if marks {
        g.set_u32(this.wrapping_add(0x1C), u32::MAX)?;
        g.set_u32(this.wrapping_add(0x20), u32::MAX)?;
    }
    cpu.r[3] = add_children(cpu, g, game, this_raw, count, flags)?;
    g.set_u8(this.wrapping_add(0x18), 1)?;
    if let Some(offset) = zero_at {
        let zero = g.u32(0x8216_5A10)?;
        g.set_u32(this.wrapping_add(offset), zero)?;
    }
    Ok(())
}

/// `sub_824F1BD0(this)`: an init virtual: one registry child, its virtual 1 with 1 and virtual 3
/// (`+0xC`) with 0; byte `+0x18` = 1. The answer is virtual 3's.
pub(crate) fn init_one_child(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let child = call(cpu, g, game, 0x828D_EC20, FRAME, &[this_raw])?;
    let first = g.u32(g.u32(child as u32)?.wrapping_add(4))?;
    call(cpu, g, game, first, FRAME, &[child, 1])?;
    let third = g.u32(g.u32(child as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, third, FRAME, &[child, 0])?;
    g.set_u8((this_raw as u32).wrapping_add(0x18), 1)
}

/// `sub_824F6258(this)`: an init virtual: while the one-shot byte 0x82FC885A is set, three registry
/// children (virtual 1 with 1, `+0x90` = their index 0..2) and the byte cleared; byte `+0x18` = 1
/// either way. The answer is the last virtual's.
pub(crate) fn init_three_children(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const ONCE: u32 = 0x82FC_885A;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    if g.u8(ONCE)? == 0 {
        return g.set_u8(this.wrapping_add(0x18), 1);
    }
    for k in 0..3u32 {
        let child = call(cpu, g, game, 0x828D_EC20, FRAME, &[this_raw])?;
        let function = g.u32(g.u32(child as u32)?.wrapping_add(4))?;
        call(cpu, g, game, function, FRAME, &[child, 1])?;
        g.set_u32((child as u32).wrapping_add(0x90), k)?;
    }
    g.set_u8(this.wrapping_add(0x18), 1)?;
    g.set_u8(ONCE, 0)
}

/// `sub_824F3FB0(this)`: an init virtual: five registry children (virtual 1 with 3); the two swap
/// bank blocks, 0x64000 and 0x1E000 bytes ("SwapBank", flags 0x1000001, from the current board
/// allocator's virtual 2), each claimed by the asset manager (`sub_828DCA10([0x830CFDCC], block,
/// size, 1, 1)`) into `+0x1C` and `+0x20`; `sub_824F46B8(this)`; byte `+0x18` = 1.
pub(crate) fn init_swap_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    add_children(cpu, g, game, this_raw, 5, 3)?;
    for (size, slot) in [(0x6_4000u64, 0x1Cu32), (0x1_E000, 0x20)] {
        let assets = g.u32(0x830C_FDCC)?;
        let allocator = current_board_allocator(cpu, g, game, FRAME)?;
        let function = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
        let block = call(cpu, g, game, function, FRAME, &[allocator, size, 0xFFFF_FFFF_8217_4AFC, 0x100_0001])?;
        let claimed = call(cpu, g, game, 0x828D_CA10, FRAME, &[u64::from(assets), block, size, 1, 1])?;
        g.set_u32(this.wrapping_add(slot), claimed as u32)?;
    }
    call(cpu, g, game, 0x824F_46B8, FRAME, &[this_raw])?;
    g.set_u8(this.wrapping_add(0x18), 1)
}

/// `sub_8255A480(this)`: byte `+0x18` = 1.
pub(crate) fn mark_ready(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    g.set_u8((cpu.r[3] as u32).wrapping_add(0x18), 1)
}

/// `sub_824A7F38(this, kind, value)`: a speech mode: kind 0 → 2; kind 1 → 0 for value 0, else 3;
/// kind 2 → 1 for value 0, else 3; above → 0.
pub(crate) fn speech_mode(cpu: &mut Cpu, _g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (kind, value) = (cpu.r[4] as u32, cpu.r[5]);
    cpu.r[3] = match kind {
        0 => 2,
        1 => if value == 0 { 0 } else { 3 },
        2 => if value == 0 { 1 } else { 3 },
        _ => 0,
    };
    Ok(())
}

/// `sub_824A7F88()`: `[[[0x830CFDEC] + 0x34]]`.
pub(crate) fn front_end_word(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    cpu.r[3] = u64::from(g.u32(g.u32(g.u32(0x830C_FDEC)?.wrapping_add(0x34))?)?);
    Ok(())
}

/// `sub_8294BD98(this)`: the `+0x3C` word of `[+0xC]` to 0, when there is one.
pub(crate) fn clear_owner_flag(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let owner = g.u32((cpu.r[3] as u32).wrapping_add(0xC))?;
    if owner != 0 {
        g.set_u32(owner.wrapping_add(0x3C), 0)?;
    }
    Ok(())
}

/// `sub_8294CC48(this, list, value)`: `+0x8C` = value, `+0x90` and `+0x74` = list, `+0x78` = its
/// first word, and the words from `+8` cleared for as many as the list's count (`[[+0x74] + 4]`,
/// read again each time); then a tail branch to `sub_8294CDE8` with the same arguments.
pub(crate) fn set_source_list(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, list, value) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32);
    g.set_u32(this.wrapping_add(0x8C), value)?;
    g.set_u32(this.wrapping_add(0x90), list)?;
    g.set_u32(this.wrapping_add(0x74), list)?;
    let first = g.u32(list)?;
    g.set_u32(this.wrapping_add(0x78), first)?;
    if g.u32(list.wrapping_add(4))? as i32 > 0 {
        let mut k = 0u32;
        loop {
            g.set_u32(this.wrapping_add(8 + 4 * k), 0)?;
            k += 1;
            let count = g.u32(g.u32(this.wrapping_add(0x74))?.wrapping_add(4))?;
            if (k as i32) >= (count as i32) {
                break;
            }
        }
    }
    call(cpu, g, game, 0x8294_CDE8, 0, &[]).map(drop)
}

/// `sub_82951DA0(this, a, b, c, count)`: `+4` = a, `+0x38` = b, `+0x44` = c, `+0x40` = count. Count 0
/// sets `+0x3C` to 1; otherwise the first element of `[+0x5C]` (0x60 bytes each) counts its `+0x3C`
/// up and, for a positive count, each of the `count` elements takes the first one's `+0x3C`.
pub(crate) fn set_channel_counts(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let this = cpu.r[3] as u32;
    let (a, b, c, count) = (cpu.r[4] as u32, cpu.r[5] as u32, cpu.r[6] as u32, cpu.r[7] as u32);
    g.set_u32(this.wrapping_add(4), a)?;
    g.set_u32(this.wrapping_add(0x38), b)?;
    g.set_u32(this.wrapping_add(0x44), c)?;
    g.set_u32(this.wrapping_add(0x40), count)?;
    if count == 0 {
        return g.set_u32(this.wrapping_add(0x3C), 1);
    }
    let first = g.u32(this.wrapping_add(0x5C))?;
    let raised = g.u32(first.wrapping_add(0x3C))?.wrapping_add(1);
    g.set_u32(first.wrapping_add(0x3C), raised)?;
    if count as i32 > 0 {
        for k in 0..count {
            let elements = g.u32(this.wrapping_add(0x5C))?;
            let word = g.u32(elements.wrapping_add(0x3C))?;
            g.set_u32(elements.wrapping_add(k.wrapping_mul(0x60)).wrapping_add(0x3C), word)?;
        }
    }
    Ok(())
}

/// `sub_824A1420(this, position)`: an 8-byte handle (`sub_828E2730(8)`, 0 when that fails) filed in
/// the handle table 0x8302EF58 under the lock `[0x830684F0]` (`sub_82EDFEC0(lock, -1)` /
/// `sub_82EDFF50`): `sub_828E2B48(table, handle + 4, handle)`; when that fails (below 0) the
/// table is found again (`sub_828E3250(table, 0x8302D5D4)`, under the lock) and the handle added
/// (`sub_828E2AF0(table, handle + 4, handle)`). `+0xC0` = the handle; the two vectors at `position`
/// (as `lvx128` reads them) go to the frame's `+0x50` and `sub_828E9D70(this, sp+0x50)`.
pub(crate) fn add_positioned(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    const LOCK: u32 = 0x8306_84F0;
    const TABLE: u64 = 0xFFFF_FFFF_8302_EF58;
    let (this_raw, position) = (cpu.r[3], cpu.r[4] as u32);
    let block = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let handle = call(cpu, g, game, 0x828E_2730, FRAME, &[8])?;
    let handle = if handle as u32 == 0 {
        0
    } else {
        let lock = g.u32(LOCK)?;
        call(cpu, g, game, 0x82ED_FEC0, FRAME, &[u64::from(lock), u64::MAX])?;
        let filed = call(cpu, g, game, 0x828E_2B48, FRAME, &[TABLE, handle.wrapping_add(4), handle])?;
        let lock = g.u32(LOCK)?;
        call(cpu, g, game, 0x82ED_FF50, FRAME, &[u64::from(lock)])?;
        if (filed as i32) < 0 {
            let lock = g.u32(LOCK)?;
            call(cpu, g, game, 0x82ED_FEC0, FRAME, &[u64::from(lock), u64::MAX])?;
            call(cpu, g, game, 0x828E_3250, FRAME, &[TABLE, 0xFFFF_FFFF_8302_D5D4])?;
            let lock = g.u32(LOCK)?;
            call(cpu, g, game, 0x82ED_FF50, FRAME, &[u64::from(lock)])?;
            call(cpu, g, game, 0x828E_2AF0, FRAME, &[TABLE, handle.wrapping_add(4), handle])?;
        }
        handle
    };
    g.set_u32((this_raw as u32).wrapping_add(0xC0), handle as u32)?;
    unsafe {
        let low = crate::vmx::lvx128(g, position)?;
        let high = crate::vmx::lvx128(g, position.wrapping_add(0x10))?;
        crate::vmx::stvx128(g, block, low)?;
        crate::vmx::stvx128(g, block + 0x10, high)?;
    }
    call(cpu, g, game, 0x828E_9D70, FRAME, &[this_raw, u64::from(block)]).map(drop)
}

/// `sub_828DF098(this, mask)`: `+0x28` = mask, `+0x1C` = 0, byte `+0x34` = 0; for each set bit k of
/// `+0x28` (read again each time) the registry's child for k (`sub_828DEA00([+0xC], [+0x10], k)`),
/// when there is one, gets its virtual 5 (`+0x14`) with `this`, is counted (`+0x2C`) and appended
/// to the list `+0x24` (next `+4`). Then `sub_828DF168(this)`.
pub(crate) fn make_children_by_mask(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (this_raw, mask) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(0x28), mask)?;
    g.set_u32(this.wrapping_add(0x1C), 0)?;
    g.set_u8(this.wrapping_add(0x34), 0)?;
    for k in 0..32u32 {
        if g.u32(this.wrapping_add(0x28))? & (1 << k) == 0 {
            continue;
        }
        let (table, count) = (g.u32(this.wrapping_add(0xC))?, g.u32(this.wrapping_add(0x10))?);
        let child = call(cpu, g, game, 0x828D_EA00, FRAME, &[u64::from(table), u64::from(count), u64::from(k)])?;
        if child as u32 == 0 {
            continue;
        }
        let function = g.u32(g.u32(child as u32)?.wrapping_add(0x14))?;
        call(cpu, g, game, function, FRAME, &[child, this_raw])?;
        let made = g.u32(this.wrapping_add(0x2C))?.wrapping_add(1);
        let head = g.u32(this.wrapping_add(0x24))?;
        g.set_u32(this.wrapping_add(0x2C), made)?;
        if head == 0 {
            g.set_u32(this.wrapping_add(0x24), child as u32)?;
        } else {
            let mut link = head.wrapping_add(4);
            loop {
                let next = g.u32(link)?;
                if next == 0 {
                    break;
                }
                link = next.wrapping_add(4);
            }
            g.set_u32(link, child as u32)?;
        }
    }
    call(cpu, g, game, 0x828D_F168, FRAME, &[this_raw]).map(drop)
}

/// `sub_824F2688(this)`: construct a voice state block: `+0` 0, bytes `+4` to `+0xA` 0, `+0xC`, `+0x54`
/// and `+0x5C` 0.0, `+0x58` 1.0, `+0x14` 0x68, `+0x18` to `+0x40` 0, `+0x44` 1, `+0x48` 0x44, `+0x4C`
/// and `+0x50` 0x8F. Returns `this`.
pub(crate) fn construct_voice_state(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let (zero, one) = (g.u32(0x8216_5A10)?, g.u32(0x8231_A844)?);
    g.set_u32(at(0), 0)?;
    for offset in [0xC, 0x54, 0x5C] {
        g.set_u32(at(offset), zero)?;
    }
    g.set_u32(at(0x58), one)?;
    for offset in 4..=0xA {
        g.set_u8(at(offset), 0)?;
    }
    g.set_u32(at(0x14), 0x68)?;
    for offset in (0x18..=0x40).step_by(4) {
        g.set_u32(at(offset), 0)?;
    }
    for (offset, value) in [(0x44, 1), (0x48, 0x44), (0x4C, 0x8F), (0x50, 0x8F)] {
        g.set_u32(at(offset), value)?;
    }
    Ok(())
}

/// `sub_828DEA00(owner, count, k)` (registry 0x830BBE10) and `sub_828DEB10` (0x830BBDF0), the same
/// code: the registry's child `k` for `owner`'s type (`+0xC`). Of the record pointers from
/// `[registry]` up to `[registry + 4]`, those whose first word has bits 4..15
/// equal to `k` and bits 16..23 equal to the type are considered: the first is kept, and a later
/// one replaces it when the kept record's second byte is not the type or when the later one's `+8`
/// chain reaches the kept one. None gives 0. The kept record's factory (`+0xC`, given the low four
/// bits of its first byte; a missing one gives an object of 0) makes the child, whose `+0x18`
/// becomes `(((type << 5 | count) << 7) | k) << 4`. Returns the child (all 64 bits).
pub(crate) fn registry_child(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, registry: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (owner, count, k) = (cpu.r[3] as u32, cpu.r[4], cpu.r[5] as u32);
    let (mut at, end) = (g.u32(registry)?, g.u32(registry + 4)?);
    if at == end {
        cpu.r[3] = 0;
        return Ok(());
    }
    let mut kept = 0u32;
    loop {
        let record = g.u32(at)?;
        let header = g.u32(record)?;
        let kind = g.u32(owner.wrapping_add(0xC))?;
        if (header >> 4) & 0xFFF == k && (header >> 16) & 0xFF == kind {
            if kept == 0 {
                kept = record;
            }
            if u32::from(g.u16(kept)? & 0xFF) != kind {
                kept = record;
            } else {
                let mut link = g.u32(record.wrapping_add(8))?;
                while link != 0 {
                    if link == kept {
                        kept = record;
                        break;
                    }
                    link = g.u32(link.wrapping_add(8))?;
                }
            }
        }
        at = at.wrapping_add(4);
        if at == end {
            break;
        }
    }
    if kept == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let factory = g.u32(kept.wrapping_add(0xC))?;
    let child = if factory == 0 {
        0
    } else {
        let low = g.u8(kept)? & 0xF;
        call(cpu, g, game, factory, FRAME, &[u64::from(low)])?
    };
    let kind = g.u32(owner.wrapping_add(0xC))?;
    let id = ((((kind << 5) | count as u32) << 7) | k) << 4;
    g.set_u32((child as u32).wrapping_add(0x18), id)?;
    cpu.r[3] = child;
    Ok(())
}

/// `sub_828DF168(this)`: `+0x30` = 0; for every node of the lists `+0x24` and then `+0x20` (next
/// `+4`): while its virtual 3 (`+0xC`) with the index (from 0) is not -1, that virtual's value is
/// resolved (`sub_828DF3E0(this, it)`) and handed to the node's virtual 4 (`+0x10`) (virtual 3 is
/// asked once to test and once for the value, as the original asks). Then `sub_828DF2C8(this)`.
pub(crate) fn resolve_children(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    fn virtual_call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, node: u32, slot: u32, arg: u64) -> Result<u64> {
        let function = g.u32(g.u32(node)?.wrapping_add(slot))?;
        call(cpu, g, game, function, FRAME, &[u64::from(node), arg])
    }
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let head = g.u32(this.wrapping_add(0x24))?;
    g.set_u32(this.wrapping_add(0x30), 0)?;
    for list in [0x24u32, 0x20] {
        let mut node = if list == 0x24 { head } else { g.u32(this.wrapping_add(0x20))? };
        while node != 0 {
            if virtual_call(cpu, g, game, node, 0xC, 0)? as u32 as i32 != -1 {
                let mut index = 0u64;
                loop {
                    let value = virtual_call(cpu, g, game, node, 0xC, index)?;
                    let resolved = call(cpu, g, game, 0x828D_F3E0, FRAME, &[this_raw, value])?;
                    virtual_call(cpu, g, game, node, 0x10, resolved)?;
                    index += 1;
                    if virtual_call(cpu, g, game, node, 0xC, index)? as u32 as i32 == -1 {
                        break;
                    }
                }
            }
            node = g.u32(node.wrapping_add(4))?;
        }
    }
    call(cpu, g, game, 0x828D_F2C8, FRAME, &[this_raw]).map(drop)
}

/// `sub_828E9D70(this, bounds)`: an emitter's bounding box. When both corners (`bounds`, `bounds +
/// 0x10`, as `lvx128` reads them) are zero in x, y and z (`vcmpeqfp128.`), they become {-1, -1, -1, 0}
/// and {1, 1, 1, 0} (built at the frame's `+0x50` and `+0x60`) grown on every side by twice the
/// scale at 0x822F8F6C (`lo - (hi - lo)·s`, `hi + (hi - lo)·s`). Then the shape `[+0x48]`'s
/// virtual 1 takes (bounds, the current board allocator + 4, or 0 without one) and byte `+0x4C` =
/// 1.
pub(crate) fn set_bounds(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    use crate::vmx;
    use core::arch::x86_64::*;
    const FRAME: u32 = 0x80;
    let (this_raw, bounds_raw) = (cpu.r[3], cpu.r[4]);
    let (this, bounds) = (this_raw as u32, bounds_raw as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    // x, y and z zero: guest elements 0..2 are SSE lanes 3..1.
    let empty = |g: &Guest, at: u32| -> Result<bool> {
        unsafe {
            let v = vmx::lvx128_ps(g, at)?;
            Ok(_mm_movemask_ps(vmx::vcmpeqfp(v, _mm_setzero_ps())) & 0b1110 == 0b1110)
        }
    };
    if empty(g, bounds)? && empty(g, bounds.wrapping_add(0x10))? {
        let (minus_one, one) = (g.u32(0x8216_DEE0)?, g.u32(0x8231_A844)?);
        for k in 0..3 {
            g.set_u32(sp + 0x50 + 4 * k, minus_one)?;
        }
        g.set_u32(sp + 0x5C, 0)?;
        for k in 0..3 {
            g.set_u32(sp + 0x60 + 4 * k, one)?;
        }
        g.set_u32(sp + 0x6C, 0)?;
        let scale = g.u32(0x822F_8F6C)?;
        unsafe {
            let low = vmx::lvx128_ps(g, sp + 0x50)?;
            vmx::stvx128_ps(g, bounds, low)?;
            let high = vmx::lvx128_ps(g, sp + 0x60)?;
            vmx::stvx128_ps(g, bounds.wrapping_add(0x10), high)?;
            let low = vmx::lvx128_ps(g, bounds)?;
            let grow = vmx::vmulfp(vmx::vsubfp(high, low), _mm_castsi128_ps(_mm_set1_epi32(scale as i32)));
            vmx::stvx128_ps(g, bounds, vmx::vsubfp(low, grow))?;
            vmx::stvx128_ps(g, bounds.wrapping_add(0x10), vmx::vaddfp(high, grow))?;
        }
    }
    let shape = g.u32(this.wrapping_add(0x48))?;
    let function = g.u32(g.u32(shape)?.wrapping_add(4))?;
    let board = g.u32(0x830C_FEEC)?;
    let which = g.u32(0x8303_6220)?;
    let holder = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    let allocator = u64::from(holder).wrapping_add(u64::from(which).wrapping_mul(0x6C)).wrapping_add(0xC);
    let interface = if allocator == 0 { 0 } else { allocator.wrapping_add(4) };
    call(cpu, g, game, function, FRAME, &[u64::from(shape), bounds_raw, interface])?;
    g.set_u8(this.wrapping_add(0x4C), 1)
}

/// `sub_824F46B8(this)`: under the message lock, the two swap-bank chains. The banks "Sub0", "FSS0",
/// "PI20", "Gai0", "Sen0" and "Pn21" are found in the loaded list `[[0x830CFDBC] + 0xC]` (after
/// `sub_82B46770(list, 0x82FCE280)`; node − 0x20, code at `+0x24`, 0 when missing). FSS0's parameter
/// doublewords (count byte `+0x29`, from `[+0x14] + 8`, 0x28 apart) are copied to the frame's
/// `+0x50`, whose first two words then become {0x7FF7FFF1, 0.0}. Each chain is
/// `sub_82B48C48(mixer, 3, 7, inputs)` over seven {params, bank, kind byte} inputs: Sub0, Gai0, FSS0
/// (with the frame's parameters), PI20 twice (kind 1), Pn21 and Sen0 (kind 6); the first at `+0x2C`
/// (its `+0x50` at `+0x28`), the second at `+0x34` (`+0x30`). Sen0's group 0 defaults go to the
/// frame's `+0x58` (`sub_82B46260`); each chain's node (`+0x50 + 0x18`) then gets {0x7FF7FFF4,
/// `[[[0x830CFDBC] + 0x2C]]`} by its virtual 1, and the second chain's `+0x54` object gets the command
/// {0x82B463A8, object, 0, 0.0} queued on its owner (`[+8]`: base `+0x30`, offset `+0xCC`) and its
/// callback `+4` run with (object, 0, 0.0) when set.
pub(crate) fn build_swap_chains(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x190;
    const CODES: [u32; 6] = [0x5375_6230, 0x4653_5330, 0x5049_3230, 0x4761_6930, 0x5365_6E30, 0x506E_3231];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let enter = g.u32(lock.wrapping_add(0x54))?;
    if enter == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, enter, FRAME, &[this_raw])?;
    }
    let list = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(0xC))?;
    call(cpu, g, game, 0x82B4_6770, FRAME, &[u64::from(list), 0xFFFF_FFFF_82FC_E280])?;
    let root = g.u32(0x830C_FDBC)?;
    let head = g.u32(g.u32(root.wrapping_add(0xC))?)?;
    let mut banks = [0u32; 6];
    for (bank, code) in banks.iter_mut().zip(CODES) {
        let mut node = head;
        while node != 0 {
            let candidate = node.wrapping_sub(0x20);
            node = g.u32(node)?;
            if g.u32(candidate.wrapping_add(0x24))? == code {
                *bank = candidate;
                break;
            }
        }
    }
    let [sub, fss, pi, gain, sen, pan] = banks;
    let count = u32::from(g.u8(fss.wrapping_add(0x29))?);
    let records = g.u32(fss.wrapping_add(0x14))?;
    for k in 0..count {
        let value = g.u64(records.wrapping_add(8 + 0x28 * k))?;
        g.set_u64(sp + 0x50 + 8 * k, value)?;
    }
    let zero = g.u32(0x8216_5A10)?;
    g.set_u32(sp + 0x50, 0x7FF7_FFF1)?;
    g.set_u32(sp + 0x54, zero)?;
    // The kind is a byte: each input's last three bytes are never written.
    let inputs = [(0, sub, 1u8), (0, gain, 1), (sp + 0x50, fss, 1), (0, pi, 1), (0, pi, 1), (0, pan, 6), (0, sen, 6)];
    let write_inputs = |g: &mut Guest, at: u32| -> Result<()> {
        for (k, (params, bank, kind)) in (0u32..).zip(inputs) {
            let input = at + 0xC * k;
            g.set_u32(input, params)?;
            g.set_u32(input + 4, bank)?;
            g.set_u8(input + 8, kind)?;
        }
        Ok(())
    };
    write_inputs(g, sp + 0x60)?;
    let mixer = u64::from(g.u32(root.wrapping_add(8))?);
    let chain = call(cpu, g, game, 0x82B4_8C48, FRAME, &[mixer, 3, 7, u64::from(sp + 0x60), u64::from(root), u64::from(sp + 0x50)])?;
    g.set_u32(this.wrapping_add(0x2C), chain as u32)?;
    g.set_u32(this.wrapping_add(0x28), (chain as u32).wrapping_add(0x50))?;
    call(cpu, g, game, 0x82B4_6260, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x58)])?;
    let value = g.u32(g.u32(g.u32(0x830C_FDBC)?.wrapping_add(0x2C))?)?;
    g.set_u32(sp + 0x58, 0x7FF7_FFF4)?;
    g.set_u32(sp + 0x5C, value)?;
    let node = g.u32(g.u32(this.wrapping_add(0x28))?.wrapping_add(0x18))?;
    let function = g.u32(g.u32(node)?.wrapping_add(4))?;
    // `r4` is still the 0 `sub_82B46260` was given; `r6` holds 0x7FF70000.
    call(cpu, g, game, function, FRAME, &[u64::from(node), 0, u64::from(sp + 0x58), 0x7FF7_0000])?;
    write_inputs(g, sp + 0xC0)?;
    let mixer = u64::from(g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?);
    let chain = call(cpu, g, game, 0x82B4_8C48, FRAME, &[mixer, 3, 7, u64::from(sp + 0xC0), u64::from(sp + 0x50)])?;
    g.set_u32(this.wrapping_add(0x34), chain as u32)?;
    g.set_u32(this.wrapping_add(0x30), (chain as u32).wrapping_add(0x50))?;
    let params = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(0x2C))?;
    let value = g.u32(params)?;
    g.set_u32(sp + 0x5C, value)?;
    g.set_u32(sp + 0x58, 0x7FF7_FFF4)?;
    let node = g.u32((chain as u32).wrapping_add(0x68))?;
    let function = g.u32(g.u32(node)?.wrapping_add(4))?;
    call(cpu, g, game, function, FRAME, &[u64::from(node), 0, u64::from(sp + 0x58), u64::from(params)])?;
    let stage = g.u32(this.wrapping_add(0x30))?;
    let object = g.u32(stage.wrapping_add(4))?;
    let owner = g.u32(object.wrapping_add(8))?;
    let offset = g.u32(owner.wrapping_add(0xCC))?;
    let base = g.u32(owner.wrapping_add(0x30))?;
    g.set_u32(owner.wrapping_add(0xCC), offset.wrapping_add(0x10))?;
    let slot = base.wrapping_add(offset);
    g.set_u32(slot.wrapping_add(0xC), zero)?;
    g.set_u32(slot, 0x82B4_63A8)?;
    g.set_u32(slot.wrapping_add(4), object)?;
    g.set_u32(slot.wrapping_add(8), 0)?;
    let callback = g.u32(object.wrapping_add(4))?;
    let last = if callback == 0 {
        u64::from(object)
    } else {
        cpu.f[1] = f64::from(f32::from_bits(zero));
        let args = [u64::from(object), 0, u64::from(owner), u64::from(stage), 0xFFFF_FFFF_82B4_63A8];
        call(cpu, g, game, callback, FRAME, &args)?
    };
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let leave = g.u32(lock.wrapping_add(0x58))?;
    if leave == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, leave, FRAME, &[last]).map(drop)
    }
}

/// `sub_8294CC90(this)`: zero the mix map's counters `+0x7C`, `+0x80`, `+0x9C` and `+0xB4` to
/// `+0x228`. Returns `this`.
pub(crate) fn clear_mix_counts(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let this = cpu.r[3] as u32;
    for offset in [0x7C, 0x80, 0x9C].into_iter().chain((0xB4..=0x228).step_by(4)) {
        g.set_u32(this.wrapping_add(offset), 0)?;
    }
    Ok(())
}

/// The summed weights of a record's `count` source references (halfwords 4 bytes apart from `at`,
/// low byte = source): 1 for the source `own`, else that source's weight `[this + 8 + 4·source]`.
/// Returns the sum and the address after the last reference.
fn reference_weights(g: &Guest, this: u32, own: u32, mut at: u32, count: u32) -> Result<(u32, u32)> {
    let mut sum = 0u32;
    for _ in 0..count {
        let source = u32::from(g.u16(at)? & 0xFF);
        sum = sum.wrapping_add(if source == own { 1 } else { g.u32(this.wrapping_add((source + 2) << 2))? });
        at = at.wrapping_add(4);
    }
    Ok((sum, at))
}

/// `sub_8294CDE8(this)`: size the mix map `[+0x90]` (`sub_8294CC90` zeroes the counters first).
/// Each source of the list `[+0x74]` (entries from `[+8]`, count `+4`) gets its weight at `+8 + 4·i`:
/// 0 for an entry of -1, else the virtual 2 of `[+0x6C]` with i. Every map item (offsets from
/// `[map + 8]`, count `map + 4`, -1 skipped) adds its source's weight w to `+0xA8`, then by its parts
/// (offsets from the item, -1 for none):
/// - `+4` (n records of 4 + 4·k bytes from `+0x10`, word at `+0` with a 4-bit group in bits 24..27,
///   k = halfword `+4` & 0xF, references from `+8`): `+0x1D0` += w·n, `+0xC4` += n, `+0x1CC` +=
///   w·`[+4]`; the record words are listed in a "Temp MIXMAP ALLOC" block (`sub_825E7458` from
///   `[0x83084184]`, freed by its virtual 7 with {block, 0, 0, 0, 0}) and a word not listed before
///   adds w to `+0xDC + 8·group`; `+0xD4` += w·(the references' weights).
/// - `+8` (count word, records of 24·n bytes from `+0x10`, n = first byte & 0xF): `+0x1D4` +=
///   w·(count & 0xFF), `+0x134` += count & 0xFF, `+0x1E4` += Σn.
/// - `+0x18` (count, records from `+0x10` with k = halfword `+4` & 0xF, references from `+0x18`, 24 +
///   4·k bytes): `+0x1E0` += w·count, `+0x138` += count, `+0xD4` += w·(the references' weights).
/// - `+0xC` (count, records from `+0x10` with k = low byte of their first halfword, references from
///   `+8`, 8 + 4·k bytes): `+0x12C` += count, `+0x1D8` += w·count, `+0x1F0` += w·(weights) per record.
/// - `+0x10` (count, `+4`, records from `+0x10` with k = low byte of their first halfword, references
///   from `+0xC`, 0xC + 4·k bytes): `+0x1F8` += w·`[+4]` + `[+4]`, `+0x130` += count, `+0x1DC` +=
///   w·count, `+0x1E8` += w·(weights) per record.
/// Last `+0xD0` += the ten group totals `+0xDC`, `+0xE4`, … `+0x124`.
pub(crate) fn size_mix_map(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let map = g.u32(at(0x90))?;
    let mut offsets = g.u32(map.wrapping_add(8))?.wrapping_add(map);
    let cleared = call(cpu, g, game, 0x8294_CC90, FRAME, &[this_raw])? as u32;
    let sources = g.u32(cleared.wrapping_add(0x74))?;
    let mut entry = g.u32(sources.wrapping_add(8))?.wrapping_add(sources);
    if g.u32(sources.wrapping_add(4))? as i32 > 0 {
        let mut weight_at = cleared.wrapping_add(8);
        let mut k = 0u32;
        loop {
            g.set_u32(weight_at, 0)?;
            if g.u32(entry)? as i32 != -1 {
                let object = g.u32(at(0x6C))?;
                let function = g.u32(g.u32(object)?.wrapping_add(8))?;
                let weight = call(cpu, g, game, function, FRAME, &[u64::from(object), u64::from(k)])?;
                g.set_u32(weight_at, weight as u32)?;
            }
            k += 1;
            entry = entry.wrapping_add(4);
            weight_at = weight_at.wrapping_add(4);
            if k as i32 >= g.u32(g.u32(at(0x74))?.wrapping_add(4))? as i32 {
                break;
            }
        }
    }
    g.set_u32(at(0xA8), 0)?;
    // `own`'s weight, read afresh each time as the original does.
    let mut weight_at = at(8);
    let mut own = 0u32;
    while (own as i32) < g.u32(map.wrapping_add(4))? as i32 {
        let offset = g.u32(offsets)?;
        if offset as i32 != -1 {
            let item = offset.wrapping_add(map);
            let sum = g.u32(at(0xA8))?;
            g.set_u32(at(0xA8), g.u32(weight_at)?.wrapping_add(sum))?;
            let part = |g: &Guest, field: u32| -> Result<Option<u32>> {
                let offset = g.u32(item.wrapping_add(field))?;
                Ok((offset as i32 != -1).then(|| offset.wrapping_add(item)))
            };
            let words = part(g, 4)?;
            let early_e = part(g, 0x10)?.unwrap_or(0);
            if let Some(a) = words {
                let count = g.u32(a)?;
                let allocator = g.u32(0x8308_4184)?;
                let args = [u64::from(allocator), u64::from(count << 2), 0x10, 0xFFFF_FFFF_8216_DBA8];
                let block = call(cpu, g, game, 0x825E_7458, FRAME, &args)?;
                let listed = block as u32;
                let (count, weight) = (g.u32(a)?, g.u32(weight_at)?);
                let (n1d0, nc4, n1cc) = (g.u32(at(0x1D0))?, g.u32(at(0xC4))?, g.u32(at(0x1CC))?);
                g.set_u32(at(0x1D0), weight.wrapping_mul(count).wrapping_add(n1d0))?;
                g.set_u32(at(0xC4), g.u32(a)?.wrapping_add(nc4))?;
                let weight = g.u32(weight_at)?;
                g.set_u32(at(0x1CC), g.u32(a.wrapping_add(4))?.wrapping_mul(weight).wrapping_add(n1cc))?;
                if g.u32(a)? as i32 > 0 {
                    let mut record = a.wrapping_add(0x10);
                    let mut k = 0u32;
                    loop {
                        let word = g.u32(record)?;
                        let references = u32::from(g.u16(record.wrapping_add(4))? & 0xF);
                        let group = (word >> 24) & 0xF;
                        g.set_u32(listed.wrapping_add(4 * k), word)?;
                        let mut new = true;
                        if k > 0 {
                            let word = g.u32(record)?;
                            for i in 0..k {
                                if g.u32(listed.wrapping_add(4 * i))? == word {
                                    new = false;
                                }
                            }
                        }
                        if new {
                            let total = at(0xDC + 8 * group);
                            let weight = g.u32(weight_at)?;
                            g.set_u32(total, weight.wrapping_add(g.u32(total)?))?;
                        }
                        let (sum, _) = reference_weights(g, this, own, record.wrapping_add(8), references)?;
                        let weight = g.u32(weight_at)?;
                        g.set_u32(at(0xD4), weight.wrapping_mul(sum).wrapping_add(g.u32(at(0xD4))?))?;
                        record = record.wrapping_add((references + 2) << 2);
                        k += 1;
                        if k as i32 >= g.u32(a)? as i32 {
                            break;
                        }
                    }
                }
                for k in 0..5 {
                    g.set_u32(sp + 0x50 + 4 * k, 0)?;
                }
                g.set_u32(sp + 0x50, listed)?;
                let allocator = g.u32(0x8308_4184)?;
                let function = g.u32(g.u32(allocator)?.wrapping_add(0x1C))?;
                call(cpu, g, game, function, FRAME, &[u64::from(allocator), u64::from(sp + 0x50)])?;
            }
            if let Some(b) = part(g, 8)? {
                let low = g.u32(b)? & 0xFF;
                let weight = g.u32(weight_at)?;
                let (n1d4, n134) = (g.u32(at(0x1D4))?, g.u32(at(0x134))?);
                g.set_u32(at(0x1D4), weight.wrapping_mul(low).wrapping_add(n1d4))?;
                g.set_u32(at(0x134), n134.wrapping_add(low))?;
                let count = g.u32(b)? as i32;
                let (mut channels, mut record) = (0u32, b.wrapping_add(0x10));
                for _ in 0..count.max(0) {
                    let n = u32::from(g.u8(record)? & 0xF);
                    channels = channels.wrapping_add(n);
                    record = record.wrapping_add(24 * n);
                }
                g.set_u32(at(0x1E4), g.u32(at(0x1E4))?.wrapping_add(channels))?;
            }
            if let Some(c) = part(g, 0x18)? {
                let count = g.u32(c)?;
                let weight = g.u32(weight_at)?;
                let (n1e0, n138) = (g.u32(at(0x1E0))?, g.u32(at(0x138))?);
                g.set_u32(at(0x1E0), weight.wrapping_mul(count).wrapping_add(n1e0))?;
                g.set_u32(at(0x138), g.u32(c)?.wrapping_add(n138))?;
                let mut sum = 0u32;
                let count = g.u32(c)?;
                if count as i32 > 0 {
                    let mut record = c.wrapping_add(0x10);
                    for _ in 0..count {
                        let references = u32::from(g.u16(record.wrapping_add(4))? & 0xF);
                        let (weights, _) = reference_weights(g, this, own, record.wrapping_add(0x18), references)?;
                        sum = sum.wrapping_add(weights);
                        record = record.wrapping_add((references + 6) << 2);
                    }
                }
                let weight = g.u32(weight_at)?;
                g.set_u32(at(0xD4), weight.wrapping_mul(sum).wrapping_add(g.u32(at(0xD4))?))?;
            }
            if let Some(d) = part(g, 0xC)? {
                let count = g.u32(d)?;
                let (n12c, n1d8) = (g.u32(at(0x12C))?, g.u32(at(0x1D8))?);
                g.set_u32(at(0x12C), count.wrapping_add(n12c))?;
                let count = g.u32(d)?;
                let weight = g.u32(weight_at)?;
                g.set_u32(at(0x1D8), weight.wrapping_mul(count).wrapping_add(n1d8))?;
                if g.u32(d)? as i32 > 0 {
                    let mut header = d.wrapping_add(0x10);
                    let mut k = 0u32;
                    loop {
                        let references = u32::from(g.u16(header)? & 0xFF);
                        let (sum, end) = reference_weights(g, this, own, header.wrapping_add(8), references)?;
                        let weight = g.u32(weight_at)?;
                        k += 1;
                        g.set_u32(at(0x1F0), weight.wrapping_mul(sum).wrapping_add(g.u32(at(0x1F0))?))?;
                        header = end;
                        if k as i32 >= g.u32(d)? as i32 {
                            break;
                        }
                    }
                }
            }
            if let Some(e) = part(g, 0x10)? {
                let weight = g.u32(weight_at)?;
                let early = g.u32(early_e.wrapping_add(4))?;
                let (n1f8, n130, n1dc) = (g.u32(at(0x1F8))?, g.u32(at(0x130))?, g.u32(at(0x1DC))?);
                let extra = g.u32(e.wrapping_add(4))?;
                g.set_u32(at(0x1F8), early.wrapping_mul(weight).wrapping_add(extra).wrapping_add(n1f8))?;
                g.set_u32(at(0x130), n130.wrapping_add(g.u32(e)?))?;
                let weight = g.u32(weight_at)?;
                g.set_u32(at(0x1DC), weight.wrapping_mul(g.u32(e)?).wrapping_add(n1dc))?;
                if g.u32(e)? as i32 > 0 {
                    let mut header = e.wrapping_add(0x10);
                    let mut k = 0u32;
                    loop {
                        let references = u32::from(g.u16(header)? & 0xFF);
                        let (sum, end) = reference_weights(g, this, own, header.wrapping_add(0xC), references)?;
                        let weight = g.u32(weight_at)?;
                        k += 1;
                        g.set_u32(at(0x1E8), weight.wrapping_mul(sum).wrapping_add(g.u32(at(0x1E8))?))?;
                        header = end;
                        if k as i32 >= g.u32(e)? as i32 {
                            break;
                        }
                    }
                }
            }
        }
        own += 1;
        offsets = offsets.wrapping_add(4);
        weight_at = weight_at.wrapping_add(4);
    }
    let mut total = g.u32(at(0xD0))?;
    for offset in (0xDC..=0x124).step_by(8) {
        total = g.u32(at(offset))?.wrapping_add(total);
        g.set_u32(at(0xD0), total)?;
    }
    Ok(())
}

/// `sub_828DF3E0(this, id)`: the child of the list `+0x20` (next `+4`) whose record (its virtual 1)
/// has `id` in bits 4..15 of its first word. Without one: 0 for an id of -1, else a new child
/// (`sub_828DEB10([+0xC], [+0x10], id)`) that gets `this` by its virtual 5, goes on the end of the list
/// and is counted at `+0x30`. Returns the child.
pub(crate) fn child_for_id(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, id_raw) = (cpu.r[3], cpu.r[4]);
    let (this, id) = (this_raw as u32, id_raw as u32);
    let mut node = g.u32(this.wrapping_add(0x20))?;
    while node != 0 {
        let function = g.u32(g.u32(node)?.wrapping_add(4))?;
        let record = call(cpu, g, game, function, FRAME, &[u64::from(node)])? as u32;
        if (g.u32(record)? >> 4) & 0xFFF == id {
            cpu.r[3] = u64::from(node);
            return Ok(());
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    if id == u32::MAX {
        cpu.r[3] = 0;
        return Ok(());
    }
    let (kind, owner) = (g.u32(this.wrapping_add(0xC))?, g.u32(this.wrapping_add(0x10))?);
    let child_raw = call(cpu, g, game, 0x828D_EB10, FRAME, &[u64::from(kind), u64::from(owner), id_raw])?;
    let child = child_raw as u32;
    let function = g.u32(g.u32(child)?.wrapping_add(0x14))?;
    call(cpu, g, game, function, FRAME, &[child_raw, this_raw])?;
    let head = g.u32(this.wrapping_add(0x20))?;
    if head == 0 {
        g.set_u32(this.wrapping_add(0x20), child)?;
    } else {
        let mut link = head.wrapping_add(4);
        while g.u32(link)? != 0 {
            link = g.u32(link)?.wrapping_add(4);
        }
        g.set_u32(link, child)?;
    }
    let count = g.u32(this.wrapping_add(0x30))?;
    g.set_u32(this.wrapping_add(0x30), count.wrapping_add(1))?;
    cpu.r[3] = child_raw;
    Ok(())
}

/// `sub_828DF2C8(this)`: re-link the children of the list `+0x20` (next `+4`, `+0x30` counted) by the
/// key in bits 4..10 of their `+0x18`, lowest first; of equal keys the earlier first. A key of 0x40
/// or more is never picked: the original then takes slot 0 again.
pub(crate) fn sort_children(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let this = cpu.r[3] as u32;
    // shortcut: the original lists the children in a zeroed 64-entry frame array and reads past it
    // for a count above 64; here missing slots read as empty. Boot lists hold a handful.
    let mut slots = Vec::new();
    let mut node = g.u32(this.wrapping_add(0x20))?;
    while node != 0 {
        slots.push(node);
        node = g.u32(node.wrapping_add(4))?;
    }
    g.set_u32(this.wrapping_add(0x20), 0)?;
    let mut tail = 0u32;
    loop {
        let count = g.u32(this.wrapping_add(0x30))? as i32;
        let (mut any, mut best, mut best_key) = (false, 0usize, 0x40i32);
        for i in 0..count.max(0) as usize {
            let slot = slots.get(i).copied().unwrap_or(0);
            if slot != 0 {
                any = true;
                let key = (g.u32(slot.wrapping_add(0x18))? >> 4 & 0x7F) as i32;
                if key < best_key {
                    best_key = key;
                    best = i;
                }
            }
        }
        if !any {
            return Ok(());
        }
        let picked = slots.get(best).copied().unwrap_or(0);
        if let Some(slot) = slots.get_mut(best) {
            *slot = 0;
        }
        if g.u32(this.wrapping_add(0x20))? == 0 {
            g.set_u32(this.wrapping_add(0x20), picked)?;
        } else {
            g.set_u32(tail.wrapping_add(4), picked)?;
        }
        g.set_u32(picked.wrapping_add(4), 0)?;
        tail = picked;
    }
}

/// `sub_82EDE320(out)`: QueryPerformanceCounter: the time base (`mftb`, read again when its low word
/// comes up 0) to the doubleword `*out`; answers 1.
pub(crate) fn performance_counter(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    cpu.timebase += 1;
    if cpu.timebase as u32 == 0 {
        cpu.timebase += 1;
    }
    g.set_u64(cpu.r[3] as u32, cpu.timebase)?;
    cpu.r[3] = 1;
    Ok(())
}

/// What an SFXCTL component factory ([`component_factory`]) does with its block.
pub(crate) enum Made {
    /// The component's own constructor runs on the block; its answer is the factory's.
    Constructor(u32),
    /// The base constructor `sub_824AE098` runs on the block, then the component's vtable goes to
    /// `+0`; the answer is the block.
    Vtable(u32),
    /// The header written inline with the vtable ([`sfxctl_header`]), then the fields; the answer is
    /// the block.
    Header(u32, &'static [Field]),
}

/// An SFXCTL component factory `(flag)`: a block of `size` bytes from `sub_828AAE90(size,
/// [0x83036220], name, 1)` for a zero flag, else from the component's pool (`sub_824ADC48(size,
/// [pool + 4])`, `r5`/`r6` passed through); 0 without one, else [`Made`].
pub(crate) fn component_factory(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u32, name: u32, pool: u32, made: Made) -> Result<()> {
    const FRAME: u32 = 0x60;
    let block = if cpu.r[3] as u32 == 0 {
        let heap = g.u32(0x8303_6220)?;
        // `lis`-built: the name pointer is sign-extended.
        let name = 0xFFFF_FFFF_0000_0000 | u64::from(name);
        call(cpu, g, game, 0x828A_AE90, FRAME, &[u64::from(size), u64::from(heap), name, 1])?
    } else {
        let list = g.u32(pool.wrapping_add(4))?;
        call(cpu, g, game, 0x824A_DC48, FRAME, &[u64::from(size), u64::from(list)])?
    };
    if block as u32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    match made {
        Made::Constructor(constructor) => call(cpu, g, game, constructor, FRAME, &[block]).map(drop),
        Made::Vtable(vtable) => {
            call(cpu, g, game, 0x824A_E098, FRAME, &[block])?;
            g.set_u32(block as u32, vtable)?;
            cpu.r[3] = block;
            Ok(())
        }
        Made::Header(vtable, fields) => {
            sfxctl_header(g, block as u32, vtable)?;
            init_fields(g, block as u32, fields)?;
            cpu.r[3] = block;
            Ok(())
        }
    }
}

/// An SFXCTL child-slot virtual `(this, child)`: the child's kind (bits 4..10 of its `+0x18`) picks
/// the slot of `this` it goes to (`slots`: kind, offset); another kind changes nothing.
pub(crate) fn child_slot(cpu: &mut Cpu, g: &mut Guest, slots: &[(u32, u32)]) -> Result<()> {
    let (this, child) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let kind = (g.u32(child.wrapping_add(0x18))? >> 4) & 0x7F;
    if let Some(&(_, offset)) = slots.iter().find(|&&(k, _)| k == kind) {
        g.set_u32(this.wrapping_add(offset), child)?;
    }
    Ok(())
}

/// An SFXCTL selector `(this, n)`: `table[n]` for an n (low word, unsigned) inside the table, else -1.
pub(crate) fn select(cpu: &mut Cpu, table: &[u64]) -> Result<()> {
    cpu.r[3] = table.get(cpu.r[4] as u32 as usize).copied().unwrap_or(u64::MAX);
    Ok(())
}

/// `sub_824D6080(this, n)`: n for 0 to 3 (low word), else -1, as its counted switch reaches it (`mtctr`
/// takes the whole register).
pub(crate) fn select_counted(cpu: &mut Cpu) -> Result<()> {
    let n = cpu.r[4];
    if n as u32 > 3 {
        cpu.r[3] = u64::MAX;
        return Ok(());
    }
    let zero = n as u32 == 0;
    let mut ctr = n.wrapping_sub(1);
    cpu.r[3] = if ctr == 0 && !zero {
        1
    } else {
        ctr = ctr.wrapping_sub(1);
        if ctr == 0 && !zero {
            2
        } else if zero {
            0
        } else {
            3
        }
    };
    Ok(())
}

/// An SFXCTL owner setter `(this, owner)`: each of `offsets` in `this` = owner; with `back`, when
/// `this`'s own kind (bits 4..10 of `+0x18`, read first) is 0, `owner + back` = this.
pub(crate) fn set_owner(cpu: &mut Cpu, g: &mut Guest, offsets: &[u32], back: Option<u32>) -> Result<()> {
    let (this, owner) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let kind = match back {
        Some(_) => (g.u32(this.wrapping_add(0x18))? >> 4) & 0x7F,
        None => 1,
    };
    for &offset in offsets {
        g.set_u32(this.wrapping_add(offset), owner)?;
    }
    match back {
        Some(back) if kind == 0 => g.set_u32(owner.wrapping_add(back), this),
        _ => Ok(()),
    }
}

/// `sub_82485980(this, index)`: the `+0x14` of the system's entry `index` (`[[0x830CFDC4] + 4·(index
/// + 0xA4)]`), 0 without one.
pub(crate) fn system_entry_field(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let system = g.u32(0x830C_FDC4)?;
    let slot = (cpu.r[4] as u32).wrapping_add(0xA4) << 2;
    let entry = g.u32(system.wrapping_add(slot))?;
    cpu.r[3] = if entry == 0 { 0 } else { u64::from(g.u32(entry.wrapping_add(0x14))?) };
    Ok(())
}

/// The header every SFXCTL component constructor writes: halfword `+0x14`, `+0x10`, `+0xC`, `+4` and
/// byte `+8` 0, the vtable at `+0`, and the globals 0x83083CC0/0x83083CC4 0.0. Returns 0.0's bits.
fn sfxctl_header(g: &mut Guest, this: u32, vtable: u32) -> Result<u32> {
    let zero = g.u32(0x8216_5A10)?;
    g.set_u16(this.wrapping_add(0x14), 0)?;
    g.set_u32(0x8308_3CC0, zero)?;
    g.set_u32(this.wrapping_add(0x10), 0)?;
    g.set_u32(0x8308_3CC4, zero)?;
    g.set_u32(this.wrapping_add(0xC), 0)?;
    g.set_u32(this.wrapping_add(4), 0)?;
    g.set_u8(this.wrapping_add(8), 0)?;
    g.set_u32(this, vtable)?;
    Ok(zero)
}

/// `sub_824AE098(this)`: the SFXCTL base constructor: the header with vtable 0x822FCFE0, `+0x1C` to
/// `+0x24` and `+0x38` 0, `+0x28` to `+0x34` 0.0; `+0x70` the float of the field
/// 0xA6F853B935E46E5F of the collection `[[[0x830CFDA4] + 0x3C]]` (the zero block when missing).
/// Returns this.
pub(crate) fn sfxctl_base(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let zero = g.u32(0x8216_5A10)?;
    for offset in [0x28, 0x2C, 0x30, 0x34] {
        g.set_u32(at(offset), zero)?;
    }
    g.set_u16(at(0x14), 0)?;
    for offset in [0x10, 0xC, 4] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u8(at(8), 0)?;
    g.set_u32(this, 0x822F_CFE0)?;
    for offset in [0x38, 0x1C, 0x20, 0x24] {
        g.set_u32(at(offset), 0)?;
    }
    let settings = g.u32(0x830C_FDA4)?;
    g.set_u32(0x8308_3CC4, zero)?;
    g.set_u32(0x8308_3CC0, zero)?;
    let collection = g.u32(g.u32(settings.wrapping_add(0x3C))?)?;
    let found = if collection == 0 {
        0
    } else {
        call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0xA6F8_53B9_35E4_6E5F, 0])? as u32
    };
    let field = if found == 0 { 0x830D_0850 } else { found };
    g.set_u32(at(0x70), g.u32(field)?)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824B0A08(this)`: the PlayerPhysics component constructor: the header with vtable 0x822FD1D4,
/// `+0x24` 0, then `sub_824B0A70(this)` (its answer).
pub(crate) fn player_physics_component(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    sfxctl_header(g, this, 0x822F_D1D4)?;
    g.set_u32(this.wrapping_add(0x24), 0)?;
    call(cpu, g, game, 0x824B_0A70, 0x60, &[this_raw]).map(drop)
}

/// `sub_824CF0D0(this)`: a component constructor: the header with vtable 0x822FD028, then
/// `sub_824CF2B0(this)`. Returns this.
pub(crate) fn component_cf0d0(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    sfxctl_header(g, this_raw as u32, 0x822F_D028)?;
    call(cpu, g, game, 0x824C_F2B0, 0x60, &[this_raw])?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824D10D8(this)`: a component constructor: the header with vtable 0x822FC4A0, byte `+0xAC`
/// and `+0xB0` 0, and nine rows: `+0x1C`, `+0x40`, `+0x88` 0 and `+0x64` 25000 (4 bytes apart).
pub(crate) fn component_d10d8(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    sfxctl_header(g, this, 0x822F_C4A0)?;
    g.set_u8(at(0xAC), 0)?;
    g.set_u32(at(0xB0), 0)?;
    for k in 0..9u32 {
        g.set_u32(at(0x1C + 4 * k), 0)?;
        g.set_u32(at(0x40 + 4 * k), 0)?;
        g.set_u32(at(0x64 + 4 * k), 25_000)?;
        g.set_u32(at(0x88 + 4 * k), 0)?;
    }
    Ok(())
}

/// `sub_824DDD28(this)`: a component constructor: the header with vtable 0x822FCDE8 and two
/// Attrib instances ({0, the zero block 0x830D0850, 0, 0}) at `+0x1C` and `+0xD4`.
pub(crate) fn component_ddd28(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    sfxctl_header(g, this, 0x822F_CDE8)?;
    for k in 0..2u32 {
        let base = this.wrapping_add(0x1C + 0xB8 * k);
        g.set_u32(base.wrapping_add(4), 0x830D_0850)?;
        g.set_u32(base, 0)?;
        g.set_u32(base.wrapping_add(8), 0)?;
        g.set_u32(base.wrapping_add(0xC), 0)?;
    }
    Ok(())
}

/// `sub_824F0910(this)`: a component constructor: `+0x24` 0.0, the header with vtable 0x822FCB18,
/// `+0x1C`, `+0x20`, `+0x28` to `+0x34` and `+0x38` to `+0x40` 0.
pub(crate) fn component_f0910(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let zero = g.u32(0x8216_5A10)?;
    g.set_u32(this.wrapping_add(0x24), zero)?;
    sfxctl_header(g, this, 0x822F_CB18)?;
    for offset in [0x1C, 0x20, 0x38, 0x3C, 0x40, 0x28, 0x30, 0x2C, 0x34] {
        g.set_u32(this.wrapping_add(offset), 0)?;
    }
    Ok(())
}

/// `sub_824D1BD8(this)`: a component constructor: the header with vtable 0x822FC890, `+0x20` and
/// `+0x24` 0, and two 0x20-byte records from `+0x28`: {0, 0, 0x1000, 0, 0, -1, -1, -1}.
pub(crate) fn component_d1bd8(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    sfxctl_header(g, this, 0x822F_C890)?;
    g.set_u32(this.wrapping_add(0x20), 0)?;
    g.set_u32(this.wrapping_add(0x24), 0)?;
    for k in 0..2u32 {
        let record = this.wrapping_add(0x28 + 0x20 * k);
        for (offset, word) in (0u32..).step_by(4).zip([0, 0, 0x1000, 0, 0, u32::MAX, u32::MAX, u32::MAX]) {
            g.set_u32(record.wrapping_add(offset), word)?;
        }
    }
    Ok(())
}

/// `sub_824EEFB0(this)`: a component constructor: vtable 0x822FC248 and the header, then 30 records of
/// 0x28 bytes from `+0x1C` (each: `+4` doubleword 0, `+0xC` to `+0x18` and `+0x1C` 0.0 except `+0x14`
/// 0.1, `+0x20` 1.0, byte `+0x24` 0, and the next record's first word 0), then `+0x4D0` 0.
pub(crate) fn component_eefb0(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    sfxctl_header(g, this, 0x822F_C248)?;
    let (zero, tenth, one) = (g.u32(0x8216_5A10)?, g.u32(0x8206_41A8)?, g.u32(0x8231_A844)?);
    let mut base = this.wrapping_add(0x1C);
    for _ in 0..30 {
        g.set_u32(base.wrapping_add(0x1C), zero)?;
        g.set_u64(base.wrapping_add(4), 0)?;
        g.set_u32(base.wrapping_add(0x20), one)?;
        g.set_u8(base.wrapping_add(0x24), 0)?;
        g.set_u32(base.wrapping_add(0x14), tenth)?;
        g.set_u32(base.wrapping_add(0x18), zero)?;
        g.set_u32(base.wrapping_add(0x10), zero)?;
        g.set_u32(base.wrapping_add(0xC), zero)?;
        base = base.wrapping_add(0x28);
        g.set_u32(base, 0)?;
    }
    g.set_u32(this.wrapping_add(0x4D0), 0)
}

/// A static initializer that builds one 16-byte vector in its red zone and copies it to `at`
/// (`lvx128`/`stvx128`): the four words in memory order.
pub(crate) fn static_vector(g: &mut Guest, at: u32, words: [u32; 4]) -> Result<()> {
    for (k, word) in (0u32..).zip(words) {
        g.set_u32(at + 4 * k, word)?;
    }
    Ok(())
}

/// `sub_82F838B0`: the static vector at 0x830BDD20: three copies of the float at 0x82098E30 (-0.4)
/// and 0.
pub(crate) fn static_vector_minus_point_four(g: &mut Guest) -> Result<()> {
    let value = g.u32(0x8209_8E30)?;
    static_vector(g, 0x830B_DD20, [value, value, value, 0])
}

/// `sub_82F839C0`: the eight lane masks at 0x830BDDC0 (16 bytes each): mask k has lanes x, y and z
/// all ones where bits 0, 1 and 2 of k are set; lane w is 0.
pub(crate) fn static_lane_masks(g: &mut Guest) -> Result<()> {
    for k in 0..8u32 {
        let lane = |bit: u32| if k >> bit & 1 != 0 { u32::MAX } else { 0 };
        static_vector(g, 0x830B_DDC0 + 0x10 * k, [lane(0), lane(1), lane(2), 0])?;
    }
    Ok(())
}

/// `sub_82F82D70`: a static initializer: the TLS slot word 0x82FD89C8, while -1, takes the import
/// 0x82F9CBB4's answer (TlsAlloc); then `sub_82F4D978(0x82F9B140)` registers its exit handler.
pub(crate) fn static_tls_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    if g.u32(0x82FD_89C8)? as i32 == -1 {
        let slot = call(cpu, g, game, 0x82F9_CBB4, FRAME, &[])?;
        g.set_u32(0x82FD_89C8, slot as u32)?;
    }
    call(cpu, g, game, 0x82F4_D978, FRAME, &[0xFFFF_FFFF_82F9_B140]).map(drop)
}

/// One field a constructor sets.
#[derive(Clone, Copy)]
pub(crate) enum Field {
    /// `stw` of a word.
    W(u32, u32),
    /// `sth` of a halfword.
    H(u32, u16),
    /// `stb` of a byte.
    B(u32, u8),
    /// `stfs` of the float constant at the address (its bits copied).
    F(u32, u32),
}

/// 0.0, 1.0 and the other float constants the constructors load.
pub(crate) const F_ZERO: u32 = 0x8216_5A10;
pub(crate) const F_ONE: u32 = 0x8231_A844;

/// Apply `fields` to the object at `this`, in order.
pub(crate) fn init_fields(g: &mut Guest, this: u32, fields: &[Field]) -> Result<()> {
    for field in fields {
        match *field {
            Field::W(offset, value) => g.set_u32(this.wrapping_add(offset), value)?,
            Field::H(offset, value) => g.set_u16(this.wrapping_add(offset), value)?,
            Field::B(offset, value) => g.set_u8(this.wrapping_add(offset), value)?,
            Field::F(offset, constant) => {
                let bits = g.u32(constant)?;
                g.set_u32(this.wrapping_add(offset), bits)?
            }
        }
    }
    Ok(())
}

/// A leaf SFXCTL component constructor `(this)`: the header with `vtable`, then `fields`; `r3` stays
/// `this`.
pub(crate) fn sfxctl_component(cpu: &mut Cpu, g: &mut Guest, vtable: u32, fields: &[Field]) -> Result<()> {
    let this = cpu.r[3] as u32;
    sfxctl_header(g, this, vtable)?;
    init_fields(g, this, fields)
}

/// A leaf constructor `(this)` that is only `fields`; `r3` stays `this`.
pub(crate) fn plain_fields(cpu: &mut Cpu, g: &mut Guest, fields: &[Field]) -> Result<()> {
    init_fields(g, cpu.r[3] as u32, fields)
}

use Field::{B, F, H, W};

/// `sub_824B6CB8`'s fields after the header (vtable 0x822FC664).
pub(crate) const FIELDS_824B6CB8: &[Field] = &[
    F(0x60, F_ZERO), F(0x7C, F_ZERO), F(0x8C, F_ZERO), W(0x20, 0), B(0x64, 0), B(0x65, 0), B(0x66, 0), B(0x67, 0),
    B(0x68, 0), W(0x6C, 0), W(0x70, 0), W(0x74, 0), B(0x78, 0), B(0x80, 0), B(0x81, 0), B(0x82, 0), B(0x83, 0),
    B(0x84, 0), B(0x85, 0), B(0x86, 0), B(0x87, 0), B(0x88, 0),
];

/// `sub_824CBD98`'s fields after the header (vtable 0x822FC7B8).
pub(crate) const FIELDS_824CBD98: &[Field] = &[
    F(0x40, F_ZERO), F(0x44, F_ZERO), F(0x54, F_ZERO), W(0x1C, 0), W(0x24, 0), W(0x28, 0), W(0x2C, 0),
    W(0x30, u32::MAX), W(0x34, u32::MAX), W(0x38, u32::MAX), W(0x3C, u32::MAX), W(0x48, 0), B(0x64, 0), B(0x4C, 0),
    B(0x4D, 0), B(0x4E, 0), B(0x4F, 0), B(0x50, 0), B(0x58, 0), W(0x5C, 0), W(0x60, 0),
];

/// `sub_824E4740`'s fields after the header (vtable 0x822FCEC0).
pub(crate) const FIELDS_824E4740: &[Field] = &[
    F(0x50, F_ZERO), F(0x240, F_ZERO), F(0x244, F_ONE), W(0x24, 0), W(0x28, 0), W(0x3C, 0), W(0x40, 0), W(0x44, 0),
    W(0x48, 0), B(0x4C, 0), B(0x54, 0), W(0x238, 0), W(0x23C, 0), B(0x95, 0), B(0x97, 0), B(0x96, 0), B(0x98, 0),
    B(0x99, 0), B(0x55, 0),
];

/// `sub_82481CE0(this)`: an output-format record: 96000 Hz (`+0x1C`, `+0x58`; float `+0x24`), gains
/// 1.0 (`+0xC`, `+0x28`), 3.0 at `+0x2C`, the -1 handles and the rest 0.
pub(crate) const FIELDS_82481CE0: &[Field] = &[
    W(0, 0), F(0xC, F_ONE), W(4, u32::MAX), F(0x24, 0x822F_8920), W(8, 0), F(0x28, F_ONE), W(0x10, 0),
    F(0x2C, 0x8206_3B08), W(0x14, 0), F(0x30, F_ZERO), W(0x18, 0), W(0x1C, 0x1_7700), W(0x20, 0), W(0x34, u32::MAX),
    H(0x38, 0), W(0x3C, u32::MAX), W(0x40, u32::MAX), B(0x44, 0), B(0x45, 0), W(0x48, u32::MAX), B(0x4C, 0),
    W(0x50, 0), W(0x54, 0), W(0x58, 0x1_7700), B(0x5C, 0), B(0x5D, 0),
];

/// A component constructor `(this)` with two `sub_824D7CE8` halves at `+0x24` and `+0xDC`: the header
/// with `vtable`, `+0x1C`/`+0x20` 0, the halves, then `after`. Returns this.
pub(crate) fn component_two_halves(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, vtable: u32, after: &[Field]) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    sfxctl_header(g, this, vtable)?;
    init_fields(g, this, &[Field::W(0x1C, 0), Field::W(0x20, 0)])?;
    call(cpu, g, game, 0x824D_7CE8, FRAME, &[this_raw.wrapping_add(0x24)])?;
    call(cpu, g, game, 0x824D_7CE8, FRAME, &[this_raw.wrapping_add(0xDC)])?;
    init_fields(g, this, after)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824D7E90`'s fields after its halves (vtable 0x822FCCC8).
pub(crate) const FIELDS_824D7E90: &[Field] =
    &[Field::F(0x194, F_ZERO), Field::F(0x198, F_ZERO), Field::W(0x1A0, 0), Field::W(0x1A4, 0), Field::W(0x1A8, 0), Field::B(0x19C, 0)];

/// `sub_824E8F98`'s fields after its halves (vtable 0x822FCF98).
pub(crate) const FIELDS_824E8F98: &[Field] = &[
    Field::F(0x1E0, F_ZERO), Field::B(0x194, 0), Field::B(0x195, 0), Field::W(0x198, 0), Field::W(0x19C, 0), Field::W(0x1A0, 0),
    Field::W(0x1A4, 0), Field::W(0x1A8, 0), Field::W(0x1AC, 0), Field::W(0x1B0, 0), Field::W(0x1B4, 0), Field::W(0x1B8, 0),
    Field::W(0x1BC, 0), Field::W(0x1C0, 0), Field::B(0x1C4, 0), Field::W(0x1C8, 2), Field::B(0x1CC, 0), Field::W(0x1D0, 0),
    Field::W(0x1D4, 0), Field::W(0x1D8, 0), Field::B(0x1DC, 0), Field::B(0x1DD, 0), Field::B(0x1DE, 0), Field::W(0x1E4, 0),
    Field::W(0x1E8, 0), Field::B(0x1EC, 0),
];

/// `sub_824C5BF8(this, key, a, b)`: the collection of class 0x7AB23C11B6ADA2DE keyed `key` goes to the
/// instance at `+0xB8 + 0x10·[+0x5DC]` (`sub_82B69B08`, `sub_82B6D218`); the name the format at
/// 0x8224A0D4 makes of that slot's `[+0xBC] + 0x40` word (`sub_82F4DD20`, at the frame's `+0x50`) is
/// requested from the resource manager (`sub_828DC158([0x830CFDCC], name, 3, a, 0, 0)`), and the
/// answer goes to the slots `+0x28 + 4·a` and `+0x28 + 4·b` (it stays in `r3`).
pub(crate) fn request_slot_bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x180;
    let (this_raw, key, a, b) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let this = this_raw as u32;
    let name = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let slot = g.u32(this.wrapping_add(0x5DC))?;
    let instance = this.wrapping_add(slot << 4).wrapping_add(0xB8);
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x7AB2_3C11_B6AD_A2DE, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(instance), reference])?;
    let slot = g.u32(this.wrapping_add(0x5DC))?;
    let entry = this.wrapping_add(slot << 4);
    let value = g.u32(g.u32(entry.wrapping_add(0xBC))?.wrapping_add(0x40))?;
    call(cpu, g, game, 0x82F4_DD20, FRAME, &[u64::from(name), 0xFFFF_FFFF_8224_A0D4, u64::from(value)])?;
    let resources = g.u32(0x830C_FDCC)?;
    let bank = call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(resources), u64::from(name), 3, a, 0, 0])?;
    g.set_u32(this.wrapping_add((a.wrapping_add(0xA) as u32) << 2), bank as u32)?;
    g.set_u32(this.wrapping_add((b.wrapping_add(0xA) as u32) << 2), bank as u32)
}

/// `sub_824D90D8(this)`: a component constructor: `+0x8C`/`+0xA0` 0.0, the header with vtable
/// 0x822FBF40, `+0x1C`/`+0x20` 0, `+0x24` 0x44, `+0x28` 0x207E, bytes `+0x90` to `+0x92` 0, the output
/// format at `+0x2C` (`sub_82481CE0`), `+0x94` 0 and `+0x9C` -1. Returns this.
pub(crate) fn component_d90d8(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    init_fields(g, this, &[Field::F(0x8C, F_ZERO), Field::F(0xA0, F_ZERO)])?;
    sfxctl_header(g, this, 0x822F_BF40)?;
    init_fields(
        g,
        this,
        &[Field::W(0x1C, 0), Field::W(0x20, 0), Field::W(0x24, 0x44), Field::W(0x28, 0x207E), Field::B(0x90, 0), Field::B(0x91, 0), Field::B(0x92, 0)],
    )?;
    call(cpu, g, game, 0x8248_1CE0, 0x70, &[this_raw.wrapping_add(0x2C)])?;
    init_fields(g, this, &[Field::W(0x94, 0), Field::W(0x9C, u32::MAX)])?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824C2698`'s fields after the header (vtable 0x822FC728).
pub(crate) const FIELDS_824C2698: &[Field] = &[
    Field::W(0x1C, 0), Field::W(0x38, u32::MAX),
    Field::W(0x24, 0), Field::W(0x3C, 0), Field::W(0x44, 0), Field::F(0x64, F_ONE), Field::F(0x68, F_ONE), Field::W(0x5C, 0),
    Field::F(0x6C, F_ONE), Field::W(0x60, 0), Field::F(0x70, F_ONE),
    Field::W(0x28, 0), Field::W(0x40, 0), Field::W(0x48, 0), Field::F(0x7C, F_ONE), Field::F(0x80, F_ONE), Field::W(0x74, 0),
    Field::F(0x84, F_ONE), Field::W(0x78, 0), Field::F(0x88, F_ONE),
    Field::F(0x90, F_ZERO), Field::W(0x8C, 0), Field::B(0x94, 0), Field::B(0x95, 0), Field::B(0x96, 0), Field::W(0x98, 0),
    Field::W(0x9C, 1), Field::W(0xA0, 0), Field::W(0xA4, 0),
];

/// `sub_828EB888(this, bounds, config)`: the 32-byte bounds copied to `+0x20` (two `lvx128`/`stvx128`),
/// then a 0x14880-byte, 0x20-aligned block from the config's virtual 6 (`[[config] + 0x18]` with (the
/// frame's `+0x60` out, config, the request at the frame's `+0x80`: {0x14880, 0x20, 0, 1, 0, 1, 0, 1,
/// 0, 1}, 0)); `+0x10` = `sub_82AD6BA0(block, 0x5DC, bounds)`, or 0 without a block.
pub(crate) fn make_grid(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let (this_raw, bounds_raw, config_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let (this, bounds, config) = (this_raw as u32, bounds_raw as u32, config_raw as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    unsafe {
        let low = crate::vmx::lvx128(g, bounds)?;
        crate::vmx::stvx128(g, this.wrapping_add(0x20), low)?;
        let high = crate::vmx::lvx128(g, bounds.wrapping_add(0x10))?;
        crate::vmx::stvx128(g, this.wrapping_add(0x30), high)?;
    }
    let function = g.u32(g.u32(config)?.wrapping_add(0x18))?;
    g.set_u32(sp + 0x54, 0x20)?;
    g.set_u32(sp + 0x50, 0x1_4880)?;
    let request = [0x1_4880u32, 0x20, 0, 1, 0, 1, 0, 1, 0, 1];
    for (k, word) in (0u32..).zip(request) {
        g.set_u32(sp + 0x80 + 4 * k, word)?;
    }
    call(cpu, g, game, function, FRAME, &[u64::from(sp + 0x60), config_raw, u64::from(sp + 0x80), 0])?;
    let block = g.u32(sp + 0x60)?;
    if block == 0 {
        g.set_u32(this.wrapping_add(0x10), 0)?;
        cpu.r[3] = 0;
        return Ok(());
    }
    let grid = call(cpu, g, game, 0x82AD_6BA0, FRAME, &[u64::from(block), 0x5DC, bounds_raw])?;
    g.set_u32(this.wrapping_add(0x10), grid as u32)
}

/// `sub_824ED460(this)`: a component constructor: the header with vtable 0x822FC968, `+0x1C` 0 and
/// the output format at `+0x24` (`sub_82481CE0`). Returns this.
pub(crate) fn component_ed460(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    sfxctl_header(g, this, 0x822F_C968)?;
    g.set_u32(this.wrapping_add(0x1C), 0)?;
    call(cpu, g, game, 0x8248_1CE0, 0x60, &[this_raw.wrapping_add(0x24)])?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824C8798(this)`: `+0x4A8` to `+0x504` 0; then, under the message lock (`[[0x830CFDBC] + 8]`:
/// hooks `+0x54`/`+0x58`, else the critical section `+0x60`), `sub_82B46770([[0x830CFDBC] + 0xC],
/// 0x82FCE280)`.
pub(crate) fn clear_and_register(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    for offset in (0x4A8..=0x504).step_by(4) {
        g.set_u32(this.wrapping_add(offset), 0)?;
    }
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let enter = g.u32(lock.wrapping_add(0x54))?;
    if enter == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, enter, FRAME, &[this_raw])?;
    }
    let list = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(0xC))?;
    call(cpu, g, game, 0x82B4_6770, FRAME, &[u64::from(list), 0xFFFF_FFFF_82FC_E280])?;
    let lock = g.u32(g.u32(0x830C_FDBC)?.wrapping_add(8))?;
    let leave = g.u32(lock.wrapping_add(0x58))?;
    if leave == 0 {
        let section = g.u32(lock.wrapping_add(0x60))?;
        call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, leave, FRAME, &[]).map(drop)
    }
}

/// A component constructor `(this)` with an output format record inside: the header with `vtable`,
/// `before`, the format at `this + format` (`sub_82481CE0`), then `after`. Returns this.
pub(crate) fn component_with_format(
    cpu: &mut Cpu,
    g: &mut Guest,
    game: &mut Game,
    vtable: u32,
    before: &[Field],
    format: u32,
    after: &[Field],
) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    sfxctl_header(g, this, vtable)?;
    init_fields(g, this, before)?;
    call(cpu, g, game, 0x8248_1CE0, 0x70, &[this_raw.wrapping_add(u64::from(format))])?;
    init_fields(g, this, after)?;
    cpu.r[3] = this_raw;
    Ok(())
}

const F_TWO: u32 = 0x8206_0C50;
const F_THREE: u32 = 0x8206_3B08;
const F_96K: u32 = 0x822F_8920;

/// `sub_824E86E0`'s fields after the header (vtable 0x822FCF50): two output settings blocks (2.0,
/// 96000 Hz twice, 1.0, 3.0; byte 6 and word 6 counts).
pub(crate) const FIELDS_824E86E0: &[Field] = &[
    W(0x24, 0), F(0x34, F_ZERO), B(0x5C, 6), F(0x38, F_ZERO), W(0x64, 6), F(0x3C, F_TWO), B(0x90, 6), F(0x40, F_ZERO),
    W(0x98, 6), F(0x44, F_ZERO), F(0x48, F_96K), W(0x60, 0), F(0x4C, F_96K), W(0x94, 0), F(0x50, F_ONE), F(0x54, F_THREE),
    F(0x58, F_ZERO), F(0x68, F_ZERO), F(0x6C, F_ZERO), F(0x70, F_TWO), F(0x74, F_ZERO), F(0x78, F_ZERO), F(0x7C, F_96K),
    F(0x80, F_96K), F(0x84, F_ONE), F(0x88, F_THREE), F(0x8C, F_ZERO), W(0x28, 0), W(0x2C, 0),
];

/// `sub_824D5EA8`'s fields after the header (vtable 0x822FCBA8).
pub(crate) const FIELDS_824D5EA8: &[Field] = &[
    W(0x80, 0x830D_0850), W(0x7C, 0), W(0x84, 0), W(0x88, 0), F(0x34, F_ZERO), F(0x38, F_ZERO), W(0x2C, 0),
    F(0x3C, F_ZERO), W(0x30, 0), F(0x40, F_ONE), W(0x68, 5), F(0x44, F_ZERO), W(0x70, 0), F(0x48, F_ZERO), W(0x74, 0),
    F(0x4C, F_ZERO), W(0x78, 0), F(0x50, 0x820E_D57C), F(0x54, 0x8219_63E4), F(0x58, F_ONE), F(0x5C, 0x8209_975C),
    F(0x60, 0x822F_9120), F(0x64, F_THREE),
];

/// `sub_824D9FC0`'s fields before its output format (vtable 0x822FD100, format at `+0x30`).
pub(crate) const FIELDS_824D9FC0_BEFORE: &[Field] = &[W(0x1C, 0), W(0x20, 0), B(0x24, 0), B(0x25, 0), W(0x28, 0x126), W(0x2C, 0x207E)];
/// ... and after it.
pub(crate) const FIELDS_824D9FC0_AFTER: &[Field] = &[
    F(0x90, F_ZERO), F(0xAC, F_ZERO), W(0x94, 0), F(0xBC, F_ZERO), W(0x98, u32::MAX), F(0xA0, F_ZERO), B(0x9C, 0),
    F(0xA4, F_ZERO), B(0x9D, 0), B(0xB0, 0), B(0xB1, 0), B(0xB2, 0), B(0x9E, 0), B(0x9F, 0), B(0xB8, 0), B(0xA8, 0),
    B(0xC0, 0), B(0xC1, 0),
];

/// `sub_824D4C50(this)`: the swap bank at `+0x6C` (`sub_828DCB18([0x830CFDCC], size, 1, [0x83036220])`)
/// of the size the default collection of class 0x5FD3F641DB66DF9A gives (bound at the frame's `+0x50`
/// by `sub_82B6CC78`): its field 0x542D1F3AAF8E371A (the zero block when missing) shifted left by 10,
/// worked out once (bit 0 of 0x830E98E8) and kept at 0x830E98E4. The collection is released
/// (`sub_82B69978`).
pub(crate) fn make_component_bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const ONCE: u32 = 0x830E_98E8;
    const SIZE: u32 = 0x830E_98E4;
    let this = cpu.r[3] as u32;
    let instance = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x5FD3_F641_DB66_DF9A, 0xD7ED_BD36_2D7D_2152])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(instance), reference])?;
    let once = g.u32(ONCE)?;
    let collection = g.u32(instance)?;
    let size = if once & 1 == 0 {
        g.set_u32(ONCE, once | 1)?;
        let found = if collection == 0 {
            0
        } else {
            call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(collection), 0x542D_1F3A_AF8E_371A, 0])? as u32
        };
        let field = if found == 0 { 0x830D_0850 } else { found };
        let size = g.u32(field)? << 10;
        g.set_u32(SIZE, size)?;
        size
    } else {
        g.u32(SIZE)?
    };
    let (heap, resources) = (g.u32(0x8303_6220)?, g.u32(0x830C_FDCC)?);
    let bank = call(cpu, g, game, 0x828D_CB18, FRAME, &[u64::from(resources), u64::from(size), 1, u64::from(heap)])?;
    g.set_u32(this.wrapping_add(0x6C), bank as u32)?;
    if collection != 0 {
        call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_824DFF10`'s fields after the header (vtable 0x822FC128).
pub(crate) const FIELDS_824DFF10: &[Field] = &[
    W(0x1C, 0), B(0x24, 1), W(0x28, 0), W(0x2C, 0), W(0x34, 0x830D_0850), W(0x30, 0), W(0x38, 0), W(0x3C, 0),
    F(0xA0, F_ONE), W(0x40, 0), W(0x44, 0), B(0xA4, 0), B(0xA5, 0), W(0xA8, 0), W(0x48, 0), W(0x4C, 0), W(0x50, 0),
    W(0x54, 0x1000), W(0x58, 0), W(0x5C, 0), W(0x60, 0x5DC0), W(0x64, 0), W(0x68, 0), W(0x6C, 0), W(0x70, 0),
    W(0x74, 0), W(0x78, 0), W(0x7C, 0), W(0x80, 0), W(0x84, 0), W(0x88, 0), W(0x8C, 0), W(0x90, 0), W(0x9C, 0),
    W(0x94, 7),
];

/// `sub_824D7CE8(this)`: an output settings block (two 96000 Hz pairs per lane, gains 1.0, 3.0, byte 6
/// counts, `+0x14` 2, the rest 0); `r3` stays this.
pub(crate) const FIELDS_824D7CE8: &[Field] = &[
    W(0x18, 0), B(0x34, 6), F(0x1C, F_ZERO), W(0x38, 0), F(0x20, F_96K), W(0x3C, 0), F(0x24, F_96K), W(0x40, 0),
    F(0x28, F_ONE), B(0x5C, 6), F(0x2C, F_THREE), W(0x60, 0), F(0x30, F_ONE), W(0x64, 0), F(0x44, F_ZERO),
    F(0x48, F_96K), F(0x4C, F_96K), F(0x50, F_ONE), F(0x54, F_THREE), F(0x58, F_ONE), W(0x68, 0), F(0x6C, F_ZERO),
    B(0x84, 6), F(0x70, F_96K), W(0x88, 0), F(0x74, F_96K), W(0x8C, 0), F(0x78, F_ONE), W(0x90, 0), F(0x7C, F_THREE),
    B(0xAC, 6), F(0x80, F_ONE), W(0xB0, 0), F(0x94, F_ZERO), W(0xB4, 0), F(0x98, F_96K), F(0x9C, F_96K), F(0xA0, F_ONE),
    F(0xA4, F_THREE), F(0xA8, F_ONE), W(0, 0), F(8, F_ZERO), W(4, 0), W(0xC, 0), W(0x14, 2), B(0x12, 0), B(0x13, 0),
    B(0x10, 0), B(0x11, 0),
];

/// `sub_824E7658`'s fields after the header (vtable 0x822FCF08): rates 0.01, 0.5, 0.01, 4.0 and 0.05.
const FIELDS_824E7658: &[Field] = &[
    W(0x1C, 0), W(0x20, 0), W(0x24, 0), W(0x28, 0), W(0x2C, 0), W(0x30, 0), W(0x4C, 0), W(0x50, 0), W(0x54, 0),
    W(0x58, 0), W(0x5C, 0), W(0x60, 0), W(0x64, 0), F(0x68, 0x820D_71E8), F(0x6C, 0x8209_975C), F(0x70, 0x820D_71E8),
    F(0x74, 0x8225_7308), F(0x78, 0x8216_5A00), B(0x80, 0), F(0x84, F_ZERO), F(0x88, F_ZERO), F(0x8C, F_ZERO),
];

/// `sub_824E7658(this)`: a component constructor: the header with vtable 0x822FCF08, its fields,
/// `sub_824E80D0(this)`, then the grain "x_jet_rolling.grain" from the resource manager
/// (`sub_828DC158([0x830CFDCC], name, 0xE, 1, 0, 0)`) goes to `+0x7C`. Returns this.
pub(crate) fn component_jet_grain(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    sfxctl_header(g, this, 0x822F_CF08)?;
    init_fields(g, this, FIELDS_824E7658)?;
    call(cpu, g, game, 0x824E_80D0, FRAME, &[this_raw])?;
    let resources = g.u32(0x830C_FDCC)?;
    // `lis`-built: the name pointer is sign-extended.
    let grain = call(cpu, g, game, 0x828D_C158, FRAME, &[u64::from(resources), 0xFFFF_FFFF_8224_A6AC, 0xE, 1, 0, 0])?;
    g.set_u32(this.wrapping_add(0x7C), grain as u32)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_828EB780(this, mask)`: clears `mask` in the flags word at `+0x18`; `r3` stays this.
pub(crate) fn clear_flags(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let at = (cpu.r[3] as u32).wrapping_add(0x18);
    let flags = g.u32(at)?;
    g.set_u32(at, flags & !(cpu.r[4] as u32))
}

/// `sub_82482628(this, key)`: binds the instance at `this` to the collection `key` of class
/// 0x8876E0B556740E36 (`sub_82B69B08`, `sub_82B6CC78`).
pub(crate) fn bind_class_8876(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (this, key) = (cpu.r[3], cpu.r[4]);
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x8876_E0B5_5674_0E36, key])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[this, reference]).map(drop)
}

/// `sub_82482B10(this, key, flag)`: while the count at `+0x2C` is non-zero, posts message
/// 0x34FF4A33 (0x20 bytes at the frame's `+0x60`: `{id, 0, 0x20, 0, key, flag}`) to the queue word
/// `[+0x25C]` with 9 (`sub_82B938D8`), under the lock at `+0x268`.
pub(crate) fn post_key_flag(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (this_raw, key, flag) = (cpu.r[3], cpu.r[4], cpu.r[5] as u8);
    let this = this_raw as u32;
    // `lwarx`/`stwcx.` adding 0: an atomic read.
    if g.u32(this.wrapping_add(0x2C))? == 0 {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let section = this_raw.wrapping_add(0x268);
    g.set_u64(sp + 0x70, key)?;
    g.set_u8(sp + 0x78, flag)?;
    g.set_u32(sp + 0x64, 0)?;
    g.set_u32(sp + 0x6C, 0)?;
    g.set_u32(sp + 0x60, 0x34FF_4A33)?;
    g.set_u32(sp + 0x68, 0x20)?;
    call(cpu, g, game, 0x82F9_CB44, FRAME, &[section])?;
    let queue = g.u32(this.wrapping_add(0x25C))?;
    g.set_u32(sp + 0x50, queue)?;
    call(cpu, g, game, 0x82B9_38D8, FRAME, &[u64::from(sp + 0x60), u64::from(sp + 0x50), 9])?;
    call(cpu, g, game, 0x82F9_CB54, FRAME, &[section]).map(drop)
}

/// `sub_824A54D0(this)`: clears the state word at `+0x1BD28`; when the pending word at `+0x1BD34`
/// is set, posts message 0x61363201 (0x18 bytes at the frame's `+0x60`, all 0) to the queue word at
/// `sub_824AD2F0() + 0x34` with 7 (`sub_82B938D8`) under that object's lock at `+0x40`, then clears
/// the pending word.
pub(crate) fn post_pending_clear(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let pending = this.wrapping_add(0x1_BD34);
    let was = g.u32(pending)?;
    g.set_u32(this.wrapping_add(0x1_BD28), 0)?;
    if was == 0 {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    g.set_u32(sp + 0x64, 0)?;
    g.set_u32(sp + 0x6C, 0)?;
    g.set_u32(sp + 0x70, 0)?;
    g.set_u32(sp + 0x68, 0x18)?;
    g.set_u32(sp + 0x60, 0x6136_3201)?;
    g.set_u8(sp + 0x74, 0)?;
    let owner = call(cpu, g, game, 0x824A_D2F0, FRAME, &[this_raw])?;
    let block = owner.wrapping_add(0x30);
    let section = block.wrapping_add(0x10);
    call(cpu, g, game, 0x82F9_CB44, FRAME, &[section])?;
    let queue = g.u32((block as u32).wrapping_add(4))?;
    g.set_u32(sp + 0x50, queue)?;
    call(cpu, g, game, 0x82B9_38D8, FRAME, &[u64::from(sp + 0x60), u64::from(sp + 0x50), 7])?;
    call(cpu, g, game, 0x82F9_CB54, FRAME, &[section])?;
    g.set_u32(pending, 0)
}

/// `sub_82C5F1F8(this, index)`: for the two voice slots `k` of the block `[this + 4·(index + 2)]`
/// (`sub_82C5E1D8(block, k)` first, block 0 included): a slot that is playing (`+0x426 + k`) and not
/// held (`+0x470 + k`) is stopped through `this`'s virtual 14 on its voice `[+0x460 + 4k]` (whose
/// byte `+0x4C` is then cleared) or, without one, virtual 15 `(this, id [+0x418 + 2k], [+0x41C +
/// 4k], index, [+0x428 + 4k], k, -1, -1)`, and its id, `+0x41C` and `+0x428` words are reset.
pub(crate) fn stop_slot_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (this_raw, index) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let slot = this.wrapping_add((index.wrapping_add(2) as u32) << 2);
    for k in 0..2u32 {
        let block = g.u32(slot)?;
        let playing = block != 0 && {
            let at = block.wrapping_add(k);
            g.u8(at.wrapping_add(0x426))? != 0 && g.u8(at.wrapping_add(0x470))? == 0
        };
        call(cpu, g, game, 0x82C5_E1D8, FRAME, &[u64::from(block), u64::from(k)])?;
        if !playing {
            continue;
        }
        let block = g.u32(slot)?;
        let words = block.wrapping_add(0x428 + 4 * k);
        let voice = g.u32(words.wrapping_add(0x38))?;
        let vtable = g.u32(this)?;
        if voice != 0 {
            let stop = g.u32(vtable.wrapping_add(0x38))?;
            call(cpu, g, game, stop, FRAME, &[this_raw, u64::from(voice)])?;
            g.set_u8(voice.wrapping_add(0x4C), 0)?;
        } else {
            let stop = g.u32(vtable.wrapping_add(0x3C))?;
            let id = g.u16(block.wrapping_add(0x418 + 2 * k))?;
            let args = [
                this_raw,
                u64::from(id),
                u64::from(g.u32(words.wrapping_sub(0xC))?),
                index,
                u64::from(g.u32(words)?),
                u64::from(k),
                u64::MAX,
                u64::MAX,
            ];
            call(cpu, g, game, stop, FRAME, &args)?;
        }
        let block = g.u32(slot)?;
        let words = block.wrapping_add(0x428 + 4 * k);
        g.set_u32(words, u32::MAX)?;
        g.set_u16(block.wrapping_add(0x418 + 2 * k), 0)?;
        g.set_u32(words.wrapping_sub(0xC), u32::MAX)?;
    }
    Ok(())
}

/// `sub_824A4EA0(this, index)`: [`stop_slot_voices`] (`sub_82C5F1F8`, `index` passed through), then
/// `sub_824A54D0(this)` while the state word at `+0x1BD28` is 1.
pub(crate) fn stop_voices_then_post(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    call(cpu, g, game, 0x82C5_F1F8, FRAME, &[this_raw])?;
    if g.u32((this_raw as u32).wrapping_add(0x1_BD28))? == 1 {
        call(cpu, g, game, 0x824A_54D0, FRAME, &[this_raw])?;
    }
    Ok(())
}

/// `sub_8248B258(this, kind, key)`: a music event. The object `key` of class 0x8876E0B556740E36
/// (bound at the frame's `+0x50`) gives the selector word (`sub_824639E8` on a copy at `+0x70`;
/// 0x13 without it) and a second collection (`sub_82D14160`, bound at `+0x60`). `kind` 0..13 picks a
/// code (kind 0 also starts the object's music through `[+0x2AC]` when its flag says so, 11 and 12
/// act on the music system `[0x830CFDE4]` directly). The selector then routes the code (with the
/// name the second collection's field 0x874EC914B4D34708 gives, else 0x614B4D4D82510720) to the
/// music system (`sub_8249E1E8` or, in state 2, `sub_8249E498`); kind 0 also steps the tempo at
/// `+0x354` through `[+0x1E8]`'s virtuals 4 and 5. Every collection held is released.
pub(crate) fn music_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x110;
    const ZERO: u32 = 0x830D_0850;
    const SYSTEM: u32 = 0x830C_FDE4;
    const STATE: u32 = 0x830C_FDC4;
    let (this, kind, key) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5]);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    for offset in [0x50, 0x54, 0x58, 0x5C, 0x68, 0x6C] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u32(at(0x64), ZERO)?;
    g.set_u32(at(0x60), 0)?;
    let mut selector: u64 = 0x13;
    let mut bound = 0u32;
    let reference = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x8876_E0B5_5674_0E36, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(at(0x50)), reference])?;
    let collection = g.u32(at(0x50))?;
    if collection != 0 {
        call(cpu, g, game, 0x82D1_40F0, FRAME, &[u64::from(at(0x70)), u64::from(at(0x50))])?;
        let word = call(cpu, g, game, 0x8246_39E8, FRAME, &[u64::from(at(0x70))])?;
        selector = u64::from(g.u32(word as u32)?);
        let other = call(cpu, g, game, 0x82D1_4160, FRAME, &[u64::from(at(0x90)), key])?;
        let other = g.u32(other as u32)?;
        call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(at(0x60)), u64::from(other)])?;
        for held in [at(0x90), at(0x70)] {
            let held = g.u32(held)?;
            if held != 0 {
                call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(held)])?;
            }
        }
        bound = g.u32(at(0x60))?;
    }
    let mut code: u64 = 0xF;
    match kind {
        0 => {
            call(cpu, g, game, 0x8248_2628, FRAME, &[u64::from(at(0x70)), key])?;
            code = 1;
            call(cpu, g, game, 0x82D1_40F0, FRAME, &[u64::from(at(0x60)), u64::from(at(0x70))])?;
            let entry = g.u32(at(0x60))?;
            let flag = match entry {
                0 => ZERO,
                _ => match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(entry), 0xB2B7_9D0B_0E1D_8866, 0])? as u32 {
                    0 => ZERO,
                    found => found,
                },
            };
            if g.u8(flag)? != 0 && g.u8(this.wrapping_add(0x3E5))? == 0 {
                let id = call(cpu, g, game, 0x8248_ABE8, FRAME, &[key])?;
                if id as u32 != 0 {
                    let music = g.u32(this.wrapping_add(0x2AC))?;
                    call(cpu, g, game, 0x824F_36C0, FRAME, &[u64::from(music), id, key])?;
                    let child = g.u32(music.wrapping_add(0x1C))?;
                    if child != 0 {
                        let field = match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(child), 0x67B6_337F_B0A1_04A8, 0])?
                            as u32
                        {
                            0 => ZERO,
                            found => found,
                        };
                        let value = g.u32(field)?;
                        call(cpu, g, game, 0x824F_3260, FRAME, &[u64::from(music), 0, u64::from(value), 0, 1])?;
                    }
                }
            }
            if entry != 0 {
                call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(entry)])?;
            }
            let held = g.u32(at(0x70))?;
            if held != 0 {
                call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(held)])?;
            }
        }
        1 => code = 2,
        2 => code = 3,
        3 => code = 4,
        4 => code = 5,
        5 => code = 9,
        6 => code = 0xA,
        7 => code = 0xB,
        8 => code = 6,
        9 => code = 7,
        10 => code = 8,
        11 => {
            let system = g.u32(SYSTEM)?;
            if g.u8(system.wrapping_add(0x66C))? != 0 {
                call(cpu, g, game, 0x8249_FB70, FRAME, &[u64::from(system)])?;
                g.set_u8(system.wrapping_add(0x66C), 0)?;
            }
            if g.u64(system.wrapping_add(0x670))? == u64::MAX {
                g.set_u8(system.wrapping_add(0x678), 1)?;
            }
        }
        12 => {
            let system = g.u32(SYSTEM)?;
            call(cpu, g, game, 0x8249_BB00, FRAME, &[u64::from(system)])?;
        }
        _ => {}
    }
    g.set_u64(at(0x78), 0)?;
    g.set_u64(at(0x70), 0)?;
    g.set_u32(at(0x80), 0)?;
    let mut name: u64 = 0x614B_4D4D_8251_0720;
    let mut named = 0u32;
    if bound != 0 {
        let found = call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(bound), 0x874E_C914_B4D3_4708, 0])?;
        if found as u32 != 0 {
            call(cpu, g, game, 0x82B6_9C58, FRAME, &[u64::from(at(0x70)), found])?;
            named = g.u32(at(0x80))?;
            name = g.u64(at(0x78))?;
        }
    }
    match selector.wrapping_sub(2) as u32 {
        0 | 6 | 13 | 24 | 25 => {
            if g.u32(g.u32(STATE)?.wrapping_add(0x418))? == 1 && code != 0xF {
                let system = g.u32(SYSTEM)?;
                call(cpu, g, game, 0x8249_E1E8, FRAME, &[u64::from(system), code, name, selector])?;
            }
            if kind == 0 {
                step_tempo(cpu, g, game, this, FRAME)?;
            }
        }
        16..=18 => {
            if g.u32(g.u32(STATE)?.wrapping_add(0x418))? == 2 && code != 0xF {
                let system = g.u32(SYSTEM)?;
                let ready = g.u32(g.u32(system)?.wrapping_add(0x14))?;
                if call(cpu, g, game, ready, FRAME, &[u64::from(system)])? as u8 != 0 {
                    call(cpu, g, game, 0x8249_E498, FRAME, &[u64::from(system), code, key])?;
                }
            }
        }
        _ => {}
    }
    for held in [named, bound, collection] {
        if held != 0 {
            call(cpu, g, game, 0x82B6_9978, FRAME, &[u64::from(held)])?;
        }
    }
    Ok(())
}

/// [`music_event`]'s kind-0 tempo step on `this`'s player `[+0x1E8]`: a running tempo `[+0x354]`
/// (flags `+0x358`/`+0x359` clear) goes to virtual 5 and doubles (back to 4 past 0x2000); else a
/// pending `+0x359` replays virtual 5 and the tempo restarts from `[+0x408]` (4 for 0 or 0x80000).
/// Virtual 4 then takes the tempo and `+0x35A` is cleared.
fn step_tempo(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, frame: u32) -> Result<()> {
    let tempo_at = this.wrapping_add(0x354);
    let player = |g: &Guest| -> Result<(u32, u32)> {
        let player = g.u32(this.wrapping_add(0x1E8))?;
        Ok((player, g.u32(player)?))
    };
    let tempo = g.u32(tempo_at)?;
    if tempo != 0 && g.u8(this.wrapping_add(0x359))? == 0 {
        if g.u8(this.wrapping_add(0x358))? == 0 {
            let (player, vtable) = player(g)?;
            let play = g.u32(vtable.wrapping_add(0x14))?;
            call(cpu, g, game, play, frame, &[u64::from(player), u64::from(tempo)])?;
            let doubled = g.u32(tempo_at)? << 1;
            g.set_u32(tempo_at, doubled)?;
            if doubled as i32 > 0x2000 {
                g.set_u32(tempo_at, 4)?;
            }
        } else {
            g.set_u8(this.wrapping_add(0x358), 0)?;
        }
    } else {
        if g.u8(this.wrapping_add(0x359))? != 0 {
            let (player, vtable) = player(g)?;
            let play = g.u32(vtable.wrapping_add(0x14))?;
            call(cpu, g, game, play, frame, &[u64::from(player), u64::from(tempo)])?;
            g.set_u8(this.wrapping_add(0x359), 0)?;
        }
        let restart = g.u32(this.wrapping_add(0x408))?;
        g.set_u32(tempo_at, restart)?;
        if restart == 0 || restart == 0x8_0000 {
            g.set_u32(tempo_at, 4)?;
        }
        g.set_u8(this.wrapping_add(0x358), 0)?;
    }
    let (player, vtable) = player(g)?;
    let tempo = g.u32(tempo_at)?;
    let set = g.u32(vtable.wrapping_add(0x10))?;
    call(cpu, g, game, set, frame, &[u64::from(player), u64::from(tempo)])?;
    g.set_u8(this.wrapping_add(0x35A), 0)
}

/// The registered class whose code (`+0x24`) is `code`, from the class-list node `head` (each node
/// `+0x20` into its class, linked through its first word); 0 when none.
fn class_with_code(g: &Guest, head: u32, code: u32) -> Result<u32> {
    let mut node = head;
    while node != 0 {
        let class = node.wrapping_sub(0x20);
        let next = g.u32(node)?;
        if g.u32(class.wrapping_add(0x24))? == code {
            return Ok(class);
        }
        node = next;
    }
    Ok(0)
}

/// `sub_824CE108(this)`: SFXObj_Wheels' bus graph, under the audio system's lock (its `+0x54`
/// callback or critical section): a type-2 graph `Sub0 PI20 HS20 Sen0 Sen0 Pn21(6) Sen0(6)` from a
/// module table at the frame's `+0x60` (the graph at `+0x44`, its modules `+0x50` at `+0x40`). With
/// Sen0's defaults at the frame's `+0x50` (`sub_82B46260`), module 6 sends to the bus
/// `sub_82491108([0x830CFDEC], [field 0x55E6488906A2E330 of [[0x830CFDA4] + 0x8C]], 0)`, modules 4 and
/// 3 to the first modules of `[[0x830CFDEC] + 0x34]` and `[+ 0x74]`; module 3 then gets a parameter
/// command `{sub_82B463A8, module, 0, 0.0}` in its owner's queue and its `+4` callback `(module, 0)`
/// with f1 0.0. Void.
pub(crate) fn wheels_bus_graph(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xF0;
    const ROOT: u32 = 0x830C_FDBC;
    const BUSES: u32 = 0x830C_FDEC;
    const SEND: u32 = 0x7FF7_FFF4;
    let this = cpu.r[3] as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    let system = g.u32(g.u32(ROOT)?.wrapping_add(8))?;
    match g.u32(system.wrapping_add(0x54))? {
        0 => {
            let section = g.u32(system.wrapping_add(0x60))?;
            call(cpu, g, game, 0x82F9_CB44, FRAME, &[u64::from(section)])?;
        }
        callback => {
            call(cpu, g, game, callback, FRAME, &[])?;
        }
    }
    let root = g.u32(ROOT)?;
    let head = g.u32(g.u32(root.wrapping_add(0xC))?)?;
    let sub = class_with_code(g, head, 0x5375_6230)?;
    let pi2 = class_with_code(g, head, 0x5049_3230)?;
    let hs2 = class_with_code(g, head, 0x4853_3230)?;
    let pn2 = class_with_code(g, head, 0x506E_3231)?;
    let sen = class_with_code(g, head, 0x5365_6E30)?;
    g.set_u32(at(0x64), sub)?;
    g.set_u32(at(0x70), pi2)?;
    g.set_u32(at(0x60), 0)?;
    g.set_u8(at(0x68), 1)?;
    g.set_u32(at(0x6C), 0)?;
    g.set_u8(at(0x74), 1)?;
    g.set_u32(at(0x78), 0)?;
    g.set_u32(at(0x7C), hs2)?;
    g.set_u8(at(0x80), 1)?;
    g.set_u32(at(0x84), 0)?;
    g.set_u32(at(0x88), sen)?;
    g.set_u8(at(0x8C), 1)?;
    g.set_u32(at(0x90), 0)?;
    g.set_u32(at(0x94), sen)?;
    g.set_u8(at(0x98), 1)?;
    g.set_u32(at(0x9C), 0)?;
    g.set_u32(at(0xA0), pn2)?;
    g.set_u8(at(0xA4), 6)?;
    g.set_u32(at(0xA8), 0)?;
    g.set_u32(at(0xAC), sen)?;
    g.set_u8(at(0xB0), 6)?;
    let system = g.u32(root.wrapping_add(8))?;
    let graph = call(cpu, g, game, 0x82B4_8C48, FRAME, &[u64::from(system), 2, 7, u64::from(at(0x60))])? as u32;
    g.set_u32(this.wrapping_add(0x44), graph)?;
    g.set_u32(this.wrapping_add(0x40), graph.wrapping_add(0x50))?;
    call(cpu, g, game, 0x82B4_6260, FRAME, &[u64::from(sen), 0, u64::from(at(0x50))])?;
    let holder = g.u32(g.u32(g.u32(0x830C_FDA4)?.wrapping_add(0x8C))?)?;
    let field = match holder {
        0 => 0x830D_0850,
        holder => match call(cpu, g, game, 0x82B7_2420, FRAME, &[u64::from(holder), 0x55E6_4889_06A2_E330, 0])? as u32 {
            0 => 0x830D_0850,
            found => found,
        },
    };
    let value = g.u32(field)?;
    let buses = g.u32(BUSES)?;
    let bus = call(cpu, g, game, 0x8249_1108, FRAME, &[u64::from(buses), u64::from(value), 0])?;
    g.set_u32(at(0x54), bus as u32)?;
    let configure = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32| -> Result<()> {
        let module = g.u32(g.u32(this.wrapping_add(0x40))?.wrapping_add(slot))?;
        let function = g.u32(g.u32(module)?.wrapping_add(4))?;
        call(cpu, g, game, function, FRAME, &[u64::from(module), 0, u64::from(at(0x50))]).map(drop)
    };
    g.set_u32(at(0x50), SEND)?;
    configure(cpu, g, game, 0x18)?;
    for (bus, slot) in [(0x34, 0x10), (0x74, 0xC)] {
        let first = g.u32(g.u32(g.u32(BUSES)?.wrapping_add(bus))?)?;
        g.set_u32(at(0x50), SEND)?;
        g.set_u32(at(0x54), first)?;
        configure(cpu, g, game, slot)?;
    }
    let module = g.u32(g.u32(this.wrapping_add(0x40))?.wrapping_add(0xC))?;
    cpu.r[3] = u64::from(module);
    let owner = g.u32(module.wrapping_add(8))?;
    let cursor = g.u32(owner.wrapping_add(0xCC))?;
    let record = g.u32(owner.wrapping_add(0x30))?.wrapping_add(cursor);
    g.set_u32(owner.wrapping_add(0xCC), cursor.wrapping_add(0x10))?;
    g.set_u32(record.wrapping_add(0xC), g.u32(0x8216_5A10)?)?;
    g.set_u32(record, 0x82B4_63A8)?;
    g.set_u32(record.wrapping_add(4), module)?;
    g.set_u32(record.wrapping_add(8), 0)?;
    let callback = g.u32(module.wrapping_add(4))?;
    if callback != 0 {
        cpu.f[1] = 0.0;
        call(cpu, g, game, callback, FRAME, &[u64::from(module), 0])?;
    }
    let system = g.u32(g.u32(ROOT)?.wrapping_add(8))?;
    match g.u32(system.wrapping_add(0x58))? {
        0 => {
            let section = g.u32(system.wrapping_add(0x60))?;
            call(cpu, g, game, 0x82F9_CB54, FRAME, &[u64::from(section)]).map(drop)
        }
        callback => call(cpu, g, game, callback, FRAME, &[]).map(drop),
    }
}

/// `sub_824FAB90`: construct the static at 0x830B7AE8, the DMO system's flags (`+0x143` is the
/// replay flag `sub_824B5558` tests): `+0` 1, `+4` and `+0x10` 0, the doublewords `+8` and
/// `+0x18..+0x40` all ones, `+0x14C` and `+0x150` 1.0, the bytes `+0x140..=+0x148` 0 but `+0x146` 1,
/// `+0x154` 1, then `+0x40` and `+0xC0` cleared (0x80 bytes each, `sub_82AE8798`). Returns the
/// object. Its static initializer `sub_82F720E8` is a tail call to it.
pub(crate) fn dmo_flags(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const THIS: u32 = 0x830B_7AE8;
    let ones = |at: u32| [W(at, u32::MAX), W(at + 4, u32::MAX)];
    init_fields(g, THIS, &[W(0, 1)])?;
    for at in [8, 0x18, 0x20, 0x28, 0x30, 0x38] {
        init_fields(g, THIS, &ones(at))?;
    }
    init_fields(g, THIS, &[
        F(0x14C, F_ONE),
        F(0x150, F_ONE),
        W(4, 0),
        W(0x10, 0),
        B(0x140, 0),
        B(0x141, 0),
        B(0x142, 0),
        B(0x143, 0),
        B(0x144, 0),
        B(0x145, 0),
        B(0x146, 1),
        B(0x147, 0),
        B(0x148, 0),
        B(0x154, 1),
    ])?;
    call(cpu, g, game, 0x82AE_8798, FRAME, &[u64::from(THIS + 0x40), 0, 0x80])?;
    call(cpu, g, game, 0x82AE_8798, FRAME, &[u64::from(THIS + 0xC0), 0, 0x80])?;
    cpu.r[3] = u64::from(THIS);
    Ok(())
}
