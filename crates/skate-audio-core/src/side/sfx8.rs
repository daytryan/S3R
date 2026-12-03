//! Game-side audio ports, eighth batch: a bus record's levels handed to [`sfx7::post_kind_levels`],
//! the guard in front of [`sfx7::tick_getter_sounds_28`], two collision triggers, two splice pairs
//! switched by a player flag, the two parameter blocks of an owner, and the C runtime's `pow`.
//! Every `bl` and `bctrl` goes through [`call`] or an existing native helper (`mathlib::log`, the
//! sfx7 bodies); frame scratch that callees read sits at the original's frame addresses. Float
//! branches follow the interpreter: an unordered compare takes `bge`/`ble`/`bne` only.

use super::leaves::{self, ATTRIB_CACHE, ROOT};
use super::{call, sfx4, sfx7, sounds};
use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, fp};

/// Rodata singles 0.0, 1.0, 270, 90.
const ZERO: u32 = 0x8216_5A10;
const ONE: u32 = 0x8231_A844;
const DEGREES_270: u32 = 0x8206_3B20;
const DEGREES_90: u32 = 0x8225_6FD8;
/// The bus manager `sub_82491108` reads (and `sub_8248D770` posts for).
const BUS_MANAGER: u32 = 0x830C_FDEC;
const VOICE_HEAP: u32 = 0x8303_6220;
/// "Splice", a group allocation's tag.
const SPLICE: u64 = 0x8216_3FD8;

const ENTRY_BAND: u32 = 0x8249_7088;
const ENTRY_LEVEL: u32 = 0x8249_6F50;
const ENTRY_LEVEL_WORD: u32 = 0x8249_6C58;
const QUEUE_COLLISION: u32 = 0x8248_6EF0;
const TABLE_ENTRY_WORD: u32 = 0x8249_72B0;
const SURFACE_WORD: u32 = 0x8249_7BF8;
const BUS_MODULE: u32 = 0x8249_1108;
const ALLOC_FLAGGED: u32 = 0x828A_AC28;
const START_GROUP: u32 = 0x8297_5700;
const START_VOICES: u32 = 0x8297_5A60;
const BIND: u32 = 0x824B_52A0;
const COLLECTION_OF: u32 = 0x82B6_9B08;
const INSTANCE_REF: u32 = 0x82B6_CC78;
const RELEASE_COLLECTION: u32 = 0x82B6_9978;
const CSIS_ALLOC: u32 = 0x828E_2730;
const RUN_CALLBACKS: u32 = 0x828E_2C78;
const CSIS_FREE: u32 = 0x828E_27B0;

/// `pow`'s pool: doubles 0.0, 1.0, -1.0, 2.0, +inf, the indefinite NaN, 1e20 (`|y|` past which
/// only `x`'s side of 1 matters), 128 (the largest power done by squaring), 1/16 and 16; and the
/// table at `0x820516A0` (2^(-k/16) at `+8 + 8k`, their low parts from `+0x90`, the log2 and exp2
/// polynomials from `+0xD8`, the range limits at `+0x140`/`+0x148`).
const D_ZERO: u32 = 0x8201_00F8;
const D_ONE: u32 = 0x8201_0108;
const D_MINUS_ONE: u32 = 0x8201_0100;
const D_TWO: u32 = 0x8201_0110;
const D_INF: u32 = 0x82FB_58C0;
const D_IND: u32 = 0x82FB_58C8;
const HUGE_Y: u32 = 0x82FB_5120;
const SQUARING_LIMIT: u32 = 0x8205_1800;
const SIXTEENTH: u32 = 0x8205_17F0;
const SIXTEEN: u32 = 0x8205_17F8;
const POW_TABLE: u32 = 0x8205_16A0;
const INTEGER_KIND: u32 = 0x82F5_2448;
const COPYSIGN: u32 = 0x82F5_6648;
const FREXP: u32 = 0x82F5_9FB8;
const EXPONENT_OF: u32 = 0x82F5_9EE0;
const WITH_EXPONENT: u32 = 0x82F5_9EB8;
const POW_INFINITE: u32 = 0x82F5_24B8;

