//! Free Play (spec 6.1, freeplay 2-7, freeplay2 Q2-Q4): the skater list, the Settings values, and what Go Skate! and
//! Resume Career hand the glue; the SpawnSkater list (mode 200) and the Settings screen on the career layer (plan Task
//! 36). Nothing here is saved (freeplay2 Q3). Not tested in play.

use std::cmp::Ordering;
use std::path::Path;

use bevy::prelude::*;
use serde_json::{Value as Json, json};

use super::cheats::Cheats;
use super::data::{CareerData, Character};
use super::mode::GameMode;
use super::unlocks::Store;
use crate::core_menu_runtime::Key;
use crate::team_data::Team;

/// W+0x14C traffic, W+0x150 pedestrians, W+0x154 A.I. skaters (freeplay 5.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub traffic: f32,
    pub pedestrians: f32,
    pub ai_skaters: bool,
}

impl Default for Settings {
    /// 10 bars, 10 bars, On (0x824FAC00 / 0x824FAC08 / 0x824FAC48).
    fn default() -> Self {
        Self { traffic: 1.0, pedestrians: 1.0, ai_skaters: true }
    }
}

/// The bar count a slider shows (natives 0x825AD680..: `v * 10` rounded, below 1 is 0), at most 10.
#[must_use]
pub fn bars(v: f32) -> u8 {
    let b = (v * 10.0).round();
    if b < 1.0 { 0 } else { b.min(10.0) as u8 }
}

/// The value kept: below 0.09 is 0.0 ([0x820C205C] = 0.09, 0x8260A684 / 0x82706A38), clamped to 1.0 (0x8260A704).
#[must_use]
pub fn stored(v: f32) -> f32 {
    if v < 0.09 { 0.0 } else { v.min(1.0) }
}

/// RefreshTraffic (freeplay 5.3).
#[must_use]
pub fn traffic_label(bars: u8) -> &'static str {
    match bars {
        0 => "ID_FREESKATEOPTION_NO_TRAFFIC",
        1..=2 => "ID_FREESKATEOPTION_LOW_TRAFFIC",
        3..=5 => "ID_FREESKATEOPTION_MEDIUM_TRAFFIC",
        _ => "ID_FREESKATEOPTION_HIGH_TRAFFIC",
    }
}

/// RefreshPedestrians (freeplay 5.3). INFERRED (the `ID_FREESKATEOPTION_` prefix, as Traffic's; 5.3 lists `NO_PEDS` ..).
#[must_use]
pub fn peds_label(bars: u8) -> &'static str {
    match bars {
        0 => "ID_FREESKATEOPTION_NO_PEDS",
        1..=2 => "ID_FREESKATEOPTION_LOW_PEDS",
        3..=6 => "ID_FREESKATEOPTION_MEDIUM_PEDS",
        _ => "ID_FREESKATEOPTION_HIGH_PEDS",
    }
}

/// GetSkatersData's provider headers (0x825B8FE8, freeplay2 Q4). Community Skaters (provider 2) is online only and
/// Preset Skaters (5) never in mode 200 (0x8264D958), so neither is listed here.
pub const YOU_HEADER: &str = "ID_FREESKATE_YOU_HEADER";
pub const TEAMMATES_HEADER: &str = "ID_CIC_TEAMMATES";
pub const PRO_HEADER: &str = "ID_CIC_PRO_SKATERS";
pub const OTHER_HEADER: &str = "ID_CIC_IP_SKATERS";

/// Who a list row puts on the skater: the player's own skater, team member k, or a roster character by its key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    You,
    Member(usize),
    Roster(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Header(&'static str),
    Skater(Pick),
}

/// The front end's string compare (0x82AE8A10): a letter is folded to the other side's case when the two differ only
/// in case, then signed bytes compare; the end of a string reads as 0.
#[must_use]
pub fn retail_cmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    loop {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        let x = match (x, y) {
            (b'A'..=b'Z', b'a'..=b'z') => x + 0x20,
            (b'a'..=b'z', b'A'..=b'Z') => x - 0x20,
            _ => x,
        };
        let (x, y) = (x as i8, y as i8);
        if x == 0 || y == 0 || x != y {
            return x.cmp(&y);
        }
        i += 1;
    }
}

/// The SpawnSkater list in mode 200 (freeplay 3, freeplay2 Q4): You, Teammates, Pro Skaters, Other Skaters, an empty
/// category left out with its header, a locked character left out (filter 0x8264D6C8). Each provider sorts its rows
/// (0x825588A0 passes populate's sort flag, 1): teammates by name (0x8255A160), pros and others by their shown name
/// (0x82558C90), both through [`retail_cmp`]. The index is the row a fresh open highlights: the player's own skater
/// under "You" (0x8264DA10). I9 (spec 8): a character this staged build cannot earn is listed as if earned.
#[must_use]
pub fn list(team: &Team, d: &CareerData, store: &Store, built: &super::stage::Built) -> (Vec<Entry>, usize) {
    let open = |c: &Character| store.character_available(d, &c.unlock) || built.open_early(d, u32::from(super::unlocks::CHARACTERS), &c.unlock);
    let mut out = vec![Entry::Header(YOU_HEADER), Entry::Skater(Pick::You)];
    let mut category = |header: &'static str, skaters: Vec<Pick>| {
        if !skaters.is_empty() {
            out.push(Entry::Header(header));
            out.extend(skaters.into_iter().map(Entry::Skater));
        }
    };
    // Not retail (engine's Select Skater): with another member active, the boss is listed with the teammates; retail's
    // player is always the boss, so this is retail's members 1..n.
    let mut members: Vec<usize> = (0..team.count()).filter(|&k| k != team.active).collect();
    members.sort_by(|&a, &b| retail_cmp(team.member_name(a), team.member_name(b)));
    category(TEAMMATES_HEADER, members.into_iter().map(Pick::Member).collect());
    let roster = |kind: &str| -> Vec<Pick> {
        let mut shown: Vec<&Character> =
            d.characters.iter().filter(|c| c.category == kind && open(c)).collect();
        shown.sort_by(|a, b| retail_cmp(d.text(&a.name), d.text(&b.name)));
        shown.into_iter().map(|c| Pick::Roster(c.key.clone())).collect()
    };
    category(PRO_HEADER, roster("pro"));
    category(OTHER_HEADER, roster("other"));
    (out, 1)
}

/// `SkaterSpawner.GetSkatersData` (0x825B8FE8): [count, names, isHeader, isSpawned]. A header is its string id; the
/// You row ([0x8306707C]+0x28) and teammates are shown literally ("#%s", vt+0x28 false); a roster character by its
/// name id. isSpawned is false throughout (the check icon is SkateWith's only).
#[must_use]
pub fn skaters_data(entries: &[Entry], team: &Team, d: &CareerData) -> Json {
    let name = |e: &Entry| -> String {
        match e {
            Entry::Header(id) => (*id).to_owned(),
            // INFERRED: [0x8306707C]+0x28 is the profile skater's name; the port's is the active member's (team.json).
            Entry::Skater(Pick::You) => crate::apt_text::literal(team.member_name(team.active)),
            Entry::Skater(Pick::Member(k)) => crate::apt_text::literal(team.member_name(*k)),
            Entry::Skater(Pick::Roster(key)) => {
                d.characters.iter().find(|c| &c.key == key).map_or_else(|| crate::apt_text::literal(key), |c| c.name.clone())
            }
        }
    };
    json!([
        entries.len(),
        entries.iter().map(name).collect::<Vec<_>>(),
        entries.iter().map(|e| matches!(e, Entry::Header(_))).collect::<Vec<_>>(),
        vec![false; entries.len()]
    ])
}

