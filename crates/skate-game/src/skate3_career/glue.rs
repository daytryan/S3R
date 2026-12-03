//! The career in the game (plan Task 21): open the save at startup, run the career script and the post-challenge
//! sequence on a career world, write `place` on arrivals, count play time, autosave. Not tested in play.
//!
//! Steps that need a screen this build does not draw yet (the reward summary, milestone and teammate pages, popup 306,
//! the sign-up poster, a state's presentation group) are closed at once with a log line, so the career script keeps
//! its retail order; `Not retail (story mode stage 1 build: screens pending)`.

use std::path::{Path, PathBuf};

use bevy::prelude::*;

use super::core::{CareerState, Core, Ready, Step};
use super::data::CareerData;
use super::mode::{self, GameMode, ModeExit};
use super::progression::Effect;
use super::rules::{Changed, Level, Outcome};
use super::save::{self, Best, Start};
use super::signup;
use super::stage::{self, Built, Holder};
use super::unlocks::{self, Store};
use super::CareerGate;
use crate::map_transition::{MapTransition, Requester, WorldChanged};

/// The glue started a career row (an accepted poster, after the move to its start): the row's mode port
/// (`skate3_tutorial::port_of`) takes it and answers with [`ChallengeResult`].
#[derive(Message, Clone, Debug, PartialEq, Eq)]
pub struct StartRow {
    pub row: String,
    /// The start needed a world load first (spec 12.6: the lesson opens its load screen only then).
    pub loaded_world: bool,
}

/// What a mode port sends when a career row ends (Tasks 28-33).
#[derive(Message, Clone, Debug, PartialEq)]
pub struct ChallengeResult {
    pub row: String,
    pub outcome: Outcome,
    pub score: i64,
}

#[derive(Resource)]
pub struct Career {
    pub state: Option<CareerState>,
    pub core: Core,
    pub store: Store,
    pub built: Built,
    pub holder: Holder,
    pub settings: PathBuf,
    /// Why there is no state this session (a damaged save), if so.
    pub off: Option<String>,
    /// The screen the career waits on, and the answer popups.rs writes back.
    pub shown: Option<Shown>,
    pub answer: Option<usize>,
    /// `career_runs` last frame, to send `ModeExit` once when it turns false.
    running: bool,
    /// D4: an install whose career.json has no Coach Frank answer (`tutorial: null`): the boot asks it once, then
    /// [`coach_frank_answered`] begins the career.
    pub coach_frank: bool,
    /// Spec 11.4: a returning career's map-library `place`, to load at its own spawn.
    pub resume_map: Option<String>,
    /// A Challenge Map choice for the career (Task 29): the row and the option (0 Sign up, 1 Teleport).
    pub map_pick: Option<(String, usize)>,
    /// D7 / spec 9: the locator a career load is moving the player to (a teleport, a row's start), for the arrival's
    /// `place`.
    pub arriving: Option<String>,
    /// C2: the presentation group playing for the open `Step::Present` (present_run.rs).
    pub presenting: Option<super::present_run::PresentRun>,
    /// I8: a teleport popup's answer (Yes true), for teleport_run.rs.
    pub teleport_answer: Option<bool>,
    /// Spec 6.2 / SI3: the sign-up manager's prompt (prompt.rs draws it on the HUD's sign-up component).
    pub prompt: Option<super::prompt::SignUp>,
    /// N8 (review 11-08): a lesson's or Follow the Leader's Pause.DisablePauseMenuAndBackpack is in force (drive copies
    /// it from their runs each frame): the Start menu stays shut, as match_core's rows keep it (skate3_film.rs 1679).
    pub pause_disabled: bool,
}

impl Career {
    /// The career of a launch: the save's start (save.rs `start`) and the unlock store.
    #[must_use]
    pub fn open(data: Option<std::sync::Arc<CareerData>>, settings: &Path) -> Self {
        let mut career = Self {
            state: None,
            core: Core::default(),
            store: Store::default(),
            built: Built::stage_1(),
            holder: Holder::default(),
            settings: settings.to_owned(),
            off: None,
            shown: None,
            answer: None,
            running: false,
            coach_frank: false,
            resume_map: None,
            map_pick: None,
            arriving: None,
            presenting: None,
            teleport_answer: None,
            prompt: None,
            pause_disabled: false,
        };
        let Some(data) = data else { return career };
        // I10 (review 11-07): the record the boot's first_boot leaves (this runs before the boot does).
        let boot = crate::boot::settled_career(settings);
        let had_store = settings.join(unlocks::FILE).exists();
        career.store = match Store::load(settings) {
            Ok(store) => store,
            // Review 11-08: a damaged unlock store keeps the career off, as a damaged career save does (Start::Off).
            Err(why) => {
                warn!("Skate 3 career off this session: {}: {why}", unlocks::FILE);
                career.off = Some(why);
                return career;
            }
        };
        match save::start(&boot, save::load(settings)) {
            Start::New => {
                // The boot's opening runs first; the career roots when it finishes (Task 34).
                let mut state = CareerState::new(data);
                state.new_career = true;
                career.state = Some(state);
                if !had_store {
                    career.store = Store::reset(false);
                }
            }
            Start::Upgrade { tutorial } => {
                // D4 (`Not retail (user 10-20)`): the opening ran before the career existed. With no saved answer the
                // boot asks Coach Frank's question first ([`coach_frank_answered`] begins it).
                let mut state = CareerState::new(data.clone());
                match tutorial {
                    Some(tutorial) => start_world(&mut state, &mut career.core, tutorial),
                    None => career.coach_frank = true,
                }
                career.state = Some(state);
                if !had_store {
                    // B.6: an existing install keeps everything it sees today.
                    career.store = Store::reset(true);
                }
            }
            Start::Resume(s) => {
                career.state = Some(save::into_state(s, data));
                if !had_store {
                    career.store = Store::reset(true);
                }
            }
            Start::Off(why) => {
                warn!("Skate 3 career off this session: {why}");
                career.off = Some(why);
            }
        }
        career
    }

    /// The career runs (the last frame's `career_runs`): its Challenge Map lists show (Task 29).
    #[must_use]
    pub fn runs(&self) -> bool {
        self.running
    }

    /// The fe_locations the Challenge Map's Locations tab leaves out in the career and in its Free Play (`mode`; design
    /// spec 6.1, "unlocked locations only"): [`super::map::hidden_locations`]. None anywhere else: the tab as it was.
    #[must_use]
    pub fn hidden_locations(&self, mode: GameMode) -> Option<std::collections::BTreeSet<String>> {
        let state = self.state.as_ref().filter(|_| self.running || mode == GameMode::ProfileFreeSkate)?;
        Some(super::map::hidden_locations(&state.data, &self.store))
    }

    /// The teammates the Skate 3 story has unlocked, while it runs (the career, or its Free Play: `mode`): team views
    /// show the boss and these only (lead ruling SI2 11-08). None outside the story (career off, online, Party Play).
    #[must_use]
    pub fn story_teammates(&self, mode: GameMode) -> Option<usize> {
        let state = self.state.as_ref().filter(|_| self.running || mode == GameMode::ProfileFreeSkate)?;
        Some(state.teammates as usize)
    }

    /// Writes the career save and the unlock store (the autosave).
    pub fn save(&self) {
        let Some(state) = &self.state else { return };
        if let Err(e) = save::write(&self.settings, &save::from_state(state)) {
            warn!("Skate 3 career save: {e}");
        }
        if let Err(e) = self.store.write(&self.settings) {
            warn!("Skate 3 unlocks save: {e}");
        }
    }
}

/// A new career's start (spec 11.3): `rules.root`, then the first auto sign-up in the world Coach Frank's answer
/// picks (0x827cf960): `tut_sksc_01` in the school, else `ftl_univ_02`.
pub fn begin(state: &mut CareerState, core: &mut Core, tutorial: bool) {
    let d = state.data.clone();
    for fired in state.rules.root(&d) {
        state.runner.queue(fired);
    }
    core.set_auto_signup(if tutorial { "tut_sksc_01" } else { "ftl_univ_02" });
}

/// The launch map: the career's `place` when it has one, else `default`.
#[must_use]
pub fn launch_map(career: &Career, asset_root: &Path, default: Option<&Path>) -> Option<PathBuf> {
    career
        .state
        .as_ref()
        .and_then(|s| s.place.as_ref())
        .filter(|p| !p.map.is_empty())
        .map(|p| asset_root.join(&p.map))
        .or_else(|| default.map(Path::to_owned))
}

/// C2: a played presentation group closes its step (a running graph's own group then gets
/// presentationeventgroupfinished, `Core::done`).
pub(super) fn presented(career: &mut Career, step: &Step) {
    let Some(state) = career.state.as_mut() else { return };
    let effects = career.core.done(step, state);
    career.shown = take(effects, state, &mut career.store);
}

/// I7 (review 11-07, spec 14): the one-time stage-stop notice, once something is held: on screen, not only logged. N5
/// (review 11-08): only at the sequence's end (the core idle, no auto sign-up pending), so it never shows, and saves,
/// before the sequence's own autosave.
pub fn stage_notice(state: &mut CareerState, core: &Core) -> Option<Shown> {
    if !(core.idle() && core.pending_signup().is_none()) || !stage::notice_due(state.held.as_ref()) {
        return None;
    }
    state.held.as_mut()?.notice_shown = true;
    Some(Shown { asking: Asking::Notice, text: stage::STOP_NOTICE.into(), options: OK, cancelable: false })
}

/// I7 (review 11-07): a step held at the stage stop goes into `held`, so the next stage plays it back. N5 (review
/// 11-08): it is saved at once only when the sequence's autosave has run (an auto sign-up's move and poster come after
/// it); before, that autosave keeps it, so quitting earlier leaves the pre-row save and the row plays again, as retail.
/// True when `step` was held.
fn hold(career: &mut Career, d: &CareerData, step: &Step) -> bool {
    let Some(state) = career.state.as_mut() else { return false };
    let held = career.holder.hold(&career.built, d, step, &mut state.held);
    if held && !career.core.autosave_due() {
        career.save();
    }
    held
}

/// The sign-up press (spec 6.2): the pad's D-pad Up, or the keyboard's Up arrow.
pub(super) fn signup_pressed(dpad: u16, keys: &ButtonInput<KeyCode>) -> bool {
    dpad & 1 != 0 || keys.just_pressed(KeyCode::ArrowUp)
}

/// SI10: a career run's stop (lesson_run, follow_run, film_run): the career's ModeExit (Free Play, online, another
/// game's map) or its state gone under the run (Extras > Start a New Career drops it, retail_ui). Each then ends its row
/// with no result through its own teardown.
pub(super) fn stopped(career: &Career, exits: &mut MessageReader<ModeExit>) -> bool {
    let exit = exits.read().count() > 0;
    exit || career.state.is_none()
}

/// N2 (review 11-08): a menu has the pad: the Start menu is open (with what it opens over play: Extras and its keyboard,
/// Edit Skaters' room, the Challenge Map), or the Create-a-Skater room is up. The career reads no sign-up or teleport
/// press and its sequence waits meanwhile, as the Skate 2 tutorial waits on the Start menu (skate2_challenge.rs, the
/// `Menu::open` return) and retail's pause menu holds the game.
#[must_use]
pub(super) fn menu_up(menu: Option<&crate::graphics_menu::Menu>, customiser: Option<&crate::customiser::Customiser>) -> bool {
    menu.is_some_and(|m| m.open) || customiser.is_some_and(crate::customiser::Customiser::in_room)
}

/// Spec 6.2 (review 11-07) / SI3: the sign-up manager's prompt (signup::prompt): the sign-up component's title
/// (0x82665DA0: the row in range's, ID_SIGNUP_MULTIPLIESIGNUP_SIGNUPHUD with several), whether it is one Own the Spot
/// row (the movie's state 5, 0x82665E88) and whether it waits (the source's state 3, the movie's 6).
fn signup_prompt(d: &CareerData, near: &[String], system_idle: bool, members_ready: bool) -> Option<super::prompt::SignUp> {
    let (rows, wait) = match signup::prompt(near, system_idle, members_ready) {
        signup::Prompt::Ready(rows) => (rows, false),
        signup::Prompt::Waiting(rows) => (rows, true),
        signup::Prompt::None => return None,
    };
    Some(match rows.as_slice() {
        [one] => super::prompt::SignUp {
            title: d.row(one).map_or(one.as_str(), |row| d.text(&row.title)).to_owned(),
            spot: d.row(one).is_some_and(|row| row.kind == signup::OWN_THE_SPOT),
            wait,
        },
        _ => super::prompt::SignUp { title: d.text(signup::PICKER_TITLE).to_owned(), spot: false, wait },
    })
}

/// SI3: the sign-up manager's prompt this frame. None while the HUD is hidden (a load, mask 0x10; a front-end screen, bit
/// 1; a presentation, 0x40). Else 0x82D531A0's state 1, the challenge system idle while no challenge runs (0x82BD0418),
/// with 0x82D53058's ready list as the port has it: the progression (0x827CFAE0: its deferred queue, P+0x37, P+0x38;
/// Core::idle) and the ChallengeHOMManager (0x82568FA8: the player's +0x3936 / +0x3937 clear, no wipeout). Its other
/// members pass here: the LivingWorldManager (0x825616B0, AI.IsLocalPlayerBeingChased: no security AI here), the
/// ChallengePresentationDirector (0x82DBB350, a group playing or queued: under the mask) and the BEManager (SI3-BE: added
/// as AddListener(BEManager+8, list 1) at 0x825521B4; its ready 0x82561B70 wants FlowMan's flow 20, StateLoading, idle
/// (0x826DF340), the requested location's world loaded (0x830B7AE8 +0x30 == +0x28, made equal by
/// mGlobalLoadWorldClient's 0x826DC8D8), the front end's "central" layer idle (its +0xC0), and its own +0xC, which
/// only the goto graph clears (Challenge.SetIsGotoSignupAvailable 0x82840358) and whose one row is Disabled: in a
/// career, a load or a screen, the masks here); the other eleven return true (0x8281DD70).
fn prompt_now(d: &CareerData, near: &[String], ready: &Ready, idle: bool, wiping: bool, presenting: bool) -> Option<super::prompt::SignUp> {
    let masked = ready.transition_pending || ready.screen_open || presenting;
    signup_prompt(d, near, !ready.challenge_running, idle && !wiping).filter(|_| !masked)
}

