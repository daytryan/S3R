//! Rail ends under Skate 3 physics (user bug 11-07: on a Skate 2 map with Skate 3 physics the skater sticks at the
//! very end of a rail and falls off; Skate 2 physics does not). Measures what the collision world has at every rail
//! end, then drops the stock skater onto the last straight run of a spread of rails, moving along it, and rides each
//! to its end, on every map in RAIL_END_MAPS (names in the install, or paths to .skate files; default
//! New_San_Vanelona, Skate_1_San_Vanelona, University). A ride that sticks at the end is ridden again on that rail
//! alone: as it is, lengthened and shortened, to tell the grind's end from something in the way.
//!
//! Settings: RAIL_END_SPEED (m/s, default 5), RAIL_END_OPEN / RAIL_END_OTHER (rides per map of open ends and of each
//! other kind, default 60 / 10), RAIL_END_ONLY ("x,y,z": only the ends within 0.2 m of that point).
//!
//! Every test here is `#[ignore]`: run with
//! `SKATE3_ASSET_ROOT=<install>/data/installations/<id>/assets cargo test -p skate-game -j 1 --bin skate3rust
//! rail_ends -- --ignored --nocapture`.
use super::mode_harness::{Harness, Matrix, Spawn, pads};
use super::*;
use crate::grind_world::StaticProvider;
use skate_core::math::Vector3;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;

type P = [f32; 3];

/// How far back from the end the skater lands, and how high above the rail the deck starts.
const LEAD: f32 = 2.8;
const DROP: f32 = 0.25;
/// Rail ends this close count as joined.
const TOUCH: f32 = 0.05;
/// Distances past the end where the surface under the rail line is looked for.
const PAST: [f32; 8] = [0.03, 0.06, 0.1, 0.15, 0.2, 0.3, 0.45, 0.6];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Join {
    /// No other rail near the end.
    Open,
    /// Another rail starts there and carries on within 15 degrees.
    Straight,
    /// Another rail starts there at a corner.
    Corner,
    /// Another rail ends there pointing the same way: a copy lying on this one.
    Doubled,
    /// Another rail passes through the end (not at one of its own ends).
    Crossed,
}

/// What the collision world has at the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Scene {
    /// Nothing under the rail line 0.2 m before the end: a rail without a collision surface at its spline.
    NoSurface,
    /// Something solid across the rail line (0.1 m above it) between 0.2 m before and 0.3 m past the end.
    Blocked,
    /// The surface under the rail line carries on at least 0.1 m past the spline's end.
    Overhang,
    /// The surface stops with the spline, and nothing is in the way.
    Clear,
}

#[derive(Clone)]
struct End {
    end: P,
    /// Along the rail, towards the end.
    dir: P,
    join: Join,
    scene: Scene,
    /// How far the surface under the rail line carries on past the end.
    carries: f32,
    /// The rail's points, ending at this end.
    points: Vec<P>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    NotPlaced,
    NoGrind,
    /// While grinding, the skater slowed under 0.5 m/s within 0.6 m of the end for 10+ ticks after riding the rail at
    /// 1.5 m/s or more: the user's "stuck at the very end".
    StuckAtEnd,
    /// The grind ran to within 0.35 m of the end and the skater carried on without a bail.
    Clean,
    /// The grind stopped more than 0.35 m before the end, without a bail.
    EarlyExit,
    /// A bail with the deck within 1.5 m of the end, or right after a grind that ended there.
    BailAtEnd,
    BailElsewhere,
    /// Still grinding when the run stopped.
    StillGrinding,
}

struct Ride {
    outcome: Outcome,
    log: String,
    /// Deck speed along the rail when the grind took the skater.
    entry: f32,
    /// Where the grind ended (deck, along the rail from the end).
    grind_end: Option<f32>,
    /// Ticks spent stuck (under 0.5 m/s within 0.6 m of the end while grinding).
    dwell: u32,
    /// The deck's highest point above the end while it is 0 to 1.5 m past it.
    peak: f32,
}

