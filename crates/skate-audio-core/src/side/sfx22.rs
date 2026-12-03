//! Round 22 (file 22): the code the final review found reachable but unported: the front-end sound
//! entry, and the functions ported code calls on branches the earlier tests never took (the music
//! world's state records and selectors, the speech queue's helpers, the EA PATH allocator and its
//! warnings). Every `bl` and `bctrl` goes through [`call`] with the registers the callee reads, and
//! stores are made in the originals' order.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// The sound root (`[0x830CFDC4]`, TheAudioSystem).
const SOUND_ROOT: u32 = 0x830C_FDC4;
/// `sub_82B69978`: Attrib's Collection::Release (hosted).
const RELEASE: u32 = 0x82B6_9978;
/// The 0.0 single the originals load with `lis -0x7dea ; lfs 0x5a10`.
const ZERO_SINGLE: u32 = 0x8216_5A10;

/// `sub_825DFAF0(id, flag)`, GlobalFEPlaySound: the FE sound collection `id` (class
/// 0x5831CB95F3E90598) bound into the frame's `+0x50` (`sub_82489A20`); with one, when its record's
/// (`+0x54`) count `+8`, the word at `sub_82489A88` or the word at `sub_82489AE0` is nonzero, the
/// sound root's virtual `+0x2C` (root, id, flag) plays it; the collection is released
/// (`sub_82B69978`). Nothing happens without one.
pub(crate) fn global_fe_play_sound(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (id, flag) = (cpu.r[3], cpu.r[4]);
    let binding = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    call(cpu, g, game, 0x8248_9A20, FRAME, &[u64::from(binding), id])?;
    let collection = g.u32(binding)?;
    if collection == 0 {
        return Ok(());
    }
    let count = g.u32(g.u32(binding + 4)?.wrapping_add(8))?;
    let at = call(cpu, g, game, 0x8248_9A88, FRAME, &[u64::from(binding)])? as u32;
    let second = g.u32(at)?;
    let at = call(cpu, g, game, 0x8248_9AE0, FRAME, &[u64::from(binding)])? as u32;
    let third = g.u32(at)?;
    if count != 0 || second != 0 || third != 0 {
        let root = g.u32(SOUND_ROOT)?;
        let method = g.u32(g.u32(root)?.wrapping_add(0x2C))?;
        call(cpu, g, game, method, FRAME, &[u64::from(root), id, flag])?;
    }
    call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)]).map(drop)
}

/// `sub_824831A8(this, kind)`: a music world state record of `kind`. The four doublewords from `+8`
/// become -1 and the kind goes to `+0`; kinds 3 to 10 then lay their fields out over `+8`: 3 the
/// words {1, 0}; 4 words `+0x18`/`+0x1C` 0, byte `+0x20` 0, `+0x14` 0, doubleword `+8` 0, `+0x10` -1;
/// 5 `+0xC` 0, `+8` 4, byte `+0x10` 0; 6 `+0xC` -1, byte `+0x14` 0, `+8` 0xF, `+0x18` 0, single
/// `+0x10` 0.0; 7 `+8` 0 and byte `+0xC` 0; 8 `+0x14` 0, doubleword `+8` 0, `+0x10` -1; 9 and 10
/// byte `+0x18` 0, `+0x14` 0, doubleword `+8` 0, `+0x10` -1. Any other kind keeps just the -1s.
pub(crate) fn music_state_record(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (this, kind) = (cpu.r[3] as u32, cpu.r[4]);
    for offset in [8u32, 0x10, 0x18, 0x20] {
        g.set_u64(this.wrapping_add(offset), u64::MAX)?;
    }
    g.set_u32(this, kind as u32)?;
    let at = |offset: u32| this.wrapping_add(8 + offset);
    let case = kind.wrapping_sub(3);
    if case as u32 > 7 {
        return Ok(());
    }
    match case as u32 {
        0 => {
            g.set_u32(at(0), 1)?;
            g.set_u32(at(4), 0)?;
        }
        1 => {
            g.set_u32(at(0x10), 0)?;
            g.set_u32(at(0x14), 0)?;
            g.set_u8(at(0x18), 0)?;
            g.set_u32(at(0xC), 0)?;
            g.set_u64(at(0), 0)?;
            g.set_u32(at(8), u32::MAX)?;
        }
        2 => {
            g.set_u32(at(4), 0)?;
            g.set_u32(at(0), 4)?;
            g.set_u8(at(8), 0)?;
        }
        3 => {
            g.set_u32(at(4), u32::MAX)?;
            g.set_u8(at(0xC), 0)?;
            g.set_u32(at(0), 0xF)?;
            g.set_u32(at(0x10), 0)?;
            g.set_u32(at(8), g.u32(ZERO_SINGLE)?)?;
        }
        4 => {
            g.set_u32(at(0), 0)?;
            g.set_u8(at(4), 0)?;
        }
        5 => {
            g.set_u32(at(0xC), 0)?;
            g.set_u64(at(0), 0)?;
            g.set_u32(at(8), u32::MAX)?;
        }
        _ => {
            g.set_u8(at(0x10), 0)?;
            g.set_u32(at(0xC), 0)?;
            g.set_u64(at(0), 0)?;
            g.set_u32(at(8), u32::MAX)?;
        }
    }
    Ok(())
}

/// `sub_8249A270(world)`: the music world's current value: with the state table's (`[+0x424]`) kind
/// `+4` above 4, 0; kind 3 reads the word at field 0xF41187C8E3599333 (`sub_82483088`), any other the
/// word at field 0xE7CC11BB107155EC (`sub_824830E0`), both of the binding `+0x420` at the index
/// `+0x4A4` (0 when it is negative).
pub(crate) fn music_world_value(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let world = cpu.r[3] as u32;
    let index = g.u32(world.wrapping_add(0x4A4))?;
    let index = if index as i32 >= 0 { index } else { 0 };
    let kind = g.u32(g.u32(world.wrapping_add(0x424))?.wrapping_add(4))?;
    cpu.r[3] = 0;
    if kind > 4 {
        return Ok(());
    }
    let field = if kind == 3 { 0x8248_3088 } else { 0x8248_30E0 };
    let at = call(cpu, g, game, field, FRAME, &[u64::from(world.wrapping_add(0x420)), u64::from(index)])? as u32;
    cpu.r[3] = u64::from(g.u32(at)?);
    Ok(())
}

/// `sub_8249FB70(world)`, the music event of kind 11: nothing unless the world's virtual 0x14
/// returns a set low byte and `+0x4B4` is 4. A 24-byte record is built at the frame's `+0x60`
/// (byte `+0x70` cleared first; the world's three doublewords from `+0x450` copied in while its state
/// `+0x448` is 9): the key 0x23DE04CAE39D003C at `+0x60`, -1 at `+0x68`, and at `+0x6C` the word `+4`
/// of the record its collection (class 0xE93ABF17955A5264, `sub_82483020` into `+0x50`, released
/// after) points at. Unless both `+0x470` and the state are 9, the world's virtual 0x50 (world, key,
/// 1) runs and its answer replaces the -1. When both are 9 and the world's `+0x478`/`+0x480`/`+0x484`
/// already hold the key and those two words, nothing changes; otherwise the state record is made
/// kind 9 (`sub_824831A8(+0x448, 9)`), byte `+0x3FC` cleared and the record copied to `+0x450`.
pub(crate) fn music_event_kind_11(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    const KEY: u64 = 0x23DE_04CA_E39D_003C;
    let world_raw = cpu.r[3];
    let world = world_raw as u32;
    let at = |offset: u32| world.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let method = g.u32(g.u32(world)?.wrapping_add(0x14))?;
    if call(cpu, g, game, method, FRAME, &[world_raw])? as u8 == 0 || g.u32(at(0x4B4))? != 4 {
        return Ok(());
    }
    g.set_u8(sp + 0x70, 0)?;
    let copied = g.u32(at(0x448))? == 9;
    if copied {
        for k in 0..3 {
            let value = g.u64(at(0x450 + 8 * k))?;
            g.set_u64(sp + 0x60 + 8 * k, value)?;
        }
    }
    let mut answer = u32::MAX;
    g.set_u32(sp + 0x68, answer)?;
    g.set_u64(sp + 0x60, KEY)?;
    call(cpu, g, game, 0x8248_3020, FRAME, &[u64::from(sp + 0x50), KEY])?;
    let collection = g.u32(sp + 0x50)?;
    let word = g.u32(g.u32(sp + 0x54)?.wrapping_add(4))?;
    g.set_u32(sp + 0x6C, word)?;
    if collection != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(collection)])?;
    }
    let both_nine = |g: &Guest| -> Result<bool> { Ok(g.u32(at(0x470))? == 9 && g.u32(at(0x448))? == 9) };
    if !both_nine(g)? {
        let method = g.u32(g.u32(world)?.wrapping_add(0x50))?;
        answer = call(cpu, g, game, method, FRAME, &[world_raw, KEY, 1])? as u32;
        g.set_u32(sp + 0x68, answer)?;
    }
    if both_nine(g)?
        && g.u64(at(0x478))? == KEY
        && g.u32(at(0x480))? == answer
        && g.u32(at(0x484))? == word
    {
        return Ok(());
    }
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(at(0x448)), 9])?;
    g.set_u8(at(0x3FC), 0)?;
    for k in 0..3 {
        let value = g.u64(sp + 0x60 + 8 * k)?;
        g.set_u64(at(0x450 + 8 * k), value)?;
    }
    if !copied {
        // The frame's `+0x71..+0x78` were never written: whatever the stack held.
        crate::shadow::undefined(g, at(0x461), 7);
    }
    Ok(())
}

