//! Game-side audio ports, thirteenth batch: cold paths. The scripted speech table
//! (`sub_82481FE8`), the session setup (`sub_82486100`), the level slots (`sub_82487408`), the
//! script keys (`sub_82495B78`), the nearest emitters (`sub_824F3A90`), the wobble
//! (`sub_824F51E0`), the crowd line pickers (`sub_824F7708`, `sub_824F8248`), the small-block heap
//! (`sub_82990768`), the settings packer (`sub_82A78340`), the red-black tree erase
//! (`sub_82B0EF70`) and the VM heap's coalesce, segment and decommit steps (`sub_82EE2E40`,
//! `sub_82EE39A8`, `sub_82EE3D50`). Every `bl` goes through [`call`] (callees that are not ported
//! run interpreted) or an existing native helper; every register a callee reads is passed
//! explicitly with the value the original has there (the full 64 bits where the original passes
//! an entry register on); frame scratch that a callee reads sits at the original's frame
//! addresses, and stores the original makes into its caller's frame are made too. Float branches
//! follow the interpreter: an unordered compare takes `bge`/`ble`/`bne` only.

use core::arch::x86_64::*;

use super::{call, objects, sfx3};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// Rodata singles: 0.0, 1.0, -1.0, 0.5, 2π, 0.001, 500.0 and one 60 Hz frame in ms.
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const MINUS_ONE: u32 = 0x8216_DEE0;
const HALF: u32 = 0x8209_975C;
const TWO_PI: u32 = 0x820B_411C;
const MILLI: u32 = 0x8206_3A48;
const DEFAULT_PERIOD: u32 = 0x820B_D5C4;
const FRAME_MS: u32 = 0x822F_D218;
/// "SPEECH_SCRIPTED_".
const SCRIPTED_PREFIX: u32 = 0x822F_BC60;
/// The `vperm` control that takes guest elements 0 and 2 (x and z) of a position.
const PLANE: u32 = 0x822F_B8B0;
/// The bank loader, and the eight group-9 slots it keeps levels for.
const LOADER: u32 = 0x830C_FDCC;
const LEVEL_SLOTS: u32 = 0x8302_D428;
/// The root object (the script keys' `+0x2DC` record and modes).
const ROOT: u32 = 0x830C_FDC4;
/// `[0x83067060 + 0x1C]`: the session record (`+0x90` its collection key).
const SESSION: u32 = 0x8306_707C;
/// The small-block heap's class of each 16-byte size step, and each class's block size.
const SIZE_CLASSES: u32 = 0x8307_058C;
const CLASS_SIZES: u32 = 0x8215_F4D8;

const MEMCPY: u32 = 0x82F5_2B30;
const COPY_UPPER: u32 = 0x82AE_8AF0;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const INSTANCE_REF: u32 = 0x82B6_CC78;
const DEFAULT_SESSION: u32 = 0x8248_42F8;
const LOAD_UPPER: u32 = 0x828D_CCF8;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const LEVEL_STATE: u32 = 0x8248_74A8;
const RELEASE_SLOT: u32 = 0x828D_C760;
const SINE: u32 = 0x8245_31C8;
const RANDOM: u32 = 0x82A8_AF10;
const HOSTED_ENTER: u32 = 0x82F9_CB44;
const HOSTED_LEAVE: u32 = 0x82F9_CB54;
const LIST_UNLINK: u32 = 0x8298_CEF8;
const ROTATE_LEFT: u32 = 0x82B0_ECE0;
const ROTATE_RIGHT: u32 = 0x82B0_ED60;
const POOL_CELL: u32 = 0x82EE_28B8;
const FREE_RANGE: u32 = 0x82EE_2A90;
const FREE_UNITS: u32 = 0x82EE_3248;
/// The imports NtAllocateVirtualMemory, NtFreeVirtualMemory and the fill of freed memory.
const ALLOCATE: u32 = 0x82F9_D224;
const DECOMMIT: u32 = 0x82F9_D0E4;
const FILL: u32 = 0x82F9_D364;

/// The session's Attrib class, the key used when it has no collection, and its fields: the flag
/// byte for `+0x234` and the five loads (flag byte, bank name, player slot, kind, r8).
const SESSION_CLASS: u64 = 0x11A6_3187_8B23_9355;
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
const SESSION_FLAG: u64 = 0x23D2_9D9B_7DA6_366B;
const SESSION_LOADS: [(u64, u64, u32, u64, u64); 5] = [
    (0x373A_7788_7912_35C9, 0x6D03_E72E_07B0_9043, 0x21C, 2, 8),
    (0xC317_F204_5035_CD24, 0xA97B_53CD_74AC_A6D6, 0x220, 1, 0),
    (0x1AC5_BF7A_05F8_2E62, 0xCE5C_E0C9_50E3_E19B, 0x224, 1, 0),
    (0xDE65_D9E0_8266_B102, 0x5E5C_A95A_6C47_ECFD, 0x228, 1, 0),
    (0xB169_BD8D_0C4E_CD96, 0xD535_ABB3_0F41_C4A5, 0x22C, 1, 0),
];
/// The script keys that hold the music, raise the root record's flag bytes, set the root's mode
/// and clear its `+0x4B4`.
const HOLD_KEYS: [u64; 5] = [
    0x4F70_0486_D0FE_E9E1,
    0x3903_7F8D_FC80_D904,
    0x4F4E_5E71_DE74_84B8,
    0x0D4A_E81B_EA17_80BD,
    0x5438_F01A_C3EA_367E,
];
const FLAG_KEYS: [(u64, u32); 2] = [(0x45EF_31EB_CCAE_5276, 0x1C), (0x976A_D8CD_6C02_44D1, 0x1D)];
const MODE_KEYS: [(u64, u32); 4] = [
    (0x91AC_F2D1_E669_734E, 8),
    (0x5A6E_CC99_D229_348B, 9),
    (0x1518_6514_7ED2_ED1D, 0xA),
    (0xE533_7A3E_E5D5_AAA6, 7),
];
const CLEAR_KEY: u64 = 0x2E77_2A5D_9676_7A5F;
/// `lis -0x112 ; ori 0xFEEE`: the fill pattern as the original's register has it.
const FREED: u64 = 0xFFFF_FFFF_FEEE_FEEE;

/// `vspltw128 v, i` on float lanes.
#[target_feature(enable = "sse4.1")]
unsafe fn spl(v: __m128, i: usize) -> __m128 {
    let mut lanes = [0f32; 4];
    unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), v) };
    _mm_set1_ps(lanes[3 - i])
}

