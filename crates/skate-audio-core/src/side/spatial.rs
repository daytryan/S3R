//! The emitter system's spatial index: an octree walked with an explicit stack of boxes, and the
//! two box tests beside it. Ported from the disassembly; every vector op is lane-wise single
//! precision in the guest's vector mode (flush-to-zero), the selects and masks bitwise, as `vsel`,
//! `vand`, `vcmpgtfp`, `vcmpgefp` and `vcmpeqfp` compute them.

use crate::{Guest, Result};

type V = [u32; 4];

/// `lvx128`: the quadword at `ea & !15`.
fn lvx(g: &Guest, ea: u32) -> Result<V> {
    let a = ea & !15;
    Ok([g.u32(a)?, g.u32(a.wrapping_add(4))?, g.u32(a.wrapping_add(8))?, g.u32(a.wrapping_add(12))?])
}

/// `stvx128`: the quadword at `ea & !15`.
fn stvx(g: &mut Guest, ea: u32, v: V) -> Result<()> {
    let a = ea & !15;
    for (i, w) in v.iter().enumerate() {
        g.set_u32(a.wrapping_add(4 * i as u32), *w)?;
    }
    Ok(())
}

fn lanes(a: V, b: V, op: impl Fn(f32, f32) -> f32) -> V {
    std::array::from_fn(|i| op(f32::from_bits(a[i]), f32::from_bits(b[i])).to_bits())
}
fn add(a: V, b: V) -> V {
    lanes(a, b, |x, y| x + y)
}
fn sub(a: V, b: V) -> V {
    lanes(a, b, |x, y| x - y)
}
fn mul(a: V, b: V) -> V {
    lanes(a, b, |x, y| x * y)
}
fn mask(a: V, b: V, test: impl Fn(f32, f32) -> bool) -> V {
    std::array::from_fn(|i| if test(f32::from_bits(a[i]), f32::from_bits(b[i])) { u32::MAX } else { 0 })
}
/// `vsel vD,vA,vB,vC`: `vB` where `vC` is set, else `vA`.
fn sel(a: V, b: V, c: V) -> V {
    std::array::from_fn(|i| (a[i] & !c[i]) | (b[i] & c[i]))
}
fn and(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] & b[i])
}

/// `lis -0x7cf4 ; addi -0x22e0`: the half-extent factor.
const HALF: u32 = 0x830B_DD20;
/// The per-child select masks, 16 bytes each.
const CHILD_MASKS: u32 = 0x830B_DDC0;

/// `sub_82AD6D18(query)`: pop one box off the query's stack (`+0x27C0` the top, 48-byte entries:
/// min, max, node id at `+0x20`) and test the node's eight children's loose boxes against the query's
/// box (`+0x10`/`+0x20`). Children that are leaves (bit `k` of the node's `+6`) are appended to the
/// leaf list at `+0x27C8` (count `+0x27D8`, -1 = none, 0 with the node's own leaf `+4` kept at
/// `+0x27C4`); the others are pushed with their loose boxes.
pub(crate) fn query_step(g: &mut Guest, query: u32) -> Result<()> {
    let at = |offset: u32| query.wrapping_add(offset);
    let index = g.u32(at(0x27C0))?;
    g.set_u32(at(0x27C0), index.wrapping_sub(1))?;
    let entry = at(index.wrapping_mul(48));
    let node_id = u32::from(g.u16(entry.wrapping_add(0x20))?);
    let (lo, hi) = (lvx(g, entry)?, lvx(g, entry.wrapping_add(0x10))?);
    let nodes = g.u32(g.u32(at(0))?.wrapping_add(0x2C))?;
    let node = (node_id << 5).wrapping_add(nodes);
    g.set_u32(at(0x27D8), u32::MAX)?;
    let leaf = g.u16(node.wrapping_add(4))?;
    if leaf != 0xFFFF {
        g.set_u32(at(0x27D8), 0)?;
        g.set_u16(at(0x27C4), leaf)?;
    }
    let half = mul(sub(hi, lo), lvx(g, HALF)?);
    let (query_lo, query_hi) = (lvx(g, at(0x10))?, lvx(g, at(0x20))?);
    let (keep, beyond, below) = (lvx(g, 0x830B_DD90)?, lvx(g, 0x830B_DD60)?, lvx(g, 0x830B_DD30)?);
    let upper = add(hi, half);
    let lower = sub(lo, half);
    let past_upper = mask(query_lo, upper, |x, y| x > y);
    let past_lower = mask(lower, query_hi, |x, y| x > y);
    let m = and(and(keep, sel(keep, beyond, past_upper)), sel(keep, below, past_lower));
    let mut children = m[0] & m[1] & m[2];
    let mut k = 0u32;
    while children != 0 {
        if children & 1 != 0 {
            let child = node.wrapping_add(8 + 2 * k);
            if (u32::from(g.u16(node.wrapping_add(6))?) >> (k & 0xFFFF)) & 1 != 0 {
                let id = g.u16(child)?;
                if id != 0xFFFF {
                    let n = g.u32(at(0x27D8))?.wrapping_add(1);
                    g.set_u32(at(0x27D8), n)?;
                    g.set_u16(at(n.wrapping_add(0x13E2).wrapping_mul(2)), id)?;
                }
            } else {
                let top = g.u32(at(0x27C0))?.wrapping_add(1);
                let select = lvx(g, CHILD_MASKS + 16 * k)?;
                let pushed = at(top.wrapping_mul(48));
                stvx(g, pushed.wrapping_add(0x10), sel(upper, hi, select))?;
                stvx(g, pushed, sel(lo, lower, select))?;
                let top = g.u32(at(0x27C0))?;
                let id = g.u16(child)?;
                g.set_u16(at(top.wrapping_mul(48)).wrapping_add(0x50), id)?;
                g.set_u32(at(0x27C0), top.wrapping_add(1))?;
            }
        }
        children >>= 1;
        k += 1;
    }
    Ok(())
}

