//! Game-side audio ports, eleventh batch: the grain player's next grain (`sub_828ECAB0`) and its
//! per-block plug-in (`sub_828EC6F0`), the speed-driven grain layers (`sub_824E7980`), the surface
//! voices (`sub_824BA630`) and the emitter-status list rebuild (`sub_828EA4E0`). Every `bl` and
//! `bctrl` goes through [`call`] (callees that are not ported run interpreted) or an existing native
//! helper; every register a callee reads is passed explicitly with the value the original has
//! there; frame scratch that a callee reads sits at the original's frame addresses. Float branches
//! follow the interpreter: an unordered compare takes `bge`/`ble`/`bne` only.

use super::leaves::{self, NO_FIELD, ROOT};
use super::sfx9::{cache_single, cache_word, idle, level_word, tell};
use super::sfx10::unit;
use super::{call, csis, heaps, objects, sfx4};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// Rodata singles -1.0, 0.0, 1.0, 0.5, 2^-31, 1000 and 3.6.
const MINUS_ONE: u32 = 0x8216_DEE0;
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const HALF: u32 = 0x8209_975C;
const TWO_POW_MINUS_31: u32 = 0x822F_8AFC;
const THOUSAND: u32 = 0x8225_6FE8;
const SPEED_SCALE: u32 = 0x822F_8628;
/// The grain players' lock owner (`+0x54`/`+0x58` hooks, `+0x60` critical section).
const GRAIN_SYSTEM: u32 = 0x8307_762C;
/// The bus root (`[[+0x2C]]` the send target).
const BUS_ROOT: u32 = 0x830C_FDBC;
/// The bus manager `sub_824916E8` configures.
const BUS_MANAGER: u32 = 0x830C_FDEC;
/// The Attrib database and the per-row collection keys (16 bytes a row).
const DATABASE: u32 = 0x8308_4614;
const ROW_KEYS: u32 = 0x8302_D6F0;
/// The index of the current context's heap.
const CURRENT_HEAP: u32 = 0x830B_D600;
const VOICE_HEAP: u32 = 0x8303_6220;
/// "Splice", "Unnamed", "EmitterStatus", "xcore::eastl_alloc".
const SPLICE: u32 = 0x8216_3FD8;
const UNNAMED: u32 = 0x8215_F340;
const EMITTER_STATUS: u32 = 0x8217_4338;
const ALLOC_TAG: u32 = 0x822F_B850;

const CANDIDATES: u32 = 0x828E_CA08;
const RANDOM: u32 = 0x82A8_AF10;
const PICK: u32 = 0x828E_CAB0;
const START_VOICE: u32 = 0x828E_C3F0;
const FADE_OUT: u32 = 0x828E_C2F8;
const STOP_VOICE: u32 = 0x828E_BCB0;
const CSIS_ALLOC: u32 = 0x828E_2730;
const ALLOC_FLAGGED: u32 = 0x828A_AC28;
const ALLOC_IN: u32 = 0x828A_AE90;
const START_GROUP: u32 = 0x8297_5700;
const START_VOICES: u32 = 0x8297_5A60;
const DB_GET_CLASS: u32 = 0x82B6_BC30;
const CLASS_COLLECTION: u32 = 0x82B6_DE10;
const ASSIGN_COLLECTION: u32 = 0x82B6_D218;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const QUEUE_COLLISION: u32 = 0x8248_6EF0;

// ------------------------------------------------------------------------------ sub_828ECAB0

