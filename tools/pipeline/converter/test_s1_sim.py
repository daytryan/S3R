"""s1_sim: Skate 1's ClusteredMesh collision (older RW layout) and grind splines. SKATE1_DISC (the extracted Skate 1 disc
folder) runs the disc tests: py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_sim.py" """
import collections, os, re, struct, sys, unittest
from pathlib import Path
import numpy as np

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1]/'vendor/utt'),
                str(HERE.parents[1]/'vendor/university/tools/vanilla_map_extraction/tools')]
import s1_sim, s1_streams, mdl_parser
import retail_collision_mesh as rcm
from build_retail_collision_archive import collision_sections
from skate3_streams import ASSET_TYPE_MODEL

DISC = os.environ.get('SKATE1_DISC')
STREAM = Path(DISC or 'unset')/'data/content/world/stream'


def s1_mesh(base, deltas, surface):
    """A Skate 1 ClusteredMesh of one 16-bit cluster holding one triangle unit (flags 0xA1), as it sits at arena offset
    0x400: header, empty KD tree, cluster table, cluster (u16 units, unit bytes, unit start, normal start, u8 vertex
    count, normals, compression)."""
    unit = bytes([0xA1, 0, 1, 2, 0x5A, 0x5A, 0x5A]) + struct.pack('<H', surface)
    vertex = struct.pack('>3i', *base) + b''.join(struct.pack('>3H', *d) for d in deltas)
    blocks = -(-len(vertex)//16)
    cluster = struct.pack('>4H3B5x', 1, len(unit), blocks, blocks, 3, 0, 1) + vertex.ljust(blocks*16, b'\0') + unit
    cluster = cluster.ljust(-(-len(cluster)//16)*16, b'\0')
    size = 0xA0 + len(cluster)
    header = bytearray(96)
    struct.pack_into('>3f4x3f', header, 0, -1, -1, -1, 70, 70, 70)
    struct.pack_into('>I', header, 0x28, 1)
    struct.pack_into('>2I4If', header, 0x30, 0x460, 0x490, 1, 1, 1, 1, 0.001)
    struct.pack_into('>IH', header, 0x4C, size, 0x10)
    header[0x56:0x59] = b'\x80\x02\x02'
    kd = struct.pack('>4I3f4x3f4x', 0, 0, 1, 0, -1, -1, -1, 70, 70, 70)
    return bytes(header) + kd + struct.pack('>I', 0xA0).ljust(16, b'\0') + cluster


class LayoutTests(unittest.TestCase):
    def test_reads_unsigned_16_bit_deltas_and_surface_ids(self):
        base, deltas = (1000, 2000, 3000), [(0, 0, 0), (0x8000, 0, 5), (0, 0xFFFF, 0)]
        mesh = s1_sim.decode_s1_clustered_mesh(s1_mesh(base, deltas, 0x028A))
        (t,) = mesh.triangles
        g = struct.unpack('f', struct.pack('f', 0.001))[0]  # RW: int to float, times the f32 granularity, in f32
        self.assertEqual((t.a, t.b, t.c), tuple(tuple(struct.unpack('f', struct.pack('f', (b + d)*g))[0]
                                                      for b, d in zip(base, delta)) for delta in deltas))
        self.assertEqual((t.surface, t.edge_codes, t.group_id, mesh.mesh_flags), (0x028A, (0x5A,)*3, None, 0x10))

    def test_rewrite_keeps_small_16_bit_clusters(self):
        s3 = s1_sim.s1_to_s3_clustered_mesh(s1_mesh((0, 0, 0), [(0, 0, 0), (10, 0, 0), (0, 10, 0)], 7))
        self.assertEqual(rcm.decode_clustered_mesh(s3).compression_counts, ((1, 1),))

    def test_s3_arena_holds_the_rewritten_collision_and_the_splines(self):
        mesh = s1_mesh((0, 0, 0), [(0, 0, 0), (10, 0, 0), (0, 10, 0)], 7)  # pointers assume arena offset 0x400
        spline, other = bytes(range(48)), bytes(16)
        table = 0x400 + len(mesh) + 64
        arena = bytearray(table)
        arena[:8] = bytes([0x89]) + b'RW4xb2' + bytes(1)
        struct.pack_into('>I', arena, 0x20, 3)
        struct.pack_into('>I', arena, 0x30, table)
        arena[0x400:table] = mesh + spline + other
        arena += b''.join(struct.pack('>6I', o, 0, n, 0, 0, k) for o, n, k in
                          ((0x400, len(mesh), 0x80006), (0x400 + len(mesh), 48, 0xEB0004), (table - 16, 16, 0xEB0005)))
        s3 = s1_sim.s3_arena(bytes(arena))
        count, at = struct.unpack_from('>I', s3, 0x20)[0], struct.unpack_from('>I', s3, 0x30)[0]
        records = [struct.unpack_from('>6I', s3, at + 24*i) for i in range(count)]
        self.assertEqual([r[5] for r in records], [0x80006, 0xEB0004])
        self.assertEqual(collision_sections(s3), [s1_sim.s1_to_s3_clustered_mesh(mesh)])
        self.assertEqual(s3[records[1][0]:records[1][0] + records[1][2]], spline)
        self.assertTrue(all(r[0] % 16 == 0 for r in records))
        struct.pack_into('>I', arena, 0x20, 0)
        self.assertIsNone(s1_sim.s3_arena(bytes(arena)))

    def test_rejects_a_truncated_mesh(self):
        with self.assertRaises(ValueError):
            s1_sim.decode_s1_clustered_mesh(s1_mesh((0, 0, 0), [(0, 0, 0)]*3, 1)[:-16])


def corners(mesh):
    return np.array([(t.a, t.b, t.c) for t in mesh.triangles], dtype=np.float64)


def point_triangle_distance(p, tri):
    """Distance from points p (n, 3) to triangles tri (n, 3, 3) (Ericson, Real-Time Collision Detection 5.1.5)."""
    a, b, c = tri[:, 0], tri[:, 1], tri[:, 2]
    ab, ac, ap = b - a, c - a, p - a
    d1, d2 = (ab*ap).sum(1), (ac*ap).sum(1)
    bp, cp = p - b, p - c
    d3, d4, d5, d6 = (ab*bp).sum(1), (ac*bp).sum(1), (ab*cp).sum(1), (ac*cp).sum(1)
    va, vb, vc = d3*d6 - d5*d4, d5*d2 - d1*d6, d1*d4 - d3*d2
    with np.errstate(divide='ignore', invalid='ignore'):
        denom = va + vb + vc
        v, w = vb/denom, vc/denom
        q = a + ab*v[:, None] + ac*w[:, None]
        t_ab = d1/(d1 - d3); t_ac = d2/(d2 - d6); t_bc = (d4 - d3)/((d4 - d3) + (d5 - d6))
        for mask, point in (
                ((va <= 0) & (d4 - d3 >= 0) & (d5 - d6 >= 0), b + (c - b)*t_bc[:, None]),
                ((vb <= 0) & (d2 >= 0) & (d6 <= 0), a + ac*t_ac[:, None]),
                ((vc <= 0) & (d1 >= 0) & (d3 <= 0), a + ab*t_ab[:, None]),
                ((d6 >= 0) & (d5 <= d6), c), ((d3 >= 0) & (d4 <= d3), b), ((d1 <= 0) & (d2 <= 0), a)):
            q = np.where(mask[:, None], point, q)
    return np.nan_to_num(np.linalg.norm(p - q, axis=1), nan=np.inf)  # degenerate render triangles count as far


@unittest.skipUnless(DISC, 'set SKATE1_DISC to the extracted Skate 1 disc folder')
class DiscTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.arenas = [a for a in s1_streams.load_stream(STREAM, 'BAM') if a.record.asset_type in (1, 4)]
        cls.meshes = [(a, section, s1_sim.decode_s1_clustered_mesh(section))
                      for a in cls.arenas for section in collision_sections(a.data)]

    def test_every_clustered_mesh_decodes_inside_its_bounds(self):
        bad, surfaces, unsurfaced = [], collections.Counter(), 0
        for asset, section, mesh in self.meshes:
            points = corners(mesh).reshape(-1, 3)
            if (len(mesh.triangles) != struct.unpack_from('>I', section, 0x28)[0]
                    or (points < np.array(mesh.bounds_min) - 0.01).any() or (points > np.array(mesh.bounds_max) + 0.01).any()):
                bad.append(asset.record.asset_id)
            surfaces.update(t.surface for t in mesh.triangles)
            unsurfaced += not any(t.unit_flags & 0x80 for t in mesh.triangles)
        self.assertFalse(bad, f'{len(bad)} meshes wrong, first 0x{bad[0]:016X}' if bad else '')
        self.assertEqual(len(self.meshes), 1094)
        self.assertEqual(sum(1 for asset, _, _ in self.meshes if asset.record.asset_type == 1), 175)
        self.assertEqual(sum(len(m.triangles) for _, _, m in self.meshes), 2656282)
        self.assertEqual((len(surfaces), surfaces[0], unsurfaced), (213, 364709, 323))

    def test_the_skate_3_rewrite_reads_the_same_with_every_reader(self):
        if not rcm._NATIVE:
            self.skipTest('collision.dll (tools/**/collision_native.rs) is not built')
        for asset, section, mesh in self.meshes:
            s3 = s1_sim.s1_to_s3_clustered_mesh(section)
            expected = corners(mesh)
            for unsigned in (False, True):  # Python reads 16-bit deltas signed, the engine and retail code unsigned
                rcm.UNSIGNED_16BIT_OFFSETS = unsigned
                try:
                    native = rcm._native_points(s3)
                finally:
                    rcm.UNSIGNED_16BIT_OFFSETS = False
                self.assertIsNotNone(native, f'0x{asset.record.asset_id:016X}')
                np.testing.assert_array_equal(native.triangles.points, expected)

    def test_collision_lies_on_the_render_geometry(self):
        """20 triangle centroids per ClusteredMesh of a model arena against the render triangles of the same arena,
        within 0.5 m. Measured 11-03: 0.960 of 13,943 for meshes with surface ids; 0.137 for those without (trigger
        volumes, as in Skate 3: retail_collision.rs without_triggers)."""
        rng = np.random.default_rng(1)
        near = collections.defaultdict(list)
        for asset in self.arenas:
            meshes = [m for a, _, m in self.meshes if a is asset]
            if asset.record.asset_type != ASSET_TYPE_MODEL or not meshes:
                continue
            render = mdl_parser.parse_rx2(asset.data)
            tris = np.concatenate([m.vertices[m.faces] for m in render.meshes]).astype(np.float64)
            lo, hi = tris.min(1) - 0.5, tris.max(1) + 0.5
            for mesh in meshes:
                hits = corners(mesh)
                for p in hits[rng.choice(len(hits), min(len(hits), 20), replace=False)].mean(1):
                    close = tris[((p >= lo) & (p <= hi)).all(1)]
                    near[any(t.unit_flags & 0x80 for t in mesh.triangles)].append(
                        len(close) > 0 and point_triangle_distance(np.broadcast_to(p, (len(close), 3)), close).min() <= 0.5)
        self.assertGreater(len(near[True]), 10000)
        self.assertGreaterEqual(np.mean(near[True]), 0.95)
        self.assertLess(np.mean(near[False]), 0.2)

    def test_s3_arenas_give_every_mesh_and_rail(self):
        from retail_grind_splines import decode_grind_splines
        meshes = rails = 0
        for asset in self.arenas:
            s3 = s1_sim.s3_arena(asset.data)
            if s3 is None:
                self.assertFalse(collision_sections(asset.data))
                continue
            got = rcm.decode_rx2_clustered_meshes(s3, points_only=True)
            meshes += len(got)
            strip = lambda splines: [{k: v for k, v in r.items() if k not in ('section_index', 'section_offset')} for r in splines]
            self.assertEqual(strip(decode_grind_splines(s3)), strip(s1_sim.decode_s1_grind_splines(asset.data)))
            rails += len(decode_grind_splines(s3))
        self.assertEqual((meshes, rails), (1094, 16764))

    def test_every_spline_section_decodes_inside_the_world(self):
        loc = (STREAM/'BAM.loc').read_text(encoding='utf-8')
        points = np.array([[float(v) for v in m.split(',')[12:15]] for m in re.findall(r'<Transform>([^<]*)</Transform>', loc)])
        lo, hi = points.min(0) - 500, points.max(0) + 500
        sections, splines, bad, outside = 0, 0, [], []
        for asset in self.arenas:
            table = struct.unpack_from('>I', asset.data, 0x30)[0]
            want = {i for i in range(struct.unpack_from('>I', asset.data, 0x20)[0])
                    if struct.unpack_from('>I', asset.data, table + 24*i + 20)[0] == 0xEB0004}
            if not want:
                continue
            decoded = s1_sim.decode_s1_grind_splines(asset.data)
            for spline in decoded:
                ends = []
                for payload in spline['native_segment_payloads']:
                    v = struct.unpack('>30f', bytes.fromhex(payload))
                    ends += [v[12:15], tuple(v[12 + k] + v[8 + k] + v[4 + k] + v[k] for k in range(3))]
                ends = np.array(ends)
                if not np.isfinite(ends).all():
                    bad.append(asset.record.asset_id)
                elif (ends < lo).any() or (ends > hi).any():
                    outside.append((asset.record.asset_id, spline['rail_index']))
            if {s['section_index'] for s in decoded} != want:
                bad.append(asset.record.asset_id)
            sections += len(want)
            splines += len(decoded)
        self.assertFalse(bad, f'{len(bad)} spline arenas wrong, first 0x{bad[0]:016X}' if bad else '')
        self.assertEqual((sections, splines), (356, 16764))
        # Retail leftovers: two small closed loops 1,155-1,297 m up, 335 m above the highest model, 1.8 km from their
        # arena's collision. Every other rail sits inside the world.
        self.assertEqual(outside, [(0x222166FD5C501EEB, 13), (0x222166FD5C501EEB, 56)])


if __name__ == '__main__':
    unittest.main()
