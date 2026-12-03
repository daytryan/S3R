//! Game-side audio ports, fifteenth batch: the kernel wrappers `ReleaseSemaphore`
//! (`sub_82EE2670`), `GetExitCodeThread` (`sub_82EE1FD0`), `CreateSemaphoreA` (`sub_82EE25D8`) and
//! the physical sub-heap's allocation (`sub_82EE2BB0`); the C runtime's `_fileno`
//! (`sub_82F5A4B8`), `_get_osfhandle` (`sub_82F5FD90`), `_wctomb_s_l` (`sub_82F627A0`) and
//! `strtoxl` (`sub_82F53178`); and the record reset (`sub_825DFC18`), the hashed name
//! (`sub_82B92E50`), the recent-event list (`sub_824A7980`, `sub_824A7B28`), the hash table rehash
//! (`sub_828AB430`), the board set constructor (`sub_82C0F2A8`), the timed slot release
//! (`sub_82495E20`), the unique tree insert (`sub_82B95118`), the voice picks (`sub_82971A78`,
//! `sub_82973958`), the listener routing (`sub_824A9AF0`), the level bank loading (`sub_824876F0`)
//! and the voice starts (`sub_824F3260`). Every `bl`, `bctrl` and tail branch goes through [`call`]
//! (callees that are not ported run interpreted); every register a callee reads is passed
//! explicitly with the value the original has there (the full 64 bits where the original passes an
//! entry register or a 64-bit sum on); frame scratch that a callee reads sits at the original's
//! frame addresses, and `sub_824A9AF0` stores its by-value records into the caller's frame as the
//! original does.

use super::sfx4::copy_block;
use super::{call, objects};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// Kernel imports: `NtReleaseSemaphore`, `ObReferenceObjectByHandle`, `ObDereferenceObject`,
/// `NtCreateSemaphore`, `NtAllocateVirtualMemory`.
const NT_RELEASE_SEMAPHORE: u32 = 0x82F9_D314;
const REFERENCE_BY_HANDLE: u32 = 0x82F9_CB94;
const DEREFERENCE: u32 = 0x82F9_CF74;
const NT_CREATE_SEMAPHORE: u32 = 0x82F9_D304;
const NT_ALLOCATE_VIRTUAL: u32 = 0x82F9_D224;
/// The last error from a status (`sub_82EE63B8`), the last error itself (`sub_82EE63B0`), a named
/// object's attributes (`sub_82EE78E8`), and the word holding the thread object type.
const STATUS_ERROR: u32 = 0x82EE_63B8;
const SET_LAST_ERROR: u32 = 0x82EE_63B0;
const OBJECT_ATTRIBUTES: u32 = 0x82EE_78E8;
const THREAD_TYPE: u32 = 0x8200_0764;

const ERRNO: u32 = 0x82F5_4200;
const DOSERRNO: u32 = 0x82F5_4238;
const INVALID_PARAMETER: u32 = 0x82F5_8630;
const MEMSET: u32 = 0x82F5_2040;
const MEMCPY: u32 = 0x82F5_2B30;
const ISCTYPE: u32 = 0x82F5_85E8;
/// The global locale pointer, and its address as `lis`/`addi` leave it.
const LOCALE: u32 = 0x82FB_58B8;
const LOCALE_ARG: u64 = 0xFFFF_FFFF_82FB_58B8;
/// The descriptor blocks (32 records of 0x48 bytes each) and the descriptor count.
const DESCRIPTORS: u32 = 0x830E_F8E0;
const DESCRIPTOR_COUNT: u32 = 0x830E_F8C8;
const EBADF: u32 = 9;
const EINVAL: u32 = 0x16;
const ERANGE: u32 = 0x22;
const EILSEQ: u32 = 0x2A;

const CLEAR_LIST: u32 = 0x82E1_85E8;
const NAME_HASH: u32 = 0x82B9_2B98;
const ALLOC_IN: u32 = 0x828A_AE90;
/// "xcore::eastl_alloc" as `lis`/`addi` leave it.
const EASTL_NAME: u64 = 0xFFFF_FFFF_822F_B850;
const ERASE_NODE: u32 = 0x824A_D898;
const PUSH_BACK: u32 = 0x824A_D4D8;
const POOL_FREE: u32 = 0x8242_D6D8;
const INLINE_TABLE: u32 = 0x8288_F890;
const FREE_BUCKETS: u32 = 0x82C1_0D90;
const FREE_LIST: u32 = 0x82C1_1340;
/// The board set's vtable and callback word, and the constants 1.0 and 2.0 it copies.
const BOARD_SET_VTABLE: u32 = 0x8232_1D14;
const BOARD_SET_CALLBACK: u64 = 0xFFFF_FFFF_82FD_5328;
const ONE: u32 = 0x8231_A844;
const TWO: u32 = 0x8206_0C50;
const BIND_TIMED: u32 = 0x8248_9A20;
const TIMED_FLAG: u32 = 0x8248_9A88;
const FREE_WITH_CHILDREN: u32 = 0x8248_36B8;
const SET_TIMEOUT: u32 = 0x8249_5D80;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const PREVIOUS: u32 = 0x82B0_EC60;
const INSERT_NODE: u32 = 0x82B9_5218;
const SUB_RECORD: u32 = 0x8297_11D0;
const PICK_SLOT: u32 = 0x8297_1890;
/// The 8-byte voice slots per sound id (u16 `+0` the last word seen, `+4` its repeat count), as
/// the `lis`/`addi` sum the pick passes on.
const VOICE_SLOTS: u32 = 0x8306_FDE0;
const VOICE_SLOTS_ARG: u64 = 0xFFFF_FFFF_8306_FDE0;
/// The eight 0xA4-byte voice records.
const VOICE_RECORDS: u32 = 0x8306_FFE8;
const NOTIFY_LAYOUT: u32 = 0x8297_47F0;
const NOTIFY_STEPS: u32 = 0x8297_32A0;
const REQUEST_READS: u32 = 0x8297_3408;
const RESET_RECORD: u32 = 0x8297_3740;
const RANGE: u32 = 0x824F_A160;
const ROUTE_NEAREST: u32 = 0x824F_2F08;
const ROUTE_LISTENER: u32 = 0x824F_8778;
/// The game's root object and the bank loader.
const ROOT: u32 = 0x830C_FDC4;
const LOADER: u32 = 0x830C_FDCC;
const LEVEL_STATE: u32 = 0x8248_7610;
const BIND_LEVEL: u32 = 0x82D1_4160;
const RELEASE_LISTED: u32 = 0x828E_B570;
const RESET_SLOTS: u32 = 0x8248_7408;
const ATTACH_ARCHIVE: u32 = 0x82A8_1F00;
const LEVEL_TO_STATE: u32 = 0x8248_74A8;
const FIELD_LIST: u32 = 0x82B6_CDF8;
const NODE_COUNT: u32 = 0x82B6_D848;
const RANDOM: u32 = 0x82A8_AF10;
const ARCHIVE_FIND: u32 = 0x82A8_23E8;
const QUEUE_BANK: u32 = 0x828D_C380;
/// The level's bank field, the two names per bank kind, the group word per bank, the bank budget.
const BANKS_KEY: u64 = 0xFAF1_8C29_FE10_A934;
const BANK_NAMES: u32 = 0x8302_D448;
const BANK_GROUPS: u32 = 0x8302_CEFC;
const BANK_BUDGET: u64 = 0x48_0000;
const COLLECT_ITEMS: u32 = 0x828E_B398;
const BIND_SOUND: u32 = 0x8248_CDC8;
const SET_RECORD_VALUE: u32 = 0x824E_0120;
const NEAREST: u32 = 0x824F_3A90;
/// The listener positions (0x220 bytes each, the vector at `+0x2F160`), a sound's priority field,
/// and 0.0.
const POSITIONS: u32 = 0x8308_3C38;
const PRIORITY_KEY: u64 = 0x0B59_50C0_1840_14C2;
const ZERO: u32 = 0x8216_5A10;

// ------------------------------------------------------------------ kernel wrappers

