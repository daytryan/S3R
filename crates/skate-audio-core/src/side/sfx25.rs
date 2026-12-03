//! Round 25 (file 25): the movable props' and the board player's remaining sound code. The three
//! large registered loop events (the sliding prop's 0x8C one and the skate prop's 0xCC rolling and
//! 0xDC sliding ones) and the skate prop's two 0x28 cue events; the sliding prop's loop start and
//! the props' loop stop; the skate prop's attribute load, rolling and sliding starts and stop; the
//! board player's prop key, surface and attribute load; and `SFXObj_TrafficWoosh`'s distance test.
//! Every `bl`, `bctrl` and tail `b` goes through [`call`] with the registers the callee reads; frame
//! words a callee reads (stack arguments) are written at the original's frame addresses, and stores
//! are made in the originals' order. `lfs`/`stfs` pairs are word copies (they move the bits). Float
//! branches follow the original: an unordered compare takes `ble`, `bge`, `bne` and none of `blt`, `bgt`, `beq`.

use super::leaves::{ATTRIB_CACHE, NO_FIELD, ROOT, ZERO};
use super::sfx4::{clamp, copy_block, held};
use super::{call, sfx3};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

const FIELD_OF: u32 = 0x82B7_2420;
const RELEASE: u32 = 0x82B6_9978;
const COLLECTION: u32 = 0x82B6_9B08;
const INSTANCE_REF: u32 = 0x82B6_CC78;
const LOCK: u32 = 0x82ED_FEC0;
const UNLOCK: u32 = 0x82ED_FF50;
const FILE_EVENT: u32 = 0x828E_2B48;
const FIND_TABLE: u32 = 0x828E_3250;
const ADD_EVENT: u32 = 0x828E_2AF0;
const ALLOC: u32 = 0x828E_2730;
const FREE: u32 = 0x828E_27B0;
const RUN_CALLBACKS: u32 = 0x828E_2C78;
const RELEASE_BANK: u32 = 0x828D_CE68;
const FREE_TREE: u32 = 0x8248_36B8;
const QUEUE_WHOOSH: u32 = 0x8248_8050;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
/// The prop binding and its default, the speed per mille, the skate prop's bank settings and the
/// whoosh field (round 23's).
const BIND_PROP: u32 = 0x824B_52A0;
const DEFAULT_PROP: u32 = 0x824B_5308;
const SPEED_PERMILLE: u32 = 0x824E_3810;
const BANK_SETTINGS: u32 = 0x824E_6B88;
const WHOOSH_FIELD: u32 = 0x824C_4EF8;
/// The handler a voice level command names (stored, not called here).
const SET_LEVEL: u32 = 0x82B4_63A8;
/// The event registry's lock, the world, the listener, the bank owner and the sound system.
const REGISTRY_LOCK: u32 = 0x8306_84F0;
const WORLD: u32 = 0x8308_3C38;
const LISTENER: u32 = 0x830C_FDD4;
const BANKS: u32 = 0x830C_FDCC;
const FILES: u32 = 0x830C_FDBC;
/// 1.0, 3.6 (m/s to km/h), 1000.0, 1024.0 and 1/32767.
const ONE: u32 = 0x8231_A844;
const KMH: u32 = 0x822F_8628;
const THOUSAND: u32 = 0x8225_6FE8;
const PITCH_SCALE: u32 = 0x822F_8EA4;
const PER_SHORT: u32 = 0x822F_8898;

// ---------------------------------------------------------------- shared steps

/// The `lwarx`/`stwcx.` increment of a collection's count (`+4`): on the one guest thread, a load
/// and a store.
fn add_reference(g: &mut Guest, collection: u32) -> Result<()> {
    let count = g.u32(collection.wrapping_add(4))?;
    g.set_u32(collection.wrapping_add(4), count.wrapping_add(1))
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

/// The event block at `this + slot`, when there is one: its callbacks run (`sub_828E2C78([block])`,
/// when that word is set), the block freed (`sub_828E27B0`) and the slot cleared.
fn drop_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, this: u32, slot: u32) -> Result<()> {
    let block = g.u32(this.wrapping_add(slot))?;
    if block == 0 {
        return Ok(());
    }
    let owner = g.u32(block)?;
    if owner != 0 {
        call(cpu, g, game, RUN_CALLBACKS, frame, &[u64::from(owner)])?;
    }
    call(cpu, g, game, FREE, frame, &[u64::from(block)])?;
    g.set_u32(this.wrapping_add(slot), 0)
}

// ---------------------------------------------------------------- registered event blocks

/// One store of an event constructor, in the original's order.
#[derive(Clone, Copy)]
enum Put {
    /// A constant word at an offset.
    Word(u32, u32),
    /// Argument register `r` held to `0..=limit` ([`clamp`]) at an offset.
    Arg(u32, usize, u32),
    /// `count` stack arguments from word `k` on (the caller's `sp + 0x54 + 8k`), each held to
    /// `0..=limit`, at the words from an offset.
    Stack(u32, u32, u32, u32),
}

use Put::{Arg, Stack, Word};

