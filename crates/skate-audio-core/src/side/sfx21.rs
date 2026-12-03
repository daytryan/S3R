//! Round 21 (file 21): the SFX objects made at boot. Ten `SFXCTL_*`/`SFXObj_*` factories with their
//! inlined constructors; the out-of-line constructors of `SFXCTL_DynamicObjectPhysics`,
//! `SFXObj_Contacts`, `SFXObj_Cracks`, `SFXObj_SkateBoard`, `SFXObj_Wheels`, `SFXObj_Ambience` and
//! `SFXObj_Dynamic`; and the attribute tables, ambience info and crossfades they load. Every `bl` and
//! `bctrl` goes through [`call`] with the registers the callee reads, and stores are made in the
//! originals' order.

use super::call;
use super::leaves::{ATTRIB_CACHE, NO_FIELD, ZERO};
use crate::fp;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const ALLOC_IN: u32 = 0x828A_AE90;
const ALLOC_IN_FLAGGED: u32 = 0x828A_AC28;
const ALLOC_CURRENT: u32 = 0x824A_DC48;
const MAKE_BOARD: u32 = 0x828A_B0E8;
const FIELD_OF: u32 = 0x82B7_2420;
const CLASS_OF: u32 = 0x82B6_BC30;
const COLLECTION_OF: u32 = 0x82B6_DE10;
const POINT_AT: u32 = 0x82B6_D218;
const RELEASE: u32 = 0x82B6_9978;
const NAME_ID: u32 = 0x82B7_3AC0;
const COLLECT_KEYS: u32 = 0x828D_A2C8;
const LOAD_BANK: u32 = 0x828D_C158;
const LOAD_FILE: u32 = 0x8298_ED88;
const SPRINTF: u32 = 0x82F4_DD20;
const TO_INT: u32 = 0x82F4_DEC0;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
const CLEAR_CHANNELS: u32 = 0x8248_D368;
const ATTACH_ARCHIVE: u32 = 0x82A8_1F00;
const BLOCK_LENGTH: u32 = 0x82A8_1FA8;
const ARCHIVE_COUNT: u32 = 0x82A8_2918;
const ENTRY_PAIR: u32 = 0x82A8_2708;
const ARCHIVE_PATH: u32 = 0x82A8_2800;
const MAKE_ITEM_BLOCK: u32 = 0x82B4_7910;
/// The audio board singleton and the heap number the factories allocate from by name.
const BOARD: u32 = 0x830C_FEEC;
const STATE_HEAP: u32 = 0x8303_6220;
/// The bank owner, and the file system (its allocator at `+0x70`, the item holder at `+8`).
const BANKS: u32 = 0x830C_FDCC;
const FILES: u32 = 0x830C_FDBC;
/// The Attrib database.
const DATABASE: u32 = 0x8308_4614;
/// 1.0.
const ONE: u32 = 0x8231_A844;
/// The key of a class's default collection.
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
/// `"xcore::eastl_alloc"`, as `lis`/`addi` leave it.
const ALLOC_NAME: u64 = 0xFFFF_FFFF_822F_B850;

// ---------------------------------------------------------------- constructor stores

/// One store of a constructor, in the original's order.
#[derive(Clone, Copy)]
enum Field {
    /// `stw` of a word at an offset.
    Word(u32, u32),
    /// `sth` of 0.
    Half(u32),
    /// `stb` of a byte.
    Byte(u32, u8),
    /// `std` of 0.
    Double(u32),
    /// `stfs` of the 0.0 the original loads from `ZERO` (`lfs`/`stfs` copy its bits).
    Float(u32),
    /// That 0.0 into a global instead of the object.
    Global(u32),
}

use Field::{Byte, Double, Float, Global, Half, Word};

/// The two global floats every SFX object's constructor clears.
const G0: Field = Global(0x8308_3CC0);
const G1: Field = Global(0x8308_3CC4);