/// `sub_82499468(world, mode, value)`: the music world's front-end state `value` (from the FE audio
/// settings, mode 2). Nothing unless the world's virtual 0x14 returns a set low byte, nor in state
/// (`+0x4B4`) 2. Mode 3 sets byte `+0x680`; mode 2 with value 1 and that byte set, when the
/// `[0x8306707C]` word `+0xD4` is 2 and the state is not 7, stops (virtual 0x38), puts 2 in `+0x448`
/// and `+0x470` and 7 in the state, and requests the piece `sub_825E46B0([sub_824AD2F0() + 0x100])`
/// (`sub_8249C558(world, 1, it, 0)`); the byte is cleared either way. Then, unless `value` is 0 or
/// already `+0x404`: leaving 1 runs `sub_8249A398(world, +0x4B8)`; otherwise state `+0x448` 2, or
/// leaving 5, 6 or 10 for anything but 5 and 6, fades out (virtual 0x10 with 4). Value 1 fades out
/// and settles the pending request `+0x4B8` (see the code); 2 sets the request to 2 and either
/// restarts the title piece (state 7) or plays key 0xDE63C26DA486B5C0; 3 and 4 play key
/// 0xE7CC11BB107155EC; 5 and 6 fade with 3, 10 with 5. The value then goes to `+0x404`.
pub(crate) fn music_world_mode(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (world_raw, mode, value_raw) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let world = world_raw as u32;
    let value = value_raw as u32;
    let at = |offset: u32| world.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let vcall = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, args: &[u64]| -> Result<u64> {
        let function = g.u32(g.u32(world)?.wrapping_add(slot))?;
        call(cpu, g, game, function, FRAME, args)
    };
    if vcall(cpu, g, game, 0x14, &[world_raw])? as u8 == 0 {
        return Ok(());
    }
    let state = g.u32(at(0x4B4))?;
    if state == 2 {
        return Ok(());
    }
    if mode as u32 == 3 {
        g.set_u8(at(0x680), 1)?;
    } else if mode as u32 == 2 && value == 1 && g.u8(at(0x680))? != 0 {
        if g.u32(g.u32(0x8306_707C)?.wrapping_add(0xD4))? == 2 && state != 7 {
            vcall(cpu, g, game, 0x38, &[world_raw])?;
            g.set_u32(at(0x448), 2)?;
            g.set_u32(at(0x470), 2)?;
            g.set_u32(at(0x4B4), 7)?;
            let holder = call(cpu, g, game, 0x824A_D2F0, FRAME, &[])? as u32;
            let source = g.u32(holder.wrapping_add(0x100))?;
            let piece = call(cpu, g, game, 0x825E_46B0, FRAME, &[u64::from(source)])?;
            call(cpu, g, game, 0x8249_C558, FRAME, &[world_raw, 1, piece, 0])?;
        }
        g.set_u8(at(0x680), 0)?;
    }
    let old = g.u32(at(0x404))?;
    if old == value || value == 0 {
        return Ok(());
    }
    if value != 1 {
        let quiet = value as i32 > 4 && value as i32 <= 6;
        if old == 1 {
            call(cpu, g, game, 0x8249_A398, FRAME, &[world_raw, u64::from(at(0x4B8))])?;
        } else if g.u32(at(0x448))? == 2 || (matches!(old, 5 | 6 | 0xA) && !quiet) {
            vcall(cpu, g, game, 0x10, &[world_raw, 4])?;
        }
    }
    // The shared tail: play `key` unless the world is not ready or in state 2 or 7, then (unless it is
    // in 7 twice over with `+0x478` the value) state 7 with the record {value, byte 0} at `+0x450`.
    let play = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, key: u64| -> Result<()> {
        if vcall(cpu, g, game, 0x14, &[world_raw])? as u8 == 0 || matches!(g.u32(at(0x4B4))?, 2 | 7) {
            return g.set_u32(at(0x404), value);
        }
        g.set_u8(sp + 0x54, 0)?;
        vcall(cpu, g, game, 0x54, &[world_raw, key, 0])?;
        vcall(cpu, g, game, 0x50, &[world_raw, 0, 1])?;
        let current = call(cpu, g, game, 0x8249_A270, FRAME, &[world_raw])? as u32;
        let mode = g.u32(at(0x470))?;
        g.set_u32(at(0x568), 0)?;
        g.set_u32(sp + 0x50, current)?;
        if mode == 7 && g.u32(at(0x448))? == 7 && g.u32(at(0x478))? == current {
            return g.set_u32(at(0x404), value);
        }
        call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(at(0x448)), 7])?;
        let record = g.u64(sp + 0x50)?;
        g.set_u8(at(0x3FC), 0)?;
        g.set_u32(at(0x404), value)?;
        g.set_u64(at(0x450), record)?;
        // The frame's `+0x55..+0x58` are never written: whatever the stack held.
        crate::shadow::undefined(g, at(0x455), 3);
        Ok(())
    };
    match value {
        1 => {
            vcall(cpu, g, game, 0x10, &[world_raw, 4])?;
            let request = at(0x4B8);
            let pending = g.u32(request)?;
            let two = if pending == 1 || pending == 2 || pending == g.u32(at(0x448))? {
                g.u32(at(0x470))? == 2 || pending == 2
            } else if pending == 9 && g.u32(g.u32(SOUND_ROOT)?.wrapping_add(0x418))? != 3 {
                call(cpu, g, game, 0x8249_CE90, FRAME, &[world_raw, 0, 5, 0, 0])?;
                false
            } else {
                call(cpu, g, game, 0x8249_A580, FRAME, &[world_raw, u64::from(request)])? as u8 == 0
                    && g.u32(request)? == 6
            };
            if two {
                vcall(cpu, g, game, 0x10, &[world_raw, 2])?;
            }
            g.set_u32(at(0x404), value)
        }
        2 => {
            let state = g.u32(at(0x4B4))?;
            g.set_u32(at(0x4B8), 2)?;
            if state != 7 {
                return play(cpu, g, game, 0xDE63_C26D_A486_B5C0);
            }
            vcall(cpu, g, game, 0x38, &[world_raw])?;
            g.set_u8(at(0x1E4), 1)?;
            let holder = call(cpu, g, game, 0x824A_D2F0, FRAME, &[])?;
            let piece = call(cpu, g, game, 0x825E_4660, FRAME, &[holder])?;
            call(cpu, g, game, 0x8249_C558, FRAME, &[world_raw, 1, piece, 0])?;
            g.set_u32(at(0x404), value)
        }
        3 | 4 => {
            if g.u32(at(0x404))? == 5 && g.u32(at(0x4B8))? == 7 && matches!(g.u32(at(0x470))?, 4 | 5) {
                g.set_u32(at(0x4B8), 2)?;
            }
            play(cpu, g, game, 0xE7CC_11BB_1071_55EC)
        }
        5 | 6 | 10 => {
            vcall(cpu, g, game, 0x10, &[world_raw, if value == 10 { 5 } else { 3 }])?;
            g.set_u32(at(0x404), value)
        }
        _ => g.set_u32(at(0x404), value),
    }
}

// ---------------------------------------------------------------- EA PATH (the music engine)

/// PATH's lock: a critical section made on first use (`[0x830842E8]`), its depth at `+0x20`.
const PATH_LOCK: u32 = 0x8308_42E8;
/// The name of each API call holding the lock, by depth (`0x83084258 + 4 * (depth - 1)`).
const PATH_NAMES: u32 = 0x8308_4258;
/// The handle the last lookup picked, and the deadline kept with the outermost lock.
const PATH_CURRENT: u32 = 0x8308_4220;
const PATH_DEADLINE: u32 = 0x8308_4254;

