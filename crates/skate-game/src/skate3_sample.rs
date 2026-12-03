//! Skate 3's path sample (TU3 0x82459D08 -> 0x82454DB0): the point a Skate 3 leader's controller reads off his
//! recording, segment `node` -> `node + 1` at `frac` (A, B, t), or past the end the last node itself (0x82454520).
//! - position: the cubic Hermite through A and B, their steps x the segment's ticks (B's +0x24) as tangents
//!   (0x82454020), evaluated as [t^3 t^2 t 1] x the basis at 0x830BD3C0 (rows 2 -2 1 1 / -3 3 -2 -1 / 0 0 1 0 /
//!   1 0 0 0, copied from 0x8232FB20 / FB10 / F5E0 / F660 by 0x82F82790) x (A, B, A's, B's tangent) (0x8296F610);
//! - step: inside (0.01, 0.99) with over 0.1 ticks the Hermite's central difference at t -+ 0.01, x 50 / ticks;
//!   else the nearer node's own (A up to t = 0.5) (0x82454210);
//! - board and skater (+0x18, +0x1C): the slerp of A's and B's unpacked quaternions (0x824548A0, 0x82454B28: the
//!   camera's 0x82E07540 code), packed (0x82459B48) as the sample stores it; its readers unpack it (0x82459BF0);
//! - corridor half-widths (+0x25, +0x26): A + trunc((B - A) x t), bytes; state (+0x27), flags (+0x28) and the
//!   ExtendedNodeData (+0x20): the nearer node's (B from t = 0.5).
use crate::skate2_rider::{Path, Sample};
use bevy::math::{Quat, Vec3};

/// A sample, as 0x82454DB0 leaves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Point {
    pub pos: Vec3,
    pub step: Vec3,
    /// Packed board and skater quaternions (+0x18, +0x1C).
    pub board: [u8; 4],
    pub skater: [u8; 4],
    /// Corridor half-widths, left then right, in 0.02 m (+0x25, +0x26).
    pub widths: [u8; 2],
    pub state: u8,
    pub flags: u8,
    /// The node whose ExtendedNodeData it carries.
    pub ext: usize,
}

impl Point {
    /// The board's orientation, as its readers unpack it.
    pub fn board(&self) -> Quat {
        Quat::from_array(unpack(self.board))
    }
    pub fn skater(&self) -> Quat {
        Quat::from_array(unpack(self.skater))
    }
}

/// 0x830BD3C0: the Hermite basis, row k the t^(3-k) term over (A, B, A's tangent, B's tangent).
const HERMITE: [[f32; 4]; 4] = [[2., -2., 1., 1.], [-3., 3., -2., -1.], [0., 0., 1., 0.], [1., 0., 0., 0.]];

pub(crate) fn sample(path: &Path, s: Sample) -> Point {
    let last = path.pos.len() - 1;
    if s.node >= last {
        let [board, skater] = packed(path, last);
        return Point {
            pos: Vec3::from_array(path.pos[last]),
            step: Vec3::from_array(path.step[last]),
            board,
            skater,
            widths: path.widths[last],
            state: path.state[last],
            flags: path.flags[last],
            ext: last,
        };
    }
    let (a, b, t) = (s.node, s.node + 1, s.frac);
    let ticks = path.ticks[b] as f32;
    let tangent = |n: usize| path.step[n].map(|v| v * ticks);
    let g = [path.pos[a], path.pos[b], tangent(a), tangent(b)];
    let step = if t > 0.01 && t < 0.99 && ticks > 0.1 {
        (hermite(&g, t + 0.01) - hermite(&g, t - 0.01)) * (50. / ticks)
    } else {
        Vec3::from_array(path.step[if t > 0.5 { b } else { a }])
    };
    let ([board_a, skater_a], [board_b, skater_b]) = (packed(path, a), packed(path, b));
    let slerp = |p: [u8; 4], q: [u8; 4]| pack(skate_core::camera::shot_orientation::slerp(unpack(p), unpack(q), t));
    let width = |i: usize| {
        let (wa, wb) = (path.widths[a][i], path.widths[b][i]);
        wa.wrapping_add((((wb as i32 - wa as i32) as f32 * t) as i64) as u8)
    };
    let near = if t < 0.5 { a } else { b };
    Point {
        pos: hermite(&g, t),
        step,
        board: slerp(board_a, board_b),
        skater: slerp(skater_a, skater_b),
        widths: [width(0), width(1)],
        state: path.state[near],
        flags: path.flags[near],
        ext: near,
    }
}

