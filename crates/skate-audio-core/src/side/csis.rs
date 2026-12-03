//! The sound interface's own heap and post, each made under its mutex (handle at `0x830684F0`):
//! wait forever, the call, release. The heap is the object at `[0x83083CCC]`.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

const MUTEX: u32 = 0x8306_84F0;
const HEAP: u32 = 0x8308_3CCC;
/// "CsisAlloc", the tag of every allocation.
const TAG: u64 = 0x8217_474C;
const WAIT: u32 = 0x82ED_FEC0;
const RELEASE: u32 = 0x82ED_FF50;
/// The list of registered tables `find_entry` searches.
const TABLES: u32 = 0x830B_BE50;

/// `body` between the wait and the release; the handle is read again for the release, as the
/// originals do. r3 is left as the release leaves it.
fn locked(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, frame: u32, body: impl FnOnce(&mut Cpu, &mut Guest, &mut Game) -> Result<u64>) -> Result<u64> {
    let mutex = g.u32(MUTEX)?;
    call(cpu, g, game, WAIT, frame, &[u64::from(mutex), u64::MAX])?;
    let result = body(cpu, g, game)?;
    let mutex = g.u32(MUTEX)?;
    call(cpu, g, game, RELEASE, frame, &[u64::from(mutex)])?;
    Ok(result)
}

/// Virtual `slot` of the heap, the heap in r3 and `args` after it.
fn heap(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, args: [u64; 3], frame: u32) -> Result<u64> {
    let heap = g.u32(HEAP)?;
    let target = g.u32(g.u32(heap)?.wrapping_add(slot))?;
    call(cpu, g, game, target, frame, &[u64::from(heap), args[0], args[1], args[2]])
}

/// `sub_828E2730(size)`: allocate `size` bytes tagged "CsisAlloc". Returns the block in r3.
pub(crate) fn alloc(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, size: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let block = locked(cpu, g, game, FRAME, |c, g, game| heap(c, g, game, 8, [size, TAG, 1], FRAME))?;
    cpu.r[3] = block;
    Ok(())
}

/// `sub_828E27B0(block)`: free `block`.
pub(crate) fn free(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, block: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    // r6 stays as the wait left it, as in the original.
    locked(cpu, g, game, FRAME, |c, g, game| {
        let r6 = c.r[6];
        heap(c, g, game, 0xC, [block, 0, r6], FRAME)
    })
    .map(drop)
}

/// `sub_828E2AF0(slot, payload, node)`: `sub_828E2B48` (the post) under the mutex. Returns its r3.
pub(crate) fn locked_post(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u64, payload: u64, node: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let result = locked(cpu, g, game, FRAME, |c, g, game| call(c, g, game, 0x828E_2B48, FRAME, &[slot, payload, node]))?;
    cpu.r[3] = result;
    Ok(())
}

/// `sub_828E3250(out, key)`: find `key` (`{name, group: i16 at +4, id: i16 at +6}`) among the
/// registered tables: first in the tables of its group, then in every table. A table node has its
/// entry count (u16) at `-0x14`, group at `-0x10`, entries at `-8` and the next node at `+0`; an
/// entry is 12 bytes, its name at `+4` and id at `+8`. Writes the entry and its `+8` word to `out`
/// and returns 0, or -5 when no table has the key.
pub(crate) fn find_entry(g: &mut Guest, out: u32, key: u32) -> Result<u64> {
    let head = g.u32(TABLES)?;
    for any_group in [false, true] {
        let mut node = head;
        if node == 0 {
            continue;
        }
        let group = g.u16(key.wrapping_add(4))? as i16;
        while node != 0 {
            let entries = g.u32(node.wrapping_sub(8))?;
            let count = u32::from(g.u16(node.wrapping_sub(0x14))?);
            if any_group || g.u16(node.wrapping_sub(0x10))? as i16 == group {
                let id = g.u16(key.wrapping_add(6))? as i16;
                for index in 0..count {
                    let entry = entries.wrapping_add(index * 12);
                    if g.u16(entry.wrapping_add(8))? as i16 != id {
                        continue;
                    }
                    let (mut ours, mut theirs) = (g.u32(key)?, g.u32(entry.wrapping_add(4))?);
                    let differ = loop {
                        let (b, a) = (g.u8(ours)?, g.u8(theirs)?);
                        if b == 0 || b != a {
                            break b != a;
                        }
                        ours = ours.wrapping_add(1);
                        theirs = theirs.wrapping_add(1);
                    };
                    if !differ {
                        g.set_u32(out, entry)?;
                        let word = g.u32(entry.wrapping_add(8))?;
                        g.set_u32(out.wrapping_add(4), word)?;
                        return Ok(0);
                    }
                }
            }
            node = g.u32(node)?;
        }
    }
    Ok((-5i64) as u64)
}