/// `sub_82EE2670(semaphore, count, previous)`: `ReleaseSemaphore`: `NtReleaseSemaphore`
/// (`0x82F9D314`) on the caller's three registers as they are; 1, or for a failing status the
/// last error from it (`sub_82EE63B8`) and 0.
pub(crate) fn release_semaphore(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let status = call(cpu, g, game, NT_RELEASE_SEMAPHORE, FRAME, &[])?;
    if (status as i32) < 0 {
        call(cpu, g, game, STATUS_ERROR, FRAME, &[status])?;
        return Ok(0);
    }
    Ok(1)
}

/// `sub_82EE1FD0(thread, code)`: `GetExitCodeThread`: the thread object by handle
/// (`ObReferenceObjectByHandle`, `0x82F9CB94`, type `[0x82000764]`, out on the frame at `+0x50`);
/// `code` = its `+0x140` once its byte `+7` says it has ended, else 0x103 (still active); the
/// object released (`ObDereferenceObject`, `0x82F9CF74`); 1. A failing status: the last error from
/// it (`sub_82EE63B8`) and 0.
pub(crate) fn exit_code_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, code: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let thread = cpu.r[3];
    let out = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let kind = g.u32(THREAD_TYPE)?;
    let status = call(cpu, g, game, REFERENCE_BY_HANDLE, FRAME, &[thread, u64::from(kind), u64::from(out)])?;
    if (status as i32) < 0 {
        call(cpu, g, game, STATUS_ERROR, FRAME, &[status])?;
        return Ok(0);
    }
    let object = g.u32(out)?;
    let value = if g.u32(object.wrapping_add(4))? as u8 != 0 { g.u32(object.wrapping_add(0x140))? } else { 0x103 };
    g.set_u32(code, value)?;
    call(cpu, g, game, DEREFERENCE, FRAME, &[u64::from(object)])?;
    Ok(1)
}

/// `sub_82EE25D8(attributes, initial, maximum, name)`: `CreateSemaphoreA`: for a name its object
/// attributes on the frame (`sub_82EE78E8`: the string at `+0x58`, the attributes at `+0x60`);
/// `NtCreateSemaphore` (`0x82F9D304`) into the handle word at `+0x50`; the last error 0xB7
/// (`ERROR_ALREADY_EXISTS`) for status 0x40000000, else 0 (`sub_82EE63B0`); the handle. A failing
/// status: the last error from it (`sub_82EE63B8`) and 0.
pub(crate) fn create_semaphore(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let (initial, maximum, name) = (cpu.r[4], cpu.r[5], cpu.r[6]);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let handle = sp.wrapping_add(0x50);
    let attributes = if name as u32 != 0 {
        let (attributes, string) = (sp.wrapping_add(0x60), sp.wrapping_add(0x58));
        call(cpu, g, game, OBJECT_ATTRIBUTES, FRAME, &[u64::from(attributes), u64::from(string), name])?
    } else {
        0
    };
    let status = call(cpu, g, game, NT_CREATE_SEMAPHORE, FRAME, &[u64::from(handle), attributes, initial, maximum])?;
    if (status as i32) < 0 {
        call(cpu, g, game, STATUS_ERROR, FRAME, &[status])?;
        return Ok(0);
    }
    let error = if status as u32 == 0x4000_0000 { 0xB7 } else { 0 };
    call(cpu, g, game, SET_LAST_ERROR, FRAME, &[error])?;
    Ok(u64::from(g.u32(handle)?))
}

/// The header after `header`: its u16 `+0` counts 16-byte units.
fn next_header(g: &Guest, header: u32) -> Result<u32> {
    Ok((u32::from(g.u16(header)?) << 4).wrapping_add(header))
}

/// `sub_82EE2BB0(this, heap, size, at)`: allocate `[size]` bytes from a physical sub-heap. The
/// first free block (list `+0x38`, linked by `+0`; address `+4`, size `+8`) big enough, and at `at`
/// when that is nonzero, is committed with its address in the frame word `+0x50` (through the hook
/// `this+0x584` when set, else `NtAllocateVirtualMemory`, `0x82F9D224`, type 0x60001000, protection
/// 4, `this+0x590`); the page budget `+0x30` drops by the size's high half and the largest-block
/// mark `+0x1C` is cleared when it was this block's size. The allocation's header takes its tag
/// and its link from the free header it is carved from: the cursor `+0x40` when that one ends at
/// the block, else the first free header from the previous block's end (or `+0x28`) on, below
/// `+0x2C`. The block shrinks, or when used up goes back to the spare nodes (`[+0x18] + 0x4C`, the
/// count `+0x34` down) and the cursor moves on; a cleared mark is recomputed from the list.
/// Returns the allocation, or 0 (nothing fits, a failed commit, no header found).
pub(crate) fn sub_heap_alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    let (this_raw, heap_raw, size_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let (r6, r7, r8, r9) = (cpu.r[6], cpu.r[7], cpu.r[8], cpu.r[9]);
    let (this, heap, size_at, wanted) = (this_raw as u32, heap_raw as u32, size_raw as u32, r6 as u32);
    let base_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let at = |offset: u32| heap.wrapping_add(offset);
    let head = at(0x38);
    let mut link = head;
    let mut prev = 0u32;
    let mut block = g.u32(head)?;
    if block == 0 {
        return Ok(0);
    }
    let size = g.u32(size_at)?;
    while g.u32(block.wrapping_add(8))? < size || (wanted != 0 && g.u32(block.wrapping_add(4))? != wanted) {
        prev = block;
        link = block;
        block = g.u32(block)?;
        if block == 0 {
            return Ok(0);
        }
    }
    let address = g.u32(block.wrapping_add(4))?;
    let hook = g.u32(this.wrapping_add(0x584))?;
    g.set_u32(base_at, address)?;
    let status = if hook != 0 {
        // The hook sees the caller's r6..r9 still in place and the block address in r10.
        call(cpu, g, game, hook, FRAME, &[this_raw, u64::from(base_at), size_raw, r6, r7, r8, r9, u64::from(address)])?
    } else {
        let protect = g.u32(this.wrapping_add(0x590))?;
        call(cpu, g, game, NT_ALLOCATE_VIRTUAL, FRAME, &[u64::from(base_at), size_raw, 0x6000_1000, 4, u64::from(protect)])?
    };
    if (status as i32) < 0 {
        return Ok(0);
    }
    let pages = u32::from(g.u16(size_at)?);
    let budget = g.u32(at(0x30))?;
    let largest = g.u32(at(0x1C))?;
    g.set_u32(at(0x30), budget.wrapping_sub(pages))?;
    if largest == g.u32(block.wrapping_add(8))? {
        g.set_u32(at(0x1C), 0)?;
    }
    let cursor = g.u32(at(0x40))?;
    let base = g.u32(base_at)?;
    let source = 'found: {
        if g.u8(cursor.wrapping_add(5))? & 0x10 != 0 && next_header(g, cursor)? == g.u32(block.wrapping_add(4))? {
            break 'found cursor;
        }
        let mut header = if prev == 0 {
            g.u32(at(0x28))?
        } else {
            g.u32(prev.wrapping_add(8))?.wrapping_add(g.u32(prev.wrapping_add(4))?)
        };
        if g.u8(header.wrapping_add(5))? & 0x10 != 0 {
            break 'found header;
        }
        let limit = g.u32(at(0x2C))?;
        loop {
            let last = header;
            header = next_header(g, header)?;
            if header >= limit || g.u16(header)? == 0 {
                if header != base {
                    return Ok(0);
                }
                break 'found last;
            }
            if g.u8(header.wrapping_add(5))? & 0x10 != 0 {
                break 'found header;
            }
        }
    };
    g.set_u8(source.wrapping_add(5), g.u8(source.wrapping_add(5))? & 0xEF)?;
    let had = g.u32(block.wrapping_add(8))?;
    let taken = g.u32(size_at)?;
    g.set_u32(block.wrapping_add(4), g.u32(block.wrapping_add(4))?.wrapping_add(taken))?;
    let left = had.wrapping_sub(g.u32(size_at)?);
    g.set_u32(block.wrapping_add(8), left)?;
    if left != 0 {
        g.set_u8(base.wrapping_add(5), 0x10)?;
        g.set_u32(at(0x40), base)?;
    } else {
        if g.u32(block.wrapping_add(4))? == g.u32(at(0x2C))? {
            g.set_u8(base.wrapping_add(5), 0x10)?;
            g.set_u32(at(0x40), base)?;
        } else {
            g.set_u8(base.wrapping_add(5), 0)?;
            g.set_u32(at(0x40), g.u32(at(0x28))?)?;
        }
        g.set_u32(link, g.u32(block)?)?;
        let spare = g.u32(g.u32(at(0x18))?.wrapping_add(0x4C))?;
        g.set_u32(block, spare)?;
        g.set_u32(g.u32(at(0x18))?.wrapping_add(0x4C), block)?;
        g.set_u32(block.wrapping_add(4), 0)?;
        g.set_u32(block.wrapping_add(8), 0)?;
        g.set_u32(at(0x34), g.u32(at(0x34))?.wrapping_sub(1))?;
    }
    let tag = g.u8(source.wrapping_add(4))?;
    let free = g.u8(base.wrapping_add(5))? & 0x10;
    g.set_u8(base.wrapping_add(4), tag)?;
    let units = (g.u32(size_at)? >> 4) & 0xFFFF;
    g.set_u16(base, units as u16)?;
    g.set_u16(base.wrapping_add(2), g.u16(source)?)?;
    if free == 0 {
        g.set_u16((units << 4).wrapping_add(base).wrapping_add(2), units as u16)?;
    }
    if g.u32(at(0x1C))? == 0 {
        let mut node = g.u32(head)?;
        while node != 0 {
            let size = g.u32(node.wrapping_add(8))?;
            if size >= g.u32(at(0x1C))? {
                g.set_u32(at(0x1C), size)?;
            }
            node = g.u32(node)?;
        }
    }
    Ok(u64::from(base))
}

