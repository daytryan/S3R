//! Game-side audio ports, sixth batch: small lookups over the sound nodes and the Attrib cache, the
//! release of a group's upper bank slots, an instance copy, the listener range test, random draws
//! in two stored ranges, one module parameter set under its lock, and one more parameter block
//! ([`EE40`]). Every `bl` and `bctrl` goes through [`call`]. Float branches follow the
//! interpreter: an unordered compare takes `bge`/`ble`/`bne` only; record forms compare the low word.

use super::csis::{Block, W::{A, K}};
use super::leaves::{self, ATTRIB_CACHE};
use super::{banks, call, objects, sfx};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, vmx};

/// Rodata singles: 1.0, 30, 100, 0.01, -0.01.
const ONE: u32 = 0x8231_A844;
const THIRTY: u32 = 0x820D_4924;
const HUNDRED: u32 = 0x820E_D57C;
const HUNDREDTH: u32 = 0x820D_71E8;
const MINUS_HUNDREDTH: u32 = 0x822F_8B3C;
/// `*(0x830846B0)`: the module system; `[+0x1C]` holds its lock owner (`+8`) and module list (`+0xC`).
const MODULES: u32 = 0x8308_46B0;

const RELEASE_SLOT: u32 = 0x828D_C760;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const INDEXED_FIELD: u32 = 0x8248_4198;
const RNG: u32 = 0x82A8_AF10;
const CLASS_DEFAULTS: u32 = 0x82B4_6260;

/// `sub_824AF8C8`.
pub(crate) const EE40: Block = Block {
    slot: 0x8302_EE40,
    key: 0x8302_D4BC,
    words: &[
        (8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0)), (0x18, K(25000)), (0x1C, K(0)),
        (0x20, A(0, 10000)), (0x24, K(0x400)), (0x28, A(1, 14)), (0x2C, A(2, 3)), (0x30, A(3, 0x7FFF)),
        (0x34, A(4, 1)), (0x38, A(5, 1)), (0x3C, A(6, 1)), (0x40, A(7, 0x7FFF)), (0x44, A(8, 0x7FFF)),
    ],
};

/// `sub_828DCEE0(this, group)`: for each index of `group`'s entry (at `(group + 0x1B83)×0x1C`, its
/// count `+0xC` read again each pass) whose flag `+4 + index` is set, release the upper slot
/// (`sub_828DC760(this, group + 0x20, index, 1)`) and clear the flag once that slot is idle (0).
pub(crate) fn release_uppers(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, group: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let entry = this.wrapping_add((group as u32).wrapping_add(0x1B83).wrapping_mul(0x1C));
    let upper = (group as u32).wrapping_add(0x20);
    let mut index = 0u32;
    while (index as i32) < g.u32(entry.wrapping_add(0xC))? as i32 {
        let flag = entry.wrapping_add(4).wrapping_add(index);
        if g.u8(flag)? != 0 {
            call(cpu, g, game, RELEASE_SLOT, FRAME, &[u64::from(this), group.wrapping_add(0x20), u64::from(index), 1])?;
            if g.u32(banks::slot(this, upper, index))? == 0 {
                g.set_u8(flag, 0)?;
            }
        }
        index = index.wrapping_add(1);
    }
    Ok(())
}

/// `sub_82B69C58(this, source)`: assign the counted instance reference `source` to `this`: the
/// object held at `+0x10` is released (`sub_82B69978`) and cleared, the first 16 bytes and `+0x10`
/// copied, and the new one counted (`+4`, an atomic add on the console). The adapter returns `this`.
pub(crate) fn assign_instance(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, source: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let held = g.u32(this.wrapping_add(0x10))?;
    if held != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(held)])?;
        g.set_u32(this.wrapping_add(0x10), 0)?;
    }
    for offset in [0, 8] {
        let word = g.u64(source.wrapping_add(offset))?;
        g.set_u64(this.wrapping_add(offset), word)?;
    }
    let counted = g.u32(source.wrapping_add(0x10))?;
    g.set_u32(this.wrapping_add(0x10), counted)?;
    if counted != 0 {
        let count = g.u32(counted.wrapping_add(4))?;
        g.set_u32(counted.wrapping_add(4), count.wrapping_add(1))?;
    }
    Ok(())
}

/// `sub_82494E18(index)`: the word at `+0x10` of element `index` (0x5E when outside 0..0x5E, read
/// in place; inside, through `sub_82484198`) of field `0x4CA60755_8B1CF440` of `[[0x830CFDA4]+0x40]`.
pub(crate) fn indexed_word(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, index: u64) -> Result<u32> {
    const FRAME: u32 = 0x60;
    const KEY: u64 = 0x4CA6_0755_8B1C_F440;
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x40))?;
    let field = if (0..0x5E).contains(&(index as i32)) {
        call(cpu, g, game, INDEXED_FIELD, FRAME, &[u64::from(holder), index])? as u32
    } else {
        leaves::field_or_zero(g, game, holder, KEY, 0x5E)?
    };
    g.u32(field.wrapping_add(0x10))
}

