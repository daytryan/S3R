//! A Skate 3 leader's ObstacleAvoider and stuck recovery (TU3 AIController; 1108d P10r). Retail's leader has no frame
//! watchdog: [`Recovery`] is his controller's progress-based stuck detector (0x8246C930 -> 0x82468240), its modes
//! (0x8246F818: 2 re-sync, 3 teleport ahead, 4 walk, 5 bail, 6 node + 2) and the off-path request (0x8246D3C0 ->
//! 0x82468DD8); [`Avoider`] is the brain at ctrl+8 (0x82465578 and its four sources), whose states raise or cap his
//! speed target (0x82470830), move his steering target (0x82464E30), skitch a car going his way (GrabWorld) and, at a
//! DMO in his way, feed the recovery (states 6 and 7). Offline only ([0x830CFE5C]+0x260): online the avoider has no
//! records and the recovery never acts. Values from ai_skater/default (skatercollections.vlt).
//! Not written: the two pad bits retail sets in states 2 and 3 (AI frame 0x8246FB98 / 0x8246FBCC): two image-wide scans
//! of TU3 find no reader, so they have no effect.
use crate::skate2_rider::{Path, Sample, advance};
use bevy::prelude::*;
use skate_core::scoring::catalog::IDENTIFIERS;

/// ai_skater/default Hash_8EF4FB9D11A9358A: the avoider's margin, 0x824550B0's and the lateral one (0x82462448,
/// 0x824629A8).
pub(crate) const MARGIN: f32 = 0.5;
/// ai_skater/default Hash_C373BAC23C5881FA: added to the pass speeds (0x82463200).
const CROSSING: f32 = 1.0;
/// The lightest DMO the avoider sees (0x82464448 against the tuning holder's +0xEC row: class 9F862C2EAA016CE5 row
/// default, layout +0x8C = Hash_9AB57B38D5BB9449).
pub(crate) const DMO_MASS: f32 = 5.5;
/// Corridor half-widths are bytes in 0.02 m (node +37 / +38; 0x82459EF0).
const WIDTH_UNIT: f32 = 0.02;
/// Skate 3's EScorableID rows (0x820862A8).
const TRICKS: i32 = 332;
const RECORDS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Ped = 2,
    Skater = 3,
    Car = 4,
    Dmo = 5,
}

/// An obstacle as a source hands it to the sector test (the param of 0x82462018).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Obstacle {
    pub kind: Kind,
    pub pos: Vec3,
    pub vel: Vec3,
    /// param+0x20: its At.
    pub ahead: Vec3,
    /// Rows right, up, at, translation (param+0x50; boxes).
    pub rows: [Vec3; 4],
    /// Its bounds in its own frame (param+0x30 / +0x40; boxes).
    pub min: Vec3,
    pub max: Vec3,
    /// param+0x94 width, +0x98 length, +0x9C height.
    pub size: [f32; 3],
    pub radius: f32,
    /// The distance its source measured.
    pub dist: f32,
}

impl Obstacle {
    /// 0x82464968 / 0x824620A8: another skater within 8 m (d^2 < 64).
    pub(crate) fn skater(ai: Vec3, pos: Vec3, vel: Vec3, at: Vec3) -> Option<Self> {
        let d2 = ai.distance_squared(pos);
        (d2 < 64.).then(|| Self {
            kind: Kind::Skater,
            pos,
            vel,
            ahead: at,
            rows: [Vec3::X, Vec3::Y, at, pos],
            min: pos - Vec3::splat(0.7),
            max: pos + Vec3::splat(0.7),
            size: [0.75, 1., 1.8],
            radius: 0.7,
            dist: d2.sqrt(),
        })
    }
    /// 0x82464968's second record for a skater whose state flag [..+0x1C]+0x3B is set, within 8 m. Inactive in TU3:
    /// that flag is physics flag 0x9A4 bit 18 (0x82DB7500), set from [char+0x770] bit 0x40000000 (0x82593814 ->
    /// 0x82BDC628 / 0x82DB4648), whose only writer 0x82592390 is virtual slot 63 of the character's +0x3C interface
    /// (thunk 0x825948A8; vtables 0x82300910 / 0x82306320) with no call site on a character among TU3's nine slot-0xFC
    /// calls; or from [phys+0x758], only ever cleared (0x82DB1688). So no source feeds it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn second(ai: Vec3, pos: Vec3, vel: Vec3, at: Vec3) -> Option<Self> {
        let d2 = ai.distance_squared(pos);
        (d2 < 64.).then(|| Self {
            kind: Kind::Skater,
            pos,
            vel,
            ahead: at,
            rows: [Vec3::X, Vec3::Y, Vec3::Z, Vec3::ZERO],
            min: Vec3::new(pos.x - 0.75, 0., pos.z - 0.75),
            max: Vec3::new(pos.x + 0.75, 1.5, pos.z + 0.75),
            size: [1.5, 1.5, 0.],
            radius: 0.75,
            dist: d2.sqrt(),
        })
    }
    /// 0x82463C08: a pedestrian within 8 m (LivingWorld+0x10's query), box +-w/2, 0..1.6, +-l/2 in his frame (width,
    /// length: vcalls +0xA4 / +0xAC), radius half its diagonal.
    /// shortcut: the engine has no Skate 3 pedestrians, so nothing calls it; feed it when they exist.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn ped(pos: Vec3, vel: Vec3, at: Vec3, rows: [Vec3; 4], wl: [f32; 2], dist: f32) -> Option<Self> {
        let (min, max) = (Vec3::new(-wl[0] * 0.5, 0., -wl[1] * 0.5), Vec3::new(wl[0] * 0.5, 1.6, wl[1] * 0.5));
        (dist <= 8.).then(|| Self {
            kind: Kind::Ped,
            pos,
            vel,
            ahead: at,
            rows,
            min,
            max,
            size: [wl[0], wl[1], 0.],
            radius: (max - min).length() * 0.5,
            dist,
        })
    }
    /// 0x82464000: a car within 20 m (`dist`, its distance from the leader), its model bounds in its frame, its width
    /// and length (vcalls +0xA4 / +0xAC).
    pub(crate) fn car(pos: Vec3, vel: Vec3, at: Vec3, rows: [Vec3; 4], bounds: (Vec3, Vec3), wl: [f32; 2], dist: f32) -> Option<Self> {
        (dist <= 20.).then(|| Self {
            kind: Kind::Car,
            pos,
            vel,
            ahead: at,
            rows,
            min: bounds.0,
            max: bounds.1,
            size: [wl[0], wl[1], 0.],
            radius: (bounds.1 - bounds.0).length() * 0.5,
            dist,
        })
    }
    /// 0x82464448: a DMO of at least [`DMO_MASS`] within 16 m, placed at its bounds' world centre. `mass`: its
    /// livingworld_dynamicobject_characteristics row's Mass ([X+0xD0]+0x130, the class layout's +0x130). The source's
    /// skip of unmoved DMOs (0x82464350) needs brain+0x9C 1 (or 2 in some challenges): a SpawnAIAtLocation leader's
    /// is 0 (0x8245D7C8 -> 0x82592098 with r4 = 0), so it never skips.
    pub(crate) fn dmo(ai: Vec3, mass: f32, vel: Vec3, rows: [Vec3; 4], bounds: (Vec3, Vec3), wl: [f32; 2]) -> Option<Self> {
        let c = (bounds.0 + bounds.1) * 0.5;
        let pos = rows[0] * c.x + rows[1] * c.y + rows[2] * c.z + rows[3];
        let dist = ai.distance(pos);
        (mass >= DMO_MASS && dist <= 16.).then(|| Self {
            kind: Kind::Dmo,
            pos,
            vel,
            ahead: rows[2],
            rows,
            min: bounds.0,
            max: bounds.1,
            size: [wl[0], wl[1], 0.],
            radius: (bounds.1 - bounds.0).length() * 0.5,
            dist,
        })
    }
}

/// The leader as his avoider reads him.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ai {
    pub pos: Vec3,
    /// ctrl+0x70: his velocity (0x8246BCF8: the position step x 60).
    pub vel: Vec3,
    /// ctrl+0x80: his board's At.
    pub forward: Vec3,
    /// His matrix row 1, the sector test's axis.
    pub up: Vec3,
    /// ctrl+0x330.
    pub node: usize,
    /// ctrl+0x360 (0x8246CCC8): his distance from the path over that side's width, signed by the side.
    pub lateral: f32,
    /// ctrl+0x398: his timed tracking runs (the car test then reads the recording 3 nodes ahead, 0x82462ED0).
    pub timed: bool,
    /// +0x1760: the recording's speed at his 2-frame point.
    pub recorded: f32,
    /// +0x1777 = ctrl+0x31C && +0x31D: an ollie or flip starts within 60 frames.
    pub pop_ahead: bool,
    /// The skater flag [..+0x1C]+0x47 (no state 7 while set; UNTRACED meaning).
    pub held: bool,
}

