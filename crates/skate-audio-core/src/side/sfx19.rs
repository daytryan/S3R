//! Round 18 (file 19): boot-time leaves — registered-entry lookups, swap banks, the menu flange and
//! voice effect chains, the speech big files and player keys, the async and stream managers, and
//! the spatial grid rebuild.

use super::call;
use super::leaves::NO_FIELD;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const ALLOC_IN: u32 = 0x828A_AE90;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
const INIT_LOCK: u32 = 0x82F9_CB64;
const RELEASE: u32 = 0x82B6_9978;
const FIELD_OF: u32 = 0x82B7_2420;
const SPRINTF: u32 = 0x82F4_DD20;
const MAKE_BOARD: u32 = 0x828A_B0E8;
const MAKE_CHAIN: u32 = 0x82B4_8C48;
const CLASS_DEFAULTS: u32 = 0x82B4_6260;
const BOARD: u32 = 0x830C_FEEC;
const BOARD_HEAP: u32 = 0x8303_6220;
const ALLOC_NAME: u64 = 0xFFFF_FFFF_822F_B850;
/// The class of the speech collections.
const SPEECH_CLASS: u64 = 0xD3B2_C1F3_6DA3_B433;
/// The key of a collection without one of its own.
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;

/// A list node's `push_back` onto the counted list `anchor` ({next, prev, size}).
fn push_back(g: &mut Guest, anchor: u32, node: u32) -> Result<()> {
    g.set_u32(node, anchor)?;
    let prev = g.u32(anchor.wrapping_add(4))?;
    g.set_u32(node.wrapping_add(4), prev)?;
    let prev = g.u32(anchor.wrapping_add(4))?;
    g.set_u32(prev, node)?;
    let size = g.u32(anchor.wrapping_add(8))?;
    g.set_u32(anchor.wrapping_add(4), node)?;
    g.set_u32(anchor.wrapping_add(8), size.wrapping_add(1))
}

/// The board allocator `heap` of the board `board`: `[[board+4]+0xC1B4] + 0x6C heap + 0xC`, as the
/// 64-bit `this` its virtuals get (the original's `add`/`addi` do not wrap at 32 bits).
fn board_allocator(g: &Guest, board: u32, heap: u32) -> Result<u64> {
    let base = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    Ok(u64::from(base).wrapping_add(u64::from(heap) * 0x6C).wrapping_add(0xC))
}

/// `size` bytes named `name` from the board allocator `[0x83036220]` (virtual 2), the board made
/// first when missing (`sub_828AB0E8`); the heap index is read before that.
fn allocate_on_board(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, size: u64, name: u64) -> Result<u64> {
    let mut board = g.u32(BOARD)?;
    let heap = g.u32(BOARD_HEAP)?;
    if board == 0 {
        call(cpu, g, game, MAKE_BOARD, frame, &[])?;
        board = g.u32(BOARD)?;
    }
    let allocator = board_allocator(g, board, heap)?;
    let target = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
    call(cpu, g, game, target, frame, &[allocator, size, name, 1])
}

/// `sub_82482780()`: looks up the 17 registered entries named by the word pairs at 0x8302EE28
/// (group) and 0x8302D4A4 (name) (`sub_828E3250`), each under the registry mutex `[0x830684F0]`
/// (`sub_82EDFEC0(mutex, INFINITE)`, `sub_82EDFF50(mutex)`); the answer is all 17 results ORed.
pub(crate) fn any_registered_entry(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0xF0;
    const MUTEX: u32 = 0x8306_84F0;
    let mut any = 0;
    for k in 0..17u64 {
        call(cpu, g, game, 0x82ED_FEC0, FRAME, &[u64::from(g.u32(MUTEX)?), u64::MAX])?;
        any |= call(cpu, g, game, 0x828E_3250, FRAME, &[0xFFFF_FFFF_8302_EE28 + 8 * k, 0xFFFF_FFFF_8302_D4A4 + 8 * k])?;
        call(cpu, g, game, 0x82ED_FF50, FRAME, &[u64::from(g.u32(MUTEX)?)])?;
    }
    Ok(any)
}

