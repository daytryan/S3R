//! Game-side audio ports, twelfth batch: the speaker tick (`sub_824F6338`) and its helpers, the
//! music-state events (`sub_824CF350`), the event sink (`sub_824AA858`, `sub_824AAC40`), the
//! skater's speech (`sub_824BDA90`, `sub_824AC560`, `sub_824AC898`) and the speaker plug-in
//! registration (`sub_82483AE0`). Every `bl` and `bctrl` goes through [`call`]
//! (callees that are not ported run interpreted) or an existing native helper; every register a
//! callee reads is passed explicitly with the value the original has there; frame scratch that a
//! callee reads sits at the original's frame addresses. Float branches follow the interpreter: an
//! unordered compare takes `bge`/`ble`/`bne` only.

use super::leaves::{self, NO_FIELD, ROOT};
use super::objects::{self, ENTER, LEAVE};
use super::sfx9::{cache_single, cache_word};
use super::{call, heaps};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// Rodata singles 0.0, 1.0, 2.0, 3.0, 100.0, 96000.0 and 1/32767.
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const TWO: u32 = 0x8206_0C50;
const THREE: u32 = 0x8206_3B08;
const HUNDRED: u32 = 0x820E_D57C;
const RATE: u32 = 0x822F_8920;
const PER_TOP: u32 = 0x822F_8898;
/// The event sink (`sub_824AA858`'s object; its collection keys at `+0x1BE78 + 8·id`).
const SINK: u32 = 0x830C_FDDC;
/// The bus root (`[+0x24]` the default speaker channel).
const BUS_ROOT: u32 = 0x830C_FDBC;
/// The world: the session record at `+0x2F0B0` (`+0x2F070` for the slot kinds).
const WORLD: u32 = 0x8308_3C38;
/// `[0x83067060 + 0x1C]`: the session whose `+0x88` gates the match event.
const SESSION: u32 = 0x8306_707C;
/// The object `sub_82D15AC0` asks whether a menu is open.
const MENUS: u32 = 0x830C_FDE4;
/// The player stats (`[[+0xE0]+0x48]`, four counters from `+4`).
const STATS: u32 = 0x830C_FD94;
const VOICE_HEAP: u32 = 0x8303_6220;
/// "MultiSpeaker".
const MULTI_SPEAKER: u32 = 0x8224_7798;
/// The collection key used when the sink has none for an id.
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
/// The match list field of the music collection.
const MATCH_LIST: u64 = 0x7CA5_41E2_5362_E13A;

const CLEAR_EVENT: u32 = 0x8248_1D80;
const BIND_FIXED: u32 = 0x8248_1EC0;
const BIND_KEY: u32 = 0x8248_37D0;
const ID_FIELD: u32 = 0x8248_3878;
const NAME_FIELD: u32 = 0x8248_38D0;
const DOMINANT: u32 = 0x8248_9958;
const POST_EVENT: u32 = 0x824A_A858;
const RESET: u32 = 0x824C_F2B0;
const DRAW_A: u32 = 0x824C_FFA8;
const DRAW_B: u32 = 0x824D_0188;
const LEVEL_BAND: u32 = 0x824D_0098;
const PEAK_SLOT: u32 = 0x824D_0278;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const FIELD_LIST: u32 = 0x82B6_CDF8;
const NODE_COUNT: u32 = 0x82B6_D848;
const MENU_OPEN: u32 = 0x82D1_5AC0;
const SPEAKER_PART: u32 = 0x8249_3228;
const RELEASE_SPEAKER: u32 = 0x8249_3150;
const SPEAKER_LEVEL: u32 = 0x8249_3300;
const BUILD_SPEAKER: u32 = 0x8249_2A00;
const ATTACH: u32 = 0x824F_62D8;
const DETACH: u32 = 0x824F_6810;
const COLLECT: u32 = 0x828E_B398;
const ADVANCE: u32 = 0x828D_EE58;
const SET_OUTPUT: u32 = 0x82C5_EA50;
const OPEN_OUTPUT: u32 = 0x82C5_E668;
const CLOSE_OUTPUT: u32 = 0x82C5_E2D8;

// ------------------------------------------------------------------------------ the speakers

/// `sub_824F6338(this, dt)`: with `+0x24` clear, shut the speakers down ([`detach_speakers`]) when
/// there are some; else build the two "MultiSpeaker" objects on first use ([`build_speakers`]),
/// attach them while `+0x25` is clear ([`attach_speakers`]), or route the root's speaker entries
/// ([`route_speakers`]). Then `sub_828DEE58(this, dt)`.
pub(crate) fn tick_speakers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x1D0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let first = g.u32(this.wrapping_add(0x1C))?;
    if g.u8(this.wrapping_add(0x24))? == 0 {
        if first != 0 {
            call(cpu, g, game, DETACH, FRAME, &[u64::from(this)])?;
        }
    } else if first == 0 {
        build_speakers(cpu, g, game, this, sp)?;
        call(cpu, g, game, ATTACH, FRAME, &[u64::from(this)])?;
    } else if g.u8(this.wrapping_add(0x25))? == 0 {
        call(cpu, g, game, ATTACH, FRAME, &[u64::from(this)])?;
    } else {
        route_speakers(cpu, g, game, this, sp)?;
    }
    cpu.f[1] = dt;
    call(cpu, g, game, ADVANCE, FRAME, &[u64::from(this)]).map(drop)
}

/// The first-use part of [`tick_speakers`]: the sink's two outputs opened (`sub_82C5E668`), then two
/// 64-byte "MultiSpeaker" blocks from the heap `[0x83036220]` (the manager set up inline), each
/// cleared (`+8..+0x2F` -1) and built by `sub_82492A00(block, sp+0x60)` from the frame's descriptor
/// `{3, 5, sp+0x70, index}` and its three 0x34-byte channel records (field `0x50826A72_4457E49D` of
/// the cache's `+0x58` at `+8` for the second speaker, `0xC5DD8C16_C17E40AF` for the first), kept at
/// `+0x1C` and `+0x20`.
fn build_speakers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1D0;
    let local = |offset: u32| sp.wrapping_add(offset);
    let sink = g.u32(SINK)?;
    for k in 0..2 {
        let output = g.u32(sink.wrapping_add(8))?;
        call(cpu, g, game, OPEN_OUTPUT, FRAME, &[u64::from(output), k])?;
    }
    g.set_u32(local(0x68), local(0x70))?;
    g.set_u32(local(0x64), 5)?;
    g.set_u32(local(0x60), 3)?;
    let (two, three, rate) = (fp::load_single(g, TWO)?, fp::load_single(g, THREE)?, fp::load_single(g, RATE)?);
    let (one, zero) = (fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    for index in 0..2u32 {
        for k in 0..3 {
            let record = local(0x70 + 0x34 * k);
            for (i, value) in [zero, zero, two, zero, zero, rate, rate, one, three, zero].into_iter().enumerate() {
                fp::store_single(g, record.wrapping_add(4 * i as u32), value)?;
            }
            g.set_u8(record.wrapping_add(0x28), 6)?;
            g.set_u32(record.wrapping_add(0x2C), 0)?;
            g.set_u32(record.wrapping_add(0x30), 6)?;
        }
        let key = if index == 1 { 0x5082_6A72_4457_E49D } else { 0xC5DD_8C16_C17E_40AF };
        for k in 0..3 {
            let word = cache_word(g, game, 0x58, key)?;
            g.set_u32(local(0x78 + 0x34 * k), word)?;
        }
        let heap_index = g.u32(VOICE_HEAP)?;
        g.set_u32(local(0x6C), index)?;
        let base = heaps::records(cpu, g, game, FRAME)?;
        let heap = u64::from(base) + u64::from(heap_index) * 0x6C + 0xC;
        let alloc = g.u32(g.u32(heap as u32)?.wrapping_add(8))?;
        let block = call(cpu, g, game, alloc, FRAME, &[heap, 0x40, u64::from(MULTI_SPEAKER), 1])?;
        let speaker = if block as u32 == 0 {
            0
        } else {
            let at = block as u32;
            g.set_u32(at, 0)?;
            g.set_u32(at.wrapping_add(4), 0)?;
            for i in 0..10 {
                g.set_u32(at.wrapping_add(8 + 4 * i), u32::MAX)?;
            }
            for offset in [0x30, 0x34, 0x38] {
                g.set_u32(at.wrapping_add(offset), 0)?;
            }
            call(cpu, g, game, BUILD_SPEAKER, FRAME, &[block, u64::from(local(0x60))])?;
            at
        };
        g.set_u32(this.wrapping_add(0x1C + 4 * index), speaker)?;
    }
    Ok(())
}