/// `sub_828ECAB0(this)`: the grain player's next grain start (f1). The target is `([+0x38] −
/// [+0x1C]) × [+0xC]`; the gaps around the recent grains (16 twelve-byte entries `{start, end, u16
/// next}` from `+0xAC`, start-sorted from the head `+0x16C`) are cut into windows of the grain length
/// `[+0x14] + [+0x18] + [+0x10]` inside `[target, target + [+0x1C]]` (`sub_828ECA08`, 64 records in
/// the frame at `+0x70`, the count at `+0x50`). With none, or with entry 15 the last one stored
/// (`+0x16E`), the list collapses to that entry and the search runs again, unless at most one grain
/// fits the window, when the target is returned. Otherwise a drawn candidate (`sub_82A8AF10`) goes
/// into the free entry (`+0x170`), is linked in by start and its start returned.
pub(crate) fn pick_grain(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<f64> {
    const FRAME: u32 = 0x3A0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let entry = |index: i32| this.wrapping_add((index as u32).wrapping_mul(12)).wrapping_add(0xAC);
    let minus_one = fp::load_single(g, MINUS_ONE)?;
    let found = loop {
        let pair = fp::add_single(fp::load_single(g, at(0x14))?, fp::load_single(g, at(0x18))?);
        let attack = fp::load_single(g, at(0x10))?;
        let window = fp::load_single(g, at(0x1C))?;
        let span = fp::sub_single(fp::load_single(g, at(0x38))?, window);
        let position = fp::load_single(g, at(0xC))?;
        let length = fp::add_single(pair, attack);
        let target = fp::mul_single(span, position);
        let fits = fp::fctiwz_low_word(fp::div_single(window, length)) as i32;
        let bounds = (length, target, fp::add_single(window, target));
        for k in 0..64 {
            let record = local(0x70 + 12 * k);
            fp::store_single(g, record, minus_one)?;
            fp::store_single(g, record.wrapping_add(4), minus_one)?;
            g.set_u16(record.wrapping_add(8), 0)?;
        }
        let head = g.u16(at(0x16C))? as i16 as i32;
        fp::store_single(g, local(0x58), minus_one)?;
        fp::store_single(g, local(0x5C), minus_one)?;
        g.set_u16(local(0x60), 0)?;
        g.set_u32(local(0x50), 0)?;
        let mut found = 0;
        let first = fp::load_single(g, entry(head))?;
        if target < first {
            fp::store_single(g, local(0x58), target)?;
            fp::store_single(g, local(0x5C), first)?;
            found = windows(cpu, g, game, sp, bounds)?;
        }
        let mut current = g.u16(at(0x16C))? as i16 as i32;
        while current != -1 {
            let next_at = entry(current).wrapping_add(8);
            let next = g.u16(next_at)? as i16 as i32;
            fp::store_single(g, local(0x58), fp::load_single(g, entry(current).wrapping_add(4))?)?;
            let limit = fp::load_single(g, if next == -1 { at(0x38) } else { entry(next) })?;
            fp::store_single(g, local(0x5C), limit)?;
            if (found as i32) < 0x40 {
                found = windows(cpu, g, game, sp, bounds)?;
            }
            current = g.u16(next_at)? as i16 as i32;
        }
        if found != 0 && g.u16(at(0x16E))? != 0xF {
            break found;
        }
        let last = entry(g.u16(at(0x16E))? as i16 as i32);
        for offset in [0, 4, 8] {
            let word = g.u32(last.wrapping_add(offset))?;
            g.set_u32(at(0xAC + offset), word)?;
        }
        g.set_u16(at(0xB4), 0xFFFF)?;
        g.set_u16(at(0x16C), 0)?;
        g.set_u16(at(0x16E), 0)?;
        g.set_u16(at(0x170), 1)?;
        for k in 1..16 {
            let record = entry(k);
            fp::store_single(g, record, minus_one)?;
            g.set_u16(record.wrapping_add(8), 0)?;
            fp::store_single(g, record.wrapping_add(4), minus_one)?;
            g.set_u16(record.wrapping_add(8), (k + 1) as u16)?;
        }
        g.set_u16(at(0x168), 0xFFFF)?;
        if fits <= 1 {
            return Ok(target);
        }
    };
    let random = call(cpu, g, game, RANDOM, FRAME, &[])? as u32;
    let free = g.u16(at(0x170))?;
    let count = fp::frsp(fp::fcfid(i64::from(found as i32)));
    let draw = fp::frsp(fp::fcfid(i64::from(random)));
    let scale = fp::load_single(g, TWO_POW_MINUS_31)?;
    let half = fp::load_single(g, HALF)?;
    let new_at = entry(free as i16 as i32);
    g.set_u16(at(0x170), g.u16(new_at.wrapping_add(8))?)?;
    let index = fp::fctiwz_low_word(fp::mul_single(fp::mul_single(fp::mul_single(draw, scale), half), count));
    let candidate = local(0x70).wrapping_add(index.wrapping_mul(12));
    let (start, next, end) = (g.u32(candidate)?, g.u32(candidate.wrapping_add(8))?, g.u32(candidate.wrapping_add(4))?);
    g.set_u32(new_at, start)?;
    g.set_u32(new_at.wrapping_add(8), next)?;
    g.set_u32(new_at.wrapping_add(4), end)?;
    g.set_u16(at(0x16E), free)?;
    let start = fp::load_single(g, new_at)?;
    let mut word = g.u16(at(0x16C))?;
    let mut current = word as i16 as i32;
    let mut previous = 0xFFFF;
    if fp::load_single(g, entry(current))? < start {
        loop {
            previous = word;
            word = g.u16(entry(current).wrapping_add(8))?;
            current = word as i16 as i32;
            if current == -1 {
                break;
            }
            let start = fp::load_single(g, new_at)?;
            if !(fp::load_single(g, entry(current))? < start) {
                break;
            }
        }
    }
    let after = entry(previous as i16 as i32).wrapping_add(8);
    if current == -1 {
        g.set_u16(after, free)?;
        let result = fp::load_single(g, new_at)?;
        g.set_u16(new_at.wrapping_add(8), 0xFFFF)?;
        return Ok(result);
    }
    if previous == 0xFFFF {
        g.set_u16(at(0x16C), free)?;
        let result = fp::load_single(g, new_at)?;
        g.set_u16(new_at.wrapping_add(8), word)?;
        return Ok(result);
    }
    g.set_u16(new_at.wrapping_add(8), word)?;
    g.set_u16(after, free)?;
    fp::load_single(g, new_at)
}

/// `sub_828ECA08(sp+0x58, sp+0x70, sp+0x50)` with the grain length, target and window end in
/// f1..f3 (a leaf: the original keeps them, and its r6..r8 and f9, across it): the gap at `+0x58`
/// cut into candidate records at `+0x70`, counted in `+0x50`.
fn windows(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32, (length, target, end): (f64, f64, f64)) -> Result<u32> {
    (cpu.f[1], cpu.f[2], cpu.f[3]) = (length, target, end);
    let args = [sp.wrapping_add(0x58), sp.wrapping_add(0x70), sp.wrapping_add(0x50)].map(u64::from);
    call(cpu, g, game, CANDIDATES, 0x3A0, &args)?;
    g.u32(sp.wrapping_add(0x50))
}

// ------------------------------------------------------------------------------ sub_828EC6F0

/// `sub_828EC6F0(this, delta)`: the grain player's per-block plug-in (reached through the stub
/// `sub_828ECE98`), inside the system's lock (`[0x8307762C]`). When the position `+0xC` has drifted
/// past `±[+0x20]` from where the active slot (`+0x90`; 28-byte slots from `+0x58`) picked its grain,
/// nothing holds (`+0x24`) and the active slot plays: a playing other slot fades out
/// (`sub_828EC2F8`, release time `+0x18`) unless already releasing; else the active one does, the
/// other starts the next grain ([`start_next`]) and becomes active. Then each playing slot gets the
/// gain `+0` and pitch `+4` posted to its modules `+0xC` and `+4`, and its timer `+8` runs down by
/// `delta` (× pitch while sustaining): attack → sustain (`+0x14` long); sustain → release, then
/// unless held the other slot is stopped (`sub_828EBCB0`) and starts the next grain; release → stop.
pub(crate) fn tick_grain_player(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, delta: f64) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let at = |offset: u32| this.wrapping_add(offset);
    let slot_of = |index: u32| this.wrapping_add(index.wrapping_mul(0x1C)).wrapping_add(0x58);
    // `srawi ; addze ; slwi ; subf`: the C remainder of `index + 1` by 2.
    let other = |index: u32| (index.wrapping_add(1) as i32 % 2) as u32;
    let entry_r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, objects::ENTER, entry_r3, FRAME)?;
    let active = g.u32(at(0x90))?;
    let position = fp::load_single(g, at(0xC))?;
    let drift = fp::load_single(g, at(0x20))?;
    let current = slot_of(active);
    let moved = fp::sub_single(fp::load_single(g, current.wrapping_add(0x10))?, position);
    if (moved > drift || moved < fp::neg_double(drift)) && g.u8(at(0x24))? == 0 && g.u32(current.wrapping_add(4))? != 0 {
        let next = slot_of(other(active));
        if g.u32(next.wrapping_add(4))? != 0 {
            if g.u32(next.wrapping_add(0x14))? != 3 {
                fade_out(cpu, g, game, this, next)?;
            }
        } else {
            if g.u32(current.wrapping_add(0x14))? != 3 {
                fade_out(cpu, g, game, this, current)?;
            }
            start_next(cpu, g, game, this, next)?;
            let active = g.u32(at(0x90))?;
            g.set_u32(at(0x90), other(active))?;
        }
    }
    let zero = fp::load_single(g, ZERO)?;
    for index in 0..2 {
        let slot = slot_of(index);
        if g.u32(slot.wrapping_add(4))? == 0 {
            continue;
        }
        // r3 follows what the original leaves there: the leave hook below gets it.
        for (field, module_at) in [(0, 0xC), (4, 4)] {
            let modules = g.u32(slot)?;
            let value = fp::load_single(g, at(field))?;
            let module = g.u32(modules.wrapping_add(module_at))?;
            cpu.r[3] = objects::post(cpu, g, game, module, 0, value, FRAME)?;
        }
        let timer = slot.wrapping_add(8);
        let state = g.u32(slot.wrapping_add(0x14))?;
        let left = if state == 2 {
            fp::nmsub_single(delta, fp::load_single(g, at(4))?, fp::load_single(g, timer)?)
        } else {
            fp::sub_single(fp::load_single(g, timer)?, delta)
        };
        fp::store_single(g, timer, left)?;
        if !(fp::load_single(g, timer)? < zero) {
            continue;
        }
        match state {
            1 => {
                g.set_u32(slot.wrapping_add(0x14), 2)?;
                fp::store_single(g, timer, fp::load_single(g, at(0x14))?)?;
            }
            2 => {
                fade_out(cpu, g, game, this, slot)?;
                if g.u8(at(0x24))? == 0 {
                    let index = (index + 1) % 2;
                    let next = slot_of(index);
                    if g.u32(next.wrapping_add(4))? != 0 {
                        call(cpu, g, game, STOP_VOICE, FRAME, &[u64::from(next)])?;
                    }
                    start_next(cpu, g, game, this, next)?;
                    g.set_u32(at(0x90), index)?;
                }
            }
            3 if g.u32(slot.wrapping_add(4))? != 0 => {
                call(cpu, g, game, STOP_VOICE, FRAME, &[u64::from(slot)])?;
            }
            _ => {}
        }
    }
    let r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, objects::LEAVE, r3, FRAME)
}

