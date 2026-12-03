//! The career's presentation groups (review 11-07 C2; spec 5, 13.3, 14, 15): a `Step::Present` plays its state's
//! events through [`Presenter`]: an NIS (type 5) on the cutscene player from the export's `scenes/`, a
//! TeleportLocalPlayer (type 8) in place. The step closes once the group has played, so `Core::done` then sends
//! presentationeventgroupfinished to a running graph's own group. At the stage-1 stop the group's way out is held (I7,
//! spec 14). Not tested in play.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use bevy::prelude::*;

use super::core::Step;
use super::data::CareerData;
use super::glue::Career;
use super::save::HeldStep;
use super::stage::Built;
use crate::challenge::cutscene::Cutscene;
use crate::skate3_present::{Event, Group, Presenter, Signal, Stage, Wait};

/// Presentation event types (presentation 1.1): 5 NIS, 8 TeleportLocalPlayer (a the locator, b its world).
#[cfg(test)]
pub const NIS: u32 = 5;
pub const TELEPORT: u32 = 8;

/// The group playing for a `Step::Present`.
pub struct PresentRun {
    pub step: Step,
    presenter: Presenter,
    scenes: PathBuf,
    /// One of the group's NIS is on the cutscene player.
    nis: bool,
    /// N3: this run holds the player (ControllerInput.career).
    held: bool,
    /// N6 (review 11-08): the group's moves still to make, in order.
    moves: VecDeque<String>,
}

/// What a frame asks of the glue: the locators to move the player to, in order, and whether the group has played.
#[derive(Debug, Default, PartialEq)]
pub struct Asked {
    pub moves: Vec<String>,
    pub done: bool,
}

/// `graph`/`state`'s events, split at the first that leads out of this build (spec 14): the events to play, and the
/// held rest as the save keeps it (a teleport into an unbuilt world; any other event after it as the group's name).
#[must_use]
pub fn group(d: &CareerData, built: &Built, graph: &str, state: &str) -> (Vec<Event>, Vec<HeldStep>) {
    let events = d.stategraphs.get(graph).and_then(|g| g.states.get(state)).map_or(&[][..], |s| s.events.as_slice());
    let (mut play, mut held) = (Vec::new(), Vec::new());
    for e in events {
        let world = e.args.get(1).map_or("", String::as_str);
        let leads_out = e.kind == TELEPORT && !world.is_empty() && !built.world_built(world);
        if held.is_empty() && !leads_out {
            play.push(Event::from_args(e.kind, &e.args, e.flags));
        } else if e.kind == TELEPORT {
            held.push(HeldStep::Teleport { location: e.args.first().cloned().unwrap_or_default(), world: world.to_owned() });
        } else if !held.contains(&HeldStep::Present(format!("{graph}/{state}"))) {
            held.push(HeldStep::Present(format!("{graph}/{state}")));
        }
    }
    (play, held)
}

impl PresentRun {
    #[must_use]
    pub fn start(step: Step, events: Vec<Event>, scenes: PathBuf) -> Self {
        let name = match &step {
            Step::Present { graph, state } => format!("{graph}/{state}"),
            _ => String::new(),
        };
        let mut presenter = Presenter::default();
        presenter.start(Group { name, events });
        Self { step, presenter, scenes, nis: false, held: false, moves: VecDeque::new() }
    }

    /// One frame: an ended NIS signals the presenter (and leaves the cutscene player), then the group plays on.
    pub fn tick(&mut self, dt: f32, mut cutscene: Option<&mut Cutscene>) -> Asked {
        if self.nis && cutscene.as_deref().is_none_or(|c| c.ended() || !c.active()) {
            if let Some(c) = cutscene.as_deref_mut() {
                c.stop();
            }
            self.nis = false;
            self.presenter.signal(Signal::NisEnded);
        }
        let mut stage = CareerStage { cutscene, scenes: &self.scenes, nis: &mut self.nis, moves: Vec::new() };
        for line in self.presenter.tick(dt, &mut stage) {
            info!("Skate 3 career: {line}");
        }
        Asked { moves: stage.moves, done: !self.presenter.busy() }
    }

