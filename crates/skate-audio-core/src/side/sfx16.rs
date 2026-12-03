//! Game-side audio ports, sixteenth batch: cold play paths that native code can still reach. The
//! C runtime's lock, heap and descriptor layer: `_lock` (`sub_82F5CAD8`), `_mtinitlocknum`
//! (`sub_82F5C998`), `_amsg_exit` (`sub_82F51D20`), `malloc` (`sub_82F551B0`), `free`
//! (`sub_82F536E8`), `_getbuf` (`sub_82F5F1A0`), `_flsbuf` (`sub_82F59060`), `_write`
//! (`sub_82F55FF0`), `_write_nolock` (`sub_82F55D90`), `_lseeki64` (`sub_82F5FAD8`),
//! `_lseeki64_nolock` (`sub_82F5FA08`) and `_lock_fhandle` (`sub_82F5FE60`), with the `__finally`
//! funclets of `sub_82F5C998` (`sub_82F5CAA8`), `sub_82F5FE60` (`sub_82F5FF28`), `sub_82F55FF0`
//! (`sub_82F56148`) and `sub_82F5FAD8` (`sub_82F5FC34`) inlined at the frames they run at; and the
//! tracked pool allocation (`sub_82B92900`), the guarded voice refresh (`sub_82971D28`), three
//! constructors (`sub_82481A10`, `sub_8263F6B0`, `sub_82652A40`), a locked reset (`sub_8298E7D8`),
//! the speech requests (`sub_824AB590`, `sub_824ACBC0`), the sound code update (`sub_824DAAC0`), the
//! finished-item release (`sub_82B178D8`), the growing physical heap allocation (`sub_82EE3B10`)
//! and the table lookup (`sub_8290D258`). Every `bl`, `bctrl` and tail branch goes through
//! [`call`] (callees that are not ported run interpreted); every register a callee reads is passed
//! explicitly with the value the original has there (the full 64 bits where the original passes an
//! entry register, a callee's result or a 64-bit sum on); frame scratch that a callee reads sits at
//! the original's frame addresses, and stores into the caller's frame are made as the originals
//! make them.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

// ---------------------------------------------------------------- the C runtime

const ERRNO: u32 = 0x82F5_4200;
const DOSERRNO: u32 = 0x82F5_4238;
const INVALID_PARAMETER: u32 = 0x82F5_8630;
const DOSMAPERR: u32 = 0x82F5_4270;
const LAST_ERROR: u32 = 0x82EE_1B68;
const ERRNO_FROM_OSERR: u32 = 0x82F5_4190;
/// The CRT heap's handle, `HeapAlloc` and `HeapFree`.
const CRT_HEAP: u32 = 0x82EE_5B28;
const HEAP_ALLOC: u32 = 0x82EE_4688;
const HEAP_FREE: u32 = 0x82EE_4F50;
/// `_FF_MSGBANNER`, `_NMSG_WRITE`, `__crtExitProcess`, `_callnewh`.
const MSG_BANNER: u32 = 0x82F5_84F0;
const MSG_WRITE: u32 = 0x82F5_84A8;
const CRT_EXIT: u32 = 0x82F5_1D68;
const CALL_NEW_HANDLER: u32 = 0x82F5_DBE8;
/// `InitializeCriticalSectionAndSpinCount`, and the kernel's `RtlEnterCriticalSection`,
/// `RtlLeaveCriticalSection` and `RtlInitializeCriticalSection`.
const INIT_SPIN_LOCK: u32 = 0x82F5_DB40;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
const INITIALIZE: u32 = 0x82F9_CB64;
const NT_ALLOCATE_VIRTUAL: u32 = 0x82F9_D224;
const NT_FREE_VIRTUAL: u32 = 0x82F9_D0E4;
const GET_OSFHANDLE: u32 = 0x82F5_FD90;
const SET_FILE_POINTER: u32 = 0x82ED_FF90;
const WRITE_FILE: u32 = 0x82ED_FD98;
const FILENO: u32 = 0x82F5_A4B8;
const IOB: u32 = 0x82F5_3EF0;
const ISATTY: u32 = 0x8274_CA90;
const LOCK: u32 = 0x82F5_CAD8;
const UNLOCK: u32 = 0x82F5_C978;
const INIT_LOCK: u32 = 0x82F5_C998;
const AMSG_EXIT: u32 = 0x82F5_1D20;
const MALLOC: u32 = 0x82F5_51B0;
const FREE: u32 = 0x82F5_36E8;
const GETBUF: u32 = 0x82F5_F1A0;
const WRITE: u32 = 0x82F5_5FF0;
const WRITE_NOLOCK: u32 = 0x82F5_5D90;
const LSEEKI64: u32 = 0x82F5_FAD8;
const LSEEKI64_NOLOCK: u32 = 0x82F5_FA08;
const LOCK_FHANDLE: u32 = 0x82F5_FE60;
const UNLOCK_FHANDLE: u32 = 0x82F5_FF60;
/// The runtime's locks (8 bytes each), the descriptor blocks (32 records of 0x48 bytes each), the
/// descriptor count, the record for -1/-2 (`__badioinfo`), `_newmode`, the buffer count `_getbuf`
/// bumps, and the exit hook `_amsg_exit` calls.
const LOCKS: u32 = 0x82FB_59C0;
const DESCRIPTORS: u32 = 0x830E_F8E0;
const DESCRIPTOR_COUNT: u32 = 0x830E_F8C8;
const BAD_DESCRIPTOR: u32 = 0x82FB_58F8;
const NEW_MODE: u32 = 0x8306_668C;
const BUFFER_COUNT: u32 = 0x8306_63B4;
const EXIT_HOOK: u32 = 0x82FB_505C;
const EBADF: u32 = 9;
const ENOMEM: u32 = 0xC;
const EINVAL: u32 = 0x16;
const ENOSPC: u32 = 0x1C;
const ERANGE: u32 = 0x22;

// ---------------------------------------------------------------- the game side

const POOL_TABLE: u32 = 0x8307_92F0;
const POOL_ALLOC: u32 = 0x82B9_2288;
const QUEUE_PUSH: u32 = 0x82F3_7F48;
const REFRESH_BUSY: u32 = 0x8308_4310;
const VOICE_RECORDS: u32 = 0x8306_FFE8;
const PLAY_GROUP_VOICE: u32 = 0x8297_1DA8;
const REFRESH_VOICE_RECORD: u32 = 0x8297_3958;
const NAMED_VTABLE: u32 = 0x8230_C738;
const HASHED_NAME: u32 = 0x82B9_2E50;
const ENTER_UNTIL: u32 = 0x82A4_0368;
/// The address of a -1 word (the wait `sub_82A40368` gets) and of an empty string, as
/// `lis`/`addi` leave them.
const WAIT_FOREVER: u64 = 0xFFFF_FFFF_8225_59A8;
const EMPTY_TEXT: u64 = 0xFFFF_FFFF_8206_1EB7;
const STRING_ASSIGN: u32 = 0x8244_D9A0;
const CLEAR_INNER: u32 = 0x8298_D3C0;
const REGISTRY: u32 = 0x830C_FD8C;
const REGISTER_BY_FLAGS: u32 = 0x8272_C1A0;
const ROOT: u32 = 0x830C_FDC4;
const SPEECH: u32 = 0x830C_FDDC;
/// The (word, id) pairs: 81 for speech parameters, 45 for speech requests.
const PARAMETER_PAIRS: u32 = 0x8224_EF30;
const REQUEST_PAIRS: u32 = 0x8224_F400;
const FIND_EMITTER_NODE: u32 = 0x824F_8160;
const NODE_RANGES: u32 = 0x824F_2DF0;
const QUEUE_SPEECH_PARAMETER: u32 = 0x824A_BA18;
const REQUEST_SPEECH: u32 = 0x824A_CD00;
const PUSH_RECENT_EVENT: u32 = 0x824A_7980;
const RETIRE_EVENT: u32 = 0x824A_7B28;
const RANDOM: u32 = 0x82A8_AF10;
const RUN_QUEUED_ITEM: u32 = 0x82B1_7828;
const CHOOSE_CURRENT_BLOCK: u32 = 0x82B1_4630;
const SCHEDULER: u32 = 0x8308_3BCC;
const SEQUENCE: u32 = 0x82FC_B154;
const FILL_PATTERN: u32 = 0x82AE_8798;
const SCHEDULE_EVENT: u32 = 0x82B9_3A30;
const SET_EVENT_PLAYER: u32 = 0x8238_0948;
const SUB_HEAP_ALLOC: u32 = 0x82EE_2BB0;
const MERGE_FREE: u32 = 0x82EE_2E40;
const FREE_UNITS: u32 = 0x82EE_3248;
const OPEN_SEGMENT: u32 = 0x82EE_39A8;