/// An event constructor (frame 0x90): `puts` made on `this` (r3), then the block filed in `table`
/// ([`register_event`]). Returns this.
fn construct_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, puts: &[Put], table: u64, entry: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let caller = cpu.r[1] as u32;
    for &put in puts {
        match put {
            Word(offset, word) => g.set_u32(this.wrapping_add(offset), word)?,
            Arg(offset, register, limit) => g.set_u32(this.wrapping_add(offset), clamp(cpu.r[register] as u32, limit))?,
            Stack(offset, first, count, limit) => {
                for k in 0..count {
                    let word = g.u32(caller.wrapping_add(0x54 + 8 * (first + k)))?;
                    g.set_u32(this.wrapping_add(offset + 4 * k), clamp(word, limit))?;
                }
            }
        }
    }
    register_event(cpu, g, game, FRAME, table, entry, this_raw)?;
    cpu.r[3] = this_raw;
    Ok(())
}

/// `sub_824B3F50`'s 0x8C block: r4/r5 to 0..1000, r6..r9 to 0x400, r10 to 0x7FFF, then 17 stack words
/// (0x1000, 0x7FFF, twelve 10000, three 0x7FFF).
const SLIDE_EVENT: &[Put] = &[
    Word(4, 0x7FFF), Word(8, 0), Word(0xC, 0x1000), Arg(0x10, 4, 1000), Word(0x18, 0), Word(0x14, 0x61A8), Word(0x1C, 0),
    Word(0x20, 0), Arg(0x24, 5, 1000), Word(0x28, 0), Word(0x2C, 0x7FFF), Word(0x30, 0x7FFF), Arg(0x34, 6, 0x400),
    Arg(0x38, 7, 0x400), Arg(0x3C, 8, 0x400), Arg(0x40, 9, 0x400), Arg(0x44, 10, 0x7FFF), Stack(0x48, 0, 1, 0x1000),
    Stack(0x4C, 1, 1, 0x7FFF), Stack(0x50, 2, 12, 0x2710), Stack(0x80, 14, 3, 0x7FFF),
];

/// `sub_824B4380`'s 0xCC block: r4/r5 to 0..1000, r6..r9 to 0x400, r10 to 0x7FFF, then 32 stack words
/// (0x1000, 0x7FFF, 23 × 10000, seven 0x7FFF).
const SKATE_ROLL_EVENT: &[Put] = &[
    Word(8, 0), Word(0xC, 0x1000), Word(4, 0x7FFF), Arg(0x10, 4, 1000), Word(0x18, 0), Word(0x14, 0x61A8), Word(0x1C, 0),
    Word(0x20, 0), Arg(0x24, 5, 1000), Word(0x28, 0), Word(0x2C, 0), Word(0x30, 0), Word(0x34, 0x1000), Arg(0x38, 6, 0x400),
    Arg(0x3C, 7, 0x400), Arg(0x40, 8, 0x400), Arg(0x44, 9, 0x400), Arg(0x48, 10, 0x7FFF), Stack(0x4C, 0, 1, 0x1000),
    Stack(0x50, 1, 1, 0x7FFF), Stack(0x54, 2, 23, 0x2710), Stack(0xB0, 25, 7, 0x7FFF),
];

/// `sub_824B49D0`'s 0xDC block: r4/r5 to 0..1000, r6..r10 to 0x400, then 33 stack words (0x7FFF,
/// 0x1000, 0x7FFF, 23 × 10000, seven 0x7FFF).
const SKATE_SLIDE_EVENT: &[Put] = &[
    Word(8, 0), Word(0xC, 0x1000), Word(4, 0x7FFF), Arg(0x10, 4, 1000), Word(0x18, 0), Word(0x14, 0x61A8), Word(0x1C, 0),
    Word(0x20, 0), Arg(0x24, 5, 1000), Word(0x28, 0), Word(0x2C, 0), Arg(0x30, 6, 0x400), Word(0x34, 0), Word(0x38, 0),
    Word(0x3C, 0), Word(0x40, 0), Word(0x44, 0x1000), Arg(0x48, 7, 0x400), Arg(0x4C, 8, 0x400), Arg(0x50, 9, 0x400),
    Arg(0x54, 10, 0x400), Stack(0x58, 0, 1, 0x7FFF), Stack(0x5C, 1, 1, 0x1000), Stack(0x60, 2, 1, 0x7FFF),
    Stack(0x64, 3, 23, 0x2710), Stack(0xC0, 26, 7, 0x7FFF),
];

/// The skate prop's 0x28 cue blocks (`sub_824B5058`, `sub_824B5148`): the kind (r4) to 0..1000.
const CUE_EVENT: &[Put] = &[
    Word(8, 0), Word(4, 0x7FFF), Word(0xC, 0x1000), Word(0x10, 0), Word(0x14, 0x61A8), Word(0x18, 0), Word(0x1C, 0),
    Word(0x20, 0), Arg(0x24, 4, 1000),
];

/// `sub_824B3F50(this, speed, a, b, c, d, e, f, ...)`: the sliding prop's 0x8C loop event: `+4`,
/// `+0x2C`, `+0x30` 0x7FFF, `+0xC` 0x1000, `+0x14` 25000, `+8`, `+0x18..+0x20`, `+0x28` 0; speed and
/// `a` held to 0..1000 at `+0x10`/`+0x24`, `b..e` to 0x400 at `+0x34..+0x40`, `f` to 0x7FFF at `+0x44`
/// and the 17 stack words at `+0x48..+0x88`; filed in the table 0x8302EF98. Returns this.
pub(crate) fn construct_slide_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    construct_event(cpu, g, game, SLIDE_EVENT, 0xFFFF_FFFF_8302_EF98, 0xFFFF_FFFF_8302_D614)
}

