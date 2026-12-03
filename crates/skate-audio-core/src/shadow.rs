//! The answer key for the native ports: the original code and its port run from one guest state,
//! and every byte either one wrote must come out the same.
//!
//! Development only. A shadow site runs the original through [`crate::ppc`] first, notes the bytes
//! it left, puts the guest back, then runs the port and keeps the port's result. `SKATE_AUDIO_SHADOW`
//! turns the sites on; the shipped game never sets it.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::{Error, Guest, Result};

/// `SKATE_AUDIO_SHADOW` is set: shadow sites compare their port against the original.
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // The originals run in the interpreter: without it there is nothing to compare against.
    cfg!(any(test, feature = "interpreter")) && *ON.get_or_init(|| std::env::var_os("SKATE_AUDIO_SHADOW").is_some())
}

/// `SKATE_AUDIO_FALLBACK_TRACE` is set: print each guest function a port reaches through the
/// interpreter fallback (not a port, not a hosted service), once, so a run shows the cold code it
/// still needs.
pub fn note_fallback(target: u32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static SEEN: std::sync::Mutex<std::collections::BTreeSet<u32>> = std::sync::Mutex::new(std::collections::BTreeSet::new());
    if *ON.get_or_init(|| std::env::var_os("SKATE_AUDIO_FALLBACK_TRACE").is_some())
        && SEEN.lock().unwrap_or_else(|p| p.into_inner()).insert(target)
    {
        eprintln!("AUDIO FALLBACK {target:08X}");
    }
}

