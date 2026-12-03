//! VisualIndicators in the career (B3c; spec 18.17, stage1_traces 3). Two kinds of item show for a running row, from
//! its export entries (`career.json` `indicators`):
//! - the row's own (no objective): the Lua's AddIndicator / RemoveIndicator of `self.VisualIndicators[i]` into its
//!   VisualIndicators group (tutorials.lua challenge_running L52-55, complete L123-127), which DeleteGroup and
//!   ClearAllIndicators (0x82d50880 -> 0x82d4f5a0) empty;
//! - each objective's, while it is in status 2 Enabled or 4 Active (SetStatus 0x82c73fc8 -> 0x82d4f720, other statuses
//!   0x82d4f7e8). They go into the objective's own group (+0xf84), made at its init for the local player's objective
//!   (0x82c737c4; field 16F350C53880EAA9 is 0 on every stage-1 objective, the `default` record's), not the Lua's.
//!
//! The lessons, Follow the Leader and the film rows write what shows to [`Drawn`]; glue::draw_markers puts it on
//! skate2_arrows with the sign-up markers. Not tested in play.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use bevy::prelude::*;

use super::data::{CareerData, Indicator, Locator};
use crate::skate2_arrows::{Profile, Ribbon, bspline};
use crate::skate3_indicators::{Indicators, Shown, shown};

/// The career's looks (tools/skate3_career.py look_file): "career:<type>:<style>" for each item's type and style.
pub(super) const LOOKS: &str = "private/skate3-career/indicator/indicators.json";
/// The kind-1 ribbons' textures: the spline indicator's defaults when its glow (+0x1C) and darken (+0x20) textures are
/// unset, visual_indicator_orange and visual_indicator_background (0x827AD4A8, 0x827AFB1C; skate2_arrows Outline::ribbon).
/// INFERRED: nothing sets them for a challenge's kind-1 item (its type and style keys are 0, spec 18.17).
const GLOW: &str = "private/skate3-career/indicator/visual_indicator_orange.png";
const DARKEN: &str = "private/skate3-career/indicator/visual_indicator_background.png";

/// What the running row's VisualIndicators draw this frame: kind 0 by look and matrix, kind 1 as ribbons.
#[derive(Resource, Default, Debug, PartialEq)]
pub(super) struct Drawn {
    pub markers: Vec<(String, [[f32; 4]; 4])>,
    pub ribbons: Vec<Ribbon>,
}

/// A running row's VisualIndicators.
#[derive(Default)]
pub(super) struct RowIndicators {
    /// The objectives' items (skate3_indicators' model; its group stands for the objectives' own groups).
    model: Indicators,
    /// The row's export items, and its own ones (no objective) in order: `self.VisualIndicators`.
    items: Vec<Indicator>,
    own: Vec<Indicator>,
    /// The Lua's VisualIndicators group exists, and the own items added to it (1-based, as the Lua indexes them).
    group: bool,
    added: BTreeSet<usize>,
    /// The objectives whose items the model holds.
    known: BTreeSet<String>,
}

impl RowIndicators {
    pub(super) fn new(d: &CareerData, row: &str) -> Self {
        let items: Vec<Indicator> = d.indicators.get(row).cloned().unwrap_or_default();
        let own = items.iter().filter(|i| i.objective.is_empty()).cloned().collect();
        RowIndicators { items, own, ..Default::default() }
    }

    /// VisualIndicators.CreateGroup.
    pub(super) fn create_group(&mut self) {
        self.group = true;
    }

    /// VisualIndicators.DeleteGroup: the own items go with it.
    pub(super) fn delete_group(&mut self) {
        self.group = false;
        self.added.clear();
    }

    /// VisualIndicators.AddIndicator / RemoveIndicator of `self.VisualIndicators[index]` (1-based) in the group.
    pub(super) fn own(&mut self, index: usize, add: bool) {
        if add && self.group {
            self.added.insert(index);
        } else {
            self.added.remove(&index);
        }
    }

