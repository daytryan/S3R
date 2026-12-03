//! Engine-side boot code with native ports: the environment's send network (`sub_8248EEE8`), its
//! parameter modulators (`sub_824907D8`) and ReverbModel1's constructor chain. They run where the
//! environment's interpreter ran them ([`super::Ports`] as host) and reach their callees through
//! [`super::ecall`], so each is checked against its original under `SKATE_AUDIO_SHADOW`.

use super::{Ports, ecall};
use crate::mathlib::Trig;
use crate::patch::Heap;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// The bus root (`[0x830CFDBC]`): `+8` the audio system, `+0xC` the class registry, `+0x2C` the
/// default output's holder.
const BUS_ROOT: u32 = 0x830C_FDBC;
const REGISTER_CLASS: u32 = 0x82B4_6770;
const BUILD_GRAPH: u32 = 0x82B4_8C48;
const ENTER_CRITICAL: u32 = 0x82F9_CB44;
const LEAVE_CRITICAL: u32 = 0x82F9_CB54;
/// `sub_82B46260(class, index, out)`: a module's default parameter words.
const MODULE_PARAMS: u32 = 0x82B4_6260;

/// A `lis`-built address: the 64-bit register holds it sign-extended.
fn lis(address: u32) -> u64 {
    i64::from(address as i32) as u64
}

/// The audio system's lock: its callback at `+0x54` (registers as they are) or its critical
/// section `[+0x60]`.
fn lock<H: Heap + ?Sized, T: Trig + ?Sized>(cpu: &mut Cpu, g: &mut Guest, host: &mut Ports<'_, H, T>, frame: u32) -> Result<()> {
    let system = g.u32(g.u32(BUS_ROOT)?.wrapping_add(8))?;
    match g.u32(system.wrapping_add(0x54))? {
        0 => {
            let section = g.u32(system.wrapping_add(0x60))?;
            ecall(cpu, g, host, ENTER_CRITICAL, frame, &[u64::from(section)]).map(drop)
        }
        callback => ecall(cpu, g, host, callback, frame, &[]).map(drop),
    }
}

/// ... and its unlock: the callback at `+0x58` or the critical section.
fn unlock<H: Heap + ?Sized, T: Trig + ?Sized>(cpu: &mut Cpu, g: &mut Guest, host: &mut Ports<'_, H, T>, frame: u32) -> Result<()> {
    let system = g.u32(g.u32(BUS_ROOT)?.wrapping_add(8))?;
    match g.u32(system.wrapping_add(0x58))? {
        0 => {
            let section = g.u32(system.wrapping_add(0x60))?;
            ecall(cpu, g, host, LEAVE_CRITICAL, frame, &[u64::from(section)]).map(drop)
        }
        callback => ecall(cpu, g, host, callback, frame, &[]).map(drop),
    }
}

/// The registered class whose code (`+0x24`) is `code`, from the list node `head` (each node
/// `+0x20` into its class, linked through its first word); 0 when none.
fn class_with_code(g: &Guest, head: u32, code: u32) -> Result<u32> {
    let mut node = head;
    while node != 0 {
        let class = node.wrapping_sub(0x20);
        let next = g.u32(node)?;
        if g.u32(class.wrapping_add(0x24))? == code {
            return Ok(class);
        }
        node = next;
    }
    Ok(0)
}

/// The registry's class list head, `[[root + 0xC]]`.
fn class_list(g: &Guest) -> Result<u32> {
    g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0xC))?)
}

/// A class's default parameter doublewords (`byte [+0x29]` of them, every 0x28 bytes from
/// `[+0x14] + 8`) copied to `to` (the `ldu`/`stdu` loop).
fn copy_params(g: &mut Guest, class: u32, to: u32) -> Result<()> {
    let count = u32::from(g.u8(class.wrapping_add(0x29))?);
    let from = g.u32(class.wrapping_add(0x14))?;
    for k in 0..count {
        let word = g.u64(from.wrapping_add(8 + 0x28 * k))?;
        g.set_u64(to.wrapping_add(8 * k), word)?;
    }
    Ok(())
}

