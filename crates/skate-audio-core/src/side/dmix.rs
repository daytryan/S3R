//! Game-side audio ports: the DMix mixer set-up the audio boot runs, from the audio manager's
//! mixing set-up (`sub_82484FE8`) down: the snapshot mixer (`sub_8294B918`), the mix map
//! (`sub_8294BA18`, `sub_8294BDC8`), the mixer's arrays (`sub_8294D438`), the banks and their
//! groups (`sub_8294E008`, `sub_82951E00`, `sub_82952DD8`, `sub_829528A0`, `sub_829524F0`,
//! `sub_82952680`), the word tables (`sub_8294DE10`, `sub_8294DF08`, `sub_82953080`,
//! `sub_829531F8`), the parameter slots (`sub_8294DD20`), the sources (`sub_8294CB48`,
//! `sub_8294BBE8`, `sub_82485850`), the input block (`sub_8294E970`), the DMixIO objects
//! (`sub_8294E120`) and the handles (`sub_8294EDF8`, `sub_8294F228`, `sub_8294F528`). Every `bl`,
//! `bctrl` and tail branch goes through [`call`] (callees that are not ported run interpreted),
//! with the registers the original has there.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// `sub_8294DD20(this, key)`: the parameter slot of the key word `[key]`. Group (key >> 24) & 0xF
/// has its slots (16 bytes each, from `[this+0x184]`) after those of the groups before it (their
/// capacities at `+0xDC`, 8 bytes per group); its count is at `+0xE0`. A slot holding the key is
/// returned; otherwise the next one gets {key, 0, 0, 0x7FFF} and the count grows. 0 without a
/// slot table.
pub(crate) fn param_slot(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let table = g.u32(this.wrapping_add(0x184))?;
    if table == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let key = g.u32(cpu.r[4] as u32)?;
    let group = (key >> 24) & 0xF;
    let mut before = 0u32;
    for j in 0..group {
        before = before.wrapping_add(g.u32(this.wrapping_add(0xDC + 8 * j))?);
    }
    let count_at = this.wrapping_add(0xE0 + 8 * group);
    let mut slot = u64::from(before << 4) + u64::from(table);
    let count = g.u32(count_at)?;
    if count as i32 > 0 {
        let mut k = 0u32;
        loop {
            if g.u32(slot as u32)? == key {
                cpu.r[3] = slot;
                return Ok(());
            }
            k = k.wrapping_add(1);
            slot = slot.wrapping_add(0x10);
            if k as i32 >= g.u32(count_at)? as i32 {
                break;
            }
        }
    }
    g.set_u32(count_at, count.wrapping_add(1))?;
    let at = slot as u32;
    g.set_u32(at, key)?;
    g.set_u32(at.wrapping_add(4), 0)?;
    g.set_u32(at.wrapping_add(8), 0)?;
    g.set_u32(at.wrapping_add(0xC), 0x7FFF)?;
    cpu.r[3] = slot;
    Ok(())
}

/// The shared body of `sub_8294DE10` and `sub_8294DF08`: append the record's bank words to the
/// word table `[this+0x180]` from index `[this+0xD8]`. Of the record's `half [record+4] & 0x1F`
/// words (from `record + first`), one whose bank (bits 16-23) is the record's own (the low byte of
/// the half at `+0`) goes in once as (own << 11) | word; one of another bank goes in once per entry
/// of that bank (`[this + 4·(bank + 2)]`) as (entry << 11) | word. The record's top byte (`+4`)
/// takes the number appended and `[this+0xD8]` grows by it. Returns where they start (0 for a
/// record without words).
fn append_bank_words(g: &mut Guest, this: u32, record: u32, own: u32, first: u32) -> Result<u64> {
    let words = u32::from(g.u16(record.wrapping_add(4))?) & 0x1F;
    if words == 0 {
        return Ok(0);
    }
    let start = u64::from(g.u32(this.wrapping_add(0xD8))? << 2) + u64::from(g.u32(this.wrapping_add(0x180))?);
    let mut added = 0u32;
    for k in 0..words {
        let word = g.u32(record.wrapping_add(first + 4 * k))?;
        let bank = (word >> 16) & 0xFF;
        if bank == u32::from(g.u16(record)?) & 0xFF {
            let index = g.u32(this.wrapping_add(0xD8))?.wrapping_add(added);
            let table = g.u32(this.wrapping_add(0x180))?;
            added = added.wrapping_add(1);
            g.set_u32(table.wrapping_add(index << 2), (own << 11) | word)?;
            continue;
        }
        let count_at = this.wrapping_add((bank + 2) << 2);
        if g.u32(count_at)? as i32 <= 0 {
            continue;
        }
        let mut entry = 0u32;
        loop {
            let index = g.u32(this.wrapping_add(0xD8))?.wrapping_add(added);
            let table = g.u32(this.wrapping_add(0x180))?;
            let value = (entry << 11) | word;
            entry = entry.wrapping_add(1);
            added = added.wrapping_add(1);
            g.set_u32(table.wrapping_add(index << 2), value)?;
            if entry as i32 >= g.u32(count_at)? as i32 {
                break;
            }
        }
    }
    let top = g.u32(record.wrapping_add(4))?;
    g.set_u32(record.wrapping_add(4), (top & 0x00FF_FFFF) | (added << 24))?;
    let total = g.u32(this.wrapping_add(0xD8))?.wrapping_add(added);
    g.set_u32(this.wrapping_add(0xD8), total)?;
    Ok(start)
}

/// `sub_8294DE10(this, record, own)`: [`append_bank_words`] with the words from `record+8`.
pub(crate) fn append_record_words(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let (this, record, own) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32);
    cpu.r[3] = append_bank_words(g, this, record, own, 8)?;
    Ok(())
}

/// `sub_8294DF08(this, record, own)`: [`append_bank_words`] with the words from `record+0x18`,
/// nothing (0) once the table is full (`[this+0xD8]` = `[this+0xD4]`).
pub(crate) fn append_patch_words(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let (this, record, own) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32);
    if g.u32(this.wrapping_add(0xD8))? == g.u32(this.wrapping_add(0xD4))? {
        cpu.r[3] = 0;
        return Ok(());
    }
    cpu.r[3] = append_bank_words(g, this, record, own, 0x18)?;
    Ok(())
}

