//! Round 23 (file 23): the movable props and the traffic. `SFXCTL_DynamicObjectPhysics`' and
//! `SFXCTL_TrafficCarPhysics`' reset and update virtuals; `SFXObj_Dynamic`'s and the skate prop's
//! reset and update with what they run (attribute loads, impacts, whoosh, splice sound, state
//! events, the rolling loop event and its bank settings); the traffic engine, horn (with
//! `c_car_alarm`), skid and woosh virtuals and the four registered event blocks they make; and the
//! small field, binding and reference helpers they share. Every `bl`, `bctrl` and tail `b` goes
//! through [`call`] with the registers the callee reads; frame locals a callee reads are written at
//! the original's frame addresses, in its order. Float branches follow the original: an unordered
//! compare takes `ble`, `bge` and `bne` (they test a bit `fcmpu` leaves clear) and none of `blt`, `bgt`, `beq`.

use core::arch::x86_64::*;

use super::leaves::{ATTRIB_CACHE, NO_FIELD, ROOT, ZERO};
use super::sfx4::{clamp, copy_block, held};
use super::{call, sfx3};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

// ---------------------------------------------------------------- callees

const FIELD_OF: u32 = 0x82B7_2420;
const RELEASE: u32 = 0x82B6_9978;
const CLASS_OF: u32 = 0x82B6_BC30;
const COLLECTION_OF: u32 = 0x82B6_DE10;
/// `sub_82B69B08(class key, collection key)`: the vault collection, or 0.
const COLLECTION: u32 = 0x82B6_9B08;
const POINT_AT: u32 = 0x82B6_D218;
const INSTANCE_REF: u32 = 0x82B6_CC78;
const LOCK: u32 = 0x82ED_FEC0;
const UNLOCK: u32 = 0x82ED_FF50;
const FILE_EVENT: u32 = 0x828E_2B48;
const FIND_TABLE: u32 = 0x828E_3250;
const ADD_EVENT: u32 = 0x828E_2AF0;
const ALLOC: u32 = 0x828E_2730;
const FREE: u32 = 0x828E_27B0;
const RUN_CALLBACKS: u32 = 0x828E_2C78;
const ALLOC_CURRENT: u32 = 0x8298_C8F0;
const RANDOM: u32 = 0x82A8_AF10;
const SPRINTF: u32 = 0x82F4_DD20;
const MEMCPY: u32 = 0x82F5_2B30;
const MAP_FIND: u32 = 0x8252_8840;
const LOAD_BANK: u32 = 0x828D_CCF8;
const NOTIFY: u32 = 0x828D_F6F0;
const POST_EVENT: u32 = 0x824A_9900;
const CLEAR_MESSAGE: u32 = 0x8248_1D80;
const SEND: u32 = 0x824A_A858;
const ENTRY_BAND: u32 = 0x8249_7088;
const ENTRY_LEVEL: u32 = 0x8249_6C58;
const ENTRY_SCALE: u32 = 0x8249_6F50;
const QUEUE_COLLISION: u32 = 0x8248_6EF0;
const QUEUE_WHOOSH: u32 = 0x8248_8050;
const SPLICE_SOUND: u32 = 0x8249_7F48;
const BIND_CAR: u32 = 0x8248_4148;
/// `sub_824B5D80(physics)`: the physics object's active byte (0 in the replay modes).
const ACTIVE: u32 = 0x824B_5D80;
const BIND_PROP: u32 = 0x824B_52A0;
const BIND_WHOOSH: u32 = 0x824C_4E90;
const WHOOSH_FIELD: u32 = 0x824C_4EF8;
const SPEED_PERMILLE: u32 = 0x824E_3810;
const SPEED_RANDOM: u32 = 0x824E_6FE8;
// The ports below, reached the same way.
const RELEASE_REF: u32 = 0x8244_D168;
const SPEED_CAP: u32 = 0x824A_DEE0;
const PROP_EVENT: u32 = 0x824B_3B20;
const DEFAULT_PROP: u32 = 0x824B_5308;
const WHOOSH_GATE: u32 = 0x824C_4F50;
const ALARM_EVENT: u32 = 0x824D_0D58;
const ENGINE_EVENT: u32 = 0x824D_5B20;
const HORN_EVENT: u32 = 0x824D_5C30;
const SKID_EVENT: u32 = 0x824D_5D20;
const PROP_ATTRIBUTES: u32 = 0x824E_3160;
const PROP_KEY: u32 = 0x824E_38B8;
const IMPACT_ATTRIBUTES: u32 = 0x824E_3930;
const IMPACT_SCALE: u32 = 0x824E_3B08;

// ---------------------------------------------------------------- data

/// The registry lock word, the game world (its audio frame records from `+0x2F070`), the listener,
/// the bank owner, the file system, the message sink and the Attrib database.
const REGISTRY_LOCK: u32 = 0x8306_84F0;
const WORLD: u32 = 0x8308_3C38;
const LISTENER: u32 = 0x830C_FDD4;
const BANKS: u32 = 0x830C_FDCC;
const FILES: u32 = 0x830C_FDBC;
const MESSAGES: u32 = 0x830C_FDDC;
const DATABASE: u32 = 0x8308_4614;
/// The zero block as `lis`/`addi` leave it in a register (sign-extended).
const NO_FIELD_RAW: u64 = 0xFFFF_FFFF_830D_0850;
/// Rodata singles: 1.0, -1.0, 0.1, 0.2, 0.25, 3.6, 5.0, 10.0, 15.0, 32767.0; and the double 0.1.
const ONE: u32 = 0x8231_A844;
const MINUS_ONE: u32 = 0x8216_DEE0;
const TENTH: u32 = 0x8206_41A8;
const FIFTH: u32 = 0x8209_9280;
const QUARTER: u32 = 0x820C_6D98;
const KMH: u32 = 0x822F_8628;
const FIVE: u32 = 0x821F_1790;
const TEN: u32 = 0x8219_63E4;
const FIFTEEN: u32 = 0x820B_D16C;
const TOP: u32 = 0x8217_47FC;
const MIN_STEP: u32 = 0x822F_8670;
/// The prop collections' class and the default collection's key.
const PROP_CLASS: u64 = 0xB05F_7C74_C63A_CFB8;
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;

// ---------------------------------------------------------------- shared steps

/// The `lwarx`/`stwcx.` increment of a collection's count (`+4`): on the one guest thread, a load
/// and a store.
fn add_reference(g: &mut Guest, collection: u32) -> Result<()> {
    let count = g.u32(collection.wrapping_add(4))?;
    g.set_u32(collection.wrapping_add(4), count.wrapping_add(1))
}

/// `[[this + 0xC] + 0xC] + 0x3C` = 1 when both links are set.
fn flag_owner(g: &mut Guest, this: u32) -> Result<()> {
    let owner = g.u32(this.wrapping_add(0xC))?;
    if owner == 0 {
        return Ok(());
    }
    let node = g.u32(owner.wrapping_add(0xC))?;
    if node == 0 {
        return Ok(());
    }
    g.set_u32(node.wrapping_add(0x3C), 1)
}

/// `[this + a]` or `[this + b]` set (the second read only when the first is 0).
fn either(g: &Guest, this: u32, a: u32, b: u32) -> Result<bool> {
    Ok(g.u32(this.wrapping_add(a))? != 0 || g.u32(this.wrapping_add(b))? != 0)
}

/// Field `key` of `collection` (`sub_82B72420(collection, key, 0)`): its address, or the zero block
/// when the collection is null or has no such field (low words).
fn field_at(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, collection: u32, key: u64) -> Result<u32> {
    if collection == 0 {
        return Ok(NO_FIELD);
    }
    let found = call(cpu, g, game, FIELD_OF, frame, &[u64::from(collection), key, 0])? as u32;
    Ok(if found == 0 { NO_FIELD } else { found })
}

/// [`field_at`] of the settings collection `[[[0x830CFDA4] + 0x2C]]`.
fn settings_field(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, key: u64) -> Result<u32> {
    let collection = g.u32(g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x2C))?)?;
    field_at(cpu, g, game, frame, collection, key)
}

/// A field getter `(holder)` (frame 0x60): in r3 the field `key` of the collection `[holder]` as the
/// lookup leaves it, else the zero block.
fn field_pointer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, key: u64) -> Result<()> {
    let collection = g.u32(cpu.r[3] as u32)?;
    if collection != 0 && call(cpu, g, game, FIELD_OF, 0x60, &[u64::from(collection), key, 0])? as u32 != 0 {
        return Ok(());
    }
    cpu.r[3] = NO_FIELD_RAW;
    Ok(())
}

/// The collection `key` of `class` (`sub_82B6DE10`; none without the class) counted up (`+4`) when
/// found, and its layout (`+0x24`, read first; the zero block without one or without a collection).
fn counted_collection(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, class: u64, key: u64) -> Result<(u64, u32)> {
    if class as u32 == 0 {
        return Ok((0, NO_FIELD));
    }
    let collection = call(cpu, g, game, COLLECTION_OF, frame, &[class, key])?;
    if collection as u32 == 0 {
        return Ok((collection, NO_FIELD));
    }
    let layout = g.u32((collection as u32).wrapping_add(0x24))?;
    add_reference(g, collection as u32)?;
    Ok((collection, if layout == 0 { NO_FIELD } else { layout }))
}

/// File the event block `this` in `table` under the registry lock `[0x830684F0]`
/// (`sub_82EDFEC0(lock, -1)` / `sub_82EDFF50(lock)`): `sub_828E2B48(table, this + 4, this)`; when
/// that fails (below 0) the table is found first (`sub_828E3250(table, entry)`, under the lock) and
/// the block added (`sub_828E2AF0(table, this + 4, this)`).
fn register_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, table: u64, entry: u64, this_raw: u64) -> Result<()> {
    let lock = g.u32(REGISTRY_LOCK)?;
    call(cpu, g, game, LOCK, frame, &[u64::from(lock), u64::MAX])?;
    let filed = call(cpu, g, game, FILE_EVENT, frame, &[table, this_raw.wrapping_add(4), this_raw])?;
    let lock = g.u32(REGISTRY_LOCK)?;
    call(cpu, g, game, UNLOCK, frame, &[u64::from(lock)])?;
    if (filed as i32) < 0 {
        let lock = g.u32(REGISTRY_LOCK)?;
        call(cpu, g, game, LOCK, frame, &[u64::from(lock), u64::MAX])?;
        call(cpu, g, game, FIND_TABLE, frame, &[table, entry])?;
        let lock = g.u32(REGISTRY_LOCK)?;
        call(cpu, g, game, UNLOCK, frame, &[u64::from(lock)])?;
        call(cpu, g, game, ADD_EVENT, frame, &[table, this_raw.wrapping_add(4), this_raw])?;
    }
    Ok(())
}

/// `x % 100` as the originals compute it (`mulhwu` by 0x51EB851F, `srwi 5`, `mulli 100`, `subf`).
fn mod_100(x: u32) -> u32 {
    let q = ((u64::from(x) * 0x51EB_851F) >> 32) as u32 >> 5;
    x.wrapping_sub(q.wrapping_mul(100))
}

/// `x % 9` the same way (`mulhwu` by 0x38E38E39, `srwi 1`, times 9, `subf`).
fn mod_9(x: u32) -> u32 {
    let q = ((u64::from(x) * 0x38E3_8E39) >> 32) as u32 >> 1;
    x.wrapping_sub(q.wrapping_mul(9))
}

/// `1 << state` for a state at or above 0 (`srwi 31`, `slw`, `addi -1`, `and`; `slw` by 32..63
/// gives 0), else 0.
fn state_mask(state: u32) -> u32 {
    let shifted = if state & 0x20 != 0 { 0 } else { 1u32 << (state & 0x1F) };
    if state >> 31 == 0 { shifted } else { 0 }
}

