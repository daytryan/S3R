//! Round 18: the speech cluster (the speech dispatch and its settings handlers, the front end and
//! its map and string helpers), then boot-time leaves.

use super::call;
use super::leaves::NO_FIELD;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const ALLOC_IN: u32 = 0x828A_AE90;
const ALLOC_ALIGNED: u32 = 0x828A_AD30;
const ENTER: u32 = 0x82F9_CB44;
const LEAVE: u32 = 0x82F9_CB54;
const RELEASE: u32 = 0x82B6_9978;
const ASSIGN_RANGE: u32 = 0x8248_0EF0;
const TREE_DECREMENT: u32 = 0x82B0_EC60;
const TREE_INSERT: u32 = 0x82B0_EDE0;
const INSERT_NODE: u32 = 0x824A_DAA0;
const FORMAT: u32 = 0x82AE_ABB0;
const NAMED_HEAP: u32 = 0x8247_6088;
const FRONT_END: u32 = 0x824A_D2F0;
const BUILD_FRONT_END: u32 = 0x825D_6EC0;
const CURRENT_THREAD: u32 = 0x82A3_FD78;
const TRACKED_COPY: u32 = 0x82B9_38D8;
const PLAY_SPEECH: u32 = 0x824A_4EE8;
const SPEECH_MUTED: u32 = 0x8248_7ED0;
const POINT_AT_COLLECTION: u32 = 0x8248_37D0;
const FIELD_NAME: u32 = 0x8248_38D0;
const FIELD_KIND: u32 = 0x8248_3878;
const FIELD_LINES: u32 = 0x8248_39D8;
const FAVOURED_SIDE: u32 = 0x8248_9958;
const REGISTRY_CLASS: u32 = 0x82B6_BC30;
const REGISTRY_FIND: u32 = 0x82B6_DE10;
const POINT_AT: u32 = 0x82B6_D218;
const FIELD_OF: u32 = 0x82B7_2420;
const APPLY_SETTING: u32 = 0x824A_A378;
const POST_EVENT: u32 = 0x824A_A858;
const PUSH_RECENT: u32 = 0x824A_7980;
const TAKE_RECENT: u32 = 0x824A_7B28;
const MANAGER: u32 = 0x830C_FDC4;
/// The key of a player without a speech collection of its own.
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;

/// Bytes of a NUL-terminated guest string, not counting the NUL.
fn strlen(g: &Guest, at: u32) -> Result<u32> {
    let mut end = at;
    while g.u8(end)? != 0 {
        end = end.wrapping_add(1);
    }
    Ok(end.wrapping_sub(at))
}

/// The 64-bit speech-collection key of player `index` in the speech object at `this`
/// (`this + 8 (index + 0x37CF)`), [`DEFAULT_KEY`] when 0.
fn speech_key(g: &Guest, this_raw: u64, index_raw: u64) -> Result<u64> {
    let at = (this_raw as u32).wrapping_add((index_raw as u32).wrapping_add(0x37CF) << 3);
    let key = g.u64(at)?;
    Ok(if key == 0 { DEFAULT_KEY } else { key })
}

/// `1 << (value - 1)` as the original's `slw` builds it: 0 for a value below 1 or above 32.
fn bit(value: u64) -> u32 {
    let shift = (value as u32).wrapping_sub(1);
    if shift >> 31 != 0 || shift & 0x20 != 0 {
        0
    } else {
        1 << (shift & 31)
    }
}

/// `sub_824AD3F0(this, text)`: an EASTL fixed string (a 0x100-byte buffer at `+0x14`) made from a
/// C string: its begin and end (`+0`, `+4`) and buffer pointer (`+0x10`) at the buffer, its capacity
/// end (`+8`) 0x100 bytes on, the buffer emptied, then `sub_82480EF0(this, text, text +
/// strlen(text))` assigns the text. Returns `this`.
pub(crate) fn make_fixed_string(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, text_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let this = this_raw as u32;
    let buffer = this.wrapping_add(0x14);
    g.set_u32(this.wrapping_add(0x10), buffer)?;
    g.set_u32(this.wrapping_add(4), buffer)?;
    g.set_u32(this, buffer)?;
    g.set_u32(this.wrapping_add(8), buffer.wrapping_add(0x100))?;
    g.set_u8(buffer, 0)?;
    let length = strlen(g, text_raw as u32)?;
    call(cpu, g, game, ASSIGN_RANGE, FRAME, &[this_raw, text_raw, text_raw.wrapping_add(u64::from(length))])?;
    Ok(this_raw)
}

/// `sub_824ADAA0(out, map, parent, value)`: a node for `value` (a signed key and a fixed string)
/// under `parent` in a `map<int, fixed_string<0x100>>`: on the right (1) unless `parent` is the
/// anchor (`map + 4`) or the key is below the parent's (`+0x10`). The 0x128-byte node comes from
/// `sub_828AAE90(0x128, 0xE, "xcore::eastl_alloc", 1)`; its value (`+0x10`, skipped when that address
/// is 0) gets the key and an empty string at `+0x14` (buffer `+0x28`) assigned from the value's string
/// range (`sub_82480EF0`). `sub_82B0EDE0(node, parent, anchor, side)` links it in; `[out]` = the node
/// and the size (`+0x14`) goes up. Returns `out`.
pub(crate) fn insert_node(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, map_raw: u64, parent_raw: u64, value_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x90;
    let (map, value) = (map_raw as u32, value_raw as u32);
    let anchor_raw = map_raw.wrapping_add(4);
    let side = if parent_raw as u32 == anchor_raw as u32 {
        0
    } else {
        let key = g.u32(value)? as i32;
        u64::from(key >= g.u32((parent_raw as u32).wrapping_add(0x10))? as i32)
    };
    let node_raw = call(cpu, g, game, ALLOC_IN, FRAME, &[0x128, 0xE, 0xFFFF_FFFF_822F_B850, 1])?;
    let at_raw = node_raw.wrapping_add(0x10);
    if at_raw as u32 != 0 {
        let at = at_raw as u32;
        let key = g.u32(value)?;
        let buffer = at.wrapping_add(0x18);
        g.set_u32(at, key)?;
        g.set_u32(at.wrapping_add(0x14), buffer)?;
        g.set_u32(at.wrapping_add(8), buffer)?;
        g.set_u32(at.wrapping_add(4), buffer)?;
        g.set_u32(at.wrapping_add(0xC), buffer.wrapping_add(0x100))?;
        g.set_u8(buffer, 0)?;
        let (last, first) = (g.u32(value.wrapping_add(8))?, g.u32(value.wrapping_add(4))?);
        call(cpu, g, game, ASSIGN_RANGE, FRAME, &[at_raw.wrapping_add(4), u64::from(first), u64::from(last)])?;
    }
    call(cpu, g, game, TREE_INSERT, FRAME, &[node_raw, parent_raw, anchor_raw, side])?;
    let size_at = map.wrapping_add(0x14);
    let size = g.u32(size_at)?;
    g.set_u32(out_raw as u32, node_raw as u32)?;
    g.set_u32(size_at, size.wrapping_add(1))?;
    Ok(out_raw)
}

/// `sub_824AD6B8(out, map, value)`: `insert` into the `map<int, fixed_string<0x100>>`. The search
/// from the root (`+0xC`) for the value's signed key keeps the last node and whether the key was
/// below it; if so that node steps back (`sub_82B0EC60`) unless it is the first (`+8`), where the
/// node goes in outright. An equal key already there gives `{that node, false}` in `out`, else the
/// new node ([`insert_node`] through `sub_824ADAA0`, into the frame at `+0x50`) and true. Returns
/// `out`.
pub(crate) fn insert_unique(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, map_raw: u64, value_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x70;
    let (out, map, value) = (out_raw as u32, map_raw as u32, value_raw as u32);
    let new_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let mut node = g.u32(map.wrapping_add(0xC))?;
    let mut parent = map_raw.wrapping_add(4);
    let mut less = true;
    if node != 0 {
        let key = g.u32(value)? as i32;
        loop {
            parent = u64::from(node);
            less = key < g.u32(node.wrapping_add(0x10))? as i32;
            node = g.u32(if less { node.wrapping_add(4) } else { node })?;
            if node == 0 {
                break;
            }
        }
    }
    let mut lower = parent;
    let insert = if less && parent as u32 == g.u32(map.wrapping_add(8))? {
        true
    } else {
        if less {
            // sub_82B0EC60 writes only r3: the original's r4, r6 and r9 survive it.
            lower = call(cpu, g, game, TREE_DECREMENT, FRAME, &[parent])?;
        }
        (g.u32((lower as u32).wrapping_add(0x10))? as i32) < g.u32(value)? as i32
    };
    if insert {
        call(cpu, g, game, INSERT_NODE, FRAME, &[u64::from(new_at), map_raw, parent, value_raw])?;
        let node = g.u32(new_at)?;
        g.set_u8(out.wrapping_add(4), 1)?;
        g.set_u32(out, node)?;
    } else {
        g.set_u32(out, lower as u32)?;
        g.set_u8(out.wrapping_add(4), 0)?;
    }
    Ok(out_raw)
}

