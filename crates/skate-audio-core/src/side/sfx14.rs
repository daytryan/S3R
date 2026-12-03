//! Game-side audio ports, fourteenth batch: the AudBoard memory pool and five cold paths. The pool
//! (`sub_8298D608` constructs it, `sub_8298D938` sets it up): its 0x600-byte block records
//! (`sub_8298DBC0` from the static list, `sub_8298DAF8` one allocator per block of a kind,
//! `sub_8298D228` the allocator for a kind, `sub_8298CF98` the small heap), the block ranges sorted
//! by address (`sub_8298DDA0`), the 0x6C-byte named blocks (`sub_8298DE78`, and `sub_829919C0` their
//! vector insert) and allocation from one (`sub_8298E020`, `sub_8298E4E8`, `sub_8298E510`); the
//! thread handle table (`sub_82A3FCF0`, `sub_82A3FC08`, `sub_82A3FB78`, `sub_82A3FD78`); the ring
//! remove (`sub_82B94298`), the code page encoder (`sub_8290FDB0`), the weighted order
//! (`sub_82972980`) and the entry picker (`sub_82972660`). Every `bl`, `bctrl` and tail branch goes
//! through [`call`] (callees that are not ported run interpreted); every register a callee reads is
//! passed explicitly with the value the original has there (the full 64 bits where the original
//! passes an entry register or a 64-bit sum on); frame scratch that a callee reads, or that the
//! original reads uninitialised, sits at the original's frame addresses.

use super::call;
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result};

/// The pool's vtable, and its three sub-pools' (16, 6 and 10 MB).
const POOL_VTABLE: u32 = 0x8231_77AC;
const SUB_POOL_VTABLE: u32 = 0x8231_78B8;
/// The kind-1 allocator's vtable (over the general heap's) and the small heap's.
const KIND1_VTABLE: u32 = 0x8231_7818;
const SMALL_HEAP_VTABLE: u32 = 0x8231_7884;
/// A named block's two vtables (`+0xC`, `+0x10`), and the base one a destroyed block gets back.
const NAMED_VTABLE_C: u32 = 0x8231_78DC;
const NAMED_VTABLE_10: u32 = 0x8231_78FC;
const NAMED_BASE_VTABLE: u32 = 0x8230_489C;
/// The static block list (25 entries of 20 bytes) and named block list (77 of 0x1C bytes).
const BLOCK_SPECS: u32 = 0x82FD_F420;
const NAMED_SPECS: u32 = 0x82FD_F618;
/// `0x8298E430` as `lis`/`addi` leave it: the callback every new allocator gets.
const ALLOCATOR_CALLBACK: u64 = 0xFFFF_FFFF_8298_E430;
/// `0x822559A8` sign-extended: the pool lock's wait word.
const LOCK_WAIT: u64 = 0xFFFF_FFFF_8225_59A8;
/// The TLS slot holding the current thread's handle (-1 until allocated).
const TLS_INDEX: u32 = 0x82FD_89C8;
/// The 24 registered thread handles, and their lock as the original passes it.
const THREAD_SLOTS: u32 = 0x830B_D640;
const THREAD_LOCK: u64 = 0xFFFF_FFFF_830B_D6A0;
/// The weighted order's multipliers (eight words, picked by an item byte's top three bits).
const WEIGHTS: u32 = 0x82FD_B3D8;
/// Nonzero: the encoder passes characters below 0x100 straight through.
const PASS_THROUGH: u32 = 0x8308_4114;
/// The entry picker's record table (8-byte entries, the record at `+4`).
const RECORDS: u32 = 0x8308_432C;

const MEMCPY: u32 = 0x82F5_2B30;
const FILL: u32 = 0x82AE_8798;
const HOSTED_ENTER: u32 = 0x82F9_CB44;
const HOSTED_LEAVE: u32 = 0x82F9_CB54;
const TLS_ALLOC: u32 = 0x82F9_CBB4;
const TLS_GET: u32 = 0x82F9_CB74;
const TLS_SET: u32 = 0x82F9_CB84;
const CLOSE_HANDLE: u32 = 0x82ED_E948;
const DUPLICATE_HANDLE: u32 = 0x82EE_2728;
const EXIT_CODE: u32 = 0x82EE_1FD0;
const LOCK_INIT: u32 = 0x82A4_0300;
const ENTER_UNTIL: u32 = 0x82A4_0368;
const REGISTRY: u32 = 0x828A_AA00;
const FIRST_NAMED: u32 = 0x828A_ABC8;
const FIRST_BLOCK: u32 = 0x828A_AB60;
const INIT_BLOCKS: u32 = 0x8298_DBC0;
const ADD_NAMED: u32 = 0x8298_DE78;
const SORT_RANGES: u32 = 0x8298_DDA0;
const INSTALL_TABLES: u32 = 0x8298_E180;
const INSERT_BLOCK: u32 = 0x8299_1848;
const PROBE_MEMORY: u32 = 0x8298_C990;
const SHARE_BUDGET: u32 = 0x8298_DA30;
const ALLOC_CONTIGUOUS: u32 = 0x82ED_F800;
const PHYSICAL_ALLOC: u32 = 0x82EE_2528;
const MEMORY_STATUS: u32 = 0x82ED_F818;
const ADD_ALLOCATORS: u32 = 0x8298_DAF8;
const MAKE_ALLOCATOR: u32 = 0x8298_D228;
const GENERAL_HEAP: u32 = 0x8299_0238;
const SMALL_HEAP: u32 = 0x8298_CF98;
const NAMED_ENTRY: u32 = 0x8299_0C00;
const BAND_TABLE: u32 = 0x8299_05C0;
const ASSIGN_TEXT: u32 = 0x8271_E710;
const SORT: u32 = 0x8299_1BF8;
const LOOKUP: u32 = 0x8247_6088;
const COPY_CONSTRUCT: u32 = 0x8299_1638;
const INSERT_NAMED: u32 = 0x8299_19C0;
const ALLOCATE_IN: u32 = 0x8298_E2E8;
const ALLOCATE: u32 = 0x8298_E020;
const CLOSE_FINISHED: u32 = 0x82A3_FB78;
const THREAD_SLOT: u32 = 0x82A3_FC08;
const REGISTER_THREAD: u32 = 0x82A3_FCF0;
const RANDOM_STEP: u32 = 0x8297_4050;
const ENTRIES_PASS: u32 = 0x8297_2240;
const ENTRY_ENABLED: u32 = 0x8297_2548;
const RECORD_TAIL: u32 = 0x8297_2158;
const SET_ENTRY_BITS: u32 = 0x8297_21B0;

// ------------------------------------------------------------------ the pool

