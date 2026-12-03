//! The Skate School lessons in the game (plan Tasks 25, 28, 29; spec 12): a career row whose port is
//! [`Port::Lesson`] (tut_sksc_01, 02, 06, 03, 04) runs retail's `tutorials` graph ([`Lesson`]) on the skater, its
//! objectives from the export's `rows/<row>.json` on [`skate3_objectives::Group`], and answers the career with
//! [`ChallengeResult`]. Driven as skate3_film drives a Film challenge (its `run` / `step` / `begin` / `end`), without
//! match_core: the lesson moves the skater itself. Not tested in play.
//!
//! One group per lesson: the export writes each objective record as a group of one; MakeObjectives(LocalPlayerID)
//! makes one group of all of them (a master's completion marks every other objective, stage1_school 3.1), under the
//! row's ObjectiveFlow. The skater natives the lessons' snippets call that [`Sense`] lacks are [`Answers`]. The
//! objectives' intro, complete and hint groups play on a [`Presenter`] whose [`LessonStage`] performs their events
//! (the input restriction, the pin, the callouts, the coach's lines, the central messages); the others are logged.
//!
//! The HUD group (HUD2.CreateGroup in make_hud to DeleteGroup in complete: ObjectiveHUD, TutorialInstructionHUD,
//! OwnedItHUD; review 11-07 C3) draws the online modes' movies (skate3_modes' HudDriver) and the callouts on the
//! career layer (callout.rs); the coach's lines play through the career's [`Voice`]. The row's VisualIndicators (its own
//! and its objectives') go to the career's indicators (indicators.rs). The graph's other natives with no engine hook in
//! this build are logged and skipped ([`Cmd`]: HOM, Progression's lock, the manual meter). The row's own Intro / Restart groups play on the same presenter (review 11-07): an NIS
//! (event 5) on the cutscene player from the export's `scenes/tutorial.json`, a TeleportLocalPlayer (8) as a move of the
//! skater. The end dialog 33 is film_run's.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use serde::Deserialize;
use serde_json::Value as Json;

use super::data::{CareerData, Event as PresEvent, Locator};
use super::glue::{Career, ChallengeResult, StartRow};
use super::mode::ModeExit;
use super::rules::Outcome;
use super::speech::{Speakers, Voice};
use crate::{
    apt_screen::Screens,
    challenge::{LessonMenu, LessonRequest, cutscene::Cutscene},
    config::Config,
    input::{ControllerInput, PublishedTickInput},
    map_transition::MapTransition,
    physics::{PlayerControls, SkaterRuntime},
    session_marker::SessionMarker,
    skate_audio::StreamPcm,
    skate3_film::{self, Frame, Sense},
    skate3_modes::{self, ChallengeFade, Component, Graph, HudDriver, ModeData, Msg, Rt, View, Volume, WHITE},
    skate3_objectives::{Group, GroupDef, ObjectiveDef, Out, Skater, Value},
    skate3_present::{self, Presenter, Signal, Stage, Wait},
    skate3_tutorial::{self, Cmd, Lesson, Port, Pres, St},
    tip_loader::LoadingHold,
};

/// Online.GetLocalPlayerID: single player.
const ME: usize = 0;
/// The objective group pointer the graph hears (tutorials.lua compares it only with its own).
const GROUP: u32 = 100;
/// PhysicalStateId category Air (GetStateCategory; skate3_film's AIR).
const AIR: u32 = 200;
/// Presentation event TeleportLocalPlayer (presentation.md 1.1).
const TELEPORT: u64 = 8;
/// The sim's own step, 1/60 (0x3c888889, physics/clock.rs): SetSimRate(N)'s rate N/60 asks a step 1/N of the clock.
const NORMAL_STEP: f32 = f32::from_bits(0x3c88_8889);
/// The session marker lists' caller (SessionMarker.Disable/Enable*SessionMarker), for a lesson's events 11-14.
const MARKER_BY: &str = "lesson";
/// shortcut: a scene the cutscene player never reports ended is cut this long after its length; drop it once the
/// player is known to end every career scene.
const SCENE_SLACK: f64 = 2.;
/// The HUD movies' warnings name the lessons so.
const LABEL: &str = "lesson";

// ---------------------------------------------------------------- data (rows/<row>.json, plan Task 6)
#[derive(Deserialize)]
struct RowFile {
    /// {"Objectives": [{PointRequirement, objectives}, ...]}.
    groups: Json,
    points_objective: ObjectiveDef,
    #[serde(default)]
    trigger_volumes: BTreeMap<String, Option<Volume>>,
    /// skatercollections: trick group -> its scorables.
    #[serde(default)]
    trick_group_members: HashMap<String, Vec<String>>,
    #[serde(default)]
    presentation: Presentation,
    /// ObjectiveFlow {type, count}.
    flow: Option<[u32; 2]>,
    /// HostCharacter / AudioCharacterOverride, for the coach's lines.
    #[serde(default)]
    speech: Speakers,
}

/// The row's IntroPresentationEvents / RestartPresentationEvents (Outro is empty for every lesson, stage1_school 3).
#[derive(Deserialize, Default)]
struct Presentation {
    #[serde(rename = "Intro", default)]
    intro: Vec<PresEvent>,
    #[serde(rename = "Restart", default)]
    restart: Vec<PresEvent>,
}

/// MakeObjectives' one group: every exported group's objectives in order.
/// The lessons have no PointRequirement (stage1_school 3), so no points objective.
fn lesson_group(groups: &Json) -> Result<GroupDef, String> {
    let mut objectives = Vec::new();
    for g in groups.get("Objectives").and_then(Json::as_array).ok_or("no Objectives group")? {
        for o in g.get("objectives").and_then(Json::as_array).ok_or("an objective group without objectives")? {
            objectives.push(serde_json::from_value::<Option<ObjectiveDef>>(o.clone()).map_err(|e| e.to_string())?);
        }
    }
    Ok(GroupDef { point_requirement: None, objectives })
}

/// self.VisualIndicators.Count. INFERRED: the row's own VisualIndicators are its export entries without an objective
/// (4 for tut_sksc_02, 6 for tut_sksc_04, as stage1_school 3 lists them); the rest are the objectives'.
fn own_indicators(d: &CareerData, id: &str) -> usize {
    d.indicators.get(id).map_or(0, |all| all.iter().filter(|i| i.objective.is_empty()).count())
}

/// The locators a group of the row's file teleports to (TeleportLocalPlayer's `a`), anywhere in it.
fn teleports(v: &Json, out: &mut Vec<String>) {
    match v {
        Json::Array(items) => items.iter().for_each(|i| teleports(i, out)),
        Json::Object(map) => {
            if map.get("kind").and_then(Json::as_u64) == Some(TELEPORT)
                && let Some(a) = map.get("args").and_then(|a| a.get(0)).and_then(Json::as_str)
            {
                out.push(a.to_owned());
            }
            map.values().for_each(|i| teleports(i, out));
        }
        _ => {}
    }
}

/// The row's group `p` as the presenter plays it (presentationeventgroupfinished carries this name).
fn group_name(id: &str, p: Pres) -> String {
    format!("{id}/{p:?}")
}

/// RepositionAI's slot 0 of the StartLocation (online_map::locator_slot): the locator's first child, else itself.
fn start_of(l: &Locator) -> [[f32; 4]; 4] {
    let mut at = l.matrix;
    if let Some(slot) = l.slots.first().filter(|s| s.len() == 4 && s.iter().all(|r| r.len() == 4)) {
        for (row, values) in at.iter_mut().zip(slot) {
            row.copy_from_slice(values);
        }
    }
    at
}

fn outcome_of(o: skate3_tutorial::Outcome) -> Outcome {
    match o {
        skate3_tutorial::Outcome::Owned => Outcome::Owned,
        skate3_tutorial::Outcome::Abandoned => Outcome::Abandoned,
    }
}

// ---------------------------------------------------------------- the skater, as the lessons' snippets see it
/// What one physics tick adds to skate3_film's [`Frame`] for the lessons.
#[derive(Clone, Default)]
struct Extra {
    in_air: bool,
    /// The row's volumes the skater is in (instance ids), as the Frame's.
    inside: Vec<u64>,
    /// The scorables announced this tick.
    announced: Vec<&'static str>,
    /// The session marker's sets / uses so far.
    markers: (u64, u64),
    /// The right stick's Y, up positive (the tick's gameplay action 4).
    right_y: f32,
}

#[derive(Default)]
struct Tick {
    frame: Frame,
    extra: Extra,
}

/// The tick before, for the group's events.
#[derive(Default)]
struct Was {
    seen: bool,
    open: bool,
    wiping: bool,
    inside: Vec<u64>,
    markers: (u64, u64),
}

/// [`Sense`] plus the skater natives the lessons call that it lacks (plan Task 25's seven less the group's three).
struct Answers<'a> {
    sense: &'a mut Sense,
    in_air: bool,
    on_board: bool,
    speed: f32,
    right_y: f32,
}

impl Skater for Answers<'_> {
    fn native(&mut self, name: &str, args: &[Value]) -> Option<Value> {
        Some(match name {
            // INFERRED: on the board is not off it (ObjectiveLocomotion.IsOffBoard, category 500).
            "ObjectiveLocomotion.IsOnBoard" => Value::Bool(self.on_board),
            "ObjectiveLocomotion.IsInAir" => Value::Bool(self.in_air),
            // INFERRED: the board's speed (physical skateboard +0x80), the unit not traced; only a hint reads it.
            "ObjectiveLocomotion.GetSpeed" => Value::Num(self.speed),
            // INFERRED: the raw value is the conditioned stick (xbox.rs condition), -1 to 1; the lessons compare it with
            // -1.0 and 1.0 only.
            "Input.GetRawRightStickYValue" => Value::Num(self.right_y),
            _ => return self.sense.native(name, args),
        })
    }
    fn in_group(&self, group: &str, trick: &str) -> bool {
        self.sense.in_group(group, trick)
    }
}

