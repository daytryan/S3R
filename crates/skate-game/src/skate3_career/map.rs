//! The career's Challenge Map lists (stage 1 Task 29): the Challenges and Completed tabs of skatercollections'
//! map_listing "progression" (a folder per challenge filter, holding the career rows its Lua lets through) and what Sign
//! up and Teleport on a row do. The Locations tab stays challenge_map's. Not tested in play.
//!
//! Retail's listing manager (0x82D0B800) takes its sources from the map (0x82645B70: every challenge row whose DebugOnly,
//! FD40E4A31027C984, is false), keeps what the tab's filter lets through (0x82D0C6A0, kept as [mgr+0xE5F8] at 0x82D0C460)
//! and runs each child filter over that list (0x82D0D728 -> BuildNodeFromFilter 0x82D0C890): a child filter runs together
//! with its tab's (spec 18.26, now traced). A filter that keeps no row is dropped (0x82D0D9C4: the node's
//! 9083B6A2F73C324C is false on every progression node) and a debug node is left out (IsDebug 755772463A459824,
//! 0x82D0C0E0: the "all" tab). The sorter (vt[3] 0x82647EA0 of the map's source 0x82305A90, comparator 0x82647B80) orders
//! a folder by its rows' category order, then the 'new' rows, then title, and puts the category's name above each run of
//! one category (0x82647FC4); a node whose EAFE7F250C154184 is true (the default) shows those headers only when its rows
//! hold more than one category (0x82647F50).

use std::collections::BTreeSet;

use super::data::{CareerData, Location, Row};
use super::rules::Rules;
use super::unlocks::{self, Store};
use crate::apt_text::literal;
use crate::challenge_map_runtime::{Place, Row as MapRow, Tab};

/// eChallengeTypes (TU3's Lua enum).
const TUTORIAL: u32 = 0;
const FILM: u32 = 7;
const STREET: u32 = 8;
const OWN_THE_SPOT: u32 = 9;
const VERT: u32 = 15;
const DEATH_RACE: u32 = 19;
const FOLLOW: u32 = 23;
const HALL_OF_MEAT: u32 = 31;
const ONE_UP: u32 = 32;
const ANYWHERE_PHOTO: u32 = 37;
const SPOT_PHOTO: u32 = 38;
const ANYWHERE_FILM: u32 = 39;
const OWN_THE_LOT: u32 = 52;

/// Minor (final review 11-07; replaces Task 29's ruling): the Locations tab in the career and its Free Play
/// (progression_locations, stage1_teleport 3.3; freeplay2 Q1) lists an fe_location off a skate park only when
/// IsLocationUnlocked (0x82839C38) holds: its Unlocked flag, all_locations_unlock (Unlock Everything) or a LOCATIONS
/// unlock of its name. The tab's rows are the teleport catalog's, one per place: a record is left out when no record at
/// its place (World and location) passes, so skate.School's row stands for schoolstart, as retail lists it. The Skate
/// Parks folder holds world records, which this filter does not touch.
#[must_use]
pub(crate) fn hidden_locations(d: &CareerData, store: &Store) -> BTreeSet<String> {
    let listed = |r: &Location| {
        !r.park
            && (r.unlocked
                || DLC_LOCATIONS.contains(&r.name.as_str())
                || store.available_retail(unlocks::LOCATIONS, unlocks::ALL_LOCATIONS)
                || store.available_retail(unlocks::LOCATIONS, &r.name))
    };
    let place_listed = |r: &Location| d.locations.iter().any(|o| o.world == r.world && o.location == r.location && listed(o));
    d.locations.iter().filter(|r| !r.park && !place_listed(r)).map(|r| r.name.clone()).collect()
}

/// The LOCATIONS a DLC pack's .unlock file grants when it mounts (unlocks.md A.6: Black Box's presell.unlock). INFERRED:
/// the port does not read the packs' .unlock files, and the row shows only with the pack's map installed (challenge_map
/// lists installed maps), so an installed map stands for its grant.
const DLC_LOCATIONS: [&str; 1] = ["dist_blackboxpark"];

/// The tabs' names (their filter records' Name).
pub(crate) const CHALLENGES: &str = "ID_MAP_FILTER_CHALLENGE_ACTIVE";
pub(crate) const COMPLETED: &str = "ID_MAP_FILTER_CHALLENGE_COMPLETED";