/// `BUILD_GRAPH(system, kind, modules, table)` on the audio system `[[root] + 8]`: the graph.
fn graph<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
    frame: u32,
    kind: u64,
    modules: u64,
    table: u32,
) -> Result<u32> {
    let system = g.u32(g.u32(BUS_ROOT)?.wrapping_add(8))?;
    Ok(ecall(cpu, g, host, BUILD_GRAPH, frame, &[u64::from(system), kind, modules, u64::from(table)])? as u32)
}

/// A module's configure (`vtable + 4`) `(module, 0, params)`.
fn configure<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
    frame: u32,
    module: u32,
    params: u32,
) -> Result<()> {
    let function = g.u32(g.u32(module)?.wrapping_add(4))?;
    ecall(cpu, g, host, function, frame, &[u64::from(module), 0, u64::from(params)]).map(drop)
}

/// `sub_8248EEE8(manager)`: the environment's send network, under the audio system's lock. Nine
/// module classes are registered (ReverbModel1's `0x82FD20F4` first), the ones it uses found by
/// code, and thirteen graphs built from module tables on the frame: `C7` (`EnvSendSub`), two `C8`
/// (`EnvSub`), two `C9` reverbs (`RvrbSub`: Sub0 Del0 RM10 Gai0 Sen0 Sen0), four `CA` filters
/// (`rvrbfiltsub`) and four `C9` delay-pans (`rvrbdelaysub`), stored at `manager + 0..0x30` with
/// their module tables at `+0x34..0x64`. Twenty Send configures then wire each graph's sends (Sen0
/// parameters from `sub_82B46260` at the frame's `+0x50`, word 0 = 0x7FF7FFF4, word 1 = the
/// target's first module) to the next stage and the returns to the default output `[[root + 0x2C]]`.
pub(crate) fn build_network<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const FRAME: u32 = 0x280;
    const SUB: u32 = 0x5375_6230;
    const PI2: u32 = 0x5049_3230;
    const SEN: u32 = 0x5365_6E30;
    const GAI: u32 = 0x4761_6930;
    const DEL: u32 = 0x4465_6C30;
    const RM1: u32 = 0x524D_3130;
    const HI2: u32 = 0x4849_3230;
    const LI2: u32 = 0x4C49_3230;
    const PN2: u32 = 0x506E_3231;
    const NAMED: u32 = 0x7FF7_FFF3;
    const TUNED: u32 = 0x7FF7_FFF1;
    const SEND: u32 = 0x7FF7_FFF4;
    let manager = cpu.r[3] as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| sp.wrapping_add(offset);
    lock(cpu, g, host, FRAME)?;
    for descriptor in [
        0x82FD_20F4,
        0x82FD_1788,
        0x82FC_E0E0,
        0x82FC_E910,
        0x82FC_F3D8,
        0x82FC_E4CC,
        0x82FD_2358,
        0x82FC_E3BC,
        0x82FD_11D4,
    ] {
        let registry = g.u32(g.u32(BUS_ROOT)?.wrapping_add(0xC))?;
        ecall(cpu, g, host, REGISTER_CLASS, FRAME, &[u64::from(registry), lis(descriptor)])?;
    }

    // C7 `EnvSendSub`: Sub0 Sen0 Sen0.
    let head = class_list(g)?;
    let sub = class_with_code(g, head, SUB)?;
    let pi2 = class_with_code(g, head, PI2)?;
    let sen = class_with_code(g, head, SEN)?;
    let gai = class_with_code(g, head, GAI)?;
    copy_params(g, sub, at(0x58))?;
    g.set_u32(at(0x1D4), sub)?;
    g.set_u32(at(0x1E0), sen)?;
    g.set_u32(at(0x1EC), sen)?;
    g.set_u32(at(0x1DC), 0)?;
    g.set_u32(at(0x1E8), 0)?;
    g.set_u8(at(0x1D8), 1)?;
    g.set_u32(at(0x58), NAMED)?;
    g.set_u32(at(0x1D0), at(0x58))?;
    g.set_u32(at(0x5C), 0x8224_DC24)?;
    g.set_u8(at(0x1E4), 1)?;
    g.set_u8(at(0x1F0), 1)?;
    let built = graph(cpu, g, host, FRAME, 0xC7, 3, at(0x1D0))?;
    g.set_u32(manager, built)?;
    g.set_u32(manager.wrapping_add(0x34), built.wrapping_add(0x50))?;

    // Two C8 `EnvSub`: Sub0 Gai0 PI20 Sen0 Sen0 Sen0.
    g.set_u32(at(0x5C), 0x8224_DC30)?;
    g.set_u32(at(0x134), sub)?;
    g.set_u32(at(0x140), gai)?;
    g.set_u32(at(0x14C), pi2)?;
    g.set_u32(at(0x58), NAMED)?;
    g.set_u32(at(0x130), at(0x58))?;
    g.set_u8(at(0x138), 1)?;
    g.set_u32(at(0x13C), 0)?;
    g.set_u8(at(0x144), 1)?;
    g.set_u32(at(0x148), 0)?;
    g.set_u8(at(0x150), 1)?;
    g.set_u32(at(0x154), 0)?;
    g.set_u32(at(0x158), sen)?;
    g.set_u8(at(0x15C), 1)?;
    g.set_u32(at(0x160), 0)?;
    g.set_u32(at(0x164), sen)?;
    g.set_u8(at(0x168), 1)?;
    g.set_u32(at(0x16C), 0)?;
    g.set_u32(at(0x170), sen)?;
    g.set_u8(at(0x174), 1)?;
    let built = graph(cpu, g, host, FRAME, 0xC8, 6, at(0x130))?;
    g.set_u32(manager.wrapping_add(4), built)?;
    g.set_u32(manager.wrapping_add(0x38), built.wrapping_add(0x50))?;
    let built = graph(cpu, g, host, FRAME, 0xC8, 6, at(0x130))?;
    g.set_u32(manager.wrapping_add(0x3C), built.wrapping_add(0x50))?;
    g.set_u32(manager.wrapping_add(8), built)?;

    // Two C9 `RvrbSub`: Sub0 Del0(0.16) RM10 Gai0 Sen0 Sen0.
    let head = class_list(g)?;
    let sub_b = class_with_code(g, head, SUB)?;
    let del = class_with_code(g, head, DEL)?;
    let rm1 = class_with_code(g, head, RM1)?;
    copy_params(g, sub_b, at(0x78))?;
    g.set_u32(at(0x78), NAMED)?;
    g.set_u32(at(0x7C), 0x8224_DC38)?;
    copy_params(g, del, at(0x60))?;
    g.set_u32(at(0x1B0), 0)?;
    g.set_u32(at(0x1B4), sen)?;
    g.set_u8(at(0x1B8), 1)?;
    g.set_u32(at(0x184), sub_b)?;
    g.set_u32(at(0x1BC), 0)?;
    g.set_u32(at(0x1C0), sen)?;
    g.set_u32(at(0x64), g.u32(0x8209_8E40)?)?;
    g.set_u8(at(0x1C4), 1)?;
    g.set_u32(at(0x190), del)?;
    g.set_u32(at(0x19C), rm1)?;
    g.set_u32(at(0x60), TUNED)?;
    g.set_u32(at(0x180), at(0x78))?;
    g.set_u8(at(0x188), 1)?;
    g.set_u32(at(0x18C), at(0x60))?;
    g.set_u8(at(0x194), 1)?;
    g.set_u32(at(0x198), 0)?;
    g.set_u8(at(0x1A0), 1)?;
    g.set_u32(at(0x1A4), 0)?;
    g.set_u32(at(0x1A8), gai)?;
    g.set_u8(at(0x1AC), 1)?;
    for (slot, table) in [(0xC, 0x40), (0x10, 0x44)] {
        let built = graph(cpu, g, host, FRAME, 0xC9, 6, at(0x180))?;
        g.set_u32(manager.wrapping_add(slot), built)?;
        g.set_u32(manager.wrapping_add(table), built.wrapping_add(0x50))?;
    }

    // Four CA `rvrbfiltsub`: Sub0 HI20 LI20 Gai0 Pn21(6) Sen0(6).
    let head = class_list(g)?;
    let sub_c = class_with_code(g, head, SUB)?;
    let hi2 = class_with_code(g, head, HI2)?;
    let li2 = class_with_code(g, head, LI2)?;
    let pn2 = class_with_code(g, head, PN2)?;
    copy_params(g, sub_c, at(0x70))?;
    g.set_u32(at(0x84), sub_c)?;
    g.set_u32(at(0x90), hi2)?;
    g.set_u32(at(0x70), NAMED)?;
    g.set_u32(at(0x74), 0x8224_DC40)?;
    g.set_u32(at(0x80), at(0x70))?;
    g.set_u8(at(0x88), 1)?;
    g.set_u32(at(0x8C), 0)?;
    g.set_u8(at(0x94), 1)?;
    g.set_u32(at(0x98), 0)?;
    g.set_u32(at(0x9C), li2)?;
    g.set_u8(at(0xA0), 1)?;
    g.set_u32(at(0xA4), 0)?;
    g.set_u32(at(0xA8), gai)?;
    g.set_u8(at(0xAC), 1)?;
    g.set_u32(at(0xB0), 0)?;
    g.set_u32(at(0xB4), pn2)?;
    g.set_u8(at(0xB8), 6)?;
    g.set_u32(at(0xBC), 0)?;
    g.set_u32(at(0xC0), sen)?;
    g.set_u8(at(0xC4), 6)?;
    for (slot, table) in [(0x14, 0x48), (0x18, 0x4C), (0x1C, 0x50), (0x20, 0x54)] {
        let built = graph(cpu, g, host, FRAME, 0xCA, 6, at(0x80))?;
        g.set_u32(manager.wrapping_add(slot), built)?;
        g.set_u32(manager.wrapping_add(table), built.wrapping_add(0x50))?;
    }

    // Four C9 `rvrbdelaysub`: Sub0 Del0(0.46) HI20 LI20 Gai0 Pn21(6) Sen0(6).
    let sub_d = class_with_code(g, class_list(g)?, SUB)?;
    copy_params(g, sub_d, at(0x68))?;
    g.set_u32(at(0x6C), 0x8224_DC4C)?;
    g.set_u32(at(0xD4), sub_d)?;
    g.set_u32(at(0xE0), del)?;
    g.set_u32(at(0x68), NAMED)?;
    g.set_u32(at(0x60), TUNED)?;
    g.set_u32(at(0x11C), sen)?;
    g.set_u8(at(0x120), 6)?;
    g.set_u32(at(0x64), g.u32(0x8208_ECE0)?)?;
    g.set_u32(at(0xD0), at(0x68))?;
    g.set_u8(at(0xD8), 1)?;
    g.set_u32(at(0xDC), at(0x60))?;
    g.set_u8(at(0xE4), 1)?;
    g.set_u32(at(0xE8), 0)?;
    g.set_u32(at(0xEC), hi2)?;
    g.set_u8(at(0xF0), 1)?;
    g.set_u32(at(0xF4), 0)?;
    g.set_u32(at(0xF8), li2)?;
    g.set_u8(at(0xFC), 1)?;
    g.set_u32(at(0x100), 0)?;
    g.set_u32(at(0x104), gai)?;
    g.set_u8(at(0x108), 1)?;
    g.set_u32(at(0x10C), 0)?;
    g.set_u32(at(0x110), pn2)?;
    g.set_u8(at(0x114), 6)?;
    g.set_u32(at(0x118), 0)?;
    for (slot, table) in [(0x24, 0x58), (0x28, 0x5C), (0x2C, 0x60), (0x30, 0x64)] {
        let built = graph(cpu, g, host, FRAME, 0xC9, 7, at(0xD0))?;
        g.set_u32(manager.wrapping_add(slot), built)?;
        g.set_u32(manager.wrapping_add(table), built.wrapping_add(0x50))?;
    }

    // The sends: Sen0's defaults, then each `{0x7FF7FFF4, target}` into a module's configure. A
    // `None` target reuses the previous one (the original stores nothing new there).
    ecall(cpu, g, host, MODULE_PARAMS, FRAME, &[u64::from(sen), 0, u64::from(at(0x50))])?;
    let table = |g: &Guest, slot: u32| -> Result<u32> { g.u32(manager.wrapping_add(slot)) };
    let output = |g: &Guest| -> Result<u32> { g.u32(g.u32(g.u32(BUS_ROOT)?.wrapping_add(0x2C))?) };
    // (target: `Some(table slot)` = that graph's first module, `Some(0)` = the default output.)
    const SENDS: [(Option<u32>, u32, u32); 20] = [
        (Some(0x38), 0x34, 4),
        (Some(0x3C), 0x34, 8),
        (Some(0x40), 0x38, 0xC),
        (Some(0x58), 0x38, 0x10),
        (Some(0x5C), 0x38, 0x14),
        (Some(0x48), 0x40, 0x10),
        (Some(0x4C), 0x40, 0x14),
        (Some(0), 0x48, 0x14),
        (None, 0x4C, 0x14),
        (Some(0), 0x58, 0x18),
        (None, 0x5C, 0x18),
        (Some(0x44), 0x3C, 0xC),
        (Some(0x60), 0x3C, 0x10),
        (Some(0x64), 0x3C, 0x14),
        (Some(0x50), 0x44, 0x10),
        (Some(0x54), 0x44, 0x14),
        (Some(0), 0x50, 0x14),
        (None, 0x54, 0x14),
        (None, 0x60, 0x18),
        (None, 0x64, 0x18),
    ];
    for (target, source, module) in SENDS {
        if let Some(target) = target {
            let first = match target {
                0 => output(g)?,
                slot => g.u32(table(g, slot)?)?,
            };
            g.set_u32(at(0x50), SEND)?;
            g.set_u32(at(0x54), first)?;
        }
        let module = g.u32(table(g, source)?.wrapping_add(module))?;
        configure(cpu, g, host, FRAME, module, at(0x50))?;
    }
    unlock(cpu, g, host, FRAME)
}

