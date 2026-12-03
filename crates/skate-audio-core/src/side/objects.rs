//! Game-side sound objects whose originals call through vtables or hosted services. Those calls go
//! through [`super::call`] with the original's frame size, so every callee sees the stack it did.
//! `sub_82B69978` (Collection::Release) is a no-op on the hosted Attrib database, so the releases
//! the originals make are left out.

use super::{call, leaves, sfx};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp, mem, vmx};

const NO_FIELD: u32 = 0x830D_0850;
const CLASS: u64 = 0xF0CE_F367_088E_FFF8;
/// `lfs` of these: 0.0 and 1.0.
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;

/// Virtual `slot` of each object on the list whose head is at `head` (linked through `+4`), the
/// object in r3 and `x`, when given, in f1; the next link is read after each call.
fn broadcast(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, head: u32, slot: u32, x: Option<f64>, frame: u32) -> Result<()> {
    let mut node = g.u32(head)?;
    while node != 0 {
        let target = g.u32(g.u32(node)?.wrapping_add(slot))?;
        if let Some(x) = x {
            cpu.f[1] = x;
        }
        call(cpu, g, game, target, frame, &[u64::from(node)])?;
        node = g.u32(node.wrapping_add(4))?;
    }
    Ok(())
}

/// `sub_828DF518(this)`: virtual 0x28 of each object on the list at `+0x24`.
pub(crate) fn each_listed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    broadcast(cpu, g, game, this.wrapping_add(0x24), 0x28, None, 0x60)
}

/// `sub_828DEED8(this)`: when the byte at `+0x18` is set, virtual 0x18 of each object on the list
/// at `+0x10`.
pub(crate) fn tick_listed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    if g.u8(this.wrapping_add(0x18))? == 0 {
        return Ok(());
    }
    broadcast(cpu, g, game, this.wrapping_add(0x10), 0x18, None, 0x60)
}

/// `sub_828DEE58(this, dt)`: when the byte at `+0x18` is set, `dt` to `+8`, `+4` advanced by it
/// (single precision), and virtual 0x14 of each object on the list at `+0x10` with `dt`.
pub(crate) fn advance_listed(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    if g.u8(this.wrapping_add(0x18))? == 0 {
        return Ok(());
    }
    let total = fp::add_single(fp::load_single(g, this.wrapping_add(4))?, dt);
    let head = this.wrapping_add(0x10);
    let first = g.u32(head)?;
    fp::store_single(g, this.wrapping_add(8), dt)?;
    fp::store_single(g, this.wrapping_add(4), total)?;
    if first == 0 {
        return Ok(());
    }
    broadcast(cpu, g, game, head, 0x14, Some(dt), 0x70)
}

/// `sub_828DF568(this, dt)`: `dt` to `+0x3C`, `+0x38` advanced by it; when the byte at `+0x34` is
/// set, each object on the lists at `+0x20` and then `+0x24` gets virtual 0x24 with `dt` and then
/// virtual 0x30 (f1 left as the first call left it, as in the original).
pub(crate) fn advance_both(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    let total = fp::add_single(fp::load_single(g, this.wrapping_add(0x38))?, dt);
    let enabled = g.u8(this.wrapping_add(0x34))?;
    fp::store_single(g, this.wrapping_add(0x3C), dt)?;
    fp::store_single(g, this.wrapping_add(0x38), total)?;
    if enabled == 0 {
        return Ok(());
    }
    for list in [0x20, 0x24] {
        let mut node = g.u32(this.wrapping_add(list))?;
        while node != 0 {
            let target = g.u32(g.u32(node)?.wrapping_add(0x24))?;
            cpu.f[1] = dt;
            call(cpu, g, game, target, 0x70, &[u64::from(node)])?;
            let target = g.u32(g.u32(node)?.wrapping_add(0x30))?;
            call(cpu, g, game, target, 0x70, &[u64::from(node)])?;
            node = g.u32(node.wrapping_add(4))?;
        }
    }
    Ok(())
}

/// `sub_824EF378(this)`: for each of the `[+0x4D0]` 40-byte channels from `+0x20`: wander it when
/// its first doubleword is set ([`leaves::wander`]), and when its byte at `+0x20` is set hand its
/// level (`+8`, clamped to 0..=32767 and truncated) with its id (`+0x24`) to virtual 8 of the
/// listener at `+0xC`.
pub(crate) fn push_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    let count = this.wrapping_add(0x4D0);
    if g.u32(count)? as i32 <= 0 {
        return Ok(());
    }
    let (top, zero) = (fp::load_single(g, 0x8217_47FC)?, fp::load_single(g, 0x8216_5A10)?);
    let mut i = 0u32;
    loop {
        let channel = this.wrapping_add(0x20).wrapping_add(i.wrapping_mul(0x28));
        if g.u64(channel)? != 0 {
            leaves::wander(g, channel)?;
        }
        if g.u8(channel.wrapping_add(0x20))? != 0 {
            let level = fp::load_single(g, channel.wrapping_add(8))?;
            let id = g.u32(channel.wrapping_add(0x24))?;
            let floor = fp::fsel(fp::neg_double(level), zero, level);
            let level = fp::fsel(fp::sub_single(top, floor), floor, top);
            let level = (fp::fctiwz_low_word(level) as i32).clamp(0, 0x7FFF) as u64;
            let listener = g.u32(this.wrapping_add(0xC))?;
            if listener != 0 {
                let target = g.u32(g.u32(listener)?.wrapping_add(8))?;
                call(cpu, g, game, target, 0x90, &[u64::from(listener), u64::from(id), level])?;
            }
        }
        i += 1;
        if i as i32 >= g.u32(count)? as i32 {
            return Ok(());
        }
    }
}

/// `sub_82B6D218(this, collection)`: point an instance reference at `collection`: unless it
/// already does, rebind ([`leaves::rebind_to_parent`]), store it, count a reference on it, copy its
/// `+0x24`, and set bit 0 of `+0xC` exactly when it is non-null with `+0x28` clear.
pub(crate) fn assign_collection(g: &mut Guest, this: u32, collection: u32) -> Result<()> {
    if collection == g.u32(this)? {
        return Ok(());
    }
    leaves::rebind_to_parent(g, this)?;
    g.set_u32(this, collection)?;
    let mut flag = false;
    if collection != 0 {
        let n = g.u32(collection.wrapping_add(4))?;
        g.set_u32(collection.wrapping_add(4), n.wrapping_add(1))?;
        let current = g.u32(this)?;
        g.set_u32(this.wrapping_add(4), g.u32(current.wrapping_add(0x24))?)?;
        flag = g.u32(current.wrapping_add(0x28))? == 0;
    }
    let word = g.u32(this.wrapping_add(0xC))?;
    g.set_u32(this.wrapping_add(0xC), if flag { word | 1 } else { word & !1 })
}

/// `sub_82481EC0(this)`: point `this` at the `0xB29C3B2C_13D96482` collection keyed
/// `0xD7EDBD36_2D7D2152` ([`assign_collection`]).
pub(crate) fn bind_fixed(g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    let collection = leaves::collection_of(g, game, 0xB29C_3B2C_13D9_6482, 0xD7ED_BD36_2D7D_2152)?;
    assign_collection(g, this, collection)
}

/// `sub_82496FD0(index)`: 8 for a negative index, else the word at `+0x48` of the fields of the
/// `0xD40CB4C0_FFE45676` collection keyed by entry `index` of the table at `0x8302D6F0` (16-byte
/// entries). The reference lives in the original's frame (`sp - 0x70 + 0x50`).
pub(crate) fn indexed_word(g: &mut Guest, game: &mut Game, index: u32, sp: u32) -> Result<u32> {
    if (index as i32) < 0 {
        return Ok(8);
    }
    let key = g.u64(0x8302_D6F0u32.wrapping_add(index << 4))?;
    let local = sp.wrapping_sub(0x70).wrapping_add(0x50);
    g.set_u32(local, 0)?;
    g.set_u32(local.wrapping_add(4), NO_FIELD)?;
    g.set_u32(local.wrapping_add(8), 0)?;
    g.set_u32(local.wrapping_add(0xC), 0)?;
    let collection = leaves::collection_of(g, game, 0xD40C_B4C0_FFE4_5676, key)?;
    assign_collection(g, local, collection)?;
    g.u32(g.u32(local.wrapping_add(4))?.wrapping_add(0x48))
}

/// `sub_824C1CA0(this, wheel, axis)`: the grid cell of a wheel's contact point along `axis` (1: z,
/// else x), the point (`[this+0x20] + (wheel + 0x18)*16`) turned into the board's frame
/// ([`sfx::rotate_y`]) over the cell size (`+0xC`, or `+8` for z, of `[this+0x28]`, scaled by the
/// cached Attrib factor `0x19111761_87FB9B1F` on a kind-3 seam of surface 10), floored. Stored at
/// `this + (axis*4 + wheel + 0x12)*4`; 1 when it changed. Nothing while byte `+0x14C` or `+0x155`
/// of `[this+0x20]` is set. Both vectors live in the original's frame.
pub(crate) fn wheel_cell(g: &mut Guest, game: &mut Game, this: u32, wheel: u32, axis: u32, sp: u32) -> Result<u32> {
    let state = g.u32(this.wrapping_add(0x20))?;
    if g.u8(state.wrapping_add(0x14C))? != 0 || g.u8(state.wrapping_add(0x155))? != 0 {
        return Ok(0);
    }
    let frame = sp.wrapping_sub(0xA0);
    let (turned, contact) = (frame.wrapping_add(0x50), frame.wrapping_add(0x60));
    // lvx128 ; stvx128: the quadword, both ends aligned down to 16.
    let from = state.wrapping_add(wheel.wrapping_add(0x18) << 4) & !15;
    let point = g.span(from, 16)?.to_vec();
    g.set_span(contact & !15, &point)?;
    sfx::rotate_y(g, turned, contact, g.u32(g.u32(this.wrapping_add(0x28))?.wrapping_add(4))?)?;
    let mut factor = fp::load_single(g, ONE)?;
    if sfx::wheel_seams(g, game, this, wheel, 0)? as i32 == 3 && g.u32(g.u32(this.wrapping_add(0x28))?.wrapping_add(0x10))? as i32 == 10 {
        let collection = g.u32(g.u32(g.u32(leaves::ATTRIB_CACHE)?.wrapping_add(0x1C))?)?;
        factor = fp::load_single(g, field(g, game, collection, 0x1911_1761_87FB_9B1F)?)?;
    }
    let params = g.u32(this.wrapping_add(0x28))?;
    let (along, size) = if axis as i32 == 1 {
        (fp::load_single(g, turned.wrapping_add(8))?, fp::mul_single(fp::load_single(g, params.wrapping_add(8))?, factor))
    } else {
        (fp::load_single(g, turned)?, fp::mul_single(fp::load_single(g, params.wrapping_add(0xC))?, factor))
    };
    let cell = crate::mathlib::floor(g, fp::div_single(along, size))?;
    let cell = fp::fctiwz_low_word(fp::frsp(cell));
    let at = this.wrapping_add((axis << 2).wrapping_add(wheel).wrapping_add(0x12) << 2);
    if g.u32(at)? == cell {
        return Ok(0);
    }
    g.set_u32(at, cell)?;
    Ok(1)
}

/// `sub_824CD170(this, dt)`: move the level at `+0x48` toward its target by at most the down or
/// up rate times `dt` (truncated), or set it to 0 when `dt` is not above 0. The target and both
/// rates are fields of the `0xC1831BDB_6CB1B1EA` collection keyed `0x47EC76B4_F9FC79F6`: the
/// target by the "x3" mode ([`sfx::x3_mode`]) or by flag 0x8000 / 0x4000 / 0x2000 of
/// `[0x83083C38] + 0x2F0D0` (none: 0). The reference lives in the original's frame.
pub(crate) fn slew_level(g: &mut Guest, game: &mut Game, this: u32, dt: f64, sp: u32) -> Result<()> {
    let mut level = 0u32;
    if dt > fp::load_single(g, ZERO)? {
        let flags = g.u32(0x8308_3C38)?.wrapping_add(0x2_F0D0);
        let local = sp.wrapping_sub(0xA0).wrapping_add(0x50);
        let collection = leaves::collection_of(g, game, 0xC183_1BDB_6CB1_B1EA, 0x47EC_76B4_F9FC_79F6)?;
        leaves::instance_ref(g, local, collection)?;
        let x3 = sfx::x3_mode(g, g.u32(leaves::ROOT)?)? & 0xFF;
        let collection = g.u32(local)?;
        const NEAR: u64 = 0x36F8_D124_86A9_29D1;
        let key = if x3 != 0 {
            Some(NEAR)
        } else {
            let flags = g.u32(flags)?;
            if flags & 0x8000 != 0 {
                Some(0xB601_DFAB_3AF7_DE66)
            } else if flags & 0x4000 != 0 {
                Some(0x0844_1EA8_E801_9665)
            } else if flags & 0x2000 != 0 {
                Some(NEAR)
            } else {
                None
            }
        };
        let target = match key {
            Some(key) => g.u32(field(g, game, collection, key)?)?,
            None => 0,
        };
        let rate = |g: &Guest, key| -> Result<i32> {
            let per_second = fp::load_single(g, field(g, game, collection, key)?)?;
            Ok(fp::fctiwz_low_word(fp::mul_single(per_second, dt)) as i32)
        };
        let down = rate(g, 0x6B57_BD44_C0E0_B267)?;
        let up = rate(g, 0x57AE_D5FB_C374_D8F1)?;
        let (wanted, current) = (target as i32, g.u32(this.wrapping_add(0x48))? as i32);
        level = target;
        if wanted < current && current.wrapping_sub(wanted) > down {
            level = current.wrapping_sub(down) as u32;
        } else if wanted > current && wanted.wrapping_sub(current) > up {
            level = current.wrapping_add(up) as u32;
        }
    }
    g.set_u32(this.wrapping_add(0x48), level)
}

/// The "publish a parameter" command (`sub_82B463A8`).
const PUBLISH: u32 = 0x82B4_63A8;
/// `[[LOCK_OWNER]+8]`: the object whose `+0x54`/`+0x58` virtuals (or, when null, the hosted
/// enter/leave on its `+0x60`) bracket bus posts.
const LOCK_OWNER: u32 = 0x830C_FDBC;
/// (virtual slot, hosted fallback) of the enter and the leave.
pub(crate) const ENTER: (u32, u32) = (0x54, 0x82F9_CB44);
pub(crate) const LEAVE: (u32, u32) = (0x58, 0x82F9_CB54);

/// Enter or leave the bus lock ([`lock_at`] on `[[LOCK_OWNER]+8]`).
pub(crate) fn lock(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, which: (u32, u32), r3: u64, frame: u32) -> Result<()> {
    let owner = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?;
    lock_at(cpu, g, game, owner, which, r3, frame)
}

/// Enter or leave the lock of `owner`: its function at `+0x54`/`+0x58` gets r3 as the caller
/// has it; without one, the hosted enter/leave gets the owner's `+0x60`.
pub(crate) fn lock_at(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, owner: u32, (slot, hosted): (u32, u32), r3: u64, frame: u32) -> Result<()> {
    match g.u32(owner.wrapping_add(slot))? {
        0 => call(cpu, g, game, hosted, frame, &[u64::from(g.u32(owner.wrapping_add(0x60))?)])?,
        target => call(cpu, g, game, target, frame, &[r3])?,
    };
    Ok(())
}

/// One of the bus parameters: the second field when both are equal, else a draw between them
/// ([`leaves::random_step`]; the original's `lfs f2` is the first).
fn draw(g: &mut Guest, game: &Game, collection: u32, first: u64, second: u64) -> Result<f64> {
    let (a, b) = (field(g, game, collection, first)?, field(g, game, collection, second)?);
    let (f2, f1) = (fp::load_single(g, a)?, fp::load_single(g, b)?);
    if f1 == f2 { Ok(f1) } else { leaves::random_step(g, f1, f2) }
}

/// Post `{PUBLISH, module, id, value}` to the module's system ring (`[module+8]`: base `+0x30`,
/// offset `+0xCC`) and call the module's notifier (`+4`) with `(module, id, value)` when it has
/// one. Returns r3 as the original leaves it: the notifier's result, else `module`.
pub(crate) fn post(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, module: u32, id: u32, value: f64, frame: u32) -> Result<u64> {
    let system = g.u32(module.wrapping_add(8))?;
    let offset = g.u32(system.wrapping_add(0xCC))?;
    let at = g.u32(system.wrapping_add(0x30))?.wrapping_add(offset);
    g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(0x10))?;
    fp::store_single(g, at.wrapping_add(0xC), value)?;
    g.set_u32(at, PUBLISH)?;
    g.set_u32(at.wrapping_add(4), module)?;
    g.set_u32(at.wrapping_add(8), id)?;
    let notifier = g.u32(module.wrapping_add(4))?;
    if notifier == 0 {
        return Ok(u64::from(module));
    }
    cpu.f[1] = value;
    call(cpu, g, game, notifier, frame, &[u64::from(module), u64::from(id)])
}

