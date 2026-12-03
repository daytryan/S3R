"""Skate 1 draws a model's meshes in order, depth tested LESSEQUAL (render.big's effects ask ZTestEnable_ZWriteEnable,
D3D's default compare): where a later mesh lies on an earlier one's surface (the X Games seat tiers on their walkway,
doubled Financial facades) the later one shows. Floats break that tie at random (z-fighting), so the later mesh's faces
over an earlier one move to a copy of it drawn with Skate 1's decal depth bias ('zbias', retail_render.rs). Neighbouring
models that share a surface (cell borders, a plaza over the terrain) follow the same rule in stream order, INFERRED to be
the draw order; either way the surface stops flickering."""
from pathlib import Path

import numpy as np

GAP = 5e-4  # metres between the two planes: 32-bit world positions out to 4 km round by up to 0.24 mm
EDGE = 1e-4  # metres of overlap a shared edge's rounding can fake
SAME_FACING = 0.9999


def takes_part(mesh):
    """Drawn, not blended (blending sorts by depth instead), not biased already; trees and water are left alone."""
    shader = mesh.get('shader_name') or ''
    return (bool(shader) and mesh.get('alpha_mode', 0) != 2 and 'zbias' not in (mesh.get('retail_parameters') or {})
            and not shader.startswith(('tree.', 'water.', 'ocean.')))


def _overlap(a, b):
    """Rows of 2D triangles a, b (p, 3, 2): do they overlap by more than EDGE? (separating axis test)"""
    hit = np.ones(len(a), bool)
    for tri in (a, b):
        for i in range(3):
            e = tri[:, (i + 1) % 3] - tri[:, i]
            axis = np.stack([-e[:, 1], e[:, 0]], 1)
            axis /= np.maximum(np.linalg.norm(axis, axis=1, keepdims=True), 1e-12)
            pa, pb = np.einsum('pkj,pj->pk', a, axis), np.einsum('pkj,pj->pk', b, axis)
            hit &= (pa.max(1) > pb.min(1) + EDGE) & (pb.max(1) > pa.min(1) + EDGE)
    return hit


def _mark(t, n, owner, local, s, marks):
    """Faces s (one plane bucket): mark each later mesh's faces lying on an earlier mesh's face."""
    keep = [i for i in range(3) if i != np.argmax(np.abs(n[s[0]]))]
    p = t[s][:, :, keep]
    lo, hi = p.min(1), p.max(1)
    for k in np.unique(owner[s])[1:]:
        late, early = np.nonzero(owner[s] == k)[0], np.nonzero(owner[s] < k)[0]
        step = max(1, 400_000 // len(early))
        for c in range(0, len(late), step):
            lt = late[c:c + step]
            near = np.all((lo[lt][:, None] < hi[early][None] - EDGE) & (lo[early][None] < hi[lt][:, None] - EDGE), axis=2)
            li, ei = np.nonzero(near)
            if not len(li):
                continue
            L, E = s[lt[li]], s[early[ei]]
            ok = np.einsum('ij,ij->i', n[L], n[E]) > SAME_FACING
            ok &= np.abs(np.einsum('ikj,ij->ik', t[L] - t[E][:, :1], n[E])).max(1) < GAP
            ok[ok] = _overlap(p[lt[li][ok]], p[early[ei][ok]])
            marks[k][local[L[ok]]] = True


def covering(meshes):
    """[(vertices, faces)] in draw order -> per mesh, a mask of its faces lying on a face of an earlier mesh: the same
    plane (within GAP), facing the same way, overlapping by more than a shared edge."""
    tris = [np.asarray(v, np.float64)[np.asarray(f, np.int64)].reshape(-1, 3, 3) for v, f in meshes]
    marks = [np.zeros(len(x), bool) for x in tris]
    if sum(bool(len(x)) for x in tris) < 2:
        return marks
    t = np.concatenate(tris)
    owner = np.concatenate([np.full(len(x), k) for k, x in enumerate(tris)])
    local = np.concatenate([np.arange(len(x)) for x in tris])
    t -= t.reshape(-1, 3).mean(0)  # model-local: a plane's offset then carries no rounding from the world's size
    n = np.cross(t[:, 1] - t[:, 0], t[:, 2] - t[:, 0])
    size = np.linalg.norm(n, axis=1)
    keep = size > 1e-9
    t, owner, local, n = t[keep], owner[keep], local[keep], n[keep] / size[keep, None]
    # Plane buckets: the normal to 0.05 and the offset to 25 cm; each bucket is checked with the next offset up too.
    key = np.column_stack([np.round(n * 20), np.floor(np.einsum('ij,ij->i', n, t[:, 0]) / 0.25)]).astype(np.int64)
    uniq, inverse = np.unique(key, axis=0, return_inverse=True)
    order = np.argsort(inverse.reshape(-1), kind='stable')
    starts = np.searchsorted(inverse.reshape(-1)[order], np.arange(len(uniq) + 1))
    lo = np.minimum.reduceat(owner[order], starts[:-1])
    hi = np.maximum.reduceat(owner[order], starts[:-1])
    up = np.zeros(len(uniq), bool)  # rows sort by key: the next offset up, if any, is the next row
    up[:-1] = np.all(uniq[1:, :3] == uniq[:-1, :3], axis=1) & (uniq[1:, 3] == uniq[:-1, 3] + 1)
    for g in range(len(uniq)):
        pair = up[g] and not lo[g] == hi[g] == lo[g + 1] == hi[g + 1]
        if lo[g] == hi[g] and not pair:
            continue
        s = order[starts[g]:starts[g + 2 if up[g] else g + 1]]
        _mark(t, n, owner, local, s, marks)
    return marks


def _plane_codes(tri):
    """One int per face: its normal to 0.05 and its world offset to 1 m (the neighbouring offsets are the code +- 1)."""
    n = np.cross(tri[:, 1] - tri[:, 0], tri[:, 2] - tri[:, 0])
    n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-12)
    k = np.round(n * 20).astype(np.int64) + 20
    offset = np.floor(np.einsum('ij,ij->i', n, tri[:, 0])).astype(np.int64)
    return (((k[:, 0] * 41 + k[:, 1]) * 41 + k[:, 2]) << 32) + offset + (1 << 31)


