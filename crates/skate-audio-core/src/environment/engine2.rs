//! Round 22: engine-side boot code as engine ports ([`Ports`]): the audio framework's root graphs
//! (`sub_828DD760`'s class lookups, the `SFX Master` FE graph `sub_828DDF78`, the `Music Master` and
//! `Speech Master` C8 VU buses `sub_828DDC58`/`sub_828DDDE8`), VuMeter's size, constructor and reset
//! (`sub_82B36E68`, `sub_82B36ED0`, `sub_82B36D88`), and thin wrappers over the natives of
//! `sub_82B46260`, `sub_82B46350` and memset `sub_82EE5E80`. Every `bl` and `bctrl` goes through
//! [`ecall`] with the registers the callee reads; floats use the helpers the interpreter uses.

use super::{Ports, ecall};
use crate::fp;
use crate::mathlib::Trig;
use crate::patch::Heap;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const REGISTER_CLASS: u32 = 0x82B4_6770;
const BUILD_GRAPH: u32 = 0x82B4_8C48;
const ENTER_CRITICAL: u32 = 0x82F9_CB44;
const LEAVE_CRITICAL: u32 = 0x82F9_CB54;
const CLASS_DEFAULTS: u32 = 0x82B4_6260;
const COPY_CLASS_ROWS: u32 = 0x82B4_6350;
const RESET_VU_METER: u32 = 0x82B3_6D88;
const MEMSET: u32 = 0x82EE_5E80;
/// Singles the originals load: 0.0, 1.0, 0.5, and the meter window 0.1875 (seconds per block).
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const HALF: u32 = 0x8209_975C;
const WINDOW: u32 = 0x822F_87BC;

// ---------------------------------------------------------------- the root graphs

/// The system's lock or unlock: its hook at `[[root+8] + hook]` (called with the registers as they
/// are), else `critical([system + 0x60])`.
fn guard<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
    frame: u32,
    root: u32,
    hook: u32,
    critical: u32,
) -> Result<()> {
    let system = g.u32(root.wrapping_add(8))?;
    let function = g.u32(system.wrapping_add(hook))?;
    if function != 0 {
        return ecall(cpu, g, host, function, frame, &[]).map(drop);
    }
    let section = g.u32(system.wrapping_add(0x60))?;
    ecall(cpu, g, host, critical, frame, &[u64::from(section)]).map(drop)
}

/// The class with four-character id `id` on the registry's list (links at `+0`, each 0x20 into its
/// class, the id at the class's `+0x24`), or 0.
fn find(g: &Guest, registry: u32, id: u32) -> Result<u32> {
    let mut link = g.u32(registry)?;
    while link != 0 {
        let class = link.wrapping_sub(0x20);
        link = g.u32(link)?;
        if g.u32(class.wrapping_add(0x24))? == id {
            return Ok(class);
        }
    }
    Ok(0)
}

/// `sub_828DD760(root)`: under the system's lock, the classes `Sub0 Scp0 Dac0 VuM0 Sen0` at root
/// `+0x30..+0x40`, then (after registering the descriptor 0x82FCE1C4 in the registry `[root+0xC]`)
/// `DCl0 Gai0 LI20 HI20` at `+0x44..+0x50`, 0 for a missing one. r3 is the unlock's.
pub(crate) fn class_lookups<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const FRAME: u32 = 0x60;
    let root = cpu.r[3] as u32;
    guard(cpu, g, host, FRAME, root, 0x54, ENTER_CRITICAL)?;
    let registry = g.u32(root.wrapping_add(0xC))?;
    for (k, id) in [0x5375_6230, 0x5363_7030, 0x4461_6330, 0x5675_4D30, 0x5365_6E30].into_iter().enumerate() {
        let class = find(g, registry, id)?;
        g.set_u32(root.wrapping_add(0x30 + 4 * k as u32), class)?;
    }
    ecall(cpu, g, host, REGISTER_CLASS, FRAME, &[u64::from(registry), 0xFFFF_FFFF_82FC_E1C4])?;
    let registry = g.u32(root.wrapping_add(0xC))?;
    for (k, id) in [0x4443_6C30, 0x4761_6930, 0x4C49_3230, 0x4849_3230].into_iter().enumerate() {
        let class = find(g, registry, id)?;
        g.set_u32(root.wrapping_add(0x44 + 4 * k as u32), class)?;
    }
    guard(cpu, g, host, FRAME, root, 0x58, LEAVE_CRITICAL)
}

