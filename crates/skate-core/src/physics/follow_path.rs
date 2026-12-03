//! PHYSICS_STATE_FOLLOW_PATH 105's deck drive (TU3): the Update's pull 0x82C05D78 and the board path 0x82C05EC0
//! (origin 0x82C056B0, velocity 0x82C05868, heading 0x82C05988), which PhysicsGround's and SlideGround's
//! PostPhysics 0x82D387A8 also run while the external-physics record's bit 31 is set. The record is a skater's
//! controller feed (a Skate 3 leader's 0x8246DB50 / 0x824702AC); every vector is the deck part's (body 6).
use crate::{player::wipeout_state::orientation::signed_angle, trigonometry::sin_cos};

pub type V = [f32; 4];

/// The record's flag bits (ExternalPhysicsInput.flags, ProcessedPhysIn+0x6F0).
pub const FOLLOW: u32 = 1 << 31;
pub const POSITION: u32 = 1 << 30;
pub const HEADING: u32 = 1 << 29;
pub const VELOCITY: u32 = 1 << 28;
/// Off the board (the controller's +0x39A): the selector leaves 105 for 100 (0x82D8B44C).
pub const ON_FOOT: u32 = 1 << 25;

/// [[0x830CFDA4]+0x110]: Attrib class 0x527C93F55CFC663D / default, layout +0x00..+0x14 in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardPathSettings {
    /// +0x00 / +0x04: the deck velocity's step limit and rate (0x82C05868).
    pub velocity_limit: f32,
    pub velocity_rate: f32,
    /// +0x08 / +0x0C: the deck origin's step limit and rate (0x82C056B0).
    pub position_limit: f32,
    pub position_rate: f32,
    /// +0x10 (degrees, x 0x8206D110) / +0x14: the deck heading's step limit and rate (0x82C05988).
    pub heading_limit_degrees: f32,
    pub heading_rate: f32,
}

/// 0x830BD350, splat 1e-6 (0x82F826F8): a correction no longer than this is none.
const EPSILON: f32 = f32::from_bits(0x3586_37BD);

fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: V, s: f32) -> V {
    a.map(|v| v * s)
}
fn dot3(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length3(a: V) -> f32 {
    dot3(a, a).sqrt()
}
fn xyz_over(v: V, w: V) -> V {
    [v[0], v[1], v[2], w[3]]
}

/// 0x82BD3D90: `v` held to at most `limit` long; under 2^-16 left as it is.
fn clamp_length(v: V, limit: f32) -> V {
    let length = length3(v);
    if !(length >= f32::from_bits(0x3780_0000)) {
        return v;
    }
    let bound = if limit - length >= -0.0 { length } else { limit };
    let inverse = 1.0 / length;
    v.map(|x| (x * bound) * inverse)
}

/// 0x82BD41B0: `from` moved toward `to` by at most `limit`, all of the way within it.
fn approach(from: V, to: V, limit: f32) -> V {
    let d = sub(to, from);
    let length = length3(d);
    if limit >= length {
        return to;
    }
    std::array::from_fn(|i| d[i].mul_add(limit / length, from[i]))
}

/// 0x82C056B0 / 0x82C05868: `from` moved toward `to` by `rate` of the gap, at most `limit`; none under 1e-6. The w
/// lane stays `from`'s.
fn nudge(from: V, to: V, rate: f32, limit: f32) -> V {
    let d = scale(sub(to, from), rate);
    let length = length3(d);
    if !(length > EPSILON) {
        return from;
    }
    let step = length.min(limit);
    let inverse = 1.0 / length;
    let moved: V = std::array::from_fn(|i| (d[i] * inverse).mul_add(step, from[i]));
    xyz_over(moved, from)
}

/// 0x82C05D78 (record bit 30, the Update): the deck's new velocity: toward the one that reaches `target` (the
/// record's vectors[3]) from the deck part's origin in one `timestep`, held to 40 m/s (0x82BD3D90), changed by at
/// most 5 m/s (0x82BD41B0); its w lane kept.
pub fn pull(target: V, origin: V, velocity: V, timestep: f32) -> V {
    let want = clamp_length(scale(sub(target, origin), 1.0 / timestep), 40.0);
    xyz_over(approach(velocity, want, 5.0), velocity)
}

/// 0x82C056B0 (bit 30): the deck part's origin toward `target` (vectors[3]).
pub fn nudge_origin(target: V, origin: V, s: &BoardPathSettings) -> V {
    nudge(origin, target, s.position_rate, s.position_limit)
}

/// 0x82C05868 (bit 28): the deck's velocity toward `target` (vectors[4]).
pub fn nudge_velocity(target: V, velocity: V, s: &BoardPathSettings) -> V {
    nudge(velocity, target, s.velocity_rate, s.velocity_limit)
}

/// 0x82C05988 (bit 29): the deck part's rows (right, up, at) turned about `ground`'s up (Reckoning board+0x124
/// matrix+0x2F0, its rows) toward `target`'s heading (vectors[2]): the heading in `ground`'s plane against its At
/// (0x8296EC98 about its Up), folded to a half turn, times the rate, held to the limit; the board's position is
/// kept (0x82C0B2C8 moves the whole board to the result).
pub fn turn_heading(target: V, ground: [V; 3], deck: [V; 3], s: &BoardPathSettings) -> [V; 3] {
    let local = [dot3(ground[0], target), 0.0, dot3(ground[2], target), 0.0];
    let length = length3(local);
    let dir = if length > EPSILON { scale(local, 1.0 / length) } else { [0.0; 4] };
    let angle = signed_angle([0.0, 0.0, 1.0, 0.0], dir, [0.0, 1.0, 0.0, 0.0]);
    let turns = angle * f32::from_bits(0x3E22_F983);
    let mut fraction = turns - turns.floor();
    if fraction > 0.5 {
        fraction -= 1.0;
    }
    let limit = s.heading_limit_degrees * f32::from_bits(0x3C8E_FA35);
    let step = (fraction * f32::from_bits(0x40C9_0FDB) * s.heading_rate).max(-limit).min(limit);
    let (sin, cos) = sin_cos(step);
    let turn = [[cos, 0.0, -sin], [0.0, 1.0, 0.0], [sin, 0.0, cos]];
    deck.map(|row| {
        let e = [dot3(ground[0], row), dot3(ground[1], row), dot3(ground[2], row)];
        let f: [f32; 3] = std::array::from_fn(|k| e[0] * turn[0][k] + e[1] * turn[1][k] + e[2] * turn[2][k]);
        std::array::from_fn(|k| if k < 3 { f[0] * ground[0][k] + f[1] * ground[1][k] + f[2] * ground[2][k] } else { row[3] })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: BoardPathSettings = BoardPathSettings {
        velocity_limit: 0.2,
        velocity_rate: 0.5,
        position_limit: 0.02,
        position_rate: 1.0,
        heading_limit_degrees: 2.0,
        heading_rate: 0.5,
    };

    fn near(a: V, b: V) -> bool {
        (0..4).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn the_pull_heads_for_the_target_at_most_five_faster_a_frame() {
        // 1 m ahead at 60 Hz wants 60 m/s, held to 40; from rest the velocity moves 5 m/s toward it.
        let v = pull([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 7.0], 1.0 / 60.0);
        assert!(near(v, [5.0, 0.0, 0.0, 7.0]), "{v:?}");
        // Already moving 4.99 m/s toward a target 0.0833 m ahead (5 m/s): there in one step.
        let v = pull([5.0 / 60.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], [4.99, 0.0, 0.0, 0.0], 1.0 / 60.0);
        assert!(near(v, [5.0, 0.0, 0.0, 0.0]), "{v:?}");
    }

    #[test]
    fn the_origin_moves_two_centimetres_a_frame_at_most() {
        assert!(near(nudge_origin([1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], &S), [0.02, 0.0, 0.0, 1.0]));
        assert!(near(nudge_origin([0.01, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], &S), [0.01, 0.0, 0.0, 1.0]));
        assert!(near(nudge_origin([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], &S), [0.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn the_velocity_halves_its_gap_at_most_point_two_a_frame() {
        assert!(near(nudge_velocity([2.0, 0.0, 0.0, 0.0], [0.0; 4], &S), [0.2, 0.0, 0.0, 0.0]));
        assert!(near(nudge_velocity([0.2, 0.0, 0.0, 0.0], [0.0; 4], &S), [0.1, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn the_deck_turns_two_degrees_a_frame_toward_the_heading() {
        let ground = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let deck = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let turned = turn_heading([1.0, 0.0, 0.0, 0.0], ground, deck, &S);
        let step = 2.0 * f32::from_bits(0x3C8E_FA35);
        assert!(near(turned[2], [step.sin(), 0.0, step.cos(), 0.0]), "{:?}", turned[2]);
        assert!(near(turned[1], [0.0, 1.0, 0.0, 0.0]));
        // A heading 1 degree off turns half of it; straight ahead not at all.
        let one = 1f32.to_radians();
        let half = turn_heading([one.sin(), 0.0, one.cos(), 0.0], ground, deck, &S);
        assert!((half[2][0] - (0.5 * one).sin()).abs() < 1e-4, "{:?}", half[2]);
        assert!(near(turn_heading([0.0, 0.0, 1.0, 0.0], ground, deck, &S)[2], [0.0, 0.0, 1.0, 0.0]));
    }
}