/// `sub_82B92900(size, index)`: an allocation from entry `index` of the pool table at
/// `0x830792F0`: the entry's pool (`+0`) gives a block (`sub_82B92288`), the entry's count (`+0xC`)
/// goes up by one (an atomic add there), the block is queued on the entry's list (`+0x14`,
/// `sub_82F37F48`), and the answer is the block's payload (`+0x10` on all 64 bits of the pool's
/// answer).
pub(crate) fn tracked_alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64, index: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let entry = g.u32(POOL_TABLE.wrapping_add(index << 2))?;
    let pool = g.u32(entry)?;
    let block = call(cpu, g, game, POOL_ALLOC, FRAME, &[u64::from(pool), size])?;
    let count = entry.wrapping_add(0xC);
    g.set_u32(count, g.u32(count)?.wrapping_add(1))?;
    let list = g.u32(entry.wrapping_add(0x14))?;
    call(cpu, g, game, QUEUE_PUSH, FRAME, &[u64::from(list), block])?;
    Ok(block.wrapping_add(0x10))
}

/// `sub_82971D28(id)`: a guarded voice refresh: with the busy word (`0x83084310`) already set it is
/// cleared and the answer is 0. Otherwise it is set; a voice record (`0x8306FFE8 + 0xA4 id`) whose
/// `+9` byte is clear first plays its group (`sub_82971DA8`; 0 there clears the word and answers
/// 0); then the record is refreshed (`sub_82973958`), the word cleared, and that is the answer.
pub(crate) fn guarded_refresh(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    if g.u32(REFRESH_BUSY)? != 0 {
        g.set_u32(REFRESH_BUSY, 0)?;
        return Ok(0);
    }
    g.set_u32(REFRESH_BUSY, 1)?;
    let started = g.u8(VOICE_RECORDS.wrapping_add((id as u32).wrapping_mul(0xA4)).wrapping_add(9))?;
    if started == 0 && call(cpu, g, game, PLAY_GROUP_VOICE, FRAME, &[id])? as u32 == 0 {
        g.set_u32(REFRESH_BUSY, 0)?;
        return Ok(0);
    }
    let answer = call(cpu, g, game, REFRESH_VOICE_RECORD, FRAME, &[id])?;
    g.set_u32(REFRESH_BUSY, 0)?;
    Ok(answer)
}

/// `sub_82481A10(this, name, owner)`: a constructor: the vtable (`0x8230C738`) at `+0`, the hashed
/// name at `+4` (`sub_82B92E50` with the caller's `name`), `owner` at `+8`, the vtable again, a
/// critical section at `+0x10` (`RtlInitializeCriticalSection`) and `+0x30` cleared (an atomic
/// store there); `this`, all 64 bits.
pub(crate) fn construct_named(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, name: u64, owner: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let this = this_raw as u32;
    g.set_u32(this, NAMED_VTABLE)?;
    call(cpu, g, game, HASHED_NAME, FRAME, &[this_raw.wrapping_add(4), name])?;
    g.set_u32(this.wrapping_add(8), owner)?;
    g.set_u32(this, NAMED_VTABLE)?;
    call(cpu, g, game, INITIALIZE, FRAME, &[this_raw.wrapping_add(0x10)])?;
    g.set_u32(this.wrapping_add(0x30), 0)?;
    Ok(this_raw)
}

/// `sub_8298E7D8(this)`: with the lock at `[this+4] + 0xFD70` entered (`sub_82A40368`, waiting on
/// the -1 word at `0x822559A8`), the byte at `[this+4] + 0xF068` is cleared, the string at
/// `+0xF070` set to "" (`sub_8244D9A0`) and `[this+4] + 0xEA80` reset (`sub_8298D3C0`); then the
/// lock's count (`+0x20`) goes down and it is left (`RtlLeaveCriticalSection`).
pub(crate) fn locked_clear(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let base = u64::from(g.u32(this.wrapping_add(4))?);
    let lock = base.wrapping_add(0xFD70);
    call(cpu, g, game, ENTER_UNTIL, FRAME, &[lock, WAIT_FOREVER])?;
    let inner = base.wrapping_add(0xEA80);
    g.set_u8((inner as u32).wrapping_add(0x5E8), 0)?;
    call(cpu, g, game, STRING_ASSIGN, FRAME, &[inner.wrapping_add(0x5F0), EMPTY_TEXT])?;
    call(cpu, g, game, CLEAR_INNER, FRAME, &[inner])?;
    let count = (lock as u32).wrapping_add(0x20);
    g.set_u32(count, g.u32(count)?.wrapping_sub(1))?;
    call(cpu, g, game, LEAVE, FRAME, &[lock]).map(drop)
}

/// For the descriptor ports: descriptor `fd`'s 0x48-byte record, `[0x830EF8E0 + 4 (fd >> 5)] +
/// 0x48 (fd & 31)` (an arithmetic shift, as `srawi`), the sum on 64 bits as the originals' `add`
/// leaves it.
pub(crate) fn descriptor(g: &Guest, fd: u32) -> Result<u64> {
    let block = g.u32(DESCRIPTORS.wrapping_add((((fd as i32) >> 5) as u32) << 2))?;
    Ok(u64::from(block) + u64::from((fd & 31) * 0x48))
}

/// `sub_82F5FA08(fd, offset, origin)`: `_lseeki64_nolock`: the descriptor's handle
/// (`sub_82F5FD90`; -1 is `EBADF` and -1); `SetFilePointer` (`sub_82EDFF90`) with the offset's low
/// word and its high word in the frame (`+0x50`, where the original keeps the 64-bit offset); -1
/// with a last error maps that (`sub_82F54270`) and gives -1; otherwise the descriptor's
/// end-of-file flag (`+4` bit 1) is cleared and the answer is the 64-bit position (the high word as
/// the call left it).
pub(crate) fn lseeki64_nolock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd_raw: u64, offset: u64, origin: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let position = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u64(position, offset)?;
    let handle = call(cpu, g, game, GET_OSFHANDLE, FRAME, &[fd_raw])?;
    if handle as u32 == u32::MAX {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, EBADF)?;
        return Ok(u64::MAX);
    }
    let low = g.u32(position.wrapping_add(4))?;
    let moved = call(cpu, g, game, SET_FILE_POINTER, FRAME, &[handle, u64::from(low), u64::from(position), origin])?;
    g.set_u32(position.wrapping_add(4), moved as u32)?;
    if moved as u32 == u32::MAX {
        let error = call(cpu, g, game, LAST_ERROR, FRAME, &[])?;
        if error as u32 != 0 {
            call(cpu, g, game, DOSMAPERR, FRAME, &[error])?;
            return Ok(u64::MAX);
        }
    }
    let flags_at = (descriptor(g, fd_raw as u32)? as u32).wrapping_add(4);
    g.set_u8(flags_at, g.u8(flags_at)? & 0xFD)?;
    g.u64(position)
}

