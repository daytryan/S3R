//! Game-side audio ports, seventeenth batch. The boot-time state managers: the fourteen
//! `CSTATEMGR_*` factories (`sub_824F1C60`, `sub_824F1E40`, `sub_824F1A88`, `sub_824F16D0`,
//! `sub_824F22F8`, `sub_824F2740`, `sub_824F2F98`, `sub_824F30B0`, `sub_824F3D18`, `sub_824F6090`,
//! `sub_824F18F0`, `sub_824F6938`, `sub_824F6E30`, `sub_824F7AD8`) with the crowd's set-up
//! (`sub_824F3140`) and the current-heap allocation (`sub_824ADC48`), the two init virtuals
//! (`sub_824F1D48`, `sub_828DE848`) and the registry child (`sub_828DEC20`); and `_unlock_fhandle`
//! (`sub_82F5FF60`). Every `bl`, `bctrl` and tail branch goes through [`call`]; every register a
//! callee reads is passed with the value the original has there, and stores are made in the
//! originals' order.

use super::call;
use super::leaves::{NO_FIELD, ZERO};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const ALLOC_IN: u32 = 0x828A_AE90;
const ALLOC_CURRENT: u32 = 0x824A_DC48;
const CURRENT_HEAP: u32 = 0x828A_AF88;
const SET_UP_CROWD: u32 = 0x824F_3140;
const ADD_CHILD: u32 = 0x828D_EC20;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
const FIND_IN_TABLES: u32 = 0x8290_D258;
const TRACKED_ALLOC: u32 = 0x82B9_2900;
const COPY_FORWARD: u32 = 0x82AE_D480;
const TRACKED_COPY: u32 = 0x82B9_38D8;
const ENTER_UNTIL: u32 = 0x82A4_0368;
const FREE_BLOCK: u32 = 0x82B1_6878;
const IS_REGION_END: u32 = 0x82B1_4708;
const RELEASE_FINISHED: u32 = 0x82B1_78D8;
const VIRTUAL_FREE: u32 = 0x82ED_F758;
/// The kernel's current process type, `KeBugCheckEx`, `NtAllocateVirtualMemory`,
/// `NtFreeVirtualMemory` and `RtlRaiseException`.
const PROCESS_TYPE: u32 = 0x82F9_CD54;
const BUG_CHECK: u32 = 0x82F9_D354;
const NT_ALLOCATE_VIRTUAL: u32 = 0x82F9_D224;
const NT_FREE_VIRTUAL: u32 = 0x82F9_D0E4;
const RAISE: u32 = 0x82F9_D324;
const MERGE_FREE: u32 = 0x82EE_2E40;
const DECOMMIT: u32 = 0x82EE_3D50;
const FREE_UNITS: u32 = 0x82EE_3248;
const ALLOC_GROW: u32 = 0x82EE_3B10;
const MEMSET: u32 = 0x82F5_2040;
/// The (word, tables) pairs `sub_8290D1D8` searches and their last index.
const TABLE_SETS: u32 = 0x8306_84F4;
const TABLE_SET_LAST: u32 = 0x82FD_E294;
const TRACKED_COPY_VTABLE: u32 = 0x8231_D1E8;
/// The address of a -1 word (the wait `sub_82A40368` gets), as `lis`/`addi` leave it.
const WAIT_FOREVER: u64 = 0xFFFF_FFFF_8225_59A8;
/// The heap number the factories allocate from by name, and the registry the children come from
/// (the record pointers from `[+0]` up to `[+4]`).
const STATE_HEAP: u32 = 0x8303_6220;
const REGISTRY: u32 = 0x830B_BE20;
const CROWD_VTABLE: u32 = 0x822F_D248;

// ---------------------------------------------------------------- the state manager factories

/// One store of a factory's set-up, in the original's order.
#[derive(Clone, Copy)]
enum Field {
    /// `stw` of a word at an offset.
    Word(u32, u32),
    /// `stb` of 0.
    Byte(u32),
    /// `stfs` of the 0.0 the original loads from `0x82165A10` (`lfs`/`stfs` copy its bits).
    Float(u32),
    /// `std` of 0.
    Double(u32),
}

use Field::{Byte, Double, Float, Word};

/// A factory's object size, name (as `lis`/`addi` leave it), class record (the pool word is at
/// `+4`) and set-up stores.
struct Factory {
    size: u64,
    name: u64,
    class: u32,
    fields: &'static [Field],
}

/// For the `CSTATEMGR_*` factories (`sub_824F1C60` and the others above): with `kind` 0 (low
/// word) the object comes from the state heap by name (`sub_828AAE90(size, [0x83036220], name,
/// 1)`), otherwise from the current heap (`sub_824ADC48(size, [class + 4])`). A null object (low
/// word) is 0; otherwise its fields are set and it is the answer (all 64 bits).
fn make_state_manager(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64, factory: &Factory) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let object = if kind as u32 == 0 {
        let heap = g.u32(STATE_HEAP)?;
        call(cpu, g, game, ALLOC_IN, FRAME, &[factory.size, u64::from(heap), factory.name, 1])?
    } else {
        let word = g.u32(factory.class.wrapping_add(4))?;
        call(cpu, g, game, ALLOC_CURRENT, FRAME, &[factory.size, u64::from(word)])?
    };
    if object as u32 == 0 {
        return Ok(0);
    }
    let zero = g.u32(ZERO)?;
    let at = |offset: u32| (object as u32).wrapping_add(offset);
    for field in factory.fields {
        match *field {
            Word(offset, value) => g.set_u32(at(offset), value)?,
            Byte(offset) => g.set_u8(at(offset), 0)?,
            Float(offset) => g.set_u32(at(offset), zero)?,
            Double(offset) => g.set_u64(at(offset), 0)?,
        }
    }
    Ok(object)
}