/// Post `id` with two zeroed records passed by value (`sub_824A9900`): the frame words
/// `+0xC0..+0xF4` and `+0x90..+0xB4` (`+0xA8` = `mask`) written, the 0x28 bytes from `+0xD0`
/// copied to `+0x60` (`sub_82F52B30`, the second record's stack part), then the doublewords at
/// `+0x90..+0xB0` and `+0xC0`/`+0xC8` in r4..r10.
fn post_record(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, sp: u32, id: u64, mask: u32) -> Result<()> {
    for k in 0..14 {
        g.set_u32(sp + 0xC0 + 4 * k, 0)?;
    }
    for k in 0..10 {
        let offset = 0x90 + 4 * k;
        g.set_u32(sp + offset, if offset == 0xA8 { mask } else { 0 })?;
    }
    call(cpu, g, game, MEMCPY, frame, &[u64::from(sp + 0x60), u64::from(sp + 0xD0), 0x28])?;
    let mut args = [id; 8];
    for (k, offset) in [0x90, 0x98, 0xA0, 0xA8, 0xB0, 0xC0, 0xC8].into_iter().enumerate() {
        args[k + 1] = g.u64(sp + offset)?;
    }
    call(cpu, g, game, POST_EVENT, frame, &args).map(drop)
}

/// `vspltw128 v,v,0` of the block at `ea` (`lvx128`): its element 0 in every lane.
#[target_feature(enable = "sse4.1")]
unsafe fn splat_first(g: &Guest, ea: u32) -> Result<__m128> {
    unsafe { Ok(_mm_castsi128_ps(vmx::vspltw128::<{ vmx::SPLAT_W0 }>(vmx::lvx128(g, ea)?))) }
}

/// The 0.0, 0.0, 0.0, 0 vector the physics resets build at the frame's `+0x50` and store (`lvx128`,
/// `stvx128`) at each of `this + offsets`.
fn clear_vectors(g: &mut Guest, sp: u32, this: u32, offsets: &[u32]) -> Result<()> {
    let zero = g.u32(ZERO)?;
    for (k, word) in [zero, zero, zero, 0].into_iter().enumerate() {
        g.set_u32(sp + 0x50 + 4 * k as u32, word)?;
    }
    for &offset in offsets {
        copy_block(g, this.wrapping_add(offset), sp + 0x50)?;
    }
    Ok(())
}

/// Each `(slot, virtual, vector)`: the object at `this + slot` gets its virtual (byte offset) with
/// `this + vector`.
fn push_vectors(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this_raw: u64, calls: &[(u32, u32, u64)]) -> Result<()> {
    for &(slot, method, vector) in calls {
        let object = g.u32((this_raw as u32).wrapping_add(slot))?;
        let function = g.u32(g.u32(object)?.wrapping_add(method))?;
        call(cpu, g, game, function, frame, &[u64::from(object), this_raw.wrapping_add(vector)])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- small helpers

/// `sub_8244D168(ref)`: release the counted object `[ref]`: its count (`+4`) down by one and, at 0,
/// its virtual 0 with 1 (a tail `bctr`). r3 is the object.
pub(crate) fn release_ref(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let object = g.u32(cpu.r[3] as u32)?;
    cpu.r[3] = u64::from(object);
    if object == 0 {
        return Ok(());
    }
    let count = g.u32(object.wrapping_add(4))?.wrapping_sub(1);
    g.set_u32(object.wrapping_add(4), count)?;
    if count != 0 {
        return Ok(());
    }
    let destroy = g.u32(g.u32(object)?)?;
    call(cpu, g, game, destroy, 0, &[u64::from(object), 1]).map(drop)
}

/// `sub_824ADEE0(holder)`: field 0x11FAA9AA_DDC78EC0 (the traffic car's speed cap) of the collection
/// `[holder]`, else the zero block.
pub(crate) fn speed_cap(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    field_pointer(cpu, g, game, 0x11FA_A9AA_DDC7_8EC0)
}

/// `sub_824C4F50(holder)`: field 0x875BA753_41DC8391 (the whoosh gate) of the collection
/// `[holder]`, else the zero block.
pub(crate) fn whoosh_gate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    field_pointer(cpu, g, game, 0x875B_A753_41DC_8391)
}

/// `sub_824B5308(ref)`: point the reference (`sub_82B6D218`) at the default collection of the prop
/// class (`sub_82B69B08(0xB05F7C74C63ACFB8, 0xD7EDBD362D7D2152)`).
pub(crate) fn bind_default_prop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let reference = cpu.r[3];
    let collection = call(cpu, g, game, COLLECTION, FRAME, &[PROP_CLASS, DEFAULT_KEY])?;
    call(cpu, g, game, POINT_AT, FRAME, &[reference, collection]).map(drop)
}

/// `sub_824F9048(this, from)`: `+0x40` = `[from]`, then the tail `sub_828DF6F0(this, from)`.
pub(crate) fn set_word_and_notify(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this_raw, from) = (cpu.r[3], cpu.r[4]);
    let word = g.u32(from as u32)?;
    g.set_u32((this_raw as u32).wrapping_add(0x40), word)?;
    call(cpu, g, game, NOTIFY, 0, &[this_raw, from]).map(drop)
}

/// `sub_824F9718(this, from)`: `+0x40` = `[[0x830CFD94] + 0x10]`, `+0x44` = `[from]`, then the tail
/// `sub_828DF6F0(this, from)`.
pub(crate) fn set_words_and_notify(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this_raw, from) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let first = g.u32(g.u32(0x830C_FD94)?.wrapping_add(0x10))?;
    g.set_u32(this.wrapping_add(0x40), first)?;
    let word = g.u32(from as u32)?;
    g.set_u32(this.wrapping_add(0x44), word)?;
    call(cpu, g, game, NOTIFY, 0, &[this_raw, from]).map(drop)
}

// ---------------------------------------------------------------- registered event blocks

/// `sub_824B3B20(this, speed, a, b, c, d, e, f, ...)`: a movable prop's 0x8C loop event: `+4` and
/// `+0x2C`/`+0x30` 0x7FFF, `+0xC` 0x1000, `+0x14` 25000, `+8`, `+0x18..+0x20`, `+0x28` 0; speed
/// and `a` held to 0..1000 ([`clamp`]) at `+0x10`/`+0x24`, `b..e` to 0x400 at `+0x34..+0x40`, `f`
/// to 0x7FFF at `+0x44`, and the 17 stack words (`sp + 0x54 + 8k`) at `+0x48..+0x88` (0x1000,
/// 0x7FFF, twelve 10000, three 0x7FFF); then filed in the table 0x8302EF88 ([`register_event`]).
/// Returns this.
pub(crate) fn construct_prop_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    const STACK_LIMITS: [u32; 17] = [
        0x1000, 0x7FFF, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710, 0x2710,
        0x7FFF, 0x7FFF, 0x7FFF,
    ];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let caller = cpu.r[1] as u32;
    let arg = |i: usize| cpu.r[i] as u32;
    let (speed, a, rest, f) = (arg(4), arg(5), [arg(6), arg(7), arg(8), arg(9)], arg(10));
    g.set_u32(at(4), 0x7FFF)?;
    g.set_u32(at(8), 0)?;
    g.set_u32(at(0xC), 0x1000)?;
    g.set_u32(at(0x10), clamp(speed, 1000))?;
    g.set_u32(at(0x18), 0)?;
    g.set_u32(at(0x14), 0x61A8)?;
    g.set_u32(at(0x1C), 0)?;
    g.set_u32(at(0x20), 0)?;
    g.set_u32(at(0x24), clamp(a, 1000))?;
    g.set_u32(at(0x28), 0)?;
    g.set_u32(at(0x2C), 0x7FFF)?;
    g.set_u32(at(0x30), 0x7FFF)?;
    for (k, value) in (0u32..).zip(rest) {
        g.set_u32(at(0x34 + 4 * k), clamp(value, 0x400))?;
    }
    g.set_u32(at(0x44), clamp(f, 0x7FFF))?;
    for (k, limit) in (0u32..).zip(STACK_LIMITS) {
        let word = g.u32(caller + 0x54 + 8 * k)?;
        g.set_u32(at(0x48 + 4 * k), clamp(word, limit))?;
    }
    register_event(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EF88, 0xFFFF_FFFF_8302_D604, this_raw)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824D5B20(this, kind)`: the traffic engine's 0x4C event: `+4..+0x20`, `+0x2C`, `+0x34`,
/// `+0x38`, `+0x40..+0x48` 0, `+0x24` 0x1000, `+0x28` 25000, `+0x30` 0x7FFF, `+0x3C` the kind held
/// to 0..9; filed in the table 0x8302EF00 ([`register_event`]). Returns this.
pub(crate) fn construct_engine_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this_raw, kind) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, word) in [
        (8, 0), (4, 0), (0xC, 0), (0x10, 0), (0x14, 0), (0x18, 0), (0x1C, 0), (0x20, 0), (0x24, 0x1000), (0x28, 0x61A8),
        (0x2C, 0), (0x30, 0x7FFF), (0x34, 0), (0x38, 0), (0x3C, clamp(kind, 9)), (0x40, 0), (0x44, 0), (0x48, 0),
    ] {
        g.set_u32(at(offset), word)?;
    }
    register_event(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EF00, 0xFFFF_FFFF_8302_D57C, this_raw)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824D0D58(this, kind)`: the car alarm's 0x28 event: `+8`/`+0xC` 0x7FFF, `+4`, `+0x10`,
/// `+0x1C`, `+0x20` 0, `+0x14` 0x1000, `+0x18` 25000, `+0x24` the kind held to 0..4; filed in the
/// table 0x8302EF20 ([`register_event`]). Returns this.
pub(crate) fn construct_alarm_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this_raw, kind) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, word) in [
        (8, 0x7FFF), (0xC, 0x7FFF), (4, 0), (0x10, 0), (0x14, 0x1000), (0x18, 0x61A8), (0x1C, 0), (0x20, 0), (0x24, clamp(kind, 4)),
    ] {
        g.set_u32(at(offset), word)?;
    }
    register_event(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EF20, 0xFFFF_FFFF_8302_D59C, this_raw)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824D5C30(this, kind)`: the traffic horn's 0x28 event: `+4`, `+0xC`, `+0x14`, `+0x1C`, `+0x24`
/// 0, `+8` the kind held to 0..10, `+0x10` 0x1000, `+0x18` 25000, `+0x20` 0x7FFF; filed in the table
/// 0x8302EF08 ([`register_event`]). Returns this.
pub(crate) fn construct_horn_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this_raw, kind) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, word) in [
        (4, 0), (8, clamp(kind, 0xA)), (0xC, 0), (0x10, 0x1000), (0x14, 0), (0x18, 0x61A8), (0x1C, 0), (0x20, 0x7FFF), (0x24, 0),
    ] {
        g.set_u32(at(offset), word)?;
    }
    register_event(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EF08, 0xFFFF_FFFF_8302_D584, this_raw)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824D5D20(this)`: the traffic skids' 0x30 event: `+4..+0xC`, `+0x14..+0x20`, `+0x2C` 0,
/// `+0x10` 0x1000, `+0x24` 25000, `+0x28` 0x7FFF; filed in the table 0x8302EF10
/// ([`register_event`]). Returns this.
pub(crate) fn construct_skid_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for (offset, word) in [
        (8, 0), (4, 0), (0xC, 0), (0x10, 0x1000), (0x14, 0), (0x18, 0), (0x1C, 0), (0x20, 0), (0x24, 0x61A8), (0x28, 0x7FFF),
        (0x2C, 0),
    ] {
        g.set_u32(at(offset), word)?;
    }
    register_event(cpu, g, game, FRAME, 0xFFFF_FFFF_8302_EF10, 0xFFFF_FFFF_8302_D58C, this_raw)?;
    cpu.r[3] = this_raw;
    Ok(())
}

// ---------------------------------------------------------------- the traffic

