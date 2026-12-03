"""s1_materials: Skate 1 textures keyed by the id they export, meshes bound to materials through the render model.
SKATE1_DISC (the extracted Skate 1 disc folder) runs the disc tests:
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_materials.py" """
import os, struct, sys, unittest
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO / 'tools/vendor/utt'), str(REPO / 'tools/vendor/university/tools/vanilla_map_extraction/tools')]
import s1_materials
DISC = os.environ.get('SKATE1_DISC')


def arena(sections, slots=None):
    """A minimal big-endian RW4 arena: TOC count @0x20, table @0x30, 24-byte records (offset, 0, size, 0, 0, type);
    the section manifest @0x34 lists one subreferences section, whose records (TOC record, offset) point subreference N
    at material slots[N] of the RENDERMATERIAL section (default: N itself)."""
    body, records = bytearray(), []
    for kind, payload in sections:
        records.append((0x40 + len(body), kind, len(payload)))
        body += payload
    table = 0x40 + len(body)
    material = [i for i, (_, kind, _) in enumerate(records) if kind == 0xEB0005]
    if slots is None:
        slots = range(struct.unpack_from('>I', body, records[material[0]][0] - 0x40)[0]) if material else []
    manifest = table + 24 * len(records)
    entries = manifest + 16 + 28
    tail = struct.pack('>4I', 0x10004, 1, 12, 16) + struct.pack('>7I', 0x10007, len(slots), 0, 0, 0, entries, len(slots))
    tail += b''.join(struct.pack('>2I', material[0], 0x14 + 12 * s) for s in slots)
    head = bytearray(0x40)
    struct.pack_into('>I', head, 0x20, len(records))
    struct.pack_into('>I', head, 0x30, table)
    struct.pack_into('>I', head, 0x34, manifest)
    return bytes(head + body + b''.join(struct.pack('>6I', o, 0, s, 0, 0, k) for o, k, s in records) + tail)


def render_model(meshes):
    """0xEB0001: bounds, then +0x24 the mesh list offset and +0x30 the u16 mesh count; (record, 0x00800000 | material)."""
    head = bytearray(0x80)
    struct.pack_into('>I', head, 0x24, 0x80)
    struct.pack_into('>HH', head, 0x30, len(meshes), len(meshes))
    return bytes(head) + b''.join(struct.pack('>2I', r, 0x00800000 | m) for r, m in meshes)


def material_table(materials):
    """0xEB0005: (count, params, 0x14, ...) then per material (param count, 0, offset); 24-byte records
    (kind offset, value offset, id hi, id lo, 0, flags); strings after them."""
    params = sum(len(m) for m in materials)
    first = 0x14 + 12 * len(materials)
    strings, records, table = bytearray(), bytearray(), bytearray()
    for m in materials:
        table += struct.pack('>3I', len(m), 0, first + len(records))
        for kind, value, guid, *flags in m:  # flags: the record's last word (a lightmap's channel), 1 if left out
            at = first + 24 * params + len(strings)
            strings += kind.encode() + b'\0' + value.encode() + b'\0'
            records += struct.pack('>6I', at, at + len(kind) + 1, guid >> 32, guid & 0xFFFFFFFF, 0, *(flags or [1]))
    return struct.pack('>5I', len(materials), params, 0x14, first, first + 24 * params) + bytes(table + records + strings)


TWO = [[('Name', 'a', 0x1111), ('diffuse', 'grass_d_0x0000369603e3870a', 0x369603e3870a)],
       [('Name', 'b', 0x2222), ('lightmap', 'layerpage_[0x1][0x2]_HighLOD_0007', 0x3542e008e99d2109)]]