/// The running part of [`tick_speakers`]: up to three kind-6 entries of the root's `+0x1E8` list
/// (`sub_828EB398`, at the frame's `+0x60`); a voice of the list `+0x10` whose name (`+0x54`) one
/// of them carries is kept (`+0x60` cleared), the others are new. Listed voices still flagged
/// (`+0x60`) and active (`+0x34`) get their virtual 0x1C; each new entry goes to the speaker object
/// `this`'s virtual 0xC hands out (its virtual 0xC with the frame's `+0x110` block: the two speakers,
/// the entry's `+8`, `+0xC`, `+0x10`, `+0` and doubleword `+0x30`). Last both speakers post their
/// level (`sub_82493300`).
fn route_speakers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1D0;
    let at = |offset: u32| this.wrapping_add(offset);
    let entries = sp.wrapping_add(0x60);
    let fresh = sp.wrapping_add(0x50);
    g.set_u32(entries, 0)?;
    g.set_u32(entries.wrapping_add(4), 0)?;
    let root = g.u32(ROOT)?;
    g.set_u32(entries.wrapping_add(8), 0)?;
    let list = g.u32(root.wrapping_add(0x1E8))?;
    if list != 0 {
        call(cpu, g, game, COLLECT, FRAME, &[u64::from(list), 6, u64::from(entries), 3])?;
    }
    for k in 0..3 {
        g.set_u8(fresh.wrapping_add(k), 0)?;
    }
    for k in 0..3 {
        let slot = entries.wrapping_add(4 * k);
        let mut known = false;
        let mut node = g.u32(at(0x10))?;
        if node != 0 {
            let entry = g.u32(slot)?;
            loop {
                if entry != 0 {
                    let name = g.u32(entry)?;
                    if name != 0 && g.u32(name)? == g.u32(node.wrapping_add(0x54))? {
                        known = true;
                        g.set_u8(node.wrapping_add(0x60), 0)?;
                        break;
                    }
                }
                node = g.u32(node.wrapping_add(4))?;
                if node == 0 {
                    break;
                }
            }
        }
        if !known {
            let entry = g.u32(slot)?;
            if entry != 0 && g.u32(entry)? != 0 {
                g.set_u8(fresh.wrapping_add(k), 1)?;
            }
        }
    }
    let mut node = g.u32(at(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x60))? != 0 && g.u8(node.wrapping_add(0x34))? != 0 {
            let target = g.u32(g.u32(node)?.wrapping_add(0x1C))?;
            call(cpu, g, game, target, FRAME, &[u64::from(node)])?;
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    let info = sp.wrapping_add(0x110);
    for k in 0..3 {
        if g.u8(fresh.wrapping_add(k))? == 0 {
            continue;
        }
        let target = g.u32(g.u32(this)?.wrapping_add(0xC))?;
        let speaker = call(cpu, g, game, target, FRAME, &[u64::from(this), 0])?;
        if speaker as u32 == 0 {
            continue;
        }
        let (first, second) = (g.u32(at(0x1C))?, g.u32(at(0x20))?);
        let entry = g.u32(entries.wrapping_add(4 * k))?;
        let target = g.u32(g.u32(speaker as u32)?.wrapping_add(0xC))?;
        g.set_u32(info, first)?;
        g.set_u32(info.wrapping_add(4), second)?;
        // `lfs ; stfs` copies: bit for bit.
        for (offset, from) in [(8, 8), (0xC, 0xC), (0x10, 0x10), (0x14, 0)] {
            let word = g.u32(g.u32(entry)?.wrapping_add(from))?;
            g.set_u32(info.wrapping_add(offset), word)?;
        }
        let tail = g.u64(g.u32(entry)?.wrapping_add(0x30))?;
        g.set_u64(info.wrapping_add(0x18), tail)?;
        call(cpu, g, game, target, FRAME, &[speaker, u64::from(info)])?;
    }
    for k in 0..2 {
        let speaker = g.u32(at(0x1C + 4 * k))?;
        call(cpu, g, game, SPEAKER_LEVEL, FRAME, &[u64::from(speaker)])?;
    }
    Ok(())
}

/// `sub_824F62D8(this)`: point the sink's speaker output (`sub_82C5EA50` on `[[0x830CFDDC]+0xC]`) at
/// the first speaker's channel (`[[[+0x1C]+4]]`, 0 without one) and set `+0x25`.
pub(crate) fn attach_speakers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let first = g.u32(this.wrapping_add(0x1C))?;
    let channel = if first == 0 { 0 } else { g.u32(g.u32(first.wrapping_add(4))?)? };
    let output = g.u32(g.u32(SINK)?.wrapping_add(0xC))?;
    call(cpu, g, game, SET_OUTPUT, FRAME, &[u64::from(output), u64::from(channel)])?;
    g.set_u8(this.wrapping_add(0x25), 1)
}

/// `sub_824F6810(this)`: while attached (`+0x25`), the sink hears its virtual 8 with 1 and, with
/// speakers, its output goes back to the bus root's channel (`[[0x830CFDBC]+0x24]`); then the
/// active voices of the list `+0x10` get their virtual 0x1C, both speakers are released
/// (`sub_82493150`), freed to the current heap and cleared, and the sink's two outputs closed
/// (`sub_82C5E2D8`).
pub(crate) fn detach_speakers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    if g.u8(this.wrapping_add(0x25))? != 0 {
        let sink = g.u32(SINK)?;
        let target = g.u32(g.u32(sink)?.wrapping_add(8))?;
        call(cpu, g, game, target, FRAME, &[u64::from(sink), 1])?;
        if g.u32(this.wrapping_add(0x1C))? != 0 {
            let output = g.u32(g.u32(SINK)?.wrapping_add(0xC))?;
            let channel = g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0x24))?)?;
            call(cpu, g, game, SET_OUTPUT, FRAME, &[u64::from(output), u64::from(channel)])?;
        }
        g.set_u8(this.wrapping_add(0x25), 0)?;
    }
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? != 0 {
            let target = g.u32(g.u32(node)?.wrapping_add(0x1C))?;
            call(cpu, g, game, target, FRAME, &[u64::from(node)])?;
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    for k in 0..2 {
        let slot = this.wrapping_add(0x1C + 4 * k);
        let speaker = g.u32(slot)?;
        if speaker != 0 {
            call(cpu, g, game, RELEASE_SPEAKER, FRAME, &[u64::from(speaker)])?;
            heaps::free_current(cpu, g, game, u64::from(speaker), FRAME)?;
        }
        g.set_u32(slot, 0)?;
    }
    let sink = g.u32(SINK)?;
    for k in 0..2 {
        let output = g.u32(sink.wrapping_add(8))?;
        call(cpu, g, game, CLOSE_OUTPUT, FRAME, &[u64::from(output), k])?;
    }
    Ok(())
}

/// `sub_82493150(this)`: inside the bus lock, queue the release of the module `[this]` (when set,
/// [`objects::release`]); then the three parts at `+0x30` are freed ([`free_speaker_part`]) and
/// cleared.
pub(crate) fn release_speaker(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let entry_r3 = cpu.r[3];
    objects::lock(cpu, g, game, ENTER, entry_r3, FRAME)?;
    let module = g.u32(this)?;
    if module != 0 {
        objects::release(g, module)?;
    }
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, LEAVE, r3, FRAME)?;
    let parts = this.wrapping_add(0x30);
    for k in 0..3 {
        if parts != 0 {
            let slot = parts.wrapping_add(4 * k);
            let part = g.u32(slot)?;
            if part != 0 {
                call(cpu, g, game, SPEAKER_PART, FRAME, &[u64::from(part)])?;
            }
            g.set_u32(slot, 0)?;
        }
    }
    Ok(())
}

/// `sub_82493228(block)`: inside the bus lock, queue the release of the module `[block]` (when
/// set), then free `block` to the current heap; r3 is `block` again.
pub(crate) fn free_speaker_part(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, block: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    objects::lock(cpu, g, game, ENTER, block, FRAME)?;
    let module = g.u32(block as u32)?;
    if module != 0 {
        objects::release(g, module)?;
    }
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, LEAVE, r3, FRAME)?;
    heaps::free_current(cpu, g, game, block, FRAME)?;
    cpu.r[3] = block;
    Ok(())
}