const MAIN: Factory = Factory {
    size: 0x1C,
    name: 0xFFFF_FFFF_8224_75D4,
    class: 0x8302_CD98,
    fields: &[Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D5C0)],
};
const PLAYER: Factory = Factory {
    size: 0x24,
    name: 0xFFFF_FFFF_8224_7668,
    class: 0x8302_CDA4,
    fields: &[
        Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D658),
        Word(0x1C, u32::MAX), Word(0x20, u32::MAX),
    ],
};
const ENVIRONMENT: Factory = Factory {
    size: 0x1C,
    name: 0xFFFF_FFFF_8224_75AC,
    class: 0x8302_CD8C,
    fields: &[Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D59C)],
};
const COLLISION: Factory = Factory {
    size: 0x1C,
    name: 0xFFFF_FFFF_8224_7558,
    class: 0x8302_CD1C,
    fields: &[Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D4FC)],
};
const TRAFFIC_CAR: Factory = Factory {
    size: 0x24,
    name: 0xFFFF_FFFF_8224_769C,
    class: 0x8302_CDB0,
    fields: &[
        Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Float(0x20), Word(0, 0x822F_D298),
        Word(0x1C, 0),
    ],
};
const PEDESTRIAN: Factory = Factory {
    size: 0x20,
    name: 0xFFFF_FFFF_8224_76CC,
    class: 0x8302_CDBC,
    fields: &[
        Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D608), Word(0x1C, 0),
    ],
};
const EMITTER: Factory = Factory {
    size: 0x1C,
    name: 0xFFFF_FFFF_8224_76F8,
    class: 0x8302_CDC8,
    fields: &[Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D364)],
};
const CROWD: Factory = Factory { size: 0x410, name: 0xFFFF_FFFF_8224_771C, class: 0x8302_CDD4, fields: &[] };
const DYNAMIC_OBJECT: Factory = Factory {
    size: 0x2B8,
    name: 0xFFFF_FFFF_8224_7758,
    class: 0x8302_CDE0,
    fields: &[
        Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D2E8),
        Word(0x1C, u32::MAX), Word(0x20, u32::MAX), Float(0x40), Float(0x44), Word(0x24, 0), Float(0x4C), Word(0x28, 0),
        Float(0x214), Word(0x2C, 0), Word(0x30, 0), Word(0x34, 0), Double(0x38), Word(0x48, 0),
    ],
};
const SPEAKER: Factory = Factory {
    size: 0x28,
    name: 0xFFFF_FFFF_8224_7784,
    class: 0x8302_CDEC,
    fields: &[
        Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D388), Byte(0x24),
        Byte(0x25), Word(0x1C, 0), Word(0x20, 0),
    ],
};
const WHOOSH: Factory = Factory {
    size: 0x1C,
    name: 0xFFFF_FFFF_8224_7580,
    class: 0x8302_CD80,
    fields: &[Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D54C)],
};
const OBJECT_INSTANCE: Factory = Factory {
    size: 0x20,
    name: 0xFFFF_FFFF_8224_77C4,
    class: 0x8302_CDF8,
    fields: &[
        Word(0xC, 0), Word(0x14, 0), Float(4), Byte(0x18), Float(8), Word(0x10, 0), Word(0, 0x822F_D3D8), Word(0x1C, 0),
    ],
};
const NIS_CHARACTER: Factory = Factory {
    size: 0x34,
    name: 0xFFFF_FFFF_8224_77F8,
    class: 0x8302_CE04,
    fields: &[
        Float(4), Word(0xC, 0), Float(8), Word(0x14, 0), Byte(0x18), Word(0x10, 0), Word(0, 0x822F_D428), Word(0x1C, 0),
        Word(0x24, 0), Word(0x28, 0), Word(0x20, NO_FIELD), Word(0x2C, 0), Word(0x30, 0),
    ],
};
const SKATER_SPEECH: Factory = Factory {
    size: 0x38,
    name: 0xFFFF_FFFF_8224_7828,
    class: 0x8302_CE10,
    fields: &[
        Float(4), Float(8), Word(0xC, 0), Word(0x14, 0), Byte(0x18), Word(0x10, 0), Word(0, 0x822F_D5E4),
        Word(0x1C, u32::MAX), Word(0x20, u32::MAX), Word(0x24, 0), Word(0x2C, 0), Word(0x30, 0), Word(0x28, NO_FIELD),
        Word(0x34, 0x68),
    ],
};

/// `sub_824F1C60(kind)`: `CSTATEMGR_Main`'s factory (0x1C bytes, vtable `0x822FD5C0`).
pub(crate) fn make_main(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &MAIN)
}

/// `sub_824F1E40(kind)`: `CSTATEMGR_Player`'s factory (0x24 bytes, vtable `0x822FD658`, `+0x1C`
/// and `+0x20` -1).
pub(crate) fn make_player(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &PLAYER)
}

/// `sub_824F1A88(kind)`: `CSTATEMGR_Environment`'s factory (0x1C bytes, vtable `0x822FD59C`).
pub(crate) fn make_environment(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &ENVIRONMENT)
}

/// `sub_824F16D0(kind)`: `CSTATEMGR_Collision`'s factory (0x1C bytes, vtable `0x822FD4FC`).
pub(crate) fn make_collision(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &COLLISION)
}

/// `sub_824F22F8(kind)`: `CSTATEMGR_TrafficCar`'s factory (0x24 bytes, vtable `0x822FD298`, 0.0 at
/// `+0x20`, `+0x1C` 0).
pub(crate) fn make_traffic_car(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &TRAFFIC_CAR)
}

/// `sub_824F2740(kind)`: `CSTATEMGR_Pedestrian`'s factory (0x20 bytes, vtable `0x822FD608`,
/// `+0x1C` 0).
pub(crate) fn make_pedestrian(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &PEDESTRIAN)
}

/// `sub_824F2F98(kind)`: `CSTATEMGR_Emitter`'s factory (0x1C bytes, vtable `0x822FD364`).
pub(crate) fn make_emitter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &EMITTER)
}

/// `sub_824F30B0(kind)`: `CSTATEMGR_Crowd`'s factory (0x410 bytes): the object is set up by
/// `sub_824F3140`, whose r3 is the answer.
pub(crate) fn make_crowd(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let object = make_state_manager(cpu, g, game, kind, &CROWD)?;
    if object as u32 == 0 {
        return Ok(0);
    }
    call(cpu, g, game, SET_UP_CROWD, FRAME, &[object])
}

/// `sub_824F3D18(kind)`: `CSTATEMGR_DynamicObject`'s factory (0x2B8 bytes, vtable `0x822FD2E8`,
/// `+0x1C`/`+0x20` -1, 0.0 at `+0x40`, `+0x44`, `+0x4C`, `+0x214`, the rest of `+0x24`..`+0x4C`
/// 0).
pub(crate) fn make_dynamic_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &DYNAMIC_OBJECT)
}

/// `sub_824F6090(kind)`: `CSTATEMGR_Speaker`'s factory (0x28 bytes, vtable `0x822FD388`, the bytes
/// `+0x24`/`+0x25` and `+0x1C`/`+0x20` 0).
pub(crate) fn make_speaker(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &SPEAKER)
}

/// `sub_824F18F0(kind)`: `CSTATEMGR_Whoosh`'s factory (0x1C bytes, vtable `0x822FD54C`).
pub(crate) fn make_whoosh(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &WHOOSH)
}

/// `sub_824F6938(kind)`: `CSTATEMGR_ObjectInstance`'s factory (0x20 bytes, vtable `0x822FD3D8`,
/// `+0x1C` 0).
pub(crate) fn make_object_instance(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &OBJECT_INSTANCE)
}

/// `sub_824F6E30(kind)`: `CSTATEMGR_NISCharacter`'s factory (0x34 bytes, vtable `0x822FD428`,
/// `+0x20` the no-field record `0x830D0850`, `+0x1C`..`+0x30` otherwise 0).
pub(crate) fn make_nis_character(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &NIS_CHARACTER)
}

