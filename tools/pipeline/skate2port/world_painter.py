"""Skate 2's WorldPainter layers (the painted areas the game looks up at the camera's x, z) from a district's Sim stream.

Each RW4 arena in BAM_Sim.xst / cSim_*.xsf holds triples: a layer record (type 0xEB000F: +0 quadtree object, +4 dictionary
object, +8 64-bit layer GUID), its quadtree (0xEB0010: centre +0, half-width +16, node count +32, root +36; 10-byte nodes of
four i16 children then a u16 dictionary index, a leaf when the first child is 0xFFFF) and its dictionary (0xEB0011: count +0,
table +12 of 8-byte slots pointing at entries whose first word is the region). The GUID's high word indexes LAYER_GUIDS
(port world_painter_layer.rs, native sLayerData 0x83024690); the region word names the first Palette::kaTOC entry with that
high word (port world_painter_palette.rs, GetTOCEntry). Tiles are 128 m and leaves at least 2 m, so a 2 m grid sampled at
cell centres gives the game's own lookup.
"""
import struct
from pathlib import Path

import numpy as np

# High words of the 19 layer GUIDs (low word 0x03e387c2), in LayerMan order: 4 districts, 11 colour cube, 15 fog,
# 16 sky, 17 exposure, 18 bloom.
LAYER_GUIDS = (0x0, 0x1, 0x2, 0x5, 0xd, 0xe, 0x6, 0xf, 0x10, 0x11, 0x12, 0x13, 0x14, 0x16, 0x17, 0x19, 0x1a, 0x1b, 0x1c)
DISTRICT, CUBE, FOG, SKY, EXPOSURE, BLOOM = 4, 11, 15, 16, 17, 18
# kaTOC (0x82312480) region words -> names, first match, for the rendering and district regions only.
REGIONS = {
    0x2d: 'district_financial', 0x2e: 'district_projects', 0x33: 'district_oldtown', 0x35: 'district_urbanres',
    0x5e: 'dt_matrix', 0x65: 'wf_main', 0x87: 'cc_waterfront', 0x88: 'cc_soho', 0x89: 'cc_oldtown', 0x8a: 'cc_financial',
    0x8b: 'cc_urbanrez', 0x8c: 'cc_slappy', 0x8f: 'district_xgames', 0x90: 'district_mountain', 0x96: 'cc_svm',
    0x97: 'cc_bigevent', 0x99: 'cc_projects', 0xaa: 'district_waterfront', 0xab: 'dist_soho', 0x159: 'fog_default',
    0x15a: 'sky_default', 0x15e: 'exp_default', 0x163: 'cc_petes', 0x164: 'exp_bright', 0x165: 'exp_dark',
    0x166: 'fog_light', 0x167: 'fog_dark', 0x169: 'fog_haze', 0x16a: 'sky_waterfront', 0x16b: 'sky_oldtown',
    0x16c: 'sky_rez', 0x16d: 'sky_projects', 0x16e: 'sky_svm', 0x16f: 'sky_soho', 0x170: 'fog_def_far',
    0x171: 'sky_festart', 0x172: 'sky_femain', 0x173: 'exp_lessbright', 0x174: 'exp_oldtown', 0x175: 'bloom_exp1',
    0x176: 'bloom_exp2', 0x177: 'bloom_exp3', 0x178: 'bloom_exp4', 0x179: 'bloom_exp5', 0x17a: 'fog_slappy',
    0x17b: 'fog_slappywarehouse', 0x17c: 'sky_slappy', 0x17d: 'exp_slappy', 0x17e: 'bloom_slappy', 0x17f: 'bloom_pj_low',
    0x180: 'bloom_default', 0x181: 'exp_dark_area', 0x182: 'fog_inside', 0x183: 'fog_warm', 0x184: 'cc_bkup1',
    0x185: 'cc_bkup2', 0x186: 'cc_bkup3', 0x187: 'cc_bkup4', 0x188: 'fog_waterfront', 0x189: 'fog_soho',
    0x18a: 'fog_oldtown', 0x18b: 'fog_financial', 0x18c: 'fog_rez', 0x18d: 'fog_projects', 0x18e: 'sky_financial',
    0x18f: 'sky_bkup1', 0x190: 'sky_bkup2', 0x191: 'sky_bkup3', 0x192: 'exp_bkup1', 0x193: 'exp_bkup2',
    0x194: 'bloom_waterfront', 0x195: 'bloom_soho', 0x196: 'bloom_oldtown', 0x197: 'bloom_financial', 0x198: 'bloom_res',
    0x199: 'bloom_svm', 0x19a: 'bloom_bigevent', 0x19b: 'bloom_projects', 0x19c: 'cc_slappy_warehouse',
    0x19d: 'cc_soho_skatepark', 0x19e: 'exp_festart', 0x19f: 'exp_femain', 0x1a0: 'exp_fefreeskate',
    0x1a1: 'exp_feparty', 0x1a2: 'exp_feship', 0x1a3: 'bloom_festart', 0x1a4: 'bloom_feparty', 0x1a5: 'bloom_feship',
    0x1a6: 'sky_feship', 0x1a7: 'bloom_femain', 0x1a8: 'fog_femain', 0x1a9: 'sky_danny', 0x1aa: 'sky_pure',
    0x1ab: 'sky_70s', 0x1ac: 'bloom_danny', 0x1ad: 'bloom_pure', 0x1ae: 'bloom_70s', 0x1af: 'cc_danny', 0x1b0: 'cc_pure',
    0x1b1: 'cc_70s', 0x1b2: 'sky_creature', 0x1b3: 'exp_creature', 0x1b4: 'cc_creature', 0x1b5: 'exp_matrix',
    0x1b6: 'exp_slappy_warehouse', 0x1b7: 'exp_soho'}

