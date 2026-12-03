//! Skate 3 audio graph, ported from the shadow-verified native C++.
//!
//! Source: `skate3recomp-dev/src/skate3_audio_native.cpp`, each function of which was
//! checked against the original recompiled body under the shadow harness before being
//! translated here. Offsets come from `docs/rw_audio_structs.h` and are asserted below the
//! way `docs/rw_audio_structs_check.c` asserts them in C.
//!
//! Everything here operates on **guest memory**: big-endian, byte-addressed, at guest
//! addresses. That is deliberate rather than idiomatic. These are recovered layouts with
//! asserted offsets, and Phase 4's per-function criterion compares *bytes* against the
//! verified C++ — so a byte-addressed view makes that comparison direct, instead of routing
//! it through a serialisation step that could hide a discrepancy of its own.
//!
//! Unsafe is not forbidden crate-wide the way it is in `skate-audio-formats`, because the
//! DSP modules will scope `unsafe` to intrinsic calls. Nothing in this file needs it.

/// perf 10-19: whether the trace/debug switch `$name` is set, read once per process (each use site has its own):
/// several sit on per-kernel and per-voice paths, where `env::var_os` takes the environment lock every call.
macro_rules! env_set {
    ($name:literal) => {{
        static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *SET.get_or_init(|| std::env::var_os($name).is_some())
    }};
}

pub mod bitstream;
pub mod buffers;
pub mod counter;
pub mod cursors;
pub mod delay;
pub mod eval;
pub mod fp;
pub mod leaves;
pub mod mem;
pub mod player;
#[cfg(feature = "provenance")]
pub mod provenance;
pub mod scheduler;
pub mod system;

/// The mixer's buffering and clearing layer.
///
/// Gated on x86_64 for one reason, and it is not SIMD: every body in these two modules emits
/// `ctx.fpscr.disableFlushModeUnconditional()` where the original does, through [`vmx::Fpscr`],
/// which models MXCSR. That is load-bearing rather than decorative — `rex/ppc/context.h` carries
/// flush-to-zero and denormals-are-zero on the **scalar** side too (see [`fp`]'s module note), so a
/// port that ran under Rust's default MXCSR would differ from the recomp on any denormal that
/// reached it. `dsp::biquad` adds a constant to every feed-forward sum for exactly that reason,
/// which is direct evidence denormals occur in this data.
///
/// [`ring::copy_from_ring`] and [`ring::fill_segments`] contain no float work at all and would run
/// anywhere; they are here because they share a structure with [`ring::fill_tail`], which does.
#[cfg(target_arch = "x86_64")]
pub mod mix;
#[cfg(target_arch = "x86_64")]
pub mod ring;

/// The VMX128 layer and the DSP kernels that stand on it.
///
/// Gated on x86_64 because they are a translation of RexGlue's **x86 lowering**, not of Xenon:
/// `core::arch::x86_64` has each of RexGlue's SSE4.1/FMA intrinsics one-for-one, which is the
/// entire reason `docs/vmx128-exactness.md` could measure the translation bit-identical. ARM64 is
/// out of scope there for the same reason and by the same decision (`docs/PLAN.md` non-goals): its
/// rule 4 behaviour would have to be re-measured before anything could be claimed about it.
#[cfg(target_arch = "x86_64")]
pub mod dsp;
#[cfg(target_arch = "x86_64")]
pub mod vmx;

/// The two-source crossfade and the mix dispatcher that runs it through a stage descriptor.
///
/// Gated with the rest: vector work under the guest's flush mode.
#[cfg(target_arch = "x86_64")]
pub mod crossfade;
/// The per-channel filter stages, which stand on [`dsp::biquad`] and [`mathlib::Trig`].
///
/// Gated with the rest for the same reason: both bodies normalise a cutoff with `fdivs`/`fmuls` and
/// clear their history with a rodata single, all under the guest's flush mode held through
/// [`vmx::Fpscr`], and the kernel they call adds a denormal-avoidance bias for that exact reason.
#[cfg(target_arch = "x86_64")]
pub mod filters;
/// The spatial layer, the gain plumbing under it, and the guest math leaves they call.
///
/// Gated on x86_64 for the same reason [`mix`] and [`ring`] are, and it is again not SIMD: every
/// body in these three modules is scalar float work that runs under the guest's flush mode, held
/// through [`vmx::Fpscr`]. `sub_82B453D8` and `sub_82B45788` both take a `fsqrts` of a sum that can
/// be denormal, and `sub_82F4DE80` subtracts two doubles whose difference can be; under Rust's
/// default MXCSR those would keep a denormal the recomp flushes to zero.
#[cfg(target_arch = "x86_64")]
pub mod gains;
#[cfg(target_arch = "x86_64")]
pub mod mathlib;
#[cfg(target_arch = "x86_64")]
pub mod spatial;
/// The one-pole filter stage and the dispatcher that runs it over a descriptor.
///
/// Gated with the rest: the stage is VMX128 work under the guest's flush mode.
#[cfg(target_arch = "x86_64")]
pub mod stage;

