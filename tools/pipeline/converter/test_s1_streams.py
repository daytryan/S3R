"""s1_streams: Skate 1's world stream (ATOC/SFIL version 2). SKATE1_DISC (the extracted Skate 1 disc folder) runs the
disc tests: py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_streams.py" """
import os, struct, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1]/'vendor/university/tools/vanilla_map_extraction/tools')]
import s1_streams
from skate3_streams import StreamFormatError

DISC = os.environ.get('SKATE1_DISC')
STREAM = Path(DISC or 'unset')/'data/content/world/stream'


def atoc_v2(records):
    """A version 2 table: header b'ATOC', 2, 0, guid, count at +16; 64-byte records (id, processor, total, header,
    alignment at 0-20, gpu size and type at 32-36)."""
    raw = bytearray(struct.pack('>4sIIIII', b'ATOC', 2, 0, 0x93A72ADA, len(records), 0))
    for asset_id, total, kind in records:
        record = bytearray(64)
        struct.pack_into('>QIIII', record, 0, asset_id, 0xAB329A6A, total, 0x370, 1)
        struct.pack_into('>II', record, 32, 0, kind)
        raw += record
    return bytes(raw)


def cell_stream(folder, copies, cells, levels):
    """BAM-style files in folder: BAM.xsf (SFIL v2, copies from 0x80, each a 0x20-byte header (id, stored, header,
    stride) + 16 bytes), BAM.xsm (CMAP: count at +16, 40-byte records from 0x20: id, parent, span offset, span size,
    n, flag) and BAM.xss (CSPA: count at +16, 80-byte records from 24: id, detail level at +8, two boxes).
    copies: (collection id, asset id) in file order; cells: collection ids in CMAP order; levels: {CSPA id: level}."""
    sfil, spans = bytearray(struct.pack('>4sIII4I', b'SFIL', 2, 0, 0x93A72ADA, 0x80, len(cells), 1, 0)).ljust(0x80, b'\0'), {}
    for cell, asset_id in copies:
        start, end = spans.get(cell, (len(sfil), len(sfil)))
        assert end == len(sfil), 'copies of one collection are contiguous'
        sfil += struct.pack('>QIII', asset_id, 16, 0x20, 0x40).ljust(0x40, b'\0')
        spans[cell] = (start, len(sfil))
    cmap = bytearray(struct.pack('>4sIII4I', b'CMAP', 2, 0, 0x93A72ADA, len(cells), 1, 0xDEADC0DE, 0))
    for cell in cells:
        start, end = spans.get(cell, (0, 0))
        cmap += struct.pack('>QQIIIiII', cell, cells[0], start, end - start, 1, -1, 0, 0)
    cspa = bytearray(struct.pack('>4sIIIII', b'CSPA', 2, 0, 0x93A72ADA, len(levels), 0))
    for cell, level in levels.items():
        cspa += struct.pack('>QB7s64x', cell, level, b'2b\\cach')
    for suffix, data in (('xsf', sfil), ('xsm', cmap), ('xss', cspa)):
        (folder/f'BAM.{suffix}').write_bytes(bytes(data))


class LowDetailTests(unittest.TestCase):
    def test_assets_only_low_detail_cells_hold(self):
        with tempfile.TemporaryDirectory() as tmp:
            # root 1 (always loaded, no CSPA row), high cell 2 (level 0), low cell 3 (level 1)
            cell_stream(Path(tmp), [(1, 0xC), (1, 0xD), (2, 0xA), (3, 0xA), (3, 0xB), (3, 0xD)], [1, 2, 3], {2: 0, 3: 1})
            self.assertEqual(s1_streams.low_detail_assets(Path(tmp), 'BAM'), {0xB})

    def test_a_cell_table_that_does_not_fit_its_count_is_an_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            cell_stream(Path(tmp), [(2, 0xA), (3, 0xB)], [1, 2, 3], {2: 0, 3: 1})
            (Path(tmp)/'BAM.xss').write_bytes((Path(tmp)/'BAM.xss').read_bytes()[:-1])
            with self.assertRaises(StreamFormatError):
                s1_streams.low_detail_assets(Path(tmp), 'BAM')


class TableTests(unittest.TestCase):
    def write(self, data):
        f = tempfile.NamedTemporaryFile(suffix='.xst', delete=False)
        f.write(data)
        f.close()
        self.addCleanup(os.unlink, f.name)
        return Path(f.name)

    def test_reads_a_version_2_table(self):
        records = s1_streams.read_atoc_v2(self.write(atoc_v2([(0x7F185E91EE3BDA84, 0xC370, 0x1000), (5, 64, 4)])))
        self.assertEqual([(r.asset_id, r.asset_type, r.total_size) for r in records],
                         [(0x7F185E91EE3BDA84, 0x1000, 0xC370), (5, 4, 64)])

    def test_rejects_a_size_mismatch(self):
        with self.assertRaises(StreamFormatError):
            s1_streams.read_atoc_v2(self.write(atoc_v2([(1, 64, 4)])[:-1]))


@unittest.skipUnless(DISC, 'set SKATE1_DISC to the extracted Skate 1 disc folder')
class DiscTests(unittest.TestCase):
    def test_disc_bam_inventory(self):
        records = s1_streams.read_atoc_v2(STREAM/'BAM.xst')
        self.assertEqual(len(records), 7331)
        kinds = {}
        for r in records:
            kinds[r.asset_type] = kinds.get(r.asset_type, 0) + 1
        self.assertEqual(kinds, {0x1000: 4798, 0x4: 1377, 0x1: 1156})
        self.assertEqual(len(s1_streams.read_atoc_v2(STREAM/'DIST_ProxyHulls.xst')), 394)

    def test_disc_every_record_is_in_the_stream(self):
        assets = s1_streams.load_stream(STREAM, 'BAM')
        self.assertEqual(len(assets), 7331)
        wrong = [a for a in assets if len(a.data) != a.record.total_size]
        self.assertFalse(wrong, f'{len(wrong)} sizes differ, first 0x{wrong[0].record.asset_id:016X}' if wrong else '')

    def test_disc_low_detail_assets(self):
        """Dyrdek's low ground (MARBLE_GroundGrey01_low) drew over its full-detail floor (MARBLE_GroundGrey02)."""
        low = s1_streams.low_detail_assets(STREAM, 'BAM')
        kinds = {}
        for r in s1_streams.read_atoc_v2(STREAM/'BAM.xst'):
            if r.asset_id in low:
                kinds[r.asset_type] = kinds.get(r.asset_type, 0) + 1
        self.assertEqual(kinds, {0x1000: 869, 0x4: 639, 0x1: 89})
        self.assertLessEqual({0xF68563C38D795E1F, 0xCB4F9CAD8437BD60}, low)
        self.assertNotIn(0x5050183A13F83A4E, low)


if __name__ == '__main__':
    unittest.main()
