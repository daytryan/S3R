//! TutorialInstructionHUD (screen 50, hud2/hudtutorial.swf; spec 12.3): Show / HideTutorialCalloutHUD (presentation
//! events 20 / 21) on the career layer, from the career export's movie (tools/skate3_career.py prepares it). The
//! lessons' groups and Follow the Leader's hint put a callout up. Not tested in play.

use std::path::Path;

use bevy::prelude::*;
use serde_json::{Value as Json, json};

use crate::apt_screen::{CAREER, Screen, Screens};

/// Under the end dialogs and popups on the career layer (drawn in name order).
const NAME: &str = "a-hudtutorial";

/// A callout: (gesture animation, text id).
pub(super) type Wanted = Option<(String, String)>;

/// The callout on screen.
#[derive(Default)]
pub(super) struct Callout {
    shown: Wanted,
    failed: bool,
}

impl Callout {
    /// Brings the movie to `wanted`; None slides it out. A gesture's row comes from the stock vault under `asset_root`.
    pub(super) fn sync(&mut self, screens: Option<&mut Screens>, wanted: &Wanted, goofy: bool, asset_root: Option<&Path>) {
        let Some(screens) = screens.filter(|_| !self.failed && self.shown != *wanted) else { return };
        let layer = screens.layer(CAREER);
        let result = (|| -> Result<(), String> {
            if layer.get(NAME).is_none() {
                if wanted.is_none() {
                    return Ok(());
                }
                layer.open(NAME, "hudtutorial", &stance(goofy))?;
            }
            let gestures = match wanted {
                Some((gesture, _)) if !gesture.is_empty() => {
                    let vault = skate_data::collections::Collections::shared(asset_root.ok_or("no asset root")?)?;
                    crate::trick_guide::tutorial_gestures(&vault, gesture)
                }
                _ => json!([0]),
            };
            apply(layer.get(NAME).ok_or("no hudtutorial")?, self.shown.as_ref(), wanted.as_ref(), &gestures)
        })();
        match result {
            Ok(()) => self.shown.clone_from(wanted),
            Err(e) => {
                warn!("Skate 3 career: hudtutorial: {e}; the callouts are not drawn");
                self.failed = true;
                layer.close(NAME);
            }
        }
    }

    /// The run is over: the movie leaves the layer.
    pub(super) fn close(&mut self, screens: Option<&mut Screens>) {
        if let Some(s) = screens {
            s.layer(CAREER).close(NAME);
        }
        self.shown = None;
    }
}

/// hudtutorial's SetState (its ActionScript, 8795-9117): 10 fills the gesture row (FillTrickData over
/// HUDComponents.GetTutorialGesturesButtons, `gestures`: trick_guide::tutorial_gestures, 0x82661238) and the text, 11 the
/// text alone; the root's `hudintro` shows the box and `hudoutro` slides it out and hides it (frame scripts
/// 11664-11766). INFERRED (the ShowTutorialCalloutHUD handler is not traced): a callout without a gesture is text only,
/// and the text is the event's string id, which the movie localizes through its own language table.
pub(super) fn apply(screen: &mut Screen, before: Option<&(String, String)>, wanted: Option<&(String, String)>, gestures: &Json) -> Result<(), String> {
    let Some((gesture, text)) = wanted else { return screen.play("hudoutro") };
    screen.answer("HUDComponents.GetTutorialHalText", json!(text));
    if before.is_none() {
        screen.play("hudintro")?;
    }
    if gesture.is_empty() {
        return screen.call("SetState", &[json!(11)]).map(drop);
    }
    screen.answer("HUDComponents.GetTutorialGesturesButtons", gestures.clone());
    screen.call("SetState", &[json!(10)]).map(drop)
}

/// The movie's stance natives (gesture_item mirrors a gesture for the other stance), as Skate 2's port answers them.
fn stance(goofy: bool) -> [(&'static str, serde_json::Value); 2] {
    [("Tricks.IsStanceTrickGesturesFlipped", json!(goofy)), ("HUDComponents.PlayerStance_IsRegular", json!(!goofy))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn texts(screen: &Screen) -> Vec<String> {
        (screen.bindings.movie.instances.keys())
            .filter_map(|&id| match screen.vm.get(id, "_displayText") {
                crate::apt_vm::Value::Text(t) if !t.is_empty() => Some(t),
                _ => None,
            })
            .collect()
    }

    /// Review 11-07 C3 (spec 12.3): a callout puts its text up with its gesture, and the hide slides the box out until
    /// it draws nothing.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn a_callout_shows_its_text_and_gesture_then_slides_out() {
        let dir = PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let mut screen = Screen::load(&dir.join("screens/runtime/hudtutorial.json"), &stance(false)).unwrap();
        (0..5).for_each(|_| screen.advance().unwrap());
        assert!(screen.draws().unwrap().is_empty(), "hidden until a callout");
        let tip = ("ollie".to_owned(), "ID_CHALLENGE_TUT_SKSC_02_HINT_05".to_owned());
        let want = screen.bindings.movie.text_assets.localize(&tip.1);
        assert!(!want.is_empty() && want != tip.1, "the movie carries the hint's text");
        apply(&mut screen, None, Some(&tip), &json!([1, "ollie", "", ""])).unwrap();
        (0..30).for_each(|_| screen.advance().unwrap());
        assert!(texts(&screen).iter().any(|t| *t == want), "{:?}", texts(&screen));
        assert!(!screen.draws().unwrap().is_empty(), "the box shows");
        apply(&mut screen, Some(&tip), None, &json!([0])).unwrap();
        (0..120).for_each(|_| screen.advance().unwrap());
        assert!(screen.draws().unwrap().is_empty(), "hudoutro ends hidden");
    }
}