    /// The objectives as they are this frame (key, status): each shows its items in status 2 or 4; none once their
    /// group is deleted (no statuses).
    pub(super) fn objectives(&mut self, row: &str, statuses: &[(String, u8)]) {
        if statuses.is_empty() {
            (self.model, self.known) = (Indicators::default(), BTreeSet::new());
            return;
        }
        self.model.create_group(row);
        for (key, status) in statuses {
            if self.known.insert(key.clone()) {
                self.model.add(key, &self.items);
            }
            self.model.show(key, *status);
        }
    }

    /// What shows: the own items added, then the objectives'.
    pub(super) fn drawn(&self, locators: &BTreeMap<String, Locator>) -> Drawn {
        let own = self.added.iter().filter_map(|&i| self.own.get(i.checked_sub(1)?)).filter_map(|item| shown(item, locators));
        let mut out = Drawn::default();
        for s in own.chain(self.model.visible(locators).into_iter().map(|(_, s)| s)) {
            match s {
                // At the locator's own matrix: the look carries the type's Offset (1108d P8, 0x827ABA68).
                Shown::Locator { shape, style, at } => out.markers.push((format!("career:{shape}:{style}"), at.to_matrix().to_cols_array_2d())),
                Shown::Ribbon { points, closed } => {
                    out.ribbons.push(Ribbon { glow: GLOW.into(), darken: DARKEN.into(), points: points.to_vec(), closed, profile: Profile::DEFAULT });
                }
            }
        }
        out
    }
}

/// The follow line's source: the leader's `skateboard_root` (skater manager +0x628 -> +8, set at 0x82788094 from the
/// name at 0x821B7C7C; the render thread reads it at 0x827AEDD0).
pub(super) const TRAIL_BONE: &str = "SKATEBOARD_ROOT";
/// A sample every 0.05 s of frame time (manager +0x351C against 0x82165A00), one a frame at most.
const TRAIL_EVERY: f32 = 0.05;
/// The bone's point stands 0.25 m higher (0x820C6D98, onto Y at 0x827AEE8C).
const TRAIL_RISE: f32 = 0.25;
/// 0x827B24F8: a point is added only when its distance squared to the newest less 0.0625 (0x822F8B44) is over 0 ...
const TRAIL_STEP2: f32 = 0.0625;
/// ... and when that is over 5 (0x821F1790), a jump, the whole line goes (0x827B2B40).
const TRAIL_JUMP: f32 = 5.;
/// At most 71 points (0x47): the oldest goes.
const TRAIL_POINTS: usize = 71;
/// 10 points a segment (+0x60, 4FFE9C7FA608319C = 10, at most 10: 0x827B2BE4).
const TRAIL_STEPS: usize = 10;
/// Each frame every point moves by u x 0.03 - 0.015 on each axis, u in [0, 1) (+0x30 / +0x34 0.03 each, their mean;
/// 0x827B298C..0x827B2AA0 through 0x827AD060).
const TRAIL_WIGGLE: f32 = 0.03;
/// The follow line's profile: `trail_skatewith` (Leader.AddFollowIndicator passes 0: 0x82C6CC84, so 0x827AEED0 takes
/// 0x821AEB78), whose values are its parent `trail`'s (A391A729F73746B9): width parts 0.3 and 0.15, glow 1, darken 0.5,
/// graph g4..g7 3.5831, 14.4951, 100, 100.
pub(super) const TRAIL: Profile = Profile { half: 0.112_500_004, intensity: [1., 0.5], clip: [3.583_062, 10.912_047, 100., 0.] };
/// The style "default" its pool is made with (0x827ADA30 -> 0x827ACFE8 / 0x827ACF38; vault F0DB8767D611AF94 default).
const TRAIL_GLOW: &str = "private/skate3-career/indicator/visual_indicator_blue.png";
const TRAIL_DARKEN: &str = "private/skate3-career/indicator/visual_indicator_bg_blue.png";

/// 1108d P5: Leader.AddFollowIndicator's follow line, one of the render thread's four DynamicIndicators (0x827AEC80):
/// the leader's board sampled into a line of points, drawn as a spline indicator in [`TRAIL`].
#[derive(Default)]
pub(super) struct FollowTrail {
    /// Newest first (0x827B24F8 puts each new point at the front).
    points: VecDeque<Vec3>,
    /// The time toward the next sample.
    clock: f32,
    /// 0x827AD060's generator: x * 69069 + 41.
    seed: u32,
}