/// A retail path sample (0x82459EF0 on 0x82454DB0, skate3_sample): point, step, up (the recording's skater
/// orientation) and the half-widths, the sample's bytes x 0.02 m (+0x30 the negative side, +0x34 the positive).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    pub at: Sample,
    pub pos: Vec3,
    pub dir: Vec3,
    pub up: Vec3,
    pub widths: [f32; 2],
}

pub(crate) fn spot(path: &Path, at: Sample) -> Spot {
    let p = crate::skate3_sample::sample(path, at);
    Spot { at, pos: p.pos, dir: p.step, up: p.skater() * Vec3::Y, widths: p.widths.map(|w| w as f32 * WIDTH_UNIT) }
}

/// 0x82454798: the point `offset` across from `pos` along cross(dir, up), scaled by `width` when positive.
pub(crate) fn across(pos: Vec3, dir: Vec3, up: Vec3, offset: f32, width: f32) -> Vec3 {
    if dir.length_squared() <= 1e-5 {
        return pos;
    }
    let side = dir.normalize().cross(up);
    pos + if width > 0. { side * width } else { side } * offset
}

/// 0x8245A100: `s` moved `offset` across its corridor, by the width of that side.
fn shifted(s: &Spot, offset: f32) -> Vec3 {
    across(s.pos, s.dir, s.up, offset, if offset < 0. { s.widths[0] } else { s.widths[1] })
}

/// 0x8246B9C0: the climb from `b` to `a` over their horizontal distance (0 under 1 mm).
pub(crate) fn slope(a: Vec3, b: Vec3) -> f32 {
    let h = Vec2::new(a.x - b.x, a.z - b.z).length();
    if h > 0.001 { (a.y - b.y) / h } else { 0. }
}

fn later(a: Sample, b: Sample) -> bool {
    a.node > b.node || (a.node == b.node && a.frac > b.frac)
}

/// 0x824568E0 (0x824567B8): the signed frames from `a` to `b` along the recording.
pub(crate) fn frames(path: &Path, a: Sample, b: Sample) -> f32 {
    let ahead = |a: Sample, b: Sample| {
        let t = |k: usize| path.ticks.get(k).copied().unwrap_or(0) as f32;
        let mut sum: f32 = (a.node + 1..=b.node).map(t).sum();
        if a.node + 1 < path.pos.len() {
            sum -= t(a.node + 1) * a.frac;
        }
        if b.node + 1 < path.pos.len() {
            sum += t(b.node + 1) * b.frac;
        }
        sum
    };
    if later(b, a) {
        ahead(a, b)
    } else if later(a, b) {
        -ahead(b, a)
    } else {
        0.
    }
}

/// 0x82455E88: the nearest node to `pos` from `from` on, forward only, within 180 ticks (strict `<`).
pub(crate) fn nearest_node(path: &Path, pos: Vec3, from: usize) -> usize {
    let from = from.min(path.pos.len() - 1);
    let mut best = (pos.distance_squared(Vec3::from_array(path.pos[from])), from);
    let mut ticks = 0u32;
    for k in from + 1..path.pos.len() {
        ticks += path.ticks[k] as u32;
        if ticks > 180 {
            break;
        }
        let d = pos.distance_squared(Vec3::from_array(path.pos[k]));
        if d < best.0 {
            best = (d, k);
        }
    }
    best.1
}

/// 0x82462C18's sample: 0x824563D8 at 0x82455E88's node.
pub(crate) fn project(path: &Path, pos: Vec3, from: usize) -> Sample {
    project_at(path, pos, nearest_node(path, pos, from))
}

/// 0x82455BB0: the node nearest `pos` from `from` to `from + count` (cut at the last node), by the 3D distance to the
/// node points, strict `<` (the first of equals); None for an empty window.
pub(crate) fn window_nearest(path: &Path, pos: Vec3, from: usize, count: usize) -> Option<usize> {
    let last = (from + count).min(path.pos.len().checked_sub(1)?);
    let mut best = (f32::MAX, None);
    for k in from..=last {
        let d = pos.distance_squared(Vec3::from_array(path.pos[k]));
        if d < best.0 {
            best = (d, Some(k));
        }
    }
    best.1
}

/// 0x82455108: the node of the whole path nearest `pos`, as [`window_nearest`] (StartPath 0x824689C0, the path-end
/// pick through it, the re-sync 0x8246D168).
pub(crate) fn global_nearest(path: &Path, pos: Vec3) -> Option<usize> {
    window_nearest(path, pos, 0, path.pos.len())
}

/// 0x824563D8: `pos` on the two segments at `node` (0x824562E0's unclamped 3D parameters, 1 on a zero-length one):
/// on both, the earlier when its far node is strictly nearer, else the later (0x824561D8); on one, that one; on
/// neither, (node - 1, 0) when short of the earlier, (node, 1) past the later, else (node, 0). The first node has
/// only its later segment, the last only its earlier, each clamped.
pub(crate) fn project_at(path: &Path, pos: Vec3, node: usize) -> Sample {
    let len = path.pos.len();
    if len < 2 {
        return Sample { node: 0, frac: 0. };
    }
    let n = node.min(len - 1);
    let p = |k: usize| Vec3::from_array(path.pos[k]);
    let t = |k: usize| {
        let v = p(k + 1) - p(k);
        if v.length_squared() > 1e-6 { (pos - p(k)).dot(v) / v.length_squared() } else { 1. }
    };
    if n == 0 {
        return Sample { node: 0, frac: t(0).clamp(0., 1.) };
    }
    if n + 1 >= len {
        return Sample { node: n - 1, frac: t(n - 1).clamp(0., 1.) };
    }
    let (tp, tn) = (t(n - 1), t(n));
    let on = |x: f32| (0. ..=1.).contains(&x);
    match (on(tp), on(tn)) {
        (true, true) if pos.distance_squared(p(n - 1)) < pos.distance_squared(p(n + 1)) => Sample { node: n - 1, frac: tp },
        (true, true) | (false, true) => Sample { node: n, frac: tn },
        (true, false) => Sample { node: n - 1, frac: tp },
        (false, false) if tp < 0. => Sample { node: n - 1, frac: 0. },
        (false, false) => Sample { node: n, frac: if tn > 1. { 1. } else { 0. } },
    }
}

fn category(trick: i32) -> i32 {
    if (0..TRICKS).contains(&trick) { IDENTIFIERS[trick as usize].2 as i32 } else { 0 }
}

/// 0x82455348: a trick start that restarts the calm count (categories 5, 8 and 9, and tricks 0x3C, 0x43-0x45 of 4).
fn hard_start(trick: i32) -> bool {
    match category(trick) {
        4 => matches!(trick, 0x3C | 0x43..=0x45),
        5 | 8 | 9 => true,
        _ => false,
    }
}

/// 0x82455728: where a reposition at `node` lands: from `node` on, the first of three calm nodes in a row (over 45
/// ticks after a trick start, over 15 after the air, under 45 degrees, no trick running but a grind or a manual,
/// categories 4 and 8), the counters run from node 0; none: the last node.
pub(crate) fn landing(path: &Path, node: usize) -> usize {
    let len = path.pos.len();
    let (mut since_trick, mut since_air, mut cat) = (7200u32, 7200u32, 0i32);
    let mut tally = |k: usize| {
        let ext = path.tricks.iter().find(|t| t.node == k);
        let ticks = path.ticks[k] as u32;
        since_trick = if ext.is_some_and(|t| t.launch) {
            0
        } else if path.state[k] == 1 && ext.is_some_and(|t| hard_start(t.trick)) {
            7200
        } else {
            since_trick + ticks
        };
        since_air = if path.flags[k] & 0x04 != 0 { 0 } else { since_air + ticks };
        match path.state[k] {
            1 => cat = ext.map_or(0, |t| category(t.trick)),
            2 => cat = 0,
            _ => {}
        }
        (since_trick, since_air, cat)
    };
    for k in 0..node.min(len) {
        tally(k);
    }
    let mut run = None;
    for k in node.min(len)..len {
        let (t, a, c) = tally(k);
        let s = Vec3::from_array(path.step[k]);
        let flat = s.x * s.x + s.z * s.z;
        let steep = if flat > 0.001 { s.y * s.y / flat } else { 0. };
        if t > 45 && a > 15 && steep < 1. && matches!(c, 0 | 4 | 8) {
            let (first, n) = run.map_or((k, 1), |(f, n)| (f, n + 1));
            if n > 2 {
                return first;
            }
            run = Some((first, n));
        } else {
            run = None;
        }
    }
    len - 1
}