/// `sub_824F8EF8(position)`: 1 when the vector at `position` lies within 30 of the listener
/// ([`sfx::distance`]; a NaN distance is not within).
pub(crate) fn near_listener(g: &Guest, position: u32) -> Result<u32> {
    let listener = g.u32(sfx::LISTENER)?;
    // SAFETY: the interpreter runs the same SSE4.1 lowerings unchecked.
    let distance = unsafe { sfx::distance(vmx::lvx128_ps(g, position)?, vmx::lvx128_ps(g, listener)?) };
    Ok(u32::from(fp::single_from_bits(distance) < fp::load_single(g, THIRTY)?))
}

/// The first node on `this`'s list (`[+0x10]`, linked through `+4`) that is on (`+0x34`) with id
/// `+0x54` equal to `id`, or 0.
fn find_node(g: &Guest, this: u32, id: u32) -> Result<u32> {
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 && !(g.u32(node.wrapping_add(0x54))? == id && g.u8(node.wrapping_add(0x34))? != 0) {
        node = g.u32(node.wrapping_add(4))?;
    }
    Ok(node)
}

/// `sub_824F2DF0(this, id, first, second)`: the node for `id` ([`find_node`]) fills `*first` (`+8`
/// 1 when its `+0x94` is above `+0x9C`, else 2; `+0`, `+4`, `+0xC` from `+0x60`, `+0x58`, `+0x5C`)
/// and `*second` (`+0`, `+4`, `+0x10`, `+0x14`, `+0xC` from `+0x64..=+0x74`; `+8` 2 when
/// `first+8` now reads 1, else 1). Returns its `+0x40`, or 0 without a node.
pub(crate) fn node_ranges(g: &mut Guest, this: u32, id: u32, first: u32, second: u32) -> Result<u32> {
    let node = find_node(g, this, id)?;
    if node == 0 {
        return Ok(0);
    }
    let at = |offset: u32| node.wrapping_add(offset);
    let above = fp::load_single(g, at(0x94))? > fp::load_single(g, at(0x9C))?;
    g.set_u32(first.wrapping_add(8), if above { 1 } else { 2 })?;
    let copies = [
        (first, 0x60), (first.wrapping_add(4), 0x58), (first.wrapping_add(0xC), 0x5C), (second, 0x64), (second.wrapping_add(4), 0x68),
        (second.wrapping_add(0x10), 0x6C), (second.wrapping_add(0x14), 0x70), (second.wrapping_add(0xC), 0x74),
    ];
    for (to, from) in copies {
        let word = g.u32(at(from))?;
        g.set_u32(to, word)?;
    }
    let single = g.u32(first.wrapping_add(8))? == 1;
    g.set_u32(second.wrapping_add(8), u32::from(single) + 1)?;
    g.u32(at(0x40))
}

