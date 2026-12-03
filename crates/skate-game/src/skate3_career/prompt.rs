//! The sign-up and teleport prompt (spec 6.2; stage1_teleport 2.5; SI3): the HUD's sign-up component (factory 0x82659A10:
//! vtable 0x82305B34, screen 59 SignUpHUD = hud2/actionoverlay2) on the career layer. Show (vt+0x34, 0x82665CD0) plays its
//! sound and sends the movie the state 0x82665E88 maps from the sign-up source's: a row's sign-up 1 (one Own the Spot row
//! 5), a teleport 2; Hide (vt+0x38, 0x82665D48) sends 0, the movie's button_outro; a change of the source's state while
//! up sends the new one (0x82665FC0). The movie reads a row's title from HUDComponents.SignUp_GetChallengeTitle (the
//! component's +0x3C, 0x82665DA0) and a teleport's from SignUpPoster.GetTeleportTitle. The source's state 3 (the sign-up
//! manager's 0x82D531A0 state 1: rows in range, the challenge system idle but its ready list not; glue.rs prompt_now)
//! sends 6, kActionOverlayState_Disabled: the row's title, the D-pad Up icon and ID_MESSAGE_PLEASE_WAIT. Not tested in
//! play.

use bevy::prelude::*;
use serde_json::json;

use super::glue::Career;
use super::teleport_run::TeleportRun;

/// The career layer's name for the movie: drawn after the minimap ("0-minimap"), before the career's own screens.
const SCREEN: &str = "1-signup";
const MOVIE: &str = "actionoverlay2";
/// Show's sound (0x82665CE4-0x82665CFC: 0x825DFAF0(0xFD2DC6E9E25D123D, 0), the front end's play).
const SHOW_SOUND: u64 = 0xFD2D_C6E9_E25D_123D;
const TITLE: &str = "HUDComponents.SignUp_GetChallengeTitle";
const TELEPORT_TITLE: &str = "SignUpPoster.GetTeleportTitle";

/// The sign-up manager's prompt (glue's `Career::prompt`): the title the movie shows (the row's, or
/// ID_SIGNUP_MULTIPLIESIGNUP_SIGNUPHUD's with several rows in range), whether it is one Own the Spot row and whether it
/// waits (SI3: the source's state 3, Please wait).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignUp {
    pub title: String,
    pub spot: bool,
    pub wait: bool,
}

/// What the component shows: a teleport's HUD first, else the sign-up manager's prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Prompt {
    SignUp(SignUp),
    Teleport(String),
}

fn wanted(sign_up: Option<&SignUp>, teleport: Option<&str>) -> Option<Prompt> {
    teleport.map(|t| Prompt::Teleport(t.to_owned())).or_else(|| sign_up.cloned().map(Prompt::SignUp))
}

/// What the component shows this frame: nothing once the career's state is gone (SI10: Extras > Start a New Career drops
/// it, and drive, which sets the prompt each frame, and teleport_run stop with it), else [`wanted`].
fn want(career: &Career, teleport: Option<&str>) -> Option<Prompt> {
    career.state.as_ref().and(wanted(career.prompt.as_ref(), teleport))
}

/// actionoverlay2's SetState for a prompt (0x82665E88): 1 kActionOverlayState_Challenge, 5 _OTS, 2 _Teleport, 6
/// _Disabled (the source's state 3, whatever the row); 0 hides.
fn state(prompt: Option<&Prompt>) -> u8 {
    match prompt {
        Some(Prompt::SignUp(s)) if s.wait => 6,
        Some(Prompt::SignUp(s)) if s.spot => 5,
        Some(Prompt::SignUp(_)) => 1,
        Some(Prompt::Teleport(_)) => 2,
        None => 0,
    }
}

