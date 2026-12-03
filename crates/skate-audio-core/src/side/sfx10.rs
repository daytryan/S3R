//! Game-side audio ports, tenth batch: the two truck-surface slots (`sub_824C5CA8`), their curve
//! channels and approach level (`sub_824C6198`), the events that close a held episode
//! (`sub_824BD358`), the heading pan of a bus record pair (`sub_824DEEF0`), and the splice records of
//! the two parameter blocks (`sub_824E9FD8`). Every `bl` and `bctrl` goes through [`call`] (callees
//! that are not ported run interpreted) or an existing native helper; every register a callee reads
//! is passed explicitly with the value the original has there; frame scratch that a callee reads
//! (through a pointer or as stack arguments) sits at the original's frame addresses. Float branches
//! follow the interpreter: an unordered compare takes `bge`/`ble`/`bne` only. Vector steps use the
//! interpreter's own [`vmx`] lowerings, lane for lane.

use core::arch::x86_64::*;

use super::leaves::{self, NO_FIELD, ROOT};
use super::sfx9::{cache_word, post_blank, tell};
use super::{call, csis, sfx3};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// Rodata singles 0.0, 1.0, −1.0, 0.05, 10.0, 3.6, 10000, 180, 1/π, 270, 90 and 360.
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const MINUS_ONE: u32 = 0x8216_DEE0;
const STEP: u32 = 0x8216_5A00;
const TEN: u32 = 0x8219_63E4;
const SPEED_SCALE: u32 = 0x822F_8628;
const TEN_THOUSAND: u32 = 0x8211_61A0;
const HALF_TURN: u32 = 0x821D_E7BC;
const INV_PI: u32 = 0x822F_8610;
const DEGREES_270: u32 = 0x8206_3B20;
const DEGREES_90: u32 = 0x8225_6FD8;
const FULL_TURN: u32 = 0x820B_4118;
/// The `vperm128` control `00010203 18191A1B 00010203 00010203`: `(x, z, x, x)`.
const PLANE: u32 = 0x822F_B8B0;
/// The world (its record pointer at `+0x2F078`).
const WORLD: u32 = 0x8308_3C38;
/// The listener the event posts go to.
const EVENT_SINK: u32 = 0x830C_FDDC;
const VOICE_HEAP: u32 = 0x8303_6220;
/// "Splice".
const SPLICE: u32 = 0x8216_3FD8;
/// The collection key `sub_824837D0` binds when the listener's table has none.
const DEFAULT_KEY: u64 = 0xD7ED_BD36_2D7D_2152;
/// The five grain keys `sub_824C6198` numbers 1..=5 (others 0).
const SURFACES: [u64; 5] = [0x7C59_12FC_2DAB_F98C, 0x0372_1D0F_A99A_03C8, 0xFFB5_E3E6_2E0B_4943, 0x7947_A259_F181_FDB4, 0xB303_AED8_2415_30E2];

const TRUCK_SURFACE: u32 = 0x824C_82A8;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const ASSIGN_COLLECTION: u32 = 0x82B6_D218;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const CSIS_ALLOC: u32 = 0x828E_2730;
const ALLOC_FLAGGED: u32 = 0x828A_AC28;
const START_GROUP: u32 = 0x8297_5700;
const START_VOICES: u32 = 0x8297_5A60;
const CLEAR_EVENT: u32 = 0x8248_1D80;
const POST_EVENT: u32 = 0x824A_A858;
const POST_TAG: u32 = 0x824A_CD00;
const POST_STRUCT: u32 = 0x824A_9A20;
const MEMCPY: u32 = 0x82F5_2B30;
const ACOS: u32 = 0x8245_3298;

// ------------------------------------------------------------------------------ vector helpers

/// A word in every lane.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn splat(word: u32) -> __m128 {
    _mm_castsi128_ps(_mm_set1_epi32(word as i32))
}

/// `vspltw128 v, i`: guest element `i` (SSE lane `3 − i`, as `lvx128` loads it) in every lane.
#[inline]
#[target_feature(enable = "sse4.1")]
unsafe fn spl(v: __m128, i: usize) -> __m128 {
    let mut lanes = [0f32; 4];
    unsafe { _mm_storeu_ps(lanes.as_mut_ptr(), v) };
    _mm_set1_ps(lanes[3 - i])
}

/// The `fsel` clamp into `[0, 1]` (`fneg ; fsel ; fsubs ; fsel`).
pub(crate) fn unit(x: f64, zero: f64, one: f64) -> f64 {
    let low = fp::fsel(fp::neg_double(x), zero, x);
    fp::fsel(fp::sub_single(one, low), low, one)
}

// ------------------------------------------------------------------------------ sub_824C5CA8

/// `sub_824C5CA8(this)`: the two truck slots, the current one (`[+0x5DC]`) first and then the other
/// while the owner (`+0x10`) stays on ([`truck_slot`]); then the `+0xC` object hears virtual 8 with
/// (6, 0x7FFF when the surface `sub_824C82A8(this, 0)` is 9, else 0). It first hears (0, 0).
pub(crate) fn sync_truck_slots(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    tell(cpu, g, game, this, 0, 0, FRAME)?;
    for k in 0..2 {
        truck_slot(cpu, g, game, this, k == 1, sp)?;
        if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x48))? == 0 {
            break;
        }
    }
    let surface = call(cpu, g, game, TRUCK_SURFACE, FRAME, &[u64::from(this), 0])?;
    tell(cpu, g, game, this, 6, if surface as i32 == 9 { 0x7FFF } else { 0 }, FRAME)
}