/// spawnskater's eScreenMode_Freeskate (the crossbar's store at 0x8261C554).
const MODE_FREESKATE: u32 = 200;

/// What spawnskater asks in mode 200: the mode, the list, and the row to highlight again (`last`; -1 on a fresh open,
/// 0x8264DA10; the kept row coming back from Settings, freeplay2 Q4 row 7).
#[must_use]
pub fn list_answers(entries: &[Entry], team: &Team, d: &CareerData, last: i64) -> Vec<(&'static str, Json)> {
    vec![
        ("SkaterSpawner.GetScreenMode", json!(MODE_FREESKATE)),
        ("SkaterSpawner.GetSkatersData", skaters_data(entries, team, d)),
        ("SkaterSpawner.GetLastMenuHighlightIndex", json!(last)),
    ]
}

/// What freeskate_options asks: the row (+0x150) and the three values, the sliders as bars (0x825AD680..).
#[must_use]
pub fn settings_answers(row: u32, values: &Settings) -> Vec<(&'static str, Json)> {
    vec![
        ("FreeSkateOption.GetSelection", json!(row)),
        ("FreeSkateOption.GetTrafficSetting", json!(bars(values.traffic))),
        ("FreeSkateOption.GetPedestrianSetting", json!(bars(values.pedestrians))),
        ("FreeSkateOption.GetAISkatersSetting", json!(values.ai_skaters)),
    ]
}

/// Free Play's state for this session only: never saved (freeplay2 Q3), so a launch starts with the defaults.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct FreePlay {
    pub settings: Settings,
    /// The skater Go Skate! swapped to; None in the career.
    pub skater: Option<Pick>,
    /// core_menu's pick: open the list (Free Play, items 27 / 28) or Resume Career (item 32), done by [`run`].
    pub request: Option<Request>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Open,
    Resume,
}

/// The traffic census multiplier (0x826B7010): the Traffic setting in Free Play, 1.0 in every other mode.
#[must_use]
pub fn density(mode: GameMode, s: &Settings) -> f32 {
    if mode == GameMode::ProfileFreeSkate { s.traffic.clamp(0.0, 1.0) } else { 1.0 }
}

/// What the glue does for Go Skate! or Resume Career, in this order: drops the career's challenge preloads
/// (0x82DD4D18; the port has none), swaps to `skater` (None: the career skater), sets the HUD elements (0x825DA2A0: None
/// follows the Game Settings option, Some(true) shows them without writing it), sets `mode`, and sends `ModeExit` at
/// once when `mode_exit`. Neither loads a world nor moves the skater (freeplay 2.6, 7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Switch {
    pub mode: GameMode,
    pub skater: Option<Pick>,
    pub hud: Option<bool>,
    pub mode_exit: bool,
}

/// Go Skate! (0x82706938, 0x82706B40): the screen's settings kept as `stored`, the chosen skater, the HUD by the saved
/// option (0x825DA2A0(fe, [[0x8306707C]+0xA4]), freeplay2 Q2), mode 3, and the challenge-system flags re-evaluated at
/// once (0x82551E58: the mode exit runs now).
pub fn go_skate(fp: &mut FreePlay, screen: &Settings, chosen: Pick) -> Switch {
    fp.settings =
        Settings { traffic: stored(screen.traffic), pedestrians: stored(screen.pedestrians), ai_skaters: screen.ai_skaters };
    fp.skater = Some(chosen);
    Switch { mode: GameMode::ProfileFreeSkate, skater: fp.skater.clone(), hud: None, mode_exit: true }
}

/// Resume Career (0x82708390): mode 1, the HUD on whatever the option says (0x825DA2A0(fe, 1), freeplay2 Q2), the
/// career skater back (0x827D8810), and the three Free Play cheats off (freeplay2 Q5). The settings stay for this
/// session. The next frame the sign-up manager rebuilds the markers in place (freeplay 7; glue::mode_edge).
pub fn resume_career(fp: &mut FreePlay, cheats: &mut Cheats) -> Switch {
    fp.skater = None;
    *cheats = Cheats::default();
    Switch { mode: GameMode::SinglePlayer, skater: None, hud: Some(true), mode_exit: false }
}

/// What a key does on freeskate_options (its input 0x8260A4E8): the exe's sound, then the movie's refresh
/// (`SetState(state)`), or B: the values written back (W+0x14C..0x154) with core_b_button and the list again.
#[derive(Debug, PartialEq, Eq)]
pub enum SettingsKey {
    Refresh { sound: Option<&'static str>, state: u32 },
    Close,
    Ignored,
}

/// freeskate_options' SetState that re-reads the selection (UpdateSelection).
const STATE_SELECTION: u32 = 999;

/// The Settings screen's input 0x8260A4E8 on its row (+0x150: 0 Traffic, 1 Pedestrians, 2 A.I. Skaters) and values:
/// Down / Up move the row, wrapping, with core_nav_down / core_nav_up (0x8260A50C / 0x8260A55C); Right / Left step a
/// slider 0.1 ([0x820641A8]) up to 1.0 or down, under 0.09 to 0 (0x8260A5F4..0x8260A700), or toggle A.I. Skaters;
/// the movie's Refresh plays the slider's own sound. B is 0x8260A704.
pub fn settings_key(row: &mut u32, values: &mut Settings, key: Key) -> SettingsKey {
    let step = |v: &mut f32, up: bool| {
        if up {
            *v = (*v + 0.1).min(1.0);
        } else {
            *v -= 0.1;
            if *v < 0.09 {
                *v = 0.0;
            }
        }
    };
    match key {
        Key::Down => {
            *row = if *row >= 2 { 0 } else { *row + 1 };
            SettingsKey::Refresh { sound: Some("core_nav_down"), state: STATE_SELECTION }
        }
        Key::Up => {
            *row = if *row == 0 { 2 } else { *row - 1 };
            SettingsKey::Refresh { sound: Some("core_nav_up"), state: STATE_SELECTION }
        }
        Key::Right | Key::Left => {
            let up = key == Key::Right;
            match *row {
                0 => step(&mut values.traffic, up),
                1 => step(&mut values.pedestrians, up),
                2 => values.ai_skaters = !values.ai_skaters,
                _ => return SettingsKey::Ignored,
            }
            SettingsKey::Refresh { sound: None, state: *row }
        }
        Key::Back => SettingsKey::Close,
        Key::Accept => SettingsKey::Ignored,
    }
}

/// The skater worn while Free Play's list highlights one, and after Go Skate!: the career skater's model (captured once
/// per Free Play session, the first time another skater goes on) and the player's profile while a teammate's look is
/// on (team_select::Swap). [`Wardrobe::wear`] with None puts the career skater back.
#[derive(Default)]
pub struct Wardrobe {
    career_model: Option<Option<String>>,
    swap: Option<crate::team_select::Swap>,
    worn: Option<Pick>,
}

impl Wardrobe {
    /// What is on now (None: the career skater).
    #[must_use]
    pub fn worn(&self) -> Option<&Pick> {
        self.worn.as_ref()
    }