/// `sub_8263B0D0(this)`: `sub_82AEABB0(this + 0xC4, 0x80, "ID_TAG_NONE")` (a formatted copy into
/// the tag; r6..r10 pass through as its unused variadic words), then the two runs of five
/// references at `+0x9C` and `+0xB0` are dropped: each set one is cleared and its count (`+4`) goes
/// down, the last reference deleting its object (virtual 0 with 1).
pub(crate) fn reset_references(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    call(cpu, g, game, FORMAT, FRAME, &[this_raw.wrapping_add(0xC4), 0x80, 0xFFFF_FFFF_821F_CB34])?;
    for first in [0x9Cu64, 0xB0] {
        for k in 0..5u64 {
            let slot = this_raw.wrapping_add(first + 4 * k) as u32;
            let object = g.u32(slot)?;
            if object == 0 {
                continue;
            }
            g.set_u32(slot, 0)?;
            // A lwarx/stwcx. decrement: on the one guest thread, a load and a store.
            let count_at = object.wrapping_add(4);
            let count = g.u32(count_at)?.wrapping_sub(1);
            g.set_u32(count_at, count)?;
            if count == 0 {
                let target = g.u32(g.u32(object)?)?;
                call(cpu, g, game, target, FRAME, &[u64::from(object), 1])?;
            }
        }
    }
    Ok(())
}

/// `sub_824AD2F0()`: the front end `[0x830CFE14]`, made on first use: 0x1E8 bytes ("Sk8::FE::
/// TheFrontEnd", flags 0x101, align 8, `sub_828AAD30`) from the heap that `sub_82476088(sp+0x50,
/// "Singleton")` names, stored, and built by `sub_825D6EC0` when allocated; `[0x830CFE10]` takes the
/// current thread's handle (`sub_82A3FD78`). Returns the front end.
pub(crate) fn front_end(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x70;
    const SINGLETON: u32 = 0x830C_FE14;
    let existing = g.u32(SINGLETON)?;
    if existing != 0 {
        return Ok(u64::from(existing));
    }
    let named = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let heap_at = call(cpu, g, game, NAMED_HEAP, FRAME, &[u64::from(named), 0xFFFF_FFFF_822F_BB54])?;
    let heap = g.u32(heap_at as u32)?;
    let object = call(cpu, g, game, ALLOC_ALIGNED, FRAME, &[0x1E8, u64::from(heap), 0xFFFF_FFFF_8218_A8A8, 0x101, 8])?;
    g.set_u32(SINGLETON, object as u32)?;
    if object as u32 != 0 {
        call(cpu, g, game, BUILD_FRONT_END, FRAME, &[object])?;
    }
    let thread = call(cpu, g, game, CURRENT_THREAD, FRAME, &[])?;
    let front_end = g.u32(SINGLETON)?;
    g.set_u32(0x830C_FE10, thread as u32)?;
    Ok(u64::from(front_end))
}

/// `sub_824A9D38(value)`: posts message 0x61363201 ({type, 0, 0x18, 0, value, byte 1} in the frame at
/// `+0x60`) to the front end's queue: under its lock (`front end + 0x40`), `sub_82B938D8(message,
/// &[front end + 0x34], 7)` copies it in.
pub(crate) fn post_front_end_message(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, value: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    g.set_u32(at(0x70), value)?;
    g.set_u32(at(0x64), 0)?;
    g.set_u32(at(0x60), 0x6136_3201)?;
    g.set_u32(at(0x68), 0x18)?;
    g.set_u32(at(0x6C), 0)?;
    g.set_u8(at(0x74), 1)?;
    let queue = call(cpu, g, game, FRONT_END, FRAME, &[])?.wrapping_add(0x30);
    let lock = queue.wrapping_add(0x10);
    call(cpu, g, game, ENTER, FRAME, &[lock])?;
    let word = g.u32((queue as u32).wrapping_add(4))?;
    g.set_u32(at(0x50), word)?;
    call(cpu, g, game, TRACKED_COPY, FRAME, &[u64::from(at(0x60)), u64::from(at(0x50)), 7])?;
    call(cpu, g, game, LEAVE, FRAME, &[lock]).map(drop)
}

