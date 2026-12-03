//! The game's heaps: 0x6C-byte records at `[[0x830CFEEC]+4]+0xC1B4`, each heap object at `+0xC`
//! of its record (virtual 8 allocates, 0xC frees). The manager is made on first use
//! (`sub_828AB0E8`).

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const MANAGER: u32 = 0x830C_FEEC;
const SET_UP: u32 = 0x828A_B0E8;
/// The index of the current context's heap.
const CURRENT: u32 = 0x830B_D600;
const CURRENT_HEAP: u32 = 0x828A_AF88;

/// The record array, the manager set up first when it is not yet.
pub(crate) fn records(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32) -> Result<u32> {
    let mut manager = g.u32(MANAGER)?;
    if manager == 0 {
        call(cpu, g, game, SET_UP, frame, &[])?;
        manager = g.u32(MANAGER)?;
    }
    g.u32(g.u32(manager.wrapping_add(4))?.wrapping_add(0xC1B4))
}

/// `sub_828AAF88()`: the current context's heap.
pub(crate) fn current(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    let base = records(cpu, g, game, 0x60)?;
    let index = g.u32(CURRENT)?;
    cpu.r[3] = u64::from(base) + u64::from(index) * 0x6C + 0xC;
    Ok(())
}

/// `sub_828AAE90(size, heap, a, flags)` / `sub_828AAC28` (`flags | 0x0100_0000`): allocate from
/// heap number `heap` (all 64 bits of r4 scale the record). Returns the allocation's r3.
pub(crate) fn alloc_in(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, extra_flags: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let (size, index, a, flags) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6]);
    let base = records(cpu, g, game, FRAME)?;
    let heap = u64::from(base).wrapping_add(index.wrapping_mul(0x6C)).wrapping_add(0xC);
    let target = g.u32(g.u32(heap as u32)?.wrapping_add(8))?;
    call(cpu, g, game, target, FRAME, &[heap, size, a, flags | extra_flags]).map(drop)
}

/// Free `block` to the current heap, as the originals inline it: `sub_828AAF88`, then its virtual
/// 0xC with `(block, 0)`.
pub(crate) fn free_current(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, block: u64, frame: u32) -> Result<()> {
    let heap = call(cpu, g, game, CURRENT_HEAP, frame, &[])?;
    let target = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?;
    call(cpu, g, game, target, frame, &[heap, block, 0]).map(drop)
}

/// Destroy (virtual 0 with `r4 = 0`) and free the object in `slot`, then clear the slot.
pub(crate) fn destroy_in(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, frame: u32) -> Result<()> {
    let object = g.u32(slot)?;
    let target = g.u32(g.u32(object)?)?;
    call(cpu, g, game, target, frame, &[u64::from(object), 0])?;
    let block = g.u32(slot)?;
    free_current(cpu, g, game, u64::from(block), frame)?;
    g.set_u32(slot, 0)
}

/// `sub_824836B8(this)`: destroy and free each object in the `[[+0x54]+7]` slots from `+4`, then
/// free `this`. Returns `this`.
pub(crate) fn free_with_children(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = this as u32;
    let count = |g: &Guest| -> Result<i32> { Ok(i32::from(g.u8(g.u32(at.wrapping_add(0x54))?.wrapping_add(7))?)) };
    if count(g)? != 0 {
        let mut index = 0;
        loop {
            let slot = at.wrapping_add(4 + 4 * index as u32);
            if g.u32(slot)? != 0 {
                destroy_in(cpu, g, game, slot, FRAME)?;
            }
            index += 1;
            if index >= count(g)? {
                break;
            }
        }
    }
    free_current(cpu, g, game, this, FRAME)?;
    cpu.r[3] = this;
    Ok(())
}

/// `sub_828EB808(list, value)`: append a node holding `*value` (12 bytes from heap 14, tagged
/// "xcore::eastl_alloc") to the circular list `list` (`{next, prev, count}`). Returns the node.
pub(crate) fn push_back(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, list: u32, value: u32) -> Result<()> {
    const ALLOC_IN: u32 = 0x828A_AE90;
    const TAG: u64 = 0x822F_B850;
    let node = call(cpu, g, game, ALLOC_IN, 0x70, &[0xC, 0xE, TAG, 1])?;
    let at = node as u32;
    if node.wrapping_add(8) != 0 {
        let word = g.u32(value)?;
        g.set_u32(at.wrapping_add(8), word)?;
    }
    g.set_u32(at, list)?;
    let last = g.u32(list.wrapping_add(4))?;
    g.set_u32(at.wrapping_add(4), last)?;
    g.set_u32(last, at)?;
    let count = g.u32(list.wrapping_add(8))?;
    g.set_u32(list.wrapping_add(4), at)?;
    g.set_u32(list.wrapping_add(8), count.wrapping_add(1))
}

/// `sub_8298C8F0(size)`: allocate `size` bytes tagged "Unnamed" from the current heap.
pub(crate) fn alloc_current(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64) -> Result<()> {
    const FRAME: u32 = 0x60;
    let heap = call(cpu, g, game, CURRENT_HEAP, FRAME, &[])?;
    let target = g.u32(g.u32(heap as u32)?.wrapping_add(8))?;
    call(cpu, g, game, target, FRAME, &[heap, size, 0x8215_F340, 1]).map(drop)
}
