//! The career's half of the Skate 3 minimap (crate::skate3_minimap; research-minimap.md 3.3-3.6): MiniMapManager's mode
//! entry and exit, its Refresh of the sign-up icons, the running row's group, the presentation events' icons and the AI
//! dots. Refresh (0x8254DF70, vt+0x58) runs on the challenge system's broadcast 0x82BD17C0 (its vt+0x30), with the
//! system's mode (+0x12798) and a reference to the current World record (+0x127A0, class BC69C54E6E102D88). TRACED callers:
//! the mode entry 0x82552650 (not Party Play's), a world change 0x82BD2280, Challenge.CompleteChallenge 0x8283FD00 (every
//! row's cleanup, objectives_shared L1327 / tutorials.lua L134), the status change 0x82BCFA20, the startup activations
//! 0x82BCF3B0 and a manager registered while the system runs 0x82BCFFC8. An ActivateChallenge alone (vt+0x20,
//! 0x82BCF738) does not refresh. Not tested in play.
use std::collections::BTreeSet;

use bevy::prelude::*;
use serde_json::Value as Json;

use super::data::CareerData;
use super::glue::{Career, ChallengeResult, StartRow};
use crate::skate3_minimap::{ALL, Icon, Kind, MiniMap, skater_colour};

/// The objective statuses whose groups play (skate3_objectives SetStatus 0x82c73fc8).
const ACTIVE: u8 = crate::skate3_objectives::ACTIVE;
const COMPLETE: u8 = crate::skate3_objectives::COMPLETE;
/// AddIcon / RemoveIcon (presentation events 66 / 67).
const ADD_ICON: u64 = 66;
const REMOVE_ICON: u64 = 67;

#[derive(Default)]
struct Seen {
    runs: bool,
    /// The world and the map load (CurrentMap's generation) the sign-ups were made for.
    world: (Option<String>, u64),
    /// The career row running (StartRow to its ChallengeResult) and whether its AI are dots (B7D4C1528E49806D).
    row: Option<(String, bool)>,
    /// The lesson's last Show / HideMiniMap and AddIcon set; Follow the Leader's objective (row, status).
    lesson: Option<(Option<bool>, BTreeSet<(String, String)>)>,
    follow: Option<(String, Option<u8>)>,
}

/// A locator's translation.
fn at(d: &CareerData, locator: &str) -> Option<Vec3> {
    d.locators.get(locator).map(|l| Vec3::new(l.matrix[3][0], l.matrix[3][1], l.matrix[3][2]))
}

/// Refresh's icons (0x8254DF70): each active row of the current world the build has (82BD2328 over the world reference),
/// at its SignUpLocation or Location (0x82D53ED8; a locator the world lacks gives none, 0x82910CE8), when ShouldTrack keeps
/// it (0x8254DC68, the export's `tracked`), its icon definition's texture and hide distance.
fn signups(career: &Career, mm: &MiniMap, world: &str) -> Vec<Icon> {
    let (Some(state), Some(table)) = (career.state.as_ref(), mm.data.as_ref()) else { return Vec::new() };
    let d = &state.data;
    state
        .rules
        .active
        .iter()
        .filter(|name| !career.built.hides(d, name))
        .filter_map(|name| {
            let (row, icon) = (d.row(name)?, table.rows.get(name).filter(|i| i.tracked)?);
            let (w, l) = icon.signup.as_ref().map_or((&row.world, &row.location), |p| (&p.world, &p.location));
            (w == world).then_some(())?;
            Some(Icon::new(icon.texture.clone()?, at(d, l)?, icon.hide))
        })
        .collect()
}

