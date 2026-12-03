//! Splice-sample voice groups: a group (`+0x54` its definition, `+4..` one slot per voice, `+0x58`
//! its level) picks samples from the definition's tables and makes a voice for each; a voice
//! (`+0x58` its sample record) waits out its delay, then is queued on the grain system
//! (`[0x83084348]`) and ticks its gain, pitch and pan modules until its sample ends.

use super::{call, objects};
use crate::fp::{self, div_single, fmadd_single, fmsub_single, load_single, mul_single, nmsub_single, store_single, sub_single, word_to_single};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// The grain system: the queue of started voices and the owner of the voice slots' modules.
const GRAINS: u32 = 0x8308_4348;
/// The object whose lock a voice tick holds.
const GRAIN_SYSTEM: u32 = 0x8307_762C;
const RAND: u32 = 0x82F4_EAF0;
const POW: u32 = 0x82F5_2640;
const PICK: u32 = 0x8297_6DD8;
const QUEUE: u32 = 0x8297_5668;
const SETTLE: u32 = 0x8297_5F40;
const FADE: u32 = 0x8297_6CF0;
const FADE_CURVE: u32 = 0x8297_6FF0;
const MAKE_VOICES: u32 = 0x8297_57D0;
const START_VOICE: u32 = 0x8297_5CC8;
const TICK_VOICE: u32 = 0x8297_6860;
/// 1/32768: a `rand()` draw scaled to 0..1.
const INV: u32 = 0x8231_BB94;
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const MINUS_ONE: u32 = 0x8216_DEE0;
const TWO: u32 = 0x8206_0C50;
const FOUR: u32 = 0x8225_7308;
const HALF: u32 = 0x8209_975C;
/// 0.16 s: how long a voice outlives its sample's end.
const TAIL: u32 = 0x8209_8E40;
/// The double 2.0 the shuffle refill raises.
const TWO_DOUBLE: u32 = 0x822F_89F0;
/// The heap manager (see [`super::heaps`]); a group's first voice sets it up inline.
const MANAGER: u32 = 0x830C_FEEC;
const MANAGER_BLOCK: u32 = 0x830C_FE80;
const MANAGER_CLASS: u32 = 0x8231_77A8;
const VOICE_HEAP: u32 = 0x8303_6220;
const VOICE_CLASS: u32 = 0x8231_7184;
/// "SpliceSample", the tag of a voice's allocation.
const SPLICE_SAMPLE: u64 = 0x8216_3FC8;

