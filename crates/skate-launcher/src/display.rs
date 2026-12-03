//! User 11-12: Settings > Display. How the game opens (in a window, or filling a screen) and on which screen, chosen
//! in the launcher. The choice lives in the game's own `graphics.json` (skate-game graphics_menu.rs GraphicsSettings:
//! `display_mode`, `monitor`), so the launcher and the game's menu always show the same thing, and every installed
//! game version understands it: the game takes no display option, and an unknown option stops it.
use serde_json::{json, Map, Value};
use std::path::Path;

/// The game's three modes, spelled as it saves them.
pub const MODES: [&str; 3] = ["Windowed", "Borderless", "Fullscreen"];

fn load(settings: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_slice(&std::fs::read(settings.join("graphics.json")).ok()?).ok()? { Value::Object(o) => Some(o), _ => None }
}

/// (mode, monitor) as saved; a file without the keys reads as the game's defaults (Windowed, Automatic). None: no
/// graphics.json yet (the game has not run), or one that is not a JSON object, which the game repairs at its next start.
pub fn read(settings: &Path) -> Option<(String, Option<String>)> {
    let o = load(settings)?;
    let mode = o.get("display_mode").and_then(Value::as_str).filter(|m| MODES.contains(m)).unwrap_or(MODES[0]);
    Some((mode.to_owned(), o.get("monitor").and_then(Value::as_str).map(str::to_owned)))
}

/// Changes only what is given and keeps every other key, a newer game's too. `monitor`: Some(None) is Automatic.
/// Never makes the file: without one the game starts with its first-run presets for this PC.
pub fn write(settings: &Path, mode: Option<&str>, monitor: Option<Option<&str>>) -> Result<(), String> {
    let mut o = load(settings).ok_or("The game has no settings to change yet.")?;
    if let Some(mode) = mode {
        if !MODES.contains(&mode) { return Err(format!("{mode} is not one of the game's modes.")); }
        o.insert("display_mode".into(), json!(mode));
    }
    if let Some(monitor) = monitor { o.insert("monitor".into(), json!(monitor)); }
    // whole or not at all, like the game's own saves: a temp file beside it, renamed over it
    let (file, temp) = (settings.join("graphics.json"), settings.join("graphics.json.launcher-tmp"));
    std::fs::write(&temp, serde_json::to_vec(&o).map_err(|e| e.to_string())?)
        .and_then(|_| std::fs::rename(&temp, &file))
        .map_err(|e| { let _ = std::fs::remove_file(&temp); format!("The display setting could not be saved ({e}).") })
}

/// "Display 2 (2560 × 1440)": the number Windows gives the screen (the digits ending `\\.\DISPLAY2`) and its size.
fn label(m: &crate::system::Monitor) -> String {
    let number = m.name.rsplit(|c: char| !c.is_ascii_digit()).next().unwrap_or("");
    let name = if number.is_empty() { m.name.clone() } else { format!("Display {number}") };
    format!("{name} ({} × {})", m.width, m.height)
}

/// The page's `display` message. `ready`: there is a graphics.json to change (the game has run once). `locked`: the
/// game is running, and saves the file itself. A saved monitor that is not in `monitors` (unplugged) stays the choice.
pub fn message(settings: Option<&Path>, monitors: &[crate::system::Monitor], game_running: bool) -> Value {
    let saved = settings.and_then(read);
    let (mode, monitor) = saved.clone().unwrap_or((MODES[0].to_owned(), None));
    let monitors: Vec<Value> = monitors.iter().map(|m| json!({"name": m.name, "label": label(m), "primary": m.primary})).collect();
    json!({"type": "display", "ready": saved.is_some(), "locked": game_running, "mode": mode, "monitor": monitor, "monitors": monitors})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("s3r-d-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_change_keeps_every_other_key_and_never_makes_the_file() {
        let dir = temp("change");
        assert!(read(&dir).is_none() && write(&dir, Some("Windowed"), None).is_err());
        assert!(!dir.join("graphics.json").exists(), "the game's first-run presets need the file to be missing");
        std::fs::write(dir.join("graphics.json"), br#"{"fsr":true,"display_mode":"Fullscreen","width":1920,"from_a_newer_game":[1,2]}"#).unwrap();
        assert_eq!(read(&dir), Some(("Fullscreen".into(), None)));
        write(&dir, Some("Borderless"), None).unwrap();
        write(&dir, None, Some(Some(r"\\.\DISPLAY2"))).unwrap();
        let saved: Value = serde_json::from_slice(&std::fs::read(dir.join("graphics.json")).unwrap()).unwrap();
        assert_eq!(saved, json!({"fsr": true, "display_mode": "Borderless", "width": 1920, "from_a_newer_game": [1, 2], "monitor": r"\\.\DISPLAY2"}));
        assert_eq!(read(&dir), Some(("Borderless".into(), Some(r"\\.\DISPLAY2".into()))));
        write(&dir, None, Some(None)).unwrap();
        assert_eq!(read(&dir), Some(("Borderless".into(), None)), "Automatic is null");
        assert!(write(&dir, Some("Tiny"), None).is_err(), "only the game's three modes");
        assert_eq!(read(&dir), Some(("Borderless".into(), None)));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temp file left");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_file_is_left_for_the_game_to_repair() {
        let dir = temp("damaged");
        for bad in [&b"{"[..], b"[]", b""] {
            std::fs::write(dir.join("graphics.json"), bad).unwrap();
            assert!(read(&dir).is_none() && write(&dir, Some("Windowed"), None).is_err());
            assert_eq!(std::fs::read(dir.join("graphics.json")).unwrap(), bad);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_page_hears_the_choice_the_monitors_and_whether_it_can_change() {
        let dir = temp("message");
        let monitors = [crate::system::Monitor { name: r"\\.\DISPLAY1".into(), width: 1920, height: 1080, primary: true },
                        crate::system::Monitor { name: r"\\.\DISPLAY2".into(), width: 2560, height: 1440, primary: false }];
        let never_run = message(Some(dir.as_path()), &monitors, false);
        assert_eq!((never_run["type"].as_str(), never_run["ready"].as_bool(), never_run["locked"].as_bool()), (Some("display"), Some(false), Some(false)));
        std::fs::write(dir.join("graphics.json"), br#"{"monitor":"\\\\.\\DISPLAY3"}"#).unwrap();
        let m = message(Some(dir.as_path()), &monitors, true);
        assert_eq!((m["ready"].as_bool(), m["locked"].as_bool(), m["mode"].as_str()), (Some(true), Some(true), Some("Windowed")));
        assert_eq!(m["monitor"], r"\\.\DISPLAY3", "an unplugged monitor stays the choice");
        assert_eq!(m["monitors"][0], json!({"name": r"\\.\DISPLAY1", "label": "Display 1 (1920 × 1080)", "primary": true}));
        assert_eq!(m["monitors"][1], json!({"name": r"\\.\DISPLAY2", "label": "Display 2 (2560 × 1440)", "primary": false}));
        assert_eq!(message(None, &monitors, false)["ready"], false, "no saves folder yet");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The spellings are the game's own (skate-game graphics_menu.rs `DisplayMode`, serde's variant names).
    #[test]
    fn the_three_modes_are_spelled_as_the_game_saves_them() {
        assert_eq!(MODES, ["Windowed", "Borderless", "Fullscreen"]);
    }
}
