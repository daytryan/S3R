"""s2_materials: Skate 2 lightmap layers and the bake the runtime's Skate 2 path reads. SKATE2_DISC (the extracted Skate 2
disc folder) runs the disc tests:
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s2_materials.py" """
import json, os, struct, sys, tempfile, unittest
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

import numpy as np

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO), str(REPO / 'tools/pipeline/skate2port'), str(REPO / 'tools/vendor/utt'),
                str(REPO / 'tools/vendor/university/tools/vanilla_map_extraction/tools')]
import s2_materials
DISC = os.environ.get('SKATE2_DISC')


def material_section(materials):
    """0xEB0005: header (8 words: +4 count, +12 records); 32-byte records (kind offset, u16, u16 layer word, ...,
    GUID hi/lo at words 4/5); strings after them. materials: [[(kind, guid, word), ...], ...]."""
    records = [r for m in materials for r in m]
    first = 32
    strings, out = bytearray(), bytearray()
    for kind, guid, word in records:
        at = first + 32 * len(records) + len(strings)
        strings += kind.encode() + b'\0'
        out += struct.pack('>IHHIIIIII', at, 0, word, 0, 0, guid >> 32, guid & 0xFFFFFFFF, 0, 0)
    head = struct.pack('>8I', 0, len(records), 0, first, first + 32 * len(records), 0, 0, 0)
    return head + bytes(out + strings)


class Unit(unittest.TestCase):
    def test_each_material_reads_the_layer_its_lightmap_record_selects(self):
        data = material_section([[('Name', 0, 0), ('diffuse', 0x11, 0), ('lightmap', 0x22, 0x0106)],
                                 [('Name', 0, 0), ('diffuse', 0x33, 0)],
                                 [('Name', 0, 0), ('lightmap', 0x22, 0x0003), ('chromaticity', 0x44, 0)]])
        parsed = SimpleNamespace(entries=[SimpleNamespace(type_id=s2_materials.MATERIAL, f0=0)])
        self.assertEqual(s2_materials.lightmap_layers(data, parsed), [2, None, 3])

    def test_finish_bakes_layer_and_chromaticity_into_one_page(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            page = np.zeros((2, 2, 4), np.uint8); page[..., 0] = 200; page[..., 1] = 100; page[..., 3] = 255
            chroma = np.full((1, 1, 4), 255, np.uint8); chroma[..., :3] = (85, 170, 255)
            for name, px in (('page.rgba', page), ('chroma.rgba', chroma)):
                (root / name).write_bytes(px.tobytes())
            textures = {'P': {'rgba': 'page.rgba', 'width': 2, 'height': 2}, 'C': {'rgba': 'chroma.rgba', 'width': 1, 'height': 1},
                        'D': {'rgba': 'page.rgba', 'width': 2, 'height': 2}}
            mesh = lambda layer, chroma: {'texture_id': 'D', 'retail_texture_ids': {'lightmap': 'P', **({'chromaticity': chroma} if chroma else {})},
                                          'retail_parameters': {'lightmap': ['layerpage_x'], 'lightmap_layer': [str(layer)]}}
            m = {'models': [{'meshes': [mesh(0, 'C'), mesh(0, 'C'), mesh(1, 'C'), mesh(0, None)]}], 'textures': textures}
            counts = s2_materials.finish(m, root)
            meshes = m['models'][0]['meshes']
            pages = [x['retail_texture_ids']['lightmap'] for x in meshes]
            self.assertEqual((pages[0] == pages[1], len(set(pages)), counts['baked meshes'], counts['no chromaticity']), (True, 3, 4, 1))
            self.assertFalse(any('chromaticity' in x['retail_texture_ids'] or 'lightmap_layer' in x['retail_parameters'] for x in meshes))
            self.assertEqual(sorted(m['textures']), sorted({'D', *pages}))  # the layer and chromaticity pages are gone
            got = lambda name: np.frombuffer((root / m['textures'][name]['rgba']).read_bytes(), np.uint8).reshape(2, 2, 4)[0, 0, :3]
            # page^2 = 3 L^2 C: L = the layer's channel, C the chromaticity texel; without chromaticity, page = L.
            for name, l, c in ((pages[0], 200, (85, 170, 255)), (pages[2], 100, (85, 170, 255)), (pages[3], 200, None)):
                want = [l] * 3 if c is None else [round(l / 255 * np.sqrt(3 * v / 255) * 255) for v in c]
                want = [min(w, 255) for w in want]
                self.assertEqual(got(name).tolist(), want, name)


@unittest.skipUnless(DISC, 'set SKATE2_DISC')
class Disc(unittest.TestCase):
    def test_city_materials_bind_their_layer_and_chromaticity(self):
        from s2big import Big
        import skate3_streams
        big = Big(Path(DISC) / 'data/content/worldbam.big')
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            cells = sorted((e for e in big.entries if Path(e.path).name.startswith('cPres_-')), key=lambda e: e.path)[:40]  # models live in cells
            for e in [*cells, *(e for e in big.entries if Path(e.path).name == 'BAM_Pres.xst')]:
                (root / Path(e.path).name).write_bytes(big.read(e))
            records = skate3_streams.read_atoc(root / 'BAM_Pres.xst')
            index = {r.asset_id: r for r in records}
            assets = [a for e in cells for a in skate3_streams.read_sfil(root / Path(e.path).name, records,
                                                                          require_all_records=False, record_index=index)]
        layers, chroma = Counter(), Counter()
        for a in (a for a in assets if a.record.asset_type == 4):
            parsed = s2_materials.table(a.data)
            groups = s2_materials.texture_groups(a.data, parsed, ('lightmap', 'chromaticity'))
            for group, layer in zip(groups, s2_materials.lightmap_layers(a.data, parsed)):
                if 'lightmap' in group:
                    layers[layer] += 1
                    chroma['chromaticity' in group] += 1
        print('\nSkate 2 global models: lightmap layers', dict(layers), 'with chromaticity', dict(chroma))
        self.assertGreater(sum(layers.values()), 100)
        self.assertNotIn(None, layers)  # every material with a lightmap names its layer


if __name__ == '__main__':
    unittest.main()