fn draw(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<f64> {
    let value = call(cpu, g, game, RAND, frame, &[])? as u32;
    Ok(mul_single(word_to_single(value), load_single(g, INV)?))
}

/// `sub_82976DD8(count, mode, state)`: the next of `count` (its low byte) entries: 0 when there is
/// one; mode 0 at random; mode 2 shuffled in two halves, the state word holding the half (bit 0)
/// and a mask of its entries not yet picked (high half), refilled with `pow(2, size) - 1`; any
/// other mode the next in order, the state the last pick. Returns the pick's low byte.
pub(crate) fn pick(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, count: u64, mode: u64, state: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let count = (count & 0xFF) as u32;
    if count == 1 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let picked = match mode as i32 {
        0 => {
            let scaled = mul_single(draw(cpu, g, game, FRAME)?, word_to_single(count));
            fp::fctiwz_low_word(scaled)
        }
        2 => shuffled(cpu, g, game, count, state, FRAME)?,
        _ => {
            let next = g.u32(state)?.wrapping_add(1);
            // divw by zero is 0 in the guest (the `twi` before it only warns).
            let quotient = if count == 0 { 0 } else { (next as i32 / count as i32) as u32 };
            let remainder = next.wrapping_sub(quotient.wrapping_mul(count));
            g.set_u32(state, remainder)?;
            remainder
        }
    };
    cpu.r[3] = u64::from(picked & 0xFF);
    Ok(())
}

fn shuffled(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, count: u32, state: u32, frame: u32) -> Result<u32> {
    let half = g.u32(state)? & 1;
    let mask = u32::from(g.u16(state)?);
    let base = count >> 1;
    let size = base + (half & count & 1);
    let roll = draw(cpu, g, game, frame)?;
    if size == 0 {
        return Ok(0);
    }
    let start = fp::fctiwz_low_word(mul_single(roll, word_to_single(size + 1)));
    for i in 0..size {
        let slot = i.wrapping_add(start) % size;
        // slw: the low six bits of the amount; 32 and up shift everything out.
        let bit = if slot & 0x3F < 32 { 1u32 << (slot & 0x3F) } else { 0 };
        if bit & mask == 0 {
            continue;
        }
        let picked = half * base + slot;
        let (mut mask, mut half) = (mask & !bit, half);
        if mask == 0 {
            half = u32::from(half == 0);
            let size = base + (half & count & 1);
            cpu.f[1] = fp::load_double(g, TWO_DOUBLE)?;
            cpu.f[2] = fp::frsp(fp::fcfid(i64::from(size)));
            // shortcut: the CRT pow still runs as original code; port it with an oracle test before the interpreter goes.
            call(cpu, g, game, POW, frame, &[])?;
            mask = (fp::fctidz(fp::frsp(cpu.f[1])) as u32).wrapping_sub(1);
        }
        g.set_u32(state, (mask << 16) | half)?;
        return Ok(picked);
    }
    Ok(0)
}

/// Queue a voice's start on the grain system ([`objects::queue_graph`]): the message at `message`
/// in the caller's frame is `{group, voice, kind byte, params[0..6]}`; the kind's word keeps the
/// frame's other three bytes.
fn queue_start(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, voice: u32, group: u64, params: u32, message: u32, frame: u32) -> Result<()> {
    let record = g.u32(voice.wrapping_add(0x58))?;
    g.set_u32(message, group as u32)?;
    g.set_u32(message.wrapping_add(4), voice)?;
    let kind = g.u8(record.wrapping_add(0x3C))?;
    g.set_u8(message.wrapping_add(8), kind)?;
    for k in 0..6 {
        let word = g.u32(params.wrapping_add(4 * k))?;
        g.set_u32(message.wrapping_add(0xC + 4 * k), word)?;
    }
    let grains = g.u32(GRAINS)?;
    call(cpu, g, game, QUEUE, frame, &[u64::from(grains), u64::from(message)]).map(drop)
}

/// `sub_82976CF0(voice, gain)`: scale `*gain` by the voice's fade: in while its time (`+0x54`) is
/// before the record's fade-in end (`+0x20`, from `+0x18`), out once past the fade-out start
/// (`+0x24`, to `+0x1C`); the curve is the low nibble of the record's `+0x28`
/// (`sub_82976FF0`).
pub(crate) fn fade(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, voice: u32, gain: u32) -> Result<()> {
    let record = g.u32(voice.wrapping_add(0x58))?;
    let zero = load_single(g, ZERO)?;
    let fade_in = load_single(g, record.wrapping_add(0x20))?;
    let time = load_single(g, voice.wrapping_add(0x54))?;
    let (kind, x) = if fade_in != zero && time < fade_in {
        let start = load_single(g, record.wrapping_add(0x18))?;
        let kind = g.u8(record.wrapping_add(0x28))? & 0xF;
        let end = load_single(g, record.wrapping_add(0x20))?;
        (kind, div_single(sub_single(time, start), sub_single(end, start)))
    } else {
        let fade_out = load_single(g, record.wrapping_add(0x24))?;
        if fade_out == zero || !(time > fade_out) {
            return Ok(());
        }
        let record = g.u32(voice.wrapping_add(0x58))?;
        let fade_out = load_single(g, record.wrapping_add(0x24))?;
        let kind = g.u8(record.wrapping_add(0x28))? & 0xF;
        let end = load_single(g, record.wrapping_add(0x1C))?;
        let one = load_single(g, ONE)?;
        (kind, sub_single(one, div_single(sub_single(time, fade_out), sub_single(end, fade_out))))
    };
    cpu.f[1] = x;
    call(cpu, g, game, FADE_CURVE, 0x60, &[u64::from(kind)])?;
    let scaled = mul_single(cpu.f[1], load_single(g, gain)?);
    store_single(g, gain, scaled)
}

/// `sub_82976860(voice, group, params)`: one tick of a voice. While it waits (`+0x50` above 0)
/// count the delay down by `params[3]` and queue its start once it runs out. A playing voice
/// (state `+0x4C` 3) advances its time by `+0x48` times `params[3]` and, under the grain system's
/// lock, either finishes (its sample's length over its rate `+0x40`, plus 0.16 s, is past, or the
/// group's `+0x47` is 2) or posts each module's value that changed: `+0x18` gets record `+0x10`
/// times `params[4]` plus `params[2]`, `+0x10` record `+0xC` times `params[5]` clamped to
/// 0.5..=2, `+0xC` the rate times `params[1]`, `+0x14` the faded gain.
pub(crate) fn tick_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, voice: u32, group: u64, params: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    for k in 0..6 {
        let word = g.u32(params.wrapping_add(4 * k))?;
        g.set_u32(local.wrapping_add(4 * k), word)?;
    }
    let zero = load_single(g, ZERO)?;
    let at = |offset: u32| voice.wrapping_add(offset);
    let delay = load_single(g, at(0x50))?;
    if delay > zero {
        let left = sub_single(delay, load_single(g, local.wrapping_add(0xC))?);
        store_single(g, at(0x50), left)?;
        if left > zero {
            return Ok(());
        }
        return queue_start(cpu, g, game, voice, group, params, local, FRAME);
    }
    if g.u32(at(0x4C))? != 3 {
        return Ok(());
    }
    let record = g.u32(at(0x58))?;
    let rate = load_single(g, at(0x48))?;
    let dt = load_single(g, local.wrapping_add(0xC))?;
    let time = fmadd_single(rate, dt, load_single(g, at(0x54))?);
    let p = |g: &Guest, k: u32| load_single(g, local.wrapping_add(4 * k));
    let (p0, p1, p2, p4, p5) = (p(g, 0)?, p(g, 1)?, p(g, 2)?, p(g, 4)?, p(g, 5)?);
    let level = load_single(g, at(0x44))?;
    store_single(g, at(0x48), p1)?;
    let gain = mul_single(mul_single(load_single(g, record.wrapping_add(4))?, level), p0);
    let for_c = mul_single(load_single(g, at(0x40))?, p1);
    let for_10 = mul_single(load_single(g, record.wrapping_add(0xC))?, p5);
    let for_18 = fmadd_single(load_single(g, record.wrapping_add(0x10))?, p4, p2);
    store_single(g, local.wrapping_add(4), for_c)?;
    store_single(g, local.wrapping_add(8), for_18)?;
    store_single(g, at(0x54), time)?;
    store_single(g, local, gain)?;
    store_single(g, local.wrapping_add(0x14), for_10)?;
    call(cpu, g, game, FADE, FRAME, &[u64::from(voice), u64::from(local)])?;

    let owner = g.u32(GRAIN_SYSTEM)?;
    let r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, owner, objects::ENTER, r3, FRAME)?;
    let record = g.u32(at(0x58))?;
    let length = div_single(load_single(g, record.wrapping_add(8))?, load_single(g, at(0x40))?);
    let end = fmadd_single(length, load_single(g, record.wrapping_add(0x1C))?, load_single(g, TAIL)?);
    let finished = end < load_single(g, at(0x54))? || g.u8(g.u32(at(4))?.wrapping_add(0x47))? == 2;
    if finished {
        let module = g.u32(at(0xC))?;
        cpu.r[3] = u64::from(module);
        if module != 0 {
            cpu.r[3] = objects::post(cpu, g, game, module, 0, zero, FRAME)?;
        }
        let module = g.u32(at(0x14))?;
        cpu.r[3] = objects::post(cpu, g, game, module, 0, zero, FRAME)?;
        let graph = g.u32(at(8))?;
        let target = g.u32(g.u32(graph)?.wrapping_add(4))?;
        call(cpu, g, game, target, FRAME, &[u64::from(graph), 1, 0])?;
        call(cpu, g, game, SETTLE, FRAME, &[u64::from(voice)])?;
    } else {
        // Each module's value, posted when it changed: (module, last value, frame slot).
        let module = g.u32(at(0x18))?;
        cpu.r[3] = u64::from(module);
        if module != 0 {
            let value = load_single(g, local.wrapping_add(8))?;
            cpu.f[1] = value;
            if load_single(g, at(0x34))? != value {
                store_single(g, at(0x34), value)?;
                cpu.r[3] = objects::post(cpu, g, game, module, 0, value, FRAME)?;
            }
        }
        let module = g.u32(at(0x10))?;
        cpu.r[3] = u64::from(module);
        if module != 0 {
            let mut value = load_single(g, local.wrapping_add(0x14))?;
            let half = load_single(g, HALF)?;
            if value < half {
                value = half;
            } else {
                let two = load_single(g, TWO)?;
                if value > two {
                    value = two;
                }
            }
            cpu.r[3] = objects::post(cpu, g, game, module, 0, value, FRAME)?;
            store_single(g, at(0x2C), value)?;
        }
        let module = g.u32(at(0xC))?;
        cpu.r[3] = u64::from(module);
        if module != 0 {
            let value = load_single(g, local.wrapping_add(4))?;
            cpu.f[1] = value;
            if load_single(g, at(0x28))? != value {
                store_single(g, at(0x28), value)?;
                cpu.r[3] = objects::post(cpu, g, game, module, 0, value, FRAME)?;
            }
        }
        let value = load_single(g, local)?;
        cpu.f[1] = value;
        if load_single(g, at(0x30))? != value {
            store_single(g, at(0x30), value)?;
            let module = g.u32(at(0x14))?;
            cpu.r[3] = objects::post(cpu, g, game, module, 0, value, FRAME)?;
        }
        let flag = g.u8(at(0x60))?;
        if flag != 0 {
            let grains = g.u32(GRAINS)?;
            let which = u32::from(g.u8(at(0x61))?);
            let record = g.u32(at(0x58))?;
            let slot = g.u32(g.u32(at(4))?.wrapping_add((which + 0x14) * 4))?;
            let kind = g.u8(record.wrapping_add(3))?;
            let target = g.u32(g.u32(grains)?.wrapping_add(0xC))?;
            call(cpu, g, game, target, FRAME, &[u64::from(grains), u64::from(flag), u64::from(slot), u64::from(kind)])?;
        }
    }
    let owner = g.u32(GRAIN_SYSTEM)?;
    let r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, owner, objects::LEAVE, r3, FRAME)
}