/// The (add, name, locator) of the AddIcon / RemoveIcon events in `objective`'s `group` (intro / complete) of a row file.
fn icon_events(file: &Json, objective: &str, group: &str) -> Vec<(bool, String, String)> {
    let objectives = file["groups"].as_object().into_iter().flat_map(|g| g.values()).flat_map(|v| v.as_array().into_iter().flatten());
    let objectives = objectives.flat_map(|g| g["objectives"].as_array().into_iter().flatten());
    objectives
        .filter(|o| o["key"] == objective)
        .flat_map(|o| o["groups"][group].as_array().into_iter().flatten())
        .filter_map(|e| {
            let kind = e["kind"].as_u64()?;
            let arg = |i: usize| e["args"][i].as_str().unwrap_or_default().to_owned();
            (kind == ADD_ICON || kind == REMOVE_ICON).then(|| (kind == ADD_ICON, arg(0), arg(1)))
        })
        .collect()
}

#[allow(clippy::too_many_arguments, clippy::needless_pass_by_value)]
fn feed(
    mm: Option<ResMut<MiniMap>>,
    career: Res<Career>,
    map: Res<crate::map_transition::CurrentMap>,
    (mut starts, mut results): (MessageReader<StartRow>, MessageReader<ChallengeResult>),
    (lesson, follow, riders): (Option<Res<super::lesson_run::LessonRun>>, Option<Res<super::follow_run::FollowRun>>, Option<Res<crate::physics::riders::Riders>>),
    mut seen: Local<Seen>,
) {
    let Some(mut mm) = mm else { return };
    let mm = &mut *mm;
    let runs = career.runs();
    let d = career.state.as_ref().map(|s| s.data.clone());
    let world = d.as_ref().and_then(|d| super::glue::world_now(d, &career.built, &map));
    let mut refresh = false;
    // OnEnterMode / OnExitMode with the career's mode (4) and the mode entry's Refresh; entered again should an online
    // session's exit have dropped the groups in the frames the career resumed.
    if runs && (!seen.runs || !mm.has(Kind::SignUps)) {
        mm.enter_mode(true);
        refresh = true;
    } else if !runs && seen.runs {
        mm.challenge_end();
        mm.exit_mode();
        seen.row = None;
    }
    seen.runs = runs;
    // A world change (0x82BD2280): the reference changes, the icons follow.
    if (&world, map.generation) != (&seen.world.0, seen.world.1) {
        seen.world = (world.clone(), map.generation);
        refresh = true;
    }
    // OnChallengeStart / OnChallengeEnd and CompleteChallenge's Refresh for the career's own rows.
    for s in starts.read() {
        let icon = mm.data.as_ref().and_then(|t| t.rows.get(&s.row)).cloned().unwrap_or_default();
        mm.challenge_start(if icon.max_icons == 0 { ALL } else { icon.max_icons });
        seen.row = Some((s.row.clone(), icon.ai_dot));
    }
    for _ in results.read() {
        mm.challenge_end();
        seen.row = None;
        refresh = true;
    }
    if refresh && runs && let Some(world) = world.as_deref() {
        let icons = signups(&career, mm, world);
        mm.refresh(icons);
    }
    // A lesson's Show / HideMiniMap (main.minimap's element) and AddIcon / RemoveIcon; Follow the Leader's objective groups'
    // icons by its status; each run's end Resets the provider (0x82577960, INFERRED: with the row's presentation groups).
    let now = lesson.as_deref().and_then(super::lesson_run::LessonRun::minimap);
    if let Some((element, icons)) = &now {
        let (was_element, was) = seen.lesson.clone().unwrap_or_default();
        if *element != was_element && let Some(e) = element {
            mm.element = *e;
        }
        let locate = |l: &str| d.as_deref().and_then(|d| at(d, l));
        for (name, l) in icons.difference(&was) {
            if let Some(p) = locate(l) {
                mm.present_add(name, l, p);
            }
        }
        for (name, l) in was.difference(icons) {
            mm.present_remove(name, l);
        }
    } else if seen.lesson.is_some() {
        mm.present_reset();
    }
    seen.lesson = now.map(|(e, i)| (e, i.clone()));
    let objective = follow.as_deref().and_then(super::follow_run::FollowRun::objective);
    if objective != seen.follow {
        if let (Some((row, Some(status))), Some(d)) = (&objective, d.as_deref())
            && seen.follow.as_ref().is_none_or(|(r, s)| r != row || *s != Some(*status))
        {
            let group = match *status {
                ACTIVE => Some("intro"),
                COMPLETE => Some("complete"),
                _ => None,
            };
            let file = group.and_then(|_| std::fs::read(d.root.join("rows").join(format!("{row}.json"))).ok()).and_then(|b| serde_json::from_slice::<Json>(&b).ok());
            for (add, name, l) in file.zip(group).map(|(f, g)| icon_events(&f, &format!("{row}_0"), g)).unwrap_or_default() {
                match (add, at(d, &l)) {
                    (true, Some(p)) => mm.present_add(&name, &l, p),
                    (true, None) => {}
                    (false, _) => mm.present_remove(&name, &l),
                }
            }
        }
        if objective.is_none() {
            mm.present_reset();
        }
        seen.follow = objective;
    }
    // The skater dots (8254E540): the running row's AI when its row spawns them as dots (SpawnAIAtLocation's slot+0x7A,
    // 0x8284A248), slots 1.. after the player's (FilmAIID[1] = LocalPlayerID + 1); the player has none in the career.
    if runs {
        let dots = match (&seen.row, riders.as_deref(), mm.data.as_ref()) {
            (Some((_, true)), Some(riders), Some(table)) => riders
                .roots()
                .enumerate()
                .filter_map(|(i, root)| Some(Icon { colour: skater_colour(None, i + 1), ..table.icon("skater", Vec3::new(root[3][0], root[3][1], root[3][2]))? }))
                .collect(),
            _ => Vec::new(),
        };
        mm.set(Kind::Skaters, dots);
    }
}