/// `sub_82485E20(this)`: clears `+0x230`, byte `+0x234` and `+0x238` (64-bit), references the
/// collection of class 0x11A631878B239355 under the default key (`sub_82B69B08`, `sub_82B6CC78` into
/// the frame at `+0x50`), and once per process (bits 1..0x10 of `[0x830E9900]`) reads five sizes in
/// KB from its fields (`sub_82B72420`; the word at 0x830D0850 without the collection or the field)
/// into 0x830E98FC/F8/F4/F0/EC. Each size makes a swap bank (`sub_828DCB18([0x830CFDCC], size, 1,
/// [0x83036220])`) kept at `+0x21C`..`+0x22C`; the reference is released.
pub(crate) fn make_swap_banks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<()> {
    const FRAME: u32 = 0xB0;
    const FLAGS: u32 = 0x830E_9900;
    const SIZES: [(u32, u64, u32); 5] = [
        (1, 0x1833_0916_8818_D28F, 0x830E_98FC),
        (2, 0x4210_99E0_837F_6284, 0x830E_98F8),
        (4, 0xC2A0_EF50_9319_FA6B, 0x830E_98F4),
        (8, 0xD3A1_7454_FB59_2D8B, 0x830E_98F0),
        (0x10, 0xFF0F_E8F6_860D_4366, 0x830E_98EC),
    ];
    let this = this_raw as u32;
    g.set_u32(this.wrapping_add(0x230), 0)?;
    g.set_u8(this.wrapping_add(0x234), 0)?;
    g.set_u64(this.wrapping_add(0x238), 0)?;
    let collection = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x11A6_3187_8B23_9355, DEFAULT_KEY])?;
    let reference = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(reference), collection])?;
    let mut flags = g.u32(FLAGS)?;
    let source = g.u32(reference)?;
    for (bit, key, size_at) in SIZES {
        if flags & bit != 0 {
            continue;
        }
        flags |= bit;
        g.set_u32(FLAGS, flags)?;
        let mut at = NO_FIELD;
        if source != 0 {
            let field = call(cpu, g, game, FIELD_OF, FRAME, &[u64::from(source), key, 0])?;
            flags = g.u32(FLAGS)?;
            if field as u32 != 0 {
                at = field as u32;
            }
        }
        let size = g.u32(at)? << 10;
        g.set_u32(size_at, size)?;
    }
    for (k, (_, _, size_at)) in SIZES.into_iter().enumerate() {
        let (owner, size, heap) = (g.u32(0x830C_FDCC)?, g.u32(size_at)?, g.u32(BOARD_HEAP)?);
        let bank = call(cpu, g, game, 0x828D_CB18, FRAME, &[u64::from(owner), u64::from(size), 1, u64::from(heap)])?;
        g.set_u32(this.wrapping_add(0x21C + 4 * k as u32), bank as u32)?;
    }
    if source != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(source)])?;
    }
    Ok(())
}

/// The first item on an effect list (from node `first`; each node 0x20 bytes into its item) whose
/// tag (`+0x24`) is `tag`, else 0.
fn find_effect(g: &Guest, first: u32, tag: u32) -> Result<u32> {
    let mut node = first;
    while node != 0 {
        let item = node.wrapping_sub(0x20);
        node = g.u32(node)?;
        if g.u32(item.wrapping_add(0x24))? == tag {
            return Ok(item);
        }
    }
    Ok(0)
}

/// An effect item's defaults: its byte `+0x29` many 8-byte words, 0x28 apart from `[+0x14] + 8`,
/// copied to `dst` (the original's `ldu`/`stdu` loop).
fn copy_defaults(g: &mut Guest, item: u32, dst: u32) -> Result<()> {
    let count = u32::from(g.u8(item.wrapping_add(0x29))?);
    let source = g.u32(item.wrapping_add(0x14))?;
    for k in 0..count {
        let word = g.u64(source.wrapping_add(8 + 0x28 * k))?;
        g.set_u64(dst.wrapping_add(8 * k), word)?;
    }
    Ok(())
}

/// The effect-chain description `sub_82B48C48` reads: one {parameters, item, kind} entry per 12
/// bytes from `at` (the three bytes after each kind are not written).
fn describe_chain(g: &mut Guest, at: u32, entries: &[(u32, u32, u8)]) -> Result<()> {
    for (k, &(parameters, item, kind)) in entries.iter().enumerate() {
        let entry = at.wrapping_add(12 * k as u32);
        g.set_u32(entry, parameters)?;
        g.set_u32(entry.wrapping_add(4), item)?;
        g.set_u8(entry.wrapping_add(8), kind)?;
    }
    Ok(())
}

/// The audio engine's lock: its own lock function (`+0x54`, given `args`) or the critical section
/// at `[device+0x60]`.
fn lock_device(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, device: u32, args: &[u64]) -> Result<()> {
    let lock = g.u32(device.wrapping_add(0x54))?;
    if lock == 0 {
        let section = g.u32(device.wrapping_add(0x60))?;
        call(cpu, g, game, ENTER, frame, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, lock, frame, args).map(drop)
    }
}

/// The audio engine's unlock: its own unlock function (`+0x58`, r3 still the last call's answer)
/// or the critical section at `[device+0x60]`.
fn unlock_device(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, device: u32) -> Result<()> {
    let unlock = g.u32(device.wrapping_add(0x58))?;
    if unlock == 0 {
        let section = g.u32(device.wrapping_add(0x60))?;
        call(cpu, g, game, LEAVE, frame, &[u64::from(section)]).map(drop)
    } else {
        call(cpu, g, game, unlock, frame, &[]).map(drop)
    }
}