/// `sub_82AD6450(out, cell, query)`: 0xFF when, on some lane of the mask at `0x830BDB90`, `query`
/// reaches past both faces of `cell`'s loose box; otherwise the child picked by the lane bits
/// (`0x830BDDA0`) where `query` sits nearer the top face, with that child's loose box written to `out`.
pub(crate) fn child_holding(g: &mut Guest, out: u32, cell: u32, query: u32) -> Result<u32> {
    let (lo, hi) = (lvx(g, cell)?, lvx(g, cell.wrapping_add(0x10))?);
    let (query_lo, query_hi) = (lvx(g, query)?, lvx(g, query.wrapping_add(0x10))?);
    let zero = lvx(g, 0x8212_BF90)?;
    let half = mul(sub(hi, lo), lvx(g, HALF)?);
    let lower = sub(lo, half);
    let upper = add(hi, half);
    let below = sub(query_lo, lower);
    let above = sub(upper, query_hi);
    let spans = and(and(mask(zero, above, |x, y| x >= y), mask(zero, below, |x, y| x >= y)), lvx(g, 0x830B_DB90)?);
    // vcmpeqfp128. ; mfocrf: every lane compares equal to 0.0 (a set mask is a NaN, never equal).
    if mask(spans, zero, |x, y| x == y) != [u32::MAX; 4] {
        return Ok(0xFF);
    }
    let bits = sel(zero, lvx(g, 0x830B_DDA0)?, mask(below, above, |x, y| x > y));
    let child = bits[0] | bits[2] | bits[1];
    let select = lvx(g, CHILD_MASKS.wrapping_add(child << 4))?;
    stvx(g, out, sel(lo, lower, select))?;
    let hi = lvx(g, cell.wrapping_add(0x10))?;
    stvx(g, out.wrapping_add(0x10), sel(upper, hi, select))?;
    Ok(child)
}

/// `sub_82AD6530(a, b)`: 1 when the lane bits (`0x830BDDA0`) of the lanes where `a`'s top is under
/// `b`'s loose top, OR'd with those where `a`'s bottom is over the loose bottom, make exactly 7.
pub(crate) fn inside_loose(g: &Guest, a: u32, b: u32) -> Result<u32> {
    let (lo, hi) = (lvx(g, b)?, lvx(g, b.wrapping_add(0x10))?);
    let (a_lo, a_hi) = (lvx(g, a)?, lvx(g, a.wrapping_add(0x10))?);
    let (bits, zero) = (lvx(g, 0x830B_DDA0)?, lvx(g, 0x8212_BF90)?);
    Ok(fits_loose(lo, hi, a_lo, a_hi, bits, zero, lvx(g, HALF)?))
}