/// `sub_8294CB48(this, key, arg)`: the source keyed `key & 0xE0FFFFF0` among the `[this+0xB4]`
/// pointers at `[this+0xA0]` (key word `+4`). A new one takes the next slot (the count grows), runs
/// its virtual 0x20 with `arg`, takes the key and goes to the virtual 4 of `[this+0x6C]`; a found
/// one without a `+0xC` runs its virtual 0x20 with `arg`. Returns 1.
pub(crate) fn add_source(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this, arg) = (cpu.r[3] as u32, cpu.r[5]);
    let key = (cpu.r[4] as u32) & 0xE0FF_FFF0;
    let count = g.u32(this.wrapping_add(0xB4))?;
    let mut index = 0u32;
    let mut found = false;
    if count as i32 > 0 {
        let mut at = g.u32(this.wrapping_add(0xA0))?;
        loop {
            if g.u32(g.u32(at)?.wrapping_add(4))? == key {
                found = true;
                break;
            }
            index = index.wrapping_add(1);
            at = at.wrapping_add(4);
            if index as i32 >= g.u32(this.wrapping_add(0xB4))? as i32 {
                break;
            }
        }
    }
    let source_at = |g: &mut Guest| -> Result<u32> { g.u32(g.u32(this.wrapping_add(0xA0))?.wrapping_add(index << 2)) };
    if found {
        let source = source_at(g)?;
        if g.u32(source.wrapping_add(0xC))? == 0 {
            let function = g.u32(g.u32(source)?.wrapping_add(0x20))?;
            call(cpu, g, game, function, FRAME, &[u64::from(source), arg, arg])?;
        }
        cpu.r[3] = 1;
        return Ok(());
    }
    g.set_u32(this.wrapping_add(0xB4), count.wrapping_add(1))?;
    let source = source_at(g)?;
    let function = g.u32(g.u32(source)?.wrapping_add(0x20))?;
    call(cpu, g, game, function, FRAME, &[u64::from(source), arg, arg])?;
    let source = source_at(g)?;
    g.set_u32(source.wrapping_add(4), key)?;
    let sink = g.u32(this.wrapping_add(0x6C))?;
    let function = g.u32(g.u32(sink)?.wrapping_add(4))?;
    let source = source_at(g)?;
    call(cpu, g, game, function, FRAME, &[u64::from(sink), u64::from(source)])?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_8294B918(this, desc)`: make the snapshot mixer. The allocator `[desc+8]` (kept at
/// `[0x83084184]`, virtual 0x18 via `sub_825E7458`) gives 0x80 bytes aligned 16 ("NFSMixMaster",
/// kept at `[0x83084188]`; words `+0` to `+0x6C`, the byte `+0x70` and the word `+0x7C` zeroed) for
/// `[this+8]`, whose `+8` takes `[desc+4]`; then 0x1C bytes aligned 16 ("SnapshotMixer": zeroed,
/// `+4` = 1) for `[this+0x1C]`. A failed block is 0 and its stores land at the low guest addresses,
/// as the original's do. Returns the second block.
pub(crate) fn make_snapshot_mixer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (this, desc) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let allocator = g.u32(desc.wrapping_add(8))?;
    g.set_u32(0x8308_4184, allocator)?;
    let master = call(cpu, g, game, 0x825E_7458, FRAME, &[u64::from(allocator), 0x80, 0x10, 0xFFFF_FFFF_8216_E044])? as u32;
    if master != 0 {
        g.set_u32(0x8308_4188, master)?;
        for k in 0..25u32 {
            g.set_u32(master.wrapping_add(0xC + 4 * k), 0)?;
        }
        g.set_u32(master.wrapping_add(4), 0)?;
        g.set_u32(master, 0)?;
        g.set_u32(master.wrapping_add(8), 0)?;
        g.set_u8(master.wrapping_add(0x70), 0)?;
        g.set_u32(master.wrapping_add(0x7C), 0)?;
    }
    g.set_u32(this.wrapping_add(8), master)?;
    let name = g.u32(desc.wrapping_add(4))?;
    g.set_u32(master.wrapping_add(8), name)?;
    let allocator = g.u32(0x8308_4184)?;
    let block = call(cpu, g, game, 0x825E_7458, FRAME, &[u64::from(allocator), 0x1C, 0x10, 0xFFFF_FFFF_8216_E054])?;
    let mixer = block as u32;
    if mixer != 0 {
        for k in 0..7u32 {
            g.set_u32(mixer.wrapping_add(4 * k), 0)?;
        }
    }
    g.set_u32(this.wrapping_add(0x1C), mixer)?;
    g.set_u32(mixer, 0)?;
    g.set_u32(mixer.wrapping_add(4), 1)?;
    for offset in [8u32, 0xC, 0x10, 0x14] {
        g.set_u32(mixer.wrapping_add(offset), 0)?;
    }
    g.set_u8(mixer.wrapping_add(0x18), 0)?;
    cpu.r[3] = block;
    Ok(())
}

/// `sub_82953080(this)`: lay out the words of each of the `[this+0x54]` pairs (8 bytes each from
/// `[this+0xC]`: the record entry `e`, then `out`). The record `[e]` has `half [rec] & 0xFF` words
/// from `rec+8`; a word counts once when its bank (bits 16-23) is the own bank `[this+0x38]`, else
/// once per entry of its bank (`[[this+4] + 4·(bank+2)]`). The total is taken from the word pool
/// of `[this+4]` (`[+0x208]` from index `[+0x224]`): the block goes to `[out]`, the total to
/// `[e+8]`, and the words go there with bits 11-15 replaced, by `[this+0x40]` for the own bank and
/// by the entry number for another. Like the original, the writing walks the words until the
/// total is reached.
pub(crate) fn lay_out_words(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    if g.u32(this.wrapping_add(0x54))? as i32 <= 0 {
        return Ok(());
    }
    let bank_count = |g: &mut Guest, bank: u32| -> Result<u32> { g.u32(g.u32(this.wrapping_add(4))?.wrapping_add((bank + 2) << 2)) };
    let mut i = 0u32;
    loop {
        let pair = g.u32(this.wrapping_add(0xC))?.wrapping_add(i << 3);
        let record = g.u32(g.u32(pair)?)?;
        let words = u32::from(g.u16(record)?) & 0xFF;
        let mut total = 0u32;
        if words != 0 {
            let own = g.u32(this.wrapping_add(0x38))?;
            for k in 0..words {
                let bank = (g.u32(record.wrapping_add(8 + 4 * k))? >> 16) & 0xFF;
                total = total.wrapping_add(if bank == own { 1 } else { bank_count(g, bank)? });
            }
        }
        let owner = g.u32(this.wrapping_add(4))?;
        let index = g.u32(owner.wrapping_add(0x224))?;
        let pool = g.u32(owner.wrapping_add(0x208))?;
        g.set_u32(owner.wrapping_add(0x224), index.wrapping_add(total))?;
        let out = g.u32(pair.wrapping_add(4))?;
        g.set_u32(out, (index << 2).wrapping_add(pool))?;
        let entry = g.u32(pair)?;
        g.set_u32(entry.wrapping_add(8), total)?;
        let out = g.u32(pair.wrapping_add(4))?;
        let mut word_at = g.u32(g.u32(pair)?)?.wrapping_add(8);
        let mut at = g.u32(out)?;
        if total as i32 > 0 {
            let mut written = 0u32;
            loop {
                let word = g.u32(word_at)?;
                word_at = word_at.wrapping_add(4);
                let own = g.u32(this.wrapping_add(0x38))?;
                let bank = (word >> 16) & 0xFF;
                let low = word & 0xFFFF_07FF;
                if bank == own {
                    let value = (g.u32(this.wrapping_add(0x40))? << 11) | low;
                    g.set_u32(at, value)?;
                    at = at.wrapping_add(4);
                } else {
                    let count = bank_count(g, bank)?;
                    written = written.wrapping_sub(1);
                    if count as i32 > 0 {
                        written = written.wrapping_add(count);
                        for entry in 0..count {
                            g.set_u32(at, (entry << 11) | low)?;
                            at = at.wrapping_add(4);
                        }
                    }
                }
                written = written.wrapping_add(1);
                if written as i32 >= total as i32 {
                    break;
                }
            }
        }
        i = i.wrapping_add(1);
        if i as i32 >= g.u32(this.wrapping_add(0x54))? as i32 {
            return Ok(());
        }
    }
}

/// `sub_829524F0(this)`: list the bank's records. The table `[this+0x1C] + [[this+0x1C]+0xC]` (kept
/// at `[this+0x30]`; none for a negative offset) counts its records at `+0`; they run from `+0x10`,
/// each a word, one more, then `half & 0xFF` words. Each record k takes a pair (8 bytes from
/// `[owner+0x1B4]`, counted by `[owner+0x148]`) and a zeroed slot (8 bytes from `[owner+0x1B0]`,
/// counted by `[owner+0x150]`), `owner` being `[this+4]`; the pair holds the record entry and the
/// slot. With `[this+0x40]` set the entry is the one in `[this+0x5C]`'s k-th pair; otherwise a new
/// 12-byte entry (from `[owner+0x1AC]`, counted by `[owner+0x14C]`) holds the record, the handle
/// 0x20000000 | (bits 8-15 of its word << 8) | (its bit 28) | k, and its word count. `[this+0xC]`
/// is where the pairs start and `[this+0x54]` how many were made.
pub(crate) fn list_bank_records(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let base = g.u32(field(0x1C))?;
    let offset = g.u32(base.wrapping_add(0xC))?;
    g.set_u32(field(0x54), 0)?;
    if (offset as i32) < 0 {
        return Ok(());
    }
    let table = base.wrapping_add(offset);
    g.set_u32(field(0x54), 0)?;
    g.set_u32(field(0x30), table)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let owner = g.u32(field(4))?;
    let used = g.u32(owner.wrapping_add(0x148))?;
    let pairs = (used << 3).wrapping_add(g.u32(owner.wrapping_add(0x1B4))?);
    g.set_u32(field(0xC), pairs)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    // The next 8-byte element of the array `[owner+array]`, counted by `[owner+count]`.
    let take = |g: &mut Guest, count: u32, array: u32| -> Result<u32> {
        let owner = g.u32(field(4))?;
        let base = g.u32(owner.wrapping_add(array))?;
        let used = g.u32(owner.wrapping_add(count))?;
        g.set_u32(owner.wrapping_add(count), used.wrapping_add(1))?;
        Ok((used << 3).wrapping_add(base))
    };
    let mut record = table.wrapping_add(0x10);
    let mut k = 0u32;
    loop {
        let shared = g.u32(field(0x40))?;
        let (entry, pair) = if shared != 0 {
            let owner = g.u32(field(4))?;
            let other = g.u32(field(0x5C))?;
            let base = g.u32(owner.wrapping_add(0x1B4))?;
            let other_pairs = g.u32(other.wrapping_add(0xC))?;
            let used = g.u32(owner.wrapping_add(0x148))?;
            let entry = g.u32(other_pairs.wrapping_add(k << 3))?;
            g.set_u32(owner.wrapping_add(0x148), used.wrapping_add(1))?;
            (entry, (used << 3).wrapping_add(base))
        } else {
            let owner = g.u32(field(4))?;
            let entries = g.u32(owner.wrapping_add(0x14C))?;
            let base = g.u32(owner.wrapping_add(0x1AC))?;
            g.set_u32(owner.wrapping_add(0x14C), entries.wrapping_add(1))?;
            let entry = entries.wrapping_mul(12).wrapping_add(base);
            (entry, take(g, 0x148, 0x1B4)?)
        };
        let slot = take(g, 0x150, 0x1B0)?;
        if shared == 0 {
            let word = g.u32(record)?;
            g.set_u32(entry.wrapping_add(4), 0x2000_0000 | ((word & 0xFF00) << 8) | (word & 0x1000_0000) | k)?;
            g.set_u32(entry.wrapping_add(8), u32::from(g.u16(record)?) & 0xFF)?;
            g.set_u32(entry, record)?;
        }
        g.set_u32(pair, entry)?;
        k = k.wrapping_add(1);
        g.set_u32(slot, 0)?;
        g.set_u32(slot.wrapping_add(4), 0)?;
        g.set_u32(pair.wrapping_add(4), slot)?;
        let made = g.u32(field(0x54))?;
        let words = u32::from(g.u16(record)?) & 0xFF;
        g.set_u32(field(0x54), made.wrapping_add(1))?;
        record = record.wrapping_add((words + 2) << 2);
        if k as i32 >= g.u32(g.u32(field(0x30))?)? as i32 {
            return Ok(());
        }
    }
}

/// `sub_8294EDF8(this, handle, flag, direct)`: the parameter a DMix handle names. Its top three
/// bits pick the kind. Kinds 0, 0x20000000, 0x80000000 and 0xA0000000 name bank
/// `[[this+0x98] + 4·(handle >> 16 & 0xFF)]`, its group `[bank+0x5C] + 96·(handle >> 11 & 0x1F)`
/// and record `handle & 0xFF` in one of the group's arrays (8 bytes a record, below the array's
/// count; a missing group or record reads as record 0, whose `+4` is read all the same); the
/// record's `+4` is the parameter block, offset per kind and `flag` (kind 0 without `flag` goes
/// through the block's first word; kind 0x80000000 with `direct` returns the record itself, 0 when
/// missing). Kinds 0x40000000 and 0x60000000 name the source keyed `handle & 0xE0FFFFF0` (a new
/// one is listed as `sub_8294CB48` lists it, with virtual 0x1C taking a zeroed 64-byte block from
/// `[this+0x17C]`, counted by `[this+0xBC]`; a source still without a block gets one the same
/// way) and return its block `+8` plus 4·(handle & 0xF). Anything else gives the dummy 0x8308418C.
pub(crate) fn resolve_handle(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const DUMMY: u64 = 0xFFFF_FFFF_8308_418C;
    let (this, handle, flag, direct) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u8, cpu.r[6] as u8);
    let record = |g: &mut Guest, count: u32, array: u32| -> Result<u64> {
        let banks = g.u32(this.wrapping_add(0x98))?;
        let bank = g.u32(banks.wrapping_add(((handle >> 16) & 0xFF) << 2))?;
        let group = g.u32(bank.wrapping_add(0x5C))?.wrapping_add(((handle >> 11) & 0x1F) * 96);
        let index = handle & 0xFF;
        if group == 0 || index as i32 >= g.u32(group.wrapping_add(count))? as i32 {
            return Ok(0);
        }
        Ok(u64::from(g.u32(group.wrapping_add(array))?) + u64::from(index << 3))
    };
    // The record's `+4`, the parameter block (read at 4 for a missing record, as the original does).
    let block_of = |g: &mut Guest, count: u32, array: u32| -> Result<u64> {
        let found = record(g, count, array)?;
        Ok(u64::from(g.u32((found as u32).wrapping_add(4))?))
    };
    cpu.r[3] = match handle & 0xE000_0000 {
        0 => {
            let block = block_of(g, 0x48, 8)?;
            if flag != 0 { block + 8 } else { u64::from(g.u32(block as u32)?) + 0xC }
        }
        0xA000_0000 => block_of(g, 0x50, 0x18)? + if flag != 0 { 0x18 } else { 0x1C },
        0x8000_0000 if direct != 0 => record(g, 0x4C, 0x14)?,
        0x8000_0000 => block_of(g, 0x4C, 0x14)? + if flag != 0 { 0xC } else { 0x10 },
        0x2000_0000 if handle & 0x1000_0000 == 0 => block_of(g, 0x58, 0x10)? + 8,
        0x2000_0000 => block_of(g, 0x54, 0xC)? + 4,
        0x4000_0000 | 0x6000_0000 => source_block(cpu, g, game, this, handle, FRAME)?,
        _ => DUMMY,
    };
    Ok(())
}

/// The source half of [`resolve_handle`] (see there).
fn source_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, handle: u32, frame: u32) -> Result<u64> {
    let key = handle & 0xE0FF_FFF0;
    let count = g.u32(this.wrapping_add(0xB4))?;
    let mut index = 0u32;
    let mut found = false;
    if count as i32 > 0 {
        let mut at = g.u32(this.wrapping_add(0xA0))?;
        loop {
            if g.u32(g.u32(at)?.wrapping_add(4))? == key {
                found = true;
                break;
            }
            index = index.wrapping_add(1);
            at = at.wrapping_add(4);
            if index as i32 >= g.u32(this.wrapping_add(0xB4))? as i32 {
                break;
            }
        }
    }
    let source_at = |g: &mut Guest| -> Result<u32> { g.u32(g.u32(this.wrapping_add(0xA0))?.wrapping_add(index << 2)) };
    // A zeroed 64-byte block from `[this+0x17C]` for the source's virtual 0x1C.
    let give_block = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, blocks: u32, base: u32| -> Result<()> {
        let block = u64::from(blocks << 6) + u64::from(base);
        for k in 0..16u32 {
            g.set_u32((block as u32).wrapping_add(4 * k), 0)?;
        }
        let source = source_at(g)?;
        let function = g.u32(g.u32(source)?.wrapping_add(0x1C))?;
        call(cpu, g, game, function, frame, &[u64::from(source), block]).map(drop)
    };
    if !found {
        let blocks = g.u32(this.wrapping_add(0xBC))?;
        let base = g.u32(this.wrapping_add(0x17C))?;
        g.set_u32(this.wrapping_add(0xB4), count.wrapping_add(1))?;
        g.set_u32(this.wrapping_add(0xBC), blocks.wrapping_add(1))?;
        give_block(cpu, g, game, blocks, base)?;
        let source = source_at(g)?;
        g.set_u32(source.wrapping_add(4), key)?;
        let sink = g.u32(this.wrapping_add(0x6C))?;
        let function = g.u32(g.u32(sink)?.wrapping_add(4))?;
        let source = source_at(g)?;
        call(cpu, g, game, function, frame, &[u64::from(sink), u64::from(source)])?;
    }
    let source = source_at(g)?;
    if g.u32(source.wrapping_add(8))? == 0 {
        let blocks = g.u32(this.wrapping_add(0xBC))?;
        let base = g.u32(this.wrapping_add(0x17C))?;
        g.set_u32(this.wrapping_add(0xBC), blocks.wrapping_add(1))?;
        give_block(cpu, g, game, blocks, base)?;
    }
    let source = source_at(g)?;
    Ok(u64::from(g.u32(source.wrapping_add(8))?) + u64::from((handle << 2) & 0x3C))
}

/// A DMix key as the lists compare them: `key & 0xE0FFFFF0`.
fn dmix_key(word: u32) -> u32 {
    word & 0xE0FF_FFF0
}

/// The keys of a DMix list: `count` entries `stride` bytes apart from `base`, each key read at
/// `+at` (through the entry's pointer first when `through` is set, then at `+field` of it).
fn dmix_keys(g: &mut Guest, base: u32, count: u32, stride: u32, at: u32, through: Option<u32>) -> Result<Vec<u32>> {
    let mut keys = Vec::new();
    for k in 0..(count as i32).max(0) as u32 {
        let mut word = g.u32(base.wrapping_add(k.wrapping_mul(stride)).wrapping_add(at))?;
        if let Some(field) = through {
            word = g.u32(word.wrapping_add(field))?;
        }
        keys.push(dmix_key(word));
    }
    Ok(keys)
}

/// Ask the allocator `[0x83084184]` (virtual 0x18, as `sub_825E7458` does) for `size` bytes
/// aligned 16, named `name`, with the request {size, 16, then 0, 1 four times} at the frame's
/// `request` and the out slot at `out`; the size pair is staged at `+0x50` and copied as the
/// original's `ld`/`std` does (r7, which the allocator does not read, is left as it is). Returns
/// the out slot's word and the call's r3.
fn dmix_allocate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32, frame: u32, size: u32, request: u32, out: u32, name: u64) -> Result<(u32, u64)> {
    g.set_u32(sp + 0x50, size)?;
    g.set_u32(sp + 0x54, 0x10)?;
    let pair = g.u64(sp + 0x50)?;
    g.set_u64(sp + request, pair)?;
    for k in 0..4u32 {
        g.set_u32(sp + request + 8 + 8 * k, 0)?;
        g.set_u32(sp + request + 0xC + 8 * k, 1)?;
    }
    let allocator = g.u32(0x8308_4184)?;
    let function = g.u32(g.u32(allocator)?.wrapping_add(0x18))?;
    let result = call(cpu, g, game, function, frame, &[u64::from(sp + out), u64::from(allocator), u64::from(sp + request), name])?;
    Ok((g.u32(result as u32)?, result))
}

/// `sub_8294E120(this)`: size and make the DMixIO objects. The distinct keys (see [`dmix_key`])
/// of five lists are counted by kind (0x40000000, 0x60000000, 0x80000000), each list's key
/// counting once unless an earlier entry of it or of an earlier list has it: the record keys of
/// `[this+0x1C0]` (`[this+0x1DC]` entries of 8 bytes, the key at `[[+4]]`), the words of
/// `[this+0x184]` (`[this+0xD0]` of 16 bytes) and `[this+0x180]` (`[this+0xD4]` of 4 bytes), the
/// record keys of `[this+0x1A0]` (`[this+0x1D4]`, counted as 0x80000000 whatever their kind) and
/// those at `+0x10` of `[this+0x194]`'s records (`[this+0x1E0]`). `[this+0xB0]` takes the
/// 0x80000000 count and `[this+0xAC]` the total; the allocator then gives the pointer array (4
/// bytes each, "DMixIO Ptr Array", to `[this+0xA0]`) and the objects (16 bytes each, "DMixIO
/// Object Memory", to `[this+0xA4]`), each object getting vtable 0x82316B54, `+8` and `+0xC`
/// zeroed, its pointer in the array and `+4` = -1.
pub(crate) fn make_io_objects(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x180;
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    // (base, count, stride, key offset, key through the pointer at, counted by kind)
    let shapes = [(0x1C0, 0x1DC, 8, 4, Some(0), true), (0x184, 0xD0, 16, 0, None, true), (0x180, 0xD4, 4, 0, None, true), (0x1A0, 0x1D4, 8, 4, Some(0), false), (0x194, 0x1E0, 8, 4, Some(0x10), true)];
    let mut lists = Vec::new();
    for (base, count, stride, at, through, by_kind) in shapes {
        let (base, count) = (g.u32(field(base))?, g.u32(field(count))?);
        lists.push((dmix_keys(g, base, count, stride, at, through)?, by_kind));
    }
    let (mut fours, mut sixes, mut eights) = (0u32, 0u32, 0u32);
    let mut seen = std::collections::HashSet::new();
    for (keys, by_kind) in &lists {
        for &key in keys {
            if seen.insert(key) {
                match key & 0xE000_0000 {
                    _ if !*by_kind => eights = eights.wrapping_add(1),
                    0x4000_0000 => fours = fours.wrapping_add(1),
                    0x6000_0000 => sixes = sixes.wrapping_add(1),
                    0x8000_0000 => eights = eights.wrapping_add(1),
                    _ => {}
                }
            }
        }
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let total = eights.wrapping_add(sixes).wrapping_add(fours);
    g.set_u32(field(0xB0), eights)?;
    g.set_u32(field(0xAC), total)?;
    let (array, _) = dmix_allocate(cpu, g, game, sp, FRAME, total << 2, 0xA0, 0x60, 0xFFFF_FFFF_8216_DE30)?;
    let total = g.u32(field(0xAC))?;
    g.set_u32(field(0xA0), array)?;
    let (objects, mut last) = dmix_allocate(cpu, g, game, sp, FRAME, total << 4, 0xD0, 0x80, 0xFFFF_FFFF_8216_DE44)?;
    g.set_u32(field(0xA4), objects)?;
    let mut i = 0u32;
    if g.u32(field(0xAC))? as i32 > 0 {
        loop {
            let object = g.u32(field(0xA4))?.wrapping_add(i << 4);
            if object != 0 {
                g.set_u32(object, 0x8231_6B54)?;
                g.set_u32(object.wrapping_add(8), 0)?;
                g.set_u32(object.wrapping_add(0xC), 0)?;
            }
            let slot = g.u32(field(0xA0))?.wrapping_add(i << 2);
            g.set_u32(slot, object)?;
            let stored = g.u32(g.u32(field(0xA0))?.wrapping_add(i << 2))?;
            g.set_u32(stored.wrapping_add(4), 0xFFFF_FFFF)?;
            last = u64::from(stored);
            i = i.wrapping_add(1);
            if i as i32 >= g.u32(field(0xAC))? as i32 {
                break;
            }
        }
    }
    cpu.r[3] = last;
    Ok(())
}

/// `sub_8294E970(this)`: size and allocate the "DMIX SFXOBJ, SFXCTL Input Block" (64 bytes per
/// input, to `[this+0x17C]`). The inputs counted: the distinct keys (see [`dmix_key`]) of kinds
/// 0x40000000, 0x60000000 and 0x80000000 among the words of `[this+0x184]` (`[this+0xD0]`, 16
/// bytes apart) and, separately, of `[this+0x180]` (`[this+0xD4]`, 4 bytes apart); the record keys
/// of `[this+0x1A0]` (`[this+0x1D4]`, the key at `[[+4]]`, any kind) not already in that list or
/// the second; and, for each of the first `[[this+0x74]+4]` banks of `[this+0x98]`, each of its
/// `[bank+0x50]` entries (entry i = `[[[rec]]+8]` of record `i & 0xFF` of the bank's first group,
/// counted as 0x50 and stored from 0x18 there) whose key is new within the bank, not in the second
/// list, and not equal to any raw record word of the third (the original compares that list
/// unmasked): such an entry adds the group's `+0x3C`.
pub(crate) fn make_input_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x110;
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let sourced = |key: u32| matches!(key & 0xE000_0000, 0x4000_0000 | 0x6000_0000 | 0x8000_0000);
    let distinct = |keys: &[u32], k: usize| !keys[..k].contains(&keys[k]);
    let (base, count) = (g.u32(field(0x184))?, g.u32(field(0xD0))?);
    let words = dmix_keys(g, base, count, 16, 0, None)?;
    let (base, count) = (g.u32(field(0x180))?, g.u32(field(0xD4))?);
    let controls = dmix_keys(g, base, count, 4, 0, None)?;
    let (base, count) = (g.u32(field(0x1A0))?, g.u32(field(0x1D4))?);
    let records = dmix_keys(g, base, count, 8, 4, Some(0))?;
    let mut raw_records = Vec::with_capacity(records.len());
    for k in 0..records.len() as u32 {
        raw_records.push(g.u32(g.u32(base.wrapping_add(4 + 8 * k))?)?);
    }
    let mut total = 0u32;
    for k in 0..words.len() {
        if sourced(words[k]) && distinct(&words, k) {
            total = total.wrapping_add(1);
        }
    }
    for k in 0..controls.len() {
        if sourced(controls[k]) && distinct(&controls, k) {
            total = total.wrapping_add(1);
        }
    }
    for k in 0..records.len() {
        if distinct(&records, k) && !controls.contains(&records[k]) {
            total = total.wrapping_add(1);
        }
    }
    let listing = g.u32(field(0x74))?;
    if g.u32(listing.wrapping_add(4))? as i32 > 0 {
        let banks = g.u32(field(0x98))?;
        let mut left = g.u32(listing.wrapping_add(4))?;
        let mut at = banks;
        loop {
            let bank = g.u32(at)?;
            let entries = if bank == 0 { 0 } else { g.u32(bank.wrapping_add(0x50))? };
            if entries as i32 > 0 {
                let group = g.u32(bank.wrapping_add(0x5C))?;
                let mut keys = Vec::with_capacity(entries as usize);
                for i in 0..entries {
                    let index = i & 0xFF;
                    let record = if group != 0 && (index as i32) < g.u32(group.wrapping_add(0x50))? as i32 {
                        g.u32(group.wrapping_add(0x18))?.wrapping_add(index << 3)
                    } else {
                        0
                    };
                    let entry = g.u32(g.u32(record)?)?;
                    keys.push(dmix_key(g.u32(entry.wrapping_add(8))?));
                }
                for i in 0..keys.len() {
                    if distinct(&keys, i) && !controls.contains(&keys[i]) && !raw_records.contains(&keys[i]) {
                        let per = g.u32(g.u32(bank.wrapping_add(0x5C))?.wrapping_add(0x3C))?;
                        total = total.wrapping_add(per);
                    }
                }
            }
            left = left.wrapping_sub(1);
            at = at.wrapping_add(4);
            if left == 0 {
                break;
            }
        }
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (block, result) = dmix_allocate(cpu, g, game, sp, FRAME, total << 6, 0x80, 0x60, 0xFFFF_FFFF_8216_DE5C)?;
    g.set_u32(field(0x17C), block)?;
    cpu.r[3] = result;
    Ok(())
}

/// `sub_8294E008(this, index, arg, group)`: set up bank `index` and its group `group`. A missing
/// bank (`[[this+0x98] + 4·index]`) is taken from the pool `[this+0x9C]` (0x60 bytes, counted by
/// `[this+0x20C]`) and runs its virtual 4 with (this, index, arg, group). The bank's `+0x5C` then
/// points at itself; group 0 is the bank itself, any other a new 0x60-byte object from the pool of
/// the bank's owner `[bank+4]` whose `+0x5C` is the bank; either runs its virtual 4 with (owner,
/// `[bank+0x38]`, 1, group). The group (`[bank+0x5C]` + 96·group) gets `+0x1C` =
/// `[this+0x74]` plus the word at `[this+0x74] + [[this+0x74]+8] + 4·index`, then
/// `sub_82951E00` and `sub_82952DD8` run on it and `sub_829528A0` on what the latter returns.
pub(crate) fn set_up_bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, index_raw, arg, group_raw) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let this = this_raw as u32;
    let slot = (index_raw as u32) << 2;
    let bank_at = |g: &mut Guest| -> Result<u32> { g.u32(g.u32(this.wrapping_add(0x98))?.wrapping_add(slot)) };
    if bank_at(g)? == 0 {
        let banks = g.u32(this.wrapping_add(0x98))?;
        let used = g.u32(this.wrapping_add(0x20C))?;
        let pool = g.u32(this.wrapping_add(0x9C))?;
        g.set_u32(this.wrapping_add(0x20C), used.wrapping_add(0x60))?;
        g.set_u32(banks.wrapping_add(slot), pool.wrapping_add(used))?;
        let bank = bank_at(g)?;
        let function = g.u32(g.u32(bank)?.wrapping_add(4))?;
        call(cpu, g, game, function, FRAME, &[u64::from(bank), this_raw, index_raw, arg, group_raw])?;
    }
    let bank = bank_at(g)?;
    g.set_u32(bank.wrapping_add(0x5C), bank)?;
    let (target, last) = if group_raw as u32 == 0 {
        (bank, 0)
    } else {
        let owner = g.u32(bank.wrapping_add(4))?;
        let used = g.u32(owner.wrapping_add(0x20C))?;
        let pool = g.u32(owner.wrapping_add(0x9C))?;
        let made = pool.wrapping_add(used);
        g.set_u32(owner.wrapping_add(0x20C), used.wrapping_add(0x60))?;
        g.set_u32(made.wrapping_add(0x5C), bank)?;
        (made, group_raw)
    };
    let function = g.u32(g.u32(target)?.wrapping_add(4))?;
    let (owner, kind) = (g.u32(bank.wrapping_add(4))?, g.u32(bank.wrapping_add(0x38))?);
    call(cpu, g, game, function, FRAME, &[u64::from(target), u64::from(owner), u64::from(kind), 1, last])?;
    let listing = g.u32(this.wrapping_add(0x74))?;
    let bank = bank_at(g)?;
    let words = g.u32(listing.wrapping_add(8))?.wrapping_add(listing);
    let group = u64::from(g.u32(bank.wrapping_add(0x5C))?) + u64::from((group_raw as u32).wrapping_mul(96));
    let word = g.u32(words.wrapping_add(slot))?;
    g.set_u32((group as u32).wrapping_add(0x1C), word.wrapping_add(listing))?;
    call(cpu, g, game, 0x8295_1E00, FRAME, &[group])?;
    let made = call(cpu, g, game, 0x8295_2DD8, FRAME, &[group])?;
    call(cpu, g, game, 0x8295_28A0, FRAME, &[made]).map(drop)
}

/// `sub_8294BBE8(this, block)`: a DMix source's block: `[this+8]` = block.
pub(crate) fn set_source_block(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    g.set_u32((cpu.r[3] as u32).wrapping_add(8), cpu.r[4] as u32)
}

/// `sub_82485850(this, source)`: hand a DMix source to its patch. The source's key `[source+4]`
/// names the slot `[[0x830CFDC4] + 4·(0xA4 + (key >> 16 & 0xFF))]`, whose group list (`+0x10`,
/// linked by `+4`) holds group `(key >> 11) & 0x1F` (`+0x10`); in that group's list (`+0x24` for
/// kind 0x40000000, else `+0x20`) the entry whose `([+0x18] >> 4) & 0x7F` is `(key >> 4) & 0x7F`
/// takes the source at `+0xC` (1). Without one the source's virtual 0x14 runs (0).
pub(crate) fn attach_source(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let source_raw = cpu.r[4];
    let source = source_raw as u32;
    let key = g.u32(source.wrapping_add(4))?;
    let manager = g.u32(0x830C_FDC4)?;
    let slot = g.u32(manager.wrapping_add((((key >> 16) & 0xFF) + 0xA4) << 2))?;
    let mut target = 0u32;
    if slot != 0 {
        let mut group = g.u32(slot.wrapping_add(0x10))?;
        while group != 0 && g.u32(group.wrapping_add(0x10))? != (key >> 11) & 0x1F {
            group = g.u32(group.wrapping_add(4))?;
        }
        if group != 0 {
            let list = if key & 0xE000_0000 == 0x4000_0000 { 0x24 } else { 0x20 };
            let mut entry = g.u32(group.wrapping_add(list))?;
            while entry != 0 && (g.u32(entry.wrapping_add(0x18))? >> 4) & 0x7F != (key >> 4) & 0x7F {
                entry = g.u32(entry.wrapping_add(4))?;
            }
            target = entry;
        }
    }
    if target != 0 {
        g.set_u32(target.wrapping_add(0xC), source)?;
        cpu.r[3] = 1;
        return Ok(());
    }
    let function = g.u32(g.u32(source)?.wrapping_add(0x14))?;
    call(cpu, g, game, function, FRAME, &[source_raw, source_raw])?;
    cpu.r[3] = 0;
    Ok(())
}

/// The gain `sub_82951E00` gives a level (hundredths of a dB, negative): with q = level / -602
/// halvings (a signed division) and r = level - 602·trunc(level / 602) (the original's
/// multiply-high), 0x7FFF less `[0x82FDBFAC - 4·(-r)] >> q`, or 0x7FFF past 15 halvings.
fn dmix_gain(g: &mut Guest, level: i32) -> Result<u32> {
    let halvings = level.wrapping_div(-602) as u32;
    let high = ((i64::from(level) * 0x1B37_484B) >> 32) as i32;
    let floor = high >> 6;
    let whole = floor.wrapping_add(((floor as u32) >> 31) as i32);
    let rest = level.wrapping_sub(whole.wrapping_mul(602));
    let attenuation = if halvings > 15 {
        0
    } else {
        let word = g.u32(0x82FD_BFACu32.wrapping_sub((rest.wrapping_neg() as u32) << 2))? as i32;
        (word >> halvings) as u32
    };
    Ok(0x7FFFu32.wrapping_sub(attenuation))
}

/// `sub_82951E00(this)`: bind the bank's records to the mixer `owner` = `[this+4]`. The table
/// `[this+0x1C] + [[this+0x1C]+4]` (kept at `[this+0x20]`; none for a negative offset) counts its
/// records at `+0`, from `+0x10`, each two words then `(word1 >> 16) & 0x1F` more. Per record:
/// its parameter slot (`sub_8294DD20` with the key (word0 without bits 11-15) | `[this+0x40]` << 11
/// and word1, staged at the frame's `+0x50`), its bank words (`sub_8294DE10`), and a pair (8 bytes
/// from `[owner+0x190]`, counted by `[owner+0x13C]`; `[this+8]` is where they start). The pair's
/// first is a new 16-byte entry (from `[owner+0x188]`, counted by `[owner+0x140]`), or with
/// `[this+0x40]` set the last of those entries whose `+4` is the record's handle (none leaves the
/// pair's word as it was); its second a new 12-byte entry (from `[owner+0x18C]`, counted by
/// `[owner+0x144]`). The first gets the handle ((word0 >> 16) & 0xE000 | `[owner+0x78]` << 8 |
/// word0 & 0x0FFF0000 | the record's index), the record, 0 and 0, then the level of word1 (its low
/// 15 bits, stored at `+8`, or the whole half as a negative level when bit 15 is set) as a gain at
/// `+0xC` (see [`dmix_gain`]); the second gets 0 at `+8`, the slot and the words' start.
/// `[this+0x48]` counts the records. Returns `this` (the record count after any).
pub(crate) fn bind_bank_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let base = g.u32(field(0x1C))?;
    let offset = g.u32(base.wrapping_add(4))?;
    g.set_u32(field(0x48), 0)?;
    if (offset as i32) < 0 {
        return Ok(());
    }
    let table = base.wrapping_add(offset);
    g.set_u32(field(0x20), table)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let owner = g.u32(field(4))?;
    let used = g.u32(owner.wrapping_add(0x13C))?;
    let pairs = (used << 3).wrapping_add(g.u32(owner.wrapping_add(0x190))?);
    g.set_u32(field(8), pairs)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let handle_of = |g: &mut Guest, record: u32, index: u32| -> Result<u32> {
        let word = g.u32(record)?;
        let mixer = g.u32(g.u32(field(4))?.wrapping_add(0x78))?;
        Ok(((((word as i32) >> 16) as u32) & 0xE000) | (mixer << 8) | (word & 0x0FFF_0000) | index)
    };
    let mut record = table.wrapping_add(0x10);
    let mut index = 0u32;
    loop {
        let word0 = g.u32(record)?;
        let shared = g.u32(field(0x40))?;
        let word1 = g.u32(record.wrapping_add(4))?;
        g.set_u32(sp + 0x54, word1)?;
        g.set_u32(sp + 0x50, (word0 & 0xFFFF_07FF) | (shared << 11))?;
        let owner = g.u32(field(4))?;
        let slot = call(cpu, g, game, 0x8294_DD20, FRAME, &[u64::from(owner), u64::from(sp + 0x50)])?;
        let (shared, owner) = (g.u32(field(0x40))?, g.u32(field(4))?);
        let words = call(cpu, g, game, 0x8294_DE10, FRAME, &[u64::from(owner), u64::from(record), u64::from(shared)])?;
        let owner = g.u32(field(4))?;
        let used = g.u32(owner.wrapping_add(0x13C))?;
        let base = g.u32(owner.wrapping_add(0x190))?;
        g.set_u32(owner.wrapping_add(0x13C), used.wrapping_add(1))?;
        let shared = g.u32(field(0x40))?;
        let pair = (used << 3).wrapping_add(base);
        let owner = g.u32(field(4))?;
        if shared == 0 {
            let made = g.u32(owner.wrapping_add(0x140))?;
            let entries = g.u32(owner.wrapping_add(0x188))?;
            g.set_u32(pair, entries.wrapping_add(made << 4))?;
            let made = g.u32(owner.wrapping_add(0x140))?;
            g.set_u32(owner.wrapping_add(0x140), made.wrapping_add(1))?;
        } else {
            let handle = handle_of(g, record, index)?;
            if g.u32(owner.wrapping_add(0x140))? as i32 > 0 {
                let mut m = 0u32;
                loop {
                    let entry = g.u32(owner.wrapping_add(0x188))?.wrapping_add(m << 4);
                    if g.u32(entry.wrapping_add(4))? == handle {
                        g.set_u32(pair, entry)?;
                    }
                    m = m.wrapping_add(1);
                    if m as i32 >= g.u32(owner.wrapping_add(0x140))? as i32 {
                        break;
                    }
                }
            }
        }
        let made = g.u32(owner.wrapping_add(0x144))?;
        let seconds = g.u32(owner.wrapping_add(0x18C))?;
        g.set_u32(pair.wrapping_add(4), made.wrapping_mul(12).wrapping_add(seconds))?;
        let made = g.u32(owner.wrapping_add(0x144))?;
        g.set_u32(owner.wrapping_add(0x144), made.wrapping_add(1))?;
        let first = g.u32(pair)?;
        let handle = handle_of(g, record, index)?;
        g.set_u32(first.wrapping_add(4), handle)?;
        g.set_u32(g.u32(pair)?, record)?;
        g.set_u32(g.u32(pair)?.wrapping_add(8), 0)?;
        g.set_u32(g.u32(pair)?.wrapping_add(0xC), 0)?;
        let level_word = g.u32(record.wrapping_add(4))?;
        let level = if level_word & 0x8000 == 0 {
            g.set_u32(g.u32(pair)?.wrapping_add(8), level_word & 0x7FFF)?;
            (g.u32(g.u32(pair)?.wrapping_add(8))? as i32).wrapping_neg()
        } else {
            (level_word | 0xFFFF_0000) as i32
        };
        let gain = dmix_gain(g, level)?;
        g.set_u32(g.u32(pair)?.wrapping_add(0xC), gain)?;
        let second = g.u32(pair.wrapping_add(4))?;
        index = index.wrapping_add(1);
        g.set_u32(second.wrapping_add(8), 0)?;
        record = record.wrapping_add(((((word1 as i32) >> 16) as u32 & 0x1F) + 2) << 2);
        g.set_u32(g.u32(pair.wrapping_add(4))?, slot as u32)?;
        g.set_u32(g.u32(pair.wrapping_add(4))?.wrapping_add(4), words as u32)?;
        let bound = g.u32(field(0x48))?;
        g.set_u32(field(0x48), bound.wrapping_add(1))?;
        let count = g.u32(g.u32(field(0x20))?)?;
        if index as i32 >= count as i32 {
            cpu.r[3] = u64::from(count);
            return Ok(());
        }
    }
}

/// `sub_82952DD8(this)`: the bank's parameter blocks. The table `[this+0x1C] + [[this+0x1C]+8]`
/// (kept at `[this+0x24]`; none for a negative offset) counts its records at `+0`, from `+0x10`,
/// each a word then (its first byte & 0xF) 24-byte rows. Per record k: an entry (with `[this+0x40]`
/// set the first of `[this+0x5C]`'s k-th pair, else a new 20-byte one from `[owner+0x1A4]`,
/// counted by `[owner+0x164]`, holding the record and zeroes at `+8`, `+0xC`, `+0x10`), whose `+4`
/// becomes `record+4`; a pair (8 bytes from `[owner+0x1A0]`, counted by `[owner+0x160]`; `[this+0x14]`
/// is where they start) and a 64-byte block (from `[owner+0x1A8]`, counted by `[owner+0x168]`). The
/// block gets: the key (the entry record's word without bits 11-15) | `[this+0x40]` << 11; 0x60000000
/// | (`[this+0x40]` << 11 & 0x1FFFF800) | the entry record's word & 0x1FFFFFFF; 0, 0, 0x7FFF, 0;
/// 1.0, 1.0; and the 15-bit low and high halves of the record's words `+0xC` to `+0x18` as floats.
/// The float conversions stage their doubles in the red zone below the caller's sp, as the
/// original does. `[this+0x4C]` counts the records.
pub(crate) fn make_param_blocks(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let sp = cpu.r[1] as u32;
    let base = g.u32(field(0x1C))?;
    g.set_u32(field(0x4C), 0)?;
    let offset = g.u32(base.wrapping_add(8))?;
    if (offset as i32) < 0 {
        return Ok(());
    }
    let table = base.wrapping_add(offset);
    g.set_u32(field(0x24), table)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let owner = g.u32(field(4))?;
    let used = g.u32(owner.wrapping_add(0x160))?;
    let pairs = (used << 3).wrapping_add(g.u32(owner.wrapping_add(0x1A0))?);
    g.set_u32(field(0x14), pairs)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    const ONE: u32 = 0x3F80_0000;
    let mut record = table.wrapping_add(0x10);
    let mut k = 0u32;
    loop {
        let entry = if g.u32(field(0x40))? != 0 {
            let other = g.u32(field(0x5C))?;
            g.u32(g.u32(other.wrapping_add(0x14))?.wrapping_add(k << 3))?
        } else {
            let owner = g.u32(field(4))?;
            let made = g.u32(owner.wrapping_add(0x164))?;
            let base = g.u32(owner.wrapping_add(0x1A4))?;
            g.set_u32(owner.wrapping_add(0x164), made.wrapping_add(1))?;
            let entry = made.wrapping_mul(20).wrapping_add(base);
            g.set_u32(entry, record)?;
            g.set_u32(entry.wrapping_add(0x10), 0)?;
            g.set_u32(entry.wrapping_add(8), 0)?;
            g.set_u32(entry.wrapping_add(0xC), 0)?;
            entry
        };
        let owner = g.u32(field(4))?;
        k = k.wrapping_add(1);
        let used = g.u32(owner.wrapping_add(0x160))?;
        let base = g.u32(owner.wrapping_add(0x1A0))?;
        g.set_u32(owner.wrapping_add(0x160), used.wrapping_add(1))?;
        let owner = g.u32(field(4))?;
        let pair = (used << 3).wrapping_add(base);
        let blocks = g.u32(owner.wrapping_add(0x1A8))?;
        let made = g.u32(owner.wrapping_add(0x168))?;
        let block = (made << 6).wrapping_add(blocks);
        g.set_u32(owner.wrapping_add(0x168), made.wrapping_add(1))?;
        g.set_u32(pair, entry)?;
        g.set_u32(entry.wrapping_add(4), record.wrapping_add(4))?;
        g.set_u32(pair.wrapping_add(4), block)?;
        g.set_u32(block.wrapping_add(8), 0)?;
        for (offset, value) in [(0xC, 0), (0x10, 0x7FFF), (0x14, 0), (0x1C, ONE), (0x18, ONE)] {
            g.set_u32(g.u32(pair.wrapping_add(4))?.wrapping_add(offset), value)?;
        }
        let first = g.u32(pair)?;
        let block = g.u32(pair.wrapping_add(4))?;
        let shared = g.u32(field(0x40))?;
        let word = g.u32(g.u32(first)?)?;
        g.set_u32(block, (word & 0xFFFF_07FF) | (shared << 11))?;
        let params = g.u32(entry.wrapping_add(4))?;
        let block = g.u32(pair.wrapping_add(4))?;
        let first = g.u32(pair)?;
        let mut stage = sp.wrapping_sub(0x80);
        let mut entry_record = 0u32;
        for (i, at) in [8u32, 0xC, 0x10, 0x14].into_iter().enumerate() {
            let low = g.u32(params.wrapping_add(at))? & 0x7FFF;
            g.set_u64(stage, u64::from(low))?;
            if i == 0 {
                entry_record = g.u32(first)?;
            }
            g.set_u32(block.wrapping_add(0x20 + 8 * i as u32), (low as f32).to_bits())?;
            let high = u32::from(g.u16(params.wrapping_add(at))?) & 0x7FFF;
            g.set_u64(stage.wrapping_add(8), u64::from(high))?;
            g.set_u32(block.wrapping_add(0x24 + 8 * i as u32), (high as f32).to_bits())?;
            stage = stage.wrapping_add(0x10);
        }
        let shared = g.u32(field(0x40))?;
        let word = g.u32(entry_record)?;
        g.set_u32(block.wrapping_add(4), 0x6000_0000 | ((shared << 11) & 0x1FFF_F800) | (word & 0x1FFF_FFFF))?;
        let done = g.u32(field(0x4C))?;
        g.set_u32(field(0x4C), done.wrapping_add(1))?;
        let table = g.u32(field(0x24))?;
        let rows = u32::from(g.u8(record)?) & 0xF;
        let count = g.u32(table)?;
        record = record.wrapping_add(rows.wrapping_mul(24)).wrapping_add(4);
        if k as i32 >= count as i32 {
            return Ok(());
        }
    }
}

/// `sub_82952680(this)`: the bank's control slots. The table `[this+0x1C] + [[this+0x1C]+0x10]`
/// (kept at `[this+0x2C]`; none for a negative offset) has `[+4]` 16-byte blocks taken from
/// `[owner+0x228]` (its block start `[owner+0x178]` + 4·the old count kept at `[this+0x34]`) and
/// counts its records at `+0`, from `+0x10`, each three words then `half & 0xFF` more. Per record
/// k: an entry (with `[this+0x40]` set the first of `[this+0x5C]`'s k-th pair, else a new 16-byte
/// one from `[owner+0x1B8]`, counted by `[owner+0x158]`, holding the record, the handle 0x20000000
/// | (bits 8-15 of its word << 8) | its bit 28 | k, the word count and 0); a pair (8 bytes from
/// `[owner+0x1C0]`, counted by `[owner+0x154]`; `[this+0x10]` is where they start) and a 20-byte
/// slot (from `[owner+0x1BC]`, counted by `[owner+0x15C]`) holding `[this+0x40]` << 11 | the entry
/// record's `+8`, 0, -10000, 0 and its block: a new 64-byte step past `[this+0x34]` unless the
/// entry record's `+8` equals the previous record's (then the last one again). `[this+0x58]`
/// counts the records.
pub(crate) fn make_control_slots(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let base = g.u32(field(0x1C))?;
    let offset = g.u32(base.wrapping_add(0x10))?;
    g.set_u32(field(0x58), 0)?;
    if (offset as i32) < 0 {
        return Ok(());
    }
    let table = base.wrapping_add(offset);
    let owner = g.u32(field(4))?;
    g.set_u32(field(0x2C), table)?;
    let blocks = g.u32(table.wrapping_add(4))?;
    let taken = g.u32(owner.wrapping_add(0x228))?;
    g.set_u32(owner.wrapping_add(0x228), (blocks << 4).wrapping_add(taken))?;
    let table = g.u32(field(0x2C))?;
    let start = (taken << 2).wrapping_add(g.u32(owner.wrapping_add(0x178))?);
    g.set_u32(field(0x58), 0)?;
    g.set_u32(field(0x34), start)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let owner = g.u32(field(4))?;
    let used = g.u32(owner.wrapping_add(0x154))?;
    let pairs = (used << 3).wrapping_add(g.u32(owner.wrapping_add(0x1C0))?);
    g.set_u32(field(0x10), pairs)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    // Take the next element (`size` bytes) of `[owner+array]`, counted by `[owner+count]`.
    let take = |g: &mut Guest, count: u32, array: u32, size: u32| -> Result<u32> {
        let owner = g.u32(field(4))?;
        let base = g.u32(owner.wrapping_add(array))?;
        let made = g.u32(owner.wrapping_add(count))?;
        g.set_u32(owner.wrapping_add(count), made.wrapping_add(1))?;
        Ok(made.wrapping_mul(size).wrapping_add(base))
    };
    let mut record = table.wrapping_add(0x10);
    let (mut previous, mut stepped, mut k) = (0u32, 0u32, 0u32);
    loop {
        let (entry, pair, slot) = if g.u32(field(0x40))? != 0 {
            let other = g.u32(field(0x5C))?;
            let owner = g.u32(field(4))?;
            let other_pairs = g.u32(other.wrapping_add(0x10))?;
            let used = g.u32(owner.wrapping_add(0x154))?;
            let base = g.u32(owner.wrapping_add(0x1C0))?;
            let entry = g.u32(other_pairs.wrapping_add(k << 3))?;
            g.set_u32(owner.wrapping_add(0x154), used.wrapping_add(1))?;
            let pair = (used << 3).wrapping_add(base);
            let owner = g.u32(field(4))?;
            let slots = g.u32(owner.wrapping_add(0x1BC))?;
            let made = g.u32(owner.wrapping_add(0x15C))?;
            g.set_u32(owner.wrapping_add(0x15C), made.wrapping_add(1))?;
            (entry, pair, made.wrapping_mul(20).wrapping_add(slots))
        } else {
            let owner = g.u32(field(4))?;
            let made = g.u32(owner.wrapping_add(0x158))?;
            let base = g.u32(owner.wrapping_add(0x1B8))?;
            g.set_u32(owner.wrapping_add(0x158), made.wrapping_add(1))?;
            let entry = (made << 4).wrapping_add(base);
            let owner = g.u32(field(4))?;
            let used = g.u32(owner.wrapping_add(0x154))?;
            g.set_u32(owner.wrapping_add(0x154), used.wrapping_add(1))?;
            let pair = (used << 3).wrapping_add(g.u32(owner.wrapping_add(0x1C0))?);
            let slot = take(g, 0x15C, 0x1BC, 20)?;
            g.set_u32(entry, record)?;
            let word = g.u32(record)?;
            g.set_u32(entry.wrapping_add(0xC), 0)?;
            g.set_u32(entry.wrapping_add(4), 0x2000_0000 | ((word & 0xFF00) << 8) | (word & 0x1000_0000) | k)?;
            g.set_u32(entry.wrapping_add(8), u32::from(g.u16(record)?) & 0xFF)?;
            (entry, pair, slot)
        };
        g.set_u32(pair, entry)?;
        g.set_u32(slot.wrapping_add(8), (-10000i32) as u32)?;
        g.set_u32(slot.wrapping_add(0xC), 0)?;
        g.set_u32(slot.wrapping_add(4), 0)?;
        let shared = g.u32(field(0x40))?;
        let value = g.u32(g.u32(entry)?.wrapping_add(8))?;
        g.set_u32(slot, (shared << 11) | value)?;
        let value = g.u32(g.u32(entry)?.wrapping_add(8))?;
        let mut block = g.u32(field(0x34))?.wrapping_add(stepped);
        if previous == value {
            block = block.wrapping_sub(0x40);
        } else {
            stepped = stepped.wrapping_add(0x40);
        }
        g.set_u32(slot.wrapping_add(0x10), block)?;
        k = k.wrapping_add(1);
        g.set_u32(pair.wrapping_add(4), slot)?;
        let entry_record = g.u32(entry)?;
        let made = g.u32(field(0x58))?;
        let words = u32::from(g.u16(record)?) & 0xFF;
        previous = g.u32(entry_record.wrapping_add(8))?;
        g.set_u32(field(0x58), made.wrapping_add(1))?;
        record = record.wrapping_add((words + 3) << 2);
        if k as i32 >= g.u32(g.u32(field(0x2C))?)? as i32 {
            return Ok(());
        }
    }
}

/// `sub_829528A0(this)`: bind the bank's patch records. The table `[this+0x1C] +
/// [[this+0x1C]+0x18]` (kept at `[this+0x28]`; none for a negative offset) counts its records at
/// `+0`, from `+0x10`. Per record k: an entry (with `[this+0x40]` set the first of `[this+0x5C]`'s
/// k-th pair (from its `+0x18`), else a new 12-byte one from `[owner+0x198]`, counted by
/// `[owner+0x170]`, holding the record), a pair (8 bytes from `[owner+0x194]`, counted by
/// `[owner+0x16C]`; `[this+0x18]` is where they start) and a zeroed 48-byte block (from
/// `[owner+0x19C]`, counted by `[owner+0x174]`). The entry's record (its first byte & 0xF is the
/// kind) gets bit 0 set in those of its words `+0xC` (kinds 0 to 2), `+0x10` (kind 1) and `+0x14`
/// (kinds 0 to 2) whose low 12 bits are clear. The entry gets the level of the record's `+4` (as
/// in [`bind_bank_records`], the 15-bit value kept at `+4`) and its gain at `+8`; the block gets
/// `[this+0x40]` << 11 | the record's `+8` at `+0x10` and the patch words' start (`sub_8294DF08`)
/// at `+0x14`. The cursor moves on by 4·((half [rec+4] & 0xF) + 6) of the entry's record.
/// `[this+0x50]` counts the records; returns that last half (or `this` without records).
pub(crate) fn bind_patch_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let base = g.u32(field(0x1C))?;
    let offset = g.u32(base.wrapping_add(0x18))?;
    g.set_u32(field(0x50), 0)?;
    if (offset as i32) < 0 {
        return Ok(());
    }
    let table = base.wrapping_add(offset);
    g.set_u32(field(0x28), table)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let owner = g.u32(field(4))?;
    let used = g.u32(owner.wrapping_add(0x16C))?;
    let pairs = (used << 3).wrapping_add(g.u32(owner.wrapping_add(0x194))?);
    g.set_u32(field(0x18), pairs)?;
    if g.u32(table)? as i32 <= 0 {
        return Ok(());
    }
    let zero_block = |g: &mut Guest, block: u32, first: bool| -> Result<()> {
        let order: [u32; 6] = if first { [0, 4, 8, 0xC, 0x1C, 0x18] } else { [4, 0xC, 8, 0x1C, 0, 0x18] };
        for offset in order {
            g.set_u32(block.wrapping_add(offset), 0)?;
        }
        Ok(())
    };
    // Set bit 0 of the entry record's word at `at` when its low 12 bits are clear.
    let mark = |g: &mut Guest, record: u32, at: u32| -> Result<()> {
        let word = g.u32(record.wrapping_add(at))?;
        if word & 0xFFF == 0 {
            g.set_u32(record.wrapping_add(at), word | 1)?;
        }
        Ok(())
    };
    let mut cursor = table.wrapping_add(0x10);
    let mut k = 0u32;
    loop {
        let entry = if g.u32(field(0x40))? != 0 {
            let other = g.u32(field(0x5C))?;
            g.u32(g.u32(other.wrapping_add(0x18))?.wrapping_add(k << 3))?
        } else {
            let owner = g.u32(field(4))?;
            let made = g.u32(owner.wrapping_add(0x170))?;
            let base = g.u32(owner.wrapping_add(0x198))?;
            g.set_u32(owner.wrapping_add(0x170), made.wrapping_add(1))?;
            let entry = made.wrapping_mul(12).wrapping_add(base);
            g.set_u32(entry, cursor)?;
            entry
        };
        let owner = g.u32(field(4))?;
        let used = g.u32(owner.wrapping_add(0x16C))?;
        let base = g.u32(owner.wrapping_add(0x194))?;
        g.set_u32(owner.wrapping_add(0x16C), used.wrapping_add(1))?;
        let owner = g.u32(field(4))?;
        let pair = (used << 3).wrapping_add(base);
        let made = g.u32(owner.wrapping_add(0x174))?;
        let block = g.u32(owner.wrapping_add(0x19C))?.wrapping_add(made.wrapping_mul(48));
        zero_block(g, block, true)?;
        let made = g.u32(owner.wrapping_add(0x174))?;
        g.set_u32(owner.wrapping_add(0x174), made.wrapping_add(1))?;
        g.set_u32(pair, entry)?;
        let record = g.u32(entry)?;
        let kind = u32::from(g.u8(record)?) & 0xF;
        if kind <= 2 {
            if g.u32(record.wrapping_add(0xC))? & 0xFFF == 0 {
                let record = g.u32(entry)?;
                mark(g, record, 0xC)?;
            }
            if kind == 1 {
                let record = g.u32(g.u32(pair)?)?;
                mark(g, record, 0x10)?;
            }
            let record = g.u32(g.u32(pair)?)?;
            mark(g, record, 0x14)?;
        }
        g.set_u32(g.u32(pair)?.wrapping_add(4), 0)?;
        g.set_u32(g.u32(pair)?.wrapping_add(8), 0)?;
        let entry_now = g.u32(pair)?;
        let level_word = g.u32(g.u32(entry_now)?.wrapping_add(4))?;
        let level = if level_word & 0x8000 == 0 {
            g.set_u32(entry_now.wrapping_add(4), level_word & 0x7FFF)?;
            (g.u32(g.u32(pair)?.wrapping_add(4))? as i32).wrapping_neg()
        } else {
            (level_word | 0xFFFF_0000) as i32
        };
        let gain = dmix_gain(g, level)?;
        g.set_u32(g.u32(pair)?.wrapping_add(8), gain)?;
        g.set_u32(pair.wrapping_add(4), block)?;
        zero_block(g, block, false)?;
        let record = g.u32(entry)?;
        let shared = g.u32(field(0x40))?;
        let key = g.u32(record.wrapping_add(8))?;
        g.set_u32(block.wrapping_add(0x10), (shared << 11) | key)?;
        let (shared, record, owner) = (g.u32(field(0x40))?, g.u32(entry)?, g.u32(field(4))?);
        let start = call(cpu, g, game, 0x8294_DF08, FRAME, &[u64::from(owner), u64::from(record), u64::from(shared)])?;
        g.set_u32(block.wrapping_add(0x14), start as u32)?;
        let made = g.u32(field(0x50))?;
        k = k.wrapping_add(1);
        g.set_u32(field(0x50), made.wrapping_add(1))?;
        let table = g.u32(field(0x28))?;
        let record = g.u32(entry)?;
        let count = g.u32(table)?;
        let half = g.u16(record.wrapping_add(4))?;
        cursor = cursor.wrapping_add(((u32::from(half) & 0xF) + 6) << 2);
        if k as i32 >= count as i32 {
            cpu.r[3] = u64::from(half);
            return Ok(());
        }
    }
}