/// `sub_824907D8(manager)`: the fourteen parameter modulators at `manager + 0x18C` (0x20 bytes
/// each, copied from a template at the frame's `+0x50`: `{1.0, 0.0, 0.5, rate, rate, 0.0, the
/// parameter word it drives, 0}` with rate 1.0, 0.3 or 0.006), then, under the audio system's lock,
/// [`super::MODULATE`] registered as the "LFO Task" (`sub_82481BE0(system, manager + 0x34C,
/// MODULATE, manager + 0x184, name, 0, 0)`). Void.
pub(crate) fn build_modulators<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const FRAME: u32 = 0x90;
    const ONE: u32 = 0x3F80_0000;
    // Each record: the rate constant (`None` keeps the template's) and the driven word
    // `[[manager + slot] + offset]`.
    const RECORDS: [(Option<u32>, u32, u32); 14] = [
        (Some(ONE), 0x38, 8),
        (Some(0x820D_06C0), 0x58, 4),
        (None, 0x5C, 4),
        (None, 0x58, 0x14),
        (None, 0x5C, 0x14),
        (None, 0x3C, 8),
        (None, 0x60, 4),
        (None, 0x64, 4),
        (None, 0x60, 0x14),
        (None, 0x64, 0x14),
        (Some(0x8211_6288), 0x74, 4),
        (Some(ONE), 0x74, 8),
        (Some(0x8211_6288), 0x78, 4),
        (Some(ONE), 0x78, 8),
    ];
    let manager = cpu.r[3] as u32;
    let template = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    g.set_u32(template.wrapping_add(0x1C), 0)?;
    g.set_u32(template, ONE)?;
    g.set_u32(template.wrapping_add(4), 0)?;
    g.set_u32(template.wrapping_add(8), g.u32(0x8209_975C)?)?;
    g.set_u32(template.wrapping_add(0x14), 0)?;
    for (k, (rate, slot, offset)) in RECORDS.into_iter().enumerate() {
        if let Some(rate) = rate {
            let bits = if rate == ONE { ONE } else { g.u32(rate)? };
            g.set_u32(template.wrapping_add(0xC), bits)?;
            g.set_u32(template.wrapping_add(0x10), bits)?;
        }
        let word = g.u32(g.u32(manager.wrapping_add(slot))?.wrapping_add(offset))?;
        g.set_u32(template.wrapping_add(0x18), word)?;
        g.set_u32(template.wrapping_add(0x1C), 0)?;
        let record = manager.wrapping_add(0x18C + 0x20 * k as u32);
        for w in 0..8 {
            let value = g.u32(template.wrapping_add(4 * w))?;
            g.set_u32(record.wrapping_add(4 * w), value)?;
        }
    }
    lock(cpu, g, host, FRAME)?;
    let system = g.u32(g.u32(BUS_ROOT)?.wrapping_add(8))?;
    let context = u64::from(manager.wrapping_add(0x184));
    ecall(
        cpu,
        g,
        host,
        0x8248_1BE0,
        FRAME,
        &[u64::from(system), context + 0x1C8, lis(super::MODULATE), context, lis(0x8224_DC68), 0, 0],
    )?;
    unlock(cpu, g, host, FRAME)
}

