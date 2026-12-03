//! The audio game side, ported function by function: each [`Port`] replaces the original at its
//! guest address. The interpreter reaches a port as a hook ([`crate::game`]) until every caller is
//! ported too; `SKATE_AUDIO_SHADOW` runs the original beside each port and requires the same bytes
//! and return registers ([`crate::shadow`]).
//!
//! A port reads its arguments from the caller's registers (`r3`.., `f1`..) and writes its result
//! back the way the original does. [`Returns`] says which result registers a caller may read.

use crate::game::Game;
use crate::ppc::Cpu;
use crate::{Guest, Result, mem, mixmap::controller};

mod banks;
mod boot;
mod crt;
mod csis;
mod dmix;
mod grains;
mod heaps;
mod leaves;
mod nodes;
mod objects;
mod sfx;
mod sfx2;
mod sfx3;
mod sfx4;
mod sfx5;
mod sfx6;
mod sfx7;
mod sfx8;
mod sfx9;
mod sfx10;
mod sfx11;
mod sfx12;
mod sfx13;
mod sfx14;
mod sfx15;
mod sfx16;
mod sfx17;
mod sfx18;
mod sfx19;
mod sfx20;
mod sfx21;
mod sfx22;
mod sfx23;
mod sfx24;
mod sfx25;
mod sfx26;
mod sfx27;
mod sfx28;
mod sounds;
mod spatial;

/// The registers a port hands back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Returns {
    Nothing,
    /// A word in `r3`; its low 32 bits are the value (the high half is whatever the original's
    /// 64-bit arithmetic left there, which no caller reads).
    R3,
    /// A doubleword in `r3`, all 64 bits.
    D3,
    /// A float in `f1`, by its bits.
    F1,
    /// A vector in `v1`.
    V1,
}

impl Returns {
    pub(crate) fn of(self, cpu: &Cpu) -> u64 {
        match self {
            Returns::Nothing => 0,
            Returns::R3 => cpu.r[3] & 0xFFFF_FFFF,
            Returns::D3 => cpu.r[3],
            Returns::F1 => cpu.f[1].to_bits(),
            // The vector's low half: enough to tell two results apart.
            Returns::V1 => cpu.v[1] as u64 ^ (cpu.v[1] >> 64) as u64,
        }
    }
}

/// One ported function.
pub(crate) struct Port {
    pub at: u32,
    pub run: fn(&mut Cpu, &mut Guest, &mut Game) -> Result<()>,
    pub returns: Returns,
}

const fn port(at: u32, run: fn(&mut Cpu, &mut Guest, &mut Game) -> Result<()>, returns: Returns) -> Port {
    Port { at, run, returns }
}

fn r(cpu: &Cpu, i: usize) -> u32 {
    cpu.r[i] as u32
}

/// Call `target` the way a port's original does: `args` in r3.., the callee's frame below the
/// original's own `frame` bytes (so whatever the callee spills into its caller's frame lands where
/// it did). Returns r3; the other result registers stay in `cpu`.
pub(crate) fn call(cpu: &mut Cpu, g: &mut Guest, game: &mut Game, target: u32, frame: u32, args: &[u64]) -> Result<u64> {
    let sp = cpu.r[1];
    cpu.r[1] = sp.wrapping_sub(u64::from(frame));
    cpu.r[3..3 + args.len()].copy_from_slice(args);
    let result = game.call(cpu, g, target);
    cpu.r[1] = sp;
    result.map(|()| cpu.r[3])
}

/// `sub_82B328E8`'s messages 1 to 4 ([`sfx3::system_message`]), for [`crate::device::sndplayer_configure`].
pub(crate) fn sndplayer_message(g: &mut Guest, this: u32, message: u32, data: u32) -> Result<()> {
    sfx3::system_message(g, this, message, data)
}

/// Every port, sorted by address.
pub(crate) static PORTS: &[Port] = &[
    // `sub_82380948(this, player)`: replace the held event player, retiring the old one.
    port(0x8238_0948, |c, g, game| { let (this, player) = (c.r[3], c.r[4]); sounds::set_event_player(c, g, game, this, player) }, Returns::D3),
    // `sub_82382840`: the 64-bit FNV-1 hash of a string into `out`.
    port(0x8238_2840, |c, g, _| sounds::fnv1_64(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_82382930`: copy-construct a 0x9C-byte record.
    port(0x8238_2930, |c, g, game| sounds::copy_construct_9c(c, g, game), Returns::D3),
    // `sub_823D0F58(arg, bound)`: tail-call `[bound]` with `([bound+4], arg)`.
    port(0x823D_0F58, |c, g, game| sounds::call_bound(c, g, game), Returns::Nothing),
    // `sub_823D0F70(this, size, flags)`: allocate from the board singleton's EASTL allocator.
    port(0x823D_0F70, |c, g, game| sounds::eastl_alloc(c, g, game), Returns::R3),
    // `sub_8242D6D8(pool, block)`: count `+4` down; a block inside `[+0x10, +0x14)` goes on the free list `+0`, any other to the current heap.
    port(0x8242_D6D8, |c, g, game| { let (pool, block_raw) = (r(c, 3), c.r[4]); let block = block_raw as u32; let low = g.u32(pool.wrapping_add(0x10))?; let count = g.u32(pool.wrapping_add(4))?.wrapping_sub(1); g.set_u32(pool.wrapping_add(4), count)?; if block >= low && block < g.u32(pool.wrapping_add(0x14))? { let head = g.u32(pool)?; g.set_u32(block, head)?; return g.set_u32(pool, block); } let heap = call(c, g, game, 0x828A_AF88, 0x60, &[])?; let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?; call(c, g, game, free, 0x60, &[heap, block_raw, 0])?; Ok(()) }, Returns::Nothing),
    // `sub_824344F0`: take a block from a pool (its free list, else its allocator); live count and high-water mark.
    port(0x8243_44F0, |c, g, game| boot::pool_take(c, g, game), Returns::D3),
    // `sub_8244D168(ref)`: release the counted object `[ref]`, destroying it at 0.
    port(0x8244_D168, |c, g, game| sfx23::release_ref(c, g, game), Returns::Nothing),
    // `sub_8244D9A0(this, text)`: assign a C string to an EASTL string.
    port(0x8244_D9A0, |c, g, game| sounds::string_assign(c, g, game), Returns::D3),
    // `sub_82453028(this, first, last)`: append a byte range to an EASTL string, growing it when needed.
    port(0x8245_3028, |c, g, game| sounds::string_append_range(c, g, game), Returns::D3),
    // `sub_824531C8`: the four-lane sine.
    port(0x8245_31C8, |c, g, _| sounds::sine_registers(c, g), Returns::V1),
    // `sub_82453298`: the vector acos, `v1` in and out.
    port(0x8245_3298, |c, _, _| Ok(c.v[1] = unsafe { std::mem::transmute(crate::mixmap::inputs::acos(std::mem::transmute(c.v[1]))) }), Returns::V1),
    // `sub_824581C0`: a counted reference to a collection of class `0x91BC_A669_3EFC_9AA7`.
    port(0x8245_81C0, |c, g, game| leaves::bind(g, game, r(c, 3), 0x91BC_A669_3EFC_9AA7, c.r[4]), Returns::R3),
    // `sub_82458280`: field `0x337C_F781_F31C_8877` of the collection `[r3]`, or the zero block.
    port(0x8245_8280, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x337C_F781_F31C_8877, 0)?)), Returns::R3),
    // `sub_8245F120`: a counted reference to a collection of class `0x6918_4699_84A8_C596`.
    port(0x8245_F120, |c, g, game| leaves::bind(g, game, r(c, 3), 0x6918_4699_84A8_C596, c.r[4]), Returns::R3),
    // `sub_824639E8`: field `0x02B8_28CC_DB47_85E4` of the collection `[r3]`, or the zero block.
    port(0x8246_39E8, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x02B8_28CC_DB47_85E4, 0)?)), Returns::R3),
    // `sub_82473930`: the vector cosine, `v1` in and out (lane-wise).
    port(0x8247_3930, |c, g, _| { let x: [u32; 4] = unsafe { std::mem::transmute(c.v[1]) }; c.v[1] = unsafe { std::mem::transmute(crate::grain::fss::cosine4(g, x)?) }; Ok(()) }, Returns::V1),
    // `sub_82476158`: the next emitter overlapping an octree query.
    port(0x8247_6158, |c, g, _| Ok(c.r[3] = u64::from(spatial::next_overlap(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_82480EF0(this, first, last)`: append a byte range to an EASTL string, growing it when needed; this.
    port(0x8248_0EF0, |c, g, game| sfx24::append_range(c, g, game), Returns::D3),
    // `sub_82481A10`: construct: vtable, hashed name at +4, owner at +8, critical section at +0x10, +0x30 cleared; this.
    port(0x8248_1A10, |c, g, game| { let (this, name, owner) = (c.r[3], c.r[4], r(c, 5)); Ok(c.r[3] = sfx16::construct_named(c, g, game, this, name, owner)?) }, Returns::D3),
    // `sub_82481A98`: the locked message pump and its counter.
    port(0x8248_1A98, |c, g, game| { let this = r(c, 3); sounds::pump_locked(c, g, game, this) }, Returns::Nothing),
    // `sub_82481B08`: a system's shared block, made on first use.
    port(0x8248_1B08, |c, g, game| { let system = r(c, 3); let block = sfx2::shared_block(c, g, game, system)?; Ok(c.r[3] = u64::from(block)) }, Returns::R3),
    // `sub_82481BE0`: register a scheduler instance; 0, or -1 when its pool failed.
    port(0x8248_1BE0, |c, g, game| { let status = crate::grain::player::register_instance(g, &mut *game.device, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7), r(c, 8), c.r[9] as u8)?; Ok(c.r[3] = if status & 0xFF == 0 { 0 } else { u64::MAX }) }, Returns::D3),
    // `sub_82481CE0(this)`: an output-format record (96000 Hz, `boot::FIELDS_82481CE0`).
    port(0x8248_1CE0, |c, g, _| boot::plain_fields(c, g, boot::FIELDS_82481CE0), Returns::D3),
    // `sub_82481D80`: zero 0x84 bytes.
    port(0x8248_1D80, |c, g, _| g.fill(r(c, 3), 0, 0x84), Returns::Nothing),
    // `sub_82481E10`: a piecewise-linear curve.
    port(0x8248_1E10, |c, g, _| Ok(c.f[1] = leaves::curve(g, r(c, 3), r(c, 4), r(c, 5), c.f[1])?), Returns::F1),
    // `sub_82481EC0`: bind a fixed collection.
    port(0x8248_1EC0, |c, g, game| objects::bind_fixed(g, game, r(c, 3)), Returns::Nothing),
    // `sub_82481F20`: how many entries a list field holds.
    port(0x8248_1F20, |c, g, game| { let slot = r(c, 3); Ok(c.r[3] = sounds::count_named(c, g, game, slot)?) }, Returns::R3),
    // `sub_82481F90`: a speech line's timing element.
    port(0x8248_1F90, |c, g, game| { let reference = r(c, 3); Ok(c.r[3] = u64::from(sounds::speech_timing(c, g, game, reference)?)) }, Returns::R3),
    // `sub_82481FE8`: add a scripted speech line (id, name, and the hash of the upper-cased "SPEECH_SCRIPTED_" + name less its last four characters), count up.
    port(0x8248_1FE8, |c, g, game| { let (this, id, name) = (r(c, 3), r(c, 4), r(c, 5)); sfx13::add_scripted_speech(c, g, game, this, id, name) }, Returns::Nothing),
    // `sub_82482130`: deal the next deck record.
    port(0x8248_2130, |c, g, game| { let (this, a, b, d) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); sounds::deal_record(c, g, game, this, a, b, d) }, Returns::Nothing),
    // `sub_824821C0`: shuffle the 12-byte records.
    port(0x8248_21C0, |c, g, game| { let this = r(c, 3); sounds::shuffle_records(c, g, game, this) }, Returns::Nothing),
    // `sub_82482460`: register five tables under the registry lock; the results ORed.
    port(0x8248_2460, |c, g, game| boot::register_tables_5(c, g, game), Returns::D3),
    // `sub_82482580`: point a reference at an indexed collection.
    port(0x8248_2580, |c, g, game| sfx2::point_at(g, game, r(c, 3), c.r[4]), Returns::Nothing),
    // `sub_824825D0`: field `0x137C_683B_FB50_6ECA` of the collection `[r3]`, or the zero block.
    port(0x8248_25D0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x137C_683B_FB50_6ECA, 0)?)), Returns::R3),
    // `sub_82482628(this, key)`: binds the instance to collection `key` of class 0x8876E0B556740E36 (void).
    port(0x8248_2628, |c, g, game| boot::bind_class_8876(c, g, game), Returns::Nothing),
    // `sub_824826D0`: field `0x7AFE_B11F_E8A4_5EDB`'s element r4 of the collection `[r3]`, or the zero block.
    port(0x8248_26D0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x7AFE_B11F_E8A4_5EDB, r(c, 4))?)), Returns::R3),
    // `sub_82482780()`: whether any of the 17 registered entries exists (the lookups ORed, each under the registry mutex).
    port(0x8248_2780, |c, g, game| Ok(c.r[3] = sfx19::any_registered_entry(c, g, game)?), Returns::D3),
    // `sub_82482B10(this, key, flag)`: posts message 0x34FF4A33 {key, flag} under the lock at `+0x268` (void).
    port(0x8248_2B10, |c, g, game| boot::post_key_flag(c, g, game), Returns::Nothing),
    // `sub_82483020`: a counted reference to a collection of class `0xE93ABF17955A5264`.
    port(0x8248_3020, |c, g, game| leaves::bind(g, game, r(c, 3), 0xE93A_BF17_955A_5264, c.r[4]), Returns::R3),
    // `sub_82483088`: field `0xF41187C8E3599333` (index r4) of the collection `[r3]`, or the zero block.
    port(0x8248_3088, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xF411_87C8_E359_9333, r(c, 4))?)), Returns::R3),
    // `sub_824830E0`: field `0xE7CC11BB107155EC` (index r4) of the collection `[r3]`, or the zero block.
    port(0x8248_30E0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xE7CC_11BB_1071_55EC, r(c, 4))?)), Returns::R3),
    // `sub_824831A8`: a music state record set to a kind.
    port(0x8248_31A8, |c, g, game| sfx22::music_state_record(c, g, game), Returns::Nothing),
    // `sub_824832A8`: register twelve tables under the registry lock (the last by lookup); the results ORed.
    port(0x8248_32A8, |c, g, game| boot::register_tables_12(c, g, game), Returns::D3),
    // `sub_82483530`: register seven tables under the registry lock; the results ORed.
    port(0x8248_3530, |c, g, game| boot::register_tables_7(c, g, game), Returns::D3),
    // `sub_824836B8`: destroy and free each child, then free the object itself.
    port(0x8248_36B8, |c, g, game| { let this = c.r[3]; heaps::free_with_children(c, g, game, this) }, Returns::D3),
    // `sub_82483768`: a counted reference to a collection of class `0xD3B2C1F36DA3B433`.
    port(0x8248_3768, |c, g, game| leaves::bind(g, game, r(c, 3), 0xD3B2_C1F3_6DA3_B433, c.r[4]), Returns::R3),
    // `sub_824837D0`: point an instance reference at a collection of class `0xD3B2C1F36DA3B433`.
    port(0x8248_37D0, |c, g, game| { let (this, key) = (c.r[3], c.r[4]); let collection = call(c, g, game, 0x82B6_9B08, 0x60, &[0xD3B2_C1F3_6DA3_B433, key])?; call(c, g, game, 0x82B6_D218, 0x60, &[this, collection]).map(drop) }, Returns::Nothing),
    // `sub_82483820`: field `0x6F9C_8A27_E4CD_37DC` of the collection `[r3]`, or the zero block.
    port(0x8248_3820, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x6F9C_8A27_E4CD_37DC, 0)?)), Returns::R3),
    // `sub_82483878`: field `0x90B7_0315_7171_6686` of the collection `[r3]`, or the zero block.
    port(0x8248_3878, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x90B7_0315_7171_6686, 0)?)), Returns::R3),
    // `sub_824838D0`: field `0x14B2_3B45_27AF_919E` of the collection `[r3]`, or the zero block.
    port(0x8248_38D0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x14B2_3B45_27AF_919E, 0)?)), Returns::R3),
    // `sub_82483928` .. `sub_824F2630`: a fixed field of `[r3]`, or the zero block.
    port(0x8248_3928, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xD6EA_428C_2B43_E23A, 0)?)), Returns::R3),
    port(0x8248_3980, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x14FD_437D_1906_77C8, 0)?)), Returns::R3),
    port(0x8248_39D8, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xAF7F_088C_DBEA_A429, 0)?)), Returns::R3),
    port(0x8248_3A30, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x6F29_33E9_77CF_40DD, 0)?)), Returns::R3),
    port(0x8248_3A88, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x161E_7AD7_43C8_3C3C, 0)?)), Returns::R3),
    // `sub_82483AE0`: inside the bus lock, register the eight speaker plug-in classes with the registry `[[0x830CFDBC]+0xC]`, then set the flag byte `0x830828E6`.
    port(0x8248_3AE0, |c, g, game| sfx12::register_plugins(c, g, game), Returns::Nothing),
    // `sub_82483C08`: register 23 tables under the registry lock (three lookups); the results ORed.
    port(0x8248_3C08, |c, g, game| boot::register_tables_23(c, g, game), Returns::D3),
    // `sub_824840E0`: a counted reference to a collection of class `0x13E20D398E385A56`.
    port(0x8248_40E0, |c, g, game| leaves::bind(g, game, r(c, 3), 0x13E2_0D39_8E38_5A56, c.r[4]), Returns::R3),
    // `sub_82484148`: a counted reference to a collection of class `0xC183_1BDB_6CB1_B1EA`, no zero block.
    port(0x8248_4148, |c, g, game| { let collection = leaves::collection_of(g, game, 0xC183_1BDB_6CB1_B1EA, c.r[4])?; leaves::instance_ref(g, r(c, 3), collection) }, Returns::R3),
    port(0x8248_4198, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x4CA6_0755_8B1C_F440, r(c, 4))?)), Returns::R3),
    // `sub_82484248`: field `0x3C33_6B89_72F2_6C0F` of the collection `[r3]`, or the zero block.
    port(0x8248_4248, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x3C33_6B89_72F2_6C0F, 0)?)), Returns::R3),
    // `sub_824842A0`: field `0x6E7E_3BD2_11D6_1F25` of the collection `[r3]`, or the zero block.
    port(0x8248_42A0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x6E7E_3BD2_11D6_1F25, 0)?)), Returns::R3),
    // `sub_824842F8`: point an instance reference at collection `0xD7EDBD362D7D2152` of class `0x11A631878B239355`.
    port(0x8248_42F8, |c, g, game| { let collection = leaves::collection_of(g, game, 0x11A6_3187_8B23_9355, 0xD7ED_BD36_2D7D_2152)?; objects::assign_collection(g, r(c, 3), collection) }, Returns::Nothing),
    port(0x8248_4358, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x373A_7788_7912_35C9, 0)?)), Returns::R3),
    port(0x8248_43B0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xC317_F204_5035_CD24, 0)?)), Returns::R3),
    port(0x8248_4408, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xB169_BD8D_0C4E_CD96, 0)?)), Returns::R3),
    port(0x8248_4460, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xDE65_D9E0_8266_B102, 0)?)), Returns::R3),
    port(0x8248_44B8, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x1AC5_BF7A_05F8_2E62, 0)?)), Returns::R3),
    // `sub_82484510`: a counted reference to a collection of class `0xA4F3_5B15_9D74_32B5`, no zero block.
    port(0x8248_4510, |c, g, game| { let collection = leaves::collection_of(g, game, 0xA4F3_5B15_9D74_32B5, c.r[4])?; leaves::instance_ref(g, r(c, 3), collection) }, Returns::R3),
    // `sub_82484560`: field `0x6834_1E15_DD55_A179` of the collection `[r3]`, or the zero block.
    port(0x8248_4560, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x6834_1E15_DD55_A179, 0)?)), Returns::R3),
    // `sub_824845B8`: construct TheAudioSystem (fields, blocks, emitter system, Attrib instance).
    port(0x8248_45B8, |c, g, game| boot::construct_audio_system(c, g, game), Returns::D3),
    // `sub_82484B48(this, flags)`: destroy the audio manager and free it with bit 0 of the flags.
    port(0x8248_4B48, |c, g, game| sounds::delete_audio_manager(c, g, game), Returns::D3),
    // `sub_82484BB0(this)`: tear the audio manager down.
    port(0x8248_4BB0, |c, g, game| sounds::destroy_audio_manager(c, g, game), Returns::Nothing),
    // `sub_82484ED8`: the audio boot (projects, registries, events, emitter, banks, mixing).
    port(0x8248_4ED8, |c, g, game| boot::boot_audio(c, g, game), Returns::D3),
    // `sub_82484FE8`: the audio manager mixing set-up (registered objects, snapshot mixer, mix map).
    port(0x8248_4FE8, |c, g, game| dmix::set_up_mixing(c, g, game), Returns::D3),
    // `sub_82485190`: the FRAME entry.
    port(0x8248_5190, |c, g, game| { let (this, dt, flag) = (r(c, 3), c.f[1], c.r[5]); sounds::tick_frame(c, g, game, this, dt, flag) }, Returns::Nothing),
    // `sub_824854A8`: the audio root's tick.
    port(0x8248_54A8, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_audio_root(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_82485608`: the frame halves under world state 0x01FFFFFF.
    port(0x8248_5608, |c, g, game| { let (this, even, odd, even_dt, odd_dt) = (r(c, 3), c.r[4], c.r[6], c.f[1], c.f[2]); sounds::tick_frame_held(c, g, game, this, even, odd, even_dt, odd_dt) }, Returns::Nothing),
    // `sub_82485758(this)`: tear down the voice objects at `+0x290`, the handle set `[+0xC]`, `[+0x20]` and `[+0x244]`.
    port(0x8248_5758, |c, g, game| sounds::release_voice_objects(c, g, game), Returns::Nothing),
    // `sub_82485850`: hand a DMix source to its patch entry (virtual 0x14 when there is none).
    port(0x8248_5850, |c, g, game| dmix::attach_source(c, g, game), Returns::D3),
    // `sub_82485980(this, index)`: `+0x14` of the system entry `[[0x830CFDC4] + 4*(index + 0xA4)]`, 0 without one.
    port(0x8248_5980, |c, g, _| boot::system_entry_field(c, g), Returns::D3),
    // `sub_824859B0`: load and install the nine audio projects, registering their tables.
    port(0x8248_59B0, |c, g, game| boot::load_audio_projects(c, g, game), Returns::D3),
    // `sub_82485C78(this)`: give nine blocks back to the current heap.
    port(0x8248_5C78, |c, g, game| sounds::free_nine_blocks(c, g, game), Returns::Nothing),
    // `sub_82485E20(this)`: the five swap banks (their sizes read from the attributes once per process).
    port(0x8248_5E20, |c, g, game| { let this = c.r[3]; sfx19::make_swap_banks(c, g, game, this) }, Returns::Nothing),
    // `sub_82486100`: start waiting for a session: bind its collection by key (else the default key), keep the key and flag, load the flagged players' banks.
    port(0x8248_6100, |c, g, game| { let (this, key) = (r(c, 3), c.r[4]); sfx13::start_session(c, g, game, this, key) }, Returns::Nothing),
    // `sub_824864D0`: release the five banks.
    port(0x8248_64D0, |c, g, game| { let this = r(c, 3); sounds::release_five_banks(c, g, game, this) }, Returns::Nothing),
    // `sub_82486570`: the session-ready wait and the session key follow.
    port(0x8248_6570, |c, g, game| { let this = r(c, 3); sounds::tick_session_ready(c, g, game, this) }, Returns::Nothing),
    // `sub_82486820(vector)`: give a vector's storage (capacity rounded down to 8) to the board allocator `+0x588` (tail call).
    port(0x8248_6820, |c, g, game| { let vector = r(c, 3); let begin = g.u32(vector)?; if begin == 0 { return Ok(()); } let size = g.u32(vector.wrapping_add(8))?.wrapping_sub(begin) & !7; sounds::board_free(c, g, game, 0x588, u64::from(begin), u64::from(size), 0)?; Ok(()) }, Returns::Nothing),
    // `sub_824869D0`: load the two metal banks (one named by Attrib, then Skate_Metal.bnk).
    port(0x8248_69D0, |c, g, game| boot::load_metal_banks(c, g, game), Returns::D3),
    // `sub_82486AC8`: load the board banks (ten named, two by Attrib) and register the board object.
    port(0x8248_6AC8, |c, g, game| boot::load_board_banks(c, g, game), Returns::D3),
    // `sub_82486DA0`: free the session handle and release twelve bank slots.
    port(0x8248_6DA0, |c, g, game| { let this = r(c, 3); sounds::release_session_banks(c, g, game, this) }, Returns::Nothing),
    // `sub_82486EF0`: queue a collision record.
    port(0x8248_6EF0, |c, g, game| { let this = r(c, 3); sounds::queue_collision(c, g, game, this) }, Returns::Nothing),
    // `sub_82487168`: the LOAD entry (archive + bank queue).
    port(0x8248_7168, |c, g, game| { let (this, flag) = (r(c, 3), c.r[4]); sounds::load_banks(c, g, game, this, flag) }, Returns::Nothing),
    // `sub_82487408`: when the level state is set, put it back to 5 and release the loader's level slots (group 9 from `0x8302D428`, group 10 slots 0..=2).
    port(0x8248_7408, |c, g, game| { let this = c.r[3]; sfx13::reset_level_slots(c, g, game, this) }, Returns::Nothing),
    // `sub_824874A8`: the loader's level moves the state.
    port(0x8248_74A8, |c, g, _| Ok(c.r[3] = u64::from(sounds::level_to_state(g, r(c, 3))?)), Returns::R3),
    // `sub_82487610`: a state from the highest of three levels.
    port(0x8248_7610, |c, g, _| Ok(c.r[3] = u64::from(sfx::level_state(g, r(c, 3))?)), Returns::R3),
    // `sub_824876F0`: start loading the level's banks (states 2 to 4, the banks queued within 0x480000 bytes); the caller's r4 into +0x370.
    port(0x8248_76F0, |c, g, game| sfx15::load_level_banks(c, g, game), Returns::Nothing),
    // `sub_824879C8`: drop to state 5 and release the three level banks.
    port(0x8248_79C8, |c, g, game| { let this = r(c, 3); sounds::reset_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_82487A60`: set up the audio banks (menu, metal, body), the default collections and the swap pool.
    port(0x8248_7A60, |c, g, game| boot::init_audio_banks(c, g, game), Returns::D3),
    // `sub_82487CD0(this)`: reset the session (slot releases, lists, voice slots, virtual 8 x3).
    port(0x8248_7CD0, |c, g, game| sounds::reset_session(c, g, game), Returns::Nothing),
    // `sub_82487ED0`: mode 7, or mode 3 with the entry ready.
    port(0x8248_7ED0, |c, g, game| { c.r[3] = sounds::mode_seven_or_ready(c, g, game)?; Ok(()) }, Returns::R3),
    // `sub_82488050`: hand a new whoosh info to the queue at `+0x2B8`; 1 when queued, 0 when freed.
    port(0x8248_8050, |c, g, game| { let (this, word, vector) = (r(c, 3), c.r[4], r(c, 5)); let queued = sfx7::queue_whoosh(c, g, game, this, word, vector)?; Ok(c.r[3] = u64::from(queued)) }, Returns::D3),
    // `sub_82488120`: load the body banks and register the body object with table 0x8302EEC8.
    port(0x8248_8120, |c, g, game| boot::load_body_banks(c, g, game), Returns::D3),
    // `sub_82488278`: another playing item the owner approves.
    port(0x8248_8278, |c, g, game| { let (this, current) = (r(c, 3), r(c, 4)); let item = sfx2::other_playing(c, g, game, this, current)?; Ok(c.r[3] = u64::from(item)) }, Returns::R3),
    // `sub_82488330`: the skater's sound profile, flags, timers and menu byte from the voice world record.
    port(0x8248_8330, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::sync_profile_state(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_82488DD0`: build the "Splicer Wet SubMix" graph.
    port(0x8248_8DD0, |c, g, game| { let (graph, modules, x, level) = (r(c, 3), r(c, 4), r(c, 5), c.f[1]); objects::build_splicer(c, g, game, graph, modules, x, level) }, Returns::Nothing),
    // `sub_82489058`: release the module at `+0` under the framework lock.
    port(0x8248_9058, |c, g, game| { let this = r(c, 3); sfx2::release_first(c, g, game, this) }, Returns::Nothing),
    // `sub_82489118`: a random unused slot's word.
    port(0x8248_9118, |c, g, _| Ok(c.r[3] = u64::from(sfx2::pick_unused(g, r(c, 3))?)), Returns::R3),
    // `sub_82489218`: the swap bank's steps.
    port(0x8248_9218, |c, g, game| { let this = r(c, 3); sounds::swap_bank_step(c, g, game, this) }, Returns::Nothing),
    // `sub_82489638(this)`: the setting step between the bits `+0x354` and `+0x408`, or that element of the settings list field.
    port(0x8248_9638, |c, g, game| boot::setting_step(c, g, game), Returns::D3),
    // `sub_82489770(mask)`: the index (1..12) of a single setting bit 4..0x2000; else 0.
    port(0x8248_9770, |c, g, game| boot::setting_bit_index(c, g, game), Returns::D3),
    // `sub_824898C8`: the "x3" predicate.
    port(0x8248_98C8, |c, g, _| Ok(c.r[3] = u64::from(sfx::x3_mode(g, r(c, 3))?)), Returns::R3),
    // `sub_82489958`: which side the seven weighted slots favour.
    port(0x8248_9958, |c, g, _| Ok(c.r[3] = sounds::pick_side(g, r(c, 3))?), Returns::D3),
    // `sub_82489A20`: a counted reference to a collection of class `0x5831CB95F3E90598`.
    port(0x8248_9A20, |c, g, game| leaves::bind(g, game, r(c, 3), 0x5831_CB95_F3E9_0598, c.r[4]), Returns::R3),
    // `sub_82489A88`: field `0x845A_1005_2522_A2FB` of the collection `[r3]`, or the zero block.
    port(0x8248_9A88, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x845A_1005_2522_A2FB, 0)?)), Returns::R3),
    // `sub_82489AE0`: field `0xA408_0FB6_5880_E3C2` of the collection `[r3]`, or the zero block.
    port(0x8248_9AE0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xA408_0FB6_5880_E3C2, 0)?)), Returns::R3),
    // `sub_82489B38`: schedule the audio system's eighteen timed events on its own scheduler.
    port(0x8248_9B38, |c, g, game| boot::schedule_system_events(c, g, game), Returns::D3),
    // `sub_8248A5C8`: schedule the audio manager's five timed events, once.
    port(0x8248_A5C8, |c, g, game| boot::schedule_manager_events(c, g, game), Returns::D3),
    // `sub_8248AA00(this, message)`: a system event: `sub_8248AD20(this, [message+0x10], [message+0x18])`.
    port(0x8248_AA00, |c, g, game| boot::system_event_ad20(c, g, game), Returns::Nothing),
    // `sub_8248AA10(this, message)`: a system event: the audio settings collection's words into `+0x4AC`, `+0x4B0`, `+0x42C` and the world.
    port(0x8248_AA10, |c, g, game| boot::audio_settings_event(c, g, game), Returns::Nothing),
    // `sub_8248ABE8(key)`: the bank set of the level collection `key` names; 0 without one.
    port(0x8248_ABE8, |c, g, game| boot::level_bank_set(c, g, game), Returns::D3),
    // `sub_8248AD20(this, which, key)`: a game-state event (level banks, listeners, the world, by `which`).
    port(0x8248_AD20, |c, g, game| boot::game_state_event(c, g, game), Returns::Nothing),
    // `sub_8248B178(this, message)`: a system event: play the speech the message names (`sub_824A4EE8`).
    port(0x8248_B178, |c, g, game| boot::play_speech_event(c, g, game), Returns::Nothing),
    // `sub_8248B248(this, message)`: a system event: `sub_8248B258(this, [message+0x10], [message+0x18])`.
    port(0x8248_B248, |c, g, game| boot::system_event_b258(c, g, game), Returns::Nothing),
    // `sub_8248B258(this, kind, key)`: a music event routed to the music system (void).
    port(0x8248_B258, |c, g, game| boot::music_event(c, g, game), Returns::Nothing),
    // `sub_8248B918(this, message)`: a manager event: the world's ready check (`sub_8249E498(world, 0xB, 0)`) and byte `+0x3AD`.
    port(0x8248_B918, |c, g, game| boot::world_ready_event(c, g, game), Returns::Nothing),
    // `sub_8248BA20(this, message)`: a system event: the speech system's virtual 8 with 0 or 1 by the message's state.
    port(0x8248_BA20, |c, g, game| boot::speech_switch_event(c, g, game), Returns::Nothing),
    // `sub_8248BFC8(this, message)`: a system event: the clock's time into `+0x45C`.
    port(0x8248_BFC8, |c, g, game| boot::note_clock_event(c, g, game), Returns::Nothing),
    // `sub_8248C000(this, message)`: a system event: a speech line for the state, gated by distance for event 0x11F.
    port(0x8248_C000, |c, g, game| boot::speech_line_event(c, g, game), Returns::Nothing),
    // `sub_8248C218(this, message)`: a system event: the message's six words posted to the speech system (`sub_824ACD00`).
    port(0x8248_C218, |c, g, game| boot::speech_request_event(c, g, game), Returns::Nothing),
    // `sub_8248C268(this, message)`: a system event: the message's settings block posted to the speech system.
    port(0x8248_C268, |c, g, game| boot::speech_setting_event(c, g, game), Returns::Nothing),
    // `sub_8248C380(this, message)`: a system event: queue speech by id (`sub_824AB590`).
    port(0x8248_C380, |c, g, game| boot::queue_speech_event(c, g, game), Returns::Nothing),
    // `sub_8248C398(this, message)`: a system event: the three slots at `+0x47C` and their count `+0x46C`.
    port(0x8248_C398, |c, g, game| boot::set_slots_event(c, g, game), Returns::Nothing),
    // `sub_8248C470(this, message)`: a manager event: a registry entry's cue posted as message 0x875CCE08.
    port(0x8248_C470, |c, g, game| boot::speech_cue_event(c, g, game), Returns::Nothing),
    // `sub_8248C988(this, message)`: a system event: a speech state change (event 0x6038 or 0x604A).
    port(0x8248_C988, |c, g, game| boot::speech_state_event(c, g, game), Returns::Nothing),
    // `sub_8248CBD8(this, message)`: a system event: the world's state call `sub_8249C558(world, 1 or 3, value, 0)`.
    port(0x8248_CBD8, |c, g, game| boot::world_state_event(c, g, game), Returns::Nothing),
    // `sub_8248CC08`: the listener's position, forward, movement and camera rows.
    port(0x8248_CC08, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::update_listener(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_8248CDC8` / `sub_824D2F88`: a counted reference to a collection of a fixed class.
    port(0x8248_CDC8, |c, g, game| leaves::bind(g, game, r(c, 3), 0xF0CE_F367_088E_FFF8, c.r[4]), Returns::R3),
    port(0x8248_CE30, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x99FD_793B_C30C_F0FA, 0)?)), Returns::R3),
    // `sub_8248CE88`: push 46 records onto the registry vector at 0x830BBE10, then 22 onto 0x830BBDF0.
    port(0x8248_CE88, |c, g, game| boot::push_registry_records(c, g, game), Returns::D3),
    // `sub_8248D1D8`: push fourteen records onto the registry vector at 0x830BBE20.
    port(0x8248_D1D8, |c, g, game| boot::push_registry_20_records(c, g, game), Returns::D3),
    // `sub_8248D2A0`: push fourteen records onto the registry vector at 0x830BBE00.
    port(0x8248_D2A0, |c, g, game| boot::push_registry_00_records(c, g, game), Returns::D3),
    // `sub_8248D368`: clear an object's six channels.
    port(0x8248_D368, |c, g, _| leaves::clear_channels(g, r(c, 3)), Returns::Nothing),
    // `sub_8248D3C0`: append a channel.
    port(0x8248_D3C0, |c, g, _| Ok(c.r[3] = leaves::add_channel(g, r(c, 3), c.f[1], c.f[2], c.r[6])?), Returns::D3),
    // `sub_8248D498`: append a chained channel.
    port(0x8248_D498, |c, g, _| Ok(c.r[3] = sfx::add_chained(g, r(c, 3), c.f[1], c.r[5])?), Returns::D3),
    // `sub_8248D510`: advance a keyframe curve.
    port(0x8248_D510, |c, g, game| { let (curve, dt) = (r(c, 3), c.f[1]); sounds::tick_curve(c, g, game, curve, dt) }, Returns::Nothing),
    // `sub_8248D770`: post ten kind-picked levels of a source under the bus lock.
    port(0x8248_D770, |c, g, game| { let (this, source) = (r(c, 3), r(c, 4)); sfx7::post_kind_levels(c, g, game, this, source) }, Returns::D3),
    // `sub_8248DB78`: post a slot's three scaled levels inside the bus lock.
    port(0x8248_DB78, |c, g, game| { let (this, slot) = (r(c, 3), r(c, 4)); objects::post_slot_levels(c, g, game, this, slot) }, Returns::Nothing),
    // `sub_8248DD18`: apply a voice's parameter block to its modules (42 posts, five records).
    port(0x8248_DD18, |c, g, game| sounds::apply_voice_params(c, g, game), Returns::Nothing),
    // `sub_8248FE68`: a preset block into the bus manager's slot.
    port(0x8248_FE68, |c, g, _| sounds::post_bus_preset(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_8248FFF8`: post two parameter triples inside the bus lock.
    port(0x8248_FFF8, |c, g, game| { let this = r(c, 3); objects::post_triples(c, g, game, this) }, Returns::Nothing),
    // `sub_82491108`: a bus's module word, configuring the bus first on request.
    port(0x8249_1108, |c, g, game| { let (manager, bus, configure) = (r(c, 3), r(c, 4), r(c, 5)); let word = sfx3::bus_module(c, g, game, manager, bus, configure)?; Ok(c.r[3] = u64::from(word)) }, Returns::R3),
    // `sub_82491180`: post every unconfigured bus's live parameters, each frame.
    port(0x8249_1180, |c, g, game| { let manager = r(c, 3); objects::dynamic_buses(c, g, game, manager) }, Returns::Nothing),
    // `sub_824916E8`: configure a bus from its Attrib collection, once.
    port(0x8249_16E8, |c, g, game| { let (manager, bus) = (r(c, 3), r(c, 4)); objects::configure_bus(c, g, game, manager, bus) }, Returns::Nothing),
    // `sub_82491DF0`: a random tenth-step between `f1` and `f2`.
    port(0x8249_1DF0, |c, g, _| Ok(c.f[1] = leaves::random_step(g, c.f[1], c.f[2])?), Returns::F1),
    // `sub_82491E50(out, params, mode)`: build the "Speaker SubMix" module patch and post its first parameters, under the bus lock.
    port(0x8249_1E50, |c, g, game| sounds::build_speaker_submix(c, g, game), Returns::Nothing),
    // `sub_82492580(this, params, force, previous)`: post the changed bus parameters to their modules under the bus lock.
    port(0x8249_2580, |c, g, game| sounds::post_bus_params(c, g, game), Returns::Nothing),
    // `sub_82492A00(this, desc)`: build the MultiSpeaker Submix graph, its speakers and routes.
    port(0x8249_2A00, |c, g, game| { let (this, desc) = (r(c, 3), r(c, 4)); objects::build_multi_speaker(c, g, game, this, desc) }, Returns::Nothing),
    // `sub_82493150`: inside the bus lock, release the speaker's module; then its three parts are freed and cleared.
    port(0x8249_3150, |c, g, game| { let this = r(c, 3); sfx12::release_speaker(c, g, game, this) }, Returns::Nothing),
    // `sub_82493228`: inside the bus lock, release the part's module, then free the part to the current heap (r3 the part again).
    port(0x8249_3228, |c, g, game| { let block = c.r[3]; sfx12::free_speaker_part(c, g, game, block) }, Returns::R3),
    // `sub_82493300`: post the root's `+0x2C8` speaker level (1/32767 scale) as id 0 to the speaker's module, inside the bus lock.
    port(0x8249_3300, |c, g, game| { let this = r(c, 3); sfx12::post_speaker_level(c, g, game, this) }, Returns::Nothing),
    // `sub_82493448`: an entry's doubleword found by id.
    port(0x8249_3448, |c, g, game| { let (id, which) = (r(c, 3), r(c, 4)); Ok(c.r[3] = sounds::find_by_id_dword(c, g, game, id, which)?) }, Returns::D3),
    // `sub_82493690`: a surface word of the cache's `+0x5C` holder (-1 for an unlisted class).
    port(0x8249_3690, |c, g, game| Ok(c.r[3] = sfx2::surface_word(g, game, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7))?), Returns::D3),
    // `sub_82493E60`: an entry's word, or a root field for the two special kinds.
    port(0x8249_3E60, |c, g, game| { let (mode, level, alt, index, kind_out) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7)); let word = sounds::special_word(c, g, game, mode, level, alt, index, kind_out)?; Ok(c.r[3] = word) }, Returns::D3),
    // `sub_824940F8`: an entry's single to `out` when its table word is valid; 1 or 0.
    port(0x8249_40F8, |c, g, game| { let (index, level, out) = (r(c, 3), c.r[4], r(c, 5)); let found = sounds::entry_single(c, g, game, index, level, out)?; Ok(c.r[3] = u64::from(found)) }, Returns::R3),
    // `sub_82494188`: build the "FootStep SubMix" graph.
    port(0x8249_4188, |c, g, game| { let this = r(c, 3); objects::build_footstep(c, g, game, this) }, Returns::Nothing),
    // `sub_82494550`: post a source's six levels inside the bus lock.
    port(0x8249_4550, |c, g, game| { let (this, source) = (r(c, 3), r(c, 4)); objects::post_source(c, g, game, this, source) }, Returns::Nothing),
    // `sub_82494840`: the two words of the band `f1` falls in.
    port(0x8249_4840, |c, g, game| sfx::band_words(g, game, c.f[1], r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_82494A68`: build the footstep graph of each voice that has none.
    port(0x8249_4A68, |c, g, game| { let this = r(c, 3); objects::build_footsteps(c, g, game, this) }, Returns::Nothing),
    // `sub_82494AE0`: release the four bindings at `+0x38`, `+0x60`, `+0x88`, `+0xB0`.
    port(0x8249_4AE0, |c, g, game| { let this_raw = c.r[3]; for at in [0x38u64, 0x60, 0x88, 0xB0] { let slot = this_raw.wrapping_add(at); if g.u32(slot as u32)? != 0 { call(c, g, game, 0x8248_9058, 0x70, &[slot])?; g.set_u32(slot as u32, 0)?; g.set_u32((slot as u32).wrapping_add(4), 0)?; } } Ok(()) }, Returns::Nothing),
    // `sub_82494B80`: free the four splice groups.
    port(0x8249_4B80, |c, g, game| { let this = r(c, 3); sounds::free_splices(c, g, game, this) }, Returns::Nothing),
    // `sub_82494C08`: tick or free the four splice groups.
    port(0x8249_4C08, |c, g, game| { let (this, params, scale) = (r(c, 3), r(c, 4), c.f[1]); sounds::tick_splices(c, g, game, this, params, scale) }, Returns::Nothing),
    // `sub_82494CD8` / `sub_82494F58`: a word of the cache's `+0x40` table.
    port(0x8249_4CD8, |c, g, game| Ok(c.r[3] = u64::from(leaves::table_word(g, game, r(c, 3), 4)?)), Returns::R3),
    // `sub_82494D78` / `sub_82494EB8`: more words of the cache's `+0x40` table.
    port(0x8249_4D78, |c, g, game| Ok(c.r[3] = u64::from(leaves::table_word(g, game, r(c, 3), 8)?)), Returns::R3),
    // `sub_82494E18`: the word at `+0x10` of element `index` of the Attrib cache's field `0x4CA60755_8B1CF440`.
    port(0x8249_4E18, |c, g, game| { let index = c.r[3]; let word = sfx6::indexed_word(c, g, game, index)?; Ok(c.r[3] = u64::from(word)) }, Returns::R3),
    port(0x8249_4EB8, |c, g, game| Ok(c.r[3] = u64::from(leaves::table_word(g, game, r(c, 3), 0x14)?)), Returns::R3),
    port(0x8249_4F58, |c, g, game| Ok(c.r[3] = u64::from(leaves::table_word(g, game, r(c, 3), 0x18)?)), Returns::R3),
    // `sub_82495098`: a sound row's word `+0x44`.
    port(0x8249_5098, |c, g, game| Ok(c.r[3] = u64::from(sounds::sound_row_word(g, game, r(c, 3))?)), Returns::R3),
    // `sub_82495138(this, flags)`: the deleting destructor of the object with vtable 0x822FBDC0.
    port(0x8249_5138, |c, g, game| sfx26::object_bdc0_delete(c, g, game), Returns::D3),
    // `sub_824951A0(this)`: tear down a voice host: release message under the bus lock, then its two event players.
    port(0x8249_51A0, |c, g, game| sounds::release_voice_host(c, g, game), Returns::Nothing),
    // `sub_82495288`: schedule the object's two timed events and reset its ten slots.
    port(0x8249_5288, |c, g, game| boot::start_object_events(c, g, game), Returns::D3),
    // `sub_82495528`: the splice owner's slots, hold count and timer.
    port(0x8249_5528, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_splice_owner(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824955A8(this, message)`: an object's start event: `sub_824955B8(this, [message+0x10], byte [message+0x18])`.
    port(0x8249_55A8, |c, g, game| boot::object_start_event(c, g, game), Returns::Nothing),
    // `sub_824955B8(this, key, flag)`: an object's start: its queued sounds, speech event, world flag, loudness and script key.
    port(0x8249_55B8, |c, g, game| boot::start_object(c, g, game), Returns::Nothing),
    // `sub_82495828`: queue a splice again in the first free slot of ten (r8 flag, r9 master, f1 scale).
    port(0x8249_5828, |c, g, _| sounds::requeue_splice(g, r(c, 3), c.r[4], r(c, 5), r(c, 6), c.r[8] as u8, c.r[9] as u8, c.f[1]), Returns::Nothing),
    // `sub_824958F0`: start, tick or free the ten splice slots.
    port(0x8249_58F0, |c, g, game| { let (this, level) = (r(c, 3), c.f[1]); sounds::tick_splice_slots(c, g, game, this, level) }, Returns::Nothing),
    // `sub_82495B78`: a script key: hold the music, raise a flag byte of the root's `+0x2DC` record, set the root's mode `+0x424`, or clear its `+0x4B4`.
    port(0x8249_5B78, |c, g, _| { let (this, key) = (r(c, 3), c.r[4]); sfx13::script_key(g, this, key) }, Returns::Nothing),
    // `sub_82495D80(this, key)`: `+0x170` = 60 for any of five keys.
    port(0x8249_5D80, |c, g, _| { if [0x4F70_0486_D0FE_E9E1u64, 0x3903_7F8D_FC80_D904, 0x4F4E_5E71_DE74_84B8, 0x0D4A_E81B_EA17_80BD, 0x5438_F01A_C3EA_367E].contains(&c.r[4]) { g.set_u32(r(c, 3).wrapping_add(0x170), 0x3C)?; } Ok(()) }, Returns::Nothing),
    // `sub_82495E18(this, message)`: an object's stop event: `sub_82495E20(this, [message+0x10])`.
    port(0x8249_5E18, |c, g, game| boot::object_stop_event(c, g, game), Returns::Nothing),
    // `sub_82495E20`: release the timed slots of the collection bound by the key (kinds 5 and 2 with its id), then the collection.
    port(0x8249_5E20, |c, g, game| { let (this, key) = (c.r[3], c.r[4]); sfx15::release_timed_slots(c, g, game, this, key) }, Returns::Nothing),
    // `sub_82495F10(this)`: the menu flange voice's effect chain and its two levels.
    port(0x8249_5F10, |c, g, game| { let this = c.r[3]; sfx19::make_menu_flange(c, g, game, this) }, Returns::Nothing),
    // `sub_82496138`: publish a level under the framework lock.
    port(0x8249_6138, |c, g, game| { let this = r(c, 3); sfx2::publish_level(c, g, game, this) }, Returns::Nothing),
    // `sub_82496258`: post the loudness sound and event 0x2069 on its key.
    port(0x8249_6258, |c, g, game| sounds::post_loudness(c, g, game), Returns::Nothing),
    // `sub_82496420`: a sound id from the loudness against two thresholds.
    port(0x8249_6420, |c, g, game| sounds::loudness_id(c, g, game), Returns::D3),
    // `sub_824965D0`: look up a sound table entry (ninth argument on the stack).
    port(0x8249_65D0, |c, g, game| { let (index, other, mode, out_id, out_word, out_value, out_level, wide) = (r(c, 3), r(c, 4), c.r[5], r(c, 6), r(c, 7), r(c, 8), r(c, 9), c.r[10]); sounds::entry_lookup(c, g, game, index, other, mode, out_id, out_word, out_value, out_level, wide) }, Returns::Nothing),
    // `sub_824967F8`: a word of a table entry's collection by kind and two selectors.
    port(0x8249_67F8, |c, g, game| { let (index, a, b) = (r(c, 3), r(c, 4), r(c, 5)); let word = sounds::table_word_by(c, g, game, index, a, b)?; Ok(c.r[3] = u64::from(word)) }, Returns::R3),
    // `sub_82496B88`: a sound table entry's extra word.
    port(0x8249_6B88, |c, g, game| { let index = r(c, 3); Ok(c.r[3] = sounds::table_entry_word(c, g, game, index)?) }, Returns::R3),
    // `sub_82496C58`: a word mapped between an entry's two level words.
    port(0x8249_6C58, |c, g, game| { let (index, other, mode, flag, lo, hi, x) = (r(c, 4), r(c, 5), r(c, 6), c.r[10], c.f[1], c.f[2], c.f[3]); let word = sounds::entry_level_word(c, g, game, index, other, mode, flag, lo, hi, x)?; Ok(c.r[3] = u64::from(word)) }, Returns::R3),
    // `sub_82496DF8`: an entry's 64-bit key through its instance reference.
    port(0x8249_6DF8, |c, g, game| { let (index, flag) = (r(c, 3), c.r[4]); let key = sounds::entry_key(c, g, game, index, flag)?; Ok(c.r[3] = key) }, Returns::D3),
    // `sub_82496F50`: an entry's level single, or 1.0.
    port(0x8249_6F50, |c, g, game| { let index = r(c, 3); Ok(c.f[1] = sounds::entry_level(c, g, game, index)?) }, Returns::F1),
    // `sub_82496FD0`: a word from the collection an index names.
    port(0x8249_6FD0, |c, g, game| Ok(c.r[3] = u64::from(objects::indexed_word(g, game, r(c, 3), r(c, 1))?)), Returns::R3),
    // `sub_82497088`: the band a value falls in for an entry, and its bounds.
    port(0x8249_7088, |c, g, game| { let (index, first, second, flag, x) = (r(c, 3), r(c, 5), r(c, 6), c.r[7], c.f[1]); let band = sounds::entry_band(c, g, game, index, first, second, flag, x)?; Ok(c.r[3] = u64::from(band)) }, Returns::R3),
    // `sub_824972B0`: the kind and a word of an entry of the table at `0x8302D6E8`.
    port(0x8249_72B0, |c, g, game| { let (index, flag, kind_out, out) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); sfx7::table_entry_word(c, g, game, index, flag, kind_out, out) }, Returns::D3),
    // `sub_82497418`: field `0x9149686ADC031389` of a sound table entry (0 for a negative index).
    port(0x8249_7418, |c, g, game| { let index = r(c, 3); Ok(c.r[3] = sounds::table_entry_checked(c, g, game, index, 0x9149_686A_DC03_1389)?) }, Returns::R3),
    // `sub_824974F8`: field `0x397202D0AA482601` of a sound table entry (0 for a negative index).
    port(0x8249_74F8, |c, g, game| { let index = r(c, 3); Ok(c.r[3] = sounds::table_entry_checked(c, g, game, index, 0x3972_02D0_AA48_2601)?) }, Returns::R3),
    // `sub_824975D8`: a word of a table entry's collection by kind, mode and level.
    port(0x8249_75D8, |c, g, game| { let (index, mode, level, kind_out, out) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7)); sounds::table_word(c, g, game, index, mode, level, kind_out, out) }, Returns::Nothing),
    // `sub_824977C8`: an indexed collection's level.
    port(0x8249_77C8, |c, g, game| Ok(c.f[1] = sfx2::indexed_level(g, game, r(c, 3), r(c, 4), r(c, 1))?), Returns::F1),
    // `sub_82497910`: a sound id's class.
    port(0x8249_7910, |c, g, game| Ok(c.r[3] = u64::from(sfx2::id_class(g, game, r(c, 3))?)), Returns::R3),
    // `sub_82497A58`: the name id of a surface pattern.
    port(0x8249_7A58, |c, _, _| Ok(c.r[3] = objects::pattern_id(r(c, 3))?), Returns::D3),
    // `sub_82497BF8`: a word of a sound id's table entry by kind and surface class.
    port(0x8249_7BF8, |c, g, game| Ok(c.r[3] = u64::from(sfx3::surface_table_word(g, game, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_82497F48`: construct a sub-sensor sound with its splice group.
    port(0x8249_7F48, |c, g, game| { let (this, index, value, x) = (c.r[3], c.r[4], c.r[5], c.r[6]); sounds::construct_splice_sound(c, g, game, this, index, value, x) }, Returns::D3),
    // `sub_82498000`: the splice sound's deleting destructor.
    port(0x8249_8000, |c, g, game| { let (this, flags) = (c.r[3], c.r[4]); sounds::delete_splice_sound(c, g, game, this, flags) }, Returns::D3),
    // `sub_82498068`: the splice sound's destructor body.
    port(0x8249_8068, |c, g, game| { let this = r(c, 3); sounds::destroy_splice_sound(c, g, game, this) }, Returns::Nothing),
    // `sub_82498140`: tick a splice group, then post a value.
    port(0x8249_8140, |c, g, game| { let (this, value) = (r(c, 3), c.f[1]); sounds::tick_and_post(c, g, game, this, value) }, Returns::Nothing),
    // `sub_82498248`: build the Sub0/Sen0 graph and send its first values.
    port(0x8249_8248, |c, g, game| { let (this, x) = (r(c, 3), r(c, 4)); objects::build_sub_sen(c, g, game, this, x) }, Returns::Nothing),
    // `sub_824984A0`: field `0x59482767DC62F962` of the collection `[r3]`, or the zero block.
    port(0x8249_84A0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x5948_2767_DC62_F962, 0)?)), Returns::R3),
    // `sub_82499468`: the music world mode change.
    port(0x8249_9468, |c, g, game| sfx22::music_world_mode(c, g, game), Returns::Nothing),
    // `sub_8249A270`: a value of the music world.
    port(0x8249_A270, |c, g, game| sfx22::music_world_value(c, g, game), Returns::R3),
    // `sub_8249A398`: saves a music request record.
    port(0x8249_A398, |c, g, game| sfx22::save_music_request(c, g, game), Returns::Nothing),
    // `sub_8249A580`: settles a pending music request.
    port(0x8249_A580, |c, g, game| sfx22::settle_music_request(c, g, game), Returns::R3),
    // `sub_8249B668`: the music selector collection for a kind.
    port(0x8249_B668, |c, g, game| sfx22::music_selector(c, g, game), Returns::Nothing),
    // `sub_8249BB00`: the music event of kind 12.
    port(0x8249_BB00, |c, g, game| sfx22::music_event_kind_12(c, g, game), Returns::Nothing),
    // `sub_8249C558(world, kind, value, key)`: a world music request (state 7).
    port(0x8249_C558, |c, g, game| boot::world_music_request(c, g, game), Returns::Nothing),
    // `sub_8249CE90`: a music play request, state 4.
    port(0x8249_CE90, |c, g, game| sfx22::music_play_request_4(c, g, game), Returns::Nothing),
    // `sub_8249E1E8(world, which, arg, value)`: a world (music system) state change.
    port(0x8249_E1E8, |c, g, game| boot::world_state_change(c, g, game), Returns::Nothing),
    // `sub_8249E498(world, kind, key)`: a world music cue (state 6).
    port(0x8249_E498, |c, g, game| boot::world_music_cue(c, g, game), Returns::Nothing),
    // `sub_8249F5A8`: a music play request, state 8.
    port(0x8249_F5A8, |c, g, game| sfx22::music_play_request(c, g, game), Returns::Nothing),
    // `sub_8249FB70`: the music event of kind 11.
    port(0x8249_FB70, |c, g, game| sfx22::music_event_kind_11(c, g, game), Returns::Nothing),
    // `sub_824A1250`: a counted reference to a collection of class `0x39A2DE0232912CE5`.
    port(0x824A_1250, |c, g, game| leaves::bind(g, game, r(c, 3), 0x39A2_DE02_3291_2CE5, c.r[4]), Returns::R3),
    // `sub_824A12B8`: construct the swap-bank object (emitter base, SwapBank block and its pool).
    port(0x824A_12B8, |c, g, game| boot::construct_swap_banks(c, g, game), Returns::D3),
    // `sub_824A1398`: the swap-bank object's deleting destructor.
    port(0x824A_1398, |c, g, game| sfx28::delete_swap_banks(c, g, game), Returns::D3),
    // `sub_824A1420(this, position)`: a handle filed in the table 0x8302EF58 and the position passed on (`sub_828E9D70`).
    port(0x824A_1420, |c, g, game| boot::add_positioned(c, g, game), Returns::D3),
    // `sub_824A1500`: the swap-bank object's virtual 3: base shut-down, drop the event block at `+0xC0`.
    port(0x824A_1500, |c, g, game| sfx28::swap_banks_shut(c, g, game), Returns::Nothing),
    // `sub_824A1560`: the session's 64-bit word.
    port(0x824A_1560, |c, g, _| Ok(c.r[3] = leaves::session_word(g, r(c, 3))?), Returns::D3),
    // `sub_824A1608`: a word field of an SFX collection.
    port(0x824A_1608, |c, g, game| Ok(c.r[3] = u64::from(sfx::sfx_word(g, game, c.r[4], r(c, 1))?)), Returns::R3),
    // `sub_824A1698`: a list count of a key's collection.
    port(0x824A_1698, |c, g, game| { let key = c.r[4]; Ok(c.r[3] = sounds::list_count(c, g, game, key)?) }, Returns::R3),
    // `sub_824A1728`: a doubleword of a ranged collection's field.
    port(0x824A_1728, |c, g, game| Ok(c.r[3] = sfx2::range_word(g, game, c.r[4], r(c, 5), r(c, 1))?), Returns::D3),
    // `sub_824A17B8`: a list word of a key's collection, or 10.
    port(0x824A_17B8, |c, g, game| { let (key, index) = (c.r[4], c.r[5]); Ok(c.r[3] = sounds::list_word_or_ten(c, g, game, key, index)?) }, Returns::D3),
    // `sub_824A1890`: a collection's file path under `data\audio\`.
    port(0x824A_1890, |c, g, game| objects::audio_path(g, game, c.r[4], r(c, 5), r(c, 1)), Returns::Nothing),
    // `sub_824A1980`: a random point in a collection's range.
    port(0x824A_1980, |c, g, game| Ok(c.f[1] = sfx2::random_in_range(g, game, c.r[4], r(c, 1))?), Returns::F1),
    // `sub_824A1A20`: a new emitter info for a source.
    port(0x824A_1A20, |c, g, game| { let (source, kind) = (r(c, 4), c.r[5]); sounds::make_emitter_info(c, g, game, source, kind) }, Returns::Nothing),
    // `sub_824A1CF0`: whether an SFX collection exists.
    port(0x824A_1CF0, |c, g, game| Ok(c.r[3] = u64::from(sfx2::sfx_exists(g, game, c.r[4], r(c, 1))?)), Returns::R3),
    // `sub_824A1D38`: a random variant of an object's key.
    port(0x824A_1D38, |c, g, game| { let object = r(c, 4); Ok(c.r[3] = sounds::pick_variant(c, g, game, object)?) }, Returns::D3),
    // `sub_824A1E48`: a new emitter info for a positioned source.
    port(0x824A_1E48, |c, g, game| { let source = r(c, 4); sounds::make_positioned_emitter_info(c, g, game, source) }, Returns::Nothing),
    // `sub_824A2030`: a level shaped by an SFX collection's curve.
    port(0x824A_2030, |c, g, game| sfx::shaped_level(g, game, r(c, 4), r(c, 1)), Returns::Nothing),
    // `sub_824A2198`: take a source's parameters.
    port(0x824A_2198, |c, g, game| sfx::take_params(g, game, r(c, 3), r(c, 4), r(c, 1)), Returns::Nothing),
    // `sub_824A2330`: whether an object's collection belongs to this owner.
    port(0x824A_2330, |c, g, game| Ok(c.r[3] = u64::from(objects::same_owner(g, game, r(c, 3), r(c, 4), r(c, 1))?)), Returns::R3),
    // `sub_824A2438`: whether an SFX collection names a listed key.
    port(0x824A_2438, |c, g, game| Ok(c.r[3] = u64::from(sfx::sfx_listed(g, game, c.r[4], r(c, 1))?)), Returns::R3),
    // `sub_824A24F8`: request a session's banks and register the loaded ones.
    port(0x824A_24F8, |c, g, game| { let this = r(c, 3); sounds::load_session_banks(c, g, game, this) }, Returns::Nothing),
    // `sub_824A2808`: tear down the five slots of a pending session.
    port(0x824A_2808, |c, g, game| { let this = r(c, 3); sounds::tear_down_slots(c, g, game, this) }, Returns::Nothing),
    // `sub_824A3C28`: construct TheSpeechSystem (settings records, lists, Attrib instance, cleared tables, casts).
    port(0x824A_3C28, |c, g, game| boot::construct_speech_system(c, g, game), Returns::D3),
    // `sub_824A4488`: hand the default Attrib collections whose flag field is clear to sub_824A4618.
    port(0x824A_4488, |c, g, game| boot::add_default_collections(c, g, game), Returns::D3),
    // `sub_824A4618(this, name)`: mount the speech big file `name` once.
    port(0x824A_4618, |c, g, game| { let (this, name) = (c.r[3], c.r[4]); sfx19::mount_speech_bigfile(c, g, game, this, name) }, Returns::Nothing),
    // `sub_824A49E0`: a regional word of class `0x8DAAF4BDCF82DA94`.
    port(0x824A_49E0, |c, g, game| { let key = c.r[3]; Ok(c.r[3] = u64::from(sounds::regional_word(c, g, game, key, [0x08CD_09BE_8454_C028, 0x533A_B8B1_41F5_2ECB, 0x8953_D234_43BF_60E6, 0x16CE_C9E0_52A8_B9BA], 0x8206_2C06)?)) }, Returns::R3),
    // `sub_824A4B28`: a regional word of class `0x8DAAF4BDCF82DA94`.
    port(0x824A_4B28, |c, g, game| { let key = c.r[3]; Ok(c.r[3] = u64::from(sounds::regional_word(c, g, game, key, [0x1179_AE4E_B702_2F99, 0xCBDF_09A8_3875_53E2, 0x293E_7290_3D77_F777, 0x12DF_B2BD_D935_6640], 0x8206_2C07)?)) }, Returns::R3),
    // `sub_824A4DB0`: the session tick.
    port(0x824A_4DB0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_session(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824A4EA0(this, index)`: `sub_82C5F1F8`, then `sub_824A54D0` in state 1 (void).
    port(0x824A_4EA0, |c, g, game| boot::stop_voices_then_post(c, g, game), Returns::Nothing),
    // `sub_824A4EE8(this, kind, id, flag, extra)`: play speech (kinds 0x28/0x23/0x24/0x27 and the rest, scripted lines from id 5000); 1 when played.
    port(0x824A_4EE8, |c, g, game| { let (this, kind, id, flag, extra) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7]); Ok(c.r[3] = sfx18::play_speech(c, g, game, this, kind, id, flag, extra)?) }, Returns::D3),
    // `sub_824A54D0(this)`: clears `+0x1BD28`; posts message 0x61363201 when `+0x1BD34` is set, then clears it (void).
    port(0x824A_54D0, |c, g, game| boot::post_pending_clear(c, g, game), Returns::Nothing),
    // `sub_824A5568`: the area streaming handshake messages.
    port(0x824A_5568, |c, g, game| { let this = r(c, 3); sounds::stream_handshake(c, g, game, this) }, Returns::Nothing),
    // `sub_824A5A08(this, bank, archive, name, plain)`: register a scripted-speech archive (its name in the map, the archive on the list, a line per entry).
    port(0x824A_5A08, |c, g, game| { let (this, bank, archive, name, plain) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7]); sfx18::register_scripted_lines(c, g, game, this, bank, archive, name, plain) }, Returns::Nothing),
    // `sub_824A5E40(this, key, value)`: drop a key from the speech map and its two lists (nodes and records freed).
    port(0x824A_5E40, |c, g, game| sfx24::drop_speech_key(c, g, game), Returns::Nothing),
    // `sub_824A61C0` / `sub_824A6258`: whether the player is in state 3 / 2.
    port(0x824A_61C0, |c, g, _| Ok(c.r[3] = u64::from(sfx::player_in_state(g, r(c, 3), r(c, 4), 3)?)), Returns::R3),
    port(0x824A_6258, |c, g, _| Ok(c.r[3] = u64::from(sfx::player_in_state(g, r(c, 3), r(c, 4), 2)?)), Returns::R3),
    // `sub_824A62F0`: whether a player's speech is idle.
    port(0x824A_62F0, |c, g, _| Ok(c.r[3] = sounds::speech_slot_free(g, r(c, 3), r(c, 4))?), Returns::R3),
    // `sub_824A6960`: retire the two player slots.
    port(0x824A_6960, |c, g, _| sfx::retire_slots(g, r(c, 3)), Returns::D3),
    // `sub_824A6C58`: fill the four cast tables (maincast, livingworld, cameraman, announcer) from Attrib.
    port(0x824A_6C58, |c, g, game| boot::fill_cast_tables(c, g, game), Returns::D3),
    // `sub_824A73F0`: start a speech line for a player.
    port(0x824A_73F0, |c, g, game| { let (this, player, key, kind, mode, extra) = (r(c, 3), r(c, 4), c.r[5], r(c, 6), c.r[7], c.r[8]); sounds::start_speech_line(c, g, game, this, player, key, kind, mode, extra) }, Returns::Nothing),
    // `sub_824A75F0`: whether a speech line may play now.
    port(0x824A_75F0, |c, g, game| { let key = c.r[3]; Ok(c.r[3] = sounds::speech_line_ready(c, g, game, key)?) }, Returns::R3),
    // `sub_824A7980`: push a copy of the event at the front of the recent list, dropping the oldest past 10.
    port(0x824A_7980, |c, g, game| { let (this, event) = (c.r[3], r(c, 4)); sfx15::push_recent_event(c, g, game, this, event) }, Returns::Nothing),
    // `sub_824A7A28`: send the first message of the two lists.
    port(0x824A_7A28, |c, g, game| { let this = r(c, 3); sounds::flush_message_lists(c, g, game, this) }, Returns::Nothing),
    // `sub_824A7B28`: take the event off the recent list (queueing its pair), else flush the two pending pairs.
    port(0x824A_7B28, |c, g, game| { let (this, event) = (c.r[3], r(c, 4)); sfx15::retire_event(c, g, game, this, event) }, Returns::Nothing),
    // `sub_824A7F38(this, kind, value)`: a speech mode from the kind and whether value is set.
    port(0x824A_7F38, |c, g, game| boot::speech_mode(c, g, game), Returns::D3),
    // `sub_824A7F88()`: `[[[0x830CFDEC] + 0x34]]`.
    port(0x824A_7F88, |c, g, game| boot::front_end_word(c, g, game), Returns::D3),
    // `sub_824A7FA0`: copy the tuning records and voice blocks.
    port(0x824A_7FA0, |c, g, game| sfx3::sync_tunings(g, game, r(c, 3)), Returns::Nothing),
    // `sub_824A8250` / `sub_824A83C8`: a mode-keyed single of the cache's `+0x2C` holder.
    port(0x824A_8250, |c, g, game| Ok(c.f[1] = sfx::mode_tuning_a(g, game, r(c, 3))?), Returns::F1),
    port(0x824A_83C8, |c, g, game| Ok(c.f[1] = sfx::mode_tuning_b(g, game, r(c, 3))?), Returns::F1),
    // `sub_824A8C78`: whether a sound's cooldown timers have run out.
    port(0x824A_8C78, |c, g, _| Ok(c.r[3] = u64::from(sfx2::timers_ready(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6), c.f[1], c.f[2], r(c, 9), r(c, 10))?)), Returns::R3),
    // `sub_824A92D8`: request a session change's map and start it once loaded.
    port(0x824A_92D8, |c, g, game| { let this = r(c, 3); sounds::load_session_map(c, g, game, this) }, Returns::Nothing),
    // `sub_824A95E0`: apply a pending session change.
    port(0x824A_95E0, |c, g, game| { let this = r(c, 3); sounds::apply_session_change(c, g, game, this) }, Returns::Nothing),
    // `sub_824A9778(this)`: refill the 104 player speech keys from the "default" collections.
    port(0x824A_9778, |c, g, game| { let this = c.r[3]; sfx19::load_player_keys(c, g, game, this) }, Returns::Nothing),
    // `sub_824A9900`: post an event to both listener lists.
    port(0x824A_9900, |c, g, game| sounds::post_event(c, g, game), Returns::Nothing),
    // `sub_824A9A20`: post an event through an owner's emitter.
    port(0x824A_9A20, |c, g, game| sounds::post_to_owner(c, g, game), Returns::Nothing),
    // `sub_824A9AF0`: route the two by-value records to the nearest target or the closest listener.
    port(0x824A_9AF0, |c, g, game| sfx15::route_nearest(c, g, game), Returns::Nothing),
    // `sub_824A9D38(value)`: post message 0x61363201 with the value to the front end's queue.
    port(0x824A_9D38, |c, g, game| { let value = r(c, 3); sfx18::post_front_end_message(c, g, game, value) }, Returns::Nothing),
    // `sub_824A9DC8`: the sound slot for a kind.
    port(0x824A_9DC8, |c, _, _| Ok(c.r[3] = leaves::kind_slot(r(c, 4), c.r[5] as u8)), Returns::D3),
    // `sub_824A9E48`: a player collection's mode scale.
    port(0x824A_9E48, |c, g, game| Ok(c.f[1] = sfx3::player_scale(g, game, r(c, 3), r(c, 1))?), Returns::F1),
    // `sub_824AA148(this, id, value, extra)`: a settings event (the recent list, and the settings block for a known value).
    port(0x824A_A148, |c, g, game| { let (this, id, value, extra) = (c.r[3], c.r[4], c.r[5], c.r[6]); sfx18::handle_setting_event(c, g, game, this, id, value, extra) }, Returns::Nothing),
    // `sub_824AA378(this, id, value, settings)`: one front-end setting into the settings block.
    port(0x824A_A378, |c, g, game| { let (this, id, value, settings) = (c.r[3], r(c, 4), c.r[5], r(c, 6)); sfx18::apply_setting(c, g, game, this, id, value, settings) }, Returns::Nothing),
    // `sub_824AA550(this, id, block)`: a speech settings event: the line for the id, reported and pushed on the recent list.
    port(0x824A_A550, |c, g, game| boot::post_speech_settings(c, g, game), Returns::Nothing),
    // `sub_824AA858`: post an event to the sink: its collection by the sorted id table, the gate, the block's name and kind, the pairs to the frame, then the scheduler, the line check, the line start and the report (1 when started).
    port(0x824A_A858, |c, g, game| { let (sink, id, block) = (r(c, 3), c.r[4], r(c, 5)); Ok(c.r[3] = sfx12::post_event(c, g, game, sink, id, block)?) }, Returns::R3),
    // `sub_824AABD0`: whether a sound may start now.
    port(0x824A_ABD0, |c, g, game| { let check = c.r[3]; objects::may_start(c, g, game, check) }, Returns::D3),
    // `sub_824AAC40`: report an event through the callback at `[0x8308433C]` (the word `id << 16` or 3, the count, the block's words the id lists); r3 is the callback's.
    port(0x824A_AC40, |c, g, game| { let (id, block) = (c.r[3], r(c, 4)); sfx12::report_event(c, g, game, id, block) }, Returns::R3),
    // `sub_824AB590`: queue the speech parameter paired with the id (emitter node or node ranges for the key).
    port(0x824A_B590, |c, g, game| { let (this, key, id) = (c.r[3], r(c, 4), r(c, 5)); sfx16::queue_speech_by_id(c, g, game, this, key, id) }, Returns::Nothing),
    // `sub_824AB6C8(this, a4, record, kind, owner, mode, extra, flag)`: pick the speech parameter id for event `kind` and queue it.
    port(0x824A_B6C8, |c, g, game| sounds::queue_speech_event(c, g, game), Returns::D3),
    // `sub_824ABA18(this, a4, owner, id, record, mode, extra)`: queue the speech line of parameter `id` while the speech gate is open.
    port(0x824A_BA18, |c, g, game| sounds::queue_speech_parameter(c, g, game), Returns::Nothing),
    // `sub_824ABD90(r3, id, record)`: report a parameter through the callback `[0x83084340]` with its id's word count.
    port(0x824A_BD90, |c, g, game| sounds::report_parameter(c, g, game), Returns::Nothing),
    // `sub_824AC050(this, player, event, bit)`: route a game event for `player` to its speech request and log it.
    port(0x824A_C050, |c, g, game| sounds::handle_speech_event(c, g, game), Returns::Nothing),
    // `sub_824AC560`: ask for a speech kind: its collection by the sorted kind table, the timing/loading/mute gates, the pairs to the frame, then the scheduler, the line check, the line start and the kind report.
    port(0x824A_C560, |c, g, game| { let (sink, kind, mode, record, r7, r8) = (r(c, 3), c.r[4], c.r[5], c.r[6], c.r[7], c.r[8]); sfx12::request_kind(c, g, game, sink, kind, mode, record, r7, r8) }, Returns::Nothing),
    // `sub_824AC898`: report a speech kind through the callback at `[0x8308433C]` (the word `kind << 16`, the count, the block's words the kind lists); r3 is the callback's.
    port(0x824A_C898, |c, g, game| { let (kind, block) = (c.r[3], r(c, 4)); sfx12::report_kind(c, g, game, kind, block) }, Returns::R3),
    // `sub_824ACBC0`: build a speech event in the frame, request it when the id is paired, push it, retire it when not.
    port(0x824A_CBC0, |c, g, game| { let (speech, id, value) = (c.r[3], r(c, 4), r(c, 5)); sfx16::speech_event(c, g, game, speech, id, value) }, Returns::Nothing),
    // `sub_824ACD00`: ask for a speech line.
    port(0x824A_CD00, |c, g, game| { let (speech, id, info) = (r(c, 3), c.r[4], r(c, 5)); Ok(c.r[3] = sounds::request_speech(c, g, game, speech, id, info)?) }, Returns::R3),
    // `sub_824AD0D0`: report a started speech line.
    port(0x824A_D0D0, |c, g, game| { let (id, info) = (c.r[3], r(c, 4)); sounds::note_speech(c, g, game, id, info) }, Returns::Nothing),
    // `sub_824AD240`: the front-end state manager singleton.
    port(0x824A_D240, |c, g, game| Ok(c.r[3] = sounds::front_end_manager(c, g, game)?), Returns::R3),
    // `sub_824AD2F0()`: the front end singleton, made on first use.
    port(0x824A_D2F0, |c, g, game| Ok(c.r[3] = sfx18::front_end(c, g, game)?), Returns::D3),
    // `sub_824AD380()`: make the microphone manager singleton.
    port(0x824A_D380, |c, g, game| sounds::make_microphone_man(c, g, game), Returns::R3),
    // `sub_824AD3F0(this, text)`: a 0x100-byte EASTL fixed string from a C string; this.
    port(0x824A_D3F0, |c, g, game| { let (this, text) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx18::make_fixed_string(c, g, game, this, text)?) }, Returns::D3),
    // `sub_824AD4D8`: append to an EASTL list.
    port(0x824A_D4D8, |c, g, game| { let (list, value) = (r(c, 3), r(c, 4)); Ok(c.r[3] = sounds::list_push_back(c, g, game, list, value)?) }, Returns::R3),
    // `sub_824AD560`: erase a list's first node (16 bytes back to the allocator).
    port(0x824A_D560, |c, g, game| { let list = r(c, 3); sfx7::erase_first(c, g, game, list) }, Returns::D3),
    // `sub_824AD5E0(node)`: release a 0x128-byte speech map node (its string buffer, then the node).
    port(0x824A_D5E0, |c, g, game| sfx24::release_map_node(c, g, game), Returns::Nothing),
    // `sub_824AD6B8(out, map, value)`: insert into a map of int to fixed string; out = {node, inserted}.
    port(0x824A_D6B8, |c, g, game| { let (out, map, value) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx18::insert_unique(c, g, game, out, map, value)?) }, Returns::D3),
    // `sub_824AD7B8`: free a list's nodes to the board allocator.
    port(0x824A_D7B8, |c, g, game| sfx28::free_list_nodes(c, g, game), Returns::Nothing),
    // `sub_824AD828`: free a circular list's 0x1C-byte nodes to the board allocator `+0x5F4`.
    port(0x824A_D828, |c, g, game| sounds::free_board_list(c, g, game, 0x5F4, 0x1C, 0x80), Returns::Nothing),
    // `sub_824AD898(this, node)`: unlink a node, free it to the board allocator `+0x5F4`, count `+8` down.
    port(0x824A_D898, |c, g, game| { let (this, node_raw) = (r(c, 3), c.r[4]); let node = node_raw as u32; let (prev, next) = (g.u32(node.wrapping_add(4))?, g.u32(node)?); g.set_u32(prev, next)?; let (prev, next) = (g.u32(node.wrapping_add(4))?, g.u32(node)?); g.set_u32(next.wrapping_add(4), prev)?; sounds::board_free(c, g, game, 0x5F4, node_raw, 0x1C, 0x60)?; let count = g.u32(this.wrapping_add(8))?.wrapping_sub(1); g.set_u32(this.wrapping_add(8), count) }, Returns::Nothing),
    // `sub_824ADAA0(out, map, parent, value)`: a new node for the value under the parent, linked in and counted.
    port(0x824A_DAA0, |c, g, game| { let (out, map, parent, value) = (c.r[3], c.r[4], c.r[5], c.r[6]); Ok(c.r[3] = sfx18::insert_node(c, g, game, out, map, parent, value)?) }, Returns::D3),
    // `sub_824ADB78`: take a spin lock.
    port(0x824A_DB78, |c, g, _| sounds::spin_acquire(g, r(c, 3)), Returns::Nothing),
    // `sub_824ADC48`: allocate from the current context's heap through its virtual 2; that answer.
    port(0x824A_DC48, |c, g, game| { let (size, word) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx17::alloc_current(c, g, game, size, word)?) }, Returns::D3),
    // `sub_824ADCA0`: element `index` of a field view.
    port(0x824A_DCA0, |c, g, _| Ok(c.r[3] = u64::from(sounds::view_element(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824ADDD8`: field `0x5789_355E_D71A_35F2` of the collection `[r3]`, or the zero block.
    port(0x824A_DDD8, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x5789_355E_D71A_35F2, 0)?)), Returns::R3),
    // `sub_824ADE30`: field `0x780F5C816E00BDFC` of `[r3]`, or the zero block.
    port(0x824A_DE30, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x780F_5C81_6E00_BDFC, 0)?)), Returns::R3),
    // `sub_824ADE88`: field `0x204D_CC92_96DC_9400` of the collection `[r3]`, or the zero block.
    port(0x824A_DE88, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x204D_CC92_96DC_9400, 0)?)), Returns::R3),
    // `sub_824ADEE0(holder)`: the traffic car's speed-cap field, else the zero block.
    port(0x824A_DEE0, |c, g, game| sfx23::speed_cap(c, g, game), Returns::R3),
    // `sub_824ADF38`: field `0xEAA1_E029_8B6A_C1B8` of the collection `[r3]`, or the zero block.
    port(0x824A_DF38, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xEAA1_E029_8B6A_C1B8, 0)?)), Returns::R3),
    // `sub_824ADF90` / `sub_82484198`: a field of `[r3]`, element `r4`, or the zero block.
    port(0x824A_DF90, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x6364_64FB_AD0D_71A3, r(c, 4))?)), Returns::R3),
    // `sub_824AE098(this)`: the SFXCTL base constructor (vtable 0x822FCFE0, `+0x70` from the field 0xA6F853B935E46E5F); this.
    port(0x824A_E098, |c, g, game| boot::sfxctl_base(c, g, game), Returns::D3),
    // `sub_824AE178`: the angle from a frame's direction to the 3DObjPos emitter.
    port(0x824A_E178, |c, g, _| Ok(c.r[3] = u64::from(sfx::emitter_angle(g, r(c, 3))?)), Returns::R3),
    // `sub_824AE418`: how far the 3DObjPos facing turned.
    port(0x824A_E418, |c, g, _| Ok(c.r[3] = u64::from(sfx::facing_turn(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824AE6E0`: place an emitter for its sound (angles and distances).
    port(0x824A_E6E0, |c, g, game| { let this = r(c, 3); objects::place_emitter(c, g, game, this) }, Returns::Nothing),
    // `sub_824AEB28` / `sub_824AEC70`: the listener's 3DObjPos blocks, then place the emitter; the emitter's flags.
    port(0x824A_EB28, |c, g, game| { let this = r(c, 3); sfx3::listener_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824AEC60`: detach the 3DObjPos emitter.
    port(0x824A_EC60, |c, g, _| sfx::detach_emitter(g, r(c, 3)), Returns::Nothing),
    port(0x824A_EC70, |c, g, game| { let this = r(c, 3); sfx3::emitter_flags(c, g, game, this) }, Returns::Nothing),
    // `sub_824AEE60`: track an emitter's approach to the listener.
    port(0x824A_EE60, |c, g, game| { let this = r(c, 3); objects::track_approach(c, g, game, this) }, Returns::Nothing),
    // `sub_824AF1C8`: a counted reference to collection `0xD7EDBD362D7D2152` of class `0xB29C3B2C13D96482`.
    port(0x824A_F1C8, |c, g, game| leaves::bind(g, game, r(c, 3), 0xB29C_3B2C_13D9_6482, 0xD7ED_BD36_2D7D_2152), Returns::R3),
    // `sub_824AF240` / `sub_824C2870` / `sub_824C5910`: a MixMap controller owner's output readers.
    port(0x824A_F240, |c, g, _| Ok(c.r[3] = u64::from(controller::owner_read_gain(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824AF280`: a parameter block with a level clamped to 0..=100.
    port(0x824A_F280, |c, g, game| csis::post_spec(c, g, game, &csis::F048), Returns::D3),
    // `sub_824AF368`: set up and post a parameter block.
    port(0x824A_F368, |c, g, game| csis::post_spec(c, g, game, &sfx7::F058), Returns::D3),
    // `sub_824AF498`: set up and post a parameter block (one argument on the stack).
    port(0x824A_F498, |c, g, game| csis::post_spec(c, g, game, &csis::EE28), Returns::D3),
    // `sub_824AF678`: set up and post a parameter block (four arguments on the stack).
    port(0x824A_F678, |c, g, game| csis::post_spec(c, g, game, &csis::EE30), Returns::D3),
    // `sub_824AF8C8`: set up and post a parameter block (two arguments on the stack).
    port(0x824A_F8C8, |c, g, game| csis::post_spec(c, g, game, &sfx6::EE40), Returns::D3),
    // `sub_824AFAD8`: set up and post a parameter block (eight arguments on the stack).
    port(0x824A_FAD8, |c, g, game| csis::post_spec(c, g, game, &csis::EE48), Returns::D3),
    // `sub_824AFDD0`: set up and post a parameter block.
    port(0x824A_FDD0, |c, g, game| csis::post_spec(c, g, game, &csis::EE58), Returns::D3),
    // `sub_824AFF48`: set up and post a parameter block.
    port(0x824A_FF48, |c, g, game| csis::post_spec(c, g, game, &csis::EE60), Returns::D3),
    // `sub_824B0080`: set up and post a parameter block.
    port(0x824B_0080, |c, g, game| csis::post_spec(c, g, game, &csis::EE70), Returns::D3),
    // `sub_824B0248`: set up and post a parameter block.
    port(0x824B_0248, |c, g, game| csis::post_spec(c, g, game, &csis::EE78), Returns::D3),
    // `sub_824B0388`: set up and post a parameter block.
    port(0x824B_0388, |c, g, game| csis::post_spec(c, g, game, &csis::EE88), Returns::D3),
    // `sub_824B0520`: set up and post a parameter block.
    port(0x824B_0520, |c, g, game| csis::post_spec(c, g, game, &csis::EE90), Returns::D3),
    // `sub_824B0670`: set up and post a parameter block.
    port(0x824B_0670, |c, g, game| csis::post_spec(c, g, game, &csis::EEA0), Returns::D3),
    // `sub_824B0788`: an SFXCTL class getter: the descriptor 0x8302CF70 (`lis`-built, sign-extended).
    port(0x824B_0788, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CF70; Ok(()) }, Returns::D3),
    // `sub_824B07A8(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249B24, pool 0x8302CF70), then `sub_824AE098`, vtable 0x822FD148.
    port(0x824B_07A8, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9B24, 0x8302_CF70, boot::Made::Vtable(0x822F_D148)), Returns::D3),
    // `sub_824B0890(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249B4C, pool 0x8302CF80), then `sub_824AE098`, vtable 0x822FD190.
    port(0x824B_0890, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9B4C, 0x8302_CF80, boot::Made::Vtable(0x822F_D190)), Returns::D3),
    // `sub_824B0958`: an SFXCTL class getter: the descriptor 0x8302CF90 (`lis`-built, sign-extended).
    port(0x824B_0958, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CF90; Ok(()) }, Returns::D3),
    // `sub_824B0978(flag)`: an SFXCTL factory: 0x330 bytes (name 0x82249B78, pool 0x8302CF90), then `sub_824B0A08`.
    port(0x824B_0978, |c, g, game| boot::component_factory(c, g, game, 0x330, 0x8224_9B78, 0x8302_CF90, boot::Made::Constructor(0x824B_0A08)), Returns::D3),
    // `sub_824B0A08(this)`: the PlayerPhysics component constructor (vtable 0x822FD1D4), then `sub_824B0A70`.
    port(0x824B_0A08, |c, g, game| boot::player_physics_component(c, g, game), Returns::D3),
    // `sub_824B0A70`: reset the board sound state.
    port(0x824B_0A70, |c, g, _| sounds::reset_board_sound(g, r(c, 3)), Returns::Nothing),
    // `sub_824B0C48`: reset the vectors.
    port(0x824B_0C48, |c, g, game| { let this = r(c, 3); sounds::reset_vectors(c, g, game, this) }, Returns::Nothing),
    // `sub_824B0DA0`: a thunk to `sub_824B0A70`.
    port(0x824B_0DA0, |c, g, game| { call(c, g, game, 0x824B_0A70, 0, &[])?; Ok(()) }, Returns::Nothing),
    // `sub_824B0DA8` (virtual): the board's sound state from its player's voice record, then the controller levels.
    port(0x824B_0DA8, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::sync_board_state(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824B19C8`: the board's controller channels.
    port(0x824B_19C8, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::controller_levels(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824B2088`: how much the listener faces a direction, as level 3.
    port(0x824B_2088, |c, g, game| { let (this, a, b) = (r(c, 3), r(c, 4), r(c, 5)); sfx2::facing_level(c, g, game, this, a, b) }, Returns::Nothing),
    // `sub_824B2210(this, n)`: an SFXCTL selector: 0 -> 1, 1 -> 2, else -1.
    port(0x824B_2210, |c, _, _| boot::select(c, &[1, 2]), Returns::D3),
    // `sub_824B2238(this, child)`: an SFXCTL child slot: kind 1 to `+0x1C`, kind 2 to `+0x20`.
    port(0x824B_2238, |c, g, _| boot::child_slot(c, g, &[(1, 0x1C), (2, 0x20)]), Returns::D3),
    // `sub_824B2268` / `sub_827A0F58`: which of two thresholds `f1` reaches.
    port(0x824B_2268, |c, g, game| { let holder = g.u32(g.u32(leaves::ATTRIB_CACHE)?.wrapping_add(0x18))?; Ok(c.r[3] = u64::from(leaves::tier(g, game, holder, 0x6D3D_91A9_BA7A_DCDC, 0x2A70_BB8A_3825_74E4, c.f[1])?)) }, Returns::R3),
    // `sub_824B2350`: a slot's value and tier.
    port(0x824B_2350, |c, g, game| leaves::set_slot(g, game, r(c, 3), r(c, 4), c.f[1]), Returns::Nothing),
    // `sub_824B23C8`: whether an object may play.
    port(0x824B_23C8, |c, g, _| Ok(c.r[3] = u64::from(leaves::may_play(g, r(c, 3))?)), Returns::R3),
    // `sub_824B2430`: the board's three levels from a keyed collection, or their hold.
    port(0x824B_2430, |c, g, game| { let (this, key) = (r(c, 3), c.r[4]); sounds::board_levels(c, g, game, this, key) }, Returns::Nothing),
    // `sub_824B2580`: an SFXCTL class getter: the descriptor 0x8302CFA0 (`lis`-built, sign-extended).
    port(0x824B_2580, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CFA0; Ok(()) }, Returns::D3),
    // `sub_824B25A0(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249BA8, pool 0x8302CFA0), then `sub_824AE098`, vtable 0x822FC3E0.
    port(0x824B_25A0, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9BA8, 0x8302_CFA0, boot::Made::Vtable(0x822F_C3E0)), Returns::D3),
    // `sub_824B2668`: an SFXCTL class getter: the descriptor 0x8302CFB0 (`lis`-built, sign-extended).
    port(0x824B_2668, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CFB0; Ok(()) }, Returns::D3),
    // `sub_824B2688(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249BD8, pool 0x8302CFB0), then `sub_824AE098`, vtable 0x822FC428.
    port(0x824B_2688, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9BD8, 0x8302_CFB0, boot::Made::Vtable(0x822F_C428)), Returns::D3),
    // `sub_824B2750`: an SFXCTL class getter: the descriptor 0x8302CFC0 (`lis`-built, sign-extended).
    port(0x824B_2750, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CFC0; Ok(()) }, Returns::D3),
    // `sub_824B2770(kind)`: `SFXCTL_TrafficCarPhysics`' factory: from the state heap by name (kind 0) or the current heap, its fields set; the object or 0.
    port(0x824B_2770, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_traffic_car_physics(c, g, game, kind)?) }, Returns::D3),
    // `sub_824B28A8(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x28` = owner.
    port(0x824B_28A8, |c, g, _| boot::set_owner(c, g, &[0x10, 0x28], None), Returns::D3),
    // `sub_824B28B8`: SFXCTL_TrafficCarPhysics' reset (vectors cleared and pushed to the sinks).
    port(0x824B_28B8, |c, g, game| sfx23::reset_traffic_car_physics(c, g, game), Returns::Nothing),
    // `sub_824B2A28(this, dt)`: SFXCTL_TrafficCarPhysics' update (position, heading, slewed relative speed).
    port(0x824B_2A28, |c, g, game| sfx23::update_traffic_car_physics(c, g, game), Returns::Nothing),
    // `sub_824B2E48(this, n)`: an SFXCTL selector: 0 -> 1, 1 -> 2, 2 -> 3, else -1.
    port(0x824B_2E48, |c, _, _| boot::select(c, &[1, 2, 3]), Returns::D3),
    // `sub_824B2E80(this, child)`: an SFXCTL child slot: kind 1 to `+0x1C`, kind 2 to `+0x20`, kind 3 to `+0x24`.
    port(0x824B_2E80, |c, g, _| boot::child_slot(c, g, &[(1, 0x1C), (2, 0x20), (3, 0x24)]), Returns::D3),
    // `sub_824B2EE0(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249C40, pool 0x8302CFD0), then `sub_824AE098`, vtable 0x822FBFC0.
    port(0x824B_2EE0, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9C40, 0x8302_CFD0, boot::Made::Vtable(0x822F_BFC0)), Returns::D3),
    // `sub_824B2FA8`: an SFXCTL class getter: the descriptor 0x8302CFE0 (`lis`-built, sign-extended).
    port(0x824B_2FA8, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CFE0; Ok(()) }, Returns::D3),
    // `sub_824B2FC8(kind)`: `SFXCTL_PedestrianPhysics`' factory; the object or 0.
    port(0x824B_2FC8, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_pedestrian_physics(c, g, game, kind)?) }, Returns::D3),
    // `sub_824B3110(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x20` = owner; kind 0: `owner + 0xA4` = this.
    port(0x824B_3110, |c, g, _| boot::set_owner(c, g, &[0x10, 0x20], Some(0xA4)), Returns::D3),
    // `sub_824B3550`: an SFXCTL class getter: the descriptor 0x8302CFF0 (`lis`-built, sign-extended).
    port(0x824B_3550, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_CFF0; Ok(()) }, Returns::D3),
    // `sub_824B3570(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249CA8, pool 0x8302CFF0), then `sub_824AE098`, vtable 0x822FC398.
    port(0x824B_3570, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9CA8, 0x8302_CFF0, boot::Made::Vtable(0x822F_C398)), Returns::D3),
    // `sub_824B3638`: the SFX objects' base deleting destructor.
    port(0x824B_3638, |c, g, game| sfx28::delete_sfx_object(c, g, game), Returns::D3),
    // `sub_824B36B8(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249CD0, pool 0x8302D000), then `sub_824AE098`, vtable 0x822FC008.
    port(0x824B_36B8, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9CD0, 0x8302_D000, boot::Made::Vtable(0x822F_C008)), Returns::D3),
    // `sub_824B37A0(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249CF4, pool 0x8302D010), then `sub_824AE098`, vtable 0x822FC050.
    port(0x824B_37A0, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9CF4, 0x8302_D010, boot::Made::Vtable(0x822F_C050)), Returns::D3),
    // `sub_824B3888(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249D1C, pool 0x8302D020), then `sub_824AE098`, vtable 0x822FC098.
    port(0x824B_3888, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9D1C, 0x8302_D020, boot::Made::Vtable(0x822F_C098)), Returns::D3),
    // `sub_824B3970(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249D44, pool 0x8302D030), then `sub_824AE098`, vtable 0x822FC0E0.
    port(0x824B_3970, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9D44, 0x8302_D030, boot::Made::Vtable(0x822F_C0E0)), Returns::D3),
    // `sub_824B3A38`: an SFXCTL class getter: the descriptor 0x8302D040 (`lis`-built, sign-extended).
    port(0x824B_3A38, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_D040; Ok(()) }, Returns::D3),
    // `sub_824B3A58(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249D74, pool 0x8302D040), then `sub_824AE098`, vtable 0x822FC320.
    port(0x824B_3A58, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9D74, 0x8302_D040, boot::Made::Vtable(0x822F_C320)), Returns::D3),
    // `sub_824B3B20`: a movable prop's 0x8C loop event, clamped and registered.
    port(0x824B_3B20, |c, g, game| sfx23::construct_prop_event(c, g, game), Returns::D3),
    // `sub_824B3F50`: the sliding prop's 0x8C loop event, clamped and registered.
    port(0x824B_3F50, |c, g, game| sfx25::construct_slide_event(c, g, game), Returns::D3),
    // `sub_824B4380`: the skate prop's 0xCC rolling event, clamped and registered.
    port(0x824B_4380, |c, g, game| sfx25::construct_skate_roll_event(c, g, game), Returns::D3),
    // `sub_824B49D0`: the skate prop's 0xDC sliding event, clamped and registered.
    port(0x824B_49D0, |c, g, game| sfx25::construct_skate_slide_event(c, g, game), Returns::D3),
    // `sub_824B5058(this, kind)`: the skate prop's 0x28 rolling cue, registered.
    port(0x824B_5058, |c, g, game| sfx25::construct_roll_cue(c, g, game), Returns::D3),
    // `sub_824B5148(this, kind)`: the skate prop's 0x28 sliding cue, registered.
    port(0x824B_5148, |c, g, game| sfx25::construct_slide_cue(c, g, game), Returns::D3),
    // `sub_824B52A0`: a counted reference to a collection of class `0xB05F_7C74_C63A_CFB8`.
    port(0x824B_52A0, |c, g, game| leaves::bind(g, game, r(c, 3), 0xB05F_7C74_C63A_CFB8, c.r[4]), Returns::R3),
    // `sub_824B5308(ref)`: point the reference at the prop class's default collection.
    port(0x824B_5308, |c, g, game| sfx23::bind_default_prop(c, g, game), Returns::Nothing),
    // `sub_824B5368`: an SFXCTL class getter: the descriptor 0x8302D050 (`lis`-built, sign-extended).
    port(0x824B_5368, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_D050; Ok(()) }, Returns::D3),
    // `sub_824B5388(flag)`: an SFXCTL factory: 0xC0 bytes (name 0x82249DAC, pool 0x8302D050), then `sub_824B5418`.
    port(0x824B_5388, |c, g, game| boot::component_factory(c, g, game, 0xC0, 0x8224_9DAC, 0x8302_D050, boot::Made::Constructor(0x824B_5418)), Returns::D3),
    // `sub_824B5418(this)`: `SFXCTL_DynamicObjectPhysics`' constructor (r3 is left as this).
    port(0x824B_5418, |c, g, _| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_dynamic_object_physics(g, this)?) }, Returns::Nothing),
    // `sub_824B54D8`: SFXCTL_DynamicObjectPhysics' reset (a leaf).
    port(0x824B_54D8, |c, g, game| sfx28::reset_dynamic_object_physics(c, g, game), Returns::Nothing),
    // `sub_824B5558`: SFXCTL_DynamicObjectPhysics' update (position, speed, spin, material, moving level).
    port(0x824B_5558, |c, g, game| sfx23::update_dynamic_object_physics(c, g, game), Returns::Nothing),
    // `sub_824B5D70(this, value)`: 0 for a zero value (all 64 bits), else -1.
    port(0x824B_5D70, |c, _, _| { c.r[3] = if c.r[4] == 0 { 0 } else { u64::MAX }; Ok(()) }, Returns::D3),
    // `sub_824B5D80`: byte `+0x74` outside replays.
    port(0x824B_5D80, |c, g, _| Ok(c.r[3] = u64::from(sounds::session_byte(g, r(c, 3))?)), Returns::R3),
    // `sub_824B5E68`: a folded curve of field `0x236D142D62E4371F` / `0x4B8CDA79621CBA3A`.
    port(0x824B_5E68, |c, g, game| { let (this, mode, value) = (r(c, 3), r(c, 4), r(c, 5)); Ok(c.f[1] = sounds::folded_curve(g, game, this, mode, value, (0x236D_142D_62E4_371F, 0x4B8C_DA79_621C_BA3A))?) }, Returns::F1),
    // `sub_824B5F70`: a folded curve of field `0x5BFB8FD7ADC6AACB` / `0x784571C0E02B5B8E`.
    port(0x824B_5F70, |c, g, game| { let (this, mode, value) = (r(c, 3), r(c, 4), r(c, 5)); Ok(c.f[1] = sounds::folded_curve(g, game, this, mode, value, (0x5BFB_8FD7_ADC6_AACB, 0x7845_71C0_E02B_5B8E))?) }, Returns::F1),
    // `sub_824B6078`: an SFXCTL class getter: the descriptor 0x8302D060 (`lis`-built, sign-extended).
    port(0x824B_6078, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_D060; Ok(()) }, Returns::D3),
    // `sub_824B6098(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249DDC, pool 0x8302D060), then `sub_824AE098`, vtable 0x822FC4E8.
    port(0x824B_6098, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9DDC, 0x8302_D060, boot::Made::Vtable(0x822F_C4E8)), Returns::D3),
    // `sub_824B6160`: an SFXCTL class getter: the descriptor 0x8302D070 (`lis`-built, sign-extended).
    port(0x824B_6160, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_D070; Ok(()) }, Returns::D3),
    // `sub_824B6180(flag)`: an SFXCTL factory: 0x60 bytes (name 0x82249E08 "SFXCTL_SpeakerPhysics", pool 0x8302D070), the header with vtable 0x822FC52C, `+0x20` 0.
    port(0x824B_6180, |c, g, game| boot::component_factory(c, g, game, 0x60, 0x8224_9E08, 0x8302_D070, boot::Made::Header(0x822F_C52C, &[boot::Field::W(0x20, 0)])), Returns::D3),
    // `sub_824B6288`: SFXCTL_DynamicObjectPhysics' reset.
    port(0x824B_6288, |c, g, game| sfx23::reset_dynamic_object_physics(c, g, game), Returns::Nothing),
    // `sub_824B65E8(this, child)`: an SFXCTL child slot: kind 0 to `+0x1C`.
    port(0x824B_65E8, |c, g, _| boot::child_slot(c, g, &[(0, 0x1C)]), Returns::D3),
    // `sub_824B6620(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249E3C, pool 0x8302D080), then `sub_824AE098`, vtable 0x822FC560.
    port(0x824B_6620, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9E3C, 0x8302_D080, boot::Made::Vtable(0x822F_C560)), Returns::D3),
    // `sub_824B6708(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249E74, pool 0x8302D090), then `sub_824AE098`, vtable 0x822FC5A8.
    port(0x824B_6708, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9E74, 0x8302_D090, boot::Made::Vtable(0x822F_C5A8)), Returns::D3),
    // `sub_824B67D0`: an SFXCTL class getter: the descriptor 0x8302D0A0 (`lis`-built, sign-extended).
    port(0x824B_67D0, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_D0A0; Ok(()) }, Returns::D3),
    // `sub_824B67F0(flag)`: an SFXCTL factory: 0x60 bytes ("SFXCTL_NISCharacterPhysics", pool 0x8302D0A0), vtable 0x822FC5EC.
    port(0x824B_67F0, |c, g, game| boot::component_factory(c, g, game, 0x60, 0x8224_9EAC, 0x8302_D0A0, boot::Made::Header(0x822F_C5EC, &[boot::Field::W(0x1C, 0), boot::Field::W(0x20, 0)])), Returns::D3),
    // `sub_824B6900(this, child)`: an SFXCTL child slot: kind 1 to `+0x1C`.
    port(0x824B_6900, |c, g, _| boot::child_slot(c, g, &[(1, 0x1C)]), Returns::D3),
    // `sub_824B6B40(flag)`: an SFXCTL factory: 0x80 bytes (name 0x82249EE4, pool 0x8302D0B0), then `sub_824AE098`, vtable 0x822FC620.
    port(0x824B_6B40, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_9EE4, 0x8302_D0B0, boot::Made::Vtable(0x822F_C620)), Returns::D3),
    // `sub_824B6C08`: an SFXCTL class getter: the descriptor 0x8302D0C0 (`lis`-built, sign-extended).
    port(0x824B_6C08, |c, _, _| { c.r[3] = 0xFFFF_FFFF_8302_D0C0; Ok(()) }, Returns::D3),
    // `sub_824B6C28(flag)`: an SFXCTL factory: 0x90 bytes (name 0x82249F18, pool 0x8302D0C0), then `sub_824B6CB8`.
    port(0x824B_6C28, |c, g, game| boot::component_factory(c, g, game, 0x90, 0x8224_9F18, 0x8302_D0C0, boot::Made::Constructor(0x824B_6CB8)), Returns::D3),
    // `sub_824B6CB8(this)`: a component constructor (vtable 0x822FC664, `boot::FIELDS_824B6CB8`).
    port(0x824B_6CB8, |c, g, _| boot::sfxctl_component(c, g, 0x822F_C664, boot::FIELDS_824B6CB8), Returns::D3),
    // `sub_824B6D50`: zero three vectors and hand them to the target.
    port(0x824B_6D50, |c, g, game| { let this = r(c, 3); sfx2::reset_vectors(c, g, game, this) }, Returns::Nothing),
    // `sub_824B6E18`: clear a track's flags, counters and levels.
    port(0x824B_6E18, |c, g, _| sounds::clear_track_state(g, r(c, 3)), Returns::Nothing),
    // `sub_824B6E80`: refresh an object from its game record.
    port(0x824B_6E80, |c, g, _| sfx::refresh_from_record(g, r(c, 3)), Returns::Nothing),
    // `sub_824B7058(this, value)`: 1 for a zero value (all 64 bits), else 0xFFFFFFFF.
    port(0x824B_7058, |c, _, _| { c.r[3] = if c.r[4] == 0 { 1 } else { 0xFFFF_FFFF }; Ok(()) }, Returns::D3),
    // `sub_824B7070`: set up and post a parameter block.
    port(0x824B_7070, |c, g, game| csis::post_spec(c, g, game, &csis::EED0), Returns::D3),
    // `sub_824B71C0`: set up and post a parameter block.
    port(0x824B_71C0, |c, g, game| csis::post_spec(c, g, game, &csis::EED8), Returns::D3),
    // `sub_824B72D8`: a parameter block with two clamped words.
    port(0x824B_72D8, |c, g, game| csis::post_spec(c, g, game, &csis::EEE0), Returns::D3),
    // `sub_824B73E0`: set up and post a parameter block (seventeen arguments on the stack).
    port(0x824B_73E0, |c, g, game| csis::post_spec(c, g, game, &csis::EEE8), Returns::D3),
    // `sub_824B7A40`: field `0xD489344C_EDEE5036` of the collection `[r3]`, or the zero block.
    port(0x824B_7A40, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xD489_344C_EDEE_5036, 0)?)), Returns::R3),
    // `sub_824B7A98`: a fixed field of `[r3]`, or the zero block.
    port(0x824B_7A98, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xCCDF_ABBA_EEA3_3EAE, 0)?)), Returns::R3),
    port(0x824B_7AF0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x9326_AEAC_6E05_3997, 0)?)), Returns::R3),
    // `sub_824B7BA0`: a fixed field of `[r3]`, or the zero block.
    port(0x824B_7BA0, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x3A6C_B880_9410_A268, 0)?)), Returns::R3),
    // `sub_824B7C18(flag)`: an SFXCTL factory: 0x1F8 bytes (name 0x82249F44, pool 0x8302D0D0), then `sub_824B7CA8`.
    port(0x824B_7C18, |c, g, game| boot::component_factory(c, g, game, 0x1F8, 0x8224_9F44, 0x8302_D0D0, boot::Made::Constructor(0x824B_7CA8)), Returns::D3),
    // `sub_824B7CA8(this)`: `SFXObj_Contacts`' constructor with its attributes; this.
    port(0x824B_7CA8, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_contacts(c, g, game, this)?) }, Returns::D3),
    // `sub_824B7EF0`: SFXObj_Contacts' deleting destructor.
    port(0x824B_7EF0, |c, g, game| sfx28::delete_contacts(c, g, game), Returns::D3),
    // `sub_824B7F70`: reset the skater's sound state.
    port(0x824B_7F70, |c, g, game| sounds::reset_skater_sounds(c, g, game), Returns::Nothing),
    // `sub_824B81D8(this, child)`: an SFXCTL child slot: kind 0 to `+0x20`.
    port(0x824B_81D8, |c, g, _| boot::child_slot(c, g, &[(0, 0x20)]), Returns::D3),
    // `sub_824B81F0`: flag a grandchild.
    port(0x824B_81F0, |c, g, _| sfx::flag_grandchild(g, r(c, 3)), Returns::Nothing),
    // `sub_824B8218`: the board tick.
    port(0x824B_8218, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_board(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824B8310`: replace splice group `i` (value from `sub_824C0CF8`).
    port(0x824B_8310, |c, g, game| { let (this, i, quiet) = (r(c, 3), r(c, 4), c.r[5]); sounds::restart_splice_quiet(c, g, game, this, i, quiet) }, Returns::Nothing),
    // `sub_824B8448`: replace a splice slot's group.
    port(0x824B_8448, |c, g, game| { let (this, index) = (r(c, 3), r(c, 4)); sounds::restart_splice_slot(c, g, game, this, index) }, Returns::Nothing),
    // `sub_824B85B0`: start and stop the two edge sounds on the player's edge bytes.
    port(0x824B_85B0, |c, g, game| { let this = r(c, 3); sounds::edge_sounds(c, g, game, this) }, Returns::Nothing),
    // `sub_824B86E0`: the wheel-contact sounds (landings by how many wheels touched, channels 3-5).
    port(0x824B_86E0, |c, g, game| { let (this, quiet) = (r(c, 3), c.r[4]); sounds::wheel_contacts(c, g, game, this, quiet) }, Returns::Nothing),
    // `sub_824B8D48`: start a sound in a free slot.
    port(0x824B_8D48, |c, g, game| { let (this, key, count, single) = (r(c, 3), c.r[4], c.r[5], c.r[6]); sounds::start_slot_voice(c, g, game, this, key, count, single) }, Returns::Nothing),
    // `sub_824B90D8`: the ground contact sounds and channels 0, 1 and 6.
    port(0x824B_90D8, |c, g, game| { let this = r(c, 3); sounds::tick_ground_contact(c, g, game, this) }, Returns::Nothing),
    // `sub_824B9268`: make a wheel's sub-sensor splice sound.
    port(0x824B_9268, |c, g, game| { let (this, kind, index, level) = (r(c, 3), c.r[4], r(c, 6), c.f[1]); sounds::make_wheel_splice(c, g, game, this, kind, index, level) }, Returns::Nothing),
    // `sub_824B9508`: the wheel splice of the kind the state picks.
    port(0x824B_9508, |c, g, game| { let this = r(c, 3); sounds::make_state_wheel_splice(c, g, game, this) }, Returns::Nothing),
    // `sub_824B95A0`: the wheel-contact timers and splices.
    port(0x824B_95A0, |c, g, game| { let this = r(c, 3); sounds::tick_wheel_contacts(c, g, game, this) }, Returns::Nothing),
    // `sub_824B97A8`: the indexed splice group.
    port(0x824B_97A8, |c, g, game| { let (this, index) = (r(c, 3), c.r[4]); sounds::start_indexed_splice(c, g, game, this, index) }, Returns::Nothing),
    // `sub_824B9948`: start the threshold splices.
    port(0x824B_9948, |c, g, game| { let this = r(c, 3); sounds::start_threshold_splices(c, g, game, this) }, Returns::Nothing),
    // `sub_824B9AD8` / `sub_824BA3F0`: the contact sound (by index; by state).
    port(0x824B_9AD8, |c, g, game| Ok(c.r[3] = u64::from(sfx3::contact_sound_indexed(g, game, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 1))?)), Returns::R3),
    // `sub_824B9CC8`: restart the contact splicer.
    port(0x824B_9CC8, |c, g, game| { let (this, mode) = (r(c, 3), c.r[4]); sounds::start_contact_splicer(c, g, game, this, mode) }, Returns::Nothing),
    // `sub_824BA310` / `sub_824BA390`: the owner's contact state; the class of the surface under it.
    port(0x824B_A310, |c, g, game| Ok(c.r[3] = u64::from(sfx2::contact_state(g, game, r(c, 3))?)), Returns::R3),
    port(0x824B_A390, |c, g, game| Ok(c.r[3] = u64::from(sfx2::contact_class(g, game, r(c, 3), r(c, 4))?)), Returns::R3),
    port(0x824B_A3F0, |c, g, game| Ok(c.r[3] = u64::from(sfx3::contact_sound(g, game, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7), r(c, 1))?)), Returns::R3),
    // `sub_824BA630`: the surface voices: the splice group remade with the owner on, the first flagged row's collision levels, the `+0x1F0` sound remade on the player's `+0x301`/`+0x308`, then (2, level) from the flagged rows' counts.
    port(0x824B_A630, |c, g, game| { let this = r(c, 3); sfx11::tick_surface_voices(c, g, game, this) }, Returns::Nothing),
    // `sub_824BB0E0`: queue the landing collision.
    port(0x824B_B0E0, |c, g, game| { let this = r(c, 3); sounds::queue_landing(c, g, game, this) }, Returns::Nothing),
    // `sub_824BB330`: start the state splicer once per arming; 1 when it started.
    port(0x824B_B330, |c, g, game| { let this = r(c, 3); sounds::start_state_splicer(c, g, game, this) }, Returns::D3),
    // `sub_824BB540`: make the ride node.
    port(0x824B_B540, |c, g, game| { let this = r(c, 3); sounds::make_ride_node(c, g, game, this) }, Returns::Nothing),
    // `sub_824BB8D8`: replace the splice group at `+0x54`.
    port(0x824B_B8D8, |c, g, game| { let (this, value, x) = (r(c, 3), c.r[4], c.r[5]); sounds::replace_bus_splice(c, g, game, this, value, x, 0x54) }, Returns::Nothing),
    // `sub_824BBA00`: replace the splice group at `+0x5C`.
    port(0x824B_BA00, |c, g, game| { let (this, value, x) = (r(c, 3), c.r[4], c.r[5]); sounds::replace_bus_splice(c, g, game, this, value, x, 0x5C) }, Returns::Nothing),
    // `sub_824BBB28`: switch the bus splices on and off.
    port(0x824B_BB28, |c, g, game| { let this = r(c, 3); sounds::switch_bus_splices(c, g, game, this) }, Returns::Nothing),
    // `sub_824BBE40(this)`: `SFXObj_Contacts`' 11 attributes (r3 is the last lookup's).
    port(0x824B_BE40, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::load_contacts_attributes(c, g, game, this)?) }, Returns::Nothing),
    // `sub_824BC188`: the six wheels' impact collisions, after telling the `+0xC` object the world record's level.
    port(0x824B_C188, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); sfx9::wheel_collisions(c, g, game, this, x) }, Returns::Nothing),
    // `sub_824BCBA0`: the impact ids for a kind.
    port(0x824B_CBA0, |c, g, game| sfx2::impact_ids(g, game, r(c, 3), r(c, 4), r(c, 6), r(c, 7), r(c, 8), r(c, 9), c.f[1]), Returns::Nothing),
    // `sub_824BCCF8`: the band bounds of a sound, from its table entry or the board.
    port(0x824B_CCF8, |c, g, game| { let (this, kind, index, out, first, second, x) = (r(c, 3), c.r[4], r(c, 5), r(c, 7), r(c, 8), r(c, 9), c.f[1]); sounds::band_bounds(c, g, game, this, kind, index, out, first, second, x) }, Returns::Nothing),
    // `sub_824BCEB0`: poke the armed object and queue a row-0x62 contact collision, then disarm.
    port(0x824B_CEB0, |c, g, game| { let (this, kind, mode, count) = (r(c, 3), r(c, 4), c.r[6], c.r[7]); sfx8::queue_contact_collision(c, g, game, this, kind, mode, count) }, Returns::Nothing),
    // `sub_824BD000`: speed-driven collisions of the player's two rows, and the cooldown at `+0x124`.
    port(0x824B_D000, |c, g, game| { let this = r(c, 3); sfx8::speed_collisions(c, g, game, this) }, Returns::Nothing),
    // `sub_824BD358`: close a held episode (player `+0x2A4`): the owner-on event/tag posts and struct posts, or the owner-off table report and 0x2029/0x2031/0x207E post.
    port(0x824B_D358, |c, g, game| { let this = r(c, 3); sfx10::post_held_events(c, g, game, this) }, Returns::Nothing),
    // `sub_824BDA90`: the skater's speech (f1 dt): loudness flags, the cooldown, the remote line, the owner's call, the mode's speech kind and the emitter post.
    port(0x824B_DA90, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx12::tick_skater_speech(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824BE130`: the board's ten sound steps, while live.
    port(0x824B_E130, |c, g, game| { let this = r(c, 3); sounds::tick_live_sounds(c, g, game, this) }, Returns::Nothing),
    // `sub_824BE1B8`: tick or free the getter-driven splice groups and the sound at `+0x1F0`.
    port(0x824B_E1B8, |c, g, game| { let this = r(c, 3); sfx5::tick_groups(c, g, game, this) }, Returns::Nothing),
    // `sub_824BEA80`: a count scaled by a kind's Attrib factor.
    port(0x824B_EA80, |c, g, game| { let (a, b, kind) = (r(c, 4), r(c, 5), r(c, 6)); let n = sfx2::scaled_count(c, g, game, a, b, kind)?; Ok(c.r[3] = u64::from(n)) }, Returns::R3),
    // `sub_824BEBD8`: tick or drop the three getter-driven splice sounds at `+0x64`.
    port(0x824B_EBD8, |c, g, game| { let this = r(c, 3); sounds::tick_getter_sounds_64(c, g, game, this) }, Returns::Nothing),
    // `sub_824BED90`: tick or tear down the splicer's group.
    port(0x824B_ED90, |c, g, game| { let this = r(c, 3); sounds::tick_splicer_group(c, g, game, this) }, Returns::Nothing),
    // `sub_824BEEE8`: refill or drop the board block.
    port(0x824B_EEE8, |c, g, game| { let this = r(c, 3); sounds::refill_board_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824BF268`: tick the splice groups at `+0x54`/`+0x5C`.
    port(0x824B_F268, |c, g, game| { let this = r(c, 3); sounds::tick_plain_groups(c, g, game, this) }, Returns::Nothing),
    // `sub_824BF4A8`: tick the two getter-driven splice groups.
    port(0x824B_F4A8, |c, g, game| { let this = r(c, 3); sounds::tick_getter_splices(c, g, game, this) }, Returns::Nothing),
    // `sub_824BF5F8`: event 0x200E on the owner's slot.
    port(0x824B_F5F8, |c, g, game| { let this = r(c, 3); sounds::post_slot_event_200e(c, g, game, this) }, Returns::Nothing),
    // `sub_824BF728`: tick the four field-scaled splice groups.
    port(0x824B_F728, |c, g, game| { let this = r(c, 3); sounds::tick_scaled_groups(c, g, game, this) }, Returns::Nothing),
    // `sub_824BFA48`: the owner's pad slot amount, pulse and countdown to `sub_824F3260`.
    port(0x824B_FA48, |c, g, game| { let this = r(c, 3); sounds::tick_pad_slot(c, g, game, this) }, Returns::Nothing),
    // `sub_824BFB70`: a special surface id.
    port(0x824B_FB70, |c, g, _| Ok(c.r[3] = u64::from(sfx::special_surface(g, r(c, 3))?)), Returns::R3),
    // `sub_824BFBE0`: a sound's priority field by its band, kept when it wins.
    port(0x824B_FBE0, |c, g, game| { let (this, index, x) = (r(c, 3), r(c, 4), c.f[1]); let won = sounds::pick_priority(c, g, game, this, index, x)?; Ok(c.r[3] = u64::from(won)) }, Returns::R3),
    // `sub_824C01E8`: make the speed splice group.
    port(0x824C_01E8, |c, g, game| { let this = r(c, 3); sounds::start_speed_splice(c, g, game, this) }, Returns::Nothing),
    // `sub_824C0350`: the speed sound.
    port(0x824C_0350, |c, g, game| Ok(c.r[3] = u64::from(sfx3::speed_sound(g, game, r(c, 3), r(c, 4), r(c, 5), r(c, 1))?)), Returns::R3),
    // `sub_824C0660`: tick the held splice group at `+0x1C8`.
    port(0x824C_0660, |c, g, game| { let this = r(c, 3); sounds::tick_held_group_1c8(c, g, game, this) }, Returns::Nothing),
    // `sub_824C07D8`: make the set-0 splice group.
    port(0x824C_07D8, |c, g, game| { let this = r(c, 3); sounds::start_splice_0(c, g, game, this) }, Returns::Nothing),
    // `sub_824C0940`: tick the held splice group at `+0x170`.
    port(0x824C_0940, |c, g, game| { let this = r(c, 3); sounds::tick_held_group_170(c, g, game, this) }, Returns::Nothing),
    // `sub_824C0AB8`: a ratio as level 9.
    port(0x824C_0AB8, |c, g, game| { let this = r(c, 3); sfx2::push_ratio(c, g, game, this) }, Returns::Nothing),
    // `sub_824C0B90`: a word of the cache's `+0x6C` holder.
    port(0x824C_0B90, |c, g, game| Ok(c.r[3] = u64::from(sfx::tuning_word(g, game, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_824C0CF8`: a kind's word.
    port(0x824C_0CF8, |c, g, game| Ok(c.r[3] = u64::from(sounds::kind_word(g, game, r(c, 3))?)), Returns::R3),
    // `sub_824C0DA8`: replace the set-7 splice group.
    port(0x824C_0DA8, |c, g, game| { let this = r(c, 3); sounds::restart_splice_7(c, g, game, this) }, Returns::Nothing),
    // `sub_824C0F48`: tick the plain splice group at `+0x1E8`.
    port(0x824C_0F48, |c, g, game| { let this = r(c, 3); sounds::tick_plain_group_1e8(c, g, game, this) }, Returns::Nothing),
    // `sub_824C1090`: field `0xDAE803A0CBD286D1` of `[r3]`, or the zero block.
    port(0x824C_1090, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0xDAE8_03A0_CBD2_86D1, 0)?)), Returns::R3),
    // `sub_824C1108(flag)`: an SFXCTL factory: 0x9C bytes (name 0x82249F68, pool 0x8302D0E0), then `sub_824C1198`.
    port(0x824C_1108, |c, g, game| boot::component_factory(c, g, game, 0x9C, 0x8224_9F68, 0x8302_D0E0, boot::Made::Constructor(0x824C_1198)), Returns::D3),
    // `sub_824C1198(this)`: `SFXObj_Cracks`' constructor, its instance pointed at the default collection; this.
    port(0x824C_1198, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_cracks(c, g, game, this)?) }, Returns::D3),
    // `sub_824C12E8`: SFXObj_Cracks' deleting destructor.
    port(0x824C_12E8, |c, g, game| sfx28::delete_cracks(c, g, game), Returns::D3),
    // `sub_824C1378`: drop the four owned nodes at `+0x34`.
    port(0x824C_1378, |c, g, game| { let this = r(c, 3); for k in 0..4u32 { csis::drop_node(c, g, game, this.wrapping_add(0x34 + 4 * k), 0x80)?; } Ok(()) }, Returns::Nothing),
    // `sub_824C13D0`: make the four wheel blocks.
    port(0x824C_13D0, |c, g, game| { let this = r(c, 3); sounds::make_wheel_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824C14C8`: refresh the four wheel nodes.
    port(0x824C_14C8, |c, g, game| { let this = r(c, 3); sounds::refresh_wheel_nodes(c, g, game, this) }, Returns::Nothing),
    // `sub_824C1698`: the wheels' seam clicks.
    port(0x824C_1698, |c, g, game| { let (this, axis) = (r(c, 3), r(c, 4)); objects::seam_clicks(c, g, game, this, axis) }, Returns::Nothing),
    // `sub_824C1BA8`: rotate a vector about Y.
    port(0x824C_1BA8, |c, g, _| sfx::rotate_y(g, r(c, 3), r(c, 4), r(c, 5)), Returns::R3),
    // `sub_824C1CA0`: a wheel's contact grid cell along one axis.
    port(0x824C_1CA0, |c, g, game| Ok(c.r[3] = u64::from(objects::wheel_cell(g, game, r(c, 3), r(c, 4), r(c, 5), r(c, 1))?)), Returns::R3),
    // `sub_824C1DF8`: a wheel's contact entry.
    port(0x824C_1DF8, |c, g, game| { let (this, wheel, flag, transition) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); sfx2::wheel_contact(c, g, game, this, wheel, flag, transition) }, Returns::Nothing),
    // `sub_824C1F18`: refresh the four parameter blocks at `this+0x34..0x40` and redeliver them.
    port(0x824C_1F18, |c, g, game| { let this = r(c, 3); sfx4::refresh_four_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824C2428`: a wheel's seams entry.
    port(0x824C_2428, |c, g, game| Ok(c.r[3] = u64::from(sfx::wheel_seams(g, game, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_824C2580`: a counted reference to a collection of class `0x4CDD7CDC1A955D5C`.
    port(0x824C_2580, |c, g, game| leaves::bind(g, game, r(c, 3), 0x4CDD_7CDC_1A95_5D5C, c.r[4]), Returns::R3),
    // `sub_824C2608(flag)`: an SFXCTL factory: 0xA8 bytes (name 0x82249F84, pool 0x8302D0F0), then `sub_824C2698`.
    port(0x824C_2608, |c, g, game| boot::component_factory(c, g, game, 0xA8, 0x8224_9F84, 0x8302_D0F0, boot::Made::Constructor(0x824C_2698)), Returns::D3),
    // `sub_824C2698(this)`: a component constructor (vtable 0x822FC728, `boot::FIELDS_824C2698`).
    port(0x824C_2698, |c, g, _| boot::sfxctl_component(c, g, 0x822F_C728, boot::FIELDS_824C2698), Returns::D3),
    // `sub_824C27D0`: drop a track's nodes and delete its four objects.
    port(0x824C_27D0, |c, g, game| sounds::drop_track_objects(c, g, game), Returns::Nothing),
    port(0x824C_2870, |c, g, _| Ok(c.r[3] = u64::from(controller::owner_read_u16(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824C28B0`: the rolling slots.
    port(0x824C_28B0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_roll_slots(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824C2D00`: a surface row's mode scale.
    port(0x824C_2D00, |c, g, game| { let (kind, mode) = (r(c, 3), r(c, 4)); Ok(c.f[1] = sounds::surface_mode_scale(c, g, game, kind, mode)?) }, Returns::F1),
    // `sub_824C2E48`: a surface row's level by mode.
    port(0x824C_2E48, |c, g, game| { let (kind, mode) = (r(c, 3), r(c, 4)); Ok(c.r[3] = sounds::surface_level(c, g, game, kind, mode)?) }, Returns::R3),
    // `sub_824C2FA0`: a slot's first curve.
    port(0x824C_2FA0, |c, g, game| { let (this, kind, mode) = (r(c, 3), r(c, 4), r(c, 5)); Ok(c.f[1] = sounds::slot_curve_first(c, g, game, this, kind, mode)?) }, Returns::F1),
    // `sub_824C3190`: a slot's second curve.
    port(0x824C_3190, |c, g, game| { let (this, kind, mode) = (r(c, 3), r(c, 4), r(c, 5)); Ok(c.f[1] = sounds::slot_curve_second(c, g, game, this, kind, mode)?) }, Returns::F1),
    // `sub_824C3380`: a slot's first pitch curve.
    port(0x824C_3380, |c, g, game| { let (this, kind) = (r(c, 3), r(c, 4)); Ok(c.f[1] = sounds::slot_pitch_first(c, g, game, this, kind)?) }, Returns::F1),
    // `sub_824C34A8`: a slot's second pitch curve.
    port(0x824C_34A8, |c, g, game| { let (this, kind) = (r(c, 3), r(c, 4)); Ok(c.f[1] = sounds::slot_pitch_second(c, g, game, this, kind)?) }, Returns::F1),
    // `sub_824C35D0`: a slot's first voice ids.
    port(0x824C_35D0, |c, g, game| { let (kind, mode, flag, word) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); sounds::slot_ids_first(c, g, game, kind, mode, flag, word) }, Returns::Nothing),
    // `sub_824C37D8`: a slot's second voice ids.
    port(0x824C_37D8, |c, g, game| { let (kind, mode, flag, word) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); sounds::slot_ids_second(c, g, game, kind, mode, flag, word) }, Returns::Nothing),
    // `sub_824C39E0`: make or free the state block at `+0x28` on a state change, refresh both blocks, then `sub_824C42A8`.
    port(0x824C_39E0, |c, g, game| { let this = r(c, 3); sfx9::sync_state_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824C3FC8`: rebuild a slot's voice block.
    port(0x824C_3FC8, |c, g, game| { let (this, slot, kind, mode) = (r(c, 3), r(c, 4), c.r[5], c.r[6]); sounds::start_slot_block(c, g, game, this, slot, kind, mode) }, Returns::Nothing),
    // `sub_824C4138`: rebuild a slot's second voice block.
    port(0x824C_4138, |c, g, game| { let (this, slot) = (r(c, 3), r(c, 4)); sounds::restart_slot_block(c, g, game, this, slot) }, Returns::Nothing),
    // `sub_824C42A8`: tick or destroy the four scaled sounds at `+0x3C..=+0x48`.
    port(0x824C_42A8, |c, g, game| { let this = r(c, 3); sfx5::tick_scaled_sounds(c, g, game, this) }, Returns::Nothing),
    // `sub_824C45D0`: the timed events in the air and after landing (0x6062 to 0x6066, 0x2058, 0x2059) and their reset.
    port(0x824C_45D0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx9::post_air_events(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824C4C18`: set up and post a parameter block.
    port(0x824C_4C18, |c, g, game| csis::post_spec(c, g, game, &csis::EF78), Returns::D3),
    // `sub_824C4D50`: release three modules under the framework lock.
    port(0x824C_4D50, |c, g, game| { let this = r(c, 3); sfx2::release_three(c, g, game, this) }, Returns::Nothing),
    // `sub_824C4E90`: bind the collection referenced for a speed key.
    port(0x824C_4E90, |c, g, game| sounds::bind_keyed(c, g, game), Returns::Nothing),
    // `sub_824C4EF8`: field `0x79B8_671F_26F9_A0DD`'s element r4 of the collection `[r3]`, or the zero block.
    port(0x824C_4EF8, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x79B8_671F_26F9_A0DD, r(c, 4))?)), Returns::R3),
    // `sub_824C4F50(holder)`: the whoosh gate field, else the zero block.
    port(0x824C_4F50, |c, g, game| sfx23::whoosh_gate(c, g, game), Returns::R3),
    // `sub_824C4FC8(flag)`: an SFXCTL factory: 0x770 bytes (name 0x8224A014, pool 0x8302D100), then `sub_824C5058`.
    port(0x824C_4FC8, |c, g, game| boot::component_factory(c, g, game, 0x770, 0x8224_A014, 0x8302_D100, boot::Made::Constructor(0x824C_5058)), Returns::D3),
    // `sub_824C5058(this)`: `SFXObj_SkateBoard`'s constructor: channel sets, 13 sound slots, 4 patch banks, attributes; this.
    port(0x824C_5058, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_skateboard(c, g, game, this)?) }, Returns::D3),
    // `sub_824C5410`: SFXObj_SkateBoard's deleting destructor.
    port(0x824C_5410, |c, g, game| sfx28::delete_skateboard(c, g, game), Returns::D3),
    // `sub_824C5478`: SFXObj_SkateBoard's destructor.
    port(0x824C_5478, |c, g, game| sfx28::destroy_skateboard(c, g, game), Returns::Nothing),
    // `sub_824C54F8(this)`: shut and free the AudBoards and the nodes.
    port(0x824C_54F8, |c, g, game| sounds::reset_boards(c, g, game), Returns::Nothing),
    port(0x824C_5910, |c, g, _| Ok(c.r[3] = u64::from(controller::owner_read_pitch(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824C59A0(this, child)`: an SFXCTL child slot: kind 0 to `+0x24`, kind 1 to `+0x20`.
    port(0x824C_59A0, |c, g, _| boot::child_slot(c, g, &[(0, 0x24), (1, 0x20)]), Returns::D3),
    // `sub_824C59C8(this)`: make the four AudBoards and reset the channel state.
    port(0x824C_59C8, |c, g, game| sounds::init_boards(c, g, game), Returns::Nothing),
    // `sub_824C5BF8(this, key, a, b)`: bind the slot collection, request its bank by name (`sub_828DC158`) into slots a and b.
    port(0x824C_5BF8, |c, g, game| boot::request_slot_bank(c, g, game), Returns::Nothing),
    // `sub_824C5CA8`: sync the two truck slots to their surface kinds (block or grain voices), then tell the `+0xC` object (6, surface 9).
    port(0x824C_5CA8, |c, g, game| { let this = r(c, 3); sfx10::sync_truck_slots(c, g, game, this) }, Returns::Nothing),
    // `sub_824C6198`: the slot collection's curve channels and level block, the curve ticks, `+0x48C`, and the `+0x490` step toward 1 or 0.
    port(0x824C_6198, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx10::tick_slot_channels(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824C6A78`: the wheels tick.
    port(0x824C_6A78, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_wheels(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824C6B30`: a level in ten-thousandths.
    port(0x824C_6B30, |c, g, game| Ok(c.r[3] = u64::from(leaves::level_permyriad(g, game, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824C6BD8`: the board's rolling sounds.
    port(0x824C_6BD8, |c, g, game| { let this = r(c, 3); sounds::rolling_sounds(c, g, game, this) }, Returns::Nothing),
    // `sub_824C72F0`: whether the owner is moving.
    port(0x824C_72F0, |c, g, _| Ok(c.r[3] = u64::from(leaves::owner_moving(g, r(c, 3))?)), Returns::R3),
    // `sub_824C7388`: the skid surface.
    port(0x824C_7388, |c, g, game| Ok(c.r[3] = u64::from(sfx::skid_surface(g, game, r(c, 3))?)), Returns::R3),
    // `sub_824C7438`: open the skid object and make the skid block.
    port(0x824C_7438, |c, g, game| { let this = r(c, 3); sounds::make_skid_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824C7738`: the turn-following node.
    port(0x824C_7738, |c, g, game| { let this = r(c, 3); sounds::follow_turn_node(c, g, game, this) }, Returns::Nothing),
    // `sub_824C7A20`: refresh the block at `this+0x508` (dropped while the owner is not moving).
    port(0x824C_7A20, |c, g, game| { let this = r(c, 3); sfx5::refresh_moving_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824C7DD0`: refill the skid block.
    port(0x824C_7DD0, |c, g, game| { let this = r(c, 3); sounds::refill_skid_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824C80C0`: refill and post the parameter block at `+0x514`.
    port(0x824C_80C0, |c, g, game| { let this = r(c, 3); sounds::refill_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824C82A8`: a truck's surface.
    port(0x824C_82A8, |c, g, game| Ok(c.r[3] = u64::from(sfx::truck_surface(g, game, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_824C8370`: a surface's grain key and slots.
    port(0x824C_8370, |c, g, _| Ok(c.r[3] = sfx::surface_grain(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6))?), Returns::D3),
    // `sub_824C8588`: the owner's slewed intensity.
    port(0x824C_8588, |c, g, game| Ok(c.f[1] = sfx::slewed_intensity(g, game, r(c, 3))?), Returns::F1),
    // `sub_824C8798(this)`: clear `+0x4A8..+0x504`, then `sub_82B46770` under the message lock.
    port(0x824C_8798, |c, g, game| boot::clear_and_register(c, g, game), Returns::Nothing),
    // `sub_824C8878`: build a wheel's graphs.
    port(0x824C_8878, |c, g, game| { let (this, truck, wheel) = (r(c, 3), r(c, 4), r(c, 5)); objects::build_wheel_graphs(c, g, game, this, truck, wheel) }, Returns::Nothing),
    // `sub_824C9058`: post both trucks' parameters inside the bus lock.
    port(0x824C_9058, |c, g, game| { let this = r(c, 3); objects::post_truck_params(c, g, game, this) }, Returns::Nothing),
    // `sub_824C97B8`: a single from the Attrib cache's `+0x38` holder.
    port(0x824C_97B8, |c, g, game| Ok(c.f[1] = leaves::cache_single(g, game, r(c, 3))?), Returns::F1),
    // `sub_824C9830`: make the two speed nodes.
    port(0x824C_9830, |c, g, game| { let this = r(c, 3); sounds::make_speed_nodes(c, g, game, this) }, Returns::Nothing),
    // `sub_824C9948`: refresh the blocks at `this+0x518` / `this+0x51C` and redeliver them.
    port(0x824C_9948, |c, g, game| { let this = r(c, 3); sfx4::refresh_pair_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824C9F68`: the mode-following node.
    port(0x824C_9F68, |c, g, game| { let this = r(c, 3); sounds::follow_mode_node(c, g, game, this) }, Returns::Nothing),
    // `sub_824CA038`: refill the truck block.
    port(0x824C_A038, |c, g, game| { let this = r(c, 3); sounds::refill_truck_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824CA318`: random draws in the single and word ranges at `this+0x5C0`.
    port(0x824C_A318, |c, g, game| { let (this, single, word) = (r(c, 3), r(c, 4), r(c, 5)); sfx6::draw_ranges(c, g, game, this, single, word) }, Returns::Nothing),
    // `sub_824CA448`: the player state's tuning curve.
    port(0x824C_A448, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_state_curve(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824CA688`: a latched flag.
    port(0x824C_A688, |c, g, _| Ok(c.r[3] = u64::from(leaves::latch(g, r(c, 3))?)), Returns::R3),
    // `sub_824CA6E0`: a second latched flag.
    port(0x824C_A6E0, |c, g, _| Ok(c.r[3] = u64::from(leaves::latch_b(g, r(c, 3))?)), Returns::R3),
    // `sub_824CA738`: the slope levels.
    port(0x824C_A738, |c, g, game| { let this = r(c, 3); sfx2::slope_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824CA938(this)`: `SFXObj_SkateBoard`'s 19 attributes (r3 is the last lookup's).
    port(0x824C_A938, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::load_skateboard_attributes(c, g, game, this)?) }, Returns::Nothing),
    // `sub_824CAEC0`: publish the speed level under the framework lock.
    port(0x824C_AEC0, |c, g, game| { let this = r(c, 3); sfx2::speed_publish(c, g, game, this) }, Returns::Nothing),
    // `sub_824CB078`: the two random wobbles.
    port(0x824C_B078, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_wobbles(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824CB180`: the speed-scaled slot voice levels.
    port(0x824C_B180, |c, g, game| { let this = r(c, 3); sounds::tick_speed_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824CB3C8`: the flag-following node.
    port(0x824C_B3C8, |c, g, game| { let this = r(c, 3); sounds::follow_flag_node(c, g, game, this) }, Returns::Nothing),
    // `sub_824CB4C0`: refill the push block.
    port(0x824C_B4C0, |c, g, game| { let this = r(c, 3); sounds::refill_push_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824CB828`: the near-object flag and its 0x2010/0x202C event.
    port(0x824C_B828, |c, g, game| { let this = r(c, 3); sounds::near_object_event(c, g, game, this) }, Returns::Nothing),
    // `sub_824CBAC0`: the wheel-speed level (rate, capped and slewed) as the sound's id 5.
    port(0x824C_BAC0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::wheel_speed_level(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824CBD08(flag)`: an SFXCTL factory: 0x68 bytes (name 0x8224A0E8, pool 0x8302D110), then `sub_824CBD98`.
    port(0x824C_BD08, |c, g, game| boot::component_factory(c, g, game, 0x68, 0x8224_A0E8, 0x8302_D110, boot::Made::Constructor(0x824C_BD98)), Returns::D3),
    // `sub_824CBD98(this)`: a component constructor (vtable 0x822FC7B8, `boot::FIELDS_824CBD98`).
    port(0x824C_BD98, |c, g, _| boot::sfxctl_component(c, g, 0x822F_C7B8, boot::FIELDS_824CBD98), Returns::D3),
    // `sub_824CBEB0`: the surface ticks and the `+0x44` timer.
    port(0x824C_BEB0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_surface(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824CBF78`: the motion block and its two neighbours in turn.
    port(0x824C_BF78, |c, g, game| { let this = r(c, 3); sounds::in_turn(c, g, game, this, &[0x824C_C7D8, 0x824C_CE48, 0x824C_CFE8]) }, Returns::Nothing),
    // `sub_824CBFB8`: make the motion parameter block.
    port(0x824C_BFB8, |c, g, game| { let (this, mode) = (r(c, 3), c.r[4]); sounds::make_motion_block(c, g, game, this, mode) }, Returns::Nothing),
    // `sub_824CC590`: the value-following node.
    port(0x824C_C590, |c, g, game| { let (this, x) = (r(c, 3), c.r[4]); sounds::follow_value_node(c, g, game, this, x) }, Returns::Nothing),
    // `sub_824CC680`: the timed node.
    port(0x824C_C680, |c, g, game| { let (this, x, dt) = (r(c, 3), c.r[4], c.f[1]); sounds::time_node(c, g, game, this, x, dt) }, Returns::Nothing),
    // `sub_824CC7D8`: refresh the block at `this+0x24` from the player's motion, or drop it.
    port(0x824C_C7D8, |c, g, game| { let this = r(c, 3); sfx5::refresh_motion_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824CCE48`: refill or drop the `+0x28` parameter block.
    port(0x824C_CE48, |c, g, game| { let this = r(c, 3); sounds::refill_or_drop_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824CCFE8`: refill or drop the `+0x2C` parameter block.
    port(0x824C_CFE8, |c, g, game| { let this = r(c, 3); sounds::refill_or_drop_block_2c(c, g, game, this) }, Returns::Nothing),
    // `sub_824CD170`: slew a level toward its target.
    port(0x824C_D170, |c, g, game| objects::slew_level(g, game, r(c, 3), c.f[1], r(c, 1)), Returns::Nothing),
    // `sub_824CD390`: the player's one-shot events (0x606D..0x6079) and their cooldown.
    port(0x824C_D390, |c, g, game| { let (this, surface, dt) = (r(c, 3), c.r[4], c.f[1]); sounds::tick_player_events(c, g, game, this, surface, dt) }, Returns::Nothing),
    // `sub_824CD668(flag)`: an SFXCTL factory: 0x64 bytes (name 0x8224A108, pool 0x8302D120), then `sub_824CD6F8`.
    port(0x824C_D668, |c, g, game| boot::component_factory(c, g, game, 0x64, 0x8224_A108, 0x8302_D120, boot::Made::Constructor(0x824C_D6F8)), Returns::D3),
    // `sub_824CD6F8(this)`: `SFXObj_Wheels`' constructor: two banks and two files named from its attributes, the bus graph; this.
    port(0x824C_D6F8, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_wheels(c, g, game, this)?) }, Returns::D3),
    // `sub_824CDA18`: SFXObj_Wheels' deleting destructor.
    port(0x824C_DA18, |c, g, game| sfx28::delete_wheels(c, g, game), Returns::D3),
    // `sub_824CDA80`: SFXObj_Wheels' destructor.
    port(0x824C_DA80, |c, g, game| sfx28::destroy_wheels(c, g, game), Returns::Nothing),
    // `sub_824CDBF0`: `sub_824CEF60(this, k)` for k = 0, 1, 2.
    port(0x824C_DBF0, |c, g, game| { let this = c.r[3]; for k in 0..3 { call(c, g, game, 0x824C_EF60, 0x60, &[this, k])?; } Ok(()) }, Returns::Nothing),
    // `sub_824CDC38`: flag the controller, then `+0x60`.
    port(0x824C_DC38, |c, g, _| { let this = r(c, 3); sfx::flag_grandchild(g, this)?; g.set_u8(this.wrapping_add(0x60), 1) }, Returns::Nothing),
    // `sub_824CDC70`: the three pairs by the state's flags, then `sub_824CE488`.
    port(0x824C_DC70, |c, g, game| { let this = r(c, 3); sounds::toggle_pairs(c, g, game, this) }, Returns::Nothing),
    // `sub_824CDD28`: open, publish or release a pair by the flag at `*flag`.
    port(0x824C_DD28, |c, g, game| { let (this, index, on, flag) = (r(c, 3), c.r[4], c.r[5], r(c, 6)); sfx5::toggle_pair(c, g, game, this, index, on, flag) }, Returns::Nothing),
    // `sub_824CE108(this)`: SFXObj_Wheels' bus graph (type 2, seven modules) and its sends (void).
    port(0x824C_E108, |c, g, game| boot::wheels_bus_graph(c, g, game), Returns::Nothing),
    // `sub_824CE488`: post the deck parameters inside the bus lock.
    port(0x824C_E488, |c, g, game| { let this = r(c, 3); objects::post_deck_params(c, g, game, this) }, Returns::Nothing),
    // `sub_824CEAF0`: open a slot's graph and configure it.
    port(0x824C_EAF0, |c, g, game| { let (this, index, a, b, x) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6), c.f[1]); sfx3::open_pair(c, g, game, this, index, a, b, x) }, Returns::Nothing),
    // `sub_824CEE00` / `sub_824CEF60`: publish a pair of values; release a slot's module.
    port(0x824C_EE00, |c, g, game| { let (this, index, a, b) = (r(c, 3), r(c, 4), c.f[1], c.f[2]); sfx2::publish_pair(c, g, game, this, index, a, b) }, Returns::Nothing),
    port(0x824C_EF60, |c, g, game| { let (this, index) = (r(c, 3), r(c, 4)); sfx2::release_slot(c, g, game, this, index) }, Returns::Nothing),
    // `sub_824CF040(flag)`: an SFXCTL factory: 0x84 bytes (name 0x8224A19C, pool 0x8302D130), then `sub_824CF0D0`.
    port(0x824C_F040, |c, g, game| boot::component_factory(c, g, game, 0x84, 0x8224_A19C, 0x8302_D130, boot::Made::Constructor(0x824C_F0D0)), Returns::D3),
    // `sub_824CF0D0(this)`: a component constructor (vtable 0x822FD028), then `sub_824CF2B0`; this.
    port(0x824C_F0D0, |c, g, game| boot::component_cf0d0(c, g, game), Returns::D3),
    // `sub_824CF140`: the 0x822FD028 component's deleting destructor.
    port(0x824C_F140, |c, g, game| sfx28::delete_component_cf0d0(c, g, game), Returns::D3),
    // `sub_824CF1C8`: register at `[0x830CFDDC]+0x1B8F8`.
    port(0x824C_F1C8, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDDC, 0x1_B8F8), Returns::Nothing),
    // `sub_824CF218`: channel 0 by the mode check, then `sub_824CF350`.
    port(0x824C_F218, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_mode_channel(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824CF2B0`: reset a sound's timers, flags and random words.
    port(0x824C_F2B0, |c, g, game| { let this = r(c, 3); sounds::reset(c, g, game, this) }, Returns::Nothing),
    // `sub_824CF350`: the music-state events (beat, match, share, run, solo, crowd and peak events posted to the sink), or the reset outside the session modes.
    port(0x824C_F350, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx12::tick_music_events(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824CFFA8` / `sub_824D0188`: a random word between two fields of the fixed collection.
    port(0x824C_FFA8, |c, g, game| Ok(c.r[3] = sfx3::random_between(g, game, 0x25C8_AF7B_410B_AE06, 0xA788_F30B_02D5_CE6F, r(c, 1))?), Returns::D3),
    // `sub_824D0098`: a value's tier against two thresholds (9, 10 or 12).
    port(0x824D_0098, |c, g, game| { let value = r(c, 3); sounds::value_tier(c, g, game, value) }, Returns::D3),
    port(0x824D_0188, |c, g, game| Ok(c.r[3] = sfx3::random_between(g, game, 0x00B7_D7A8_95AA_639D, 0xF91B_A2CD_9A7F_FD30, r(c, 1))?), Returns::D3),
    // `sub_824D0278`: the peak slot of the dominant kind's side, out through r4/r5 when its gain reaches the collection's field (1 returned); the kind kept at `+0x64`.
    port(0x824D_0278, |c, g, game| { let (this, kind_out, value_out) = (r(c, 3), r(c, 4), r(c, 5)); Ok(c.r[3] = sfx12::peak_slot(c, g, game, this, kind_out, value_out)?) }, Returns::R3),
    // `sub_824D0518(kind)`: `SFXObj_CameraMan`'s factory; the object or 0.
    port(0x824D_0518, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_camera_man(c, g, game, kind)?) }, Returns::D3),
    // `sub_824D0648`: SFXObj_CameraMan's deleting destructor.
    port(0x824D_0648, |c, g, game| sfx28::delete_camera_man(c, g, game), Returns::D3),
    // `sub_824D06D0`: register at `[0x830CFDDC]+0x1B95C`.
    port(0x824D_06D0, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDDC, 0x1_B95C), Returns::Nothing),
    // `sub_824D0720`: mute the channel while speech plays, then tick the timers.
    port(0x824D_0720, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_channel_mute(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824D07B8`: refresh six handles from the object's virtuals.
    port(0x824D_07B8, |c, g, game| { let this = r(c, 3); objects::refresh_handles(c, g, game, this, &objects::HANDLES_824D07B8) }, Returns::Nothing),
    // `sub_824D0888`: the commentary idle timers.
    port(0x824D_0888, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_commentary_timers(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824D0D58(this, kind)`: the car alarm's 0x28 event, registered.
    port(0x824D_0D58, |c, g, game| sfx23::construct_alarm_event(c, g, game), Returns::D3),
    // `sub_824D0E48`: set up and post a parameter block.
    port(0x824D_0E48, |c, g, game| csis::post_spec(c, g, game, &csis::EF48), Returns::D3),
    // `sub_824D0F38`: the ambience transition block.
    port(0x824D_0F38, |c, g, game| csis::post_spec(c, g, game, &csis::EF50), Returns::D3),
    // `sub_824D1048(flag)`: an SFXCTL factory: 0xB4 bytes (name 0x8224A1E8, pool 0x8302D150), then `sub_824D10D8`.
    port(0x824D_1048, |c, g, game| boot::component_factory(c, g, game, 0xB4, 0x8224_A1E8, 0x8302_D150, boot::Made::Constructor(0x824D_10D8)), Returns::D3),
    // `sub_824D10D8(this)`: a component constructor (vtable 0x822FC4A0, nine rows with 25000).
    port(0x824D_10D8, |c, g, _| boot::component_d10d8(c, g), Returns::D3),
    // `sub_824D1148`: the 0x822FC4A0 component's deleting destructor.
    port(0x824D_1148, |c, g, game| sfx28::delete_component_d10d8(c, g, game), Returns::D3),
    // `sub_824D11C8`: register at `[0x830CFDE4]+0x440`.
    port(0x824D_11C8, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDE4, 0x440), Returns::Nothing),
    // `sub_824D1208` (virtual): the controller channels 0-9 (session level, X3 mode, collision step, system flags).
    port(0x824D_1208, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); sounds::controller_channels(c, g, game, this, x) }, Returns::Nothing),
    // `sub_824D17F0`: refresh 28 handles from the object's virtuals.
    port(0x824D_17F0, |c, g, game| { let this = r(c, 3); objects::refresh_handles(c, g, game, this, &objects::HANDLES_824D17F0) }, Returns::Nothing),
    // `sub_824D1B48(flag)`: an SFXCTL factory: 0x68 bytes (name 0x8224A20C, pool 0x8302D160), then `sub_824D1BD8`.
    port(0x824D_1B48, |c, g, game| boot::component_factory(c, g, game, 0x68, 0x8224_A20C, 0x8302_D160, boot::Made::Constructor(0x824D_1BD8)), Returns::D3),
    // `sub_824D1BD8(this)`: a component constructor (vtable 0x822FC890, two records from `+0x28`).
    port(0x824D_1BD8, |c, g, _| boot::component_d1bd8(c, g), Returns::D3),
    // `sub_824D1C60`: the 0x822FC890 component's deleting destructor.
    port(0x824D_1C60, |c, g, game| sfx28::delete_component_d1bd8(c, g, game), Returns::D3),
    // `sub_824D1CE0`: free a track's groups and queue its modules' release in the bus lock.
    port(0x824D_1CE0, |c, g, game| sounds::release_track_modules(c, g, game), Returns::Nothing),
    // `sub_824D1DB8`: re-arm a track and tail-call its target's virtual 0x38.
    port(0x824D_1DB8, |c, g, game| sounds::rearm_track(c, g, game), Returns::Nothing),
    // `sub_824D1E00`: the grind levels.
    port(0x824D_1E00, |c, g, game| { let this = r(c, 3); sfx2::push_grind(c, g, game, this) }, Returns::Nothing),
    // `sub_824D1F68`: restart the two splice slots.
    port(0x824D_1F68, |c, g, game| { let this = r(c, 3); sounds::restart_splice_pair(c, g, game, this) }, Returns::Nothing),
    // `sub_824D20E8` / `sub_824D21D0` / `sub_824D22B8`: a virtual of `this` by the surface's indexed word (r3 is the virtual's).
    port(0x824D_20E8, |c, g, game| { let surface = r(c, 4); sfx3::surface_virtual(c, g, game, surface, sfx3::SURFACE_CALLS_A) }, Returns::D3),
    port(0x824D_21D0, |c, g, game| { let surface = r(c, 4); sfx3::surface_virtual(c, g, game, surface, sfx3::SURFACE_CALLS_B) }, Returns::D3),
    port(0x824D_22B8, |c, g, game| { let surface = r(c, 4); sfx3::surface_virtual_flag(c, g, game, surface) }, Returns::D3),
    // `sub_824D2318`: the two splice slots' voice ticks.
    port(0x824D_2318, |c, g, game| { let this = r(c, 3); sounds::tick_splice_pair(c, g, game, this) }, Returns::Nothing),
    // `sub_824D25E0`: build collision graph `index`.
    port(0x824D_25E0, |c, g, game| { let (this, index) = (r(c, 3), r(c, 4)); objects::build_collision(c, g, game, this, index) }, Returns::Nothing),
    // `sub_824D2918(flag)`: an SFXCTL factory: 0x34 bytes ("SFXObj_Whoosh", pool 0x8302D170), vtable 0x822FC800.
    port(0x824D_2918, |c, g, game| boot::component_factory(c, g, game, 0x34, 0x8224_A244, 0x8302_D170, boot::Made::Header(0x822F_C800, &[boot::Field::W(0x20, 0), boot::Field::W(0x24, 0), boot::Field::W(0x30, 0)])), Returns::D3),
    // `sub_824D2B00`: clear `+0x24` and free the block at `+0x30` with its children.
    port(0x824D_2B00, |c, g, game| { let this = r(c, 3); let block = g.u32(this.wrapping_add(0x30))?; g.set_u32(this.wrapping_add(0x24), 0)?; if block != 0 { call(c, g, game, 0x8248_36B8, 0x70, &[u64::from(block)])?; g.set_u32(this.wrapping_add(0x30), 0)?; } Ok(()) }, Returns::Nothing),
    // `sub_824D2B50`: re-arm a track and read its band's word and level.
    port(0x824D_2B50, |c, g, game| sounds::rearm_and_measure(c, g, game), Returns::Nothing),
    // `sub_824D2C70`: start the owner's set-3 splice group once.
    port(0x824D_2C70, |c, g, game| sounds::start_owner_splice(c, g, game), Returns::Nothing),
    // `sub_824D2D48`: tick the `+0x2C`-scaled splice group.
    port(0x824D_2D48, |c, g, game| { let this = r(c, 3); sounds::tick_scaled_splice(c, g, game, this) }, Returns::Nothing),
    // `sub_824D2EB8`: the speed band (0, 1, 2) of x.
    port(0x824D_2EB8, |c, g, game| { let x = c.f[1]; c.r[3] = sounds::speed_band(c, g, game, x)?; Ok(()) }, Returns::D3),
    port(0x824D_2F88, |c, g, game| leaves::bind(g, game, r(c, 3), 0x656A_AE7B_B40F_6C7F, c.r[4]), Returns::R3),
    // `sub_824D3010(flag)`: an SFXCTL factory: 0x80 bytes ("SFXObj_Ambience", pool 0x8302D180), constructed by `sub_824D30A0`.
    port(0x824D_3010, |c, g, game| boot::component_factory(c, g, game, 0x80, 0x8224_A264, 0x8302_D180, boot::Made::Constructor(0x824D_30A0)), Returns::D3),
    // `sub_824D30A0(this)`: `SFXObj_Ambience`'s constructor: info table, crossfades, the item block under the file lock; this.
    port(0x824D_30A0, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_ambience(c, g, game, this)?) }, Returns::D3),
    // `sub_824D3200`: SFXObj_Ambience's deleting destructor.
    port(0x824D_3200, |c, g, game| sfx28::delete_ambience(c, g, game), Returns::D3),
    // `sub_824D3268`: SFXObj_Ambience's destructor.
    port(0x824D_3268, |c, g, game| sfx28::destroy_ambience(c, g, game), Returns::Nothing),
    // `sub_824D3550`: register at the root's `+0x2D8`.
    port(0x824D_3550, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDC4, 0x2D8), Returns::Nothing),
    // `sub_824D3590`: start an ambience.
    port(0x824D_3590, |c, g, game| { let (this, id) = (r(c, 3), c.r[4]); sounds::start_ambience(c, g, game, this, id) }, Returns::Nothing),
    // `sub_824D3990`: load a DLC ambience.
    port(0x824D_3990, |c, g, game| { let (this, id) = (r(c, 3), c.r[4]); sounds::load_dlc_ambience(c, g, game, this, id) }, Returns::Nothing),
    // `sub_824D3B40`: stop the ambience graph.
    port(0x824D_3B40, |c, g, game| { let this = r(c, 3); sounds::stop_ambience_graph(c, g, game, this) }, Returns::Nothing),
    // `sub_824D3C28`: the ambience tick.
    port(0x824D_3C28, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_ambience(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824D3E40`: the current ambience key (0 resets).
    port(0x824D_3E40, |c, g, game| { let this = r(c, 3); c.r[3] = sounds::current_ambience_key(c, g, game, this)?; Ok(()) }, Returns::D3),
    // `sub_824D3FE0`: step the ambience state.
    port(0x824D_3FE0, |c, g, game| { let (this, key, dt) = (r(c, 3), c.r[4], c.f[1]); sounds::step_ambience(c, g, game, this, key, dt) }, Returns::Nothing),
    // `sub_824D41E0`: step a timed sound.
    port(0x824D_41E0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::step_timed(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824D42C8`: post the bound-timing levels to the three modules of `[this+0x38]`.
    port(0x824D_42C8, |c, g, game| { let this = r(c, 3); sfx5::post_bound_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824D4630(this)`: the ambience info table from ambienceresident.big (r3 is the last callee's).
    port(0x824D_4630, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::load_ambience_info(c, g, game, this)?) }, Returns::Nothing),
    // `sub_824D47D8(this)`: the ambience crossfade records and list (r3 is the last callee's).
    port(0x824D_47D8, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::load_crossfades(c, g, game, this)?) }, Returns::Nothing),
    // `sub_824D4C50(this)`: the swap bank at `+0x6C` sized by the default collection of class 0x5FD3F641DB66DF9A (worked out once).
    port(0x824D_4C50, |c, g, game| boot::make_component_bank(c, g, game), Returns::Nothing),
    // `sub_824D4D40`: the board's bank by key, loaded into an upper slot.
    port(0x824D_4D40, |c, g, game| { let this = r(c, 3); sounds::board_bank_step(c, g, game, this) }, Returns::Nothing),
    // `sub_824D4EE0`: test two flag words under the spin lock.
    port(0x824D_4EE0, |c, g, game| { let (object, mask) = (r(c, 3), c.r[4]); Ok(c.r[3] = sounds::test_flags(c, g, game, object, mask)?) }, Returns::R3),
    // `sub_824D4F60(flag)`: an SFXCTL factory: 0x58 bytes ("SFXObj_Master", pool 0x8302D190), vtable 0x822FC170, -1 handles.
    port(0x824D_4F60, |c, g, game| boot::component_factory(c, g, game, 0x58, 0x8224_A344, 0x8302_D190, boot::Made::Header(0x822F_C170, &[boot::Field::F(0x40, boot::F_ZERO), boot::Field::W(0x1C, u32::MAX), boot::Field::W(0x20, u32::MAX), boot::Field::W(0x24, u32::MAX), boot::Field::W(0x30, 0), boot::Field::W(0x34, 0), boot::Field::B(0x3C, 0)])), Returns::D3),
    // `sub_824D5120`: register at the root's `+0x2C8` and `+0x58`.
    port(0x824D_5120, |c, g, _| { let this = r(c, 3); sounds::register_object(g, this, 0x830C_FDC4, 0x2C8)?; g.set_u32(g.u32(0x830C_FDC4)?.wrapping_add(0x58), this) }, Returns::Nothing),
    // `sub_824D5160`: the sound's world switches, each frame.
    port(0x824D_5160, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::world_switches(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824D5868`: refresh the mixer handles and its four parameters.
    port(0x824D_5868, |c, g, game| { let this = r(c, 3); objects::refresh_mixer(c, g, game, this) }, Returns::Nothing),
    // `sub_824D5B20(this, kind)`: the traffic engine's 0x4C event, registered.
    port(0x824D_5B20, |c, g, game| sfx23::construct_engine_event(c, g, game), Returns::D3),
    // `sub_824D5C30(this, kind)`: the traffic horn's 0x28 event, registered.
    port(0x824D_5C30, |c, g, game| sfx23::construct_horn_event(c, g, game), Returns::D3),
    // `sub_824D5D20`: the traffic skids' 0x30 event, registered.
    port(0x824D_5D20, |c, g, game| sfx23::construct_skid_event(c, g, game), Returns::D3),
    // `sub_824D5E18(flag)`: an SFXCTL factory: 0x8C bytes (name 0x8224A36C, pool 0x8302D1A0), then `sub_824D5EA8`.
    port(0x824D_5E18, |c, g, game| boot::component_factory(c, g, game, 0x8C, 0x8224_A36C, 0x8302_D1A0, boot::Made::Constructor(0x824D_5EA8)), Returns::D3),
    // `sub_824D5EA8(this)`: a component constructor (vtable 0x822FCBA8, `boot::FIELDS_824D5EA8`).
    port(0x824D_5EA8, |c, g, _| boot::sfxctl_component(c, g, 0x822F_CBA8, boot::FIELDS_824D5EA8), Returns::D3),
    // `sub_824D6020(this)`: drop the node at `+0x2C` (its callbacks run, it is freed, the slot cleared).
    port(0x824D_6020, |c, g, game| { let slot = r(c, 3).wrapping_add(0x2C); csis::drop_node(c, g, game, slot, 0x70) }, Returns::Nothing),
    // `sub_824D6080(this, n)`: an SFXCTL selector: n for 0 to 3, else -1 (a counted switch).
    port(0x824D_6080, |c, _, _| boot::select_counted(c), Returns::D3),
    // `sub_824D60C8(this, child)`: an SFXCTL child slot: kind 0 to `+0x1C`, kind 1 to `+0x20`, kind 2 to `+0x24`, kind 3 to `+0x28`.
    port(0x824D_60C8, |c, g, _| boot::child_slot(c, g, &[(0, 0x1C), (1, 0x20), (2, 0x24), (3, 0x28)]), Returns::D3),
    // `sub_824D6110`: SFXObj_TrafficEngine's start (engine kind, event, settings).
    port(0x824D_6110, |c, g, game| sfx23::start_traffic_engine(c, g, game), Returns::Nothing),
    // `sub_824D6478`: refresh the listener-relative tracking block at `this+0x2C`.
    port(0x824D_6478, |c, g, game| { let this = r(c, 3); sfx5::refresh_tracking_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824D6BE8(kind)`: `SFXObj_TrafficHorn`'s factory; the object or 0.
    port(0x824D_6BE8, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_traffic_horn(c, g, game, kind)?) }, Returns::D3),
    // `sub_824D6D30`: SFXObj_TrafficHorn's deleting destructor.
    port(0x824D_6D30, |c, g, game| sfx28::delete_traffic_horn(c, g, game), Returns::D3),
    // `sub_824D6DC0`: drop the nodes at `+0x24` and `+0x28`.
    port(0x824D_6DC0, |c, g, game| { let this = r(c, 3); for at in [0x24u32, 0x28] { csis::drop_node(c, g, game, this.wrapping_add(at), 0x70)?; } Ok(()) }, Returns::Nothing),
    // `sub_824D6E30(this, n)`: an SFXCTL selector: 0 -> 0, 1 -> 2, else -1.
    port(0x824D_6E30, |c, _, _| boot::select(c, &[0, 2]), Returns::D3),
    // `sub_824D6E58(this, child)`: an SFXCTL child slot: kind 0 to `+0x1C`, kind 2 to `+0x20`.
    port(0x824D_6E58, |c, g, _| boot::child_slot(c, g, &[(0, 0x1C), (2, 0x20)]), Returns::D3),
    // `sub_824D6E88`: SFXObj_TrafficHorn's update (horn event, car alarm in state 6).
    port(0x824D_6E88, |c, g, game| sfx23::update_traffic_horn(c, g, game), Returns::Nothing),
    // `sub_824D6F98`: refill the parameter blocks from the sensor's mode.
    port(0x824D_6F98, |c, g, game| { let this = r(c, 3); sounds::refill_mode_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824D7440(flag)`: an SFXCTL factory: 0x28 bytes (name 0x8224A3C0 "SFXObj_TrafficSkids", pool 0x8302D1C0), the header with vtable 0x822FCC38, `+0x24` 0.
    port(0x824D_7440, |c, g, game| boot::component_factory(c, g, game, 0x28, 0x8224_A3C0, 0x8302_D1C0, boot::Made::Header(0x822F_CC38, &[boot::Field::W(0x24, 0)])), Returns::D3),
    // `sub_824D75C8(this)`: drop the node at `+0x24` (its callbacks run, it is freed, the slot cleared).
    port(0x824D_75C8, |c, g, game| { let slot = r(c, 3).wrapping_add(0x24); csis::drop_node(c, g, game, slot, 0x70) }, Returns::Nothing),
    // `sub_824D7628(this, child)`: an SFXCTL child slot: kind 0 to `+0x1C`, kind 1 to `+0x20`.
    port(0x824D_7628, |c, g, _| boot::child_slot(c, g, &[(0, 0x1C), (1, 0x20)]), Returns::D3),
    // `sub_824D7650`: SFXObj_TrafficSkids' start (its event).
    port(0x824D_7650, |c, g, game| sfx23::start_traffic_skids(c, g, game), Returns::Nothing),
    // `sub_824D76B8`: refill the sensor-driven parameter block.
    port(0x824D_76B8, |c, g, game| { let this = r(c, 3); sounds::refill_sensor_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824D79C0(flag)`: an SFXCTL factory: 0x2C bytes ("SFXObj_TrafficWoosh", pool 0x8302D1D0), vtable 0x822FCC80.
    port(0x824D_79C0, |c, g, game| boot::component_factory(c, g, game, 0x2C, 0x8224_A3E8, 0x8302_D1D0, boot::Made::Header(0x822F_CC80, &[boot::Field::W(0x24, 0), boot::Field::W(0x1C, 0), boot::Field::W(0x20, 0), boot::Field::B(0x28, 0)])), Returns::D3),
    // `sub_824D7AE0(this, n)`: an SFXCTL selector: 0 -> 0, 1 -> 1, else -1.
    port(0x824D_7AE0, |c, _, _| boot::select(c, &[0, 1]), Returns::D3),
    // `sub_824D7B08`: SFXObj_TrafficWoosh' update gate, tail to sub_824D7B20.
    port(0x824D_7B08, |c, g, game| sfx23::update_traffic_woosh(c, g, game), Returns::Nothing),
    // `sub_824D7B20`: SFXObj_TrafficWoosh's distance test and whoosh queue.
    port(0x824D_7B20, |c, g, game| sfx25::traffic_woosh_check(c, g, game), Returns::Nothing),
    // `sub_824D7CE8(this)`: an output settings block; `r3` stays this.
    port(0x824D_7CE8, |c, g, _| boot::plain_fields(c, g, boot::FIELDS_824D7CE8), Returns::D3),
    // `sub_824D7E00(flag)`: an SFXCTL factory: 0x1AC bytes (name 0x8224A414, pool 0x8302D1E0), then `sub_824D7E90`.
    port(0x824D_7E00, |c, g, game| boot::component_factory(c, g, game, 0x1AC, 0x8224_A414, 0x8302_D1E0, boot::Made::Constructor(0x824D_7E90)), Returns::D3),
    // `sub_824D7E90(this)`: a component constructor (vtable 0x822FCCC8) with two `sub_824D7CE8` halves; this.
    port(0x824D_7E90, |c, g, game| boot::component_two_halves(c, g, game, 0x822F_CCC8, boot::FIELDS_824D7E90), Returns::D3),
    // `sub_824D81A8`: the owner pair tick (`sub_824D8658` with `+0x44`, then `sub_824D84D0`).
    port(0x824D_81A8, |c, g, game| { let this = r(c, 3); sounds::tick_owner_pair(c, g, game, this) }, Returns::Nothing),
    // `sub_824D84D0(this)`: update or free the two voices with the current level record.
    port(0x824D_84D0, |c, g, game| sounds::update_voice_pair(c, g, game), Returns::Nothing),
    // `sub_824D8658(this)`: fill both voice parameter blocks `[+0x28]` / `[+0xE0]` from the virtuals and lookups, passing each on.
    port(0x824D_8658, |c, g, game| sounds::fill_voice_blocks(c, g, game), Returns::Nothing),
    // `sub_824D9048(flag)`: an SFXCTL factory: 0xA4 bytes (name 0x8224A444, pool 0x8302D1F0), then `sub_824D90D8`.
    port(0x824D_9048, |c, g, game| boot::component_factory(c, g, game, 0xA4, 0x8224_A444, 0x8302_D1F0, boot::Made::Constructor(0x824D_90D8)), Returns::D3),
    // `sub_824D90D8(this)`: a component constructor (vtable 0x822FBF40) with the output format at `+0x2C`; this.
    port(0x824D_90D8, |c, g, game| boot::component_d90d8(c, g, game), Returns::D3),
    // `sub_824D9188`: the 0x822FBF40 component's deleting destructor.
    port(0x824D_9188, |c, g, game| sfx28::delete_component_d90d8(c, g, game), Returns::D3),
    // `sub_824D91F0`: the 0x822FBF40 component's destructor.
    port(0x824D_91F0, |c, g, game| sfx28::destroy_component_d90d8(c, g, game), Returns::Nothing),
    // `sub_824D9290(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x20` = owner; kind 0: `owner + 0xA0` = this.
    port(0x824D_9290, |c, g, _| boot::set_owner(c, g, &[0x10, 0x20], Some(0xA0)), Returns::D3),
    // `sub_824D9370(this)`: refresh a voice's parameters from its virtuals, source and tuning records; then `sub_824D9AD8`.
    port(0x824D_9370, |c, g, game| sounds::refresh_voice_params(c, g, game), Returns::Nothing),
    // `sub_824D98F0`: tail call into `sub_824D9370` while the owner's `+0x34` is set.
    port(0x824D_98F0, |c, g, game| { let this = r(c, 3); sounds::tail_if_flag(c, g, game, this, 0x20, 0x34, false, 0x824D_9370) }, Returns::Nothing),
    // `sub_824D9AD8(this)`: update the speech voice, or release it when done and queue the next line.
    port(0x824D_9AD8, |c, g, game| sfx24::update_speech_voice(c, g, game), Returns::Nothing),
    // `sub_824D9DB8`: post an event through the listener's emitter.
    port(0x824D_9DB8, |c, g, game| sounds::post_to_listener(c, g, game), Returns::Nothing),
    // `sub_824D9F30(flag)`: an SFXCTL factory: 0xC4 bytes (name 0x8224A470, pool 0x8302D200), then `sub_824D9FC0`.
    port(0x824D_9F30, |c, g, game| boot::component_factory(c, g, game, 0xC4, 0x8224_A470, 0x8302_D200, boot::Made::Constructor(0x824D_9FC0)), Returns::D3),
    // `sub_824D9FC0(this)`: a component constructor (vtable 0x822FD100) with the output format at `+0x30`; this.
    port(0x824D_9FC0, |c, g, game| boot::component_with_format(c, g, game, 0x822F_D100, boot::FIELDS_824D9FC0_BEFORE, 0x30, boot::FIELDS_824D9FC0_AFTER), Returns::D3),
    // `sub_824DA0B0`: flag the controller and take the player's ids.
    port(0x824D_A0B0, |c, g, _| sounds::adopt_player_ids(g, r(c, 3)), Returns::Nothing),
    // `sub_824DA0F0(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x20` = owner; kind 0: `owner + 0x90` = this.
    port(0x824D_A0F0, |c, g, _| boot::set_owner(c, g, &[0x10, 0x20], Some(0x90)), Returns::D3),
    // `sub_824DA110`: clear a track's state and let its id go.
    port(0x824D_A110, |c, g, game| sounds::release_track_id(c, g, game), Returns::Nothing),
    // `sub_824DA1B0`: the player-state ticks, channel 0 and the player's `+0x7C` from `+0x7C`.
    port(0x824D_A1B0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_with_player(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824DA2E0`: tail call into `sub_824DA300` with an owner `[+0x20]` whose `+0x34` is set.
    port(0x824D_A2E0, |c, g, game| { let this = r(c, 3); sounds::tail_if_flag(c, g, game, this, 0x20, 0x34, true, 0x824D_A300) }, Returns::Nothing),
    // `sub_824DA300`: refresh the board voice.
    port(0x824D_A300, |c, g, game| { let this = r(c, 3); sounds::refresh_board_voice(c, g, game, this) }, Returns::Nothing),
    // `sub_824DA768`: request a skater's tracks (up to three requests from one record).
    port(0x824D_A768, |c, g, game| sounds::request_tracks(c, g, game), Returns::Nothing),
    // `sub_824DAAC0`: pick the sound code (0x207E by default) and queue a new one with the frame record.
    port(0x824D_AAC0, |c, g, game| { let this = r(c, 3); sfx16::update_sound_code(c, g, game, this) }, Returns::Nothing),
    // `sub_824DAC00`: post an event through an emitter.
    port(0x824D_AC00, |c, g, game| sounds::post_to_emitter(c, g, game), Returns::Nothing),
    // `sub_824DAD68`: the owner's session events and closing events.
    port(0x824D_AD68, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_session_events(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824DB200`: the owner's timed events (0x607E with event 0x2068, 0x607D, 0x6083).
    port(0x824D_B200, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_owner_timers(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824DB510`: post an event when the owner's `+0x87` rises.
    port(0x824D_B510, |c, g, game| { let this = r(c, 3); sounds::post_rise_event(c, g, game, this) }, Returns::Nothing),
    // `sub_824DB688`: once per arming, the 0x2025 and 0x6084 events of a track's tail.
    port(0x824D_B688, |c, g, game| sounds::arm_tail_event(c, g, game), Returns::Nothing),
    // `sub_824DB908(kind)`: `SFXObj_Clothing`'s factory; the object or 0.
    port(0x824D_B908, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_clothing(c, g, game, kind)?) }, Returns::D3),
    // `sub_824DBA50`: SFXObj_Clothing's deleting destructor.
    port(0x824D_BA50, |c, g, game| sfx28::delete_clothing(c, g, game), Returns::D3),
    // `sub_824DBAD0`: drop the nodes at `+0x28`/`+0x3C`, free the groups at `+0x30`/`+0x34`.
    port(0x824D_BAD0, |c, g, game| { let this = r(c, 3); csis::drop_node(c, g, game, this.wrapping_add(0x28), 0x70)?; for at in [0x30u32, 0x34] { sounds::free_slot(c, g, game, this.wrapping_add(at), 0x70)?; } csis::drop_node(c, g, game, this.wrapping_add(0x3C), 0x70) }, Returns::Nothing),
    // `sub_824DBB68`: three ticks in order.
    port(0x824D_BB68, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_three(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824DBBB8`: the edge-triggered splice groups.
    port(0x824D_BBB8, |c, g, game| { let (this, level) = (r(c, 3), c.f[1]); sounds::update_edge_splices(c, g, game, this, level) }, Returns::Nothing),
    // `sub_824DBF10`: the timed instance on the player's `+0x2A4` and its length at `+0x2C`.
    port(0x824D_BF10, |c, g, game| { let this = r(c, 3); sounds::edge_timed_instance(c, g, game, this) }, Returns::Nothing),
    // `sub_824DC0E8`: the count-following node.
    port(0x824D_C0E8, |c, g, game| { let this = r(c, 3); sounds::follow_count_node(c, g, game, this) }, Returns::Nothing),
    // `sub_824DC2B0`: the body-slide inputs.
    port(0x824D_C2B0, |c, g, game| sfx::body_slide(g, game, r(c, 3), r(c, 4), r(c, 5), r(c, 6)), Returns::Nothing),
    // `sub_824DC578`: refill the slide parameter block.
    port(0x824D_C578, |c, g, game| { let this = r(c, 3); sounds::refill_slide_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824DC7D8`: tick the getter-driven splice groups at `+0x30`/`+0x34`.
    port(0x824D_C7D8, |c, g, game| { let this = r(c, 3); sounds::tick_getter_groups_30(c, g, game, this) }, Returns::Nothing),
    // `sub_824DCA48`: refill the `+0x28` level block.
    port(0x824D_CA48, |c, g, game| { let this = r(c, 3); sounds::refill_level_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824DCB98`: the slide sounds' three refills in turn.
    port(0x824D_CB98, |c, g, game| { let this = r(c, 3); sounds::in_turn(c, g, game, this, &[0x824D_C578, 0x824D_CA48, 0x824D_C7D8]) }, Returns::Nothing),
    // `sub_824DCBF8(kind)`: `SFXObj_Emitter`'s factory; the object or 0.
    port(0x824D_CBF8, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_emitter(c, g, game, kind)?) }, Returns::D3),
    // `sub_824DCD20`: SFXObj_Emitter's deleting destructor.
    port(0x824D_CD20, |c, g, game| sfx28::delete_emitter(c, g, game), Returns::D3),
    // `sub_824DCD88`: SFXObj_Emitter's destructor.
    port(0x824D_CD88, |c, g, game| sfx28::destroy_emitter(c, g, game), Returns::Nothing),
    // `sub_824DCE00`: clear `+0x20` and drop the node at `+0x28`.
    port(0x824D_CE00, |c, g, game| { let this = r(c, 3); g.set_u32(this.wrapping_add(0x20), 0)?; csis::drop_node(c, g, game, this.wrapping_add(0x28), 0x70) }, Returns::Nothing),
    // `sub_824DCE48(this, child)`: an SFXCTL child slot: kind 0 to `+0x24`.
    port(0x824D_CE48, |c, g, _| boot::child_slot(c, g, &[(0, 0x24)]), Returns::D3),
    // `sub_824DCE60`: take the owner's record and post its block.
    port(0x824D_CE60, |c, g, game| { let this = r(c, 3); sounds::start_owner_record(c, g, game, this) }, Returns::Nothing),
    // `sub_824DCF08`: refresh the block at `this+0x28` by the player's mode.
    port(0x824D_CF08, |c, g, game| { let this = r(c, 3); sfx5::refresh_mode_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824DD278(flag)`: an SFXCTL factory: 0x2C bytes ("SFXObj_Treatments", pool 0x8302D230), vtable 0x822FCDA0.
    port(0x824D_D278, |c, g, game| boot::component_factory(c, g, game, 0x2C, 0x8224_A4D8, 0x8302_D230, boot::Made::Header(0x822F_CDA0, &[boot::Field::W(0x24, 0), boot::Field::W(0x28, 0)])), Returns::D3),
    // `sub_824DD408`: make the parameter block at `+0x24` and make or free the one at `+0x28`.
    port(0x824D_D408, |c, g, game| { let this = r(c, 3); sfx8::refresh_blocks_24_28(c, g, game, this) }, Returns::Nothing),
    // `sub_824DD6F0`: refresh the blocks at `this+0x24` / `this+0x28` and redeliver them.
    port(0x824D_D6F0, |c, g, game| { let this = r(c, 3); sfx4::refresh_world_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824DDC10`: a counted reference to a collection of class `0x204CAC1FD77088B8`.
    port(0x824D_DC10, |c, g, game| leaves::bind(g, game, r(c, 3), 0x204C_AC1F_D770_88B8, c.r[4]), Returns::R3),
    // `sub_824DDC98(flag)`: an SFXCTL factory: 0x350 bytes (name 0x8224A4FC, pool 0x8302D240), then `sub_824DDD28`.
    port(0x824D_DC98, |c, g, game| boot::component_factory(c, g, game, 0x350, 0x8224_A4FC, 0x8302_D240, boot::Made::Constructor(0x824D_DD28)), Returns::D3),
    // `sub_824DDD28(this)`: a component constructor (vtable 0x822FCDE8, two empty Attrib instances).
    port(0x824D_DD28, |c, g, _| boot::component_ddd28(c, g), Returns::D3),
    // `sub_824DDD98`: the 0x822FCDE8 component's deleting destructor.
    port(0x824D_DD98, |c, g, game| sfx28::delete_component_ddd28(c, g, game), Returns::D3),
    // `sub_824DDE00`: the 0x822FCDE8 component's destructor.
    port(0x824D_DE00, |c, g, game| sfx28::destroy_component_ddd28(c, g, game), Returns::Nothing),
    // `sub_824DDE50`: start the presets.
    port(0x824D_DE50, |c, g, game| { let this = r(c, 3); sounds::start_presets(c, g, game, this) }, Returns::Nothing),
    // `sub_824DDF58`: post the first two bus presets.
    port(0x824D_DF58, |c, g, game| sounds::post_bus_presets(c, g, game), Returns::Nothing),
    // `sub_824DE140`: copy a reverb preset into the block and apply it.
    port(0x824D_E140, |c, g, game| { let (this, slot, level) = (r(c, 3), c.r[4], c.f[1]); sounds::load_preset(c, g, game, this, slot, level) }, Returns::Nothing),
    // `sub_824DE400`: copy a bus record's levels into a source and post them (`sub_8248D770`).
    port(0x824D_E400, |c, g, game| { let (this, source) = (r(c, 3), r(c, 4)); sfx8::post_record_levels(c, g, game, this, source) }, Returns::Nothing),
    // `sub_824DE468`: switch the reverb preset slot.
    port(0x824D_E468, |c, g, game| { let (this, key, word) = (r(c, 3), c.r[4], r(c, 5)); sounds::switch_preset_slot(c, g, game, this, key, word) }, Returns::Nothing),
    // `sub_824DE548`: the ambience state machine.
    port(0x824D_E548, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_ambience_state(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824DE850`: one crossfade step.
    port(0x824D_E850, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::step_crossfade(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824DE970`: follow the root's entry pair and post the crossfade records.
    port(0x824D_E970, |c, g, game| { let this = r(c, 3); sounds::follow_root_entry(c, g, game, this) }, Returns::Nothing),
    // `sub_824DEAE8(this)`: follow the playing pair: crossfade levels, track and key bookkeeping.
    port(0x824D_EAE8, |c, g, game| sounds::follow_playing_pair(c, g, game), Returns::Nothing),
    // `sub_824DEDD8`: hand the crossfade over.
    port(0x824D_EDD8, |c, g, game| { let this = r(c, 3); sounds::swap_crossfade(c, g, game, this) }, Returns::Nothing),
    // `sub_824DEEF0`: pan a bus record pair by the source's heading angle (vector acos `sub_82453298`), or virtual 0x1C without a source.
    port(0x824D_EEF0, |c, g, game| { let (this, index, source) = (r(c, 3), c.r[4], c.r[5]); sfx10::pan_records(c, g, game, this, index, source) }, Returns::Nothing),
    // `sub_824DF220`: push the mixer levels and posts.
    port(0x824D_F220, |c, g, game| { let this = r(c, 3); objects::push_mix_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824DF390`: the current entry's sound group.
    port(0x824D_F390, |c, g, _| Ok(c.r[3] = u64::from(sfx2::surface_group(g, r(c, 3))?)), Returns::R3),
    // `sub_824DF468`: the surface group as a sound id.
    port(0x824D_F468, |c, g, game| { let this = r(c, 3); sfx3::push_group(c, g, game, this) }, Returns::Nothing),
    // `sub_824DFC38`: a field's level x 32767, or the default.
    port(0x824D_FC38, |c, g, game| { let (this, key, default) = (r(c, 3), c.r[4], c.r[5]); Ok(c.r[3] = sounds::field_level_or(c, g, game, this, key, default)?) }, Returns::R3),
    // `sub_824DFD20(this, ptr)`: `[ptr]` times virtual 0x3C's value (1, 2 or 3 by the owner's state) over 32767, truncated.
    port(0x824D_FD20, |c, g, game| { let owner = g.u32(r(c, 3).wrapping_add(0x1C))?; let arg = if owner != 0 && g.u32(owner.wrapping_add(0x40))? == 1 { if (g.u32(owner.wrapping_add(0x44))? as i32) < 0x32 { 1 } else { 3 } } else { 2 }; sounds::scaled_product(c, g, game, 0x3C, arg, 0x822F_8898) }, Returns::D3),
    // `sub_824DFDD8`: `[ptr]` times a virtual's value over 4096, truncated.
    port(0x824D_FDD8, |c, g, game| sounds::scaled_product(c, g, game, 0x38, 4, 0x822F_890C), Returns::D3),
    // `sub_824DFE80(flag)`: an SFXCTL factory: 0xAC bytes (name 0x8224A520, pool 0x8302D250), then `sub_824DFF10`.
    port(0x824D_FE80, |c, g, game| boot::component_factory(c, g, game, 0xAC, 0x8224_A520, 0x8302_D250, boot::Made::Constructor(0x824D_FF10)), Returns::D3),
    // `sub_824DFF10(this)`: a component constructor (vtable 0x822FC128, `boot::FIELDS_824DFF10`).
    port(0x824D_FF10, |c, g, _| boot::sfxctl_component(c, g, 0x822F_C128, boot::FIELDS_824DFF10), Returns::D3),
    // `sub_824E0120`: set a record's value and start its rise or fall.
    port(0x824E_0120, |c, g, game| sounds::set_record_value(c, g, game), Returns::Nothing),
    // `sub_824E01A8`: the listener distance at `+0x9C`, then two ticks.
    port(0x824E_01A8, |c, g, game| { let this = r(c, 3); sounds::listener_distance(c, g, game, this) }, Returns::Nothing),
    // `sub_824E02B8`: the owner's level tier.
    port(0x824E_02B8, |c, g, _| Ok(c.r[3] = u64::from(sounds::level_tier(g, r(c, 3))?)), Returns::R3),
    // `sub_824E05F8(this)`: free the two callback blocks `+0x28`/`+0x2C` and clear `[+0x1C] + 0x60`.
    port(0x824E_05F8, |c, g, game| boot::free_stream_blocks(c, g, game), Returns::Nothing),
    // `sub_824E0678(this)`: refresh the mix parameter block `[+0x2C]` (fields, level, gain, decay, clamps) and pass it on under the mutex.
    port(0x824E_0678, |c, g, game| sounds::refresh_mix_block(c, g, game), Returns::Nothing),
    // `sub_824E09D8(this)`: refresh the room parameter block `[+0x28]` (fields, sends by `[+0x40]`, clamps), pass it on, clear its one-shots.
    port(0x824E_09D8, |c, g, game| sounds::refresh_room_block(c, g, game), Returns::Nothing),
    // `sub_824E0DF0`: refresh an object's record counters with a range value.
    port(0x824E_0DF0, |c, g, game| { let x = r(c, 4); sounds::refresh_record(c, g, game, Some(x)) }, Returns::Nothing),
    // `sub_824E0F28`: refresh an object's record counters.
    port(0x824E_0F28, |c, g, game| sounds::refresh_record(c, g, game, None), Returns::Nothing),
    // `sub_824E1058(flag)`: an SFXCTL factory: 0x5C bytes (name 0x8224A53C "SFXObj_NIS", pool 0x8302D260), the header with vtable 0x822FD0B8.
    port(0x824E_1058, |c, g, game| boot::component_factory(c, g, game, 0x5C, 0x8224_A53C, 0x8302_D260, boot::Made::Header(0x822F_D0B8, &[])), Returns::D3),
    // `sub_824E11E0`: register at `[0x830CFDDC]+0x1BAE0`.
    port(0x824E_11E0, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDDC, 0x1_BAE0), Returns::Nothing),
    // `sub_824E1230`: set the channel levels for the game flow.
    port(0x824E_1230, |c, g, game| { let this = r(c, 3); sounds::set_flow_channels(c, g, game, this) }, Returns::Nothing),
    // `sub_824E1680`: refresh 16 handles from the object's virtuals.
    port(0x824E_1680, |c, g, game| { let this = r(c, 3); objects::refresh_handles(c, g, game, this, &objects::HANDLES_824E1680) }, Returns::Nothing),
    // `sub_824E1868`: the word for the game flow's class.
    port(0x824E_1868, |c, g, _| Ok(c.r[3] = u64::from(sfx2::flow_word(g, r(c, 3))?)), Returns::R3),
    // `sub_824E1950`: the class of the game flow.
    port(0x824E_1950, |c, g, _| Ok(c.r[3] = u64::from(sfx::flow_class(g)?)), Returns::R3),
    // `sub_824E1B30(flag)`: an SFXCTL factory: 0x20 bytes ("SFXObj_Pause", pool 0x8302D270), vtable 0x822FC1B8, `+0x1C` 1.
    port(0x824E_1B30, |c, g, game| boot::component_factory(c, g, game, 0x20, 0x8224_A558, 0x8302_D270, boot::Made::Header(0x822F_C1B8, &[boot::Field::B(0x1C, 1)])), Returns::D3),
    // `sub_824E1CC0`: register at the root's `+0x2CC`.
    port(0x824E_1CC0, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDC4, 0x2CC), Returns::Nothing),
    // `sub_824E1D00`: the pause channels.
    port(0x824E_1D00, |c, g, game| { let this = r(c, 3); sounds::set_pause_channels(c, g, game, this) }, Returns::Nothing),
    // `sub_824E1F50(flag)`: an SFXCTL factory: 0x1C bytes (name 0x8224A578 "SFXObj_Speech", pool 0x8302D280), the header with vtable 0x822FCE30.
    port(0x824E_1F50, |c, g, game| boot::component_factory(c, g, game, 0x1C, 0x8224_A578, 0x8302_D280, boot::Made::Header(0x822F_CE30, &[])), Returns::D3),
    // `sub_824E2050`: the sound's player-state switches.
    port(0x824E_2050, |c, g, game| { let this = r(c, 3); objects::player_flags(c, g, game, this) }, Returns::Nothing),
    // `sub_824E2408(flag)`: an SFXCTL factory: 0x148 bytes (name 0x8224A598, pool 0x8302D290), then `sub_824E2498`.
    port(0x824E_2408, |c, g, game| boot::component_factory(c, g, game, 0x148, 0x8224_A598, 0x8302_D290, boot::Made::Constructor(0x824E_2498)), Returns::D3),
    // `sub_824E2498(this)`: `SFXObj_Dynamic`'s constructor with its four banks; this.
    port(0x824E_2498, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::construct_dynamic(c, g, game, this)?) }, Returns::D3),
    // `sub_824E25E0`: SFXObj_Dynamic's deleting destructor.
    port(0x824E_25E0, |c, g, game| sfx28::delete_dynamic(c, g, game), Returns::D3),
    // `sub_824E2648`: SFXObj_Dynamic's destructor.
    port(0x824E_2648, |c, g, game| sfx28::destroy_dynamic(c, g, game), Returns::Nothing),
    // `sub_824E26E8`: SFXObj_Dynamic's stop (virtual 8).
    port(0x824E_26E8, |c, g, game| sfx28::stop_dynamic(c, g, game), Returns::Nothing),
    // `sub_824E2748`: SFXObj_Dynamic's reset, tail to its attribute load.
    port(0x824E_2748, |c, g, game| sfx23::reset_dynamic(c, g, game), Returns::Nothing),
    // `sub_824E2790`: SFXObj_Dynamic's update (loop start/stop, impacts, whoosh, splice, state).
    port(0x824E_2790, |c, g, game| sfx23::update_dynamic(c, g, game), Returns::Nothing),
    // `sub_824E28D0`: the prop's loop events at +0x2C/+0x30 stopped and freed.
    port(0x824E_28D0, |c, g, game| sfx25::stop_prop_loops(c, g, game), Returns::Nothing),
    // `sub_824E2940`: refresh and post the blocks at `+0x2C` and `+0x30`, then `sub_824E44E0`.
    port(0x824E_2940, |c, g, game| { let this = r(c, 3); sounds::tick_two_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824E2A00`: the prop's rolling loop event, with 17 stack arguments.
    port(0x824E_2A00, |c, g, game| sfx23::start_prop_loop(c, g, game), Returns::Nothing),
    // `sub_824E2AF8(this)`: refresh the state voice block `[+0x2C]` (delay, level, gain or wet gain, send, bend, range).
    port(0x824E_2AF8, |c, g, game| sounds::refresh_state_voice(c, g, game, 0x2C, 1, 5, false), Returns::Nothing),
    // `sub_824E2D90`: the prop's sliding loop event at +0x30.
    port(0x824E_2D90, |c, g, game| sfx25::start_prop_slide(c, g, game), Returns::Nothing),
    // `sub_824E2E80(this)`: refresh the state voice block `[+0x30]` (gain 8, send 9, both wet under the state).
    port(0x824E_2E80, |c, g, game| sounds::refresh_state_voice(c, g, game, 0x30, 8, 9, true), Returns::Nothing),
    // `sub_824E3160`: the prop's attributes from its sound key's collection.
    port(0x824E_3160, |c, g, game| sfx23::load_prop_attributes(c, g, game), Returns::Nothing),
    // `sub_824E3810`: the owner's speed blend x 1000.
    port(0x824E_3810, |c, g, _| Ok(c.r[3] = u64::from(sounds::speed_permille(g, r(c, 3))?)), Returns::R3),
    // `sub_824E38B8`: the prop's 64-bit sound key.
    port(0x824E_38B8, |c, g, game| sfx23::prop_sound_key(c, g, game), Returns::D3),
    // `sub_824E3930`: the prop's impact attributes.
    port(0x824E_3930, |c, g, game| sfx23::load_prop_impact_attributes(c, g, game), Returns::Nothing),
    // `sub_824E3B08(this, x)`: x scaled by the prop's speed (vector length via the red zone).
    port(0x824E_3B08, |c, g, game| sfx23::impact_speed_scale(c, g, game), Returns::F1),
    // `sub_824E3BE0`: the prop's impacts (bands, levels, queued collisions).
    port(0x824E_3BE0, |c, g, game| sfx23::prop_impacts(c, g, game), Returns::Nothing),
    // `sub_824E3FA0`: the prop's whoosh (distances, gate, queued whoosh).
    port(0x824E_3FA0, |c, g, game| sfx23::prop_whoosh(c, g, game), Returns::Nothing),
    // `sub_824E4190`: the prop's state event (0x205F/0x2060 and 0x606A/0x606B).
    port(0x824E_4190, |c, g, game| sfx23::post_prop_state(c, g, game), Returns::Nothing),
    // `sub_824E43A8`: the prop's splice sound.
    port(0x824E_43A8, |c, g, game| sfx23::prop_splice(c, g, game), Returns::Nothing),
    // `sub_824E44E0`: tick or drop the getter-driven splice sound.
    port(0x824E_44E0, |c, g, game| { let this = r(c, 3); sounds::tick_getter_sound(c, g, game, this) }, Returns::Nothing),
    // `sub_824E46B0(flag)`: an SFXCTL factory: 0x248 bytes (name 0x8224A64C, pool 0x8302D2A0), then `sub_824E4740`.
    port(0x824E_46B0, |c, g, game| boot::component_factory(c, g, game, 0x248, 0x8224_A64C, 0x8302_D2A0, boot::Made::Constructor(0x824E_4740)), Returns::D3),
    // `sub_824E4740(this)`: a component constructor (vtable 0x822FCEC0, `boot::FIELDS_824E4740`).
    port(0x824E_4740, |c, g, _| boot::sfxctl_component(c, g, 0x822F_CEC0, boot::FIELDS_824E4740), Returns::D3),
    // `sub_824E4868`: the skate prop's stop (virtual 8).
    port(0x824E_4868, |c, g, game| sfx28::stop_skate_prop_sounds(c, g, game), Returns::Nothing),
    // `sub_824E48A0`: the skate prop's reset, tail to sub_824E6068.
    port(0x824E_48A0, |c, g, game| sfx23::reset_dynamic_skate(c, g, game), Returns::Nothing),
    // `sub_824E48D0(this, dt)`: the skate prop's update (player, banks, start/stop, state events).
    port(0x824E_48D0, |c, g, game| sfx23::update_dynamic_skate(c, g, game), Returns::Nothing),
    // `sub_824E4BD0`: the skate prop's events, sound and banks released.
    port(0x824E_4BD0, |c, g, game| sfx25::stop_skate_prop(c, g, game), Returns::Nothing),
    // `sub_824E4D28`: the skate prop's rolling loop event at +0x44.
    port(0x824E_4D28, |c, g, game| sfx25::start_skate_roll(c, g, game), Returns::Nothing),
    // `sub_824E4FB0(this)`: refresh the voice block `[+0x3C]` (gain 1, send 5, scale `+0x19C`).
    port(0x824E_4FB0, |c, g, game| sounds::refresh_voice_block(c, g, game, 1, 5, 0x19C, 0x3C), Returns::Nothing),
    // `sub_824E5208(this)`: fill the mix parameter block `[+0x44]` from the voice's virtuals (distance-delayed, clamped).
    port(0x824E_5208, |c, g, game| sounds::fill_mix_block(c, g, game, 0x44, (7, 0xB), (0x28, 0x34), None), Returns::Nothing),
    // `sub_824E55E8`: the skate prop's sliding loop event at +0x48.
    port(0x824E_55E8, |c, g, game| sfx25::start_skate_slide(c, g, game), Returns::Nothing),
    // `sub_824E58A0(this)`: refresh the voice block `[+0x40]` (gain 0xE, send 0x10, scale `+0x230`).
    port(0x824E_58A0, |c, g, game| sounds::refresh_voice_block(c, g, game, 0xE, 0x10, 0x230, 0x40), Returns::Nothing),
    // `sub_824E5AF8(this)`: fill the room parameter block `[+0x48]` from the voice's virtuals (as `sub_824E5208`, plus `+0x30`).
    port(0x824E_5AF8, |c, g, game| sounds::fill_mix_block(c, g, game, 0x48, (0xF, 0x11), (0x2C, 0x44), Some(0x30)), Returns::Nothing),
    // `sub_824E5F18`: refresh and post up to four blocks (`+0x3C..+0x48`), then `sub_824E6D60`.
    port(0x824E_5F18, |c, g, game| { let this = r(c, 3); sounds::tick_four_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824E6068`: the skate prop's attributes (record words, name, bank settings, 37 fields).
    port(0x824E_6068, |c, g, game| sfx25::load_skate_prop_attributes(c, g, game), Returns::Nothing),
    // `sub_824E6B88(this, owner)`: the skate prop's bank name and settings, or the defaults.
    port(0x824E_6B88, |c, g, game| sfx23::load_bank_settings(c, g, game), Returns::Nothing),
    // `sub_824E6D60(this)`: run the random splice voice (cooldown, roll, start, update or free).
    port(0x824E_6D60, |c, g, game| sounds::update_splice_voice(c, g, game), Returns::Nothing),
    // `sub_824E6FE8`: a random value blended by speed.
    port(0x824E_6FE8, |c, g, game| { let this = r(c, 3); Ok(c.f[1] = sounds::speed_random_value(c, g, game, this)?) }, Returns::F1),
    // `sub_824E7128`: a random level blended by speed.
    port(0x824E_7128, |c, g, game| { let this = r(c, 3); Ok(c.f[1] = sounds::speed_random_level(c, g, game, this)?) }, Returns::F1),
    // `sub_824E7250(this, dt)`: the skate prop's state events (0x205A/B/C) and timer.
    port(0x824E_7250, |c, g, game| sfx23::skate_prop_state(c, g, game), Returns::Nothing),
    // `sub_824E75C8(flag)`: an SFXCTL factory: 0x90 bytes (name 0x8224A698, pool 0x8302D2B0), then `sub_824E7658`.
    port(0x824E_75C8, |c, g, game| boot::component_factory(c, g, game, 0x90, 0x8224_A698, 0x8302_D2B0, boot::Made::Constructor(0x824E_7658)), Returns::D3),
    // `sub_824E7658(this)`: a component constructor (vtable 0x822FCF08) and its "x_jet_rolling.grain"; this.
    port(0x824E_7658, |c, g, game| boot::component_jet_grain(c, g, game), Returns::D3),
    // `sub_824E7768`: SFXObj_SenseOfSpeed's deleting destructor.
    port(0x824E_7768, |c, g, game| sfx28::delete_sense_of_speed(c, g, game), Returns::D3),
    // `sub_824E77D0`: SFXObj_SenseOfSpeed's destructor.
    port(0x824E_77D0, |c, g, game| sfx28::destroy_sense_of_speed(c, g, game), Returns::Nothing),
    // `sub_824E7830`: drop a track's nodes and give its source back to the allocator.
    port(0x824E_7830, |c, g, game| sounds::drop_track_source(c, g, game), Returns::Nothing),
    // `sub_824E78F0`: make the rocket voices.
    port(0x824E_78F0, |c, g, game| { let this = r(c, 3); sounds::make_rocket_voices(c, g, game, this) }, Returns::Nothing),
    // `sub_824E7980`: the speed-driven grain layers: the `+0x24`/`+0x28` blocks made or dropped by the player's speeds, the grain player `+0x64` bound and started above `+0x88`, stopped at or below.
    port(0x824E_7980, |c, g, game| { let this = r(c, 3); sfx11::update_grain_layers(c, g, game, this) }, Returns::Nothing),
    // `sub_824E7CB0`: refresh the speed blocks at `this+0x24` / `this+0x28`.
    port(0x824E_7CB0, |c, g, game| { let this = r(c, 3); sfx5::refresh_speed_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824E80D0(this)`: `SFXObj_SenseOfSpeed`'s attributes (r3 is the last lookup's).
    port(0x824E_80D0, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx21::load_sense_of_speed_attributes(c, g, game, this)?) }, Returns::Nothing),
    // `sub_824E8650(flag)`: an SFXCTL factory: 0xAC bytes (name 0x8224A6E0, pool 0x8302D2C0), then `sub_824E86E0`.
    port(0x824E_8650, |c, g, game| boot::component_factory(c, g, game, 0xAC, 0x8224_A6E0, 0x8302_D2C0, boot::Made::Constructor(0x824E_86E0)), Returns::D3),
    // `sub_824E86E0(this)`: a component constructor (vtable 0x822FCF50, `boot::FIELDS_824E86E0`).
    port(0x824E_86E0, |c, g, _| boot::sfxctl_component(c, g, 0x822F_CF50, boot::FIELDS_824E86E0), Returns::D3),
    // `sub_824E8850(this, n)`: an SFXCTL selector: 0 -> 1, 1 -> 0, else -1.
    port(0x824E_8850, |c, _, _| boot::select(c, &[1, 0]), Returns::D3),
    // `sub_824E8878(this, child)`: an SFXCTL child slot: kind 0 to `+0x20`, kind 1 to `+0x1C`.
    port(0x824E_8878, |c, g, _| boot::child_slot(c, g, &[(0, 0x20), (1, 0x1C)]), Returns::D3),
    // `sub_824E88A0(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x24` = owner.
    port(0x824E_88A0, |c, g, _| boot::set_owner(c, g, &[0x10, 0x24], None), Returns::D3),
    // `sub_824E8928`: build the two voice records at `+0x34` and `+0x68` from the virtual getters (`sub_82492580`).
    port(0x824E_8928, |c, g, game| { let this = r(c, 3); sfx9::build_pair_records(c, g, game, this) }, Returns::Nothing),
    // `sub_824E8F08(flag)`: an SFXCTL factory: 0x1F0 bytes (name 0x8224A700, pool 0x8302D2D0), then `sub_824E8F98`.
    port(0x824E_8F08, |c, g, game| boot::component_factory(c, g, game, 0x1F0, 0x8224_A700, 0x8302_D2D0, boot::Made::Constructor(0x824E_8F98)), Returns::D3),
    // `sub_824E8F98(this)`: a component constructor (vtable 0x822FCF98) with two `sub_824D7CE8` halves; this.
    port(0x824E_8F98, |c, g, game| boot::component_two_halves(c, g, game, 0x822F_CF98, boot::FIELDS_824E8F98), Returns::D3),
    // `sub_824E9118`: release a skater's tracks, groups and bindings.
    port(0x824E_9118, |c, g, game| sounds::release_skater_tracks(c, g, game), Returns::Nothing),
    // `sub_824E9270`: the grind sounds, curves and holds.
    port(0x824E_9270, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_grind(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824E9628`: the board's sound pass (blocks, three getter groups, getter sounds).
    port(0x824E_9628, |c, g, game| { let this = r(c, 3); sounds::tick_board_sounds(c, g, game, this) }, Returns::Nothing),
    // `sub_824E9678`: the ride splices.
    port(0x824E_9678, |c, g, game| { let (this, flag, force, level) = (r(c, 3), c.r[5], c.r[6], c.f[1]); sounds::update_ride_splices(c, g, game, this, flag, force, level) }, Returns::Nothing),
    // `sub_824E9AB8`: tick the getter-driven splice groups at `+0x1BC`/`+0x1C0`.
    port(0x824E_9AB8, |c, g, game| { let this = r(c, 3); sounds::tick_getter_groups_1bc(c, g, game, this) }, Returns::Nothing),
    // `sub_824E9D10`: the band-valued splice groups.
    port(0x824E_9D10, |c, g, game| { let (this, level) = (r(c, 3), c.f[1]); sounds::update_band_splices(c, g, game, this, level) }, Returns::Nothing),
    // `sub_824E9FD8`: make the two parameter blocks when missing, then start the splice records of each enabled pair.
    port(0x824E_9FD8, |c, g, game| { let this = r(c, 3); sfx10::build_splice_pairs(c, g, game, this) }, Returns::Nothing),
    // `sub_824EA9C8`: tick the getter-driven splice groups at `+0x1B0`/`+0x1AC`.
    port(0x824E_A9C8, |c, g, game| { let this = r(c, 3); sounds::tick_getter_groups_1b0(c, g, game, this) }, Returns::Nothing),
    // `sub_824EAC38`: tick the getter-driven splice groups at `+0x1B8`/`+0x1B4`.
    port(0x824E_AC38, |c, g, game| { let this = r(c, 3); sounds::tick_getter_groups_1b8(c, g, game, this) }, Returns::Nothing),
    // `sub_824EAEA8`: refill and post the two parameter blocks, then tick both slots' splices.
    port(0x824E_AEA8, |c, g, game| { let this = r(c, 3); sounds::fill_board_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_824EBA08`: post event 0x2056 to the owner's live slot entry.
    port(0x824E_BA08, |c, g, game| { let (this, quiet) = (r(c, 3), c.r[4]); sounds::post_slot_event(c, g, game, this, quiet) }, Returns::Nothing),
    // `sub_824EBB58`: the two latched one-shot splice sounds.
    port(0x824E_BB58, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::update_timer_sounds(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824EBE78`: tick or drop the getter-driven splice sounds at `+0x1E4`/`+0x1E8`.
    port(0x824E_BE78, |c, g, game| { let this = r(c, 3); sounds::tick_getter_sounds_1e4(c, g, game, this) }, Returns::Nothing),
    // `sub_824EC1A0(kind)`: `SFXObj_HandGrabs`' factory; the object or 0.
    port(0x824E_C1A0, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_hand_grabs(c, g, game, kind)?) }, Returns::D3),
    // `sub_824EC2E8`: SFXObj_HandGrabs' deleting destructor.
    port(0x824E_C2E8, |c, g, game| sfx28::delete_hand_grabs(c, g, game), Returns::D3),
    // `sub_824EC370`: free the groups at `+0x28`, `+0x2C` and `+0x30`.
    port(0x824E_C370, |c, g, game| { let this = r(c, 3); for at in [0x28u32, 0x2C, 0x30] { sounds::free_slot(c, g, game, this.wrapping_add(at), 0x70)?; } Ok(()) }, Returns::Nothing),
    // `sub_824EC3E0`: three ticks with the owner on, then channel 0 from `+0x24`.
    port(0x824E_C3E0, |c, g, game| { let this = r(c, 3); sounds::tick_three_then_channel(c, g, game, this) }, Returns::Nothing),
    // `sub_824EC470`: tail call into `sub_824ECC98` while `[+0x10]` has `+0x48`.
    port(0x824E_C470, |c, g, game| { let this = r(c, 3); sounds::tail_if_flag(c, g, game, this, 0x10, 0x48, false, 0x824E_CC98) }, Returns::Nothing),
    // `sub_824EC488`: switch the pair of splice groups.
    port(0x824E_C488, |c, g, game| { let this = r(c, 3); sounds::switch_pair_splices(c, g, game, this) }, Returns::Nothing),
    // `sub_824EC670`: switch the table splices at `+0x28` to `+0x30` on the player's `+0x2F8`.
    port(0x824E_C670, |c, g, game| { let this = r(c, 3); sfx8::switch_table_splices_25(c, g, game, this) }, Returns::Nothing),
    // `sub_824EC958`: switch the collection-row splices at `+0x28` to `+0x30` on the player's `+0x2E9`.
    port(0x824E_C958, |c, g, game| { let this = r(c, 3); sfx8::switch_table_splices_26(c, g, game, this) }, Returns::Nothing),
    // `sub_824ECC98`: tick the three voice groups.
    port(0x824E_CC98, |c, g, game| { let this = r(c, 3); sounds::tick_three_groups(c, g, game, this) }, Returns::Nothing),
    // `sub_824ED0A0(kind)`: `SFXObj_ObjectInstance`'s factory; the object or 0.
    port(0x824E_D0A0, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_object_instance(c, g, game, kind)?) }, Returns::D3),
    // `sub_824ED3D0(flag)`: an SFXCTL factory: 0x84 bytes (name 0x8224A77C, pool 0x8302D300), then `sub_824ED460`.
    port(0x824E_D3D0, |c, g, game| boot::component_factory(c, g, game, 0x84, 0x8224_A77C, 0x8302_D300, boot::Made::Constructor(0x824E_D460)), Returns::D3),
    // `sub_824ED460(this)`: a component constructor (vtable 0x822FC968) with the output format at `+0x24`; this.
    port(0x824E_D460, |c, g, game| boot::component_ed460(c, g, game), Returns::D3),
    // `sub_824ED530`: re-read the cached values when enabled.
    port(0x824E_D530, |c, g, game| { let this = r(c, 3); sounds::refresh_cached_values(c, g, game, this) }, Returns::Nothing),
    // `sub_824ED548`: cache six virtual getters.
    port(0x824E_D548, |c, g, game| { let this = r(c, 3); sounds::cache_virtual_values(c, g, game, this) }, Returns::Nothing),
    // `sub_824ED640(flag)`: an SFXCTL factory: 0x24 bytes ("SFXObj_Bloom", pool 0x8302D310), vtable 0x822FC9B0.
    port(0x824E_D640, |c, g, game| boot::component_factory(c, g, game, 0x24, 0x8224_A7A0, 0x8302_D310, boot::Made::Header(0x822F_C9B0, &[boot::Field::F(0x1C, boot::F_ZERO), boot::Field::W(0x20, 0)])), Returns::D3),
    // `sub_824ED830`: a jump to `sub_824ED840`.
    port(0x824E_D830, |c, g, game| call(c, g, game, 0x824E_D840, 0, &[]).map(drop), Returns::Nothing),
    // `sub_824ED838`: a thunk to `sub_824ED9E8`.
    port(0x824E_D838, |c, g, game| { let this = r(c, 3); sfx7::refresh_level_block(c, g, game, this) }, Returns::Nothing),
    // `sub_824ED840`: tick the master level.
    port(0x824E_D840, |c, g, game| { let this = r(c, 3); sounds::tick_master_level(c, g, game, this) }, Returns::Nothing),
    // `sub_824ED9E8`: refresh and post the level block at `+0x20`.
    port(0x824E_D9E8, |c, g, game| { let this = r(c, 3); sfx7::refresh_level_block(c, g, game, this) }, Returns::D3),
    // `sub_824EDAD8(flag)`: an SFXCTL factory: 0x24 bytes ("SFXObj_VU", pool 0x8302D320), vtable 0x822FC9F8.
    port(0x824E_DAD8, |c, g, game| boot::component_factory(c, g, game, 0x24, 0x8224_A7BC, 0x8302_D320, boot::Made::Header(0x822F_C9F8, &[boot::Field::W(0x1C, 0), boot::Field::W(0x20, 0)])), Returns::D3),
    // `sub_824EDBE8`: the two level meters, rate-limited, to their channels.
    port(0x824E_DBE8, |c, g, game| { let this = r(c, 3); sounds::meter_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824EDFD0(flag)`: an SFXCTL factory: 0x20 bytes ("SFXObj_Challenge", pool 0x8302D330), vtable 0x822FC200.
    port(0x824E_DFD0, |c, g, game| boot::component_factory(c, g, game, 0x20, 0x8224_A7DC, 0x8302_D330, boot::Made::Header(0x822F_C200, &[boot::Field::B(0x1C, 0)])), Returns::D3),
    // `sub_824EE158`: register at the root's `+0x2D0`.
    port(0x824E_E158, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDC4, 0x2D0), Returns::Nothing),
    // `sub_824EE198`: the sound's mode switches from the game root.
    port(0x824E_E198, |c, g, game| { let this = r(c, 3); objects::mode_flags(c, g, game, this) }, Returns::Nothing),
    // `sub_824EE610(flag)`: an SFXCTL factory: 0x20 bytes ("SFXObj_HOM", pool 0x8302D340), vtable 0x822FCA40.
    port(0x824E_E610, |c, g, game| boot::component_factory(c, g, game, 0x20, 0x8224_A7FC, 0x8302_D340, boot::Made::Header(0x822F_CA40, &[boot::Field::B(0x1C, 0), boot::Field::B(0x1D, 0)])), Returns::D3),
    // `sub_824EE720`: the state levels 0-4.
    port(0x824E_E720, |c, g, game| { let this = r(c, 3); sfx2::push_state_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824EE9E8(flag)`: an SFXCTL factory: 0x20 bytes ("SFXObj_Menu", pool 0x8302D350), vtable 0x822FC2D8.
    port(0x824E_E9E8, |c, g, game| boot::component_factory(c, g, game, 0x20, 0x8224_A814, 0x8302_D350, boot::Made::Header(0x822F_C2D8, &[boot::Field::B(0x1C, 0), boot::Field::B(0x1D, 0)])), Returns::D3),
    // `sub_824EEB78`: register at the root's `+0x2DC`.
    port(0x824E_EB78, |c, g, _| sounds::register_object(g, r(c, 3), 0x830C_FDC4, 0x2DC), Returns::Nothing),
    // `sub_824EEBB8`: the front-end channels.
    port(0x824E_EBB8, |c, g, game| { let this = r(c, 3); sounds::set_front_end_channels(c, g, game, this) }, Returns::Nothing),
    // `sub_824EEF20(flag)`: an SFXCTL factory: 0x4D8 bytes (name 0x8224A830, pool 0x8302D360), then `sub_824EEFB0`.
    port(0x824E_EF20, |c, g, game| boot::component_factory(c, g, game, 0x4D8, 0x8224_A830, 0x8302_D360, boot::Made::Constructor(0x824E_EFB0)), Returns::D3),
    // `sub_824EEFB0(this)`: a component constructor (vtable 0x822FC248, 30 records from `+0x1C`).
    port(0x824E_EFB0, |c, g, _| boot::component_eefb0(c, g), Returns::D3),
    // `sub_824EF038`: the 0x822FC248 component's deleting destructor.
    port(0x824E_F038, |c, g, game| sfx28::delete_component_eefb0(c, g, game), Returns::D3),
    // `sub_824EF0B8`: load the "default" voice list into its 40-byte records.
    port(0x824E_F0B8, |c, g, game| sounds::load_default_voices(c, g, game), Returns::Nothing),
    // `sub_824EF378`: hand each live channel's level to the listener.
    port(0x824E_F378, |c, g, game| { let this = r(c, 3); objects::push_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824EF458`: an object's level for an Attrib key.
    port(0x824E_F458, |c, g, _| Ok(c.f[1] = leaves::keyed_level(g, r(c, 3), c.r[4])?), Returns::F1),
    // `sub_824EF4C8`: a bounded random walk.
    port(0x824E_F4C8, |c, g, _| leaves::wander(g, r(c, 3)), Returns::Nothing),
    // `sub_824EF630(kind)`: `SFXObj_Takedown`'s factory; the object or 0.
    port(0x824E_F630, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_takedown(c, g, game, kind)?) }, Returns::D3),
    // `sub_824EF770`: SFXObj_Takedown's deleting destructor.
    port(0x824E_F770, |c, g, game| sfx28::delete_takedown(c, g, game), Returns::D3),
    // `sub_824EF7F0`: delete the objects at `+0x28` and `+0x2C`.
    port(0x824E_F7F0, |c, g, game| { let this = r(c, 3); for at in [0x28u32, 0x2C] { sounds::delete_slot(c, g, game, this.wrapping_add(at), 0x70)?; } Ok(()) }, Returns::Nothing),
    // `sub_824EF870`: two ticks while both owners are on.
    port(0x824E_F870, |c, g, game| { let this = r(c, 3); sounds::tick_owner_on(c, g, game, this) }, Returns::Nothing),
    // `sub_824EF8C8`: the latched one-shot splice sound on the player's `+0x320`.
    port(0x824E_F8C8, |c, g, game| { let this = r(c, 3); sounds::latch_sound_320(c, g, game, this) }, Returns::Nothing),
    // `sub_824EFA60`: a landing's sounds.
    port(0x824E_FA60, |c, g, game| { let this = r(c, 3); sounds::post_landing(c, g, game, this) }, Returns::Nothing),
    // `sub_824EFD78`: a word of the Attrib cache's `+0x78` collection picked by the root, owner and player state.
    port(0x824E_FD78, |c, g, game| { let (this, out) = (r(c, 3), r(c, 4)); let word = sfx7::pick_cache_word(c, g, game, this, out)?; Ok(c.r[3] = u64::from(word)) }, Returns::D3),
    // `sub_824EFFE0`: the two getter sounds, while live.
    port(0x824E_FFE0, |c, g, game| { let this = r(c, 3); sounds::gated_pair(c, g, game, this, [0x824F_0038, 0x824F_01E8]) }, Returns::Nothing),
    // `sub_824F0038`: tick or drop the getter-driven splice sound at `+0x28`.
    port(0x824F_0038, |c, g, game| { let this = r(c, 3); sounds::tick_getter_sound_28(c, g, game, this) }, Returns::Nothing),
    // `sub_824F01E8`: tick or drop the getter-driven splice sound at `+0x2C`.
    port(0x824F_01E8, |c, g, game| { let this = r(c, 3); sounds::tick_getter_sound_2c(c, g, game, this) }, Returns::Nothing),
    // `sub_824F03B8(kind)`: `SFXObj_DropIn`'s factory; the object or 0.
    port(0x824F_03B8, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx21::new_drop_in(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F04E8`: SFXObj_DropIn's deleting destructor.
    port(0x824F_04E8, |c, g, game| sfx28::delete_drop_in(c, g, game), Returns::D3),
    // `sub_824F0568(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x1C` = owner.
    port(0x824F_0568, |c, g, _| boot::set_owner(c, g, &[0x10, 0x1C], None), Returns::D3),
    // `sub_824F0578`: the two latched sounds, while live.
    port(0x824F_0578, |c, g, game| { let this = r(c, 3); sounds::gated_pair(c, g, game, this, [0x824F_05D0, 0x824F_0718]) }, Returns::Nothing),
    // `sub_824F05D0`: the latched one-shot splice sound on the player's `+0x329`.
    port(0x824F_05D0, |c, g, game| { let this = r(c, 3); sounds::latch_sound_329(c, g, game, this) }, Returns::Nothing),
    // `sub_824F0718`: the latched one-shot splice sound on the player's `+0x32A`.
    port(0x824F_0718, |c, g, game| { let this = r(c, 3); sounds::latch_sound_32a(c, g, game, this) }, Returns::Nothing),
    // `sub_824F0880(flag)`: an SFXCTL factory: 0x44 bytes (name 0x8224A89C, pool 0x8302D390), then `sub_824F0910`.
    port(0x824F_0880, |c, g, game| boot::component_factory(c, g, game, 0x44, 0x8224_A89C, 0x8302_D390, boot::Made::Constructor(0x824F_0910)), Returns::D3),
    // `sub_824F0910(this)`: a component constructor (vtable 0x822FCB18).
    port(0x824F_0910, |c, g, _| boot::component_f0910(c, g), Returns::D3),
    // `sub_824F0980`: the 0x822FCB18 component's deleting destructor.
    port(0x824F_0980, |c, g, game| sfx28::delete_component_f0910(c, g, game), Returns::D3),
    // `sub_824F0A00`: delete the 0x822FCB18 component's five owned objects.
    port(0x824F_0A00, |c, g, game| sfx28::destroy_component_f0910(c, g, game), Returns::Nothing),
    // `sub_824F0E38`: `sub_824F0E50` once the owner is on.
    port(0x824F_0E38, |c, g, game| { let this = r(c, 3); sfx8::tick_getter_sounds_if_on(c, g, game, this) }, Returns::Nothing),
    // `sub_824F0E50`: tick or destroy the five getter-driven sounds at `+0x28..=+0x38`.
    port(0x824F_0E50, |c, g, game| { let this = r(c, 3); sfx7::tick_getter_sounds_28(c, g, game, this) }, Returns::D3),
    // `sub_824F12D0(flag)`: an SFXCTL factory: 0x28 bytes ("SFXObj_Tazer", pool 0x8302D3A0), vtable 0x822FCB60.
    port(0x824F_12D0, |c, g, game| boot::component_factory(c, g, game, 0x28, 0x8224_A8C0, 0x8302_D3A0, boot::Made::Header(0x822F_CB60, &[boot::Field::W(0x1C, 0), boot::Field::W(0x20, 0), boot::Field::W(0x24, 0)])), Returns::D3),
    // `sub_824F1468(this, owner)`: an SFXCTL owner setter: `+0x10`, `+0x20` = owner.
    port(0x824F_1468, |c, g, _| boot::set_owner(c, g, &[0x10, 0x20], None), Returns::D3),
    // `sub_824F1548`: tail call into `sub_824F1560` while the owner's `+0x34` is set.
    port(0x824F_1548, |c, g, game| { let this = r(c, 3); sounds::tail_if_flag(c, g, game, this, 0x20, 0x34, false, 0x824F_1560) }, Returns::Nothing),
    // `sub_824F1560(this)`: refresh the state block's four clamped values, then redeliver under the mutex.
    port(0x824F_1560, |c, g, game| sounds::refresh_state_block(c, g, game), Returns::Nothing),
    // `sub_824F16D0`: CSTATEMGR_Collision factory: allocate by name or from the current heap, set the fields.
    port(0x824F_16D0, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_collision(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F17B8(this)`: init virtual: ten registry children (virtual 1 with 1), byte `+0x18` = 1.
    port(0x824F_17B8, |c, g, game| boot::init_children(c, g, game, 10, 1, false, None), Returns::Nothing),
    // `sub_824F1818` / `sub_824F1A38` / `sub_824F2238`: claim an idle object (stopping the oldest); the first idle one; idle or stolen.
    port(0x824F_1818, |c, g, game| { let this = r(c, 3); let node = sfx2::claim_idle(c, g, game, this)?; Ok(c.r[3] = u64::from(node)) }, Returns::R3),
    // `sub_824F18F0`: CSTATEMGR_Whoosh factory: allocate by name or from the current heap, set the fields.
    port(0x824F_18F0, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_whoosh(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F19D8(this)`: init virtual: three registry children (virtual 1 with 1), byte `+0x18` = 1.
    port(0x824F_19D8, |c, g, game| boot::init_children(c, g, game, 3, 1, false, None), Returns::Nothing),
    port(0x824F_1A38, |c, g, _| Ok(c.r[3] = u64::from(sfx2::first_idle(g, r(c, 3))?)), Returns::R3),
    // `sub_824F1A88`: CSTATEMGR_Environment factory: allocate by name or from the current heap, set the fields.
    port(0x824F_1A88, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_environment(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F1B70`: the state managers' base deleting destructor.
    port(0x824F_1B70, |c, g, game| sfx28::delete_state_manager(c, g, game), Returns::D3),
    // `sub_824F1BD0(this)`: init virtual: one registry child (virtual 1 with 1, virtual 3 with 0), byte `+0x18` = 1.
    port(0x824F_1BD0, |c, g, game| boot::init_one_child(c, g, game), Returns::Nothing),
    // `sub_824F1C60`: CSTATEMGR_Main factory: allocate by name or from the current heap, set the fields.
    port(0x824F_1C60, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_main(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F1D48`: init virtual: make the registry child, its virtuals 1 and 3, then the id at +0xC.
    port(0x824F_1D48, |c, g, game| { let (this, id) = (c.r[3], r(c, 4)); Ok(c.r[3] = sfx17::init_with_child(c, g, game, this, id)?) }, Returns::D3),
    // `sub_824F1DA0`: assign from field `0xBCC42BA112868865`.
    port(0x824F_1DA0, |c, g, game| { let (binding, out) = (r(c, 3), r(c, 4)); Ok(c.r[3] = sounds::assign_from_field(c, g, game, binding, out)?) }, Returns::R3),
    // `sub_824F1E40`: CSTATEMGR_Player factory: allocate by name or from the current heap, set the fields.
    port(0x824F_1E40, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_player(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F1F40(this)`: init virtual: `+0x1C`/`+0x20` -1, two registry children (virtual 1 with 0x1FFF), byte `+0x18` = 1.
    port(0x824F_1F40, |c, g, game| boot::init_children(c, g, game, 2, 0x1FFF, true, None), Returns::Nothing),
    // `sub_824F1FB0`: keep or remake the per-voice nodes.
    port(0x824F_1FB0, |c, g, game| { let this = r(c, 3); sounds::sync_voice_nodes(c, g, game, this) }, Returns::Nothing),
    port(0x824F_2238, |c, g, game| { let (this, record) = (r(c, 3), r(c, 4)); let node = sfx2::idle_or_steal(c, g, game, this, record)?; Ok(c.r[3] = u64::from(node)) }, Returns::R3),
    // `sub_824F22F8`: CSTATEMGR_TrafficCar factory: allocate by name or from the current heap, set the fields.
    port(0x824F_22F8, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_traffic_car(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F23F0(this)`: init virtual: four registry children (virtual 1 with 0xF), byte `+0x18` = 1, `+0x20` = 0.0.
    port(0x824F_23F0, |c, g, game| boot::init_children(c, g, game, 4, 0xF, false, Some(0x20)), Returns::Nothing),
    // `sub_824F2460`: match the world's record ids against the list every 4 s.
    port(0x824F_2460, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx2::sync_records(c, g, game, this, dt) }, Returns::Nothing),
    port(0x824F_2630, |c, g, game| Ok(c.r[3] = u64::from(leaves::field_or_zero(g, game, r(c, 3), 0x4929_64E7_1634_DA6D, 0)?)), Returns::R3),
    // `sub_824F2688(this)`: construct a voice state block (ids 0x68, 0x44 and 0x8F, 1.0 at `+0x58`); this.
    port(0x824F_2688, |c, g, game| boot::construct_voice_state(c, g, game), Returns::D3),
    // `sub_824F2740`: CSTATEMGR_Pedestrian factory: allocate by name or from the current heap, set the fields.
    port(0x824F_2740, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_pedestrian(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F2830(this)`: init virtual: fifteen registry children (virtual 1 with 0xF), byte `+0x18` = 1.
    port(0x824F_2830, |c, g, game| boot::init_children(c, g, game, 15, 0xF, false, None), Returns::Nothing),
    // `sub_824F2890` / `sub_824F4108`: sync the voices / the nearest records with the world.
    port(0x824F_2890, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx3::sync_voices(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824F2DF0`: the two range records of the node for an id; returns its `+0x40`.
    port(0x824F_2DF0, |c, g, _| { let word = sfx6::node_ranges(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6))?; Ok(c.r[3] = u64::from(word)) }, Returns::R3),
    // `sub_824F2EA8`: the link of the node for an id (`+0xA0`, plus 0x2C), its `+0x40` to `*out`.
    port(0x824F_2EA8, |c, g, _| { let link = sfx6::node_link(g, r(c, 3), r(c, 4), r(c, 5))?; Ok(c.r[3] = link) }, Returns::D3),
    // `sub_824F2F08`: event 0x2063 through the listener `+0xA0`.
    port(0x824F_2F08, |c, g, game| { let (this, words, block) = (r(c, 3), r(c, 4), r(c, 5)); let target = g.u32(this.wrapping_add(0xA0))?; sounds::post_2063(c, g, game, target, words, block, 0x824D_9DB8) }, Returns::Nothing),
    // `sub_824F2F98`: CSTATEMGR_Emitter factory: allocate by name or from the current heap, set the fields.
    port(0x824F_2F98, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_emitter(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F30B0`: CSTATEMGR_Crowd factory: allocate by name or from the current heap, then the crowd set-up.
    port(0x824F_30B0, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_crowd(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F3140`: the crowd set-up (fields, 30 slots cleared through the stack vector).
    port(0x824F_3140, |c, g, _| { let (this, sp) = (r(c, 3), r(c, 1)); sfx17::set_up_crowd(g, this, sp) }, Returns::Nothing),
    // `sub_824F31D8`: CSTATEMGR_Crowd's deleting destructor.
    port(0x824F_31D8, |c, g, game| sfx28::delete_crowd_state(c, g, game), Returns::D3),
    // `sub_824F3260`: start the object's voices for a listener (positions, priorities, then the nearest five).
    port(0x824F_3260, |c, g, game| sfx15::start_voices(c, g, game), Returns::Nothing),
    // `sub_824F3630`: the pending call (`+0x38`) then the listed objects advance.
    port(0x824F_3630, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::advance_with_pending(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824F3688`: CSTATEMGR_Crowd's shut-down (virtual 6).
    port(0x824F_3688, |c, g, game| sfx28::crowd_shutdown(c, g, game), Returns::Nothing),
    // `sub_824F36C0(this, kind, key)`: rebind the key and post it to the listeners.
    port(0x824F_36C0, |c, g, game| sounds::post_listeners(c, g, game), Returns::Nothing),
    // `sub_824F3850(this)`: release the active listeners' streams, clear `+0x30`, reset the audio system's levels.
    port(0x824F_3850, |c, g, game| boot::release_listeners(c, g, game), Returns::Nothing),
    // `sub_824F3A90`: the five nearest in-use entries (x-z plane) of the 30 from `this + 0x40` into `out`; returns how many.
    port(0x824F_3A90, |c, g, _| { let (this, at, out) = (r(c, 3), r(c, 4), r(c, 5)); sfx13::nearest_five(c, g, this, at, out) }, Returns::R3),
    // `sub_824F3D18`: CSTATEMGR_DynamicObject factory: allocate by name or from the current heap, set the fields.
    port(0x824F_3D18, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_dynamic_object(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F3E78`: CSTATEMGR_DynamicObject's deleting destructor.
    port(0x824F_3E78, |c, g, game| sfx28::delete_dynamic_object_state(c, g, game), Returns::D3),
    // `sub_824F3EE0`: CSTATEMGR_DynamicObject's destructor.
    port(0x824F_3EE0, |c, g, game| sfx28::destroy_dynamic_object_state(c, g, game), Returns::Nothing),
    // `sub_824F3FB0(this)`: init virtual: five registry children (virtual 1 with 3) and the two swap bank blocks.
    port(0x824F_3FB0, |c, g, game| boot::init_swap_banks(c, g, game), Returns::Nothing),
    port(0x824F_4108, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx3::sync_nearest(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824F4540`: the voice pair's level commands under the mixer lock, then its ticks.
    port(0x824F_4540, |c, g, game| { let this = r(c, 3); sounds::tick_voice_pair(c, g, game, this) }, Returns::Nothing),
    // `sub_824F46B8(this)`: the two swap-bank chains (`sub_82B48C48` over Sub0/Gai0/FSS0/PI20/Pn21/Sen0), their parameter and the queued command.
    port(0x824F_46B8, |c, g, game| boot::build_swap_chains(c, g, game), Returns::Nothing),
    // `sub_824F4AD8(this, key)`: the board player's prop key, its voice levels reset on a change.
    port(0x824F_4AD8, |c, g, game| sfx25::set_player_key(c, g, game), Returns::Nothing),
    // `sub_824F4BD0(this, surface)`: the board player's surface, levels queued to its voices.
    port(0x824F_4BD0, |c, g, game| sfx25::set_player_surface(c, g, game), Returns::Nothing),
    // `sub_824F4D70`: the board player's attributes from its prop's collection.
    port(0x824F_4D70, |c, g, game| sfx25::load_player_attributes(c, g, game), Returns::Nothing),
    // `sub_824F51E0`: step wobble `index`: phase, sine swing, random depth and hold, the level mapped from the speed.
    port(0x824F_51E0, |c, g, game| { let (this, index) = (r(c, 3), r(c, 4)); sfx13::step_wobble(c, g, game, this, index) }, Returns::Nothing),
    // `sub_824F53F0`: post the wobble levels of both parts.
    port(0x824F_53F0, |c, g, game| { let this = r(c, 3); sounds::post_wobble_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824F58A8`: run down a random timer and re-roll it.
    port(0x824F_58A8, |c, g, game| sounds::step_random_timer(c, g, game), Returns::Nothing),
    // `sub_824F59E0`: run down a level-scaled random timer.
    port(0x824F_59E0, |c, g, game| sounds::step_scaled_timer(c, g, game), Returns::Nothing),
    // `sub_824F5B28`: count a record timer down and redraw it.
    port(0x824F_5B28, |c, g, game| { let (this, index) = (r(c, 3), r(c, 4)); sounds::tick_record_timer(c, g, game, this, index) }, Returns::Nothing),
    // `sub_824F5D10`: the two voice levels under the mixer lock.
    port(0x824F_5D10, |c, g, game| { let this = r(c, 3); sounds::tick_voice_levels(c, g, game, this) }, Returns::Nothing),
    // `sub_824F5EB8`: count the gap timer down and redraw it.
    port(0x824F_5EB8, |c, g, game| { let this = r(c, 3); sounds::tick_gap_timer(c, g, game, this) }, Returns::Nothing),
    // `sub_824F6090`: CSTATEMGR_Speaker factory: allocate by name or from the current heap, set the fields.
    port(0x824F_6090, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_speaker(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F61A0`: CSTATEMGR_Speaker's deleting destructor.
    port(0x824F_61A0, |c, g, game| sfx28::delete_speaker_state(c, g, game), Returns::D3),
    // `sub_824F6258(this)`: init virtual: three indexed registry children while the one-shot byte 0x82FC885A is set.
    port(0x824F_6258, |c, g, game| boot::init_three_children(c, g, game), Returns::Nothing),
    // `sub_824F62D8`: point the sink's speaker output at the first speaker's channel and mark the speakers attached.
    port(0x824F_62D8, |c, g, game| { let this = r(c, 3); sfx12::attach_speakers(c, g, game, this) }, Returns::Nothing),
    // `sub_824F6338`: the speaker tick (f1 dt): detach, build and attach, or route the root's speaker entries; then `sub_828DEE58`.
    port(0x824F_6338, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sfx12::tick_speakers(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824F6810`: detach the speakers: the sink's output back to the bus root's channel, the active voices stopped, both speakers released and freed, the outputs closed.
    port(0x824F_6810, |c, g, game| { let this = r(c, 3); sfx12::detach_speakers(c, g, game, this) }, Returns::Nothing),
    // `sub_824F6938`: CSTATEMGR_ObjectInstance factory: allocate by name or from the current heap, set the fields.
    port(0x824F_6938, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_object_instance(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F6A28`: sync the live emitters with the world's records, then advance them.
    port(0x824F_6A28, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::sync_emitters(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824F6E08` / `sub_824F8B50` / `sub_824F9A78`: tail calls into `sub_828DEED8`, `sub_828DF568` and (after setting `+0x60`) `sub_828DF518`.
    port(0x824F_6E08, |c, g, game| { let this = r(c, 3); objects::tick_listed(c, g, game, this) }, Returns::Nothing),
    // `sub_824F6E30`: CSTATEMGR_NISCharacter factory: allocate by name or from the current heap, set the fields.
    port(0x824F_6E30, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_nis_character(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F6F58`: CSTATEMGR_NISCharacter's deleting destructor.
    port(0x824F_6F58, |c, g, game| sfx28::delete_nis_character_state(c, g, game), Returns::D3),
    // `sub_824F6FE0(this)`: init virtual: five registry children (virtual 1 with 1), byte `+0x18` = 1.
    port(0x824F_6FE0, |c, g, game| boot::init_children(c, g, game, 5, 1, false, None), Returns::Nothing),
    // `sub_824F7040`: the list nodes on a change of the root's state.
    port(0x824F_7040, |c, g, game| { let (this, level) = (r(c, 3), c.f[1]); sounds::sync_list_nodes(c, g, game, this, level) }, Returns::Nothing),
    // `sub_824F7708`: pick a quiet or loud line among the live items and write its words out; returns its kind (0x27 for none).
    port(0x824F_7708, |c, g, game| { let (this, args) = (r(c, 3), [r(c, 4), r(c, 5), r(c, 6), r(c, 7)]); sfx13::pick_line(c, g, game, this, args) }, Returns::R3),
    // `sub_824F7AD8`: CSTATEMGR_SkaterSpeech factory: allocate by name or from the current heap, set the fields.
    port(0x824F_7AD8, |c, g, game| { let kind = c.r[3]; Ok(c.r[3] = sfx17::make_skater_speech(c, g, game, kind)?) }, Returns::D3),
    // `sub_824F7C18`: CSTATEMGR_SkaterSpeech's deleting destructor.
    port(0x824F_7C18, |c, g, game| sfx28::delete_skater_speech_state(c, g, game), Returns::D3),
    // `sub_824F7CA0(this)`: init virtual: `+0x1C`/`+0x20` -1, seven registry children (virtual 1 with 1), byte `+0x18` = 1.
    port(0x824F_7CA0, |c, g, game| boot::init_children(c, g, game, 7, 1, true, None), Returns::Nothing),
    // `sub_824F7D10`: keep or remake the per-player nodes.
    port(0x824F_7D10, |c, g, game| { let this = r(c, 3); sfx5::sync_player_nodes(c, g, game, this) }, Returns::Nothing),
    // `sub_824F8068`: follow the active player slot.
    port(0x824F_8068, |c, g, game| { let (this, count) = (r(c, 3), c.r[4]); sounds::update_active_slot(c, g, game, this, count) }, Returns::Nothing),
    // `sub_824F8160`: find an emitter node by id.
    port(0x824F_8160, |c, g, _| { let (this, id, timing, entry) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); Ok(c.r[3] = sounds::find_emitter_node(g, this, id, timing, entry)?) }, Returns::R3),
    // `sub_824F8248`: pick a quiet or loud crowd line (near or far by the owner's state) and write its words out; returns its kind (0x27 for none).
    port(0x824F_8248, |c, g, game| { let (this, args) = (r(c, 3), [r(c, 4), r(c, 5), r(c, 6), r(c, 7)]); sfx13::pick_crowd_line(c, g, game, this, args) }, Returns::R3),
    // `sub_824F86A0`: post through the emitter nearest the listener.
    port(0x824F_86A0, |c, g, game| sounds::post_to_nearest(c, g, game), Returns::Nothing),
    // `sub_824F8778`: event 0x2063 through the emitter `+0x90`.
    port(0x824F_8778, |c, g, game| { let (this, words, block) = (r(c, 3), r(c, 4), r(c, 5)); let target = g.u32(this.wrapping_add(0x90))?; sounds::post_2063(c, g, game, target, words, block, 0x824D_AC00) }, Returns::Nothing),
    // `sub_824F8808()`: a game-state object (`boot::STATE_824F8808`).
    port(0x824F_8808, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F8808), Returns::D3),
    // `sub_824F88A8(this, flags)`: the deleting destructor of the state `sub_824F8808` makes.
    port(0x824F_88A8, |c, g, game| sfx26::state_8808_delete(c, g, game), Returns::D3),
    // `sub_824F8910(this)`: that state's destructor (frees its block `+0x44`).
    port(0x824F_8910, |c, g, game| sfx26::state_8808_destroy(c, g, game), Returns::Nothing),
    // `sub_824F8990`: set a node's value and the clock, then notify.
    port(0x824F_8990, |c, g, game| nodes::set_44_and_clock(c, g, game), Returns::Nothing),
    // `sub_824F89C8()`: a game-state object (`boot::STATE_824F89C8`).
    port(0x824F_89C8, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F89C8), Returns::D3),
    // `sub_824F8A68(this, flags)`: the deleting destructor of the state `sub_824F89C8` makes.
    port(0x824F_8A68, |c, g, game| sfx26::state_89c8_delete(c, g, game), Returns::D3),
    // `sub_824F8AD0(this)`: that state's destructor (frees its block `+0x44`).
    port(0x824F_8AD0, |c, g, game| sfx26::state_89c8_destroy(c, g, game), Returns::Nothing),
    port(0x824F_8B50, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::advance_both(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824F8B58`: drop the block at `+0x44`.
    port(0x824F_8B58, |c, g, game| { let this = r(c, 3); Ok(c.r[3] = sounds::drop_held_block(c, g, game, this, 0x44)?) }, Returns::R3),
    // `sub_824F8BE0()`: a game-state object (`boot::STATE_824F8BE0`).
    port(0x824F_8BE0, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F8BE0), Returns::D3),
    // `sub_824F8CA0()`: a game-state object (`boot::STATE_824F8CA0`).
    port(0x824F_8CA0, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F8CA0), Returns::D3),
    // `sub_824F8D60()`: a game-state object (`boot::STATE_824F8D60`).
    port(0x824F_8D60, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F8D60), Returns::D3),
    // `sub_824F8E18`: a voice that is not near the listener takes virtual 0x1C, then its level.
    port(0x824F_8E18, |c, g, game| { let (this, level) = (r(c, 3), c.f[1]); sounds::update_voice_level(c, g, game, this, level) }, Returns::Nothing),
    // `sub_824F8ED0`: copy five words into a node, then notify.
    port(0x824F_8ED0, |c, g, game| nodes::copy_five(c, g, game), Returns::Nothing),
    // `sub_824F8EF8`: 1 when the position is within 30 of the listener.
    port(0x824F_8EF8, |c, g, _| Ok(c.r[3] = u64::from(sfx6::near_listener(g, r(c, 3))?)), Returns::R3),
    // `sub_824F8FA8()`: a game-state object (`boot::STATE_824F8FA8`).
    port(0x824F_8FA8, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F8FA8), Returns::D3),
    // `sub_824F9048(this, from)`: +0x40 = [from], tail to sub_828DF6F0.
    port(0x824F_9048, |c, g, game| sfx23::set_word_and_notify(c, g, game), Returns::Nothing),
    // `sub_824F9058(this)`: `sub_828DF770(this)`, then 1.
    port(0x824F_9058, |c, g, game| { let this = c.r[3]; call(c, g, game, 0x828D_F770, 0x60, &[this])?; Ok(c.r[3] = 1) }, Returns::R3),
    // `sub_824F90A0()`: a game-state object whose `+0x40` is built by `sub_824F2688`.
    port(0x824F_90A0, |c, g, game| boot::new_game_state_90a0(c, g, game), Returns::D3),
    // `sub_824F9158(this, value)`: the state `sub_824F90A0` makes takes 0x60 bytes of a value and reloads.
    port(0x824F_9158, |c, g, game| sfx26::state_90a0_assign(c, g, game), Returns::Nothing),
    // `sub_824F91B0(this)`: that state's attribute load.
    port(0x824F_91B0, |c, g, game| sfx26::state_90a0_load(c, g, game), Returns::Nothing),
    // `sub_824F9380()`: a game-state object (`boot::STATE_824F9380`).
    port(0x824F_9380, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9380), Returns::D3),
    // `sub_824F9420(this, flags)`: the deleting destructor of the state `sub_824F9380` makes.
    port(0x824F_9420, |c, g, game| sfx26::state_9380_delete(c, g, game), Returns::D3),
    // `sub_824F9488(this)`: that state's destructor (frees its block `+0x40`).
    port(0x824F_9488, |c, g, game| sfx26::state_9380_destroy(c, g, game), Returns::Nothing),
    // `sub_824F9508`: set a node's value, then notify.
    port(0x824F_9508, |c, g, game| nodes::set_40(c, g, game), Returns::Nothing),
    // `sub_824F9510`: drop the block at `+0x40`.
    port(0x824F_9510, |c, g, game| { let this = r(c, 3); Ok(c.r[3] = sounds::drop_held_block(c, g, game, this, 0x40)?) }, Returns::R3),
    // `sub_824F9598()`: a game-state object (`boot::STATE_824F9598`).
    port(0x824F_9598, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9598), Returns::D3),
    // `sub_824F9678()`: a game-state object (`boot::STATE_824F9678`).
    port(0x824F_9678, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9678), Returns::D3),
    // `sub_824F9718(this, from)`: +0x40 and +0x44 set, tail to sub_828DF6F0.
    port(0x824F_9718, |c, g, game| sfx23::set_words_and_notify(c, g, game), Returns::Nothing),
    // `sub_824F9738(this)`: the stop of the state `sub_824F9678` makes; returns 1.
    port(0x824F_9738, |c, g, game| sfx26::state_9678_stop(c, g, game), Returns::R3),
    // `sub_824F9790()`: a game-state object (`boot::STATE_824F9790`).
    port(0x824F_9790, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9790), Returns::D3),
    // `sub_824F9870(this, flags)`: the deleting destructor of the state `sub_824F9790` makes.
    port(0x824F_9870, |c, g, game| sfx26::state_9790_delete(c, g, game), Returns::D3),
    // `sub_824F98D8(this)`: that state's destructor (values cleared, collection released).
    port(0x824F_98D8, |c, g, game| sfx26::state_9790_destroy(c, g, game), Returns::Nothing),
    // `sub_824F9960(this, value)`: that state takes a 0x20-byte value and its collection.
    port(0x824F_9960, |c, g, game| sfx26::state_9790_assign(c, g, game), Returns::Nothing),
    // `sub_824F9A18(this)`: that state's stop; returns 1.
    port(0x824F_9A18, |c, g, game| sfx26::state_9790_stop(c, g, game), Returns::R3),
    port(0x824F_9A78, |c, g, game| { let this = r(c, 3); g.set_u8(this.wrapping_add(0x60), 1)?; objects::each_listed(c, g, game, this) }, Returns::Nothing),
    // `sub_824F9AA8()`: a game-state object (`boot::STATE_824F9AA8`).
    port(0x824F_9AA8, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9AA8), Returns::D3),
    // `sub_824F9B48(this, value)`: the state `sub_824F9AA8` makes takes a value (a vector and a doubleword).
    port(0x824F_9B48, |c, g, game| sfx26::state_9aa8_assign(c, g, game), Returns::Nothing),
    // `sub_824F9B98(this)`: that state's stop (three lanes of its vector zeroed); returns 1.
    port(0x824F_9B98, |c, g, game| sfx26::state_9aa8_stop(c, g, game), Returns::R3),
    // `sub_824F9C50()`: a game-state object (`boot::STATE_824F9C50`).
    port(0x824F_9C50, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9C50), Returns::D3),
    // `sub_824F9D38(this, flags)`: the deleting destructor of the state `sub_824F9598` makes.
    port(0x824F_9D38, |c, g, game| sfx26::state_9598_delete(c, g, game), Returns::D3),
    // `sub_824F9DA8(this, value)`: the state `sub_824F9C50` makes takes 0x38 bytes of a value.
    port(0x824F_9DA8, |c, g, game| sfx26::state_9c50_assign(c, g, game), Returns::Nothing),
    // `sub_824F9DF8(this)`: that state's stop; whether the base reset returned a nonzero byte.
    port(0x824F_9DF8, |c, g, game| sfx26::state_90a0_stop(c, g, game), Returns::R3),
    // `sub_824F9E48()`: a game-state object (`boot::STATE_824F9E48`).
    port(0x824F_9E48, |c, g, game| boot::new_game_state(c, g, game, &boot::STATE_824F9E48), Returns::D3),
    // `sub_824F9F50(this, flags)`: the deleting destructor of the state `sub_824F9E48` makes.
    port(0x824F_9F50, |c, g, game| sfx26::state_9e48_delete(c, g, game), Returns::D3),
    // `sub_824F9FC8`: a counted virtual, both lists advanced, a countdown run down.
    port(0x824F_9FC8, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::advance_counted(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_824FA060`: copy a record into a node, then notify.
    port(0x824F_A060, |c, g, game| nodes::copy_record(c, g, game), Returns::Nothing),
    // `sub_824FA0F8`: when `sub_828DF770(this)` agrees, reset `+0x40`/`+0x44` to -1 and the byte `+0x48`; 1 then, else 0.
    port(0x824F_A0F8, |c, g, game| { let this_raw = c.r[3]; let this = this_raw as u32; let ok = call(c, g, game, 0x828D_F770, 0x60, &[this_raw])? as u8 != 0; if ok { g.set_u32(this.wrapping_add(0x40), u32::MAX)?; g.set_u8(this.wrapping_add(0x48), 0)?; g.set_u32(this.wrapping_add(0x44), u32::MAX)?; } c.r[3] = u64::from(ok); Ok(()) }, Returns::D3),
    // `sub_824FA160`: the distance to the listener.
    port(0x824F_A160, |c, g, _| Ok(c.f[1] = sounds::listener_range(g, r(c, 1), r(c, 3))?), Returns::F1),
    // `sub_824FAB90`: construct the static at 0x830B7AE8 (the DMO system's flags; `+0x143` the replay flag).
    port(0x824F_AB90, |c, g, game| boot::dmo_flags(c, g, game), Returns::R3),
    // `sub_82528840`: `find` in a map keyed by an unsigned word.
    port(0x8252_8840, |c, g, _| sounds::map_find(g, r(c, 3), r(c, 4), r(c, 5), false), Returns::Nothing),
    // `sub_8252B6D0`: free a vector's heap storage (not when empty, null or its inline buffer `+0x10`).
    port(0x8252_B6D0, |c, g, game| { let vector = r(c, 3); let begin = g.u32(vector)?; let capacity = g.u32(vector.wrapping_add(8))?; if capacity.wrapping_sub(begin) as i32 <= 1 || begin == 0 || begin == g.u32(vector.wrapping_add(0x10))? { return Ok(()); } let allocator = call(c, g, game, 0x828A_AF88, 0x60, &[])?; let free = g.u32(g.u32(allocator as u32)?.wrapping_add(0xC))?; call(c, g, game, free, 0x60, &[allocator, u64::from(begin), 0])?; Ok(()) }, Returns::Nothing),
    // `sub_8252DDD0(this, key)`: bind an Attrib instance of class 0x1FFDC8E3ACA07C1F with the caller's key, the empty field when unset.
    port(0x8252_DDD0, |c, g, game| { let key = c.r[4]; sounds::attrib_instance(c, g, game, 0x1FFD_C8E3_ACA0_7C1F, key, true) }, Returns::Nothing),
    // `sub_8254D7C0(this, value)`: a zeroed 0x14-byte message holding `value` to `this`'s slot 7.
    port(0x8254_D7C0, |c, g, game| sfx26::send_value_message(c, g, game), Returns::Nothing),
    // `sub_82557348(vector, pos, value)`: insert an 8-byte value into an 8-byte-element vector (EASTL `DoInsertValue`).
    port(0x8255_7348, |c, g, game| sounds::insert_key(c, g, game), Returns::Nothing),
    // `sub_8255A480(this)`: byte `+0x18` = 1.
    port(0x8255_A480, |c, g, game| boot::mark_ready(c, g, game), Returns::D3),
    // `sub_8256EAA8(vector, n)`: resize an 8-byte-element vector (zeros appended).
    port(0x8256_EAA8, |c, g, game| sounds::resize_keys(c, g, game), Returns::Nothing),
    // `sub_8256FF98`: std::sort of a word range.
    port(0x8256_FF98, |c, g, _| sounds::sort_words(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_82570E00(vector, pos, n, value)`: insert `n` copies of an 8-byte value (EASTL `DoInsertValues`).
    port(0x8257_0E00, |c, g, game| sounds::insert_copies(c, g, game), Returns::Nothing),
    // `sub_8257D8C0(this, handle)`: the handle's target `+0x18` under the lock 0x830B7F90, or 0.
    port(0x8257_D8C0, |c, g, game| sfx24::handle_target(c, g, game), Returns::R3),
    // `sub_8257E930(table, handle, out)`: look a handle up in an 8-byte entry table; 1 with its value, or 0.
    port(0x8257_E930, |c, g, game| sfx24::lookup_handle(c, g, game), Returns::R3),
    // `sub_8258FC58(this, key)`: bind an Attrib instance of class 0xE34B3BACEEAF190B with the caller's key, the empty field when unset.
    port(0x8258_FC58, |c, g, game| { let key = c.r[4]; sounds::attrib_instance(c, g, game, 0xE34B_3BAC_EEAF_190B, key, true) }, Returns::Nothing),
    // `sub_825A2118(this)`: `this + 0x10`.
    port(0x825A_2118, |c, _, _| Ok(c.r[3] = c.r[3].wrapping_add(0x10)), Returns::R3),
    // `sub_825D6EC0(this)`: build the front end (vtables, state, and its named parts); this.
    port(0x825D_6EC0, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx18::build_front_end(c, g, game, this)?) }, Returns::D3),
    // `sub_825DFAF0`: GlobalFEPlaySound: plays a front-end sound collection through the sound root.
    port(0x825D_FAF0, |c, g, game| sfx22::global_fe_play_sound(c, g, game), Returns::Nothing),
    // `sub_825DFC18`: reset a record (five words -1, the list at +8 cleared, four bytes zeroed).
    port(0x825D_FC18, |c, g, game| { let this = c.r[3]; sfx15::reset_record(c, g, game, this) }, Returns::Nothing),
    // `sub_825E1730`: delete a vector's objects from the back, then clear `+0x14`/`+0x18`.
    port(0x825E_1730, |c, g, game| { let this = r(c, 3); if g.u32(this.wrapping_add(4))? != g.u32(this.wrapping_add(8))? { loop { let end = g.u32(this.wrapping_add(8))?; let object = g.u32(end.wrapping_sub(4))?; if object != 0 { let destroy = g.u32(g.u32(object)?)?; call(c, g, game, destroy, 0x70, &[u64::from(object), 1])?; } let end = g.u32(this.wrapping_add(8))?.wrapping_sub(4); g.set_u32(this.wrapping_add(8), end)?; if g.u32(this.wrapping_add(4))? == end { break; } } } g.set_u32(this.wrapping_add(0x14), 0)?; g.set_u32(this.wrapping_add(0x18), 0) }, Returns::Nothing),
    // `sub_825E17C0(this)`: construct the settings block (word vector, flags, board handle, packed settings).
    port(0x825E_17C0, |c, g, game| sounds::construct_settings_block(c, g, game), Returns::D3),
    // `sub_825E4660`: the title music piece in state 7.
    port(0x825E_4660, |c, g, game| sfx22::title_piece(c, g, game), Returns::R3),
    // `sub_825E46B0`: picks a title music piece.
    port(0x825E_46B0, |c, g, game| sfx22::pick_title_piece(c, g, game), Returns::R3),
    // `sub_825E6850`: construct two cell pools with empty lists.
    port(0x825E_6850, |c, g, _| { let this = c.r[3]; sounds::construct_two_pools(g, this as u32)?; Ok(c.r[3] = this) }, Returns::D3),
    // `sub_825E6940`: an empty cell pool.
    port(0x825E_6940, |c, g, _| sounds::init_cell_pool(g, r(c, 3)), Returns::Nothing),
    // `sub_825E7458(this, a, b)`: ask virtual 0x18 with a query block built in the frame; the word its result points at.
    port(0x825E_7458, |c, g, game| sounds::query_first_word(c, g, game), Returns::R3),
    // `sub_825E7578`: init through sub_82F38050 with a callback record built in the frame; returns this.
    port(0x825E_7578, |c, g, game| boot::init_from_callbacks(c, g, game), Returns::D3),
    // `sub_825E75F0(_, size)`: the lock-free queues' allocation: 0 for a zero size, else a tail call of the allocator at 0x83084440 (virtual 8) with the size, "LockFreeQueue" and 0.
    port(0x825E_75F0, |c, g, game| { let size = c.r[4]; if size as u32 == 0 { c.r[3] = 0; return Ok(()); } let allocator = g.u32(0x8308_4440)?; let function = g.u32(g.u32(allocator)?.wrapping_add(8))?; call(c, g, game, function, 0, &[u64::from(allocator), size, 0xFFFF_FFFF_8230_1E8C, 0]).map(drop) }, Returns::R3),
    // `sub_825E7628(_, block)`: free callback: tail call of virtual 3 of `[0x83084440]` with (block, 0).
    port(0x825E_7628, |c, g, game| sfx24::free_to_allocator_83084440(c, g, game), Returns::Nothing),
    // `sub_825E87E0()`: -1.
    port(0x825E_87E0, |c, _, _| { c.r[3] = u64::MAX; Ok(()) }, Returns::D3),
    // `sub_82632D00(arg, bound)`: the timed events' bound-call thunk: tail-call `[bound]` with (`[bound+8] + [bound+4]`, arg).
    port(0x8263_2D00, |c, g, game| boot::call_bound_member(c, g, game), Returns::Nothing),
    // `sub_8263AF40(this)`: drop ten counted references.
    port(0x8263_AF40, |c, g, game| sounds::drop_references(c, g, game), Returns::Nothing),
    // `sub_8263B0D0(this)`: the tag to ID_TAG_NONE and the ten counted references dropped.
    port(0x8263_B0D0, |c, g, game| { let this = c.r[3]; sfx18::reset_references(c, g, game, this) }, Returns::Nothing),
    // `sub_8263F020`: construct: three 4000-byte tables cleared (`+4..+0x2EE4`), vtable 0x82305250, and the tail words.
    port(0x8263_F020, |c, g, _| { let this = r(c, 3); g.fill(this.wrapping_add(4), 0, 0x2EE0)?; g.set_u32(this, 0x8230_5250)?; for (offset, word) in [(0x2EE4, 0x8302_F1A8), (0x2EE8, 6), (0x2EEC, 8), (0x2EF0, 9), (0x2EF4, 0xC), (0x2EF8, 0xA), (0x2EFC, 0xB)] { g.set_u32(this.wrapping_add(offset), word)?; } Ok(()) }, Returns::Nothing),
    // `sub_8263F6B0`: construct the node pool (vtables, self-linked head, 0x9C-byte nodes chained) and register it; this.
    port(0x8263_F6B0, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx16::construct_node_pool(c, g, game, this)?) }, Returns::D3),
    // `sub_826406B0`: construct the texture cache.
    port(0x8264_06B0, |c, g, _| { let this = c.r[3]; sounds::construct_texture_cache(g, this as u32)?; Ok(c.r[3] = this) }, Returns::D3),
    // `sub_82652A40`: construct the timer pair (two events scheduled under the scheduler lock and bound); this.
    port(0x8265_2A40, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx16::construct_timers(c, g, game, this)?) }, Returns::D3),
    // `sub_82653078(this)`: timer callback: state 3, or state 4 and post message 0x577F33D8 to the scheduler queue.
    port(0x8265_3078, |c, g, game| sfx24::timer_fired(c, g, game), Returns::Nothing),
    // `sub_82657938`: `find` in a map keyed by a signed word.
    port(0x8265_7938, |c, g, _| sounds::map_find(g, r(c, 3), r(c, 4), r(c, 5), true), Returns::Nothing),
    // `sub_82658520`: append a byte range to a string.
    port(0x8265_8520, |c, g, game| sounds::append_range(c, g, game), Returns::D3),
    // `sub_82672178`: inside the critical section at `+8`, the current slot (`+0x40 + 0xE0·[+0xE64]`) unless `+0xF50` is set or `+0xE40` clear, then `+0xE70`.
    port(0x8267_2178, |c, g, game| { let this_raw = c.r[3]; let this = this_raw as u32; let lock = this_raw.wrapping_add(8); call(c, g, game, 0x82F9_CB44, 0x70, &[lock])?; let result = if g.u8(this.wrapping_add(0xF50))? == 0 && g.u32(this.wrapping_add(0xE40))? != 0 { let index = u64::from(g.u32(this.wrapping_add(0xE64))?); this_raw.wrapping_add(index.wrapping_mul(0xE0)).wrapping_add(0x40) } else { this_raw.wrapping_add(0xE70) }; call(c, g, game, 0x82F9_CB54, 0x70, &[lock])?; c.r[3] = result; Ok(()) }, Returns::D3),
    // `sub_8267F950`: under the lock at +0x10, pass [this+4] through the frame to the tracked copy (pool entry 6); leave.
    port(0x8267_F950, |c, g, game| { let (this, target) = (c.r[3], c.r[4]); sfx17::locked_tracked_copy(c, g, game, this, target) }, Returns::Nothing),
    // `sub_8268DC88`: construct the 300-slot pool.
    port(0x8268_DC88, |c, g, game| sounds::construct_slot_pool(c, g, game), Returns::D3),
    // `sub_8268DE88`: fill the 300-slot pool from its template.
    port(0x8268_DE88, |c, g, game| sounds::fill_slot_pool(c, g, game), Returns::Nothing),
    // `sub_8268E038`: `vector<u32>::insert`.
    port(0x8268_E038, |c, g, game| sounds::insert_word(c, g, game), Returns::Nothing),
    // `sub_8268E9A8(this, key)`: bind an Attrib instance of class 0x7F086875D621C88C with the caller's key, the empty field when unset.
    port(0x8268_E9A8, |c, g, game| { let key = c.r[4]; sounds::attrib_instance(c, g, game, 0x7F08_6875_D621_C88C, key, true) }, Returns::Nothing),
    // `sub_82699AF0(vector, pos, value)`: insert a word into an EASTL word vector, growing it when full.
    port(0x8269_9AF0, |c, g, game| sounds::vector_insert_word(c, g, game), Returns::Nothing),
    // `sub_8269A878` / `sub_82E1F0A8`: tail calls to virtual 0x20 / 0x1C.
    port(0x8269_A878, |c, g, game| objects::tail_virtual(c, g, game, 0x20), Returns::D3),
    // `sub_826AF700(this, flags)`: the deleting destructor of the object with vtable 0x8230C738.
    port(0x826A_F700, |c, g, game| sfx26::object_c738_delete(c, g, game), Returns::D3),
    // `sub_826C4688`: `find` in a hash table keyed by a word.
    port(0x826C_4688, |c, g, _| sounds::hash_find(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_826D5500`: create the audio singletons (speech system, asset manager, audio system).
    port(0x826D_5500, |c, g, game| boot::create_audio_singletons(c, g, game), Returns::D3),
    // `sub_826DCDB0()`: the event manager singleton, made on first use.
    port(0x826D_CDB0, |c, g, game| sounds::event_manager(c, g, game), Returns::D3),
    // `sub_826E1528(this)`: `[this]` freed unless null or the inline buffer `+0x10`.
    port(0x826E_1528, |c, g, game| sfx26::free_unless_inline(c, g, game), Returns::Nothing),
    // `sub_8271E710`: assign a C string to a string (cleared, then `sub_82658520` appends it).
    port(0x8271_E710, |c, g, game| { let (this_raw, text) = (c.r[3], c.r[4]); let this = this_raw as u32; let begin = g.u32(this)?; if begin != text as u32 { if begin != g.u32(this.wrapping_add(4))? { g.set_u8(begin, 0)?; let begin = g.u32(this)?; g.set_u32(this.wrapping_add(4), begin)?; } let mut at = text as u32; while g.u8(at)? != 0 { at = at.wrapping_add(1); } let length = u64::from(at.wrapping_sub(text as u32)); call(c, g, game, 0x8265_8520, 0x60, &[this_raw, text, length.wrapping_add(text)])?; } Ok(c.r[3] = this_raw) }, Returns::D3),
    // `sub_8272C1A0(this, item, flags)`: list an item with the registry's lists chosen by the flag bits.
    port(0x8272_C1A0, |c, g, game| sounds::register_by_flags(c, g, game), Returns::Nothing),
    // `sub_8274C820(this, value)`: push a word onto the vector at `+4`, homing the value in the caller's frame.
    port(0x8274_C820, |c, g, game| sounds::push_back_word(c, g, game), Returns::Nothing),
    port(0x8274_CA90, |c, _, _| Ok(c.r[3] = 0), Returns::R3),
    // `sub_827519A8(flag)`: byte 0x81 at `flag`; a new 0x34-byte object (vtable 0x82319200, three items {0x82310034, 0, 0x81, 0x20 plus the low bits}) from `[0x8308436C]` (else `[0x83084364]`), or 0.
    port(0x8275_19A8, |c, g, game| { g.set_u8(r(c, 3), 0x81)?; let mut heap = g.u32(0x8308_436C)?; if heap == 0 { heap = g.u32(0x8308_4364)?; } let function = g.u32(g.u32(heap)?.wrapping_add(8))?; let object = call(c, g, game, function, 0x60, &[u64::from(heap), 0x34, 0, 0])? as u32; if object == 0 { c.r[3] = 0; return Ok(()); } g.set_u32(object.wrapping_add(4), 0)?; g.set_u32(object, 0x8231_9200)?; for k in 0..3u32 { let item = object.wrapping_add(8 + 0xC * k); let flags = g.u8(item.wrapping_add(9))?; g.set_u32(item.wrapping_add(4), 0)?; g.set_u8(item.wrapping_add(8), 0x81)?; g.set_u32(item, 0x8231_0034)?; g.set_u8(item.wrapping_add(9), 0x20 | (flags & 0x1F))?; } g.set_u32(object.wrapping_add(0x2C), 0)?; g.set_u32(object.wrapping_add(0x30), 0) }, Returns::D3),
    // `sub_82759170(allocator, block, size)`: realloc through the allocator's virtuals.
    port(0x8275_9170, |c, g, game| sounds::reallocate(c, g, game), Returns::D3),
    // `sub_8275D1C0(string, block)`: free an EASTL string buffer to the current heap (not null, not its `+0x10`).
    port(0x8275_D1C0, |c, g, game| sfx24::free_string_buffer(c, g, game), Returns::Nothing),
    // `sub_82762EA8(this)`: bind an Attrib instance of class 0x04293D0F2ADCFBB4 with key 0xD7EDBD362D7D2152, the empty field when unset.
    port(0x8276_2EA8, |c, g, game| sounds::attrib_instance(c, g, game, 0x0429_3D0F_2ADC_FBB4, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8277F2D0(this, key)`: bind an Attrib instance of class 0xBABB3EC110849E08 with the caller's key, the empty field when unset.
    port(0x8277_F2D0, |c, g, game| { let key = c.r[4]; sounds::attrib_instance(c, g, game, 0xBABB_3EC1_1084_9E08, key, true) }, Returns::Nothing),
    // `sub_8279C948(this)`: bind an Attrib instance of class 0xC26949FCB638A2CA with key 0xD7EDBD362D7D2152.
    port(0x8279_C948, |c, g, game| sounds::attrib_instance(c, g, game, 0xC269_49FC_B638_A2CA, 0xD7ED_BD36_2D7D_2152, false), Returns::Nothing),
    // `sub_8279E180`: the owner's virtual 0x10, and again through what it answers.
    port(0x8279_E180, |c, g, game| { let this = r(c, 3); objects::owner_twice(c, g, game, this) }, Returns::D3),
    // `sub_827A0C70`: the first flagged matrix copy of a source, else `sub_82672178`'s; returns `out`.
    port(0x827A_0C70, |c, g, game| { let (out, source) = (c.r[3], r(c, 4)); c.r[3] = sounds::pick_matrix(c, g, game, out, source)?; Ok(()) }, Returns::R3),
    port(0x827A_0F58, |c, g, game| Ok(c.r[3] = u64::from(leaves::tier(g, game, r(c, 3).wrapping_add(0x10), 0x1578_F5AD_78C9_A844, 0x63B9_250B_E57D_A556, c.f[1])?)), Returns::R3),
    // `sub_827A1B78`: build the per-frame sound record.
    port(0x827A_1B78, |c, g, game| { let (this, object, record, flag) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6)); sfx4::build_record(c, g, game, this, object, record, flag) }, Returns::Nothing),
    // `sub_8281DD70` / `sub_8274CA90`: `li r3,1` and `li r3,0`.
    port(0x8281_DD70, |c, _, _| Ok(c.r[3] = 1), Returns::R3),
    // `sub_82827CD0`: store `r4` at `+0x1C`.
    port(0x8282_7CD0, |c, g, _| g.set_u32(r(c, 3).wrapping_add(0x1C), r(c, 4)), Returns::Nothing),
    // `sub_82827CD8`: set the word at `+0x20`.
    port(0x8282_7CD8, |c, g, _| g.set_u32(r(c, 3).wrapping_add(0x20), r(c, 4)), Returns::Nothing),
    // `sub_82827D10`: `this + 0x30`.
    port(0x8282_7D10, |c, _, _| Ok(c.r[3] = c.r[3].wrapping_add(0x30)), Returns::D3),
    // `sub_8288F890`: construct a hash table with inline storage.
    port(0x8288_F890, |c, g, game| sounds::construct_inline_table(c, g, game), Returns::D3),
    // `sub_828903A0`: construct a hash table.
    port(0x8289_03A0, |c, g, game| sounds::construct_hash_table(c, g, game, false), Returns::D3),
    // `sub_8289CFC0(size, align)`: an Attrib cache block of any size: count it, 0 for none, else the cache allocator.
    port(0x8289_CFC0, |c, g, game| { let (size, align) = (c.r[3], c.r[4]); sounds::attrib_cache_block(c, g, game, size, align, true) }, Returns::R3),
    // `sub_8289D018(this)`: bind an Attrib instance of class 0xFDF618600D396C3B with the default key, the empty field when unset.
    port(0x8289_D018, |c, g, game| sounds::attrib_instance(c, g, game, 0xFDF6_1860_0D39_6C3B, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D090(this)`: bind an Attrib instance of class 0x28ABB872CB8CB9ED with the default key, the empty field when unset.
    port(0x8289_D090, |c, g, game| sounds::attrib_instance(c, g, game, 0x28AB_B872_CB8C_B9ED, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D108(this)`: bind an Attrib instance of class 0x74BC9C93AFFE6AAC with the default key, the empty field when unset.
    port(0x8289_D108, |c, g, game| sounds::attrib_instance(c, g, game, 0x74BC_9C93_AFFE_6AAC, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D180(this)`: bind an Attrib instance of class 0x7CE1B6B581709C6F with the default key, the empty field when unset.
    port(0x8289_D180, |c, g, game| sounds::attrib_instance(c, g, game, 0x7CE1_B6B5_8170_9C6F, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D1F8(this)`: bind an Attrib instance of class 0x9F862C2EAA016CE5 with the default key, the empty field when unset.
    port(0x8289_D1F8, |c, g, game| sounds::attrib_instance(c, g, game, 0x9F86_2C2E_AA01_6CE5, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D270(this)`: bind an Attrib instance of class 0xEB844CFDBF928EFD with the default key, the empty field when unset.
    port(0x8289_D270, |c, g, game| sounds::attrib_instance(c, g, game, 0xEB84_4CFD_BF92_8EFD, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D2E8(this, key)`: bind an Attrib instance of class 0x527C93F55CFC663D with the caller's key, the empty field when unset.
    port(0x8289_D2E8, |c, g, game| { let key = c.r[4]; sounds::attrib_instance(c, g, game, 0x527C_93F5_5CFC_663D, key, true) }, Returns::Nothing),
    // `sub_8289D350(this)`: bind an Attrib instance of class 0x032CD3DE521B4ECD with the default key.
    port(0x8289_D350, |c, g, game| sounds::attrib_instance(c, g, game, 0x032C_D3DE_521B_4ECD, 0xD7ED_BD36_2D7D_2152, false), Returns::Nothing),
    // `sub_8289D3B0(this)`: bind an Attrib instance of class 0x0F38084037CB9175 with the default key, the empty field when unset.
    port(0x8289_D3B0, |c, g, game| sounds::attrib_instance(c, g, game, 0x0F38_0840_37CB_9175, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D428(this)`: bind an Attrib instance of class 0x349215E2E817703C with the default key, the empty field when unset.
    port(0x8289_D428, |c, g, game| sounds::attrib_instance(c, g, game, 0x3492_15E2_E817_703C, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D4A0()`: one 0x10-byte Attrib cache block: count it, then the cache allocator.
    port(0x8289_D4A0, |c, g, game| sounds::attrib_cache_block(c, g, game, 0x10, 0, false), Returns::R3),
    // `sub_8289D4E8(this, key)`: bind an Attrib instance of class 0x90C3DECF0105631E with the caller's key, the empty field when unset.
    port(0x8289_D4E8, |c, g, game| { let key = c.r[4]; sounds::attrib_instance(c, g, game, 0x90C3_DECF_0105_631E, key, true) }, Returns::Nothing),
    // `sub_8289D550(this)`: bind an Attrib instance of class 0x07D39B41AACEE50F with the default key, the empty field when unset.
    port(0x8289_D550, |c, g, game| sounds::attrib_instance(c, g, game, 0x07D3_9B41_AACE_E50F, 0xD7ED_BD36_2D7D_2152, true), Returns::Nothing),
    // `sub_8289D5C8(this)`: construct the game's Attrib instance cache, 103 slots of bound 0x10-byte blocks.
    port(0x8289_D5C8, |c, g, game| sounds::build_attrib_cache(c, g, game), Returns::D3),
    // `sub_828A4680(first, last)`: sort 8-byte keys ascending.
    port(0x828A_4680, |c, g, _| sounds::sort_keys(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_828A47D8`: the introsort loop over doublewords (median of three, unguarded partition, heap sort when out of depth).
    port(0x828A_47D8, |c, g, game| boot::introsort_u64(c, g, game), Returns::D3),
    // `sub_828A4900(first, middle, last)`: std::partial_sort over u64 keys.
    port(0x828A_4900, |c, g, game| sfx24::partial_sort(c, g, game), Returns::Nothing),
    // `sub_828A4A08(base, top, len, hole, value_at)`: std::__adjust_heap over u64 keys.
    port(0x828A_4A08, |c, g, game| sfx24::adjust_heap(c, g, game), Returns::Nothing),
    // `sub_828AAA00()`: the heap registry, made on first use.
    port(0x828A_AA00, |c, g, game| { Ok(c.r[3] = sfx20::heap_registry(c, g, game)?) }, Returns::D3),
    // `sub_828AAA98(registry)`: number the 77 named heaps by their name hashes.
    port(0x828A_AA98, |c, g, game| { let registry = c.r[3]; sfx20::number_heaps(c, g, game, registry) }, Returns::Nothing),
    // `sub_828AAB60()`: the next of the 25 heap descriptions, 0 past the last.
    port(0x828A_AB60, |c, g, game| { Ok(c.r[3] = sfx20::next_heap_spec(c, g, game)?) }, Returns::D3),
    // `sub_828AABC8()`: the next of the 77 named heaps, 0 past the last.
    port(0x828A_ABC8, |c, g, game| { Ok(c.r[3] = sfx20::next_named_heap(c, g, game)?) }, Returns::D3),
    // `sub_828AAC28`: allocate from a numbered heap with flag 0x01000000.
    port(0x828A_AC28, |c, g, game| heaps::alloc_in(c, g, game, 0x0100_0000), Returns::D3),
    // `sub_828AAD30(size, heap, name, flags, align)`: allocate from a heap of the board singleton.
    port(0x828A_AD30, |c, g, game| sounds::board_alloc(c, g, game), Returns::R3),
    // `sub_828AAE90`: allocate from a numbered heap.
    port(0x828A_AE90, |c, g, game| heaps::alloc_in(c, g, game, 0), Returns::D3),
    // `sub_828AAF88`: the current context's heap.
    port(0x828A_AF88, |c, g, game| heaps::current(c, g, game), Returns::D3),
    // `sub_828AAFE8(this)`: construct the registry's fixed hash map and node pool; this.
    port(0x828A_AFE8, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx20::construct_registry_map(c, g, game, this)?) }, Returns::D3),
    // `sub_828AB0E8()`: make the audio board singleton stand-alone; r3 keeps its thread handle.
    port(0x828A_B0E8, |c, g, game| sounds::make_board(c, g, game), Returns::R3),
    // `sub_828AB158`: construct a hash table with a large cell pool.
    port(0x828A_B158, |c, g, game| sounds::construct_hash_table(c, g, game, true), Returns::D3),
    // `sub_828AB300(out, table, pair)`: insert a key/value pair unless the key is there; out.
    port(0x828A_B300, |c, g, game| { let (out, table, pair) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx20::insert_pair(c, g, game, out, table, pair)?) }, Returns::D3),
    // `sub_828AB430`: rehash the table into `count` buckets, the old array back to the pool.
    port(0x828A_B430, |c, g, game| { let (this, count) = (c.r[3], r(c, 4)); sfx15::rehash(c, g, game, this, count) }, Returns::Nothing),
    // `sub_828D92A0(path)`: the name hash of `path` with '/' as '\\' (r3 is the hash's, or 0).
    port(0x828D_92A0, |c, g, game| { let path = c.r[3]; Ok(c.r[3] = sfx20::path_hash(c, g, game, path)?) }, Returns::Nothing),
    // `sub_828D9F38(this, keys)`: write the keys of this's Attrib collection into a vector.
    port(0x828D_9F38, |c, g, game| sounds::collect_collection_keys(c, g, game), Returns::Nothing),
    // `sub_828D9FC0`: the Attrib collection keys that pass sub_828DA3E0, appended to a vector.
    port(0x828D_9FC0, |c, g, game| boot::filter_collection_keys(c, g, game), Returns::D3),
    // `sub_828DA0D8(this, out)`: the class's keys that are nobody's parent, sorted.
    port(0x828D_A0D8, |c, g, game| sounds::leaf_keys(c, g, game), Returns::Nothing),
    // `sub_828DA2C8(this, arg, out)`: the keys of `this` that pass the class check, into `out`.
    port(0x828D_A2C8, |c, g, game| sounds::collect_keys(c, g, game), Returns::Nothing),
    // `sub_828DA3E0(class, key, ancestor)`: whether `ancestor` is up the parent chain of `key`.
    port(0x828D_A3E0, |c, g, game| sounds::has_ancestor(c, g, game), Returns::D3),
    // `sub_828DBC40`: wait until the done byte is set, switching the vtable around the wait.
    port(0x828D_BC40, |c, g, game| boot::wait_until_done(c, g, game), Returns::D3),
    // `sub_828DBD98(this)`: construct the async manager (lists, records, 40 tAsyncInfo blocks); this.
    port(0x828D_BD98, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx19::construct_async_manager(c, g, game, this)?) }, Returns::D3),
    // `sub_828DC0A8`: the bank loader tick (released, loader step, slot flags, then `sub_828DD108`).
    port(0x828D_C0A8, |c, g, game| { let this = r(c, 3); sounds::tick_bank_slots(c, g, game, this) }, Returns::Nothing),
    // `sub_828DC158`: find or load (read, name, place) a bank record by group and index; returns its data.
    port(0x828D_C158, |c, g, game| boot::load_bank(c, g, game), Returns::D3),
    // `sub_828DC290`: queue a bank load into a slot record.
    port(0x828D_C290, |c, g, game| { let (this, name, group, index, kind, place) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7), r(c, 8)); banks::queue_load(c, g, game, this, name, group, index, kind, place) }, Returns::Nothing),
    // `sub_828DC380`: queue a bank load whose data is given.
    port(0x828D_C380, |c, g, game| { let (this, name, data, stride, group, index) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7), r(c, 8)); let request = banks::queue_given(c, g, game, this, name, data, stride, group, index)?; Ok(c.r[3] = u64::from(request)) }, Returns::R3),
    // `sub_828DC3F8`: one step of the bank loader.
    port(0x828D_C3F8, |c, g, game| { let this = r(c, 3); banks::step_loader(c, g, game, this) }, Returns::Nothing),
    // `sub_828DC660`: install or mount a loaded bank.
    port(0x828D_C660, |c, g, game| { let (this, bank, slot) = (r(c, 3), r(c, 4), r(c, 5)); objects::place_bank(c, g, game, this, bank, slot) }, Returns::Nothing),
    // `sub_828DC760`: one user of a bank slot record is gone.
    port(0x828D_C760, |c, g, game| { let (this, group, index, now) = (r(c, 3), r(c, 4), r(c, 5), c.r[6]); banks::release_slot(c, g, game, this, group, index, now) }, Returns::Nothing),
    // `sub_828DC8A0`: drain the bank loader's release list.
    port(0x828D_C8A0, |c, g, game| { let this = r(c, 3); banks::drain_released(c, g, game, this) }, Returns::Nothing),
    // `sub_828DCA10` / `sub_828DCB88`: claim a named-entry slot; find an entry in one.
    port(0x828D_CA10, |c, g, _| Ok(c.r[3] = u64::from(leaves::claim_slot(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7))?)), Returns::R3),
    // `sub_828DCB18(this, size, count, heap)`: allocate and set up a SwapBank of 32-byte-rounded blocks.
    port(0x828D_CB18, |c, g, game| sounds::make_swap_bank(c, g, game), Returns::Nothing),
    port(0x828D_CB88, |c, g, _| Ok(c.r[3] = leaves::find_entry(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6))?), Returns::D3),
    // `sub_828DCCF8`: a given bank for an upper slot, reused under the same name.
    port(0x828D_CCF8, |c, g, game| { let (this, name, group, index, kind) = (r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7)); banks::load_upper(c, g, game, this, name, group, index, kind) }, Returns::R3),
    // `sub_828DCE68`: release an upper slot and clear its flag once idle.
    port(0x828D_CE68, |c, g, game| { let (this, group, index) = (r(c, 3), r(c, 4), r(c, 5)); banks::release_upper(c, g, game, this, group, index) }, Returns::Nothing),
    // `sub_828DCEE0`: release a group's flagged upper slots.
    port(0x828D_CEE0, |c, g, game| { let (this, group) = (r(c, 3), c.r[4]); sfx6::release_uppers(c, g, game, this, group) }, Returns::Nothing),
    // `sub_828DCF80(this, index)`: queue `index`, or reset its record.
    port(0x828D_CF80, |c, g, game| sounds::queue_or_reset(c, g, game), Returns::Nothing),
    // `sub_828DD088`: 0 when one of a list's records is in state 3.
    port(0x828D_D088, |c, g, _| Ok(c.r[3] = sounds::no_record_in_state_three(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_828DD108`: drop the finished entries of the pending list.
    port(0x828D_D108, |c, g, game| { let this = r(c, 3); sounds::drop_finished(c, g, game, this) }, Returns::Nothing),
    // `sub_828DD240`: erase a list node through its iterator.
    port(0x828D_D240, |c, g, game| { let (out, list, it) = (c.r[3], r(c, 4), r(c, 5)); objects::list_erase(c, g, game, out, list, it) }, Returns::D3),
    // `sub_828DD2D0`: erase a node from a list and free it.
    port(0x828D_D2D0, |c, g, game| { let (list, node) = (r(c, 3), r(c, 4)); objects::erase_node(c, g, game, list, node, 0x60) }, Returns::Nothing),
    // `sub_828DE130` / `sub_828DE218` / `sub_828DE300` / `sub_828DE3E8`: set one of four parameters and post it on change.
    port(0x828D_E130, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); objects::set_param(c, g, game, this, x, 0x98, 4) }, Returns::Nothing),
    port(0x828D_E218, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); objects::set_param(c, g, game, this, x, 0x9C, 8) }, Returns::Nothing),
    port(0x828D_E300, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); objects::set_param(c, g, game, this, x, 0xA0, 0xC) }, Returns::Nothing),
    port(0x828D_E3E8, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); objects::set_param(c, g, game, this, x, 0xA4, 0x10) }, Returns::Nothing),
    // `sub_828DE848`: the plain init virtual: the id at +0xC.
    port(0x828D_E848, |c, g, _| { let (this, id) = (r(c, 3), r(c, 4)); sfx17::init_id(g, this, id) }, Returns::Nothing),
    // `sub_828DE850`: push a pointer onto the registry vector at 0x830BBDF0.
    port(0x828D_E850, |c, g, game| boot::push_registry_f0(c, g, game), Returns::D3),
    // `sub_828DE8C0`: push a pointer onto the registry vector at 0x830BBE20.
    port(0x828D_E8C0, |c, g, game| boot::push_registry_20(c, g, game), Returns::D3),
    // `sub_828DE928`: push a pointer onto the registry vector at 0x830BBE10.
    port(0x828D_E928, |c, g, game| boot::push_registry_10(c, g, game), Returns::D3),
    // `sub_828DE998`: push a pointer onto the registry vector at 0x830BBE00.
    port(0x828D_E998, |c, g, game| boot::push_registry_00(c, g, game), Returns::D3),
    // `sub_828DEA00(owner, count, k)`: the registry's child `k` for the owner's type, its id stamped at `+0x18`.
    port(0x828D_EA00, |c, g, game| boot::registry_child(c, g, game, 0x830B_BE10), Returns::D3),
    // `sub_828DEB10(owner, count, k)`: `sub_828DEA00` over the registry 0x830BBDF0.
    port(0x828D_EB10, |c, g, game| boot::registry_child(c, g, game, 0x830B_BDF0), Returns::D3),
    // `sub_828DEC20`: make the registry child for this type through its factory and append it to the list.
    port(0x828D_EC20, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx17::add_child(c, g, game, this)?) }, Returns::D3),
    // `sub_828DED90(id)`: make the registered object of a type through its factory, then its virtual 1.
    port(0x828D_ED90, |c, g, game| sounds::make_registered(c, g, game), Returns::D3),
    // `sub_828DEE58` / `sub_828DF568`: advance a clock and pass the step down a list (two lists).
    port(0x828D_EE58, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::advance_listed(c, g, game, this, dt) }, Returns::Nothing),
    port(0x828D_EED8, |c, g, game| { let this = r(c, 3); objects::tick_listed(c, g, game, this) }, Returns::Nothing),
    // `sub_828DEF38(this)`: the traffic car's children stopped and deleted.
    port(0x828D_EF38, |c, g, game| sfx26::traffic_release_children(c, g, game), Returns::Nothing),
    // `sub_828DEFD0(this, owner)`: an SFXCTL owner setter: `+0x10` = owner.
    port(0x828D_EFD0, |c, g, _| boot::set_owner(c, g, &[0x10], None), Returns::D3),
    // `sub_828DF098(this, mask)`: a registry child per set bit of the mask, counted and listed; then `sub_828DF168`.
    port(0x828D_F098, |c, g, game| boot::make_children_by_mask(c, g, game), Returns::Nothing),
    // `sub_828DF168(this)`: resolve every listed child's values (`sub_828DF3E0`), then `sub_828DF2C8`.
    port(0x828D_F168, |c, g, game| boot::resolve_children(c, g, game), Returns::Nothing),
    // `sub_828DF2C8(this)`: re-link the children by the key in bits 4..10 of their `+0x18`, lowest first.
    port(0x828D_F2C8, |c, g, game| boot::sort_children(c, g, game), Returns::Nothing),
    // `sub_828DF3E0(this, id)`: the listed child for an id, else a new one (`sub_828DEB10`) appended and counted; 0 for -1.
    port(0x828D_F3E0, |c, g, game| boot::child_for_id(c, g, game), Returns::D3),
    // `sub_828DF4C8`: virtual 0x18 of each object on the list at `+0x24`.
    port(0x828D_F4C8, |c, g, game| { let this = r(c, 3); objects::each_listed_18(c, g, game, this) }, Returns::Nothing),
    // `sub_828DF518` / `sub_828DEED8`: a virtual on each object of a list.
    port(0x828D_F518, |c, g, game| { let this = r(c, 3); objects::each_listed(c, g, game, this) }, Returns::Nothing),
    port(0x828D_F568, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::advance_both(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_828DF648(this)`: the state base class's destructor (children deleted, lists cleared).
    port(0x828D_F648, |c, g, game| sfx26::state_destroy(c, g, game), Returns::Nothing),
    // `sub_828DF6F0`: set a node's value and notify its listeners.
    port(0x828D_F6F0, |c, g, game| { let (this, value) = (c.r[3], c.r[4]); nodes::set_and_notify(c, g, game, this, value) }, Returns::Nothing),
    // `sub_828DF770`: reset the layer lists.
    port(0x828D_F770, |c, g, game| { let this = r(c, 3); Ok(c.r[3] = sounds::reset_layers(c, g, game, this)?) }, Returns::R3),
    // `sub_828DF858`: insert a pointer into the registry vector at 0x830BBE20.
    port(0x828D_F858, |c, g, game| boot::insert_registry_pointer_20(c, g, game), Returns::D3),
    // `sub_828DF9C0`: insert a pointer into the registry vector at 0x830BBE00.
    port(0x828D_F9C0, |c, g, game| boot::insert_registry_pointer_00(c, g, game), Returns::D3),
    // `sub_828E2730`: allocate from the sound interface's heap.
    port(0x828E_2730, |c, g, game| { let size = c.r[3]; csis::alloc(c, g, game, size) }, Returns::D3),
    // `sub_828E27B0`: free to the sound interface's heap.
    port(0x828E_27B0, |c, g, game| { let block = c.r[3]; csis::free(c, g, game, block) }, Returns::D3),
    // `sub_828E2AF0`: the post, under the sound interface's mutex.
    port(0x828E_2AF0, |c, g, game| { let (slot, payload, node) = (c.r[3], c.r[4], c.r[5]); csis::locked_post(c, g, game, slot, payload, node) }, Returns::D3),
    port(0x828E_2D78, |c, g, _| Ok(c.r[3] = crate::voices::unlink_checked_gen8(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_828E2E08` / `sub_828E2EA0`: unlink a node, past the cursor at `+0xC` / `+8`.
    port(0x828E_2E08, |c, g, game| { let (this, node) = (r(c, 3), r(c, 4)); objects::unlink(c, g, game, this, node, 0xC) }, Returns::D3),
    port(0x828E_2EA0, |c, g, game| { let (this, node) = (r(c, 3), r(c, 4)); objects::unlink(c, g, game, this, node, 8) }, Returns::D3),
    // `sub_828E30B8` / `sub_828E2D78`: unlink a voice handle, checking its generation.
    port(0x828E_30B8, |c, g, _| Ok(c.r[3] = crate::voices::unlink_checked(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_828E3148`: find a registered entry (12-byte entries) by group, kind and name.
    port(0x828E_3148, |c, g, _| boot::find_registered_narrow(c, g), Returns::D3),
    // `sub_828E3250`: find a registered entry by group, id and name.
    port(0x828E_3250, |c, g, _| Ok(c.r[3] = csis::find_entry(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_828E3358`: find a registered entry (16-byte entries) by group, kind and name.
    port(0x828E_3358, |c, g, _| boot::find_registered_wide(c, g), Returns::D3),
    // `sub_828E9B10`: construct the emitter base (lists, volume tree, pool); returns this.
    port(0x828E_9B10, |c, g, game| boot::construct_emitter_base(c, g, game), Returns::D3),
    // `sub_828E9D00(this)`: the destructor of the event owner with vtable 0x82316568.
    port(0x828E_9D00, |c, g, game| sfx26::event_owner_destroy(c, g, game), Returns::Nothing),
    // `sub_828E9D70(this, bounds)`: default an empty bounding box (-1..1, grown by the scale), hand it to the shape `[+0x48]`.
    port(0x828E_9D70, |c, g, game| boot::set_bounds(c, g, game), Returns::D3),
    // `sub_828E9ED8(this)`: the event owner releases its entries.
    port(0x828E_9ED8, |c, g, game| sfx26::event_owner_release(c, g, game), Returns::Nothing),
    // `sub_828EA120`: the sound group tick.
    port(0x828E_A120, |c, g, game| { let (this, dt, position) = (r(c, 3), c.f[1], r(c, 5)); sounds::tick_sound_group(c, g, game, this, dt, position) }, Returns::Nothing),
    // `sub_828EA290`: load a bank of the set at random by weight.
    port(0x828E_A290, |c, g, game| { let this = r(c, 3); banks::load_random_bank(c, g, game, this) }, Returns::Nothing),
    // `sub_828EA3D0`: after its delay, hand on the top-ranked ready item.
    port(0x828E_A3D0, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); objects::rotate_after(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_828EA4E0`: keep the bank key (r4, all 64 bits) at `+0x20`, retire the emitter-status list and rebuild it from the key's emitters, then `+0x44` from virtual 0x2C.
    port(0x828E_A4E0, |c, g, game| { let (this, key) = (r(c, 3), c.r[4]); sfx11::rebuild_emitter_list(c, g, game, this, key) }, Returns::Nothing),
    // `sub_828EA708`: drop the player's sounds whose slots went idle.
    port(0x828E_A708, |c, g, game| { let this = r(c, 3); banks::drop_idle_sounds(c, g, game, this) }, Returns::Nothing),
    // `sub_828EA7F0`: file an emitter in the octree.
    port(0x828E_A7F0, |c, g, _| sfx3::add_emitter(g, r(c, 3), r(c, 4), r(c, 1)), Returns::Nothing),
    // `sub_828EA918`: visit the grid cells near a position.
    port(0x828E_A918, |c, g, game| { let (this, position) = (r(c, 3), r(c, 4)); sounds::visit_near_cells(c, g, game, this, position) }, Returns::Nothing),
    // `sub_828EAA30`: an emitter record's zone test and weight.
    port(0x828E_AA30, |c, g, game| { let (sys, record, pos) = (c.r[3], c.r[4], r(c, 5)); banks::zone_weight(c, g, game, sys, record, pos) }, Returns::Nothing),
    // `sub_828EAD90`: a sound's volume status record.
    port(0x828E_AD90, |c, g, game| { let (this, sound, level) = (r(c, 3), c.r[4], c.f[1]); banks::volume_status(c, g, game, this, sound, level) }, Returns::Nothing),
    // `sub_828EB028`: start or resume each ready item.
    port(0x828E_B028, |c, g, game| { let this = r(c, 3); objects::start_ready(c, g, game, this) }, Returns::Nothing),
    // `sub_828EB0F0`: refresh, deduplicate and register the list's items.
    port(0x828E_B0F0, |c, g, game| { let this = r(c, 3); sounds::refresh_items(c, g, game, this) }, Returns::Nothing),
    // `sub_828EB2A8`: drop the finished items of the list at `+0x80`.
    port(0x828E_B2A8, |c, g, game| { let this = r(c, 3); sounds::drop_finished_items(c, g, game, this) }, Returns::Nothing),
    // `sub_828EB398`: up to r6 items of the `+0x80` list whose kind (virtual 0x18) is r4, stored as words from r5.
    port(0x828E_B398, |c, g, game| { let (this, kind, out, max) = (r(c, 3), c.r[4], r(c, 5), c.r[6]); sfx12::collect_items(c, g, game, this, kind, out, max) }, Returns::Nothing),
    // `sub_828EB410`: choose the accepted item with the lowest level and hand it on.
    port(0x828E_B410, |c, g, game| { let this = r(c, 3); objects::choose_lowest(c, g, game, this) }, Returns::Nothing),
    // `sub_828EB570`: release the listed items' objects in state 3, then state 1.
    port(0x828E_B570, |c, g, game| sounds::release_listed_objects(c, g, game), Returns::Nothing),
    // `sub_828EB5F0`: unload a player's bank group in two steps.
    port(0x828E_B5F0, |c, g, game| { let this = r(c, 3); banks::unload_group(c, g, game, this) }, Returns::Nothing),
    // `sub_828EB780(this, mask)`: clears `mask` in the flags at `+0x18`; this.
    port(0x828E_B780, |c, g, _| boot::clear_flags(c, g), Returns::D3),
    // `sub_828EB790(this, flags)`: the event tree's deleting destructor.
    port(0x828E_B790, |c, g, game| sfx26::event_tree_delete(c, g, game), Returns::D3),
    // `sub_828EB808`: append to an EASTL list.
    port(0x828E_B808, |c, g, game| { let (list, value) = (r(c, 3), r(c, 4)); heaps::push_back(c, g, game, list, value) }, Returns::D3),
    // `sub_828EB888(this, bounds, config)`: copy the bounds, allocate the 0x14880-byte grid block (config virtual 6), build it (`sub_82AD6BA0`) into `+0x10`.
    port(0x828E_B888, |c, g, game| boot::make_grid(c, g, game), Returns::Nothing),
    // `sub_828EB950(this, context)`: the event tree's reset.
    port(0x828E_B950, |c, g, game| sfx26::event_tree_reset(c, g, game), Returns::Nothing),
    // `sub_828EB9A8`: renew the object's +0x10 or set its widened bounds (vector), then clear its state.
    port(0x828E_B9A8, |c, g, game| boot::reset_bounds(c, g, game), Returns::D3),
    // `sub_828EBAA8`: the tree cells a box overlaps that pass the test, pushed and sorted.
    port(0x828E_BAA8, |c, g, game| { let (this, bounds, out) = (r(c, 3), c.r[4], r(c, 5)); sounds::collect_overlaps(c, g, game, this, bounds, out) }, Returns::Nothing),
    // `sub_828EBBD8(this, key)`: activate the entry with the given id and list it; 0x5DC when absent.
    port(0x828E_BBD8, |c, g, game| sounds::activate_by_key(c, g, game), Returns::R3),
    // `sub_828EBCB0`: release a grain player's module.
    port(0x828E_BCB0, |c, g, game| { let this = r(c, 3); objects::release_grain_player(c, g, game, this) }, Returns::Nothing),
    // `sub_828EBD88`: construct a grain voice set.
    port(0x828E_BD88, |c, g, game| { let this = c.r[3]; objects::construct_grain_voices(c, g, game, this) }, Returns::D3),
    // `sub_828EBE68`: reset a grain player and register it.
    port(0x828E_BE68, |c, g, game| { let this = r(c, 3); objects::reset_grain_player(c, g, game, this) }, Returns::Nothing),
    // `sub_828EBF90`: shut a grain voice set down.
    port(0x828E_BF90, |c, g, game| { let this = r(c, 3); objects::shut_grain_voices(c, g, game, this) }, Returns::Nothing),
    // `sub_828EC040`: reset a grain player and bind its templates.
    port(0x828E_C040, |c, g, game| { let (this, owner, layout) = (r(c, 3), r(c, 4), r(c, 5)); objects::bind_grain_templates(c, g, game, this, owner, layout) }, Returns::Nothing),
    // `sub_828EC208`: configure the gain module.
    port(0x828E_C208, |c, g, game| { let (this, x) = (r(c, 3), c.f[1]); sfx3::set_gain(c, g, game, this, x) }, Returns::Nothing),
    // `sub_828EC2F8(this, f1)`: start a fade-out (time, state 3, 'GaF0' parameters to the player).
    port(0x828E_C2F8, |c, g, game| sfx24::start_fade_out(c, g, game), Returns::Nothing),
    // `sub_828EC3F0`: build a grain player's graph.
    port(0x828E_C3F0, |c, g, game| { let (this, out, x) = (r(c, 3), r(c, 4), c.f[1]); objects::build_grain_graph(c, g, game, this, out, x) }, Returns::Nothing),
    // `sub_828EC6F0`: the grain player's per-block plug-in (f1 the block time): the drift handover, then each playing slot's gain/pitch posts and attack/sustain/release timer, inside the grain system's lock.
    port(0x828E_C6F0, |c, g, game| { let (this, delta) = (r(c, 3), c.f[1]); sfx11::tick_grain_player(c, g, game, this, delta) }, Returns::Nothing),
    // `sub_828ECA08`: a grain's candidate windows.
    port(0x828E_CA08, |c, g, _| crate::grain::player::candidates(g, r(c, 3), r(c, 4), r(c, 5), c.f[1], c.f[2], c.f[3]), Returns::Nothing),
    // `sub_828ECAB0`: the grain player's next grain start (f1): a free window near the target drawn among the recent grains and linked in by start, or the target itself.
    port(0x828E_CAB0, |c, g, game| { let this = r(c, 3); Ok(c.f[1] = sfx11::pick_grain(c, g, game, this)?) }, Returns::F1),
    // `sub_8290D1D8`: the value for the key in the table sets; out gets the matching pair word (-1 without).
    port(0x8290_D1D8, |c, g, game| { let (key, out) = (c.r[3], r(c, 4)); Ok(c.r[3] = sfx17::find_in_table_sets(c, g, game, key, out)?) }, Returns::R3),
    // `sub_8290D258`: the value for the key in the first table that has it (signed bisection), else 0.
    port(0x8290_D258, |c, g, _| Ok(c.r[3] = sfx16::find_in_tables(g, r(c, 3), r(c, 4))?), Returns::R3),
    // `sub_8290FDB0`: encode UTF-16 text into code page bytes by the table (or straight through under `[0x83084114]`); 1 when every character was found.
    port(0x8290_FDB0, |c, g, _| Ok(c.r[3] = u64::from(sfx14::encode_code_page(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6))?)), Returns::R3),
    // `sub_8290FEF0`: widen a byte string to UTF-16 through a lead-byte table.
    port(0x8290_FEF0, |c, g, _| Ok(c.r[3] = sounds::widen_text(g, r(c, 3), r(c, 4), r(c, 5) as i32, r(c, 6))?), Returns::D3),
    // `sub_8294AF70`: the level of a linear gain (f1) through the level table, × ±1.993157, made a word.
    port(0x8294_AF70, |c, g, game| sfx27::gain_to_level(c, g, game), Returns::R3),
    // `sub_8294B4D8`: cents to a frequency ratio.
    port(0x8294_B4D8, |c, g, _| Ok(c.f[1] = crate::mixmap::tables::cents_to_ratio(g, r(c, 3) as i32)?), Returns::F1),
    // `sub_8294B5F8(kind, x)`: the shaping curve on a fraction (x in f1), the result a fraction in f1.
    port(0x8294_B5F8, |c, g, game| sfx27::shaped_fraction(c, g, game), Returns::F1),
    // `sub_8294B668(x, kind)`: the Q15 shaping curve (jump table over 10 kinds, recursive).
    port(0x8294_B668, |c, g, game| sfx24::shape_curve(c, g, game), Returns::R3),
    // `sub_8294B858(x)`: virtual 0x1C of `[0x83084184]` with the record {x, 0, 0, 0, 0} in the frame.
    port(0x8294_B858, |c, g, game| { let x = c.r[3] as u32; let record = (c.r[1] as u32).wrapping_sub(0x70).wrapping_add(0x50); for k in 0..5u32 { g.set_u32(record.wrapping_add(4 * k), 0)?; } g.set_u32(record, x)?; let object = g.u32(0x8308_4184)?; let function = g.u32(g.u32(object)?.wrapping_add(0x1C))?; call(c, g, game, function, 0x70, &[u64::from(object), u64::from(record)])?; Ok(()) }, Returns::Nothing),
    // `sub_8294B918`: make the snapshot mixer (the NFSMixMaster and SnapshotMixer blocks).
    port(0x8294_B918, |c, g, game| dmix::make_snapshot_mixer(c, g, game), Returns::D3),
    // `sub_8294BA18`: make the NFSMixMap and build the mixer.
    port(0x8294_BA18, |c, g, game| dmix::make_mix_map(c, g, game), Returns::D3),
    // `sub_8294BB50(this)`: base vtable 0x82316B44; delete the object in `[+8]` (clearing 0x83084188) and free `+8`, then free `+0x1C` when set.
    port(0x8294_BB50, |c, g, game| { const FRAME: u32 = 0x70; let this = r(c, 3); let owned = g.u32(this.wrapping_add(8))?; g.set_u32(this, 0x8231_6B44)?; if owned != 0 { g.set_u32(0x8308_4188, 0)?; sounds::delete_slot(c, g, game, owned, FRAME)?; call(c, g, game, 0x8294_B858, FRAME, &[u64::from(owned)])?; } let other = g.u32(this.wrapping_add(0x1C))?; if other != 0 { call(c, g, game, 0x8294_B858, FRAME, &[u64::from(other)])?; } Ok(()) }, Returns::Nothing),
    // `sub_8294BBE8`: a DMix source block.
    port(0x8294_BBE8, |c, g, _| dmix::set_source_block(c, g), Returns::Nothing),
    // `sub_8294BBF0`: the DMixIO object's destructor (vtable 0x82316B54, freed to the current heap on flag 1); this.
    port(0x8294_BBF0, |c, g, game| sfx27::destroy_io_object(c, g, game), Returns::D3),
    // `sub_8294BC50` / `BC68` / `BCA0`: a MixMap controller's input set, float set and get.
    port(0x8294_BC50, |c, g, _| controller::set(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    port(0x8294_BC68, |c, g, _| controller::set_float(g, r(c, 3), r(c, 4), c.f[1]), Returns::Nothing),
    port(0x8294_BCA0, |c, g, _| Ok(c.r[3] = u64::from(controller::get(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_8294BCC0(this, index, kind)`: a 16-bit mix setting from the word table `[this+0xC]`, by kind.
    port(0x8294_BCC0, |c, g, game| sfx27::mix_setting(c, g, game), Returns::R3),
    // `sub_8294BD98(this)`: `[+0xC] + 0x3C` = 0 when `+0xC` is set.
    port(0x8294_BD98, |c, g, game| boot::clear_owner_flag(c, g, game), Returns::D3),
    // `sub_8294BDC8`: build the mixer (arrays, banks, input block, lists, handles).
    port(0x8294_BDC8, |c, g, game| dmix::build_mixer(c, g, game), Returns::D3),
    // `sub_8294C0C0(this)`: hand the two buffers back in state 2, then state 1.
    port(0x8294_C0C0, |c, g, game| sounds::hand_back_buffers(c, g, game), Returns::Nothing),
    // `sub_8294C348(this, ctx)`: resolve a DMix object's entry handles to record pointers.
    port(0x8294_C348, |c, g, _| sounds::resolve_dmix_records(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_8294C500`: the NFSMixMap destructor (vtable 0x82316B78, `sub_8294B858` on flag 1); this.
    port(0x8294_C500, |c, g, game| sfx27::destroy_mix_map(c, g, game), Returns::D3),
    // `sub_8294C548(this)`: hand 25 handles back to `[0x83084184]` (virtual 0x1C) and clear them.
    port(0x8294_C548, |c, g, game| sounds::release_handles(c, g, game), Returns::Nothing),
    // `sub_8294CB48`: list a DMix source by key (a new one runs virtual 0x20 and goes to the sink).
    port(0x8294_CB48, |c, g, game| dmix::add_source(c, g, game), Returns::D3),
    // `sub_8294CC48(this, list, value)`: the source list and its cleared words; tail to `sub_8294CDE8`.
    port(0x8294_CC48, |c, g, game| boot::set_source_list(c, g, game), Returns::Nothing),
    // `sub_8294CC90(this)`: zero the mix map counters (`+0x7C`, `+0x80`, `+0x9C`, `+0xB4` to `+0x228`); this.
    port(0x8294_CC90, |c, g, game| boot::clear_mix_counts(c, g, game), Returns::D3),
    // `sub_8294CDE8(this)`: size the mix map `[+0x90]` for the source list `[+0x74]` (weights, part counts and totals).
    port(0x8294_CDE8, |c, g, game| boot::size_mix_map(c, g, game), Returns::Nothing),
    // `sub_8294D438`: allocate the mixer arrays.
    port(0x8294_D438, |c, g, game| dmix::allocate_mixer_arrays(c, g, game), Returns::D3),
    // `sub_8294DD20`: the parameter slot of a key in its group (made when missing).
    port(0x8294_DD20, |c, g, _| dmix::param_slot(c, g), Returns::D3),
    // `sub_8294DE10`: append a record's bank words to the word table.
    port(0x8294_DE10, |c, g, _| dmix::append_record_words(c, g), Returns::D3),
    // `sub_8294DF08`: append a patch's bank words to the word table (0 once it is full).
    port(0x8294_DF08, |c, g, _| dmix::append_patch_words(c, g), Returns::D3),
    // `sub_8294E008`: set up a bank and one of its groups.
    port(0x8294_E008, |c, g, game| dmix::set_up_bank(c, g, game), Returns::D3),
    // `sub_8294E120`: count the distinct DMix keys and make the DMixIO objects.
    port(0x8294_E120, |c, g, game| dmix::make_io_objects(c, g, game), Returns::D3),
    // `sub_8294E970`: size and allocate the DMix input block.
    port(0x8294_E970, |c, g, game| dmix::make_input_block(c, g, game), Returns::D3),
    // `sub_8294EDF8`: the parameter a DMix handle names.
    port(0x8294_EDF8, |c, g, game| dmix::resolve_handle(c, g, game), Returns::D3),
    // `sub_8294F228`: resolve the mixer handles.
    port(0x8294_F228, |c, g, game| dmix::resolve_mixer_handles(c, g, game), Returns::D3),
    // `sub_8294F528`: lay out the group words, then the DMixIO objects and the handles.
    port(0x8294_F528, |c, g, game| dmix::finish_mixer(c, g, game), Returns::D3),
    // `sub_8294F5E8(this, seconds, frame)`: the mixer's frame: times, slot levels, sub-mix gains, 3D and event mixes, sums, master controls.
    port(0x8294_F5E8, |c, g, game| sfx27::update_mixer(c, g, game), Returns::Nothing),
    // `sub_8294FC88`: the master controls, written into the output blocks' 16-bit fields.
    port(0x8294_FC88, |c, g, game| sfx27::write_master_controls(c, g, game), Returns::Nothing),
    // `sub_82950250`: the event mixes: timers, envelopes, levels, patch-word products.
    port(0x8295_0250, |c, g, game| sfx27::update_event_mixes(c, g, game), Returns::Nothing),
    // `sub_82950D40(pair)`: an event mix's ADSR envelope step.
    port(0x8295_0D40, |c, g, game| sfx27::step_adsr(c, g, game), Returns::Nothing),
    // `sub_82951148(pair)`: an event mix's attack-hold-release envelope step.
    port(0x8295_1148, |c, g, game| sfx27::step_attack_hold_release(c, g, game), Returns::Nothing),
    // `sub_82951440(pair)`: an event mix's attack-release envelope step.
    port(0x8295_1440, |c, g, game| sfx27::step_attack_release(c, g, game), Returns::Nothing),
    // `sub_82951658`: the 3D mixes: row pick on a new frame, shaped range mix, levels, eased reach.
    port(0x8295_1658, |c, g, game| sfx27::update_3d_mixes(c, g, game), Returns::Nothing),
    // `sub_82951D58`: the NFSMixMapState destructor (vtable 0x82316B84, `sub_8294B858` on flag 1); this.
    port(0x8295_1D58, |c, g, game| sfx27::destroy_map_state(c, g, game), Returns::D3),
    // `sub_82951DA0(this, a, b, c, count)`: the channel fields and the elements' shared `+0x3C` count.
    port(0x8295_1DA0, |c, g, game| boot::set_channel_counts(c, g, game), Returns::D3),
    // `sub_82951E00`: bind the bank records (slots, words, pairs, gains).
    port(0x8295_1E00, |c, g, game| dmix::bind_bank_records(c, g, game), Returns::D3),
    // `sub_829524F0`: list the bank's records (pairs, slots and record entries).
    port(0x8295_24F0, |c, g, _| dmix::list_bank_records(c, g), Returns::Nothing),
    // `sub_82952680`: the bank control slots.
    port(0x8295_2680, |c, g, _| dmix::make_control_slots(c, g), Returns::Nothing),
    // `sub_829528A0`: bind the bank patch records.
    port(0x8295_28A0, |c, g, game| dmix::bind_patch_records(c, g, game), Returns::D3),
    // `sub_82952DD8`: the bank parameter blocks.
    port(0x8295_2DD8, |c, g, _| dmix::make_param_blocks(c, g), Returns::Nothing),
    // `sub_82953080`: lay out each record's bank words.
    port(0x8295_3080, |c, g, _| dmix::lay_out_words(c, g), Returns::Nothing),
    // `sub_829531F8`: lay out the control slot words.
    port(0x8295_31F8, |c, g, _| dmix::lay_out_control_words(c, g), Returns::Nothing),
    // `sub_82955C50`: EA PATH fatal printer.
    port(0x8295_5C50, |c, g, game| sfx22::path_fatal(c, g, game), Returns::Nothing),
    // `sub_82955D50`: EA PATH warning printer.
    port(0x8295_5D50, |c, g, game| sfx22::path_warning(c, g, game), Returns::Nothing),
    // `sub_82956AF8`: EA PATH lock.
    port(0x8295_6AF8, |c, g, game| sfx22::path_lock(c, g, game), Returns::R3),
    // `sub_82956C18`: EA PATH unlock.
    port(0x8295_6C18, |c, g, game| sfx22::path_unlock_entry(c, g, game), Returns::Nothing),
    // `sub_82958980`: a live PATH handle passing a mask.
    port(0x8295_8980, |c, g, game| sfx22::path_handle(c, g, game), Returns::R3),
    // `sub_82959E98`: PATH_setvolume reset to full volume.
    port(0x8295_9E98, |c, g, game| sfx22::path_full_volume(c, g, game), Returns::D3),
    // `sub_82959FF0`: PATHI_rampfunc: starts a fade on every masked player.
    port(0x8295_9FF0, |c, g, game| sfx22::path_ramp(c, g, game), Returns::D3),
    // `sub_8295A4F0`: PATHI_startfade for one player.
    port(0x8295_A4F0, |c, g, game| sfx22::path_start_fade(c, g, game), Returns::Nothing),
    // `sub_8295AC50`: a PATH player fade slot.
    port(0x8295_AC50, |c, g, game| sfx22::path_find_slot(c, g, game), Returns::R3),
    // `sub_82971160`: the slot matching a record's two id bytes.
    port(0x8297_1160, |c, g, _| Ok(c.r[3] = sounds::find_matching_slot(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_829711D0`: the matching slot entry's sub-record with `record`'s id.
    port(0x8297_11D0, |c, g, _| { let record = r(c, 3); sounds::matching_sub_record(c, g, record) }, Returns::D3),
    // `sub_82971268`: the matching slot entry's id byte.
    port(0x8297_1268, |c, g, _| { let (record, out) = (r(c, 3), r(c, 4)); sounds::matching_id(c, g, record, out) }, Returns::D3),
    // `sub_829712C8`: the matching slot entry's data address.
    port(0x8297_12C8, |c, g, _| { let (record, out) = (r(c, 3), r(c, 4)); sounds::matching_data(c, g, record, out) }, Returns::D3),
    // `sub_82971340(limit, kind)`: a voice slot: free, else expired (released), else taken over; or -1.
    port(0x8297_1340, |c, g, game| sfx24::take_voice_slot(c, g, game), Returns::D3),
    // `sub_82971480(block, magic)`: start the voice a message block asks for in the slot table at 0x8306FEA0; 1, or 0.
    port(0x8297_1480, |c, g, game| sounds::start_message_voice(c, g, game), Returns::D3),
    // `sub_829716B0(id, count, ...)`: post a variadic message block through `sub_82971480`.
    port(0x8297_16B0, |c, g, game| sounds::post_varargs_message(c, g, game), Returns::R3),
    // `sub_829717A0(magic, id, count, ...)`: post a variadic message block with a magic word through `sub_82971480`.
    port(0x8297_17A0, |c, g, game| sfx24::post_message_with_magic(c, g, game), Returns::R3),
    // `sub_82971890(allowed, kind)`: pick the voice slot of a group to take over (releasing expired ones).
    port(0x8297_1890, |c, g, game| sounds::pick_voice_slot(c, g, game), Returns::D3),
    // `sub_82971A78`: a voice slot for the sound id (from its record's allowed list when it has one, else any).
    port(0x8297_1A78, |c, g, game| { let id = c.r[3]; Ok(c.r[3] = sfx15::pick_voice(c, g, game, id)?) }, Returns::R3),
    // `sub_82971BA0()`: release every busy voice slot, reset the groups and the pairs at 0x8306FDE0.
    port(0x8297_1BA0, |c, g, game| sounds::reset_voice_slots(c, g, game), Returns::Nothing),
    // `sub_82971C78(slot)`: release voice slot `slot` (block to the free hook, group count down).
    port(0x8297_1C78, |c, g, game| sounds::release_voice_slot(c, g, game), Returns::Nothing),
    // `sub_82971D28`: the guarded voice refresh (busy word 0x83084310; play the group first when not started).
    port(0x8297_1D28, |c, g, game| { let id = c.r[3]; Ok(c.r[3] = sfx16::guarded_refresh(c, g, game, id)?) }, Returns::R3),
    // `sub_82971DA8(group)`: play the next queued message voice of a group and release older slots of it.
    port(0x8297_1DA8, |c, g, game| sounds::play_group_voice(c, g, game), Returns::R3),
    // `sub_82971F00`: start the message system (globals, seed, channel blocks, queue).
    port(0x8297_1F00, |c, g, game| boot::start_message_system(c, g, game), Returns::D3),
    // `sub_82972158`: the address after a record's header and tables.
    port(0x8297_2158, |c, g, _| Ok(c.r[3] = sounds::record_tail(g, c.r[3])?), Returns::D3),
    // `sub_829721B0`: set a record's flag bits from a descriptor's 0xFE entries.
    port(0x8297_21B0, |c, g, _| sounds::set_entry_bits(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_82972240`: whether a descriptor's entries all pass their masks.
    port(0x8297_2240, |c, g, game| sounds::entries_pass(c, g, game), Returns::D3),
    // `sub_82972380`: resolve a parts descriptor (lookup, binary search, or limited lookup).
    port(0x8297_2380, |c, g, game| sounds::resolve_descriptor(c, g, game), Returns::D3),
    // `sub_82972548`: whether a record entry is enabled by its selector and header bitmaps.
    port(0x8297_2548, |c, g, _| Ok(c.r[3] = sounds::entry_enabled(g, r(c, 3), c.r[4], r(c, 5))?), Returns::D3),
    // `sub_82972660`: pick the passing, enabled entries of the state's record into the list (not the recent ones; the oldest of those as the fallback); returns how many.
    port(0x8297_2660, |c, g, game| { let (list, owner, state, desc, words) = (r(c, 3), c.r[4], c.r[5], c.r[6], c.r[7]); Ok(c.r[3] = u64::from(sfx14::pick_entries(c, g, game, list, owner, state, desc, words)?)) }, Returns::R3),
    // `sub_829728C8`: the parts' summed length as a percentage of `[0x8306FDA0]`.
    port(0x8297_28C8, |c, g, _| { let (record, desc) = (r(c, 3), r(c, 4)); sounds::parts_percentage(c, g, record, desc) }, Returns::D3),
    // `sub_82972980`: the record's items in a weighted random order, the weightless ones after.
    port(0x8297_2980, |c, g, game| { let (record, out) = (r(c, 3), r(c, 4)); sfx14::weighted_order(c, g, game, record, out) }, Returns::Nothing),
    // `sub_82972B60`: zero the words after a record's two tables.
    port(0x8297_2B60, |c, g, _| sounds::clear_tail_words(g, r(c, 3)), Returns::Nothing),
    // `sub_82972BC0`: resolve a descriptor's parts against their rows.
    port(0x8297_2BC0, |c, g, _| Ok(c.r[3] = sounds::resolve_parts(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82972D70(state, item, message, mode)`: fill the state's group slots (up to 200 rounds); 1 or 0.
    port(0x8297_2D70, |c, g, game| sfx24::fill_group_slots(c, g, game), Returns::R3),
    // `sub_82972F28`: step the parts odometer to the next reading that passes.
    port(0x8297_2F28, |c, g, game| sounds::next_combination(c, g, game), Returns::D3),
    // `sub_82973058`: fill a record's data block from its parts' rows.
    port(0x8297_3058, |c, g, game| sounds::copy_part_bytes(c, g, game), Returns::Nothing),
    // `sub_82973170`: choose a reading for the parts odometer.
    port(0x8297_3170, |c, g, game| sounds::pick_parts(c, g, game), Returns::D3),
    // `sub_829732A0(a, layout, block)`: hand the hook `[0x8306FDD4]` the step bits of the found voice.
    port(0x8297_32A0, |c, g, game| sounds::notify_voice_steps(c, g, game), Returns::Nothing),
    // `sub_82973408(a, layout, c)`: hand a record's entries to the read hook `[0x8306FDCC]`, returning length x 100 / `[0x8306FDA0]`.
    port(0x8297_3408, |c, g, game| { let total = sounds::request_voice_reads(c, g, game)?; Ok(c.r[3] = u64::from(total)) }, Returns::R3),
    // `sub_82973740(index)`: reset voice record `index` at 0x8306FFE8.
    port(0x8297_3740, |c, g, game| sounds::reset_voice_record(c, g, game), Returns::Nothing),
    // `sub_82973800(a, index, b, c, d, e, f)`: rebuild voice record `index`.
    port(0x8297_3800, |c, g, game| sounds::fill_voice_record(c, g, game), Returns::Nothing),
    // `sub_82973958`: refresh voice record `id` (notifications, read requests, the repeat count) and reset it; the block's +2 byte over 4.
    port(0x8297_3958, |c, g, game| { let id = c.r[3]; Ok(c.r[3] = sfx15::refresh_voice_record(c, g, game, id)?) }, Returns::R3),
    // `sub_82973A40`: a 16-bit mask of slots passing their 2-bit codes.
    port(0x8297_3A40, |c, g, _| Ok(c.r[3] = sounds::code_mask(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82973BD8`: whether a record's slots pass their masks.
    port(0x8297_3BD8, |c, g, _| Ok(c.r[3] = sounds::masks_allow(g, r(c, 3), r(c, 4), r(c, 5))?), Returns::D3),
    // `sub_82973CB8(message, arg)`: play a message: pick an item, its parts and fill the voice record; the pick, 0 or -1.
    port(0x8297_3CB8, |c, g, game| sfx24::play_message(c, g, game), Returns::D3),
    // `sub_82973F80(slot)`: start the message voice in `slot`, letting the room hook free space between tries.
    port(0x8297_3F80, |c, g, game| sounds::start_message_slot(c, g, game), Returns::R3),
    // `sub_82974050`: step the six-word add-with-carry generator.
    port(0x8297_4050, |c, g, _| Ok(c.r[3] = sounds::step_generator(g)?), Returns::D3),
    // `sub_82974130(seed)`: seed the message generator and step it to a 32-step boundary.
    port(0x8297_4130, |c, g, game| sounds::seed_generator(c, g, game), Returns::Nothing),
    // `sub_82974220`: a random pick that avoids a key's recent picks.
    port(0x8297_4220, |c, g, _| sounds::pick_avoiding_repeats(c, g), Returns::D3),
    // `sub_829744E0`: binary search of the record table by id.
    port(0x8297_44E0, |c, g, _| Ok(c.r[3] = sounds::find_record_id(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82974750`: a record entry's start and length.
    port(0x8297_4750, |c, g, _| Ok(c.r[3] = sounds::entry_span(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6))?), Returns::D3),
    // `sub_829747F0(a, layout, c, table)`: hand the layout's matching entries to the hook `[0x8306FDD4]`.
    port(0x8297_47F0, |c, g, game| sounds::notify_layout(c, g, game), Returns::Nothing),
    // `sub_82974940(a, layout, table, out)`: ask the hook `[0x8306FDD0]` about each layout entry; yes bits returned, no bits to `out`.
    port(0x8297_4940, |c, g, game| sounds::ask_layout(c, g, game), Returns::D3),
    // `sub_82974AA0`: whether a row agrees with a value under its mask.
    port(0x8297_4AA0, |c, g, _| Ok(c.r[3] = sounds::row_matches(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6))?), Returns::D3),
    // `sub_82974BD0`: construct the message system's tables (100 channel records); the singleton 0x83084348.
    port(0x8297_4BD0, |c, g, _| boot::construct_message_tables(c, g), Returns::Nothing),
    // `sub_82974CB8(this, flags)`: the voice heap's deleting destructor (its singleton cleared).
    port(0x8297_4CB8, |c, g, game| sfx26::voice_heap_delete(c, g, game), Returns::D3),
    // `sub_82974D28`: bind the message system banks by their codes.
    port(0x8297_4D28, |c, g, game| boot::bind_message_banks(c, g, game), Returns::D3),
    // `sub_82974F48`: hand a descriptor's records to a slot.
    port(0x8297_4F48, |c, g, _| { leaves::mount_slot(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7), r(c, 8))?; Ok(c.r[3] = 1) }, Returns::R3),
    // `sub_82975090`: the voice entries' quicksort by priority.
    port(0x8297_5090, |c, g, _| sounds::voice_sort(g, r(c, 4), r(c, 5) as i32, r(c, 6) as i32), Returns::Nothing),
    // `sub_82975290`: flush the voice queue into the active slots.
    port(0x8297_5290, |c, g, game| { let this = r(c, 3); sounds::flush_voice_queue(c, g, game, this) }, Returns::Nothing),
    // `sub_82975498`: forget a key.
    port(0x8297_5498, |c, g, _| leaves::forget(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_829755B8`: apply a voice's parameters and keep its description.
    port(0x8297_55B8, |c, g, game| { let (this, desc, start) = (r(c, 3), r(c, 4), r(c, 5)); grains::keep_voice_desc(c, g, game, this, desc, start) }, Returns::Nothing),
    // `sub_82975668`: queue a graph item, or settle its graph when the queue is full.
    port(0x8297_5668, |c, g, game| { let (graphs, item) = (r(c, 3), r(c, 4)); objects::queue_graph(c, g, game, graphs, item) }, Returns::D3),
    // `sub_82975700`: point a voice group at a definition and make its voices.
    port(0x8297_5700, |c, g, game| { let (group, index, value, params) = (c.r[3], c.r[4], c.r[5], c.r[6]); grains::start_group(c, g, game, group, index, value, params) }, Returns::D3),
    // `sub_829757D0`: make a voice group's voices.
    port(0x8297_57D0, |c, g, game| { let (group, params) = (r(c, 3), c.r[4]); grains::make_voices(c, g, game, group, params) }, Returns::Nothing),
    // `sub_82975A60`: start a voice group.
    port(0x8297_5A60, |c, g, game| { let (group, source, params) = (c.r[3], r(c, 4), c.r[5]); grains::start_voices(c, g, game, group, source, params) }, Returns::Nothing),
    // `sub_82975B08`: tick a voice group, dropping finished voices.
    port(0x8297_5B08, |c, g, game| { let (group, params) = (c.r[3], r(c, 4)); grains::tick_voices(c, g, game, group, params) }, Returns::Nothing),
    // `sub_82975BF0`: whether any listed entry is in an early state.
    port(0x8297_5BF0, |c, g, _| Ok(c.r[3] = u64::from(leaves::any_early(g, r(c, 3))?)), Returns::R3),
    // `sub_82975C58`: a voice's deleting destructor.
    port(0x8297_5C58, |c, g, game| { let (this, flags) = (c.r[3], c.r[4]); grains::delete_voice(c, g, game, this, flags) }, Returns::D3),
    // `sub_82975CC8`: start a voice.
    port(0x8297_5CC8, |c, g, game| { let (voice, group, params) = (r(c, 3), c.r[4], r(c, 5)); grains::start_voice(c, g, game, voice, group, params) }, Returns::Nothing),
    // `sub_82975E70`: release a grain graph and clear its slots.
    port(0x8297_5E70, |c, g, game| { let this = r(c, 3); objects::release_graph(c, g, game, this) }, Returns::Nothing),
    // `sub_82975F40`: settle a grain graph's state.
    port(0x8297_5F40, |c, g, game| { let this = r(c, 3); objects::settle_graph(c, g, game, this) }, Returns::Nothing),
    // `sub_82976020`: build a grain graph from its description and map its seven slots.
    port(0x8297_6020, |c, g, game| { let (this, options) = (r(c, 3), r(c, 4)); objects::build_graph(c, g, game, this, options) }, Returns::D3),
    // `sub_82976360`: (re)apply a voice's parameters to its graph.
    port(0x8297_6360, |c, g, game| { let (this, arg, params) = (r(c, 3), c.r[4], r(c, 5)); grains::apply_voice_params(c, g, game, this, arg, params) }, Returns::Nothing),
    // `sub_82976860`: tick a voice.
    port(0x8297_6860, |c, g, game| { let (voice, group, params) = (r(c, 3), c.r[4], r(c, 5)); grains::tick_voice(c, g, game, voice, group, params) }, Returns::Nothing),
    // `sub_82976CF0`: a voice's fade in or out.
    port(0x8297_6CF0, |c, g, game| { let (voice, gain) = (r(c, 3), r(c, 4)); grains::fade(c, g, game, voice, gain) }, Returns::Nothing),
    // `sub_82976DD8`: the next entry of a table: at random, shuffled or in order.
    port(0x8297_6DD8, |c, g, game| { let (count, mode, state) = (c.r[3], c.r[4], r(c, 5)); grains::pick(c, g, game, count, mode, state) }, Returns::D3),
    // `sub_82976FF0`: a fade curve.
    port(0x8297_6FF0, |c, g, _| Ok(c.f[1] = sfx3::fade_curve(g, r(c, 3), c.f[1])?), Returns::F1),
    // `sub_8298C8F0`: allocate from the current heap.
    port(0x8298_C8F0, |c, g, game| { let size = c.r[3]; heaps::alloc_current(c, g, game, size) }, Returns::D3),
    // `sub_8298C990`: the largest physical block available, less 36 MB.
    port(0x8298_C990, |c, g, game| sounds::probe_physical_memory(c, g, game), Returns::D3),
    // `sub_8298CEF8`: unlink a node from a head/tail list.
    port(0x8298_CEF8, |c, g, _| sounds::list_unlink(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_8298CF98`: construct the small heap (band table, name, 32 KB page list over the range); `this` back.
    port(0x8298_CF98, |c, g, game| { let (this, name, base, size) = (c.r[3], c.r[4], r(c, 5), r(c, 6)); Ok(c.r[3] = sfx14::construct_small_heap(c, g, game, this, name, base, size)?) }, Returns::D3),
    // `sub_8298D228`: the allocator for a block spec's kind built in the storage (0 for none).
    port(0x8298_D228, |c, g, game| { let (spec, storage) = (r(c, 3), c.r[4]); Ok(c.r[3] = sfx14::make_allocator(c, g, game, spec, storage)?) }, Returns::D3),
    // `sub_8298D3C0(this)`: virtual 0 of `+4` with 0 and clear it, release the block `+0x5E0` (MEM_RELEASE) and clear it, empty the string `+0x5F0`.
    port(0x8298_D3C0, |c, g, game| { const FRAME: u32 = 0x70; let this = r(c, 3); let inner = g.u32(this.wrapping_add(4))?; let function = g.u32(g.u32(inner)?)?; call(c, g, game, function, FRAME, &[u64::from(inner), 0])?; let block = g.u32(this.wrapping_add(0x5E0))?; g.set_u32(this.wrapping_add(4), 0)?; call(c, g, game, 0x82ED_F758, FRAME, &[u64::from(block), 0, 0x8000])?; g.set_u32(this.wrapping_add(0x5E0), 0)?; let begin = g.u32(this.wrapping_add(0x5F0))?; if begin != g.u32(this.wrapping_add(0x5F4))? { g.set_u8(begin, 0)?; let begin = g.u32(this.wrapping_add(0x5F0))?; g.set_u32(this.wrapping_add(0x5F4), begin)?; } Ok(()) }, Returns::Nothing),
    // `sub_8298D5A0(this, flags)`: base vtable 0x8230489C at `+0`/`+4`; flag 1 gives `this` back to the current heap.
    port(0x8298_D5A0, |c, g, game| { let this_raw = c.r[3]; let this = this_raw as u32; g.set_u32(this.wrapping_add(4), 0x8230_489C)?; g.set_u32(this, 0x8230_489C)?; if r(c, 4) & 1 != 0 { let heap = call(c, g, game, 0x828A_AF88, 0x60, &[])?; let free = g.u32(g.u32(heap as u32)?.wrapping_add(0xC))?; call(c, g, game, free, 0x60, &[heap, this_raw, 0])?; } c.r[3] = this_raw; Ok(()) }, Returns::D3),
    // `sub_8298D608`: construct the board pool (vectors, sub-pools, lock); `this` back.
    port(0x8298_D608, |c, g, game| { let (this, owner) = (c.r[3], r(c, 4)); Ok(c.r[3] = sfx14::construct_pool(c, g, game, this, owner)?) }, Returns::D3),
    // `sub_8298D938`: set the board pool up (blocks, named blocks, sorted ranges, allocator owners, tables).
    port(0x8298_D938, |c, g, game| { let this = c.r[3]; sfx14::init_pool(c, g, game, this) }, Returns::Nothing),
    // `sub_8298DA30`: share a budget among an id's records.
    port(0x8298_DA30, |c, g, _| Ok(c.r[3] = sounds::share_budget(g, r(c, 3), r(c, 4), c.r[5], c.r[6])?), Returns::D3),
    // `sub_8298DAF8`: an allocator for every block record of a kind, laid out from the base.
    port(0x8298_DAF8, |c, g, game| { let (this, kind, base) = (c.r[3], r(c, 4), r(c, 5)); sfx14::add_allocators(c, g, game, this, kind, base) }, Returns::Nothing),
    // `sub_8298DBC0`: the board pool's block records from the static list, then memory for kinds 0 to 2.
    port(0x8298_DBC0, |c, g, game| { let this = c.r[3]; sfx14::init_blocks(c, g, game, this) }, Returns::Nothing),
    // `sub_8298DDA0`: the block ranges sorted by address into `+0xC030`.
    port(0x8298_DDA0, |c, g, game| { let this = c.r[3]; sfx14::sort_ranges(c, g, game, this) }, Returns::Nothing),
    // `sub_8298DE78`: add or update a named block from a spec under the pool lock; `out` back.
    port(0x8298_DE78, |c, g, game| { let (out, this, spec) = (c.r[3], c.r[4], r(c, 5)); Ok(c.r[3] = sfx14::add_named(c, g, game, out, this, spec)?) }, Returns::D3),
    // `sub_8298E020`: allocate from a named block (first allocator unless flag 0x400, then the second).
    port(0x8298_E020, |c, g, game| { let (this, index, size, flags, align, extra) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7], c.r[8]); Ok(c.r[3] = sfx14::allocate(c, g, game, this, index, size, flags, align, extra)?) }, Returns::D3),
    // `sub_8298E180`: install two static vtables and the current entry pointer.
    port(0x8298_E180, |c, g, _| { let base = r(c, 3); sounds::install_tables(c, g, base) }, Returns::Nothing),
    // `sub_8298E228`: a branchless search of a 12-byte entry table.
    port(0x8298_E228, |c, g, _| Ok(c.r[3] = sounds::step_search(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_8298E2E8(this, holder, size, flags, align, extra)`: allocate through virtual 8 of `[holder]` (align at least 16, `[this+0x2C]` last); flag 0x100 zero-fills.
    port(0x8298_E2E8, |c, g, game| { const FRAME: u32 = 0x70; let (this, holder) = (r(c, 3), r(c, 4)); let (size, flags, align, extra) = (c.r[5], c.r[6], c.r[7], c.r[8]); let align = if (align as u32) < 0x10 { 0x10 } else { align }; let object = g.u32(holder)?; let function = g.u32(g.u32(object)?.wrapping_add(8))?; let last = g.u32(this.wrapping_add(0x2C))?; let block = call(c, g, game, function, FRAME, &[u64::from(object), size, align, extra, flags, u64::from(last)])?; c.r[9] = block; if block as u32 != 0 && flags as u32 & 0x100 != 0 { call(c, g, game, 0x82AE_8798, FRAME, &[block, 0, size])?; c.r[3] = c.r[9]; } Ok(()) }, Returns::D3),
    // `sub_8298E380(size)`: 16-aligned bytes from the current heap (virtual 1).
    port(0x8298_E380, |c, g, game| sfx24::heap_alloc_16(c, g, game), Returns::D3),
    // `sub_8298E3D0(a, b)`: the current heap's virtual 1 (r3 is that call's).
    port(0x8298_E3D0, |c, g, game| { let (a, b) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::current_heap_call(c, g, game, a, b)?) }, Returns::Nothing),
    // `sub_8298E430(this, a, b, c, owner)`: the owner's callback and virtuals 5 and 12; 0.
    port(0x8298_E430, |c, g, game| { let (this, a, b, x, owner) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7]); Ok(c.r[3] = sfx20::forward_to_callback(c, g, game, this, a, b, x, owner)?) }, Returns::D3),
    // `sub_8298E4E8`: a tail branch to `sub_8298E020` with the handle's pool, index and flags (align 0x10).
    port(0x8298_E4E8, |c, g, game| { let (handle, size, flags) = (r(c, 3), c.r[4], r(c, 6)); Ok(c.r[3] = sfx14::allocate_with(c, g, game, handle, size, flags, 0x10, 0)?) }, Returns::D3),
    // `sub_8298E510`: a tail branch to `sub_8298E020` with the handle's pool, index and flags.
    port(0x8298_E510, |c, g, game| { let (handle, size, flags, align, extra) = (r(c, 3), c.r[4], r(c, 6), c.r[7], c.r[8]); Ok(c.r[3] = sfx14::allocate_with(c, g, game, handle, size, flags, align, extra)?) }, Returns::D3),
    // `sub_8298E530(this, key)`: with a key, virtual 0xC of the object found for it in `[this+0x14]`.
    port(0x8298_E530, |c, g, game| { if r(c, 4) == 0 { return Ok(()); } let table = g.u32(r(c, 3).wrapping_add(0x14))?; let found = call(c, g, game, 0x8298_E228, 0x60, &[u64::from(table)])? as u32; let object = g.u32(found)?; let function = g.u32(g.u32(object)?.wrapping_add(0xC))?; call(c, g, game, function, 0x60, &[u64::from(object)])?; Ok(()) }, Returns::Nothing),
    // `sub_8298E7D8`: under the lock at [this+4]+0xFD70: clear the byte, empty the string, reset the inner object; leave.
    port(0x8298_E7D8, |c, g, game| { let this = r(c, 3); sfx16::locked_clear(c, g, game, this) }, Returns::Nothing),
    // `sub_8298F930`: a file request's status.
    port(0x8298_F930, |c, g, _| Ok(c.r[3] = u64::from(leaves::request_status(g, r(c, 3))?)), Returns::R3),
    // `sub_829901D0(_, a, b, this)`: named allocator report hook: tail call of `[this+0x5C0]`.
    port(0x8299_01D0, |c, g, game| sfx24::allocator_report(c, g, game), Returns::Nothing),
    // `sub_82990238(this, name, a, b)`: construct a named general allocator; this.
    port(0x8299_0238, |c, g, game| { let (this, name, a, b) = (c.r[3], c.r[4], c.r[5], c.r[6]); Ok(c.r[3] = sfx20::construct_named_allocator(c, g, game, this, name, a, b)?) }, Returns::D3),
    // `sub_829905C0`: construct, building the static band table once.
    port(0x8299_05C0, |c, g, game| sounds::construct_band_table(c, g, game), Returns::D3),
    // `sub_82990768`: a block from the small-block heap under its lock (0 for size 0 or over 0x800).
    port(0x8299_0768, |c, g, game| sfx13::small_block(c, g, game), Returns::R3),
    // `sub_82990A58`: free a block to the small-block allocator.
    port(0x8299_0A58, |c, g, game| sounds::free_small(c, g, game), Returns::D3),
    // `sub_82990C00`: construct a named entry (inline string, owner, state).
    port(0x8299_0C00, |c, g, game| sounds::construct_named_entry(c, g, game), Returns::D3),
    // `sub_82991638`: copy-construct a record.
    port(0x8299_1638, |c, g, game| sounds::copy_construct(c, g, game), Returns::D3),
    // `sub_829916E8`: insert a pointer into a pointer vector.
    port(0x8299_16E8, |c, g, game| boot::insert_vector_pointer(c, g, game), Returns::D3),
    // `sub_82991848`: `vector<T>::insert` for 0x600-byte elements.
    port(0x8299_1848, |c, g, game| sounds::insert_block(c, g, game), Returns::Nothing),
    // `sub_829919C0`: `vector::insert` of a 0x6C-byte named block.
    port(0x8299_19C0, |c, g, game| { let (this, pos, value) = (r(c, 3), c.r[4], c.r[5]); sfx14::insert_named(c, g, game, this, pos, value) }, Returns::Nothing),
    // `sub_82991BF8(first, last)`: eastl sort of 12-byte records keyed by their middle word.
    port(0x8299_1BF8, |c, g, game| { let (first, last) = (c.r[3], c.r[4]); sfx20::sort_records(c, g, game, first, last) }, Returns::Nothing),
    // `sub_82991D08(first, last, depth)`: the 12-byte records' introsort loop.
    port(0x8299_1D08, |c, g, game| { let (first, last, depth) = (c.r[3], c.r[4], c.r[5]); sfx20::introsort_records(c, g, game, first, last, depth) }, Returns::Nothing),
    // `sub_82991E78`: insertion sort of 12-byte records by their word `+4`.
    port(0x8299_1E78, |c, g, _| sounds::sort_records_by_key(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_82991EF8(first, middle, last)`: the 12-byte records' partial sort.
    port(0x8299_1EF8, |c, g, game| { let (first, middle, last) = (c.r[3], c.r[4], c.r[5]); sfx20::partial_sort_records(c, g, game, first, middle, last) }, Returns::Nothing),
    // `sub_82992068(first, top, len, hole, value)`: the 12-byte records' adjust_heap.
    port(0x8299_2068, |c, g, _| sfx20::adjust_heap_records(g, c.r[3], c.r[4], c.r[5], c.r[6], c.r[7]), Returns::Nothing),
    // `sub_82A3FB78`: close the registered thread handles (only the finished ones unless all).
    port(0x82A3_FB78, |c, g, game| { let all = c.r[3]; sfx14::close_finished(c, g, game, all) }, Returns::Nothing),
    // `sub_82A3FC08`: add a thread handle to the 24-slot table, or remove and close it.
    port(0x82A3_FC08, |c, g, game| { let (handle, add) = (c.r[3], c.r[4]); sfx14::thread_slot(c, g, game, handle, add) }, Returns::Nothing),
    // `sub_82A3FCF0`: make a handle the current thread's (TLS), registering it when asked.
    port(0x82A3_FCF0, |c, g, game| { let (handle, track) = (c.r[3], c.r[4]); sfx14::register_thread(c, g, game, handle, track) }, Returns::Nothing),
    // `sub_82A3FD78`: the current thread's handle (duplicated and registered on first use).
    port(0x82A3_FD78, |c, g, game| Ok(c.r[3] = sfx14::current_thread(c, g, game)?), Returns::D3),
    // `sub_82A3FF98`: wait on a condition (waiters, wake semaphore, gate).
    port(0x82A3_FF98, |c, g, game| sfx28::condition_wait(c, g, game), Returns::D3),
    // `sub_82A400F0`: signal a condition (one waiter or all).
    port(0x82A4_00F0, |c, g, game| sfx28::condition_signal(c, g, game), Returns::R3),
    // `sub_82A40300`: clear an event record (`+0x24` = 1), and with `flag` set it up by the import `sub_82F9CB64`.
    port(0x82A4_0300, |c, g, game| { let (raw, flag) = (c.r[3], c.r[4]); let this = raw as u32; g.set_u32(this.wrapping_add(0x20), 0)?; g.set_u8(this.wrapping_add(0x24), 1)?; for offset in [0, 8, 0x10, 0x18] { g.set_u64(this.wrapping_add(offset), 0)?; } if flag as u8 != 0 { let sp = (c.r[1] as u32).wrapping_sub(0x80); g.set_u32(this.wrapping_add(0x20), 0)?; g.set_u8(sp.wrapping_add(0x50), 1)?; g.set_u8(sp.wrapping_add(0x51), 0)?; call(c, g, game, 0x82F9_CB64, 0x80, &[raw, flag])?; } Ok(c.r[3] = raw) }, Returns::D3),
    // `sub_82A40368`: enter a counted lock, with a deadline.
    port(0x82A4_0368, |c, g, game| sounds::enter_until(c, g, game), Returns::D3),
    // `sub_82A40758`: settle posts against a semaphore's waiters (a leaf).
    port(0x82A4_0758, |c, g, game| sfx28::settle_semaphore(c, g, game), Returns::Nothing),
    // `sub_82A40930`: wait on a semaphore until a deadline.
    port(0x82A4_0930, |c, g, game| sfx28::semaphore_wait(c, g, game), Returns::D3),
    // `sub_82A40A60`: post a semaphore n times.
    port(0x82A4_0A60, |c, g, game| sfx28::semaphore_release(c, g, game), Returns::D3),
    // `sub_82A40BA8`: a thread object from the 24-slot pool, the thread allocator or the heap.
    port(0x82A4_0BA8, |c, g, game| sfx28::alloc_thread(c, g, game), Returns::D3),
    // `sub_82A40D10`: free a thread object (closing its handle).
    port(0x82A4_0D10, |c, g, game| sfx28::free_thread(c, g, game), Returns::Nothing),
    // `sub_82A40E18`: a thread object's entry routine.
    port(0x82A4_0E18, |c, g, game| sfx28::thread_start(c, g, game), Returns::R3),
    // `sub_82A40EF8`: create a named thread on a processor.
    port(0x82A4_0EF8, |c, g, game| sfx28::create_thread(c, g, game), Returns::R3),
    // `sub_82A418C8`: name a thread (debugger exception 0x406D1388).
    port(0x82A4_18C8, |c, g, game| sfx28::name_thread(c, g, game), Returns::Nothing),
    // `sub_82A78340`: pack the settings into the record `[this]` (r3 left holding it).
    port(0x82A7_8340, |c, g, _| { let (this, from) = (r(c, 3), r(c, 4)); sfx13::pack_settings(c, g, this, from) }, Returns::R3),
    // `sub_82A81E98(out, size, format, ...)`: variadic bounded format through `sub_82AEB3B0`; -1 for size 0.
    port(0x82A8_1E98, |c, g, game| sfx24::format_bounded(c, g, game), Returns::D3),
    port(0x82A8_1F00, |c, g, _| Ok(c.r[3] = u64::from(leaves::attach_archive(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_82A81FA8`: a block's header length.
    port(0x82A8_1FA8, |c, g, _| Ok(c.r[3] = u64::from(sounds::block_length(g, r(c, 3))?)), Returns::R3),
    // `sub_82A823E8`: look a key up in an archive's table.
    port(0x82A8_23E8, |c, g, game| { let (this, key, offset, size, stored, flag) = (r(c, 3), c.r[4], r(c, 5), r(c, 6), r(c, 7), r(c, 8)); Ok(c.r[3] = sounds::archive_find(c, g, game, this, key, offset, size, stored, flag)?) }, Returns::R3),
    // `sub_82A82708`: a table entry's value and size.
    port(0x82A8_2708, |c, g, game| sounds::table_entry_pair(c, g, game), Returns::Nothing),
    // `sub_82A82800(table, index, out)`: build an archive entry's "directory/name" path into a buffer.
    port(0x82A8_2800, |c, g, game| sounds::archive_path(c, g, game), Returns::D3),
    // `sub_82A828B8`: compare a stamp.
    port(0x82A8_28B8, |c, g, _| Ok(c.r[3] = leaves::compare_stamp(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82A828E0`: compare a 64-bit archive key.
    port(0x82A8_28E0, |c, g, _| Ok(c.r[3] = sounds::compare_key64(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82A82918` / `sub_82A81F00`: an archive's entry count; attach an archive header.
    port(0x82A8_2918, |c, g, _| Ok(c.r[3] = u64::from(leaves::archive_count(g, r(c, 3))?)), Returns::R3),
    // `sub_82A829B0`: an archive's kind from its magic.
    port(0x82A8_29B0, |c, g, _| Ok(c.r[3] = u64::from(leaves::archive_kind(g, r(c, 3))?)), Returns::R3),
    // `sub_82A82B30`: a block's version tag.
    port(0x82A8_2B30, |c, g, _| Ok(c.r[3] = sounds::block_version(g, r(c, 3), r(c, 4))?), Returns::R3),
    // `sub_82A82CF8`: a block's table by version.
    port(0x82A8_2CF8, |c, g, _| Ok(c.r[3] = sounds::block_table(g, r(c, 1), r(c, 3))?), Returns::R3),
    // `sub_82A877B0`: reset and free the timer at `+0x14`; answers 1.
    port(0x82A8_77B0, |c, g, game| sfx28::drop_timer(c, g, game), Returns::R3),
    // `sub_82A87CE8`: a new priority for a job, requeued when still listed.
    port(0x82A8_7CE8, |c, g, game| sfx28::set_job_priority(c, g, game), Returns::Nothing),
    // `sub_82A87E78`: wait for a job until its deadline; answers its result.
    port(0x82A8_7E78, |c, g, game| sfx28::wait_for_job(c, g, game), Returns::R3),
    // `sub_82A89238`: a performance-counter value in seconds (f1).
    port(0x82A8_9238, |c, g, game| sfx28::counter_seconds(c, g, game), Returns::F1),
    // `sub_82A89500`: start a job queue's worker thread.
    port(0x82A8_9500, |c, g, game| sfx28::start_worker(c, g, game), Returns::Nothing),
    // `sub_82A89620`: queue a job by priority and due time, then signal the worker.
    port(0x82A8_9620, |c, g, game| sfx28::queue_job(c, g, game), Returns::R3),
    // `sub_82A89A68`: wait on a queue's done semaphore while a job has no result.
    port(0x82A8_9A68, |c, g, game| sfx28::wait_job_done(c, g, game), Returns::Nothing),
    // `sub_82A89AC8`: a job queue's worker thread.
    port(0x82A8_9AC8, |c, g, game| sfx28::run_worker(c, g, game), Returns::R3),
    // `sub_82A89C68`: pick the job to run (a later-due one of the same priority may go first).
    port(0x82A8_9C68, |c, g, game| sfx28::pick_job(c, g, game), Returns::R3),
    // `sub_82A8AEB0`: reset a timer (release its reference, clear it).
    port(0x82A8_AEB0, |c, g, game| sfx28::reset_timer(c, g, game), Returns::Nothing),
    // `sub_82A8AF10`: the title's shared random generator.
    port(0x82A8_AF10, |c, g, _| Ok(c.r[3] = u64::from(crate::grain::rng::next(g)?)), Returns::R3),
    // `sub_82ABF4E0`: store r4 at `+0x24`.
    port(0x82AB_F4E0, |c, g, _| g.set_u32(r(c, 3).wrapping_add(0x24), r(c, 4)), Returns::Nothing),
    // `sub_82AD4850`: push an item onto a bucket's list.
    port(0x82AD_4850, |c, g, _| { leaves::push_item(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7))?; Ok(c.r[3] = 0) }, Returns::R3),
    port(0x82AD_6450, |c, g, _| Ok(c.r[3] = u64::from(spatial::child_holding(g, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    port(0x82AD_6530, |c, g, _| Ok(c.r[3] = u64::from(spatial::inside_loose(g, r(c, 3), r(c, 4))?)), Returns::R3),
    // `sub_82AD65D8`: split an octree child into a node and re-file its emitters.
    port(0x82AD_65D8, |c, g, _| spatial::split_child(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 1)), Returns::Nothing),
    // `sub_82AD6830`: insert an emitter into the octree.
    port(0x82AD_6830, |c, g, _| spatial::insert(g, r(c, 3), r(c, 4), r(c, 5), r(c, 1)), Returns::Nothing),
    // `sub_82AD6A08`: unlink an entry from its group chain, releasing an emptied group.
    port(0x82AD_6A08, |c, g, _| sounds::remove_entry(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_82AD6BA0(this, count, bounds)`: rebuild a spatial grid (cube bounds, row table); this.
    port(0x82AD_6BA0, |c, g, _| { let (this, count, bounds) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx19::rebuild_grid(c, g, this, count, bounds)?) }, Returns::D3),
    // `sub_82AD6D18` / `sub_82AD6450` / `sub_82AD6530`: the emitter octree's query step and box tests.
    port(0x82AD_6D18, |c, g, _| spatial::query_step(g, r(c, 3)), Returns::Nothing),
    // `sub_82AE8798`: fill with a repeated word.
    port(0x82AE_8798, |c, g, _| Ok(c.r[3] = u64::from(sounds::fill_pattern(g, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_82AE89B0`: `strcmp` on signed chars (1, 0 or -1).
    port(0x82AE_89B0, |c, g, _| Ok(c.r[3] = crt::strcmp_signed(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82AE8AF0`: copy a string upper-cased.
    port(0x82AE_8AF0, |c, g, _| sounds::copy_upper(g, r(c, 3), r(c, 4)), Returns::D3),
    // `sub_82AE8CB8(out, value)`: the decimal digits of a positive low word, highest first; the end.
    port(0x82AE_8CB8, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::decimal_digits(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AE8D28(out, value)`: the decimal digits of a positive signed 64-bit value, highest first; the end.
    port(0x82AE_8D28, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::decimal_digits_i64(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AE8DA8(out, value, base)`: the digits of an unsigned low word in `base`, highest first; the end.
    port(0x82AE_8DA8, |c, g, game| { let (out, value, base) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx20::digits_in_base(c, g, game, out, value, base)?) }, Returns::D3),
    // `sub_82AE8E10(out, value)`: the upper-case hex digits of the low word; the end.
    port(0x82AE_8E10, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::hex_digits_upper(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AE8E68(out, value)`: the lower-case hex digits of the low word; the end.
    port(0x82AE_8E68, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::hex_digits_lower(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AE9408(value, out, base)`: the low word as text (signed in base 10); `out`.
    port(0x82AE_9408, |c, g, game| { let (value, out, base) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx20::int_to_text(c, g, game, value, out, base)?) }, Returns::D3),
    // `sub_82AE94F0(value, out)`: a signed 64-bit value as decimal text; `out`.
    port(0x82AE_94F0, |c, g, game| { let (value, out) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::i64_to_text(c, g, game, value, out)?) }, Returns::D3),
    // `sub_82AE95C0`: bounded string copy with one terminator.
    port(0x82AE_95C0, |c, g, _| sounds::copy_bounded(g, r(c, 3), r(c, 4), r(c, 5)), Returns::D3),
    // `sub_82AE9930`: split a double into a decimal mantissa and exponent.
    port(0x82AE_9930, |c, g, _| { let (mantissa, exponent) = (r(c, 4), r(c, 5)); sounds::decimal_split(c, g, mantissa, exponent) }, Returns::Nothing),
    // `sub_82AE9A88(cursor_at, -, carry, place, depth_at)`: the decimal digits of f1 through a cursor; the cursor after.
    port(0x82AE_9A88, |c, g, game| { let (cursor_at, carry, place, depth_at) = (c.r[3], c.r[5], c.r[6], c.r[7]); Ok(c.r[3] = sfx20::fraction_digits(c, g, game, cursor_at, carry, place, depth_at)?) }, Returns::D3),
    // `sub_82AE9BF0(out, -, precision)`: f1 in fixed point; the end.
    port(0x82AE_9BF0, |c, g, game| { let (out, precision) = (c.r[3], c.r[5]); Ok(c.r[3] = sfx20::fixed_text(c, g, game, out, precision)?) }, Returns::D3),
    // `sub_82AE9DC8(out, -, precision)`: f1 as d.ddde<exponent> (r3 is the last callee's).
    port(0x82AE_9DC8, |c, g, game| { let (out, precision) = (c.r[3], c.r[5]); Ok(c.r[3] = sfx20::exponent_text_lower(c, g, game, out, precision)?) }, Returns::Nothing),
    // `sub_82AE9E58(out, -, precision)`: f1 as d.dddE<exponent> (r3 is the last callee's).
    port(0x82AE_9E58, |c, g, game| { let (out, precision) = (c.r[3], c.r[5]); Ok(c.r[3] = sfx20::exponent_text_upper(c, g, game, out, precision)?) }, Returns::Nothing),
    // `sub_82AE9EE8(out, -, precision, upper)`: f1 as %g (r3 is the last callee's or the end).
    port(0x82AE_9EE8, |c, g, game| { let (out, precision, upper) = (c.r[3], c.r[5], c.r[6]); Ok(c.r[3] = sfx20::general_text(c, g, game, out, precision, upper)?) }, Returns::Nothing),
    // `sub_82AEA008`: the bounded formatter's flag character.
    port(0x82AE_A008, |c, g, _| sounds::format_flag(c, g), Returns::D3),
    // `sub_82AEA0A0`: the bounded formatter's width.
    port(0x82AE_A0A0, |c, g, _| sounds::format_width(c, g), Returns::D3),
    // `sub_82AEA108`: the bounded formatter's precision.
    port(0x82AE_A108, |c, g, _| sounds::format_precision(c, g), Returns::D3),
    // `sub_82AEA180`: the bounded formatter's `%s` without a width.
    port(0x82AE_A180, |c, g, _| sounds::output_text_unpadded(c, g), Returns::D3),
    // `sub_82AEA2A0`: the bounded formatter's padded `%s`.
    port(0x82AE_A2A0, |c, g, _| sounds::output_text(c, g), Returns::D3),
    // `sub_82AEA438`: the bounded formatter's right-aligned `%s`.
    port(0x82AE_A438, |c, g, _| sounds::output_text_right(c, g), Returns::D3),
    // `sub_82AEA9D0(out, value)`: the decimal digits of an unsigned 64-bit value, highest first; the end.
    port(0x82AE_A9D0, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::decimal_digits_u64(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AEAA48(value, out)`: an unsigned 64-bit value as decimal text; `out`.
    port(0x82AE_AA48, |c, g, game| { let (value, out) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::u64_to_text(c, g, game, value, out)?) }, Returns::D3),
    // `sub_82AEAAA8(out, value)`: the upper-case hex digits of all 64 bits; the end.
    port(0x82AE_AAA8, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::hex_digits_upper_u64(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AEAB08(out, value)`: the lower-case hex digits of all 64 bits; the end.
    port(0x82AE_AB08, |c, g, game| { let (out, value) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::hex_digits_lower_u64(c, g, game, out, value)?) }, Returns::D3),
    // `sub_82AEABB0(out, size, format, ...)`: bounded snprintf (r3 is the formatter's, or -1).
    port(0x82AE_ABB0, |c, g, game| { Ok(c.r[3] = sfx20::bounded_printf(c, g, game)?) }, Returns::Nothing),
    // `sub_82AEB3B0(out, size, format, list, limit)`: the bounded formatter; the count or -1.
    port(0x82AE_B3B0, |c, g, game| { let (out, size, format, list, limit) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7]); Ok(c.r[3] = sfx20::bounded_format(c, g, game, out, size, format, list, limit)?) }, Returns::D3),
    // `sub_82AED480`: a forward copy.
    port(0x82AE_D480, |c, g, _| sounds::copy_forward(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_82B0E8F0`: the table word at or below `x`.
    port(0x82B0_E8F0, |c, g, _| Ok(c.r[3] = sounds::table_floor(g, r(c, 3))?), Returns::D3),
    // `sub_82B0E938`: the table word at or above `x`, and `+8` = it times `+0`, rounded up.
    port(0x82B0_E938, |c, g, _| Ok(c.r[3] = sounds::scale_to_table(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82B0E9E0`: the table word at or above `x / [+0]`, and `+8` scaled back.
    port(0x82B0_E9E0, |c, g, _| Ok(c.r[3] = sounds::scale_from_table(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82B0EAB0`: the prime rehash policy's need-rehash test.
    port(0x82B0_EAB0, |c, g, _| sounds::need_rehash(g, r(c, 3), r(c, 4), c.r[5], c.r[6].wrapping_add(c.r[7])), Returns::D3),
    // `sub_82B0EBF0`: a tree node's in-order predecessor.
    port(0x82B0_EBF0, |c, g, _| Ok(c.r[3] = sounds::tree_previous(g, c.r[3])?), Returns::D3),
    // `sub_82B0EC60`: a tree node's in-order successor.
    port(0x82B0_EC60, |c, g, _| Ok(c.r[3] = sounds::tree_next(g, r(c, 3))?), Returns::D3),
    // `sub_82B0ECE0`: rotate a tree node down to the `+4` side of its `+0` child.
    port(0x82B0_ECE0, |c, g, _| sounds::rotate(c, g, 0, 4), Returns::D3),
    // `sub_82B0ED60`: rotate a tree node down to the `+0` side of its `+4` child.
    port(0x82B0_ED60, |c, g, _| sounds::rotate(c, g, 4, 0), Returns::D3),
    // `sub_82B0EDE0`: red-black tree insert and rebalance.
    port(0x82B0_EDE0, |c, g, game| sounds::insert_rebalance(c, g, game), Returns::Nothing),
    // `sub_82B0EF70`: EASTL `RBTreeErase(node, anchor)`: unlink and rebalance.
    port(0x82B0_EF70, |c, g, game| { let (node, anchor) = (r(c, 3), r(c, 4)); sfx13::tree_erase(c, g, game, node, anchor) }, Returns::Nothing),
    // `sub_82B13AE8`: a scoped lock: `[this]` = `lock`, entered and counted (`+0x1C`) when there is one.
    port(0x82B1_3AE8, |c, g, game| { let (raw, lock_raw) = (c.r[3], c.r[4]); let lock = lock_raw as u32; g.set_u32(raw as u32, lock)?; if lock != 0 { call(c, g, game, 0x82F9_CB44, 0x70, &[lock_raw])?; let n = g.u32(lock.wrapping_add(0x1C))?.wrapping_add(1); g.set_u32(lock.wrapping_add(0x1C), n)?; } Ok(c.r[3] = raw) }, Returns::D3),
    // `sub_82B13B40`: an allocation's block size: `size + 0xB` to 8 bytes, at least 0x10.
    port(0x82B1_3B40, |c, _, _| { let v = r(c, 3).wrapping_add(0xB); Ok(c.r[3] = if v > 0x10 { u64::from(v & !7) } else { 0x10 }) }, Returns::D3),
    // `sub_82B13B58`: `this - [this]`.
    port(0x82B1_3B58, |c, g, _| Ok(c.r[3] = c.r[3].wrapping_sub(u64::from(g.u32(r(c, 3))?))), Returns::D3),
    // `sub_82B13B68`: bit 0 of `[this + 4]`.
    port(0x82B1_3B68, |c, g, _| Ok(c.r[3] = u64::from(g.u32(r(c, 3).wrapping_add(4))? & 1)), Returns::D3),
    // `sub_82B13B78`: a lock with a cleared count (`+0x1C`), set up by the import `sub_82F9CBD4(this, 10)`; 0 for no lock.
    port(0x82B1_3B78, |c, g, game| { let raw = c.r[3]; let this = raw as u32; if this == 0 { c.r[3] = 0; return Ok(()); } g.set_u32(this.wrapping_add(0x1C), 0)?; call(c, g, game, 0x82F9_CBD4, 0x60, &[raw, 0xA])?; Ok(c.r[3] = raw) }, Returns::D3),
    // `sub_82B13BD8`: enter the lock at `this` and raise the count at `+0x1C`; the new count.
    port(0x82B1_3BD8, |c, g, game| { let raw = c.r[3]; let this = raw as u32; call(c, g, game, 0x82F9_CB44, 0x60, &[raw])?; let count = u64::from(g.u32(this.wrapping_add(0x1C))?) + 1; g.set_u32(this.wrapping_add(0x1C), count as u32)?; Ok(c.r[3] = count) }, Returns::D3),
    // `sub_82B13C10`: drop the count at `+0x1C` and leave the lock at `this`; the new count.
    port(0x82B1_3C10, |c, g, game| { let raw = c.r[3]; let this = raw as u32; let count = u64::from(g.u32(this.wrapping_add(0x1C))?).wrapping_sub(1); g.set_u32(this.wrapping_add(0x1C), count as u32)?; call(c, g, game, 0x82F9_CB54, 0x60, &[raw])?; Ok(c.r[3] = count) }, Returns::D3),
    // `sub_82B13E68(this, base, size, flag)`: construct the general allocator; this.
    port(0x82B1_3E68, |c, g, game| { let (this, base, size, flag) = (c.r[3], c.r[4], c.r[5], c.r[6]); Ok(c.r[3] = sfx20::construct_allocator(c, g, game, this, base, size, flag)?) }, Returns::D3),
    // `sub_82B13FF8(this, base, size, c, d, e, f)`: the general allocator's init; 1.
    port(0x82B1_3FF8, |c, g, game| { let (this, base, size, p3, p4, p5, p6) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7], c.r[8], c.r[9]); Ok(c.r[3] = sfx20::init_allocator(c, g, game, this, base, size, p3, p4, p5, p6)?) }, Returns::D3),
    // `sub_82B14388(this, value, option)`: set a general allocator option (13-entry jump table).
    port(0x82B1_4388, |c, g, game| { let (this, value, option) = (c.r[3], c.r[4], c.r[5]); sfx20::set_allocator_option(c, g, game, this, value, option) }, Returns::Nothing),
    // `sub_82B145C8`: a heap block size's bin (0x38.. by 64, 512, 4K, 32K, 256K steps, 0x7E past them).
    port(0x82B1_45C8, |c, _, _| { c.r[3] = u64::from(sounds::size_bin(r(c, 3))); Ok(()) }, Returns::D3),
    // `sub_82B14630`: choose the heap's current block.
    port(0x82B1_4630, |c, g, _| { let heap = r(c, 3); sounds::choose_current_block(c, g, heap) }, Returns::Nothing),
    // `sub_82B14708`: whether a block is a heap region's end marker.
    port(0x82B1_4708, |c, g, _| Ok(c.r[3] = sounds::is_region_end(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82B14778`: make `node` the heap's current block.
    port(0x82B1_4778, |c, g, _| sounds::set_current_block(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_82B15688(this)`: general allocator abort hook: debug-print its message and a fixed text, then trap.
    port(0x82B1_5688, |c, g, game| sfx24::allocator_abort(c, g, game), Returns::Nothing),
    // `sub_82B165B0`: link a free heap block into its size bin.
    port(0x82B1_65B0, |c, g, _| sounds::bin_free_block(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_82B16688`: carve an aligned allocation out of a free heap block.
    port(0x82B1_6688, |c, g, _| Ok(c.r[3] = sounds::carve_aligned(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6), r(c, 7), r(c, 8), r(c, 9))?), Returns::D3),
    // `sub_82B16790`: split a free heap block for an allocation.
    port(0x82B1_6790, |c, g, _| sounds::split_free_block(g, r(c, 3), r(c, 4), r(c, 5), r(c, 6)), Returns::Nothing),
    // `sub_82B16810`: free the chunk under the heap lock at +0x4E4 (when there is one).
    port(0x82B1_6810, |c, g, game| { let (heap, block) = (c.r[3], c.r[4]); sfx17::locked_free(c, g, game, heap, block) }, Returns::Nothing),
    // `sub_82B16878`: free a chunk: fast bin, mapped release, or merged into the top or the unsorted list (a trim check at 64 KB).
    port(0x82B1_6878, |c, g, game| { let (heap, block) = (c.r[3], c.r[4]); sfx17::free_block(c, g, game, heap, block) }, Returns::Nothing),
    // `sub_82B17040(this)`: consolidate the general allocator's fast bins.
    port(0x82B1_7040, |c, g, game| { let this = c.r[3]; sfx20::consolidate(c, g, game, this) }, Returns::Nothing),
    // `sub_82B172D8`: a heap block's size (`[block - 4]` to 8 bytes, top bit clear) under the heap's lock (`+0x4E4`, counted at `+0x1C`).
    port(0x82B1_72D8, |c, g, game| { const FRAME: u32 = 0x70; let (heap, block) = (r(c, 3), r(c, 4)); let lock = g.u32(heap.wrapping_add(0x4E4))?; if lock != 0 { call(c, g, game, 0x82F9_CB44, FRAME, &[u64::from(lock)])?; let n = g.u32(lock.wrapping_add(0x1C))?.wrapping_add(1); g.set_u32(lock.wrapping_add(0x1C), n)?; } let size = g.u32(block.wrapping_sub(4))? & 0x7FFF_FFF8; if lock != 0 { let n = g.u32(lock.wrapping_add(0x1C))?.wrapping_sub(1); g.set_u32(lock.wrapping_add(0x1C), n)?; call(c, g, game, 0x82F9_CB54, FRAME, &[u64::from(lock)])?; } Ok(c.r[3] = u64::from(size)) }, Returns::D3),
    // `sub_82B17478`: unlink `this` from its list (`+0x18` previous, `+0x1C` next).
    port(0x82B1_7478, |c, g, _| { let this = r(c, 3); let prev = g.u32(this.wrapping_add(0x18))?; let next = g.u32(this.wrapping_add(0x1C))?; g.set_u32(prev.wrapping_add(0x1C), next)?; let next = g.u32(this.wrapping_add(0x1C))?; let prev = g.u32(this.wrapping_add(0x18))?; g.set_u32(next.wrapping_add(0x18), prev) }, Returns::Nothing),
    // `sub_82B17498(this, base, size, c, d, e, f)`: add memory to the general allocator; 1 or 0.
    port(0x82B1_7498, |c, g, game| { let (this, base, size, p3, p4, p5, p6) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7], c.r[8], c.r[9]); Ok(c.r[3] = sfx20::add_core(c, g, game, this, base, size, p3, p4, p5, p6)?) }, Returns::D3),
    // `sub_82B17688(this, size)`: a new segment for the general allocator; its first chunk or 0.
    port(0x82B1_7688, |c, g, game| { let (this, size) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::allocate_core(c, g, game, this, size)?) }, Returns::D3),
    // `sub_82B17828(context, item, force)`: run a queued item when it is ready or forced; 1 when run.
    port(0x82B1_7828, |c, g, game| sounds::run_queued_item(c, g, game), Returns::D3),
    // `sub_82B178D8`: release the finished items (unlink, run, relink on failure) under the heap lock; the size released.
    port(0x82B1_78D8, |c, g, game| { let heap = c.r[3]; Ok(c.r[3] = sfx16::release_finished(c, g, game, heap)?) }, Returns::R3),
    // `sub_82B17A40`: a new heap region.
    port(0x82B1_7A40, |c, g, game| sounds::new_region(c, g, game), Returns::D3),
    // `sub_82B17B40`: a heap's page allocation (`VirtualAlloc(0, size, 0x3000 or 0x103000, 4)`), the size into `out` on success.
    port(0x82B1_7B40, |c, g, game| { let (heap, size, out) = (r(c, 3), c.r[4], r(c, 5)); let kind = if g.u8(heap.wrapping_add(0x498))? != 0 { 0x10_3000 } else { 0x3000 }; let base = call(c, g, game, 0x82EE_21F8, 0x70, &[0, size, kind, 4])?; if base as u32 != 0 && out != 0 { g.set_u32(out, size as u32)?; } Ok(c.r[3] = base) }, Returns::D3),
    // `sub_82B19418(text)`: general allocator message hook: debug-print `text` when set.
    port(0x82B1_9418, |c, g, game| sfx24::print_message(c, g, game), Returns::Nothing),
    // `sub_82B1BF98`: tear a voice down.
    port(0x82B1_BF98, |c, g, game| { let this = r(c, 3); objects::voice_teardown(c, g, game, this) }, Returns::Nothing),
    // `sub_82B1C150`: unlink a live voice from both lists and tear it down.
    port(0x82B1_C150, |c, g, game| { let this = r(c, 3); objects::retire_voice(c, g, game, this) }, Returns::D3),
    // `sub_82B1D7F8`: `[r4 + 0x10]` = 1.
    port(0x82B1_D7F8, |c, g, _| g.set_u32(r(c, 4).wrapping_add(0x10), 1), Returns::Nothing),
    // `sub_82B1DC00`: release a bank's scheduler entry by key (also a mixer command).
    port(0x82B1_DC00, |c, g, _| Ok(c.r[3] = crate::scheduler::release_by_key(g, r(c, 3))?), Returns::R3),
    // `sub_82B1DCD0`: stop an instance by id; -10 when there is none.
    port(0x82B1_DCD0, |c, g, game| { let id = r(c, 3); let status = sfx4::stop_instance(c, g, game, id)?; Ok(c.r[3] = status) }, Returns::D3),
    // `sub_82B1DE78`: 1 when no grain player carries the id.
    port(0x82B1_DE78, |c, g, game| { let id = c.r[3]; objects::id_unused(c, g, game, id) }, Returns::D3),
    // `sub_82B1E3F8(this, flags)`: reset to the base vtable and free with bit 0 of `flags`; returns `this`.
    port(0x82B1_E3F8, |c, g, game| sounds::release_base_object(c, g, game), Returns::D3),
    // `sub_82B1E458`: release a grain player's graph and free the player.
    port(0x82B1_E458, |c, g, game| sounds::destroy_grain_player(c, g, game), Returns::Nothing),
    // `sub_82B370E8`: expand a speaker layout's parameter blocks.
    port(0x82B3_70E8, |c, g, _| crate::layout::expand_layout(g, r(c, 3)), Returns::Nothing),
    // `sub_82B46260`: a class parameter's default slots.
    port(0x82B4_6260, |c, g, _| crate::classes::class_defaults(g, r(c, 3), r(c, 4), r(c, 5)), Returns::Nothing),
    // `sub_82B476C0(pool)`: the "StreamPool Release" process: wait for reads, then close and free the pool or cancel its reads.
    port(0x82B4_76C0, |c, g, game| sfx27::release_pool_step(c, g, game), Returns::Nothing),
    // `sub_82B47910`: allocate and build an item block (count entries with their items), linked at 0x830BDEDC.
    port(0x82B4_7910, |c, g, game| boot::make_item_block(c, g, game), Returns::D3),
    // `sub_82B47DA8`: begin releasing the stream pool `[this+4]` (stop hooks, the release process registered); 8.
    port(0x82B4_7DA8, |c, g, game| sfx27::begin_pool_release(c, g, game), Returns::R3),
    // `sub_82B489D0`: detach a scheduler instance.
    port(0x82B4_89D0, |c, g, _| Ok(c.r[3] = crate::scheduler::detach_instance(g, c.r[3], r(c, 4))?), Returns::D3),
    // `sub_82B48F28(this, keep_linked)`: release a stream: stop its sounds, unlink it, free it.
    port(0x82B4_8F28, |c, g, game| sfx27::release_stream(c, g, game), Returns::Nothing),
    // `sub_82B49238`: release the stream `[this+4]` (`sub_82B48F28(stream, 0)`); 8.
    port(0x82B4_9238, |c, g, game| sfx27::release_held_stream(c, g, game), Returns::R3),
    // `sub_82B49438`: take a stream out of its owner's active list; 1 when it was there.
    port(0x82B4_9438, |c, g, game| sfx27::drop_active_stream(c, g, game), Returns::R3),
    // `sub_82B61BB8`: `blr`.
    port(0x82B6_1BB8, |_, _, _| Ok(()), Returns::Nothing),
    // `sub_82B69B08`: a vault collection by class and key.
    port(0x82B6_9B08, |c, g, game| Ok(c.r[3] = u64::from(leaves::collection_of(g, game, c.r[3], c.r[4])?)), Returns::R3),
    // `sub_82B69B68`: the name id of a string, lowercased.
    port(0x82B6_9B68, |c, g, _| Ok(c.r[3] = objects::lower_name_id(g, r(c, 3))?), Returns::D3),
    // `sub_82B69C58`: assign a counted instance reference; returns `this`.
    port(0x82B6_9C58, |c, g, game| { let (this, source) = (c.r[3], r(c, 4)); sfx6::assign_instance(c, g, game, this as u32, source)?; Ok(c.r[3] = this) }, Returns::D3),
    // `sub_82B69CE8`: resolve a reference's collection.
    port(0x82B6_9CE8, |c, g, game| Ok(c.r[3] = u64::from(leaves::resolve(g, game, r(c, 3))?)), Returns::R3),
    // `sub_82B6CC78`: a counted instance reference.
    port(0x82B6_CC78, |c, g, _| leaves::instance_ref(g, r(c, 3), r(c, 4)), Returns::R3),
    // `sub_82B6CCD8`: an instance reference from an Attrib reference.
    port(0x82B6_CCD8, |c, g, game| leaves::instance_from_reference(g, game, r(c, 3), r(c, 4)), Returns::D3),
    // `sub_82B6CDF8`: a field's view through a bound slot.
    port(0x82B6_CDF8, |c, g, game| { let (out, slot, key) = (r(c, 3), r(c, 4), c.r[5]); Ok(c.r[3] = u64::from(sounds::field_list(c, g, game, out, slot, key)?)) }, Returns::R3),
    // `sub_82B6D050`: a stale reference moves to its parent collection.
    port(0x82B6_D050, |c, g, _| leaves::rebind_to_parent(g, r(c, 3)), Returns::Nothing),
    // `sub_82B6D218`: point an instance reference at a collection.
    port(0x82B6_D218, |c, g, _| objects::assign_collection(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_82B6D740`: where a field entry's value lives.
    port(0x82B6_D740, |c, g, _| Ok(c.r[3] = u64::from(sounds::field_entry_address(g, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_82B6D848`: an Attrib node's element count.
    port(0x82B6_D848, |c, g, _| Ok(c.r[3] = u64::from(leaves::node_count(g, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_82B72358`: a field's view under the class lock.
    port(0x82B7_2358, |c, g, game| { let (out, collection, holder, key) = (r(c, 3), r(c, 4), r(c, 5), c.r[6]); Ok(c.r[3] = u64::from(sounds::field_view(c, g, game, out, collection, holder, key)?)) }, Returns::R3),
    // `sub_82B73AC0`: the engine's 64-bit name id (`lookup8` hash64) of `len` bytes.
    port(0x82B7_3AC0, |c, g, _| { let (at, len) = (r(c, 3), r(c, 4)); c.r[3] = skate_audio_formats::hash::name_id(g.span(at, len as usize)?); Ok(()) }, Returns::D3),
    // `sub_82B92160`: construct an EventSys::MemoryPool (free queue, element block, every element queued).
    port(0x82B9_2160, |c, g, game| boot::construct_event_pool(c, g, game), Returns::D3),
    // `sub_82B92288(pool, size)`: EventSys::MemoryPool allocation (small cell or heap block, totals and peaks).
    port(0x82B9_2288, |c, g, game| sounds::pool_alloc(c, g, game), Returns::D3),
    // `sub_82B92440`: free an event-system block to its pool or the heap.
    port(0x82B9_2440, |c, g, game| sounds::free_event_block(c, g, game), Returns::Nothing),
    // `sub_82B92510`: handle one message (parents first).
    port(0x82B9_2510, |c, g, game| { let queue = r(c, 3); c.r[3] = sounds::pump_one(c, g, game, queue)?; Ok(()) }, Returns::R3),
    // `sub_82B925F8`: start the event system (pool, ten queues, formatter handlers, Hermes).
    port(0x82B9_25F8, |c, g, game| boot::start_event_system(c, g, game), Returns::D3),
    // `sub_82B92808(index)`: clear a pool's counter, or pools 0 to 9 for a negative index.
    port(0x82B9_2808, |c, g, game| sounds::clear_pool_counter(c, g, game), Returns::Nothing),
    // `sub_82B92890`: drain a message queue.
    port(0x82B9_2890, |c, g, game| { let index = c.r[3]; c.r[3] = sounds::pump_queue(c, g, game, index)?; Ok(()) }, Returns::R3),
    // `sub_82B92900`: allocate from the pool entry, count it, queue it; the payload past 0x10.
    port(0x82B9_2900, |c, g, game| { let (size, index) = (c.r[3], r(c, 4)); Ok(c.r[3] = sfx16::tracked_alloc(c, g, game, size, index)?) }, Returns::R3),
    // `sub_82B92A08(count, dictionary)`: create the EventSequencer's dictionary, data map vector and list.
    port(0x82B9_2A08, |c, g, game| sfx24::init_event_sequencer(c, g, game), Returns::Nothing),
    // `sub_82B92B98(key, length)`: Bob Jenkins' lookup2 hash (initval 0xABCDEF00), 64-bit registers as the original.
    port(0x82B9_2B98, |c, g, _| Ok(c.r[3] = sounds::lookup2_hash(g, r(c, 3), c.r[4])?), Returns::D3),
    // `sub_82B92E50`: a hashed name (0, or the hash of a non-empty text); `this` back.
    port(0x82B9_2E50, |c, g, game| { let (this, text) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx15::hashed_name(c, g, game, this, text)?) }, Returns::D3),
    // `sub_82B931E0(a, b)`: append a pair to the global vector at 0x83036F80.
    port(0x82B9_31E0, |c, g, game| sounds::push_global_pair(c, g, game), Returns::Nothing),
    // `sub_82B93250`: register the formatter's extension handlers once and sort them.
    port(0x82B9_3250, |c, g, game| boot::register_format_handlers(c, g, game), Returns::D3),
    // `sub_82B93678`: destructor: notify with `+0x14` (`sub_82B93960` on `+0x10`) between the two vtables.
    port(0x82B9_3678, |c, g, game| { let this_raw = c.r[3]; let this = this_raw as u32; let value = g.u32(this.wrapping_add(0x14))?; let slot = (c.r[1] as u32).wrapping_sub(0x70).wrapping_add(0x50); g.set_u32(this, 0x8231_D1E8)?; g.set_u32(slot, value)?; call(c, g, game, 0x82B9_3960, 0x70, &[this_raw.wrapping_add(0x10), u64::from(slot)])?; g.set_u32(this, 0x822F_9B1C)?; c.r[3] = this_raw; Ok(()) }, Returns::D3),
    // `sub_82B936D0`: the Morton code of two words.
    port(0x82B9_36D0, |c, g, _| Ok(c.r[3] = sounds::morton(g, r(c, 3), r(c, 4))?), Returns::D3),
    // `sub_82B93830`: the value of a 64-bit key in an open-addressed table, or 0.
    port(0x82B9_3830, |c, g, _| Ok(c.r[3] = sounds::value_of_key(g, r(c, 3), c.r[4])?), Returns::D3),
    // `sub_82B938D8`: store [word_at] at +4 and make a tracked copy of the object (vtable 0x8231D1E8).
    port(0x82B9_38D8, |c, g, game| { let (this, word_at, index) = (c.r[3], r(c, 4), c.r[5]); Ok(c.r[3] = sfx17::tracked_copy(c, g, game, this, word_at, index)?) }, Returns::D3),
    // `sub_82B93960`: store a value and notify the listeners keyed by it.
    port(0x82B9_3960, |c, g, game| sounds::notify_listeners(c, g, game), Returns::Nothing),
    // `sub_82B93A30(event, key)`: schedule an event on its player's port vector in the sequencer.
    port(0x82B9_3A30, |c, g, game| sounds::schedule_event(c, g, game), Returns::R3),
    // `sub_82B93BF0(player)`: retire an event player from the sequencer map, freeing its port vector when emptied.
    port(0x82B9_3BF0, |c, g, game| sounds::retire_event_player(c, g, game), Returns::Nothing),
    // `sub_82B93E68(table, index)`: remove an open-addressing slot; its value or 0.
    port(0x82B9_3E68, |c, g, game| { let (table, index) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::remove_slot(c, g, game, table, index)?) }, Returns::D3),
    // `sub_82B93F78`: a 64-bit key's slot in an open-addressed table.
    port(0x82B9_3F78, |c, g, _| Ok(c.r[3] = sounds::slot_of_key(g, r(c, 3), c.r[4])?), Returns::D3),
    // `sub_82B94040(table, key, value)`: insert a 64-bit key into an open-addressing table; 0 when present.
    port(0x82B9_4040, |c, g, game| { let (table, key, value) = (r(c, 3), c.r[4], r(c, 5)); let inserted = sounds::table_insert(c, g, game, table, key, value)?; Ok(c.r[3] = inserted) }, Returns::D3),
    // `sub_82B94170(table, slots)`: rebuild an open-addressing table until its longest probe is short.
    port(0x82B9_4170, |c, g, game| { let (table, slots) = (r(c, 3), r(c, 4)); sounds::table_rebuild(c, g, game, table, slots) }, Returns::Nothing),
    // `sub_82B94298`: remove from a ring of 16-byte slots; the moved-from slot, or -1.
    port(0x82B9_4298, |c, g, _| Ok(c.r[3] = u64::from(sfx14::ring_remove(g, r(c, 3), r(c, 4), r(c, 5))?)), Returns::R3),
    // `sub_82B944B8(vector, n)`: reserve n 8-byte entries in an EventSequencer vector.
    port(0x82B9_44B8, |c, g, game| sfx24::reserve_events(c, g, game), Returns::Nothing),
    // `sub_82B945D0(vector, count)`: reserve room for `count` 0x34-byte events.
    port(0x82B9_45D0, |c, g, game| sounds::reserve_events(c, g, game), Returns::Nothing),
    // `sub_82B94700(map, key)`: the value slot for a u32 key, inserting a zeroed one when absent.
    port(0x82B9_4700, |c, g, game| sounds::map_value(c, g, game), Returns::R3),
    // `sub_82B94840(at, value)`: insert an 8-byte pair into the formatter's pair vector at 0x83036F80.
    port(0x82B9_4840, |c, g, game| sfx24::insert_pair(c, g, game), Returns::Nothing),
    // `sub_82B94998`: sort 8-byte pairs by their first word (eastl sort).
    port(0x82B9_4998, |c, g, game| boot::sort_pairs(c, g, game), Returns::D3),
    // `sub_82B94A78(vector, pos, value)`: insert a 0x34-byte event (EASTL `DoInsertValue`).
    port(0x82B9_4A78, |c, g, game| sounds::insert_event(c, g, game), Returns::Nothing),
    // `sub_82B94D68`: the pair sort introsort loop.
    port(0x82B9_4D68, |c, g, game| boot::introsort_pairs(c, g, game), Returns::D3),
    // `sub_82B94EA0`: the pair sort insertion sort.
    port(0x82B9_4EA0, |c, g, _| boot::insertion_sort_pairs(c, g), Returns::D3),
    // `sub_82B94F08(out, map, hint, value)`: insert into a u32-keyed map with an iterator hint.
    port(0x82B9_4F08, |c, g, game| sounds::map_insert_hint(c, g, game), Returns::D3),
    // `sub_82B94FE8`: the pair sort partial sort (heap select, then sort the heap).
    port(0x82B9_4FE8, |c, g, game| boot::partial_sort_pairs(c, g, game), Returns::D3),
    // `sub_82B95118`: insert a key into the unique tree; (node, inserted) into `out`, `out` back.
    port(0x82B9_5118, |c, g, game| Ok(c.r[3] = sfx15::insert_unique(c, g, game)?), Returns::D3),
    // `sub_82B95218(out, tree, parent, value, to_left)`: EASTL rbtree insert of a 24-byte event value.
    port(0x82B9_5218, |c, g, game| sounds::insert_event_node(c, g, game), Returns::D3),
    // `sub_82B952E0`: the pair sort heap adjust.
    port(0x82B9_52E0, |c, g, _| boot::adjust_heap_pairs(c, g), Returns::D3),
    // `sub_82BD0818(this, entry)`: whether the entry's database is in this's map; 1 or 0.
    port(0x82BD_0818, |c, g, game| { let (this, entry) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx20::has_database(c, g, game, this, entry)?) }, Returns::D3),
    // `sub_82C0F2A8`: construct a board set; `this` back.
    port(0x82C0_F2A8, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx15::construct_board_set(c, g, game, this)?) }, Returns::D3),
    // `sub_82C10D90`: free a hash table's bucket chains to the board allocator.
    port(0x82C1_0D90, |c, g, game| sounds::free_board_buckets(c, g, game), Returns::Nothing),
    // `sub_82C11340`: free a circular list's 12-byte nodes to the board allocator `+0xD20`.
    port(0x82C1_1340, |c, g, game| sounds::free_board_list(c, g, game, 0xD20, 0xC, 0x80), Returns::Nothing),
    // `sub_82C11668`: `std::partial_sort` of unsigned words.
    port(0x82C1_1668, |c, g, _| sounds::partial_sort(c, g), Returns::Nothing),
    // `sub_82C11770`: `std::_Adjust_heap` on unsigned words.
    port(0x82C1_1770, |c, g, _| sounds::adjust_heap(g, r(c, 3), r(c, 4) as i32, r(c, 5) as i32, r(c, 6) as i32, r(c, 7)), Returns::Nothing),
    // `sub_82C5B998(this)`: drop the entries' ids from the id table, free the entries, `+0`/`+8` = -1.
    port(0x82C5_B998, |c, g, game| sounds::drop_ids(c, g, game), Returns::Nothing),
    // `sub_82C5BC40`: reset the object for its owner and bind its two channels (sub_82C5C318).
    port(0x82C5_BC40, |c, g, game| boot::reset_channels(c, g, game), Returns::D3),
    // `sub_82C5C1C0(this)`: reset both banks and their id lists.
    port(0x82C5_C1C0, |c, g, game| sounds::reset_banks(c, g, game), Returns::Nothing),
    // `sub_82C5C318`: bind a speech channel to its voice style (stereo, 6-channel, distance-based patch).
    port(0x82C5_C318, |c, g, game| boot::bind_voice_style(c, g, game), Returns::D3),
    // `sub_82C5CC90`: one channel's start, delay and voice restarts.
    port(0x82C5_CC90, |c, g, game| { let (this, index, dt) = (r(c, 3), c.r[4], c.f[1]); sounds::tick_channel_state(c, g, game, this, index, dt) }, Returns::Nothing),
    // `sub_82C5CE20(this, out)`: the best-scoring of the two banks.
    port(0x82C5_CE20, |c, g, game| sounds::best_bank(c, g, game), Returns::D3),
    // `sub_82C5CEF0(this, index)`: refresh speech voice `index`'s effect modules from its voice object (or defaults), under the module lock.
    port(0x82C5_CEF0, |c, g, game| sfx6::refresh_speech_voice(c, g, game), Returns::Nothing),
    // `sub_82C5D938`: hand a module object its single under the module lock; 1 when the second value reads 1.0.
    port(0x82C5_D938, |c, g, game| { let (this, index) = (r(c, 3), c.r[4]); let done = sfx6::set_module_single(c, g, game, this, index)?; Ok(c.r[3] = u64::from(done)) }, Returns::R3),
    // `sub_82C5DA88(this, desc, index, flag)`: look up speech line `[desc]` in its bank and start or post it.
    port(0x82C5_DA88, |c, g, game| sfx6::begin_speech_line(c, g, game), Returns::R3),
    // `sub_82C5DC80(this, value, number, second, first, desc, index)`: make a speech voice object and post its 'SnP1' start.
    port(0x82C5_DC80, |c, g, game| sfx6::start_speech_voice(c, g, game), Returns::R3),
    // `sub_82C5DFD8(this, value, number, second, first, index)`: post a speech line's parameters to the 'SnP1' object.
    port(0x82C5_DFD8, |c, g, game| sfx6::post_speech_params(c, g, game), Returns::D3),
    // `sub_82C5E1D8`: stop a speech line.
    port(0x82C5_E1D8, |c, g, game| { let (object, index) = (r(c, 3), r(c, 4)); sounds::stop_speech_voice(c, g, game, object, index) }, Returns::Nothing),
    // `sub_82C5E2D8(this, index)`: voice `index`'s effect chain, made once.
    port(0x82C5_E2D8, |c, g, game| { let (this, index) = (c.r[3], c.r[4]); sfx19::make_effect_chain(c, g, game, this, index) }, Returns::Nothing),
    // `sub_82C5E668(this, index)`: hand the 'Sen0' object a null pointer and release the held module.
    port(0x82C5_E668, |c, g, game| sfx6::drop_module_pointer(c, g, game), Returns::Nothing),
    // `sub_82C5E7C8(this, index)`: post a single to the 'SnP1' module's object; 1 when its result reads nonzero.
    port(0x82C5_E7C8, |c, g, game| sfx6::post_module_single(c, g, game), Returns::D3),
    // `sub_82C5E908(this, index)`: post a double and a single to the 'SnP1' module's object, clear the pending byte.
    port(0x82C5_E908, |c, g, game| sfx6::post_module_pair(c, g, game), Returns::Nothing),
    // `sub_82C5EA50(output, channel)`: under the sound lock, post the 'Sen0' parameters with the channel to the output.
    port(0x82C5_EA50, |c, g, game| sfx24::set_output_channel(c, g, game), Returns::Nothing),
    // `sub_82C5EBC0`: the speech messages' allocation hook (sub_828AAC28 with "SpeechAlloc").
    port(0x82C5_EBC0, |c, g, game| boot::speech_alloc(c, g, game), Returns::D3),
    // `sub_82C5EBD8`: the speech messages' free hook (the current heap's virtual 0xC).
    port(0x82C5_EBD8, |c, g, game| boot::speech_free(c, g, game), Returns::D3),
    // `sub_82C5EC20`: set up the speech system (instances, Spch items, message system, speech bank).
    port(0x82C5_EC20, |c, g, game| boot::set_up_speech(c, g, game), Returns::D3),
    // `sub_82C5EE18(this)`: shut the speech banks and the message-voice state down.
    port(0x82C5_EE18, |c, g, game| sounds::shut_speech_banks(c, g, game), Returns::Nothing),
    // `sub_82C5EFF8(this)`: release the two bank objects under the lock, then free `this`.
    port(0x82C5_EFF8, |c, g, game| sounds::free_banked(c, g, game), Returns::D3),
    // `sub_82C5F0D8`: the three channel sets' ticks, cancels and plays.
    port(0x82C5_F0D8, |c, g, game| { let (this, dt) = (r(c, 3), c.f[1]); sounds::tick_channel_sets(c, g, game, this, dt) }, Returns::Nothing),
    // `sub_82C5F1F8(this, index)`: stops the playing voices of slot block `index` (void).
    port(0x82C5_F1F8, |c, g, game| boot::stop_slot_voices(c, g, game), Returns::Nothing),
    // `sub_82C5F310(request)`: the message read hook: queue the read request, then 1.
    port(0x82C5_F310, |c, g, game| sfx24::read_hook(c, g, game), Returns::R3),
    // `sub_82C5F338(request)`: append a 36-byte read request to the matching stream entry.
    port(0x82C5_F338, |c, g, game| sfx24::queue_read_request(c, g, game), Returns::Nothing),
    // `sub_82D09530(this)`: construct two lists and a critical section; this.
    port(0x82D0_9530, |c, g, game| { let this = c.r[3]; Ok(c.r[3] = sfx20::construct_locked_lists(c, g, game, this)?) }, Returns::D3),
    // `sub_82D0B660`: `this + 8`.
    port(0x82D0_B660, |c, _, _| Ok(c.r[3] = c.r[3].wrapping_add(8)), Returns::D3),
    // `sub_82D140F0(out, instance)`: `out` refers to the field 0x24491BF00316AA45 of `[instance]`; out.
    port(0x82D1_40F0, |c, g, game| boot::instance_of_field(c, g, game), Returns::D3),
    // `sub_82D14160`: bind `this` from the collection of key 0x8876E0B556740E36 (`sub_82B69B08`, `sub_82B6CC78`, `sub_82D141D0`).
    port(0x82D1_4160, |c, g, game| { const FRAME: u32 = 0x70; let this = c.r[3]; let binding = (c.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50); let reference = call(c, g, game, 0x82B6_9B08, FRAME, &[0x8876_E0B5_5674_0E36])?; call(c, g, game, 0x82B6_CC78, FRAME, &[u64::from(binding), reference])?; call(c, g, game, 0x82D1_41D0, FRAME, &[this, u64::from(binding)])?; let bound = g.u32(binding)?; if bound != 0 { call(c, g, game, 0x82B6_9978, FRAME, &[u64::from(bound)])?; } Ok(c.r[3] = this) }, Returns::D3),
    // `sub_82D141D0`: bind to the reference in a field of a bound collection.
    port(0x82D1_41D0, |c, g, game| sounds::bind_from_field(c, g, game), Returns::D3),
    // `sub_82D15AC0`: the open flag from the pending 0x0A000003 notification.
    port(0x82D1_5AC0, |c, g, game| { let this = r(c, 3); let open = sounds::notified_open(c, g, game, this)?; Ok(c.r[3] = u64::from(open)) }, Returns::R3),
    // `sub_82D2D908`: a value floored to a hundred, 0..=700.
    port(0x82D2_D908, |c, _, _| Ok(c.r[3] = u64::from(leaves::hundreds_tier(r(c, 3)))), Returns::R3),
    // `sub_82D5DAD8(out, tree, key)`: find a 64-bit key in an EASTL map (the node or the anchor to `out`).
    port(0x82D5_DAD8, |c, g, game| sfx24::map_find_u64(c, g, game), Returns::D3),
    // `sub_82DA1570`: remove listed pairs from five tables.
    port(0x82DA_1570, |c, g, _| leaves::remove_pairs(g, r(c, 3), r(c, 4)), Returns::Nothing),
    // `sub_82DA4E98`: an id's name.
    port(0x82DA_4E98, |c, g, _| Ok(c.r[3] = u64::from(leaves::id_name(g, r(c, 3))?)), Returns::R3),
    // `sub_82DD8BC8(this, a, b, indices, base)`: the event tree keeps the indices its slot 4 accepts.
    port(0x82DD_8BC8, |c, g, game| sfx26::event_tree_filter(c, g, game), Returns::Nothing),
    // `sub_82DF4950(this, flags)`: that object's base deleting destructor (vtable 0x823295F8).
    port(0x82DF_4950, |c, g, game| sfx26::object_c738_base_delete(c, g, game), Returns::D3),
    // `sub_82E185E8`: free a circular list's nodes and empty it.
    port(0x82E1_85E8, |c, g, game| sounds::clear_list(c, g, game), Returns::Nothing),
    // `sub_82E18A98`: rehash a table into a new bucket array.
    port(0x82E1_8A98, |c, g, game| { let (this, buckets) = (r(c, 3), r(c, 4)); sounds::rehash(c, g, game, this, buckets) }, Returns::Nothing),
    port(0x82E1_F0A8, |c, g, game| objects::tail_virtual(c, g, game, 0x1C), Returns::D3),
    // `sub_82EA9DC8(this)`: a tail call to virtual 8 of `[this+4]`.
    port(0x82EA_9DC8, |c, g, game| { let inner = g.u32(r(c, 3).wrapping_add(4))?; let function = g.u32(g.u32(inner)?.wrapping_add(8))?; call(c, g, game, function, 0, &[u64::from(inner)])?; Ok(()) }, Returns::Nothing),
    // `sub_82EBF918(_, size, .., out)`: stream read-size callback: 1 with `[out]` = 0x800 for size >= 0x800, else 0.
    port(0x82EB_F918, |c, g, game| sfx24::sector_read_size(c, g, game), Returns::R3),
    // `sub_82EBF938(stream, bytes)`: the stream consumes buffered bytes (low-water callback, mark).
    port(0x82EB_F938, |c, g, game| sfx26::stream_consume(c, g, game), Returns::Nothing),
    // `sub_82EBFB40(stream, request)`: a request leaves the queue for the free list.
    port(0x82EB_FB40, |c, g, _| sfx26::stream_retire_request(c, g), Returns::Nothing),
    // `sub_82EC05C0(this, count, base, size, chunk, flag)`: construct the stream manager 'STRM'; this.
    port(0x82EC_05C0, |c, g, game| { let (this, count, base, size, chunk, flag) = (c.r[3], c.r[4], c.r[5], c.r[6], c.r[7], c.r[8]); Ok(c.r[3] = sfx19::construct_stream_manager(c, g, game, this, count, base, size, chunk, flag)?) }, Returns::D3),
    // `sub_82EC08B8(stream)`: the stream's lists freed, its bookkeeping cleared.
    port(0x82EC_08B8, |c, g, game| sfx26::stream_free_lists(c, g, game), Returns::Nothing),
    // `sub_82EC0A10`: allocate and build a filesystem manager item; returns its +0x38.
    port(0x82EC_0A10, |c, g, game| boot::make_file_manager_item(c, g, game), Returns::D3),
    // `sub_82EC0B60(player)`: the stream player releases its stream (stop, wait, close job, free).
    port(0x82EC_0B60, |c, g, game| sfx26::stream_release(c, g, game), Returns::Nothing),
    // `sub_82EC0FE0(player, id)`: a stream request cancelled.
    port(0x82EC_0FE0, |c, g, game| sfx26::stream_cancel(c, g, game), Returns::Nothing),
    // `sub_82EC1180(player)`: the stream stops (requests cancelled and retired, jobs marked).
    port(0x82EC_1180, |c, g, game| sfx26::stream_stop(c, g, game), Returns::Nothing),
    // `sub_82EDE320(out)`: QueryPerformanceCounter: the time base to `*out`; 1.
    port(0x82ED_E320, |c, g, game| boot::performance_counter(c, g, game), Returns::D3),
    // `sub_82EDE948()`: 1 when `[[0x82FAB2E4]+4]` succeeds, else record its status as the last error and 0.
    port(0x82ED_E948, |c, g, game| { let function = g.u32(g.u32(0x82FA_B2E4)?.wrapping_add(4))?; let status = call(c, g, game, function, 0x60, &[])?; if (status as u32 as i32) < 0 { call(c, g, game, 0x82EE_6260, 0x60, &[])?; c.r[3] = 0; } else { c.r[3] = 1; } Ok(()) }, Returns::D3),
    // `sub_82EDEA68`: an overlapped's error: no overlapped → GetLastError(); still pending (0x3E5) → 0x3E4; else its `+0x18`.
    port(0x82ED_EA68, |c, g, game| { let x = r(c, 3); c.r[3] = if x == 0 { call(c, g, game, 0x82EE_1B68, 0, &[0x3E4])? } else if g.u32(x)? == 0x3E5 { 0x3E4 } else { u64::from(g.u32(x.wrapping_add(0x18))?) }; Ok(()) }, Returns::D3),
    // `sub_82EDF0B0(out)`: GetSystemTimeAsFileTime, a tail branch to the kernel import stub at 0x82F9D054.
    port(0x82ED_F0B0, |c, g, game| call(c, g, game, 0x82F9_D054, 0, &[]).map(drop), Returns::Nothing),
    // `sub_82EDF460` memcpy and `sub_82EE5E80` memset; both return the destination.
    port(0x82ED_F460, |c, g, _| mem::memcpy(g, r(c, 3), r(c, 4), u64::from(r(c, 5))), Returns::R3),
    // `sub_82EDF758`: `VirtualFree(address, size, type)`: MEM_RELEASE with a size is STATUS_INVALID_PARAMETER; else the import `sub_82F9D0E4(&address, &size, type, 0)` on the caller's home slots; 1, or 0 with the last error set.
    port(0x82ED_F758, |c, g, game| { const FRAME: u32 = 0x60; let sp = (c.r[1] as u32).wrapping_sub(FRAME); let (base, size) = (sp.wrapping_add(0x74), sp.wrapping_add(0x7C)); g.set_u32(base, r(c, 3))?; g.set_u32(size, r(c, 4))?; let status = if r(c, 5) & 0x8000 != 0 && r(c, 4) != 0 { 0xFFFF_FFFF_C000_000D } else { c.r[6] = 0; call(c, g, game, 0x82F9_D0E4, FRAME, &[u64::from(base), u64::from(size)])? }; c.r[3] = if status as i32 >= 0 { 1 } else { call(c, g, game, 0x82EE_6260, FRAME, &[status])?; 0 }; Ok(()) }, Returns::D3),
    // `sub_82EDF800`: drop the first argument and tail-call `sub_82EE21F8`.
    port(0x82ED_F800, |c, g, game| { let (a, b, d, e) = (c.r[4], c.r[5], c.r[6], c.r[7]); Ok(c.r[3] = call(c, g, game, 0x82EE_21F8, 0, &[a, b, d, e])?) }, Returns::D3),
    // `sub_82EDF818`: `GlobalMemoryStatus(out)`.
    port(0x82ED_F818, |c, g, game| { let out = r(c, 3); sounds::memory_status(c, g, game, out) }, Returns::Nothing),
    // `sub_82EDFD98`: `ReadFile`.
    port(0x82ED_FD98, |c, g, game| sounds::read_file(c, g, game), Returns::D3),
    // `sub_82EDFEC0`: WaitForSingleObject (`r5 = 0`, then `sub_82EE7880`).
    port(0x82ED_FEC0, |c, g, game| { let (handle, ms) = (c.r[3], c.r[4]); c.r[5] = 0; objects::wait_object(c, g, game, handle, ms, 0) }, Returns::D3),
    // `sub_82EDFF50`: ReleaseMutex.
    port(0x82ED_FF50, |c, g, game| { let handle = c.r[3]; objects::release_mutex(c, g, game, handle) }, Returns::D3),
    // `sub_82EDFF90(file, low, high, method)`: SetFilePointer through the kernel table at `[0x82FAB2E4]`.
    port(0x82ED_FF90, |c, g, game| sounds::set_file_pointer(c, g, game), Returns::D3),
    // `sub_82EE02B0`: word `+0x10` of the kernel variable imported at `0x8200063C`.
    port(0x82EE_02B0, |c, g, _| Ok(c.r[3] = u64::from(g.u32(g.u32(0x8200_063C)?.wrapping_add(0x10))?)), Returns::D3),
    // `sub_82EE1B68`: GetLastError (a branch to `sub_82EE6298`).
    port(0x82EE_1B68, |c, g, _| crt::last_error(c, g), Returns::D3),
    // `sub_82EE1ED0(thread, priority)`: `SetThreadPriority`.
    port(0x82EE_1ED0, |c, g, game| sfx26::set_thread_priority(c, g, game), Returns::R3),
    // `sub_82EE1FD0`: GetExitCodeThread (1, or 0 with the last error set).
    port(0x82EE_1FD0, |c, g, game| { let code = r(c, 4); Ok(c.r[3] = sfx15::exit_code_thread(c, g, game, code)?) }, Returns::R3),
    // `sub_82EE2060(thread, processor)`: the thread's ideal processor; the previous one or -1.
    port(0x82EE_2060, |c, g, game| sfx26::set_thread_processor(c, g, game), Returns::D3),
    // `sub_82EE21A8(thread)`: `ResumeThread`; the previous suspend count or -1.
    port(0x82EE_21A8, |c, g, game| sfx26::resume_thread(c, g, game), Returns::D3),
    // `sub_82EE21E8`: `CreateThread`.
    port(0x82EE_21E8, |c, g, game| sfx26::create_thread(c, g, game), Returns::R3),
    // `sub_82EE21F8`: the import `sub_82F9D224(&a, &b, ..., 0)` on the caller's home slots; `a` back, or 0 with the last error set.
    port(0x82EE_21F8, |c, g, game| { const FRAME: u32 = 0x60; let sp = (c.r[1] as u32).wrapping_sub(FRAME); let (base, size) = (sp.wrapping_add(0x74), sp.wrapping_add(0x7C)); g.set_u32(base, r(c, 3))?; c.r[7] = 0; g.set_u32(size, r(c, 4))?; let status = call(c, g, game, 0x82F9_D224, FRAME, &[u64::from(base), u64::from(size)])?; c.r[3] = if status as i32 >= 0 { u64::from(g.u32(base)?) } else { call(c, g, game, 0x82EE_6260, FRAME, &[status])?; 0 }; Ok(()) }, Returns::D3),
    // `sub_82EE24A8(ms, alertable)`: SleepEx; 0xC0 when woken for I/O completion, else 0.
    port(0x82EE_24A8, |c, g, game| sfx24::sleep_alertable(c, g, game), Returns::D3),
    // `sub_82EE24E0`: `Sleep(ms)` = `SleepEx(ms, 0)`.
    port(0x82EE_24E0, |c, g, game| { let ms = c.r[3]; Ok(c.r[3] = call(c, g, game, 0x82EE_E988, 0, &[ms, 0])?) }, Returns::D3),
    // `sub_82EE24E8`: an ANSI string for `x` (import `sub_82F9CFC4` on a zeroed frame block), its buffer back (`sub_82EEEA88`).
    port(0x82EE_24E8, |c, g, game| { const FRAME: u32 = 0x60; let x = c.r[3]; let s = (c.r[1] as u32).wrapping_sub(FRAME).wrapping_add(0x50); g.set_u16(s, 0)?; g.set_u16(s.wrapping_add(2), 0)?; g.set_u32(s.wrapping_add(4), 0)?; call(c, g, game, 0x82F9_CFC4, FRAME, &[u64::from(s), x])?; Ok(c.r[3] = call(c, g, game, 0x82EE_EA88, FRAME, &[u64::from(s)])?) }, Returns::D3),
    // `sub_82EE2528`: a physical allocation; a null result sets the last error to 8.
    port(0x82EE_2528, |c, g, game| sounds::physical_alloc(c, g, game), Returns::D3),
    // `sub_82EE25B0`: tail call of the import `sub_82F9CDB4(0, x)`.
    port(0x82EE_25B0, |c, g, game| { let x = c.r[3]; Ok(c.r[3] = call(c, g, game, 0x82F9_CDB4, 0, &[0, x])?) }, Returns::D3),
    // `sub_82EE25C8`: GetCurrentThreadId.
    port(0x82EE_25C8, |c, g, _| crt::thread_id(c, g), Returns::D3),
    // `sub_82EE25D8`: CreateSemaphoreA (the handle, or 0 with the last error set).
    port(0x82EE_25D8, |c, g, game| Ok(c.r[3] = sfx15::create_semaphore(c, g, game)?), Returns::R3),
    // `sub_82EE2670`: ReleaseSemaphore (1, or 0 with the last error set).
    port(0x82EE_2670, |c, g, game| Ok(c.r[3] = sfx15::release_semaphore(c, g, game)?), Returns::R3),
    // `sub_82EE26A8(code, flags, count, arguments)`: `RaiseException`.
    port(0x82EE_26A8, |c, g, game| sfx26::raise_exception(c, g, game), Returns::Nothing),
    // `sub_82EE2728`: an import that reports success (1) or sets the last error from its status (0).
    port(0x82EE_2728, |c, g, game| { let (a, b, d) = (c.r[4], c.r[6], c.r[9]); let status = call(c, g, game, 0x82F9_D334, 0x60, &[a, b, d])?; c.r[3] = if status as i32 >= 0 { 1 } else { call(c, g, game, 0x82EE_6260, 0x60, &[status])?; 0 }; Ok(()) }, Returns::D3),
    // `sub_82EE2770`: `SwitchToThread`.
    port(0x82EE_2770, |c, g, game| sfx26::switch_to_thread(c, g, game), Returns::R3),
    // `sub_82EE28B8`: a 16-byte cell from a virtual-memory pool.
    port(0x82EE_28B8, |c, g, game| sounds::pool_cell(c, g, game), Returns::D3),
    // `sub_82EE2A90`: give an address range back to the sorted free list.
    port(0x82EE_2A90, |c, g, game| sounds::free_range(c, g, game), Returns::Nothing),
    // `sub_82EE2BB0`: allocate from a physical sub-heap (the first fitting free block); the address or 0.
    port(0x82EE_2BB0, |c, g, game| Ok(c.r[3] = sfx15::sub_heap_alloc(c, g, game)?), Returns::D3),
    // `sub_82EE2E40`: merge a free VM heap block with its free neighbours; returns the merged block.
    port(0x82EE_2E40, |c, g, game| sfx13::merge_free(c, g, game), Returns::R3),
    // `sub_82EE3248`: return units of a heap block to the free lists.
    port(0x82EE_3248, |c, g, _| sounds::free_units(g, r(c, 3), r(c, 4), c.r[5]), Returns::Nothing),
    // `sub_82EE3900`: a debug-heap block's user size.
    port(0x82EE_3900, |c, g, game| sounds::debug_block_size(c, g, game), Returns::D3),
    // `sub_82EE39A8`: open a VM heap segment in its header block (commit the first cell if needed); 1, or 0 when it cannot.
    port(0x82EE_39A8, |c, g, game| sfx13::open_segment(c, g, game), Returns::R3),
    // `sub_82EE3B10`: allocate from the physical heap's segments, growing it by a new segment when allowed.
    port(0x82EE_3B10, |c, g, game| { let (heap, size) = (c.r[3], c.r[4]); Ok(c.r[3] = sfx16::heap_alloc_grow(c, g, game, heap, size)?) }, Returns::R3),
    // `sub_82EE3D50`: free units, decommitting the whole pages inside them unless the heap keeps its memory.
    port(0x82EE_3D50, |c, g, game| sfx13::decommit_units(c, g, game), Returns::Nothing),
    // `sub_82EE4688`: RtlAllocateHeap (free lists, bitmap, big list, growth, virtual blocks, split).
    port(0x82EE_4688, |c, g, game| { let (heap, flags, size) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx17::heap_alloc(c, g, game, heap, flags, size)?) }, Returns::R3),
    // `sub_82EE4F50`: RtlFreeHeap (virtual release, merge, free lists, decommit).
    port(0x82EE_4F50, |c, g, game| { let (heap, flags, block) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx17::heap_free(c, g, game, heap, flags, block)?) }, Returns::R3),
    // `sub_82EE5B28`: the runtime word at `0x830EF7FC`.
    port(0x82EE_5B28, |c, g, _| Ok(c.r[3] = u64::from(g.u32(0x830E_F7FC)?)), Returns::D3),
    port(0x82EE_5E80, |c, g, _| mem::memset(g, r(c, 3), c.r[4] as u8, u64::from(r(c, 5))), Returns::R3),
    // `sub_82EE6248`: SetLastError.
    port(0x82EE_6248, |c, g, _| crt::set_last_error(c, g), Returns::Nothing),
    // `sub_82EE6260`: SetLastError from an NT status.
    port(0x82EE_6260, |c, g, game| { let status = c.r[3]; objects::set_last_error(c, g, game, status) }, Returns::D3),
    // `sub_82EE6298`: GetLastError.
    port(0x82EE_6298, |c, g, _| crt::last_error(c, g), Returns::D3),
    // `sub_82EE63B0`: SetLastError (a branch to `sub_82EE6248`).
    port(0x82EE_63B0, |c, g, _| crt::set_last_error(c, g), Returns::Nothing),
    // `sub_82EE63B8`: a tail branch to `sub_82EE6260` (set the last error from a status).
    port(0x82EE_63B8, |c, g, game| { let status = c.r[3]; objects::set_last_error(c, g, game, status) }, Returns::D3),
    // `sub_82EE7678(attach)`: the thread attach/detach notifications.
    port(0x82EE_7678, |c, g, game| sfx26::notify_threads(c, g, game), Returns::Nothing),
    // `sub_82EE76E0(node, add)`: link a thread-notify node last on the list 0x82FAB30C, or unlink it.
    port(0x82EE_76E0, |c, g, game| { let (node, add) = (r(c, 3), r(c, 4)); crt::thread_notify(c, g, game, node, add) }, Returns::Nothing),
    // `sub_82EE7880`: WaitForSingleObjectEx.
    port(0x82EE_7880, |c, g, game| { let (handle, ms, alertable) = (c.r[3], c.r[4], c.r[5]); objects::wait_object(c, g, game, handle, ms, alertable) }, Returns::D3),
    // `sub_82EE78E8`: the import `sub_82F9CFC4(a, b)`, then `this` = {-4, a, 0x80}.
    port(0x82EE_78E8, |c, g, game| { let (raw, a, b) = (c.r[3], c.r[4], c.r[5]); let this = raw as u32; call(c, g, game, 0x82F9_CFC4, 0x70, &[a, b])?; g.set_u32(this.wrapping_add(4), a as u32)?; g.set_u32(this, 0xFFFF_FFFC)?; g.set_u32(this.wrapping_add(8), 0x80)?; Ok(c.r[3] = raw) }, Returns::D3),
    // `sub_82EEE988`: `SleepEx(ms, alertable)`.
    port(0x82EE_E988, |c, g, game| { let (ms, alertable) = (c.r[3], c.r[4]); sounds::sleep_ex(c, g, game, ms, alertable) }, Returns::D3),
    // `sub_82EEEA18`: `CreateThread`'s inner form (`ExCreateThread` with the thread thunk).
    port(0x82EE_EA18, |c, g, game| sfx26::create_thread_ex(c, g, game), Returns::R3),
    // `sub_82EEEA88`: r3 = `[p + 4]`, r4 = `[p].h`, then the trap `sub_82EEF1B0` (warns, continues).
    port(0x82EE_EA88, |c, g, _| { let p = r(c, 3); let half = g.u16(p)?; let word = g.u32(p.wrapping_add(4))?; c.r[4] = u64::from(half); Ok(c.r[3] = u64::from(word)) }, Returns::D3),
    // `sub_82EEEA98`: milliseconds to a relative kernel time.
    port(0x82EE_EA98, |c, g, _| Ok(c.r[3] = leaves::relative_time(g, c.r[3], c.r[4])?), Returns::R3),
    // `sub_82EEF128(start, parameter)`: the thread thunk.
    port(0x82EE_F128, |c, g, game| sfx26::thread_thunk(c, g, game), Returns::Nothing),
    // `sub_82EEF1B0`: `DbgBreakPoint()`: a trap, which warns and continues.
    port(0x82EE_F1B0, |_, _, _| Ok(()), Returns::Nothing),
    // `sub_82F36648(heap, size, tracker)`: allocate from a heap's function or the process heap, tracking the size.
    port(0x82F3_6648, |c, g, game| crt::heap_alloc_tracked(c, g, game), Returns::R3),
    // `sub_82F367C8(heap, out, size, tracker)`: an aligned tracked allocation; `out` takes the raw block.
    port(0x82F3_67C8, |c, g, game| crt::aligned_alloc(c, g, game), Returns::R3),
    // `sub_82F36888(heap, list, bytes, tracker)`: allocate a block with a trailer linking it onto a block list.
    port(0x82F3_6888, |c, g, game| crt::queue_alloc_block(c, g, game), Returns::R3),
    // `sub_82F36A58(queue)`: grow the queue's node pool; returns the first new node.
    port(0x82F3_6A58, |c, g, game| crt::queue_grow_pool(c, g, game), Returns::R3),
    // `sub_82F36C08`: create a lock-free queue (allocator record, semaphores, node pool, dummy node).
    port(0x82F3_6C08, |c, g, game| boot::create_queue(c, g, game), Returns::D3),
    // `sub_82F37038(initial, max, waitable, counted, context, align, alloc, free, extra)`: create a lock-free queue with extra bytes.
    port(0x82F3_7038, |c, g, game| sfx24::create_queue_extra(c, g, game), Returns::D3),
    // `sub_82F37480(queue, value)`: push a value onto the lock-free queue; 1, or 0 without a node.
    port(0x82F3_7480, |c, g, game| crt::queue_push(c, g, game), Returns::D3),
    // `sub_82F37748(queue, value, context, wait, spin, timeout, extra)`: push onto the lock-free queue, waiting for a free node.
    port(0x82F3_7748, |c, g, game| crt::queue_push_wait(c, g, game), Returns::R3),
    // `sub_82F37BC0`: lock-free queue pop (0, or 0x102 when empty).
    port(0x82F3_7BC0, |c, g, game| { let (queue, out) = (r(c, 3), r(c, 4)); c.r[3] = crt::queue_pop(c, g, game, queue, out)?; Ok(()) }, Returns::R3),
    // `sub_82F37D78(queue, out, context, wait, spin, timeout, extra)`: pop from the lock-free queue, waiting while it is empty.
    port(0x82F3_7D78, |c, g, game| crt::queue_pop_wait(c, g, game), Returns::R3),
    // `sub_82F37F48(queue, position)`: push onto a checked 'LfQu' queue as an HRESULT.
    port(0x82F3_7F48, |c, g, game| crt::queue_push_checked(c, g, game), Returns::R3),
    // `sub_82F38050`: create a lock-free queue from its attributes into [out]; returns an HRESULT.
    port(0x82F3_8050, |c, g, game| boot::create_queue_from_attributes(c, g, game), Returns::D3),
    // `sub_82F38280`: checked lock-free queue pop as an HRESULT.
    port(0x82F3_8280, |c, g, game| { let (queue, out) = (r(c, 3), r(c, 4)); c.r[3] = crt::queue_pop_checked(c, g, game, queue, out)?; Ok(()) }, Returns::R3),
    // `sub_82F38388()`: a semaphore (count 0, max 0x7FFFFFFF), tail call of `sub_82EE25D8`.
    port(0x82F3_8388, |c, g, game| sfx24::new_semaphore(c, g, game), Returns::R3),
    // `sub_82F383A0(handle)`: CloseHandle, tail call of `sub_82EDE948`.
    port(0x82F3_83A0, |c, g, game| sfx24::close_handle(c, g, game), Returns::D3),
    // `sub_82F383A8(semaphore, count)`: release a semaphore; 0, or the last error as an HRESULT.
    port(0x82F3_83A8, |c, g, game| crt::release_semaphore(c, g, game), Returns::D3),
    // `sub_82F38400`: wait on a handle; a zero timeout is `WAIT_TIMEOUT` (0x102) and a positive error becomes its HRESULT.
    port(0x82F3_8400, |c, g, game| { let (handle, ms) = (c.r[3], c.r[4]); c.r[3] = if ms as u32 == 0 { 0x102 } else { let result = call(c, g, game, 0x82EE_7880, 0x60, &[handle, ms])?; if result as i32 > 0 { (result & 0xFFFF) | 0x8007_0000 } else { result } }; Ok(()) }, Returns::D3),
    // `sub_82F4D0B0`: a XAM request (import `sub_82F9D8C4`, message 0x7001A) and its Win32 result.
    port(0x82F4_D0B0, |c, g, game| sounds::xam_request(c, g, game), Returns::D3),
    // `sub_82F4D348`: a pending XAM request.
    port(0x82F4_D348, |c, g, game| sounds::pending_xam_request(c, g, game), Returns::D3),
    // `sub_82F4D978`: -1 when `sub_82F4D870` fails, else 0.
    port(0x82F4_D978, |c, g, game| { let x = c.r[3]; Ok(c.r[3] = crt::failed_to_minus_one(c, g, game, x)?) }, Returns::D3),
    // `sub_82F4DC60`: `memmove(dst, src, n)`; r3 ends as `dst`.
    port(0x82F4_DC60, |c, g, _| mem::memmove(g, r(c, 3), r(c, 4), u64::from(r(c, 5))), Returns::D3),
    // `sub_82F4DD20`: the runtime's sprintf.
    port(0x82F4_DD20, |c, g, game| Ok(c.r[3] = crt::sprintf(c, g, game)?), Returns::R3),
    // `sub_82F4DE08`: `tolower` for ASCII.
    port(0x82F4_DE08, |c, _, _| Ok(if (0x41..=0x5A).contains(&(c.r[3] as u32 as i32)) { c.r[3] = c.r[3].wrapping_add(0x20) }), Returns::D3),
    // `sub_82F4DE20`: `strncpy`.
    port(0x82F4_DE20, |c, g, _| leaves::strncpy(g, r(c, 3), r(c, 4), r(c, 5)), Returns::R3),
    // `sub_82F4DE80`: `floor`.
    port(0x82F4_DE80, |c, g, _| Ok(c.f[1] = crate::mathlib::floor(g, c.f[1])?), Returns::F1),
    // `sub_82F4DEC0(s)`: atoi: `strtol(s, 0, 10)` (`sub_82F53178(s, 0, 10, 0)`).
    port(0x82F4_DEC0, |c, g, game| { let s = c.r[3]; call(c, g, game, 0x82F5_3178, 0, &[s, 0, 10, 0]).map(drop) }, Returns::D3),
    // `sub_82F4DED0` / `sub_82F4DFB0`: the image's sine and cosine.
    port(0x82F4_DED0, |c, g, _| Ok(c.f[1] = crate::mathlib::Trig::sine(&mut crate::mathlib::Image, g, c.f[1])?), Returns::F1),
    port(0x82F4_DFB0, |c, g, _| Ok(c.f[1] = crate::mathlib::Trig::cosine(&mut crate::mathlib::Image, g, c.f[1])?), Returns::F1),
    // `sub_82F4E948`: `ceil(x)`.
    port(0x82F4_E948, |c, g, _| Ok(c.f[1] = crate::mathlib::ceil(g, c.f[1])?), Returns::F1),
    // `sub_82F4E990`: the runtime printf.
    port(0x82F4_E990, |c, g, game| sfx22::printf(c, g, game), Returns::R3),
    // `sub_82F4EA98`: 1 when `[0x82FB58E8]` with bit 0 set is `[0x8306639C]`.
    port(0x82F4_EA98, |c, g, _| Ok(c.r[3] = u64::from((g.u32(0x82FB_58E8)? | 1) == g.u32(0x8306_639C)?)), Returns::R3),
    // `sub_82F4EAF0`: rand().
    port(0x82F4_EAF0, |c, g, game| crt::rand(c, g, game), Returns::D3),
    // `sub_82F4EB30`: _vsprintf_l.
    port(0x82F4_EB30, |c, g, game| sfx22::vsprintf(c, g, game), Returns::R3),
    // `sub_82F4EBE8`: vsprintf.
    port(0x82F4_EBE8, |c, g, game| sfx22::vsprintf_no_locale(c, g, game), Returns::R3),
    // `sub_82F4EFD8(out)`: the C runtime's _time64.
    port(0x82F4_EFD8, |c, g, game| sounds::time64(c, g, game), Returns::D3),
    // `sub_82F4FBF0(out, size, format, locale, args)`: _vsnprintf_l into a string stream; the count or -1.
    port(0x82F4_FBF0, |c, g, game| sfx24::vsnprintf_l(c, g, game), Returns::R3),
    // `sub_82F4FCE0(out, size, format, args)`: _vsnprintf, tail call of `sub_82F4FBF0` with locale 0.
    port(0x82F4_FCE0, |c, g, game| sfx24::vsnprintf(c, g, game), Returns::R3),
    // `sub_82F501C8`: _flush.
    port(0x82F5_01C8, |c, g, game| sfx22::flush(c, g, game), Returns::D3),
    // `sub_82F51D20`: _amsg_exit: banner, message, then the exit hook with 255.
    port(0x82F5_1D20, |c, g, game| { let code = c.r[3]; sfx16::amsg_exit(c, g, game, code) }, Returns::Nothing),
    // `sub_82F51D68()`: tail to the import stub 0x82F9CE04 with 0.
    port(0x82F5_1D68, |c, g, game| call(c, g, game, 0x82F9_CE04, 0, &[0]).map(drop), Returns::D3),
    // `sub_82F51D80(begin, end)`: `_initterm`.
    port(0x82F5_1D80, |c, g, game| sfx26::initterm(c, g, game), Returns::Nothing),
    // `sub_82F51DE0(quick, return_to_caller)`: `doexit` (with its `__finally`).
    port(0x82F5_1DE0, |c, g, game| sfx26::doexit(c, g, game), Returns::Nothing),
    // `sub_82F51FA8`: exit: an error (the title ends).
    port(0x82F5_1FA8, |c, g, game| sfx22::exit(c, g, game), Returns::Nothing),
    // `sub_82F51FB8`: the quick exit, `doexit(1, 0)`.
    port(0x82F5_1FB8, |c, g, game| sfx26::exit_quick(c, g, game), Returns::Nothing),
    // `sub_82F51FD8`: `_init_pointers`: the runtime's encoded handler pointers and its exit hook.
    port(0x82F5_1FD8, |_, g, _| crt::init_pointers(g), Returns::Nothing),
    // `sub_82F52040`: `memset(dst, byte, n)`; r3 stays `dst`.
    port(0x82F5_2040, |c, g, _| { let n = r(c, 5); if n == 0 { return Ok(()); } g.fill(r(c, 3), c.r[4] as u8, n) }, Returns::Nothing),
    // `sub_82F52448` / `sub_82F59EB8`: classify a double as odd or even; set a double's exponent.
    port(0x82F5_2448, |c, g, _| Ok(c.r[3] = u64::from(leaves::integer_kind(g, c.f[1], r(c, 1))?)), Returns::R3),
    // `sub_82F524B8`: `pow`'s infinite cases.
    port(0x82F5_24B8, |c, g, game| { let out = r(c, 5); let flag = sfx7::pow_infinite(c, g, game, out)?; Ok(c.r[3] = flag) }, Returns::D3),
    // `sub_82F52640`: `pow`.
    port(0x82F5_2640, |c, g, game| Ok(c.f[1] = sfx8::pow(c, g, game)?), Returns::F1),
    // `sub_82F52B30`: a second `memcpy` (returns `dst`).
    port(0x82F5_2B30, |c, g, _| mem::memcpy(g, r(c, 3), r(c, 4), u64::from(r(c, 5))), Returns::D3),
    // `sub_82F52FB8`: a forward `memcpy(dst, src, n)`; r3 stays `dst`.
    port(0x82F5_2FB8, |c, g, _| mem::memcpy(g, r(c, 3), r(c, 4), u64::from(r(c, 5))), Returns::D3),
    // `sub_82F53178`: strtoxl in the global locale (flag 1 unsigned); the value.
    port(0x82F5_3178, |c, g, game| Ok(c.r[3] = sfx15::strtoxl(c, g, game)?), Returns::R3),
    // `sub_82F53468(s, end, base)`: strtol: `sub_82F53178(s, end, base, 0)`.
    port(0x82F5_3468, |c, g, game| { c.r[6] = 0; call(c, g, game, 0x82F5_3178, 0, &[]).map(drop) }, Returns::D3),
    // `sub_82F536E8`: free: HeapFree on the CRT heap, errno from the last error on failure.
    port(0x82F5_36E8, |c, g, game| { let block = c.r[3]; sfx16::crt_free(c, g, game, block) }, Returns::Nothing),
    // `sub_82F53EF0`: a global's address.
    port(0x82F5_3EF0, |c, _, _| Ok(c.r[3] = 0x82FB_5138), Returns::R3),
    // `sub_82F540D8`: _lock_file2.
    port(0x82F5_40D8, |c, g, game| sfx22::lock_file2(c, g, game), Returns::Nothing),
    // `sub_82F54168`: _unlock_file2.
    port(0x82F5_4168, |c, g, game| sfx22::unlock_file2(c, g, game), Returns::Nothing),
    // `sub_82F54190`: the C errno for an OS error.
    port(0x82F5_4190, |c, g, _| Ok(c.r[3] = crt::errno_from_oserr(g, r(c, 3))?), Returns::D3),
    // `sub_82F54200`: _errno.
    port(0x82F5_4200, |c, g, game| crt::errno(c, g, game), Returns::D3),
    // `sub_82F54238`: `__doserrno()`.
    port(0x82F5_4238, |c, g, game| crt::doserrno(c, g, game), Returns::D3),
    // `sub_82F54270`: `_dosmaperr(error)`.
    port(0x82F5_4270, |c, g, game| { let error = c.r[3]; crt::dosmaperr(c, g, game, error) }, Returns::Nothing),
    // `sub_82F54CD8`: `_callthreadstartex`.
    port(0x82F5_4CD8, |c, g, game| sfx26::call_thread_start(c, g, game), Returns::Nothing),
    // `sub_82F54D58(data)`: `_threadstartex`.
    port(0x82F5_4D58, |c, g, game| sfx26::thread_start_ex(c, g, game), Returns::R3),
    // `sub_82F54DE8`: `_beginthreadex`.
    port(0x82F5_4DE8, |c, g, game| sfx26::begin_thread_ex(c, g, game), Returns::R3),
    // `sub_82F55098`: the runtime's bsearch.
    port(0x82F5_5098, |c, g, game| { let (key, base, count, width, compare) = (c.r[3], r(c, 4), r(c, 5), r(c, 6), r(c, 7)); Ok(c.r[3] = crt::bsearch(c, g, game, key, base, count, width, compare)?) }, Returns::R3),
    // `sub_82F551B0`: malloc: HeapAlloc on the CRT heap with the new handler retries; ENOMEM and 0 on failure.
    port(0x82F5_51B0, |c, g, game| { let size = c.r[3]; Ok(c.r[3] = sfx16::crt_malloc(c, g, game, size)?) }, Returns::R3),
    // `sub_82F55D90`: _write_nolock: text mode through the frame buffer with LF as CR LF, binary as is.
    port(0x82F5_5D90, |c, g, game| { let (fd, buffer, count) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx16::write_nolock(c, g, game, fd, buffer, count)?) }, Returns::R3),
    // `sub_82F55FF0`: _write: descriptor checks, lock, _write_nolock, unlock.
    port(0x82F5_5FF0, |c, g, game| { let (fd, buffer, count) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx16::crt_write(c, g, game, fd, buffer, count)?) }, Returns::R3),
    // `sub_82F56648`: `_copysign`.
    port(0x82F5_6648, |c, g, _| Ok(c.f[1] = sfx7::copysign(g, c.f[1], c.f[2], r(c, 1))?), Returns::F1),
    // `sub_82F57B20(index)`: `TlsGetValue`.
    port(0x82F5_7B20, |c, g, game| sfx26::tls_get(c, g, game), Returns::R3),
    // `sub_82F57B28`: the CRT's TLS index.
    port(0x82F5_7B28, |c, g, _| sfx26::tls_index(c, g), Returns::R3),
    // `sub_82F57B38(index, value)`: `TlsSetValue`.
    port(0x82F5_7B38, |c, g, game| sfx26::tls_set(c, g, game), Returns::R3),
    // `sub_82F57B88(data)`: the per-thread data's defaults.
    port(0x82F5_7B88, |c, g, _| sfx26::init_thread_data(c, g), Returns::Nothing),
    // `sub_82F57BA0`: the thread's runtime data, made on first use, or 0.
    port(0x82F5_7BA0, |c, g, game| crt::thread_data_or_null(c, g, game), Returns::D3),
    // `sub_82F57C70`: the thread's runtime data.
    port(0x82F5_7C70, |c, g, game| crt::thread_data(c, g, game), Returns::D3),
    // `sub_82F57CB0(data)`: the per-thread data freed.
    port(0x82F5_7CB0, |c, g, game| sfx26::free_thread_data(c, g, game), Returns::Nothing),
    // `sub_82F57DE0`: `_mtinit`: the runtime's locks, TLS slot and main-thread data; 1.
    port(0x82F5_7DE0, |c, g, game| crt::mtinit(c, g, game), Returns::R3),
    // `sub_82F57EE0(value)`: an unsigned 64-bit value as a double (low bits truncated).
    port(0x82F5_7EE0, |c, _, _| sfx26::u64_to_double(c), Returns::F1),
    // `sub_82F584A8`: a status code mapped through the CRT's 23-pair table.
    port(0x82F5_84A8, |c, g, game| sounds::map_status_code(c, g, game), Returns::D3),
    // `sub_82F584F0`: map the status codes 0xFC and 0xFF.
    port(0x82F5_84F0, |c, g, game| { for code in [0xFCu64, 0xFF] { call(c, g, game, 0x82F5_84A8, 0x60, &[code])?; } Ok(()) }, Returns::Nothing),
    // `sub_82F585E8`: `_chvalidator(c, mask)`: the ctype bits of `c` (-1..=0xFF) under `mask`, else 0.
    port(0x82F5_85E8, |c, g, _| { let ch = r(c, 3) as i32; c.r[3] = if (-1..=0xFF).contains(&ch) { u64::from(g.u16(g.u32(g.u32(0x82FB_58B8)?.wrapping_add(0xC8))?.wrapping_add((ch as u32) << 1))?) & c.r[4] } else { 0 }; Ok(()) }, Returns::D3),
    // `sub_82F58630`: the handler at `[0x830EF9E0]`, or `sub_82F624F8(2)` without one (its trap is a no-op).
    port(0x82F5_8630, |c, g, game| { let handler = g.u32(0x830E_F9E0)?; if handler != 0 { call(c, g, game, handler, 0x60, &[])?; } else { call(c, g, game, 0x82F6_24F8, 0x60, &[2])?; } Ok(()) }, Returns::Nothing),
    // `sub_82F59060`: _flsbuf: flush the stream's buffer (or write the character unbuffered); the character or -1.
    port(0x82F5_9060, |c, g, game| { let (ch, stream) = (r(c, 3), c.r[4]); Ok(c.r[3] = sfx16::flsbuf(c, g, game, ch, stream)?) }, Returns::R3),
    // `sub_82F59238`: write one character to a stream.
    port(0x82F5_9238, |c, g, game| { let (ch, stream, written) = (c.r[3], r(c, 4), r(c, 5)); crt::write_char(c, g, game, ch, stream, written, 0) }, Returns::Nothing),
    // `sub_82F592D0`: write a counted string to a stream.
    port(0x82F5_92D0, |c, g, game| { let (text, len, stream, written) = (r(c, 3), r(c, 4) as i32, r(c, 5), r(c, 6)); crt::write_string(c, g, game, text, len, stream, written, 0) }, Returns::Nothing),
    // `sub_82F59370`: the runtime's printf engine.
    port(0x82F5_9370, |c, g, game| { let (stream, format, args) = (r(c, 3), r(c, 4), r(c, 6)); Ok(c.r[3] = crt::output(c, g, game, stream, format, args)?) }, Returns::R3),
    port(0x82F5_9EB8, |c, g, _| Ok(c.f[1] = leaves::with_exponent(g, c.f[1], c.r[4], r(c, 1))?), Returns::F1),
    // `sub_82F59EE0` / `sub_82F59FB8`: a double's exponent less 1022; `frexp`.
    port(0x82F5_9EE0, |c, g, _| Ok(c.r[3] = leaves::exponent_of(g, c.f[1], r(c, 1))?), Returns::D3),
    port(0x82F5_9FB8, |c, g, _| Ok(c.f[1] = leaves::frexp(g, c.f[1], r(c, 4), r(c, 1))?), Returns::F1),
    // `sub_82F5A4B8`: _fileno (the stream's +0x10, or -1 with EINVAL).
    port(0x82F5_A4B8, |c, g, game| { let stream = r(c, 3); Ok(c.r[3] = sfx15::fileno(c, g, game, stream)?) }, Returns::R3),
    // `sub_82F5B838`: _stbuf: a temporary stdout/stderr buffer.
    port(0x82F5_B838, |c, g, game| sfx22::stbuf(c, g, game), Returns::R3),
    // `sub_82F5B910`: _ftbuf: flushes and drops the temporary buffer.
    port(0x82F5_B910, |c, g, game| sfx22::ftbuf(c, g, game), Returns::Nothing),
    // `sub_82F5C888`: `_mtinitlocks`: the preallocated runtime locks; 1, or 0 when one fails.
    port(0x82F5_C888, |c, g, game| crt::mtinitlocks(c, g, game), Returns::R3),
    // `sub_82F5C978`: `_unlock(n)`.
    port(0x82F5_C978, |c, g, game| { let n = r(c, 3); crt::unlock(c, g, game, n) }, Returns::Nothing),
    // `sub_82F5C998`: _mtinitlocknum: make runtime lock n under lock 10; 1 or 0.
    port(0x82F5_C998, |c, g, game| { let n = r(c, 3); Ok(c.r[3] = sfx16::mtinitlocknum(c, g, game, n)?) }, Returns::R3),
    // `sub_82F5CAD8`: _lock: make runtime lock n when missing, then enter it.
    port(0x82F5_CAD8, |c, g, game| { let n = c.r[3]; sfx16::crt_lock(c, g, game, n) }, Returns::Nothing),
    // `sub_82F5D798`: a character's high type bit.
    port(0x82F5_D798, |c, g, _| Ok(c.r[3] = u64::from(leaves::ctype_high(g, r(c, 3))?)), Returns::R3),
    // `sub_82F5DB40`: `InitializeCriticalSectionAndSpinCount(cs, spin)` (import `sub_82F9CBD4`); 1 (its handler only runs on an exception).
    port(0x82F5_DB40, |c, g, game| { let (cs, spin) = (c.r[3], c.r[4]); call(c, g, game, 0x82F9_CBD4, 0x70, &[cs, spin])?; Ok(c.r[3] = 1) }, Returns::D3),
    // `sub_82F5DBE8`: 1 when the callback at `[0x83066678]` exists and returns nonzero, else 0.
    port(0x82F5_DBE8, |c, g, game| { let callback = g.u32(0x8306_6678)?; c.r[3] = if callback == 0 { 0 } else { u64::from(call(c, g, game, callback, 0x60, &[])? as u32 != 0) }; Ok(()) }, Returns::D3),
    // `sub_82F5F1A0`: _getbuf: a 4 KB buffer for the stream, else its own two bytes.
    port(0x82F5_F1A0, |c, g, game| { let stream = r(c, 3); sfx16::getbuf(c, g, game, stream) }, Returns::Nothing),
    // `sub_82F5FA08`: _lseeki64_nolock: SetFilePointer on the descriptor's handle; the 64-bit position or -1.
    port(0x82F5_FA08, |c, g, game| { let (fd, offset, origin) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx16::lseeki64_nolock(c, g, game, fd, offset, origin)?) }, Returns::D3),
    // `sub_82F5FAD8`: _lseeki64: descriptor checks, lock, _lseeki64_nolock, unlock.
    port(0x82F5_FAD8, |c, g, game| { let (fd, offset, origin) = (c.r[3], c.r[4], c.r[5]); Ok(c.r[3] = sfx16::lseeki64(c, g, game, fd, offset, origin)?) }, Returns::D3),
    // `sub_82F5FD90`: _get_osfhandle (the descriptor's OS handle, or -1 with EBADF).
    port(0x82F5_FD90, |c, g, game| { let fd = r(c, 3); Ok(c.r[3] = sfx15::get_osfhandle(c, g, game, fd)?) }, Returns::R3),
    // `sub_82F5FE60`: _lock_fhandle: set up the descriptor's lock under lock 10 when missing, then enter it; 1 or 0.
    port(0x82F5_FE60, |c, g, game| { let fd = c.r[3]; Ok(c.r[3] = sfx16::lock_fhandle(c, g, game, fd)?) }, Returns::R3),
    // `sub_82F5FF28()`: _lock_fhandle's __finally funclet (r31 = its frame): lock 10 left, r3/r29/r11 reloaded.
    port(0x82F5_FF28, |c, g, game| { Ok(c.r[3] = sfx20::lock_fhandle_finally(c, g, game)?) }, Returns::D3),
    // `sub_82F5FF60`: _unlock_fhandle: leave the descriptor's lock (tail call).
    port(0x82F5_FF60, |c, g, game| { let fd = r(c, 3); sfx17::unlock_fhandle(c, g, game, fd) }, Returns::Nothing),
    // `sub_82F624F8`: clear the runtime word at `0x830EF8C4`.
    port(0x82F6_24F8, |_, g, _| g.set_u32(0x830E_F8C4, 0), Returns::Nothing),
    // `sub_82F627A0`: _wctomb_s_l in the C locale; the errno value or 0.
    port(0x82F6_27A0, |c, g, game| Ok(c.r[3] = sfx15::wctomb_s(c, g, game)?), Returns::R3),
    // `sub_82F628C0(a, b, c, d)`: wctomb_s with the default locale, tail call of `sub_82F627A0`.
    port(0x82F6_28C0, |c, g, game| sfx24::wctomb_s_default(c, g, game), Returns::R3),
    // `sub_82F6F538(code)`: `ExitThread`.
    port(0x82F6_F538, |c, g, game| sfx26::exit_thread(c, g, game), Returns::Nothing),
    // `sub_82F720E8`: static initializer: a tail call to `sub_824FAB90` (the DMO flags).
    port(0x82F7_20E8, |c, g, game| boot::dmo_flags(c, g, game), Returns::R3),
    // `sub_82F82D70`: static initializer: the TLS slot 0x82FD89C8 (TlsAlloc while -1) and its exit handler.
    port(0x82F8_2D70, |c, g, game| boot::static_tls_slot(c, g, game), Returns::Nothing),
    // `sub_82F833F0`: static initializer: the vector {-1, -1, -1, 0} at 0x830BDB90.
    port(0x82F8_33F0, |_, g, _| boot::static_vector(g, 0x830B_DB90, [u32::MAX, u32::MAX, u32::MAX, 0]), Returns::Nothing),
    // `sub_82F838B0`: static initializer: the vector {-0.4, -0.4, -0.4, 0} at 0x830BDD20.
    port(0x82F8_38B0, |_, g, _| boot::static_vector_minus_point_four(g), Returns::Nothing),
    // `sub_82F838E8`: static initializer: the vector {1, 2, 4, 0} at 0x830BDDA0.
    port(0x82F8_38E8, |_, g, _| boot::static_vector(g, 0x830B_DDA0, [1, 2, 4, 0]), Returns::Nothing),
    // `sub_82F83920`: static initializer: the vector {0xAA, 0xCC, 0xF0, 0xFF} at 0x830BDD60.
    port(0x82F8_3920, |_, g, _| boot::static_vector(g, 0x830B_DD60, [0xAA, 0xCC, 0xF0, 0xFF]), Returns::Nothing),
    // `sub_82F83958`: static initializer: the vector {0x55, 0x33, 0x0F, 0xFF} at 0x830BDD30.
    port(0x82F8_3958, |_, g, _| boot::static_vector(g, 0x830B_DD30, [0x55, 0x33, 0xF, 0xFF]), Returns::Nothing),
    // `sub_82F83990`: static initializer: the vector {0xFF, 0xFF, 0xFF, 0xFF} at 0x830BDD90.
    port(0x82F8_3990, |_, g, _| boot::static_vector(g, 0x830B_DD90, [0xFF; 4]), Returns::Nothing),
    // `sub_82F839C0`: static initializer: the eight x/y/z lane masks at 0x830BDDC0.
    port(0x82F8_39C0, |_, g, _| boot::static_lane_masks(g), Returns::Nothing),
];

/// The port at `at`, if there is one.
pub(crate) fn find(at: u32) -> Option<&'static Port> {
    if crate::ppc::interpreted() {
        return None;
    }
    let port = PORTS.binary_search_by_key(&at, |p| p.at).ok().map(|i| &PORTS[i])?;
    (!unported().contains(&at)).then_some(port)
}

/// `SKATE_AUDIO_UNPORT` (development): hex addresses, comma-separated, whose ports stand aside so
/// the original runs, and under `SKATE_AUDIO_SHADOW` each port it reaches is compared on its own.
/// Narrows a mismatch inside a port that calls other ports.
fn unported() -> &'static std::collections::HashSet<u32> {
    static SET: std::sync::OnceLock<std::collections::HashSet<u32>> = std::sync::OnceLock::new();
    SET.get_or_init(|| {
        if crate::ppc::native() {
            // Nothing else could run the original.
            return Default::default();
        }
        std::env::var("SKATE_AUDIO_UNPORT")
            .unwrap_or_default()
            .split(',')
            .filter_map(|a| u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok())
            .collect()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ports_are_sorted_and_unique() {
        assert!(super::PORTS.windows(2).all(|w| w[0].at < w[1].at));
    }
}