/// One slot `s` of [`sync_truck_slots`] (`second`: the other one, `[+0x5DC] == 0`). When its surface
/// kind (`sub_824C82A8(this, s)`) differs from the one kept at `+0x300 + 4s` (0xE: none), unless the
/// kept one is 0xE: the object hears (0, 0x7FFF); with the owner on and the other slot's `+0x5D8`
/// clear the slots trade places (`[+0x5DC]` flips); otherwise the slot drops its block (`+0x520 + 4s`,
/// when `+0x528 + 4s` is 0) or, when `+0x530 + s` is set, shuts its two grain voices (`+0x498 + 8s`,
/// `+0x49C + 8s`) and graph pairs (`+0x4A8 + 0x30s`, `+0x4C0 + 0x30s`), and clears `+0x5D8 + s`. The
/// kind is kept; unless it is 0xE its grain key (`sub_824C8370`, layouts to the frame's `+0x50`/`+0x54`)
/// goes to `+0x2F8` and binds the collection at `+0xB8 + 16s`. When the other slot does not have the
/// kind: kinds 7, 8 and 10..=13 get a parameter block (`sub_824C4C18` with the kind's mode, kept at
/// `+0x5D0 + 4s`), the rest the wheel graphs (`sub_824C8878`) and two grain voices ([`grain_voice`]);
/// `+0x5D8 + s` is set. `+0x528 + 4s` records which (1 for the voices).
fn truck_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, second: bool, sp: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let at = |offset: u32| this.wrapping_add(offset);
    let current = g.u32(at(0x5DC))?;
    let mut slot = if second { u32::from(current == 0) } else { current };
    let mut other = u32::from(slot == 0);
    let kind = call(cpu, g, game, TRUCK_SURFACE, FRAME, &[u64::from(this), u64::from(slot)])?;
    let previous = g.u32(at(slot.wrapping_add(0xC0) << 2))?;
    if kind as u32 == previous {
        return Ok(());
    }
    if previous != 0xE {
        tell(cpu, g, game, this, 0, 0x7FFF, FRAME)?;
        if g.u8(g.u32(at(0x10))?.wrapping_add(0x48))? != 0 && g.u8(at(0x5D8).wrapping_add(other))? == 0 {
            let flipped = u32::from(g.u32(at(0x5DC))? == 0);
            (slot, other) = (other, slot);
            g.set_u32(at(0x5DC), flipped)?;
        } else {
            if g.u32(at(slot.wrapping_add(0x14A) << 2))? == 0 {
                csis::drop_node(cpu, g, game, at(slot.wrapping_add(0x148) << 2), FRAME)?;
            } else if g.u8(at(0x530).wrapping_add(slot))? != 0 {
                for voice_at in [at(slot.wrapping_add(0x93) << 3), at(slot << 3).wrapping_add(0x49C)] {
                    let voice = g.u32(voice_at)?;
                    call(cpu, g, game, 0x828E_BF90, FRAME, &[u64::from(voice)])?;
                }
                g.set_u8(at(0x530).wrapping_add(slot), 0)?;
                let graphs = at(slot.wrapping_mul(0x30));
                call(cpu, g, game, 0x824C_4D50, FRAME, &[u64::from(graphs.wrapping_add(0x4A8))])?;
                call(cpu, g, game, 0x824C_4D50, FRAME, &[u64::from(graphs.wrapping_add(0x4C0))])?;
            }
            g.set_u8(at(0x5D8).wrapping_add(slot), 0)?;
        }
    }
    let kind_at = at(slot.wrapping_add(0xC0) << 2);
    g.set_u32(kind_at, kind as u32)?;
    if kind as u32 == 0xE {
        return Ok(());
    }
    let layouts = [sp.wrapping_add(0x50), sp.wrapping_add(0x54)];
    g.set_u32(layouts[0], 0)?;
    g.set_u32(layouts[1], 0)?;
    let key = call(cpu, g, game, 0x824C_8370, FRAME, &[u64::from(this), kind, u64::from(layouts[0]), u64::from(layouts[1])])?;
    g.set_u64(at(0x2F8), key)?;
    let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[0x7AB2_3C11_B6AD_A2DE, key])?;
    let reference = at(slot << 4).wrapping_add(0xB8);
    call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(reference), collection])?;
    let voices = !matches!(g.u32(kind_at)?, 7 | 8 | 10..=13);
    if kind as u32 != g.u32(at(other.wrapping_add(0xC0) << 2))? {
        if voices {
            let graphs = at(slot.wrapping_mul(0x30));
            let voice_at = [at(slot.wrapping_add(0x93) << 3), at(slot << 3).wrapping_add(0x49C)];
            for index in 0..2 {
                call(cpu, g, game, 0x824C_8878, FRAME, &[u64::from(this), u64::from(slot), u64::from(index)])?;
                let graph = graphs.wrapping_add(0x4A8 + 0x18 * index);
                grain_voice(cpu, g, game, this, voice_at[index as usize], graph, layouts[index as usize], reference, index)?;
            }
            g.set_u8(at(0x530).wrapping_add(slot), 1)?;
        } else {
            let mode = match (kind as u32).wrapping_sub(7) {
                0 => 1,
                1 => 2,
                3 => 0xA,
                4 => 0xC,
                5 => 0xB,
                6 => 9,
                _ => u32::MAX,
            };
            let mode_at = at(slot.wrapping_add(0x174) << 2);
            g.set_u32(mode_at, mode)?;
            let block = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x34])?;
            let made = if block as u32 == 0 {
                0
            } else {
                let mode = g.u32(mode_at)?;
                call(cpu, g, game, 0x824C_4C18, FRAME, &[block, 0, u64::from(mode), kind])?
            };
            g.set_u32(at(slot.wrapping_add(0x148) << 2), made as u32)?;
        }
        g.set_u8(at(0x5D8).wrapping_add(slot), 1)?;
    }
    g.set_u32(at(slot.wrapping_add(0x14A) << 2), u32::from(voices))
}

/// A grain voice of [`truck_slot`]: `sub_828EC040(voice, [[graph]], [this + 4·([layout] + 0xA)])`, the
/// five words of the slot collection's template field `0xD18D1174_735E5CDE` (element `index`) copied
/// to the voice's `+0x10`, then `sub_828EC3F0(voice, voice + 0x58, x)` with `x` the single
/// `sub_828ECAB0(voice)` returns in f1.
#[allow(clippy::too_many_arguments)]
fn grain_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, voice_at: u32, graph: u32, layout: u32, reference: u32, index: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let layout = g.u32(layout)?;
    let voice = g.u32(voice_at)?;
    let graph = g.u32(g.u32(graph)?)?;
    let template = g.u32(this.wrapping_add(layout.wrapping_add(0xA) << 2))?;
    call(cpu, g, game, 0x828E_C040, FRAME, &[u64::from(voice), u64::from(graph), u64::from(template)])?;
    let field = leaves::field_or_zero(g, game, reference, 0xD18D_1174_735E_5CDE, index)?;
    let voice = g.u32(voice_at)?;
    for i in 0..5 {
        let word = g.u32(field.wrapping_add(4 * i))?;
        g.set_u32(voice.wrapping_add(0x10 + 4 * i), word)?;
    }
    let voice = g.u32(voice_at)?;
    call(cpu, g, game, 0x828E_CAB0, FRAME, &[u64::from(voice)])?;
    // f1 is left as `sub_828ECAB0` returned it: `sub_828EC3F0` takes it as its x.
    call(cpu, g, game, 0x828E_C3F0, FRAME, &[u64::from(voice), u64::from(voice.wrapping_add(0x58))]).map(drop)
}