/// `sub_82975CC8(voice, group, params)`: start a voice (state 1): its level `+0x44`, 1 moved by a
/// random amount shaped by the record's `+0x2C` (4 when that is 0 and the draw is high); its rate
/// `+0x40` and `+0x48`, the record's `+8` plus a random part of `+0x30`; its delay `+0x50`, `+0x14`
/// plus a random part of `+0x34`. Without a delay its start is queued now.
pub(crate) fn start_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, voice: u32, group: u64, params: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let at = |offset: u32| voice.wrapping_add(offset);
    g.set_u32(at(0x4C), 1)?;
    let roll = draw(cpu, g, game, FRAME)?;
    let record = g.u32(at(0x58))?;
    let (zero, one) = (load_single(g, ZERO)?, load_single(g, ONE)?);
    let shape = load_single(g, record.wrapping_add(0x2C))?;
    store_single(g, at(0x44), one)?;
    let rest = sub_single(one, shape);
    let u = fmsub_single(roll, load_single(g, TWO)?, one);
    let level = if u > zero {
        if load_single(g, record.wrapping_add(0x2C))? == zero {
            load_single(g, FOUR)?
        } else {
            let back = sub_single(one, rest);
            fmadd_single(sub_single(div_single(one, back), one), u, one)
        }
    } else {
        nmsub_single(mul_single(u, load_single(g, MINUS_ONE)?), rest, one)
    };
    store_single(g, at(0x44), level)?;
    let roll = draw(cpu, g, game, FRAME)?;
    let rate = fmadd_single(roll, load_single(g, record.wrapping_add(0x30))?, load_single(g, record.wrapping_add(8))?);
    store_single(g, at(0x40), rate)?;
    store_single(g, at(0x48), rate)?;
    let record = g.u32(at(0x58))?;
    let delay = load_single(g, record.wrapping_add(0x14))?;
    store_single(g, at(0x50), if delay == zero { zero } else { delay })?;
    if load_single(g, record.wrapping_add(0x34))? != zero {
        let roll = draw(cpu, g, game, FRAME)?;
        let jitter = load_single(g, record.wrapping_add(0x34))?;
        let delay = fmadd_single(roll, jitter, load_single(g, at(0x50))?);
        store_single(g, at(0x50), delay)?;
    }
    if load_single(g, at(0x50))? != zero {
        return Ok(());
    }
    let message = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x60);
    queue_start(cpu, g, game, voice, group, params, message, FRAME)
}