/// The unlock `sub_82956C18` is, also inlined at the end of the API calls (`bl` there, a tail `b`
/// in the function): the depth's name slot cleared, at depth 1 also the current handle and the
/// deadline, the depth lowered and the section left (`sub_82F9CB54`).
fn path_unlock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<()> {
    let lock = g.u32(PATH_LOCK)?;
    if lock == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let depth = g.u32(lock.wrapping_add(0x20))?;
    g.set_u32(PATH_NAMES.wrapping_add(depth.wrapping_mul(4)).wrapping_sub(4), 0)?;
    if depth as i32 == 1 {
        g.set_u32(PATH_CURRENT, 0)?;
        g.set_u32(PATH_DEADLINE, 0)?;
    }
    let depth = g.u32(lock.wrapping_add(0x20))?.wrapping_sub(1);
    g.set_u32(lock.wrapping_add(0x20), depth)?;
    call(cpu, g, game, 0x82F9_CB54, frame, &[u64::from(lock)]).map(drop)
}

/// `sub_82956C18()`: PATH's unlock (see [`path_unlock`]).
pub(crate) fn path_unlock_entry(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    path_unlock(cpu, g, game, 0)
}

/// `sub_82956AF8(name, timeout)`: PATH's lock. The section is made on first use from PATH's
/// allocator (`[0x8308423C]`, 0x28 bytes, `sub_82A40300(it, 1)`); without an allocator PATH's fatal
/// report runs (`sub_82955C50`, "PATHI_memalloc - Alloc failed, no allocator.", pathinit.cpp line
/// 398) and the lock stays 0. The wait ends at the tick (`sub_82EE02B0`) plus `timeout` when that is
/// between 1 and 9999 (else `timeout` itself is the deadline); a deadline of 0 fails at once while
/// the section is held. Entered (`sub_82A40368`), `name` goes on the name stack and at depth 1 the
/// tick plus 10000 is kept. Returns 1 entered, else 0.
pub(crate) fn path_lock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (name, mut timeout) = (cpu.r[3] as u32, cpu.r[4]);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    if g.u32(PATH_LOCK)? == 0 {
        let allocator = g.u32(0x8308_423C)?;
        if allocator != 0 {
            let made = call(cpu, g, game, allocator, FRAME, &[0x28])? as u32;
            if made != 0 {
                call(cpu, g, game, 0x82A4_0300, FRAME, &[u64::from(made), 1])?;
                g.set_u32(PATH_LOCK, made)?;
            } else {
                g.set_u32(PATH_LOCK, 0)?;
            }
        } else {
            g.set_u32(0x8308_42DC, 0x18E)?;
            g.set_u32(0x8308_42D8, 0x8216_AE88)?;
            call(cpu, g, game, 0x8295_5C50, FRAME, &[0xFFFF_FFFF_8216_AED4])?;
            g.set_u32(PATH_LOCK, 0)?;
        }
    }
    let tick = call(cpu, g, game, 0x82EE_02B0, FRAME, &[])?;
    let later = tick.wrapping_add(0x2710);
    if timeout as u32 as i32 != 0 && (timeout as u32 as i32) < 0x2710 {
        timeout = later.wrapping_add(timeout);
    }
    let lock = g.u32(PATH_LOCK)?;
    g.set_u32(sp + 0x60, timeout as u32)?;
    if timeout as u32 as i32 == 0 && g.u32(lock.wrapping_add(0x20))? as i32 > 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let entered = call(cpu, g, game, 0x82A4_0368, FRAME, &[u64::from(lock), u64::from(sp + 0x60)])?;
    let ok = u64::from((entered as u32) >> 31 ^ 1);
    if ok as i32 > 0 {
        let lock = g.u32(PATH_LOCK)?;
        let depth = g.u32(lock.wrapping_add(0x20))?;
        g.set_u32(PATH_NAMES.wrapping_add(depth.wrapping_mul(4)).wrapping_sub(4), name)?;
        if depth as i32 == 1 {
            g.set_u32(PATH_DEADLINE, later as u32)?;
        }
    }
    cpu.r[3] = ok;
    Ok(())
}

/// `sub_82958980(index, mask)`: PATH handle `index` (0..3, the table at 0x83084210) when it is live
/// (`+0x18`) and its flags `+0x14` pass `mask`: any of the mask's top four bits must be set in them,
/// and the flags masked must keep one of bits 24..27. It becomes the current handle
/// (`[0x83084220]`); returns its flags, else 0.
pub(crate) fn path_handle(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (index, mask) = (cpu.r[3] as u32, cpu.r[4] as u32);
    cpu.r[3] = 0;
    if index as i32 >= 4 || (index as i32) < 0 {
        return Ok(());
    }
    let handle = g.u32(0x8308_4210 + 4 * index)?;
    if handle == 0 || g.u32(handle.wrapping_add(0x18))? == 0 {
        return Ok(());
    }
    let top = mask & 0xF000_0000;
    if top != 0 && g.u32(handle.wrapping_add(0x14))? & top == 0 {
        return Ok(());
    }
    if g.u32(handle.wrapping_add(0x14))? & mask & 0x0F00_0000 == 0 {
        return Ok(());
    }
    cpu.r[3] = u64::from(g.u32(handle.wrapping_add(0x14))?);
    g.set_u32(PATH_CURRENT, handle)
}

/// `sub_8295AC50(player, id)`: the player's 16 twenty-byte slots from `+0x14`: the one holding `id`
/// with half `+4` 0xFFFF, else the first empty one (word 0), else 0.
pub(crate) fn path_find_slot(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (player, id) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let mut free = 0u32;
    for i in 0..16u32 {
        let slot = player.wrapping_add(0x14 + 0x14 * i);
        let word = g.u32(slot)?;
        if word == id && g.u16(slot + 4)? == 0xFFFF {
            cpu.r[3] = u64::from(slot);
            return Ok(());
        }
        if word == 0 && free == 0 {
            free = slot;
        }
    }
    cpu.r[3] = u64::from(free);
    Ok(())
}

/// `sub_82959E98(mask)`, PATH_setvolume's reset: under PATH's lock (else -18), every live handle
/// passing `mask` (`sub_82958980`) has the players in its 24 slots from `+0x40` whose bit (1, 2, 4..)
/// is in `mask` set to volume 0x7F (byte `+1`); a player with a voice (`+0x220`) and no slot 1 in
/// use (`sub_8295AC50`) has the voice's virtual 0x38 told the new volume. Returns 0 when a player
/// was set, else -8.
pub(crate) fn path_full_volume(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let mask = cpu.r[3];
    if call(cpu, g, game, 0x8295_6AF8, FRAME, &[0xFFFF_FFFF_8216_C1EC, 0x7FFF_FFFF])? as u32 == 0 {
        cpu.r[3] = (-0x12i64) as u64;
        return Ok(());
    }
    let mut result = (-8i64) as u64;
    for index in 0..4u64 {
        if call(cpu, g, game, 0x8295_8980, FRAME, &[index, mask])? as u32 == 0 {
            continue;
        }
        let mut bit = 1u32;
        for offset in (0x40u32..0xA0).step_by(4) {
            let player = g.u32(g.u32(PATH_CURRENT)?.wrapping_add(offset))?;
            if player != 0 && bit & mask as u32 != 0 {
                let voice = g.u32(player.wrapping_add(0x220))?;
                g.set_u8(player.wrapping_add(1), 0x7F)?;
                if voice != 0 {
                    let slot = call(cpu, g, game, 0x8295_AC50, FRAME, &[u64::from(player), 1])? as u32;
                    if slot == 0 || g.u32(slot)? == 0 {
                        let volume = ((g.u32(player)? << 8) as i32 >> 24) as i64 as u64;
                        let method = g.u32(g.u32(voice)?.wrapping_add(0x38))?;
                        call(cpu, g, game, method, FRAME, &[u64::from(voice), volume])?;
                    }
                }
                result = 0;
            }
            bit = bit.rotate_left(1);
        }
    }
    path_unlock(cpu, g, game, FRAME)?;
    cpu.r[3] = result;
    Ok(())
}

/// `sub_825E4660()`: the music world (`[0x830CFDE4]`, made by `sub_82528410` when missing) piece in
/// state 7 (`+0x470`): its `+0x478`, else 0.
pub(crate) fn title_piece(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    const WORLD: u32 = 0x830C_FDE4;
    if g.u32(WORLD)? == 0 {
        call(cpu, g, game, 0x8252_8410, FRAME, &[])?;
    }
    let world = g.u32(WORLD)?;
    cpu.r[3] = if g.u32(world.wrapping_add(0x470))? == 7 { u64::from(g.u32(world.wrapping_add(0x478))?) } else { 0 };
    Ok(())
}