/// `sub_829531F8(this)`: lay out the control slots' words. Per control k (`[this+0x58]` of them;
/// pairs from `[this+0x10]`): the entry's `+0xC` takes the cursor into the table
/// `[this+0x1C] + [[this+0x1C]+0x14]` (which then moves on by 4·((its first word & 0xFF) + 1)). Of
/// the entry record's `half & 0xFF` words from `+0xC`, those of kind 0x80000000 count as direct, the
/// others once for the own bank `[this+0x38]` and once per entry of another bank (`[[this+4] +
/// 4·(bank+2)]`). The total comes from the word pool of `[this+4]` (`[+0x204]` from index
/// `[+0x220]`) into the slot's `+4`; the slot's `+0xC` is where the direct words go (after the
/// others; 0 without any) and the entry's `+8` is direct << 16 | the others. The first `direct`
/// words (in order) go there with `[this+0x40]` << 11 in bits 11-15; the words after them are laid
/// out from `+4` as `sub_82953080` does, until the others' count is reached.
pub(crate) fn lay_out_control_words(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let base = g.u32(field(0x1C))?;
    let controls = g.u32(field(0x58))?;
    let mut cursor = g.u32(base.wrapping_add(0x14))?.wrapping_add(base);
    if controls as i32 <= 0 {
        return Ok(());
    }
    let bank_count = |g: &mut Guest, bank: u32| -> Result<u32> { g.u32(g.u32(field(4))?.wrapping_add((bank + 2) << 2)) };
    let mut k = 0u32;
    loop {
        let pair = g.u32(field(0x10))?.wrapping_add(k << 3);
        let entry = g.u32(pair)?;
        let record = g.u32(entry)?;
        let words = u32::from(g.u16(record)?) & 0xFF;
        g.set_u32(entry.wrapping_add(0xC), cursor)?;
        let skip = g.u32(cursor)? & 0xFF;
        let (mut direct, mut others) = (0u32, 0u32);
        for i in 0..words {
            let word = g.u32(record.wrapping_add(0xC + 4 * i))?;
            if word & 0xE000_0000 == 0x8000_0000 {
                direct = direct.wrapping_add(1);
                continue;
            }
            let bank = (word >> 16) & 0xFF;
            others = others.wrapping_add(if bank == g.u32(field(0x38))? { 1 } else { bank_count(g, bank)? });
        }
        let owner = g.u32(field(4))?;
        let index = g.u32(owner.wrapping_add(0x220))?;
        let pool = g.u32(owner.wrapping_add(0x204))?;
        g.set_u32(owner.wrapping_add(0x220), index.wrapping_add(direct).wrapping_add(others))?;
        let slot = g.u32(pair.wrapping_add(4))?;
        g.set_u32(slot.wrapping_add(4), (index << 2).wrapping_add(pool))?;
        let slot = g.u32(pair.wrapping_add(4))?;
        if direct as i32 > 0 {
            let start = g.u32(slot.wrapping_add(4))?;
            g.set_u32(slot.wrapping_add(0xC), start.wrapping_add(others << 2))?;
        } else {
            g.set_u32(slot.wrapping_add(0xC), 0)?;
        }
        g.set_u32(g.u32(pair)?.wrapping_add(8), (direct << 16) | others)?;
        let slot = g.u32(pair.wrapping_add(4))?;
        let mut word_at = g.u32(g.u32(pair)?)?.wrapping_add(0xC);
        let mut at = g.u32(slot.wrapping_add(0xC))?;
        for _ in 0..(direct as i32).max(0) {
            let word = g.u32(word_at)?;
            word_at = word_at.wrapping_add(4);
            let shared = g.u32(field(0x40))?;
            g.set_u32(at, (word & 0xFFFF_07FF) | (shared << 11))?;
            at = at.wrapping_add(4);
        }
        let mut at = g.u32(g.u32(pair.wrapping_add(4))?.wrapping_add(4))?;
        if others as i32 > 0 {
            let mut written = 0u32;
            loop {
                let word = g.u32(word_at)?;
                word_at = word_at.wrapping_add(4);
                let own = g.u32(field(0x38))?;
                let bank = (word >> 16) & 0xFF;
                let low = word & 0xFFFF_07FF;
                if bank == own {
                    let value = (g.u32(field(0x40))? << 11) | low;
                    g.set_u32(at, value)?;
                    at = at.wrapping_add(4);
                } else {
                    let count = bank_count(g, bank)?;
                    written = written.wrapping_sub(1);
                    if count as i32 > 0 {
                        written = written.wrapping_add(count);
                        for entry in 0..count {
                            g.set_u32(at, (entry << 11) | low)?;
                            at = at.wrapping_add(4);
                        }
                    }
                }
                written = written.wrapping_add(1);
                if written as i32 >= others as i32 {
                    break;
                }
            }
        }
        cursor = cursor.wrapping_add((skip + 1) << 2);
        k = k.wrapping_add(1);
        if k as i32 >= g.u32(field(0x58))? as i32 {
            return Ok(());
        }
    }
}