/// Make `fields`' stores on `this` in order (`zero`: the word at `ZERO`).
fn put(g: &mut Guest, this: u32, zero: u32, fields: &[Field]) -> Result<()> {
    for field in fields {
        match *field {
            Word(offset, value) => g.set_u32(this.wrapping_add(offset), value)?,
            Half(offset) => g.set_u16(this.wrapping_add(offset), 0)?,
            Byte(offset, value) => g.set_u8(this.wrapping_add(offset), value)?,
            Double(offset) => g.set_u64(this.wrapping_add(offset), 0)?,
            Float(offset) => g.set_u32(this.wrapping_add(offset), zero)?,
            Global(at) => g.set_u32(at, zero)?,
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- the factories

/// A factory's object size, name (as `lis`/`addi` leave it), class record (the current-heap word at
/// `+4`) and the stores of its inlined constructor.
struct Factory {
    size: u64,
    name: u64,
    class: u32,
    fields: &'static [Field],
}

/// For the factories below: with `kind` 0 (low word) the object comes from the state heap by name
/// (`sub_828AAE90(size, [0x83036220], name, 1)`), otherwise from the current heap
/// (`sub_824ADC48(size, [class + 4])`). A null object (low word) is 0; otherwise the constructor's
/// stores are made and it is the answer (all 64 bits).
fn make_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64, factory: &Factory) -> Result<u64> {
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
    put(g, object as u32, zero, factory.fields)?;
    Ok(object)
}

const PEDESTRIAN_PHYSICS: Factory = Factory {
    size: 0xA0,
    name: 0xFFFF_FFFF_8224_9C74,
    class: 0x8302_CFE0,
    fields: &[
        Float(0x88), Float(0x8C), Half(0x14), Float(0x80), Word(0x10, 0), G0, Word(0xC, 0), G1, Word(4, 0), Byte(8, 0),
        Word(0, 0x822F_BF88), Word(0x1C, 0), Word(0x20, 0), Word(0x90, 1), Byte(0x84, 0), Byte(0x85, 0),
    ],
};
const TRAFFIC_HORN: Factory = Factory {
    size: 0x40,
    name: 0xFFFF_FFFF_8224_A398,
    class: 0x8302_D1B0,
    fields: &[
        Half(0x14), Word(0x10, 0), Word(0xC, 0), G0, Word(0, 0x822F_CBF0), G1, Word(4, 0), Byte(8, 0), Word(0x30, NO_FIELD),
        Word(0x2C, 0), Word(0x34, 0), Word(0x38, 0), Word(0x24, 0), Word(0x28, 0), Word(0x3C, 0),
    ],
};
const CLOTHING: Factory = Factory {
    size: 0x40,
    name: 0xFFFF_FFFF_8224_A494,
    class: 0x8302_D210,
    fields: &[
        Half(0x14), G0, Word(0x10, 0), G1, Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_CD10), Word(0x1C, 0),
        Word(0x20, 0), Byte(0x24, 0), Word(0x28, 0), Word(0x2C, 0), Word(0x30, 0), Word(0x34, 0), Byte(0x38, 0), Word(0x3C, 0),
    ],
};
const HAND_GRABS: Factory = Factory {
    size: 0x38,
    name: 0xFFFF_FFFF_8224_A724,
    class: 0x8302_D2E0,
    fields: &[
        Half(0x14), G0, Word(0x10, 0), G1, Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_C8D8), Word(0x1C, 0),
        Word(0x28, 0), Word(0x2C, 0), Word(0x30, 0), Byte(0x24, 0), Byte(0x25, 0), Byte(0x26, 0), Word(0x34, 0x8F),
    ],
};
const TAKEDOWN: Factory = Factory {
    size: 0x38,
    name: 0xFFFF_FFFF_8224_A858,
    class: 0x8302_D370,
    fields: &[
        Half(0x14), G0, Word(0x10, 0), G1, Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_CA88), Word(0x1C, 0),
        Word(0x20, 0), Byte(0x24, 0), Byte(0x25, 0), Word(0x28, 0), Word(0x2C, 0), Word(0x30, 0), Byte(0x34, 0),
    ],
};
const TRAFFIC_CAR_PHYSICS: Factory = Factory {
    size: 0xC0,
    name: 0xFFFF_FFFF_8224_9C0C,
    class: 0x8302_CFC0,
    fields: &[
        Float(0x90), Half(0x14), Float(0x94), Word(0x10, 0), Float(0x98), Word(0xC, 0), Float(0xB0), Word(4, 0), G0,
        Byte(8, 0), G1, Word(0, 0x822F_C46C), Word(0x9C, 0), Word(0xA0, 0), Word(0x28, 0),
    ],
};
const CAMERA_MAN: Factory = Factory {
    size: 0x4C,
    name: 0xFFFF_FFFF_8224_A1C4,
    class: 0x8302_D140,
    fields: &[
        Float(0x34), Half(0x14), Float(0x3C), Word(0x10, 0), Float(0x40), Word(0xC, 0), Float(0x44), Word(4, 0), G0,
        Byte(8, 0), G1, Word(0, 0x822F_D070), Byte(0x38, 0), Word(0x48, 0),
    ],
};
const DROP_IN: Factory = Factory {
    size: 0x30,
    name: 0xFFFF_FFFF_8224_A878,
    class: 0x8302_D380,
    fields: &[
        Half(0x14), G0, Word(0x10, 0), G1, Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_CAD0), Word(0x1C, 0),
        Word(0x20, 0), Byte(0x24, 0), Byte(0x25, 0), Word(0x28, 0), Word(0x2C, 0),
    ],
};
const OBJECT_INSTANCE: Factory = Factory {
    size: 0x28,
    name: 0xFFFF_FFFF_8224_A750,
    class: 0x8302_D2F0,
    fields: &[Half(0x14), G0, Word(0x10, 0), G1, Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_C920), Word(0x20, 0), Byte(0x24, 0)],
};
const EMITTER: Factory = Factory {
    size: 0x30,
    name: 0xFFFF_FFFF_8224_A4B4,
    class: 0x8302_D220,
    fields: &[
        Float(0x2C), Half(0x14), G0, Word(0x10, 0), G1, Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_CD58),
        Word(0x1C, 0), Word(0x20, 0), Word(0x24, 0), Word(0x28, 0),
    ],
};

/// `sub_824B2FC8(kind)`: `SFXCTL_PedestrianPhysics`' factory (0xA0 bytes, vtable `0x822FBF88`).
pub(crate) fn new_pedestrian_physics(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &PEDESTRIAN_PHYSICS)
}

/// `sub_824D6BE8(kind)`: `SFXObj_TrafficHorn`'s factory (0x40 bytes, vtable `0x822FCBF0`, `+0x30`
/// the zero block).
pub(crate) fn new_traffic_horn(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &TRAFFIC_HORN)
}

/// `sub_824DB908(kind)`: `SFXObj_Clothing`'s factory (0x40 bytes, vtable `0x822FCD10`).
pub(crate) fn new_clothing(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &CLOTHING)
}

/// `sub_824EC1A0(kind)`: `SFXObj_HandGrabs`' factory (0x38 bytes, vtable `0x822FC8D8`, `+0x34` 0x8F).
pub(crate) fn new_hand_grabs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &HAND_GRABS)
}

/// `sub_824EF630(kind)`: `SFXObj_Takedown`'s factory (0x38 bytes, vtable `0x822FCA88`).
pub(crate) fn new_takedown(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &TAKEDOWN)
}

/// `sub_824B2770(kind)`: `SFXCTL_TrafficCarPhysics`' factory (0xC0 bytes, vtable `0x822FC46C`).
pub(crate) fn new_traffic_car_physics(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &TRAFFIC_CAR_PHYSICS)
}

/// `sub_824D0518(kind)`: `SFXObj_CameraMan`'s factory (0x4C bytes, vtable `0x822FD070`).
pub(crate) fn new_camera_man(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &CAMERA_MAN)
}

/// `sub_824F03B8(kind)`: `SFXObj_DropIn`'s factory (0x30 bytes, vtable `0x822FCAD0`).
pub(crate) fn new_drop_in(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &DROP_IN)
}

/// `sub_824ED0A0(kind)`: `SFXObj_ObjectInstance`'s factory (0x28 bytes, vtable `0x822FC920`).
pub(crate) fn new_object_instance(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &OBJECT_INSTANCE)
}

/// `sub_824DCBF8(kind)`: `SFXObj_Emitter`'s factory (0x30 bytes, vtable `0x822FCD58`).
pub(crate) fn new_emitter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64) -> Result<u64> {
    make_object(cpu, g, game, kind, &EMITTER)
}

// ---------------------------------------------------------------- attribute tables

/// The field `key` of `collection` (`sub_82B72420(collection, key, 0)`), or [`NO_FIELD`] when it has
/// none or the collection is null (low word); with what r3 holds after (the lookup's answer, or the
/// collection).
fn field_of(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, collection: u64, key: u64) -> Result<(u32, u64)> {
    if collection as u32 == 0 {
        return Ok((NO_FIELD, collection));
    }
    let found = call(cpu, g, game, FIELD_OF, frame, &[collection, key, 0])?;
    Ok((if found as u32 == 0 { NO_FIELD } else { found as u32 }, found))
}

/// [`field_of`] the collection `[[[ATTRIB_CACHE] + slot]]`, read afresh.
fn cached_field(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, slot: u32, key: u64) -> Result<(u32, u64)> {
    let collection = g.u32(g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(slot))?)?;
    field_of(cpu, g, game, frame, u64::from(collection), key)
}