/// One avoider record (0x170 bytes at brain+0x50; 0x824636B0 and its helpers).
#[derive(Clone, Copy, Debug)]
struct Record {
    kind: Kind,
    /// +0x90: the path sample at it; +0x110 / +0x118 the nearest and furthest path points its box covers.
    at: Spot,
    near: Sample,
    far: Sample,
    /// +0x150 / +0x154: its span across the corridor (-1 to 1 is the corridor); +0x158 its height.
    lo: f32,
    hi: f32,
    height: f32,
    /// +0x160: the time to contact.
    ttc: f32,
    /// +0x148 / +0x14C: the speed that passes in front of it, behind it (+0x169 / +0x16A).
    front: Option<f32>,
    behind: Option<f32>,
    /// +0x167 closing, +0x168 close, +0x16B in the corridor, +0x16D a car ahead going his way.
    closing: bool,
    close: bool,
    overlap: bool,
    car_ahead: bool,
}

/// 0x82463A40: the sector test; the angle off his At, or None.
fn sector(ai: &Ai, o: &Obstacle) -> Option<f32> {
    let off = o.pos - ai.pos + ai.forward * o.radius;
    if off.length_squared() < 1e-4 {
        return None;
    }
    let a = crate::skate2_rider::signed_angle(ai.forward, off, ai.up);
    (a.abs() < 0.698_131_7 || (a.abs() < 1.535_889_7 && o.dist - o.radius < 1.8)).then_some(a)
}

fn record(path: &Path, ai: &Ai, o: &Obstacle, angle: f32) -> Record {
    // +0x16C: moving along his line (0x8296EBB0 folded to [0, pi/2], under 36 degrees).
    let (u, v) = (o.ahead.normalize_or_zero(), ai.vel.normalize_or_zero());
    let mut fold = u.dot(v).clamp(-1., 1.).acos();
    if fold >= std::f32::consts::FRAC_PI_2 {
        fold = std::f32::consts::PI - fold;
    }
    let parallel = fold.abs() < 0.628_318_55;
    // 0x82462C18.
    let at = spot(path, project(path, o.pos, ai.node));
    let mut r = Record {
        kind: o.kind,
        at,
        near: at.at,
        far: at.at,
        lo: 0.,
        hi: 0.,
        height: 0.,
        ttc: f32::MAX,
        front: None,
        behind: None,
        closing: false,
        close: false,
        overlap: false,
        car_ahead: false,
    };
    if matches!(o.kind, Kind::Car | Kind::Dmo) {
        boxed(&mut r, path, ai, o);
    } else {
        pointed(&mut r, o, parallel);
    }
    // 0x82462D00.
    let next = o.pos + o.vel / 60. - (ai.pos + ai.vel / 60.);
    let closing = (o.dist - next.length()) * 60.;
    if closing > 0. {
        r.closing = true;
        let gap = o.dist - (0.5 * if parallel { o.size[1] } else { o.size[0] } + MARGIN);
        r.ttc = if gap > 0. { gap / closing } else { 0. };
    }
    // 0x82462ED0.
    if o.kind == Kind::Car {
        let mine = if ai.timed {
            Vec3::from_array(path.step[(ai.node + 3).min(path.step.len() - 1)]) * 60.
        } else {
            ai.vel
        };
        let to = o.pos - ai.pos;
        if o.vel.length() >= 1e-4 && mine.length() >= 1e-4 {
            let c1 = (mine.dot(to) / (to.length() * mine.length())).clamp(-1., 1.);
            let c2 = (o.vel.dot(mine) / (mine.length() * o.vel.length())).clamp(-1., 1.);
            r.car_ahead = c1 > 0.8 && c2 > 0.8;
        }
    }
    if r.closing && r.overlap {
        crossing(&mut r, ai, o, parallel);
        let (near, far) = if o.kind == Kind::Dmo { (14., 14.) } else { (2.2, 6.) };
        let edge = o.dist - 0.5 * if parallel { o.size[1] } else { o.size[0] };
        r.close = edge < near || (edge < far && angle.abs() < 0.314_159_27);
    }
    r
}

/// 0x82462448: a box against his corridor, corner by corner.
fn boxed(r: &mut Record, path: &Path, ai: &Ai, o: &Obstacle) {
    let half = o.size[0].max(o.size[1]).max(o.size[2]) * 0.5 + MARGIN;
    let off = o.pos - r.at.pos;
    let side = if r.at.dir.length_squared() > 1e-5 { r.at.dir.normalize().cross(r.at.up) } else { Vec3::ZERO };
    let w = if off.dot(side) > 0. { r.at.widths[1] } else { r.at.widths[0] };
    if off.length_squared() >= (w + half) * (w + half) {
        return;
    }
    let (mut lo, mut hi, mut height) = (10_000f32, -10_000f32, 0f32);
    for i in 0..8 {
        let c = Vec3::new(
            if i & 1 == 0 { o.min.x } else { o.max.x },
            if i & 2 == 0 { o.min.y } else { o.max.y },
            if i & 4 == 0 { o.min.z } else { o.max.z },
        );
        let world = o.rows[0] * c.x + o.rows[1] * c.y + o.rows[2] * c.z + o.rows[3];
        let s = spot(path, project(path, world, ai.node));
        if later(s.at, r.far) {
            r.far = s.at;
        }
        if later(r.near, s.at) {
            r.near = s.at;
        }
        let v = world - s.pos;
        if v.y <= -0.5 || v.y >= 10. {
            continue;
        }
        let flat = Vec3::new(v.x, 0., v.z);
        let d = flat.length();
        let right = flat.dot(s.dir.cross(Vec3::Y)) > 0.;
        let inside = d < MARGIN;
        let (signed, w0, w1) = if right {
            (d, if inside { s.widths[0] } else { s.widths[1] }, s.widths[1])
        } else {
            (-d, s.widths[0], if inside { s.widths[1] } else { s.widths[0] })
        };
        let (a, b) = (MARGIN - signed, signed + MARGIN);
        lo = lo.min(if w0 > 1e-4 { -a / w0 } else { -a });
        hi = hi.max(if w1 > 1e-4 { b / w1 } else { b });
        height = height.max(v.y);
    }
    (r.lo, r.hi, r.height) = (lo, hi, height);
    r.overlap = lo <= 1. && hi >= -1.;
}

/// 0x824629A8: a skater or pedestrian against his corridor.
fn pointed(r: &mut Record, o: &Obstacle, parallel: bool) {
    let h = 0.5 * if parallel { o.size[0] } else { o.size[1] } + MARGIN;
    let w = r.at.widths[0].max(r.at.widths[1]);
    let off = o.pos - r.at.pos;
    if off.length_squared() >= (w + h) * (w + h) {
        return;
    }
    r.overlap = true;
    let d = off.length();
    let s = if off.dot(r.at.dir.normalize_or_zero().cross(Vec3::Y)) < 0. { -d } else { d };
    (r.lo, r.hi) = if w > 1e-4 { ((s - h) / w, (s + h) / w) } else { (s - h, s + h) };
    r.height = o.size[2];
}

/// 0x82463200: where his line and the obstacle's cross, the speeds that pass in front of it and behind it.
fn crossing(r: &mut Record, ai: &Ai, o: &Obstacle, parallel: bool) {
    let (ov, av) = (o.vel, ai.vel);
    let (os, as_) = (ov.length(), av.length());
    if os < 0.001 || as_ < 0.001 {
        return;
    }
    let t = (o.pos - ai.pos).dot(av) / av.length_squared();
    let lateral = (ai.pos + av * t - o.pos).length();
    if lateral < 0.001 {
        return;
    }
    let sin = (ov.dot(av) / (as_ * os)).clamp(-1., 1.).acos().sin();
    if sin < 1e-4 {
        return;
    }
    let tau = lateral / sin / os;
    let to_cross = o.pos + ov * tau - ai.pos;
    let reach = to_cross.length();
    let behind_him = reach > 0.001 && to_cross.dot(av) < 0.;
    let clear = 0.5 * if parallel { o.size[0] } else { o.size[1] } + MARGIN;
    if lateral > clear + 1e-4 || (behind_him && lateral > MARGIN) {
        let v = if behind_him { 0. } else { reach / ((lateral - clear) / sin / os) };
        r.front = Some(v + CROSSING);
    }
    let pass = (lateral + clear) / sin / os;
    let go = (reach - 0.5 * if parallel { o.size[1] } else { o.size[0] }).max(0.);
    r.behind = Some((go / pass - CROSSING).max(0.));
}