/// `sub_825E46B0(played)`: a random title piece not played yet. `played` is a 100-byte flag table;
/// the playlist is the `[0x8306707C]` words from `+0xF8` (count `+0x288`). With none unplayed (or no
/// count) the table is cleared and every entry counts. The random draw (`sub_82A8AF10`) modulo that
/// count picks the n-th unplayed entry (index 0 when the table runs out first), its index goes to
/// `+0xD0` and its key to `played + 0x64`; the first playlist slot holding that key is marked
/// played. Returns the key. A zero count traps (`twi`), as the original does.
pub(crate) fn pick_title_piece(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    const SETTINGS: u32 = 0x8306_707C;
    let played = cpu.r[3] as u32;
    let settings = g.u32(SETTINGS)?;
    let list = settings.wrapping_add(0xF8);
    let count = g.u32(settings.wrapping_add(0x288))?;
    let mut unplayed = 0u32;
    if count as i32 > 0 {
        for i in 0..count {
            if g.u8(played.wrapping_add(i))? == 0 {
                unplayed = unplayed.wrapping_add(1);
            }
        }
    }
    if count as i32 <= 0 || unplayed == 0 {
        for i in 0..100u32 {
            g.set_u8(played.wrapping_add(i), 0)?;
        }
        unplayed = count;
    }
    let draw = call(cpu, g, game, 0x82A8_AF10, FRAME, &[])? as u32;
    if unplayed == 0 {
        return Err(crate::Error::new(0x825E_4738, "trap: the title playlist is empty (divwu by 0)"));
    }
    let target = (draw % unplayed).wrapping_add(1);
    let (mut seen, mut index) = (0u32, 0u32);
    for i in 0..100u32 {
        if g.u8(played.wrapping_add(i))? == 0 {
            seen = seen.wrapping_add(1);
            if seen == target {
                index = i;
                break;
            }
        }
    }
    g.set_u32(settings.wrapping_add(0xD0), index)?;
    let now = g.u32(SETTINGS)?;
    let slots = now.wrapping_add(0xF8);
    let count = g.u32(now.wrapping_add(0x288))?;
    let key = g.u32(list.wrapping_add(4 * index))?;
    if count as i32 > 0 {
        for j in 0..count {
            if g.u32(slots.wrapping_add(4 * j))? == key {
                g.set_u8(played.wrapping_add(j), 1)?;
                break;
            }
        }
    }
    g.set_u32(played.wrapping_add(0x64), key)?;
    cpu.r[3] = u64::from(g.u32(list.wrapping_add(4 * index))?);
    Ok(())
}