/// Each `(offset, key)` of `table`: the word of [`cached_field`]`(slot, key)` into `this + offset`
/// (`lwz`/`stw` or `lfs`/`stfs`, a bit copy either way). Returns what r3 last held.
fn copy_fields(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this: u32, slot: u32, table: &[(u32, u64)]) -> Result<u64> {
    let mut left = 0;
    for &(offset, key) in table {
        let (at, r3) = cached_field(cpu, g, game, frame, slot, key)?;
        let word = g.u32(at)?;
        g.set_u32(this.wrapping_add(offset), word)?;
        left = r3;
    }
    Ok(left)
}

/// `SFXObj_Contacts`' attributes (collection slot `0x24`): (offset, key).
const CONTACTS: &[(u32, u64)] = &[
    (0x128, 0xAFA4_B509_0F1B_CF36), (0x12C, 0x0096_0FED_B3EF_EE9C), (0x130, 0xD120_03A6_0E98_7B9D),
    (0x134, 0xFA2A_A5A0_C048_1D00), (0x138, 0x3695_327C_FB5E_1AC3), (0x13C, 0x35FE_E8A9_5523_D812),
    (0x140, 0x076E_9081_CA17_59E9), (0x144, 0xDF53_9915_EB7E_883E), (0x148, 0x8E30_25BA_A686_F721),
    (0x14C, 0x504D_3B73_5059_72D4), (0x150, 0x08B0_4D2D_8F89_B9A7),
];
/// `SFXObj_SkateBoard`'s attributes (collection slot `0x84`).
const SKATEBOARD: &[(u32, u64)] = &[
    (0x5F0, 0x0D66_5393_E2ED_C605), (0x5F4, 0x28E7_0878_2445_747F), (0x5F8, 0xE64C_04ED_542D_ABC8),
    (0x5FC, 0xD900_C07B_E7C5_450F), (0x600, 0x88AA_96B0_8FD1_6914), (0x604, 0x3FFB_5107_C82B_A3E0),
    (0x608, 0xD3E8_894C_A25A_4F71), (0x60C, 0x55BE_B303_53F2_44A9), (0x610, 0x4551_6395_725E_D16B),
    (0x61C, 0x281A_501B_22B6_CCDF), (0x620, 0x54CD_E019_E31F_C04E), (0x624, 0x36AE_4181_7640_FE04),
    (0x628, 0x71EE_2731_3BD3_0F21), (0x62C, 0x437D_128B_5366_9C34), (0x630, 0x0288_5338_DD5D_7DCA),
    (0x6C0, 0x2055_BBF3_9C15_2FA9), (0x6C4, 0xF524_0AFA_DA3B_3FFC), (0x6C8, 0xF916_E153_393C_5F24),
    (0x6CC, 0x0A36_F907_3201_6D85),
];
/// `SFXObj_SenseOfSpeed`'s attributes (collection slot `0x84`); the third is an integer kept as a
/// single.
const SENSE_OF_SPEED: &[(u32, u64)] = &[
    (0x2C, 0xEB22_4272_A924_C135), (0x30, 0x1BBA_9174_BD1B_2D88), (0x84, 0x9BC1_3FA1_9CC4_DF00),
    (0x34, 0xF57A_74AF_D22A_D030), (0x38, 0x1227_5AA8_AC4A_63FB), (0x3C, 0x8B4D_ECD6_46B1_3210),
    (0x40, 0x73E9_A42D_88C5_1169), (0x88, 0x7508_154F_F73D_DCED), (0x8C, 0x1185_E9A6_9919_B051),
    (0x44, 0x3BDF_AC29_8128_131F), (0x48, 0x7BCB_09DF_227E_DDAC), (0x4C, 0x4381_FEC9_776F_5EC9),
    (0x50, 0xF7A8_067C_AE4C_51D3), (0x54, 0xD271_5B3A_D1BB_CDB5), (0x58, 0xC689_DD34_34BC_4170),
    (0x5C, 0x75F1_4A57_A506_E686), (0x60, 0x5F0E_3DDE_232C_2BF3),
];

/// `sub_824BBE40(this)`: `SFXObj_Contacts`' attributes, [`CONTACTS`] from the collection
/// `[[[ATTRIB_CACHE] + 0x24]]` ([`copy_fields`]). r3 is the last lookup's.
pub(crate) fn load_contacts_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    copy_fields(cpu, g, game, 0x70, this_raw as u32, 0x24, CONTACTS)
}

/// `sub_824CA938(this)`: `SFXObj_SkateBoard`'s attributes, [`SKATEBOARD`] from the collection
/// `[[[ATTRIB_CACHE] + 0x84]]` ([`copy_fields`]). r3 is the last lookup's.
pub(crate) fn load_skateboard_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    copy_fields(cpu, g, game, 0x70, this_raw as u32, 0x84, SKATEBOARD)
}

/// `sub_824E80D0(this)`: `SFXObj_SenseOfSpeed`'s attributes, [`SENSE_OF_SPEED`] from the collection
/// `[[[ATTRIB_CACHE] + 0x84]]`: words copied ([`copy_fields`]) but the third, an integer made a
/// single (`extsw`, `fcfid`, `frsp`), then the five words of field 0xD18D1174_735E5CDE at `+0x68`.
/// r3 is the last lookup's.
pub(crate) fn load_sense_of_speed_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let this = this_raw as u32;
    copy_fields(cpu, g, game, FRAME, this, 0x84, &SENSE_OF_SPEED[..2])?;
    let (offset, key) = SENSE_OF_SPEED[2];
    let (at, _) = cached_field(cpu, g, game, FRAME, 0x84, key)?;
    let word = g.u32(at)?;
    g.set_u32(this.wrapping_add(offset), fp::single_to_bits(fp::word_to_single(word)))?;
    copy_fields(cpu, g, game, FRAME, this, 0x84, &SENSE_OF_SPEED[3..])?;
    let (at, left) = cached_field(cpu, g, game, FRAME, 0x84, 0xD18D_1174_735E_5CDE)?;
    for k in 0..5 {
        let word = g.u32(at.wrapping_add(4 * k))?;
        g.set_u32(this.wrapping_add(0x68 + 4 * k), word)?;
    }
    Ok(left)
}

// ---------------------------------------------------------------- constructors

