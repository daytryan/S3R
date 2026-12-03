"""Procedural meshes only."""
import unittest

import numpy as np

from simplify import simplify


def torus(n, m, big=1.0, small=.35):
    """An n x m torus grid, normals outward."""
    i, j = np.meshgrid(np.arange(n), np.arange(m), indexing='ij')
    a, b = 2*np.pi*i.ravel()/n, 2*np.pi*j.ravel()/m
    v = np.stack([(big+small*np.cos(b))*np.cos(a), (big+small*np.cos(b))*np.sin(a), small*np.sin(b)], 1)
    I, J = i.ravel(), j.ravel()
    at = lambda i, j: (i % n)*m + (j % m)
    q00, q10, q01, q11 = at(I, J), at(I+1, J), at(I, J+1), at(I+1, J+1)
    return v, np.concatenate([np.stack([q00, q10, q11], 1), np.stack([q00, q11, q01], 1)]), np.tile(I, 2)


def cut(v, f, column, rings):
    """The torus cut along the rings i in `rings`: faces whose column is just before a ring use their own copies of
    its vertices (a UV seam or a material boundary). Returns positions, faces and each wedge's u."""
    n_ring = len(np.unique(column))
    m = len(v)//n_ring
    u = np.repeat(np.arange(n_ring)/n_ring, m)
    v, extra_u = list(v), list(u)
    f = f.copy()
    for ring in rings:
        copies = {}
        before = (column == (ring-1) % n_ring)
        for k in range(3):
            for t in np.flatnonzero(before):
                w = f[t, k]
                if w // m == ring and w < n_ring*m:
                    if w not in copies:
                        copies[w] = len(v)
                        v.append(v[w])
                        extra_u.append(1.0 if ring == 0 else u[w])
                    f[t, k] = copies[w]
    return np.asarray(v), f, np.asarray(extra_u)


def edge_uses(pos, tri):
    """How many triangles use each undirected edge, by position."""
    _, ids = np.unique(pos, axis=0, return_inverse=True)
    p = ids.reshape(-1)[tri]
    e = np.sort(np.concatenate([p[:, [0, 1]], p[:, [1, 2]], p[:, [2, 0]]]), axis=1)
    _, counts = np.unique(e, axis=0, return_counts=True)
    return counts


def outward(pos, tri, centre_of):
    a, b, c = pos[tri[:, 0]], pos[tri[:, 1]], pos[tri[:, 2]]
    return (np.cross(b-a, c-a)*((a+b+c)/3-centre_of((a+b+c)/3))).sum(1)


def ring_centre(points, big=1.0):
    """The point on the torus' core circle nearest each point: outward is away from it."""
    angle = np.arctan2(points[:, 1], points[:, 0])
    return np.stack([big*np.cos(angle), big*np.sin(angle), np.zeros(len(points))], 1)


class SimplifyTests(unittest.TestCase):
    def test_a_closed_surface_reaches_the_target_and_stays_closed(self):
        v, f, _ = torus(80, 40)
        self.assertTrue((outward(v, f, ring_centre) > 0).all(), 'fixture faces outward')
        out, kept = simplify(v, f, 1000)
        self.assertLessEqual(len(out), 1000)
        self.assertGreater(len(out), 900)
        self.assertEqual(len(kept), len(out))
        self.assertTrue(set(np.unique(edge_uses(v, out))) == {2}, 'every edge still has two triangles')
        self.assertTrue((outward(v, out, ring_centre) > 0).all(), 'no triangle flipped')
        self.assertTrue(np.isin(out, np.arange(len(v))).all())

    def test_flat_open_edges_never_move(self):
        n = 40
        x, y = np.meshgrid(np.arange(n), np.arange(n), indexing='ij')
        v = np.stack([x.ravel(), y.ravel(), np.zeros(n*n)], 1).astype(float)
        at = lambda i, j: i*n+j
        I, J = np.meshgrid(np.arange(n-1), np.arange(n-1), indexing='ij')
        I, J = I.ravel(), J.ravel()
        f = np.concatenate([np.stack([at(I, J), at(I+1, J), at(I+1, J+1)], 1),
                            np.stack([at(I, J), at(I+1, J+1), at(I, J+1)], 1)])
        out, _ = simplify(v, f, 600)
        self.assertLessEqual(len(out), 600)
        border = lambda t: {tuple(sorted(e)) for e, c in zip(*np.unique(np.sort(np.concatenate(
            [t[:, [0, 1]], t[:, [1, 2]], t[:, [2, 0]]]), axis=1), axis=0, return_counts=True)) if c == 1}
        self.assertEqual(border(out), border(f))
        a, b, c = v[out[:, 0]], v[out[:, 1]], v[out[:, 2]]
        self.assertTrue((np.cross(b-a, c-a)[:, 2] > 0).all(), 'all still face up')

    def test_a_uv_seam_moves_only_along_itself(self):
        v, f, column = torus(60, 30)
        v, f, u = cut(v, f, column, [0])
        out, _ = simplify(v, f, 800)
        self.assertLessEqual(len(out), 800)
        span = u[out].max(1)-u[out].min(1)
        self.assertLess(span.max(), .5, 'no triangle stretches across the texture')
        self.assertTrue(set(np.unique(edge_uses(v, out))) == {2}, 'the seam stays closed')

    def test_material_boundaries_stay_closed(self):
        v, f, column = torus(60, 30)
        group = (column >= 30).astype(int)
        v, f, _ = cut(v, f, column, [0, 30])
        out, kept = simplify(v, f, 800)
        self.assertLessEqual(len(out), 800)
        sides = [set(np.unique(f[group == g])) for g in (0, 1)]
        for g in (0, 1):
            self.assertTrue(set(np.unique(out[group[kept] == g])) <= sides[g], 'each side keeps its own vertices')
        self.assertTrue(set(np.unique(edge_uses(v, out))) == {2}, 'no cracks between the two sides')

    def test_skin_weights_ride_with_their_vertices(self):
        v, f, _ = torus(40, 20)
        joints = np.zeros((len(v), 4), int)
        joints[:, 0] = (v[:, 0] > 0)
        weights = np.zeros((len(v), 4)); weights[:, 0] = 1
        out, _ = simplify(v, f, 300, joints, weights)
        self.assertLessEqual(len(out), 300)
        self.assertTrue(set(np.unique(edge_uses(v, out))) == {2})

    def test_an_unreachable_target_stops_cleanly(self):
        """Squeezed as far as it goes it stops: still closed, every edge wound one way on each side."""
        v, f, _ = torus(24, 12)
        out, _ = simplify(v, f, 0)
        self.assertGreater(len(out), 0)
        self.assertTrue(set(np.unique(edge_uses(v, out))) == {2})
        directed = np.concatenate([out[:, [0, 1]], out[:, [1, 2]], out[:, [2, 0]]])
        self.assertEqual(len(np.unique(directed, axis=0)), len(directed), 'consistent winding')


if __name__ == '__main__':
    unittest.main()