/// `sub_824AA378(this, id, value, settings)`: one front-end setting into `settings`. Ids 0x600B and
/// 0x6038 put [`bit`]`(value)` at `+0x1C`, 0x606C at `+0x44`; 0x6000 also plays speech (kind 0x27,
/// id 0x190, `sub_824A4EE8`); 0x60AF first puts the bit of the favoured side (`sub_82489958([0x830CFDC4])`,
/// when nonzero) at `+0x7C`. Ids 0x6004 and 0x6032 with a value of 0 or more reference player
/// `value`'s speech collection (`sub_824837D0` into the frame at `+0x50`), copy its name (field
/// `sub_824838D0`, to `+8`) and kind (`sub_82483878`, to `+0x2C`), play speech (`value`, 0x191) and
/// release the reference.
pub(crate) fn apply_setting(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, id: u32, value_raw: u64, settings: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let id = id as i32;
    match id {
        0x600B | 0x6038 => g.set_u32(settings.wrapping_add(0x1C), bit(value_raw)),
        0x606C => g.set_u32(settings.wrapping_add(0x44), bit(value_raw)),
        0x6000 => {
            g.set_u32(settings.wrapping_add(0x1C), bit(value_raw))?;
            call(cpu, g, game, PLAY_SPEECH, FRAME, &[this_raw, 0x27, 0x190, 0, 0]).map(drop)
        }
        0x60AF => {
            let manager = g.u32(MANAGER)?;
            let side = call(cpu, g, game, FAVOURED_SIDE, FRAME, &[u64::from(manager)])?;
            if side as u32 != 0 {
                g.set_u32(settings.wrapping_add(0x7C), bit(side))?;
            }
            g.set_u32(settings.wrapping_add(0x1C), bit(value_raw))
        }
        0x6004 | 0x6032 => {
            if (value_raw as u32 as i32) <= -1 {
                return Ok(());
            }
            let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
            let reference = sp.wrapping_add(0x50);
            g.set_u32(sp.wrapping_add(0x54), NO_FIELD)?;
            g.set_u32(reference, 0)?;
            let key = speech_key(g, this_raw, value_raw)?;
            g.set_u32(sp.wrapping_add(0x58), 0)?;
            g.set_u32(sp.wrapping_add(0x5C), 0)?;
            call(cpu, g, game, POINT_AT_COLLECTION, FRAME, &[u64::from(reference), key])?;
            let name = call(cpu, g, game, FIELD_NAME, FRAME, &[u64::from(reference)])?;
            let name = g.u32(name as u32)?;
            g.set_u32(settings.wrapping_add(8), name)?;
            let kind = call(cpu, g, game, FIELD_KIND, FRAME, &[u64::from(reference)])?;
            let kind = g.u32(kind as u32)?;
            g.set_u32(settings.wrapping_add(0x2C), kind)?;
            call(cpu, g, game, PLAY_SPEECH, FRAME, &[this_raw, value_raw, 0x191, 0, 0])?;
            let collection = g.u32(reference)?;
            if collection != 0 {
                call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `sub_824AA148(this, id, value, extra)`: a settings event. The message in the frame at `+0x50`
/// ({id, a halfword, value, 1, 3}) goes onto the recent list (`sub_824A7980`) and, when its
/// halfword is 0, off again (`sub_824A7B28`). A `value` among the 63 {result, key} pairs at
/// 0x8224ED38 gives the halfword (its result's low half) and fills a settings block at `+0x80` (32
/// words cleared from `+0x84`): its first word is field 0x6F9C8A27E4CD37DC (`sub_82B72420`) of player
/// `id`'s speech collection (class 0xD3B2C1F36DA3B433 in the registry `[0x83084614]`,
/// `sub_82B6BC30`/`sub_82B6DE10`, referenced at `+0x70` by `sub_82B6D218`), or the word at 0x830D0850;
/// `sub_824AA378(this, result, extra, block)` and `sub_824AA858(this, result, block)` follow and the
/// reference is released.
pub(crate) fn handle_setting_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, id_raw: u64, value_raw: u64, extra_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x150;
    const TABLE: u32 = 0x8224_ED38;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    g.set_u32(at(0x50), id_raw as u32)?;
    g.set_u32(at(0x58), value_raw as u32)?;
    g.set_u32(at(0x5C), 1)?;
    g.set_u16(at(0x54), 0)?;
    g.set_u32(at(0x60), 3)?;
    let mut found = None;
    for k in 0..0x3Fu32 {
        if g.u32(TABLE + 4 + 8 * k)? == value_raw as u32 {
            found = Some(TABLE + 8 * k);
            break;
        }
    }
    let mut half = 0;
    if let Some(entry) = found {
        for offset in [0x84u32, 0x88, 0x8C, 0x90, 0x94] {
            g.set_u32(at(offset), 0)?;
        }
        let result = g.u32(entry)?;
        g.set_u32(at(0x98), 0)?;
        half = result as u16;
        g.set_u32(at(0x9C), 0)?;
        let key = g.u64((this_raw as u32).wrapping_add((id_raw as u32).wrapping_add(0x37CF) << 3))?;
        for offset in (0xA0u32..=0x100).step_by(4) {
            g.set_u32(at(offset), 0)?;
        }
        g.set_u16(at(0x54), half)?;
        g.set_u32(at(0x70), 0)?;
        g.set_u32(at(0x78), 0)?;
        g.set_u32(at(0x7C), 0)?;
        g.set_u32(at(0x74), NO_FIELD)?;
        let key = if key == 0 { DEFAULT_KEY } else { key };
        let registry = g.u32(0x8308_4614)?;
        let class = call(cpu, g, game, REGISTRY_CLASS, FRAME, &[u64::from(registry), 0xD3B2_C1F3_6DA3_B433])?;
        let collection = if class as u32 != 0 { call(cpu, g, game, REGISTRY_FIND, FRAME, &[class, key])? } else { 0 };
        call(cpu, g, game, POINT_AT, FRAME, &[u64::from(at(0x70)), collection])?;
        let reference = g.u32(at(0x70))?;
        let mut first_at = NO_FIELD;
        if reference != 0 {
            let field = call(cpu, g, game, FIELD_OF, FRAME, &[u64::from(reference), 0x6F9C_8A27_E4CD_37DC, 0])?;
            if field as u32 != 0 {
                first_at = field as u32;
            }
        }
        let first = g.u32(first_at)?;
        let result = g.u32(entry)?;
        g.set_u32(at(0x80), first)?;
        call(cpu, g, game, APPLY_SETTING, FRAME, &[this_raw, u64::from(result), extra_raw, u64::from(at(0x80))])?;
        let result = g.u32(entry)?;
        call(cpu, g, game, POST_EVENT, FRAME, &[this_raw, u64::from(result), u64::from(at(0x80))])?;
        if reference != 0 {
            call(cpu, g, game, RELEASE, FRAME, &[u64::from(reference)])?;
        }
    }
    call(cpu, g, game, PUSH_RECENT, FRAME, &[this_raw, u64::from(at(0x50))])?;
    if half == 0 {
        call(cpu, g, game, TAKE_RECENT, FRAME, &[this_raw, u64::from(at(0x50))])?;
    }
    Ok(())
}

/// `sub_824A4EE8(this, kind, id, flag, extra)`: play speech. Nothing (0) while `sub_82487ED0` says
/// speech is held. Ids from 5000 on are scripted lines ([`play_scripted`]). Otherwise, with an
/// empty reference in the frame at `+0x60`: kind 0x28 goes to `sub_824ACBC0(this, id, extra)` and
/// kinds 0x23/0x24 to `sub_824AA148(this, kind, id, extra)`. Kind 0x27 picks a line
/// (`sub_824F7708`/`sub_824F8248` with the manager `[0x830CFDC4]`'s `+0x2C0`/`+0x2C4` for a set or
/// clear `flag`, the frame's `+0x50`, `+0x70`, `+0xA0`, `+0x54`) whose player's speech collection
/// (`sub_824837D0`) decides: with lines (field `sub_824839D8`), the id's kind among the 81 pairs at
/// 0x8224EF30 (0x207E without; 0x2026/0x2035 become 0x207A/0x207B for a positive `+0x54`) is queued
/// unless 0x207E (`sub_824ABA18(this, player, [+0x50], kind, sp+0x70, 0, 0)`); without, the id's kind
/// among the 73 pairs at 0x8224F1B8 (unless 0x126) is asked for (`sub_824AC560(this, kind, player,
/// sp+0xA0, 2, 0)`). Any other kind's collection routes to `sub_824AB590(this, kind, id)` with lines,
/// else `sub_824AC050(this, kind, id, extra)`. The reference is released; the answer is 1.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_speech(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, kind_raw: u64, id_raw: u64, flag_raw: u64, extra_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0x220;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    if call(cpu, g, game, SPEECH_MUTED, FRAME, &[])? as u8 != 0 {
        return Ok(0);
    }
    if id_raw as u32 as i32 >= 0x1388 {
        return play_scripted(cpu, g, game, this_raw, kind_raw, id_raw, sp);
    }
    g.set_u32(at(0x60), 0)?;
    g.set_u32(at(0x64), NO_FIELD)?;
    g.set_u32(at(0x68), 0)?;
    g.set_u32(at(0x6C), 0)?;
    let id = id_raw as u32;
    match kind_raw as u32 as i32 {
        0x28 => {
            call(cpu, g, game, 0x824A_CBC0, FRAME, &[this_raw, id_raw, extra_raw])?;
            return Ok(1);
        }
        0x23 | 0x24 => {
            call(cpu, g, game, 0x824A_A148, FRAME, &[this_raw, kind_raw, id_raw, extra_raw])?;
            return Ok(1);
        }
        0x27 => {
            for offset in [0x70u32, 0x74] {
                g.set_u32(at(offset), 0)?;
            }
            g.set_u32(at(0x50), u32::MAX)?;
            g.set_u32(at(0x54), u32::MAX)?;
            for offset in [0x78u32, 0x7C, 0x80, 0x84] {
                g.set_u32(at(offset), 0)?;
            }
            let manager = g.u32(MANAGER)?;
            for offset in [0x88u32, 0x8C, 0x90, 0x94] {
                g.set_u32(at(offset), 0)?;
            }
            for offset in (0xA0u32..=0xD4).step_by(4) {
                g.set_u32(at(offset), 0)?;
            }
            let (picker, source) = if flag_raw as u8 == 0 { (0x824F_8248, 0x2C4) } else { (0x824F_7708, 0x2C0) };
            let source = g.u32(manager.wrapping_add(source))?;
            let args = [u64::from(source), u64::from(at(0x50)), u64::from(at(0x70)), u64::from(at(0xA0)), u64::from(at(0x54))];
            let player = call(cpu, g, game, picker, FRAME, &args)?;
            let key = speech_key(g, this_raw, player)?;
            call(cpu, g, game, POINT_AT_COLLECTION, FRAME, &[u64::from(at(0x60)), key])?;
            let lines = call(cpu, g, game, FIELD_LINES, FRAME, &[u64::from(at(0x60))])?;
            if g.u32(lines as u32)? != 0 {
                let mut kind = 0x207E;
                for k in 0..81u32 {
                    if g.u32(0x8224_EF34 + 8 * k)? == id {
                        kind = g.u32(0x8224_EF30 + 8 * k)?;
                        break;
                    }
                }
                if g.u32(at(0x54))? as i32 > 0 {
                    kind = match kind {
                        0x2026 => 0x207A,
                        0x2035 => 0x207B,
                        other => other,
                    };
                }
                if kind != 0x207E {
                    let owner = g.u32(at(0x50))?;
                    let args = [this_raw, player, u64::from(owner), u64::from(kind), u64::from(at(0x70)), 0, 0];
                    call(cpu, g, game, 0x824A_BA18, FRAME, &args)?;
                }
            } else {
                for k in 0..73u32 {
                    if g.u32(0x8224_F1BC + 8 * k)? == id {
                        let kind = g.u32(0x8224_F1B8 + 8 * k)?;
                        if kind != 0x126 {
                            call(cpu, g, game, 0x824A_C560, FRAME, &[this_raw, u64::from(kind), player, u64::from(at(0xA0)), 2, 0])?;
                        }
                        break;
                    }
                }
            }
        }
        _ => {
            let key = speech_key(g, this_raw, kind_raw)?;
            call(cpu, g, game, POINT_AT_COLLECTION, FRAME, &[u64::from(at(0x60)), key])?;
            let lines = call(cpu, g, game, FIELD_LINES, FRAME, &[u64::from(at(0x60))])?;
            if g.u32(lines as u32)? != 0 {
                call(cpu, g, game, 0x824A_B590, FRAME, &[this_raw, kind_raw, id_raw])?;
            } else {
                call(cpu, g, game, 0x824A_C050, FRAME, &[this_raw, kind_raw, id_raw, extra_raw])?;
            }
        }
    }
    let reference = g.u32(at(0x60))?;
    if reference != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(reference)])?;
    }
    Ok(1)
}