/// `sub_824B5418(this)`: `SFXCTL_DynamicObjectPhysics`' constructor (vtable `0x822FC364`). The 16
/// bytes at `+0x30` and at `+0x40` are `stvx128` stores of {0.0, 0.0, 0.0, 0} vectors built in the
/// red zone (frames are 16-byte aligned), each at its address with the low four bits cleared. r3 is
/// left as `this`.
pub(crate) fn construct_dynamic_object_physics(g: &mut Guest, this_raw: u64) -> Result<u64> {
    let this = this_raw as u32;
    let zero = g.u32(ZERO)?;
    put(g, this, zero, &[Half(0x14), Word(0, 0x822F_C364), Word(0x10, 0), Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0x20, 0), G0, G1])?;
    for offset in [0x30, 0x40] {
        let at = this.wrapping_add(offset) & !15;
        for (k, word) in [zero, zero, zero, 0].into_iter().enumerate() {
            g.set_u32(at.wrapping_add(4 * k as u32), word)?;
        }
    }
    put(g, this, zero, &[Byte(0x74, 0), Float(0x50), Word(0x78, 1), Float(0x54), Byte(0xA4, 0), Word(0xA0, 0), Word(0xA8, 5), Byte(0xB4, 0)])?;
    Ok(this_raw)
}

/// `sub_824B7CA8(this)`: `SFXObj_Contacts`' constructor (vtable `0x822FC698`): its fields cleared
/// (four 0x18-byte records from `+0x88` with `+8` 5 and `+0xC` 3 and their flags `+0x84..+0x87` set,
/// one more such record at `+0xE8`, eight words from `+0x104`), its attributes
/// ([`load_contacts_attributes`]) and the rest cleared; this.
pub(crate) fn construct_contacts(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let this = this_raw as u32;
    let zero = g.u32(ZERO)?;
    put(g, this, zero, &[
        Float(0x7C), Float(0x150), Float(0x154), Half(0x14), Float(0x1CC), Word(0x10, 0), Float(0x1D0), Word(0xC, 0),
        Float(0x1D4), Word(4, 0), Float(0x1EC), Byte(8, 0), Word(0, 0x822F_C698), G0, Word(0x1C, 0), G1, Word(0x34, 0),
        Word(0x38, 0), Word(0x60, 0), Byte(0x78, 0), Byte(0x79, 0), Byte(0x7A, 0), Byte(0x7B, 0), Word(0x80, 0), Byte(0x88, 0),
        Byte(0x158, 0), Word(0x16C, 0), Word(0x170, 0), Byte(0x1A4, 0), Byte(0x1A5, 0), Byte(0x1A6, 1), Word(0x1A8, 0),
        Byte(0x1AC, 0), Word(0x1B0, 0), Word(0x1C8, 0), Word(0x1D8, 0), Byte(0x1DC, 0), Byte(0x1E4, 0), Byte(0x1E5, 0),
        Word(0x1E8, 0), Word(0x1F0, 0), Byte(0x1F4, 0), Byte(0x1F5, 0), Byte(0x1F6, 0), Byte(0x1F7, 0), Word(0x54, 0),
        Word(0x5C, 0), Word(0x3C, 0), Word(0x40, 0), Word(0x44, 0), Word(0x48, 0), Word(0x4C, 0),
    ])?;
    for k in 0..4 {
        let record = this.wrapping_add(0x88 + 0x18 * k);
        put(g, record, zero, &[Word(4, 0), Word(0xC, 3), Word(8, 5), Word(0x10, 0), Word(0x14, 0), Word(0x18, 0)])?;
        g.set_u8(this.wrapping_add(0x84 + k), 1)?;
    }
    put(g, this, zero, &[
        Word(0xEC, 0), Word(0xF4, 3), Word(0xF0, 5), Word(0xF8, 0), Word(0xFC, 0), Word(0x100, 0), Word(0x24, 0),
        Word(0x28, 0), Word(0x2C, 0), Word(0x30, 0),
    ])?;
    for k in 0..8 {
        g.set_u32(this.wrapping_add(0x104 + 4 * k), 0)?;
    }
    put(g, this, zero, &[Float(0x124), Word(0x64, 0), Word(0x68, 0), Word(0x6C, 0)])?;
    for k in 0..2 {
        put(g, this, zero, &[Float(0x160 + 8 * k), Byte(0x15C + 8 * k, 0), Word(0x70 + 4 * k, 0)])?;
    }
    call(cpu, g, game, 0x824B_BE40, FRAME, &[this_raw])?;
    put(g, this, zero, &[
        Word(0x174, 0), Byte(0x178, 0), Word(0x184, 0), Byte(0x188, 0), Word(0x17C, 0), Byte(0x180, 0), Word(0x18C, 0),
        Byte(0x190, 0), Byte(0x194, 0), Byte(0x195, 0), Byte(0x196, 0), Byte(0x197, 0), Byte(0x198, 0), Byte(0x199, 0),
        Byte(0x19A, 0), Byte(0x19B, 0), Word(0x19C, 0), Word(0x1A0, 0), Word(0x1B4, 0), Word(0x1B8, 0), Word(0x1BC, 0),
        Word(0x1C0, 0), Word(0x1C4, 0),
    ])?;
    Ok(this_raw)
}

/// `sub_824C1198(this)`: `SFXObj_Cracks`' constructor (vtable `0x822FC6E0`): its fields cleared,
/// eight words of 0x7FFFFFFF from `+0x48`, the instance at `+0x24` pointed (`sub_82B6D218`) at the
/// default collection of class 0x7242F328_31ED3332 (0 without the class), `+0x6C` the single at
/// 0x82324510 (999.0) and `+0x70..+0x7C` 0x8F; this.
pub(crate) fn construct_cracks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let this = this_raw as u32;
    let zero = g.u32(ZERO)?;
    put(g, this, zero, &[
        Half(0x14), Word(0, 0x822F_C6E0), Word(0x10, 0), Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0x1C, 0),
        Word(0x28, NO_FIELD), Word(0x24, 0), Word(0x2C, 0), Word(0x30, 0), G0, Word(0x98, 0), G1, Word(0x34, 0),
        Word(0x38, 0), Word(0x3C, 0), Word(0x40, 0),
    ])?;
    for k in 0..8 {
        g.set_u32(this.wrapping_add(0x48 + 4 * k), 0x7FFF_FFFF)?;
    }
    let database = g.u32(DATABASE)?;
    let class = call(cpu, g, game, CLASS_OF, FRAME, &[u64::from(database), 0x7242_F328_31ED_3332])?;
    let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, COLLECTION_OF, FRAME, &[class, DEFAULT_KEY])? };
    call(cpu, g, game, POINT_AT, FRAME, &[this_raw.wrapping_add(0x24), collection])?;
    g.set_u32(this.wrapping_add(0x68), zero)?;
    let ceiling = g.u32(0x8232_4510)?;
    put(g, this, zero, &[
        Word(0x6C, ceiling), Word(0x70, 0x8F), Word(0x74, 0x8F), Word(0x78, 0x8F), Word(0x7C, 0x8F), Byte(0x80, 0),
        Word(0x84, 0), Word(0x88, 0), Word(0x8C, 0), Word(0x90, 0), Word(0x94, 0),
    ])?;
    Ok(this_raw)
}

