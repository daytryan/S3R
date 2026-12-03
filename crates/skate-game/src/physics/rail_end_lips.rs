//! Rail ends on the Skate 1 and 2 maps (user bug 11-07: under Skate 3 physics the skater sticks at the very end of a
//! rail and falls off; Skate 2's physics rides on). Two things stop Skate 3's grinding board there, the grind cannot
//! exit and the skater bails (rail_ends tests, 11-07):
//! - phantom walls: an early, speed-scaled contact with a nearby face's non-convex edge is bent onto that face's plane
//!   level with the board (collision fixup `bend`): a wall a few centimetres ahead where nothing stands;
//! - low lips: the rail ends flush against something about as tall as the rail (a kerb, the next block, a platform).
//!   The outer wheels hang below the rail line and meet its face; the trucks and deck, though above its top, catch
//!   its corner.
//!
//! Not retail, and only on those maps (`GamePhysics::lip_step`), while grinding toward the open end of a rail: board
//! contacts that push the board back there lose phantom walls, lift a part below a low lip onto it (at most LIFT a
//! tick, as a wheel rolls up a kerb) and stop pushing back a part already above it. Anything standing more than LIP
//! above the rail (a wall) still stops the board.
use super::{GamePhysics, SkaterRuntime};
use skate_core::{
    math::Vector3,
    physics::{
        board_step::{BoardCollision, CollisionBody},
        board_world::BoardWorld,
        contact::RetailContactInput,
    },
};

type P = [f32; 3];

/// The highest a lip's top may stand above the rail and still be rolled over.
const LIP: f32 = 0.10;
/// The most a part rises in one tick (0.9 m/s at 60 Hz), so a lip is climbed, not jumped.
const LIFT: f32 = 0.015;
/// Where a blocking contact with a lip counts, along the rail from its end.
const ZONE: std::ops::RangeInclusive<f32> = -0.15..=0.6;
/// Where a phantom wall counts, along the rail from its end.
const NEAR: std::ops::RangeInclusive<f32> = -0.6..=0.6;
/// How far off its face a contact point must lie to be a phantom (a bend at the face's own edge moves it far less).
const OUTSIDE: f32 = 0.02;

/// The end of the rail a grind is heading for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RailEnd {
    pub point: P,
    /// Unit, the way the board travels.
    pub direction: P,
}

/// The end of the rail ahead of an active grind, unless a rail carries on from it within 30 degrees.
pub(crate) fn ahead(physics: &GamePhysics, skater: &SkaterRuntime) -> Option<RailEnd> {
    skater.grind.active_family()?;
    let g = &skater.player_input.processed.grind;
    let v = |raw: [u32; 4]| [0, 1, 2].map(|i| f32::from_bits(raw[i]));
    let (start, end) = (v(g.primitive_start_1264), v(g.primitive_end_1280));
    let direction = unit(v(g.direction_1136))?;
    let point = if dot(sub(end, start), direction) > 0. { end } else { start };
    let near = physics.grind_world.query(point.map(|x| x - 0.02), point.map(|x| x + 0.02)).ok()?;
    let carries_on = near.iter().any(|&i| {
        let p = physics.grind_world.primitives()[i];
        let (a, b) = (p3(p.start), p3(p.end));
        [(a, b), (b, a)]
            .into_iter()
            .any(|(from, to)| dist(from, point) < 0.01 && unit(sub(to, from)).is_some_and(|d| dot(d, direction) > 0.87))
    });
    (!carries_on).then_some(RailEnd { point, direction })
}

/// Whether a board contact made by `face` is a phantom wall at `end` (see the module): it pushes the board back along
/// the rail near the end from a point more than OUTSIDE off the face.
pub(crate) fn phantom(end: RailEnd, face: [Vector3; 3], contact: &RetailContactInput) -> bool {
    let b = v3(contact.position_on_b);
    dot(v3(contact.normal), end.direction) < -0.2
        && NEAR.contains(&dot(sub(b, end.point), end.direction))
        && outside(b, face.map(v3)) > OUTSIDE
}

/// The top of a low lip at `at` past `end`: the first face a line meets going down from above the rail, when it stands
/// no more than LIP above the rail and nothing taller stands across the way there (a wall).
pub(crate) fn lip_top(world: &BoardWorld, at: P, end: RailEnd) -> Option<f32> {
    let line = |a: P, b: P| {
        world.query_thin_line(Vector3::new(a[0], a[1], a[2]), Vector3::new(b[0], b[1], b[2])).ok().flatten()
    };
    let rail = end.point[1];
    let over = [at[0], rail + LIP + 0.05, at[2]];
    if line(add(over, scale(end.direction, -0.2)), add(over, scale(end.direction, 0.2))).is_some() {
        return None;
    }
    let top = line([at[0], rail + LIP + 0.05, at[2]], [at[0], rail - 0.2, at[2]])?.geometry.position.y;
    (top - rail <= LIP).then_some(top)
}