/// `sub_8263F6B0(this)`: a node pool's constructor: the vtables (`0x82322378` at `+4`/`+8`/`+0xC`,
/// then `0x82305238`, `0x82305230`, `0x82305240`, `0x82305248` at `+4`, `+0`, `+8`, `+0xC`),
/// `+0x10`..`+0x24` cleared and the list head (`+0x10`, `+0x14`) pointing at itself; unless
/// `this + 0x28` wraps to 0, the 0x9C-byte nodes from there (rounded up to 4) are chained up to
/// `this + 0x1E04`, the first at `+0x1C` and the last's link 0; then it is registered with flags 1
/// (`sub_8272C1A0` on `[0x830CFD8C]`); `this`, all 64 bits.
pub(crate) fn construct_node_pool(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, vtable) in [
        (4u32, 0x8232_2378u32),
        (8, 0x8232_2378),
        (0xC, 0x8232_2378),
        (4, 0x8230_5238),
        (0, 0x8230_5230),
        (8, 0x8230_5240),
        (0xC, 0x8230_5248),
    ] {
        g.set_u32(at(offset), vtable)?;
    }
    for offset in [0x10, 0x14, 0x18, 0x1C, 0x20, 0x24] {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u32(at(0x10), at(0x10))?;
    g.set_u32(at(0x14), at(0x10))?;
    if at(0x28) != 0 {
        let end = at(0x1E04);
        let mut node = at(0x2B) & !3;
        g.set_u32(at(0x1C), node)?;
        while node < end {
            let next = node.wrapping_add(0x9C);
            g.set_u32(node, next)?;
            node = next;
        }
        g.set_u32(node, 0)?;
    }
    let registry = g.u32(REGISTRY)?;
    call(cpu, g, game, REGISTER_BY_FLAGS, FRAME, &[u64::from(registry), this_raw, 1])?;
    Ok(this_raw)
}

/// `sub_824AB590(this, key, id)`: a speech parameter by id: `id`'s index among the 81 (word, id)
/// pairs at `0x8224EF30` (without one, nothing). `key` goes to the caller's frame (`+0x1C`, the
/// original's `0x10C`), two records in the frame (`+0x50`, 10 words, and `+0x80`, 14 words) are
/// cleared; the emitter node for `key` (`sub_824F8160` on `[[0x830CFDC4]+0x2C4]`) or, when that is
/// -1, the node ranges (`sub_824F2DF0` on `+0x2A4`; 0 ends it); then `sub_824ABA18(this, key,
/// node, word, record, 0, 0)` with `key` read back from the frame.
pub(crate) fn queue_speech_by_id(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, key: u32, id: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let key_at = sp.wrapping_add(0x10C);
    g.set_u32(key_at, key)?;
    let mut index = None;
    for k in 0..81u32 {
        if g.u32(PARAMETER_PAIRS.wrapping_add(4 + 8 * k))? == id {
            index = Some(k);
            break;
        }
    }
    let Some(index) = index else { return Ok(()) };
    let (record, ranges) = (sp.wrapping_add(0x50), sp.wrapping_add(0x80));
    for k in 0..10 {
        g.set_u32(record.wrapping_add(4 * k), 0)?;
    }
    for k in 0..14 {
        g.set_u32(ranges.wrapping_add(4 * k), 0)?;
    }
    let root = g.u32(ROOT)?;
    let finder = g.u32(root.wrapping_add(0x2C4))?;
    let args = [u64::from(finder), u64::from(key_at), u64::from(record), u64::from(ranges)];
    let mut node = call(cpu, g, game, FIND_EMITTER_NODE, FRAME, &args)?;
    let key = g.u32(key_at)?;
    if node as u32 == u32::MAX {
        let ranger = g.u32(root.wrapping_add(0x2A4))?;
        let args = [u64::from(ranger), u64::from(key), u64::from(record), u64::from(ranges)];
        node = call(cpu, g, game, NODE_RANGES, FRAME, &args)?;
        if node as u32 == 0 {
            return Ok(());
        }
    }
    let word = g.u32(PARAMETER_PAIRS.wrapping_add(index << 3))?;
    let args = [this_raw, u64::from(key), node, u64::from(word), u64::from(record), 0, 0];
    call(cpu, g, game, QUEUE_SPEECH_PARAMETER, FRAME, &args).map(drop)
}

/// `sub_824ACBC0(speech, id, value)`: a speech event: the event record in the frame (`+0x50`: size
/// 0x28, a halfword 0, `id`, 1, 2). With `id` among the 45 (word, id) pairs at `0x8224F400`, the
/// halfword becomes the pair's word and a request record (`+0x70`: zeroes, and at `+0x7C` the
/// voice count: 4 for mode 0x1F at `[[0x830CFDC4]+0x40C]`, 2 for mode 0x1E or with `+0x3AF` set,
/// else 1; `+0x70` = 4 for word 0x8003, `+0x74` = `value` for 0x8007) goes to `sub_824ACD00`; the
/// event is pushed (`sub_824A7980`) and, without a pair, retired (`sub_824A7B28`).
pub(crate) fn speech_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, speech: u64, id: u32, value: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    g.set_u32(at(0x58), id)?;
    g.set_u32(at(0x60), 2)?;
    g.set_u32(at(0x50), 0x28)?;
    g.set_u16(at(0x54), 0)?;
    g.set_u32(at(0x5C), 1)?;
    let mut index = None;
    for k in 0..45u32 {
        if g.u32(REQUEST_PAIRS.wrapping_add(4 + 8 * k))? == id {
            index = Some(k);
            break;
        }
    }
    if let Some(index) = index {
        for offset in [0x70, 0x74, 0x78, 0x80, 0x84] {
            g.set_u32(at(offset), 0)?;
        }
        let root = g.u32(ROOT)?;
        let word = g.u32(REQUEST_PAIRS.wrapping_add(index << 3))?;
        let busy = g.u8(root.wrapping_add(0x3AF))?;
        g.set_u16(at(0x54), word as u16)?;
        let voices = match g.u32(root.wrapping_add(0x40C))? {
            0x1E => 2,
            0x1F => 4,
            _ if busy != 0 => 2,
            _ => 1,
        };
        g.set_u32(at(0x7C), voices)?;
        if word == 0x8003 {
            g.set_u32(at(0x70), 4)?;
        } else if word == 0x8007 {
            g.set_u32(at(0x74), value)?;
        }
        call(cpu, g, game, REQUEST_SPEECH, FRAME, &[speech, u64::from(word), u64::from(at(0x70))])?;
    }
    call(cpu, g, game, PUSH_RECENT_EVENT, FRAME, &[speech, u64::from(at(0x50))])?;
    if index.is_none() {
        call(cpu, g, game, RETIRE_EVENT, FRAME, &[speech, u64::from(at(0x50))])?;
    }
    Ok(())
}

