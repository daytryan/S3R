"""convert_s1 (the Skate 1 map from the disc) and map_common (what it shares with convert_ps3):
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_convert.py" """
import ast, sys, tempfile, unittest
from pathlib import Path
import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import map_common, convert_s1


class ConvertS1Tests(unittest.TestCase):
    def test_convert_s1_arguments(self):
        args = ['--repo', 'R', '--disc', 'D', '--name', 'Skate_1_San_Vanelona', '--install', 'I', '--game-exe', 'E',
                '--work', 'W', '--lightmap-downscale', '2']
        a = convert_s1.parser().parse_args(args + ['--check'])
        self.assertEqual((a.disc, a.name, a.lightmap_downscale, a.check), (Path('D'), 'Skate_1_San_Vanelona', 2, True))
        with self.assertRaises(SystemExit):
            convert_s1.parser().parse_args(args + ['--pres', 'P'])

    def test_downscale_lightmaps_halves_pages(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root/'a.rgba').write_bytes(np.arange(4 * 4 * 4, dtype=np.uint8).tobytes())
            (root/'b.rgba').write_bytes(bytes(8 * 4 * 4))
            m = {'models': [{'meshes': [{'retail_texture_ids': {'lightmap': 'a'}}, {'retail_texture_ids': {'lightmap': 'b'}}]}],
                 'textures': {'a': {'width': 4, 'height': 4, 'rgba': 'a.rgba'}, 'b': {'width': 8, 'height': 4, 'rgba': 'b.rgba'}}}
            map_common.downscale_lightmaps(m, root, 2)
            self.assertEqual([(t['width'], t['height']) for t in m['textures'].values()], [(2, 2), (4, 2)])
            self.assertEqual(len((root/'a.rgba').read_bytes()), 2 * 2 * 4)

    def test_both_converters_share_map_common(self):
        for script in ('convert_ps3.py', 'convert_s1.py', 'convert_s2.py'):
            defined = {n.name for n in ast.parse((HERE/script).read_text(encoding='utf-8')).body
                       if isinstance(n, (ast.FunctionDef, ast.ClassDef))}
            self.assertFalse(defined & {'prune_missing', 'downscale_lightmaps', 'check', 'CentreSpawn', 'decode_vertices'},
                             script)


if __name__ == '__main__':
    unittest.main()
