//! `SKATE_AUDIO_STAGE_TIMES` (diagnostic): the time each stage of the audio block and of the game
//! side's calls takes, printed as milliseconds per block every 1500 blocks. Off, each stage costs
//! one cached environment check.

use std::cell::RefCell;
use std::time::Instant;

pub(crate) const PATCH: usize = 0;
pub(crate) const GRAINS: usize = 1;
pub(crate) const COMMANDS: usize = 2;
pub(crate) const REVERBS: usize = 3;
pub(crate) const SOURCES: usize = 4;
pub(crate) const PARAMS: usize = 5;
pub(crate) const GRAPH: usize = 6;
pub(crate) const OUTPUT: usize = 7;
pub(crate) const SUBMIT: usize = 8;
pub(crate) const GAME_SETUP: usize = 9;
pub(crate) const GAME_CALL: usize = 10;

const NAMES: [&str; 11] = [
    "patch tick",
    "grains",
    "commands",
    "reverb tasks",
    "source pump",
    "params",
    "graph pass",
    "output pass",
    "submit",
    "game setup",
    "game call",
];

thread_local! {
    static NS: RefCell<[u64; 11]> = const { RefCell::new([0; 11]) };
    /// Per graph kernel (its guest address): nanoseconds and calls.
    static KERNELS: RefCell<std::collections::BTreeMap<u32, [u64; 2]>> = const { RefCell::new(std::collections::BTreeMap::new()) };
}

/// Book one kernel call of `ns` nanoseconds against `f`.
pub(crate) fn kernel(f: u32, ns: u64) {
    KERNELS.with(|k| {
        let mut k = k.borrow_mut();
        let entry = k.entry(f).or_default();
        entry[0] += ns;
        entry[1] += 1;
    });
}

/// The `top` costliest kernels: address, milliseconds per block and calls per block.
pub(crate) fn kernel_report(blocks: u64, top: usize) -> String {
    let blocks = blocks.max(1) as f64;
    KERNELS.with(|k| {
        let mut rows: Vec<(u32, [u64; 2])> = k.borrow().iter().map(|(&f, &v)| (f, v)).collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1[0]));
        let total: u64 = rows.iter().map(|r| r.1[0]).sum();
        let mut parts: Vec<String> = rows
            .iter()
            .take(top)
            .map(|(f, [ns, calls])| format!("{f:08X} {:.3} ({:.1})", *ns as f64 / 1e6 / blocks, *calls as f64 / blocks))
            .collect();
        parts.push(format!("ALL KERNELS {:.3} ms/block in {} kinds", total as f64 / 1e6 / blocks, rows.len()));
        parts.join(" | ")
    })
}

pub(crate) fn on() -> bool {
    env_set!("SKATE_AUDIO_STAGE_TIMES")
}

/// Zero every stage (the first block: what ran before it, the boot, is not counted).
pub(crate) fn reset() {
    NS.with(|s| *s.borrow_mut() = [0; 11]);
    KERNELS.with(|k| k.borrow_mut().clear());
}

/// A stopwatch that books the time since its last mark against a stage.
pub(crate) struct Lap(Option<Instant>);

impl Lap {
    pub(crate) fn start() -> Self {
        Lap(on().then(Instant::now))
    }

    pub(crate) fn mark(&mut self, stage: usize) {
        if let Some(last) = self.0.as_mut() {
            let now = Instant::now();
            NS.with(|s| s.borrow_mut()[stage] += now.duration_since(*last).as_nanos() as u64);
            *last = now;
        }
    }
}

/// Every stage's time in milliseconds per block over `blocks` blocks, on one line.
pub(crate) fn report(blocks: u64) -> String {
    let per_block = |ns: u64| ns as f64 / 1e6 / blocks.max(1) as f64;
    NS.with(|s| {
        let s = s.borrow();
        let mut parts: Vec<String> =
            NAMES.iter().zip(s.iter()).map(|(name, &ns)| format!("{name} {:.3}", per_block(ns))).collect();
        parts.push(format!("TOTAL {:.3} ms/block", per_block(s.iter().sum())));
        parts.join(" | ")
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_report_names_every_stage_and_the_total() {
        let line = super::report(1);
        assert!(line.contains("graph pass") && line.contains("game call") && line.ends_with("ms/block"));
    }
}