/// `sub_824B4380(this, level, a, b, c, d, e, f, ...)`: the skate prop's 0xCC rolling event: `+4`
/// 0x7FFF, `+0xC`/`+0x34` 0x1000, `+0x14` 25000, `+8`, `+0x18..+0x20`, `+0x28..+0x30` 0; level and
/// `a` held to 0..1000 at `+0x10`/`+0x24`, `b..e` to 0x400 at `+0x38..+0x44`, `f` to 0x7FFF at `+0x48`
/// and the 32 stack words at `+0x4C..+0xC8`; filed in the table 0x8302EFA0. Returns this.
pub(crate) fn construct_skate_roll_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    construct_event(cpu, g, game, SKATE_ROLL_EVENT, 0xFFFF_FFFF_8302_EFA0, 0xFFFF_FFFF_8302_D61C)
}

/// `sub_824B49D0(this, level, a, pitch, b, c, d, e, ...)`: the skate prop's 0xDC sliding event:
/// `+4` 0x7FFF, `+0xC`/`+0x44` 0x1000, `+0x14` 25000, `+8`, `+0x18..+0x20`, `+0x28`, `+0x2C`,
/// `+0x34..+0x40` 0; level and `a` held to 0..1000 at `+0x10`/`+0x24`, pitch to 0x400 at `+0x30`,
/// `b..e` to 0x400 at `+0x48..+0x54` and the 33 stack words at `+0x58..+0xD8`; filed in the table
/// 0x8302EFA8. Returns this.
pub(crate) fn construct_skate_slide_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    construct_event(cpu, g, game, SKATE_SLIDE_EVENT, 0xFFFF_FFFF_8302_EFA8, 0xFFFF_FFFF_8302_D624)
}

/// `sub_824B5058(this, kind)`: the skate prop's 0x28 rolling cue: `+4` 0x7FFF, `+0xC` 0x1000,
/// `+0x14` 25000, `+8`, `+0x10`, `+0x18..+0x20` 0, `+0x24` the kind held to 0..1000; filed in the
/// table 0x8302EFB0. Returns this.
pub(crate) fn construct_roll_cue(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    construct_event(cpu, g, game, CUE_EVENT, 0xFFFF_FFFF_8302_EFB0, 0xFFFF_FFFF_8302_D62C)
}

/// `sub_824B5148(this, kind)`: the skate prop's 0x28 sliding cue, as [`construct_roll_cue`] but
/// filed in the table 0x8302EFB8. Returns this.
pub(crate) fn construct_slide_cue(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    construct_event(cpu, g, game, CUE_EVENT, 0xFFFF_FFFF_8302_EFB8, 0xFFFF_FFFF_8302_D634)
}

// ---------------------------------------------------------------- the movable prop