/// One of the pool's three sub-pools at `base` (vtable, size `+0x5EC`, the inline string
/// `+0x5F0..+0x5F8` over its buffer `+0x604`, `+4`, `+0x5E0`, `+0x5E4`, `+0x5E8` cleared), in the
/// original's store order (the first one stores its size first).
fn init_sub_pool(g: &mut Guest, base: u32, size: u32, size_first: bool) -> Result<()> {
    let buffer = base.wrapping_add(0x604);
    if size_first {
        g.set_u32(base.wrapping_add(0x5EC), size)?;
    }
    g.set_u32(base, SUB_POOL_VTABLE)?;
    g.set_u32(base.wrapping_add(0x5E0), 0)?;
    g.set_u32(base.wrapping_add(0x5E4), 0)?;
    g.set_u8(base.wrapping_add(0x5E8), 0)?;
    if !size_first {
        g.set_u32(base.wrapping_add(0x5EC), size)?;
    }
    g.set_u32(base.wrapping_add(0x600), buffer)?;
    g.set_u32(base.wrapping_add(0x5F4), buffer)?;
    g.set_u32(base.wrapping_add(0x5F0), buffer)?;
    g.set_u32(base.wrapping_add(0x5F8), base.wrapping_add(0x644))?;
    g.set_u8(buffer, 0)?;
    g.set_u32(base.wrapping_add(4), 0)
}

/// `sub_8298D608(this, owner)`: construct the board pool: vtable 0x823177AC, owner `+0x10`, the
/// block vector `+0x20` (inline storage from `+0x30`, capacity end `+0xC030`), the 32 sorted ranges
/// at `+0xC030` and the block count `+0xC1B0` cleared, the named block vector `+0xC1B4` (inline from
/// `+0xC1C4` to `+0xEA44`), the counters `+0xEA44..+0xEA70` cleared, the three sub-pools at
/// `+0xEA80`, `+0xF0D0`, `+0xF720` (16, 6 and 10 MB) and the lock at `+0xFD70`
/// (`sub_82A40300(lock, 1)`). Returns `this` (all 64 bits).
pub(crate) fn construct_pool(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, owner: u32) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(at(0x10), owner)?;
    g.set_u32(this, POOL_VTABLE)?;
    g.set_u32(at(0x24), at(0x30))?;
    g.set_u32(at(0x20), at(0x30))?;
    g.set_u32(at(0x28), at(0xC030))?;
    for i in 0..0x60 {
        g.set_u32(at(0xC030 + 4 * i), 0)?;
    }
    g.set_u32(at(0xC1B0), 0)?;
    g.set_u32(at(0xC1B8), at(0xC1C4))?;
    g.set_u32(at(0xC1B4), at(0xC1C4))?;
    g.set_u32(at(0xC1BC), at(0xEA44))?;
    for offset in [0xEA54, 0xEA58, 0xEA5C, 0xEA60, 0xEA44, 0xEA6C, 0xEA64, 0xEA68, 0xEA70] {
        g.set_u32(at(offset), 0)?;
    }
    init_sub_pool(g, at(0xEA80), 0x0100_0000, true)?;
    init_sub_pool(g, at(0xF0D0), 0x0060_0000, false)?;
    init_sub_pool(g, at(0xF720), 0x00A0_0000, false)?;
    call(cpu, g, game, LOCK_INIT, FRAME, &[raw.wrapping_add(0xFD70), 1])?;
    for offset in [0xEA48, 0xEA4C, 0xEA50] {
        g.set_u32(at(offset), 0)?;
    }
    Ok(raw)
}

/// The block count of the pool's 0x600-byte block vector at `blocks` (`divw`: signed, toward zero).
fn block_count(g: &Guest, blocks: u32) -> Result<u32> {
    let span = g.u32(blocks.wrapping_add(4))?.wrapping_sub(g.u32(blocks)?);
    Ok(((span as i32) / 0x600) as u32)
}

/// `sub_8298D938(this)`: set the pool up: its blocks (`sub_8298DBC0`), the named block count
/// `+0xEA44` cleared and every named block of the static list added (`sub_8298DE78` with an out word
/// on the frame; the list walked by the registry `sub_828AAA00`'s `+0x7D8` below 0x4D), the ranges
/// sorted (`sub_8298DDA0`), each block's allocator given the owner (`[[allocator] + 4]`), the
/// tables installed (`sub_8298E180`).
pub(crate) fn init_pool(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let this = raw as u32;
    let out = u64::from((cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50));
    call(cpu, g, game, INIT_BLOCKS, FRAME, &[raw])?;
    g.set_u32(this.wrapping_add(0xEA44), 0)?;
    let mut spec = call(cpu, g, game, FIRST_NAMED, FRAME, &[])?;
    while spec as u32 != 0 {
        call(cpu, g, game, ADD_NAMED, FRAME, &[out, raw, spec])?;
        let registry = call(cpu, g, game, REGISTRY, FRAME, &[])? as u32;
        let next = g.u32(registry.wrapping_add(0x7D8))?;
        spec = if next < 0x4D {
            g.set_u32(registry.wrapping_add(0x7D8), next + 1)?;
            0xFFFF_FFFF_0000_0000 | u64::from(NAMED_SPECS + next * 0x1C)
        } else {
            0
        };
    }
    call(cpu, g, game, SORT_RANGES, FRAME, &[raw])?;
    let blocks = this.wrapping_add(0x20);
    if block_count(g, blocks)? != 0 {
        let mut index = 0u32;
        let mut offset = 0u32;
        loop {
            let allocator = g.u32(g.u32(blocks)?.wrapping_add(offset))?;
            if allocator != 0 {
                let owner = g.u32(this.wrapping_add(0x10))?;
                let function = g.u32(g.u32(allocator)?.wrapping_add(4))?;
                call(cpu, g, game, function, FRAME, &[u64::from(allocator), u64::from(owner)])?;
            }
            index = index.wrapping_add(1);
            offset = offset.wrapping_add(0x600);
            if index >= block_count(g, blocks)? {
                break;
            }
        }
    }
    call(cpu, g, game, INSTALL_TABLES, FRAME, &[raw])?;
    Ok(())
}