/// `sub_8249A580(world, request)`: settle the pending request (its kind at `+0`) into the world.
/// Kind 2 is refused; 6 only when its `+0xC` is set or the world is in 6 (`+0x470`) with `+0x47C` 0;
/// 4, 5, 6, 8, 9 and 10 only in `+0x4B4` 4; 7 only in `+0x4B4` 7; 3 and anything outside 2..=10
/// always. Accepted: the state record becomes the kind (`sub_824831A8(+0x448, kind)`), takes the
/// request's 40 bytes, `+0x470` becomes that kind too, byte `+0x3FC` is cleared, and a kind 4 that
/// was not the state before gets the empty record {0, -1, 0, 0} at `+0x450`. Returns 1, or 0.
pub(crate) fn settle_music_request(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (world, request) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let at = |offset: u32| world.wrapping_add(offset);
    let kind = g.u32(request)?;
    let ready = |g: &Guest, state: u32| -> Result<bool> { Ok(g.u32(at(0x4B4))? == state) };
    let accept = match kind.wrapping_sub(2) {
        0 => false,
        1 => true,
        4 => {
            if g.u32(request.wrapping_add(0xC))? == 0
                && (g.u32(at(0x470))? != 6 || g.u32(at(0x47C))? != 0)
            {
                false
            } else {
                ready(g, 4)?
            }
        }
        5 => ready(g, 7)?,
        2 | 3 | 6 | 7 | 8 => ready(g, 4)?,
        _ => true,
    };
    if !accept {
        cpu.r[3] = 0;
        return Ok(());
    }
    let fresh = kind == 4 && g.u32(at(0x448))? != 4;
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(at(0x448)), u64::from(kind)])?;
    for k in 0..5 {
        let value = g.u64(request.wrapping_add(8 * k))?;
        g.set_u64(at(0x448 + 8 * k), value)?;
    }
    let kind = g.u32(at(0x448))?;
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(at(0x470)), u64::from(kind)])?;
    g.set_u8(at(0x3FC), 0)?;
    if fresh {
        g.set_u64(at(0x450), 0)?;
        g.set_u32(at(0x460), 0)?;
        g.set_u32(at(0x458), u32::MAX)?;
        g.set_u32(at(0x464), 0)?;
    }
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_8249A398(world, out)`: the world's current request (the 40 bytes from `+0x470`) into `out`,
/// then by its kind the piece fields from `+0x478` are kept in the kind's own save slot and given
/// back to `out + 8`: kind 4 four doublewords (`+0x4E0`), 5 three words (`+0x508`), 6 five words
/// (`+0x514`), 7 two words (`+0x500`), 8 two doublewords (`+0x528`), 9 three (`+0x538`), 10 three
/// (`+0x550`, the second stored first). Other kinds stop after the copy.
pub(crate) fn save_music_request(cpu: &mut Cpu, g: &mut Guest, _game: &mut Game) -> Result<()> {
    let (world, out) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let at = |offset: u32| world.wrapping_add(offset);
    for k in 0..5 {
        let value = g.u64(at(0x470 + 8 * k))?;
        g.set_u64(out.wrapping_add(8 * k), value)?;
    }
    let kind = g.u32(out)?;
    let out = |offset: u32| out.wrapping_add(offset);
    // Doubleword kinds: the save slot, the doublewords, and the order they are stored in.
    let doublewords = |g: &mut Guest, slot: u32, order: &[u32]| -> Result<()> {
        let values: Vec<u64> = order.iter().map(|&k| g.u64(at(0x478 + 8 * k))).collect::<Result<_>>()?;
        for (&k, &value) in order.iter().zip(&values) {
            g.set_u64(at(slot + 8 * k), value)?;
        }
        let first = values[order.iter().position(|&k| k == 0).unwrap_or(0)];
        g.set_u64(out(8), first)?;
        for k in 1..order.len() as u32 {
            let value = g.u64(at(slot + 8 * k))?;
            g.set_u64(out(8 + 8 * k), value)?;
        }
        Ok(())
    };
    let words = |g: &mut Guest, slot: u32, n: u32| -> Result<()> {
        let values: Vec<u32> = (0..n).map(|k| g.u32(at(0x478 + 4 * k))).collect::<Result<_>>()?;
        for (k, &value) in values.iter().enumerate() {
            g.set_u32(at(slot + 4 * k as u32), value)?;
        }
        g.set_u32(out(8), values[0])?;
        for k in 1..n {
            let value = g.u32(at(slot + 4 * k))?;
            g.set_u32(out(8 + 4 * k), value)?;
        }
        Ok(())
    };
    match kind {
        4 => doublewords(g, 0x4E0, &[0, 1, 2, 3]),
        5 => words(g, 0x508, 3),
        6 => {
            for k in 0..5 {
                let value = g.u32(at(0x478 + 4 * k))?;
                g.set_u32(at(0x514 + 4 * k), value)?;
            }
            for k in 0..5 {
                let value = g.u32(at(0x514 + 4 * k))?;
                g.set_u32(out(8 + 4 * k), value)?;
            }
            Ok(())
        }
        7 => words(g, 0x500, 2),
        8 => doublewords(g, 0x528, &[0, 1]),
        9 => doublewords(g, 0x538, &[0, 1, 2]),
        10 => doublewords(g, 0x550, &[1, 0, 2]),
        _ => Ok(()),
    }
}

/// `sub_8249CE90(world, key, kind, extra, flag)`: a music play request, state 4. Nothing unless the
/// world's virtual 0x14 returns a set low byte, `+0x470` is not 5 and `+0x4B4` is 4. The 32-byte
/// record at the frame's `+0x50` starts as {0, -1, 0, 0, .., byte 0} (the world's four doublewords
/// from `+0x450` while its state `+0x448` is 4); a kind other than 5 resets the word `+0x58` to -1
/// when `flag` is 0 and stores itself at `+0x5C`; a nonzero key goes to `+0x50`, a nonzero `extra`
/// to `+0x60`, and `flag` to `+0x64`. Unless both `+0x470` and the state are 4, a negative word with
/// a key becomes the world's virtual 0x50 (world, key, 1). When both are 4 and `+0x478..+0x490`
/// already match, nothing changes; otherwise the state record becomes kind 4, byte `+0x3FC` is
/// cleared and the record goes to `+0x450`.
pub(crate) fn music_play_request_4(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let (world_raw, key_in, kind, extra, flag) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]);
    let world = world_raw as u32;
    let at = |offset: u32| world.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let method = g.u32(g.u32(world)?.wrapping_add(0x14))?;
    if call(cpu, g, game, method, FRAME, &[world_raw])? as u8 == 0 {
        return Ok(());
    }
    let mode = g.u32(at(0x470))?;
    if mode == 5 || g.u32(at(0x4B4))? != 4 {
        return Ok(());
    }
    let state = g.u32(at(0x448))?;
    let (mut key, mut word) = (0u64, u64::MAX);
    g.set_u8(sp + 0x68, 0)?;
    g.set_u32(sp + 0x58, u32::MAX)?;
    g.set_u64(sp + 0x50, 0)?;
    g.set_u32(sp + 0x5C, 0)?;
    g.set_u32(sp + 0x60, 0)?;
    let copied = state == 4;
    if copied {
        for k in 0..4 {
            let value = g.u64(at(0x450 + 8 * k))?;
            g.set_u64(sp + 0x50 + 8 * k, value)?;
        }
        word = u64::from(g.u32(sp + 0x58)?);
        key = g.u64(sp + 0x50)?;
    }
    if kind as u32 != 5 {
        if flag as u32 == 0 {
            word = u64::MAX;
            g.set_u32(sp + 0x58, u32::MAX)?;
        }
        g.set_u32(sp + 0x5C, kind as u32)?;
    }
    if key_in != 0 {
        key = key_in;
        g.set_u64(sp + 0x50, key_in)?;
    }
    if extra as u32 != 0 {
        g.set_u32(sp + 0x60, extra as u32)?;
    }
    g.set_u32(sp + 0x64, flag as u32)?;
    if !(mode == 4 && state == 4) && (word as i32) < 0 && key != 0 {
        let method = g.u32(g.u32(world)?.wrapping_add(0x50))?;
        word = call(cpu, g, game, method, FRAME, &[world_raw, key, 1])?;
        g.set_u32(sp + 0x58, word as u32)?;
    }
    if g.u32(at(0x470))? == 4
        && g.u32(at(0x448))? == 4
        && g.u64(at(0x478))? == key
        && g.u32(at(0x480))? == word as u32
        && g.u32(at(0x484))? == g.u32(sp + 0x5C)?
        && g.u32(at(0x488))? == g.u32(sp + 0x60)?
        && g.u32(at(0x48C))? == flag as u32
    {
        return Ok(());
    }
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(at(0x448)), 4])?;
    g.set_u8(at(0x3FC), 0)?;
    for k in 0..4 {
        let value = g.u64(sp + 0x50 + 8 * k)?;
        g.set_u64(at(0x450 + 8 * k), value)?;
    }
    if !copied {
        // The frame's `+0x69..+0x70` were never written: whatever the stack held.
        crate::shadow::undefined(g, at(0x469), 7);
    }
    Ok(())
}

/// `sub_8249F5A8(world, key, kind)`: a music play request, state 8. Nothing unless the world's
/// virtual 0x14 (key and kind still in r4/r5) returns a set low byte and `+0x4B4` is 4. The 16-byte
/// record at the frame's `+0x50` starts as {0, -1} (the world's two doublewords from `+0x450` while
/// its state `+0x448` is 8); a kind other than 2 puts -1 back in its word `+0x58`, the kind goes to
/// `+0x5C` and a nonzero `key` to `+0x50`. Unless both `+0x470` and the state are 8, a negative word
/// with a nonzero key is replaced by the world's virtual 0x50 (world, key, 1). When both are 8 and
/// `+0x478`/`+0x480`/`+0x484` already hold key, word and kind, nothing changes; otherwise the state
/// record becomes kind 8 (`sub_824831A8`), byte `+0x3FC` is cleared and the record goes to `+0x450`.
pub(crate) fn music_play_request(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (world_raw, key_in, kind) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    let world = world_raw as u32;
    let at = |offset: u32| world.wrapping_add(offset);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let method = g.u32(g.u32(world)?.wrapping_add(0x14))?;
    if call(cpu, g, game, method, FRAME, &[world_raw])? as u8 == 0 || g.u32(at(0x4B4))? != 4 {
        return Ok(());
    }
    let state = g.u32(at(0x448))?;
    let (mut key, mut word) = (0u64, u64::MAX);
    g.set_u64(sp + 0x50, 0)?;
    g.set_u32(sp + 0x58, u32::MAX)?;
    if state == 8 {
        let (first, second) = (g.u64(at(0x450))?, g.u64(at(0x458))?);
        g.set_u64(sp + 0x50, first)?;
        g.set_u64(sp + 0x58, second)?;
        word = u64::from(g.u32(sp + 0x58)?);
        key = g.u64(sp + 0x50)?;
    }
    if kind as u32 != 2 {
        word = u64::MAX;
        g.set_u32(sp + 0x58, u32::MAX)?;
    }
    g.set_u32(sp + 0x5C, kind as u32)?;
    if key_in != 0 {
        key = key_in;
        g.set_u64(sp + 0x50, key_in)?;
    }
    let both_eight = |g: &Guest| -> Result<bool> { Ok(g.u32(at(0x470))? == 8 && g.u32(at(0x448))? == 8) };
    if !(g.u32(at(0x470))? == 8 && state == 8) && (word as i32) < 0 && key != 0 {
        let method = g.u32(g.u32(world)?.wrapping_add(0x50))?;
        word = call(cpu, g, game, method, FRAME, &[world_raw, key, 1])?;
        g.set_u32(sp + 0x58, word as u32)?;
    }
    if both_eight(g)?
        && g.u64(at(0x478))? == key
        && g.u32(at(0x480))? == word as u32
        && g.u32(at(0x484))? == kind as u32
    {
        return Ok(());
    }
    call(cpu, g, game, 0x8248_31A8, FRAME, &[u64::from(at(0x448)), 8])?;
    g.set_u8(at(0x3FC), 0)?;
    let (first, second) = (g.u64(sp + 0x50)?, g.u64(sp + 0x58)?);
    g.set_u64(at(0x450), first)?;
    g.set_u64(at(0x458), second)
}

/// `sub_8249B668(world, kind)`: with `+0x4B4` 4, pick the collection key: while `+0x470` is 9,
/// 0xF2A7E5EAE3CE9B5D in game modes 0x25/0x26 (the sound root's `+0x37C`) else 0xF93C5D7AACABBA8A;
/// otherwise 0xB67D82FB55954239 for kind 3, else 0x2F8452A9F916CF25. Then `+0x5C0` = kind, `+0x5A8`
/// = 2, `+0x5B8` = 1, singles `+0x5AC`/`+0x5BC` = 0.0, and `+0x5C8` points at that collection of class
/// 0x87EC8C46B85E1D98 (`sub_82B69B08`, `sub_82B6D218`).
pub(crate) fn music_selector(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (world, kind) = (cpu.r[3] as u32, cpu.r[4]);
    let at = |offset: u32| world.wrapping_add(offset);
    if g.u32(at(0x4B4))? != 4 {
        return Ok(());
    }
    let key: u64 = if g.u32(at(0x470))? == 9 {
        let mode = g.u32(g.u32(SOUND_ROOT)?.wrapping_add(0x37C))?;
        if mode == 0x26 || mode == 0x25 { 0xF2A7_E5EA_E3CE_9B5D } else { 0xF93C_5D7A_ACAB_BA8A }
    } else if kind as u32 == 3 {
        0xB67D_82FB_5595_4239
    } else {
        0x2F84_52A9_F916_CF25
    };
    let zero = g.u32(ZERO_SINGLE)?;
    g.set_u32(at(0x5C0), kind as u32)?;
    g.set_u32(at(0x5A8), 2)?;
    g.set_u32(at(0x5B8), 1)?;
    g.set_u32(at(0x5AC), zero)?;
    g.set_u32(at(0x5BC), zero)?;
    let collection = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x87EC_8C46_B85E_1D98, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(at(0x5C8)), collection]).map(drop)
}

/// `sub_8249BB00(world)`, the music event of kind 12: with `+0x4B4` 4: selector state `+0x5DC` 3
/// sets byte `+0x5E0` when the sound root's byte `+0x421` is set; state 0, with the root's byte
/// `+0x41C` set, the world state `+0x448` 4 and neither `+0x48C` nor `+0x464` 0x015B4DEF, binds the
/// default collection of class 0xA365B5F2303E8874 at the frame's `+0x50` (`sub_82B6CC78`), copies
/// its field 0x59482767DC62F962 (`sub_824984A0`) to the single `+0x634` with `+0x630` 0.0, selects
/// kind 3 ([`music_selector`]) and releases the collection.
pub(crate) fn music_event_kind_12(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
    const MARK: u32 = 0x015B_4DEF;
    let world = cpu.r[3] as u32;
    let at = |offset: u32| world.wrapping_add(offset);
    if g.u32(at(0x4B4))? != 4 {
        return Ok(());
    }
    let root = g.u32(SOUND_ROOT)?;
    match g.u32(at(0x5DC))? {
        3 => {
            if g.u8(root.wrapping_add(0x421))? != 0 {
                g.set_u8(at(0x5E0), 1)?;
            }
            return Ok(());
        }
        0 => {}
        _ => return Ok(()),
    }
    if g.u8(root.wrapping_add(0x41C))? == 0
        || g.u32(at(0x448))? != 4
        || g.u32(at(0x48C))? == MARK
        || g.u32(at(0x464))? == MARK
    {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let collection = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0xA365_B5F2_303E_8874, DEFAULT_KEY])?;
    call(cpu, g, game, 0x82B6_CC78, FRAME, &[u64::from(sp + 0x50), collection])?;
    let field = call(cpu, g, game, 0x8249_84A0, FRAME, &[u64::from(sp + 0x50)])? as u32;
    let value = g.u32(field)?;
    let zero = g.u32(ZERO_SINGLE)?;
    g.set_u32(at(0x634), value)?;
    g.set_u32(at(0x630), zero)?;
    call(cpu, g, game, 0x8249_B668, FRAME, &[u64::from(world), 3])?;
    let bound = g.u32(sp + 0x50)?;
    if bound != 0 {
        call(cpu, g, game, RELEASE, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

// ------------------------------------------------------------- the C runtime's printf family

/// `sub_82F53EF0`: `__iob_func` (the stream table; stdout is `+0x20`, stderr `+0x40`).
const IOB_FUNC: u32 = 0x82F5_3EF0;

/// `sub_82F4E990(format, ...)`: `printf`. r4..r10 are homed in the caller's frame (`+0x18`..`+0x48`).
/// A null format is errno 22, the invalid-parameter handler and -1. Otherwise the argument pointer
/// (to the first homed register) goes to the frame's `+0x50`; stdout is locked (`_lock_file2(1, ..)`),
/// given a temporary buffer (`_stbuf`), written (`_output_l`, the count kept at `+0x54`) and flushed
/// (`_ftbuf`); the finally funclet `sub_82F4EA6C` (its own frame 0x60 below this one) unlocks it
/// (`_unlock_file2(1, ..)`) and the count is returned.
pub(crate) fn printf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let regs = cpu.r;
    let caller = regs[1] as u32;
    for (slot, reg) in (0u32..).zip(4..=10) {
        g.set_u64(caller.wrapping_add(0x18 + 8 * slot), regs[reg])?;
    }
    let format = regs[3];
    if format as u32 == 0 {
        super::crt::invalid_argument(cpu, g, game, FRAME)?;
        cpu.r[3] = u64::MAX;
        return Ok(());
    }
    let sp = caller.wrapping_sub(FRAME);
    g.set_u32(sp + 0x50, caller.wrapping_add(0x18))?;
    let iob = call(cpu, g, game, IOB_FUNC, FRAME, &[])?;
    call(cpu, g, game, 0x82F5_40D8, FRAME, &[1, iob.wrapping_add(0x20)])?;
    let iob = call(cpu, g, game, IOB_FUNC, FRAME, &[])?;
    let flag = call(cpu, g, game, 0x82F5_B838, FRAME, &[iob.wrapping_add(0x20)])?;
    let iob = call(cpu, g, game, IOB_FUNC, FRAME, &[])?;
    let args = u64::from(g.u32(sp + 0x50)?);
    let count = call(cpu, g, game, 0x82F5_9370, FRAME, &[iob.wrapping_add(0x20), format, 0, args])?;
    g.set_u32(sp + 0x54, count as u32)?;
    let iob = call(cpu, g, game, IOB_FUNC, FRAME, &[])?;
    call(cpu, g, game, 0x82F5_B910, FRAME, &[flag, iob.wrapping_add(0x20)])?;
    let iob = call(cpu, g, game, IOB_FUNC, FRAME + 0x60, &[])?;
    call(cpu, g, game, 0x82F5_4168, FRAME + 0x60, &[1, iob.wrapping_add(0x20)])?;
    cpu.r[3] = u64::from(g.u32(sp + 0x54)?);
    Ok(())
}

/// `sub_82F540D8(index, file)`: `_lock_file2`: a stream of the static table (index below 0x14) takes
/// the runtime's lock `index + 0x10` (`_lock`), then is marked locked (`_flag` 0x8000); any other
/// enters its own critical section at `+0x20`.
pub(crate) fn lock_file2(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (index, file_raw) = (cpu.r[3], cpu.r[4]);
    let file = file_raw as u32;
    if (index as i32) < 0x14 {
        call(cpu, g, game, 0x82F5_CAD8, FRAME, &[index.wrapping_add(0x10)])?;
        let flag = g.u32(file.wrapping_add(0xC))? | 0x8000;
        g.set_u32(file.wrapping_add(0xC), flag)
    } else {
        call(cpu, g, game, 0x82F9_CB44, FRAME, &[file_raw.wrapping_add(0x20)]).map(drop)
    }
}

/// `sub_82F54168(index, file)`: `_unlock_file2`: [`lock_file2`] undone: a static stream drops the
/// 0x8000 mark, then leaves lock `index + 0x10` (`_unlock`); any other leaves its critical section.
/// Both are tail calls.
pub(crate) fn unlock_file2(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (index, file_raw) = (cpu.r[3], cpu.r[4]);
    let file = file_raw as u32;
    if (index as i32) < 0x14 {
        let flag = g.u32(file.wrapping_add(0xC))? & !0x8000;
        g.set_u32(file.wrapping_add(0xC), flag)?;
        call(cpu, g, game, 0x82F5_C978, 0, &[index.wrapping_add(0x10)]).map(drop)
    } else {
        call(cpu, g, game, 0x82F9_CB54, 0, &[file_raw.wrapping_add(0x20)]).map(drop)
    }
}

/// `sub_82F5B838(file)`: `_stbuf`: a temporary buffer for one formatted write to stdout or stderr
/// when it is a terminal. 0 when it is not one (`_isatty(_fileno(file))`, always 0 here), for any
/// other stream and, after counting the call at `0x830663B4`, for one already buffered (`_flag &
/// 0x10C`). Otherwise the stream's static buffer (`0x83066428 + 4i`, i = 0 stdout, 1 stderr; made by
/// `malloc(0x1000)` the first time and stored even when that fails) becomes `_base` and `_ptr` with
/// `_cnt` and `_bufsiz` 0x1000, or its own two-byte `_charbuf` (`+0x14`) when there is none; `_flag`
/// gains 0x1102; 1.
pub(crate) fn stbuf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x70;
    const BUFFERS: u32 = 0x8306_6428;
    const CALLS: u32 = 0x8306_63B4;
    let file_raw = cpu.r[3];
    let file = file_raw as u32;
    let fd = call(cpu, g, game, 0x82F5_A4B8, FRAME, &[file_raw])?;
    if call(cpu, g, game, 0x8274_CA90, FRAME, &[fd])? as u32 == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let iob = call(cpu, g, game, IOB_FUNC, FRAME, &[])? as u32;
    let index = if file == iob.wrapping_add(0x20) {
        0u32
    } else {
        let iob = call(cpu, g, game, IOB_FUNC, FRAME, &[])? as u32;
        if file != iob.wrapping_add(0x40) {
            cpu.r[3] = 0;
            return Ok(());
        }
        1
    };
    let count = g.u32(CALLS)?.wrapping_add(1);
    g.set_u32(CALLS, count)?;
    if g.u32(file.wrapping_add(0xC))? & 0x10C != 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let slot = BUFFERS.wrapping_add(index << 2);
    let mut buffer = g.u32(slot)?;
    if buffer == 0 {
        buffer = call(cpu, g, game, 0x82F5_51B0, FRAME, &[0x1000])? as u32;
        g.set_u32(slot, buffer)?;
    }
    let (base, size) = if buffer != 0 { (buffer, 0x1000) } else { (file.wrapping_add(0x14), 2) };
    g.set_u32(file, base)?;
    g.set_u32(file.wrapping_add(8), base)?;
    let flag = g.u32(file.wrapping_add(0xC))?;
    g.set_u32(file.wrapping_add(4), size)?;
    g.set_u32(file.wrapping_add(0x18), size)?;
    g.set_u32(file.wrapping_add(0xC), flag | 0x1102)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82F5B910(flag, file)`: `_ftbuf`: after a write through [`stbuf`]'s temporary buffer (`flag`
/// set and the stream's `_flag` 0x1000), flush it (`_flush`) and take the buffer back: `_bufsiz`,
/// `_ptr` and `_base` 0, `_flag` without 0x1100.
pub(crate) fn ftbuf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x60;
    let (flag, file_raw) = (cpu.r[3], cpu.r[4]);
    let file = file_raw as u32;
    if flag as u32 == 0 || g.u32(file.wrapping_add(0xC))? & 0x1000 == 0 {
        return Ok(());
    }
    call(cpu, g, game, 0x82F5_01C8, FRAME, &[file_raw])?;
    g.set_u32(file.wrapping_add(0x18), 0)?;
    g.set_u32(file, 0)?;
    g.set_u32(file.wrapping_add(8), 0)?;
    let bits = g.u32(file.wrapping_add(0xC))? & !0x1100;
    g.set_u32(file.wrapping_add(0xC), bits)
}

/// `sub_82F501C8(file)`: `_flush`: a stream open for writing (`_flag & 3` = 2) with a buffer (`&
/// 0x108`) and something in it (`_ptr - _base` above 0) writes it out (`_write(_fileno(file), _base,
/// n)`); a short write sets `_IOERR` (0x20) and returns -1, a full one on a read-write stream (0x80)
/// drops `_IOWRT` (2). Either way `_cnt` goes to 0 and `_ptr` back to `_base`.
pub(crate) fn flush(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let file_raw = cpu.r[3];
    let file = file_raw as u32;
    let mut result = 0u64;
    let flag = g.u32(file.wrapping_add(0xC))?;
    if flag & 3 == 2 && flag & 0x108 != 0 {
        let base = g.u32(file.wrapping_add(8))?;
        let n = u64::from(g.u32(file)?).wrapping_sub(u64::from(base));
        if n as i32 > 0 {
            let fd = call(cpu, g, game, 0x82F5_A4B8, FRAME, &[file_raw])?;
            let written = call(cpu, g, game, 0x82F5_5FF0, FRAME, &[fd, u64::from(base), n])?;
            let flag = g.u32(file.wrapping_add(0xC))?;
            if written as u32 == n as u32 {
                if flag & 0x80 != 0 {
                    g.set_u32(file.wrapping_add(0xC), flag & !2)?;
                }
            } else {
                result = u64::MAX;
                g.set_u32(file.wrapping_add(0xC), flag | 0x20)?;
            }
        }
    }
    let base = g.u32(file.wrapping_add(8))?;
    g.set_u32(file.wrapping_add(4), 0)?;
    g.set_u32(file, base)?;
    cpu.r[3] = result;
    Ok(())
}