/// `sub_824DAAC0(this)`: the sound code update: 0x207E by default; with `[+0x1C]` bytes `+0x66` or
/// `+0x67` set, 0x200C for kind 0x37 (`[[0x830CFDC4]+0x37C]`), 0x202F for 0x13/0x14, else 0x202A
/// plus a random bit (`sub_82A8AF10`, the root read again after it); 0x200A with `+0x68` set;
/// 0x200D for the default when the root's `+0x44C` has bit 0x40. A new code is stored at `+0x2C`
/// and, unless the default, queued (`sub_824ABA18` on `[0x830CFDDC]` with `[+0x20]` words `+0x4C`
/// and `+0x40`, `+0x78` and the byte `+0x7C`) with the frame record `+0x50` (`[+0x20]` words `+0x6C`
/// and `+0x70`, then 1 when `[+0x1C]+0x60` is above `[+0x20]+0x74` and 2 otherwise or unordered,
/// then zeroes).
pub(crate) fn update_sound_code(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    let field = |offset: u32| this.wrapping_add(offset);
    let params = g.u32(field(0x20))?;
    let surface = g.u32(field(0x1C))?;
    g.set_u32(at(0x5C), 0)?;
    g.set_u32(at(0x60), 0)?;
    let second = g.u32(params.wrapping_add(0x70))?;
    let limit = fp::load_single(g, params.wrapping_add(0x74))?;
    let first = g.u32(params.wrapping_add(0x6C))?;
    let level = fp::load_single(g, surface.wrapping_add(0x60))?;
    let mut root = g.u32(ROOT)?;
    let owner = g.u32(params.wrapping_add(0x4C))?;
    let item = g.u32(params.wrapping_add(0x40))?;
    for offset in [0x64, 0x68, 0x6C, 0x70, 0x74] {
        g.set_u32(at(offset), 0)?;
    }
    let kind = g.u32(root.wrapping_add(0x37C))?;
    g.set_u32(at(0x54), second)?;
    g.set_u32(at(0x50), first)?;
    g.set_u32(at(0x58), if level > limit { 1 } else { 2 })?;
    let mut code = 0x207E;
    if g.u8(surface.wrapping_add(0x66))? != 0 || g.u8(surface.wrapping_add(0x67))? != 0 {
        code = match kind {
            0x37 => 0x200C,
            0x13 | 0x14 => 0x202F,
            _ => {
                let bit = call(cpu, g, game, RANDOM, FRAME, &[])? as u32 & 1;
                root = g.u32(ROOT)?;
                bit | 0x202A
            }
        };
    }
    let surface = g.u32(field(0x1C))?;
    if g.u8(surface.wrapping_add(0x68))? != 0 {
        code = 0x200A;
    }
    if g.u8(root.wrapping_add(0x44C))? & 0x40 != 0 && code == 0x207E {
        code = 0x200D;
    }
    if code == g.u32(field(0x2C))? {
        return Ok(());
    }
    g.set_u32(field(0x2C), code)?;
    if code == 0x207E {
        return Ok(());
    }
    let speech = g.u32(SPEECH)?;
    let flag = g.u8(field(0x7C))?;
    let value = g.u32(field(0x78))?;
    let args = [u64::from(speech), u64::from(owner), u64::from(item), u64::from(code), u64::from(at(0x50)), u64::from(value), u64::from(flag)];
    call(cpu, g, game, QUEUE_SPEECH_PARAMETER, FRAME, &args).map(drop)
}

/// `sub_82B178D8(heap)`: releases the finished items on the list at `+0x460` (sentinel `+0x448`),
/// under the lock at `+0x4E4` when there is one (entered and its count `+0x1C` up, at the end down
/// and left). An item with `+0xD` set whose trailer (`item + [item+4] - 0x10`) is free (bit 0 of
/// its `+4` clear) and whose block (`trailer - [trailer]`) lies below `[item] + 0x10` is unlinked
/// from the block list (`+8`/`+0xC`) and the item list (`+0x18`/`+0x1C`) and run
/// (`sub_82B17828(heap, item, 0)`): a non-zero low byte counts its size (`+4`) and, when the block
/// was the heap's current one (`+0x440`), resets that to `heap + 0x30` (`sub_82B14630`); otherwise
/// both links are put back. The total size released (on 64 bits).
pub(crate) fn release_finished(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xB0;
    let heap = heap_raw as u32;
    let lock = g.u32(heap.wrapping_add(0x4E4))?;
    if lock != 0 {
        call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)])?;
        let count = lock.wrapping_add(0x1C);
        g.set_u32(count, g.u32(count)?.wrapping_add(1))?;
    }
    let sentinel = heap.wrapping_add(0x448);
    let mut released = 0u64;
    let mut item = g.u32(heap.wrapping_add(0x460))?;
    while item != sentinel {
        if g.u8(item.wrapping_add(0xD))? != 0 {
            let trailer = g.u32(item.wrapping_add(4))?.wrapping_add(item).wrapping_sub(0x10);
            if g.u32(trailer.wrapping_add(4))? & 1 == 0 {
                let block = trailer.wrapping_sub(g.u32(trailer)?);
                if block < g.u32(item)?.wrapping_add(0x10) {
                    let before = g.u32(block.wrapping_add(8))?;
                    let back = item.wrapping_add(0x1C);
                    let after = g.u32(block.wrapping_add(0xC))?;
                    let this_item = item;
                    g.set_u32(before.wrapping_add(0xC), after)?;
                    let (next_block, previous_block) = (g.u32(block.wrapping_add(0xC))?, g.u32(block.wrapping_add(8))?);
                    g.set_u32(next_block.wrapping_add(8), previous_block)?;
                    let next = g.u32(this_item.wrapping_add(0x18))?;
                    item = g.u32(this_item.wrapping_add(0x1C))?;
                    let previous = g.u32(back)?;
                    g.set_u32(next.wrapping_add(0x1C), previous)?;
                    let next = g.u32(this_item.wrapping_add(0x18))?;
                    let previous = g.u32(back)?;
                    g.set_u32(previous.wrapping_add(0x18), next)?;
                    let size = g.u32(this_item.wrapping_add(4))?;
                    let ran = call(cpu, g, game, RUN_QUEUED_ITEM, FRAME, &[heap_raw, u64::from(this_item), 0])?;
                    if ran as u8 != 0 {
                        let current = g.u32(heap.wrapping_add(0x440))?;
                        released = u64::from(size).wrapping_add(released);
                        if block == current {
                            g.set_u32(heap.wrapping_add(0x440), heap.wrapping_add(0x30))?;
                            call(cpu, g, game, CHOOSE_CURRENT_BLOCK, FRAME, &[heap_raw])?;
                        }
                    } else {
                        g.set_u32(block.wrapping_add(8), before)?;
                        g.set_u32(block.wrapping_add(0xC), after)?;
                        g.set_u32(before.wrapping_add(0xC), block)?;
                        g.set_u32(after.wrapping_add(8), block)?;
                        g.set_u32(back, item)?;
                        let next = g.u32(item.wrapping_add(0x18))?;
                        g.set_u32(this_item.wrapping_add(0x18), next)?;
                        g.set_u32(item.wrapping_add(0x18), this_item)?;
                        item = this_item;
                        let next = g.u32(this_item.wrapping_add(0x18))?;
                        g.set_u32(next.wrapping_add(0x1C), this_item)?;
                    }
                }
            }
        }
        item = g.u32(item.wrapping_add(0x18))?;
    }
    if lock != 0 {
        let count = lock.wrapping_add(0x1C);
        g.set_u32(count, g.u32(count)?.wrapping_sub(1))?;
        call(cpu, g, game, LEAVE, FRAME, &[u64::from(lock)])?;
    }
    Ok(released)
}

/// `sub_82652A40(this)`: a timer pair's constructor: `+0x30`/`+0x34` cleared, `+0x3C` = 2, the byte
/// `+0x38`, `+0x40` and `+0x44` cleared; then twice, under the scheduler's lock (`[[0x83083BCC] +
/// 0x90] + 0x28`): an event record in the frame (`+0x60`, 0x34 bytes filled with 0 by
/// `sub_82AE8798`; the callback `0x82653168`, then `0x82653078`, `this`, the ids `0x823D0F58` and
/// `0x85A20A79`, then `0xC8E7A283`, and the sequence number from `0x82FCB154`, bumped) and the
/// scheduler's `+0x1C` word at `+0x50` (read before the fill) are scheduled (`sub_82B93A30`), the
/// lock left, and the handle bound to `+0x30`, then `+0x34` (`sub_82380948`). Last, `+0`, `+8`, the
/// byte `+4` and `+0x20` are cleared and `+0x10`, `+0x18`, `+0x28` set to -1 (64-bit); `this`, all
/// 64 bits.
pub(crate) fn construct_timers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xE0;
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let frame = |offset: u32| sp.wrapping_add(offset);
    g.set_u32(at(0x30), 0)?;
    g.set_u32(at(0x34), 0)?;
    g.set_u32(at(0x3C), 2)?;
    g.set_u8(at(0x38), 0)?;
    g.set_u32(at(0x40), 0)?;
    g.set_u32(at(0x44), 0)?;
    for (callback, id, slot) in [(0x8265_3168u32, 0x85A2_0A79u32, 0x30u64), (0x8265_3078, 0xC8E7_A283, 0x34)] {
        let scheduler = g.u32(g.u32(SCHEDULER)?.wrapping_add(0x90))?;
        let owner = u64::from(scheduler).wrapping_add(0x18);
        let lock = owner.wrapping_add(0x10);
        call(cpu, g, game, ENTER, FRAME, &[lock])?;
        let word = g.u32((owner as u32).wrapping_add(4))?;
        g.set_u32(frame(0x84), 0)?;
        call(cpu, g, game, FILL_PATTERN, FRAME, &[u64::from(frame(0x60)), 0, 0x34])?;
        let sequence = g.u32(SEQUENCE)?;
        g.set_u32(frame(0x64), this)?;
        g.set_u32(frame(0x50), word)?;
        g.set_u32(frame(0x8C), 0)?;
        g.set_u32(frame(0x80), 0x823D_0F58)?;
        g.set_u32(frame(0x84), id)?;
        g.set_u32(frame(0x60), callback)?;
        g.set_u32(frame(0x88), sequence)?;
        g.set_u32(SEQUENCE, sequence.wrapping_add(1))?;
        let handle = call(cpu, g, game, SCHEDULE_EVENT, FRAME, &[u64::from(frame(0x60)), u64::from(frame(0x50))])?;
        call(cpu, g, game, LEAVE, FRAME, &[lock])?;
        call(cpu, g, game, SET_EVENT_PLAYER, FRAME, &[this_raw.wrapping_add(slot), handle])?;
    }
    g.set_u32(at(0), 0)?;
    g.set_u32(at(8), 0)?;
    g.set_u8(at(4), 0)?;
    g.set_u64(at(0x10), u64::MAX)?;
    g.set_u64(at(0x18), u64::MAX)?;
    g.set_u32(at(0x20), 0)?;
    g.set_u64(at(0x28), u64::MAX)?;
    Ok(this_raw)
}