// ------------------------------------------------------------------ the C runtime

/// The byte at `p` is `x` or `X`.
fn x_at(g: &Guest, p: u32) -> Result<bool> {
    Ok(matches!(g.u8(p)?, b'x' | b'X'))
}

/// For `sub_82F5A4B8`, `sub_82F5FD90`, `sub_82F627A0` and `sub_82F53178`: `errno` = `code`
/// (`sub_82F54200`), then the invalid-parameter handler (`sub_82F58630`) with all five arguments 0.
fn invalid(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, code: u32, frame: u32) -> Result<()> {
    let errno = call(cpu, g, game, ERRNO, frame, &[])? as u32;
    g.set_u32(errno, code)?;
    call(cpu, g, game, INVALID_PARAMETER, frame, &[0, 0, 0, 0, 0]).map(drop)
}

/// `sub_82F5A4B8(stream)`: `_fileno`: the stream's `+0x10`; for none `EINVAL` and the
/// invalid-parameter handler (`sub_82F54200`, `sub_82F58630`) and -1.
pub(crate) fn fileno(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, stream: u32) -> Result<u64> {
    const FRAME: u32 = 0x60;
    if stream != 0 {
        return Ok(u64::from(g.u32(stream.wrapping_add(0x10))?));
    }
    invalid(cpu, g, game, EINVAL, FRAME)?;
    Ok(u64::MAX)
}

/// `sub_82F5FD90(fd)`: `_get_osfhandle`: the OS handle (`+0`) of an open descriptor (bit 0 of the
/// byte `+4` of its 0x48-byte record in block `[0x830EF8E0 + 4 * (fd >> 5)]`, `fd` below the count
/// `[0x830EF8C8]`); otherwise `_doserrno` 0 (`sub_82F54238`), `errno` EBADF (`sub_82F54200`) and -1,
/// with the invalid-parameter handler (`sub_82F58630`) unless `fd` is -2.
pub(crate) fn get_osfhandle(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd: u32) -> Result<u64> {
    const FRAME: u32 = 0x60;
    if fd as i32 == -2 {
        let doserrno = call(cpu, g, game, DOSERRNO, FRAME, &[])? as u32;
        g.set_u32(doserrno, 0)?;
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, EBADF)?;
        return Ok(u64::MAX);
    }
    if fd as i32 >= 0 && fd < g.u32(DESCRIPTOR_COUNT)? {
        let block = g.u32(DESCRIPTORS.wrapping_add((fd >> 5) << 2))?;
        let record = block.wrapping_add((fd & 31) * 0x48);
        if g.u8(record.wrapping_add(4))? & 1 != 0 {
            return Ok(u64::from(g.u32(record)?));
        }
    }
    let doserrno = call(cpu, g, game, DOSERRNO, FRAME, &[])? as u32;
    g.set_u32(doserrno, 0)?;
    invalid(cpu, g, game, EBADF, FRAME)?;
    Ok(u64::MAX)
}

/// `sub_82F627A0(written, out, size, wc, locale)`: `_wctomb_s_l` in the C locale. No buffer with
/// a size: `written` = 0 and 0. Otherwise `written` = -1 first; a size above 0x7FFFFFFF is
/// `EINVAL` (with the invalid-parameter handler); a character above 0xFF clears the buffer
/// (`memset`, `sub_82F52040`) and is `EILSEQ` (`errno` set and read back); a buffer of size 0 is
/// `ERANGE`; else the byte is written and `written` = 1, 0.
pub(crate) fn wctomb_s(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let (written, out_raw, size_raw, wc) = (cpu.r[3] as u32, cpu.r[4], cpu.r[5], cpu.r[6] as u32);
    let (out, size) = (out_raw as u32, size_raw as u32);
    if out == 0 && size != 0 {
        if written != 0 {
            g.set_u32(written, 0)?;
        }
        return Ok(0);
    }
    if written != 0 {
        g.set_u32(written, u32::MAX)?;
    }
    if size > 0x7FFF_FFFF {
        invalid(cpu, g, game, EINVAL, FRAME)?;
        return Ok(u64::from(EINVAL));
    }
    if wc & 0xFFFF > 0xFF {
        if out != 0 && size != 0 {
            call(cpu, g, game, MEMSET, FRAME, &[out_raw, 0, size_raw])?;
        }
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, EILSEQ)?;
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        return Ok(u64::from(g.u32(errno)?));
    }
    if out != 0 {
        if size == 0 {
            invalid(cpu, g, game, ERANGE, FRAME)?;
            return Ok(u64::from(ERANGE));
        }
        g.set_u8(out, wc as u8)?;
    }
    if written != 0 {
        g.set_u32(written, 1)?;
    }
    Ok(0)
}