/// `sub_82493300(this)`: with the root's `+0x2C8` record, post its `+0x44` (`+0x48` unless `+0x3C`
/// is 1) × 1/32767 as id 0 to the module `[[+4] + 4·[+0x18]]`, inside the bus lock.
pub(crate) fn post_speaker_level(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let entry_r3 = cpu.r[3];
    let record = g.u32(g.u32(ROOT)?.wrapping_add(0x2C8))?;
    if record == 0 {
        return Ok(());
    }
    let offset = if g.u32(this.wrapping_add(0x3C))? as i32 == 1 { 0x44 } else { 0x48 };
    let raw = g.u32(record.wrapping_add(offset))?;
    let level = fp::mul_single(fp::frsp(fp::fcfid(i64::from(raw as i32))), fp::load_single(g, PER_TOP)?);
    objects::lock(cpu, g, game, ENTER, entry_r3, FRAME)?;
    let index = g.u32(this.wrapping_add(0x18))?;
    let module = g.u32(g.u32(this.wrapping_add(4))?.wrapping_add(index << 2))?;
    let r3 = objects::post(cpu, g, game, module, 0, level, FRAME)?;
    objects::lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_828EB398(this, kind, out, max)`: up to `max` items of the list at `+0x80` (nodes `{next,
/// prev, item}`) whose kind (`this`'s virtual 0x18 on the item's doubleword `+0x18`) is `kind`,
/// stored as words from `out`.
pub(crate) fn collect_items(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, kind: u64, out: u32, max: u64) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let head = this.wrapping_add(0x80);
    let mut node = g.u32(head)?;
    let mut count = 0u32;
    let mut slot = out.wrapping_sub(4);
    while node != head {
        if count as i32 >= max as i32 {
            break;
        }
        let target = g.u32(g.u32(this)?.wrapping_add(0x18))?;
        let item = g.u32(node.wrapping_add(8))?;
        let key = g.u64(item.wrapping_add(0x18))?;
        if call(cpu, g, game, target, FRAME, &[u64::from(this), key])? as i32 == kind as i32 {
            slot = slot.wrapping_add(4);
            g.set_u32(slot, item)?;
            count += 1;
        }
        node = g.u32(node)?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ the music states

/// `sub_824D0278(this, kind_out, value_out)`: with the root's `+0x39C` set, when the dominant kind
/// ([`super::sounds::pick_side`]) is nonzero and the one kept at `+0x64`: of the session record's seven slots
/// on the winning side (kinds `+0x44`, counts `+0x60`), the one with the highest count, if its gain
/// over `+0x68 + 4·slot` reaches field `0x84C1FEC5_0E2D396E` of the music collection, gives the kind
/// and its `+0x7C` value (1 returned). The kind is kept at `+0x64` either way.
pub(crate) fn peak_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, kind_out: u32, value_out: u32) -> Result<u64> {
    const FRAME: u32 = 0xC0;
    let reference = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let root = g.u32(ROOT)?;
    if g.u8(root.wrapping_add(0x39C))? == 0 {
        return Ok(0);
    }
    let kind = call(cpu, g, game, DOMINANT, FRAME, &[u64::from(root)])?;
    let mut found = 0;
    if kind as i32 == g.u32(this.wrapping_add(0x64))? as i32 && kind as i32 != 0 {
        for (offset, word) in [(0, 0), (8, 0), (0xC, 0), (4, NO_FIELD)] {
            g.set_u32(reference.wrapping_add(offset), word)?;
        }
        let record = g.u32(WORLD)?.wrapping_add(0x2F0B0);
        call(cpu, g, game, BIND_FIXED, FRAME, &[u64::from(reference)])?;
        let fresh = g.u32(WORLD)?.wrapping_add(0x2F0B0);
        let (mut zeros, mut ones) = (0u64, 0u64);
        for k in 0..7 {
            let slot_kind = g.u32(fresh.wrapping_add(0x44 + 4 * k))?;
            let count = u64::from(g.u32(fresh.wrapping_add(0x60 + 4 * k))?);
            match slot_kind {
                0 => zeros = zeros.wrapping_add(count),
                1 => ones = ones.wrapping_add(count),
                _ => {}
            }
        }
        let side = if zeros as i32 > ones as i32 { 0 } else { 1 };
        let (mut best, mut peak) = (-1i32, 0u32);
        let mut collection = 0;
        for slot in 0..7 {
            if slot == 6 {
                collection = g.u32(reference)?;
            }
            if g.u32(record.wrapping_add(0x44 + 4 * slot as u32))? as i32 == side {
                let count = g.u32(record.wrapping_add(0x60 + 4 * slot as u32))?;
                if count as i32 > peak as i32 {
                    (best, peak) = (slot, count);
                }
            }
        }
        if best != -1 {
            let slot = best as u32;
            let threshold = g.u32(objects::field(g, game, collection, 0x84C1_FEC5_0E2D_396E)?)?;
            let gain = g.u32(record.wrapping_add(0x60 + 4 * slot))?.wrapping_sub(g.u32(this.wrapping_add(0x68 + 4 * slot))?);
            if gain as i32 >= threshold as i32 {
                g.set_u32(kind_out, kind as u32)?;
                found = 1;
                g.set_u32(value_out, g.u32(record.wrapping_add(0x7C + 4 * slot))?)?;
            }
        }
        if collection != 0 {
            call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(collection)])?;
        }
    }
    g.set_u32(this.wrapping_add(0x64), kind as u32)?;
    Ok(found)
}

const MUSIC_FRAME: u32 = 0x1B0;

/// `sub_824CF350(this, dt)`: the music-state events, posted to the sink (`sub_824AA858`, event block
/// at the frame's `+0x80` cleared by `sub_82481D80`) under the music collection (a reference at the
/// frame's `+0x60`). Outside the session modes (root `+0x40C` 0x23/0x24) it resets
/// (`sub_824CF2B0`). Else: the beat clock `+0x34` (0x6034, or 0x60AD with the dominant kind's bit);
/// the match clock `+0x3C` against the session's `+0x38` id (0x6088); the root's measure against a
/// field once (`+0x40`, 0x6087); then, while the root's measure is positive, the session record's
/// events ([`record_events`]), or else the counters reset ([`reset_states`]).
pub(crate) fn tick_music_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    let sp = (cpu.r[1] as u32).wrapping_sub(MUSIC_FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let reference = local(0x60);
    let mode = g.u32(g.u32(ROOT)?.wrapping_add(0x40C))?;
    for (offset, word) in [(0, 0), (8, 0), (0xC, 0), (4, NO_FIELD)] {
        g.set_u32(reference.wrapping_add(offset), word)?;
    }
    call(cpu, g, game, BIND_FIXED, MUSIC_FRAME, &[u64::from(reference)])?;
    if mode as i32 != 0x23 && mode as i32 != 0x24 {
        call(cpu, g, game, RESET, MUSIC_FRAME, &[u64::from(this)])?;
    } else {
        let beat = fp::add_single(dt, fp::load_single(g, at(0x34))?);
        fp::store_single(g, at(0x34), beat)?;
        let one = fp::load_single(g, ONE)?;
        let zero = fp::load_single(g, ZERO)?;
        if beat > one {
            let root = g.u32(ROOT)?;
            let id = if g.u8(root.wrapping_add(0x39C))? == 0 {
                clear(cpu, g, game, sp)?;
                Some(0x6034)
            } else {
                clear(cpu, g, game, sp)?;
                let kind = call(cpu, g, game, DOMINANT, MUSIC_FRAME, &[u64::from(root)])?;
                if kind as i32 == 0 {
                    None
                } else {
                    g.set_u32(local(0xFC), bit(kind))?;
                    Some(0x60AD)
                }
            };
            if let Some(id) = id {
                post(cpu, g, game, sp, id)?;
                fp::store_single(g, at(0x34), zero)?;
            }
        }
        match_event(cpu, g, game, this, dt, zero, sp)?;
        let mut root;
        if g.u8(at(0x40))? == 0 {
            let limit = fp::load_single(g, leaves::field_or_zero(g, game, reference, 0xD507_2276_AA3D_A1AF, 0)?)?;
            root = g.u32(ROOT)?;
            if measure(g, root)? > limit {
                clear(cpu, g, game, sp)?;
                let count = g.u32(root.wrapping_add(0x410))?;
                g.set_u32(local(0xE0), bit(u64::from(count)))?;
                post(cpu, g, game, sp, 0x6087)?;
                g.set_u8(at(0x40), 1)?;
                root = g.u32(ROOT)?;
            }
        } else {
            root = g.u32(ROOT)?;
        }
        let level = measure(g, root)?;
        if level > zero {
            record_events(cpu, g, game, this, dt, level, zero, root, sp)?;
        } else {
            reset_states(cpu, g, game, this)?;
        }
    }
    let collection = g.u32(reference)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, MUSIC_FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// The match clock of [`tick_music_events`]: while no menu is open (`sub_82D15AC0` on
/// `[0x830CFDE4]`), the session's `+0x88` is positive and an id waits at `+0x38`, `+0x3C` runs up by
/// `dt`; past field `0xFCBAB0DB_061589AA` the match list (field `0x7CA541E2_5362E13A`, walked with
/// `sub_82B6CDF8`/`sub_82B6D848` from the frame's `+0x110`) is searched for an entry whose high word
/// is the id, posting 0x6088 with its low word at `+0xE8`; then the clock and the id are cleared.
#[allow(clippy::too_many_arguments)]
fn match_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64, zero: f64, sp: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let reference = local(0x60);
    let menus = g.u32(MENUS)?;
    if call(cpu, g, game, MENU_OPEN, MUSIC_FRAME, &[u64::from(menus)])? as u8 != 0 {
        return Ok(());
    }
    if !(fp::load_single(g, g.u32(SESSION)?.wrapping_add(0x88))? > zero) || g.u32(at(0x38))? == 0 {
        return Ok(());
    }
    let clock = fp::add_single(fp::load_single(g, at(0x3C))?, dt);
    fp::store_single(g, at(0x3C), clock)?;
    let wait = fp::load_single(g, leaves::field_or_zero(g, game, reference, 0xFCBA_B0DB_0615_89AA, 0)?)?;
    if !(fp::load_single(g, at(0x3C))? > wait) {
        return Ok(());
    }
    let mut index = 0u32;
    loop {
        let view = call(cpu, g, game, FIELD_LIST, MUSIC_FRAME, &[u64::from(local(0x110)), u64::from(reference), MATCH_LIST])? as u32;
        let array = g.u32(view.wrapping_add(8))?;
        if array == 0 {
            break;
        }
        let header = g.u32(view)?;
        let args = [array, g.u32(header.wrapping_add(4))?, g.u32(header)?].map(u64::from);
        let count = call(cpu, g, game, NODE_COUNT, MUSIC_FRAME, &args)?;
        if index >= count as u32 {
            break;
        }
        let entry = leaves::field_or_zero(g, game, reference, MATCH_LIST, index)?;
        g.set_u64(local(0x50), g.u64(entry)?)?;
        if g.u32(local(0x50))? as i32 == g.u32(at(0x38))? as i32 {
            clear(cpu, g, game, sp)?;
            g.set_u32(local(0xE8), g.u32(local(0x54))?)?;
            post(cpu, g, game, sp, 0x6088)?;
            break;
        }
        index += 1;
    }
    fp::store_single(g, at(0x3C), zero)?;
    g.set_u32(at(0x38), 0)
}

