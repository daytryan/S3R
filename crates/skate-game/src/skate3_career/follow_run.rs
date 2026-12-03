//! Follow the Leader in the career (stage 1 Tasks 31-32 glue, spec 13.2): ftl_univ_02 "PCU Tour" and ftl_univ_03
//! "Shingo's Turn" run skate3_follow's [`FollowLeader`] (objectives_shared in single player) on the skater, driven as
//! lesson_run drives a lesson (no match_core: the glue moves the skater itself). The leader, Giovanni Reda, is a rider
//! (physics/riders.rs, the export's `cast/giovanni_reda.glb` drawn through skate2_cast's Cast) spawned at the
//! StartLocation's second slot and sent along the row's paths (skate3_paths, skate2_rider's [`Driver::skate3`]) when
//! the countdown ends. Each physics tick feeds the objective (`Leader.GetDistanceToNearestAISkater`, 3D; the player
//! in FTLEndVolume), the leader's entry into FTLEndVolume (triggerentercollision), the session marker's return
//! (usemarker) and a bail (wipeout). The HUD is the online modes' movies (skate3_modes' HudDriver) and the end dialogs
//! (33 won / 36 lost) are film_run's. Reda's lines play through the career's voice (speech.rs) and ftl_univ_02's hint
//! callout on the career layer (callout.rs). Not tested in play.
//!
//! HUD2's DistanceMeter is huddistance on the online layer ([`Meter`], [`meter_data`]); the objective's VisualIndicator
//! (ftl_univ_02 / 03's arrow_nonfade at `<row>_vi_01`) goes to the career's indicators (indicators.rs).
//! `Not retail (story mode stage 1)`: the follow indicator (Leader.AddFollowIndicator 0x82C6CC00 -> 0x82d4f470, the
//! group's follow list +0x1548, whose draw is not traced) is not drawn. The objective's race_final icon (presentation
//! event 66 AddIcon, 0x82f72e20 / table 0x830b7e78) is the Skate 3 minimap's (skate3_career::minimap, P16).
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use bevy::prelude::*;
use serde::Deserialize;
use serde_json::Value as Json;

use super::data::{CareerData, Locator};
use super::film_run::{Ends, Open, Pad, completion};
use super::glue::{Career, ChallengeResult, StartRow};
use super::mode::ModeExit;
use super::rules::Outcome;
use super::speech::{Speakers, Voice};
use crate::{
    apt_screen::Screens,
    challenge::{LessonMenu, LessonRequest},
    config::Config,
    customiser::Navigation,
    input::ControllerInput,
    map_transition::MapTransition,
    physics::{SkaterRuntime, riders::Riders},
    session_marker::SessionMarker,
    skate_audio::{FrontEndSoundRequest, StreamPcm},
    skate2_cast::Cast,
    skate2_rider::{Driver, Path as AiPath, Player},
    skate3_film::SoloInput,
    skate3_follow::{END_VOLUME, FollowLeader, OWNED, Row as FtlRow, St},
    skate3_modes::{self, ChallengeFade, Graph, HudDriver, ModeData, Msg, Rt, View, Volume},
    skate3_tutorial::{Port, port_of},
    tip_loader::LoadingHold,
};

/// Online.GetLocalPlayerID: single player.
const ME: usize = 0;
/// The leader's rider and cast key: Reda's model (`reda_ftl` -> `giovanni_reda`, spec 13.2) under a key no other
/// binding's rider keep takes (Skate 2's `#ai`, Skate 1's `#s1ai`).
const LEADER: &str = "giovanni_reda#ftl";
/// The career export's folder under the asset root: the cast loads `<folder>/cast/giovanni_reda.glb` (skate2_cast).
const CAST_FOLDER: &str = "private/skate3-career";
/// A rider is posed in world space under an identity root (physics/riders.rs `Rider::pose`).
const IDENTITY: [[f32; 4]; 4] = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
/// The session marker lists' caller (SessionMarker.Disable/Enable*SessionMarker).
const MARKER_BY: &str = "ftl";
const LABEL: &str = "Follow the Leader";

/// rows/<row>.json: the row's trigger volumes by instance id, and its speakers.
#[derive(Deserialize)]
struct RowFile {
    #[serde(default)]
    trigger_volumes: BTreeMap<String, Option<NamedVolume>>,
    #[serde(default)]
    speech: Speakers,
}

#[derive(Deserialize)]
struct NamedVolume {
    name: String,
    min: [f32; 3],
    max: [f32; 3],
}

/// FTLEndVolume (`DIST_University|ftl_univ_02_spotvolume_01`): the row's trigger volume of that name.
fn end_volume(file: &RowFile, field: &str) -> Option<Volume> {
    let name = field.rsplit('|').next().unwrap_or(field);
    file.trigger_volumes.values().flatten().find(|v| v.name == name).map(|v| Volume { min: v.min, max: v.max })
}

/// RepositionAI's slot `i` of a career locator (TU3 0x82910eb0, online_map::locator_slot): its i-th child, else the
/// locator itself. The FTL start locators have two: the player's (0) and, at the locator, the leader's (1).
fn slot(l: &Locator, i: usize) -> [[f32; 4]; 4] {
    let mut at = l.matrix;
    if let Some(child) = l.slots.get(i).filter(|s| s.len() == 4 && s.iter().all(|r| r.len() == 4)) {
        for (row, values) in at.iter_mut().zip(child) {
            row.copy_from_slice(values);
        }
    }
    at
}

/// The HUD's strings: the language table every HUD movie carries (the objective line and the central message are
/// resolved before the movies get them, skate3_modes HudDriver).
pub(super) fn hud_strings(root: Option<&Path>) -> HashMap<String, String> {
    let Some(root) = root else { return HashMap::new() };
    let path = root.join(skate3_modes::HUD_DIR).join("hudcentral.json");
    match crate::apt_screen::kept_json(&path) {
        Ok(json) => json
            .get("language")
            .and_then(Json::as_object)
            .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
            .unwrap_or_default(),
        Err(e) => {
            warn!("Skate 3 Follow the Leader: no HUD strings ({e})");
            HashMap::new()
        }
    }
}

/// One physics tick as the row sees it.
#[derive(Clone, Copy, Debug, Default)]
struct Tick {
    /// Leader.GetDistanceToNearestAISkater (0x82c74eb8: 3D, -1 with no AI skater).
    distance: f32,
    /// The player inside FTLEndVolume.
    inside: bool,
    /// The leader inside FTLEndVolume.
    leader_in: bool,
    /// The session marker's returns so far.
    uses: u64,
    wiping: bool,
}

struct Play {
    id: String,
    g: FollowLeader,
    rt: Rt<St>,
    paths: Vec<AiPath>,
    start: Locator,
    end: Option<Volume>,
    on_board: bool,
    /// The last reposition carried out for the player and the leader.
    placed: [u32; 2],
    /// The player's move waiting for the skater to be free, and whether it sets the session marker.
    moving: Option<([[f32; 4]; 4], bool)>,
    /// The leader's spawns and StartPaths carried out (FollowLeader counts the graph's).
    spawned: u32,
    started: u32,
    /// For the fixed tick: where the leader goes (a spawn or RepositionAI), a StartPath, his driver.
    leader_to: Option<[[f32; 4]; 4]>,
    start_path: bool,
    driver: Option<Driver>,
    /// Last tick's: the leader in FTLEndVolume, the marker's returns, the player's bail.
    leader_in: bool,
    uses: Option<u64>,
    wiping: bool,
    data: ModeData,
    names: Vec<String>,
    title: String,
    hud: HudDriver,
    state: St,
    /// P13a: the objective HUD's list rule (rows/<row>.json `objective_hud`), and the objective's status as the last
    /// update left it with its HUD countdown (+0x4fc: 60 at a change, one less each update, 0x82c75d30).
    hud_rule: crate::skate3_modes::ObjectiveTexts,
    hud_seen: Option<u8>,
    hud_changed: u32,
    /// The row's HostCharacter / AudioCharacterOverride (rows/<row>.json `speech`).
    speakers: Speakers,
    /// The row's VisualIndicators (its objective's: ftl_univ_02 / 03 have no own items) and FTLMaxFollowDistance.
    indicators: super::indicators::RowIndicators,
    max: f64,
    /// Leader.AddFollowIndicator's follow line (1108d P5).
    trail: super::indicators::FollowTrail,
}