/// `sub_824D6110(this)`: `SFXObj_TrafficEngine`'s start, while `[+0x10]+0x34` is set and there is
/// no event at `+0x2C`: the reference at `+0x7C` pointed (`sub_82B6D218`) at the collection
/// `sub_82B69B08(0x259095163B974174, [[+0x1C] + 0xA8])`; the engine kind (the halfword `[+0x80] +
/// 8`) at `+0x30`, kind 1 becoming 7 or 8 and kind 3 becoming 6 at random (`sub_82A8AF10`, mod 100
/// under 33 / 66 and under 50); a 0x4C event of that kind (`sub_828E2730`, [`construct_engine_event`])
/// at `+0x2C`; with one, `+0x34..+0x4C` set (`[[+0x1C] + 0x94]`, 0.0, 1.0 and `[+0x80]`'s two first
/// singles) and eight fields of `[+0x7C]` at `+0x50..+0x70`.
pub(crate) fn start_traffic_engine(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const SINGLES: [(u32, u64); 6] = [
        (0x50, 0x2C15_86C6_D46B_89DF), (0x54, 0xD048_F5E8_09B0_70C0), (0x58, 0xE6B3_BD54_DF5A_C0A5),
        (0x5C, 0x7EA0_A898_87B3_746C), (0x60, 0x7FD8_4F2C_9C37_4F46), (0x64, 0xE67C_4A17_326C_555D),
    ];
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u8(g.u32(at(0x10))?.wrapping_add(0x34))? == 0 || g.u32(at(0x2C))? != 0 {
        return Ok(());
    }
    let key = g.u64(g.u32(at(0x1C))?.wrapping_add(0xA8))?;
    let collection = call(cpu, g, game, COLLECTION, FRAME, &[0x2590_9516_3B97_4174, key])?;
    call(cpu, g, game, POINT_AT, FRAME, &[this_raw.wrapping_add(0x7C), collection])?;
    let kind = g.u16(g.u32(at(0x80))?.wrapping_add(8))? as i16 as i32;
    g.set_u32(at(0x30), kind as u32)?;
    if kind == 1 {
        let roll = mod_100(call(cpu, g, game, RANDOM, FRAME, &[])? as u32) as i32;
        if roll < 0x21 {
            g.set_u32(at(0x30), 7)?;
        } else if roll < 0x42 {
            g.set_u32(at(0x30), 8)?;
        }
    } else if kind == 3 {
        let roll = mod_100(call(cpu, g, game, RANDOM, FRAME, &[])? as u32) as i32;
        if roll < 0x32 {
            g.set_u32(at(0x30), 6)?;
        }
    }
    let block = call(cpu, g, game, ALLOC, FRAME, &[0x4C])?;
    let event = if block as u32 == 0 {
        cpu.r[3] = 0;
        0
    } else {
        let kind = g.u32(at(0x30))?;
        call(cpu, g, game, ENGINE_EVENT, FRAME, &[block, u64::from(kind)])? as u32
    };
    g.set_u32(at(0x2C), event)?;
    if event == 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    let layout = g.u32(at(0x80))?;
    let (pitch, zero, one) = (g.u32(physics.wrapping_add(0x94))?, g.u32(ZERO)?, g.u32(ONE)?);
    for (offset, word) in [(0x38, pitch), (0x44, zero), (0x3C, zero), (0x40, one), (0x34, zero)] {
        g.set_u32(at(offset), word)?;
    }
    g.set_u32(at(0x48), g.u32(layout)?)?;
    g.set_u32(at(0x4C), g.u32(layout.wrapping_add(4))?)?;
    for (offset, key) in SINGLES {
        let holder = g.u32(at(0x7C))?;
        let field = field_at(cpu, g, game, FRAME, holder, key)?;
        g.set_u32(at(offset), g.u32(field)?)?;
    }
    let holder = g.u32(at(0x7C))?;
    let field = field_at(cpu, g, game, FRAME, holder, 0x07CE_76F8_BE00_66C1)?;
    g.set_u32(at(0x68), g.u16(field)? as i16 as i32 as u32)?;
    let holder = g.u32(at(0x7C))?;
    let field = field_at(cpu, g, game, FRAME, holder, 0x763D_B0A1_68A4_9E93)?;
    g.set_u32(at(0x70), g.u32(field)?)
}

/// `sub_824D6E88(this)`: `SFXObj_TrafficHorn`'s update, while `[+0x10]+0x34` is set: without a horn
/// at `+0x24`, a 0x28 event of a random kind 0..8 (`sub_82A8AF10` mod 9, [`construct_horn_event`]);
/// then while the car's state (`[[+0x1C] + 0x9C]`) is 6, an alarm at `+0x28` when there is none
/// (kind: a random low two bits, [`construct_alarm_event`]); in any other state the alarm is dropped
/// (`sub_828E2C78` on its handle `[alarm]`, `sub_828E27B0(alarm)`, `+0x28` 0).
pub(crate) fn update_traffic_horn(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u8(g.u32(at(0x10))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    if g.u32(at(0x24))? == 0 {
        let kind = mod_9(call(cpu, g, game, RANDOM, FRAME, &[])? as u32);
        let block = call(cpu, g, game, ALLOC, FRAME, &[0x28])?;
        let horn = if block as u32 == 0 {
            cpu.r[3] = 0;
            0
        } else {
            call(cpu, g, game, HORN_EVENT, FRAME, &[block, u64::from(kind)])?
        };
        g.set_u32(at(0x24), horn as u32)?;
    }
    if g.u32(g.u32(at(0x1C))?.wrapping_add(0x9C))? as i32 == 6 {
        if g.u32(at(0x28))? != 0 {
            return Ok(());
        }
        let kind = call(cpu, g, game, RANDOM, FRAME, &[])? & 3;
        let block = call(cpu, g, game, ALLOC, FRAME, &[0x28])?;
        let alarm = if block as u32 == 0 {
            cpu.r[3] = 0;
            0
        } else {
            call(cpu, g, game, ALARM_EVENT, FRAME, &[block, kind])?
        };
        return g.set_u32(at(0x28), alarm as u32);
    }
    let alarm = g.u32(at(0x28))?;
    if alarm == 0 {
        return Ok(());
    }
    let handle = g.u32(alarm)?;
    if handle != 0 {
        call(cpu, g, game, RUN_CALLBACKS, FRAME, &[u64::from(handle)])?;
    }
    call(cpu, g, game, FREE, FRAME, &[u64::from(alarm)])?;
    g.set_u32(at(0x28), 0)
}

/// `sub_824D7650(this)`: `SFXObj_TrafficSkids`' start, while `[+0x10]+0x34` is set and `+0x24` is
/// empty: a 0x30 event (`sub_828E2730`, [`construct_skid_event`]; 0 when that fails) at `+0x24`.
pub(crate) fn start_traffic_skids(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3] as u32;
    if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x34))? == 0 || g.u32(this.wrapping_add(0x24))? != 0 {
        return Ok(());
    }
    let block = call(cpu, g, game, ALLOC, FRAME, &[0x30])?;
    let skid = if block as u32 == 0 {
        cpu.r[3] = 0;
        0
    } else {
        call(cpu, g, game, SKID_EVENT, FRAME, &[block])?
    };
    g.set_u32(this.wrapping_add(0x24), skid as u32)
}