/// `sub_824916E8(manager, bus)`: configure bus `bus` once (flag byte `manager + 0x47C + bus`; bus 8
/// never). When its Attrib collection (class `0xAA801D9F_C0ADBBBF`, key from the table at
/// `0x8224DC78`, 0 past it) is enabled, and inside the manager's lock: draw three parameters
/// ([`draw`]) for the module at `+8` of the bus record `[manager + (bus + 0x10F)*4]` and three for
/// the one at `+0xC`, post each set as ids 0-2 ([`post`]), and post one plain field as id 0 to the
/// module at `+4`. The reference lives in the original's frame (`sp - 0xD0 + 0x50`).
pub(crate) fn configure_bus(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, manager: u32, bus: u32) -> Result<()> {
    const FRAME: u32 = 0xD0;
    if bus as i32 == 8 {
        return Ok(());
    }
    let done = manager.wrapping_add(bus).wrapping_add(0x47C);
    if g.u8(done)? != 0 {
        return Ok(());
    }
    g.set_u8(done, 1)?;
    let key = if (bus as i32) < 8 { g.u64(0x8224_DC78u32.wrapping_add(bus << 3))? } else { 0 };
    let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let collection = leaves::collection_of(g, game, 0xAA80_1D9F_C0AD_BBBF, key)?;
    leaves::instance_ref(g, local, collection)?;
    let collection = g.u32(local)?;
    let enabled = field(g, game, collection, 0xC6DA_68C1_2A38_22D2)?;
    if g.u8(enabled)? == 0 {
        return Ok(());
    }
    lock(cpu, g, game, ENTER, u64::from(enabled), FRAME)?;
    let record = |g: &Guest| g.u32(manager.wrapping_add(bus.wrapping_add(0x10F) << 2));
    for (module_at, pairs) in [
        (8, [(0x5B48_CBEB_3EB4_40D2, 0x2B77_D4F5_8AF7_1CCF), (0x7317_CC02_098B_DFF6, 0x90A9_4DDD_A5F8_04CB), (0xF30B_7500_D67E_206B, 0xB419_0B5C_4243_2FA2)]),
        (0xC, [(0x3264_F689_300A_522A, 0x1DA6_11DA_4DE5_A67A), (0x5486_8EDE_952E_F581, 0x2585_3859_640A_3796), (0x594D_91B3_0B95_483A, 0xCDF5_99CD_EC9C_7C64)]),
    ] {
        let mut values = [0.0; 3];
        for (value, (first, second)) in values.iter_mut().zip(pairs) {
            *value = draw(g, game, collection, first, second)?;
        }
        for (id, value) in values.into_iter().enumerate() {
            let module = g.u32(record(g)?.wrapping_add(module_at))?;
            post(cpu, g, game, module, id as u32, value, FRAME)?;
        }
    }
    let value = fp::load_single(g, field(g, game, collection, 0x2086_A0CE_99C3_9A86)?)?;
    let module = g.u32(record(g)?.wrapping_add(4))?;
    let r3 = post(cpu, g, game, module, 0, value, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// The bus collections' class, and the field that marks one configured from its fixed values.
const BUS_CLASS: u64 = 0xAA80_1D9F_C0AD_BBBF;
const BUS_ENABLED: u64 = 0xC6DA_68C1_2A38_22D2;

/// `sub_82491180(manager)`: every frame, inside the manager's lock, for each of the 8 buses:
/// unless its collection is marked enabled ([`configure_bus`] handles those), post live
/// parameters from the keyed levels of `[[ROOT]+0x2D4]` ([`leaves::keyed_level`]), as ids 0-2 to
/// the modules at bus record `+8` and `+0xC` (clamped to 0..96000, 0.1..20 and 0.2..20), and the
/// collection's `0x2086A0CE_99C39A86` field (clamped to 0..1000) as id 0 to the one at `+4`; then
/// clear the bus's configured flag. The collection gets a counted reference the original never
/// drops (its release is the hosted no-op).
pub(crate) fn dynamic_buses(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, manager: u32) -> Result<()> {
    const FRAME: u32 = 0x110;
    lock(cpu, g, game, ENTER, u64::from(manager), FRAME)?;
    let single = |g: &Guest, at: u32| fp::load_single(g, at);
    let (thousand, fifth, top) = (single(g, 0x8225_6FE8)?, single(g, 0x8209_9280)?, single(g, 0x822F_8920)?);
    let (twenty, tenth, zero) = (single(g, 0x8209_96EC)?, single(g, 0x8206_41A8)?, single(g, ZERO)?);
    // fsel a,b,c = a >= 0 ? b : c (NaN takes c), on fsubs differences, as the original clamps.
    let at_least = |floor: f64, x: f64| fp::fsel(fp::sub_single(floor, x), floor, x);
    let at_most = |ceiling: f64, x: f64| fp::fsel(fp::sub_single(ceiling, x), x, ceiling);
    let record = |g: &Guest, bus: u32| g.u32(manager.wrapping_add(0x43C).wrapping_add(4 * bus));
    let mut r3 = 0u64;
    for bus in 0..8u32 {
        let key = g.u64(0x8224_DC78 + 8 * bus)?;
        let class = game.attrib.class(g, &mut *game.heap, BUS_CLASS)?;
        let collection = if class == 0 { 0 } else { game.attrib.collection(g, &mut *game.heap, g.u64(class)?, key)? };
        let enabled = if collection == 0 {
            NO_FIELD
        } else {
            let count = g.u32(collection.wrapping_add(4))?;
            g.set_u32(collection.wrapping_add(4), count.wrapping_add(1))?;
            field(g, game, collection, BUS_ENABLED)?
        };
        r3 = u64::from(enabled);
        if g.u8(enabled)? == 0 {
            for (module_at, keys) in [
                (8, [0xE170_29CE_4388_E1E8, 0xC273_73E7_FD2D_CE47, 0xEA2E_D27D_2524_7927]),
                (0xC, [0x816A_58EC_CCD4_112D, 0x8802_BC54_7590_4597, 0xD4ED_2F0B_A77A_CAB5]),
            ] {
                let levels = g.u32(g.u32(leaves::ROOT)?.wrapping_add(0x2D4))?;
                let first = leaves::keyed_level(g, levels, keys[0])?;
                let floor = fp::fsel(fp::neg_double(first), zero, first);
                let second = at_most(twenty, at_least(tenth, leaves::keyed_level(g, levels, keys[1])?));
                let third = at_most(twenty, at_least(fifth, leaves::keyed_level(g, levels, keys[2])?));
                for (id, value) in [at_most(top, floor), second, third].into_iter().enumerate() {
                    let module = g.u32(record(g, bus)?.wrapping_add(module_at))?;
                    r3 = post(cpu, g, game, module, id as u32, value, FRAME)?;
                }
            }
            let value = fp::load_single(g, field(g, game, collection, 0x2086_A0CE_99C3_9A86)?)?;
            let floor = fp::fsel(fp::neg_double(value), zero, value);
            let module = g.u32(record(g, bus)?.wrapping_add(4))?;
            r3 = post(cpu, g, game, module, 0, at_most(thousand, floor), FRAME)?;
        }
        g.set_u8(manager.wrapping_add(0x47C).wrapping_add(bus), 0)?;
        if collection != 0 {
            r3 = u64::from(collection);
        }
    }
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_8248DB78(this, slot)`: when the byte at `+0x438` is set, inside the bus lock, post the
/// levels at `+0x384`, `+0x388` and `+0x38C`, each times `+0x68` (single precision), as id 0 to the
/// modules at `+0xC`, `+0x10` and `+0x14` of the record `[this + (slot + 0xE)*4]`.
pub(crate) fn post_slot_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    if g.u8(this.wrapping_add(0x438))? == 0 {
        return Ok(());
    }
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let record = this.wrapping_add(slot.wrapping_add(0xE) << 2);
    let mut r3 = 0;
    for (level, module_at) in [(0x384, 0xC), (0x388, 0x10), (0x38C, 0x14)] {
        let value = fp::mul_single(fp::load_single(g, this.wrapping_add(level))?, fp::load_single(g, this.wrapping_add(0x68))?);
        let module = g.u32(g.u32(record)?.wrapping_add(module_at))?;
        cpu.f[1] = value;
        r3 = post(cpu, g, game, module, 0, value, FRAME)?;
    }
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_8248FFF8(this)`: inside the bus lock, post the two parameter triples whose first module
/// is set: values from `+0x7C`, ids from `+0x88` and modules from `+0x94`; then the same from
/// `+0xA0`. The leave gets r3 as the original leaves it (0 when the second triple is absent).
pub(crate) fn post_triples(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let mut r3 = 0;
    for base in [0x7C, 0xA0] {
        let at = |k: u32| this.wrapping_add(base + k);
        r3 = u64::from(g.u32(at(0x18))?);
        if r3 == 0 {
            continue;
        }
        for k in [0, 4, 8] {
            let (module, id, value) = (g.u32(at(0x18 + k))?, g.u32(at(0xC + k))?, fp::load_single(g, at(k))?);
            cpu.f[1] = value;
            r3 = post(cpu, g, game, module, id, value, FRAME)?;
        }
    }
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_828EB410(this)`: walk the ring at `+0x80` (items at node `+8`): each item whose state
/// (virtual 0x18 with its 8-byte id `+0x18`) is 4 and that virtual 0x58 accepts becomes the choice
/// at `+0x98` (its 32 bytes) when its id differs from the choice's (`+0xB0`), the level then
/// starting at its `+0xC`, or else lowers that level to its `+0xC`; `+0x90` mirrors the choice's id.
/// With a choice, `+0xA4` gets the lowest level and virtual 0x54 the choice; without one the choice
/// is cleared (`+0xA0` to -1, `+0xA4` to 0.0) and virtual 0x54 gets null.
pub(crate) fn choose_lowest(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let at = |k: u32| this.wrapping_add(k);
    let ring = at(0x80);
    g.set_u64(at(0x90), 0)?;
    let mut lowest = fp::load_single(g, ONE)?;
    let mut node = g.u32(ring)?;
    while node != ring {
        let item = g.u32(node.wrapping_add(8))?;
        let target = g.u32(g.u32(this)?.wrapping_add(0x18))?;
        let state = call(cpu, g, game, target, FRAME, &[u64::from(this), g.u64(item.wrapping_add(0x18))?])?;
        let target = g.u32(g.u32(this)?.wrapping_add(0x58))?;
        if state as u32 as i32 == 4 && call(cpu, g, game, target, FRAME, &[u64::from(this), u64::from(item)])? as u8 != 0 {
            if g.u64(item.wrapping_add(0x18))? != g.u64(at(0xB0))? {
                for k in [0, 8, 0x10, 0x18] {
                    g.set_u64(at(0x98 + k), g.u64(item.wrapping_add(k))?)?;
                }
                lowest = fp::load_single(g, item.wrapping_add(0xC))?;
            } else {
                let level = fp::load_single(g, item.wrapping_add(0xC))?;
                if level < lowest {
                    lowest = level;
                }
            }
            g.set_u64(at(0x90), g.u64(at(0xB0))?)?;
        }
        node = g.u32(node)?;
    }
    let choice = if g.u64(at(0x90))? != 0 {
        fp::store_single(g, at(0xA4), lowest)?;
        at(0x98)
    } else {
        g.set_u32(at(0x98), 0)?;
        g.set_u64(at(0xB0), 0)?;
        g.set_u8(at(0xA8), 0)?;
        g.set_u32(at(0xAC), 0)?;
        g.set_u32(at(0x9C), 0)?;
        g.set_u32(at(0xA0), u32::MAX)?;
        fp::store_single(g, at(0xA4), fp::load_single(g, ZERO)?)?;
        0
    };
    let target = g.u32(g.u32(this)?.wrapping_add(0x54))?;
    call(cpu, g, game, target, FRAME, &[u64::from(this), u64::from(choice)])?;
    Ok(())
}

/// `sub_8279E180(this)`: virtual 0x10 of the owner `+0x70`; when that answers non-null, the
/// owner's virtual 0x10 again and virtual 0x10 of what it answers. r3 is left as the last call's.
pub(crate) fn owner_twice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let owner_call = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game| -> Result<u64> {
        let owner = g.u32(this.wrapping_add(0x70))?;
        let target = g.u32(g.u32(owner)?.wrapping_add(0x10))?;
        call(cpu, g, game, target, FRAME, &[u64::from(owner)])
    };
    if owner_call(cpu, g, game)? as u32 == 0 {
        return Ok(());
    }
    let inner = owner_call(cpu, g, game)?;
    let target = g.u32(g.u32(inner as u32)?.wrapping_add(0x10))?;
    call(cpu, g, game, target, FRAME, &[inner])?;
    Ok(())
}

/// Whether the slot an item names is up: the word at `[+8] + 0x1F40C + ([+0x14]*40 + index)*100`
/// is 1 (`sub_828EB028` and `sub_828EA3D0` index it the same way).
fn slot_up(g: &Guest, this: u32, index: u32) -> Result<bool> {
    let row = g.u32(this.wrapping_add(0x14))?.wrapping_mul(40).wrapping_add(index).wrapping_mul(100);
    Ok(g.u32(g.u32(this.wrapping_add(8))?.wrapping_add(row).wrapping_add(0x1_F40C))? as i32 == 1)
}

/// `sub_828EB028(this)`: for each item on the ring at `+0x80` whose state (virtual 0x18 with its id
/// `+0x18`) is 1, whose `+4` is 1 and whose slot (`+8`) is up ([`slot_up`]): virtual 0x38 with it
/// when its `+0x14` is clear, else virtual 0x3C.
pub(crate) fn start_ready(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let ring = this.wrapping_add(0x80);
    let mut node = g.u32(ring)?;
    while node != ring {
        let item = g.u32(node.wrapping_add(8))?;
        let target = g.u32(g.u32(this)?.wrapping_add(0x18))?;
        let state = call(cpu, g, game, target, FRAME, &[u64::from(this), g.u64(item.wrapping_add(0x18))?])?;
        if state as u32 as i32 == 1 && g.u32(item.wrapping_add(4))? as i32 == 1 && slot_up(g, this, g.u32(item.wrapping_add(8))?)? {
            let slot = if g.u32(item.wrapping_add(0x14))? == 0 { 0x38 } else { 0x3C };
            let target = g.u32(g.u32(this)?.wrapping_add(slot))?;
            call(cpu, g, game, target, FRAME, &[u64::from(this), u64::from(item)])?;
        }
        node = g.u32(node)?;
    }
    Ok(())
}

/// `sub_828EA3D0(this, dt)`: while an id is set (`+0x20`), the clock `+0x40` runs on by `dt`; once
/// past `+0x44`, the item on the ring at `+0x28` with the highest `+0x10` (signed, above -1) of
/// those at `+0xC` 1, slot up ([`slot_up`] with `+0x14`) and `+0x1C` clear goes to virtual 0x30;
/// then the clock restarts at 0.0 and `+0x44` becomes virtual 0x2C's answer for the id (f1).
/// Virtual 0x30 also gets the id as read on entry in r5, as the original leaves it there.
pub(crate) fn rotate_after(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let at = |k: u32| this.wrapping_add(k);
    let entry_id = g.u64(at(0x20))?;
    if entry_id == 0 {
        return Ok(());
    }
    let clock = fp::add_single(dt, fp::load_single(g, at(0x40))?);
    fp::store_single(g, at(0x40), clock)?;
    if !(clock > fp::load_single(g, at(0x44))?) {
        return Ok(());
    }
    let ring = at(0x28);
    let (mut best, mut chosen) = (-1i32, 0u32);
    let mut node = g.u32(ring)?;
    while node != ring {
        let item = g.u32(node.wrapping_add(8))?;
        if g.u32(item.wrapping_add(0xC))? as i32 == 1 && slot_up(g, this, g.u32(item.wrapping_add(0x14))?)? && g.u32(item.wrapping_add(0x1C))? == 0 {
            let rank = g.u32(item.wrapping_add(0x10))? as i32;
            if rank > best {
                (best, chosen) = (rank, item);
            }
        }
        node = g.u32(node)?;
    }
    if chosen != 0 {
        let target = g.u32(g.u32(this)?.wrapping_add(0x30))?;
        call(cpu, g, game, target, FRAME, &[u64::from(this), u64::from(chosen), entry_id])?;
    }
    let target = g.u32(g.u32(this)?.wrapping_add(0x2C))?;
    let id = g.u64(at(0x20))?;
    fp::store_single(g, at(0x40), fp::load_single(g, ZERO)?)?;
    call(cpu, g, game, target, FRAME, &[u64::from(this), id])?;
    fp::store_single(g, at(0x44), cpu.f[1])
}

/// `*(0x8307762C)`: the grain players' lock owner and scheduler system.
const GRAIN_SYSTEM: u32 = 0x8307_762C;

/// `sub_828EBE68(this)`: reset a grain player: clear `+0x90`, `+0x16C`/`+0x16E` (halves), `+0x170`
/// to 1; its 16 twelve-byte entries from `+0xAC` get -1.0, -1.0 and their number (1-16, half);
/// then entry 0 gets -2.0 and half -1, `+0x168` -1 and the byte `+0x24` 0. Inside the system's lock
/// (`[0x8307762C]`; its enter gets the original's leftover r3, 0x168) register the instance at
/// `+0x94` as "Grain Player" (`sub_82481BE0` with the callback `0x828ECE98`); then the byte `+0x2C`
/// is set.
pub(crate) fn reset_grain_player(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = |k: u32| this.wrapping_add(k);
    g.set_u32(at(0x90), 0)?;
    g.set_u16(at(0x16E), 0)?;
    g.set_u16(at(0x16C), 0)?;
    g.set_u16(at(0x170), 1)?;
    let minus_one = g.u32(sfx::MINUS_ONE)?;
    for i in 0..16u32 {
        let entry = at(0xAC + 12 * i);
        g.set_u32(entry, minus_one)?;
        g.set_u32(entry + 4, minus_one)?;
        g.set_u16(entry + 8, (i + 1) as u16)?;
    }
    g.set_u8(at(0x24), 0)?;
    g.set_u16(at(0x168), 0xFFFF)?;
    g.set_u16(at(0xB4), 0xFFFF)?;
    g.set_u32(at(0xAC), g.u32(0x8209_4178)?)?;
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, ENTER, 0x168, FRAME)?;
    let system = g.u32(GRAIN_SYSTEM)?;
    let r3 = call(cpu, g, game, 0x8248_1BE0, FRAME, &[u64::from(system), u64::from(at(0x94)), 0x828E_CE98, u64::from(this), 0x8217_404C, 0, 0])?;
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, LEAVE, r3, FRAME)?;
    g.set_u8(at(0x2C), 1)
}

/// Queue `{RELEASE (sub_82B49238), module}` on the ring of the module's system (`[module+0x10]`:
/// base `+0x30`, offset `+0xCC`). Returns the offset the entry went to.
pub(crate) fn release(g: &mut Guest, module: u32) -> Result<u32> {
    const RELEASE: u32 = 0x82B4_9238;
    let system = g.u32(module.wrapping_add(0x10))?;
    let offset = g.u32(system.wrapping_add(0xCC))?;
    let entry = g.u32(system.wrapping_add(0x30))?.wrapping_add(offset);
    g.set_u32(system.wrapping_add(0xCC), offset.wrapping_add(8))?;
    g.set_u32(entry, RELEASE)?;
    g.set_u32(entry.wrapping_add(4), module)?;
    Ok(offset)
}

/// `sub_82975E70(this)`: inside the grain system's lock, release the graph at `+4` ([`release`];
/// no null check, as in the original) and clear it; the leave gets the ring's new offset in r3, as
/// the original leaves it. Then the seven handles from `+8` are cleared.
pub(crate) fn release_graph(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, ENTER, u64::from(this), FRAME)?;
    let owner = g.u32(GRAIN_SYSTEM)?;
    let offset = release(g, g.u32(this.wrapping_add(4))?)?;
    g.set_u32(this.wrapping_add(4), 0)?;
    lock_at(cpu, g, game, owner, LEAVE, u64::from(offset) + 8, FRAME)?;
    for k in 0..7 {
        g.set_u32(this.wrapping_add(8 + 4 * k), 0)?;
    }
    Ok(())
}

/// `sub_828DE130` / `sub_828DE218` / `sub_828DE300` / `sub_828DE3E8(this, x)`: when `x` differs
/// from the single at `at` (`+0x98`, `+0x9C`, `+0xA0`, `+0xA4`), store it and, inside the lock of
/// `[+8]` ([`lock_at`]), post it as id 0 to the module at `[+0x2C] + slot` (4, 8, 0xC, 0x10).
pub(crate) fn set_param(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, x: f64, at: u32, slot: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    if x == fp::load_single(g, this.wrapping_add(at))? {
        return Ok(());
    }
    fp::store_single(g, this.wrapping_add(at), x)?;
    lock_at(cpu, g, game, g.u32(this.wrapping_add(8))?, ENTER, u64::from(this), FRAME)?;
    let value = fp::load_single(g, this.wrapping_add(at))?;
    cpu.f[1] = value;
    let module = g.u32(g.u32(this.wrapping_add(0x2C))?.wrapping_add(slot))?;
    let r3 = post(cpu, g, game, module, 0, value, FRAME)?;
    lock_at(cpu, g, game, g.u32(this.wrapping_add(8))?, LEAVE, r3, FRAME)
}

/// `sub_82976020(this, options)`: build the module graph for the description `[+0x58]` through
/// `sub_82B48C48` (system `[0x8307762C]`) and map its seven slots to `+8..+0x24` (`[graph + 0x50 +
/// 4*index]`, 0 for an unused slot); the graph goes to `+4`. The 12-byte entries (`+0` data, `+4`
/// template, `+8` kind) and the slot map are built in the original's frame (`sp - 0x140 + 0x80` and
/// `+0x60`), in the original's store order, because the builder and `[0x83084348]`'s virtual 4
/// read them there: entry 0 is the template `[[0x83084348]+0x107C]` with its records' second
/// doublewords copied to `+0x50` (then `0x7FF7FFF1`, 1.0 over the first two words). The byte
/// `+0x62` is whether the description's `+0x10` is -127.0 (kinds 2 for it, else 1).
pub(crate) fn build_graph(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, options: u32) -> Result<()> {
    const FRAME: u32 = 0x140;
    const GRAPHS: u32 = 0x8308_4348;
    let local = |k: u32| (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(k);
    let (slots, data, entries) = (local(0x60), local(0x50), local(0x80));
    let entry = |k: u32| entries.wrapping_add(12 * k);
    for k in 0..7 {
        g.set_u32(slots + 4 * k, u32::MAX)?;
    }
    let desc = g.u32(this.wrapping_add(0x58))?;
    let flagged = fp::load_single(g, desc.wrapping_add(0x10))? == fp::load_single(g, 0x822F_8EEC)?;
    g.set_u8(this.wrapping_add(0x62), u8::from(flagged))?;
    let graphs = g.u32(GRAPHS)?;
    let template = g.u32(graphs.wrapping_add(0x107C))?;
    let records = g.u32(template.wrapping_add(0x14))?;
    for k in 0..u32::from(g.u8(template.wrapping_add(0x29))?) {
        g.set_u64(data + 8 * k, g.u64(records.wrapping_add(8 + 0x28 * k))?)?;
    }
    let kind = u8::from(flagged) + 1;
    g.set_u32(entry(0) + 4, template)?;
    g.set_u32(slots, 0)?;
    g.set_u32(entry(0), data)?;
    g.set_u32(data + 4, g.u32(ONE)?)?;
    g.set_u32(data, 0x7FF7_FFF1)?;
    g.set_u8(entry(0) + 8, kind)?;
    g.set_u32(entry(1), 0)?;
    let count = if g.u8(desc.wrapping_add(0x44))? != 0 {
        g.set_u32(slots + 0xC, 1)?;
        g.set_u32(entry(2), 0)?;
        g.set_u8(entry(2) + 8, 1)?;
        g.set_u32(entry(1) + 4, g.u32(graphs.wrapping_add(0x1088))?)?;
        g.set_u32(entry(2) + 4, g.u32(graphs.wrapping_add(0x1090))?)?;
        g.set_u32(slots + 0x14, 2)?;
        g.set_u8(entry(1) + 8, kind)?;
        3
    } else {
        g.set_u32(slots + 4, 1)?;
        g.set_u32(entry(1) + 4, g.u32(graphs.wrapping_add(0x1080))?)?;
        g.set_u8(entry(1) + 8, kind)?;
        let mut n = 2;
        if g.u8(options)? != 0 || !(fp::load_single(g, desc.wrapping_add(0xC))? == fp::load_single(g, ONE)?) {
            g.set_u32(entry(2), 0)?;
            g.set_u32(slots + 8, 2)?;
            g.set_u32(entry(2) + 4, g.u32(graphs.wrapping_add(0x1084))?)?;
            g.set_u8(entry(2) + 8, kind)?;
            n = 3;
        }
        g.set_u32(slots + 0xC, n)?;
        g.set_u32(entry(n), 0)?;
        g.set_u8(entry(n) + 8, kind)?;
        g.set_u32(entry(n) + 4, g.u32(graphs.wrapping_add(0x1088))?)?;
        let mut next = n + 1;
        let tag = g.u8(desc.wrapping_add(3))?;
        if tag != 0xFF {
            g.set_u8(this.wrapping_add(0x61), next as u8)?;
            let index = i64::from(g.u8(desc.wrapping_add(2))? as i8);
            let shape = g.u32(graphs.wrapping_add(20u32.wrapping_mul((index + 0xB5) as u32)).wrapping_add(8))?.wrapping_add(0x1C);
            let target = g.u32(g.u32(graphs)?.wrapping_add(4))?;
            let args = [u64::from(graphs), u64::from(this.wrapping_add(0x60)), u64::from(entry(next)), u64::from(shape), index as u64, u64::from(tag)];
            call(cpu, g, game, target, FRAME, &args)?;
        }
        let graphs = g.u32(GRAPHS)?;
        let flagged = g.u8(this.wrapping_add(0x62))?;
        if flagged == 0 {
            g.set_u32(slots + 0x10, next)?;
            g.set_u32(entry(next) + 4, g.u32(graphs.wrapping_add(0x108C))?)?;
            g.set_u32(entry(next), 0)?;
            g.set_u8(entry(next) + 8, 6)?;
            next += 1;
        }
        g.set_u32(slots + 0x18, next)?;
        g.set_u32(entry(next) + 4, g.u32(graphs.wrapping_add(0x1094))?)?;
        g.set_u32(entry(next), 0)?;
        g.set_u8(entry(next) + 8, if flagged == 0 { 6 } else { 2 })?;
        next + 1
    };
    let system = g.u32(GRAIN_SYSTEM)?;
    let graph = call(cpu, g, game, 0x82B4_8C48, FRAME, &[u64::from(system), 0, u64::from(count), u64::from(entries)])?;
    g.set_u32(this.wrapping_add(4), graph as u32)?;
    for k in 0..7 {
        let index = g.u32(slots + 4 * k)?;
        let handle = if index as i32 == -1 { 0 } else { g.u32((graph as u32).wrapping_add(0x50).wrapping_add(index << 2))? };
        g.set_u32(this.wrapping_add(8 + 4 * k), handle)?;
    }
    Ok(())
}

/// Graph template tags (`'Sub0'`, `'Sen0'`, `'HI20'`, `'LI20'`, `'PI20'`, `'Pn21'`).
const SUB0: u32 = 0x5375_6230;
const SEN0: u32 = 0x5365_6E30;
const BUILD: u32 = 0x82B4_8C48;
const CLASS_DEFAULTS: u32 = 0x82B4_6260;

/// The registered graph template tagged `tag` ([`template_in`] the list at `[[0x830CFDBC]+0xC]`).
fn template(g: &Guest, tag: u32) -> Result<u32> {
    template_in(g, g.u32(g.u32(LOCK_OWNER)?.wrapping_add(0xC))?, tag)
}

/// The template tagged `tag` on the list whose first node is at `head`: nodes link through `+0`,
/// each template 0x20 before its node with its tag at `+0x24`. 0 when absent.
fn template_in(g: &Guest, head: u32, tag: u32) -> Result<u32> {
    let mut node = g.u32(head)?;
    while node != 0 {
        let template = node.wrapping_sub(0x20);
        node = g.u32(node)?;
        if g.u32(template.wrapping_add(0x24))? == tag {
            return Ok(template);
        }
    }
    Ok(0)
}

/// A template's record data into the frame at `dst`: the second doubleword of each of its
/// `[+0x29]` 0x28-byte records (`[+0x14]`), as the builders' `ldu`/`stdu` loop copies it.
fn template_data(g: &mut Guest, dst: u32, template: u32) -> Result<()> {
    let records = g.u32(template.wrapping_add(0x14))?;
    for k in 0..u32::from(g.u8(template.wrapping_add(0x29))?) {
        g.set_u64(dst.wrapping_add(8 * k), g.u64(records.wrapping_add(8 + 0x28 * k))?)?;
    }
    Ok(())
}

/// Send `{0x7FF7FFF4, value}`, built at `message` in the frame, to virtual 4 of `module` (r4 0:
/// the originals leave the 0 they passed `sub_82B46260`, which keeps it). Returns r3.
fn send(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, module: u32, message: u32, value: u32, frame: u32) -> Result<u64> {
    g.set_u32(message, 0x7FF7_FFF4)?;
    g.set_u32(message.wrapping_add(4), value)?;
    let target = g.u32(g.u32(module)?.wrapping_add(4))?;
    call(cpu, g, game, target, frame, &[u64::from(module), 0, u64::from(message)])
}

/// The word the first sends carry: `[[[0x830CFDEC]+0x34]]`.
fn send_value(g: &Guest) -> Result<u32> {
    g.u32(g.u32(g.u32(0x830C_FDEC)?.wrapping_add(0x34))?)
}

/// `sub_82498248(this, x)`: inside the bus lock, build the three-module graph ('Sub0', 'Sen0',
/// 'Sen0', kind 2 each; entries in the original's frame at `sp - 0xC0 + 0x60`) with order 1, keep
/// it at `+0xC` and its modules at `+8`; seed 'Sen0' defaults into the frame (`+0x50`), then send
/// module 1 the `[0x830CFDEC]` word, post it 0.0 as id 0, and send module 2 `x`.
pub(crate) fn build_sub_sen(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, x: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (sub, sen) = (template(g, SUB0)?, template(g, SEN0)?);
    for (at, word) in [(0x64, sub), (0x70, sen), (0x60, 0)] {
        g.set_u32(sp + at, word)?;
    }
    g.set_u8(sp + 0x68, 2)?;
    g.set_u32(sp + 0x6C, 0)?;
    g.set_u8(sp + 0x74, 2)?;
    g.set_u32(sp + 0x78, 0)?;
    g.set_u32(sp + 0x7C, sen)?;
    g.set_u8(sp + 0x80, 2)?;
    let system = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?;
    let graph = call(cpu, g, game, BUILD, FRAME, &[u64::from(system), 1, 3, u64::from(sp + 0x60)])? as u32;
    g.set_u32(this.wrapping_add(0xC), graph)?;
    g.set_u32(this.wrapping_add(8), graph.wrapping_add(0x50))?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x50)])?;
    let modules = g.u32(this.wrapping_add(8))?;
    let value = send_value(g)?;
    send(cpu, g, game, g.u32(modules.wrapping_add(4))?, sp + 0x50, value, FRAME)?;
    let zero = fp::load_single(g, ZERO)?;
    cpu.f[1] = zero;
    post(cpu, g, game, g.u32(g.u32(this.wrapping_add(8))?.wrapping_add(4))?, 0, zero, FRAME)?;
    let r3 = send(cpu, g, game, g.u32(g.u32(this.wrapping_add(8))?.wrapping_add(8))?, sp + 0x50, x, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_82488DD0(graph_out, modules_out, x, level)`: inside the bus lock, build the "Splicer Wet
/// SubMix" graph ('Sub0' with its template data and name, then 'Sen0' twice, kind 6 each; frame
/// `sp - 0xD0`, entries at `+0x60`) with order 4 into `*graph_out` and its modules into
/// `*modules_out`; seed 'Sen0' defaults at `+0x58`, send module 1 the `[0x830CFDEC]` word, post it
/// `level` as id 0, and send module 2 `x`.
pub(crate) fn build_splicer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, graph_out: u32, modules_out: u32, x: u32, level: f64) -> Result<()> {
    const FRAME: u32 = 0xD0;
    lock(cpu, g, game, ENTER, u64::from(graph_out), FRAME)?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (sub, sen) = (template(g, SUB0)?, template(g, SEN0)?);
    template_data(g, sp + 0x50, sub)?;
    for (at, word) in [(0x64, sub), (0x70, sen), (0x7C, sen), (0x6C, 0)] {
        g.set_u32(sp + at, word)?;
    }
    g.set_u8(sp + 0x68, 6)?;
    g.set_u32(sp + 0x50, 0x7FF7_FFF3)?;
    g.set_u32(sp + 0x54, 0x8224_D660)?;
    g.set_u32(sp + 0x60, sp + 0x50)?;
    g.set_u8(sp + 0x74, 6)?;
    g.set_u32(sp + 0x78, 0)?;
    g.set_u8(sp + 0x80, 6)?;
    let system = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?;
    let graph = call(cpu, g, game, BUILD, FRAME, &[u64::from(system), 4, 3, u64::from(sp + 0x60)])? as u32;
    g.set_u32(graph_out, graph)?;
    g.set_u32(modules_out, graph.wrapping_add(0x50))?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x58)])?;
    let modules = g.u32(modules_out)?;
    let value = send_value(g)?;
    send(cpu, g, game, g.u32(modules.wrapping_add(4))?, sp + 0x58, value, FRAME)?;
    post(cpu, g, game, g.u32(g.u32(modules_out)?.wrapping_add(4))?, 0, level, FRAME)?;
    let r3 = send(cpu, g, game, g.u32(g.u32(modules_out)?.wrapping_add(8))?, sp + 0x58, x, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_82494188(this)`: inside the bus lock, build the "FootStep SubMix" graph of seven modules
/// (frame `sp - 0x130`, entries at `+0x70`): 'Sub0' with its template data and name, 'HI20',
/// 'LI20', 'PI20', 'Sen0' (kind 1), then 'Pn21' with its template data (third doubleword
/// `0x7FF7FFF1`, 0.0) and 'Sen0' (kind the byte `+0x1C`), order 4, into `+0x20` with its modules at
/// `+0x24`; seed 'Sen0' defaults and send module 4 the `[0x830CFDEC]` word (at `+0x60`), then seed
/// again and send module 6 the word `[[[0x830CFDBC]+0x2C]]` (at `+0x58`).
pub(crate) fn build_footstep(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x130;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let tags = [SUB0, SEN0, 0x4849_3230, 0x4C49_3230, 0x5049_3230, 0x506E_3231];
    let mut found = [0u32; 6];
    for (slot, tag) in found.iter_mut().zip(tags) {
        *slot = template(g, tag)?;
    }
    let [sub, sen, hi20, li20, pi20, pn21] = found;
    template_data(g, sp + 0x50, sub)?;
    for (at, word) in [(0x80, hi20), (0x8C, li20), (0x74, sub)] {
        g.set_u32(sp + at, word)?;
    }
    g.set_u32(sp + 0x7C, 0)?;
    for at in [0x78, 0x84, 0x90, 0x9C, 0xA8] {
        g.set_u8(sp + at, 1)?;
    }
    for (at, word) in [(0x50, 0x7FF7_FFF3), (0x54, 0x8224_DCE4), (0x70, sp + 0x50), (0x88, 0), (0x94, 0), (0x98, pi20), (0xA0, 0), (0xA4, sen)] {
        g.set_u32(sp + at, word)?;
    }
    template_data(g, sp + 0xD0, pn21)?;
    let kind = g.u8(this.wrapping_add(0x1C))?;
    for (at, word) in [(0xB0, pn21), (0xB8, 0), (0xBC, sen), (0xAC, sp + 0xD0), (0xE0, 0x7FF7_FFF1), (0xE4, g.u32(ZERO)?)] {
        g.set_u32(sp + at, word)?;
    }
    g.set_u8(sp + 0xB4, kind)?;
    g.set_u8(sp + 0xC0, kind)?;
    let system = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?;
    let graph = call(cpu, g, game, BUILD, FRAME, &[u64::from(system), 4, 7, u64::from(sp + 0x70)])? as u32;
    g.set_u32(this.wrapping_add(0x20), graph)?;
    g.set_u32(this.wrapping_add(0x24), graph.wrapping_add(0x50))?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x60)])?;
    let modules = g.u32(this.wrapping_add(0x24))?;
    let value = send_value(g)?;
    send(cpu, g, game, g.u32(modules.wrapping_add(0x10))?, sp + 0x60, value, FRAME)?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x58)])?;
    let value = g.u32(g.u32(g.u32(LOCK_OWNER)?.wrapping_add(0x2C))?)?;
    let r3 = send(cpu, g, game, g.u32(g.u32(this.wrapping_add(0x24))?.wrapping_add(0x18))?, sp + 0x58, value, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_8269A878` / `sub_82E1F0A8`: a tail call to virtual `slot` of r3, every register passed on.
pub(crate) fn tail_virtual(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32) -> Result<()> {
    let target = g.u32(g.u32(cpu.r[3] as u32)?.wrapping_add(slot))?;
    game.call(cpu, g, target)
}

/// `sub_828DF4C8(this)`: virtual 0x18 of each object on the list at `+0x24`.
pub(crate) fn each_listed_18(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    broadcast(cpu, g, game, this.wrapping_add(0x24), 0x18, None, 0x60)
}

/// `sub_828DD240(out, list, it)`: erase the node `*it` from the doubly linked `list` (nodes `{next,
/// prev}`): `*it` moves to its successor, the neighbours are joined, the 12-byte node goes back to
/// the allocator at `[[[0x830CFEEC]+4]+0xC1B4] + 0x5F4` (virtual 0xC), the count `+8` drops, and
/// `*out` gets the new `*it`. r3 is `out`.
pub(crate) fn list_erase(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, out: u64, list: u32, it: u32) -> Result<()> {
    let next = g.u32(g.u32(it)?)?;
    g.set_u32(it, next)?;
    let node = g.u32(next.wrapping_add(4))?;
    erase_node(cpu, g, game, list, node, 0x70)?;
    g.set_u32(out as u32, g.u32(it)?)?;
    cpu.r[3] = out;
    Ok(())
}

/// `sub_828DD2D0(list, node)`: join `node`'s neighbours (`{next, prev}`, no null checks), give the
/// 12-byte node back to the allocator at `[[[0x830CFEEC]+4]+0xC1B4] + 0x5F4` (virtual 0xC) and drop
/// the count `+8`; `frame` is the caller's (0x60 here, 0x70 in [`list_erase`]).
pub(crate) fn erase_node(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, list: u32, node: u32, frame: u32) -> Result<()> {
    g.set_u32(g.u32(node.wrapping_add(4))?, g.u32(node)?)?;
    g.set_u32(g.u32(node)?.wrapping_add(4), g.u32(node.wrapping_add(4))?)?;
    let owner = g.u32(g.u32(g.u32(0x830C_FEEC)?.wrapping_add(4))?.wrapping_add(0xC1B4))?;
    let allocator = owner.wrapping_add(0x5F4);
    let target = g.u32(g.u32(allocator)?.wrapping_add(0xC))?;
    call(cpu, g, game, target, frame, &[u64::from(allocator), u64::from(node), 0xC])?;
    let count = list.wrapping_add(8);
    g.set_u32(count, g.u32(count)?.wrapping_sub(1))
}

/// `sub_82494550(this, source)`: inside the bus lock, post (id 0 unless noted) to the modules of
/// the record `[source+0x24]`: `source+4` to `+4`, `+8` to `+8`, `+0xC`, `+0x10` (id 1) and `+0x14`
/// (id 2) to `+0xC`, `this+8` to `+0x10`, and `this+0xC` (a signed word) × 180/32768 to `+0x14`.
pub(crate) fn post_source(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, source: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let mut r3 = 0;
    let from = |k: u32| source.wrapping_add(k);
    for (slot, id, at) in [(4, 0, from(4)), (8, 0, from(8)), (0xC, 0, from(0xC)), (0xC, 1, from(0x10)), (0xC, 2, from(0x14)), (0x10, 0, this.wrapping_add(8))] {
        let value = fp::load_single(g, at)?;
        let module = g.u32(g.u32(source.wrapping_add(0x24))?.wrapping_add(slot))?;
        cpu.f[1] = value;
        r3 = post(cpu, g, game, module, id, value, FRAME)?;
    }
    let value = fp::mul_single(fp::word_to_single(g.u32(this.wrapping_add(0xC))?), fp::load_single(g, 0x822F_88E8)?);
    let module = g.u32(g.u32(source.wrapping_add(0x24))?.wrapping_add(0x14))?;
    cpu.f[1] = value;
    r3 = post(cpu, g, game, module, 0, value, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_82B1DE78(id)`: inside the grain system's lock (the leave goes to the owner read at entry,
/// with r3 as the enter left it), 0 when a node on the list at `[0x83036F54]` (linked through `+0`)
/// carries `id` at `-0x14`, else 1.
pub(crate) fn id_unused(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, id: u64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let owner = g.u32(GRAIN_SYSTEM)?;
    lock_at(cpu, g, game, owner, ENTER, id, FRAME)?;
    let mut node = g.u32(0x8303_6F54)?;
    let mut unused = 1;
    while node != 0 {
        if g.u32(node.wrapping_sub(0x14))? == id as u32 {
            unused = 0;
            break;
        }
        node = g.u32(node)?;
    }
    let r3 = cpu.r[3];
    lock_at(cpu, g, game, owner, LEAVE, r3, FRAME)?;
    cpu.r[3] = unused;
    Ok(())
}

/// Unlink `node` (`{next, prev}`, null ends) from its list, moving the cursor word at `cursor`
/// past it first when it points there.
fn unlink_at(g: &mut Guest, cursor: u32, node: u32) -> Result<()> {
    if node == g.u32(cursor)? {
        g.set_u32(cursor, g.u32(node)?)?;
    }
    let prev = g.u32(node.wrapping_add(4))?;
    if prev != 0 {
        g.set_u32(prev, g.u32(node)?)?;
    }
    let next = g.u32(node)?;
    if next != 0 {
        g.set_u32(next.wrapping_add(4), g.u32(node.wrapping_add(4))?)?;
    }
    Ok(())
}

/// `sub_82B1C150(voice)`: when the voice is live (`+0xC`), unlink its node `[+4]` from its
/// descriptor's (`[+0]`) list (cursor `+0x38`) and its node `[+4]+8` from the global list (cursor
/// `0x83036F4C`), then tear it down (`sub_82B1BF98`). Returns 0.
pub(crate) fn retire_voice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    if g.u32(this.wrapping_add(0xC))? != 0 {
        let node = g.u32(this.wrapping_add(4))?;
        unlink_at(g, g.u32(this)?.wrapping_add(0x38), node)?;
        unlink_at(g, 0x8303_6F4C, g.u32(this.wrapping_add(4))?.wrapping_add(8))?;
        call(cpu, g, game, 0x82B1_BF98, 0x60, &[u64::from(this)])?;
    }
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_82975668(graphs, item)`: queue the 36-byte `item` at slot `[+0xE18]` (from `+8`) and mark
/// its graph (`[item+4]`) state 2, returning 1; with 40 queued already, mark the graph 5, settle it
/// (`sub_82975F40`) and return 0.
pub(crate) fn queue_graph(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, graphs: u32, item: u32) -> Result<()> {
    let count = g.u32(graphs.wrapping_add(0xE18))?;
    if count as i32 >= 40 {
        let graph = g.u32(item.wrapping_add(4))?;
        g.set_u32(graph.wrapping_add(0x4C), 5)?;
        call(cpu, g, game, 0x8297_5F40, 0x60, &[u64::from(graph)])?;
        cpu.r[3] = 0;
        return Ok(());
    }
    let slot = graphs.wrapping_add(count.wrapping_mul(36)).wrapping_add(8);
    for k in 0..9 {
        g.set_u32(slot.wrapping_add(4 * k), g.u32(item.wrapping_add(4 * k))?)?;
    }
    let queued = graphs.wrapping_add(0xE18);
    g.set_u32(queued, g.u32(queued)?.wrapping_add(1))?;
    g.set_u32(g.u32(item.wrapping_add(4))?.wrapping_add(0x4C), 2)?;
    cpu.r[3] = 1;
    Ok(())
}

/// `sub_828E2E08` / `sub_828E2EA0(this, node)`: unlink `node` (`{next, prev}`) from `this`'s
/// list, moving the cursor at `cursor` (`+0xC` / `+8`) past it; when the count `+4` reaches 0, the
/// owner `[0x83083CCC]` (when set) gets virtual 0xC with `(this, 0)`. Returns 0.
pub(crate) fn unlink(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, node: u32, cursor: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    unlink_at(g, this.wrapping_add(cursor), node)?;
    let count = g.u32(this.wrapping_add(4))?.wrapping_sub(1);
    g.set_u32(this.wrapping_add(4), count)?;
    let owner = g.u32(0x8308_3CCC)?;
    if count == 0 && owner != 0 {
        let target = g.u32(g.u32(owner)?.wrapping_add(0xC))?;
        call(cpu, g, game, target, FRAME, &[u64::from(owner), u64::from(this), 0])?;
    }
    cpu.r[3] = 0;
    Ok(())
}

/// `sub_82497A58(kind)`: the name id of a surface pattern (0 "spidercrack" .. 14 "special_2"; the
/// original jumps through a 15-entry table without a bound check, so a larger kind is an error).
pub(crate) fn pattern_id(kind: u32) -> Result<u64> {
    const NAMES: [&[u8]; 15] = [
        b"spidercrack",
        b"square_2_x_2",
        b"square_4_x_4",
        b"square_8_x_8",
        b"square_12_x_12",
        b"square_24_x_24",
        b"irregular_small",
        b"irregular_medium",
        b"irregular_large",
        b"slats",
        b"sidewalk",
        b"brick_tile_random_size",
        b"mini_tile",
        b"special_1",
        b"special_2",
    ];
    match NAMES.get(kind as usize) {
        Some(name) => Ok(skate_audio_formats::hash::name_id(name)),
        None => Err(crate::Error::new(0x8249_7A58, format!("pattern {kind} is past the jump table"))),
    }
}

/// `sub_82B1BF98(voice)`: tear a voice down. Its descriptor `[+0]` and block `[+4]` (lists from
/// `+0x18`): unlink the head node (`sub_828E2E08` on `[+8]`, when byte `+0x25`), each of the
/// `+0x20` (half) 0x1C-byte links (`sub_828E30B8`), the tail node (`sub_828E2EA0`, when byte
/// `+0x26`; its size from its byte `+0x10`) and each of the `+0x22` (half) sized links
/// (`sub_828E2D78`, size from byte `+0x18`); then for the `+0x24` (byte) offsets from `+0x3C`,
/// virtual 0 of the object at `block + offset + 8` and clear it, and for the next `+0x27` offsets
/// `sub_828E2C78` on theirs; count the descriptor's users (`+0x1C`, half) down and free the block
/// (virtual 0xC of `[[0x8307762C]+0x24]`).
pub(crate) fn voice_teardown(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let desc = |g: &Guest| g.u32(this);
    let block = |g: &Guest| g.u32(this.wrapping_add(4));
    let mut at = block(g)?.wrapping_add(0x18);
    if g.u8(desc(g)?.wrapping_add(0x25))? != 0 {
        call(cpu, g, game, 0x828E_2E08, FRAME, &[u64::from(g.u32(this.wrapping_add(8))?), u64::from(at)])?;
        at = at.wrapping_add(0x14);
    }
    let mut k = 0;
    while k < i32::from(g.u16(desc(g)?.wrapping_add(0x20))?) {
        call(cpu, g, game, 0x828E_30B8, FRAME, &[u64::from(at), u64::from(at.wrapping_add(8))])?;
        k += 1;
        at = at.wrapping_add(0x1C);
    }
    let mut link = at;
    if g.u8(desc(g)?.wrapping_add(0x26))? != 0 {
        call(cpu, g, game, 0x828E_2EA0, FRAME, &[u64::from(g.u32(this.wrapping_add(8))?), u64::from(at)])?;
        link = at.wrapping_add((u32::from(g.u8(at.wrapping_add(0x10))?) + 5) << 2);
    }
    let mut k = 0;
    while k < i32::from(g.u16(desc(g)?.wrapping_add(0x22))?) {
        call(cpu, g, game, 0x828E_2D78, FRAME, &[u64::from(link), u64::from(link.wrapping_add(8))])?;
        k += 1;
        link = link.wrapping_add((u32::from(g.u8(link.wrapping_add(0x18))?) + 7) << 2);
    }
    let mut offsets = desc(g)?.wrapping_add(0x3C);
    let mut k = 0;
    while k < i32::from(g.u8(desc(g)?.wrapping_add(0x24))?) {
        let slot = g.u32(offsets)?.wrapping_add(block(g)?).wrapping_add(8);
        offsets = offsets.wrapping_add(4);
        let object = g.u32(slot)?;
        if object != 0 {
            let target = g.u32(g.u32(object)?)?;
            call(cpu, g, game, target, FRAME, &[u64::from(object)])?;
            g.set_u32(slot, 0)?;
        }
        k += 1;
    }
    let mut k = 0;
    while k < i32::from(g.u8(desc(g)?.wrapping_add(0x27))?) {
        let object = g.u32(g.u32(offsets)?.wrapping_add(block(g)?).wrapping_add(8))?;
        offsets = offsets.wrapping_add(4);
        if object != 0 {
            call(cpu, g, game, 0x828E_2C78, FRAME, &[u64::from(object)])?;
        }
        k += 1;
    }
    let users = desc(g)?.wrapping_add(0x1C);
    g.set_u16(users, g.u16(users)?.wrapping_sub(1))?;
    let pool = g.u32(g.u32(GRAIN_SYSTEM)?.wrapping_add(0x24))?;
    let target = g.u32(g.u32(pool)?.wrapping_add(0xC))?;
    call(cpu, g, game, target, FRAME, &[u64::from(pool), u64::from(block(g)?), 0])?;
    Ok(())
}

/// `sub_828EC040(this, owner, layout)`: reset the grain player (`sub_828EBE68`), keep `owner` at
/// `+0x28` and `layout` at `+0x30` with its count `[layout]` at `+0x34`, its single `+4` at `+0x38`,
/// `layout + 8` at `+0x3C` (the `lfsu` moved the pointer on first) and `layout + count` at `+0x40`;
/// then inside the grain system's lock bind
/// the templates 'SnP1', 'Rsp0', 'GaF0', 'Sen0' and 'Gai0' of its shared list (`sub_82481B08`) to
/// `+0x44..+0x54` (0 when absent). The enter gets r3 as the reset left it, the leave the list's.
pub(crate) fn bind_grain_templates(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, owner: u32, layout: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    call(cpu, g, game, 0x828E_BE68, FRAME, &[u64::from(this)])?;
    g.set_u32(this.wrapping_add(0x30), layout)?;
    g.set_u32(this.wrapping_add(0x28), owner)?;
    let count = g.u32(layout)?;
    g.set_u32(this.wrapping_add(0x34), count)?;
    g.set_u32(this.wrapping_add(0x38), g.u32(layout.wrapping_add(4))?)?;
    g.set_u32(this.wrapping_add(0x40), layout.wrapping_add(count))?;
    g.set_u32(this.wrapping_add(0x3C), layout.wrapping_add(8))?;
    let r3 = cpu.r[3];
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, ENTER, r3, FRAME)?;
    let system = g.u32(GRAIN_SYSTEM)?;
    let head = call(cpu, g, game, 0x8248_1B08, FRAME, &[u64::from(system)])?;
    for (k, tag) in [0x536E_5031, 0x5273_7030, 0x4761_4630, SEN0, 0x4761_6930].into_iter().enumerate() {
        g.set_u32(this.wrapping_add(0x44 + 4 * k as u32), template_in(g, head as u32, tag)?)?;
    }
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, LEAVE, head, FRAME)
}

/// `sub_824DF220(this)`: virtuals 0x3C(0..=3) over 32767 to the mixer object's (`[0x830CFDEC]`)
/// `+0x84`, `+0x80`, `+0xA8` and `+0xA4` (signed words to single precision), then its triples
/// (`sub_8248FFF8`); virtual 0x3C(4) over 32767 to its `+0x68`, then its slot levels
/// (`sub_8248DB78`) for slot `+0x1A4`, and for `+0x1A0` when that differs.
pub(crate) fn push_mix_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    const MIXER: u32 = 0x830C_FDEC;
    let ask = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, arg: u64| -> Result<f64> {
        let target = g.u32(g.u32(this)?.wrapping_add(0x3C))?;
        Ok(fp::word_to_single(call(cpu, g, game, target, FRAME, &[u64::from(this), arg])? as u32))
    };
    let unit = fp::load_single(g, 0x822F_8898)?;
    let mut levels = [0.0; 4];
    for (arg, level) in levels.iter_mut().enumerate() {
        *level = ask(cpu, g, game, arg as u64)?;
    }
    let mixer = g.u32(MIXER)?;
    for (at, level) in [(0x84, levels[0]), (0x80, levels[1]), (0xA8, levels[2]), (0xA4, levels[3])] {
        fp::store_single(g, mixer.wrapping_add(at), fp::mul_single(level, unit))?;
    }
    cpu.f[1] = fp::mul_single(levels[1], unit);
    call(cpu, g, game, 0x8248_FFF8, FRAME, &[u64::from(mixer)])?;
    let level = fp::mul_single(ask(cpu, g, game, 4)?, unit);
    let mixer = g.u32(MIXER)?;
    fp::store_single(g, mixer.wrapping_add(0x68), level)?;
    call(cpu, g, game, 0x8248_DB78, FRAME, &[u64::from(mixer), u64::from(g.u32(this.wrapping_add(0x1A4))?)])?;
    let (first, second) = (g.u32(this.wrapping_add(0x1A0))?, g.u32(this.wrapping_add(0x1A4))?);
    if second != first {
        call(cpu, g, game, 0x8248_DB78, FRAME, &[u64::from(g.u32(MIXER)?), u64::from(first)])?;
    }
    Ok(())
}

/// `sub_824D5868(this)`: refresh handles from virtual 0x3C (0-3 to `+0x28..+0x34`, 4 to the root's
/// `+0x468`, 6-8 to `+0x38`, `+0x44`, `+0x48`); `+0x50` 25000 and `+0x54` 0, or, while the root's
/// byte `+0x420` is set with its `+0x1D4` at 0x17 and byte `+0x1DC` set, virtual 0x40(9) and (10).
/// Then the four parameters of `[0x830CFDBC]` (`sub_828DE300`, `…E3E8`, `…E130`, `…E218`): those two
/// as singles, then 100.0 and 1.0, or in that case the shared collection's (`[[[ATTRIB_CACHE]+0x68]]`)
/// fields `0xB0178C76_089D0448` and `0x42481BE2_E5DEA74A`.
pub(crate) fn refresh_mixer(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x90;
    let ask = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, arg: u64| -> Result<u32> {
        let target = g.u32(g.u32(this)?.wrapping_add(slot))?;
        Ok(call(cpu, g, game, target, FRAME, &[u64::from(this), arg])? as u32)
    };
    for (arg, at) in [(0, 0x28), (1, 0x2C), (2, 0x30), (3, 0x34)] {
        let handle = ask(cpu, g, game, 0x3C, arg)?;
        g.set_u32(this.wrapping_add(at), handle)?;
    }
    let handle = ask(cpu, g, game, 0x3C, 4)?;
    g.set_u32(g.u32(leaves::ROOT)?.wrapping_add(0x468), handle)?;
    for (arg, at) in [(6, 0x38), (7, 0x44), (8, 0x48)] {
        let handle = ask(cpu, g, game, 0x3C, arg)?;
        g.set_u32(this.wrapping_add(at), handle)?;
    }
    g.set_u32(this.wrapping_add(0x50), 25000)?;
    g.set_u32(this.wrapping_add(0x54), 0)?;
    let (mut third, mut fourth) = (fp::load_single(g, 0x820E_D57C)?, fp::load_single(g, ONE)?);
    let root = g.u32(leaves::ROOT)?;
    if g.u8(root.wrapping_add(0x420))? != 0 && g.u32(root.wrapping_add(0x1D4))? as i32 == 0x17 && g.u8(root.wrapping_add(0x1DC))? != 0 {
        let handle = ask(cpu, g, game, 0x40, 9)?;
        g.set_u32(this.wrapping_add(0x50), handle)?;
        let handle = ask(cpu, g, game, 0x40, 0xA)?;
        g.set_u32(this.wrapping_add(0x54), handle)?;
        let shared = |g: &Guest| g.u32(g.u32(g.u32(leaves::ATTRIB_CACHE)?.wrapping_add(0x68))?);
        third = fp::load_single(g, field(g, game, shared(g)?, 0xB017_8C76_089D_0448)?)?;
        fourth = fp::load_single(g, field(g, game, shared(g)?, 0x4248_1BE2_E5DE_A74A)?)?;
    }
    for (target, at) in [(0x828D_E300, 0x50), (0x828D_E3E8, 0x54)] {
        cpu.f[1] = fp::word_to_single(g.u32(this.wrapping_add(at))?);
        call(cpu, g, game, target, FRAME, &[u64::from(g.u32(LOCK_OWNER)?)])?;
    }
    for (target, value) in [(0x828D_E130, third), (0x828D_E218, fourth)] {
        cpu.f[1] = value;
        call(cpu, g, game, target, FRAME, &[u64::from(g.u32(LOCK_OWNER)?)])?;
    }
    Ok(())
}

/// `sub_824D5160(this, dt)`: the sound's (`+0xC`, [`tell`]) world switches, each frame (0x7FFF or 0
/// unless noted; levels clamped to 0..=0x7FFF):
/// - 0: the world's owner chain (`sub_8279E180` on `[0x83083C38]`) answers a set byte;
/// - 1-3: the options' (`[0x8306707C]`) `+0x88`, `+0x80`, `+0x84` × 32767, truncated; the raw words
///   also go to `+0x1C`, `+0x20`, `+0x24`;
/// - 4, 5: the world level (`[world]+0x2F070`, 1.0 without a world; below 1.0 and with the root's
///   byte `+0x35B` it is scaled by the shared collection's (`[[[ATTRIB_CACHE]+0x44]]`) field
///   `0xA12258EB_71B6937A`) × 32767 kept within 100..=32767, and its excess over 1.0 × 8191.75
///   kept within 0..=32767 (0 when not above 1.0);
/// - 11: the level is below 1.0; 12: the root's `+0x4AC` is 2;
/// - 6: while the countdown `+0x40` is not negative it is up and runs down by `dt`; else up when the
///   owner chain answers set and the level is 0.0. Entering mode 2 (byte `+0x3C` tracks it) restarts
///   the countdown at 0.8, leaving it at 0.5;
/// - 7, 8: `[[0x830CFDE4]+0x470]` is 5, 6;
/// - 10, 9: a player slot (`[[0x830CFDDC]+8]`, bytes `+0x426+i` set and `+0x470+i` clear) has its
///   word `+0x428+4i` at 1, 0;
/// - 13: the root's byte `+0x880`.
pub(crate) fn world_switches(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0xE0;
    const WORLD: u32 = 0x8308_3C38;
    let flag = |on: bool| if on { 0x7FFF } else { 0 };
    let clamp = |word: u32| u64::from((word as i32).clamp(0, 0x7FFF) as u32);
    let owner_busy = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game| -> Result<bool> {
        let world = g.u32(WORLD)?;
        Ok(world != 0 && call(cpu, g, game, 0x8279_E180, FRAME, &[u64::from(world)])? as u8 != 0)
    };
    let busy = owner_busy(cpu, g, game)?;
    tell(cpu, g, game, this, 0, flag(busy), FRAME)?;
    let (full, one, zero) = (fp::load_single(g, 0x8217_47FC)?, fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    let options = g.u32(0x8306_707C)?;
    for (id, at, keep) in [(1, 0x88, 0x1C), (2, 0x80, 0x20), (3, 0x84, 0x24)] {
        let word = fp::fctiwz_low_word(fp::mul_single(fp::load_single(g, options.wrapping_add(at))?, full));
        g.set_u32(this.wrapping_add(keep), word)?;
        tell(cpu, g, game, this, id, clamp(word), FRAME)?;
    }
    let mut level = one;
    let world = g.u32(WORLD)?;
    if world != 0 {
        let shaded = g.u8(g.u32(leaves::ROOT)?.wrapping_add(0x35B))? != 0;
        level = fp::load_single(g, world.wrapping_add(0x2_F070))?;
        if shaded && level < one {
            let shared = g.u32(g.u32(g.u32(leaves::ATTRIB_CACHE)?.wrapping_add(0x44))?)?;
            level = fp::mul_single(level, fp::load_single(g, field(g, game, shared, 0xA122_58EB_71B6_937A)?)?);
        }
    }
    let hundred = fp::load_single(g, 0x820E_D57C)?;
    let scaled = fp::mul_single(level, full);
    let floored = fp::fsel(fp::sub_single(hundred, scaled), hundred, scaled);
    let low = fp::fctiwz_low_word(fp::fsel(fp::sub_single(full, floored), floored, full));
    let mut high = 0;
    if level > one {
        let over = fp::mul_single(fp::sub_single(level, one), fp::load_single(g, 0x822F_9410)?);
        let floored = fp::fsel(fp::neg_double(over), zero, over);
        high = fp::fctiwz_low_word(fp::fsel(fp::sub_single(full, floored), floored, full));
    }
    tell(cpu, g, game, this, 4, clamp(low), FRAME)?;
    tell(cpu, g, game, this, 5, clamp(high), FRAME)?;
    tell(cpu, g, game, this, 0xB, flag(level < one), FRAME)?;
    let racing = g.u32(g.u32(leaves::ROOT)?.wrapping_add(0x4AC))? == 2;
    tell(cpu, g, game, this, 0xC, flag(racing), FRAME)?;
    let (latch, countdown) = (this.wrapping_add(0x3C), this.wrapping_add(0x40));
    let was = g.u8(latch)? != 0;
    if racing != was {
        let restart = if racing { 0x8208_824C } else { 0x8209_975C };
        fp::store_single(g, countdown, fp::load_single(g, restart)?)?;
    }
    let left = fp::load_single(g, countdown)?;
    g.set_u8(latch, u8::from(racing))?;
    if !(left < zero) {
        tell(cpu, g, game, this, 6, 0x7FFF, FRAME)?;
        fp::store_single(g, countdown, fp::sub_single(fp::load_single(g, countdown)?, dt))?;
    } else {
        let on = owner_busy(cpu, g, game)? && level == zero;
        tell(cpu, g, game, this, 6, flag(on), FRAME)?;
    }
    let state = g.u32(g.u32(0x830C_FDE4)?.wrapping_add(0x470))? as i32;
    tell(cpu, g, game, this, 7, flag(state == 5), FRAME)?;
    tell(cpu, g, game, this, 8, flag(state == 6), FRAME)?;
    for (id, wanted) in [(0xA, 1), (9, 0)] {
        let slots = g.u32(g.u32(0x830C_FDDC)?.wrapping_add(8))?;
        let mut found = false;
        for i in 0..2u32 {
            if slots != 0
                && g.u8(slots.wrapping_add(i + 0x426))? != 0
                && g.u8(slots.wrapping_add(i + 0x470))? == 0
                && g.u32(slots.wrapping_add(0x428 + 4 * i))? as i32 == wanted
            {
                found = true;
                break;
            }
        }
        tell(cpu, g, game, this, id, flag(found), FRAME)?;
    }
    let on = g.u8(g.u32(leaves::ROOT)?.wrapping_add(0x880))? != 0;
    tell(cpu, g, game, this, 0xD, flag(on), FRAME)
}

/// `sub_824C1698(this, axis)`: the wheels' seam clicks. The surface pattern (owner `[+0x20]`'s
/// `+0x27C`, or `+0x288` while it is off the ground (bytes `+0x154`/`+0x153`) without `+0x1D0`)
/// picks the seam collection (class `0x7242F328_31ED3332`, key the pattern's name id
/// (`sub_82497A58`) or 0) bound at `+0x24`; its kind (`0xCA81764B_F5A85E34`) 0, or no pattern,
/// clears the four handles' `+0x38`. Otherwise the tick `+0x84` counts up (past 0x7FFF it and the
/// four stamps `+0x88..+0x94` restart). Kind 1: each wheel pair (0-1, then 2-3 only on the ground)
/// whose cell changed ([`wheel_cell`], `sub_824C1CA0`) clicks the first changed wheel through
/// `sub_824C1DF8` (flag: not both) once its stamp is older than the collection's interval
/// (`sub_824C1090`). Kind 2 (on the ground, `axis` 0, owner byte `+0x14C` clear): the distance
/// `+0x68` grows by the owner's `+0xD0` × 100 × the world level (`[world]+0x2F070`, at most 2.0) ×
/// `[[+0x10]+0x3C]`, the gap `+0x6C` shrinks by it while at most 50; past the collection's
/// spacing (`0xA3BC1976_039FA00A`) wheels 0 and 1 click and both restart (0.0, 50.0); a gap at or
/// below 0 clicks wheels 2 and 3 and becomes 999.0.
pub(crate) fn seam_clicks(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, axis: u32) -> Result<()> {
    const FRAME: u32 = 0xB0;
    let at = |k: u32| this.wrapping_add(k);
    let airborne = |g: &Guest, owner: u32| -> Result<bool> { Ok(g.u8(owner.wrapping_add(0x154))? != 0 || g.u8(owner.wrapping_add(0x153))? != 0) };
    let clear = |g: &mut Guest| -> Result<()> {
        for k in 0..4 {
            g.set_u32(g.u32(at(0x34 + 4 * k))?.wrapping_add(0x38), 0)?;
        }
        Ok(())
    };
    let owner = g.u32(at(0x20))?;
    let mut pattern = g.u32(owner.wrapping_add(0x27C))?;
    if airborne(g, owner)? && g.u8(owner.wrapping_add(0x1D0))? == 0 {
        pattern = g.u32(owner.wrapping_add(0x288))?;
    }
    if pattern == 0 {
        return clear(g);
    }
    let key = if pattern.wrapping_sub(1) <= 14 { call(cpu, g, game, 0x8249_7A58, FRAME, &[u64::from(pattern.wrapping_sub(1))])? } else { 0 };
    let collection = call(cpu, g, game, 0x82B6_9B08, FRAME, &[0x7242_F328_31ED_3332, key])?;
    call(cpu, g, game, 0x82B6_D218, FRAME, &[u64::from(at(0x24)), collection])?;
    let kind = g.u32(field(g, game, g.u32(at(0x24))?, 0xCA81_764B_F5A8_5E34)?)? as i32;
    if kind == 0 {
        return clear(g);
    }
    let tick = g.u32(at(0x84))?.wrapping_add(1);
    g.set_u32(at(0x84), tick)?;
    if tick as i32 > 0x7FFF {
        for k in [0x84, 0x88, 0x8C, 0x90, 0x94] {
            g.set_u32(at(k), 0)?;
        }
    }
    let cell = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, wheel: u64| -> Result<bool> {
        Ok(call(cpu, g, game, 0x824C_1CA0, FRAME, &[u64::from(this), wheel, u64::from(axis)])? as u8 != 0)
    };
    // Click `wheel` once `now - [since]` passes the interval; the stamp goes to `stamp`.
    let click = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, wheel: u64, alone: bool, since: u32, stamp: u32| -> Result<()> {
        let interval = call(cpu, g, game, 0x824C_1090, FRAME, &[u64::from(at(0x24))])? as u32;
        let elapsed = g.u32(at(0x84))?.wrapping_sub(g.u32(at(since))?) as i32;
        if elapsed > g.u32(interval)? as i32 {
            call(cpu, g, game, 0x824C_1DF8, FRAME, &[u64::from(this), wheel, u64::from(alone), 0])?;
            g.set_u32(at(stamp), g.u32(at(0x84))?)?;
        }
        Ok(())
    };
    match kind {
        1 => {
            let (front, back) = (cell(cpu, g, game, 0)?, cell(cpu, g, game, 1)?);
            let (mut third, mut fourth) = (false, false);
            if !airborne(g, g.u32(at(0x20))?)? {
                third = cell(cpu, g, game, 2)?;
                fourth = cell(cpu, g, game, 3)?;
            }
            if front {
                click(cpu, g, game, 0, !(front && back), 0x8C, 0x88)?;
            } else if back {
                click(cpu, g, game, 1, true, 0x88, 0x8C)?;
            }
            if third {
                click(cpu, g, game, 2, !(third && fourth), 0x94, 0x90)?;
            } else if fourth {
                click(cpu, g, game, 3, true, 0x90, 0x94)?;
            }
        }
        2 => {
            let owner = g.u32(at(0x20))?;
            if g.u8(owner.wrapping_add(0x14C))? != 0 || axis != 0 {
                return Ok(());
            }
            let speed = fp::mul_single(fp::load_single(g, owner.wrapping_add(0xD0))?, fp::load_single(g, 0x820E_D57C)?);
            let scale = fp::load_single(g, g.u32(at(0x10))?.wrapping_add(0x3C))?;
            let cap = fp::load_single(g, 0x8206_0C50)?;
            let mut level = fp::load_single(g, g.u32(0x8308_3C38)?.wrapping_add(0x2_F070))?;
            if level > cap {
                level = cap;
            }
            let step = fp::mul_single(fp::mul_single(level, speed), scale);
            let (distance, gap, fifty) = (fp::load_single(g, at(0x68))?, fp::load_single(g, at(0x6C))?, fp::load_single(g, 0x8220_E13C)?);
            fp::store_single(g, at(0x68), fp::add_single(distance, step))?;
            if !(gap > fifty) {
                fp::store_single(g, at(0x6C), fp::sub_single(gap, step))?;
            }
            let spacing = fp::load_single(g, field(g, game, g.u32(at(0x24))?, 0xA3BC_1976_039F_A00A)?)?;
            let zero = fp::load_single(g, ZERO)?;
            if fp::load_single(g, at(0x68))? > spacing {
                for wheel in [0, 1] {
                    call(cpu, g, game, 0x824C_1DF8, FRAME, &[u64::from(this), wheel, 0, 0])?;
                }
                fp::store_single(g, at(0x68), zero)?;
                fp::store_single(g, at(0x6C), fifty)?;
            }
            if !(fp::load_single(g, at(0x6C))? > zero) {
                for wheel in [2, 3] {
                    call(cpu, g, game, 0x824C_1DF8, FRAME, &[u64::from(this), wheel, 0, 0])?;
                }
                fp::store_single(g, at(0x6C), fp::load_single(g, 0x8232_4510)?)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------- Win32-style kernel wrappers
// The kernel imports they call (thunks at 0x82F9xxxx) are served by the host's import hooks.

/// `sub_82EE7880(handle, ms, alertable)`: WaitForSingleObjectEx. The timeout (`sub_82EEEA98` into
/// the original's frame at `sp - 0x80 + 0x50`, null for INFINITE) goes to the wait import
/// (`0x82F9D134`, user mode); a failure status sets the thread's last error (`sub_82EE6260`) and
/// answers -1; an alertable wait woken by an alert (0x101) waits again. Returns the status.
pub(crate) fn wait_object(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u64, ms: u64, alertable: u64) -> Result<()> {
    const FRAME: u32 = 0x80;
    let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50);
    let timeout = call(cpu, g, game, 0x82EE_EA98, FRAME, &[u64::from(local), ms])?;
    loop {
        let status = call(cpu, g, game, 0x82F9_D134, FRAME, &[handle, 1, alertable & 0xFF, timeout])?;
        if (status as i32) < 0 {
            call(cpu, g, game, 0x82EE_6260, FRAME, &[status])?;
            cpu.r[3] = u64::MAX;
            return Ok(());
        }
        if alertable as i32 == 0 || status as i32 != 0x101 {
            return Ok(());
        }
    }
}

/// `sub_82EE6260(status)`: SetLastError from an NT status: the DOS code (import `0x82F9D184`) goes
/// to the thread's `[[r13+0x100]+0x160]` unless `[r13+0x150]` is set. r3 is left as the code.
pub(crate) fn set_last_error(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, status: u64) -> Result<()> {
    let code = call(cpu, g, game, 0x82F9_D184, 0x60, &[status])?;
    let thread = cpu.r[13] as u32;
    if g.u32(thread.wrapping_add(0x150))? == 0 {
        g.set_u32(g.u32(thread.wrapping_add(0x100))?.wrapping_add(0x160), code as u32)?;
    }
    Ok(())
}

/// `sub_82EDFF50(handle)`: ReleaseMutex: the release import (`0x82F9D164`, no previous count);
/// 1 on success, else the last error is set (`sub_82EE6260`) and 0.
pub(crate) fn release_mutex(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, handle: u64) -> Result<()> {
    let status = call(cpu, g, game, 0x82F9_D164, 0x60, &[handle, 0])?;
    let released = (status as i32) >= 0;
    if !released {
        call(cpu, g, game, 0x82EE_6260, 0x60, &[status])?;
    }
    cpu.r[3] = u64::from(released);
    Ok(())
}

/// `sub_82494A68(this)`: build the footstep graph (`sub_82494188`) for each of the four 0x28-byte
/// voices from `+0x18` that has none yet (`+0x20`).
pub(crate) fn build_footsteps(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    for voice in [0x18, 0x40, 0x68, 0x90] {
        let voice = this.wrapping_add(voice);
        if g.u32(voice.wrapping_add(0x20))? == 0 {
            call(cpu, g, game, 0x8249_4188, 0x60, &[u64::from(voice)])?;
        }
    }
    Ok(())
}

/// `sub_82975F40(this)`: settle the graph state `+0x4C`: 0 and 1 become 4; 2 forgets this in
/// `[0x83084348]` (`sub_82975498`) and becomes 4; 3 also releases the graph (`sub_82975E70`) first;
/// 5 releases it when there is one (`+4`) and stays; 4 and anything above 5 are left.
pub(crate) fn settle_graph(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x60;
    let state = this.wrapping_add(0x4C);
    match g.u32(state)? {
        0 | 1 => {}
        value @ (2 | 3) => {
            let graphs = g.u32(0x8308_4348)?;
            call(cpu, g, game, 0x8297_5498, FRAME, &[u64::from(graphs), u64::from(this)])?;
            if value == 3 {
                call(cpu, g, game, 0x8297_5E70, FRAME, &[u64::from(this)])?;
            }
        }
        5 => {
            if g.u32(this.wrapping_add(4))? != 0 {
                call(cpu, g, game, 0x8297_5E70, FRAME, &[u64::from(this)])?;
            }
            return Ok(());
        }
        _ => return Ok(()),
    }
    g.set_u32(state, 4)
}

/// `sub_82B69B68(text)`: the name id ([`skate_audio_formats::hash::name_id`], `sub_82B73AC0`) of
/// `text` lowercased (ASCII, `sub_82F4DE08`), 0 for an empty string. The original lowercases into a
/// frame buffer first; nothing reads that buffer back.
pub(crate) fn lower_name_id(g: &Guest, text: u32) -> Result<u64> {
    let mut name = Vec::new();
    loop {
        let c = g.u8(text.wrapping_add(name.len() as u32))?;
        if c == 0 {
            break;
        }
        name.push(c.to_ascii_lowercase());
    }
    Ok(if name.is_empty() { 0 } else { skate_audio_formats::hash::name_id(&name) })
}

/// `sub_828EBD88(this)`: construct a grain voice set: singles `+0` 1.0, `+4` 1.0, `+0xC` 0.0,
/// `+0x10` 0.01, `+0x14` 0.5, `+0x18` 0.01, `+0x1C` 4.0, `+0x20` 0.05; `+8` 0; byte `+0x2C` 0; the two
/// players at `+0x58` and `+0x74` zeroed and released (`sub_828EBCB0`); `+0x94`/`+0xA4` 0, `+0xA0`
/// "Unknown", byte `+0xA8` 3, and 16 entries from `+0xAC` of -1.0, -1.0, half 0. Returns `this`.
pub(crate) fn construct_grain_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u64) -> Result<()> {
    let at = |k: u32| (this as u32).wrapping_add(k);
    for (k, constant) in [(0, ONE), (4, ONE)] {
        g.set_u32(at(k), g.u32(constant)?)?;
    }
    g.set_u32(at(8), 0)?;
    for (k, constant) in [(0xC, ZERO), (0x10, 0x820D_71E8), (0x14, 0x8209_975C), (0x18, 0x820D_71E8), (0x1C, 0x8225_7308), (0x20, 0x8216_5A00)] {
        g.set_u32(at(k), g.u32(constant)?)?;
    }
    g.set_u8(at(0x2C), 0)?;
    for player in [0x58, 0x74] {
        g.set_u32(at(player), 0)?;
        g.set_u32(at(player + 4), 0)?;
        call(cpu, g, game, 0x828E_BCB0, 0x80, &[u64::from(at(player))])?;
    }
    g.set_u32(at(0x94), 0)?;
    g.set_u32(at(0xA4), 0)?;
    g.set_u8(at(0xA8), 3)?;
    g.set_u32(at(0xA0), 0x820E_D908)?;
    let minus_one = g.u32(sfx::MINUS_ONE)?;
    for k in 0..16 {
        let entry = at(0xAC + 0xC * k);
        g.set_u32(entry, minus_one)?;
        g.set_u32(entry + 4, minus_one)?;
        g.set_u16(entry + 8, 0)?;
    }
    cpu.r[3] = this;
    Ok(())
}

/// `sub_824AABD0(check)`: 1 unless (when the byte `check` is set) the world's owner chain
/// (`sub_8279E180` on `[0x83083C38]`) answers a set byte, or `[[0x830CFDBC]+0x68]` or
/// `[[0x830CFDC4]+0x3E5]` is set; then 0.
pub(crate) fn may_start(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, check: u64) -> Result<()> {
    let blocked = (check as u8 != 0 && call(cpu, g, game, 0x8279_E180, 0x60, &[u64::from(g.u32(0x8308_3C38)?)])? as u8 != 0)
        || g.u8(g.u32(LOCK_OWNER)?.wrapping_add(0x68))? != 0
        || g.u8(g.u32(leaves::ROOT)?.wrapping_add(0x3E5))? != 0;
    cpu.r[3] = u64::from(!blocked);
    Ok(())
}

/// `sub_828EBF90(this)`: while the byte `+0x2C` is set: release both players (`+0x58`, `+0x74`,
/// `sub_828EBCB0`), then inside the grain system's lock (enter with r3 as the last release left
/// it) detach the instance `+0x94` (`sub_82B489D0`; the leave goes to the owner read before it) and
/// clear the byte.
pub(crate) fn shut_grain_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    if g.u8(this.wrapping_add(0x2C))? == 0 {
        return Ok(());
    }
    for player in [0x58, 0x74] {
        call(cpu, g, game, 0x828E_BCB0, FRAME, &[u64::from(this.wrapping_add(player))])?;
    }
    let r3 = cpu.r[3];
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, ENTER, r3, FRAME)?;
    let owner = g.u32(GRAIN_SYSTEM)?;
    let r3 = call(cpu, g, game, 0x82B4_89D0, FRAME, &[u64::from(owner), u64::from(this.wrapping_add(0x94))])?;
    lock_at(cpu, g, game, owner, LEAVE, r3, FRAME)?;
    g.set_u8(this.wrapping_add(0x2C), 0)
}

/// `sub_828EBCB0(this)`: inside the grain system's lock, clear `+0` and release the module at `+4`
/// (`{RELEASE, module}` on its system's (`[module+0x10]`) ring), then `+4` 0, `+0x14` 1 and the
/// singles `+8`, `+0xC`, `+0x10` 0.0. The leave gets r3 as the enter left it.
pub(crate) fn release_grain_player(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, ENTER, u64::from(this), FRAME)?;
    let module = g.u32(this.wrapping_add(4))?;
    g.set_u32(this, 0)?;
    if module != 0 {
        release(g, module)?;
    }
    g.set_u32(this.wrapping_add(4), 0)?;
    g.set_u32(this.wrapping_add(0x14), 1)?;
    let zero = fp::load_single(g, ZERO)?;
    for k in [8, 0xC, 0x10] {
        fp::store_single(g, this.wrapping_add(k), zero)?;
    }
    let r3 = cpu.r[3];
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, LEAVE, r3, FRAME)
}