fn env<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[test]
#[ignore = "requires the install's assets and maps"]
fn rail_ends_under_skate3_physics() {
    let maps = std::env::var("RAIL_END_MAPS")
        .unwrap_or_else(|_| "New_San_Vanelona,Skate_1_San_Vanelona,University".into());
    let speed: f32 = env("RAIL_END_SPEED", 5.0);
    let (open_rides, other_rides): (usize, usize) = (env("RAIL_END_OPEN", 60), env("RAIL_END_OTHER", 10));
    let only: Option<P> = std::env::var("RAIL_END_ONLY").ok().map(|v| {
        let p: Vec<f32> = v.split(',').map(|x| x.trim().parse().unwrap()).collect();
        [p[0], p[1], p[2]]
    });
    for map in maps.split(',') {
        let mut h = if map.ends_with(".skate") {
            // SAFETY: this test runs alone (`rail_ends` filter); nothing else reads the variable meanwhile.
            unsafe { std::env::set_var("SKATE_MAP_TEST_PATH", map) };
            let h = Harness::load(map, Spawn::Package);
            unsafe { std::env::remove_var("SKATE_MAP_TEST_PATH") };
            h
        } else {
            Harness::load(map, Spawn::Package)
        };
        h.run(30, |_| pads::idle());
        let handed = {
            let b = h.physics.board.part_transforms()[BodyId::Deck.index()].basis.columns;
            if dot(cross(b[0], b[1]), b[2]) > 0. { 1. } else { -1. }
        };
        world_stats(&h, map);
        let mut all = ends(&h);
        if let Some(at) = only {
            all.retain(|e| dist(e.end, at) < 0.2);
        }
        let mut census: BTreeMap<(Join, Scene), usize> = BTreeMap::new();
        for e in &all {
            *census.entry((e.join, e.scene)).or_default() += 1;
        }
        eprintln!("== {map}: {} rideable rail ends (straight last run >= {} m, gentle slope)", all.len(), LEAD + 0.4);
        for ((join, scene), n) in &census {
            eprintln!("   ends {join:?} {scene:?}: {n}");
        }
        let mut by_join: BTreeMap<Join, Vec<&End>> = BTreeMap::new();
        for e in &all {
            by_join.entry(e.join).or_default().push(e);
        }
        let rides: Vec<End> = by_join
            .into_iter()
            .flat_map(|(join, list)| {
                let take = if join == Join::Open { open_rides } else { other_rides };
                let stride = (list.len() / take.max(1)).max(1);
                list.into_iter().step_by(stride).take(take).cloned().collect::<Vec<_>>()
            })
            .collect();
        let mut table: BTreeMap<(Join, Scene, Outcome), usize> = BTreeMap::new();
        let mut traced: BTreeMap<(Join, Outcome), usize> = BTreeMap::new();
        let mut experiments = 0;
        for e in &rides {
            let r = ride(&mut h, e, handed, speed);
            *table.entry((e.join, e.scene, r.outcome)).or_default() += 1;
            eprintln!(
                "{map}: {:?} {:?} {:?} end {:?} dir {:?} carries {:.2} entry {:.2} grind end {:?} dwell {}",
                e.join, e.scene, r.outcome, e.end, e.dir, e.carries, r.entry, r.grind_end, r.dwell
            );
            let shown = traced.entry((e.join, r.outcome)).or_default();
            let interesting = matches!(r.outcome, Outcome::StuckAtEnd | Outcome::BailAtEnd | Outcome::StillGrinding);
            if (interesting && *shown < 2) || (r.outcome == Outcome::Clean && *shown < 1) {
                *shown += 1;
                eprintln!(
                    " rail points (to the end): {:?}\n {}\n{}{}",
                    e.points,
                    scene_text(&h, e),
                    triangles_near(&h, e),
                    r.log
                );
            }
            if r.outcome == Outcome::StuckAtEnd && experiments < 3 {
                experiments += 1;
                let last = e.points.len() - 1;
                // Same landing spot each time; `along` stays measured from the original end.
                for (label, change) in [("alone", 0f32), ("lengthened 0.6 m", 0.6), ("shortened 0.4 m", -0.4)] {
                    let mut points = e.points.clone();
                    points[last] = add(points[last], scale(e.dir, change));
                    let old = with_rail(&mut h, points);
                    let x = ride(&mut h, e, handed, speed);
                    restore(&mut h, old);
                    eprintln!(
                        "   experiment {label} (spline end now at {change:+}): {:?} entry {:.2} grind end {:?} dwell {}",
                        x.outcome, x.entry, x.grind_end, x.dwell
                    );
                    if label != "alone" && x.outcome != Outcome::Clean {
                        eprintln!("{}", x.log);
                    }
                }
            }
        }
        eprintln!("== {map}: ride outcomes (speed {speed} m/s)");
        for ((join, scene, outcome), n) in &table {
            eprintln!("   rode {join:?} {scene:?} {outcome:?}: {n}");
        }
    }
}