/// `sub_8294F528(this)`: for each of the first `[[this+0x74]+4]` banks of `[this+0x98]` (null ones
/// skipped), its `[bank+0x3C]` groups (0x60 bytes each from `[bank+0x5C]`) get their words laid
/// out (`sub_82953080`, then `sub_829531F8`); then the DMixIO objects (`sub_8294E120`) and the
/// handles (`sub_8294F228`) of `this`.
pub(crate) fn finish_mixer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let bank_at = |g: &Guest, b: u32| -> Result<u32> { g.u32(g.u32(this.wrapping_add(0x98))?.wrapping_add(b << 2)) };
    if g.u32(g.u32(this.wrapping_add(0x74))?.wrapping_add(4))? as i32 > 0 {
        let mut b = 0u32;
        loop {
            let bank = bank_at(g, b)?;
            if bank != 0 && g.u32(bank.wrapping_add(0x3C))? as i32 > 0 {
                let mut group = 0u32;
                loop {
                    let groups = g.u32(bank_at(g, b)?.wrapping_add(0x5C))?;
                    call(cpu, g, game, 0x8295_3080, FRAME, &[u64::from(groups) + u64::from(group * 0x60)])?;
                    let groups = g.u32(bank_at(g, b)?.wrapping_add(0x5C))?;
                    call(cpu, g, game, 0x8295_31F8, FRAME, &[u64::from(groups) + u64::from(group * 0x60)])?;
                    group = group.wrapping_add(1);
                    if group as i32 >= g.u32(bank_at(g, b)?.wrapping_add(0x3C))? as i32 {
                        break;
                    }
                }
            }
            b = b.wrapping_add(1);
            if b as i32 >= g.u32(g.u32(this.wrapping_add(0x74))?.wrapping_add(4))? as i32 {
                break;
            }
        }
    }
    call(cpu, g, game, 0x8294_E120, FRAME, &[this_raw])?;
    call(cpu, g, game, 0x8294_F228, FRAME, &[this_raw]).map(drop)
}