/// The session-record part of [`tick_music_events`] (record `[0x83083C38] + 0x2F0B0`, with the
/// root's `level` and 100.0): the streak event ([`streak_event`]); the share event 0x6089 (once,
/// `+0x50`) with [`super::sounds::value_tier`]; the run events 0x6096 and 0x608D against `+0x54`; the solo event
/// 0x6097 (once, `+0x58`); the crowd event 0x6043/0x6040 (once, `+0x60`); last the peak event
/// 0x60AC ([`peak_slot`]) and the record's seven counts copied to `+0x68`.
#[allow(clippy::too_many_arguments)]
fn record_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64, level: f64, zero: f64, mut root: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let hundred = fp::load_single(g, HUNDRED)?;
    let record = g.u32(WORLD)?.wrapping_add(0x2F0B0);
    let field = |offset: u32| record.wrapping_add(offset);
    if record != 0 && g.u32(field(0x30))? as i32 > 0 && g.u32(field(0x38))? as i32 > 0 {
        let id = g.u32(field(0x2C))?;
        if id as i32 != g.u32(at(0x48))? as i32 {
            fp::store_single(g, at(0x44), zero)?;
            g.set_u32(at(0x48), id)?;
            g.set_u8(at(0x61), 0)?;
            root = g.u32(ROOT)?;
        } else if g.u8(at(0x61))? == 0 {
            streak_event(cpu, g, game, this, record, dt, hundred, sp)?;
            root = g.u32(ROOT)?;
        }
    }
    if g.u8(at(0x50))? == 0 {
        let total = fp::add_single(fp::load_single(g, root.wrapping_add(0x384))?, level);
        if total > zero && fp::fctiwz_low_word(fp::mul_single(fp::div_single(level, total), hundred)) as i32 >= g.u32(at(0x4C))? as i32 {
            clear(cpu, g, game, sp)?;
            let (streak, current) = (g.u32(field(0x3C))?, g.u32(field(0x40))?);
            let base = if streak as i32 == 1 { g.u32(field(0x38))? } else { g.u32(field(0x30))? };
            if current as i32 > 0 && base as i32 > 0 {
                let band = call(cpu, g, game, LEVEL_BAND, MUSIC_FRAME, &[u64::from(percent(current, base, hundred))])?;
                if band as i32 != 0 {
                    g.set_u32(local(0xD8), band as u32)?;
                    post(cpu, g, game, sp, 0x6089)?;
                    g.set_u8(at(0x50), 1)?;
                }
                root = g.u32(ROOT)?;
            }
        }
    }
    let expected = g.u32(at(0x54))?;
    if expected as i32 != -1 && g.u32(field(0x40))? as i32 > 0 {
        let streak = g.u32(field(0x3C))?;
        if (streak as i32) < expected as i32 && streak != 1 {
            clear(cpu, g, game, sp)?;
            post(cpu, g, game, sp, 0x6096)?;
            root = g.u32(ROOT)?;
        }
        let streak = g.u32(field(0x3C))?;
        if g.u32(at(0x54))?.wrapping_sub(streak) as i32 > 1 && streak == 1 {
            clear(cpu, g, game, sp)?;
            post(cpu, g, game, sp, 0x608D)?;
            root = g.u32(ROOT)?;
        }
        if g.u8(at(0x58))? == 0 && g.u32(field(0x3C))? == 1 {
            root = solo_event(cpu, g, game, this, record, hundred, root, sp)?;
        }
        if g.u8(at(0x60))? == 0 {
            crowd_event(cpu, g, game, this, record, level, zero, hundred, root, sp)?;
        }
    }
    let streak = g.u32(field(0x3C))?;
    g.set_u32(local(0x70), 0)?;
    g.set_u32(local(0x50), 0x68)?;
    g.set_u32(at(0x54), streak)?;
    let args = [this, local(0x70), local(0x50)].map(u64::from);
    if call(cpu, g, game, PEAK_SLOT, MUSIC_FRAME, &args)? as u8 != 0 {
        let kind = g.u32(local(0x70))?;
        if kind as i32 != 0 {
            clear(cpu, g, game, sp)?;
            let value = g.u32(local(0x50))?;
            g.set_u32(local(0xFC), bit(u64::from(kind)))?;
            if value as i32 != 0x68 {
                let names = local(0x50);
                let name = bind_by_id(cpu, g, game, value, names)?;
                g.set_u32(local(0x88), g.u32(name)?)?;
                let ident = call(cpu, g, game, ID_FIELD, MUSIC_FRAME, &[u64::from(names)])? as u32;
                let ident = g.u32(ident)?;
                let bound = g.u32(names)?;
                g.set_u32(local(0xAC), ident)?;
                if bound != 0 {
                    call(cpu, g, game, RELEASE_COLLECTION, MUSIC_FRAME, &[u64::from(bound)])?;
                }
            }
            post(cpu, g, game, sp, 0x60AC)?;
        }
    }
    let fresh = g.u32(WORLD)?.wrapping_add(0x2F0B0);
    for k in 0..7 {
        let word = g.u32(fresh.wrapping_add(0x60 + 4 * k))?;
        g.set_u32(at(0x68 + 4 * k), word)?;
    }
    Ok(())
}

/// The streak event of [`record_events`]: `+0x44` runs up by `dt`; from field `0x268A8B55_C7363B5F`
/// on, when the record's win share (`+0x30` of `+0x38`, in percent) reaches field
/// `0xFA8A8923_414B5A32`, post 0x6085 with a tier at `+0xE4` (the player stats' four counters
/// against three fields: 8, 4, 2, else 1) when the record's `+0x2C` id is 0, else 0x6086 with the
/// name of the id's collection at `+0x88`; `+0x61` marks it done.
#[allow(clippy::too_many_arguments)]
fn streak_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, record: u32, dt: f64, hundred: f64, sp: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let reference = local(0x60);
    let clock = fp::add_single(fp::load_single(g, at(0x44))?, dt);
    fp::store_single(g, at(0x44), clock)?;
    let wait = fp::load_single(g, leaves::field_or_zero(g, game, reference, 0x268A_8B55_C736_3B5F, 0)?)?;
    if fp::load_single(g, at(0x44))? < wait {
        return Ok(());
    }
    let need = g.u32(leaves::field_or_zero(g, game, reference, 0xFA8A_8923_414B_5A32, 0)?)?;
    let share = percent(g.u32(record.wrapping_add(0x30))?, g.u32(record.wrapping_add(0x38))?, hundred);
    if (share as i32) < need as i32 {
        return Ok(());
    }
    let id = g.u32(record.wrapping_add(0x2C))?;
    if id as i32 == 0 {
        clear(cpu, g, game, sp)?;
        let counters = g.u32(g.u32(g.u32(STATS)?.wrapping_add(0xE0))?.wrapping_add(0x48))?;
        let mut total = 0u64;
        for offset in [0x10, 0xC, 8, 4] {
            total = total.wrapping_add(u64::from(g.u32(counters.wrapping_add(offset))?));
        }
        let total = total as i32;
        let mut tier = 1;
        for (key, value) in [(0x0847_ADF5_B0A9_1F69, 8), (0xE20B_6E96_86A0_204C, 4), (0x31F0_C1E0_0943_DB10, 2)] {
            if total > g.u32(leaves::field_or_zero(g, game, reference, key, 0)?)? as i32 {
                tier = value;
                break;
            }
        }
        g.set_u32(local(0xE4), tier)?;
        post(cpu, g, game, sp, 0x6085)?;
    } else {
        clear(cpu, g, game, sp)?;
        let names = local(0x50);
        let name = bind_by_id(cpu, g, game, id, names)?;
        g.set_u32(local(0x88), g.u32(name)?)?;
        post(cpu, g, game, sp, 0x6086)?;
        let bound = g.u32(names)?;
        if bound != 0 {
            call(cpu, g, game, RELEASE_COLLECTION, MUSIC_FRAME, &[u64::from(bound)])?;
        }
    }
    g.set_u8(at(0x61), 1)
}

/// The collection of event id `id` (the sink's key at `+0x1BE78 + 8·id`, or the default key) bound
/// to the reference at `names` (`sub_824837D0`); returns its name field (`sub_824838D0`).
fn bind_by_id(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u32, names: u32) -> Result<u32> {
    let sink = g.u32(SINK)?;
    for (offset, word) in [(4, NO_FIELD), (0, 0), (8, 0), (0xC, 0)] {
        g.set_u32(names.wrapping_add(offset), word)?;
    }
    let mut key = g.u64(sink.wrapping_add(id.wrapping_add(0x37CF) << 3))?;
    if key == 0 {
        key = DEFAULT_KEY;
    }
    call(cpu, g, game, BIND_KEY, MUSIC_FRAME, &[u64::from(names), key])?;
    Ok(call(cpu, g, game, NAME_FIELD, MUSIC_FRAME, &[u64::from(names)])? as u32)
}