/// `sub_82481FE8(this, id, name)`: add a scripted speech line. Entry `[+0xC]` (12 bytes from
/// `+0x14`; the count is re-read before each write) takes the id and the name, and its `+0x1C` the
/// hash (`h·33 + c` from -1) of "SPEECH_SCRIPTED_" + name, less its last four characters,
/// upper-cased (`sub_82AE8AF0`); then the count goes up. Both strings sit in the frame.
pub(crate) fn add_scripted_speech(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, id: u32, name: u32) -> Result<()> {
    const FRAME: u32 = 0x260;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (text, upper) = (sp.wrapping_add(0x50), sp.wrapping_add(0x150));
    let count_at = this.wrapping_add(0xC);
    let entry = |count: u32| this.wrapping_add(count.wrapping_mul(12));
    let count = g.u32(count_at)?;
    g.set_u32(entry(count).wrapping_add(0x14), id)?;
    let count = g.u32(count_at)?;
    g.set_u32(entry(count).wrapping_add(0x18), name)?;
    // The source register is `lis ; addi`, so its high half is all ones.
    call(cpu, g, game, MEMCPY, FRAME, &[u64::from(text), u64::from(SCRIPTED_PREFIX) | 0xFFFF_FFFF_0000_0000, 0x11])?;
    let line = entry(g.u32(count_at)?);
    let mut from = g.u32(line.wrapping_add(0x18))?;
    let mut end = text;
    while g.u8(end)? != 0 {
        end = end.wrapping_add(1);
    }
    loop {
        let byte = g.u8(from)?;
        g.set_u8(end, byte)?;
        from = from.wrapping_add(1);
        end = end.wrapping_add(1);
        if byte == 0 {
            break;
        }
    }
    let mut length = 0u32;
    while g.u8(text.wrapping_add(length))? != 0 {
        length = length.wrapping_add(1);
    }
    g.set_u8(text.wrapping_add(length).wrapping_sub(4), 0)?;
    call(cpu, g, game, COPY_UPPER, FRAME, &[u64::from(upper), u64::from(text)])?;
    let (mut hash, mut at) = (u32::MAX, upper);
    loop {
        let byte = g.u8(at)?;
        if byte == 0 {
            break;
        }
        hash = hash.wrapping_mul(33).wrapping_add(u32::from(byte));
        at = at.wrapping_add(1);
    }
    g.set_u32(line.wrapping_add(0x1C), hash)?;
    let count = g.u32(count_at)?;
    g.set_u32(count_at, count.wrapping_add(1))
}

/// `sub_82486100(this, key)`: start waiting for a session (`+0x230` = 2). Its collection (class
/// `0x11A631878B239355`, `key`; bound in the frame at `+0x50`) falls back to the default key
/// (`sub_824842F8`, which the session `[0x8306707C] + 0x90` then takes too); `+0x238` keeps the key
/// used and `+0x234` the collection's flag byte. Each of the five players at `+0x21C..=+0x22C`
/// whose flag is set has its bank loaded (`sub_828DCCF8` on the loader, kind 2 for the first, else
/// 1); the collection is released at the end.
pub(crate) fn start_session(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, key: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let reference = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(this.wrapping_add(0x230), 2)?;
    let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[SESSION_CLASS, key])?;
    call(cpu, g, game, INSTANCE_REF, FRAME, &[u64::from(reference), collection])?;
    let (mut used, mut instance) = (key, g.u32(reference)?);
    if instance == 0 {
        used = DEFAULT_KEY;
        call(cpu, g, game, DEFAULT_SESSION, FRAME, &[u64::from(reference)])?;
        let session = g.u32(SESSION)?;
        g.set_u64(session.wrapping_add(0x90), DEFAULT_KEY)?;
        instance = g.u32(reference)?;
    }
    g.set_u64(this.wrapping_add(0x238), used)?;
    let flag = g.u8(objects::field(g, game, instance, SESSION_FLAG)?)?;
    g.set_u8(this.wrapping_add(0x234), flag)?;
    for (gate, name, slot, kind, extra) in SESSION_LOADS {
        if g.u8(objects::field(g, game, instance, gate)?)? == 0 {
            continue;
        }
        let name_at = objects::field(g, game, instance, name)?;
        let loader = g.u32(LOADER)?;
        let player = g.u32(this.wrapping_add(slot))?;
        let name = g.u32(name_at)?;
        call(cpu, g, game, LOAD_UPPER, FRAME, &[u64::from(loader), u64::from(name), u64::from(player), 0, kind, extra])?;
    }
    if instance != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(instance)])?;
    }
    Ok(())
}

/// `sub_82487408(this)`: when the level state (`sub_824874A8`) is set, put it back to 5 and
/// release (`sub_828DC760`, now 1) the loader's group-9 slots listed at `0x8302D428` and its
/// group-10 slots 0..=2.
pub(crate) fn reset_level_slots(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    if call(cpu, g, game, LEVEL_STATE, FRAME, &[this])? as u32 == 0 {
        return Ok(());
    }
    g.set_u32((this as u32).wrapping_add(0x254), 5)?;
    for k in 0..8 {
        let loader = g.u32(LOADER)?;
        let slot = g.u32(LEVEL_SLOTS + 4 * k)?;
        call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(loader), 9, u64::from(slot), 1])?;
    }
    for slot in 0..3 {
        let loader = g.u32(LOADER)?;
        call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(loader), 0xA, slot, 1])?;
    }
    Ok(())
}

/// `sub_82495B78(this, key)`: a script key (all 64 bits compared). Five hold the music (`+0x16C`
/// = 1, `+0x170` = 0); two raise a byte (`+0x1C`, `+0x1D`) of the root's `+0x2DC` record, when
/// there is one, and clear the root's `+0x390`; four set the root's mode `+0x424` (8, 9, 10, 7);
/// one clears its `+0x4B4`. A leaf: r3 is left as it came.
pub(crate) fn script_key(g: &mut Guest, this: u32, key: u64) -> Result<()> {
    if HOLD_KEYS.contains(&key) {
        g.set_u8(this.wrapping_add(0x16C), 1)?;
        g.set_u32(this.wrapping_add(0x170), 0)?;
    }
    if let Some(&(_, flag)) = FLAG_KEYS.iter().find(|&&(k, _)| k == key) {
        let record = g.u32(g.u32(ROOT)?.wrapping_add(0x2DC))?;
        if record != 0 {
            g.set_u8(record.wrapping_add(flag), 1)?;
            let root = g.u32(ROOT)?;
            g.set_u8(root.wrapping_add(0x390), 0)?;
        }
    } else if let Some(&(_, mode)) = MODE_KEYS.iter().find(|&&(k, _)| k == key) {
        let root = g.u32(ROOT)?;
        g.set_u32(root.wrapping_add(0x424), mode)?;
    } else if key == CLEAR_KEY {
        let root = g.u32(ROOT)?;
        g.set_u8(root.wrapping_add(0x4B4), 0)?;
    }
    Ok(())
}

/// `sub_824F3A90(this, at, out)`: the five nearest of the 30 0x20-byte entries from `this + 0x40`
/// that are in use (`+0x10`), by the distance in the x-z plane (`PLANE`) from the vector at `at`
/// ([`sfx3::length`]). A kept entry's vector and `+0x10` word go to its 0x20-byte slot of `out`;
/// once five are kept a nearer one replaces the farthest. No frame: the distances (one per entry,
/// the first five doubling as the slots'), the lane scratch and the slot ids sit below the stack
/// pointer as in the original. Returns how many were kept.
pub(crate) fn nearest_five(cpu: &mut Cpu, g: &mut Guest, this: u32, at: u32, out: u32) -> Result<()> {
    let sp = cpu.r[1] as u32;
    let distance = |i: u32| sp.wrapping_sub(0x140).wrapping_add(4 * i);
    let lane = sp.wrapping_sub(0xC0);
    let ids = |i: u32| sp.wrapping_sub(0xB0).wrapping_add(4 * i);
    let (mut count, mut farthest) = (0u32, 0u32);
    unsafe {
        let here = vmx::lvx128(g, at)?;
        let control = vmx::lvx128(g, PLANE)?;
        let here = _mm_castsi128_ps(vmx::perm_epi8(here, here, control));
        let unset = fp::load_single(g, MINUS_ONE)?;
        for k in 0..30u32 {
            let entry = this.wrapping_add(0x40).wrapping_add(0x20 * k);
            let used = g.u32(entry.wrapping_add(0x10))?;
            fp::store_single(g, distance(k), unset)?;
            if used == 0 {
                continue;
            }
            let position = vmx::lvx128(g, entry)?;
            let there = _mm_castsi128_ps(vmx::perm_epi8(position, position, control));
            let away = vmx::vsubfp(here, there);
            let squares = vmx::vmulfp(away, away);
            vmx::stvx128_ps(g, lane, sfx3::length(vmx::vaddfp(spl(squares, 0), spl(squares, 1))))?;
            let d = fp::load_single(g, lane)?;
            fp::store_single(g, distance(k), d)?;
            let far = fp::load_single(g, distance(farthest))?;
            let slot = if count < 5 {
                if far < d {
                    farthest = count;
                }
                count += 1;
                count - 1
            } else {
                if !(far > d) {
                    continue;
                }
                let slot = farthest;
                fp::store_single(g, distance(slot), d)?;
                farthest = 0;
                for i in 1..count {
                    if fp::load_single(g, distance(farthest))? < fp::load_single(g, distance(i))? {
                        farthest = i;
                    }
                }
                slot
            };
            let kept = out.wrapping_add(slot * 0x20);
            vmx::stvx128(g, kept, position)?;
            let word = g.u32(entry.wrapping_add(0x10))?;
            fp::store_single(g, distance(slot), d)?;
            g.set_u32(kept.wrapping_add(0x10), word)?;
            g.set_u32(ids(slot), k)?;
        }
    }
    cpu.r[3] = u64::from(count);
    Ok(())
}