/// 0x8296F610: [t^3 t^2 t 1] x [`HERMITE`] x `g`, in its order of products and fused sums.
fn hermite(g: &[[f32; 3]; 4], t: f32) -> Vec3 {
    let t2 = t * t;
    let powers = [t2 * t, t2, t, 1.];
    Vec3::from_array(std::array::from_fn(|i| {
        let c = HERMITE.map(|h| g[3][i].mul_add(h[3], g[2][i].mul_add(h[2], g[1][i].mul_add(h[1], g[0][i] * h[0]))));
        c[3].mul_add(powers[3], c[2].mul_add(powers[2], c[1].mul_add(powers[1], c[0] * powers[0])))
    }))
}

/// Node `n`'s packed quaternions: the export's bytes (tools/skate3_ai_paths.py `packed`); a path given only as floats
/// (the driver's tests) has them packed by 0x82459B48.
fn packed(path: &Path, n: usize) -> [[u8; 4]; 2] {
    match path.packed.get(n) {
        Some(&[board, skater]) => [board.to_be_bytes(), skater.to_be_bytes()],
        None => [pack(path.board[n]), pack(path.skater[n])],
    }
}

/// 0x82459B48: a byte each, the low byte of trunc((q + 1) x 127.5).
pub(crate) fn pack(q: [f32; 4]) -> [u8; 4] {
    q.map(|v| (((v + 1.) * 127.5) as i64) as u8)
}