/// `sub_824E2D90(this)`: the prop's sliding loop (no rolling flag): a 0x8C event (`sub_828E2730`,
/// [`construct_slide_event`] with the speed `sub_824E3810(this)`, `+0x3C`, `+0xA4..+0xB4` and the 17
/// words `+0xB8..+0xF8` as stack arguments at the frame's `+0x54 + 8k`) at `+0x30`, 0 when the
/// allocation fails.
pub(crate) fn start_prop_slide(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x150;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let speed = call(cpu, g, game, SPEED_PERMILLE, FRAME, &[this_raw])?;
    let block = call(cpu, g, game, ALLOC, FRAME, &[0x8C])?;
    if block as u32 == 0 {
        return g.set_u32(this.wrapping_add(0x30), 0);
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 0..17 {
        let word = g.u32(this.wrapping_add(0xB8 + 4 * k))?;
        g.set_u32(sp + 0x54 + 8 * k, word)?;
    }
    let mut args = [block, speed, 0, 0, 0, 0, 0, 0];
    for (k, offset) in [0x3C, 0xA4, 0xA8, 0xAC, 0xB0, 0xB4].into_iter().enumerate() {
        args[k + 2] = u64::from(g.u32(this.wrapping_add(offset))?);
    }
    let event = call(cpu, g, game, 0x824B_3F50, FRAME, &args)?;
    g.set_u32(this.wrapping_add(0x30), event as u32)
}

/// `sub_824E28D0(this)`: the prop's loops stop: the events at `+0x2C` and `+0x30` dropped
/// ([`drop_event`]).
pub(crate) fn stop_prop_loops(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    for slot in [0x2C, 0x30] {
        drop_event(cpu, g, game, FRAME, this, slot)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- the skate prop

/// `sub_824E6068`'s word copies from the attribute record (`from`, `to`), in its order.
const SKATE_PROP_WORDS: [(u32, u32); 37] = [
    (0x124, 0x110), (0x120, 0x114), (0xF8, 0x118), (0xF4, 0x11C), (0xE0, 0x120), (0xDC, 0x124), (0xE4, 0x128),
    (0xF0, 0x12C), (0xE8, 0x130), (0xEC, 0x134), (0xCC, 0x138), (0xC4, 0x13C), (0xC8, 0x140), (0xC0, 0x144),
    (0xB8, 0x148), (0xBC, 0x14C), (0xD8, 0x150), (0xD0, 0x154), (0xD4, 0x158), (0x110, 0x15C), (0x108, 0x160),
    (0x10C, 0x164), (0x104, 0x168), (0xFC, 0x16C), (0x100, 0x170), (0x11C, 0x174), (0x114, 0x178), (0x118, 0x17C),
    (0xB4, 0x180), (0x58, 0x184), (0x54, 0x188), (0x5C, 0x18C), (0x64, 0x190), (0x60, 0x194), (0x68, 0x198),
    (0x50, 0x19C), (0x4C, 0x1A0),
];

/// The 37 fields `sub_824E6068` takes from the prop collection into `+0x1A4..+0x234`, in its order.
const SKATE_PROP_FIELDS: [u64; 37] = [
    0xEF6D_5AFC_BB9E_77D1, 0x100F_2278_3E95_5CCB, 0xDC86_01C0_F2CF_D377, 0xC066_67B2_D737_42A9, 0x2F85_4235_5CFA_BE9C,
    0x034E_2678_A154_7AB5, 0xC848_E2A3_1D8B_4388, 0x8D5F_8F74_3569_2C63, 0x4F83_7B7F_BD0F_8C0B, 0xFDCC_49BD_07A8_C29C,
    0xBE6F_283B_2906_6754, 0x6EAD_CAE5_611A_C954, 0x8D4F_FC6C_78B6_3FC2, 0xAA61_57F0_C59F_EC7A, 0x468C_8187_DB55_3DE0,
    0x5666_83AE_4847_D270, 0x75AA_A4C5_645F_E970, 0x9CCD_964E_5D35_7264, 0xA88B_6FEF_BF37_6A65, 0xD11A_3A52_7B06_8243,
    0x5C25_3F37_6573_54B1, 0xA945_B0A7_0E81_A9FB, 0x8E01_02F0_0272_C985, 0x2123_7F59_A408_17C8, 0x6FB1_F1D3_084A_D4B9,
    0x662F_9353_B313_EF73, 0x0C62_3FD6_2BED_CEC1, 0x2DE0_BB7C_51C4_5B97, 0xC767_AE54_A4B2_141B, 0x5A40_AE51_F18D_7BDA,
    0xAFB7_ED7E_3E21_6814, 0x581C_2D89_164B_EF45, 0x8729_CA6B_14F5_D983, 0x1C4D_5773_FAB9_9FE0, 0xF4EA_C394_BCB7_FDA7,
    0x9BA3_BB6B_50E9_C63A, 0x262E_68E0_665B_1879,
];

/// `sub_824E6068(this)`: the skate prop's attributes. The collection for the physics object's key
/// (`[[+0x1C] + 0x80]`, bound at the frame's `+0x50` by `sub_824B52A0`, else the default one,
/// `sub_824B5308`); from its record (`+0x54`, not checked): `+0x2C..+0x38`, the name at `[+0x48]`
/// copied to `+0x55`, the bank settings (`sub_824E6B88(this, the binding)`) and the words
/// `+0x110..+0x1A0`; then the 37 fields' first words ([`field_at`]) at `+0x1A4..+0x234`. The
/// collection is released.
pub(crate) fn load_skate_prop_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let key = g.u64(g.u32(at(0x1C))?.wrapping_add(0x80))?;
    call(cpu, g, game, BIND_PROP, FRAME, &[u64::from(sp + 0x50), key])?;
    let mut collection = g.u32(sp + 0x50)?;
    if collection == 0 {
        call(cpu, g, game, DEFAULT_PROP, FRAME, &[u64::from(sp + 0x50)])?;
        collection = g.u32(sp + 0x50)?;
    }
    let record = g.u32(sp + 0x54)?;
    for (from, to) in [(0x134, 0x2C), (0x138, 0x30), (0x13C, 0x34), (0xB0, 0x38)] {
        g.set_u32(at(to), g.u32(record.wrapping_add(from))?)?;
    }
    let mut from = g.u32(record.wrapping_add(0x48))?;
    let mut to = at(0x55);
    loop {
        let byte = g.u8(from)?;
        if byte == 0 {
            break;
        }
        g.set_u8(to, byte)?;
        to = to.wrapping_add(1);
        from = from.wrapping_add(1);
    }
    g.set_u8(to, 0)?;
    call(cpu, g, game, BANK_SETTINGS, FRAME, &[this_raw, u64::from(sp + 0x50)])?;
    for (from, to) in SKATE_PROP_WORDS {
        g.set_u32(at(to), g.u32(record.wrapping_add(from))?)?;
    }
    for (k, key) in (0u32..).zip(SKATE_PROP_FIELDS) {
        let field = field_at(cpu, g, game, FRAME, collection, key)?;
        g.set_u32(at(0x1A4 + 4 * k), g.u32(field)?)?;
    }
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// The skate prop's loop level: the physics object's speed (`+0x54`) × 3.6 over the top speed
/// `+0x2C`, held to 0..1 ([`held`]), × 1000 made a word (`fctiwz`).
fn skate_level(g: &Guest, this: u32) -> Result<u32> {
    let top = fp::load_single(g, this.wrapping_add(0x2C))?;
    let physics = g.u32(this.wrapping_add(0x1C))?;
    let speed = fp::mul_single(fp::load_single(g, physics.wrapping_add(0x54))?, fp::load_single(g, KMH)?);
    let ratio = held(fp::div_single(speed, top), fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    Ok(fp::fctiwz_low_word(fp::mul_single(ratio, fp::load_single(g, THOUSAND)?)))
}

/// [`start_skate_roll`]'s stack arguments: word `k` (the frame's `+0x54 + 8k`) is `this +` entry `k`.
const ROLL_STACK: [u32; 32] = [
    0x124, 0x128, 0x12C, 0x130, 0x134, 0x138, 0x13C, 0x140, 0x144, 0x148, 0x14C, 0x150, 0x154, 0x158, 0x15C, 0x160,
    0x164, 0x168, 0x16C, 0x170, 0x174, 0x178, 0x17C, 0x214, 0x180, 0x184, 0x188, 0x18C, 0x190, 0x194, 0x198, 0x1A0,
];

/// [`start_skate_slide`]'s stack arguments, the same way.
const SLIDE_STACK: [u32; 33] = [
    0x1B4, 0x1B8, 0x1BC, 0x1C0, 0x1C4, 0x1C8, 0x1CC, 0x1D0, 0x1D4, 0x1D8, 0x1DC, 0x1E0, 0x1E4, 0x1E8, 0x1EC, 0x1F0,
    0x1F4, 0x1F8, 0x1FC, 0x200, 0x204, 0x208, 0x20C, 0x210, 0x214, 0x180, 0x218, 0x21C, 0x220, 0x224, 0x228, 0x22C,
    0x234,
];

/// The stack arguments `this + offsets[k]` at the frame's `+0x54 + 8k`.
fn stack_words(g: &mut Guest, sp: u32, this: u32, offsets: &[u32]) -> Result<()> {
    for (k, &offset) in (0u32..).zip(offsets) {
        let word = g.u32(this.wrapping_add(offset))?;
        g.set_u32(sp + 0x54 + 8 * k, word)?;
    }
    Ok(())
}

/// `sub_824E4D28(this)`: the skate prop's rolling loop: a 0xCC event (`sub_828E2730`,
/// [`construct_skate_roll_event`] with the level ([`skate_level`]), `+0x34`, `+0x110..+0x120` and
/// the stack words [`ROLL_STACK`]) at `+0x44`, 0 when the allocation fails. `this` is kept in the
/// caller's frame (`+0x14`) and read back from there for the store.
pub(crate) fn start_skate_roll(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x230;
    let this = cpu.r[3] as u32;
    let caller = cpu.r[1] as u32;
    let level = skate_level(g, this)?;
    g.set_u32(caller.wrapping_add(0x14), this)?;
    let block = call(cpu, g, game, ALLOC, FRAME, &[0xCC])? as u32;
    if block == 0 {
        return g.set_u32(this.wrapping_add(0x44), 0);
    }
    stack_words(g, caller.wrapping_sub(FRAME), this, &ROLL_STACK)?;
    let mut args = [u64::from(block), u64::from(level), 0, 0, 0, 0, 0, 0];
    for (k, offset) in [0x34, 0x110, 0x114, 0x118, 0x11C, 0x120].into_iter().enumerate() {
        args[k + 2] = u64::from(g.u32(this.wrapping_add(offset))?);
    }
    let event = call(cpu, g, game, 0x824B_4380, FRAME, &args)?;
    let this = g.u32(caller.wrapping_add(0x14))?;
    g.set_u32(this.wrapping_add(0x44), event as u32)
}

/// `sub_824E55E8(this)`: the skate prop's sliding loop: a 0xDC event (`sub_828E2730`,
/// [`construct_skate_slide_event`] with the level ([`skate_level`]), `+0x34`, the pitch (the physics
/// object's `+0xB0` × 1024 made a word), `+0x1A4..+0x1B0` and the stack words [`SLIDE_STACK`]) at
/// `+0x48`, 0 when the allocation fails. `this` is kept in the caller's frame (`+0x14`) as in
/// [`start_skate_roll`].
pub(crate) fn start_skate_slide(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x260;
    let this = cpu.r[3] as u32;
    let caller = cpu.r[1] as u32;
    let level = skate_level(g, this)?;
    let physics = g.u32(this.wrapping_add(0x1C))?;
    let bend = fp::load_single(g, physics.wrapping_add(0xB0))?;
    let pitch = fp::fctiwz_low_word(fp::mul_single(bend, fp::load_single(g, PITCH_SCALE)?));
    g.set_u32(caller.wrapping_add(0x14), this)?;
    let block = call(cpu, g, game, ALLOC, FRAME, &[0xDC])? as u32;
    if block == 0 {
        return g.set_u32(this.wrapping_add(0x48), 0);
    }
    stack_words(g, caller.wrapping_sub(FRAME), this, &SLIDE_STACK)?;
    let setting = g.u32(this.wrapping_add(0x34))?;
    let mut args = [u64::from(block), u64::from(level), u64::from(setting), u64::from(pitch), 0, 0, 0, 0];
    for (k, offset) in [0x1A4, 0x1A8, 0x1AC, 0x1B0].into_iter().enumerate() {
        args[k + 4] = u64::from(g.u32(this.wrapping_add(offset))?);
    }
    let event = call(cpu, g, game, 0x824B_49D0, FRAME, &args)?;
    let this = g.u32(caller.wrapping_add(0x14))?;
    g.set_u32(this.wrapping_add(0x48), event as u32)
}

/// `sub_824E4BD0(this)`: the skate prop's sounds stop: the events at `+0x3C..+0x48` dropped
/// ([`drop_event`]), the sound at `+0x23C` freed (`sub_824836B8`) and cleared; with a board player
/// (`[[0x830CFDC4] + 0x2B0]`), its banks released (`sub_828DCE68(banks, index, 0, 0)`: the first,
/// `+0x1C`, when `+0x97` or `+0x95` is set, the second, `+0x20`, when `+0x98` or `+0x96` is); then
/// `+0x95..+0x98` cleared.
pub(crate) fn stop_skate_prop(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    for slot in [0x3C, 0x40, 0x44, 0x48] {
        drop_event(cpu, g, game, FRAME, this, slot)?;
    }
    let sound = g.u32(at(0x23C))?;
    if sound != 0 {
        call(cpu, g, game, FREE_TREE, FRAME, &[u64::from(sound)])?;
        g.set_u32(at(0x23C), 0)?;
    }
    let player = g.u32(g.u32(ROOT)?.wrapping_add(0x2B0))?;
    if player != 0 {
        for (requested, started, index_at) in [(0x97, 0x95, 0x1C), (0x98, 0x96, 0x20)] {
            if g.u8(at(requested))? != 0 || g.u8(at(started))? != 0 {
                let banks = g.u32(BANKS)?;
                let index = g.u32(player.wrapping_add(index_at))?;
                call(cpu, g, game, RELEASE_BANK, FRAME, &[u64::from(banks), u64::from(index), 0, 0])?;
            }
        }
    }
    for offset in [0x95, 0x97, 0x96, 0x98] {
        g.set_u8(at(offset), 0)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- the board player

/// How one field of the board player is filled from the attribute record, in the original's order.
#[derive(Clone, Copy)]
enum Fill {
    /// `lwz`/`stw` or `lfs`/`stfs`: the word `from` to `to`.
    Same(u32, u32),
    /// The single × 1000 made a word (`fmuls`, `fctiwz`, `stfiwx`).
    Milli(u32, u32),
    /// A low/high pair of singles (`from`, `from + 4` to `to`, `to + 4`); the high one is stored
    /// again as low + 1.0 unless it is above the low one.
    Pair(u32, u32),
}

use Fill::{Milli, Pair, Same};

/// [`load_player_attributes`]' fields, `+0x54..+0x29C`.
const PLAYER_FIELDS: &[Fill] = &[
    Same(0x124, 0x54), Same(0x120, 0x68), Same(0x128, 0x6C), Same(0x130, 0x70), Same(0x12C, 0x74), Same(0x134, 0x78),
    Same(0x14C, 0x7C), Milli(0x144, 0x80), Milli(0x148, 0x84), Same(0x13C, 0x88), Same(0x140, 0x8C), Same(0x138, 0x90),
    Same(0xFC, 0xC4), Milli(0xF4, 0xC8), Milli(0xF8, 0xCC), Same(0xEC, 0xD0), Same(0xF0, 0xD4), Same(0xE8, 0xD8),
    Same(0x100, 0xDC), Same(0x108, 0xE0), Same(0x104, 0xE4), Same(0x10C, 0xE8), Same(0x118, 0x100), Milli(0x118, 0x104),
    Milli(0x11C, 0x108), Same(0x110, 0x10C), Same(0x114, 0x110), Same(0x6C, 0x134), Same(0x68, 0x148), Same(0x70, 0x14C),
    Same(0x78, 0x150), Same(0x74, 0x154), Same(0x7C, 0x158), Same(0x94, 0x15C), Milli(0x8C, 0x160), Milli(0x90, 0x164),
    Same(0x84, 0x168), Same(0x88, 0x16C), Same(0x80, 0x170), Same(0x44, 0x1A4), Milli(0x3C, 0x1A8), Milli(0x40, 0x1AC),
    Same(0x34, 0x1B0), Same(0x38, 0x1B4), Same(0x30, 0x1B8), Same(0x48, 0x1BC), Same(0x50, 0x1C0), Same(0x4C, 0x1C4),
    Same(0x54, 0x1C8), Same(0x60, 0x1E0), Milli(0x60, 0x1E4), Milli(0x64, 0x1E8), Same(0x58, 0x1EC), Same(0x5C, 0x1F0),
    Pair(0xB8, 0x218), Same(0xA8, 0x220), Same(0xAC, 0x224), Same(0x98, 0x228), Same(0x9C, 0x22C), Same(0xB0, 0x230),
    Same(0xB4, 0x234), Same(0xA0, 0x238), Same(0xA4, 0x23C), Pair(0x24, 0x248), Same(0x14, 0x250), Same(0x18, 0x254),
    Same(4, 0x258), Same(8, 0x25C), Same(0x1C, 0x260), Same(0x20, 0x264), Same(0xC, 0x268), Same(0x10, 0x26C),
    Pair(0xD0, 0x278), Same(0xE0, 0x280), Same(0xE4, 0x284), Same(0xC0, 0x288), Same(0xC4, 0x28C), Same(0xC8, 0x290),
    Same(0xCC, 0x294), Same(0xD8, 0x298), Same(0xDC, 0x29C),
];

/// `sub_824F4D70(this)`: the board player's attributes. With a prop collection for its key (`+0x38`,
/// bound at the frame's `+0x50` by `sub_824B52A0`), the collection
/// `sub_82B69B08(0xDCD364A878BA0AA3, [record + 0x38])` (referenced over the same binding by
/// `sub_82B6CC78`; `[record + 0x40]` counted while it is used) fills [`PLAYER_FIELDS`] from its
/// record (the zero block without one), `+0x2AC` (the record's first word as a single / 32767) and
/// `+0x2B0`. The new collection, the counted one and the prop collection are released.
pub(crate) fn load_player_attributes(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let key = g.u64(at(0x38))?;
    call(cpu, g, game, BIND_PROP, FRAME, &[u64::from(sp + 0x50), key])?;
    let prop = g.u32(sp + 0x50)?;
    if prop == 0 {
        return Ok(());
    }
    let record = g.u32(sp + 0x54)?;
    let shared = g.u32(record.wrapping_add(0x40))?;
    let key = g.u64(record.wrapping_add(0x38))?;
    if shared != 0 {
        add_reference(g, shared)?;
    }
    let found = call(cpu, g, game, COLLECTION, FRAME, &[0xDCD3_64A8_78BA_0AA3, key])?;
    call(cpu, g, game, INSTANCE_REF, FRAME, &[u64::from(sp + 0x50), found])?;
    let layout = match g.u32(sp + 0x54)? {
        0 => NO_FIELD,
        layout => layout,
    };
    let (thousand, one) = (fp::load_single(g, THOUSAND)?, fp::load_single(g, ONE)?);
    for &fill in PLAYER_FIELDS {
        match fill {
            Same(from, to) => g.set_u32(at(to), g.u32(layout.wrapping_add(from))?)?,
            Milli(from, to) => {
                let value = fp::load_single(g, layout.wrapping_add(from))?;
                g.set_u32(at(to), fp::fctiwz_low_word(fp::mul_single(value, thousand)))?;
            }
            Pair(from, to) => {
                let low = g.u32(layout.wrapping_add(from))?;
                g.set_u32(at(to), low)?;
                let high = g.u32(layout.wrapping_add(from + 4))?;
                g.set_u32(at(to + 4), high)?;
                let low = fp::single_from_bits(low);
                if !(fp::single_from_bits(high) > low) {
                    fp::store_single(g, at(to + 4), fp::add_single(low, one))?;
                }
            }
        }
    }
    let collection = g.u32(sp + 0x50)?;
    let count = fp::word_to_single(g.u32(layout)?);
    fp::store_single(g, at(0x2AC), fp::mul_single(count, fp::load_single(g, PER_SHORT)?))?;
    g.set_u32(at(0x2B0), g.u32(layout.wrapping_add(0x2C))?)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    if shared != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(shared)])?;
    }
    call(cpu, g, game, RELEASE, FRAME, &[u64::from(prop)]).map(drop)
}

/// `sub_824F4AD8(this, key)`: the board player's prop key (`+0x38`, all 64 bits). A new key is stored
/// and reloads the attributes ([`load_player_attributes`]), then 0.0 goes to the eight words of each
/// of the four 0x70-apart blocks at `+0xA4`, `+0x114`, `+0x184` and `+0x1F4` (in the original's three
/// passes), 0x7FFF to `+0x244`/`+0x274` and 0.0 to `+0x240`/`+0x270`, `+0x2A0` 0.0, `+0x2A4` 0x1000
/// and the byte `+0x2A8` 0. Then, with a collection for the key (`sub_824B52A0` at the frame's `+0x50`), its
/// record's singles `+0xA4`/`+0xA8` go to `+0x40`/`+0x44` and it is released.
pub(crate) fn set_player_key(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let (this_raw, key) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    if g.u64(at(0x38))? != key {
        g.set_u64(at(0x38), key)?;
        call(cpu, g, game, 0x824F_4D70, FRAME, &[this_raw])?;
        let zero = g.u32(ZERO)?;
        for record in 0..4 {
            let base = at(0x50 + 0x70 * record);
            for offset in [0x54, 0x58, 0x5C, 0x60, 0x70] {
                g.set_u32(base.wrapping_add(offset), zero)?;
            }
        }
        for start in [0x48, 0x50] {
            for record in 0..4 {
                let base = at(start + 0x70 * record);
                g.set_u32(base.wrapping_add(0x6C), zero)?;
                g.set_u32(base.wrapping_add(0x70), zero)?;
            }
        }
        for record in 0..2 {
            let base = at(0x210 + 0x30 * record);
            g.set_u32(base.wrapping_add(0x34), 0x7FFF)?;
            g.set_u32(base.wrapping_add(0x30), zero)?;
        }
        g.set_u32(at(0x2A0), zero)?;
        g.set_u32(at(0x2A4), 0x1000)?;
        g.set_u8(at(0x2A8), 0)?;
    }
    let key = g.u64(at(0x38))?;
    call(cpu, g, game, BIND_PROP, FRAME, &[u64::from(sp + 0x50), key])?;
    let collection = g.u32(sp + 0x50)?;
    if collection == 0 {
        return Ok(());
    }
    let record = g.u32(sp + 0x54)?;
    g.set_u32(at(0x40), g.u32(record.wrapping_add(0xA4))?)?;
    g.set_u32(at(0x44), g.u32(record.wrapping_add(0xA8))?)?;
    call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)]).map(drop)
}