/// `sub_824F7AD8(kind)`: `CSTATEMGR_SkaterSpeech`'s factory (0x38 bytes, vtable `0x822FD5E4`,
/// `+0x1C`/`+0x20` -1, `+0x28` the no-field record `0x830D0850`, `+0x34` 0x68, the rest 0).
pub(crate) fn make_skater_speech(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_state_manager(cpu, g, game, kind, &SKATER_SPEECH)
}

/// `sub_824F3140(this)`: the crowd's set-up (a leaf on the caller's stack): vtable `0x822FD248`,
/// 0.0 at `+4`/`+8`, `+0x20` the no-field record `0x830D0850`, `+0xC`..`+0x38` otherwise 0; then 30
/// slots of 0x20 bytes from `+0x40`, each with its `+0x10` word 0 and its first 16 bytes from the
/// vector the original builds below the stack pointer (0.0 three times and a 0 word at `sp -
/// 0x10`; `lvx`/`stvx` round both addresses down to 16); `+0x400` and `+0x404` 0.
pub(crate) fn set_up_crowd(g: &mut Guest, this: u32, sp: u32) -> Result<()> {
    let zero = g.u32(ZERO)?;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(4), zero)?;
    g.set_u32(at(0xC), 0)?;
    g.set_u32(at(8), zero)?;
    g.set_u32(at(0x14), 0)?;
    g.set_u8(at(0x18), 0)?;
    g.set_u32(at(0x10), 0)?;
    g.set_u32(at(0), CROWD_VTABLE)?;
    g.set_u32(at(0x1C), 0)?;
    g.set_u32(at(0x24), 0)?;
    g.set_u32(at(0x28), 0)?;
    g.set_u32(at(0x20), NO_FIELD)?;
    g.set_u32(at(0x2C), 0)?;
    g.set_u64(at(0x30), 0)?;
    g.set_u8(at(0x38), 0)?;
    let vector = sp.wrapping_sub(0x10);
    let mut slot = at(0x40);
    for _ in 0..30 {
        g.set_u32(vector, zero)?;
        g.set_u32(vector.wrapping_add(4), zero)?;
        g.set_u32(vector.wrapping_add(8), zero)?;
        g.set_u32(slot.wrapping_add(0x10), 0)?;
        g.set_u32(vector.wrapping_add(0xC), 0)?;
        let (from, to) = (vector & !0xF, slot & !0xF);
        let (high, low) = (g.u64(from)?, g.u64(from.wrapping_add(8))?);
        g.set_u64(to, high)?;
        g.set_u64(to.wrapping_add(8), low)?;
        slot = slot.wrapping_add(0x20);
    }
    g.set_u32(at(0x400), 0)?;
    g.set_u32(at(0x404), 0)
}

/// `sub_824ADC48(size, word)`: an allocation from the current context's heap (`sub_828AAF88`,
/// which takes no arguments): its virtual 2 with `size`, `word` and 1; that call's answer, all 64
/// bits.
pub(crate) fn alloc_current(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64, word: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let heap = call(cpu, g, game, CURRENT_HEAP, FRAME, &[])?;
    let function = g.u32(g.u32(heap as u32)?.wrapping_add(8))?;
    call(cpu, g, game, function, FRAME, &[heap, size, word, 1])
}

// ---------------------------------------------------------------- the registry

/// `sub_828DE848(this, id)`: the plain init virtual: `id` at `+0xC`.
pub(crate) fn init_id(g: &mut Guest, this: u32, id: u32) -> Result<()> {
    g.set_u32(this.wrapping_add(0xC), id)
}

/// `sub_824F1D48(this, id)`: an init virtual: the registry child (`sub_828DEC20`, which still sees
/// the entry `id` in r4) gets its virtual 1 with 0x7FFF and its virtual 3 with 0, then `id` goes
/// to `+0xC`. The answer is virtual 3's (all 64 bits).
pub(crate) fn init_with_child(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, id: u32) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let child = call(cpu, g, game, ADD_CHILD, FRAME, &[this_raw])?;
    let first = g.u32(g.u32(child as u32)?.wrapping_add(4))?;
    call(cpu, g, game, first, FRAME, &[child, 0x7FFF])?;
    let third = g.u32(g.u32(child as u32)?.wrapping_add(0xC))?;
    let answer = call(cpu, g, game, third, FRAME, &[child, 0])?;
    g.set_u32((this_raw as u32).wrapping_add(0xC), id)?;
    Ok(answer)
}

/// `sub_828DEC20(this)`: makes and links `this`'s registry child. Of the record pointers from
/// `[0x830BBE20]` up to `[0x830BBE24]`, those whose first word has bits 16..23 equal to `this`'s
/// type (`+0xC`) are considered: the first is kept, and a later one with a zero low half replaces
/// it when the kept one's low half is not zero or when the later one's `+8` chain reaches the kept
/// one. None gives 0. The kept record's factory (`+0xC`, given the low four bits of its first byte;
/// a missing one gives 0) makes the child, which gets `this` at `+0xC`, `this`'s count (`+0x14`) at
/// `+0x10`, its type at `+0x14` and 0 at `+0x18`, and is appended to `this`'s list (head `+0x10`,
/// next `+4`, previous `+8`); the count goes up. The answer is the child (all 64 bits).
pub(crate) fn add_child(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let this = this_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let (mut at, end) = (g.u32(REGISTRY)?, g.u32(REGISTRY.wrapping_add(4))?);
    let mut found = 0u32;
    if at != end {
        let kind = g.u32(field(0xC))?;
        loop {
            let record = g.u32(at)?;
            let header = g.u32(record)?;
            if (header >> 16) & 0xFF == kind {
                if found == 0 {
                    found = record;
                }
                if header & 0xFFFF == 0 {
                    if g.u32(found)? & 0xFFFF != 0 {
                        found = record;
                    } else {
                        let mut link = g.u32(record.wrapping_add(8))?;
                        while link != 0 {
                            if link == found {
                                found = record;
                                break;
                            }
                            link = g.u32(link.wrapping_add(8))?;
                        }
                    }
                }
            }
            at = at.wrapping_add(4);
            if at == end {
                break;
            }
        }
    }
    if found == 0 {
        return Ok(0);
    }
    let factory = g.u32(found.wrapping_add(0xC))?;
    let child_raw = if factory == 0 {
        0
    } else {
        let kind = u64::from(g.u8(found)? & 0xF);
        call(cpu, g, game, factory, FRAME, &[kind])?
    };
    let child = child_raw as u32;
    g.set_u32(child.wrapping_add(0xC), this)?;
    g.set_u32(child.wrapping_add(0x10), g.u32(field(0x14))?)?;
    g.set_u32(child.wrapping_add(0x14), g.u32(field(0xC))?)?;
    g.set_u32(child.wrapping_add(0x18), 0)?;
    let head = g.u32(field(0x10))?;
    if head == 0 {
        g.set_u32(field(0x10), child)?;
    } else {
        let mut last = head;
        while g.u32(last.wrapping_add(4))? != 0 {
            last = g.u32(last.wrapping_add(4))?;
        }
        g.set_u32(child.wrapping_add(8), last)?;
        g.set_u32(last.wrapping_add(4), child)?;
    }
    g.set_u32(field(0x14), g.u32(field(0x14))?.wrapping_add(1))?;
    Ok(child_raw)
}