/// Post the parameter block at `this + 4` to `slot` under the mutex (`sub_828E2B48`, node
/// `this`); when that fails, find the slot's entry by `key` (`sub_828E3250`, under the mutex too)
/// and post again (`sub_828E2AF0`). Returns `this`, as each block's set-up does.
fn post_block(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64, slot: u64, key: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let payload = this.wrapping_add(4);
    let status = locked(cpu, g, game, FRAME, |c, g, game| call(c, g, game, 0x828E_2B48, FRAME, &[slot, payload, this]))?;
    if (status as i32) < 0 {
        locked(cpu, g, game, FRAME, |c, g, game| call(c, g, game, 0x828E_3250, FRAME, &[slot, key]))?;
        call(cpu, g, game, 0x828E_2AF0, FRAME, &[slot, payload, this])?;
    }
    cpu.r[3] = this;
    Ok(())
}

/// One word of a parameter block: fixed, or argument `n` clamped to `0..=high` (signed, on the
/// low word, as the originals compare). Arguments 0..=6 are r4..=r10; 7 and up are the caller's
/// stack words at `+0x54 + 8(n - 7)`.
#[derive(Clone, Copy)]
pub(crate) enum W {
    K(u32),
    A(u8, i32),
    /// Argument `n` clamped to `low..=high`.
    B(u8, i32, i32),
}

/// A parameter block set-up: the words from `this` and the slot and entry key it posts to.
pub(crate) struct Block {
    pub(crate) slot: u64,
    pub(crate) key: u64,
    pub(crate) words: &'static [(u32, W)],
}

/// Fill `this`'s block (r3) from `block`'s words, in order, then post it ([`post_block`]).
/// Returns `this`.
pub(crate) fn post_spec(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, block: &Block) -> Result<()> {
    let this = cpu.r[3];
    let sp = cpu.r[1] as u32;
    for &(offset, word) in block.words {
        let value = match word {
            W::K(value) => value,
            W::A(n, high) => (argument(cpu, g, sp, n)? as i32).clamp(0, high) as u32,
            W::B(n, low, high) => (argument(cpu, g, sp, n)? as i32).clamp(low, high) as u32,
        };
        g.set_u32((this as u32).wrapping_add(offset), value)?;
    }
    post_block(cpu, g, game, this, block.slot, block.key)
}

/// Argument `n` of a block set-up: r4..=r10, then the caller's stack words.
fn argument(cpu: &Cpu, g: &Guest, sp: u32, n: u8) -> Result<u64> {
    if n < 7 { Ok(cpu.r[4 + n as usize]) } else { g.u32(sp.wrapping_add(0x54 + 8 * (u32::from(n) - 7))).map(u64::from) }
}

use W::{A, B, K};