/// `sub_829757D0(group, params)`: clear the group's 20 voice slots, then for each of its
/// definition's voices (`[+0x54]+7`) pick a sample from the current table (`sub_82976DD8`) and,
/// unless a draw is above the sample's chance (`+0x40`), make a voice for it from the voice heap
/// and move to the next table. The group's level starts at 0.
pub(crate) fn make_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, group: u32, params: u64) -> Result<()> {
    const FRAME: u32 = 0x130;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    for k in 1..=20 {
        g.set_u32(group.wrapping_add(4 * k), 0)?;
    }
    let voices = |g: &Guest| -> Result<i32> { Ok(i32::from(g.u8(g.u32(group.wrapping_add(0x54))?.wrapping_add(7))?)) };
    let mut table = g.u32(g.u32(group.wrapping_add(0x54))?.wrapping_add(0x20))?;
    let zero = load_single(g, ZERO)?;
    if voices(g)? != 0 {
        let minus_one = load_single(g, MINUS_ONE)?;
        let mut index = 0;
        loop {
            let (count, mode) = (g.u8(table.wrapping_add(8))?, g.u8(table.wrapping_add(9))?);
            let picked = call(cpu, g, game, PICK, FRAME, &[u64::from(count), u64::from(mode), u64::from(table.wrapping_add(4))])? as u32 & 0xFF;
            let sample = g.u32(table)?.wrapping_add(picked * 72);
            let roll = draw(cpu, g, game, FRAME)?;
            if !(roll > load_single(g, sample.wrapping_add(0x40))?) {
                let made = new_voice(cpu, g, game, sp, sample, params, minus_one, zero, FRAME)?;
                g.set_u32(group.wrapping_add(4 + 4 * index as u32), made)?;
                table = g.u32(table)?.wrapping_add(u32::from(g.u8(table.wrapping_add(8))?) * 72);
            }
            index += 1;
            if index >= voices(g)? {
                break;
            }
        }
    }
    store_single(g, group.wrapping_add(0x58), zero)
}

