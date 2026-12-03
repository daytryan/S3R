//! ReverbModel1 (`RM10`, class descriptor `0x82FD20F4`), the environment network's reverb: one
//! block through its six mix stages and its output stages.
//!
//! | function | guest | reference |
//! |---|---|---|
//! | [`process`] | `sub_82B2F8C0` | recomp `audio_ports/sub_82B2F8C0.inc`, gate-1 |
//! | [`run_tracks`] | `sub_82B3D8E0` | recomp `audio_ports/sub_82B3D8E0.inc`, gate-1 |
//!
//! Both references are gate-1: their indirect calls kept the old harness from shadowing them. The
//! green here is [`crate::shadow`] against the original on the game side's real blocks.
//!
//! Every callee was already ported: the stage entries [`stage::run_stage`] (`sub_82B39FA0`) and
//! [`allpass::dispatch_stage`] (`sub_82B38B68`), the ring window and write-back
//! ([`ring::build_window`], [`ring::write_into_ring`]), the parameter leaves
//! ([`leaves::settle_levels`], [`leaves::recommit_filter`]) and the guest's memcpy and memset.

use crate::dsp::allpass;
use crate::vmx::Fpscr;
use crate::{Error, Guest, Result, fp, leaves, mem, ring, stage};

// The object (`r3` of the process, 0x450 bytes); offsets named for what these two functions do.
const OWNER: u32 = 8;
/// u8 channel count: 1, 2, 4, 6 or 8.
const LAYOUT: u32 = 42;
/// At or below zero the block is silence.
const LEVEL: u32 = 52;
const PARAM_60: u32 = 60;
const PARAM_68: u32 = 68;
const PARAM_1100: u32 = 1100;
/// The values last committed for `+1100`, `+52`, `+60` and `+68`.
const PARAM_1100_WAS: u32 = 348;
const LEVEL_WAS: u32 = 352;
const PARAM_60_WAS: u32 = 356;
const PARAM_68_WAS: u32 = 360;
/// u8 output stages, re-read at the bottom of their loop.
const OUT_COUNT: u32 = 1089;
/// 0 idle, 1 running, 3 settle the levels (then 4).
const STATE: u32 = 1092;

/// The holder's downward-growing scratch pointer: 3072 bytes come off it for the call.
const SCRATCH_FIELD: u32 = 32;
const SCRATCH_BYTES: u32 = 3072;
const SCRATCH_WORDS: u32 = 768;

const MIX_FILTERS: u32 = 484;
const MIX_FILTER_STRIDE: u32 = 36;
const MIX_STAGES: u32 = 6;
const MIX_RECORDS: u32 = 700;
const OUT_FILTERS: u32 = 72;
const OUT_FILTER_STRIDE: u32 = 24;
const OUT_RECORDS: u32 = 144;
const RECORD_STRIDE: u32 = 60;
/// A stage filter's two entry points, and the record fields that point at the filter and scratch.
const ENTRY_PROCESS: u32 = 0;
const ENTRY_RESET: u32 = 4;
const REC_FILTER: u32 = 4;
const REC_SCRATCH: u32 = 8;
const REC_WORDS: u32 = 28;

/// `lis r10,-32076 ; addi r8,r10,-24672`: the mix dispatcher, [`stage::run_stage`].
pub const MIX_PROCESS: u32 = 0x82B4_0000 - 24672;
/// `addi r6,r9,-24520`: zeroes the gain at `+32`.
const MIX_RESET: u32 = 0x82B4_0000 - 24520;
/// `lis r6,-32076 ; addi r4,r6,-29848`: the allpass dispatcher, [`allpass::dispatch_stage`].
pub const OUT_PROCESS: u32 = 0x82B4_0000 - 29848;
/// `lis r5,-32074 ; addi r6,r5,7096`: a bare `blr`.
const OUT_RESET: u32 = 0x82B6_0000 + 7096;
/// `lis r11,-32234 ; lfs f13,23056(r11)`: the rodata zero.
const ZERO: u32 = 0x8216_0000 + 23056;
const _: () = assert!(
    MIX_PROCESS == 0x82B3_9FA0 && MIX_RESET == 0x82B3_A038 && OUT_PROCESS == 0x82B3_8B68 && OUT_RESET == 0x82B6_1BB8 && ZERO == 0x8216_5A10,
    "((imm & 0xFFFF) << 16) + offset, computed rather than read by eye"
);