# Skate 1's region words (default.xex's key table 0x820C5270, 24-byte rows {name, word, 0x03e387c0, ...}) for its two
# visual layers. Its layer records carry Skate 2's GUIDs (cube 0x13, district 0xd), so `decode` files them under CUBE and
# DISTRICT; its LayerMan order differs (the plate's district query 0x82323B18 asks layer 6), which nothing here reads.
S1_REGIONS = {0x87: 'cc_financial', 0x88: 'cc_suburbs', 0x89: 'cc_oldtown', 0x8a: 'cc_park', 0x8b: 'cc_urbanrez',
              0x8c: 'cc_danny', 0x96: 'cc_xgames', 0x97: 'cc_planb', 0x99: 'cc_outskirts', 0x2d: 'district_financial',
              0x2e: 'district_suburbs', 0x33: 'district_oldtown', 0x35: 'district_urbanres', 0x8f: 'district_xgames',
              0x90: 'district_planb'}

u32 = lambda b, o: struct.unpack_from('>I', b, o)[0]


def decode(arenas):
    """{layer: [((x0, z0, x1, z1) tile, [(x0, z0, x1, z1, region word) leaves])]} from the stream's RW4 arenas."""
    layers = {}
    for r in arenas:
        if r[:7] != b'\x89RW4xb2':
            continue
        count, table = u32(r, 0x20), u32(r, 0x30)
        objs = [(u32(r, table + k*24), u32(r, table + k*24 + 8), u32(r, table + k*24 + 20)) for k in range(count)]

        def obj(oid):
            if oid == 0:
                return None
            if oid >> 22:
                raise ValueError('object id %#x is not in this arena' % oid)
            off, size, _ = objs[oid & 0x3fffff]
            return r[off:off + size]
        for off, size, kind in objs:
            if kind != 0xEB000F:
                continue
            rec = r[off:off + size]
            tree, dic = obj(u32(rec, 0)), obj(u32(rec, 4))
            if u32(rec, 12) != 0x03E387C2 or u32(rec, 8) not in LAYER_GUIDS:
                continue  # high words 3 and 4 are no LayerMan layer: the game ignores them
            if tree is None or dic is None or u32(tree, 32) == 0:
                continue
            centre, half, root = struct.unpack_from('>2f', tree, 0), struct.unpack_from('>2f', tree, 16), u32(tree, 36)
            total, slots = u32(dic, 0), u32(dic, 12)
            leaves = []

            def walk(i, cx, cz, hx, hz):
                n = root + i*10
                children = struct.unpack_from('>4h', tree, n)
                if children[0] == -1:
                    index = struct.unpack_from('>H', tree, n + 8)[0]
                    if index >= total:
                        raise ValueError('quadtree leaf points past its dictionary')
                    leaves.append((cx - hx, cz - hz, cx + hx, cz + hz, u32(dic, u32(dic, slots + index*8))))
                    return
                hx, hz = hx/2, hz/2
                for child, (qx, qz) in zip(children, ((-1, -1), (-1, 1), (1, -1), (1, 1))):
                    if child != -1:
                        walk(child, cx + qx*hx, cz + qz*hz, hx, hz)
            walk(0, centre[0], centre[1], half[0], half[1])
            tile = (centre[0] - half[0], centre[1] - half[1], centre[0] + half[0], centre[1] + half[1])
            layers.setdefault(LAYER_GUIDS.index(u32(rec, 8)), []).append((tile, leaves))
    return layers


