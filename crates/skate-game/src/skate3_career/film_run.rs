//! Film and Photo rows in the career (stage 1 Task 33, spec 13.1): film_univ_05 "This Is How We Do It" and
//! photo_univ_08 "Get Your Trick On" run on skate3_film's graph in single player. The career's StartRow (sent after
//! the move to the row's start) starts a solo match on the row: match_core's owned match, so the graph runs its own
//! intro, countdown and end, with SimulPlay off ([`FilmGame::solo`]). What the graph opens is drawn here from the
//! career export's movies on the career layer: the won dialog (33 endchallengeoptions), the lost one (36
//! challengefailed_small) and the photo selection (89 photoselect). Their buttons are retail's: A, B, X, Y pick end
//! option 0-3 (0x825F12E8), Continue_Retry / Retry_Quit resolve by the result (0x825ECF80) and the option acts
//! (0x825F13F8). Challenge.CompleteChallenge's result goes back to the career as ChallengeResult. P13b: a photo row's
//! highlight plays under its photo scene over the replay (skate3_career::highlight_reel) and holds at its end; 89 shows over
//! the held view with FE state 2's controls ([`PhotoControls`]) and A's take leads to 33. Not tested in play.

use bevy::prelude::*;
use serde_json::{Value as Json, json};

use super::data::CareerData;
use super::glue::{Career, ChallengeResult, StartRow};
use super::mode::ModeExit;
use super::rules::{Level, Outcome};
use crate::apt_screen::{CAREER, ONLINE, Screens};
use crate::challenge::{LessonMenu, LessonRequest};
use crate::core_menu_runtime::Key;
use crate::match_core::{Match, Mode};
use crate::popup_runtime::Runtime;
use crate::skate3_film::{FilmGame, Solo, SoloInput, SoloReport};
use crate::skate3_tutorial::{Port, port_of};
use crate::skate_audio::FrontEndSoundRequest;

/// eSk8BEEndMissionOptions (presentation.md 1.5): the values FrontEnd.SetEndChallengeOption stores.
const CONTINUE: u32 = 0;
const RETRY: u32 = 1;
const QUIT: u32 = 8;
const CONTINUE_RETRY: u32 = 10;
const RETRY_QUIT: u32 = 11;
const UNKNOWN: u32 = 12;
const CHANGE_DIFFICULTY: u32 = 19;

/// The screens' names on the career layer.
pub(crate) const DIALOG: &str = "film-end";
pub(crate) const PHOTOS: &str = "film-photos";
/// The confirm popup's draw key (over the online layer, as the career's popups).
const DRAW_KEY: &str = "zz-film-confirm";
/// P13b-FADE: the FE cover's extra draw on the career layer, over its screens.
const COVER_KEY: &str = "zzz-fe-cover";
/// The A, B, X and Y sounds 0x825F11B0 plays for a button that acts: core_a_button, core_b_button, then the X and Y
/// records.
const SOUNDS: [u64; 4] = [0x373D_38D7_EA16_7A71, 0x4D92_7CD6_4CC8_B818, 0x695F_84D6_C23E_714F, 0x1747_2B6D_55E3_6C95];
/// Popup 217 (party_play's Rematch confirm): ID_REMATCH_CONFIRM_MESSAGE with No / Yes, not cancelable.
const CONFIRM: &str = "ID_REMATCH_CONFIRM_MESSAGE";
const NO_YES: &[&str] = &["ID_COMMON_NO", "ID_COMMON_YES"];
/// P13b: the take's countdown before the selection closes into the dialog (0x826181C8: 400 at +0x80, counted down by the
/// update 0x82617100; INFERRED milliseconds).
const PHOTO_CLOSE: f32 = 0.4;
const FRAME: f32 = 1. / 60.;
/// P13b, FE state 2's sounds: RT / LT's photo step (0x82617458) and A's take (0x82617FE8); and the photo scene's shots (its
/// FREEZE_CMD 4 keys: the Take_Photo treatment's photo_snapping, hash64; INFERRED from the treatment's fe_sfx records).
const PHOTO_STEP: u64 = 0x1687_7EBA_E9E4_1263;
const PHOTO_TAKE: u64 = 0x2255_1FF6_CAD4_B8E0;
const PHOTO_SNAP: u64 = 0x77B0_44DC_217D_905E;

/// end_options' options (objectives_shared 1155-1161; photo_skate2's nischallengenotify 1409-1411): Continue_Retry,
/// Retry_Quit, then Unknown when won or ChangeDifficulty when lost; the fourth slot unset (Unknown).
fn options(won: bool) -> [u32; 4] {
    [CONTINUE_RETRY, RETRY_QUIT, if won { UNKNOWN } else { CHANGE_DIFFICULTY }, UNKNOWN]
}

/// 0x825ECF80: Continue_Retry is Continue when the challenge was won (+0x3d), else Retry; Retry_Quit is Retry when
/// won, else Quit.
fn resolve(option: u32, won: bool) -> u32 {
    match option {
        CONTINUE_RETRY if won => CONTINUE,
        CONTINUE_RETRY => RETRY,
        RETRY_QUIT if won => RETRY,
        RETRY_QUIT => QUIT,
        o => o,
    }
}

/// Mission.GetNumEndMissionOptions (0x825BC6C0): the options before the first Unknown, at most 4.
fn option_count(won: bool) -> usize {
    options(won).iter().take_while(|&&o| o != UNKNOWN).count()
}

/// Mission.GetEndMissionOptionText(i) (0x825BC700): the resolved option's text from the table at 0x8221EB28 (0x80
/// apart); Unknown stays "#", no text.
fn option_text(option: u32) -> &'static str {
    match option {
        CONTINUE => "ID_COMMON_CONTINUE",
        RETRY => "ID_COMMON_RETRY",
        QUIT => "ID_COMMON_QUIT",
        CHANGE_DIFFICULTY => "ID_COMMON_CHANGE_DIFFICULTY",
        _ => "#",
    }
}

/// What a button does on an end dialog (0x825F13F8 on the resolved option).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    /// Continue or Quit (0x825F14B0): hudcontinue.
    Continue,
    /// Retry after a win (0x825F1548, +0x3d set): popup 217 first, its Yes then hudretry (0x825F1A08).
    Confirm,
    /// Retry after a loss: hudretry at once (0x825F1584 -> 0x825F1A08(0, 1)).
    Retry,
}

/// Button `button` (0 A, 1 B, 2 X, 3 Y: input 2-5 at 0x825F1318) on the end options of a won or lost challenge.
/// `Not retail (story mode stage 1)`: ChangeDifficulty (0x825F14FC, FE state 0x2D) is not ported; it does nothing.
fn act(button: usize, won: bool) -> Option<Act> {
    match resolve(*options(won).get(button)?, won) {
        CONTINUE | QUIT => Some(Act::Continue),
        RETRY if won => Some(Act::Confirm),
        RETRY => Some(Act::Retry),
        _ => None,
    }
}

/// The won (33 endchallengeoptions) or lost (36 challengefailed_small) dialog's movie (presentation.md 1.5: 33 when
/// won, 36 when lost; neither row is a team or hall_of_meats challenge).
fn dialog_movie(won: bool) -> &'static str {
    if won { "endchallengeoptions" } else { "challengefailed_small" }
}

/// The dialogs' natives: no results rows (end_options' Results_SetNumPlayers(0), objectives_shared 1172), so 33's
/// title is one of its own ID_CHALLENGE_COMPLETE_COMMENTs; the end options as 0x825BC6C0 / 0x825BC700 answer them.
fn dialog_answers(won: bool, title: &str) -> Vec<(String, Json)> {
    let mut answers = vec![
        ("Mission.GetWinState".to_owned(), json!(won)),
        ("Mission.GetTitle".to_owned(), json!(title)),
        ("Mission.GetNumEndMissionOptions".to_owned(), json!(option_count(won))),
        ("HUDComponents.Results_GetNumPlayers".to_owned(), json!(0)),
    ];
    answers.extend((0..4).map(|i| (format!("Mission.GetEndMissionOptionText({i})"), json!(option_text(resolve(options(won)[i], won))))));
    answers
}

/// photoselect's natives (89): the photo scene's frames, a choice when there is more than one, the widescreen frame
/// (kPhotoLayout_Widescreen 0) and offline (Game.IsOnlineMode false: its button help, no online photo timer).
/// INFERRED: the layout native is not traced; the remaster draws 16:9.
fn photo_answers(photos: usize) -> Vec<(String, Json)> {
    vec![
        ("HUDComponents.PhotoSelect_IsSelectionAvail".to_owned(), json!(photos > 1)),
        ("HUDComponents.PhotoSelect_GetNumPhotos".to_owned(), json!(photos)),
        ("Mission.GetChallengePhotoLayout".to_owned(), json!(0)),
        ("Game.IsOnlineMode".to_owned(), json!(false)),
    ]
}

/// Progression.GetChallengeCompletionType for a row: its EActivityCompletionType (0 Abandoned, 1 Owned, 2 Killed)
/// from the status lists. INFERRED: the native maps NotDone to Abandoned.
pub(super) fn completion(level: Level) -> i64 {
    match level {
        Level::NotDone => 0,
        Level::Owned => 1,
        Level::Killed => 2,
    }
}

/// CompleteChallenge's ChallengeCompleteResult as the career's Outcome.
fn outcome(done: i64) -> Outcome {
    match done {
        1 => Outcome::Owned,
        2 => Outcome::Killed,
        _ => Outcome::Abandoned,
    }
}

/// The screen up for a solo play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Open {
    Dialog { won: bool },
    /// The highlighted frame of `count`.
    Photos { at: usize, count: usize },
}

