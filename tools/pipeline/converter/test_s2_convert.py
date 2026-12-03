"""convert_s2: arguments and the district/mission extraction from a Skate 2 BIG (no disc needed).
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s2_convert.py" """
import struct, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path[:0] = [str(HERE), str(REPO), str(REPO / 'tools/pipeline/skate2port')]
import convert_s2


def big(path, files):
    """A BIGF archive: magic, size, count, header size (big-endian), then (offset, size, name) and the data."""
    names = [n.encode() + b'\0' for n in files]
    header = 16 + sum(8 + len(n) for n in names)
    table, data, at = bytearray(), bytearray(), header
    for name, payload in zip(names, files.values()):
        table += struct.pack('>II', at, len(payload)) + name
        data += payload
        at += len(payload)
    path.write_bytes(b'BIGF' + struct.pack('<I', at) + struct.pack('>II', len(files), header) + bytes(table + data))


class Unit(unittest.TestCase):
    def test_arguments(self):
        a = convert_s2.parser().parse_args(['--repo', 'r', '--big', 'w.big', '--district', 'BAM', '--missions', 'm.big',
                                            '--mission', 'GVR', '--mission', 'TrainingFacilityExteriorNew_10',
                                            '--name', 'New_San_Vanelona', '--install', 'i', '--game-exe', 'g'])
        self.assertEqual((a.district, a.mission, a.lightmap_downscale), ('BAM', ['GVR', 'TrainingFacilityExteriorNew_10'], 1))

    def test_extract_takes_one_stream_folder_flat(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            big(root / 'w.big', {'data/content/world/stream/BAM/BAM_Pres.xst': b'a', 'data/content/world/stream/BAM/cPres_1.xsf': b'bb',
                                 'data/content/world/stream/BAMX/BAMX_Pres.xst': b'c', 'data/content/missions/GVR/GVR_Sim.xst': b'd'})
            n = convert_s2.extract(root / 'w.big', 'data/content/world/stream/BAM', root / 'out')
            self.assertEqual((n, sorted(p.name for p in (root / 'out').iterdir())), (2, ['BAM_Pres.xst', 'cPres_1.xsf']))
            self.assertEqual(convert_s2.extract(root / 'w.big', 'data/content/missions/GVR', root / 'gvr'), 1)
            with self.assertRaises(SystemExit):
                convert_s2.extract(root / 'w.big', 'data/content/missions/NOPE', root / 'nope')


if __name__ == '__main__':
    unittest.main()