fn tagged(r: &Row, tag: &str) -> bool {
    r.tags.iter().any(|t| t == tag)
}

/// MapCategoryTags "Pro".
fn pro(r: &Row) -> bool {
    tagged(r, "Pro")
}

/// MapCategoryTags "GettingStarted".
fn starter(r: &Row) -> bool {
    tagged(r, "GettingStarted")
}

/// A challenge filter under the progression tabs, in node order (Hash_982BD1EAE2334504): its Name, its HelperText, its
/// Lua (transcribed below) and, per tab (Challenges, Completed), whether its node shows a single category's header
/// (EAFE7F250C154184 false).
struct Filter {
    name: &'static str,
    help: &'static str,
    keeps: fn(&Row) -> bool,
    headers: [bool; 2],
}

const FILTERS: [Filter; 16] = [
    // sp_team (order 100): Teams, or a promo (AnywhereFilm / AnywherePhoto) counts as a team challenge in single player.
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_TEAMS", help: "ID_MAP_HELPER_SP_TEAM", keeps: |r| r.teams || matches!(r.kind, ANYWHERE_FILM | ANYWHERE_PHOTO), headers: [false; 2] },
    // 1up (1200) ... vert (2600): the type, less the Pro (and Getting Started) rows where the Lua says so.
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_1UP", help: "ID_MAP_HELPER_CHALLENGE_1UP", keeps: |r| r.kind == ONE_UP && !pro(r), headers: [false; 2] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_DEATHRACE", help: "ID_MAP_HELPER_CHALLENGE_DEATHRACE", keeps: |r| r.kind == DEATH_RACE && !pro(r), headers: [false; 2] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_FILM", help: "ID_MAP_HELPER_CHALLENGE_FILM", keeps: |r| r.kind == FILM && !pro(r) && !starter(r), headers: [false; 2] },
    Filter {
        name: "ID_MAP_FILTER_CHALLENGETYPES_FOLLOWTHELEADER",
        help: "ID_MAP_HELPER_CHALLENGE_FTL",
        keeps: |r| r.kind == FOLLOW && !pro(r) && !starter(r),
        headers: [false; 2],
    },
    // gettingstarted (1600): EAFE7F25 false on the Challenges tab's node only.
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_GET_STARTED", help: "ID_MAP_HELPER_CHALLENGE_GETTINGSTARTED", keeps: starter, headers: [true, false] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_HALLOFMEAT", help: "ID_MAP_HELPER_CHALLENGE_HOM", keeps: |r| r.kind == HALL_OF_MEAT && !pro(r), headers: [false; 2] },
    // otl (1800): DebugOnly == false (always so here: the sources leave DebugOnly rows out).
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_OTL", help: "ID_MAP_HELPER_CHALLENGE_OTL", keeps: |r| r.kind == OWN_THE_LOT && !r.disabled, headers: [false; 2] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_OTS", help: "ID_MAP_HELPER_CHALLENGE_OTS", keeps: |r| r.kind == OWN_THE_SPOT, headers: [false; 2] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_PHOTO", help: "ID_MAP_HELPER_CHALLENGE_PHOTO", keeps: |r| r.kind == SPOT_PHOTO && !pro(r) && !starter(r), headers: [true; 2] },
    Filter { name: "ID_PATH_NAME_PROS", help: "ID_MAP_HELPER_CHALLENGE_PRO", keeps: pro, headers: [true; 2] },
    Filter {
        name: "ID_MAP_FILTER_CHALLENGETYPES_PROMOTIONAL",
        help: "ID_MAP_HELPER_CHALLENGE_PROMOTIONAL",
        keeps: |r| matches!(r.kind, ANYWHERE_FILM | ANYWHERE_PHOTO),
        headers: [true; 2],
    },
    // skateschool (2300): its body is commented out ("--[[ TESTING ... ]]--"), so it keeps nothing (stage1_teleport 3.4).
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_SKATESCHOOL", help: "ID_MAP_HELPER_CHALLENGE_SKATESCHOOL", keeps: |_| false, headers: [false; 2] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_STREET", help: "ID_MAP_HELPER_CHALLENGE_STREET", keeps: |r| r.kind == STREET && !pro(r), headers: [false; 2] },
    // training (2500): the lessons. Its HelperText is "ID_MAP_HELPER_CHALLENGE_TRAINING " (a trailing space); INFERRED:
    // shown as the id without it, the text stage1_teleport 3.4 quotes.
    Filter { name: "ID_PATH_NAME_TRAINING_CHALLENGES", help: "ID_MAP_HELPER_CHALLENGE_TRAINING", keeps: |r| r.kind == TUTORIAL && !pro(r), headers: [true; 2] },
    Filter { name: "ID_MAP_FILTER_CHALLENGETYPES_VERT", help: "ID_MAP_HELPER_CHALLENGE_ALL_VERT", keeps: |r| r.kind == VERT && !pro(r), headers: [false; 2] },
];

