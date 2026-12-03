//! NIS-SKIP-STORY (TU3, TRACED 11-09): A skips a Skate 3 scene as retail's in-game state does. The FE input pump
//! (0x825DFDC8) hands a pressed AptNext (A) to the top FE state; the in-game state (StateManagerFrontEnd states[1], vtable
//! 0x82302A10) answers it with NISPlayer::Skip (0x825EFF98 -> 0x8285F0E8), which [`Cutscene::skip`] takes or refuses as
//! SceneManagerImpl does. A screen over the game is the top state then and takes the press, the press that closes it
//! included: the Start menu, a lesson's or a row's end screens, a career popup, the Free Play screens.

use bevy::prelude::*;

use crate::challenge::cutscene::Cutscene;

/// The frame's A to the running scene, unless a screen over the game (now or the frame before) takes it.
#[allow(clippy::too_many_arguments)]
fn skip(
    (keys, nav): (Option<Res<ButtonInput<KeyCode>>>, Option<Res<crate::customiser::Navigation>>),
    graphics: Option<Res<crate::graphics_menu::Menu>>,
    lesson: Option<Res<super::lesson_run::LessonRun>>,
    film: Option<Res<super::film_run::FilmRun>>,
    popups: Option<Res<super::popups::Popups>>,
    free_play: Option<Res<super::freeplay::FreePlayUi>>,
    mut cutscene: Option<ResMut<Cutscene>>,
    mut covered: Local<bool>,
) {
    let up = graphics.is_some_and(|g| g.open)
        || lesson.is_some_and(|l| l.screens_up())
        || film.is_some_and(|f| f.screens_up())
        || popups.is_some_and(|p| p.up())
        || free_play.is_some_and(|f| f.is_open());
    let was = std::mem::replace(&mut *covered, up);
    let pressed = keys.zip(nav).is_some_and(|(k, n)| super::film_run::Pad::read(&k, &n).buttons[0]);
    if pressed && !up && !was && cutscene.as_deref_mut().is_some_and(Cutscene::skip) {
        info!("Skate 3: A skipped the scene (NISSkipped)");
    }
}

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, skip);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NIS-SKIP-STORY (TU3, TRACED 11-09): A with the in-game state on top skips the running scene (a story scene, record
    /// kind 19, started skippable); with the Start menu up the press is the menu's, the press that closes it included.
    #[test]
    fn a_skips_the_running_scene_unless_a_screen_is_up() {
        let dir = std::env::temp_dir().join(format!("s3career-nis-skip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cam.json"), r#"{"space":0,"samples":[[0,0,0,0,0,0,1,0,1,1],[10,0,0,0,0,0,1,0,1,1]]}"#).unwrap();
        std::fs::write(dir.join("tutorial.json"), r#"{"scenes":{"tut":{"origin":[0,0,0],"tracks":[],"camera":"cam.json","kind":19}}}"#).unwrap();
        for (before, now, skips) in [(false, false, true), (true, true, false), (true, false, false)] {
            let mut cutscene = Cutscene::default();
            cutscene.start(&dir, "tut");
            cutscene.allow_skip();
            cutscene.run_for_test(0.5);
            let mut menu = crate::graphics_menu::test_menu();
            menu.open = before;
            let mut app = App::new();
            app.insert_resource(cutscene)
                .insert_resource(menu)
                .init_resource::<ButtonInput<KeyCode>>()
                .init_resource::<crate::customiser::Navigation>();
            build(&mut app);
            app.update();
            app.world_mut().resource_mut::<crate::graphics_menu::Menu>().open = now;
            app.world_mut().resource_mut::<crate::customiser::Navigation>().pressed = 0x1000;
            app.update();
            assert_eq!(app.world().resource::<Cutscene>().skipped(), skips, "menu up before {before}, now {now}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