/// The scatter-mixer, which composes [`dsp::scale`]'s two kernels and [`mem::memset`].
///
/// Gated with them, because it calls them.
#[cfg(target_arch = "x86_64")]
pub mod routing;

/// One contribution's republish into its owner's running total, which reaches the image's log10.
///
/// Gated with the rest: every value it touches is single-rounded float work under the guest's flush
/// mode, held through [`vmx::Fpscr`].
#[cfg(target_arch = "x86_64")]
pub mod contributions;

/// The output stage — route, interleave, ramp once, clamp — which composes the modules around it.
///
/// Gated with them, because it calls them.
#[cfg(target_arch = "x86_64")]
pub mod output;

/// Voice and handle lifecycle, which reaches the gather and the fold's single-rounded adds.
///
/// Gated with them: it calls the x86 modules.
#[cfg(target_arch = "x86_64")]
pub mod voices;

/// The bus mixers: a source's channels into bus blocks, and a descriptor's into 1 KB runs.
#[cfg(target_arch = "x86_64")]
pub mod bus;

/// A speaker layout's parameter blocks expanded into per-channel slots.
#[cfg(target_arch = "x86_64")]
pub mod layout;

/// Per-channel mean-square and peak meters over ring histories, and the tick that runs them.
#[cfg(target_arch = "x86_64")]
pub mod meters;

/// A voice's pitch ratio and fractional position, single-rounded float work under the flush mode.
#[cfg(target_arch = "x86_64")]
pub mod pitch;

/// Planar channels into interleaved frames, the last shuffle before the driver.
///
/// Gated with the rest because every sample passes through an `lfs`/`stfs` pair under the guest's
/// flush mode, held through [`vmx::Fpscr`] by the kernels around it.
#[cfg(target_arch = "x86_64")]
pub mod interleave;

/// One contiguous span of guest memory.
#[derive(Clone, Debug)]
pub struct Segment {
    pub base: u32,
    pub bytes: Vec<u8>,
}

/// Guest memory as a set of spans.
///
/// Segmented rather than one flat slice, and that correction came from real data: the first
/// recorded vector put a buffer-pair object at `0x7018E110` on the guest stack with its buffers
/// at `0x401736D0` on the heap — about 768 MB apart, which no single slice can span. The flat
/// model was an assumption, and eleven synthetic tests passed against it happily because they
/// used one tidy contiguous window.
#[derive(Clone, Debug, Default)]
pub struct Guest {
    segments: Vec<Segment>,
    /// `(base, end, segment)` sorted by base; rebuilt whenever the layout changes.
    index: Vec<(u32, u64, usize)>,
    /// No two segments overlap, so at most one can contain any address and the indexed lookup
    /// returns exactly what the linear scan would.
    disjoint: bool,
    /// The segment of the previous hit; consecutive accesses are almost always to the same one.
    last: std::cell::Cell<usize>,
    /// [`Self::fetch`]'s own last hit, so instruction fetches don't evict the data accesses' one.
    fetch_last: std::cell::Cell<usize>,
    /// The hit before [`Self::last`]: guest code alternates between its stack and an object.
    last2: std::cell::Cell<usize>,
    /// While [`shadow::compare`] records: every write's address, length (1..=8) and the bytes it
    /// replaced, oldest first; longer writes are split into 8-byte pieces. `None` otherwise.
    journal: Option<Vec<(u32, u8, u64)>>,
    /// `provenance` builds: who last wrote each byte, and which phases read whose bytes.
    #[cfg(feature = "provenance")]
    provenance: std::cell::RefCell<Option<Box<provenance::Provenance>>>,
}

/// Out-of-window access, reported rather than panicking silently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub address: u32,
    pub message: String,
}