/// Each contact that pushes a board part back off a low lip at the end of the rail instead lifts the part toward the
/// lip's top, or, when the part is already above it, goes (see the module). `wheel_bottoms`: each wheel's lowest
/// point (the other parts use the contact's own point); `lip`: the top of a low lip at a point ([`lip_top`]).
pub(crate) fn step_over(
    contacts: &mut Vec<BoardCollision>,
    end: RailEnd,
    wheel_bottoms: [f32; 4],
    lip: impl Fn(P) -> Option<f32>,
) {
    contacts.retain_mut(|c| {
        let CollisionBody::Board(part) = c.body_a else { return true };
        if c.body_b != CollisionBody::StaticWorld {
            return true;
        }
        let n = v3(c.contact.normal);
        if dot(n, end.direction) > -0.5 || n[1] > 0.7 {
            return true;
        }
        let b = v3(c.contact.position_on_b);
        let along = dot(sub(b, end.point), end.direction);
        if !ZONE.contains(&along) || !(-0.15..=LIP).contains(&(b[1] - end.point[1])) {
            return true;
        }
        let Some(top) = lip(add(b, scale(end.direction, 0.03))) else { return true };
        let a = v3(c.contact.position_on_a);
        let bottom = wheel_bottoms.get(part.index()).copied().unwrap_or(a[1]);
        let rise = (top - bottom).min(LIFT);
        if rise <= 0. {
            // Above the lip already: its corner only catches the part through the early contact.
            return false;
        }
        // Separation is (b - a) along the normal, positive when the part is in: the solve lifts it by `rise`.
        c.contact.normal = Vector3::new(0., 1., 0.);
        c.contact.position_on_a = Vector3::new(a[0], bottom, a[2]);
        c.contact.position_on_b = Vector3::new(a[0], bottom + rise, a[2]);
        true
    });
}

/// How far `q`, taken onto the triangle's plane, lies outside the triangle (0 inside or for a degenerate triangle).
fn outside(q: P, v: [P; 3]) -> f32 {
    let Some(n) = unit(cross(sub(v[1], v[0]), sub(v[2], v[0]))) else { return 0. };
    let q = sub(q, scale(n, dot(sub(q, v[0]), n)));
    if (0..3).all(|i| dot(cross(sub(v[(i + 1) % 3], v[i]), sub(q, v[i])), n) >= 0.) {
        return 0.;
    }
    (0..3).map(|i| segment_distance(q, v[i], v[(i + 1) % 3])).fold(f32::INFINITY, f32::min)
}

fn segment_distance(p: P, a: P, b: P) -> f32 {
    let ab = sub(b, a);
    let t = (dot(sub(p, a), ab) / dot(ab, ab).max(1e-12)).clamp(0., 1.);
    dist(p, add(a, scale(ab, t)))
}