/// 0x82461DC8: [a, b] taken out of the free spans (at most 8).
fn subtract(gaps: &mut Vec<(f32, f32)>, a: f32, b: f32) {
    let mut out = Vec::with_capacity(8);
    let mut split = None;
    let mut keep = Vec::with_capacity(gaps.len());
    for g in gaps.iter_mut() {
        if a <= g.0 && b >= g.1 {
            keep.push(false);
            continue;
        }
        if a > g.0 && b < g.1 {
            split = Some((b, g.1));
            g.1 = a;
        } else {
            if a <= g.0 && b >= g.0 {
                g.0 = b;
            }
            if a <= g.1 && b >= g.1 {
                g.1 = a;
            }
        }
        keep.push(true);
    }
    for (g, k) in gaps.iter().zip(keep) {
        if !k {
            continue;
        }
        if let Some(s) = split.filter(|s| s.0 < g.0) {
            if out.len() < 8 {
                out.push(s);
            }
            split = None;
        }
        if out.len() < 8 {
            out.push(*g);
        }
    }
    if let Some(s) = split.filter(|_| out.len() < 8) {
        out.push(s);
    }
    *gaps = out;
}

/// The ObstacleAvoider (brain = [ctrl+8]), rebuilt every frame (0x8246D7E8..0x8246D874).
#[derive(Clone, Debug, Default)]
pub(crate) struct Avoider {
    records: Vec<Record>,
    /// +0x1770.
    pub state: u8,
    /// +0x176C: the steering offset across the corridor (states 3 and 4).
    pub steer: f32,
    /// +0x1760 / +0x1764 / +0x1768: the recorded speed, the speed passing in front of all, behind all.
    recorded: f32,
    front: f32,
    behind: f32,
    /// +0x1777.
    stop_ok: bool,
    /// +0x1754 / +0x1758: the record the states act on, the car to skitch.
    current: Option<usize>,
    car: Option<usize>,
    /// +0x1779 / +0x175C: no new car for 60 frames after one goes.
    cooldown: Option<u32>,
}

impl Avoider {
    /// One frame: the sector test and records over `obstacles` (only offline), the flags (0x82464FA8, 0x824650A0,
    /// 0x82465198) and the state machine (0x82465578).
    pub(crate) fn frame(&mut self, path: &Path, ai: &Ai, obstacles: &[Obstacle], online: bool) {
        self.records.clear();
        (self.state, self.front, self.behind, self.recorded, self.stop_ok) = (0, 0., f32::MAX, ai.recorded, ai.pop_ahead);
        if !online {
            for o in obstacles {
                if self.records.len() < RECORDS
                    && let Some(a) = sector(ai, o)
                {
                    self.records.push(record(path, ai, o, a));
                }
            }
        }
        // 0x82464FA8.
        let mut front_ok = true;
        for r in self.records.iter().filter(|r| r.closing) {
            match r.front {
                Some(v) => self.front = self.front.max(v),
                None => {
                    front_ok = false;
                    if r.close {
                        self.front = f32::MAX;
                    }
                }
            }
            match r.behind {
                Some(v) => self.behind = self.behind.min(v),
                None if r.close => self.behind = 0.,
                None => {}
            }
        }
        if self.recorded + 5. < self.front {
            front_ok = false;
            self.front = f32::MAX;
        }
        // 0x824650A0.
        match self.cooldown {
            Some(n) if n > 0 => self.cooldown = Some(n - 1),
            _ => self.cooldown = None,
        }
        let had = self.car.take();
        if self.cooldown.is_none() {
            for (i, r) in self.records.iter().enumerate().filter(|(_, r)| r.car_ahead) {
                if self.car.is_none_or(|c| later(self.records[c].at.at, r.at.at)) {
                    self.car = Some(i);
                }
            }
        }
        if had.is_some() && self.car.is_none() {
            self.cooldown = Some(60);
        }
        // 0x82465198.
        let mut gaps = vec![(-1f32, 1f32)];
        self.current = None;
        for (i, r) in self.records.iter().enumerate().filter(|(_, r)| r.overlap) {
            subtract(&mut gaps, r.lo, r.hi);
            if self.current.is_none_or(|c| later(self.records[c].at.at, r.at.at)) {
                self.current = Some(i);
            }
        }
        // 0x82465578.
        let Some(cur) = self.current.map(|c| self.records[c]) else { return };
        if let Some(car) = self.car.map(|c| self.records[c]) {
            self.state = 4;
            self.steer = ((car.lo + car.hi) * 0.5).clamp(-1., 1.);
        } else if !gaps.is_empty() {
            self.state = 3;
            self.steer = nearest_gap(&gaps, ai);
        } else if front_ok {
            self.state = 1;
        } else {
            self.state = 2;
            if cur.kind == Kind::Dmo && cur.height < 0.8 {
                self.state = if cur.ttc < 1. { 6 } else { 0 };
            }
            if self.state == 2 && self.behind < 0.1 && !self.stop_ok && cur.kind == Kind::Dmo {
                self.state = if !ai.held && cur.ttc < 1.5 { 7 } else { 0 };
            }
        }
    }

    /// 0x82470830's avoider half: state 1 at least the speed passing in front, state 2 at most the one passing
    /// behind (not with an ollie or flip ahead); none in recovery mode 4.
    pub(crate) fn speed(&self, target: f32, walking: bool) -> f32 {
        match self.state {
            _ if walking => target,
            1 if target < self.front => self.front,
            2 if target > self.behind && !self.stop_ok => self.behind,
            _ => target,
        }
    }

    /// 0x82464E30 (states 3, 4, 5): the 45-frame point moved across the corridor by [`Avoider::steer`], from the
    /// record's spot when it lies beyond the 45-frame sample, else from the later of the record's and the 15-frame.
    pub(crate) fn aim(&self, path: &Path, s15: Sample, s45: Sample) -> Option<Vec3> {
        let r = match self.state {
            3 | 5 => self.current,
            4 => self.car,
            _ => None,
        }?;
        let r = &self.records[r];
        let far = spot(path, s45);
        Some(if later(r.at.at, s45) {
            shifted(&far, self.steer)
        } else if later(r.at.at, s15) {
            shifted(&r.at, self.steer)
        } else {
            shifted(&spot(path, s15), self.steer)
        })
    }

    /// The state-2 slowdown that drops a grind or manual on the ground (0x8246D958): far below his speed and no pop
    /// ahead.
    pub(crate) fn halts(&self) -> bool {
        self.state == 2 && !self.stop_ok && self.behind < 1.
    }

    /// The furthest path point the current record covers (+0x118; record 0 without one), for state 7's reposition.
    fn far(&self) -> Option<Sample> {
        self.records.get(self.current.unwrap_or(0)).map(|r| r.far)
    }
}

/// 0x82465280: the centre of the free span nearest where he is across his corridor (strict `<`, first wins). Far
/// outside it (|ctrl+0x360| >= 2) retail measures the spans' world points from him instead (0x8258E838).
fn nearest_gap(gaps: &[(f32, f32)], ai: &Ai) -> f32 {
    let x = ai.lateral;
    let mut best = (f32::MAX, 0.);
    for &(a, b) in gaps {
        let d = if x < a { a - x } else if x > b { x - b } else { 0. };
        if d < best.0 {
            best = (d, (a + b) * 0.5);
        }
    }
    best.1
}

/// What the recovery asks of the leader this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Act {
    /// Teleport onto this node (modes 3 and 6).
    pub place: Option<usize>,
    /// Mode 2's re-sync: his path pointer moved to this node (no teleport).
    pub resync: Option<usize>,
    /// Mode 4: off the board, walking to his 30-frame point.
    pub walk: bool,
    /// Mode 5: WipeOutRequest.
    pub bail: bool,
}

/// The stuck detector and its modes (ctrl+0x210 and its controller fields).
#[derive(Clone, Debug, Default)]
pub(crate) struct Recovery {
    /// R+0x28: 0 none, 1-6 the modes.
    pub mode: u32,
    /// R+0x2C / R+0x30: frames in this mode, frames progressing in it.
    frames: u32,
    calm: u32,
    /// R+0x00: where the episode started; R+0x34 his distance from his sample last frame.
    start: Vec3,
    gap: f32,
    /// ctrl+0x260 / ctrl+0x294 / ctrl+0x2FC: his sample, a frame ahead of it at his pace, the raw projection;
    /// ctrl+0x398: the timed tracking runs.
    pub s_cur: Option<Sample>,
    s_max: Option<Sample>,
    raw: Option<Sample>,
    pub timed: bool,
    /// ctrl+0x3A9: once timed, his sample past his path's node 3 (0x8246D5B0..D5EC).
    pub past3: bool,
    /// ctrl+0x3AD, ctrl+0x390 (frame), ctrl+0x2F4 with +0x3AF, ctrl+0x38C, the clock.
    teleport: bool,
    last_teleport: Option<u64>,
    far: Option<Sample>,
    since_reset: u32,
    clock: u64,
    /// ctrl+0x378: frames he is held (0x824701F8's second branch): 30 after a whole reset, 8 after the bail timer's
    /// teleport; counted down while he is not bailing.
    pub hold: u32,
    /// ctrl+0x39C: his bail, as last read (0x8246EF78).
    pub bailing: bool,
    /// ctrl+0x37C / +0x374 / +0x370 with +0x3A8 / +0x1D: his bail's frames, its limit in seconds, the node it rejoins
    /// at, its brace made.
    bail_frames: u32,
    bail_limit: f32,
    rejoin_at: Option<usize>,
    braced: bool,
}