// ------------------------------------------------------------------------------ sub_824C6198

/// Field `key` of the collection bound for the current slot (`+0xB8 + 16·[+0x5DC]`).
fn slot_field(g: &Guest, game: &Game, this: u32, key: u64) -> Result<u32> {
    let slot = g.u32(this.wrapping_add(0x5DC))?;
    leaves::field_or_zero(g, game, this.wrapping_add(slot << 4).wrapping_add(0xB8), key, 0)
}

/// `sub_824C6198(this, dt)`: the `+0xC` object hears virtual 8 with (4, 0x7FFF when the block `+0x24`
/// has `+0x14D` or `+0x14E` set, else 0). With the block's `+0x14F` set the slot channels are set up
/// ([`slot_channels`]). The curves at `+0x390` and `+0x40C` tick by `dt` (`sub_8248D510`) unless held
/// (`+0x408`, `+0x484`); `+0x48C` takes `sub_824C8588(this)`. Last `+0x490` steps 0.05 toward 1 when the
/// block's `+0x150` is set and its unit vectors `+0x80` and `+0x60` point apart (negative dot), else
/// toward 0, snapping onto the target within a step.
pub(crate) fn tick_slot_channels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let at = |offset: u32| this.wrapping_add(offset);
    let block = g.u32(at(0x24))?;
    let busy = g.u8(block.wrapping_add(0x14D))? != 0 || g.u8(block.wrapping_add(0x14E))? != 0;
    tell(cpu, g, game, this, 4, if busy { 0x7FFF } else { 0 }, FRAME)?;
    let block = g.u32(at(0x24))?;
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    if g.u8(block.wrapping_add(0x14F))? != 0 {
        slot_channels(cpu, g, game, this, block, zero, one)?;
    }
    for (held, curve) in [(0x408, 0x390), (0x484, 0x40C)] {
        if g.u8(at(held))? == 0 {
            cpu.f[1] = dt;
            call(cpu, g, game, 0x8248_D510, FRAME, &[u64::from(at(curve))])?;
        }
    }
    call(cpu, g, game, 0x824C_8588, FRAME, &[u64::from(this)])?;
    let block = g.u32(at(0x24))?;
    fp::store_single(g, at(0x48C), cpu.f[1])?;
    let apart = if g.u8(block.wrapping_add(0x150))? != 0 {
        let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
        unsafe {
            let ahead = vmx::lvx128_ps(g, block.wrapping_add(0x80))?;
            let side = vmx::lvx128_ps(g, block.wrapping_add(0x60))?;
            let ahead = vmx::vmulfp(ahead, sfx3::rsqrt(vmx::vmsum3fp(ahead, ahead)));
            let side = vmx::vmulfp(side, sfx3::rsqrt(vmx::vmsum3fp(side, side)));
            vmx::stvx128_ps(g, sp.wrapping_add(0x50), vmx::vmsum3fp(ahead, side))?;
        }
        fp::load_single(g, sp.wrapping_add(0x50))? < zero
    } else {
        false
    };
    let step = fp::load_single(g, STEP)?;
    let level = fp::load_single(g, at(0x490))?;
    let next = if apart {
        if fp::sub_single(one, level) > step {
            fp::add_single(level, step)
        } else if fp::sub_single(level, one) > step {
            fp::sub_single(level, step)
        } else {
            one
        }
    } else if fp::neg_double(level) > step {
        fp::add_single(level, step)
    } else if level > step {
        fp::sub_single(level, step)
    } else {
        zero
    };
    fp::store_single(g, at(0x490), next)
}

/// The channel set-up of [`tick_slot_channels`], from fields of the slot collection: `t` is the
/// block's `(+0xD0 − 1)·3.6` over field `0x2D751DEB_89BB5E33`, clamped to `[0, 1]`. The curve at
/// `+0x390` is reset (`sub_8248D368`), starts at `[+0x404]` (1 with `+0x408`) toward the lerp of fields
/// `0xE239B03F_0E890686`→`0xB87ECDDA_AB0F8404` by `t` (`sub_8248D3C0`) and chains two steps
/// (`sub_8248D498`); the one at `+0x40C` likewise from 0 toward `0xC658A792_3FC7B99E`→`0xA15AD56E_225ADBA6`.
/// The block at `+0x514` is dropped and, when `+0x528 + 4s` is 1, rebuilt (`sub_824B0248` with the
/// level against field `0x12275AA8_AC4A63FB` × 10000, the grain key's number among [`SURFACES`], and
/// field `0xC0483297_8CDED925` of the cache's `+0x8C`).
fn slot_channels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, block: u32, zero: f64, one: f64) -> Result<()> {
    const FRAME: u32 = 0xD0;
    let at = |offset: u32| this.wrapping_add(offset);
    let start = if g.u8(at(0x408))? != 0 { one } else { fp::load_single(g, at(0x404))? };
    let over = fp::sub_single(fp::load_single(g, block.wrapping_add(0xD0))?, one);
    let range = fp::load_single(g, slot_field(g, game, this, 0x2D75_1DEB_89BB_5E33)?)?;
    let speed = fp::mul_single(over, fp::load_single(g, SPEED_SCALE)?);
    let t = unit(fp::div_single(speed, range), zero, one);
    let lerp = |g: &Guest, game: &Game, (low, high): (u64, u64)| -> Result<f64> {
        let (low, high) = (slot_field(g, game, this, low)?, slot_field(g, game, this, high)?);
        let low = fp::load_single(g, low)?;
        Ok(fp::fmadd_single(fp::sub_single(fp::load_single(g, high)?, low), t, low))
    };
    let near = lerp(g, game, (0xE239_B03F_0E89_0686, 0xB87E_CDDA_AB0F_8404))?;
    curve_channels(cpu, g, game, this, at(0x390), [0xB3D7_4688_20AF_C661, 0xDAC9_DA91_0EF0_316C, 0x0C3D_5DBC_262E_D276], [start, near, one])?;
    let far = lerp(g, game, (0xC658_A792_3FC7_B99E, 0xA15A_D56E_225A_DBA6))?;
    curve_channels(cpu, g, game, this, at(0x40C), [0x09A5_CC79_BA21_78E7, 0x3206_FD96_427E_A4D2, 0xDB59_7F67_2CA4_7138], [zero, far, zero])?;
    csis::drop_node(cpu, g, game, at(0x514), FRAME)?;
    let slot = g.u32(at(0x5DC))?;
    if g.u32(at(slot.wrapping_add(0x14A) << 2))? != 1 {
        return Ok(());
    }
    let limit = fp::load_single(g, leaves::field_or_zero(g, game, at(slot << 4).wrapping_add(0xB8), 0x1227_5AA8_AC4A_63FB, 0)?)?;
    let level = unit(fp::div_single(speed, limit), zero, one);
    let level = fp::fctiwz_low_word(fp::mul_single(level, fp::load_single(g, TEN_THOUSAND)?));
    let surface = g.u64(at(0x2F8))?;
    let number = SURFACES.iter().position(|&key| key == surface).map_or(0, |i| i as u64 + 1);
    let made = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x34])?;
    let made = if made as u32 == 0 {
        0
    } else {
        let word = cache_word(g, game, 0x8C, 0xC048_3297_8CDE_D925)?;
        call(cpu, g, game, 0x824B_0248, FRAME, &[made, u64::from(level), number, u64::from(word)])?
    };
    g.set_u32(at(0x514), made as u32)
}