// ---------------------------------------------------------------- the C runtime

/// `sub_82F5FF60(fd)`: `_unlock_fhandle`: descriptor `fd`'s lock (`+0xC`, the record as
/// `sfx16::descriptor` finds it) is left (`RtlLeaveCriticalSection`, a tail call).
pub(crate) fn unlock_fhandle(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, fd: u32) -> Result<()> {
    let record = super::sfx16::descriptor(g, fd)?;
    call(cpu, g, game, LEAVE, 0, &[record + 0xC]).map(drop)
}

// ---------------------------------------------------------------- tables and tracked copies

/// `sub_8290D1D8(key, out)`: the value for `key` in the table sets: `out` is set to -1, then the
/// (word, tables) pairs from `[0x830684F4]`, indices 0 up to `[0x82FDE294]` (signed; below 0 the
/// answer is 0), go through `sub_8290D258(key, tables)`. The first value with a non-zero low word
/// stores its pair's word at `out` and is the answer; without one the answer is the last lookup's.
pub(crate) fn find_in_table_sets(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, key: u64, out: u32) -> Result<u64> {
    const FRAME: u32 = 0x90;
    g.set_u32(out, u32::MAX)?;
    let last = g.u32(TABLE_SET_LAST)? as i32;
    if last < 0 {
        return Ok(0);
    }
    let pairs = g.u32(TABLE_SETS)?;
    let mut index = 0u32;
    loop {
        let tables = g.u32(pairs.wrapping_add(4).wrapping_add(index << 3))?;
        let value = call(cpu, g, game, FIND_IN_TABLES, FRAME, &[key, u64::from(tables)])?;
        if value as u32 != 0 {
            g.set_u32(out, g.u32(pairs.wrapping_add(index << 3))?)?;
            return Ok(value);
        }
        index = index.wrapping_add(1);
        if index as i32 > last {
            return Ok(value);
        }
    }
}

/// `sub_82B938D8(this, word_at, index)`: `[word_at]` goes to `+4`; then a tracked block
/// (`sub_82B92900`, pool entry `index`) of `[this+8]` + 0x1F rounded down to 16 bytes (none when that
/// is 0) gets that size at `+4`, the vtable `0x8231D1E8` at `+0`, and from `+0x10` a copy of `this`'s
/// first `[this+8]` bytes (`sub_82AED480`, the length read after those stores). The answer is r3 as
/// the last step leaves it: `this` without a size, the allocation's when it failed, else the copy's.
pub(crate) fn tracked_copy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, word_at: u32, index: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(4), g.u32(word_at)?)?;
    let size = g.u32(this.wrapping_add(8))?.wrapping_add(0x1F) & !0xF;
    if size == 0 {
        return Ok(this_raw);
    }
    let block = call(cpu, g, game, TRACKED_ALLOC, FRAME, &[u64::from(size), index])?;
    if block as u32 == 0 {
        return Ok(block);
    }
    g.set_u32((block as u32).wrapping_add(4), size)?;
    g.set_u32(block as u32, TRACKED_COPY_VTABLE)?;
    let length = g.u32(this.wrapping_add(8))?;
    call(cpu, g, game, COPY_FORWARD, FRAME, &[block.wrapping_add(0x10), this_raw, u64::from(length)])
}

/// `sub_8267F950(this, target)`: under the lock at `this + 0x10` (`sub_82A40368`, waiting on the -1
/// word at `0x822559A8`), `[this+4]` goes to the frame (`+0x50`) and `target` takes it with a
/// tracked copy from pool entry 6 (`sub_82B938D8`); then the lock's count (`+0x30`) goes down and it
/// is left (`RtlLeaveCriticalSection`).
pub(crate) fn locked_tracked_copy(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, target: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = this_raw as u32;
    let lock = this_raw.wrapping_add(0x10);
    call(cpu, g, game, ENTER_UNTIL, FRAME, &[lock, WAIT_FOREVER])?;
    let word_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(word_at, g.u32(this.wrapping_add(4))?)?;
    call(cpu, g, game, TRACKED_COPY, FRAME, &[target, u64::from(word_at), 6])?;
    let count = this.wrapping_add(0x30);
    g.set_u32(count, g.u32(count)?.wrapping_sub(1))?;
    call(cpu, g, game, LEAVE, FRAME, &[lock]).map(drop)
}

// ---------------------------------------------------------------- the chunk heap

/// `sub_82B16810(heap, block)`: `sub_82B16878` under the heap's lock (`+0x4E4`, when there is one:
/// entered and its count `+0x1C` up, afterwards down and left).
pub(crate) fn locked_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, block: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let lock = g.u32((heap_raw as u32).wrapping_add(0x4E4))?;
    let count = lock.wrapping_add(0x1C);
    if lock != 0 {
        call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)])?;
        g.set_u32(count, g.u32(count)?.wrapping_add(1))?;
    }
    call(cpu, g, game, FREE_BLOCK, FRAME, &[heap_raw, block])?;
    if lock != 0 {
        g.set_u32(count, g.u32(count)?.wrapping_sub(1))?;
        call(cpu, g, game, LEAVE, FRAME, &[u64::from(lock)])?;
    }
    Ok(())
}