/// `sub_82EE3B10(heap, size)`: an allocation of `size` from the physical heap's 64 segments
/// (`+0x60`..): the first segment whose free units (`+0x30`) and largest run (`+0x1C`) fit the size
/// rounded up to 64 KB (the frame's `+0x58`) and that gives a block (`sub_82EE2BB0`) has it split
/// (`sub_82EE2E40`, the size in 16-byte units) and the units taken (`sub_82EE3248`); that is the
/// answer. With none, a free slot, and growth allowed (`+0x14` bit 1): a segment of at least `size
/// + 64 KB` and `+0x20` is reserved (`NtAllocateVirtualMemory` with `[+0x590]`, halving the
/// reservation down to that minimum while it fails; failing at the minimum is 0), its size added
/// to `+0x20`, at least the minimum and `+0x24` of it committed, and it is opened in the slot
/// (`sub_82EE39A8`, 0 counting as `STATUS_NO_MEMORY`): its first block (`+0x28`) is the answer; a
/// failed commit or open frees the reservation (`NtFreeVirtualMemory`). Otherwise 0.
pub(crate) fn heap_alloc_grow(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, size: u64) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let heap = heap_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (reserve_at, base_at, wanted_at, commit_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x54), sp.wrapping_add(0x58), sp.wrapping_add(0x5C));
    let pages = (size as u32).wrapping_add(0xFFFF) >> 16;
    g.set_u32(wanted_at, pages << 16)?;
    let mut free_slot = 0x40u64;
    for slot in 0..0x40u32 {
        let segment = g.u32(heap.wrapping_add((slot + 0x18) << 2))?;
        g.set_u32(base_at, segment)?;
        if segment == 0 {
            if free_slot as u8 == 0x40 {
                free_slot = u64::from(slot);
            }
            continue;
        }
        if pages > g.u32(segment.wrapping_add(0x30))? {
            continue;
        }
        let largest = g.u32(segment.wrapping_add(0x1C))?;
        if g.u32(wanted_at)? > largest {
            continue;
        }
        let block = call(cpu, g, game, SUB_HEAP_ALLOC, FRAME, &[heap_raw, u64::from(segment), u64::from(wanted_at), 0])?;
        if block as u32 == 0 {
            continue;
        }
        g.set_u32(wanted_at, g.u32(wanted_at)? >> 4)?;
        let answer = call(cpu, g, game, MERGE_FREE, FRAME, &[heap_raw, block, u64::from(wanted_at), 0])?;
        let units = g.u32(wanted_at)?;
        call(cpu, g, game, FREE_UNITS, FRAME, &[heap_raw, answer, u64::from(units)])?;
        return Ok(answer);
    }
    if free_slot as u8 == 0x40 || g.u32(heap.wrapping_add(0x14))? & 2 == 0 {
        return Ok(0);
    }
    let grown = g.u32(heap.wrapping_add(0x20))?;
    let minimum = (size as u32).wrapping_add(0x10000);
    g.set_u32(reserve_at, minimum)?;
    g.set_u32(base_at, 0)?;
    if minimum <= grown {
        g.set_u32(reserve_at, grown)?;
    }
    let protect = g.u32(heap.wrapping_add(0x590))?;
    let reserve = [u64::from(base_at), u64::from(reserve_at), 0x6000_2000, 4];
    let mut status = call(cpu, g, game, NT_ALLOCATE_VIRTUAL, FRAME, &[reserve[0], reserve[1], reserve[2], reserve[3], u64::from(protect)])?;
    while (status as u32 as i32) < 0 {
        let reserved = g.u32(reserve_at)?;
        if reserved == minimum {
            return Ok(0);
        }
        g.set_u32(reserve_at, reserved >> 1)?;
        if reserved >> 1 < minimum {
            g.set_u32(reserve_at, minimum)?;
        }
        let protect = g.u32(heap.wrapping_add(0x590))?;
        status = call(cpu, g, game, NT_ALLOCATE_VIRTUAL, FRAME, &[reserve[0], reserve[1], reserve[2], reserve[3], u64::from(protect)])?;
    }
    let total = g.u32(heap.wrapping_add(0x20))?;
    let reserved = g.u32(reserve_at)?;
    let committed_least = g.u32(heap.wrapping_add(0x24))?;
    g.set_u32(commit_at, minimum)?;
    g.set_u32(heap.wrapping_add(0x20), total.wrapping_add(reserved))?;
    if minimum <= committed_least {
        g.set_u32(commit_at, committed_least)?;
    }
    let protect = g.u32(heap.wrapping_add(0x590))?;
    let mut status = call(cpu, g, game, NT_ALLOCATE_VIRTUAL, FRAME, &[u64::from(base_at), u64::from(commit_at), 0x6000_1000, 4, u64::from(protect)])?;
    if (status as u32 as i32) >= 0 {
        let base = u64::from(g.u32(base_at)?);
        let reserved = u64::from(g.u32(reserve_at)?);
        let committed = u64::from(g.u32(commit_at)?);
        let args = [heap_raw, base, free_slot, 0, base, committed + base, reserved + base];
        if call(cpu, g, game, OPEN_SEGMENT, FRAME, &args)? as u32 == 0 {
            status = 0xFFFF_FFFF_C000_0017;
        }
        if (status as u32 as i32) >= 0 {
            let base = g.u32(base_at)?;
            return Ok(u64::from(g.u32(base.wrapping_add(0x28))?));
        }
    }
    let protect = g.u32(heap.wrapping_add(0x590))?;
    call(cpu, g, game, NT_FREE_VIRTUAL, FRAME, &[u64::from(base_at), u64::from(reserve_at), 0x8000, u64::from(protect)])?;
    Ok(0)
}

/// `sub_8290D258(key, tables)`: the value for `key` in the first of the `[tables]` tables (0x1C
/// bytes each from `[tables+8]`) that has it, 0 without. A table's sorted (key, value) pairs
/// (`+0x18`, none skips the table; count `+0x10`) are bisected as the original does: signed
/// halving (`srawi`/`addze`), the middle checked first and, within two of each other, the low and
/// high ends directly; a middle that stops moving gives 0.
pub(crate) fn find_in_tables(g: &Guest, key: u32, tables: u32) -> Result<u64> {
    let count = g.u32(tables)?;
    let (mut index, mut found) = (0u32, 0u32);
    while found == 0 && index < count {
        let table = g.u32(tables.wrapping_add(8))?.wrapping_add(index.wrapping_mul(0x1C));
        if g.u32(table.wrapping_add(0x18))? != 0 {
            found = bisect(g, key, table)?;
        }
        index += 1;
    }
    Ok(u64::from(found))
}