/// A root graph (frame `frame_size` bytes): under the system's lock, the `Sub0` class's leading
/// `[class+0x29]` rows (8 bytes into its 40-byte rows at `[class+0x14]`) in the frame at `+0x50`
/// with the words {0x7FF7FFF3, name} over them, the module table at `+0x60` ({the words for the
/// first module else 0, class, 6} each), `sub_82B48C48(system, kind, n, table)`. The graph goes to
/// root `+slot` and its modules (`+0x50`) to `+slot+4`; the last module, the send, gets the `Sen0`
/// class's defaults (`sub_82B46260(class, 0, frame + 0x58)`) with {0x7FF7FFF4, `[system+0x34]`}
/// over them and is configured with them (its vtable `+4`). Then the unlock.
#[allow(clippy::too_many_arguments)]
fn root_graph<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
    frame_size: u32,
    kind: u64,
    name: u64,
    classes: &[u32],
    slot: u32,
) -> Result<()> {
    let root = cpu.r[3] as u32;
    guard(cpu, g, host, frame_size, root, 0x54, ENTER_CRITICAL)?;
    let frame = cpu.r[1].wrapping_sub(u64::from(frame_size));
    let (words, table) = (frame.wrapping_add(0x50), frame.wrapping_add(0x60));
    let submix = g.u32(root.wrapping_add(0x30))?;
    let rows = u64::from(g.u8(submix.wrapping_add(0x29))?);
    let source = g.u32(submix.wrapping_add(0x14))?;
    let end = words.wrapping_add(rows << 3);
    if (words as u32) < end as u32 {
        let count = ((end.wrapping_sub(words).wrapping_sub(1) as u32) >> 3) + 1;
        let (mut from, mut to) = (source.wrapping_sub(0x20), (words as u32).wrapping_sub(8));
        for _ in 0..count {
            from = from.wrapping_add(0x28);
            to = to.wrapping_add(8);
            let row = g.u64(from)?;
            g.set_u64(to, row)?;
        }
    }
    let mut modules = vec![submix];
    for &offset in classes {
        modules.push(g.u32(root.wrapping_add(offset))?);
    }
    // After the rows, so a long row set is overwritten as the original overwrites it.
    for (k, &class) in modules.iter().enumerate() {
        let entry = (table as u32).wrapping_add(12 * k as u32);
        g.set_u32(entry, if k == 0 { words as u32 } else { 0 })?;
        g.set_u32(entry.wrapping_add(4), class)?;
        g.set_u8(entry.wrapping_add(8), 6)?;
    }
    g.set_u32(words as u32, 0x7FF7_FFF3)?;
    g.set_u32((words as u32).wrapping_add(4), name as u32)?;
    let system = g.u32(root.wrapping_add(8))?;
    let count = modules.len() as u64;
    let graph = ecall(cpu, g, host, BUILD_GRAPH, frame_size, &[u64::from(system), kind, count, table])?;
    g.set_u32(root.wrapping_add(slot), graph as u32)?;
    g.set_u32(root.wrapping_add(slot + 4), graph.wrapping_add(0x50) as u32)?;
    let send = g.u32(root.wrapping_add(0x40))?;
    let defaults = words.wrapping_add(8);
    ecall(cpu, g, host, CLASS_DEFAULTS, frame_size, &[u64::from(send), 0, defaults])?;
    let system = g.u32(root.wrapping_add(8))?;
    let array = g.u32(root.wrapping_add(slot + 4))?;
    let input = g.u32(system.wrapping_add(0x34))?;
    g.set_u32(defaults as u32, 0x7FF7_FFF4)?;
    g.set_u32((defaults as u32).wrapping_add(4), input)?;
    let module = g.u32(array.wrapping_add(4 * (count as u32 - 1)))?;
    let configure = g.u32(g.u32(module)?.wrapping_add(4))?;
    ecall(cpu, g, host, configure, frame_size, &[u64::from(module), 0, defaults])?;
    guard(cpu, g, host, frame_size, root, 0x58, LEAVE_CRITICAL)
}

/// `sub_828DDF78(root)`: `SFX Master`, the FE graph `Sub0 DCl0 Gai0 LI20 HI20 Sen0` at root
/// `+0x28` ([`root_graph`]). r3 is the unlock's.
pub(crate) fn sfx_master_graph<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    root_graph(cpu, g, host, 0xC0, 0xFE, 0xFFFF_FFFF_8217_4A40, &[0x44, 0x48, 0x4C, 0x50, 0x40], 0x28)
}

/// `sub_828DDC58(root)`: `Music Master`, the C8 VU bus `Sub0 VuM0 Sen0` at root `+0x18`
/// ([`root_graph`]). r3 is the unlock's.
pub(crate) fn music_master_graph<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    root_graph(cpu, g, host, 0xA0, 0xC8, 0xFFFF_FFFF_8217_4A20, &[0x3C, 0x40], 0x18)
}