/// `sub_82F53178(text, end, base, flags)`: `strtoxl` in the global locale (`[0x82FB58B8]`). `end`
/// (when given) is set to `text` first. White space is skipped (bit 8 of the ctype table `+0xC8`,
/// or `_isctype_l`, `sub_82F585E8`, when `+0xAC` says multibyte), then a sign (flag 2 for minus),
/// then the base: 0 takes it from a `0` (8) or `0x` (16) prefix, 16 skips an `0x`. Digits set flag
/// 8 and accumulate; past 0xFFFFFFFF flag 4 is set and the rest only read (when `end` is wanted).
/// No digits: 0 and `end` = `text`. Out of range (flag 4, or signed beyond 0x7FFFFFFF, negative
/// beyond 0x80000000): `ERANGE` and the bound (flag 1 unsigned: -1; else 0x7FFFFFFF or
/// 0x80000000). `end` gets the first unread character; a minus negates (all 64 bits). No text or a
/// bad base: `EINVAL`, the invalid-parameter handler and 0.
pub(crate) fn strtoxl(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    let (text, end, mut base, mut flags) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32 as i32, cpu.r[6] as u32);
    if end != 0 {
        g.set_u32(end, text)?;
    }
    if text == 0 || (base != 0 && !(2..=0x24).contains(&base)) {
        invalid(cpu, g, game, EINVAL, FRAME)?;
        return Ok(0);
    }
    let mut c = g.u8(text)?;
    let mut p = text.wrapping_add(1);
    let mut locale = g.u32(LOCALE)?;
    loop {
        let space = if g.u32(locale.wrapping_add(0xAC))? as i32 > 1 {
            let found = call(cpu, g, game, ISCTYPE, FRAME, &[u64::from(c), 8, LOCALE_ARG])? as u32;
            locale = g.u32(LOCALE)?;
            found
        } else {
            u32::from(g.u16(g.u32(locale.wrapping_add(0xC8))?.wrapping_add(u32::from(c) << 1))?) & 8
        };
        if space == 0 {
            break;
        }
        c = g.u8(p)?;
        p = p.wrapping_add(1);
    }
    if c as i8 == 0x2D {
        flags |= 2;
    }
    if c as i8 == 0x2D || c as i8 == 0x2B {
        c = g.u8(p)?;
        p = p.wrapping_add(1);
    }
    if base < 0 || base == 1 || base > 0x24 {
        if end != 0 {
            g.set_u32(end, text)?;
        }
        return Ok(0);
    }
    let mut prefix = base == 0x10;
    if base == 0 {
        if c as i8 != 0x30 {
            base = 10;
        } else if x_at(g, p)? {
            base = 0x10;
            prefix = true;
        } else {
            base = 8;
        }
    }
    if prefix && c as i8 == 0x30 && x_at(g, p)? {
        p = p.wrapping_add(1);
        c = g.u8(p)?;
        p = p.wrapping_add(1);
    }
    let base = base as u32;
    let table = g.u32(locale.wrapping_add(0xC8))?;
    let max = u32::MAX / base;
    let mut num = 0u64;
    loop {
        let class = g.u16(table.wrapping_add(u32::from(c) << 1))?;
        let signed = i64::from(c as i8);
        let digit: i64 = if class & 4 != 0 {
            signed - 0x30
        } else if class & 0x103 != 0 {
            (if (0x61..=0x7A).contains(&signed) { signed - 0x20 } else { signed }) - 0x37
        } else {
            break;
        };
        let digit = digit as u64;
        if digit as u32 >= base {
            break;
        }
        flags |= 8;
        let low = num as u32;
        if low < max || (low == max && digit as u32 <= u32::MAX % base) {
            num = (i64::from(low as i32) * i64::from(base as i32)) as u64;
            num = num.wrapping_add(digit);
        } else {
            flags |= 4;
            if end == 0 {
                break;
            }
        }
        c = g.u8(p)?;
        p = p.wrapping_add(1);
    }
    let mut stop = p.wrapping_sub(1);
    let beyond = if flags & 2 != 0 { num as u32 > 0x8000_0000 } else { num as u32 > 0x7FFF_FFFF };
    if flags & 8 == 0 {
        if end != 0 {
            stop = text;
        }
        num = 0;
    } else if flags & 4 != 0 || (flags & 1 == 0 && beyond) {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, ERANGE)?;
        num = if flags & 1 != 0 {
            u64::MAX
        } else if flags & 2 != 0 {
            0xFFFF_FFFF_8000_0000
        } else {
            0x7FFF_FFFF
        };
    }
    if end != 0 {
        g.set_u32(end, stop)?;
    }
    Ok(if flags & 2 != 0 { num.wrapping_neg() } else { num })
}

// ------------------------------------------------------------------ small records

/// `sub_825DFC18(this)`: reset a record: `+0x18`, `+0x1C`, `+0x20`, `+0`, `+4` to -1, the list at
/// `+8` cleared (`sub_82E185E8`), the bytes `+0x26..+0x2A` zeroed.
pub(crate) fn reset_record(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = raw as u32;
    for offset in [0x18, 0x1C, 0x20, 0, 4] {
        g.set_u32(this.wrapping_add(offset), u32::MAX)?;
    }
    call(cpu, g, game, CLEAR_LIST, FRAME, &[raw.wrapping_add(8)])?;
    for offset in 0x26..0x2A {
        g.set_u8(this.wrapping_add(offset), 0)?;
    }
    Ok(())
}

/// `sub_82B92E50(this, text)`: a hashed name: `+0` = 0, then for a non-empty `text` the hash of its
/// bytes (`sub_82B92B98(text, length)`). Returns `this` (all 64 bits).
pub(crate) fn hashed_name(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, text_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let (this, text) = (raw as u32, text_raw as u32);
    g.set_u32(this, 0)?;
    if text != 0 && g.u8(text)? != 0 {
        let mut length = 1u32;
        while g.u8(text.wrapping_add(length))? != 0 {
            length += 1;
        }
        let hash = call(cpu, g, game, NAME_HASH, FRAME, &[text_raw, u64::from(length)])?;
        g.set_u32(this, hash as u32)?;
    }
    Ok(raw)
}

/// `sub_824A7980(this, event)`: push a copy of the 20-byte `event` at the front of the recent list
/// at `+0x1BE40` (a 0x1C-byte node from `sub_828AAE90(0x1C, 0xE, "xcore::eastl_alloc", 0)`, its
/// payload `+8` skipped when the node is -8; linked before the first node, the size `+0x1BE48`
/// up); past 10 the last node is erased (`sub_824AD898`).
pub(crate) fn push_recent_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, event: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let list_raw = raw.wrapping_add(0x1BE40);
    let list = list_raw as u32;
    let first = g.u32(list)?;
    let node = call(cpu, g, game, ALLOC_IN, FRAME, &[0x1C, 0xE, EASTL_NAME, 0])? as u32;
    if node.wrapping_add(8) != 0 {
        for i in 0..5 {
            let word = g.u32(event.wrapping_add(4 * i))?;
            g.set_u32(node.wrapping_add(8 + 4 * i), word)?;
        }
    }
    g.set_u32(node, first)?;
    g.set_u32(node.wrapping_add(4), g.u32(first.wrapping_add(4))?)?;
    g.set_u32(g.u32(first.wrapping_add(4))?, node)?;
    g.set_u32(first.wrapping_add(4), node)?;
    g.set_u32(list.wrapping_add(8), g.u32(list.wrapping_add(8))?.wrapping_add(1))?;
    if g.u32((raw as u32).wrapping_add(0x1BE48))? > 10 {
        let last = g.u32(list.wrapping_add(4))?;
        call(cpu, g, game, ERASE_NODE, FRAME, &[list_raw, u64::from(last)])?;
    }
    Ok(())
}

/// `sub_824A7B28(this, event)`: take `event` (kind `+0`, u16 `+4`, word `+8`) off the recent list
/// at `+0x1BE40`: the first node whose payload (copied to the frame at `+0x60`) has the kind and
/// the u16 or the word is erased (`sub_824AD898`), after (kind, `event+8`) is queued on the list
/// `+0x1BE50` (`sub_824AD4D8`, the pair on the frame at `+0x50`) unless that word is -1. With none,
/// unless the kind is 0x62 or 0x63, the pending pairs `+0x1BD2C`/`+0x1BD30` and
/// `+0x1BD38`/`+0x1BD3C` (both firsts set) are queued on `+0x1BE50` and `+0x1BE60` and cleared
/// (0, 0, -1, -1).
pub(crate) fn retire_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, event: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (pair, payload) = (sp.wrapping_add(0x50), sp.wrapping_add(0x60));
    let anchor_raw = raw.wrapping_add(0x1BE40);
    let anchor = anchor_raw as u32;
    let mut node = g.u32(anchor)?;
    if node != anchor {
        let kind = g.u32(event)?;
        loop {
            for i in 0..5 {
                let word = g.u32(node.wrapping_add(8 + 4 * i))?;
                g.set_u32(payload.wrapping_add(4 * i), word)?;
            }
            let head = g.u32(payload)?;
            if head == kind
                && (g.u16(payload.wrapping_add(4))? == g.u16(event.wrapping_add(4))?
                    || g.u32(payload.wrapping_add(8))? == g.u32(event.wrapping_add(8))?)
            {
                let value = g.u32(event.wrapping_add(8))?;
                if value != u32::MAX {
                    g.set_u32(pair, head)?;
                    g.set_u32(pair.wrapping_add(4), value)?;
                    call(cpu, g, game, PUSH_BACK, FRAME, &[raw.wrapping_add(0x1BE50), u64::from(pair)])?;
                }
                let next = g.u32(node)?;
                let target = g.u32(next.wrapping_add(4))?;
                call(cpu, g, game, ERASE_NODE, FRAME, &[anchor_raw, u64::from(target)])?;
                return Ok(());
            }
            node = g.u32(node)?;
            if node == anchor {
                break;
            }
        }
    }
    let kind = g.u32(event)?;
    if kind == 0x63 || kind == 0x62 {
        return Ok(());
    }
    let first = g.u32(at(0x1BD2C))?;
    if first == 0 {
        return Ok(());
    }
    if g.u32(at(0x1BD38))? == 0 {
        return Ok(());
    }
    g.set_u32(pair, first)?;
    g.set_u32(pair.wrapping_add(4), g.u32(at(0x1BD30))?)?;
    call(cpu, g, game, PUSH_BACK, FRAME, &[raw.wrapping_add(0x1BE50), u64::from(pair)])?;
    g.set_u32(pair, g.u32(at(0x1BD38))?)?;
    g.set_u32(pair.wrapping_add(4), g.u32(at(0x1BD3C))?)?;
    call(cpu, g, game, PUSH_BACK, FRAME, &[raw.wrapping_add(0x1BE60), u64::from(pair)])?;
    g.set_u32(at(0x1BD2C), 0)?;
    g.set_u32(at(0x1BD38), 0)?;
    g.set_u32(at(0x1BD30), u32::MAX)?;
    g.set_u32(at(0x1BD3C), u32::MAX)
}