/// `sub_824DE400(this, source)`: `source` gets 270 at `+0x28`, 90 at `+0x40`, record `[source]`'s
/// (0xB8 bytes from `this`) single `+0x30` at `+4`, and five singles of `[record+0x20]` (`+0x2C`,
/// `+8`, `+0xA8`, `+0x80`, `+0x50`, all read before any is written) at `+0x14`, `+0x1C`, `+0x24`,
/// `+0x3C`, `+8`; then the tail call [`sfx7::post_kind_levels`]`([0x830CFDEC], source)`.
pub(crate) fn post_record_levels(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, source: u32) -> Result<()> {
    let at = |offset: u32| source.wrapping_add(offset);
    let record = this.wrapping_add(g.u32(source)?.wrapping_mul(0xB8));
    let (wide, narrow) = (fp::load_single(g, DEGREES_270)?, fp::load_single(g, DEGREES_90)?);
    fp::store_single(g, at(0x28), wide)?;
    fp::store_single(g, at(0x40), narrow)?;
    let shape = g.u32(record.wrapping_add(0x20))?;
    let level = fp::load_single(g, record.wrapping_add(0x30))?;
    let manager = g.u32(BUS_MANAGER)?;
    fp::store_single(g, at(4), level)?;
    let mut values = [0.0; 5];
    for (value, from) in values.iter_mut().zip([0x2C, 8, 0xA8, 0x80, 0x50]) {
        *value = fp::load_single(g, shape.wrapping_add(from))?;
    }
    for (value, to) in values.into_iter().zip([0x14, 0x1C, 0x24, 0x3C, 8]) {
        fp::store_single(g, at(to), value)?;
    }
    // `b 0x8248D770`: r4 still holds `source` as the caller passed it.
    call(cpu, g, game, 0x8248_D770, 0, &[u64::from(manager)]).map(drop)
}

/// `sub_824F0E38(this)`: [`sfx7::tick_getter_sounds_28`] (a tail call) once the owner (`+0x10`) is on (`+0x34`).
pub(crate) fn tick_getter_sounds_if_on(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    if g.u8(g.u32(this.wrapping_add(0x10))?.wrapping_add(0x34))? == 0 {
        return Ok(());
    }
    sfx7::tick_getter_sounds_28(cpu, g, game, this)
}

/// `sub_824BCEB0(this, kind, x, lo, hi, mode, count)`: while armed (`+0x1A4`), the object at `+0xC`
/// gets virtual 8 with (7, 0x7FFF). Then, still armed and unless `kind` is 1 or `count` is below 1, a
/// collision (`sub_82486EF0`, row 0x62 of the root's table, 0x8F, 1, 1, the player's vector `+0x30`
/// in the frame at `+0x70`, the level word of `sub_82496C58(root + 0x1D0, 0x62, mode, count, f1 lo,
/// f2 hi, f3 x)`, 0; the frame bytes `+0x57` the owner's idle flag, `+0x5F` and `+0x67` 0). Disarmed.
pub(crate) fn queue_contact_collision(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, kind: u32, mode: u64, count: u64) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let (x, lo, hi) = (cpu.f[1], cpu.f[2], cpu.f[3]);
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let armed = this.wrapping_add(0x1A4);
    if g.u8(armed)? != 0 {
        let object = g.u32(this.wrapping_add(0xC))?;
        if object != 0 {
            let target = g.u32(g.u32(object)?.wrapping_add(8))?;
            call(cpu, g, game, target, FRAME, &[u64::from(object), 7, 0x7FFF])?;
        }
    }
    if g.u8(armed)? == 0 || kind as i32 == 1 || (count as i32) < 1 {
        return g.set_u8(armed, 0);
    }
    let root = g.u32(ROOT)?;
    (cpu.f[1], cpu.f[2], cpu.f[3]) = (lo, hi, x);
    cpu.r[10] = 0;
    let word = call(cpu, g, game, ENTRY_LEVEL_WORD, FRAME, &[u64::from(root.wrapping_add(0x1D0)), 0x62, mode, count])?;
    let idle = owner_idle(g, this)?;
    let player = g.u32(this.wrapping_add(0x20))?;
    g.set_u8(sp.wrapping_add(0x57), u8::from(idle))?;
    let root = g.u32(ROOT)?;
    g.set_u8(sp.wrapping_add(0x67), 0)?;
    g.set_u8(sp.wrapping_add(0x5F), 0)?;
    sfx4::copy_block(g, sp.wrapping_add(0x70), player.wrapping_add(0x30))?;
    call(cpu, g, game, QUEUE_COLLISION, FRAME, &[u64::from(root), 0x62, 0x8F, 1, 1, u64::from(sp.wrapping_add(0x70)), word, 0])?;
    g.set_u8(armed, 0)
}

/// Whether the owner (`[this+0x1C]`) has `+0x48` set and `+0x40` zero.
fn owner_idle(g: &Guest, this: u32) -> Result<bool> {
    let owner = g.u32(this.wrapping_add(0x1C))?;
    Ok(g.u8(owner.wrapping_add(0x48))? != 0 && g.u32(owner.wrapping_add(0x40))? == 0)
}