impl FollowTrail {
    /// A frame of `dt` with the follow indicator `on` and the leader's bone at `bone` (None: not posed yet, no sample).
    /// Off, the line and its clock go (0x827B2B40; +0x351C back to 0).
    pub(super) fn frame(&mut self, dt: f32, on: bool, bone: Option<Vec3>) {
        if !on {
            (self.points, self.clock) = (VecDeque::new(), 0.);
            return;
        }
        self.clock += dt;
        if self.clock > TRAIL_EVERY {
            self.clock -= TRAIL_EVERY;
            if let Some(bone) = bone {
                self.add(bone + Vec3::Y * TRAIL_RISE);
            }
        }
    }

    /// 0x827B24F8.
    fn add(&mut self, p: Vec3) {
        let past = self.points.front().map(|&newest| newest.distance_squared(p) - TRAIL_STEP2);
        if past.is_some_and(|d| d <= 0.) {
            return;
        }
        self.points.push_front(p);
        self.points.truncate(TRAIL_POINTS);
        if past.is_some_and(|d| d > TRAIL_JUMP) {
            self.points.clear();
        }
    }

    /// This frame's line: every point moved by the profile's wiggle, then the B-spline of them; none under four points
    /// (n - 3 segments: 0x827B2C0C).
    pub(super) fn ribbon(&mut self) -> Option<Ribbon> {
        if self.points.len() < 4 {
            return None;
        }
        let points: Vec<Vec3> = self.points.iter().copied().collect();
        let cp: Vec<[f32; 3]> = points.into_iter().map(|p| (p + self.wiggle()).to_array()).collect();
        Some(Ribbon { glow: TRAIL_GLOW.into(), darken: TRAIL_DARKEN.into(), points: bspline(&cp, TRAIL_STEPS), closed: false, profile: TRAIL })
    }

    /// 0x827AD060 on each axis: x = x * 69069 + 41, its low 23 bits as a float in [0, 1); times the wiggle, less half.
    fn wiggle(&mut self) -> Vec3 {
        let mut next = || {
            self.seed = self.seed.wrapping_mul(69_069).wrapping_add(41);
            f32::from_bits(self.seed & 0x7F_FFFF | 0x3F80_0000) - 1.
        };
        let u = Vec3::new(next(), next(), next());
        u * TRAIL_WIGGLE - Vec3::splat(TRAIL_WIGGLE / 2.)
    }
}