/// What his bail asks this frame (0x8246EF78): the node 0x8246E558 puts him on; the brace before it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BailAct {
    pub place: Option<usize>,
    pub brace: bool,
}

/// The leader as the recovery reads him.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lead {
    pub pos: Vec3,
    pub node: usize,
    /// ctrl+0x328: his signed speed.
    pub speed: f32,
    pub pinned: bool,
    /// 0x82468070: on the board on the ground, or settled off it, not pinned.
    pub controllable: bool,
    pub airborne: bool,
    pub online: bool,
}

impl Recovery {
    /// 0x82468C10: the whole reset (his frame head's on a teleport of his; 0x8246E558): all but the clock, ctrl+0x39C
    /// and +0x1D; held 30 frames (+0x378), the bail limit 2 s (+0x374).
    pub(crate) fn reset(&mut self) {
        *self = Self { clock: self.clock, bailing: self.bailing, braced: self.braced, hold: 30, bail_limit: 2., ..Self::default() };
    }

    /// 0x8246EF78, each frame after the frame head (offline: the driver's leaders are never online): his bail (the
    /// blackboard's +0x3B) starting (0x8246EE30: its frames 0, its limit clamp(5.0, 1.5, 7.9) s, its rejoin node now)
    /// or ending (the far record cleared, the brace re-armed: 0x8246F020..44). While it lasts, the timer (0x8246EA90):
    /// past the limit (its frames x the f32 1 / 60), or with its own reset (`reset_in`) under 0.1 s away, 0x8246E558
    /// puts him on that node (a whole reset; held 8 frames); once, 1 s before either, the brace (0x8246EBD8). Not
    /// bailing, his hold counts down unless `waits` (Air byte 438 with his off-board landing flag, 0x8246F08C).
    pub(crate) fn bail(&mut self, path: &Path, node: usize, bailing: bool, reset_in: Option<f32>, waits: bool) -> BailAct {
        let mut act = BailAct::default();
        let was = std::mem::replace(&mut self.bailing, bailing);
        if bailing && !was {
            (self.bail_frames, self.bail_limit) = (0, 5.);
            self.rejoin_at = Some(self.rejoin_node(path, node));
        } else if was && !bailing {
            (self.far, self.braced) = (None, false);
        }
        if !bailing {
            if self.hold > 0 && !waits {
                self.hold -= 1;
            }
            return act;
        }
        self.bail_frames += 1;
        let t = self.bail_frames as f32 * (1. / 60.);
        if t > self.bail_limit || reset_in.is_some_and(|r| r < 0.1) {
            let n = self.rejoin_at.unwrap_or_else(|| self.rejoin_node(path, node));
            self.reset();
            self.hold = 8;
            act.place = Some(n);
        } else if !self.braced && t < self.bail_limit && (reset_in.is_some_and(|r| r < 1.) || t > self.bail_limit - 1.) {
            self.braced = true;
            act.brace = true;
        }
        act
    }

    /// 0x8246ED68 for a follow (challenge type 0x17; races, 0x13 / 0x14, take 0x824553D8): 2 nodes past his, or 2 past
    /// the far record when that is within 20, on the first of three calm nodes (0x82455728).
    fn rejoin_node(&self, path: &Path, node: usize) -> usize {
        let mut n = node + 2;
        if let Some(f) = self.far
            && f.node + 2 > n
            && f.node + 2 - n < 20
        {
            n = f.node + 2;
        }
        landing(path, n.min(path.pos.len() - 1))
    }

    /// The frame head's count (0x8246F6E8, every frame, held or not): ctrl+0x38C, the frames since his reset (0 while
    /// AI.PinAI holds him: [`Recovery::pinned`]), and the clock.
    pub(crate) fn tick(&mut self) {
        self.clock += 1;
        self.since_reset = self.since_reset.saturating_add(1);
    }

    /// The frame body's switch on last frame's mode (0x8246FB5C -> 0x8246F818).
    pub(crate) fn head(&mut self, path: &Path, lead: &Lead) -> Act {
        let mut act = Act::default();
        self.switch(path, lead, &mut act);
        act
    }

    fn switch(&mut self, path: &Path, lead: &Lead, act: &mut Act) {
        match self.mode {
            2 if self.frames == 0 && self.calm == 0 => act.resync = Some(self.resync(path, lead)),
            3 if !lead.online => self.teleport = true,
            5 => act.bail = true,
            // 0x8246ED68 for a follow (challenge type 0x17); races (0x13 / 0x14) take 0x824553D8 instead.
            6 => {
                let n = self.rejoin_node(path, lead.node);
                self.reset();
                act.place = Some(n);
            }
            _ => {}
        }
    }

    /// 0x8246D168: past a climb steeper than 45 degrees over the next two nodes, the first later node within 240 ticks
    /// that is lower than his; else the nearest node to him (0x82455108). The path state resets, R kept.
    fn resync(&mut self, path: &Path, lead: &Lead) -> usize {
        let n = lead.node;
        let mut to = None;
        if n + 2 < path.pos.len() {
            let (a, b) = (Vec3::from_array(path.pos[n]), Vec3::from_array(path.pos[n + 2]));
            if slope(b, a) > 1. {
                let mut ticks = 0u32;
                for k in n + 1..path.pos.len() {
                    ticks += path.ticks[k] as u32;
                    if k > n + 2 {
                        if path.pos[k][1] < a.y {
                            to = Some(k);
                            break;
                        }
                        if ticks > 240 {
                            break;
                        }
                    }
                }
            }
        }
        let k = to.unwrap_or_else(|| global_nearest(path, lead.pos).unwrap_or(0));
        // R (ctrl+0x210..+0x247) saved round the path reset.
        let r = (self.mode, self.frames, self.calm, self.start, self.gap);
        self.repath();
        (self.mode, self.frames, self.calm, self.start, self.gap) = r;
        k
    }

    /// 0x82468AC8 (StartPath, a path-end pick, a branch; the re-sync round its R): his path restarts: the tracking, R
    /// and the far record. Not its: the teleport request (ctrl+0x3AD), its frame (+0x390), ctrl+0x38C, the clock.
    pub(crate) fn repath(&mut self) {
        *self = Self { teleport: self.teleport, last_teleport: self.last_teleport, since_reset: self.since_reset, clock: self.clock, ..Self::default() };
    }

    /// 0x8246D3C0's path end: timed, S_max on the last node or past 0.8 of the one before it; untimed, his node on
    /// the last.
    /// ctrl+0x294: his sample a frame ahead at his pace (0x8246E3B8), the record's (0x8246DE38).
    pub(crate) fn s_max(&self) -> Option<Sample> {
        self.s_max
    }

    pub(crate) fn at_end(&self, path: &Path, node: usize) -> bool {
        let last = path.pos.len().saturating_sub(1);
        if self.timed {
            self.s_max.is_some_and(|m| m.node + 1 > last || (m.node + 1 == last && m.frac > 0.8))
        } else {
            node >= last
        }
    }

    /// The nav frame's head (0x8246D3C0's off-path request; 0x8246C930's progress, 0x82468240's stuck detector): his
    /// sample (S_cur) from the projection at his node (0x824563D8). `node_moved`: his node changed this frame;
    /// `repicked`: his path ended and a new one was picked (the request then at 4.5 m; the driver restarted the
    /// tracking, [`Recovery::repath`]).
    pub(crate) fn nav(&mut self, path: &Path, lead: &Lead, node_moved: bool, repicked: bool) -> Sample {
        let reach = if repicked { Some(4.5) } else if !node_moved { Some(6.) } else { None };
        if let Some(d) = reach
            && !self.timed
            && self.off_course(path, lead, d)
        {
            self.teleport = true;
        }
        // 0x8246C930.
        let proj = project_at(path, lead.pos, lead.node);
        let old_raw = self.raw.replace(proj).unwrap_or(proj);
        let mut p = proj;
        let mut progressing = true;
        if let Some(m) = self.s_max {
            if spot(path, m).pos.distance_squared(lead.pos) < spot(path, proj).pos.distance_squared(lead.pos) + 0.5 {
                p = m;
            }
            let cur = self.s_cur.unwrap_or(Sample { node: 0, frac: 0. });
            if later(m, p) && later(cur, Sample { node: 0, frac: 0.1 }) {
                let span = frames(path, cur, m);
                if span > 0. && frames(path, cur, p) < 0.25 * span {
                    let q = advance(path, cur, 0.25 * span);
                    let d = spot(path, q).pos - lead.pos;
                    if Vec2::new(d.x, d.z).length_squared() < 1. && d.y.abs() < 5. {
                        p = q;
                    }
                    if frames(path, old_raw, proj) < 0.025 * span {
                        progressing = false;
                    }
                }
            }
        }
        self.s_cur = Some(p);
        self.stuck(path, lead, p, progressing);
        p
    }