/// `sub_824BD000(this)`: while the player's speed (`+0x29C`) is above 0 and the cooldown `+0x124`
/// is not: rows `0x71` (player `+0x2CC` or `+0x2A4` set, else `0x5F`) and `[player+0x294]` each get
/// a band (`sub_82497088`, 3 from row 0x8F up; bounds into the frame at `+0x74`/`+0x70` and
/// `+0x7C`/`+0x78`). Unless both are 3, the cooldown restarts from Attrib field `0x27D3C5DC_3282B59D`
/// (a word, as a single), each row gets its level word (`sub_82496C58`, 0 from 0x8F up), and a
/// collision is queued (`sub_82486EF0`; vector `[player]+0x90` at the frame's `+0x80`; bytes `+0x67`
/// the owner's `+0x48`, `+0x57` its idle flag, `+0x5F` 0). Band 2 rows then get a second collision
/// (bands 1, others 3; words scaled by `sub_82496F50`; `+0x5F`, `+0x67` 0). Last, a positive cooldown
/// drops by the player's `+0xDC` held to 1.
pub(crate) fn speed_collisions(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0x110;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let local = |offset: u32| sp.wrapping_add(offset);
    let cooldown = this.wrapping_add(0x124);
    let zero = fp::load_single(g, ZERO)?;
    let player = g.u32(this.wrapping_add(0x20))?;
    let speed = fp::load_single(g, player.wrapping_add(0x29C))?;
    if speed > zero && !(fp::load_single(g, cooldown)? > zero) {
        let first: u32 = if g.u8(player.wrapping_add(0x2CC))? != 0 || g.u8(player.wrapping_add(0x2A4))? != 0 { 0x71 } else { 0x5F };
        let second = g.u32(player.wrapping_add(0x294))?;
        let band = |cpu: &mut Cpu, g: &mut Guest, game: &mut Game, row: u32, (upper, lower): (u32, u32)| -> Result<u64> {
            fp::store_single(g, local(upper), zero)?;
            fp::store_single(g, local(lower), zero)?;
            if row as i32 >= 0x8F {
                return Ok(3);
            }
            cpu.f[1] = speed;
            let r4 = cpu.r[4];
            call(cpu, g, game, ENTRY_BAND, FRAME, &[u64::from(row), r4, u64::from(local(upper)), u64::from(local(lower)), 0])
        };
        let band1 = band(cpu, g, game, first, (0x74, 0x70))?;
        let band2 = band(cpu, g, game, second, (0x7C, 0x78))?;
        if band1 as i32 != 3 || band2 as i32 != 3 {
            collide(cpu, g, game, this, [first, second], [band1, band2], speed, sp)?;
        }
    }
    let left = fp::load_single(g, cooldown)?;
    if left > zero {
        let step = fp::load_single(g, g.u32(this.wrapping_add(0x20))?.wrapping_add(0xDC))?;
        let one = fp::load_single(g, ONE)?;
        let step = if step > one { one } else { step };
        fp::store_single(g, cooldown, fp::sub_single(left, step))?;
    }
    Ok(())
}

/// [`speed_collisions`] once a row has a band below 3.
#[allow(clippy::too_many_arguments)]
fn collide(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, [first, second]: [u32; 2], bands: [u64; 2], speed: f64, sp: u32) -> Result<()> {
    const FRAME: u32 = 0x110;
    let local = |offset: u32| sp.wrapping_add(offset);
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x24))?;
    let restart = g.u32(leaves::field_or_zero(g, game, holder, 0x27D3_C5DC_3282_B59D, 0)?)?;
    fp::store_single(g, this.wrapping_add(0x124), fp::word_to_single(restart))?;
    let mut words = [0u64; 2];
    for (k, (row, other, (upper, lower))) in [(first, second, (0x74, 0x70)), (second, first, (0x7C, 0x78))].into_iter().enumerate() {
        if row as i32 >= 0x8F {
            continue;
        }
        let root = g.u32(ROOT)?;
        (cpu.f[1], cpu.f[2], cpu.f[3]) = (fp::load_single(g, local(upper))?, fp::load_single(g, local(lower))?, speed);
        cpu.r[10] = 0;
        words[k] = call(cpu, g, game, ENTRY_LEVEL_WORD, FRAME, &[u64::from(root.wrapping_add(0x1D0)), u64::from(row), u64::from(other), bands[k]])?;
    }
    let owner = g.u32(this.wrapping_add(0x1C))?;
    let on = g.u8(owner.wrapping_add(0x48))?;
    let idle = owner_idle(g, this)?;
    let player = g.u32(this.wrapping_add(0x20))?;
    g.set_u8(local(0x67), on)?;
    let root = g.u32(ROOT)?;
    g.set_u8(local(0x57), u8::from(idle))?;
    g.set_u8(local(0x5F), 0)?;
    sfx4::copy_block(g, local(0x80), player.wrapping_add(0x90))?;
    let rows = [u64::from(first), u64::from(second)];
    call(cpu, g, game, QUEUE_COLLISION, FRAME, &[u64::from(root), rows[0], rows[1], bands[0], bands[1], u64::from(local(0x80)), words[0], words[1]])?;
    let edged = bands.map(|band| if band as i32 == 2 { 1u64 } else { 3 });
    if edged == [3, 3] {
        return Ok(());
    }
    let mut scaled = [0u64; 2];
    for (k, row) in [first, second].into_iter().enumerate() {
        call(cpu, g, game, ENTRY_LEVEL, FRAME, &[u64::from(row), 0])?;
        scaled[k] = u64::from(fp::fctiwz_low_word(fp::mul_single(cpu.f[1], fp::word_to_single(words[k] as u32))));
    }
    let idle = owner_idle(g, this)?;
    let player = g.u32(this.wrapping_add(0x20))?;
    let root = g.u32(ROOT)?;
    g.set_u8(local(0x5F), 0)?;
    g.set_u8(local(0x57), u8::from(idle))?;
    g.set_u8(local(0x67), 0)?;
    sfx4::copy_block(g, local(0x80), player.wrapping_add(0x90))?;
    call(cpu, g, game, QUEUE_COLLISION, FRAME, &[u64::from(root), rows[0], rows[1], edged[0], edged[1], u64::from(local(0x80)), scaled[0], scaled[1]]).map(drop)
}