/// `sub_824F2EA8(this, id, out)`: `*out` = 0, then each node for `id` (as [`find_node`], the search
/// going on past nodes without a link `+0xA0`) puts its `+0x40` in `*out`. Returns the first
/// link + 0x2C (as the 64-bit sum), or 0.
pub(crate) fn node_link(g: &mut Guest, this: u32, id: u32, out: u32) -> Result<u64> {
    let mut node = g.u32(this.wrapping_add(0x10))?;
    g.set_u32(out, 0)?;
    while node != 0 {
        if g.u32(node.wrapping_add(0x54))? == id && g.u8(node.wrapping_add(0x34))? != 0 {
            let word = g.u32(node.wrapping_add(0x40))?;
            let link = g.u32(node.wrapping_add(0xA0))?;
            g.set_u32(out, word)?;
            if link != 0 {
                return Ok(u64::from(link) + 0x2C);
            }
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    Ok(0)
}

/// `divwu ; mullw ; subf`: `x mod d` on words, `x` when `d` is 0 (the interpreter's divide by 0
/// gives 0).
fn modulo(x: u32, d: u32) -> u32 {
    x.wrapping_sub(x.checked_div(d).unwrap_or(0).wrapping_mul(d))
}

/// `sub_824CA318(this, single, word)`: draws in `this`'s ranges. `*single` = the low single
/// `+0x5C0`; unless it equals `+0x5C4` (a NaN never does), it becomes a random step of 0.01 (of
/// -0.01 when (`+0x5C4` − `+0x5C0`) × 100 truncates to 0 or less, its magnitude then the count)
/// below that count, plus `+0x5C0`. `*word` = the low word `+0x5C8`; unless it equals `+0x5CC`, a
/// random draw below their distance is added to it. The draws are `sub_82A8AF10`.
pub(crate) fn draw_ranges(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, single: u32, word: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = |offset: u32| this.wrapping_add(offset);
    let (low, high) = (fp::load_single(g, at(0x5C0))?, fp::load_single(g, at(0x5C4))?);
    fp::store_single(g, single, low)?;
    if low != high {
        let steps = fp::fctiwz_low_word(fp::mul_single(fp::sub_single(high, low), fp::load_single(g, HUNDRED)?));
        let up = (steps as i32) > 0;
        let draw = call(cpu, g, game, RNG, FRAME, &[])? as u32;
        let count = if (steps as i32) < 0 { steps.wrapping_neg() } else { steps };
        let unit = fp::load_single(g, if up { HUNDREDTH } else { MINUS_HUNDREDTH })?;
        fp::store_single(g, single, fp::mul_single(fp::word_to_single(modulo(draw, count)), unit))?;
        let drawn = fp::load_single(g, single)?;
        fp::store_single(g, single, fp::add_single(drawn, fp::load_single(g, at(0x5C0))?))?;
    }
    let (first, last) = (g.u32(at(0x5C8))?, g.u32(at(0x5CC))?);
    g.set_u32(word, first)?;
    if last == first {
        return Ok(());
    }
    // `subf.`: the record form compares the low word.
    let span = last.wrapping_sub(first);
    let span = if (span as i32) < 0 { span.wrapping_neg() } else { span };
    let draw = call(cpu, g, game, RNG, FRAME, &[])? as u32;
    let first = g.u32(at(0x5C8))?;
    g.set_u32(word, modulo(draw, span).wrapping_add(first))
}

/// The 'SnP1' module tag.
const SNP1: u32 = 0x536E_5031;
/// The 'Sen0' module tag.
const SEN0: u32 = 0x5365_6E30;

/// Inside the lock of `[[0x830846B0]+0x1C]+8` ([`objects::lock_at`]; the enter gets r3 as it
/// stands, the leave the object's result): `count` class defaults (`sub_82B46260`) of the `tag`
/// module (on the list at `[[[0x830846B0]+0x1C]+0xC]`, entries 0x20 into each module; 0 when none)
/// go to the frame (`sp+0x50`), `fill` adjusts them, and the object
/// `[[this + 0x430 + 4×index] + 4×[this + 0x2C×index + slot_at]]` takes them (virtual 4, r4 as the
/// defaults left it); `after` runs before the leave. Returns the parameters' frame address.
#[allow(clippy::too_many_arguments)]
fn post_to_module(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u32, frame: u32, (tag, count, slot_at): (u32, u64, u32), fill: impl FnOnce(&mut Guest, u32) -> Result<()>, after: impl FnOnce(&mut Guest) -> Result<()>) -> Result<u32> {
    let sp = (cpu.r[1] as u32).wrapping_sub(frame);
    let system = |g: &Guest| -> Result<u32> { g.u32(g.u32(MODULES)?.wrapping_add(0x1C)) };
    let r3 = cpu.r[3];
    let owner = g.u32(system(g)?.wrapping_add(8))?;
    objects::lock_at(cpu, g, game, owner, objects::ENTER, r3, frame)?;
    let module = module_by_tag(g, tag)?;
    let params = sp.wrapping_add(0x50);
    call(cpu, g, game, CLASS_DEFAULTS, frame, &[module, count, u64::from(params)])?;
    fill(g, params)?;
    let list = g.u32(this.wrapping_add(index.wrapping_add(0x10C) << 2))?;
    let slot = g.u32(this.wrapping_add(index.wrapping_mul(0x2C)).wrapping_add(slot_at))?;
    let object = g.u32(list.wrapping_add(slot << 2))?;
    let target = g.u32(g.u32(object)?.wrapping_add(4))?;
    let r4 = cpu.r[4];
    let r3 = call(cpu, g, game, target, frame, &[u64::from(object), r4, u64::from(params)])?;
    after(g)?;
    let owner = g.u32(system(g)?.wrapping_add(8))?;
    objects::lock_at(cpu, g, game, owner, objects::LEAVE, r3, frame)?;
    Ok(params)
}

/// `sub_82C5D938(this, index)`: 1 when byte `+0x426 + index` is clear. Otherwise the 'SnP1' module's
/// two defaults go to the object ([`post_to_module`]), the first replaced by the single
/// `+0x444 + 8×index`; 1 when the second default's value then reads 1.0.
pub(crate) fn set_module_single(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u64) -> Result<u32> {
    const FRAME: u32 = 0x80;
    let index32 = index as u32;
    if g.u8(this.wrapping_add(index32).wrapping_add(0x426))? == 0 {
        return Ok(1);
    }
    let fill = |g: &mut Guest, params: u32| {
        g.set_u32(params, crate::classes::TAG_SINGLE)?;
        let value = fp::load_single(g, this.wrapping_add(index32 << 3).wrapping_add(0x444))?;
        fp::store_single(g, params.wrapping_add(4), value)
    };
    let params = post_to_module(cpu, g, game, this, index32, FRAME, (SNP1, 2, 0), fill, |_| Ok(()))?;
    Ok(u32::from(fp::load_single(g, params.wrapping_add(0xC))? == fp::load_single(g, ONE)?))
}

/// `sub_82C5E7C8(this, index)`: 0 when byte `+0x474 + index` is clear. Otherwise the 'SnP1' module's
/// three defaults go to the object ([`post_to_module`]), the first replaced by the single
/// `+0x440 + 8×index`; 1 when the third default's value then reads nonzero.
pub(crate) fn post_module_single(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this, index) = (cpu.r[3] as u32, cpu.r[4] as u32);
    if g.u8(this.wrapping_add(index).wrapping_add(0x474))? == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let fill = |g: &mut Guest, params: u32| {
        g.set_u32(params, crate::classes::TAG_SINGLE)?;
        let value = fp::load_single(g, this.wrapping_add(index.wrapping_add(0x88) << 3))?;
        fp::store_single(g, params.wrapping_add(4), value)
    };
    let params = post_to_module(cpu, g, game, this, index, FRAME, (SNP1, 3, 0), fill, |_| Ok(()))?;
    cpu.r[3] = u64::from(fp::load_single(g, params.wrapping_add(0x14))? != 0.0);
    Ok(())
}

/// `sub_82C5E908(this, index)`: when byte `+0x474 + index` is set, the 'SnP1' module's four defaults
/// go to the object ([`post_to_module`]) as {the double at 0x822F8700, a single: `+0x440 + 8×index`,
/// the rest as defaulted}, and the byte is cleared.
pub(crate) fn post_module_pair(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this, index) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let flag = this.wrapping_add(index).wrapping_add(0x474);
    if g.u8(flag)? == 0 {
        return Ok(());
    }
    let fill = |g: &mut Guest, params: u32| {
        let head = g.u64(0x822F_8700)?;
        g.set_u64(params, head)?;
        g.set_u32(params.wrapping_add(8), crate::classes::TAG_SINGLE)?;
        let value = fp::load_single(g, this.wrapping_add(index.wrapping_add(0x88) << 3))?;
        fp::store_single(g, params.wrapping_add(0xC), value)
    };
    post_to_module(cpu, g, game, this, index, FRAME, (SNP1, 4, 0), fill, |_| Ok(()))?;
    g.set_u8(flag, 0)
}