/// The pad as the end screens read it this frame: A, B, X, Y (Enter, Backspace, X, Y on the keyboard) and the D-pad
/// bits (Up 1, Down 2, Left 4, Right 8).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pad {
    pub buttons: [bool; 4],
    pub dpad: u16,
    /// P13b, the photo view's: LT (1) / RT (2) and LB (0x100) / RB (0x200) just pressed, the D-pad alone (no stick; the arrow
    /// keys too) and the sticks (left x, left y, right y; -1..1, up positive).
    pub triggers: u8,
    pub shoulders: u16,
    pub dpad_only: u16,
    pub sticks: [f32; 3],
}

impl Pad {
    pub(super) fn read(keys: &ButtonInput<KeyCode>, nav: &crate::customiser::Navigation) -> Self {
        let pressed = |key: KeyCode, bit: u16| keys.just_pressed(key) || nav.pressed & bit != 0;
        let arrows = [(KeyCode::ArrowUp, 1), (KeyCode::ArrowDown, 2), (KeyCode::ArrowLeft, 4), (KeyCode::ArrowRight, 8)];
        Pad {
            buttons: [pressed(KeyCode::Enter, 0x1000), pressed(KeyCode::Backspace, 0x2000), pressed(KeyCode::KeyX, 0x4000), pressed(KeyCode::KeyY, 0x8000)],
            dpad: nav.pressed & 0xF,
            triggers: nav.triggers,
            shoulders: nav.pressed & 0x300,
            dpad_only: nav.dpad | arrows.into_iter().filter(|(k, _)| keys.just_pressed(*k)).map(|(_, b)| b).fold(0, |a, b| a | b),
            sticks: [0.; 3],
        }
    }
}

/// P13b: the photo view's steps (the career export's highlights/photo.json: skatercollections' Hash_5CFA2765DFA23B43).
#[derive(Clone, Debug, Default, serde::Deserialize, PartialEq)]
pub(super) struct Steps {
    brightness: Vec<f32>,
    contrast: Vec<f32>,
    saturation: Vec<f32>,
    dof: Vec<f32>,
}

/// P13b: FE state 2, the photo view (TU3 enter 0x82616EC0, update 0x82617100, input 0x82617458), as the player steers it: the
/// step indices (brightness, contrast, saturation, depth of field) and the NIS photo controller's turn and lens.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PhotoControls {
    at: [usize; 4],
    turn: Vec2,
    lens: f32,
    /// Real seconds the 60 Hz update has not run yet.
    accumulated: f32,
}

impl PhotoControls {
    /// Every value neutral (0x82617BD8: each array's first 0.0; cMsgNISPhotoReset: no turn or lens).
    pub(super) fn new(steps: &Steps) -> Self {
        let zero = |v: &[f32]| v.iter().position(|&x| x == 0.).unwrap_or(0);
        Self { at: [zero(&steps.brightness), zero(&steps.contrast), zero(&steps.saturation), zero(&steps.dof)], ..Self::default() }
    }
    /// One frame's presses (0x82617458): D-pad Up / Down brightness +1 / -1, Right / Left contrast +1 / -1, RB / LB saturation
    /// +1 / -1, each clamped; X the depth of field's next step, wrapping; Y every one back ([`PhotoControls::new`]). B and
    /// the rest do nothing.
    pub(super) fn press(&mut self, pad: &Pad, steps: &Steps) {
        let last = [steps.brightness.len(), steps.contrast.len(), steps.saturation.len(), steps.dof.len()].map(|n| n.saturating_sub(1));
        let mut nudge = |i: usize, up: bool| self.at[i] = if up { (self.at[i] + 1).min(last[i]) } else { self.at[i].saturating_sub(1) };
        for (bit, i, up) in [(1, 0, true), (2, 0, false), (8, 1, true), (4, 1, false)] {
            if pad.dpad_only & bit != 0 {
                nudge(i, up);
            }
        }
        for (bit, up) in [(0x200, true), (0x100, false)] {
            if pad.shoulders & bit != 0 {
                nudge(2, up);
            }
        }
        if pad.buttons[2] && !steps.dof.is_empty() {
            self.at[3] = (self.at[3] + 1) % steps.dof.len();
        }
        if pad.buttons[3] {
            *self = Self::new(steps);
        }
    }
    /// The update (0x82617100) for `dt` real seconds at 60 Hz: the left stick past 0.2 turns the view by (x, y) x -0.4 a
    /// tick (cMsgNISPhotoAvatarMove), the right stick's y past 0.2 the lens by y x -0.2 (cMsgNISPhotoAdjustLens); the
    /// controller clamps the turn at +-30 and the lens at +-10. INFERRED: "past 0.2" is the left stick's length.
    pub(super) fn update(&mut self, [x, y, zoom]: [f32; 3], dt: f32) {
        self.accumulated = (self.accumulated + dt).min(4. * FRAME);
        while self.accumulated >= FRAME {
            self.accumulated -= FRAME;
            if Vec2::new(x, y).length() > 0.2 {
                self.turn = (self.turn + Vec2::new(x, y) * -0.4).clamp(Vec2::splat(-30.), Vec2::splat(30.));
            }
            if zoom.abs() > 0.2 {
                self.lens = (self.lens + zoom * -0.2).clamp(-10., 10.);
            }
        }
    }
    /// The depth of field's step (BLUR_INTENSITY's addend). shortcut: only the tests read it, the engine has no Skate 3
    /// depth-of-field pass to draw it; hand it to that pass when one exists.
    #[cfg(test)]
    pub(super) fn dof(&self, steps: &Steps) -> f32 {
        steps.dof.get(self.at[3]).copied().unwrap_or(0.)
    }
    /// What the cutscene's photo view draws.
    pub(super) fn view(&self, steps: &Steps) -> crate::challenge::cutscene::PhotoView {
        let at = |v: &[f32], i: usize| v.get(self.at[i]).copied().unwrap_or(0.);
        crate::challenge::cutscene::PhotoView {
            turn: self.turn,
            lens: self.lens,
            brightness: at(&steps.brightness, 0),
            contrast: at(&steps.contrast, 1),
            saturation: at(&steps.saturation, 2),
        }
    }
}

/// A solo play's end screens on the career layer: end_options' dialog (33 won / 36 lost), the photo selection (89)
/// and Retry's confirm (popup 217), answered with retail's buttons. film_run and follow_run draw theirs with it.
#[derive(Default)]
pub(super) struct Ends {
    open: Option<Open>,
    /// A picked photo's fakeoutro: seconds left before photoselect closes.
    outro: Option<f32>,
    /// Retry's confirm (popup 217) over a won dialog or the photo selection.
    confirm: Option<Runtime>,
    accumulated: f32,
    /// The sk8popup manifest, read on first use (`Some(None)`: unavailable).
    source: Option<Option<std::sync::Arc<Json>>>,
    /// P13b: the photo view's steps (film_run sets them from the export) and its controls while photoselect is up.
    pub(super) steps: Option<Steps>,
    pub(super) photo: PhotoControls,
    /// A's take: the frames the screens stay hidden for the capture (2, then 1: the capture, `shoot`), then the countdown
    /// (`outro`) into the won dialog; `taken` from then on (the selection's place is the dialog's).
    capture: Option<u8>,
    pub(super) shoot: bool,
    taken: bool,
    /// P13b-FADE: the FE cover's alpha and whether the take holds it (bit 0).
    cover: f32,
    covered: bool,
}

/// SI5: a row's ChallengeSpeech attributes (rows/<row>.json `speech.calls`: [character, id]) and its speakers.
#[derive(Default, serde::Deserialize)]
struct RowSpeech {
    #[serde(default)]
    calls: std::collections::HashMap<String, (u32, u32)>,
    #[serde(flatten)]
    speakers: super::speech::Speakers,
}

impl RowSpeech {
    /// rows/<row>.json's `speech`; none without it.
    fn of(d: &CareerData, row: &str) -> Self {
        let path = d.root.join("rows").join(format!("{row}.json"));
        let file = std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Json>(&b).ok());
        file.and_then(|f| serde_json::from_value(f["speech"].clone()).ok()).unwrap_or_default()
    }
    /// The line a call says: its attribute's (character, id), the override form's Unknown speaker swapped for the row's
    /// AudioCharacterOverride unless that is None (0x828437d0); None for an attribute the row lacks (the override
    /// native's default {CameraMan, 0} says nothing either: id 0 is in no table).
    fn line(&self, said: &crate::skate3_film::Said) -> Option<(u32, u32)> {
        let &(character, id) = self.calls.get(said.attr)?;
        let over = self.speakers.over();
        let unknown = said.over && character == super::speech::UNKNOWN && over != super::speech::NONE;
        Some((if unknown { over } else { character }, id))
    }
}

#[derive(Resource, Default)]
pub(crate) struct FilmRun {
    /// The row accepted, waiting for any world load it needed (spec 12.6), and its mode.
    pending: Option<(String, Mode)>,
    /// The row the solo match plays.
    running: Option<String>,
    ends: Ends,
    /// The row's VisualIndicators, and whether this run wrote the career's (indicators.rs `publish`).
    indicators: super::indicators::RowIndicators,
    indicated: bool,
    /// P13b / FILM-REEL: the highlight's scene over the replay with the game's serial for it (a photo's until KillNIS, a
    /// film reel's one after another), and Pause.PauseSimulation's hold on virtual time.
    reel: Option<(usize, super::highlight_reel::HighlightReel)>,
    sim_paused: bool,
    /// SI5: the running row's speech.
    speech: RowSpeech,
}

impl FilmRun {
    pub(crate) fn running(&self) -> bool {
        self.running.is_some()
    }

    /// NIS-SKIP-STORY: the row's end screens (33 / 36, the photo selection) are up; they take A (nis_skip).
    #[must_use]
    pub(super) fn screens_up(&self) -> bool {
        self.ends.is_open()
    }
}

