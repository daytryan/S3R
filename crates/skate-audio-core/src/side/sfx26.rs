//! Round 41 (file 26): code the game side's live objects still reach that nobody had ported, found
//! by the play tour (`headless_tour_fails_no_frame`, 11-06) and the closure of the live classes'
//! virtual methods. The player-state objects' destructors, assignments, stops and attribute load
//! (the states `boot.rs` builds, vtables 0x822FD21C..0x822FD570); the state base class's
//! destructor (`sub_828DF648`); the event owner's and the event tree's destructors and resets
//! (`sub_828E9D00`/`sub_828E9ED8`, `sub_828EB790`/`sub_828EB950`, `sub_82DD8BC8`); the traffic
//! car's child release (`sub_828DEF38`) and a few other deleting destructors; the stream player's
//! release, stop, cancel and consume (`sub_82EC0B60` down to `sub_82EBFB40`); and the CRT and XAPI
//! thread code a stream thread's start reaches (`_beginthreadex`, `CreateThread`, the thread thunk,
//! `SetThreadPriority`, the ideal processor, `ResumeThread`, `SwitchToThread`, `RaiseException`,
//! `ExitThread`, `doexit`, `_initterm`, the per-thread data). Every `bl`, `bctrl` and tail `b`
//! goes through [`call`] with the registers the callee reads; locals whose address goes to a
//! callee are written at the original's frame addresses, and stores are made in the originals'
//! order. Traps and `lwsync` are left out (the interpreter only warns / does nothing); `lfs`/`stfs`
//! pairs are word copies. The kernel imports the thread code calls are called as the original
//! calls them: the host answers the ones a single-threaded run can (`Kernel::call`), and the rest
//! (`ExCreateThread`, `ObReferenceObjectByHandle`, ...) stop the run by name, as they do under the
//! interpreter.

use super::call;
use super::leaves::{NO_FIELD, ZERO};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// The current heap (`sub_828AAF88`): its slot 0xC frees `(heap, block, 0)`.
const CURRENT_HEAP: u32 = 0x828A_AF88;
/// The game-state base class: its vtable, destructor, reset and value setter.
const STATE_VTABLE: u32 = 0x8231_638C;
const STATE_DESTROY: u32 = 0x828D_F648;
const STATE_RESET: u32 = 0x828D_F770;
const STATE_SET: u32 = 0x828D_F6F0;
/// `memcpy(dst, src, n)` (two copies of it in the image).
const COPY: u32 = 0x82F5_2B30;
const COPY_SMALL: u32 = 0x82F5_2FB8;
/// The Attrib collection release and field lookup (hosted).
const RELEASE: u32 = 0x82B6_9978;
const FIELD_OF: u32 = 0x82B7_2420;
/// `RtlEnterCriticalSection` / `RtlLeaveCriticalSection` (kernel imports).
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
/// The core allocator `[0x8308454C]` (slot 0xC frees `(allocator, block, 0)`) and the object whose
/// slot 1 a waiting stream pumps (`[0x83084550]`).
const ALLOCATOR: u32 = 0x8308_454C;
const PUMP: u32 = 0x8308_4550;
/// The stream player's own functions (this file) and the job ones (`sfx28.rs`).
const STREAM_STOP: u32 = 0x82EC_1180;
const STREAM_CANCEL: u32 = 0x82EC_0FE0;
const STREAM_RETIRE: u32 = 0x82EB_FB40;
const STREAM_CONSUME: u32 = 0x82EB_F938;
const STREAM_FREE_LISTS: u32 = 0x82EC_08B8;
const JOB_START: u32 = 0x82A8_9620;
const JOB_SIGNAL: u32 = 0x82A8_7CE8;
/// The close job's completion callback (`+0x1C`, called when the job is done) and its run function
/// (`+0x44`, `sub_82A877B0`, which the worker calls): stored, not called here.
const JOB_DONE: u32 = 0x82B6_1BB8;
const JOB_RUN: u32 = 0x82A8_77B0;
/// `SwitchToThread` and the `Sleep`-like wait `sub_82EE24A8(1, 1)`.
const SWITCH_TO_THREAD: u32 = 0x82EE_2770;
const SLEEP: u32 = 0x82EE_24A8;
/// CRT pieces: `_errno`, `_invalid_parameter`, the start-up check, `calloc`, `free`, `_dosmaperr`,
/// the per-thread data's init, getter and free, the TLS index and its get/set, `GetLastError`,
/// `GetCurrentThreadId`, the locks, `_initterm`, `doexit` and its quick form.
const ERRNO: u32 = 0x82F5_4200;
const INVALID_PARAMETER: u32 = 0x82F5_8630;
const CRT_CHECK: u32 = 0x8274_CA90;
const CALLOC: u32 = 0x82F5_6C20;
const FREE: u32 = 0x82F5_36E8;
const DOSMAPERR: u32 = 0x82F5_4270;
const INIT_THREAD_DATA: u32 = 0x82F5_7B88;
const GET_THREAD_DATA: u32 = 0x82F5_7C70;
const FREE_THREAD_DATA: u32 = 0x82F5_7CB0;
const TLS_INDEX: u32 = 0x82FB_5700;
const TLS_INDEX_OF: u32 = 0x82F5_7B28;
const TLS_GET: u32 = 0x82F5_7B20;
const TLS_SET: u32 = 0x82F5_7B38;
const GET_LAST_ERROR: u32 = 0x82EE_1B68;
const CURRENT_THREAD_ID: u32 = 0x82EE_25C8;
const LOCK: u32 = 0x82F5_CAD8;
const UNLOCK: u32 = 0x82F5_C978;
const INITTERM: u32 = 0x82F5_1D80;
const DOEXIT: u32 = 0x82F5_1DE0;
const EXIT_QUICK: u32 = 0x82F5_1FB8;
/// The per-thread data's initial locale table (`+0x5C`).
const INITIAL_TABLE: u32 = 0x8205_31A0;
/// XAPI thread pieces: `CreateThread`'s inner form, the thread thunk (as the `lis`/`addi` leaves
/// it, sign-extended), `_threadstartex` (likewise), `_callthreadstartex`, the attach/detach
/// notifier, `ExitThread`, and the NTSTATUS -> last-error setters.
const CREATE_THREAD: u32 = 0x82EE_21E8;
const CREATE_THREAD_EX: u32 = 0x82EE_EA18;
const THREAD_THUNK: u64 = 0xFFFF_FFFF_82EE_F128;
const THREAD_START_EX: u64 = 0xFFFF_FFFF_82F5_4D58;
const CALL_THREAD_START: u32 = 0x82F5_4CD8;
const NOTIFY_THREADS: u32 = 0x82EE_7678;
const EXIT_THREAD: u32 = 0x82F6_F538;
const SET_LAST_ERROR_NT: u32 = 0x82EE_6260;
const SET_LAST_ERROR_STATUS: u32 = 0x82EE_63B8;
/// Kernel imports: `ExCreateThread`, `ExTerminateThread`, `ObReferenceObjectByHandle` (with the
/// thread object type it is given, the import variable `[0x82000764]`), `ObDereferenceObject`,
/// `KeSetAffinityThread`, `KeSetBasePriorityThread`, `NtResumeThread`, `NtYieldExecution`,
/// `RtlRaiseException`, `KeBugCheck`.
const EX_CREATE_THREAD: u32 = 0x82F9_D424;
const EX_TERMINATE_THREAD: u32 = 0x82F9_D4B4;
const OB_REFERENCE: u32 = 0x82F9_CB94;
const THREAD_OBJECT_TYPE: u32 = 0x8200_0764;
const OB_DEREFERENCE: u32 = 0x82F9_CF74;
const KE_SET_AFFINITY: u32 = 0x82F9_D2C4;
const KE_SET_PRIORITY: u32 = 0x82F9_CF34;
const NT_RESUME_THREAD: u32 = 0x82F9_D2D4;
const NT_YIELD: u32 = 0x82F9_D344;
const RTL_RAISE: u32 = 0x82F9_D324;
const BUGCHECK: u32 = 0x82F9_CE04;

// ---------------------------------------------------------------- shared steps

/// The bottom of a port's frame: `r1 - frame` at entry.
fn frame_base(cpu: &Cpu, frame: u32) -> u32 {
    (cpu.r[1] as u32).wrapping_sub(frame)
}

/// `block` goes back to the current heap (`sub_828AAF88()`, then its slot 0xC with
/// `(heap, block, 0)`).
fn free_to_current_heap(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, block: u64) -> Result<()> {
    let heap = call(cpu, g, game, CURRENT_HEAP, frame, &[])?;
    let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, free, frame, &[heap, block, 0])?;
    Ok(())
}

/// `allocator`'s slot 0xC frees `(allocator, block, 0)`.
fn free_to(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, allocator: u64, block: u64) -> Result<()> {
    let free = g.u32(g.u32(allocator as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, free, frame, &[allocator, block, 0])?;
    Ok(())
}

/// A scalar deleting destructor's tail: `this` goes back to the current heap when bit 0 of `flags`
/// is set; r3 = `this`.
fn delete_if(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this: u64, flags: u64) -> Result<()> {
    if flags & 1 != 0 {
        free_to_current_heap(cpu, g, game, frame, this)?;
    }
    cpu.r[3] = this;
    Ok(())
}

/// The shape of most slot-0 destructors: `destroy(this)` (r4 still the flags), then [`delete_if`].
fn destroy_then_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, destroy: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this, flags) = (cpu.r[3], cpu.r[4]);
    call(cpu, g, game, destroy, FRAME, &[this])?;
    delete_if(cpu, g, game, FRAME, this, flags)
}