/// `sub_824CE488(this)`: while `+0x44` is set and any of `+0x54`, `+0x58` and `+0x5C` is, inside
/// the bus lock, post to the modules of the record `[+0x40]` ([`post`]): virtual 0x34(0) × 360/65535
/// as id 0 to `+0x14`; while `[[+0x10]+0x48]` is set, seven fields of the shared collection
/// (`[[[ATTRIB_CACHE]+0x50]]`) blended by `[[+0x20]+0xDC]` (at most 1.0) and `[[+0x20]+0x2A8]` as
/// ids 0-2 to `+4` and 0-1 to `+8`, and virtual 0x3C(4)/32767 as id 0 to `+0xC`; then virtual
/// 0x3C(3)/32767 as id 0 to `+0x10`. Virtual results are signed words taken to single precision.
pub(crate) fn post_deck_params(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    if g.u32(this.wrapping_add(0x44))? == 0 {
        return Ok(());
    }
    let mut any = false;
    for k in [0x54, 0x58, 0x5C] {
        any |= g.u32(this.wrapping_add(k))? != 0;
    }
    if !any {
        return Ok(());
    }
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let (degrees, unit) = (fp::load_single(g, 0x822F_8C64)?, fp::load_single(g, 0x822F_8898)?);
    let ask = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, arg: u64| -> Result<f64> {
        let target = g.u32(g.u32(this)?.wrapping_add(slot))?;
        Ok(fp::word_to_single(call(cpu, g, game, target, FRAME, &[u64::from(this), arg])? as u32))
    };
    let module = |g: &Guest, slot: u32| g.u32(g.u32(this.wrapping_add(0x40))?.wrapping_add(slot));
    let value = fp::mul_single(ask(cpu, g, game, 0x34, 0)?, degrees);
    cpu.f[1] = value;
    let mut r3 = post(cpu, g, game, module(g, 0x14)?, 0, value, FRAME)?;
    if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x48))? != 0 {
        let [k1, k2, k3, k4, k5, k6, k7] = {
            let shared = |key: u64| field(g, game, g.u32(g.u32(g.u32(leaves::ATTRIB_CACHE)?.wrapping_add(0x50))?)?, key);
            [
                shared(0xCB85_086F_A8B9_31A1)?,
                shared(0x5DDF_8C07_AC1D_35C4)?,
                shared(0x3EC2_F171_6EF2_0A56)?,
                shared(0xCF8F_01B5_7376_5924)?,
                shared(0xE775_9E1A_6909_00F2)?,
                shared(0x28F5_7A87_418A_5CF3)?,
                shared(0x23B4_1479_F58E_FF7F)?,
            ]
        };
        let word = |g: &Guest, at: u32| -> Result<f64> { Ok(fp::word_to_single(g.u32(at)?)) };
        let (scale, offset, low, high) = (word(g, k1)?, word(g, k2)?, fp::load_single(g, k6)?, fp::load_single(g, k7)?);
        let body = g.u32(this.wrapping_add(0x20))?;
        let mut blend = fp::load_single(g, body.wrapping_add(0xDC))?;
        let one = fp::load_single(g, ONE)?;
        if blend > one {
            blend = one;
        }
        let lean = fp::load_single(g, body.wrapping_add(0x2A8))?;
        let base = fp::mul_single(blend, offset);
        let first = fp::fmadd_single(fp::fmsub_single(blend, scale, base), lean, base);
        let tilt = fp::fmadd_single(fp::sub_single(low, high), lean, high);
        let weight = fp::mul_single(blend, word(g, k5)?);
        let (id1, id2) = (fp::load_single(g, k3)?, fp::load_single(g, k4)?);
        cpu.f[1] = first;
        r3 = post(cpu, g, game, module(g, 4)?, 0, first, FRAME)?;
        r3 = post(cpu, g, game, module(g, 4)?, 1, id1, FRAME)?;
        r3 = post(cpu, g, game, module(g, 4)?, 2, id2, FRAME)?;
        let level = fp::mul_single(ask(cpu, g, game, 0x3C, 4)?, unit);
        r3 = post(cpu, g, game, module(g, 8)?, 0, weight, FRAME)?;
        r3 = post(cpu, g, game, module(g, 8)?, 1, tilt, FRAME)?;
        r3 = post(cpu, g, game, module(g, 0xC)?, 0, level, FRAME)?;
    }
    let value = fp::mul_single(ask(cpu, g, game, 0x3C, 3)?, unit);
    cpu.f[1] = value;
    r3 = post(cpu, g, game, module(g, 0x10)?, 0, value, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_824CBAC0(this, dt)`: the wheel-speed level. The rate of `+0x764 − +0x768` (signed words,
/// absolute) per `dt`, capped by the collection's maximum (`0x780F5C81_6E00BDFC`; class
/// `0xC1831BDB_6CB1B1EA`, key `0x1C20B475_CE218459`, its reference in the original's frame at
/// `sp - 0xA0 + 0x60`), moves from `+0x76C` by at most its step (`0x68756CFE_B1FF3428`) × `dt` and
/// stays there; the sound (`+0xC`) gets it over the maximum × 32767 as id 5, truncated and clamped
/// to 0..=0x7FFF ([`tell`]).
pub(crate) fn wheel_speed_level(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0xA0;
    const MAXIMUM: u64 = 0x780F_5C81_6E00_BDFC;
    let local = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x60);
    let collection = leaves::collection_of(g, game, 0xC183_1BDB_6CB1_B1EA, 0x1C20_B475_CE21_8459)?;
    leaves::instance_ref(g, local, collection)?;
    let collection = g.u32(local)?;
    let spread = g.u32(this.wrapping_add(0x764))?.wrapping_sub(g.u32(this.wrapping_add(0x768))?) as i32;
    let mut level = fp::div_single(fp::word_to_single(spread.wrapping_abs() as u32), dt);
    if level > fp::load_single(g, field(g, game, collection, MAXIMUM)?)? {
        level = fp::load_single(g, leaves::field_or_zero(g, game, local, MAXIMUM, 0)?)?;
    }
    let step = fp::mul_single(fp::load_single(g, field(g, game, collection, 0x6875_6CFE_B1FF_3428)?)?, dt);
    let old = fp::load_single(g, this.wrapping_add(0x76C))?;
    if level > old {
        if fp::sub_single(level, old) > step {
            level = fp::add_single(old, step);
        }
    } else if level < old && fp::sub_single(old, level) > step {
        level = fp::sub_single(old, step);
    }
    fp::store_single(g, this.wrapping_add(0x76C), level)?;
    let maximum = fp::load_single(g, field(g, game, collection, MAXIMUM)?)?;
    let scaled = fp::mul_single(fp::div_single(level, maximum), fp::load_single(g, 0x8217_47FC)?);
    let value = (fp::fctiwz_low_word(scaled) as i32).clamp(0, 0x7FFF);
    tell(cpu, g, game, this, 5, value as u64, FRAME)
}

/// `sub_824F9FC8(this, dt)`: virtual 0x1C when `+0x44` is set (not -1) and at least the counter at
/// `[[0x83083C38]+0x2F07C]` (signed); then `sub_828DF568` ([`advance_both`]); then the countdown
/// at `+0x94`, while above zero, runs down by `dt` (single precision).
pub(crate) fn advance_counted(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x70;
    let index = g.u32(this.wrapping_add(0x44))?;
    if index != u32::MAX && index as i32 >= g.u32(g.u32(0x8308_3C38)?.wrapping_add(0x2_F07C))? as i32 {
        let target = g.u32(g.u32(this)?.wrapping_add(0x1C))?;
        call(cpu, g, game, target, FRAME, &[u64::from(this)])?;
    }
    cpu.f[1] = dt;
    call(cpu, g, game, 0x828D_F568, FRAME, &[u64::from(this)])?;
    let left = fp::load_single(g, this.wrapping_add(0x94))?;
    if left > fp::load_single(g, ZERO)? {
        fp::store_single(g, this.wrapping_add(0x94), fp::sub_single(left, dt))?;
    }
    Ok(())
}

/// `sub_824D07B8`'s handles: (virtual, argument, field).
pub(crate) const HANDLES_824D07B8: [(u32, u64, u32); 6] = [(0x34, 0, 0x20), (0x38, 1, 0x24), (0x3C, 2, 0x1C), (0x40, 4, 0x28), (0x40, 3, 0x2C), (0x3C, 5, 0x30)];
/// `sub_824D17F0`'s.
pub(crate) const HANDLES_824D17F0: [(u32, u64, u32); 28] = [
    (0x3C, 0, 0x1C), (0x3C, 1, 0x20), (0x3C, 2, 0x24), (0x3C, 3, 0x28), (0x3C, 0x19, 0x2C), (0x3C, 4, 0x30), (0x3C, 5, 0x34),
    (0x3C, 0x12, 0x38), (0x3C, 0x15, 0x3C), (0x40, 6, 0x64), (0x40, 7, 0x68), (0x40, 8, 0x6C), (0x40, 9, 0x70), (0x40, 0x1A, 0x74),
    (0x40, 0xA, 0x78), (0x40, 0xB, 0x7C), (0x40, 0x13, 0x80), (0x40, 0x16, 0x84), (0x3C, 0xC, 0x40), (0x3C, 0xD, 0x44), (0x3C, 0xE, 0x48),
    (0x3C, 0xF, 0x4C), (0x3C, 0x1B, 0x50), (0x3C, 0x10, 0x54), (0x3C, 0x11, 0x58), (0x3C, 0x14, 0x5C), (0x3C, 0x17, 0x60), (0x40, 0x18, 0xA8),
];

/// `sub_824E1680`'s.
pub(crate) const HANDLES_824E1680: [(u32, u64, u32); 16] = [
    (0x3C, 0, 0x1C), (0x38, 0xC, 0x58), (0x3C, 1, 0x40), (0x3C, 2, 0x20), (0x3C, 3, 0x24), (0x3C, 4, 0x28), (0x3C, 5, 0x2C), (0x3C, 6, 0x30),
    (0x3C, 7, 0x34), (0x3C, 8, 0x38), (0x3C, 9, 0x3C), (0x3C, 0xD, 0x44), (0x3C, 0xE, 0x48), (0x3C, 0xF, 0x4C), (0x3C, 0xA, 0x50), (0x3C, 0xB, 0x54),
];

/// `sub_824D07B8(this)` / `sub_824D17F0(this)` / `sub_824E1680(this)`: refresh handles from
/// virtuals of `this`, in table order: each result goes to its field.
pub(crate) fn refresh_handles(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, table: &[(u32, u64, u32)]) -> Result<()> {
    for &(slot, arg, at) in table {
        let target = g.u32(g.u32(this)?.wrapping_add(slot))?;
        let r3 = call(cpu, g, game, target, 0x60, &[u64::from(this), arg])?;
        g.set_u32(this.wrapping_add(at), r3 as u32)?;
    }
    Ok(())
}

/// Virtual 8 (`(id, value)`) of the sound at `this+0xC`, when there is one.
pub(crate) fn tell(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, id: u64, value: u64, frame: u32) -> Result<()> {
    let sound = g.u32(this.wrapping_add(0xC))?;
    if sound != 0 {
        let target = g.u32(g.u32(sound)?.wrapping_add(8))?;
        call(cpu, g, game, target, frame, &[u64::from(sound), id, value])?;
    }
    Ok(())
}

/// `vperm128 v,v,v` of the block at `src` by the control at `0x822FB8B0`, stored to `dst`: byte
/// `i` is byte `control[i] & 15` (a vector permuted with itself).
fn permute_into(g: &mut Guest, dst: u32, src: u32) -> Result<()> {
    const CONTROL: u32 = 0x822F_B8B0;
    let mut out = [0u8; 16];
    for (i, byte) in (0u32..).zip(out.iter_mut()) {
        *byte = g.u8((src & !15).wrapping_add(u32::from(g.u8(CONTROL + i)? & 15)))?;
    }
    g.set_span(dst & !15, &out)
}

/// The 3DObjPos angle blocks `sub_824AE6E0` measures.
const NEAR_BLOCK: u32 = 0x8309_A6D0;
const FAR_BLOCK: u32 = 0x8309_A650;

/// `sub_824AE6E0(this)`: place the emitter for its sound ([`tell`]). Without a position (`+0x20`)
/// ids 3, 1, 2 and 0 get 0, -1.0, 0 and -1.0. With one, the 3DObjPos scratch gets the position at
/// `+0x10` and the facing (`+0x1C`, when set) at `+0`, both through [`permute_into`]; then id 3
/// gets the angle of the block at `0x8309A6D0` ([`sfx::emitter_angle`], kept at `0x8308291C`), 1
/// the distance from `+0x40`, 2 the angle of the block at `0x8309A650` (kept at `0x83082920`), 0
/// the distance from `+0x50`, and 10 the facing turn ([`sfx::facing_turn`]) when there is a
/// facing, else 5, 6 and 10 get 0. The original copies each block into its frame first (the
/// helpers only read it) and loads the position once, before id 1.
pub(crate) fn place_emitter(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x100;
    let position = g.u32(this.wrapping_add(0x20))?;
    if position == 0 {
        let minus_one = u64::from(g.u32(sfx::MINUS_ONE)?);
        for (id, value) in [(3, 0), (1, minus_one), (2, 0), (0, minus_one)] {
            tell(cpu, g, game, this, id, value, FRAME)?;
        }
        return Ok(());
    }
    permute_into(g, sfx::OBJPOS + 0x10, position)?;
    let facing = g.u32(this.wrapping_add(0x1C))?;
    if facing != 0 {
        permute_into(g, sfx::OBJPOS, facing)?;
    }
    let angle = sfx::emitter_angle(g, NEAR_BLOCK)?;
    g.set_u32(0x8308_291C, angle)?;
    tell(cpu, g, game, this, 3, u64::from(angle), FRAME)?;
    let position = unsafe { vmx::lvx128_ps(g, g.u32(this.wrapping_add(0x20))?)? };
    let near = unsafe { sfx::distance(vmx::lvx128_ps(g, this.wrapping_add(0x40))?, position) };
    tell(cpu, g, game, this, 1, u64::from(near), FRAME)?;
    let angle = sfx::emitter_angle(g, FAR_BLOCK)?;
    g.set_u32(0x8308_2920, angle)?;
    tell(cpu, g, game, this, 2, u64::from(angle), FRAME)?;
    let far = unsafe { sfx::distance(vmx::lvx128_ps(g, this.wrapping_add(0x50))?, position) };
    tell(cpu, g, game, this, 0, u64::from(far), FRAME)?;
    if g.u32(this.wrapping_add(0x1C))? != 0 {
        let turn = sfx::facing_turn(g, NEAR_BLOCK, sfx::emitter_angle(g, NEAR_BLOCK)?)?;
        return tell(cpu, g, game, this, 10, u64::from(turn), FRAME);
    }
    for id in [5, 6, 10] {
        tell(cpu, g, game, this, id, 0, FRAME)?;
    }
    Ok(())
}

/// `sub_824AEE60(this)`: track the emitter against the listener (`[0x830CFDD4]`). `+0x28`,
/// `+0x30`, `+0x60` and `+0x68` each keep their old value in the next word and get the distance
/// from the position (`[+0x20]`) to the listener's `+0x40` and `+0`, and from `[+0x24]` to its
/// `+0x70` and `+0x30`; the last two are negated (single precision) while the first two shrink.
/// When either of those changes sign, the sound (`+0xC`) gets id 15 = its id 15 (virtual 0xC) with
/// bit 31 (`+0x60`) or 30 (`+0x68`) set; then ids 13 and 14 get the two words ([`tell`]).
pub(crate) fn track_approach(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x80;
    let at = |offset: u32| this.wrapping_add(offset);
    let listener = g.u32(sfx::LISTENER)?;
    let (d1, d2, d3, d4) = unsafe {
        let load = |ea: u32| vmx::lvx128_ps(g, ea);
        let (other, position) = (load(g.u32(at(0x24))?)?, load(g.u32(at(0x20))?)?);
        (
            sfx::distance(load(listener.wrapping_add(0x40))?, position),
            sfx::distance(load(listener)?, position),
            sfx::distance(other, load(listener.wrapping_add(0x70))?),
            sfx::distance(other, load(listener.wrapping_add(0x30))?),
        )
    };
    let old = [g.u32(at(0x28))?, g.u32(at(0x30))?, g.u32(at(0x60))?, g.u32(at(0x68))?];
    for (offset, (previous, now)) in [0x28, 0x30, 0x60, 0x68].into_iter().zip(old.into_iter().zip([d1, d2, d3, d4])) {
        g.set_u32(at(offset + 4), previous)?;
        g.set_u32(at(offset), now)?;
    }
    let (single, minus_one) = (fp::single_from_bits, fp::load_single(g, sfx::MINUS_ONE)?);
    if single(old[0]) > single(d1) {
        fp::store_single(g, at(0x60), fp::mul_single(single(d3), minus_one))?;
    }
    if single(old[1]) > single(d2) {
        fp::store_single(g, at(0x68), fp::mul_single(single(d4), minus_one))?;
    }
    let zero = fp::load_single(g, ZERO)?;
    for (offset, bit) in [(0x60, 0x8000_0000u64), (0x68, 0x4000_0000)] {
        let (before, now) = (fp::load_single(g, at(offset + 4))?, fp::load_single(g, at(offset))?);
        if (before < zero && now > zero) || (before > zero && now < zero) {
            let sound = g.u32(at(0xC))?;
            let flags = if sound == 0 {
                0
            } else {
                let target = g.u32(g.u32(sound)?.wrapping_add(0xC))?;
                call(cpu, g, game, target, FRAME, &[u64::from(sound), 0xF])?
            };
            tell(cpu, g, game, this, 0xF, flags | bit, FRAME)?;
        }
    }
    tell(cpu, g, game, this, 0xD, u64::from(g.u32(at(0x60))?), FRAME)?;
    tell(cpu, g, game, this, 0xE, u64::from(g.u32(at(0x68))?), FRAME)
}

/// `sub_824EE198(this)`: the sound's (`+0xC`, [`tell`]) mode switches, each 0x7FFF or 0. The game
/// root's (`[0x830CFDC4]`) mode `+0x37C` raises id 1 (in 8, 15, 2), 0 (7, 0x27-0x29, 0x2E, 0x30),
/// 4 (6, 0x25, 0x26, 0x2F), 10 (0x20), 11 (0x13) and 12 (0x1F); its bytes raise 2 (`+0x3E5`), 3
/// (`+0x1AC`, outside mode 0x37) and 6 (`+0x41E`); 5 is up while the byte `this+0x1C` is set and
/// the world's (`[0x83083C38]`) single at `+0x2F070` is not above zero (the byte clears once it
/// is). Then 7-9 drop and the one the root's `+0x424` names (8, 9, 10) goes up.
pub(crate) fn mode_flags(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    let flag = |on: bool| if on { 0x7FFF } else { 0 };
    let root = |g: &Guest| g.u32(leaves::ROOT);
    let mode = g.u32(root(g)?.wrapping_add(0x37C))? as i32;
    for (id, modes) in [(1, &[8, 0xF, 2][..]), (0, &[7, 0x27, 0x28, 0x29, 0x2E, 0x30]), (4, &[6, 0x25, 0x26, 0x2F]), (0xA, &[0x20]), (0xB, &[0x13]), (0xC, &[0x1F])] {
        tell(cpu, g, game, this, id, flag(modes.contains(&mode)), FRAME)?;
    }
    let on = g.u8(root(g)?.wrapping_add(0x3E5))? != 0;
    tell(cpu, g, game, this, 2, flag(on), FRAME)?;
    let on = mode != 0x37 && g.u8(root(g)?.wrapping_add(0x1AC))? != 0;
    tell(cpu, g, game, this, 3, flag(on), FRAME)?;
    let world = g.u32(0x8308_3C38)?;
    let mut on = false;
    if g.u8(this.wrapping_add(0x1C))? != 0 && world != 0 {
        if fp::load_single(g, world.wrapping_add(0x2_F070))? > fp::load_single(g, ZERO)? {
            g.set_u8(this.wrapping_add(0x1C), 0)?;
        } else {
            on = true;
        }
    }
    tell(cpu, g, game, this, 5, flag(on), FRAME)?;
    let on = g.u8(root(g)?.wrapping_add(0x41E))? != 0;
    tell(cpu, g, game, this, 6, flag(on), FRAME)?;
    for id in [7, 8, 9] {
        tell(cpu, g, game, this, id, 0, FRAME)?;
    }
    match g.u32(root(g)?.wrapping_add(0x424))? {
        8 => tell(cpu, g, game, this, 7, 0x7FFF, FRAME),
        9 => tell(cpu, g, game, this, 8, 0x7FFF, FRAME),
        0xA => tell(cpu, g, game, this, 9, 0x7FFF, FRAME),
        _ => Ok(()),
    }
}

/// `sub_824E2050(this)`: drop the sound's (`+0xC`, [`tell`]) ids 0-4, then raise (0x7FFF) 0, 1 and
/// 4 while either player slot (`[[0x830CFDDC]+8] + 0x460`, two words) is active (byte `+0x4C`) in
/// a state (`+4`, signed) in 0x25..=0x26, 0x4B..=0x4D or 1..=0x1D; 2 while `[0x830CFDDC]+0x1BD28`
/// is 2; and 3 while either is active, at 0 in `+0x3C`, with its byte `+0x5D` set.
pub(crate) fn player_flags(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x70;
    const GAME: u32 = 0x830C_FDDC;
    for id in 0..5 {
        tell(cpu, g, game, this, id, 0, FRAME)?;
    }
    let slots = |g: &Guest| -> Result<[u32; 2]> {
        let at = g.u32(g.u32(GAME)?.wrapping_add(8))?.wrapping_add(0x460);
        Ok([g.u32(at)?, g.u32(at.wrapping_add(4))?])
    };
    for (id, states) in [(0, 0x25..=0x26), (1, 0x4B..=0x4D), (4, 1..=0x1D)] {
        let mut on = false;
        for player in slots(g)? {
            on |= player != 0 && states.contains(&(g.u32(player.wrapping_add(4))? as i32)) && g.u8(player.wrapping_add(0x4C))? != 0;
        }
        if on {
            tell(cpu, g, game, this, id, 0x7FFF, FRAME)?;
        }
    }
    if g.u32(g.u32(GAME)?.wrapping_add(0x1_BD28))? == 2 {
        tell(cpu, g, game, this, 2, 0x7FFF, FRAME)?;
    }
    let mut on = false;
    for player in slots(g)? {
        on |= player != 0
            && g.u8(player.wrapping_add(0x4C))? != 0
            && g.u32(player.wrapping_add(0x3C))? == 0
            && g.u8(player.wrapping_add(0x5D))? != 0;
    }
    if on {
        tell(cpu, g, game, this, 3, 0x7FFF, FRAME)?;
    }
    Ok(())
}

/// `sub_824F6A28(this, dt)`: sync the live emitters (the list at `+0x10`) with the world's records
/// (`[0x83083C38] + 0x2F070`: count `+0xE4` to `this+0x1C`, at most 5 used, 32-byte records from
/// `[+0xE0]`). The records are copied into the original's frame (`sp - 0x150 + 0x80`): x, y and z
/// of the position and the 8-byte id at `+0x10`; slots past the count get zeros; each slot's w
/// keeps whatever the frame held, as the original's vector constructor leaves it. A live emitter
/// with its byte `+0x34` set claims the first record at its position (`+0x40`, equal lane by lane)
/// with its id (`+0x50`), zeroing that record's id, or else is retired (virtual 0x1C). While the
/// count is positive, each record still holding an id goes to virtual 0xC of `this`'s virtual
/// 0xC(0). Then `sub_828DEE58` ([`advance_listed`]).
pub(crate) fn sync_emitters(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, dt: f64) -> Result<()> {
    const FRAME: u32 = 0x150;
    let first = (cpu.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x80);
    let record = |j: u32| first.wrapping_add(j << 5);
    for j in 0..5 {
        for lane in 0..3 {
            g.set_u32(record(j) + 4 * lane, 0)?;
        }
        g.set_u64(record(j) + 0x10, 0)?;
    }
    let world = g.u32(0x8308_3C38)?.wrapping_add(0x2_F070);
    let total = g.u32(world.wrapping_add(0xE4))?;
    g.set_u32(this.wrapping_add(0x1C), total)?;
    let count = (total as i32).clamp(0, 5) as u32;
    let source = g.u32(world.wrapping_add(0xE0))?;
    for j in 0..count {
        let from = source.wrapping_add(j << 5);
        if from == 0 {
            continue; // the original's `add.` skips a null record
        }
        for lane in 0..3 {
            g.set_u32(record(j) + 4 * lane, g.u32((from & !15).wrapping_add(4 * lane))?)?;
        }
        g.set_u64(record(j) + 0x10, g.u64(from.wrapping_add(0x10))?)?;
    }
    let mut node = g.u32(this.wrapping_add(0x10))?;
    while node != 0 {
        if g.u8(node.wrapping_add(0x34))? != 0 {
            let place = node.wrapping_add(0x40);
            let mut claimed = false;
            for j in 0..count {
                let same = place != 0
                    && (0..3).all(|lane| sfx::equal_singles(g.u32((place & !15) + 4 * lane).unwrap_or(0), g.u32(record(j) + 4 * lane).unwrap_or(0)))
                    && g.u64(place.wrapping_add(0x10))? == g.u64(record(j) + 0x10)?;
                if same {
                    g.set_u64(record(j) + 0x10, 0)?;
                    claimed = true;
                    break;
                }
            }
            if !claimed {
                let target = g.u32(g.u32(node)?.wrapping_add(0x1C))?;
                call(cpu, g, game, target, FRAME, &[u64::from(node)])?;
            }
        }
        node = g.u32(node.wrapping_add(4))?;
    }
    if g.u32(this.wrapping_add(0x1C))? as i32 > 0 {
        for j in 0..count {
            if g.u64(record(j) + 0x10)? == 0 {
                continue;
            }
            let target = g.u32(g.u32(this)?.wrapping_add(0xC))?;
            let spawner = call(cpu, g, game, target, FRAME, &[u64::from(this), 0])? as u32;
            if spawner != 0 {
                let target = g.u32(g.u32(spawner)?.wrapping_add(0xC))?;
                call(cpu, g, game, target, FRAME, &[u64::from(spawner), u64::from(record(j))])?;
            }
        }
    }
    cpu.f[1] = dt;
    call(cpu, g, game, 0x828D_EE58, FRAME, &[u64::from(this)])?;
    Ok(())
}

/// `sub_824C9058(this)`: inside the bus lock, for each of the two trucks `i` that is on (byte
/// `+0x530+i`) and in state 1 (`+0x528+4i`), post (id 0, [`post`]) to the modules of its records
/// `[this + 0x4A8/0x4C0/0x4B0/0x4C8 + 0x30i]` (`a`, `b`, `c`, `d`): virtual 0x40(0xC) to `a`/`b`
/// `+4` and 0x40(0xB) to their `+8`; the truck's level to `a+0xC` and its layout level to `b+0xC`
/// (both below); virtual 0x34(0) × 360/65535 to `c`/`d` `+0xC` and 0x3C(0xD)/32767 to their `+8`;
/// and while `[[+0x10]+0x48]` is set, 0x3C(0x15)/32767 to `c+4` and 0x3C(0x16)/32767 to `d+4`.
/// Virtual results are signed words taken to single precision ([`fp::word_to_single`]).
pub(crate) fn post_truck_params(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x110;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let mut r3 = cpu.r[3];
    let (zero, degrees, unit) = (fp::load_single(g, ZERO)?, fp::load_single(g, 0x822F_8C64)?, fp::load_single(g, 0x822F_8898)?);
    let ask = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, slot: u32, arg: u64| -> Result<f64> {
        let target = g.u32(g.u32(this)?.wrapping_add(slot))?;
        Ok(fp::word_to_single(call(cpu, g, game, target, FRAME, &[u64::from(this), arg])? as u32))
    };
    // The level offset `+0x480` (unless `+0x484`) and the weight `+0x5E4` of the primary truck
    // (`+0x5DC`, its counted reference at `this + 0xB8 + 16k`).
    let offset = |g: &Guest, level: f64| -> Result<f64> {
        Ok(if g.u8(this.wrapping_add(0x484))? == 0 { fp::add_single(fp::load_single(g, this.wrapping_add(0x480))?, level) } else { level })
    };
    let primary = |g: &Guest| -> Result<u32> { Ok(this.wrapping_add(g.u32(this.wrapping_add(0x5DC))? << 4)) };
    for i in 0..2u32 {
        if g.u8(this.wrapping_add(0x530 + i))? == 0 || g.u32(this.wrapping_add(0x528 + 4 * i))? != 1 {
            continue;
        }
        let module = |g: &Guest, record: u32, slot: u32| g.u32(g.u32(this.wrapping_add(record + 0x30 * i))?.wrapping_add(slot));
        let second = ask(cpu, g, game, 0x40, 0xB)?;
        let first = ask(cpu, g, game, 0x40, 0xC)?;
        for (record, slot, value) in [(0x4A8, 4, first), (0x4A8, 8, second), (0x4C0, 4, first), (0x4C0, 8, second)] {
            r3 = post(cpu, g, game, module(g, record, slot)?, 0, value, FRAME)?;
        }
        // `sub_824CA688` inlined, then `sub_824CA6E0`: a latched truck reads its level field.
        let level = if leaves::latch(g, this)? != 0 || leaves::latch_b(g, this)? != 0 {
            fp::load_single(g, field(g, game, g.u32(this.wrapping_add(0xB8 + 0x10 * i))?, 0xF62B_C5EB_D8E5_DDE8)?)?
        } else {
            zero
        };
        let mut level = offset(g, level)?;
        let weight = fp::load_single(g, this.wrapping_add(0x5E4))?;
        if weight > zero {
            let scale = fp::load_single(g, g.u32(primary(g)?.wrapping_add(0xBC))?.wrapping_add(0x50))?;
            level = fp::fmadd_single(scale, weight, level);
        }
        cpu.f[1] = level;
        r3 = post(cpu, g, game, module(g, 0x4A8, 0xC)?, 0, level, FRAME)?;
        let layout = g.u32(this.wrapping_add(0xBC + 0x10 * i))?;
        let mut level = offset(g, fp::load_single(g, layout.wrapping_add(0x58))?)?;
        if fp::load_single(g, this.wrapping_add(0x5E4))? > zero {
            let scale = field(g, game, g.u32(primary(g)?.wrapping_add(0xB8))?, 0x7FFF_3A8A_D448_09EF)?;
            level = fp::fmadd_single(fp::load_single(g, this.wrapping_add(0x5E4))?, fp::load_single(g, scale)?, level);
        }
        r3 = post(cpu, g, game, module(g, 0x4C0, 0xC)?, 0, level, FRAME)?;
        let angle = fp::mul_single(ask(cpu, g, game, 0x34, 0)?, degrees);
        for record in [0x4B0, 0x4C8] {
            r3 = post(cpu, g, game, module(g, record, 0xC)?, 0, angle, FRAME)?;
        }
        let value = fp::mul_single(ask(cpu, g, game, 0x3C, 0xD)?, unit);
        for record in [0x4B0, 0x4C8] {
            r3 = post(cpu, g, game, module(g, record, 8)?, 0, value, FRAME)?;
        }
        if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x48))? != 0 {
            let c = fp::mul_single(ask(cpu, g, game, 0x3C, 0x15)?, unit);
            let d = fp::mul_single(ask(cpu, g, game, 0x3C, 0x16)?, unit);
            r3 = post(cpu, g, game, module(g, 0x4B0, 4)?, 0, c, FRAME)?;
            r3 = post(cpu, g, game, module(g, 0x4C8, 4)?, 0, d, FRAME)?;
        }
    }
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// An Attrib field of `collection` by `key` (index 0), or the shared empty field.
pub(crate) fn field(g: &Guest, game: &Game, collection: u32, key: u64) -> Result<u32> {
    field_at(g, game, collection, key, 0)
}

/// [`field`] at element `index`.
pub(crate) fn field_at(g: &Guest, game: &Game, collection: u32, key: u64, index: u32) -> Result<u32> {
    if collection == 0 {
        return Ok(NO_FIELD);
    }
    let at = game.attrib.attribute(g, collection, key, index)?;
    Ok(if at == 0 { NO_FIELD } else { at })
}

/// `sub_824A2330(this, object)`: 1 unless `object`'s collection (by the key at `+0x18`) is of kind
/// 4 and its reference resolves to an instance whose `+4` field differs from `this+0x648`. The
/// references live in the original's frame (`sp - 0x90 + 0x50`).
pub(crate) fn same_owner(g: &mut Guest, game: &mut Game, this: u32, object: u32, sp: u32) -> Result<u32> {
    if object == 0 {
        return Ok(1);
    }
    let local = sp.wrapping_sub(0x90).wrapping_add(0x50);
    let key = g.u64(object.wrapping_add(0x18))?;
    leaves::bind(g, game, local, CLASS, key)?;
    let collection = g.u32(local)?;
    if g.u32(field(g, game, collection, 0x6D18_B867_4D7E_5337)?)? as i32 != 4 {
        return Ok(1);
    }
    let reference = field(g, game, collection, 0x442A_158E_27F2_B5AD)?;
    leaves::instance_from_reference(g, game, local, reference)?;
    let mut fields = g.u32(local.wrapping_add(4))?;
    if fields == 0 {
        fields = NO_FIELD;
    }
    if g.u32(local)? == 0 {
        return Ok(1);
    }
    Ok(u32::from(g.u32(this.wrapping_add(0x648))? == g.u32(fields.wrapping_add(4))?))
}

/// `sub_824A1890(_, key, out)`: `out` = `data\audio/` + the name of the collection at `key`, every
/// `/` turned into `\`. The reference lives in the original's frame (`sp - 0x80 + 0x50`).
pub(crate) fn audio_path(g: &mut Guest, game: &mut Game, key: u64, out: u32, sp: u32) -> Result<()> {
    mem::memcpy(g, out, 0x8224_E8D8, 12)?;
    let mut len = 0u32;
    while g.u8(out.wrapping_add(len))? != 0 {
        len += 1;
    }
    let local = sp.wrapping_sub(0x80).wrapping_add(0x50);
    leaves::bind(g, game, local, CLASS, key)?;
    let name = g.u32(g.u32(local.wrapping_add(4))?)?;
    let mut i = 0u32;
    loop {
        let c = g.u8(name.wrapping_add(i))?;
        g.set_u8(out.wrapping_add(len).wrapping_add(i), c)?;
        if c == 0 {
            break;
        }
        i += 1;
    }
    let mut at = out;
    if g.u8(at)? != 0 {
        loop {
            let c = g.u8(at)?;
            g.set_u8(at, if c == b'/' { b'\\' } else { c })?;
            at = at.wrapping_add(1);
            if g.u8(at)? == 0 {
                break;
            }
        }
    }
    g.set_u8(at, 0)
}

/// `sub_828DC660(this, bank, slot)`: place a loaded bank by its kind (`+4`): kind 1 is installed
/// (`sub_82B1DF50`, hosted) under the next serial from `0x830CFFC8` (wrapping to 1), kind 2 is
/// mounted in slot `slot` of `[this+8]` ([`leaves::mount_slot`]); either way `+0x60` is set.
pub(crate) fn place_bank(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, bank: u32, slot: u32) -> Result<()> {
    let desc = |g: &Guest| g.u32(bank.wrapping_add(0x4C));
    match g.u32(bank.wrapping_add(4))? as i32 {
        1 => {
            let desc = desc(g)?;
            const SERIAL: u32 = 0x830C_FFC8;
            let mut serial = g.u32(SERIAL)?.wrapping_add(1);
            g.set_u32(SERIAL, serial)?;
            if (serial as i32) < 0 {
                serial = 1;
                g.set_u32(SERIAL, 1)?;
            }
            let data = g.u32(desc.wrapping_add(0x20))?;
            g.set_u32(desc.wrapping_add(0x3C), serial)?;
            if data != 0 {
                g.set_u32(desc.wrapping_add(0x40), data.wrapping_add(desc))?;
            }
            let records = g.u32(desc.wrapping_add(0x30))?.wrapping_add(desc);
            call(cpu, g, game, 0x82B1_DF50, 0x70, &[u64::from(desc), u64::from(records)])?;
            g.set_u32(bank.wrapping_add(0x54), g.u32(desc.wrapping_add(0x3C))?)?;
        }
        2 => {
            let desc = desc(g)?;
            g.set_u32(bank.wrapping_add(0x54), slot)?;
            let records = desc.wrapping_add(0x3C);
            let target = g.u32(this.wrapping_add(8))?;
            let align = |v: u32| if v & 3 != 0 { v.wrapping_sub(v & 3).wrapping_add(4) } else { v };
            let a = align(g.u32(desc.wrapping_add(8))?.wrapping_add(records));
            let b = align(g.u32(desc.wrapping_add(0x18))?.wrapping_mul(12).wrapping_add(a));
            leaves::mount_slot(g, target, desc, records, a, b, slot)?;
        }
        _ => return Ok(()),
    }
    g.set_u8(bank.wrapping_add(0x60), 1)
}

/// `sub_824D25E0(this, index)`: inside the bus lock, build collision graph `index`: the "Collision
/// SubMix" graph ('Sub0' with its template data and name, then 'Sen0' twice; kind 1 each; entries
/// in the original's frame at `+0x70`) with order 4. Its record at `this + 32*index + 0x34` gets
/// the modules and the graph, after the module numbers 0, 1, 2 (`+0x3C..=+0x44`, written first).
/// Module 1 gets the `[0x830CFDEC]` word ([`send_value`]) and is posted the level of
/// `sub_824D21D0(this, table[index])` / 32767; module 2 gets the bus module of
/// `sub_82497BF8(table[index], table[index + 2], table[1 when index is 0, else 0])` (table
/// `[+0x24]`, configured by its byte `+0x29`).
pub(crate) fn build_collision(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, index: u32) -> Result<()> {
    const FRAME: u32 = 0xF0;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (sub, sen) = (template(g, SUB0)?, template(g, SEN0)?);
    template_data(g, sp + 0x50, sub)?;
    let record = this.wrapping_add(index.wrapping_mul(32));
    let second = this.wrapping_add(index.wrapping_add(2).wrapping_mul(32));
    for (at, word) in [(0x74, sub), (0x80, sen), (0x8C, sen), (0x7C, 0), (0x88, 0)] {
        g.set_u32(sp + at, word)?;
    }
    g.set_u32(record.wrapping_add(0x3C), 0)?;
    g.set_u32(sp + 0x54, 0x8224_A220)?;
    for at in [0x78, 0x84, 0x90] {
        g.set_u8(sp + at, 1)?;
    }
    g.set_u32(second, 1)?;
    g.set_u32(record.wrapping_add(0x44), 2)?;
    g.set_u32(sp + 0x50, 0x7FF7_FFF3)?;
    g.set_u32(sp + 0x70, sp + 0x50)?;
    let system = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?;
    let graph = call(cpu, g, game, BUILD, FRAME, &[u64::from(system), 4, 3, u64::from(sp + 0x70)])? as u32;
    g.set_u32(record.wrapping_add(0x38), graph)?;
    g.set_u32(record.wrapping_add(0x34), graph.wrapping_add(0x50))?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x58)])?;
    let module = |g: &Guest, number: u32| -> Result<u32> { g.u32(g.u32(record.wrapping_add(0x34))?.wrapping_add(g.u32(number)?.wrapping_mul(4))) };
    let value = send_value(g)?;
    send(cpu, g, game, module(g, second)?, sp + 0x58, value, FRAME)?;
    let table = |g: &Guest, k: u32| -> Result<u32> { g.u32(g.u32(this.wrapping_add(0x24))?.wrapping_add(k.wrapping_mul(4))) };
    let surface = table(g, index)?;
    let level = call(cpu, g, game, 0x824D_21D0, FRAME, &[u64::from(this), u64::from(surface)])? as u32;
    let target = module(g, second)?;
    let level = fp::mul_single(fp::word_to_single(level), fp::load_single(g, 0x822F_8898)?);
    post(cpu, g, game, target, 0, level, FRAME)?;
    let other = u32::from(index == 0);
    let args = [table(g, index)?, table(g, index.wrapping_add(2))?, table(g, other)?];
    let value = call(cpu, g, game, 0x8249_7BF8, FRAME, &args.map(u64::from))?;
    let configure = g.u8(g.u32(this.wrapping_add(0x24))?.wrapping_add(0x29))?;
    let manager = g.u32(0x830C_FDEC)?;
    let bus = call(cpu, g, game, 0x8249_1108, FRAME, &[u64::from(manager), value, u64::from(configure)])?;
    let r3 = send(cpu, g, game, module(g, record.wrapping_add(0x44))?, sp + 0x58, bus as u32, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_828EC3F0(this, out, x)`: inside the grain system's lock, build a grain player's graph of
/// four modules (the templates at `+0x44`, `+0x48`, `+0x4C`, `+0x50`; the first with its template
/// data and `{0x7FF7FFF1, 1.0}`; kind 1 each; entries in the original's frame at `+0x80`) with
/// order 0 into `out` (`[out]` modules, `[out+4]` graph). Module 0 gets message 5 with the
/// defaults of `+0x44` at `+0xB0` (two rodata doubles, `x` clamped to 0..=`+0x38` as a double,
/// `{0x7FF7FFF3, 0}`, `{0x7FF7FFF4, +0x40}`, `{_, +0x3C}`, `{0x7FF7FFF1, 1.0}`); module 2 the
/// defaults of `+0x4C` at `+0x60` (the double, then `{0x7FF7FFF1, 0.0}` three times); the gain is
/// set (`sub_828EC208(out, +0x10)`); module 3 gets the defaults of `+0x50` with `{0x7FF7FFF4,
/// +0x28}` and is posted `this`'s first single. `out+0xC` keeps `x`, `out+0x10` `this+0xC`.
pub(crate) fn build_grain_graph(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, out: u32, x: f64) -> Result<()> {
    const FRAME: u32 = 0x150;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let at = |offset: u32| this.wrapping_add(offset);
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, ENTER, u64::from(this), FRAME)?;
    let first = g.u32(at(0x44))?;
    template_data(g, sp + 0x50, first)?;
    let one = fp::load_single(g, 0x8231_A844)?;
    let zero = fp::load_single(g, ZERO)?;
    let (second, third, fourth) = (g.u32(at(0x48))?, g.u32(at(0x4C))?, g.u32(at(0x50))?);
    g.set_u8(sp + 0x88, 1)?;
    g.set_u32(sp + 0x84, first)?;
    g.set_u32(sp + 0xA8, fourth)?;
    fp::store_single(g, sp + 0x54, one)?;
    g.set_u32(sp + 0x90, second)?;
    g.set_u32(sp + 0x50, 0x7FF7_FFF1)?;
    g.set_u32(sp + 0x80, sp + 0x50)?;
    g.set_u32(sp + 0x9C, third)?;
    for at in [0x8C, 0x98, 0xA4] {
        g.set_u32(sp + at, 0)?;
    }
    for at in [0x94, 0xA0, 0xAC] {
        g.set_u8(sp + at, 1)?;
    }
    let system = g.u32(GRAIN_SYSTEM)?;
    let graph = call(cpu, g, game, BUILD, FRAME, &[u64::from(system), 0, 4, u64::from(sp + 0x80)])? as u32;
    g.set_u32(out.wrapping_add(4), graph)?;
    g.set_u32(out, graph.wrapping_add(0x50))?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(g.u32(at(0x44))?), 5, u64::from(sp + 0xB0)])?;
    let double = g.u64(0x822F_8700)?;
    fp::store_single(g, sp + 0xEC, one)?;
    g.set_u32(sp + 0xE8, 0x7FF7_FFF1)?;
    g.set_u32(sp + 0xD4, g.u32(at(0x40))?)?;
    g.set_u32(sp + 0xDC, g.u32(at(0x3C))?)?;
    g.set_u64(sp + 0xB0, double)?;
    g.set_u32(sp + 0xD0, 0x7FF7_FFF4)?;
    g.set_u32(sp + 0xD8, 0x7FF7_FFF4)?;
    // `fcmpu; bge` / `ble`: a NaN `x` stays.
    let x = if x < zero {
        zero
    } else {
        let high = fp::load_single(g, at(0x38))?;
        if x > high { high } else { x }
    };
    g.set_u64(sp + 0xC0, x.to_bits())?;
    g.set_u64(sp + 0xB8, double)?;
    g.set_u32(sp + 0xCC, 0)?;
    g.set_u32(sp + 0xC8, 0x7FF7_FFF3)?;
    let module = |g: &Guest, slot: u32| -> Result<u32> { g.u32(g.u32(out)?.wrapping_add(slot)) };
    let target = module(g, 0)?;
    let vtable = g.u32(g.u32(target)?.wrapping_add(4))?;
    call(cpu, g, game, vtable, FRAME, &[u64::from(target), 5, u64::from(sp + 0xB0)])?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(g.u32(at(0x4C))?), 0, u64::from(sp + 0x60)])?;
    for at in [0x6C, 0x74, 0x7C] {
        fp::store_single(g, sp + at, zero)?;
    }
    for at in [0x68, 0x70, 0x78] {
        g.set_u32(sp + at, 0x7FF7_FFF1)?;
    }
    g.set_u64(sp + 0x60, double)?;
    let target = module(g, 8)?;
    let vtable = g.u32(g.u32(target)?.wrapping_add(4))?;
    // The send after `sub_82B46260` passes the r4 = 0 it was given (LTCG keeps it).
    call(cpu, g, game, vtable, FRAME, &[u64::from(target), 0, u64::from(sp + 0x60)])?;
    cpu.f[1] = fp::load_single(g, at(0x10))?;
    call(cpu, g, game, 0x828E_C208, FRAME, &[u64::from(out)])?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(g.u32(at(0x50))?), 0, u64::from(sp + 0x58)])?;
    let word = g.u32(at(0x28))?;
    send(cpu, g, game, module(g, 0xC)?, sp + 0x58, word, FRAME)?;
    let target = module(g, 0xC)?;
    let value = fp::load_single(g, this)?;
    let r3 = post(cpu, g, game, target, 0, value, FRAME)?;
    fp::store_single(g, out.wrapping_add(0xC), x)?;
    let gain = fp::load_single(g, at(0xC))?;
    fp::store_single(g, out.wrapping_add(0x10), gain)?;
    lock_at(cpu, g, game, g.u32(GRAIN_SYSTEM)?, LEAVE, r3, FRAME)
}