/// `sub_82B16878(heap, block)`: frees `block`, whose chunk header is 8 bytes before it (`+0` the
/// previous chunk's size, `+4` the size with bit 0 for a previous chunk in use and bit 1 for a
/// mapped chunk); nothing for no block. A chunk of at most `[heap+4]` bytes below `[heap+0x468]` goes
/// on its fast bin (`heap + size/2`, through `+0xC`) with header bits `0x80000004`, and bit 0 of
/// `[heap+4]` is set. A mapped chunk is unlinked from the mappings list (its record right after it,
/// `+8`/`+0xC`), counted off (`+0x488` one down, `+0x48C` down by its size plus its offset `[chunk]`
/// plus 0x10) and released (`sub_82EDF758(chunk - offset, 0, MEM_RELEASE)`). Otherwise it merges with
/// a free previous chunk and a free next chunk (each unlinked from its bin, without checks; a next
/// chunk in use gets the size at `+0` and its bit 0 cleared), its size is recorded after it, and it
/// becomes the top chunk (`+0x440`; `+0x468` = the top plus half its size) when it was or touches the
/// top, else goes first on the unsorted list (`heap + 0x30`). A merged size of 64 KB or more lets
/// `sub_82B14708(heap, end)` decide; a yes with at least `[heap+0x4C8]` bytes releases the finished
/// items (`sub_82B178D8`). Sizes and addresses passed on are the originals' 64-bit sums.
pub(crate) fn free_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, block_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x60;
    let heap = heap_raw as u32;
    let field = |offset: u32| heap.wrapping_add(offset);
    if block_raw as u32 == 0 {
        return Ok(());
    }
    let header = g.u32((block_raw as u32).wrapping_sub(4))?;
    let mut chunk = block_raw.wrapping_sub(8);
    let fast_limit = g.u32(field(4))?;
    let mut size = u64::from(header & 0x7FFF_FFF8);
    if (size as u32) <= fast_limit && (chunk as u32) < g.u32(field(0x468))? {
        g.set_u32(field(4), fast_limit | 1)?;
        let bin = heap.wrapping_add((size as u32) >> 1);
        let flags = g.u32((chunk as u32).wrapping_add(4))? | 0x8000_0004;
        g.set_u32((chunk as u32).wrapping_add(0xC), g.u32(bin)?)?;
        g.set_u32((chunk as u32).wrapping_add(4), flags)?;
        return g.set_u32(bin, chunk as u32);
    }
    let next = chunk.wrapping_add(size);
    let n = next as u32;
    if header & 2 != 0 {
        let offset = g.u32(chunk as u32)?;
        let total = u64::from(offset) + size;
        let base = chunk.wrapping_sub(u64::from(offset));
        let (forward, back) = (g.u32(n.wrapping_add(8))?, g.u32(n.wrapping_add(0xC))?);
        g.set_u32(forward.wrapping_add(0xC), back)?;
        let (forward, back) = (g.u32(n.wrapping_add(8))?, g.u32(n.wrapping_add(0xC))?);
        g.set_u32(back.wrapping_add(8), forward)?;
        let (count, bytes) = (g.u32(field(0x488))?, g.u32(field(0x48C))?);
        g.set_u32(field(0x48C), bytes.wrapping_sub(total.wrapping_add(0x10) as u32))?;
        g.set_u32(field(0x488), count.wrapping_sub(1))?;
        return call(cpu, g, game, VIRTUAL_FREE, FRAME, &[base, 0, 0x8000]).map(drop);
    }
    let next_size = u64::from(g.u32(n.wrapping_add(4))? & 0x7FFF_FFF8);
    if header & 1 == 0 {
        let previous = g.u32(chunk as u32)?;
        chunk = chunk.wrapping_sub(u64::from(previous));
        size = u64::from(previous).wrapping_add(size);
        let c = chunk as u32;
        g.set_u32(c.wrapping_add(4), size as u32 | 1)?;
        g.set_u32(n, size as u32)?;
        let (forward, back) = (g.u32(c.wrapping_add(8))?, g.u32(c.wrapping_add(0xC))?);
        g.set_u32(forward.wrapping_add(0xC), back)?;
        let (back, forward) = (g.u32(c.wrapping_add(0xC))?, g.u32(c.wrapping_add(8))?);
        g.set_u32(back.wrapping_add(8), forward)?;
    }
    let c = chunk as u32;
    let following = next.wrapping_add(next_size) as u32;
    if g.u32(following.wrapping_add(4))? & 1 != 0 {
        let next_header = g.u32(n.wrapping_add(4))?;
        g.set_u32(n, size as u32)?;
        g.set_u32(n.wrapping_add(4), next_header & !1)?;
    } else {
        size = next_size.wrapping_add(size);
        let (forward, back) = (g.u32(n.wrapping_add(8))?, g.u32(n.wrapping_add(0xC))?);
        g.set_u32(forward.wrapping_add(0xC), back)?;
        let (back, forward) = (g.u32(n.wrapping_add(0xC))?, g.u32(n.wrapping_add(8))?);
        g.set_u32(back.wrapping_add(8), forward)?;
        g.set_u32(c.wrapping_add(4), size as u32 | 1)?;
        g.set_u32(c.wrapping_add(size as u32), size as u32)?;
    }
    let top = g.u32(field(0x440))?;
    if c == top || n == top {
        g.set_u32(field(0x440), c)?;
        g.set_u32(c.wrapping_add(8), c)?;
        g.set_u32(c.wrapping_add(4), size as u32 | 1)?;
        g.set_u32(c.wrapping_add(0xC), c)?;
        g.set_u32(c.wrapping_add(size as u32), size as u32)?;
        let top = g.u32(field(0x440))?;
        let half = (g.u32(top.wrapping_add(4))? >> 1) & 0x3FFF_FFFC;
        g.set_u32(field(0x468), half.wrapping_add(top))?;
    } else {
        let back = g.u32(field(0x3C))?;
        g.set_u32(c.wrapping_add(8), heap.wrapping_add(0x30))?;
        g.set_u32(c.wrapping_add(0xC), back)?;
        g.set_u32(field(0x3C), c)?;
        g.set_u32(back.wrapping_add(8), c)?;
    }
    if (size as u32) < 0x1_0000 {
        return Ok(());
    }
    if call(cpu, g, game, IS_REGION_END, FRAME, &[heap_raw, size.wrapping_add(chunk)])? as u8 == 0 {
        return Ok(());
    }
    if (size as u32) < g.u32(field(0x4C8))? {
        return Ok(());
    }
    call(cpu, g, game, RELEASE_FINISHED, FRAME, &[heap_raw]).map(drop)
}

// ---------------------------------------------------------------- the CRT heap (Rtl)

/// For `sub_82EE4F50` and `sub_82EE4688`: puts free block `block` (`units` 16-byte units) on a free
/// list, keeping only bit 0x10 of its flags (`+5`): under 0x80 units the list for its size (`heap +
/// 8 (units + 0x30)`; an empty one first sets the bit for the block's own size word in the bitmap at
/// `+0x160`), else the big list (`+0x180`) before the first entry at least as large. The block goes
/// in at the back (through `+8`/`+0xC`), and `added` goes onto the heap's free total (`+0x30`).
fn push_free(g: &mut Guest, heap: u32, block: u32, units: u32, added: u32) -> Result<()> {
    let flags = block.wrapping_add(5);
    g.set_u8(flags, g.u8(flags)? & 0x10)?;
    let at = if units < 0x80 {
        let list = heap.wrapping_add((units + 0x30) << 3);
        if g.u32(list)? == list {
            let size = u32::from(g.u16(block)?);
            let word = heap.wrapping_add(((size >> 5) + 0x58) << 2);
            g.set_u32(word, (1 << (size & 31)) | g.u32(word)?)?;
        }
        list
    } else {
        let head = heap.wrapping_add(0x180);
        let mut at = g.u32(head)?;
        while at != head && units > u32::from(g.u16(at.wrapping_sub(8))?) {
            at = g.u32(at)?;
        }
        at
    };
    let back = g.u32(at.wrapping_add(4))?;
    let entry = block.wrapping_add(8);
    g.set_u32(entry, at)?;
    g.set_u32(block.wrapping_add(0xC), back)?;
    g.set_u32(back, entry)?;
    g.set_u32(at.wrapping_add(4), entry)?;
    let total = heap.wrapping_add(0x30);
    g.set_u32(total, g.u32(total)?.wrapping_add(added))
}