/// A state's destructor when the state owns a block at `slot`: `[this] = vtable`; the block goes
/// back to the current heap (and `slot` is cleared) when set; then the base class's
/// (`[this] = 0x8231638C`, `sub_828DF648(this)`).
fn destroy_owning(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, vtable: u32, slot: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let owned = g.u32(this.wrapping_add(slot))?;
    g.set_u32(this, vtable)?;
    if owned != 0 {
        free_to_current_heap(cpu, g, game, FRAME, u64::from(owned))?;
        g.set_u32(this.wrapping_add(slot), 0)?;
    }
    g.set_u32(this, STATE_VTABLE)?;
    call(cpu, g, game, STATE_DESTROY, FRAME, &[this_raw])?;
    Ok(())
}

/// `lvx128`: the four words of the 16-byte block `at` falls in.
fn load_vector(g: &Guest, at: u32) -> Result<[u32; 4]> {
    let block = at & !0xF;
    Ok([g.u32(block)?, g.u32(block.wrapping_add(4))?, g.u32(block.wrapping_add(8))?, g.u32(block.wrapping_add(12))?])
}

/// `stvx128`: the four words into the 16-byte block `at` falls in.
fn store_vector(g: &mut Guest, at: u32, words: [u32; 4]) -> Result<()> {
    let block = at & !0xF;
    for (k, word) in (0u32..).zip(words) {
        g.set_u32(block.wrapping_add(4 * k), word)?;
    }
    Ok(())
}

/// Field `key` of `collection` (`sub_82B72420(collection, key, 0)`), or the zero block when it has
/// none.
fn field_or_none(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, collection: u32, key: u64) -> Result<u32> {
    let found = call(cpu, g, game, FIELD_OF, frame, &[u64::from(collection), key, 0])? as u32;
    Ok(if found == 0 { NO_FIELD } else { found })
}

/// `slw`: the low word shifted left by the low six bits of `by`, zero past 31.
fn shift_left_word(value: u32, by: u64) -> u32 {
    let by = (by & 0x3F) as u32;
    if by >= 32 { 0 } else { value << by }
}

/// `divw`: the low words, signed; zero for a zero divisor and for `i32::MIN / -1` (as the
/// interpreter does).
fn divide_word(dividend: u32, divisor: u32) -> u32 {
    let (x, y) = (dividend as i32, divisor as i32);
    if y == 0 || (x == i32::MIN && y == -1) { 0 } else { (x / y) as u32 }
}

// ---------------------------------------------------------------- the player states

/// `sub_824F9420(this, flags)`: the deleting destructor of the state `sub_824F9380` makes (vtable
/// 0x822FD4D0).
pub(crate) fn state_9380_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_then_delete(cpu, g, game, 0x824F_9488)
}

/// `sub_824F9488(this)`: that state's destructor; it owns the block at `+0x40`.
pub(crate) fn state_9380_destroy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_owning(cpu, g, game, 0x822F_D4D0, 0x40)
}

/// `sub_824F88A8(this, flags)`: the deleting destructor of the state `sub_824F8808` makes (vtable
/// 0x822FD520).
pub(crate) fn state_8808_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_then_delete(cpu, g, game, 0x824F_8910)
}

/// `sub_824F8910(this)`: that state's destructor; it owns the block at `+0x44`.
pub(crate) fn state_8808_destroy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_owning(cpu, g, game, 0x822F_D520, 0x44)
}

/// `sub_824F8A68(this, flags)`: the deleting destructor of the state `sub_824F89C8` makes (vtable
/// 0x822FD570).
pub(crate) fn state_89c8_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_then_delete(cpu, g, game, 0x824F_8AD0)
}

/// `sub_824F8AD0(this)`: that state's destructor; it owns the block at `+0x44`.
pub(crate) fn state_89c8_destroy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_owning(cpu, g, game, 0x822F_D570, 0x44)
}

/// `sub_824F9870(this, flags)`: the deleting destructor of the state `sub_824F9790` makes (vtable
/// 0x822FD3AC).
pub(crate) fn state_9790_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_then_delete(cpu, g, game, 0x824F_98D8)
}

/// `sub_824F98D8(this)`: that state's destructor: its values cleared (`+0x40`, `+0x44`, `+0x54`,
/// the double at `+0x58`, the three floats from `+0x48` set to 0.0), its collection `+0x80`
/// released, then the base class's.
pub(crate) fn state_9790_destroy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(this, 0x822F_D3AC)?;
    g.set_u32(at(0x40), 0)?;
    g.set_u32(at(0x44), 0)?;
    g.set_u32(at(0x54), 0)?;
    let zero = g.u32(ZERO)?;
    g.set_u64(at(0x58), 0)?;
    g.set_u32(at(0x48), zero)?;
    g.set_u32(at(0x4C), zero)?;
    g.set_u32(at(0x50), zero)?;
    let collection = g.u32(at(0x80))?;
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    g.set_u32(this, STATE_VTABLE)?;
    call(cpu, g, game, STATE_DESTROY, FRAME, &[this_raw])?;
    Ok(())
}

/// `sub_824F9960(this, value)`: the state `sub_824F9790` makes takes a 0x20-byte value: the four
/// doublewords to `+0x40`, the floats `+0x48`, `+0x4C` and `+0x50` (as they stand after the copy)
/// with a zero word through the frame into the vector at `+0x70`, the collection of class
/// 0xF0CEF367088EFFF8 keyed by `+0x58` into `+0x80` (`sub_82B69B08`, `sub_82B6D218`), then
/// `sub_828DF6F0(this, 0)`.
pub(crate) fn state_9790_assign(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const CLASS: u64 = 0xF0CE_F367_088E_FFF8;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let value = cpu.r[4] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let from = |offset: u32| value.wrapping_add(offset);
    let local = frame_base(cpu, FRAME).wrapping_add(0x50);
    let word = g.u64(value)?;
    g.set_u64(at(0x40), word)?;
    let word = g.u64(from(8))?;
    g.set_u64(at(0x48), word)?;
    let second = g.u32(at(0x4C))?;
    let third_pair = g.u64(from(0x10))?;
    let first = g.u32(at(0x48))?;
    g.set_u64(at(0x50), third_pair)?;
    let third = g.u32(at(0x50))?;
    g.set_u32(local, first)?;
    let key = g.u64(from(0x18))?;
    g.set_u32(local.wrapping_add(4), second)?;
    g.set_u64(at(0x58), key)?;
    g.set_u32(local.wrapping_add(8), third)?;
    g.set_u32(local.wrapping_add(0xC), 0)?;
    let vector = load_vector(g, local)?;
    store_vector(g, at(0x70), vector)?;
    let key = g.u64(at(0x58))?;
    let collection = call(cpu, g, game, 0x82B6_9B08, FRAME, &[CLASS, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[this_raw.wrapping_add(0x80), collection])?;
    call(cpu, g, game, STATE_SET, FRAME, &[this_raw, 0])?;
    Ok(())
}

/// `sub_824F9A18(this)`: that state's stop: the base reset (`sub_828DF770`), then its values
/// cleared as its destructor clears them; returns 1.
pub(crate) fn state_9790_stop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    call(cpu, g, game, STATE_RESET, FRAME, &[this_raw])?;
    g.set_u32(at(0x40), 0)?;
    g.set_u32(at(0x44), 0)?;
    let zero = g.u32(ZERO)?;
    g.set_u32(at(0x54), 0)?;
    g.set_u32(at(0x48), zero)?;
    g.set_u64(at(0x58), 0)?;
    g.set_u32(at(0x4C), zero)?;
    g.set_u32(at(0x50), zero)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_824F9F50(this, flags)`: the deleting destructor of the state `sub_824F9E48` makes (vtable
/// 0x822FD26C): `+0x90` cleared, the base class's destructor, then [`delete_if`].
pub(crate) fn state_9e48_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(0x90), 0)?;
    g.set_u32(this, STATE_VTABLE)?;
    call(cpu, g, game, STATE_DESTROY, FRAME, &[this_raw])?;
    delete_if(cpu, g, game, FRAME, this_raw, flags)
}

/// `sub_824F9D38(this, flags)`: the deleting destructor of the state `sub_824F9598` makes (vtable
/// 0x822FD21C): the base class's destructor, then [`delete_if`].
pub(crate) fn state_9598_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this_raw as u32, STATE_VTABLE)?;
    call(cpu, g, game, STATE_DESTROY, FRAME, &[this_raw])?;
    delete_if(cpu, g, game, FRAME, this_raw, flags)
}

/// `sub_824F9738(this)`: the stop of the state `sub_824F9678` makes (vtable 0x822FD2BC): the base
/// reset, `+0x44` cleared; returns 1.
pub(crate) fn state_9678_stop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    call(cpu, g, game, STATE_RESET, FRAME, &[this_raw])?;
    g.set_u32((this_raw as u32).wrapping_add(0x44), 0)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_824F9B48(this, value)`: the state `sub_824F9AA8` makes (vtable 0x822FD3FC) takes a value:
/// `sub_828DF6F0(this, value)`, then the value's vector into `+0x40` (`lvx128`/`stvx128`, the
/// 16-byte blocks) and its doubleword `+0x10` into `+0x50`.
pub(crate) fn state_9aa8_assign(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, value_raw) = (cpu.r[3], cpu.r[4]);
    let (this, value) = (this_raw as u32, value_raw as u32);
    call(cpu, g, game, STATE_SET, FRAME, &[this_raw, value_raw])?;
    let vector = load_vector(g, value)?;
    store_vector(g, this.wrapping_add(0x40), vector)?;
    let word = g.u64(value.wrapping_add(0x10))?;
    g.set_u64(this.wrapping_add(0x50), word)?;
    Ok(())
}