/// I4 (review 11-07): the Start menu does not open over a career screen (a poster, a Skate 101, a yes/no popup), as
/// retail's popups are modal: the screen is the career's to answer. N3 (review 11-08; INFERRED, OQ7): nor while a career
/// presentation group plays (its NIS), as the engine's own Skate 3 modes keep it shut under a presentation
/// (Match::pause_disabled, skate3_film.rs 1679): the Challenge Map, Free Play and Party Play are reached from it. N8 (review
/// 11-08): nor while a lesson's or Follow the Leader's Pause.DisablePauseMenuAndBackpack is in force.
#[must_use]
pub fn start_blocked(career: Option<&Career>) -> bool {
    career.is_some_and(|c| c.runs() && (c.shown.is_some() || c.presenting.is_some() || c.pause_disabled))
}

/// Keeps a row's best score and level (its first Owned or Killed counts as the level).
pub fn keep_best(state: &mut CareerState, row: &str, outcome: Outcome, score: i64) {
    let level = match outcome {
        Outcome::Killed => Level::Killed as u32,
        Outcome::Owned => Level::Owned as u32,
        Outcome::Abandoned => return,
    };
    #[allow(clippy::cast_precision_loss)]
    let score = score as f64;
    let best = state.bests.entry(row.to_owned()).or_insert(Best { score, level });
    best.score = best.score.max(score);
    if level == Level::Killed as u32 {
        best.level = level;
    }
}

/// A row's ChallengeResult (career_flow Q2 steps 2-6): its best kept, then Core::finished, whose paid Own / Kill
/// rewards reach the unlock store (I5, review 11-07: the reward's unlock, as UnlockProgressionReward's; INFERRED timing,
/// at the result rather than at the reward chain 0x827CDDD8, which shows them after).
pub(super) fn record(career: &mut Career, row: &str, outcome: Outcome, score: i64) {
    let Some(state) = career.state.as_mut() else { return };
    keep_best(state, row, outcome, score);
    for name in career.core.finished(row, outcome, state) {
        career.store.grant_reward(&state.data, &name);
    }
}

/// N7 (review 11-08; spec 9, career_flow Q5): a Locations-tab teleport that loads a career world is a teleport arrival:
/// its fe_location's locator is kept for the arrival's `place`, so the next launch comes back to it.
pub(crate) fn locations_pick(career: &mut Career, id: &str) {
    if let Some(l) = career.state.as_ref().and_then(|s| s.data.locations.iter().find(|l| l.name == id)) {
        career.arriving = Some(l.location.clone());
    }
}

/// What a career screen is answering: a script popup (its reply goes back to the running graph) or a sequence step.
#[derive(Clone, Debug, PartialEq)]
pub enum Asking {
    /// `Notifications101.Show101`: closes only on A, sends `hudcomplete`. skate101.swf shows the description only (its
    /// header is hidden).
    Skate101 { description: String },
    /// `Popup.ShowYesNoPopup`: item 0 No (`hudno`), item 1 Yes (`hudyes`); B does nothing (spec 18.13).
    YesNo,
    Step(Step),
    /// The stage-stop notice (spec 14): an OK popup that answers nothing. `Not retail (staged builds only)`.
    Notice,
    /// A school teleport's "Are you sure?" (Popup.ShowYesNoPopup, teleport.lua L54-56): No, Yes.
    Teleport,
}

/// A screen the career is waiting on, as text and options for the popup stand-in (popups.rs).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub asking: Asking,
    pub text: String,
    pub options: &'static [&'static str],
    pub cancelable: bool,
}

pub const OK: &[&str] = &["ID_COMMON_OK"];
pub const NO_YES: &[&str] = &["ID_COMMON_NO", "ID_COMMON_YES"];
pub const ACCEPT_DECLINE: &[&str] = &["ID_COMMON_ACCEPT", "ID_COMMON_DECLINE"];

pub(super) fn literal(d: &CareerData, ids: &[&str]) -> String {
    let lines: Vec<&str> = ids.iter().map(|id| d.text(id)).filter(|t| !t.is_empty()).collect();
    format!("#{}", lines.join("  ").replace('^', " "))
}

/// The stand-in text of a step's screen; None for a step with no screen.
#[must_use]
pub fn shown(d: &CareerData, step: &Step) -> Option<Shown> {
    let ok = |text: String| Some(Shown { asking: Asking::Step(step.clone()), text, options: OK, cancelable: false });
    match step {
        Step::RewardSummary(s) => {
            let mut text = format!("#Challenge complete!  ${} cash  {} Board Sales", s.cash, s.boards);
            for item in &s.items {
                let title = d.rewards.get(item).map_or(item.as_str(), |r| d.text(&r.title));
                text.push_str(&format!("  Unlocked: {title}"));
            }
            ok(text)
        }
        Step::Milestones(n) => ok(format!("#Board Sales milestone reached! ({n})")),
        // Screen 112 is team_select's teammate pages (teammates.rs): no text of its own.
        Step::Teammates(_) => ok(String::new()),
        Step::OnlinePopup => ok(literal(d, &["ID_MAP_VISIT_THE_ONLINEMAP"])),
        Step::Poster(row) => {
            let r = d.row(row)?;
            Some(Shown {
                asking: Asking::Step(step.clone()),
                text: literal(d, &[&r.title, &r.description]),
                options: ACCEPT_DECLINE,
                cancelable: true,
            })
        }
        Step::Present { .. } | Step::Autosave | Step::Teleport { .. } => None,
    }
}

/// `Popup.ShowYesNoPopup` (0x828556D8) on sk8popup: the description alone, No first, B ignored. The native keeps the
/// title (+0, GetTitle 0x825AA098), but sk8popup's Refresh shows only GetDescription (+0x80, 0x825AA0C8).
#[must_use]
pub fn yes_no(d: &CareerData, _title: &str, description: &str) -> Shown {
    Shown { asking: Asking::YesNo, text: literal(d, &[description]), options: NO_YES, cancelable: false }
}

/// The glue's share of the script's effects: rewards to the unlock store, achievements, the feed, brand tiers; a
/// Skate 101 or yes/no popup comes back as the screen to show.
pub(super) fn take(effects: Vec<Effect>, state: &mut CareerState, store: &mut Store) -> Option<Shown> {
    let d = state.data.clone();
    let mut screen = None;
    for effect in effects {
        match effect {
            Effect::Show101 { title, description } => {
                let text = literal(&d, &[&title, &description]);
                screen = Some(Shown { asking: Asking::Skate101 { description }, text, options: OK, cancelable: false });
            }
            Effect::YesNo { title, description } => screen = Some(yes_no(&d, &title, &description)),
            Effect::Reward { name, .. } => {
                store.grant_reward(&d, &name);
            }
            Effect::Achievement(name) if !state.rules.achievements.contains(&name) => state.rules.achievements.push(name),
            Effect::SkateFeed(message) => state.skatefeed.push(message),
            Effect::BrandTier(tier) if !state.brand_tiers.contains(&tier) => state.brand_tiers.push(tier),
            Effect::Teammate => state.teammates += 1,
            _ => {}
        }
    }
    screen
}

/// What the player answered on `asked` (an option index; a cancel is the last option).
fn answered(career: &mut Career, asked: Shown, answer: usize, current_map: &str) -> Option<signup::Launch> {
    let state = career.state.as_mut()?;
    let effects = match &asked.asking {
        Asking::Skate101 { .. } => career.core.reply("hudcomplete", state),
        Asking::YesNo => career.core.reply(if answer == 1 { "hudyes" } else { "hudno" }, state),
        Asking::Notice => Vec::new(),
        Asking::Teleport => {
            career.teleport_answer = Some(answer == 1);
            Vec::new()
        }
        Asking::Step(step) => {
            let mut launch = None;
            if let Step::Poster(row) = step
                && answer == 0
            {
                let d = state.data.clone();
                state.rules.started(&d, row);
                launch = signup::launch(&d, row, current_map);
            }
            let effects = career.core.done(step, state);
            career.shown = take(effects, state, &mut career.store);
            return launch;
        }
    };
    career.shown = take(effects, state, &mut career.store);
    None
}

/// The Challenge Map choice the Start menu left (Task 29), taken: the move it asks for (skate3_career::map::pick); a row
/// that starts is started for the rules (no longer 'new', as the poster's accept), an Own The Lot row's auto sign-up is
/// set. No poster opens: the map's Sign up starts the row itself (0x82649710).
pub(crate) fn take_map_pick(career: &mut Career, current_map: &str) -> Option<super::map::Pick> {
    let (row, option) = career.map_pick.take()?;
    let state = career.state.as_mut()?;
    let d = state.data.clone();
    let Some(pick) = super::map::pick(&d, &row, option, current_map) else {
        warn!("Skate 3 career: Challenge Map {row}: not in the export");
        return None;
    };
    if pick.start {
        state.rules.started(&d, &pick.row);
    }
    if pick.auto_signup {
        career.core.set_auto_signup(&pick.row);
    }
    Some(pick)
}

/// The career world the map up is (spec 6.0): a world career.json names, which the build has (stage 1: SkateSchool and
/// University).
pub(super) fn world_now(d: &CareerData, built: &Built, map: &crate::map_transition::CurrentMap) -> Option<String> {
    map.path.as_ref().and_then(|p| mode::world_of(d, &p.to_string_lossy())).filter(|w| built.world_built(w))
}

