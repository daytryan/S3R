//! Round 41 (file 28): the SFX objects' and state managers' destructors, and the threading under the
//! job queue they reach. The scalar deleting destructors (the class destructor, called or inlined,
//! then `this` back to the current heap when bit 0 of the flags is set); the class destructors of
//! `SFXObj_Ambience`, `_Wheels`, `_Dynamic`, `_SkateBoard`, `_Emitter`, `_SenseOfSpeed`,
//! `CSTATEMGR_DynamicObject` and two components; a few stop and reset virtuals; the semaphores, the
//! condition variable and the 24-slot thread objects at 0x82A3FF98..0x82A418C8; and the job queue
//! with its worker thread at 0x82A877B0..0x82A8AEB0. Every `bl`, `bctrl` and tail `b` goes through
//! [`call`] with the registers the callee reads; frame words a callee reads are written at the
//! original's frame addresses, and stores are made in the originals' order. A `lwarx`/`stwcx.` loop
//! is a load and a store on the one guest thread (one that adds nothing is a plain load).

use super::leaves::{ROOT, ZERO};
use super::{call, heaps, objects};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// The base vtables the destructors end on: the SFX objects' and the state managers'.
const SFX_BASE: u32 = 0x8231_633C;
const STATE_BASE: u32 = 0x8231_6370;
/// The bank owner: `sub_828DC760(banks, group, index, now)` drops a slot's user,
/// `sub_828DCF80(banks, index)` lets a handle go.
const BANKS: u32 = 0x830C_FDCC;
const RELEASE_SLOT: u32 = 0x828D_C760;
const LET_GO: u32 = 0x828D_CF80;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const RUN_CALLBACKS: u32 = 0x828E_2C78;
const FREE_BLOCK: u32 = 0x828E_27B0;
const FREE_TREE: u32 = 0x8248_36B8;
const RELEASE_SPEAKER: u32 = 0x8249_3150;
/// The state managers' base virtual 6 (shut down).
const STATE_SHUTDOWN: u32 = 0x828D_EF38;
/// The index of the current context's heap.
const CURRENT_INDEX: u32 = 0x830B_D600;
/// The item-block command an ambience queues for its block at `+0x1C`.
const FREE_ITEMS: u32 = 0x82B4_7DA8;
/// Kernel and CRT services: `LeaveCriticalSection`, the tick count, the alertable sleep, the wait,
/// the semaphore release, the handle close, the CRT thread create, the thread's priority, processor
/// and resume, `RaiseException`, `TlsAlloc`/`TlsSetValue`, the performance counter, the unsigned
/// 64-bit to double conversion and `strncpy`.
const LEAVE_SECTION: u32 = 0x82F9_CB54;
const TICKS: u32 = 0x82EE_02B0;
const SLEEP: u32 = 0x82EE_24A8;
const WAIT_OBJECT: u32 = 0x82ED_FEC0;
const RELEASE_SEMAPHORE: u32 = 0x82EE_2670;
const CLOSE_HANDLE: u32 = 0x82ED_E948;
const BEGIN_THREAD: u32 = 0x82F5_4DE8;
const SET_PRIORITY: u32 = 0x82EE_1ED0;
const SET_PROCESSOR: u32 = 0x82EE_2060;
const RESUME_THREAD: u32 = 0x82EE_21A8;
const RAISE_EXCEPTION: u32 = 0x82EE_26A8;
const TLS_ALLOC: u32 = 0x82F9_CBB4;
const TLS_SET: u32 = 0x82F9_CB84;
const QUERY_COUNTER: u32 = 0x82ED_E320;
const TO_DOUBLE: u32 = 0x82F5_7EE0;
const STRNCPY: u32 = 0x82F4_DE20;
/// The thread table: `sub_82A3FCF0(handle, track)` registers a thread, `sub_82A3FB78(all)` closes
/// the finished ones.
const REGISTER_THREAD: u32 = 0x82A3_FCF0;
const CLOSE_FINISHED: u32 = 0x82A3_FB78;
/// `sub_82A40368(lock, wait)`: enter a lock, `wait` the address of the deadline word.
const ENTER_UNTIL: u32 = 0x82A4_0368;
/// This file's own functions, called by address.
const SETTLE: u32 = 0x82A4_0758;
const SEMAPHORE_WAIT: u32 = 0x82A4_0930;
const SEMAPHORE_RELEASE: u32 = 0x82A4_0A60;
const CONDITION_WAIT: u32 = 0x82A3_FF98;
const CONDITION_SIGNAL: u32 = 0x82A4_00F0;
const ALLOC_THREAD: u32 = 0x82A4_0BA8;
const FREE_THREAD: u32 = 0x82A4_0D10;
const NAME_THREAD: u32 = 0x82A4_18C8;
const CREATE_THREAD: u32 = 0x82A4_0EF8;
const START_WORKER: u32 = 0x82A8_9500;
const QUEUE_JOB: u32 = 0x82A8_9620;
const WAIT_JOB: u32 = 0x82A8_9A68;
const PICK_JOB: u32 = 0x82A8_9C68;
const COUNTER_SECONDS: u32 = 0x82A8_9238;
const RESET_TIMER: u32 = 0x82A8_AEB0;
/// The thread entry `sub_82A40E18` and the worker `sub_82A89AC8`, as `lis`/`addi` leave them.
const THREAD_START: u64 = 0xFFFF_FFFF_82A4_0E18;
const WORKER: u64 = 0xFFFF_FFFF_82A8_9AC8;
/// Addresses of a -1 word (wait forever) the queues and the condition pass, as `lis`/`addi` leave them.
const QUEUE_FOREVER: u64 = 0xFFFF_FFFF_8213_9AB8;
const CONDITION_FOREVER: u64 = 0xFFFF_FFFF_8214_1794;
/// `"Unnamed"`, as `lis`/`addi` leave it.
const UNNAMED: u64 = 0xFFFF_FFFF_8215_F340;
/// The 24 pooled thread objects (0x44 bytes each, as `lis`/`addi` leave the base), their in-use
/// words, and the thread allocator used before the heap when the pool is full.
const THREAD_POOL: u64 = 0xFFFF_FFFF_8307_1510;
const THREAD_IN_USE: u32 = 0x830B_D6C0;
const THREAD_ALLOCATOR: u32 = 0x8308_4440;
/// The round-robin processor, a fixed processor (when not negative) and the 64-bit processor mask.
const NEXT_PROCESSOR: u32 = 0x830B_D634;
const FIXED_PROCESSOR: u32 = 0x830B_D638;
const PROCESSOR_MASK: u32 = 0x830B_D720;
/// The TLS slot of the thread objects.
const TLS_SLOT: u32 = 0x82FD_89C8;
/// The job manager (its first word a list, `+0x24` the shared queue, `+0x3C` the mode), the thread
/// wrapper it hands out, and the allocator the timers come from.
const JOBS: u32 = 0x8308_4548;
const JOB_WRAPPER: u32 = 0x8308_444C;
const TIMER_ALLOCATOR: u32 = 0x8308_454C;
/// 1000.0, the cached seconds per counter tick with its "not yet" value (0.0) and 1.0.
const THOUSAND: u32 = 0x8225_6FE8;
const TICK_SCALE: u32 = 0x830C_FFC0;
const SCALE_UNSET: u32 = 0x822F_8700;
const ONE_DOUBLE: u32 = 0x822F_8708;

// ---------------------------------------------------------------- shared steps

/// The current context's heap as the originals inline it (no `sub_828AAF88` call): the heap records
/// ([`heaps::records`], the manager made when missing), the record of the index `[0x830BD600]`, its
/// heap object at `+0xC`.
fn current_heap(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<u64> {
    let records = heaps::records(cpu, g, game, frame)?;
    let index = g.u32(CURRENT_INDEX)?;
    Ok(u64::from(records) + u64::from(index) * 0x6C + 0xC)
}

/// Free `block` to [`current_heap`] (its virtual 3 with `(block, 0)`).
fn free_inline(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, block: u32) -> Result<()> {
    let heap = current_heap(cpu, g, game, frame)?;
    let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, free, frame, &[heap, u64::from(block), 0]).map(drop)
}

/// A deleting destructor's tail: with bit 0 of `flags` `this` goes back to the current heap
/// ([`heaps::free_current`]); r3 is left as `this`.
fn delete_tail(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this_raw: u64, flags: u64) -> Result<()> {
    if flags & 1 != 0 {
        heaps::free_current(cpu, g, game, this_raw, frame)?;
    }
    cpu.r[3] = this_raw;
    Ok(())
}

/// A deleting destructor `(this, flags)` that calls its class destructor `body(this)` (r4 still the
/// flags), then [`delete_tail`].
fn delete_with(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, body: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    call(cpu, g, game, body, FRAME, &[this_raw])?;
    delete_tail(cpu, g, game, FRAME, this_raw, flags)
}

/// What an inlined class destructor does of its own after its member clean-up.
#[derive(Clone, Copy)]
enum Own {
    Nothing,
    /// The Attrib collection at the offset released (`sub_82B69978`) when set.
    Collection(u32),
    /// The word at the offset cleared.
    Clear(u32),
    /// The word at `[global] + offset` cleared.
    Global(u32, u32),
}

/// A deleting destructor `(this, flags)` with its class destructor inlined: the class `vtable` at
/// `+0`, the member clean-up `body(this)` when there is one (r4 still the flags), [`Own`], the
/// `base` vtable, then [`delete_tail`].
#[allow(clippy::too_many_arguments)]
fn delete_inline(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, vtable: u32, body: Option<u32>, own: Own, base: u32) -> Result<()> {
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    g.set_u32(this, vtable)?;
    if let Some(body) = body {
        call(cpu, g, game, body, frame, &[this_raw])?;
    }
    match own {
        Own::Nothing => {}
        Own::Collection(offset) => release_collection(cpu, g, game, frame, this.wrapping_add(offset))?,
        Own::Clear(offset) => g.set_u32(this.wrapping_add(offset), 0)?,
        Own::Global(global, offset) => {
            let at = g.u32(global)?.wrapping_add(offset);
            g.set_u32(at, 0)?;
        }
    }
    g.set_u32(this, base)?;
    delete_tail(cpu, g, game, frame, this_raw, flags)
}