/// Rail ends on the Skate 1/2 maps where Skate 3's grinding board stuck (rail_ends survey 11-07): (map, end, direction
/// of travel). New San Vanelona 1338 and Skate 1 131 are phantom walls; the rest low lips and their corners.
const LIP_SPOTS: [(&str, P, P); 10] = [
    ("New_San_Vanelona", [1337.9556, 92.31848, -394.137], [0.64512914, 0.0, 0.76407355]),
    ("New_San_Vanelona", [1150.8634, 90.812325, -602.1009], [-0.09719806, 0.0, -0.99526507]),
    ("New_San_Vanelona", [1754.7479, 112.20649, -577.11633], [0.76605034, 0.0, -0.6427806]),
    ("New_San_Vanelona", [697.94135, -49.43383, 638.30994], [0.22863789, 0.0, -0.9735116]),
    ("New_San_Vanelona", [1088.474, 12.533263, 433.02875], [-0.97616464, 0.0, 0.21703126]),
    ("New_San_Vanelona", [365.5062, -42.807495, 861.1472], [0.0, 0.0, -1.0]),
    ("Skate_1_San_Vanelona", [-40.73976, 179.13394, -1912.4993], [-0.7682786, 0.0, -0.6401157]),
    ("Skate_1_San_Vanelona", [62.15074, -26.20815, 372.37152], [-0.7260801, 0.0, 0.6876101]),
    ("Skate_1_San_Vanelona", [-1251.9805, 241.80058, -1757.4946], [-1.726877e-5, 0.0, -0.99999994]),
    ("Skate_1_San_Vanelona", [131.4669, 173.01324, -1425.7892], [0.9999999, -0.00029994868, 0.0]),
];
/// A New San Vanelona rail end against a wall (its face stands more than 0.1 m above the rail).
const WALL: (&str, P, P) = ("New_San_Vanelona", [1197.2927, -6.61674, 651.26605], [-0.50000274, 0.0, 0.86602384]);