/// For `sub_824A4EE8` (frame `sp`): a scripted line (id 5000 on), by the script state at
/// `+0x1BD28`. State 2 plays only the opening line (kind 0x1F, id 0x164A): byte `+0x1BDDA` = 1,
/// kind and id to `+0x1BDDC`/`+0x1BDE0`, then virtual 2 with 1. State 0 marks the bytes `+0x472` and
/// `+0x476` of `[+0xC]`, keeps the kind and id at `+0x1BD2C`/`+0x1BD30` and `+0x1BD38`/`+0x1BD3C`,
/// and looks for them on the line list at `+0x1BD68` (entries `[node+8]` = {kind, id, ..}). A listed
/// line: virtual 2 with 1, the next deck record (`sub_82482130(entry, sp+0x54, sp+0x50, sp+0x5C)`),
/// its text copied to `sp+0xE0` with the last character replaced by the halfword at 0x8224E964, the
/// entry's `+8` found (`sub_82657938(sp+0x58, this + 0x1BD78, sp+0x50)`), and the voice started
/// (`sub_82C5DC80([+0xC], [sp+0x54], 0, sp+0xE0, [found+0x14], sp+0x70, 0)` with the mode (2 for kinds
/// 0x1F/0x28, 3 for 0x23/0x24, else 0) at `+0x80`, the id at `+0x7C` and 0xDEADBEEF at `+0x90`); the
/// state becomes 1, and when the record's word is in the table sets (`sub_8290D1D8`) it is posted to
/// the front end (`sub_824A9D38`, when set) and kept at `+0x1BD34`. Any other state, or a line not
/// listed, plays nothing. Byte `+0x1BDD9` records whether nothing played; the answer is whether
/// something did.
fn play_scripted(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, kind_raw: u64, id_raw: u64, sp: u32) -> Result<u64> {
    const FRAME: u32 = 0x220;
    let this = this_raw as u32;
    let field = |offset: u32| this.wrapping_add(offset);
    let (kind, id) = (kind_raw as u32, id_raw as u32);
    let state_at = field(0x1_BD28);
    let mut played = true;
    match g.u32(state_at)? {
        2 => {
            if kind as i32 == 0x1F && id as i32 == 0x164A {
                let target = g.u32(g.u32(this)?.wrapping_add(8))?;
                g.set_u8(field(0x1_BDDA), 1)?;
                g.set_u32(field(0x1_BDDC), kind)?;
                g.set_u32(field(0x1_BDE0), id)?;
                call(cpu, g, game, target, FRAME, &[this_raw, 1])?;
            }
        }
        0 => {
            let list = field(0x1_BD68);
            g.set_u8(g.u32(field(0xC))?.wrapping_add(0x472), 1)?;
            g.set_u8(g.u32(field(0xC))?.wrapping_add(0x476), 1)?;
            let mut node = g.u32(list)?;
            for (offset, word) in [(0x1_BD2C, kind), (0x1_BD30, id), (0x1_BD38, kind), (0x1_BD3C, id)] {
                g.set_u32(field(offset), word)?;
            }
            let mut entry = None;
            while node != list {
                let candidate = g.u32(node.wrapping_add(8))?;
                if g.u32(candidate)? == kind && g.u32(candidate.wrapping_add(4))? == id {
                    entry = Some(candidate);
                    break;
                }
                node = g.u32(node)?;
            }
            match entry {
                Some(entry) => play_listed(cpu, g, game, this_raw, kind, id, entry, sp)?,
                None => played = false,
            }
        }
        _ => played = false,
    }
    g.set_u8(field(0x1_BDD9), u8::from(!played))?;
    Ok(u64::from(played))
}

/// For `sub_824A4EE8`: a listed scripted line `entry` starts (see [`play_scripted`]).
#[allow(clippy::too_many_arguments)]
fn play_listed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, kind: u32, id: u32, entry: u32, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x220;
    let at = |offset: u32| sp.wrapping_add(offset);
    let this = this_raw as u32;
    let target = g.u32(g.u32(this)?.wrapping_add(8))?;
    call(cpu, g, game, target, FRAME, &[this_raw, 1])?;
    let mode: u32 = match kind.wrapping_sub(0x1F) {
        0 | 9 => 2,
        4 | 5 => 3,
        _ => 0,
    };
    for offset in [0x54u32, 0x50, 0x5C] {
        g.set_u32(at(offset), 0)?;
    }
    let args = [u64::from(entry), u64::from(at(0x54)), u64::from(at(0x50)), u64::from(at(0x5C))];
    call(cpu, g, game, 0x8248_2130, FRAME, &args)?;
    let source = g.u32(at(0x50))?;
    let text = at(0xE0);
    let mut k = 0u32;
    loop {
        let byte = g.u8(source.wrapping_add(k))?;
        g.set_u8(text.wrapping_add(k), byte)?;
        k = k.wrapping_add(1);
        if byte == 0 {
            break;
        }
    }
    let length = strlen(g, text)?;
    let suffix = g.u16(0x8224_E964)?;
    g.set_u16(text.wrapping_add(length).wrapping_sub(1), suffix)?;
    let word = g.u32(entry.wrapping_add(8))?;
    g.set_u32(at(0x50), word)?;
    call(cpu, g, game, 0x8265_7938, FRAME, &[u64::from(at(0x58)), this_raw.wrapping_add(0x1_BD78), u64::from(at(0x50))])?;
    g.set_u32(at(0x80), mode)?;
    g.set_u16(at(0x7C), id as u16)?;
    let found = g.u32(at(0x58))?;
    g.set_u32(at(0x90), 0xDEAD_BEEF)?;
    let (voice, value) = (g.u32(this.wrapping_add(0xC))?, g.u32(at(0x54))?);
    let first = g.u32(found.wrapping_add(0x14))?;
    let args = [u64::from(voice), u64::from(value), 0, u64::from(text), u64::from(first), u64::from(at(0x70)), 0];
    call(cpu, g, game, 0x82C5_DC80, FRAME, &args)?;
    g.set_u32(this.wrapping_add(0x1_BD28), 1)?;
    g.set_u32(at(0x58), u32::MAX)?;
    let record = g.u32(at(0x5C))?;
    if call(cpu, g, game, 0x8290_D1D8, FRAME, &[u64::from(record), u64::from(at(0x58))])? as u32 != 0 {
        if record != 0 {
            call(cpu, g, game, 0x824A_9D38, FRAME, &[u64::from(record)])?;
        }
        g.set_u32(this.wrapping_add(0x1_BD34), record)?;
    }
    Ok(())
}

/// For `sub_824A5A08`: a list node's `push_back` onto the list `anchor` ({next, prev, size}).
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