/// `sub_824D7B08(this)`: `SFXObj_TrafficWoosh`' update: while `[+0x10]+0x34` is set, the tail
/// `sub_824D7B20(this)`.
pub(crate) fn update_traffic_woosh(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    if g.u8(g.u32((this_raw as u32).wrapping_add(0x10))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    call(cpu, g, game, 0x824D_7B20, 0, &[this_raw]).map(drop)
}

/// `sub_824B28B8(this)`: `SFXCTL_TrafficCarPhysics`' reset: the owner flag ([`flag_owner`]), the six
/// vectors `+0x30..+0x80` cleared ([`clear_vectors`]); with a sink at `+0x1C`, the sinks `+0x1C`,
/// `+0x20` and `+0x24` get their virtuals 14, 15 and 16 (`+0x38`, `+0x3C`, `+0x40`) with the
/// position (`+0x30`, `+0x50`, `+0x60`), `+0x70` and `+0x80`.
pub(crate) fn reset_traffic_car_physics(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    flag_owner(g, this)?;
    clear_vectors(g, sp, this, &[0x80, 0x70, 0x60, 0x50, 0x40, 0x30])?;
    if g.u32(this.wrapping_add(0x1C))? == 0 {
        return Ok(());
    }
    push_vectors(cpu, g, game, FRAME, this_raw, &[
        (0x1C, 0x38, 0x30), (0x1C, 0x3C, 0x70), (0x1C, 0x40, 0x80),
        (0x20, 0x38, 0x50), (0x20, 0x3C, 0x70), (0x20, 0x40, 0x80),
        (0x24, 0x38, 0x60), (0x24, 0x3C, 0x70), (0x24, 0x40, 0x80),
    ])
}

/// `sub_824B2A28(this, dt)`: `SFXCTL_TrafficCarPhysics`' update. The car (`[+0x28]`, its traffic
/// `+0xC`) is found among the world's traffic records (`[world + 0x2F0A0]`, 0x20 apart, `+0xC` its
/// id, `[traffic + 0x1C]` of them) and in the world's car map (`sub_82528840` at `world + 0x22BC4`);
/// its body (virtual 10 of the map entry's `+0x14`) gives the position (`+0x30`, the old one kept at
/// `+0x40`) and the velocity (`+0x20`): the heading at `+0x70`, position ± heading at `+0x50`/`+0x60`,
/// heading × the record's speed at `+0x80`, the record's singles and flags at `+0x90..+0xA8`. The
/// speed relative to the listener (`[0x830CFDD4] + 0x30`), capped ([`speed_cap`] of the car
/// collection bound at the frame's `+0x60` by `sub_82484148`) and slewed by the field
/// 0xAB85397C_101B0752 × dt, is kept at `+0xB0` and sent as 0..0x7FFF of the cap to `[+0xC]`'s
/// virtual 2.
pub(crate) fn update_traffic_car_physics(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x110;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let dt = cpu.f[1];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let car = g.u32(at(0x28))?;
    if car == 0 {
        return Ok(());
    }
    let traffic = g.u32(car.wrapping_add(0xC))?;
    let id = g.u32(car.wrapping_add(0x40))?;
    if traffic == 0 {
        return Ok(());
    }
    let world = g.u32(WORLD)?;
    let count = g.u32(traffic.wrapping_add(0x1C))?;
    if count as i32 <= 0 {
        return Ok(());
    }
    let mut record = g.u32(world.wrapping_add(0x2_F0A0))?;
    let mut k = 0u32;
    while record == 0 || g.u32(record.wrapping_add(0xC))? != id {
        k += 1;
        record = record.wrapping_add(0x20);
        if k as i32 >= count as i32 {
            return Ok(());
        }
    }
    g.set_u32(sp + 0x50, id)?;
    let map = world.wrapping_add(0x2_2BC4);
    call(cpu, g, game, MAP_FIND, FRAME, &[u64::from(sp + 0x60), u64::from(map), u64::from(sp + 0x50)])?;
    // `sub_82528840` leaves r3 (the out pointer) as it is.
    let node = g.u32(cpu.r[3] as u32)?;
    if node == map.wrapping_add(4) {
        return Ok(());
    }
    let object = g.u32(node.wrapping_add(0x14))?;
    if object == 0 {
        return Ok(());
    }
    // r4/r5 stay as the map lookup left them.
    let getter = g.u32(g.u32(object)?.wrapping_add(0x28))?;
    let body = call(cpu, g, game, getter, FRAME, &[u64::from(object)])? as u32;
    let (minus_one, one) = (g.u32(MINUS_ONE)?, g.u32(ONE)?);
    // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let previous = vmx::lvx128(g, at(0x30))?;
        vmx::stvx128(g, at(0x40), previous)?;
        let velocity = vmx::lvx128_ps(g, body.wrapping_add(0x20))?;
        g.set_u32(sp + 0x70, minus_one)?;
        g.set_u32(sp + 0x80, one)?;
        g.set_u32(sp + 0x84, 0)?;
        g.set_u32(sp + 0x88, 0)?;
        vmx::stvx128_ps(g, at(0x70), velocity)?;
        for offset in [0x8C, 0x74, 0x78, 0x7C] {
            g.set_u32(sp + offset, 0)?;
        }
        let forward = splat_first(g, sp + 0x80)?;
        let back = splat_first(g, sp + 0x70)?;
        let heading = vmx::vmulfp(velocity, sfx3::rsqrt(vmx::vmsum3fp(velocity, velocity)));
        vmx::stvx128_ps(g, at(0x70), heading)?;
        let position = vmx::lvx128_ps(g, body.wrapping_add(0x30))?;
        vmx::stvx128_ps(g, at(0x30), position)?;
        let ahead = vmx::vmaddfp(vmx::lvx128_ps(g, at(0x70))?, forward, position);
        vmx::stvx128_ps(g, at(0x50), ahead)?;
        let behind = vmx::vmaddfp(vmx::lvx128_ps(g, at(0x70))?, back, vmx::lvx128_ps(g, at(0x30))?);
        vmx::stvx128_ps(g, at(0x60), behind)?;
        let speed = g.u32(record.wrapping_add(4))?;
        g.set_u32(sp + 0x60, speed)?;
        let heading = vmx::lvx128_ps(g, at(0x70))?;
        for offset in [0x64, 0x68, 0x6C] {
            g.set_u32(sp + offset, 0)?;
        }
        let speed = splat_first(g, sp + 0x60)?;
        vmx::stvx128_ps(g, at(0x80), vmx::vmulfp(heading, speed))?;
    }
    g.set_u32(at(0x94), g.u32(record.wrapping_add(4))?)?;
    g.set_u32(at(0x90), g.u32(record)?)?;
    g.set_u32(at(0x98), g.u32(record.wrapping_add(8))?)?;
    let flags = g.u32(record.wrapping_add(0x10))?;
    g.set_u32(at(0x9C), ((flags as i32) >> 28) as u32)?;
    let flags = g.u32(record.wrapping_add(0x10))?;
    g.set_u32(at(0xA0), (flags >> 27) & 1)?;
    g.set_u64(at(0xA8), g.u64(record.wrapping_add(0x18))?)?;
    call(cpu, g, game, BIND_CAR, FRAME, &[u64::from(sp + 0x60), 0x3213_338D_2D2C_817F])?;
    let listener = g.u32(LISTENER)?;
    // SAFETY: as above.
    unsafe {
        let relative = vmx::vsubfp(vmx::lvx128_ps(g, at(0x80))?, vmx::lvx128_ps(g, listener.wrapping_add(0x30))?);
        vmx::stvx128_ps(g, sp + 0x80, sfx3::length(vmx::vmsum3fp(relative, relative)))?;
    }
    let mut speed = fp::load_single(g, sp + 0x80)?;
    let cap = call(cpu, g, game, SPEED_CAP, FRAME, &[u64::from(sp + 0x60)])? as u32;
    if speed > fp::load_single(g, cap)? {
        let cap = call(cpu, g, game, SPEED_CAP, FRAME, &[u64::from(sp + 0x60)])? as u32;
        speed = fp::load_single(g, cap)?;
    }
    let collection = g.u32(sp + 0x60)?;
    let rate = field_at(cpu, g, game, FRAME, collection, 0xAB85_397C_101B_0752)?;
    let step = fp::mul_single(fp::load_single(g, rate)?, dt);
    let last = fp::load_single(g, at(0xB0))?;
    if !(speed > last) {
        if speed < last && fp::sub_single(last, speed) > step {
            speed = fp::sub_single(last, step);
        }
    } else if fp::sub_single(speed, last) > step {
        speed = fp::add_single(last, step);
    }
    fp::store_single(g, at(0xB0), speed)?;
    let cap = call(cpu, g, game, SPEED_CAP, FRAME, &[u64::from(sp + 0x60)])? as u32;
    let ratio = fp::div_single(speed, fp::load_single(g, cap)?);
    let level = clamp(fp::fctiwz_low_word(fp::mul_single(ratio, fp::load_single(g, TOP)?)), 0x7FFF);
    let engine = g.u32(at(0xC))?;
    if engine != 0 {
        let function = g.u32(g.u32(engine)?.wrapping_add(8))?;
        call(cpu, g, game, function, FRAME, &[u64::from(engine), 0, u64::from(level)])?;
    }
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- the dynamic object physics

/// `sub_824B6288(this)`: `SFXCTL_DynamicObjectPhysics`' reset: the owner flag ([`flag_owner`]),
/// `+0x40` and `+0x30` cleared ([`clear_vectors`]); with a sink at `+0x1C`, its virtuals 14 and 16
/// with `+0x30` and `+0x40`.
pub(crate) fn reset_dynamic_object_physics(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    flag_owner(g, this)?;
    clear_vectors(g, sp, this, &[0x40, 0x30])?;
    if g.u32(this.wrapping_add(0x1C))? == 0 {
        return Ok(());
    }
    push_vectors(cpu, g, game, FRAME, this_raw, &[(0x1C, 0x38, 0x30), (0x1C, 0x40, 0x40)])
}

/// `sub_824B5558(this)`: `SFXCTL_DynamicObjectPhysics`' update, for an owner (`+0x20`) with `+0x34`
/// set whose id (`+0x44`) is among the world's prop records (`[world + 0x2F14C]` records of 0x60
/// bytes at `[world + 0x2F148]`): the position at `+0x30` (the block at `[world + 0x2F078]` when the
/// record is held, else virtual 14 of the prop's object from the replay or the live map); the velocity at
/// `+0x40`, its length at `+0x50` and the spin (`+0x30` with x and z cleared, at `+0x60`) length at
/// `+0x70`; `+0x74` moving (above 0.2, held unless another record is held), `+0x78` 1 or 2 (moving
/// against the skater's velocity); the material collection (class 0xCCB7C06868EB1C87, the record's
/// `+0x28`) sets `+0xA5` and the keys and singles `+0x80..+0xA8`; the sound collection (the prop
/// class, `+0x80`) raises `+0x54`, held to `+0x50`; the record's `+0x40`/`+0x48`, `+0xA0`/`+0xA4`
/// (the held count against 15 / dt), `[+0x10] + 0x48`; the moving level (spin × 3.6 over the
/// collection's `+0x138`, 0..1 × 32767) to `[+0xC]`'s virtual 2; and `+0xAC`/`+0xB4`.
pub(crate) fn update_dynamic_object_physics(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x100;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let owner = g.u32(at(0x20))?;
    if owner == 0 || g.u8(owner.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    let id = g.u32(owner.wrapping_add(0x44))?;
    let world = g.u32(WORLD)?;
    let state = world.wrapping_add(0x2_F070);
    let count = g.u32(state.wrapping_add(0xDC))?;
    if count == 0 {
        return Ok(());
    }
    let records = g.u32(state.wrapping_add(0xD8))?;
    let mut k = 0u32;
    while g.u32(records.wrapping_add(k.wrapping_mul(0x60)))? != id {
        k += 1;
        if k >= count {
            return Ok(());
        }
    }
    // `add.` of the 32-bit `slwi` products: CR0 is the low word's.
    let record = k.wrapping_mul(0x60).wrapping_add(records);
    if record == 0 {
        return Ok(());
    }
    let held_by_skater = g.u8(record.wrapping_add(0x20))? != 0;
    let skater = if held_by_skater { g.u32(state.wrapping_add(8))? } else { 0 };
    if skater != 0 {
        copy_block(g, at(0x30), skater)?;
    } else {
        let replay = g.u8(0x830B_7C2B)? != 0 || g.u8(0x8308_2929)? != 0;
        g.set_u32(sp + 0x50, id)?;
        let (map, end) = if replay {
            let base = world.wrapping_add(0x3_2264);
            (base.wrapping_add(0x8724), base.wrapping_add(0x8728))
        } else {
            let base = world.wrapping_add(0x2_19D0);
            (base.wrapping_add(0x14E4), base.wrapping_add(0x14E8))
        };
        call(cpu, g, game, MAP_FIND, FRAME, &[u64::from(sp + 0x60), u64::from(map), u64::from(sp + 0x50)])?;
        // `sub_82528840` leaves r3 (the out pointer) as it is.
        let node = g.u32(cpu.r[3] as u32)?;
        if node != end {
            let object = g.u32(node.wrapping_add(0x14))?;
            if replay {
                // A counted reference taken and released again (`sub_8244D168`) around the lookup.
                g.set_u32(sp + 0x50, object)?;
                if object != 0 {
                    add_reference(g, object)?;
                }
                call(cpu, g, game, RELEASE_REF, FRAME, &[u64::from(sp + 0x50)])?;
            }
            if object != 0 {
                let getter = g.u32(g.u32(object)?.wrapping_add(0x38))?;
                let position = call(cpu, g, game, getter, FRAME, &[u64::from(object)])? as u32;
                copy_block(g, at(0x30), position)?;
            }
        }
    }
    let zero_word = g.u32(ZERO)?;
    let zero = fp::single_from_bits(zero_word);
    let speed_at = at(0x50);
    // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let velocity = vmx::lvx128_ps(g, record.wrapping_add(0x10))?;
        vmx::stvx128_ps(g, at(0x40), velocity)?;
        vmx::stvx128_ps(g, sp + 0x70, sfx3::length(vmx::vmsum3fp(velocity, velocity)))?;
        g.set_u32(speed_at, g.u32(sp + 0x70)?)?;
        let spin = vmx::lvx128(g, record.wrapping_add(0x30))?;
        vmx::stvx128(g, sp + 0x70, spin)?;
        g.set_u32(sp + 0x70, zero_word)?;
        let flat = vmx::lvx128(g, sp + 0x70)?;
        vmx::stvx128(g, sp + 0x70, flat)?;
        g.set_u32(sp + 0x78, zero_word)?;
        let upright = vmx::lvx128(g, sp + 0x70)?;
        let square = vmx::vmsum3fp(_mm_castsi128_ps(upright), _mm_castsi128_ps(upright));
        for block in [spin, flat, upright] {
            vmx::stvx128(g, at(0x60), block)?;
        }
        vmx::stvx128_ps(g, sp + 0x70, sfx3::length(square))?;
    }
    let up_word = g.u32(sp + 0x70)?;
    g.set_u32(at(0x70), up_word)?;
    let up = fp::single_from_bits(up_word);
    if g.u8(record.wrapping_add(0x20))? != 0 && up > fp::load_single(g, speed_at)? {
        g.set_u32(speed_at, up_word)?;
    }
    let fifth = fp::load_single(g, FIFTH)?;
    if g.u8(record.wrapping_add(0x20))? != 0 && fp::load_single(g, speed_at)? > fifth {
        g.set_u8(at(0x74), 1)?;
    } else if g.u8(at(0x74))? != 0 && !(fp::load_single(g, speed_at)? > fifth) {
        g.set_u8(at(0x74), 0)?;
    }
    if g.u8(at(0x74))? != 0 {
        let count = g.u32(state.wrapping_add(0xDC))?;
        if count != 0 {
            let mut entry = g.u32(state.wrapping_add(0xD8))?;
            let mut k = 0u32;
            while k < count {
                if g.u32(entry)? != id && g.u8(entry.wrapping_add(0x20))? != 0 {
                    g.set_u8(at(0x74), 0)?;
                    break;
                }
                k += 1;
                entry = entry.wrapping_add(0x60);
            }
        }
    }
    let moving = g.u8(at(0x74))?;
    g.set_u32(at(0x78), 1)?;
    if moving != 0 {
        let skater = g.u32(state.wrapping_add(8))?;
        if skater != 0 {
            // SAFETY: as above.
            unsafe {
                let along = vmx::vmsum3fp(vmx::lvx128_ps(g, at(0x40))?, vmx::lvx128_ps(g, skater.wrapping_add(0x10))?);
                vmx::stvx128_ps(g, sp + 0x70, along)?;
            }
            if fp::load_single(g, sp + 0x70)? < zero {
                g.set_u32(at(0x78), 2)?;
            }
        }
    }
    g.set_u64(at(0x80), 0)?;
    g.set_u64(at(0x88), 0)?;
    let one = g.u32(ONE)?;
    g.set_u32(at(0x98), one)?;
    g.set_u32(at(0x9C), one)?;
    let key = g.u64(record.wrapping_add(0x28))?;
    let database = g.u32(DATABASE)?;
    let class = call(cpu, g, game, CLASS_OF, FRAME, &[u64::from(database), 0xCCB7_C068_68EB_1C87])?;
    let (material, layout) = counted_collection(cpu, g, game, FRAME, class, key)?;
    g.set_u8(at(0xA5), 1)?;
    if g.u8(layout.wrapping_add(0x154))? != 0 {
        g.set_u8(at(0xA5), 0)?;
    }
    if g.u8(layout.wrapping_add(0x14C))? != 0 && g.u8(record.wrapping_add(0x4C))? != 0 {
        g.set_u8(at(0xA5), 0)?;
    }
    g.set_u8(at(0xAD), g.u8(record.wrapping_add(0x4E))?)?;
    g.set_u8(at(0xAE), g.u8(record.wrapping_add(0x4F))?)?;
    if g.u8(record.wrapping_add(0x4E))? != 0 && g.u8(record.wrapping_add(0x4F))? != 0 {
        g.set_u8(at(0xA5), 0)?;
    }
    g.set_u32(at(0xB0), g.u32(record.wrapping_add(0x50))?)?;
    if material as u32 != 0 {
        let (first, second, third, fourth) =
            if g.u8(at(0xA5))? != 0 { (0xC0, 0x48, 0x114, 0xFC) } else { (0x90, 0x78, 0x10C, 0x108) };
        g.set_u64(at(0x80), g.u64(layout.wrapping_add(first))?)?;
        g.set_u64(at(0x88), g.u64(layout.wrapping_add(second))?)?;
        g.set_u32(at(0x98), g.u32(layout.wrapping_add(third))?)?;
        g.set_u32(at(0x9C), g.u32(layout.wrapping_add(fourth))?)?;
        g.set_u32(at(0xA8), g.u32(layout.wrapping_add(0xF8))?)?;
    }
    let key = g.u64(at(0x80))?;
    let database = g.u32(DATABASE)?;
    let class = call(cpu, g, game, CLASS_OF, FRAME, &[u64::from(database), PROP_CLASS])?;
    let (sound, sound_layout) = counted_collection(cpu, g, game, FRAME, class, key)?;
    let mut raised = false;
    if sound as u32 != 0 {
        let speed = fp::load_single(g, speed_at)?;
        let peak = fp::load_single(g, at(0x54))?;
        if speed > peak {
            let rise = fp::load_single(g, sound_layout.wrapping_add(0x130))?;
            fp::store_single(g, at(0x54), fp::add_single(rise, peak))?;
            raised = true;
        }
    }
    if !raised {
        g.set_u32(at(0x54), g.u32(speed_at)?)?;
    }
    let peak = fp::load_single(g, at(0x54))?;
    let speed = fp::load_single(g, speed_at)?;
    fp::store_single(g, at(0x54), held(peak, zero, speed))?;
    g.set_u32(at(0x90), g.u32(record.wrapping_add(0x40))?)?;
    g.set_u32(at(0x94), g.u32(record.wrapping_add(0x48))?)?;
    if g.u8(record.wrapping_add(0x44))? != 0 {
        g.set_u8(at(0xA4), 1)?;
        g.set_u32(at(0xA0), 0)?;
    } else {
        let frames = g.u32(at(0xA0))?.wrapping_add(1);
        g.set_u32(at(0xA0), frames)?;
        let mut step = fp::load_single(g, state)?;
        if step < fp::load_double(g, MIN_STEP)? {
            step = fp::load_single(g, TENTH)?;
        }
        let limit = fp::fctiwz_low_word(fp::div_single(fp::load_single(g, FIFTEEN)?, step));
        if !((frames as i32) < (limit as i32)) {
            g.set_u8(at(0xA4), 0)?;
        }
    }
    let body = g.u32(at(0x10))?;
    if body != 0 {
        let value = if g.u8(record.wrapping_add(0x20))? != 0 { g.u64(at(0x80))? } else { 0 };
        g.set_u64(body.wrapping_add(0x48), value)?;
    }
    let mut level = 0u32;
    if g.u8(at(0x74))? != 0 {
        let database = g.u32(DATABASE)?;
        let key = g.u64(at(0x80))?;
        let class = call(cpu, g, game, CLASS_OF, FRAME, &[u64::from(database), PROP_CLASS])?;
        let mut collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, COLLECTION_OF, FRAME, &[class, key])? };
        // The counted reference {collection, layout, 0, unbound} the original builds at `+0x60`.
        let reference = sp + 0x60;
        g.set_u32(reference + 8, 0)?;
        g.set_u32(reference + 0xC, 0)?;
        g.set_u32(reference, collection as u32)?;
        let mut layout = 0;
        if collection as u32 != 0 {
            if g.u32((collection as u32).wrapping_add(0x28))? == 0 {
                g.set_u32(reference + 0xC, 1)?;
            }
            layout = g.u32((collection as u32).wrapping_add(0x24))?;
            g.set_u32(reference + 4, layout)?;
            add_reference(g, collection as u32)?;
        }
        if layout == 0 {
            layout = NO_FIELD;
            g.set_u32(reference + 4, NO_FIELD)?;
        }
        if collection as u32 == 0 {
            call(cpu, g, game, DEFAULT_PROP, FRAME, &[u64::from(reference)])?;
            layout = g.u32(reference + 4)?;
            collection = u64::from(g.u32(reference)?);
        }
        let spin = fp::mul_single(fp::load_single(g, at(0x70))?, fp::load_single(g, KMH)?);
        let ratio = fp::div_single(spin, fp::load_single(g, layout.wrapping_add(0x138))?);
        let one = fp::load_single(g, ONE)?;
        level = fp::fctiwz_low_word(fp::mul_single(held(ratio, zero, one), fp::load_single(g, TOP)?));
        if collection as u32 != 0 {
            call(cpu, g, game, RELEASE, FRAME, &[collection])?;
        }
    }
    let engine = g.u32(at(0xC))?;
    if engine != 0 {
        let function = g.u32(g.u32(engine)?.wrapping_add(8))?;
        call(cpu, g, game, function, FRAME, &[u64::from(engine), 0, u64::from(clamp(level, 0x7FFF))])?;
    }
    g.set_u8(at(0xAC), g.u8(record.wrapping_add(0x4D))?)?;
    g.set_u8(at(0xB4), g.u8(record.wrapping_add(0x54))?)?;
    if sound as u32 != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[sound])?;
    }
    if material as u32 != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[material])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- SFXObj_Dynamic