/// The process's `r4`: two buffer descriptors that swap roles for the output stages.
const PAIR_FIRST: u32 = 28;
const PAIR_SECOND: u32 = 32;
/// A buffer descriptor: the samples, and the words between one channel's block and the next.
const BUF_DATA: u32 = 4;
const BUF_FRAMES: u32 = 14;
/// Every memset and memcpy of the process is one 256-word block.
const BLOCK_BYTES: u64 = 1024;
/// `stwu r1,-160(r1)`.
const PROCESS_FRAME: u32 = 160;

// The stream record [`run_tracks`] takes (`r3`), the object the ring functions share.
const OBJ_MIXER: u32 = 4;
const OBJ_SPAN_HIGH: u32 = 20;
const OBJ_SPAN_LOW: u32 = 24;
const OBJ_SECOND_CURSOR: u32 = 32;
const OBJ_CURSOR: u32 = 36;
const OBJ_TRACKS: u32 = 48;
const OBJ_POSITION: u32 = 52;
/// u8: the ring cuts a second segment and the first 128 words crossfade. Cleared each block.
const OBJ_TWO_BUFFERS: u32 = 56;

/// `stwu r1,-720(r1)`. The six-word record at `+80` and the 128-float ramp at `+112` are handed
/// to the callees by address, so the frame is real guest memory.
const TRACKS_FRAME: u32 = 720;
const RECORD: u32 = 80;
const REC_BUFFER_A: u32 = 0;
const REC_SEG1: u32 = 8;
const REC_RAMP: u32 = 12;
const REC_BUFFER_B: u32 = 20;
const RECORD_WORDS: u32 = 6;
const RAMP_COUNT: u32 = 128;
/// `addi r11,r1,108`: `stfsu` pre-increments, so `+112` is the first float.
const RAMP_BASE: u32 = 108;
const RAMP_FIRST: u32 = 112;
const RAMP_END: u32 = 624;
/// `lis r11,-32208 ; addi r9,r11,-31232 ; lfs f0,2660(r9)` and `lis r10,-32253 ; lfs f13,212(r10)`.
const RAMP_START: u32 = 0x8230_0000 - 31232 + 2660;
const RAMP_STEP: u32 = 0x8203_0000 + 212;

/// One channel's block: `frames * channel` words in.
fn channel_offset(frames: u32, channel: u32) -> u32 {
    frames.wrapping_mul(channel).wrapping_mul(4)
}

/// A descriptor's `(frames, data)`, read where the original reads them (nothing between writes it).
fn buffer(g: &Guest, desc: u32) -> Result<(u32, u32)> {
    Ok((u32::from(g.u16(desc.wrapping_add(BUF_FRAMES))?), g.u32(desc.wrapping_add(BUF_DATA))?))
}

/// `loc_82B2F918`: zero one block per channel of `desc`'s buffer; the count is re-read each pass.
fn clear_channels(g: &mut Guest, object: u32, desc: u32) -> Result<()> {
    if g.u8(object.wrapping_add(LAYOUT))? == 0 {
        return Ok(());
    }
    let mut channel = 0u32;
    loop {
        let (frames, data) = buffer(g, desc)?;
        mem::memset(g, channel_offset(frames, channel).wrapping_add(data), 0, BLOCK_BYTES)?; // bl 0x82ee5e80
        channel += 1;
        if channel >= u32::from(g.u8(object.wrapping_add(LAYOUT))?) {
            return Ok(());
        }
    }
}

/// `bl 0x82edf460`: copy the block at `src` into `channel` of the buffer at `data`.
fn copy_channel(g: &mut Guest, data: u32, frames: u32, channel: u32, src: u32) -> Result<()> {
    mem::memcpy(g, channel_offset(frames, channel).wrapping_add(data), src, BLOCK_BYTES)
}

