//! P13b / SI6: a window of the recording replayed under a highlight scene's camera (the career export's `highlights/`), as
//! HighlightReel.PlayHighlightReel plays a photo row's highlight under its photo scene and a lesson's Replay presentation event
//! (19) its last seconds. The take runs over the window (0x8282A8F8, [`window`]) and the replay moves with the scene's clock
//! (its FREEZE holds), as skate2_challenge's reel moves it; a photo scene (kind 6) is held at its end, where its challenge
//! is notified (nischallengenotify).

use crate::{challenge::cutscene::Cutscene, replay::Replay};
use std::path::Path;

/// The take's least length (0x8282ABF0).
pub(crate) const LEAST_TAKE: f64 = 1.5;

/// The replay window [from, to] (recording seconds) as a replay scene's take runs over it (0x8282A8F8): its start and the
/// take's length.
pub(crate) fn window(record: f64, from: f64, to: f64) -> (f64, f64) {
    let length = (to - from).min(record);
    (to - length, length.max(LEAST_TAKE))
}

/// A highlight playing: its window (recording seconds, after the cut), the time shown and the real time of the last step.
pub(crate) struct HighlightReel {
    pub from: f64,
    at: f64,
    to: f64,
    clock: f64,
    /// The scene reached its end (a photo scene is held there).
    pub ended: bool,
}

impl HighlightReel {
    /// `scene` of `root`/tutorial.json over the recording's [from, to], from real time `now`: the replay taken over at the
    /// window's start, the scene started with its take over the window (a replay scene: its record's byte 6).
    /// With nothing recorded the camera watches the held skater (skate2_challenge's event 19 does the same).
    pub(crate) fn start(root: &Path, scene: &str, from: f64, to: f64, cutscene: &mut Cutscene, replay: &mut Replay, now: f64) -> Self {
        let (record, stretched) = record(root, scene);
        let (from, take) = if stretched { window(record, from, to) } else { (from, to - from) };
        replay.script(from);
        cutscene.start(root, scene);
        // REPLAY-NIS-SKIP: a reel's highlight and a lesson's Replay play skippable (vt+0x14 with r9 = 1: 0x82BCE3A8,
        // 0x8257AD54); a photo's (record kind 6) is still never skipped (Cutscene::skip).
        cutscene.allow_skip();
        if stretched {
            cutscene.stretch(take as f32);
        }
        Self { from, at: from, to, clock: now, ended: false }
    }
    /// One frame at real time `now`: the replay moves with the scene's clock to the window's end. Gives (the scene ended this
    /// frame, a PhotoShot key passed).
    pub(crate) fn step(&mut self, cutscene: &mut Cutscene, replay: &mut Replay, now: f64) -> (bool, bool) {
        let real = (now - std::mem::replace(&mut self.clock, now)).clamp(0., 0.1);
        if self.ended {
            return (false, false);
        }
        self.at = (self.at + real * f64::from(cutscene.rate())).min(self.to);
        replay.seek(self.at);
        let snapped = cutscene.take_freeze();
        // A frame hitch can leave PhotoShot keys due at the scene's end: one a frame until they are out.
        self.ended = !snapped && (cutscene.ended() || !cutscene.active());
        (self.ended, snapped)
    }
    /// The held view at the scene's time `time` (a photo's shot): the replay where the scene's clock had it.
    pub(crate) fn show(&self, cutscene: &mut Cutscene, replay: &mut Replay, time: f32) {
        cutscene.hold_at(time);
        replay.seek((self.from + f64::from(time)).min(self.to));
    }
    /// NIS.KillNIS: the scene and the replay end.
    pub(crate) fn stop(self, cutscene: &mut Cutscene, replay: &mut Replay) {
        cutscene.stop();
        replay.exit();
    }
}

/// The scene record's length and byte 6 (highlights/tutorial.json `duration`, `replay`); a scene not there runs uncut.
fn record(root: &Path, scene: &str) -> (f64, bool) {
    let file = std::fs::read(root.join("tutorial.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    let s = file.as_ref().map(|f| &f["scenes"][scene]);
    (s.and_then(|s| s["duration"].as_f64()).unwrap_or(f64::INFINITY), s.and_then(|s| s["replay"].as_bool()).unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// REPLAY-NIS-SKIP / NIS-SKIP-STORY (TU3, TRACED 11-09): a lesson's Replay and a reel's highlight play skippable (0x8257AD54
    /// and 0x82BCE3A8 enter NISPlayer vt+0x14 with r9 = 1): A's skip ends the take as its end does, NISSkipped. A photo
    /// row's highlight (photo_univ_08_0|a) is record kind 6, which SceneManagerImpl never skips (0x82823368 -> 0x82820068).
    #[test]
    fn a_highlight_skips_but_not_a_photo() {
        let dir = std::env::temp_dir().join(format!("highlight-skip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cam.json"), r#"{"space":0,"samples":[[0,0,0,0,0,0,1,0,1,1],[10,0,0,0,0,0,1,0,1,1]]}"#).unwrap();
        let scene = |kind: u8| serde_json::json!({"origin": [0, 0, 0], "tracks": [], "camera": "cam.json", "kind": kind, "duration": 10.0, "replay": true});
        let scenes = serde_json::json!({"scenes": {"film_generic": scene(23), "photo_univ_08_0|a": scene(6)}});
        std::fs::write(dir.join("tutorial.json"), scenes.to_string()).unwrap();
        for (scene, skips) in [("film_generic", true), ("photo_univ_08_0|a", false)] {
            let (mut cutscene, mut replay) = (Cutscene::default(), Replay::default());
            let mut reel = HighlightReel::start(&dir, scene, 0., 10., &mut cutscene, &mut replay, 0.);
            cutscene.run_for_test(0.5);
            assert_eq!(cutscene.skip(), skips, "{scene}");
            assert_eq!(reel.step(&mut cutscene, &mut replay, 0.1).0, skips, "{scene}: ended at once if skipped");
            assert_eq!(cutscene.skipped(), skips, "{scene}: NISSkipped");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 0x8282A8F8 / 0x8282ABF0 (TU3): a byte-6 scene's take lasts the replay window L; while the camera system's mode is
    /// above 0 (a challenge's gameplay camera) a window longer than the scene record is cut to it, its start moved to
    /// end - length; the take lasts at least 1.5 s.
    #[test]
    fn the_take_runs_over_the_window_cut_to_the_record_and_at_least_1_5_s() {
        assert_eq!(window(5., 0., 8.), (3., 5.), "cut to the record, the start moved");
        assert_eq!(window(5., 9.75, 12.25), (9.75, 2.5));
        assert_eq!(window(3., 10., 13.), (10., 3.));
        assert_eq!(window(5., 10., 10.5), (10., LEAST_TAKE), "at least 1.5 s");
    }
}