/// `sub_8298DBC0(this)`: the pool's blocks: the count `+0xC1B0` cleared, then for each entry of the
/// static block list (`sub_828AAB60`, then the registry's `+0x7DC` below 0x19) the count goes up and
/// a 0x600-byte record on the frame (`+0` zero, `+4..+0x10` the entry's first four words, `+0x14`
/// zero, `+0x18` its fifth, `+0x1C..+0x24` zero, the rest as the frame holds it) is appended to the
/// block vector `+0x20` (`memcpy` with room, `sub_82991848` when full). Then for kinds 0 and 1 the
/// budget share (`sub_8298DA30` of `sub_8298C990`'s probe, 64 KB aligned) is allocated contiguous
/// (`sub_82EDF800(0, 0, size, 0x20001000, 4)`), kind 2 physical (`sub_82EE2528(size, -1, 0,
/// 0x20000404)`), each handed to `sub_8298DAF8`; last `sub_82EDF818` on the frame.
pub(crate) fn init_blocks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64) -> Result<()> {
    const FRAME: u32 = 0x6A0;
    let this = raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let record = sp.wrapping_add(0x70);
    let count_at = this.wrapping_add(0xC1B0);
    g.set_u32(count_at, 0)?;
    let mut spec = call(cpu, g, game, FIRST_BLOCK, FRAME, &[])? as u32;
    while spec != 0 {
        let count = g.u32(count_at)?;
        let mut words = [0u32; 5];
        for (i, word) in words.iter_mut().enumerate() {
            *word = g.u32(spec.wrapping_add(4 * i as u32))?;
        }
        g.set_u32(count_at, count.wrapping_add(1))?;
        let end = g.u32(this.wrapping_add(0x24))?;
        let capacity_end = g.u32(this.wrapping_add(0x28))?;
        for (offset, value) in [(0x8C, 0), (0x74, words[0]), (0x90, 0), (0x78, words[1]), (0x7C, words[2]), (0x94, 0),
                                (0x80, words[3]), (0x84, 0), (0x88, words[4]), (0x70, 0)] {
            g.set_u32(sp.wrapping_add(offset), value)?;
        }
        if end < capacity_end {
            g.set_u32(this.wrapping_add(0x24), end.wrapping_add(0x600))?;
            if end != 0 {
                call(cpu, g, game, MEMCPY, FRAME, &[u64::from(end), u64::from(record), 0x600])?;
            }
        } else {
            call(cpu, g, game, INSERT_BLOCK, FRAME, &[raw.wrapping_add(0x20), u64::from(end), u64::from(record)])?;
        }
        let registry = call(cpu, g, game, REGISTRY, FRAME, &[])? as u32;
        let next = g.u32(registry.wrapping_add(0x7DC))?;
        spec = if next < 0x19 {
            g.set_u32(registry.wrapping_add(0x7DC), next + 1)?;
            BLOCK_SPECS.wrapping_add(next * 20)
        } else {
            0
        };
    }
    for kind in 0..3u64 {
        let budget = call(cpu, g, game, PROBE_MEMORY, FRAME, &[])?;
        let size = call(cpu, g, game, SHARE_BUDGET, FRAME, &[raw, kind, budget, 0x10000])?;
        if size as u32 != 0 {
            // Kind 0's contiguous call has no `li r4, 0` of its own: `sub_8298DA30` leaves r4 (0) alone.
            let base = if kind < 2 {
                call(cpu, g, game, ALLOC_CONTIGUOUS, FRAME, &[0, 0, size, 0x2000_1000, 4])?
            } else {
                call(cpu, g, game, PHYSICAL_ALLOC, FRAME, &[size, u64::MAX, 0, 0x2000_0404])?
            };
            call(cpu, g, game, ADD_ALLOCATORS, FRAME, &[raw, kind, base])?;
        }
    }
    call(cpu, g, game, MEMORY_STATUS, FRAME, &[u64::from(sp.wrapping_add(0x50))])?;
    Ok(())
}

/// `sub_8298DAF8(this, kind, base)`: every block record of `kind` (`+0x10`) with a size (`+0x18`)
/// gets base `+0x14` (the sizes laid out from `base`) and an allocator (`sub_8298D228(record + 4,
/// record + 0x30)` into `+0`, then its `[vtable + 0x1C](allocator, 0x8298E430, this)`); the kind's
/// base word `+0xEA48 + 4·kind` is set when still clear.
pub(crate) fn add_allocators(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, kind: u32, base: u32) -> Result<()> {
    const FRAME: u32 = 0xA0;
    let this = raw as u32;
    let count_at = this.wrapping_add(0xC1B0);
    if g.u32(count_at)? != 0 {
        let mut next = base;
        let mut index = 0u32;
        let mut offset = 0u64;
        loop {
            let record = u64::from(g.u32(this.wrapping_add(0x20))?).wrapping_add(offset);
            let at = record as u32;
            if g.u32(at.wrapping_add(0x10))? == kind && g.u32(at.wrapping_add(0x18))? != 0 {
                g.set_u32(at.wrapping_add(0x14), next)?;
                let allocator = call(cpu, g, game, MAKE_ALLOCATOR, FRAME, &[record.wrapping_add(4), record.wrapping_add(0x30)])?;
                g.set_u32(at, allocator as u32)?;
                let function = g.u32(g.u32(allocator as u32)?.wrapping_add(0x1C))?;
                call(cpu, g, game, function, FRAME, &[allocator, ALLOCATOR_CALLBACK, raw])?;
                next = g.u32(at.wrapping_add(0x18))?.wrapping_add(next);
            }
            index = index.wrapping_add(1);
            offset = offset.wrapping_add(0x600);
            if index >= g.u32(count_at)? {
                break;
            }
        }
    }
    let slot = this.wrapping_add(kind.wrapping_add(0x3A92) << 2);
    if g.u32(slot)? == 0 {
        g.set_u32(slot, base)?;
    }
    Ok(())
}

/// `sub_8298D228(spec, storage)`: the allocator for the spec's kind (`+8`) built in `storage` with
/// (`[spec]`, `[spec + 0x10]`, `[spec + 0x14]`): 0 the general heap (`sub_82990238`), 1 the same with
/// vtable 0x82317818 (`storage` back), 2 the small heap (`sub_8298CF98`), 3 `sub_82990C00`; 0 for
/// any other kind or no storage.
pub(crate) fn make_allocator(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, spec: u32, storage: u64) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let kind = g.u32(spec.wrapping_add(8))?;
    if kind > 3 || storage as u32 == 0 {
        return Ok(0);
    }
    let args = [storage, u64::from(g.u32(spec)?), u64::from(g.u32(spec.wrapping_add(0x10))?), u64::from(g.u32(spec.wrapping_add(0x14))?)];
    match kind {
        0 => call(cpu, g, game, GENERAL_HEAP, FRAME, &args),
        1 => {
            call(cpu, g, game, GENERAL_HEAP, FRAME, &args)?;
            g.set_u32(storage as u32, KIND1_VTABLE)?;
            Ok(storage)
        }
        2 => call(cpu, g, game, SMALL_HEAP, FRAME, &args),
        _ => call(cpu, g, game, NAMED_ENTRY, FRAME, &args),
    }
}