/// `sub_82F4EB30(buffer, format, locale, args)`: `_vsprintf_l`: a null format or buffer is errno 22,
/// the invalid-parameter handler and -1; otherwise a string stream in this frame (`+0x50`: `_ptr`
/// and `_base` the buffer, `_flag` 0x42, `_cnt` 0x7FFFFFFF) takes `_output_l(stream, format, locale,
/// args)` and is ended with a 0 byte (through `_flsbuf` once `_cnt` runs out). Returns the count.
pub(crate) fn vsprintf(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (buffer, format, locale, args) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    if format as u32 == 0 || buffer as u32 == 0 {
        super::crt::invalid_argument(cpu, g, game, FRAME)?;
        cpu.r[3] = u64::MAX;
        return Ok(());
    }
    let stream = (cpu.r[1] as u32).wrapping_sub(FRAME) + 0x50;
    for (offset, word) in [(8, buffer as u32), (0, buffer as u32), (0xC, 0x42), (4, 0x7FFF_FFFF)] {
        g.set_u32(stream.wrapping_add(offset), word)?;
    }
    let count = call(cpu, g, game, 0x82F5_9370, FRAME, &[u64::from(stream), format, locale, args])?;
    let left = g.u32(stream.wrapping_add(4))?.wrapping_sub(1);
    g.set_u32(stream.wrapping_add(4), left)?;
    if (left as i32) < 0 {
        call(cpu, g, game, 0x82F5_9060, FRAME, &[0, u64::from(stream)])?;
    } else {
        let end = g.u32(stream)?;
        g.set_u8(end, 0)?;
    }
    cpu.r[3] = count;
    Ok(())
}