class _Model:
    """A model's drawn meshes as one face list, with the marks covering() gives within it."""
    def __init__(self, drawn, parts):
        self.drawn, self.marks = drawn, covering(parts)
        starts = np.cumsum([0] + [len(v) for v, _ in parts])
        self.vertices = np.concatenate([np.asarray(v, np.float32) for v, _ in parts])
        self.faces = np.concatenate([np.asarray(f, np.int64).reshape(-1, 3) + starts[k] for k, (_, f) in enumerate(parts)])
        self.mesh = np.concatenate([np.full(len(f), k) for k, (_, f) in enumerate(parts)])
        self.local = np.concatenate([np.arange(len(f)) for _, f in parts])
        tri = self.vertices[self.faces]
        self.lo, self.hi = tri.min(1), tri.max(1)
        self.bounds = (self.lo.min(0) - GAP, self.hi.max(0) + GAP)
        self.code = _plane_codes(tri.astype(np.float64))
        self.near = np.unique(np.concatenate([self.code - 1, self.code, self.code + 1]))


def _across(models):
    """Marks each model's faces lying on an earlier model's (map order: INFERRED to be Skate 1's draw order, as within a
    model). Only pairs whose bounds meet, and only faces in their shared bounds on planes both models hold."""
    live = sorted((k for k, g in enumerate(models) if g is not None), key=lambda k: models[k].bounds[0][0])
    for p, a in enumerate(live):
        for b in live[p + 1:]:
            if models[b].bounds[0][0] > models[a].bounds[1][0]:
                break
            early, late = (models[a], models[b]) if a < b else (models[b], models[a])
            lo, hi = np.maximum(early.bounds[0], late.bounds[0]), np.minimum(early.bounds[1], late.bounds[1])
            if np.any(lo > hi):
                continue
            se = np.isin(early.code, late.near) & np.all((early.lo <= hi) & (early.hi >= lo), axis=1)
            if not se.any():
                continue
            sl = np.isin(late.code, early.near) & np.all((late.lo <= hi) & (late.hi >= lo), axis=1)
            if not sl.any():
                continue
            pair = [(g.vertices[g.faces[s]].reshape(-1, 3), np.arange(3 * s.sum()).reshape(-1, 3))
                    for g, s in ((early, se), (late, sl))]  # only the faces in play, not the models' every vertex
            hit = np.nonzero(sl)[0][covering(pair)[1]]
            for k in np.unique(late.mesh[hit]):
                late.marks[k][late.local[hit[late.mesh[hit] == k]]] = True


def _split(model, path, drawn, marks):
    """Marked faces of each drawn mesh move to a biased copy at a new index after every index the npz holds (finish()
    drops meshes from the manifest, not the archive). Returns how many moved."""
    with np.load(path, allow_pickle=False) as z:
        arrays = {k: z[k] for k in z.files}
    top, moved = 1 + max(int(k.rsplit('_', 1)[1]) for k in arrays), 0
    for x, mark in zip(drawn, marks):
        if not mark.any():
            continue
        i = x['index']
        faces, count = arrays[f'faces_{i}'], len(arrays[f'vertices_{i}'])
        used, inverse = np.unique(faces[mark], return_inverse=True)
        for name in [k[:-len(f'_{i}')] for k in arrays if k.endswith(f'_{i}') and k != f'faces_{i}']:
            values = arrays[f'{name}_{i}']
            if len(values) != count:
                raise ValueError(f"{model['asset_id']} mesh {i}: {name} is not one row per vertex")
            arrays[f'{name}_{top}'] = values[used]
        arrays[f'faces_{top}'] = inverse.reshape(-1, 3).astype(faces.dtype)
        arrays[f'faces_{i}'] = faces[~mark]
        x['triangle_count'] = int((~mark).sum())
        copy = {**x, 'index': top, 'triangle_count': int(mark.sum()), 'vertex_count': len(used),
                'retail_parameters': {**(x.get('retail_parameters') or {}), 'zbias': ['1']}}
        model['meshes'].insert(model['meshes'].index(x) + 1, copy)
        moved += int(mark.sum())
        top += 1
    np.savez(path, **arrays)
    return moved


def later_wins(m, root):
    """Every face lying on an earlier mesh's face (its own model's, or an earlier model's in the manifest) moves to a
    depth-biased copy of its mesh. Returns how many faces moved."""
    models = []
    for model in m['models']:
        drawn, g = [x for x in model['meshes'] if takes_part(x)], None
        if drawn:
            with np.load(Path(root) / model['npz'], allow_pickle=False) as z:
                parts = [(z[f"vertices_{x['index']}"], z[f"faces_{x['index']}"]) for x in drawn]
            if any(len(f) for _, f in parts):
                g = _Model(drawn, parts)
        models.append(g)
    _across(models)
    return sum(_split(model, Path(root) / model['npz'], g.drawn, g.marks)
               for model, g in zip(m['models'], models) if g is not None and any(mark.any() for mark in g.marks))