/// `sub_828AB430(table, count)`: rehash into `count` buckets: the new array `+0x38` cleared
/// (`memset`, `sub_82F52040`) with an end marker -1 after it; every node of the old buckets `+4`
/// (`+8` of them) moved to the front of bucket `hash % count` (node: hash `+0`, next `+8`); the old
/// array given back to the pool `+0x1C` (`sub_8242D6D8`) when there were more than one and it is
/// not the new one; then `+8` = count and `+4` = the new array.
pub(crate) fn rehash(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, count: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let buckets = g.u32(at(0x38))?;
    let bytes = count << 2;
    call(cpu, g, game, MEMSET, FRAME, &[u64::from(buckets), 0, u64::from(bytes)])?;
    g.set_u32(bytes.wrapping_add(buckets), u32::MAX)?;
    if g.u32(at(8))? != 0 {
        let mut index = 0u32;
        loop {
            let offset = index << 2;
            let mut node = g.u32(g.u32(at(4))?.wrapping_add(offset))?;
            while node != 0 {
                let hash = g.u32(node)?;
                let next = g.u32(node.wrapping_add(8))?;
                let quotient = hash.checked_div(count).unwrap_or(0);
                g.set_u32(g.u32(at(4))?.wrapping_add(offset), next)?;
                let slot = (hash.wrapping_sub(quotient.wrapping_mul(count)) << 2).wrapping_add(buckets);
                g.set_u32(node.wrapping_add(8), g.u32(slot)?)?;
                g.set_u32(slot, node)?;
                node = g.u32(g.u32(at(4))?.wrapping_add(offset))?;
            }
            index = index.wrapping_add(1);
            if index >= g.u32(at(8))? {
                break;
            }
        }
    }
    let old = g.u32(at(4))?;
    if g.u32(at(8))? > 1 && old != g.u32(at(0x38))? {
        call(cpu, g, game, POOL_FREE, FRAME, &[raw.wrapping_add(0x1C), u64::from(old)])?;
    }
    g.set_u32(at(8), count)?;
    g.set_u32(at(4), buckets)
}

/// `sub_82C0F2A8(this)`: construct a board set: vtable 0x82321D14, `+4..+0x1D` cleared, the inline
/// table at `+0x20` (`sub_8288F890`); `+0x2E8..+0x31C`: 1.0 and 2.0 (from the constants at
/// 0x8231A844 and 0x82060C50) at `+0x2FC`/`+0x300`, 1 and the callback 0x82FD5328 at
/// `+0x2F4`/`+0x2F0`, the ring `+0x320..+0x328` over `+0x330..+0x3B0`, the list `+0x30C` empty; the
/// buckets `+0x2EC` released (`sub_82C10D90`) and the list freed (`sub_82C11340`) and emptied, and
/// `+0x31C` = -1. Returns `this` (all 64 bits).
pub(crate) fn construct_board_set(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(4), 0)?;
    g.set_u32(this, BOARD_SET_VTABLE)?;
    for offset in [8, 0xC, 0x10, 0x18] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u8(at(0x1C), 0)?;
    g.set_u8(at(0x1D), 0)?;
    call(cpu, g, game, INLINE_TABLE, FRAME, &[raw.wrapping_add(0x20)])?;
    g.set_u32(at(0x2E8), 0)?;
    g.set_u32(at(0x304), 0)?;
    let (one, two) = (g.u32(ONE)?, g.u32(TWO)?);
    g.set_u32(at(0x2FC), one)?;
    g.set_u32(at(0x300), two)?;
    g.set_u32(at(0x2F4), 1)?;
    g.set_u32(at(0x2F0), BOARD_SET_CALLBACK as u32)?;
    for offset in [0x2F8, 0x304, 0x30C, 0x310, 0x314] {
        g.set_u32(at(offset), 0)?;
    }
    for (offset, value) in [(0x30C, at(0x30C)), (0x310, at(0x30C)), (0x324, at(0x330)), (0x320, at(0x330)), (0x328, at(0x3B0))] {
        g.set_u32(at(offset), value)?;
    }
    let (ring_end, list) = (raw.wrapping_add(0x3B0), raw.wrapping_add(0x30C));
    call(cpu, g, game, FREE_BUCKETS, FRAME, &[raw.wrapping_add(0x2EC), ring_end, 1, BOARD_SET_CALLBACK])?;
    call(cpu, g, game, FREE_LIST, FRAME, &[list])?;
    for (offset, value) in [(0x30C, at(0x30C)), (0x310, at(0x30C)), (0x314, 0), (0x31C, u32::MAX)] {
        g.set_u32(at(offset), value)?;
    }
    Ok(raw)
}

/// `sub_82495E20(this, key)`: release the timed slots of the collection bound by `key`
/// (`sub_82489A20`, on the frame at `+0x50`; nothing without one): with its id (`[+4]`'s `+8`) and
/// its flag (`sub_82489A88`), each of the ten 0x20-byte slots from `+0x20` (key `+0`, kind `+8`,
/// id `+0xC`, object `+0x10`, bytes `+0x18`, `+0x19`) of kind 5 (for a nonzero id) and then of kind
/// 2 (for a set flag) with that id has its object freed (`sub_824836B8`) and cleared, its bytes
/// cleared and its key's timeout reset (`sub_82495D80(this, key)`). The collection is released
/// (`sub_82B69978`).
pub(crate) fn release_timed_slots(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, key: u64) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let binding = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    call(cpu, g, game, BIND_TIMED, FRAME, &[u64::from(binding), key])?;
    let collection = g.u32(binding)?;
    if collection == 0 {
        return Ok(());
    }
    let id = g.u32(g.u32(binding.wrapping_add(4))?.wrapping_add(8))?;
    let flag_at = call(cpu, g, game, TIMED_FLAG, FRAME, &[u64::from(binding)])? as u32;
    let flag = g.u32(flag_at)?;
    let mut slot = (raw as u32).wrapping_add(0x30);
    for _ in 0..10 {
        for (wanted, kind) in [(id != 0, 5), (flag != 0, 2)] {
            if wanted && g.u32(slot.wrapping_sub(8))? == kind && g.u32(slot.wrapping_sub(4))? == id {
                let object = g.u32(slot)?;
                if object != 0 {
                    call(cpu, g, game, FREE_WITH_CHILDREN, FRAME, &[u64::from(object)])?;
                    g.set_u32(slot, 0)?;
                }
                let slot_key = g.u64(slot.wrapping_sub(0x10))?;
                g.set_u8(slot.wrapping_add(9), 0)?;
                g.set_u8(slot.wrapping_add(8), 0)?;
                call(cpu, g, game, SET_TIMEOUT, FRAME, &[raw, slot_key])?;
            }
        }
        slot = slot.wrapping_add(0x20);
    }
    call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(collection)]).map(drop)
}

