//! The career's screens: retail's own movies where [`super::screens::retail`] has one (37 Skate 101, 111 the milestone
//! pages, 23 the poster, 109 the reward summary), on the career layer; the rest on retail's `sk8popup` (the popup the
//! online menu shows) with the screen's text and options, over play. The teammate pages (112) are team_select's
//! (teammates.rs).
//! Not tested in play.

use bevy::prelude::*;
use serde_json::Value as Json;

use super::core::Step;
use super::glue::{Asking, Career, Shown};
use super::screens::{self as career_screens, Press};
use crate::apt_screen::{CAREER, Screens};
use crate::core_menu_runtime::{Key, fe_sound_id};
use crate::popup_runtime::{self, Runtime};

const FRAME: f32 = 1. / 60.;
/// Drawn over the online layer's own popup.
const DRAW_KEY: &str = "zz-career";
/// The career layer's screen name for a retail movie.
const RETAIL: &str = "career";
/// How long a closed retail movie may take over its outro before it goes.
const OUTRO_SECONDS: f32 = 1.;

#[derive(Resource, Default)]
pub struct Popups {
    /// The sk8popup manifest, read on first use; `Some(None)`: unavailable (warned once).
    source: Option<Option<Json>>,
    open: Option<Runtime>,
    accumulated: f32,
    /// Whether this pinned the player's input (others pin it too: set and cleared on the edges only).
    pinned: bool,
    /// A retail movie is up on the career layer, with this many A presses to go.
    retail: Option<usize>,
    /// Its keys wait for its intro to end.
    wait_intro: bool,
    /// Seconds a closed retail movie has played its outro.
    closing: Option<f32>,
}

impl Popups {
    /// NIS-SKIP-STORY: a popup is up (the stand-in or a retail movie); it takes A (nis_skip).
    #[must_use]
    pub(super) fn up(&self) -> bool {
        self.open.is_some() || self.retail.is_some()
    }
}

/// Opens `shown`'s retail movie on the career layer: its A presses and whether keys wait for its intro, or None to
/// use the stand-in.
fn open_retail(career: &Career, shown: &Shown, screens: Option<&mut Screens>) -> Option<(usize, bool)> {
    let retail = career_screens::retail(career.state.as_ref()?, &shown.asking)?;
    let layer = screens?.layer(CAREER);
    let answers: Vec<(&str, serde_json::Value)> = retail.answers.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let opened = layer.open(RETAIL, retail.movie, &answers).and_then(|screen| {
        if screen.has("OnLoaded") {
            screen.call("OnLoaded", &[])?;
        }
        screen.play("intro")?;
        retail.state.map_or(Ok(()), |n| screen.call("SetState", &[n.into()]).map(drop))
    });
    match opened {
        Ok(()) => Some((retail.pages, retail.wait_intro)),
        Err(e) => {
            layer.close(RETAIL);
            warn!("Skate 3 career screen {}: {e}; the stand-in popup shows it", retail.movie);
            None
        }
    }
}

/// An answer as the glue reads it: B on a cancelable popup is its last option (the poster's Decline).
fn answer(chosen: usize, options: usize) -> usize {
    if chosen == popup_runtime::CANCEL { options.saturating_sub(1) } else { chosen }
}