#[allow(clippy::too_many_arguments)]
fn new_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32, sample: u32, params: u64, minus_one: f64, zero: f64, frame: u32) -> Result<u32> {
    let mut manager = g.u32(MANAGER)?;
    let heap_index = g.u32(VOICE_HEAP)?;
    if manager == 0 {
        set_up_manager(cpu, g, game, sp, frame)?;
        manager = g.u32(MANAGER)?;
    }
    let record = u64::from(g.u32(g.u32(manager.wrapping_add(4))?.wrapping_add(0xC1B4))?) + u64::from(heap_index) * 0x6C;
    let target = g.u32(g.u32((record + 0xC) as u32)?.wrapping_add(8))?;
    let made = call(cpu, g, game, target, frame, &[record + 0xC, 0x64, SPLICE_SAMPLE, 0x0100_0000])? as u32;
    if made == 0 {
        return Ok(0);
    }
    let at = |offset: u32| made.wrapping_add(offset);
    store_single(g, at(0x50), minus_one)?;
    store_single(g, at(0x54), zero)?;
    g.set_u32(at(0x58), sample)?;
    g.set_u32(made, VOICE_CLASS)?;
    g.set_u8(at(0x62), 0)?;
    g.set_u32(at(0x4C), 0)?;
    g.set_u32(at(0x5C), params as u32)?;
    g.set_u32(at(4), 0)?;
    for k in 0..7 {
        g.set_u32(at(8 + 4 * k), 0)?;
        store_single(g, at(0x24 + 4 * k), minus_one)?;
    }
    store_single(g, at(0x44), zero)?;
    store_single(g, at(0x40), zero)?;
    g.set_u8(at(0x60), 0)?;
    store_single(g, at(0x48), zero)?;
    Ok(made)
}

/// The heap manager's first-use set-up as `sub_829757D0` inlines it (`sub_828AB0E8` is the
/// stand-alone one): its class, its lock, its heaps, and the thread handle kept at `0x830CFEE8`
/// (the TLS value at `[0x82FD89C8]`, else a duplicate of the current thread's).
fn set_up_manager(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, sp: u32, frame: u32) -> Result<()> {
    g.set_u32(MANAGER, MANAGER_BLOCK)?;
    g.set_u32(MANAGER_BLOCK, MANAGER_CLASS)?;
    call(cpu, g, game, 0x82ED_F818, frame, &[u64::from(sp.wrapping_add(0x60))])?;
    let heaps = call(cpu, g, game, 0x8298_D608, frame, &[0x830D_9A40, u64::from(MANAGER_BLOCK)])?;
    g.set_u32(MANAGER_BLOCK + 4, heaps as u32)?;
    call(cpu, g, game, 0x8298_D938, frame, &[])?;
    let index = g.u32(0x82FD_89C8)?;
    let mut handle = 0;
    if index as i32 != -1 {
        handle = call(cpu, g, game, 0x82F9_CB74, frame, &[u64::from(index)])? as u32;
    }
    if handle == 0 {
        let out = sp.wrapping_add(0x50);
        let duplicated = call(cpu, g, game, 0x82EE_2728, frame, &[u64::MAX, (-2i64) as u64, u64::MAX, u64::from(out), 0, 1, 2])?;
        if duplicated as u32 != 0 {
            let made = g.u32(out)?;
            call(cpu, g, game, 0x82A3_FCF0, frame, &[u64::from(made), 1])?;
        }
        handle = g.u32(out)?;
    }
    g.set_u32(0x830C_FEE8, handle)
}

/// `sub_82975700(group, index, value, params)`: point the group at a definition of grain set
/// `index` (a signed byte; 20-byte sets on the grain system from `+0xE2C`): `value` itself below
/// the set's first id, a pick (`sub_82976DD8`) from the id's record inside its range, else the last
/// id before the range; then make its voices. Returns `group`.
pub(crate) fn start_group(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, group: u64, index: u64, value: u64, params: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = group as u32;
    let index = index as u8 as i8 as i32 as u32;
    let set = g.u32(GRAINS)?.wrapping_add(index.wrapping_mul(20));
    g.set_u8(at, 0)?;
    let table = g.u32(set.wrapping_add(0xE2C))?;
    let first = g.u32(table.wrapping_add(0xC))?;
    let value = value as u32;
    let chosen = if (value as i32) < first as i32 {
        value
    } else if (value as i32) < g.u32(table.wrapping_add(0x10))?.wrapping_add(first) as i32 {
        let record = g.u32(set.wrapping_add(0xE34))?.wrapping_add(value.wrapping_sub(first).wrapping_mul(72));
        let (count, mode) = (g.u8(record.wrapping_add(0x44))?, g.u8(record.wrapping_add(0x45))?);
        let picked = call(cpu, g, game, PICK, FRAME, &[u64::from(count), u64::from(mode), u64::from(record)])? as u32 & 0xFF;
        u32::from(g.u16(record.wrapping_add((picked + 2) * 2))?)
    } else {
        first.wrapping_sub(1)
    };
    let definition = g.u32(set.wrapping_add(0xE30))?.wrapping_add(chosen.wrapping_mul(36));
    g.set_u32(at.wrapping_add(0x54), definition)?;
    call(cpu, g, game, MAKE_VOICES, FRAME, &[group, params])?;
    cpu.r[3] = group;
    Ok(())
}