/// The fix for the user's bug (rail_end_lips): each spot ridden with `lip_step` off must mostly stick (the bug is
/// still reproduced), and with it on must ride off the end without sticking, bailing or being thrown up. The wall
/// still stops the board.
#[test]
#[ignore = "requires the install's assets and maps"]
fn skate1_and_skate2_rail_ends_let_the_board_ride_off() {
    let (mut stuck_without, mut failures) = (0, Vec::new());
    let spots = LIP_SPOTS.iter().map(|s| (s.0, s.1, s.2, false)).chain([(WALL.0, WALL.1, WALL.2, true)]);
    for (map, end, dir, wall) in spots {
        let e = End { end, dir, join: Join::Open, scene: Scene::Clear, carries: 0., points: Vec::new() };
        // Each ride starts from a freshly loaded map, so the two differ only in `lip_step`.
        let [off, on] = [false, true].map(|lip_step| {
            let mut h = Harness::load(map, Spawn::Package);
            assert!(h.physics.lip_step, "{map}: lip_step is for the Skate 1/2 maps");
            h.run(30, |_| pads::idle());
            let handed = {
                let b = h.physics.board.part_transforms()[BodyId::Deck.index()].basis.columns;
                if dot(cross(b[0], b[1]), b[2]) > 0. { 1. } else { -1. }
            };
            h.physics.lip_step = lip_step;
            ride(&mut h, &e, handed, 5.)
        });
        eprintln!(
            "{map} {end:?}{}: without {:?} (dwell {}), with {:?} (dwell {}, grind end {:?}, peak {:+.3})",
            if wall { " (wall)" } else { "" },
            off.outcome,
            off.dwell,
            on.outcome,
            on.dwell,
            on.grind_end,
            on.peak
        );
        let failed = if wall {
            on.outcome != Outcome::StuckAtEnd
        } else {
            stuck_without += usize::from(off.outcome == Outcome::StuckAtEnd);
            on.outcome != Outcome::Clean || on.peak > 0.25
        };
        if failed {
            eprintln!("{}", on.log);
            failures.push(format!("{map} {end:?}: {:?}, peak {:+.3}", on.outcome, on.peak));
        }
    }
    assert!(
        stuck_without * 2 >= LIP_SPOTS.len(),
        "only {stuck_without} of {} spots stick without the fix: the test no longer shows the bug",
        LIP_SPOTS.len()
    );
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Swaps the map's rails for just this one (the air trajectory's grind look-ahead too); returns the old rails.
fn with_rail(h: &mut Harness, points: Vec<P>) -> Arc<StaticProvider> {
    let rail = skate_data::skate_map::Rail { name: "rail_ends".into(), closed: false, points, native: None };
    let provider = Arc::new(StaticProvider::authored(&[rail]).unwrap());
    h.skater.trajectory.bind_grind_world(Arc::clone(&provider));
    std::mem::replace(&mut h.physics.grind_world, provider)
}

fn restore(h: &mut Harness, old: Arc<StaticProvider>) {
    h.skater.trajectory.bind_grind_world(Arc::clone(&old));
    h.physics.grind_world = old;
}

/// Every rail end on the map that has a straight, gently sloped last run of at least LEAD + 0.4 m and ground past it.
fn ends(h: &Harness) -> Vec<End> {
    let provider = &h.physics.grind_world;
    let prims = provider.primitives();
    let mut rails = Vec::new();
    let mut i = 0;
    while i < prims.len() {
        let mut j = i;
        while j + 1 < prims.len() && prims[j + 1].owner == prims[i].owner {
            j += 1;
        }
        rails.push((i, j));
        i = j + 1;
    }
    // Every open rail end: (the rail, is it the rail's start, the point, the outward direction, the piece's length).
    let mut points = Vec::new();
    for (k, &(a, b)) in rails.iter().enumerate() {
        let (s, e) = (p3(prims[a].start), p3(prims[b].end));
        if dist(s, e) < 1e-3 {
            continue;
        }
        points.push((k, true, s, unit(sub(s, p3(prims[a].end))), dist(s, p3(prims[a].end))));
        points.push((k, false, e, unit(sub(e, p3(prims[b].start))), dist(e, p3(prims[b].start))));
    }
    let cell = |p: P| p.map(|x| (x / TOUCH).floor() as i64);
    let mut grid: BTreeMap<[i64; 3], Vec<usize>> = BTreeMap::new();
    for (k, (_, _, p, ..)) in points.iter().enumerate() {
        grid.entry(cell(*p)).or_default().push(k);
    }
    let world = h.physics.world();
    let mut result = Vec::new();
    for &(rail, at_start, p, out, length) in &points {
        // Prop rails left in local coordinates pile up at the origin (rail survey 11-07): not rideable spots.
        if length < LEAD + 0.4 || out[1].abs() > 0.35 || p.iter().all(|x| x.abs() < 25.) {
            continue;
        }
        if crate::skate_world::face_under(world, add(p, scale(out, 0.6))).is_none() {
            continue;
        }
        let c = cell(p);
        let mut nearest: Option<(f32, P)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    for &m in grid.get(&[c[0] + dx, c[1] + dy, c[2] + dz]).into_iter().flatten() {
                        let (other, _, q, out2, _) = points[m];
                        let d = dist(p, q);
                        if other != rail && d <= TOUCH && nearest.is_none_or(|(best, _)| d < best) {
                            nearest = Some((d, out2));
                        }
                    }
                }
            }
        }
        let (a, b) = rails[rail];
        let owner = prims[a].owner;
        let join = match nearest {
            Some((_, out2)) => {
                let turn = (-dot(out, out2)).clamp(-1., 1.).acos().to_degrees();
                if turn < 15. {
                    Join::Straight
                } else if turn > 165. {
                    Join::Doubled
                } else {
                    Join::Corner
                }
            }
            None => {
                let near = provider.query(sub(p, [0.1; 3]), add(p, [0.1; 3])).unwrap_or_default();
                let crossed = near.iter().any(|&n| {
                    prims[n].owner != owner
                        && segment_distance(p, p3(prims[n].start), p3(prims[n].end)) <= TOUCH
                });
                if crossed { Join::Crossed } else { Join::Open }
            }
        };
        let (scene, carries) = measure(h, p, out);
        let mut rail_points: Vec<P> =
            std::iter::once(p3(prims[a].start)).chain((a..=b).map(|k| p3(prims[k].end))).collect();
        if at_start {
            rail_points.reverse();
        }
        result.push(End { end: p, dir: out, join, scene, carries, points: rail_points });
    }
    result
}