/// `sub_824F9B98(this)`: that state's stop: the base reset, then the vector at `+0x40` has its
/// first three floats set to 0.0 lane by lane through the frame (the original's `stfs`,
/// `lvx128`, `stvx128` sequence, the fourth lane kept), `+0x50` cleared; returns 1.
pub(crate) fn state_9aa8_stop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let vector_at = this.wrapping_add(0x40);
    let local = frame_base(cpu, FRAME).wrapping_add(0x50);
    call(cpu, g, game, STATE_RESET, FRAME, &[this_raw])?;
    let zero = g.u32(ZERO)?;
    let original = load_vector(g, vector_at)?;
    store_vector(g, local, original)?;
    g.set_u32(local, zero)?;
    let first = load_vector(g, local)?;
    store_vector(g, local, first)?;
    g.set_u32(local.wrapping_add(4), zero)?;
    let second = load_vector(g, local)?;
    store_vector(g, local, second)?;
    store_vector(g, vector_at, first)?;
    g.set_u32(local.wrapping_add(8), zero)?;
    let third = load_vector(g, local)?;
    store_vector(g, vector_at, second)?;
    store_vector(g, vector_at, third)?;
    g.set_u64(this.wrapping_add(0x50), 0)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_824F9DA8(this, value)`: the state `sub_824F9C50` makes (vtable 0x822FD44C) takes a value:
/// 0x38 bytes of it into `+0x40`, then `sub_828DF6F0(this, value)`.
pub(crate) fn state_9c50_assign(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this, value) = (cpu.r[3], cpu.r[4]);
    call(cpu, g, game, COPY, FRAME, &[this.wrapping_add(0x40), value, 0x38])?;
    call(cpu, g, game, STATE_SET, FRAME, &[this, value])?;
    Ok(())
}

/// `sub_824F9158(this, value)`: the state `sub_824F90A0` makes (vtable 0x822FD338) takes a value:
/// 0x60 bytes of it into `+0x40`, `sub_828DF6F0(this, value)`, then its attributes reloaded
/// ([`state_90a0_load`]).
pub(crate) fn state_90a0_assign(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this, value) = (cpu.r[3], cpu.r[4]);
    call(cpu, g, game, COPY, FRAME, &[this.wrapping_add(0x40), value, 0x60])?;
    call(cpu, g, game, STATE_SET, FRAME, &[this, value])?;
    call(cpu, g, game, 0x824F_91B0, FRAME, &[this])?;
    Ok(())
}

/// `sub_824F91B0(this)`: that state's attribute load. The instance key is entry `+0x54` of the
/// 64-bit table `[0x830CFDDC]` (from index 0x37CF), or 0xD7EDBD362D7D2152 when that entry is 0; its
/// instance (`sub_82483768` into the frame at `+0x50`) gives `+0x84` (field 0x871BDC669F2B1844),
/// `+0x60` and `+0x58` (`sub_824F2630` and the instance's layout `+4`), `+0x98` (the float
/// `sub_824A9E48(+0x54)` returns), `+0x64` .. `+0x74` and `+0x80` (the field getters
/// `sub_82483A88`, `sub_82483980`, `sub_82483A30`, `sub_82483928`, `sub_824839D8`,
/// `sub_82483820`), `+0x7C` (field 0x68BB61E508841729) and `+0x9C` (field 0xA27215A909135B62);
/// fields a collection lacks read the zero block. Then the collection is released.
pub(crate) fn state_90a0_load(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const KEYS: u32 = 0x830C_FDDC;
    const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let local = frame_base(cpu, FRAME).wrapping_add(0x50);
    let index = g.u32(at(0x54))?;
    let table = g.u32(KEYS)?;
    let mut key = g.u64((index.wrapping_add(0x37CF) << 3).wrapping_add(table))?;
    if key == 0 {
        key = DEFAULT_KEY;
    }
    call(cpu, g, game, 0x8248_3768, FRAME, &[u64::from(local), key])?;
    let collection = g.u32(local)?;
    if collection == 0 {
        return Ok(());
    }
    let field = field_or_none(cpu, g, game, FRAME, collection, 0x871B_DC66_9F2B_1844)?;
    let word = g.u32(field)?;
    g.set_u32(at(0x84), word)?;
    let found = call(cpu, g, game, 0x824F_2630, FRAME, &[u64::from(local)])? as u32;
    let layout = g.u32(local.wrapping_add(4))?;
    let id = g.u32(at(0x54))?;
    let word = g.u32(found)?;
    g.set_u32(at(0x60), word)?;
    let word = g.u32(layout.wrapping_add(4))?;
    g.set_u32(at(0x58), word)?;
    call(cpu, g, game, 0x824A_9E48, FRAME, &[u64::from(id)])?;
    fp::store_single(g, at(0x98), cpu.f[1])?;
    for (getter, offset) in [(0x8248_3A88u32, 0x64u32), (0x8248_3980, 0x68), (0x8248_3A30, 0x6C), (0x8248_3928, 0x70), (0x8248_39D8, 0x74)] {
        let found = call(cpu, g, game, getter, FRAME, &[u64::from(local)])? as u32;
        let word = g.u32(found)?;
        g.set_u32(at(offset), word)?;
    }
    let field = field_or_none(cpu, g, game, FRAME, collection, 0x68BB_61E5_0884_1729)?;
    let word = g.u32(field)?;
    g.set_u32(at(0x7C), word)?;
    let found = call(cpu, g, game, 0x8248_3820, FRAME, &[u64::from(local)])? as u32;
    let word = g.u32(found)?;
    g.set_u32(at(0x80), word)?;
    let field = field_or_none(cpu, g, game, FRAME, collection, 0xA272_15A9_0913_5B62)?;
    let word = g.u32(field)?;
    g.set_u32(at(0x9C), word)?;
    call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    Ok(())
}

/// `sub_824F9DF8(this)`: that state's stop: the base reset; returns whether it returned a nonzero
/// low byte (0 or 1).
pub(crate) fn state_90a0_stop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3];
    let reset = call(cpu, g, game, STATE_RESET, FRAME, &[this])?;
    cpu.r[3] = u64::from(reset as u8 != 0);
    Ok(())
}

/// `sub_828DF648(this)`: the state base class's destructor: every child on the lists `+0x20` and
/// `+0x24` (linked through `+4`) deleted (`[[child]](child, 1)`), then `+0x20`, `+0x24`, `+0x2C`
/// and `+0x30` cleared.
pub(crate) fn state_destroy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    for list in [0x20u32, 0x24] {
        let mut child = g.u32(this.wrapping_add(list))?;
        while child != 0 {
            let next = g.u32(child.wrapping_add(4))?;
            let delete = g.u32(g.u32(child)?)?;
            call(cpu, g, game, delete, FRAME, &[u64::from(child), 1])?;
            child = next;
        }
    }
    for offset in [0x20u32, 0x24, 0x2C, 0x30] {
        g.set_u32(this.wrapping_add(offset), 0)?;
    }
    cpu.r[3] = 0;
    Ok(())
}

// ---------------------------------------------------------------- other classes

/// `sub_828DEF38(this)`: the traffic car's (vtable 0x822FD298) children released: the byte `+0x18`
/// and `+0x14` cleared, then every child on the list `+0x10` (linked through `+4`) stopped (its
/// slot 7) and deleted (`[[child]](child, 1)`), then `+0x10` and `+0x14` cleared.
pub(crate) fn traffic_release_children(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    let mut child = g.u32(this.wrapping_add(0x10))?;
    g.set_u8(this.wrapping_add(0x18), 0)?;
    g.set_u32(this.wrapping_add(0x14), 0)?;
    while child != 0 {
        let current = child;
        child = g.u32(current.wrapping_add(4))?;
        let stop = g.u32(g.u32(current)?.wrapping_add(0x1C))?;
        call(cpu, g, game, stop, FRAME, &[u64::from(current)])?;
        let delete = g.u32(g.u32(current)?)?;
        call(cpu, g, game, delete, FRAME, &[u64::from(current), 1])?;
    }
    g.set_u32(this.wrapping_add(0x10), 0)?;
    g.set_u32(this.wrapping_add(0x14), 0)?;
    Ok(())
}

/// `sub_828E9D00(this)`: the destructor of the event owner with vtable 0x82316568: its entries
/// released ([`event_owner_release`]), its bank's handles `sub_828DCEE0` and `sub_828DCF80`
/// (`[+8]`, `[+0x14]`), `+0x14` and `+0x18` cleared, its two lists `+0x80` and `+0x28` destroyed
/// (`sub_824AD7B8`).
pub(crate) fn event_owner_destroy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u32(this, 0x8231_6568)?;
    call(cpu, g, game, 0x828E_9ED8, FRAME, &[this_raw])?;
    for function in [0x828D_CEE0u32, 0x828D_CF80] {
        let (handle, owner) = (g.u32(this.wrapping_add(0x14))?, g.u32(this.wrapping_add(8))?);
        call(cpu, g, game, function, FRAME, &[u64::from(owner), u64::from(handle)])?;
    }
    g.set_u32(this.wrapping_add(0x14), 0)?;
    g.set_u32(this.wrapping_add(0x18), 0)?;
    call(cpu, g, game, 0x824A_D7B8, FRAME, &[this_raw.wrapping_add(0x80)])?;
    call(cpu, g, game, 0x824A_D7B8, FRAME, &[this_raw.wrapping_add(0x28)])?;
    Ok(())
}

/// The event owner's allocator for the heap that `index` names: record `[index]` (0x6C bytes) of
/// the heap manager's table (`[[0x830CFEEC] + 4] + 0xC1B4`), its object at `+0xC`. The manager is
/// made first when missing (`sub_828AB0E8`) when `make` is set.
fn owner_allocator(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, index_at: u32, make: bool) -> Result<u64> {
    const MANAGER: u32 = 0x830C_FEEC;
    let mut manager = g.u32(MANAGER)?;
    if make && manager == 0 {
        call(cpu, g, game, 0x828A_B0E8, frame, &[])?;
        manager = g.u32(MANAGER)?;
    }
    let records = g.u32(g.u32(manager.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    let index = g.u32(index_at)?;
    Ok(u64::from(records) + u64::from(index) * 0x6C + 0xC)
}

/// `sub_828E9ED8(this)`: the event owner releases its entries. Each entry on the list `+0x28` has
/// its object `+0x1C` stopped (slot 7) and cleared; `sub_828EA4E0(this, 0)`; then each entry on the
/// list `+0x80`: when the owner's slot 6 answers 1 for the entry's key `+0x18`, its object `+0x14`
/// is stopped and cleared, and unless another entry on the list shares its key and id `+8` it is
/// returned to the bank (`sub_828DCE68([+8], [+0x14], id, 1)`, state `+4` = 2) and kept;
/// otherwise the entry is unlinked (`sub_828DD240` through the frame) and freed to the allocator
/// of heap `[0x830BD600]`. Last, the owner's `+0x48` is told (its slot 2) the allocator of heap
/// `[0x83036220]` (0 when null) and the byte `+0x4C` cleared.
pub(crate) fn event_owner_release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    const ENTRY_HEAP: u32 = 0x830B_D600;
    const OWNER_HEAP: u32 = 0x8303_6220;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let sp = frame_base(cpu, FRAME);
    let stop_object = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32| -> Result<()> {
        let object = g.u32(slot)?;
        if object != 0 {
            let stop = g.u32(g.u32(object)?.wrapping_add(0x1C))?;
            call(cpu, g, game, stop, FRAME, &[u64::from(object)])?;
            g.set_u32(slot, 0)?;
        }
        Ok(())
    };
    let first = this.wrapping_add(0x28);
    let mut node = g.u32(first)?;
    while node != first {
        let entry = g.u32(node.wrapping_add(8))?;
        stop_object(cpu, g, game, entry.wrapping_add(0x1C))?;
        node = g.u32(node)?;
    }
    call(cpu, g, game, 0x828E_A4E0, FRAME, &[this_raw, 0])?;
    let list = this.wrapping_add(0x80);
    let mut node = g.u32(list)?;
    while node != list {
        let vtable = g.u32(this)?;
        let entry = g.u32(node.wrapping_add(8))?;
        let check = g.u32(vtable.wrapping_add(0x18))?;
        let key = g.u64(entry.wrapping_add(0x18))?;
        let answer = call(cpu, g, game, check, FRAME, &[this_raw, key])?;
        let out = if answer as u32 as i32 == 1 {
            stop_object(cpu, g, game, entry.wrapping_add(0x14))?;
            let id = g.u32(entry.wrapping_add(8))?;
            let key = g.u64(entry.wrapping_add(0x18))?;
            let mut other = g.u32(list)?;
            let mut sharing = 0u32;
            while other != list {
                let candidate = g.u32(other.wrapping_add(8))?;
                if g.u64(candidate.wrapping_add(0x18))? == key && g.u32(candidate.wrapping_add(8))? == id {
                    sharing = sharing.wrapping_add(1);
                }
                other = g.u32(other)?;
            }
            if (sharing as i32) <= 1 {
                let (owner, handle) = (g.u32(this.wrapping_add(8))?, g.u32(this.wrapping_add(0x14))?);
                call(cpu, g, game, 0x828D_CE68, FRAME, &[u64::from(owner), u64::from(handle), u64::from(id), 1])?;
                g.set_u32(entry.wrapping_add(4), 2)?;
                node = g.u32(node)?;
                continue;
            }
            0x54
        } else {
            0x58
        };
        let at = sp.wrapping_add(0x50);
        g.set_u32(at, node)?;
        let next_at = call(cpu, g, game, 0x828D_D240, FRAME, &[u64::from(sp.wrapping_add(out)), u64::from(list), u64::from(at)])?;
        node = g.u32(next_at as u32)?;
        let allocator = owner_allocator(cpu, g, game, FRAME, ENTRY_HEAP, true)?;
        free_to(cpu, g, game, FRAME, allocator, u64::from(entry))?;
    }
    let listener = g.u32(this.wrapping_add(0x48))?;
    let allocator = owner_allocator(cpu, g, game, FRAME, OWNER_HEAP, false)?;
    let tell = g.u32(g.u32(listener)?.wrapping_add(8))?;
    cpu.r[6] = 0u64.wrapping_sub(allocator);
    let handed = if allocator as u32 == 0 { 0 } else { allocator.wrapping_add(4) };
    call(cpu, g, game, tell, FRAME, &[u64::from(listener), handed])?;
    g.set_u8(this.wrapping_add(0x4C), 0)?;
    Ok(())
}

/// `sub_828EB790(this, flags)`: the event tree's deleting destructor (vtable 0x823165D0): its node
/// block `+0x17B4` freed unless inline ([`free_unless_inline`]), then [`delete_if`].
pub(crate) fn event_tree_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this_raw as u32, 0x8231_65D0)?;
    call(cpu, g, game, 0x826E_1528, FRAME, &[this_raw.wrapping_add(0x17B4)])?;
    delete_if(cpu, g, game, FRAME, this_raw, flags)
}

/// `sub_828EB950(this, context)`: the event tree's reset: its root `+0x10` (when set) handed to
/// `sub_8254D7C0(context, root)` and cleared, `+0x17B0` cleared, the node cursor `+0x17B8` back to
/// the block `+0x17B4`.
pub(crate) fn event_tree_reset(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let context = cpu.r[4];
    cpu.r[3] = context;
    let root = g.u32(this.wrapping_add(0x10))?;
    if root != 0 {
        call(cpu, g, game, 0x8254_D7C0, FRAME, &[context, u64::from(root)])?;
        g.set_u32(this.wrapping_add(0x10), 0)?;
    }
    g.set_u32(this.wrapping_add(0x17B0), 0)?;
    let nodes = g.u32(this.wrapping_add(0x17B4))?;
    g.set_u32(this.wrapping_add(0x17B8), nodes)?;
    Ok(())
}

/// `sub_82DD8BC8(this, a, b, indices, base)`: the event tree keeps the indices (a word vector
/// `[begin, end)`) its slot 4 accepts: each is tested as `(this, a, b, base + 4 * index)`; a
/// rejected one is overwritten by the last and the vector shortened.
pub(crate) fn event_tree_filter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this, a, b, indices, base) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6] as u32, cpu.r[7]);
    let end_at = indices.wrapping_add(4);
    let mut at = g.u32(indices)?;
    while at != g.u32(end_at)? {
        let test = g.u32(g.u32(this as u32)?.wrapping_add(0x10))?;
        let index = g.u32(at)?;
        let slot = u64::from(index << 2).wrapping_add(base);
        let keep = call(cpu, g, game, test, FRAME, &[this, a, b, slot])? as u8 != 0;
        if keep {
            at = at.wrapping_add(4);
        } else {
            let last = g.u32(g.u32(end_at)?.wrapping_sub(4))?;
            g.set_u32(at, last)?;
            let end = g.u32(end_at)?;
            g.set_u32(end_at, end.wrapping_sub(4))?;
        }
    }
    Ok(())
}

/// `sub_826E1528(this)`: the block `[this]` goes back to the current heap unless it is null or the
/// inline buffer `[this + 0x10]`.
pub(crate) fn free_unless_inline(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3] as u32;
    let block = g.u32(this)?;
    if block == 0 || block == g.u32(this.wrapping_add(0x10))? {
        return Ok(());
    }
    free_to_current_heap(cpu, g, game, FRAME, u64::from(block))
}

/// `sub_8254D7C0(this, value)`: a 0x14-byte message in the frame (zeroed, `value` first) to
/// `this`'s slot 7.
pub(crate) fn send_value_message(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this, value) = (cpu.r[3], cpu.r[4]);
    let message = frame_base(cpu, FRAME).wrapping_add(0x50);
    let vtable = g.u32(this as u32)?;
    for k in 0..5u32 {
        g.set_u32(message.wrapping_add(4 * k), 0)?;
    }
    g.set_u32(message, value as u32)?;
    let send = g.u32(vtable.wrapping_add(0x1C))?;
    call(cpu, g, game, send, FRAME, &[this, u64::from(message)])?;
    Ok(())
}

/// `sub_82974CB8(this, flags)`: the voice heap's deleting destructor (vtable 0x82317184): its
/// vtable to 0x8231718C, the singleton `[0x83084348]` cleared, then [`delete_if`].
pub(crate) fn voice_heap_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (this, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this as u32, 0x8231_718C)?;
    g.set_u32(0x8308_4348, 0)?;
    delete_if(cpu, g, game, FRAME, this, flags)
}

/// `sub_82495138(this, flags)`: the deleting destructor of the object with vtable 0x822FBDC0:
/// `sub_824951A0(this)`, then [`delete_if`].
pub(crate) fn object_bdc0_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    destroy_then_delete(cpu, g, game, 0x8249_51A0)
}

/// `sub_826AF700(this, flags)`: the deleting destructor of the object with vtable 0x8230C738 (its
/// vtable stays 0x8230C738), then [`delete_if`].
pub(crate) fn object_c738_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (this, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this as u32, 0x8230_C738)?;
    delete_if(cpu, g, game, FRAME, this, flags)
}

/// `sub_82DF4950(this, flags)`: that object's slot-1 deleting destructor: its vtable to its base's
/// (0x823295F8), then [`delete_if`].
pub(crate) fn object_c738_base_delete(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (this, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this as u32, 0x8232_95F8)?;
    delete_if(cpu, g, game, FRAME, this, flags)
}

// ---------------------------------------------------------------- the stream player

/// What a waiting stream does each round: the pump object's slot 1 (`[0x83084550]`, when set) with
/// `(pump, 0)`.
fn pump(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<()> {
    let pump = g.u32(PUMP)?;
    if pump != 0 {
        let run = g.u32(g.u32(pump)?.wrapping_add(4))?;
        call(cpu, g, game, run, frame, &[u64::from(pump), 0])?;
    }
    Ok(())
}

/// `sub_82EC0B60(player)`: the stream player releases its stream `[player + 8]`: stopped
/// ([`stream_stop`]); while its state `+0x54` is 1 it pumps and yields (`SwitchToThread`); `+0`
/// cleared; when it has a source `+0x190` and bit 0 of `+4` is clear, a close job is built at
/// `+0x1A0` (`+0x1A8` done flag, the source, the completion 0x82B61BB8, the source's handle `+8`,
/// the run function 0x82A877B0), started (`sub_82A89620(handle, job, 0)`) and waited for (pump, `sub_82EE24A8(1, 1)`);
/// then its lists freed ([`stream_free_lists`]) and the stream itself freed to the core allocator.
pub(crate) fn stream_release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let player = cpu.r[3];
    let this = g.u32((player as u32).wrapping_add(8))?;
    let at = |offset: u32| this.wrapping_add(offset);
    call(cpu, g, game, STREAM_STOP, FRAME, &[player])?;
    while g.u32(at(0x54))? as i32 == 1 {
        pump(cpu, g, game, FRAME)?;
        call(cpu, g, game, SWITCH_TO_THREAD, FRAME, &[])?;
    }
    let source = g.u32(at(0x190))?;
    g.set_u32(this, 0)?;
    if source != 0 && g.u32(at(4))? & 1 == 0 {
        let job = at(0x1A0);
        g.set_u32(at(0x1A8), 0)?;
        g.set_u32(at(0x1B4), source)?;
        g.set_u8(at(0x1AC), 0)?;
        g.set_u8(at(0x1AD), 0)?;
        g.set_u32(at(0x1B0), 0)?;
        g.set_u32(at(0x1B8), 0)?;
        g.set_u32(at(0x1BC), JOB_DONE)?;
        g.set_u64(at(0x1C0), 0)?;
        g.set_u64(at(0x1C8), 0)?;
        g.set_u32(at(0x1D0), 0)?;
        g.set_u64(at(0x1D8), 0)?;
        let handle = g.u32(source.wrapping_add(8))?;
        g.set_u32(at(0x1E0), handle)?;
        g.set_u32(at(0x1E4), JOB_RUN)?;
        g.set_u32(at(0x1E8), 0)?;
        g.set_u32(at(0x1EC), 0)?;
        call(cpu, g, game, JOB_START, FRAME, &[u64::from(handle), u64::from(job), 0])?;
        while g.u32(job.wrapping_add(8))? as i32 == 0 {
            pump(cpu, g, game, FRAME)?;
            call(cpu, g, game, SLEEP, FRAME, &[1, 1])?;
        }
    }
    call(cpu, g, game, STREAM_FREE_LISTS, FRAME, &[u64::from(this)])?;
    let allocator = g.u32(ALLOCATOR)?;
    free_to(cpu, g, game, FRAME, u64::from(allocator), u64::from(this))
}

/// `sub_82EC1180(player)`: the stream stops: every request at the head `+0x80` in state 1 or 2
/// cancelled ([`stream_cancel`]); the requests from `+0x78` to `+0x7C` retired
/// ([`stream_retire_request`]); the last request's state set to 4; every block on `+0x38` emptied
/// (`+0x10`); the pending bytes `+0x68` consumed ([`stream_consume`]); then under the stream's lock
/// every job on `+0x40` marked 2, a state `+0x54` of 2 reset to 0 and bit 2 of `+4` cleared.
pub(crate) fn stream_stop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let player = cpu.r[3];
    let this = g.u32((player as u32).wrapping_add(8))?;
    let at = |offset: u32| this.wrapping_add(offset);
    let mut request = g.u32(at(0x80))?;
    if request == 0 {
        return Ok(());
    }
    loop {
        let state = g.u32(request.wrapping_add(4))? as i32;
        if state != 1 && state != 2 {
            break;
        }
        let id = g.u32(request)?;
        call(cpu, g, game, STREAM_CANCEL, FRAME, &[player, u64::from(id)])?;
        request = g.u32(at(0x80))?;
    }
    while g.u32(at(0x78))? != g.u32(at(0x7C))? {
        let head = g.u32(at(0x78))?;
        call(cpu, g, game, STREAM_RETIRE, FRAME, &[u64::from(this), u64::from(head)])?;
    }
    let last = g.u32(at(0x7C))?;
    g.set_u32(last.wrapping_add(4), 4)?;
    let blocks = at(0x38);
    let mut block = g.u32(blocks)?;
    while block != blocks {
        g.set_u32(block.wrapping_add(0x10), 0)?;
        block = g.u32(block)?;
    }
    let pending = g.u32(at(0x68))?;
    call(cpu, g, game, STREAM_CONSUME, FRAME, &[u64::from(this), u64::from(pending)])?;
    let section = u64::from(this).wrapping_add(8);
    call(cpu, g, game, ENTER, FRAME, &[section])?;
    let jobs = at(0x40);
    let mut job = g.u32(jobs)?;
    while job != jobs {
        g.set_u32(job.wrapping_add(0x14), 2)?;
        job = g.u32(job)?;
    }
    if g.u32(at(0x54))? as i32 == 2 {
        g.set_u32(at(0x54), 0)?;
    }
    let flags = g.u32(at(4))?;
    g.set_u32(at(4), flags & !4)?;
    call(cpu, g, game, LEAVE, FRAME, &[section])?;
    Ok(())
}

/// `sub_82EC0FE0(player, id)`: under the stream's lock, request `id` (slot `id & 0xFF` of the
/// 0x148-byte table `+0x28`, `+0x2C` of them, when its id matches): a waiting one (state 1) is
/// retired; a running one (2, 3) is marked cancelled (4) and its jobs on `+0x40` with no result
/// yet give their bytes back (the block they read, counted along `+0x38`, loses `+0xC` bytes; the
/// stream consumes them; the job is marked 2); when any did, each block on `+0x38` is pointed at
/// the first unfinished job reading it (the jobs' list head when the block is empty).
pub(crate) fn stream_cancel(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let player = cpu.r[3] as u32;
    let id = cpu.r[4] as u32;
    let this = g.u32(player.wrapping_add(8))?;
    let at = |offset: u32| this.wrapping_add(offset);
    let section = u64::from(this).wrapping_add(8);
    call(cpu, g, game, ENTER, FRAME, &[section])?;
    let count = g.u32(at(0x2C))?;
    let slot = id & 0xFF;
    if (slot as i32) < (count as i32) {
        let entry_raw = u64::from(g.u32(at(0x28))?) + u64::from(slot) * 0x148;
        let entry = entry_raw as u32;
        if g.u32(entry)? == id {
            match g.u32(entry.wrapping_add(4))? {
                0 | 4 => {}
                1 => {
                    call(cpu, g, game, STREAM_RETIRE, FRAME, &[u64::from(this), entry_raw])?;
                }
                _ => cancel_running(cpu, g, game, FRAME, this, entry)?,
            }
        }
    }
    call(cpu, g, game, LEAVE, FRAME, &[section])?;
    Ok(())
}

/// [`stream_cancel`]'s running-request branch.
fn cancel_running(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this: u32, entry: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(entry.wrapping_add(4), 4)?;
    let jobs = at(0x40);
    let mut gave_back = false;
    let mut job = g.u32(jobs)?;
    while job != jobs {
        if g.u32(job.wrapping_add(8))? == g.u32(entry)? && g.u32(job.wrapping_add(0x14))? == 0 {
            let index = g.u32(job.wrapping_add(0x18))?;
            gave_back = true;
            let mut block = g.u32(at(0x38))?;
            if (index.wrapping_sub(1) as i32) > 0 {
                for _ in 0..index.wrapping_sub(1) {
                    block = g.u32(block)?;
                }
            }
            let left = g.u32(block.wrapping_add(0x10))?;
            let size = g.u32(job.wrapping_add(0xC))?;
            g.set_u32(block.wrapping_add(0x10), left.wrapping_sub(size))?;
            let size = g.u32(job.wrapping_add(0xC))?;
            call(cpu, g, game, STREAM_CONSUME, frame, &[u64::from(this), u64::from(size)])?;
            g.set_u32(job.wrapping_add(0x14), 2)?;
        }
        job = g.u32(job)?;
    }
    if !gave_back {
        return Ok(());
    }
    let blocks = at(0x38);
    let mut block = g.u32(blocks)?;
    while block != blocks {
        if g.u32(block.wrapping_add(0x10))? as i32 <= 0 {
            g.set_u32(block.wrapping_add(0x14), jobs)?;
        } else if g.u32(g.u32(block.wrapping_add(0x14))?.wrapping_add(0x14))? != 0 {
            let wanted = g.u32(block.wrapping_add(0xC))?;
            let mut job = g.u32(jobs)?;
            loop {
                if g.u32(job.wrapping_add(0x18))? == wanted && g.u32(job.wrapping_add(0x14))? == 0 {
                    g.set_u32(block.wrapping_add(0x14), job)?;
                    break;
                }
                job = g.u32(job)?;
            }
        }
        block = g.u32(block)?;
    }
    Ok(())
}

/// `sub_82EBF938(stream, bytes)`: the stream consumes `bytes` of its buffered `+0x68`. Under its
/// lock: while it plays (state `+0x54` 1) with its last request running (2) and the low-water
/// watch on (bit 2 of `+4`), a fill below `+0x224` per cent of the window `+0x48..+0x50` turns
/// the watch off and calls the low-water callback `+0x21C` (`([+0x38], [+0x220])`). After it,
/// crossing the mark `+0x60` downwards sets `+0x64` and, while playing, signals the job `+0x1A0`
/// (`sub_82A87CE8(job, [+0x5C])`).
pub(crate) fn stream_consume(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let bytes = cpu.r[4] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let section = this_raw.wrapping_add(8);
    call(cpu, g, game, ENTER, FRAME, &[section])?;
    let state = g.u32(at(0x54))?;
    let before = g.u32(at(0x68))?;
    let after = before.wrapping_sub(bytes);
    g.set_u32(at(0x68), after)?;
    if state as i32 == 1 && g.u32(g.u32(at(0x7C))?.wrapping_add(4))? as i32 == 2 {
        let flags = g.u32(at(4))?;
        if flags & 4 == 4 {
            let window = g.u32(at(0x50))?.wrapping_sub(g.u32(at(0x48))?);
            let threshold = g.u32(at(0x224))?;
            let fill = divide_word(before.wrapping_mul(100), window);
            if (fill as i32) < (threshold as i32) {
                let callback = g.u32(at(0x21C))?;
                g.set_u32(at(4), flags & !4)?;
                if callback != 0 {
                    let (context, data) = (g.u32(at(0x38))?, g.u32(at(0x220))?);
                    call(cpu, g, game, callback, FRAME, &[u64::from(context), u64::from(data)])?;
                }
            }
        }
    }
    call(cpu, g, game, LEAVE, FRAME, &[section])?;
    let mark = g.u32(at(0x60))? as i32;
    if before as i32 >= mark && (after as i32) < mark {
        let state = g.u32(at(0x54))?;
        g.set_u8(at(0x64), 1)?;
        if state as i32 == 1 {
            let id = g.u32(at(0x5C))?;
            call(cpu, g, game, JOB_SIGNAL, FRAME, &[this_raw.wrapping_add(0x1A0), u64::from(id)])?;
        }
    }
    Ok(())
}

/// `sub_82EBFB40(stream, request)`: the request leaves the queue (`+0x78` head, `+0x80` tail,
/// `+0x7C` the current one; linked through `+8` back and `+0xC` forward), its state `+4` cleared,
/// and it goes on the free list `+0x84`.
pub(crate) fn stream_retire_request(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let (this, request) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let at = |offset: u32| this.wrapping_add(offset);
    let field = |offset: u32| request.wrapping_add(offset);
    if request == g.u32(at(0x78))? {
        let next = g.u32(field(0xC))?;
        g.set_u32(at(0x78), next)?;
    } else {
        let back = g.u32(field(8))?;
        let next = g.u32(field(0xC))?;
        g.set_u32(back.wrapping_add(0xC), next)?;
    }
    if request == g.u32(at(0x80))? {
        let back = g.u32(field(8))?;
        g.set_u32(at(0x80), back)?;
    } else {
        let next = g.u32(field(0xC))?;
        let back = g.u32(field(8))?;
        g.set_u32(next.wrapping_add(8), back)?;
    }
    if request == g.u32(at(0x7C))? {
        let mut current = g.u32(field(0xC))?;
        if current == 0 {
            current = g.u32(field(8))?;
        }
        g.set_u32(at(0x7C), current)?;
    }
    g.set_u32(field(4), 0)?;
    let free = g.u32(at(0x84))?;
    g.set_u32(field(0xC), free)?;
    g.set_u32(at(0x84), request)?;
    Ok(())
}

/// `sub_82EC08B8(stream)`: the stream's lists freed to the core allocator: every node of `+0x40`,
/// of `+0x30` (`+0xC` cleared first) and of `+0x38` (`+8` cleared first), each unlinked as it goes;
/// then the block `+0x28`; then its bookkeeping words cleared.
pub(crate) fn stream_free_lists(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    for (list, clear) in [(0x40u32, None), (0x30, Some(0xCu32)), (0x38, Some(8))] {
        let head = this.wrapping_add(list);
        let mut node = g.u32(head)?;
        while node != head {
            let back = g.u32(node.wrapping_add(4))?;
            let next = g.u32(node)?;
            let allocator = g.u32(ALLOCATOR)?;
            g.set_u32(back, next)?;
            g.set_u32(next.wrapping_add(4), back)?;
            if let Some(offset) = clear {
                g.set_u32(node.wrapping_add(offset), 0)?;
            }
            free_to(cpu, g, game, FRAME, u64::from(allocator), u64::from(node))?;
            node = g.u32(head)?;
        }
    }
    let allocator = g.u32(ALLOCATOR)?;
    let block = g.u32(this.wrapping_add(0x28))?;
    free_to(cpu, g, game, FRAME, u64::from(allocator), u64::from(block))?;
    for offset in [0x28u32, 0x48, 0x4C, 0x50, 0x6C, 0x70, 0x74, 0x78, 0x7C, 0x80, 0x84, 0x8C, 0x190, 0x1B4, 0x1B8, 0x1D0, 0x1E0] {
        g.set_u32(this.wrapping_add(offset), 0)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- CRT and XAPI threads

/// `sub_82F54DE8(security, stack, start, argument, flags, id_out)`: `_beginthreadex`. A null
/// `start` sets errno EINVAL and reports an invalid parameter; otherwise per-thread data
/// (`calloc(1, 0xC4)`, initialised, `start`/`argument`/handle -1) and `CreateThread` with
/// `_threadstartex`; on failure the data is freed and the last error mapped to errno. Returns the
/// handle, or 0.
pub(crate) fn begin_thread_ex(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let [security, stack, start, argument, flags, id_out] = [cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7], cpu.r[8]];
    let local = frame_base(cpu, FRAME).wrapping_add(0x50);
    if start as u32 == 0 {
        let errno = call(cpu, g, game, ERRNO, FRAME, &[])? as u32;
        g.set_u32(errno, 0x16)?;
        call(cpu, g, game, INVALID_PARAMETER, FRAME, &[0, 0, 0, 0, 0])?;
        cpu.r[3] = 0;
        return Ok(());
    }
    call(cpu, g, game, CRT_CHECK, FRAME, &[])?;
    let data_raw = call(cpu, g, game, CALLOC, FRAME, &[1, 0xC4])?;
    let data = data_raw as u32;
    let mut error = 0u64;
    if data != 0 {
        call(cpu, g, game, INIT_THREAD_DATA, FRAME, &[data_raw, 0])?;
        g.set_u32(data.wrapping_add(0x54), start as u32)?;
        g.set_u32(data.wrapping_add(0x58), argument as u32)?;
        g.set_u32(data.wrapping_add(4), u32::MAX)?;
        let id_out = if id_out as u32 == 0 { u64::from(local) } else { id_out };
        let handle = call(cpu, g, game, CREATE_THREAD, FRAME, &[security, stack, THREAD_START_EX, data_raw, flags, id_out])?;
        if handle as u32 != 0 {
            return Ok(());
        }
        error = call(cpu, g, game, GET_LAST_ERROR, FRAME, &[])?;
    }
    call(cpu, g, game, FREE, FRAME, &[data_raw])?;
    if error as u32 != 0 {
        call(cpu, g, game, DOSMAPERR, FRAME, &[error])?;
    }
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_82F54D58(data)`: `_threadstartex`, the new thread's first code: the thread's TLS slot takes
/// `data` (on failure the thread exits with the last error) and `data` records the thread id; when
/// the slot already holds data, that takes the start, argument and handle and `data` is freed.
/// Then `_callthreadstartex`. Returns 0.
pub(crate) fn thread_start_ex(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let data_raw = cpu.r[3];
    let data = data_raw as u32;
    call(cpu, g, game, CRT_CHECK, FRAME, &[])?;
    call(cpu, g, game, TLS_INDEX_OF, FRAME, &[])?;
    let existing = call(cpu, g, game, TLS_GET, FRAME, &[])? as u32;
    if existing == 0 {
        let index = call(cpu, g, game, TLS_INDEX_OF, FRAME, &[])?;
        let stored = call(cpu, g, game, TLS_SET, FRAME, &[index, data_raw])?;
        if stored as u32 == 0 {
            let error = call(cpu, g, game, GET_LAST_ERROR, FRAME, &[])?;
            call(cpu, g, game, EXIT_THREAD, FRAME, &[error])?;
        }
        let id = call(cpu, g, game, CURRENT_THREAD_ID, FRAME, &[])?;
        g.set_u32(data, id as u32)?;
    } else {
        for offset in [0x54u32, 0x58, 4] {
            let word = g.u32(data.wrapping_add(offset))?;
            g.set_u32(existing.wrapping_add(offset), word)?;
        }
        call(cpu, g, game, FREE_THREAD_DATA, FRAME, &[data_raw])?;
    }
    call(cpu, g, game, CALL_THREAD_START, FRAME, &[])?;
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_82F54CD8()`: `_callthreadstartex`: the thread's start `+0x54` runs with its argument
/// `+0x58` (from `_getptd`), and the thread exits with what it returns.
pub(crate) fn call_thread_start(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let data = call(cpu, g, game, GET_THREAD_DATA, FRAME, &[])? as u32;
    let start = g.u32(data.wrapping_add(0x54))?;
    let argument = g.u32(data.wrapping_add(0x58))?;
    let code = call(cpu, g, game, start, FRAME, &[u64::from(argument)])?;
    call(cpu, g, game, EXIT_THREAD, FRAME, &[code])?;
    call(cpu, g, game, EXIT_QUICK, FRAME, &[])?;
    Ok(())
}

/// `sub_82EE21E8(security, stack, start, parameter, flags, id_out)`: `CreateThread`: its inner
/// form with any processor (-1) and `id_out` moved to r9.
pub(crate) fn create_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    cpu.r[9] = cpu.r[8];
    cpu.r[8] = u64::MAX;
    call(cpu, g, game, CREATE_THREAD_EX, 0, &[])?;
    Ok(())
}

/// `sub_82EEEA18(security, stack, start, parameter, flags, processor, id_out)`: `ExCreateThread`
/// with the thread thunk `sub_82EEF128`, the creation flags (bit 2 of `flags`, suspended, and the
/// processor's bit at 24); returns the handle, or 0 with the last error set.
pub(crate) fn create_thread_ex(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let [stack, start, parameter, flags, processor, id_out] = [cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7], cpu.r[8], cpu.r[9]];
    let handle_at = frame_base(cpu, FRAME).wrapping_add(0x50);
    let mut creation = u64::from((flags as u32 >> 2) & 1);
    if processor as u32 as i32 != -1 {
        creation |= u64::from(shift_left_word(1, processor) << 24);
    }
    cpu.r[9] = creation;
    let status = call(cpu, g, game, EX_CREATE_THREAD, FRAME, &[u64::from(handle_at), stack, id_out, THREAD_THUNK, start, parameter])?;
    if status as u32 as i32 >= 0 {
        cpu.r[3] = u64::from(g.u32(handle_at)?);
    } else {
        call(cpu, g, game, SET_LAST_ERROR_NT, FRAME, &[])?;
        cpu.r[3] = 0;
    }
    Ok(())
}

/// `sub_82EEF128(start, parameter)`: the thread thunk: attach notifications, `start(parameter)`,
/// detach notifications, then `ExTerminateThread` with its result.
pub(crate) fn thread_thunk(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (start, parameter) = (cpu.r[3] as u32, cpu.r[4]);
    let code_at = frame_base(cpu, FRAME).wrapping_add(0x50);
    g.set_u32(code_at, 0)?;
    call(cpu, g, game, NOTIFY_THREADS, FRAME, &[1])?;
    let code = call(cpu, g, game, start, FRAME, &[parameter])?;
    g.set_u32(code_at, code as u32)?;
    call(cpu, g, game, NOTIFY_THREADS, FRAME, &[0])?;
    let code = g.u32(code_at)?;
    call(cpu, g, game, EX_TERMINATE_THREAD, FRAME, &[u64::from(code)])?;
    Ok(())
}

/// `sub_82F6F538(code)`: `ExitThread`: detach notifications, then `ExTerminateThread(code)`.
pub(crate) fn exit_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let code = cpu.r[3];
    call(cpu, g, game, NOTIFY_THREADS, FRAME, &[0])?;
    call(cpu, g, game, EX_TERMINATE_THREAD, FRAME, &[code])?;
    Ok(())
}

/// `sub_82EE7678(attach)`: under the notification lock (0x82FAB2F0), every node on the list
/// 0x82FAB30C has its callback `+8` called with `attach`.
pub(crate) fn notify_threads(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const SECTION: u64 = 0xFFFF_FFFF_82FA_B2F0;
    const LIST: u32 = 0x82FA_B30C;
    let attach = cpu.r[3];
    call(cpu, g, game, ENTER, FRAME, &[SECTION])?;
    let mut node = g.u32(LIST)?;
    while node != LIST {
        let next = g.u32(node)?;
        let notify = g.u32(node.wrapping_add(8))?;
        call(cpu, g, game, notify, FRAME, &[attach])?;
        node = next;
    }
    call(cpu, g, game, LEAVE, FRAME, &[SECTION])?;
    Ok(())
}

/// `sub_82EE2060(thread, processor)`: the thread's ideal processor (`KeSetAffinityThread` with the
/// processor's bit, 0..5); returns the previous one (the highest bit of the old mask, 0 when none),
/// or -1 with the last error set (`STATUS_INVALID_PARAMETER` for a processor past 5).
pub(crate) fn set_thread_processor(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (thread, processor) = (cpu.r[3], cpu.r[4]);
    let sp = frame_base(cpu, FRAME);
    let (object_at, previous_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x54));
    let status = if processor as u32 >= 6 {
        0xFFFF_FFFF_C000_000D
    } else {
        let object_type = g.u32(THREAD_OBJECT_TYPE)?;
        let status = call(cpu, g, game, OB_REFERENCE, FRAME, &[thread, u64::from(object_type), u64::from(object_at)])?;
        if status as u32 as i32 >= 0 {
            let object = g.u32(object_at)?;
            let mask = shift_left_word(1, processor);
            let status = call(cpu, g, game, KE_SET_AFFINITY, FRAME, &[u64::from(object), u64::from(mask), u64::from(previous_at)])?;
            let object = g.u32(object_at)?;
            call(cpu, g, game, OB_DEREFERENCE, FRAME, &[u64::from(object)])?;
            status
        } else {
            status
        }
    };
    if (status as u32 as i32) < 0 {
        call(cpu, g, game, SET_LAST_ERROR_STATUS, FRAME, &[status])?;
        cpu.r[3] = u64::MAX;
    } else {
        let previous = g.u32(previous_at)?;
        cpu.r[3] = if previous == 0 { 0 } else { u64::from(31 - previous.leading_zeros()) };
    }
    Ok(())
}

/// `sub_82EE1ED0(thread, priority)`: `SetThreadPriority`: the kernel's base priority increment
/// (15 and -15, the time-critical and idle levels, become 16 and -16); returns 1, or 0 with the
/// last error set.
pub(crate) fn set_thread_priority(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (thread, priority) = (cpu.r[3], cpu.r[4]);
    let object_at = frame_base(cpu, FRAME).wrapping_add(0x50);
    let object_type = g.u32(THREAD_OBJECT_TYPE)?;
    let status = call(cpu, g, game, OB_REFERENCE, FRAME, &[thread, u64::from(object_type), u64::from(object_at)])?;
    if (status as u32 as i32) < 0 {
        call(cpu, g, game, SET_LAST_ERROR_STATUS, FRAME, &[])?;
        cpu.r[3] = 0;
        return Ok(());
    }
    let increment = match priority as u32 as i32 {
        15 => 16,
        -15 => (-16i64) as u64,
        _ => priority,
    };
    let object = g.u32(object_at)?;
    call(cpu, g, game, KE_SET_PRIORITY, FRAME, &[u64::from(object), increment])?;
    let object = g.u32(object_at)?;
    call(cpu, g, game, OB_DEREFERENCE, FRAME, &[u64::from(object)])?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82EE21A8(thread)`: `ResumeThread`: the previous suspend count, or -1 with the last error
/// set.
pub(crate) fn resume_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let count_at = frame_base(cpu, FRAME).wrapping_add(0x50);
    let thread = cpu.r[3];
    let status = call(cpu, g, game, NT_RESUME_THREAD, FRAME, &[thread, u64::from(count_at)])?;
    if status as u32 as i32 >= 0 {
        cpu.r[3] = u64::from(g.u32(count_at)?);
    } else {
        call(cpu, g, game, SET_LAST_ERROR_NT, FRAME, &[])?;
        cpu.r[3] = u64::MAX;
    }
    Ok(())
}