/// `sub_828EC2F8(slot)` with the release time `[this+0x18]` in f1.
fn fade_out(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32) -> Result<()> {
    cpu.f[1] = fp::load_single(g, this.wrapping_add(0x18))?;
    call(cpu, g, game, FADE_OUT, 0xB0, &[u64::from(slot)]).map(drop)
}

/// The next grain in `slot`: `sub_828ECAB0(this)`, then `sub_828EC3F0(this, slot)` with its f1.
fn start_next(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32) -> Result<()> {
    call(cpu, g, game, PICK, 0xB0, &[u64::from(this)])?;
    // f1 is left as `sub_828ECAB0` returned it: `sub_828EC3F0` takes it as the start.
    call(cpu, g, game, START_VOICE, 0xB0, &[u64::from(this), u64::from(slot)]).map(drop)
}

// ------------------------------------------------------------------------------ sub_824E7980

/// `sub_824E7980(this)`: with the owner (`+0x1C`) on, the player's (`+0x20`) `+0xD0` × 3.6 against
/// `[+0x34, +0x38]`: below drops the block at `+0x24`, else a missing one is made (`sub_824B0520`
/// with the level × 1000, field `0x4D30A6CA_8C9E1ABC` of the cache's `+0x8C`, `+0x5C` and `+0x60`).
/// Above `+0x88` the grain player `+0x64` is bound once (`sub_828EC040` with the send target and
/// `+0x7C`), gets the parameters `+0x68..+0x7B` and starts its first grain in slot 0; at or below,
/// a bound one is stopped twice (`sub_828EBF90`). `+0x80` keeps which. Then the player's `+0xD4` ×
/// 3.6 against `[+0x3C, +0x40]` (`[+0x44, +0x48]` while the player's `+0x2A4` holds) does the same for
/// the block at `+0x28` (`sub_824B0388`, field `0xC1DC8556_BA66CDCD`, `+0x4C..+0x58`).
pub(crate) fn update_grain_layers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))? == 0 {
        return Ok(());
    }
    let player = g.u32(at(0x20))?;
    let low = fp::load_single(g, at(0x34))?;
    let raw = fp::load_single(g, player.wrapping_add(0xD0))?;
    let thousand = fp::load_single(g, THOUSAND)?;
    let scale = fp::load_single(g, SPEED_SCALE)?;
    let speed = fp::mul_single(raw, scale);
    let (one, zero) = (fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    let level_of = |speed: f64, low: f64, high: f64| {
        let t = unit(fp::div_single(fp::sub_single(speed, low), fp::sub_single(high, low)), zero, one);
        u64::from(fp::fctiwz_low_word(fp::mul_single(t, thousand)))
    };
    if speed < low {
        csis::drop_node(cpu, g, game, at(0x24), FRAME)?;
    } else if g.u32(at(0x24))? == 0 {
        let level = level_of(speed, low, fp::load_single(g, at(0x38))?);
        let block = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x30])?;
        let made = if block as u32 == 0 {
            0
        } else {
            let word = cache_word(g, game, 0x8C, 0x4D30_A6CA_8C9E_1ABC)?;
            let args = [block, level, u64::from(word), u64::from(g.u32(at(0x5C))?), u64::from(g.u32(at(0x60))?)];
            call(cpu, g, game, 0x824B_0520, FRAME, &args)?
        };
        g.set_u32(at(0x24), made as u32)?;
    }
    let bound = g.u8(at(0x80))?;
    if speed > fp::load_single(g, at(0x88))? {
        if bound == 0 {
            let target = g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0x2C))?)?;
            let (grains, layout) = (g.u32(at(0x64))?, g.u32(at(0x7C))?);
            call(cpu, g, game, 0x828E_C040, FRAME, &[u64::from(grains), u64::from(target), u64::from(layout)])?;
            let grains = g.u32(at(0x64))?;
            for i in 0..5 {
                let word = g.u32(at(0x68 + 4 * i))?;
                g.set_u32(grains.wrapping_add(0x10 + 4 * i), word)?;
            }
            let grains = g.u32(at(0x64))?;
            call(cpu, g, game, PICK, FRAME, &[u64::from(grains)])?;
            // f1 is left as `sub_828ECAB0` returned it: `sub_828EC3F0` takes it as the start.
            call(cpu, g, game, START_VOICE, FRAME, &[u64::from(grains), u64::from(grains.wrapping_add(0x58))])?;
            g.set_u8(at(0x80), 1)?;
        }
    } else if bound != 0 {
        for _ in 0..2 {
            let grains = g.u32(at(0x64))?;
            call(cpu, g, game, 0x828E_BF90, FRAME, &[u64::from(grains)])?;
        }
        g.set_u8(at(0x80), 0)?;
    }
    let player = g.u32(at(0x20))?;
    let held = g.u8(player.wrapping_add(0x2A4))? != 0;
    let (low, high) = if held { (at(0x44), at(0x48)) } else { (at(0x3C), at(0x40)) };
    let (low, high) = (fp::load_single(g, low)?, fp::load_single(g, high)?);
    let speed = fp::mul_single(fp::load_single(g, player.wrapping_add(0xD4))?, scale);
    if speed < low {
        return csis::drop_node(cpu, g, game, at(0x28), FRAME);
    }
    if g.u32(at(0x28))? != 0 {
        return Ok(());
    }
    let level = level_of(speed, low, high);
    let block = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x38])?;
    let made = if block as u32 == 0 {
        0
    } else {
        let word = cache_word(g, game, 0x8C, 0xC1DC_8556_BA66_CDCD)?;
        let mut args = [block, level, u64::from(word), 0, 0, 0, 0];
        for (i, offset) in [0x4C, 0x50, 0x54, 0x58].into_iter().enumerate() {
            args[3 + i] = u64::from(g.u32(at(offset))?);
        }
        call(cpu, g, game, 0x824B_0388, FRAME, &args)?
    };
    g.set_u32(at(0x28), made as u32)
}