/// `SFXObj_SkateBoard`'s sound slots: (key, first slot) for `sub_824C5BF8(this, key, slot, slot + 1)`.
const SOUND_SLOTS: [(u64, u64); 13] = [
    (0x7EB8_015B_4C02_405E, 0), (0x943B_1CB0_5BA9_A6BA, 0xE), (0x7C59_12FC_2DAB_F98C, 4), (0xDC10_09D5_0E32_7F8F, 0x12),
    (0xB303_AED8_2415_30E2, 0xA), (0x863C_58AC_34BA_D599, 0x18), (0x0372_1D0F_A99A_03C8, 2), (0xB29F_ADBB_BC2F_39C2, 0x10),
    (0xFFB5_E3E6_2E0B_4943, 6), (0x607A_6BC3_D427_DA49, 0x14), (0x1C9C_52CC_0E1C_D4CF, 0xC), (0x7947_A259_F181_FDB4, 8),
    (0x382B_1263_6ED9_D8DA, 0x16),
];
/// Its patch banks: (index, name as `lis`/`addi` leave it): `PatchBank_Objects`, `_RocksBounce`,
/// `_Rolling_Surfaces`, `_SpiderCracks`.
const PATCH_BANKS: [(u64, u64); 4] = [
    (0x1D, 0xFFFF_FFFF_8224_A028), (0x1E, 0xFFFF_FFFF_8224_A04C), (0x1F, 0xFFFF_FFFF_8224_A074), (0x20, 0xFFFF_FFFF_8224_A0A0),
];

/// `sub_824C5058(this)`: `SFXObj_SkateBoard`'s constructor (vtable `0x822FC770`): 36 records
/// {0, NO_FIELD, 0, 0} from `+0xB8`, five channel sets cleared (`sub_8248D368` at `+0x390`, `+0x40C`,
/// `+0x53C`, `+0x644`, `+0x6E0`, each with its flag byte), the board's chain (`sub_824C8798`), the
/// thirteen [`SOUND_SLOTS`], the four [`PATCH_BANKS`] (`sub_828DC158([0x830CFDCC], name, 3, index,
/// 1, 0)`), its attributes ([`load_skateboard_attributes`]) and `+0x618` 1.0; this.
pub(crate) fn construct_skateboard(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let this = this_raw as u32;
    let zero = g.u32(ZERO)?;
    put(g, this, zero, &[Half(0x14), G0, G1, Word(0x10, 0), Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_C770), Word(0x1C, 0)])?;
    for k in 0..36 {
        put(g, this.wrapping_add(0xB8 + 0x10 * k), zero, &[Word(4, NO_FIELD), Word(0, 0), Word(8, 0), Word(0xC, 0)])?;
    }
    call(cpu, g, game, CLEAR_CHANNELS, FRAME, &[this_raw.wrapping_add(0x390)])?;
    g.set_u8(this.wrapping_add(0x408), 1)?;
    call(cpu, g, game, CLEAR_CHANNELS, FRAME, &[this_raw.wrapping_add(0x40C)])?;
    g.set_u8(this.wrapping_add(0x484), 1)?;
    call(cpu, g, game, CLEAR_CHANNELS, FRAME, &[this_raw.wrapping_add(0x53C)])?;
    put(g, this, zero, &[Byte(0x5B4, 1), Float(0x5E4), Float(0x5E8), Word(0x5DC, 0), Byte(0x5E0, 0), Byte(0x5E1, 0), Word(0x5EC, 0)])?;
    // `sub_8248D368` keeps r3: the flag byte and the next set are taken from it.
    let mut set = this_raw.wrapping_add(0x644);
    for _ in 0..2 {
        set = call(cpu, g, game, CLEAR_CHANNELS, FRAME, &[set])?;
        g.set_u8((set as u32).wrapping_add(0x78), 1)?;
        set = set.wrapping_add(0x9C);
    }
    put(g, this, zero, &[
        Float(0x76C), Word(0x75C, 0), Word(0x764, 0), Word(0x768, 0), Word(0x498, 0), Word(0x49C, 0), Word(0x4A0, 0),
        Word(0x4A4, 0), Word(0x508, 0), Word(0x50C, 0), Byte(0x510, 0), Word(0x514, 0),
    ])?;
    call(cpu, g, game, 0x824C_8798, FRAME, &[this_raw])?;
    for (key, slot) in SOUND_SLOTS {
        call(cpu, g, game, 0x824C_5BF8, FRAME, &[this_raw, key, slot, slot + 1])?;
    }
    for (index, name) in PATCH_BANKS {
        let banks = g.u32(BANKS)?;
        call(cpu, g, game, LOAD_BANK, FRAME, &[u64::from(banks), name, 3, index, 1, 0])?;
    }
    put(g, this, zero, &[Word(0x518, 0), Word(0x51C, 0)])?;
    for k in 0..2 {
        put(g, this, zero, &[Word(0x520 + 4 * k, 0), Byte(0x530 + k, 0), Word(0x5D0 + 4 * k, 0), Byte(0x5D8 + k, 0)])?;
    }
    g.set_u32(this.wrapping_add(0x534), 0)?;
    call(cpu, g, game, 0x824C_A938, FRAME, &[this_raw])?;
    let one = g.u32(ONE)?;
    g.set_u32(this.wrapping_add(0x618), one)?;
    Ok(this_raw)
}

/// `SFXObj_Wheels`' four named files: (field key of the wheels collection, the
/// `data\audio/wheels.big|%s` format, as `lis`/`addi` leave it).
const WHEEL_FILES: [(u64, u64); 4] = [
    (0x044F_B3EC_B9FC_B35F, 0xFFFF_FFFF_8224_A118), (0x2431_17D2_CD2E_DC70, 0xFFFF_FFFF_8224_A134),
    (0x82F1_E6D5_A030_0576, 0xFFFF_FFFF_8224_A150), (0x6CD2_B3AB_6ACF_77C4, 0xFFFF_FFFF_8224_A16C),
];