/// One block of ReverbModel1 (`sub_82B2F8C0(object, pair)`); `sp` is `r1`. Returns 1.
///
/// Silence (level at or below zero, NaN included) clears the first buffer and idles. A changed
/// level or parameter on an idle reverb clears, recommits and waits a block. Otherwise 3072 bytes
/// of the holder's scratch are wired into every stage record, the six mix stages run over the pair,
/// the descriptors swap, the output stages fill the speaker groups and the swap and scratch are
/// handed back.
pub fn process(g: &mut Guest, object: u32, pair: u32, sp: u32) -> Result<u64> {
    let at = |offset: u32| object.wrapping_add(offset);
    let frame = sp.wrapping_sub(PROCESS_FRAME);
    g.set_u32(frame, sp)?; // stwu r1,-160(r1)
    if g.u32(at(STATE))? as i32 == 3 {
        leaves::settle_levels(g, object)?; // bl 0x82b2f798
        g.set_u32(at(STATE), 4)?;
    }
    let mut fpscr = Fpscr::capture();
    fpscr.disable_flush_mode_unconditional();
    let level = fp::load_single(g, at(LEVEL))?; // lfs f0,52(r31)
    let first = g.u32(pair.wrapping_add(PAIR_FIRST))?; // lwz r28,28(r25)
    let second = g.u32(pair.wrapping_add(PAIR_SECOND))?; // lwz r27,32(r25)
    let zero = fp::load_single(g, ZERO)?;
    // fcmpu ; bgt — unordered takes the silent path.
    if !(level > zero) {
        clear_channels(g, object, first)?;
        g.set_u32(at(STATE), 0)?;
        return Ok(1);
    }
    fpscr.disable_flush_mode_unconditional();
    let same = |g: &Guest, now: u32, was: u32| -> Result<bool> { Ok(fp::load_single(g, at(now))? == fp::load_single(g, at(was))?) };
    let unchanged = same(g, LEVEL, LEVEL_WAS)?
        && same(g, PARAM_60, PARAM_60_WAS)?
        && same(g, PARAM_68, PARAM_68_WAS)?
        && same(g, PARAM_1100, PARAM_1100_WAS)?;
    if !unchanged {
        // loc_82B2F998 — reconfigured.
        if g.u32(at(STATE))? as i32 == 0 {
            clear_channels(g, object, first)?;
            g.set_u32(at(STATE), 1)?;
            leaves::recommit_filter(g, object, frame)?; // bl 0x82b2f590
            return Ok(1);
        }
        g.set_u32(at(STATE), 1)?;
    }

    // loc_82B2FA08 — the scratch block every stage record shares; given back at the end.
    let holder = g.u32(g.u32(at(OWNER))?)?;
    let scratch_top = g.u32(holder.wrapping_add(SCRATCH_FIELD))?;
    let scratch = scratch_top.wrapping_sub(SCRATCH_BYTES);
    g.set_u32(holder.wrapping_add(SCRATCH_FIELD), scratch)?;
    // The original's 31 stores interleave differently; their addresses are distinct.
    for stage in 0..MIX_STAGES {
        let filter = at(MIX_FILTERS + stage * MIX_FILTER_STRIDE);
        let record = at(MIX_RECORDS + stage * RECORD_STRIDE);
        g.set_u32(filter + ENTRY_PROCESS, MIX_PROCESS)?;
        g.set_u32(filter + ENTRY_RESET, MIX_RESET)?;
        g.set_u32(record + REC_FILTER, filter)?;
        g.set_u32(record + REC_SCRATCH, scratch)?;
        g.set_u32(record + REC_WORDS, SCRATCH_WORDS)?;
    }
    if g.u8(at(OUT_COUNT))? != 0 {
        // In the original's order: past three stages the filters run into the records.
        let (mut filter, mut record, mut seen) = (at(OUT_FILTERS), at(OUT_RECORDS), 0i32);
        loop {
            g.set_u32(filter + ENTRY_PROCESS, OUT_PROCESS)?; // stw r4,0(r9)
            seen += 1;
            g.set_u32(filter + ENTRY_RESET, OUT_RESET)?; // stw r6,4(r9)
            g.set_u32(record + REC_FILTER, filter)?; // stw r9,36(r8)
            filter = filter.wrapping_add(OUT_FILTER_STRIDE);
            g.set_u32(record + REC_SCRATCH, scratch)?; // stw r11,40(r8)
            g.set_u32(record + REC_WORDS, SCRATCH_WORDS)?; // stwu r10,60(r8)
            record = record.wrapping_add(RECORD_STRIDE);
            if seen >= i32::from(g.u8(at(OUT_COUNT))?) {
                break;
            }
        }
    }

    // loc_82B2FB74 — mix stage 0 with flag 0, then 1..5 with flag 1.
    run_tracks(g, at(MIX_RECORDS), first, second, 0, frame)?;
    for stage in 1..MIX_STAGES {
        run_tracks(g, at(MIX_RECORDS + stage * RECORD_STRIDE), first, second, 1, frame)?;
    }

    // Swap the pair so the output stages read what the mix stages wrote.
    let was_first = g.u32(pair.wrapping_add(PAIR_FIRST))?;
    let was_second = g.u32(pair.wrapping_add(PAIR_SECOND))?;
    g.set_u32(pair.wrapping_add(PAIR_SECOND), was_first)?;
    g.set_u32(pair.wrapping_add(PAIR_FIRST), was_second)?;
    let layout = g.u8(at(LAYOUT))?;
    let desc = g.u32(pair.wrapping_add(PAIR_SECOND))?; // lwz r30,32(r25), reloaded after the swap
    let other = was_second;
    let out = |k: u32| at(OUT_RECORDS + k * RECORD_STRIDE);
    match layout {
        1 | 2 => {
            if layout == 2 {
                run_tracks(g, out(1), other, desc, 0, frame)?;
                let (frames, data) = buffer(g, desc)?;
                copy_channel(g, data, frames, 1, data)?;
            }
            run_tracks(g, out(0), other, desc, 0, frame)?;
        }
        4 => {
            run_tracks(g, out(1), other, desc, 0, frame)?;
            let (frames, held) = buffer(g, desc)?;
            copy_channel(g, held, frames, 1, held)?;
            let (frames, data) = buffer(g, desc)?;
            copy_channel(g, data, frames, 3, held)?;
            run_tracks(g, out(0), other, desc, 0, frame)?;
            let (frames, data) = buffer(g, desc)?;
            copy_channel(g, data, frames, 2, data)?;
        }
        // loc_82B2FC94: 6 and 8 land here, and so does any other layout.
        _ => {
            run_tracks(g, out(2), other, desc, 0, frame)?;
            let (frames, held) = buffer(g, desc)?;
            copy_channel(g, held, frames, 2, held)?;
            let (frames, data) = buffer(g, desc)?;
            copy_channel(g, data, frames, 4, held)?;
            // The layout byte is re-read here and below, not reused.
            if g.u8(at(LAYOUT))? == 8 {
                let (frames, data) = buffer(g, desc)?;
                copy_channel(g, data, frames, 6, held)?;
            }
            run_tracks(g, out(1), other, desc, 0, frame)?;
            let (frames, data) = buffer(g, desc)?;
            copy_channel(g, data, frames, 1, data)?;
            run_tracks(g, out(0), other, desc, 0, frame)?;
            let (frames, held) = buffer(g, desc)?;
            copy_channel(g, held, frames, 3, held)?;
            if g.u8(at(LAYOUT))? == 8 {
                let (frames, data) = buffer(g, desc)?;
                copy_channel(g, data, frames, 5, held)?;
            }
            // loc_82B2FD98 — zero the last channel: 5 of six, 7 otherwise.
            let last = if g.u8(at(LAYOUT))? == 6 { 5 } else { 7 };
            let (frames, data) = buffer(g, desc)?;
            mem::memset(g, channel_offset(frames, last).wrapping_add(data), 0, BLOCK_BYTES)?;
        }
    }

    // loc_82B2FDD0 — swap back, give the scratch back (the holder re-derived), recommit.
    let now_second = g.u32(pair.wrapping_add(PAIR_SECOND))?;
    let now_first = g.u32(pair.wrapping_add(PAIR_FIRST))?;
    g.set_u32(pair.wrapping_add(PAIR_FIRST), now_second)?;
    g.set_u32(pair.wrapping_add(PAIR_SECOND), now_first)?;
    let holder = g.u32(g.u32(at(OWNER))?)?;
    g.set_u32(holder.wrapping_add(SCRATCH_FIELD), scratch_top)?;
    leaves::recommit_filter(g, object, frame)?; // bl 0x82b2f590
    Ok(1)
}