class Unit(unittest.TestCase):
    def test_meshes_take_their_render_model_material(self):
        data = arena([(0xEB0001, render_model([(3, 1), (5, 0), (7, 1)])), (0xEB0005, material_table(TWO))])
        groups = [{'Name': ['a']}, {'Name': ['b']}]
        bound, bindings = s1_materials.bind(data, groups, 3)
        self.assertEqual([g['Name'] for g in bound], [['b'], ['a'], ['b']])
        self.assertEqual([b['material_handle'] for b in bindings], [0x00800001, 0x00800000, 0x00800001])

    def test_a_mesh_material_reference_goes_through_the_subreference_table(self):
        # Skate 1's render models name a material by subreference N; the arena's subreference N points at an entry of
        # the material table, in an order of its own (the ice cream van's mesh, subreference 4, is material 1).
        data = arena([(0xEB0001, render_model([(3, 0), (5, 1)])), (0xEB0005, material_table(TWO))], slots=[1, 0])
        bound, bindings = s1_materials.bind(data, [{'Name': ['a']}, {'Name': ['b']}], 2)
        self.assertEqual([g['Name'] for g in bound], [['b'], ['a']])
        self.assertEqual([b['group_index'] for b in bindings], [1, 0])

    def test_a_subreference_outside_the_material_table_is_an_error(self):
        data = arena([(0xEB0001, render_model([(3, 1)])), (0xEB0005, material_table(TWO))], slots=[0])
        with self.assertRaises(ValueError):
            s1_materials.bind(data, [{'Name': ['a']}, {'Name': ['b']}], 1)

    def test_textures_bind_by_the_id_each_parameter_carries(self):
        data = arena([(0xEB0001, render_model([(3, 0), (5, 1)])), (0xEB0005, material_table(TWO))])
        groups = [{'Name': ['a'], 'AttribulatorMaterialName': ['model_diffuse'], 'diffuse': ['grass_d_0x0000369603e3870a']},
                  {'Name': ['b'], 'AttribulatorMaterialName': ['model_lightmap'],
                   'lightmap': ['layerpage_[0x1][0x2]_HighLOD_0007']}]
        bound, _ = s1_materials.bind(data, groups, 2)
        first, second = (s1_materials.material_metadata(bound, i) for i in (0, 1))
        self.assertEqual((first['texture_id'], first['retail_texture_ids']), ('0x0000369603e3870a', {'diffuse': '0x0000369603e3870a'}))
        self.assertEqual(second['retail_texture_ids'], {'lightmap': '0x3542e008e99d2109'})

    def test_each_material_names_its_lightmap_channel(self):
        # Skate 1 packs up to three greyscale lightmaps in one page's R, G and B; the lightmap record's last word picks
        # the material's (monoLightmap_Dot). The runtime selects it and applies Skate 1's colour ramp.
        three = [[('Name', 'a', 0x1111), ('diffuse', 'grass_d_0x0000369603e3870a', 0x369603e3870a)],
                 [('Name', 'b', 0x2222), ('lightmap', 'layerpage_[0x1][0x2]_HighLOD_0007', 0x3542e008e99d2109, 2)],
                 [('Name', 'c', 0x3333), ('lightmap', 'layerpage_[0x1][0x2]_HighLOD_0007', 0x3542e008e99d2109, 0)]]
        data = arena([(0xEB0001, render_model([(3, 0), (5, 1), (7, 2)])), (0xEB0005, material_table(three))])
        groups = [{'Name': [n], 'AttribulatorMaterialName': [s]} for n, s in
                  (('a', 'model_diffuse'), ('b', 'model_lightmap'), ('c', 'model_lightmap'))]
        bound, _ = s1_materials.bind(data, groups, 3)
        channels = [s1_materials.material_metadata(bound, i)['retail_parameters'].get('lightmap_channel') for i in range(3)]
        self.assertEqual(channels, [None, ['2'], ['0']])

    def test_only_overlay_decals_carry_a_depth_offset(self):
        # Skate 1's decal.vsh and decalincandescent.vsh pull the overlay toward the camera (Out.Pos.z -= 0.0001 *
        # Out.Pos.z): a sign or poster mesh lying on its wall. The layered decals draw inside their base mesh.
        groups = [{'Name': [n], 'AttribulatorMaterialName': [s]} for n, s in
                  (('a', 'model_decalmap'), ('b', 'model_decalincandescentmap'), ('c', 'model_transparentlightmap'),
                   ('d', 'model_decalground'), ('e', 'model_lightmap'))]
        zbias = [s1_materials.material_metadata(groups, i)['retail_parameters'].get('zbias') for i in range(5)]
        self.assertEqual(zbias, [['1'], ['1'], None, None, None])

    def test_a_mesh_count_mismatch_is_an_error(self):
        data = arena([(0xEB0001, render_model([(3, 0)])), (0xEB0005, material_table(TWO))])
        with self.assertRaises(ValueError):
            s1_materials.bind(data, [{'Name': ['a']}, {'Name': ['b']}], 2)

    def test_an_unnamed_texture_takes_its_exported_id(self):
        guids = struct.pack('>2I', 1, 8) + struct.pack('>6I', 0, 0, 0x369, 0x03e3870a, 0xac462e4a, 0)
        data = b'\x89RW4xb2\0' + arena([(0xEB000B, guids)])[8:]
        self.assertEqual(s1_materials.texture_id(data, 0x7f185e91ee3bda84), '0x0000036903e3870a')