/// For `sub_82EE4688`: takes free block `block` off its list when the list is intact (both
/// neighbours point at its entry `+8`); a list left empty clears the bit for the block's size word
/// in the bitmap when that size is below `toggle_below`.
fn unlink_free(g: &mut Guest, heap: u32, block: u32, toggle_below: u32) -> Result<()> {
    let entry = block.wrapping_add(8);
    let (back, next) = (g.u32(block.wrapping_add(0xC))?, g.u32(entry)?);
    let forward = g.u32(back)?;
    if forward != g.u32(next.wrapping_add(4))? || forward != entry {
        return Ok(());
    }
    g.set_u32(back, next)?;
    g.set_u32(next.wrapping_add(4), back)?;
    if next == back && toggle_below != 0 {
        let size = u32::from(g.u16(block)?);
        if size < toggle_below {
            let word = heap.wrapping_add(((size >> 5) + 0x58) << 2);
            g.set_u32(word, (1 << (size & 31)) ^ g.u32(word)?)?;
        }
    }
    Ok(())
}

/// `sub_82EE4F50(heap, flags, block)`: `RtlFreeHeap`. A heap flagged 0x40000 first checks its owner
/// byte (`+0x17B`) against the kernel's process type (import `sub_82F9CD54`) and bug-checks (import
/// `sub_82F9D354`) on a mismatch. No block is 1. Unless `flags` or `[heap+0x18]` has bit 0, the
/// heap's lock (`[heap+0x580]`) is entered. The block's header is 16 bytes before it. A virtual block
/// (header byte `+5` bit 3) is unlinked from its list (`-0x20`/`-0x1C`), the lock left, and its region
/// released (`NtFreeVirtualMemory(&(header - 0x20), &0, MEM_RELEASE, [heap+0x590])`: 1 for a
/// non-negative status, else 0). Any other block merges with its free neighbours (`sub_82EE2E40`, its
/// size in 16-byte units at frame `+0x50`): under 0x80 units it goes on its free list, at the
/// decommit threshold (`+0x28`, with the free total `+0x30` plus it reaching `+0x2C`) it is
/// decommitted (`sub_82EE3D50`), above 0xF000 units it is released as units (`sub_82EE3248`), else it
/// goes on the big list. The lock is left by the inlined `__finally` (`sub_82EE51F4`,
/// `RtlLeaveCriticalSection` at its frame). The answer is 1 except for a failed virtual release.
pub(crate) fn heap_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, flags: u64, block_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xA0;
    const FINALLY_FRAME: u32 = FRAME + 0x70;
    let heap = heap_raw as u32;
    let field = |offset: u32| heap.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (units_at, base_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x60));
    if g.u32(field(0x14))? & 0x4_0000 != 0 {
        let owner = call(cpu, g, game, PROCESS_TYPE, FRAME, &[heap_raw])?;
        if i32::from(g.u8(field(0x17B))?) != owner as i32 {
            // `lwz r5, 0x98(r31)` reads the link register saved in the frame: the return address.
            let link = cpu.lr & 0xFFFF_FFFF;
            call(cpu, g, game, BUG_CHECK, FRAME, &[0xF4, heap_raw, link, 0x1150, block_raw])?;
        }
    }
    if block_raw as u32 == 0 {
        return Ok(1);
    }
    let header_raw = block_raw.wrapping_sub(0x10);
    let header = header_raw as u32;
    let mut locked = false;
    if (u64::from(g.u32(field(0x18))?) | flags) & 1 == 0 {
        let lock = g.u32(field(0x580))?;
        call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)])?;
        locked = true;
    }
    let mut result = 1;
    if g.u8(header.wrapping_add(5))? & 8 != 0 {
        let region = header.wrapping_sub(0x20);
        g.set_u32(base_at, region)?;
        let (next, back) = (g.u32(region)?, g.u32(header.wrapping_sub(0x1C))?);
        g.set_u32(back, next)?;
        g.set_u32(next.wrapping_add(4), back)?;
        if locked {
            let lock = g.u32(field(0x580))?;
            call(cpu, g, game, LEAVE, FRAME, &[u64::from(lock)])?;
            locked = false;
        }
        g.set_u32(units_at, 0)?;
        let protect = g.u32(field(0x590))?;
        let status = call(cpu, g, game, NT_FREE_VIRTUAL, FRAME, &[u64::from(base_at), u64::from(units_at), 0x8000, u64::from(protect)])?;
        result = u32::from(status as u32 >> 31 == 0);
    } else {
        g.set_u32(units_at, u32::from(g.u16(header)?))?;
        let merged_raw = call(cpu, g, game, MERGE_FREE, FRAME, &[heap_raw, header_raw, u64::from(units_at), 0])?;
        let merged = merged_raw as u32;
        let units = g.u32(units_at)?;
        if units < 0x80 {
            push_free(g, heap, merged, units & 0xFFFF, units)?;
        } else if units >= g.u32(field(0x28))? && g.u32(field(0x30))?.wrapping_add(units) >= g.u32(field(0x2C))? {
            call(cpu, g, game, DECOMMIT, FRAME, &[heap_raw, merged_raw, u64::from(units)])?;
        } else if units > 0xF000 {
            call(cpu, g, game, FREE_UNITS, FRAME, &[heap_raw, merged_raw, u64::from(units)])?;
        } else {
            push_free(g, heap, merged, units & 0xFFFF, units)?;
        }
    }
    if locked {
        let lock = g.u32(field(0x580))?;
        call(cpu, g, game, LEAVE, FINALLY_FRAME, &[u64::from(lock)])?;
    }
    Ok(u64::from(result))
}

/// What `sub_82EE4688`'s search came up with.
enum Taken {
    /// A block from its own size's list, taken whole and already marked busy.
    Whole(u64),
    /// A listed or grown block, off its list, with its flags byte: to mark and split.
    Split(u64, u8),
    /// A virtual block's data pointer.
    Virtual(u32),
    Failed,
}