/// For `sub_824A5A08`: the audio board singleton made in line (as `sub_828AB0E8` makes it, see
/// [`super::sounds::board_singleton`]) with the original's frame slots: `sub_82EDF818(status)` and the
/// duplicated thread handle at `out`. Returns the board `[0x830CFEEC]` read back.
fn make_board(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, status: u32, out: u32) -> Result<u32> {
    const BOARD: u32 = 0x830C_FE80;
    g.set_u32(0x830C_FEEC, BOARD)?;
    g.set_u32(BOARD, 0x8231_77A8)?;
    call(cpu, g, game, 0x82ED_F818, frame, &[u64::from(status)])?;
    let pool = call(cpu, g, game, 0x8298_D608, frame, &[0xFFFF_FFFF_830D_9A40, 0xFFFF_FFFF_830C_FE80])?;
    g.set_u32(BOARD + 4, pool as u32)?;
    // r3 still holds the pool, which sub_8298D938 reads.
    call(cpu, g, game, 0x8298_D938, frame, &[])?;
    let index = g.u32(0x82FD_89C8)?;
    let mut handle = 0;
    if index as i32 != -1 {
        handle = call(cpu, g, game, 0x82F9_CB74, frame, &[u64::from(index)])? as u32;
    }
    if handle == 0 {
        let duplicated = call(cpu, g, game, 0x82EE_2728, frame, &[u64::MAX, 0xFFFF_FFFF_FFFF_FFFE, u64::MAX, u64::from(out), 0, 1, 2])?;
        if duplicated as u32 != 0 {
            let thread = g.u32(out)?;
            call(cpu, g, game, 0x82A3_FCF0, frame, &[u64::from(thread), 1])?;
        }
        handle = g.u32(out)?;
    }
    let board = g.u32(0x830C_FEEC)?;
    g.set_u32(0x830C_FEE8, handle)?;
    Ok(board)
}

/// `sub_824A5A08(this, bank, archive, name, plain)`: registers a scripted-speech archive. `bank` and
/// `archive` go to the caller's frame (`+0x1C`, `+0x24`). The name, formatted as `data\<name>|` (or
/// `<name>` for a set `plain`, `sub_82F4DD20` into the frame at `+0x1D0`) with '/' turned to '\',
/// becomes a fixed string (`sub_824AD3F0`, `+0x2D0`) and, keyed by `bank`, goes into the map at
/// `+0x1BD78` (`sub_824AD6B8`); both strings are freed (`sub_8275D1C0`) when they grew. A node
/// (`sub_828AAE90(0xC, 0xE, "xcore::eastl_alloc", 1)`) holding `archive` goes on the list at
/// `+0x1BD94`. The archive (`sub_82A81F00` at `+0x70`; its data past the header, `sub_82A81FA8`)
/// then gives each entry `k` (`sub_82A82918` counts): its value (`sub_82A82708`, plus the archive) and
/// size (the stride byte `+0x14` of the table times `k`, plus the data, plus 2; 0 past the count),
/// and its path (`sub_82A82800` into `+0x3F0`) whose characters 0..1 and 3..6 are two numbers
/// (`sub_82F4DEC0`). The line {first, second} on the list at `+0x1BD68` is used, else a new one:
/// 0x194 bytes ("NISSample") from the board's allocator `[0x83036220]` (virtual 2; the board is made
/// first when missing), cleared from `+0xC`, {first, second, bank} at `+0`, and a node from the board
/// allocator `+0x5F4` linking it onto that list. `sub_82481FE8(line, value, size)` adds it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn register_scripted_lines(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64, bank_raw: u64, archive_raw: u64, name_raw: u64, plain: u64) -> Result<()> {
    const FRAME: u32 = 0x590;
    const ALLOC_NAME: u64 = 0xFFFF_FFFF_822F_B850;
    let caller = cpu.r[1] as u32;
    let sp = caller.wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    let (bank_home, archive_home) = (caller.wrapping_add(0x1C), caller.wrapping_add(0x24));
    g.set_u32(bank_home, bank_raw as u32)?;
    g.set_u32(archive_home, archive_raw as u32)?;
    g.set_u32(at(0x54), 0x8224_E978)?;
    let format = if plain as u8 == 0 { 0xFFFF_FFFF_8224_E968 } else { 0xFFFF_FFFF_8224_E974 };
    let path = at(0x1D0);
    // r6..r10 pass through as the format's unused variadic words.
    call(cpu, g, game, 0x82F4_DD20, FRAME, &[u64::from(path), format, name_raw])?;
    let mut end = path;
    if g.u8(path)? != 0 {
        loop {
            let byte = g.u8(end)?;
            g.set_u8(end, if byte == b'/' { b'\\' } else { byte })?;
            end = end.wrapping_add(1);
            if g.u8(end)? == 0 {
                break;
            }
        }
    }
    g.set_u8(end, 0)?;
    call(cpu, g, game, 0x824A_D3F0, FRAME, &[u64::from(at(0x2D0)), u64::from(path)])?;
    g.set_u32(at(0x90), bank_raw as u32)?;
    g.set_u32(at(0xA4), at(0xA8))?;
    g.set_u32(at(0x98), at(0xA8))?;
    g.set_u32(at(0x94), at(0xA8))?;
    g.set_u32(at(0x9C), at(0x1A8))?;
    g.set_u8(at(0xA8), 0)?;
    let (last, first) = (g.u32(at(0x2D4))?, g.u32(at(0x2D0))?);
    call(cpu, g, game, ASSIGN_RANGE, FRAME, &[u64::from(at(0x94)), u64::from(first), u64::from(last)])?;
    call(cpu, g, game, 0x824A_D6B8, FRAME, &[u64::from(at(0x68)), this_raw.wrapping_add(0x1_BD78), u64::from(at(0x90))])?;
    for (string, capacity_at) in [(at(0x94), at(0x9C)), (at(0x2D0), at(0x2D8))] {
        let (capacity, begin) = (g.u32(capacity_at)?, g.u32(string)?);
        let size = u64::from(capacity).wrapping_sub(u64::from(begin));
        if size as u32 as i32 > 1 {
            call(cpu, g, game, 0x8275_D1C0, FRAME, &[u64::from(string), u64::from(begin), size])?;
        }
    }
    g.set_u32(at(0x58), ALLOC_NAME as u32)?;
    let archives = (this_raw as u32).wrapping_add(0x1_BD94);
    let node_raw = call(cpu, g, game, ALLOC_IN, FRAME, &[0xC, 0xE, ALLOC_NAME, 1])?;
    let node = node_raw as u32;
    if node_raw.wrapping_add(8) as u32 != 0 {
        g.set_u32(node.wrapping_add(8), archive_raw as u32)?;
    }
    g.set_u32(node, archives)?;
    let prev = g.u32(archives.wrapping_add(4))?;
    g.set_u32(node.wrapping_add(4), prev)?;
    let prev = g.u32(archives.wrapping_add(4))?;
    g.set_u32(prev, node)?;
    let size = g.u32(archives.wrapping_add(8))?;
    g.set_u32(at(0x74), 0)?;
    g.set_u32(archives.wrapping_add(4), node)?;
    g.set_u32(archives.wrapping_add(8), size.wrapping_add(1))?;
    let reader = u64::from(at(0x70));
    call(cpu, g, game, 0x82A8_1F00, FRAME, &[reader, archive_raw])?;
    let data = call(cpu, g, game, 0x82A8_1FA8, FRAME, &[archive_raw])?.wrapping_add(archive_raw);
    g.set_u32(at(0x74), data as u32)?;
    let mut index = 0u64;
    if (call(cpu, g, game, 0x82A8_2918, FRAME, &[reader])? as u32 as i32) <= 0 {
        return Ok(());
    }
    let table = g.u32(at(0x70))?;
    let lines = (this_raw as u32).wrapping_add(0x1_BD68);
    let mut archive = archive_raw;
    loop {
        g.set_u64(at(0x60), 0)?;
        g.set_u64(at(0x68), 0)?;
        call(cpu, g, game, 0x82A8_2708, FRAME, &[reader, index, u64::from(at(0x60)), u64::from(at(0x68))])?;
        let value = g.u64(at(0x60))?.wrapping_add(archive);
        let count = call(cpu, g, game, 0x82A8_2918, FRAME, &[reader])?;
        let size = if (index as u32 as i32) < count as u32 as i32 {
            let stride = i64::from(g.u8(table.wrapping_add(0x14))?);
            (stride.wrapping_mul(i64::from(index as u32 as i32)) as u64).wrapping_add(data).wrapping_add(2)
        } else {
            0
        };
        call(cpu, g, game, 0x82A8_2800, FRAME, &[reader, index, u64::from(at(0x3F0))])?;
        g.set_u8(at(0x3F2), 0)?;
        let first = call(cpu, g, game, 0x82F4_DEC0, FRAME, &[u64::from(at(0x3F0))])?;
        g.set_u8(at(0x3F7), 0)?;
        let second = call(cpu, g, game, 0x82F4_DEC0, FRAME, &[u64::from(at(0x3F3))])?;
        let mut node = g.u32(lines)?;
        let mut line = None;
        while node != lines {
            let entry = g.u32(node.wrapping_add(8))?;
            if g.u32(entry)? == first as u32 && g.u32(entry.wrapping_add(4))? == second as u32 {
                line = Some(u64::from(entry));
                break;
            }
            node = g.u32(node)?;
        }
        let line = match line {
            Some(line) => line,
            None => new_scripted_line(cpu, g, game, sp, lines, first as u32, second as u32, bank_home)?,
        };
        call(cpu, g, game, 0x8248_1FE8, FRAME, &[line, value, size])?;
        index = index.wrapping_add(1);
        let count = call(cpu, g, game, 0x82A8_2918, FRAME, &[reader])?;
        if (index as u32 as i32) >= count as u32 as i32 {
            return Ok(());
        }
        archive = u64::from(g.u32(archive_home)?);
    }
}