/// P12 (research-1108e Q4): the answer the never-stall paths give a screen the player never saw answered (its movie
/// left the layer, would not load, or stopped on an error): the first option, which is a Continue, an OK or a No
/// everywhere but on the sign-up poster, where it is Accept and would start the row (glue `answered`, signup::launch).
/// The poster is declined instead (its B, hudno: 0x825ED838), so a row starts only from an A on a poster that was up.
/// A guard on an error path: retail's movies do not fail.
fn unseen(shown: &Shown) -> usize {
    match shown.asking {
        Asking::Step(Step::Poster(_)) => shown.options.len().saturating_sub(1),
        _ => 0,
    }
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
fn run(
    mut career: ResMut<Career>,
    mut popups: ResMut<Popups>,
    config: Res<crate::config::Config>,
    (keys, nav): (Res<ButtonInput<KeyCode>>, Res<crate::customiser::Navigation>),
    mut screens: Option<ResMut<crate::apt_screen::Screens>>,
    mut sounds: MessageWriter<crate::skate_audio::FrontEndSoundRequest>,
    real: Res<Time<Real>>,
    mut input: ResMut<crate::input::ControllerInput>,
) {
    let popups = &mut *popups;
    let waiting = waiting(&career);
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
    if let (Some(shown), None, None) = (&waiting, &popups.open, popups.retail) {
        if let Some((pages, wait_intro)) = open_retail(&career, shown, screens.as_deref_mut()) {
            (popups.retail, popups.wait_intro, popups.closing) = (Some(pages), wait_intro, None);
        }
    }
    if let (Some(pages), Some(shown)) = (popups.retail, waiting.as_ref()) {
        let movie = screens.as_mut().and_then(|s| s.layer(CAREER).get(RETAIL));
        if let Some(screen) = movie {
            let keys = if popups.wait_intro && !screen.bindings.intro_complete { &[][..] } else { &down[..] };
            for &key in keys {
                match career_screens::press(&shown.asking, key, pages) {
                    Some(Press::Page(sound)) => {
                        sounds.write(crate::skate_audio::FrontEndSoundRequest(fe_sound_id(sound)));
                        if let Err(e) = screen.input(key) {
                            error!("Skate 3 career screen: {e}");
                        }
                        popups.retail = Some(pages - 1);
                    }
                    Some(Press::Close(chosen, sound)) => {
                        sounds.write_batch(sound.map(|s| crate::skate_audio::FrontEndSoundRequest(fe_sound_id(s))));
                        if let Err(e) = screen.play("outro") {
                            error!("Skate 3 career screen: {e}");
                        }
                        career.answer = Some(chosen);
                        popups.retail = None;
                        popups.closing = Some(0.);
                    }
                    None => continue,
                }
                break;
            }
        } else {
            // The layer lost it (an APT error removes a stopped screen): answered so the career never stalls, never with a
            // poster's Accept (P12).
            career.answer = Some(unseen(shown));
            popups.retail = None;
        }
    } else if popups.retail.is_some() {
        // Nothing waits on it any more.
        popups.retail = None;
        popups.closing = Some(OUTRO_SECONDS);
    }
    if let Some(seconds) = popups.closing.as_mut() {
        *seconds += real.delta_secs();
        if let Some(layer) = screens.as_mut().map(|s| s.layer(CAREER)) {
            let ended = layer.get(RETAIL).is_none_or(|s| s.bindings.outro_complete);
            if ended || *seconds >= OUTRO_SECONDS {
                layer.close(RETAIL);
                popups.closing = None;
            }
        } else {
            popups.closing = None;
        }
    }
    match (&waiting, popups.open.is_some()) {
        (Some(shown), false) if popups.retail.is_none() && career.answer.is_none() => {
            let source = popups.source.get_or_insert_with(|| {
                let path = config.asset_root.join("private/online-ui/runtime/sk8popup.json");
                let read = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()));
                read.map_err(|e| warn!("Skate 3 career screens unavailable ({}: {e}); they answer at once", path.display())).ok()
            });
            match source.as_ref().map(|s| Runtime::load(s, &shown.text, shown.options, shown.cancelable)) {
                Some(Ok(runtime)) => {
                    popups.open = Some(runtime);
                    popups.accumulated = 0.;
                }
                // Nothing to show it with: answered so the career never stalls, never with a poster's Accept (P12).
                other => {
                    if let Some(Err(e)) = other {
                        error!("Skate 3 career screen: {e}");
                    }
                    career.answer = Some(unseen(shown));
                }
            }
        }
        (None, true) => popups.open = None,
        _ => {}
    }
    let up = popups.open.is_some() || popups.retail.is_some();
    if up != popups.pinned {
        popups.pinned = up;
        input.career = up;
    }
    let mut draws = None;
    if let (Some(runtime), Some(shown)) = (popups.open.as_mut(), waiting.as_ref()) {
        let mut chosen = None;
        for &key in &down {
            let result = runtime.input(key);
            sounds.write_batch(runtime.bindings.sounds.drain(..).map(crate::skate_audio::FrontEndSoundRequest));
            match result {
                Ok(Some(c)) => {
                    chosen = Some(c);
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    error!("Skate 3 career screen: {e}");
                    chosen = Some(unseen(shown));
                    break;
                }
            }
        }
        if let Some(c) = chosen {
            career.answer = Some(answer(c, shown.options.len()));
            popups.open = None;
            popups.pinned = false;
            input.career = false;
        } else {
            popups.accumulated = (popups.accumulated + real.delta_secs()).min(4. * FRAME);
            let mut result = Ok(());
            while popups.accumulated >= FRAME && result.is_ok() {
                popups.accumulated -= FRAME;
                result = runtime.advance();
            }
            draws = Some(result.and_then(|()| crate::apt_scene::draw(&runtime.bindings.movie, &runtime.vm, &runtime.bindings.shapes)));
        }
    }
    let Some(screens) = screens.as_mut() else { return };
    let layer = screens.layer(crate::apt_screen::ONLINE);
    match draws {
        Some(Ok(draws)) => {
            layer.extra.insert(DRAW_KEY, draws);
        }
        Some(Err(e)) => {
            error!("Skate 3 career screen stopped: {e}");
            popups.open = None;
            popups.pinned = false;
            input.career = false;
            career.answer = Some(waiting.as_ref().map_or(0, unseen));
            layer.extra.remove(DRAW_KEY);
        }
        None => {
            layer.extra.remove(DRAW_KEY);
        }
    }
}