/// The params block a splice group starts with, at `at`: `{0, 1, 0, level, 1, 1}`.
fn splice_params(g: &mut Guest, at: u32, level: f64) -> Result<()> {
    let (one, zero) = (fp::load_single(g, ONE)?, fp::load_single(g, ZERO)?);
    for (offset, value) in [(0xC, level), (4, one), (8, zero), (0x10, one), (0x14, one), (0, zero)] {
        fp::store_single(g, at.wrapping_add(offset), value)?;
    }
    Ok(())
}

/// Start `group` (`sub_82975A60`): source byte 0 at `sp+0x50`, the params at `params`.
fn start_voices(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, group: u64, sp: u32, params: u32, frame: u32) -> Result<()> {
    g.set_u8(sp.wrapping_add(0x50), 0)?;
    call(cpu, g, game, START_VOICES, frame, &[group, u64::from(sp.wrapping_add(0x50)), u64::from(params)]).map(drop)
}

/// A pair's set-0 group at `+0x28` (the groups at `+0x28` and `+0x2C` freed first): bus module of
/// the word at `sub_824B7A98`'s field of the cache's `+0x8C`, value the word at `sub_824B7BA0`'s
/// field of `+0x70` (read only once the group is allocated), params at `params` with the owner's
/// level, started.
fn first_splice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, sp: u32, params: u32, frame: u32) -> Result<()> {
    sounds::free_slot(cpu, g, game, this.wrapping_add(0x28), frame)?;
    sounds::free_slot(cpu, g, game, this.wrapping_add(0x2C), frame)?;
    let level = fp::load_single(g, g.u32(this.wrapping_add(0x10))?.wrapping_add(0x3C))?;
    let configure = g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))?;
    let manager = g.u32(BUS_MANAGER)?;
    splice_params(g, params, level)?;
    let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x8C))?;
    let field = call(cpu, g, game, 0x824B_7A98, frame, &[u64::from(holder)])? as u32;
    let word = g.u32(field)?;
    let bus = call(cpu, g, game, BUS_MODULE, frame, &[u64::from(manager), u64::from(word), u64::from(configure)])?;
    let heap = g.u32(VOICE_HEAP)?;
    let block = call(cpu, g, game, ALLOC_FLAGGED, frame, &[0x5C, u64::from(heap), SPLICE, 0])?;
    let group = if block as u32 != 0 {
        let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x70))?;
        let field = call(cpu, g, game, 0x824B_7BA0, frame, &[u64::from(holder)])? as u32;
        let value = g.u32(field)?;
        call(cpu, g, game, START_GROUP, frame, &[block, 0, u64::from(value), bus])?
    } else {
        0
    };
    g.set_u32(this.wrapping_add(0x28), group as u32)?;
    start_voices(cpu, g, game, group, sp, params, frame)
}

/// A group from entry `index` of the table at `0x8302D6E8`, kept at `slot`: its set and value come
/// from `sub_824972B0(index, flag, kind_at, word_at)` (both frame words zeroed first, `kind_at`
/// first; the set is the kind's low byte, signed), its bus module from `sub_82497BF8(index, 0,
/// 0x8F)` (the index read again from `reload` when given); started like [`first_splice`]'s.
#[allow(clippy::too_many_arguments)]
fn table_splice(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32, slot: u32, index: u32, flag: u64, (kind_at, word_at): (u32, u32), reload: Option<u32>, sp: u32, params: u32, frame: u32) -> Result<()> {
    g.set_u32(kind_at, 0)?;
    g.set_u32(word_at, 0)?;
    call(cpu, g, game, TABLE_ENTRY_WORD, frame, &[u64::from(index), flag, u64::from(kind_at), u64::from(word_at)])?;
    let index = match reload {
        Some(at) => g.u32(at)?,
        None => index,
    };
    let word = call(cpu, g, game, SURFACE_WORD, frame, &[u64::from(index), 0, 0x8F])?;
    let configure = g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))?;
    let manager = g.u32(BUS_MANAGER)?;
    let bus = call(cpu, g, game, BUS_MODULE, frame, &[u64::from(manager), word, u64::from(configure)])?;
    let heap = g.u32(VOICE_HEAP)?;
    let block = call(cpu, g, game, ALLOC_FLAGGED, frame, &[0x5C, u64::from(heap), SPLICE, 0])?;
    let group = if block as u32 != 0 {
        let set = g.u32(kind_at)? as u8 as i8 as i64 as u64;
        let value = g.u32(word_at)?;
        call(cpu, g, game, START_GROUP, frame, &[block, set, u64::from(value), bus])?
    } else {
        0
    };
    g.set_u32(this.wrapping_add(slot), group as u32)?;
    start_voices(cpu, g, game, group, sp, params, frame)
}