    /// 0x8246E2B8 (ai_skater/default Hash_84FD5F39B69B48D8: 0.5 m) and 0x8246E3B8, every frame once his corridor is
    /// measured from S_cur (0x8246CCC8): the timed tracking starts past his path's start, inside it or within 0.5 m;
    /// S_max goes a frame on at `pace` (his speed target over the recorded speed at S_cur, 1 when unchanged).
    pub(crate) fn timing(&mut self, path: &Path, inside: bool, off_path: f32, pace: f32) {
        let p = self.s_cur.unwrap_or(Sample { node: 0, frac: 0. });
        if !self.timed && later(p, Sample { node: 0, frac: 1e-4 }) && (inside || off_path < 0.5) {
            self.timed = true;
        }
        self.past3 |= self.timed && later(p, Sample { node: 3, frac: 1e-4 });
        self.s_max = Some(if pace > 1e-5 { advance(path, p, pace) } else { p });
    }

    /// 0x82468DD8: offline, not pinned, under 14 m/s, and farther than `dist` from his node's centre and both corridor
    /// edges.
    fn off_course(&self, path: &Path, lead: &Lead, dist: f32) -> bool {
        if lead.online || lead.pinned || lead.speed >= 14. {
            return false;
        }
        let s = spot(path, Sample { node: lead.node.min(path.pos.len() - 1), frac: 0. });
        let points = [s.pos, across(s.pos, s.dir, s.up, 1., s.widths[0]), across(s.pos, s.dir, s.up, -1., s.widths[1])];
        points.iter().map(|p| p.distance_squared(lead.pos)).fold(f32::MAX, f32::min) > dist * dist
    }

    /// 0x82468240.
    fn stuck(&mut self, path: &Path, lead: &Lead, s: Sample, mut progressing: bool) {
        let prev = self.gap;
        self.gap = lead.pos.distance(spot(path, s).pos);
        if progressing && !later(s, Sample { node: 0, frac: 0.001 }) && prev > 0. && self.gap > prev - 0.03 {
            progressing = false;
        }
        if progressing {
            if self.mode > 0 {
                self.calm += 1;
                let d = lead.pos - self.start;
                if self.calm > 25 && Vec2::new(d.x, d.z).length_squared() > 25. && !(self.mode == 4 && self.frames + self.calm < 180) {
                    (self.start, self.mode, self.frames, self.calm) = (Vec3::ZERO, 0, 0, 0);
                }
            }
        } else if lead.controllable && self.since_reset > 120 {
            if self.mode == 0 {
                (self.start, self.mode, self.frames, self.calm) = (lead.pos, 1, 0, 0);
            }
            self.frames += 1;
            let limit = match self.mode {
                1 | 2 | 5 => 30,
                3 => 2,
                4 => 180,
                6 => 3,
                _ => 0,
            };
            if self.frames > limit {
                (self.frames, self.calm) = (0, 0);
                self.mode += 1;
            }
        }
        if self.mode == 4 && self.frames + self.calm > 180 {
            (self.frames, self.calm) = (0, 0);
            self.mode += 1;
        }
    }

    /// The avoider's say (0x8246D88C state 6; 0x8246F938 state 7 on the ground): mode 4 for a low DMO about to be
    /// hit; stopped against one, the teleport ahead (mode 3), then the bail (mode 5).
    pub(crate) fn avoid(&mut self, path: &Path, lead: &Lead, avoider: &Avoider) -> Act {
        let mut act = Act::default();
        if avoider.state == 6 && self.mode < 4 {
            (self.mode, self.frames, self.calm) = (4, 0, 0);
        }
        if avoider.state == 7 && !lead.airborne {
            if !lead.online && self.mode < 3 {
                (self.mode, self.frames, self.calm) = (3, 0, 0);
                self.switch(path, lead, &mut act);
            } else if self.mode < 5 {
                (self.mode, self.frames, self.calm) = (5, 0, 0);
                self.far = avoider.far();
                self.switch(path, lead, &mut act);
            }
        }
        act.walk = self.mode == 4;
        act
    }

    /// 0x8246FE38, the frame's end: the requested hand-off to his navmesh controller (0x824661A8: brain+0x60 to
    /// brain+0x64, its activate 0x82467508 given the node returned), at most once every 60 frames (else dropped): 2 nodes
    /// past him, in mode 3 at least 5 (past the stopped-at DMO's far end in state 7) and 2 more, or 2 past the record's
    /// far end within 20 nodes, on the first of three calm nodes (0x82455728). A successful activate clears R; until
    /// the controller is ported (P10r-NAV) the activate fails, as retail's does without a route: R stays, he stays.
    pub(crate) fn tail(&mut self, path: &Path, lead: &Lead, avoider: &Avoider) -> Option<usize> {
        if !std::mem::take(&mut self.teleport) || lead.online {
            return None;
        }
        if self.last_teleport.is_some_and(|t| self.clock < t + 60) {
            return None;
        }
        let mut n = lead.node;
        if self.mode == 3 {
            let mut k = 5;
            if avoider.state == 7
                && let Some(f) = avoider.far()
                && f.node > lead.node + 5
            {
                k = f.node - lead.node;
            }
            n += k;
        }
        n += 2;
        if let Some(f) = self.far
            && f.node + 2 > n
            && f.node + 2 - n < 20
        {
            n = f.node + 2;
        }
        let n = landing(path, n.min(path.pos.len() - 1));
        self.last_teleport = Some(self.clock);
        Some(n)
    }
}