/// P13a: the career's part of a row's play (skate3_film::SoloCareer): the career export's scenes (the intro NIS with its
/// speech and subtitles) and the row file's objective texts and HUD list rule; None without the row file.
fn solo_career(d: &CareerData, row: &str, imperial: bool) -> Option<crate::skate3_film::SoloCareer> {
    let objectives = super::screens::row_objectives(d, row, imperial)?.texts();
    Some(crate::skate3_film::SoloCareer { scenes: d.root.join("scenes"), objectives, highlights: highlights_of(d, row) })
}

/// P13b: the row's objectives' highlights by (group pointer, index): rows/<row>.json's ObjectivesOwned group i at 100 + i and
/// ObjectivesKilledIt at 200 + i (1-based, the pointers skate3_film hands the Lua), each objective's `highlight` (its scenes'
/// `play` entries) and `auto_highlight`; an export without them gives none.
fn highlights_of(d: &CareerData, row: &str) -> Vec<((u32, usize), crate::skate3_film::HighlightDef)> {
    let path = d.root.join("rows").join(format!("{row}.json"));
    let Some(file) = std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Json>(&b).ok()) else { return Vec::new() };
    let mut out = Vec::new();
    for (field, base) in [("ObjectivesOwned", 100), ("ObjectivesKilledIt", 200)] {
        for (i, g) in file["groups"][field].as_array().into_iter().flatten().enumerate() {
            for (j, o) in g["objectives"].as_array().into_iter().flatten().enumerate() {
                let h = &o["highlight"];
                let (Some(pre), Some(post), Some(a), Some(b)) = (h["pre"].as_f64(), h["post"].as_f64(), h["a"]["play"].as_str(), h["b"]["play"].as_str()) else {
                    continue;
                };
                let auto = o["auto_highlight"].as_bool().unwrap_or(false);
                out.push(((base + i as u32 + 1, j), crate::skate3_film::HighlightDef { pre, post, a: a.to_owned(), b: b.to_owned(), auto }));
            }
        }
    }
    out
}

/// P13b: the photo view's steps (highlights/photo.json); none before the export carried them.
fn steps_of(d: &CareerData) -> Option<Steps> {
    serde_json::from_slice(&std::fs::read(d.root.join("highlights/photo.json")).ok()?).ok()
}

/// The match and the play are over: nothing of the row is left.
fn finish(fr: &mut FilmRun, game: &mut FilmGame, m: &mut Match, menu: Option<&mut LessonMenu>, screens: Option<&mut Screens>) {
    fr.running = None;
    crate::match_core::drop_match(m);
    (game.solo, game.report) = (None, None);
    game.inputs.clear();
    if let Some(menu) = menu {
        (menu.active, menu.request) = (false, None);
    }
    fr.ends.close(screens);
}

/// Opens `open`'s movie on the career layer; false when it would not load (the play then answers Continue itself).
fn open_screen(screens: Option<&mut Screens>, open: Open, title: &str) -> bool {
    let Some(layer) = screens.map(|s| s.layer(CAREER)) else { return false };
    let opened = match open {
        // The constructors play their own intro (33 also fills itself, SetState(6)).
        Open::Dialog { won } => {
            let answers = dialog_answers(won, title);
            let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            layer.open(DIALOG, dialog_movie(won), &borrowed).map(drop)
        }
        // As Skate 2's OpenPhotoSelection (skate2_screens): OnLoaded reads the count, SetState(i) lights frame i.
        Open::Photos { at, count } => {
            let answers = photo_answers(count);
            let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            layer.open(PHOTOS, "photoselect", &borrowed).and_then(|s| {
                s.call("OnLoaded", &[])?;
                s.call("SetState", &[json!(at)]).map(drop)
            })
        }
    };
    if let Err(e) = &opened {
        warn!("Skate 3 film: {open:?} did not open ({e}); Continue is taken");
        layer.close(DIALOG);
        layer.close(PHOTOS);
    }
    opened.is_ok()
}

/// One step of the photo selection: the arrow lit (SetState -1 next, -2 previous), then the new frame. INFERRED: as
/// Skate 2's photoselect input (0x8254B4A8), the frames wrap.
fn step_photos(screens: Option<&mut Screens>, at: usize, count: usize, forward: bool) -> usize {
    let next = if forward { (at + 1) % count.max(1) } else { (at + count.max(1) - 1) % count.max(1) };
    if let Some(s) = screens.and_then(|s| s.layer(CAREER).get(PHOTOS)) {
        let lit = s.call("SetState", &[json!(if forward { -1 } else { -2 })]).and_then(|_| s.call("SetState", &[json!(next)]));
        if let Err(e) = lit {
            error!("Skate 3 film photoselect: {e}");
        }
    }
    next
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value, clippy::type_complexity)]
fn run(
    (mut film_run, career, mut game, mut m): (ResMut<FilmRun>, Res<Career>, ResMut<FilmGame>, ResMut<Match>),
    (time, transition): (Res<Time<Real>>, Option<Res<crate::map_transition::MapTransition>>),
    mut menu: Option<ResMut<LessonMenu>>,
    (mut starts, mut exits, mut results): (MessageReader<StartRow>, MessageReader<ModeExit>, MessageWriter<ChallengeResult>),
    (keys, nav): (Res<ButtonInput<KeyCode>>, Res<crate::customiser::Navigation>),
    mut screens: Option<ResMut<Screens>>,
    mut sounds: MessageWriter<FrontEndSoundRequest>,
    config: Option<Res<crate::config::Config>>,
    mut indicators: Option<ResMut<super::indicators::Drawn>>,
    (mut cutscene, mut replay, mut virt): (ResMut<crate::challenge::cutscene::Cutscene>, ResMut<crate::replay::Replay>, ResMut<Time<Virtual>>),
    (mut commands, active, mut caches): (Commands, Option<Res<crate::input::ActivePad>>, Local<[crate::input::platform::CapabilityCache; 4]>),
    (mut voice, mut pcm, graphics): (ResMut<super::speech::Voice>, Option<ResMut<Assets<crate::skate_audio::StreamPcm>>>, Option<Res<crate::graphics_menu::Menu>>),
) {
    let fr = &mut *film_run;
    // The career stopped (Free Play, online, another game's map; SI10: Start a New Career dropping its state): the row
    // ends with no result, as a lesson does.
    if super::glue::stopped(&career, &mut exits) {
        fr.pending = None;
        if fr.running.is_some() {
            info!("Skate 3 film: the career stopped; the row ends without a result");
            finish(fr, &mut game, &mut m, menu.as_deref_mut(), screens.as_deref_mut());
        }
    }
    let data = career.state.as_ref().map(|s| s.data.clone());
    for s in starts.read() {
        // Another row started: the career has moved on; the row running is abandoned ([global] abandonchallenge).
        if fr.running.is_some() && game.report.as_ref().is_none_or(|r| r.done.is_none()) {
            game.inputs.push(SoloInput::Abandon);
        }
        let port = data.as_ref().and_then(|d| d.row(&s.row)).and_then(port_of);
        fr.pending = match port {
            Some(Port::Film) => Some((s.row.clone(), Mode::Film)),
            Some(Port::Photo) => Some((s.row.clone(), Mode::Photo)),
            _ => None,
        };
    }

    // SI5: the row's ChallengeSpeech lines on the career's voice and the Dialog volume, as Follow the Leader's (the gates
    // are speech.rs's, 0x824a8c78): before the result, so the line of the frame that ends the row is said.
    if let (Some(said), Some(d)) = (game.report.as_mut().map(|r| std::mem::take(&mut r.speech)), data.as_deref()) {
        let now = time.elapsed_secs_f64();
        voice.ended(now);
        let dialog = crate::music::one_shot(graphics.as_deref(), crate::music::DIALOG);
        for s in said {
            let Some(line) = fr.speech.line(&s) else { continue };
            match pcm.as_deref_mut() {
                Some(pcm) => {
                    voice.say_arg(&d.root, line, fr.speech.speakers.host(), Some(s.arg), now, &mut commands, pcm, dialog);
                }
                None => info!("Skate 3 film: speech {line:?} (no audio)"),
            }
        }
    }
    // Challenge.CompleteChallenge ([complete] 1327): the career's ChallengeResult, once; the match ends with it.
    if let Some(row) = fr.running.clone()
        && let Some(SoloReport { done: Some(done), score, .. }) = game.report.clone()
    {
        results.write(ChallengeResult { row, outcome: outcome(done), score });
        finish(fr, &mut game, &mut m, menu.as_deref_mut(), screens.as_deref_mut());
    }

    // The accepted row starts once its world is in: an owned solo match (the graph's own intro, countdown and end).
    if fr.running.is_none()
        && let Some((row, mode)) = fr.pending.clone()
        && !transition.as_ref().is_some_and(|t| t.busy())
    {
        fr.pending = None;
        let stored = career.state.as_ref().map_or(0, |s| completion(s.rules.level(&row)));
        let career_part = data.as_deref().and_then(|d| solo_career(d, &row, crate::hud_runtime::imperial()));
        game.solo = Some(Solo { row: row.clone(), stored, career: career_part });
        (game.report, game.inputs) = (None, Vec::new());
        m.start(mode, &row, time.elapsed_secs());
        m.owned = true;
        info!("Skate 3 film: {row} starts in single player ({mode:?})");
        if let Some(d) = data.as_deref() {
            fr.indicators = super::indicators::RowIndicators::new(d, &row);
            fr.ends.steps = steps_of(d);
            fr.speech = RowSpeech::of(d, &row);
        }
        fr.running = Some(row);
        if let Some(menu) = menu.as_deref_mut() {
            (menu.active, menu.request) = (true, None);
        }
    }
    // B3c: the solo play's objectives' VisualIndicators (their statuses in its report) for skate2_arrows.
    let drawn = match (fr.running.as_ref(), data.as_deref()) {
        (Some(row), Some(d)) => {
            fr.indicators.objectives(row, &game.report.as_ref().map(|r| r.objectives.clone()).unwrap_or_default());
            Some(fr.indicators.drawn(&d.locators))
        }
        _ => None,
    };
    super::indicators::publish(indicators.as_deref_mut(), &mut fr.indicated, drawn);
    // P13b: nothing of a finished run's photo scene, replay or pause is left.
    if fr.running.is_none() {
        if let Some((_, reel)) = fr.reel.take() {
            reel.stop(&mut cutscene, &mut replay);
        }
        if std::mem::take(&mut fr.sim_paused) {
            virt.unpause();
        }
    }
    let Some(row) = fr.running.clone() else { return };

    // The Start menu's Restart / Abandon (the lessons' entries): [global] restartchallenge / abandonchallenge.
    match menu.as_deref_mut().and_then(|m| m.request.take()) {
        Some(LessonRequest::Restart) => game.inputs.push(SoloInput::Restart),
        Some(LessonRequest::Abandon) => game.inputs.push(SoloInput::Abandon),
        None => {}
    }

    // The screen the graph has up: end_options' dialog (33 / 36) or OpenPhotoSelection's 89.
    let report = game.report.clone().unwrap_or_default();
    let want = match (report.dialog, report.photos) {
        (Some(won), _) => Some(Open::Dialog { won }),
        (None, Some(count)) => Some(Open::Photos { at: 0, count }),
        _ => None,
    };
    let title = data.as_ref().and_then(|d| d.row(&row)).map_or_else(String::new, |r| r.title.clone());
    let root = config.as_ref().map(|c| c.asset_root.clone());
    let mut pad = Pad::read(&keys, &nav);
    if let Some(p) = crate::input::platform::active_packet(active.and_then(|a| a.0), &mut caches) {
        let axis = |v: i16| (f32::from(v) / 32767.).clamp(-1., 1.);
        pad.sticks = [axis(p.state.left[0]), axis(p.state.left[1]), axis(p.state.right[1])];
    }
    let answers = fr.ends.step(want, &title, pad, time.delta_secs(), screens.as_deref_mut(), &mut sounds, root.as_deref());
    game.inputs.extend(answers);

    // P13b / FILM-REEL: HighlightReel.PlayHighlightReel's highlight over the replay, the one the game plays (a photo's until
    // NIS.KillNIS, a film reel's one after another, 0x82BCE0D8), restarted for each new serial: at its scene's end the game
    // hears it (FilmGame::scene_ended: a photo's nischallengenotify, a film's niscomplete), then the photo view at the
    // selection's shot.
    let now = time.elapsed_secs_f64();
    if fr.reel.as_ref().map(|r| r.0) != report.reel.as_ref().map(|r| r.0) {
        if let Some((_, reel)) = fr.reel.take() {
            reel.stop(&mut cutscene, &mut replay);
        }
        if let (Some((serial, h)), Some(d)) = (report.reel.as_ref(), data.as_deref()) {
            let root = d.root.join("highlights");
            fr.reel = Some((*serial, super::highlight_reel::HighlightReel::start(&root, &h.scene, h.from, h.to, &mut cutscene, &mut replay, now)));
        }
    }
    if let Some((_, reel)) = fr.reel.as_mut() {
        let (ended, snapped) = reel.step(&mut cutscene, &mut replay, now);
        if snapped {
            sounds.write(FrontEndSoundRequest(PHOTO_SNAP));
        }
        if ended {
            // NISSkipped (cMsgNISComplete +0x10: +0x4D && +0x260, 0x8285F720) when A skipped it (nis_skip).
            game.scene_ended = Some((cutscene.shots().len(), cutscene.skipped()));
        }
        if let Some(at) = fr.ends.photo_at() {
            if let Some(&t) = cutscene.shots().get(at) {
                reel.show(&mut cutscene, &mut replay, t);
            }
            cutscene.photo = fr.ends.steps.as_ref().map(|s| fr.ends.photo.view(s));
        }
    }
    // A's capture (Ends' second hidden frame): the photo kept as a PNG in the career's photos folder (retail keeps it in the
    // save, 0x82618290's request with Hash_A4473FA9B19FAEC9).
    if fr.ends.shoot {
        let path = crate::replay::hud::photo_path(&career.settings.join("photos"), &row, crate::replay::file::unix_now());
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        info!("Skate 3 photo: {}", path.display());
        commands.spawn(bevy::render::view::screenshot::Screenshot::primary_window()).observe(
            move |captured: On<bevy::render::view::screenshot::ScreenshotCaptured>| {
                let saved = captured.image.clone().try_into_dynamic().map_err(|e| e.to_string());
                if let Err(e) = saved.and_then(|image| image.to_rgb8().save(&path).map_err(|e| e.to_string())) {
                    warn!("Skate 3 photo {}: {e}", path.display());
                }
            },
        );
    }
    // Pause.PauseSimulation (display_photo 1396, killed_it 1080) holds the world until niscomplete / hudretry / hudcontinue:
    // virtual time stops, held every frame as follow_run holds it (graphics_menu unpauses it while its menu is closed).
    if report.sim_paused {
        virt.pause();
    } else if fr.sim_paused {
        virt.unpause();
    }
    fr.sim_paused = report.sim_paused;
}