pub(super) fn build(app: &mut App) {
    app.add_systems(Update, feed.after(super::glue::Drive).before(crate::skate3_minimap::Drawing));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skate3_career::data::{Locator, Row};
    use crate::skate3_minimap::{Data, Def, RowIcon};
    use std::sync::Arc;

    fn locator(x: f32) -> Locator {
        Locator { map: String::new(), matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [x, 0., 0., 1.]], slots: Vec::new() }
    }

    /// Refresh (0x8254DF70): the active rows of the current world, at their Location (SignUpLocation where they have one),
    /// ShouldTrack's alone, with their icon; nothing outside the career's mode; a challenge start empties them.
    #[test]
    fn the_sign_up_icons_are_the_active_rows_of_this_world() {
        let mut d = CareerData::default();
        let row = |world: &str, l: &str| Row { world: world.into(), location: l.into(), ..Row::default() };
        d.rows.insert("ftl_univ_02".into(), row("dist_university", "a"));
        d.rows.insert("film_univ_05".into(), row("dist_university", "b"));
        d.rows.insert("s_k_a_t_e_univ_01".into(), row("dist_university", "a"));
        d.rows.insert("tut_sksc_01".into(), row("dist_skateschool", "a"));
        d.rows.insert("vert_skp5_01".into(), row("dist_parks", "a"));
        for (l, x) in [("a", 1.), ("b", 2.), ("c", 3.)] {
            d.locators.insert(l.into(), locator(x));
        }
        let mut career = Career::open(None, &std::env::temp_dir());
        let mut state = super::super::core::CareerState::new(Arc::new(d));
        state.rules.active = ["ftl_univ_02", "film_univ_05", "s_k_a_t_e_univ_01", "tut_sksc_01", "vert_skp5_01"].map(String::from).to_vec();
        career.state = Some(state);
        career.built = super::super::stage::Built::everything();
        let icon = |t: &str, tracked: bool| RowIcon { texture: Some(t.into()), hide: 1000., tracked, ai_dot: false, max_icons: 128, signup: None };
        let mut table = Data { icons: Default::default(), rows: Default::default() };
        table.rows.insert("ftl_univ_02".into(), icon("mini_follow", true));
        table.rows.insert("film_univ_05".into(), icon("mini_spotfilm", true));
        table.rows.insert("s_k_a_t_e_univ_01".into(), icon("mini_skate", false));
        table.rows.insert("tut_sksc_01".into(), icon("mini_tutorial", true));
        let mut vert = icon("mini_vert", true);
        vert.signup = Some(crate::skate3_career::data::Place { world: "dist_university".into(), location: "c".into() });
        table.rows.insert("vert_skp5_01".into(), vert);
        table.icons.insert("x".into(), Def::default());
        let mut mm = MiniMap::default();
        mm.data = Some(table);
        let got = signups(&career, &mm, "dist_university");
        let names: Vec<(&str, f32)> = got.iter().map(|i| (i.texture.as_str(), i.at.x)).collect();
        assert_eq!(names, [("mini_follow", 1.), ("mini_spotfilm", 2.), ("mini_vert", 3.)]);
        mm.refresh(got.clone());
        assert!(mm.icons(Kind::SignUps).is_empty(), "outside the career's mode no group");
        mm.enter_mode(true);
        mm.refresh(got);
        assert_eq!(mm.icons(Kind::SignUps).len(), 3);
        mm.challenge_start(ALL);
        assert!(mm.icons(Kind::SignUps).is_empty());
    }

    /// Follow the Leader's objective: its intro group's AddIcon (race_final at <row>_vi_01) and its complete group's
    /// RemoveIcon, read from the row file as the objective's groups play them.
    #[test]
    fn the_objective_groups_carry_the_finish_icon() {
        let file = serde_json::json!({"groups": {"ObjectivesOwned": [{"objectives": [{"key": "ftl_univ_02_0", "groups": {
            "intro": [{"kind": 66, "args": ["race_final", "ftl_univ_02_vi_01"], "flags": 0}],
            "complete": [{"kind": 21, "args": ["", ""], "flags": 0}, {"kind": 67, "args": ["race_final", "ftl_univ_02_vi_01"], "flags": 0}]}}]}]}});
        assert_eq!(icon_events(&file, "ftl_univ_02_0", "intro"), [(true, "race_final".into(), "ftl_univ_02_vi_01".into())]);
        assert_eq!(icon_events(&file, "ftl_univ_02_0", "complete"), [(false, "race_final".into(), "ftl_univ_02_vi_01".into())]);
        assert!(icon_events(&file, "other_0", "intro").is_empty());
    }

    /// Stage 1 on the export (SKATE3_CAREER_DIR): PCU Tour's row file adds the finish icon, and every stage-1 row the
    /// career shows on the minimap has a texture the atlas has.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR) with the minimap"]
    fn the_stage_one_rows_have_their_icons() {
        let root = std::path::PathBuf::from(std::env::var("SKATE3_CAREER_DIR").unwrap());
        let table: Data = serde_json::from_slice(&std::fs::read(root.join("minimap/minimap.json")).unwrap()).unwrap();
        let file: Json = serde_json::from_slice(&std::fs::read(root.join("rows/ftl_univ_02.json")).unwrap()).unwrap();
        assert_eq!(icon_events(&file, "ftl_univ_02_0", "intro"), [(true, "race_final".into(), "ftl_univ_02_vi_01".into())]);
        assert_eq!(table.def("race_final").and_then(|d| d.texture.as_deref()), Some("mini_gate_final"));
        assert_eq!(table.def("skater").and_then(|d| d.texture.as_deref()), Some("mini_skater"));
        let want = [("ftl_univ_02", "mini_follow"), ("ftl_univ_03", "mini_follow"), ("photo_univ_08", "mini_spotphoto"), ("film_univ_05", "mini_spotfilm"),
            ("tut_sksc_01", "mini_tutorial"), ("tele_school_to_world", "mini_teleport"), ("tele_sksc_01", "mini_blank")];
        for (row, texture) in want {
            let icon = &table.rows[row];
            assert!(icon.tracked, "{row}");
            assert_eq!(icon.texture.as_deref(), Some(texture), "{row}");
            assert!(root.join("screens/minimap").join(format!("{texture}.png")).is_file(), "{texture}");
        }
        assert!(table.rows["ftl_univ_02"].ai_dot && !table.rows["photo_univ_08"].ai_dot);
        assert_eq!(table.rows["tele_school_to_world"].hide, 500.);
    }
}