/// Release the Attrib collection in `slot` (`sub_82B69978`) when there is one.
fn release_collection(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, slot: u32) -> Result<()> {
    let collection = g.u32(slot)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, frame, &[u64::from(collection)])?;
    }
    Ok(())
}

/// Delete the object in `slot` through its virtual 0 with 1 (its deleting destructor) and clear the
/// slot, when there is one.
fn delete_owned(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, slot: u32) -> Result<()> {
    let object = g.u32(slot)?;
    if object == 0 {
        return Ok(());
    }
    let destroy = g.u32(g.u32(object)?)?;
    call(cpu, g, game, destroy, frame, &[u64::from(object), 1])?;
    g.set_u32(slot, 0)
}

/// An event block: its callbacks run (`sub_828E2C78([block])`, when that word is set), then it is
/// freed (`sub_828E27B0`).
fn drop_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, block: u32) -> Result<()> {
    let owner = g.u32(block)?;
    if owner != 0 {
        call(cpu, g, game, RUN_CALLBACKS, frame, &[u64::from(owner)])?;
    }
    call(cpu, g, game, FREE_BLOCK, frame, &[u64::from(block)]).map(drop)
}

/// Under the bus lock ([`objects::lock`], both hooks getting r3 as it is: the caller's, then the
/// enter's answer), the graph in `slot` is released ([`objects::release`]).
fn release_locked(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, slot: u32) -> Result<()> {
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, objects::ENTER, r3, frame)?;
    let graph = g.u32(slot)?;
    objects::release(g, graph)?;
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, objects::LEAVE, r3, frame)
}

/// `sub_828DC760(banks, group, index, 1)` for each index.
fn release_slots(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, group: u64, indices: std::ops::Range<u64>) -> Result<()> {
    for index in indices {
        let banks = g.u32(BANKS)?;
        call(cpu, g, game, RELEASE_SLOT, frame, &[u64::from(banks), group, index, 1])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- deleting destructors

/// `sub_824D3200(this, flags)`: `SFXObj_Ambience`'s deleting destructor ([`destroy_ambience`]).
/// Returns this.
pub(crate) fn delete_ambience(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824D_3268)
}

/// `sub_824CDA18(this, flags)`: `SFXObj_Wheels`' deleting destructor ([`destroy_wheels`]).
pub(crate) fn delete_wheels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824C_DA80)
}

/// `sub_824F3E78(this, flags)`: `CSTATEMGR_DynamicObject`'s deleting destructor
/// ([`destroy_dynamic_object_state`]).
pub(crate) fn delete_dynamic_object_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824F_3EE0)
}

/// `sub_824E25E0(this, flags)`: `SFXObj_Dynamic`'s deleting destructor ([`destroy_dynamic`]).
pub(crate) fn delete_dynamic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824E_2648)
}

/// `sub_824D9188(this, flags)`: the deleting destructor of the component with vtable 0x822FBF40
/// ([`destroy_component_d90d8`]).
pub(crate) fn delete_component_d90d8(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824D_91F0)
}

/// `sub_824C5410(this, flags)`: `SFXObj_SkateBoard`'s deleting destructor ([`destroy_skateboard`]).
pub(crate) fn delete_skateboard(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824C_5478)
}

/// `sub_824DDD98(this, flags)`: the deleting destructor of the component with vtable 0x822FCDE8
/// ([`destroy_component_ddd28`]).
pub(crate) fn delete_component_ddd28(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824D_DE00)
}

/// `sub_824DCD20(this, flags)`: `SFXObj_Emitter`'s deleting destructor ([`destroy_emitter`]).
pub(crate) fn delete_emitter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824D_CD88)
}

/// `sub_824E7768(this, flags)`: `SFXObj_SenseOfSpeed`'s deleting destructor
/// ([`destroy_sense_of_speed`]).
pub(crate) fn delete_sense_of_speed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_with(cpu, g, game, 0x824E_77D0)
}

/// `sub_824C12E8(this, flags)`: `SFXObj_Cracks`' deleting destructor: vtable 0x822FC6E0, its nodes
/// dropped (`sub_824C1378`), the collection `+0x24` released, the SFX base vtable.
pub(crate) fn delete_cracks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_C6E0, Some(0x824C_1378), Own::Collection(0x24), SFX_BASE)
}

/// `sub_824D6D30(this, flags)`: `SFXObj_TrafficHorn`'s deleting destructor: vtable 0x822FCBF0, its
/// nodes dropped (`sub_824D6DC0`), the collection `+0x2C` released, the SFX base vtable.
pub(crate) fn delete_traffic_horn(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_CBF0, Some(0x824D_6DC0), Own::Collection(0x2C), SFX_BASE)
}

/// `sub_824F7C18(this, flags)`: `CSTATEMGR_SkaterSpeech`'s deleting destructor: vtable 0x822FD5E4,
/// the collection `+0x24` released, the state base vtable.
pub(crate) fn delete_skater_speech_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_D5E4, None, Own::Collection(0x24), STATE_BASE)
}

/// `sub_824F6F58(this, flags)`: `CSTATEMGR_NISCharacter`'s deleting destructor: vtable 0x822FD428,
/// the collection `+0x1C` released, the state base vtable.
pub(crate) fn delete_nis_character_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_D428, None, Own::Collection(0x1C), STATE_BASE)
}

/// `sub_824F31D8(this, flags)`: `CSTATEMGR_Crowd`'s deleting destructor: vtable 0x822FD248, the
/// collection `+0x1C` released, the state base vtable.
pub(crate) fn delete_crowd_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_D248, None, Own::Collection(0x1C), STATE_BASE)
}

/// `sub_824D0648(this, flags)`: `SFXObj_CameraMan`'s deleting destructor: vtable 0x822FD070, the
/// word `[0x830CFDDC] + 0x1B95C` cleared, the SFX base vtable.
pub(crate) fn delete_camera_man(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x60, 0x822F_D070, None, Own::Global(0x830C_FDDC, 0x1_B95C), SFX_BASE)
}

/// `sub_824CF140(this, flags)`: the deleting destructor of the component with vtable 0x822FD028:
/// the word `[0x830CFDDC] + 0x1B8F8` cleared, the SFX base vtable.
pub(crate) fn delete_component_cf0d0(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x60, 0x822F_D028, None, Own::Global(0x830C_FDDC, 0x1_B8F8), SFX_BASE)
}

/// `sub_824EF038(this, flags)`: the deleting destructor of the component with vtable 0x822FC248:
/// the word `[0x830CFDC4] + 0x2D4` cleared, the SFX base vtable.
pub(crate) fn delete_component_eefb0(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x60, 0x822F_C248, None, Own::Global(ROOT, 0x2D4), SFX_BASE)
}

/// `sub_824D1148(this, flags)`: the deleting destructor of the component with vtable 0x822FC4A0:
/// the word `[0x830CFDE4] + 0x440` cleared, the SFX base vtable.
pub(crate) fn delete_component_d10d8(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x60, 0x822F_C4A0, None, Own::Global(0x830C_FDE4, 0x440), SFX_BASE)
}

/// `sub_824EC2E8(this, flags)`: `SFXObj_HandGrabs`' deleting destructor: vtable 0x822FC8D8, its
/// groups freed (`sub_824EC370`), `+0x1C` cleared, the SFX base vtable.
pub(crate) fn delete_hand_grabs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_C8D8, Some(0x824E_C370), Own::Clear(0x1C), SFX_BASE)
}

/// `sub_824DBA50(this, flags)`: `SFXObj_Clothing`'s deleting destructor: vtable 0x822FCD10, its
/// clean-up `sub_824DBAD0`, the SFX base vtable.
pub(crate) fn delete_clothing(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_CD10, Some(0x824D_BAD0), Own::Nothing, SFX_BASE)
}

/// `sub_824D1C60(this, flags)`: the deleting destructor of the component with vtable 0x822FC890:
/// its clean-up `sub_824D1CE0`, the SFX base vtable.
pub(crate) fn delete_component_d1bd8(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_C890, Some(0x824D_1CE0), Own::Nothing, SFX_BASE)
}

/// `sub_824F04E8(this, flags)`: `SFXObj_DropIn`'s deleting destructor: vtable 0x822FCAD0, its
/// objects deleted (`sub_824EF7F0`), the SFX base vtable.
pub(crate) fn delete_drop_in(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_CAD0, Some(0x824E_F7F0), Own::Nothing, SFX_BASE)
}

/// `sub_824B7EF0(this, flags)`: `SFXObj_Contacts`' deleting destructor: vtable 0x822FC698, its
/// clean-up `sub_824B7F70`, the SFX base vtable.
pub(crate) fn delete_contacts(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_C698, Some(0x824B_7F70), Own::Nothing, SFX_BASE)
}

/// `sub_824EF770(this, flags)`: `SFXObj_Takedown`'s deleting destructor: vtable 0x822FCA88, its
/// objects deleted (`sub_824EF7F0`), the SFX base vtable.
pub(crate) fn delete_takedown(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_CA88, Some(0x824E_F7F0), Own::Nothing, SFX_BASE)
}

/// `sub_824F0980(this, flags)`: the deleting destructor of the component with vtable 0x822FCB18:
/// its objects deleted ([`destroy_component_f0910`]), the SFX base vtable.
pub(crate) fn delete_component_f0910(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    delete_inline(cpu, g, game, 0x70, 0x822F_CB18, Some(0x824F_0A00), Own::Nothing, SFX_BASE)
}

/// `sub_824B3638(this, flags)`: the SFX objects' base deleting destructor: the base vtable, then
/// [`delete_tail`].
pub(crate) fn delete_sfx_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this_raw as u32, SFX_BASE)?;
    delete_tail(cpu, g, game, 0x60, this_raw, flags)
}

/// `sub_824F1B70(this, flags)`: the state managers' base deleting destructor: the base vtable, then
/// [`delete_tail`].
pub(crate) fn delete_state_manager(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    g.set_u32(this_raw as u32, STATE_BASE)?;
    delete_tail(cpu, g, game, 0x60, this_raw, flags)
}