/// `sub_824CD6F8(this)`: `SFXObj_Wheels`' constructor (vtable `0x822FC848`): its fields cleared, then
/// [`WHEEL_FILES`] named from fields of the collection `[[[ATTRIB_CACHE] + 0x50]]` (sprintf into the
/// frame): two banks (`sub_828DC158([0x830CFDCC], name, 4, 0 or 1, 0, 0)`) at `+0x24`/`+0x28` and two
/// whole files (`sub_8298ED88(name, [0x830CFDBC] + 0x70, 0, 1, 0x10)`) at `+0x2C`/`+0x30`; two more
/// fields at `+0x34`/`+0x38`, then the bus graph (`sub_824CE108`); this.
pub(crate) fn construct_wheels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x190;
    let this = this_raw as u32;
    let zero = g.u32(ZERO)?;
    put(g, this, zero, &[
        Half(0x14), G0, G1, Word(0x10, 0), Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_C848), Word(0x1C, 0),
        Byte(0x3C, 0), Byte(0x3D, 0), Byte(0x3E, 0), Word(0x40, 0), Word(0x44, 0),
    ])?;
    for k in 0..2 {
        put(g, this, zero, &[Word(0x24 + 4 * k, 0), Word(0x2C + 4 * k, 0), Float(0x34 + 4 * k)])?;
    }
    for k in 0..3 {
        put(g, this, zero, &[Word(0x48 + 4 * k, 0), Word(0x54 + 4 * k, 0)])?;
    }
    let name = cpu.r[1].wrapping_sub(u64::from(FRAME)).wrapping_add(0x50);
    for (k, (key, format)) in WHEEL_FILES.into_iter().enumerate() {
        let (at, _) = cached_field(cpu, g, game, FRAME, 0x50, key)?;
        let value = g.u32(at)?;
        call(cpu, g, game, SPRINTF, FRAME, &[name, format, u64::from(value)])?;
        let handle = if k < 2 {
            let banks = g.u32(BANKS)?;
            call(cpu, g, game, LOAD_BANK, FRAME, &[u64::from(banks), name, 4, k as u64, 0, 0])?
        } else {
            let files = g.u32(FILES)?;
            call(cpu, g, game, LOAD_FILE, FRAME, &[name, u64::from(files).wrapping_add(0x70), 0, 1, 0x10])?
        };
        g.set_u32(this.wrapping_add(0x24 + 4 * k as u32), handle as u32)?;
    }
    copy_fields(cpu, g, game, FRAME, this, 0x50, &[(0x34, 0xFD87_4514_FD49_261E), (0x38, 0x8CC3_1309_D10F_1763)])?;
    call(cpu, g, game, 0x824C_E108, FRAME, &[this_raw])?;
    Ok(this_raw)
}

/// `sub_824D30A0(this)`: `SFXObj_Ambience`'s constructor (vtable `0x822FC290`): its fields cleared
/// (an empty list at `+0x54`, `+0x68` 1.0, `+0x6C` -1), its info table ([`load_ambience_info`]) and
/// crossfades ([`load_crossfades`]); then, under the file system's lock (the hooks at `+0x54`/`+0x58`
/// of `[[0x830CFDBC] + 8]`, else its critical section at `+0x60`), the item block
/// `sub_82B47910('Amb0', 1, 0x80000, 10, [[0x830CFDBC] + 8], 0x20000)` at `+0x1C`; and
/// `sub_824D4C50(this)`; this.
pub(crate) fn construct_ambience(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let this = this_raw as u32;
    let (zero, one) = (g.u32(ZERO)?, g.u32(ONE)?);
    let list = this.wrapping_add(0x54);
    put(g, this, zero, &[
        Half(0x14), Float(0x44), Float(0x48), Word(0x10, 0), Word(0xC, 0), Word(4, 0), Byte(8, 0), Word(0, 0x822F_C290), G0,
        Word(0x20, 0), G1, Word(0x24, 0), Word(0x2C, 0), Double(0x30), Word(0x3C, 0), Word(0x40, 0), Word(0x4C, 0),
        Word(0x54, 0), Word(0x58, 0), Word(0x54, list), Word(0x5C, 0), Word(0x58, list), Word(0x68, one), Float(0x74),
        Word(0x64, 0), Word(0x6C, u32::MAX), Word(0x70, 0), Double(0x78),
    ])?;
    call(cpu, g, game, 0x824D_4630, FRAME, &[this_raw])?;
    call(cpu, g, game, 0x824D_47D8, FRAME, &[this_raw])?;
    // The lock hooks get the registers as they are (r3 is the last callee's).
    let system = g.u32(g.u32(FILES)?.wrapping_add(8))?;
    let lock = g.u32(system.wrapping_add(0x54))?;
    if lock == 0 {
        let section = g.u32(system.wrapping_add(0x60))?;
        call(cpu, g, game, ENTER, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, lock, FRAME, &[])?;
    }
    let holder = g.u32(g.u32(FILES)?.wrapping_add(8))?;
    let block = call(cpu, g, game, MAKE_ITEM_BLOCK, FRAME, &[0x416D_6230, 1, 0x8_0000, 0xA, u64::from(holder), 0x2_0000])?;
    g.set_u32(this.wrapping_add(0x1C), block as u32)?;
    let system = g.u32(g.u32(FILES)?.wrapping_add(8))?;
    let unlock = g.u32(system.wrapping_add(0x58))?;
    if unlock == 0 {
        let section = g.u32(system.wrapping_add(0x60))?;
        call(cpu, g, game, LEAVE, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, unlock, FRAME, &[])?;
    }
    call(cpu, g, game, 0x824D_4C50, FRAME, &[this_raw])?;
    Ok(this_raw)
}