/// `sub_824F51E0(this, index)`: step wobble `index` (0x70 bytes from `+0x6C`). The phase `+0xA4`
/// gains a 60 Hz frame (16.67 ms) and wraps to 0 past the period `+0x90` (500 when not positive);
/// the sine (`sub_824531C8`, through the frame) of 2π·phase/period swings it. The hold `+0xB0`
/// counts down by `[this + 0x214]`; once it is out, the depth `+0xAC` (random sign) and the next
/// hold are drawn (`sub_82A8AF10`) from `[+0x80, +0x84)` and `[+0x88, +0x8C)` ms. The level
/// `+0xA8` is the speed `[this + 0x50]` mapped from `[+0x6C, +0x70]` onto `[+0x74, +0x78]` plus half
/// the swing times the depth over `+0x7C` (at least 0), and never under `+0x74`.
pub(crate) fn step_wobble(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (angle_at, sine_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x60));
    let wobble = this.wrapping_add(index.wrapping_mul(0x70));
    let at = |offset: u32| wobble.wrapping_add(offset);
    let phase = fp::add_single(fp::load_single(g, at(0xA4))?, fp::load_single(g, FRAME_MS)?);
    let period = fp::load_single(g, at(0x90))?;
    let zero = fp::load_single(g, ZERO)?;
    fp::store_single(g, at(0xA4), phase)?;
    if phase > period {
        fp::store_single(g, at(0xA4), zero)?;
    }
    if !(period > zero) {
        let default = fp::load_single(g, DEFAULT_PERIOD)?;
        fp::store_single(g, at(0x90), default)?;
    }
    let turn = fp::div_single(fp::load_single(g, at(0xA4))?, fp::load_single(g, at(0x90))?);
    fp::store_single(g, angle_at, fp::mul_single(turn, fp::load_single(g, TWO_PI)?))?;
    cpu.v[1] = unsafe { std::mem::transmute::<__m128i, u128>(vmx::vspltw128::<{ vmx::SPLAT_W0 }>(vmx::lvlx128(g, angle_at)?)) };
    call(cpu, g, game, SINE, FRAME, &[])?;
    let hold = fp::sub_single(fp::load_single(g, at(0xB0))?, fp::load_single(g, this.wrapping_add(0x214))?);
    let base = fp::load_single(g, at(0x7C))?;
    fp::store_single(g, at(0xB0), hold)?;
    unsafe { vmx::stvx128(g, sine_at, std::mem::transmute::<u128, __m128i>(cpu.v[1]))? };
    if !(hold > zero) {
        let depth = draw(cpu, g, game, at(0x80), FRAME)?;
        let milli = fp::load_single(g, MILLI)?;
        fp::store_single(g, at(0xAC), fp::mul_single(fp::word_to_single(depth), milli))?;
        if (call(cpu, g, game, RANDOM, FRAME, &[])? & 1) == 1 {
            let flipped = fp::mul_single(fp::load_single(g, at(0xAC))?, fp::load_single(g, MINUS_ONE)?);
            fp::store_single(g, at(0xAC), flipped)?;
        }
        let next = draw(cpu, g, game, at(0x88), FRAME)?;
        fp::store_single(g, at(0xB0), fp::mul_single(fp::word_to_single(next), milli))?;
    }
    let mut depth = fp::add_single(fp::load_single(g, at(0xAC))?, base);
    if depth < zero {
        depth = zero;
    }
    let swing = fp::mul_single(fp::mul_single(fp::load_single(g, sine_at)?, depth), fp::load_single(g, HALF)?);
    let floor = fp::load_single(g, at(0x74))?;
    let speed = fp::load_single(g, this.wrapping_add(0x50))?;
    let top = fp::load_single(g, at(0x70))?;
    let level = if speed > top {
        fp::load_single(g, at(0x78))?
    } else {
        let bottom = fp::load_single(g, at(0x6C))?;
        if speed > bottom {
            let mut t = fp::load_single(g, ONE)?;
            if top > bottom {
                t = fp::div_single(fp::sub_single(speed, bottom), fp::sub_single(top, bottom));
            }
            let ceiling = fp::load_single(g, at(0x78))?;
            fp::fmadd_single(fp::sub_single(ceiling, floor), t, floor)
        } else {
            floor
        }
    };
    let level = fp::add_single(level, swing);
    fp::store_single(g, at(0xA8), if level < floor { floor } else { level })
}

/// A whole number from `[low, high)` at `range` (`+0`, `+4`): `low + random % (high - low)`, or
/// `low` when `high` is not above it (signed).
fn draw(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, range: u32, frame: u32) -> Result<u32> {
    let (high, low) = (g.u32(range.wrapping_add(4))?, g.u32(range)?);
    if (high as i32) <= (low as i32) {
        return Ok(low);
    }
    let roll = call(cpu, g, game, RANDOM, frame, &[])? as u32;
    Ok(low.wrapping_add(roll % high.wrapping_sub(low)))
}

/// One candidate of `sub_824F7708`: the item's words `+0x40`, `+0x44`, `+0x4C` (its kind), `+0x50`
/// and `+0x58..=+0x6C`.
fn line_words(g: &Guest, item: u32) -> Result<[u32; 10]> {
    let mut words = [0u32; 10];
    for (word, offset) in words.iter_mut().zip([0x40u32, 0x44, 0x4C, 0x50, 0x58, 0x5C, 0x60, 0x64, 0x68, 0x6C]) {
        *word = g.u32(item.wrapping_add(offset))?;
    }
    Ok(words)
}

/// `sub_824F7708(this, first, place, out, second)`: pick a line among the live items of
/// `[this + 0x10]` (linked by `+4`; kind `+0x4C` not 0, `+0x34` set): up to ten quiet ones (kind
/// under 0x1E) and ten loud ones (0x59 and up). A quiet one is drawn (`sub_82A8AF10`) when there
/// are any, three times in four when there are loud ones too; else a loud one. The pick's words go
/// to `out` (`+8` = 1 first), `first`, `second` and `place` (`+8` = 2), and its kind is returned;
/// 0x27 when nothing was picked (a kind of 0x68 or more is not taken).
pub(crate) fn pick_line(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, [first, place, out, second]: [u32; 4]) -> Result<()> {
    const FRAME: u32 = 0x520;
    let (mut quiet, mut loud) = (Vec::new(), Vec::new());
    let mut item = g.u32(this.wrapping_add(0x10))?;
    while item != 0 {
        let kind = g.u32(item.wrapping_add(0x4C))? as i32;
        if kind != 0 && g.u8(item.wrapping_add(0x34))? != 0 {
            let list = if kind < 0x1E { Some(&mut quiet) } else if kind >= 0x59 { Some(&mut loud) } else { None };
            if let Some(list) = list.filter(|list| list.len() < 10) {
                list.push(line_words(g, item)?);
            }
        }
        item = g.u32(item.wrapping_add(4))?;
    }
    let mut result = 0x27;
    let mut done = false;
    if !quiet.is_empty() && (loud.is_empty() || (call(cpu, g, game, RANDOM, FRAME, &[])? as u32) % 100 < 75) {
        let roll = call(cpu, g, game, RANDOM, FRAME, &[])? as u32;
        let words = quiet[(roll % quiet.len() as u32) as usize];
        if (words[2] as i32) < 0x68 {
            result = words[2];
            emit_line(g, words, [first, place, out, second])?;
        }
        done = true;
    }
    if !done && !loud.is_empty() {
        let roll = call(cpu, g, game, RANDOM, FRAME, &[])? as u32;
        let words = loud[(roll % loud.len() as u32) as usize];
        if (words[2] as i32) < 0x68 {
            result = words[2];
            emit_line(g, words, [first, place, out, second])?;
        }
    }
    cpu.r[3] = u64::from(result);
    Ok(())
}