/// Parameter 0x7FF7FFF4 = `level` on `effect` (its virtual 1 with the pair in the frame at `+0x58`).
fn set_level(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, effect: u32, level: u32) -> Result<()> {
    let pair = (cpu.r[1] as u32).wrapping_sub(frame).wrapping_add(0x58);
    g.set_u32(pair, 0x7FF7_FFF4)?;
    g.set_u32(pair.wrapping_add(4), level)?;
    let target = g.u32(g.u32(effect)?.wrapping_add(4))?;
    call(cpu, g, game, target, frame, &[u64::from(effect), 0, u64::from(pair)]).map(drop)
}

/// `sub_82495F10(this)`: the menu flange voice. Under the engine `[0x830CFDBC]`'s lock, the effect
/// items tagged 'Sub0' and 'Sen0' are found on its list (`[[+0xC]]`); the submix's defaults are copied
/// into the frame at `+0x50` before {0x7FF7FFF3, "Menu Flange Voice"} overwrites the first, and the
/// description at `+0x60` ({sp+0x50, submix, 6}, {0, send, 6}, {0, send, 6}) makes the chain
/// `sub_82B48C48([engine+8], 5, 3, sp+0x60)` kept at `+0x164` (its `+0x50` at `+0x168`). The send's
/// defaults (`sub_82B46260(send, 0, sp+0x58)`) follow, then parameter 0x7FF7FFF4 is set on the
/// chain's `+8` (the device's `+0x34`) and `+4` (`[[[0x830CFDEC]+0x78]]`) effects. The first of those
/// calls gets the r4 = 0 `sub_82B46260` leaves.
pub(crate) fn make_menu_flange(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<()> {
    const FRAME: u32 = 0xB0;
    const ENGINE: u32 = 0x830C_FDBC;
    let this = this_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let device = g.u32(g.u32(ENGINE)?.wrapping_add(8))?;
    lock_device(cpu, g, game, FRAME, device, &[this_raw])?;
    let engine = g.u32(ENGINE)?;
    let first = g.u32(g.u32(engine.wrapping_add(0xC))?)?;
    let submix = find_effect(g, first, 0x5375_6230)?;
    let send = find_effect(g, first, 0x5365_6E30)?;
    let parameters = sp.wrapping_add(0x50);
    copy_defaults(g, submix, parameters)?;
    g.set_u32(parameters, 0x7FF7_FFF3)?;
    g.set_u32(parameters.wrapping_add(4), 0x8224_DCF4)?;
    describe_chain(g, sp.wrapping_add(0x60), &[(parameters, submix, 6), (0, send, 6), (0, send, 6)])?;
    let owner = g.u32(engine.wrapping_add(8))?;
    let chain = call(cpu, g, game, MAKE_CHAIN, FRAME, &[u64::from(owner), 5, 3, u64::from(sp.wrapping_add(0x60))])?;
    g.set_u32(this.wrapping_add(0x164), chain as u32)?;
    g.set_u32(this.wrapping_add(0x168), chain.wrapping_add(0x50) as u32)?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(send), 0, u64::from(sp.wrapping_add(0x58))])?;
    let effects = g.u32(this.wrapping_add(0x168))?;
    let level = g.u32(g.u32(g.u32(ENGINE)?.wrapping_add(8))?.wrapping_add(0x34))?;
    set_level(cpu, g, game, FRAME, g.u32(effects.wrapping_add(8))?, level)?;
    let source = g.u32(g.u32(0x830C_FDEC)?.wrapping_add(0x78))?;
    let effects = g.u32(this.wrapping_add(0x168))?;
    let level = g.u32(source)?;
    set_level(cpu, g, game, FRAME, g.u32(effects.wrapping_add(4))?, level)?;
    let device = g.u32(g.u32(ENGINE)?.wrapping_add(8))?;
    unlock_device(cpu, g, game, FRAME, device)
}