/// `sub_82481BE0(system, node, task, context, name, bucket, flag)`: a scheduler task registered on
/// the engine heap (the side port's [`crate::grain::player::register_instance`]); 0 or -1.
pub(crate) fn register_task<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    let r = |i: usize| cpu.r[i] as u32;
    let status = crate::grain::player::register_instance(g, &mut *host.heap, r(3), r(4), r(5), r(6), r(7), r(8), cpu.r[9] as u8)?;
    cpu.r[3] = if status & 0xFF == 0 { 0 } else { u64::MAX };
    Ok(())
}

/// `sub_82F52FB8(dst, src, len)`: memcpy (the side port's [`crate::mem::memcpy`]); `r3` stays dst.
pub(crate) fn memcpy<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    crate::mem::memcpy(g, cpu.r[3] as u32, cpu.r[4] as u32, u64::from(cpu.r[5] as u32))
}

/// `sub_82B2E788(this)`: ReverbModel1's base constructor: vtable 0x8231B984, the name "Unknown"
/// (0x820ED908) at `+0x150`, `+0x158` 3, three `{0, 0, 1, 1, 0.0, 0.0}` lanes from `+0x48`, six
/// `{0, 0, 2, 1, 0.0 x5}` lanes from `+0x1E4`, nine zeroed 0x3C-byte delay records (`+0x90`,
/// `+0x2BC`) and the rest 0; `r3` stays this.
pub(crate) fn reverb_base<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    let this = cpu.r[3] as u32;
    let word = |g: &mut Guest, offset: u32, value: u32| g.set_u32(this.wrapping_add(offset), value);
    word(g, 0, 0x8231_B984)?;
    for lane in 0..3 {
        let at = 0x48 + 0x18 * lane;
        for (k, value) in [0, 0, 1, 1, 0, 0].into_iter().enumerate() {
            word(g, at + 4 * k as u32, value)?;
        }
    }
    for record in (0..3).map(|k| 0x90 + 0x3C * k).chain((0..6).map(|k| 0x2BC + 0x3C * k)) {
        for k in 0..14 {
            word(g, record + 4 * k, 0)?;
        }
        g.set_u8(this.wrapping_add(record + 0x38), 0)?;
    }
    word(g, 0x150, 0x820E_D908)?;
    word(g, 0x144, 0)?;
    word(g, 0x154, 0)?;
    g.set_u8(this.wrapping_add(0x158), 3)?;
    for lane in 0..6 {
        let at = 0x1E4 + 0x24 * lane;
        for (k, value) in [0, 0, 2, 1, 0, 0, 0, 0, 0].into_iter().enumerate() {
            word(g, at + 4 * k as u32, value)?;
        }
    }
    Ok(())
}