/// For `sub_82EE4688` (frame 0x140): finds a block of `units` units (see there).
#[allow(clippy::too_many_arguments)]
fn take_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, flags: u64, units: u32, rounded: u32, size_raw: u64) -> Result<Taken> {
    const FRAME: u32 = 0x140;
    let heap = heap_raw as u32;
    let field = |offset: u32| heap.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (base_at, size_at) = (sp.wrapping_add(0x54), sp.wrapping_add(0x58));
    // What the original's search leaves in r8 and r9 for `sub_82EE3B10`, which passes r7..r9 on.
    let (mut r8, mut r9) = (None, None);
    if units < 0x80 {
        let list = heap.wrapping_add((units + 0x30) << 3);
        if g.u32(list)? != list {
            let block_raw = u64::from(g.u32(list.wrapping_add(4))?).wrapping_sub(8);
            let block = block_raw as u32;
            let saved = g.u8(block.wrapping_add(5))?;
            unlink_free(g, heap, block, u32::MAX)?;
            let total = field(0x30);
            g.set_u32(total, g.u32(total)?.wrapping_sub(units))?;
            g.set_u8(block.wrapping_add(5), 1 | (saved & 0x10))?;
            g.set_u8(block.wrapping_add(6), u64::from(rounded).wrapping_sub(size_raw) as u8)?;
            g.set_u8(block.wrapping_add(7), 0)?;
            return Ok(Taken::Whole(block_raw));
        }
        // The bitmap words from this size's up, as the original steps through them (its pointer
        // does not move for the last word).
        let mut slot = units >> 5;
        let mask = (1u32 << (units & 31)) - 1;
        let mut pointer = heap_raw.wrapping_add(u64::from((slot + 0x58) << 2));
        let mut word = g.u32(pointer as u32)? & !mask;
        pointer = pointer.wrapping_add(4);
        let found = loop {
            if slot > 3 {
                break false;
            }
            if word != 0 {
                break true;
            }
            if slot == 3 {
                break false;
            }
            word = g.u32(pointer as u32)?;
            if slot < 2 {
                pointer = pointer.wrapping_add(4);
            }
            slot += 1;
        };
        if found {
            let list = heap.wrapping_add(0x180 + 0x100 * slot + (word.trailing_zeros() << 3));
            let block_raw = u64::from(g.u32(list.wrapping_add(4))?).wrapping_sub(8);
            unlink_free(g, heap, block_raw as u32, u32::MAX)?;
            return Ok(Taken::Split(block_raw, g.u8((block_raw as u32).wrapping_add(5))?));
        }
        (r8, r9) = (Some(u64::from(mask)), Some(pointer));
    } else if units > g.u32(field(0x1C))? {
        if g.u32(field(0x14))? & 2 == 0 {
            return Ok(Taken::Failed);
        }
        g.set_u32(base_at, 0)?;
        g.set_u32(size_at, rounded.wrapping_add(0x20))?;
        let kind = if flags & 8 == 0 { 0x6080_1000 } else { 0x6000_1000 };
        let protect = g.u32(field(0x590))?;
        let args = [u64::from(base_at), u64::from(size_at), kind, 4, u64::from(protect)];
        if (call(cpu, g, game, NT_ALLOCATE_VIRTUAL, FRAME, &args)? as u32 as i32) < 0 {
            return Ok(Taken::Failed);
        }
        call(cpu, g, game, MEMSET, FRAME, &[u64::from(g.u32(base_at)?), 0, 0x30])?;
        let (size, base) = (g.u32(size_at)?, g.u32(base_at)?);
        let unused = u64::from(size).wrapping_sub(size_raw).wrapping_add(0x1_0000).wrapping_sub(0x30);
        g.set_u16(base.wrapping_add(0x20), unused as u16)?;
        g.set_u8(base.wrapping_add(0x25), 0xB)?;
        g.set_u32(base.wrapping_add(0x18), size)?;
        g.set_u32(base.wrapping_add(0x1C), size)?;
        let back = g.u32(field(0x5C))?;
        g.set_u32(base, heap.wrapping_add(0x58))?;
        g.set_u32(base.wrapping_add(4), back)?;
        g.set_u32(back, base)?;
        g.set_u32(field(0x5C), base)?;
        return Ok(Taken::Virtual(base.wrapping_add(0x30)));
    }
    let head = field(0x180);
    let last = g.u32(field(0x184))?;
    let mut found = None;
    if last != head && u32::from(g.u16(last.wrapping_sub(8))?) >= units {
        let mut at = g.u32(head)?;
        while at != head {
            let block_raw = u64::from(at).wrapping_sub(8);
            let size = u32::from(g.u16(block_raw as u32)?);
            r9 = Some(u64::from(size));
            if size >= units {
                found = Some(block_raw);
                break;
            }
            at = g.u32(at)?;
        }
    }
    let block_raw = match found {
        Some(block_raw) => block_raw,
        None => {
            if let Some(value) = r8 {
                cpu.r[8] = value;
            }
            if let Some(value) = r9 {
                cpu.r[9] = value;
            }
            let block_raw = call(cpu, g, game, ALLOC_GROW, FRAME, &[heap_raw, u64::from(rounded)])?;
            if block_raw as u32 == 0 {
                return Ok(Taken::Failed);
            }
            block_raw
        }
    };
    unlink_free(g, heap, block_raw as u32, 0)?;
    Ok(Taken::Split(block_raw, g.u8((block_raw as u32).wrapping_add(5))?))
}