/// `sub_828DDDE8(root)`: `Speech Master`, the C8 VU bus `Sub0 VuM0 Sen0` at root `+0x20`
/// ([`root_graph`]). r3 is the unlock's.
pub(crate) fn speech_master_graph<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    root_graph(cpu, g, host, 0xA0, 0xC8, 0xFFFF_FFFF_8217_4A30, &[0x3C, 0x40], 0x20)
}

// ---------------------------------------------------------------- VuMeter

/// The meter's sample count `rate * 0.1875 + 0.5` (`fmadds`, `fctidz`, its low word) times the
/// `channels`, as bytes; `channels * 4` when that is 0.
fn meter_bytes(g: &Guest, rate: f64, channels: u32) -> Result<u32> {
    let (window, half) = (fp::single_from_bits(g.u32(WINDOW)?), fp::single_from_bits(g.u32(HALF)?));
    let samples = fp::fctidz(fp::fmadd_single(rate, window, half)) as u32;
    let bytes = samples.wrapping_mul(channels) << 2;
    Ok(if bytes == 0 { channels << 2 } else { bytes })
}

/// `sub_82B36E68(descriptor)`: VuMeter's size: [`meter_bytes`] of the rate `[[descriptor] + 0xC]`
/// (30.0 without parameters) and the channels byte `+8`, rounded up past 0x197 to 8, plus itself.
pub(crate) fn vu_meter_size<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    let descriptor = cpu.r[3] as u32;
    let params = g.u32(descriptor)?;
    let rate = g.u32(if params != 0 { params.wrapping_add(0xC) } else { 0x820D_4924 })?;
    let channels = u32::from(g.u8(descriptor.wrapping_add(8))?);
    let bytes = meter_bytes(g, fp::single_from_bits(rate), channels)?;
    cpu.r[3] = u64::from(bytes.wrapping_add(0x197) & !7) + u64::from(bytes);
    Ok(())
}