/// Opens the movie with each map, as the HUD's movies load; then sends it what changed.
#[allow(clippy::needless_pass_by_value)]
fn draw(
    career: Res<Career>,
    run: Option<Res<TeleportRun>>,
    screens: Option<ResMut<crate::apt_screen::Screens>>,
    map: Res<crate::map_transition::CurrentMap>,
    mut sounds: MessageWriter<crate::skate_audio::FrontEndSoundRequest>,
    mut shown: Local<(Option<u64>, Option<Prompt>)>,
) {
    let Some(mut screens) = screens else { return };
    let layer = screens.layer(crate::apt_screen::CAREER);
    if shown.0 != Some(map.generation) {
        *shown = (Some(map.generation), None);
        if let Err(e) = layer.open(SCREEN, MOVIE, &[]) {
            layer.close(SCREEN);
            debug!("Skate 3 sign-up HUD unavailable: {e}");
        }
    }
    let Some(screen) = layer.get(SCREEN) else { return };
    let want = want(&career, run.as_ref().and_then(|r| r.hud.as_deref()));
    if want == shown.1 {
        return;
    }
    match &want {
        Some(Prompt::SignUp(s)) => screen.answer(TITLE, json!(crate::apt_text::literal(&s.title))),
        Some(Prompt::Teleport(t)) => screen.answer(TELEPORT_TITLE, json!(crate::apt_text::literal(t))),
        None => {}
    }
    if shown.1.is_none() && want.is_some() {
        sounds.write(crate::skate_audio::FrontEndSoundRequest(SHOW_SOUND));
    }
    if let Err(e) = screen.call("SetState", &[json!(state(want.as_ref()))]) {
        warn!("Skate 3 sign-up HUD: {e}");
    }
    shown.1 = want;
}

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, draw);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SI3 (0x82665E88): the movie's state per prompt: a row's sign-up 1, one Own the Spot row 5, a teleport 2, a waiting
    /// prompt 6 whatever its row (the source's state 3), none 0 (Hide, 0x82665D48); a teleport's HUD before the sign-up
    /// manager's prompt.
    #[test]
    fn each_prompt_sets_the_sign_up_huds_state() {
        let row = SignUp { title: "Ollie Timing".into(), ..SignUp::default() };
        let spot = SignUp { title: "The Bowl".into(), spot: true, ..SignUp::default() };
        assert_eq!(state(wanted(Some(&row), None).as_ref()), 1);
        assert_eq!(state(wanted(Some(&spot), None).as_ref()), 5);
        assert_eq!(state(wanted(Some(&SignUp { wait: true, ..row.clone() }), None).as_ref()), 6, "Please wait");
        assert_eq!(state(wanted(Some(&SignUp { wait: true, ..spot.clone() }), None).as_ref()), 6, "an Own the Spot row waits too");
        assert_eq!(state(wanted(Some(&row), Some("Back to the top")).as_ref()), 2, "a teleport's HUD first");
        assert_eq!(state(wanted(None, None).as_ref()), 0);
    }

    /// SI10: the sign-up prompt and a teleport's HUD go with the career's state (Extras > Start a New Career).
    #[test]
    fn no_prompt_shows_once_the_careers_state_is_gone() {
        let dir = std::env::temp_dir().join(format!("s3career-prompt-gone-{}", std::process::id()));
        let mut career = Career::open(None, &dir);
        career.state = Some(super::super::core::CareerState::new(std::sync::Arc::new(super::super::data::CareerData::default())));
        career.prompt = Some(SignUp { title: "Ollie Timing".into(), ..SignUp::default() });
        assert_eq!(want(&career, None), Some(Prompt::SignUp(SignUp { title: "Ollie Timing".into(), ..SignUp::default() })));
        career.state = None;
        assert_eq!(want(&career, None), None, "the sign-up prompt goes");
        assert_eq!(want(&career, Some("Back to the top")), None, "the teleport's HUD goes");
    }

    fn texts(screen: &crate::apt_screen::Screen) -> Vec<String> {
        (screen.bindings.movie.instances.keys())
            .filter_map(|&id| match screen.vm.get(id, "_displayText") {
                crate::apt_vm::Value::Text(t) if !t.is_empty() => Some(t),
                _ => None,
            })
            .collect()
    }

    /// APT-GAMMA (lead 11-08, measure only): the sign-up component's Sign Up state, both blends.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) with actionoverlay2"]
    fn apt_gamma_sign_up() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR")).join("screens");
        let out = std::path::PathBuf::from(std::env::var_os("SKATE_CORE_MENU_OUT").expect("set SKATE_CORE_MENU_OUT"));
        let mut screen = crate::apt_screen::Screen::load(&root.join(format!("runtime/{MOVIE}.json")), &[]).unwrap();
        for _ in 0..10 {
            screen.advance().unwrap();
        }
        screen.answer(TITLE, json!(crate::apt_text::literal("Ollie Timing")));
        screen.answer(TELEPORT_TITLE, json!(crate::apt_text::literal("Back to the top")));
        screen.call("SetState", &[json!(1)]).unwrap();
        for _ in 0..30 {
            screen.advance().unwrap();
        }
        crate::core_menu_runtime::tests::gamma_compare(&screen.draws().unwrap(), &root, "sign-up", &out.join("apt-gamma-sign-up.png"));
    }

    /// SI3: actionoverlay2 (SKATE3_CAREER_DIR) as the component drives it: a row's state shows Sign Up with the row's
    /// title, a teleport's its title and a waiting row's Please Wait with the row's title, asking nothing unanswered; 0
    /// plays it out. PNGs for the lead in SKATE_CORE_MENU_OUT (si3-signup.png, si3-teleport.png, si3-pleasewait.png).
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) with actionoverlay2"]
    fn the_sign_up_hud_shows_the_row_or_the_teleport() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR")).join("screens");
        let out = std::env::var_os("SKATE_CORE_MENU_OUT").map(std::path::PathBuf::from);
        let wait = SignUp { title: "Ollie Timing".into(), wait: true, ..SignUp::default() };
        let cases: [(Prompt, &[&str], &str); 3] = [
            (Prompt::SignUp(SignUp { title: "Ollie Timing".into(), ..SignUp::default() }), &["Ollie Timing"], "si3-signup.png"),
            (Prompt::Teleport("Back to the top".into()), &["Back to the top"], "si3-teleport.png"),
            (Prompt::SignUp(wait), &["Ollie Timing", "Please Wait"], "si3-pleasewait.png"),
        ];
        for (prompt, titles, png) in cases {
            let mut screen = crate::apt_screen::Screen::load(&root.join(format!("runtime/{MOVIE}.json")), &[]).unwrap();
            for _ in 0..10 {
                screen.advance().unwrap();
            }
            screen.answer(TITLE, json!(crate::apt_text::literal("Ollie Timing")));
            screen.answer(TELEPORT_TITLE, json!(crate::apt_text::literal("Back to the top")));
            screen.call("SetState", &[json!(state(Some(&prompt)))]).unwrap();
            for _ in 0..30 {
                screen.advance().unwrap();
            }
            assert!(screen.bindings.unanswered.is_empty(), "{:?}", screen.bindings.unanswered);
            let shown = texts(&screen);
            for title in titles {
                assert!(shown.iter().any(|t| t.contains(title)), "{prompt:?} {title}: {shown:?}");
            }
            assert_eq!(screen.field("mVisible"), json!(true), "{prompt:?}: Show(true)");
            assert!(!screen.draws().unwrap().is_empty(), "{prompt:?} draws");
            if let Some(out) = &out {
                crate::core_menu_runtime::tests::raster_draws(&screen.draws().unwrap(), &root, &out.join(png));
            }
            screen.call("SetState", &[json!(state(None))]).unwrap();
            assert_eq!(screen.field("mVisible"), json!(false), "{prompt:?}: 0 is Show(false), the button_outro");
        }
    }
}