/// `sub_82975A60(group, source, params)`: start the group: its level a random point between the
/// definition's `+0xC` and that plus `+0x10`, its first byte copied from `source`, then each voice
/// started (`sub_82975CC8`).
pub(crate) fn start_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, group: u64, source: u32, params: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = group as u32;
    let definition = g.u32(at.wrapping_add(0x54))?;
    let roll = draw(cpu, g, game, FRAME)?;
    let level = fmadd_single(roll, load_single(g, definition.wrapping_add(0x10))?, load_single(g, definition.wrapping_add(0xC))?);
    store_single(g, at.wrapping_add(0x58), level)?;
    let first = g.u8(source)?;
    g.set_u8(at, first)?;
    let voices = |g: &Guest| -> Result<i32> { Ok(i32::from(g.u8(g.u32(at.wrapping_add(0x54))?.wrapping_add(7))?)) };
    if voices(g)? != 0 {
        let mut index = 0;
        loop {
            let voice = g.u32(at.wrapping_add(4 + 4 * index as u32))?;
            if voice != 0 {
                call(cpu, g, game, START_VOICE, FRAME, &[u64::from(voice), group, params])?;
            }
            index += 1;
            if index >= voices(g)? {
                break;
            }
        }
    }
    Ok(())
}

/// `sub_82975B08(group, params)`: scale `params[0]` by the definition's `+8` and `params[1]` by the
/// group's level, then tick each voice (`sub_82976860`), destroying and freeing those past state 3.
pub(crate) fn tick_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, group: u64, params: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let at = group as u32;
    let definition = g.u32(at.wrapping_add(0x54))?;
    let (first, second) = (load_single(g, params)?, load_single(g, params.wrapping_add(4))?);
    let first = mul_single(load_single(g, definition.wrapping_add(8))?, first);
    store_single(g, params, first)?;
    let second = mul_single(load_single(g, at.wrapping_add(0x58))?, second);
    store_single(g, params.wrapping_add(4), second)?;
    let voices = |g: &Guest| -> Result<i32> { Ok(i32::from(g.u8(g.u32(at.wrapping_add(0x54))?.wrapping_add(7))?)) };
    if voices(g)? != 0 {
        let mut index = 0;
        loop {
            let slot = at.wrapping_add(4 + 4 * index as u32);
            let voice = g.u32(slot)?;
            if voice != 0 {
                call(cpu, g, game, TICK_VOICE, FRAME, &[u64::from(voice), group, u64::from(params)])?;
                if g.u32(g.u32(slot)?.wrapping_add(0x4C))? >= 4 {
                    super::heaps::destroy_in(cpu, g, game, slot, FRAME)?;
                }
            }
            index += 1;
            if index >= voices(g)? {
                break;
            }
        }
    }
    Ok(())
}

/// `sub_82975C58(this, flags)`: a voice's deleting destructor: back to the voice class, settle its
/// graph ([`SETTLE`]), and free it to the current heap when bit 0 of `flags` is set. Returns `this`.
pub(crate) fn delete_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64, flags: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    g.set_u32(this as u32, VOICE_CLASS)?;
    call(cpu, g, game, SETTLE, FRAME, &[this])?;
    if flags & 1 != 0 {
        super::heaps::free_current(cpu, g, game, this, FRAME)?;
    }
    cpu.r[3] = this;
    Ok(())
}