/// `sub_824A1398(this, flags)`: the swap-bank object's deleting destructor: vtable 0x822FBDC8, its
/// handle `+0x104` (read first) let go (`sub_828DCF80([0x830CFDCC], handle)`), the base destructor
/// `sub_828E9D00`, then [`delete_tail`].
pub(crate) fn delete_swap_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let handle = g.u32(this.wrapping_add(0x104))?;
    g.set_u32(this, 0x822F_BDC8)?;
    let banks = g.u32(BANKS)?;
    call(cpu, g, game, LET_GO, FRAME, &[u64::from(banks), u64::from(handle)])?;
    call(cpu, g, game, 0x828E_9D00, FRAME, &[this_raw])?;
    delete_tail(cpu, g, game, FRAME, this_raw, flags)
}

/// `sub_824F61A0(this, flags)`: `CSTATEMGR_Speaker`'s deleting destructor: vtable 0x822FD388; each
/// speaker at `+0x1C`/`+0x20` released (`sub_82493150`), freed to the current heap and cleared; the
/// base shut-down `sub_828DEF38`, the state base vtable, then [`delete_tail`].
pub(crate) fn delete_speaker_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this_raw, flags) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    g.set_u32(this, 0x822F_D388)?;
    for offset in [0x1C, 0x20] {
        let speaker = g.u32(this.wrapping_add(offset))?;
        if speaker != 0 {
            call(cpu, g, game, RELEASE_SPEAKER, FRAME, &[u64::from(speaker)])?;
            heaps::free_current(cpu, g, game, u64::from(speaker), FRAME)?;
            g.set_u32(this.wrapping_add(offset), 0)?;
        }
    }
    call(cpu, g, game, STATE_SHUTDOWN, FRAME, &[this_raw])?;
    g.set_u32(this, STATE_BASE)?;
    delete_tail(cpu, g, game, FRAME, this_raw, flags)
}

// ---------------------------------------------------------------- class destructors

/// `sub_824D3268(this)`: `SFXObj_Ambience`'s destructor (vtable 0x822FC290). Under the bus lock
/// ([`objects::lock`], the hooks getting r3 as it is): the graph `+0x3C`, when set, is released
/// ([`objects::release`]) and cleared; then the item block `+0x1C` (its byte `+0x31` gets 2) gets
/// `{sub_82B47DA8, block}` queued on its system `[block]`'s ring (the leave hook gets the ring's new
/// offset). The info file `+0x20` goes back to the current heap (and is cleared), as do the blocks
/// of the info entries (`+0x2C`, 0x34 apart, `+0x24` of them) that own theirs (`+0x28`), the entry
/// array itself and the records of the crossfade list `+0x54` (each through the heap the originals
/// inline, [`free_inline`]); `+0x24`, `+0x2C` and `+0x40` are cleared. The list's nodes are freed
/// (`sub_824AD7B8`), it is made empty, `[0x830CFDC4] + 0x2D8` is cleared and the nodes freed again;
/// the SFX base vtable.
pub(crate) fn destroy_ambience(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let graph = g.u32(at(0x3C))?;
    g.set_u32(this, 0x822F_C290)?;
    if graph != 0 {
        release_locked(cpu, g, game, FRAME, at(0x3C))?;
        g.set_u32(at(0x3C), 0)?;
    }
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, objects::ENTER, r3, FRAME)?;
    let block = g.u32(at(0x1C))?;
    let marks = g.u8(block.wrapping_add(0x31))?;
    let system = g.u32(block)?;
    g.set_u8(block.wrapping_add(0x31), marks | 2)?;
    let base = g.u32(system.wrapping_add(0x30))?;
    let offset = g.u32(system.wrapping_add(0xCC))?;
    g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(8))?;
    let entry = base.wrapping_add(offset);
    g.set_u32(entry, FREE_ITEMS)?;
    g.set_u32(entry.wrapping_add(4), block)?;
    objects::lock(cpu, g, game, objects::LEAVE, u64::from(offset) + 8, FRAME)?;
    let file = g.u32(at(0x20))?;
    heaps::free_current(cpu, g, game, u64::from(file), FRAME)?;
    let count = g.u32(at(0x24))?;
    g.set_u32(at(0x20), 0)?;
    if count as i32 > 0 {
        let mut index = 0u32;
        loop {
            let entry = g.u32(at(0x2C))?.wrapping_add(index.wrapping_mul(0x34));
            if g.u8(entry.wrapping_add(0x28))? != 0 {
                let block = g.u32(entry)?;
                free_inline(cpu, g, game, FRAME, block)?;
            }
            index = index.wrapping_add(1);
            if index as i32 >= g.u32(at(0x24))? as i32 {
                break;
            }
        }
    }
    let array = g.u32(at(0x2C))?;
    free_inline(cpu, g, game, FRAME, array)?;
    for offset in [0x2C, 0x24, 0x40] {
        g.set_u32(at(offset), 0)?;
    }
    let list = this_raw.wrapping_add(0x54);
    let anchor = list as u32;
    let mut node = g.u32(anchor)?;
    while node != anchor {
        let record = g.u32(node.wrapping_add(8))?;
        free_inline(cpu, g, game, FRAME, record)?;
        node = g.u32(node)?;
    }
    call(cpu, g, game, 0x824A_D7B8, FRAME, &[list])?;
    g.set_u32(anchor, anchor)?;
    g.set_u32(anchor.wrapping_add(4), anchor)?;
    g.set_u32(anchor.wrapping_add(8), 0)?;
    let root = g.u32(ROOT)?;
    g.set_u32(root.wrapping_add(0x2D8), 0)?;
    call(cpu, g, game, 0x824A_D7B8, FRAME, &[list])?;
    g.set_u32(this, SFX_BASE)
}

/// `sub_824CDA80(this)`: `SFXObj_Wheels`' destructor (vtable 0x822FC848): its slots 0..2 released
/// (`sub_824CEF60(this, k)`); the bus graph `+0x44`, when set, released under the bus lock
/// ([`objects::lock`] with r3 as it is, [`objects::release`]) and cleared; then for its two banks
/// the slot user dropped (`sub_828DC760([0x830CFDCC], 4, k, 1)`) and the file `+0x2C + 4k` freed
/// ([`free_inline`]); the SFX base vtable.
pub(crate) fn destroy_wheels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u32(this, 0x822F_C848)?;
    for index in 0..3 {
        call(cpu, g, game, 0x824C_EF60, FRAME, &[this_raw, index])?;
    }
    if g.u32(this.wrapping_add(0x44))? != 0 {
        release_locked(cpu, g, game, FRAME, this.wrapping_add(0x44))?;
        g.set_u32(this.wrapping_add(0x44), 0)?;
    }
    for k in 0..2u32 {
        let banks = g.u32(BANKS)?;
        call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(banks), 4, u64::from(k), 1])?;
        let file = g.u32(this.wrapping_add(0x2C + 4 * k))?;
        free_inline(cpu, g, game, FRAME, file)?;
    }
    g.set_u32(this, SFX_BASE)
}

/// `sub_824F3EE0(this)`: `CSTATEMGR_DynamicObject`'s destructor (vtable 0x822FD2E8): its two
/// handles `+0x1C`/`+0x20` let go (`sub_828DCF80([0x830CFDCC], handle)`) unless -1, the graphs at
/// `+0x2C` and `+0x34` released ([`objects::release`], no lock) and cleared; the state base vtable.
pub(crate) fn destroy_dynamic_object_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    g.set_u32(this, 0x822F_D2E8)?;
    for offset in [0x1C, 0x20] {
        let handle = g.u32(this.wrapping_add(offset))?;
        if handle as i32 != -1 {
            let banks = g.u32(BANKS)?;
            call(cpu, g, game, LET_GO, FRAME, &[u64::from(banks), u64::from(handle)])?;
        }
    }
    for offset in [0x2C, 0x34] {
        let graph = g.u32(this.wrapping_add(offset))?;
        if graph != 0 {
            objects::release(g, graph)?;
            g.set_u32(this.wrapping_add(offset), 0)?;
        }
    }
    g.set_u32(this, STATE_BASE)
}

/// `sub_824E2648(this)`: `SFXObj_Dynamic`'s destructor (vtable 0x822FCE78): its sounds stopped
/// ([`stop_dynamic`]), the users of its four banks dropped (`sub_828DC760([0x830CFDCC], 15, k,
/// 1)`); the SFX base vtable.
pub(crate) fn destroy_dynamic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    g.set_u32(this_raw as u32, 0x822F_CE78)?;
    call(cpu, g, game, 0x824E_26E8, FRAME, &[this_raw])?;
    release_slots(cpu, g, game, FRAME, 0xF, 0..4)?;
    g.set_u32(this_raw as u32, SFX_BASE)
}

/// `sub_824D91F0(this)`: the destructor of the component with vtable 0x822FBF40: the sound `+0x94`
/// (read first), when set, freed with its children (`sub_824836B8`) and cleared; the SFX base vtable.
pub(crate) fn destroy_component_d90d8(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3] as u32;
    let sound = g.u32(this.wrapping_add(0x94))?;
    g.set_u32(this, 0x822F_BF40)?;
    if sound != 0 {
        call(cpu, g, game, FREE_TREE, FRAME, &[u64::from(sound)])?;
        g.set_u32(this.wrapping_add(0x94), 0)?;
    }
    g.set_u32(this, SFX_BASE)
}

/// `sub_824C5478(this)`: `SFXObj_SkateBoard`'s destructor (vtable 0x822FC770): its boards and nodes
/// shut (`sub_824C54F8`), the users of its 36 slots dropped (`sub_828DC760([0x830CFDCC], 3, k,
/// 1)`), the collections of its 36 Attrib instances (`+0xB8`, 0x10 apart) released last to first;
/// the SFX base vtable.
pub(crate) fn destroy_skateboard(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u32(this, 0x822F_C770)?;
    call(cpu, g, game, 0x824C_54F8, FRAME, &[this_raw])?;
    release_slots(cpu, g, game, FRAME, 3, 0..0x24)?;
    for k in (0..36u32).rev() {
        release_collection(cpu, g, game, FRAME, this.wrapping_add(0xB8 + 0x10 * k))?;
    }
    g.set_u32(this, SFX_BASE)
}

/// `sub_824DDE00(this)`: the destructor of the component with vtable 0x822FCDE8: the collections of
/// its Attrib instances at `+0xD4` and `+0x1C` released; the SFX base vtable.
pub(crate) fn destroy_component_ddd28(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    g.set_u32(this, 0x822F_CDE8)?;
    for offset in [0xD4, 0x1C] {
        release_collection(cpu, g, game, FRAME, this.wrapping_add(offset))?;
    }
    g.set_u32(this, SFX_BASE)
}