impl Ends {
    /// A screen of these is up (the dialog, the photos or Retry's confirm).
    pub(super) fn is_open(&self) -> bool {
        self.open.is_some() || self.confirm.is_some() || self.outro.is_some()
    }

    /// The screens are gone: the layer's movies and the confirm.
    pub(super) fn close(&mut self, screens: Option<&mut Screens>) {
        (self.open, self.outro, self.confirm) = (None, None, None);
        let capturing = self.capture.take().is_some();
        if let Some(screens) = screens {
            let layer = screens.layer(CAREER);
            layer.close(DIALOG);
            layer.close(PHOTOS);
            screens.layer(ONLINE).extra.remove(DRAW_KEY);
            if capturing {
                screens.photo = false;
            }
        }
    }

    /// P13b-FADE: one frame of the FE cover (ScreenHider, [0x830CFE14]+0x130): the take raises it over the screens
    /// (0x826181C8 requests bit 0) and the close into the won dialog lifts it (0x82618428 releases bit 0, 0x825E6BF8), 0.04
    /// an update either way (boot_flow::COVER_STEP; 60 updates a second, as tip_loader's cover), drawn black over the
    /// career layer as boot.rs draws it.
    fn cover_step(&mut self, dt: f32, screens: Option<&mut Screens>) {
        let step = crate::boot_flow::COVER_STEP * dt * 60.;
        self.cover = (self.cover + if self.covered { step } else { -step }).clamp(0., 1.);
        if let Some(s) = screens {
            let black = crate::boot::quad(crate::boot::WHITE, [1, 1], [0., 0., 1280., 720.], [0., 0., 0., self.cover]);
            let extra = &mut s.layer(CAREER).extra;
            if self.cover > 0. {
                extra.insert(COVER_KEY, vec![black]);
            } else {
                extra.remove(COVER_KEY);
            }
        }
    }

    /// P13b: the photo the selection shows (FE state 2), while it is up.
    pub(super) fn photo_at(&self) -> Option<usize> {
        match self.open {
            Some(Open::Photos { at, .. }) => Some(at),
            _ => None,
        }
    }

    /// A's take after the capture's first hidden frame: on the second (2) the capture (`shoot`; replay/hud.rs's present clears
    /// the screens' photo flag each frame, so it is set again); then (1) the take (0x82617FE8) plays the glow and the
    /// fakeoutro (SetState -3, -10) with its sound, and the countdown closes the selection into the won dialog (0x82618290 ->
    /// 0x82618428 -> FE 4); the finish (0x826181C8) raises the FE cover ([`Ends::cover_step`]) until that close lifts it.
    fn take(&mut self, frames: u8, screens: Option<&mut Screens>, sounds: &mut MessageWriter<FrontEndSoundRequest>) {
        if frames == 2 {
            if let Some(s) = screens {
                s.photo = true;
            }
            (self.capture, self.shoot) = (Some(1), true);
            return;
        }
        if let Some(s) = screens {
            s.photo = false;
            if let Some(movie) = s.layer(CAREER).get(PHOTOS)
                && let Err(e) = movie.call("SetState", &[json!(-3)]).and_then(|_| movie.call("SetState", &[json!(-10)]))
            {
                error!("Skate 3 film photoselect: {e}");
            }
        }
        sounds.write(FrontEndSoundRequest(PHOTO_TAKE));
        (self.outro, self.taken, self.covered) = (Some(PHOTO_CLOSE), true, true);
    }

