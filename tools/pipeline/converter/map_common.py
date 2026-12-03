"""What the map converters share (convert_ps3.py: PS3 district streams; convert_s1.py / convert_s2.py: the
Skate 1 / Skate 2 discs).

They parse their arguments at import, so these take explicit parameters. Needs numpy.
"""
import ctypes, shutil, struct, subprocess, sys
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parents[3]))  # the repo root: tools/pipeline/converter/<this file>
from tools import native

LIGHTMAP = native.load('lightmap', __file__)  # lightmap_native.rs: downscale_lightmaps' filter, the same bytes
if LIGHTMAP:
    LIGHTMAP.skate_box_downscale.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_size_t, ctypes.c_size_t,
                                             ctypes.c_void_p]


def unsigned_cluster_offsets(rcm):
    """Collision: 16-bit cluster offsets are unsigned (runtime GetVertex, docs/SKATE-MAPS.md). The vendored decoder
    (retail_collision_mesh) sign-extends them, displacing vertices by 65536 * granularity; the spawn search reads these
    triangles, so decode them the way the game does (Skate 2's maps, from the mod or the disc)."""
    original = rcm._decode_vertices

    def decode_vertices(cluster, vertex_count, compression, granularity, vertex_data_end):
        if compression != 1:
            return original(cluster, vertex_count, compression, granularity, vertex_data_end)
        base = np.array(struct.unpack_from('>3i', cluster, rcm.CLUSTER_HEADER_SIZE), np.int64)
        if rcm.CLUSTER_HEADER_SIZE + 12 + vertex_count * 6 > vertex_data_end:
            raise ValueError('16-bit compressed vertex extends into the unit stream')
        delta = np.frombuffer(cluster, '>u2', vertex_count * 3, rcm.CLUSTER_HEADER_SIZE + 12).reshape(-1, 3)
        values = np.clip(base + delta, -2**31, 2**31 - 1).astype(np.float32) * np.float32(granularity)
        return [tuple(float(v) for v in row) for row in values]

    rcm._decode_vertices = decode_vertices
    rcm.UNSIGNED_16BIT_OFFSETS = True  # the same rule for the native decoder


class CentreSpawn:
    """Upward face nearest the centre of the map's collision (retail parks sit km from the origin)."""

    def __init__(self):
        self.triangles = []

    def consider(self, meshes):
        for mesh in meshes:
            if mesh.triangles:
                self.triangles.append(mesh.triangles.points)  # prepare decodes points_only

    def result(self, name):
        if not self.triangles:
            raise ValueError('No collision in ' + name)
        t = np.concatenate(self.triangles)
        a, b, c = t[:, 0], t[:, 1], t[:, 2]
        cross = np.cross(b - a, c - a)
        length = np.linalg.norm(cross, axis=1)
        points = ((a + b + c) / 3)[(length >= 4) & (cross[:, 1] >= .9 * length)]
        if not len(points):
            raise ValueError('No supported spawn surface in ' + name)
        flat = t.reshape(-1, 3)
        centre = (flat.min(0) + flat.max(0)) / 2
        point = points[np.argmin((points[:, 0] - centre[0]) ** 2 + (points[:, 2] - centre[2]) ** 2)].copy()
        point[1] += 1.
        return tuple(point)


def prune_missing(m):
    """Drop texture references the source does not ship (the mod: the base PS3 game supplies them).

    Mostly Skate 2 chromaticity pages, which the runtime never samples; a few shared
    detail/specular/diffuse textures. A mesh without its diffuse texture renders untextured.
    """
    dropped = Counter()
    for model in m['models']:
        for mesh in model['meshes']:
            roles = mesh.get('retail_texture_ids') or {}
            for role in [r for r, t in roles.items() if t and t not in m['textures']]:
                del roles[role]; dropped[role] += 1
            if mesh.get('texture_id') and mesh['texture_id'] not in m['textures']:
                mesh['texture_id'] = None; dropped['untextured mesh'] += 1
    print(f'dropped texture references not in the source: {dict(dropped)}', flush=True)


def downscale_lightmaps(m, root, factor):
    """Box-filter lightmap pages so a whole-city map fits a 4 GB GPU (New San Van: ~2.4 GB of lightmaps at 1x)."""
    if factor <= 1:
        return
    pages = {t for model in m['models'] for mesh in model['meshes']
             for role, t in (mesh.get('retail_texture_ids') or {}).items() if role == 'lightmap'}
    entries = [e for t in pages if (e := m['textures'].get(t))
               and e.get('cube_faces', 1) == 1 and min(e['width'], e['height']) >= 2 * factor]

    def shrink(e):
        w, h = e['width'], e['height']
        w2, h2 = w // factor, h // factor
        path = root / e['rgba']
        px = np.frombuffer(path.read_bytes(), np.uint8).reshape(h, w, 4)
        out = np.empty(w2 * h2 * 4, np.uint8)
        if not LIGHTMAP or LIGHTMAP.skate_box_downscale(px.ctypes.data, w, h, factor, out.ctypes.data):
            out = np.round(px.astype(np.uint16)[:h2 * factor, :w2 * factor].reshape(h2, factor, w2, factor, 4).mean((1, 3)))
        path.write_bytes(out.astype(np.uint8).tobytes())

    with ThreadPoolExecutor(4) as pool:  # file reads, writes and the native filter all let go of the GIL
        list(pool.map(shrink, entries))
    before = after = 0
    for e in entries:
        w, h = e['width'], e['height']
        e['width'], e['height'] = w // factor, h // factor
        before += w * h; after += (w // factor) * (h // factor)
    print(f'lightmaps downscaled {factor}x: {before * 8 / 2**30:.2f} GB -> {after * 8 / 2**30:.2f} GB as RGBA16F', flush=True)


def check(game_exe, install, name, work, final):
    """The game's own load check of the written map, in its own process; the work folder goes once it passes."""
    run = subprocess.run([str(game_exe), '--assets', str(install / 'assets'), '--map', str(final), '--check-assets'],
                         capture_output=True, text=True, errors='replace')
    log = run.stdout + run.stderr
    (install / f'{name}-load.log').write_text(log, encoding='utf-8')
    print('\n'.join(l for l in log.splitlines() if 'SKATE_MAP_LOADED' in l or 'READY' in l or 'rror' in l))
    if run.returncode:
        sys.exit(f'game load check failed ({run.returncode}); see {name}-load.log')
    shutil.rmtree(work, ignore_errors=True)