/// `sub_82C5E2D8(this, index)`: voice `index`'s effect chain, made once (not for a voice without a
/// bus, `[this + 0x2C index + 0x10]` = -1, nor when `[this + 4 (index + 0x114)]` is set). Under the
/// engine `[[0x830846B0]+0x1C]`'s lock, the effect items tagged 'Sub0', 'HI20', 'LI20', 'Pn21', 'Sen0'
/// and 'Del0' are found on its list (`[[+0xC]]`); the delay's defaults are copied into the frame at
/// `+0x50` before {0x7FF7FFF1, the 0.15 at 0x820994B4} overwrites the first, and the description at
/// `+0x60` (submix, high pass, the delay with those parameters, low pass, all kind 2; pan and send,
/// kind 6) makes `sub_82B48C48([engine+8], 2, 6, sp+0x60)`, kept at `+4 (index + 0x114)` (its
/// `+0x50` at `+4 (index + 0x116)`). The send's defaults (`sub_82B46260(send, 0, sp+0x58)`) follow,
/// then parameter 0x7FF7FFF4 is set on the chain's `+0x14` effect (the device's `+0x34`) and on the
/// voice's bus `[[this + 4 (index + 0x10C)] + 4 bus]` (the chain's first effect slot).
pub(crate) fn make_effect_chain(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, index_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x100;
    const ENGINE: u32 = 0x8308_46B0;
    let this = this_raw as u32;
    let index = index_raw as u32;
    let slot = this.wrapping_add(index.wrapping_mul(0x2C));
    if g.u32(slot.wrapping_add(0x10))? as i32 == -1 {
        return Ok(());
    }
    let chain_at = this.wrapping_add(index.wrapping_add(0x114) << 2);
    if g.u32(chain_at)? != 0 {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let device = g.u32(g.u32(g.u32(ENGINE)?.wrapping_add(0x1C))?.wrapping_add(8))?;
    lock_device(cpu, g, game, FRAME, device, &[this_raw, index_raw])?;
    let engine = g.u32(g.u32(ENGINE)?.wrapping_add(0x1C))?;
    let first = g.u32(g.u32(engine.wrapping_add(0xC))?)?;
    let submix = find_effect(g, first, 0x5375_6230)?;
    let high = find_effect(g, first, 0x4849_3230)?;
    let low = find_effect(g, first, 0x4C49_3230)?;
    let pan = find_effect(g, first, 0x506E_3231)?;
    let send = find_effect(g, first, 0x5365_6E30)?;
    let delay = find_effect(g, first, 0x4465_6C30)?;
    let parameters = sp.wrapping_add(0x50);
    copy_defaults(g, delay, parameters)?;
    g.set_u32(parameters, 0x7FF7_FFF1)?;
    // An lfs/stfs pair: the image's 0.15 word is copied bit for bit.
    g.set_u32(parameters.wrapping_add(4), g.u32(0x8209_94B4)?)?;
    describe_chain(g, sp.wrapping_add(0x60), &[(0, submix, 2), (0, high, 2), (parameters, delay, 2), (0, low, 2), (0, pan, 6), (0, send, 6)])?;
    let owner = g.u32(engine.wrapping_add(8))?;
    let chain = call(cpu, g, game, MAKE_CHAIN, FRAME, &[u64::from(owner), 2, 6, u64::from(sp.wrapping_add(0x60))])?;
    let effects_at = this.wrapping_add(index.wrapping_add(0x116) << 2);
    g.set_u32(chain_at, chain as u32)?;
    g.set_u32(effects_at, chain.wrapping_add(0x50) as u32)?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(send), 0, u64::from(sp.wrapping_add(0x58))])?;
    let level = g.u32(g.u32(g.u32(g.u32(ENGINE)?.wrapping_add(0x1C))?.wrapping_add(8))?.wrapping_add(0x34))?;
    set_level(cpu, g, game, FRAME, g.u32(g.u32(effects_at)?.wrapping_add(0x14))?, level)?;
    let level = g.u32(g.u32(effects_at)?)?;
    let bus = g.u32(slot.wrapping_add(0x10))?;
    let buses = g.u32(this.wrapping_add(index.wrapping_add(0x10C) << 2))?;
    set_level(cpu, g, game, FRAME, g.u32(buses.wrapping_add(bus << 2))?, level)?;
    let device = g.u32(g.u32(g.u32(ENGINE)?.wrapping_add(0x1C))?.wrapping_add(8))?;
    unlock_device(cpu, g, game, FRAME, device)
}

/// Whether the C strings at `a` and `b` are equal.
fn same_string(g: &Guest, a: u32, b: u32) -> Result<bool> {
    let mut k = 0u32;
    loop {
        let (x, y) = (g.u8(a.wrapping_add(k))?, g.u8(b.wrapping_add(k))?);
        if x != y {
            return Ok(false);
        }
        if x == 0 {
            return Ok(true);
        }
        k = k.wrapping_add(1);
    }
}