    /// Puts `pick` on the player's skater, nothing saved (CustomModels::wear, a profile swap for a teammate): retail's
    /// preview skater (0x8D: provider vt+0x2C(item, 0xB)) and the swap of 0x827D8810. `Not retail (story mode Task
    /// 36)`: the port has one skater, so the preview is the player's own skater in the room. A roster character with no
    /// converted model leaves the shown skater on (as Party Play).
    pub fn wear(
        &mut self,
        pick: Option<&Pick>,
        models: &mut crate::custom_models::CustomModels,
        customiser: &mut crate::customiser::Customiser,
        parts: &crate::customiser_parts::Parts,
        settings: &Path,
    ) {
        let pick = pick.filter(|p| **p != Pick::You);
        if self.worn.as_ref() == pick {
            return;
        }
        if let Some(Pick::Roster(key)) = pick
            && models.native_entry(key).is_none()
        {
            warn!("Free Play: {key} has no converted model; the skater stays as it is");
            return;
        }
        let career = self.career_model.clone().unwrap_or_else(|| models.wearing().map(str::to_owned));
        if let Some(swap) = self.swap.take() {
            swap.restore(customiser, models);
        }
        match pick {
            Some(Pick::Member(k)) => {
                self.swap = Some(crate::team_select::Swap::member(*k, settings, customiser, models, parts, career.clone()));
                self.career_model = Some(career);
            }
            Some(Pick::Roster(key)) => {
                models.wear(models.native_entry(key));
                self.career_model = Some(career);
            }
            Some(Pick::You) | None => {
                models.wear(career);
                self.career_model = None;
            }
        }
        self.worn = pick.cloned();
    }
}

/// The Free Play screens up (spawnskater, freeskate_options) and the skater worn for them.
#[derive(Resource, Default)]
pub struct FreePlayUi {
    screen: Option<Screen>,
    pub wardrobe: Wardrobe,
    /// `FreePlay.skater` when the list opened: B puts it back on.
    before: Option<Pick>,
}

impl FreePlayUi {
    /// A Free Play screen is up: the career's own screens wait (Core's `screen_open`).
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.screen.is_some()
    }

    /// B on the list (FlowMessage 0x8C -> teardown 0x827064D8): the skater worn when it opened goes back on; the mode
    /// word is not written (freeplay 2.6).
    pub fn back(
        &mut self,
        models: &mut crate::custom_models::CustomModels,
        customiser: &mut crate::customiser::Customiser,
        parts: &crate::customiser_parts::Parts,
        settings: &Path,
    ) {
        let before = self.before.take();
        self.wardrobe.wear(before.as_ref(), models, customiser, parts, settings);
        self.screen = None;
    }
}

/// Which Free Play screen is up.
#[derive(Clone, Debug, PartialEq)]
enum Screen {
    /// spawnskater in mode 200: its rows and the highlighted one.
    List { entries: Vec<Entry>, at: usize },
    /// freeskate_options: its row and values; the list's rows and highlight wait under it (SpawnSkater +0x45).
    Settings { entries: Vec<Entry>, at: usize, row: u32, values: Settings },
}

/// The highlight (`Game.OnMenuHilight`) and the A (`Game.OnMenuSelect`) the list movie's menu picker reported, by row.
fn reported(calls: &[(String, Vec<Json>)]) -> (Option<usize>, Option<usize>) {
    let row = |name: &str| {
        calls.iter().rev().find(|(c, _)| c == name).and_then(|(_, args)| args.get(1)?.as_u64()).map(|v| v as usize)
    };
    (row("Game.OnMenuHilight"), row("Game.OnMenuSelect"))
}

/// The career layer's screen name for the Free Play movies (one at a time).
const MOVIE: &str = "freeplay";
/// spawnskater's State_UpdateList: UpdateList reads GetSkatersData and the picker highlights.
const STATE_UPDATE_LIST: u32 = 1;

/// team.json as saved, read only (`Team::load` writes a missing one); without one, the boss alone. In the story
/// (`story`: the teammates it has unlocked) the list shows the boss and those only (lead ruling SI2 11-08).
fn read_team(settings: &Path, story: Option<usize>) -> Team {
    let team = crate::saves::read(&crate::team_data::team_path(settings)).ok().and_then(|b| serde_json::from_slice::<Team>(&b).ok());
    let mut team = team.unwrap_or(Team {
        version: 1,
        name: String::new(),
        logo: String::new(),
        boss: String::new(),
        teammates: Vec::new(),
        active: 0,
    });
    let shown = team.shown(story);
    team.teammates.truncate(shown - 1);
    if team.active >= team.count() {
        team.active = 0;
    }
    team
}

/// Opens spawnskater on the career layer in mode 200 and fills it (SetState(1)): the picker's reports and sounds.
fn open_list(
    layer: &mut crate::apt_screen::Layer,
    entries: &[Entry],
    team: &Team,
    d: &CareerData,
    last: i64,
) -> Result<(Vec<(String, Vec<Json>)>, Vec<String>), String> {
    let screen = layer.open(MOVIE, "spawnskater", &list_answers(entries, team, d, last))?;
    screen.play("intro")?;
    screen.call("SetState", &[json!(STATE_UPDATE_LIST)])?;
    Ok((screen.take_calls(), std::mem::take(&mut screen.bindings.sounds)))
}

/// Opens freeskate_options on the career layer (FE slot 0x22; its enter 0x8260A470 starts on row 0 with Free Play's
/// values).
fn open_settings(layer: &mut crate::apt_screen::Layer, values: &Settings) -> Result<Vec<String>, String> {
    let screen = layer.open(MOVIE, "freeskate_options", &settings_answers(0, values))?;
    screen.play("intro")?;
    Ok(std::mem::take(&mut screen.bindings.sounds))
}

/// Closes the Free Play screen: the room goes, the pad and the world come back.
fn close(
    layer: &mut crate::apt_screen::Layer,
    customiser: &mut crate::customiser::Customiser,
    time: &mut Time<Virtual>,
    input: &mut crate::input::ControllerInput,
) {
    layer.close(MOVIE);
    customiser.room = false;
    input.career = false;
    time.unpause();
}