/// Queue the level in f1 for the voice `[holder + 8]`: 0x10 bytes taken at the write offset `+0xCC`
/// of its queue `[voice + 8]` (base `+0x30`) hold f1 (`+0xC`, `stfs`), the handler 0x82B463A8, the
/// voice and 0; then the voice's kick (`+4`, with the voice and 0) when set. r3 is left as the voice
/// (or the kick's answer), as the original leaves it.
fn push_level(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, holder: u32) -> Result<()> {
    let voice = g.u32(holder.wrapping_add(8))?;
    let queue = g.u32(voice.wrapping_add(8))?;
    let offset = g.u32(queue.wrapping_add(0xCC))?;
    let base = g.u32(queue.wrapping_add(0x30))?;
    g.set_u32(queue.wrapping_add(0xCC), offset.wrapping_add(0x10))?;
    let record = base.wrapping_add(offset);
    fp::store_single(g, record.wrapping_add(0xC), cpu.f[1])?;
    g.set_u32(record, SET_LEVEL)?;
    g.set_u32(record.wrapping_add(4), voice)?;
    g.set_u32(record.wrapping_add(8), 0)?;
    cpu.r[3] = u64::from(voice);
    let kick = g.u32(voice.wrapping_add(4))?;
    if kick != 0 {
        call(cpu, g, game, kick, frame, &[u64::from(voice), 0])?;
    }
    Ok(())
}

