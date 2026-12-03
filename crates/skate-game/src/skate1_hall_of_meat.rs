//! Skate 1's Hall of Meat HUD: the medical bill (BE state 24, FE push 24: medicalbill.swf, skeleton.swf in its
//! mcDynamicClip) after a bail that broke a counted bone. Skate 1 has no bail score: the bill is its Hall of Meat.
//! Every rule's address: .superpowers/sdd/2026-11-05-s1-hom-hud/research.md.
//! - [`Injury`]: Physics::Skeleton's injury levels each physics tick (0x8266B370 / 0x8266C250 / 0x8266C308). Its
//!   inputs are the engine's TU3 skeleton: Skate 1's own physics isn't ported, so which bones break follows the
//!   engine's physics; the limits, latch and lag are Skate 1's.
//! - [`Trigger`]: free skate's push (0x82652470's stats +0x84..+0x8a, 0x82320170).
//! - [`Record`]: the BE state's record (commit 0x823538C0) and the movie's natives (HUD.GetMedicalBill*, 0x82471E00).
//! skate1_screens opens the bill and its X-ray; this file decides when and with what.
use crate::{
    apt_vm::Value, physics::SkaterRuntime, skate1_challenge::Skate1Challenge, skate1_hud::Skate1Hud,
    skate1_screens::Skate1Screens,
};
use bevy::prelude::*;
use serde_json::{Value as Json, json};
use skate_core::physics::skate2::float::vmsum3fp;

#[cfg(test)]
mod oracle;

pub(crate) const PARTS: usize = 24;
/// FE push 24: BE state 24 MedicalBill (screen 44).
pub(crate) const FE_MEDICAL_BILL: u8 = 24;
/// Personal best 15, MOST BROKEN BONES (ID_RECORD_BESTS_16): the record's broken count (0x823538C0 -> 0x82330988).
const BEST_BROKEN_BONES: usize = 15;
/// The cameraman line's rank condition (its lines are RANK_EVENTS: 1 << max(mgr+1556, mgr+1560), 0x822c6cd8).
/// shortcut: the engine keeps no Skate 1 career rank, so always 1 (the unknown rider's takes); key it by the career's
/// sponsor progress once that exists.
const SPEECH_RANK: i64 = 1;

/// eSkeletonPart, registered as `eSkeletonPart_%s` from the names at 0x82135fa8.
const PART_NAMES: [&str; PARTS] = [
    "SKATEBOARD_ROOT", "NECK1", "NECK", "LEFTHAND", "LEFTFOREARM", "LEFTARM", "LEFTSHOULDER", "RIGHTHAND",
    "RIGHTFOREARM", "RIGHTARM", "RIGHTSHOULDER", "SPINE3", "SPINE2", "SPINE1", "SPINE", "LEFTTOEBASE", "LEFTFOOT",
    "LEFTLEG", "LEFTUPLEG", "RIGHTTOEBASE", "RIGHTFOOT", "RIGHTLEG", "RIGHTUPLEG", "HIPS",
];
const NECK1: usize = 1;
const HIPS: usize = 23;
/// The board and the parts the bill doesn't count (0x82353F78 / 0x82354198 / 0x8231F8B8).
const UNCOUNTED: [usize; 6] = [0, 2, 6, 10, 15, 19];
/// SPINE3..SPINE, the X-ray's four ribs: one broken breaks all four on the bill (0x823538C0).
const RIBS: std::ops::RangeInclusive<usize> = 11..=14;
/// weight(p): 0x823542F8's jump table.
const WEIGHT: [u32; PARTS] = [0, 3, 0, 1, 1, 1, 0, 1, 1, 1, 0, 2, 2, 2, 2, 0, 1, 1, 1, 0, 1, 1, 1, 3];
/// The per-part scale on the impact limits (0x8211E3F0).
const THRESHOLD: [f32; PARTS] =
    [1., 1., 1., 1., 0.6, 0.6, 1., 1., 0.6, 0.6, 1., 1., 0.4, 0.4, 0.4, 1., 1., 1., 1., 1., 1., 1., 1., 1.];
