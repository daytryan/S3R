"""Where a later mesh of a Skate 1 model lies on an earlier one, the later one shows (Skate 1 draws a model's meshes in
order, depth tested LESSEQUAL): its faces there move to a depth-biased copy. SKATE1_DISC runs the disc test:
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_coplanar.py" """
import os, sys, tempfile, unittest
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO), str(REPO / 'tools/vendor/utt'),
                str(REPO / 'tools/vendor/university/tools/vanilla_map_extraction/tools')]
import s1_coplanar
DISC = os.environ.get('SKATE1_DISC')


def quad(x0, z0, x1, z1, y=0.0, flip=False):
    """A horizontal quad (two faces, split on its diagonal); flip turns it to face the other way."""
    v = np.array([[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]], np.float32)
    f = np.array([[0, 2, 1], [0, 3, 2]], np.uint32)
    return v, (f[:, ::-1].copy() if flip else f)


def tilted(x0, z0, x1, z1):
    """A quad on the plane y = 0.3 x + 0.1 z + 5, as 32-bit positions."""
    xz = np.array([[x0, z0], [x1, z0], [x1, z1], [x0, z1]], np.float64)
    v = np.column_stack([xz[:, 0], 0.3 * xz[:, 0] + 0.1 * xz[:, 1] + 5, xz[:, 1]]).astype(np.float32)
    return v, np.array([[0, 2, 1], [0, 3, 2]], np.uint32)


class Covering(unittest.TestCase):
    def test_a_later_mesh_on_an_earlier_one_is_marked(self):
        marks = s1_coplanar.covering([quad(0, 0, 4, 4), quad(1, 1, 3, 3)])
        self.assertEqual([m.tolist() for m in marks], [[False, False], [True, True]])

    def test_the_earlier_mesh_never_moves_even_when_it_is_the_smaller(self):
        marks = s1_coplanar.covering([quad(1, 1, 3, 3), quad(0, 0, 4, 4)])
        self.assertEqual([m.tolist() for m in marks], [[False, False], [True, True]])

    def test_only_the_faces_over_the_earlier_mesh_move(self):
        # the later strip runs past the earlier square: its far half (x 4..8, two faces of a second quad) stays put
        v1, f1 = quad(0, 0, 4, 4)
        v2a, f2a = quad(2, 0, 4, 4)
        v2b, f2b = quad(4, 0, 8, 4)
        later = (np.concatenate([v2a, v2b]), np.concatenate([f2a, f2b + 4]))
        marks = s1_coplanar.covering([(v1, f1), later])
        self.assertEqual(marks[1].tolist(), [True, True, False, False])

    def test_a_gap_a_flip_or_a_shared_edge_is_not_an_overlay(self):
        for later in (quad(1, 1, 3, 3, y=0.01), quad(1, 1, 3, 3, flip=True), quad(4, 0, 8, 4)):
            marks = s1_coplanar.covering([quad(0, 0, 4, 4), later])
            self.assertFalse(any(m.any() for m in marks))

    def test_far_from_the_origin_float_rounding_still_counts_as_coplanar(self):
        # the X Games stadium sits near z 2000 m: 32-bit positions there are 0.24 mm apart
        far = [quad(0, 1990, 4, 1994, y=-16.668), quad(1, 1991, 3, 1993, y=np.float32(-16.668) + np.float32(1.5e-4))]
        self.assertTrue(s1_coplanar.covering(far)[1].all())


class Split(unittest.TestCase):
    def test_marked_faces_move_to_a_biased_copy_with_their_own_vertices(self):
        with tempfile.TemporaryDirectory() as root:
            (v0, f0), (v1, f1) = quad(0, 0, 4, 4), quad(1, 1, 3, 3)
            uv1 = np.arange(8, dtype=np.float32).reshape(4, 2)
            arrays = {'vertices_0': v0, 'faces_0': f0, 'vertices_1': v1, 'faces_1': f1, 'uvs_1': uv1,
                      'vertices_7': v0, 'faces_7': f0}  # 7: a mesh finish() dropped, still in the archive
            np.savez(Path(root) / 'a.npz', **arrays)
            mesh = lambda i, **kw: {'index': i, 'shader_name': 'environmentsimple.default', 'alpha_mode': 0,
                                    'retail_parameters': {'AttribulatorMaterialName': ['model_lightmap']}, **kw}
            m = {'models': [{'asset_id': '0x1', 'npz': 'a.npz', 'meshes': [mesh(0), mesh(1)]}]}
            self.assertEqual(s1_coplanar.later_wins(m, root), 2)
            meshes = m['models'][0]['meshes']
            self.assertEqual([x['index'] for x in meshes], [0, 1, 8])
            self.assertEqual(meshes[2]['retail_parameters'],
                             {'AttribulatorMaterialName': ['model_lightmap'], 'zbias': ['1']})
            self.assertNotIn('zbias', meshes[1]['retail_parameters'])
            with np.load(Path(root) / 'a.npz') as z:
                self.assertEqual(len(z['faces_1']), 0)
                np.testing.assert_array_equal(z['faces_0'], f0)
                np.testing.assert_array_equal(z['vertices_8'][z['faces_8']], v1[f1])
                np.testing.assert_array_equal(z['uvs_8'][z['faces_8']], uv1[f1])

    def test_blended_and_biased_meshes_take_no_part(self):
        with tempfile.TemporaryDirectory() as root:
            (v0, f0), (v1, f1) = quad(0, 0, 4, 4), quad(1, 1, 3, 3)
            np.savez(Path(root) / 'a.npz', vertices_0=v0, faces_0=f0, vertices_1=v1, faces_1=f1)
            for later in ({'alpha_mode': 2}, {'retail_parameters': {'zbias': ['1']}}, {'shader_name': 'tree.default'}):
                m = {'models': [{'asset_id': '0x1', 'npz': 'a.npz', 'meshes': [
                    {'index': 0, 'shader_name': 'environmentsimple.default', 'alpha_mode': 0},
                    {'index': 1, 'shader_name': 'environmentsimple.default', 'alpha_mode': 0, **later}]}]}
                self.assertEqual(s1_coplanar.later_wins(m, root), 0)