/// One tick of the skater through the lesson's group: its messages. skate3_film::feed's order (sequencebegin, the
/// volumes entered, the tricks, sequencecomplete, wipeoutover, the marker, then the per-frame update 0x82c6f998), with
/// [`Answers`] for the skater; film's feed with no groups steps the [`Sense`].
fn feed(group: &mut Group, sense: &mut Sense, was: &mut Was, frame: Frame, x: &Extra) -> Vec<Out> {
    let (open, wiping, ended) = (frame.sequence_open(), frame.wiping(), frame.sequence_end(was.open));
    let (on_board, speed) = (!frame.off_board(), frame.speed());
    let mut none: [(u32, Group); 0] = [];
    let _ = skate3_film::feed(&mut none, sense, frame);
    let set = was.seen && x.markers.0 > was.markers.0;
    let used = was.seen && x.markers.1 > was.markers.1;
    let mut sk = Answers { sense, in_air: x.in_air, on_board, speed, right_y: x.right_y };
    let mut out = Vec::new();
    if open && !was.open {
        group.sequence_begin();
    }
    for &v in x.inside.iter().filter(|v| !was.inside.contains(v)) {
        out.extend(group.trigger_enter(v, &mut sk));
    }
    for t in &x.announced {
        group.trick(t);
    }
    if let Some((score, aborted)) = ended {
        out.extend(group.sequence_complete(score as i32, aborted, &mut sk));
    }
    if !wiping && was.wiping {
        group.wipeout_over();
    }
    if set {
        out.extend(group.marker(false, &mut sk));
    }
    if used {
        out.extend(group.marker(true, &mut sk));
    }
    out.extend(group.tick(&mut sk));
    *was = Was { seen: true, open, wiping, inside: x.inside.clone(), markers: x.markers };
    out
}

// ---------------------------------------------------------------- the objectives' groups
/// What the presentation groups do in this build: EnableInputRestriction / ClearInputRestrictions and Pin /
/// UnpinLocalPlayer reach the skater, an NIS plays (the group waits for it), a TeleportLocalPlayer moves the skater, a
/// Show / HideTutorialCalloutHUD puts the callout up or takes it down, a Speech / SpeechNoWait asks the career's voice
/// for the line (a Speech holds its group until the line's speech-done or the runner's 10 s timer), a CentralMessage
/// shows on hudcentral; every other event is logged and goes on at once.
#[derive(Default)]
struct LessonStage {
    /// In order: `Some(mask)` EnableInputRestriction, `None` ClearInputRestrictions; taken by the glue each frame.
    restrictions: Vec<Option<u32>>,
    /// The last Pin (true) / Unpin (false), until taken.
    pinned: Option<bool>,
    /// The NIS asked for (the group waits for NisEnded), and the locators TeleportLocalPlayer asked for: taken by the
    /// glue each frame.
    nis: Option<String>,
    moves: Vec<String>,
    /// The last Show (Some) / HideTutorialCalloutHUD (None) asked, until taken.
    callout: Option<super::callout::Wanted>,
    /// The lines asked (speaker, id), and the central messages (string ids), until taken.
    said: Vec<(u32, u32)>,
    central: Vec<String>,
    /// Review 11-08 C3: the SFX's front-end sounds (their AttribSys ids), the last SetSimRate's step (Some) or its
    /// RestoreSimRate (None), the last Show / HideTrickAnalyzer and Show / HideMiniMap, and the session marker's list
    /// changes in order (Set, enabled): taken by the glue each frame.
    sounds: Vec<u64>,
    sim: Option<Option<f32>>,
    analyzer: Option<bool>,
    minimap: Option<bool>,
    markers: Vec<(bool, bool)>,
    /// P16: the last Show / HideMiniMap played and the AddIcon set (name, locator), for skate3_career::minimap.
    minimap_last: Option<bool>,
    icons: std::collections::BTreeSet<(String, String)>,
    /// SI7: the last Activate (true) / DeactivateMinimalScoringHUD (false), for scoring_hud.
    scoring: Option<bool>,
    /// The row's AudioCharacterOverride (rows/<row>.json speech), for the speaker of an `Unknown` line.
    over: u32,
    log: Vec<String>,
    /// SI6: the Replay (19) asked (seconds, scene): the group waits for ReplayEnded; taken by the glue.
    replay: Option<(f32, String)>,
}

impl LessonStage {
    fn skip(&mut self, line: String) -> Wait {
        self.log.push(line);
        Wait::Done
    }
}

impl Stage for LessonStage {
    fn fade(&mut self, out: bool) -> Wait {
        self.skip(format!("fade out {out}"))
    }
    /// The speaker as the handler resolves the name (0x8257c418-0x8257c4b8: AudioCharacterOverride for `Unknown`).
    fn speech(&mut self, character: &str, id: u32, wait: bool) -> Wait {
        let line = (super::speech::speaker(character, self.over), id);
        self.said.push(line);
        if wait { Wait::Until(Signal::SpeechDone(line.0, line.1)) } else { Wait::Done }
    }
    fn nis(&mut self, name: &str, _option: &str) -> Wait {
        self.nis = Some(name.to_owned());
        Wait::Until(Signal::NisEnded)
    }
    fn pin(&mut self, pinned: bool) -> Wait {
        self.pinned = Some(pinned);
        Wait::Done
    }
    /// INFERRED (the handler is not traced): the skater moves at once, as the career's groups move the player
    /// (present_run.rs).
    fn teleport(&mut self, locator: &str) -> Wait {
        self.moves.push(locator.to_owned());
        Wait::Done
    }
    /// Enable / Disable Set / Use SessionMarker (11-14) take the lists the Lua's SessionMarker natives take (0x82D55710
    /// .., session_marker): INFERRED (the event's handler is not traced).
    fn session_marker(&mut self, set: bool, enabled: bool) -> Wait {
        self.markers.push((set, enabled));
        Wait::Done
    }
    fn hud(&mut self, shown: bool) -> Wait {
        self.skip(format!("HUD shown {shown}"))
    }
    /// Show / HideMiniMap (15 / 16): HUD2's MiniMap component, as the online modes' HUD2.Show(MiniMap).
    fn minimap(&mut self, shown: bool) -> Wait {
        self.minimap = Some(shown);
        Wait::Done
    }
    fn hom_effect(&mut self, enabled: bool) -> Wait {
        self.skip(format!("HOM effect {enabled}"))
    }
    /// SI6: Replay (19), TRACED (TU3 0x8257AD54): the last `seconds` of the recording (the newest record's time, 0x82dbc7d8,
    /// less seconds * 60 ticks, to it) under `scene` (the career export's highlights/), entered on the NIS player as
    /// NIS.EnterReplayNIS enters one (vt+0x14 0x8285EC08: gameplay's input contexts swapped for the NIS's while it plays) and
    /// played by the glue (skate3_career::highlight_reel, its take over the window as 0x8282A8F8 runs it); the group waits
    /// for its end (0x8257AE30: the playback's state 1).
    fn replay(&mut self, seconds: f32, scene: &str) -> Wait {
        self.replay = Some((seconds, scene.to_owned()));
        Wait::Until(Signal::ReplayEnded)
    }
    fn callout(&mut self, callout: Option<(&str, &str)>) -> Wait {
        self.callout = Some(callout.map(|(gesture, text)| (gesture.to_owned(), text.to_owned())));
        Wait::Done
    }
    fn central(&mut self, text: &str) -> Wait {
        self.central.push(text.to_owned());
        Wait::Done
    }
    fn achievement(&mut self, name: &str) -> Wait {
        self.skip(format!("achievement {name}"))
    }
    /// Show / HideTrickAnalyzer (37 / 38): the On Screen Help trick analyser (hud_meters), over the player's choice.
    fn trick_analyzer(&mut self, shown: bool) -> Wait {
        self.analyzer = Some(shown);
        Wait::Done
    }
    fn manual_meter(&mut self, shown: bool) -> Wait {
        self.skip(format!("manual meter shown {shown}"))
    }
    /// SetSimRate(N) (rate N/60): the clock's step 1/N, asked each tick until RestoreSimRate (None) stops it.
    fn sim_rate(&mut self, rate: Option<f32>) -> Wait {
        match rate {
            Some(r) if r > 0. => self.sim = Some(Some(NORMAL_STEP / r)),
            None => self.sim = Some(None),
            // PauseSim (45): no stage-1 lesson has one.
            Some(_) => return self.skip("PauseSim (no stage-1 lesson has one)".into()),
        }
        Wait::Done
    }
    /// SI7: FrontEndServiceProviderGroupHUD's handler (0x82578A80, its type ids 8 / 9) clears (49) or sets (50) the "main"
    /// group's trick display element's +0x8D / +0x8E / +0x8F; scoring_hud sends the trick display the SetStates.
    fn minimal_scoring_hud(&mut self, on: bool) -> Wait {
        self.scoring = Some(on);
        Wait::Done
    }
    fn input_restriction(&mut self, mask: Option<u32>) -> Wait {
        self.restrictions.push(mask);
        Wait::Done
    }
    fn fmv(&mut self, name: &str) -> Wait {
        self.skip(format!("FMV {name}"))
    }
    /// SFX (65): the speech handler's SFX entry (0x8257c350-0x8257c3c4) plays the AttribSys hash of `a` (0x82B73AC0) on
    /// the sound root (0x830CFDC4 vt+0x2c(id, 0), GlobalFEPlaySound's own call) and goes on at once; `b` is not read.
    fn sfx(&mut self, a: &str, _b: &str) -> Wait {
        if !a.is_empty() {
            self.sounds.push(skate_data::attrib_hash::hash(a));
        }
        Wait::Done
    }
    /// AddIcon / RemoveIcon (66 / 67): the minimap provider's icon `a` at the locator `b` (skate3_career::minimap).
    fn icon(&mut self, add: bool, a: &str, b: &str) -> Wait {
        let key = (a.to_owned(), b.to_owned());
        if add {
            self.icons.insert(key);
        } else {
            self.icons.remove(&key);
        }
        Wait::Done
    }
    fn map_tutorial(&mut self) -> Wait {
        self.skip("map tutorial".into())
    }
}

// ---------------------------------------------------------------- the glue
struct Play {
    id: String,
    g: Lesson,
    rt: Rt<St>,
    def: GroupDef,
    points: ObjectiveDef,
    /// ObjectiveFlow {type, count} (challenge_global_data).
    flow: [u32; 2],
    /// Objectives.MakeObjectives' group, until DeleteObjectiveGroup.
    group: Option<Group>,
    sense: Sense,
    was: Was,
    volumes: Vec<(u64, Volume)>,
    /// The StartLocation (RepositionAI's target) and whether the skater lands on its board (!SpawnOffboard).
    start: Option<[[f32; 4]; 4]>,
    on_board: bool,
    /// The last reposition carried out, and one waiting for the skater to be free.
    placed: u32,
    moving: Option<[[f32; 4]; 4]>,
    /// The export's scenes folder and each scene's length (scenes/tutorial.json).
    scenes: PathBuf,
    lengths: HashMap<String, f64>,
    /// The row's Intro / Restart groups, the one put on the presenter, and the locators its file's groups teleport to.
    groups: Presentation,
    row_group: Option<Pres>,
    places: HashMap<String, [[f32; 4]; 4]>,
    /// A group's scene is on the cutscene player, cut at this time.
    scene: Option<f64>,
    /// The objectives' groups (StartPresentation 0x82dbaca0) and what they do here, and the last frame's time.
    presenter: Presenter,
    stage: LessonStage,
    last: f64,
    state: St,
    /// HUD2.CreateGroup (make_hud L21-30) until DeleteGroup (complete L120): the HUD group is drawn.
    hud_up: bool,
    /// The HUD group's movies and their strings, the row's title (Objective_GetActivityTitle), the callout wanted.
    hud: HudDriver,
    data: ModeData,
    title: String,
    names: Vec<String>,
    wanted: super::callout::Wanted,
    /// The row's HostCharacter / AudioCharacterOverride (rows/<row>.json `speech`).
    speakers: Speakers,
    /// The row's VisualIndicators (its own and its objectives').
    indicators: super::indicators::RowIndicators,
    /// SI4: the objectives' HUD texts and the row's list rule (rows/<row>.json).
    objectives: crate::skate3_modes::ObjectiveTexts,
}