/// `sub_824E38B8(this)`: the prop's sound key: `[[+0x1C] + 0x80]` while the physics object is not
/// active ([`ACTIVE`]), else `[[+0x1C] + 0x88]` while it still is (asked again), else 0; all 64 bits.
pub(crate) fn prop_sound_key(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this = cpu.r[3] as u32;
    let physics = g.u32(this.wrapping_add(0x1C))?;
    let key = g.u64(physics.wrapping_add(0x80))?;
    if call(cpu, g, game, ACTIVE, FRAME, &[u64::from(physics)])? as u8 == 0 {
        cpu.r[3] = key;
        return Ok(());
    }
    let physics = g.u32(this.wrapping_add(0x1C))?;
    cpu.r[3] = if call(cpu, g, game, ACTIVE, FRAME, &[u64::from(physics)])? as u8 == 0 {
        0
    } else {
        g.u64(physics.wrapping_add(0x88))?
    };
    Ok(())
}

/// `sub_824E3930(this)`: the prop's impact attributes, when the physics object has a key
/// (`[[+0x1C] + 0x80]`): its collection bound at the frame's `+0x50` (`sub_824B52A0`, else
/// [`bind_default_prop`]); from the layout `+0x40`, `+0x44`, the counted `+0x108` key, `+0x118` and
/// `+0x11C..+0x124`; from the fields `+0x128..+0x134`; both collections released.
pub(crate) fn load_prop_impact_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let key = g.u64(g.u32(at(0x1C))?.wrapping_add(0x80))?;
    if key == 0 {
        return Ok(());
    }
    let reference = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    call(cpu, g, game, BIND_PROP, FRAME, &[u64::from(reference), key])?;
    let mut collection = g.u32(reference)?;
    if collection == 0 {
        call(cpu, g, game, DEFAULT_PROP, FRAME, &[u64::from(reference)])?;
        collection = g.u32(reference)?;
    }
    let layout = g.u32(reference + 4)?;
    g.set_u32(at(0x40), g.u32(layout.wrapping_add(0x168))?)?;
    g.set_u32(at(0x44), g.u32(layout.wrapping_add(0xA0))?)?;
    let shared = g.u32(layout.wrapping_add(0x10))?;
    let sound = g.u64(layout.wrapping_add(8))?;
    if shared != 0 {
        add_reference(g, shared)?;
    }
    g.set_u64(at(0x108), sound)?;
    g.set_u8(at(0x118), g.u8(layout.wrapping_add(0xAC))?)?;
    g.set_u32(at(0x11C), g.u32(layout.wrapping_add(0x128))?)?;
    g.set_u32(at(0x120), g.u32(layout.wrapping_add(0x12C))?)?;
    g.set_u32(at(0x124), g.u32(layout.wrapping_add(0x164))?)?;
    let field = field_at(cpu, g, game, FRAME, collection, 0x35BC_26C2_16FB_CC33)?;
    g.set_u8(at(0x128), g.u8(field)?)?;
    let field = field_at(cpu, g, game, FRAME, collection, 0xD34C_61EB_3A1B_8335)?;
    g.set_u32(at(0x12C), g.u32(field)?)?;
    let field = field_at(cpu, g, game, FRAME, collection, 0x6A1E_46E0_4CF2_6CBB)?;
    g.set_u8(at(0x130), g.u8(field)?)?;
    let field = field_at(cpu, g, game, FRAME, collection, 0x7B05_C20A_7DB5_D09C)?;
    g.set_u32(at(0x134), g.u32(field)?)?;
    if shared != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(shared)])?;
    }
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// `sub_824E3B08(this, x)` (a leaf): `x` scaled by the prop's speed: with `+0x128`, by `|v| / [+0x12C]`
/// (`v` the physics object's `+0x40` velocity, the original's length through its red zone) while
/// `|v|` is below it and it is above 0.0; with `+0x130`, by `(l - min(s, l)) / l` for `l = [+0x134]`
/// above 0.0 and `s` the physics object's `+0x70`. Returns f1.
pub(crate) fn impact_speed_scale(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let this = cpu.r[3] as u32;
    let mut x = cpu.f[1];
    let zero = fp::load_single(g, ZERO)?;
    if g.u8(this.wrapping_add(0x128))? != 0 {
        let physics = g.u32(this.wrapping_add(0x1C))?;
        let full = fp::load_single(g, this.wrapping_add(0x12C))?;
        let red = (cpu.r[1] as u32).wrapping_sub(0x10);
        // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
        unsafe {
            let velocity = vmx::lvx128_ps(g, physics.wrapping_add(0x40))?;
            vmx::stvx128_ps(g, red, sfx3::length(vmx::vmsum3fp(velocity, velocity)))?;
        }
        let speed = fp::load_single(g, red)?;
        if speed < full && full > zero {
            x = fp::mul_single(fp::div_single(speed, full), x);
        }
    }
    if g.u8(this.wrapping_add(0x130))? == 0 {
        cpu.f[1] = x;
        return Ok(());
    }
    let physics = g.u32(this.wrapping_add(0x1C))?;
    let limit = fp::load_single(g, this.wrapping_add(0x134))?;
    let mut spin = fp::load_single(g, physics.wrapping_add(0x70))?;
    if spin > limit {
        spin = limit;
    }
    if limit > zero {
        x = fp::mul_single(fp::div_single(fp::sub_single(limit, spin), limit), x);
    }
    cpu.f[1] = x;
    Ok(())
}