/// 0x82459BF0: b x 2/255 - 1 (fmsubs), normalized (vrsqrtefp and two Newton steps).
pub(crate) fn unpack(b: [u8; 4]) -> [f32; 4] {
    let u = b.map(|x| (x as f32).mul_add(f32::from_bits(0x3C00_8081), -1.));
    let square = u[0] * u[0] + u[1] * u[1] + u[2] * u[2] + u[3] * u[3];
    let mut r = skate_core::physics::reciprocal_square_root_estimate(square);
    for _ in 0..2 {
        r = (r * 0.5).mul_add((-square).mul_add(r * r, 1.), r);
    }
    u.map(|v| v * r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A turns toward B: A at the origin stepping 0.1 m a tick along +Z, B 4 m along +X stepping back along -Z, 20
    /// ticks on; a third node 1 m on. Node i's state i, flags 2i; widths A 10 / 50, B 30 / 20.
    fn bend() -> Path {
        Path {
            name: "t".into(),
            pos: vec![[0., 0., 0.], [4., 0., 0.], [5., 0., 0.]],
            step: vec![[0., 0., 0.1], [0., 0., -0.1], [0.05, 0., 0.]],
            ticks: vec![0, 20, 20],
            state: vec![0, 1, 2],
            board: vec![[0., 0., 0., 1.], [0., 0.7071068, 0., 0.7071068], [0., 1., 0., 0.]],
            skater: vec![[0., 0.6, 0., 0.8]; 3],
            widths: vec![[10, 50], [30, 20], [40, 40]],
            flags: vec![0, 2, 4],
            h44: 7,
            branches: Vec::new(),
            tricks: Vec::new(),
            packed: Vec::new(),
        }
    }

    #[test]
    fn the_point_is_the_hermite_through_the_two_nodes() {
        let p = bend();
        let at = |frac: f32| sample(&p, Sample { node: 0, frac }).pos;
        // [t^3 t^2 t 1] x (2 -2 1 1 / -3 3 -2 -1 / 0 0 1 0 / 1 0 0 0) x (A, B, 2 m +Z, 2 m -Z): x 3t^2 - 2t^3 times 4,
        // z 2t (1 - t)^2 - 2 (t^3 - t^2).
        assert_eq!(at(0.5), Vec3::new(2., 0., 0.5));
        assert_eq!(at(0.), Vec3::ZERO);
        assert_eq!(at(1.), Vec3::new(4., 0., 0.));
        assert!(at(0.25).distance(Vec3::new(0.625, 0., 0.375)) < 1e-6, "{:?}", at(0.25));
    }

    #[test]
    fn the_step_is_the_central_difference_inside_and_the_nearer_nodes_at_the_ends() {
        let p = bend();
        let at = |frac: f32| sample(&p, Sample { node: 0, frac }).step;
        // dH/dt at 0.5 is (6, 0, 0): 0.3 m a tick over 20 ticks, less the cubic's h^2 term (8 x 1e-4 / 20).
        assert!(at(0.5).distance(Vec3::new(0.29996, 0., 0.)) < 1e-5, "{:?}", at(0.5));
        assert_eq!(at(0.01), Vec3::new(0., 0., 0.1));
        assert_eq!(at(0.995), Vec3::new(0., 0., -0.1));
        let mut still = bend();
        still.ticks[1] = 0;
        assert_eq!(sample(&still, Sample { node: 0, frac: 0.5 }).step, Vec3::new(0., 0., 0.1));
        assert_eq!(sample(&still, Sample { node: 0, frac: 0.6 }).step, Vec3::new(0., 0., -0.1));
    }

    #[test]
    fn widths_step_in_whole_bytes_and_the_rest_is_the_nearer_nodes() {
        let p = bend();
        let s = sample(&p, Sample { node: 0, frac: 0.33 });
        assert_eq!(s.widths, [16, 41]);
        assert_eq!((s.state, s.flags, s.ext), (0, 0, 0));
        let s = sample(&p, Sample { node: 0, frac: 0.5 });
        assert_eq!((s.widths, s.state, s.flags, s.ext), ([20, 35], 1, 2, 1));
        let end = sample(&p, Sample { node: 2, frac: 0.7 });
        assert_eq!((end.pos, end.step, end.widths, end.state, end.flags, end.ext), (Vec3::new(5., 0., 0.), Vec3::new(0.05, 0., 0.), [40, 40], 2, 4, 2));
        assert_eq!(end.board, pack([0., 1., 0., 0.]));
    }

    #[test]
    fn quaternions_pack_a_byte_each_and_unpack_normalized() {
        assert_eq!(pack([0., 0., 0., 1.]), [127, 127, 127, 255]);
        assert_eq!(pack([-1., 1., 0.5, -0.5]), [0, 255, 191, 63]);
        let q = unpack([127, 127, 127, 255]);
        let n = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((n - 1.).abs() < 1e-6 && (q[0] + 1. / 255.).abs() < 1e-4 && q[3] > 0.9999, "{q:?}");
    }

    #[test]
    fn the_quaternions_are_the_slerp_packed_and_the_export_bytes_win() {
        let mut p = bend();
        let half = sample(&p, Sample { node: 0, frac: 0.5 });
        let want = pack(skate_core::camera::shot_orientation::slerp(unpack(pack(p.board[0])), unpack(pack(p.board[1])), 0.5));
        assert_eq!(half.board, want);
        let turned = half.board() * Vec3::Z;
        assert!(turned.distance(Quat::from_rotation_y(std::f32::consts::FRAC_PI_4) * Vec3::Z) < 0.02, "{turned:?}");
        p.packed = vec![[0x0102_0304, 0x0506_0708]; 3];
        let s = sample(&p, Sample { node: 0, frac: 0.2 });
        assert_eq!(s.board, pack(skate_core::camera::shot_orientation::slerp(unpack([1, 2, 3, 4]), unpack([1, 2, 3, 4]), 0.2)));
        assert_eq!(sample(&p, Sample { node: 2, frac: 0. }).skater, [5, 6, 7, 8]);
    }
}