/// The lesson the career started, if any.
#[derive(Resource, Default)]
pub(crate) struct LessonRun {
    /// A lesson row accepted, waiting for its world load.
    pub(super) pending: Option<String>,
    play: Option<Play>,
    probe: Vec<Tick>,
    volumes: Vec<(u64, Volume)>,
    live: bool,
    /// A group restricted or pinned the skater: both are released when the lesson ends.
    held: bool,
    /// Dialog 33 on the career layer (film_run's end screens; review 11-07 C3).
    ends: super::film_run::Ends,
    /// The callout on the career layer, and whether the HUD group's movies are up.
    callout: super::callout::Callout,
    drawn: bool,
    /// This run wrote the career's indicators (indicators.rs `publish`).
    indicated: bool,
    /// SetSimRate's step (1/N), posted to the sim's clock each tick while it holds (`probe`).
    sim_step: Option<f32>,
    /// SI6: a group's Replay playing.
    reel: Option<super::highlight_reel::HighlightReel>,
}

impl LessonRun {
    /// A lesson is starting or running (for the career's `Ready::challenge_running`).
    #[must_use]
    pub(super) fn running(&self) -> bool {
        self.play.is_some() || self.pending.is_some()
    }

    /// N8 (review 11-08): the lesson's Pause.DisablePauseMenuAndBackpack is in force (glue's start_blocked).
    #[must_use]
    pub(super) fn pause_disabled(&self) -> bool {
        self.play.as_ref().is_some_and(|p| p.rt.pause_disabled)
    }

    /// NIS-SKIP-STORY: the lesson's end screen is up; it takes A (nis_skip).
    #[must_use]
    pub(super) fn screens_up(&self) -> bool {
        self.ends.is_open()
    }

    /// P16: the running lesson's last Show / HideMiniMap and its AddIcon set (skate3_career::minimap).
    #[must_use]
    pub(super) fn minimap(&self) -> Option<(Option<bool>, &std::collections::BTreeSet<(String, String)>)> {
        self.play.as_ref().map(|p| (p.stage.minimap_last, &p.stage.icons))
    }

    /// SI7: the running lesson's last Activate (true) / DeactivateMinimalScoringHUD (false), for scoring_hud; none once it
    /// ends, as the HUD provider's Reset (0x825799F8, INFERRED at the run's end as the minimap provider's) sets them back.
    #[must_use]
    pub(crate) fn minimal_scoring(&self) -> Option<bool> {
        self.play.as_ref().and_then(|p| p.stage.scoring)
    }
}