/// `sub_82B36ED0(instance, arg)`: VuMeter's constructor. Vtable 0x8231B9E4 (a null instance gets
/// none), its rows (`sub_82B46350(class, instance + 0x30)`, `+0x10` pointing there), `+0x186` 1;
/// from `arg` (`+4` the level, `+0xC` the rate) or 1.0 and 30.0: the rate at `+0x174`, the level
/// rounded (`+ 0.5`, `fctiwz`) at `+0x17C` (0x7FFFFFFF from 100.0 up or NaN), the blocks
/// `rate * 0.1875 + 0.5` (`fmuls`, `fadds`, `fctiwz`, at least 1) at `+0x178`, 48000.0 at `+0x170`,
/// the two buffers' offsets (each 0x197 on, to 8 within 64 KB) at `+0x180`/`+0x182`, `+0x184` 0;
/// the reset (`sub_82B36D88`); below 100.0, `+0x20` takes `(level * blocks) << 8` as a single and
/// the owner `[+0xC]`'s `+0x28` moves by the change. 1.
pub(crate) fn construct_vu_meter<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (this_raw, arg) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    if this != 0 {
        g.set_u32(this, 0x8231_B9E4)?;
    }
    let class = g.u32(at(0x14))?;
    g.set_u32(at(0x10), at(0x30))?;
    ecall(cpu, g, host, COPY_CLASS_ROWS, FRAME, &[u64::from(class), this_raw.wrapping_add(0x30)])?;
    g.set_u16(at(0x186), 1)?;
    let hundred = fp::single_from_bits(g.u32(0x820E_D57C)?);
    let half = fp::single_from_bits(g.u32(HALF)?);
    // `lfs`/`stfs` of the rate is a bit copy.
    let level = if arg == 0 {
        let level = fp::single_from_bits(g.u32(ONE)?);
        let rate = g.u32(0x820D_4924)?;
        g.set_u32(at(0x174), rate)?;
        g.set_u32(at(0x17C), fp::fctiwz_low_word(fp::add_single(level, half)))?;
        level
    } else {
        let level = fp::single_from_bits(g.u32(arg.wrapping_add(4))?);
        let rate = g.u32(arg.wrapping_add(0xC))?;
        g.set_u32(at(0x174), rate)?;
        let rounded = if level < hundred { fp::fctiwz_low_word(fp::add_single(level, half)) } else { 0x7FFF_FFFF };
        g.set_u32(at(0x17C), rounded)?;
        level
    };
    let rate = fp::single_from_bits(g.u32(at(0x174))?);
    let scaled = fp::mul_single(rate, fp::single_from_bits(g.u32(WINDOW)?));
    let blocks = fp::fctiwz_low_word(fp::add_single(scaled, half));
    g.set_u32(at(0x178), blocks)?;
    if (blocks as i32) <= 0 {
        g.set_u32(at(0x178), 1)?;
    }
    let channels = u32::from(g.u8(at(0x2A))?);
    let sample_rate = g.u32(0x822F_87CC)?;
    g.set_u32(at(0x170), sample_rate)?;
    let samples = fp::fctidz(fp::add_single(scaled, half)) as u32;
    let mut bytes = samples.wrapping_mul(channels) << 2;
    if bytes == 0 {
        bytes = channels << 2;
    }
    let first = (this.wrapping_add(0x197) & 0xFFF8).wrapping_sub(this);
    let second = (this.wrapping_add(bytes).wrapping_add(0x197) & 0xFFF8).wrapping_sub(this);
    g.set_u16(at(0x180), first as u16)?;
    g.set_u16(at(0x182), second as u16)?;
    g.set_u16(at(0x184), 0)?;
    ecall(cpu, g, host, RESET_VU_METER, FRAME, &[this_raw])?;
    if level < hundred {
        let count = g.u32(at(0x17C))?;
        let previous = fp::single_from_bits(g.u32(at(0x20))?);
        let blocks = g.u32(at(0x178))?;
        let owner = g.u32(at(0xC))?;
        let total = fp::word_to_single(count.wrapping_mul(blocks) << 8);
        let sum = fp::single_from_bits(g.u32(owner.wrapping_add(0x28))?);
        g.set_u32(owner.wrapping_add(0x28), fp::single_to_bits(fp::add_single(fp::sub_single(total, previous), sum)))?;
        g.set_u32(at(0x20), fp::single_to_bits(total))?;
    }
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82B36D88(instance)`: VuMeter's reset: 24 parameter slots {0x7FF7FFF1, 0.0} from `+0x30`,
/// the 32 floats `+0xF0..+0x170` cleared, and both buffers (at the offsets `+0x182`, `+0x180`)
/// zeroed for [`meter_bytes`] of the rate `+0x174` and channels `+0x2A` (memset `sub_82EE5E80`).
/// r3 is the last memset's.
pub(crate) fn reset_vu_meter<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    host: &mut Ports<'_, H, T>,
) -> Result<()> {
    const FRAME: u32 = 0x70;
    let this_raw = cpu.r[3];
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    // `lfs`/`stfs` of the 0.0 is a bit copy.
    let zero = g.u32(ZERO)?;
    for k in 0..24 {
        g.set_u32(at(0x34 + 8 * k), zero)?;
        g.set_u32(at(0x30 + 8 * k), 0x7FF7_FFF1)?;
    }
    for k in 0..8 {
        for offset in [0xF0, 0x110, 0x130, 0x150] {
            g.set_u32(at(offset + 4 * k), zero)?;
        }
    }
    let rate = fp::single_from_bits(g.u32(at(0x174))?);
    let channels = u32::from(g.u8(at(0x2A))?);
    let bytes = meter_bytes(g, rate, channels)?;
    // The second offset is read after the first memset, which may have cleared it.
    for offset in [0x182, 0x180] {
        let buffer = u64::from(g.u16(at(offset))?).wrapping_add(this_raw);
        ecall(cpu, g, host, MEMSET, FRAME, &[buffer, 0, u64::from(bytes)])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- wrappers

/// `sub_82B46260(class, index, out)`: a class's default rows ([`crate::classes::class_defaults`],
/// as its side port). r3 is left as it is.
pub(crate) fn class_defaults<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    crate::classes::class_defaults(g, cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5] as u32)
}

/// `sub_82B46350(class, out)`: a new instance's rows ([`crate::modules::copy_class_rows`]). r3 is
/// left as `class`.
pub(crate) fn copy_class_rows<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    crate::modules::copy_class_rows(g, cpu.r[3] as u32, cpu.r[4] as u32)
}

/// `sub_82EE5E80(dst, byte, len)`: memset ([`crate::mem::memset`], as its side port); r3 stays `dst`.
pub(crate) fn memset<H: Heap + ?Sized, T: Trig + ?Sized>(
    cpu: &mut Cpu,
    g: &mut Guest,
    _host: &mut Ports<'_, H, T>,
) -> Result<()> {
    crate::mem::memset(g, cpu.r[3] as u32, cpu.r[4] as u8, u64::from(cpu.r[5] as u32))
}