/// `sub_82B95118(out, tree, key)`: insert the word at `key` into the unique tree `tree` (anchor
/// `+4`, leftmost `+8`, root `+0xC`; nodes: `+0` right, `+4` left, `+0x10` key): down to a leaf,
/// the predecessor checked (`sub_82B0EC60`) when it went left (not past the leftmost); a smaller
/// key there means a new node (`sub_82B95218(frame +0x50, tree, leaf, key, 0)`): (node, 1) into
/// `out`, else (that node, 0). Returns `out` (all 64 bits).
pub(crate) fn insert_unique(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let (out_raw, tree_raw, key_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let (out, tree, key_at) = (out_raw as u32, tree_raw as u32, key_raw as u32);
    let made = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let mut node = g.u32(tree.wrapping_add(0xC))?;
    let mut leaf = tree_raw.wrapping_add(4);
    let mut left = true;
    if node != 0 {
        let key = g.u32(key_at)?;
        while node != 0 {
            leaf = u64::from(node);
            left = key < g.u32(node.wrapping_add(0x10))?;
            node = g.u32(node.wrapping_add(if left { 4 } else { 0 }))?;
        }
    }
    let mut found = leaf;
    let insert = if left && leaf as u32 == g.u32(tree.wrapping_add(8))? {
        true
    } else {
        if left {
            found = call(cpu, g, game, PREVIOUS, FRAME, &[leaf])?;
        }
        g.u32((found as u32).wrapping_add(0x10))? < g.u32(key_at)?
    };
    if insert {
        call(cpu, g, game, INSERT_NODE, FRAME, &[u64::from(made), tree_raw, leaf, key_raw, 0])?;
        let node = g.u32(made)?;
        g.set_u8(out.wrapping_add(4), 1)?;
        g.set_u32(out, node)?;
    } else {
        g.set_u32(out, found as u32)?;
        g.set_u8(out.wrapping_add(4), 0)?;
    }
    Ok(out_raw)
}

// ------------------------------------------------------------------ voices

/// `sub_82971A78(id)`: a voice slot for sound `id` (`sub_82971890`): when its slot entry
/// (`0x8306FDE0 + 8 * id`, u16 not 0xFFFF) has a matching sub-record (`sub_829711D0`) with flag 0x10
/// at `+0xA`, the allowed list after the record's variable header (sized by the bytes `+6`, `+7`,
/// `+8` and flag 8) goes as (its count byte, the list + 2) on the frame at `+0x50`; a negative
/// answer, or no such record, falls back to `sub_82971890(0, id)`.
pub(crate) fn pick_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let allowed = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let slot = (id_raw as u32) << 3;
    g.set_u32(allowed, 0)?;
    g.set_u32(allowed.wrapping_add(4), 0)?;
    if g.u16(slot.wrapping_add(VOICE_SLOTS))? != 0xFFFF {
        let record = call(cpu, g, game, SUB_RECORD, FRAME, &[u64::from(slot).wrapping_add(VOICE_SLOTS_ARG)])? as u32;
        if record != 0 {
            let flags = g.u8(record.wrapping_add(0xA))?;
            if flags & 0x10 != 0 {
                let (wide, rows, columns) = (
                    u32::from(g.u8(record.wrapping_add(7))?),
                    u32::from(g.u8(record.wrapping_add(8))?),
                    u32::from(g.u8(record.wrapping_add(6))?),
                );
                let words = (wide + 7) >> 3;
                let mut list = (3 * ((rows >> 4) + 1) & !3)
                    .wrapping_add((2 * words * columns + 3) & !3)
                    .wrapping_add((2 * columns + 3) & !3)
                    .wrapping_add((3 * (wide + 1)) & !3)
                    .wrapping_add(record)
                    .wrapping_add(0xC);
                if flags & 8 != 0 {
                    list = ((2 * columns + 7) & !3).wrapping_add(list);
                }
                let count = g.u8(list)?;
                g.set_u32(allowed.wrapping_add(4), list.wrapping_add(2))?;
                g.set_u32(allowed, u32::from(count))?;
                let pick = call(cpu, g, game, PICK_SLOT, FRAME, &[u64::from(allowed), id_raw])?;
                if pick as i32 >= 0 {
                    return Ok(pick);
                }
            }
        }
    }
    call(cpu, g, game, PICK_SLOT, FRAME, &[0, id_raw])
}

/// `sub_82973958(id)`: refresh voice record `id` (below 8; 0xA4-byte records at `0x8306FFE8`,
/// active byte `+9`): the word `[[+0xC]]` on the frame at `+0x50` goes through the layout
/// notification (`sub_829747F0(word, [+0], byte +8, +0xC)`), the step notification
/// (`sub_829732A0(word, [+0], [+4])`) and the read requests (`sub_82973408([+0], [+4], word)`);
/// the slot entry `0x8306FDE0 + 8 * id` counts the same u16 again or restarts at 1 with the new
/// word. The record is reset (`sub_82973740`) either way; returns the byte `+2` of `[+4]` over 4
/// (0 when not active).
pub(crate) fn refresh_voice_record(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let id = id_raw as u32;
    let word = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let mut quarter = 0;
    if id < 8 {
        let record = id.wrapping_mul(0xA4).wrapping_add(VOICE_RECORDS);
        if g.u8(record.wrapping_add(9))? != 0 {
            let layout = g.u32(record)?;
            let blocks = g.u32(record.wrapping_add(0xC))?;
            let kind = g.u8(record.wrapping_add(8))?;
            g.set_u32(word, g.u32(blocks)?)?;
            call(cpu, g, game, NOTIFY_LAYOUT, FRAME, &[u64::from(word), u64::from(layout), u64::from(kind), u64::from(blocks)])?;
            let (layout, block) = (g.u32(record)?, g.u32(record.wrapping_add(4))?);
            call(cpu, g, game, NOTIFY_STEPS, FRAME, &[u64::from(word), u64::from(layout), u64::from(block)])?;
            let (block, layout) = (g.u32(record.wrapping_add(4))?, g.u32(record)?);
            call(cpu, g, game, REQUEST_READS, FRAME, &[u64::from(layout), u64::from(block), u64::from(word)])?;
            let block = g.u32(record.wrapping_add(4))?;
            let slot = (id << 3).wrapping_add(VOICE_SLOTS);
            let seen = g.u16(word)?;
            quarter = g.u8(block.wrapping_add(2))? >> 2;
            if seen == g.u16(slot)? {
                g.set_u32(slot.wrapping_add(4), g.u32(slot.wrapping_add(4))?.wrapping_add(1))?;
            } else {
                let value = g.u32(word)?;
                g.set_u32(slot.wrapping_add(4), 1)?;
                g.set_u32(slot, value)?;
            }
        }
    }
    call(cpu, g, game, RESET_RECORD, FRAME, &[id_raw])?;
    Ok(u64::from(quarter))
}

/// For `sub_824A9AF0`: a listener node's range (`sub_824FA160(node)`), back in `f1`.
fn listener_range(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, node: u32, frame: u32) -> Result<f64> {
    call(cpu, g, game, RANGE, frame, &[u64::from(node)])?;
    Ok(cpu.f[1])
}