/// `sub_824EC670(this)`: when the player's `+0x2F8` turns on (state `+0x25` 0): [`first_splice`],
/// then for the player's row `+0x2FC` (below 0x8F, kept at `+0x34`) a [`table_splice`] at `+0x2C`
/// (flag 1); state 1. When it turns off: the group at `+0x30` freed and, for row `[+0x34]`, a
/// [`table_splice`] there (flag 0); state 0. Params at the frame's `+0x60`.
pub(crate) fn switch_table_splices_25(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (params, state) = (sp.wrapping_add(0x60), this.wrapping_add(0x25));
    let on = g.u8(g.u32(this.wrapping_add(0x20))?.wrapping_add(0x2F8))? != 0;
    if g.u8(state)? == 0 {
        if !on {
            return Ok(());
        }
        first_splice(cpu, g, game, this, sp, params, FRAME)?;
        let index = g.u32(g.u32(this.wrapping_add(0x20))?.wrapping_add(0x2FC))?;
        if index != 0x8F {
            table_splice(cpu, g, game, this, 0x2C, index, 1, (sp.wrapping_add(0x54), sp.wrapping_add(0x58)), None, sp, params, FRAME)?;
        }
        g.set_u32(this.wrapping_add(0x34), index)?;
        return g.set_u8(state, 1);
    }
    if on {
        return Ok(());
    }
    sounds::free_slot(cpu, g, game, this.wrapping_add(0x30), FRAME)?;
    let level = fp::load_single(g, g.u32(this.wrapping_add(0x10))?.wrapping_add(0x3C))?;
    let index = g.u32(this.wrapping_add(0x34))?;
    splice_params(g, params, level)?;
    if index != 0x8F {
        table_splice(cpu, g, game, this, 0x30, index, 0, (sp.wrapping_add(0x58), sp.wrapping_add(0x54)), Some(this.wrapping_add(0x34)), sp, params, FRAME)?;
    }
    g.set_u8(state, 0)
}

/// `sub_824EC958(this)`: unless the root's `+0x3E5` is set, as [`switch_table_splices_25`] with
/// state `+0x26`, the player's `+0x2E9`, params at the frame's `+0x70`, and the row read from the
/// player's collection (`sub_824B52A0(sp+0x60, [player+0x2F0])`, its data's `+0x168`; none without
/// a collection) on both turns, the collection released at the end.
pub(crate) fn switch_table_splices_26(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xD0;
    if g.u8(g.u32(ROOT)?.wrapping_add(0x3E5))? != 0 {
        return Ok(());
    }
    let sp = (cpu.r[1] as u32).wrapping_sub(FRAME);
    let (params, reference, state) = (sp.wrapping_add(0x70), sp.wrapping_add(0x60), this.wrapping_add(0x26));
    let on = g.u8(g.u32(this.wrapping_add(0x20))?.wrapping_add(0x2E9))? != 0;
    let turning_on = g.u8(state)? == 0;
    if turning_on {
        if !on {
            return Ok(());
        }
        first_splice(cpu, g, game, this, sp, params, FRAME)?;
    } else {
        if on {
            return Ok(());
        }
        sounds::free_slot(cpu, g, game, this.wrapping_add(0x30), FRAME)?;
        let level = fp::load_single(g, g.u32(this.wrapping_add(0x10))?.wrapping_add(0x3C))?;
        splice_params(g, params, level)?;
    }
    let key = g.u64(g.u32(this.wrapping_add(0x20))?.wrapping_add(0x2F0))?;
    call(cpu, g, game, BIND, FRAME, &[u64::from(reference), key])?;
    let bound = g.u32(reference)?;
    if bound != 0 {
        let index = g.u32(g.u32(reference.wrapping_add(4))?.wrapping_add(0x168))?;
        if index != 0x8F {
            let (slot, flag, frame_words) = if turning_on { (0x2C, 1, (0x54, 0x58)) } else { (0x30, 0, (0x58, 0x54)) };
            let words = (sp.wrapping_add(frame_words.0), sp.wrapping_add(frame_words.1));
            table_splice(cpu, g, game, this, slot, index, flag, words, None, sp, params, FRAME)?;
        }
    }
    g.set_u8(state, u8::from(turning_on))?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, FRAME, &[u64::from(bound)])?;
    }
    Ok(())
}