fn p3(v: [f32; 4]) -> P {
    [v[0], v[1], v[2]]
}
fn v3(v: Vector3) -> P {
    [v.x, v.y, v.z]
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
fn dist(a: P, b: P) -> f32 {
    dot(sub(a, b), sub(a, b)).sqrt()
}
fn unit(a: P) -> Option<P> {
    let n = dot(a, a).sqrt();
    (n > 1e-6).then(|| scale(a, 1. / n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use skate_core::physics::board::BodyId;

    const END: RailEnd = RailEnd { point: [10., 1., 0.], direction: [1., 0., 0.] };

    fn input(normal: P, at: P) -> RetailContactInput {
        let v = |p: P| Vector3::new(p[0], p[1], p[2]);
        RetailContactInput {
            position_on_a: v(at),
            position_on_b: v(at),
            normal: v(normal),
            restitution: 0.,
            static_friction: 0.5,
            dynamic_friction: 0.4,
            tag: 7,
        }
    }

    fn contact(part: BodyId, normal: P, at: P) -> BoardCollision {
        BoardCollision {
            body_a: CollisionBody::Board(part),
            body_b: CollisionBody::StaticWorld,
            contact: input(normal, at),
        }
    }

    /// A lip level with the rail top everywhere.
    fn level(_: P) -> Option<f32> {
        Some(1.)
    }

    /// The back of a post 5 cm past the end, its top 12 cm under the rail (Skate 1's handrail at 131, -1426).
    fn post(x: f32) -> [Vector3; 3] {
        [Vector3::new(x, 0.88, -0.1), Vector3::new(x, 0.88, 0.), Vector3::new(x, 0.17, -0.1)]
    }

    #[test]
    fn a_contact_bent_onto_a_faces_plane_far_off_the_face_is_a_phantom_wall() {
        // The wheel 3 cm over the rail, pushed back from the post's plane 15 cm above the post.
        assert!(phantom(END, post(10.05), &input([-1., 0., 0.], [10.05, 1.03, -0.09])));
    }

    #[test]
    fn a_contact_on_its_face_is_not_a_phantom() {
        assert!(!phantom(END, post(10.05), &input([-1., 0., 0.], [10.05, 0.7, -0.08])));
        // Just past the face's edge, as a bend at that edge leaves it.
        assert!(!phantom(END, post(10.05), &input([-1., 0., 0.], [10.05, 0.89, -0.05])));
    }

    #[test]
    fn phantoms_away_from_the_end_or_not_pushing_back_are_left() {
        assert!(!phantom(END, post(8.05), &input([-1., 0., 0.], [8.05, 1.03, -0.09])));
        assert!(!phantom(END, post(10.05), &input([0., 1., 0.], [10.05, 1.03, -0.09])));
    }

    #[test]
    fn a_wheel_stopped_by_a_low_lip_at_the_rail_end_is_lifted_onto_it() {
        // The outer front wheel, hanging 3 cm under the rail, runs into the lip's face right at the end.
        let mut contacts = vec![contact(BodyId::LeftFrontWheel, [-1., 0., 0.], [10., 0.97, 0.11])];
        step_over(&mut contacts, END, [0.97; 4], level);
        let c = contacts[0].contact;
        assert_eq!(c.normal, Vector3::new(0., 1., 0.));
        assert_eq!(c.position_on_a, Vector3::new(10., 0.97, 0.11));
        assert!((c.position_on_b.y - c.position_on_a.y - LIFT).abs() < 1e-6, "{c:?}");
        assert_eq!((c.position_on_b.x, c.position_on_b.z), (10., 0.11));
    }

    #[test]
    fn the_last_bit_of_a_lip_is_lifted_exactly() {
        let mut contacts = vec![contact(BodyId::FrontTruck, [-0.85, 0.52, 0.], [10.02, 0.995, 0.])];
        step_over(&mut contacts, END, [0.9; 4], level);
        let c = contacts[0].contact;
        assert!((c.position_on_b.y - 1.).abs() < 1e-6, "rises to the top, not LIFT past it: {c:?}");
    }

    #[test]
    fn a_part_already_over_the_lip_no_longer_pushes_back() {
        // The deck's front edge 2 cm above the lip catches its corner (New San Vanelona 1151, -602).
        let mut contacts = vec![
            contact(BodyId::Deck, [-0.9, 0.44, 0.], [10., 1.02, 0.]),
            contact(BodyId::RightFrontWheel, [-1., 0., 0.], [10., 1.02, -0.06]),
        ];
        step_over(&mut contacts, END, [1.01; 4], level);
        assert!(contacts.is_empty(), "{contacts:?}");
    }

    #[test]
    fn a_wall_at_the_rail_end_still_stops_the_board() {
        let before = contact(BodyId::Deck, [-1., 0., 0.], [10., 1.08, 0.]);
        let mut contacts = vec![before];
        step_over(&mut contacts, END, [0.97; 4], |_| None);
        assert_eq!(contacts.len(), 1);
        assert_eq!(contacts[0].contact, before.contact);
    }

    #[test]
    fn contacts_that_do_not_block_the_end_are_left_alone() {
        for c in [
            // Too far back along the rail.
            contact(BodyId::LeftFrontWheel, [-1., 0., 0.], [9.5, 0.97, 0.11]),
            // Ground under the wheel, and a gentle slope it rolls up anyway.
            contact(BodyId::LeftFrontWheel, [0., 1., 0.], [10.1, 0.97, 0.11]),
            contact(BodyId::LeftFrontWheel, [-0.3, 0.95, 0.], [10.1, 0.97, 0.11]),
            // A side face along the rail.
            contact(BodyId::LeftFrontWheel, [0., 0., -1.], [10., 0.97, 0.11]),
            // Too high above the rail to be a lip.
            contact(BodyId::Deck, [-1., 0., 0.], [10., 1.2, 0.]),
        ] {
            let mut contacts = vec![c];
            step_over(&mut contacts, END, [0.97; 4], level);
            assert_eq!(contacts.len(), 1);
            assert_eq!(contacts[0].contact, c.contact);
        }
    }
}