/// Graph entries `{data, template, kind byte}` (12 bytes each) from `at` in the original's frame.
fn entries(g: &mut Guest, at: u32, list: &[(u32, u32, u8)]) -> Result<()> {
    for (k, &(data, template, kind)) in list.iter().enumerate() {
        let entry = at.wrapping_add(12 * k as u32);
        g.set_u32(entry, data)?;
        g.set_u32(entry.wrapping_add(4), template)?;
        g.set_u8(entry.wrapping_add(8), kind)?;
    }
    Ok(())
}

/// `sub_824C8878(this, truck, wheel)`: inside the bus lock, build a wheel's graphs; its record is
/// `this + 24*(2*truck + wheel)`, modules and graph at `+0x4A8`/`+0x4AC` (graph 1), `+0x4B0`/`+0x4B4`
/// (graph 2) and `+0x4B8`/`+0x4BC` (graph 3). Graph 1 (order 2, entries in the original's frame
/// at `+0xE0`): 'Sub0', 'HI20', 'LI20', 'FSS0' (its template data with `{0x7FF7FFF1, 0.0}`),
/// 'Sen0', 'Gai0', 'Sen0', kind 1. Graph 2 (order 5, at `+0x60`): 'Sub0', 'Sen0', 'Sen0' (kind
/// 1), 'Pn21', 'Sen0' (kind 6). Graph 1's module 6 feeds graph 2's module 0; graph 2's module 4
/// gets the bus module of field `0xA5D3ADA63608617F` (`+0x8C` holder), module 2 the
/// `[[[0x830CFDEC]+0x34]]` word and module 1 the `+0x74` one, then it is posted 0.0. When the
/// owner's bus is configured (`+0x48`), graph 3 (order 3, at `+0xA0`): 'Sub0', 'DCl0' (registered
/// first by `sub_82B46770`), 'Gai0', 'HS20', 'Sen0', kind 1; graph 1's module 4 feeds it and is
/// posted `+0x614`, its module 4 feeds graph 2's module 0, its module 1 is posted `+0x5F8` and its
/// module 3 `+0x60C` (id 0) and `+0x610` (id 1). Sends carry the r4 = 0 they were given after
/// `sub_82B46260`.
pub(crate) fn build_wheel_graphs(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, truck: u32, wheel: u32) -> Result<()> {
    const FRAME: u32 = 0x1C0;
    lock(cpu, g, game, ENTER, u64::from(this), FRAME)?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let mut found = [0u32; 8];
    for (slot, tag) in found.iter_mut().zip([SUB0, 0x4849_3230, 0x4C49_3230, 0x4653_5330, 0x506E_3231, SEN0, 0x4761_6930, 0x4853_3230]) {
        *slot = template(g, tag)?;
    }
    let [sub, hi, li, fss, pn, sen, gai, hs] = found;
    let registry = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(0xC))?;
    call(cpu, g, game, 0x82B4_6770, FRAME, &[u64::from(registry), 0x82FC_E1C4])?;
    let dcl = template(g, 0x4443_6C30)?;
    template_data(g, sp + 0x58, fss)?;
    entries(g, sp + 0xE0, &[(0, sub, 1), (0, hi, 1), (0, li, 1), (sp + 0x58, fss, 1), (0, sen, 1), (0, gai, 1), (0, sen, 1)])?;
    let zero = fp::load_single(g, ZERO)?;
    g.set_u32(sp + 0x58, 0x7FF7_FFF1)?;
    fp::store_single(g, sp + 0x5C, zero)?;
    let system = |g: &Guest| -> Result<u64> { Ok(u64::from(g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?)) };
    let first = call(cpu, g, game, BUILD, FRAME, &[system(g)?, 2, 7, u64::from(sp + 0xE0)])? as u32;
    let record = this.wrapping_add(truck.wrapping_mul(2).wrapping_add(wheel).wrapping_mul(24));
    entries(g, sp + 0x60, &[(0, sub, 1), (0, sen, 1), (0, sen, 1), (0, pn, 6), (0, sen, 6)])?;
    g.set_u32(record.wrapping_add(0x4AC), first)?;
    g.set_u32(record.wrapping_add(0x4A8), first.wrapping_add(0x50))?;
    let second = call(cpu, g, game, BUILD, FRAME, &[system(g)?, 5, 5, u64::from(sp + 0x60)])? as u32;
    g.set_u32(record.wrapping_add(0x4B4), second)?;
    g.set_u32(record.wrapping_add(0x4B0), second.wrapping_add(0x50))?;
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x50)])?;
    let module = |g: &Guest, slot: u32, k: u32| -> Result<u32> { g.u32(g.u32(record.wrapping_add(slot))?.wrapping_add(4 * k)) };
    let feed = module(g, 0x4B0, 0)?;
    send(cpu, g, game, module(g, 0x4A8, 6)?, sp + 0x50, feed, FRAME)?;
    let configure = g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))?;
    let holder = g.u32(g.u32(0x830C_FDA4)?.wrapping_add(0x8C))?;
    let bus = g.u32(field(g, game, g.u32(holder)?, 0xA5D3_ADA6_3608_617F)?)?;
    let manager = g.u32(0x830C_FDEC)?;
    let bus = call(cpu, g, game, 0x8249_1108, FRAME, &[u64::from(manager), u64::from(bus), u64::from(configure)])?;
    send(cpu, g, game, module(g, 0x4B0, 4)?, sp + 0x50, bus as u32, FRAME)?;
    let value = send_value(g)?;
    send(cpu, g, game, module(g, 0x4B0, 2)?, sp + 0x50, value, FRAME)?;
    let value = g.u32(g.u32(g.u32(0x830C_FDEC)?.wrapping_add(0x74))?)?;
    send(cpu, g, game, module(g, 0x4B0, 1)?, sp + 0x50, value, FRAME)?;
    let mut r3 = post(cpu, g, game, module(g, 0x4B0, 1)?, 0, zero, FRAME)?;
    if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x48))? != 0 {
        entries(g, sp + 0xA0, &[(0, sub, 1), (0, dcl, 1), (0, gai, 1), (0, hs, 1), (0, sen, 1)])?;
        let third = call(cpu, g, game, BUILD, FRAME, &[system(g)?, 3, 5, u64::from(sp + 0xA0)])? as u32;
        g.set_u32(record.wrapping_add(0x4BC), third)?;
        g.set_u32(record.wrapping_add(0x4B8), third.wrapping_add(0x50))?;
        let word = g.u32(third.wrapping_add(0x50))?;
        send(cpu, g, game, module(g, 0x4A8, 4)?, sp + 0x50, word, FRAME)?;
        let value = fp::load_single(g, this.wrapping_add(0x614))?;
        post(cpu, g, game, module(g, 0x4A8, 4)?, 0, value, FRAME)?;
        let feed = module(g, 0x4B0, 0)?;
        send(cpu, g, game, module(g, 0x4B8, 4)?, sp + 0x50, feed, FRAME)?;
        let value = fp::load_single(g, this.wrapping_add(0x5F8))?;
        post(cpu, g, game, module(g, 0x4B8, 1)?, 0, value, FRAME)?;
        let value = fp::load_single(g, this.wrapping_add(0x60C))?;
        post(cpu, g, game, module(g, 0x4B8, 3)?, 0, value, FRAME)?;
        let value = fp::load_single(g, this.wrapping_add(0x610))?;
        r3 = post(cpu, g, game, module(g, 0x4B8, 3)?, 1, value, FRAME)?;
    }
    lock(cpu, g, game, LEAVE, r3, FRAME)
}