fn emit_line(g: &mut Guest, [w40, w44, _, w50, w58, w5c, w60, w64, w68, w6c]: [u32; 10], [first, place, out, second]: [u32; 4]) -> Result<()> {
    g.set_u32(out.wrapping_add(8), 1)?;
    for (offset, word) in [(0, w5c), (4, w60), (0xC, w6c), (0x10, w64), (0x14, w68)] {
        g.set_u32(out.wrapping_add(offset), word)?;
    }
    g.set_u32(first, w40)?;
    g.set_u32(second, w44)?;
    g.set_u32(place, w58)?;
    g.set_u32(place.wrapping_add(4), w50)?;
    g.set_u32(place.wrapping_add(8), 2)
}

/// `sub_824F8248(this, first, place, out, second)`: [`pick_line`]'s sibling over the items of
/// `[this + 0x10]` with `+0x48` clear: each is near (2) when `[[[item + 0x90] + 0x1C] + 0x60]` is
/// above `+0x74`, else 1; quiet and loud by the kind `+0x4C` as there. `first` and `second` are
/// kept in the caller's frame (`+0x1C`, `+0x34` from the entry stack pointer) and read back from
/// there. The pick's words go to `out` (the near value at `+8`), `place` (`+8` = 1 when near, else
/// 2), `first` and `second`; its kind is returned, 0x27 when nothing was picked (as is a kind 0x27).
pub(crate) fn pick_crowd_line(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, [first, place, out, second]: [u32; 4]) -> Result<()> {
    const FRAME: u32 = 0x700;
    let entry_sp = cpu.r[1] as u32;
    let (first_at, second_at) = (entry_sp.wrapping_add(0x1C), entry_sp.wrapping_add(0x34));
    g.set_u32(first_at, first)?;
    g.set_u32(second_at, second)?;
    let (mut quiet, mut loud) = (Vec::new(), Vec::new());
    let mut item = g.u32(this.wrapping_add(0x10))?;
    while item != 0 {
        if g.u8(item.wrapping_add(0x48))? == 0 {
            let owner = g.u32(item.wrapping_add(0x90))?;
            let edge = fp::load_single(g, item.wrapping_add(0x74))?;
            let state = g.u32(owner.wrapping_add(0x1C))?;
            let near = if fp::load_single(g, state.wrapping_add(0x60))? > edge { 2 } else { 1 };
            let kind = g.u32(item.wrapping_add(0x4C))?;
            let list = if (kind as i32) < 0x1E { Some(&mut quiet) } else if (kind as i32) >= 0x59 { Some(&mut loud) } else { None };
            if let Some(list) = list.filter(|list| list.len() < 10) {
                let mut words = [0u32; 11];
                for (word, offset) in words.iter_mut().zip([0x40u32, 0x4C, 0x50, 0x54, 0x58, 0x5C, 0x60, 0x64, 0, 0x6C, 0x70]) {
                    *word = if offset == 0 { near } else { g.u32(item.wrapping_add(offset))? };
                }
                list.push(words);
            }
        }
        item = g.u32(item.wrapping_add(4))?;
    }
    let mut result = 0x27;
    let mut done = false;
    let first: u32;
    let second: u32;
    if !quiet.is_empty() && (loud.is_empty() || (call(cpu, g, game, RANDOM, FRAME, &[])? as u32) % 100 < 75) {
        let roll = call(cpu, g, game, RANDOM, FRAME, &[])? as u32;
        second = g.u32(second_at)?;
        first = g.u32(first_at)?;
        let words = quiet[(roll % quiet.len() as u32) as usize];
        if words[1] != 0x27 {
            result = words[1];
            emit_crowd_line(g, words, [first, place, out, second], false)?;
        }
        done = true;
    } else {
        first = g.u32(first_at)?;
        second = g.u32(second_at)?;
    }
    if !done && !loud.is_empty() {
        let roll = call(cpu, g, game, RANDOM, FRAME, &[])? as u32;
        let words = loud[(roll % loud.len() as u32) as usize];
        if words[1] != 0x27 {
            result = words[1];
            emit_crowd_line(g, words, [first, place, out, second], true)?;
        }
    }
    cpu.r[3] = u64::from(result);
    Ok(())
}

/// The quiet and loud stores of `sub_824F8248` differ only in the order of `out + 0` and `+4`
/// against `+8` and `+0xC`.
fn emit_crowd_line(g: &mut Guest, [w40, _, w50, w54, w58, w5c, w60, w64, near, w6c, w70]: [u32; 11], [first, place, out, second]: [u32; 4], loud: bool) -> Result<()> {
    let order: [(u32, u32); 4] = if loud {
        [(4, w58), (0, w54), (8, near), (0xC, w64)]
    } else {
        [(0, w54), (4, w58), (0xC, w64), (8, near)]
    };
    for (offset, word) in order.into_iter().chain([(0x10, w5c), (0x14, w60)]) {
        g.set_u32(out.wrapping_add(offset), word)?;
    }
    g.set_u32(place, w6c)?;
    g.set_u32(place.wrapping_add(4), w70)?;
    let near = g.u32(out.wrapping_add(8))?;
    g.set_u32(first, w40)?;
    g.set_u32(second, w50)?;
    g.set_u32(place.wrapping_add(8), if near == 2 { 1 } else { 2 })
}

