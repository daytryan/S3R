//! The school teleports in play (review 11-07 I8; Task 30, spec 12.5, stage1_teleport 2): skate3_teleport's graphs for
//! the career's active Global-2 rows in the world up: their TeleporterTrigger volumes, the HUD button (D-pad Up, or the
//! Up arrow), the "Are you sure?" popup on the career's popup stand-in, and the move to the exit. Not tested in play.

use std::collections::BTreeMap;

use bevy::prelude::*;

use super::data::{CareerData, Place};
use super::glue::{Asking, Career, Shown};
use crate::skate3_modes::{Msg, dispatch};
use crate::skate3_teleport::{Input, Popup, TELEPORT_BUTTON, Teleports};

/// The teleports of the world up, and the volumes the player is in.
#[derive(Resource, Default)]
pub struct TeleportRun {
    pub teleports: Teleports,
    inside: BTreeMap<String, bool>,
    /// The row whose popup the career shows, until it is answered.
    asking: Option<String>,
    /// A teleport's HUD is up: its title, for the prompt (prompt.rs).
    pub hud: Option<String>,
}

/// What a frame asks of the glue.
#[derive(Debug, Default, PartialEq)]
pub struct Frame {
    /// A teleport's yes / no popup: (row, title, text).
    pub popup: Option<(String, String, &'static str)>,
    /// The exits to move to (Teleport.ToWorldFileLocation, teleport.lua L10).
    pub moves: Vec<Place>,
    /// A teleport HUD shows: its row's title.
    pub hud: Option<String>,
}

impl TeleportRun {
    /// One frame: the `active` teleport rows of `world` run (activated, or reset when they go), the player at `at`
    /// enters or leaves their TeleporterTrigger volumes, `pressed` is the HUD's button (mask 1), `challenge` stops them
    /// while a challenge runs (0x82BD0E98) and restarts them after (0x82BD2090).
    pub fn frame(&mut self, d: &CareerData, active: &[String], world: &str, at: [f32; 3], pressed: bool, challenge: bool, now: f64) -> Frame {
        let here: Vec<&String> = active.iter().filter(|r| d.row(r).is_some_and(|row| row.world == world)).collect();
        let gone: Vec<String> =
            self.teleports.running.keys().chain(&self.teleports.stopped).filter(|r| !here.contains(r)).cloned().collect();
        for row in gone {
            self.teleports.deactivate(&row);
            self.inside.remove(&row);
            if self.asking.as_ref() == Some(&row) {
                self.asking = None;
            }
        }
        if challenge != self.teleports.busy {
            if challenge {
                self.teleports.challenge_started();
            } else {
                self.teleports.challenge_ended(d, now);
            }
        }
        for row in here {
            let _ = self.teleports.activate(d, row, now);
        }
        let mut frame = Frame::default();
        for (row, (t, rt)) in &mut self.teleports.running {
            let Some(id) = t.trigger else { continue };
            #[allow(clippy::cast_possible_wrap)]
            let volume = d.volumes.values().find(|v| v.id as i64 == id);
            let inside = volume.is_some_and(|v| (0..3).all(|i| v.min[i] <= at[i] && at[i] <= v.max[i]));
            // Trigger.ResetTriggerVolumeState forgets who is inside (INFERRED, skate3_teleport): an inside player enters
            // again.
            let was = !std::mem::take(&mut t.rearm) && self.inside.get(row).copied().unwrap_or(false);
            if inside != was {
                dispatch(t, rt, Msg::Trigger { player: t.me, volume: id, inside });
            }
            self.inside.insert(row.clone(), inside);
            if pressed {
                t.press(rt, TELEPORT_BUTTON);
            }
            match t.popup.clone() {
                Some(Popup::YesNo { title, text }) if self.asking.is_none() => {
                    self.asking = Some(row.clone());
                    frame.popup = Some((row.clone(), title, text));
                }
                // shortcut: no stage-1 row has two exits (TeleportExitTitles is not exported); answer No until one does.
                Some(Popup::List { .. }) => {
                    warn!("Skate 3 career: {row}: several exits are not offered in this build");
                    t.input(rt, Input::No);
                }
                _ => {}
            }
            frame.moves.extend(t.moved.take());
            if t.hud == Some(true) {
                frame.hud = Some(t.title.clone());
            }
        }
        frame
    }