/// `sub_8294BDC8(this)`: build the mixer `[this]`: its virtual 4 with (`[this+4]`, mixer); its
/// set-up `sub_8294D438`; `[this+0xC + 4·b]` = the mixer's `[+8 + 4·b]` for the first
/// `[[mixer+0x74]+4]` of the `[this+8]` banks (0 past them); each bank b's groups
/// (`sub_8294E008(mixer, b, count, group)` for group below that count); the input block
/// (`sub_8294E970`); each bank's groups (0x60 bytes from `[bank+0x5C]`, as many as the mixer's
/// `[+8 + 4·b]`) listed (`sub_829524F0`, then `sub_82952680` on what it returns); the rest
/// (`sub_8294F528`); then the byte `+0x70` = 1.
pub(crate) fn build_mixer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let mixer = g.u32(field(0))?;
    let function = g.u32(g.u32(mixer)?.wrapping_add(4))?;
    let arg = g.u32(field(4))?;
    call(cpu, g, game, function, FRAME, &[u64::from(mixer), u64::from(arg), u64::from(mixer)])?;
    let mixer = g.u32(field(0))?;
    call(cpu, g, game, 0x8294_D438, FRAME, &[u64::from(mixer)])?;
    let mut b = 0u32;
    if g.u32(field(8))? as i32 > 0 {
        loop {
            let mixer = g.u32(field(0))?;
            let banks = g.u32(g.u32(mixer.wrapping_add(0x74))?.wrapping_add(4))?;
            let groups = if (b as i32) < banks as i32 { g.u32(mixer.wrapping_add(8 + 4 * b))? } else { 0 };
            b = b.wrapping_add(1);
            g.set_u32(field(8 + 4 * b), groups)?;
            if b as i32 >= g.u32(field(8))? as i32 {
                break;
            }
        }
    }
    if g.u32(field(8))? as i32 > 0 {
        let mut b = 0u32;
        loop {
            let count = g.u32(field(0xC + 4 * b))?;
            if count as i32 > 0 {
                let mut group = 0u32;
                loop {
                    let mixer = g.u32(field(0))?;
                    let count = g.u32(field(0xC + 4 * b))?;
                    call(cpu, g, game, 0x8294_E008, FRAME, &[u64::from(mixer), u64::from(b), u64::from(count), u64::from(group)])?;
                    group = group.wrapping_add(1);
                    if group as i32 >= g.u32(field(0xC + 4 * b))? as i32 {
                        break;
                    }
                }
            }
            b = b.wrapping_add(1);
            if b as i32 >= g.u32(field(8))? as i32 {
                break;
            }
        }
    }
    let mixer = g.u32(field(0))?;
    call(cpu, g, game, 0x8294_E970, FRAME, &[u64::from(mixer)])?;
    if g.u32(field(8))? as i32 > 0 {
        let mut b = 0u32;
        loop {
            let mixer = g.u32(field(0))?;
            if g.u32(mixer.wrapping_add(8 + 4 * b))? as i32 > 0 {
                let mut group = 0u32;
                loop {
                    let mixer = g.u32(field(0))?;
                    let bank = g.u32(g.u32(mixer.wrapping_add(0x98))?.wrapping_add(4 * b))?;
                    let groups = g.u32(bank.wrapping_add(0x5C))?;
                    let listed = call(cpu, g, game, 0x8295_24F0, FRAME, &[u64::from(groups) + u64::from(group * 0x60)])?;
                    call(cpu, g, game, 0x8295_2680, FRAME, &[listed])?;
                    group = group.wrapping_add(1);
                    let mixer = g.u32(field(0))?;
                    if group as i32 >= g.u32(mixer.wrapping_add(8 + 4 * b))? as i32 {
                        break;
                    }
                }
            }
            b = b.wrapping_add(1);
            if b as i32 >= g.u32(field(8))? as i32 {
                break;
            }
        }
    }
    let mixer = g.u32(field(0))?;
    call(cpu, g, game, 0x8294_F528, FRAME, &[u64::from(mixer)])?;
    g.set_u8(field(0x70), 1)
}

