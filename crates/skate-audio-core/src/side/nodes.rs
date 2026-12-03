//! Sound graph nodes: the objects whose virtuals the graph calls as it changes.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// `sub_828DF6F0(this, value)`: keep `value` at `+0x1C`, mark `+0x34`, call virtual 0x1C of each
/// object listed at `+0x20` (linked through `+4`, the link read after each call), then this
/// object's virtual 0x10.
pub(crate) fn set_and_notify(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64, value: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let at = this as u32;
    let mut node = g.u32(at.wrapping_add(0x20))?;
    g.set_u32(at.wrapping_add(0x1C), value as u32)?;
    g.set_u8(at.wrapping_add(0x34), 1)?;
    while node != 0 {
        let target = g.u32(g.u32(node)?.wrapping_add(0x1C))?;
        call(cpu, g, game, target, FRAME, &[u64::from(node)])?;
        node = g.u32(node.wrapping_add(4))?;
    }
    let target = g.u32(g.u32(at)?.wrapping_add(0x10))?;
    call(cpu, g, game, target, FRAME, &[this]).map(drop)
}

const SET_AND_NOTIFY: u32 = 0x828D_F6F0;

/// The tail call these setters end with: `sub_828DF6F0(this, value)` on the caller's own stack.
fn notify(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64, value: u64) -> Result<()> {
    call(cpu, g, game, SET_AND_NOTIFY, 0, &[this, value]).map(drop)
}

/// `sub_824F9508(this, value)`: `+0x40` = `value`, then [`set_and_notify`].
pub(crate) fn set_40(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, value) = (cpu.r[3], cpu.r[4]);
    g.set_u32((this as u32).wrapping_add(0x40), value as u32)?;
    notify(cpu, g, game, this, value)
}

/// `sub_824F8990(this, value)`: `+0x44` = `value`, `+0x40` = the clock's `[[0x830CFD94]+0x10]`, then
/// [`set_and_notify`].
pub(crate) fn set_44_and_clock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, value) = (cpu.r[3], cpu.r[4]);
    let clock = g.u32(g.u32(0x830C_FD94)?.wrapping_add(0x10))?;
    g.set_u32((this as u32).wrapping_add(0x44), value as u32)?;
    g.set_u32((this as u32).wrapping_add(0x40), clock)?;
    notify(cpu, g, game, this, value)
}

/// `sub_824F8ED0(this, source)`: five words of `source` to `+0x40`, `+0x54` = 0, then
/// [`set_and_notify`] (with `source` as the value).
pub(crate) fn copy_five(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, source) = (cpu.r[3], cpu.r[4]);
    let (at, from) = (this as u32, source as u32);
    for k in 0..5 {
        let word = g.u32(from.wrapping_add(4 * k))?;
        g.set_u32(at.wrapping_add(0x40 + 4 * k), word)?;
    }
    g.set_u32(at.wrapping_add(0x54), 0)?;
    notify(cpu, g, game, this, source)
}

/// `sub_824FA060(this, source)`: `source`'s 0x50-byte record to `+0x40` (a byte at `+8`, two singles
/// at `+0x34`/`+0x38`, the last 16 bytes as one aligned vector), then [`set_and_notify`] (with
/// `source` as the value).
pub(crate) fn copy_record(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let (this, source) = (cpu.r[3], cpu.r[4]);
    let (at, from) = (this as u32, source as u32);
    for offset in [0u32, 4] {
        let word = g.u32(from.wrapping_add(offset))?;
        g.set_u32(at.wrapping_add(0x40 + offset), word)?;
    }
    let byte = g.u8(from.wrapping_add(8))?;
    g.set_u8(at.wrapping_add(0x48), byte)?;
    for offset in (0xC..=0x30).step_by(4) {
        let word = g.u32(from.wrapping_add(offset))?;
        g.set_u32(at.wrapping_add(0x40 + offset), word)?;
    }
    for offset in [0x34u32, 0x38] {
        let value = crate::fp::load_single(g, from.wrapping_add(offset))?;
        crate::fp::store_single(g, at.wrapping_add(0x40 + offset), value)?;
    }
    let word = g.u32(from.wrapping_add(0x3C))?;
    g.set_u32(at.wrapping_add(0x7C), word)?;
    let (vector, block) = (from.wrapping_add(0x40) & !0xF, at.wrapping_add(0x80) & !0xF);
    for k in 0..4 {
        let word = g.u32(vector.wrapping_add(4 * k))?;
        g.set_u32(block.wrapping_add(4 * k), word)?;
    }
    notify(cpu, g, game, this, source)
}