/// A run's frame on [`Drawn`]: its row's indicators while it plays (`now`), cleared once when it stops; `mine` keeps
/// whether this run wrote them, so a run that is not playing leaves another's alone.
pub(super) fn publish(drawn: Option<&mut Drawn>, mine: &mut bool, now: Option<Drawn>) {
    let Some(drawn) = drawn else { return };
    match now {
        Some(now) => {
            *mine = true;
            if *drawn != now {
                *drawn = now;
            }
        }
        None if std::mem::take(mine) => *drawn = Drawn::default(),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skate3_objectives::{ACTIVE, COMPLETE, DISABLED, ENABLED};

    fn item(objective: &str, kind: u32, locator: Option<&str>, shape: &str, spline: Vec<[f32; 3]>) -> Indicator {
        Indicator {
            objective: objective.into(),
            kind,
            locator: locator.map(Into::into),
            shape: shape.into(),
            style: "default".into(),
            flags: if spline.is_empty() { Vec::new() } else { vec![2] },
            spline,
        }
    }
    fn place(x: f32, y: f32, z: f32) -> Locator {
        Locator { map: String::new(), matrix: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [x, y, z, 1.]], slots: Vec::new() }
    }
    fn data() -> CareerData {
        let mut d = CareerData::default();
        d.indicators.insert(
            "tut_x".into(),
            vec![
                item("", 0, Some("vi_1"), "left_chevron", vec![]),
                item("", 0, Some("vi_2"), "left_chevron", vec![]),
                item("tut_x_0", 0, Some("vi_3"), "arrow", vec![]),
                item("tut_x_1", 1, None, "", vec![[0., 0., 0.], [1., 0., 0.], [1., 0., 1.]]),
            ],
        );
        for (name, x) in [("vi_1", 1.), ("vi_2", 2.), ("vi_3", 3.)] {
            d.locators.insert(name.into(), place(x, 10., 0.));
        }
        d
    }
    fn looks(drawn: &Drawn) -> Vec<(&str, f32)> {
        drawn.markers.iter().map(|(look, m)| (look.as_str(), m[3][0])).collect()
    }

    /// tutorials.lua challenge_running L52-55 / complete L123-127: the row's own items show from AddIndicator to
    /// RemoveIndicator, only in its VisualIndicators group, in the career's looks.
    #[test]
    fn a_rows_own_items_show_while_added_to_its_group() {
        let d = data();
        let mut ind = RowIndicators::new(&d, "tut_x");
        ind.own(1, true);
        assert!(ind.drawn(&d.locators).markers.is_empty(), "no group yet");
        ind.create_group();
        ind.own(1, true);
        ind.own(2, true);
        assert_eq!(looks(&ind.drawn(&d.locators)), [("career:left_chevron:default", 1.), ("career:left_chevron:default", 2.)]);
        ind.own(1, false);
        assert_eq!(looks(&ind.drawn(&d.locators)), [("career:left_chevron:default", 2.)]);
        ind.delete_group();
        assert!(ind.drawn(&d.locators).markers.is_empty(), "DeleteGroup");
    }

    /// SetStatus 0x82c73fc8 -> 0x82d4f720 / 0x82d4f7e8: an objective's items show in status 2 Enabled or 4 Active, at
    /// their locator's own matrix (1108d P8: the type's Offset is the look's, turned by that matrix in skate2_arrows).
    #[test]
    fn an_objectives_items_follow_its_status() {
        let d = data();
        let mut ind = RowIndicators::new(&d, "tut_x");
        let status = |s: u8| vec![("tut_x_0".to_owned(), s), ("tut_x_1".to_owned(), DISABLED)];
        ind.objectives("tut_x", &status(DISABLED));
        assert!(ind.drawn(&d.locators).markers.is_empty());
        for s in [ENABLED, ACTIVE] {
            ind.objectives("tut_x", &status(s));
            let drawn = ind.drawn(&d.locators);
            assert_eq!(looks(&drawn), [("career:arrow:default", 3.)], "status {s}");
            assert_eq!(drawn.markers[0].1[3][1], 10., "vi_3's own matrix");
        }
        ind.objectives("tut_x", &status(COMPLETE));
        assert!(ind.drawn(&d.locators).markers.is_empty(), "Complete hides them");
        ind.objectives("tut_x", &status(ACTIVE));
        ind.objectives("tut_x", &[]);
        assert!(ind.drawn(&d.locators).markers.is_empty(), "the objectives deleted");
    }

    /// Spec 18.17: a kind-1 item is a ribbon along its spline in the spline indicator's default textures (glow
    /// visual_indicator_orange over visual_indicator_background: 0x827AD4A8, 0x827AFB1C), from the career's folder.
    #[test]
    fn a_kind_1_item_is_a_ribbon_in_the_default_glow() {
        let d = data();
        let mut ind = RowIndicators::new(&d, "tut_x");
        ind.objectives("tut_x", &[("tut_x_0".to_owned(), DISABLED), ("tut_x_1".to_owned(), ACTIVE)]);
        let drawn = ind.drawn(&d.locators);
        let ribbon = Ribbon {
            glow: "private/skate3-career/indicator/visual_indicator_orange.png".into(),
            darken: "private/skate3-career/indicator/visual_indicator_background.png".into(),
            points: vec![[0., 0., 0.], [1., 0., 0.], [1., 0., 1.]],
            closed: false,
            profile: Profile::DEFAULT,
        };
        assert_eq!((drawn.markers.len(), drawn.ribbons.as_slice()), (0, &[ribbon][..]));
    }

    fn trail(points: &[[f32; 3]]) -> FollowTrail {
        let mut t = FollowTrail::default();
        for &p in points {
            t.frame(0.06, true, Some(Vec3::from(p)));
        }
        t
    }

    /// 1108d P5 (0x827AEC80, 0x827B24F8): every 0.05 s of frame time (one a frame) the leader's board, 0.25 m up, joins
    /// the line at its front, unless it is within 0.25 m of the newest.
    #[test]
    fn the_follow_line_samples_the_leaders_board_every_twentieth_of_a_second() {
        let mut t = FollowTrail::default();
        for _ in 0..2 {
            t.frame(0.02, true, Some(Vec3::ZERO));
        }
        assert!(t.points.is_empty(), "0.04 s");
        t.frame(0.02, true, Some(Vec3::ZERO));
        assert_eq!(t.points, [Vec3::new(0., 0.25, 0.)], "0.06 s: a sample, 0.25 m up");
        t.frame(0.06, true, Some(Vec3::new(0.2, 0., 0.)));
        assert_eq!(t.points.len(), 1, "0.2 m from the newest: not added");
        t.frame(0.06, true, Some(Vec3::new(0.3, 0., 0.)));
        assert_eq!(t.points.front(), Some(&Vec3::new(0.3, 0.25, 0.)), "0.3 m: added at the front");
        t.frame(0.06, true, None);
        assert_eq!(t.points.len(), 2, "no pose: no sample, the line stays");
        t.frame(1.0, false, Some(Vec3::new(5., 0., 0.)));
        assert!(t.points.is_empty() && t.clock == 0., "off: the line and its clock go");
    }

    /// 0x827B24F8: at most 71 points (the oldest goes); a point more than 2.25 m from the newest clears the line.
    #[test]
    fn the_follow_line_keeps_seventy_one_points_and_a_jump_clears_it() {
        let points: Vec<[f32; 3]> = (0..80).map(|i| [i as f32 * 0.5, 0., 0.]).collect();
        let mut t = trail(&points);
        assert_eq!(t.points.len(), 71);
        assert_eq!((t.points.front().unwrap().x, t.points.back().unwrap().x), (39.5, 4.5), "newest first, the oldest gone");
        t.frame(0.06, true, Some(Vec3::new(39.5 + 2.3, 0., 0.)));
        assert!(t.points.is_empty(), "a 2.3 m jump");
        t.frame(0.06, true, Some(Vec3::new(50., 0., 0.)));
        assert_eq!(t.points.len(), 1, "then it starts again");
    }

    /// 0x827B2720 / 0x827B2BA8: four points or more draw the B-spline in the trail profile, blue over bg_blue, each point
    /// wiggled by at most 0.015 m on each axis this frame.
    #[test]
    fn the_follow_line_is_drawn_in_the_trail_look_from_four_points() {
        let mut t = trail(&[[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]]);
        assert_eq!(t.ribbon(), None, "three points draw nothing");
        t.frame(0.06, true, Some(Vec3::new(3., 0., 0.)));
        let r = t.ribbon().expect("four points");
        assert_eq!((r.glow.as_str(), r.darken.as_str(), r.profile, r.closed), (TRAIL_GLOW, TRAIL_DARKEN, TRAIL, false));
        assert_eq!(r.points.len(), 10, "(4 - 3) segments of 10");
        let plain = bspline(&[[3., 0.25, 0.], [2., 0.25, 0.], [1., 0.25, 0.], [0., 0.25, 0.]], 10);
        for (p, q) in r.points.iter().zip(&plain) {
            assert!((Vec3::from(*p) - Vec3::from(*q)).abs().max_element() <= 0.015 + 1e-6, "{p:?} {q:?}");
        }
        assert_ne!(t.ribbon().unwrap().points, r.points, "the wiggle moves every frame");
    }

    /// The trail profile and look are the vault's: trail_skatewith (through its parent trail) and the style default.
    #[test]
    #[ignore = "requires the install's stock collections (SKATE3_ASSET_ROOT)"]
    fn the_follow_line_profile_is_the_vaults_trail_skatewith() {
        let root = std::path::PathBuf::from(std::env::var_os("SKATE3_ASSET_ROOT").expect("set SKATE3_ASSET_ROOT"));
        let vault: serde_json::Value = serde_json::from_slice(&std::fs::read(root.join("private/stock/skater-collections.json")).unwrap()).unwrap();
        let rows = vault["collections"].as_array().unwrap();
        let field = |class: &str, key: &str, name: &str| -> String {
            let mut key = key.to_owned();
            loop {
                let c = rows.iter().find(|c| c["class"] == class && c["key"] == key.as_str()).unwrap_or_else(|| panic!("{class} {key}"));
                if let Some(v) = c["fields"][name]["data"].as_str() {
                    return v.to_owned();
                }
                key = c["parent"].as_str().unwrap().to_owned();
            }
        };
        let float = |hex: &str| f32::from_bits(u32::from_str_radix(hex, 16).unwrap());
        let profile = |name: &str| float(&field("Hash_2F57F64DD2B4F257", "Hash_112D826AA8AD3C57", name));
        let graph = field("Hash_2F57F64DD2B4F257", "Hash_112D826AA8AD3C57", "Hash_51573D0DA2F211E1");
        let g: Vec<f32> = (0..12).map(|i| float(&graph[i * 8..i * 8 + 8])).collect();
        let half = profile("Hash_284E9294277D21DC") * 0.5 * 0.5 + profile("Hash_A6313118DF989363") * 0.5 * 0.5;
        let got = Profile { half, intensity: [profile("Hash_031DE0F2619E2697"), profile("Hash_1643BB6ADCDC41AD")], clip: [g[4], g[5] - g[4], g[6], g[7] - g[6]] };
        assert_eq!(got, TRAIL);
        let wiggle = (profile("Hash_9E86CDA499416E79") + profile("Hash_7AD41C916657963A")) * 0.5;
        assert_eq!((wiggle, profile("Hash_CCF323A6570BA084")), (TRAIL_WIGGLE, 0.), "every frame");
        assert_eq!(field("Hash_F0DB8767D611AF94", "default", "Hash_8E38A3CD0186F8DA"), "visual_indicator_blue.Texture");
        assert_eq!(field("Hash_F0DB8767D611AF94", "default", "Hash_FF4DCA217E05B9BC"), "visual_indicator_bg_blue.Texture");
    }

    /// B3c (the brief's one new export, tools/skate3_career.py look_file): the career's looks file has a look for every
    /// kind-0 item's type and style (arrow_nonfade's included), each with its outline and its style's texture, and the
    /// ribbons' default textures are in the career's folder.
    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_export_has_a_look_for_every_items_type_and_style() {
        let dir = std::path::PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR"));
        let d = crate::skate3_career::load(&dir).unwrap_or_else(|why| panic!("{why}"));
        let looks: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("indicator/indicators.json")).unwrap()).unwrap();
        let file = |asset: &str| dir.join(asset.strip_prefix("private/skate3-career/").expect("in the career folder"));
        let mut kinds = BTreeSet::new();
        for (row, items) in &d.indicators {
            for i in items.iter().filter(|i| i.kind == 0) {
                let key = format!("career:{}:{}", i.shape, i.style);
                let look = &looks["locators"][&key];
                assert!(look.is_object(), "{row}: no look {key}");
                let shape = &looks["shapes"][look["shape"].as_str().unwrap()];
                assert!(shape.as_array().is_some_and(|p| p.len() > 1), "{row}: the outline of {key}");
                let style = &looks["styles"][look["style"].as_str().unwrap()];
                assert!(file(style["texture"].as_str().unwrap()).is_file(), "{row}: the texture of {key}");
                kinds.insert(i.shape.clone());
            }
        }
        assert!(kinds.contains("arrow_nonfade"), "{kinds:?}");
        for t in ["visual_indicator_orange.png", "visual_indicator_background.png", "visual_indicator_blue.png", "visual_indicator_bg_blue.png"] {
            assert!(dir.join("indicator").join(t).is_file(), "{t}");
        }
        // 1108d P8 / P14: every look carries its type's profile and Offset, and every row's SignUpIndicator has a look.
        for (key, look) in looks["locators"].as_object().unwrap() {
            assert!(look["profile"]["half"].as_f64().is_some_and(|h| h > 0.) && look["offset"].as_array().is_some_and(|o| o.len() == 3), "{key}");
        }
        for (row, r) in &d.rows {
            if !r.indicator.is_empty() {
                assert!(looks["locators"][format!("career:{}:default", r.indicator)].is_object(), "{row}: no sign-up look {}", r.indicator);
            }
        }
        let arrow = &looks["locators"]["career:arrow_nonfade:default"];
        assert_eq!((arrow["profile"]["half"].as_f64(), arrow["offset"][1].as_f64()), (Some(0.10000000149011612), Some(1.0)), "lesswiggle, 1 m up");
    }
}