/// Whether the getter `getter` (a field of the frame reference at `+0x50`) reads a set byte in the
/// root's collection (class `0x11A63187_8B239355`, key `[root+0x238]`) when the root's `+0x234` is
/// set; the collection is released.
fn root_flag(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, getter: u32, frame: u32) -> Result<bool> {
    let root = g.u32(ROOT)?;
    if g.u8(root.wrapping_add(0x234))? == 0 {
        return Ok(false);
    }
    let local = (cpu.r[1] as u32).wrapping_sub(frame).wrapping_add(0x50);
    let key = g.u64(root.wrapping_add(0x238))?;
    let collection = call(cpu, g, game, COLLECTION_OF, frame, &[0x11A6_3187_8B23_9355, key])?;
    call(cpu, g, game, INSTANCE_REF, frame, &[u64::from(local), collection])?;
    let flag = call(cpu, g, game, getter, frame, &[u64::from(local)])?;
    let set = g.u8(flag as u32)? != 0;
    let bound = g.u32(local)?;
    if bound != 0 {
        call(cpu, g, game, RELEASE_COLLECTION, frame, &[u64::from(bound)])?;
    }
    Ok(set)
}

/// `sub_824DD408(this)`: while the owner (`+0x1C`) is on (`+0x48`): a missing block at `+0x24` is
/// made (`sub_828E2730(0x5C)`, set up by `sub_824B0080` with the words of fields
/// `0x32F9111C_BF746F34`, `0xE4BC6FE0_30A553C4` and `0x1F11951C_2AF58CC7` of the cache's `+0x44`,
/// the root flag of `sub_82484460`, the owner's idle flag and its `+0x48`; 0 when the allocation
/// fails). The block at `+0x28` is wanted while the root's `+0x424` is not 7, or while the world's
/// record (`[0x83083C38] + 0x2F070`) has bit 0x04000000 of `+0x60` set with `sub_8279E180(world)`
/// clear and its single `+0` below 1: then made when missing (`sub_828E2730(0x40)`, set up by
/// `sub_824AF368` with virtual 0x3C(3) and the root's `+0x424` - 7), otherwise freed (callbacks run
/// with `sub_828E2C78`, `sub_828E27B0`).
pub(crate) fn refresh_blocks_24_28(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, this: u32) -> Result<()> {
    const FRAME: u32 = 0xC0;
    if g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))? == 0 {
        return Ok(());
    }
    if g.u32(this.wrapping_add(0x24))? == 0 {
        let flagged = root_flag(cpu, g, game, 0x8248_4460, FRAME)?;
        let idle = owner_idle(g, this)?;
        let on = g.u8(g.u32(this.wrapping_add(0x1C))?.wrapping_add(0x48))?;
        let block = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x5C])?;
        let made = if block as u32 != 0 {
            let word = |g: &Guest, game: &Game, key: u64| -> Result<u32> {
                let holder = g.u32(g.u32(ATTRIB_CACHE)?.wrapping_add(0x44))?;
                g.u32(leaves::field_or_zero(g, game, holder, key, 0)?)
            };
            let (a, b, c) = (word(g, game, 0x1F11_951C_2AF5_8CC7)?, word(g, game, 0xE4BC_6FE0_30A5_53C4)?, word(g, game, 0x32F9_111C_BF74_6F34)?);
            let args = [block, u64::from(c), u64::from(b), u64::from(a), u64::from(flagged), u64::from(idle), u64::from(on)];
            call(cpu, g, game, 0x824B_0080, FRAME, &args)?
        } else {
            0
        };
        g.set_u32(this.wrapping_add(0x24), made as u32)?;
    }
    let world = g.u32(0x8308_3C38)?;
    let record = world.wrapping_add(0x2F070);
    let mut waiting = false;
    if g.u32(record.wrapping_add(0x60))? & 0x0400_0000 != 0 {
        waiting = call(cpu, g, game, 0x8279_E180, FRAME, &[u64::from(world)])? as u8 == 0;
    }
    let mode = |g: &Guest| -> Result<u32> { g.u32(g.u32(ROOT)?.wrapping_add(0x424)) };
    let busy = mode(g)? != 7;
    let block = this.wrapping_add(0x28);
    if (waiting && fp::load_single(g, record)? < fp::load_single(g, ONE)?) || busy {
        if g.u32(block)? != 0 {
            return Ok(());
        }
        let level = sounds::ask(cpu, g, game, this, 0x3C, 3, FRAME)?;
        let mode = mode(g)?;
        let made = call(cpu, g, game, CSIS_ALLOC, FRAME, &[0x40])?;
        let made = if made as u32 != 0 { call(cpu, g, game, 0x824A_F368, FRAME, &[made, level, u64::from(mode).wrapping_sub(7)])? } else { 0 };
        return g.set_u32(block, made as u32);
    }
    let made = g.u32(block)?;
    if made == 0 {
        return Ok(());
    }
    let callbacks = g.u32(made)?;
    if callbacks != 0 {
        call(cpu, g, game, RUN_CALLBACKS, FRAME, &[u64::from(callbacks)])?;
    }
    call(cpu, g, game, CSIS_FREE, FRAME, &[u64::from(made)])?;
    g.set_u32(block, 0)
}

/// `sub_82F52448(value)`: its integer kind (0 none, 1 odd, 2 even).
fn integer_kind(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, value: f64) -> Result<u32> {
    cpu.f[1] = value;
    Ok(call(cpu, g, game, INTEGER_KIND, POW_FRAME, &[])? as u32)
}