/// `sub_824A4618(this, name)`: mounts the speech big file `name` once. The mounted list at
/// `+0x1BDA4` (records `[node+8]` that start with their name) is searched by string compare;
/// otherwise a 0x104-byte record ("Mounted_Speech_BigFile", `+0x100` cleared) takes the name
/// (`sub_82F4DD20(record, "%s", name)`), a cleared 4-byte "BigFile_Speech" object mounted on
/// `data\<name>` (`sub_8298C768(object, path, 1)`, the path formatted into the frame at `+0x50`
/// first) goes to its `+0x100`, and a node (`sub_828AAE90(0xC, 0xE, "xcore::eastl_alloc", 1)`)
/// holding the record joins the list. Both blocks come from the board allocator `[0x83036220]`.
pub(crate) fn mount_speech_bigfile(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, name_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x1A0;
    let path = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    call(cpu, g, game, SPRINTF, FRAME, &[u64::from(path), 0xFFFF_FFFF_8224_E928, name_raw])?;
    let mounted = (this_raw as u32).wrapping_add(0x1_BDA4);
    let mut node = g.u32(mounted)?;
    while node != mounted {
        if same_string(g, name_raw as u32, g.u32(node.wrapping_add(8))?)? {
            return Ok(());
        }
        node = g.u32(node)?;
    }
    let record = allocate_on_board(cpu, g, game, FRAME, 0x104, 0xFFFF_FFFF_8224_E930)?;
    let record = if record as u32 != 0 {
        g.set_u32((record as u32).wrapping_add(0x100), 0)?;
        record
    } else {
        0
    };
    call(cpu, g, game, SPRINTF, FRAME, &[record, 0xFFFF_FFFF_8224_E948, name_raw])?;
    let object = allocate_on_board(cpu, g, game, FRAME, 4, 0xFFFF_FFFF_8224_E94C)?;
    let object = if object as u32 != 0 {
        g.set_u32(object as u32, 0)?;
        call(cpu, g, game, 0x8298_C768, FRAME, &[object, u64::from(path), 1])?;
        object
    } else {
        0
    };
    g.set_u32((record as u32).wrapping_add(0x100), object as u32)?;
    let node = call(cpu, g, game, ALLOC_IN, FRAME, &[0xC, 0xE, ALLOC_NAME, 1])?;
    if node.wrapping_add(8) as u32 != 0 {
        g.set_u32((node as u32).wrapping_add(8), record as u32)?;
    }
    push_back(g, mounted, node as u32)
}

/// `sub_824A9778(this)`: refills the 104 player speech keys (`this + 8 (k + 0x37CF)`, cleared first)
/// from the collections of class 0xD3B2C1F36DA3B433 named "default" (its `sub_82B73AC0` hash;
/// `sub_828DA2C8` lists their keys into a vector in the frame at `+0x50`). Each key's collection
/// (`sub_82B6BC30`/`sub_82B6DE10` in the registry `[0x83084614]`, its count `+4` taken) names a player
/// (the word at its `+0x24`, else at 0x830D0850) whose slot below 0x68 takes the key; the collection is
/// released. The vector's storage goes back to the board allocator `+0x588` (virtual 3 with its byte
/// size).
pub(crate) fn load_player_keys(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let this = this_raw as u32;
    let vector = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    for k in 0..0x68u32 {
        g.set_u64(this.wrapping_add(0x1_BE78 + 8 * k), 0)?;
    }
    for offset in [0, 4, 8] {
        g.set_u32(vector.wrapping_add(offset), 0)?;
    }
    let name = call(cpu, g, game, 0x82B7_3AC0, FRAME, &[0xFFFF_FFFF_8224_ED30, 7])?;
    call(cpu, g, game, 0x828D_A2C8, FRAME, &[SPEECH_CLASS, name, u64::from(vector)])?;
    let (first, end) = (g.u32(vector)?, g.u32(vector.wrapping_add(4))?);
    let mut entry = first;
    while entry != end {
        let key = g.u64(entry)?;
        let registry = g.u32(0x8308_4614)?;
        let class = call(cpu, g, game, 0x82B6_BC30, FRAME, &[u64::from(registry), SPEECH_CLASS])?;
        let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, 0x82B6_DE10, FRAME, &[class, key])? };
        let mut player_at = NO_FIELD;
        if collection as u32 != 0 {
            let held = collection as u32;
            let field = g.u32(held.wrapping_add(0x24))?;
            // A lwarx/stwcx. count increment: on the one guest thread, a load and a store.
            let count = g.u32(held.wrapping_add(4))?.wrapping_add(1);
            g.set_u32(held.wrapping_add(4), count)?;
            if field != 0 {
                player_at = field;
            }
        }
        let player = g.u32(player_at)?;
        if (player as i32) < 0x68 {
            let key = g.u64(entry)?;
            g.set_u64(this.wrapping_add(player.wrapping_add(0x37CF) << 3), key)?;
        }
        if collection as u32 != 0 {
            call(cpu, g, game, RELEASE, FRAME, &[collection])?;
        }
        entry = entry.wrapping_add(8);
    }
    if first != 0 {
        let bytes = g.u32(vector.wrapping_add(8))?.wrapping_sub(first) & !7;
        let board = g.u32(BOARD)?;
        let vectors = u64::from(g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?).wrapping_add(0x588);
        let target = g.u32(g.u32(vectors as u32)?.wrapping_add(0xC))?;
        call(cpu, g, game, target, FRAME, &[vectors, u64::from(first), u64::from(bytes)])?;
    }
    Ok(())
}