/// physics_collision's impact limits (m/s): broken +0x80, sprained +0xb0, bruised +0x94.
const BROKEN: f32 = 8.0;
const SPRAINED: f32 = 4.5;
const BRUISED: f32 = 2.0;
/// The zones (ouch, faceplant): part, offset in its frame, radius (physics_collision +0x00 / +0xbc, +0x10 / +0xb4).
const ZONES: [(usize, [f32; 3], f32); 2] = [(HIPS, [-0.15, 0., 0.], 0.084), (NECK1, [0., 0.07, 0.], 0.1)];
/// medical_bill (vault class 503C5FB50AE024B9, row 'default'): the cost by level (0x82354398: 1 +0x10, 2 +0x0,
/// 3 +0xc, else 0), faceplant +0x4, ouch +0x8, and per broken group (field C65C90FBE785D8EC).
const COST: [u32; 4] = [0, 10, 15, 20];
const FACEPLANT_COST: u32 = 15;
const OUCH_COST: u32 = 15;
const AMOUNT: u32 = 5;
/// The cameraman's lines (bank 31): an impact, a faceplant (hit head), an ouch (groin).
const IMPACT_LINE: i64 = 816;
const FACEPLANT_LINE: i64 = 817;
const OUCH_LINE: i64 = 820;
/// medicalbill's mSkeletonParts in Refresh's order: (part, group clip, part clip) on the X-ray.
pub(crate) const SKELETON_PARTS: [(usize, &str, &str); 18] = [
    (1, "", "mcSkull"),
    (3, "mcArmRight", "mcHandR"),
    (4, "mcArmRight", "mcArmLowerR"),
    (5, "mcArmRight", "mcArmUpperR"),
    (7, "mcArmLeft", "mcHandL"),
    (8, "mcArmLeft", "mcArmLowerL"),
    (9, "mcArmLeft", "mcArmUpperL"),
    (11, "mcTorso", "mcRibs04"),
    (12, "mcTorso", "mcRibs03"),
    (13, "mcTorso", "mcRibs02"),
    (14, "mcTorso", "mcRibs01"),
    (16, "mcLegRight", "mcFootR"),
    (17, "mcLegRight", "mcLegLowerR"),
    (18, "mcLegRight", "mcLegUpperR"),
    (20, "mcLegLeft", "mcFootL"),
    (21, "mcLegLeft", "mcLegLowerL"),
    (22, "mcLegLeft", "mcLegUpperL"),
    (23, "", "mcPelvis"),
];

/// Physics::Skeleton's output block (PhysOut block): last tick's levels (+0x84), this tick's broken groups (+0x6c),
/// the zone flags (ouch +0x80, faceplant +0x81).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Block {
    pub levels: [u8; PARTS],
    pub group_broke: [bool; 8],
    pub ouch: bool,
    pub faceplant: bool,
}

impl Block {
    /// 0x8231F8B8 (also Lua's GetFEBonesBrokenCount, 0x827abda0): each counted broken part, and three more for the
    /// first broken rib.
    pub(crate) fn fe_count(&self) -> i64 {
        let mut rib = false;
        let mut count = 0;
        for p in (0..PARTS).filter(|p| !UNCOUNTED.contains(p) && self.levels[*p] == 3) {
            count += 1;
            if RIBS.contains(&p) && !std::mem::replace(&mut rib, true) {
                count += 3;
            }
        }
        count
    }
    /// 0x826451b8: the groups that broke a bone.
    fn broken_groups(&self) -> u32 {
        self.group_broke.iter().filter(|&&b| b).count() as u32
    }
}

/// Physics::Skeleton's injury state: each part's worst level since the bail began (+0x518), the groups that broke
/// (+0x510), the zone flags (ouch +0x5da, faceplant +0x5db); and the block it hands on.
#[derive(Default)]
pub(crate) struct Injury {
    levels: [u8; PARTS],
    group_broke: [bool; 8],
    zones: [bool; 2],
    pub block: Block,
}

impl Injury {
    /// 0x8266B370's start and 0x8266C250: outside a bail (`accumulate` off) the levels and broken groups clear; a
    /// zone flag holds only while accumulating, and this tick's contact in the zone (`hits`) sets it.
    pub(crate) fn contacts(&mut self, accumulate: bool, hits: [bool; 2]) {
        if !accumulate {
            self.levels = [0; PARTS];
            self.group_broke = [false; 8];
        }
        for (zone, hit) in self.zones.iter_mut().zip(hits) {
            *zone = (*zone && accumulate) || hit;
        }
    }

