//! STAGE1-E2E (lead 11-09; the design and estimate are the ledger's "STAGE1-E2E design" line): stage 1 played end to
//! end with no window, row by row, through the career's own systems (glue, popups, the row runners, the retail career
//! screens on a headless APT layer), with the pad pressed as a player presses it. Each test asserts the order of what
//! the player sees against the traced retail order, and that every wait ends within its bound (never stuck). The
//! harness lands map loads and teleports at once (no collision streams) and places the player itself. Every test
//! needs the export (SKATE3_CAREER_DIR) and the install (SKATE3_ASSET_ROOT): run them with S/story/t.sh.

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    use bevy::prelude::*;
    use bevy::time::TimeUpdateStrategy;

    use super::super::CareerGate;
    use super::super::core::Step;
    use super::super::data::CareerData;
    use super::super::glue::{self, Asking, Career};
    use super::super::teleport_run::TeleportRun;
    use crate::map_transition::{CurrentMap, MapTransition, WorldChanged};

    /// The pad as popups.rs and the sign-up read it (customiser::Navigation `pressed` bits).
    const UP: u16 = 1;
    const DOWN: u16 = 2;
    const A: u16 = 0x1000;
    const B: u16 = 0x2000;

    /// What the player sees and holds in one frame; the trace keeps its changes.
    #[derive(Clone, Debug, PartialEq)]
    struct Seen {
        /// The career screen up and waiting (popups::waiting).
        screen: Option<Asking>,
        /// A presentation group plays (present_run).
        presenting: bool,
        /// A school teleport's HUD (its title).
        teleport_hud: Option<String>,
        /// The pad does not reach the skater (ControllerInput::gated).
        held: bool,
        /// The world's clock is stopped (Time<Virtual>).
        paused: bool,
        /// The career world up.
        world: Option<String>,
    }

    struct Harness {
        app: App,
        d: Arc<CareerData>,
        dir: PathBuf,
        trace: Vec<Seen>,
    }

    impl Harness {
        /// A new career as the boot's finish starts it (glue::start_new, spec 11.3) in a scratch settings folder, on `map`
        /// (the boot's startup world), with Coach Frank's answer `tutorial`.
        fn new(name: &str, tutorial: bool, map: &str) -> Self {
            let x = PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
            let root = PathBuf::from(std::env::var_os("SKATE3_ASSET_ROOT").expect("set SKATE3_ASSET_ROOT"));
            let d = Arc::new(super::super::data::load(&x).unwrap());
            let dir = std::env::temp_dir().join(format!("s3career-e2e-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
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
            let current = CurrentMap { path: Some(root.join(map)), name: String::new(), spawn: [0.; 3], heading: 0., generation: 1 };
            let mut app = App::new();
            app.add_plugins(MinimalPlugins)
                .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1. / 60.)))
                .insert_resource(CareerGate { data: Some(d.clone()), off: None })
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
                .init_resource::<crate::input::ControllerInput>()
                .insert_resource(crate::apt_screen::Screens::headless(&root, &x))
                .add_message::<WorldChanged>()
                .add_message::<crate::skate_audio::FrontEndSoundRequest>()
                .add_systems(Update, crate::apt_screen::advance_headless);
            glue::build(&mut app, &dir);
            let mut career = Career::open(Some(d.clone()), &dir);
            let Career { state, core, .. } = &mut career;
            let state = state.as_mut().expect("a new career");
            assert!(state.new_career, "an empty settings folder is a new career");
            glue::start_new(state, core, tutorial);
            app.insert_resource(career);
            super::super::popups::build(&mut app);
            super::super::teleport_run::build(&mut app);
            super::super::prompt::build(&mut app);
            super::super::present_run::build(&mut app);
            Self { app, d, dir, trace: Vec::new() }
        }

        fn career(&self) -> &Career {
            self.app.world().resource::<Career>()
        }

        /// One 1/60 s frame, then the loads and teleports it asked for land and the trace samples it.
        fn frame(&mut self) {
            self.app.update();
            self.land();
            let seen = self.seen();
            if self.trace.last() != Some(&seen) {
                self.trace.push(seen);
            }
        }

        /// A map load the career asked for (MapTransition, Requester kept) lands with its travel matrix, as the game's
        /// load publishes WorldChanged; a teleport lands where it asked.
        fn land(&mut self) {
            let world = self.app.world_mut();
            if let Some(entry) = world.resource_mut::<MapTransition>().take_request() {
                let at = world.resource_mut::<crate::teleport_menu::Travel>().pending_matrix.take();
                let generation = {
                    let mut map = world.resource_mut::<CurrentMap>();
                    map.path = entry.path;
                    map.generation += 1;
                    map.generation
                };
                if let Some(at) = at {
                    world.resource_mut::<crate::physics::SkaterRuntime>().animated_skeleton.roots.animation_to_world = at;
                }
                world.write_message(WorldChanged { generation });
            }
            let mut skater = world.resource_mut::<crate::physics::SkaterRuntime>();
            if let Some(at) = skater.player_input.take_teleport() {
                skater.animated_skeleton.roots.animation_to_world = at;
            }
        }

        fn seen(&self) -> Seen {
            let world = self.app.world();
            let career = world.resource::<Career>();
            let d = &self.d;
            Seen {
                screen: super::super::popups::waiting(career).map(|s| s.asking),
                presenting: career.presenting.is_some(),
                teleport_hud: world.resource::<TeleportRun>().hud.clone(),
                held: world.resource::<crate::input::ControllerInput>().gated(),
                paused: world.resource::<Time<Virtual>>().is_paused(),
                world: career.state.as_ref().and_then(|_| glue::world_now(d, &career.built, world.resource::<CurrentMap>())),
            }
        }

        /// Presses `bits` for one frame (popups.rs and the sign-up read Navigation), then lets go for one.
        fn press(&mut self, bits: u16) {
            {
                let mut nav = self.app.world_mut().resource_mut::<crate::customiser::Navigation>();
                (nav.dpad, nav.pressed) = (bits & 0xF, bits);
            }
            self.frame();
            {
                let mut nav = self.app.world_mut().resource_mut::<crate::customiser::Navigation>();
                (nav.dpad, nav.pressed) = (0, 0);
            }
            self.frame();
        }

        /// Presses `bits` as a player taps it until `done` holds (a retail screen ignores keys until its intro ends:
        /// popups.rs `wait_intro`); past `taps` the screen never answered: fails with the trace.
        fn press_until(&mut self, bits: u16, what: &str, taps: usize, done: impl Fn(&Self) -> bool) {
            for _ in 0..taps {
                if done(self) {
                    return;
                }
                self.press(bits);
            }
            assert!(done(self), "{what}: no answer after {taps} taps; trace: {:#?}", self.trace);
        }

        /// Frames until `done` holds; past `frames` (the wait's bound) the career is stuck there: fails with the trace.
        fn wait_for(&mut self, what: &str, frames: usize, done: impl Fn(&Self) -> bool) {
            for _ in 0..frames {
                if done(self) {
                    return;
                }
                self.frame();
            }
            assert!(done(self), "stuck waiting for {what} ({frames} frames); trace: {:#?}", self.trace);
        }

        /// The player's root, placed by hand (the harness runs no skater physics).
        fn place(&mut self, at: [f32; 3]) {
            let mut skater = self.app.world_mut().resource_mut::<crate::physics::SkaterRuntime>();
            skater.animated_skeleton.roots.animation_to_world[3] = [at[0], at[1], at[2], 1.];
        }

        fn at(&self) -> [f32; 3] {
            let m = self.app.world().resource::<crate::physics::SkaterRuntime>().animated_skeleton.roots.animation_to_world;
            [m[3][0], m[3][1], m[3][2]]
        }

        /// Nothing of the career holds the player: no screen, no presentation, the pad free, the clock running.
        fn assert_free(&self, what: &str) {
            let seen = self.seen();
            assert!(seen.screen.is_none() && !seen.presenting && !seen.held && !seen.paused, "{what}: the player is held: {seen:?}");
        }

        /// The poster `row` is up and waiting.
        fn poster(&self, row: &str) -> bool {
            self.seen().screen == Some(Asking::Step(Step::Poster(row.to_owned())))
        }
    }

    /// A teleport row's TeleporterTrigger volume centre (skate3_teleport: the graph's trigger id).
    fn trigger_centre(h: &Harness, row: &str) -> [f32; 3] {
        let run = h.app.world().resource::<TeleportRun>();
        let (t, _) = run.teleports.running.get(row).unwrap_or_else(|| panic!("{row} runs"));
        let id = t.trigger.unwrap_or_else(|| panic!("{row} has its trigger"));
        #[allow(clippy::cast_possible_wrap)]
        let v = h.d.volumes.values().find(|v| v.id as i64 == id).unwrap_or_else(|| panic!("{row}'s volume {id} is exported"));
        std::array::from_fn(|i| (v.min[i] + v.max[i]) * 0.5)
    }

    /// The exit a teleport row moves to (Teleport.ToWorldFileLocation, teleport.lua L10): its locator's spawn position.
    fn exit_of(h: &Harness, row: &str) -> (String, [f32; 3]) {
        let exit = h.d.row(row).and_then(|r| r.exits.first()).unwrap_or_else(|| panic!("{row} has an exit")).clone();
        let at = h.d.locators.get(&exit.location).unwrap_or_else(|| panic!("{} is exported", exit.location)).spawn(0)[3];
        (exit.world, [at[0], at[1], at[2]])
    }

    /// One school teleport, as graphs/teleport.lua runs it (stage1_teleport 2.5-2.6): outside its TeleporterTrigger no
    /// HUD; the trigger's enter shows it (h_051BBC6B16B063BE, ShowTeleportHUD true); D-pad Up hides it and asks "Are you
    /// sure?" (h_E771F4519B1944E6, then h_7380A9CE624B6B5E: Popup.ShowYesNoPopup, ID_PAUSEMENU_CONFIRM: No, Yes); No goes
    /// back to wait_for_teleport_volume (h_5B93DFECD9CAC028), whose entry resets the trigger (h_C85C8DE81CE27576), so the
    /// player still inside enters again and the HUD shows, with no move; D-pad Up and Yes go teleporting
    /// (h_3CF962E25CD3F395, h_CEFE6647959C5CD1: Teleport.ToWorldFileLocation to exit 0, no wait) and move him to the
    /// exit; then nothing holds him. Returns the trace of this teleport.
    fn ride(h: &mut Harness, row: &str) -> Vec<Seen> {
        let from = h.trace.len();
        let centre = trigger_centre(h, row);
        h.place([centre[0] + 200., centre[1], centre[2] + 200.]);
        h.frame();
        assert_eq!(h.seen().teleport_hud, None, "{row}: outside its trigger no HUD");
        h.place(centre);
        let title = h.d.text(&h.d.row(row).unwrap().title).to_owned();
        let hud = |h: &Harness| h.seen().teleport_hud;
        // The trigger's enter runs on the next teleport frame.
        h.wait_for(&format!("{row}'s HUD"), 2, |h| hud(h).as_deref() == Some(title.as_str()));
        h.press(UP);
        h.wait_for(&format!("{row}'s confirm"), 2, |h| h.seen().screen == Some(Asking::Teleport));
        assert_eq!(hud(h), None, "{row}: the press hides the HUD under the confirm");
        // No (item 0, where the confirm opens): back to waiting, the HUD up again, no move.
        h.press_until(A, &format!("{row}: No closes the confirm"), 60, |h| h.seen().screen.is_none());
        h.wait_for(&format!("{row}: No re-enters the reset trigger"), 2, |h| hud(h).as_deref() == Some(title.as_str()));
        assert_eq!(h.at(), centre, "{row}: No moves nothing");
        h.press(UP);
        h.wait_for(&format!("{row}'s confirm again"), 2, |h| h.seen().screen == Some(Asking::Teleport));
        h.press(DOWN);
        h.press_until(A, &format!("{row}: Yes closes the confirm"), 60, |h| h.seen().screen.is_none());
        let (world, exit) = exit_of(h, row);
        h.wait_for(&format!("{row}'s move to its exit"), 120, |h| {
            let at = h.at();
            h.seen().world.as_deref() == Some(world.as_str()) && (0..3).all(|i| (at[i] - exit[i]).abs() < 1e-3)
        });
        h.frame();
        h.assert_free(&format!("after {row}"));
        h.trace[from..].to_vec()
    }

    /// STAGE1-E2E teleports (spec 12.5; stage1_teleport 2; teleport.lua L29-67): a new career with Coach Frank's Yes loads
    /// SkateSchool and opens tut_sksc_01's poster (spec 11.3); declined (B, hudno), the player is free with its marker.
    /// The five school teleports starting_stategraph activates (progression.lua L635-639, L899-903: tele_sksc_01-04 "Back
    /// to the top", tele_school_to_world "Enter Port Carverton") each run as [`ride`] runs them, the last one into
    /// University, whose load writes `place` and the save (glue arrivals). tele_world_to_school never runs: nothing in
    /// progression.lua or graphs/*.lua names it (stage1_teleport 3.1); retail's way back is the Challenge Map's Locations
    /// tab (3.3).
    #[test]
    #[ignore = "requires the export (SKATE3_CAREER_DIR) and the installed assets (SKATE3_ASSET_ROOT)"]
    fn the_school_teleports_run_as_retail() {
        let mut h = Harness::new("teleports", true, "maps/University.skate");
        h.wait_for("tut_sksc_01's poster after the school's load", 600, |h| h.poster("tut_sksc_01"));
        assert_eq!(h.seen().world.as_deref(), Some("dist_skateschool"), "Coach Frank's Yes: the school (fe_location schoolstart)");
        h.press_until(B, "the declined poster closes", 120, |h| h.seen().screen.is_none());
        h.assert_free("the declined poster");
        let active = |h: &Harness| h.career().state.as_ref().unwrap().rules.active.clone();
        for row in ["tele_sksc_01", "tele_sksc_02", "tele_sksc_03", "tele_sksc_04", "tele_school_to_world"] {
            assert!(active(&h).iter().any(|r| r == row), "{row} is active from the career's start: {:?}", active(&h));
        }
        for row in ["tele_sksc_01", "tele_sksc_02", "tele_sksc_03", "tele_sksc_04"] {
            let trace = ride(&mut h, row);
            assert!(trace.iter().all(|s| s.world.as_deref() == Some("dist_skateschool")), "{row} stays in the school");
        }
        ride(&mut h, "tele_school_to_world");
        let place = h.career().state.as_ref().unwrap().place.clone().expect("the arrival writes place");
        assert_eq!(place.world.as_deref(), Some("dist_university"), "tele_school_to_world: University");
        crate::saves::flush();
        assert!(h.dir.join(super::super::save::FILE).exists(), "and the arrival saved it");
        assert!(!active(&h).iter().any(|r| r == "tele_world_to_school"), "tele_world_to_school never runs: {:?}", active(&h));
        h.frame();
        assert_eq!(h.seen().teleport_hud, None, "no teleport HUD in University");
        h.assert_free("in University");
    }
}