/// Run one 256-word block through every track of stream record `object` (`sub_82B3D8E0(object,
/// buffer_a, buffer_b, filter_arg)`); `sp` is `r1`.
///
/// Per track: the six-word record gets the two buffers' channel pointers, then the ring window
/// ([`ring::build_window`]) offers runs that go through the record's stage entry and back into the
/// ring ([`ring::write_into_ring`]) until 256 words are done. With `+56` set the first 128 words
/// take a second pass whose gain ramp is built on the frame. Then the position wraps and both
/// cursors advance.
pub fn run_tracks(g: &mut Guest, object: u32, buffer_a: u32, buffer_b: u32, filter_arg: u64, sp: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    let frame = sp.wrapping_sub(TRACKS_FRAME);
    g.set_u32(frame, sp)?; // stwu r1,-720(r1)
    let record = frame.wrapping_add(RECORD);
    if g.u8(at(OBJ_TWO_BUFFERS))? != 0 {
        let mut fpscr = Fpscr::capture();
        fpscr.disable_flush_mode_unconditional();
        let mut value = fp::load_single(g, RAMP_START)?;
        let step = fp::load_single(g, RAMP_STEP)?;
        let mut ramp = frame.wrapping_add(RAMP_BASE);
        for _ in 0..RAMP_COUNT {
            fpscr.disable_flush_mode_unconditional();
            ramp = ramp.wrapping_add(4);
            fp::store_single(g, ramp, value)?; // stfsu f0,4(r11)
            value = fp::sub_single(value, step); // fsubs f0,f0,f13
        }
    }
    if g.u32(at(OBJ_TRACKS))? as i32 > 0 {
        let mut track = 0u64;
        loop {
            // loc_82B3D948
            let (stride_a, data_a) = buffer(g, buffer_a)?;
            let (stride_b, data_b) = buffer(g, buffer_b)?;
            let fading = g.u8(at(OBJ_TWO_BUFFERS))?;
            g.set_u32(record + REC_SEG1, 0)?;
            g.set_u32(record + REC_RAMP, 0)?;
            // mullw ; rlwinm ,2 — only the low word of the product survives.
            let channel = |stride: u32, data: u32| ((i64::from(stride as i32) * i64::from(track as u32 as i32)) as u32).wrapping_shl(2).wrapping_add(data);
            g.set_u32(record + REC_BUFFER_A, channel(stride_a, data_a))?;
            g.set_u32(record + REC_BUFFER_B, channel(stride_b, data_b))?;
            let mut ramp_left = 0u64;
            if fading != 0 {
                ramp_left = u64::from(RAMP_COUNT);
                g.set_u32(record + REC_RAMP, frame.wrapping_add(RAMP_FIRST))?;
            }
            let mut done = 0u64;
            loop {
                // bl 0x82b3dd90 — returns 256.
                let offered = ring::build_window(g, u64::from(object), track, done, u64::from(record), frame)?;
                let mut chunk = offered;
                if ramp_left as u32 as i32 != 0 {
                    chunk = if (ramp_left as u32 as i32) < (offered as u32 as i32) { ramp_left } else { offered };
                    g.set_u32(record + REC_RAMP, frame.wrapping_add(RAMP_END).wrapping_sub((ramp_left as u32) << 2))?;
                    call_stage(g, object, chunk, filter_arg, record, frame)?;
                    advance_record(g, record, chunk)?;
                    done = chunk.wrapping_add(done);
                    ramp_left = ramp_left.wrapping_sub(chunk);
                    chunk = offered.wrapping_sub(chunk);
                }
                if chunk as u32 as i32 != 0 {
                    g.set_u32(record + REC_SEG1, 0)?;
                    g.set_u32(record + REC_RAMP, 0)?;
                    call_stage(g, object, chunk, filter_arg, record, frame)?;
                    advance_record(g, record, chunk)?;
                    done = chunk.wrapping_add(done);
                }
                ring::write_into_ring(g, u64::from(object), track, done, u64::from(record))?; // bl 0x82b3dea8
                if (done as u32 as i32) >= 256 {
                    break;
                }
            }
            track += 1;
            // The bound is reloaded every track.
            if (track as u32 as i32) >= g.u32(at(OBJ_TRACKS))? as i32 {
                break;
            }
        }
    }
    // loc_82B3DB0C — the position wraps modulo the span (a `divw`, zero quotient where undefined; the
    // `tw` guards only log) and is held at the floor; both cursors advance and stop at the span.
    let position = u64::from(g.u32(at(OBJ_POSITION))?);
    let span = g.u32(at(OBJ_SPAN_HIGH))?;
    let floor = u64::from(g.u32(at(OBJ_SPAN_LOW))?);
    let reach = position + 256;
    let (dividend, divisor) = (reach as u32 as i32, span as i32);
    let quotient = if divisor != 0 && !(dividend == i32::MIN && divisor == -1) { dividend / divisor } else { 0 };
    let remainder = reach.wrapping_sub((i64::from(quotient) * i64::from(divisor)) as u64);
    g.set_u32(at(OBJ_POSITION), remainder as u32)?;
    let floored = if (remainder as u32 as i32) > (floor as u32 as i32) { remainder } else { floor };
    g.set_u32(at(OBJ_POSITION), floored as u32)?;
    let cursor = g.u32(at(OBJ_CURSOR))?.wrapping_add(256);
    g.set_u32(at(OBJ_CURSOR), if (cursor as i32) < (span as i32) { cursor } else { span })?;
    let second = g.u32(at(OBJ_SECOND_CURSOR))?.wrapping_add(256);
    g.set_u32(at(OBJ_SECOND_CURSOR), if (second as i32) >= (span as i32) { span } else { second })?;
    g.set_u8(at(OBJ_TWO_BUFFERS), 0) // stb r24,56(r29)
}