    /// 0x8266C308: the block takes last tick's levels first; then each group's contact (part, normal) latches its
    /// part's worst level from the impact s = |Δv · n| (vmsum3fp128) strictly past the part's scale x the limit:
    /// 3 broken (its group broke too), 2 sprained, 1 bruised.
    pub(crate) fn output(&mut self, groups: &[Option<(usize, [f32; 4])>; 8], velocity_changes: &[[f32; 4]; PARTS]) {
        let last = self.levels;
        for (g, contact) in groups.iter().enumerate() {
            let Some((p, normal)) = *contact else { continue };
            let s = vmsum3fp(velocity_changes[p], normal)[0].abs();
            let level = &mut self.levels[p];
            if s > THRESHOLD[p] * BROKEN {
                *level = 3;
                self.group_broke[g] = true;
            } else if s > THRESHOLD[p] * SPRAINED {
                *level = (*level).max(2);
            } else if s > THRESHOLD[p] * BRUISED {
                *level = (*level).max(1);
            }
        }
        self.block = Block { levels: last, group_broke: self.group_broke, ouch: self.zones[0], faceplant: self.zones[1] };
    }
}

/// 0x8266C250's test: `point` (a contact) inside the sphere of `radius` at `offset` in the part's frame `m`.
fn in_zone(m: [[f32; 4]; 4], offset: [f32; 3], radius: f32, point: [f32; 4]) -> bool {
    let at: [f32; 3] =
        std::array::from_fn(|i| m[2][i].mul_add(offset[2], m[1][i].mul_add(offset[1], m[0][i].mul_add(offset[0], m[3][i]))));
    let d: [f32; 3] = std::array::from_fn(|i| point[i] - at[i]);
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < radius * radius
}

/// The BE state's record (*(BE manager + 0x60)): the bill's levels (+0x34), the photo push (+0x98), faceplant (+0x99)
/// and ouch (+0x9a); with stats +0x84 (the broken groups), which GetNumBonesBroken and GetMedicalBillAmount read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Record {
    pub levels: [u8; PARTS],
    pub faceplant: bool,
    pub ouch: bool,
    pub photo: bool,
    pub groups: u32,
}

impl Record {
    /// Enter 0x82353778 (all clear), then commit 0x823538C0 in part order: a part takes the block's level unless it
    /// has one (a broken rib sets all four), and the faceplant / ouch bytes count only with the neck / hips broken.
    pub(crate) fn commit(block: &Block, groups: u32, photo: bool) -> Self {
        let mut r = Self { photo, groups, ..Self::default() };
        for p in 0..PARTS {
            if r.levels[p] == 0 {
                r.levels[p] = block.levels[p];
                if r.levels[p] == 3 && RIBS.contains(&p) {
                    r.levels[RIBS].fill(3);
                }
            }
            if p == NECK1 && r.levels[p] == 3 {
                r.faceplant = block.faceplant;
            }
            if p == HIPS && r.levels[p] == 3 {
                r.ouch = block.ouch;
            }
        }
        r
    }

    fn counted(&self, level: u8) -> impl Iterator<Item = usize> {
        (0..PARTS).filter(move |p| !UNCOUNTED.contains(p) && self.levels[*p] == level)
    }
    /// GetMedicalBillInjuryCount(L), 0x82353F78.
    pub(crate) fn count(&self, level: u8) -> u32 {
        self.counted(level).count() as u32
    }
    /// GetMedicalBillInjuryCost(L), 0x82354198: each counted part at that level, its weight x the level's cost.
    pub(crate) fn cost(&self, level: u8) -> u32 {
        let cost = COST.get(usize::from(level)).copied().unwrap_or(0);
        self.counted(level).map(|p| WEIGHT[p] * cost).sum()
    }
    /// GetMedicalBillFacePlantCost (0x82472180 -> 0x82354440): the vault's cost with the flag.
    pub(crate) fn faceplant_cost(&self) -> u32 {
        if self.faceplant { FACEPLANT_COST } else { 0 }
    }
    /// GetMedicalBillOuchCost (0x824721D0 -> 0x82354498).
    pub(crate) fn ouch_cost(&self) -> u32 {
        if self.ouch { OUCH_COST } else { 0 }
    }
    /// The commit's cameraman line: ouch, else faceplant, else the impact.
    pub(crate) fn speech(&self) -> i64 {
        if self.ouch_cost() > 0 {
            OUCH_LINE
        } else if self.faceplant_cost() > 0 {
            FACEPLANT_LINE
        } else {
            IMPACT_LINE
        }
    }