/// `sub_824E3160(this)`: the prop's attributes: the collection of its sound key ([`prop_sound_key`])
/// bound at the frame's `+0x50` (`sub_824B52A0`, else [`bind_default_prop`]); 25 words of the layout
/// to `+0x38..+0xA0` ([`PROP_WORDS`]), 22 fields to `+0xA4..+0xF8` ([`PROP_FIELDS`]); then the impact
/// attributes ([`load_prop_impact_attributes`]) and the collection released.
pub(crate) fn load_prop_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let key = call(cpu, g, game, PROP_KEY, FRAME, &[this_raw])?;
    let reference = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    call(cpu, g, game, BIND_PROP, FRAME, &[u64::from(reference), key])?;
    let mut collection = g.u32(reference)?;
    if collection == 0 {
        call(cpu, g, game, DEFAULT_PROP, FRAME, &[u64::from(reference)])?;
        collection = g.u32(reference)?;
    }
    let layout = g.u32(reference + 4)?;
    for (offset, from) in PROP_WORDS {
        g.set_u32(this.wrapping_add(offset), g.u32(layout.wrapping_add(from))?)?;
    }
    for (k, key) in (0u32..).zip(PROP_FIELDS) {
        let field = field_at(cpu, g, game, FRAME, collection, key)?;
        g.set_u32(this.wrapping_add(0xA4 + 4 * k), g.u32(field)?)?;
    }
    call(cpu, g, game, IMPACT_ATTRIBUTES, FRAME, &[this_raw])?;
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// [`load_prop_attributes`]' layout words: (offset in the prop, offset in the layout), in order.
const PROP_WORDS: [(u32, u32); 25] = [
    (0x38, 0x134), (0x3C, 0x13C), (0x48, 0xB0), (0x4C, 0x9C), (0x50, 0x98), (0x54, 0x94), (0x58, 0x90), (0x5C, 0x7C),
    (0x60, 0x78), (0x64, 0x80), (0x68, 0x8C), (0x6C, 0x84), (0x70, 0x88), (0x74, 0x154), (0x78, 0x14C), (0x7C, 0x150),
    (0x80, 0x148), (0x84, 0x140), (0x88, 0x144), (0x8C, 0x160), (0x90, 0x158), (0x94, 0x15C), (0x98, 0x70), (0x9C, 0x6C),
    (0xA0, 0x74),
];
/// ... and its field keys, for `+0xA4` on.
const PROP_FIELDS: [u64; 22] = [
    0xC6A2_B85A_C87A_6E6E, 0x4006_C735_1138_4DD9, 0xD2B6_8F51_8948_B6B1, 0x47B1_51FB_093E_8B63, 0x15CD_D8F9_9FD5_143D,
    0x775A_C9A0_44EB_A15B, 0x2243_9C1E_29DF_5306, 0x8F3F_4E34_9A86_F668, 0x5D25_98EF_B05C_9903, 0xA4B1_ACF5_9F9A_6AD2,
    0x0B09_639B_E4E2_6AE8, 0xA67D_B8DB_2548_82DE, 0xFB37_ABA8_5116_510F, 0x4650_9B25_419F_00F8, 0xFB7A_C542_0272_7AD1,
    0xC639_D3F0_C4DA_2BD9, 0x905A_6733_BA0A_6992, 0x2054_0FCA_23FA_5469, 0xB0D7_0899_984B_85F5, 0x4355_DF82_D13F_308A,
    0x1F61_9170_2E09_72F6, 0x8F71_44D1_30C2_C523,
];

/// `sub_82497088(index, low_out, high_out, 1)` with `x` in f1, or 3 for an index at or past 0x8F
/// (signed low word).
#[allow(clippy::too_many_arguments)]
fn band(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, index: u64, low: u32, high: u32, x: f64) -> Result<u64> {
    if index as u32 as i32 >= 0x8F {
        return Ok(3);
    }
    cpu.r[5] = u64::from(low);
    cpu.r[6] = u64::from(high);
    cpu.r[7] = 1;
    cpu.f[1] = x;
    call(cpu, g, game, ENTRY_BAND, frame, &[index])
}

/// `sub_82496C58([0x830CFDC4] + 0x1D0, index, other, band, .., .., .., 1)` with f1/f2 the singles at
/// `low`/`high` and f3 `x` (r7..r9 as they are; it reads none of them).
#[allow(clippy::too_many_arguments)]
fn entry_level(
    cpu: &mut Cpu,
    g: &mut Guest,
    game: &mut Game,
    frame: u32,
    (index, other, band): (u64, u64, u64),
    low: u32,
    high: u32,
    x: f64,
) -> Result<u64> {
    let root = g.u32(ROOT)?;
    cpu.r[10] = 1;
    cpu.f[2] = fp::load_single(g, high)?;
    cpu.f[1] = fp::load_single(g, low)?;
    cpu.f[3] = x;
    call(cpu, g, game, ENTRY_LEVEL, frame, &[u64::from(root).wrapping_add(0x1D0), index, other, band])
}

/// `sub_82486EF0([0x830CFDC4], a, b, c, d, block, e, f)` with the flag bytes it reads from the
/// frame (`+0x57` 0, `+0x5F` 1, `+0x67` 0) and the 16 bytes at `block` copied from `[this + 0x1C] +
/// 0x30`.
#[allow(clippy::too_many_arguments)]
fn queue_collision(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, sp: u32, this: u32, block: u32, [a, b, c, d, e, f]: [u64; 6]) -> Result<()> {
    let physics = g.u32(this.wrapping_add(0x1C))?;
    let root = g.u32(ROOT)?;
    g.set_u8(sp + 0x67, 0)?;
    g.set_u8(sp + 0x5F, 1)?;
    copy_block(g, block, physics.wrapping_add(0x30))?;
    g.set_u8(sp + 0x57, 0)?;
    call(cpu, g, game, QUEUE_COLLISION, frame, &[u64::from(root), a, b, c, d, u64::from(block), e, f]).map(drop)
}

/// `sub_824E3BE0(this)`: the prop's impacts. A new sound key reloads the impact attributes
/// ([`load_prop_impact_attributes`], key kept at `+0x140`); while the wait `+0xFC` is above 0 it
/// counts down. Otherwise an impact level ([`impact_speed_scale`] of the physics object's `+0x90`)
/// above `+0x11C` gives a strength (above `+0x11C` over `+0x120 - +0x11C`, held to 0..5): the bands
/// and levels of the prop's surface `+0x40` and the other surface (`[[+0x1C] + 0x94]`, 0x8F without
/// `+0x118`) queue a collision and, for a band of 2, a second one scaled by each entry's level; the
/// wait restarts from `+0x124`. With a second surface `+0x44` and the speed (× 3.6) above 0.1, a third.
pub(crate) fn prop_impacts(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x120;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let seen = g.u64(at(0x140))?;
    let key = g.u64(g.u32(at(0x1C))?.wrapping_add(0x80))?;
    if key != seen {
        call(cpu, g, game, IMPACT_ATTRIBUTES, FRAME, &[this_raw])?;
        g.set_u64(at(0x140), key)?;
    }
    let wait = g.u32(at(0xFC))?;
    if wait as i32 > 0 {
        return g.set_u32(at(0xFC), wait.wrapping_sub(1));
    }
    let physics = g.u32(at(0x1C))?;
    cpu.f[1] = fp::load_single(g, physics.wrapping_add(0x90))?;
    call(cpu, g, game, IMPACT_SCALE, FRAME, &[this_raw])?;
    let level = cpu.f[1];
    let floor = fp::load_single(g, at(0x11C))?;
    if !(level > floor) {
        return Ok(());
    }
    let own = g.u8(at(0x118))?;
    let surface = g.u32(physics.wrapping_add(0x94))?;
    let other = u64::from(if own == 0 { 0x8F } else { surface });
    let ceiling = fp::load_single(g, at(0x120))?;
    let zero = fp::load_single(g, ZERO)?;
    let strength = held(
        fp::div_single(fp::sub_single(level, floor), fp::sub_single(ceiling, floor)),
        zero,
        fp::load_single(g, FIVE)?,
    );
    fp::store_single(g, sp + 0x74, zero)?;
    fp::store_single(g, sp + 0x70, zero)?;
    let first = u64::from(g.u32(at(0x40))?);
    let first_band = band(cpu, g, game, FRAME, first, sp + 0x74, sp + 0x70, strength)?;
    fp::store_single(g, sp + 0x80, zero)?;
    fp::store_single(g, sp + 0x78, zero)?;
    let other_band = band(cpu, g, game, FRAME, other, sp + 0x80, sp + 0x78, strength)?;
    let first = u64::from(g.u32(at(0x40))?);
    let first_level = if (first as u32 as i32) < 0x8F {
        entry_level(cpu, g, game, FRAME, (first, other, first_band), sp + 0x74, sp + 0x70, strength)?
    } else {
        0
    };
    let first = u64::from(g.u32(at(0x40))?);
    let other_level = if (other as u32 as i32) < 0x8F {
        entry_level(cpu, g, game, FRAME, (other, first, other_band), sp + 0x80, sp + 0x78, strength)?
    } else {
        0
    };
    if first_band as u32 as i32 == 3 && other_band as u32 as i32 == 3 {
        return Ok(());
    }
    let first = u64::from(g.u32(at(0x40))?);
    queue_collision(cpu, g, game, FRAME, sp, this, sp + 0x80, [first, other, first_band, other_band, first_level, other_level])?;
    g.set_u32(at(0xFC), g.u32(at(0x124))?)?;
    let kind = |band: u64| if band as u32 as i32 == 2 { 1 } else { 3 };
    let (first_kind, other_kind) = (kind(first_band), kind(other_band));
    if first_kind != 3 || other_kind != 3 {
        let first = u64::from(g.u32(at(0x40))?);
        call(cpu, g, game, ENTRY_SCALE, FRAME, &[first, 1])?;
        let first_amount = fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::word_to_single(first_level as u32)));
        call(cpu, g, game, ENTRY_SCALE, FRAME, &[other, 1])?;
        let other_amount = fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::word_to_single(other_level as u32)));
        let first = u64::from(g.u32(at(0x40))?);
        let args = [first, other, first_kind, other_kind, u64::from(first_amount), u64::from(other_amount)];
        queue_collision(cpu, g, game, FRAME, sp, this, sp + 0x90, args)?;
    }
    let second = g.u32(at(0x44))?;
    if second as i32 == 0x8F {
        return Ok(());
    }
    let speed = fp::load_single(g, g.u32(at(0x1C))?.wrapping_add(0x50))?;
    let tenth = fp::load_single(g, TENTH)?;
    if !(fp::mul_single(speed, fp::load_single(g, KMH)?) > tenth) {
        return Ok(());
    }
    let second_band = band(cpu, g, game, FRAME, u64::from(second), sp + 0x74, sp + 0x70, strength)?;
    let second = u64::from(g.u32(at(0x44))?);
    let second_level = if (second as u32 as i32) < 0x8F {
        entry_level(cpu, g, game, FRAME, (second, other, second_band), sp + 0x74, sp + 0x70, strength)?
    } else {
        0
    };
    if second_band as u32 as i32 == 3 {
        return Ok(());
    }
    let second = u64::from(g.u32(at(0x44))?);
    queue_collision(cpu, g, game, FRAME, sp, this, sp + 0x90, [second, 0x8F, second_band, 0, second_level, 0])
}

/// `sub_824E3FA0(this)`: the prop's whoosh, for a whoosh key `+0x108` with a collection (bound at the
/// frame's `+0x50` by `sub_824C4E90`) whose gate ([`whoosh_gate`]) is above 0.0 and a skater
/// (`[world + 0x2F078]`): [`whoosh_check`]; the collection is released.
pub(crate) fn prop_whoosh(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this = cpu.r[3] as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let key = g.u64(this.wrapping_add(0x108))?;
    if key == 0 {
        return Ok(());
    }
    call(cpu, g, game, BIND_WHOOSH, FRAME, &[u64::from(sp + 0x50), key])?;
    let collection = g.u32(sp + 0x50)?;
    if collection == 0 {
        return Ok(());
    }
    let gate = call(cpu, g, game, WHOOSH_GATE, FRAME, &[u64::from(sp + 0x50)])? as u32;
    if fp::load_single(g, gate)? > fp::load_single(g, ZERO)? {
        let skater = g.u32(g.u32(WORLD)?.wrapping_add(0x2_F078))?;
        if skater != 0 {
            whoosh_check(cpu, g, game, FRAME, this, sp, skater)?;
        }
    }
    call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)]).map(drop)
}