impl Error {
    pub fn new(address: u32, message: impl Into<String>) -> Self {
        Self {
            address,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "at {:#010x}: {}", self.address, self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

impl Guest {
    /// A single span, which is what the unit tests want.
    pub fn single(base: u32, len: usize) -> Self {
        Self::from_segments(vec![Segment {
            base,
            bytes: vec![0u8; len],
        }])
    }

    pub fn from_segments(segments: Vec<Segment>) -> Self {
        let mut guest = Self {
            segments,
            ..Self::default()
        };
        guest.reindex();
        guest
    }

    /// Add a span, or overwrite an existing one with the same base.
    pub fn put(&mut self, base: u32, bytes: Vec<u8>) {
        match self.segments.iter_mut().find(|s| s.base == base) {
            Some(s) => s.bytes = bytes,
            None => self.segments.push(Segment { base, bytes }),
        }
        self.reindex();
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    fn reindex(&mut self) {
        self.index = self
            .segments
            .iter()
            .enumerate()
            .map(|(i, s)| (s.base, u64::from(s.base) + s.bytes.len() as u64, i))
            .collect();
        self.index.sort_unstable_by_key(|&(base, _, _)| base);
        self.disjoint = self
            .index
            .windows(2)
            .all(|pair| pair[0].1 <= u64::from(pair[1].0));
        self.last.set(0);
        self.fetch_last.set(0);
        self.last2.set(0);
    }

    /// An instruction word: [`Self::u32`] with a cache of its own.
    #[inline]
    pub fn fetch(&self, ea: u32) -> Result<u32> {
        let i = self.fetch_last.get();
        if let Some(s) = self.segments.get(i) {
            let o = ea.wrapping_sub(s.base) as usize;
            if ea >= s.base && o + 4 <= s.bytes.len() {
                let b = &s.bytes[o..o + 4];
                return Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
            }
        }
        let (i, o) = self.locate(ea, 4)?;
        self.fetch_last.set(i);
        let b = &self.segments[i].bytes;
        Ok(u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]))
    }

    fn locate(&self, ea: u32, len: usize) -> Result<(usize, usize)> {
        if self.disjoint {
            // No `off + len`: a guest length near usize::MAX would wrap past the check (overflow checks are off
            // in release) and leave the slice to panic.
            let fits = |i: usize| {
                let s = &self.segments[i];
                ea >= s.base && len <= s.bytes.len() && (ea - s.base) as usize <= s.bytes.len() - len
            };
            let last = self.last.get();
            if last < self.segments.len() && fits(last) {
                return Ok((last, (ea - self.segments[last].base) as usize));
            }
            let last2 = self.last2.get();
            if last2 < self.segments.len() && fits(last2) {
                self.last2.set(last);
                self.last.set(last2);
                return Ok((last2, (ea - self.segments[last2].base) as usize));
            }
            // The only candidate is the segment with the greatest base not above `ea`.
            let at = self.index.partition_point(|&(base, _, _)| base <= ea);
            if at > 0 {
                let i = self.index[at - 1].2;
                if fits(i) {
                    self.last2.set(last);
                    self.last.set(i);
                    return Ok((i, (ea - self.segments[i].base) as usize));
                }
            }
            return Err(Error::new(ea, "no segment covers this address"));
        }
        for (i, s) in self.segments.iter().enumerate() {
            if ea >= s.base && len <= s.bytes.len() {
                let off = (ea - s.base) as usize;
                if off <= s.bytes.len() - len {
                    return Ok((i, off));
                }
            }
        }
        Err(Error::new(ea, "no segment covers this address"))
    }

    pub fn u32(&self, ea: u32) -> Result<u32> {
        let (i, o) = self.locate(ea, 4)?;
        self.traced(ea, 4);
        let b = &self.segments[i].bytes;
        Ok(u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]))
    }

    pub fn set_u32(&mut self, ea: u32, value: u32) -> Result<()> {
        let (i, o) = self.locate(ea, 4)?;
        self.note(i, o, ea, 4);
        self.segments[i].bytes[o..o + 4].copy_from_slice(&value.to_be_bytes());
        Ok(())
    }

    /// Journal the `len` bytes at `(i, o)` before they are overwritten (only while recording).
    #[inline]
    fn note(&mut self, i: usize, o: usize, ea: u32, len: usize) {
        #[cfg(feature = "provenance")]
        if let Some(p) = self.provenance.get_mut().as_mut() {
            p.wrote(ea, len);
        }
        if let Some(journal) = self.journal.as_mut() {
            for (k, chunk) in self.segments[i].bytes[o..o + len].chunks(8).enumerate() {
                let mut old = [0u8; 8];
                old[..chunk.len()].copy_from_slice(chunk);
                journal.push((ea.wrapping_add(8 * k as u32), chunk.len() as u8, u64::from_be_bytes(old)));
            }
        }
    }