/// `sub_824D4630(this)`: the ambience's info table. `data\audio/ambienceresident.big` is read whole
/// (`sub_8298ED88(path, [0x830CFDBC] + 0x70, 0, 1, 0x10)`, `+0x20`) and walked as an archive in the
/// frame (`sub_82A81F00`; its end `+4` is the block plus `sub_82A81FA8` of it). Its entry count goes
/// to `+0x24` and the count + 16 to `+0x28`; that many 0x34-byte entries
/// (`sub_828AAC28(n * 0x34, [0x83036220], "AmbienceInfo", 1)`, -1 bytes past 0x4EC4EC4) to `+0x2C`.
/// Each entry gets the block plus its offset (`sub_82A82708`), its name (`sub_82A82800` into the
/// frame, the last character and the terminator replaced by the two bytes at 0x8224A314) from `+4`,
/// the number its first two characters spell (`sub_82F4DEC0`) at `+0x24`, `+0x28` 0 and `+0x2C` 1.
/// r3 is the last callee's.
pub(crate) fn load_ambience_info(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x1C0;
    let this = this_raw as u32;
    let frame = cpu.r[1].wrapping_sub(u64::from(FRAME));
    let (offset_at, size_at, archive, text) = (frame.wrapping_add(0x50), frame.wrapping_add(0x58), frame.wrapping_add(0x60), frame.wrapping_add(0x80));
    let files = g.u32(FILES)?;
    let block = call(cpu, g, game, LOAD_FILE, FRAME, &[0xFFFF_FFFF_8224_A2E4, u64::from(files).wrapping_add(0x70), 0, 1, 0x10])?;
    g.set_u32(this.wrapping_add(0x20), block as u32)?;
    g.set_u32((archive as u32).wrapping_add(4), 0)?;
    call(cpu, g, game, ATTACH_ARCHIVE, FRAME, &[archive, block])?;
    let length = call(cpu, g, game, BLOCK_LENGTH, FRAME, &[block])?;
    g.set_u32((archive as u32).wrapping_add(4), length.wrapping_add(block) as u32)?;
    let count = call(cpu, g, game, ARCHIVE_COUNT, FRAME, &[archive])?;
    let slots = count.wrapping_add(0x10);
    g.set_u32(this.wrapping_add(0x24), count as u32)?;
    g.set_u32(this.wrapping_add(0x28), slots as u32)?;
    let bytes = if slots as u32 > 0x04EC_4EC4 { u64::MAX } else { slots.wrapping_mul(0x34) };
    let heap = g.u32(STATE_HEAP)?;
    let mut left = call(cpu, g, game, ALLOC_IN_FLAGGED, FRAME, &[bytes, u64::from(heap), 0xFFFF_FFFF_8224_A304, 1])?;
    g.set_u32(this.wrapping_add(0x2C), left as u32)?;
    if g.u32(this.wrapping_add(0x24))? as i32 <= 0 {
        return Ok(left);
    }
    let name = text as u32;
    let mut index = 0u64;
    loop {
        let entry_at = (index as u32).wrapping_mul(0x34);
        g.set_u64(offset_at as u32, 0)?;
        g.set_u64(size_at as u32, 0)?;
        call(cpu, g, game, ENTRY_PAIR, FRAME, &[archive, index, offset_at, size_at])?;
        let block = g.u32(this.wrapping_add(0x20))?;
        let offset = g.u64(offset_at as u32)?;
        let array = g.u32(this.wrapping_add(0x2C))?;
        g.set_u32(array.wrapping_add(entry_at), (offset as u32).wrapping_add(block))?;
        call(cpu, g, game, ARCHIVE_PATH, FRAME, &[archive, index, text])?;
        let mut end = name;
        while g.u8(end)? != 0 {
            end = end.wrapping_add(1);
        }
        let suffix = g.u16(0x8224_A314)?;
        g.set_u16(end.wrapping_sub(1), suffix)?;
        let (mut from, mut to) = (name, g.u32(this.wrapping_add(0x2C))?.wrapping_add(entry_at).wrapping_add(4));
        loop {
            let byte = g.u8(from)?;
            g.set_u8(to, byte)?;
            if byte == 0 {
                break;
            }
            from = from.wrapping_add(1);
            to = to.wrapping_add(1);
        }
        g.set_u8(name.wrapping_add(2), 0)?;
        left = call(cpu, g, game, TO_INT, FRAME, &[text])?;
        let entry = g.u32(this.wrapping_add(0x2C))?.wrapping_add(entry_at);
        g.set_u32(entry.wrapping_add(0x24), left as u32)?;
        let entry = g.u32(this.wrapping_add(0x2C))?.wrapping_add(entry_at);
        g.set_u8(entry.wrapping_add(0x28), 0)?;
        let entry = g.u32(this.wrapping_add(0x2C))?.wrapping_add(entry_at);
        g.set_u32(entry.wrapping_add(0x2C), 1)?;
        index += 1;
        if index as u32 as i32 >= g.u32(this.wrapping_add(0x24))? as i32 {
            return Ok(left);
        }
    }
}

/// The class of the ambience crossfade collections, and `"AmbienceCrossfade"` as `lis`/`addi` leave it.
const CROSSFADE_CLASS: u64 = 0x5FD3_F641_DB66_DF9A;
const CROSSFADE_NAME: u64 = 0xFFFF_FFFF_8224_A320;
/// The crossfade fields: a doubleword at `+0` (looked up twice), one at `+8`, words at `+0x10` and
/// `+0x14` (the last also the ambience's `+0x68`).
const FADE_KEYS: [u64; 4] = [0xF304_1C27_2479_768A, 0x9124_706D_B04F_6C30, 0x6935_9D81_6F00_54B7, 0x875B_A753_41DC_8391];

/// The `lwarx`/`stwcx.` increment of a collection's reference count (`+4`): on the one guest thread,
/// a load and a store.
fn add_reference(g: &mut Guest, collection: u32) -> Result<()> {
    let count = g.u32(collection.wrapping_add(4))?;
    g.set_u32(collection.wrapping_add(4), count.wrapping_add(1))
}