/// Both `bctrl` sites: `entry(stage, words, filter_arg, track, record)` through the stage object's
/// first word, on this function's frame. The process wires only the two dispatchers.
fn call_stage(g: &mut Guest, object: u32, words: u64, filter_arg: u64, record: u32, sp: u32) -> Result<()> {
    let stage_object = g.u32(object.wrapping_add(OBJ_MIXER))?;
    match g.u32(stage_object)? {
        MIX_PROCESS => stage::run_stage(g, stage_object, words, filter_arg, record, sp),
        OUT_PROCESS => allpass::dispatch_stage(g, u64::from(stage_object), words, filter_arg, u64::from(record)).map(|_| ()),
        other => Err(Error::new(other, "a ReverbModel1 stage entry with no port")),
    }
}

/// `lis r9,-32208 ; addi r9,r9,-31232 ; lfs f13,460(r9)`: rewritten into `+1100` every block.
const RESET_CONSTANT: u32 = 0x8230_0000 - 31232 + 460;
/// `lfs f31,876(r10)` off the same pool: the third gain of every primary slot.
const GAIN_CONSTANT: u32 = 0x8230_0000 - 31232 + 876;
const _: () = assert!(RESET_CONSTANT == 0x822F_87CC && GAIN_CONSTANT == 0x822F_896C);
/// `stwu r1,-96(r1)` and `stwu r1,-144(r1)`.
const TASK_FRAME: u32 = 96;
const SLOTS_FRAME: u32 = 144;
/// u8: the secondary slots were acquired once.
const SECONDARY_LATCH: u32 = 1088;

