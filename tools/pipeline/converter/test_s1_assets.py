"""Skate 1's world textures and models read with Skate 3's Xbox parsers unchanged (11-03: no Skate 1 patch needed).
SKATE1_DISC (the extracted Skate 1 disc folder) runs them:
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_assets.py" """
import os, re, sys, unittest
from pathlib import Path
import numpy as np

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1]/'vendor/utt'),
                str(HERE.parents[1]/'vendor/university/tools/vanilla_map_extraction/tools')]
import s1_streams, rx2_parser, mdl_parser
from skate3_streams import ASSET_TYPE_MODEL, ASSET_TYPE_TEXTURE

DISC = os.environ.get('SKATE1_DISC')
STREAM = Path(DISC or 'unset')/'data/content/world/stream'


@unittest.skipUnless(DISC, 'set SKATE1_DISC to the extracted Skate 1 disc folder')
class AssetTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.assets = s1_streams.load_stream(STREAM, 'BAM')

    def of(self, kind):
        return [a for a in self.assets if a.record.asset_type == kind]

    def test_every_texture_decodes(self):
        bad = [a.record.asset_id for a in self.of(ASSET_TYPE_TEXTURE)
               if not all(t.width > 0 and t.height > 0 for t in rx2_parser.parse_rx2(a.data).textures or [None])]
        self.assertEqual(len(self.of(ASSET_TYPE_TEXTURE)), 4798)
        self.assertFalse(bad, f'{len(bad)} textures decode to nothing, first 0x{bad[0]:016X}' if bad else '')

    def test_every_model_parses(self):
        loc = (STREAM/'BAM.loc').read_text(encoding='utf-8')
        points = np.array([[float(v) for v in m.split(',')[12:15]] for m in re.findall(r'<Transform>([^<]*)</Transform>', loc)])
        lo, hi = points.min(0) - 500, points.max(0) + 500
        bad = []
        for a in self.of(ASSET_TYPE_MODEL):
            model = mdl_parser.parse_rx2(a.data)
            low, high = model.bounds
            if not model.meshes or model.vertex_count == 0 or (low < lo).any() or (high > hi).any() or model.warnings:
                bad.append(a.record.asset_id)
        self.assertEqual(len(self.of(ASSET_TYPE_MODEL)), 1377)
        self.assertFalse(bad, f'{len(bad)} models empty, warned or outside the world, first 0x{bad[0]:016X}' if bad else '')


if __name__ == '__main__':
    unittest.main()