/// `sub_824D47D8(this)`: the ambience's crossfades. The keys of the crossfade collections
/// (`sub_828DA2C8(class, the name id of "default", &keys)`, an 8-byte-key vector in the frame) each
/// give, with the collection counted up while it is used: a 0x18-byte record from the state heap's
/// board allocator (virtual 2, "AmbienceCrossfade"; `+0x14` 1.0, the rest cleared, then the
/// [`FADE_KEYS`] fields) pushed onto the list at `+0x54` in a 12-byte node from the board allocator
/// `+0x5F4`. Then `+0x64` and `+0x68` from the class's default collection, and the keys' block goes
/// back to the board allocator `+0x588` (virtual 3). r3 is the last callee's.
pub(crate) fn load_crossfades(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xF0;
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(0x64), 0)?;
    let keys = cpu.r[1].wrapping_sub(u64::from(FRAME)).wrapping_add(0x50);
    let vector = keys as u32;
    for k in 0..3 {
        g.set_u32(vector.wrapping_add(4 * k), 0)?;
    }
    let default = call(cpu, g, game, NAME_ID, FRAME, &[0xFFFF_FFFF_8224_A318, 7])?;
    call(cpu, g, game, COLLECT_KEYS, FRAME, &[CROSSFADE_CLASS, default, keys])?;
    let (first, last) = (g.u32(vector)?, g.u32(vector.wrapping_add(4))?);
    if first != last {
        let one = g.u32(ONE)?;
        let mut cursor = first;
        loop {
            let database = g.u32(DATABASE)?;
            let key = g.u64(cursor)?;
            let class = call(cpu, g, game, CLASS_OF, FRAME, &[u64::from(database), CROSSFADE_CLASS])?;
            let collection = if class as u32 == 0 {
                0
            } else {
                let found = call(cpu, g, game, COLLECTION_OF, FRAME, &[class, key])?;
                if found as u32 != 0 {
                    add_reference(g, found as u32)?;
                }
                found
            };
            let mut board = g.u32(BOARD)?;
            let heap = g.u32(STATE_HEAP)?;
            if board == 0 {
                call(cpu, g, game, MAKE_BOARD, FRAME, &[])?;
                board = g.u32(BOARD)?;
            }
            let table = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
            let allocator = u64::from(table).wrapping_add(u64::from(heap).wrapping_mul(0x6C)).wrapping_add(0xC);
            let allocate = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
            let record = call(cpu, g, game, allocate, FRAME, &[allocator, 0x18, CROSSFADE_NAME, 1])? as u32;
            g.set_u32(record.wrapping_add(0x14), one)?;
            g.set_u64(record, 0)?;
            g.set_u64(record.wrapping_add(8), 0)?;
            g.set_u32(record.wrapping_add(0x10), 0)?;
            // The first field is looked up twice; the first answer is only loaded.
            let (at, _) = field_of(cpu, g, game, FRAME, collection, FADE_KEYS[0])?;
            g.u64(at)?;
            if collection as u32 != 0 {
                for (k, key) in FADE_KEYS[..2].iter().enumerate() {
                    let found = call(cpu, g, game, FIELD_OF, FRAME, &[collection, *key, 0])? as u32;
                    if found != 0 {
                        let value = g.u64(found)?;
                        g.set_u64(record.wrapping_add(8 * k as u32), value)?;
                    }
                }
            }
            for (k, key) in FADE_KEYS[2..].iter().enumerate() {
                let (at, _) = field_of(cpu, g, game, FRAME, collection, *key)?;
                let word = g.u32(at)?;
                g.set_u32(record.wrapping_add(0x10 + 4 * k as u32), word)?;
            }
            let mut board = g.u32(BOARD)?;
            if board == 0 {
                call(cpu, g, game, MAKE_BOARD, FRAME, &[])?;
                board = g.u32(BOARD)?;
            }
            let table = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
            let allocator = u64::from(table).wrapping_add(0x5F4);
            let allocate = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
            let node = call(cpu, g, game, allocate, FRAME, &[allocator, 0xC, ALLOC_NAME, 1])? as u32;
            if node.wrapping_add(8) != 0 {
                g.set_u32(node.wrapping_add(8), record)?;
            }
            // push_back onto the counted list {next, prev, size} at `+0x54`.
            let anchor = this.wrapping_add(0x54);
            g.set_u32(node, anchor)?;
            let prev = g.u32(anchor.wrapping_add(4))?;
            g.set_u32(node.wrapping_add(4), prev)?;
            let prev = g.u32(anchor.wrapping_add(4))?;
            g.set_u32(prev, node)?;
            let size = g.u32(anchor.wrapping_add(8))?;
            g.set_u32(anchor.wrapping_add(4), node)?;
            g.set_u32(anchor.wrapping_add(8), size.wrapping_add(1))?;
            if collection as u32 != 0 {
                call(cpu, g, game, RELEASE, FRAME, &[collection])?;
            }
            cursor = cursor.wrapping_add(8);
            if cursor == last {
                break;
            }
        }
    }
    let database = g.u32(DATABASE)?;
    let class = call(cpu, g, game, CLASS_OF, FRAME, &[u64::from(database), CROSSFADE_CLASS])?;
    let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, COLLECTION_OF, FRAME, &[class, DEFAULT_KEY])? };
    if collection as u32 != 0 {
        add_reference(g, collection as u32)?;
    }
    for (offset, key) in [(0x64, 0xBA23_AD9B_AC04_6BAF), (0x68, FADE_KEYS[3])] {
        let (at, _) = field_of(cpu, g, game, FRAME, collection, key)?;
        let word = g.u32(at)?;
        g.set_u32(this.wrapping_add(offset), word)?;
    }
    // Without a collection r3 is left as the zero block's address (`lis`/`addi`, sign-extended).
    let mut left: u64 = 0xFFFF_FFFF_830D_0850;
    if collection as u32 != 0 {
        left = call(cpu, g, game, RELEASE, FRAME, &[collection])?;
    }
    if first != 0 {
        let table = g.u32(g.u32(g.u32(BOARD)?.wrapping_add(4))?.wrapping_add(0xC1B4))?;
        let size = g.u32(vector.wrapping_add(8))?.wrapping_sub(first) & !7;
        let allocator = u64::from(table).wrapping_add(0x588);
        let free = g.u32(g.u32(allocator as u32)?.wrapping_add(0xC))?;
        left = call(cpu, g, game, free, FRAME, &[allocator, u64::from(first), u64::from(size)])?;
    }
    Ok(left)
}

/// `SFXObj_Dynamic`'s banks, as `lis`/`addi` leave their names: `DMO_Starts`,
/// `Dynamics_Objects_Roll`, `_Slide_A`, `_Slide_B`.
const DYNAMIC_BANKS: [u64; 4] = [0xFFFF_FFFF_8224_A5A8, 0xFFFF_FFFF_8224_A5C4, 0xFFFF_FFFF_8224_A5EC, 0xFFFF_FFFF_8224_A614];

/// `sub_824E2498(this)`: `SFXObj_Dynamic`'s constructor (vtable `0x822FCE78`): its fields (the
/// singles at 0x8231A844, 0x82063B08, 0x82099270 and 0x82181B90 — 1.0, 3.0, 1.25, 0.4 — at `+0x11C`,
/// `+0x120`, `+0x12C`, `+0x134`; the rest set or cleared) and the four [`DYNAMIC_BANKS`]
/// (`sub_828DC158([0x830CFDCC], name, 15, 0..3, 1, 0)`); this.
pub(crate) fn construct_dynamic(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let this = this_raw as u32;
    let (one, three, five_quarters) = (g.u32(ONE)?, g.u32(0x8206_3B08)?, g.u32(0x8209_9270)?);
    g.set_u32(this.wrapping_add(0x11C), one)?;
    g.set_u32(this.wrapping_add(0x120), three)?;
    let (two_fifths, zero) = (g.u32(0x8218_1B90)?, g.u32(ZERO)?);
    put(g, this, zero, &[
        Word(0x12C, five_quarters), Word(0x134, two_fifths), G0, Half(0x14), G1, Word(0x10, 0), Word(0xC, 0), Word(4, 0),
        Byte(8, 0), Word(0, 0x822F_CE78), Word(0x24, 0), Word(0x28, 0), Word(0x2C, 0), Word(0x30, 0), Word(0x44, 0x8F),
        Word(0xFC, 0), Byte(0x118, 1), Word(0x124, 0xA), Byte(0x128, 1), Byte(0x130, 1), Word(0x138, 0), Byte(0x13C, 0),
        Double(0x140),
    ])?;
    for (index, name) in DYNAMIC_BANKS.into_iter().enumerate() {
        let banks = g.u32(BANKS)?;
        call(cpu, g, game, LOAD_BANK, FRAME, &[u64::from(banks), name, 0xF, index as u64, 1, 0])?;
    }
    g.set_u8(this.wrapping_add(0x34), 0)?;
    Ok(this_raw)
}