/// `round(rate * [factor])` the way `sub_82B2FF88` rounds: the single product, then `fadds`/
/// `fsubs` of 0.5 away from zero (NaN takes the add) and `fctiwz`.
fn taps(g: &Guest, rate: f64, factor: u32) -> Result<u32> {
    let product = crate::fp::mul_single(rate, crate::fp::load_single(g, factor)?);
    let half = crate::fp::load_single(g, 0x8209_975C)?;
    let rounded = if product < 0.0 { crate::fp::sub_single(product, half) } else { crate::fp::add_single(product, half) };
    Ok(crate::fp::fctiwz_low_word(rounded))
}

/// `sub_82B2FF88(this)`: ReverbModel1's taps by its mode byte `+0x2A` at the rate `+0x44C`:
/// mode 1 one tap (0.006 s, gain 0.7), modes 2 and 4 two (0.00667/0.0054 s, 0.63/0.778), the rest
/// three (0.00667/0.006/0.0054 s, 0.63/0.7/0.778); the count at `+0x441`, gains from `+0x424`,
/// lengths in samples from `+0x430`. `r3` stays this.
pub(crate) fn reverb_taps<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const MS6: u32 = 0x8211_6288;
    const MS667: u32 = 0x822F_8A50;
    const MS54: u32 = 0x822F_8A58;
    const G70: u32 = 0x8211_61AC;
    const G63: u32 = 0x820B_A9D0;
    const G78: u32 = 0x822F_8A54;
    let this = cpu.r[3] as u32;
    let rate = crate::fp::load_single(g, this.wrapping_add(0x44C))?;
    let copy = |g: &mut Guest, offset: u32, constant: u32| -> Result<()> {
        let bits = g.u32(constant)?;
        g.set_u32(this.wrapping_add(offset), bits)
    };
    match g.u8(this.wrapping_add(0x2A))? {
        1 => {
            g.set_u8(this.wrapping_add(0x441), 1)?;
            copy(g, 0x424, G70)?;
            let length = taps(g, rate, MS6)?;
            g.set_u32(this.wrapping_add(0x430), length)
        }
        2 | 4 => {
            g.set_u8(this.wrapping_add(0x441), 2)?;
            copy(g, 0x424, G63)?;
            let length = taps(g, rate, MS667)?;
            g.set_u32(this.wrapping_add(0x430), length)?;
            copy(g, 0x428, G78)?;
            let length = taps(g, rate, MS54)?;
            g.set_u32(this.wrapping_add(0x434), length)
        }
        _ => {
            g.set_u8(this.wrapping_add(0x441), 3)?;
            copy(g, 0x424, G63)?;
            let length = taps(g, rate, MS667)?;
            g.set_u32(this.wrapping_add(0x430), length)?;
            copy(g, 0x428, G70)?;
            let length = taps(g, rate, MS6)?;
            g.set_u32(this.wrapping_add(0x434), length)?;
            copy(g, 0x42C, G78)?;
            let length = taps(g, rate, MS54)?;
            g.set_u32(this.wrapping_add(0x438), length)
        }
    }
}