/// `sub_8298CF98(this, name, base, size)`: construct the small heap: vtable 0x82317884, the band
/// table at `+8` (`sub_829905C0`), the inline name string `+0x148` (buffer `+0x158`, 0x80 bytes)
/// emptied, the range `+0xE8`/`+0xEC`, the page list `+0x30` (base, size, 0x8000, pages, `+0x44`
/// base) with each 32 KB page linked to the next and marked 0xDECAFBAD, the last one ending it; the
/// name assigned (`sub_8271E710`). Returns `this`.
pub(crate) fn construct_small_heap(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, name: u64, base: u32, size: u32) -> Result<u64> {
    const FRAME: u32 = 0x90;
    const MARK: u32 = 0xDECA_FBAD;
    let this = raw as u32;
    let at = |offset: u32| this.wrapping_add(offset);
    g.set_u32(this, SMALL_HEAP_VTABLE)?;
    call(cpu, g, game, BAND_TABLE, FRAME, &[raw.wrapping_add(8)])?;
    g.set_u32(at(0x14C), at(0x158))?;
    g.set_u32(at(0x148), at(0x158))?;
    g.set_u32(at(0x150), at(0x1D8))?;
    g.set_u8(at(0x158), 0)?;
    g.set_u32(at(0xE8), base)?;
    g.set_u32(at(0xEC), base.wrapping_add(size))?;
    let pages = size >> 15;
    g.set_u32(at(0x30), base)?;
    g.set_u32(at(0x34), size)?;
    g.set_u32(at(0x38), 0x8000)?;
    g.set_u32(at(0x3C), pages)?;
    g.set_u32(at(0x44), base)?;
    let mut page = base;
    if pages.wrapping_sub(1) != 0 {
        let mut index = 0u32;
        loop {
            let next = page.wrapping_add(0x8000);
            g.set_u32(page.wrapping_add(4), MARK)?;
            index = index.wrapping_add(1);
            g.set_u32(page, next)?;
            page = next;
            if index >= g.u32(at(0x3C))?.wrapping_sub(1) {
                break;
            }
        }
    }
    g.set_u32(page, 0)?;
    g.set_u32(page.wrapping_add(4), MARK)?;
    call(cpu, g, game, ASSIGN_TEXT, FRAME, &[raw.wrapping_add(0x148), name])?;
    Ok(raw)
}

/// `sub_8298DDA0(this)`: the block ranges sorted: 32 (first, last, record) triples on the frame,
/// cleared, the pool's `+0xC1B0` blocks filled in (a block without a base or size gives 0, 0),
/// sorted (`sub_82991BF8`) and copied to `+0xC030`.
pub(crate) fn sort_ranges(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    let this = raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let table = sp.wrapping_add(0x50);
    for i in 0..0x60 {
        g.set_u32(table.wrapping_add(4 * i), 0)?;
    }
    let count_at = this.wrapping_add(0xC1B0);
    if g.u32(count_at)? != 0 {
        let mut record = g.u32(this.wrapping_add(0x20))?;
        let mut left = g.u32(count_at)?;
        let mut at = table;
        loop {
            let first = g.u32(record.wrapping_add(0x14))?;
            let (first, last) = if first != 0 && g.u32(record.wrapping_add(0x18))? != 0 {
                (first, first.wrapping_add(g.u32(record.wrapping_add(0x18))?).wrapping_sub(1))
            } else {
                (0, 0)
            };
            g.set_u32(at.wrapping_add(4), last)?;
            left = left.wrapping_sub(1);
            g.set_u32(at, first)?;
            g.set_u32(at.wrapping_add(8), record)?;
            record = record.wrapping_add(0x600);
            at = at.wrapping_add(0xC);
            if left == 0 {
                break;
            }
        }
    }
    call(cpu, g, game, SORT, FRAME, &[u64::from(table), u64::from(sp.wrapping_add(0x1D0))])?;
    call(cpu, g, game, MEMCPY, FRAME, &[raw.wrapping_add(0xC030), u64::from(table), 0x180])?;
    Ok(())
}

/// The block record `index` of the pool's block vector at `blocks`.
fn block_at(blocks: u32, index: u32) -> u32 {
    blocks.wrapping_add(index.wrapping_mul(0x600))
}

/// `sub_8298DE78(out, this, spec)`: under the pool lock (`sub_82A40368(+0xFD70, 0x822559A8)`, its
/// count `+0xFD90` down again before `RtlLeaveCriticalSection`), the spec's name (`[spec]`) is
/// looked up (`sub_82476088` into `out`): a known one (below `+0xEA44`) gets the spec's `+4`,
/// `+0x14`, `+0x18` in its named block (`+0x30..+0x38`); a new one counts up and a 0x6C-byte block
/// built on the frame (the block records of spec words `+8`, `+0xC`, `+0x10`, the two vtables, the
/// name's lookup on the frame, `+0x14`, `+0x18`, `this`, 0, the name, `[out]`, `+4`, two words as
/// the frame holds them, 0x30 zero bytes) is appended to the vector `+0xC1B4`
/// (`sub_82991638` with room, `sub_829919C0` when full). Returns `out`.
pub(crate) fn add_named(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out_raw: u64, raw: u64, spec: u32) -> Result<u64> {
    const FRAME: u32 = 0x120;
    let this = raw as u32;
    let out = out_raw as u32;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let lock = raw.wrapping_add(0xFD70);
    call(cpu, g, game, ENTER_UNTIL, FRAME, &[lock, LOCK_WAIT])?;
    let name = g.u32(spec)?;
    let size = g.u32(spec.wrapping_add(4))?;
    let word14 = g.u32(spec.wrapping_add(0x14))?;
    let word18 = g.u32(spec.wrapping_add(0x18))?;
    call(cpu, g, game, LOOKUP, FRAME, &[out_raw, u64::from(name)])?;
    let index = g.u32(out)?;
    let count_at = this.wrapping_add(0xEA44);
    let count = g.u32(count_at)?;
    if index < count {
        let named = g.u32(this.wrapping_add(0xC1B4))?.wrapping_add(index.wrapping_mul(0x6C));
        g.set_u32(named.wrapping_add(0x30), size)?;
        g.set_u32(named.wrapping_add(0x34), word14)?;
        g.set_u32(named.wrapping_add(0x38), word18)?;
    } else {
        let record = sp.wrapping_add(0x60);
        g.set_u32(sp.wrapping_add(0x80), this)?;
        g.set_u32(count_at, count.wrapping_add(1))?;
        let first = g.u32(spec.wrapping_add(8))?;
        let third = g.u32(spec.wrapping_add(0x10))?;
        let blocks = g.u32(this.wrapping_add(0x20))?;
        let second = g.u32(spec.wrapping_add(0xC))?;
        g.set_u32(sp.wrapping_add(0x6C), NAMED_VTABLE_C)?;
        g.set_u32(sp.wrapping_add(0x84), 0)?;
        g.set_u32(sp.wrapping_add(0x70), NAMED_VTABLE_10)?;
        g.set_u32(sp.wrapping_add(0x64), block_at(blocks, second))?;
        g.set_u32(sp.wrapping_add(0x60), block_at(blocks, first))?;
        g.set_u32(sp.wrapping_add(0x68), block_at(blocks, third))?;
        let found = call(cpu, g, game, LOOKUP, FRAME, &[u64::from(sp.wrapping_add(0x50)), u64::from(name)])?;
        g.set_u32(sp.wrapping_add(0x78), word14)?;
        g.set_u32(sp.wrapping_add(0x7C), word18)?;
        let key = g.u32(found as u32)?;
        g.set_u32(sp.wrapping_add(0x74), key)?;
        call(cpu, g, game, FILL, FRAME, &[u64::from(sp.wrapping_add(0x9C)), 0, 0x30])?;
        let vector = this.wrapping_add(0xC1B4);
        let slot = g.u32(out)?;
        g.set_u32(sp.wrapping_add(0x88), name)?;
        g.set_u32(sp.wrapping_add(0x90), size)?;
        g.set_u32(sp.wrapping_add(0x8C), slot)?;
        let capacity_end = g.u32(vector.wrapping_add(8))?;
        let end = g.u32(vector.wrapping_add(4))?;
        if end < capacity_end {
            g.set_u32(vector.wrapping_add(4), end.wrapping_add(0x6C))?;
            if end != 0 {
                call(cpu, g, game, COPY_CONSTRUCT, FRAME, &[u64::from(end), u64::from(record)])?;
            }
        } else {
            call(cpu, g, game, INSERT_NAMED, FRAME, &[raw.wrapping_add(0xC1B4), u64::from(end), u64::from(record)])?;
        }
    }
    let depth = (lock as u32).wrapping_add(0x20);
    let value = g.u32(depth)?.wrapping_sub(1);
    g.set_u32(depth, value)?;
    call(cpu, g, game, HOSTED_LEAVE, FRAME, &[lock])?;
    Ok(out_raw)
}