    /// `provenance` builds: count a read of `len` bytes at `ea` against their writer.
    #[inline]
    fn traced(&self, _ea: u32, _len: usize) {
        #[cfg(feature = "provenance")]
        if let Ok(mut p) = self.provenance.try_borrow_mut() {
            if let Some(p) = p.as_mut() {
                p.read(_ea, _len);
            }
        }
    }

    /// `provenance` builds with `SKATE_PROVENANCE_OUT` set: start tracing. A no-op otherwise.
    pub fn trace_provenance(&self) {
        #[cfg(feature = "provenance")]
        if std::env::var_os("SKATE_PROVENANCE_OUT").is_some() {
            let mut p = self.provenance.borrow_mut();
            if p.is_none() {
                *p = Some(Box::default());
            }
        }
    }

    /// `provenance` builds: attribute later writes to `phase` (a function address; 1 native
    /// set-up, 2 gameplay), named once. A no-op otherwise.
    #[inline]
    pub fn phase(&self, _phase: u32, _name: impl FnOnce() -> String) {
        #[cfg(feature = "provenance")]
        if let Some(p) = self.provenance.borrow_mut().as_mut() {
            p.enter(_phase, _name);
        }
    }

    /// `provenance` builds: write the report to `SKATE_PROVENANCE_OUT`. A no-op otherwise.
    pub fn write_provenance(&self) {
        #[cfg(feature = "provenance")]
        if let (Some(path), Some(p)) = (std::env::var_os("SKATE_PROVENANCE_OUT"), self.provenance.borrow().as_ref()) {
            let _ = std::fs::write(path, p.report());
        }
    }

    /// Start recording every write; [`Self::take_journal`] ends it. Segment layout changes
    /// ([`Self::put`]) are not recorded.
    pub fn begin_journal(&mut self) {
        self.journal = Some(Vec::new());
    }

    /// A shadow comparison is recording.
    pub fn journaling(&self) -> bool {
        self.journal.is_some()
    }

    /// Stop recording: the writes since [`Self::begin_journal`], oldest first.
    pub fn take_journal(&mut self) -> Vec<(u32, u8, u64)> {
        self.journal.take().unwrap_or_default()
    }

    /// Put back what `journal`'s writes replaced, newest first, without recording.
    pub fn undo(&mut self, journal: &[(u32, u8, u64)]) -> Result<()> {
        let recording = self.journal.take();
        for &(ea, len, old) in journal.iter().rev() {
            let (i, o) = self.locate(ea, len as usize)?;
            self.segments[i].bytes[o..o + len as usize].copy_from_slice(&old.to_be_bytes()[..len as usize]);
        }
        self.journal = recording;
        Ok(())
    }

    /// `lfd`/`ld`: eight big-endian bytes.
    ///
    /// Added for [`fp::load_double`], which `mathlib::floor` needs: `sub_82F4DE80` reaches its two
    /// pool constants with `lfd`, and splitting that into two `u32` reads would invent a byte order
    /// for the halves that the guest does not have.
    pub fn u64(&self, ea: u32) -> Result<u64> {
        let (i, o) = self.locate(ea, 8)?;
        self.traced(ea, 8);
        let b = &self.segments[i].bytes;
        Ok(u64::from_be_bytes([
            b[o],
            b[o + 1],
            b[o + 2],
            b[o + 3],
            b[o + 4],
            b[o + 5],
            b[o + 6],
            b[o + 7],
        ]))
    }

    pub fn set_u64(&mut self, ea: u32, value: u64) -> Result<()> {
        let (i, o) = self.locate(ea, 8)?;
        self.note(i, o, ea, 8);
        self.segments[i].bytes[o..o + 8].copy_from_slice(&value.to_be_bytes());
        Ok(())
    }

    pub fn u16(&self, ea: u32) -> Result<u16> {
        let (i, o) = self.locate(ea, 2)?;
        self.traced(ea, 2);
        let b = &self.segments[i].bytes;
        Ok(u16::from_be_bytes([b[o], b[o + 1]]))
    }