const POW_FRAME: u32 = 0xB0;

/// `sub_82F52640(x, y)`: the C runtime's `pow`. Spills `x` and `y` at `sp+0x10` / `sp+0x18` (the
/// caller's frame), as the original does; every special case decided by the original's own tests
/// (`fcmpu` against the pool's 0.0, the spills' exponent halfwords, `sub_82F52448`); the rest by
/// squaring for small positive integral powers of an integral `x`, else through the 16-step log2
/// and exp2 tables, scaled back with `sub_82F59EB8`. Multiply-adds are fused (`mul_add`), as the
/// interpreter runs `fmadd`; `fctid` rounds to nearest even (FPSCR RN 0, as `sub_82F52448` assumes).
pub(crate) fn pow(cpu: &mut Cpu, g: &mut Guest, game: &mut Game) -> Result<f64> {
    let (x, y) = (cpu.f[1], cpu.f[2]);
    let caller = cpu.r[1] as u32;
    g.set_u64(caller.wrapping_add(0x10), x.to_bits())?;
    g.set_u64(caller.wrapping_add(0x18), y.to_bits())?;
    let zero = fp::load_double(g, D_ZERO)?;
    if y == zero {
        return fp::load_double(g, D_ONE);
    }
    if x == zero {
        let kind = integer_kind(cpu, g, game, y)?;
        if y < zero {
            let inf = fp::load_double(g, D_INF)?;
            if kind != 1 {
                return Ok(inf);
            }
            (cpu.f[1], cpu.f[2]) = (inf, x);
            call(cpu, g, game, COPYSIGN, POW_FRAME, &[])?;
            return Ok(cpu.f[1]);
        }
        if y > zero {
            return Ok(if kind == 1 { x } else { zero });
        }
    }
    let (high_x, high_y) = (g.u16(caller.wrapping_add(0x10))?, g.u16(caller.wrapping_add(0x18))?);
    if high_x & 0x7FF0 == 0x7FF0 || high_y & 0x7FF0 == 0x7FF0 {
        return pow_special(cpu, g, game, x, y, caller, high_x, high_y);
    }
    let one = fp::load_double(g, D_ONE)?;
    let (mut base, mut sign) = (x, one);
    if x < zero {
        match integer_kind(cpu, g, game, y)? {
            1 => sign = fp::load_double(g, D_MINUS_ONE)?,
            2 => {}
            _ => return fp::load_double(g, D_IND),
        }
        base = fp::neg_double(base);
    }
    if fp::abs_double(y) > fp::load_double(g, HUGE_Y)? {
        if y < zero {
            base = one / base;
        }
        return if base > one {
            Ok(fp::load_double(g, D_INF)? * sign)
        } else if base < one {
            Ok(sign * zero)
        } else {
            Ok(sign)
        };
    }
    let exponent_at = caller.wrapping_sub(POW_FRAME).wrapping_add(0x50);
    cpu.f[1] = base;
    let r3 = cpu.r[3];
    call(cpu, g, game, FREXP, POW_FRAME, &[r3, u64::from(exponent_at)])?;
    let mut m = cpu.f[1];
    if !(y > fp::load_double(g, SQUARING_LIMIT)?) && integer_kind(cpu, g, game, base)? != 0 && integer_kind(cpu, g, game, y)? != 0 && y > zero {
        let e = g.u32(exponent_at)?;
        let n = fp::fctiwz_low_word(y);
        let total = i64::from(n as i32).wrapping_mul(i64::from(e as i32)) as u64;
        let mut product = one;
        let mut k = n;
        if k != 0 {
            loop {
                if k & 1 != 0 {
                    product *= m;
                }
                k = ((k as i32) >> 1) as u32;
                m *= m;
                if k == 0 {
                    break;
                }
            }
        }
        cpu.f[1] = product;
        let shift = call(cpu, g, game, EXPONENT_OF, POW_FRAME, &[])?.wrapping_add(total);
        if shift as i32 > 0xA00 {
            return Ok((fp::load_double(g, D_INF)? * product) * sign);
        }
        if (shift as i32) < -0x9FD {
            return Ok((product * sign) * zero);
        }
        return pow_scale(cpu, g, game, product, shift, sign, zero);
    }
    let table = |g: &Guest, offset: u32| fp::load_double(g, POW_TABLE.wrapping_add(offset));
    let mut index: u32 = if m > table(g, 0x48)? { 1 } else { 9 };
    if !(m > table(g, 0x20 + 8 * index)?) {
        index += 4;
    }
    if !(m > table(g, 0x10 + 8 * index)?) {
        index += 2;
    }
    let sixteen_e = g.u32(exponent_at)? << 4;
    let ahead = sixteen_e.wrapping_sub(index);
    let distance = if (ahead as i32) < 0 { index.wrapping_sub(sixteen_e) } else { ahead };
    let sixteenth = fp::load_double(g, SIXTEENTH)?;
    // log2(base) as `high` (a multiple of 1/16, or all of it near 1) plus `low`.
    let (high, low) = if distance as i32 == 1 {
        let natural = crate::mathlib::log(g, base)?; // bl 0x82f54ed8
        (natural * table(g, 0xD8)?, zero)
    } else {
        let a = table(g, 8 + 8 * index)?;
        let b = table(g, 0x90 + 8 * ((index + 1) >> 1))?;
        let high = fp::fcfid(i64::from(ahead as i32)) * sixteenth;
        let z = (((m - a) - b) / (a + m)) * fp::load_double(g, D_TWO)?;
        let z2 = z * z;
        let linear = z * table(g, 0xE0)?;
        let s = z2.mul_add(table(g, 0x100)?, table(g, 0xF8)?);
        let s = s.mul_add(z2, table(g, 0xF0)?);
        let s = s.mul_add(z2, table(g, 0xE8)?);
        let s = (s * z2) * z;
        (high, s.mul_add(table(g, 0xD8)?, linear) + z)
    };
    let sixteen = fp::load_double(g, SIXTEEN)?;
    let round16 = |v: f64| fp::fcfid(fp::fctid(v * sixteen)) * sixteenth;
    let low_y = low * y;
    let y1 = round16(y);
    let w = (y - y1).mul_add(high, low_y);
    let p = round16(w);
    let whole = y1.mul_add(high, p);
    let w = w - p;
    let q = round16(whole);
    let mut frac = (whole - q) + w;
    let r = round16(frac);
    let steps = (q + r) * sixteen;
    frac -= r;
    if steps > table(g, 0x140)? {
        return Ok(fp::load_double(g, D_INF)? * sign);
    }
    if steps < table(g, 0x148)? {
        return Ok(sign * zero);
    }
    let mut whole_steps = fp::fctiwz_low_word(steps);
    if frac > zero {
        whole_steps = whole_steps.wrapping_add(1);
        frac -= sixteenth;
    }
    // srawi 4 ; addze (a division toward zero) plus 1 when non-negative.
    let shift = i64::from(u8::from((whole_steps as i32) >= 0)) + i64::from((whole_steps as i32) / 16);
    let j = ((shift as u32) << 4).wrapping_sub(whole_steps);
    let poly = frac.mul_add(table(g, 0x138)?, table(g, 0x130)?);
    let poly = poly.mul_add(frac, table(g, 0x128)?);
    let poly = poly.mul_add(frac, table(g, 0x120)?);
    let poly = poly.mul_add(frac, table(g, 0x118)?);
    let poly = poly.mul_add(frac, table(g, 0x110)?);
    let poly = poly.mul_add(frac, table(g, 0x108)?);
    let value = poly.mul_add(frac, one) * table(g, 8u32.wrapping_add(j << 3))?;
    cpu.f[1] = value;
    let shift = call(cpu, g, game, EXPONENT_OF, POW_FRAME, &[])?.wrapping_add(shift as u64);
    pow_scale(cpu, g, game, value, shift, sign, zero)
}

