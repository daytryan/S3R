//! The bank loader: requests wait on a list (`+0x2EE1C`), stream their bank file in, and are
//! placed into their 0x64-byte slot records (from `+0xC`, by the request's `[+0]*40 + [+4]`).

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const STATE: u32 = 0x2_EE4C;
const PENDING: u32 = 0x2_EE1C;
const PENDING_COUNT: u32 = 0x2_EE24;
const LOADED: u32 = 0x2_EE0C;
const STREAM: u32 = 0x2_EE50;
const HOLD: u32 = 0x3_0414;

/// The slot record a request names.
fn record(g: &Guest, this: u32, request: u32) -> Result<u32> {
    let (group, index) = (g.u32(request)?, g.u32(request.wrapping_add(4))?);
    Ok(this.wrapping_add(group.wrapping_mul(40).wrapping_add(index).wrapping_mul(0x64)).wrapping_add(0xC))
}

/// `sub_828DC3F8(this)`: one step of the bank loader. Idle (state 0) with a request waiting: a
/// slot still in use (`+0x60`) is freed first once it may be (kind 1: its id unused,
/// `sub_82B1DE78`; kind 2: its countdown `+0x5C` runs out), then the request's file is opened
/// (`sub_8298F430` by name, or `sub_8298F5B0` with a size) and the loader waits (state 1). Once the
/// stream is done (`sub_8298F930`) the request moves to the loaded list and its slot takes the
/// data (kind 2: placed by `sub_828DC660`) or is cleared (kind 3); state 0, or 2 while held.
pub(crate) fn step_loader(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    match g.u32(at(STATE))? as i32 {
        0 => {
            if g.u32(at(PENDING_COUNT))? == 0 {
                return Ok(());
            }
            let request = g.u32(g.u32(at(PENDING))?.wrapping_add(8))?;
            let slot = record(g, this, request)?;
            if g.u8(slot.wrapping_add(0x60))? != 0 {
                let free = match g.u32(slot.wrapping_add(4))? as i32 {
                    1 => {
                        let id = g.u32(slot.wrapping_add(0x54))?;
                        if call(cpu, g, game, 0x82B1_DE78, FRAME, &[u64::from(id)])? as u8 == 0 {
                            return Ok(());
                        }
                        true
                    }
                    2 => {
                        // `addic.`: cr0 from the low word, as the interpreter sets it.
                        let left = g.u32(slot.wrapping_add(0x5C))?;
                        g.set_u32(slot.wrapping_add(0x5C), left.wrapping_sub(1))?;
                        if left.wrapping_sub(1) as i32 > 0 {
                            return Ok(());
                        }
                        true
                    }
                    _ => false,
                };
                if free {
                    g.set_u32(slot.wrapping_add(0x54), 0)?;
                    g.set_u32(slot.wrapping_add(4), 3)?;
                    g.set_u8(slot.wrapping_add(0x60), 0)?;
                }
            }
            let file = u64::from(g.u32(at(0))?);
            let name = u64::from(request.wrapping_add(0xC));
            g.set_u32(at(STATE), 1)?;
            let sized = g.u32(request.wrapping_add(0x110))?;
            let stream = if sized == 0 {
                let (length, context) = (g.u32(request.wrapping_add(0x118))?, g.u32(at(4))?);
                call(cpu, g, game, 0x8298_F430, FRAME, &[file, name, u64::from(length), 0x10, 0, u64::from(context)])?
            } else {
                let extra = g.u32(request.wrapping_add(0x114))?;
                call(cpu, g, game, 0x8298_F5B0, FRAME, &[file, name, u64::from(sized), u64::from(extra)])?
            };
            g.set_u32(at(STREAM), stream as u32)
        }
        1 => {
            let stream = g.u32(at(STREAM))?;
            if call(cpu, g, game, 0x8298_F930, FRAME, &[u64::from(stream)])? as i32 == 0 {
                return Ok(());
            }
            let node = g.u32(at(PENDING))?;
            let request = g.u32(node.wrapping_add(8))?;
            g.set_u32(sp.wrapping_add(0x50), request)?;
            call(cpu, g, game, 0x828D_D2D0, FRAME, &[u64::from(at(PENDING)), u64::from(node)])?;
            call(cpu, g, game, 0x828E_B808, FRAME, &[u64::from(at(LOADED)), u64::from(sp.wrapping_add(0x50))])?;
            let request = g.u32(sp.wrapping_add(0x50))?;
            let slot = record(g, this, request)?;
            match g.u32(slot)? as i32 {
                2 => {
                    let stream = g.u32(at(STREAM))?;
                    call(cpu, g, game, 0x8298_FA10, FRAME, &[u64::from(stream), u64::from(sp.wrapping_add(0x50)), 0])?;
                    let data = g.u32(sp.wrapping_add(0x50))?;
                    g.set_u32(slot.wrapping_add(0x4C), data)?;
                    let size = g.u32(request.wrapping_add(0x114))?;
                    g.set_u32(slot.wrapping_add(0x50), size)?;
                    g.set_u32(slot, 1)?;
                    let kind = g.u32(request.wrapping_add(8))?;
                    g.set_u32(slot.wrapping_add(4), kind)?;
                    call(cpu, g, game, 0x82F4_DE20, FRAME, &[u64::from(slot.wrapping_add(0xC)), u64::from(request.wrapping_add(0xC)), 0x3F])?;
                    g.set_u8(slot.wrapping_add(0x4B), 0)?;
                    let place = g.u32(request.wrapping_add(0x10C))?;
                    call(cpu, g, game, 0x828D_C660, FRAME, &[u64::from(this), u64::from(slot), u64::from(place)])?;
                }
                3 => {
                    let stream = g.u32(at(STREAM))?;
                    call(cpu, g, game, 0x8298_FA10, FRAME, &[u64::from(stream), 0, 0])?;
                    for offset in [0, 8, 0x4C, 0x50] {
                        g.set_u32(slot.wrapping_add(offset), 0)?;
                    }
                    g.set_u8(slot.wrapping_add(0x58), 0)?;
                    g.set_u32(slot.wrapping_add(0x5C), 3)?;
                    g.set_u8(slot.wrapping_add(0xC), 0)?;
                }
                _ => {}
            }
            g.set_u32(at(STATE), 0)?;
            if g.u8(at(HOLD))? != 0 {
                g.set_u32(at(STATE), 2)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The release list (`+0x2EE2C`, `{next, prev, count}`) slots wait on before they are cleared.
const RELEASED: u32 = 0x2_EE2C;
const STOP_INSTANCE: u32 = 0x82B1_DCD0;
const ID_UNUSED: u32 = 0x82B1_DE78;
const ERASE_NODE: u32 = 0x828D_D2D0;
const PUSH_BACK: u32 = 0x828E_B808;
const LIST_ERASE: u32 = 0x828D_D240;

/// `sub_828DC290(this, name, group, index, kind, place)`: queue a bank load into slot record
/// `group*40 + index`. The record is marked loading (2, `+8` = 1, `+0x58` cleared; a kind-1 slot
/// in use stops its instance first) and the last loaded request is reused for it (group, index,
/// kind, `place` at `+0x10C`, the name copied to `+0xC`, `+0x110`/`+0x114` = 0, `+0x118` = 1), then
/// moved from the loaded list to the pending one.
pub(crate) fn queue_load(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, name: u32, group: u32, index: u32, kind: u32, place: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let base = this.wrapping_add(group.wrapping_mul(40).wrapping_add(index).wrapping_mul(0x64));
    let in_use = g.u8(base.wrapping_add(0x6C))?;
    g.set_u32(base.wrapping_add(0xC), 2)?;
    g.set_u32(base.wrapping_add(0x14), 1)?;
    g.set_u8(base.wrapping_add(0x64), 0)?;
    if in_use != 0 && g.u32(base.wrapping_add(0x10))? == 1 {
        let id = g.u32(base.wrapping_add(0x60))?;
        call(cpu, g, game, STOP_INSTANCE, FRAME, &[u64::from(id)])?;
    }
    let request = g.u32(g.u32(this.wrapping_add(LOADED + 4))?.wrapping_add(8))?;
    g.set_u32(request, group)?;
    g.set_u32(request.wrapping_add(4), index)?;
    g.set_u32(request.wrapping_add(8), kind)?;
    g.set_u32(sp.wrapping_add(0x50), request)?;
    g.set_u32(request.wrapping_add(0x10C), place)?;
    let mut k = 0u32;
    loop {
        let byte = g.u8(name.wrapping_add(k))?;
        g.set_u8(request.wrapping_add(0xC).wrapping_add(k), byte)?;
        k += 1;
        if byte == 0 {
            break;
        }
    }
    g.set_u32(request.wrapping_add(0x110), 0)?;
    g.set_u32(request.wrapping_add(0x114), 0)?;
    g.set_u32(request.wrapping_add(0x118), 1)?;
    let last = g.u32(this.wrapping_add(LOADED + 4))?;
    call(cpu, g, game, ERASE_NODE, FRAME, &[u64::from(this.wrapping_add(LOADED)), u64::from(last)])?;
    call(cpu, g, game, PUSH_BACK, FRAME, &[u64::from(this.wrapping_add(PENDING)), u64::from(sp.wrapping_add(0x50))]).map(drop)
}

/// `sub_828DC760(this, group, index, now)`: one user of slot record `group*40 + index` (`+8`) is
/// gone. At none left: a loading slot (2) becomes 3; a kind-1 slot (its instance stopped first) or
/// kind-2 slot with `now` set becomes 3 and goes on the release list; anything else is cleared,
/// its data (`+0x4C`) freed to the current heap unless `+0x58` says it is not ours.
pub(crate) fn release_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, group: u32, index: u32, now: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let slot = this.wrapping_add(group.wrapping_mul(40).wrapping_add(index).wrapping_mul(0x64)).wrapping_add(0xC);
    g.set_u32(sp.wrapping_add(0x50), slot)?;
    let users = g.u32(slot.wrapping_add(8))?;
    if users == 0 {
        return Ok(());
    }
    g.set_u32(slot.wrapping_add(8), users.wrapping_sub(1))?;
    // `addic.`: cr0 from the low word, as the interpreter sets it.
    if users.wrapping_sub(1) as i32 > 0 {
        return Ok(());
    }
    if g.u32(slot)? == 2 {
        return g.set_u32(slot, 3);
    }
    let kind = g.u32(slot.wrapping_add(4))?;
    if (kind == 1 || kind == 2) && now as u8 != 0 {
        g.set_u32(slot, 3)?;
        if kind == 1 {
            let id = g.u32(slot.wrapping_add(0x54))?;
            call(cpu, g, game, STOP_INSTANCE, FRAME, &[u64::from(id)])?;
        }
        call(cpu, g, game, PUSH_BACK, FRAME, &[u64::from(this.wrapping_add(RELEASED)), u64::from(sp.wrapping_add(0x50))])?;
        return Ok(());
    }
    if g.u8(slot.wrapping_add(0x58))? == 0 {
        let data = g.u32(slot.wrapping_add(0x4C))?;
        super::heaps::free_current(cpu, g, game, u64::from(data), FRAME)?;
    }
    for offset in [0, 8, 0x4C, 0x50] {
        g.set_u32(slot.wrapping_add(offset), 0)?;
    }
    g.set_u8(slot.wrapping_add(0x58), 0)?;
    g.set_u32(slot.wrapping_add(0x5C), 3)?;
    g.set_u8(slot.wrapping_add(0xC), 0)
}

/// The bank group entry of a player (`[+8]` the loader, `+0x14` its group): `{.., flags[] at +4,
/// count at +0xC}` at `loader + (group + 0x1B83)*0x1C`, and its first slot record of the upper set
/// (`loader + group*0xFA0 + 0x1F40C`).
fn group_entry(g: &Guest, this: u32) -> Result<(u32, u32)> {
    let (group, loader) = (g.u32(this.wrapping_add(0x14))?, g.u32(this.wrapping_add(8))?);
    let entry = group.wrapping_add(0x1B83).wrapping_mul(0x1C).wrapping_add(loader);
    Ok((entry, group.wrapping_mul(0xFA0).wrapping_add(loader).wrapping_add(0x1_F40C)))
}

/// `sub_828EB5F0(this)`: unload a player's bank group in two steps (`+0x1C`). Step 1, once none of
/// the entry's flags is set: stop the instance (`+0x54`) of each slot in use (`+0x60`) and go to
/// step 2. Step 2: each slot in use whose instance id is unused again (`sub_82B1DE78`) is cleared
/// (kind 3, not in use, no id); when all were, back to 0.
pub(crate) fn unload_group(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let state = this.wrapping_add(0x1C);
    let (entry, first) = group_entry(g, this)?;
    let count = |g: &Guest| -> Result<i32> { Ok(g.u32(entry.wrapping_add(0xC))? as i32) };
    match g.u32(state)? {
        1 => {
            let flags = count(g)?;
            for k in 0..flags.max(0) as u32 {
                if g.u8(entry.wrapping_add(4).wrapping_add(k))? != 0 {
                    return Ok(());
                }
            }
            let mut k = 0;
            while k < count(g)? {
                let slot = first.wrapping_add(k as u32 * 0x64);
                if g.u8(slot.wrapping_add(0x60))? != 0 {
                    let id = g.u32(slot.wrapping_add(0x54))?;
                    call(cpu, g, game, STOP_INSTANCE, FRAME, &[u64::from(id)])?;
                }
                k += 1;
            }
            g.set_u32(state, 2)
        }
        2 => {
            let mut all = true;
            let mut k = 0;
            while k < count(g)? {
                let slot = first.wrapping_add(k as u32 * 0x64);
                if g.u8(slot.wrapping_add(0x60))? != 0 {
                    let id = g.u32(slot.wrapping_add(0x54))?;
                    if call(cpu, g, game, ID_UNUSED, FRAME, &[u64::from(id)])? as u8 != 0 {
                        g.set_u32(slot.wrapping_add(4), 3)?;
                        g.set_u8(slot.wrapping_add(0x60), 0)?;
                        g.set_u32(slot.wrapping_add(0x54), 0)?;
                    } else {
                        all = false;
                    }
                }
                k += 1;
            }
            if all {
                g.set_u32(state, 0)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `sub_828EA708(this)`: walk the player's sound list (`+0x28`); each sound loading (`+0xC` = 2)
/// whose slot record of the upper set (`[+8] + (group*40 + [sound+0x14])*0x64 + 0x1F40C`) is idle
/// again is reset (`+0x14` = -1, `+0xC` = 0, `+0x3C` counted down) and, when it is to go
/// (`+0x18`), unlinked (`sub_828DD240`) and freed to the current heap.
pub(crate) fn drop_idle_sounds(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let list = this.wrapping_add(0x28);
    let mut node = g.u32(list)?;
    while node != list {
        let sound = g.u32(node.wrapping_add(8))?;
        if g.u32(sound.wrapping_add(0xC))? == 2 {
            let (group, loader) = (g.u32(this.wrapping_add(0x14))?, g.u32(this.wrapping_add(8))?);
            let index = g.u32(sound.wrapping_add(0x14))?;
            let record = group.wrapping_mul(40).wrapping_add(index).wrapping_mul(0x64).wrapping_add(loader);
            if g.u32(record.wrapping_add(0x1_F40C))? == 0 {
                g.set_u32(sound.wrapping_add(0x14), u32::MAX)?;
                g.set_u32(sound.wrapping_add(0xC), 0)?;
                let live = g.u32(this.wrapping_add(0x3C))?;
                g.set_u32(this.wrapping_add(0x3C), live.wrapping_sub(1))?;
                if g.u8(sound.wrapping_add(0x18))? != 0 {
                    g.set_u32(sp.wrapping_add(0x50), node)?;
                    let out = call(cpu, g, game, LIST_ERASE, FRAME, &[u64::from(sp.wrapping_add(0x54)), u64::from(list), u64::from(sp.wrapping_add(0x50))])?;
                    node = g.u32(out as u32)?;
                    super::heaps::free_current(cpu, g, game, u64::from(sound), FRAME)?;
                    continue;
                }
            }
        }
        node = g.u32(node)?;
    }
    Ok(())
}

/// `sub_828DC8A0(this)`: walk the release list (`+0x2EE2C`, when its count is not zero). A kind-1
/// slot whose instance id is unused again (`sub_82B1DE78`), or a kind-2 slot whose countdown
/// (`+0x5C`) runs out, is unlinked (`sub_828DD240`), its data (`+0x4C`) freed to the current heap
/// unless `+0x58` says it is not ours, and cleared (kind 3, countdown 3, no id).
pub(crate) fn drain_released(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let list = this.wrapping_add(RELEASED);
    if g.u32(list.wrapping_add(8))? == 0 {
        return Ok(());
    }
    let mut node = g.u32(list)?;
    while node != list {
        let slot = g.u32(node.wrapping_add(8))?;
        let out = match g.u32(slot.wrapping_add(4))? {
            1 => {
                let id = g.u32(slot.wrapping_add(0x54))?;
                if call(cpu, g, game, ID_UNUSED, FRAME, &[u64::from(id)])? as u8 == 0 {
                    node = g.u32(node)?;
                    continue;
                }
                0x54
            }
            2 => {
                let left = g.u32(slot.wrapping_add(0x5C))?;
                g.set_u32(slot.wrapping_add(0x5C), left.wrapping_sub(1))?;
                // `addic.`: cr0 from the low word, as the interpreter sets it.
                if left.wrapping_sub(1) as i32 > 0 {
                    node = g.u32(node)?;
                    continue;
                }
                0x58
            }
            _ => {
                node = g.u32(node)?;
                continue;
            }
        };
        g.set_u32(sp.wrapping_add(0x50), node)?;
        let it = call(cpu, g, game, LIST_ERASE, FRAME, &[u64::from(sp.wrapping_add(out)), u64::from(list), u64::from(sp.wrapping_add(0x50))])?;
        node = g.u32(it as u32)?;
        if g.u8(slot.wrapping_add(0x58))? == 0 {
            let data = g.u32(slot.wrapping_add(0x4C))?;
            super::heaps::free_current(cpu, g, game, u64::from(data), FRAME)?;
        }
        for offset in [0, 8, 0x4C, 0x50] {
            g.set_u32(slot.wrapping_add(offset), 0)?;
        }
        g.set_u8(slot.wrapping_add(0x58), 0)?;
        g.set_u32(slot.wrapping_add(0x5C), 3)?;
        g.set_u8(slot.wrapping_add(0xC), 0)?;
        g.set_u32(slot.wrapping_add(4), 3)?;
        g.set_u8(slot.wrapping_add(0x60), 0)?;
        g.set_u32(slot.wrapping_add(0x54), 0)?;
    }
    Ok(())
}

const QUEUE_LOAD: u32 = 0x828D_C290;
const RELEASE_SLOT: u32 = 0x828D_C760;
/// The names the upper slots were loaded under, 64 bytes each at `+ 64*(5*group + index)`.
const NAMES: u32 = 0x2_EE54;
/// Slot groups from 0x20 up mirror the lower ones for banks whose data is given, not streamed.
const UPPER: u32 = 0x20;

/// The slot record of `group*40 + index`.
pub(crate) fn slot(this: u32, group: u32, index: u32) -> u32 {
    this.wrapping_add(group.wrapping_mul(40).wrapping_add(index).wrapping_mul(0x64)).wrapping_add(0xC)
}

/// `strcmp(a, b) == 0`, walking `a` to its terminator.
fn same_name(g: &Guest, a: u32, b: u32) -> Result<bool> {
    let mut k = 0u32;
    loop {
        let byte = g.u8(a.wrapping_add(k))?;
        if byte != g.u8(b.wrapping_add(k))? {
            return Ok(false);
        }
        if byte == 0 {
            return Ok(true);
        }
        k += 1;
    }
}

/// The request [`queue_load`] just put last on the pending list takes the given `data` and
/// `stride` (`+0x110`/`+0x114`) and its slot is marked not ours (`+0x58`), so the data is never
/// freed. Returns the list node and the request.
fn take_given(g: &mut Guest, this: u32, slot: u32, data: u32, stride: u32) -> Result<(u32, u32)> {
    let node = g.u32(this.wrapping_add(PENDING + 4))?;
    let request = g.u32(node.wrapping_add(8))?;
    g.set_u32(request.wrapping_add(0x110), data)?;
    g.set_u32(request.wrapping_add(0x114), stride)?;
    g.set_u8(slot.wrapping_add(0x58), 1)?;
    Ok((node, request))
}

/// `sub_828DC380(this, name, data, stride, group, index)`: queue a kind-1 load of `name` into slot
/// `group*40 + index` ([`queue_load`], place 0) with its data given ([`take_given`]). Returns the
/// request.
pub(crate) fn queue_given(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, name: u32, data: u32, stride: u32, group: u32, index: u32) -> Result<u32> {
    const FRAME: u32 = 0x80;
    call(cpu, g, game, QUEUE_LOAD, FRAME, &[u64::from(this), u64::from(name), u64::from(group), u64::from(index), 1, 0])?;
    Ok(take_given(g, this, slot(this, group, index), data, stride)?.1)
}

/// `sub_828DCCF8(this, name, group, index, kind)`: bank `index` of `group`'s entry (at
/// `(group + 0x1B83)*0x1C`, its flag `+4 + index` set first) for the upper slot `group + 0x20`,
/// its data at `+0x14 + index × +0x10`. An upper slot in use (`+0x60`) under the same name just
/// takes the data as not ours: loaded (1), one user, `kind`. Otherwise its load is queued
/// ([`queue_load`], r7/r8 as given), the request takes the data ([`take_given`]) and the name is
/// kept. r3 is left as the original leaves it.
pub(crate) fn load_upper(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, name: u32, group: u32, index: u32, kind: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let entry = this.wrapping_add(group.wrapping_add(0x1B83).wrapping_mul(0x1C));
    g.set_u8(entry.wrapping_add(index).wrapping_add(4), 1)?;
    let stride = g.u32(entry.wrapping_add(0x10))?;
    let data = stride.wrapping_mul(index).wrapping_add(g.u32(entry.wrapping_add(0x14))?);
    let upper = slot(this, group.wrapping_add(UPPER), index);
    let kept = this.wrapping_add(group.wrapping_mul(5).wrapping_add(index).wrapping_mul(64)).wrapping_add(NAMES);
    if g.u8(upper.wrapping_add(0x60))? != 0 && same_name(g, kept, name)? {
        g.set_u8(upper.wrapping_add(0x58), 1)?;
        g.set_u32(upper.wrapping_add(0x4C), data)?;
        g.set_u32(upper, 1)?;
        g.set_u32(upper.wrapping_add(8), 1)?;
        g.set_u32(upper.wrapping_add(4), kind)?;
        cpu.r[3] = 0x1_F46C;
        return Ok(());
    }
    call(cpu, g, game, QUEUE_LOAD, FRAME, &[u64::from(this), u64::from(name), u64::from(group.wrapping_add(UPPER)), u64::from(index)])?;
    let (node, _) = take_given(g, this, upper, data, stride)?;
    let mut k = 0u32;
    loop {
        let byte = g.u8(name.wrapping_add(k))?;
        g.set_u8(kept.wrapping_add(k), byte)?;
        if byte == 0 {
            break;
        }
        k += 1;
    }
    cpu.r[3] = u64::from(node);
    Ok(())
}

/// `sub_828DCE68(this, group, index, now)`: when `group`'s entry flag `index` is set, release the
/// upper slot ([`release_slot`], `now` as given) and clear the flag once that slot is idle (0).
pub(crate) fn release_upper(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, group: u32, index: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let flag = this.wrapping_add(group.wrapping_add(0x1B83).wrapping_mul(0x1C)).wrapping_add(index).wrapping_add(4);
    if g.u8(flag)? == 0 {
        return Ok(());
    }
    call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(this), u64::from(group.wrapping_add(UPPER)), u64::from(index)])?;
    if g.u32(slot(this, group.wrapping_add(UPPER), index))? == 0 {
        g.set_u8(flag, 0)?;
    }
    Ok(())
}

const FIND_ENTRY: u32 = 0x828D_CB88;
const LOAD_UPPER: u32 = 0x828D_CCF8;

/// `sub_828EA290(this)`: while fewer than `+0x38` banks are loaded (`+0x3C`, signed), pick one of
/// the bank set's unloaded entries (list `+0x28`, entry `[node+8]`: key `+0`, weight `+8`, loaded
/// `+0xC`) at random by weight (`sub_82A8AF10` modulo the total; the running sum compared signed),
/// find it a free entry of group `+0x14` in the loader `+8` (`sub_828DCB88`), name it (virtual
/// 0x28 with the key) and load it into that upper slot ([`load_upper`], kind 1, place 0). The
/// entry is then loaded (`+0xC` 1, `+0x10` 0) at that index (`+0x14`) and the count goes up.
pub(crate) fn load_random_bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    if g.u32(at(0x3C))? as i32 >= g.u32(at(0x38))? as i32 {
        return Ok(());
    }
    let head = at(0x28);
    let weight = |g: &Guest, entry: u32| -> Result<u32> { Ok(if g.u32(entry.wrapping_add(0xC))? == 0 { g.u32(entry.wrapping_add(8))? } else { 0 }) };
    let mut total = 0u32;
    let mut node = g.u32(head)?;
    if node == head {
        return Ok(());
    }
    while node != head {
        total = total.wrapping_add(weight(g, g.u32(node.wrapping_add(8))?)?);
        node = g.u32(node)?;
    }
    if total == 0 {
        return Ok(());
    }
    let pick = (call(cpu, g, game, 0x82A8_AF10, FRAME, &[])? as u32) % total;
    let mut sum = 0u32;
    let mut node = g.u32(head)?;
    let entry = loop {
        if node == head {
            return Ok(());
        }
        let entry = g.u32(node.wrapping_add(8))?;
        sum = sum.wrapping_add(weight(g, entry)?);
        if sum as i32 > pick as i32 {
            break entry;
        }
        node = g.u32(node)?;
    };
    let (loader, group) = (g.u32(at(8))?, g.u32(at(0x14))?);
    let index = call(cpu, g, game, FIND_ENTRY, FRAME, &[u64::from(loader), u64::from(group), 0, 0])?;
    if index as i32 == -1 {
        return Ok(());
    }
    let name = g.u32(g.u32(this)?.wrapping_add(0x28))?;
    call(cpu, g, game, name, FRAME, &[u64::from(this), g.u64(entry)?, u64::from(sp.wrapping_add(0x50)), 0x40])?;
    let (loader, group) = (g.u32(at(8))?, g.u32(at(0x14))?);
    call(cpu, g, game, LOAD_UPPER, FRAME, &[u64::from(loader), u64::from(sp.wrapping_add(0x50)), u64::from(group), index, 1, 0])?;
    g.set_u32(entry.wrapping_add(0x14), index as u32)?;
    g.set_u32(entry.wrapping_add(0xC), 1)?;
    g.set_u32(entry.wrapping_add(0x10), 0)?;
    g.set_u32(at(0x3C), g.u32(at(0x3C))?.wrapping_add(1))
}

/// `sub_828EAD90(this, sound, level)`: a sound's volume status, kept in records on the list `+0x80`
/// (`{sound, state, index, .., level +0xC, live +0x10, .., key +0x18}`, 0x20 bytes, "VolumeStatus"
/// from the voice heap). Nothing for a sound without a key (`+0x30`). A listed record not done
/// (state 2) asks virtual 0x18 about its key; an unlisted sound gets its key (virtual 0x64) and asks
/// the same: not 1 lists a record with index -1; 1, in phase 3 (`+0x1C`), reuses the index of a
/// record with that key, or when virtual 0x34 allows and `+0xB8` is set names the key (virtual 0x28)
/// and loads it into a free entry ([`load_upper`], kind 1, place 0), and lists a record with that
/// index. A 1 outside phase 3 stops there; otherwise the record gets `level` and goes live. As the
/// original does, a sound left without an index stamps the last record the first scan looked at.
pub(crate) fn volume_status(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sound_reg: u64, level: f64) -> Result<()> {
    const FRAME: u32 = 0xF0;
    const ALLOC: u32 = 0x828A_AE90;
    const VOICE_HEAP: u32 = 0x8303_6220;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let virtual_at = |g: &Guest, slot: u32| -> Result<u32> { g.u32(g.u32(this)?.wrapping_add(slot)) };
    let sound = sound_reg as u32;
    if g.u64(sound.wrapping_add(0x30))? == 0 {
        return Ok(());
    }
    let head = at(0x80);
    let mut last = 0u32;
    let mut listed = false;
    let mut node = g.u32(head)?;
    while node != head {
        last = g.u32(node.wrapping_add(8))?;
        if g.u32(last)? == sound {
            listed = true;
            break;
        }
        node = g.u32(node)?;
    }
    let mut record = last;
    if listed {
        if g.u32(last.wrapping_add(4))? as i32 == 2 {
            return Ok(());
        }
        let ask = virtual_at(g, 0x18)?;
        if call(cpu, g, game, ask, FRAME, &[u64::from(this), g.u64(last.wrapping_add(0x18))?])? as i32 == 1 && g.u32(at(0x1C))? as i32 != 3 {
            return Ok(());
        }
    } else {
        let key_of = virtual_at(g, 0x64)?;
        let key = call(cpu, g, game, key_of, FRAME, &[u64::from(this), sound_reg])?;
        let ask = virtual_at(g, 0x18)?;
        let new_record = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, index: u32, tag: u64| -> Result<u32> {
            let made = call(cpu, g, game, ALLOC, FRAME, &[0x20, u64::from(g.u32(VOICE_HEAP)?), tag, 1])? as u32;
            g.set_u32(sp.wrapping_add(0x50), made)?;
            g.set_u32(made, sound)?;
            g.set_u32(made.wrapping_add(4), 1)?;
            g.set_u32(made.wrapping_add(8), index)?;
            g.set_u32(made.wrapping_add(0x14), 0)?;
            g.set_u64(made.wrapping_add(0x18), key)?;
            call(cpu, g, game, PUSH_BACK, FRAME, &[u64::from(head), u64::from(sp.wrapping_add(0x50))])?;
            g.u32(sp.wrapping_add(0x50))
        };
        if call(cpu, g, game, ask, FRAME, &[u64::from(this), key])? as i32 != 1 {
            record = new_record(cpu, g, game, u32::MAX, 0x8217_4358)?;
        } else {
            if g.u32(at(0x1C))? as i32 != 3 {
                return Ok(());
            }
            let mut index = u64::MAX;
            let mut keyed = false;
            let mut node = g.u32(head)?;
            while node != head {
                let other = g.u32(node.wrapping_add(8))?;
                if g.u64(other.wrapping_add(0x18))? == key {
                    index = u64::from(g.u32(other.wrapping_add(8))?);
                    keyed = true;
                    break;
                }
                node = g.u32(node)?;
            }
            if !keyed && call(cpu, g, game, virtual_at(g, 0x34)?, FRAME, &[u64::from(this), key])? as u8 != 0 && g.u8(at(0xB8))? != 0 {
                let name = sp.wrapping_add(0x60);
                call(cpu, g, game, virtual_at(g, 0x28)?, FRAME, &[u64::from(this), key, u64::from(name), 0x40])?;
                let (loader, group) = (g.u32(at(8))?, g.u32(at(0x14))?);
                index = call(cpu, g, game, FIND_ENTRY, FRAME, &[u64::from(loader), u64::from(group), 1, u64::from(name)])?;
                if index as i32 != -1 {
                    call(cpu, g, game, LOAD_UPPER, FRAME, &[u64::from(loader), u64::from(name), u64::from(group), index, 1, 0])?;
                }
            }
            if index as i32 != -1 {
                record = new_record(cpu, g, game, index as u32, 0x8217_4348)?;
            }
        }
    }
    if record != 0 {
        g.set_u8(record.wrapping_add(0x10), 1)?;
        crate::fp::store_single(g, record.wrapping_add(0xC), level)?;
    }
    Ok(())
}

/// `sub_828EAA30(sys, record, pos)`: an emitter record's zone test for the position `pos` (a
/// 16-byte vector), its weight handed to [`volume_status`] (`sub_828EAD90`) in `f1`. A record whose
/// mask `+4` shares no bit with the system's `+0x18` is skipped. Equal extents (`+0x14`, `+0x18`,
/// `+0x1C`) make a sphere around `+8..+0x10`: inside below the first extent, reach distance/extent.
/// Otherwise the ellipsoid in the box facing `+0x24..+0x2C`, turned about y: reach
/// √((along/ex)² + (dy/ey)² + (across/ez)²), an extent not above 0 dropping its axis, inside below
/// 1. The vector steps are the original's (`vmsum3fp`, the `vrsqrtefp` estimate refined twice, a
/// zero length kept 0 by `vsel`), through its frame. With an inner fraction `+0x20` above 0 the
/// weight is 0 inside it (or when it is not below 1), else `k·reach + (1 − k)`, `k = 1/(1 − inner)`;
/// otherwise the reach. `f1` is left as the original leaves it.
pub(crate) fn zone_weight(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sys_reg: u64, record_reg: u64, pos: u32) -> Result<()> {
    use crate::fp::{add_single, div_single, fmadd_single, load_single, mul_single, store_single, sub_single};
    use crate::vmx;
    use core::arch::x86_64::*;
    const FRAME: u32 = 0xB0;
    const ZERO: u32 = 0x8216_5A10;
    const ONE: u32 = 0x8231_A844;
    const VOLUME_STATUS: u32 = 0x828E_AD90;
    let (sys, record) = (sys_reg as u32, record_reg as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let field = |offset: u32| record.wrapping_add(offset);
    let mask = g.u32(field(4))?;
    if mask != 0 && g.u32(sys.wrapping_add(0x18))? & mask == 0 {
        return Ok(());
    }
    let (ex, ey) = (load_single(g, field(0x14))?, load_single(g, field(0x18))?);
    let zero = load_single(g, ZERO)?;
    cpu.f[1] = zero;
    let one = load_single(g, ONE)?;
    // `vpermwi128` words [1, 2, 0, 3] in the interpreter's layout (element 0 the top word).
    let yzx = |v: __m128| -> __m128 {
        let x: u128 = unsafe { std::mem::transmute(v) };
        let e = |i: u32| u128::from((x >> (32 * (3 - i))) as u32);
        unsafe { std::mem::transmute((e(1) << 96) | (e(2) << 64) | (e(0) << 32) | e(3)) }
    };
    let length = |s: __m128| unsafe { super::sfx3::length(s) };
    let copy = |g: &mut Guest, from: u32, to: u32| -> Result<()> { store_single(g, to, load_single(g, from)?) };
    let reach = if ex == ey && ey == load_single(g, field(0x1C))? {
        for k in 0..3 {
            copy(g, field(8 + 4 * k), local(0x60 + 4 * k))?;
        }
        g.set_u32(local(0x6C), 0)?;
        unsafe {
            let away = vmx::vsubfp(vmx::lvx128_ps(g, pos)?, vmx::lvx128_ps(g, local(0x60))?);
            vmx::stvx128_ps(g, local(0x80), length(vmx::vmsum3fp(away, away)))?;
        }
        let distance = load_single(g, local(0x80))?;
        if !(distance < ex) {
            return Ok(());
        }
        div_single(distance, ex)
    } else {
        store_single(g, local(0x60), zero)?;
        store_single(g, local(0x64), one)?;
        store_single(g, local(0x68), zero)?;
        g.set_u32(local(0x6C), 0)?;
        copy(g, field(0x28), local(0x74))?;
        copy(g, field(0x24), local(0x70))?;
        copy(g, field(0x2C), local(0x78))?;
        g.set_u32(local(0x7C), 0)?;
        for k in 0..3 {
            copy(g, field(8 + 4 * k), local(0x80 + 4 * k))?;
        }
        g.set_u32(local(0x8C), 0)?;
        unsafe {
            let (up, forward) = (vmx::lvx128_ps(g, local(0x60))?, vmx::lvx128_ps(g, local(0x70))?);
            let forward_yzx = yzx(forward);
            let away = vmx::vsubfp(vmx::lvx128_ps(g, pos)?, vmx::lvx128_ps(g, local(0x80))?);
            let side = yzx(vmx::vnmsubfp(yzx(up), forward, vmx::vmulfp(up, forward_yzx)));
            vmx::stvx128_ps(g, local(0x80), vmx::vmsum3fp(forward, away))?;
            let side = vmx::vmulfp(side, super::sfx3::rsqrt(vmx::vmsum3fp(side, side)));
            let lift = yzx(vmx::vnmsubfp(forward_yzx, side, vmx::vmulfp(forward, yzx(side))));
            vmx::stvx128_ps(g, local(0x60), vmx::vmsum3fp(side, away))?;
            let lift = vmx::vmulfp(lift, super::sfx3::rsqrt(vmx::vmsum3fp(lift, lift)));
            vmx::stvx128_ps(g, local(0x70), vmx::vmsum3fp(lift, away))?;
        }
        // (offset/extent)², the extent read again as the original does.
        let term = |g: &Guest, extent: f64, at: u32, offset: u32| -> Result<f64> {
            if !(extent > zero) {
                return Ok(zero);
            }
            let (extent, offset) = (load_single(g, field(at))?, load_single(g, local(offset))?);
            Ok(div_single(mul_single(offset, offset), mul_single(extent, extent)))
        };
        let along = term(g, ex, 0x14, 0x80)?;
        let rise = term(g, ey, 0x18, 0x70)?;
        let across = term(g, load_single(g, field(0x1C))?, 0x1C, 0x60)?;
        store_single(g, local(0x50), add_single(add_single(across, rise), along))?;
        let sum = g.u32(local(0x50))?;
        unsafe {
            vmx::stvx128_ps(g, local(0x80), length(_mm_castsi128_ps(_mm_set1_epi32(sum as i32))))?;
        }
        let reach = load_single(g, local(0x80))?;
        cpu.f[1] = reach;
        if !(reach < one) {
            return Ok(());
        }
        reach
    };
    let inner = load_single(g, field(0x20))?;
    cpu.f[1] = if !(inner > zero) {
        reach
    } else if reach < inner || !(inner < one) {
        zero
    } else {
        let k = div_single(one, sub_single(one, inner));
        fmadd_single(k, reach, sub_single(one, k))
    };
    call(cpu, g, game, VOLUME_STATUS, FRAME, &[sys_reg, record_reg]).map(drop)
}