/// `sub_82C5E668(this, index)`: unless `+0x2C×index + 0x10` is -1 or the module `+0x450 + 4×index`
/// is 0: the 'Sen0' module's object picked by `+0x2C×index + 0x10` ([`post_to_module`]) takes a null
/// pointer parameter, and the module `+0x450 + 4×index` is released ([`objects::release`]) and
/// cleared before the leave.
pub(crate) fn drop_module_pointer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x90;
    let (this, index) = (cpu.r[3] as u32, cpu.r[4] as u32);
    let held = this.wrapping_add((index.wrapping_add(0x114)) << 2);
    if g.u32(this.wrapping_add(index.wrapping_mul(0x2C)).wrapping_add(0x10))? as i32 == -1 || g.u32(held)? == 0 {
        return Ok(());
    }
    let fill = |g: &mut Guest, params: u32| {
        g.set_u32(params.wrapping_add(4), 0)?;
        g.set_u32(params, crate::classes::TAG_POINTER)
    };
    let after = |g: &mut Guest| {
        let module = g.u32(held)?;
        objects::release(g, module)?;
        g.set_u32(held, 0)
    };
    post_to_module(cpu, g, game, this, index, FRAME, (SEN0, 0, 0x10), fill, after).map(drop)
}

/// The module tagged `tag` on the list at `[[[0x830846B0]+0x1C]+0xC]` (entries 0x20 into each
/// module, the tag at its `+0x24`), or 0.
fn module_by_tag(g: &Guest, tag: u32) -> Result<u64> {
    let system = g.u32(g.u32(MODULES)?.wrapping_add(0x1C))?;
    let mut entry = g.u32(g.u32(system.wrapping_add(0xC))?)?;
    while entry != 0 {
        let candidate = u64::from(entry).wrapping_sub(0x20);
        entry = g.u32(entry)?;
        if g.u32((candidate as u32).wrapping_add(0x24))? == tag {
            return Ok(candidate);
        }
    }
    Ok(0)
}