class AcrossModels(unittest.TestCase):
    def run_two(self, first, second):
        """Two one-mesh models in map order: how many faces moved, and each model's mesh indices after."""
        with tempfile.TemporaryDirectory() as root:
            for name, (v, f) in (('a', first), ('b', second)):
                np.savez(Path(root) / f'{name}.npz', vertices_0=v, faces_0=f)
            mesh = lambda: {'index': 0, 'shader_name': 'environmentsimple.default', 'alpha_mode': 0}
            m = {'models': [{'asset_id': '0xa', 'npz': 'a.npz', 'meshes': [mesh()]},
                            {'asset_id': '0xb', 'npz': 'b.npz', 'meshes': [mesh()]}]}
            moved = s1_coplanar.later_wins(m, root)
            return moved, [[(x['index'], 'zbias' in x.get('retail_parameters', {})) for x in model['meshes']]
                           for model in m['models']]

    def test_the_later_model_moves_whichever_is_bigger(self):
        self.assertEqual(self.run_two(quad(0, 0, 4, 4), quad(1, 1, 3, 3)), (2, [[(0, False)], [(0, False), (1, True)]]))
        self.assertEqual(self.run_two(quad(1, 1, 3, 3), quad(0, 0, 4, 4)), (2, [[(0, False)], [(0, False), (1, True)]]))

    def test_models_apart_or_a_level_apart_stay(self):
        self.assertEqual(self.run_two(quad(0, 0, 4, 4), quad(10, 10, 14, 14))[0], 0)
        self.assertEqual(self.run_two(quad(0, 0, 4, 4), quad(1, 1, 3, 3, y=0.2))[0], 0)

    def test_a_tilted_plane_two_kilometres_out_still_matches(self):
        self.assertEqual(self.run_two(tilted(2000, 1000, 2004, 1004), tilted(2001, 1001, 2003, 1003))[0], 2)


@unittest.skipUnless(DISC, 'set SKATE1_DISC')
class Disc(unittest.TestCase):
    def test_the_x_games_seat_tiers_win_over_the_walkway_they_lie_on(self):
        import prepare_hawaiian_dream as prep, s1_materials, s1_streams
        from mdl_parser import parse_rx2 as parse_model
        stream = Path(DISC) / 'data/content/world/stream'
        asset = next(a for a in s1_streams.load_stream(stream, 'BAM') if a.record.asset_id == 0x9B8F587F3799277F)
        parsed = parse_model(asset.data, strict=False)
        bound, _ = s1_materials.bind(asset.data, prep._group_material_parameters(parsed.materials), len(parsed.meshes))
        drawn = [(i, mesh, g) for i, (mesh, g) in enumerate(zip(parsed.meshes, bound))
                 if s1_coplanar.takes_part({'index': i, **s1_materials.material_metadata(bound, i)})]
        marks = s1_coplanar.covering([(mesh.vertices, mesh.faces) for _, mesh, _ in drawn])
        moved = {g['Name'][0].split('_0x')[0] for (_, _, g), mark in zip(drawn, marks) if mark.any()}
        self.assertEqual(moved, {'xGames_concrete_seating_seattiers'})  # the vip boxes' floor/ceiling pairs face apart
        heights = np.concatenate([mesh.vertices[mesh.faces[mark]][..., 1].ravel()
                                  for (_, mesh, _), mark in zip(drawn, marks) if mark.any()])
        np.testing.assert_allclose(heights, -16.668, atol=1e-3)


if __name__ == '__main__':
    unittest.main()