/// `sub_82492A00(this, desc)`: build the "MultiSpeaker Submix" graph for `[desc]` speakers.
/// `+0x3C` = `[desc+0xC]`, `sub_82483AE0(this, desc)`, then inside the bus lock the entries in the
/// original's frame (`sp - 0x1E0`, 12-byte entries at `+0xA0`, the first ten zeroed, kind 1 each):
/// 'Sub0' with its template data at `+0x58` and the name, a 'Sen0' per speaker (`+8 + 4k` = k from
/// 0), 'Gai0' (index at `+0x18`) and five 'Rou0' (`+0x1C`..`+0x2C`), built with order `[desc+4]`
/// into `+0` (modules `+4`). Per speaker k: 'Sen0' defaults at `+0x90`, an 8-byte "Speaker" from
/// the board allocator `[0x83036220]` (zeroed, then `sub_82491E50(it, [desc+8] + 0x34k,
/// [desc+0xC])`; 0 when the allocation fails) at `+0x30 + 4k`, its module sent `[[it+4]]`. Then
/// 'Rou0' defaults at `+0x70` with `{0x7FF7FFF4, [[[0x830CFDBC]+0x1C]]}` and the singles 0.0, 1.0,
/// 1.0 go to the first route; the next four get the same block with the third single 0.0, 2.0,
/// 3.0, 4.0; 'Gai0' gets 0.0 posted as id 0.
pub(crate) fn build_multi_speaker(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, desc: u32) -> Result<()> {
    const FRAME: u32 = 0x1E0;
    const GAI0: u32 = 0x4761_6930;
    const ROU0: u32 = 0x526F_7530;
    const SINGLE: u32 = 0x7FF7_FFF1;
    g.set_u32(this.wrapping_add(0x3C), g.u32(desc.wrapping_add(0xC))?)?;
    call(cpu, g, game, 0x8248_3AE0, FRAME, &[u64::from(this), u64::from(desc)])?;
    let r3 = cpu.r[3];
    lock(cpu, g, game, ENTER, r3, FRAME)?;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (sub, gai, sen, rou) = (template(g, SUB0)?, template(g, GAI0)?, template(g, SEN0)?, template(g, ROU0)?);
    let entry = |k: u32| sp.wrapping_add(0xA0).wrapping_add(k.wrapping_mul(12));
    for k in 0..10 {
        g.set_u32(entry(k), 0)?;
        g.set_u32(entry(k) + 4, 0)?;
        g.set_u8(entry(k) + 8, 0)?;
    }
    template_data(g, sp + 0x58, sub)?;
    g.set_u32(this.wrapping_add(8), 0)?;
    g.set_u32(entry(0) + 4, sub)?;
    g.set_u8(entry(0) + 8, 1)?;
    g.set_u32(sp + 0x58, 0x7FF7_FFF3)?;
    g.set_u32(entry(0), sp + 0x58)?;
    g.set_u32(sp + 0x5C, 0x8224_DCC8)?;
    let mut next = 1u32;
    let count = (g.u32(desc)? as i32).wrapping_add(1);
    if count > 1 {
        for k in 1..count as u32 {
            g.set_u32(entry(k) + 4, sen)?;
            g.set_u32(this.wrapping_add(8 + 4 * k), k)?;
            g.set_u32(entry(k), 0)?;
            g.set_u8(entry(k) + 8, 1)?;
        }
        next = count as u32;
    }
    for (k, template) in [gai, rou, rou, rou, rou, rou].into_iter().enumerate() {
        let index = next + k as u32;
        g.set_u32(this.wrapping_add(0x18 + 4 * k as u32), index)?;
        g.set_u32(entry(index), 0)?;
        g.set_u32(entry(index) + 4, template)?;
        g.set_u8(entry(index) + 8, 1)?;
    }
    let system = g.u32(g.u32(LOCK_OWNER)?.wrapping_add(8))?;
    let order = g.u32(desc.wrapping_add(4))?;
    let graph = call(cpu, g, game, BUILD, FRAME, &[u64::from(system), u64::from(order), u64::from(next + 6), u64::from(entry(0))])? as u32;
    g.set_u32(this, graph)?;
    g.set_u32(this.wrapping_add(4), graph.wrapping_add(0x50))?;
    let module = move |g: &Guest, slot: u32| -> Result<u32> { g.u32(g.u32(this.wrapping_add(4))?.wrapping_add(g.u32(this.wrapping_add(slot))? << 2)) };
    let mut k = 0u32;
    while (k as i32) < g.u32(desc)? as i32 {
        call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(sen), 0, u64::from(sp + 0x90)])?;
        let heap = g.u32(0x8303_6220)?;
        let board = super::sounds::board_singleton(cpu, g, game, FRAME)?;
        let allocator = super::sounds::board_allocator(g, board, heap)?;
        let function = g.u32(g.u32(allocator)?.wrapping_add(8))?;
        let speaker = call(cpu, g, game, function, FRAME, &[u64::from(allocator), 8, 0xFFFF_FFFF_8224_DCDC, 1])?;
        let at = speaker as u32;
        if at != 0 {
            let (records, extra) = (g.u32(desc.wrapping_add(8))?, g.u32(desc.wrapping_add(0xC))?);
            g.set_u32(at, 0)?;
            g.set_u32(at.wrapping_add(4), 0)?;
            call(cpu, g, game, 0x8249_1E50, FRAME, &[speaker, u64::from(records.wrapping_add(0x34 * k)), u64::from(extra)])?;
        }
        g.set_u32(this.wrapping_add(0x30 + 4 * k), at)?;
        let value = g.u32(g.u32(at.wrapping_add(4))?)?;
        send(cpu, g, game, module(g, 0xC + 4 * k)?, sp + 0x90, value, FRAME)?;
        k += 1;
    }
    call(cpu, g, game, CLASS_DEFAULTS, FRAME, &[u64::from(rou), 0, u64::from(sp + 0x70)])?;
    let (zero, one) = (g.u32(ZERO)?, g.u32(ONE)?);
    for (at, word) in [(0x8C, one), (0x78, SINGLE), (0x7C, zero), (0x80, SINGLE), (0x84, one), (0x88, SINGLE)] {
        g.set_u32(sp + at, word)?;
    }
    let value = g.u32(g.u32(g.u32(LOCK_OWNER)?.wrapping_add(0x1C))?)?;
    send(cpu, g, game, module(g, 0x1C)?, sp + 0x70, value, FRAME)?;
    // The later routes reuse the block as the first send left it; only the third single changes.
    for (slot, level) in [(0x20, ZERO), (0x24, 0x8206_0C50), (0x28, 0x8206_3B08), (0x2C, 0x8225_7308)] {
        g.set_u32(sp + 0x80, SINGLE)?;
        g.set_u32(sp + 0x84, g.u32(level)?)?;
        let route = module(g, slot)?;
        let target = g.u32(g.u32(route)?.wrapping_add(4))?;
        call(cpu, g, game, target, FRAME, &[u64::from(route), 0, u64::from(sp + 0x70)])?;
    }
    let level = fp::load_single(g, ZERO)?;
    let r3 = post(cpu, g, game, module(g, 0x18)?, 0, level, FRAME)?;
    lock(cpu, g, game, LEAVE, r3, FRAME)
}