/// `sub_824A9AF0(first: r3..r7, second: r8..r10 + the caller's frame)`: route by the nearest
/// target. The two by-value records are stored to their home slots in the caller's frame
/// (`+0x10..+0x38` and `+0x40..+0x58`). Of the first list's (`[[0x830CFDC4] + 0x2A4] + 0x10`, linked
/// by `+4`) active entries (`+0x34`) the lowest `+0x94` wins, of the second list's (`+0x2C4`) active
/// unmuted (`+0x48` zero) ones the lowest range (`sub_824FA160`). The first list's winner goes to
/// `sub_824F2F08` unless the second's is at least as near (`sub_824F8778`); with only the second's,
/// that one gets the record homes themselves, otherwise the winner gets copies on this frame
/// (`+0x50`, 0x28 bytes; `+0x80`, 0x38 bytes by `memcpy`, `sub_82F52B30`).
pub(crate) fn route_nearest(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let entry = cpu.r[1] as u32;
    let sp = entry.wrapping_sub(FRAME);
    let (first_home, second_home) = (entry.wrapping_add(0x10), entry.wrapping_add(0x40));
    for i in 0..5 {
        g.set_u64(first_home.wrapping_add(8 * i), cpu.r[3 + i as usize])?;
    }
    for i in 0..3 {
        g.set_u64(second_home.wrapping_add(8 * i), cpu.r[8 + i as usize])?;
    }
    let root = g.u32(ROOT)?;
    let first_list = g.u32(root.wrapping_add(0x2A4))?;
    let mut nearest = 0u32;
    if first_list != 0 {
        let mut node = g.u32(first_list.wrapping_add(0x10))?;
        while node != 0 {
            if g.u8(node.wrapping_add(0x34))? != 0
                && (nearest == 0 || fp::load_single(g, node.wrapping_add(0x94))? < fp::load_single(g, nearest.wrapping_add(0x94))?)
            {
                nearest = node;
            }
            node = g.u32(node.wrapping_add(4))?;
        }
    }
    let second_list = g.u32(root.wrapping_add(0x2C4))?;
    let mut listener = 0u32;
    if second_list != 0 {
        let mut node = g.u32(second_list.wrapping_add(0x10))?;
        while node != 0 {
            if g.u8(node.wrapping_add(0x34))? != 0 && g.u8(node.wrapping_add(0x48))? == 0 {
                if listener == 0 {
                    listener = node;
                } else {
                    let mine = listener_range(cpu, g, game, node, FRAME)?;
                    if mine < listener_range(cpu, g, game, listener, FRAME)? {
                        listener = node;
                    }
                }
            }
            node = g.u32(node.wrapping_add(4))?;
        }
    }
    if nearest == 0 {
        if listener == 0 || second_list == 0 {
            return Ok(());
        }
        let homes = [u64::from(listener), u64::from(first_home), u64::from(second_home)];
        return call(cpu, g, game, ROUTE_LISTENER, FRAME, &homes).map(drop);
    }
    let to_nearest = listener == 0 || {
        let range = listener_range(cpu, g, game, listener, FRAME)?;
        fp::load_single(g, nearest.wrapping_add(0x94))? < range
    };
    let (target, best, list) =
        if to_nearest { (ROUTE_NEAREST, nearest, first_list) } else { (ROUTE_LISTENER, listener, second_list) };
    if list == 0 {
        return Ok(());
    }
    let (first_copy, second_copy) = (sp.wrapping_add(0x50), sp.wrapping_add(0x80));
    call(cpu, g, game, MEMCPY, FRAME, &[u64::from(second_copy), u64::from(second_home), 0x38])?;
    for i in 0..10 {
        let word = g.u32(first_home.wrapping_add(4 * i))?;
        g.set_u32(first_copy.wrapping_add(4 * i), word)?;
    }
    call(cpu, g, game, target, FRAME, &[u64::from(best), u64::from(first_copy), u64::from(second_copy)]).map(drop)
}

// ------------------------------------------------------------------ level banks

/// `sub_824876F0(this, when)`: start loading the level's banks. Unless the level state
/// (`sub_82487610`) is 4: `when` (the caller's r4, all 64 bits) to `+0x370`; the level collection
/// bound on the frame at `+0x70` (`sub_82D14160`); the listed objects of `[[0x830CFDC4] + 0x1E8]`
/// released (`sub_828EB570`); the slots reset (`sub_82487408`); the archive `+0x248` attached on
/// the frame at `+0x80` (`sub_82A81F00`, `+0x84` cleared first); state 2. With nothing pending
/// there (`+0x1C`) and a level-to-state (`sub_824874A8`) of at most 1: state 3, the nine loaded
/// flags `+0x450` cleared, and the banks of the field `0xFAF18C29FE10A934` (`sub_82B6CDF8`,
/// `sub_82B6D848` the count; none is state 4): each bank's kind (0..8; 9 and others skipped) picks
/// one of its two names at `0x8302D448 + 8 * kind` by a random bit (`sub_82A8AF10`; kind 6 also
/// sets `+0x440`); the name's djb2 hash is looked up in the archive (`sub_82A823E8`, size and
/// offset into the frame at `+0x50`/`+0x60`) and, while the total stays below 0x480000, the size
/// rounded up past the next 128 bytes is queued (`sub_828DC380(loader, name, +0x24C + total,
/// size, 0xD, [0x8302CEFC + 4 * bank])`), the total grows and the kind's loaded flag is set. The
/// level collection is released (`sub_82B69978`).
pub(crate) fn load_level_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x120;
    let (raw, when) = (cpu.r[3], cpu.r[4]);
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (size_at, offset_at, binding, archive) = (sp.wrapping_add(0x50), sp.wrapping_add(0x60), sp.wrapping_add(0x70), sp.wrapping_add(0x80));
    if call(cpu, g, game, LEVEL_STATE, FRAME, &[raw])? as i32 == 4 {
        return Ok(());
    }
    g.set_u64(at(0x370), when)?;
    call(cpu, g, game, BIND_LEVEL, FRAME, &[u64::from(binding)])?;
    let owner = g.u32(g.u32(ROOT)?.wrapping_add(0x1E8))?;
    call(cpu, g, game, RELEASE_LISTED, FRAME, &[u64::from(owner)])?;
    call(cpu, g, game, RESET_SLOTS, FRAME, &[raw])?;
    let name = g.u32(at(0x248))?;
    g.set_u32(archive.wrapping_add(4), 0)?;
    call(cpu, g, game, ATTACH_ARCHIVE, FRAME, &[u64::from(archive), u64::from(name)])?;
    g.set_u32(at(0x250), 2)?;
    if g.u32(owner.wrapping_add(0x1C))? == 0 && (call(cpu, g, game, LEVEL_TO_STATE, FRAME, &[raw])? as i32) <= 1 {
        g.set_u32(at(0x250), 3)?;
        for i in 0..9 {
            g.set_u8(at(0x450 + i), 0)?;
        }
        let list = call(cpu, g, game, FIELD_LIST, FRAME, &[u64::from(offset_at), u64::from(binding), BANKS_KEY])? as u32;
        let collection = g.u32(list.wrapping_add(8))?;
        let count = if collection == 0 {
            0
        } else {
            let node = g.u32(list)?;
            let (first, second) = (g.u32(node)?, g.u32(node.wrapping_add(4))?);
            call(cpu, g, game, NODE_COUNT, FRAME, &[u64::from(collection), u64::from(second), u64::from(first)])? as i32
        };
        if count == 0 {
            g.set_u32(at(0x250), 4)?;
        }
        let mut total = 0u64;
        let mut bank = 0u32;
        'banks: while (bank as i32) < count {
            let field = objects::field_at(g, game, g.u32(binding)?, BANKS_KEY, bank)?;
            let kind = g.u32(field)?;
            'bank: {
                if kind == 9 {
                    break 'bank;
                }
                let bit = call(cpu, g, game, RANDOM, FRAME, &[])? as u32 & 1;
                if kind > 8 {
                    break 'bank;
                }
                let bank_name = g.u32(BANK_NAMES.wrapping_add(8 * kind).wrapping_add(4 * bit))?;
                if kind == 6 {
                    g.set_u8(at(0x440), 1)?;
                }
                if bank_name == 0 {
                    break 'bank;
                }
                let mut c = u64::from(g.u8(bank_name)?);
                let mut hash = 0x1505u64;
                g.set_u64(offset_at, 0)?;
                g.set_u64(size_at, 0)?;
                let mut p = bank_name;
                while c != 0 {
                    p = p.wrapping_add(1);
                    let next = u64::from(g.u8(p)?);
                    hash = (hash << 5).wrapping_add(hash).wrapping_add(c);
                    c = next;
                }
                let found = call(cpu, g, game, ARCHIVE_FIND, FRAME, &[u64::from(archive), hash, u64::from(offset_at), u64::from(size_at), 0, 0])?;
                if found as u8 == 0 {
                    break 'bank;
                }
                let size = ((g.u64(size_at)? >> 7).wrapping_add(1)) << 7;
                if (total as u32 as i32 as i64 as u64).wrapping_add(size) >= BANK_BUDGET {
                    break 'banks;
                }
                let start = u64::from(g.u32(at(0x24C))?).wrapping_add(total);
                let (loader, group) = (g.u32(LOADER)?, g.u32(BANK_GROUPS.wrapping_add(bank << 2))?);
                call(cpu, g, game, QUEUE_BANK, FRAME, &[u64::from(loader), u64::from(bank_name), start, size & 0xFFFF_FFFF, 0xD, u64::from(group)])?;
                total = (size & 0xFFFF_FFFF).wrapping_add(total);
                g.set_u8(at(0x450).wrapping_add(kind), 1)?;
            }
            bank = bank.wrapping_add(1);
        }
    }
    let bound = g.u32(binding)?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