/// `sub_82AD6BA0(this, count, bounds)`: rebuilds a spatial grid for `count` cells: the cell array at
/// `(this + 0x5F) & ~0x1F` (`+0x34`), `count` at `+0x20`, `count / 2 + 1` rows at `+0x24`, the row
/// table after the cells (32-byte aligned, `+0x2C`) and its end (`+0x30`). The bounds (two vectors at
/// `bounds`) are widened about their centre to a cube: half the span times the 0.5 at 0x8209975C,
/// its largest of x, y and z taken through the stack scratch below r1 (`fsel` on single floats), then
/// stored at `+0`/`+0x10`. The first row gets {0, 0, -1, 0xFF, eight -1 halfwords, eight zero bytes},
/// rows 2.. their numbers, the last row's first halfword -1, and `+0x28` = 1. Returns `this`.
pub(crate) fn rebuild_grid(cpu: &mut Cpu, g: &mut Guest, this_raw: u64, count_raw: u64, bounds_raw: u64) -> Result<u64> {
    use crate::fp::{fsel, load_single, store_single, sub_single};
    use crate::vmx;
    use core::arch::x86_64::*;
    let this = this_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let (count, bounds) = (count_raw as u32, bounds_raw as u32);
    let sp = cpu.r[1] as u32;
    // std r31, -8(r1): the original borrows r31 as its scratch pointer.
    g.set_u64(sp.wrapping_sub(8), cpu.r[31])?;
    let aligned = this.wrapping_add(0x5F) & !0x1F;
    g.set_u32(field(0x20), count)?;
    let rows = (count >> 1).wrapping_add(1);
    g.set_u32(field(0x34), aligned)?;
    g.set_u32(field(0x24), rows)?;
    let cells = (count << 5).wrapping_add(aligned).wrapping_add(0x1F) & !0x1F;
    g.set_u32(field(0x2C), cells)?;
    g.set_u32(field(0x30), (rows << 5).wrapping_add(cells))?;
    let scratch = sp.wrapping_sub(0x20);
    unsafe {
        let low = vmx::lvx128_ps(g, bounds)?;
        let half = vmx::lvlx128(g, 0x8209_975C)?;
        let high = vmx::lvx128_ps(g, bounds.wrapping_add(0x10))?;
        let half = _mm_castsi128_ps(_mm_shuffle_epi32::<{ vmx::SPLAT_W0 }>(half));
        let extent = vmx::vmulfp(vmx::vsubfp(high, low), half);
        let centre = vmx::vmulfp(vmx::vaddfp(high, low), half);
        vmx::stvx128_ps(g, scratch, extent)?;
        let z = load_single(g, sp.wrapping_sub(0x18))?;
        let x = load_single(g, scratch)?;
        let y = load_single(g, sp.wrapping_sub(0x1C))?;
        let wider = fsel(sub_single(x, y), x, y);
        let widest = fsel(sub_single(wider, z), wider, z);
        for offset in [0x20, 0x1C, 0x18] {
            store_single(g, sp.wrapping_sub(offset), widest)?;
        }
        g.set_u32(sp.wrapping_sub(0x14), 0)?;
        let extent = vmx::lvx128_ps(g, scratch)?;
        vmx::stvx128_ps(g, this, vmx::vsubfp(centre, extent))?;
        vmx::stvx128_ps(g, this.wrapping_add(0x10), vmx::vaddfp(centre, extent))?;
    }
    let table = g.u32(field(0x2C))?;
    for (offset, half) in [(0, 0u16), (2, 0), (4, 0xFFFF), (6, 0)] {
        g.set_u16(table.wrapping_add(offset), half)?;
    }
    let mut bit = 1u32;
    for k in 0..8u32 {
        g.set_u16(table.wrapping_add(8 + 2 * k), 0xFFFF)?;
        g.set_u8(table.wrapping_add(0x18 + k), 0)?;
        let mask = u32::from(g.u16(table.wrapping_add(6))?) | bit;
        bit = bit.rotate_left(1);
        g.set_u16(table.wrapping_add(6), mask as u16)?;
    }
    let mut row = 1u32;
    if g.u32(field(0x24))?.wrapping_sub(1) > 1 {
        let mut offset = 0x20u32;
        loop {
            let table = g.u32(field(0x2C))?;
            row = row.wrapping_add(1);
            g.set_u16(table.wrapping_add(offset), row as u16)?;
            offset = offset.wrapping_add(0x20);
            if row >= g.u32(field(0x24))?.wrapping_sub(1) {
                break;
            }
        }
    }
    let (rows, table) = (g.u32(field(0x24))?, g.u32(field(0x2C))?);
    g.set_u16((rows << 5).wrapping_add(table).wrapping_sub(0x20), 0xFFFF)?;
    g.set_u32(field(0x28), 1)?;
    Ok(this_raw)
}