thread_local! {
    /// The bytes [`undefined`] marked during the running comparison.
    static UNDEFINED: std::cell::RefCell<Vec<Range<u32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The `len` bytes at `at` were copied from bytes the original leaves undefined (a frame slot or a
/// padding word it never writes): they carry whatever the stack held, which a port's run leaves
/// differently, and no reader takes them, so a comparison does not compare them. Outside a
/// comparison it does nothing.
pub fn undefined(g: &Guest, at: u32, len: u32) {
    if g.journaling() {
        UNDEFINED.with(|u| u.borrow_mut().push(at..at.wrapping_add(len)));
    }
}

/// What a shadow site has compared so far, for a test to read back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub calls: u64,
    pub bytes: u64,
}

static TOTALS: std::sync::Mutex<BTreeMap<u32, Totals>> = std::sync::Mutex::new(BTreeMap::new());

/// Every shadowed function's totals, by guest address.
pub fn totals() -> BTreeMap<u32, Totals> {
    TOTALS.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Run `original`, then `port`, from the same guest state, and keep the port's result. An `Err`
/// names `function` and the first differing bytes when the two leave different memory or return
/// different values. Writes inside `dead` are not compared: the frames below the caller's stack
/// pointer, which die with the call, and bytes the original leaves undefined (see the callers).
pub fn compare<C: ?Sized, R: PartialEq + std::fmt::Debug>(
    g: &mut Guest,
    ctx: &mut C,
    function: u32,
    dead: &[Range<u32>],
    original: impl FnOnce(&mut Guest, &mut C) -> Result<R>,
    port: impl FnOnce(&mut Guest, &mut C) -> Result<R>,
) -> Result<R> {
    if g.journaling() {
        return Err(Error::new(function, "shadow: a comparison inside another (only the outermost may record)"));
    }
    let dead = |a: &u32| dead.iter().any(|d| d.contains(a));
    UNDEFINED.with(|u| u.borrow_mut().clear());
    g.begin_journal();
    let want = original(g, ctx);
    let first = g.take_journal();
    let mut after = BTreeMap::new();
    for &(at, len, _) in &first {
        for a in (0..u32::from(len)).map(|k| at.wrapping_add(k)).filter(|a| !dead(a)) {
            after.insert(a, g.u8(a)?);
        }
    }
    g.undo(&first)?;
    g.begin_journal();
    let got = port(g, ctx);
    let second = g.take_journal();
    // A byte only the port wrote: the original left it as it was before both.
    let mut before = BTreeMap::new();
    for &(at, len, old) in &second {
        for k in 0..u32::from(len) {
            before.entry(at.wrapping_add(k)).or_insert(old.to_be_bytes()[k as usize]);
        }
    }
    let mut differ = Vec::new();
    for (&a, &v) in &after {
        let p = g.u8(a)?;
        if p != v {
            differ.push((a, v, p));
        }
    }
    for (&a, &v) in before.iter().filter(|(a, _)| !dead(a) && !after.contains_key(a)) {
        let p = g.u8(a)?;
        if p != v {
            differ.push((a, v, p));
        }
    }
    let undefined = UNDEFINED.with(|u| std::mem::take(&mut *u.borrow_mut()));
    differ.retain(|(a, _, _)| !undefined.iter().any(|u| u.contains(a)));
    {
        let mut totals = TOTALS.lock().unwrap_or_else(|p| p.into_inner());
        let t = totals.entry(function).or_default();
        if t.calls == 0 {
            // Hosts that never read `totals` (the skate-game suite) still show what was reached.
            eprintln!("SHADOW reached {function:08X}");
        }
        t.calls += 1;
        t.bytes += after.len().max(before.len()) as u64;
    }
    let returns_differ = match (&want, &got) {
        (Ok(a), Ok(b)) => a != b,
        (Err(_), Err(_)) => false,
        _ => true,
    };
    if !differ.is_empty() || returns_differ {
        differ.sort_unstable();
        let first: Vec<String> =
            differ.iter().take(8).map(|(a, v, p)| format!("{a:#010x}: original {v:02X} port {p:02X}")).collect();
        let message = format!("shadow: {} bytes differ [{}]; original returned {want:?}, port {got:?}", differ.len(), first.join(", "));
        eprintln!("SHADOW MISMATCH {function:08X}: {message}");
        return Err(Error::new(function, message));
    }
    got
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest() -> Guest {
        Guest::single(0x1000, 0x100)
    }

    #[test]
    fn identical_writes_compare_equal_and_keep_the_ports_bytes() {
        let mut g = guest();
        let r = compare(&mut g, &mut (), 1, &[], |g, _| g.set_u32(0x1010, 7).map(|_| 3), |g, _| g.set_u32(0x1010, 7).map(|_| 3));
        assert_eq!(r, Ok(3));
        assert_eq!(g.u32(0x1010), Ok(7));
    }

    #[test]
    fn bytes_the_port_marks_undefined_are_not_compared() {
        let mut g = guest();
        let r = compare(&mut g, &mut (), 1, &[], |g, _| g.set_u32(0x1010, 7).map(|_| 3), |g, _| {
            g.set_u32(0x1010, 8)?;
            undefined(g, 0x1010, 4);
            Ok(3)
        });
        assert_eq!(r, Ok(3));
        // The mark lasts one comparison.
        let r = compare(&mut g, &mut (), 1, &[], |g, _| g.set_u32(0x1010, 7).map(|_| 3), |g, _| g.set_u32(0x1010, 8).map(|_| 3));
        assert!(r.is_err());
    }

    #[test]
    fn a_byte_only_one_side_wrote_is_a_difference() {
        let mut g = guest();
        g.set_u8(0x1020, 5).unwrap();
        let only_original = compare(&mut g, &mut (), 2, &[], |g, _| g.set_u8(0x1020, 6), |_, _| Ok(()));
        assert!(only_original.unwrap_err().message.contains("0x00001020: original 06 port 05"));
        let mut g = guest();
        let only_port = compare(&mut g, &mut (), 2, &[], |_, _| Ok(()), |g, _| g.set_u16(0x1030, 0x0102));
        assert!(only_port.unwrap_err().message.contains("2 bytes differ"));
    }

    #[test]
    fn the_original_is_undone_before_the_port_runs() {
        let mut g = guest();
        g.set_u32(0x1040, 1).unwrap();
        // The port reads what the original would have changed: it must see the state before both.
        let r = compare(
            &mut g,
            &mut (),
            3,
            &[],
            |g, _| {
                let v = g.u32(0x1040)?;
                g.set_u32(0x1040, v + 1)?;
                g.fill(0x1080, 0xAA, 0x20)
            },
            |g, _| {
                let v = g.u32(0x1040)?;
                g.set_u32(0x1040, v + 1)?;
                g.fill(0x1080, 0xAA, 0x20)
            },
        );
        assert_eq!(r, Ok(()));
        assert_eq!(g.u32(0x1040), Ok(2));
    }

    #[test]
    fn dead_frames_and_different_returns() {
        let mut g = guest();
        let frames = compare(&mut g, &mut (), 4, &[0x1000..0x1010], |g, _| g.set_u32(0x1000, 9), |_, _| Ok(()));
        assert_eq!(frames, Ok(()));
        let returns = compare(&mut g, &mut (), 4, &[], |_, _| Ok(1), |_, _| Ok(2));
        assert!(returns.unwrap_err().message.contains("original returned Ok(1), port Ok(2)"));
    }
}