    /// The movie's natives (HUD.*) and its five count texts: FELanguage.GetLocalizedFormatString(id, 1, n), as
    /// `text(id, n)` fills the id's text. Refresh passes FACEPLANT / OUCH a 1 with their cost, else a register it never
    /// set: ToInteger(undefined) is 0 (0x82971C4C).
    pub(crate) fn answers(&self, text: impl Fn(&str, i64) -> String) -> Vec<(String, Json)> {
        let mut out: Vec<(String, Json)> =
            (0..PARTS).map(|p| (format!("HUD.GetMedicalBillInjuryLevel({p})"), json!(self.levels[p]))).collect();
        for level in 1..=3 {
            out.push((format!("HUD.GetMedicalBillInjuryCount({level})"), json!(self.count(level))));
            out.push((format!("HUD.GetMedicalBillInjuryCost({level})"), json!(self.cost(level))));
        }
        out.push(("HUD.GetMedicalBillFacePlantCost".into(), json!(self.faceplant_cost())));
        out.push(("HUD.GetMedicalBillOuchCost".into(), json!(self.ouch_cost())));
        out.push(("HUD.GetNumBonesBroken".into(), json!(self.groups)));
        out.push(("HUD.GetMedicalBillAmount".into(), json!(self.groups * AMOUNT)));
        let flag = |cost: u32| i64::from(cost > 0);
        for (id, n) in [
            ("ID_MEDICALBILL_BRUISE_COUNT", i64::from(self.count(1))),
            ("ID_MEDICALBILL_SPRAIN_COUNT", i64::from(self.count(2))),
            ("ID_MEDICALBILL_BREAK_COUNT", i64::from(self.count(3))),
            ("ID_MEDICALBILL_FACEPLANT_COUNT", flag(self.faceplant_cost())),
            ("ID_MEDICALBILL_OUCH_COUNT", flag(self.ouch_cost())),
        ] {
            out.push((format!("FELanguage.GetLocalizedFormatString({id},1)"), json!(text(id, n))));
        }
        out
    }

    /// Refresh's X-ray: each mSkeletonParts clip's gotoAndStop. The skull takes 'faceplant' and the pelvis 'ouch' with
    /// their cost; every other call passes the level as a number, which retail's APT goto takes as a 1-based frame
    /// (0x82964800: labels for strings only): level L stops in the empty 'none' frames and 0 is no goto (0x829648B8).
    /// So only the skull and pelvis light, as in retail.
    pub(crate) fn skeleton_gotos(&self) -> Vec<(String, Value)> {
        let gotos = SKELETON_PARTS.iter().filter_map(|&(part, group, clip)| {
            let path = if group.is_empty() { clip.to_owned() } else { format!("{group}.{clip}") };
            let label = match part {
                NECK1 if self.faceplant_cost() > 0 => Some("faceplant"),
                HIPS if self.ouch_cost() > 0 => Some("ouch"),
                _ => None,
            };
            match (label, self.levels[part]) {
                (Some(label), _) => Some((path, Value::Text(label.into()))),
                (None, 0) => None,
                (None, level) => Some((path, Value::Number(f64::from(level)))),
            }
        });
        gotos.collect()
    }
}

/// The movie's `_global.eSkeletonPart_<NAME>` (Refresh compares parts with NECK1 and HIPS).
pub(crate) fn globals() -> impl Iterator<Item = (String, Json)> {
    PART_NAMES.iter().enumerate().map(|(i, name)| (format!("eSkeletonPart_{name}"), json!(i)))
}

/// The bill's cameraman line as tutorial.json keys its rank lines ("31:<line>:<rank>").
pub(crate) fn speech_key(line: i64) -> String {
    format!("31:{line}:{SPEECH_RANK}")
}

/// Free skate's push (stats *(0x830FCE90)): +0x88 inside a settled bail until the skater is back up, +0x8a whether
/// this bail may still show the bill, +0x84 its broken groups.
#[derive(Default)]
pub(crate) struct Trigger {
    in_bail: bool,
    want: bool,
    pub groups: u32,
}