    /// One frame of the end screens: `want` is the screen the graph has up, `title` the row's. Gives the player's
    /// answers for the graph, in order (Continue at once for a screen that would not open).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(
        &mut self,
        want: Option<Open>,
        title: &str,
        pad: Pad,
        dt: f32,
        mut screens: Option<&mut Screens>,
        sounds: &mut MessageWriter<FrontEndSoundRequest>,
        asset_root: Option<&std::path::Path>,
    ) -> Vec<SoloInput> {
        let mut out = Vec::new();
        self.shoot = false;
        self.cover_step(dt, screens.as_deref_mut());
        // P13b: once the photo is taken the selection's place is the won dialog's (FE 4 after 89: 0x82618428, its won flag set
        // by OpenPhotoSelection), until the graph leaves end_options.
        self.taken &= want.is_some();
        let want = want.map(|w| if self.taken && matches!(w, Open::Photos { .. }) { Open::Dialog { won: true } } else { w });
        let same = |a: Option<Open>, b: Option<Open>| match (a, b) {
            (Some(Open::Photos { count: x, .. }), Some(Open::Photos { count: y, .. })) => x == y,
            (a, b) => a == b,
        };
        if let Some(left) = self.outro.as_mut() {
            *left -= dt;
            if *left <= 0. {
                (self.outro, self.open, self.covered) = (None, None, false);
                if let Some(s) = screens.as_deref_mut() {
                    s.layer(CAREER).close(PHOTOS);
                }
            }
        } else if !same(self.open, want) {
            self.close(screens.as_deref_mut());
            if let Some(open) = want {
                if open_screen(screens.as_deref_mut(), open, title) {
                    self.open = Some(open);
                    // 0x82617BD8 (from OpenPhotoSelection): the view starts neutral, at photo 0 (FE state 2's enter).
                    if matches!(open, Open::Photos { .. }) {
                        self.photo = PhotoControls::new(self.steps.as_ref().unwrap_or(&Steps::default()));
                    }
                } else {
                    out.push(SoloInput::Continue);
                }
            }
        }

        // Popup 217 over the screen: Yes is hudretry, No leaves the screen up.
        if let Some(popup) = self.confirm.as_mut() {
            let popup_keys: Vec<Key> = [(pad.dpad & 1 != 0, Key::Up), (pad.dpad & 2 != 0, Key::Down), (pad.buttons[0], Key::Accept), (pad.buttons[1], Key::Back)]
                .into_iter()
                .filter_map(|(down, key)| down.then_some(key))
                .collect();
            let mut chosen = None;
            for key in popup_keys {
                let answer = popup.input(key);
                sounds.write_batch(popup.bindings.sounds.drain(..).map(FrontEndSoundRequest));
                match answer {
                    Ok(Some(c)) => {
                        chosen = Some(c);
                        break;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        error!("Skate 3 end screens confirm: {e}");
                        chosen = Some(0);
                        break;
                    }
                }
            }
            let mut draws = None;
            if chosen.is_none() {
                self.accumulated = (self.accumulated + dt).min(4. * FRAME);
                let mut result = Ok(());
                while self.accumulated >= FRAME && result.is_ok() {
                    self.accumulated -= FRAME;
                    result = popup.advance();
                }
                draws = Some(result.and_then(|()| crate::apt_scene::draw(&popup.bindings.movie, &popup.vm, &popup.bindings.shapes)));
            }
            match (chosen, draws) {
                (Some(c), _) => {
                    self.confirm = None;
                    if c == 1 {
                        out.push(SoloInput::Retry);
                    }
                    if let Some(s) = screens.as_deref_mut() {
                        s.layer(ONLINE).extra.remove(DRAW_KEY);
                    }
                }
                (None, Some(Ok(draws))) => {
                    if let Some(s) = screens.as_deref_mut() {
                        s.layer(ONLINE).extra.insert(DRAW_KEY, draws);
                    }
                }
                (None, Some(Err(e))) => {
                    error!("Skate 3 end screens confirm stopped: {e}; Retry is taken");
                    self.confirm = None;
                    out.push(SoloInput::Retry);
                }
                (None, None) => {}
            }
            return out;
        }

        let open = self.open;
        let acted = match open {
            Some(Open::Dialog { won }) => (0..4).find(|&b| pad.buttons[b]).and_then(|b| act(b, won).map(|a| (b, a))),
            // P13b, FE state 2's input (0x82617458): RT / LT the next / previous photo (wrapping, with more than one), the
            // photo controls ([`PhotoControls`]), A the take (0x82617FE8); B does nothing.
            Some(Open::Photos { at, count }) if self.outro.is_none() => {
                if let Some(frames) = self.capture.take() {
                    self.take(frames, screens.as_deref_mut(), sounds);
                    return out;
                }
                if count > 1 && pad.triggers & 3 != 0 {
                    sounds.write(FrontEndSoundRequest(PHOTO_STEP));
                    let next = step_photos(screens.as_deref_mut(), at, count, pad.triggers & 2 != 0);
                    self.open = Some(Open::Photos { at: next, count });
                }
                if let Some(steps) = self.steps.as_ref() {
                    self.photo.press(&pad, steps);
                }
                self.photo.update(pad.sticks, dt);
                if pad.buttons[0] {
                    // The capture: the screens step aside for two frames (as the editor's Take Photo) and the photo is kept
                    // on the second (film_run); retail renders it apart (PhotoEffects::GeneratePhoto).
                    self.capture = Some(2);
                    if let Some(s) = screens.as_deref_mut() {
                        s.photo = true;
                    }
                }
                None
            }
            _ => None,
        };
        let Some((button, act)) = acted else { return out };
        sounds.write(FrontEndSoundRequest(SOUNDS[button]));
        match act {
            Act::Continue => out.push(SoloInput::Continue),
            Act::Retry => out.push(SoloInput::Retry),
            Act::Confirm => {
                let source = self.source.get_or_insert_with(|| {
                    let path = asset_root.map(|r| r.join("private/online-ui/runtime/sk8popup.json")).unwrap_or_default();
                    crate::apt_screen::kept_json(&path).map_err(|e| warn!("Skate 3 end screens: popup 217 unavailable ({e}); Retry is taken")).ok()
                });
                match source.as_ref().map(|json| Runtime::load(json, CONFIRM, NO_YES, false)) {
                    Some(Ok(popup)) => (self.confirm, self.accumulated) = (Some(popup), 0.),
                    Some(Err(e)) => {
                        error!("Skate 3 end screens confirm: {e}; Retry is taken");
                        out.push(SoloInput::Retry);
                    }
                    None => out.push(SoloInput::Retry),
                }
            }
        }
        out
    }
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<FilmRun>().init_resource::<super::indicators::Drawn>().init_resource::<super::speech::Voice>().add_systems(
        Update,
        run.after(crate::app::FrameSet::Physics)
            .before(crate::apt_screen::render)
            // SI10: also once the career's state went (Start a New Career) under a row still running, to end it.
            .run_if(|career: Res<Career>, fr: Res<FilmRun>| {
                career.state.is_some() || fr.running.is_some() || fr.pending.is_some() || fr.ends.is_open() || fr.indicated
            }),
    );
}

#[cfg(test)]
mod tests {
    use super::super::core::CareerState;
    use super::super::data::{CareerData, Row};
    use super::*;
    use bevy::ecs::message::Messages;
    use std::sync::Arc;

    /// 0x825ECF80 and 0x825F13F8: on the won dialog (33) A continues, B retries after popup 217, X (Unknown) does
    /// nothing; on the lost one (36) A retries at once, B quits (Continue's hudcontinue), X (ChangeDifficulty) is not in
    /// stage 1; the counts and texts the movies ask (0x825BC6C0, 0x825BC700).
    #[test]
    fn the_end_dialogs_buttons_follow_the_resolved_options() {
        assert_eq!((act(0, true), act(1, true), act(2, true), act(3, true)), (Some(Act::Continue), Some(Act::Confirm), None, None));
        assert_eq!((act(0, false), act(1, false), act(2, false), act(3, false)), (Some(Act::Retry), Some(Act::Continue), None, None));
        assert_eq!((option_count(true), option_count(false)), (2, 3));
        let text = |won: bool, i: usize| {
            dialog_answers(won, "T").into_iter().find(|(k, _)| *k == format!("Mission.GetEndMissionOptionText({i})")).map(|(_, v)| v)
        };
        assert_eq!([0, 1, 2].map(|i| text(true, i)), [Some(json!("ID_COMMON_CONTINUE")), Some(json!("ID_COMMON_RETRY")), Some(json!("#"))]);
        assert_eq!([0, 1, 2].map(|i| text(false, i)), [Some(json!("ID_COMMON_RETRY")), Some(json!("ID_COMMON_QUIT")), Some(json!("ID_COMMON_CHANGE_DIFFICULTY"))]);
        assert_eq!((dialog_movie(true), dialog_movie(false)), ("endchallengeoptions", "challengefailed_small"));
        assert_eq!(photo_answers(8)[..2], [("HUDComponents.PhotoSelect_IsSelectionAvail".to_owned(), json!(true)), ("HUDComponents.PhotoSelect_GetNumPhotos".to_owned(), json!(8))]);
    }

    fn steps() -> Steps {
        Steps {
            brightness: vec![-0.2, -0.15, -0.1, -0.05, 0., 0.05, 0.1, 0.15, 0.2],
            contrast: vec![-0.5, -0.375, -0.25, -0.125, 0., 0.25, 0.5, 0.75, 1.],
            saturation: vec![-1., -0.75, -0.5, -0.25, 0., 0.25, 0.5, 0.75, 1.],
            dof: vec![0., 0.05, 0.1, 0.15, 0.2],
        }
    }

    /// P13b, FE state 2's input (0x82617458) with the disc's steps (skatercollections Hash_5CFA2765DFA23B43): D-pad Up / Down
    /// brightness, Right / Left contrast, RB / LB saturation, each clamped at its ends; X the depth of field, wrapping; Y every
    /// one back to its first 0.0 (0x82617BD8) and the turn and lens to none (cMsgNISPhotoReset); B nothing.
    #[test]
    fn the_photo_views_presses_step_the_disc_s_arrays() {
        let s = steps();
        let mut c = PhotoControls::new(&s);
        let x = Pad { buttons: [false, false, true, false], ..default() };
        assert_eq!((c.view(&s), c.dof(&s)), (crate::challenge::cutscene::PhotoView::default(), 0.), "neutral at first");
        for _ in 0..6 {
            c.press(&Pad { dpad_only: 1, ..default() }, &s);
        }
        assert_eq!(c.view(&s).brightness, 0.2, "Up stops at the last step");
        c.press(&Pad { dpad_only: 2, ..default() }, &s);
        assert_eq!(c.view(&s).brightness, 0.15);
        for bit in [8, 4, 4] {
            c.press(&Pad { dpad_only: bit, ..default() }, &s);
        }
        assert_eq!(c.view(&s).contrast, -0.125, "Right +1, Left -1 twice");
        c.press(&Pad { shoulders: 0x200, ..default() }, &s);
        assert_eq!(c.view(&s).saturation, 0.25, "RB");
        for _ in 0..5 {
            c.press(&x, &s);
        }
        assert_eq!(c.dof(&s), 0., "X wraps after the last step");
        c.press(&x, &s);
        assert_eq!(c.dof(&s), 0.05);
        let before = c.clone();
        c.press(&Pad { buttons: [false, true, false, false], ..default() }, &s);
        assert_eq!(c, before, "B does nothing");
        c.update([1., 0., 1.], FRAME);
        c.press(&Pad { buttons: [false, false, false, true], ..default() }, &s);
        assert_eq!((c.view(&s), c.dof(&s)), (crate::challenge::cutscene::PhotoView::default(), 0.), "Y puts everything back");
    }

