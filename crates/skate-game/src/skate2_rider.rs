//! Skate 2's AI PathController (round2 T5, round2-research4): drives a tutorial rider (physics/riders.rs) along the
//! lesson's recorded paths (old_tutorial.py `ai_segments`, aipaths.big) by writing the ActionGraph signals retail's
//! controller writes: Turn/BodySpin/KickTurn toward the path, Push below the recording's speed, Brake far above it,
//! Crouch where the recording crouched, branch choice by retail's score, and the off-path reposition; and (round2 T5
//! tricks) the trick half: the lookahead (0x823f6688), node events (0x823f77a0) and each category's signals
//! (0x823f6bf0), Antic, air BoardAdjust, the push gate's trickSoon and the branch block. The recordings' trick
//! indices are Skate 2's table 0x820614c8, row for row Skate 3's (skate_core IDENTIFIERS[..269]).
//! Not ported: the ObstacleAvoider, off-board motion, the WipeOutRequest watchdogs (+584 > 300, +588 > 150) and
//! landing bail roll (0x823ef058), landing BoardAdjust (+634/+635), path mode 2 (0x823f72a8).
pub(crate) use crate::physics::riders::Body;
use bevy::prelude::*;
use skate_core::animation::output::actor_packet::ExternalPhysicsInput;
use serde::Deserialize;
use skate_core::{animation::skeleton_input::name::encode, scoring::catalog::IDENTIFIERS};