/// [`prop_whoosh`]'s test: the skater's distance (`+0x20` to the physics object's `+0x40`) at the
/// frame's `+0x70` and the listener's (to its `+0x30`) at `+0x60`. While near (`+0x100`) the flag
/// stays while the listener is inside the radius (the collection's first single); outside it, a
/// skater at or past the field 0x79B8671F_26F9A0DD[2] (`sub_824C4EF8`) queues a whoosh
/// (`sub_82488050(root, key, the position block)`, the distance in f1) and sets the flag.
fn whoosh_check(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this: u32, sp: u32, skater: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let physics = g.u32(at(0x1C))?;
    let radius_at = g.u32(sp + 0x54)?;
    let near = g.u8(at(0x100))?;
    let listener = g.u32(LISTENER)?;
    // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let to_skater = vmx::vsubfp(vmx::lvx128_ps(g, skater.wrapping_add(0x20))?, vmx::lvx128_ps(g, physics.wrapping_add(0x40))?);
        let to_listener = vmx::vsubfp(vmx::lvx128_ps(g, listener)?, vmx::lvx128_ps(g, physics.wrapping_add(0x30))?);
        vmx::stvx128_ps(g, sp + 0x70, sfx3::length(vmx::vmsum3fp(to_skater, to_skater)))?;
        vmx::stvx128_ps(g, sp + 0x60, sfx3::length(vmx::vmsum3fp(to_listener, to_listener)))?;
    }
    let radius = fp::load_single(g, radius_at)?;
    let heard = fp::load_single(g, sp + 0x60)?;
    if near != 0 {
        return g.set_u8(at(0x100), u8::from(heard < radius));
    }
    if heard > radius {
        return Ok(());
    }
    let limit = call(cpu, g, game, WHOOSH_FIELD, frame, &[u64::from(sp + 0x50), 2])? as u32;
    let limit = fp::load_single(g, limit)?;
    let reach = fp::load_single(g, sp + 0x70)?;
    if reach < limit || g.u8(at(0x100))? != 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    let key = g.u64(at(0x108))?;
    copy_block(g, sp + 0x70, physics.wrapping_add(0x30))?;
    let root = g.u32(ROOT)?;
    cpu.f[1] = reach;
    if call(cpu, g, game, QUEUE_WHOOSH, frame, &[u64::from(root), key, u64::from(sp + 0x70)])? as u8 != 0 {
        g.set_u8(at(0x100), 1)?;
    }
    Ok(())
}

/// `sub_824E4190(this)`: the prop's state event, once (`+0x34`) while the skater's `+0x94` bit 5 is
/// set (else `+0x34` 0) and the physics object's `+0xAC` is: state (`+0xA8`) 4 posts 0x205F and sends
/// 0x606A; any state but 5 posts 0x2060 and sends 0x606B with the mask `1 << state`
/// ([`post_record`], `sub_82481D80` and `sub_824AA858([0x830CFDDC], id, the frame's +0x100)`).
pub(crate) fn post_prop_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x1B0;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let skater = g.u32(g.u32(WORLD)?.wrapping_add(0x2_F078))?;
    if skater == 0 || (g.u32(skater.wrapping_add(0x94))? >> 5) & 1 == 0 {
        return g.set_u8(at(0x34), 0);
    }
    if g.u8(at(0x34))? != 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    if g.u8(physics.wrapping_add(0xAC))? == 0 {
        return Ok(());
    }
    let state = g.u32(physics.wrapping_add(0xA8))?;
    if state as i32 == 4 {
        post_record(cpu, g, game, FRAME, sp, 0x205F, 0)?;
        call(cpu, g, game, CLEAR_MESSAGE, FRAME, &[u64::from(sp + 0x100)])?;
        let messages = g.u32(MESSAGES)?;
        call(cpu, g, game, SEND, FRAME, &[u64::from(messages), 0x606A, u64::from(sp + 0x100)])?;
    } else if state as i32 != 5 {
        let mask = state_mask(state);
        post_record(cpu, g, game, FRAME, sp, 0x2060, mask)?;
        call(cpu, g, game, CLEAR_MESSAGE, FRAME, &[u64::from(sp + 0x100)])?;
        g.set_u32(sp + 0x140, mask)?;
        let messages = g.u32(MESSAGES)?;
        call(cpu, g, game, SEND, FRAME, &[u64::from(messages), 0x606B, u64::from(sp + 0x100)])?;
    }
    g.set_u8(at(0x34), 1)
}

/// `sub_824E43A8(this)`: the prop's splice sound, once (`+0x13C`) while the physics object's `+0xB4`
/// is set (else `+0x13C` 0): an old sound at `+0x138` is destroyed (virtual 0 with 1); with the speed
/// `+0x50` above 0.25 and a collection for its key (bound at the frame's `+0x50` by `sub_824B52A0`),
/// a 0x10-byte sound (`sub_8298C8F0`, `sub_82497F48(block, 0, field 0x6F1AE5DE_C589EA00,
/// [[[0x830CFDBC] + 0x2C]])`, 0 when the allocation fails) at `+0x138`.
pub(crate) fn prop_splice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    if g.u8(g.u32(at(0x1C))?.wrapping_add(0xB4))? == 0 {
        return g.set_u8(at(0x13C), 0);
    }
    if g.u8(at(0x13C))? != 0 {
        return g.set_u8(at(0x13C), 1);
    }
    let old = g.u32(at(0x138))?;
    if old != 0 {
        let destroy = g.u32(g.u32(old)?)?;
        call(cpu, g, game, destroy, FRAME, &[u64::from(old), 1])?;
        g.set_u32(at(0x138), 0)?;
    }
    let physics = g.u32(at(0x1C))?;
    if !(fp::load_single(g, physics.wrapping_add(0x50))? > fp::load_single(g, QUARTER)?) {
        return g.set_u8(at(0x13C), 1);
    }
    let key = g.u64(physics.wrapping_add(0x80))?;
    call(cpu, g, game, BIND_PROP, FRAME, &[u64::from(sp + 0x50), key])?;
    let collection = g.u32(sp + 0x50)?;
    if collection == 0 {
        return g.set_u8(at(0x13C), 1);
    }
    let field = field_at(cpu, g, game, FRAME, collection, 0x6F1A_E5DE_C589_EA00)?;
    let value = g.u32(field)?;
    let owner = g.u32(g.u32(g.u32(FILES)?.wrapping_add(0x2C))?)?;
    let block = call(cpu, g, game, ALLOC_CURRENT, FRAME, &[0x10])?;
    let sound = if block as u32 == 0 {
        0
    } else {
        call(cpu, g, game, SPLICE_SOUND, FRAME, &[block, 0, u64::from(value), u64::from(owner)])? as u32
    };
    g.set_u32(at(0x138), sound)?;
    call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    g.set_u8(at(0x13C), 1)
}

/// `sub_824E2A00(this)`: the prop's rolling loop: with a speed (`sub_824E3810`) above 0, a 0x8C event
/// (`sub_828E2730`, [`construct_prop_event`] with the speed, `+0x3C`, `+0x4C..+0x5C` and the 17 words
/// `+0x60..+0xA0` as stack arguments at the frame's `+0x54 + 8k`) at `+0x2C`, 0 when the allocation
/// fails.
pub(crate) fn start_prop_loop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x150;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let speed = call(cpu, g, game, SPEED_PERMILLE, FRAME, &[this_raw])?;
    if speed as i32 <= 0 {
        return Ok(());
    }
    let block = call(cpu, g, game, ALLOC, FRAME, &[0x8C])?;
    if block as u32 == 0 {
        cpu.r[3] = 0;
        return g.set_u32(this.wrapping_add(0x2C), 0);
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 0..17 {
        let word = g.u32(this.wrapping_add(0x60 + 4 * k))?;
        g.set_u32(sp + 0x54 + 8 * k, word)?;
    }
    let mut args = [block, speed, 0, 0, 0, 0, 0, 0];
    for (k, offset) in [0x3C, 0x4C, 0x50, 0x54, 0x58, 0x5C].into_iter().enumerate() {
        args[k + 2] = u64::from(g.u32(this.wrapping_add(offset))?);
    }
    let event = call(cpu, g, game, PROP_EVENT, FRAME, &args)?;
    g.set_u32(this.wrapping_add(0x2C), event as u32)
}

/// `sub_824E2748(this)`: `SFXObj_Dynamic`'s reset: the owner flag ([`flag_owner`]), `+0x100` 0,
/// `+0x13C` 1, `+0x110`/`+0x140` 0, `+0x28` the owner's id (`[[+0x24] + 0x44]`), then the tail
/// [`load_prop_attributes`].
pub(crate) fn reset_dynamic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    flag_owner(g, this)?;
    let id = g.u32(g.u32(at(0x24))?.wrapping_add(0x44))?;
    g.set_u8(at(0x100), 0)?;
    g.set_u8(at(0x13C), 1)?;
    g.set_u64(at(0x110), 0)?;
    g.set_u64(at(0x140), 0)?;
    g.set_u32(at(0x28), id)?;
    call(cpu, g, game, PROP_ATTRIBUTES, 0, &[this_raw]).map(drop)
}

/// `sub_824E2790(this)`: `SFXObj_Dynamic`'s update, while `[+0x24]+0x34` is set. Above 0.2 speed
/// with the same nonzero sound key as last time (`+0x110`) and the physics object rolling (`+0xA4`),
/// a silent prop (no `+0x2C`/`+0x30`) reloads its attributes ([`load_prop_attributes`]) and starts its
/// loop (`sub_824E2A00`, or `sub_824E2D90` without `+0xA5`); otherwise a sounding one stops
/// (`sub_824E28D0`). Then the impacts, whoosh, splice sound and state event.
pub(crate) fn update_dynamic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u8(g.u32(at(0x24))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    let fifth = fp::load_single(g, FIFTH)?;
    let start = if fp::load_single(g, physics.wrapping_add(0x50))? > fifth {
        let key = call(cpu, g, game, PROP_KEY, FRAME, &[this_raw])?;
        let same = key == g.u64(at(0x110))?;
        g.set_u64(at(0x110), key)?;
        let rolling = g.u8(physics.wrapping_add(0xA4))? != 0;
        same && key != 0 && rolling
    } else {
        false
    };
    if start {
        if !either(g, this, 0x2C, 0x30)? {
            call(cpu, g, game, PROP_ATTRIBUTES, FRAME, &[this_raw])?;
            let target = if g.u8(g.u32(at(0x1C))?.wrapping_add(0xA5))? != 0 { 0x824E_2A00 } else { 0x824E_2D90 };
            call(cpu, g, game, target, FRAME, &[this_raw])?;
        }
    } else if either(g, this, 0x2C, 0x30)? {
        call(cpu, g, game, 0x824E_28D0, FRAME, &[this_raw])?;
    }
    for step in [0x824E_3BE0, 0x824E_3FA0, 0x824E_43A8, 0x824E_4190] {
        call(cpu, g, game, step, FRAME, &[this_raw])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- the skate prop

/// `sub_824E6B88(this, owner)`: the skate prop's bank settings from the collection
/// `sub_82B69B08(0x74F2B4132A1D39EA, [[owner + 4] + 0x20])` (referenced at the frame's `+0x50` by
/// `sub_82B6CC78`; `[[owner + 4] + 0x28]` counted while it is used): its name after `data\audio/` at
/// `+0x99` (`sub_82F4DD20`) and its settings at `+0xDC..+0x10C` (two words made singles, the two
/// ranges kept at least one wide); without a collection, the defaults.
pub(crate) fn load_bank_settings(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this_raw, owner) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let record = g.u32(owner.wrapping_add(4))?;
    let shared = g.u32(record.wrapping_add(0x28))?;
    let key = g.u64(record.wrapping_add(0x20))?;
    if shared != 0 {
        add_reference(g, shared)?;
    }
    let found = call(cpu, g, game, COLLECTION, FRAME, &[0x74F2_B413_2A1D_39EA, key])?;
    call(cpu, g, game, INSTANCE_REF, FRAME, &[u64::from(sp + 0x50), found])?;
    let layout = match g.u32(sp + 0x54)? {
        0 => NO_FIELD,
        layout => layout,
    };
    let collection = g.u32(sp + 0x50)?;
    if collection == 0 {
        let (one, ten) = (g.u32(ONE)?, g.u32(TEN)?);
        g.set_u8(at(0x99), 0)?;
        for (offset, word) in [
            (0xE0, one), (0xDC, u32::MAX), (0xE4, one), (0xEC, 0), (0xE8, ten), (0xF0, 1000), (0xF4, 0), (0xF8, 1000),
            (0xFC, 100), (0x100, 0x7FFF), (0x104, 0x7FFF), (0x108, 0), (0x10C, 0),
        ] {
            g.set_u32(at(offset), word)?;
        }
    } else {
        let name = g.u32(layout)?;
        let args = [this_raw.wrapping_add(0x99), 0xFFFF_FFFF_8224_A67C, 0xFFFF_FFFF_8224_A670, u64::from(name)];
        call(cpu, g, game, SPRINTF, FRAME, &args)?;
        g.set_u32(at(0xDC), g.u32(layout.wrapping_add(0x18))?)?;
        fp::store_single(g, at(0xE0), fp::word_to_single(g.u32(layout.wrapping_add(0xC))?))?;
        fp::store_single(g, at(0xE4), fp::word_to_single(g.u32(layout.wrapping_add(0x20))?))?;
        g.set_u32(at(0xE8), g.u32(layout.wrapping_add(0x34))?)?;
        for (low_at, high_at, low_from, high_from) in [(0xEC, 0xF0, 0x24, 0x2C), (0xF4, 0xF8, 0x28, 0x30)] {
            let low = g.u32(layout.wrapping_add(low_from))?;
            g.set_u32(at(low_at), low)?;
            let high = g.u32(layout.wrapping_add(high_from))?;
            g.set_u32(at(high_at), high)?;
            if !(high as i32 > low as i32) {
                g.set_u32(at(high_at), low.wrapping_add(1))?;
            }
        }
        for (offset, from) in [(0xFC, 0x1C), (0x100, 4), (0x104, 8), (0x108, 0x10), (0x10C, 0x14)] {
            g.set_u32(at(offset), g.u32(layout.wrapping_add(from))?)?;
        }
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    if shared != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(shared)])?;
    }
    Ok(())
}