/// `sub_82B2EC08(this, params)`: ReverbModel1's constructor. The base ([`reverb_base`]), the class
/// parameters into `+0x30` (`sub_82B46350([+0x14], this + 0x30)`, `+0x10` pointing there), 48000 Hz
/// at `+0x44C`, the tap count by mode, six delay lines (`DELAY_ALLOCATE(this + 0x2BC + 0x3C*k, 1,
/// 0, [this + 0x1EC + 0x24*k])`), the spread `2 / mode` (mode > 4: `2 / (mode - 1)`) at `+0x43C`,
/// the taps ([`reverb_taps`]) and one delay per tap; then its per-frame task (`sub_82B2F038`,
/// "ReverbModel1", node `+0x144`) is taken from the system's bucket-0x4A pool and listed at `+0x18`.
/// Returns 1, or 0 when the pool has no node. A `params` block is not ported (the zero tap set is
/// what every graph the game builds gets): it stops with an error.
pub(crate) fn reverb_construct<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const FRAME: u32 = 0xF0;
    const DELAY_ALLOCATE: u32 = 0x82B3_D590;
    const POOL_GROW: u32 = 0x82B3_9728;
    const POOL_TAKE: u32 = 0x82B3_95E8;
    let (this_raw, params) = (cpu.r[3], cpu.r[4]);
    let this = this_raw as u32;
    if this != 0 {
        ecall(cpu, g, host, 0x82B2_E788, FRAME, &[this_raw])?;
    }
    g.set_u32(this.wrapping_add(0x10), this.wrapping_add(0x30))?;
    let class = g.u32(this.wrapping_add(0x14))?;
    ecall(cpu, g, host, 0x82B4_6350, FRAME, &[u64::from(class), this_raw.wrapping_add(0x30)])?;
    let mode = g.u8(this.wrapping_add(0x2A))?;
    g.set_u32(this.wrapping_add(0x444), 0)?;
    g.set_u32(this.wrapping_add(0x448), 0x8211_47D0)?;
    let rate = g.u32(0x822F_87CC)?;
    g.set_u8(this.wrapping_add(0x442), 0)?;
    g.set_u32(this.wrapping_add(0x44C), rate)?;
    let tap_count = match mode {
        1 => 1u32,
        2 | 4 => 2,
        _ => 3,
    };
    g.set_u8(this.wrapping_add(0x441), tap_count as u8)?;
    g.set_u32(this.wrapping_add(0x160), 0)?;
    g.set_u32(this.wrapping_add(0x15C), 0)?;
    g.set_u32(this.wrapping_add(0x168), 0x3F80_0000)?;
    if params as u32 != 0 {
        return Err(crate::Error::new(0x82B2_EC08, "ReverbModel1 constructor with a parameter block: sub_82B2FE00/FEA8 are not ported"));
    }
    for k in 0..6u32 {
        let length = g.u32(this.wrapping_add(0x1EC + 0x24 * k))?;
        ecall(cpu, g, host, DELAY_ALLOCATE, FRAME, &[this_raw.wrapping_add(u64::from(0x2BC + 0x3C * k)), 1, 0, u64::from(length)])?;
    }
    let mode = g.u8(this.wrapping_add(0x2A))?;
    let mode_value = crate::fp::frsp(crate::fp::fcfid(i64::from(mode)));
    let two = crate::fp::load_single(g, 0x8206_0C50)?;
    let spread = if mode <= 4 {
        crate::fp::div_single(two, mode_value)
    } else {
        crate::fp::div_single(two, crate::fp::sub_single(mode_value, 1.0))
    };
    crate::fp::store_single(g, this.wrapping_add(0x43C), spread)?;
    ecall(cpu, g, host, 0x82B2_FF88, FRAME, &[this_raw])?;
    for k in 0..tap_count {
        let gain = g.u32(this.wrapping_add(0x424 + 4 * k))?;
        g.set_u32(this.wrapping_add(0x58 + 0x18 * k), gain)?;
        let spread = g.u32(this.wrapping_add(0x43C))?;
        g.set_u32(this.wrapping_add(0x5C + 0x18 * k), spread)?;
        let size = g.u32(this.wrapping_add(0x50 + 0x18 * k))?;
        let length = u64::from(g.u32(this.wrapping_add(0x430 + 4 * k))?).wrapping_add(2);
        ecall(cpu, g, host, DELAY_ALLOCATE, FRAME, &[this_raw.wrapping_add(u64::from(0x90 + 0x3C * k)), 1, length, u64::from(size)])?;
    }
    let system = g.u32(this.wrapping_add(8))?;
    let node = this.wrapping_add(0x144);
    g.set_u8(this.wrapping_add(0x440), 1)?;
    let pool = u64::from(system.wrapping_add(0x90));
    if g.u32(system.wrapping_add(0xAC))? == 0 {
        ecall(cpu, g, host, POOL_GROW, FRAME, &[pool, 0x4A])?;
    }
    let taken = ecall(cpu, g, host, POOL_TAKE, FRAME, &[pool, u64::from(node)])?;
    if taken as u8 != 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    g.set_u32(node.wrapping_add(8), this)?;
    g.set_u8(node.wrapping_add(0x14), 1)?;
    g.set_u8(node.wrapping_add(0x15), 1)?;
    g.set_u32(node.wrapping_add(0x10), 0)?;
    g.set_u32(node.wrapping_add(4), 0x82B2_F038)?;
    g.set_u32(node.wrapping_add(0xC), 0x8211_47B4)?;
    g.set_u8(this.wrapping_add(0x442), 1)?;
    let count = g.u8(this.wrapping_add(0x2B))?;
    g.set_u32(this.wrapping_add((u32::from(count) + 6) << 2), node)?;
    // Re-read: with four tasks listed the slot store reaches this byte.
    let count = g.u8(this.wrapping_add(0x2B))?;
    g.set_u8(this.wrapping_add(0x2B), count.wrapping_add(1))?;
    cpu.r[3] = 1;
    Ok(())
}