/// One recorded segment (tools/skate3_ai_paths.py decode, per node).
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Path {
    pub name: String,
    pub pos: Vec<[f32; 3]>,
    /// Displacement per tick (x 60 = m/s).
    pub step: Vec<[f32; 3]>,
    /// Ticks since the previous node.
    pub ticks: Vec<u32>,
    /// Node event (+39): 0 plain, 1 trick start, 2 trick end, 4 inert.
    pub state: Vec<u8>,
    /// Packed orientations, xyzw.
    pub board: Vec<[f32; 4]>,
    pub skater: Vec<[f32; 4]>,
    /// Corridor half-widths in 0.02 m (+97 left, +98 right).
    pub widths: Vec<[u8; 2]>,
    /// 0x01 flipped, 0x02 crouch, 0x04 airborne, 0x08 off-board.
    pub flags: Vec<u8>,
    #[serde(default)]
    pub h44: u32,
    #[serde(default)]
    pub branches: Vec<Branch>,
    /// Trick nodes (ExtendedNodeData +36, Skate 2's trick index): `state` 1 starts it, 2 ends it.
    #[serde(default)]
    pub tricks: Vec<TrickNode>,
    /// A Skate 3 recording's node quaternions as the disc packs them (+24 board, +28 skater: a byte each, x y z w,
    /// read as big-endian words; tools/skate3_ai_paths.py), what its sample unpacks (skate3_sample). Skate 2's: none.
    #[serde(default)]
    pub packed: Vec<[u32; 2]>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Branch {
    pub node: usize,
    pub to: Vec<Link>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Link {
    pub path: String,
    pub node: usize,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct TrickNode {
    pub node: usize,
    pub trick: i32,
    /// ExtendedNodeData +39 == 1, a launch record: a reposition's calm count restarts there (0x82455728).
    #[serde(default)]
    pub launch: bool,
    /// ExtendedNodeData's f32x9: the launch position, its velocity (m/s) and its third vector (+0x18..+0x20), the
    /// trajectory a launch record's sample carries (0x82453870).
    #[serde(default)]
    pub pos: [f32; 3],
    #[serde(default)]
    pub vel: [f32; 3],
    #[serde(default)]
    pub aux: [f32; 3],
}

/// A trick's scorable row (Skate 2 skater vault class 0x6918469984A8C596; old_tutorial.py `ai_tricks`).
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct Trick {
    /// Frames ahead of its node it starts (row +264, Hash_2702723D1A7F0ABF).
    #[serde(default)]
    pub lead: u32,
    /// What 0x823fdcc0 writes: (signal, value, from frame, to frame or -1), signals indexing SIGNALS.
    #[serde(default)]
    pub recipe: Vec<(u8, f32, i32, i32)>,
}

/// An AI profile (class 0xE9407D230E506420; old_tutorial.py `ai_profiles`).
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct Profile {
    /// +400 (Hash_6DBAF7AD6CDE6A16): categories 3, 4 and 12 perform their recipe.
    #[serde(default)]
    pub grabs: bool,
    /// The flips mode 1 draws from by weight (Hash_E580B6284639E03F), and for an N... trick (Hash_BB901D68361E9833).
    #[serde(default)]
    pub regular: Vec<(i32, f32)>,
    #[serde(default)]
    pub nollie: Vec<(i32, f32)>,
}

/// The player, as the score and the follow band read it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Player {
    pub position: Vec3,
    pub wiping_out: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Step {
    pub intents: Vec<(&'static str, f32)>,
    /// A game teleport onto the path (RepositionAI rows: right, up, at, position).
    pub reposition: Option<[[f32; 4]; 4]>,
    /// A Skate 3 leader's reposition by his controller (0x8246E558: Teleport with no ground probe): on the board, or on
    /// foot onto a node flagged 0x08.
    pub placed: Option<bool>,
    /// The hold's launch (0x824704B0..6C4): his board's velocity.
    pub launch: Option<Vec3>,
    /// The bail timer's brace, 1 s before its teleport (0x8246EBD8).
    pub brace: bool,
    /// A Skate 3 leader's external-physics record this frame (0x8246DB50 at his frame body's end, 0x824702AC while
    /// he bails or is held): his rider's FOLLOW_PATH 105 feed (physics/follow_path.rs).
    pub record: Option<ExternalPhysicsInput>,
}

/// An external-physics record: rows 0-3, vectors[4], 5-7 and 9 zero, 8 splat(-1) (0x8216DEE0).
fn record(rows: [[f32; 4]; 4], velocity: [f32; 4], flags: u32) -> ExternalPhysicsInput {
    let mut vectors = [[0u32; 4]; 10];
    for (i, row) in rows.iter().enumerate() {
        vectors[i] = row.map(f32::to_bits);
    }
    vectors[4] = velocity.map(f32::to_bits);
    vectors[8] = [(-1f32).to_bits(); 4];
    ExternalPhysicsInput { vectors, flags }
}

/// 0x8246DA18: when S_max's ExtendedNodeData (`ext`, its nearer node's) is a launch record (+0x27 bit 0), bit 26; vectors
/// 5-8 its launch position and velocity, gravity (0, -9.8, 0, 0) and splat(-1) (0x82453870), vector 9 its third
/// vector (+0x18..+0x20); bit 27 when a grind's takeoff follows it ([`grind_follows`] from S_max's node - 1, at least
/// 0). The w lanes are 0 (retail leaves its stack's, which no reader takes).
fn launch_trajectory(path: &Path, node: usize, ext: usize, rec: &mut ExternalPhysicsInput) {
    let Some(t) = path.tricks.iter().find(|t| t.node == ext && t.launch) else { return };
    let v = |x: [f32; 3]| [x[0], x[1], x[2], 0.].map(f32::to_bits);
    rec.flags |= 1 << 26;
    rec.vectors[5..10].copy_from_slice(&[v(t.pos), v(t.vel), v([0., -9.8, 0.]), [(-1f32).to_bits(); 4], v(t.aux)]);
    if grind_follows(path, node.saturating_sub(1)) {
        rec.flags |= 1 << 27;
    }
}

/// 0x824551C0: from `start`, past its first launch record, a grind's takeoff (state 1 on a score type 5 trick, the
/// table 0x820862A8's +0x10 by 0x824545F0) comes first; not a manual's or powerslide's takeoff (types 8, 9), a landing
/// on the ground (state 2 without the air flag 0x04), an inert node (state 4), another launch record over 60 ticks on or
/// 600 ticks; after a landing in the air, the first node on the ground answers for the next one being a grind's
/// takeoff.
fn grind_follows(path: &Path, start: usize) -> bool {
    let ext = |n: usize| path.tricks.iter().find(|t| t.node == n);
    let kind = |n: usize| ext(n).map(|t| t.trick).filter(|&t| (0..IDENTIFIERS.len() as i32).contains(&t)).map(|t| IDENTIFIERS[t as usize].2);
    let (mut seen, mut ticks, mut aloft) = (false, 0, false);
    for n in start..path.pos.len() {
        if !seen {
            seen = ext(n).is_some_and(|t| t.launch);
            continue;
        }
        ticks += path.ticks[n];
        if ext(n).is_some_and(|t| t.launch) {
            if ticks > 60 {
                return false;
            }
            ticks = 0;
        }
        match path.state[n] {
            1 => match kind(n) {
                Some(5) => return true,
                Some(8 | 9) => return false,
                _ => {}
            },
            2 if path.flags[n] & 0x04 == 0 => return false,
            2 => aloft = true,
            4 => return false,
            _ => {}
        }
        if aloft && path.flags[n] & 0x04 == 0 {
            return n + 1 < path.pos.len() && path.state[n + 1] == 1 && kind(n + 1) == Some(5);
        }
        if ticks > 600 {
            return false;
        }
    }
    false
}

/// A point on a path: segment `node` -> `node + 1` at `frac`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub node: usize,
    pub frac: f32,
}

/// What a driver reads off a sample: its point, step, the board's and skater's orientations and the corridor's
/// half-widths (left, right; 0.02 m).
#[derive(Clone, Copy, Debug)]
struct Sampled {
    pos: Vec3,
    step: Vec3,
    board: Quat,
    skater: Quat,
    widths: [u8; 2],
}

pub(crate) struct Driver {
    path: usize,
    at: Sample,
    /// +484, furthest node reached.
    furthest: usize,
    prev: Option<Vec3>,
    /// +584
    off_frames: u32,
    wiped_frames: u32,
    /// The follow lesson's rubber band (mode 23).
    pub band: bool,
    rng: u32,
    /// Skate 2's scorable rows by trick index (None: no row) and the rider's profile, from StartPath.
    pub tricks: Vec<Option<Trick>>,
    pub profile: Profile,
    t: Tricks,
    /// The trick table's rows: Skate 2's 269 (0x820614c8), a Skate 3 leader's 332 ([`Driver::skate3`]).
    limit: i32,
    /// The follow band's weight on the speed target and the event scan: Skate 2's 0.25 (0x823fd8e0), a Skate 3
    /// leader's 0.125.
    gain: f32,
    /// A Skate 3 leader picks his next path by Skate 3's rule ([`Driver::reselect`]); Skate 2's untraced 2.5 m rule
    /// otherwise.
    skate3: bool,
    /// A Skate 3 leader's takeoff stance (ctrl+0x39F): set at each takeoff when his facing is against the recording's
    /// (0x8246A844..0x8246A874); his air turn then aims at the recording turned half round (0x8246B370..0x8246B3E0).
    flip: bool,
    /// A Skate 3 leader's board toggle (ctrl+0x18, 0x824712E0): the state the sample wants (1 off the board, 2 on it,
    /// 0 none yet) and the frames since the last toggle.
    toggle: (u8, u32),
    /// A Skate 3 leader's ObstacleAvoider and stuck recovery (skate3_avoider, 1108d P10r), what his avoider sees this
    /// frame (follow_run fills it) and how his recovery last read him.
    avoid: crate::skate3_avoider::Avoider,
    pub recovery: crate::skate3_avoider::Recovery,
    pub obstacles: Vec<crate::skate3_avoider::Obstacle>,
    last: Option<crate::skate3_avoider::Lead>,
    /// A Skate 3 leader's node (ctrl+0x330: 0x82455BB0 each frame, at least his sample's).
    tracked: usize,
    /// ctrl+0x20..0x50 with +0x3AC: the held transform (0x8246DD40); ctrl+0x39A as last read.
    held: Option<[[f32; 4]; 4]>,
    on_foot: bool,
    /// 0x8246F6E8's ctrl+0x3A6: his path starts again where he stands, each frame until his teleport has landed.
    rejoin: bool,
    /// A Skate 3 leader's corridor at his sample (0x8246CCC8, each nav frame): his distance from it (ctrl+0x33C),
    /// inside it (+0x3A4), within 0.6 of the narrowest of it and the next 4 nodes' (+0x364, +0x3B0); and his avoider's
    /// aim this frame (+0x3A5, 0x82464E30).
    corridor: (f32, bool, bool),
    aimed: bool,
}

/// The trick half's state by AIController offset; reset (0x823f6210) on StartPath, a branch pick and a path's end.
struct Tricks {
    /// +500: the category in progress, 0 none.
    action: i32,
    /// +504: a manual's value (0x823f6828).
    manual: f32,
    /// +508: the last start node taken.
    last_event: i32,
    /// +512 / +516 / +528 / +532: the next start within 60 frames, the frames to it, its category and trick.
    next: i32,
    next_frames: i32,
    next_cat: i32,
    next_trick: i32,
    /// +520 / +524: AnticMag, AnticAngle.
    antic: (f32, f32),
    /// +536: the trick performed, -1 none.
    current: i32,
    /// +612: frames since its start.
    frames: i32,
    /// +620: locked onto the path (0x823fb9b8).
    locked: bool,
    /// +623: a start lies ahead; +624: an ollie or flip.
    upcoming: bool,
    next_flip: bool,
    /// +625: this trick started early; +626: start the next one now (its lead).
    early: bool,
    start_early: bool,
    /// +632: airborne; +608: frames since the last landing.
    air: bool,
    since_land: u32,
    /// +639: a variant popped as its +8 row, held until it scores.
    hold: bool,
    /// +156 / +488: the event scan's node, this frame and last (0x823fbab8).
    scan: usize,
    scan_prev: usize,
}

impl Default for Tricks {
    fn default() -> Self {
        Self {
            action: 0,
            manual: 0.,
            last_event: -1,
            next: -1,
            next_frames: 0,
            next_cat: 0,
            next_trick: -1,
            antic: (0., 0.),
            current: -1,
            frames: 0,
            locked: false,
            upcoming: false,
            next_flip: false,
            early: false,
            start_early: false,
            air: false,
            since_land: 7200,
            hold: false,
            scan: 0,
            scan_prev: 0,
        }
    }
}

const DEG: f32 = std::f32::consts::PI / 180.;

impl Driver {
    pub(crate) fn new(path: usize) -> Self {
        Self {
            path,
            at: Sample { node: 0, frac: 0. },
            furthest: 0,
            prev: None,
            off_frames: 0,
            wiped_frames: 0,
            band: false,
            // ponytail: retail draws from the global RNG it shares with audio (research4: any uniform RNG is faithful).
            rng: 0x9E37_79B9 ^ (path as u32).wrapping_mul(0x85EB_CA6B),
            tricks: Vec::new(),
            profile: Profile::default(),
            t: Tricks::default(),
            limit: SKATE2_TRICKS,
            gain: 0.25,
            skate3: false,
            flip: false,
            toggle: (0, 0),
            avoid: Default::default(),
            recovery: Default::default(),
            obstacles: Vec::new(),
            last: None,
            tracked: 0,
            rejoin: false,
            held: None,
            on_foot: false,
            corridor: (0., false, false),
            aimed: false,
        }
    }
    /// A Skate 3 leader's StartPath (stage 1 Task 31, AI.StartPath 0x8284a708): his path picked where he stands
    /// ([`Driver::reselect`]); Skate 3's EScorableID rows (TU3 0x820862A8, 332), each a scorable one with no recipe (the
    /// career export carries none); the follow band (mode 0x17, 0x8246f300) weighted 0.125 (0x82470830; INFERRED: the
    /// event scan's stretch too, as Skate 2 weighs both alike). Not put onto the path: Skate 3's pick takes the path
    /// starting near him or the nearest one (ai_runtime 2) and no StartPath move was traced. None: no path to pick.
    pub(crate) fn skate3(paths: &[Path], body: &Body, player: Option<&Player>) -> Option<Self> {
        let rows = crate::skate3_paths::TRICK_COUNT;
        let mut d = Self { band: true, tricks: vec![Some(Trick::default()); rows], limit: rows as i32, gain: crate::skate3_paths::BAND_GAIN, skate3: true, ..Self::new(0) };
        d.path = d.reselect(paths, body.position, body, &[], player)?;
        // StartPath 0x824689C0: his node is the path's nearest to him (0x82455108).
        d.tracked = crate::skate3_avoider::global_nearest(&paths[d.path], body.position).unwrap_or(0);
        d.at = Sample { node: d.tracked, frac: 0. };
        Some(d)
    }
    /// Skate 3's path pick from `at` (0x8246c7f8; the AI at StartPath, a path's last node at its end 0x8246d3c0): the
    /// candidates of [`crate::skate3_paths::candidates`]; one is taken, several go to the score from their first node
    /// (0x8246c1c8: the lowest, strict `<`, so ties go to the earliest). The score is [`score`] (0x823f9850, the same
    /// terms as Skate 3's 0x8246c230, ai_runtime 2) without the skill term: every FTL path's +0x50 is 0, so it adds the
    /// same to each. INFERRED: the player-distance term on (brain+0x9c is not traced, ai_runtime O2). None when every
    /// candidate is rejected.
    fn reselect(&mut self, paths: &[Path], at: Vec3, body: &Body, others: &[(usize, usize)], player: Option<&Player>) -> Option<usize> {
        let found = crate::skate3_paths::candidates(paths, at);
        if found.len() < 2 {
            return found.first().copied();
        }
        let mut best: Option<(u32, usize)> = None;
        for p in found {
            let rand = (((self.next_rand() % 100_000) as f32) * 1e-5 * 400.) as u32;
            if let Some(s) = score(paths, p, 0, body, others, player, rand)
                && best.is_none_or(|b| s < b.0)
            {
                best = Some((s, p));
            }
        }
        best.map(|b| b.1)
    }
    /// The frame head's pick from where he stands (0x8246c7f8): with a path near him (Skate 3's pick, [`Self::reselect`])
    /// he restarts on it (0x82468AC8) at its node nearest him (0x82455108, the candidate's own), the trick state reset
    /// as at a path's end (0x823f6210, INFERRED); with none, nothing changes.
    fn restart(&mut self, paths: &[Path], body: &Body, others: &[(usize, usize)], player: Option<&Player>) {
        let Some(p) = self.reselect(paths, body.position, body, others, player) else { return };
        self.path = p;
        self.tracked = crate::skate3_avoider::global_nearest(&paths[p], body.position).unwrap_or(0);
        self.at = Sample { node: self.tracked, frac: 0. };
        self.recovery.repath();
        self.t = Tricks::default();
    }
    /// 0x82468C10 as the driver keeps it: the recovery's whole reset with ctrl+0x60 (his last position) cleared.
    fn whole_reset(&mut self) {
        self.recovery.reset();
        self.prev = None;
    }
    /// 0x824712E0: toward the state `toggle.0` wants (1 off the board, 2 on it), at most every 5 frames; its frame count
    /// runs every frame.
    fn toggle_board(&mut self, body: &Body, out: &mut Step) {
        let (want, frames) = self.toggle;
        if frames > 4 && ((want == 1 && !body.off_board) || (want == 2 && body.off_board)) {
            out.intents.extend([("NewToggleOffBoardState", 1.), ("ToggleOffBoardState", 1.)]);
            self.toggle.1 = 0;
        }
        self.toggle.1 += 1;
    }
    /// A Skate 3 leader held (0x824701F8's second branch: ctrl+0x378 > 0, not bailing): his board toggle toward his
    /// node's off-board flag (0x824712E0); on the hold's last frame, on that node (within 0.05 m across the ground,
    /// 0.01 m at node 0) of an on-board node, his board's velocity set to 0.75 of the recording there (0x824704B0..6C4,
    /// through 0x82C04168; offline, and the driver is not stepped while AI.PinAI holds him).
    /// 0x8246DD40: his deck frame (0x82592A00), taken once (ctrl+0x3AC) and again when his deck is over 3 m from it.
    fn held_transform(&mut self, body: &Body) -> [[f32; 4]; 4] {
        let deck = body.deck;
        let far = |h: &[[f32; 4]; 4]| (0..3).map(|i| (h[3][i] - deck[3][i]).powi(2)).sum::<f32>() > 9.;
        if self.held.as_ref().is_none_or(far) {
            self.held = Some(deck);
        }
        self.held.unwrap_or(deck)
    }

    /// 0x824702AC (bailing or held, before the hold's launch): the held transform, vectors 4-7 zero; flags 0xF0000000
    /// on his board, 0x02000000 off it (ctrl+0x39A).
    fn hold_record(&mut self, body: &Body) -> ExternalPhysicsInput {
        let held = self.held_transform(body);
        record(held, [0.; 4], if body.foot_landed { 1 << 25 } else { 0xF000_0000 })
    }

    /// 0x8246DB50 at his frame body's end (pinned, his driver is not run): bit 25 on foot (ctrl+0x39A); S_max's launch
    /// trajectory (0x8246DA18, [`launch_trajectory`]); then on foot only with his timed tracking on the ground
    /// (ctrl+0x398, not airborne: [ctrl+0x14]...+8 +0x1B6) past his path's node 3 (ctrl+0x3A9), not skitching (state
    /// 104) (0x8246DBFC..DD04; on foot outside his corridor more than ai_skater Hash_996C5D6672352742, 1.0 m, from his
    /// sample his tracking stops and his trick action clears, +0x398 / +0x340), always on the board, 0x8246DE38: S_max's
    /// board frame (0x82453AD0; rows 0 and 2 negated on a flipped node, 0x82453A58, and when his own At is against it,
    /// 0x8246DEC0), its position, its step x 60 held to 99.9 and paced as 0x82470830 paces it. On foot (0x8246E0F0..
    /// E21C) flags bit 31, and with A = no hippyjump (scoring output +0x393C) and no avoider aim (+0x3A5), B = A and not
    /// off his line (+0x3B1, 0x8246AA00: no aim, action not 9, not within his corridor's 0.6, over 0.4 m from it), C =
    /// not within 0.6 or action 9 (+0x3B0, +0x340): bit 30 A and C, 29 B and C, 28 B. On the board more than 10 m from
    /// his sample (ctrl+0x33C, brain+0x9C 0) his held transform at rest; flags 0xF0000000. The samples are retail's
    /// (skate3_sample, 0x82454DB0).
    fn path_record(&mut self, path: &Path, body: &Body, rb: f32) -> ExternalPhysicsInput {
        let s_max = self.recovery.s_max().unwrap_or(self.at);
        let s = crate::skate3_sample::sample(path, s_max);
        let mut rec = record([[0.; 4]; 4], [0.; 4], if body.foot_landed { 1 << 25 } else { 0 });
        launch_trajectory(path, s_max.node, s.ext, &mut rec);
        let (dist, inside, narrow) = self.corridor;
        let mut held = self.recovery.timed && !body.airborne;
        if body.foot_landed && held && !inside && dist > 1. {
            (self.recovery.timed, held, self.t.action) = (false, false, 0);
        }
        if body.foot_landed && !(held && self.recovery.past3 && !body.skitching) {
            return rec;
        }
        let q = s.board();
        let (mut right, up, mut at) = (q * Vec3::X, q * Vec3::Y, q * Vec3::Z);
        if s.flags & 0x01 != 0 {
            (right, at) = (-right, -at);
        }
        if at.dot(body.facing) < 0. {
            (right, at) = (-right, -at);
        }
        let mut v = s.step * 60.;
        let mut speed = v.length();
        if speed > 99.9 {
            v *= 99.9 / speed;
            speed = 99.9;
        }
        if speed > 0.001 {
            let banded = speed + self.gain * speed * rb;
            let paced = self.avoid.speed(banded, self.recovery.mode == 4);
            if (banded - speed).abs() > 0.01 || paced != banded {
                v *= paced.min(99.9) / speed;
            }
        }
        let row = |v: Vec3, w: f32| [v.x, v.y, v.z, w].map(f32::to_bits);
        rec.vectors[..5].copy_from_slice(&[row(right, 0.), row(up, 0.), row(at, 0.), row(s.pos, 1.), row(v, 0.)]);
        if body.foot_landed {
            let a = !body.hippyjump && !self.aimed;
            let off_line = !self.aimed && self.t.action != 9 && !narrow && dist > 0.4;
            let (b, c) = (a && !off_line, !narrow || self.t.action == 9);
            rec.flags |= 1 << 31 | u32::from(a && c) << 30 | u32::from(b && c) << 29 | u32::from(b) << 28;
            return rec;
        }
        if body.position.distance(crate::skate3_sample::sample(path, self.at).pos) > 10. {
            let deck = self.held_transform(body);
            for (i, r) in deck.iter().enumerate() {
                rec.vectors[i] = r.map(f32::to_bits);
            }
            rec.vectors[4] = [0; 4];
        }
        rec.flags |= 0xF000_0000;
        rec
    }

    /// His sample at `s`: a Skate 3 leader's is retail's (skate3_sample, 0x82459D08: the Hermite, the packed
    /// quaternions, the widths a byte apart); a Skate 2 rider's the lerp / slerp and the node's widths it always took
    /// (Skate 2's own sampler is not traced).
    fn sampled(&self, path: &Path, s: Sample) -> Sampled {
        if self.skate3 {
            let p = crate::skate3_sample::sample(path, s);
            return Sampled { pos: p.pos, step: p.step, board: p.board(), skater: p.skater(), widths: p.widths };
        }
        let q = |v: &[[f32; 4]]| Quat::from_array(slerp4(v, s));
        let widths = path.widths[s.node.min(path.widths.len() - 1)];
        Sampled { pos: point(path, s), step: Vec3::from_array(lerp3(&path.step, s)), board: q(&path.board), skater: q(&path.skater), widths }
    }

    fn held_frame(&mut self, path: &Path, body: &Body, out: &mut Step) {
        let n = self.tracked.min(path.pos.len() - 1);
        let on_foot = path.flags[n] & 0x08 != 0;
        self.toggle.0 = if on_foot { 1 } else { 2 };
        self.toggle_board(body, out);
        if self.recovery.hold == 1 && !on_foot {
            let d = Vec3::from_array(path.pos[n]) - body.position;
            let r = if n == 0 { 0.01 } else { 0.05 };
            if d.x * d.x + d.z * d.z < r * r {
                out.launch = Some(Vec3::from_array(path.step[n]) * 60. * 0.75);
            }
        }
    }
    pub(crate) fn path(&self) -> usize {
        self.path
    }
    /// His node: a Skate 3 leader's ctrl+0x330, a Skate 2 rider's sample's.
    pub(crate) fn node(&self) -> usize {
        if self.skate3 { self.tracked } else { self.at.node }
    }
    /// The teleport onto node 0 of this driver's path, facing along it (StartPath).
    pub(crate) fn start(&mut self, paths: &[Path]) -> [[f32; 4]; 4] {
        self.at = Sample { node: 0, frac: 0. };
        self.furthest = 0;
        self.prev = None;
        place(&paths[self.path], 0)
    }

    pub(crate) fn step(&mut self, paths: &[Path], body: Body, others: &[(usize, usize)], player: Option<&Player>) -> Step {
        let mut out = self.frame(paths, body, others, player);
        // 0x8246DB50 at his frame body's end; the hold's record is already in.
        if self.skate3 && out.record.is_none() {
            let rb = match player {
                Some(player) if self.band => band(&body, player),
                _ => 0.,
            };
            out.record = Some(self.path_record(&paths[self.path], &body, rb));
        }
        // A Skate 3 leader's frame end (0x8246FE38): the hand-off his recovery asked for, his navmesh controller sent to
        // that node; until it is ported (P10r-NAV) its activate fails, as retail's does without a route, and he stays.
        if self.skate3
            && out.reposition.is_none()
            && let Some(lead) = self.last
        {
            self.recovery.tail(&paths[self.path], &lead, &self.avoid);
        }
        out
    }

    fn frame(&mut self, paths: &[Path], body: Body, others: &[(usize, usize)], player: Option<&Player>) -> Step {
        let mut out = Step::default();
        // A Skate 3 leader's frame head (0x8246F6E8): a teleport of his still pending (actor+0x770 bit 29: a script's, a
        // bail reset's) resets him whole (vtable slot 3, 0x82468D70) and, until it has landed (bit 29 and the
        // blackboard's +0x3D clear), his path starts again where he stands (0x8246c7f8). INFERRED: his controller's own
        // (0x8246E558, which sets his node itself) land before his next frame head, as the engine's rider lands them.
        if self.skate3 {
            // 0x824660A0 (his actor phase, before this frame): back on his board he forgets the held transform.
            if self.on_foot && !body.foot_landed {
                self.held = None;
            }
            self.on_foot = body.foot_landed;
            if body.teleport {
                self.whole_reset();
                self.rejoin = true;
            }
            if self.rejoin {
                self.restart(paths, &body, others, player);
                self.rejoin = body.teleport || body.landing;
            }
            self.recovery.tick();
            // His bail and hold (0x8246EF78); 0x824701F8 runs his frame body only with neither.
            let path = &paths[self.path];
            let act = self.recovery.bail(path, self.tracked, body.bailing, body.reset_in, body.aloft && body.foot_landed);
            out.brace = act.brace;
            if let Some(n) = act.place {
                // 0x8246E558: Teleport with no ground probe, on foot onto a 0x08 node; the whole reset (ctrl+0x60, his
                // last position, with it); ctrl+0x330 = the node.
                self.prev = None;
                (self.at, self.tracked) = (Sample { node: n, frac: 0. }, n);
                out.reposition = Some(place(path, n));
                out.placed = Some(path.flags[n] & 0x08 == 0);
            }
            if self.recovery.bailing || self.recovery.hold > 0 {
                out.record = Some(self.hold_record(&body));
                if !self.recovery.bailing {
                    self.held_frame(path, &body, &mut out);
                }
                return out;
            }
        }
        let path = &paths[self.path];
        // Speed (0x823f9210).
        let moved = self.prev.map(|p| body.position - p).filter(|d| d.abs().max_element() > 1.192_092_9e-7);
        let vel = moved.map_or(body.velocity, |d| d * 60.);
        self.prev = Some(body.position);
        let mut speed = vel.length();
        if speed > 0.01 && body.forward.dot(vel) < 0. {
            speed = -speed;
        }
        // A Skate 3 leader's board toggle at the frame's head (0x8246FB04 -> 0x824712E0): toward the state the last
        // frame's sample wanted, at most every 5 frames; its frame count runs every frame.
        if self.skate3 {
            self.toggle_board(&body, &mut out);
        }
        // A Skate 3 leader's recovery switch on last frame's mode (0x8246FB5C -> 0x8246F818): the re-sync, the bail,
        // the node + 2 reposition. On the board on the ground or settled off it (0x82468070; INFERRED: the board's
        // transitions and the off-board +0x134 / +0x135 are not in the engine's body).
        let controllable = body.off_board || !body.airborne;
        let lead = |node: usize| crate::skate3_avoider::Lead {
            pos: body.position,
            node,
            speed,
            pinned: false,
            controllable,
            airborne: body.airborne,
            online: false,
        };
        if self.skate3 {
            let act = self.recovery.head(path, &lead(self.tracked));
            if act.bail {
                out.intents.push(("WipeOutRequest", 1.));
            }
            if let Some(k) = act.resync {
                (self.at, self.t, self.toggle, self.tracked) = (Sample { node: k, frac: 0. }, Tricks::default(), (0, 0), k);
            }
            if let Some(n) = act.place {
                // 0x8246E558: the whole reset (ctrl+0x60 with it), his Teleport with no ground probe, on foot onto a 0x08
                // node, then ctrl+0x330 = the node.
                self.prev = None;
                (self.at, self.tracked) = (Sample { node: n, frac: 0. }, n);
                out.reposition = Some(place(path, n));
                out.placed = Some(path.flags[n] & 0x08 == 0);
                return out;
            }
        }
        // A Skate 2 rider's nearest point (0x823e8608 from max(node - 3, 0); UNTRACED: the search's far end, 12
        // nodes). A Skate 3 leader's node: the nearest node point at most 4 on (0x8246D3C0 -> 0x82455BB0).
        let old = if self.skate3 { self.tracked } else { self.at.node };
        if self.skate3 {
            self.tracked = crate::skate3_avoider::window_nearest(path, body.position, old, 4).unwrap_or(old);
        } else {
            self.at = nearest(path, body.position, old.saturating_sub(3), old + 12);
        }
        let node = if self.skate3 { self.tracked } else { self.at.node };
        let node_moved = node != old;
        let mut repicked = false;
        self.furthest = self.furthest.max(node);
        // UNTRACED rule (Skate 2): at a recording's end, the path that starts within 2.5 m of it (follow chains, photo
        // loops). A Skate 3 leader picks by Skate 3's rule from the path's last node (0x8246d3c0 -> 0x8246c7f8), at
        // 0x8246D3C0's end ([`crate::skate3_avoider::Recovery::at_end`]).
        let at_end = if self.skate3 { self.recovery.at_end(path, node) } else { node + 1 >= path.pos.len() };
        if at_end {
            let end = Vec3::from_array(path.pos[path.pos.len() - 1]);
            // A route that ends on foot ends in FTLEndVolume, where AI.PinAI holds him (OS L562-564): retail never
            // takes the pick's fallback there (research-1108e Q2: path 10's own start, 118 m back through buildings).
            let ends_on_foot = path.flags.last().is_some_and(|f| f & 0x08 != 0);
            let next = if self.skate3 && ends_on_foot {
                None
            } else if self.skate3 {
                self.reselect(paths, end, &body, others, player)
            } else {
                (0..paths.len())
                    .map(|i| (i, end.distance(Vec3::from_array(paths[i].pos[0]))))
                    .filter(|&(_, d)| d < 2.5)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            };
            if let Some(next) = next {
                repicked = true;
                self.path = next;
                // A Skate 3 leader goes on from the new path's node nearest him (0x824689C0 -> 0x82455108), its
                // tracking restarted (0x82468AC8).
                let start = if self.skate3 { crate::skate3_avoider::global_nearest(&paths[next], body.position).unwrap_or(0) } else { 0 };
                self.at = Sample { node: start, frac: 0. };
                if self.skate3 {
                    self.tracked = start;
                    self.recovery.repath();
                }
                self.furthest = 0;
                // INFERRED: the reset StartPath and a branch pick run (0x823f6210).
                self.t = Tricks::default();
            }
        } else if node_moved {
            self.branch(paths, &body, others, player);
        }
        let path = &paths[self.path];
        // A Skate 3 leader's sample is his progress point (0x8246C930: the projection at his node, S_max's lead, the
        // stuck test), which his node follows forward (0x8246CC60); his targets run from it (0x8246D5F8..).
        if self.skate3 {
            self.at = self.recovery.nav(path, &lead(self.tracked), node_moved, repicked);
            self.tracked = self.tracked.max(self.at.node);
        }
        let cur = self.sampled(path, self.at);
        let here = cur.pos;
        // 0x8246FD04: the next toggle's want: off the board (1) on the recording's off-board nodes (flag 0x08; the
        // sample's nearer node, as its other flags), on it (2) elsewhere.
        if self.skate3 {
            let node = if self.at.frac < 0.5 { self.at.node } else { (self.at.node + 1).min(path.flags.len() - 1) };
            self.toggle.0 = if path.flags[node] & 0x08 != 0 { 1 } else { 2 };
        }
        let s2 = advance(path, self.at, 2.);
        let s30 = advance(path, self.at, 30.);
        let s45 = advance(path, self.at, 45.);
        // Corridor (0x823fa4a0).
        let dist = body.position.distance(here);
        let dir = cur.step.normalize_or_zero();
        let side = (body.position - here).dot(dir.cross(Vec3::Y));
        let width = cur.widths[if side < 0. { 0 } else { 1 }] as f32 * 0.02;
        if dist < width || dist <= 1e-4 {
            self.off_frames = 0;
        } else {
            self.off_frames += 1;
        }
        // A Skate 3 leader's corridor (0x8246CCC8, from S_cur): inside it (ctrl+0x3A4), and within 0.6 of the narrowest of
        // it and the next 4 nodes' same-side widths (+0x364: 999 under 1e-4 m, +0x3B0).
        if self.skate3 {
            let i = if side < 0. { 0 } else { 1 };
            let narrowest = (self.at.node + 1..(self.at.node + 5).min(path.widths.len())).fold(width, |w, n| w.min(path.widths[n][i] as f32 * 0.02));
            let off = if dist <= 1e-4 {
                0.
            } else if width <= 1e-4 {
                f32::MAX
            } else if narrowest > 1e-4 {
                dist / narrowest
            } else {
                999.
            };
            let inside = dist <= 1e-4 || dist < width;
            self.corridor = (dist, inside, inside && off < 0.6);
        }
        // A Skate 3 leader's nav frame (0x8246D560): his recovery's progress test and stuck detector, then his
        // avoider and what its states do (skate3_avoider).
        let mut walk = false;
        let mut aim = None;
        if self.skate3 {
            let rb = match player {
                Some(player) if self.band => band(&body, player),
                _ => 0.,
            };
            // 0x8246E3B8: his timed point a frame on at the pace 0x82470830 sets (the band, then the avoider).
            let rec = self.sampled(path, self.recovery.s_cur.unwrap_or(self.at)).step.length() * 60.;
            let banded = rec + self.gain * rec * rb;
            let paced = self.avoid.speed(banded, self.recovery.mode == 4);
            let pace = if rec > 0.001 && ((banded - rec).abs() > 0.01 || paced != banded) { paced / rec } else { 1. };
            let lead = lead(self.tracked);
            self.recovery.timing(path, dist < width, dist, pace);
            let ai = crate::skate3_avoider::Ai {
                pos: body.position,
                vel,
                forward: body.forward,
                up: body.up,
                node: self.tracked,
                lateral: if width > 0. { (if side < 0. { -dist } else { dist }) / width } else { f32::MAX },
                timed: self.recovery.timed,
                recorded: self.sampled(path, s2).step.length() * 60.,
                pop_ahead: self.t.upcoming && self.t.next_flip,
                held: body.wiping_out,
            };
            self.avoid.frame(path, &ai, &self.obstacles, false);
            let act = self.recovery.avoid(path, &lead, &self.avoid);
            if act.bail {
                out.intents.push(("WipeOutRequest", 1.));
            }
            walk = act.walk;
            aim = self.avoid.aim(path, advance(path, self.at, 15.), s45);
            self.aimed = aim.is_some();
            if !body.airborne {
                if (self.avoid.halts() && matches!(self.t.action, 4 | 8)) || matches!(self.avoid.state, 4 | 5) {
                    self.t.action = 0;
                }
                // 0x8246FC94: skitching the car ahead, he stays on the board (+0x3AE).
                if self.avoid.state == 4 {
                    out.intents.push(("GrabWorld", 1.));
                }
            }
            // 0x82470120 (mode 4) wants him off the board; GrabWorld keeps him on it (0x8246FD04).
            if walk {
                self.toggle.0 = 1;
            } else if self.avoid.state == 4 && !body.airborne {
                self.toggle.0 = 2;
            }
            self.last = Some(lead);
        }
        // States 4 and 5 on the ground skip the trick lookahead (0x8246D9D8).
        let plan = !(self.skate3 && !body.airborne && matches!(self.avoid.state, 4 | 5));
        // Watchdog: reposition at the furthest node (0x823f4568). Skate 2's riders only: a Skate 3 leader's controller
        // has none (his recovery is the ObstacleAvoider's, P10r; 1108d).
        if !self.skate3 && self.off_frames > 420 {
            self.off_frames = 0;
            self.at = Sample { node: self.furthest, frac: 0. };
            out.reposition = Some(place(path, self.furthest));
            return out;
        }
        // INFERRED: a wipeout resets onto the path after 2.0 s (Skate 2's riders only; a Skate 3 leader's has none).
        self.wiped_frames = if body.wiping_out { self.wiped_frames + 1 } else { 0 };
        if !self.skate3 && self.wiped_frames > 120 {
            self.wiped_frames = 0;
            self.at = Sample { node: self.furthest, frac: 0. };
            out.reposition = Some(place(path, self.furthest));
            return out;
        }
        // The trick half's bookkeeping (round2 T5 tricks).
        let rb = match player {
            Some(player) if self.band => band(&body, player),
            _ => 0.,
        };
        let t = &mut self.t;
        // Lock (0x823fb9b8): once past the path's first point, in its corridor (+636) or within 0.5 m.
        if !t.locked && (self.at.node > 0 || self.at.frac > 1e-4) && (dist < width || dist < 0.5) {
            (t.scan, t.locked) = (self.at.node, true);
        }
        // Event scan (0x823fbab8): a frame ahead, stretched by the band (0x823fd8e0: 0.25 x speed x band, a Skate 3
        // leader's 0.125; its 0.3 x speed x Influence+52 term INFERRED 0).
        t.scan_prev = t.scan;
        let v = speed.abs();
        let adjust = self.gain * v * rb;
        let ahead = if v > 0.001 && adjust.abs() > 0.01 { (v + adjust) / v } else { 1. };
        t.scan = if ahead > 1e-5 { advance(path, self.at, ahead).node } else { self.at.node };
        // Lookahead (0x823f6688): the next start within 60 frames, within 3 m of the path.
        if !plan {
        } else if dist > 3. {
            t.upcoming = false;
        } else if let Some((n, frames)) = next_start(path, self.at, 60) {
            let trick = trick_at(path, n);
            (t.upcoming, t.next, t.next_frames, t.next_trick, t.next_cat) = (true, n as i32, frames, trick, category_in(trick, self.limit));
            t.next_flip = matches!(t.next_cat, 1 | 2);
            // Path mode < 2 (RETAIL: every tutorial rider is mode 1, see flip()): pi for an N... trick.
            t.antic = match (t.next_flip, is_nollie_in(trick, self.limit)) {
                (true, true) => (1., std::f32::consts::PI),
                (true, false) => (1., 0.),
                _ => (0., 0.),
            };
        } else {
            (t.next, t.start_early, t.upcoming) = (-1, false, false);
        }
        // Air tracking (0x823f7bd8): a landing ends a grab or flip (classes 2-4 bar coffin, 60) and the hold.
        // Not ported: its bail roll (0x823ef058 -> WipeOutRequest).
        let landed = t.air && !body.airborne;
        let took_off = !t.air && body.airborne;
        t.air = body.airborne;
        t.since_land = if landed { 0 } else { t.since_land + 1 };
        if landed {
            if valid_in(t.current, self.limit) && matches!(IDENTIFIERS[t.current as usize].1, 2..=4) && t.current != 60 {
                t.current = -1;
            }
            t.hold = false;
        }
        // A Skate 3 leader's takeoff stance (0x8246A844..0x8246A874): his facing against the recording's skater (0x82453B70
        // on the driver's sample; INFERRED: ours, `at`) turns his air turn's target half round until his next takeoff.
        if self.skate3 && took_off {
            let recorded = self.sampled(path, self.at).skater * Vec3::Z;
            self.flip = body.facing.dot(recorded) < 0.;
        }
        // Off the board (0x8246FD4C..0x8246FE10): no push, brake, event scan or board turn; the on-foot move and turn.
        if self.skate3 && body.off_board {
            // Mode 4 runs (0x82470184): full stick and sprint up a way steeper than 45 degrees.
            let f = if walk && crate::skate3_avoider::slope(self.sampled(path, s30).pos, body.position) > 1. { 10. } else { 0. };
            on_foot(&mut out, path, &body, s2, s30, f);
            return out;
        }
        // Heading error (0x823f7ed0).
        let fwd = body.forward;
        let mut path_fwd = self.sampled(path, s2).board * Vec3::Z;
        if path_fwd.dot(fwd) < 0. {
            path_fwd = -path_fwd;
        }
        let a1 = signed_angle(fwd, path_fwd, body.up);
        // A Skate 3 leader's avoider moves his 45-frame point across the corridor (0x82464E30).
        let mut d = aim.unwrap_or_else(|| self.sampled(path, s45).pos) - body.position;
        d -= body.up * d.dot(body.up) / body.up.dot(body.up);
        let a2 = if d.length_squared() > 1e-5 { signed_angle(fwd, d, body.up) } else { a1 };
        let e = if dist < 1. { (a1 + a2) * 0.5 } else { a2 };
        if body.airborne {
            // Air turn (0x823fdf08): against the recording's skater facing, 2 deg dead zone, full at 10.
            let mut want = self.sampled(path, s2).skater * Vec3::Z;
            // Against his recording at takeoff, a Skate 3 leader aims at it turned half round (0x8246B370..0x8246B3E0:
            // the target's X and Z rows negated).
            if self.skate3 && self.flip {
                want = -want;
            }
            let a = signed_angle(body.facing, want, AIR_UP);
            let x = a.abs() - 2. * DEG;
            if x > 0. {
                turn(&mut out, (if a > 0. { -1. } else { 1. }) * (x / (8. * DEG)).min(1.), self.skate3);
            }
            // Mode 4 (0x82470120): the turn only.
            if walk {
                return out;
            }
            // BoardAdjust (0x823f8850): the board set for a manual ahead.
            let t = &self.t;
            if t.upcoming && t.action != 8 && t.next_cat == 8 {
                let v = manual_value(t.next_trick);
                out.intents.extend([("BoardAdjustAngle", if v > 0. { -2.677 } else { 0.257 }), ("BoardAdjustMag", v.abs())]);
            }
            // INFERRED: no push in the air (+630 clear).
            self.events(&mut out, path, &body, e, false);
            return out;
        }
        // Ground turn (0x823fddf0).
        let m = (e.abs() / (18. * DEG)).min(1.);
        turn(&mut out, if e > 0. { -m } else { m }, self.skate3);
        if walk {
            return out;
        }
        // Locomotion (0x823f8fa8).
        let at30 = self.sampled(path, s30);
        let mut vref = at30.step.length() * 60.;
        let p30 = at30.pos;
        let flat = Vec2::new(p30.x - here.x, p30.z - here.z).length();
        let slope = if flat > 0.001 { (p30.y - here.y) / flat } else { 0. };
        if dist > 2. {
            vref = vref.max(4.);
        }
        // A Skate 3 leader's avoider raises it (state 1) or caps it (state 2) (0x82470830).
        let target = self.avoid.speed(vref + self.gain * vref * rb, false);
        let mut pushed = false;
        if speed < target {
            let path_vel = self.sampled(path, self.at).step;
            // +646 (41 < off-path frames < 211) skips the push.
            let calm = !(42..211).contains(&self.off_frames);
            // trickSoon: 0.3 with a start under 40 frames ahead above 2 m/s; none during categories 4, 7, 10, 12.
            let t = &self.t;
            let mut k = if t.upcoming && t.next_frames < 40 && speed > 2. { 0.3 } else { 0.95 };
            if slope < -0.22 {
                k *= 0.3;
            }
            let tricking = matches!(t.action, 4 | 7 | 10 | 12);
            if !tricking && path_vel.dot(fwd) >= 0. && calm && speed < k * target && e.abs() < 40. * DEG {
                // UNTRACED: the push foot (0x823e6810 vf28 != vf12); always the left.
                out.intents.extend([("LeftPush", 1.), ("NewPush", 1.), ("Pushing", 1.)]);
                pushed = true;
            }
        } else if self.at.node >= 1 {
            let k = if slope > 0.22 { 0.3 * 0.4 } else { 0.3 };
            let s = speed * k;
            if s > target && e.abs() < 40. * DEG {
                out.intents.push((if self.t.action == 8 { "ManualBrake" } else { "Brake" }, ((s - target) / 0.1).min(1.)));
            }
        }
        self.events(&mut out, path, &body, e, pushed);
        out
    }

    /// Branch choice on a node change (0x823f97e0): entry 0 stays, then each link from the furthest node; lowest
    /// score wins, ties to the first, all rejected stays.
    fn branch(&mut self, paths: &[Path], body: &Body, others: &[(usize, usize)], player: Option<&Player>) {
        // 0x823f93f8: none in the air, during an ollie, flip or grind, or with an ollie or flip ahead (the previous
        // frame's lookahead: the branch runs before it).
        if body.airborne || matches!(self.t.action, 1 | 2 | 5) || (self.t.upcoming && self.t.next_flip) {
            return;
        }
        let path = &paths[self.path];
        // A Skate 3 leader's link record is his node's (0x8246BEE0 against ctrl+0x330).
        let (key, here) = if self.skate3 { (self.tracked, self.tracked) } else { (self.furthest, self.at.node) };
        let Some(record) = path.branches.iter().find(|b| b.node == key) else { return };
        let mut candidates = vec![(self.path, here)];
        candidates.extend(record.to.iter().filter_map(|l| Some((paths.iter().position(|p| p.name == l.path)?, l.node))));
        let mut best: Option<(u32, usize, usize)> = None;
        for (p, node) in candidates {
            let rand = (((self.next_rand() % 100_000) as f32) * 1e-5 * 400.) as u32;
            if let Some(s) = score(paths, p, node, body, others, player, rand)
                && best.is_none_or(|b| s < b.0)
            {
                best = Some((s, p, node));
            }
        }
        if let Some((_, p, node)) = best.filter(|b| b.1 != self.path || b.2 != here) {
            self.path = p;
            if self.skate3 {
                // 0x8246BEE0: the new path's node nearest him within its link node and the 3 before (0x82455BB0),
                // its tracking restarted (0x82468AC8).
                let from = node.saturating_sub(3);
                self.tracked = if node > from {
                    crate::skate3_avoider::window_nearest(&paths[p], body.position, from, node - from).unwrap_or(from)
                } else {
                    from
                };
                self.at = Sample { node: self.tracked, frac: 0. };
                self.recovery.repath();
            } else {
                self.at = nearest(&paths[p], body.position, node.saturating_sub(3), node + 12);
            }
            self.furthest = self.at.node;
            self.t = Tricks::default();
        }
    }

    /// Node events (0x823f77a0): the newest start or end node the scan passed since last frame (under 4 nodes on,
    /// under 2 from node 0), else the early start a lead asked for; then the action's signals and its frame count.
    fn events(&mut self, out: &mut Step, path: &Path, body: &Body, e: f32, pushed: bool) {
        let (scan, prev) = (self.t.scan, self.t.scan_prev);
        let d = scan as i32 - prev as i32;
        let mut hit = if d > 0 && ((prev > 0 && d < 4) || (prev == 0 && d < 2)) {
            (prev + 1..=scan).rev().find(|&n| n as i32 > self.t.last_event && matches!(path.state[n], 1 | 2))
        } else {
            None
        };
        if self.t.start_early && hit.is_none() {
            hit = usize::try_from(self.t.next).ok();
        }
        match hit.map(|n| (n, path.state[n])) {
            Some((n, 1)) => {
                self.t.frames = 0;
                self.t.early = std::mem::take(&mut self.t.start_early);
                self.t.last_event = n as i32;
                let trick = trick_at(path, n);
                let known = valid_in(trick, self.limit);
                self.t.action = category_in(trick, self.limit);
                let ok = match self.t.action {
                    1 | 2 => self.flip(out, path, n, trick),
                    // Without the profile's +400 these start with nothing to perform.
                    3 | 4 | 12 if !self.profile.grabs => true,
                    // 0x823f7388 (its own 0x823fdcc0 call for 12 writes what 0x823f6bf0 writes this frame).
                    3 | 4 | 5 | 7 | 10 | 12 | 13 => {
                        if known {
                            self.t.current = trick;
                        }
                        known
                    }
                    6 | 9 => known,
                    8 => {
                        if known {
                            self.t.manual = manual_value(trick);
                        }
                        known
                    }
                    // 0x823f76a0.
                    11 => {
                        if known {
                            out.intents.push(("Trick", 1.));
                            match trick {
                                4 => out.intents.push(("SlideFs180", 1.)),
                                5 => out.intents.push(("SlideBs180", 1.)),
                                _ => {}
                            }
                        }
                        known
                    }
                    _ => true,
                };
                if !ok {
                    (self.t.hold, self.t.action) = (false, 0);
                }
            }
            Some((_, 2)) => {
                (self.t.early, self.t.hold, self.t.action) = (false, false, 0);
            }
            _ => {}
        }
        self.signals(out, path, body, e, pushed);
        self.t.frames += 1;
    }

    /// The action's signals (0x823f6bf0): Antic for an ollie or flip ahead, Crouch where the recording crouched, a
    /// manual's value ahead (airborne or within 5 frames of landing), a lead's early start (+626), then by category.
    fn signals(&mut self, out: &mut Step, path: &Path, body: &Body, e: f32, pushed: bool) {
        let t = &self.t;
        let antic = t.upcoming && t.antic.0 > 0. && !pushed && e.abs() < std::f32::consts::FRAC_PI_4 && t.action != 8;
        if antic {
            out.intents.extend([("AnticMag", t.antic.0), ("AnticAngle", t.antic.1)]);
        }
        // The sample's flags (+100) are its nearer node's.
        let node = if self.at.frac < 0.5 { self.at.node } else { (self.at.node + 1).min(path.flags.len() - 1) };
        if path.flags[node] & 0x02 != 0 && !pushed && !antic && t.action == 0 {
            out.intents.push(("Crouch", 1.));
        }
        if t.upcoming {
            if (t.air || t.since_land < 5) && t.action != 8 && t.next_cat == 8 {
                out.intents.push(("Manual", manual_value(t.next_trick)));
            }
            let lead = self.row(t.next_trick).map_or(0, |r| r.lead);
            if !t.early && lead > 0 && t.next_frames < lead as i32 {
                self.t.start_early = true;
            }
        }
        match self.t.action {
            1 | 2 => self.hold(out, body),
            3 | 4 | 5 | 7 | 10 | 12 | 13 => self.recipe(out, self.t.current),
            6 => out.intents.push(("GrabWorld", 1.)),
            8 => out.intents.push(("Manual", self.t.manual)),
            9 if self.t.locked => out.intents.extend(if e < 0. {
                [("RightSlideStart", 1.), ("RightSlide", 0.4)]
            } else {
                [("LeftSlideStart", 1.), ("LeftSlide", 0.4)]
            }),
            _ => {}
        }
    }

    /// 0x823f6ad8: a variant popped as its +8 row holds (HoldPattern) until the skater scores it, bar a frame that
    /// writes Trick. INFERRED: the skater's trick list (+6320) is the port's published trick name.
    fn hold(&mut self, out: &mut Step, body: &Body) {
        if !self.t.hold {
            return;
        }
        if valid_in(self.t.current, self.limit) && body.trick == Some(encode(IDENTIFIERS[self.t.current as usize].0.as_bytes())) {
            self.t.hold = false;
        } else if !out.intents.iter().any(|(n, _)| *n == "Trick") {
            out.intents.push(("HoldPattern", 1.));
        }
    }

    /// 0x823fdcc0: the trick's recipe, each signal inside its frame window.
    fn recipe(&self, out: &mut Step, trick: i32) {
        let Some(row) = self.row(trick) else { return };
        for &(signal, value, from, to) in &row.recipe {
            if signal != 0 && self.t.frames >= from && (to < 0 || self.t.frames <= to) {
                out.intents.extend(SIGNALS.get(signal as usize).map(|&name| (name, value)));
            }
        }
    }

    /// An ollie or flip start (0x823f7528): a recorded variant (its +8 row another flip) pops nothing; mode 1 may vary
    /// the trick (0x823f70d8 -> 0x823f6f18), then 0x823f6938 pops it. Mode 1 is RETAIL for every tutorial rider: the
    /// mode (Influence+60) is 1 from 0x823f3fb4 and only rewritten by the Move task's 0x823b6590 from task+72, which
    /// is 1 (0x823ff088) unless StartPath runs under an active path filter (0x826dbf6c); the photo lessons never
    /// filter and Follow Slappy's tRoundPaths +800 = 1 leaves the filter off (0x824b50c8). Mode 0's 0x823f7448 pops
    /// the recorded trick (its chain loop returns its argument).
    fn flip(&mut self, out: &mut Step, path: &Path, n: usize, trick: i32) -> bool {
        let base = if valid_in(alt(trick), self.limit) { alt(trick) } else { trick };
        if base != trick && base != 128 {
            return true;
        }
        let trick = if vary_in(path, n, trick, self.limit) { self.pick(trick) } else { trick };
        if !valid_in(trick, self.limit) {
            return false;
        }
        self.trigger(out, trick);
        true
    }

    /// 0x823f6f18 for an ollie or flip: a weighted draw (0x823eede0) from the profile's list (the nollie list for an
    /// N... trick); the trick itself without a scorable row. UNTRACED: the global group check (0x82e57390),
    /// INFERRED to pass.
    fn pick(&mut self, trick: i32) -> i32 {
        let nollie = is_nollie_in(trick, self.limit);
        // ponytail: an empty list keeps the recorded trick (retail would read entry 0 of nothing).
        if self.row(trick).is_none() || (if nollie { &self.profile.nollie } else { &self.profile.regular }).is_empty() {
            return trick;
        }
        let r = (self.next_rand() & 0x7FFF) as f32 * 3.051_850_9e-5;
        let list = if nollie { &self.profile.nollie } else { &self.profile.regular };
        // 0x823eec28 keeps each weight times 1 / their f32 sum.
        let sum: f32 = list.iter().map(|e| e.1).sum();
        let scale = if sum > 0. { 1. / sum } else { 1. };
        let mut c = 0.;
        list.iter()
            .find(|e| {
                c += e.1 * scale;
                r < c
            })
            .unwrap_or(&list[0])
            .0
    }

    /// 0x823f6938: pop `trick` as its +8 row (a variant's plain flip, a late flip's ollie) when that row is scorable
    /// and its TrickType (its category) matches the action, ollie and flip counting as one.
    fn trigger(&mut self, out: &mut Step, trick: i32) {
        let base = if valid_in(alt(trick), self.limit) { alt(trick) } else { trick };
        let (cat, action) = (category_in(base, self.limit), self.t.action);
        if !valid_in(base, self.limit) || self.row(base).is_none() || (cat != action && !(matches!(cat, 1 | 2) && matches!(action, 1 | 2))) {
            return;
        }
        out.intents.extend([("Trick", 1.), (IDENTIFIERS[base as usize].0, 1.), ("GestureSpeed", 1.)]);
        if matches!(action, 1 | 2) {
            out.intents.extend([("TrickHeight", 1.), ("DontMirrorTrick", 1.)]);
        }
        (self.t.hold, self.t.current) = (base != trick && base != 128, trick);
    }

    fn row(&self, trick: i32) -> Option<&Trick> {
        self.tricks.get(usize::try_from(trick).ok()?)?.as_ref()
    }

    fn next_rand(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        self.rng
    }
}

/// Retail's branch score (0x823f9850); None = rejected.
pub(crate) fn score(
    paths: &[Path],
    path: usize,
    node: usize,
    body: &Body,
    others: &[(usize, usize)],
    player: Option<&Player>,
    rand_term: u32,
) -> Option<u32> {
    let p = &paths[path];
    let n1 = node + 1;
    if n1 >= p.pos.len() {
        return None;
    }
    let d = Vec3::from_array(p.pos[n1]) - body.position;
    // ponytail: retail measures from the board's raw At; Body::forward is negated riding fakie.
    let a = signed_angle(body.forward, d, body.up).abs();
    if a >= 0.872_664_63 {
        return None;
    }
    let mut score = (a * 572.9578) as u32;
    if node > 0 && (node - 1..=n1.min(p.pos.len() - 1)).any(|i| p.flags[i] & 0x04 != 0 || p.state[i] != 0) {
        return None;
    }
    let crowd = others.iter().filter(|&&(op, on)| op == path && on.abs_diff(node) <= 5).count() as u32;
    score += (crowd << 10) + rand_term;
    if let Some(player) = player {
        let md = (node..p.pos.len()).step_by(2).map(|i| Vec3::from_array(p.pos[i]).distance(player.position)).fold(f32::MAX, f32::min);
        score += ((md * 30.) as u32).min(1500);
    }
    if p.h44 & 7 == 7 {
        score += 1000;
    }
    Some(score)
}

/// The follow lesson's rubber band (0x823fca08, mode 23): the AI waits for a player behind and runs from one ahead.
/// INFERRED: mode 23 for Follow Slappy.
pub(crate) fn band(ai: &Body, player: &Player) -> f32 {
    if player.wiping_out {
        return -1.;
    }
    let dist = player.position.distance(ai.position);
    let rb = if dist > 5. { ((dist - 5.) / 10.).min(1.) } else { 0. };
    if (player.position - ai.position).dot(ai.forward) < 0. { -rb } else { rb }
}

/// The air turn's axis: world up. INFERRED: the deck's up (the ground turn's) turns over in a flip, which flipped the
/// air turn's sign mid-flip and spun the rider round (user 10-15 run12: P-Rod's nollie flips on fp_u3_tutorial02
/// path 1 landed him facing back up his path).
pub(crate) const AIR_UP: Vec3 = Vec3::Y;

/// Turn, BodySpin and KickTurn. A Skate 3 leader's ground and air turns write only these (0x8247112C / 40 / 58,
/// 0x82471290 / A4 / BC; research-1108e Q2 cause 1); Skate 2's riders keep PhysBodySpin (INFERRED there: it rides with
/// BodySpin, as Skate 3's listener pairs them).
pub(crate) fn turn(out: &mut Step, m: f32, skate3: bool) {
    out.intents.extend([("Turn", m), ("BodySpin", m), ("KickTurn", m)]);
    if !skate3 {
        out.intents.push(("PhysBodySpin", m));
    }
}

/// A Skate 3 leader off the board (1108d P10), through the AI's off-board input (vtable 0x822FBA10):
/// - the on-foot move 0x8246AE08: nothing while his 2-frame point (ctrl+0x90) is under 0.1 of ahead (the flat dot of his
///   facing and the way to it); else the recording's speed 30 frames ahead (ctrl+0x1F0 x 60) sets OB_Mag and
///   OB_MagHeld (0x82470D08, at most 1): x 0.25 x 0.94 under 4 m/s, else 1; OB_Sprint over 7 m/s;
/// - the off-board turn 0x8246B0C8: the flat signed angle from the way to his 30-frame point (ctrl+0x1E0) to his facing
///   (0x824536C8), full at 30 degrees (x 1.90986), sets OB_Steer and OB_MagHeld (0x82470D78): Turn's sign.
fn on_foot(out: &mut Step, path: &Path, body: &Body, s2: Sample, s30: Sample, f_in: f32) {
    let flat = |v: Vec3| Vec3::new(v.x, 0., v.z).normalize_or_zero();
    let facing = flat(body.facing);
    let (at2, at30) = (crate::skate3_sample::sample(path, s2), crate::skate3_sample::sample(path, s30));
    if facing.dot(flat(at2.pos - body.position)) >= 0.1 {
        let v = (at30.step.length() * 60.).max(f_in);
        let mag = if v < 4. { v * 0.25 * 0.94 } else { 1. };
        out.intents.extend([("OB_Mag", mag.min(1.)), ("OB_MagHeld", mag.min(1.))]);
        if v > 7. {
            out.intents.push(("OB_Sprint", 1.));
        }
    }
    let e = signed_angle(facing, flat(at30.pos - body.position), Vec3::Y);
    let m = (e.abs() / (30. * DEG)).min(1.);
    let steer = if e > 0. { -m } else { m };
    out.intents.extend([("OB_Steer", steer), ("OB_MagHeld", steer)]);
}

/// SignedAngle: 0 for a near-zero vector, else the angle signed by `axis`, wrapped to (-pi, pi].
pub(crate) fn signed_angle(a: Vec3, b: Vec3, axis: Vec3) -> f32 {
    if a.length_squared() <= 1e-4 || b.length_squared() <= 1e-4 {
        return 0.;
    }
    let mut angle = a.normalize().dot(b.normalize()).clamp(-1., 1.).acos();
    if a.cross(b).dot(axis) < 0. {
        angle = std::f32::consts::TAU - angle;
    }
    if angle > std::f32::consts::PI { angle - std::f32::consts::TAU } else { angle }
}

pub(crate) fn nearest(path: &Path, at: Vec3, from: usize, to: usize) -> Sample {
    if path.pos.len() < 2 {
        return Sample { node: 0, frac: 0. };
    }
    let last = path.pos.len().saturating_sub(2);
    let mut best = (f32::MAX, Sample { node: from.min(last), frac: 0. });
    for i in from.min(last)..=to.min(last) {
        let (a, b) = (Vec3::from_array(path.pos[i]), Vec3::from_array(path.pos[i + 1]));
        let ab = b - a;
        let t = if ab.length_squared() > 1e-12 { ((at - a).dot(ab) / ab.length_squared()).clamp(0., 1.) } else { 0. };
        let d = at.distance_squared(a + ab * t);
        // Ties to the later segment: a node is its own segment's start.
        if d <= best.0 {
            best = (d, Sample { node: i, frac: t });
        }
    }
    let mut s = best.1;
    if s.frac >= 1. {
        s = Sample { node: s.node + 1, frac: 0. };
    }
    s
}

/// The sample `frames` ahead (0x823e90d8, node +36 ticks); never past the end, never off node 0 at its start.
pub(crate) fn advance(path: &Path, from: Sample, frames: f32) -> Sample {
    if from.node == 0 && from.frac <= 0.001 {
        return from;
    }
    let (mut node, mut frac, mut left) = (from.node, from.frac, frames);
    while node + 1 < path.pos.len() {
        let len = path.ticks[node + 1].max(1) as f32;
        let rest = (1. - frac) * len;
        if left < rest {
            return Sample { node, frac: frac + left / len };
        }
        left -= rest;
        node += 1;
        frac = 0.;
    }
    Sample { node, frac: 0. }
}

pub(crate) fn point(path: &Path, s: Sample) -> Vec3 {
    Vec3::from_array(lerp3(&path.pos, s))
}

pub(crate) fn lerp3(v: &[[f32; 3]], s: Sample) -> [f32; 3] {
    let a = Vec3::from_array(v[s.node]);
    let b = Vec3::from_array(v[(s.node + 1).min(v.len() - 1)]);
    a.lerp(b, s.frac).to_array()
}

pub(crate) fn slerp4(v: &[[f32; 4]], s: Sample) -> [f32; 4] {
    let a = Quat::from_array(v[s.node]).normalize();
    let b = Quat::from_array(v[(s.node + 1).min(v.len() - 1)]).normalize();
    a.slerp(b, s.frac).to_array()
}

/// Rows right, up, at, position: the recording's board orientation at `node`, turned end for end when its At points
/// back along the path. INFERRED (the start's fallback, "onto node 0 facing along it"; Skate 1's R4 is UNTRACED):
/// user 10-15 run15, 8 of he_u1_skate01's 29 recordings and he_u2_follow01's A_4 / A_6 open on a board 180 deg from
/// their travel under a skater facing on (a shove-it's swapped ends, skate1_rider::forward). Placed by it, Shingo
/// faced back up the path: stuck at node 0 in S.K.A.T.E., the wrong way first on the follow route.
pub(crate) fn place(path: &Path, node: usize) -> [[f32; 4]; 4] {
    let mut q = Quat::from_array(path.board[node]).normalize();
    let here = Vec3::from_array(path.pos[node]);
    let ahead = path.pos[node + 1..].iter().map(|p| Vec3::from_array(*p) - here).find(|d| d.length() > 0.5);
    if ahead.is_some_and(|d| (q * Vec3::Z).dot(d) < 0.) {
        q *= Quat::from_rotation_y(std::f32::consts::PI);
    }
    let row = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
    [row(q * Vec3::X, 0.), row(q * Vec3::Y, 0.), row(q * Vec3::Z, 0.), row(Vec3::from_array(path.pos[node]), 1.)]
}

/// Skate 2's AI signal enum (names at 0x82d4bc90), a recipe's signal index. The S3 port reads none of MarkGonzales,
/// QuickOllie, GestureDown, GestureUp, NewLeftGroundGrab, NewRightGroundGrab, FingerFlipVar, AI_ForceOffBoard.
const SIGNALS: [&str; 80] = [
    "INVALID", "MarkGonzales", "DannyWay", "QuickOllie", "ForceBrake", "WipeOutRecover", "WipeOutRequest",
    "GestureDown", "GestureLeft", "GestureRight", "GestureUp", "RightPush", "LeftPush", "NewPush", "Pushing",
    "BodySpin", "LeftGroundGrab", "RightGroundGrab", "NewLeftGroundGrab", "NewRightGroundGrab", "LeftAirGrab",
    "RightAirGrab", "NewLeftAirGrab", "NewRightAirGrab", "NewDismount", "Dismount", "TweakX", "TweakY",
    "BoardAdjustAngle", "BoardAdjustMag", "AnticAngle", "AnticMag", "KickTurn", "Turn", "HardTurn", "GrindBalanceX",
    "Brake", "WipeoutGestureX", "WipeoutGestureY", "WipeoutControlX", "WipeoutControlY", "Slide", "LeftSlideStart",
    "RightSlideStart", "LeftSlide", "RightSlide", "Manual", "ManualBrake", "HardTurnCrouch", "Crouch", "HoldPattern",
    "GestureSpeed", "FrontFlip", "BackFlip", "NoInput", "Trick", "TrickHeight", "DontMirrorTrick", "SlideFs180",
    "SlideBs180", "AutoPumpAngle", "AutoPumpMag", "ExitGrind", "GrabWorld", "PhysGrindTranslation",
    "PhysGrindStabilityNudge", "PhysGrindUpDown", "PhysBodySpin", "HandPlantTweakX", "HandPlantTweakY",
    "HandPlantDismount", "HandPlantOneFootRight", "HandPlantOneFootLeft", "FingerFlip", "FingerFlipShuv",
    "FingerFlipVar", "Ollie", "ToggleOffBoardState", "NewToggleOffBoardState", "AI_ForceOffBoard",
];

/// Skate 2's trick table 0x820614c8: 269 rows, the same as Skate 3's first 269.
const SKATE2_TRICKS: i32 = 269;

/// A trick index of a table of `limit` rows (Skate 2's, or a Skate 3 leader's 332).
fn valid_in(trick: i32, limit: i32) -> bool {
    (0..limit).contains(&trick)
}

/// Table +16: the action category (IDENTIFIERS' score type), 0 for no trick (Skate 2's table).
pub(crate) fn category(trick: i32) -> i32 {
    category_in(trick, SKATE2_TRICKS)
}
fn category_in(trick: i32, limit: i32) -> i32 {
    if valid_in(trick, limit) { IDENTIFIERS[trick as usize].2 as i32 } else { 0 }
}

/// Table +8: the row a variant pops as (its plain flip; a late flip's ollie), -1 none.
fn alt(trick: i32) -> i32 {
    match trick {
        93 | 94 | 134 => 92,
        97 | 98 | 135 => 96,
        114 | 115 | 136 => 113,
        118 | 119 | 137 => 117,
        100..=105 => 128,
        _ => -1,
    }
}

/// Table +4: the combo link (the flip a variant follows), -1 none.
pub(crate) fn link(trick: i32) -> i32 {
    match trick {
        93 => 92,
        94 => 93,
        134 => 94,
        97 => 96,
        98 => 97,
        135 => 98,
        114 => 113,
        115 => 114,
        136 => 115,
        118 => 117,
        119 => 118,
        137 => 119,
        _ => -1,
    }
}

/// 0x823f6530: an N... trick (nollie, n_kickflip).
pub(crate) fn is_nollie(trick: i32) -> bool {
    is_nollie_in(trick, SKATE2_TRICKS)
}
fn is_nollie_in(trick: i32, limit: i32) -> bool {
    valid_in(trick, limit) && matches!(IDENTIFIERS[trick as usize].0.as_bytes()[0], b'n' | b'N')
}

/// 0x823f6828: nosemanual 0.5, tailmanual -0.5 (attribute 742E1EE3337D654E), else 0.
fn manual_value(trick: i32) -> f32 {
    match trick {
        2 => 0.5,
        3 => -0.5,
        _ => 0.,
    }
}

/// The trick on node `n`, -1 none.
fn trick_at(path: &Path, n: usize) -> i32 {
    path.tricks.iter().find(|t| t.node == n).map_or(-1, |t| t.trick)
}

/// 0x823e9000 for event 1: the next start node within `max` frames, and the frames to it.
pub(crate) fn next_start(path: &Path, at: Sample, max: i32) -> Option<(usize, i32)> {
    let mut i = at.node + 1;
    let mut frames = (*path.ticks.get(i)? as f32 * (1. - at.frac)) as i32;
    while i < path.pos.len() && frames < max {
        if path.state[i] == 1 {
            return Some((i, frames));
        }
        i += 1;
        frames += path.ticks.get(i).map_or(0, |&t| t as i32);
    }
    None
}

/// 0x823f70d8 (mode 1): may the flip on node `n` vary? Yes 300 frames on or at the path's end; at the next start only
/// if it is an ollie or flip linked (table +4) to this one; at an air run's end only past 50 frames and with no
/// start on the node after.
fn vary_in(path: &Path, n: usize, trick: i32, limit: i32) -> bool {
    let (mut frames, mut air) = (0, false);
    for i in n + 1..path.pos.len() {
        if frames >= 300 {
            return true;
        }
        frames += path.ticks[i];
        let here = path.flags[i] & 0x04 != 0;
        if path.state[i] == 1 {
            let next = trick_at(path, i);
            return matches!(category_in(next, limit), 1 | 2) && (if valid_in(next, limit) { link(next) } else { next }) == trick;
        }
        if air && !here {
            return path.state.get(i + 1) != Some(&1) && frames > 50;
        }
        air |= here;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    /// A straight recording along `dir` from `from`: `n` nodes 10 frames apart at `speed` m/s, board facing `dir`.
    fn line(name: &str, n: usize, from: Vec3, dir: Vec3, speed: f32) -> Path {
        let q = Quat::from_rotation_arc(Vec3::Z, dir.normalize());
        let step = dir.normalize() * speed / 60.;
        Path {
            name: name.into(),
            pos: (0..n).map(|i| (from + step * 10. * i as f32).to_array()).collect(),
            step: vec![step.to_array(); n],
            ticks: (0..n).map(|i| if i == 0 { 0 } else { 10 }).collect(),
            state: vec![0; n],
            board: vec![q.to_array(); n],
            skater: vec![q.to_array(); n],
            widths: vec![[50, 50]; n],
            flags: vec![0; n],
            h44: 7,
            branches: Vec::new(),
            tricks: Vec::new(),
            packed: Vec::new(),
        }
    }

    /// A recording round a circle of radius `r` about the origin (from +X toward +Z), `n` nodes 20 frames apart at
    /// `speed` m/s: steps along the circle's tangent, board and skater along the travel.
    fn arc(name: &str, n: usize, r: f32, speed: f32) -> Path {
        let per = speed / 60.;
        let at = |i: usize| {
            let a = per * 20. * i as f32 / r;
            (Vec3::new(r * a.cos(), 0., r * a.sin()), Vec3::new(-a.sin(), 0., a.cos()))
        };
        let mut p = line(name, n, Vec3::new(r, 0., 0.), Vec3::Z, speed);
        p.pos = (0..n).map(|i| at(i).0.to_array()).collect();
        p.step = (0..n).map(|i| (at(i).1 * per).to_array()).collect();
        p.ticks = (0..n).map(|i| if i == 0 { 0 } else { 20 }).collect();
        p.board = (0..n).map(|i| Quat::from_rotation_arc(Vec3::Z, at(i).1).to_array()).collect();
        p.skater = p.board.clone();
        p
    }

    fn body(position: Vec3, forward: Vec3, velocity: Vec3) -> Body {
        Body {
            position,
            velocity,
            forward,
            facing: forward,
            up: Vec3::Y,
            airborne: false,
            wiping_out: false,
            off_board: false,
            trick: None,
            teleport: false,
            landing: false,
            bailing: false,
            reset_in: None,
            aloft: false,
            foot_landed: false,
            skitching: false,
            hippyjump: false,
            deck: [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.], [position.x, position.y, position.z, 1.]],
        }
    }

    fn value(step: &Step, name: &str) -> Option<f32> {
        step.intents.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    /// round2-research4 Q1 (0x823fddf0): Turn = BodySpin = KickTurn, full at 18 deg of heading error, linear below it,
    /// positive when the path lies clockwise of the board (SignedAngle(fwd, path, up) < 0).
    #[test]
    fn a_driver_turns_toward_its_path_with_retail_sign_and_ramp() {
        let paths = [line("a", 20, Vec3::ZERO, Vec3::Z, 6.)];
        let off = |degrees: f32| Quat::from_rotation_y(degrees.to_radians()) * Vec3::Z;
        let mut driver = Driver::new(0);
        let step = driver.step(&paths, body(Vec3::ZERO, off(9.), Vec3::ZERO), &[], None);
        for name in ["Turn", "BodySpin", "KickTurn"] {
            assert!((value(&step, name).unwrap() - 0.5).abs() < 1e-3, "{name}: {:?}", step.intents);
        }
        let mut driver = Driver::new(0);
        let step = driver.step(&paths, body(Vec3::ZERO, off(-60.), Vec3::ZERO), &[], None);
        assert_eq!(value(&step, "Turn"), Some(-1.), "full turn the other way past 18 deg");
    }

    /// Q1 0x823f89d8 / 0x823f8d18: push while under 0.95 of the path's speed 30 frames ahead; brake only once 0.3 of
    /// the speed passes it (and never on node 0); in between, coast.
    #[test]
    fn a_driver_pushes_below_its_path_speed_and_brakes_far_above_it() {
        let paths = [line("a", 20, Vec3::ZERO, Vec3::Z, 6.)];
        let at = Vec3::new(0., 0., 5.);
        let mut driver = Driver::new(0);
        let step = driver.step(&paths, body(at, Vec3::Z, Vec3::ZERO), &[], None);
        assert_eq!((value(&step, "LeftPush"), value(&step, "NewPush"), value(&step, "Pushing")), (Some(1.), Some(1.), Some(1.)));
        assert_eq!(value(&step, "Brake"), None);
        let mut driver = Driver::new(0);
        let step = driver.step(&paths, body(at, Vec3::Z, Vec3::Z * 25.), &[], None);
        assert_eq!(value(&step, "Brake"), Some(1.), "25 m/s x 0.3 = 7.5 > 6: full brake");
        assert_eq!(value(&step, "LeftPush"), None);
        let mut driver = Driver::new(0);
        let step = driver.step(&paths, body(at, Vec3::Z, Vec3::Z * 7.), &[], None);
        assert_eq!((value(&step, "Brake"), value(&step, "LeftPush")), (None, None), "coasting");
    }

    /// UNTRACED rule (round2 T5): at a recording's end the driver goes on along the one that starts within 2.5 m
    /// (Follow Slappy's segments chain 0-5 and 6-10 that way; a photo lap ends 1-2.1 m from its own start and loops).
    #[test]
    fn a_driver_follows_its_path_onto_the_next_and_loops() {
        let a = line("a", 6, Vec3::ZERO, Vec3::Z, 6.);
        let b = line("b", 6, Vec3::new(0., 0., 5.2), Vec3::X, 6.);
        let paths = [a, b];
        let mut driver = Driver::new(0);
        for z in [0., 2., 4., 5., 5.1] {
            driver.step(&paths, body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.), &[], None);
        }
        assert_eq!(driver.path(), 1, "on b");
        let mut lap = line("lap", 6, Vec3::ZERO, Vec3::Z, 6.);
        lap.pos[5] = [0.5, 0., 1.];
        let paths = [lap];
        let mut driver = Driver::new(0);
        for z in [0., 2., 4.] {
            driver.step(&paths, body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.), &[], None);
        }
        // The last node, beside the start: nearer than the lap's own nodes 1-2 (0.5 m off).
        driver.step(&paths, body(Vec3::new(0.5, 0., 1.), Vec3::Z, Vec3::Z * 6.), &[], None);
        assert_eq!((driver.path(), driver.node() < 3), (0, true), "looped to its start");
    }

    /// Q2 0x823f9850: a candidate scores its angle to the next node in 0.1 deg (none at 50 deg or more), 1024 per
    /// other AI within 5 nodes, the random term and +1000 for segment flags 0x7; never next to an airborne or event
    /// node. Retail takes the lowest.
    #[test]
    fn a_branch_scores_retail_terms_and_never_passes_an_airborne_node() {
        let mut a = line("a", 10, Vec3::ZERO, Vec3::Z, 6.);
        a.h44 = 0;
        let paths = [a];
        let here = body(Vec3::new(0., 0., 1.), Vec3::Z, Vec3::ZERO);
        assert_eq!(score(&paths, 0, 1, &here, &[], None, 0), Some(0));
        assert_eq!(score(&paths, 0, 1, &here, &[(0, 4), (0, 7)], None, 399), Some(1024 + 399), "one AI within 5 nodes");
        let turned = body(Vec3::new(0., 0., 1.), Quat::from_rotation_y(0.5) * Vec3::Z, Vec3::ZERO);
        assert_eq!(score(&paths, 0, 1, &turned, &[], None, 0), Some((0.5 * 572.9578f32) as u32));
        let away = body(Vec3::new(0., 0., 1.), Quat::from_rotation_y(PI * 0.3) * Vec3::Z, Vec3::ZERO);
        assert_eq!(score(&paths, 0, 1, &away, &[], None, 0), None, "54 deg");
        let mut paths = paths;
        paths[0].flags[2] = 0x04;
        assert_eq!(score(&paths, 0, 1, &here, &[], None, 0), None, "airborne node beside it");
        paths[0].flags[2] = 0;
        paths[0].h44 = 7;
        assert_eq!(score(&paths, 0, 1, &here, &[], None, 0), Some(1000));
        let player = Player { position: Vec3::new(10., 0., 1.), wiping_out: false };
        assert_eq!(score(&paths, 0, 1, &here, &[], Some(&player), 0), Some(1000 + 300), "player term 30 per metre");
    }

    /// Q1 0x823fca08 (mode 23): no band within 5 m, then a linear ramp to 1 at 15 m, negative with the player behind,
    /// -1 while the player wipes out.
    #[test]
    fn the_follow_band_waits_for_a_player_behind_and_runs_from_one_ahead() {
        let leader = body(Vec3::ZERO, Vec3::Z, Vec3::ZERO);
        let at = |z: f32| Player { position: Vec3::new(0., 0., z), wiping_out: false };
        assert_eq!(band(&leader, &at(-3.)), 0.);
        assert!((band(&leader, &at(-10.)) + 0.5).abs() < 1e-6);
        assert_eq!(band(&leader, &at(-40.)), -1.);
        assert!((band(&leader, &at(10.)) - 0.5).abs() < 1e-6);
        assert_eq!(band(&leader, &Player { wiping_out: true, ..at(10.) }), -1.);
    }

    /// Stage 1 Task 31 (ai_runtime 2, 0x8246c7f8): a Skate 3 leader starts on a path whose first node is within 4 m
    /// (several: the score's lowest; a path whose next node lies 50 deg or more off his facing is rejected), else on the
    /// one whose first node is nearest; at a path's end the same pick runs from its last node (4 m, where Skate 2's
    /// rule takes 2.5 m), down to the nearest start, its own, when none is near.
    #[test]
    fn a_skate3_leader_picks_his_paths_by_skate3s_rule() {
        let still = |p: Vec3| body(p, Vec3::Z, Vec3::ZERO);
        let behind = line("behind", 6, Vec3::new(0., 0., -1.), -Vec3::Z, 6.);
        let b = line("b", 6, Vec3::new(0., 0., 3.), Vec3::Z, 6.);
        let far = line("far", 6, Vec3::new(30., 0., 0.), Vec3::Z, 6.);
        let paths = [behind, b.clone(), far];
        assert_eq!(Driver::skate3(&paths, &still(Vec3::ZERO), None).map(|d| d.path()), Some(1), "the path behind him is rejected");
        assert_eq!(Driver::skate3(&paths, &still(Vec3::new(30., 0., -10.)), None).map(|d| d.path()), Some(2), "none within 4 m");
        let c = line("c", 6, Vec3::new(0., 0., 11.), Vec3::Z, 6.);
        let paths = [b.clone(), c];
        let ride_b = |d: &mut Driver, paths: &[Path]| {
            for z in [3., 5., 7., 8., 8.1] {
                d.step(paths, body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.), &[], None);
            }
        };
        let mut leader = Driver::skate3(&paths, &still(Vec3::new(0., 0., 3.)), None).unwrap();
        ride_b(&mut leader, &paths);
        assert_eq!(leader.path(), 1, "c starts 3 m on");
        let mut skate2 = Driver::new(0);
        ride_b(&mut skate2, &paths);
        assert_eq!(skate2.path(), 0, "Skate 2's rule: not within 2.5 m");
        let alone = [b];
        let mut leader = Driver::skate3(&alone, &still(Vec3::new(0., 0., 3.)), None).unwrap();
        for z in [3., 5., 7.] {
            leader.step(&alone, body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.), &[], None);
        }
        leader.step(&alone, body(Vec3::new(0., 0., 8.), Vec3::Z, Vec3::Z * 6.), &[], None);
        assert_eq!((leader.path(), leader.node()), (0, 5), "back on its own, at the node nearest him (0x824689C0)");
    }

    /// Stage 1 Task 31 (ai_runtime 1, 0x82470830): a Skate 3 leader's band weighs 0.125, Skate 2's 0.25: with the
    /// player 15 m or more behind, the speed target is 87.5 % of the path's (75 % for Skate 2), so at 4.7 of 6 m/s the
    /// Skate 3 leader still pushes (under 0.95 x 5.25) and the Skate 2 rider coasts (over 0.95 x 4.5).
    #[test]
    fn a_skate3_leaders_band_weighs_an_eighth() {
        let paths = [line("a", 20, Vec3::ZERO, Vec3::Z, 6.)];
        let here = body(Vec3::new(0., 0., 5.), Vec3::Z, Vec3::Z * 4.7);
        let player = Player { position: Vec3::new(0., 0., -20.), wiping_out: false };
        let mut leader = Driver::skate3(&paths, &here, Some(&player)).unwrap();
        assert_eq!(value(&leader.step(&paths, here, &[], Some(&player)), "LeftPush"), Some(1.));
        let mut skate2 = Driver::new(0);
        skate2.band = true;
        assert_eq!(value(&skate2.step(&paths, here, &[], Some(&player)), "LeftPush"), None);
    }

    /// 1108d P10 (research-1108e Q2 cause 1; 0x8247112C / 40 / 58, 0x82471290 / A4 / BC): a Skate 3 leader's turn
    /// writes Turn, BodySpin and KickTurn only, no PhysBodySpin.
    #[test]
    fn a_skate3_leader_turns_without_phys_body_spin() {
        let paths = [line("a", 20, Vec3::ZERO, Vec3::Z, 6.)];
        let off = Quat::from_rotation_y(10f32.to_radians()) * Vec3::Z;
        let here = body(Vec3::new(0., 0., 3.), off, off * 6.);
        let mut leader = Driver::skate3(&paths, &here, None).unwrap();
        let step = leader.step(&paths, here, &[], None);
        assert!(value(&step, "Turn").is_some_and(|t| t != 0.), "{:?}", step.intents);
        assert_eq!((value(&step, "BodySpin"), value(&step, "KickTurn")), (value(&step, "Turn"), value(&step, "Turn")));
        assert_eq!(value(&step, "PhysBodySpin"), None);
    }

    /// 1108d P10 (research-1108e Q2 cause 2; 0x8246A844..0x8246A874, 0x8246B370..0x8246B3E0): a Skate 3 leader taking
    /// off with his facing against the recording's skater aims his air turn at it turned half round, so he does not
    /// spin to match it; Skate 2's rider turns in full.
    #[test]
    fn a_skate3_leaders_air_turn_keeps_his_takeoff_stance() {
        let paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        let fakie = |z: f32, airborne: bool| Body { facing: -Vec3::Z, airborne, ..body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.) };
        let air_turn = |d: &mut Driver| {
            d.step(&paths, fakie(3., false), &[], None);
            value(&d.step(&paths, fakie(3.1, true), &[], None), "Turn")
        };
        let mut leader = Driver::skate3(&paths, &fakie(3., false), None).unwrap();
        assert_eq!(air_turn(&mut leader), None, "against the recording at takeoff: its target turned half round");
        assert_eq!(air_turn(&mut Driver::new(0)).map(f32::abs), Some(1.), "Skate 2: a full air turn");
    }

    /// 1108d P10 (research-1108e Q2 cause 3; 0x8246FD04 the want, 0x824712E0 the toggle): on the recording's off-board
    /// nodes (flag 0x08) a Skate 3 leader still on the board toggles off (NewToggleOffBoardState, ToggleOffBoardState)
    /// at most every 5 frames, none while he is off it, and back on past them; Skate 2's rider never toggles.
    #[test]
    fn a_skate3_leader_gets_off_on_the_recordings_off_board_nodes() {
        let mut paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        paths[0].flags[10..20].fill(0x08);
        let at = |z: f32, off_board: bool| Body { off_board, ..body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.) };
        let toggles = |d: &mut Driver, z: f32, off: bool| {
            (0..11).filter(|_| value(&d.step(&paths, at(z, off), &[], None), "ToggleOffBoardState") == Some(1.)).count()
        };
        let mut leader = Driver::skate3(&paths, &at(12., false), None).unwrap();
        assert_eq!(toggles(&mut leader, 12., false), 2, "every 5 frames while he is still on the board");
        assert_eq!(toggles(&mut leader, 12.5, true), 0, "off the board on an off-board node");
        assert_eq!(toggles(&mut leader, 25., true), 2, "back on the board past them");
        let step = leader.step(&paths, at(25., false), &[], None);
        assert_eq!(value(&step, "NewToggleOffBoardState"), None);
        assert_eq!(toggles(&mut Driver::new(0), 12., false), 0, "Skate 2");
    }

    /// 1108d P10 (0x8246AE08 and 0x8246B0C8 through the AI's off-board input 0x822FBA10): off the board a Skate 3
    /// leader runs on OB_Mag / OB_MagHeld by the recording's speed 30 frames ahead (full from 4 m/s, x 0.235 under it),
    /// sprints over 7 m/s, does not move while his 2-frame point is not ahead, and steers to his 30-frame point by
    /// OB_Steer (full at 30 degrees, Turn's sign); no board signals.
    #[test]
    fn a_skate3_leader_on_foot_runs_at_the_recordings_speed_and_steers_to_it() {
        let step = |speed: f32, facing: Vec3| {
            let mut paths = [line("a", 40, Vec3::ZERO, Vec3::Z, speed)];
            paths[0].flags.fill(0x08);
            let here = Body { off_board: true, facing, ..body(Vec3::new(0., 0., 5. * speed / 6.), Vec3::Z, Vec3::ZERO) };
            let mut leader = Driver::skate3(&paths, &here, None).unwrap();
            leader.step(&paths, here, &[], None)
        };
        let s = step(6., Vec3::Z);
        assert_eq!((value(&s, "OB_Mag"), value(&s, "OB_Sprint"), value(&s, "OB_Steer")), (Some(1.), None, Some(0.)));
        let names: Vec<&str> = s.intents.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["OB_Mag", "OB_MagHeld", "OB_Steer", "OB_MagHeld"], "0x82470D08, then 0x82470D78");
        assert!((value(&step(3., Vec3::Z), "OB_Mag").unwrap() - 3. * 0.25 * 0.94).abs() < 1e-5, "under 4 m/s");
        assert_eq!(value(&step(9., Vec3::Z), "OB_Sprint"), Some(1.), "over 7 m/s");
        let back = step(6., -Vec3::Z);
        assert_eq!((value(&back, "OB_Mag"), value(&back, "OB_Steer")), (None, Some(-1.)), "his point behind him");
        let off = step(6., Quat::from_rotation_y(10f32.to_radians()) * Vec3::Z);
        assert!((value(&off, "OB_Steer").unwrap() - 1. / 3.).abs() < 1e-4, "{:?}", off.intents);
    }

    /// 1108d P10 (lead 11-08; research-1108e Q2: FTLEndVolume pins him first, so retail never takes the pick's
    /// fallback, 118 m back through buildings): at the end of a route that ends on foot a Skate 3 leader stays at its
    /// end; at the end of one ridden to its end he still picks his next path.
    #[test]
    fn a_skate3_leader_stays_at_the_end_of_a_route_that_ends_on_foot() {
        let mut b = line("b", 6, Vec3::new(0., 0., 3.), Vec3::Z, 6.);
        let ride = |paths: &[Path]| {
            let mut leader = Driver::skate3(paths, &body(Vec3::new(0., 0., 3.), Vec3::Z, Vec3::ZERO), None).unwrap();
            for z in [3., 5., 7., 8.] {
                leader.step(paths, body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.), &[], None);
            }
            (leader.path(), leader.node())
        };
        assert_eq!(ride(&[b.clone()]), (0, 5), "on the board: the pick, its own again at the node nearest him");
        b.flags[5] = 0x08;
        assert_eq!(ride(&[b]), (0, 5), "on foot: he stays at its end");
    }

    /// 1108d P10 (lead 11-08: Skate 3 only): a Skate 2 rider keeps its own rules: PhysBodySpin with its turn and no
    /// board toggle or on-foot signals on off-board nodes, on the board or off it.
    #[test]
    fn a_skate2_rider_keeps_its_own_rules() {
        let mut paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        paths[0].flags.fill(0x08);
        let off = Quat::from_rotation_y(10f32.to_radians()) * Vec3::Z;
        let mut rider = Driver::new(0);
        for k in 0..12 {
            let s = rider.step(&paths, Body { off_board: k > 5, ..body(Vec3::new(0., 0., 3. + k as f32 * 0.1), off, off * 6.) }, &[], None);
            assert!(value(&s, "Turn").is_some() && value(&s, "PhysBodySpin") == value(&s, "Turn"), "{:?}", s.intents);
            assert!(s.intents.iter().all(|(n, _)| !n.starts_with("OB_") && !n.contains("ToggleOffBoardState")), "{:?}", s.intents);
        }
    }

    /// 1108d P10 (lead 11-08): a Skate 3 leader has neither the 420-frame watchdog nor the 2 s wipeout reset; his
    /// recovery is retail's (P10r: no stuck test in his first 120 frames, 0x82468240); Skate 2's rider keeps both
    /// (0x823f4568).
    #[test]
    fn only_skate2_riders_are_put_back_by_the_watchdog_and_after_a_wipeout() {
        let paths = [line("a", 20, Vec3::ZERO, Vec3::Z, 6.)];
        let on = body(Vec3::new(0., 0., 3.), Vec3::Z, Vec3::Z * 6.);
        let lost = body(Vec3::new(20., 0., 3.), Vec3::Z, Vec3::ZERO);
        let down = Body { wiping_out: true, ..on };
        let backs = |d: &mut Driver, b: Body, n: usize| {
            d.step(&paths, on, &[], None);
            (0..n).filter(|_| d.step(&paths, b, &[], None).reposition.is_some()).count()
        };
        assert_eq!(backs(&mut Driver::skate3(&paths, &on, None).unwrap(), lost, 118), 0, "no watchdog");
        assert_eq!(backs(&mut Driver::skate3(&paths, &on, None).unwrap(), down, 118), 0, "no wipeout reset");
        assert_eq!(backs(&mut Driver::new(0), lost, 430), 1, "Skate 2's watchdog");
        assert_eq!(backs(&mut Driver::new(0), down, 130), 1, "Skate 2's wipeout reset");
    }

    /// 1108d P10r-NAV interim (lead 11-08): a Skate 3 leader standing still on his path fails retail's progress test
    /// (0x8246C930); after his first 120 frames, 30 in mode 1 and 30 in mode 2 (the re-sync) his stuck detector
    /// (0x82468240) reaches mode 3, whose hand-off (0x8246FE38 -> 0x824661A8) sends his navmesh controller 5 + 2 nodes
    /// on: until that controller is ported its activate fails, as retail's does without a route, and he is not moved;
    /// mode 3 runs out into mode 4.
    #[test]
    fn a_skate3_leader_standing_still_is_not_teleported_by_his_stuck_recovery() {
        let paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        let still = body(Vec3::new(0.3, 0., 5.), Vec3::Z, Vec3::ZERO);
        let mut d = Driver::skate3(&paths, &still, None).unwrap();
        let mut modes = 0u32;
        for f in 1..=300 {
            assert!(d.step(&paths, still, &[], None).reposition.is_none(), "frame {f}, mode {}", d.recovery.mode);
            modes |= 1 << d.recovery.mode;
        }
        assert!(modes & 1 << 3 != 0 && d.recovery.mode == 4, "modes {modes:b}, now {}", d.recovery.mode);
    }

    /// 1108d P10r-NODE (0x8246D3C0 -> 0x82455BB0): a Skate 3 leader's node is the nearest node point at most 4 on,
    /// so where his route doubles back he keeps his own stretch though the way back passes closer (Skate 2's segment
    /// search, 3 back to 12 on, jumped to it: node 13).
    #[test]
    fn a_skate3_leader_keeps_his_own_stretch_where_his_route_doubles_back() {
        let mut a = line("a", 20, Vec3::ZERO, Vec3::Z, 6.);
        for i in 10..20 {
            a.pos[i] = [1., 0., (19 - i) as f32];
            a.step[i] = [0., 0., -0.1];
        }
        let paths = [a];
        let at = |p: Vec3| body(p, Vec3::Z, Vec3::Z * 6.);
        let mut leader = Driver::skate3(&paths, &at(Vec3::ZERO), None).unwrap();
        for z in 0..=5 {
            leader.step(&paths, at(Vec3::new(0., 0., z as f32)), &[], None);
        }
        leader.step(&paths, at(Vec3::new(0.7, 0., 5.5)), &[], None);
        assert_eq!(leader.node(), 5, "his own stretch, not the way back");
    }

    /// 1108d P10r-NODE (0x8246F6E8): a teleport of a Skate 3 leader's (actor+0x770 bit 29: a bail reset, a script's,
    /// his driver's own) resets him whole and, until it has landed, starts his path again where he stands (0x8246c7f8
    /// -> 0x82455108): set down behind his node he takes the node nearest him, which no forward search reaches.
    #[test]
    fn a_skate3_leader_set_down_behind_his_node_starts_his_path_again_where_he_stands() {
        let paths = [line("a", 30, Vec3::ZERO, Vec3::Z, 6.)];
        let at = |z: f32| body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.);
        let mut leader = Driver::skate3(&paths, &at(0.), None).unwrap();
        for z in 0..=10 {
            leader.step(&paths, at(z as f32), &[], None);
        }
        assert_eq!(leader.node(), 10);
        leader.step(&paths, Body { teleport: true, ..at(3.) }, &[], None);
        assert_eq!(leader.node(), 3, "the node nearest where he is set down");
        leader.step(&paths, Body { landing: true, ..at(3.) }, &[], None);
        leader.step(&paths, at(3.2), &[], None);
        assert_eq!(leader.node(), 3, "landed: his own search from there");
    }

    /// 1108d P10r-NODE: a Skate 3 leader's path-end pick restarts his path through 0x82468AC8, which clears his recovery
    /// record R with it (only the re-sync keeps R, 0x8246D168): a walk round a low DMO (mode 4) ends there.
    #[test]
    fn a_skate3_leaders_path_end_pick_restarts_his_recovery_record() {
        let paths = [line("b", 6, Vec3::new(0., 0., 3.), Vec3::Z, 6.)];
        let at = |z: f32| body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.);
        let mut leader = Driver::skate3(&paths, &at(3.), None).unwrap();
        for z in [3., 5., 7., 8.] {
            leader.step(&paths, at(z), &[], None);
        }
        leader.recovery.mode = 4;
        leader.step(&paths, at(8.1), &[], None);
        assert_eq!(leader.recovery.mode, 0);
    }

    /// 1108d P10r-BAIL (0x824701F8): while a Skate 3 leader bails his frame body is skipped: no signals of it.
    #[test]
    fn a_skate3_leaders_frame_body_is_skipped_while_he_bails() {
        let paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        let off = Quat::from_rotation_y(10f32.to_radians()) * Vec3::Z;
        let here = body(Vec3::new(0., 0., 3.), off, off * 6.);
        let mut leader = Driver::skate3(&paths, &here, None).unwrap();
        assert!(value(&leader.step(&paths, here, &[], None), "Turn").is_some(), "riding: his signals");
        for _ in 0..10 {
            let s = leader.step(&paths, Body { bailing: true, wiping_out: true, ..here }, &[], None);
            assert!(s.intents.is_empty() && s.reposition.is_none(), "{:?}", s.intents);
        }
    }

    /// 1108d P10r-BAIL (0x8246EA90 -> 0x8246E558, 0x824701F8, 0x824704B0..6C4): a Skate 3 leader down 5 s (offline) is
    /// put on his path 2 nodes past where his bail began, on the board, with no ground probe; held 8 frames there, the
    /// last launches his board at 0.75 of the recording; then his frame body runs again.
    #[test]
    fn a_skate3_leader_down_5_s_is_put_2_nodes_on_held_and_launched() {
        let paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        let at = |z: f32| body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.);
        let mut leader = Driver::skate3(&paths, &at(0.), None).unwrap();
        for z in 0..=10 {
            leader.step(&paths, at(z as f32), &[], None);
        }
        let down = Body { bailing: true, wiping_out: true, ..body(Vec3::new(2., 0., 11.), Vec3::X, Vec3::ZERO) };
        let mut placed = Vec::new();
        for f in 1..=301 {
            let s = leader.step(&paths, down, &[], None);
            if let Some(r) = s.reposition {
                placed.push((f, r, s.placed));
            }
        }
        assert_eq!(placed.len(), 1, "{placed:?}");
        let (frame, to, on_board) = placed[0];
        assert_eq!((frame, on_board), (300, Some(true)));
        assert!((to[3][2] - 12.).abs() < 0.01, "node 10 + 2: {:?}", to[3]);
        let still = body(Vec3::new(0., 0., 12.), Vec3::Z, Vec3::ZERO);
        let held: Vec<Step> = (0..7).map(|_| leader.step(&paths, still, &[], None)).collect();
        assert!(held.iter().all(|s| value(s, "Turn").is_none()), "held");
        assert!(held[..6].iter().all(|s| s.launch.is_none()));
        assert!(held[6].launch.is_some_and(|v| (v - Vec3::Z * 4.5).length() < 1e-4), "{:?}", held[6].launch);
        assert!(value(&leader.step(&paths, still, &[], None), "Turn").is_some(), "his frame body again");
    }

    /// 1108d P10r-BAIL (0x8246E558: Teleport's on-board byte is the node's flag 0x08 clear): put onto a node flagged
    /// 0x08 he lands on foot.
    #[test]
    fn a_skate3_leader_put_on_an_off_board_node_lands_on_foot() {
        let mut a = line("a", 40, Vec3::ZERO, Vec3::Z, 6.);
        a.flags[12] = 0x08;
        let paths = [a];
        let at = |z: f32| body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * 6.);
        let mut leader = Driver::skate3(&paths, &at(0.), None).unwrap();
        for z in 0..=10 {
            leader.step(&paths, at(z as f32), &[], None);
        }
        let down = Body { bailing: true, wiping_out: true, reset_in: Some(0.05), ..at(11.) };
        let s = leader.step(&paths, down, &[], None);
        assert!(s.reposition.is_some_and(|r| (r[3][2] - 12.).abs() < 0.01), "{:?}", s.reposition);
        assert_eq!(s.placed, Some(false));
    }

    /// 1108d P10r-NAV interim (lead 11-08): before he has joined his path (ctrl+0x398 clear), a Skate 3 leader farther
    /// than 6 m from his node's corridor is handed to his navmesh controller, sent 2 nodes on (0x8246D3C0 ->
    /// 0x82468DD8 -> 0x8246FE38 -> 0x824661A8); until it is ported its activate fails and he is not moved.
    #[test]
    fn a_skate3_leader_far_off_his_path_is_not_teleported_onto_it() {
        let paths = [line("a", 40, Vec3::ZERO, Vec3::Z, 6.)];
        let lost = body(Vec3::new(10., 0., 5.), Vec3::Z, Vec3::ZERO);
        let mut d = Driver::skate3(&paths, &lost, None).unwrap();
        for f in 1..=70 {
            assert!(d.step(&paths, lost, &[], None).reposition.is_none(), "frame {f}");
        }
    }

    /// Q1 watchdog (fceb0): more than 420 frames off its path's corridor and the AI is put back on it (0x823f4568),
    /// at the furthest node it reached.
    #[test]
    fn a_rider_off_its_path_too_long_goes_back_to_it() {
        let paths = [line("a", 20, Vec3::ZERO, Vec3::Z, 6.)];
        let mut driver = Driver::new(0);
        driver.step(&paths, body(Vec3::new(0., 0., 3.), Vec3::Z, Vec3::Z * 6.), &[], None);
        let lost = body(Vec3::new(20., 0., 3.), Vec3::Z, Vec3::ZERO);
        let back: Vec<_> = (0..421).filter_map(|_| driver.step(&paths, lost, &[], None).reposition).collect();
        assert_eq!(back.len(), 1, "once, on frame 421");
        let to = Vec3::from_slice(&back[0][3][..3]);
        assert!(to.distance(Vec3::from_array(paths[0].pos[driver.node()])) < 1e-4 && to.z >= 2., "{to:?}");
        assert!(Vec3::from_slice(&back[0][2][..3]).abs_diff_eq(Vec3::Z, 1e-4), "facing along it");
    }

    // round2 T5 tricks. The rides below run a `line` along +Z at 6 m/s (nodes 1 m, 10 frames apart) from z = 0.05:
    // the event scan, one frame ahead of the rider (0x823fbab8), passes node k on frame 10k - 1, and the lookahead
    // (0x823f6688, 0x823e9000) sees a start on node k from frame 10k - 60.

    /// Every Skate 2 trick with a scorable row and an empty recipe.
    fn rows() -> Vec<Option<Trick>> {
        vec![Some(Trick::default()); 269]
    }

    /// `trick` starts on node `n` (event 1) and, with `end`, ends on that node (event 2).
    fn put_trick(path: &mut Path, n: usize, trick: i32, end: Option<usize>) {
        path.state[n] = 1;
        path.tricks.push(TrickNode { node: n, trick, launch: false, pos: [0.; 3], vel: [0.; 3], aux: [0.; 3] });
        if let Some(end) = end {
            path.state[end] = 2;
        }
    }

    fn rider(tricks: Vec<Option<Trick>>, profile: Profile) -> Driver {
        let mut driver = Driver::new(0);
        (driver.tricks, driver.profile) = (tricks, profile);
        driver
    }

    fn at(frame: usize) -> Vec3 {
        Vec3::new(0., 0., 0.05 + 0.1 * frame as f32)
    }

    fn ride(driver: &mut Driver, paths: &[Path], frames: std::ops::Range<usize>, forward: Vec3) -> Vec<Step> {
        frames.map(|f| driver.step(paths, body(at(f), forward, Vec3::Z * 6.), &[], None)).collect()
    }

    /// 0x823f6688: a start within 60 frames arms Antic (AnticMag 1, AnticAngle 0, pi for a nollie trick); 0x823f77a0
    /// pops it the frame the scan passes its node (0x823f7528 -> 0x823f6938: Trick, the row's name, GestureSpeed,
    /// TrickHeight, DontMirrorTrick). Its air run ends 40 frames on (not over 50, 0x823f70d8): not varied.
    #[test]
    fn a_flip_ahead_anticipates_then_pops_on_the_frame_its_node_is_passed() {
        let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
        put_trick(&mut a, 10, 128, None);
        for i in 11..14 {
            a.flags[i] = 0x04;
        }
        let paths = [a];
        let mut driver = rider(rows(), Profile { regular: vec![(96, 1.)], ..Profile::default() });
        let steps = ride(&mut driver, &paths, 0..110, Vec3::Z);
        assert_eq!(value(&steps[39], "AnticMag"), None, "60 frames out");
        assert_eq!((value(&steps[40], "AnticMag"), value(&steps[40], "AnticAngle")), (Some(1.), Some(0.)));
        assert_eq!(value(&steps[98], "Trick"), None);
        let pop = &steps[99];
        for name in ["Trick", "ollie", "GestureSpeed", "TrickHeight", "DontMirrorTrick", "AnticMag"] {
            assert_eq!(value(pop, name), Some(1.), "{name}: {:?}", pop.intents);
        }
        assert_eq!(value(pop, "kickflip"), None, "not varied");
        assert!(steps[100..].iter().all(|s| value(s, "Trick").is_none() && value(s, "AnticMag").is_none()));
        let mut n = line("n", 30, Vec3::ZERO, Vec3::Z, 6.);
        put_trick(&mut n, 10, 117, None);
        let paths = [n];
        let mut driver = rider(rows(), Profile::default());
        let steps = ride(&mut driver, &paths, 0..51, Vec3::Z);
        assert_eq!(value(&steps[50], "AnticAngle"), Some(PI), "n_kickflip");
    }

    /// Stage 1 Task 31: a Skate 3 leader reads Skate 3's 332 rows: the FTL paths' n_fspopshuvit_underflip (296, past
    /// Skate 2's 269; ai/tricks.json) is anticipated as an N... flip and pops on its node; a Skate 2 rider with the same
    /// rows still stops at 269 and does nothing there.
    #[test]
    fn a_skate3_leader_pops_the_tricks_past_skate2s_269() {
        let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
        put_trick(&mut a, 10, 296, None);
        let paths = [a];
        let mut leader = Driver::skate3(&paths, &body(at(0), Vec3::Z, Vec3::Z * 6.), None).expect("a path");
        let steps = ride(&mut leader, &paths, 0..110, Vec3::Z);
        assert_eq!((value(&steps[40], "AnticMag"), value(&steps[40], "AnticAngle")), (Some(1.), Some(PI)));
        let pop = &steps[99];
        for name in ["Trick", "n_fspopshuvit_underflip", "GestureSpeed", "TrickHeight", "DontMirrorTrick"] {
            assert_eq!(value(pop, name), Some(1.), "{name}: {:?}", pop.intents);
        }
        let mut skate2 = rider(vec![Some(Trick::default()); 332], Profile::default());
        let steps = ride(&mut skate2, &paths, 0..110, Vec3::Z);
        assert!(steps.iter().all(|s| value(s, "Trick").is_none() && value(s, "AnticMag").is_none()));
    }

    /// A grab (category 4, profile +400) starts its row's lead (15) frames early (+626) and writes its recipe
    /// (0x823fdcc0) until its end node (event 2); without +400 it writes nothing. No push while grabbing (0x823f89d8).
    #[test]
    fn a_grab_starts_its_lead_early_and_its_end_event_stops_it() {
        let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
        put_trick(&mut a, 10, 67, Some(14));
        let paths = [a];
        let mut tricks = rows();
        tricks[67] = Some(Trick { lead: 15, recipe: vec![(21, 1., 0, -1), (17, 1., 0, -1)] });
        let grabs = Profile { grabs: true, ..Profile::default() };
        let grabbing = |s: &Step| (value(s, "RightAirGrab"), value(s, "RightGroundGrab"));
        let mut driver = rider(tricks.clone(), grabs.clone());
        let steps = ride(&mut driver, &paths, 0..150, Vec3::Z);
        assert_eq!(grabbing(&steps[85]), (None, None), "14 frames out");
        for f in 86..139 {
            assert_eq!(grabbing(&steps[f]), (Some(1.), Some(1.)), "frame {f}");
        }
        assert!(steps[139..].iter().all(|s| grabbing(s) == (None, None)), "ended");
        let mut driver = rider(tricks.clone(), Profile::default());
        assert!(ride(&mut driver, &paths, 0..150, Vec3::Z).iter().all(|s| grabbing(s) == (None, None)), "no +400");
        let mut driver = rider(tricks.clone(), grabs.clone());
        ride(&mut driver, &paths, 0..120, Vec3::Z);
        let slow = driver.step(&paths, body(at(119) + Vec3::Z * 0.04, Vec3::Z, Vec3::Z * 2.4), &[], None);
        assert_eq!(value(&slow, "LeftPush"), None, "grabbing");
        let mut driver = rider(tricks, grabs);
        ride(&mut driver, &paths, 0..150, Vec3::Z);
        let slow = driver.step(&paths, body(at(149) + Vec3::Z * 0.04, Vec3::Z, Vec3::Z * 2.4), &[], None);
        assert_eq!(value(&slow, "LeftPush"), Some(1.), "ended");
    }

    /// Manuals (category 8, 0x823f6828: nosemanual 0.5, tailmanual -0.5) write Manual from start to end node; ahead of
    /// one, airborne or within 5 frames of landing, Manual early and in the air BoardAdjust (0x823f8850: -2.677 for a
    /// positive value, else 0.257; magnitude |value|). A manual brakes with ManualBrake (0x823f8d18).
    #[test]
    fn manuals_write_their_value_set_the_board_in_the_air_and_brake_with_manual_brake() {
        let path = |trick| {
            let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
            put_trick(&mut a, 10, trick, Some(14));
            [a]
        };
        let adjust = |s: &Step| (value(s, "Manual"), value(s, "BoardAdjustAngle"), value(s, "BoardAdjustMag"));
        let paths = path(2);
        let mut driver = rider(rows(), Profile::default());
        let steps = ride(&mut driver, &paths, 0..95, Vec3::Z);
        assert_eq!(value(&steps[90], "Manual"), None, "grounded, long since landing");
        let air = driver.step(&paths, Body { airborne: true, ..body(at(95), Vec3::Z, Vec3::Z * 6.) }, &[], None);
        assert_eq!(adjust(&air), (Some(0.5), Some(-2.677), Some(0.5)));
        let steps = ride(&mut driver, &paths, 96..140, Vec3::Z);
        for f in 96..139 {
            assert_eq!(value(&steps[f - 96], "Manual"), Some(0.5), "frame {f}");
        }
        assert_eq!(value(&steps[139 - 96], "Manual"), None, "ended");
        let paths = path(3);
        let mut driver = rider(rows(), Profile::default());
        ride(&mut driver, &paths, 0..95, Vec3::Z);
        let air = driver.step(&paths, Body { airborne: true, ..body(at(95), Vec3::Z, Vec3::Z * 6.) }, &[], None);
        assert_eq!(adjust(&air), (Some(-0.5), Some(0.257), Some(0.5)));
        let paths = path(2);
        let mut driver = rider(rows(), Profile::default());
        ride(&mut driver, &paths, 0..120, Vec3::Z);
        let fast = driver.step(&paths, body(at(119) + Vec3::Z * 0.5, Vec3::Z, Vec3::Z * 30.), &[], None);
        assert_eq!((value(&fast, "ManualBrake"), value(&fast, "Brake")), (Some(1.), None));
    }

    /// 0x823f6bf0: powerslides (9) write RightSlideStart 1 / RightSlide 0.4 with the path clockwise of the board
    /// (+492 < 0), else the Left pair, until their end node; reverts (11, 0x823f76a0) write Trick and SlideBs180 on
    /// their start frame; grinds (5) their recipe until their end node.
    #[test]
    fn slides_reverts_and_grinds_write_their_category_signals() {
        let off = |degrees: f32| Quat::from_rotation_y(degrees.to_radians()) * Vec3::Z;
        let path = |trick, end| {
            let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
            put_trick(&mut a, 10, trick, end);
            [a]
        };
        let paths = path(1, Some(14));
        for (degrees, start, slide) in [(9., "RightSlideStart", "RightSlide"), (-9., "LeftSlideStart", "LeftSlide")] {
            let mut driver = rider(rows(), Profile::default());
            let steps = ride(&mut driver, &paths, 0..140, off(degrees));
            assert_eq!(value(&steps[98], start), None);
            for f in 99..139 {
                assert_eq!((value(&steps[f], start), value(&steps[f], slide)), (Some(1.), Some(0.4)), "{degrees} frame {f}");
            }
            assert_eq!(value(&steps[139], slide), None, "ended");
        }
        let paths = path(5, None);
        let mut driver = rider(rows(), Profile::default());
        let steps = ride(&mut driver, &paths, 0..101, Vec3::Z);
        assert_eq!((value(&steps[99], "Trick"), value(&steps[99], "SlideBs180")), (Some(1.), Some(1.)));
        assert_eq!((value(&steps[100], "Trick"), value(&steps[100], "SlideBs180")), (None, None));
        let paths = path(6, Some(14));
        let mut tricks = rows();
        tricks[6] = Some(Trick { lead: 0, recipe: vec![(66, -1., 0, -1)] });
        let mut driver = rider(tricks, Profile::default());
        let steps = ride(&mut driver, &paths, 0..140, Vec3::Z);
        assert_eq!(value(&steps[98], "PhysGrindUpDown"), None);
        assert!((99..139).all(|f| value(&steps[f], "PhysGrindUpDown") == Some(-1.)));
        assert_eq!(value(&steps[139], "PhysGrindUpDown"), None, "ended");
    }

    /// 0x823f89d8: push under 0.95 of the path's speed, under 0.3 of it with a start under 40 frames ahead and the
    /// rider over 2 m/s (trickSoon).
    #[test]
    fn the_push_gate_drops_to_0_3_before_a_trick() {
        let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
        put_trick(&mut a, 10, 128, None);
        let paths = [a];
        let push = |z: f32, speed: f32| {
            let mut driver = rider(rows(), Profile::default());
            value(&driver.step(&paths, body(Vec3::new(0., 0., z), Vec3::Z, Vec3::Z * speed), &[], None), "LeftPush")
        };
        assert_eq!(push(2.55, 3.), Some(1.), "74 frames out: 3 < 0.95 x 6");
        assert_eq!(push(8.55, 3.), None, "14 frames out: 3 > 0.3 x 6");
        assert_eq!(push(8.55, 1.5), Some(1.), "not over 2 m/s");
    }

    /// 0x823f93f8: no branch choice during an ollie, flip or grind (+500 in 1, 2, 5), nor with an ollie or flip ahead
    /// (the previous frame's +623 and +624).
    #[test]
    fn a_branch_waits_for_a_flip_or_grind() {
        let branching = |setup: &dyn Fn(&mut Path)| {
            let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
            a.branches = vec![Branch { node: 5, to: vec![Link { path: "b".into(), node: 0 }] }];
            setup(&mut a);
            let mut b = line("b", 30, Vec3::new(0., 0., 5.), Vec3::Z, 6.);
            b.h44 = 0;
            let paths = [a, b];
            let mut driver = rider(rows(), Profile::default());
            ride(&mut driver, &paths, 0..60, Vec3::Z);
            driver.path()
        };
        assert_eq!(branching(&|_| {}), 1, "takes b, the lower score");
        assert_eq!(branching(&|a| put_trick(a, 10, 128, None)), 0, "an ollie 50 frames ahead");
        assert_eq!(branching(&|a| put_trick(a, 3, 6, Some(9))), 0, "grinding");
    }

    /// Mode 1 varies a flip (0x823f70d8: no linked start, path's end) by the profile's weights (0x823eede0); a variant
    /// pops as its +8 row (kickflip2 -> kickflip) and holds (HoldPattern, 0x823f6ad8) from the next frame until the
    /// skater scores it or lands (0x823f7bd8).
    #[test]
    fn a_varied_flip_pops_its_base_and_holds_until_the_variant_scores() {
        let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
        put_trick(&mut a, 10, 96, None);
        let paths = [a];
        let varied = || rider(rows(), Profile { regular: vec![(97, 1.)], ..Profile::default() });
        let mut driver = varied();
        let steps = ride(&mut driver, &paths, 0..101, Vec3::Z);
        for name in ["Trick", "kickflip", "TrickHeight", "DontMirrorTrick"] {
            assert_eq!(value(&steps[99], name), Some(1.), "{name}");
        }
        assert_eq!((value(&steps[99], "kickflip2"), value(&steps[99], "HoldPattern")), (None, None));
        assert_eq!(value(&steps[100], "HoldPattern"), Some(1.));
        let scored = skate_core::animation::skeleton_input::name::encode(b"kickflip2");
        let step = driver.step(&paths, Body { trick: Some(scored), ..body(at(101), Vec3::Z, Vec3::Z * 6.) }, &[], None);
        assert_eq!(value(&step, "HoldPattern"), None, "scored");
        let mut driver = varied();
        ride(&mut driver, &paths, 0..101, Vec3::Z);
        let air = driver.step(&paths, Body { airborne: true, ..body(at(101), Vec3::Z, Vec3::Z * 6.) }, &[], None);
        assert_eq!(value(&air, "HoldPattern"), Some(1.), "airborne");
        assert_eq!(value(&ride(&mut driver, &paths, 102..103, Vec3::Z)[0], "HoldPattern"), None, "landed");
    }

    /// A recorded variant pops nothing (0x823f7528: its +8 row is another flip), nor a flip without a scorable row
    /// (0x823f6938).
    #[test]
    fn a_variant_node_or_missing_row_pops_nothing() {
        for (trick, missing) in [(97, None), (128, Some(128))] {
            let mut a = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
            put_trick(&mut a, 10, trick, None);
            let paths = [a];
            let mut tricks = rows();
            if let Some(i) = missing {
                tricks[i] = None;
            }
            let mut driver = rider(tricks, Profile::default());
            let steps = ride(&mut driver, &paths, 0..101, Vec3::Z);
            assert!(steps.iter().all(|s| value(s, "Trick").is_none()), "{trick}");
        }
    }

    /// P10r-105 (0x8246DB50 / 0x8246DE38): a Skate 3 leader on his board sends a record every frame: S_max's board
    /// frame (the path's), its position, its step x 60 (6 m/s; no band, no avoider), flags 0xF0000000, vectors 8
    /// splat(-1).
    #[test]
    fn a_leaders_record_is_his_samples_frame_and_speed() {
        let paths = [line("a", 30, Vec3::ZERO, Vec3::Z, 6.)];
        let here = body(Vec3::new(0., 0., 3.), Vec3::Z, Vec3::Z * 6.);
        let mut leader = Driver::skate3(&paths, &here, None).unwrap();
        let r = leader.step(&paths, here, &[], None).record.expect("a record every frame");
        let f = |i: usize| Vec3::from_slice(&r.vectors[i].map(f32::from_bits)[..3]);
        assert_eq!(r.flags, 0xF000_0000);
        assert_eq!(r.vectors[8], [(-1f32).to_bits(); 4]);
        let s = leader.recovery.s_max().expect("S_max");
        assert!(f(3).distance(point(&paths[0], s)) < 1e-4, "{:?}", f(3));
        assert!(f(4).distance(Vec3::Z * 6.) < 1e-3, "{:?}", f(4));
        // The frame is the sample's board quaternion as its packed bytes carry it (0x82459B48 / 0x82459BF0).
        let q = crate::skate3_sample::sample(&paths[0], s).board();
        assert!(f(2).distance(q * Vec3::Z) < 1e-5 && f(0).distance(q * Vec3::X) < 1e-5, "{:?} {:?}", f(0), f(2));
        assert!(f(2).distance(Vec3::Z) < 0.03, "{:?}", f(2));
    }

    /// P10r-SAMPLE (0x82454DB0): a Skate 3 leader's record puts him on retail's sample, the Hermite through its two
    /// nodes with their steps x the segment's ticks as tangents: on a 5 m circle recorded at 6 m/s with nodes 20 frames
    /// (2 m of arc) apart, the point halfway between two nodes is on the circle at 6 m/s, where their chord runs 10 cm
    /// inside it at 5.88.
    #[test]
    fn a_leaders_record_rides_the_hermite_not_the_chord() {
        let paths = [arc("a", 12, 5., 6.)];
        let mid = Sample { node: 3, frac: 0.5 };
        let here = body(point(&paths[0], mid), Vec3::Z, Vec3::ZERO);
        let mut leader = Driver::skate3(&paths, &here, None).unwrap();
        leader.at = mid;
        let r = leader.path_record(&paths[0], &here, 0.);
        let f = |i: usize| Vec3::from_slice(&r.vectors[i].map(f32::from_bits)[..3]);
        assert!((f(3).length() - 5.).abs() < 0.002, "{:?}: {} m from the centre", f(3), f(3).length());
        assert!((f(4).length() - 6.).abs() < 0.01, "{} m/s", f(4).length());
    }

    /// P10r-DE38 (0x8246DB50's gate 0x8246DC24..DD04, 0x8246DE38's on-foot branch 0x8246E0F0..E21C): a Skate 3 leader
    /// on foot (ctrl+0x39A), his timed tracking on (ctrl+0x398) and on the ground, past his path's node 3 (ctrl+0x3A9)
    /// and not skitching, gets 0x8246DE38's record: S_max's point and paced step; flags bit 25 (on foot), 31, and 28-30
    /// by his corridor: 0.7 m off a 1 m corridor, inside it (ctrl+0x3A4) but not within 0.6 of its narrowest
    /// (ctrl+0x3B0), past the 0.4 m line with no avoider aim (ctrl+0x3B1, 0x3A5), its position alone (30): 0xC2000000.
    /// Then 1.5 m off, outside it, his tracking stops (0x8246DC90..DCA8). Before node 3 the record is bit 25 alone.
    #[test]
    fn an_on_foot_leaders_record_follows_his_sample_past_node_3() {
        let paths = [line("a", 30, Vec3::ZERO, Vec3::Z, 6.)];
        let foot = |at: Vec3| Body { foot_landed: true, off_board: true, ..body(at, Vec3::Z, Vec3::ZERO) };
        let mut leader = Driver::skate3(&paths, &foot(Vec3::new(0.7, 0., 6.3)), None).unwrap();
        let r = leader.step(&paths, foot(Vec3::new(0.7, 0., 6.3)), &[], None).record.unwrap();
        assert_eq!(r.flags, 0xC200_0000, "{:#x}", r.flags);
        let s = crate::skate3_sample::sample(&paths[0], leader.recovery.s_max().unwrap());
        assert_eq!(r.vectors[3].map(f32::from_bits)[..3], s.pos.to_array());
        assert!((Vec3::from_slice(&r.vectors[4].map(f32::from_bits)[..3]) - s.step * 60.).length() < 1e-4);
        let r = leader.step(&paths, foot(Vec3::new(1.5, 0., 6.4)), &[], None).record.unwrap();
        assert_eq!((r.flags, r.vectors[3]), (0x0200_0000, [0; 4]));
        assert!(!leader.recovery.timed, "1.5 m off, outside his corridor, his tracking stops");
        let mut early = Driver::skate3(&paths, &foot(Vec3::new(0.7, 0., 2.3)), None).unwrap();
        let r = early.step(&paths, foot(Vec3::new(0.7, 0., 2.3)), &[], None).record.unwrap();
        assert_eq!((r.flags, r.vectors[3]), (0x0200_0000, [0; 4]));
    }

    /// P10r-DA18 (0x8246DA18 in 0x8246DB50): with S_max on a launch record (ExtendedNodeData +0x27 bit 0) a Skate 3
    /// leader's record carries its trajectory: bit 26, vectors 5-8 its launch position and velocity, gravity (0, -9.8,
    /// 0, 0) and splat(-1) (0x82453870), vector 9 its third vector; and bit 27 with a grind's takeoff (score type 5,
    /// bs_50_50) two nodes on (0x824551C0 from S_max's node - 1). With no grind ahead, bit 26 alone.
    #[test]
    fn a_leaders_record_on_a_launch_carries_its_trajectory() {
        let launch = |grind: bool| {
            let mut path = line("a", 30, Vec3::ZERO, Vec3::Z, 6.);
            path.state[8] = if grind { 1 } else { 0 };
            path.tricks = serde_json::from_value(serde_json::json!([
                {"node": 6, "trick": 128, "launch": true, "pos": [0.5, 1.5, 6.], "vel": [0., 3., 6.], "aux": [0., 0.85, 0.]},
                {"node": 8, "trick": 7}
            ]))
            .unwrap();
            let paths = [path];
            let here = body(Vec3::new(0., 0., 6.2), Vec3::Z, Vec3::Z * 6.);
            let mut leader = Driver::skate3(&paths, &here, None).unwrap();
            leader.at = Sample { node: 6, frac: 0.2 };
            leader.path_record(&paths[0], &here, 0.)
        };
        let r = launch(true);
        assert_eq!(r.flags, 0xFC00_0000, "{:#x}", r.flags);
        let v = |i: usize| r.vectors[i].map(f32::from_bits);
        assert_eq!((v(5), v(6), v(7), v(9)), ([0.5, 1.5, 6., 0.], [0., 3., 6., 0.], [0., -9.8, 0., 0.], [0., 0.85, 0., 0.]));
        assert_eq!(r.vectors[8], [(-1f32).to_bits(); 4]);
        assert_eq!(launch(false).flags, 0xF400_0000);
    }

    /// P10r-105 (0x8246DE38's held case): more than 10 m from his sample (ctrl+0x33C) his record holds his deck where
    /// it is (0x8246DD40), at rest.
    #[test]
    fn far_from_his_sample_his_record_holds_his_deck() {
        let paths = [line("a", 30, Vec3::ZERO, Vec3::Z, 6.)];
        let here = body(Vec3::new(12., 0., 3.), Vec3::Z, Vec3::ZERO);
        let mut leader = Driver::skate3(&paths, &here, None).unwrap();
        let r = leader.step(&paths, here, &[], None).record.unwrap();
        assert_eq!(r.flags, 0xF000_0000);
        assert_eq!(r.vectors[3].map(f32::from_bits), [12., 0., 3., 1.]);
        assert_eq!(r.vectors[4], [0; 4]);
    }

    /// P10r-105 (the hold's record, 0x824702AC with 0x8246DD40): while he bails his record holds his deck where the
    /// bail began, taken again only past 3 m; flags 0xF0000000, off his board 0x02000000.
    #[test]
    fn the_hold_record_holds_his_deck_where_his_bail_began() {
        let paths = [line("a", 30, Vec3::ZERO, Vec3::Z, 6.)];
        let mut leader = Driver::skate3(&paths, &body(Vec3::new(0., 0., 3.), Vec3::Z, Vec3::ZERO), None).unwrap();
        let mut held = |z: f32, foot: bool| {
            let down = Body { bailing: true, foot_landed: foot, ..body(Vec3::new(0., 0., z), Vec3::Z, Vec3::ZERO) };
            let r = leader.step(&paths, down, &[], None).record.unwrap();
            (r.flags, r.vectors[3].map(f32::from_bits)[2])
        };
        assert_eq!(held(3., false), (0xF000_0000, 3.));
        assert_eq!(held(5.5, false), (0xF000_0000, 3.), "2.5 m on, still where it began");
        assert_eq!(held(6.5, false), (0xF000_0000, 6.5), "past 3 m, taken again");
        assert_eq!(held(6.5, true).0, 0x0200_0000);
    }
}