/// `sub_82976360(this, arg, params)`: (re)apply a voice's parameters inside the grain system's
/// lock. Before it: `+0x54` = the descriptor's (`[+0x58]`) `+0x18`, state `+0x4C` = 3. Inside:
/// the voice's virtual 4 with `arg`; module `+8` gets message 5 with the class defaults of
/// `[GRAINS]+0x107C` in the frame at `+0x80` (its first double from rodata, `+0xB8` 0x7FF7FFF1,
/// `+0xBC` 1.0, `+0xA0` the sample `{0x7FF7FFF4, base + [table + 12*desc[0..2]]}` of the grains
/// entry `20 * (sext(desc[2]) + 0xB5)`, and unless `desc+0x18` is 0, `+0x90` the double `desc+8 /
/// desc+0xC × desc+0x18` with `+0xA8` the next word). Then each module that is set is posted
/// (and the value kept): `+0xC` `+0x40 × params[1]` (`+0x28`); `+0x20` 1.0 after the defaults of
/// `+0x1094` with `{0x7FF7FFF4, +0x5C}` (`+0x3C`); `+0x1C` only gets the defaults of `+0x1090`
/// with `{0x7FF7FFF4, +0x5C, 0x7FF7FFF1, 0.0, 0x7FF7FFF1, 5.0, 0x7FF7FFF1, 1.0}`; `+0x14` (no
/// check) the fade ([`FADE`]) of `+0x44 × desc+4 × params[0]` (`+0x30`); `+0x18` `params[4] ×
/// desc+0x10 + params[2]` (`+0x34`); `+0x10` `params[5] × desc+0xC` clamped to 0.5..=2 (`+0x2C`).
/// With `+0x60` set, the grains object's virtual 8 gets (`+0x60`, word `+0x61 + 0x14` of `[+4]`,
/// `desc[3]`). The leave gets r3 as the original leaves it.
pub(crate) fn apply_voice_params(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, arg: u64, params: u32) -> Result<()> {
    const FRAME: u32 = 0x120;
    const DEFAULTS: u32 = 0x82B4_6260;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let at = |offset: u32| this.wrapping_add(offset);
    let single = |g: &Guest, ea: u32| load_single(g, ea);
    let desc = g.u32(at(0x58))?;
    let level = single(g, desc.wrapping_add(0x18))?;
    store_single(g, at(0x54), level)?;
    g.set_u32(at(0x4C), 3)?;
    objects::lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, objects::ENTER, u64::from(this), FRAME)?;
    let target = g.u32(g.u32(this)?.wrapping_add(4))?;
    call(cpu, g, game, target, FRAME, &[u64::from(this), arg])?;
    let grains = g.u32(GRAINS)?;
    let class = g.u32(grains.wrapping_add(0x107C))?;
    call(cpu, g, game, DEFAULTS, FRAME, &[u64::from(class), 5, u64::from(local(0x80))])?;
    let desc = g.u32(at(0x58))?;
    let (zero, one) = (single(g, ZERO)?, single(g, ONE)?);
    g.set_u32(local(0xB8), 0x7FF7_FFF1)?;
    g.set_u64(local(0x80), g.u64(0x822F_8700)?)?;
    store_single(g, local(0xBC), one)?;
    // The grains entry `20 * (sext(desc[2]) + 0xB5)`: `{base, table}`, row `12 * desc[0..2]`.
    let entry = grains.wrapping_add((i32::from(g.u8(desc.wrapping_add(2))? as i8) + 0xB5) as u32 * 20);
    let row = u32::from(g.u16(desc)?).wrapping_mul(12);
    let sample = |g: &Guest, k: u32| -> Result<u32> { Ok(g.u32(g.u32(entry.wrapping_add(4))?.wrapping_add(row).wrapping_add(k))?.wrapping_add(g.u32(entry)?)) };
    g.set_u32(local(0xA0), 0x7FF7_FFF4)?;
    let word = sample(g, 0)?;
    g.set_u32(local(0xA4), word)?;
    let scale = single(g, desc.wrapping_add(0x18))?;
    if !(scale == zero) {
        let rate = mul_single(div_single(single(g, desc.wrapping_add(8))?, single(g, desc.wrapping_add(0xC))?), scale);
        g.set_u64(local(0x90), rate.to_bits())?;
        g.set_u32(local(0xA8), 0x7FF7_FFF4)?;
        let word = sample(g, 4)?;
        g.set_u32(local(0xAC), word)?;
    }
    let module = g.u32(at(8))?;
    let target = g.u32(g.u32(module)?.wrapping_add(4))?;
    call(cpu, g, game, target, FRAME, &[u64::from(module), 5, u64::from(local(0x80))])?;
    let module = g.u32(at(0xC))?;
    if module != 0 {
        let value = mul_single(single(g, at(0x40))?, single(g, params.wrapping_add(4))?);
        objects::post(cpu, g, game, module, 0, value, FRAME)?;
        store_single(g, at(0x28), value)?;
    }
    // The sends after `sub_82B46260` pass the r4 = 0 it was given (LTCG keeps it).
    if g.u32(at(0x20))? != 0 {
        let class = g.u32(g.u32(GRAINS)?.wrapping_add(0x1094))?;
        call(cpu, g, game, DEFAULTS, FRAME, &[u64::from(class), 0, u64::from(local(0x58))])?;
        let word = g.u32(at(0x5C))?;
        g.set_u32(local(0x58), 0x7FF7_FFF4)?;
        g.set_u32(local(0x5C), word)?;
        let module = g.u32(at(0x20))?;
        let target = g.u32(g.u32(module)?.wrapping_add(4))?;
        call(cpu, g, game, target, FRAME, &[u64::from(module), 0, u64::from(local(0x58))])?;
        let module = g.u32(at(0x20))?;
        objects::post(cpu, g, game, module, 0, one, FRAME)?;
        store_single(g, at(0x3C), one)?;
    }
    if g.u32(at(0x1C))? != 0 {
        let class = g.u32(g.u32(GRAINS)?.wrapping_add(0x1090))?;
        call(cpu, g, game, DEFAULTS, FRAME, &[u64::from(class), 0, u64::from(local(0x60))])?;
        let word = g.u32(at(0x5C))?;
        store_single(g, local(0x6C), zero)?;
        g.set_u32(local(0x60), 0x7FF7_FFF4)?;
        store_single(g, local(0x7C), one)?;
        for offset in [0x68, 0x70, 0x78] {
            g.set_u32(local(offset), 0x7FF7_FFF1)?;
        }
        g.set_u32(local(0x64), word)?;
        store_single(g, local(0x74), single(g, 0x821F_1790)?)?;
        let module = g.u32(at(0x1C))?;
        let target = g.u32(g.u32(module)?.wrapping_add(4))?;
        call(cpu, g, game, target, FRAME, &[u64::from(module), 0, u64::from(local(0x60))])?;
    }
    let desc = g.u32(at(0x58))?;
    let fade = mul_single(mul_single(single(g, at(0x44))?, single(g, desc.wrapping_add(4))?), single(g, params)?);
    store_single(g, local(0x50), fade)?;
    call(cpu, g, game, FADE, FRAME, &[u64::from(this), u64::from(local(0x50))])?;
    let module = g.u32(at(0x14))?;
    let value = single(g, local(0x50))?;
    objects::post(cpu, g, game, module, 0, value, FRAME)?;
    store_single(g, at(0x30), value)?;
    let module = g.u32(at(0x18))?;
    if module != 0 {
        let desc = g.u32(at(0x58))?;
        let value = fmadd_single(single(g, params.wrapping_add(0x10))?, single(g, desc.wrapping_add(0x10))?, single(g, params.wrapping_add(8))?);
        objects::post(cpu, g, game, module, 0, value, FRAME)?;
        store_single(g, at(0x34), value)?;
    }
    // `lwz r3, 0x10(r31)`: the leave gets 0 when there is no such module.
    let module = g.u32(at(0x10))?;
    let mut r3 = u64::from(module);
    if module != 0 {
        let desc = g.u32(at(0x58))?;
        let mut value = mul_single(single(g, params.wrapping_add(0x14))?, single(g, desc.wrapping_add(0xC))?);
        let (half, two) = (single(g, 0x8209_975C)?, single(g, 0x8206_0C50)?);
        // `blt` / `ble`: a NaN stays.
        if value < half {
            value = half;
        } else if value > two {
            value = two;
        }
        r3 = objects::post(cpu, g, game, module, 0, value, FRAME)?;
        store_single(g, at(0x2C), value)?;
    }
    let first = g.u8(at(0x60))?;
    if first != 0 {
        let grains = g.u32(GRAINS)?;
        let second = u32::from(g.u8(at(0x61))?);
        let desc = g.u32(at(0x58))?;
        let word = g.u32(g.u32(at(4))?.wrapping_add((second + 0x14) * 4))?;
        let kind = g.u8(desc.wrapping_add(3))?;
        let target = g.u32(g.u32(grains)?.wrapping_add(8))?;
        r3 = call(cpu, g, game, target, FRAME, &[u64::from(grains), u64::from(first), u64::from(word), u64::from(kind)])?;
    }
    objects::lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, objects::LEAVE, r3, FRAME)
}