/// `sub_82F4EBE8(buffer, format, args)`: `vsprintf`: [`vsprintf`] with no locale (a tail call).
pub(crate) fn vsprintf_no_locale(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (buffer, format, args) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    cpu.r[3] = call(cpu, g, game, 0x82F4_EB30, 0, &[buffer, format, 0, args])?;
    Ok(())
}

/// `sub_82F51FA8`: `exit(0)` (the C runtime's `doexit`). Only the EA PATH fatal printer calls it, on
/// an internal error; the title ends there and nothing can run past it (the interpreter stopped
/// there too): an error.
pub(crate) fn exit(_cpu: &mut Cpu, _g: &mut Guest, _game: &mut Game) -> Result<()> {
    Err(crate::Error::new(0x82F5_1FA8, "the title called exit (an EA PATH fatal error)"))
}

// ------------------------------------------------------------- EA PATH's message printers

/// The text the PATH printers keep: the file and line of the last `PATHI_` check (`0x830842D8`,
/// `0x830842DC`, cleared once printed) and the debug callbacks (`0x830842E0`; `+4` fatal, `+8` and
/// `+0xC` warning).
const PATH_FILE: u32 = 0x8308_42D8;
const PATH_LINE: u32 = 0x8308_42DC;
const PATH_CALLBACKS: u32 = 0x8308_42E0;

/// The two PATH printers' shared start: r4..r10 homed in the caller's frame, the argument pointer
/// at the frame's `+0x50`, the message formatted into `text` (`vsprintf`, or empty without a
/// format), then `sprintf` into `line` with the file and line when both are set (`with_place`,
/// clearing them; r6 and r7 hold them as loaded) or with `plain` alone.
fn path_message(
    cpu: &mut Cpu,
    g: &mut Guest,
    game: &mut Game,
    text: u32,
    line: u32,
    with_place: u64,
    plain: u64,
) -> Result<()> {
    const FRAME: u32 = 0x480;
    let regs = cpu.r;
    let caller = regs[1] as u32;
    for (slot, reg) in (0u32..).zip(4..=10) {
        g.set_u64(caller.wrapping_add(0x18 + 8 * slot), regs[reg])?;
    }
    let sp = caller.wrapping_sub(FRAME);
    g.set_u32(sp + 0x50, sp.wrapping_add(0x498))?;
    let format = regs[3];
    if format as u32 != 0 {
        let args = u64::from(g.u32(sp + 0x50)?);
        call(cpu, g, game, 0x82F4_EBE8, FRAME, &[u64::from(sp + text), format, args])?;
    } else {
        g.set_u8(sp + text, 0)?;
    }
    let file = g.u32(PATH_FILE)?;
    cpu.r[6] = u64::from(file);
    let at = if file != 0 {
        let at = g.u32(PATH_LINE)?;
        cpu.r[7] = u64::from(at);
        at
    } else {
        0
    };
    if at != 0 {
        let place = [u64::from(sp + line), with_place, u64::from(sp + text), u64::from(file), u64::from(at)];
        call(cpu, g, game, 0x82F4_DD20, FRAME, &place)?;
        g.set_u32(PATH_FILE, 0)?;
        g.set_u32(PATH_LINE, 0)?;
    } else {
        call(cpu, g, game, 0x82F4_DD20, FRAME, &[u64::from(sp + line), plain, u64::from(sp + text)])?;
    }
    Ok(())
}

/// `sub_82955D50(format, ...)`: EA PATH's warning printer. The message goes into the frame's
/// `+0x260`, then into `+0x60` with the file and line (`"%sFILE %s LINE %d"` and a newline) or
/// alone (`"%s"`). With debug callbacks: the one at `+0xC` gets ("%s  %s", "PF_mg", text), else the one at `+8` gets
/// (text), else nothing; without any, a non-empty text is `printf("%s", text)`.
pub(crate) fn path_warning(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x480;
    const STRINGS: u64 = 0xFFFF_FFFF_8216_AB6C;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    path_message(cpu, g, game, 0x260, 0x60, STRINGS - 0x20, STRINGS - 0xC)?;
    let callbacks = g.u32(PATH_CALLBACKS)?;
    if callbacks != 0 {
        let full = g.u32(callbacks.wrapping_add(0xC))?;
        if full != 0 {
            call(cpu, g, game, full, FRAME, &[0xFFFF_FFFF_8231_6B8C, STRINGS - 8, u64::from(sp + 0x60)])?;
            return Ok(());
        }
        let short = g.u32(callbacks.wrapping_add(8))?;
        if short != 0 {
            call(cpu, g, game, short, FRAME, &[u64::from(sp + 0x60)])?;
        }
        return Ok(());
    }
    if g.u8(sp + 0x60)? != 0 {
        call(cpu, g, game, 0x82F4_E990, FRAME, &[STRINGS, u64::from(sp + 0x60)])?;
    }
    Ok(())
}