@unittest.skipUnless(DISC, 'set SKATE1_DISC')
class Disc(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        import s1_streams
        cls.assets = s1_streams.load_stream(Path(DISC) / 'data/content/world/stream', 'BAM')

    def test_the_ice_cream_van_wears_its_own_material(self):
        # Model 0xE0777D0343FA8CDD: its 1,872-triangle mesh, 2.4 x 2.9 x 5.7 m, is the ice cream van; the render model
        # names its material as subreference 4, which points at material 1 (IceCreamVan), not at material 4 (bark).
        import numpy as np, prepare_hawaiian_dream as prep
        from mdl_parser import parse_rx2 as parse_model
        data = next(a.data for a in self.assets if a.record.asset_id == 0xE0777D0343FA8CDD)
        parsed = parse_model(data, strict=False)
        bound, _ = s1_materials.bind(data, prep._group_material_parameters(parsed.materials), len(parsed.meshes))
        van, = (i for i, m in enumerate(parsed.meshes) if len(m.faces) == 1872)
        extent = np.ptp(np.asarray(parsed.meshes[van].vertices), axis=0)
        self.assertEqual(sorted(round(float(x), 1) for x in extent), [2.4, 2.9, 5.7])
        self.assertTrue(bound[van]['Name'][0].startswith('IceCreamVan_'), bound[van]['Name'][0])

    def test_every_model_binds_and_its_textures_resolve(self):
        import prepare_hawaiian_dream as prep
        from mdl_parser import parse_rx2 as parse_model
        assets = self.assets
        textures = {s1_materials.texture_id(a.data, a.record.asset_id) for a in assets if a.record.asset_type == 0x1000}
        refs, missing = Counter(), Counter()
        for a in (a for a in assets if a.record.asset_type == 4):
            parsed = parse_model(a.data, strict=False)
            bound, _ = s1_materials.bind(a.data, prep._group_material_parameters(parsed.materials), len(parsed.meshes))
            for index in range(len(bound)):
                for role, tid in s1_materials.material_metadata(bound, index)['retail_texture_ids'].items():
                    refs[role] += 1
                    if tid not in textures:
                        missing[role, tid] += 1
        self.assertGreater(refs['lightmap'], 32000)
        self.assertGreater(refs['diffuse'], 32000)
        # Four textures the materials name are not in BAM (nor ProxyHulls); prune_missing drops their references.
        self.assertEqual(missing, Counter({('specular', '0x0000342f03e3870a'): 78, ('specular', '0x000025ab03e3870a'): 8,
                                           ('diffuse', '0x0000281803e3870a'): 2, ('diffuse', '0x00002c7d03e3870a'): 2}))

    def test_the_shader_lightmap_ramp_is_the_discs(self):
        # retail_world.wgsl s1_lut: Skate 1's exe (0x8274a588) fills its 32-texel lightmapLUTTexture from two knee
        # texels and four colours (x 255, truncated) of one vault row; colours run linear between knees.
        import tempfile
        sys.path.insert(0, str(REPO))
        from tools.asset_pipeline.vlt import convert
        from tools.asset_pipeline.environment import Collections
        with tempfile.TemporaryDirectory(prefix='skate1-db-') as work:
            for ext in ('bin', 'vlt'):
                (Path(work) / f'skater.{ext}').write_bytes((Path(DISC) / f'data/db/skater.{ext}').read_bytes())
            names = (REPO / 'tools/asset_pipeline/names.txt').read_text(encoding='utf-8').splitlines()
            row, _ = Collections(convert(Path(work) / 'skater', Path(work) / 'skater', names)).resolve(
                0x1FFDC8E3ACA07C1F, 0x2256FA0A67857D00)
        knees = [int(row[k]['data'], 16) for k in (0xFA4E22E73F1DC1A6, 0x5A6FE6E59EBC58B7)]
        colours = [[int(255 * c) for c in struct.unpack('>4f', bytes.fromhex(row[k]['data']))[:3]]
                   for k in (0x4C28A00FE91DA9C9, 0xAFF6B00F436C0C89, 0xD3FB2DBDBDBDB5AC, 0xE20139F8B5F9A251)]
        source = (REPO / 'crates/skate-game/src/retail_world.wgsl').read_text(encoding='utf-8')
        lut = source[source.index('fn s1_lut('):source.index('fn s1_lightmap4(')]
        self.assertEqual((knees, colours[0]), ([6, 24], [0, 0, 0]))
        for colour in colours[1:]:
            self.assertIn('vec3<f32>(%.1f,%.1f,%.1f)/255.0' % tuple(colour), lut)
        self.assertIn('x < 6.0', lut)
        self.assertIn('(x-6.0)/18.0', lut)
        self.assertIn('(x-24.0)/7.0', lut)  # the last segment runs to texel 31


if __name__ == '__main__':
    unittest.main()