/// `sub_824E7250(this, dt)`: the skate prop's state events. While its physics object is active
/// ([`ACTIVE`]; `+0x4C` 1), once (`+0x54`) the time `+0x50` reaches the settings field
/// 0xF90DBEB0_59BEBA3D: state (`+0xA8`) 4 posts 0x205C, any state but 5 posts 0x205A with the mask
/// `1 << state` ([`post_record`]); `+0x50` gains dt. Once inactive after that, 0x205B is posted when
/// `+0x50` reaches the field 0x23CADD41_30F535A6 and the state is not 5; `+0x4C`, `+0x54`, `+0x50` are
/// cleared.
pub(crate) fn skate_prop_state(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x120;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let dt = cpu.f[1];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let physics = g.u32(at(0x1C))?;
    if call(cpu, g, game, ACTIVE, FRAME, &[u64::from(physics)])? as u8 != 0 {
        let posted = g.u8(at(0x54))?;
        g.set_u8(at(0x4C), 1)?;
        if posted == 0 {
            let field = settings_field(cpu, g, game, FRAME, 0xF90D_BEB0_59BE_BA3D)?;
            let time = fp::load_single(g, at(0x50))?;
            if !(time < fp::load_single(g, field)?) {
                let state = g.u32(g.u32(at(0x1C))?.wrapping_add(0xA8))?;
                if state as i32 == 4 {
                    post_record(cpu, g, game, FRAME, sp, 0x205C, 0)?;
                } else if state as i32 != 5 {
                    post_record(cpu, g, game, FRAME, sp, 0x205A, state_mask(state))?;
                }
                g.set_u8(at(0x54), 1)?;
            }
        }
        let time = fp::load_single(g, at(0x50))?;
        return fp::store_single(g, at(0x50), fp::add_single(time, dt));
    }
    if g.u8(at(0x4C))? == 0 {
        return Ok(());
    }
    let field = settings_field(cpu, g, game, FRAME, 0x23CA_DD41_30F5_35A6)?;
    let wait = fp::load_single(g, field)?;
    if !(fp::load_single(g, at(0x50))? < wait) && g.u32(g.u32(at(0x1C))?.wrapping_add(0xA8))? as i32 != 5 {
        post_record(cpu, g, game, FRAME, sp, 0x205B, 0)?;
    }
    g.set_u8(at(0x4C), 0)?;
    g.set_u8(at(0x54), 0)?;
    let zero = g.u32(ZERO)?;
    g.set_u32(at(0x50), zero)
}

/// `sub_824E48A0(this)`: the skate prop's reset: the owner flag ([`flag_owner`]), `+0x28` the owner's
/// id (`[[+0x24] + 0x44]`), then the tail `sub_824E6068(this)`.
pub(crate) fn reset_dynamic_skate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    flag_owner(g, this)?;
    let id = g.u32(g.u32(this.wrapping_add(0x24))?.wrapping_add(0x44))?;
    g.set_u32(this.wrapping_add(0x28), id)?;
    call(cpu, g, game, 0x824E_6068, 0, &[this_raw]).map(drop)
}

/// The load state of bank `index` (`[[0x830CFDCC] + index · 0xFA0 + 0x1F40C]`).
fn bank_state(g: &Guest, index: u32) -> Result<u32> {
    let banks = g.u32(BANKS)?;
    g.u32(index.wrapping_mul(0xFA0).wrapping_add(banks).wrapping_add(0x1_F40C))
}

/// `sub_824E48D0(this, dt)`: the skate prop's update, while `[+0x24]+0x34` is set. With the physics
/// object active and rolling (`+0xA4`): the player (`[[0x830CFDC4] + 0x2B0]`) gets its key and
/// surface (`sub_824F4AD8`, `sub_824F4BD0`) and the speed × 3.6 (`+0x50`); a silent prop (no
/// `+0x3C`/`+0x40`) starts (`sub_824E6068`, a 0x28 event by `sub_824B5058` at `+0x3C` or
/// `sub_824B5148` at `+0x40`), clears `+0x95..+0x98` and loads the player's two banks when unloaded
/// (`sub_828DCCF8`: `data\audio/` + the name at `+0x55` with `/` made `\`, and the name at `+0x99`);
/// a bank that has loaded (state 1) starts its sound (`sub_824E4D28` / `sub_824E55E8`, or
/// `sub_824E6FE8` into `+0x240`). Otherwise a sounding prop stops (`sub_824E4BD0`). Then
/// [`skate_prop_state`] with dt.
pub(crate) fn update_dynamic_skate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x1A0;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let dt = cpu.f[1];
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    if g.u8(g.u32(at(0x24))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    let active = call(cpu, g, game, ACTIVE, FRAME, &[u64::from(physics)])? as u8 != 0;
    if active && g.u8(physics.wrapping_add(0xA4))? != 0 {
        let key = g.u64(physics.wrapping_add(0x80))?;
        let player = g.u32(g.u32(ROOT)?.wrapping_add(0x2B0))?;
        call(cpu, g, game, 0x824F_4AD8, FRAME, &[u64::from(player), key])?;
        let surface = g.u32(g.u32(at(0x1C))?.wrapping_add(0x78))?;
        call(cpu, g, game, 0x824F_4BD0, FRAME, &[u64::from(player), u64::from(surface)])?;
        let speed = fp::load_single(g, g.u32(at(0x1C))?.wrapping_add(0x50))?;
        fp::store_single(g, player.wrapping_add(0x50), fp::mul_single(speed, fp::load_single(g, KMH)?))?;
        if !either(g, this, 0x3C, 0x40)? {
            call(cpu, g, game, 0x824E_6068, FRAME, &[this_raw])?;
            let rolls = g.u8(g.u32(at(0x1C))?.wrapping_add(0xA5))? != 0;
            let block = call(cpu, g, game, ALLOC, FRAME, &[0x28])?;
            let (constructor, slot) = if rolls { (0x824B_5058, 0x3C) } else { (0x824B_5148, 0x40) };
            let event = if block as u32 == 0 {
                cpu.r[3] = 0;
                0
            } else {
                let kind = g.u32(at(0x34))?;
                call(cpu, g, game, constructor, FRAME, &[block, u64::from(kind)])? as u32
            };
            g.set_u32(at(slot), event)?;
            for offset in [0x95, 0x97, 0x96, 0x98] {
                g.set_u8(at(offset), 0)?;
            }
            if bank_state(g, g.u32(player.wrapping_add(0x1C))?)? as i32 == 0 {
                let name = sp + 0x50;
                let args = [u64::from(name), 0xFFFF_FFFF_8224_A668, 0xFFFF_FFFF_8224_A65C, this_raw.wrapping_add(0x55)];
                call(cpu, g, game, SPRINTF, FRAME, &args)?;
                let mut cursor = name;
                if g.u8(cursor)? != 0 {
                    loop {
                        let byte = g.u8(cursor)?;
                        g.set_u8(cursor, if byte == b'/' { b'\\' } else { byte })?;
                        cursor += 1;
                        if g.u8(cursor)? == 0 {
                            break;
                        }
                    }
                }
                g.set_u8(cursor, 0)?;
                let banks = g.u32(BANKS)?;
                let index = g.u32(player.wrapping_add(0x1C))?;
                call(cpu, g, game, LOAD_BANK, FRAME, &[u64::from(banks), u64::from(name), u64::from(index), 0, 1, 0])?;
                g.set_u8(at(0x97), 1)?;
            }
            if g.u8(at(0x99))? != 0 {
                let index = g.u32(player.wrapping_add(0x20))?;
                if bank_state(g, index)? as i32 == 0 {
                    let banks = g.u32(BANKS)?;
                    let args = [u64::from(banks), this_raw.wrapping_add(0x99), u64::from(index), 0, 2, 4];
                    call(cpu, g, game, LOAD_BANK, FRAME, &args)?;
                    g.set_u8(at(0x98), 1)?;
                }
            }
        }
        if g.u8(at(0x97))? != 0 && bank_state(g, g.u32(player.wrapping_add(0x1C))?)? as i32 == 1 {
            let physics = g.u32(at(0x1C))?;
            g.set_u8(at(0x97), 0)?;
            g.set_u8(at(0x95), 1)?;
            let target = if g.u8(physics.wrapping_add(0xA5))? != 0 { 0x824E_4D28 } else { 0x824E_55E8 };
            call(cpu, g, game, target, FRAME, &[this_raw])?;
        }
        if g.u8(at(0x98))? != 0 && bank_state(g, g.u32(player.wrapping_add(0x20))?)? as i32 == 1 {
            g.set_u8(at(0x98), 0)?;
            g.set_u8(at(0x96), 1)?;
            call(cpu, g, game, SPEED_RANDOM, FRAME, &[this_raw])?;
            fp::store_single(g, at(0x240), cpu.f[1])?;
        }
    } else if either(g, this, 0x3C, 0x40)? {
        call(cpu, g, game, 0x824E_4BD0, FRAME, &[this_raw])?;
    }
    cpu.f[1] = dt;
    call(cpu, g, game, 0x824E_7250, FRAME, &[this_raw]).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magic_divisions_are_the_remainders() {
        for x in [0u32, 1, 8, 9, 99, 100, 101, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFF6, u32::MAX] {
            assert_eq!(mod_100(x), x % 100);
            assert_eq!(mod_9(x), x % 9);
        }
    }

    #[test]
    fn state_masks_follow_slw() {
        assert_eq!(state_mask(0), 1);
        assert_eq!(state_mask(3), 8);
        assert_eq!(state_mask(31), 0x8000_0000);
        assert_eq!(state_mask(32), 0);
        assert_eq!(state_mask(63), 0);
        assert_eq!(state_mask(64), 1);
        assert_eq!(state_mask(u32::MAX), 0);
    }
}