// ------------------------------------------------------------------ voice starts

/// `sub_824F3260(this, index, level, b, raw_level)`: start the object's voices for listener
/// `index`. Nothing when `+0x30` (64 bits) is 0. A positive `level` is scaled by 1000 over the
/// period `[+0x20]+0x28` (or is 1000 without one) and, unless `raw_level` (its low byte) is set,
/// by the gain `+0xC` (single precision, truncated); below the minimum `+0x20` nothing starts.
/// `+0x404` and `+0x400` get a random value mod 6 and a random value & 7 (`sub_82A8AF10`). Up to
/// five voices (`+0x24` of the items from `+0x10`, linked by `+4`; an item without one is asked
/// again forever, as the original does) go to the frame at `+0x80`. Unless the mode `+0x2C` is 2,
/// the root's (`[0x830CFDC4] + 0x1E8`) first five items of kind 7 (`sub_828EB398`, frame `+0x60`)
/// give the started voices their positions (the item's `[+0] + 8..+0x14` into the voice state
/// `[+0x1C] + 0x50`, 50 into `+0x44`, the sound's priority field `0x0B5950C0184014C2` of
/// `sub_8248CDC8([+0] + 0x30)` into `+0x48`, the index into the voice's `+0x44`), each started
/// (`sub_824E0120(voice, index, level, b, scaled)`) and its collection released. Five empty
/// positions (0.0 from 0x82165A10) at the frame's `+0xB0` and the listener's (`[0x83083C38] +
/// 0x220 * index + 0x2F160`) at `+0xA0` go to `sub_824F3A90`, which bounds the remaining voices
/// (mode 2: one, at the listener's position); those take the nearest positions and their slot
/// (unless mode 2) and are started the same way.
pub(crate) fn start_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    let (raw, index, level, b, raw_level) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]);
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let frame = |offset: u32| sp.wrapping_add(offset);
    if g.u64(at(0x30))? == 0 {
        return Ok(());
    }
    let mut scaled = level;
    if level as i32 > 0 {
        let params = g.u32(at(0x20))?;
        let period = g.u32(params.wrapping_add(0x28))? as i32;
        scaled = if period > 0 { u64::from(((level as u32).wrapping_mul(1000) as i32 / period) as u32) } else { 1000 };
        if raw_level as u8 == 0 {
            let gain = fp::load_single(g, params.wrapping_add(0xC))?;
            let product = fp::mul_single(gain, fp::frsp(fp::fcfid(i64::from(scaled as i32))));
            scaled = u64::from(fp::fctiwz_low_word(product));
        }
        if g.u32(params.wrapping_add(0x20))? as i32 > scaled as i32 {
            return Ok(());
        }
    }
    let six = call(cpu, g, game, RANDOM, FRAME, &[])? as u32;
    g.set_u32(at(0x404), six % 6)?;
    let eight = call(cpu, g, game, RANDOM, FRAME, &[])? as u32 & 7;
    let source = g.u32(POSITIONS)?.wrapping_add((index as u32).wrapping_mul(0x220)).wrapping_add(0x2F160);
    let mut item = g.u32(at(0x10))?;
    for offset in [0x80, 0x84, 0x88, 0x8C, 0x90] {
        g.set_u32(frame(offset), 0)?;
    }
    g.set_u32(at(0x400), eight)?;
    let mut count = 0u32;
    if item != 0 {
        while (count as i32) < 5 {
            let voice = g.u32(item.wrapping_add(0x24))?;
            if voice != 0 {
                item = g.u32(item.wrapping_add(4))?;
                g.set_u32(frame(0x80 + 4 * count), voice)?;
                count += 1;
            }
            if item == 0 {
                break;
            }
        }
    }
    let mut remaining = u64::from(count);
    let mut started = 0u32;
    let position = frame(0x50);
    if g.u32(at(0x2C))? as i32 != 2 {
        for offset in [0x60, 0x64, 0x68, 0x6C, 0x70] {
            g.set_u32(frame(offset), 0)?;
        }
        let owner = g.u32(g.u32(ROOT)?.wrapping_add(0x1E8))?;
        if owner != 0 {
            call(cpu, g, game, COLLECT_ITEMS, FRAME, &[u64::from(owner), 7, u64::from(frame(0x60)), 5])?;
            for k in 0..5u32 {
                let object = g.u32(frame(0x60 + 4 * k))?;
                if object == 0 || g.u32(object)? == 0 {
                    continue;
                }
                let voice = g.u32(frame(0x80 + 4 * k))?;
                if voice == 0 {
                    continue;
                }
                let state = g.u32(voice.wrapping_add(0x1C))?;
                if state == 0 {
                    continue;
                }
                let place = g.u32(object)?;
                let xyz = [g.u32(place.wrapping_add(8))?, g.u32(place.wrapping_add(0xC))?, g.u32(place.wrapping_add(0x10))?];
                for (i, word) in (0u32..).zip(xyz) {
                    g.set_u32(position.wrapping_add(4 * i), word)?;
                }
                g.set_u32(frame(0x5C), 0)?;
                copy_block(g, state.wrapping_add(0x50), position)?;
                g.set_u32(state.wrapping_add(0x44), 0x32)?;
                let key = g.u64(g.u32(object)?.wrapping_add(0x30))?;
                call(cpu, g, game, BIND_SOUND, FRAME, &[u64::from(frame(0xA0)), key])?;
                let collection = g.u32(frame(0xA0))?;
                let priority = g.u32(objects::field_at(g, game, collection, PRIORITY_KEY, 0)?)?;
                g.set_u32(state.wrapping_add(0x48), priority)?;
                g.set_u32(voice.wrapping_add(0x44), k)?;
                call(cpu, g, game, SET_RECORD_VALUE, FRAME, &[u64::from(voice), index, level, b, scaled])?;
                started += 1;
                remaining = remaining.wrapping_sub(1);
                if collection != 0 {
                    call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(collection)])?;
                }
            }
        }
    }
    let zero = g.u32(ZERO)?;
    for k in 0..5u32 {
        let slot = frame(0xB0 + 0x20 * k);
        for i in 0..3 {
            g.set_u32(position.wrapping_add(4 * i), zero)?;
        }
        g.set_u32(slot.wrapping_add(0x10), 0)?;
        g.set_u32(frame(0x5C), 0)?;
        copy_block(g, slot, position)?;
    }
    copy_block(g, frame(0xA0), source)?;
    let bound = call(cpu, g, game, NEAREST, FRAME, &[raw, u64::from(frame(0xA0)), u64::from(frame(0xB0))])?;
    let mode = g.u32(at(0x2C))? as i32;
    if mode == 2 {
        copy_block(g, frame(0xB0), source)?;
    }
    if remaining as u32 > bound as u32 {
        remaining = bound;
    }
    if mode == 2 {
        remaining = 1;
    }
    let mut j = 0u32;
    while j < remaining as u32 {
        let voice = g.u32(frame(0x80u32.wrapping_add(started.wrapping_add(j) << 2)))?;
        if voice != 0 {
            let state = g.u32(voice.wrapping_add(0x1C))?;
            if state != 0 {
                let nearest = frame(0xB0u32.wrapping_add(j << 5));
                copy_block(g, state.wrapping_add(0x50), nearest)?;
                if g.u32(at(0x2C))? as i32 != 2 {
                    g.set_u32(state.wrapping_add(0x44), g.u32(nearest.wrapping_add(0x10))?)?;
                }
                g.set_u32(voice.wrapping_add(0x44), j.wrapping_add(started))?;
                call(cpu, g, game, SET_RECORD_VALUE, FRAME, &[u64::from(voice), index, level, b, scaled])?;
            }
        }
        j += 1;
    }
    Ok(())
}
