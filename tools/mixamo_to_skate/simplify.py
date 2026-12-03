"""Fewer triangles over the same vertices: the lighter online copy of an imported character (user 11-07)."""
import numpy as np


def simplify(positions, triangles, target, joints=None, weights=None):
    """Triangles reduced toward `target` by collapsing vertices onto a neighbour.

    A collapse moves one vertex onto a neighbour, so every kept vertex keeps its own attributes (UVs, normals, skin).
    Vertices at one position (UV seams, hard edges, material boundaries) move together and only along their seam; open
    and non-manifold edges never move; a collapse that would flip or flatten a triangle waits. Each pass takes the
    cheapest collapses (quadric error, plus how much the skin weights differ) whose neighbourhoods don't touch.
    Returns (triangles, kept): the new corners, and which input triangle each one is.
    """
    positions = np.asarray(positions, dtype=np.float64)
    tri = np.asarray(triangles, dtype=np.int64).reshape(-1, 3).copy()
    points, pos_of = np.unique(positions, axis=0, return_inverse=True)
    pos_of = pos_of.reshape(-1)
    n, wedges = len(points), len(positions)
    pt = pos_of[tri]
    alive = _whole(pt)
    q, area = _quadrics(points, pt[alive], n)
    # Each triangle's own first facing: a collapse may turn it only so far from that, so turns can't add up to an
    # edge-on sliver over many passes.
    a, b, c = points[pt[:, 0]], points[pt[:, 1]], points[pt[:, 2]]
    facing = np.cross(b - a, c - a)
    facing /= np.maximum(np.linalg.norm(facing, axis=1), 1e-300)[:, None]
    skin = None
    if joints is not None and weights is not None:
        _, first = np.unique(pos_of, return_index=True)
        skin = (np.asarray(joints)[first], np.asarray(weights, dtype=np.float64)[first])
    # Collapses that failed their checks: skipped, so the next cheapest is tried; forgotten once nothing else can go.
    blocked, retried = np.zeros(0, np.int64), False
    for _ in range(1000):
        count = int(alive.sum())
        if count <= target:
            break
        chosen, failed = _pass(points, tri[alive], pt[alive], facing[alive], q, area, skin, n, wedges,
                               (count - target + 1) // 2, blocked)
        if len(failed):
            blocked = np.union1d(blocked, failed)
        if chosen is None:
            if len(blocked) and not retried:
                blocked, retried = np.zeros(0, np.int64), True
                continue
            break
        retried = False
        u, v, wedge_from, wedge_to = chosen
        remap = np.arange(wedges)
        remap[wedge_from] = wedge_to
        moved = np.arange(n)
        moved[u] = v
        live = np.flatnonzero(alive)
        tri[live] = remap[tri[live]]
        pt[live] = moved[pt[live]]
        alive[live] = _whole(pt[live])
        q[v] += q[u]
        area[v] += area[u]
    kept = np.flatnonzero(alive)
    return tri[kept], kept


def _whole(pt):
    return (pt[:, 0] != pt[:, 1]) & (pt[:, 1] != pt[:, 2]) & (pt[:, 2] != pt[:, 0])


def _quadrics(points, pt, n):
    """Each position's error quadric (the 10 upper terms of the area-weighted planes around it) and a third of the
    area of the triangles around it."""
    a, b, c = points[pt[:, 0]], points[pt[:, 1]], points[pt[:, 2]]
    normal = np.cross(b - a, c - a)
    double = np.linalg.norm(normal, axis=1)
    unit = normal / np.maximum(double, 1e-300)[:, None]
    plane = np.concatenate([unit, -(unit * a).sum(1, keepdims=True)], 1)
    i, j = np.triu_indices(4)
    terms = plane[:, i] * plane[:, j] * (double / 2)[:, None]
    q, area = np.zeros((n, 10)), np.zeros(n)
    for k in range(3):
        for column in range(10):
            q[:, column] += np.bincount(pt[:, k], weights=terms[:, column], minlength=n)
        area += np.bincount(pt[:, k], weights=double / 6, minlength=n)
    return q, area


def _error(q, u, p):
    x, y, z = p[:, 0], p[:, 1], p[:, 2]
    g = lambda k: q[u, k]
    return (g(0)*x*x + 2*g(1)*x*y + 2*g(2)*x*z + 2*g(3)*x + g(4)*y*y + 2*g(5)*y*z + 2*g(6)*y
            + g(7)*z*z + 2*g(8)*z + g(9))


def _skin_difference(skin, u, v):
    """0 for the same skin weights, 1 for nothing in common (half the L1 distance of normalised weights)."""
    joints, weights = skin
    same = joints[u][:, :, None] == joints[v][:, None, :]
    shared = (np.minimum(weights[u][:, :, None], weights[v][:, None, :]) * same).sum((1, 2))
    return np.clip(1 - shared, 0, 1)


def _ragged(starts, lengths):
    """For each i, the indices starts[i] .. starts[i]+lengths[i]-1, flattened, with the i each came from."""
    owner = np.repeat(np.arange(len(lengths)), lengths)
    first = np.repeat(np.cumsum(lengths) - lengths, lengths)
    return owner, np.repeat(starts, lengths) + np.arange(int(lengths.sum())) - first


def _contains(sorted_keys, keys):
    if not len(sorted_keys):
        return np.zeros(len(keys), bool)
    at = np.minimum(np.searchsorted(sorted_keys, keys), len(sorted_keys) - 1)
    return sorted_keys[at] == keys


def _pass(points, lt, lp, facing, q, area, skin, n, wedges, wanted, blocked):
    """One round of collapses over the live triangles (`lt` wedges, `lp` positions, `facing` their first unit normals):
    ((u, v, wedge_from, wedge_to) or None, the u*n+v keys that failed their checks)."""
    nothing = np.zeros(0, np.int64)
    # Each corner's edge to the next corner, grouped by edge.
    a, b = lp.ravel(), np.roll(lp, -1, axis=1).ravel()
    key = np.minimum(a, b) * n + np.maximum(a, b)
    order = np.argsort(key, kind='stable')
    sorted_key = key[order]
    start = np.flatnonzero(np.r_[True, sorted_key[1:] != sorted_key[:-1]])
    uses = np.diff(np.r_[start, len(sorted_key)])
    low, high = sorted_key[start] // n, sorted_key[start] % n
    locked = np.zeros(n, bool)
    locked[low[uses != 2]] = True
    locked[high[uses != 2]] = True
    pairs = np.unique(lp.ravel() * wedges + lt.ravel())
    per_position = np.bincount(pairs // wedges, minlength=n)
    locked |= per_position >= 3
    # Directed candidates u -> v over interior edges, with the edge's two triangles (corner records t*3+k).
    inner = np.flatnonzero(uses == 2)
    r1, r2 = order[start[inner]], order[start[inner] + 1]
    u = np.concatenate([low[inner], high[inner]])
    v = np.concatenate([high[inner], low[inner]])
    r1, r2 = np.concatenate([r1, r1]), np.concatenate([r2, r2])
    free = ~locked[u] & ~_contains(blocked, u * n + v)
    u, v, r1, r2 = u[free], v[free], r1[free], r2[free]
    if not len(u):
        return None, nothing

    def wedge_at(record, position):
        t, k = record // 3, record % 3
        return np.where(lp[t, k] == position, lt[t, k], lt[t, (k + 1) % 3])
    au1, au2, bv1, bv2 = wedge_at(r1, u), wedge_at(r2, u), wedge_at(r1, v), wedge_at(r2, v)
    # A lone wedge goes where both sides of the edge agree; a seam's two go along the seam, each to its own side.
    seam = np.where(per_position[u] == 1, bv1 == bv2, au1 != au2)
    u, v, au1, au2, bv1, bv2 = (x[seam] for x in (u, v, au1, au2, bv1, bv2))
    if not len(u):
        return None, nothing
    span = ((points[u] - points[v]) ** 2).sum(1)
    cost = np.maximum(_error(q, u, points[v]), 0) + 1e-3 * area[u] * span
    if skin is not None:
        cost += area[u] * span * _skin_difference(skin, u, v)
    # The cheapest per vertex, then the cheaper half of those, so a pass keeps close to cheapest-first.
    order = np.lexsort((cost, u))
    head = order[np.r_[True, u[order][1:] != u[order][:-1]]]
    u, v, au1, au2, bv1, bv2, cost = (x[head] for x in (u, v, au1, au2, bv1, bv2, cost))
    cheap = cost <= np.quantile(cost, .5)
    u, v, au1, au2, bv1, bv2, cost = (x[cheap] for x in (u, v, au1, au2, bv1, bv2, cost))
    # Collapses whose neighbourhoods (u and its neighbours) don't touch go together. Among the cheaper half a random
    # order picks them: by cost, a smooth surface has few local cheapest and a pass took a few dozen.
    source = np.concatenate([low, high])
    target = np.concatenate([high, low])
    arranged = np.argsort(source, kind='stable')
    source, target = source[arranged], target[arranged]
    degree = np.bincount(source, minlength=n)
    offset = np.r_[0, np.cumsum(degree)][:-1]
    rank = np.random.default_rng(len(u)).permutation(len(u))
    owner, index = _ragged(offset[u], degree[u])
    neighbour = target[index]
    claim = np.full(n, np.iinfo(np.int64).max)
    np.minimum.at(claim, neighbour, rank[owner])
    np.minimum.at(claim, u, rank)
    clash = np.bincount(owner, weights=claim[neighbour] != rank[owner], minlength=len(u)) > 0
    winner = (claim[u] == rank) & ~clash
    u, v, au1, au2, bv1, bv2, cost = (x[winner] for x in (u, v, au1, au2, bv1, bv2, cost))
    if not len(u):
        return None, nothing
    # Only the chosen are checked further: the surface stays whole (u and v share exactly the edge's two neighbours)
    # and no triangle that stays turns over, turns far from how it first faced, or goes thin.
    adjacency = np.sort(source * n + target)
    owner, index = _ragged(offset[u], degree[u])
    common = np.bincount(owner, weights=_contains(adjacency, v[owner] * n + target[index]), minlength=len(u))
    corner = lp.ravel()
    by_position = np.argsort(corner, kind='stable')
    corners = np.bincount(corner, minlength=n)
    corner_offset = np.r_[0, np.cumsum(corners)][:-1]
    owner, index = _ragged(corner_offset[u], corners[u])
    record = by_position[index]
    t, k = record // 3, record % 3
    around = lp[t]
    stays = ~(around == v[owner][:, None]).any(1)
    before = points[around]
    after = before.copy()
    after[np.arange(len(k)), k] = points[v[owner]]
    old = np.cross(before[:, 1] - before[:, 0], before[:, 2] - before[:, 0])
    new = np.cross(after[:, 1] - after[:, 0], after[:, 2] - after[:, 0])
    old_size, new_size = np.linalg.norm(old, axis=1), np.linalg.norm(new, axis=1)
    longest = np.max([((after[:, i] - after[:, (i + 1) % 3]) ** 2).sum(1) for i in range(3)], axis=0)
    longest_before = np.max([((before[:, i] - before[:, (i + 1) % 3]) ** 2).sum(1) for i in range(3)], axis=0)
    shape = new_size / np.maximum(longest, 1e-300)
    shape_before = old_size / np.maximum(longest_before, 1e-300)
    first_facing = facing[t]
    upright = (np.where(old_size > 0, (old * new).sum(1) > .2 * old_size * new_size, True)
               & np.where(np.abs(first_facing).sum(1) > 0, (first_facing * new).sum(1) > .3 * new_size, True)
               & (new_size > 0))
    thin = (shape < .02) & (shape < shape_before)
    broken = np.bincount(owner, weights=stays & (~upright | thin), minlength=len(u)) > 0
    usable = (common == 2) & ~broken
    failed = (u * n + v)[~usable]
    u, v, au1, au2, bv1, bv2, cost = (x[usable] for x in (u, v, au1, au2, bv1, bv2, cost))
    if not len(u):
        return None, failed
    pick = np.argsort(cost, kind='stable')[:max(wanted, 1)]
    u, v, au1, au2, bv1, bv2 = (x[pick] for x in (u, v, au1, au2, bv1, bv2))
    return (u, v, np.concatenate([au1, au2]), np.concatenate([bv1, bv2])), failed