impl Recovery {
    /// While AI.PinAI holds him, ctrl+0x38C stays 0 (0x8246F7EC).
    pub(crate) fn pinned(&mut self) {
        self.since_reset = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight recording along +Z: `n` nodes 1 m apart (6 m/s, 10 ticks), corridor 1 m each side.
    fn line(n: usize) -> Path {
        let step = Vec3::Z * 0.1;
        Path {
            name: "a".into(),
            pos: (0..n).map(|i| [0., 0., i as f32]).collect(),
            step: vec![step.to_array(); n],
            ticks: (0..n).map(|i| if i == 0 { 0 } else { 10 }).collect(),
            state: vec![0; n],
            board: vec![[0., 0., 0., 1.]; n],
            skater: vec![[0., 0., 0., 1.]; n],
            widths: vec![[50, 50]; n],
            flags: vec![0; n],
            h44: 7,
            branches: Vec::new(),
            tricks: Vec::new(),
            packed: Vec::new(),
        }
    }

    /// P10r-SAMPLE (0x82459EF0 on 0x82454DB0): a spot's half-widths are the sample's bytes, A + trunc((B - A) x t), x
    /// 0.02 m; its up is the sample's skater quaternion as retail's bytes carry it (the node's packed, 0x82459B48, the
    /// sample's slerp packed again, unpacked by its reader, 0x82459BF0).
    #[test]
    fn a_spot_reads_retails_sample_bytes() {
        let mut p = line(4);
        p.widths[1] = [10, 50];
        p.widths[2] = [30, 20];
        p.skater = vec![[0., 0.6, 0., 0.8]; 4];
        let s = spot(&p, Sample { node: 1, frac: 0.33 });
        assert_eq!(s.widths, [16. * 0.02, 41. * 0.02]);
        let pack = |q: [f32; 4]| q.map(|v| ((v + 1.) * 127.5) as u8);
        let unpack = |b: [u8; 4]| {
            let u = b.map(|x| x as f32 * 2. / 255. - 1.);
            let n = u.iter().map(|v| v * v).sum::<f32>().sqrt();
            u.map(|v| v / n)
        };
        let up = Quat::from_array(unpack(pack(unpack(pack([0., 0.6, 0., 0.8]))))) * Vec3::Y;
        assert!(s.up.distance(up) < 1e-5, "{:?} against {up:?}", s.up);
    }

    fn ai(vel: Vec3) -> Ai {
        Ai { pos: Vec3::ZERO, vel, forward: Vec3::Z, up: Vec3::Y, node: 0, lateral: 0., timed: true, recorded: 6., pop_ahead: false, held: false }
    }

    fn lead() -> Lead {
        Lead { pos: Vec3::ZERO, node: 0, speed: 6., pinned: false, controllable: true, airborne: false, online: false }
    }

    /// 0x82455BB0 / 0x82455108: the nearest node point by 3D distance, the first of equals; the window runs forward
    /// from its first node, cut at the last.
    #[test]
    fn the_node_search_takes_the_nearest_point_forward_first_of_equals() {
        let p = line(10);
        assert_eq!(window_nearest(&p, Vec3::new(0.3, 0., 7.6), 2, 4), Some(6), "2..=6: 6 is nearest");
        assert_eq!(window_nearest(&p, Vec3::new(0., 0., 4.5), 2, 4), Some(4), "4 and 5 tie: the first");
        assert_eq!(window_nearest(&p, Vec3::new(0., 0., 1.), 2, 4), Some(2), "never back");
        assert_eq!(window_nearest(&p, Vec3::new(0., 0., 9.), 8, 4), Some(9), "cut at the last");
        assert_eq!(window_nearest(&p, Vec3::ZERO, 11, 4), None);
        assert_eq!(global_nearest(&p, Vec3::new(5., 0., 2.2)), Some(2));
    }

    /// 0x824563D8: on both segments the earlier when its far node is strictly nearer, else the later; on one, that
    /// one; on neither, short of the earlier, past the later, or outside the corner; the ends clamp.
    #[test]
    fn the_projection_at_a_node_follows_retails_segment_rules() {
        let mut p = line(10);
        let s = |s: Sample| (s.node, (s.frac * 1000.).round() / 1000.);
        assert_eq!(s(project_at(&p, Vec3::new(0.2, 0., 4.3), 4)), (4, 0.3), "the later only");
        assert_eq!(s(project_at(&p, Vec3::new(0.2, 0., 3.7), 4)), (3, 0.7), "the earlier only");
        assert_eq!(s(project_at(&p, Vec3::new(0.5, 0., 4.), 4)), (4, 0.), "both, far nodes equal: the later");
        assert_eq!(s(project_at(&p, Vec3::new(0., 0., 2.5), 4)), (3, 0.), "short of the earlier");
        assert_eq!(s(project_at(&p, Vec3::new(0., 0., -1.), 0)), (0, 0.), "the first node clamps");
        assert_eq!(s(project_at(&p, Vec3::new(0., 0., 9.5), 9)), (8, 1.), "the last node clamps");
        p.pos[5] = [1., 0., 4.];
        assert_eq!(s(project_at(&p, Vec3::new(0.1, 0., 3.4), 4)), (3, 0.4), "both: node 3 strictly nearer");
        assert_eq!(s(project_at(&p, Vec3::new(0.3, 0., 3.8), 4)), (4, 0.3), "both: node 5 nearer");
        assert_eq!(s(project_at(&p, Vec3::new(2., 0., 5.), 4)), (4, 1.), "past the later");
        assert_eq!(s(project_at(&p, Vec3::new(-0.5, 0., 4.5), 4)), (4, 0.), "outside the corner");
    }

    /// 1108d P10r-NODE: the re-sync (0x8246D168) saves his recovery record R (ctrl+0x210..+0x247) round the path reset
    /// 0x82468AC8, which clears the far record (ctrl+0x2F4 / +0x3AF) with his tracking; the teleport request, its frame,
    /// ctrl+0x38C and the clock are not the reset's.
    #[test]
    fn the_resync_keeps_his_recovery_record_and_clears_the_far_record() {
        let p = line(20);
        let mut r = Recovery {
            mode: 2,
            start: Vec3::X,
            gap: 0.5,
            far: Some(Sample { node: 9, frac: 0. }),
            timed: true,
            teleport: true,
            last_teleport: Some(3),
            since_reset: 7,
            clock: 50,
            ..Default::default()
        };
        assert_eq!(r.resync(&p, &Lead { pos: Vec3::new(0., 0., 4.2), node: 4, ..lead() }), 4);
        assert_eq!((r.mode, r.start, r.gap, r.timed), (2, Vec3::X, 0.5, false));
        assert!(r.far.is_none(), "the far record goes with the path");
        assert_eq!((r.teleport, r.last_teleport, r.since_reset, r.clock), (true, Some(3), 7, 50));
    }

    /// 1108d P10r-NAV interim: 0x8246FE38's node is 2 past his, in mode 3 at least 5 and 2 more, once in 60 frames;
    /// its activate fails until his navmesh controller is ported, as retail's does without a route: R stays.
    #[test]
    fn the_frame_ends_hand_off_goes_2_on_or_5_and_2_on_and_a_failed_activate_keeps_r() {
        let p = line(40);
        let avoider = Avoider::default();
        let at = Lead { pos: Vec3::new(0., 0., 5.), node: 5, ..lead() };
        let mut r = Recovery { teleport: true, clock: 100, ..Default::default() };
        assert_eq!(r.tail(&p, &at, &avoider), Some(7));
        r.teleport = true;
        r.clock = 159;
        assert_eq!(r.tail(&p, &at, &avoider), None, "once in 60 frames");
        let mut r = Recovery { teleport: true, mode: 3, frames: 1, start: Vec3::X, clock: 100, ..Default::default() };
        assert_eq!(r.tail(&p, &at, &avoider), Some(12));
        assert_eq!((r.mode, r.frames, r.start), (3, 1, Vec3::X), "R stays");
    }

    /// 1108d P10r-BAIL (0x8246EF78 -> 0x8246EE30 / 0x8246EA90): his bail caches its rejoin node when it starts (2 past
    /// his node); 5 s on (offline: clamp(5.0, 1.5, 7.9)) the timer puts him there (0x8246E558: a whole reset) and holds
    /// him 8 frames; he is still down until the blackboard says otherwise.
    #[test]
    fn the_bail_timer_puts_him_2_on_after_5_s_and_holds_him_8_frames() {
        let p = line(40);
        let mut r = Recovery::default();
        assert!(r.bail(&p, 10, true, None, false).place.is_none());
        assert!(r.bailing);
        for f in 2..=299 {
            assert!(r.bail(&p, 30, true, None, false).place.is_none(), "frame {f}");
        }
        assert_eq!(r.bail(&p, 30, true, None, false).place, Some(12), "frame 300: 300 x f32 1/60 > 5");
        assert_eq!((r.hold, r.bailing), (8, true));
    }

    /// 0x8246ED68 at the bail's start: 2 past the far record when that is within 20 nodes; the bail's end clears the
    /// far record (0x8246F03C..44).
    #[test]
    fn the_bail_rejoins_past_the_far_record_and_its_end_clears_it() {
        let p = line(40);
        let mut r = Recovery { far: Some(Sample { node: 25, frac: 0. }), ..Default::default() };
        for _ in 1..=299 {
            r.bail(&p, 10, true, None, false);
        }
        assert_eq!(r.bail(&p, 10, true, None, false).place, Some(27));
        let mut r = Recovery { far: Some(Sample { node: 25, frac: 0. }), ..Default::default() };
        r.bail(&p, 10, true, None, false);
        r.bail(&p, 10, false, None, false);
        assert!(r.far.is_none() && !r.bailing);
    }

    /// 0x8246EA90: the bail's own reset under 0.1 s away brings the teleport early; once, 1 s before either, the brace
    /// (0x8246EBD8).
    #[test]
    fn the_bail_braces_once_and_beats_its_own_reset() {
        let p = line(40);
        let mut r = Recovery::default();
        let mut braces = Vec::new();
        for f in 1..=300 {
            if r.bail(&p, 10, true, None, false).brace {
                braces.push(f);
            }
        }
        assert_eq!(braces, [241], "4 s in");
        let mut r = Recovery::default();
        assert!(!r.bail(&p, 10, true, Some(1.5), false).brace);
        assert!(r.bail(&p, 10, true, Some(0.9), false).brace, "its own reset under 1 s away");
        assert!(!r.bail(&p, 10, true, Some(0.5), false).brace, "once");
        assert_eq!(r.bail(&p, 10, true, Some(0.05), false).place, Some(12), "under 0.1 s: his teleport first");
    }

    /// ctrl+0x378: a whole reset (0x82468C10) holds him 30 frames; counted down while he is not bailing, waiting while
    /// aloft with his off-board landing flag (0x8246F08C).
    #[test]
    fn the_hold_counts_down_and_waits_aloft() {
        let p = line(40);
        let mut r = Recovery::default();
        r.reset();
        assert_eq!(r.hold, 30);
        r.bail(&p, 10, false, None, true);
        assert_eq!(r.hold, 30, "waits");
        r.bail(&p, 10, false, None, false);
        assert_eq!(r.hold, 29);
    }

    fn rows(at: Vec3) -> [Vec3; 4] {
        [Vec3::X, Vec3::Y, Vec3::Z, at]
    }

    /// 0x82461DC8: a span covering a gap removes it, one inside splits it, one over an edge trims it.
    #[test]
    fn the_free_spans_lose_each_obstacle_as_retail_cuts_them() {
        let mut g = vec![(-1., 1.)];
        subtract(&mut g, -0.2, 0.3);
        assert_eq!(g, vec![(-1., -0.2), (0.3, 1.)]);
        subtract(&mut g, -2., -0.5);
        assert_eq!(g, vec![(-0.5, -0.2), (0.3, 1.)]);
        subtract(&mut g, 0.2, 2.);
        assert_eq!(g, vec![(-0.5, -0.2)]);
    }

    /// 0x824568E0 / 0x824567B8: frames between two points, signed.
    #[test]
    fn frames_count_the_recordings_ticks_both_ways() {
        let p = line(6);
        let (a, b) = (Sample { node: 0, frac: 0.5 }, Sample { node: 2, frac: 0.5 });
        assert_eq!(frames(&p, a, b), 20.);
        assert_eq!(frames(&p, b, a), -20.);
        assert_eq!(frames(&p, a, a), 0.);
    }

    /// 0x82455728: past the air (15 ticks) the first of three calm nodes; none calm, the last node.
    #[test]
    fn a_reposition_lands_on_the_first_of_three_calm_nodes() {
        let mut p = line(12);
        for k in 3..=5 {
            p.flags[k] = 0x04;
        }
        assert_eq!(landing(&p, 2), 7);
        assert_eq!(landing(&p, 0), 0);
        p.flags[11] = 0x04;
        assert_eq!(landing(&p, 10), 11);
    }

    /// 0x82463A40: ahead within 40 degrees, or within 88 and under 1.8 m clear of him; skaters within 8 m.
    #[test]
    fn the_sector_keeps_what_is_ahead_and_what_is_close_beside() {
        let a = ai(Vec3::Z * 6.);
        let at = |p: Vec3| Obstacle::skater(Vec3::ZERO, p, Vec3::ZERO, Vec3::X).unwrap();
        assert!(sector(&a, &at(Vec3::new(0., 0., 5.))).is_some());
        assert!(sector(&a, &at(Vec3::new(1.5, 0., 0.5))).is_some());
        assert!(sector(&a, &at(Vec3::new(5., 0., 0.1))).is_none());
        assert!(Obstacle::skater(Vec3::ZERO, Vec3::new(0., 0., 8.5), Vec3::ZERO, Vec3::X).is_none());
    }

    /// States 2 and 3 against a skater standing in the way: on his line the speed passing behind (0) caps the
    /// target; beside it, the nearest free span's centre (0.6, away from the skater) is the steer. The aim is that far
    /// across the record's spot along cross(step, up), up from the sample's packed skater quaternion: the line's level
    /// skater packs to the bytes 7F 7F 7F FF (0x82459B48), whose up leans by their rounding (0x82459BF0).
    #[test]
    fn the_player_on_his_line_stops_him_and_beside_it_steers_him_round() {
        let p = line(40);
        let mut a = Avoider::default();
        let me = |x: f32| Obstacle::skater(Vec3::ZERO, Vec3::new(x, 0., 4.), Vec3::ZERO, Vec3::X).unwrap();
        a.frame(&p, &ai(Vec3::Z * 6.), &[me(0.)], false);
        assert_eq!((a.state, a.speed(6., false)), (2, 0.));
        a.frame(&p, &ai(Vec3::Z * 6.), &[me(0.8)], false);
        assert_eq!(a.state, 3);
        assert!((a.steer - 0.6).abs() < 1e-5, "{}", a.steer);
        let aim = a.aim(&p, Sample { node: 1, frac: 0.5 }, Sample { node: 5, frac: 0. }).unwrap();
        let up = Quat::from_array(crate::skate3_sample::unpack([0x7F, 0x7F, 0x7F, 0xFF])) * Vec3::Y;
        assert!(aim.distance(Vec3::new(0., 0., 4.) + Vec3::Z.cross(up) * 0.6) < 1e-4, "{aim}");
    }

    /// State 4: a car ahead going his way is skitched, then none for 60 frames once it has gone.
    #[test]
    fn a_car_ahead_going_his_way_is_skitched_then_none_for_60_frames() {
        let p = line(40);
        let bounds = (Vec3::new(-1., 0., -2.), Vec3::new(1., 1.5, 2.));
        let car = Obstacle::car(Vec3::new(0., 0., 8.), Vec3::Z * 5., Vec3::Z, rows(Vec3::new(0., 0., 8.)), bounds, [2., 4.], 8.).unwrap();
        let mut a = Avoider::default();
        a.frame(&p, &ai(Vec3::Z * 6.), &[car], false);
        assert_eq!((a.state, a.steer), (4, 0.));
        a.frame(&p, &ai(Vec3::Z * 6.), &[], false);
        for _ in 0..60 {
            a.frame(&p, &ai(Vec3::Z * 6.), &[car], false);
            assert_eq!(a.state, 2);
        }
        a.frame(&p, &ai(Vec3::Z * 6.), &[car], false);
        assert_eq!(a.state, 4);
    }

    /// State 6: a DMO under 0.8 m about to be hit sends him off the board to walk (mode 4). State 7 at a taller one:
    /// the hand-off ahead (mode 3, 5 + 2 nodes on), which fails until P10r-NAV: R stays, so the next frame bails him
    /// (mode 5); no hand-off again within 60 frames.
    #[test]
    fn a_dmo_in_his_way_sends_him_walking_or_ahead_then_bails_him() {
        let p = line(40);
        let at = rows(Vec3::new(0., 0., 3.));
        let dmo = |h: f32| Obstacle::dmo(Vec3::ZERO, 10., Vec3::ZERO, at, (Vec3::new(-0.5, 0., -0.5), Vec3::new(0.5, h, 0.5)), [1., 1.]).unwrap();
        assert!(Obstacle::dmo(Vec3::ZERO, 5., Vec3::ZERO, at, (Vec3::ZERO, Vec3::ONE), [1., 1.]).is_none());
        let mut a = Avoider::default();
        a.frame(&p, &ai(Vec3::Z * 6.), &[dmo(0.5)], false);
        assert_eq!(a.state, 6);
        let mut r = Recovery::default();
        assert!(r.avoid(&p, &lead(), &a).walk);
        assert_eq!(r.mode, 4);
        a.frame(&p, &ai(Vec3::Z * 6.), &[dmo(1.2)], false);
        assert_eq!(a.state, 7);
        let mut r = Recovery::default();
        r.avoid(&p, &lead(), &a);
        assert_eq!(r.tail(&p, &lead(), &a), Some(7));
        assert!(r.avoid(&p, &lead(), &a).bail, "mode 3 kept: the bail next");
        assert_eq!(r.tail(&p, &lead(), &a), None);
    }

    /// 0x82463C08: a pedestrian within 8 m standing on his line stops him like a skater would (state 2); the flagged
    /// second skater record is a 1.5 m box (0.75 radius) within 8 m.
    #[test]
    fn a_pedestrian_on_his_line_stops_him_and_the_second_record_keeps_its_box() {
        let p = line(40);
        let at = Vec3::new(0., 0., 4.);
        let ped = Obstacle::ped(at, Vec3::ZERO, Vec3::X, rows(at), [0.6, 1.0], 4.).unwrap();
        assert!(Obstacle::ped(at, Vec3::ZERO, Vec3::X, rows(at), [0.6, 1.0], 8.5).is_none());
        let mut a = Avoider::default();
        a.frame(&p, &ai(Vec3::Z * 6.), &[ped], false);
        assert_eq!(a.state, 2);
        let second = Obstacle::second(Vec3::ZERO, at, Vec3::ZERO, Vec3::Z).unwrap();
        assert_eq!((second.kind, second.radius, second.max.y - second.min.y), (Kind::Skater, 0.75, 1.5));
    }

    /// Online the avoider collects nothing ([0x830CFE5C]+0x260).
    #[test]
    fn online_the_avoider_sees_nothing() {
        let p = line(40);
        let mut a = Avoider::default();
        let me = Obstacle::skater(Vec3::ZERO, Vec3::new(0., 0., 4.), Vec3::ZERO, Vec3::X).unwrap();
        a.frame(&p, &ai(Vec3::Z * 6.), &[me], true);
        assert_eq!(a.state, 0);
    }
}