/// The Follow the Leader row the career started, if any.
#[derive(Resource, Default)]
pub(super) struct FollowRun {
    /// An FTL row accepted, waiting for its world load.
    pub(super) pending: Option<String>,
    play: Option<Play>,
    probe: Vec<Tick>,
    ends: Ends,
    /// The row pinned the skater, put the leader in the cast or listed the marker: all go when it ends.
    held: bool,
    /// The HUD movies are up (closed once the row has ended).
    drawn: bool,
    /// The hint callout the row wants (ftl_univ_02_0_3's ShowTutorialCalloutHUD), and the one on the career layer.
    wanted: super::callout::Wanted,
    callout: super::callout::Callout,
    /// HUD2's DistanceMeter on the online layer.
    meter: Meter,
    /// This run wrote the career's indicators (indicators.rs `publish`).
    indicated: bool,
    /// This run paused virtual time for the graph's Pause.PauseSimulation (1108d P11).
    sim_paused: bool,
}

/// The DistanceMeter's movie on the online layer (drawn with the HUD's timer and countdown).
const DISTANCE: &str = "4-s3m-distance";

/// HUD2's DistanceMeter (huddistance), what the movie is asked next.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MeterAct {
    Show,
    Refresh,
    Hide,
}

/// The DistanceMeter's component state.
#[derive(Default)]
struct Meter {
    shown: bool,
    frames: u32,
    failed: bool,
}

impl Meter {
    /// One frame with the meter shown (HUD2.Show(DistanceMeter)) or not: Show(true) / Show(false) are the movie's
    /// SetState 1 / 2 (huddistance's own SetState: hudintro / hudoutro; INFERRED: the component's show path is not
    /// traced, as Skate 2's driver does it); while shown the component's update (0x826648d0, vtable 0x8230622C +0x10)
    /// counts frames and refreshes it (vt+4, 0x826647e8) every 5th.
    fn step(&mut self, shown: bool) -> Option<MeterAct> {
        match (shown, self.shown) {
            (true, false) => {
                (self.shown, self.frames) = (true, 0);
                Some(MeterAct::Show)
            }
            (false, true) => {
                self.shown = false;
                Some(MeterAct::Hide)
            }
            (true, true) => {
                self.frames += 1;
                (self.frames % 5 == 0).then_some(MeterAct::Refresh)
            }
            (false, false) => None,
        }
    }
}

/// HUDComponents.DistanceMeter_GetData as the refresh (0x826647e8) fills it from SetupDistanceHUDData's maximum (+0x10)
/// and the follow distance (+0xc, FollowTheLeader's updates): the distance "%f" through ID_COMMON_DISTANCE_PRECISION_ONE
/// ("{0:distance.1}", 0x8290c9a0) and red (0) past 0.6 of the maximum (0x821EE79C), white (1) else or with a negative
/// maximum; the movie's UpdateTimerHUD sets the text and the colour. `imperial`: Settings > Units.
fn meter_data(data: &ModeData, max: f64, distance: f64, imperial: bool) -> Json {
    let (d, m) = (distance as f32, max as f32);
    let red = m >= 0. && d / m > 0.6;
    let text = data.fmt_units(&skate3_modes::Text { id: "ID_COMMON_DISTANCE_PRECISION_ONE".into(), params: vec![format!("{d:.6}")] }, Some(imperial));
    serde_json::json!([text, u8::from(!red)])
}

/// One of the meter's acts on its movie (huddistance, opened on first use from the online HUD's runtime folder); a
/// movie that fails is not asked again.
fn meter_act(world: &mut World, meter: &mut Meter, act: &MeterAct, data: &ModeData, max: f64, distance: f64) {
    if meter.failed {
        return;
    }
    let path = world.resource::<Config>().asset_root.join(skate3_modes::HUD_DIR).join("huddistance.json");
    let Some(mut screens) = world.get_resource_mut::<Screens>() else { return };
    let layer = screens.layer(crate::apt_screen::ONLINE);
    let result = (|| -> Result<(), String> {
        if !layer.open.contains_key(DISTANCE) {
            if *act == MeterAct::Hide {
                return Ok(());
            }
            layer.open.insert(DISTANCE.to_owned(), crate::apt_screen::Screen::load(&path, &[])?);
        }
        let screen = layer.get(DISTANCE).ok_or("no huddistance")?;
        let state = match act {
            MeterAct::Show => 1,
            MeterAct::Hide => 2,
            MeterAct::Refresh => {
                screen.answer("HUDComponents.DistanceMeter_GetData", meter_data(data, max, distance, crate::hud_runtime::imperial()));
                3
            }
        };
        screen.call("SetState", &[serde_json::json!(state)]).map(drop)
    })();
    if let Err(e) = result {
        warn!("Skate 3 Follow the Leader: huddistance: {e}; the DistanceMeter is not drawn");
        layer.close(DISTANCE);
        meter.failed = true;
    }
}

impl FollowRun {
    /// A row is starting or running (for the career's `Ready::challenge_running`).
    #[must_use]
    pub(super) fn running(&self) -> bool {
        self.play.is_some() || self.pending.is_some()
    }

    /// N8 (review 11-08): the row's Pause.DisablePauseMenuAndBackpack is in force (its countdown; glue's start_blocked).
    #[must_use]
    pub(super) fn pause_disabled(&self) -> bool {
        self.play.as_ref().is_some_and(|p| p.rt.pause_disabled)
    }

    /// P16: the running row and its `<row>_0` objective's status (None once its group is deleted), whose intro and complete
    /// groups' AddIcon / RemoveIcon the minimap plays (skate3_career::minimap: race_final at `<row>_vi_01`).
    #[must_use]
    pub(super) fn objective(&self) -> Option<(String, Option<u8>)> {
        self.play.as_ref().map(|p| (p.id.clone(), p.g.status()))
    }
}