/// The team spacer (category progression_active_team_spacer / _completed_, order 1000): its CategoryName, shown below the
/// team folder when that folder is listed (its Lua: IsListingEmpty("progression_<tab>_team_based") == false).
const SPACERS: [&str; 2] = ["   ", ""];

/// The career's tabs before Locations: Challenges (its Lua, @0x17228, hides it in free skate only) and Completed once a
/// row is owned or killed (@0x1737C: ChallengeStatus.GetNumCompletedChallenges, 0x827D0F28, the Owned and Killed counts).
#[must_use]
pub(crate) fn tabs(d: &CareerData, rules: &Rules, hidden: &dyn Fn(&str) -> bool) -> Vec<Tab> {
    // I7 (review 11-07): a row this build lacks is on no tab (stage.rs Built::hides).
    let (mut active, mut completed) = super::screens::challenge_list(d, rules);
    active.retain(|(row, _)| !hidden(row));
    completed.retain(|(row, _)| !hidden(row));
    let mut tabs = vec![tab(d, CHALLENGES, &active, 0)];
    if !rules.owned.is_empty() || !rules.killed.is_empty() {
        tabs.push(tab(d, COMPLETED, &completed, 1));
    }
    tabs
}

/// One tab: `list` its rows with their icons (screens::challenge_list: 'new' first, then by title).
fn tab(d: &CareerData, name: &str, list: &[(String, &'static str)], which: usize) -> Tab {
    // The sources: rows the export has, DebugOnly ones left out (0x82645D8C).
    let rows: Vec<(&str, &Row, &'static str)> =
        list.iter().filter_map(|(key, icon)| Some((key.as_str(), d.row(key).filter(|r| !r.disabled)?, *icon))).collect();
    let mut places = Vec::new();
    for (i, f) in FILTERS.iter().enumerate() {
        let kept: Vec<(&str, &Row, &'static str)> = rows.iter().copied().filter(|(_, r, _)| (f.keeps)(r)).collect();
        if kept.is_empty() {
            continue;
        }
        places.push(folder(d, f, kept, f.headers[which]));
        if i == 0 {
            places.push(Place { name: literal(SPACERS[which]), help: String::new(), map: None, pin: None, rows: Vec::new(), header: true });
        }
    }
    Tab { name: name.into(), places }
}

/// A filter's folder: its rows by category order (a stable sort over the 'new'-then-title list), with the category headers.
fn folder(d: &CareerData, f: &Filter, mut kept: Vec<(&str, &Row, &'static str)>, always: bool) -> Place {
    let category = |r: &Row| r.map_category.as_ref().map(|c| (c.order, c.name.clone()));
    kept.sort_by_key(|(_, r, _)| r.map_category.as_ref().map_or(0, |c| c.order));
    let mut seen: Vec<Option<(i32, String)>> = kept.iter().map(|(_, r, _)| category(r)).collect();
    seen.dedup();
    let headers = always || seen.len() > 1;
    let mut rows = Vec::new();
    let mut last = None;
    for (key, r, icon) in kept {
        let here = category(r);
        if headers && last.as_ref() != Some(&here) {
            rows.push(MapRow { name: here.as_ref().map_or_else(String::new, |c| c.1.clone()), header: true, ..MapRow::default() });
        }
        last = Some(here);
        rows.push(MapRow {
            name: literal(d.text(&r.title)),
            info: Some((String::new(), literal(d.text(&r.description)))),
            challenge: Some(key.to_owned()),
            icon: Some(icon),
            ..MapRow::default()
        });
    }
    Place { name: f.name.into(), help: f.help.into(), map: None, pin: None, rows, header: false }
}

/// What a Challenge Map choice on a row does (DoAction 0x82648C28; stage1_teleport 3.5).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pick {
    pub row: String,
    /// The world map to load first (asset-relative), when it is not the one loaded.
    pub map: Option<String>,
    /// Where the player goes; None: he stays where he is.
    pub at: Option<[[f32; 4]; 4]>,
    /// The row starts there (the load handler's StartChallenge, 0x82709068 -> 0x82BD0490).
    pub start: bool,
    /// The row's auto sign-up is set (SetAutoSignUp 0x82D52E58).
    pub auto_signup: bool,
}

/// Sign up (`option` 0, 0x82649710): an Anywhere row (0x25 / 0x27) starts at once where the player is; an Own The Lot row
/// (0x34) sends him to its sign-up spot and sets its auto sign-up (0x82649958(act, 0, 1)); every other row, a lesson
/// among them, loads its World at its Location and starts there with no poster (0x82649958(act, 1, 0)). Teleport
/// (`option` 1, 0x82649600 -> 0x82649958(act, type == 9, 0)): to the row's sign-up spot, nothing starting; an Own The Spot
/// row to its Location, started. The sign-up spot is the Location (INFERRED: 0x82D53ED8 takes field 55B212BCEE52C04B
/// first when 0x82D53E50 holds; the export does not carry it). None: the row or its locator is not in the export.
/// `Not retail (story mode stage 1)`: retail's own-or-kill question on a completed killable row's Sign up (popup 304) is
/// not asked (no stage 1 row is killable); a move within the loaded world is done in place (retail forces a load, 0x82864C40).
#[must_use]
pub(crate) fn pick(d: &CareerData, row: &str, option: usize, current_map: &str) -> Option<Pick> {
    let r = d.row(row)?;
    let (start, auto_signup) = match (option, r.kind) {
        (0, ANYWHERE_PHOTO | ANYWHERE_FILM) => {
            return Some(Pick { row: row.to_owned(), map: None, at: None, start: true, auto_signup: false });
        }
        (0, OWN_THE_LOT) => (false, true),
        (0, _) => (true, false),
        (_, kind) => (kind == OWN_THE_SPOT, false),
    };
    let at = d.locators.get(&r.location)?.spawn(0);
    let file = |p: &str| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let map = d.worlds.get(&r.world).cloned().flatten().filter(|m| file(m) != file(current_map));
    Some(Pick { row: row.to_owned(), map, at: Some(at), start, auto_signup })
}

#[cfg(test)]
mod tests {
    use super::super::data::{Locator, MapCategory};
    use super::*;

    fn row(kind: u32, title: &str, tags: &[&str], category: Option<(&str, i32)>) -> Row {
        Row {
            kind,
            title: title.into(),
            description: format!("{title}_DESC"),
            world: "dist_skateschool".into(),
            location: format!("{title}_loc"),
            tags: tags.iter().map(|t| (*t).to_owned()).collect(),
            map_category: category.map(|(name, order)| MapCategory { name: name.into(), order }),
            ..Row::default()
        }
    }

    const SCHOOL: Option<(&str, i32)> = Some(("ID_PATH_NAME_SKATESCHOOL", 25000));

    /// The five lessons, a Getting Started FTL row, a Pro-tagged tutorial, a DebugOnly lesson and a teleport.
    fn data() -> CareerData {
        let mut d = CareerData::default();
        for (key, title) in [
            ("tut_sksc_01", "ID_RIDING"),
            ("tut_sksc_02", "ID_OLLIE"),
            ("tut_sksc_06", "ID_FLIPPING"),
            ("tut_sksc_03", "ID_GRINDING"),
            ("tut_sksc_04", "ID_SESSIONING"),
        ] {
            d.rows.insert(key.into(), row(TUTORIAL, title, &[], SCHOOL));
        }
        d.rows.insert("ftl_univ_02".into(), row(FOLLOW, "ID_PCU", &["GettingStarted"], Some(("ID_PATH_NAME_FTL", 16500))));
        d.rows.insert("film_univ_05".into(), row(FILM, "ID_FILMED", &["GettingStarted"], Some(("ID_PATH_NAME_FILM", 16000))));
        d.rows.insert("tut_pro".into(), row(TUTORIAL, "ID_PRO_TUT", &["Pro"], SCHOOL));
        d.rows.insert("tut_debug".into(), Row { disabled: true, ..row(TUTORIAL, "ID_DEBUG", &[], SCHOOL) });
        d.rows.insert("tele_sksc_01".into(), row(45, "ID_TOP", &[], Some(("ID_WORLD_PORT_CARVERTON", 10000))));
        for (id, text) in [
            ("ID_RIDING", "Riding On 4 Wheels"),
            ("ID_OLLIE", "Ollie Timing"),
            ("ID_FLIPPING", "Flipping Wood"),
            ("ID_GRINDING", "Grinding"),
            ("ID_SESSIONING", "Sessioning"),
            ("ID_PCU", "PCU Tour"),
            ("ID_FILMED", "Film It"),
        ] {
            d.strings.insert(id.into(), text.into());
        }
        d
    }

    /// I7 (review 11-07): a row this build lacks (film_univ_09 "Movin' On Up", in the progression park) is on no tab.
    #[test]
    fn rows_this_build_lacks_stay_off_the_map() {
        let mut d = data();
        let movin = row(FILM, "ID_MOVIN", &["GettingStarted"], Some(("ID_PATH_NAME_FILM", 16000)));
        d.rows.insert("film_univ_09".into(), Row { world: "dist_startpark_progression".into(), ..movin });
        let rules = Rules { active: vec!["film_univ_09".into(), "film_univ_05".into()], new: vec!["film_univ_09".into()], ..Rules::default() };
        let built = super::super::stage::Built::stage_1();
        let listed: Vec<String> = tabs(&d, &rules, &|r| built.hides(&d, r))
            .iter()
            .flat_map(|t| t.places.iter())
            .flat_map(|p| p.rows.iter())
            .filter_map(|r| r.challenge.clone())
            .collect();
        assert!(listed.contains(&"film_univ_05".to_owned()), "{listed:?}");
        assert!(!listed.contains(&"film_univ_09".to_owned()), "{listed:?}");
    }

    /// (folder name, its rows as (name or #header, icon)).
    fn shown(tab: &Tab) -> Vec<(String, Vec<(String, &'static str)>)> {
        let text = |s: &str| s.strip_prefix("#\u{1}").unwrap_or(s).to_owned();
        tab.places
            .iter()
            .map(|p| {
                let rows = p.rows.iter().map(|r| if r.header { (format!("#{}", r.name), "") } else { (text(&r.name), r.icon.unwrap_or("none")) });
                (text(&p.name), rows.collect())
            })
            .collect()
    }

    /// stage1_teleport 3.4: the lessons list under Training (ChallengeType Tutorial, no "Pro" tag), with their
    /// category's header always (training's EAFE7F25 is false); the Pro-tagged tutorial goes to Pros, the DebugOnly one
    /// nowhere, the teleport nowhere; Getting Started holds the University rows under their categories in category order;
    /// the 'new' row first within its category. Completed shows only once a row is owned, its lessons 'owned'.
    #[test]
    fn lessons_list_under_training() {
        let d = data();
        let mut rules = Rules::default();
        rules.active = ["tut_sksc_01", "tut_sksc_02", "tut_sksc_06", "tut_sksc_03", "tut_sksc_04", "ftl_univ_02", "film_univ_05", "tut_pro", "tut_debug", "tele_sksc_01"]
            .map(String::from)
            .into();
        rules.new = vec!["tut_sksc_04".into()];
        let tabs = tabs(&d, &rules, &|_| false);
        assert_eq!(tabs.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [CHALLENGES], "nothing completed: no Completed tab");
        let none = "none";
        assert_eq!(
            shown(&tabs[0]),
            [
                (
                    "ID_MAP_FILTER_CHALLENGETYPES_GET_STARTED".to_owned(),
                    vec![("#ID_PATH_NAME_FILM".into(), ""), ("Film It".into(), none), ("#ID_PATH_NAME_FTL".into(), ""), ("PCU Tour".into(), none)]
                ),
                ("ID_PATH_NAME_PROS".to_owned(), vec![("#ID_PATH_NAME_SKATESCHOOL".into(), ""), ("ID_PRO_TUT".into(), none)]),
                (
                    "ID_PATH_NAME_TRAINING_CHALLENGES".to_owned(),
                    vec![
                        ("#ID_PATH_NAME_SKATESCHOOL".into(), ""),
                        ("Sessioning".into(), "new"),
                        ("Flipping Wood".into(), none),
                        ("Grinding".into(), none),
                        ("Ollie Timing".into(), none),
                        ("Riding On 4 Wheels".into(), none),
                    ]
                ),
            ]
        );
        let training = &tabs[0].places[2];
        assert_eq!(training.help, "ID_MAP_HELPER_CHALLENGE_TRAINING");
        assert_eq!(training.rows[1].challenge.as_deref(), Some("tut_sksc_04"));
        assert_eq!(training.rows[1].info.as_ref().map(|i| i.1.as_str()), Some("#\u{1}ID_SESSIONING_DESC"), "the description panel");

        rules.active.retain(|r| r != "tut_sksc_01");
        rules.owned.push("tut_sksc_01".into());
        let tabs = super::tabs(&d, &rules, &|_| false);
        assert_eq!(tabs.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [CHALLENGES, COMPLETED]);
        assert_eq!(
            shown(&tabs[1]),
            [("ID_PATH_NAME_TRAINING_CHALLENGES".to_owned(), vec![("#ID_PATH_NAME_SKATESCHOOL".into(), ""), ("Riding On 4 Wheels".into(), "owned")])]
        );
    }

    /// 0x82647EA0: a folder whose node keeps EAFE7F25 true (Follow The Leader) shows no header for a single category, two
    /// categories get theirs; the team folder brings the spacer below it.
    #[test]
    fn a_single_category_has_no_header_unless_the_node_says_so() {
        let mut d = CareerData::default();
        d.rows.insert("ftl_a".into(), row(FOLLOW, "ID_A", &[], Some(("ID_PATH_NAME_FTL", 16500))));
        d.rows.insert("ftl_b".into(), row(FOLLOW, "ID_B", &[], Some(("ID_PATH_NAME_FTL", 16500))));
        d.rows.insert("team".into(), Row { teams: true, ..row(23000, "ID_T", &[], None) });
        let mut rules = Rules { active: vec!["ftl_a".into(), "ftl_b".into()], ..Rules::default() };
        let tabs = tabs(&d, &rules, &|_| false);
        assert!(tabs[0].places[0].rows.iter().all(|r| !r.header));
        d.rows.insert("ftl_c".into(), row(FOLLOW, "ID_C", &[], Some(("ID_PATH_NAME_DLC", 20000))));
        rules.active.extend(["ftl_c".into(), "team".into()]);
        let tabs = super::tabs(&d, &rules, &|_| false);
        let names: Vec<(&str, bool)> = tabs[0].places.iter().map(|p| (p.name.as_str(), p.header)).collect();
        assert_eq!(names, [("ID_MAP_FILTER_CHALLENGETYPES_TEAMS", false), ("#\u{1}   ", true), ("ID_MAP_FILTER_CHALLENGETYPES_FOLLOWTHELEADER", false)]);
        let ftl: Vec<(bool, &str)> = tabs[0].places[2].rows.iter().map(|r| (r.header, r.name.as_str())).collect();
        assert_eq!(ftl, [(true, "ID_PATH_NAME_FTL"), (false, "#\u{1}ID_A"), (false, "#\u{1}ID_B"), (true, "ID_PATH_NAME_DLC"), (false, "#\u{1}ID_C")]);
    }

    fn located() -> CareerData {
        let mut d = data();
        let mut m = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
        for (i, key) in ["tut_sksc_01", "ots", "otl", "photo_anyw"].into_iter().enumerate() {
            m[3][0] = i as f32;
            let r = d.rows.get(key).cloned().unwrap_or_else(|| row(TUTORIAL, key, &[], None));
            d.locators.insert(r.location.clone(), Locator { map: String::new(), matrix: m, slots: Vec::new() });
        }
        d.rows.insert("ots".into(), row(OWN_THE_SPOT, "ots", &[], None));
        d.rows.insert("otl".into(), row(OWN_THE_LOT, "otl", &[], None));
        d.rows.insert("photo_anyw".into(), Row { world: String::new(), ..row(ANYWHERE_PHOTO, "photo_anyw", &[], None) });
        d.worlds.insert("dist_skateschool".into(), Some("maps/SkateSchool.skate".into()));
        d
    }

    /// stage1_teleport 3.5: Teleport on a lesson only moves the player to its sign-up spot (loading the school first
    /// when another world is up); Sign up loads it and starts the lesson there, no poster; in the school no load.
    #[test]
    fn teleport_on_a_lesson_only_moves_the_player() {
        let d = located();
        let p = pick(&d, "tut_sksc_01", 1, "C:/assets/maps/University.skate").unwrap();
        assert_eq!((p.map.as_deref(), p.at.map(|m| m[3][0]), p.start, p.auto_signup), (Some("maps/SkateSchool.skate"), Some(0.), false, false));
        let p = pick(&d, "tut_sksc_01", 0, "C:/assets/maps/University.skate").unwrap();
        assert_eq!((p.map.as_deref(), p.start), (Some("maps/SkateSchool.skate"), true));
        let p = pick(&d, "tut_sksc_01", 0, "C:/assets/maps/SkateSchool.skate").unwrap();
        assert_eq!((p.map, p.at.map(|m| m[3][0]), p.start), (None, Some(0.), true));
    }

    /// 0x82649710 / 0x82649600: an Own The Spot row's Teleport starts it at its Location; an Own The Lot row's Sign up goes
    /// to its spot and sets its auto sign-up; an Anywhere row's Sign up starts where the player is.
    #[test]
    fn the_map_options_follow_the_row_type() {
        let d = located();
        let here = "C:/assets/maps/SkateSchool.skate";
        let ots = pick(&d, "ots", 1, here).unwrap();
        assert_eq!((ots.at.map(|m| m[3][0]), ots.start, ots.auto_signup), (Some(1.), true, false));
        let otl = pick(&d, "otl", 0, here).unwrap();
        assert_eq!((otl.at.map(|m| m[3][0]), otl.start, otl.auto_signup), (Some(2.), false, true));
        let anywhere = pick(&d, "photo_anyw", 0, here).unwrap();
        assert_eq!((anywhere.map, anywhere.at, anywhere.start), (None, None, true));
        assert!(pick(&d, "nope", 0, here).is_none());
    }

    /// User preview 11-08 P3: a Challenge Map move lands at the row locator's spawn slot 0 (its first child), as every
    /// career teleport does, not on the locator (the marker).
    #[test]
    fn a_map_move_lands_on_the_locators_first_slot() {
        let mut d = located();
        let child = vec![vec![-1., 0., 0., 0.], vec![0., 1., 0., 0.], vec![0., 0., -1., 0.], vec![9., 0., 4., 1.]];
        d.locators.get_mut("ots_loc").unwrap().slots = vec![child];
        let ots = pick(&d, "ots", 1, "C:/assets/maps/SkateSchool.skate").unwrap();
        assert_eq!(ots.at.map(|m| (m[2], m[3])), Some(([0., 0., -1., 0.], [9., 0., 4., 1.])));
    }

    /// The export (SKATE3_CAREER_DIR, with the rows' map fields): a new career's first tab files tut_sksc_01 under
    /// Training's "Basic skate.School" and ftl_univ_02 under Getting Started's "Follow The Leader", both 'new'.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_stage_one_rows_file_as_retail() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let d = super::super::data::load(&root).unwrap();
        let rules = Rules {
            active: ["tut_sksc_01", "tele_sksc_01", "tele_sksc_02", "tele_sksc_03", "tele_sksc_04", "tele_school_to_world", "ftl_univ_02"]
                .map(String::from)
                .into(),
            new: vec!["tut_sksc_01".into(), "ftl_univ_02".into()],
            ..Rules::default()
        };
        let tabs = tabs(&d, &rules, &|_| false);
        let pcu = format!("#\u{1}{}", d.text("ID_CHALLENGE_FTL_UNIV_02_TITLE"));
        let riding = format!("#\u{1}{}", d.text("ID_CHALLENGE_TUT_SKSC_01_101_TITLE"));
        assert_eq!(tabs.len(), 1);
        let got: Vec<(&str, Vec<(&str, Option<&str>)>)> =
            tabs[0].places.iter().map(|p| (p.name.as_str(), p.rows.iter().map(|r| (r.name.as_str(), r.icon)).collect())).collect();
        assert_eq!(
            got,
            [
                ("ID_MAP_FILTER_CHALLENGETYPES_GET_STARTED", vec![("ID_PATH_NAME_FTL", None), (pcu.as_str(), Some("new"))]),
                ("ID_PATH_NAME_TRAINING_CHALLENGES", vec![("ID_PATH_NAME_SKATESCHOOL", None), (riding.as_str(), Some("new"))]),
            ]
        );
    }

    fn location(name: &str, world: &str, location: &str, unlocked: bool, park: bool) -> super::super::data::Location {
        super::super::data::Location { name: name.into(), world: world.into(), location: location.into(), unlocked, park }
    }

    /// Minor (final review 11-07; stage1_teleport 3.3, unlocks.md A.5): the career's Locations tab lists an fe_location
    /// off a skate park whose Unlocked flag, all_locations_unlock or LOCATIONS unlock of its name holds; skate.School's
    /// row stands for schoolstart; milestone_3's maloof_street brings Maloof's street course in; Black Box's pack grants
    /// its park (unlocks.md A.6).
    #[test]
    fn the_locations_tab_lists_the_unlocked_places_off_the_parks() {
        let mut d = CareerData::default();
        d.locations = vec![
            location("dist_skateschool", "dist_skateschool", "school", false, false),
            location("schoolstart", "dist_skateschool", "school", true, false),
            location("gamestart", "dist_university", "ftl_univ_02_challengelocator_01", false, false),
            location("dist_university_clocktower", "dist_university", "Z_UN_ClockTower", true, false),
            location("dist_maloof_street", "dist_maloofmoneycup", "A_Maloof_Street", false, false),
            location("dist_maloof_vert", "dist_maloofmoneycup", "A_Maloof_Ramp", false, false),
            location("dist_blackboxpark", "dist_blackboxpark", "A_BlackBoxPark", false, false),
            location("startpark_progression", "dist_startpark_progression", "Z_SP_SkateParkStart2", false, true),
        ];
        let reward = super::super::data::Reward {
            category: 0,
            item: "dist_maloof_street".into(),
            title: String::new(),
            description: String::new(),
            icon: String::new(),
            raw: Vec::new(),
        };
        d.rewards.insert("maloof_street".into(), reward);
        let set = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<BTreeSet<_>>();
        let mut store = Store::reset(false);
        assert_eq!(hidden_locations(&d, &store), set(&["dist_maloof_street", "dist_maloof_vert", "gamestart"]), "a new career");
        store.grant_reward(&d, "maloof_street");
        assert_eq!(hidden_locations(&d, &store), set(&["dist_maloof_vert", "gamestart"]), "after milestone_3");
        assert_eq!(hidden_locations(&d, &Store::reset(true)), set(&[]), "Unlock Everything");
    }

    /// The same over the export (SKATE3_CAREER_DIR): a new career's tab leaves out Maloof's two courses and gamestart,
    /// not skate.School, a district lot or a park; Unlock Everything leaves out nothing.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_exports_locations_tab_for_a_new_career() {
        let dir = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let d = super::super::data::load(&dir).unwrap();
        let hidden = hidden_locations(&d, &Store::reset(false));
        for name in ["dist_maloof_street", "dist_maloof_vert", "gamestart"] {
            assert!(hidden.contains(name), "{name}: {hidden:?}");
        }
        for name in ["dist_skateschool", "schoolstart", "dist_university_clocktower", "dist_downtown_mall", "dist_industrial_quarry", "dist_blackboxpark", "startpark_progression"] {
            assert!(!hidden.contains(name), "{name}: {hidden:?}");
        }
        assert!(hidden_locations(&d, &Store::reset(true)).is_empty());
    }
}