/// For `sub_8290D258`: one table's bisection (see there). The original compares the middle against
/// `key` once more before the high end; that compare never holds there (it was just checked).
fn bisect(g: &Guest, key: u32, table: u32) -> Result<u32> {
    let half = |x: u32| ((x as i32) / 2) as u32;
    let count = g.u32(table.wrapping_add(0x10))?;
    let pairs = g.u32(table.wrapping_add(0x18))?;
    let pair = |i: u32| (i << 3).wrapping_add(pairs);
    let (mut low, mut high) = (0u32, count.wrapping_sub(1));
    let mut middle = half(high);
    let mut probe = g.u32(pair(middle))?;
    loop {
        if probe == key {
            return g.u32(pair(middle).wrapping_add(4));
        }
        if (high.wrapping_sub(low) as i32) <= 2 {
            if g.u32(pair(low))? == key {
                return g.u32(pair(low).wrapping_add(4));
            }
            if g.u32(pair(high))? == key {
                return g.u32(pair(high).wrapping_add(4));
            }
        }
        if middle == low {
            return Ok(0);
        }
        if probe > key {
            high = middle;
        } else if probe < key {
            low = middle;
        }
        middle = half(high.wrapping_add(low));
        probe = g.u32(pair(middle))?;
    }
}

/// For `sub_82F59060`: `_IOERR` set on the stream's flags (`flags` as the original holds them
/// there) and -1.
fn stream_error(g: &mut Guest, flags_at: u32, flags: u32) -> Result<u64> {
    g.set_u32(flags_at, flags | 0x20)?;
    Ok(u64::MAX)
}

/// `sub_82F59060(ch, stream)`: `_flsbuf`: a stream not open for writing (`_IOWRT`/`_IORW`) is
/// `EBADF`, a string stream `ERANGE`, a read stream not at its end an error; those set `_IOERR` and
/// give -1. Otherwise the stream turns to writing; a stream without a buffer gets one
/// (`sub_82F5F1A0`) unless it is stdout or stderr (`sub_82F53EF0`) on a console (`sub_8274CA90`).
/// Buffered: the pending bytes are written (`sub_82F55FF0`) or, with none, an append descriptor
/// seeks to its end (`sub_82F5FAD8`; -1 is an error), and the character starts the buffer.
/// Unbuffered: the character itself is written from the caller's frame (`+0x14`, where the
/// original keeps it). A short write is an error; else the character as a byte.
pub(crate) fn flsbuf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, ch: u32, stream_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let stream = stream_raw as u32;
    let ch_at = (cpu.r[1] as u32).wrapping_add(0x14);
    g.set_u32(ch_at, ch)?;
    let fd = call(cpu, g, game, FILENO, FRAME, &[stream_raw])?;
    let flags_at = stream.wrapping_add(0xC);
    let flags = g.u32(flags_at)?;
    if flags & 0x82 == 0 || flags & 0x40 != 0 {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, if flags & 0x82 == 0 { EBADF } else { ERANGE })?;
        let flags = g.u32(flags_at)?;
        return stream_error(g, flags_at, flags);
    }
    if flags & 1 != 0 {
        g.set_u32(stream.wrapping_add(4), 0)?;
        if flags & 0x10 == 0 {
            return stream_error(g, flags_at, flags);
        }
        let base = g.u32(stream.wrapping_add(8))?;
        g.set_u32(flags_at, flags & !1)?;
        g.set_u32(stream, base)?;
    }
    let flags = (g.u32(flags_at)? & !0x10) | 2;
    g.set_u32(stream.wrapping_add(4), 0)?;
    g.set_u32(flags_at, flags)?;
    if flags & 0x10C == 0 {
        let iob = call(cpu, g, game, IOB, FRAME, &[])? as u32;
        let standard = stream == iob.wrapping_add(0x20) || {
            let iob = call(cpu, g, game, IOB, FRAME, &[])? as u32;
            stream == iob.wrapping_add(0x40)
        };
        if !standard || call(cpu, g, game, ISATTY, FRAME, &[fd])? as u32 == 0 {
            call(cpu, g, game, GETBUF, FRAME, &[stream_raw])?;
        }
    }
    let (written, wanted) = if g.u32(flags_at)? & 0x108 != 0 {
        let next = g.u32(stream)?;
        let base = g.u32(stream.wrapping_add(8))?;
        let size = g.u32(stream.wrapping_add(0x18))?;
        let pending = u64::from(next).wrapping_sub(u64::from(base));
        g.set_u32(stream.wrapping_add(4), size.wrapping_sub(1))?;
        g.set_u32(stream, base.wrapping_add(1))?;
        let written = if (pending as u32 as i32) > 0 {
            call(cpu, g, game, WRITE, FRAME, &[fd, u64::from(base), pending])?
        } else {
            let record = match fd as u32 as i32 {
                -1 | -2 => BAD_DESCRIPTOR,
                _ => descriptor(g, fd as u32)? as u32,
            };
            if g.u8(record.wrapping_add(4))? & 0x20 != 0 && call(cpu, g, game, LSEEKI64, FRAME, &[fd, 0, 2])? == u64::MAX {
                let flags = g.u32(flags_at)?;
                return stream_error(g, flags_at, flags);
            }
            0
        };
        let ch = g.u32(ch_at)?;
        let base = g.u32(stream.wrapping_add(8))?;
        g.set_u8(base, ch as u8)?;
        (written, pending)
    } else {
        (call(cpu, g, game, WRITE, FRAME, &[fd, u64::from(ch_at), 1])?, 1)
    };
    if written as u32 != wanted as u32 {
        let flags = g.u32(flags_at)?;
        return stream_error(g, flags_at, flags);
    }
    Ok(u64::from(g.u32(ch_at)? & 0xFF))
}

/// `sub_82F5F1A0(stream)`: `_getbuf`: one more buffer counted (`0x830663B4`); the stream gets a
/// 4 KB one (`sub_82F551B0`, `_IOMYBUF`) or, failing that, its own two bytes at `+0x14`
/// (`_IONBF`); the pointer and base at the buffer and the count 0.
pub(crate) fn getbuf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, stream: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    g.set_u32(BUFFER_COUNT, g.u32(BUFFER_COUNT)?.wrapping_add(1))?;
    let buffer = call(cpu, g, game, MALLOC, FRAME, &[0x1000])? as u32;
    let flags = g.u32(stream.wrapping_add(0xC))?;
    g.set_u32(stream.wrapping_add(8), buffer)?;
    let flags = if buffer != 0 {
        g.set_u32(stream.wrapping_add(0x18), 0x1000)?;
        flags | 8
    } else {
        g.set_u32(stream.wrapping_add(8), stream.wrapping_add(0x14))?;
        g.set_u32(stream.wrapping_add(0x18), 2)?;
        flags | 4
    };
    g.set_u32(stream.wrapping_add(0xC), flags)?;
    let base = g.u32(stream.wrapping_add(8))?;
    g.set_u32(stream.wrapping_add(4), 0)?;
    g.set_u32(stream, base)
}