/// `sub_824AF498`.
pub(crate) const EE28: Block = Block {
    slot: 0x8302_EE28,
    key: 0x8302_D4A4,
    words: &[(8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0)), (0x18, K(25000)), (0x1C, K(0)), (0x20, A(0, 10000)), (0x24, A(1, 10)), (0x28, A(2, 0x7FFF)), (0x2C, A(3, 0x7FFF)), (0x30, A(4, 0x7FFF)), (0x34, A(5, 0x7FFF)), (0x38, A(6, 2)), (0x3C, A(7, 0x7FFF))],
};
/// `sub_824AF678`.
pub(crate) const EE30: Block = Block {
    slot: 0x8302_EE30,
    key: 0x8302_D4AC,
    words: &[(8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0)), (0x18, K(25000)), (0x1C, K(0)), (0x20, A(0, 10000)), (0x24, A(1, 1)), (0x28, A(2, 4)), (0x2C, A(3, 90)), (0x30, A(4, 0x7FFF)), (0x34, A(5, 0x7FFF)), (0x38, A(6, 1)), (0x3C, A(7, 1)), (0x40, A(8, 1)), (0x44, A(9, 0x7FFF)), (0x48, A(10, 0x7FFF))],
};
/// `sub_824AFAD8`.
pub(crate) const EE48: Block = Block {
    slot: 0x8302_EE48,
    key: 0x8302_D4C4,
    words: &[
        (8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0x1000)), (0x18, K(25000)), (0x1C, K(0)),
        (0x20, A(0, 1000)), (0x24, A(1, 1000)), (0x28, A(2, 1000)), (0x2C, A(3, 1000)), (0x30, A(4, 40)),
        (0x34, K(0)), (0x38, K(0)), (0x3C, K(0)), (0x40, K(0)), (0x44, A(5, 1)), (0x48, A(6, 0x7FFF)),
        (0x4C, A(7, 0x7FFF)), (0x50, A(8, 0x7FFF)), (0x54, K(0)), (0x58, A(9, 0x7FFF)), (0x5C, K(0)),
        (0x60, A(10, 1)), (0x64, A(11, 1)), (0x68, A(12, 1)), (0x6C, A(13, 0x7FFF)), (0x70, A(14, 0x7FFF)),
    ],
};
/// `sub_824AFDD0`.
pub(crate) const EE58: Block = Block {
    slot: 0x8302_EE58,
    key: 0x8302_D4D4,
    words: &[(8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0x1000)), (0x18, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, K(0)), (0x28, K(0)), (0x2C, A(0, 8)), (0x30, A(1, 1)), (0x34, K(0)), (0x38, K(0)), (0x3C, A(2, 3)), (0x40, K(0)), (0x44, K(0)), (0x48, K(0)), (0x4C, K(0)), (0x50, A(3, 0x7FFF))],
};
/// `sub_824AFF48`.
pub(crate) const EE60: Block = Block {
    slot: 0x8302_EE60,
    key: 0x8302_D4DC,
    words: &[(8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0x1000)), (0x18, K(25000)), (0x1C, K(0)), (0x20, A(0, 1000)), (0x24, K(15)), (0x28, A(1, 1000)), (0x2C, A(2, 0x7FFF))],
};
/// `sub_824B0080`.
pub(crate) const EE70: Block = Block {
    slot: 0x8302_EE70,
    key: 0x8302_D4EC,
    words: &[
        (8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0x1000)), (0x18, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, K(0)), (0x28, K(0)), (0x2C, K(500)),
        (0x30, K(0)), (0x34, K(0)), (0x38, K(0)), (0x3C, K(0)), (0x40, A(0, 0x7FFF)), (0x44, A(1, 0x7FFF)), (0x48, A(2, 0x7FFF)), (0x4C, A(3, 1)), (0x50, A(4, 1)), (0x54, A(5, 1)), (0x58, K(8)),
    ],
};
/// `sub_824B0248`.
pub(crate) const EE78: Block = Block {
    slot: 0x8302_EE78,
    key: 0x8302_D4F4,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0x1000)), (0x10, A(0, 10000)), (0x14, A(1, 8)), (0x18, K(0)), (0x1C, K(1)), (0x20, K(0)), (0x24, K(25000)), (0x28, K(0)), (0x2C, K(0x7FFF)), (0x30, A(2, 0x7FFF))],
};
/// `sub_824B0388`.
pub(crate) const EE88: Block = Block {
    slot: 0x8302_EE88,
    key: 0x8302_D504,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0x1000)), (0x10, A(0, 1000)), (0x18, K(0)), (0x14, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, A(1, 0x7FFF)), (0x28, A(2, 0x7FFF)), (0x2C, A(3, 0x7FFF)), (0x30, A(4, 0x7FFF)), (0x34, A(5, 0x7FFF))],
};
/// `sub_824B0520`.
pub(crate) const EE90: Block = Block {
    slot: 0x8302_EE90,
    key: 0x8302_D50C,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0x1000)), (0x10, A(0, 1000)), (0x18, K(0)), (0x14, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, A(1, 0x7FFF)), (0x28, A(2, 0x7FFF)), (0x2C, A(3, 0x7FFF))],
};
/// `sub_824B0670`.
pub(crate) const EEA0: Block = Block {
    slot: 0x8302_EEA0,
    key: 0x8302_D51C,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0x1000)), (0x10, K(0)), (0x14, K(25000)), (0x18, K(0)), (0x1C, K(0)), (0x20, K(0)), (0x24, A(0, 0x7FFF)), (0x28, K(0)), (0x2C, A(1, 3)), (0x30, K(0))],
};
/// `sub_824B7070`.
pub(crate) const EED0: Block = Block {
    slot: 0x8302_EED0,
    key: 0x8302_D54C,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0)), (0x10, A(0, 1000)), (0x18, K(0)), (0x14, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, A(1, 4)), (0x28, A(2, 1)), (0x2C, K(0)), (0x30, A(3, 0x7FFF))],
};
/// `sub_824B71C0`.
pub(crate) const EED8: Block = Block {
    slot: 0x8302_EED8,
    key: 0x8302_D554,
    words: &[(0xC, K(0x1000)), (8, K(0)), (4, K(0)), (0x10, K(0)), (0x14, K(25000)), (0x18, K(0)), (0x1C, K(0)), (0x20, K(0)), (0x24, K(1)), (0x28, A(0, 40)), (0x2C, A(1, 0x7FFF))],
};
/// `sub_824D0E48`.
pub(crate) const EF48: Block = Block {
    slot: 0x8302_EF48,
    key: 0x8302_D5C4,
    words: &[(8, K(0)), (4, K(0x7FFF)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0x1000)), (0x18, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, A(0, 500))],
};
/// `sub_824C4C18`.
pub(crate) const EF78: Block = Block {
    slot: 0x8302_EF78,
    key: 0x8302_D5F4,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0x1000)), (0x10, A(0, 10000)), (0x14, A(1, 15)), (0x18, K(0)), (0x1C, A(2, 13)), (0x20, K(0)), (0x24, K(0)), (0x28, K(25000)), (0x2C, K(0)), (0x30, K(0x7FFF))],
};
/// `sub_824B73E0`.
pub(crate) const EEE8: Block = Block {
    slot: 0x8302_EEE8,
    key: 0x8302_D564,
    words: &[
        (4, A(0, 0x7FFF)), (8, A(1, 0xFFFF)), (0xC, A(2, 0x2000)), (0x10, A(3, 1000)), (0x14, A(4, 25001)), (0x18, A(5, 25001)),
        (0x1C, A(6, 0x7FFF)), (0x20, A(7, 0x7FFF)), (0x24, A(8, 1)), (0x28, A(9, 1000)), (0x2C, A(10, 1000)), (0x30, A(11, 1)),
        (0x34, B(12, 1, 4)), (0x38, K(1)), (0x3C, A(13, 1000)), (0x40, A(14, 5)), (0x44, B(15, 1, 7)), (0x48, B(16, 1, 5)),
        (0x4C, A(17, 0x7FFF)), (0x50, A(18, 0x7FFF)), (0x54, A(19, 0x7FFF)), (0x58, A(20, 0x7FFF)), (0x5C, A(21, 0x7FFF)),
        (0x60, A(22, 0x7FFF)), (0x64, A(23, 0x7FFF)),
    ],
};