/// The row's graph, paths and places (objectives_shared `initial` entered); its text in Settings > Units (`imperial`).
fn begin(d: &CareerData, id: &str, now: f64, stored: i64, asset_root: Option<&Path>, imperial: bool) -> Result<Play, String> {
    let row = d.row(id).ok_or("not in career.json")?;
    let ftl = FtlRow::stage1(id).ok_or("not a stage 1 Follow the Leader row")?;
    let start = row.start.as_deref().and_then(|s| d.locators.get(s)).cloned().ok_or_else(|| format!("StartLocation {:?} is not in the export", row.start))?;
    let paths = crate::skate3_paths::load(&d.root, id)?;
    let path = d.root.join("rows").join(format!("{id}.json"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let file: RowFile = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let end = end_volume(&file, ftl.end_volume);
    let max = ftl.max;
    if end.is_none() {
        warn!("Skate 3 Follow the Leader {id}: FTLEndVolume {} is not in the row's volumes; it cannot be won", ftl.end_volume);
    }
    let mut strings = hud_strings(asset_root);
    strings.extend(d.strings.iter().map(|(k, v)| (k.clone(), v.clone())));
    let data = ModeData { root: d.root.clone(), rows: BTreeMap::new(), strings, intros: HashMap::new() };
    let mut g = FollowLeader::new(ftl, ME, stored);
    let mut rt = g.runtime(now);
    // Objectives.ChangeObjectiveText's line: ID_CHALLENGE_FTL_FAILURE with FTLMaxFollowDistance, with its unit (B3c; the
    // career's own text, review 11-08 N1).
    rt.hud.objective_text = data.fmt_units(&g.objective_text(), Some(imperial));
    skate3_modes::start(&mut g, &mut rt);
    info!("Skate 3 Follow the Leader {id}: started ({} paths)", paths.len());
    Ok(Play {
        id: id.to_owned(),
        title: d.text(&row.title).to_owned(),
        g,
        rt,
        paths,
        start,
        end,
        on_board: !row.offboard,
        placed: [0; 2],
        moving: None,
        spawned: 0,
        started: 0,
        leader_to: None,
        start_path: false,
        driver: None,
        leader_in: false,
        uses: None,
        wiping: false,
        data,
        names: vec!["Player 1".into()],
        hud: HudDriver::default(),
        state: St::Initial,
        hud_rule: super::screens::row_objectives(d, id, imperial).map(|r| r.texts()).unwrap_or_default(),
        hud_seen: None,
        hud_changed: 0,
        speakers: file.speech,
        indicators: super::indicators::RowIndicators::new(d, id),
        max,
        trail: super::indicators::FollowTrail::default(),
    })
}

/// One physics tick into the graph: the session marker's return (usemarker 944-968), a bail (wipeout 503-527), the
/// leader's entry into FTLEndVolume (triggerentercollision 552-575), then the objective's evaluation.
fn feed(play: &mut Play, t: Tick, now: f64) {
    let leader = play.g.leader();
    if play.uses.is_some_and(|u| t.uses > u) {
        skate3_modes::dispatch(&mut play.g, &mut play.rt, Msg::UseMarker(ME));
    }
    play.uses = Some(t.uses);
    if t.wiping && !play.wiping {
        skate3_modes::dispatch(&mut play.g, &mut play.rt, Msg::Wipeout(ME));
    }
    play.wiping = t.wiping;
    if t.leader_in && !play.leader_in {
        skate3_modes::dispatch(&mut play.g, &mut play.rt, Msg::Trigger { player: leader, volume: END_VOLUME, inside: true });
    }
    play.leader_in = t.leader_in;
    play.g.tick(&mut play.rt, t.distance, t.inside);
    // The per-frame update's HUD countdown (0x82c75d30): a status changed since the last update is 60 counted down once.
    let status = play.g.status();
    play.hud_changed = if status != play.hud_seen { crate::skate3_objectives::CHANGED_FOR - 1 } else { play.hud_changed.saturating_sub(1) };
    play.hud_seen = status;
    skate3_modes::advance(&mut play.g, &mut play.rt, now);
}

/// The graph's leader and player moves for the systems that carry them out.
fn orders(play: &mut Play) {
    let leader = play.g.leader();
    // AI.SpawnAIAtLocation(leader, StartLocation): at the locator's leader slot. INFERRED: the native (0x8284a248)
    // reads no slot (its resolver is not traced, ai_runtime O3); the slot RepositionAI gives him on a restart (293-296).
    if play.g.spawns > play.spawned {
        play.spawned = play.g.spawns;
        (play.leader_to, play.driver, play.start_path) = (Some(slot(&play.start, leader)), None, false);
    }
    if play.g.starts > play.started {
        play.started = play.g.starts;
        play.start_path = true;
    }
    // AI.RepositionAI(leader, StartLocation, slot) on a restart: at once, his path picked again at StartPath.
    if let Some((seq, place)) = play.rt.landed(leader)
        && play.placed[1] != seq
    {
        play.placed[1] = seq;
        (play.leader_to, play.driver) = (Some(slot(&play.start, place.slot)), None);
    }
    // AI.RepositionAI(player, StartLocation, ...): at the fade's black, on foot for SpawnOffboard; the forced
    // cMsgSetSessionMarker of its 4th argument puts the marker there.
    if let Some((seq, place)) = play.rt.landed(ME)
        && play.placed[0] != seq
    {
        play.placed[0] = seq;
        play.moving = Some((slot(&play.start, place.slot), play.rt.marked == Some(seq)));
    }
}

/// The row is over: the leader (his rider and cast member), the screens, the cover, the fade, the pin, the marker lists
/// and the Start menu's entries go.
#[allow(clippy::too_many_arguments)]
fn close(
    run: &mut FollowRun,
    screens: Option<&mut Screens>,
    hold: Option<&mut LoadingHold>,
    fade: Option<&mut ChallengeFade>,
    menu: Option<&mut LessonMenu>,
    pad: Option<&mut ControllerInput>,
    marker: Option<&mut SessionMarker>,
    cast: Option<&mut Cast>,
    riders: Option<&mut Riders>,
) {
    if let Some(play) = run.play.take() {
        info!("Skate 3 Follow the Leader {}: ended", play.id);
    }
    run.wanted = None;
    // AI.UnspawnAI (complete 1286-1328): the leader's rider goes.
    if let Some(r) = riders {
        r.remove(LEADER);
    }
    run.probe.clear();
    run.ends.close(screens);
    if let Some(h) = hold {
        h.0 = false;
    }
    if let Some(f) = fade {
        f.0 = 0.;
    }
    if let Some(m) = menu {
        (m.active, m.request) = (false, None);
    }
    if std::mem::take(&mut run.held) {
        if let Some(p) = pad {
            p.career = false;
        }
        if let Some(m) = marker {
            m.disable_set(MARKER_BY, false);
            m.disable_use(MARKER_BY, false);
        }
        if let Some(c) = cast {
            c.wanted.remove(LEADER);
            c.riding.remove(LEADER);
            if c.folder == CAST_FOLDER {
                c.folder = "";
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value, clippy::type_complexity)]
fn run(
    mut follow: ResMut<FollowRun>,
    career: Res<Career>,
    time: Res<Time>,
    transition: Option<Res<MapTransition>>,
    mut skater: Option<ResMut<SkaterRuntime>>,
    (mut hold, mut fade, mut menu): (Option<ResMut<LoadingHold>>, Option<ResMut<ChallengeFade>>, Option<ResMut<LessonMenu>>),
    (mut starts, mut exits, mut results): (MessageReader<StartRow>, MessageReader<ModeExit>, MessageWriter<ChallengeResult>),
    (mut pad, mut marker, mut cast, mut riders): (Option<ResMut<ControllerInput>>, Option<ResMut<SessionMarker>>, Option<ResMut<Cast>>, Option<ResMut<Riders>>),
    (keys, nav, mut screens, mut sounds, config): (
        Option<Res<ButtonInput<KeyCode>>>,
        Option<Res<Navigation>>,
        Option<ResMut<Screens>>,
        MessageWriter<FrontEndSoundRequest>,
        Option<Res<Config>>,
    ),
    (mut commands, mut pcm, mut voice, graphics): (Commands, Option<ResMut<Assets<StreamPcm>>>, ResMut<Voice>, Option<Res<crate::graphics_menu::Menu>>),
    mut indicators: Option<ResMut<super::indicators::Drawn>>,
    (real, mut virt): (Res<Time<Real>>, ResMut<Time<Virtual>>),
) {
    let now = time.elapsed_secs_f64();
    let run = &mut *follow;
    let data = career.state.as_ref().map(|s| s.data.clone());
    let root = config.as_ref().map(|c| c.asset_root.clone());
    macro_rules! close {
        () => {
            close(
                run,
                screens.as_deref_mut(),
                hold.as_deref_mut(),
                fade.as_deref_mut(),
                menu.as_deref_mut(),
                pad.as_deref_mut(),
                marker.as_deref_mut(),
                cast.as_deref_mut(),
                riders.as_deref_mut(),
            )
        };
    }
    // The career stopped (Free Play, online, another game's map; SI10: Start a New Career dropping its state): the row
    // ends with no result, as a lesson does.
    if super::glue::stopped(&career, &mut exits) {
        run.pending = None;
        if run.play.is_some() {
            info!("Skate 3 Follow the Leader: the career stopped; the row ends without a result");
            close!();
        }
    }
    for s in starts.read() {
        // Another row started: the career has moved on; the row running is abandoned ([global] abandonchallenge).
        if let Some(play) = run.play.as_mut()
            && play.g.result.is_none()
        {
            info!("Skate 3 Follow the Leader {}: {} started; abandoned", play.id, s.row);
            play.g.abandon(&mut play.rt);
        }
        let follow_row = data.as_ref().and_then(|d| d.row(&s.row)).is_some_and(|r| port_of(r) == Some(Port::Follow));
        run.pending = follow_row.then(|| s.row.clone());
    }

    if let Some(play) = run.play.as_mut() {
        // The Start menu's Restart / Abandon: [global] restartchallenge (1270-1277) / abandonchallenge (1280-1284).
        match menu.as_deref_mut().and_then(|m| m.request.take()) {
            Some(LessonRequest::Restart) => skate3_modes::dispatch(&mut play.g, &mut play.rt, Msg::Restart),
            Some(LessonRequest::Abandon) => play.g.abandon(&mut play.rt),
            None => {}
        }
        skate3_modes::advance(&mut play.g, &mut play.rt, now);
        for t in std::mem::take(&mut run.probe) {
            if play.g.result.is_none() {
                feed(play, t, now);
            }
        }

        // end_options' OpenContinueRetryDialog (1144-1201): 33 when won, 36 when lost; its hudcontinue / hudretry.
        let want = (play.rt.dialog && play.rt.state == St::EndOptions).then_some(Open::Dialog { won: play.g.won });
        let pressed = match (keys.as_deref(), nav.as_deref()) {
            (Some(k), Some(n)) => Pad::read(k, n),
            _ => Pad::default(),
        };
        // On real time: the dialog runs while Pause.PauseSimulation holds the world.
        for answer in run.ends.step(want, &play.title, pressed, real.delta_secs(), screens.as_deref_mut(), &mut sounds, root.as_deref()) {
            let msg = match answer {
                SoloInput::Continue => Msg::HudContinue,
                SoloInput::Retry => Msg::HudRetry,
                SoloInput::Restart => Msg::Restart,
                SoloInput::Abandon => {
                    play.g.abandon(&mut play.rt);
                    continue;
                }
            };
            skate3_modes::dispatch(&mut play.g, &mut play.rt, msg);
            skate3_modes::advance(&mut play.g, &mut play.rt, now);
        }

        orders(play);
        if let Some(skater) = skater.as_deref_mut()
            && let Some((at, marks)) = play.moving
            && !crate::match_core::teleport_blocked(skater)
        {
            play.moving = None;
            match skater.travel_to_as(at, play.on_board) {
                Ok(()) => skater.mark_after_travel |= marks,
                Err(e) => warn!("Skate 3 Follow the Leader {}: teleport: {e}", play.id),
            }
        }

        // AI.PinAI on the player, the loading screen and RepositionAI's fade, the session marker lists.
        run.held = true;
        let pinned = play.rt.pinned.get(ME).copied().unwrap_or(false);
        if let Some(p) = pad.as_deref_mut().filter(|p| p.career != pinned) {
            p.career = pinned;
        }
        if let Some(h) = hold.as_deref_mut() {
            h.0 = play.rt.covered;
        }
        if let Some(f) = fade.as_deref_mut() {
            let alpha = play.rt.fade_alpha(now) as f32;
            if f.0 != alpha {
                f.0 = alpha;
            }
        }
        if let Some(m) = marker.as_deref_mut() {
            m.disable_set(MARKER_BY, play.rt.marker_set_disabled);
            m.disable_use(MARKER_BY, play.rt.marker_use_disabled);
        }
        // Reda drawn as his rider: in the cast once his rider exists (a member with no rider would stand at the origin).
        if let Some(c) = cast.as_deref_mut() {
            if riders.as_ref().is_some_and(|r| r.get(LEADER).is_some()) {
                c.folder = CAST_FOLDER;
                c.riding.insert(LEADER.to_owned());
                if c.wanted.get(LEADER) != Some(&IDENTITY) {
                    c.wanted.insert(LEADER.to_owned(), IDENTITY);
                }
            } else if c.wanted.remove(LEADER).is_some() {
                c.riding.remove(LEADER);
            }
        }
        if play.rt.state != play.state {
            play.state = play.rt.state;
            info!("Skate 3 Follow the Leader {}: {}", play.id, <FollowLeader as Graph>::name(play.state));
        }
        // Reda's lines (ChallengeSpeech, rows/<row>.json speech.calls) on the career's voice and the Dialog volume. No
        // group here waits on a line, so the ended ones are only taken (they free the scripted path).
        voice.ended(now);
        let dialog = crate::music::one_shot(graphics.as_deref(), crate::music::DIALOG);
        for (who, line) in play.g.speech.drain(..) {
            let line = (super::speech::speaker(who, play.speakers.over()), u32::try_from(line).unwrap_or_default());
            match pcm.as_deref_mut() {
                Some(pcm) => {
                    voice.say(&play.data.root, line, play.speakers.host(), now, &mut commands, pcm, dialog);
                }
                None => info!("Skate 3 Follow the Leader {}: speech {line:?} (no audio)", play.id),
            }
        }
        // ftl_univ_02_0_3's ShowTutorialCalloutHUD (its text alone) until its Wait(10) / Hide.
        run.wanted = play.g.callout.map(|(text, _)| (String::new(), text.to_owned()));
        // The objective's VisualIndicators by its status (SetStatus 0x82c73fc8), none once DeleteObjectiveGroup has run.
        let statuses: Vec<(String, u8)> = play.g.status().map(|s| (format!("{}_0", play.id), s)).into_iter().collect();
        play.indicators.objectives(&play.id, &statuses);
    }

    // CompleteChallenge (complete, 1286-1328): the career's ChallengeResult. Follow has no score.
    if let Some((id, result)) = run.play.as_ref().and_then(|p| Some((p.id.clone(), p.g.result?))) {
        let outcome = if result == OWNED { Outcome::Owned } else { Outcome::Abandoned };
        results.write(ChallengeResult { row: id, outcome, score: 0 });
        close!();
    }

    // The accepted row starts once any world load it needed is in (spec 12.6).
    if run.play.is_none()
        && let Some(id) = run.pending.clone()
        && !transition.as_ref().is_some_and(|t| t.busy())
    {
        run.pending = None;
        let stored = career.state.as_ref().map_or(0, |s| completion(s.rules.level(&id)));
        match data.as_deref().ok_or_else(|| "the career is off".to_owned()).and_then(|d| begin(d, &id, now, stored, root.as_deref(), crate::hud_runtime::imperial())) {
            Ok(play) => {
                if let Some(m) = menu.as_deref_mut() {
                    (m.active, m.request) = (true, None);
                }
                run.probe.clear();
                run.play = Some(play);
            }
            Err(e) => {
                warn!("Skate 3 Follow the Leader {id}: {e}; it ends Abandoned");
                results.write(ChallengeResult { row: id, outcome: Outcome::Abandoned, score: 0 });
            }
        }
    }
    // The row's VisualIndicators for skate2_arrows (glue::draw_markers), with the follow line (1108d P5): sampled from
    // the leader's board while Leader.AddFollowIndicator holds (FollowLeader::indicator), on the frame's time as the
    // render thread does (0x827AEC80).
    if let Some(play) = run.play.as_mut() {
        let bone = riders.as_deref().and_then(|r| r.get(LEADER)).filter(|r| r.posed()).and_then(|r| r.bone_world(super::indicators::TRAIL_BONE));
        play.trail.frame(time.delta_secs(), play.g.indicator, bone);
    }
    let drawn = run.play.as_mut().zip(data.as_ref()).map(|(p, d)| {
        let mut drawn = p.indicators.drawn(&d.locators);
        drawn.ribbons.extend(p.trail.ribbon());
        drawn
    });
    super::indicators::publish(indicators.as_deref_mut(), &mut run.indicated, drawn);
    // Pause.PauseSimulation (killed_it L1077) holds the world, the player, the leader and the graph's timers, until
    // hudcontinue / hudretry (L1216 / L1206) or the run's end: virtual time stops. graphics_menu unpauses it each frame
    // its menu is closed, so it is held here every frame, as skate2_challenge holds its own.
    let sim = run.play.as_ref().is_some_and(|p| p.rt.sim_paused);
    if sim {
        virt.pause();
    } else if run.sim_paused {
        virt.unpause();
    }
    run.sim_paused = sim;
}

/// The fixed tick, after the player's and before the riders': the leader's spawn and moves, his StartPath (the path
/// picked where he stands, once his teleport has landed) and his driver's signals (none while pinned), then this
/// tick's [`Tick`].
#[allow(clippy::needless_pass_by_value)]
fn drive(
    mut follow: ResMut<FollowRun>,
    riders: Option<ResMut<Riders>>,
    skater: Option<Res<SkaterRuntime>>,
    marker: Option<Res<SessionMarker>>,
    (physics, traffic): (Option<Res<crate::physics::GamePhysics>>, Option<Res<crate::traffic::Traffic>>),
) {
    let FollowRun { play, probe, .. } = &mut *follow;
    let (Some(play), Some(skater)) = (play.as_mut(), skater) else { return };
    let m = &skater.animated_skeleton.roots.animation_to_world;
    let me = Vec3::new(m[3][0], m[3][1], m[3][2]);
    let player = Player { position: me, wiping_out: skater.wiping_out() };
    let mut leader_at = None;
    if let Some(mut riders) = riders {
        // D4: a rider's load kept ready while the row runs.
        riders.warm = true;
        if let Some(at) = play.leader_to.take() {
            if riders.get(LEADER).is_some() {
                riders.teleport(LEADER, at);
            } else {
                riders.spawn(LEADER, at, crate::physics::riders::AiGame::Skate3);
            }
        }
        if let Some(rider) = riders.get_mut(LEADER).filter(|r| !r.failed()) {
            if play.start_path && !rider.teleporting() {
                play.start_path = false;
                play.driver = Driver::skate3(&play.paths, &rider.body(), Some(&player));
                if play.driver.is_none() {
                    warn!("Skate 3 Follow the Leader {}: no path to start", play.id);
                }
            }
            let pinned = play.rt.pinned.get(play.g.leader()).copied().unwrap_or(false);
            // AI.PinAI: no signals and ForceBrake every tick, so he brakes to a stop and stands (1108d P11).
            rider.pinned = pinned;
            // While pinned his stuck detector's clock stays 0 (ctrl+0x38C, 0x8246F7EC).
            if pinned && let Some(d) = play.driver.as_mut() {
                d.recovery.pinned();
            }
            match play.driver.as_mut().filter(|_| !pinned) {
                Some(d) => {
                    // What his avoider sees (skate3_avoider, 1108d P10r): the player, the traffic and the DMOs
                    // (live props where they are, the rest as drawn). Never fed: pedestrians (the engine has none)
                    // and the player's second record (Obstacle::second: its flag is never set in TU3).
                    use crate::skate3_avoider::Obstacle;
                    let at = rider.body().position;
                    let vel = physics.as_ref().map_or(Vec3::ZERO, |p| {
                        let v = p.board.bodies()[skate_core::physics::board::BodyId::Deck.index()].rates.linear_velocity;
                        Vec3::new(v.x, v.y, v.z)
                    });
                    let mut seen: Vec<Obstacle> = Obstacle::skater(at, me, vel, Vec3::new(m[2][0], m[2][1], m[2][2])).into_iter().collect();
                    for (pose, v, fwd, bounds, wl) in traffic.as_deref().map(crate::traffic::avoidable).unwrap_or_default() {
                        let r = pose.rotation;
                        let rows = [r * Vec3::X, r * Vec3::Y, r * Vec3::Z, pose.translation];
                        seen.extend(Obstacle::car(pose.translation, v, fwd, rows, bounds, wl, pose.translation.distance(at)));
                    }
                    seen.extend(physics.as_deref().map(|p| p.avoidable_props(at)).unwrap_or_default());
                    d.obstacles = seen;
                    let step = d.step(&play.paths, rider.body(), &[], Some(&player));
                    rider.intents = step.intents;
                    // His controller's feed to FOLLOW_PATH 105, and his brain (packet 10689).
                    (rider.external, rider.controller) = (step.record, true);
                    if step.brace {
                        rider.brace();
                    }
                    // His controller's teleports go unprobed (0x8246E558); a Skate 2 rider's are game teleports.
                    if let Some(at) = step.reposition {
                        match step.placed {
                            Some(on_board) => rider.place_at(at, on_board),
                            None => rider.travel_to(at),
                        }
                    }
                    if let Some(v) = step.launch {
                        rider.launch(v);
                    }
                }
                None => rider.intents.clear(),
            }
            let r = rider.root();
            leader_at = Some(Vec3::new(r[3][0], r[3][1], r[3][2]));
        }
    }
    let end = play.end.as_ref();
    probe.push(Tick {
        distance: leader_at.map_or(-1., |l| l.distance(me)),
        inside: end.is_some_and(|v| v.contains(me)),
        leader_in: leader_at.zip(end).is_some_and(|(l, v)| v.contains(l)),
        uses: marker.map_or(0, |m| m.uses),
        wiping: player.wiping_out,
    });
}

/// The HUD: the objective line, the countdown, the leader's TimerHUD, the central message and Owned It, with the
/// online modes' movies, the DistanceMeter, and the hint callout on the career layer; closed once the row has ended.
fn hud(world: &mut World) {
    let ready = world.contains_resource::<Config>() && world.contains_resource::<Screens>() && world.contains_resource::<crate::match_core::Match>();
    if !ready {
        return;
    }
    let now = world.resource::<Time>().elapsed_secs_f64();
    let goofy = world.get_resource::<SkaterRuntime>().is_some_and(|s| s.animation.goofy());
    let root = world.resource::<Config>().asset_root.clone();
    world.resource_scope(|world, mut run: Mut<FollowRun>| {
        let run = &mut *run;
        match run.play.as_mut() {
            Some(play) => {
                let view = View { names: &play.names, me: ME, online: false, title: play.title.clone(), label: LABEL };
                let mut hud = play.rt.hud.clone();
                // P13a: the ObjectiveHUD's line as retail lists the group's one objective (0x82c6d5e8 under the row's
                // masks) with ChangeObjectiveText's text and its state (0x82664cc8).
                let listed = play.hud_seen.filter(|&s| !play.hud_rule.masks.list(&[(s, play.hud_changed > 0, true, false)]).is_empty());
                hud.skatepark_tutorial = play.hud_rule.skatepark_tutorial;
                hud.objective_list = Some(listed.map(|s| vec![crate::skate3_modes::ObjectiveLine::of(hud.objective_text.clone(), s, 0, 0)]).unwrap_or_default());
                play.hud.drive(world, &play.data, &hud, &view, None, now);
                if let Some(act) = run.meter.step(play.g.meter) {
                    meter_act(world, &mut run.meter, &act, &play.data, play.max, play.g.follow.distance);
                }
                run.callout.sync(world.get_resource_mut::<Screens>().as_deref_mut(), &run.wanted, goofy, Some(&root));
                run.drawn = true;
            }
            None if std::mem::take(&mut run.drawn) => {
                HudDriver::close(world);
                if let Some(mut screens) = world.get_resource_mut::<Screens>() {
                    screens.layer(crate::apt_screen::ONLINE).close(DISTANCE);
                }
                run.meter = Meter::default();
                run.callout.close(world.get_resource_mut::<Screens>().as_deref_mut());
            }
            None => {}
        }
    });
}

#[allow(clippy::needless_pass_by_value)]
fn on_career(career: Res<Career>) -> bool {
    career.state.is_some()
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<FollowRun>()
        .init_resource::<super::indicators::Drawn>()
        .init_resource::<Voice>()
        .add_systems(
            FixedUpdate,
            drive.after(crate::app::SimulationSet::Physics).before(crate::physics::riders::advance).run_if(on_career),
        )
        .add_systems(Update, (run, hud).chain().after(crate::app::FrameSet::Physics).before(crate::apt_screen::render).run_if(on_career_or_held));
}

/// SI10: the career is on, or its state went (Start a New Career) under a row that still holds something: `run` ends it
/// as any career stop and `hud` takes its movies down.
#[allow(clippy::needless_pass_by_value)]
fn on_career_or_held(career: Res<Career>, run: Res<FollowRun>) -> bool {
    career.state.is_some()
        || run.play.is_some()
        || run.pending.is_some()
        || run.held
        || run.ends.is_open()
        || run.drawn
        || run.indicated
        || run.sim_paused
}

#[cfg(test)]
mod tests {
    use super::super::core::CareerState;
    use super::super::data::Row;
    use super::*;
    use bevy::ecs::message::Messages;
    use serde_json::json;
    use std::sync::Arc;

    fn locator(slots: usize) -> Locator {
        let child = |x: f32| vec![vec![1., 0., 0., 0.], vec![0., 1., 0., 0.], vec![0., 0., 1., 0.], vec![x, 0., 0., 1.]];
        Locator { map: String::new(), matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [9., 0., 0., 1.]], slots: (0..slots).map(|i| child(i as f32)).collect() }
    }

    /// RepositionAI's slots: the player's is the locator's first child, the leader's its second; a slot the locator
    /// lacks is the locator itself.
    #[test]
    fn the_leader_stands_at_the_start_locators_second_slot() {
        let l = locator(2);
        assert_eq!((slot(&l, 0)[3][0], slot(&l, 1)[3][0]), (0., 1.));
        assert_eq!(slot(&locator(1), 1)[3][0], 9.);
    }

    /// FTLEndVolume names the row's trigger volume by its world and name.
    #[test]
    fn the_end_volume_is_the_rows_ftlendvolume() {
        let file: RowFile = serde_json::from_value(json!({"trigger_volumes": {
            "1": {"map": "m", "min": [0., 0., 0.], "max": [1., 1., 1.], "id": 1, "name": "ftl_univ_02_spotvolume_01"},
            "2": null,
        }}))
        .unwrap();
        let v = end_volume(&file, "DIST_University|ftl_univ_02_spotvolume_01").unwrap();
        assert!(v.contains(Vec3::splat(0.5)) && !v.contains(Vec3::splat(2.)));
        assert!(end_volume(&file, "DIST_University|ftl_univ_03_spotvolume_01").is_none());
    }

    /// A path along +X from `x0`: 10 nodes, 1 m apart.
    fn path(name: &str, x0: f32) -> Json {
        let n = 10;
        json!({"name": name, "pos": (0..n).map(|i| [x0 + i as f32, 0., 0.]).collect::<Vec<_>>(), "step": vec![[1. / 60., 0., 0.]; n],
               "ticks": vec![60; n], "state": vec![0; n], "board": vec![[0., 0.7071, 0., 0.7071]; n], "skater": vec![[0., 0.7071, 0., 0.7071]; n],
               "widths": vec![[50, 50]; n], "flags": vec![0; n], "packed": vec![[0x7FD9_7FD9u32; 2]; n]})
    }

    /// A career with ftl_univ_02 (its start locator, one path, its end volume) in a temp export.
    fn app(tag: &str) -> App {
        let dir = std::env::temp_dir().join(format!("s3career-ftl-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("rows")).unwrap();
        std::fs::create_dir_all(dir.join("ai")).unwrap();
        let ai = json!({"row": "ftl_univ_02", "kind": "ftl", "ticks_per_second": 60, "paths": [path("ch_ftl_univ_02_11", 1.)]});
        std::fs::write(dir.join("ai/ftl_univ_02.json"), ai.to_string()).unwrap();
        let volumes = json!({"trigger_volumes": {"7": {"map": "m", "min": [50., -1., -1.], "max": [60., 1., 1.], "id": 7, "name": "ftl_univ_02_spotvolume_01"}}});
        std::fs::write(dir.join("rows/ftl_univ_02.json"), volumes.to_string()).unwrap();
        let mut d = CareerData::default();
        let row = Row { graph: "objectives_shared".into(), kind: 23, title: "ID_CHALLENGE_FTL_UNIV_02_TITLE".into(), start: Some("ftl_univ_02_startlocator_01".into()), ..Row::default() };
        d.rows.insert("ftl_univ_02".into(), row);
        d.rows.insert("film_univ_05".into(), Row { graph: "objectives_shared".into(), kind: 7, ..Row::default() });
        d.locators.insert("ftl_univ_02_startlocator_01".into(), locator(2));
        let mut vi = locator(0);
        vi.matrix[3] = [5., 2., 0., 1.];
        d.locators.insert("ftl_univ_02_vi_01".into(), vi);
        d.indicators.insert(
            "ftl_univ_02".into(),
            vec![super::super::data::Indicator {
                objective: "ftl_univ_02_0".into(),
                kind: 0,
                locator: Some("ftl_univ_02_vi_01".into()),
                shape: "arrow_nonfade".into(),
                style: "default".into(),
                spline: Vec::new(),
                flags: Vec::new(),
            }],
        );
        d.root = dir.clone();
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(Arc::new(d)));
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)))
            .insert_resource(career)
            .init_resource::<LessonMenu>()
            .init_resource::<Cast>()
            .init_resource::<Assets<StreamPcm>>()
            .add_message::<StartRow>()
            .add_message::<ChallengeResult>()
            .add_message::<ModeExit>()
            .add_message::<FrontEndSoundRequest>();
        build(&mut app);
        app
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

    fn state(w: &World) -> Option<St> {
        w.resource::<FollowRun>().play.as_ref().map(|p| p.rt.state)
    }

    fn tick(app: &mut App, t: Tick) {
        app.world_mut().resource_mut::<FollowRun>().probe.push(t);
    }

    /// StartRow on ftl_univ_02: the graph runs to its countdown's end with the leader spawned at the locator's second
    /// slot and his path started; the player in FTLEndVolume wins (Owned pending 0.5 s, Owned It 3.1 s, no reel), the
    /// won dialog (33) answers Continue with no screen to draw it, and the career hears Owned.
    #[test]
    fn a_follow_row_runs_from_its_start_to_owned() {
        let mut app = app("owned");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        app.update();
        assert!(!app.world().resource::<FollowRun>().running(), "a film row is film_run's");
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        {
            let run = app.world().resource::<FollowRun>();
            let play = run.play.as_ref().unwrap();
            assert_eq!(play.leader_to.map(|m| m[3][0]), Some(1.), "spawned at slot 1");
            assert!(play.start_path && play.g.starts == 1 && play.g.spawns == 1);
            assert_eq!(play.moving.map(|(m, marks)| (m[3][0], marks)), Some((0., true)), "the player at slot 0, the marker with him");
            assert_eq!(play.rt.hud.objective_text, "ID_CHALLENGE_FTL_FAILURE", "no HUD strings in the test: the id");
            assert!(app.world().resource::<LessonMenu>().active);
        }
        tick(&mut app, Tick { distance: 10., inside: true, ..Tick::default() });
        let took = until(&mut app, &mut results, 200, |_, r| !r.is_empty());
        assert!(took >= 30, "Owned It shows 3.1 s first ({took} updates)");
        assert_eq!(results, [ChallengeResult { row: "ftl_univ_02".into(), outcome: Outcome::Owned, score: 0 }]);
        let run = app.world().resource::<FollowRun>();
        assert!(run.play.is_none() && !run.held && !app.world().resource::<LessonMenu>().active);
    }

    /// Review 11-07 (in-challenge speech, the FTL hint; spec 13.2, stage1_traces 1.6): Reda's lines go to the career's
    /// voice (PhotographerSetup Reda:8572 at the setup; Reda is character 30), and ftl_univ_02's first evaluation puts up
    /// its hint callout ID_CHALLENGE_TUT_SCHOOL_HINT_01 (ftl_univ_02_0_3) for the career layer.
    #[test]
    fn reda_speaks_through_the_career_voice_and_the_push_hint_calls_out() {
        let mut app = app("speech");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        let asked = app.world().resource::<super::super::speech::Voice>().asked.clone();
        assert!(asked.contains(&(30, 8572)), "the setup line: {asked:?}");
        tick(&mut app, Tick { distance: 10., ..Tick::default() });
        app.update();
        let wanted = app.world().resource::<FollowRun>().wanted.clone();
        assert_eq!(wanted, Some((String::new(), "ID_CHALLENGE_TUT_SCHOOL_HINT_01".to_owned())));
    }

    /// B3c (review 11-07 "FTL ... ribbon ... not drawn", spec 18.17): ftl_univ_02_0's VisualIndicator (arrow_nonfade at
    /// ftl_univ_02_vi_01, 1 m up) shows on the career's looks while the objective is Active, from make_objectives, and
    /// goes once it is complete.
    #[test]
    fn the_rows_objective_indicator_shows_while_it_is_active() {
        let mut app = app("indicators");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        let drawn = |app: &App| -> Vec<(String, [f32; 4])> {
            app.world().resource::<super::super::indicators::Drawn>().markers.iter().map(|(look, m)| (look.clone(), m[3])).collect()
        };
        assert_eq!(drawn(&app), [("career:arrow_nonfade:default".to_owned(), [5., 2., 0., 1.])], "its locator's own matrix");
        tick(&mut app, Tick { distance: 10., inside: true, ..Tick::default() });
        app.update();
        assert!(drawn(&app).is_empty(), "Complete hides it");
        until(&mut app, &mut results, 200, |_, r| !r.is_empty());
        assert!(drawn(&app).is_empty());
    }

    /// 1108d P11 (OS L1077 / L1206 / L1216): while the graph holds Pause.PauseSimulation the world's virtual time is
    /// paused (the player, the leader and the graph's timers stop; the dialog runs on real time), held every frame
    /// against the graphics menu's unpause, and let go when the graph lifts it or the run ends.
    #[test]
    fn the_world_holds_while_the_graph_pauses_the_simulation() {
        let mut app = app("simpause");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        let paused = |app: &App| app.world().resource::<Time<Virtual>>().is_paused();
        let set = |app: &mut App, on: bool| app.world_mut().resource_mut::<FollowRun>().play.as_mut().unwrap().rt.sim_paused = on;
        set(&mut app, true);
        app.update();
        assert!(paused(&app), "PauseSimulation");
        app.world_mut().resource_mut::<Time<Virtual>>().unpause();
        app.update();
        assert!(paused(&app), "held every frame against the graphics menu's unpause");
        set(&mut app, false);
        app.update();
        assert!(!paused(&app), "UnpauseSimulation");
        set(&mut app, true);
        app.update();
        app.world_mut().resource_mut::<FollowRun>().play = None;
        app.update();
        assert!(!paused(&app), "the run ended");
    }

    /// 1108d P5 (user 11-08 "a blue line coming out from him"): while the follow indicator is on, the line sampled from
    /// the leader reaches the career's ribbons in the trail look; once the objective is complete it goes.
    #[test]
    fn the_follow_line_shows_while_the_follow_indicator_is_on() {
        let mut app = app("trail");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        tick(&mut app, Tick { distance: 3., ..Tick::default() });
        app.update();
        {
            // The leader's board, sampled as the render thread would (no rider in this app).
            let mut run = app.world_mut().resource_mut::<FollowRun>();
            let p = run.play.as_mut().expect("running");
            assert!(p.g.indicator, "Leader.AddFollowIndicator on once the objective evaluates");
            for x in 0..4 {
                p.trail.frame(0.06, true, Some(Vec3::new(x as f32, 0., 0.)));
            }
        }
        app.update();
        let ribbons = |app: &App| app.world().resource::<super::super::indicators::Drawn>().ribbons.clone();
        assert_eq!(ribbons(&app).iter().map(|r| r.profile).collect::<Vec<_>>(), [super::super::indicators::TRAIL], "the follow line");
        tick(&mut app, Tick { distance: 3., inside: true, ..Tick::default() });
        app.update();
        app.update();
        assert!(ribbons(&app).is_empty(), "complete: the line goes");
    }

    /// B3c (review 11-07 "FTL DistanceMeter not drawn"; 0x826647e8): DistanceMeter_GetData is the follow distance "%f"
    /// through ID_COMMON_DISTANCE_PRECISION_ONE ("{0:distance.1}": one place and the unit), white (1) up to 0.6 of
    /// FTLMaxFollowDistance and red (0) past it (0x821EE79C), white with a negative maximum.
    #[test]
    fn the_distance_meter_reads_the_follow_distance_and_turns_red_past_six_tenths() {
        let strings = [("ID_COMMON_DISTANCE_PRECISION_ONE", "{0:distance.1}"), ("ID_COMMON_METRIC_DISTANCE", "m")];
        let strings = strings.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        let data = ModeData { root: std::path::PathBuf::new(), rows: BTreeMap::new(), strings, intros: HashMap::new() };
        assert_eq!(meter_data(&data, 100., 21.43, false), json!(["21.4 m", 1]));
        assert_eq!(meter_data(&data, 100., 60., false), json!(["60.0 m", 1]));
        assert_eq!(meter_data(&data, 100., 60.5, false), json!(["60.5 m", 0]));
        assert_eq!(meter_data(&data, -1., 60.5, false), json!(["60.5 m", 1]));
    }

    /// HUD2.Show(DistanceMeter) is the movie's SetState 1 / 2 (huddistance: Show(true) / Show(false)); while shown the
    /// component's update (0x826648d0, vtable 0x8230622C) refreshes it every 5th frame (vt+4 0x826647e8: GetData, then
    /// SetState 3).
    #[test]
    fn the_meter_shows_then_refreshes_every_fifth_frame_and_hides() {
        let mut m = Meter::default();
        assert_eq!(m.step(false), None);
        assert_eq!(m.step(true), Some(MeterAct::Show));
        let acts: Vec<Option<MeterAct>> = (0..10).map(|_| m.step(true)).collect();
        assert_eq!(acts.iter().flatten().count(), 2, "{acts:?}");
        assert_eq!((acts[3].clone(), acts[4].clone(), acts[9].clone()), (None, Some(MeterAct::Refresh), Some(MeterAct::Refresh)));
        assert_eq!(m.step(false), Some(MeterAct::Hide));
        assert_eq!(m.step(false), None);
    }

    /// 100 m from the leader fails ftl_univ_02: 'Challenge Failed!' (the base template's
    /// ID_CHALLENGE_CENTRAL_MESSAGE_OBJECTIVE_CHALLENGEFAILED), the lost dialog (36), Abandoned.
    #[test]
    fn too_far_ends_lost_and_abandoned() {
        let mut app = app("far");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        tick(&mut app, Tick { distance: 99.9, ..Tick::default() });
        app.update();
        assert_eq!(state(app.world()), Some(St::ChallengeRunning));
        tick(&mut app, Tick { distance: 100., ..Tick::default() });
        app.update();
        let central = app.world().resource::<FollowRun>().play.as_ref().and_then(|p| p.rt.hud.central.clone()).map(|c| c.0.text.id);
        assert_eq!(central.as_deref(), Some("ID_CHALLENGE_CENTRAL_MESSAGE_OBJECTIVE_CHALLENGEFAILED"));
        until(&mut app, &mut results, 100, |_, r| !r.is_empty());
        assert_eq!(results, [ChallengeResult { row: "ftl_univ_02".into(), outcome: Outcome::Abandoned, score: 0 }]);
    }

    /// The leader in FTLEndVolume first: the 10 s TimerHUD, then the loss. A marker return respawns him at the start and
    /// starts his path again 1 s later (ResetAILinesOnPlayerUseSessionMarker).
    #[test]
    fn the_leader_first_loses_and_a_marker_return_resets_him() {
        let mut app = app("leader");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        tick(&mut app, Tick { distance: 5., uses: 3, ..Tick::default() });
        tick(&mut app, Tick { distance: 5., uses: 4, ..Tick::default() });
        app.update();
        {
            let play = app.world().resource::<FollowRun>().play.as_ref().unwrap();
            assert_eq!((play.g.spawns, play.spawned), (2, 2), "respawned");
        }
        until(&mut app, &mut results, 20, |w, _| w.resource::<FollowRun>().play.as_ref().is_some_and(|p| p.g.starts == 2));
        tick(&mut app, Tick { distance: 5., leader_in: true, uses: 4, ..Tick::default() });
        app.update();
        let timer = app.world().resource::<FollowRun>().play.as_ref().and_then(|p| p.rt.hud.timer);
        assert!(timer.is_some(), "the leader's 10 s");
        let took = until(&mut app, &mut results, 300, |_, r| !r.is_empty());
        assert!(took >= 99, "10 s first ({took} updates)");
        assert_eq!(results, [ChallengeResult { row: "ftl_univ_02".into(), outcome: Outcome::Abandoned, score: 0 }]);
    }

    /// SI10: Extras > Start a New Career mid-row (retail_ui drops the career's state) ends it as the career stopping
    /// does: no result, the leader, the pin and the Start menu's entries gone.
    #[test]
    fn a_new_career_mid_row_ends_it_as_the_career_stopping_does() {
        let mut app = app("newcareer");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        assert!(app.world().resource::<FollowRun>().held, "the row holds the pad and the cast");
        app.world_mut().resource_mut::<Career>().state = None;
        app.update();
        results.extend(app.world_mut().resource_mut::<Messages<ChallengeResult>>().drain());
        let run = app.world().resource::<FollowRun>();
        assert!(results.is_empty() && !run.running() && !run.held, "ended without a result");
        assert!(!app.world().resource::<LessonMenu>().active, "the Start menu's entries go");
    }

    /// The Start menu's Abandon ends the row Abandoned; another row's StartRow abandons the one running; the career
    /// stopping ends it with no result.
    #[test]
    fn abandon_another_row_and_the_career_stopping_end_it() {
        let mut app = app("abandon");
        let mut results = Vec::new();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        app.world_mut().resource_mut::<LessonMenu>().request = Some(LessonRequest::Abandon);
        until(&mut app, &mut results, 5, |_, r| !r.is_empty());
        assert_eq!(results, [ChallengeResult { row: "ftl_univ_02".into(), outcome: Outcome::Abandoned, score: 0 }]);
        results.clear();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        app.world_mut().write_message(StartRow { row: "film_univ_05".into(), loaded_world: false });
        until(&mut app, &mut results, 5, |_, r| !r.is_empty());
        assert_eq!(results, [ChallengeResult { row: "ftl_univ_02".into(), outcome: Outcome::Abandoned, score: 0 }]);
        results.clear();
        app.world_mut().write_message(StartRow { row: "ftl_univ_02".into(), loaded_world: false });
        until(&mut app, &mut results, 100, |w, _| state(w) == Some(St::ChallengeRunning));
        app.world_mut().write_message(ModeExit);
        app.update();
        assert!(results.is_empty() && !app.world().resource::<FollowRun>().running());
    }

    /// The export (SKATE3_CAREER_DIR): both rows begin; their end volumes are found; from the leader's slot each
    /// leader's StartPath takes the path ai_runtime 2 names (ftl_univ_02: 11 within 4 m; ftl_univ_03: 3 by the
    /// fallback).
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn both_rows_begin_from_the_export() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let d = super::super::data::load(&root).unwrap();
        for (id, first) in [("ftl_univ_02", "ch_ftl_univ_02_11"), ("ftl_univ_03", "ch_ftl_univ_03_3")] {
            let play = begin(&d, id, 0., 0, None, false).unwrap();
            assert!(play.end.is_some(), "{id}");
            let at = slot(&play.start, 1);
            let body = crate::physics::riders::Body {
                position: Vec3::new(at[3][0], at[3][1], at[3][2]),
                velocity: Vec3::ZERO,
                forward: Vec3::new(at[2][0], at[2][1], at[2][2]),
                facing: Vec3::new(at[2][0], at[2][1], at[2][2]),
                up: Vec3::Y,
                airborne: false,
                wiping_out: false,
                off_board: false,
                trick: None,
                teleport: false,
                landing: false,
                bailing: false,
                reset_in: None,
                aloft: false,
                foot_landed: false,
                skitching: false,
                hippyjump: false,
                deck: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [at[3][0], at[3][1], at[3][2], 1.]],
            };
            let driver = Driver::skate3(&play.paths, &body, None).unwrap();
            assert_eq!(play.paths[driver.path()].name, first, "{id}");
        }
    }

    /// Review 11-08 N1: the unit stays in the career's own Follow the Leader text, read from the strings its data really
    /// has (the HUD movies' language table under SKATE3_ASSET_ROOT): the objective line "Stay within 100.0 m" (x3.0 feet
    /// in imperial) and the DistanceMeter "21.4 m".
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) and the install (SKATE3_ASSET_ROOT)"]
    fn the_follow_rows_text_reads_its_unit_from_the_careers_strings() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let assets = std::path::PathBuf::from(std::env::var_os("SKATE3_ASSET_ROOT").expect("set SKATE3_ASSET_ROOT"));
        let d = super::super::data::load(&root).unwrap();
        let play = begin(&d, "ftl_univ_02", 0., 0, Some(&assets), false).unwrap();
        assert_eq!(play.rt.hud.objective_text, "Stay within 100.0 m");
        assert_eq!(meter_data(&play.data, play.max, 21.43, false), json!(["21.4 m", 1]));
        let play = begin(&d, "ftl_univ_02", 0., 0, Some(&assets), true).unwrap();
        assert_eq!(play.rt.hud.objective_text, "Stay within 300.0 ft");
    }
}