/// The rail's surface: the first hit of a short vertical line through the rail line at `q` (0.1 m above to 0.1 m
/// below), here or 0.05 m to either side, within 0.05 m of the line's height.
fn surface_at(world: &skate_core::physics::board_world::BoardWorld, q: P, across: P) -> bool {
    [0f32, 0.05, -0.05].iter().any(|&side| {
        let at = add(q, scale(across, side));
        let hit = world
            .query_thin_line(Vector3::new(at[0], at[1] + 0.1, at[2]), Vector3::new(at[0], at[1] - 0.1, at[2]))
            .ok()
            .flatten();
        hit.is_some_and(|hit| (hit.geometry.position.y - q[1]).abs() <= 0.05)
    })
}

/// What the collision world has at an end `p` with outward direction `out`, and how far the surface under the rail
/// line carries on past it.
fn measure(h: &Harness, p: P, out: P) -> (Scene, f32) {
    let world = h.physics.world();
    let across = unit(cross([0., 1., 0.], out));
    if !surface_at(world, sub(p, scale(out, 0.2)), across) {
        return (Scene::NoSurface, 0.);
    }
    let a = add(sub(p, scale(out, 0.2)), [0., 0.1, 0.]);
    let b = add(add(p, scale(out, 0.3)), [0., 0.1, 0.]);
    if world.query_thin_line(Vector3::new(a[0], a[1], a[2]), Vector3::new(b[0], b[1], b[2])).ok().flatten().is_some() {
        return (Scene::Blocked, 0.);
    }
    let carries = PAST.iter().take_while(|&&d| surface_at(world, add(p, scale(out, d)), across)).last().copied();
    match carries {
        Some(d) if d >= 0.1 => (Scene::Overhang, d),
        d => (Scene::Clear, d.unwrap_or(0.)),
    }
}