/// The solo event of [`record_events`] (record streak 1, once, `+0x58`): with the root's measure
/// below field `0xF465DCCD_0B1ACD6C` of the music collection (a reference at the frame's `+0x50`)
/// and the record's win share above field `0xCEE5DA5A_D43AE7A1`, post 0x6097 (a nonzero low byte
/// sets `+0x58`). Returns the root as the original last read it.
#[allow(clippy::too_many_arguments)]
fn solo_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, record: u32, hundred: f64, mut root: u32, sp: u32) -> Result<u32> {
    let reference = sp.wrapping_add(0x50);
    for (offset, word) in [(4, NO_FIELD), (0, 0), (8, 0), (0xC, 0)] {
        g.set_u32(reference.wrapping_add(offset), word)?;
    }
    call(cpu, g, game, BIND_FIXED, MUSIC_FRAME, &[u64::from(reference)])?;
    let collection = g.u32(reference)?;
    let limit = fp::load_single(g, objects::field(g, game, collection, 0xF465_DCCD_0B1A_CD6C)?)?;
    root = g.u32(ROOT)?;
    if measure(g, root)? < limit && g.u32(record.wrapping_add(0x38))? as i32 > 0 {
        let share = percent(g.u32(record.wrapping_add(0x30))?, g.u32(record.wrapping_add(0x38))?, hundred);
        let need = objects::field(g, game, collection, 0xCEE5_DA5A_D43A_E7A1)?;
        if collection != 0 {
            root = g.u32(ROOT)?;
        }
        if share as i32 > g.u32(need)? as i32 {
            clear(cpu, g, game, sp)?;
            if post(cpu, g, game, sp, 0x6097)? as u8 != 0 {
                g.set_u8(this.wrapping_add(0x58), 1)?;
            }
            root = g.u32(ROOT)?;
        }
    }
    if collection != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, MUSIC_FRAME, &[u64::from(collection)])?;
        root = g.u32(ROOT)?;
    }
    Ok(root)
}

/// The crowd event of [`record_events`] (once, `+0x60`): with the root's `+0x394` players and the
/// level's share of `+0x384 + level` (percent) at `+0x5C` or above, post 0x6043 unless the record's
/// `+0x40` beats field `0xE7E2EFF0_951DD12C` × players (of the music collection, a reference at the
/// frame's `+0x50`), else 0x6040 with a tier at `+0xA4` (4 past field `0x1C9C8B68_4FED9659` ×
/// players, 2 past field `0x4484FFB6_F294924C` × players, else 1).
#[allow(clippy::too_many_arguments)]
fn crowd_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, record: u32, level: f64, zero: f64, hundred: f64, root: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let players = g.u32(root.wrapping_add(0x394))?;
    if players as i32 <= 0 {
        return Ok(());
    }
    let total = fp::add_single(fp::load_single(g, root.wrapping_add(0x384))?, level);
    if !(total > zero) || (fp::fctiwz_low_word(fp::mul_single(fp::div_single(level, total), hundred)) as i32) < g.u32(at(0x5C))? as i32 {
        return Ok(());
    }
    clear(cpu, g, game, sp)?;
    let reference = local(0x50);
    g.set_u32(reference.wrapping_add(4), NO_FIELD)?;
    g.set_u32(reference, 0)?;
    g.set_u32(reference.wrapping_add(8), 0)?;
    g.set_u32(reference.wrapping_add(0xC), 0)?;
    let current = g.u32(record.wrapping_add(0x40))? as i32;
    call(cpu, g, game, BIND_FIXED, MUSIC_FRAME, &[u64::from(reference)])?;
    let collection = g.u32(reference)?;
    let count = fp::frsp(fp::fcfid(i64::from(players as i32)));
    let scaled = |g: &Guest, at: u32| -> Result<i32> { Ok(fp::fctiwz_low_word(fp::mul_single(fp::load_single(g, at)?, count)) as i32) };
    let id = if current > scaled(g, objects::field(g, game, collection, 0xE7E2_EFF0_951D_D12C)?)? {
        g.set_u32(local(0xA4), 4)?;
        let second = scaled(g, objects::field(g, game, collection, 0x4484_FFB6_F294_924C)?)?;
        let third = objects::field(g, game, collection, 0x1C9C_8B68_4FED_9659)?;
        if current <= second {
            g.set_u32(local(0xA4), 1)?;
        } else if current <= scaled(g, third)? {
            g.set_u32(local(0xA4), 2)?;
        }
        0x6040
    } else {
        0x6043
    };
    post(cpu, g, game, sp, id)?;
    g.set_u8(at(0x60), 1)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, MUSIC_FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// The counters of [`tick_music_events`] reset while the root's measure is not positive: `+0x48`
/// 0x68, `+0x4C` and `+0x5C` new draws (`sub_824CFFA8`, `sub_824D0188`), `+0x54` -1, the flags
/// `+0x40`, `+0x50`, `+0x58`, `+0x60`, `+0x61` and `+0x64` and the seven counts at `+0x68` cleared.
fn reset_states(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(0x48), 0x68)?;
    let first = call(cpu, g, game, DRAW_A, MUSIC_FRAME, &[])?;
    g.set_u32(at(0x4C), first as u32)?;
    g.set_u8(at(0x50), 0)?;
    g.set_u32(at(0x54), u32::MAX)?;
    g.set_u8(at(0x58), 0)?;
    let second = call(cpu, g, game, DRAW_B, MUSIC_FRAME, &[])?;
    g.set_u32(at(0x5C), second as u32)?;
    g.set_u8(at(0x60), 0)?;
    g.set_u8(at(0x61), 0)?;
    g.set_u32(at(0x64), 0)?;
    g.set_u8(at(0x40), 0)?;
    for k in 0..7 {
        g.set_u32(at(0x68 + 4 * k), 0)?;
    }
    Ok(())
}

/// The root's measure: `+0x388 − +0x384` while `+0x380` is set, else `+0x38C`.
fn measure(g: &Guest, root: u32) -> Result<f64> {
    if g.u8(root.wrapping_add(0x380))? != 0 {
        Ok(fp::sub_single(fp::load_single(g, root.wrapping_add(0x388))?, fp::load_single(g, root.wrapping_add(0x384))?))
    } else {
        fp::load_single(g, root.wrapping_add(0x38C))
    }
}

/// `extsw ; fcfid ; frsp` of both words, `fdivs`, × 100 (`fmuls`), `fctiwz`.
fn percent(part: u32, whole: u32, hundred: f64) -> u32 {
    let ratio = fp::div_single(fp::frsp(fp::fcfid(i64::from(part as i32))), fp::frsp(fp::fcfid(i64::from(whole as i32))));
    fp::fctiwz_low_word(fp::mul_single(ratio, hundred))
}

/// `addi -1 ; srwi 31 ; slw ; addi -1 ; and`: bit `n - 1` of a word; 0 when `n - 1` is negative, or
/// when its low six bits pass 31.
fn bit(n: u64) -> u32 {
    let k = n.wrapping_sub(1) as u32;
    if k >> 31 != 0 || k & 63 > 31 { 0 } else { 1 << (k & 63) }
}

/// `sub_82481D80(sp+0x80)`: the event block cleared.
fn clear(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32) -> Result<()> {
    call(cpu, g, game, CLEAR_EVENT, MUSIC_FRAME, &[u64::from(sp.wrapping_add(0x80))]).map(drop)
}

/// `sub_824AA858([0x830CFDDC], id, sp+0x80)`: the event block posted to the sink.
fn post(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32, id: u64) -> Result<u64> {
    let sink = g.u32(SINK)?;
    call(cpu, g, game, POST_EVENT, MUSIC_FRAME, &[u64::from(sink), id, u64::from(sp.wrapping_add(0x80))])
}

// ------------------------------------------------------------------------------ the event sink

/// The reporter every posted event goes to.
const REPORTER: u32 = 0x8308_433C;
/// The sink's 63 sorted event ids; event `id`'s collection key sits at `sink + 0x28 + 8·slot`.
const EVENT_IDS: u32 = 0x8224_CA80;
/// The event collections' class.
const EVENT_CLASS: u64 = 0x9C1F_48F5_D637_E275;
/// An event's timing field (singles `+8` and `+0x18`, byte `+0x30`).
const TIMING: u64 = 0xD675_AF88_AC03_844D;
/// An event's list field: up to 10 (word, single) pairs.
const PAIRS: u64 = 0xDBFE_1D55_3D1B_E6F0;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const ASSIGN_COLLECTION: u32 = 0x82B6_D218;
const MAY_START: u32 = 0x824A_ABD0;
const NAME_WORD: u32 = 0x8248_3820;
const COUNT_NAMED: u32 = 0x8248_1F20;
const TIMERS_READY: u32 = 0x824A_8C78;
const LINE_READY: u32 = 0x824A_75F0;
const PLAYER_IN_STATE: u32 = 0x824A_61C0;
const START_LINE: u32 = 0x824A_73F0;
const REPORT: u32 = 0x824A_AC40;