/// ReverbModel1's per-block task (`sub_82B2F038(object)`), at scheduler bucket 1; `sp` is `r1`.
///
/// `+1100` is rewritten every block. A live reverb (level above zero) in state 2 acquires its slots
/// ([`acquire_slots`]) and moves to 3. A silent one whose last committed level was above zero
/// rewinds its six mix records and zeroes their gains, then rewinds the output records.
pub fn task<H: crate::patch::Heap + ?Sized>(g: &mut Guest, heap: &mut H, object: u32, sp: u32) -> Result<()> {
    let at = |offset: u32| object.wrapping_add(offset);
    let frame = sp.wrapping_sub(TASK_FRAME);
    g.set_u32(frame, sp)?; // stwu r1,-96(r1)
    let mut fpscr = Fpscr::capture();
    fpscr.disable_flush_mode_unconditional();
    let gate = fp::load_single(g, at(LEVEL))?;
    let zero = fp::load_single(g, ZERO)?;
    let reset = fp::load_single(g, RESET_CONSTANT)?;
    fp::store_single(g, at(PARAM_1100), reset)?; // stfs f13,1100(r3), before either branch
    if gate > zero {
        if g.u32(at(STATE))? as i32 == 2 {
            acquire_slots(g, heap, object, frame)?; // bl 0x82b2f150
            g.set_u32(at(STATE), 3)?;
        }
        return Ok(());
    }
    // fcmpu ; ble — unordered skips too.
    if !(fp::load_single(g, at(LEVEL_WAS))? > zero) {
        return Ok(());
    }
    let (mut source, mut gain, mut record) = (at(384), at(480), at(MIX_RECORDS - 4));
    for _ in 0..MIX_STAGES {
        source = source.wrapping_add(4); // lwzu r7,4(r9)
        let word = g.u32(source)?.wrapping_add(1);
        record = rewind_record(g, record, word)?;
        fpscr.disable_flush_mode_unconditional();
        gain = gain.wrapping_add(MIX_FILTER_STRIDE); // stfsu f0,36(r8)
        fp::store_single(g, gain, zero)?;
    }
    if g.u8(at(OUT_COUNT))? != 0 {
        let (mut source, mut record, mut seen) = (at(1068), at(OUT_RECORDS - 4), 0i32);
        loop {
            source = source.wrapping_add(4);
            let word = g.u32(source)?; // no +1 for the output records
            seen += 1;
            record = rewind_record(g, record, word)?;
            // cmpw against the count byte, re-read every pass.
            if seen >= i32::from(g.u8(at(OUT_COUNT))?) {
                break;
            }
        }
    }
    Ok(())
}