/// `sub_82EE2770()`: `SwitchToThread`: whether `NtYieldExecution` yielded (anything but
/// `STATUS_NO_YIELD_PERFORMED`, 0x40000024).
pub(crate) fn switch_to_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let status = call(cpu, g, game, NT_YIELD, FRAME, &[])?;
    cpu.r[3] = u64::from(status as u32 != 0x4000_0024);
    Ok(())
}

/// `sub_82EE26A8(code, flags, count, arguments)`: `RaiseException`: the exception record in the
/// frame (code, flags & 1, no inner record, this function's address, up to 15 arguments copied)
/// to `RtlRaiseException`.
pub(crate) fn raise_exception(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let (code, flags, count, arguments) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let record = frame_base(cpu, FRAME).wrapping_add(0x50);
    let at = |offset: u32| record.wrapping_add(offset);
    g.set_u32(record, code as u32)?;
    g.set_u32(at(8), 0)?;
    g.set_u32(at(4), flags as u32 & 1)?;
    g.set_u32(at(0xC), 0x82EE_26A8)?;
    if arguments as u32 == 0 {
        g.set_u32(at(0x10), 0)?;
    } else {
        let count = if count as u32 > 15 { 15 } else { count };
        g.set_u32(at(0x10), count as u32)?;
        if count as u32 != 0 {
            call(cpu, g, game, COPY_SMALL, FRAME, &[u64::from(at(0x14)), arguments, u64::from((count as u32) << 2)])?;
        }
    }
    call(cpu, g, game, RTL_RAISE, FRAME, &[u64::from(record)])?;
    Ok(())
}