/// `sub_8298E020(this, index, size, flags, align, extra)`: allocate from named block `index`
/// (`[this + 0xC1B4] + 0x6C·index`): its first allocator (`+0`) unless flag 0x400 is set, then its
/// second (`+4`), each through `sub_8298E2E8`; the block, or 0.
pub(crate) fn allocate(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, raw: u64, index: u64, size: u64, flags: u64, align: u64, extra: u64) -> Result<u64> {
    const FRAME: u32 = 0x80;
    let named = u64::from(g.u32((raw as u32).wrapping_add(0xC1B4))?).wrapping_add(index.wrapping_mul(0x6C));
    let at = named as u32;
    if flags as u32 & 0x400 == 0 {
        let first = u64::from(g.u32(at)?);
        let block = call(cpu, g, game, ALLOCATE_IN, FRAME, &[named, first, size, flags, align, extra])?;
        if block as u32 != 0 {
            return Ok(block);
        }
    }
    let second = u64::from(g.u32(at.wrapping_add(4))?);
    call(cpu, g, game, ALLOCATE_IN, FRAME, &[named, second, size, flags, align, extra])
}

/// `sub_8298E4E8(handle, size, flags)` and `sub_8298E510(handle, size, flags, align, extra)`: tail
/// branches to `sub_8298E020([handle + 0x14], [handle + 8], size, (flags & [handle + 0xC]) |
/// [handle + 0x10], align, extra)`; the first passes align 0x10 and extra 0.
pub(crate) fn allocate_with(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u32, size: u64, flags: u32, align: u64, extra: u64) -> Result<u64> {
    let mask = g.u32(handle.wrapping_add(0xC))?;
    let set = g.u32(handle.wrapping_add(0x10))?;
    let index = g.u32(handle.wrapping_add(8))?;
    let pool = g.u32(handle.wrapping_add(0x14))?;
    call(cpu, g, game, ALLOCATE, 0, &[u64::from(pool), u64::from(index), size, u64::from((mask & flags) | set), align, extra])
}

// ------------------------------------------------------------------ the thread handles

/// `sub_82A3FCF0(handle, track)`: make `handle` the current thread's (TLS slot `[0x82FD89C8]`,
/// allocated on first use; nothing when that fails): finished handles are closed
/// (`sub_82A3FB78(0)`), and with `track` the handle (or, for 0, the current one) is registered
/// (`sub_82A3FC08`, the current one as not owned), then the slot is set.
pub(crate) fn register_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u64, track: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    if g.u32(TLS_INDEX)? as i32 == -1 {
        // r3/r4 still hold the arguments here, as in the original.
        let index = call(cpu, g, game, TLS_ALLOC, FRAME, &[])?;
        g.set_u32(TLS_INDEX, index as u32)?;
        if index as u32 as i32 == -1 {
            return Ok(());
        }
    }
    call(cpu, g, game, CLOSE_FINISHED, FRAME, &[0])?;
    if track as u8 != 0 {
        if handle as u32 != 0 {
            call(cpu, g, game, THREAD_SLOT, FRAME, &[handle, 1])?;
        } else {
            let index = g.u32(TLS_INDEX)?;
            let current = call(cpu, g, game, TLS_GET, FRAME, &[u64::from(index)])?;
            if current as u32 != 0 {
                call(cpu, g, game, THREAD_SLOT, FRAME, &[current, 0])?;
            }
        }
    }
    let index = g.u32(TLS_INDEX)?;
    call(cpu, g, game, TLS_SET, FRAME, &[u64::from(index), handle])?;
    Ok(())
}

/// `sub_82A3FC08(handle, add)`: under the table's lock, add `handle` to the first free of the 24
/// slots (closing it, `sub_82EDE948`, when none is free), or remove it (closing it) from its slot.
/// Nothing for handle 0.
pub(crate) fn thread_slot(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u64, add: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    if handle as u32 == 0 {
        return Ok(());
    }
    call(cpu, g, game, HOSTED_ENTER, FRAME, &[THREAD_LOCK])?;
    let wanted = if add as u8 != 0 { 0 } else { handle as u32 };
    let mut found = None;
    for i in 0..24u32 {
        if g.u32(THREAD_SLOTS + 4 * i)? == wanted {
            found = Some(THREAD_SLOTS + 4 * i);
            break;
        }
    }
    match found {
        Some(slot) if add as u8 != 0 => g.set_u32(slot, handle as u32)?,
        Some(slot) => {
            call(cpu, g, game, CLOSE_HANDLE, FRAME, &[handle])?;
            g.set_u32(slot, 0)?;
        }
        None if add as u8 != 0 => {
            call(cpu, g, game, CLOSE_HANDLE, FRAME, &[handle])?;
        }
        None => {}
    }
    call(cpu, g, game, HOSTED_LEAVE, FRAME, &[THREAD_LOCK])?;
    Ok(())
}

/// `sub_82A3FB78(all)`: under the table's lock, close and clear every registered handle, or with
/// `all` clear only those whose thread has ended (`sub_82EE1FD0` gives an exit code other than
/// 0x103, or fails).
pub(crate) fn close_finished(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, all: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    let code_at = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    call(cpu, g, game, HOSTED_ENTER, FRAME, &[THREAD_LOCK])?;
    for i in 0..24u32 {
        let slot = THREAD_SLOTS + 4 * i;
        let handle = g.u32(slot)?;
        if handle == 0 {
            continue;
        }
        g.set_u32(code_at, 0)?;
        if all as u8 == 0 {
            let got = call(cpu, g, game, EXIT_CODE, FRAME, &[u64::from(handle), u64::from(code_at)])?;
            if got as u32 != 0 && g.u32(code_at)? == 0x103 {
                continue;
            }
        }
        let handle = g.u32(slot)?;
        call(cpu, g, game, CLOSE_HANDLE, FRAME, &[u64::from(handle)])?;
        g.set_u32(slot, 0)?;
    }
    call(cpu, g, game, HOSTED_LEAVE, FRAME, &[THREAD_LOCK])?;
    Ok(())
}