/// Free Play's screens (freeplay 2.3-2.6, 5): core_menu's request opens the SpawnSkater list once the crossbar has
/// closed; the highlight wears that skater in the Create-a-Skater room, A is Go Skate!, X opens Settings, B goes back.
/// Resume Career (freeplay 7) is done here too. `Not retail (story mode Task 36)`: the list opens without the room's
/// 0x3C-frame wait (0x827061D8), and Go Skate! sets the mode at once while the model still loads (0x82706954 waits).
#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value, clippy::type_complexity)]
fn run(
    (mut fp, mut ui, mut mode, mut cheats): (ResMut<FreePlay>, ResMut<FreePlayUi>, ResMut<GameMode>, ResMut<Cheats>),
    career: Res<super::glue::Career>,
    (mut models, mut customiser, parts): (
        ResMut<crate::custom_models::CustomModels>,
        ResMut<crate::customiser::Customiser>,
        Res<crate::customiser_parts::Parts>,
    ),
    mut menu: ResMut<crate::graphics_menu::Menu>,
    (keys, nav): (Res<ButtonInput<KeyCode>>, Res<crate::customiser::Navigation>),
    mut screens: Option<ResMut<crate::apt_screen::Screens>>,
    mut sounds: MessageWriter<crate::skate_audio::FrontEndSoundRequest>,
    (mut time, mut input): (ResMut<Time<Virtual>>, ResMut<crate::input::ControllerInput>),
    crossbar: Option<Res<crate::core_menu::Crossbar>>,
) {
    let ui = &mut *ui;
    let settings = career.settings.clone();
    let mut play = |fx: Vec<String>| {
        sounds.write_batch(fx.iter().map(|k| crate::skate_audio::FrontEndSoundRequest(crate::core_menu_runtime::fe_sound_id(k))));
    };
    match fp.request.take() {
        Some(Request::Resume) => {
            let switch = resume_career(&mut fp, &mut cheats);
            *mode = switch.mode;
            menu.show_hud(switch.hud);
            ui.wardrobe.wear(None, &mut models, &mut customiser, &parts, &settings);
            info!("Free Play: Resume Career");
        }
        // The crossbar closes first (0x8261AF30); the list opens once its outro is done.
        Some(Request::Open) if crossbar.as_ref().is_some_and(|c| c.runtime.is_some()) => fp.request = Some(Request::Open),
        Some(Request::Open) => {
            let Some(state) = career.state.as_ref() else { return };
            let team = read_team(&settings, career.story_teammates(*mode));
            let (entries, at) = list(&team, &state.data, &career.store, &career.built);
            let opened = screens.as_mut().ok_or_else(|| "no screens".to_owned()).and_then(|s| {
                open_list(s.layer(crate::apt_screen::CAREER), &entries, &team, &state.data, -1)
            });
            match opened {
                Ok((calls, fx)) => {
                    play(fx);
                    ui.before = fp.skater.clone();
                    let at = reported(&calls).0.unwrap_or(at);
                    if let Some(Entry::Skater(pick)) = entries.get(at) {
                        ui.wardrobe.wear(Some(pick), &mut models, &mut customiser, &parts, &settings);
                    }
                    ui.screen = Some(Screen::List { entries, at });
                    time.pause();
                }
                // The build before: Go Skate! at once with the skater on, the settings as they are.
                Err(e) => {
                    warn!("Free Play: the skater list did not open ({e}); Go Skate! with the current skater");
                    let (values, pick) = (fp.settings, fp.skater.clone().unwrap_or(Pick::You));
                    let switch = go_skate(&mut fp, &values, pick);
                    *mode = switch.mode;
                    menu.show_hud(switch.hud);
                }
            }
        }
        None => {}
    }
    let Some(screen) = ui.screen.take() else { return };
    let Some(layer) = screens.as_mut().map(|s| s.layer(crate::apt_screen::CAREER)) else { return };
    // The room, the pose and the framing show while a Free Play screen is up; the world holds still under it.
    customiser.room = true;
    input.career = true;
    if !time.is_paused() {
        time.pause();
    }
    let x = keys.just_pressed(KeyCode::KeyX) || nav.pressed & 0x4000 != 0;
    let down: Vec<Key> = [
        (nav.pressed & 1 != 0, Key::Up),
        (nav.pressed & 2 != 0, Key::Down),
        (nav.pressed & 4 != 0, Key::Left),
        (nav.pressed & 8 != 0, Key::Right),
        (keys.just_pressed(KeyCode::Enter) || nav.pressed & 0x1000 != 0, Key::Accept),
        (keys.just_pressed(KeyCode::Backspace) || nav.pressed & 0x2000 != 0, Key::Back),
    ]
    .into_iter()
    .filter_map(|(pressed, key)| pressed.then_some(key))
    .collect();
    let Some(d) = career.state.as_ref().map(|s| s.data.clone()) else {
        close(layer, &mut customiser, &mut time, &mut input);
        return;
    };
    match screen {
        Screen::List { entries, mut at } => {
            // FlowMessage 0x8A: Settings (FE slot 0x22); the list's rows and highlight wait (SpawnSkater +0x45).
            if x {
                match open_settings(layer, &fp.settings) {
                    Ok(fx) => {
                        play(fx);
                        ui.screen = Some(Screen::Settings { entries, at, row: 0, values: fp.settings });
                    }
                    Err(e) => {
                        warn!("Free Play: Settings did not open ({e})");
                        ui.screen = Some(Screen::List { entries, at });
                    }
                }
                return;
            }
            // FlowMessage 0x8C: back to where the list opened from, unchanged.
            if down.contains(&Key::Back) {
                ui.screen = Some(Screen::List { entries, at });
                ui.back(&mut models, &mut customiser, &parts, &settings);
                close(layer, &mut customiser, &mut time, &mut input);
                return;
            }
            let Some(movie) = layer.get(MOVIE) else {
                ui.back(&mut models, &mut customiser, &parts, &settings);
                close(layer, &mut customiser, &mut time, &mut input);
                return;
            };
            let mut chosen = None;
            for key in down.iter().copied().filter(|k| matches!(k, Key::Up | Key::Down | Key::Accept)) {
                if let Err(e) = movie.input(key) {
                    error!("Free Play list: {e}");
                }
                let calls = movie.take_calls();
                let (hilight, select) = reported(&calls);
                // FlowMessage 0x8D: the new highlight's skater goes on (0x82705F9C).
                if let Some(h) = hilight.filter(|h| *h != at) {
                    at = h;
                    if let Some(Entry::Skater(pick)) = entries.get(at) {
                        ui.wardrobe.wear(Some(pick), &mut models, &mut customiser, &parts, &settings);
                    }
                }
                if let Some(Entry::Skater(pick)) = select.and_then(|s| entries.get(s)) {
                    chosen = Some(pick.clone());
                    break;
                }
            }
            play(std::mem::take(&mut movie.bindings.sounds));
            match chosen {
                // FlowMessage 0x89: Go Skate! (0x82706938 -> 0x82706B40).
                Some(pick) => {
                    ui.wardrobe.wear(Some(&pick), &mut models, &mut customiser, &parts, &settings);
                    let values = fp.settings;
                    let switch = go_skate(&mut fp, &values, pick);
                    *mode = switch.mode;
                    menu.show_hud(switch.hud);
                    ui.before = None;
                    info!("Free Play: Go Skate! as {:?}", fp.skater);
                    close(layer, &mut customiser, &mut time, &mut input);
                }
                None => ui.screen = Some(Screen::List { entries, at }),
            }
        }
        Screen::Settings { entries, at, mut row, mut values } => {
            for key in down {
                match settings_key(&mut row, &mut values, key) {
                    SettingsKey::Refresh { sound, state } => {
                        play(sound.into_iter().map(str::to_owned).collect());
                        if let Some(movie) = layer.get(MOVIE) {
                            for (k, v) in settings_answers(row, &values) {
                                movie.answer(k, v);
                            }
                            if let Err(e) = movie.call("SetState", &[json!(state)]) {
                                error!("Free Play Settings: {e}");
                            }
                            play(std::mem::take(&mut movie.bindings.sounds));
                        }
                    }
                    // 0x8260A704: the values go to Free Play (W), core_b_button, FlowMessage 0x8B: the list again.
                    SettingsKey::Close => {
                        fp.settings = Settings { traffic: stored(values.traffic), pedestrians: stored(values.pedestrians), ai_skaters: values.ai_skaters };
                        play(vec!["core_b_button".to_owned()]);
                        let team = read_team(&settings, career.story_teammates(*mode));
                        match open_list(layer, &entries, &team, &d, at as i64) {
                            Ok((_, fx)) => {
                                play(fx);
                                ui.screen = Some(Screen::List { entries, at });
                            }
                            Err(e) => {
                                warn!("Free Play: the skater list did not open again ({e})");
                                ui.back(&mut models, &mut customiser, &parts, &settings);
                                close(layer, &mut customiser, &mut time, &mut input);
                            }
                        }
                        return;
                    }
                    SettingsKey::Ignored => {}
                }
            }
            ui.screen = Some(Screen::Settings { entries, at, row, values });
        }
    }
}