    /// The popup's answer (hudyes / hudno).
    pub fn answer(&mut self, yes: bool) {
        let Some(row) = self.asking.take() else { return };
        if let Some((t, rt)) = self.teleports.running.get_mut(&row) {
            t.input(rt, if yes { Input::Yes } else { Input::No });
        }
    }
}

/// The teleports while the career runs: their frame, the popup, the moves; with the career paused none runs.
#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
fn run(
    mut career: ResMut<Career>,
    mut run: ResMut<TeleportRun>,
    map: Res<crate::map_transition::CurrentMap>,
    config: Res<crate::config::Config>,
    (mut transition, mut travel): (ResMut<crate::map_transition::MapTransition>, ResMut<crate::teleport_menu::Travel>),
    mut skater: ResMut<crate::physics::SkaterRuntime>,
    (nav, keys): (Res<crate::customiser::Navigation>, Res<ButtonInput<KeyCode>>),
    matches: Res<crate::match_core::Match>,
    time: Res<Time>,
    (lesson, follow): (Option<Res<super::lesson_run::LessonRun>>, Option<Res<super::follow_run::FollowRun>>),
    (menu, customiser): (Option<Res<crate::graphics_menu::Menu>>, Option<Res<crate::customiser::Customiser>>),
) {
    let career = &mut *career;
    if let Some(yes) = career.teleport_answer.take() {
        run.answer(yes);
    }
    let Some(d) = career.state.as_ref().map(|s| s.data.clone()) else { return };
    let world = super::glue::world_now(&d, &career.built, &map);
    let active: Vec<String> = match (career.runs(), career.state.as_ref()) {
        (true, Some(state)) => state.rules.active.iter().filter(|r| !career.built.hides(&d, r)).cloned().collect(),
        _ => Vec::new(),
    };
    let root = skater.animated_skeleton.roots.animation_to_world[3];
    // N2 (review 11-08): no press while a menu has the pad (the Start menu, Edit Skater's room, the Extras keyboard).
    let pressed = career.shown.is_none() && !super::glue::menu_up(menu.as_deref(), customiser.as_deref()) && super::glue::signup_pressed(nav.dpad, &keys);
    let challenge = super::glue::challenge_runs(&matches, lesson.as_deref(), follow.as_deref()) || career.presenting.is_some();
    let frame = run.frame(&d, &active, world.as_deref().unwrap_or_default(), [root[0], root[1], root[2]], pressed, challenge, time.elapsed_secs_f64());
    run.hud = frame.hud.as_deref().map(|t| d.text(t).to_owned());
    if let Some((_, title, text)) = frame.popup {
        // teleport.lua L54-56: Popup.ShowYesNoPopup(self.Title, "ID_PAUSEMENU_CONFIRM"), answered as the teleport's.
        career.shown = Some(Shown { asking: Asking::Teleport, ..super::glue::yes_no(&d, &title, text) });
    }
    for exit in frame.moves {
        career.arriving =
            super::glue::teleport(&d, &exit.location, &exit.world, &map, &config, &mut transition, &mut travel, &mut skater);
    }
}

pub(super) fn build(app: &mut App) {
    // SI10: with the career's own systems (glue::Drive), after its screens read the pad (popups.rs), so the D-pad Up that
    // opens the confirm never reaches it.
    app.init_resource::<TeleportRun>()
        .add_systems(Update, run.in_set(super::glue::Drive).run_if(|career: Res<Career>| career.state.is_some()));
}

#[cfg(test)]
mod tests {
    use super::super::data::{Row, Volume};
    use super::*;
    use crate::skate3_teleport::CONFIRM;

    fn data() -> CareerData {
        let mut d = CareerData::default();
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
            exits: vec![Place { world: "dist_skateschool".into(), location: "top_dest".into() }],
            ..Row::default()
        };
        d.rows.insert("tele_sksc_01".into(), row);
        d.volumes.insert("tele_sksc_01_volume_01".into(), Volume { map: "maps/SkateSchool.skate".into(), min: [0.; 3], max: [1.; 3], id: 7 });
        d
    }