impl Trigger {
    /// One tick (0x82652b04..0x82652c58, 0x82320170): the first tick the wipeout is over takes the broken groups and
    /// whether the bill may show (`eligible`); that same tick the bill pushes (true) if the block holds a counted
    /// break (FE count > 0), else this bail shows none, whatever breaks later. Back up, the next bail can push. The
    /// wait for a pending video (stats +0xd) never applies: no Skate 1 video plays in free skate here.
    pub(crate) fn step(&mut self, over: bool, back_up: bool, eligible: bool, block: &Block) -> bool {
        if over && !self.in_bail {
            self.in_bail = true;
            self.groups = block.broken_groups();
            self.want = eligible;
        }
        if !self.in_bail {
            return false;
        }
        let push = std::mem::take(&mut self.want) && block.fe_count() > 0;
        if back_up {
            self.in_bail = false;
        }
        push
    }
}

/// What the injury rule reads from the engine's skater each physics tick (the TU3 port's physics stands in for
/// Skate 1's): the bail (the Wipeout category; Skate 1's physics +0x1d30), each body group's contact
/// (collision_feedback.regions: the same part -> group table as 0x8211E390), the parts' velocity changes
/// (SkeletonState4048; Skate 1's bodies +0xF10), the zones' contacts and the wipeout's end.
struct Input {
    accumulate: bool,
    hits: [bool; 2],
    groups: [Option<(usize, [f32; 4])>; 8],
    velocity_changes: [[f32; 4]; PARTS],
    over: bool,
    back_up: bool,
}