/// Drop the node at `slot` as its owners do: its callbacks run (`sub_828E2C78` on `[node]`, when
/// set), the node is freed (`sub_828E27B0`) and the slot cleared. Nothing when the slot is empty.
pub(crate) fn drop_node(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, frame: u32) -> Result<()> {
    let node = g.u32(slot)?;
    if node == 0 {
        return Ok(());
    }
    let list = g.u32(node)?;
    if list != 0 {
        call(cpu, g, game, 0x828E_2C78, frame, &[u64::from(list)])?;
    }
    call(cpu, g, game, 0x828E_27B0, frame, &[u64::from(node)])?;
    g.set_u32(slot, 0)
}

/// `target(args)` between the mutex wait and release, as the sound objects inline it.
pub(crate) fn locked_call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, target: u32, args: &[u64], frame: u32) -> Result<u64> {
    locked(cpu, g, game, frame, |c, g, game| call(c, g, game, target, frame, args))
}

/// `sub_824D0F38`: the ambience transition block, `+0x28` the curve clamped to 1..=25.
pub(crate) const EF50: Block = Block {
    slot: 0x8302_EF50,
    key: 0x8302_D5CC,
    words: &[(8, K(0x7FFF)), (4, K(0)), (0xC, K(0)), (0x10, K(0)), (0x14, K(0x1000)), (0x18, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, K(0)), (0x28, B(0, 1, 0x19))],
};

/// `sub_824AF280`: `+0x20` the level clamped to 0..=100.
pub(crate) const F048: Block = Block { slot: 0x8302_F048, key: 0x8302_D6C4,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0x1000)), (0x10, K(25000)), (0x14, K(0)), (0x18, K(0)), (0x1C, K(0x7FFF)), (0x20, A(0, 100))] };

/// `sub_824B72D8`: `+0x10` clamped to 0..=1000, `+0x28` to 0..=0x7FFF.
pub(crate) const EEE0: Block = Block { slot: 0x8302_EEE0, key: 0x8302_D55C,
    words: &[(8, K(0)), (4, K(0)), (0xC, K(0)), (0x10, A(0, 1000)), (0x18, K(0)), (0x14, K(25000)), (0x1C, K(0)), (0x20, K(0)), (0x24, K(0)), (0x28, A(1, 0x7FFF))] };