    pub fn set_u16(&mut self, ea: u32, value: u16) -> Result<()> {
        let (i, o) = self.locate(ea, 2)?;
        self.note(i, o, ea, 2);
        self.segments[i].bytes[o..o + 2].copy_from_slice(&value.to_be_bytes());
        Ok(())
    }

    pub fn u8(&self, ea: u32) -> Result<u8> {
        let (i, o) = self.locate(ea, 1)?;
        self.traced(ea, 1);
        Ok(self.segments[i].bytes[o])
    }

    pub fn set_u8(&mut self, ea: u32, value: u8) -> Result<()> {
        let (i, o) = self.locate(ea, 1)?;
        self.note(i, o, ea, 1);
        self.segments[i].bytes[o] = value;
        Ok(())
    }

    /// `f32` from the guest's big-endian bits, without touching the value.
    pub fn f32(&self, ea: u32) -> Result<f32> {
        Ok(f32::from_bits(self.u32(ea)?))
    }

    pub fn fill(&mut self, ea: u32, value: u8, len: u32) -> Result<()> {
        let (i, o) = self.locate(ea, len as usize)?;
        self.note(i, o, ea, len as usize);
        self.segments[i].bytes[o..o + len as usize].fill(value);
        Ok(())
    }

    /// The bytes of the span starting exactly at `base`, for comparing against a recorded
    /// expectation.
    pub fn span(&self, base: u32, len: usize) -> Result<&[u8]> {
        let (i, o) = self.locate(base, len)?;
        self.traced(base, len);
        Ok(&self.segments[i].bytes[o..o + len])
    }

    /// Write a block of bytes at `ea`, all or nothing.
    ///
    /// The byte-granular counterpart of [`Guest::span`], added for [`crate::vmx`]: a `stvx128` is
    /// sixteen bytes at one address and a `stvlx128` is a run of one to sixteen, neither of which
    /// decomposes into word stores without inventing an order the guest does not have.
    pub fn set_span(&mut self, ea: u32, bytes: &[u8]) -> Result<()> {
        let (i, o) = self.locate(ea, bytes.len())?;
        self.note(i, o, ea, bytes.len());
        self.segments[i].bytes[o..o + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }

    /// The host address of the `len` bytes at `ea`, for a kernel that loads and stores them itself in
    /// the guest's own order: `None` when no one segment holds them, or when a write must be recorded
    /// (a shadow journal, provenance) and the caller has to go through the checked accessors.
    /// `Vec::as_mut_ptr` makes no reference to the bytes, so two windows into one segment stay valid
    /// together.
    pub(crate) fn raw_window(&mut self, ea: u32, len: usize) -> Option<*mut u8> {
        if self.journal.is_some() {
            return None;
        }
        #[cfg(feature = "provenance")]
        if self.provenance.get_mut().is_some() {
            return None;
        }
        let (i, o) = self.locate(ea, len).ok()?;
        Some(unsafe { self.segments[i].bytes.as_mut_ptr().add(o) })
    }
}

#[cfg(test)]
mod guest_tests {
    use super::Guest;

