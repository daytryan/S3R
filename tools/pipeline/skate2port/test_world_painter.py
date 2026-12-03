"""world_painter: Skate 2's painted layers (colour cube, fog, sky, exposure, bloom, district) on a 2 m grid (design 11-05 #1)."""
import os, re, struct, sys, tempfile, unittest
from pathlib import Path
import numpy as np

REPO = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(REPO), str(REPO/'tools/vendor/university/tools/vanilla_map_extraction/tools')]
from tools.pipeline.skate2port import world_painter as wp

DISC = os.environ.get('SKATE2_DISC')
DISC1 = os.environ.get('SKATE1_DISC')


def arena(layer_word, centre, half, nodes, regions):
    """One RW4 arena with a layer record, its quadtree (nodes: (children, dict index)) and dictionary (region words)."""
    tree = struct.pack('>2f8x2f8xII', *centre, *half, len(nodes), 40) + b''.join(struct.pack('>4hH', *c, i) for c, i in nodes)
    slots = 12 + 4
    dic = struct.pack('>I8xI', len(regions), slots) + b''.join(struct.pack('>II', slots + 8*len(regions) + 4*k, 0) for k in range(len(regions)))
    dic += b''.join(struct.pack('>I', r) for r in regions)
    rec = struct.pack('>IIII', 2, 3, layer_word, 0x03E387C2)
    objs = [(rec, 0xEB000F), (tree, 0xEB0010), (dic, 0xEB0011)]
    head = bytearray(b'\x89RW4xb2'.ljust(0x40, b'\0'))
    struct.pack_into('>I', head, 0x20, 4)
    struct.pack_into('>I', head, 0x30, 0x40)
    body, table, off = b'', b'', 0x40 + 24*4
    table += struct.pack('>IIIIII', 0, 0, 0, 0, 0, 0)  # object 0: none
    for data, kind in objs:
        table += struct.pack('>IIIIII', off + len(body), 0, len(data), 0, 0, kind)
        body += data
    return bytes(head) + table + body


class Synthetic(unittest.TestCase):
    def test_a_quadtree_leafs_carry_their_dictionary_region(self):
        # Root (0) splits into four 64 m quadrants: -x-z leaf -> dict 0, +x+z leaf -> dict 1, the other two empty.
        nodes = [((1, -1, -1, 2), 0), ((-1, -1, -1, -1), 0), ((-1, -1, -1, -1), 1)]
        layers = wp.decode([arena(0x1c, (64., 64.), (64., 64.), nodes, [0x197, 0x180])])
        tile, leaves = layers[wp.BLOOM][0]
        self.assertEqual(tile, (0., 0., 128., 128.))
        self.assertEqual(leaves, [(0., 0., 64., 64., 0x197), (64., 64., 128., 128., 0x180)])
        self.assertEqual(wp.decode([arena(0x3, (0., 0.), (64., 64.), nodes, [1, 2])]), {}, 'high word 3 is no layer')

    def test_raster_paints_leaves_cell_by_cell_and_leaves_gaps_zero(self):
        layers = {wp.CUBE: [((0., 0., 8., 4.), [(0., 0., 4., 2., 0x8a), (4., 2., 8., 4., 0x187)])],
                  wp.FOG: [((0., 0., 8., 4.), [(2., 0., 4., 2., 0x18b)])]}
        x0, z0, g = wp.raster(layers, (wp.CUBE, wp.FOG))
        self.assertEqual((x0, z0, g[wp.CUBE].shape), (0., 0., (2, 4)))
        self.assertEqual(g[wp.CUBE].tolist(), [[0x8a, 0x8a, 0, 0], [0, 0, 0x187, 0x187]])
        self.assertEqual(g[wp.FOG].tolist(), [[0, 0x18b, 0, 0], [0, 0, 0, 0]])

    def test_combos_put_the_all_miss_tuple_first(self):
        a, b = np.array([[5, 5], [0, 7]]), np.array([[1, 1], [0, 0]])
        tuples, index = wp.combos([a, b])
        self.assertEqual(tuples[0].tolist(), [0, 0])
        self.assertEqual(index.dtype, np.uint8)
        self.assertEqual([tuples[i].tolist() for i in index.ravel()], [[5, 1], [5, 1], [0, 0], [7, 0]])
        tuples, index = wp.combos([np.array([[3]])])
        self.assertEqual((tuples.tolist(), index.tolist()), ([[0], [3]], [[1]]), 'zone 0 exists even when every cell is painted')

    def test_fill_gives_each_gap_its_nearest_painted_word(self):
        g = np.array([[0, 0, 0, 0, 0], [0, 7, 0, 0, 9], [0, 0, 0, 0, 0]], np.uint16)
        self.assertEqual(wp.fill(g).tolist(), [[7, 7, 7, 9, 9], [7, 7, 7, 9, 9], [7, 7, 7, 9, 9]])
        self.assertEqual(wp.fill(np.zeros((2, 2), np.uint16)).tolist(), [[0, 0], [0, 0]], 'nothing painted: left alone')