/// `sub_82C5DFD8(this, value, number, second, first, index)`: the 'SnP1' module (looked up inside
/// the lock) gives five class defaults (`sub_82B46260`, frame `sp+0x60`), filled in as the double
/// `number` (`+8`), the string `first` + `second` (`sub_82F4DD20` "%s%s" into `sp+0xB0`; `+0x18`),
/// the pointer `value` (`+0x20`), the integer 'Spch' (`+0x30`) and the single 0 (`+0x38`). Inside the
/// lock again (the enter gets r3 = 0x53700000, as the original leaves it) the object
/// `[[this + 0x430 + 4×index] + 4×[this + 0x2C×index]]` takes them (virtual 4 with 5), and the last
/// default's value (`+0x44`) goes to the single `+0x444 + 8×index`. Returns 1.
pub(crate) fn post_speech_params(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x200;
    let (this, value, number, second, first, index) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5], cpu.r[6], cpu.r[7], cpu.r[8] as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let owner = |g: &Guest| -> Result<u32> { g.u32(g.u32(g.u32(MODULES)?.wrapping_add(0x1C))?.wrapping_add(8)) };
    let r3 = cpu.r[3];
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::ENTER, r3, FRAME)?;
    let module = module_by_tag(g, SNP1)?;
    let r3 = cpu.r[3];
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::LEAVE, r3, FRAME)?;
    let params = sp.wrapping_add(0x60);
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[module, 5, u64::from(params)])?;
    g.set_u32(sp.wrapping_add(0x84), value)?;
    fp::store_single(g, sp.wrapping_add(0x9C), 0.0)?;
    g.set_u32(sp.wrapping_add(0x80), crate::classes::TAG_POINTER)?;
    g.set_u64(sp.wrapping_add(0x68), f64::from(number as u32 as i32).to_bits())?;
    g.set_u32(sp.wrapping_add(0x98), crate::classes::TAG_SINGLE)?;
    let text = sp.wrapping_add(0xB0);
    call(cpu, g, game, 0x82F4_DD20, FRAME, &[u64::from(text), 0xFFFF_FFFF_820B_A8E8, first, second])?;
    g.set_u32(sp.wrapping_add(0x90), crate::classes::TAG_INTEGER)?;
    g.set_u32(sp.wrapping_add(0x7C), text)?;
    g.set_u32(sp.wrapping_add(0x78), crate::classes::TAG_STRING)?;
    g.set_u32(sp.wrapping_add(0x94), 0x5370_6368)?;
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::ENTER, 0x5370_0000, FRAME)?;
    let slot = g.u32(this.wrapping_add(index.wrapping_mul(0x2C)))?;
    let list = g.u32(this.wrapping_add(index.wrapping_add(0x10C) << 2))?;
    let object = g.u32(list.wrapping_add(slot << 2))?;
    let target = g.u32(g.u32(object)?.wrapping_add(4))?;
    let r3 = call(cpu, g, game, target, FRAME, &[u64::from(object), 5, u64::from(params)])?;
    let result = fp::load_single(g, sp.wrapping_add(0xA4))?;
    fp::store_single(g, this.wrapping_add(index << 3).wrapping_add(0x444), result)?;
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::LEAVE, r3, FRAME)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82C5DC80(this, value, number, second, first, desc, index)`: the module manager
/// (`[0x830846B0]`, virtual 0x1C with `[this+0x488]`, `[desc+0x10]`, `index`, `half[desc+0xC]`,
/// `second`, `[desc+0x20]` and a handle at `sp+0x50` preset to -1) makes the voice object; none
/// returns as the call left r3. The object goes to `+0x460 + 4×index` and takes `+0x40` =
/// `[this+0x488]`, `+0x38` = the kind, `+0x3C` = the size, `+0x48` = `index`, `+0x34` = the handle
/// (also `+0x41C + 4×index`; the kind to `+0x418 + 2×index`, the size to `+0x428 + 4×index`). Then,
/// like [`post_speech_params`] (the lookup's enter gets r3 = the handle), five 'SnP1' defaults at
/// `sp+0x60` get the start time (`[[[0x830846B0]+0x1C]+8]+8` plus the double at 0x822F8890 when byte
/// `+0x472 + index` is set, else plus the manager's virtual 0x10 of `([desc+0x10], index)`; byte
/// `+0x474 + index` follows the byte), go to the object `[this + 0x2C×index]` of the list, and the
/// last value lands in both singles `+0x440 + 8×index` and `+0x444 + 8×index`. Bytes `+0x426`,
/// `+0x470` and the object's `+0x5C` are set, `+0x478` copies `+0x476` (all `+ index`). Returns 1.
pub(crate) fn start_speech_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x210;
    let (this, value, number, second, first, desc, index_raw) = (cpu.r[3] as u32, cpu.r[4] as u32, cpu.r[5], cpu.r[6], cpu.r[7], cpu.r[8] as u32, cpu.r[9]);
    let index = index_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    let owner = |g: &Guest| -> Result<u32> { g.u32(g.u32(g.u32(MODULES)?.wrapping_add(0x1C))?.wrapping_add(8)) };
    let handle = sp.wrapping_add(0x50);
    let held = g.u32(at(0x488))?;
    g.set_u32(handle, u32::MAX)?;
    let manager = g.u32(MODULES)?;
    let create = g.u32(g.u32(manager)?.wrapping_add(0x1C))?;
    let args = [manager, held, g.u32(desc.wrapping_add(0x10))?].map(u64::from);
    let rest = [u64::from(g.u16(desc.wrapping_add(0xC))?), second, u64::from(g.u32(desc.wrapping_add(0x20))?), u64::from(handle)];
    let object = call(cpu, g, game, create, FRAME, &[args[0], args[1], args[2], index_raw, rest[0], rest[1], rest[2], rest[3]])? as u32;
    if object == 0 {
        return Ok(());
    }
    let slot = at(index.wrapping_add(0x118) << 2);
    let manager = g.u32(MODULES)?;
    g.set_u32(slot, object)?;
    let held = g.u32(at(0x488))?;
    g.set_u32(object.wrapping_add(0x40), held)?;
    let kind = g.u16(desc.wrapping_add(0xC))?;
    let voice = g.u32(slot)?;
    g.set_u16(voice.wrapping_add(0x38), kind)?;
    let size = g.u32(desc.wrapping_add(0x10))?;
    let voice = g.u32(slot)?;
    g.set_u32(voice.wrapping_add(0x3C), size)?;
    let voice = g.u32(slot)?;
    g.set_u32(voice.wrapping_add(0x48), index)?;
    let id = g.u32(handle)?;
    let kind = g.u16(desc.wrapping_add(0xC))?;
    g.set_u16(at(index.wrapping_add(0x20C) << 1), kind)?;
    let voice = g.u32(slot)?;
    g.set_u32(voice.wrapping_add(0x34), id)?;
    let id = g.u32(handle)?;
    g.set_u32(at(index.wrapping_add(0x107) << 2), id)?;
    let size = g.u32(desc.wrapping_add(0x10))?;
    g.set_u32(at(index.wrapping_add(0x10A) << 2), size)?;
    let lock = g.u32(g.u32(manager.wrapping_add(0x1C))?.wrapping_add(8))?;
    objects::lock_at(cpu, g, game, lock, objects::ENTER, u64::from(id), FRAME)?;
    let lock = owner(g)?;
    let module = module_by_tag(g, SNP1)?;
    let r3 = cpu.r[3];
    objects::lock_at(cpu, g, game, lock, objects::LEAVE, r3, FRAME)?;
    let params = sp.wrapping_add(0x60);
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[module, 5, u64::from(params)])?;
    let flags = this.wrapping_add(index);
    let start = if g.u8(flags.wrapping_add(0x472))? != 0 {
        let lead = fp::load_double(g, 0x822F_8890)?;
        let base = fp::load_double(g, owner(g)?.wrapping_add(8))?;
        g.set_u8(flags.wrapping_add(0x474), 1)?;
        base + lead
    } else {
        let manager = g.u32(MODULES)?;
        let function = g.u32(g.u32(manager)?.wrapping_add(0x10))?;
        let size = g.u32(desc.wrapping_add(0x10))?;
        call(cpu, g, game, function, FRAME, &[u64::from(manager), u64::from(size), index_raw])?;
        let offset = cpu.f[1];
        let base = fp::load_double(g, owner(g)?.wrapping_add(8))?;
        g.set_u8(flags.wrapping_add(0x474), 0)?;
        base + offset
    };
    g.set_u64(params, start.to_bits())?;
    g.set_u32(sp.wrapping_add(0x84), value)?;
    g.set_u32(sp.wrapping_add(0x98), crate::classes::TAG_SINGLE)?;
    let zero = fp::load_single(g, 0x8216_5A10)?;
    fp::store_single(g, sp.wrapping_add(0x9C), zero)?;
    g.set_u32(sp.wrapping_add(0x80), crate::classes::TAG_POINTER)?;
    g.set_u64(sp.wrapping_add(0x68), f64::from(number as u32 as i32).to_bits())?;
    let text = sp.wrapping_add(0xB0);
    call(cpu, g, game, 0x82F4_DD20, FRAME, &[u64::from(text), 0xFFFF_FFFF_820B_A8E0, first, second])?;
    g.set_u32(sp.wrapping_add(0x7C), text)?;
    g.set_u32(sp.wrapping_add(0x78), crate::classes::TAG_STRING)?;
    g.set_u32(sp.wrapping_add(0x90), crate::classes::TAG_INTEGER)?;
    g.set_u32(sp.wrapping_add(0x94), 0x5370_6368)?;
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::ENTER, 0x5370_0000, FRAME)?;
    let pick = g.u32(at(index.wrapping_mul(0x2C)))?;
    let list = g.u32(at(index.wrapping_add(0x10C) << 2))?;
    let target = g.u32(list.wrapping_add(pick << 2))?;
    let function = g.u32(g.u32(target)?.wrapping_add(4))?;
    let r3 = call(cpu, g, game, function, FRAME, &[u64::from(target), 5, u64::from(params)])?;
    let result = fp::load_single(g, sp.wrapping_add(0xA4))?;
    fp::store_single(g, at(index << 3).wrapping_add(0x444), result)?;
    fp::store_single(g, at(index.wrapping_add(0x88) << 3), result)?;
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::LEAVE, r3, FRAME)?;
    g.set_u8(flags.wrapping_add(0x426), 1)?;
    let voice = g.u32(slot)?;
    g.set_u8(voice.wrapping_add(0x5C), 1)?;
    let mirror = g.u8(flags.wrapping_add(0x476))?;
    g.set_u8(flags.wrapping_add(0x470), 1)?;
    g.set_u8(flags.wrapping_add(0x478), mirror)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_82C5CEF0(this, index)`: inside the module lock (the enter gets `this`), refresh speech voice