/// The test of `sub_82AD6530`, also inlined in `sub_82AD65D8`.
fn fits_loose(lo: V, hi: V, a_lo: V, a_hi: V, bits: V, zero: V, factor: V) -> u32 {
    let half = mul(sub(hi, lo), factor);
    let upper = add(hi, half);
    let lower = sub(lo, half);
    let x = sel(zero, bits, mask(upper, a_hi, |x, y| x > y));
    let y = sel(zero, bits, mask(a_lo, lower, |x, y| x > y));
    u32::from(x[2] | x[1] | x[0] | y[2] | y[1] | y[0] == 7)
}

/// `sub_82AD65D8(tree, parent, k, cell)`: turn child `k` of node `parent` (32-byte nodes at
/// `[tree+0x2C]`: parent, index, own chain, leaf bits, eight children, eight counts) into a new node
/// off the free list (`+0x28`), and re-file the emitters chained there: those whose link flag (`+7`)
/// is clear onto the new node's own chain, the others into the child of `cell` that
/// [`child_holding`] picks, flagged again by whether they fit that child's loose box (counted,
/// saturating at 255). The child's box goes through this function's frame at `sp - 0x100 + 0x70`,
/// as in the original, so a 0xFF pick reads what the frame last held there.
pub(crate) fn split_child(g: &mut Guest, tree: u32, parent: u32, k: u32, cell: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| tree.wrapping_add(offset);
    let child_box = sp.wrapping_sub(0x100).wrapping_add(0x70);
    let free = g.u32(at(0x28))?;
    let nodes = g.u32(at(0x2C))?;
    let fresh = (free << 5).wrapping_add(nodes);
    let parent_node = (parent << 5).wrapping_add(nodes);
    let slot = k.wrapping_add(4) << 1;
    let next_free = g.u16(fresh)?;
    let mut emitter = u32::from(g.u16(parent_node.wrapping_add(slot))?);
    g.set_u32(at(0x28), u32::from(next_free))?;
    g.set_u16(fresh, parent as u16)?;
    g.set_u16(fresh.wrapping_add(2), u16::from(k as u8))?;
    g.set_u16(fresh.wrapping_add(4), 0xFFFF)?;
    g.set_u16(fresh.wrapping_add(6), 0)?;
    let mut bit = 1u32;
    for m in 0..8 {
        g.set_u16(fresh.wrapping_add(8 + 2 * m), 0xFFFF)?;
        g.set_u8(fresh.wrapping_add(0x18 + m), 0)?;
        let bits = u32::from(g.u16(fresh.wrapping_add(6))?) | bit;
        bit = bit.rotate_left(1);
        g.set_u16(fresh.wrapping_add(6), bits as u16)?;
    }
    let id = (free & 0xFFFF) as u16;
    g.set_u16(parent_node.wrapping_add(slot), id)?;
    // slw: a shift of 32..=63 (bit 5 of the amount) clears.
    let cleared = if k & 0x20 != 0 { 0 } else { 1u32 << (k & 0x1F) };
    let bits = u32::from(g.u16(parent_node.wrapping_add(6))?) & !cleared;
    g.set_u16(parent_node.wrapping_add(6), bits as u16)?;
    if emitter == 0xFFFF {
        return Ok(());
    }
    let (zero, lane_bits) = (lvx(g, 0x8212_BF90)?, lvx(g, 0x830B_DDA0)?);
    loop {
        let link = (emitter << 3).wrapping_add(g.u32(at(0x30))?);
        let flagged = g.u8(link.wrapping_add(7))?;
        let next = g.u16(link.wrapping_add(2))?;
        if flagged != 0 {
            let own = (emitter << 5).wrapping_add(g.u32(at(0x34))?);
            let child = child_holding(g, child_box, cell, own)?;
            let factor = lvx(g, HALF)?;
            let own = (emitter << 5).wrapping_add(g.u32(at(0x34))?);
            let (hi, lo) = (lvx(g, child_box.wrapping_add(0x10))?, lvx(g, child_box)?);
            let fresh = (free << 5).wrapping_add(g.u32(at(0x2C))?);
            let child_slot = child.wrapping_add(4) << 1;
            let link = (emitter << 3).wrapping_add(g.u32(at(0x30))?);
            let (own_hi, own_lo) = (lvx(g, own.wrapping_add(0x10))?, lvx(g, own)?);
            g.set_u16(link.wrapping_add(2), 0xFFFF)?;
            g.set_u16(link, 0)?;
            g.set_u16(link.wrapping_add(4), id)?;
            g.set_u8(link.wrapping_add(6), child as u8)?;
            let fits = fits_loose(lo, hi, own_lo, own_hi, lane_bits, zero, factor);
            g.set_u8(link.wrapping_add(7), fits as u8)?;
            let chained = g.u16(fresh.wrapping_add(child_slot))?;
            g.set_u16(link.wrapping_add(2), chained)?;
            g.set_u16(fresh.wrapping_add(child_slot), emitter as u16)?;
            if fits != 0 {
                let count = fresh.wrapping_add(child).wrapping_add(0x18);
                let n = g.u8(count)?;
                if n < 0xFF {
                    g.set_u8(count, n + 1)?;
                }
            }
        } else {
            let fresh = (free << 5).wrapping_add(g.u32(at(0x2C))?);
            g.set_u16(link.wrapping_add(2), 0xFFFF)?;
            g.set_u16(link.wrapping_add(4), id)?;
            g.set_u16(link, 0)?;
            g.set_u8(link.wrapping_add(6), 0xFF)?;
            g.set_u8(link.wrapping_add(7), 0)?;
            let chained = g.u16(fresh.wrapping_add(4))?;
            g.set_u16(link.wrapping_add(2), chained)?;
            g.set_u16(fresh.wrapping_add(4), emitter as u16)?;
        }
        emitter = u32::from(next);
        if emitter == 0xFFFF {
            return Ok(());
        }
    }
}