// ------------------------------------------------------------------------------ sub_828EA4E0

/// `sub_828EA4E0(this, key)`: keep `key` at `+0x20`, then walk the emitter-status list at `+0x28`
/// (nodes `{next, prev, item}`): an item in state 0 (`+0xC`) is unlinked (`sub_828DD240`) and freed to
/// the current heap (virtual 0xC); any other is marked (`+0x18`) and, unless pending (`+0x1C`), its
/// bank slot `+0x14` released (`sub_828DCE68` with `[+8]`, `[+0x14]`) and set to state 2. With a key,
/// virtual 0x1C counts the emitters and each gets a fresh 32-byte item (heap `[0x83036220]`,
/// "EmitterStatus": virtual 0x20's doubleword at `+0`, virtual 0x24's word at `+8`, `+0x14` -1)
/// appended in a 12-byte node. Last `+0x40` is cleared and `+0x44` takes virtual 0x2C's f1.
pub(crate) fn rebuild_emitter_list(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, key: u64) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let list = at(0x28);
    let virtual_at = |g: &Guest, slot: u32| -> Result<u32> { g.u32(g.u32(this)?.wrapping_add(slot)) };
    let mut node = g.u32(list)?;
    g.set_u64(at(0x20), key)?;
    while node != list {
        let item = g.u32(node.wrapping_add(8))?;
        if g.u32(item.wrapping_add(0xC))? == 0 {
            g.set_u32(sp.wrapping_add(0x50), node)?;
            let args = [sp.wrapping_add(0x54), list, sp.wrapping_add(0x50)].map(u64::from);
            let out = call(cpu, g, game, 0x828D_D240, FRAME, &args)?;
            node = g.u32(out as u32)?;
            let base = heaps::records(cpu, g, game, FRAME)?;
            let heap = u64::from(base) + u64::from(g.u32(CURRENT_HEAP)?) * 0x6C + 0xC;
            let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
            call(cpu, g, game, free, FRAME, &[heap, u64::from(item), 0])?;
        } else {
            let pending = g.u32(item.wrapping_add(0x1C))?;
            g.set_u8(item.wrapping_add(0x18), 1)?;
            if pending == 0 {
                let args = [g.u32(at(8))?, g.u32(at(0x14))?, g.u32(item.wrapping_add(0x14))?, 1].map(u64::from);
                call(cpu, g, game, 0x828D_CE68, FRAME, &args)?;
                g.set_u32(item.wrapping_add(0xC), 2)?;
            }
            node = g.u32(node)?;
        }
    }
    let key = g.u64(at(0x20))?;
    if key != 0 {
        let target = virtual_at(g, 0x1C)?;
        let count = call(cpu, g, game, target, FRAME, &[u64::from(this), key])? as i32;
        for i in 0..count.max(0) as u64 {
            let heap = g.u32(VOICE_HEAP)?;
            let item = call(cpu, g, game, ALLOC_IN, FRAME, &[0x20, u64::from(heap), u64::from(EMITTER_STATUS), 1])? as u32;
            g.set_u64(item, 0)?;
            for (offset, word) in [(8, 0), (0xC, 0), (0x10, 0), (0x14, u32::MAX)] {
                g.set_u32(item.wrapping_add(offset), word)?;
            }
            g.set_u8(item.wrapping_add(0x18), 0)?;
            g.set_u32(item.wrapping_add(0x1C), 0)?;
            let target = virtual_at(g, 0x20)?;
            let value = call(cpu, g, game, target, FRAME, &[u64::from(this), g.u64(at(0x20))?, i])?;
            g.set_u64(item, value)?;
            let target = virtual_at(g, 0x24)?;
            let word = call(cpu, g, game, target, FRAME, &[u64::from(this), g.u64(at(0x20))?, i])?;
            g.set_u32(item.wrapping_add(8), word as u32)?;
            let node = call(cpu, g, game, ALLOC_IN, FRAME, &[0xC, 0xE, u64::from(ALLOC_TAG), 1])? as u32;
            // `addic.` tests the low word.
            if node.wrapping_add(8) != 0 {
                g.set_u32(node.wrapping_add(8), item)?;
            }
            g.set_u32(node, list)?;
            g.set_u32(node.wrapping_add(4), g.u32(list.wrapping_add(4))?)?;
            g.set_u32(g.u32(list.wrapping_add(4))?, node)?;
            let size = g.u32(list.wrapping_add(8))?;
            g.set_u32(list.wrapping_add(4), node)?;
            g.set_u32(list.wrapping_add(8), size.wrapping_add(1))?;
        }
    }
    let target = virtual_at(g, 0x2C)?;
    let key = g.u64(at(0x20))?;
    fp::store_single(g, at(0x40), fp::load_single(g, ZERO)?)?;
    call(cpu, g, game, target, FRAME, &[u64::from(this), key])?;
    fp::store_single(g, at(0x44), cpu.f[1])
}