def load(sim_dir, district='BAM'):
    """The Sim stream's layers; sim_dir holds <district>_Sim.xst and cSim_*.xsf."""
    from skate3_streams import load_district_stream
    return decode(a.data for a in load_district_stream(Path(sim_dir), 'Sim', district))


def load_skate1(stream_dir, name='BAM'):
    """Skate 1's layers: its one world stream (<name>.xst table, <name>.xsf cell copies; converter/s1_streams.py's
    layout) holds them in its Sim assets (type 1), the same RW4 arenas as Skate 2's Sim stream."""
    import mmap
    from tools.owned_game.refpack import decompress
    root = Path(stream_dir)
    table = (root/(name + '.xst')).read_bytes()
    assets = {struct.unpack_from('>Q', table, at)[0]: (u32(table, at + 12), u32(table, at + 36)) for at in range(24, len(table), 64)}

    def sims(m):
        seen, cursor = set(), u32(m, 16)
        while cursor + 24 <= len(m):
            asset, stored, header, stride = struct.unpack_from('>QIII', m, cursor)
            if asset == 0:
                return
            total, kind = assets[asset]
            if kind == 1 and asset not in seen:
                seen.add(asset)
                yield decompress(m[cursor + header:cursor + header + stored], total)
            cursor += stride
    with open(root/(name + '.xsf'), 'rb') as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
        return decode(sims(m))


def fill(grid):
    """Each unpainted (0) cell takes a painted 4-neighbour's word, ring by ring outward: its nearest painted cell's
    (ties by direction order)."""
    g = grid.copy()
    sides = (((slice(1, None), slice(None)), (slice(None, -1), slice(None))), ((slice(None, -1), slice(None)), (slice(1, None), slice(None))),
             ((slice(None), slice(1, None)), (slice(None), slice(None, -1))), ((slice(None), slice(None, -1)), (slice(None), slice(1, None))))
    while not g.all():
        ring = g.copy()
        for dst, src in sides:
            view, empty = g[dst], g[dst] == 0
            view[empty] = ring[src][empty]
        if (g == ring).all():
            break  # nothing painted anywhere
    return g


def raster(layers, wanted, cell=2.0):
    """Each wanted layer's region words on one cell-sized grid over every tile: (x0, z0, {layer: uint16 [z, x]}), 0
    where nothing is painted. Later tiles paint over earlier ones."""
    tiles = np.array([t for L in wanted for t, _ in layers.get(L, ())])
    x0, z0 = tiles[:, 0].min(), tiles[:, 1].min()
    w, h = int(round((tiles[:, 2].max() - x0)/cell)), int(round((tiles[:, 3].max() - z0)/cell))
    out = {}
    for L in wanted:
        g = np.zeros((h, w), np.uint16)
        for _, leaves in layers.get(L, ()):
            for rx0, rz0, rx1, rz1, word in leaves:
                if word:
                    g[int(round((rz0 - z0)/cell)):int(round((rz1 - z0)/cell)), int(round((rx0 - x0)/cell)):int(round((rx1 - x0)/cell))] = word
        out[L] = g
    return float(x0), float(z0), out


def combos(grids):
    """The distinct per-cell tuples across same-shaped grids, the all-zero (all-miss) tuple first, and each cell's
    index into them as uint8."""
    n = len(grids)
    flat = np.vstack([np.zeros((1, n), grids[0].dtype), np.stack(grids, -1).reshape(-1, n)])
    tuples, inverse = np.unique(flat, axis=0, return_inverse=True)
    if len(tuples) > 256:
        raise ValueError('%d zone combinations do not fit a byte' % len(tuples))
    return tuples, inverse.reshape(-1)[1:].reshape(grids[0].shape).astype(np.uint8)