    #[test]
    fn a_length_that_wraps_the_offset_is_refused_not_a_panic() {
        // The guest hands lengths at full register width (`mem::memcpy`'s `len as usize`): off + len wrapped to a
        // small number passed the old bounds check and the slice then panicked.
        let g = Guest::single(0x4000_0000, 0x100);
        assert!(g.span(0x4000_0010, usize::MAX - 0xF).is_err());
        assert!(g.span(0x4000_0010, usize::MAX).is_err());
        let overlapping = Guest::from_segments(vec![
            super::Segment { base: 0x4000_0000, bytes: vec![0; 0x100] },
            super::Segment { base: 0x4000_0080, bytes: vec![0; 0x100] },
        ]);
        assert!(overlapping.span(0x4000_0010, usize::MAX - 0xF).is_err());
        assert_eq!(g.span(0x4000_00F0, 0x10).unwrap().len(), 0x10);
        assert!(g.span(0x4000_00F0, 0x11).is_err());
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::Guest;

    /// Guest addresses used by the tests. The window is flat, so everything lives inside it.
    pub const BASE: u32 = 0x4000_0000;
    pub const SYSTEM: u32 = 0x4000_0000;
    pub const RING: u32 = 0x4000_0200;
    pub const PLAYER: u32 = 0x4000_0400;
    pub const PACKET_A: u32 = 0x4000_0600;
    pub const PACKET_B: u32 = 0x4000_0620;
    pub const PARAMS: u32 = 0x4000_0700;
    pub const SOURCE: u32 = 0x4000_0740;

    pub fn guest() -> Guest {
        let mut g = Guest::single(BASE, 0x800);
        wire(&mut g);
        g
    }

    /// A player wired to a system with an empty ring, and a source object.
    pub fn wire(g: &mut Guest) {
        g.set_u32(PLAYER + crate::system::PLAYER_SYSTEM, SYSTEM)
            .unwrap();
        g.set_u32(SYSTEM + crate::system::SYSTEM_CMD_BUFFER, RING)
            .unwrap();
        g.set_u32(SYSTEM + crate::system::SYSTEM_CMD_WRITE_OFF, 0)
            .unwrap();
        g.set_u32(PLAYER + crate::player::PLAYER_SOURCE, SOURCE)
            .unwrap();
    }
}

/// The `.csi` symbol tables at run time: install a project, resolve a symbol into a slot.
/// Unverified new work; see the module note.
pub mod symbols;

/// Patch banks at run time: load an `.abk`, post to an object, spawn evaluator instances.
/// Unverified new work; see the module note.
pub mod patch;

/// The evaluator voice op and the voice-object helpers, against a host voice device.
/// Unverified; see the module note.
pub mod voice;

/// A stream object's frame delivery with a host fill function. Unverified; see the module note.
pub mod stream;

/// SndPlayer1's block render and fade. Unverified; see the module note.
pub mod sndplayer;

/// A voice graph's per-block pass and node mixer fill. Unverified; see the module note.
pub mod graph;

/// The voice classes' kernels by address, a GraphHost for a voice graph. Routing unverified.
pub mod kernels;

/// Voice graph construction: the module classes' sizes and constructors, the builder and its install
/// command. Unverified; see the module note.
pub mod modules;

/// The voice module classes: registration, cooked parameter defaults, and a parameter's default block.
/// Unverified; see the module note.
pub mod classes;

/// The voice device's open: a voice object over a built module graph, its sends and angles. Unverified;
/// see the module note.
pub mod device;

/// Audio-thread command dispatch and snapshot drain (`sub_82B48530`, phase four).
pub mod commands;
/// Dac snapshot publication and completed-pass close-out (`sub_82B219E8`).
pub mod dac;
/// Decoded resident PCM cursors used by the recovered SndPlayer1 stream fill.
pub mod pcm;
/// Resident SndPlayer1 play-command branch (`sub_82B32DC8`).
pub mod play;
/// A continuously pumpable worker fixture for exercising the recovered final output graph on a
/// host device. It is deliberately a probe signal, not a replacement for authored game voices.
#[cfg(target_arch = "x86_64")]
pub mod probe;
/// SndPlayer1 segment-ring stream pump (`sub_82B31EE0`).
pub mod pump;
/// The recovered five-phase `rw_system` audio-thread block driver.
pub mod runtime;
/// The Dac worker's double-buffer PCM handoff.
pub mod worker;

/// Single-owner authored bank evaluator, voice graphs, decoded streams and Dac output.
#[cfg(target_arch = "x86_64")]
pub mod authored;

/// Retail board rolling: the grain player over `grains.big`, its seek reader and the board math.
#[cfg(target_arch = "x86_64")]
pub mod grain;

/// The retail MixMap mixer: controller inputs → every gain/pitch/filter output word.
///
/// Gated with the float modules: its evaluation holds the guest flush mode through [`vmx::Fpscr`].
#[cfg(target_arch = "x86_64")]
pub mod mixmap;

/// A Xenon PowerPC interpreter for running the title's own game-side audio code.
#[cfg(target_arch = "x86_64")]
pub mod ppc;
#[cfg(target_arch = "x86_64")]
pub mod environment;
#[cfg(target_arch = "x86_64")]
pub mod game;
pub mod attrib;
/// The answer key for the native ports: original and port from one state, byte for byte.
pub mod shadow;
/// ReverbModel1's block and task, ported (they ran in [`ppc`] before).
#[cfg(target_arch = "x86_64")]
pub mod reverb;
/// The environment network's parameter modulators, ported.
#[cfg(target_arch = "x86_64")]
pub mod modulators;
/// The audio game side, ported function by function (it ran in [`ppc`] before).
#[cfg(target_arch = "x86_64")]
pub(crate) mod side;
/// `SKATE_AUDIO_STAGE_TIMES`: where an audio block's time goes (diagnostic).
pub(crate) mod stage_times;