/// Lands the skater DROP above the rail LEAD back from the end, sets it moving at `speed` towards the end, and rides
/// with the pad idle until a bail, or 60 ticks after the grind ends (300 at most).
fn ride(h: &mut Harness, e: &End, handed: f32, speed: f32) -> Ride {
    let mut ride = Ride {
        outcome: Outcome::NotPlaced,
        log: String::new(),
        entry: 0.,
        grind_end: None,
        dwell: 0,
        peak: f32::NEG_INFINITY,
    };
    for _ in 0..900 {
        let s = h.sample();
        let busy = s.bailing() || s.teleport_pending || h.skater.player_input.pending_teleport().is_some();
        if !busy && h.skater.grind.active_family().is_none() {
            break;
        }
        h.tick(pads::idle());
    }
    let f = e.dir;
    let up = unit(sub([0., 1., 0.], scale(f, f[1])));
    let right = scale(cross(up, f), handed);
    let p = add(sub(e.end, scale(f, LEAD)), scale(up, DROP));
    let at: Matrix = [
        [right[0], right[1], right[2], 0.],
        [up[0], up[1], up[2], 0.],
        [f[0], f[1], f[2], 0.],
        [p[0], p[1], p[2], 1.],
    ];
    if h.skater.player_input.request_teleport(at).is_err() {
        return ride;
    }
    h.skater.teleport_state.request_manual(at, true);
    h.tick(pads::idle());
    let placed = h.sample().deck;
    if dist(placed, p) > 0.5 {
        ride.log = format!("  deck {placed:?} for {p:?}");
        return ride;
    }
    let deck_velocity = |h: &Harness| {
        let v = h.physics.board.bodies()[BodyId::Deck.index()].rates.linear_velocity;
        [v.x, v.y, v.z]
    };
    // The teleport's actor reset lands a tick or two after the move and stops the bodies: set the speed until it holds.
    let v = Vector3::new(f[0] * speed, f[1] * speed, f[2] * speed);
    let mut pushes = 0;
    let (mut acquired, mut bail, mut still) = (false, None::<f32>, false);
    let (mut fastest, mut since_end) = (0f32, 0);
    for t in 0..300u64 {
        if pushes < 8 && !acquired && dot(deck_velocity(h), f) < 0.8 * speed {
            pushes += 1;
            for body in h.physics.board.bodies_mut() {
                body.rates.linear_velocity = v;
            }
            for body in h.skater.skeleton.bodies_mut() {
                body.rates.linear_velocity = v;
            }
        }
        let s = h.tick(pads::idle());
        let along = dot(sub(s.deck, e.end), f);
        if (0.0..=1.5).contains(&along) {
            ride.peak = ride.peak.max(dot(sub(s.deck, e.end), up));
        }
        let vf = dot(deck_velocity(h), f);
        let family = h.skater.grind.active_family();
        let pi = &h.skater.player_input.processed;
        let g = &pi.grind;
        let rel = |raw: [u32; 4]| {
            let q = [f32::from_bits(raw[0]), f32::from_bits(raw[1]), f32::from_bits(raw[2])];
            dot(sub(q, e.end), f)
        };
        let parts = &h.physics.riding.ground.parts;
        let touching: String =
            parts.iter().zip("wwwwTTD".chars()).map(|(c, l)| if c.in_contact { l } else { '.' }).collect();
        let mut contacts = String::new();
        let across = unit(cross(up, f));
        for (k, c) in parts.iter().enumerate().filter(|(_, c)| c.in_contact) {
            let q = [c.point.x, c.point.y, c.point.z];
            let n = [c.normal.x, c.normal.y, c.normal.z];
            let _ = write!(
                contacts,
                " {}@{:+.2}/{:+.2}/{:+.2}n({:+.2},{:+.2},{:+.2})",
                ["rfw", "lfw", "rbw", "lbw", "ft", "bt", "deck"][k],
                dot(sub(q, e.end), f),
                dot(sub(q, e.end), up),
                dot(sub(q, e.end), across),
                dot(n, f),
                dot(n, up),
                dot(n, across)
            );
        }
        let bones = h.skater.collision_feedback.current.iter().filter(|c| **c).count();
        let error = p3(pi.collision_pose_error_736.map(f32::from_bits));
        let _ = writeln!(
            ride.log,
            "  t{t:3} along {along:+.3} up {:+.3} v {vf:+.2} {:?} {family:?} sub {} valid {} kind {} gflags {:08x} \
             flags {:08x} front {:+.3} rear {:+.3} point {:+.3} dir {:+.2} parts {touching}{contacts} bones {bones} \
             err {:.3} bail {}",
            dot(sub(s.deck, e.end), up),
            s.state,
            pi.grind_words_2532_2536[1],
            g.valid_1488,
            g.geometry_kind_1464,
            g.geometry_flags_1476,
            g.flags_1516,
            rel(g.front_contact_1200),
            rel(g.rear_contact_1216),
            rel(g.point_1120),
            dot(p3(g.direction_1136.map(f32::from_bits)), f),
            dot(error, error).sqrt(),
            s.bailing()
        );
        still = family.is_some();
        if still {
            if !acquired {
                ride.entry = vf;
            }
            acquired = true;
            ride.grind_end = Some(along);
            since_end = 0;
            fastest = fastest.max(vf);
            if fastest >= 1.5 && vf < 0.5 && (-0.6..=0.05).contains(&along) {
                ride.dwell += 1;
            }
        } else if acquired {
            since_end += 1;
        }
        if s.bailing() {
            bail = Some(along);
            break;
        }
        if acquired && since_end > 60 {
            break;
        }
    }
    ride.outcome = if !acquired {
        Outcome::NoGrind
    } else if ride.dwell >= 10 {
        Outcome::StuckAtEnd
    } else if let Some(at) = bail {
        if at.abs() <= 1.5 || ride.grind_end.is_some_and(|g| g > -1.5) {
            Outcome::BailAtEnd
        } else {
            Outcome::BailElsewhere
        }
    } else if still {
        Outcome::StillGrinding
    } else if ride.grind_end.is_some_and(|g| g >= -0.35) {
        Outcome::Clean
    } else {
        Outcome::EarlyExit
    };
    ride
}