/// `sub_8294BA18(this, arg)`: make the mix map of the mixer `[this+8]` (nothing without one): the
/// mixer's `+0x7C` points at itself and its byte `+0x70` clears; the allocator `[0x83084184]` gives
/// 0x234 bytes aligned 16 ("NFSMixMap", vtable 0x82316B78) for the mixer's `+0`, whose `+0x70` is
/// the mixer, `+0x98` and `+0xA8` 0, `+0x230` and `+0x22C` 1.0 and `+4` the mixer's `+8` (a failed
/// block is 0 and its stores land at the low guest addresses, as the original's do); the mixer's
/// `+0x74` is 0 and `+4` = `arg`; the map's `+0x6C` = `this`; then `sub_8294BDC8(mixer)` and, with
/// a `[this+0x1C]`, `sub_8294C348([this+0x1C], map)`.
pub(crate) fn make_mix_map(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const ONE: u32 = 0x3F80_0000;
    let (this_raw, arg) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let mixer = g.u32(this.wrapping_add(8))?;
    if mixer == 0 {
        return Ok(());
    }
    g.set_u32(mixer.wrapping_add(0x7C), mixer)?;
    g.set_u8(mixer.wrapping_add(0x70), 0)?;
    let allocator = g.u32(0x8308_4184)?;
    let map = call(cpu, g, game, 0x825E_7458, FRAME, &[u64::from(allocator), 0x234, 0x10, 0xFFFF_FFFF_8216_DF70])? as u32;
    if map != 0 {
        g.set_u32(map, 0x8231_6B78)?;
    }
    g.set_u32(mixer, map)?;
    g.set_u32(map.wrapping_add(0x70), mixer)?;
    g.set_u32(map.wrapping_add(0x98), 0)?;
    g.set_u32(map.wrapping_add(0xA8), 0)?;
    g.set_u32(map.wrapping_add(0x230), ONE)?;
    g.set_u32(map.wrapping_add(0x22C), ONE)?;
    let banks = g.u32(mixer.wrapping_add(8))?;
    g.set_u32(map.wrapping_add(4), banks)?;
    g.set_u32(mixer.wrapping_add(0x74), 0)?;
    g.set_u32(mixer.wrapping_add(4), arg as u32)?;
    let map = g.u32(g.u32(this.wrapping_add(8))?)?;
    g.set_u32(map.wrapping_add(0x6C), this)?;
    let mixer = g.u32(this.wrapping_add(8))?;
    call(cpu, g, game, 0x8294_BDC8, FRAME, &[u64::from(mixer)])?;
    let context = g.u32(this.wrapping_add(0x1C))?;
    if context == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let map = g.u32(g.u32(this.wrapping_add(8))?)?;
    call(cpu, g, game, 0x8294_C348, FRAME, &[u64::from(context), u64::from(map)]).map(drop)
}