// ------------------------------------------------------------------------------ sub_824BA630

/// `sub_824BA630(this)`: the surface voices. `+0x1A8` is cleared and the `+0xC` object hears (1,
/// 0x7FFF). With the owner (`+0x1C`) on, the splice group at `+0x38` is remade ([`remake_group`]).
/// The first of the player's (`+0x20`) four rows `+0x26C` flagged at `+0x1D0` that is not 0x8F, when
/// its collection's byte `+0x7C` is set ([`row_flagged`]), drives the collision levels
/// ([`queue_levels`]) and, with the owner on, the object hears (6, 0x7FFF). When the player's
/// `+0x301` or `+0x308` is set the sound at `+0x1F0` is remade ([`replace_sound`]). Last the highest
/// of the flagged rows' `+0x1C0` counts (1: 0x3E80, 2: 0x7FFF, else 0) is told as (2, level), after
/// `sub_824B8D48` when the root's `+0x234` collection flags it and the owner idles; with no flagged
/// row the object hears (2, 0).
pub(crate) fn tick_surface_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x120;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(0x1A8), 0)?;
    tell(cpu, g, game, this, 1, 0x7FFF, FRAME)?;
    let owner = g.u32(at(0x1C))?;
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    if g.u8(owner.wrapping_add(0x48))? != 0 {
        remake_group(cpu, g, game, this, sp, zero, one)?;
    }
    let player = g.u32(at(0x20))?;
    let mut row = 0x8F;
    for i in 0..4 {
        if g.u8(player.wrapping_add(0x1D0 + i))? != 0 {
            row = g.u32(player.wrapping_add(0x26C + 4 * i))?;
            if row != 0x8F {
                break;
            }
        }
    }
    let speed = fp::load_single(g, at(0x154))?;
    let range = cache_single(g, game, 0x18, 0x6D68_BC2D_1A23_C29A)?;
    let t = unit(fp::div_single(speed, range), zero, one);
    if (0..0x8F).contains(&(row as i32)) && row_flagged(cpu, g, game, row, sp)? {
        queue_levels(cpu, g, game, this, row, t, zero, sp)?;
        if g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))? != 0 {
            tell(cpu, g, game, this, 6, 0x7FFF, FRAME)?;
        }
    }
    let player = g.u32(at(0x20))?;
    if g.u8(player.wrapping_add(0x301))? != 0 || g.u8(player.wrapping_add(0x308))? != 0 {
        replace_sound(cpu, g, game, this)?;
    }
    let player = g.u32(at(0x20))?;
    let (mut most, mut flagged) = (0u32, 0);
    for i in 0..4 {
        if g.u8(player.wrapping_add(0x1D0 + i))? != 0 {
            let count = g.u32(player.wrapping_add(0x1C0 + 4 * i))?;
            flagged += 1;
            if count as i32 > most as i32 {
                most = count;
            }
        }
    }
    if flagged == 0 {
        return tell(cpu, g, game, this, 2, 0, FRAME);
    }
    let level = match most {
        1 => 0x3E80,
        2 => 0x7FFF,
        _ => 0,
    };
    let root = g.u32(ROOT)?;
    if g.u8(root.wrapping_add(0x234))? != 0 && root_flagged(cpu, g, game, root, sp)? && idle(g, g.u32(at(0x1C))?)? {
        call(cpu, g, game, 0x824B_8D48, FRAME, &[u64::from(this), 0, u64::from(most), 0])?;
    }
    tell(cpu, g, game, this, 2, level, FRAME)
}