impl Input {
    fn read(skater: &SkaterRuntime) -> Self {
        let feedback = &skater.collision_feedback;
        let record = &skater.skeleton.record;
        let wiping = skater.wiping_out();
        Self {
            accumulate: wiping,
            // shortcut: the part's strongest contact only (Skate 3's own zones are sized differently, so its
            // `specific` flags can't stand in); expose every contact report if a weaker hit inside the zone matters.
            hits: ZONES.map(|(part, offset, radius)| {
                feedback.current[part] && in_zone(record.pose[part], offset, radius, feedback.bones[part].point)
            }),
            groups: feedback.regions.map(|r| r.part.filter(|&p| p < PARTS).map(|p| (p, r.normal))),
            // The engine's 26 parts start with the 24 animation parts, Skate 1's order (ANIMATION_PART_COUNT).
            velocity_changes: std::array::from_fn(|p| record.velocity_changes[p]),
            // Physics::Wipeout +0x50 (PhysOut +0x14 -> +0x147): the engine's settled bail.
            over: wiping && skater.player_input.physical.skeleton.over_599 != 0,
            // INFERRED (PhysOut +0x44's word 1): back up once out of the Wipeout category.
            back_up: !wiping,
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct Skate1HallOfMeat {
    injury: Injury,
    trigger: Trigger,
}

impl Skate1HallOfMeat {
    fn step(&mut self, input: &Input, eligible: bool) -> bool {
        self.injury.contacts(input.accumulate, input.hits);
        self.injury.output(&input.groups, &input.velocity_changes);
        self.trigger.step(input.over, input.back_up, eligible, &self.injury.block)
    }
}

pub(crate) struct Skate1HallOfMeatPlugin;
impl Plugin for Skate1HallOfMeatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Skate1HallOfMeat>().add_systems(
            FixedUpdate,
            tick.after(crate::app::SimulationSet::Physics).run_if(crate::graphics_menu::gameplay_active),
        );
    }
}

/// Every physics tick: the injury rule (not while the engine's sim is skipped: Skate 2 physics, a vehicle), free
/// skate's push, and the photo HUD state's (0x8236ADC8). Retail's +0x8a test in engine terms: the HUD Style resolves
/// to Skate 1 outside a match or lesson, on the Skate 1 career (offline, not Party Play), with no challenge running.
/// Each bill commits its record with the commit's side effects: best 15, the cameraman's line, FE 24.
fn tick(world: &mut World) {
    if !world.contains_resource::<Skate1Screens>() {
        return;
    }
    let eligible = crate::hall_of_meat::free_game(world) == 1
        && world.get_resource::<Skate1Challenge>().is_some_and(|c| c.available() && c.running().is_none());
    let input = if crate::hall_of_meat::physics_skipped(world) {
        None
    } else {
        world.get_resource::<SkaterRuntime>().map(Input::read)
    };
    let (push, block, groups) = {
        let mut hom = world.resource_mut::<Skate1HallOfMeat>();
        let push = input.is_some_and(|input| hom.step(&input, eligible));
        (push, hom.injury.block, hom.trigger.groups)
    };
    let photo = world.resource_mut::<Skate1Screens>().take_photo_bill();
    if let Some(mut challenge) = world.get_resource_mut::<Skate1Challenge>()
        && challenge.hom_bones != block.fe_count()
    {
        challenge.hom_bones = block.fe_count();
    }
    for photo in [push.then_some(false), photo.then_some(true)].into_iter().flatten() {
        let record = Record::commit(&block, groups, photo);
        if let Some(mut hud) = world.get_resource_mut::<Skate1Hud>() {
            hud.submit_best(BEST_BROKEN_BONES, record.count(3) as f32);
        }
        if let Some(mut challenge) = world.get_resource_mut::<Skate1Challenge>() {
            challenge.hom_speech = Some(speech_key(record.speech()));
        }
        world.resource_mut::<Skate1Screens>().medical_bill(record);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn block(levels: &[(usize, u8)]) -> Block {
        let mut b = Block::default();
        for &(p, level) in levels {
            b.levels[p] = level;
        }
        b
    }
    fn record(levels: &[(usize, u8)]) -> Record {
        Record::commit(&block(levels), 0, false)
    }
    /// The neck broken with a faceplant, the right forearm bruised, a rib broken; two groups broke.
    pub(crate) fn faceplant_record() -> Record {
        Record::commit(&Block { faceplant: true, ..block(&[(1, 3), (4, 1), (12, 3)]) }, 2, false)
    }
    /// One tick of `injury` with part `p`'s contact (group `g`, normal +y) at impact `s`.
    fn hit(injury: &mut Injury, g: usize, p: usize, s: f32) {
        let mut groups = [None; 8];
        groups[g] = Some((p, [0., 1., 0., 0.]));
        let mut dv = [[0.; 4]; PARTS];
        dv[p] = [0., s, 0., 0.];
        injury.contacts(true, [false; 2]);
        injury.output(&groups, &dv);
    }
    fn level_after(p: usize, s: f32) -> u8 {
        let mut injury = Injury::default();
        hit(&mut injury, 0, p, s);
        injury.levels[p]
    }

    #[test]
    fn injury_count_skips_parts_retail_does_not_count() {
        let r = record(&[(2, 3), (6, 3), (1, 3), (4, 2)]);
        assert_eq!((r.count(3), r.count(2), r.count(1)), (1, 1, 0));
    }

    #[test]
    fn commit_breaks_every_rib_when_one_breaks() {
        let r = record(&[(11, 1), (12, 3)]);
        assert_eq!(r.levels[11..=14], [3; 4]);
        assert_eq!(r.count(3), 4);
        assert_eq!(record(&[(11, 3)]).levels[11..=14], [3; 4], "the first rib breaks the rest");
    }

    #[test]
    fn faceplant_and_ouch_need_the_neck_and_hips_broken() {
        let commit = |levels: &[(usize, u8)]| Record::commit(&Block { faceplant: true, ouch: true, ..block(levels) }, 0, false);
        assert_eq!((commit(&[(1, 2), (23, 1)]).faceplant_cost(), commit(&[(1, 2), (23, 1)]).ouch_cost()), (0, 0));
        assert_eq!((commit(&[(1, 3), (23, 3)]).faceplant_cost(), commit(&[(1, 3), (23, 3)]).ouch_cost()), (15, 15));
        assert_eq!(record(&[(1, 3)]).faceplant_cost(), 0, "no faceplant contact");
    }

    #[test]
    fn injury_cost_weights_each_counted_part() {
        assert_eq!(record(&[(1, 3), (11, 3)]).cost(3), 20 * (3 + 4 * 2));
        assert_eq!(record(&[(4, 1)]).cost(1), 10);
        assert_eq!(record(&[(4, 2), (17, 2)]).cost(2), 15 * 2);
        assert_eq!(record(&[(2, 3)]).cost(3), 0, "the neck's upper part isn't counted");
    }

    #[test]
    fn speech_prefers_ouch_then_faceplant() {
        let commit = |b: Block| Record::commit(&b, 0, false).speech();
        let broken = block(&[(1, 3), (23, 3)]);
        assert_eq!(commit(Block { ouch: true, faceplant: true, ..broken }), 820);
        assert_eq!(commit(Block { faceplant: true, ..broken }), 817);
        assert_eq!(commit(broken), 816);
        assert_eq!(speech_key(816), "31:816:1");
    }

    #[test]
    fn fe_count_adds_three_for_the_first_broken_rib() {
        assert_eq!(block(&[(11, 3)]).fe_count(), 4);
        assert_eq!(block(&[(11, 3), (12, 3)]).fe_count(), 5);
        assert_eq!(block(&[(1, 3), (2, 3)]).fe_count(), 1);
        assert_eq!(block(&[(1, 2)]).fe_count(), 0);
    }

    #[test]
    fn levels_follow_impact_speed_over_the_part_threshold() {
        for (p, cases) in [
            (1, [(8.01, 3), (7.99, 2), (4.51, 2), (4.49, 1), (2.01, 1), (2.0, 0)]),
            (4, [(4.81, 3), (4.79, 2), (2.71, 2), (2.69, 1), (1.21, 1), (1.19, 0)]),
            (12, [(3.21, 3), (3.19, 2), (1.81, 2), (1.79, 1), (0.81, 1), (0.79, 0)]),
        ] {
            for (s, level) in cases {
                assert_eq!(level_after(p, s), level, "part {p} at {s}");
            }
        }
        assert_eq!(level_after(1, -8.5), 3, "|Δv · n|");
    }

    #[test]
    fn levels_latch_while_accumulating_and_clear_after() {
        let mut injury = Injury::default();
        hit(&mut injury, 0, 1, 5.0);
        assert_eq!(injury.levels[1], 2);
        hit(&mut injury, 0, 1, 3.0);
        assert_eq!(injury.levels[1], 2, "the worst stays");
        hit(&mut injury, 0, 1, 9.0);
        assert_eq!((injury.levels[1], injury.group_broke[0]), (3, true));
        injury.contacts(false, [false; 2]);
        assert_eq!((injury.levels, injury.group_broke), ([0; PARTS], [false; 8]));
    }

    #[test]
    fn the_block_lags_one_tick() {
        let mut injury = Injury::default();
        hit(&mut injury, 0, 1, 8.5);
        assert_eq!(injury.block.levels[1], 0, "last tick's levels");
        injury.contacts(true, [false; 2]);
        injury.output(&[None; 8], &[[0.; 4]; PARTS]);
        assert_eq!(injury.block.levels[1], 3);
    }

    #[test]
    fn a_broken_part_marks_its_group() {
        let mut injury = Injury::default();
        hit(&mut injury, 4, 17, 8.5);
        assert!(injury.block.group_broke[4], "this tick's group bytes");
        assert_eq!(injury.block.broken_groups(), 1);
    }

    #[test]
    fn zones_need_a_contact_in_the_sphere_and_hold_while_accumulating() {
        let identity = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [0., 0., 0., 1.]];
        let (hips, neck) = (ZONES[0], ZONES[1]);
        let at = |x: f32, y: f32| [x, y, 0., 1.];
        assert!(in_zone(identity, hips.1, hips.2, at(-0.15 + 0.08, 0.)));
        assert!(!in_zone(identity, hips.1, hips.2, at(-0.15 + 0.085, 0.)));
        assert!(in_zone(identity, neck.1, neck.2, at(0., 0.07 + 0.099)));
        assert!(!in_zone(identity, neck.1, neck.2, at(0., 0.07 + 0.101)));
        let mut injury = Injury::default();
        injury.contacts(true, [true, false]);
        injury.contacts(true, [false, false]);
        injury.output(&[None; 8], &[[0.; 4]; PARTS]);
        assert!(injury.block.ouch && !injury.block.faceplant, "held while accumulating");
        injury.contacts(false, [false, false]);
        injury.output(&[None; 8], &[[0.; 4]; PARTS]);
        assert!(!injury.block.ouch, "cleared after the bail");
    }

    #[test]
    fn the_bill_pushes_once_on_the_settled_tick() {
        let (mut t, broke) = (Trigger::default(), block(&[(1, 3)]));
        assert!(!t.step(false, false, true, &broke));
        assert!(!t.step(false, false, true, &broke));
        assert!(t.step(true, false, true, &broke), "the wipeout is over");
        assert!(!t.step(true, false, true, &broke), "once a bail");
        assert!(!t.step(false, true, true, &broke), "back up");
        assert!(t.step(true, false, true, &broke), "the next bail");
    }

    #[test]
    fn a_bail_without_a_counted_break_shows_no_bill() {
        let mut t = Trigger::default();
        assert!(!t.step(true, false, true, &block(&[(2, 3)])), "an uncounted part");
        assert!(!t.step(true, false, true, &block(&[(1, 3)])), "a break later in the same bail");
        assert!(!Trigger::default().step(true, false, false, &block(&[(1, 3)])), "not free skate");
    }

    #[test]
    fn the_trigger_keeps_the_broken_groups_at_the_over_tick() {
        let mut t = Trigger::default();
        let b = Block { group_broke: [true, false, true, false, false, true, false, false], ..block(&[(1, 3)]) };
        t.step(true, false, true, &b);
        assert_eq!(t.groups, 3);
    }

    #[test]
    fn answers_fill_the_movie_natives() {
        let r = faceplant_record();
        let answers: std::collections::HashMap<String, Json> = r.answers(|id, n| format!("{id}={n}")).into_iter().collect();
        let get = |k: &str| answers.get(k).cloned().unwrap_or_else(|| panic!("{k}"));
        assert_eq!(get("HUD.GetMedicalBillInjuryLevel(1)"), json!(3));
        assert_eq!(get("HUD.GetMedicalBillInjuryLevel(11)"), json!(3));
        assert_eq!(get("HUD.GetMedicalBillInjuryLevel(4)"), json!(1));
        assert_eq!(get("HUD.GetMedicalBillInjuryCount(1)"), json!(1));
        assert_eq!(get("HUD.GetMedicalBillInjuryCount(2)"), json!(0));
        assert_eq!(get("HUD.GetMedicalBillInjuryCount(3)"), json!(5));
        assert_eq!(get("HUD.GetMedicalBillInjuryCost(3)"), json!(20 * (3 + 4 * 2)));
        assert_eq!(get("HUD.GetMedicalBillFacePlantCost"), json!(15));
        assert_eq!(get("HUD.GetMedicalBillOuchCost"), json!(0));
        assert_eq!(get("HUD.GetNumBonesBroken"), json!(2));
        assert_eq!(get("HUD.GetMedicalBillAmount"), json!(10));
        for (id, n) in [("BRUISE", 1), ("SPRAIN", 0), ("BREAK", 5), ("FACEPLANT", 1), ("OUCH", 0)] {
            let id = format!("ID_MEDICALBILL_{id}_COUNT");
            assert_eq!(get(&format!("FELanguage.GetLocalizedFormatString({id},1)")), json!(format!("{id}={n}")));
        }
    }

    #[test]
    fn skeleton_gotos_follow_refresh() {
        let n = |level: f64| Value::Number(level);
        assert_eq!(
            faceplant_record().skeleton_gotos(),
            [
                ("mcSkull".to_owned(), Value::Text("faceplant".into())),
                ("mcArmRight.mcArmLowerR".to_owned(), n(1.)),
                ("mcTorso.mcRibs04".to_owned(), n(3.)),
                ("mcTorso.mcRibs03".to_owned(), n(3.)),
                ("mcTorso.mcRibs02".to_owned(), n(3.)),
                ("mcTorso.mcRibs01".to_owned(), n(3.)),
            ]
        );
        let ouch = Record::commit(&Block { ouch: true, ..block(&[(23, 3)]) }, 0, false);
        assert_eq!(ouch.skeleton_gotos(), [("mcPelvis".to_owned(), Value::Text("ouch".into()))]);
        assert_eq!(record(&[(1, 3)]).skeleton_gotos(), [("mcSkull".to_owned(), n(3.))], "no faceplant: the level");
    }

    #[test]
    fn globals_name_every_skeleton_part() {
        let globals: Vec<(String, Json)> = globals().collect();
        assert_eq!(globals.len(), 24);
        assert!(globals.contains(&("eSkeletonPart_NECK1".into(), json!(1))));
        assert!(globals.contains(&("eSkeletonPart_HIPS".into(), json!(23))));
        assert!(globals.contains(&("eSkeletonPart_SPINE3".into(), json!(11))));
    }
}