/// `sub_82990768(this, size)`: a block of `size` bytes (rounded up to 16; 0 for none or over
/// 0x800) from the small-block heap `this`, under its lock (`this + 8`). The size's class (table
/// `0x8307058C`) keeps 32 KB pages from `+0x40 + 8·class` (tail `+0x44`): the head page's free list
/// (`+8`) gives the block (in use `+0x10` up); a page left full is moved to the tail
/// (`sub_8298CEF8`). Else a page comes off the free pages `+0x3C` (none: 0), counted (`+0x38`, the
/// class's `+0xE8 + 4·class`, live `+0x138` and its peak `+0x13C`), headed (class size `+0xC`,
/// 0x7FE0 / aligned size blocks `+0xE`, one in use `+0x10`, first block `+0x20` at `+0x14`), put at
/// the head and its blocks chained; its first block is the result.
pub(crate) fn small_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (raw, size) = (cpu.r[3], cpu.r[4] as u32);
    let this = raw as u32;
    let rounded = size.wrapping_add(0xF) & 0xFFFF_FFF0;
    if size == 0 || rounded > 0x800 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let lock = raw.wrapping_add(8);
    call(cpu, g, game, HOSTED_ENTER, FRAME, &[lock])?;
    let class = g.u32(SIZE_CLASSES.wrapping_add((rounded.wrapping_sub(1) >> 2) & 0x3FFF_FFFC))?;
    let bin_raw = raw.wrapping_add(u64::from(class.wrapping_add(8) << 3));
    let bin = bin_raw as u32;
    let head = g.u32(bin)?;
    let free = if head == 0 { 0 } else { g.u32(head.wrapping_add(8))? };
    let block = if free != 0 {
        let page_raw = u64::from(free.wrapping_add(0x7FFF) & 0xFFFF_8000).wrapping_sub(0x8000);
        let page = page_raw as u32;
        let used = g.u16(page.wrapping_add(0x10))?.wrapping_add(1);
        g.set_u16(page.wrapping_add(0x10), used)?;
        let next = g.u32(free)?;
        g.set_u32(page.wrapping_add(8), next)?;
        if next == 0 && page != g.u32(this.wrapping_add(class << 3).wrapping_add(0x44))? {
            call(cpu, g, game, LIST_UNLINK, FRAME, &[bin_raw, page_raw])?;
            let tail = g.u32(bin.wrapping_add(4))?;
            g.set_u32(page, 0)?;
            if tail != 0 {
                let tail = g.u32(bin.wrapping_add(4))?;
                g.set_u32(page.wrapping_add(4), tail)?;
                let tail = g.u32(bin.wrapping_add(4))?;
                g.set_u32(tail, page)?;
            } else {
                g.set_u32(page.wrapping_add(4), 0)?;
                g.set_u32(bin, page)?;
            }
            g.set_u32(bin.wrapping_add(4), page)?;
        }
        free
    } else {
        new_page(g, this, bin, class)?
    };
    call(cpu, g, game, HOSTED_LEAVE, FRAME, &[lock])?;
    cpu.r[3] = u64::from(block);
    Ok(())
}

/// [`small_block`] without a free block: a page from the free pages, set up and chained; its first
/// block, or 0 when there is no page.
fn new_page(g: &mut Guest, this: u32, bin: u32, class: u32) -> Result<u32> {
    let page = g.u32(this.wrapping_add(0x3C))?;
    let step = g.u32(CLASS_SIZES.wrapping_add(class << 2))?.wrapping_add(0xF) & 0xFFFF_FFF0;
    let blocks = 0x7FE0u32.checked_div(step).unwrap_or(0);
    if page == 0 {
        return Ok(0);
    }
    let next = g.u32(page)?;
    let pages = g.u32(this.wrapping_add(0x38))?.wrapping_add(1);
    g.set_u32(this.wrapping_add(0x3C), next)?;
    g.set_u32(this.wrapping_add(0x38), pages)?;
    let per_class = this.wrapping_add(class.wrapping_add(0x3A) << 2);
    let count = g.u32(per_class)?.wrapping_add(1);
    g.set_u32(per_class, count)?;
    let peak = g.u32(this.wrapping_add(0x13C))?;
    let live = g.u32(this.wrapping_add(0x138))?.wrapping_add(1);
    g.set_u32(this.wrapping_add(0x138), live)?;
    if live > peak {
        g.set_u32(this.wrapping_add(0x13C), live)?;
    }
    let class_size = g.u32(CLASS_SIZES.wrapping_add(class << 2))?;
    g.set_u16(page.wrapping_add(0xE), blocks as u16)?;
    g.set_u16(page.wrapping_add(0x10), 1)?;
    g.set_u32(page.wrapping_add(0x14), page.wrapping_add(0x20))?;
    g.set_u16(page.wrapping_add(0xC), class_size as u16)?;
    let head = g.u32(bin)?;
    g.set_u32(page.wrapping_add(4), 0)?;
    if head != 0 {
        g.set_u32(page, head)?;
        let head = g.u32(bin)?;
        g.set_u32(head.wrapping_add(4), page)?;
    } else {
        g.set_u32(page, 0)?;
        g.set_u32(bin.wrapping_add(4), page)?;
    }
    g.set_u32(bin, page)?;
    let first = g.u32(page.wrapping_add(0x14))?;
    let mut at = step.wrapping_add(first);
    g.set_u32(page.wrapping_add(8), at)?;
    for _ in 0..blocks.wrapping_sub(2) {
        let next = step.wrapping_add(at);
        g.set_u32(at, next)?;
        at = next;
    }
    g.set_u32(at, 0)?;
    Ok(first)
}

/// `sub_82A78340(this, from)`: pack the settings `from` into the record `[this]`: bytes of
/// the words at `+0`, `+4`, `+8`, `+0x14`, `+0x34`, `+0x38`, `+0x3C`, `+0xC`, `+0x10`, `+0x18`, `+0x1C`,
/// `+0x20`, `+0x24`, `+0x28`; the singles `+0x2C`, `+0x30` copied; the flags `+0x40..=+0x44` as 0/1
/// (`+0x43` inverted); `+0x1B` = 0, `+0x1C` = 1. A leaf; r3 is left holding the record.
pub(crate) fn pack_settings(cpu: &mut Cpu, g: &mut Guest, this: u32, from: u32) -> Result<()> {
    let first = g.u32(from)?;
    let out = g.u32(this)?;
    let at = |offset: u32| out.wrapping_add(offset);
    let field = |offset: u32| from.wrapping_add(offset);
    g.set_u8(at(8), first as u8)?;
    for (to, offset) in [(9, 4), (0xA, 8)] {
        let value = g.u32(field(offset))?;
        g.set_u8(at(to), value as u8)?;
    }
    let clear = u8::from(g.u8(field(0x43))? == 0);
    g.set_u8(at(0xB), clear)?;
    for (to, offset) in [(0xC, 0x14), (0xD, 0x34), (0xE, 0x38)] {
        let value = g.u32(field(offset))?;
        g.set_u8(at(to), value as u8)?;
    }
    for (to, offset) in [(0xF, 0x40), (0x10, 0x42)] {
        let value = u8::from(g.u8(field(offset))? != 0);
        g.set_u8(at(to), value)?;
    }
    for (to, offset) in [(0x11, 0x3C), (0x14, 0xC), (0x12, 0x10), (0x15, 0x18), (0x13, 0x1C), (0x19, 0x20), (0x18, 0x24), (0x17, 0x28)] {
        let value = g.u32(field(offset))?;
        g.set_u8(at(to), value as u8)?;
    }
    for (to, offset) in [(0, 0x2C), (4, 0x30)] {
        let value = g.u32(field(offset))?;
        g.set_u32(at(to), value)?;
    }
    let value = u8::from(g.u8(field(0x41))? != 0);
    g.set_u8(at(0x16), value)?;
    let last = u8::from(g.u8(field(0x44))? != 0);
    g.set_u8(at(0x1B), 0)?;
    g.set_u32(at(0x1C), 1)?;
    g.set_u8(at(0x1A), last)?;
    cpu.r[3] = u64::from(out);
    Ok(())
}