/// The owner-on part of [`tick_surface_voices`]: the group at `+0x38` freed (`sub_824836B8`), a new
/// "Splice" group (`sub_82975700` with field `0x633FA94E_39C1AE8F` of the cache's `+0x18` and the send
/// target) kept there and started (`sub_82975A60`, parameters `0, 1, 0, [[+0x10]+0x3C], 1, 1` at the
/// frame's `+0x80`, its `+0x70` byte 0).
fn remake_group(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sp: u32, zero: f64, one: f64) -> Result<()> {
    const FRAME: u32 = 0x120;
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let old = g.u32(at(0x38))?;
    if old != 0 {
        call(cpu, g, game, 0x8248_36B8, FRAME, &[u64::from(old)])?;
        g.set_u32(at(0x38), 0)?;
    }
    let word = cache_word(g, game, 0x18, 0x633F_A94E_39C1_AE8F)?;
    let heap = g.u32(VOICE_HEAP)?;
    let block = call(cpu, g, game, ALLOC_FLAGGED, FRAME, &[0x5C, u64::from(heap), u64::from(SPLICE), 0])?;
    let group = if block as u32 == 0 {
        0
    } else {
        let target = g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0x2C))?)?;
        call(cpu, g, game, START_GROUP, FRAME, &[block, 0, u64::from(word), u64::from(target)])?
    };
    let source = g.u32(at(0x10))?;
    fp::store_single(g, local(0x84), one)?;
    g.set_u32(at(0x38), group as u32)?;
    fp::store_single(g, local(0x88), zero)?;
    fp::store_single(g, local(0x90), one)?;
    g.set_u8(local(0x70), 0)?;
    fp::store_single(g, local(0x94), one)?;
    fp::store_single(g, local(0x80), zero)?;
    let gain = fp::load_single(g, source.wrapping_add(0x3C))?;
    fp::store_single(g, local(0x8C), gain)?;
    call(cpu, g, game, START_VOICES, FRAME, &[group, u64::from(local(0x70)), u64::from(local(0x80))]).map(drop)
}