/// The lesson row's graph and objectives (tutorials.lua `initial` entered); the HUD's strings from the movies under
/// `asset_root`.
fn begin(d: &CareerData, id: &str, now: f64, asset_root: Option<&Path>) -> Result<Play, String> {
    let row = d.row(id).ok_or("not in career.json")?;
    let path = d.root.join("rows").join(format!("{id}.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: RowFile = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let def = lesson_group(&file.groups)?;
    let flow = file.flow.unwrap_or([0, 1]);
    // Built once here, so a snippet the runtime cannot read stops the start rather than MakeObjectives.
    Group::with_flow(ME, &def, &file.points_objective, flow)?;
    let scenes = d.root.join("scenes");
    let tutorial: Option<Json> = std::fs::read(scenes.join("tutorial.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let lengths = (tutorial.as_ref().and_then(|t| t.get("scenes")?.as_object()).into_iter().flatten())
        .filter_map(|(name, s)| Some((name.clone(), s.get("duration")?.as_f64()?)))
        .collect();
    let mut names = Vec::new();
    teleports(&file.groups, &mut names);
    names.extend(file.presentation.intro.iter().chain(&file.presentation.restart).filter(|e| u64::from(e.kind) == TELEPORT).filter_map(|e| e.args.first().cloned()));
    let places = names.into_iter().filter_map(|n| Some((n.clone(), d.locators.get(&n)?.matrix))).collect();
    let start = row.start.as_deref().and_then(|s| d.locators.get(s)).map(start_of);
    if start.is_none() {
        warn!("Skate 3 lesson {id}: StartLocation {:?} is not in the export; the skater stays where it is", row.start);
    }
    let mut g = Lesson::new(row.key, !file.presentation.intro.is_empty(), !file.presentation.restart.is_empty(), own_indicators(d, id));
    g.driven = true;
    let mut rt = Rt::new(St::Initial, 1, now);
    skate3_modes::start(&mut g, &mut rt);
    info!("Skate 3 lesson {id}: started ({} objectives)", def.objectives.len());
    // The language every HUD movie carries, then the career's (as Follow the Leader's HUD).
    let mut strings = super::follow_run::hud_strings(asset_root);
    strings.extend(d.strings.iter().map(|(k, v)| (k.clone(), v.clone())));
    Ok(Play {
        id: id.to_owned(),
        g,
        rt,
        points: file.points_objective,
        flow,
        def,
        group: None,
        sense: Sense::new(file.trick_group_members),
        was: Was::default(),
        volumes: file.trigger_volumes.iter().filter_map(|(k, v)| Some((k.parse().ok()?, v.clone()?))).collect(),
        start,
        on_board: !row.offboard,
        placed: 0,
        moving: None,
        scenes,
        lengths,
        groups: file.presentation,
        row_group: None,
        places,
        scene: None,
        presenter: Presenter::default(),
        stage: LessonStage { over: file.speech.over(), ..LessonStage::default() },
        last: now,
        state: St::Initial,
        hud_up: false,
        hud: HudDriver::default(),
        data: ModeData { root: d.root.clone(), rows: BTreeMap::new(), strings, intros: HashMap::new() },
        title: d.text(&row.title).to_owned(),
        names: vec!["Player 1".into()],
        wanted: None,
        speakers: file.speech,
        indicators: super::indicators::RowIndicators::new(d, id),
        objectives: super::screens::row_objectives(d, id, crate::hud_runtime::imperial()).map(|r| r.texts()).unwrap_or_default(),
    })
}

/// The graph's Objectives.* calls on the group; the rest logged (no engine hook in this build).
fn apply(play: &mut Play) {
    for c in std::mem::take(&mut play.g.cmds) {
        match c {
            Cmd::Make => match Group::with_flow(ME, &play.def, &play.points, play.flow) {
                Ok(g) => play.group = Some(g),
                Err(e) => warn!("Skate 3 lesson {}: {e}", play.id),
            },
            Cmd::Evaluate(on) => play.group.iter_mut().for_each(|g| g.enabled = on),
            Cmd::ResetAll => play.group.iter_mut().for_each(Group::reset),
            Cmd::Reset(i) => play.group.iter_mut().for_each(|g| g.reset_objective(i)),
            Cmd::Start => play.group.iter_mut().for_each(Group::activate_start),
            Cmd::Delete => play.group = None,
            // HUD2.CreateGroup (make_hud L21-30) / DeleteGroup (complete L120); VisualIndicators.CreateGroup (L29)
            // follows the HUD group's in make_hud.
            Cmd::Hud(on) => {
                play.hud_up = on;
                if on {
                    play.indicators.create_group();
                }
            }
            // The row's own VisualIndicators (challenge_running L52-55, complete L123-127).
            Cmd::Indicator { index, add } => play.indicators.own(index, add),
            Cmd::IndicatorsDelete => play.indicators.delete_group(),
            // abandonchallenge's quit line (L138-143), on the career's voice with the groups' lines.
            Cmd::Speech { character, id } => play.stage.said.push((character, id)),
            // ChallengePresentation.RemoveAllPresentationGroups (complete L130).
            Cmd::Unpresent => play.presenter.clear(),
            // HUD2.SetTrickAnalyzerEnabled (complete L118-135's false): the analyser the groups' event 37 showed.
            Cmd::TrickAnalyzer(on) => play.stage.analyzer = Some(on),
            other => info!("Skate 3 lesson {}: {other:?} (no engine hook in this build)", play.id),
        }
    }
}

/// Delivers what is due and applies the graph's calls until nothing is left (skate3_film's pump).
fn pump(play: &mut Play, now: f64) {
    for _ in 0..64 {
        apply(play);
        if play.rt.due().is_none_or(|d| d > now) {
            break;
        }
        skate3_modes::advance(&mut play.g, &mut play.rt, now);
    }
    apply(play);
}

/// ChallengePresentation.StartPresentation of the row's own group (intro_pres L244-245, restarted L194-195) on the
/// challenge's presenter, which the objectives' groups share (INFERRED: both are the challenge's presenter,
/// stage1_traces 4.6), so it queues behind one that plays.
fn start_row_group(play: &mut Play) {
    if play.g.playing == play.row_group {
        return;
    }
    play.row_group = play.g.playing;
    let Some(p) = play.row_group else { return };
    let events = match p {
        Pres::Intro => &play.groups.intro[..],
        Pres::Restart => &play.groups.restart[..],
        // OutroPresentationEvents is empty for every lesson (stage1_school 3).
        Pres::Outro => &[],
    };
    let events = events.iter().map(|e| skate3_present::Event::from_args(e.kind, &e.args, e.flags)).collect();
    play.presenter.start(skate3_present::Group { name: group_name(&play.id, p), events });
}

/// One frame of a running lesson.
fn step(play: &mut Play, now: f64, skater: Option<&mut SkaterRuntime>, mut cutscene: Option<&mut Cutscene>, menu: Option<&mut LessonMenu>, ticks: Vec<Tick>) {
    // The Start menu's Restart / Abandon Lesson: restartchallenge (L146-148) / abandonchallenge (L138-143).
    match menu.and_then(|m| m.request.take()) {
        Some(LessonRequest::Restart) => skate3_modes::dispatch(&mut play.g, &mut play.rt, Msg::Restart),
        Some(LessonRequest::Abandon) => play.g.abandon(&mut play.rt),
        None => {}
    }
    pump(play, now);
    start_row_group(play);

    // This skater through the objectives.
    for Tick { frame, extra } in ticks {
        let Some(group) = play.group.as_mut() else { break };
        let outs = feed(group, &mut play.sense, &mut play.was, frame, &extra);
        for p in group.presentations() {
            let name = p.name.clone();
            if play.presenter.start(p) {
                info!("Skate 3 lesson {}: objective group {name}", play.id);
            }
        }
        for o in outs {
            match o {
                Out::AllComplete => play.rt.post(Msg::GroupAll { group: GROUP }),
                Out::Complete { index, .. } => info!("Skate 3 lesson {}: objective {index} complete", play.id),
                _ => {}
            }
        }
        pump(play, now);
    }

    // The scene a group waits on: its end (or its cut) is NisEnded; a cleared presenter (complete's
    // RemoveAllPresentationGroups) stops it.
    if let Some(until) = play.scene
        && (!play.presenter.busy() || cutscene.as_deref().is_none_or(|c| c.ended() || !c.active()) || now >= until)
    {
        if let Some(c) = cutscene.as_deref_mut() {
            c.stop();
        }
        play.scene = None;
        play.presenter.signal(Signal::NisEnded);
    }
    let dt = (now - play.last) as f32;
    play.last = now;
    for name in play.presenter.tick(dt, &mut play.stage) {
        info!("Skate 3 lesson {}: group {name} ended", play.id);
        // presentationeventgroupfinished of the row's own group (intro_pres L251-256, restarted L204-212).
        if play.row_group.is_some_and(|p| name == group_name(&play.id, p)) {
            skate3_modes::dispatch(&mut play.g, &mut play.rt, Msg::Presented);
            pump(play, now);
        }
    }
    // The groups' callout for the TutorialInstructionHUD, and their central messages on hudcentral. INFERRED (the
    // event's handler is not traced): HUD2.ShowCentralMessage's defaults, White and no audio hook.
    if let Some(wanted) = play.stage.callout.take() {
        play.wanted = wanted;
    }
    for text in std::mem::take(&mut play.stage.central) {
        play.rt.central(&text, WHITE, &[], 0);
    }
    // Show / HideMiniMap: main.minimap's element (MiniMapEventServiceProvider 0x82577560), drawn by skate3_minimap
    // through skate3_career::minimap (P16).
    if let Some(shown) = play.stage.minimap.take() {
        play.rt.show(Component::MiniMap, shown);
        play.stage.minimap_last = Some(shown);
    }
    // A group's NIS on the cutscene player, cut SCENE_SLACK past its length; one the export does not time (or with no
    // player) ends at once.
    if let Some(name) = play.stage.nis.take() {
        match (play.lengths.get(&name), cutscene.as_deref_mut()) {
            (Some(&length), Some(c)) => {
                info!("Skate 3 lesson {}: NIS {name}", play.id);
                c.start(&play.scenes, &name);
                // NIS-SKIP-STORY: a presentation's NIS plays skippable (0x8257ACA0 -> NISPlayer vt+0x10, r7 = 1).
                c.allow_skip();
                play.scene = Some(now + length + SCENE_SLACK);
            }
            _ => {
                warn!("Skate 3 lesson {}: NIS {name}: not in the export's scenes or no cutscene player; skipped", play.id);
                play.presenter.signal(Signal::NisEnded);
            }
        }
    }
    // TeleportLocalPlayer: the skater to the locator once it is free, as the reposition moves it.
    for name in std::mem::take(&mut play.stage.moves) {
        match play.places.get(&name) {
            Some(&at) => play.moving = Some(at),
            None => warn!("Skate 3 lesson {}: teleport to {name}: not in the export", play.id),
        }
    }
    for line in play.stage.log.drain(..) {
        info!("Skate 3 lesson {}: {line} (no engine hook in this build)", play.id);
    }

    // AI.RepositionAI(id, StartLocation, ...): the skater to the start at the fade's black, on foot for SpawnOffboard.
    if let Some((seq, _)) = play.rt.landed(ME)
        && play.placed != seq
    {
        play.placed = seq;
        play.moving = play.start;
    }
    if let Some(skater) = skater
        && let Some(at) = play.moving
        && !crate::match_core::teleport_blocked(skater)
    {
        play.moving = None;
        if let Err(e) = skater.travel_to_as(at, play.on_board) {
            warn!("Skate 3 lesson {}: teleport: {e}", play.id);
        }
    }

    if play.rt.state != play.state {
        play.state = play.rt.state;
        info!("Skate 3 lesson {}: {}", play.id, <Lesson as Graph>::name(play.state));
    }
    // The objectives' VisualIndicators by their statuses (SetStatus 0x82c73fc8), none once the group is deleted.
    let statuses: Vec<(String, u8)> = play.group.as_ref().map_or_else(Vec::new, |g| (0..g.len()).map(|i| (g.key(i).to_owned(), g.status(i))).collect());
    play.indicators.objectives(&play.id, &statuses);
}

/// Dialog 33 (end_options L259-269): the lesson's end dialog is up; a lesson is always won (spec 12.1: no fail path).
fn end_dialog(play: &Play) -> Option<super::film_run::Open> {
    (play.rt.dialog && play.rt.state == St::EndOptions).then_some(super::film_run::Open::Dialog { won: true })
}

/// The lesson is over: the scene, the cover, the fade and the Start menu's entries released.
fn close(run: &mut LessonRun, cutscene: Option<&mut Cutscene>, hold: Option<&mut LoadingHold>, fade: Option<&mut ChallengeFade>, menu: Option<&mut LessonMenu>) {
    if let Some(play) = run.play.take() {
        info!("Skate 3 lesson {}: ended", play.id);
        if play.scene.is_some()
            && let Some(c) = cutscene
        {
            c.stop();
        }
    }
    (run.live, run.volumes) = (false, Vec::new());
    run.probe.clear();
    if let Some(h) = hold {
        h.0 = false;
    }
    if let Some(f) = fade {
        f.0 = 0.;
    }
    if let Some(m) = menu {
        (m.active, m.request) = (false, None);
    }
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
fn run(
    mut lesson: ResMut<LessonRun>,
    career: Res<Career>,
    time: Res<Time>,
    transition: Option<Res<MapTransition>>,
    mut skater: Option<ResMut<SkaterRuntime>>,
    mut cutscene: Option<ResMut<Cutscene>>,
    (mut hold, mut fade, mut menu): (Option<ResMut<LoadingHold>>, Option<ResMut<ChallengeFade>>, Option<ResMut<LessonMenu>>),
    (mut starts, mut exits, mut results): (MessageReader<StartRow>, MessageReader<ModeExit>, MessageWriter<ChallengeResult>),
    (mut controls, mut pad): (Option<ResMut<PlayerControls>>, Option<ResMut<ControllerInput>>),
    (mut screens, mut sounds, keys, nav, config): (
        Option<ResMut<crate::apt_screen::Screens>>,
        MessageWriter<crate::skate_audio::FrontEndSoundRequest>,
        Option<Res<ButtonInput<KeyCode>>>,
        Option<Res<crate::customiser::Navigation>>,
        Option<Res<crate::config::Config>>,
    ),
    (mut commands, mut pcm, mut voice, graphics): (Commands, Option<ResMut<Assets<StreamPcm>>>, ResMut<Voice>, Option<Res<crate::graphics_menu::Menu>>),
    mut indicators: Option<ResMut<super::indicators::Drawn>>,
    (mut help, mut marker): (Option<ResMut<crate::hud_meters::OnScreenHelp>>, Option<ResMut<SessionMarker>>),
    mut replay: Option<ResMut<crate::replay::Replay>>,
) {
    let now = time.elapsed_secs_f64();
    let run = &mut *lesson;
    // A finished lesson's dialog leaves the career layer.
    if run.play.is_none() && run.ends.is_open() {
        run.ends.close(screens.as_deref_mut());
    }
    let data = career.state.as_ref().map(|s| s.data.clone());
    // SI10: a mode exit, or Start a New Career dropping the career's state.
    if super::glue::stopped(&career, &mut exits) {
        run.pending = None;
        if run.play.is_some() {
            info!("Skate 3 lesson: the career stopped; the lesson ends without a result");
            close(run, cutscene.as_deref_mut(), hold.as_deref_mut(), fade.as_deref_mut(), menu.as_deref_mut());
        }
    }
    for s in starts.read() {
        // Another row started: the career has moved on, the lesson running is abandoned.
        if let Some(play) = run.play.as_mut()
            && play.g.done.is_none()
        {
            info!("Skate 3 lesson {}: {} started; abandoned", play.id, s.row);
            play.g.abandon(&mut play.rt);
        }
        let is_lesson = data.as_ref().and_then(|d| d.row(&s.row)).is_some_and(|r| skate3_tutorial::port_of(r) == Some(Port::Lesson));
        run.pending = is_lesson.then(|| s.row.clone());
    }

    if let Some(play) = run.play.as_mut() {
        // The lines that ended: their speech-done (0x8257c588) for a Speech waiting on one.
        for (character, id) in voice.ended(now) {
            play.presenter.signal(Signal::SpeechDone(character, id));
        }
        step(play, now, skater.as_deref_mut(), cutscene.as_deref_mut(), menu.as_deref_mut(), std::mem::take(&mut run.probe));
        // SI6: a group's Replay: its last seconds under the scene, the group waiting for ReplayEnded; a cleared presenter
        // (complete's RemoveAllPresentationGroups) stops it. With no player it ends at once.
        if let Some((seconds, scene)) = play.stage.replay.take() {
            match (cutscene.as_deref_mut(), replay.as_deref_mut()) {
                (Some(c), Some(r)) => {
                    let (to, root) = (r.now(), play.data.root.join("highlights"));
                    run.reel = Some(super::highlight_reel::HighlightReel::start(&root, &scene, to - f64::from(seconds), to, c, r, now));
                }
                _ => play.presenter.signal(Signal::ReplayEnded),
            }
        }
        let ended = match (run.reel.as_mut(), cutscene.as_deref_mut(), replay.as_deref_mut()) {
            (Some(reel), Some(c), Some(r)) => reel.step(c, r, now).0 || !play.presenter.busy(),
            _ => false,
        };
        if ended && let (Some(reel), Some(c), Some(r)) = (run.reel.take(), cutscene.as_deref_mut(), replay.as_deref_mut()) {
            reel.stop(c, r);
            play.presenter.signal(Signal::ReplayEnded);
        }
        // The lines the groups and the graph asked, on the Dialog volume.
        let dialog = crate::music::one_shot(graphics.as_deref(), crate::music::DIALOG);
        for line in std::mem::take(&mut play.stage.said) {
            match pcm.as_deref_mut() {
                Some(pcm) => {
                    voice.say(&play.data.root, line, play.speakers.host(), now, &mut commands, pcm, dialog);
                }
                None => info!("Skate 3 lesson {}: speech {line:?} (no audio)", play.id),
            }
        }
        // Dialog 33 (end_options L259-269; review 11-07 C3): CHALLENGE COMPLETE! with Continue / Retry on the career layer,
        // answered with retail's buttons (film_run's Ends; a screen that cannot open answers Continue at once).
        let buttons = match (keys.as_deref(), nav.as_deref()) {
            (Some(k), Some(n)) => super::film_run::Pad::read(k, n),
            _ => super::film_run::Pad::default(),
        };
        let title = data.as_ref().and_then(|d| d.row(&play.id)).map(|r| r.title.clone()).unwrap_or_default();
        let root = config.as_ref().map(|c| c.asset_root.clone());
        let want = end_dialog(play);
        if want.is_some() && !run.ends.is_open() {
            info!("Skate 3 lesson {}: dialog {} {}", play.id, skate3_tutorial::END_DIALOG, skate3_tutorial::END_TITLE);
        }
        for answer in run.ends.step(want, &title, buttons, time.delta_secs(), screens.as_deref_mut(), &mut sounds, root.as_deref()) {
            let msg = match answer {
                crate::skate3_film::SoloInput::Continue => Msg::HudContinue,
                crate::skate3_film::SoloInput::Retry => Msg::HudRetry,
                crate::skate3_film::SoloInput::Restart => Msg::Restart,
                crate::skate3_film::SoloInput::Abandon => {
                    play.g.abandon(&mut play.rt);
                    continue;
                }
            };
            skate3_modes::dispatch(&mut play.g, &mut play.rt, msg);
            pump(play, now);
        }
        run.live = play.group.is_some();
        // The groups' EnableInputRestriction / ClearInputRestrictions and Pin / Unpin, on the local skater.
        for mask in play.stage.restrictions.drain(..) {
            run.held = true;
            if let Some(c) = controls.as_deref_mut() {
                match mask {
                    Some(bits) => c.restrict(bits),
                    None => c.clear_restrictions(),
                }
            }
        }
        if let (Some(pinned), Some(p)) = (play.stage.pinned.take(), pad.as_deref_mut()) {
            run.held = true;
            p.career = pinned;
        }
        // Review 11-08 C3: the groups' SFX on the front end's sound path, SetSimRate / RestoreSimRate on the sim's clock
        // (posted each tick by `probe`), the trick analyser and the session marker's lists.
        sounds.write_batch(play.stage.sounds.drain(..).map(crate::skate_audio::FrontEndSoundRequest));
        if let Some(step) = play.stage.sim.take() {
            run.held = true;
            run.sim_step = step;
        }
        if let (Some(shown), Some(h)) = (play.stage.analyzer.take(), help.as_deref_mut()) {
            run.held = true;
            h.lesson = shown;
        }
        for (set, enabled) in play.stage.markers.drain(..) {
            run.held = true;
            if let Some(m) = marker.as_deref_mut() {
                if set {
                    m.disable_set(MARKER_BY, !enabled);
                } else {
                    m.disable_use(MARKER_BY, !enabled);
                }
            }
        }
        // Challenge.OpenLoadingScreen / CloseLoadingScreen and RepositionAI's fade, as skate3_film shows them.
        if let Some(h) = hold.as_deref_mut() {
            h.0 = play.rt.covered && play.scene.is_none();
        }
        if let Some(f) = fade.as_deref_mut() {
            let alpha = if play.scene.is_some() { 0. } else { play.rt.fade_alpha(now) as f32 };
            if f.0 != alpha {
                f.0 = alpha;
            }
        }
    }

    // CompleteChallenge (complete, L118-135): the career's ChallengeResult. A lesson has no score.
    if let Some((id, outcome)) = run.play.as_ref().and_then(|p| Some((p.id.clone(), p.g.done?))) {
        results.write(ChallengeResult { row: id, outcome: outcome_of(outcome), score: 0 });
        close(run, cutscene.as_deref_mut(), hold.as_deref_mut(), fade.as_deref_mut(), menu.as_deref_mut());
    }

    if run.play.is_none()
        && let (Some(reel), Some(c), Some(r)) = (run.reel.take(), cutscene.as_deref_mut(), replay.as_deref_mut())
    {
        reel.stop(c, r);
    }
    // INFERRED (the teardown was not traced): a lesson that ends leaves no restriction, pin, slow motion, trick analyser
    // or session marker lock behind (the rate is back at 60 two ticks after its posts stop).
    if run.play.is_none() && run.held {
        run.held = false;
        run.sim_step = None;
        if let Some(c) = controls.as_deref_mut() {
            c.clear_restrictions();
        }
        if let Some(p) = pad.as_deref_mut() {
            p.career = false;
        }
        if let Some(h) = help.as_deref_mut() {
            h.lesson = false;
        }
        if let Some(m) = marker.as_deref_mut() {
            m.disable_set(MARKER_BY, false);
            m.disable_use(MARKER_BY, false);
        }
    }

    // The accepted lesson starts once any world load it needed is in (spec 12.6).
    if run.play.is_none()
        && let Some(id) = run.pending.clone()
        && !transition.as_ref().is_some_and(|t| t.busy())
    {
        run.pending = None;
        let root = config.as_ref().map(|c| c.asset_root.clone());
        match data.as_deref().ok_or_else(|| "the career is off".to_owned()).and_then(|d| begin(d, &id, now, root.as_deref())) {
            Ok(play) => {
                run.volumes = play.volumes.clone();
                if let Some(m) = menu.as_deref_mut() {
                    (m.active, m.request) = (true, None);
                }
                run.play = Some(play);
            }
            Err(e) => {
                warn!("Skate 3 lesson {id}: {e}; it ends Abandoned");
                results.write(ChallengeResult { row: id, outcome: Outcome::Abandoned, score: 0 });
            }
        }
    }
    // The row's VisualIndicators for skate2_arrows (glue::draw_markers).
    let drawn = run.play.as_ref().zip(data.as_ref()).map(|(p, d)| p.indicators.drawn(&d.locators));
    super::indicators::publish(indicators.as_deref_mut(), &mut run.indicated, drawn);
}

/// Every physics tick while the lesson's objectives exist: this skater's [`Tick`].
#[allow(clippy::needless_pass_by_value)]
fn probe(
    mut lesson: ResMut<LessonRun>,
    skater: Option<Res<SkaterRuntime>>,
    marker: Option<Res<SessionMarker>>,
    input: Option<Res<PublishedTickInput>>,
    mut camera: Option<ResMut<crate::camera::CameraRuntime>>,
) {
    let LessonRun { probe, volumes, live, sim_step, .. } = &mut *lesson;
    // SetSimRate (0x8256e4f0): while it holds, each tick posts its rate to the sim's clock, {1/N, 1 tick}
    // (Simulation::OnRequestSetSimRate 0x82857EC8, physics/clock.rs): the sim ticks at N Hz under its fixed 1/60 step.
    if let (Some(step), Some(camera)) = (*sim_step, camera.as_deref_mut()) {
        camera.simulation_rate_requests.push(skate_core::camera::SimulationRateRequest { timestep: step, ticks: 1 });
    }
    if !*live {
        probe.clear();
        return;
    }
    let Some(skater) = skater else { return };
    let at = skater.animated_skeleton.roots.animation_to_world[3];
    let at = Vec3::new(at[0], at[1], at[2]);
    let frame = skate3_film::frame_of(&skater, marker.as_deref(), volumes.as_slice(), None);
    let extra = Extra {
        in_air: skater.player_state.current().category() == AIR,
        inside: volumes.iter().filter(|(_, v)| v.contains(at)).map(|(id, _)| *id).collect(),
        announced: skater.scoring.announced.clone(),
        markers: marker.as_ref().map_or((0, 0), |m| (m.sets, m.uses)),
        right_y: input.map_or(0., |i| i.0.actions().values()[4]),
    };
    probe.push(Tick { frame, extra });
}

/// The HUD group while it is up (make_hud L21-30 to complete L120): the ObjectiveHUD, OwnedItHUD and the central messages
/// with the online modes' movies (skate3_modes' HudDriver, as Follow the Leader draws them) and the
/// TutorialInstructionHUD callouts on the career layer; closed with the group or the lesson. SI4: the ObjectiveHUD lists
/// SetupObjectiveHUDData's group (make_objectives L15) by the row's rule (0x82c6d5e8; for 60 updates after a change the lessons' masks keep only the
/// finished objectives) with the objectives' texts (0x82664cc8).
fn hud(world: &mut World) {
    let ready = world.contains_resource::<Config>() && world.contains_resource::<Screens>() && world.contains_resource::<crate::match_core::Match>();
    if !ready {
        return;
    }
    let now = world.resource::<Time>().elapsed_secs_f64();
    let goofy = world.get_resource::<SkaterRuntime>().is_some_and(|s| s.animation.goofy());
    let root = world.resource::<Config>().asset_root.clone();
    world.resource_scope(|world, mut run: Mut<LessonRun>| {
        let LessonRun { play, callout, drawn, .. } = &mut *run;
        match play.as_mut().filter(|p| p.hud_up) {
            Some(play) => {
                let view = View { names: &play.names, me: ME, online: false, title: play.title.clone(), label: LABEL };
                let mut hud = play.rt.hud.clone();
                hud.objective_list = Some(play.group.as_ref().map_or_else(Vec::new, |g| play.objectives.lines(g)));
                hud.skatepark_tutorial = play.objectives.skatepark_tutorial;
                play.hud.drive(world, &play.data, &hud, &view, None, now);
                callout.sync(world.get_resource_mut::<Screens>().as_deref_mut(), &play.wanted, goofy, Some(&root));
                *drawn = true;
            }
            None if std::mem::take(drawn) => {
                HudDriver::close(world);
                callout.close(world.get_resource_mut::<Screens>().as_deref_mut());
            }
            None => {}
        }
    });
}

#[allow(clippy::needless_pass_by_value)]
fn on_career(career: Res<Career>) -> bool {
    career.state.is_some()
}

/// SI10: the career is on, or its state went (Start a New Career) under a lesson that still holds something: `run` ends
/// it as any career stop and `hud` takes its movies down.
#[allow(clippy::needless_pass_by_value)]
fn on_career_or_held(career: Res<Career>, run: Res<LessonRun>) -> bool {
    career.state.is_some() || run.play.is_some() || run.pending.is_some() || run.held || run.ends.is_open() || run.drawn || run.indicated
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<LessonRun>()
        .init_resource::<super::indicators::Drawn>()
        .init_resource::<Voice>()
        .add_systems(FixedUpdate, probe.after(crate::app::SimulationSet::Physics).run_if(on_career))
        .add_systems(Update, (run, hud).chain().after(crate::app::FrameSet::Physics).before(crate::apt_screen::render).run_if(on_career_or_held));
}

#[cfg(test)]
mod tests {
    use super::super::core::CareerState;
    use super::super::data::{Indicator, Row};
    use super::*;
    use bevy::ecs::message::Messages;
    use serde_json::json;
    use std::sync::Arc;

    /// A mode-1 objective evaluated each tick (trigger byte 12).
    fn objective(key: &str, obj: Json, hints: Vec<Json>) -> Json {
        let mut triggers = vec![0; 20];
        triggers[12] = 1;
        let hints: Vec<Json> = hints.into_iter().map(|t| json!({"src": 0, "tree": t})).collect();
        json!({"key": key, "activation": 1, "triggers": triggers, "fail_first": false, "master": false,
               "requires_highlight": false, "obj": {"src": 0, "tree": obj}, "points_valid": null, "failures": [],
               "hints": hints})
    }
    /// The export's shape: each objective record its own group.
    fn groups(objectives: Vec<Json>) -> Json {
        let each: Vec<Json> = objectives.into_iter().map(|o| json!({"PointRequirement": null, "objectives": [o]})).collect();
        json!({"Objectives": each})
    }
    fn points() -> Json {
        json!({"key": "global_points_objective", "activation": 0, "triggers": [], "fail_first": false, "master": false, "requires_highlight": false})
    }
    fn ret(e: Json) -> Json {
        json!([["return", [e]]])
    }
    fn native(name: &str) -> Json {
        json!(["native", name, []])
    }
    /// MakeObjectives, then ActivateChallengeStartObjectives.
    fn started(g: Json) -> Group {
        let points: ObjectiveDef = serde_json::from_value(points()).unwrap();
        let mut g = Group::new(ME, &lesson_group(&g).unwrap(), &points).unwrap();
        g.activate_start();
        g
    }
    fn run_ticks(g: &mut Group, n: usize) -> Vec<Vec<Out>> {
        let (mut sense, mut was) = (Sense::new(HashMap::new()), Was::default());
        (0..n).map(|_| feed(g, &mut sense, &mut was, Frame::default(), &Extra::default())).collect()
    }

    #[test]
    fn the_lessons_groups_make_one_group_with_their_hints() {
        let no = ret(json!(["bool", false]));
        let def = lesson_group(&groups(vec![objective("a", no.clone(), vec![]), objective("b", no, vec![ret(json!(["bool", true])); 2])])).unwrap();
        assert_eq!(def.objectives.len(), 2);
        assert_eq!(def.point_requirement, None);
        let b = def.objectives[1].as_ref().unwrap();
        assert_eq!((b.key.as_str(), b.hints.len(), b.failures.len()), ("b", 2, 0));
    }

    #[test]
    fn a_hint_shares_its_objectives_vars_and_changes_no_status() {
        let n = json!(["index", ["vars"], ["str", "n"]]);
        let obj = json!([["call", ["native", "InitVars", [["vars"], ["str", "n"], ["num", 0.0]]]], ["return", [["bin", ">=", n, ["num", 2.0]]]]]);
        let hint = json!([["set", [n], [["bin", "+", n, ["num", 1.0]]]], ["return", [["bool", true]]]]);
        let mut g = started(groups(vec![objective("o", obj, vec![hint])]));
        let outs = run_ticks(&mut g, 3);
        assert!(outs[0].is_empty() && outs[1].is_empty(), "the hint counts and posts nothing");
        assert_eq!(outs[2], [Out::Complete { index: 0, requires_highlight: false, points: false }, Out::AllComplete], "the objective read the hint's count");
        assert_eq!(g.status(0), crate::skate3_objectives::COMPLETE);
    }

    #[test]
    fn is_on_board_and_flow_status_answer_the_lessons_natives() {
        let status = json!(["bin", "==", ["native", "Flow.GetObjectiveStatus", [["num", 0.0]]], ["const", "Flow.eObjectiveStatus.Complete"]]);
        let mut g = started(groups(vec![objective("a", ret(native("ObjectiveLocomotion.IsOnBoard")), vec![]), objective("b", ret(status), vec![])]));
        let outs = run_ticks(&mut g, 2);
        assert_eq!(outs[0].last(), Some(&Out::AllComplete), "b reads a's status as it is");
        // Answered (not an error, whose default would complete it): the skater is on its board.
        let mut g = started(groups(vec![objective("c", ret(json!(["un", "not", native("ObjectiveLocomotion.IsOnBoard")])), vec![])]));
        assert!(run_ticks(&mut g, 3).iter().all(Vec::is_empty));
    }

    #[test]
    fn the_rows_own_indicators_are_the_ones_without_an_objective() {
        let ind = |objective: &str| Indicator {
            objective: objective.into(),
            kind: 0,
            locator: None,
            shape: String::new(),
            style: String::new(),
            spline: Vec::new(),
            flags: Vec::new(),
        };
        let mut d = CareerData::default();
        d.indicators.insert("tut_sksc_02".into(), vec![ind(""), ind(""), ind("tut_sksc_02_13")]);
        assert_eq!((own_indicators(&d, "tut_sksc_02"), own_indicators(&d, "tut_sksc_06")), (2, 0));
    }

    /// An objective group's EnableInputRestriction (51), Pin (6), Wait (4), ClearInputRestrictions (52) and Unpin (7)
    /// reach the skater in order, through the presenter; a callout is logged.
    #[test]
    fn an_objective_groups_restriction_and_pin_reach_the_skater() {
        use crate::skate3_present::{Event as Ev, Group as Pres, Presenter};
        let ev = |kind: u32, a: &str| Ev::from_args(kind, &[a.to_owned()], 0);
        let (mut presenter, mut stage) = (Presenter::default(), LessonStage::default());
        let events = vec![ev(51, "2672"), ev(6, ""), ev(4, "1"), ev(52, ""), ev(7, ""), ev(20, "")];
        presenter.start(Pres { name: "tut_sksc_06_4/intro".into(), events });
        assert!(presenter.tick(0.0, &mut stage).is_empty());
        assert_eq!((stage.restrictions.clone(), stage.pinned), (vec![Some(2672)], Some(true)), "until the wait ends");
        assert_eq!(presenter.tick(1.0, &mut stage), ["tut_sksc_06_4/intro"]);
        assert_eq!((stage.restrictions, stage.pinned), (vec![Some(2672), None], Some(false)));
        // B3b-2: the callout is asked for the career layer, no longer logged.
        assert_eq!(stage.callout, Some(Some((String::new(), String::new()))), "{:?}", stage.log);
    }

    #[test]
    fn the_start_is_the_locators_first_slot() {
        let matrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [1., 2., 3., 1.]];
        let slot = vec![vec![0., 0., -1., 0.], vec![0., 1., 0., 0.], vec![1., 0., 0., 0.], vec![4., 5., 6., 1.]];
        let l = Locator { map: String::new(), matrix, slots: vec![slot] };
        assert_eq!(start_of(&l), [[0., 0., -1., 0.], [0., 1., 0., 0.], [1., 0., 0., 0.], [4., 5., 6., 1.]]);
        assert_eq!(start_of(&Locator { slots: Vec::new(), ..l }), matrix);
    }

    /// Updates until `done`, keeping the career's results; the updates it took.
    fn until(app: &mut App, results: &mut Vec<ChallengeResult>, max: usize, done: impl Fn(&World, &[ChallengeResult]) -> bool) -> usize {
        for n in 0..max {
            if done(app.world(), results) {
                return n;
            }
            app.update();
            results.extend(app.world_mut().resource_mut::<Messages<ChallengeResult>>().drain());
        }
        panic!("not reached in {max} updates");
    }

    /// C3 (review 11-07; end_options L259-269): at its end the lesson asks for dialog 33 "CHALLENGE COMPLETE!" (won: a
    /// lesson has no fail path, spec 12.1), which the career layer shows and the player answers (Continue / Retry).
    #[test]
    fn a_lesson_asks_for_dialog_33_at_its_end() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-dialog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let (objectives, points) = (groups(vec![objective("tut_x_0", ret(native("ObjectiveLocomotion.IsOnBoard")), vec![])]), points());
        let row = json!({"groups": objectives, "points_objective": points, "flow": [0, 1], "presentation": {"Intro": [], "Restart": [], "Outro": []}});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), ..Row::default() });
        d.root = dir.clone();
        let mut play = begin(&d, "tut_x", 0., None).unwrap();
        assert_eq!(end_dialog(&play), None, "not before its end");
        (play.rt.dialog, play.rt.state) = (true, St::EndOptions);
        assert_eq!(end_dialog(&play), Some(super::super::film_run::Open::Dialog { won: true }));
    }

    /// Review 11-07 ("lesson Intro / Restart groups drop the input restriction + pin"; tutorials.lua intro_pres
    /// L231-249, restarted L192-212): tut_sksc_02's own groups, as the export writes them (rows/tut_sksc_02.json
    /// `presentation`), play through the presenter. The Intro's EnableInputRestriction 8191 reaches the skater before
    /// its NIS and its PinLocalPlayer only after it, and the graph leaves intro_pres only once the group has ended; the
    /// Restart moves the skater to its start locator before its NIS, and restricts and pins after it.
    #[test]
    fn a_lessons_intro_and_restart_groups_play_through_the_presenter() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-groups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        std::fs::create_dir_all(dir.join("scenes")).unwrap();
        // The scene's length, as the export's scenes/tutorial.json carries it.
        std::fs::write(dir.join("scenes/tutorial.json"), json!({"scenes": {"tut_sksc_02": {"duration": 20.0}}}).to_string()).unwrap();
        let ev = |kind: u32, a: &str| json!({"kind": kind, "args": [a, ""], "flags": 0});
        let start = "tut_sksc_02_startlocator_01";
        let presentation = json!({
            "Intro": [ev(51, "8191"), ev(5, "tut_sksc_02"), ev(6, ""), ev(49, "")],
            "Restart": [ev(21, ""), ev(8, start), ev(5, "tut_sksc_02"), ev(51, "8191"), ev(6, "")],
            "Outro": []
        });
        // An objective that never completes: the lesson stays running.
        let never = groups(vec![objective("tut_x_0", ret(json!(["bool", false])), vec![])]);
        let row = json!({"groups": never, "points_objective": points(), "flow": [0, 1], "presentation": presentation});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let at = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [5., 6., 7., 1.]];
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), start: Some(start.into()), ..Row::default() });
        d.locators.insert(start.into(), Locator { map: String::new(), matrix: at, slots: Vec::new() });
        d.root = dir.clone();
        let scenes = dir.join("scenes");
        let mut play = begin(&d, "tut_x", 0., None).unwrap();
        let mut cutscene = Cutscene::default();
        let mut now = 0.;
        let mut frames = |play: &mut Play, cutscene: &mut Cutscene, menu: Option<&mut LessonMenu>, n: usize| {
            let mut menu = menu;
            for _ in 0..n {
                now += 0.1;
                step(play, now, None, Some(&mut *cutscene), menu.take(), Vec::new());
            }
        };

        frames(&mut play, &mut cutscene, None, 3);
        assert_eq!(play.stage.restrictions, [Some(8191)], "the Intro's EnableInputRestriction 8191 reaches the skater before its scene");
        assert!(cutscene.active() && cutscene.plays_from(&scenes), "the Intro's NIS tut_sksc_02 plays");
        assert_eq!(play.stage.pinned, None, "the Pin waits for the scene");
        frames(&mut play, &mut cutscene, None, 5);
        assert_eq!((play.rt.state, play.stage.pinned), (St::IntroPres, None), "the graph waits for the group");
        cutscene.stop();
        frames(&mut play, &mut cutscene, None, 3);
        assert_eq!(play.stage.pinned, Some(true), "PinLocalPlayer after the scene");
        assert_ne!(play.rt.state, St::IntroPres, "presentationeventgroupfinished once the group has ended");

        // The Start menu's Restart Lesson (restartchallenge L146-148): the Restart group plays first.
        (play.stage.restrictions, play.stage.pinned, play.moving) = (Vec::new(), None, None);
        let mut menu = LessonMenu { request: Some(LessonRequest::Restart), ..LessonMenu::default() };
        frames(&mut play, &mut cutscene, Some(&mut menu), 3);
        assert_eq!(play.rt.state, St::Restarted);
        assert_eq!(play.moving, Some(at), "TeleportLocalPlayer to tut_sksc_02_startlocator_01, before the scene");
        assert!(cutscene.active() && cutscene.plays_from(&scenes), "the Restart's NIS plays");
        assert!(play.stage.restrictions.is_empty(), "its restriction comes after the scene");
        cutscene.stop();
        frames(&mut play, &mut cutscene, None, 3);
        assert_eq!((play.stage.restrictions.clone(), play.stage.pinned), (vec![Some(8191)], Some(true)));
        assert_ne!(play.rt.state, St::Restarted, "the lesson starts again once the group has ended");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// NIS-SKIP-STORY (TU3, TRACED 11-09): a lesson group's NIS is a presentation NIS event, played skippable (0x8257ACA0,
    /// r7 = 1): A's skip ([`Cutscene::skip`]) ends it as its end does (tut_sksc_02 is record kind 19: at once), and the
    /// group goes on to its PinLocalPlayer and its end.
    #[test]
    fn a_lessons_nis_is_skippable() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-skip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        std::fs::create_dir_all(dir.join("scenes")).unwrap();
        let scene = json!({"origin": [0, 0, 0], "tracks": [], "camera": "cam.json", "kind": 19, "duration": 10.0});
        std::fs::write(dir.join("scenes/tutorial.json"), json!({"scenes": {"tut_sksc_02": scene}}).to_string()).unwrap();
        std::fs::write(dir.join("scenes/cam.json"), r#"{"space":0,"samples":[[0,0,0,0,0,0,1,0,1,1],[10,0,0,0,0,0,1,0,1,1]]}"#).unwrap();
        let ev = |kind: u32, a: &str| json!({"kind": kind, "args": [a, ""], "flags": 0});
        let presentation = json!({"Intro": [ev(5, "tut_sksc_02"), ev(6, "")], "Restart": [], "Outro": []});
        let never = groups(vec![objective("tut_x_0", ret(json!(["bool", false])), vec![])]);
        let row = json!({"groups": never, "points_objective": points(), "flow": [0, 1], "presentation": presentation});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), ..Row::default() });
        d.root = dir.clone();
        let mut play = begin(&d, "tut_x", 0., None).unwrap();
        let mut cutscene = Cutscene::default();
        let mut now = 0.;
        let mut frames = |play: &mut Play, cutscene: &mut Cutscene, n: usize| {
            for _ in 0..n {
                now += 0.1;
                step(play, now, None, Some(&mut *cutscene), None, Vec::new());
            }
        };
        frames(&mut play, &mut cutscene, 3);
        assert!(cutscene.active(), "the Intro's NIS plays");
        cutscene.run_for_test(0.5);
        assert!(cutscene.skip(), "a presentation's NIS: skippable");
        frames(&mut play, &mut cutscene, 3);
        assert_eq!(play.stage.pinned, Some(true), "it ended: the group went on to its PinLocalPlayer");
        assert_ne!(play.rt.state, St::IntroPres, "and ended");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review 11-07 C3 (spec 12.3, 15.3): a group's ShowTutorialCalloutHUD (20) asks for the callout with its gesture,
    /// Speech (2) / SpeechNoWait (3) ask for the coach's lines (SkateCoach is character 31), a Speech holds the group
    /// until its line's speech-done, CentralMessage (23) asks for the message, HideTutorialCalloutHUD (21) hides it.
    #[test]
    fn a_lessons_groups_call_out_speak_and_show_central_messages() {
        use crate::skate3_present::{Event as Ev, Group as Pres, Presenter};
        let ev = |kind: u32, a: &str, b: &str| Ev::from_args(kind, &[a.to_owned(), b.to_owned()], 0);
        let (mut presenter, mut stage) = (Presenter::default(), LessonStage { over: crate::skate3_career::speech::SKATE_COACH, ..LessonStage::default() });
        let events = vec![ev(20, "ollie", "ID_HINT"), ev(3, "SkateCoach", "5050"), ev(2, "SkateCoach", "5051"), ev(23, "ID_CENTRAL", ""), ev(21, "", "")];
        presenter.start(Pres { name: "tut_sksc_02_15/complete".into(), events });
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.callout.take(), Some(Some(("ollie".to_owned(), "ID_HINT".to_owned()))), "the callout with its gesture");
        assert_eq!(stage.said, [(31, 5050), (31, 5051)], "both lines asked");
        presenter.tick(1.0, &mut stage);
        assert!(stage.central.is_empty(), "the Speech holds the group until its line ends");
        presenter.signal(Signal::SpeechDone(31, 5051));
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.central, ["ID_CENTRAL"]);
        assert_eq!(stage.callout, Some(None), "HideTutorialCalloutHUD");
    }

    /// Review 11-08 C3 (spec 12.3; stage1_traces 1.1, 5): a lesson group's SFX (65) asks its front-end sound (the speech
    /// handler's SFX entry 0x8257c350: the AttribSys hash of `a`, played as GlobalFEPlaySound plays it, the sound root
    /// 0x830CFDC4 vt+0x2c; `b` is not read), SetSimRate (47) asks a 1/N rate (the sim at N/60) until RestoreSimRate (48)
    /// stops it at once (the GSB's own countdown, physics/clock.rs, puts 60 back two ticks later), Show / HideTrickAnalyzer
    /// (37 / 38) turn the trick analyser on and off, Enable / Disable Set / Use SessionMarker (11-14) reach the marker's
    /// lists, and Show / HideMiniMap (15 / 16) the HUD's MiniMap component (its leftover arguments ignored).
    #[test]
    fn a_lessons_groups_reach_the_sound_sim_rate_analyser_marker_and_minimap() {
        use crate::skate3_present::{Event as Ev, Group as Pres, Presenter};
        let ev = |kind: u32, a: &str, b: &str| Ev::from_args(kind, &[a.to_owned(), b.to_owned()], 0);
        let (mut presenter, mut stage) = (Presenter::default(), LessonStage::default());
        let events = vec![
            ev(65, "skateschool_gate", "5021"),
            ev(47, "30", ""),
            ev(37, "", ""),
            ev(14, "", ""),
            ev(12, "", ""),
            ev(16, "Slappy", "5063"),
            ev(4, "1", ""),
            ev(48, "60", ""),
            ev(38, "", ""),
            ev(13, "", ""),
            ev(15, "", ""),
        ];
        presenter.start(Pres { name: "tut_sksc_06_4/intro".into(), events });
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.sounds, [skate_data::attrib_hash::hash("skateschool_gate")], "SFX's sound, by `a` alone");
        let step = stage.sim.flatten().expect("SetSimRate 30");
        assert_eq!((1. / step + 0.5).trunc(), 30., "a 1/30 rate: half speed");
        assert_eq!((stage.analyzer, stage.minimap), (Some(true), Some(false)));
        assert_eq!(stage.markers, [(false, false), (true, false)], "DisableUse, then DisableSet");
        presenter.tick(1.0, &mut stage);
        assert_eq!(stage.sim, Some(None), "RestoreSimRate stops it at once");
        assert_eq!((stage.analyzer, stage.minimap), (Some(false), Some(true)));
        assert_eq!(stage.markers, [(false, false), (true, false), (false, true)], "then EnableUse");
    }

    /// SI7: Activate / DeactivateMinimalScoringHUD (49 / 50: tut_sksc_01-03 / 06's Intro, the lessons' last objective's
    /// complete group) reach the stage, the last one standing.
    #[test]
    fn the_minimal_scoring_hud_events_reach_the_stage() {
        use crate::skate3_present::{Event as Ev, Group as Pres, Presenter};
        let ev = |kind: u32| Ev::from_args(kind, &[String::new(), String::new()], 0);
        let (mut presenter, mut stage) = (Presenter::default(), LessonStage::default());
        presenter.start(Pres { name: "tut_sksc_02/Intro".into(), events: vec![ev(49)] });
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.scoring, Some(true), "the Intro's ActivateMinimalScoringHUD");
        presenter.start(Pres { name: "tut_sksc_02_14/complete".into(), events: vec![ev(15), ev(50)] });
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.scoring, Some(false), "the last complete group's DeactivateMinimalScoringHUD");
    }

    /// SI6 (Replay, 19): the group's replay plays its last `seconds` under the scene (skate3_career::highlight_reel, the
    /// career export's highlights/) and the group waits for its end (Signal::ReplayEnded), as retail's group waits for its
    /// replay (TU3 0x8257AD54, done at 0x8257AE30): tut_sksc_02's 02_12_0 (SpeechNoWait 5695, Wait 0.25, Replay(3),
    /// SpeechNoWait 5470).
    #[test]
    fn a_lessons_replay_plays_and_holds_its_group_until_it_ends() {
        use crate::skate3_present::{Event as Ev, Group as Pres, Presenter};
        let ev = |kind: u32, a: &str, b: &str| Ev::from_args(kind, &[a.to_owned(), b.to_owned()], 0);
        let (mut presenter, mut stage) = (Presenter::default(), LessonStage::default());
        let events = vec![ev(19, "3", "highlight_generic_front"), ev(3, "SkateCoach", "5470")];
        presenter.start(Pres { name: "tut_sksc_02/hint".into(), events });
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.replay.take(), Some((3., "highlight_generic_front".to_owned())), "the replay asked");
        presenter.tick(10., &mut stage);
        assert!(stage.said.is_empty(), "the line waits for the replay's end, however long it runs");
        presenter.signal(Signal::ReplayEnded);
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.said.len(), 1, "then it plays");
    }

    /// SI6-R19 (TU3, TRACED): the presentation's Replay branch (0x8257AD54) reads its seconds with atoi (0x82f4dec0 =
    /// strtol(s, 0, 10): the leading digits) and plays from the newest record's time (0x82dbc7d8) less seconds * 60 ticks
    /// to it: "2.5" is 2 seconds.
    #[test]
    fn a_replays_seconds_are_retails_atoi() {
        use crate::skate3_present::{Event as Ev, Group as Pres, Presenter};
        let (mut presenter, mut stage) = (Presenter::default(), LessonStage::default());
        let events = vec![Ev::from_args(19, &["2.5".to_owned(), "highlight_generic_front".to_owned()], 0)];
        presenter.start(Pres { name: "tut_sksc_02/hint".into(), events });
        presenter.tick(0.0, &mut stage);
        assert_eq!(stage.replay.take(), Some((2., "highlight_generic_front".to_owned())));
    }

    /// Review 11-07 C3 (make_hud L21-30, complete L118-135): the lesson's HUD group (ObjectiveHUD,
    /// TutorialInstructionHUD, OwnedItHUD) is up from make_hud until complete deletes it.
    #[test]
    fn the_hud_group_lives_from_make_hud_to_complete() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-hud-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let never = groups(vec![objective("tut_x_0", ret(json!(["bool", false])), vec![])]);
        let row = json!({"groups": never, "points_objective": points(), "flow": [0, 1], "presentation": {"Intro": [], "Restart": [], "Outro": []}});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), ..Row::default() });
        d.root = dir.clone();
        let mut play = begin(&d, "tut_x", 0., None).unwrap();
        step(&mut play, 0.1, None, None, None, Vec::new());
        assert!(play.hud_up, "HUD2.CreateGroup at make_hud");
        play.g.abandon(&mut play.rt);
        pump(&mut play, 0.2);
        assert!(!play.hud_up, "HUD2.DeleteGroup at complete");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// B3c (review 11-07 C3, spec 18.17): the lesson's VisualIndicators: its own items from challenge_running (L52-55),
    /// in its group (make_hud L29), and each objective's while it is Enabled / Active; none once complete has removed
    /// them (L123-127) and deleted the objectives (L132).
    #[test]
    fn a_lessons_indicators_follow_its_group_and_objectives() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-ind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let never = groups(vec![objective("tut_x_0", ret(json!(["bool", false])), vec![])]);
        let row = json!({"groups": never, "points_objective": points(), "flow": [0, 1], "presentation": {"Intro": [], "Restart": [], "Outro": []}});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let place = |x: f32| Locator { map: String::new(), matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [x, 0., 0., 1.]], slots: Vec::new() };
        let item = |objective: &str, locator: &str, shape: &str| Indicator {
            objective: objective.into(),
            kind: 0,
            locator: Some(locator.into()),
            shape: shape.into(),
            style: "default".into(),
            spline: Vec::new(),
            flags: Vec::new(),
        };
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), ..Row::default() });
        d.indicators.insert("tut_x".into(), vec![item("", "vi_1", "left_chevron"), item("tut_x_0", "vi_2", "arrow")]);
        d.locators.insert("vi_1".into(), place(1.));
        d.locators.insert("vi_2".into(), place(2.));
        d.root = dir.clone();
        let mut play = begin(&d, "tut_x", 0., None).unwrap();
        let shown = |play: &Play| -> Vec<(String, f32)> {
            let mut v: Vec<(String, f32)> = play.indicators.drawn(&d.locators).markers.into_iter().map(|(look, m)| (look, m[3][0])).collect();
            v.sort_by(|a, b| a.1.total_cmp(&b.1));
            v
        };
        let mut now = 0.;
        while !(play.rt.state == St::ChallengeRunning && play.group.as_ref().is_some_and(|g| g.enabled)) {
            assert!(now < 30., "never running");
            now += 0.1;
            step(&mut play, now, None, None, None, Vec::new());
        }
        assert_eq!(shown(&play), [("career:left_chevron:default".to_owned(), 1.), ("career:arrow:default".to_owned(), 2.)]);
        play.g.abandon(&mut play.rt);
        pump(&mut play, now + 0.1);
        step(&mut play, now + 0.2, None, None, None, Vec::new());
        assert!(shown(&play).is_empty(), "complete removes them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// SI10 (B5 narrow check): Extras > Start a New Career mid-lesson (retail_ui drops the career's state) ends the lesson
    /// as the career stopping does: no result, and what its groups held lets go (the trick analyser, the session marker's
    /// 'lesson' locks, the Start menu's entries).
    #[test]
    fn a_new_career_mid_lesson_lets_go_of_the_analyser_and_the_marker() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-newcareer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let (objectives, points) = (groups(vec![objective("tut_x_0", ret(native("ObjectiveLocomotion.IsOnBoard")), vec![])]), points());
        let row = json!({"groups": objectives, "points_objective": points, "flow": [0, 1], "presentation": {"Intro": [], "Restart": [], "Outro": []}});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), ..Row::default() });
        d.root = dir.clone();
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(Arc::new(d)));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)))
            .insert_resource(career)
            .init_resource::<LessonMenu>()
            .init_resource::<crate::hud_meters::OnScreenHelp>()
            .init_resource::<SessionMarker>()
            .add_message::<StartRow>()
            .add_message::<ChallengeResult>()
            .add_message::<ModeExit>()
            .add_message::<crate::skate_audio::FrontEndSoundRequest>();
        build(&mut app);
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "tut_x".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| w.resource::<LessonRun>().play.as_ref().is_some_and(|p| p.rt.state == St::ChallengeRunning));
        // What a lesson's ShowTrickAnalyzer and DisableSet / DisableUseSessionMarker groups leave on (review 11-08 C3).
        {
            let mut run = app.world_mut().resource_mut::<LessonRun>();
            let play = run.play.as_mut().unwrap();
            play.stage.analyzer = Some(true);
            play.stage.markers.extend([(true, false), (false, false)]);
        }
        app.update();
        assert!(app.world().resource::<crate::hud_meters::OnScreenHelp>().lesson, "the analyser is up");
        assert_eq!(app.world().resource::<SessionMarker>().disabled_by(MARKER_BY), (true, true), "the marker is locked");
        // Extras > Start a New Career's Yes (retail_ui): the career's state goes.
        app.world_mut().resource_mut::<Career>().state = None;
        for _ in 0..2 {
            app.update();
        }
        results.extend(app.world_mut().resource_mut::<Messages<ChallengeResult>>().drain());
        assert!(results.is_empty(), "no result");
        let run = app.world().resource::<LessonRun>();
        assert!(run.play.is_none() && !run.held && !run.running(), "the lesson ended");
        assert!(!app.world().resource::<crate::hud_meters::OnScreenHelp>().lesson, "the analyser goes");
        assert_eq!(app.world().resource::<SessionMarker>().disabled_by(MARKER_BY), (false, false), "the marker is free");
        assert!(!app.world().resource::<LessonMenu>().active, "the Start menu's entries go");
    }

    #[test]
    fn a_lesson_runs_to_owned_it_then_abandons_from_the_start_menu() {
        let dir = std::env::temp_dir().join(format!("s3career-lesson-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        let (objectives, points) = (groups(vec![objective("tut_x_0", ret(native("ObjectiveLocomotion.IsOnBoard")), vec![])]), points());
        let row = json!({"groups": objectives, "points_objective": points, "flow": [0, 1], "presentation": {"Intro": [], "Restart": [], "Outro": []}});
        std::fs::write(dir.join("rows/tut_x.json"), row.to_string()).unwrap();
        let mut d = CareerData::default();
        d.rows.insert("tut_x".into(), Row { key: 7, graph: "tutorials".into(), ..Row::default() });
        d.root = dir.clone();
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(Arc::new(d)));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)))
            .insert_resource(career)
            .init_resource::<LessonMenu>()
            .add_message::<StartRow>()
            .add_message::<ChallengeResult>()
            .add_message::<ModeExit>()
            .add_message::<crate::skate_audio::FrontEndSoundRequest>();
        build(&mut app);
        let mut results = Vec::new();
        let running = |w: &World| w.resource::<LessonRun>().play.as_ref().is_some_and(|p| p.rt.state == St::ChallengeRunning && p.group.as_ref().is_some_and(|g| g.enabled));

        app.world_mut().write_message(StartRow { row: "tut_x".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| running(w));
        assert!(app.world().resource::<LessonMenu>().active, "the Start menu lists Restart / Abandon Lesson");
        // One tick on the board completes the objective: OwnedIt 3.5 s, then dialog 33's Continue.
        app.world_mut().resource_mut::<LessonRun>().probe.push(Tick::default());
        let took = until(&mut app, &mut results, 200, |_, r| !r.is_empty());
        assert!(took >= 34, "OwnedIt shows 3.5 s first ({took} updates)");
        assert_eq!(results, [ChallengeResult { row: "tut_x".into(), outcome: Outcome::Owned, score: 0 }]);
        assert!(app.world().resource::<LessonRun>().play.is_none());
        assert!(!app.world().resource::<LessonMenu>().active);

        results.clear();
        app.world_mut().write_message(StartRow { row: "tut_x".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| running(w));
        app.world_mut().resource_mut::<LessonMenu>().request = Some(LessonRequest::Abandon);
        until(&mut app, &mut results, 10, |_, r| !r.is_empty());
        assert_eq!(results, [ChallengeResult { row: "tut_x".into(), outcome: Outcome::Abandoned, score: 0 }]);
        assert!(!app.world().resource::<LessonRun>().running());
    }
}