/// `pow`'s last step (`0x82F52A74`): ±inf above exponent 0x400, ±0 below -0x3FD, else `value` with
/// its exponent set from `shift` (`sub_82F59EB8`), times `sign`.
fn pow_scale(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, value: f64, shift: u64, sign: f64, zero: f64) -> Result<f64> {
    if shift as i32 > 0x400 {
        return Ok(fp::load_double(g, D_INF)? * sign);
    }
    if (shift as i32) < -0x3FD {
        return Ok(sign * zero);
    }
    cpu.f[1] = value;
    let r3 = cpu.r[3];
    call(cpu, g, game, WITH_EXPONENT, POW_FRAME, &[r3, shift])?;
    Ok(cpu.f[1] * sign)
}

/// `pow` with an exponent field of all ones in `x` or `y`: a NaN in either (by the spilled words, as
/// the original tests them) gives `x + y`; otherwise `sub_82F524B8` writes the answer to the frame's
/// `+0x58`, read back.
#[allow(clippy::too_many_arguments)]
fn pow_special(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, x: f64, y: f64, caller: u32, high_x: u16, high_y: u16) -> Result<f64> {
    let word = |g: &Guest, offset: u32| g.u32(caller.wrapping_add(offset));
    let (top_x, top_y) = (high_x & 0x7FF8, high_y & 0x7FF8);
    let nan = (top_x == 0x7FF0 && (word(g, 0x10)? & 0x7_FFFF != 0 || word(g, 0x14)? != 0))
        || (top_y == 0x7FF0 && (word(g, 0x18)? & 0x7_FFFF != 0 || word(g, 0x1C)? != 0))
        || top_x == 0x7FF8
        || top_y == 0x7FF8;
    if nan {
        return Ok(x + y);
    }
    let out = caller.wrapping_sub(POW_FRAME).wrapping_add(0x58);
    (cpu.f[1], cpu.f[2]) = (x, y);
    let (r3, r4) = (cpu.r[3], cpu.r[4]);
    call(cpu, g, game, POW_INFINITE, POW_FRAME, &[r3, r4, u64::from(out)])?;
    fp::load_double(g, out)
}