/// `sub_824DCD88(this)`: `SFXObj_Emitter`'s destructor: `+0x20` cleared, vtable 0x822FCD58, the
/// event block `+0x28` (read first), when set, dropped ([`drop_block`]) and cleared,
/// `[0x830CFDDC] + 0x1B8F8` cleared; the SFX base vtable.
pub(crate) fn destroy_emitter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let block = g.u32(this.wrapping_add(0x28))?;
    g.set_u32(this.wrapping_add(0x20), 0)?;
    g.set_u32(this, 0x822F_CD58)?;
    if block != 0 {
        drop_block(cpu, g, game, FRAME, block)?;
        g.set_u32(this.wrapping_add(0x28), 0)?;
    }
    let state = g.u32(0x830C_FDDC)?;
    g.set_u32(state.wrapping_add(0x1_B8F8), 0)?;
    g.set_u32(this, SFX_BASE)
}

/// `sub_824E77D0(this)`: `SFXObj_SenseOfSpeed`'s destructor (vtable 0x822FCF08): its track dropped
/// (`sub_824E7830`), the user of its grain dropped (`sub_828DC760([0x830CFDCC], 14, 1, 1)`); the
/// SFX base vtable.
pub(crate) fn destroy_sense_of_speed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    g.set_u32(this_raw as u32, 0x822F_CF08)?;
    call(cpu, g, game, 0x824E_7830, FRAME, &[this_raw])?;
    release_slots(cpu, g, game, FRAME, 0xE, 1..2)?;
    g.set_u32(this_raw as u32, SFX_BASE)
}

/// `sub_824F0A00(this)`: the objects at `+0x28`, `+0x30`, `+0x2C`, `+0x34` and `+0x38` deleted
/// ([`delete_owned`]), in that order.
pub(crate) fn destroy_component_f0910(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    for offset in [0x28, 0x30, 0x2C, 0x34, 0x38] {
        delete_owned(cpu, g, game, FRAME, this.wrapping_add(offset))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- other virtuals

/// `sub_824E26E8(this)`: `SFXObj_Dynamic`'s stop (virtual 8): `+0x28` cleared, its loops stopped
/// (`sub_824E28D0`), the object at `+0x138` deleted ([`delete_owned`]).
pub(crate) fn stop_dynamic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(0x28), 0)?;
    call(cpu, g, game, 0x824E_28D0, FRAME, &[this_raw])?;
    delete_owned(cpu, g, game, FRAME, this.wrapping_add(0x138))
}

/// `sub_824E4868(this)`: the skate prop's stop (virtual 8): its sounds stopped (`sub_824E4BD0`),
/// then `+0x28` cleared.
pub(crate) fn stop_skate_prop_sounds(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    call(cpu, g, game, 0x824E_4BD0, 0x60, &[this_raw])?;
    g.set_u32((this_raw as u32).wrapping_add(0x28), 0)
}

/// `sub_824F3688(this)`: `CSTATEMGR_Crowd`'s shut-down (virtual 6): its listeners released
/// (`sub_824F3850`), then the base shut-down `sub_828DEF38`.
pub(crate) fn crowd_shutdown(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    call(cpu, g, game, 0x824F_3850, FRAME, &[this_raw])?;
    call(cpu, g, game, STATE_SHUTDOWN, FRAME, &[this_raw]).map(drop)
}

/// `sub_824A1500(this)`: the swap-bank object's virtual 3: the base's `sub_828E9ED8`, then the event
/// block `+0xC0`, when set, dropped ([`drop_block`]); `+0xC0` cleared either way.
pub(crate) fn swap_banks_shut(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    call(cpu, g, game, 0x828E_9ED8, FRAME, &[this_raw])?;
    let block = g.u32(this.wrapping_add(0xC0))?;
    if block != 0 {
        drop_block(cpu, g, game, FRAME, block)?;
    }
    g.set_u32(this.wrapping_add(0xC0), 0)
}

/// `sub_824B54D8(this)`: `SFXCTL_DynamicObjectPhysics`' reset (virtual 11, a leaf): the 16 bytes at
/// `+0x30` and at `+0x40` are `stvx128` stores of {0.0, 0.0, 0.0, 0} vectors built in the red zone
/// (frames are 16-byte aligned), each at its address with the low four bits cleared; then `+0x74`
/// 0, `+0x50` 0.0, `+0x78` 1, `+0x54` 0.0, `+0xA4` and `+0xA0` 0, `+0xA8` 5 and `+0xB4` 0.
pub(crate) fn reset_dynamic_object_physics(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let this = cpu.r[3] as u32;
    let zero = g.u32(ZERO)?;
    for offset in [0x30, 0x40] {
        let at = this.wrapping_add(offset) & !15;
        for (k, word) in (0u32..).zip([zero, zero, zero, 0]) {
            g.set_u32(at.wrapping_add(4 * k), word)?;
        }
    }
    g.set_u8(this.wrapping_add(0x74), 0)?;
    g.set_u32(this.wrapping_add(0x50), zero)?;
    g.set_u32(this.wrapping_add(0x78), 1)?;
    g.set_u32(this.wrapping_add(0x54), zero)?;
    g.set_u8(this.wrapping_add(0xA4), 0)?;
    g.set_u32(this.wrapping_add(0xA0), 0)?;
    g.set_u32(this.wrapping_add(0xA8), 5)?;
    g.set_u8(this.wrapping_add(0xB4), 0)
}

/// `sub_824AD7B8(list)`: free every node of the circular list (its next word first) to the board's
/// allocator (`[[0x830CFEEC] + 4] + 0xC1B4`'s `+0x5F4`, virtual 3 with `(node, 0xC)`).
pub(crate) fn free_list_nodes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let list = cpu.r[3] as u32;
    let mut node = g.u32(list)?;
    while node != list {
        let manager = g.u32(0x830C_FEEC)?;
        let next = g.u32(node)?;
        let table = g.u32(g.u32(manager.wrapping_add(4))?.wrapping_add(0xC1B4))?;
        let allocator = u64::from(table) + 0x5F4;
        let free = g.u32(g.u32(allocator as u32)?.wrapping_add(0xC))?;
        call(cpu, g, game, free, FRAME, &[allocator, u64::from(node), 0xC])?;
        node = next;
    }
    Ok(())
}

// ---------------------------------------------------------------- semaphores and the condition

/// Enter `lock` (`sub_82A40368(lock, wait)`, `wait` the address of its deadline word).
fn enter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, lock: u64, wait: u64) -> Result<u64> {
    call(cpu, g, game, ENTER_UNTIL, frame, &[lock, wait])
}

/// Leave a lock `sub_82A40368` took: its depth `+0x20` down, then `LeaveCriticalSection`.
fn leave(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, lock: u64) -> Result<()> {
    let depth_at = (lock as u32).wrapping_add(0x20);
    let depth = g.u32(depth_at)?;
    g.set_u32(depth_at, depth.wrapping_sub(1))?;
    call(cpu, g, game, LEAVE_SECTION, frame, &[lock]).map(drop)
}

/// `sub_82A40758(semaphore, n)`: a leaf. While the count `+4` is negative (waiters), `n` posts go to
/// it, never past 0 (`addic`/`subfze` mask on the low word; the `lwarx`/`stwcx.` exchange finds the
/// count it read); whatever is left of `n` (when positive) is added to the pending count `+8`.
pub(crate) fn settle_semaphore(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let sem = cpu.r[3] as u32;
    let mut posts = cpu.r[4];
    let count_at = sem.wrapping_add(4);
    let old = g.u32(count_at)?;
    if (old as i32) < 0 {
        let sum = u64::from(old).wrapping_add(posts);
        let new = if sum as u32 as i32 > 0 { 0 } else { sum };
        g.set_u32(count_at, new as u32)?;
        posts = posts.wrapping_add(u64::from(old).wrapping_sub(new));
    }
    if posts as u32 as i32 > 0 {
        let pending = g.u32(sem.wrapping_add(8))?;
        g.set_u32(sem.wrapping_add(8), pending.wrapping_add(posts as u32))?;
    }
    Ok(())
}

/// `sub_82A40A60(semaphore, n)`: post `n`. A kernel one (byte `+0xC` clear) adds `n` to its count
/// `+4` and releases `[+0]` by `n` (`sub_82EE2670(handle, n, 0)`); when that fails it takes `n` back
/// and answers -1, else the old count + n. A counted one first settles its pending posts `+8`
/// ([`settle_semaphore`], the word swapped for 0) when it has some and waiters, adds `n` to `+4` and,
/// when there were waiters, releases the kernel one by min(n, waiters) (signed); it answers the new
/// count when positive, else 0.
pub(crate) fn semaphore_release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (sem_raw, posts) = (cpu.r[3], cpu.r[4]);
    let sem = sem_raw as u32;
    let count_at = sem.wrapping_add(4);
    if g.u8(sem.wrapping_add(0xC))? == 0 {
        let old = g.u32(count_at)?;
        g.set_u32(count_at, old.wrapping_add(posts as u32))?;
        let handle = g.u32(sem)?;
        let released = call(cpu, g, game, RELEASE_SEMAPHORE, FRAME, &[u64::from(handle), posts, 0])?;
        cpu.r[3] = if released as u32 == 0 {
            let now = g.u32(count_at)?;
            g.set_u32(count_at, now.wrapping_add(posts.wrapping_neg() as u32))?;
            u64::MAX
        } else {
            u64::from(old).wrapping_add(posts)
        };
        return Ok(());
    }
    let pending_at = sem.wrapping_add(8);
    if g.u32(pending_at)? as i32 > 0 && (g.u32(count_at)? as i32) < 0 {
        let pending = g.u32(pending_at)?;
        g.set_u32(pending_at, 0)?;
        if pending as i32 > 0 {
            call(cpu, g, game, SETTLE, FRAME, &[sem_raw, u64::from(pending)])?;
        }
    }
    let old = g.u32(count_at)?;
    g.set_u32(count_at, old.wrapping_add(posts as u32))?;
    let total = u64::from(old).wrapping_add(posts);
    if (old as i32) < 0 {
        let waiting = u64::from(old).wrapping_neg();
        let wake = if posts as u32 as i32 >= waiting as u32 as i32 { waiting } else { posts };
        let handle = g.u32(sem)?;
        call(cpu, g, game, RELEASE_SEMAPHORE, FRAME, &[u64::from(handle), wake, 0])?;
    }
    cpu.r[3] = if total as u32 as i32 > 0 { total } else { 0 };
    Ok(())
}