fn or(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] | b[i])
}

/// `sub_82476158(query, out)`: the next emitter whose box overlaps the query's box, its id left in
/// `out`; 1 when one is found, 0 when the walk is done. A leaf's emitters chain through the links at
/// `[tree+0x30]` (8 bytes each, the next id at `+2`, 0xFFFF ends); `+0x27DC` is the next to test.
pub(crate) fn next_overlap(g: &mut Guest, query: u32, out: u32) -> Result<u32> {
    let at = |offset: u32| query.wrapping_add(offset);
    loop {
        let next = g.u32(at(0x27DC))?;
        g.set_u32(out, next)?;
        if next == 0xFFFF {
            let count = g.u32(at(0x27D8))?.wrapping_sub(1);
            g.set_u32(at(0x27D8), count)?;
            // `addic.`: cr0 from the low word.
            if (count as i32) < 0 {
                loop {
                    if g.u32(at(0x27C0))? == 0 {
                        return Ok(0);
                    }
                    query_step(g, query)?;
                    if g.u32(at(0x27D8))? as i32 >= 0 {
                        break;
                    }
                }
            }
            let count = g.u32(at(0x27D8))?;
            let id = g.u16(at(count.wrapping_add(0x13E2).wrapping_mul(2)))?;
            g.set_u32(out, u32::from(id))?;
        }
        let tree = g.u32(query)?;
        let link = (g.u32(out)? << 3).wrapping_add(g.u32(tree.wrapping_add(0x30))?);
        let chained = g.u16(link.wrapping_add(2))?;
        g.set_u32(at(0x27DC), u32::from(chained))?;
        let (query_lo, query_hi) = (lvx(g, at(0x10))?, lvx(g, at(0x20))?);
        let cell = (g.u32(out)? << 5).wrapping_add(g.u32(tree.wrapping_add(0x34))?);
        let (lo, hi) = (lvx(g, cell)?, lvx(g, cell.wrapping_add(0x10))?);
        let apart = or(mask(query_lo, hi, |x, y| x > y), mask(lo, query_hi, |x, y| x > y));
        // vsldoi128 by 12 behind a zero lane, then vcmpeqfp128. against zero: lanes 0-2 all clear.
        let shifted = [0, apart[0], apart[1], apart[2]];
        if mask([0; 4], shifted, |x, y| x == y) == [u32::MAX; 4] {
            return Ok(1);
        }
    }
}