/// One curve of [`slot_channels`]: reset (`sub_8248D368`), a channel from `values[0]` to `values[1]`
/// with the word of field `keys[0]` (`sub_8248D3C0`, f1/f2 and r6), then two chained steps to
/// `values[1]` and `values[2]` with the words of `keys[1]` and `keys[2]` (`sub_8248D498`, f1 and r5).
fn curve_channels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, curve: u32, keys: [u64; 3], values: [f64; 3]) -> Result<()> {
    const FRAME: u32 = 0xD0;
    call(cpu, g, game, 0x8248_D368, FRAME, &[u64::from(curve)])?;
    let word = g.u32(slot_field(g, game, this, keys[0])?)?;
    (cpu.f[1], cpu.f[2]) = (values[0], values[1]);
    let (r4, r5) = (cpu.r[4], cpu.r[5]);
    call(cpu, g, game, 0x8248_D3C0, FRAME, &[u64::from(curve), r4, r5, u64::from(word)])?;
    for (key, value) in [(keys[1], values[1]), (keys[2], values[2])] {
        let word = g.u32(slot_field(g, game, this, key)?)?;
        cpu.f[1] = value;
        let r4 = cpu.r[4];
        call(cpu, g, game, 0x8248_D498, FRAME, &[u64::from(curve), r4, u64::from(word)])?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------ sub_824BD358

/// `sub_824BD358(this)`: on the player's (`+0x20`) `+0x2A4` rising (`+0x195` keeps the last value) an
/// episode starts: `+0x194` set, `+0x196`/`+0x197`/`+0x19A` cleared, `+0x198`/`+0x199` whether the counts
/// `+0x19C`/`+0x1A0` are positive, `+0x19B` the player's `+0x156`. A started episode closes once the
/// player has `+0x2A5` set or `+0x2A4` clear: with the owner (`+0x1C`) on through [`held_events_on`],
/// else [`held_events_off`]; `+0x194` is cleared.
pub(crate) fn post_held_events(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x1F0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let player = g.u32(at(0x20))?;
    let held = g.u8(player.wrapping_add(0x2A4))?;
    let stuck = g.u8(player.wrapping_add(0x2A5))?;
    if held != 0 && g.u8(at(0x195))? == 0 {
        let (left, right) = (g.u32(at(0x19C))?, g.u32(at(0x1A0))?);
        for (offset, value) in [(0x194, 1), (0x197, 0), (0x196, 0), (0x19A, 0), (0x198, u8::from(left as i32 > 0)), (0x199, u8::from(right as i32 > 0))] {
            g.set_u8(at(offset), value)?;
        }
        g.set_u8(at(0x19B), g.u8(player.wrapping_add(0x156))?)?;
    }
    if g.u8(at(0x194))? != 0 && (stuck != 0 || held == 0) {
        let owner = g.u32(at(0x1C))?;
        if g.u8(owner.wrapping_add(0x48))? != 0 {
            held_events_on(cpu, g, game, this, sp)?;
        } else {
            held_events_off(cpu, g, game, this, player, owner, sp)?;
        }
        g.set_u8(at(0x194), 0)?;
    }
    g.set_u8(at(0x195), held)
}

/// [`post_held_events`] with the owner on. The frame's `+0x120` is the event block (cleared by
/// `sub_82481D80`), `+0x100` the six-word tag block (zeroed). `+0x197` posts 0x603C and tags 0x811C,
/// `+0x196` 0x603A and 0x811B, `+0x198` tags 0x8019; the tier (8/4/4/2/1 in the tag block's `+8`, 4/4/2/1
/// in the event's `+0x18`, by `+0x1C4` above 3 or 1, else `+0x1C0` above 2) tags 0x812D. The event takes
/// the player's `+0x178`/`+0x17C` at `+4`/`+0x28` (posting 0x6076 when either is set), then posts 0x6065
/// (`+0x19B`) or 0x6009. A root index (`+0x40C`) below 0x68 reports its table entry with 1
/// ([`report`]); the player's `+0x2C4` of 0x1F posts 0x207E with the listener's collection
/// (`sub_82483A88`/`sub_82483980` words at `+0xC0`/`+0xC4`); the root's `+0x37C` of 0x1F posts 0x2070.
/// `+0x1BC..+0x1C4` are cleared.
fn held_events_on(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1F0;
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let (event, tags) = (local(0x120), local(0x100));
    call(cpu, g, game, CLEAR_EVENT, FRAME, &[u64::from(event)])?;
    for offset in (0..0x18).step_by(4) {
        g.set_u32(tags.wrapping_add(offset), 0)?;
    }
    for (flag, posted, tagged) in [(0x197, 0x603C, 0x811C), (0x196, 0x603A, 0x811B)] {
        if g.u8(at(flag))? != 0 {
            post(cpu, g, game, POST_EVENT, posted, event)?;
            post(cpu, g, game, POST_TAG, tagged, tags)?;
        }
    }
    if g.u8(at(0x198))? != 0 {
        post(cpu, g, game, POST_TAG, 0x8019, tags)?;
    }
    let tier: [u32; 2] = match g.u32(at(0x1C4))? as i32 {
        n if n > 3 => [4, 8],
        n if n > 1 => [4, 4],
        _ if g.u32(at(0x1C0))? as i32 > 2 => [2, 2],
        _ => [1, 1],
    };
    g.set_u32(event.wrapping_add(0x18), tier[0])?;
    g.set_u32(tags.wrapping_add(8), tier[1])?;
    post(cpu, g, game, POST_TAG, 0x812D, tags)?;
    let player = g.u32(at(0x20))?;
    let (first, second) = (g.u32(player.wrapping_add(0x178))?, g.u32(player.wrapping_add(0x17C))?);
    g.set_u32(event.wrapping_add(4), first)?;
    g.set_u32(event.wrapping_add(0x28), second)?;
    if first != 0 || second != 0 {
        post(cpu, g, game, POST_EVENT, 0x6076, event)?;
    }
    let id = if g.u8(at(0x19B))? != 0 { 0x6065 } else { 0x6009 };
    post(cpu, g, game, POST_EVENT, id, event)?;
    let root = g.u32(ROOT)?;
    let index = g.u32(root.wrapping_add(0x40C))?;
    if (index as i32) < 0x68 {
        clear_args(g, sp)?;
        let table = g.u32(root.wrapping_add(0x2A4))?;
        if call(cpu, g, game, 0x824F_2DF0, FRAME, &[u64::from(table), u64::from(index), u64::from(local(0x90)), u64::from(local(0xC0))])? as u32 != 0 {
            let record = call(cpu, g, game, 0x824F_2EA8, FRAME, &[u64::from(table), u64::from(index), u64::from(local(0x118))])? as u32;
            if record != 0 {
                report(cpu, g, game, 1, index, record, sp)?;
            }
        }
    }
    if g.u32(g.u32(at(0x20))?.wrapping_add(0x2C4))? == 0x1F {
        let sink = g.u32(EVENT_SINK)?;
        for offset in (0xC8..0xF8).step_by(4) {
            g.set_u32(local(offset), 0)?;
        }
        let reference = local(0x100);
        empty_reference(g, reference)?;
        let key = g.u64(sink.wrapping_add(0x1_BF70))?;
        call(cpu, g, game, 0x8248_37D0, FRAME, &[u64::from(reference), if key == 0 { DEFAULT_KEY } else { key }])?;
        let first = call(cpu, g, game, 0x8248_3A88, FRAME, &[u64::from(reference)])? as u32;
        g.set_u32(local(0xC0), g.u32(first)?)?;
        let second = call(cpu, g, game, 0x8248_3980, FRAME, &[u64::from(reference)])? as u32;
        let word = g.u32(second)?;
        for offset in (0x90..0xB8).step_by(4) {
            g.set_u32(local(offset), 0)?;
        }
        g.set_u32(local(0xC4), word)?;
        post_struct(cpu, g, game, this, 0x207E, 1, sp)?;
        release(cpu, g, game, reference, FRAME)?;
    }
    if g.u32(g.u32(ROOT)?.wrapping_add(0x37C))? == 0x1F {
        post_blank(cpu, g, game, 0x2070, sp, FRAME)?;
    }
    for offset in [0x1BC, 0x1C0, 0x1C4] {
        g.set_u32(at(offset), 0)?;
    }
    Ok(())
}

/// [`post_held_events`] with the owner off: while the player's `+0x144` is below 10, the root index
/// (`+0x40C`) below 0x68 and the owner's row `+0x4C` below 0x1E, a found table entry
/// (`sub_824F2DF0`) has the listener's collection for the row bound (`sub_82483A30`/`sub_82483928`
/// words at `+0xD0`/`+0xD4`) and reports with 0x120 ([`report`]). Then a struct post: 0x2031 (0x7D) for
/// the root's `+0x37C` (as read first) of 0x13 or 0x14, 0x207E for 0x37 (6 with `+0x199`, else 0x126),
/// otherwise 0x2029 (0x126).
fn held_events_off(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, player: u32, owner: u32, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1F0;
    let local = |offset: u32| sp.wrapping_add(offset);
    let speed = fp::load_single(g, player.wrapping_add(0x144))?;
    let row = g.u32(owner.wrapping_add(0x4C))?;
    let root = g.u32(ROOT)?;
    let mode = g.u32(root.wrapping_add(0x37C))?;
    if speed < fp::load_single(g, TEN)? {
        let index = g.u32(root.wrapping_add(0x40C))?;
        if (index as i32) < 0x68 && (row as i32) < 0x1E {
            clear_args(g, sp)?;
            let table = g.u32(root.wrapping_add(0x2A4))?;
            if call(cpu, g, game, 0x824F_2DF0, FRAME, &[u64::from(table), u64::from(index), u64::from(local(0x90)), u64::from(local(0xC0))])? as u32 != 0 {
                let reference = local(0x100);
                empty_reference(g, reference)?;
                let sink = g.u32(EVENT_SINK)?;
                let key = g.u64(sink.wrapping_add(row.wrapping_add(0x37CF) << 3))?;
                call(cpu, g, game, 0x8248_37D0, FRAME, &[u64::from(reference), if key == 0 { DEFAULT_KEY } else { key }])?;
                let first = call(cpu, g, game, 0x8248_3A30, FRAME, &[u64::from(reference)])? as u32;
                g.set_u32(local(0xD0), g.u32(first)?)?;
                let second = call(cpu, g, game, 0x8248_3928, FRAME, &[u64::from(reference)])? as u32;
                g.set_u32(local(0xD4), g.u32(second)?)?;
                let record = call(cpu, g, game, 0x824F_2EA8, FRAME, &[u64::from(table), u64::from(index), u64::from(local(0x118))])? as u32;
                if record != 0 {
                    report(cpu, g, game, 0x120, index, record, sp)?;
                }
                release(cpu, g, game, reference, FRAME)?;
            }
        }
    }
    clear_args(g, sp)?;
    let (id, extra) = match mode {
        0x13 | 0x14 => (0x2031, 0x7D),
        0x37 => (0x207E, if g.u8(this.wrapping_add(0x199))? != 0 { 6 } else { 0x126 }),
        _ => (0x2029, 0x126),
    };
    post_struct(cpu, g, game, this, id, extra, sp)
}

/// `target([0x830CFDDC], id, block)`: an event post (`sub_824AA858`) or tag (`sub_824ACD00`).
fn post(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, target: u32, id: u64, block: u32) -> Result<()> {
    let sink = g.u32(EVENT_SINK)?;
    call(cpu, g, game, target, 0x1F0, &[u64::from(sink), id, u64::from(block)]).map(drop)
}

/// `sub_824AC560([0x830CFDDC], kind, index, sp+0xC0, [record+0x48], byte [record+0x4C])`.
#[allow(clippy::too_many_arguments)]
fn report(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, kind: u64, index: u32, record: u32, sp: u32) -> Result<()> {
    let sink = g.u32(EVENT_SINK)?;
    let (word, byte) = (g.u32(record.wrapping_add(0x48))?, g.u8(record.wrapping_add(0x4C))?);
    let args = [u64::from(sink), kind, u64::from(index), u64::from(sp.wrapping_add(0xC0)), u64::from(word), u64::from(byte)];
    call(cpu, g, game, 0x824A_C560, 0x1F0, &args).map(drop)
}

/// The frame's two argument blocks (`+0x90..+0xB8` and `+0xC0..+0xF8`) zeroed.
fn clear_args(g: &mut Guest, sp: u32) -> Result<()> {
    for offset in (0x90..0xB8).step_by(4).chain((0xC0..0xF8).step_by(4)) {
        g.set_u32(sp.wrapping_add(offset), 0)?;
    }
    Ok(())
}

/// A collection reference in the frame, unbound: `0, the zero block, 0, 0`.
fn empty_reference(g: &mut Guest, reference: u32) -> Result<()> {
    for (offset, word) in [(0, 0), (8, 0), (0xC, 0), (4, NO_FIELD)] {
        g.set_u32(reference.wrapping_add(offset), word)?;
    }
    Ok(())
}

/// The reference's collection released (`sub_82B69978`) when bound.
fn release(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, reference: u32, frame: u32) -> Result<()> {
    let bound = g.u32(reference)?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, frame, &[u64::from(bound)])?;
    }
    Ok(())
}