/// Whether row `row`'s collection (class `0xD40CB4C0_FFE45676`, key `[0x8302D6F0 + 16·row]`, bound to
/// a reference at the frame's `+0x80`) has its byte `+0x7C` set; the reference is released.
fn row_flagged(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, row: u32, sp: u32) -> Result<bool> {
    const FRAME: u32 = 0x120;
    let reference = sp.wrapping_add(0x80);
    let database = g.u32(DATABASE)?;
    for (offset, word) in [(4, NO_FIELD), (0, 0), (8, 0), (0xC, 0)] {
        g.set_u32(reference.wrapping_add(offset), word)?;
    }
    let key = g.u64(ROW_KEYS.wrapping_add(row << 4))?;
    let class = call(cpu, g, game, DB_GET_CLASS, FRAME, &[u64::from(database), 0xD40C_B4C0_FFE4_5676])?;
    let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, CLASS_COLLECTION, FRAME, &[class, key])? };
    call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(reference), collection])?;
    let data = g.u32(reference.wrapping_add(4))?;
    let bound = g.u32(reference)?;
    let flag = g.u8(data.wrapping_add(0x7C))?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
    }
    Ok(flag != 0)
}

/// The collision levels of [`tick_surface_voices`]: row `row` and field `0x85FDC8BF_696BCA5C` (of
/// the cache's `+0x18`) get `sub_82496C58` levels both ways (`[a, b, flag]` over `[0, field
/// 0x3462CBB1_6DCA696E]`, or, flag 1, from that field to field `0x590495E4_20B399E5` once `t` reaches
/// it; a row at 0x8F or above gets 0); with both nonzero, scaled by fields `0x31DEEF8F_A219950F` and
/// `0x0EC6EEF5_366FEA85`, they queue a collision (`sub_82486EF0`) with the player's vector `+0x90` at
/// the frame's `+0x80` and its stack bytes `+0x57` (owner idle), `+0x5F` and `+0x67` (0).
#[allow(clippy::too_many_arguments)]
fn queue_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, row: u32, t: f64, zero: f64, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x120;
    const LOW: u64 = 0x3462_CBB1_6DCA_696E;
    let other = cache_word(g, game, 0x18, 0x85FD_C8BF_696B_CA5C)?;
    let (mut flag, mut low, mut high) = (0, zero, cache_single(g, game, 0x18, LOW)?);
    if !(t < cache_single(g, game, 0x18, LOW)?) {
        flag = 1;
        low = cache_single(g, game, 0x18, LOW)?;
        high = cache_single(g, game, 0x18, 0x5904_95E4_20B3_99E5)?;
    }
    let mut levels = [0u64; 2];
    for (level, (a, b)) in levels.iter_mut().zip([(row, other), (other, row)]) {
        if (a as i32) < 0x8F {
            *level = level_word(cpu, g, game, [u64::from(a), u64::from(b), flag], (low, high, t), FRAME)?;
        }
    }
    if levels[0] as u32 == 0 || levels[1] as u32 == 0 {
        return Ok(());
    }
    let mut scaled = [0u32; 2];
    for (out, (level, key)) in scaled.iter_mut().zip(levels.into_iter().zip([0x31DE_EF8F_A219_950F, 0x0EC6_EEF5_366F_EA85])) {
        let scale = cache_single(g, game, 0x18, key)?;
        *out = fp::fctiwz_low_word(fp::mul_single(fp::frsp(fp::fcfid(i64::from(level as u32 as i32))), scale));
    }
    let idle = idle(g, g.u32(this.wrapping_add(0x1C))?)?;
    let player = g.u32(this.wrapping_add(0x20))?;
    let root = g.u32(ROOT)?;
    g.set_u8(sp.wrapping_add(0x57), u8::from(idle))?;
    g.set_u8(sp.wrapping_add(0x67), 0)?;
    g.set_u8(sp.wrapping_add(0x5F), 0)?;
    let vector = sp.wrapping_add(0x80);
    sfx4::copy_block(g, vector, player.wrapping_add(0x90))?;
    let args = [root, other, row, flag as u32, flag as u32, vector, scaled[0], scaled[1]].map(u64::from);
    call(cpu, g, game, QUEUE_COLLISION, FRAME, &args).map(drop)
}