/// `index`'s effect modules ([`objects::post`], all id 0 unless said; module n is
/// `[[this + 0x430 + 4×index] + 4×[this + 0x2C×index + n]]`). With a voice object
/// `[this + 0x460 + 4×index]`: its byte `+0x4C` = (byte `+0x426` set and `+0x470` clear) and `+0x5C`
/// = byte `+0x470` (bytes `+ index`). Module 0x14 takes `[voice+8]` / 32767 × the single
/// `[voice+0xC]` (0 while byte `+0x484 + index` is set), 0x24 `[voice+0x10]` × the single at
/// 0x822F8C64, 8 `[voice+0x14]` / 4096 (0 at 0x100), 0x18 / 0x1C the words `[voice+0x18]` /
/// `[voice+0x1C]`, 0x20 `[voice+0x20]` / 32767 × `[voice+0xC]`; unless slot 0xC is -1 its module
/// takes the singles `[voice+0x24]`, `+0x28`, `+0x2C` as ids 0-2. With an aux record (`+0x450 +
/// 4×index` set; modules from `[this + 0x458 + 4×index]`), module 0x10 takes `[voice+0x50]` / 32767 ×
/// `[voice+0xC]`, the aux modules `+4` / `+0xC` the words `[voice+0x54]` / `[voice+0x58]`, and when
/// the single `[voice+0x30]` differs from `+0x468 + 4×index` the aux module `+8` takes it (at most
/// 0.15); it is then copied there. Without a voice: modules 0x14 and 8 take 1.0, 0x24, 0x18 and 0x20
/// (and 0x10 with the aux record) 0.0, 0x1C 25000. Last, byte `+0x470 + index` is cleared when module
/// 0's single `[[+0x10]+4]` equals `+0x440 + 8×index`. The leave gets r3 as the last post left it.
pub(crate) fn refresh_speech_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let (this_raw, index) = (cpu.r[3], cpu.r[4] as u32);
    let this = this_raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    let owner = |g: &Guest| -> Result<u32> { g.u32(g.u32(g.u32(MODULES)?.wrapping_add(0x1C))?.wrapping_add(8)) };
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::ENTER, this_raw, FRAME)?;
    let mut r3 = cpu.r[3];
    let (voice_at, record, list_at) = (at(index.wrapping_add(0x118) << 2), at(index.wrapping_mul(0x2C)), at(index.wrapping_add(0x10C) << 2));
    let (flags, held_at, aux_at) = (at(index), at(index.wrapping_add(0x114) << 2), at(index.wrapping_add(0x116) << 2));
    let module = |g: &Guest, field: u32| -> Result<u32> {
        let slot = g.u32(record.wrapping_add(field))?;
        let list = g.u32(list_at)?;
        g.u32(list.wrapping_add(slot << 2))
    };
    let to_single = |word: u32| fp::frsp(fp::fcfid(i64::from(word as i32)));
    let voice = g.u32(voice_at)?;
    if voice != 0 {
        let live = g.u8(flags.wrapping_add(0x426))? != 0 && g.u8(flags.wrapping_add(0x470))? == 0;
        g.set_u8(voice.wrapping_add(0x4C), u8::from(live))?;
        let playing = g.u8(flags.wrapping_add(0x470))?;
        let voice = g.u32(voice_at)?;
        g.set_u8(voice.wrapping_add(0x5C), playing)?;
        let unit = fp::load_single(g, 0x822F_8898)?;
        let zero = fp::load_single(g, 0x8216_5A10)?;
        // [voice+word] / 32767 × the single [voice+0xC], as fcfid/frsp/fmuls/fmuls.
        let scaled = |g: &Guest, word_at: u32| -> Result<f64> {
            let voice = g.u32(voice_at)?;
            let word = g.u32(voice.wrapping_add(word_at))?;
            Ok(fp::mul_single(fp::mul_single(to_single(word), unit), fp::load_single(g, voice.wrapping_add(0xC))?))
        };
        let level = if g.u8(flags.wrapping_add(0x484))? != 0 { zero } else { scaled(g, 8)? };
        r3 = objects::post(cpu, g, game, module(g, 0x14)?, 0, level, FRAME)?;
        let voice = g.u32(voice_at)?;
        let value = fp::mul_single(to_single(g.u32(voice.wrapping_add(0x10))?), fp::load_single(g, 0x822F_8C64)?);
        r3 = objects::post(cpu, g, game, module(g, 0x24)?, 0, value, FRAME)?;
        let voice = g.u32(voice_at)?;
        let word = g.u32(voice.wrapping_add(0x14))?;
        let value = if word as i32 == 0x100 { zero } else { fp::mul_single(to_single(word), fp::load_single(g, 0x822F_890C)?) };
        r3 = objects::post(cpu, g, game, module(g, 8)?, 0, value, FRAME)?;
        for field in [0x18u32, 0x1C] {
            let voice = g.u32(voice_at)?;
            let value = to_single(g.u32(voice.wrapping_add(field))?);
            r3 = objects::post(cpu, g, game, module(g, field)?, 0, value, FRAME)?;
        }
        let value = scaled(g, 0x20)?;
        r3 = objects::post(cpu, g, game, module(g, 0x20)?, 0, value, FRAME)?;
        if g.u32(record.wrapping_add(0xC))? as i32 != -1 {
            for (id, field) in [(0u32, 0x24u32), (1, 0x28), (2, 0x2C)] {
                let target = module(g, 0xC)?;
                let voice = g.u32(voice_at)?;
                let value = fp::load_single(g, voice.wrapping_add(field))?;
                r3 = objects::post(cpu, g, game, target, id, value, FRAME)?;
            }
        }
        if g.u32(held_at)? != 0 {
            let value = scaled(g, 0x50)?;
            r3 = objects::post(cpu, g, game, module(g, 0x10)?, 0, value, FRAME)?;
            for (slot, field) in [(4u32, 0x54u32), (0xC, 0x58)] {
                let voice = g.u32(voice_at)?;
                let value = to_single(g.u32(voice.wrapping_add(field))?);
                let target = g.u32(g.u32(aux_at)?.wrapping_add(slot))?;
                r3 = objects::post(cpu, g, game, target, 0, value, FRAME)?;
            }
            let last_at = at(index.wrapping_add(0x11A) << 2);
            let voice = g.u32(voice_at)?;
            let spread = fp::load_single(g, voice.wrapping_add(0x30))?;
            if spread != fp::load_single(g, last_at)? {
                let limit = fp::load_single(g, 0x8209_94B4)?;
                let target = g.u32(g.u32(aux_at)?.wrapping_add(8))?;
                r3 = objects::post(cpu, g, game, target, 0, if spread > limit { limit } else { spread }, FRAME)?;
            }
            let voice = g.u32(voice_at)?;
            let spread = fp::load_single(g, voice.wrapping_add(0x30))?;
            fp::store_single(g, last_at, spread)?;
        }
    } else {
        let one = fp::load_single(g, ONE)?;
        r3 = objects::post(cpu, g, game, module(g, 0x14)?, 0, one, FRAME)?;
        let zero = fp::load_single(g, 0x8216_5A10)?;
        r3 = objects::post(cpu, g, game, module(g, 0x24)?, 0, zero, FRAME)?;
        r3 = objects::post(cpu, g, game, module(g, 8)?, 0, one, FRAME)?;
        r3 = objects::post(cpu, g, game, module(g, 0x18)?, 0, zero, FRAME)?;
        let far = fp::load_single(g, 0x8211_61A4)?;
        r3 = objects::post(cpu, g, game, module(g, 0x1C)?, 0, far, FRAME)?;
        r3 = objects::post(cpu, g, game, module(g, 0x20)?, 0, zero, FRAME)?;
        if g.u32(held_at)? != 0 {
            r3 = objects::post(cpu, g, game, module(g, 0x10)?, 0, zero, FRAME)?;
        }
    }
    let first = module(g, 0)?;
    let reference = fp::load_single(g, at(index.wrapping_add(0x88) << 3))?;
    if fp::load_single(g, g.u32(first.wrapping_add(0x10))?.wrapping_add(4))? == reference {
        g.set_u8(flags.wrapping_add(0x470), 0)?;
    }
    let lock = owner(g)?;
    objects::lock_at(cpu, g, game, lock, objects::LEAVE, r3, FRAME)
}