/// The collision mesh's per-triangle contact data over the whole map: sidedness, the edge-cosine flag, convex
/// edges, disabled vertices, the edge cosines themselves, and the fatness.
fn world_stats(h: &Harness, map: &str) {
    let all = h.physics.world().triangles();
    let (mut one_sided, mut use_cosines, mut convex, mut disabled) = (0usize, 0usize, 0usize, 0usize);
    let mut cosines: BTreeMap<&str, usize> = BTreeMap::new();
    let mut flags: BTreeMap<u32, usize> = BTreeMap::new();
    let mut fatness: BTreeMap<u32, usize> = BTreeMap::new();
    for t in all {
        one_sided += usize::from(t.flags & 0x10 != 0);
        use_cosines += usize::from(t.flags & 0x100 != 0);
        convex += (0..3).filter(|i| t.flags & (0x20 << i) != 0).count();
        disabled += (0..3).filter(|i| t.flags & (0x200 << i) != 0).count();
        *flags.entry(t.flags).or_default() += 1;
        *fatness.entry(t.fatness.to_bits()).or_default() += 1;
        if t.flags & 0x100 != 0 {
            for c in t.edge_cosines {
                let bin = match c {
                    c if c <= -0.99 => "a <=-0.99",
                    c if c < 0. => "b (-0.99,0)",
                    c if c < 0.5 => "c [0,0.5)",
                    c if c < 0.9 => "d [0.5,0.9)",
                    c if c < 0.999 => "e [0.9,0.999)",
                    c if c <= 1.0001 => "f [0.999,1]",
                    _ => "g >1",
                };
                *cosines.entry(bin).or_default() += 1;
            }
        }
    }
    let n = all.len().max(1);
    let mut top: Vec<_> = flags.into_iter().collect();
    top.sort_by(|a, b| b.1.cmp(&a.1));
    let mut fat: Vec<_> = fatness.into_iter().map(|(b, c)| (f32::from_bits(b), c)).collect();
    fat.sort_by(|a, b| b.1.cmp(&a.1));
    eprintln!(
        "== {map}: collision triangles {}: one-sided {:.1}%, edge cosines used {:.1}%, convex edges {:.1}% of edges, \
         disabled vertices {:.1}% of vertices; edge cosine bins {cosines:?}; top flags {:x?}; top fatness {:?}",
        all.len(),
        100. * one_sided as f32 / n as f32,
        100. * use_cosines as f32 / n as f32,
        100. * convex as f32 / (3 * n) as f32,
        100. * disabled as f32 / (3 * n) as f32,
        &top[..top.len().min(8)],
        &fat[..fat.len().min(4)]
    );
}