/// `sub_8294F228(this)`: resolve the mixer's handles (`sub_8294EDF8`). The `[this+0x1DC]` records
/// of `[this+0x1C0]` (8 bytes each, the record at `+4`) are listed as sources (`sub_8294CB48` with
/// its key and `+0x10` block); the block's first 15 words clear and its `+0x3C` says whether that
/// gave a nonzero low byte. The words of `[this+0x184]` (16 bytes apart, the pointer at `+4`; a
/// null one becomes the dummy 0x8308418C), the words of `[this+0x180]` and the `+4` of the records
/// at `[[this+0x1A0] + 4 + 8·i]` take what their handles name (0, 0); the `+0x10` of the records of
/// `[this+0x194]` (8 bytes: a description `q`, then the record) likewise, with their `+0x20` to
/// `+0x2C` = the low 12 bits of `[[q]+0xC]`, the high half of `[[q]+0x10]`, `[[q]+0x10]` and
/// `[[q]+0x14]`, each times 16.66667 in single precision; the words of `[this+0x208]` take (1, 0)
/// and those of `[this+0x204]` (1, 1). r3 is what the last call returned.
pub(crate) fn resolve_mixer_handles(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let resolve = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u32, flag: u64, direct: u64| -> Result<u64> {
        call(cpu, g, game, 0x8294_EDF8, FRAME, &[this_raw, u64::from(handle), flag, direct])
    };
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let records = g.u32(field(0x1C0))?;
    if g.u32(field(0x1DC))? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let record = g.u32(records.wrapping_add(4 + 8 * i))?;
            let (key, block) = (g.u32(record)?, g.u32(record.wrapping_add(0x10))?);
            let listed = call(cpu, g, game, 0x8294_CB48, FRAME, &[this_raw, u64::from(key), u64::from(block)])?;
            let block = g.u32(record.wrapping_add(0x10))?;
            for k in 0..15u32 {
                g.set_u32(block.wrapping_add(4 * k), 0)?;
            }
            g.set_u32(block.wrapping_add(0x3C), u32::from(listed as u8 != 0))?;
            i = i.wrapping_add(1);
            if i as i32 >= g.u32(field(0x1DC))? as i32 {
                break;
            }
        }
    }
    let mut word = g.u32(field(0x184))?;
    if g.u32(field(0xD0))? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let handle = g.u32(word)?;
            let found = resolve(cpu, g, game, handle, 0, 0)? as u32;
            g.set_u32(word.wrapping_add(4), found)?;
            if found == 0 {
                g.set_u32(word.wrapping_add(4), 0x8308_418C)?;
            }
            i = i.wrapping_add(1);
            word = word.wrapping_add(0x10);
            if i as i32 >= g.u32(field(0xD0))? as i32 {
                break;
            }
        }
    }
    if g.u32(field(0xD4))? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let handle = g.u32(g.u32(field(0x180))?.wrapping_add(4 * i))?;
            let found = resolve(cpu, g, game, handle, 0, 0)?;
            g.set_u32(g.u32(field(0x180))?.wrapping_add(4 * i), found as u32)?;
            i = i.wrapping_add(1);
            if i as i32 >= g.u32(field(0xD4))? as i32 {
                break;
            }
        }
    }
    let base = g.u32(field(0x1A0))?;
    if g.u32(field(0x1D4))? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let record = g.u32(base.wrapping_add(4 + 8 * i))?;
            let handle = g.u32(record.wrapping_add(4))?;
            let found = resolve(cpu, g, game, handle, 0, 0)?;
            i = i.wrapping_add(1);
            g.set_u32(record.wrapping_add(4), found as u32)?;
            if i as i32 >= g.u32(field(0x1D4))? as i32 {
                break;
            }
        }
    }
    let base = g.u32(field(0x194))?;
    if g.u32(field(0x1E0))? as i32 > 0 {
        let scale = crate::fp::load_single(g, 0x822F_8F04)?;
        let mut i = 0u32;
        loop {
            let pair = base.wrapping_add(8 * i);
            let record = g.u32(pair.wrapping_add(4))?;
            let handle = g.u32(record.wrapping_add(0x10))?;
            let found = resolve(cpu, g, game, handle, 0, 0)?;
            g.set_u32(record.wrapping_add(0x10), found as u32)?;
            i = i.wrapping_add(1);
            for (k, (at, half)) in [(0xCu32, false), (0x10, true), (0x10, false), (0x14, false)].into_iter().enumerate() {
                let description = g.u32(g.u32(pair)?)?;
                let raw = if half { u32::from(g.u16(description.wrapping_add(at))?) } else { g.u32(description.wrapping_add(at))? } & 0xFFF;
                g.set_u64(sp + 0x50 + 8 * k as u32, u64::from(raw))?;
                let value = crate::fp::mul_single(crate::fp::frsp(crate::fp::fcfid(i64::from(raw))), scale);
                let record = g.u32(pair.wrapping_add(4))?;
                crate::fp::store_single(g, record.wrapping_add(0x20 + 4 * k as u32), value)?;
            }
            if i as i32 >= g.u32(field(0x1E0))? as i32 {
                break;
            }
        }
    }
    if g.u32(field(0x1F0))? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let base = g.u32(field(0x208))?;
            let handle = g.u32(base.wrapping_add(4 * i))?;
            let found = resolve(cpu, g, game, handle, 1, 0)?;
            i = i.wrapping_add(1);
            g.set_u32(base.wrapping_add(4 * (i - 1)), found as u32)?;
            if i as i32 >= g.u32(field(0x1F0))? as i32 {
                break;
            }
        }
    }
    if g.u32(field(0x1E8))? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let base = g.u32(field(0x204))?;
            let handle = g.u32(base.wrapping_add(4 * i))?;
            let found = resolve(cpu, g, game, handle, 1, 1)?;
            g.set_u32(base.wrapping_add(4 * i), found as u32)?;
            i = i.wrapping_add(1);
            if i as i32 >= g.u32(field(0x1E8))? as i32 {
                break;
            }
        }
    }
    Ok(())
}