/// `sub_828DBD98(this)`: constructs the async manager: four empty lists at `+0x2EE0C`, `+0x2EE1C`,
/// `+0x2EE2C` and `+0x2EE3C`, byte `+0x30414` cleared, 1920 0x64-byte records from `+0xC` reset
/// (zero words, 3 at their `+4` and `+0x5C`, cleared bytes), then 40 "tAsyncInfo" blocks (0x11C
/// bytes, virtual 2 of the board allocator `[0x83036220]`; the board made in line when missing,
/// [`super::sounds::board_singleton`]) appended to the first list (`sub_828EB808(list, &block)`, the
/// block in the frame at `+0x54`), then `+0x2EE4C` and 16 0x1C-byte records from `+0x30254`
/// cleared. Returns `this`.
pub(crate) fn construct_async_manager(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x100;
    let this = this_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    for list in [0x2_EE0C, 0x2_EE1C, 0x2_EE2C, 0x2_EE3C] {
        let anchor = field(list);
        for offset in [0, 4, 8] {
            g.set_u32(anchor.wrapping_add(offset), 0)?;
        }
        g.set_u32(anchor, anchor)?;
        g.set_u32(anchor.wrapping_add(4), anchor)?;
    }
    g.set_u8(field(0x3_0414), 0)?;
    let mut at = field(0x58);
    for _ in 0..0x30 * 0x28 {
        g.set_u32(at.wrapping_sub(0x4C), 0)?;
        g.set_u32(at.wrapping_sub(0x44), 0)?;
        g.set_u32(at, 0)?;
        g.set_u32(at.wrapping_add(4), 0)?;
        g.set_u8(at.wrapping_add(0xC), 0)?;
        g.set_u32(at.wrapping_add(0x10), 3)?;
        g.set_u8(at.wrapping_sub(0x40), 0)?;
        g.set_u32(at.wrapping_sub(0x48), 3)?;
        g.set_u8(at.wrapping_add(0x14), 0)?;
        g.set_u32(at.wrapping_add(8), 0)?;
        at = at.wrapping_add(0x64);
    }
    let slot = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x54);
    for _ in 0..0x28 {
        let heap = g.u32(BOARD_HEAP)?;
        let board = super::sounds::board_singleton(cpu, g, game, FRAME)?;
        let allocator = board_allocator(g, board, heap)?;
        let target = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
        let block = call(cpu, g, game, target, FRAME, &[allocator, 0x11C, 0xFFFF_FFFF_8217_4AF0, 1])?;
        g.set_u32(slot, block as u32)?;
        call(cpu, g, game, 0x828E_B808, FRAME, &[this_raw.wrapping_add(0x2_EE0C), u64::from(slot)])?;
    }
    g.set_u32(field(0x2_EE4C), 0)?;
    let mut at = field(0x3_0258);
    for _ in 0..0x10 {
        g.set_u32(at.wrapping_sub(4), 0)?;
        g.set_u32(at.wrapping_add(0x10), 0)?;
        for offset in 0..5 {
            g.set_u8(at.wrapping_add(offset), 0)?;
        }
        g.set_u32(at.wrapping_add(8), 0)?;
        g.set_u32(at.wrapping_add(0xC), 0)?;
        g.set_u8(at.wrapping_add(0x14), 0)?;
        at = at.wrapping_add(0x1C);
    }
    Ok(this_raw)
}

/// For `sub_82EC05C0`: links `node` last on the uncounted list `anchor` ({next, prev}).
fn link_last(g: &mut Guest, anchor: u32, node: u32) -> Result<()> {
    let prev = g.u32(anchor.wrapping_add(4))?;
    g.set_u32(node, anchor)?;
    g.set_u32(node.wrapping_add(4), prev)?;
    g.set_u32(anchor.wrapping_add(4), node)?;
    let prev = g.u32(node.wrapping_add(4))?;
    g.set_u32(prev, node)
}