/// `sub_824F4BD0(this, surface)`: the board player's surface (`+0x48`, low word), when it changes,
/// under the sound system's lock (`[[0x830CFDBC] + 8]`: its hook `+0x54`, else
/// `sub_82F9CB44(+0x60)`; released by the hook `+0x58`, else `sub_82F9CB54(+0x60)`; the hooks get the
/// registers as they are). Surface 1 or 2 sends the level `+0x40` or `+0x44` (read again before each)
/// to the voices of `[+0x28]` and then `[+0x30]` ([`push_level`]).
pub(crate) fn set_player_surface(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let surface = cpu.r[4] as u32;
    if surface == g.u32(at(0x48))? {
        return Ok(());
    }
    g.set_u32(at(0x48), surface)?;
    let system = g.u32(g.u32(FILES)?.wrapping_add(8))?;
    let hook = g.u32(system.wrapping_add(0x54))?;
    if hook == 0 {
        let section = g.u32(system.wrapping_add(0x60))?;
        call(cpu, g, game, ENTER, FRAME, &[u64::from(section)])?;
    } else {
        call(cpu, g, game, hook, FRAME, &[])?;
    }
    let level_at = match g.u32(at(0x48))? {
        1 => Some(0x40),
        2 => Some(0x44),
        _ => None,
    };
    if let Some(level_at) = level_at {
        for holder_at in [0x28, 0x30] {
            cpu.f[1] = fp::load_single(g, at(level_at))?;
            let holder = g.u32(at(holder_at))?;
            push_level(cpu, g, game, FRAME, holder)?;
        }
    }
    let system = g.u32(g.u32(FILES)?.wrapping_add(8))?;
    let hook = g.u32(system.wrapping_add(0x58))?;
    if hook == 0 {
        let section = g.u32(system.wrapping_add(0x60))?;
        call(cpu, g, game, LEAVE, FRAME, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, hook, FRAME, &[]).map(drop)
    }
}