/// Review 11-07: Resume Career's HUD override (Some(true), 0x825DA2A0) ends on the frame an online session or Party Play
/// starts, so their HUD follows Game Settings' HUD option. INFERRED: 0x825DA2A0's flag is the career's.
pub(crate) fn hud_after(shown: Option<bool>, was_away: bool, away: bool) -> Option<bool> {
    if away && !was_away { None } else { shown }
}

/// The override ends on the frame an online session or Party Play starts ([`hud_after`]).
#[allow(clippy::needless_pass_by_value)]
fn end_hud_override(
    net: Res<crate::multiplayer::Multiplayer>,
    party: Res<crate::party_play::PartyPlay>,
    menu: Option<ResMut<crate::graphics_menu::Menu>>,
    mut was: Local<bool>,
) {
    let away = net.active() || party.active;
    if let Some(mut menu) = menu {
        let shown = menu.hud_override();
        let after = hud_after(shown, *was, away);
        if after != shown {
            menu.show_hud(after);
        }
    }
    *was = away;
}

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, end_hud_override);
    app.init_resource::<FreePlayUi>().add_systems(
        Update,
        run.before(crate::apt_screen::render).run_if(|fp: Res<FreePlay>, ui: Res<FreePlayUi>| fp.request.is_some() || ui.is_open()),
    );
}

#[cfg(test)]
mod tests {
    /// Review 11-07: the career's HUD override ends when an online session or Party Play starts; staying or coming back
    /// changes nothing.
    #[test]
    fn the_careers_hud_override_ends_in_online_and_party_play() {
        assert_eq!(super::hud_after(Some(true), false, true), None, "entering online or Party Play");
        assert_eq!(super::hud_after(Some(true), false, false), Some(true), "still in the career");
        assert_eq!(super::hud_after(None, true, false), None, "back");
    }

    use super::super::data::Character;
    use super::*;
    use crate::custom_models::CustomModels;

    fn character(key: &str, name: &str, category: &str) -> Character {
        Character { key: key.into(), recipe: key.into(), name: name.into(), category: category.into(), unlock: key.into() }
    }

    fn team(teammates: &[&str]) -> Team {
        Team {
            version: 1,
            name: "Team".into(),
            logo: String::new(),
            boss: "Boss".into(),
            teammates: teammates.iter().map(|t| (*t).to_owned()).collect(),
            active: 0,
        }
    }

    fn data(characters: Vec<Character>) -> CareerData {
        CareerData { characters, all_characters_key: "all_characters_unlock".into(), ..CareerData::default() }
    }

    fn picks(entries: &[Entry]) -> Vec<Pick> {
        entries.iter().filter_map(|e| if let Entry::Skater(p) = e { Some(p.clone()) } else { None }).collect()
    }

    fn roster(key: &str) -> Pick {
        Pick::Roster(key.into())
    }

    #[test]
    fn the_bars_and_labels() {
        let cases = [
            (0.0, 0, "NO_TRAFFIC", "NO_PEDS"),
            (0.1, 1, "LOW_TRAFFIC", "LOW_PEDS"),
            (0.2, 2, "LOW_TRAFFIC", "LOW_PEDS"),
            (0.3, 3, "MEDIUM_TRAFFIC", "MEDIUM_PEDS"),
            (0.6, 6, "HIGH_TRAFFIC", "MEDIUM_PEDS"),
            (0.7, 7, "HIGH_TRAFFIC", "HIGH_PEDS"),
            (1.0, 10, "HIGH_TRAFFIC", "HIGH_PEDS"),
        ];
        for (v, n, traffic, peds) in cases {
            assert_eq!(bars(v), n, "{v}");
            assert_eq!(traffic_label(n), format!("ID_FREESKATEOPTION_{traffic}"), "{v}");
            assert_eq!(peds_label(n), format!("ID_FREESKATEOPTION_{peds}"), "{v}");
        }
        assert_eq!(stored(0.05), 0.0);
        assert_eq!(stored(0.1), 0.1);
        assert_eq!(Settings::default(), Settings { traffic: 1.0, pedestrians: 1.0, ai_skaters: true });
    }

    #[test]
    fn the_list_order_leaves_empty_categories_out_and_highlights_you() {
        let d = data(vec![
            character("rob_dyrdek", "ID_COMMON_ROB_DYRDEK", "pro"),
            character("danny_way", "ID_COMMON_DANNY_WAY", "pro"),
            character("reda", "ID_COMMON_REDA", "other"),
        ]);
        let mut store = Store::default();
        store.unlock(1, "rob_dyrdek");
        store.unlock(1, "reda");
        let (entries, at) = list(&team(&["Ann", "Bo"]), &d, &store, &super::super::stage::Built::everything());
        assert_eq!(
            entries,
            vec![
                Entry::Header(YOU_HEADER),
                Entry::Skater(Pick::You),
                Entry::Header(TEAMMATES_HEADER),
                Entry::Skater(Pick::Member(1)),
                Entry::Skater(Pick::Member(2)),
                Entry::Header(PRO_HEADER),
                Entry::Skater(roster("rob_dyrdek")),
                Entry::Header(OTHER_HEADER),
                Entry::Skater(roster("reda")),
            ]
        );
        assert_eq!(entries[at], Entry::Skater(Pick::You));

        // No teammates and no pro unlocked: both headers go.
        let (entries, at) = list(&team(&[]), &d, &Store::default(), &super::super::stage::Built::everything());
        assert_eq!(entries, vec![Entry::Header(YOU_HEADER), Entry::Skater(Pick::You)]);
        assert_eq!(at, 1);
    }

    /// I9 (review 11-07; spec 8): under a staged build Earn It still lists a character whose every reward site is a row
    /// the build hides (stage.rs Built::item_open_early): Rob Dyrdek, earned only in ftl_univ_01, which stage 1 does not
    /// build. One earned in a built row stays locked until it is earned; a full build opens nothing early.
    #[test]
    fn a_character_only_a_later_stage_earns_is_listed_early() {
        use super::super::data::{Reward, Row};
        use super::super::stage::Built;
        let mut d = data(vec![character("rob_dyrdek", "ID_COMMON_ROB_DYRDEK", "pro"), character("giovanni_reda", "ID_COMMON_REDA", "other")]);
        for (reward, row) in [("rob_dyrdek", "ftl_univ_01"), ("giovanni_reda", "ftl_univ_03")] {
            let r = Reward { category: 1, item: reward.into(), title: String::new(), description: String::new(), icon: String::new(), raw: Vec::new() };
            d.rewards.insert(reward.into(), r);
            d.reward_sites.insert(reward.into(), vec![format!("row:{row}")]);
            d.rows.insert(row.into(), Row { world: "dist_university".into(), ..Row::default() });
        }
        let (entries, _) = list(&team(&[]), &d, &Store::default(), &Built::stage_1());
        assert_eq!(picks(&entries), vec![Pick::You, roster("rob_dyrdek")], "Reda waits for Shingo's Turn");
        let (entries, _) = list(&team(&[]), &d, &Store::default(), &Built::everything());
        assert_eq!(picks(&entries), vec![Pick::You]);
    }