/// A challenge runs (spec 6.2; 0x82BD0E98 stops the teleports and 0x82BD2090 restarts them): a match_core row, or a
/// lesson or Follow the Leader row of the career's.
pub(super) fn challenge_runs(
    matches: &crate::match_core::Match,
    lesson: Option<&super::lesson_run::LessonRun>,
    follow: Option<&super::follow_run::FollowRun>,
) -> bool {
    matches.mode.is_some()
        || lesson.is_some_and(super::lesson_run::LessonRun::running)
        || follow.is_some_and(super::follow_run::FollowRun::running)
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
fn drive(
    gate: Res<CareerGate>,
    mut career: ResMut<Career>,
    game_mode: Res<GameMode>,
    map: Res<crate::map_transition::CurrentMap>,
    config: Res<crate::config::Config>,
    mut transition: ResMut<MapTransition>,
    mut travel: ResMut<crate::teleport_menu::Travel>,
    mut skater: ResMut<crate::physics::SkaterRuntime>,
    net: Res<crate::multiplayer::Multiplayer>,
    party: Res<crate::party_play::PartyPlay>,
    matches: Res<crate::match_core::Match>,
    mut results: MessageReader<ChallengeResult>,
    (mut exits, mut starts): (MessageWriter<ModeExit>, MessageWriter<StartRow>),
    (nav, keys, boot): (Res<crate::customiser::Navigation>, Res<ButtonInput<KeyCode>>, Option<Res<crate::boot::BootActive>>),
    (lesson, free_play, follow): (Option<Res<super::lesson_run::LessonRun>>, Option<Res<super::freeplay::FreePlayUi>>, Option<Res<super::follow_run::FollowRun>>),
    (menu, customiser): (Option<Res<crate::graphics_menu::Menu>>, Option<Res<crate::customiser::Customiser>>),
) {
    let career = &mut *career;
    // Spec 6.2: the idle frame below sets the prompt again; any other frame has none.
    career.prompt = None;
    // N8 (review 11-08): a lesson's or Follow the Leader's Pause.DisablePauseMenuAndBackpack, for start_blocked.
    career.pause_disabled = lesson.as_deref().is_some_and(super::lesson_run::LessonRun::pause_disabled)
        || follow.as_deref().is_some_and(super::follow_run::FollowRun::pause_disabled);
    // Spec 11.4: a returning career on a map-library map starts there, at its spawn (once the boot's own load is in).
    if career.resume_map.is_some() && !transition.busy() {
        let current = map.path.as_ref().map_or_else(String::new, |p| p.to_string_lossy().into_owned());
        if let Some(m) = career.resume_map.take().filter(|m| resume_load(m, &current)) {
            let label = Path::new(&m).file_stem().map_or_else(String::new, |s| s.to_string_lossy().replace('_', " "));
            transition.request_by(crate::map_library::Entry { label, path: Some(config.asset_root.join(&m)) }, Requester::Career);
        }
    }
    let Some(d) = career.state.as_ref().map(|s| s.data.clone()) else { return };
    // Review 11-08: while the boot owns the screen (its title screens over the startup world) the career is off that world:
    // no marker, prompt, press or step under them; retail has no career in the world before the boot's load (boot.rs
    // `hold`).
    let world = world_now(&d, &career.built, &map).filter(|_| !boot.is_some_and(|b| b.0));
    let runs = mode::career_runs(gate.data.is_some(), *game_mode, net.active(), party.active, world.as_deref());
    if mode_edge(career, runs) {
        exits.write(ModeExit);
    }
    if !runs {
        results.clear();
        // I6 (review 11-07): paused only by the world (single player, offline, no Party Play), the career's own moves
        // still go: the opening's or an upgrade's first world load, so its first poster can come.
        let paused_by_world = mode::career_runs(gate.data.is_some(), *game_mode, net.active(), party.active, Some(""));
        if paused_by_world
            && let Some(state) = career.state.as_mut()
            && let Some(step) = career.core.next_move(transition.busy() || crate::match_core::teleport_blocked(&skater))
        {
            if let Step::Teleport { location, world } = &step {
                career.arriving = teleport(&d, location, world, &map, &config, &mut transition, &mut travel, &mut skater);
            }
            let effects = career.core.done(&step, state);
            career.shown = take(effects, state, &mut career.store);
        }
        return;
    }
    for r in results.read() {
        record(career, &r.row, r.outcome, r.score);
    }
    // N2 (review 11-08): under the Start menu or the Create-a-Skater room nothing of the career steps (its results are
    // kept above); it goes on when the menu closes.
    if menu_up(menu.as_deref(), customiser.as_deref()) {
        return;
    }
    let here = map.path.as_ref().map_or_else(String::new, |p| p.to_string_lossy().into_owned());
    if let Some(answer) = career.answer.take()
        && let Some(asked) = career.shown.take()
        && let Some(launch) = answered(career, asked, answer, &here)
    {
        // The row's start (spec 6.2); its mode port starts it there (Tasks 28-33).
        career.arriving = launch.map.as_ref().and_then(|_| d.row(&launch.row)).map(|r| r.location.clone());
        go(&launch.map, launch.at, &config, &mut transition, &mut travel, &mut skater);
        info!("Skate 3 career: {} accepted", launch.row);
        starts.write(StartRow { loaded_world: launch.map.is_some(), row: launch.row });
    }
    // A Challenge Map Sign up / Teleport (Task 29): the move, then the row's start there.
    if let Some(pick) = take_map_pick(career, &here) {
        if let Some(at) = pick.at {
            career.arriving = pick.map.as_ref().and_then(|_| d.row(&pick.row)).map(|r| r.location.clone());
            go(&pick.map, at, &config, &mut transition, &mut travel, &mut skater);
        }
        if pick.start {
            info!("Skate 3 career: {} signed up on the Challenge Map", pick.row);
            starts.write(StartRow { loaded_world: pick.map.is_some(), row: pick.row });
        }
    }
    let Some(state) = career.state.as_mut() else { return };
    // C2: nothing else moves while a presentation group plays (present_run.rs closes its step).
    if career.shown.is_some() || career.presenting.is_some() {
        return;
    }
    let effects = career.core.pump(state);
    career.shown = take(effects, state, &mut career.store);
    if career.shown.is_some() {
        return;
    }
    // I7 (review 11-07): the stage-stop notice, on screen once something is held.
    if let Some(screen) = stage_notice(state, &career.core) {
        career.shown = Some(screen);
        career.save();
        return;
    }
    // N6 (review 11-08): a teleport still to land is a pending transition (one request at a time, player_input).
    let transition_pending = transition.busy() || crate::match_core::teleport_blocked(&skater);
    let ready = Ready { challenge_running: challenge_runs(&matches, lesson.as_deref(), follow.as_deref()), transition_pending, screen_open: free_play.is_some_and(|f| f.is_open()) };
    // One step per frame at most, so a teleport's load is seen as pending before the next one.
    let Some(step) = career.core.next(&ready, state) else {
        let idle = career.core.idle();
        if idle {
            career.holder.end();
        }
        // The sign-up manager (spec 6.2, SI3 prompt_now): inside a row's box the prompt shows, or waits; D-pad Up
        // begins ('signup' context, 0x82D52F58) only from the shown prompt (INFERRED: its waiting state is the movie's
        // kActionOverlayState_Disabled; the press's handler is not traced).
        if let Some(world) = world.as_deref() {
            let built = &career.built;
            let boxes = signup::boxes(&state.rules, &d, world, &|r| built.hides(&d, r));
            let at = skater.animated_skeleton.roots.animation_to_world[3];
            let near = signup::in_range(&boxes, Vec3::new(at[0], at[1], at[2]));
            career.prompt = prompt_now(&d, &near, &ready, idle, skater.wiping_out(), career.core.presenting());
            let ready_now = career.prompt.as_ref().is_some_and(|p| !p.wait);
            // shortcut: several rows in range take the first, not retail's picker (up to 4); add the picker
            // when two stage rows share a spot.
            let row = match signup::press(&near) {
                Some(signup::Press::Begin(row)) => Some(row),
                Some(signup::Press::Picker(rows)) => rows.into_iter().next(),
                None => None,
            };
            if let Some(row) = row.filter(|_| ready_now && signup_pressed(nav.dpad, &keys)) {
                career.shown = shown(&d, &Step::Poster(row));
            }
        }
        return;
    };
    let held = hold(career, &d, &step);
    let Some(state) = career.state.as_mut() else { return };
    if held {
        info!("Skate 3 career: held for a later stage: {step:?}");
    } else if let Some(screen) = shown(&d, &step) {
        // Answered on a later frame (popups.rs); `done` waits for it.
        career.shown = Some(screen);
        return;
    } else {
        match &step {
            Step::Autosave => {}
            Step::Teleport { location, world } => {
                career.arriving = teleport(&d, location, world, &map, &config, &mut transition, &mut travel, &mut skater);
            }
            // C2 (review 11-07): the state's presentation group plays (present_run.rs), which closes the step; at the
            // stage-1 stop its way out is held (I7, spec 14) with the rest of the sequence.
            Step::Present { .. } => {
                present(career, &d, &step);
                return;
            }
            other => info!("Skate 3 career: {other:?} (not drawn in this build)"),
        }
    }
    let autosave = step == Step::Autosave;
    let effects = career.core.done(&step, state);
    career.shown = take(effects, state, &mut career.store);
    if autosave {
        career.save();
    }
}

/// A Step::Present (C2): its group plays (present_run.rs, which closes the step); at the stage-1 stop its way out is held
/// (I7, spec 14: present_run::group) and the hold starts for the rest of the sequence, saved at once.
fn present(career: &mut Career, d: &CareerData, step: &Step) {
    let Step::Present { graph, state: s } = step else { return };
    let Some(state) = career.state.as_mut() else { return };
    let (play, held) = super::present_run::group(d, &career.built, graph, s);
    let hold_now = !held.is_empty();
    if hold_now {
        career.holder.start();
        state.held.get_or_insert_with(|| super::save::Held { steps: Vec::new(), notice_shown: false }).steps.extend(held);
        info!("Skate 3 career: {graph}/{s}: its way out is held for a later stage");
    }
    career.presenting = Some(super::present_run::PresentRun::start(step.clone(), play, d.root.join("scenes")));
    // N5 (review 11-08): saved now only when the sequence's autosave has run; before, that autosave keeps the hold.
    if hold_now && !career.core.autosave_due() {
        career.save();
    }
}

/// The mode exit and enter (freeplay 1.4): leaving the career (`ModeExit`, 0x82D527F0) drops the pending sign-up and
/// hides the markers; entering it again (the SU enter 0x82D52758 and the progression listener 0x827CCFA0, flags 4)
/// roots and re-evaluates the armed actions. True when `ModeExit` goes out.
pub fn mode_edge(career: &mut Career, runs: bool) -> bool {
    let was = std::mem::replace(&mut career.running, runs);
    if was && !runs {
        career.core.drop_pending();
        // I4 (review 11-07): a sign-up poster up at the exit goes with the pending sign-up; a script popup waits for the
        // career's return (popups.rs hides it meanwhile).
        if let Some(Shown { asking: Asking::Step(step @ Step::Poster(_)), .. }) = career.shown.clone()
            && let Some(state) = career.state.as_mut()
        {
            let effects = career.core.done(&step, state);
            career.shown = take(effects, state, &mut career.store);
        }
        if matches!(career.shown, Some(Shown { asking: Asking::Teleport, .. })) {
            career.shown = None;
        }
        return true;
    }
    // A new career roots when its opening ends (start_new), not here.
    if !was
        && runs
        && let Some(state) = career.state.as_mut().filter(|s| !s.new_career)
    {
        let d = state.data.clone();
        let mut fired = state.rules.root(&d);
        fired.extend(state.rules.reevaluate(&d, Changed::All));
        for f in fired {
            state.runner.queue(f);
        }
    }
    false
}

/// A career teleport (a Teleport step): the move to `location` in `world`, loading its map when it is not the one up;
/// the locator, for the arrival's `place` (D7), when a load went out.
#[allow(clippy::too_many_arguments)]
pub(super) fn teleport(
    d: &CareerData,
    location: &str,
    world: &str,
    map: &crate::map_transition::CurrentMap,
    config: &crate::config::Config,
    transition: &mut MapTransition,
    travel: &mut crate::teleport_menu::Travel,
    skater: &mut crate::physics::SkaterRuntime,
) -> Option<String> {
    let target = d.worlds.get(world).cloned().flatten();
    let Some(l) = d.locators.get(location).filter(|_| target.is_some()) else {
        warn!("Skate 3 career: teleport to {location} in {world}: not in the export");
        return None;
    };
    let target = target.filter(|t| !map.path.as_ref().is_some_and(|p| p.ends_with(t)));
    // User preview 11-08 P3: GetSpawnLocation (0x82910eb0): the locator's first child, else the locator.
    go(&target, l.spawn(0), config, transition, travel, skater);
    target.map(|_| location.to_owned())
}

/// Moves the player to `at`: in place, or after loading `map` (asset-relative) when it is another one.
fn go(
    map: &Option<String>,
    at: [[f32; 4]; 4],
    config: &crate::config::Config,
    transition: &mut MapTransition,
    travel: &mut crate::teleport_menu::Travel,
    skater: &mut crate::physics::SkaterRuntime,
) {
    match map {
        None => {
            // N6 (review 11-08): the steps wait for a pending teleport (Ready); a refusal left is logged, not lost silently.
            if let Err(e) = skater.travel_and_mark(at) {
                warn!("Skate 3 career: teleport: {e}");
            }
        }
        Some(map) => {
            travel.pending_matrix = Some(at);
            let label = Path::new(map).file_stem().map_or_else(String::new, |s| s.to_string_lossy().replace('_', " "));
            transition.request_by(crate::map_library::Entry { label, path: Some(config.asset_root.join(map)) }, Requester::Career);
        }
    }
}

/// A finished load the player or the career asked for writes `place` and autosaves (spec 6.0), and re-evaluates the
/// armed actions (0x82C1C178).
#[allow(clippy::needless_pass_by_value)]
fn arrivals(
    mut changed: MessageReader<WorldChanged>,
    mut career: ResMut<Career>,
    transition: Res<MapTransition>,
    map: Res<crate::map_transition::CurrentMap>,
    config: Res<crate::config::Config>,
) {
    if changed.read().count() == 0 {
        return;
    }
    let career = &mut *career;
    let Some(state) = career.state.as_mut() else { return };
    let Some(path) = map.path.as_ref() else { return };
    let relative = path.strip_prefix(&config.asset_root).unwrap_or(path).to_string_lossy().replace('\\', "/");
    let d = state.data.clone();
    // D7 / spec 9: a career load keeps the locator it moved to; N7 (review 11-08): so does a Locations-tab load (the map
    // library's) of a career location, on the map it names (locations_pick).
    let arriving = career.arriving.take();
    let location = arriving.as_deref().filter(|l| match transition.requester() {
        Requester::Career => true,
        Requester::MapLibrary => d.locators.get(*l).is_some_and(|loc| loc.map == relative),
        _ => false,
    });
    if let Some(place) = mode::arrival(transition.requester(), &d, &relative, location) {
        state.place = Some(place);
        for fired in state.rules.reevaluate(&d, Changed::All) {
            state.runner.queue(fired);
        }
        // C1 (review 11-07): nothing is saved before the career's start has run (its first auto sign-up issued, every
        // fired action's stategraph started): a save then would keep `fired` with no rows. `place` waits in memory
        // for the next save. I11 (review 11-08): nor while a result's graphs wait for its EndTeleport (Core::holds_graphs).
        if !state.new_career && !state.runner.queued() && !career.core.holds_graphs() {
            career.save();
        }
    }
}

/// The boot's opening finished on a new career (boot.rs `Command::Finish`). Spec 11.3: the world load into `schoolstart` (Yes) or `gamestart` (No), `rules.root`, then the first auto
/// sign-up, whose poster waits for the load (Core's transition gate).
pub fn start_new(state: &mut CareerState, core: &mut Core, tutorial: bool) {
    if !state.new_career {
        return;
    }
    start_world(state, core, tutorial);
}

/// The first world's load, then [`begin`] (spec 11.3). D4 (`Not retail (user 10-20)`): an upgraded install's first
/// world is the one its saved answer picks, loaded the same way (review 11-07 I6).
fn start_world(state: &mut CareerState, core: &mut Core, tutorial: bool) {
    let d = state.data.clone();
    let fe = if tutorial { &d.fe_locations.schoolstart } else { &d.fe_locations.gamestart };
    core.effects(vec![Effect::Teleport { location: fe.location.clone(), world: fe.world.clone() }], state);
    begin(state, core, tutorial);
}

/// D4: the boot's Coach Frank answer for an install that had none: the career begins by it, once.
pub fn coach_frank_answered(career: &mut Career, tutorial: bool) {
    if !std::mem::take(&mut career.coach_frank) {
        return;
    }
    if let Some(state) = career.state.as_mut() {
        start_world(state, &mut career.core, tutorial);
    }
}

/// A returning career's boot (spec 11.4): back to `place` when it is a career world's locator; nothing pending comes
/// back. A map-library place (no locator) is that map at its own spawn: its asset-relative path comes back, for the
/// glue to load.
pub fn resume(state: &mut CareerState, core: &mut Core) -> Option<String> {
    match state.place.clone()? {
        super::core::Place { world: Some(world), location: Some(location), .. } => {
            core.effects(vec![Effect::Teleport { location, world }], state);
            None
        }
        super::core::Place { location: None, map, .. } => (!map.is_empty()).then_some(map),
        super::core::Place { .. } => None,
    }
}

/// Whether the resume's map-library map still has to load: not when it is the map up (spec 11.4).
fn resume_load(map: &str, current_map: &str) -> bool {
    let file = |p: &str| Path::new(p).file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    file(map) != file(current_map)
}

/// A row's marker look: its SignUpIndicator (a ribbon_indicator key) in the style "default" (0x82D54244..0x82D542FC
/// hands it to 0x82D4F0B0 with style -1, "default"), a look of the career's own indicators.json (tools/skate3_career.py
/// signup_pairs); a row without one has no marker (1108d P14).
fn marker_look(indicator: &str) -> Option<String> {
    (!indicator.is_empty()).then(|| format!("career:{indicator}:default"))
}

/// Each active sign-up row's marker in this world, hidden while a challenge runs or a screen is up (spec 6.2): its
/// SignUpIndicator's look at its Location's own matrix (0x82910CE8 +4); skate2_arrows stands it its type's Offset up in
/// that frame (0x827ABA68).
#[must_use]
pub fn markers(career: &Career, world: Option<&str>, challenge_running: bool) -> Vec<(String, [[f32; 4]; 4])> {
    let (Some(state), Some(world)) = (career.state.as_ref(), world) else { return Vec::new() };
    if !career.running || challenge_running || career.shown.is_some() || career.presenting.is_some() {
        return Vec::new();
    }
    let d = &state.data;
    signup::boxes(&state.rules, d, world, &|r| career.built.hides(d, r))
        .into_iter()
        .filter_map(|b| {
            let row = d.row(&b.row)?;
            Some((marker_look(&row.indicator)?, d.locators.get(&row.location)?.matrix))
        })
        .collect()
}

#[allow(clippy::needless_pass_by_value, clippy::type_complexity)]
fn draw_markers(
    career: Res<Career>,
    map: Res<crate::map_transition::CurrentMap>,
    matches: Res<crate::match_core::Match>,
    arrows: Option<ResMut<crate::skate2_arrows::Arrows>>,
    run: Option<Res<super::teleport_run::TeleportRun>>,
    (lesson, follow, drawn): (Option<Res<super::lesson_run::LessonRun>>, Option<Res<super::follow_run::FollowRun>>, Option<Res<super::indicators::Drawn>>),
    mut owned: Local<bool>,
) {
    let Some(mut arrows) = arrows else { return };
    let world = career.state.as_ref().and_then(|s| world_now(&s.data, &career.built, &map));
    // Spec 6.2: a challenge runs, the career's own lessons and Follow the Leader rows included (as drive's Ready).
    let running = challenge_runs(&matches, lesson.as_deref(), follow.as_deref());
    let mut wanted = markers(&career, world.as_deref(), running);
    // I8: a running teleport's location indicator (teleport.lua L17-21), drawn as the sign-up markers are.
    if let (Some(run), Some(state)) = (run.as_deref(), career.state.as_ref())
        && career.runs()
        && career.shown.is_none()
        && !running
    {
        // L18 VisualIndicators.AddLocationIndicator(group, self.Location, self.SignUpIndicator): the same look.
        for (t, _) in run.teleports.running.values().filter(|(t, _)| t.marker) {
            if let (Some(l), Some(look)) = (state.data.locators.get(&t.location), marker_look(&t.indicator)) {
                wanted.push((look, l.matrix));
            }
        }
    }
    // B3c: the running row's VisualIndicators (indicators.rs), in the career's looks.
    let (shown, ribbons) = drawn.map_or_else(Default::default, |d| (d.markers.clone(), d.ribbons.clone()));
    wanted.extend(shown);
    // Only while the career owns the list: the Skate 2 modes write it on their own maps.
    if wanted.is_empty() && ribbons.is_empty() && !*owned {
        return;
    }
    *owned = !wanted.is_empty() || !ribbons.is_empty();
    // Every career look is in the career's own file (1108d P14 / P15: Skate 3's, never Skate 2's signup.json).
    if !arrows.more.iter().any(|m| m == super::indicators::LOOKS) {
        arrows.more.push(super::indicators::LOOKS.into());
    }
    if arrows.wanted != wanted {
        arrows.wanted = wanted;
    }
    if arrows.ribbons != ribbons {
        arrows.ribbons = ribbons;
    }
}

/// Play time counts in the career, in Free Play (freeplay2 Q3) and in every other mode but Party Play: PlayerTimeManager
/// (0x827C51E0) adds to its total in every category but Party Play's 0x14.
#[allow(clippy::needless_pass_by_value)]
fn count_playtime(time: Res<Time>, mut career: ResMut<Career>, party: Option<Res<crate::party_play::PartyPlay>>) {
    if party.is_some_and(|p| p.active) {
        return;
    }
    if let Some(state) = career.state.as_mut() {
        state.playtime += time.delta_secs_f64();
    }
}

/// The career's own systems each frame (arrivals, drive): the career's screens read the pad before them (popups.rs).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Drive;

pub(super) fn build(app: &mut App, settings: &Path) {
    let data = app.world().resource::<CareerGate>().data.clone();
    let career = Career::open(data, settings);
    app.insert_resource(career)
        .init_resource::<GameMode>()
        .init_resource::<super::freeplay::FreePlay>()
        .init_resource::<super::cheats::Cheats>()
        .add_message::<ChallengeResult>()
        .add_message::<StartRow>()
        .add_message::<ModeExit>()
        .add_systems(
            Update,
            (count_playtime, arrivals, drive).chain().in_set(Drive).run_if(|career: Res<Career>| career.state.is_some()),
        )
        // SI10: the markers also once the career's state is gone (Start a New Career), which takes the career's down.
        .add_systems(Update, draw_markers.after(drive).in_set(Drive));
}

#[cfg(test)]
mod tests {
    use super::super::data::Row;
    use super::*;
    use std::sync::Arc;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("s3career-glue-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// I5 (review 11-07): a row's Own reward reaches the unlock store when its result is recorded: ftl_univ_03 "Shingo's
    /// Turn" Owned stores giovanni_reda (CHARACTERS), which Free Play's Earn It then lists; a second Owned pays nothing.
    #[test]
    fn an_owned_rows_reward_reaches_the_unlock_store() {
        use super::super::data::{Payout, Reward};
        let mut d = CareerData::default();
        d.rows.insert("ftl_univ_03".into(), Row { own: Payout { cash: 0, boards: 0, rewards: vec!["giovanni_reda".into()] }, ..Row::default() });
        d.rewards.insert("giovanni_reda".into(), Reward { category: 1, item: "giovanni_reda".into(), title: String::new(), description: String::new(), icon: String::new(), raw: Vec::new() });
        let mut career = Career::open(None, &scratch("reward"));
        career.state = Some(CareerState::new(Arc::new(d)));
        record(&mut career, "ftl_univ_03", Outcome::Owned, 0);
        assert!(career.store.rewards_granted.contains("giovanni_reda"), "granted");
        assert!(career.store.earned_retail(1, "giovanni_reda"), "the CHARACTERS unlock");
    }

    /// B3c (spec 6.2, 18.17): while a lesson or Follow the Leader row runs, the sign-up markers are hidden and skate2_arrows
    /// draws the row's VisualIndicators (indicators.rs Drawn) with the career's looks file; they go with the row.
    #[test]
    fn a_running_rows_indicators_replace_the_sign_up_markers() {
        use super::super::indicators::{Drawn, LOOKS};
        use crate::skate2_arrows::{Arrows, Ribbon};
        let mut d = CareerData::default();
        let row = Row { world: "dist_university".into(), location: "l".into(), global: signup::SIGNUP, indicator: "follow".into(), ..Row::default() };
        d.rows.insert("ftl_univ_02".into(), row);
        d.locators.insert("l".into(), super::super::data::Locator { map: String::new(), matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [1., 2., 3., 1.]], slots: Vec::new() });
        d.worlds.insert("dist_university".into(), Some("maps/University.skate".into()));
        let mut career = Career::open(None, &scratch("indicators"));
        let mut s = CareerState::new(Arc::new(d));
        s.rules.active.push("ftl_univ_02".into());
        career.state = Some(s);
        career.running = true;
        let mut app = App::new();
        app.insert_resource(career)
            .insert_resource(crate::map_transition::CurrentMap { path: Some("C:/x/maps/University.skate".into()), name: String::new(), spawn: [0.; 3], heading: 0., generation: 1 })
            .init_resource::<crate::match_core::Match>()
            .init_resource::<Arrows>()
            .init_resource::<super::super::lesson_run::LessonRun>()
            .init_resource::<super::super::follow_run::FollowRun>()
            .init_resource::<Drawn>()
            .add_systems(Update, draw_markers);
        app.update();
        let wanted = |app: &App| app.world().resource::<Arrows>().wanted.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(wanted(&app), ["career:follow:default"]);
        // 1108d P14 / P15: the sign-up marker is a look of the career's own file, never Skate 2's signup.json.
        assert!(app.world().resource::<Arrows>().more.iter().all(|m| m.starts_with("private/skate3-career/")), "{:?}", app.world().resource::<Arrows>().more);
        let at = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [5., 3., 0., 1.]];
        let ribbon = Ribbon { glow: "g.png".into(), darken: "b.png".into(), points: vec![[0., 0., 0.], [1., 0., 0.]], closed: false, profile: crate::skate2_arrows::Profile::DEFAULT };
        app.world_mut().resource_mut::<super::super::follow_run::FollowRun>().pending = Some("ftl_univ_02".into());
        *app.world_mut().resource_mut::<Drawn>() = Drawn { markers: vec![("career:arrow_nonfade:default".into(), at)], ribbons: vec![ribbon.clone()] };
        app.update();
        assert_eq!(wanted(&app), ["career:arrow_nonfade:default"], "the sign-up hidden while the row runs");
        assert_eq!(app.world().resource::<Arrows>().ribbons, [ribbon]);
        assert!(app.world().resource::<Arrows>().more.iter().any(|m| m == LOOKS), "the career's looks");
        app.world_mut().resource_mut::<super::super::follow_run::FollowRun>().pending = None;
        app.world_mut().resource_mut::<super::super::lesson_run::LessonRun>().pending = Some("tut_sksc_01".into());
        *app.world_mut().resource_mut::<Drawn>() = Drawn::default();
        app.update();
        assert!(wanted(&app).is_empty() && app.world().resource::<Arrows>().ribbons.is_empty(), "a lesson hides them too");
        app.world_mut().resource_mut::<super::super::lesson_run::LessonRun>().pending = None;
        app.update();
        assert_eq!(wanted(&app), ["career:follow:default"], "back with the row's end");
    }

    #[test]
    fn bests_keep_the_highest_score() {
        let mut s = CareerState::new(Arc::new(CareerData::default()));
        keep_best(&mut s, "r", Outcome::Owned, 500);
        keep_best(&mut s, "r", Outcome::Owned, 200);
        assert_eq!(s.bests["r"], Best { score: 500.0, level: Level::Owned as u32 });
        keep_best(&mut s, "r", Outcome::Killed, 100);
        assert_eq!(s.bests["r"], Best { score: 500.0, level: Level::Killed as u32 });
        keep_best(&mut s, "q", Outcome::Abandoned, 900);
        assert!(!s.bests.contains_key("q"));
    }

    #[test]
    fn the_launch_map_follows_place() {
        let dir = scratch("launch");
        let mut career = Career::open(None, &dir);
        let root = Path::new("C:/assets");
        assert_eq!(launch_map(&career, root, Some(Path::new("C:/assets/maps/Default.skate"))).unwrap(), Path::new("C:/assets/maps/Default.skate"));
        let mut s = CareerState::new(Arc::new(CareerData::default()));
        s.place = Some(super::super::core::Place { world: Some("dist_university".into()), map: "maps/University.skate".into(), location: None });
        career.state = Some(s);
        assert_eq!(launch_map(&career, root, None).unwrap(), root.join("maps/University.skate"));
    }

    #[test]
    fn a_new_install_starts_a_new_career_with_retails_reset() {
        let dir = scratch("new");
        let mut d = CareerData::default();
        d.rows.insert("tut_sksc_01".into(), Row::default());
        let career = Career::open(Some(Arc::new(d)), &dir);
        assert!(career.state.as_ref().unwrap().new_career);
        assert!(!career.store.everything, "a new career earns its items");
        assert!(career.store.earned_retail(unlocks::CHARACTERS, "shingo"));
    }

    #[test]
    fn a_returning_install_without_unlocks_keeps_everything() {
        let dir = scratch("upgrade");
        std::fs::write(dir.join("career.json"), r#"{"intro_done": true, "team_name": "t", "tutorial": true}"#).unwrap();
        let mut career = Career::open(Some(Arc::new(CareerData::default())), &dir);
        assert!(career.store.everything);
        assert_eq!(career.core.pending_signup(), Some("tut_sksc_01"));
        career.save();
        crate::saves::flush();
        assert!(dir.join(save::FILE).is_file());
        assert!(dir.join(unlocks::FILE).is_file());
    }

    #[test]
    fn coach_frank_yes_loads_the_school_then_signs_up_tut_sksc_01() {
        let mut d = CareerData::default();
        d.fe_locations.schoolstart = super::super::data::Place { world: "dist_skateschool".into(), location: "tele_world_to_school_dest_locator_01".into() };
        d.fe_locations.gamestart = super::super::data::Place { world: "dist_university".into(), location: "ftl_univ_02_challengelocator_01".into() };
        let d = Arc::new(d);
        for (tutorial, world, row) in [(true, "dist_skateschool", "tut_sksc_01"), (false, "dist_university", "ftl_univ_02")] {
            let mut s = CareerState::new(d.clone());
            s.new_career = true;
            let mut core = Core::default();
            start_new(&mut s, &mut core, tutorial);
            let Some(Step::Teleport { world: w, .. }) = core.next(&Ready::default(), &mut s) else { panic!("the load comes first") };
            assert_eq!(w, world);
            assert_eq!(core.pending_signup(), Some(row));
        }
        let mut s = CareerState::new(d);
        let mut core = Core::default();
        start_new(&mut s, &mut core, true);
        assert_eq!(core.pending_signup(), None, "a returning career never restarts");
    }

    #[test]
    fn a_returning_career_starts_at_place() {
        let mut s = CareerState::new(Arc::new(CareerData::default()));
        let mut core = Core::default();
        resume(&mut s, &mut core);
        assert!(core.next(&Ready::default(), &mut s).is_none(), "no place: where the boot left it");
        s.place = Some(super::super::core::Place { world: Some("dist_university".into()), map: "maps/University.skate".into(), location: Some("l".into()) });
        resume(&mut s, &mut core);
        let Some(Step::Teleport { world, .. }) = core.next(&Ready::default(), &mut s) else { panic!("back to the place") };
        assert_eq!(world, "dist_university");
        assert_eq!(core.pending_signup(), None, "nothing pending comes back");
    }

    /// D4: an old install (career.json with intro_done, no skate3-career.json) begins by its saved answer (Yes: Skate
    /// School's tut_sksc_01, No: ftl_univ_02); with none (`tutorial: null`) it waits for the boot's Coach Frank question,
    /// whose answer begins it once.
    #[test]
    fn an_old_install_upgrades_by_its_answer() {
        for (saved, first) in [("true", Some("tut_sksc_01")), ("false", Some("ftl_univ_02")), ("null", None)] {
            let dir = scratch(&format!("upgrade-{saved}"));
            std::fs::write(dir.join("career.json"), format!(r#"{{"intro_done": true, "team_name": "t", "tutorial": {saved}}}"#)).unwrap();
            let career = Career::open(Some(Arc::new(CareerData::default())), &dir);
            assert_eq!(career.core.pending_signup(), first, "{saved}");
            assert_eq!(career.coach_frank, first.is_none(), "{saved}: the question is asked");
        }
        let dir = scratch("upgrade-answer");
        std::fs::write(dir.join("career.json"), r#"{"intro_done": true, "team_name": "t", "tutorial": null}"#).unwrap();
        let mut career = Career::open(Some(Arc::new(CareerData::default())), &dir);
        coach_frank_answered(&mut career, false);
        assert_eq!((career.core.pending_signup(), career.coach_frank), (Some("ftl_univ_02"), false));
        career.core.drop_pending();
        coach_frank_answered(&mut career, true);
        assert_eq!(career.core.pending_signup(), None, "once");
    }

    /// Spec 11.4: a returning career whose place is a map-library map comes back with that map to load at its spawn
    /// (nothing to teleport to); a career world's place teleports; the map already up loads nothing.
    #[test]
    fn a_map_library_place_loads_at_its_spawn_on_resume() {
        let mut s = CareerState::new(Arc::new(CareerData::default()));
        let mut core = Core::default();
        s.place = Some(super::super::core::Place { world: None, map: "maps/Custom_Park.skate".into(), location: None });
        assert_eq!(resume(&mut s, &mut core).as_deref(), Some("maps/Custom_Park.skate"));
        assert!(core.next(&Ready::default(), &mut s).is_none(), "no teleport");
        s.place = Some(super::super::core::Place { world: Some("dist_university".into()), map: "maps/University.skate".into(), location: Some("l".into()) });
        assert_eq!(resume(&mut s, &mut core), None);
        assert!(matches!(core.next(&Ready::default(), &mut s), Some(Step::Teleport { .. })));
        assert!(resume_load("maps/Custom_Park.skate", "C:/assets/maps/University.skate"));
        assert!(!resume_load("maps/Custom_Park.skate", "C:/assets/maps/Custom_Park.skate"), "already up");
    }

    /// 1108d P14 (0x82D54244..0x82D542FC -> 0x82D4F0B0): a row's marker is its SignUpIndicator's look in the style
    /// "default" at its Location's own matrix (the type's Offset is the look's); a row without one has none.
    #[test]
    fn markers_show_active_signup_rows_and_hide_in_a_challenge() {
        let mut d = CareerData::default();
        d.rows.insert(
            "ftl_univ_02".into(),
            Row { world: "dist_university".into(), location: "l".into(), global: signup::SIGNUP, indicator: "follow".into(), ..Row::default() },
        );
        d.rows.insert("goto_x".into(), Row { world: "dist_university".into(), location: "l".into(), global: signup::SIGNUP, ..Row::default() });
        let mut matrix = [[0.0; 4]; 4];
        matrix[3] = [1.0, 2.0, 3.0, 1.0];
        d.locators.insert("l".into(), super::super::data::Locator { map: String::new(), matrix, slots: Vec::new() });
        let mut career = Career::open(None, &scratch("markers"));
        let mut s = CareerState::new(Arc::new(d));
        s.rules.active.push("ftl_univ_02".into());
        s.rules.active.push("goto_x".into());
        career.state = Some(s);
        assert!(markers(&career, Some("dist_university"), false).is_empty(), "not before the career runs");
        career.running = true;
        let m = markers(&career, Some("dist_university"), false);
        assert_eq!(m.len(), 1, "goto_x has no SignUpIndicator");
        assert_eq!(m[0].0, "career:follow:default");
        assert_eq!(m[0].1[3], [1.0, 2.0, 3.0, 1.0], "the Location's own matrix");
        assert!(markers(&career, Some("dist_university"), true).is_empty(), "hidden in a challenge");
        assert!(markers(&career, Some("dist_skateschool"), false).is_empty(), "another world");
    }

    /// Review Focus 5 (stage1_teleport 3.5): Sign up on an owned lesson from the Challenge Map replays it with no poster
    /// (the row starts there: the glue's StartRow) and its win records nothing new: no pay, no armed action fired, so no
    /// 101 either.
    #[test]
    fn signing_up_an_owned_lesson_replays_it_and_pays_nothing() {
        use super::super::data::{Action, Locator, Payout};
        let mut d = CareerData::default();
        let own = Payout { cash: 0, boards: 5, rewards: Vec::new() };
        d.rows.insert("tut_sksc_01".into(), Row { world: "dist_skateschool".into(), location: "l".into(), own, ..Row::default() });
        d.locators.insert("l".into(), Locator { map: String::new(), matrix: [[0.0; 4]; 4], slots: Vec::new() });
        d.worlds.insert("dist_skateschool".into(), Some("maps/SkateSchool.skate".into()));
        d.actions.push(Action { name: "skateschool_complete_02".into(), conditions: vec![(2, "tut_sksc_01".into(), 1)], ..Action::default() });
        let mut career = Career::open(None, &scratch("replay"));
        let mut s = CareerState::new(Arc::new(d));
        s.rules.owned.push("tut_sksc_01".into());
        s.rules.actions_active.push("skateschool_complete_02".into());
        career.state = Some(s);
        career.map_pick = Some(("tut_sksc_01".into(), 0));
        let pick = take_map_pick(&mut career, "C:/assets/maps/SkateSchool.skate").expect("the map's Sign up");
        assert_eq!((pick.row.as_str(), pick.start, pick.map.is_none()), ("tut_sksc_01", true, true), "it starts here, no load");
        assert!(career.map_pick.is_none() && career.shown.is_none() && career.core.pending_signup().is_none(), "no poster");
        let state = career.state.as_mut().unwrap();
        let d = state.data.clone();
        let (paid, fired) = state.rules.record(&d, "tut_sksc_01", Outcome::Owned);
        assert_eq!((paid, fired), (super::super::rules::Paid::default(), Vec::new()));
        assert_eq!(state.rules.actions_active, ["skateschool_complete_02"], "nothing fired");
    }

    /// A career with `ftl_univ_02` active in dist_university (one marker) and an action "armed" with no condition.
    fn free_play_career() -> Career {
        let mut d = CareerData::default();
        d.rows.insert(
            "ftl_univ_02".into(),
            Row { world: "dist_university".into(), location: "l".into(), global: signup::SIGNUP, indicator: "follow".into(), ..Row::default() },
        );
        d.locators.insert("l".into(), super::super::data::Locator { map: String::new(), matrix: [[0.0; 4]; 4], slots: Vec::new() });
        d.actions.push(super::super::data::Action { name: "armed".into(), ..super::super::data::Action::default() });
        let mut career = Career::open(None, &scratch("freeplay"));
        let mut s = CareerState::new(Arc::new(d));
        s.rules.active.push("ftl_univ_02".into());
        career.state = Some(s);
        career
    }

    /// freeplay 1.4 / 2.6: Go Skate! sets mode 3 and the mode exit (0x82D527F0) runs at once: the pending sign-up and
    /// the markers go; nothing loads a world or moves the skater.
    #[test]
    fn go_skate_clears_markers_prompts_and_a_pending_signup_and_loads_no_world() {
        use super::super::freeplay::{self, FreePlay, Pick, Settings};
        let world = Some("dist_university");
        let mut career = free_play_career();
        assert!(!mode_edge(&mut career, true), "the career runs: no exit");
        career.core.set_auto_signup("ftl_univ_02");
        assert_eq!(markers(&career, world, false).len(), 1);
        let switch = freeplay::go_skate(&mut FreePlay::default(), &Settings::default(), Pick::You);
        assert!(switch.mode_exit);
        let runs = mode::career_runs(true, switch.mode, false, false, world);
        assert!(mode_edge(&mut career, runs), "ModeExit");
        assert_eq!(career.core.pending_signup(), None, "the pending sign-up is dropped");
        assert!(markers(&career, world, false).is_empty(), "no markers or prompts in Free Play");
        assert!(!mode_edge(&mut career, runs), "once");
        assert!(career.core.next(&Ready::default(), career.state.as_mut().unwrap()).is_none(), "no world load or move");
    }

    /// freeplay 7: Resume Career sets mode 1; the next frame the SU enter rebuilds the markers in place and the
    /// progression root re-evaluates the armed actions (0x827CCFA0 with flags 4); no world load, no move.
    #[test]
    fn resume_career_rebuilds_the_markers_in_place() {
        use super::super::cheats::Cheats;
        use super::super::freeplay::{self, FreePlay};
        let world = Some("dist_university");
        let mut career = free_play_career();
        career.state.as_mut().unwrap().rules.actions_active.push("armed".into());
        let place = career.state.as_ref().unwrap().place.clone();
        assert!(!mode_edge(&mut career, false), "in Free Play");
        let switch = freeplay::resume_career(&mut FreePlay::default(), &mut Cheats::default());
        let runs = mode::career_runs(true, switch.mode, false, false, world);
        assert!(!mode_edge(&mut career, runs), "entering sends no ModeExit");
        assert_eq!(markers(&career, world, false).len(), 1, "one marker per active row, rebuilt");
        let s = career.state.as_ref().unwrap();
        assert!(s.rules.actions_active.is_empty(), "the armed action that holds fired on the enter");
        assert!(s.runner.busy(), "its graph is queued");
        assert_eq!(s.place, place, "no move");
    }

    /// freeplay2 Q3: play time counts in Free Play too (PlayerTimeManager 0x827C51E0 runs in every mode but Party Play).
    /// Achievements: the port awards them only through the career script (Task 13), which Free Play does not run.
    #[test]
    fn play_time_counts_in_free_play() {
        let mut career = Career::open(None, &scratch("playtime"));
        career.state = Some(CareerState::new(Arc::new(CareerData::default())));
        let mut app = App::new();
        app.insert_resource(career).insert_resource(GameMode::ProfileFreeSkate).insert_resource(Time::<()>::default());
        app.add_systems(Update, count_playtime);
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(2));
        app.update();
        assert_eq!(app.world().resource::<Career>().state.as_ref().unwrap().playtime, 2.);
    }

    /// freeplay2 Q3 (0x827CF960, no mode gate): a world load in Free Play is an arrival that writes `place`; an
    /// in-world teleport (0x826494C8) posts no arrival, and the Challenge Map's move in place sends no WorldChanged.
    #[test]
    fn a_world_load_in_free_play_writes_place_and_an_in_world_teleport_does_not() {
        let mut d = CareerData::default();
        d.worlds.insert("dist_university".into(), Some("maps/University.skate".into()));
        let place = mode::arrival(Requester::MapLibrary, &d, "maps/University.skate", None).expect("an arrival");
        assert_eq!(place.world.as_deref(), Some("dist_university"));
        assert_eq!(mode::arrival(Requester::Startup, &d, "maps/University.skate", None), None);
    }

    fn arrival_app(career: Career, dir: &Path, map: &str, requester: Requester) -> App {
        let root = dir.join("assets");
        let mut transition = MapTransition::default();
        transition.request_by(crate::map_library::Entry { label: "m".into(), path: Some(root.join(map)) }, requester);
        let config = crate::config::Config {
            asset_root: root.clone(),
            verification_capture: None,
            map: None,
            map_path: None,
            difficulty: Default::default(),
            check_assets: false,
            start_paused: false,
            multiplayer: Default::default(),
            map_fingerprint: 0,
            teleport: None,
            hero_clip: None,
            skate2_physics_dir: None,
            physics_override: None,
        };
        let current = crate::map_transition::CurrentMap { path: Some(root.join(map)), name: String::new(), spawn: [0.; 3], heading: 0., generation: 1 };
        let mut app = App::new();
        app.add_message::<WorldChanged>().insert_resource(career).insert_resource(transition).insert_resource(current).insert_resource(config);
        app.add_systems(Update, arrivals);
        app
    }

    /// C1 (review 11-07): a map-library arrival before the new career's start has run (its first auto sign-up not yet
    /// issued, starting_action's stategraph still queued) writes no save, so quitting there cannot leave
    /// `fired: [starting_action]` with no rows for good; `place` is still kept in memory. Once the start has run, an
    /// arrival writes `place` and autosaves (spec 6.0).
    #[test]
    fn an_arrival_saves_nothing_until_the_careers_start_has_run() {
        let dir = scratch("arrival-start");
        let mut career = Career::open(None, &dir);
        let mut s = CareerState::new(Arc::new(CareerData::default()));
        s.new_career = true;
        s.rules.actions_fired.push("starting_action".into());
        s.runner.queue(super::super::rules::Fired { action: "starting_action".into(), stategraph: "starting_action".into() });
        career.state = Some(s);
        let mut app = arrival_app(career, &dir, "maps/Skate_2_New_San_Vanelona.skate", Requester::MapLibrary);
        app.world_mut().write_message(WorldChanged { generation: 1 });
        app.update();
        crate::saves::flush();
        assert!(!dir.join(save::FILE).exists(), "no save while the start has not run");
        let place = app.world().resource::<Career>().state.as_ref().unwrap().place.clone();
        assert_eq!(place.map(|p| p.map).as_deref(), Some("maps/Skate_2_New_San_Vanelona.skate"), "place is kept in memory");
        {
            let mut career = app.world_mut().resource_mut::<Career>();
            let s = career.state.as_mut().unwrap();
            s.new_career = false;
            s.runner = super::super::progression::Runner::new();
        }
        app.world_mut().write_message(WorldChanged { generation: 2 });
        app.update();
        crate::saves::flush();
        assert!(dir.join(save::FILE).exists(), "an arrival after the start autosaves");
    }

    /// D7 / spec 9 (review 11-07): an arrival the career asked for (a teleport, a row's start) saves the locator it was
    /// moving to as `place.location`, so the next launch comes back to it.
    #[test]
    fn a_career_load_saves_its_locator_as_place() {
        let dir = scratch("arrival-locator");
        let mut d = CareerData::default();
        d.worlds.insert("dist_skateschool".into(), Some("maps/SkateSchool.skate".into()));
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(Arc::new(d)));
        career.arriving = Some("tele_world_to_school_dest_locator_01".into());
        let mut app = arrival_app(career, &dir, "maps/SkateSchool.skate", Requester::Career);
        app.world_mut().write_message(WorldChanged { generation: 1 });
        app.update();
        let career = app.world().resource::<Career>();
        let place = career.state.as_ref().unwrap().place.clone().unwrap();
        assert_eq!((place.world.as_deref(), place.location.as_deref()), (Some("dist_skateschool"), Some("tele_world_to_school_dest_locator_01")));
        assert_eq!(career.arriving, None, "taken");
    }

    /// I10 (review 11-07): an install with settings but no career.json is a returning boot (boot.rs first_boot writes
    /// intro_done), so the career opens as that boot leaves it: an upgrade asking Coach Frank's question, not a new
    /// career waiting for an opening that never runs.
    #[test]
    fn a_returning_install_without_career_json_opens_as_the_boot_leaves_it() {
        let dir = scratch("no-career-json");
        std::fs::write(dir.join("graphics.json"), "{}").unwrap();
        let career = Career::open(Some(Arc::new(CareerData::default())), &dir);
        assert!(!career.state.as_ref().unwrap().new_career, "not a new career");
        assert!(career.coach_frank, "the boot asks Coach Frank's question");
    }

    /// I6 (review 11-07): off a career world the career's own moves still go: the opening's load into the school (or
    /// University) comes out while paused, once, and not while another load is under way.
    #[test]
    fn the_openings_world_load_goes_off_a_career_world() {
        let mut d = CareerData::default();
        d.fe_locations.schoolstart = super::super::data::Place { world: "dist_skateschool".into(), location: "tele_world_to_school_dest_locator_01".into() };
        let mut s = CareerState::new(Arc::new(d));
        s.new_career = true;
        let mut core = Core::default();
        start_new(&mut s, &mut core, true);
        assert_eq!(core.next_move(true), None, "not while a load is under way");
        let Some(Step::Teleport { world, .. }) = core.next_move(false) else { panic!("the opening's load goes while paused") };
        assert_eq!(world, "dist_skateschool");
        assert_eq!(core.next_move(false), None, "once");
    }

    /// I6 / D4 (review 11-07): an upgraded install's career starts with its first world's load, as a new career's
    /// opening does (the saved answer picks the school or University).
    #[test]
    fn an_upgrade_loads_its_first_world() {
        let dir = scratch("upgrade-world");
        std::fs::write(dir.join("career.json"), r#"{"intro_done": true, "team_name": "t", "tutorial": true}"#).unwrap();
        let mut d = CareerData::default();
        d.fe_locations.schoolstart = super::super::data::Place { world: "dist_skateschool".into(), location: "tele_world_to_school_dest_locator_01".into() };
        let mut career = Career::open(Some(Arc::new(d)), &dir);
        let Some(Step::Teleport { world, .. }) = career.core.next_move(false) else { panic!("the first world's load") };
        assert_eq!(world, "dist_skateschool");
        assert_eq!(career.core.pending_signup(), Some("tut_sksc_01"));
    }

    /// I4 (review 11-07): off the career (online, Party Play, a Skate 1/2 map) its screen is not drawn and reads no
    /// pad; it comes back when the career runs again.
    #[test]
    fn a_career_screen_waits_while_the_career_is_paused() {
        let mut career = Career::open(None, &scratch("paused-screen"));
        career.shown = Some(yes_no(&CareerData::default(), "t", "d"));
        assert!(super::super::popups::waiting(&career).is_none(), "paused");
        mode_edge(&mut career, true);
        assert!(super::super::popups::waiting(&career).is_some(), "back");
    }

    /// I4 (review 11-07): the Start menu waits for a career screen to be answered.
    #[test]
    fn the_start_menu_waits_for_a_career_screen() {
        let mut career = Career::open(None, &scratch("start-blocked"));
        mode_edge(&mut career, true);
        assert!(!start_blocked(Some(&career)), "nothing shown");
        career.shown = Some(yes_no(&CareerData::default(), "t", "d"));
        assert!(start_blocked(Some(&career)), "a career screen is up");
        assert!(!start_blocked(None));
    }

    /// I4 (review 11-07): leaving the career drops a sign-up poster that is up with the pending sign-up (mode exit
    /// 0x82D527F0); a script popup waits for the career's return.
    #[test]
    fn leaving_the_career_drops_a_shown_sign_up_poster() {
        // I11 (review 11-07, signup.rs 250): the glue's own poster (Career.shown), and the row's marker after it.
        let world = Some("dist_university");
        let mut career = free_play_career();
        mode_edge(&mut career, true);
        career.shown = Some(Shown { asking: Asking::Step(Step::Poster("ftl_univ_02".into())), text: "#t".into(), options: ACCEPT_DECLINE, cancelable: true });
        assert!(markers(&career, world, false).is_empty(), "no marker under the poster");
        assert!(mode_edge(&mut career, false), "ModeExit");
        assert_eq!(career.shown, None, "the poster goes with the pending sign-up");
        assert!(markers(&career, world, false).is_empty(), "none while the career is paused");
        mode_edge(&mut career, true);
        assert_eq!(markers(&career, world, false).len(), 1, "the row stays active: its marker is back");
        mode_edge(&mut career, false);
        career.shown = Some(yes_no(&CareerData::default(), "t", "d"));
        mode_edge(&mut career, true);
        mode_edge(&mut career, false);
        assert!(career.shown.is_some(), "a script popup waits");
    }

    /// I11 (review 11-07, stage.rs 182): the stage-1 stop as the export makes it, through the glue: ftl_univ_03's
    /// trigger_reda_leave group plays its NIS and holds its TeleportLocalPlayer into dist_startpark_progression (saved at
    /// once); every later step of the sequence is held too (a group, film_univ_09's poster), the autosave still runs,
    /// and the notice is due once.
    #[test]
    fn the_stage_one_stop_holds_the_rest_of_the_sequence() {
        use super::super::data::{Event, State, StateGraph};
        use super::super::save::HeldStep;
        let dir = scratch("stage-stop");
        let ev = |kind, a: &str, w: &str| Event { kind, args: vec![a.into(), w.into()], flags: 0 };
        let mut d = CareerData::default();
        let events = vec![ev(5, "03_Reda_Leaves_Shingo", ""), ev(8, "tele_chan_to_start_prog_dest_locator_01", "dist_startpark_progression")];
        let states = [("trigger_reda_leave".to_owned(), State { handlers: Default::default(), events })].into_iter().collect();
        d.stategraphs.insert("ftl_univ_03".into(), StateGraph { initial: "initial".into(), states });
        d.rows.insert("film_univ_09".into(), Row { world: "dist_startpark_progression".into(), ..Row::default() });
        let d = Arc::new(d);
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(d.clone()));
        let reda = Step::Present { graph: "ftl_univ_03".into(), state: "trigger_reda_leave".into() };
        assert!(!hold(&mut career, &d, &reda), "the group itself plays");
        present(&mut career, &d, &reda);
        let run = career.presenting.as_ref().expect("the group plays");
        assert_eq!(run.step, reda);
        let teleport = HeldStep::Teleport { location: "tele_chan_to_start_prog_dest_locator_01".into(), world: "dist_startpark_progression".into() };
        crate::saves::flush();
        let crate::saves::Loaded::Loaded(saved) = save::load(&dir) else { panic!("saved at once") };
        assert_eq!(saved.held.map(|h| h.steps), Some(vec![teleport.clone()]));
        assert!(hold(&mut career, &d, &Step::Present { graph: "milestone_1".into(), state: "s".into() }), "a later group");
        assert!(!hold(&mut career, &d, &Step::Autosave), "the autosave runs");
        assert!(hold(&mut career, &d, &Step::Poster("film_univ_09".into())));
        let state = career.state.as_mut().unwrap();
        let steps = &state.held.as_ref().unwrap().steps;
        assert_eq!((steps.len(), &steps[0], &steps[2]), (3, &teleport, &HeldStep::Poster("film_univ_09".into())));
        assert!(stage_notice(state, &career.core).is_some(), "the notice");
        assert!(stage_notice(state, &career.core).is_none(), "once");
    }

    /// Review 11-08 N5 (stage1_nis 9; career_flow Q2 steps 7-10): the stage-1 stop saves nothing before the sequence's
    /// own autosave, so quitting during 03_Reda_Leaves_Shingo leaves the pre-row save and the row is played again, as
    /// retail keeps its pre-row save. The autosave then keeps every step held so far, a step held after it
    /// (film_univ_09's poster, an auto sign-up's) is saved at once, and the stop notice waits for the sequence's end.
    #[test]
    fn the_stage_stop_saves_nothing_before_the_sequences_autosave() {
        use super::super::data::{Event, State, StateGraph};
        use super::super::save::HeldStep;
        let dir = scratch("stop-autosave");
        let ev = |kind, a: &str, w: &str| Event { kind, args: vec![a.into(), w.into()], flags: 0 };
        let mut d = CareerData::default();
        let events = vec![ev(5, "03_Reda_Leaves_Shingo", ""), ev(8, "tele_chan_to_start_prog_dest_locator_01", "dist_startpark_progression")];
        let states = [("trigger_reda_leave".to_owned(), State { handlers: Default::default(), events })].into_iter().collect();
        d.stategraphs.insert("ftl_univ_03".into(), StateGraph { initial: "initial".into(), states });
        d.rows.insert("ftl_univ_03".into(), Row { world: "dist_university".into(), ..Row::default() });
        d.rows.insert("film_univ_09".into(), Row { world: "dist_startpark_progression".into(), ..Row::default() });
        let d = Arc::new(d);
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(d.clone()));
        // ftl_univ_03's result: its sequence runs, its autosave is still to come.
        record(&mut career, "ftl_univ_03", Outcome::Owned, 0);
        let reda = Step::Present { graph: "ftl_univ_03".into(), state: "trigger_reda_leave".into() };
        present(&mut career, &d, &reda);
        assert!(career.presenting.is_some(), "the NIS plays");
        crate::saves::flush();
        assert!(!dir.join(save::FILE).exists(), "quitting during the NIS keeps the pre-row save (none here)");
        let intro = Step::Present { graph: "ftl_univ_03".into(), state: "trigger_startpark_intro".into() };
        assert!(hold(&mut career, &d, &intro), "the next group is held");
        crate::saves::flush();
        assert!(!dir.join(save::FILE).exists(), "nor after it");
        assert!(stage_notice(career.state.as_mut().unwrap(), &career.core).is_none(), "the notice waits for the sequence's end");
        // The sequence's autosave (as drive closes it).
        let state = career.state.as_mut().unwrap();
        assert_eq!(career.core.next(&Ready::default(), state), Some(Step::Autosave));
        career.core.done(&Step::Autosave, state);
        career.save();
        crate::saves::flush();
        let teleport = HeldStep::Teleport { location: "tele_chan_to_start_prog_dest_locator_01".into(), world: "dist_startpark_progression".into() };
        let held = |dir: &Path| match save::load(dir) {
            crate::saves::Loaded::Loaded(s) => s.held.map(|h| h.steps).unwrap_or_default(),
            _ => panic!("no save"),
        };
        assert_eq!(held(&dir), [teleport.clone(), HeldStep::Present("ftl_univ_03/trigger_startpark_intro".into())], "the autosave keeps them");
        // film_univ_09's poster comes after the autosave: saved at once.
        assert!(hold(&mut career, &d, &Step::Poster("film_univ_09".into())));
        crate::saves::flush();
        assert_eq!(held(&dir).len(), 3, "the late hold is saved at once");
        let state = career.state.as_mut().unwrap();
        assert_eq!(career.core.next(&Ready::default(), state), None, "the sequence ends");
        assert!(stage_notice(career.state.as_mut().unwrap(), &career.core).is_some(), "then the notice");
    }

    /// Review 11-08 N3 (INFERRED, OQ7): the Start menu does not open while a career presentation group plays (an NIS; the
    /// Challenge Map, Free Play and Party Play are reached from the menu), as the engine's own Skate 3 modes keep it shut
    /// under a presentation (Match::pause_disabled, skate3_film.rs 1679).
    #[test]
    fn the_start_menu_waits_for_a_career_presentation() {
        let mut career = Career::open(None, &scratch("start-presenting"));
        mode_edge(&mut career, true);
        let step = Step::Present { graph: "g".into(), state: "s".into() };
        career.presenting = Some(super::super::present_run::PresentRun::start(step, Vec::new(), PathBuf::new()));
        assert!(start_blocked(Some(&career)), "a group plays");
        career.presenting = None;
        assert!(!start_blocked(Some(&career)));
    }

    /// Review 11-08 N2: under the Start menu (and what it opens over play: Extras and its keyboard, Edit Skaters, the
    /// Challenge Map) or the Create-a-Skater room, the career reads no sign-up or teleport press and its sequence waits.
    #[test]
    fn the_career_reads_no_press_under_the_start_menu() {
        let mut menu = crate::graphics_menu::test_menu();
        assert!(!menu_up(Some(&menu), None), "play");
        menu.open = true;
        assert!(menu_up(Some(&menu), None), "the Start menu");
        let mut parts = crate::customiser_parts::Parts::default();
        parts.library.defaults.insert("male".into(), serde_json::json!({"gender": "male", "selections": {}}));
        let mut room = crate::customiser::Customiser::for_test(&parts, Vec::new(), "male");
        assert!(menu_up(None, Some(&room)), "the Create-a-Skater room");
        room.open = false;
        assert!(!menu_up(None, Some(&room)) && !menu_up(None, None));
    }

    /// I7 (review 11-07, spec 14): once something is held, the stage-stop notice goes on screen (an OK popup), once.
    #[test]
    fn the_stage_stop_notice_is_shown_once() {
        use super::super::save::{Held, HeldStep};
        let mut s = CareerState::new(Arc::new(CareerData::default()));
        let idle = Core::default();
        assert_eq!(stage_notice(&mut s, &idle), None, "nothing held");
        s.held = Some(Held { steps: vec![HeldStep::Poster("film_univ_09".into())], notice_shown: false });
        let shown = stage_notice(&mut s, &idle).expect("the notice");
        assert_eq!((shown.asking, shown.text.as_str(), shown.options), (Asking::Notice, stage::STOP_NOTICE, OK));
        assert_eq!(stage_notice(&mut s, &idle), None, "once");
    }

    /// I7 (review 11-07): a step held at the stage stop (film_univ_09's poster, after the autosave) is saved at once.
    #[test]
    fn a_held_step_is_saved_at_once() {
        let dir = scratch("held-save");
        let mut d = CareerData::default();
        d.rows.insert("film_univ_09".into(), super::super::data::Row { world: "dist_startpark_progression".into(), ..Default::default() });
        let d = Arc::new(d);
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(d.clone()));
        assert!(hold(&mut career, &d, &Step::Poster("film_univ_09".into())), "held");
        crate::saves::flush();
        let crate::saves::Loaded::Loaded(saved) = save::load(&dir) else { panic!("saved at once") };
        assert_eq!(saved.held.unwrap().steps, [super::super::save::HeldStep::Poster("film_univ_09".into())]);
    }

    /// Spec 6.2 (review 11-07): the keyboard's Up arrow signs up as the pad's D-pad Up does.
    #[test]
    fn the_keyboard_up_arrow_signs_up_too() {
        let mut keys = ButtonInput::<KeyCode>::default();
        assert!(!signup_pressed(0, &keys));
        assert!(signup_pressed(1, &keys), "D-pad Up");
        keys.press(KeyCode::ArrowUp);
        assert!(signup_pressed(0, &keys), "the Up arrow");
    }

    /// Spec 6.2 (review 11-07) / SI3: inside a row's box with the system ready, the prompt names the row; with the
    /// challenge system idle but its ready list not (0x82D531A0 state 1), it waits on the same title; while a challenge
    /// runs or out of range, there is none.
    #[test]
    fn the_sign_up_prompt_names_the_row_in_range() {
        use super::super::prompt::SignUp;
        let mut d = CareerData::default();
        d.rows.insert("tut_sksc_02".into(), super::super::data::Row { title: "ID_OLLIE".into(), ..Default::default() });
        d.strings.insert("ID_OLLIE".into(), "Ollie Timing".into());
        let near = vec!["tut_sksc_02".to_owned()];
        assert_eq!(signup_prompt(&d, &near, true, true), Some(SignUp { title: "Ollie Timing".into(), ..SignUp::default() }));
        assert_eq!(signup_prompt(&d, &near, true, false), Some(SignUp { title: "Ollie Timing".into(), wait: true, ..SignUp::default() }), "Please wait");
        assert_eq!(signup_prompt(&d, &near, false, true), None, "a challenge runs");
        assert_eq!(signup_prompt(&d, &[], true, true), None, "out of range");
        // SI3 (0x82665DA0 / 0x82665E88): several rows in range show retail's multiple sign-up title; one Own the Spot row
        // its own state.
        d.rows.insert("ots_univ_01".into(), super::super::data::Row { title: "ID_SPOT".into(), kind: signup::OWN_THE_SPOT, ..Default::default() });
        let both = vec!["tut_sksc_02".to_owned(), "ots_univ_01".to_owned()];
        assert_eq!(signup_prompt(&d, &both, true, true).map(|p| p.title).as_deref(), Some(signup::PICKER_TITLE));
        assert_eq!(signup_prompt(&d, &both, true, false).map(|p| (p.title, p.wait)), Some((signup::PICKER_TITLE.to_owned(), true)));
        assert_eq!(signup_prompt(&d, &["ots_univ_01".to_owned()], true, true), Some(SignUp { title: "ID_SPOT".into(), spot: true, ..SignUp::default() }));
    }

    /// SI3: in a row's box a wipeout (the HOM manager, 0x82568FA8) or the progression's own work (0x827CFAE0) shows Please
    /// wait; a load, a front-end screen or a presentation hides the prompt (the HUD's masks); a challenge running shows
    /// none.
    #[test]
    fn a_wipeout_in_a_box_waits_and_the_hud_masks_hide_the_prompt() {
        let mut d = CareerData::default();
        d.rows.insert("tut_sksc_02".into(), super::super::data::Row { title: "ID_OLLIE".into(), ..Default::default() });
        let near = vec!["tut_sksc_02".to_owned()];
        let free = Ready { challenge_running: false, transition_pending: false, screen_open: false };
        let wait = |p: Option<super::super::prompt::SignUp>| p.map(|p| p.wait);
        assert_eq!(wait(prompt_now(&d, &near, &free, true, false, false)), Some(false), "ready");
        assert_eq!(wait(prompt_now(&d, &near, &free, true, true, false)), Some(true), "a wipeout");
        assert_eq!(wait(prompt_now(&d, &near, &free, false, false, false)), Some(true), "the progression's work");
        assert_eq!(prompt_now(&d, &near, &Ready { challenge_running: true, ..free }, true, true, false), None, "a challenge runs");
        assert_eq!(prompt_now(&d, &near, &Ready { transition_pending: true, ..free }, true, false, false), None, "a load");
        assert_eq!(prompt_now(&d, &near, &Ready { screen_open: true, ..free }, true, false, false), None, "a screen");
        assert_eq!(prompt_now(&d, &near, &free, false, false, true), None, "a presentation");
        assert_eq!(prompt_now(&d, &[], &free, true, true, false), None, "out of range");
    }

    /// SI3-BE: the BEManager's own flag (+0xC) is cleared only by the goto graph (Challenge.SetIsGotoSignupAvailable
    /// 0x82840358: false on its trigger enter, true when its presentation completes), and the bank's goto rows are all
    /// Disabled, so in a career its ready (0x82561B70) holds the prompt only in a load or under the front end's central
    /// layer, both masked here. A goto row coming on would need SetIsGotoSignupAvailable ported.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn no_goto_row_runs_so_the_bemanager_waits_only_under_the_masks() {
        let x = PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let d = super::super::data::load(&x).unwrap();
        let goto: Vec<(&str, bool)> = d.rows.iter().filter(|(_, r)| r.graph == "goto").map(|(k, r)| (k.as_str(), r.disabled)).collect();
        assert!(!goto.is_empty() && goto.iter().all(|&(_, off)| off), "the goto rows, all Disabled: {goto:?}");
    }

    #[test]
    fn a_reward_reaches_the_unlock_store() {
        let mut d = CareerData::default();
        d.rewards.insert(
            "reda".into(),
            super::super::data::Reward {
                category: 1,
                item: "giovanni_reda".into(),
                title: String::new(),
                description: String::new(),
                icon: String::new(),
                raw: Vec::new(),
            },
        );
        let mut s = CareerState::new(Arc::new(d));
        let mut store = Store::default();
        take(vec![Effect::Reward { name: "reda".into(), milestone: false }, Effect::Achievement("a".into())], &mut s, &mut store);
        assert!(store.earned_retail(1, "giovanni_reda"));
        assert_eq!(s.rules.achievements, ["a"]);
    }

    /// Minor (final review 11-07; freeplay2 Q3): PlayerTimeManager's total (0x827C51E0) grows in every mode but Party
    /// Play, whose category 0x14 it does not count.
    #[test]
    fn play_time_does_not_count_in_party_play() {
        let mut career = Career::open(None, &scratch("playtime-party"));
        career.state = Some(CareerState::new(Arc::new(CareerData::default())));
        let mut app = App::new();
        app.insert_resource(career).insert_resource(Time::<()>::default());
        let mut party = crate::party_play::PartyPlay::default();
        party.active = true;
        app.insert_resource(party);
        app.add_systems(Update, count_playtime);
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(2));
        app.update();
        assert_eq!(app.world().resource::<Career>().state.as_ref().unwrap().playtime, 0.);
    }

    /// Minor (final review 11-07; spec 6.0): a career world is one the build has, in stage 1 SkateSchool and University;
    /// on the other Port Carverton maps the career pauses, as on any map it does not run on.
    #[test]
    fn only_the_builds_worlds_are_career_worlds() {
        let mut d = CareerData::default();
        for (world, map) in [("dist_university", "maps/University.skate"), ("dist_downtown", "maps/DownTown.skate"), ("dist_skateschool", "maps/SkateSchool.skate")] {
            d.worlds.insert(world.into(), Some(map.into()));
        }
        let at = |map: &str| crate::map_transition::CurrentMap { path: Some(format!("C:/x/{map}").into()), name: String::new(), spawn: [0.; 3], heading: 0., generation: 1 };
        let stage_1 = Built::stage_1();
        assert_eq!(world_now(&d, &stage_1, &at("maps/University.skate")).as_deref(), Some("dist_university"));
        assert_eq!(world_now(&d, &stage_1, &at("maps/SkateSchool.skate")).as_deref(), Some("dist_skateschool"));
        assert_eq!(world_now(&d, &stage_1, &at("maps/DownTown.skate")), None, "not built in stage 1");
        assert_eq!(world_now(&d, &Built::everything(), &at("maps/DownTown.skate")).as_deref(), Some("dist_downtown"));
    }

    /// Minor (final review 11-07; stage1_teleport 3.3, freeplay2 Q1): the career and its Free Play filter the Locations
    /// tab; with the career paused (online, Party Play, another game's map) or absent the tab stays as it was.
    #[test]
    fn the_career_and_its_free_play_filter_the_locations_tab() {
        let mut career = Career::open(None, &scratch("locations-tab"));
        let mut d = CareerData::default();
        let maloof = super::super::data::Location {
            name: "dist_maloof_street".into(),
            world: "dist_maloofmoneycup".into(),
            location: "A_Maloof_Street".into(),
            unlocked: false,
            park: false,
        };
        d.locations = vec![maloof];
        career.state = Some(CareerState::new(Arc::new(d)));
        let hidden = Some(std::iter::once("dist_maloof_street".to_owned()).collect());
        career.running = true;
        assert_eq!(career.hidden_locations(GameMode::SinglePlayer), hidden, "the career");
        career.running = false;
        assert_eq!(career.hidden_locations(GameMode::ProfileFreeSkate), hidden, "its Free Play");
        assert_eq!(career.hidden_locations(GameMode::SinglePlayer), None, "paused");
        career.state = None;
        assert_eq!(career.hidden_locations(GameMode::ProfileFreeSkate), None, "no career");
    }

    /// N7 (review 11-08; spec 9, career_flow Q5: the place is the last completed row's Location or the last teleport
    /// arrival): Locations > skate.School > Teleport loads SkateSchool through the map library; its arrival keeps the
    /// fe_location's locator, so the next launch is at tele_world_to_school_dest_locator_01, not the map's own spawn.
    #[test]
    fn a_locations_teleport_saves_its_locator_as_place() {
        let dir = scratch("locations-place");
        let dest = "tele_world_to_school_dest_locator_01";
        let mut d = CareerData::default();
        d.worlds.insert("dist_skateschool".into(), Some("maps/SkateSchool.skate".into()));
        d.locators.insert(dest.into(), super::super::data::Locator { map: "maps/SkateSchool.skate".into(), matrix: [[0.; 4]; 4], slots: Vec::new() });
        let school = super::super::data::Location { name: "schoolstart".into(), world: "dist_skateschool".into(), location: dest.into(), unlocked: true, park: false };
        d.locations = vec![school];
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(Arc::new(d)));
        locations_pick(&mut career, "schoolstart");
        let mut app = arrival_app(career, &dir, "maps/SkateSchool.skate", Requester::MapLibrary);
        app.world_mut().write_message(WorldChanged { generation: 1 });
        app.update();
        let place = app.world().resource::<Career>().state.as_ref().unwrap().place.clone().unwrap();
        assert_eq!((place.world.as_deref(), place.location.as_deref()), (Some("dist_skateschool"), Some(dest)));
        app.world_mut().write_message(WorldChanged { generation: 2 });
        app.update();
        let place = app.world().resource::<Career>().state.as_ref().unwrap().place.clone().unwrap();
        assert_eq!(place.location, None, "a later map-library load with no Locations pick keeps none (D7)");
    }

    /// N8 (review 11-08): a lesson's or Follow the Leader's Pause.DisablePauseMenuAndBackpack (their intro NIS, OwnedIt,
    /// FTL's countdown) keeps the Start menu shut, as match_core's rows do (skate3_film.rs 1679): no Restart / Abandon
    /// mid-intro.
    #[test]
    fn the_start_menu_waits_while_a_lesson_or_ftl_disables_pause() {
        let mut career = Career::open(None, &scratch("pause-disabled"));
        mode_edge(&mut career, true);
        assert!(!start_blocked(Some(&career)));
        career.pause_disabled = true;
        assert!(start_blocked(Some(&career)), "the row disabled pause");
        career.pause_disabled = false;
        assert!(!start_blocked(Some(&career)));
    }

    /// I11 (review 11-08; C1): a world load that lands between a result's fired actions and their graphs' start (the row's
    /// EndTeleport still to come: Core's after_move) saves nothing, so quitting there cannot keep the actions fired with
    /// no graph started; once the move is made and the graphs have run, an arrival saves again.
    #[test]
    fn an_arrival_saves_nothing_while_a_results_graphs_wait_for_its_end_teleport() {
        use super::super::data::Action;
        let dir = scratch("arrival-after-move");
        let mut d = CareerData::default();
        let end = Some("film_univ_05_end_locator_01".to_owned());
        d.rows.insert("film_univ_05".into(), Row { world: "dist_university".into(), end_teleport: end, end_world: Some("dist_university".into()), ..Row::default() });
        d.actions.push(Action { name: "film_univ_05_complete".into(), key: 0, auto: true, conditions: vec![(2, "film_univ_05".into(), 0)], stategraph: "g".into() });
        let mut career = Career::open(None, &dir);
        let mut s = CareerState::new(Arc::new(d));
        s.rules.actions_active.push("film_univ_05_complete".into());
        career.state = Some(s);
        record(&mut career, "film_univ_05", Outcome::Owned, 0);
        assert!(!career.state.as_ref().unwrap().runner.queued(), "the graph waits for the move, outside the runner");
        let mut app = arrival_app(career, &dir, "maps/Skate_2_New_San_Vanelona.skate", Requester::MapLibrary);
        app.world_mut().write_message(WorldChanged { generation: 1 });
        app.update();
        crate::saves::flush();
        assert!(!dir.join(save::FILE).exists(), "no save while the fired graph waits for the move");
        {
            let mut career = app.world_mut().resource_mut::<Career>();
            let career = &mut *career;
            let state = career.state.as_mut().unwrap();
            let step = career.core.next(&Ready::default(), state).expect("the end teleport");
            career.core.done(&step, state);
            assert!(state.runner.queued(), "its graph is queued");
            // The graph runs out.
            state.runner = super::super::progression::Runner::new();
        }
        app.world_mut().write_message(WorldChanged { generation: 2 });
        app.update();
        crate::saves::flush();
        assert!(dir.join(save::FILE).exists(), "an arrival after the graphs started saves");
    }

    /// Review 11-08 (declined to judge; constraints Review Focus 3): a damaged unlocks.json with no good `.last-good` is
    /// kept aside and keeps the career off, this launch and the next, as a damaged career save does: no empty store is
    /// written over the player's unlocks (Start a New Career moves the kept copy to its backups).
    #[test]
    fn a_damaged_unlock_store_keeps_the_career_off() {
        let dir = scratch("damaged-unlocks");
        std::fs::write(dir.join(unlocks::FILE), "{ not json").unwrap();
        let career = Career::open(Some(Arc::new(CareerData::default())), &dir);
        assert!(career.state.is_none() && career.off.is_some(), "off this launch");
        let career = Career::open(Some(Arc::new(CareerData::default())), &dir);
        assert!(career.state.is_none() && career.off.is_some(), "and the next");
    }

    /// I11 (review 11-08; Review Focus 4): a Free Play round trip with a world load and the school's teleport graph, as the
    /// systems take them. In the school the career's teleport runs (its prompt inside its trigger); Go Skate! sends
    /// ModeExit and the teleport stops; a map-library load in Free Play (arrivals) writes `place` and saves; Resume Career
    /// back in the school runs the teleport again. Not driven: the load itself (map_transition spawns the world) and
    /// drive (a real skater); mode::career_runs, mode_edge, TeleportRun::frame and arrivals are what they call.
    #[test]
    fn a_free_play_round_trip_with_a_world_load_and_the_school_teleports() {
        use super::super::data::{Place as Exit, Volume};
        use super::super::teleport_run::TeleportRun;
        let dir = scratch("freeplay-trip");
        let mut d = CareerData::default();
        d.worlds.insert("dist_skateschool".into(), Some("maps/SkateSchool.skate".into()));
        d.worlds.insert("dist_university".into(), Some("maps/University.skate".into()));
        let row = Row {
            key: 42,
            title: "ID_TOP".into(),
            kind: 45,
            graph: "teleport".into(),
            world: "dist_skateschool".into(),
            location: "top_loc".into(),
            indicator: "teleport".into(),
            global: crate::skate3_teleport::FULL,
            signup_half: 3.5,
            exits: vec![Exit { world: "dist_skateschool".into(), location: "top_dest".into() }],
            ..Row::default()
        };
        d.rows.insert("tele_sksc_01".into(), row);
        d.volumes.insert("tele_sksc_01_volume_01".into(), Volume { map: "maps/SkateSchool.skate".into(), min: [0.; 3], max: [1.; 3], id: 7 });
        let d = Arc::new(d);
        let mut career = Career::open(None, &dir);
        let mut state = CareerState::new(d.clone());
        state.rules.active.push("tele_sksc_01".into());
        career.state = Some(state);
        let school = Some("dist_skateschool");
        let mut run = TeleportRun::default();
        // The teleport's prompt as teleport_run gets it: the career's active rows while it runs, a frame outside then one
        // inside its trigger.
        let mut prompt = |career: &Career| {
            let active = if career.runs() { career.state.as_ref().unwrap().rules.active.clone() } else { Vec::new() };
            run.frame(&d, &active, "dist_skateschool", [5.; 3], false, false, 0.);
            let hud = run.frame(&d, &active, "dist_skateschool", [0.5; 3], false, false, 0.).hud;
            (hud, run.teleports.running.len())
        };
        assert!(!mode_edge(&mut career, mode::career_runs(true, GameMode::SinglePlayer, false, false, school)));
        assert_eq!(prompt(&career), (Some("ID_TOP".into()), 1), "the teleport runs");
        assert!(mode_edge(&mut career, mode::career_runs(true, GameMode::ProfileFreeSkate, false, false, school)), "Go Skate!: ModeExit");
        assert_eq!(prompt(&career), (None, 0), "no teleport in Free Play");
        let mut app = arrival_app(career, &dir, "maps/University.skate", Requester::MapLibrary);
        app.world_mut().write_message(WorldChanged { generation: 1 });
        app.update();
        crate::saves::flush();
        let mut career = app.world_mut().remove_resource::<Career>().unwrap();
        let place = career.state.as_ref().unwrap().place.clone().unwrap();
        assert_eq!((place.world.as_deref(), place.location), (Some("dist_university"), None), "place is the load");
        assert!(dir.join(save::FILE).exists(), "and saved");
        assert!(!mode_edge(&mut career, mode::career_runs(true, GameMode::SinglePlayer, false, false, school)), "Resume Career");
        assert_eq!(prompt(&career), (Some("ID_TOP".into()), 1), "the teleport runs again");
    }

    /// drive with its resources around a real skater (SKATE3_ASSET_ROOT), for the gates only drive applies.
    fn drive_app(career: Career, d: Arc<CareerData>, map: &str) -> App {
        let root = PathBuf::from(std::env::var_os("SKATE3_ASSET_ROOT").expect("SKATE3_ASSET_ROOT"));
        let assets = skate_data::GameAssets::load(&root).unwrap();
        let graphs = crate::graph_runtime::StockGraphs::load(&root, &assets).unwrap();
        let physics = crate::physics::GamePhysics::load(&root).unwrap();
        let skater = crate::physics::SkaterRuntime::load(&root, &graphs, &physics, "normal").unwrap();
        let info = skate_net::lobby::Info { id: 10, map: 1, rig: 2, physics: 3, appearance: 4 };
        let mut net = crate::multiplayer::Multiplayer::for_test(skate_net::lobby::Session::new(7, info, None));
        net.leave();
        let config = crate::config::Config {
            asset_root: root.clone(),
            verification_capture: None,
            map: None,
            map_path: None,
            difficulty: Default::default(),
            check_assets: false,
            start_paused: false,
            multiplayer: Default::default(),
            map_fingerprint: 0,
            teleport: None,
            hero_clip: None,
            skate2_physics_dir: None,
            physics_override: None,
        };
        let current = crate::map_transition::CurrentMap { path: Some(root.join(map)), name: String::new(), spawn: [0.; 3], heading: 0., generation: 1 };
        let mut app = App::new();
        app.insert_resource(CareerGate { data: Some(d), off: None })
            .insert_resource(career)
            .init_resource::<GameMode>()
            .insert_resource(current)
            .insert_resource(config)
            .init_resource::<MapTransition>()
            .init_resource::<crate::teleport_menu::Travel>()
            .insert_resource(skater)
            .insert_resource(net)
            .init_resource::<crate::party_play::PartyPlay>()
            .init_resource::<crate::match_core::Match>()
            .init_resource::<crate::customiser::Navigation>()
            .init_resource::<ButtonInput<KeyCode>>()
            .add_message::<ChallengeResult>()
            .add_message::<ModeExit>()
            .add_message::<StartRow>()
            .add_systems(Update, drive);
        app
    }

    /// Review 11-08 (declined to judge) and N6, through drive itself: while the boot owns the screen the career does not
    /// run on the startup world (no marker, prompt, press or step under the title screens: retail has no career in the
    /// world before the boot's load, boot.rs `hold`); and an auto sign-up's move waits for the player's pending
    /// teleport to land (player_input takes one request at a time), then its poster waits for that move.
    #[test]
    #[ignore = "requires the installed skater, graph and collection assets (SKATE3_ASSET_ROOT)"]
    fn drive_waits_for_the_boot_and_for_a_pending_teleport() {
        let dir = scratch("drive-gates");
        let mut start = [[0.; 4]; 4];
        for (i, row) in start.iter_mut().enumerate() {
            row[i] = 1.;
        }
        let mut row_start = start;
        row_start[3] = [10., 0., 10., 1.];
        let mut d = CareerData::default();
        d.worlds.insert("dist_university".into(), Some("maps/University.skate".into()));
        let locator = super::super::data::Locator { map: "maps/University.skate".into(), matrix: row_start, slots: Vec::new() };
        d.locators.insert("ftl_univ_02_challengelocator_01".into(), locator);
        d.rows.insert("ftl_univ_02".into(), Row { kind: 23, world: "dist_university".into(), location: "ftl_univ_02_challengelocator_01".into(), ..Row::default() });
        let d = Arc::new(d);
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(d.clone()));
        career.core.set_auto_signup("ftl_univ_02");
        let mut app = drive_app(career, d, "maps/University.skate");
        app.insert_resource(crate::boot::BootActive(true));
        app.update();
        assert!(!app.world().resource::<Career>().runs(), "the boot owns the screen: the career waits");
        app.world_mut().resource_mut::<crate::boot::BootActive>().0 = false;
        app.world_mut().resource_mut::<crate::physics::SkaterRuntime>().travel_and_mark(start).unwrap();
        app.update();
        app.update();
        let career = app.world().resource::<Career>();
        assert!(career.runs(), "then it runs");
        assert_eq!((career.core.pending_signup(), career.shown.is_some()), (Some("ftl_univ_02"), false), "the move waits, so the poster");
        let skater = |app: &mut App| app.world_mut().resource_mut::<crate::physics::SkaterRuntime>().player_input.take_teleport();
        assert!(skater(&mut app).is_some(), "the first teleport lands");
        app.update();
        assert_eq!(skater(&mut app).map(|m| m[3]), Some(row_start[3]), "the row's move is asked");
        app.update();
        assert!(app.world().resource::<Career>().shown.is_some(), "then the poster");
    }

    /// User preview 11-08 P3, through drive: an auto sign-up's move lands the player at the row locator's spawn slot 0
    /// (GetSpawnLocation: its first child, facing as the row starts), not on the locator (the marker).
    #[test]
    #[ignore = "requires the installed skater, graph and collection assets (SKATE3_ASSET_ROOT)"]
    fn a_career_teleport_lands_on_the_locators_first_slot() {
        let dir = scratch("first-slot");
        let mut marker = [[0.; 4]; 4];
        for (i, row) in marker.iter_mut().enumerate() {
            row[i] = 1.;
        }
        marker[3] = [10., 0., 10., 1.];
        let child = vec![vec![-1., 0., 0., 0.], vec![0., 1., 0., 0.], vec![0., 0., -1., 0.], vec![13., 0., 8., 1.]];
        let mut d = CareerData::default();
        d.worlds.insert("dist_university".into(), Some("maps/University.skate".into()));
        let locator = super::super::data::Locator { map: "maps/University.skate".into(), matrix: marker, slots: vec![child] };
        d.locators.insert("ftl_univ_02_challengelocator_01".into(), locator);
        d.rows.insert("ftl_univ_02".into(), Row { kind: 23, world: "dist_university".into(), location: "ftl_univ_02_challengelocator_01".into(), ..Row::default() });
        let d = Arc::new(d);
        let mut career = Career::open(None, &dir);
        career.state = Some(CareerState::new(d.clone()));
        career.core.set_auto_signup("ftl_univ_02");
        let mut app = drive_app(career, d, "maps/University.skate");
        app.update();
        let asked = app.world_mut().resource_mut::<crate::physics::SkaterRuntime>().player_input.take_teleport();
        assert_eq!(asked.map(|m| (m[2], m[3])), Some(([0., 0., -1., 0.], [13., 0., 8., 1.])), "slot 0's place and facing");
    }

    /// User preview 11-08 P7 (stuck after PCU Tour's destination): the real post-row sequence of the stage-1 University
    /// rows in retail order, from each Owned result through its EndTeleport, its graphs, the autosave, any NIS group
    /// (present_run, no cutscene player here) and the next row's move, ends at the next row's poster, and after
    /// ftl_univ_03 at the stage-stop notice, with the player free: no teleport pending, nothing presenting, the pad not
    /// held by the sequence. SKATE3_CAREER_DIR and SKATE3_ASSET_ROOT.
    #[test]
    #[ignore = "requires the export (SKATE3_CAREER_DIR) and the installed skater (SKATE3_ASSET_ROOT)"]
    fn every_stage_one_rows_sequence_ends_with_the_player_free() {
        let x = PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let d = Arc::new(super::super::data::load(&x).unwrap());
        let dir = scratch("p7-sequence");
        let mut career = Career::open(None, &dir);
        let mut state = CareerState::new(d.clone());
        begin(&mut state, &mut career.core, false);
        career.state = Some(state);
        let mut app = drive_app(career, d, "maps/University.skate");
        app.init_resource::<Time>().init_resource::<crate::input::ControllerInput>();
        super::super::present_run::build(&mut app);
        // Until the career shows a screen, landing every teleport it asks for; then the screen and the player's state.
        let settle = |app: &mut App, what: &str| -> Shown {
            for _ in 0..3000 {
                app.update();
                if app.world_mut().resource_mut::<crate::physics::SkaterRuntime>().player_input.take_teleport().is_some() {
                    continue;
                }
                let career = app.world().resource::<Career>();
                if let Some(shown) = career.shown.clone().filter(|_| career.presenting.is_none()) {
                    assert!(!app.world().resource::<crate::input::ControllerInput>().gated(), "{what}: the pad is held under {shown:?}");
                    return shown;
                }
            }
            let career = app.world().resource::<Career>();
            panic!("{what}: never reached a screen (presenting {}, idle {}, pending {:?})", career.presenting.is_some(), career.core.idle(), career.core.pending_signup());
        };
        let poster = |row: &str| Asking::Step(Step::Poster(row.to_owned()));
        assert_eq!(settle(&mut app, "the new career").asking, poster("ftl_univ_02"));
        for (row, next) in [("ftl_univ_02", "photo_univ_08"), ("photo_univ_08", "film_univ_05"), ("film_univ_05", "ftl_univ_03")] {
            app.world_mut().resource_mut::<Career>().answer = Some(0);
            app.update();
            app.world_mut().write_message(ChallengeResult { row: row.into(), outcome: Outcome::Owned, score: 0 });
            assert_eq!(settle(&mut app, row).asking, poster(next), "after {row}");
        }
        app.world_mut().resource_mut::<Career>().answer = Some(0);
        app.update();
        app.world_mut().write_message(ChallengeResult { row: "ftl_univ_03".into(), outcome: Outcome::Owned, score: 0 });
        let reward = settle(&mut app, "ftl_univ_03").asking;
        assert!(matches!(&reward, Asking::Step(Step::RewardSummary(s)) if s.items == ["reda"]), "Reda's unlock first: {reward:?}");
        app.world_mut().resource_mut::<Career>().answer = Some(0);
        assert_eq!(settle(&mut app, "the reward summary").asking, Asking::Notice, "the stage-1 stop");
        let career = app.world().resource::<Career>();
        assert!(career.state.as_ref().is_some_and(|s| s.rules.level("ftl_univ_03") == super::super::rules::Level::Owned));
    }
}