    /// N6 (review 11-08): the next move to make now; none while a teleport is pending (`blocked`: player_input takes one
    /// request at a time, a second is refused).
    fn next_move(&mut self, blocked: bool) -> Option<String> {
        if blocked { None } else { self.moves.pop_front() }
    }
}

/// The events a career group performs. Stage 1's career groups hold only NIS and teleports (stage1_nis 8-10); any
/// other event is logged and goes on at once.
struct CareerStage<'a> {
    cutscene: Option<&'a mut Cutscene>,
    scenes: &'a Path,
    nis: &'a mut bool,
    moves: Vec<String>,
}

impl CareerStage<'_> {
    fn absent(&mut self, what: &str) -> Wait {
        info!("Skate 3 career: presentation event {what}: no stage-1 career group has one; not played");
        Wait::Done
    }
}

impl Stage for CareerStage<'_> {
    fn fade(&mut self, out: bool) -> Wait {
        self.absent(if out { "FadeOut" } else { "FadeIn" })
    }
    fn speech(&mut self, character: &str, id: u32, _wait: bool) -> Wait {
        self.absent(&format!("Speech {character}:{id}"))
    }
    fn nis(&mut self, name: &str, _option: &str) -> Wait {
        match self.cutscene.as_deref_mut() {
            Some(c) => {
                c.start(self.scenes, name);
                // NIS-SKIP-STORY: a presentation's NIS plays skippable (0x8257ACA0 -> NISPlayer vt+0x10, r7 = 1).
                c.allow_skip();
                *self.nis = true;
                Wait::Until(Signal::NisEnded)
            }
            None => {
                warn!("Skate 3 career: NIS {name}: no cutscene player");
                Wait::Done
            }
        }
    }
    fn pin(&mut self, pinned: bool) -> Wait {
        self.absent(if pinned { "PinLocalPlayer" } else { "UnpinLocalPlayer" })
    }
    /// INFERRED (no trace times the move): the player moves at once, under the group's own fades if it has any.
    fn teleport(&mut self, locator: &str) -> Wait {
        self.moves.push(locator.to_owned());
        Wait::Done
    }
    fn session_marker(&mut self, set: bool, enabled: bool) -> Wait {
        self.absent(&format!("session marker (set {set}) {enabled}"))
    }
    fn hud(&mut self, shown: bool) -> Wait {
        self.absent(if shown { "ShowHUD" } else { "HideHUD" })
    }
    fn minimap(&mut self, shown: bool) -> Wait {
        self.absent(if shown { "ShowMiniMap" } else { "HideMiniMap" })
    }
    fn hom_effect(&mut self, enabled: bool) -> Wait {
        self.absent(if enabled { "EnableHOMEffect" } else { "DisableHOMEffect" })
    }
    fn replay(&mut self, _: f32, _: &str) -> Wait {
        self.absent("Replay")
    }
    fn callout(&mut self, callout: Option<(&str, &str)>) -> Wait {
        self.absent(&format!("tutorial callout {callout:?}"))
    }
    fn central(&mut self, text: &str) -> Wait {
        self.absent(&format!("CentralMessage {text}"))
    }
    fn achievement(&mut self, name: &str) -> Wait {
        self.absent(&format!("GrantAchievement {name}"))
    }
    fn trick_analyzer(&mut self, shown: bool) -> Wait {
        self.absent(&format!("trick analyzer {shown}"))
    }
    fn manual_meter(&mut self, shown: bool) -> Wait {
        self.absent(&format!("manual meter {shown}"))
    }
    fn sim_rate(&mut self, rate: Option<f32>) -> Wait {
        self.absent(&format!("sim rate {rate:?}"))
    }
    fn minimal_scoring_hud(&mut self, on: bool) -> Wait {
        self.absent(&format!("minimal scoring HUD {on}"))
    }
    fn input_restriction(&mut self, mask: Option<u32>) -> Wait {
        self.absent(&format!("input restriction {mask:?}"))
    }
    fn fmv(&mut self, name: &str) -> Wait {
        self.absent(&format!("FMV {name}"))
    }
    fn sfx(&mut self, a: &str, b: &str) -> Wait {
        self.absent(&format!("SFX {a} {b}"))
    }
    fn icon(&mut self, add: bool, a: &str, b: &str) -> Wait {
        self.absent(&format!("icon {add} {a} {b}"))
    }
    fn map_tutorial(&mut self) -> Wait {
        self.absent("ShowMapTutorial")
    }
}

