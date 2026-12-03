"""Skate 1 shaders as the runtime's Skate 3 materials, graffiti and stickers (decals) among them. SKATE1_DISC (the
extracted Skate 1 disc folder) runs the disc tests:
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_decals.py" """
import os, struct, sys, unittest
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO), str(REPO / 'tools/vendor/utt'),
                str(REPO / 'tools/vendor/university/tools/vanilla_map_extraction/tools')]
import s1_materials
from tools.asset_pipeline.retail_material import _retail_shader_family
DISC = os.environ.get('SKATE1_DISC')


class Unit(unittest.TestCase):
    def test_shaders_map_to_runtime_families(self):
        cases = {'model_decalground': 'environment.decal', 'model_xgamesdecalenvironmentmap': 'environment.decal',
                 'model_decal2specmap': 'environment.decal', 'model_decalmap': 'environment.transparent',
                 'model_lightmap': 'environmentsimple.default', 'model_p03specnormalmap': 'environmentsimple.default',
                 'model_diffuse': 'environmentsimple.diffuse', 'model_stenciltree': 'tree.default',
                 'model_tree': 'tree.default', 'model_transparentlightmap': 'environment.transparent',
                 'model_incandescent': 'incandescent.default', 'model_occlusion': None}
        self.assertEqual({s: s1_materials.material_for(s) for s in cases}, cases)
        self.assertEqual(_retail_shader_family('environment.decal'), 3)

    def test_an_unknown_shader_is_an_error(self):
        with self.assertRaises(ValueError):
            s1_materials.material_for('model_somethingnew')

    def test_metadata_takes_the_mapped_shader_and_keeps_the_original(self):
        group = {'Name': ['a'], 'AttribulatorMaterialName': ['model_stencildecalground'], 'diffuse': ['x_0x0000000103e3870a'],
                 'decal': ['graffiti_d_0x0000000203e3870a']}
        meta = s1_materials.material_metadata([group], 0)
        self.assertEqual((meta['shader_name'], meta['alpha_mode']), ('environment.decal', 1))
        self.assertEqual(meta['retail_parameters']['AttribulatorMaterialName'], ['model_stencildecalground'])

    def test_only_the_plain_transparentlightmap_is_cut_out(self):
        # render.big: transparentlightmap.fxml is AlphaBlendDisabled_AlphaTestEnabled (fences, fire escapes and windows
        # drawn solid, user 11-04: "you can see through and then see the lack of interior"); the stencil variant and
        # environmenttransmap blend.
        mode = lambda s: s1_materials.material_metadata([{'Name': ['a'], 'AttribulatorMaterialName': [s]}], 0)['alpha_mode']
        self.assertEqual([mode(s) for s in ('model_transparentlightmap', 'model_xgamestransparentlightmap',
                                            'model_stenciltransparentlightmap', 'model_environmenttransmap')], [1, 1, 2, 2])

    def test_finish_drops_hidden_meshes_and_tiles_every_decal(self):
        # render.big: every Skate 1 decal sampler is BilinearAniso8FilteredWrap. Clamped, the Community Center ramp
        # mural (UVs -2.4..2.5) smeared its border texels across the ramps (user 11-04: graffiti "stretched out").
        decal = lambda i, usage: {'index': i, 'shader_name': 'environment.decal', 'retail_texture_ids': {'decal': 'd'},
                                  'decal_uv': None if usage is None else {'usage_index': usage}}
        far = {'index': 4, 'name': 'Wall_0x1_LowLOD', 'shader_name': 'environmentsimple.default',  # a HighLOD twin draws it
               'texture_id': 'far_d', 'retail_texture_ids': {'lightmap': 'far_lm'}}
        m = {'models': [{'meshes': [{'index': 0, 'shader_name': None}, decal(1, 2), decal(2, 0), decal(3, None), far]}],
             'textures': {'d': {}, 'far_d': {}, 'far_lm': {}}}
        s1_materials.finish(m)
        self.assertEqual(list(m['textures']), ['d'])  # the writer writes every texture the manifest lists
        meshes = m['models'][0]['meshes']
        self.assertEqual([(x['index'], x['shader_name'], 'decal' in x['retail_texture_ids']) for x in meshes],
                         [(1, 'environment.decal_tileable', True), (2, 'environment.decal_tileable', True),
                          (3, 'environmentsimple.default', False)])

    def test_decal_uvs_come_from_the_third_texcoord_else_the_first(self):
        from mdl_parser.model import VertexAttribute
        half2 = lambda usage, offset: VertexAttribute('uv', offset, 'float16', 2,
                                                      struct.pack('>2I4B4x', offset, 0x002C235F, 0, 5, usage, 0))
        vertex = struct.pack('>6e', 0.25, 0.5, 0.75, 1.0, 0.125, 0.375)
        three = s1_materials.decal_uvs(vertex, vertex_buffer_offset=0, vertex_count=1, vertex_stride=12,
                                       attributes=[half2(0, 0), half2(1, 4), half2(2, 8)])
        two = s1_materials.decal_uvs(vertex, vertex_buffer_offset=0, vertex_count=1, vertex_stride=12,
                                     attributes=[half2(0, 0), half2(1, 4)])
        self.assertEqual((three.values.tolist(), three.usage_index), ([[0.125, 0.375]], 2))
        self.assertEqual((two.values.tolist(), two.usage_index), ([[0.25, 0.5]], 0))
        junk = struct.pack('>6e', 0.25, 0.5, 0.75, 1.0, float('inf'), 0.375)  # some world meshes' third TEXCOORD
        self.assertIsNone(s1_materials.decal_uvs(junk, vertex_buffer_offset=0, vertex_count=1, vertex_stride=12,
                                                 attributes=[half2(0, 0), half2(1, 4), half2(2, 8)]))