/// `sub_824A9A20([[this+0x1C]+0x40], id, ..)`: the argument block `+0xC0..+0xF8` copied to the stack
/// arguments at `+0x50`, r5..r9 the doublewords at `+0x90..+0xB0` and r10 `extra`.
fn post_struct(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, id: u64, extra: u64, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x1F0;
    let local = |offset: u32| sp.wrapping_add(offset);
    call(cpu, g, game, MEMCPY, FRAME, &[u64::from(local(0x50)), u64::from(local(0xC0)), 0x38])?;
    let target = g.u32(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x40))?;
    let args = [u64::from(target), id, g.u64(local(0x90))?, g.u64(local(0x98))?, g.u64(local(0xA0))?, g.u64(local(0xA8))?, g.u64(local(0xB0))?, extra];
    call(cpu, g, game, POST_STRUCT, FRAME, &args).map(drop)
}

// ------------------------------------------------------------------------------ sub_824DEEF0

/// `sub_824DEEF0(this, index, source)`: with a source position (`[source]`) and the world record
/// (`[0x83083C38] + 0x2F078`): the angle between the record's heading `+0x40` and the source's
/// direction from the record `+0x30`, both in the horizontal plane (`(x, z)`, normalized with
/// `vrsqrtefp` and two Newton steps), from the vector acos (`sub_82453298`, v1) in degrees; the cross
/// term's sign picks the side. Record `index` (`this + 0xB8·index`) splits its `+0xCC` weight `w`:
/// `+0x30` takes `1 − w` and the other record (`(index − 1) & 1`) takes `w`; the frame block at `+0x90`
/// goes to `sub_824DE400` with `index` and the pans (`+0x18`, `+0x20`, wrapped into `[0, 360]`), then
/// with the other index at 270 and 90. Without a source or record: virtual 0x1C with the entry
/// registers.
pub(crate) fn pan_records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u64, source: u64) -> Result<()> {
    const FRAME: u32 = 0x150;
    let position = if source as u32 == 0 { 0 } else { g.u32(source as u32)? };
    let record = if position == 0 { 0 } else { g.u32(g.u32(WORLD)?.wrapping_add(0x2_F078))? };
    if record == 0 {
        let target = g.u32(g.u32(this)?.wrapping_add(0x1C))?;
        return call(cpu, g, game, target, FRAME, &[u64::from(this), index, source]).map(drop);
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let x = fp::load_single(g, position.wrapping_add(8))?;
    let z = fp::load_single(g, position.wrapping_add(0x10))?;
    fp::store_single(g, local(0x70), x)?;
    fp::store_single(g, local(0x74), z)?;
    g.set_u64(local(0x78), 0)?;
    let (away, facing) = unsafe {
        let plane = vmx::lvx128(g, PLANE)?;
        let ahead = vmx::lvx128(g, record.wrapping_add(0x30))?;
        let ahead = _mm_castsi128_ps(vmx::perm_epi8(ahead, ahead, plane));
        let facing = vmx::lvx128(g, record.wrapping_add(0x40))?;
        let facing = _mm_castsi128_ps(vmx::perm_epi8(facing, facing, plane));
        let squares = vmx::vmulfp(facing, facing);
        let away = vmx::vsubfp(vmx::lvx128_ps(g, local(0x70))?, ahead);
        let away_squares = vmx::vmulfp(away, away);
        let facing = vmx::vmulfp(facing, sfx3::rsqrt(vmx::vaddfp(spl(squares, 0), spl(squares, 1))));
        let away = vmx::vmulfp(away, sfx3::rsqrt(vmx::vaddfp(spl(away_squares, 0), spl(away_squares, 1))));
        let product = vmx::vmulfp(away, facing);
        let dot = vmx::vaddfp(spl(product, 0), spl(product, 1));
        let clamped = vmx::vminfp(splat(g.u32(ONE)?), vmx::vmaxfp(splat(g.u32(MINUS_ONE)?), dot));
        vmx::stvx128_ps(g, local(0x70), clamped)?;
        let dot = fp::load_single(g, local(0x70))?;
        fp::store_single(g, local(0x50), dot)?;
        cpu.v[1] = std::mem::transmute::<__m128i, u128>(vmx::vspltw128::<{ vmx::SPLAT_W0 }>(vmx::lvlx128(g, local(0x50))?));
        (away, facing)
    };
    // 180 and 1/π go through the frame (`lfs`, `stfs`, `lvx`) before the call and are used after it.
    let half_turn = fp::single_to_bits(fp::load_single(g, HALF_TURN)?);
    let per_pi = fp::single_to_bits(fp::load_single(g, INV_PI)?);
    call(cpu, g, game, ACOS, FRAME, &[])?;
    let (cross, angle) = unsafe {
        let acos = std::mem::transmute::<u128, __m128>(cpu.v[1]);
        let skew = vmx::vmulfp(spl(away, 1), spl(facing, 0));
        let cross = vmx::vsubfp(vmx::vmulfp(spl(away, 0), spl(facing, 1)), skew);
        let degrees = vmx::vmulfp(splat(per_pi), vmx::vmulfp(acos, splat(half_turn)));
        vmx::stvx128_ps(g, local(0x60), cross)?;
        let cross = fp::load_single(g, local(0x60))?;
        vmx::stvx128_ps(g, local(0x60), degrees)?;
        (cross, fp::load_single(g, local(0x60))?)
    };
    let zero = fp::load_single(g, ZERO)?;
    let (right_angle, quarter, full) = (fp::load_single(g, DEGREES_270)?, fp::load_single(g, DEGREES_90)?, fp::load_single(g, FULL_TURN)?);
    let mut toward = fp::sub_single(angle, right_angle);
    let mut back = fp::sub_single(quarter, angle);
    if cross > zero {
        if angle > right_angle {
            back = fp::add_single(fp::sub_single(full, angle), quarter);
        }
    } else if angle < quarter {
        toward = fp::add_single(angle, quarter);
    }
    let wrap = |v: f64| {
        let v = if v > full { fp::sub_single(v, full) } else { v };
        if v < zero { fp::add_single(v, full) } else { v }
    };
    let record_of = |i: u32| this.wrapping_add(i.wrapping_mul(0xB8));
    let mine = record_of(index as u32);
    let weight = fp::load_single(g, mine.wrapping_add(0xCC))?;
    let left = wrap(fp::nmsub_single(weight, back, quarter));
    let right = wrap(fp::fmadd_single(weight, toward, right_angle));
    let other = (index as u32).wrapping_sub(1) & 1;
    let rest = fp::sub_single(fp::load_single(g, ONE)?, weight);
    fp::store_single(g, mine.wrapping_add(0x30), rest)?;
    fp::store_single(g, local(0xA8), right)?;
    g.set_u32(local(0x90), index as u32)?;
    fp::store_single(g, local(0xB0), left)?;
    fp::store_single(g, record_of(other).wrapping_add(0x30), weight)?;
    call(cpu, g, game, 0x824D_E400, FRAME, &[u64::from(this), u64::from(local(0x90))])?;
    fp::store_single(g, local(0xA8), right_angle)?;
    fp::store_single(g, local(0xB0), quarter)?;
    g.set_u32(local(0x90), other)?;
    call(cpu, g, game, 0x824D_E400, FRAME, &[u64::from(this), u64::from(local(0x90))]).map(drop)
}

// ------------------------------------------------------------------------------ sub_824E9FD8

/// `sub_824E9FD8(this)`: the player's rows `+0x2D8`/`+0x2DC` (3 for 0x8F) go to `+0xF0`/`+0x38`. The
/// parameter blocks at `+0xDC` and `+0x24`, when missing, are made ([`make_block`], level field
/// `0xC014A21D_0FF6EDBA` of the cache's `+0x8C` + 10) and, with the owner (`+0x1C`) on, refreshed
/// (`sub_82494A68`). `+0x198` against fields `0x729D6290_FB6A8E3B` and `0xE82237E2_D18B5C5F` (cache
/// `+0x5C`) picks the rows of `sub_82493E60` (1 when the first is below) and `sub_82493690` (0 when
/// `+0x198` is below the second, else 2). The frame keeps an empty collection reference at `+0xF0`
/// and the voice parameters `0, 1, 0, [[+0x10]+0x3C], 1, 1` at `+0x100`. With the owner on, the first
/// pair (`+0x36` clear, `+0x34` set) splices at `+0x24` with row `+0x38` and records `+0x3C`, `+0x64`,
/// `+0x8C`, `+0xB4`, the second (`+0xEE` clear, `+0xEC` set) at `+0xDC` with row `+0xF0` and records
/// `+0xF4`, `+0x11C`, `+0x144`, `+0x16C` ([`splice_pair`]). The reference is released.
pub(crate) fn build_splice_pairs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x190;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    let first = g.u8(at(0x36))? == 0 && g.u8(at(0x34))? != 0;
    let second = g.u8(at(0xEE))? == 0 && g.u8(at(0xEC))? != 0;
    let player = g.u32(at(0x20))?;
    let (row_b, row_a) = (g.u32(player.wrapping_add(0x2D8))?, g.u32(player.wrapping_add(0x2DC))?);
    let made_b = g.u32(at(0xDC))?;
    g.set_u32(at(0xF0), if row_b == 0x8F { 3 } else { row_b })?;
    g.set_u32(at(0x38), if row_a == 0x8F { 3 } else { row_a })?;
    if made_b == 0 || g.u32(at(0x24))? == 0 {
        let level = cache_word(g, game, 0x8C, 0xC014_A21D_0FF6_EDBA)?.wrapping_add(0xA);
        for slot in [at(0xDC), at(0x24)] {
            if g.u32(slot)? == 0 {
                make_block(cpu, g, game, slot, level, sp)?;
            }
        }
    }
    if g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))? != 0 {
        call(cpu, g, game, 0x8249_4A68, FRAME, &[u64::from(at(0x24))])?;
        call(cpu, g, game, 0x8249_4A68, FRAME, &[u64::from(at(0xDC))])?;
    }
    let pick = (cache_word(g, game, 0x5C, 0x729D_6290_FB6A_8E3B)? as i32) < (g.u32(at(0x198))? as i32);
    let limit = cache_word(g, game, 0x5C, 0xE822_37E2_D18B_5C5F)?;
    let pair: u64 = if (g.u32(at(0x198))? as i32) < (limit as i32) { 0 } else { 2 };
    let gain = fp::load_single(g, g.u32(at(0x10))?.wrapping_add(0x3C))?;
    empty_reference(g, local(0xF0))?;
    let (zero, one) = (fp::load_single(g, ZERO)?, fp::load_single(g, ONE)?);
    for (offset, value) in [(0x100, zero), (0x104, one), (0x108, zero), (0x10C, gain), (0x110, one), (0x114, one)] {
        fp::store_single(g, local(offset), value)?;
    }
    let pairs = [(first, at(0x24), at(0x38), [0x3C, 0x64, 0x8C, 0xB4]), (second, at(0xDC), at(0xF0), [0xF4, 0x11C, 0x144, 0x16C])];
    for (wanted, slot, row_at, records) in pairs {
        if wanted && g.u8(g.u32(at(0x1C))?.wrapping_add(0x48))? != 0 {
            splice_pair(cpu, g, game, this, slot, row_at, records.map(at), (pick, pair, zero), sp)?;
        }
    }
    release(cpu, g, game, local(0xF0), FRAME)
}