    /// P13b, FE state 2's update (0x82617100) at 60 Hz: the left stick past 0.2 turns the view by (x, y) x -0.4 a tick
    /// (cMsgNISPhotoAvatarMove), clamped at +-30; the right stick's y past 0.2 the lens by y x -0.2 (AdjustLens), at +-10.
    #[test]
    fn the_photo_views_sticks_turn_and_zoom_at_60_hz() {
        let s = steps();
        let mut c = PhotoControls::new(&s);
        let run = |c: &mut PhotoControls, sticks: [f32; 3], ticks: usize| (0..ticks).for_each(|_| c.update(sticks, FRAME));
        run(&mut c, [0.1, 0.1, 0.15], 60);
        assert_eq!(c.view(&s), crate::challenge::cutscene::PhotoView::default(), "inside the dead zone");
        run(&mut c, [1., 0., 0.], 10);
        assert!((c.view(&s).turn - Vec2::new(-4., 0.)).length() < 1e-4, "{:?}", c.view(&s).turn);
        run(&mut c, [0., -1., -1.], 60);
        let v = c.view(&s);
        assert!((v.turn - Vec2::new(-4., 24.)).length() < 1e-3 && v.lens == 10., "{v:?}");
        run(&mut c, [-1., -1., 0.], 120);
        assert_eq!(c.view(&s).turn, Vec2::new(30., 30.), "clamped");
    }

    #[derive(Resource)]
    struct Steered(Ends, Pad, Vec<SoloInput>);
    fn steer(mut s: ResMut<Steered>, mut sounds: MessageWriter<FrontEndSoundRequest>) {
        let Steered(ends, pad, out) = &mut *s;
        out.extend(ends.step(Some(Open::Photos { at: 0, count: 8 }), "T", std::mem::take(pad), FRAME, None, &mut sounds, None));
    }

    /// P13b, FE state 2: RT / LT step the photo (wrapping) with 0x16877EBAE9E41263; B does nothing; A takes it (0x82617FE8):
    /// the frame is captured with the screens hidden (two frames, as the editor's Take Photo), then the glow and fakeoutro with
    /// 0x22551FF6CAD4B8E0, and when the countdown (400 at +0x80, INFERRED ms) runs out the selection closes into the won
    /// dialog (FE 4: 33; here no movie opens, so it answers Continue as a dialog that will not open does).
    #[test]
    fn a_takes_the_photo_and_the_won_dialog_follows() {
        let mut app = App::new();
        app.add_message::<FrontEndSoundRequest>().add_systems(Update, steer);
        let ends = Ends { open: Some(Open::Photos { at: 0, count: 8 }), steps: Some(steps()), ..default() };
        app.insert_resource(Steered(ends, Pad::default(), Vec::new()));
        let press = |app: &mut App, pad: Pad| {
            app.world_mut().resource_mut::<Steered>().1 = pad;
            app.update();
        };
        press(&mut app, Pad { triggers: 1, ..default() });
        press(&mut app, Pad { buttons: [false, true, false, false], ..default() });
        let sounds: Vec<u64> = app.world_mut().resource_mut::<Messages<FrontEndSoundRequest>>().drain().map(|s| s.0).collect();
        assert_eq!(sounds, [PHOTO_STEP], "LT steps (to the last photo), B is silent");
        assert_eq!(app.world().resource::<Steered>().0.open, Some(Open::Photos { at: 7, count: 8 }));
        press(&mut app, Pad { buttons: [true, false, false, false], ..default() });
        press(&mut app, Pad::default());
        assert!(app.world().resource::<Steered>().0.shoot, "captured on the second hidden frame");
        press(&mut app, Pad::default());
        let sounds: Vec<u64> = app.world_mut().resource_mut::<Messages<FrontEndSoundRequest>>().drain().map(|s| s.0).collect();
        assert_eq!(sounds, [PHOTO_TAKE]);
        for _ in 0..23 {
            press(&mut app, Pad::default());
        }
        assert!(app.world().resource::<Steered>().2.is_empty(), "the countdown still runs");
        for _ in 0..2 {
            press(&mut app, Pad::default());
        }
        let s = &app.world().resource::<Steered>().0;
        assert_eq!((s.taken, app.world().resource::<Steered>().2.clone()), (true, vec![SoloInput::Continue]));
    }

    /// P13b-FADE: the take raises the FE cover (0x826181C8: the ScreenHider's bit 0, 0.04 an update) and the close into the
    /// won dialog lifts it (0x82618428): black after 25 updates, 0.6 after 10 more.
    #[test]
    fn the_take_covers_the_screen_until_the_won_dialog() {
        let mut ends = Ends { covered: true, ..Ends::default() };
        for _ in 0..25 {
            ends.cover_step(1. / 60., None);
        }
        assert!((ends.cover - 1.).abs() < 1e-4, "{}", ends.cover);
        ends.covered = false;
        for _ in 0..10 {
            ends.cover_step(1. / 60., None);
        }
        assert!((ends.cover - 0.6).abs() < 1e-4, "{}", ends.cover);
    }