/// The five stores both rewinds share, at `cursor` (a record's `-4`): `+24`/`+28` move to
/// `+36`/`+56`, `+40` clears, `+44` takes `word`, and the `stbu` clears the byte at the next
/// cursor. Returns that cursor.
fn rewind_record(g: &mut Guest, cursor: u32, word: u32) -> Result<u32> {
    let keep_a = g.u32(cursor.wrapping_add(24))?;
    let keep_b = g.u32(cursor.wrapping_add(28))?;
    g.set_u32(cursor.wrapping_add(40), 0)?;
    g.set_u32(cursor.wrapping_add(44), word)?;
    g.set_u32(cursor.wrapping_add(36), keep_a)?;
    g.set_u32(cursor.wrapping_add(56), keep_b)?;
    let next = cursor.wrapping_add(RECORD_STRIDE);
    g.set_u8(next, 0)?; // stbu r10,60(r11)
    Ok(next)
}

/// (Re)acquire the reverb's delay slots (`sub_82B2F150(object)`); `sp` is `r1`. Returns 1, or 0
/// when a delay request ([`crate::delay::resize`], `sub_82B3D668`) fails.
///
/// Each of the six primary slots takes its four gains (the negated pair at `+436`/`+460` of its
/// index entry, then the pool constant) and, when its generation no longer matches its index + 1,
/// a fresh delay request and a republish. Once per object the output slots do the same.
pub fn acquire_slots<H: crate::patch::Heap + ?Sized>(g: &mut Guest, heap: &mut H, object: u32, sp: u32) -> Result<u64> {
    let at = |offset: u32| object.wrapping_add(offset);
    let frame = sp.wrapping_sub(SLOTS_FRAME);
    g.set_u32(frame, sp)?; // stwu r1,-144(r1); the save-area spills below it die with the call
    let mut fpscr = Fpscr::capture();
    fpscr.disable_flush_mode_unconditional();
    let gain_constant = fp::load_single(g, GAIN_CONSTANT)?;
    for i in 0..MIX_STAGES {
        let index_at = at(388 + 4 * i);
        let gains = at(504 + MIX_FILTER_STRIDE * i);
        let slot = at(MIX_RECORDS + 20 + RECORD_STRIDE * i);
        fpscr.disable_flush_mode_unconditional();
        let a = fp::neg_double(fp::load_single(g, index_at + 48)?); // lfs f0,48(r30) ; fneg
        let index = g.u32(index_at)?;
        let b = fp::neg_double(fp::load_single(g, index_at + 72)?);
        fp::store_single(g, gains - 4, a)?;
        fp::store_single(g, gains, b)?;
        fp::store_single(g, gains + 4, a)?;
        fp::store_single(g, gains + 8, gain_constant)?;
        let generation = g.u32(slot + 20)?;
        // The index is read again for the test (cmpw on the low words).
        if generation as i32 == g.u32(index_at)?.wrapping_add(1) as i32 {
            continue;
        }
        if !crate::delay::resize(g, heap, slot - 20, index.wrapping_add(3))? {
            return Ok(0);
        }
        let fresh = g.u32(index_at)?;
        let (word0, word4) = (g.u32(slot)?, g.u32(slot + 4)?);
        g.set_u32(slot + 16, 0)?;
        g.set_u32(slot + 20, fresh.wrapping_add(1))?;
        g.set_u8(slot + 36, 0)?;
        g.set_u32(slot + 12, word0)?;
        g.set_u32(slot + 32, word4)?;
    }
    if g.u8(at(SECONDARY_LATCH))? != 0 {
        return Ok(1);
    }
    if g.u8(at(OUT_COUNT))? != 0 {
        let mut i = 0u32;
        loop {
            let walk = at(1068 + 4 * i);
            let gains = at(92 + 24 * i);
            let slot = at(OUT_RECORDS + 20 + RECORD_STRIDE * i);
            fpscr.disable_flush_mode_unconditional();
            let shared = fp::load_single(g, at(1084))?; // reloaded every pass
            let own = fp::load_single(g, walk - 8)?;
            fp::store_single(g, gains - 4, own)?; // not negated here
            fp::store_single(g, gains, shared)?;
            let index = g.u32(walk + 4)?;
            if !crate::delay::resize(g, heap, slot - 20, index.wrapping_add(2))? {
                return Ok(0);
            }
            let fresh = g.u32(walk + 4)?;
            i += 1;
            g.set_u32(slot + 16, 0)?;
            g.set_u8(slot + 36, 0)?;
            let (word4, word0) = (g.u32(slot + 4)?, g.u32(slot)?);
            g.set_u32(slot + 20, fresh)?; // the raw index, no +1
            g.set_u32(slot + 32, word4)?;
            g.set_u32(slot + 12, word0)?;
            if i as i32 >= i32::from(g.u8(at(OUT_COUNT))?) {
                break;
            }
        }
    }
    g.set_u8(at(SECONDARY_LATCH), 1)?;
    Ok(1)
}

/// After each stage pass every word of the record moves on by the words consumed.
fn advance_record(g: &mut Guest, record: u32, words: u64) -> Result<()> {
    let step = (words as u32) << 2; // rlwinm r11,r31,2,0,29
    for word in 0..RECORD_WORDS {
        let at = record + 4 * word;
        g.set_u32(at, g.u32(at)?.wrapping_add(step))?;
    }
    Ok(())
}