/// `sub_82A3FD78()`: the current thread's handle: the TLS slot's, else the thread duplicated
/// (`sub_82EE2728(-1, -2, -1, out, 0, 1, 2)` into a frame word) and registered
/// (`sub_82A3FCF0(handle, 1)`); the frame word either way (as the frame holds it when the
/// duplicate fails).
pub(crate) fn current_thread(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<u64> {
    const FRAME: u32 = 0x60;
    let out = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let index = g.u32(TLS_INDEX)?;
    if index as i32 != -1 {
        let handle = call(cpu, g, game, TLS_GET, FRAME, &[u64::from(index)])?;
        if handle as u32 != 0 {
            return Ok(handle);
        }
    }
    let duplicated = call(cpu, g, game, DUPLICATE_HANDLE, FRAME, &[u64::MAX, 0xFFFF_FFFF_FFFF_FFFE, u64::MAX, u64::from(out), 0, 1, 2])?;
    if duplicated as u32 != 0 {
        let handle = g.u32(out)?;
        call(cpu, g, game, REGISTER_THREAD, FRAME, &[u64::from(handle), 1])?;
    }
    Ok(u64::from(g.u32(out)?))
}

// ------------------------------------------------------------------ the cold five

/// `x mod m` as `divwu`/`mullw`/`subf` leave its low word (`x` itself for `m` = 0).
fn rem(x: u32, m: u32) -> u32 {
    if m == 0 { x } else { x % m }
}

/// `sub_82B94298(ring, first, last)`: remove from the ring of 16-byte slots (`[ring]`, capacity
/// `+4`, `+0xC` the longest chain with flag bit 31): slot `first`'s chain (count `+0xC`) is
/// shortened past its end, whose entry moves to `last` (`+0..+8` copied, the old one emptied: zero,
/// `+8` pointing at itself); the chain length becomes the furthest later slot still pointing back
/// (`[slot + 4]` mod capacity = `first`, an empty slot counting as 0), and when it was the longest
/// chain the longest is found again. With `first` = `last` and an empty chain, `first` is searched
/// backwards from the longest chain's end; -1 when none is found. Returns the moved-from slot.
pub(crate) fn ring_remove(g: &mut Guest, ring: u32, first: u32, last: u32) -> Result<u32> {
    let mut index = first;
    if first == last {
        let mut slots = g.u32(ring)?;
        if g.u32(slots.wrapping_add(last << 4).wrapping_add(0xC))? == 0 {
            let mut left = g.u32(ring.wrapping_add(0xC))? & 0x7FFF_FFFF;
            let capacity = g.u32(ring.wrapping_add(4))?;
            index = rem(capacity.wrapping_sub(left).wrapping_add(last), capacity);
            let mut chain = g.u32(slots.wrapping_add(index << 4).wrapping_add(0xC))?;
            while chain < left {
                if left == 0 {
                    return Ok(u32::MAX);
                }
                slots = g.u32(ring)?;
                left -= 1;
                index = rem(index.wrapping_add(1), capacity);
                chain = g.u32(slots.wrapping_add(index << 4).wrapping_add(0xC))?;
            }
            if left == 0 {
                return Ok(u32::MAX);
            }
        }
    }
    let slots = g.u32(ring)?;
    let slot = index << 4;
    let capacity = g.u32(ring.wrapping_add(4))?;
    let chain = g.u32(slots.wrapping_add(slot).wrapping_add(0xC))?;
    let moved = rem(chain.wrapping_add(index), capacity);
    if last != moved {
        let from = slots.wrapping_add(moved << 4);
        let to = slots.wrapping_add(last << 4);
        let head = g.u64(from)?;
        g.set_u64(to, head)?;
        let link = g.u32(from.wrapping_add(8))?;
        g.set_u32(to.wrapping_add(8), link)?;
        g.set_u64(from, 0)?;
        g.set_u32(from.wrapping_add(8), from)?;
    }
    let mut kept = 0u32;
    if chain > 1 {
        let slots = g.u32(ring)?;
        let capacity = g.u32(ring.wrapping_add(4))?;
        for step in 1..chain {
            let at = slots.wrapping_add(rem(step.wrapping_add(index), capacity) << 4);
            let target = if g.u32(at.wrapping_add(8))? == at { 0 } else { g.u64(at)? as u32 };
            if rem(target, capacity) == index {
                kept = step;
            }
        }
    }
    g.set_u32(g.u32(ring)?.wrapping_add(slot).wrapping_add(0xC), kept)?;
    let flags = g.u32(ring.wrapping_add(0xC))?;
    let longest = flags & 0x7FFF_FFFF;
    if chain == longest {
        let slots = g.u32(ring)?;
        if g.u32(slots.wrapping_add(last << 4).wrapping_add(0xC))? < longest && kept < chain {
            let capacity = g.u32(ring.wrapping_add(4))?;
            g.set_u32(ring.wrapping_add(0xC), flags & 0x8000_0000)?;
            if capacity != 0 {
                let mut i = 0u32;
                let mut at = slots.wrapping_add(0xC);
                loop {
                    let word = g.u32(ring.wrapping_add(0xC))?;
                    let current = word & 0x7FFF_FFFF;
                    if current >= longest {
                        break;
                    }
                    let length = g.u32(at)?;
                    if length > current {
                        g.set_u32(ring.wrapping_add(0xC), (length & 0x7FFF_FFFF) | (word & 0x8000_0000))?;
                    }
                    i = i.wrapping_add(1);
                    at = at.wrapping_add(0x10);
                    if i >= g.u32(ring.wrapping_add(4))? {
                        break;
                    }
                }
            }
        }
    }
    Ok(moved)
}

/// `sub_8290FDB0(table, out, max, text)`: encode the UTF-16 `text` (0xFF80..0xFFFF folded to
/// 0x80..0xFF) into bytes at `out`, up to `max` and through the terminator: below 0x80 as is; with
/// `[0x83084114]` set, below 0x100 as is and the rest dropped; else by the table (`[table]` codes,
/// halfwords from `table + 0x104` for code 0x80 up): a code below 0x100 as one byte, a higher one as
/// its lead byte (the code whose halfword is code / 128) and code % 128 + 0x80. 1 when every
/// character was found, else 0.
pub(crate) fn encode_code_page(g: &mut Guest, table: u32, out: u32, max: u32, text: u32) -> Result<u32> {
    let mut failed = false;
    let mut n = 0u32;
    if max as i32 > 0 {
        let pass_through = g.u32(PASS_THROUGH)?;
        let mut at = text;
        loop {
            let mut ch = u32::from(g.u16(at)?);
            at = at.wrapping_add(2);
            if ch >= 0xFF80 {
                ch = (ch + 0x100) & 0xFFFF;
            }
            if ch < 0x80 {
                g.set_u8(out.wrapping_add(n), ch as u8)?;
                n = n.wrapping_add(1);
            } else if pass_through != 0 {
                if ch < 0x100 {
                    g.set_u8(out.wrapping_add(n), ch as u8)?;
                    n = n.wrapping_add(1);
                }
            } else {
                let count = g.u32(table)?;
                let mut code = 0x80u32;
                if count as i32 > 0x80 {
                    let mut entry = table.wrapping_add(0x104);
                    while u32::from(g.u16(entry)?) != ch {
                        code += 1;
                        entry = entry.wrapping_add(2);
                        if code as i32 >= count as i32 {
                            break;
                        }
                    }
                }
                if code == count {
                    failed = true;
                } else if (code as i32) < 0x100 {
                    g.set_u8(out.wrapping_add(n), code as u8)?;
                    n = n.wrapping_add(1);
                } else {
                    let high = ((code as i32) / 128) as u32;
                    let mut lead = 0x80u32;
                    let mut entry = table.wrapping_add(0x104);
                    loop {
                        if u32::from(g.u16(entry)?) == high {
                            g.set_u8(out.wrapping_add(n), lead as u8)?;
                            let low = code.wrapping_sub(high << 7).wrapping_sub(0x80);
                            g.set_u8(out.wrapping_add(n).wrapping_add(1), low as u8)?;
                            n = n.wrapping_add(2);
                            break;
                        }
                        lead += 1;
                        entry = entry.wrapping_add(2);
                        if lead >= 0x100 {
                            break;
                        }
                    }
                    if lead == 0x100 {
                        failed = true;
                    }
                }
            }
            if ch == 0 || n as i32 >= max as i32 {
                break;
            }
        }
    }
    Ok(u32::from(!failed))
}

/// Element assignment of a 0x6C-byte named block: words `+0..=+8` and `+0x14..=+0x24` one by one,
/// the 0x44 bytes at `+0x28` by `memcpy`; the vtables at `+0xC` and `+0x10` stay.
fn assign_named(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, to: u64, from: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    for offset in [0, 4, 8, 0x14, 0x18, 0x1C, 0x20, 0x24] {
        let word = g.u32((from as u32).wrapping_add(offset))?;
        g.set_u32((to as u32).wrapping_add(offset), word)?;
    }
    call(cpu, g, game, MEMCPY, FRAME, &[to.wrapping_add(0x28), from.wrapping_add(0x28), 0x44])?;
    Ok(())
}

/// `sub_829919C0(this, pos, value)`: `vector<T>::insert(pos, [value])` for the 0x6C-byte named
/// blocks (begin `+0`, end `+4`, capacity end `+8`). With room: the last block copy-constructed
/// one up (`sub_82991638`), the rest from `pos` assigned up one by one from the back, `[value]` (one
/// block further when it lay in the shifted range) assigned to `pos`, the end advanced. Full, the
/// code as compiled rebuilds the array at address 0 (its allocation folded away; constructions at
/// address 0 skipped), destroys the old blocks (both vtables back to 0x8230489C) and sets capacity
/// twice the count (at least 1).
pub(crate) fn insert_named(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, pos_raw: u64, value_raw: u64) -> Result<()> {
    const FRAME: u32 = 0x90;
    const SIZE: u64 = 0x6C;
    let pos = pos_raw as u32;
    let capacity_end = g.u32(this.wrapping_add(8))?;
    let end = g.u32(this.wrapping_add(4))?;
    if end != capacity_end {
        let mut value = value_raw;
        if value as u32 >= pos && (value as u32) < end {
            value = value.wrapping_add(SIZE);
        }
        if end != 0 {
            call(cpu, g, game, COPY_CONSTRUCT, FRAME, &[u64::from(end), u64::from(end).wrapping_sub(SIZE)])?;
        }
        let mut to = u64::from(g.u32(this.wrapping_add(4))?);
        let mut from = to.wrapping_sub(SIZE);
        while from as u32 != pos {
            to = to.wrapping_sub(SIZE);
            from = from.wrapping_sub(SIZE);
            assign_named(cpu, g, game, to, from)?;
        }
        assign_named(cpu, g, game, pos_raw, value)?;
        let end = g.u32(this.wrapping_add(4))?;
        return g.set_u32(this.wrapping_add(4), end.wrapping_add(SIZE as u32));
    }
    let mut from = u64::from(g.u32(this)?);
    let count = (end.wrapping_sub(from as u32) as i32) / SIZE as i32;
    let capacity = if count == 0 { 1 } else { (count as u32) << 1 };
    let mut to = 0u64;
    if from as u32 != pos {
        loop {
            if to as u32 != 0 {
                call(cpu, g, game, COPY_CONSTRUCT, FRAME, &[to, from])?;
            }
            from = from.wrapping_add(SIZE);
            to = to.wrapping_add(SIZE);
            if from as u32 == pos {
                break;
            }
        }
        if to as u32 != 0 {
            call(cpu, g, game, COPY_CONSTRUCT, FRAME, &[to, value_raw])?;
        }
    }
    let end = g.u32(this.wrapping_add(4))?;
    to = to.wrapping_add(SIZE);
    if pos != end {
        let gap = pos_raw.wrapping_sub(to);
        loop {
            if to as u32 != 0 {
                call(cpu, g, game, COPY_CONSTRUCT, FRAME, &[to, to.wrapping_add(gap)])?;
            }
            to = to.wrapping_add(SIZE);
            if to.wrapping_add(gap) as u32 == end {
                break;
            }
        }
    }
    let end = g.u32(this.wrapping_add(4))?;
    let begin = g.u32(this)?;
    if begin < end {
        let mut at = begin;
        for _ in 0..(end - begin - 1) / SIZE as u32 + 1 {
            g.set_u32(at.wrapping_add(0x10), NAMED_BASE_VTABLE)?;
            g.set_u32(at.wrapping_add(0xC), NAMED_BASE_VTABLE)?;
            at = at.wrapping_add(SIZE as u32);
        }
    }
    g.set_u32(this.wrapping_add(4), to as u32)?;
    g.set_u32(this.wrapping_add(8), capacity.wrapping_mul(SIZE as u32))?;
    g.set_u32(this, 0)
}

/// The weight of `record`'s item `item`: the byte at four times its halfword (`+0xC + 2·item`)
/// picks a multiplier by its top three bits, times its low five.
fn item_weight(g: &Guest, record: u32, item: u32) -> Result<u32> {
    let index = u32::from(g.u16(record.wrapping_add(0xC).wrapping_add(item << 1))?);
    let byte = u32::from(g.u8(record.wrapping_add(index << 2))?);
    Ok(g.u32(WEIGHTS.wrapping_add((byte >> 5) << 2))?.wrapping_mul(byte & 0x1F))
}

/// `sub_82972980(record, out)`: the record's items (count byte `+6`) in a weighted random order
/// into `out`: while weight is left, a draw (`sub_82974050`, top half scaled by the total) picks the
/// first item whose running weight passes it, which is written and its weight (in a frame table)
/// spent; the weightless items follow in order.
pub(crate) fn weighted_order(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, record: u32, out: u32) -> Result<()> {
    const FRAME: u32 = 0x4B0;
    let table = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let count = u32::from(g.u8(record.wrapping_add(6))?);
    let mut total = 0u32;
    let mut item = 0u32;
    if count >= 2 {
        let pairs = ((count - 2) >> 1) + 1;
        for _ in 0..pairs {
            let (a, b) = (item_weight(g, record, item)?, item_weight(g, record, item + 1)?);
            g.set_u32(table.wrapping_add(item << 2), a)?;
            g.set_u32(table.wrapping_add((item + 1) << 2), b)?;
            total = total.wrapping_add(a).wrapping_add(b);
            item += 2;
        }
    }
    if item < count {
        let weight = item_weight(g, record, item)?;
        g.set_u32(table.wrapping_add(item << 2), weight)?;
        total = total.wrapping_add(weight);
    }
    let mut n = 0u32;
    while total as i32 > 0 {
        let draw = call(cpu, g, game, RANDOM_STEP, FRAME, &[])? as u32;
        let mut left = ((draw >> 16).wrapping_mul(total)) >> 16;
        let mut pick = 0u32;
        while pick < count {
            left = left.wrapping_sub(g.u32(table.wrapping_add(pick << 2))?);
            if (left as i32) < 0 {
                break;
            }
            pick += 1;
        }
        g.set_u8(out.wrapping_add(n), pick as u8)?;
        n = n.wrapping_add(1);
        let weight = g.u32(table.wrapping_add(pick << 2))?;
        g.set_u32(table.wrapping_add(pick << 2), 0)?;
        total = total.wrapping_sub(weight);
    }
    let mut at = out.wrapping_add(n);
    for item in 0..count {
        if item_weight(g, record, item)? == 0 {
            g.set_u8(at, item as u8)?;
            at = at.wrapping_add(1);
        }
    }
    Ok(())
}

/// `sub_82972660(list, owner, state, desc, words)`: pick the entries of the state's record
/// (`[[0x8308432C] + 8·[state + 8] + 4]`) into `list` (count byte `+0xC1`, at most 0xFF, bytes from
/// `+0xC2`). Nothing unless each of the record's masks meets `words[kind]` for the desc's kinds
/// other than 0, 0xFE and 0xFF; then each entry that passes (`sub_82972240`) and is enabled
/// (`sub_82972548`) is added unless among the record's recent picks (`+8` of them, before
/// `sub_82972158`'s position), the one picked longest ago kept as the fallback when none is added.
/// With a 0xFE kind in the desc, each added entry's bits are set (`sub_829721B0`). Returns how many
/// were added.
pub(crate) fn pick_entries(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, list: u32, owner: u64, state: u64, desc: u64, words: u64) -> Result<u32> {
    const FRAME: u32 = 0xD0;
    let kinds = desc as u32;
    let mut refresh = false;
    let declared = i32::from(g.u8(kinds.wrapping_add(4))? as i8);
    for i in 0..declared.max(0) as u32 {
        if g.u8(kinds.wrapping_add(0xC + 8 * i))? == 0xFE {
            refresh = true;
            break;
        }
    }
    let id = i32::from(g.u16((state as u32).wrapping_add(8))? as i16);
    let record = g.u32(g.u32(RECORDS)?.wrapping_add((id as u32) << 3).wrapping_add(4))?;
    let width = u32::from(g.u8(record.wrapping_add(2))?) & 0x7F;
    let n = u32::from(g.u8(record.wrapping_add(3))?);
    let mut mask_at = record.wrapping_add((width + 2).wrapping_mul(n).wrapping_add(0x13) & !3);
    for i in 0..width {
        let kind = u32::from(g.u8(kinds.wrapping_add(0xC + 8 * i))?);
        if kind != 0 && kind != 0xFF && kind != 0xFE {
            let mask = g.u32(mask_at)?;
            if g.u32((words as u32).wrapping_add(kind << 2))? & mask == 0 {
                return Ok(0);
            }
        }
        mask_at = mask_at.wrapping_add(4);
    }
    let stride = (u32::from(g.u8(record.wrapping_add(2))?) & 0x7F) + 2;
    let mut entry = u64::from(record).wrapping_add(0x12);
    let mut added = 0u32;
    let mut best = 0i32;
    let mut fallback = -1i32;
    for i in 0..n {
        if call(cpu, g, game, ENTRIES_PASS, FRAME, &[owner, desc, words, entry])? as u32 != 0
            && call(cpu, g, game, ENTRY_ENABLED, FRAME, &[state, u64::from(record), u64::from(i)])? as u32 != 0
        {
            let recent = u32::from(g.u8(record.wrapping_add(8))?);
            let mut seen = None;
            if recent != 0 {
                let tail = call(cpu, g, game, RECORD_TAIL, FRAME, &[u64::from(record)])? as u32;
                let mut at = u32::from(g.u8(tail)?);
                for age in 0..recent {
                    at = at.wrapping_sub(1);
                    if (at as i32) < 0 {
                        at = recent - 1;
                    }
                    if u32::from(g.u8(tail.wrapping_add(1).wrapping_add(at))?) == i {
                        seen = Some(age as i32 + 1);
                        break;
                    }
                }
            }
            match seen {
                Some(age) => {
                    if age > best {
                        best = age;
                        fallback = i as i32;
                    }
                }
                None => {
                    let used = u32::from(g.u8(list.wrapping_add(0xC1))?);
                    if used < 0xFF {
                        added += 1;
                        g.set_u8(list.wrapping_add(used).wrapping_add(0xC2), i as u8)?;
                        let used = g.u8(list.wrapping_add(0xC1))?;
                        g.set_u8(list.wrapping_add(0xC1), used.wrapping_add(1))?;
                    }
                    if refresh {
                        call(cpu, g, game, SET_ENTRY_BITS, FRAME, &[owner, desc, entry])?;
                    }
                }
            }
        }
        entry = entry.wrapping_add(u64::from(stride));
    }
    if added == 0 && fallback != -1 {
        let used = u32::from(g.u8(list.wrapping_add(0xC1))?);
        if used < 0xFF {
            added = 1;
            g.set_u8(list.wrapping_add(used).wrapping_add(0xC2), fallback as u8)?;
            let used = g.u8(list.wrapping_add(0xC1))?;
            g.set_u8(list.wrapping_add(0xC1), used.wrapping_add(1))?;
        }
        if refresh {
            let at = (i64::from(stride as i32).wrapping_mul(i64::from(fallback)) as u64).wrapping_add(u64::from(record)).wrapping_add(0x12);
            call(cpu, g, game, SET_ENTRY_BITS, FRAME, &[owner, desc, at])?;
        }
    }
    Ok(added)
}
