//! Screen 112 (FE 66; SI2, lead ruling 11-08): the reward chain's Teammates step opens team_select's teammate pages
//! (unlock_teammate.swf) and their close answers it. While the story runs, team views show the boss and the teammates
//! it has unlocked only ([`crate::team_select::TeamUi::story`]). Saved members are never deleted: the rest stay saved,
//! hidden until their slot unlocks, and a page whose slot holds one presents it.

use bevy::prelude::*;

use super::core::Step;
use super::glue::{Asking, Career};
use super::mode::GameMode;
use crate::team_select::{TeamUi, UnlockPages};

/// The first slot of `pages` new teammates once the story counts `unlocked` (the reward counted them already):
/// Unlock_GetTeammateToEdit 0x825C3CB0, the teammate count + (counter - pages) at counter 0.
#[must_use]
pub fn first_slot(unlocked: u32, pages: u32) -> usize {
    unlocked.saturating_sub(pages) as usize + 1
}

/// The pages of the Teammates step the career waits on.
fn asked(career: &Career) -> Option<u32> {
    let shown = career.shown.as_ref().filter(|_| career.answer.is_none() && career.runs())?;
    match shown.asking {
        Asking::Step(Step::Teammates(pages)) => Some(pages),
        _ => None,
    }
}

fn run(
    mut career: ResMut<Career>,
    mut ui: ResMut<TeamUi>,
    mode: Option<Res<GameMode>>,
    config: Res<crate::config::Config>,
    mut input: ResMut<crate::input::ControllerInput>,
    mut open: Local<bool>,
) {
    ui.story = career.story_teammates(mode.map_or(GameMode::SinglePlayer, |m| *m));
    match (asked(&career), *open) {
        (Some(pages), false) => {
            let unlocked = career.state.as_ref().map_or(pages, |s| s.teammates);
            let screens = super::root(&config.asset_root).join("screens");
            ui.unlocked = false;
            ui.unlock = Some(UnlockPages { first: first_slot(unlocked, pages), pages: pages as usize, screens });
            // The pages hold the pad as the career's other screens do (popups.rs).
            (*open, input.career) = (true, true);
        }
        (Some(_), true) if std::mem::take(&mut ui.unlocked) => career.answer = Some(0),
        (None, true) => (*open, input.career, ui.unlocked) = (false, false, false),
        _ => {}
    }
}

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, run.before(super::glue::Drive).run_if(resource_exists::<TeamUi>));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SI2: page 0's slot is the first new one (0x825C3CB0): one teammate unlocked, slot 1; the third and fourth
    /// unlocked together, slots 3 and 4.
    #[test]
    fn the_pages_start_at_the_first_new_slot() {
        assert_eq!(first_slot(1, 1), 1);
        assert_eq!(first_slot(4, 2), 3);
        assert_eq!(first_slot(0, 1), 1, "a count that missed the reward still starts at slot 1");
    }
}