/// A 0x68-byte parameter block (`sub_828E2730`) set up by `sub_824B73E0(block, 0, 0, 0x1000, 0, 25000, 0,
/// 0)` with the stack arguments 7..=23 (`0x7FFF, 0, 0, 0, 0, 1, 0, 0, 1, 1`, six 0s, `level`) at the
/// original's `sp+0x54 + 8(n−7)`; `slot` keeps it (0 when the allocation fails).
fn make_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, level: u32, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x190;
    let block = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x68])?;
    let made = if block as u32 == 0 {
        0
    } else {
        for (n, word) in [0x7FFF, 0, 0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, level].into_iter().enumerate() {
            g.set_u32(sp.wrapping_add(0x54 + 8 * n as u32), word)?;
        }
        call(cpu, g, game, 0x824B_73E0, FRAME, &[block, 0, 0, 0x1000, 0, 0x61A8, 0, 0])?
    };
    g.set_u32(slot, made as u32)
}

/// One pair of [`build_splice_pairs`] on block slot `slot` (refreshed by `sub_82494B80`): the frame's
/// `+0xE4` starts at -1; `sub_82493E60(pick, [player+0x12C], n, [row_at], sp+0xE4)` for n = 0, 1 (stopping
/// at -1) binds the collection of `sub_82493448(found, [sp+0xE4])` (class `0x370AF270_4BFA6866`) to the
/// reference and copies its singles `+0x14..+0x4` (the second also `+0`) to `records[n] + 4..`; the first
/// takes `+0x18` from `sub_824940F8([+0x38], [player+0x12C], sp+0xE8)` (0 first) or its `+0`. Then
/// `sub_82493690(pair, [row_at], [player+0x2E4], n, sp+0xE4)` for n = 0, 1 (skipping -1). Each found row
/// starts its record ([`start_record`]).
#[allow(clippy::too_many_arguments)]
fn splice_pair(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32, row_at: u32, records: [u32; 4], (pick, pair, zero): (bool, u64, f64), sp: u32) -> Result<()> {
    const FRAME: u32 = 0x190;
    let at = |offset: u32| this.wrapping_add(offset);
    let local = |offset: u32| sp.wrapping_add(offset);
    call(cpu, g, game, 0x8249_4B80, FRAME, &[u64::from(slot)])?;
    g.set_u32(local(0xE4), u32::MAX)?;
    for n in 0..2 {
        let player = g.u32(at(0x20))?;
        let row = g.u32(row_at)?;
        let level = g.u32(player.wrapping_add(0x12C))?;
        let found = call(cpu, g, game, 0x8249_3E60, FRAME, &[u64::from(pick), u64::from(level), n, u64::from(row), u64::from(local(0xE4))])?;
        if found as i32 == -1 {
            break;
        }
        let which = g.u32(local(0xE4))?;
        let key = call(cpu, g, game, 0x8249_3448, FRAME, &[found, u64::from(which)])?;
        let collection = call(cpu, g, game, COLLECTION_OF, FRAME, &[0x370A_F270_4BFA_6866, key])?;
        call(cpu, g, game, ASSIGN_COLLECTION, FRAME, &[u64::from(local(0xF0)), collection])?;
        let record = records[n as usize];
        if n == 0 {
            fp::store_single(g, local(0xE8), zero)?;
            let player = g.u32(at(0x20))?;
            let row = g.u32(at(0x38))?;
            let data = g.u32(local(0xF4))?;
            for (i, from) in [0x14, 0x10, 0xC, 8, 4].into_iter().enumerate() {
                let value = fp::load_single(g, data.wrapping_add(from))?;
                fp::store_single(g, record.wrapping_add(4 + 4 * i as u32), value)?;
            }
            let level = g.u32(player.wrapping_add(0x12C))?;
            let got = call(cpu, g, game, 0x8249_40F8, FRAME, &[u64::from(row), u64::from(level), u64::from(local(0xE8))])?;
            let value = fp::load_single(g, if got as u8 != 0 { local(0xE8) } else { data })?;
            fp::store_single(g, record.wrapping_add(0x18), value)?;
        } else {
            let data = g.u32(local(0xF4))?;
            for (i, from) in [0x14, 0x10, 0xC, 8, 4, 0].into_iter().enumerate() {
                let value = fp::load_single(g, data.wrapping_add(from))?;
                fp::store_single(g, record.wrapping_add(4 + 4 * i as u32), value)?;
            }
        }
        start_record(cpu, g, game, slot, record, found, |_| Ok(which), sp)?;
    }
    for n in 0..2 {
        let player = g.u32(at(0x20))?;
        let row = g.u32(row_at)?;
        let level = g.u32(player.wrapping_add(0x2E4))?;
        let found = call(cpu, g, game, 0x8249_3690, FRAME, &[pair, u64::from(row), u64::from(level), n, u64::from(local(0xE4))])?;
        if found as i32 != -1 {
            start_record(cpu, g, game, slot, records[2 + n as usize], found, |g| g.u32(local(0xE4)), sp)?;
        }
    }
    Ok(())
}