// ---------------------------------------------------------------- the traffic

/// `sub_824D7B20(this)`: `SFXObj_TrafficWoosh`'s test, with a skater (`[world + 0x2F078]`): the
/// skater's distance (`+0x20` to the physics object's `+0x80`) at the frame's `+0x60` and the
/// listener's (to its `+0x30`) at `+0x50`. While near (the byte `+0x28`) the flag stays while the
/// listener is inside the radius (the first single of the record `[binding + 4]`, the binding
/// `[[0x830CFDA4] + 0x10]`); outside it, a skater at or past that binding's field
/// 0x79B8671F_26F9A0DD[2] (`sub_824C4EF8`) queues a whoosh (`sub_82488050(root,
/// 0x39FC10A1_DEBD34F8, the position block)`, the distance in f1) and sets the flag.
pub(crate) fn traffic_woosh_check(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this = cpu.r[3] as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let skater = g.u32(g.u32(WORLD)?.wrapping_add(0x2_F078))?;
    if skater == 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    let near = g.u8(at(0x28))?;
    let listener = g.u32(LISTENER)?;
    let binding = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x10))?;
    let radius = fp::load_single(g, g.u32(binding.wrapping_add(4))?)?;
    // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
    unsafe {
        let to_skater = vmx::vsubfp(vmx::lvx128_ps(g, skater.wrapping_add(0x20))?, vmx::lvx128_ps(g, physics.wrapping_add(0x80))?);
        let to_listener = vmx::vsubfp(vmx::lvx128_ps(g, listener)?, vmx::lvx128_ps(g, physics.wrapping_add(0x30))?);
        vmx::stvx128_ps(g, sp + 0x60, sfx3::length(vmx::vmsum3fp(to_skater, to_skater)))?;
        vmx::stvx128_ps(g, sp + 0x50, sfx3::length(vmx::vmsum3fp(to_listener, to_listener)))?;
    }
    let heard = fp::load_single(g, sp + 0x50)?;
    if near != 0 {
        return g.set_u8(at(0x28), u8::from(heard < radius));
    }
    if heard > radius {
        return Ok(());
    }
    let limit = call(cpu, g, game, WHOOSH_FIELD, FRAME, &[u64::from(binding), 2])? as u32;
    let limit = fp::load_single(g, limit)?;
    let reach = fp::load_single(g, sp + 0x60)?;
    if reach < limit || g.u8(at(0x28))? != 0 {
        return Ok(());
    }
    let physics = g.u32(at(0x1C))?;
    copy_block(g, sp + 0x60, physics.wrapping_add(0x30))?;
    let root = g.u32(ROOT)?;
    cpu.f[1] = reach;
    if call(cpu, g, game, QUEUE_WHOOSH, FRAME, &[u64::from(root), 0x39FC_10A1_DEBD_34F8, u64::from(sp + 0x60)])? as u8 != 0 {
        g.set_u8(at(0x28), 1)?;
    }
    Ok(())
}