/// Plays the career's group, moves the player where it asks, and closes its step once it has played. N3 (review 11-08;
/// INFERRED, OQ7: retail's player state under a career NIS is not traced): while the group plays on the career the
/// player is held (ControllerInput.career), as the engine's own Skate 3 modes hold him under a presentation
/// (skate3_film.rs 1674) and the lesson groups' restriction 8191 + Pin do. Off the career (a mode exit) its scene stops
/// once and the pad is let go; the group goes on when the career runs again, its cut scene counting as ended. N6 (review
/// 11-08): its moves go one a frame, each once no teleport is pending, and the step closes when they have all gone.
#[allow(clippy::needless_pass_by_value)]
fn run(
    mut career: ResMut<Career>,
    mut cutscene: Option<ResMut<Cutscene>>,
    time: Res<Time>,
    mut skater: Option<ResMut<crate::physics::SkaterRuntime>>,
    mut input: Option<ResMut<crate::input::ControllerInput>>,
) {
    let career = &mut *career;
    let runs = career.runs();
    let Some(run) = career.presenting.as_mut() else { return };
    if run.held != runs {
        run.held = runs;
        if let Some(i) = input.as_deref_mut() {
            i.career = runs;
        }
        // Once: another mode may use the cutscene player meanwhile.
        if !runs
            && run.nis
            && let Some(c) = cutscene.as_deref_mut()
        {
            c.stop();
        }
    }
    if !runs {
        return;
    }
    let asked = run.tick(time.delta_secs(), cutscene.as_deref_mut());
    run.moves.extend(asked.moves);
    if let Some(locator) = run.next_move(skater.as_deref().is_some_and(crate::match_core::teleport_blocked)) {
        let at = career.state.as_ref().and_then(|s| s.data.locators.get(&locator)).map(|l| l.spawn(0));
        match (at, skater.as_deref_mut()) {
            (Some(at), Some(s)) => {
                if let Err(e) = s.travel_and_mark(at) {
                    warn!("Skate 3 career: teleport to {locator}: {e}");
                }
            }
            _ => warn!("Skate 3 career: teleport to {locator}: not in the export"),
        }
    }
    if asked.done
        && run.moves.is_empty()
        && let Some(run) = career.presenting.take()
    {
        if run.held
            && let Some(i) = input.as_deref_mut()
        {
            i.career = false;
        }
        super::glue::presented(career, &run.step);
    }
}

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, run.run_if(|career: Res<Career>| career.presenting.is_some()));
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::data::{Event as DataEvent, State, StateGraph};
    use super::*;

    fn data() -> CareerData {
        let ev = |kind, a: &str, b: &str| DataEvent { kind, args: vec![a.into(), b.into()], flags: 0 };
        let mut d = CareerData::default();
        for (graph, state, events) in [
            ("film_univ_05", "trigger_baton_pass", vec![ev(NIS, "02_Reda_Passes_Baton", ""), ev(TELEPORT, "film_univ_05_end_locator_01", "dist_university")]),
            (
                "ftl_univ_03",
                "trigger_reda_leave",
                vec![ev(NIS, "03_Reda_Leaves_Shingo", ""), ev(TELEPORT, "tele_chan_to_start_prog_dest_locator_01", "dist_startpark_progression")],
            ),
        ] {
            let states = BTreeMap::from([(state.to_owned(), State { handlers: BTreeMap::new(), events })]);
            d.stategraphs.insert(graph.into(), StateGraph { initial: "initial".into(), states });
        }
        d
    }

    /// C2 (review 11-07; stage1_nis 8, progression.lua L1637-1650): film_univ_05's trigger_baton_pass group plays the NIS
    /// 02_Reda_Passes_Baton on the cutscene player and, once it has ended, moves the player to
    /// film_univ_05_end_locator_01; the step closes only then.
    #[test]
    fn the_baton_pass_plays_its_nis_then_moves_to_the_end_locator() {
        let d = data();
        let (play, held) = group(&d, &Built::stage_1(), "film_univ_05", "trigger_baton_pass");
        assert!(held.is_empty(), "all of it is in stage 1");
        let scenes = PathBuf::from("scenes");
        let step = Step::Present { graph: "film_univ_05".into(), state: "trigger_baton_pass".into() };
        let mut run = PresentRun::start(step, play, scenes.clone());
        let mut cutscene = Cutscene::default();
        assert_eq!(run.tick(1. / 60., Some(&mut cutscene)), Asked { moves: Vec::new(), done: false }, "the NIS plays");
        assert!(cutscene.plays_from(&scenes), "on the cutscene player");
        assert!(!run.tick(1. / 60., Some(&mut cutscene)).done, "until it ends");
        cutscene.stop();
        assert_eq!(run.tick(1. / 60., Some(&mut cutscene)), Asked { moves: vec!["film_univ_05_end_locator_01".into()], done: true });
    }

    /// NIS-SKIP-STORY (TU3, TRACED 11-09): a career group's NIS is a presentation NIS event, which retail plays skippable
    /// (0x8257ACA0 -> NISPlayer vt+0x10 with r7 = 1): A's skip ([`Cutscene::skip`]) ends it as its end does and the group
    /// goes on. 02_Reda_Passes_Baton is record kind 18: not in its first 2 s (0x82820068).
    #[test]
    fn a_groups_nis_skips_once_its_first_2_s_are_out() {
        let dir = std::env::temp_dir().join(format!("s3career-present-skip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cam.json"), r#"{"space":0,"samples":[[0,0,0,0,0,0,1,0,1,1],[10,0,0,0,0,0,1,0,1,1]]}"#).unwrap();
        let scenes = r#"{"scenes":{"02_Reda_Passes_Baton":{"origin":[0,0,0],"tracks":[],"camera":"cam.json","kind":18}}}"#;
        std::fs::write(dir.join("tutorial.json"), scenes).unwrap();
        let (play, _) = group(&data(), &Built::stage_1(), "film_univ_05", "trigger_baton_pass");
        let step = Step::Present { graph: "film_univ_05".into(), state: "trigger_baton_pass".into() };
        let mut run = PresentRun::start(step, play, dir.clone());
        let mut cutscene = Cutscene::default();
        assert!(!run.tick(1. / 60., Some(&mut cutscene)).done, "the NIS plays");
        cutscene.run_for_test(1.5);
        assert!(!cutscene.skip(), "kind 18: not in its first 2 s");
        cutscene.run_for_test(1.);
        assert!(cutscene.skip(), "a presentation's NIS: skippable");
        assert_eq!(run.tick(1. / 60., Some(&mut cutscene)), Asked { moves: vec!["film_univ_05_end_locator_01".into()], done: true });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// I7 (review 11-07, spec 14; stage1_nis 9): ftl_univ_03's trigger_reda_leave plays 03_Reda_Leaves_Shingo; its
    /// teleport into dist_startpark_progression, which stage 1 does not build, is held for the save, not played.
    #[test]
    fn reda_leaves_shingo_plays_then_holds_the_way_out_of_stage_1() {
        let d = data();
        let (play, held) = group(&d, &Built::stage_1(), "ftl_univ_03", "trigger_reda_leave");
        assert_eq!(play.iter().map(|e| (e.kind, e.a.as_str())).collect::<Vec<_>>(), [(NIS, "03_Reda_Leaves_Shingo")]);
        assert_eq!(
            held,
            [HeldStep::Teleport { location: "tele_chan_to_start_prog_dest_locator_01".into(), world: "dist_startpark_progression".into() }]
        );
        let (play, held) = group(&d, &Built::everything(), "ftl_univ_03", "trigger_reda_leave");
        assert_eq!((play.len(), held.len()), (2, 0), "a later stage plays it all");
    }

    /// Review 11-08 N3 (INFERRED, OQ7): while a career group plays the player is held (ControllerInput.career), as the
    /// engine's own Skate 3 modes hold him under a presentation (skate3_film.rs 1674, Match::hold) and as the lesson
    /// groups' restriction 8191 + Pin do. Off the career (a mode exit: online, Party Play, Free Play) its scene stops and
    /// the pad is let go, and the group goes on once the career runs again; played out, the player is free.
    #[test]
    fn a_career_nis_holds_the_player_and_lets_go_off_the_career() {
        let d = data();
        let (play, _) = group(&d, &Built::stage_1(), "film_univ_05", "trigger_baton_pass");
        let step = Step::Present { graph: "film_univ_05".into(), state: "trigger_baton_pass".into() };
        let dir = std::env::temp_dir().join(format!("s3career-present-hold-{}", std::process::id()));
        let mut career = Career::open(None, &dir);
        career.state = Some(super::super::core::CareerState::new(std::sync::Arc::new(d)));
        super::super::glue::mode_edge(&mut career, true);
        career.presenting = Some(PresentRun::start(step, play, PathBuf::from("scenes")));
        let mut app = App::new();
        app.insert_resource(career)
            .insert_resource(Cutscene::default())
            .insert_resource(Time::<()>::default())
            .insert_resource(crate::input::ControllerInput::default());
        build(&mut app);
        let pinned = |app: &App| app.world().resource::<crate::input::ControllerInput>().career;
        let scene = |app: &App| app.world().resource::<Cutscene>().active();
        app.update();
        app.update();
        assert!(scene(&app) && pinned(&app), "the NIS plays and holds the player");
        super::super::glue::mode_edge(&mut app.world_mut().resource_mut::<Career>(), false);
        app.update();
        assert!(!scene(&app) && !pinned(&app), "off the career: the scene stops, the pad is free");
        assert!(app.world().resource::<Career>().presenting.is_some(), "the group waits for the career");
        super::super::glue::mode_edge(&mut app.world_mut().resource_mut::<Career>(), true);
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().resource::<Career>().presenting.is_none(), "it goes on and plays out");
        assert!(!pinned(&app), "the player is free after it");
    }

    /// N6 (review 11-08): a group's move waits while the player's last teleport is still pending (the end teleport just
    /// before film_univ_05's group, an auto sign-up's move): it is made once that one has landed, not refused and lost.
    #[test]
    fn a_groups_move_waits_for_a_pending_teleport() {
        let ev = |locator: &str| Event::from_args(TELEPORT, &[locator.to_owned(), String::new()], 0);
        let step = Step::Present { graph: "g".into(), state: "s".into() };
        let mut run = PresentRun::start(step, vec![ev("a"), ev("b")], PathBuf::new());
        let asked = run.tick(0., None);
        assert_eq!(asked.moves, ["a", "b"]);
        run.moves.extend(asked.moves);
        assert_eq!(run.next_move(true), None, "a teleport is pending: the move waits");
        assert_eq!(run.next_move(false).as_deref(), Some("a"));
        assert_eq!(run.next_move(true), None, "a's request is pending now");
        assert_eq!(run.next_move(false).as_deref(), Some("b"));
    }
}