/// `sub_82AD6830(tree, emitter, bounds)`: put `emitter` with box `bounds` in the octree. The box is
/// copied into the tree's table (`[tree+0x34]`); then, when it lies inside the root's box
/// (`tree+0`/`+0x10`), the walk goes down through the children holding it ([`child_holding`]) and,
/// at a leaf child, files it there ([`super::leaves::push_item`], flagged by [`inside_loose`]) and
/// splits that child ([`split_child`]) once it counts more than 3 with a free node left. Otherwise
/// it is chained on the node where the walk stopped (the root when it never started). The walk's
/// boxes live in the original's frame (`sp - 0xD0 + 0x50..0x90`).
pub(crate) fn insert(g: &mut Guest, tree: u32, emitter: u32, bounds: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| tree.wrapping_add(offset);
    let frame = sp.wrapping_sub(0xD0);
    let (cell, out) = (frame.wrapping_add(0x50), frame.wrapping_add(0x70));
    let entry = (emitter << 5).wrapping_add(g.u32(at(0x34))?);
    let lo = lvx(g, bounds)?;
    stvx(g, entry, lo)?;
    let hi = lvx(g, bounds.wrapping_add(0x10))?;
    stvx(g, entry.wrapping_add(0x10), hi)?;
    let own = (emitter << 5).wrapping_add(g.u32(at(0x34))?);
    let (root_lo, root_hi) = (lvx(g, tree)?, lvx(g, at(0x10))?);
    let mut node = g.u32(at(0x2C))?;
    stvx(g, cell.wrapping_add(0x10), root_hi)?;
    let (own_lo, own_hi) = (lvx(g, own)?, lvx(g, own.wrapping_add(0x10))?);
    let outside = or(mask(own_hi, root_hi, |x, y| x > y), mask(root_lo, own_lo, |x, y| x > y));
    stvx(g, cell, root_lo)?;
    let mut node_id = 0u32;
    // vsldoi128 by 12 behind a zero lane ; vcmpeqfp128. against zero: inside on all three axes.
    if mask([0; 4], [0, outside[0], outside[1], outside[2]], |x, y| x == y) == [u32::MAX; 4] {
        let own = (emitter << 5).wrapping_add(g.u32(at(0x34))?);
        let mut child = child_holding(g, out, cell, own)?;
        while child != 0xFF {
            let bits = u32::from(g.u16(node.wrapping_add(6))?);
            // srw: a shift of 32..=63 clears.
            let shift = child & 0x3F;
            let leaf = if shift >= 32 { 0 } else { (bits >> shift) & 1 };
            let (box_lo, box_hi) = (lvx(g, out)?, lvx(g, out.wrapping_add(0x10))?);
            stvx(g, cell, box_lo)?;
            stvx(g, cell.wrapping_add(0x10), box_hi)?;
            if leaf != 0 {
                let own = (emitter << 5).wrapping_add(g.u32(at(0x34))?);
                let fits = inside_loose(g, own, cell)?;
                super::leaves::push_item(g, tree, emitter, node_id, child, fits)?;
                let count = g.u8(node.wrapping_add(child).wrapping_add(0x18))?;
                if count > 3 && g.u32(at(0x28))? != 0xFFFF {
                    split_child(g, tree, node_id, child, cell, frame)?;
                }
                return Ok(());
            }
            let slot = child.wrapping_add(4) << 1;
            let boxes = g.u32(at(0x34))?;
            let nodes = g.u32(at(0x2C))?;
            node_id = u32::from(g.u16(node.wrapping_add(slot))?);
            node = (node_id << 5).wrapping_add(nodes);
            child = child_holding(g, out, cell, (emitter << 5).wrapping_add(boxes))?;
        }
    }
    let link = g.u32(at(0x30))?.wrapping_add(emitter << 3);
    let node = (node_id << 5).wrapping_add(g.u32(at(0x2C))?);
    g.set_u16(link.wrapping_add(2), 0xFFFF)?;
    g.set_u8(link.wrapping_add(6), 0xFF)?;
    g.set_u16(link, 0)?;
    g.set_u16(link.wrapping_add(4), node_id as u16)?;
    g.set_u8(link.wrapping_add(7), 0)?;
    let head = g.u16(node.wrapping_add(4))?;
    g.set_u16(link.wrapping_add(2), head)?;
    g.set_u16(node.wrapping_add(4), emitter as u16)
}