/// `sub_82A40930(semaphore, deadline)`: wait for a post until the deadline word `[deadline]` (-1:
/// forever, 0: not at all, else a tick count 10000 ahead of `sub_82EE02B0`'s, made a timeout in ms).
/// A kernel one (byte `+0xC` clear) waits on `[+0]` (`sub_82EDFEC0`): signalled, it takes one from
/// `+4` and answers the new count; else -2 for a timeout (0x102) and -1 for anything else. A counted
/// one takes one from `+4` and waits only when that goes negative; a failed wait gives the place
/// back ([`settle_semaphore`] with 1) and answers -2; otherwise it answers `+4` when positive, else 0.
pub(crate) fn semaphore_wait(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (sem_raw, deadline) = (cpu.r[3], cpu.r[4] as u32);
    let sem = sem_raw as u32;
    let until = g.u32(deadline)?;
    let timeout = if until as i32 == -1 || until == 0 {
        u64::from(until)
    } else {
        let now = call(cpu, g, game, TICKS, FRAME, &[])?.wrapping_add(0x2710);
        let until = g.u32(deadline)?;
        if until <= now as u32 { 0 } else { u64::from(until).wrapping_sub(now) }
    };
    let count_at = sem.wrapping_add(4);
    if g.u8(sem.wrapping_add(0xC))? != 0 {
        let count = g.u32(count_at)?.wrapping_sub(1);
        g.set_u32(count_at, count)?;
        if (count as i32) < 0 {
            let handle = g.u32(sem)?;
            if call(cpu, g, game, WAIT_OBJECT, FRAME, &[u64::from(handle), timeout])? as u32 != 0 {
                call(cpu, g, game, SETTLE, FRAME, &[sem_raw, 1])?;
                cpu.r[3] = -2i64 as u64;
                return Ok(());
            }
        }
        let count = g.u32(count_at)?;
        cpu.r[3] = if count as i32 > 0 { u64::from(count) } else { 0 };
        return Ok(());
    }
    let handle = g.u32(sem)?;
    let status = call(cpu, g, game, WAIT_OBJECT, FRAME, &[u64::from(handle), timeout])? as u32;
    cpu.r[3] = if status == 0 {
        let count = u64::from(g.u32(count_at)?).wrapping_sub(1);
        g.set_u32(count_at, count as u32)?;
        count
    } else if status == 0x102 {
        -2i64 as u64
    } else {
        u64::MAX
    };
    Ok(())
}