/// `sub_82C5DA88(this, desc, index, flag)`: start the speech line `[desc]`. Of the two 0x10C-byte
/// banks at `+0x1F8`, the one whose first word is `[desc+0x10]` (-1 when neither, as the original
/// indexes it) holds a table of 16-byte entries (`+0x1FC`, `+0x200` of them) sorted by `+0xC`; a
/// binary search for `[desc]` finds the entry (returns 0 when none, or at address 0). Its file name
/// (`[entry+8]`) is copied to `sp+0x50` with the last three characters and the end replaced by the
/// word at 0x820BA8DC. With `p` = `[entry+4] + [desc+4] / 256`: a clear byte `flag` returns
/// [`post_speech_params`]`(this, p + 4, [p], name, bank + 0x204, index)`; a set one returns
/// [`start_speech_voice`]`(this, p + 4, [p], name, bank + 0x204, desc, index)`, and when that has a
/// set low byte the module manager's virtual 0x14(`[desc+0x10]`, `index`) goes to the single
/// `+0x47C + 4×index`.
pub(crate) fn begin_speech_line(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<()> {
    const FRAME: u32 = 0x180;
    let (this_raw, desc_raw, index_raw, flag) = (cpu.r[3], cpu.r[4], cpu.r[5], cpu.r[6] as u8);
    let (this, desc) = (this_raw as u32, desc_raw as u32);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let id = g.u32(desc)? as i32;
    let group = g.u32(desc.wrapping_add(0x10))?;
    let bank_of = |g: &Guest| -> Result<u64> {
        for k in 0..2u32 {
            if g.u32(this.wrapping_add(0x1F8 + 0x10C * k))? == group {
                return Ok(this_raw.wrapping_add(u64::from(0x10C * k)));
            }
        }
        Ok(this_raw.wrapping_sub(0x10C))
    };
    let bank = bank_of(g)? as u32;
    let mut hi = (g.u32(bank.wrapping_add(0x200))? as i32).wrapping_sub(1);
    if hi < 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let base = g.u32(bank.wrapping_add(0x1FC))?;
    let mut lo = 0i32;
    let entry = loop {
        let mid = lo.wrapping_add(hi) / 2;
        let entry = base.wrapping_add((mid as u32) << 4);
        let key = g.u32(entry.wrapping_add(0xC))? as i32;
        if id > key {
            lo = mid.wrapping_add(1);
        } else if id == key {
            break entry;
        } else {
            hi = mid.wrapping_sub(1);
        }
        if lo > hi {
            cpu.r[3] = 0;
            return Ok(());
        }
    };
    if entry == 0 {
        cpu.r[3] = 0;
        return Ok(());
    }
    let shift = (g.u32(desc.wrapping_add(4))? as i32) / 256;
    let p = u64::from(g.u32(entry.wrapping_add(4))?).wrapping_add(shift as i64 as u64);
    let number = g.u32(p as u32)?;
    let prefix = bank_of(g)?.wrapping_add(0x204);
    let source = g.u32(entry.wrapping_add(8))?;
    let name = sp.wrapping_add(0x50);
    let mut len = 0u32;
    loop {
        let byte = g.u8(source.wrapping_add(len))?;
        g.set_u8(name.wrapping_add(len), byte)?;
        if byte == 0 {
            break;
        }
        len = len.wrapping_add(1);
    }
    let suffix = g.u32(0x820B_A8DC)?;
    g.set_u32(name.wrapping_add(len).wrapping_sub(3), suffix)?;
    let (line, number, name) = (p.wrapping_add(4), u64::from(number), u64::from(name));
    if flag == 0 {
        call(cpu, g, game, 0x82C5_DFD8, FRAME, &[this_raw, line, number, name, prefix, index_raw])?;
        return Ok(());
    }
    let started = call(cpu, g, game, 0x82C5_DC80, FRAME, &[this_raw, line, number, name, prefix, desc_raw, index_raw])?;
    if started as u8 != 0 {
        let manager = g.u32(MODULES)?;
        let function = g.u32(g.u32(manager)?.wrapping_add(0x14))?;
        let group = g.u32(desc.wrapping_add(0x10))?;
        call(cpu, g, game, function, FRAME, &[u64::from(manager), u64::from(group), index_raw])?;
        let length = cpu.f[1];
        fp::store_single(g, this.wrapping_add((index_raw as u32).wrapping_add(0x11F) << 2), length)?;
    }
    cpu.r[3] = started;
    Ok(())
}