/// `sub_82B0EF70(node, anchor)`: EASTL's `RBTreeErase`. Nodes link right `+0`, left `+4` and
/// parent `+8`, colour `+0xC` (0 red, 1 black); the anchor keeps the rightmost (`+0`), leftmost
/// (`+4`) and root (`+8`). `node` is unlinked (its successor takes its place when it has two
/// children), then the tree is rebalanced with the rotations (`sub_82B0ECE0` left,
/// `sub_82B0ED60` right; each returns the new root).
pub(crate) fn tree_erase(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, node: u32, anchor: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let root_at = anchor.wrapping_add(8);
    let left = g.u32(node.wrapping_add(4))?;
    let mut successor = node;
    let child;
    if left == 0 {
        child = g.u32(node)?;
    } else if g.u32(node)? == 0 {
        child = left;
    } else {
        successor = g.u32(node)?;
        loop {
            let next = g.u32(successor.wrapping_add(4))?;
            if next == 0 {
                break;
            }
            successor = next;
        }
        child = g.u32(successor)?;
    }
    let mut parent;
    if successor != node {
        let node_left = g.u32(node.wrapping_add(4))?;
        g.set_u32(node_left.wrapping_add(8), successor)?;
        let node_left = g.u32(node.wrapping_add(4))?;
        g.set_u32(successor.wrapping_add(4), node_left)?;
        if successor == g.u32(node)? {
            parent = successor;
        } else {
            parent = g.u32(successor.wrapping_add(8))?;
            if child != 0 {
                g.set_u32(child.wrapping_add(8), parent)?;
            }
            g.set_u32(parent.wrapping_add(4), child)?;
            let node_right = g.u32(node)?;
            g.set_u32(successor, node_right)?;
            let node_right = g.u32(node)?;
            g.set_u32(node_right.wrapping_add(8), successor)?;
        }
        replace_child(g, node, successor, root_at)?;
        let node_parent = g.u32(node.wrapping_add(8))?;
        g.set_u32(successor.wrapping_add(8), node_parent)?;
        let (theirs, ours) = (g.u8(successor.wrapping_add(0xC))?, g.u8(node.wrapping_add(0xC))?);
        g.set_u8(successor.wrapping_add(0xC), ours)?;
        g.set_u8(node.wrapping_add(0xC), theirs)?;
    } else {
        parent = g.u32(node.wrapping_add(8))?;
        if child != 0 {
            g.set_u32(child.wrapping_add(8), parent)?;
        }
        replace_child(g, node, child, root_at)?;
        // The new leftmost and rightmost: the extreme of the child, or the parent.
        for (end, toward, away) in [(4u32, 0u32, 4u32), (0, 4, 0)] {
            if node != g.u32(anchor.wrapping_add(end))? {
                continue;
            }
            let value = if g.u32(node.wrapping_add(toward))? != 0 {
                let mut at = child;
                loop {
                    let next = g.u32(at.wrapping_add(away))?;
                    if next == 0 {
                        break;
                    }
                    at = next;
                }
                at
            } else {
                g.u32(node.wrapping_add(8))?
            };
            g.set_u32(anchor.wrapping_add(end), value)?;
        }
    }
    if g.u8(node.wrapping_add(0xC))? != 1 {
        return Ok(());
    }
    let mut x = child;
    if x != g.u32(root_at)? {
        while black(g, x)? {
            // `near` is the side x is on (+4 left), `far` the other.
            let (near, far, toward, back) = if x == g.u32(parent.wrapping_add(4))? {
                (4u32, 0u32, ROTATE_LEFT, ROTATE_RIGHT)
            } else {
                (0, 4, ROTATE_RIGHT, ROTATE_LEFT)
            };
            let mut sibling = g.u32(parent.wrapping_add(far))?;
            if g.u8(sibling.wrapping_add(0xC))? == 0 {
                g.set_u8(sibling.wrapping_add(0xC), 1)?;
                g.set_u8(parent.wrapping_add(0xC), 0)?;
                rotate(cpu, g, game, toward, parent, root_at, FRAME)?;
                sibling = g.u32(parent.wrapping_add(far))?;
            }
            let inner = g.u32(sibling.wrapping_add(near))?;
            if black(g, inner)? && black(g, g.u32(sibling.wrapping_add(far))?)? {
                g.set_u8(sibling.wrapping_add(0xC), 0)?;
                x = parent;
                let root = g.u32(root_at)?;
                parent = g.u32(parent.wrapping_add(8))?;
                if x == root {
                    break;
                }
                continue;
            }
            if black(g, g.u32(sibling.wrapping_add(far))?)? {
                g.set_u8(inner.wrapping_add(0xC), 1)?;
                g.set_u8(sibling.wrapping_add(0xC), 0)?;
                rotate(cpu, g, game, back, sibling, root_at, FRAME)?;
                sibling = g.u32(parent.wrapping_add(far))?;
            }
            let colour = g.u8(parent.wrapping_add(0xC))?;
            g.set_u8(sibling.wrapping_add(0xC), colour)?;
            g.set_u8(parent.wrapping_add(0xC), 1)?;
            let outer = g.u32(sibling.wrapping_add(far))?;
            if outer != 0 {
                g.set_u8(outer.wrapping_add(0xC), 1)?;
            }
            rotate(cpu, g, game, toward, parent, root_at, FRAME)?;
            break;
        }
    }
    if x != 0 {
        g.set_u8(x.wrapping_add(0xC), 1)?;
    }
    Ok(())
}

/// A null node counts as black.
fn black(g: &Guest, node: u32) -> Result<bool> {
    Ok(node == 0 || g.u8(node.wrapping_add(0xC))? == 1)
}

/// Point whatever pointed at `node` (the root, or its parent's left or right) at `to`.
fn replace_child(g: &mut Guest, node: u32, to: u32, root_at: u32) -> Result<()> {
    if node == g.u32(root_at)? {
        return g.set_u32(root_at, to);
    }
    let parent = g.u32(node.wrapping_add(8))?;
    let side = if node == g.u32(parent.wrapping_add(4))? { 4 } else { 0 };
    g.set_u32(parent.wrapping_add(side), to)
}

/// One of the tree's rotations about `at`; the new root it returns goes to the anchor.
fn rotate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, which: u32, at: u32, root_at: u32, frame: u32) -> Result<()> {
    let root = g.u32(root_at)?;
    let root = call(cpu, g, game, which, frame, &[u64::from(at), u64::from(root)])?;
    g.set_u32(root_at, root as u32)
}

/// Take the free block `node` out of its list (links `+8`, `+0xC`) when both neighbours point
/// back at it; a list left empty under 0x80 units flips its bit in the heap's bitmap (`+0x160`).
/// A block flagged 4 gets the freed pattern over its body (`sub_82F9D364`; 4 bytes less when
/// flagged 2).
fn take_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap: u32, node: u64, frame: u32) -> Result<()> {
    let at = node as u32;
    let prev = g.u32(at.wrapping_add(0xC))?;
    let next = g.u32(at.wrapping_add(8))?;
    let link = g.u32(prev)?;
    if link == g.u32(next.wrapping_add(4))? && link == at.wrapping_add(8) {
        g.set_u32(prev, next)?;
        g.set_u32(next.wrapping_add(4), prev)?;
        if next == prev {
            let size = u32::from(g.u16(at)?);
            if size < 0x80 {
                let word = heap.wrapping_add(((size >> 5) + 0x58) << 2);
                let bits = g.u32(word)?;
                g.set_u32(word, (1 << (size & 0x1F)) ^ bits)?;
            }
        }
    }
    let flags = g.u8(at.wrapping_add(5))?;
    if flags & 4 != 0 {
        let mut length = u64::from(u32::from(g.u16(at)?) << 4).wrapping_sub(0x18);
        if flags & 2 != 0 && (length as u32) > 4 {
            length = length.wrapping_sub(4);
        }
        call(cpu, g, game, FILL, frame, &[node.wrapping_add(0x18), length, FREED])?;
    }
    Ok(())
}