/// `sub_82F57CB0(data)`: the per-thread data freed: its buffers `+0x24`, `+0x2C`, `+0x34`, `+0x3C`,
/// `+0x40`, `+0x44`, `+0x48` (when set) and its locale table `+0x5C` (unless the initial one), then
/// itself.
pub(crate) fn free_thread_data(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let data_raw = cpu.r[3];
    let data = data_raw as u32;
    if data == 0 {
        return Ok(());
    }
    for offset in [0x24u32, 0x2C, 0x34, 0x3C, 0x40, 0x44, 0x48] {
        let block = g.u32(data.wrapping_add(offset))?;
        if block != 0 {
            call(cpu, g, game, FREE, FRAME, &[u64::from(block)])?;
        }
    }
    let table = g.u32(data.wrapping_add(0x5C))?;
    if table != INITIAL_TABLE {
        call(cpu, g, game, FREE, FRAME, &[u64::from(table)])?;
    }
    call(cpu, g, game, FREE, FRAME, &[data_raw])?;
    Ok(())
}

/// `sub_82F57B88(data)`: the per-thread data's defaults: `+0x14` = 1, the initial locale table.
pub(crate) fn init_thread_data(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    let data = cpu.r[3] as u32;
    g.set_u32(data.wrapping_add(0x14), 1)?;
    g.set_u32(data.wrapping_add(0x5C), INITIAL_TABLE)
}