/// For `sub_82F551B0` and `sub_82F5C998` without a CRT heap: `_FF_MSGBANNER`,
/// `_NMSG_WRITE(_RT_CRT_NOTINIT)` and `__crtExitProcess(255)` (`sub_82F584F0`, `sub_82F584A8`,
/// `sub_82F51D68`); the code after them runs on as in the originals.
fn crt_not_initialized(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<()> {
    call(cpu, g, game, MSG_BANNER, frame, &[])?;
    call(cpu, g, game, MSG_WRITE, frame, &[0x1E])?;
    call(cpu, g, game, CRT_EXIT, frame, &[0xFF]).map(drop)
}

/// `sub_82F551B0(size)`: `malloc`: above 0xFFFFF000 the new handler runs once (`sub_82F5DBE8`), it
/// is `ENOMEM` and 0. Otherwise (the CRT heap checked first, `sub_82EE5B28`) `HeapAlloc`
/// (`sub_82EE4688`) of at least 1 byte until a block; a failure is `ENOMEM` (twice in `_newmode`
/// 0) unless the new handler asks for another try, and the answer is the failed call's.
pub(crate) fn crt_malloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    if size_raw as u32 > 0xFFFF_F000 {
        call(cpu, g, game, CALL_NEW_HANDLER, FRAME, &[size_raw])?;
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, ENOMEM)?;
        return Ok(0);
    }
    let block = loop {
        if call(cpu, g, game, CRT_HEAP, FRAME, &[])? as u32 == 0 {
            crt_not_initialized(cpu, g, game, FRAME)?;
        }
        let heap = call(cpu, g, game, CRT_HEAP, FRAME, &[])?;
        let bytes = if size_raw as u32 == 0 { 1 } else { size_raw };
        let block = call(cpu, g, game, HEAP_ALLOC, FRAME, &[heap, 0, bytes])?;
        if block as u32 != 0 {
            return Ok(block);
        }
        if g.u32(NEW_MODE)? == 0 {
            let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
            g.set_u32(errno, ENOMEM)?;
            break block;
        }
        if call(cpu, g, game, CALL_NEW_HANDLER, FRAME, &[size_raw])? as u32 == 0 {
            break block;
        }
    };
    let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
    g.set_u32(errno, ENOMEM)?;
    Ok(block)
}

/// `sub_82F536E8(block)`: `free`: a block other than null goes back to the CRT heap
/// (`sub_82EE5B28`, `HeapFree` as `sub_82EE4F50`); a failure sets `errno` from the last error
/// (`sub_82EE1B68`, `sub_82F54190`).
pub(crate) fn crt_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, block: u64) -> Result<()> {
    const FRAME: u32 = 0x60;
    if block as u32 == 0 {
        return Ok(());
    }
    let heap = call(cpu, g, game, CRT_HEAP, FRAME, &[])?;
    if call(cpu, g, game, HEAP_FREE, FRAME, &[heap, 0, block])? as u32 == 0 {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        let error = call(cpu, g, game, LAST_ERROR, FRAME, &[])?;
        let value = call(cpu, g, game, ERRNO_FROM_OSERR, FRAME, &[error])? as u32;
        g.set_u32(errno, value)?;
    }
    Ok(())
}

/// `sub_82F5CAD8(n)`: `_lock`: the runtime's lock `n` (`[0x82FB59C0 + 8n]`), made first when it is
/// missing (`sub_82F5C998`; failing that is `_amsg_exit(17)`, `sub_82F51D20`), then entered
/// (`RtlEnterCriticalSection`).
pub(crate) fn crt_lock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, n_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let slot = LOCKS.wrapping_add((n_raw as u32) << 3);
    if g.u32(slot)? == 0 && call(cpu, g, game, INIT_LOCK, FRAME, &[n_raw])? as u32 == 0 {
        call(cpu, g, game, AMSG_EXIT, FRAME, &[0x11])?;
    }
    let lock = g.u32(slot)?;
    call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)]).map(drop)
}

/// `sub_82F5C998(n)`: `_mtinitlocknum`: without a CRT heap the runtime stops first (as `malloc`).
/// 1 when lock `n` exists; else a critical section is allocated (`sub_82F551B0`, 0x1C bytes; none
/// is `ENOMEM` and 0) and, under lock 10 (`sub_82F5CAD8`), freed (`sub_82F536E8`) when the lock was
/// made meanwhile, or set up with spin count 4000 (`sub_82F5DB40`) and stored; a failed setup frees
/// it and is `ENOMEM` and 0. Lock 10 is left by the inlined `__finally` (`sub_82F5CAA8`,
/// `RtlLeaveCriticalSection` on `[0x82FB5A10]` at its frame).
pub(crate) fn mtinitlocknum(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, n: u32) -> Result<u64> {
    const FRAME: u32 = 0x80;
    const FINALLY_FRAME: u32 = FRAME + 0x60;
    if call(cpu, g, game, CRT_HEAP, FRAME, &[])? as u32 == 0 {
        crt_not_initialized(cpu, g, game, FRAME)?;
    }
    let slot = LOCKS.wrapping_add(n << 3);
    if g.u32(slot)? != 0 {
        return Ok(1);
    }
    let section = call(cpu, g, game, MALLOC, FRAME, &[0x1C])?;
    if section as u32 == 0 {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, ENOMEM)?;
        return Ok(0);
    }
    call(cpu, g, game, LOCK, FRAME, &[10])?;
    let mut made = 1;
    if g.u32(slot)? != 0 {
        call(cpu, g, game, FREE, FRAME, &[section])?;
    } else if call(cpu, g, game, INIT_SPIN_LOCK, FRAME, &[section, 0xFA0])? as u32 == 0 {
        call(cpu, g, game, FREE, FRAME, &[section])?;
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, ENOMEM)?;
        made = 0;
    } else {
        g.set_u32(slot, section as u32)?;
    }
    let lock = g.u32(LOCKS.wrapping_add(10 << 3))?;
    call(cpu, g, game, LEAVE, FINALLY_FRAME, &[u64::from(lock)])?;
    Ok(made)
}

/// `sub_82F51D20(code)`: `_amsg_exit`: the banner and the message for `code` (`sub_82F584F0`,
/// `sub_82F584A8`), then the exit hook at `[0x82FB505C]` with 255.
pub(crate) fn amsg_exit(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, code: u64) -> Result<()> {
    const FRAME: u32 = 0x60;
    call(cpu, g, game, MSG_BANNER, FRAME, &[code])?;
    call(cpu, g, game, MSG_WRITE, FRAME, &[code])?;
    let hook = g.u32(EXIT_HOOK)?;
    call(cpu, g, game, hook, FRAME, &[0xFF]).map(drop)
}

/// For `sub_82F55FF0`, `sub_82F5FAD8` and `sub_82F55D90`: `_doserrno` = 0, `errno` = `code`
/// (`sub_82F54238`, `sub_82F54200`), then the invalid-parameter handler (`sub_82F58630`) with all
/// five arguments 0.
fn invalid_io(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, code: u32, frame: u32) -> Result<()> {
    let doserrno = call(cpu, g, game, DOSERRNO, frame, &[])? as u32;
    g.set_u32(doserrno, 0)?;
    let errno = call(cpu, g, game, ERRNO, frame, &[])? as u32;
    g.set_u32(errno, code)?;
    call(cpu, g, game, INVALID_PARAMETER, frame, &[0, 0, 0, 0, 0]).map(drop)
}

/// For `sub_82F55FF0` and `sub_82F5FAD8`: whether descriptor `fd` is open (`+4` bit 0).
fn is_open(g: &Guest, fd: u32) -> Result<bool> {
    Ok(g.u8((descriptor(g, fd)? as u32).wrapping_add(4))? & 1 != 0)
}

/// For `sub_82F55FF0` and `sub_82F5FAD8`: `fd` goes to the caller's frame (`+0x14`); -2 is `EBADF`
/// with `_doserrno` 0, a descriptor out of range or not open that and the invalid-parameter
/// handler (both `None`). Otherwise, with the descriptor locked (`sub_82F5FE60`), `inner(fd, a, b)`
/// when it is still open, else `EBADF`, `_doserrno` 0 and -1; the descriptor is unlocked by the
/// inlined `__finally` (`sub_82F56148`/`sub_82F5FC34`: `sub_82F5FF60` at that frame).
fn locked_io(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, inner: u32, fd_raw: u64, a: u64, b: u64) -> Result<Option<u64>> {
    const FRAME: u32 = 0xA0;
    const FINALLY_FRAME: u32 = FRAME + 0x70;
    let fd = fd_raw as u32;
    g.set_u32((cpu.r[1] as u32).wrapping_add(0x14), fd)?;
    if fd as i32 == -2 {
        let doserrno = call(cpu, g, game, DOSERRNO, FRAME, &[])? as u32;
        g.set_u32(doserrno, 0)?;
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, EBADF)?;
        return Ok(None);
    }
    if fd as i32 >= 0 && fd < g.u32(DESCRIPTOR_COUNT)? && is_open(g, fd)? {
        call(cpu, g, game, LOCK_FHANDLE, FRAME, &[fd_raw])?;
        let result = if is_open(g, fd)? {
            call(cpu, g, game, inner, FRAME, &[fd_raw, a, b])?
        } else {
            let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
            g.set_u32(errno, EBADF)?;
            let doserrno = call(cpu, g, game, DOSERRNO, FRAME, &[])? as u32;
            g.set_u32(doserrno, 0)?;
            u64::MAX
        };
        call(cpu, g, game, UNLOCK_FHANDLE, FINALLY_FRAME, &[fd_raw])?;
        return Ok(Some(result));
    }
    invalid_io(cpu, g, game, EBADF, FRAME)?;
    Ok(None)
}