/// `sub_824AA858(sink, id, block)`: post event `id` to the sink. Its key: for ids 0x6000..0x60AF the
/// slot of `id` in the sorted table at `0x8224CA80` (63 words, binary search; slot 0 when absent)
/// picks `sink + 0x28 + 8·slot`; otherwise, or when that is 0, `0xD7EDBD362D7D2152`. The event's
/// collection (class `0x9C1F48F5D637E275`) binds in the frame at `+0x60`, and `sub_824AABD0` (1 when
/// the timing's byte `+0x30` is clear) must pass. A block without a name (`+0`) gets the mode's
/// (root `+0x40C` below 0x68: the sink's key at `+0x1BE78 + 8·mode`, bound at the frame's `+0x50`,
/// its word `sub_82483820`); `+0x20` becomes 5, or 6 with the root's `+0x441`; up to 10 pairs of
/// list field `0xDBFE1D553D1BE6F0` go to the frame at `+0x70`; the scheduler (`sub_824A8C78(sink, 3,
/// mode, id, .., pairs, count)`, f1 the timing's `+0x18`, f2 its `+8`; mode 0x68 reads as 0x23) and
/// the key's check (`sub_824A75F0`) must both pass; then the line starts (`sub_824A73F0(sink, 1,
/// key, 3, 0, sub_824A61C0(sink, 1))`, r4 = 1 kept from that leaf) and [`report_event`] reports it.
/// Returns 1 when started, else 0.
pub(crate) fn post_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sink: u32, id: u64, block: u32) -> Result<u64> {
    const FRAME: u32 = 0x120;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let reference = local(0x60);
    g.set_u32(reference, 0)?;
    g.set_u32(local(0x64), 0)?;
    let root = g.u32(ROOT)?;
    g.set_u32(local(0x68), 0)?;
    g.set_u32(local(0x6C), 0)?;
    let mut mode = g.u32(root.wrapping_add(0x40C))?;
    if mode as i32 == 0x68 {
        mode = 0x23;
    }
    let short = id as u32 & 0xFFFF;
    let mut key = 0;
    if (0x6000..0x60B0).contains(&short) {
        let (mut low, mut high, mut slot) = (0i32, 0x3Ei32, 0i32);
        while low <= high {
            let mid = (low + high) / 2;
            let value = g.u32(EVENT_IDS.wrapping_add((mid as u32) << 2))? as i32;
            if short as i32 > value {
                low = mid + 1;
            } else if short as i32 == value {
                slot = mid;
                break;
            } else {
                high = mid - 1;
            }
        }
        key = g.u64(sink.wrapping_add((slot as u32).wrapping_add(5) << 3))?;
    }
    if key == 0 {
        key = DEFAULT_KEY;
    }
    let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[EVENT_CLASS, key])?;
    call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(reference), collection])?;
    let timing = objects::field(g, game, g.u32(reference)?, TIMING)?;
    let always = u64::from(g.u8(timing.wrapping_add(0x30))? == 0);
    let mut started = 0;
    if call(cpu, g, game, MAY_START, FRAME, &[always])? as u8 != 0 {
        if g.u32(block)? == 0 {
            let current = g.u32(g.u32(ROOT)?.wrapping_add(0x40C))?;
            if (current as i32) < 0x68 {
                let names = local(0x50);
                for (offset, word) in [(4, NO_FIELD), (0, 0), (8, 0), (0xC, 0)] {
                    g.set_u32(names.wrapping_add(offset), word)?;
                }
                let mut name_key = g.u64(sink.wrapping_add(current.wrapping_add(0x37CF) << 3))?;
                if name_key == 0 {
                    name_key = DEFAULT_KEY;
                }
                call(cpu, g, game, BIND_KEY, FRAME, &[u64::from(names), name_key])?;
                let name = call(cpu, g, game, NAME_WORD, FRAME, &[u64::from(names)])? as u32;
                let value = g.u32(name)?;
                let bound = g.u32(names)?;
                g.set_u32(block, value)?;
                if bound != 0 {
                    call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
                }
            }
        }
        let root = g.u32(ROOT)?;
        let held = u32::from(g.u8(root.wrapping_add(0x441))? != 0);
        g.set_u32(block.wrapping_add(0x20), (held + 1) | 4)?;
        let mut count = call(cpu, g, game, COUNT_NAMED, FRAME, &[u64::from(reference)])?;
        if count as i32 > 10 {
            count = 10;
        }
        for i in 0..(count as i32).max(0) as u32 {
            let element = leaves::field_or_zero(g, game, reference, PAIRS, i)?;
            let pair = g.u64(element)?;
            g.set_u64(local(0x50), pair)?;
            // `lwz` + `lfs`/`stfsu`: the two words copied as they are.
            g.set_u64(local(0x70 + 8 * i), pair)?;
        }
        let spread = objects::field(g, game, g.u32(reference)?, TIMING)?;
        let weight = objects::field(g, game, g.u32(reference)?, TIMING)?;
        cpu.f[1] = fp::load_single(g, weight.wrapping_add(0x18))?;
        cpu.f[2] = fp::load_single(g, spread.wrapping_add(8))?;
        let args = [u64::from(sink), 3, u64::from(mode), id, cpu.r[7], cpu.r[8], u64::from(local(0x70)), count];
        if call(cpu, g, game, TIMERS_READY, FRAME, &args)? as u8 != 0 && call(cpu, g, game, LINE_READY, FRAME, &[key])? as u8 != 0 {
            let player = call(cpu, g, game, PLAYER_IN_STATE, FRAME, &[u64::from(sink), 1])?;
            call(cpu, g, game, START_LINE, FRAME, &[u64::from(sink), 1, key, 3, 0, player])?;
            call(cpu, g, game, REPORT, FRAME, &[id, u64::from(block)])?;
            started = 1;
        }
    }
    let collection = g.u32(reference)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(collection)])?;
    }
    Ok(started)
}

/// `sub_824AAC40(id, block)`: report event `id` through the callback at `[0x8308433C]` with the word
/// `id << 16 | 3` (low 16 bits of the id, built in the frame at `+0x50`), the count, the block's
/// `+0` and the words the id lists (every other id: `+0` alone). r3 is the callback's.
pub(crate) fn report_event(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u64, block: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let extra: &[u32] = match id as u32 {
        0x6000 | 0x600B => &[0x1C],
        0x6004 => &[8, 0x20, 0x2C],
        0x6006 => &[0xC, 0x20],
        0x6008 => &[0x14],
        0x6009 => &[0x18, 0x20],
        0x6038 => &[8, 0x2C, 0x80, 0x1C],
        0x6040 => &[0x24],
        0x6047 | 0x6076 => &[4, 0x28],
        0x6062 | 0x6063 => &[0x3C],
        0x6064 => &[0x34],
        0x6065 | 0x607A => &[0x18],
        0x606B => &[0x40],
        0x606C => &[0x44],
        0x606D => &[0x48],
        0x606E | 0x6078 => &[0x4C],
        0x6070 | 0x6079 => &[0x50],
        0x6080 | 0x6082 => &[0x5C],
        0x6084 | 0x6086 => &[8, 0x2C],
        0x6085 => &[0x64],
        0x6087 => &[0x60],
        0x6088 => &[0x68],
        0x6089 => &[0x58],
        0x6098 => &[0x2C],
        0x60AC => &[8, 0x2C, 0x7C],
        0x60AD => &[0x7C],
        0x60AF => &[0x7C, 0x1C],
        _ => &[],
    };
    let packet = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u16(packet, id as u16)?;
    g.set_u8(packet.wrapping_add(3), 3)?;
    g.set_u8(packet.wrapping_add(2), 0)?;
    let mut args = [0u64; 7];
    args[0] = u64::from(g.u32(packet)?);
    args[1] = extra.len() as u64 + 1;
    args[2] = u64::from(g.u32(block)?);
    for (k, &offset) in extra.iter().enumerate() {
        args[3 + k] = u64::from(g.u32(block.wrapping_add(offset))?);
    }
    let target = g.u32(REPORTER)?;
    call(cpu, g, game, target, FRAME, &args[..3 + extra.len()]).map(drop)
}

// ------------------------------------------------------------------------------ the skater's speech

/// The sink's 73 sorted speech kinds; kind `k`'s collection key sits at `sink + 0x610 + 8·slot`.
const KIND_IDS: u32 = 0x8224_CB80;
/// A kind's list field: up to 10 (word, single) pairs.
const KIND_PAIRS: u64 = 0x201A_CC14_626E_D8EB;
const TIMING_OF: u32 = 0x8248_1F90;
const LOADING: u32 = 0x8279_E180;
const REPORT_KIND: u32 = 0x824A_C898;
const REQUEST_KIND: u32 = 0x824A_C560;
const REQUEST_SPEECH: u32 = 0x824A_CD00;
const RANDOM: u32 = 0x82A8_AF10;
const MEMCPY: u32 = 0x82F5_2B30;
const POST_TO_OWNER: u32 = 0x824A_9A20;
const POST_TO_EMITTER: u32 = 0x824D_AC00;
const NODE_RANGES: u32 = 0x824F_2DF0;
const NODE_LINK: u32 = 0x824F_2EA8;
const MODE_NAME: u32 = 0x8248_3A88;
const MODE_ID: u32 = 0x8248_3980;
const SPOT_NAME: u32 = 0x8248_3A30;
const SPOT_ID: u32 = 0x8248_3928;
/// The bus root's `+0x68` silences speech.
const BUS_MUTE: u32 = 0x68;

