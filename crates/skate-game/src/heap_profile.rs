//! `--features heap-profile` (measurement builds only, never a real build; RAM work 11-07): a sampling heap profiler
//! as the global allocator. About every 64 KiB a thread allocates, the allocation that crosses the mark is noted with
//! its call stack (RtlCaptureStackBackTrace: no allocation); freeing it drops the note. With SKATE_HEAP_PROFILE=<file>,
//! a thread rewrites <file> every 20 s: the exe's base, then the live notes grouped by stack as
//! `<bytes> <notes> <return addresses...>`, the most bytes first. Symbolize with dbghelp and the build's PDB.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

const PERIOD: usize = 64 << 10;
const FRAMES: usize = 24;
const SLOTS: usize = 1 << 18;
const PROBES: usize = 64;
const EMPTY: usize = 0;
const GONE: usize = 1;

pub(crate) struct Sampling;

static ON: AtomicBool = AtomicBool::new(false);
static PTRS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(EMPTY) }; SLOTS];
static WEIGHTS: [AtomicUsize; SLOTS] = [const { AtomicUsize::new(0) }; SLOTS];
static STACKS: [[AtomicUsize; FRAMES]; SLOTS] = [const { [const { AtomicUsize::new(0) }; FRAMES] }; SLOTS];

thread_local! {
    /// Bytes this thread may still allocate before its next note; usize::MAX while the reporter runs.
    static UNTIL: Cell<usize> = const { Cell::new(PERIOD) };
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn RtlCaptureStackBackTrace(skip: u32, count: u32, frames: *mut *mut std::ffi::c_void, hash: *mut u32) -> u16;
    fn GetModuleHandleW(name: *const u16) -> *mut std::ffi::c_void;
}

fn slot_of(ptr: usize) -> usize {
    (ptr >> 4).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (usize::BITS - SLOTS.trailing_zeros())
}

fn note(ptr: usize, size: usize) {
    let weight = UNTIL
        .try_with(|until| {
            let left = until.get();
            if size < left {
                until.set(left - size);
                return 0;
            }
            until.set(PERIOD);
            size.max(PERIOD)
        })
        .unwrap_or(0);
    if weight == 0 {
        return;
    }
    let mut frames = [std::ptr::null_mut(); FRAMES];
    // SAFETY: `frames` holds FRAMES pointers; the call writes at most that many.
    let got = unsafe { RtlCaptureStackBackTrace(2, FRAMES as u32, frames.as_mut_ptr(), std::ptr::null_mut()) } as usize;
    let start = slot_of(ptr);
    for probe in 0..PROBES {
        let slot = (start + probe) & (SLOTS - 1);
        let seen = PTRS[slot].load(Relaxed);
        if (seen == EMPTY || seen == GONE) && PTRS[slot].compare_exchange(seen, ptr, Relaxed, Relaxed).is_ok() {
            WEIGHTS[slot].store(weight, Relaxed);
            for (i, frame) in STACKS[slot].iter().enumerate() {
                frame.store(if i < got { frames[i] as usize } else { 0 }, Relaxed);
            }
            return;
        }
    }
}

fn forget(ptr: usize) {
    let start = slot_of(ptr);
    for probe in 0..PROBES {
        let slot = (start + probe) & (SLOTS - 1);
        match PTRS[slot].load(Relaxed) {
            EMPTY => return,
            seen if seen == ptr => {
                let _ = PTRS[slot].compare_exchange(ptr, GONE, Relaxed, Relaxed);
                return;
            }
            _ => {}
        }
    }
}

// SAFETY: every call goes to System with the caller's arguments; the notes only read the returned pointers.
unsafe impl GlobalAlloc for Sampling {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() && ON.load(Relaxed) {
            note(ptr as usize, layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() && ON.load(Relaxed) {
            note(ptr as usize, layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if ON.load(Relaxed) {
            forget(ptr as usize);
        }
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() && ON.load(Relaxed) {
            forget(ptr as usize);
            note(new as usize, new_size);
        }
        new
    }
}

/// From main(): with SKATE_HEAP_PROFILE=<file>, notes from now on and a thread writing <file> every 20 s.
pub(crate) fn start() {
    let Some(path) = std::env::var_os("SKATE_HEAP_PROFILE") else { return };
    ON.store(true, Relaxed);
    let _ = std::thread::Builder::new().name("heap-profile".into()).spawn(move || {
        UNTIL.with(|until| until.set(usize::MAX));
        loop {
            std::thread::sleep(std::time::Duration::from_secs(20));
            let _ = std::fs::write(&path, report());
        }
    });
}

fn report() -> String {
    let mut stacks = std::collections::HashMap::<[usize; FRAMES], (usize, usize)>::new();
    for slot in 0..SLOTS {
        if PTRS[slot].load(Relaxed) <= GONE {
            continue;
        }
        let frames = std::array::from_fn(|i| STACKS[slot][i].load(Relaxed));
        let entry = stacks.entry(frames).or_default();
        entry.0 += WEIGHTS[slot].load(Relaxed);
        entry.1 += 1;
    }
    let mut rows: Vec<_> = stacks.into_iter().collect();
    rows.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    // SAFETY: a null name asks for this process's exe module.
    let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
    let total: usize = rows.iter().map(|r| r.1.0).sum();
    let mut out = format!("base {base:#x} total {total} stacks {}\n", rows.len());
    for (frames, (bytes, notes)) in rows.into_iter().take(400) {
        out += &format!("{bytes} {notes}");
        for frame in frames.iter().take_while(|f| **f != 0) {
            out += &format!(" {frame:#x}");
        }
        out += "\n";
    }
    out
}