/// `sub_82EE2E40(heap, block, units, listed)`: merge the free `block` (`[units]` 16-byte units)
/// with the free block before it (by `+2`) and then the one after, each while the sum stays within
/// 0xF000 units and the neighbour is free (`+5` bit 0 clear) and inside the segment (flag 0x10
/// marks the last). Merged blocks leave their lists (`block`'s own only when `listed`), the heap's
/// free count `+0x30` drops by their sizes and `[units]` grows; the survivor's size, the next
/// block's previous size and the segment's last block (`+0x40`) follow. Returns the merged block.
pub(crate) fn merge_free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (heap, block, units_at, mut listed) = (cpu.r[3] as u32, cpu.r[4], cpu.r[5] as u32, cpu.r[6] as u32);
    let free_at = heap.wrapping_add(0x30);
    let mut merged = block;
    let before = block.wrapping_sub(u64::from(u32::from(g.u16((block as u32).wrapping_add(2))?) << 4));
    let (b, p) = (block as u32, before as u32);
    if p != b && g.u8(p.wrapping_add(5))? & 1 == 0 && u32::from(g.u16(p)?).wrapping_add(g.u32(units_at)?) <= 0xF000 {
        if listed != 0 {
            take_free(cpu, g, game, heap, block, FRAME)?;
            let size = u32::from(g.u16(b)?);
            listed = 0;
            let free = g.u32(free_at)?;
            g.set_u32(free_at, free.wrapping_sub(size))?;
        }
        take_free(cpu, g, game, heap, before, FRAME)?;
        absorb(g, heap, before, block, units_at)?;
        merged = before;
    }
    let m = merged as u32;
    if g.u8(m.wrapping_add(5))? & 0x10 == 0 {
        let units = g.u32(units_at)?;
        let after = u64::from(units << 4).wrapping_add(merged);
        let a = after as u32;
        if g.u8(a.wrapping_add(5))? & 1 == 0 && u32::from(g.u16(a)?).wrapping_add(units) <= 0xF000 {
            if listed != 0 {
                take_free(cpu, g, game, heap, merged, FRAME)?;
                let size = u32::from(g.u16(m)?);
                let free = g.u32(free_at)?;
                g.set_u32(free_at, free.wrapping_sub(size))?;
            }
            let last = g.u8(a.wrapping_add(5))? & 0x10;
            g.set_u8(m.wrapping_add(5), last)?;
            if last != 0 {
                set_segment_last(g, heap, m)?;
            }
            take_free(cpu, g, game, heap, after, FRAME)?;
            let units = g.u32(units_at)?;
            let size = u32::from(g.u16(a)?);
            g.set_u32(units_at, size.wrapping_add(units))?;
            let size = u32::from(g.u16(a)?);
            let free = g.u32(free_at)?;
            g.set_u32(free_at, free.wrapping_sub(size))?;
            close_block(g, m, units_at)?;
        }
    }
    cpu.r[3] = merged;
    Ok(())
}

/// The first merge of [`merge_free`]: `before` takes `block`'s last flag and size.
fn absorb(g: &mut Guest, heap: u32, before: u64, block: u64, units_at: u32) -> Result<()> {
    let (p, b) = (before as u32, block as u32);
    let last = g.u8(b.wrapping_add(5))? & 0x10;
    g.set_u8(p.wrapping_add(5), last)?;
    if last != 0 {
        set_segment_last(g, heap, p)?;
    }
    let size = u32::from(g.u16(p)?);
    let units = g.u32(units_at)?;
    g.set_u32(units_at, size.wrapping_add(units))?;
    let free = g.u32(heap.wrapping_add(0x30))?;
    let size = u32::from(g.u16(p)?);
    g.set_u32(heap.wrapping_add(0x30), free.wrapping_sub(size))?;
    close_block(g, p, units_at)
}

/// The segment (`[heap + 4·(segment byte + 0x18)]`) of `block` takes it as its last (`+0x40`).
fn set_segment_last(g: &mut Guest, heap: u32, block: u32) -> Result<()> {
    let index = u32::from(g.u8(block.wrapping_add(4))?);
    let segment = g.u32(heap.wrapping_add((index + 0x18) << 2))?;
    g.set_u32(segment.wrapping_add(0x40), block)
}

/// `block`'s size becomes `[units]`, and unless it is its segment's last, so does the next block's
/// previous size.
fn close_block(g: &mut Guest, block: u32, units_at: u32) -> Result<()> {
    let units = g.u32(units_at)?;
    let last = g.u8(block.wrapping_add(5))? & 0x10;
    g.set_u16(block, units as u16)?;
    if last == 0 {
        let units = g.u32(units_at)?;
        g.set_u16(block.wrapping_add(units << 4).wrapping_add(2), units as u16)?;
    }
    Ok(())
}