/// `sub_824AC898(kind, block)`: report speech kind `kind` through the callback at `[0x8308433C]` with
/// the word `kind << 16` (low 16 bits, built in the frame at `+0x50`), the count and the block's
/// words the kind lists (every other kind: `+0`, `+4`). r3 is the callback's.
pub(crate) fn report_kind(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64, block: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let words: &[u32] = match kind as u32 {
        0 | 1 => &[4, 0, 8],
        0xF7 => &[0, 0x24, 4],
        0xFB => &[0, 4, 0x28],
        0xFE => &[4, 0x14, 0, 0x10],
        0x10C => &[0, 4, 0x2C],
        0x10F | 0x112 | 0x113 => &[0, 4, 0x30],
        0x118 => &[0, 4, 0x34],
        0x11F | 0x120 => &[4, 0, 0x10, 0x14],
        _ => &[0, 4],
    };
    let packet = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u16(packet, kind as u16)?;
    g.set_u8(packet.wrapping_add(3), 0)?;
    g.set_u8(packet.wrapping_add(2), 0)?;
    let mut args = [0u64; 6];
    args[0] = u64::from(g.u32(packet)?);
    args[1] = words.len() as u64;
    for (k, &offset) in words.iter().enumerate() {
        args[2 + k] = u64::from(g.u32(block.wrapping_add(offset))?);
    }
    let target = g.u32(REPORTER)?;
    call(cpu, g, game, target, FRAME, &args[..2 + words.len()]).map(drop)
}

/// `sub_824AC560(sink, kind, mode, record, r7, r8)`: ask for speech kind `kind`. Its key: for kinds
/// below 0x126 the slot of `kind` in the sorted table at `0x8224CB80` (73 words, binary search; slot
/// 0 when absent) picks `sink + 0x610 + 8·slot`; otherwise, or when that is 0, `0xD7EDBD362D7D2152`.
/// The kind's collection (class `0x9C1F48F5D637E275`) binds in the frame at `+0x60`. It plays only
/// when the timing's (`sub_82481F90`) `+0x30` is set or the world is not loading (`sub_8279E180`),
/// and the bus root's `+0x68` and the game root's `+0x3E5` are clear. Then up to 10 entries of list
/// field `0x201ACC14626ED8EB` (8 bytes each) go to the frame at `+0x70`; the scheduler
/// (`sub_824A8C78(sink, 0, mode, kind, .., entries, count)`, f1 the timing field's `+0x18` (the
/// timing's `+0x34` in mode 0x1F, `+0x38` in 0x1E), f2 its `+8`) and the key's check
/// (`sub_824A75F0`) must both pass; then the line starts (`sub_824A73F0(sink, 0, key, 0, r7, r8)`)
/// and [`report_kind`] reports it with `record`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn request_kind(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sink: u32, kind: u64, mode: u64, record: u64, r7: u64, r8: u64) -> Result<()> {
    const FRAME: u32 = 0x130;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let reference = local(0x60);
    for k in 0..4u32 {
        g.set_u32(reference.wrapping_add(4 * k), 0)?;
    }
    let short = kind as u32 & 0xFFFF;
    let mut key = 0;
    if short < 0x126 {
        let (mut low, mut high, mut slot) = (0i32, 0x48i32, 0i32);
        while low <= high {
            let mid = (low + high) / 2;
            let value = g.u32(KIND_IDS.wrapping_add((mid as u32) << 2))? as i32;
            if short as i32 > value {
                low = mid + 1;
            } else if short as i32 == value {
                slot = mid;
                break;
            } else {
                high = mid - 1;
            }
        }
        key = g.u64(sink.wrapping_add((slot as u32).wrapping_add(0xC2) << 3))?;
    }
    if key == 0 {
        key = DEFAULT_KEY;
    }
    let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[EVENT_CLASS, key])?;
    call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(reference), collection])?;
    let timing = call(cpu, g, game, TIMING_OF, FRAME, &[u64::from(reference)])? as u32;
    let blocked = g.u8(timing.wrapping_add(0x30))? == 0 && call(cpu, g, game, LOADING, FRAME, &[u64::from(g.u32(WORLD)?)])? as u8 != 0;
    if !blocked && g.u8(g.u32(BUS_ROOT)?.wrapping_add(BUS_MUTE))? == 0 && g.u8(g.u32(ROOT)?.wrapping_add(0x3E5))? == 0 {
        let view = call(cpu, g, game, FIELD_LIST, FRAME, &[u64::from(local(0x50)), u64::from(reference), KIND_PAIRS])? as u32;
        let array = g.u32(view.wrapping_add(8))?;
        let mut count = if array == 0 {
            0
        } else {
            let header = g.u32(view)?;
            let args = [array, g.u32(header.wrapping_add(4))?, g.u32(header)?].map(u64::from);
            call(cpu, g, game, NODE_COUNT, FRAME, &args)?
        };
        if count as i32 > 10 {
            count = 10;
        }
        for i in 0..(count as i32).max(0) as u32 {
            let element = leaves::field_or_zero(g, game, reference, KIND_PAIRS, i)?;
            let pair = g.u64(element)?;
            g.set_u64(local(0x50), pair)?;
            // `lwz` + `lfs`/`stfsu`: the two words copied as they are.
            g.set_u64(local(0x70 + 8 * i), pair)?;
        }
        let mut weight = fp::load_single(g, objects::field(g, game, g.u32(reference)?, TIMING)?.wrapping_add(0x18))?;
        let own_weight = match mode as i32 {
            0x1F => Some(0x34),
            0x1E => Some(0x38),
            _ => None,
        };
        if let Some(offset) = own_weight {
            let timing = call(cpu, g, game, TIMING_OF, FRAME, &[u64::from(reference)])? as u32;
            weight = fp::load_single(g, timing.wrapping_add(offset))?;
        }
        let spread = objects::field(g, game, g.u32(reference)?, TIMING)?;
        cpu.f[1] = weight;
        cpu.f[2] = fp::load_single(g, spread.wrapping_add(8))?;
        let args = [u64::from(sink), 0, mode, kind, cpu.r[7], cpu.r[8], u64::from(local(0x70)), count];
        if call(cpu, g, game, TIMERS_READY, FRAME, &args)? as u8 != 0 && call(cpu, g, game, LINE_READY, FRAME, &[key])? as u8 != 0 {
            call(cpu, g, game, START_LINE, FRAME, &[u64::from(sink), 0, key, 0, r7, r8])?;
            call(cpu, g, game, REPORT_KIND, FRAME, &[kind, record])?;
        }
    }
    let collection = g.u32(reference)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(collection)])?;
    }
    Ok(())
}

/// The collection key of `id` in the sink's table at `+0x1BE78` (8 bytes each), or the default key.
fn sink_key(g: &Guest, id: u32) -> Result<u64> {
    let key = g.u64(g.u32(SINK)?.wrapping_add(id.wrapping_add(0x37CF) << 3))?;
    Ok(if key == 0 { DEFAULT_KEY } else { key })
}