/// For `sub_824A5A08` (frame `sp`): a new scripted line {first, second, bank} on the list `lines`
/// (see [`register_scripted_lines`]); its 0x194-byte record back as the allocator answered it.
#[allow(clippy::too_many_arguments)]
fn new_scripted_line(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32, lines: u32, first: u32, second: u32, bank_home: u32) -> Result<u64> {
    const FRAME: u32 = 0x590;
    let at = |offset: u32| sp.wrapping_add(offset);
    let mut board = g.u32(0x830C_FEEC)?;
    let heap = g.u32(0x8303_6220)?;
    if board == 0 {
        board = make_board(cpu, g, game, FRAME, at(0x1B0), at(0x50))?;
    }
    let pool = g.u32(board.wrapping_add(4))?;
    let name = g.u32(at(0x54))?;
    let base = g.u32(pool.wrapping_add(0xC1B4))?;
    let allocator = u64::from(base).wrapping_add(u64::from(heap) * 0x6C).wrapping_add(0xC);
    let target = g.u32(g.u32(allocator as u32)?.wrapping_add(8))?;
    let record_raw = call(cpu, g, game, target, FRAME, &[allocator, 0x194, u64::from(name), 1])?;
    let record = record_raw as u32;
    let mut cursor = record.wrapping_add(0x10);
    for _ in 0..0x20 {
        g.set_u32(cursor.wrapping_add(4), 0)?;
        g.set_u32(cursor.wrapping_add(8), 0)?;
        cursor = cursor.wrapping_add(0xC);
        g.set_u32(cursor, 0)?;
    }
    g.set_u32(record.wrapping_add(0xC), 0)?;
    let bank = g.u32(bank_home)?;
    g.set_u32(record.wrapping_add(4), second)?;
    g.set_u32(record, first)?;
    g.set_u32(record.wrapping_add(0x10), 0)?;
    g.set_u32(record.wrapping_add(8), bank)?;
    let mut board = g.u32(0x830C_FEEC)?;
    if board == 0 {
        call(cpu, g, game, 0x828A_B0E8, FRAME, &[])?;
        board = g.u32(0x830C_FEEC)?;
    }
    let pool = g.u32(board.wrapping_add(4))?;
    let name = g.u32(at(0x58))?;
    let nodes = u64::from(g.u32(pool.wrapping_add(0xC1B4))?).wrapping_add(0x5F4);
    let target = g.u32(g.u32(nodes as u32)?.wrapping_add(8))?;
    let node_raw = call(cpu, g, game, target, FRAME, &[nodes, 0xC, u64::from(name), 1])?;
    if node_raw.wrapping_add(8) as u32 != 0 {
        g.set_u32((node_raw as u32).wrapping_add(8), record)?;
    }
    push_back(g, lines, node_raw as u32)?;
    Ok(record_raw)
}

/// For `sub_825D6EC0`: `sub_828AAE90(size, [0x83036264], name, 1)`, the name's address as `lis`
/// builds it (sign-extended).
fn allocate_part(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64, name: u32) -> Result<u64> {
    let heap = g.u32(0x8303_6264)?;
    call(cpu, g, game, ALLOC_IN, 0xD0, &[size, u64::from(heap), u64::from(name) | 0xFFFF_FFFF_0000_0000, 1])
}

/// For `sub_825D6EC0`: a part made by `make` when its allocation (see [`allocate_part`]) is not null
/// (`make`'s answer is what is kept), else 0.
fn make_part(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64, name: u32, make: impl FnOnce(&mut Cpu, &mut Guest, &mut Game, u64) -> Result<u64>) -> Result<u32> {
    let object = allocate_part(cpu, g, game, size, name)?;
    Ok(if object as u32 == 0 { 0 } else { make(cpu, g, game, object)? as u32 })
}

/// For `sub_825D6EC0`: a part whose constructor `ctor` (its `this` back) builds it.
fn constructed_part(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64, name: u32, ctor: u32) -> Result<u32> {
    make_part(cpu, g, game, size, name, |cpu, g, game, object| call(cpu, g, game, ctor, 0xD0, &[object]))
}

/// For `sub_825D6EC0`: stores `words` (offset, word) and zero `bytes` into `object` in this order.
fn fill(g: &mut Guest, object: u32, words: &[(u32, u32)], bytes: &[(u32, u8)]) -> Result<()> {
    for &(offset, word) in words {
        g.set_u32(object.wrapping_add(offset), word)?;
    }
    for &(offset, byte) in bytes {
        g.set_u8(object.wrapping_add(offset), byte)?;
    }
    Ok(())
}