/// The collision triangles at an end: every triangle with a corner within 0.5 m of it, in rail coordinates
/// (along, up, across from the end), with its normal, flags and edge cosines.
fn triangles_near(h: &Harness, e: &End) -> String {
    let f = e.dir;
    let up = unit(sub([0., 1., 0.], scale(f, f[1])));
    let across = unit(cross(up, f));
    let local = |v: P| [dot(sub(v, e.end), f), dot(sub(v, e.end), up), dot(sub(v, e.end), across)];
    let mut out = String::new();
    let mut shown = 0;
    for t in h.physics.world().triangles() {
        let vs = t.vertices.map(|v| [v.x, v.y, v.z]);
        if !vs.iter().any(|v| dist(*v, e.end) < 0.5) {
            continue;
        }
        shown += 1;
        if shown > 40 {
            continue;
        }
        let n = [t.normal.x, t.normal.y, t.normal.z];
        let r = |p: [f32; 3]| p.map(|x| (x * 100.).round() / 100.);
        let _ = writeln!(
            out,
            "   tri {:?} {:?} {:?} n {:?} flags {:03x} cos {:?} fat {}",
            r(local(vs[0])),
            r(local(vs[1])),
            r(local(vs[2])),
            r([dot(n, f), dot(n, up), dot(n, across)]),
            t.flags,
            t.edge_cosines.map(|c| (c * 1000.).round() / 1000.),
            t.fatness
        );
    }
    let _ = writeln!(out, "   ({shown} triangles with a corner within 0.5 m of the end)");
    out
}

/// The collision world along the rail at the end, for a traced ride: the first hit of lines along the rail from
/// 0.5 m before the end to 1 m past it, at several heights above the rail (distance past the end), and the ground.
fn scene_text(h: &Harness, e: &End) -> String {
    let world = h.physics.world();
    let mut out = String::new();
    for lift in [-0.05f32, 0.03, 0.1, 0.3, 0.6] {
        let a = add(sub(e.end, scale(e.dir, 0.5)), [0., lift, 0.]);
        let b = add(add(e.end, scale(e.dir, 1.0)), [0., lift, 0.]);
        let hit = world.query_thin_line(Vector3::new(a[0], a[1], a[2]), Vector3::new(b[0], b[1], b[2])).ok().flatten();
        let at = hit.map(|hit| {
            let p = hit.geometry.position;
            dot(sub([p.x, p.y, p.z], e.end), e.dir)
        });
        let _ = write!(out, "ahead at {lift:+}: {at:?}; ");
    }
    let under = crate::skate_world::face_under(world, e.end);
    let past = crate::skate_world::face_under(world, add(e.end, scale(e.dir, 0.6)));
    let _ = write!(out, "ground under the end {under:?}, 0.6 m past {past:?} (rail y {})", e.end[1]);
    out
}

fn p3(v: [f32; 4]) -> P {
    [v[0], v[1], v[2]]
}
fn add(a: P, b: P) -> P {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: P, b: P) -> P {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: P, s: f32) -> P {
    a.map(|x| x * s)
}
fn dot(a: P, b: P) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: P) -> P {
    let n = dot(a, a).sqrt();
    if n > 1e-9 { scale(a, 1. / n) } else { [0.; 3] }
}
fn dist(a: P, b: P) -> f32 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}
fn segment_distance(p: P, a: P, b: P) -> f32 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0., 1.);
    dist(p, add(a, scale(ab, t)))
}