/// `sub_824BDA90(this, dt)`: the skater's speech. Three loudness flags: the skater's (`[+0x20]`)
/// `+0x254` past field `0x7503A1AD356BFCCD`, `+0x260` and `+0x258` past field `0x359EC8EF52598AA8`
/// (the cache's `+0x2C` holder); the cooldown `+0x1EC` runs down by `dt`. A remote skater (owner
/// `[+0x1C]` with `+0x48`) with the third flag asks for line 0x801D (`sub_824ACD00`, a cleared info
/// block at the frame's `+0x90`) and posts 0x607A (with the skater's `+0x2CC`) or 0x6036 (an event
/// block at `+0x150`). Otherwise: the owner's `+0x4C` id, a call (0x207E, kind 0x126; any flag:
/// 0x2024/3, or in root state 0x13/0x14 0x203A/0x2030 by a coin (`sub_82A8AF10`) with kind 0x11) and
/// with the third flag the root's `+0x2C4` voice of that id (`+0x4C`, active) gets `+0x94` = 3.0;
/// the call goes to the owner (`sub_824A9A20([owner+0x40], ..)`, a zeroed record by value at the
/// frame's `+0x50` and five zero doublewords from `+0x90`). With the third flag, the cooldown out
/// and the session record (`[0x83083C38]+0x2F078`) on the skater's spot (`+0x98` & 0xF against
/// `+0x25C`): the cooldown restarts at 1.0 and, in a mode below 0x68 whose node ranges
/// (`sub_824F2DF0`) and link (`sub_824F2EA8`) exist, the mode's names go to a record at `+0xD0`
/// for speech kind 0xFE (with the owner's id names, ids below 0x1E) or 0xF8 ([`request_kind`]).
/// Last, an owner with `+0x50` positive posts 0x2062 through the emitter (`+0x90`) of the root's
/// first active `+0x2C4` voice on its `+0x40` (`sub_824DAC00`).
pub(crate) fn tick_skater_speech(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x260;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let over = |g: &Guest, game: &Game, offset: u32, key: u64| -> Result<bool> {
        let value = fp::load_single(g, g.u32(at(0x20))?.wrapping_add(offset))?;
        Ok(value > cache_single(g, game, 0x2C, key)?)
    };
    let loud = over(g, game, 0x254, 0x7503_A1AD_356B_FCCD)?;
    let hard = over(g, game, 0x260, 0x359E_C8EF_5259_8AA8)?;
    let near = over(g, game, 0x258, 0x359E_C8EF_5259_8AA8)?;
    let cooldown = fp::load_single(g, at(0x1EC))?;
    let zero = fp::load_single(g, ZERO)?;
    if cooldown > zero {
        fp::store_single(g, at(0x1EC), fp::sub_single(cooldown, dt))?;
    }
    let owner = g.u32(at(0x1C))?;
    if g.u8(owner.wrapping_add(0x48))? != 0 {
        call(cpu, g, game, CLEAR_EVENT, FRAME, &[u64::from(local(0x150))])?;
        for k in 0..6 {
            g.set_u32(local(0x90 + 4 * k), 0)?;
        }
        if !near {
            return Ok(());
        }
        call(cpu, g, game, REQUEST_SPEECH, FRAME, &[u64::from(g.u32(SINK)?), 0x801D, u64::from(local(0x90))])?;
        let id = if g.u8(g.u32(at(0x20))?.wrapping_add(0x2CC))? != 0 { 0x607A } else { 0x6036 };
        let sink = g.u32(SINK)?;
        return call(cpu, g, game, POST_EVENT, FRAME, &[u64::from(sink), id, u64::from(local(0x150))]).map(drop);
    }
    let speaker = g.u32(owner.wrapping_add(0x4C))?;
    let mut root = g.u32(ROOT)?;
    for k in 0..10 {
        g.set_u32(local(0x90 + 4 * k), 0)?;
    }
    for k in 0..14 {
        g.set_u32(local(0x110 + 4 * k), 0)?;
    }
    let state = g.u32(root.wrapping_add(0x37C))? as i32;
    let any = loud || hard || near;
    let (mut call_id, mut call_kind) = (0x207Eu64, 0x126u64);
    if state == 0x13 || state == 0x14 {
        if any {
            let coin = call(cpu, g, game, RANDOM, FRAME, &[])?;
            root = g.u32(ROOT)?;
            call_kind = 0x11;
            // `subfic ; subfe ; rlwinm ; rlwinm ; addi`: 0x203A, or 0x2030 with the doubled word's high half.
            call_id = if coin & 1 == 0 { 0x203A } else { 0xFFFF_FFFF_0000_2030 };
        }
    } else if any {
        (call_id, call_kind) = (0x2024, 3);
    }
    if near {
        let list = g.u32(root.wrapping_add(0x2C4))?;
        if list != 0 {
            let mut node = g.u32(list.wrapping_add(0x10))?;
            while node != 0 {
                if g.u32(node.wrapping_add(0x4C))? as i32 == speaker as i32 && g.u8(node.wrapping_add(0x34))? != 0 {
                    let three = fp::load_single(g, THREE)?;
                    fp::store_single(g, node.wrapping_add(0x94), three)?;
                    break;
                }
                node = g.u32(node.wrapping_add(4))?;
            }
        }
    }
    let record_args = [u64::from(local(0x50)), u64::from(local(0x110)), 0x38];
    call(cpu, g, game, MEMCPY, FRAME, &record_args)?;
    let owner = g.u32(at(0x1C))?;
    let spilled: [u64; 5] = [g.u64(local(0x90))?, g.u64(local(0x98))?, g.u64(local(0xA0))?, g.u64(local(0xA8))?, g.u64(local(0xB0))?];
    let target = u64::from(g.u32(owner.wrapping_add(0x40))?);
    let args = [target, call_id, spilled[0], spilled[1], spilled[2], spilled[3], spilled[4], call_kind];
    call(cpu, g, game, POST_TO_OWNER, FRAME, &args)?;
    if !near || fp::load_single(g, at(0x1EC))? > zero {
        return Ok(());
    }
    let record = g.u32(g.u32(WORLD)?.wrapping_add(0x2F078))?;
    if record == 0 || g.u32(g.u32(at(0x20))?.wrapping_add(0x25C))? as i32 != i32::from(g.u16(record.wrapping_add(0x98))? & 0xF) {
        return Ok(());
    }
    let one = fp::load_single(g, ONE)?;
    fp::store_single(g, at(0x1EC), one)?;
    root = g.u32(ROOT)?;
    let mode = g.u32(root.wrapping_add(0x40C))?;
    if (mode as i32) < 0x68 {
        for k in 0..10 {
            g.set_u32(local(0x90 + 4 * k), 0)?;
        }
        let nodes = g.u32(root.wrapping_add(0x2A4))?;
        for k in 0..14 {
            g.set_u32(local(0xD0 + 4 * k), 0)?;
        }
        let ranges = [nodes, mode, local(0x90), local(0xD0)].map(u64::from);
        if call(cpu, g, game, NODE_RANGES, FRAME, &ranges)? as u32 != 0 {
            let names = local(0x90);
            for (offset, word) in [(4, NO_FIELD), (0, 0), (8, 0), (0xC, 0)] {
                g.set_u32(names.wrapping_add(offset), word)?;
            }
            let key = sink_key(g, mode)?;
            call(cpu, g, game, BIND_KEY, FRAME, &[u64::from(names), key])?;
            let name = call(cpu, g, game, MODE_NAME, FRAME, &[u64::from(names)])? as u32;
            g.set_u32(local(0xD0), g.u32(name)?)?;
            let ident = call(cpu, g, game, MODE_ID, FRAME, &[u64::from(names)])? as u32;
            g.set_u32(local(0xD4), g.u32(ident)?)?;
            let link = call(cpu, g, game, NODE_LINK, FRAME, &[u64::from(nodes), u64::from(mode), u64::from(local(0x148))])?;
            if link as u32 != 0 {
                let link = link as u32;
                let sink = g.u32(SINK)?;
                if (speaker as i32) < 0x1E {
                    let spot = local(0xC0);
                    for (offset, word) in [(4, NO_FIELD), (0, 0), (8, 0), (0xC, 0)] {
                        g.set_u32(spot.wrapping_add(offset), word)?;
                    }
                    let key = g.u64(sink.wrapping_add(speaker.wrapping_add(0x37CF) << 3))?;
                    let key = if key == 0 { DEFAULT_KEY } else { key };
                    call(cpu, g, game, BIND_KEY, FRAME, &[u64::from(spot), key])?;
                    let name = call(cpu, g, game, SPOT_NAME, FRAME, &[u64::from(spot)])? as u32;
                    g.set_u32(local(0xE0), g.u32(name)?)?;
                    let ident = call(cpu, g, game, SPOT_ID, FRAME, &[u64::from(spot)])? as u32;
                    let sink = g.u32(SINK)?;
                    let (flag, word) = (g.u8(link.wrapping_add(0x4C))?, g.u32(link.wrapping_add(0x48))?);
                    g.set_u32(local(0xE4), g.u32(ident)?)?;
                    let args = [u64::from(sink), 0xFE, u64::from(mode), u64::from(local(0xD0)), u64::from(word), u64::from(flag)];
                    call(cpu, g, game, REQUEST_KIND, FRAME, &args)?;
                    let bound = g.u32(spot)?;
                    if bound != 0 {
                        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
                    }
                } else {
                    let (flag, word) = (g.u8(link.wrapping_add(0x4C))?, g.u32(link.wrapping_add(0x48))?);
                    let args = [u64::from(sink), 0xF8, u64::from(mode), u64::from(local(0xD0)), u64::from(word), u64::from(flag)];
                    call(cpu, g, game, REQUEST_KIND, FRAME, &args)?;
                }
            }
            let bound = g.u32(names)?;
            if bound != 0 {
                call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
            }
            root = g.u32(ROOT)?;
        }
    }
    let owner = g.u32(at(0x1C))?;
    if g.u32(owner.wrapping_add(0x50))? as i32 <= 0 {
        return Ok(());
    }
    let list = g.u32(root.wrapping_add(0x2C4))?;
    let wanted = g.u32(owner.wrapping_add(0x40))?;
    if list == 0 {
        return Ok(());
    }
    let mut node = g.u32(list.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? != 0 && g.u32(node.wrapping_add(0x40))? as i32 == wanted as i32 {
            let emitter = g.u32(node.wrapping_add(0x90))?;
            if emitter == 0 {
                return Ok(());
            }
            call(cpu, g, game, MEMCPY, FRAME, &record_args)?;
            let args = [u64::from(emitter), 0x2062, spilled[0], spilled[1], spilled[2], spilled[3], spilled[4], 0x126];
            return call(cpu, g, game, POST_TO_EMITTER, FRAME, &args).map(drop);
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ the speaker plug-ins

/// The eight DSP plug-in classes [`register_plugins`] registers, in its order.
const PLUGINS: [u32; 8] = [0x82FD_28C0, 0x82FD_2CAC, 0x82FC_E910, 0x82FC_F3D8, 0x82FC_E0E0, 0x82FC_E3BC, 0x82FD_11D4, 0x82FD_1788];
const REGISTER_CLASS: u32 = 0x82B4_6770;
/// Set once the plug-ins are registered.
const PLUGINS_READY: u32 = 0x8308_28E6;

/// `sub_82483AE0()`: inside the bus lock (entered with the caller's r3), register the eight speaker
/// plug-in classes with the registry `[[0x830CFDBC]+0xC]` (`sub_82B46770`, the registry reread for
/// each); the leave gets the last registration's r3. Then the flag byte `0x830828E6` is set.
pub(crate) fn register_plugins(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let entry_r3 = cpu.r[3];
    objects::lock(cpu, g, game, ENTER, entry_r3, FRAME)?;
    for class in PLUGINS {
        let registry = g.u32(g.u32(BUS_ROOT)?.wrapping_add(0xC))?;
        call(cpu, g, game, REGISTER_CLASS, FRAME, &[u64::from(registry), u64::from(class)])?;
    }
    let r3 = cpu.r[3];
    objects::lock(cpu, g, game, LEAVE, r3, FRAME)?;
    g.set_u8(PLUGINS_READY, 1)
}