/// `sub_8294D438`'s blocks in order: (count field of `this`, bytes per element, request offset in
/// the frame, out slot in the frame, name, the field the block goes to).
const MIXER_BLOCKS: [(u32, u32, u32, u32, u32, u32); 21] = [
    (0x1E8, 4, 0x250, 0x60, 0x8216_DBD0, 0x204),  // "Master Channel Input Array Block"
    (0x1F0, 4, 0x2B0, 0x80, 0x8216_DBF4, 0x208),  // "Sub Channel Input Array Block"
    (0x1F8, 64, 0x130, 0x60, 0x8216_DC14, 0x178), // "Master Channel Output Array Block"
    (0x0A8, 96, 0x430, 0x80, 0x8216_DC38, 0x09C), // "NFSMixMapState Object Memory"
    (0x0D4, 4, 0x190, 0x60, 0x8216_DC58, 0x180),  // "Scale Input Ptr Array Block"
    (0x0D0, 16, 0x310, 0x80, 0x8216_DC74, 0x184), // "Curve Proc Data Array"
    (0x0C4, 16, 0x1F0, 0x60, 0x8216_DC8C, 0x188), // "NFSMixCtl Shared Data Array"
    (0x1D0, 12, 0x3D0, 0x80, 0x8216_DCA8, 0x18C), // "NFSMixCtl Unique Data Array"
    (0x1D0, 8, 0x0A0, 0x60, 0x8216_DCC4, 0x190),  // "NFSMixCtl Process Data Array"
    (0x12C, 12, 0x370, 0x80, 0x8216_DCE4, 0x1AC), // "SubMix Shared Data Block"
    (0x1D8, 8, 0x0D0, 0x60, 0x8216_DD00, 0x1B0),  // "SubMix Unique Data Block"
    (0x1D8, 8, 0x100, 0x80, 0x8216_DD1C, 0x1B4),  // "SubMix Proc Data Block"
    (0x130, 16, 0x160, 0x60, 0x8216_DD34, 0x1B8), // "MasterMix Shared Data Block"
    (0x1DC, 20, 0x1C0, 0x80, 0x8216_DD50, 0x1BC), // "MasterMix Unique Data Block"
    (0x1DC, 8, 0x220, 0x60, 0x8216_DD6C, 0x1C0),  // "MasterMix Proc Data Block"
    (0x134, 20, 0x280, 0x80, 0x8216_DD88, 0x1A4), // "3DMixCtl Shared Data Block"
    (0x1D4, 64, 0x2E0, 0x60, 0x8216_DDA4, 0x1A8), // "3DMixCtl Unique Data Block"
    (0x1D4, 8, 0x340, 0x80, 0x8216_DDC0, 0x1A0),  // "3DMixCtl Proc Data Block"
    (0x138, 12, 0x3A0, 0x60, 0x8216_DDDC, 0x198), // "EvtMixCtl Shared Data Block"
    (0x1E0, 48, 0x400, 0x80, 0x8216_DDF8, 0x19C), // "EvtMixCtl Unique Data Block"
    (0x1E0, 8, 0x460, 0x60, 0x8216_DE14, 0x194),  // "EvtMixCtl Proc Data Block"
];

/// `sub_8294D438(this)`: allocate the mixer's arrays. Without a bank array `[this+0x98]` one is made
/// (4 bytes per bank of `[[this+0x74]+4]`, "Dyn Mix Proc Array", via `sub_825E7458`); its entries
/// clear. Then each of [`MIXER_BLOCKS`] comes from the allocator `[0x83084184]` (count × bytes,
/// aligned 16), the "NFSMixMapState Object Memory" objects (0x60 bytes, as many as `[this+0xA8]`)
/// getting vtable 0x82316B84 right after it. r3 is the last allocation's return.
pub(crate) fn allocate_mixer_arrays(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x4C0;
    let this = cpu.r[3] as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let banks_of = |g: &mut Guest| -> Result<u32> { g.u32(g.u32(field(0x74))?.wrapping_add(4)) };
    if g.u32(field(0x98))? == 0 {
        let size = banks_of(g)? << 2;
        let allocator = g.u32(0x8308_4184)?;
        let array = call(cpu, g, game, 0x825E_7458, FRAME, &[u64::from(allocator), u64::from(size), 0x10, 0xFFFF_FFFF_8216_DBBC])?;
        g.set_u32(field(0x98), array as u32)?;
    }
    if banks_of(g)? as i32 > 0 {
        let mut i = 0u32;
        loop {
            let array = g.u32(field(0x98))?;
            i = i.wrapping_add(1);
            g.set_u32(array.wrapping_add(4 * (i - 1)), 0)?;
            if i as i32 >= banks_of(g)? as i32 {
                break;
            }
        }
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for (count, bytes, request, out, name, to) in MIXER_BLOCKS {
        let size = g.u32(field(count))?.wrapping_mul(bytes);
        let (block, _) = dmix_allocate(cpu, g, game, sp, FRAME, size, request, out, 0xFFFF_FFFF_0000_0000 | u64::from(name))?;
        g.set_u32(field(to), block)?;
        if to == 0x9C && g.u32(field(0xA8))? as i32 > 0 {
            let mut i = 0u32;
            loop {
                let objects = g.u32(field(0x9C))?;
                g.set_u32(objects.wrapping_add(0x60 * i), 0x8231_6B84)?;
                i = i.wrapping_add(1);
                if i as i32 >= g.u32(field(0xA8))? as i32 {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// `sub_82484FE8(this)`: set up the audio manager's mixing. The 14 registered objects (`sub_828DED90`
/// with ids 0 to 13) go to `+0x290`, each existing one running its virtual 8; the snapshot mixer
/// (`sub_8294B918(this+4, desc)`, desc = {0, 14, the board allocator `[0x83036220]` + 4 (0 for
/// none)} at the frame's `+0x50`); the mix map file "data\audio/MixMapSK8.mxb" (`sub_8298ED88(name,
/// [0x830CFDBC] + 0x70, 0, 1, 16)`) kept at `+0x244`; then the mix map (`sub_8294BA18(this+4,
/// file)`), whose return r3 keeps.
pub(crate) fn set_up_mixing(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    for id in 0..14u32 {
        let object = call(cpu, g, game, 0x828D_ED90, FRAME, &[u64::from(id)])?;
        g.set_u32(this.wrapping_add(0x290 + 4 * id), object as u32)?;
    }
    for id in 0..14u32 {
        let object = g.u32(this.wrapping_add(0x290 + 4 * id))?;
        if object != 0 {
            let function = g.u32(g.u32(object)?.wrapping_add(8))?;
            call(cpu, g, game, function, FRAME, &[u64::from(object)])?;
        }
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let board = g.u32(0x830C_FEEC)?;
    let index = g.u32(0x8303_6220)?;
    let allocator = super::sounds::board_allocator(g, board, index)?;
    g.set_u32(sp + 0x50, 0)?;
    g.set_u32(sp + 0x54, 0xE)?;
    g.set_u32(sp + 0x58, if allocator == 0 { 0 } else { allocator.wrapping_add(4) })?;
    call(cpu, g, game, 0x8294_B918, FRAME, &[this_raw.wrapping_add(4), u64::from(sp + 0x50)])?;
    let maps = u64::from(g.u32(0x830C_FDBC)?) + 0x70;
    let file = call(cpu, g, game, 0x8298_ED88, FRAME, &[0xFFFF_FFFF_8224_CEC8, maps, 0, 1, 0x10])?;
    g.set_u32(this.wrapping_add(0x244), file as u32)?;
    call(cpu, g, game, 0x8294_BA18, FRAME, &[this_raw.wrapping_add(4), file]).map(drop)
}
