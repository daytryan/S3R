//! Dev diagnostic for porting the boot (built only with the `provenance` feature): the phase that
//! last wrote each guest byte, and, per reading phase, the bytes it read that another phase wrote.
//! A phase is a static initializer or boot entry (its function address), 1 for the native set-up
//! between them, 2 for gameplay after the boot. The report says which initializers' writes the
//! audio boot and gameplay read, which is the part of the boot a native boot has to reproduce.

use std::collections::HashMap;

/// Native set-up between the boot's guest calls.
pub const NATIVE: u32 = 1;
/// Everything after the boot.
pub const PLAY: u32 = 2;

#[derive(Clone, Debug, Default)]
pub struct Provenance {
    /// The writer of each byte by 4 KiB page (0: none recorded).
    pages: HashMap<u32, Box<[u32]>>,
    /// The phase running now.
    phase: u32,
    /// `(reader, writer)` → (bytes read, first address).
    reads: HashMap<(u32, u32), (u64, u32)>,
    /// Phase → what it is.
    names: HashMap<u32, String>,
}

impl Provenance {
    pub fn enter(&mut self, phase: u32, name: impl FnOnce() -> String) {
        self.phase = phase;
        self.names.entry(phase).or_insert_with(name);
    }

    pub fn wrote(&mut self, ea: u32, len: usize) {
        let phase = self.phase;
        for k in 0..len as u32 {
            let at = ea.wrapping_add(k);
            let page = self.pages.entry(at >> 12).or_insert_with(|| vec![0; 4096].into_boxed_slice());
            page[(at & 0xFFF) as usize] = phase;
        }
    }

    pub fn read(&mut self, ea: u32, len: usize) {
        let stack = crate::game::GAME_STACK..crate::game::GAME_STACK + crate::game::GAME_STACK_BYTES;
        for k in 0..len as u32 {
            let at = ea.wrapping_add(k);
            // Another phase's bytes on the stack are what its frames left: garbage, not a dependency.
            if stack.contains(&at) {
                continue;
            }
            let Some(page) = self.pages.get(&(at >> 12)) else { continue };
            let writer = page[(at & 0xFFF) as usize];
            if writer != 0 && writer != self.phase {
                self.reads.entry((self.phase, writer)).or_insert((0, at)).0 += 1;
            }
        }
    }

    /// `name<TAB>phase<TAB>what` lines, then `read<TAB>reader<TAB>writer<TAB>bytes<TAB>first`.
    pub fn report(&self) -> String {
        let mut names: Vec<_> = self.names.iter().collect();
        names.sort();
        let mut reads: Vec<_> = self.reads.iter().collect();
        reads.sort();
        let mut out = String::new();
        for (phase, what) in names {
            out += &format!("name\t{phase:08X}\t{what}\n");
        }
        for ((reader, writer), (bytes, first)) in reads {
            out += &format!("read\t{reader:08X}\t{writer:08X}\t{bytes}\t{first:08X}\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_names_the_last_other_writer_only() {
        let mut p = Provenance::default();
        p.enter(0x10, || "a".into());
        p.wrote(0x1000, 4);
        p.read(0x1000, 4);
        p.enter(0x20, || "b".into());
        p.wrote(0x1002, 1);
        p.enter(PLAY, || "play".into());
        p.read(0x1000, 4);
        p.read(0x2000, 4);
        assert_eq!(p.reads.get(&(0x10, 0x10)), None);
        assert_eq!(p.reads.get(&(PLAY, 0x10)), Some(&(3, 0x1000)));
        assert_eq!(p.reads.get(&(PLAY, 0x20)), Some(&(1, 0x1002)));
        assert!(p.report().contains("read\t00000002\t00000010\t3\t00001000"));
    }
}