    #[test]
    fn a_locked_pro_is_not_listed_and_everything_lists_all_41() {
        // The real roster's split: 32 pros, 9 others (freeplay 3.3).
        let roster: Vec<Character> =
            (0..41).map(|i| character(&format!("c{i}"), &format!("ID_C{i}"), if i < 32 { "pro" } else { "other" })).collect();
        let d = data(roster);
        let mut store = Store::default();
        store.unlock(1, "c3");
        let (entries, _) = list(&team(&[]), &d, &store, &super::super::stage::Built::everything());
        assert_eq!(picks(&entries), vec![Pick::You, Pick::Roster("c3".into())], "locked characters are left out, not greyed");

        store.set_everything(true);
        let (entries, _) = list(&team(&[]), &d, &store, &super::super::stage::Built::everything());
        assert_eq!(picks(&entries).len(), 1 + 41);

        let mut store = Store::default();
        store.unlock(1, "all_characters_unlock");
        let (entries, _) = list(&team(&[]), &d, &store, &super::super::stage::Built::everything());
        assert_eq!(picks(&entries).len(), 1 + 41, "the all-characters key lists them too");
    }

    /// Each provider sorts its rows (populate's flag, 0x825588A0 passes 1): teammates by name (0x8255A160), pros and
    /// others by their shown name (0x82558C90), both through 0x82AE8A10's case-folding compare.
    #[test]
    fn each_category_sorts_by_its_shown_name() {
        assert_eq!(retail_cmp("abc", "ABD"), Ordering::Less, "case folds");
        assert_eq!(retail_cmp("Rob", "rob"), Ordering::Equal);
        assert_eq!(retail_cmp("Rob", "Rob Dyrdek"), Ordering::Less, "the shorter one first");
        assert_eq!(retail_cmp("B", "_"), Ordering::Less, "a letter is not folded against a sign: 'B' < '_'");
        let mut d = data(vec![
            character("rob_dyrdek", "ID_COMMON_ROB_DYRDEK", "pro"),
            character("danny_way", "ID_COMMON_DANNY_WAY", "pro"),
            character("andrew_reynolds", "ID_COMMON_ANDREW_REYNOLDS", "pro"),
            character("steak", "ID_COMMON_STEAK", "other"),
            character("dem_bones", "ID_COMMON_DEM_BONES", "other"),
        ]);
        d.strings = [
            ("ID_COMMON_ROB_DYRDEK", "Rob Dyrdek"),
            ("ID_COMMON_DANNY_WAY", "Danny Way"),
            ("ID_COMMON_ANDREW_REYNOLDS", "andrew Reynolds"),
            ("ID_COMMON_STEAK", "Meat Man"),
            ("ID_COMMON_DEM_BONES", "Dem Bones"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let mut store = Store::default();
        store.set_everything(true);
        let (entries, _) = list(&team(&["zed", "Amy", "bob"]), &d, &store, &super::super::stage::Built::everything());
        assert_eq!(
            picks(&entries),
            vec![
                Pick::You,
                Pick::Member(2),
                Pick::Member(3),
                Pick::Member(1),
                roster("andrew_reynolds"),
                roster("danny_way"),
                roster("rob_dyrdek"),
                roster("dem_bones"),
                roster("steak"),
            ]
        );
    }

    /// GetSkatersData (0x825B8FE8): the count, the names (headers as their id; You and teammates literal through "#%s",
    /// roster characters by their name id), isHeader, and isSpawned (all false: the check icon is SkateWith's only).
    #[test]
    fn the_list_answers_get_skaters_data() {
        let d = data(vec![character("reda", "ID_COMMON_REDA", "other")]);
        let mut store = Store::default();
        store.unlock(1, "reda");
        let t = team(&["Ann"]);
        let (entries, _) = list(&t, &d, &store, &super::super::stage::Built::everything());
        let lit = crate::apt_text::literal;
        assert_eq!(
            skaters_data(&entries, &t, &d),
            json!([
                6,
                [YOU_HEADER, lit("Boss"), TEAMMATES_HEADER, lit("Ann"), OTHER_HEADER, "ID_COMMON_REDA"],
                [true, false, true, false, true, false],
                [false, false, false, false, false, false]
            ])
        );
    }

    #[test]
    fn go_skate_keeps_the_stored_settings_and_exits_the_career_with_no_world_load() {
        let mut fp = FreePlay::default();
        let screen = Settings { traffic: 0.05, pedestrians: 0.5, ai_skaters: false };
        let switch = go_skate(&mut fp, &screen, roster("rob_dyrdek"));
        assert_eq!(
            switch,
            Switch { mode: GameMode::ProfileFreeSkate, skater: Some(roster("rob_dyrdek")), hud: None, mode_exit: true }
        );
        assert_eq!(fp.settings, Settings { traffic: 0.0, pedestrians: 0.5, ai_skaters: false });
        assert_eq!(fp.skater, Some(roster("rob_dyrdek")));
    }

    #[test]
    fn resume_career_turns_the_hud_on_brings_the_career_skater_back_and_clears_the_cheats() {
        let mut fp = FreePlay::default();
        go_skate(&mut fp, &Settings { traffic: 0.4, ..Settings::default() }, roster("reda"));
        let mut cheats = Cheats { zombie: true, mini: true, hover: true };
        let switch = resume_career(&mut fp, &mut cheats);
        assert_eq!(switch, Switch { mode: GameMode::SinglePlayer, skater: None, hud: Some(true), mode_exit: false });
        assert_eq!(cheats, Cheats::default());
        assert_eq!(fp.skater, None);
        assert_eq!(fp.settings.traffic, 0.4, "the settings stay for the session");
    }

    /// freeplay2 Q2: Go Skate! shows the HUD by the saved option, Resume Career shows it even when the option is Off,
    /// and neither writes the option (0x825DA2A0's callers); the option's own toggle (0x8260C8D0) applies again.
    #[test]
    fn the_hud_follows_the_option_in_free_play_and_is_on_after_resume() {
        let mut menu = crate::graphics_menu::test_menu();
        menu.choose(crate::graphics_menu::Setting::Hud, 0);
        let mut fp = FreePlay::default();
        menu.show_hud(go_skate(&mut fp, &Settings::default(), Pick::You).hud);
        assert!(!menu.hud_visible(), "Free Play follows the option (Off)");
        menu.show_hud(resume_career(&mut fp, &mut Cheats::default()).hud);
        assert!(menu.hud_visible(), "Resume Career turns the HUD on");
        assert!(!menu.hud_option(), "without writing the option");
        menu.choose(crate::graphics_menu::Setting::Hud, 0);
        assert!(!menu.hud_visible(), "the option's toggle applies at once");
    }

    #[test]
    fn density_is_the_traffic_setting_only_in_free_play() {
        let s = Settings { traffic: 0.5, ..Settings::default() };
        assert_eq!(density(GameMode::ProfileFreeSkate, &s), 0.5);
        assert_eq!(density(GameMode::SinglePlayer, &s), 1.0);
        assert_eq!(density(GameMode::OnlineFreeSkate, &s), 1.0);
    }

    /// The exe's own Settings sounds (0x825DFAF0's ids at 0x8260A50C / 0x8260A55C / 0x8260A74C) are these fe records.
    #[test]
    fn the_settings_sounds_are_the_fe_records() {
        use crate::core_menu_runtime::fe_sound_id;
        assert_eq!(fe_sound_id("core_nav_down"), 0x7F97_5D2B_6425_9AC2);
        assert_eq!(fe_sound_id("core_nav_up"), 0x73D7_CC18_FE21_DBE9);
        assert_eq!(fe_sound_id("core_b_button"), 0x4D92_7CD6_4CC8_B818);
    }

    /// 0x8260A4E8: Down / Up move the row (wrapping 0..2) with core_nav_down / core_nav_up and SetState(999); Right /
    /// Left step 0.1 (to 1.0 at most; under 0.09 is 0) and SetState(row); A.I. Skaters toggles either way; B closes.
    #[test]
    fn the_settings_screen_keys_follow_0x8260a4e8() {
        let (mut row, mut v) = (0, Settings::default());
        assert_eq!(settings_key(&mut row, &mut v, Key::Up), SettingsKey::Refresh { sound: Some("core_nav_up"), state: 999 });
        assert_eq!(row, 2, "up from the top wraps");
        assert_eq!(settings_key(&mut row, &mut v, Key::Down), SettingsKey::Refresh { sound: Some("core_nav_down"), state: 999 });
        assert_eq!(row, 0, "down from the bottom wraps");
        assert_eq!(settings_key(&mut row, &mut v, Key::Right), SettingsKey::Refresh { sound: None, state: 0 });
        assert_eq!(v.traffic, 1.0, "capped");
        for _ in 0..10 {
            settings_key(&mut row, &mut v, Key::Left);
        }
        assert_eq!((v.traffic, bars(v.traffic)), (0.0, 0), "the last step lands under 0.09: 0");
        settings_key(&mut row, &mut v, Key::Right);
        assert_eq!(bars(v.traffic), 1);
        settings_key(&mut row, &mut v, Key::Down);
        assert_eq!(settings_key(&mut row, &mut v, Key::Left), SettingsKey::Refresh { sound: None, state: 1 });
        assert_eq!(bars(v.pedestrians), 9);
        settings_key(&mut row, &mut v, Key::Down);
        assert_eq!(settings_key(&mut row, &mut v, Key::Left), SettingsKey::Refresh { sound: None, state: 2 });
        assert!(!v.ai_skaters);
        settings_key(&mut row, &mut v, Key::Right);
        assert!(v.ai_skaters, "both directions toggle");
        assert_eq!(settings_key(&mut row, &mut v, Key::Accept), SettingsKey::Ignored);
        assert_eq!(settings_key(&mut row, &mut v, Key::Back), SettingsKey::Close);
    }

    /// The list movie's menu picker reports its highlight and its A with the row index (args 1).
    #[test]
    fn the_list_reads_the_menu_pickers_reports() {
        let call = |name: &str, at: i64| (name.to_owned(), vec![json!(0), json!(at), json!("#x")]);
        let calls = vec![call("Game.OnMenuHilight", 1), call("Game.OnMenuHilight", 3), ("Audio.PlaySound".into(), vec![])];
        assert_eq!(reported(&calls), (Some(3), None));
        assert_eq!(reported(&[call("Game.OnMenuSelect", 4)]), (None, Some(4)));
    }

    fn customiser(parts: &crate::customiser_parts::Parts, settings: &Path) -> crate::customiser::Customiser {
        let mut customiser = crate::customiser::Customiser::for_test(parts, Vec::new(), "male");
        customiser.set_profile_path(crate::team_data::look_path(settings, 0));
        customiser.open = false;
        customiser
    }

    fn parts() -> crate::customiser_parts::Parts {
        let mut parts = crate::customiser_parts::Parts::default();
        parts.library.defaults.insert("male".into(), json!({"gender": "male", "selections": {}}));
        parts
    }

    fn settings_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("s3career-freeplay-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// freeplay 2.5 0x8D / freeplay_skater_swap Q2-Q5: the highlighted pro goes on through its native roster entry,
    /// never saved; the career skater's model is captured once and comes back on B, You and Resume Career.
    #[test]
    fn a_highlight_wears_the_pro_without_saving_and_the_career_skater_comes_back() {
        let dir = settings_dir("pro");
        let parts = parts();
        let mut c = customiser(&parts, &dir);
        let mut models = CustomModels::with_native("e_rob", "rob_dyrdek");
        models.active = Some("mine".into());
        let mut w = Wardrobe::default();
        w.wear(Some(&roster("rob_dyrdek")), &mut models, &mut c, &parts, &dir);
        assert_eq!(models.requested(), Some(Some("e_rob".into())));
        assert!(models.transient(), "a preview, not the saved selection");
        models.active = Some("e_rob".into());
        w.wear(Some(&roster("danny_way")), &mut models, &mut c, &parts, &dir);
        assert_eq!(models.requested(), Some(Some("e_rob".into())), "no roster entry: the shown skater stays");
        w.wear(None, &mut models, &mut c, &parts, &dir);
        assert_eq!(models.requested(), Some(Some("mine".into())), "the career skater's model, captured before");
        assert_eq!(w.worn(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A teammate goes on as their look on the stock skater (team_select::Swap), the profile comes back after.
    #[test]
    fn a_teammate_wears_their_look_and_the_profile_comes_back() {
        let dir = settings_dir("member");
        crate::team_data::write_look(&dir, 2, &json!({"gender": "male", "selections": {}, "n": 2})).unwrap();
        let parts = parts();
        let mut c = customiser(&parts, &dir);
        let mut models = CustomModels::default();
        models.active = Some("mine".into());
        let mut w = Wardrobe::default();
        w.wear(Some(&Pick::Member(2)), &mut models, &mut c, &parts, &dir);
        assert_eq!(c.profile_path(), crate::team_data::look_path(&dir, 2));
        assert_eq!(models.requested(), Some(None), "the teammate's look on the stock skater");
        models.active = None;
        w.wear(Some(&Pick::You), &mut models, &mut c, &parts, &dir);
        assert_eq!(c.profile_path(), crate::team_data::look_path(&dir, 0), "the player's profile back");
        assert_eq!(models.requested(), Some(Some("mine".into())));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The restore is captured once per Free Play session: a second Go Skate! (item 28) still brings the career
    /// skater back on Resume Career.
    #[test]
    fn two_go_skates_still_restore_the_career_skater() {
        let dir = settings_dir("twice");
        let parts = parts();
        let mut c = customiser(&parts, &dir);
        let mut models = CustomModels::with_native("e_reda", "reda");
        let mut w = Wardrobe::default();
        let mut fp = FreePlay::default();
        w.wear(Some(&roster("reda")), &mut models, &mut c, &parts, &dir);
        go_skate(&mut fp, &Settings::default(), roster("reda"));
        models.active = Some("e_reda".into());
        w.wear(Some(&Pick::Member(1)), &mut models, &mut c, &parts, &dir);
        go_skate(&mut fp, &Settings::default(), Pick::Member(1));
        models.active = None;
        resume_career(&mut fp, &mut Cheats::default());
        w.wear(None, &mut models, &mut c, &parts, &dir);
        assert_eq!(models.requested(), Some(None), "the career skater wore no model");
        assert_eq!(c.profile_path(), crate::team_data::look_path(&dir, 0));
        assert_eq!(w.worn(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Review Focus 4: five Go Skate! / Resume Career rounds with a Free Play cheat on: the cheats are off after each
    /// Resume Career, the career skater is back each time, nothing of Free Play is left, and the HUD option is never
    /// written. I11 (review 11-07): the career's side of each switch too, as the systems take it (the mode word through
    /// mode::career_runs into glue::mode_edge): Go Skate! sends ModeExit and hides the row's marker, no world load or move
    /// comes, and Resume Career brings the marker back in place with the career's place unchanged.
    #[test]
    fn free_play_round_trips_leave_nothing_behind() {
        use super::super::core::{CareerState, Ready};
        use super::super::data::{Locator, Row};
        use super::super::glue::{Career, markers, mode_edge};
        use super::super::mode::career_runs;
        let world = Some("dist_university");
        let mut d = CareerData::default();
        let row = Row { world: "dist_university".into(), location: "l".into(), global: super::super::signup::SIGNUP, indicator: "follow".into(), ..Row::default() };
        d.rows.insert("ftl_univ_02".into(), row);
        d.locators.insert("l".into(), Locator { map: String::new(), matrix: [[0.0; 4]; 4], slots: Vec::new() });
        let mut career = Career::open(None, &settings_dir("rounds-career"));
        let mut state = CareerState::new(std::sync::Arc::new(d));
        state.rules.active.push("ftl_univ_02".into());
        career.state = Some(state);
        assert!(!mode_edge(&mut career, true));
        let place = career.state.as_ref().unwrap().place.clone();
        let dir = settings_dir("rounds");
        let parts = parts();
        let mut c = customiser(&parts, &dir);
        let mut models = CustomModels::with_native("e_rob", "rob_dyrdek");
        let mut menu = crate::graphics_menu::test_menu();
        let option = menu.hud_option();
        let mut fp = FreePlay::default();
        let mut cheats = Cheats::default();
        let mut store = Store::default();
        let mut w = Wardrobe::default();
        for round in 0..5 {
            let pick = if round % 2 == 0 { roster("rob_dyrdek") } else { Pick::Member(1) };
            w.wear(Some(&pick), &mut models, &mut c, &parts, &dir);
            let switch = go_skate(&mut fp, &Settings::default(), pick);
            menu.show_hud(switch.hud);
            assert!(mode_edge(&mut career, career_runs(true, switch.mode, false, false, world)), "round {round}: ModeExit");
            assert!(markers(&career, world, false).is_empty(), "round {round}: no marker in Free Play");
            assert!(career.core.next(&Ready::default(), career.state.as_mut().unwrap()).is_none(), "round {round}: no world load or move");
            super::super::cheats::enter("zombie", GameMode::ProfileFreeSkate, &mut cheats, &mut store, |_| panic!("saved"));
            assert!(cheats.zombie);
            let switch = resume_career(&mut fp, &mut cheats);
            menu.show_hud(switch.hud);
            assert!(!mode_edge(&mut career, career_runs(true, switch.mode, false, false, world)));
            assert_eq!(markers(&career, world, false).len(), 1, "round {round}: the marker back in place");
            assert_eq!(career.state.as_ref().unwrap().place, place, "round {round}: no move");
            w.wear(None, &mut models, &mut c, &parts, &dir);
            models.active = None;
            assert_eq!(cheats, Cheats::default(), "round {round}");
            assert_eq!((fp.skater.clone(), w.worn()), (None, None));
            assert_eq!(models.requested(), Some(None), "round {round}: the career skater (no model)");
            assert_eq!(c.profile_path(), crate::team_data::look_path(&dir, 0));
            assert_eq!(menu.hud_option(), option, "the option is never written");
            assert!(menu.hud_visible());
        }
        assert_eq!(store, Store::default());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A relaunch from Free Play starts in the career with the career skater: nothing of Free Play is saved (freeplay2
    /// Q3), so a new launch has the defaults.
    #[test]
    fn a_relaunch_from_free_play_starts_in_the_career_with_the_career_skater() {
        assert_eq!(GameMode::default(), GameMode::SinglePlayer);
        assert_eq!(FreePlay::default(), FreePlay { settings: Settings::default(), skater: None, request: None });
        assert_eq!(Wardrobe::default().worn(), None);
    }

    /// B on the list (0x8C, freeplay 2.5-2.6) leaves the career as it was: the highlighted skater comes off, the screen
    /// closes, and nothing here writes the mode word.
    #[test]
    fn b_returns_to_the_career_unchanged() {
        let dir = settings_dir("back");
        let parts = parts();
        let mut c = customiser(&parts, &dir);
        let mut models = CustomModels::with_native("e_rob", "rob_dyrdek");
        models.active = Some("mine".into());
        let mut ui = FreePlayUi { screen: Some(Screen::List { entries: Vec::new(), at: 1 }), ..FreePlayUi::default() };
        ui.wardrobe.wear(Some(&roster("rob_dyrdek")), &mut models, &mut c, &parts, &dir);
        models.active = Some("e_rob".into());
        ui.back(&mut models, &mut c, &parts, &dir);
        assert!(!ui.is_open());
        assert_eq!(ui.wardrobe.worn(), None);
        assert_eq!(models.requested(), Some(Some("mine".into())), "the career skater's model again");

        // Opened from Free Play (item 28): B keeps the Free Play skater.
        let mut ui = FreePlayUi { screen: Some(Screen::List { entries: Vec::new(), at: 1 }), before: Some(roster("rob_dyrdek")), ..FreePlayUi::default() };
        ui.wardrobe.wear(Some(&roster("rob_dyrdek")), &mut models, &mut c, &parts, &dir);
        ui.wardrobe.wear(Some(&Pick::Member(1)), &mut models, &mut c, &parts, &dir);
        ui.back(&mut models, &mut c, &parts, &dir);
        assert_eq!(ui.wardrobe.worn(), Some(&roster("rob_dyrdek")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The real movies (SKATE3_CAREER_DIR): spawnskater in mode 200 asks for its mode, list and last highlight, its
    /// menu picker reports the highlight (skipping headers) and the A; freeskate_options asks for its row and values.
    /// Every getter asked is answered.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_free_play_movies_ask_what_the_port_answers() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap()).join("screens/runtime");
        let d = data(vec![character("reda", "ID_COMMON_REDA", "other")]);
        let mut store = Store::default();
        store.unlock(1, "reda");
        let t = team(&["Ann"]);
        let (entries, _) = list(&t, &d, &store, &super::super::stage::Built::everything());
        let getter = |k: &&String| k.contains(".Get") || k.contains(".Is") || k.contains(".Can") || k.contains(".Are");
        let check = |screen: &mut crate::apt_screen::Screen, answers: &[(&str, Json)], calls: &[(String, Vec<Json>)]| {
            for (key, _) in answers {
                assert!(calls.iter().any(|(c, _)| c == key), "{key} was never asked");
            }
            let unanswered: Vec<&String> = screen.bindings.unanswered.iter().filter(getter).collect();
            assert!(unanswered.is_empty(), "unanswered: {unanswered:?}");
        };

        let answers = list_answers(&entries, &t, &d, -1);
        let mut screen = crate::apt_screen::Screen::load(&root.join("spawnskater.json"), &answers).unwrap();
        screen.play("intro").unwrap();
        screen.call("SetState", &[json!(1)]).unwrap();
        let calls = screen.take_calls();
        check(&mut screen, &answers[..], &calls[..]);
        assert_eq!(reported(&calls), (Some(1), None), "a fresh open highlights You");
        screen.input(Key::Down).unwrap();
        assert_eq!(reported(&screen.take_calls()), (Some(3), None), "the picker skips the Teammates header");
        screen.input(Key::Accept).unwrap();
        assert_eq!(reported(&screen.take_calls()), (None, Some(3)));
        // Back from Settings: the kept row is highlighted again.
        let answers = list_answers(&entries, &t, &d, 5);
        let mut screen = crate::apt_screen::Screen::load(&root.join("spawnskater.json"), &answers).unwrap();
        screen.play("intro").unwrap();
        screen.call("SetState", &[json!(1)]).unwrap();
        assert_eq!(reported(&screen.take_calls()).0, Some(5));

        let answers = settings_answers(1, &Settings { traffic: 0.3, pedestrians: 1.0, ai_skaters: false });
        let mut screen = crate::apt_screen::Screen::load(&root.join("freeskate_options.json"), &answers).unwrap();
        screen.play("intro").unwrap();
        screen.call("SetState", &[json!(999)]).unwrap();
        let calls = screen.take_calls();
        check(&mut screen, &answers[..], &calls[..]);
    }
}