@unittest.skipUnless(DISC, 'set SKATE1_DISC')
class Disc(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import prepare_hawaiian_dream as prep, s1_streams
        from mdl_parser import parse_rx2 as parse_model
        cls.assets = s1_streams.load_stream(Path(DISC) / 'data/content/world/stream', 'BAM')
        cls.meshes = []  # (asset, parsed mesh, bound group)
        for a in (a for a in cls.assets if a.record.asset_type == 4):
            parsed = parse_model(a.data, strict=False)
            bound, _ = s1_materials.bind(a.data, prep._group_material_parameters(parsed.materials), len(parsed.meshes))
            cls.meshes += [(a, mesh, group) for mesh, group in zip(parsed.meshes, bound)]

    def test_every_shader_maps(self):
        shaders = Counter((g.get('AttribulatorMaterialName') or [''])[0] for _, _, g in self.meshes)
        mapped = Counter()
        for shader, n in shaders.items():
            mapped[s1_materials.material_for(shader)] += n
        print('\nSkate 1 meshes by runtime shader:', dict(mapped))
        self.assertEqual(len(shaders), 87)
        self.assertEqual(mapped[None], 56)  # occluders and untextured defaults

    def test_graffiti_is_present(self):
        import prepare_hawaiian_dream as prep
        decals = [(a, mesh, g) for a, mesh, g in self.meshes
                  if 'decal' in (name := g['AttribulatorMaterialName'][0]) and not name.endswith('decalnormalmap')]
        art = Counter(g['decal'][0].split('_0x')[0] for _, _, g in decals if 'decal' in g)
        layered = [(a, mesh) for a, mesh, g in decals if s1_materials.material_for(g['AttribulatorMaterialName'][0]) == 'environment.decal']
        with_uvs = sum(s1_materials.decal_uvs(a.data, vertex_buffer_offset=mesh.source_offsets['vertex_buffer'],
                                              vertex_count=mesh.vertex_count, vertex_stride=mesh.vertex_stride,
                                              attributes=mesh.attributes) is not None for a, mesh in layered)
        print(f'\n{len(decals)} decal meshes ({len(layered)} layered, {with_uvs} with decal UVs); graffiti art:',
              sorted(n for n in art if 'graf' in n.lower())[:12])
        self.assertGreater(len(decals), 2000)
        self.assertEqual(with_uvs, len(layered))  # every layered decal mesh carries its art's UVs
        self.assertGreater(sum(n for name, n in art.items() if 'graf' in name.lower()), 0)

    def test_decals_are_not_collision(self):
        import s1_sim
        for a in (a for a in self.assets if a.record.asset_type in (1, 4)):
            s3 = s1_sim.s3_arena(a.data)
            if s3 is not None:
                count, table = struct.unpack_from('>I', s3, 0x20)[0], struct.unpack_from('>I', s3, 0x30)[0]
                kinds = {struct.unpack_from('>I', s3, table + 24 * i + 20)[0] for i in range(count)}
                self.assertLessEqual(kinds, {0x00080006, 0x00EB0004})


if __name__ == '__main__':
    unittest.main()