    /// SI10 (B5 narrow check): the D-pad Up that opens the confirm never answers it: the teleports run with the career's
    /// own systems (glue::Drive), after the career's screens read the pad (popups.rs). No sk8popup under the temp root:
    /// a screen popups.rs takes up answers at once, so an answer in the opening frame means it saw that press.
    /// SKATE3_ASSET_ROOT (a real skater).
    #[test]
    #[ignore = "requires a real skater (SKATE3_ASSET_ROOT)"]
    fn the_press_that_opens_the_confirm_never_answers_it() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_ASSET_ROOT").expect("set SKATE3_ASSET_ROOT"));
        let assets = skate_data::GameAssets::load(&root).unwrap();
        let graphs = crate::graph_runtime::StockGraphs::load(&root, &assets).unwrap();
        let physics = crate::physics::GamePhysics::load(&root).unwrap();
        let mut skater = crate::physics::SkaterRuntime::load(&root, &graphs, &physics, "normal").unwrap();
        skater.animated_skeleton.roots.animation_to_world[3] = [0.5, 0.5, 0.5, 1.];
        let dir = std::env::temp_dir().join(format!("s3career-teleport-press-{}", std::process::id()));
        let mut d = data();
        d.worlds.insert("dist_skateschool".into(), Some("maps/SkateSchool.skate".into()));
        let mut career = Career::open(None, &dir);
        let mut state = super::super::core::CareerState::new(std::sync::Arc::new(d));
        state.rules.active.push("tele_sksc_01".into());
        career.state = Some(state);
        super::super::glue::mode_edge(&mut career, true);
        let config = crate::config::Config {
            asset_root: dir.clone(),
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
        let current = crate::map_transition::CurrentMap { path: Some(dir.join("maps/SkateSchool.skate")), name: String::new(), spawn: [0.; 3], heading: 0., generation: 1 };
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(career)
            .insert_resource(config)
            .insert_resource(current)
            .init_resource::<crate::map_transition::MapTransition>()
            .init_resource::<crate::teleport_menu::Travel>()
            .insert_resource(skater)
            .init_resource::<crate::customiser::Navigation>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::match_core::Match>()
            .init_resource::<crate::input::ControllerInput>()
            .add_message::<crate::skate_audio::FrontEndSoundRequest>();
        build(&mut app);
        super::super::popups::build(&mut app);
        // Into the TeleporterTrigger: the teleport's HUD (the prompt).
        app.update();
        assert!(app.world().resource::<TeleportRun>().hud.is_some(), "inside the trigger");
        // D-pad Up: the press asks "Are you sure?".
        {
            let mut nav = app.world_mut().resource_mut::<crate::customiser::Navigation>();
            (nav.dpad, nav.pressed) = (1, 1);
        }
        app.update();
        let career = app.world().resource::<Career>();
        assert!(matches!(career.shown, Some(Shown { asking: Asking::Teleport, .. })), "the press asked");
        assert_eq!(career.answer, None, "and did not answer");
    }

    /// I8 (review 11-07; stage1_teleport 2.5-2.6, teleport.lua L29-67): an active school teleport in the world up runs
    /// its graph: inside its TeleporterTrigger its HUD shows (the prompt), the button asks "Are you sure?", Yes moves
    /// the player to the exit; a row of another world runs nothing.
    #[test]
    fn a_school_teleport_asks_then_moves_to_its_exit() {
        let d = data();
        let mut run = TeleportRun::default();
        let active = vec!["tele_sksc_01".to_owned()];
        let (far, inside) = ([5.; 3], [0.5; 3]);
        assert_eq!(run.frame(&d, &active, "dist_university", inside, true, false, 0.), Frame::default(), "another world");
        assert_eq!(run.frame(&d, &active, "dist_skateschool", far, false, false, 0.).hud, None, "outside: no prompt");
        assert_eq!(run.frame(&d, &active, "dist_skateschool", inside, false, false, 0.).hud.as_deref(), Some("ID_TOP"), "inside");
        let asked = run.frame(&d, &active, "dist_skateschool", inside, true, false, 0.);
        assert_eq!(asked.popup, Some(("tele_sksc_01".into(), "ID_TOP".into(), CONFIRM)), "the button asks");
        run.answer(true);
        let moved = run.frame(&d, &active, "dist_skateschool", inside, false, false, 0.);
        assert_eq!(moved.moves, [Place { world: "dist_skateschool".into(), location: "top_dest".into() }], "Yes moves");
    }

    /// B3c-b (spec 6.2; 0x82BD0E98): a lesson or a Follow the Leader row of the career's is a running challenge, as a
    /// match_core row is: the teleports stop for it (and the markers and the sequence wait on it).
    #[test]
    fn a_lesson_or_follow_the_leader_row_is_a_running_challenge() {
        let m = crate::match_core::Match::default();
        assert!(!super::super::glue::challenge_runs(&m, None, None));
        let mut lesson = super::super::lesson_run::LessonRun::default();
        lesson.pending = Some("tut_sksc_01".into());
        assert!(super::super::glue::challenge_runs(&m, Some(&lesson), None), "a lesson");
        let mut follow = super::super::follow_run::FollowRun::default();
        follow.pending = Some("ftl_univ_02".into());
        assert!(super::super::glue::challenge_runs(&m, None, Some(&follow)), "Follow the Leader");
    }
}