/// The sound at `+0x1F0` destroyed (its virtual 0 with 1) and remade: `sub_82494D78` of the player's
/// `+0x294` (0 without `+0x266`) and `+0x154` against field `0x224B0656_2D9D5E0E` pick the bank word
/// (field `0xF262042E_AA295711` when nothing is found and `+0x154` is below, `0x3A2F1C78_8E21D92D`
/// when not below; with a find `0x1E864695_56ACD80A` / `0xBF22DD8B_C69DDE53`); the bus is field
/// `0x8B0E0307_99CBDD00` of the cache's `+0x8C` (8: the send target, else the manager's bus record,
/// configured first while the owner is on). A 16-byte "Unnamed" block from the current heap (its
/// virtual 8, the manager set up inline) is set up by `sub_82497F48(block, 0, word, bus)`.
fn replace_sound(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x120;
    let at = |offset: u32| this.wrapping_add(offset);
    let old = g.u32(at(0x1F0))?;
    if old != 0 {
        let target = g.u32(g.u32(old)?)?;
        call(cpu, g, game, target, FRAME, &[u64::from(old), 1])?;
        g.set_u32(at(0x1F0), 0)?;
    }
    let player = g.u32(at(0x20))?;
    let entry = if g.u8(player.wrapping_add(0x266))? != 0 { g.u32(player.wrapping_add(0x294))? } else { 0 };
    let found = call(cpu, g, game, 0x8249_4D78, FRAME, &[u64::from(entry)])? as u32;
    let mut word = cache_word(g, game, 0x18, 0xF262_042E_AA29_5711)?;
    let below = fp::load_single(g, at(0x154))? < cache_single(g, game, 0x18, 0x224B_0656_2D9D_5E0E)?;
    let key = match (found != 0, below) {
        (false, true) => None,
        (false, false) => Some(0x3A2F_1C78_8E21_D92D),
        (true, true) => Some(0x1E86_4695_56AC_D80A),
        (true, false) => Some(0xBF22_DD8B_C69D_DE53),
    };
    if let Some(key) = key {
        word = cache_word(g, game, 0x18, key)?;
    }
    let on = g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))?;
    let bus = cache_word(g, game, 0x8C, 0x8B0E_0307_99CB_DD00)?;
    let manager = g.u32(BUS_MANAGER)?;
    let target = if bus == 8 {
        g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0x2C))?)?
    } else {
        if on != 0 {
            call(cpu, g, game, 0x8249_16E8, FRAME, &[u64::from(manager), u64::from(bus)])?;
        }
        g.u32(g.u32(manager.wrapping_add(bus.wrapping_add(0x10F) << 2))?)?
    };
    let base = heaps::records(cpu, g, game, FRAME)?;
    let heap = u64::from(base) + u64::from(g.u32(CURRENT_HEAP)?) * 0x6C + 0xC;
    let alloc = g.u32(g.u32(heap as u32)?.wrapping_add(8))?;
    let block = call(cpu, g, game, alloc, FRAME, &[heap, 0x10, u64::from(UNNAMED), 1])?;
    let made = if block as u32 == 0 {
        0
    } else {
        call(cpu, g, game, 0x8249_7F48, FRAME, &[block, 0, u64::from(word), u64::from(target)])?
    };
    g.set_u32(at(0x1F0), made as u32)
}

/// Whether the root's collection (`[root+0x238]`, class `0x11A63187_8B239355`, counted reference at
/// the frame's `+0x80`) has the byte `sub_82484358` points at set; the collection is released.
fn root_flagged(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, root: u32, sp: u32) -> Result<bool> {
    const FRAME: u32 = 0x120;
    let database = g.u32(DATABASE)?;
    let key = g.u64(root.wrapping_add(0x238))?;
    let class = call(cpu, g, game, DB_GET_CLASS, FRAME, &[u64::from(database), 0x11A6_3187_8B23_9355])?;
    let collection = if class as u32 == 0 { 0 } else { call(cpu, g, game, CLASS_COLLECTION, FRAME, &[class, key])? };
    let reference = sp.wrapping_add(0x80);
    leaves::instance_ref(g, reference, collection as u32)?;
    let flag = call(cpu, g, game, 0x8248_4358, FRAME, &[u64::from(reference)])? as u32;
    let flag = g.u8(flag)? != 0;
    if collection as u32 != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[collection])?;
    }
    Ok(flag)
}