/// `sub_825D6EC0(this)`: builds the front end ([`front_end`]): its interface vtables, the named
/// lock object "FrontEnd" at `+0x30` (`sub_82481A10`, then vtable 0x8230C738), the cleared state
/// (`+0x68`..`+0xDC`, the empty list at `+0x158`, 0.0 and 1.0 floats from the image, -1 ids), then its
/// parts, each from the heap `[0x83036264]` by name (0 when the allocation fails): the keyboard
/// (`+0x12C`), movie player (`+0x108`), mini map (`+0x114`, lock at `+0x40`), icon groups (`+0x118`,
/// the 300-slot pool `sub_8268DC88` and the board allocator `[[board+4]+0xC1B4] + 0x6C [0x83036264] +
/// 0xC` taken before any allocation), map (`+0x110`), picture (`+0x11C`, `sub_825E1730`), music player
/// (`+0x100`), controllers (`+0x104`, `sub_825DFC18`), subtitle (`+0x140`), location (`+0x10C`), image
/// renderer (`+0x120`, `sub_825E17C0`), swatches (`+0x124`, 100 copies of the 16 bytes at 0x8231BA60
/// stored as `stvx` does, then 100 zero bytes), trick display (`+0xE0`), chyron (`+0xF8`), online
/// chyron (`+0xFC`, `sub_8263F6B0`), invite chyron (`+0xE4`, tag "ID_TAG_NONE" by `sub_82AEABB0`, then
/// `sub_8263AF40`), browser data (`+0xE8`, `sub_8263B0D0`), a second invite chyron (`+0xEC`,
/// `sub_8263F020`), chase arrows (`+0x128`, four texture-name hashes `sub_82382840`, the 0.85 at
/// 0x822250F8, a lock at `+0x98`), and the parts at `+0xF0` (`sub_82C0F2A8`), `+0xF4`, `+0x18`, `+0x1C`,
/// `+0x130` (`sub_825E6850`), `+0x134`, `+0x138` (`sub_82652A40`) and `+0x13C` (`sub_826406B0`). Last,
/// `+0x20`/`+0x1C0`/byte `+0x1C4` cleared, -1 at `+0x1B8` and the default key at `+0x1A8` (64-bit).
/// Returns `this`.
pub(crate) fn build_front_end(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this_raw: u64) -> Result<u64> {
    const FRAME: u32 = 0xD0;
    const BASE: u32 = 0x8232_2378;
    const INIT_LOCK: u32 = 0x82F9_CB64;
    const HASH_NAME: u32 = 0x8238_2840;
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let vtables = [(8, BASE), (0xC, BASE), (0x10, BASE), (4, 0x822F_B92C), (8, 0x822F_B934), (0xC, 0x822F_B93C),
                   (0x10, 0x8230_1DA0), (0x14, 0x8231_7418), (8, 0x8230_1DB8), (0, 0x8230_1DA8), (4, 0x8230_1DB0),
                   (0xC, 0x8230_1DC0), (0x10, 0x8230_1DC8), (0x14, 0x8230_1DD0)];
    fill(g, this, &vtables, &[])?;
    call(cpu, g, game, 0x8248_1A10, FRAME, &[this_raw.wrapping_add(0x30), 0xFFFF_FFFF_8230_1D68, 7])?;
    g.set_u32(at(0x30), 0x8230_C738)?;
    for offset in (0x68..=0xDC).step_by(4) {
        g.set_u32(at(offset), 0)?;
    }
    g.set_u32(at(0x144), 0)?;
    g.set_u8(at(0x148), 0)?;
    // lfs/stfs pairs: the image's 0.0 and 1.0 words are copied bit for bit.
    let zero = g.u32(0x8216_5A10)?;
    g.set_u32(at(0x158), 0)?;
    let one = g.u32(0x8231_A844)?;
    g.set_u32(at(0x15C), 0)?;
    g.set_u32(at(0x158), at(0x158))?;
    g.set_u32(at(0x15C), at(0x158))?;
    g.set_u32(at(0x160), 0)?;
    g.set_u32(at(0x1D4), zero)?;
    g.set_u8(at(0x173), 0)?;
    g.set_u32(at(0x1D8), zero)?;
    g.set_u8(at(0x174), 1)?;
    g.set_u32(at(0x17C), one)?;
    g.set_u32(at(0x168), u32::MAX)?;
    g.set_u32(at(0x184), zero)?;
    g.set_u32(at(0x16C), u32::MAX)?;
    g.set_u32(at(0x188), zero)?;
    g.set_u32(at(0x150), u32::MAX)?;
    g.set_u32(at(0x18C), zero)?;
    g.set_u32(at(0x154), u32::MAX)?;
    g.set_u32(at(0x28), u32::MAX)?;
    g.set_u32(at(0x194), u32::MAX)?;
    g.set_u8(at(0x170), 0)?;
    g.set_u8(at(0x171), 0)?;
    g.set_u32(at(0x1C8), 0)?;
    g.set_u8(at(0x1CC), 1)?;
    g.set_u8(at(0x1CD), 0)?;
    g.set_u8(at(0x175), 0)?;
    g.set_u32(at(0x178), 0)?;
    for offset in [0x180, 0x24, 0x25, 0x26, 0x1A1, 0x1A0, 0x14B, 0x14C, 0x1D0, 0x190] {
        g.set_u8(at(offset), 0)?;
    }
    g.set_u32(at(0x198), 0)?;
    g.set_u32(at(0x19C), 0)?;
    let board = g.u32(0x830C_FEEC)?;
    let heap = g.u32(0x8303_6264)?;
    let allocator = g.u32(g.u32(board.wrapping_add(4))?.wrapping_add(0xC1B4))?.wrapping_add(heap.wrapping_mul(0x6C)).wrapping_add(0xC);
    let keyboard = make_part(cpu, g, game, 0x1040, 0x8220_BD74, |_, g, _, object| {
        let o = object as u32;
        fill(g, o, &[(0x103C, 0), (4, 0), (0xC, 0)], &[])?;
        g.set_u16(o.wrapping_add(0x10), 0)?;
        g.set_u16(o.wrapping_add(0x410), 0)?;
        let flag = g.u8(0x82FC_8851)? as i8;
        g.set_u32(o, 0x8230_4EF8)?;
        g.set_u16(o.wrapping_add(0x810), 0)?;
        g.set_u16(o.wrapping_add(0xC10), 0)?;
        g.set_u32(o.wrapping_add(8), i32::from(flag) as u32)?;
        g.set_u32(o.wrapping_add(0x1014), 0x200)?;
        for k in 1..=7 {
            g.set_u32(o.wrapping_add(0x1014 + 4 * k), 0)?;
        }
        fill(g, o, &[(0x1034, 0), (0x1038, 0)], &[])?;
        Ok(object)
    })?;
    g.set_u32(at(0x12C), keyboard)?;
    let movie = make_part(cpu, g, game, 0x20, 0x8220_BD80, |_, g, _, object| {
        let o = object as u32;
        g.set_u32(o, zero)?;
        g.set_u32(o.wrapping_add(8), 0)?;
        g.set_u8(o.wrapping_add(0x18), 0)?;
        g.set_u32(o.wrapping_add(0x1C), 0)?;
        g.set_u8(o.wrapping_add(0x19), 0)?;
        g.set_u32(o.wrapping_add(0xC), 1)?;
        Ok(object)
    })?;
    g.set_u32(at(0x108), movie)?;
    let mini_map = make_part(cpu, g, game, 0x60, 0x8220_BD90, |cpu, g, game, object| {
        let o = object as u32;
        let list = o.wrapping_add(0x1C);
        g.set_u32(o, 0x8230_59E4)?;
        fill(g, o, &[(0x18, list), (0xC, list), (8, list), (0x10, list.wrapping_add(0x20))], &[])?;
        call(cpu, g, game, INIT_LOCK, FRAME, &[object.wrapping_add(0x40)])?;
        Ok(object)
    })?;
    g.set_u32(at(0x114), mini_map)?;
    let icons = make_part(cpu, g, game, 0x7620, 0x8220_BDA0, |cpu, g, game, object| {
        let o = object as u32;
        g.set_u32(o, 0x8230_796C)?;
        call(cpu, g, game, 0x8268_DC88, FRAME, &[object.wrapping_add(0x10)])?;
        let groups = o.wrapping_add(0x75D0);
        fill(g, o, &[(0x75C4, groups), (0x75C0, groups), (0x75C8, groups.wrapping_add(0x40)), (0x7610, allocator)], &[])?;
        Ok(object)
    })?;
    g.set_u32(at(0x118), icons)?;
    let map = make_part(cpu, g, game, 0xC, 0x8220_BDB4, |_, g, _, object| {
        let o = object as u32;
        g.set_u8(o, 0)?;
        fill(g, o, &[(4, 0), (8, 0)], &[])?;
        Ok(object)
    })?;
    g.set_u32(at(0x110), map)?;
    let picture = make_part(cpu, g, game, 0x1C, 0x8220_BDC4, |cpu, g, game, object| {
        fill(g, object as u32, &[(0, 0x8230_1D8C), (4, 0), (8, 0), (0xC, 0)], &[])?;
        call(cpu, g, game, 0x825E_1730, FRAME, &[object])?;
        Ok(object)
    })?;
    g.set_u32(at(0x11C), picture)?;
    let music = make_part(cpu, g, game, 0x68, 0x8220_BDD4, |_, g, _, object| {
        g.set_u32((object as u32).wrapping_add(0x64), 0)?;
        Ok(object)
    })?;
    g.set_u32(at(0x100), music)?;
    let controllers = make_part(cpu, g, game, 0x34, 0x8220_BDE4, |cpu, g, game, object| {
        let o = object as u32;
        let list = o.wrapping_add(8);
        fill(g, o, &[(8, 0), (0xC, 0), (8, list), (0x10, 0), (0xC, list)], &[(0x24, 0), (0x25, 1), (0x2A, 0)])?;
        fill(g, o, &[(0x2C, 0), (0x30, 0)], &[])?;
        call(cpu, g, game, 0x825D_FC18, FRAME, &[object])?;
        Ok(object)
    })?;
    g.set_u32(at(0x104), controllers)?;
    let subtitle = make_part(cpu, g, game, 0x814, 0x8220_BDF8, |_, g, _, object| {
        let o = object as u32;
        g.set_u8(o, 0)?;
        g.set_u8(o.wrapping_add(0x808), 0)?;
        g.set_u32(o.wrapping_add(4), 0)?;
        fill(g, o, &[], &[(0x810, 1), (0x811, 0), (8, 0), (0x408, 0)])?;
        Ok(object)
    })?;
    g.set_u32(at(0x140), subtitle)?;
    let location = allocate_part(cpu, g, game, 1, 0x8220_BE04)?;
    g.set_u32(at(0x10C), location as u32)?;
    let image = constructed_part(cpu, g, game, 0x118, 0x8220_BE18, 0x825E_17C0)?;
    g.set_u32(at(0x120), image)?;
    let swatches = make_part(cpu, g, game, 0x6B0, 0x8220_BE28, |_, g, _, object| {
        let o = object as u32;
        // One lvx of the 16 bytes at 0x8231BA60, then 100 stvx: addresses round down to 16.
        let mut pattern = [0u8; 16];
        for (k, byte) in pattern.iter_mut().enumerate() {
            *byte = g.u8(0x8231_BA60 + k as u32)?;
        }
        for k in 0..100u32 {
            let block = o.wrapping_add(0x10 * k) & !0xF;
            for (j, &byte) in pattern.iter().enumerate() {
                g.set_u8(block.wrapping_add(j as u32), byte)?;
            }
        }
        for k in 0..100u32 {
            g.set_u8(o.wrapping_add(0x640 + k), 0)?;
        }
        Ok(object)
    })?;
    g.set_u32(at(0x124), swatches)?;
    let tricks = make_part(cpu, g, game, 0xBC, 0x8220_BE3C, |_, g, _, object| {
        let o = object as u32;
        fill(g, o, &[(4, 0), (8, 0), (0xC, 0), (0x10, 0)], &[(0x14, 0), (0x1C, 0), (0x9C, 0), (0x9D, 0), (0x9E, 0), (0xBA, 0)])?;
        g.set_u32(o, 0)?;
        g.set_u8(o.wrapping_add(0x9F), 0)?;
        fill(g, o, &[(0x18, 0), (0xA4, 0x3E7)], &[(0xA8, 1)])?;
        g.set_u32(o.wrapping_add(0xAC), 0)?;
        fill(g, o, &[], &[(0xA9, 0), (0xB0, 0)])?;
        g.set_u32(o.wrapping_add(0xB4), 0)?;
        fill(g, o, &[], &[(0xB8, 0), (0xB9, 1), (0xBB, 0)])?;
        Ok(object)
    })?;
    g.set_u32(at(0xE0), tricks)?;
    let chyron = make_part(cpu, g, game, 0xC, 0x8220_BE50, |_, g, _, object| {
        let o = object as u32;
        g.set_u8(o, 0)?;
        fill(g, o, &[(4, 0), (8, 0)], &[(1, 1)])?;
        Ok(object)
    })?;
    g.set_u32(at(0xF8), chyron)?;
    let online = constructed_part(cpu, g, game, 0x1F3C, 0x8220_BE58, 0x8263_F6B0)?;
    g.set_u32(at(0xFC), online)?;
    let invite = make_part(cpu, g, game, 0x144, 0x8220_BE68, |cpu, g, game, object| {
        let o = object as u32;
        let buffer = o.wrapping_add(0x2C);
        fill(g, o, &[(0, 0), (4, 0), (8, 0), (0xC, 0), (0x10, 0), (0x14, 0), (0x28, buffer), (0x1C, buffer), (0x18, buffer),
                     (0x20, buffer.wrapping_add(0x80)), (0x134, 0), (0x138, 0), (0x13C, 0), (0x140, 0)], &[(0xAC, 0)])?;
        call(cpu, g, game, FORMAT, FRAME, &[object.wrapping_add(0xAD), 0x80, 0xFFFF_FFFF_821F_CA38])?;
        g.set_u32(o.wrapping_add(0x130), 0)?;
        call(cpu, g, game, 0x8263_AF40, FRAME, &[object])?;
        Ok(object)
    })?;
    g.set_u32(at(0xE4), invite)?;
    let browser = make_part(cpu, g, game, 0x144, 0x8220_BE78, |cpu, g, game, object| {
        let o = object as u32;
        let buffer = o.wrapping_add(0x1C);
        fill(g, o, &[(0, 0), (4, 0), (0x18, buffer), (0xC, buffer), (8, buffer), (0x10, buffer.wrapping_add(0x80))], &[])?;
        for offset in (0x9C..=0xC0).step_by(4) {
            g.set_u32(o.wrapping_add(offset), 0)?;
        }
        call(cpu, g, game, 0x8263_B0D0, FRAME, &[object])?;
        Ok(object)
    })?;
    g.set_u32(at(0xE8), browser)?;
    let second_invite = constructed_part(cpu, g, game, 0x2F00, 0x8220_BE8C, 0x8263_F020)?;
    g.set_u32(at(0xEC), second_invite)?;
    let arrows = make_part(cpu, g, game, 0xC0, 0x8220_BE9C, |cpu, g, game, object| {
        let o = object as u32;
        let (near, far) = (o.wrapping_add(0x10), o.wrapping_add(0x48));
        fill(g, o, &[(4, near), (0, near), (8, near.wrapping_add(0x28)), (0x3C, far), (0x38, far), (0x40, far.wrapping_add(0x28))], &[])?;
        for (offset, name) in [(0x70, 0x8220_E154u32), (0x78, 0x8220_E168), (0x80, 0x8220_E17C), (0x88, 0x8220_E190)] {
            call(cpu, g, game, HASH_NAME, FRAME, &[object.wrapping_add(offset), u64::from(name) | 0xFFFF_FFFF_0000_0000])?;
        }
        let scale = g.u32(0x8222_50F8)?;
        g.set_u32(o.wrapping_add(0x90), scale)?;
        call(cpu, g, game, INIT_LOCK, FRAME, &[object.wrapping_add(0x98)])?;
        g.set_u32(o.wrapping_add(0xB8), 0)?;
        Ok(object)
    })?;
    g.set_u32(at(0x128), arrows)?;
    let boards = constructed_part(cpu, g, game, 0x3B0, 0x8220_BEAC, 0x82C0_F2A8)?;
    g.set_u32(at(0xF0), boards)?;
    let marker = make_part(cpu, g, game, 4, 0x8220_BEBC, |_, g, _, object| {
        g.set_u32(object as u32, 0x8230_1D84)?;
        Ok(object)
    })?;
    g.set_u32(at(0xF4), marker)?;
    let menus = make_part(cpu, g, game, 0x578, 0x8220_BECC, |_, g, _, object| {
        let o = object as u32;
        fill(g, o, &[(4, BASE), (8, BASE), (0xC, BASE), (0x510, 0), (0x53C, 0)], &[(0x574, 0)])?;
        fill(g, o, &[(0, 0x8230_1D90), (0xC, 0x8230_1DA0), (4, 0x822F_B934), (8, 0x8230_1D98)], &[])?;
        for k in 0..5 {
            g.set_u32(o.wrapping_add(0x514 + 4 * k), 0)?;
            g.set_u32(o.wrapping_add(0x528 + 4 * k), 2)?;
        }
        fill(g, o, &[(0x53C, 0), (0x510, 0), (0x570, 0)], &[])?;
        for offset in (0x540..=0x568).step_by(8) {
            g.set_u64(o.wrapping_add(offset), 0)?;
        }
        Ok(object)
    })?;
    g.set_u32(at(0x18), menus)?;
    let queue = make_part(cpu, g, game, 0x14, 0x8220_BEDC, |_, g, _, object| {
        fill(g, object as u32, &[(0, 0), (8, 0), (4, 4), (0xC, 0)], &[(0x10, 0), (0x11, 0), (0x12, 0)])?;
        Ok(object)
    })?;
    g.set_u32(at(0x1C), queue)?;
    let pools = constructed_part(cpu, g, game, 0x360, 0x8220_BEE8, 0x825E_6850)?;
    g.set_u32(at(0x130), pools)?;
    let flags = make_part(cpu, g, game, 0xC, 0x8220_BEF4, |_, g, _, object| {
        fill(g, object as u32, &[(0, 0), (4, 0)], &[(8, 0)])?;
        Ok(object)
    })?;
    g.set_u32(at(0x134), flags)?;
    let timers = constructed_part(cpu, g, game, 0x48, 0x8220_BF08, 0x8265_2A40)?;
    g.set_u32(at(0x138), timers)?;
    let textures = constructed_part(cpu, g, game, 0x600, 0x8220_BF20, 0x8264_06B0)?;
    g.set_u32(at(0x13C), textures)?;
    g.set_u32(at(0x20), 0)?;
    g.set_u32(at(0x1C0), 0)?;
    g.set_u8(at(0x1C4), 0)?;
    g.set_u64(at(0x1B8), u64::MAX)?;
    g.set_u64(at(0x1A8), DEFAULT_KEY)?;
    Ok(this_raw)
}