/// A record's splice: `sub_82494550(slot, record)`, a 0x5C "Splice" block from the voice heap
/// (`sub_828AAC28`) started as a group (`sub_82975700(block, which as a signed byte, found,
/// [[record+0x24]])`, 0 when the block failed) kept at `record`, then its voices
/// (`sub_82975A60(group, &0u8 at sp+0xE0, sp+0x100)`).
#[allow(clippy::too_many_arguments)]
fn start_record(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, record: u32, found: u64, which: impl FnOnce(&Guest) -> Result<u32>, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x190;
    call(cpu, g, game, 0x8249_4550, FRAME, &[u64::from(slot), u64::from(record)])?;
    let heap = g.u32(VOICE_HEAP)?;
    let block = call(cpu, g, game, ALLOC_FLAGGED, FRAME, &[0x5C, u64::from(heap), u64::from(SPLICE), 0])?;
    let group = if block as u32 == 0 {
        0
    } else {
        let template = g.u32(g.u32(record.wrapping_add(0x24))?)?;
        let which = which(&*g)? as u8 as i8 as u64;
        call(cpu, g, game, START_GROUP, FRAME, &[block, which, found, u64::from(template)])?
    };
    g.set_u32(record, group as u32)?;
    g.set_u8(sp.wrapping_add(0xE0), 0)?;
    call(cpu, g, game, START_VOICES, FRAME, &[group, u64::from(sp.wrapping_add(0xE0)), u64::from(sp.wrapping_add(0x100))]).map(drop)
}