@unittest.skipUnless(DISC, 'set SKATE2_DISC to the extracted Skate 2 disc folder')
class NewSanVanelona(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from tools.pipeline.skate2port.s2big import Big
        world = Big(Path(DISC)/'data/content/worldbam.big')
        cls.tmp = tempfile.TemporaryDirectory()
        loc = ''
        for e in world.entries:
            p = e.path.lower()
            if p.startswith('data/content/world/stream/bam/') and 'sim' in Path(p).name:
                (Path(cls.tmp.name)/Path(e.path).name).write_bytes(world.read(e))
            if p.endswith('bam_sim.loc'):
                loc = world.read(e).decode('latin-1')
        cls.layers = wp.load(cls.tmp.name)
        wanted = (wp.DISTRICT, wp.CUBE, wp.FOG, wp.SKY, wp.EXPOSURE, wp.BLOOM)
        cls.x0, cls.z0, cls.grids = wp.raster(cls.layers, wanted)
        cls.loc = loc

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def at(self, L, x, z):
        i, j, g = int((z - self.z0)//2), int((x - self.x0)//2), self.grids[L]
        return wp.REGIONS.get(int(g[i, j])) if 0 <= i < g.shape[0] and 0 <= j < g.shape[1] else None

    def test_tiles_are_128_m_and_the_combinations_fit_a_byte(self):
        sizes = {round(t[2] - t[0], 2) for L in self.grids for t, _ in self.layers[L]}
        self.assertEqual(sizes, {128.})
        self.assertEqual((self.x0, self.z0), (-3072., -2560.))
        tuples, _ = wp.combos([self.grids[L] for L in sorted(self.grids)])
        self.assertLess(len(tuples), 256)

    def test_spots_match_the_live_captures(self):
        # (cube, exposure, bloom) the running game used there (old_grading.py's former S2_SPOTS, marked live).
        for name, (x, z), want in (('Danny', (1136.7, -1158.8), ('cc_danny', 'exp_default', 'bloom_danny')),
                                   ('Library', (60., 760.), ('cc_bkup4', 'exp_lessbright', 'bloom_financial')),
                                   ('Matrix', (430., 700.), ('cc_bkup4', 'exp_matrix', 'bloom_exp5'))):
            self.assertEqual(tuple(self.at(L, x, z) for L in (wp.CUBE, wp.EXPOSURE, wp.BLOOM)), want, name)
        self.assertEqual(self.at(wp.CUBE, 1665., -545.), 'cc_slappy')

    def test_district_locators_sit_in_their_own_painted_district(self):
        from tools.pipeline.skate2port.s2big import Big
        want = {'DIST_Downtow': 'district_financial', 'DIST_Old_Tow': 'district_oldtown', 'DIST_Project': 'district_projects',
                'DIST_UrbanRe': 'district_urbanres', 'DIST_SanVanM': 'district_mountain', 'DIST_SoHo': 'dist_soho',
                'DIST_Waterfr': 'district_waterfront', 'DIST_BigEven': 'district_xgames'}
        placed = {}
        for m in re.finditer(r'<Location>(.*?)</Location>', self.loc, re.S):
            n, t = re.search(r'<Name>(.*?)</Name>', m.group(1)), re.search(r'<Transform>(.*?)</Transform>', m.group(1))
            if n and t:
                v = [float(q) for q in t.group(1).split(',')]
                placed[n.group(1)] = (v[12], v[14])
        glob = Big(Path(DISC)/'data/big/globallocators.big')
        hit = painted = 0
        for e in glob.entries:
            d = Path(e.path).name.split('_[')[0]
            if d not in want:
                continue
            for n in {m.group().decode() for m in re.finditer(rb'[A-Za-z0-9_:]{6,}', glob.read(e))} & placed.keys():
                got = self.at(wp.DISTRICT, *placed[n])
                painted += got is not None
                hit += got == want[d]
        self.assertGreaterEqual(hit/painted, 0.9, (hit, painted))


@unittest.skipUnless(DISC1, 'set SKATE1_DISC to the extracted Skate 1 disc folder')
class SkateOneSanVanelona(unittest.TestCase):
    """Skate 1's cube (GUID 0x13) and district (0xd) layers from BAM.xsf, checked against BAM.loc's locators."""
    @classmethod
    def setUpClass(cls):
        stream = Path(DISC1)/'data/content/world/stream'
        cls.layers = wp.load_skate1(stream)
        cls.x0, cls.z0, cls.grids = wp.raster(cls.layers, (wp.CUBE, wp.DISTRICT))
        cls.places = []
        for m in re.finditer(r'<Location>(.*?)</Location>', (stream/'BAM.loc').read_text(encoding='latin-1'), re.S):
            b = m.group(1)
            n, t, c = (re.search(r'<%s>(.*?)</%s>' % (k, k), b) for k in ('Name', 'Transform', 'Category'))
            if n and t:
                v = [float(q) for q in t.group(1).split(',')]
                cls.places.append((n.group(1), c.group(1) if c else None, v[12], v[14]))

    def at(self, L, x, z):
        i, j, g = int((z - self.z0)//2), int((x - self.x0)//2), self.grids[L]
        return wp.S1_REGIONS.get(int(g[i, j])) if 0 <= i < g.shape[0] and 0 <= j < g.shape[1] else None

    def test_the_cube_layer_paints_the_nine_cubes_only(self):
        words = {int(w) for w in np.unique(self.grids[wp.CUBE])} - {0}
        self.assertEqual({wp.S1_REGIONS[w] for w in words}, {'cc_financial', 'cc_suburbs', 'cc_oldtown', 'cc_park',
                         'cc_urbanrez', 'cc_danny', 'cc_xgames', 'cc_planb', 'cc_outskirts'})
        self.assertEqual({round(t[2] - t[0], 2) for L in self.grids for t, _ in self.layers[L]}, {128.})

    def test_district_locators_sit_in_their_own_painted_district(self):
        want = {'DIST_financial': 'district_financial', 'DIST_Suburbs': 'district_suburbs',
                'DIST_Old_Town': 'district_oldtown', 'DIST_UrbanRes': 'district_urbanres',
                'Financial_XGames': 'district_xgames', 'Old_Town_PlanB': 'district_planb'}
        got = [self.at(wp.DISTRICT, x, z) == want[c] for _, c, x, z in self.places if c in want]
        self.assertGreaterEqual(sum(got)/len(got), 0.9, (sum(got), len(got)))

    def test_known_spots_take_their_cube(self):
        # The venues' own categories, and Slappy's / the Skate Plaza / the parkade (BAM.loc names).
        for c, cube in (('Financial_XGames', 'cc_xgames'), ('Old_Town_PlanB', 'cc_planb')):
            self.assertTrue(all(self.at(wp.CUBE, x, z) == cube for _, cat, x, z in self.places if cat == c), c)
        named = {n: (x, z) for n, _, x, z in self.places}
        for n, cube in (('Z_Slappys', 'cc_oldtown'), ('Z_SkatePlaza', 'cc_oldtown'), ('Z_Parkade', 'cc_park')):
            self.assertEqual(self.at(wp.CUBE, *named[n]), cube, n)


if __name__ == '__main__':
    unittest.main()