/// `sub_829755B8(this, desc, start)`: [`apply_voice_params`] for the description's voice (`desc+4`,
/// with `desc[0]` and the parameters at `desc+0xC`), then the first free record (its byte `+8` is
/// 0xFF) of the 60 nine-word records at `+0x5A8`, from `start` on (signed), takes a copy of the
/// description and the count `+0xE1C` goes up.
pub(crate) fn keep_voice_desc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, desc: u32, start: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    const APPLY_VOICE_PARAMS: u32 = 0x8297_6360;
    let (voice, arg) = (g.u32(desc.wrapping_add(4))?, g.u32(desc)?);
    call(cpu, g, game, APPLY_VOICE_PARAMS, FRAME, &[u64::from(voice), u64::from(arg), u64::from(desc.wrapping_add(0xC))])?;
    let mut k = start as i32;
    while k < 0x3C {
        let record = this.wrapping_add((k as u32).wrapping_mul(36)).wrapping_add(0x5A8);
        if g.u8(record.wrapping_add(8))? == 0xFF {
            for w in 0..9 {
                g.set_u32(record.wrapping_add(4 * w), g.u32(desc.wrapping_add(4 * w))?)?;
            }
            let count = this.wrapping_add(0xE1C);
            return g.set_u32(count, g.u32(count)?.wrapping_add(1));
        }
        k += 1;
    }
    Ok(())
}