/// `sub_82A400F0(condition, all)`: signal a condition (`+0` waiters, `+4` wakes under way, `+8`
/// gone waiters, `+0xC` the wake semaphore, `+0x1C` the gate, `+0x30` its lock). Under its lock (a
/// failed enter answers 0): with wakes under way, one waiter (with `all`, the low byte, every one,
/// the waiters swapped for 0) joins them; otherwise, with more waiters than gone ones (signed), the
/// gate is taken (`sub_82A40930(+0x1C)`; a failure leaves the lock and answers 0), the gone ones come
/// off the waiters and one (or every) waiter becomes the wakes. The lock is left and the wake
/// semaphore posted that many times when positive ([`semaphore_release`]); answers 1.
pub(crate) fn condition_signal(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (this_raw, all) = (cpu.r[3], cpu.r[4] as u8 != 0);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let lock = this_raw.wrapping_add(0x30);
    if (enter(cpu, g, game, FRAME, lock, CONDITION_FOREVER)? as u32 as i32) < 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let mut wake = 0u64;
    if g.u32(at(4))? != 0 {
        let waiters = g.u32(this)?;
        if waiters != 0 {
            let waking = g.u32(at(4))?;
            if all {
                g.set_u32(this, 0)?;
                wake = u64::from(waiters);
                g.set_u32(at(4), waking.wrapping_add(waiters))?;
            } else {
                wake = 1;
                g.set_u32(at(4), waking.wrapping_add(1))?;
                let waiters = g.u32(this)?;
                g.set_u32(this, waiters.wrapping_sub(1))?;
            }
        }
    } else if g.u32(this)? as i32 > g.u32(at(8))? as i32 {
        if call(cpu, g, game, SEMAPHORE_WAIT, FRAME, &[this_raw.wrapping_add(0x1C), CONDITION_FOREVER])? as u32 as i32 == -1 {
            leave(cpu, g, game, FRAME, lock)?;
            cpu.r[3] = 0;
            return Ok(());
        }
        let gone = g.u32(at(8))?;
        if gone != 0 {
            let waiters = g.u32(this)?;
            g.set_u32(this, waiters.wrapping_sub(gone))?;
            g.set_u32(at(8), 0)?;
        }
        if all {
            let waiters = g.u32(this)?;
            g.set_u32(this, 0)?;
            wake = u64::from(waiters);
            g.set_u32(at(4), waiters)?;
        } else {
            wake = 1;
            g.set_u32(at(4), 1)?;
            let waiters = g.u32(this)?;
            g.set_u32(this, waiters.wrapping_sub(1))?;
        }
    }
    leave(cpu, g, game, FRAME, lock)?;
    if wake as u32 as i32 > 0 {
        call(cpu, g, game, SEMAPHORE_RELEASE, FRAME, &[this_raw.wrapping_add(0xC), wake])?;
    }
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82A3FF98(condition, lock, deadline)`: wait on a condition ([`condition_signal`]'s layout):
/// one more waiter, the caller's `lock` left (its depth `+0x20` down; a depth that goes negative is
/// answered as it is, without waiting), then the wake semaphore `+0xC` waited on until the deadline
/// ([`semaphore_wait`]). Under the condition's lock a wake under way (`+4`) is taken, or the waiter
/// counts as gone (`+8`; at 0x3FFFFFFF the gone ones are settled through the gate `+0x1C`); the
/// last wake opens the gate. The caller's lock is entered again (its -1 answered), then the wait's
/// answer when negative, else 0.
pub(crate) fn condition_wait(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this_raw, lock_raw, deadline) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let (this, lock) = (this_raw as u32, lock_raw as u32);
    let waiters = g.u32(this)?;
    g.set_u32(this, waiters.wrapping_add(1))?;
    let depth = u64::from(g.u32(lock.wrapping_add(0x20))?).wrapping_sub(1);
    g.set_u32(lock.wrapping_add(0x20), depth as u32)?;
    call(cpu, g, game, LEAVE_SECTION, FRAME, &[lock_raw])?;
    if (depth as u32 as i32) < 0 {
        cpu.r[3] = depth;
        return Ok(());
    }
    let woken = call(cpu, g, game, SEMAPHORE_WAIT, FRAME, &[this_raw.wrapping_add(0xC), deadline])?;
    let inner = this_raw.wrapping_add(0x30);
    enter(cpu, g, game, FRAME, inner, CONDITION_FOREVER)?;
    let waking = g.u32(this.wrapping_add(4))?;
    if waking != 0 {
        g.set_u32(this.wrapping_add(4), waking.wrapping_sub(1))?;
    } else {
        let gone = g.u32(this.wrapping_add(8))?.wrapping_add(1);
        g.set_u32(this.wrapping_add(8), gone)?;
        if gone == 0x3FFF_FFFF {
            let gate = this_raw.wrapping_add(0x1C);
            call(cpu, g, game, SEMAPHORE_WAIT, FRAME, &[gate, CONDITION_FOREVER])?;
            let gone = g.u32(this.wrapping_add(8))?;
            let waiters = g.u32(this)?;
            g.set_u32(this, waiters.wrapping_sub(gone))?;
            call(cpu, g, game, SEMAPHORE_RELEASE, FRAME, &[gate, 1])?;
            g.set_u32(this.wrapping_add(8), 0)?;
        }
    }
    leave(cpu, g, game, FRAME, inner)?;
    if waking == 1 {
        call(cpu, g, game, SEMAPHORE_RELEASE, FRAME, &[this_raw.wrapping_add(0x1C), 1])?;
    }
    let entered = enter(cpu, g, game, FRAME, lock_raw, CONDITION_FOREVER)?;
    if entered as u32 as i32 != -1 {
        cpu.r[3] = if (woken as u32 as i32) < 0 { woken } else { 0 };
    }
    Ok(())
}

// ---------------------------------------------------------------- thread objects

/// A thread object (`+0` handle, `+4` thread id, `+8` state, `+0xC` exit code, `+0x10` entry,
/// `+0x14` parameter, `+0x18` handle copy, `+0x1C` wrapper, `+0x20` references, `+0x24` name):
/// its references up or down by one (`lwarx`/`stwcx.`); the new count.
fn add_reference(g: &mut Guest, object: u32, step: u32) -> Result<u32> {
    let at = object.wrapping_add(0x20);
    let count = g.u32(at)?.wrapping_add(step);
    g.set_u32(at, count)?;
    Ok(count)
}

/// Drop a reference to `object`, freeing it at 0 (`sub_82A40D10`).
fn drop_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, object: u32) -> Result<()> {
    if add_reference(g, object, u32::MAX)? == 0 {
        call(cpu, g, game, FREE_THREAD, frame, &[u64::from(object)])?;
    }
    Ok(())
}

/// A fresh thread object: `+0..+0xC` and `+0x1C` 0, the references `+0x20` 0.
fn clear_thread(g: &mut Guest, object: u32) -> Result<()> {
    for offset in [0, 4, 8, 0xC, 0x1C, 0x20] {
        g.set_u32(object.wrapping_add(offset), 0)?;
    }
    Ok(())
}

/// `sub_82A40BA8()`: a thread object: the first free one of the 24 in the pool (its in-use word
/// `[0x830BD6C0 + 4k]` 0, set to 1; the answer as `lis`/`addi` leave the pool base), else 0x44 bytes
/// from the thread allocator `[0x83084440]` (virtual 2 with `(0x44, 0, 0)`, answered as it is), else
/// from the current heap ([`current_heap`], virtual 2 with `(0x44, "Unnamed", 1)`), cleared
/// ([`clear_thread`]) when not null.
pub(crate) fn alloc_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    for k in 0..0x18u32 {
        let in_use = THREAD_IN_USE + 4 * k;
        if g.u32(in_use)? == 0 {
            g.set_u32(in_use, 1)?;
            cpu.r[3] = THREAD_POOL.wrapping_add(u64::from(k) * 0x44);
            return Ok(());
        }
    }
    let allocator = g.u32(THREAD_ALLOCATOR)?;
    if allocator != 0 {
        let alloc = g.u32(g.u32(allocator)?.wrapping_add(8))?;
        return call(cpu, g, game, alloc, FRAME, &[u64::from(allocator), 0x44, 0, 0]).map(drop);
    }
    let heap = current_heap(cpu, g, game, FRAME)?;
    let alloc = g.u32(g.u32(heap as u32)?.wrapping_add(8))?;
    let object = call(cpu, g, game, alloc, FRAME, &[heap, 0x44, UNNAMED, 1])?;
    if object as u32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    clear_thread(g, object as u32)
}

/// `sub_82A40D10(object)`: free a thread object: a pooled one gives its in-use word back (0) and
/// closes its handle (`sub_82EDE948`, when set); otherwise the handle is closed and the object goes
/// back to the thread allocator `[0x83084440]` (virtual 3 with `(object, 0)`), or, without one, a
/// non-null object to the current heap.
pub(crate) fn free_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let object_raw = cpu.r[3];
    let object = object_raw as u32;
    let close = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game| -> Result<()> {
        let handle = g.u32(object)?;
        if handle != 0 {
            call(cpu, g, game, CLOSE_HANDLE, FRAME, &[u64::from(handle)])?;
        }
        Ok(())
    };
    let pool = THREAD_POOL as u32;
    if object >= pool && object < pool + 0x660 {
        let index = (object.wrapping_sub(pool) as i32 / 0x44) as u32;
        g.set_u32(THREAD_IN_USE.wrapping_add(index << 2), 0)?;
        return close(cpu, g, game);
    }
    if g.u32(THREAD_ALLOCATOR)? != 0 {
        close(cpu, g, game)?;
        let allocator = g.u32(THREAD_ALLOCATOR)?;
        let free = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
        return call(cpu, g, game, free, FRAME, &[u64::from(allocator), object_raw, 0]).map(drop);
    }
    if object == 0 {
        return Ok(());
    }
    close(cpu, g, game)?;
    heaps::free_current(cpu, g, game, object_raw, FRAME)
}

/// `sub_82A418C8(slot, name)`: name the thread object in `slot` (when there is one and `name` is
/// not null): the name copied to `+0x24` (`strncpy`, 0x20 bytes) and ended at `+0x43`; with a
/// handle, the debugger's thread-name exception `0x406D1388` is raised with the 16-byte record
/// {0x1000, name, thread id `+4`, 0} at the frame's `+0x50` (`sub_82EE26A8(code, 0, 4, record)`).
pub(crate) fn name_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (slot, name) = (cpu.r[3] as u32, cpu.r[4]);
    let object = g.u32(slot)?;
    if object == 0 || name as u32 == 0 {
        return Ok(());
    }
    call(cpu, g, game, STRNCPY, FRAME, &[u64::from(object) + 0x24, name, 0x20])?;
    let object = g.u32(slot)?;
    g.set_u8(object.wrapping_add(0x43), 0)?;
    let object = g.u32(slot)?;
    if g.u32(object)? == 0 {
        return Ok(());
    }
    let record = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    g.set_u32(record, 0x1000)?;
    g.set_u32(record + 4, object.wrapping_add(0x24))?;
    g.set_u32(record + 8, g.u32(object.wrapping_add(4))?)?;
    g.set_u32(record + 0xC, 0)?;
    call(cpu, g, game, RAISE_EXCEPTION, FRAME, &[0x406D_1388, 0, 4, u64::from(record)]).map(drop)
}

/// The processor a new thread runs on when its info asks for none: `[0x830BD638]` when not
/// negative, else the next round-robin one (`[0x830BD634]` stepped, 6 swapped back to 0) whose
/// value and-ed with the 64-bit mask `[0x830BD720]` (sign-extended) is non-zero.
fn pick_processor(g: &mut Guest) -> Result<u64> {
    if g.u32(FIXED_PROCESSOR)? as i32 >= 0 {
        return Ok(u64::from(g.u32(FIXED_PROCESSOR)?));
    }
    let mask = g.u64(PROCESSOR_MASK)?;
    loop {
        let mut next = u64::from(g.u32(NEXT_PROCESSOR)?).wrapping_add(1);
        g.set_u32(NEXT_PROCESSOR, next as u32)?;
        if next as u32 as i32 == 6 {
            // The `lwarx`/`stwcx.` compare-exchange of 6 for 0 finds the 6 just stored.
            g.set_u32(NEXT_PROCESSOR, 0)?;
            next = 0;
        }
        if next as u32 as i32 as u64 & mask != 0 {
            return Ok(next);
        }
    }
}

/// `sub_82A40EF8(slot, entry, param, info, wrapper)`: create a thread. The old object in `slot` is
/// dropped ([`drop_thread`]); a new one ([`alloc_thread`]; a fresh one cleared) goes to `slot`,
/// counted twice, with `+0` 0, `+0x10` entry, `+0x14` param, `+0x1C` wrapper, and its suspended
/// thread (`sub_82F54DE8(0, stack [info+4] or 0, sub_82A40E18, object, 4, object + 4)`) at `+0`.
/// Without a thread the object is dropped twice, `slot` cleared and 0 answered. Otherwise: the name
/// `[info+0x14]` ([`name_thread`]), the handle copied to `+0x18`, the priority `[info+8]` when set
/// (`sub_82EE1ED0`), the processor `[info+0xC]` when not negative (the round-robin `[0x830BD634]`
/// stepped past it when equal) or [`pick_processor`]'s, set modulo 6 (`sub_82EE2060`, a negative
/// one as 0), the thread resumed (`sub_82EE21A8`) and its handle answered.
pub(crate) fn create_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (slot_raw, entry, param, info, wrapper) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6] as u32, cpu.r[7]);
    let slot = slot_raw as u32;
    let old = g.u32(slot)?;
    if old != 0 {
        drop_thread(cpu, g, game, FRAME, old)?;
    }
    let made = call(cpu, g, game, ALLOC_THREAD, FRAME, &[])?;
    if made as u32 != 0 {
        clear_thread(g, made as u32)?;
    }
    g.set_u32(slot, made as u32)?;
    add_reference(g, made as u32, 1)?;
    let object = g.u32(slot)?;
    add_reference(g, object, 1)?;
    g.set_u32(g.u32(slot)?, 0)?;
    g.set_u32(g.u32(slot)?.wrapping_add(0x10), entry as u32)?;
    g.set_u32(g.u32(slot)?.wrapping_add(0x14), param as u32)?;
    g.set_u32(g.u32(slot)?.wrapping_add(0x1C), wrapper as u32)?;
    let stack = if info == 0 { 0 } else { u64::from(g.u32(info.wrapping_add(4))?) };
    let object = u64::from(g.u32(slot)?);
    let handle = call(cpu, g, game, BEGIN_THREAD, FRAME, &[0, stack, THREAD_START, object, 4, object + 4])?;
    g.set_u32(g.u32(slot)?, handle as u32)?;
    let object = g.u32(slot)?;
    if g.u32(object)? == 0 {
        drop_thread(cpu, g, game, FRAME, object)?;
        let object = g.u32(slot)?;
        drop_thread(cpu, g, game, FRAME, object)?;
        g.set_u32(slot, 0)?;
        cpu.r[3] = 0;
        return Ok(());
    }
    if info != 0 {
        let name = g.u32(info.wrapping_add(0x14))?;
        call(cpu, g, game, NAME_THREAD, FRAME, &[slot_raw, u64::from(name)])?;
    }
    let object = g.u32(slot)?;
    g.set_u32(object.wrapping_add(0x18), g.u32(object)?)?;
    let mut processor = None;
    if info != 0 {
        let priority = g.u32(info.wrapping_add(8))?;
        let object = g.u32(slot)?;
        if priority != 0 && object != 0 {
            let handle = g.u32(object)?;
            call(cpu, g, game, SET_PRIORITY, FRAME, &[u64::from(handle), u64::from(priority)])?;
        }
        let wanted = g.u32(info.wrapping_add(0xC))?;
        if wanted as i32 >= 0 {
            let next = g.u32(NEXT_PROCESSOR)?;
            if wanted == next {
                g.set_u32(NEXT_PROCESSOR, next.wrapping_add(1))?;
            }
            processor = Some(u64::from(wanted));
        }
    }
    let processor = match processor {
        Some(processor) => processor,
        None => pick_processor(g)?,
    };
    let object = g.u32(slot)?;
    if object != 0 {
        let handle = g.u32(object)?;
        // `srwi`/`addi`/`and`: a negative processor (low word) counts as 0; then the magic
        // reciprocal of 6 (`mulhwu` by 0xAAAAAAAB, `srwi` 2) takes the remainder.
        let kept = u64::from((processor as u32) >> 31).wrapping_sub(1) & processor;
        let sixth = (u64::from(kept as u32) * 0xAAAA_AAAB >> 32) >> 2;
        let core = kept.wrapping_sub(sixth * 6);
        call(cpu, g, game, SET_PROCESSOR, FRAME, &[u64::from(handle), core])?;
    }
    let handle = g.u32(g.u32(slot)?)?;
    call(cpu, g, game, RESUME_THREAD, FRAME, &[u64::from(handle)])?;
    cpu.r[3] = u64::from(g.u32(g.u32(slot)?)?);
    Ok(())
}

/// `sub_82A40E18(object)`: a thread object's entry. The thread is registered (`sub_82A3FCF0(handle
/// +0x18, 0)`), the state `+8` set to 1 and the entry run: the wrapper `+0x1C` with `(entry, param)`
/// when set, else the entry `+0x10` with the parameter `+0x14`. Its result goes to `+0xC`; with the
/// TLS slot `[0x82FD89C8]` (allocated on first use, `sub_82F9CBB4`; nothing more when that fails)
/// the finished threads are closed (`sub_82A3FB78(0)`) and the slot's value cleared
/// (`sub_82F9CB84(slot, 0)`). The state becomes 2, the reference dropped (freed at 0,
/// `sub_82A40D10`) and the result answered (low word).
pub(crate) fn thread_start(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let object_raw = cpu.r[3];
    let object = object_raw as u32;
    let at = |offset: u32| object.wrapping_add(offset);
    let (entry, param, handle) = (g.u32(at(0x10))?, g.u32(at(0x14))?, g.u32(at(0x18))?);
    call(cpu, g, game, REGISTER_THREAD, FRAME, &[u64::from(handle), 0])?;
    let wrapper = g.u32(at(0x1C))?;
    g.set_u32(at(8), 1)?;
    let code = if wrapper != 0 {
        call(cpu, g, game, wrapper, FRAME, &[u64::from(entry), u64::from(param)])?
    } else {
        call(cpu, g, game, entry, FRAME, &[u64::from(param)])?
    };
    let code = code as u32;
    g.set_u32(at(0xC), code)?;
    let mut ready = g.u32(TLS_SLOT)? as i32 != -1;
    if !ready {
        let tls = call(cpu, g, game, TLS_ALLOC, FRAME, &[])? as u32;
        g.set_u32(TLS_SLOT, tls)?;
        ready = tls as i32 != -1;
    }
    if ready {
        call(cpu, g, game, CLOSE_FINISHED, FRAME, &[0])?;
        let tls = g.u32(TLS_SLOT)?;
        call(cpu, g, game, TLS_SET, FRAME, &[u64::from(tls), 0])?;
    }
    g.set_u32(at(8), 2)?;
    if add_reference(g, object, u32::MAX)? == 0 {
        call(cpu, g, game, FREE_THREAD, FRAME, &[object_raw])?;
    }
    cpu.r[3] = u64::from(code);
    Ok(())
}

// ---------------------------------------------------------------- the job queue

/// The queue a job (`+0`/`+4` links, `+8` result, byte `+0xD` timed, `+0x10` priority, `+0x14`
/// timer, `+0x1C` done callback, `+0x20` 64-bit delay, `+0x40` queue, `+0x44` run, byte `+0x50`
/// stamps) belongs to: `[+0x40]`, or the job manager's shared queue `[[0x83084548] + 0x24]` when
/// that one's byte `+0xA` is set.
fn job_queue(g: &Guest, job: u32) -> Result<u32> {
    let queue = g.u32(job.wrapping_add(0x40))?;
    if g.u8(queue.wrapping_add(0xA))? == 0 { Ok(queue) } else { g.u32(g.u32(JOBS)?.wrapping_add(0x24)) }
}

/// A timed job's due time: virtual 10 (`+0x28`) of its timer's clock (`[[+0x14] + 0xC]`, with the
/// timer's `+4`) plus its 64-bit delay `+0x20`.
fn due_time(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, job: u32) -> Result<u64> {
    let timer = g.u32(job.wrapping_add(0x14))?;
    let clock = g.u32(timer.wrapping_add(0xC))?;
    let reference = g.u32(timer.wrapping_add(4))?;
    let now = g.u32(g.u32(clock)?.wrapping_add(0x28))?;
    let now = call(cpu, g, game, now, frame, &[u64::from(clock), u64::from(reference)])?;
    Ok(now.wrapping_add(g.u64(job.wrapping_add(0x20))?))
}

/// A queue's (`+8` running, `+9` quit, `+0xA` shared, `+0xC` job list, `+0x18` lock, `+0x40`
/// condition, `+0x98` thread, `+0x9C` done semaphore, `+0xAC` ms stamp, `+0xB0` owner, `+0xB8`
/// 64-bit due time) millisecond stamp: the performance counter (`sub_82EDE320` into the frame's
/// `+0x50`) in seconds (`sub_82A89238`) × 1000 (`fmuls`), truncated (`fctidz`, low word) into `+0xAC`.
fn stamp_ms(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, queue: u32) -> Result<()> {
    let counter = (cpu.r[1] as u32).wrapping_sub(frame) + 0x50;
    call(cpu, g, game, QUERY_COUNTER, frame, &[u64::from(counter)])?;
    let ticks = g.u64(counter)?;
    call(cpu, g, game, COUNTER_SECONDS, frame, &[ticks])?;
    let ms = fp::mul_single(cpu.f[1], fp::load_single(g, THOUSAND)?);
    g.set_u32(queue.wrapping_add(0xAC), fp::fctidz(ms) as u32)
}

/// Post the done semaphore `+0x9C` of `queue` once per entry of the job manager's list (its first
/// word at `[0x83084548]`), when there is any.
fn wake_waiters(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, queue: u64) -> Result<()> {
    let head = g.u32(JOBS)?;
    let (mut node, mut count) = (head, u64::MAX);
    loop {
        node = g.u32(node)?;
        count = count.wrapping_add(1);
        if node == head {
            break;
        }
    }
    if count as u32 as i32 > 0 {
        call(cpu, g, game, SEMAPHORE_RELEASE, frame, &[queue.wrapping_add(0x9C), count])?;
    }
    Ok(())
}

/// `sub_82A87CE8(job, priority)`: a new priority (`+0x10`, low word) for a job: when it differs,
/// under its queue's lock ([`job_queue`], `+0x18`) a job still on the list is unlinked, gets the
/// priority and is queued again ([`queue_job`] with `front` 0); the lock is left.
pub(crate) fn set_job_priority(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (job_raw, priority) = (cpu.r[3], cpu.r[4] as u32);
    let job = job_raw as u32;
    if g.u32(job.wrapping_add(0x10))? == priority {
        return Ok(());
    }
    let queue = job_queue(g, job)?;
    let lock = u64::from(queue) + 0x18;
    enter(cpu, g, game, FRAME, lock, QUEUE_FOREVER)?;
    let anchor = queue.wrapping_add(0xC);
    let mut node = g.u32(anchor)?;
    while node != anchor && node != job {
        node = g.u32(node)?;
    }
    if node != anchor {
        let prev = g.u32(node.wrapping_add(4))?;
        let next = g.u32(node)?;
        g.set_u32(prev, next)?;
        g.set_u32(next.wrapping_add(4), prev)?;
        g.set_u32(job.wrapping_add(0x10), priority)?;
        call(cpu, g, game, QUEUE_JOB, FRAME, &[u64::from(queue), job_raw, 0])?;
    }
    leave(cpu, g, game, FRAME, lock)
}

/// `sub_82A89620(queue, job, front)`: queue a job. Under the queue's lock, with its worker started
/// first when it is not running (byte `+8`, [`start_worker`]): the job goes in before the first
/// entry of the list of a lower priority (signed), or of the same one when the job manager's mode
/// (`[[0x83084548] + 0x3C]`) is 1, both are timed and the job is due earlier ([`due_time`], 64-bit),
/// or when `front` (low byte) is set; at the end otherwise. A job with byte `+0x50` stamps the queue
/// ([`stamp_ms`]) first. The lock is left and the condition `+0x40` signalled
/// (`sub_82A400F0(+0x40, 0)`, its answer returned).
pub(crate) fn queue_job(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let (queue_raw, job_raw, front) = (cpu.r[3], cpu.r[4], cpu.r[5] as u8 != 0);
    let (queue, job) = (queue_raw as u32, job_raw as u32);
    let lock = queue_raw.wrapping_add(0x18);
    enter(cpu, g, game, FRAME, lock, QUEUE_FOREVER)?;
    if g.u8(queue.wrapping_add(8))? == 0 {
        call(cpu, g, game, START_WORKER, FRAME, &[queue_raw])?;
    }
    let anchor = queue.wrapping_add(0xC);
    let timed = g.u8(job.wrapping_add(0xD))? != 0;
    let mut node = g.u32(anchor)?;
    let due = if timed { due_time(cpu, g, game, FRAME, job)? } else { 0 };
    if g.u8(job.wrapping_add(0x50))? != 0 {
        stamp_ms(cpu, g, game, FRAME, queue)?;
    }
    while node != anchor {
        let (mine, theirs) = (g.u32(job.wrapping_add(0x10))? as i32, g.u32(node.wrapping_add(0x10))? as i32);
        if mine > theirs {
            break;
        }
        if mine == theirs {
            if g.u32(g.u32(JOBS)?.wrapping_add(0x3C))? as i32 == 1
                && g.u8(job.wrapping_add(0xD))? != 0
                && g.u8(node.wrapping_add(0xD))? != 0
                && due < due_time(cpu, g, game, FRAME, node)?
            {
                break;
            }
            if front {
                break;
            }
        }
        node = g.u32(node)?;
    }
    let prev = g.u32(node.wrapping_add(4))?;
    g.set_u32(node.wrapping_add(4), job)?;
    g.set_u32(prev, job)?;
    g.set_u32(job.wrapping_add(4), prev)?;
    g.set_u32(job, node)?;
    leave(cpu, g, game, FRAME, lock)?;
    call(cpu, g, game, CONDITION_SIGNAL, FRAME, &[queue_raw.wrapping_add(0x40), 0]).map(drop)
}

/// `sub_82A89500(queue)`: start a queue's worker. The owner `[+0xB0]`'s virtual 1 runs (r4 as the
/// caller left it); a shared queue (byte `+0xA`) is only marked running (`+8` 1). Otherwise the six
/// words `[0x83084548] + 8..+0x1C` are the thread info at the frame's `+0x50` (a null or empty name,
/// the last, replaced by the first entry of the owner's list `+4` plus 8, or 0 when it is empty),
/// the thread made (`sub_82A40EF8(+0x98, sub_82A89AC8, queue, info, [0x8308444C])`), and the queue
/// polled (an alertable `sub_82EE24A8(1, 1)` sleep a time) until it runs or 5000 ticks have passed.
pub(crate) fn start_worker(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let queue_raw = cpu.r[3];
    let queue = queue_raw as u32;
    let running = queue.wrapping_add(8);
    let owner = g.u32(queue.wrapping_add(0xB0))?;
    let start = g.u32(g.u32(owner)?.wrapping_add(4))?;
    call(cpu, g, game, start, FRAME, &[u64::from(owner)])?;
    if g.u8(queue.wrapping_add(0xA))? != 0 {
        return g.set_u8(running, 1);
    }
    let info = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    let jobs = g.u32(JOBS)?;
    for k in 0..6 {
        g.set_u32(info + 4 * k, g.u32(jobs.wrapping_add(8 + 4 * k))?)?;
    }
    let name = g.u32(info + 0x14)?;
    if name == 0 || g.u8(name)? == 0 {
        let list = g.u32(queue.wrapping_add(0xB0))?.wrapping_add(4);
        let first = if g.u32(list.wrapping_add(4))? == list { 0 } else { g.u32(list)?.wrapping_add(8) };
        g.set_u32(info + 0x14, first)?;
    }
    let wrapper = g.u32(JOB_WRAPPER)?;
    call(cpu, g, game, CREATE_THREAD, FRAME, &[queue_raw.wrapping_add(0x98), WORKER, queue_raw, u64::from(info), u64::from(wrapper)])?;
    let until = call(cpu, g, game, TICKS, FRAME, &[])?.wrapping_add(0x3A98);
    if g.u8(running)? != 0 {
        return Ok(());
    }
    loop {
        let now = call(cpu, g, game, TICKS, FRAME, &[])?.wrapping_add(0x2710);
        if until as u32 <= now as u32 {
            return Ok(());
        }
        call(cpu, g, game, SLEEP, FRAME, &[1, 1])?;
        if g.u8(running)? != 0 {
            return Ok(());
        }
    }
}

/// `sub_82A89AC8(queue)`: a queue's worker thread. It stamps the queue ([`stamp_ms`]), marks it
/// running (`+8` 1) and, under its lock, takes the first job off the list: the job [`pick_job`]
/// gives runs outside the lock (`[+0x44]` with the job); a non-zero result goes to the job's `+8`,
/// its done callback `+0x1C` runs and the waiters of this queue and of the job's own (`+0x40`, when
/// another) are woken ([`wake_waiters`]). An empty list waits on the condition `+0x40`
/// (`sub_82A3FF98`); a non-zero answer from that, or the quit byte `+9`, ends the thread: the lock is
/// left, `+8` cleared and 0 answered.
pub(crate) fn run_worker(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let queue_raw = cpu.r[3];
    let queue = queue_raw as u32;
    let lock = queue_raw.wrapping_add(0x18);
    stamp_ms(cpu, g, game, FRAME, queue)?;
    g.set_u8(queue.wrapping_add(8), 1)?;
    enter(cpu, g, game, FRAME, lock, QUEUE_FOREVER)?;
    let anchor = queue.wrapping_add(0xC);
    loop {
        if g.u32(anchor.wrapping_add(4))? == anchor {
            let condition = queue_raw.wrapping_add(0x40);
            if call(cpu, g, game, CONDITION_WAIT, FRAME, &[condition, lock, QUEUE_FOREVER])? as u32 != 0 {
                break;
            }
        } else {
            let first = g.u32(anchor)?;
            g.set_u32(g.u32(first)?.wrapping_add(4), anchor)?;
            let second = g.u32(g.u32(anchor)?)?;
            g.set_u32(anchor, second)?;
            let job_raw = call(cpu, g, game, PICK_JOB, FRAME, &[queue_raw, u64::from(first)])?;
            let job = job_raw as u32;
            leave(cpu, g, game, FRAME, lock)?;
            let run = g.u32(job.wrapping_add(0x44))?;
            let result = call(cpu, g, game, run, FRAME, &[job_raw])?;
            if result as u32 != 0 {
                let done = g.u32(job.wrapping_add(0x1C))?;
                let owner = g.u32(job.wrapping_add(0x40))?;
                g.set_u32(job.wrapping_add(8), result as u32)?;
                call(cpu, g, game, done, FRAME, &[job_raw])?;
                wake_waiters(cpu, g, game, FRAME, queue_raw)?;
                if owner != queue {
                    wake_waiters(cpu, g, game, FRAME, u64::from(owner))?;
                }
            }
            enter(cpu, g, game, FRAME, lock, QUEUE_FOREVER)?;
        }
        if g.u8(queue.wrapping_add(9))? != 0 {
            break;
        }
    }
    leave(cpu, g, game, FRAME, lock)?;
    g.set_u8(queue.wrapping_add(8), 0)?;
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_82A89C68(queue, job)`: the job to run of `job` just taken off the list. Only a timed job in
/// mode 1 (`[[0x83084548] + 0x3C]`) is weighed: when the queue's due time `+0xB8` is set and the
/// job is due before it ([`due_time`], 64-bit), the next entries of the same priority that are
/// timed are searched for one due after `+0xB8`; that one is unlinked and run instead, the job
/// going back to the front. `+0xB8` takes the due time of the job run. Answers the job to run.
pub(crate) fn pick_job(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (queue, job_raw) = (cpu.r[3] as u32, cpu.r[4]);
    let job = job_raw as u32;
    if g.u8(job.wrapping_add(0xD))? == 0 || g.u32(g.u32(JOBS)?.wrapping_add(0x3C))? as i32 != 1 {
        cpu.r[3] = job_raw;
        return Ok(());
    }
    let due_at = queue.wrapping_add(0xB8);
    let mut due = due_time(cpu, g, game, FRAME, job)?;
    let mut picked = job_raw;
    let now = g.u64(due_at)?;
    if now != 0 && due < now {
        let anchor = queue.wrapping_add(0xC);
        let mut node = g.u32(anchor)?;
        while g.u8(node.wrapping_add(0xD))? != 0 && g.u32(node.wrapping_add(0x10))? == g.u32(job.wrapping_add(0x10))? {
            let theirs = due_time(cpu, g, game, FRAME, node)?;
            if g.u64(due_at)? < theirs {
                let first = g.u32(anchor)?;
                due = theirs;
                g.set_u32(job.wrapping_add(4), anchor)?;
                g.set_u32(job, first)?;
                g.set_u32(anchor, job)?;
                g.set_u32(g.u32(job)?.wrapping_add(4), job)?;
                picked = u64::from(node);
                let (prev, next) = (g.u32(node.wrapping_add(4))?, g.u32(node)?);
                g.set_u32(prev, next)?;
                g.set_u32(next.wrapping_add(4), prev)?;
                break;
            }
            node = g.u32(node)?;
        }
    }
    g.set_u64(due_at, due)?;
    cpu.r[3] = picked;
    Ok(())
}

/// `sub_82A87E78(job, deadline)`: wait for a job: with a deadline (`[deadline]` set), on its queue
/// ([`job_queue`], `sub_82A89A68(queue, job, deadline)`). Answers the job's result `+8`.
pub(crate) fn wait_for_job(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (job_raw, deadline) = (cpu.r[3], cpu.r[4]);
    let job = job_raw as u32;
    if g.u32(deadline as u32)? != 0 {
        let queue = job_queue(g, job)?;
        call(cpu, g, game, WAIT_JOB, 0x60, &[u64::from(queue), job_raw, deadline])?;
    }
    cpu.r[3] = u64::from(g.u32(job.wrapping_add(8))?);
    Ok(())
}

/// `sub_82A89A68(queue, job, deadline)`: while the job has no result (`+8`) and the deadline word
/// is past the tick count + 10000 (unsigned), wait on the queue's done semaphore `+0x9C` until the
/// deadline ([`semaphore_wait`]).
pub(crate) fn wait_job_done(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (queue_raw, job, deadline_raw) = (cpu.r[3], cpu.r[4] as u32, cpu.r[5]);
    let deadline = deadline_raw as u32;
    if g.u32(job.wrapping_add(8))? != 0 {
        return Ok(());
    }
    loop {
        let now = call(cpu, g, game, TICKS, FRAME, &[])?.wrapping_add(0x2710);
        if g.u32(deadline)? <= now as u32 {
            return Ok(());
        }
        call(cpu, g, game, SEMAPHORE_WAIT, FRAME, &[queue_raw.wrapping_add(0x9C), deadline_raw])?;
        if g.u32(job.wrapping_add(8))? != 0 {
            return Ok(());
        }
    }
}

/// `sub_82A89238(counter)`: a performance-counter value in seconds (f1): the counter as a double
/// (`sub_82F57EE0`) times the seconds per tick cached at 0x830CFFC0 (worked out while it is 0.0 as
/// 1.0 over the 49.875 MHz timebase, `fdiv`, and stored back), rounded to single (`frsp`).
pub(crate) fn counter_seconds(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let counter = cpu.r[3];
    let mut scale = fp::load_double(g, TICK_SCALE)?;
    if scale == fp::load_double(g, SCALE_UNSET)? {
        call(cpu, g, game, TO_DOUBLE, FRAME, &[0x02F9_0838])?;
        scale = fp::load_double(g, ONE_DOUBLE)? / cpu.f[1];
        g.set_u64(TICK_SCALE, scale.to_bits())?;
    }
    call(cpu, g, game, TO_DOUBLE, FRAME, &[counter])?;
    cpu.f[1] = fp::frsp(cpu.f[1] * scale);
    Ok(())
}

/// `sub_82A8AEB0(timer)`: with `+4` set, virtual 4 of `[+0xC]` gets `(object, [+4])`; then `+0`,
/// `+4`, `+8` and `+0xC` are cleared.
pub(crate) fn reset_timer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let timer = cpu.r[3] as u32;
    let reference = g.u32(timer.wrapping_add(4))?;
    if reference != 0 {
        let object = g.u32(timer.wrapping_add(0xC))?;
        let release = g.u32(g.u32(object)?.wrapping_add(0x10))?;
        call(cpu, g, game, release, 0x60, &[u64::from(object), u64::from(reference)])?;
    }
    for offset in [0, 4, 8, 0xC] {
        g.set_u32(timer.wrapping_add(offset), 0)?;
    }
    Ok(())
}

/// `sub_82A877B0(this)`: the timer `+0x14`, when set, reset ([`reset_timer`]) and given back to the
/// timer allocator `[0x8308454C]` (virtual 3 with `(timer, 0)`); `+0x14` cleared; answers 1.
pub(crate) fn drop_timer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let timer = g.u32(this.wrapping_add(0x14))?;
    if timer != 0 {
        call(cpu, g, game, RESET_TIMER, FRAME, &[u64::from(timer)])?;
        let allocator = g.u32(TIMER_ALLOCATOR)?;
        let free = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
        call(cpu, g, game, free, FRAME, &[u64::from(allocator), u64::from(timer), 0])?;
    }
    g.set_u32(this.wrapping_add(0x14), 0)?;
    cpu.r[3] = 1;
    Ok(())
}