/// `sub_82F55FF0(fd, buffer, count)`: `_write`: the descriptor checks and locking around
/// `_write_nolock` (`sub_82F55D90`); -1 on the errors, and the locked result as the low word the
/// original keeps in its frame.
pub(crate) fn crt_write(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd: u64, buffer: u64, count: u64) -> Result<u64> {
    let result = locked_io(cpu, g, game, WRITE_NOLOCK, fd, buffer, count)?;
    Ok(result.map_or(u64::MAX, |n| u64::from(n as u32)))
}

/// `sub_82F5FAD8(fd, offset, origin)`: `_lseeki64`: the descriptor checks and locking around
/// `_lseeki64_nolock` (`sub_82F5FA08`); -1 on the errors, else the 64-bit position.
pub(crate) fn lseeki64(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd: u64, offset: u64, origin: u64) -> Result<u64> {
    Ok(locked_io(cpu, g, game, LSEEKI64_NOLOCK, fd, offset, origin)?.unwrap_or(u64::MAX))
}

/// `sub_82F5FE60(fd)`: `_lock_fhandle`: a descriptor whose lock is not set up yet (`+8`) gets it
/// under lock 10 (`sub_82F5CAD8`): a critical section at `+0xC` with spin count 4000
/// (`sub_82F5DB40`; the answer is whether that worked) and `+8` counted up; lock 10 is left by the
/// inlined `__finally` (`sub_82F5FF28`: `sub_82F5C978` at its frame), and `fd` is read back from
/// the caller's frame (`+0x14`, where it was stored first). With a working lock it is entered
/// (`RtlEnterCriticalSection`). The answer is 1 or 0.
pub(crate) fn lock_fhandle(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    const FINALLY_FRAME: u32 = FRAME + 0x60;
    let fd_at = (cpu.r[1] as u32).wrapping_add(0x14);
    let mut fd = fd_raw as u32;
    g.set_u32(fd_at, fd)?;
    let record = descriptor(g, fd)?;
    let mut working = 1;
    if g.u32((record as u32).wrapping_add(8))? == 0 {
        call(cpu, g, game, LOCK, FRAME, &[10])?;
        let made = (record as u32).wrapping_add(8);
        if g.u32(made)? == 0 {
            working = u64::from(call(cpu, g, game, INIT_SPIN_LOCK, FRAME, &[record + 0xC, 0xFA0])? as u32 != 0);
            g.set_u32(made, g.u32(made)?.wrapping_add(1))?;
        }
        call(cpu, g, game, UNLOCK, FINALLY_FRAME, &[10])?;
        fd = g.u32(fd_at)?;
    }
    if working != 0 {
        let record = descriptor(g, fd)?;
        call(cpu, g, game, ENTER, FRAME, &[record + 0xC])?;
    }
    Ok(working)
}

/// `sub_82F55D90(fd, buffer, count)`: `_write_nolock`: 0 for no bytes; no buffer, or an odd count
/// in the UTF-16 modes (text mode 1 or 2 in `+0x28`), is `EINVAL` (`_doserrno` 0 and the
/// invalid-parameter handler) and -1. An append descriptor (`+4` bit 0x20) seeks to its end first
/// (`sub_82F5FA08`). Text mode (`+4` bit 0x80) writes through 0x1400 bytes in the frame (`+0x60`,
/// where the original has them) with every LF as CR LF, stopping at a short write; binary mode
/// writes the buffer as it is (`WriteFile`, `sub_82EDFD98`, the count at frame `+0x50`). The
/// answer is the bytes written less the CRs added; with none written, a failure's error 5 is
/// `EBADF` with `_doserrno` 5 and another is mapped (`sub_82F54270`), both -1; no error is 0 for a
/// device whose first byte is Ctrl-Z, else `ENOSPC` (`_doserrno` 0) and -1.
pub(crate) fn write_nolock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd_raw: u64, buffer_raw: u64, count_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x14C0;
    let (fd, buffer, count) = (fd_raw as u32, buffer_raw as u32, count_raw as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (written_at, text) = (sp.wrapping_add(0x50), sp.wrapping_add(0x60));
    if count == 0 {
        return Ok(0);
    }
    let wide_and_odd = buffer != 0 && {
        let mode = (g.u8((descriptor(g, fd)? as u32).wrapping_add(0x28))? as i8) >> 1;
        (mode == 2 || mode == 1) && count & 1 != 0
    };
    if buffer == 0 || wide_and_odd {
        invalid_io(cpu, g, game, EINVAL, FRAME)?;
        return Ok(u64::MAX);
    }
    if g.u8((descriptor(g, fd)? as u32).wrapping_add(4))? & 0x20 != 0 {
        call(cpu, g, game, LSEEKI64_NOLOCK, FRAME, &[fd_raw, 0, 2])?;
    }
    let (mut total, mut added, mut error) = (0u64, 0u64, 0u64);
    let record = descriptor(g, fd)? as u32;
    if g.u8(record.wrapping_add(4))? & 0x80 != 0 {
        let mut done = 0u32;
        loop {
            let (mut out, mut used) = (text, 0u32);
            while done < count {
                let c = g.u8(buffer.wrapping_add(done))?;
                done += 1;
                if c == b'\n' {
                    added += 1;
                    g.set_u8(out, b'\r')?;
                    out = out.wrapping_add(1);
                    used += 1;
                }
                used += 1;
                g.set_u8(out, c)?;
                out = out.wrapping_add(1);
                if used >= 0x13FF {
                    break;
                }
            }
            let handle = g.u32(descriptor(g, fd)? as u32)?;
            let length = out.wrapping_sub(text);
            let args = [u64::from(handle), u64::from(text), u64::from(length), u64::from(written_at), 0];
            if call(cpu, g, game, WRITE_FILE, FRAME, &args)? as u32 == 0 {
                error = call(cpu, g, game, LAST_ERROR, FRAME, &[])?;
                break;
            }
            let written = g.u32(written_at)?;
            total = u64::from(written).wrapping_add(total);
            if (written as i32) < (length as i32) || done >= count {
                break;
            }
        }
    } else {
        let handle = g.u32(record)?;
        let args = [u64::from(handle), buffer_raw, count_raw, u64::from(written_at), 0];
        if call(cpu, g, game, WRITE_FILE, FRAME, &args)? as u32 == 0 {
            error = call(cpu, g, game, LAST_ERROR, FRAME, &[])?;
        } else {
            total = u64::from(g.u32(written_at)?);
        }
    }
    if total as u32 != 0 {
        return Ok(total.wrapping_sub(added));
    }
    if error as u32 != 0 {
        if error as u32 == 5 {
            let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
            g.set_u32(errno, EBADF)?;
            let doserrno = call(cpu, g, game, DOSERRNO, FRAME, &[])? as u32;
            g.set_u32(doserrno, 5)?;
        } else {
            call(cpu, g, game, DOSMAPERR, FRAME, &[error])?;
        }
        return Ok(u64::MAX);
    }
    if g.u8((descriptor(g, fd)? as u32).wrapping_add(4))? & 0x40 != 0 && g.u8(buffer)? == 0x1A {
        return Ok(0);
    }
    let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
    g.set_u32(errno, ENOSPC)?;
    let doserrno = call(cpu, g, game, DOSERRNO, FRAME, &[])? as u32;
    g.set_u32(doserrno, 0)?;
    Ok(u64::MAX)
}