    /// P13b: photoselect (89) as the photo view steers it: opened as Ends opens it (OnLoaded, SetState(0)), RT three times
    /// (SetState -1 then the photo, step_photos), then A's glow and fakeoutro (SetState -3, -10). PNGs to SKATE_CORE_MENU_OUT:
    /// the movie alone (the held replay frame behind it is the game's own 3D view).
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_photo_selection_draws_as_it_is_steered() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap()).join("screens");
        let answers = photo_answers(8);
        let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let mut screen = crate::apt_screen::Screen::load(&root.join("runtime/photoselect.json"), &borrowed).unwrap();
        screen.call("OnLoaded", &[]).unwrap();
        screen.call("SetState", &[json!(0)]).unwrap();
        // The zoom prompt's glyph (button_menu SetItem's `Stick_Right_Up_down_hud`) is the right stick's.
        assert!(crate::apt_scene::tag_glyph(&screen.bindings.movie, "Stick_Right_Up_down_hud").is_some(), "the zoom prompt's glyph");
        let out = std::env::var_os("SKATE_CORE_MENU_OUT").map(std::path::PathBuf::from);
        let shoot = |screen: &mut crate::apt_screen::Screen, frames: usize, name: &str| {
            for _ in 0..frames {
                screen.advance().unwrap();
            }
            let draws = screen.draws().unwrap();
            assert!(!draws.is_empty(), "{name}: nothing drawn");
            if let Some(out) = out.as_ref() {
                crate::core_menu_runtime::tests::raster_draws(&draws, &root, &out.join(format!("p13b-photoselect-{name}.png")));
            }
        };
        shoot(&mut screen, 60, "photo-1-of-8");
        for at in 1..=3 {
            screen.call("SetState", &[json!(-1)]).unwrap();
            screen.call("SetState", &[json!(at)]).unwrap();
        }
        shoot(&mut screen, 30, "photo-4-of-8");
        // The take's SetState(-3) plays takePhoto_mc's "glow" and SetState(-10) mClip's "fakeoutro": Skate 3's movie places
        // no takePhoto_mc and mClip (the layout clip) has no fakeoutro (the root's labels: intro, fakeoutro, outro), so the
        // shot is the one before it (INFERRED: APT skips a missing clip or label, as Flash).
        screen.call("SetState", &[json!(-3)]).unwrap();
        screen.call("SetState", &[json!(-10)]).unwrap();
        shoot(&mut screen, 12, "take");
        assert!(screen.bindings.unanswered.is_empty(), "{:?}", screen.bindings.unanswered);
    }

    fn app(rows: &[(&str, &str, u32)]) -> App {
        app_with(rows, |_| {})
    }

    fn app_with(rows: &[(&str, &str, u32)], more: impl FnOnce(&mut CareerData)) -> App {
        let dir = std::env::temp_dir().join(format!("s3career-film-{}", std::process::id()));
        let mut d = CareerData::default();
        for &(id, graph, kind) in rows {
            d.rows.insert(id.into(), Row { graph: graph.into(), kind, title: format!("ID_{id}"), ..Row::default() });
        }
        more(&mut d);
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(Arc::new(d)));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(career)
            .init_resource::<FilmGame>()
            .init_resource::<Match>()
            .init_resource::<LessonMenu>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::customiser::Navigation>()
            .init_resource::<crate::challenge::cutscene::Cutscene>()
            .init_resource::<crate::replay::Replay>()
            .add_message::<StartRow>()
            .add_message::<ChallengeResult>()
            .add_message::<ModeExit>()
            .add_message::<FrontEndSoundRequest>();
        build(&mut app);
        app
    }

    fn results(app: &mut App) -> Vec<ChallengeResult> {
        app.world_mut().resource_mut::<Messages<ChallengeResult>>().drain().collect()
    }

    /// StartRow on a Film (objectives_shared, type 7) or Photo (photo_skate2) row starts an owned solo match on it with
    /// the career's completion of the row, and lists the Start menu's Restart / Abandon; other rows start nothing.
    #[test]
    fn a_career_film_row_starts_a_solo_match() {
        let mut app = app(&[("film_univ_05", "objectives_shared", 7), ("photo_univ_08", "photo_skate2", 38), ("tut_x", "tutorials", 0)]);
        app.world_mut().write_message(StartRow { row: "tut_x".into(), loaded_world: false });
        app.update();
        assert!(app.world().resource::<Match>().mode.is_none(), "a lesson is lesson_run's");
        for (row, mode) in [("film_univ_05", Mode::Film), ("photo_univ_08", Mode::Photo)] {
            app.world_mut().write_message(StartRow { row: row.into(), loaded_world: false });
            app.update();
            let m = app.world().resource::<Match>();
            assert_eq!((m.mode, m.row.as_str(), m.owned), (Some(mode), row, true), "{row}");
            let solo = app.world().resource::<FilmGame>().solo.clone().expect("a solo play");
            assert_eq!((solo.row.as_str(), solo.stored), (row, 0), "{row}");
            assert!(app.world().resource::<LessonMenu>().active);
            // The play ends Abandoned (its graph's abandon), which ends the match.
            app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { done: Some(0), ..SoloReport::default() });
            app.update();
            assert_eq!(results(&mut app), [ChallengeResult { row: row.into(), outcome: Outcome::Abandoned, score: 0 }]);
        }
    }

    /// P13a (research-1108e Q1): a career photo row's play carries its own presentation from the career export: the intro
    /// from the career's scenes folder (photo_univ_08's NIS with Reda's line 6774 and its subtitle, not the online
    /// camera-only file), the objective HUD's text from the row file (HAL text with its parameter) and its list rule.
    #[test]
    fn a_career_photo_row_plays_with_its_career_intro_and_objective_text() {
        let dir = std::env::temp_dir().join(format!("s3career-film-career-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let objective = json!({"key": "photo_univ_08_0", "hal": "ID_CHALLENGE_PHOTO_UNIV_08_OBJ1", "param": null});
        let groups = json!({"ObjectivesOwned": [{"PointRequirement": null, "objectives": [objective]}]});
        let file = json!({"objectives_enabled": true, "objective_hud": {"listed": 30, "changed": 30, "all": true}, "groups": groups});
        std::fs::write(dir.join("rows/photo_univ_08.json"), file.to_string()).unwrap();
        let mut app = app_with(&[("photo_univ_08", "photo_skate2", 38)], |d| {
            d.root = dir.clone();
            d.strings.insert("ID_CHALLENGE_PHOTO_UNIV_08_OBJ1".into(), "Trick Off The Banked Ledge".into());
        });
        app.world_mut().write_message(StartRow { row: "photo_univ_08".into(), loaded_world: false });
        app.update();
        let solo = app.world().resource::<FilmGame>().solo.clone().expect("a solo play");
        let career = solo.career.expect("the career's part");
        assert_eq!(career.scenes, dir.join("scenes"));
        assert_eq!(career.objectives.texts.get("photo_univ_08_0").map(String::as_str), Some("Trick Off The Banked Ledge"));
        assert_eq!(career.objectives.masks, crate::skate3_objectives::HudMasks { listed: 30, changed: 30, all: true });
    }

    /// SI5: the row's ChallengeSpeech lines reach the career's voice in order: the row's speech.calls give (character, id),
    /// the override form's Unknown 39 becomes the row's AudioCharacterOverride (40, the cameraman) while the plain form's
    /// stays, and an attribute the row lacks says nothing. They are taken before the result, so the line of the frame that
    /// ends the row (Abandon's quit line) is said too.
    #[test]
    fn the_rows_speech_plays_through_the_career_voice() {
        use crate::skate3_film::Said;
        let dir = std::env::temp_dir().join(format!("s3career-film-speech-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let calls = json!({"AudioPhotographerSetupPlayerSpeech": [39, 701], "AudioPlayerWonChallenge": [39, 0], "AudioBeginReplay": [40, 712],
                           "AudioPlayerQuitChallenge": [39, 801]});
        let speech = json!({"calls": calls, "HostCharacter": 30, "AudioCharacterOverride": 40});
        std::fs::write(dir.join("rows/film_univ_05.json"), json!({"speech": speech}).to_string()).unwrap();
        let mut app = app_with(&[("film_univ_05", "objectives_shared", 7)], |d| d.root = dir.clone());
        app.init_resource::<Assets<crate::skate_audio::StreamPcm>>();
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        let said = |attr: &'static str, over: bool| Said { attr, over, arg: -1 };
        let lines = vec![said("AudioPhotographerSetupPlayerSpeech", true), said("AudioTimeLimitLowSpeech", true), said("AudioBeginReplay", true), said("AudioPlayerWonChallenge", false)];
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { speech: lines, ..SoloReport::default() });
        app.update();
        let quit = vec![said("AudioPlayerQuitChallenge", true)];
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { done: Some(0), speech: quit, ..SoloReport::default() });
        app.update();
        let asked = app.world().resource::<super::super::speech::Voice>().asked.clone();
        assert_eq!(asked, [(40, 701), (40, 712), (39, 0), (40, 801)]);
        assert_eq!(results(&mut app).len(), 1, "and the result");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// CompleteChallenge's Owned reaches the career once as ChallengeResult, the solo match ends with it, and the glue's
    /// Core::finished records it in the rules (as drive does with every ChallengeResult).
    #[test]
    fn the_result_reaches_the_rules() {
        let mut app = app(&[("film_univ_05", "objectives_shared", 7)]);
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { dialog: Some(true), ..SoloReport::default() });
        app.update();
        assert!(results(&mut app).is_empty(), "the dialog is still up");
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { done: Some(1), score: 1200, ..SoloReport::default() });
        app.update();
        app.update();
        let got = results(&mut app);
        assert_eq!(got, [ChallengeResult { row: "film_univ_05".into(), outcome: Outcome::Owned, score: 1200 }]);
        let m = app.world().resource::<Match>();
        assert!(m.mode.is_none(), "the match ended");
        assert!(app.world().resource::<FilmGame>().solo.is_none() && !app.world().resource::<LessonMenu>().active);
        let mut career = app.world_mut().resource_mut::<Career>();
        let career = &mut *career;
        let state = career.state.as_mut().unwrap();
        super::super::glue::keep_best(state, &got[0].row, got[0].outcome, got[0].score);
        career.core.finished(&got[0].row, got[0].outcome, state);
        assert_eq!(state.rules.level("film_univ_05"), Level::Owned);
    }

    /// B3c (spec 18.17): the solo play's objectives (SoloReport's statuses) show their VisualIndicators on the career's
    /// looks while the row runs: film_univ_05_0's 02CED9657D9BAF21 at film_univ_05_vi_01's own matrix (1108d P8: its type's
    /// Offset is the look's, skate2_arrows), while it is Active; none once the row has ended.
    #[test]
    fn a_film_rows_objectives_show_their_indicators() {
        let mut app = app_with(&[("film_univ_05", "objectives_shared", 7)], |d| {
            let item = super::super::data::Indicator {
                objective: "film_univ_05_0".into(),
                kind: 0,
                locator: Some("film_univ_05_vi_01".into()),
                shape: "Hash_02CED9657D9BAF21".into(),
                style: "default".into(),
                spline: Vec::new(),
                flags: Vec::new(),
            };
            d.indicators.insert("film_univ_05".into(), vec![item]);
            let matrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [4., 2., 0., 1.]];
            d.locators.insert("film_univ_05_vi_01".into(), super::super::data::Locator { map: String::new(), matrix, slots: Vec::new() });
        });
        let drawn = |app: &App| -> Vec<(String, [f32; 4])> {
            app.world().resource::<super::super::indicators::Drawn>().markers.iter().map(|(look, m)| (look.clone(), m[3])).collect()
        };
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        let active = vec![("film_univ_05_0".to_owned(), crate::skate3_objectives::ACTIVE)];
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { objectives: active, ..SoloReport::default() });
        app.update();
        assert_eq!(drawn(&app), [("career:Hash_02CED9657D9BAF21:default".to_owned(), [4., 2., 0., 1.])]);
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { done: Some(0), ..SoloReport::default() });
        app.update();
        assert!(drawn(&app).is_empty(), "gone with the row");
    }

    /// SI10: Extras > Start a New Career mid-film (retail_ui drops the career's state) ends it as the career stopping
    /// does: no result, the match, the play and the Start menu's entries gone.
    #[test]
    fn a_new_career_mid_film_ends_it_as_the_career_stopping_does() {
        let mut app = app(&[("film_univ_05", "objectives_shared", 7)]);
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        assert_eq!(app.world().resource::<Match>().mode, Some(Mode::Film));
        app.world_mut().resource_mut::<Career>().state = None;
        app.update();
        assert!(results(&mut app).is_empty() && app.world().resource::<Match>().mode.is_none(), "ended without a result");
        assert!(app.world().resource::<FilmGame>().solo.is_none() && !app.world().resource::<LessonMenu>().active);
    }

    /// Another row started mid-film abandons it (abandonchallenge, its Abandoned result follows); the Start menu's
    /// Restart / Abandon reach the graph; the career stopping ends it with no result.
    #[test]
    fn another_row_abandons_the_film_and_the_career_stopping_ends_it() {
        let mut app = app(&[("film_univ_05", "objectives_shared", 7), ("photo_univ_08", "photo_skate2", 38)]);
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        app.world_mut().resource_mut::<LessonMenu>().request = Some(LessonRequest::Restart);
        app.update();
        assert_eq!(app.world().resource::<FilmGame>().inputs, [SoloInput::Restart]);
        app.world_mut().resource_mut::<FilmGame>().inputs.clear();
        app.world_mut().write_message(StartRow { row: "photo_univ_08".into(), loaded_world: false });
        app.update();
        assert_eq!(app.world().resource::<FilmGame>().inputs, [SoloInput::Abandon]);
        assert_eq!(app.world().resource::<Match>().row, "film_univ_05", "the photo waits for the film's end");
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { done: Some(0), ..SoloReport::default() });
        app.update();
        assert_eq!(results(&mut app), [ChallengeResult { row: "film_univ_05".into(), outcome: Outcome::Abandoned, score: 0 }]);
        assert_eq!(app.world().resource::<Match>().row, "photo_univ_08", "then the photo starts");
        app.world_mut().write_message(ModeExit);
        app.update();
        assert!(results(&mut app).is_empty() && app.world().resource::<Match>().mode.is_none());
        assert!(app.world().resource::<FilmGame>().solo.is_none());
    }

    /// The real movies (SKATE3_CAREER_DIR): 33 and 36 with the dialogs' answers, 89 with 8 frames, ask nothing unanswered.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_end_screens_ask_what_the_port_answers() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap()).join("screens/runtime");
        for (movie, answers) in [(dialog_movie(true), dialog_answers(true, "ID_T")), (dialog_movie(false), dialog_answers(false, "ID_T")), ("photoselect", photo_answers(8))] {
            let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            let mut screen = crate::apt_screen::Screen::load(&root.join(format!("{movie}.json")), &borrowed).unwrap();
            if movie == "photoselect" {
                screen.call("OnLoaded", &[]).unwrap();
                screen.call("SetState", &[json!(3)]).unwrap();
            }
            assert!(screen.bindings.unanswered.is_empty(), "{movie}: {:?}", screen.bindings.unanswered);
        }
    }

    /// NIS-SKIP-STORY / REPLAY-NIS-SKIP (TU3, TRACED 11-09): a film highlight A skipped ends as NISSkipped (FilmGame::scene_ended's
    /// flag; cMsgNISComplete's NISSkipped = +0x4D && +0x260, 0x8285F720), which ends the whole reel (0x82BCDFC0).
    #[test]
    fn a_skipped_film_highlight_ends_as_nisskipped() {
        let dir = std::env::temp_dir().join(format!("s3career-film-skip-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("highlights")).unwrap();
        std::fs::write(dir.join("highlights/cam.json"), r#"{"space":0,"samples":[[0,0,0,0,0,0,1,0,1,1],[10,0,0,0,0,0,1,0,1,1]]}"#).unwrap();
        let scene = json!({"origin": [0, 0, 0], "tracks": [], "camera": "cam.json", "kind": 23, "duration": 10.0, "replay": true});
        std::fs::write(dir.join("highlights/tutorial.json"), json!({"scenes": {"film_generic": scene}}).to_string()).unwrap();
        let mut app = app_with(&[("film_univ_05", "objectives_shared", 7)], |d| d.root = dir.clone());
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        let h = crate::skate3_film::Highlight { scene: "film_generic".into(), from: 0., to: 10. };
        app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { reel: Some((1, h)), ..SoloReport::default() });
        app.update();
        let mut cutscene = app.world_mut().resource_mut::<crate::challenge::cutscene::Cutscene>();
        cutscene.run_for_test(0.5);
        assert!(cutscene.skip(), "a reel's highlight: skippable");
        app.update();
        assert_eq!(app.world_mut().resource_mut::<FilmGame>().scene_ended.take(), Some((0, true)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// FILM-REEL: film_run plays the highlight the game reports, a new serial each time (two plays of one window included),
    /// and tells the game when its scene ends (FilmGame::scene_ended).
    #[test]
    fn each_highlight_the_game_plays_reaches_its_end() {
        let mut app = app(&[("film_univ_05", "objectives_shared", 7)]);
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        let h = crate::skate3_film::Highlight { scene: "film_generic".into(), from: 0., to: 1. };
        for serial in [1, 2] {
            app.world_mut().resource_mut::<FilmGame>().report = Some(SoloReport { reel: Some((serial, h.clone())), ..SoloReport::default() });
            app.update();
            // No scene file here: the cutscene drops the request, so the highlight's scene ends.
            app.world_mut().resource_mut::<crate::challenge::cutscene::Cutscene>().run_for_test(0.);
            app.update();
            assert_eq!(app.world_mut().resource_mut::<FilmGame>().scene_ended.take(), Some((0, false)), "highlight {serial}");
        }
    }

    /// APT-GAMMA (lead 11-09): end dialog 33 (won) at its 90th frame, drawn on the GPU as the game shows a screen (an APT
    /// canvas composited by the presentation camera), blends in gamma as retail: where the gamma and linear rasters
    /// differ most on a flat patch (the dark title bar over the paper), the readback is the gamma raster's (the GPU drew
    /// the linear one before). Shot gamma | GPU | linear: SKATE_CORE_MENU_OUT/apt-gamma-gpu-dialog-33-test.png.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) and a GPU adapter"]
    fn dialog_33_blends_in_gamma_on_the_gpu() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap()).join("screens");
        let answers = dialog_answers(true, "PCU Tour");
        let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let manifest = root.join("runtime").join(format!("{}.json", dialog_movie(true)));
        let mut screen = crate::apt_screen::Screen::load(&manifest, &borrowed).unwrap();
        for _ in 0..90 {
            screen.advance().unwrap();
        }
        let draws = screen.draws().unwrap();
        let raster = |linear| crate::core_menu_runtime::tests::raster_image(&draws, &root, linear);
        let (gamma, linear) = (raster(false), raster(true));
        let gpu = crate::apt_gamma_tests::gpu_render(&draws, &root);
        if let Some(out) = std::env::var_os("SKATE_CORE_MENU_OUT") {
            let shot = crate::apt_gamma_tests::side_by_side(&[&gamma, &gpu, &linear]);
            shot.save(std::path::Path::new(&out).join("apt-gamma-gpu-dialog-33-test.png")).unwrap();
        }
        let (x, y) = crate::apt_gamma_tests::widest_flat_difference(&gamma, &linear);
        let [g, l, p] = [&gamma, &linear, &gpu].map(|i| i.get_pixel(x, y).0);
        let apart = |a: [u8; 4], b: [u8; 4]| (0..3).map(|c| a[c].abs_diff(b[c])).max().unwrap();
        eprintln!("dialog 33 at {x}, {y}: gamma {g:?}, linear {l:?}, GPU {p:?}");
        assert!(apart(g, l) > 24, "the blends differ there: gamma {g:?}, linear {l:?}");
        assert!(apart(p, g) <= 3, "the GPU blends in gamma at {x}, {y}: GPU {p:?}, gamma {g:?}, linear {l:?}");
    }

    /// APT-GAMMA (lead 11-08, measure only): end dialog 33 (won) at its 90th frame, both blends.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn apt_gamma_end_dialog() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap()).join("screens");
        let out = std::path::PathBuf::from(std::env::var_os("SKATE_CORE_MENU_OUT").expect("set SKATE_CORE_MENU_OUT"));
        let answers = dialog_answers(true, "PCU Tour");
        let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let movie = dialog_movie(true);
        let mut screen = crate::apt_screen::Screen::load(&root.join("runtime").join(format!("{movie}.json")), &borrowed).unwrap();
        for _ in 0..90 {
            screen.advance().unwrap();
        }
        crate::core_menu_runtime::tests::gamma_compare(&screen.draws().unwrap(), &root, "dialog-33", &out.join("apt-gamma-dialog-33.png"));
    }

    /// User preview 11-08 P7 (stuck after PCU Tour's Owned It): the end dialogs as Ends opens them (open_screen, the
    /// constructor's own intro) draw on screen within a second, so the player sees what to press. PNGs go to
    /// SKATE_CORE_MENU_OUT when it is set.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_end_dialogs_draw_once_opened() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap()).join("screens");
        for won in [true, false] {
            let answers = dialog_answers(won, "PCU Tour");
            let borrowed: Vec<(&str, Json)> = answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
            let movie = dialog_movie(won);
            let mut screen = crate::apt_screen::Screen::load(&root.join("runtime").join(format!("{movie}.json")), &borrowed).unwrap();
            let mut seen = Vec::new();
            for frame in 0..90 {
                screen.advance().unwrap();
                let draws = screen.draws().unwrap_or_else(|e| panic!("{movie} frame {frame}: {e}"));
                let on_screen = |d: &crate::apt_scene::Draw| {
                    d.multiply[3] > 0.05 && d.vertices.iter().any(|v| (0. ..1280.).contains(&v.position[0]) && (0. ..720.).contains(&v.position[1]))
                };
                seen.push(draws.iter().filter(|d| on_screen(d)).count());
                if frame == 89
                    && let Some(out) = std::env::var_os("SKATE_CORE_MENU_OUT")
                {
                    crate::core_menu_runtime::tests::raster_draws(&draws, &root, &std::path::Path::new(&out).join(format!("p7-{movie}.png")));
                }
            }
            eprintln!("{movie}: on-screen draws per frame {seen:?}");
            // The panel as retail lays it out: BuildPanel's panelHeight is finite (contentHeight unset reads 0, APT's
            // ToNumber) and the screen is centred on it (mScreen._y = 360 - panelHeight / 2).
            let panel = screen.bindings.movie.instances.keys().copied().find(|&id| screen.vm.get(id, "panelHeight") != crate::apt_vm::Value::Undefined);
            if let Some(panel) = panel {
                let height = screen.vm.get(panel, "panelHeight").number();
                assert!(height.is_finite(), "{movie}: panelHeight {height}");
                if let crate::apt_vm::Value::Object(root) = screen.vm.get(panel, "mScreen") {
                    assert_eq!(screen.vm.get(root, "_y").number(), 360. - height / 2., "{movie}: the panel is centred");
                }
            }
            assert!(seen[60..].iter().all(|&n| n > 0), "{movie} draws nothing on screen: {seen:?}");
        }
    }
}