/// `sub_82EC05C0(this, count, base, size, chunk, flag)`: constructs the stream manager 'STRM': its
/// lock (`+8`), three empty lists (`+0x30` free, `+0x38` busy, `+0x40`), the state words and bytes
/// (`+0x1A0`..`+0x224`, -3 at `+0x1A8`, 0x82B61BB8 at `+0x1BC`, `flag` at `+0x210`), `count` 0x148-byte
/// requests from the file-system allocator `[0x8308454C]` ("rw::core::filesystem::Manager::Allocate",
/// virtual 1 with alignment 4) chained by `+0xC` and numbered, the window over `base`/`size` (`+0x48`..
/// `+0x8C`: size / 3 at `+0x60`, -1000/1000, the handler 0x82EBF918), 0x100 bytes from `+0x90` cleared
/// (`sub_82F52040`), the chunk size (`+0x200`, `chunk` or `size / 6` rounded up to 2 KB), and two
/// list nodes from the same allocator: {this, 1} on the busy list and {0, 0, 1} on the free list.
/// Returns `this`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn construct_stream_manager(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, count_raw: u64, base_raw: u64, size_raw: u64, chunk_raw: u64, flag_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xB0;
    const ALLOCATOR: u32 = 0x8308_454C;
    const NAME: u64 = 0xFFFF_FFFF_8213_9AC4;
    let this = this_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    g.set_u32(field(4), 0)?;
    g.set_u32(this, 0x5354_524D)?;
    call(cpu, g, game, INIT_LOCK, FRAME, &[this_raw.wrapping_add(8)])?;
    let (free, busy, idle) = (field(0x30), field(0x38), field(0x40));
    g.set_u32(field(0x2C), count_raw as u32)?;
    g.set_u32(field(0x28), 0)?;
    for (offset, word) in [(0x34, free), (0x30, free), (0x3C, busy), (0x38, busy), (0x44, idle), (0x40, idle), (0x1A8, -3i32 as u32),
                           (0x1B0, 0), (0x1BC, 0x82B6_1BB8)] {
        g.set_u32(field(offset), word)?;
    }
    g.set_u8(field(0x1AC), 0)?;
    g.set_u8(field(0x1AD), 0)?;
    g.set_u32(field(0x1B4), 0)?;
    let allocator = g.u32(ALLOCATOR)?;
    g.set_u32(field(0x1B8), 0)?;
    g.set_u64(field(0x1C0), 0)?;
    g.set_u64(field(0x1C8), 0)?;
    g.set_u32(field(0x1D0), 0)?;
    g.set_u64(field(0x1D8), 0)?;
    for offset in [0x1E0, 0x1E4, 0x1E8, 0x1EC] {
        g.set_u32(field(offset), 0)?;
    }
    g.set_u8(field(0x1F0), 1)?;
    g.set_u32(field(0x1A0), 0)?;
    g.set_u32(field(0x1A4), 0)?;
    g.set_u32(field(0x210), flag_raw as u32)?;
    for offset in [0x214, 0x218, 0x21C, 0x220, 0x224] {
        g.set_u32(field(offset), 0)?;
    }
    let bytes = u64::from(g.u32(field(0x2C))?) * 0x148;
    let target = g.u32(g.u32(allocator)?.wrapping_add(4))?;
    let requests = call(cpu, g, game, target, FRAME, &[u64::from(allocator), bytes, NAME, 0, 4, 0])? as u32;
    let (base, size) = (base_raw as u32, size_raw as u32);
    g.set_u32(field(0x28), requests)?;
    for (offset, word) in [(0x48, base), (0x4C, base), (0x6C, base), (0x70, base), (0x50, base.wrapping_add(size)), (0x54, 0),
                           (0x58, -1000i32 as u32), (0x5C, 1000), (0x60, (size as i32 / 3) as u32)] {
        g.set_u32(field(offset), word)?;
    }
    g.set_u8(field(0x64), 0)?;
    for (offset, word) in [(0x68, 0), (0x74, base), (0x78, 0), (0x7C, 0), (0x80, 0), (0x84, requests), (0x88, 0x82EB_F918), (0x8C, 0)] {
        g.set_u32(field(offset), word)?;
    }
    call(cpu, g, game, 0x82F5_2040, FRAME, &[this_raw.wrapping_add(0x90), 0, 0x100])?;
    g.set_u32(field(0x190), 0)?;
    g.set_u32(field(0x200), chunk_raw as u32)?;
    if chunk_raw as u32 == 0 {
        g.set_u32(field(0x200), ((size as i32 / 6) as u32).wrapping_add(0x7FF) & !0x7FF)?;
    }
    if g.u32(field(0x2C))? as i32 > 0 {
        let (mut number, mut offset) = (0u32, 0u32);
        loop {
            let request = g.u32(field(0x28))?.wrapping_add(offset);
            g.set_u32(request, number)?;
            number = number.wrapping_add(1);
            g.set_u32(request.wrapping_add(4), 0)?;
            let next = g.u32(field(0x28))?.wrapping_add(offset).wrapping_add(0x148);
            g.set_u32(request.wrapping_add(0x138), 0)?;
            offset = offset.wrapping_add(0x148);
            g.set_u32(request.wrapping_add(0xC), next)?;
            if number as i32 >= g.u32(field(0x2C))? as i32 {
                break;
            }
        }
    }
    let (count, requests) = (g.u32(field(0x2C))?, g.u32(field(0x28))?);
    let allocator = g.u32(ALLOCATOR)?;
    // The last request's `+0xC` link.
    g.set_u32((u64::from(count) * 0x148).wrapping_add(u64::from(requests)).wrapping_sub(0x13C) as u32, 0)?;
    let target = g.u32(g.u32(allocator)?.wrapping_add(4))?;
    let node = call(cpu, g, game, target, FRAME, &[u64::from(allocator), 0x18, NAME, 0, 4, 0])? as u32;
    if node != 0 {
        for (offset, word) in [(8, this), (0xC, 1), (0x10, 0), (0x14, 0), (0, 0), (4, 0)] {
            g.set_u32(node.wrapping_add(offset), word)?;
        }
    }
    link_last(g, busy, node)?;
    let allocator = g.u32(ALLOCATOR)?;
    let target = g.u32(g.u32(allocator)?.wrapping_add(4))?;
    let node = call(cpu, g, game, target, FRAME, &[u64::from(allocator), 0x14, NAME, 0, 4, 0])? as u32;
    if node != 0 {
        for (offset, word) in [(8, 0), (0xC, 0), (0x10, 1), (0, 0), (4, 0)] {
            g.set_u32(node.wrapping_add(offset), word)?;
        }
    }
    link_last(g, free, node)?;
    Ok(this_raw)
}