/// `sub_82F57B28()`: the CRT's TLS index `[0x82FB5700]`.
pub(crate) fn tls_index(cpu: &mut Cpu, g: &mut Guest) -> Result<()> {
    cpu.r[3] = u64::from(g.u32(TLS_INDEX)?);
    Ok(())
}

/// `sub_82F57B20(index)` / `sub_82F57B38(index, value)`: `TlsGetValue` / `TlsSetValue`, tail calls
/// to `KeTlsGetValue` / `KeTlsSetValue`.
pub(crate) fn tls_get(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    call(cpu, g, game, 0x82F9_CB74, 0, &[])?;
    Ok(())
}

pub(crate) fn tls_set(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    call(cpu, g, game, 0x82F9_CB84, 0, &[])?;
    Ok(())
}

/// `sub_82F51D80(begin, end)`: `_initterm`: every non-null function in `[begin, end)` called in
/// order (r3 left as the previous call leaves it).
pub(crate) fn initterm(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (mut at, end) = (cpu.r[3] as u32, cpu.r[4] as u32);
    while at < end {
        let function = g.u32(at)?;
        if function != 0 {
            call(cpu, g, game, function, FRAME, &[])?;
        }
        at = at.wrapping_add(4);
    }
    Ok(())
}

/// `sub_82F51DE0(quick, return_to_caller)`: `doexit`, under lock 8: a second exit bug-checks
/// (`KeBugCheck(0)`); the exiting flags set (0x830663A8, the byte 0x830663A4); unless `quick`, the
/// `atexit` table (`[0x830EF9F0]` .. `[0x830EF9EC]`) runs last first, each entry cleared before
/// its call and the walk restarted from the new end when a call changes the table, then the
/// pre-terminators (0x82FA6F68..0x82FA6F70); then the terminators (0x82FA6F74..0x82FA6F78).
/// The `__finally` (`sub_82F51F64`, inline here) releases the lock when returning to the caller;
/// otherwise the exit bug-checks.
pub(crate) fn doexit(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    /// The `__finally`'s own frame below this one.
    const FINALLY_FRAME: u32 = FRAME + 0x70;
    const DONE: u32 = 0x8306_63AC;
    const EXITING: u32 = 0x8306_63A8;
    const EXIT_FLAG: u32 = 0x8306_63A4;
    const ONEXIT_BEGIN: u32 = 0x830E_F9F0;
    const ONEXIT_END: u32 = 0x830E_F9EC;
    let (quick, return_to_caller) = (cpu.r[3], cpu.r[4]);
    let sp = frame_base(cpu, FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    g.set_u32(local(0xCC), return_to_caller as u32)?;
    call(cpu, g, game, LOCK, FRAME, &[8])?;
    if g.u32(DONE)? as i32 != 1 {
        if g.u32(EXITING)? as i32 == 1 {
            call(cpu, g, game, BUGCHECK, FRAME, &[0])?;
        }
        g.set_u32(EXITING, 1)?;
        g.set_u8(EXIT_FLAG, return_to_caller as u8)?;
        if quick as u32 as i32 == 0 {
            let mut begin = g.u32(ONEXIT_BEGIN)?;
            g.set_u32(local(0x58), begin)?;
            if begin != 0 {
                let mut seen_begin = begin;
                g.set_u32(local(0x54), begin)?;
                let mut seen_end = g.u32(ONEXIT_END)?;
                let mut at = seen_end;
                g.set_u32(local(0x50), at)?;
                g.set_u32(local(0x5C), at)?;
                loop {
                    at = at.wrapping_sub(4);
                    g.set_u32(local(0x50), at)?;
                    if at < begin {
                        break;
                    }
                    if g.u32(at)? == 0 {
                        continue;
                    }
                    let function = g.u32(at)?;
                    g.set_u32(at, 0)?;
                    call(cpu, g, game, function, FRAME, &[])?;
                    let (now_begin, now_end) = (g.u32(ONEXIT_BEGIN)?, g.u32(ONEXIT_END)?);
                    if seen_begin == now_begin && seen_end == now_end {
                        continue;
                    }
                    (seen_begin, begin, seen_end, at) = (now_begin, now_begin, now_end, now_end);
                    g.set_u32(local(0x54), now_begin)?;
                    g.set_u32(local(0x58), now_begin)?;
                    g.set_u32(local(0x5C), now_end)?;
                    g.set_u32(local(0x50), now_end)?;
                }
            }
            call(cpu, g, game, INITTERM, FRAME, &[0xFFFF_FFFF_82FA_6F68, 0xFFFF_FFFF_82FA_6F70])?;
        }
        call(cpu, g, game, INITTERM, FRAME, &[0xFFFF_FFFF_82FA_6F74, 0xFFFF_FFFF_82FA_6F78])?;
    }
    if return_to_caller as u32 as i32 != 0 {
        call(cpu, g, game, UNLOCK, FINALLY_FRAME, &[8])?;
    }
    if g.u32(local(0xCC))? as i32 == 0 {
        call(cpu, g, game, BUGCHECK, FRAME, &[0])?;
    }
    Ok(())
}

/// `sub_82F51FB8()`: the quick exit that does not return (`doexit(1, 0)`).
pub(crate) fn exit_quick(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    call(cpu, g, game, DOEXIT, 0, &[1, 0])?;
    Ok(())
}

/// `sub_82F57EE0(value)`: the unsigned 64-bit `value` as a double in f1, the bits below its top 53
/// dropped (normalised with `cntlzd`/`sld`, then the fraction and the exponent 0x43E - shift put in
/// place); r3 holds the bits, r5 the exponent (the shift for 0).
pub(crate) fn u64_to_double(cpu: &mut Cpu) -> Result<()> {
    let value = cpu.r[3];
    let shift = u64::from(value.leading_zeros());
    let normal = if shift >= 64 { 0 } else { value << shift };
    let (bits, r5) = if normal == 0 {
        (0, shift)
    } else {
        let exponent = 0x43Eu64.wrapping_sub(shift);
        (((normal >> 11) & 0x000F_FFFF_FFFF_FFFF) | ((exponent & 0x7FF) << 52), exponent)
    };
    cpu.r[3] = bits;
    cpu.r[5] = r5;
    cpu.f[1] = f64::from_bits(bits);
    Ok(())
}