/// `sub_82EE39A8(heap, block, index, owner, first, end, limit)` (r3..r9): open the VM heap's
/// segment `index` (`[heap + 4·(index + 0x18)]`) in the header `block` over the reserved range
/// `[first, limit)`, committed to `end` (kept in the caller's frame, entry stack pointer + 0x3C).
/// When the first cell (`block + 0x57`, 16-aligned) does not fit, more is committed
/// (`sub_82F9D224`, MEM_COMMIT|0x60000000 read-write, the heap's `+0x590`); 0 when that fails or
/// the reserve is too small. The header takes the previous size (the heap's own `+0` when `heap` is
/// `first`), the cell's offset, the index, owner, heap, range and page counts; the uncommitted
/// pages go to the free ranges (`sub_82EE2A90`), the cell becomes the segment's last block and the
/// committed units are freed into it (`sub_82EE3248`). Returns 1.
pub(crate) fn open_segment(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let (heap, block, index, owner) = (cpu.r[3], cpu.r[4], cpu.r[5] as u8, cpu.r[6] as u32);
    let (first, mut end, limit) = (cpu.r[7], cpu.r[8], cpu.r[9] as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (size_at, base_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0xEC));
    let (h, b) = (heap as u32, block as u32);
    g.set_u32(base_at, end as u32)?;
    let pages = (limit.wrapping_sub(first as u32) as i32) / 0x10000;
    let previous = if h == first as u32 { g.u16(h)? } else { 0 };
    let cell = b.wrapping_add(0x57) & 0xFFFF_FFF0;
    let offset = ((cell.wrapping_sub(b) as i32) >> 4) as u16;
    let past = cell.wrapping_add(0x10);
    if past >= end as u32 {
        if past >= limit {
            cpu.r[3] = 0;
            return Ok(());
        }
        let kind = g.u32(h.wrapping_add(0x590))?;
        g.set_u32(size_at, cell.wrapping_sub(end as u32).wrapping_add(0x10))?;
        let status = call(cpu, g, game, ALLOCATE, FRAME, &[u64::from(base_at), u64::from(size_at), 0x6000_1000, 4, u64::from(kind)])?;
        if (status as i32) < 0 {
            cpu.r[3] = 0;
            return Ok(());
        }
        end = u64::from(g.u32(size_at)?) + u64::from(g.u32(base_at)?);
        g.set_u32(base_at, end as u32)?;
    }
    let tail = (limit.wrapping_sub(end as u32) as i32) / 0x10000;
    g.set_u16(b.wrapping_add(2), previous)?;
    g.set_u16(b, offset)?;
    g.set_u8(b.wrapping_add(4), index)?;
    g.set_u32(b.wrapping_add(0x14), owner)?;
    g.set_u32(b.wrapping_add(0x18), h)?;
    g.set_u32(b.wrapping_add(0x20), first as u32)?;
    g.set_u32(b.wrapping_add(0x28), cell)?;
    g.set_u8(b.wrapping_add(5), 1)?;
    g.set_u32(b.wrapping_add(0x10), 0xFFEE_FFEE)?;
    g.set_u32(b.wrapping_add(0x2C), ((pages as u32) << 16).wrapping_add(first as u32))?;
    g.set_u32(b.wrapping_add(0x24), pages as u32)?;
    g.set_u32(b.wrapping_add(0x30), tail as u32)?;
    if tail != 0 {
        call(cpu, g, game, FREE_RANGE, FRAME, &[block, end, u64::from((tail as u32) << 16)])?;
        end = u64::from(g.u32(base_at)?);
    }
    g.set_u32(h.wrapping_add((u32::from(index) + 0x18) << 2), b)?;
    let offset = g.u16(b)?;
    g.set_u8(cell.wrapping_add(5), 0x10)?;
    g.set_u32(b.wrapping_add(0x40), cell)?;
    g.set_u8(cell.wrapping_add(4), index)?;
    g.set_u16(cell.wrapping_add(2), offset)?;
    let units = i64::from(((end as u32).wrapping_sub(cell) as i32) >> 4) as u64;
    call(cpu, g, game, FREE_UNITS, FRAME, &[heap, u64::from(cell), units])?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82EE3D50(heap, block, units)`: free `units` units at `block`, decommitting the whole
/// 64 KB pages inside them (`sub_82F9D0E4`, MEM_DECOMMIT) unless the heap keeps its memory
/// (`+0x584`). A cell is taken from the segment's pool (`sub_82EE28B8`) and put back so that the
/// range can be recorded (`sub_82EE2A90`); the segment's `+0x30` counts the pages. The pieces
/// before and after the pages (one unit grows to a page and one) become free blocks in their
/// lists, or the neighbours' links are fixed up. Without pages, a cell or the decommit, the units
/// are just freed (`sub_82EE3248`).
pub(crate) fn decommit_units(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (heap, block, units) = (cpu.r[3], cpu.r[4], cpu.r[5]);
    if g.u32((heap as u32).wrapping_add(0x584))? == 0 && decommit(cpu, g, game, heap as u32, block as u32, units as u32)? {
        return Ok(());
    }
    call(cpu, g, game, FREE_UNITS, 0xD0, &[heap, block, units])?;
    Ok(())
}

/// [`decommit_units`]'s work; false when it falls back to freeing the units.
fn decommit(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, heap: u32, block: u32, units: u32) -> Result<bool> {
    const FRAME: u32 = 0xD0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (size_at, base_at) = (sp.wrapping_add(0x50), sp.wrapping_add(0x54));
    let mut base = block.wrapping_add(0xFFFF) & 0xFFFF_0000;
    let segment = g.u32(heap.wrapping_add((u32::from(g.u8(block.wrapping_add(4))?) + 0x18) << 2))?;
    let mut head = ((base.wrapping_sub(block) as i32) >> 4) as u32 & 0xFFFF;
    let mut before = 0;
    g.set_u32(base_at, base)?;
    if head == 1 {
        base = base.wrapping_add(0x10000);
        head = 0x1001;
        g.set_u32(base_at, base)?;
    } else {
        let previous = u32::from(g.u16(block.wrapping_add(2))?);
        if previous != 0 && base == block {
            before = block.wrapping_sub(previous << 4);
        }
    }
    let end = (units << 4).wrapping_add(block);
    let mut last = end & 0xFFFF_0000;
    let mut tail = ((end.wrapping_sub(last) as i32) >> 4) as u32 & 0xFFFF;
    let mut after = 0;
    if tail == 1 {
        tail = 0x1001;
        last = last.wrapping_sub(0x10000);
    } else if tail == 0 && g.u8(block.wrapping_add(5))? & 0x10 == 0 {
        after = end;
    }
    let tail_bytes = (tail << 4) & 0x000F_FFF0;
    let tail_block = end.wrapping_sub(tail_bytes);
    let size = if last > base { last.wrapping_sub(base) } else { 0 };
    g.set_u32(size_at, size)?;
    if size == 0 {
        return Ok(false);
    }
    let cell = call(cpu, g, game, POOL_CELL, FRAME, &[u64::from(segment)])? as u32;
    if cell == 0 {
        return Ok(false);
    }
    let kind = g.u32(heap.wrapping_add(0x590))?;
    let status = call(cpu, g, game, DECOMMIT, FRAME, &[u64::from(base_at), u64::from(size_at), 0x4000, u64::from(kind)])?;
    let pool = g.u32(segment.wrapping_add(0x18))?;
    let free = g.u32(pool.wrapping_add(0x4C))?;
    g.set_u32(cell, free)?;
    let pool = g.u32(segment.wrapping_add(0x18))?;
    g.set_u32(pool.wrapping_add(0x4C), cell)?;
    g.set_u32(cell.wrapping_add(4), 0)?;
    g.set_u32(cell.wrapping_add(8), 0)?;
    if (status as i32) < 0 {
        return Ok(false);
    }
    let (size, base) = (g.u32(size_at)?, g.u32(base_at)?);
    call(cpu, g, game, FREE_RANGE, FRAME, &[u64::from(segment), u64::from(base), u64::from(size)])?;
    let pages = g.u32(size_at)? >> 16;
    let counted = g.u32(segment.wrapping_add(0x30))?;
    g.set_u32(segment.wrapping_add(0x30), pages.wrapping_add(counted))?;
    let free_at = heap.wrapping_add(0x30);
    if head != 0 {
        g.set_u16(block, head as u16)?;
        g.set_u8(block.wrapping_add(5), 0x10)?;
        let free = g.u32(free_at)?;
        g.set_u32(free_at, head.wrapping_add(free))?;
        g.set_u32(segment.wrapping_add(0x40), block)?;
        let flags = g.u8(block.wrapping_add(5))? & 0xF8;
        g.set_u8(block.wrapping_add(5), flags)?;
        link_free(g, heap, block, head)?;
    } else if before != 0 {
        let flags = g.u8(before.wrapping_add(5))? | 0x10;
        g.set_u8(before.wrapping_add(5), flags)?;
        g.set_u32(segment.wrapping_add(0x40), before)?;
    } else {
        let last_block = g.u32(segment.wrapping_add(0x40))?;
        let base = g.u32(base_at)?;
        if last_block >= base && last_block < g.u32(size_at)?.wrapping_add(base) {
            let start = g.u32(segment.wrapping_add(0x28))?;
            g.set_u32(segment.wrapping_add(0x40), start)?;
        }
    }
    if tail != 0 {
        let next = tail_bytes.wrapping_add(tail_block);
        g.set_u16(tail_block.wrapping_add(2), 0)?;
        let index = g.u8(segment.wrapping_add(4))?;
        g.set_u8(tail_block.wrapping_add(5), 0)?;
        g.set_u8(tail_block.wrapping_add(4), index)?;
        g.set_u16(tail_block, tail as u16)?;
        g.set_u16(next.wrapping_add(2), tail as u16)?;
        let flags = g.u8(tail_block.wrapping_add(5))? & 0xF8;
        g.set_u8(tail_block.wrapping_add(5), flags)?;
        link_free(g, heap, tail_block, tail)?;
        let free = g.u32(free_at)?;
        g.set_u32(free_at, tail.wrapping_add(free))?;
    } else if after != 0 {
        g.set_u16(after.wrapping_add(2), 0)?;
    }
    Ok(true)
}

/// Put the free block `node` of `size` units into its list: under 0x80 units at the tail of list
/// `heap + 0x180 + 8·size` (setting the size's bit in the bitmap `heap + 0x160` when the list was
/// empty), else before the first block of at least its size in the sorted list at `heap + 0x180`.
fn link_free(g: &mut Guest, heap: u32, node: u32, size: u32) -> Result<()> {
    let list = if size < 0x80 {
        let list = heap.wrapping_add((size + 0x30) << 3);
        if g.u32(list)? == list {
            let units = u32::from(g.u16(node)?);
            let word = heap.wrapping_add(((units >> 5) + 0x58) << 2);
            let bits = g.u32(word)?;
            g.set_u32(word, (1 << (units & 0x1F)) | bits)?;
        }
        list
    } else {
        let sorted = heap.wrapping_add(0x180);
        let mut at = g.u32(sorted)?;
        while at != sorted && size > u32::from(g.u16(at.wrapping_sub(8))?) {
            at = g.u32(at)?;
        }
        at
    };
    let prev = g.u32(list.wrapping_add(4))?;
    let link = node.wrapping_add(8);
    g.set_u32(node.wrapping_add(8), list)?;
    g.set_u32(node.wrapping_add(0xC), prev)?;
    g.set_u32(prev, link)?;
    g.set_u32(list.wrapping_add(4), link)
}