/// For `sub_82EE4688` (frame 0x140): marks `block` busy for `units` units and the requested size
/// (it comes off the free total whole) and splits the rest off: one spare unit is absorbed (and the
/// block keeps `saved`'s last-entry bit 0x10); a larger remainder takes the block's old flags and its
/// segment index and either goes on a free list, or first merges with a free next block (unlinked if
/// intact; above 0xF000 units the merge is released as units, `sub_82EE3248`). A remainder that ends
/// its segment becomes the segment's last entry (`[heap + 4 (index + 0x18)] + 0x40`).
#[allow(clippy::too_many_arguments)]
fn split(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, block_raw: u64, units: u32, rounded: u32, size_raw: u64, saved: u8) -> Result<()> {
    const FRAME: u32 = 0x140;
    let heap = heap_raw as u32;
    let block = block_raw as u32;
    let total = heap.wrapping_add(0x30);
    g.set_u32(total, g.u32(total)?.wrapping_sub(u32::from(g.u16(block)?)))?;
    g.set_u8(block.wrapping_add(5), 1)?;
    let spare = u64::from(g.u16(block)?).wrapping_sub(u64::from(units));
    g.set_u16(block, units as u16)?;
    g.set_u8(block.wrapping_add(6), u64::from(rounded).wrapping_sub(size_raw) as u8)?;
    g.set_u8(block.wrapping_add(7), 0)?;
    let mut keep = saved;
    if spare as u32 == 1 {
        g.set_u16(block, g.u16(block)?.wrapping_add(1))?;
        g.set_u8(block.wrapping_add(6), g.u8(block.wrapping_add(6))?.wrapping_add(0x10))?;
    } else if spare as u32 != 0 {
        keep = 0;
        let rest_raw = u64::from(units << 4).wrapping_add(block_raw);
        let rest = rest_raw as u32;
        let rest_units = spare as u32 & 0xFFFF;
        g.set_u8(rest.wrapping_add(5), saved)?;
        g.set_u16(rest.wrapping_add(2), units as u16)?;
        g.set_u8(rest.wrapping_add(4), g.u8(block.wrapping_add(4))?)?;
        g.set_u16(rest, rest_units as u16)?;
        if saved & 0x10 != 0 {
            push_free(g, heap, rest, rest_units, spare as u32)?;
        } else {
            let next = ((spare as u32) << 4).wrapping_add(rest);
            let next_flags = g.u8(next.wrapping_add(5))?;
            if next_flags & 1 != 0 {
                g.set_u16(next.wrapping_add(2), rest_units as u16)?;
                push_free(g, heap, rest, rest_units, spare as u32)?;
            } else {
                g.set_u8(rest.wrapping_add(5), next_flags)?;
                unlink_free(g, heap, next, 0x80)?;
                g.set_u32(total, g.u32(total)?.wrapping_sub(u32::from(g.u16(next)?)))?;
                let merged = u64::from(g.u16(next)?).wrapping_add(spare);
                if merged as u32 > 0xF000 {
                    call(cpu, g, game, FREE_UNITS, FRAME, &[heap_raw, rest_raw, merged])?;
                } else {
                    let merged_units = merged as u32 & 0xFFFF;
                    g.set_u16(rest, merged_units as u16)?;
                    if g.u8(rest.wrapping_add(5))? & 0x10 == 0 {
                        g.set_u16(((merged as u32) << 4).wrapping_add(rest).wrapping_add(2), merged_units as u16)?;
                    }
                    push_free(g, heap, rest, merged_units, merged as u32)?;
                }
            }
        }
        if g.u8(rest.wrapping_add(5))? & 0x10 != 0 {
            let index = u32::from(g.u8(rest.wrapping_add(4))?);
            let segment = g.u32(heap.wrapping_add((index + 0x18) << 2))?;
            g.set_u32(segment.wrapping_add(0x40), rest)?;
        }
    }
    if keep & 0x10 != 0 {
        g.set_u8(block.wrapping_add(5), g.u8(block.wrapping_add(5))? | 0x10)?;
    }
    Ok(())
}

/// `sub_82EE4688(heap, flags, size)`: `RtlAllocateHeap`. The owner check and bug-check are as in
/// `sub_82EE4F50` (code 0x5D9). `flags` takes in the heap's `+0x18`; the size (a low word of 0
/// counting as 1) plus a 16-byte header, rounded down to 16 after adding 0x1F, is kept at frame
/// `+0x58` and counted in 16-byte units. Unless serialization is off (bit 0) the lock
/// (`[heap+0x580]`) is entered. Under 0x80 units the list for that size, when not empty, gives its
/// last block whole (unlinked if intact, the size's bitmap bit cleared when the list empties);
/// otherwise the bitmap (`+0x160`) gives the lowest non-empty list above it. Above `[heap+0x1C]`
/// units a growable heap (`+0x14` bit 1) commits a virtual block (`NtAllocateVirtualMemory`,
/// `MEM_COMMIT` | 0x60000000 | 0x800000 without `HEAP_ZERO_MEMORY`, 0x20 bytes more), clears its
/// 0x30-byte header (`sub_82F52040`), fills it in and lists it at `+0x58`; its data starts at `+0x30`.
/// Otherwise the big list (`+0x180`) gives the first block at least as large, or the heap grows
/// (`sub_82EE3B10`). Such blocks are split ([`split`]). The data starts 16 bytes into the block; the
/// lock is left before zeroing it for `HEAP_ZERO_MEMORY` (`sub_82F52040`). A failure with
/// `HEAP_GENERATE_EXCEPTIONS` raises `STATUS_NO_MEMORY` with the rounded size (`RtlRaiseException`,
/// the record at frame `+0x90`) and the answer is 0. The inlined `__finally` (`sub_82EE4EFC`) leaves
/// a lock still held. The answer is the data pointer's low word.
pub(crate) fn heap_alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap_raw: u64, flags_raw: u64, size_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x140;
    const FINALLY_FRAME: u32 = FRAME + 0x70;
    let heap = heap_raw as u32;
    let field = |offset: u32| heap.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (size_at, record) = (sp.wrapping_add(0x58), sp.wrapping_add(0x90));
    if g.u32(field(0x14))? & 0x4_0000 != 0 {
        let owner = call(cpu, g, game, PROCESS_TYPE, FRAME, &[heap_raw])?;
        if i32::from(g.u8(field(0x17B))?) != owner as i32 {
            // `lwz r5, 0x138(r31)` reads the link register saved in the frame: the return address.
            let link = cpu.lr & 0xFFFF_FFFF;
            call(cpu, g, game, BUG_CHECK, FRAME, &[0xF4, heap_raw, link, 0x5D9, size_raw])?;
        }
    }
    let flags = u64::from(g.u32(field(0x18))?) | flags_raw;
    let rounded = (if size_raw as u32 == 0 { 1 } else { size_raw }).wrapping_add(0x1F) as u32 & !0xF;
    g.set_u32(size_at, rounded)?;
    let units = rounded >> 4;
    let mut locked = false;
    if flags & 1 == 0 {
        let lock = g.u32(field(0x580))?;
        call(cpu, g, game, ENTER, FRAME, &[u64::from(lock)])?;
        locked = true;
    }
    let mut answer = 0;
    let block = match take_block(cpu, g, game, heap_raw, flags, units, rounded, size_raw)? {
        Taken::Whole(block_raw) => Some(block_raw),
        Taken::Split(block_raw, saved) => {
            split(cpu, g, game, heap_raw, block_raw, units, rounded, size_raw, saved)?;
            Some(block_raw)
        }
        Taken::Virtual(data) => {
            answer = data;
            None
        }
        Taken::Failed => {
            if flags & 4 != 0 {
                g.set_u32(record, 0xC000_0017)?;
                g.set_u32(record.wrapping_add(8), 0)?;
                g.set_u32(record.wrapping_add(0x10), 1)?;
                g.set_u32(record.wrapping_add(4), 0)?;
                g.set_u32(record.wrapping_add(0x14), g.u32(size_at)?)?;
                call(cpu, g, game, RAISE, FRAME, &[u64::from(record)])?;
            }
            None
        }
    };
    if let Some(block_raw) = block {
        let data = block_raw.wrapping_add(0x10);
        answer = data as u32;
        if locked {
            let lock = g.u32(field(0x580))?;
            call(cpu, g, game, LEAVE, FRAME, &[u64::from(lock)])?;
            locked = false;
        }
        if flags & 8 != 0 {
            call(cpu, g, game, MEMSET, FRAME, &[data, 0, size_raw])?;
        }
    }
    if locked {
        let lock = g.u32(field(0x580))?;
        call(cpu, g, game, LEAVE, FINALLY_FRAME, &[u64::from(lock)])?;
    }
    Ok(u64::from(answer))
}