/// `sub_82955C50(format, ...)`: EA PATH's fatal printer. The message goes into the frame's `+0x60`,
/// then into `+0x260` with the file and line (`"%sFILE %s LINE %d"` and a newline) or alone (`"%s"`). With debug
/// callbacks the one at `+4` gets (text) and the printer returns (also without one); without any, the
/// text is printed under "PATHFINDER LIBRARY ABORTED" and the title exits (`exit(0)`).
pub(crate) fn path_fatal(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x480;
    const STRINGS: u64 = 0xFFFF_FFFF_8216_AB18;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    path_message(cpu, g, game, 0x60, 0x260, STRINGS - 0x18, STRINGS - 4)?;
    let callbacks = g.u32(PATH_CALLBACKS)?;
    if callbacks != 0 {
        let fatal = g.u32(callbacks.wrapping_add(4))?;
        if fatal != 0 {
            call(cpu, g, game, fatal, FRAME, &[u64::from(sp + 0x260)])?;
        }
        return Ok(());
    }
    call(cpu, g, game, 0x82F4_E990, FRAME, &[STRINGS, u64::from(sp + 0x260)])?;
    call(cpu, g, game, 0x82F5_1FA8, FRAME, &[0]).map(drop)
}

/// `sub_82959FF0(mask, value, word, fade, kind)`, PATHI_rampfunc: under PATH's lock (else -18), every
/// live handle passing `mask` (`sub_82958980`) has the players in its 24 slots from `+0x40` whose bit
/// (1, 2, 4..) is in `mask` and that have a voice (`+0x220`) start the fade
/// (`sub_8295A4F0(player, kind, value, word, fade)`, [`path_start_fade`]). Returns 0 when a player
/// started one, else -8.
pub(crate) fn path_ramp(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let (mask, value, word, fade, kind) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]);
    if call(cpu, g, game, 0x8295_6AF8, FRAME, &[0xFFFF_FFFF_8216_C1FC, 0x7FFF_FFFF])? as u32 == 0 {
        cpu.r[3] = (-0x12i64) as u64;
        return Ok(());
    }
    let mut result = (-8i64) as u64;
    for index in 0..4u64 {
        if call(cpu, g, game, 0x8295_8980, FRAME, &[index, mask])? as u32 == 0 {
            continue;
        }
        let mut bit = 1u32;
        for offset in (0x40u32..0xA0).step_by(4) {
            let player = g.u32(g.u32(PATH_CURRENT)?.wrapping_add(offset))?;
            if player != 0 && bit & mask as u32 != 0 && g.u32(player.wrapping_add(0x220))? != 0 {
                call(cpu, g, game, 0x8295_A4F0, FRAME, &[u64::from(player), kind, value, word, fade])?;
                result = 0;
            }
            bit = bit.rotate_left(1);
        }
    }
    path_unlock(cpu, g, game, FRAME)?;
    cpu.r[3] = result;
    Ok(())
}

/// `sub_8295A4F0(player, kind, value, word, fade)`, PATHI_startfade for one player: its fade slot for
/// `kind` ([`path_find_slot`]; none, nothing) gets the kind, `word` (`+0x10`), the target `value`
/// (`+8`, a half), -1 (`+4`), PATH's clock `[0x83084234]` (`+0xC`) and, unless `fade` is negative,
/// `fade` (`+0xA`). Kinds 1 to 10 read the voice's current value (`[player+0x220]`, one virtual per
/// kind; kind 1 also sets the player's byte `+1` to `value`) into `+6` and set the valid range; a
/// target outside it is clamped in `+8` and reported through PATH's warning printer
/// ("PATHI_startfade %s invalid fade %d, changing to %d", the kind's name from `0x830441EC`).
pub(crate) fn path_start_fade(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x110;
    const NAMES: u32 = 0x8304_41EC;
    let (player_raw, kind, value, word, fade) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6], cpu.r[7]);
    let player = player_raw as u32;
    // `sub_8295AC50` leaves r4..r6 as they came, so the stores below see the arguments.
    let slot = call(cpu, g, game, 0x8295_AC50, FRAME, &[player_raw, kind])? as u32;
    if slot == 0 {
        return Ok(());
    }
    g.set_u32(slot, kind as u32)?;
    g.set_u32(slot.wrapping_add(0x10), word as u32)?;
    g.set_u16(slot.wrapping_add(8), value as u16)?;
    g.set_u16(slot.wrapping_add(4), 0xFFFF)?;
    let clock = g.u32(0x8308_4234)?;
    g.set_u32(slot.wrapping_add(0xC), clock)?;
    if fade as i32 >= 0 {
        g.set_u16(slot.wrapping_add(0xA), fade as u16)?;
    }
    // r28 (flags), r29 (the lowest valid value), r27 (the highest).
    let (mut flags, mut low, mut high) = (0u32, 0u32, 0x7Fu32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let method = |g: &Guest, voice: u32, offset: u32| -> Result<u32> { g.u32(g.u32(voice)?.wrapping_add(offset)) };
    let index = (kind as u32).wrapping_sub(1);
    if index <= 9 {
        let voice = g.u32(player.wrapping_add(0x220))?;
        let current = match index {
            // The getters get r4.. as they are: r4 is still the kind.
            0 | 2 | 3 | 4 => {
                let target = method(g, voice, [0x34, 0, 0x58, 0x68, 0x70][index as usize])?;
                call(cpu, g, game, target, FRAME, &[u64::from(voice)])?
            }
            1 => {
                let target = method(g, voice, 0x60)?;
                call(cpu, g, game, target, FRAME, &[u64::from(voice), 0])?
            }
            5 => {
                let outs = [sp + 0xA0, sp + 0xAC, sp + 0xA8, sp + 0xA4].map(u64::from);
                let target = method(g, voice, 0x3C)?;
                call(cpu, g, game, target, FRAME, &[u64::from(voice), u64::MAX, outs[0], outs[1], outs[2], outs[3]])?;
                u64::from(g.u32(sp + 0xA0)?)
            }
            _ => {
                let outs = [sp + 0x98, sp + 0x94, sp + 0x90, sp + 0x9C].map(u64::from);
                let target = method(g, voice, 0x40)?;
                call(cpu, g, game, target, FRAME, &[u64::from(voice), u64::MAX, outs[0], outs[1], outs[2], outs[3]])?;
                u64::from(g.u32(sp + [0x98, 0x94, 0x90, 0x9C][index as usize - 6])?)
            }
        };
        g.set_u16(slot.wrapping_add(6), current as u16)?;
        match index {
            0 => g.set_u8(player.wrapping_add(1), value as u8)?,
            3 => high = 0x4000,
            4 => (low, high) = (0x800, 0x2000),
            6 => high = 0x7FFF,
            7..=9 => high = 0x4000,
            _ => {}
        }
        if index != 0 {
            flags = 0x400;
        }
    }
    let target = value as i32;
    let (lowest, highest) = (i32::from(low as u16 as i16), i32::from(high as u16 as i16));
    let warn = if target < lowest {
        g.set_u16(slot.wrapping_add(8), low as u16)?;
        if target >= highest {
            g.set_u16(slot.wrapping_add(8), high as u16)?;
        }
        true
    } else if target <= highest {
        false
    } else {
        g.set_u16(slot.wrapping_add(8), high as u16)?;
        true
    };
    let name = |g: &Guest| -> Result<u64> { Ok(u64::from(g.u32(NAMES.wrapping_add((kind as u32) << 2))?)) };
    let half = |g: &Guest, at: u32| -> Result<u64> { Ok(g.u16(slot.wrapping_add(at))? as i16 as i64 as u64) };
    if warn {
        let (fixed, name) = (half(g, 8)?, name(g)?);
        let args = [0xFFFF_FFFF_8216_C2FC, player_raw.wrapping_add(0x1F0), name, value, fixed];
        call(cpu, g, game, 0x8295_5D50, FRAME, &args)?;
    }
    if flags & 0x100 != 0 {
        // Never: the flags are 0 or 0x400. The fade report, kept as the original has it.
        let (from, name) = (half(g, 6)?, name(g)?);
        let args = [0xFFFF_FFFF_8216_C340, player_raw.wrapping_add(0x1F0), name, u64::MAX, fade, from, value];
        call(cpu, g, game, 0x8295_5D50, FRAME, &args)?;
    }
    Ok(())
}