/// The career screen waiting for an answer, if one is up.
pub(crate) fn waiting(career: &Career) -> Option<super::glue::Shown> {
    // Screen 112 is team_select's teammate pages (teammates.rs), not a popup.
    let ours = |s: &super::glue::Shown| !matches!(s.asking, Asking::Step(Step::Teammates(_)));
    career.shown.clone().filter(|s| career.answer.is_none() && career.runs() && ours(s))
}

pub(super) fn build(app: &mut App) {
    app.init_resource::<Popups>().add_systems(
        Update,
        run.before(crate::apt_screen::render)
            // Review 11-08: the screens read the pad before the career steps, so the press that answers one cannot also
            // answer the screen drive opens from it in the same frame (a Skate 101 has no wait_intro).
            .before(super::glue::Drive)
            // N4 (review 11-08): also while its own screen is up or holds the pad, so a screen a mode exit took from
            // Career.shown closes (its outro) and lets the pad go.
            .run_if(|career: Res<Career>, popups: Res<Popups>| {
                career.shown.is_some() || career.answer.is_some() || popups.closing.is_some() || popups.open.is_some() || popups.retail.is_some() || popups.pinned
            }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b_on_the_poster_is_decline() {
        assert_eq!(answer(popup_runtime::CANCEL, 2), 1);
        assert_eq!(answer(0, 2), 0);
        assert_eq!(answer(1, 2), 1);
    }

    fn config(root: &std::path::Path) -> crate::config::Config {
        crate::config::Config {
            asset_root: root.to_owned(),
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
        }
    }

    /// Review 11-08 N4: a mode exit clears a shown poster or teleport confirm (glue::mode_edge); the screen goes with it.
    /// The popup layer itself lets go: the retail movie plays its outro and closes, the stand-in's drawing goes, the pad
    /// is no longer pinned (online play takes input), and nothing stale is left to answer the career's next screen.
    #[test]
    fn a_mode_exit_under_a_career_screen_lets_go_of_its_movie_and_the_pad() {
        let dir = std::env::temp_dir().join(format!("s3career-popups-exit-{}", std::process::id()));
        let mut input = crate::input::ControllerInput::default();
        input.career = true;
        let mut app = App::new();
        // The retail poster was up (one A to go) and pinned the pad when the mode exit cleared Career.shown.
        app.insert_resource(Career::open(None, &dir))
            .insert_resource(Popups { retail: Some(1), pinned: true, ..Popups::default() })
            .insert_resource(config(&dir))
            .insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(crate::customiser::Navigation::default())
            .insert_resource(Time::<Real>::default())
            .insert_resource(input)
            .add_message::<crate::skate_audio::FrontEndSoundRequest>();
        build(&mut app);
        app.update();
        let popups = app.world().resource::<Popups>();
        assert_eq!((popups.retail, popups.open.is_some(), popups.pinned), (None, false, false), "the movie and the stand-in go");
        assert!(!app.world().resource::<crate::input::ControllerInput>().career, "the pad is let go");
        let career = app.world().resource::<Career>();
        assert_eq!((career.shown.as_ref(), career.answer), (None, None), "nothing answers for the stale screen");
    }

    /// Review 11-08 (declined to judge: Bevy system order): the career's screens read the pad before the career steps
    /// (glue::Drive). The press that answers one screen in a frame (dialog 33's A, whose result reaches drive the same
    /// frame) so cannot also answer the screen drive opens from it (the Skate 101 its graph shows, no wait_intro): that
    /// screen takes the pad from the next frame.
    #[test]
    fn the_career_screens_read_the_pad_before_the_career_steps() {
        let dir = std::env::temp_dir().join(format!("s3career-popups-order-{}", std::process::id()));
        let mut career = Career::open(None, &dir);
        super::super::glue::mode_edge(&mut career, true);
        let mut nav = crate::customiser::Navigation::default();
        nav.pressed = 0x1000;
        let mut app = App::new();
        // No sk8popup here: a screen popups.rs takes up answers at once, so an answer this frame means it saw the 101.
        app.insert_resource(career)
            .insert_resource(config(&dir))
            .insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(nav)
            .insert_resource(Time::<Real>::default())
            .insert_resource(crate::input::ControllerInput::default())
            .add_message::<crate::skate_audio::FrontEndSoundRequest>();
        // drive's part: the result the A press gave shows the Skate 101 this frame.
        let open_101 = |mut career: ResMut<Career>, nav: Res<crate::customiser::Navigation>| {
            if nav.pressed & 0x1000 != 0 && career.shown.is_none() {
                let asking = super::super::glue::Asking::Skate101 { description: String::new() };
                career.shown = Some(Shown { asking, text: String::new(), options: &["ID_COMMON_CONTINUE"], cancelable: false });
            }
        };
        app.add_systems(Update, open_101.in_set(super::super::glue::Drive));
        build(&mut app);
        app.update();
        let career = app.world().resource::<Career>();
        assert!(career.shown.is_some() && career.answer.is_none(), "the press that opened the 101 does not answer it");
    }

    /// P12 (research-1108e Q4; user preview 12): a poster that cannot be shown is never accepted. Its retail movie
    /// leaving the layer (an APT error removes a stopped screen) and the stand-in having nothing to draw with both
    /// answer the poster's Decline (its B, hudno), so no row starts without an A on a poster that was up; any other
    /// screen still answers its first option (a Continue, an OK or a No), so the career never stalls.
    #[test]
    fn a_poster_that_cannot_be_shown_is_declined_never_accepted() {
        let dir = std::env::temp_dir().join(format!("s3career-popups-unseen-{}", std::process::id()));
        let poster = |row: &str| Shown {
            asking: Asking::Step(Step::Poster(row.into())),
            text: "#PCU Tour".into(),
            options: super::super::glue::ACCEPT_DECLINE,
            cancelable: true,
        };
        let answered = |shown: Shown, popups: Popups| {
            let mut career = Career::open(None, &dir);
            super::super::glue::mode_edge(&mut career, true);
            career.shown = Some(shown);
            let mut app = App::new();
            // No Screens and no sk8popup under the temp root: the retail movie is gone and the stand-in cannot load.
            app.insert_resource(career)
                .insert_resource(popups)
                .insert_resource(config(&dir))
                .insert_resource(ButtonInput::<KeyCode>::default())
                .insert_resource(crate::customiser::Navigation::default())
                .insert_resource(Time::<Real>::default())
                .insert_resource(crate::input::ControllerInput::default())
                .add_message::<crate::skate_audio::FrontEndSoundRequest>();
            build(&mut app);
            app.update();
            app.world().resource::<Career>().answer
        };
        // The retail poster was up (one A to go) and left the layer.
        assert_eq!(answered(poster("photo_univ_08"), Popups { retail: Some(1), ..Popups::default() }), Some(1), "the lost poster is declined");
        // No movie to show it with at all.
        assert_eq!(answered(poster("photo_univ_08"), Popups::default()), Some(1), "an unshowable poster is declined");
        // The other screens keep the never-stall first option.
        let skate101 = Shown { asking: Asking::Skate101 { description: String::new() }, text: String::new(), options: &["ID_COMMON_CONTINUE"], cancelable: false };
        assert_eq!(answered(skate101, Popups::default()), Some(0));
        let yes_no = Shown { asking: Asking::YesNo, text: "#t".into(), options: super::super::glue::NO_YES, cancelable: false };
        assert_eq!(answered(yes_no.clone(), Popups::default()), Some(0), "No, never Yes");
        assert_eq!((unseen(&yes_no), unseen(&poster("ftl_univ_02"))), (0, 1));
    }

    /// User preview 11-08 P4 (moving under the sign-up poster): while a career screen is up (the poster, on the sk8popup
    /// stand-in here) the pad stays held although another binding writes ControllerInput.pinned every frame: Skate 2's
    /// tutorial publish (skate2_challenge.rs `input.pinned = self.pinned`) and Skate 1's drive (skate1_challenge.rs
    /// `input.pinned = state.pin`) write their own, false, on every map. SKATE3_ASSET_ROOT (the installed sk8popup).
    #[test]
    #[ignore = "requires the installed sk8popup (SKATE3_ASSET_ROOT)"]
    fn a_career_screen_holds_the_pad_through_another_bindings_pin() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_ASSET_ROOT").expect("set SKATE3_ASSET_ROOT"));
        let dir = std::env::temp_dir().join(format!("s3career-popups-pin-{}", std::process::id()));
        let mut career = Career::open(None, &dir);
        super::super::glue::mode_edge(&mut career, true);
        let asking = super::super::glue::Asking::YesNo;
        career.shown = Some(Shown { asking, text: "#PCU Tour".into(), options: super::super::glue::ACCEPT_DECLINE, cancelable: true });
        let mut app = App::new();
        app.insert_resource(career)
            .insert_resource(config(&root))
            .insert_resource(ButtonInput::<KeyCode>::default())
            .insert_resource(crate::customiser::Navigation::default())
            .insert_resource(Time::<Real>::default())
            .insert_resource(crate::input::ControllerInput::default())
            .add_message::<crate::skate_audio::FrontEndSoundRequest>();
        build(&mut app);
        // Skate 2's publish / Skate 1's drive on the University map: their own pin, every frame, after the career's.
        app.add_systems(Update, (|mut input: ResMut<crate::input::ControllerInput>| input.pinned = false).after(run));
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().resource::<Popups>().open.is_some(), "the poster is up");
        assert!(app.world().resource::<crate::input::ControllerInput>().gated(), "the poster holds the pad");
    }
}
