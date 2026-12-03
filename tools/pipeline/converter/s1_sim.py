"""Skate 1's world collision (RW ClusteredMesh 0x00080006, an older layout) rewritten into Skate 3's, and its grind splines.

Traced in s1.bin (image base 0x82000000):
- 830838A0: the 0x80006 object descriptor; 82B24898 GetSize reads +0x4C, 82B248A0 the bbox via the KD tree at +0x30.
- 82B248C0: cluster = mesh + (cluster table at +0x34)[i]; cluster parameters from +0x48 (granularity).
- 82B24148 / 82B24208 / 82B243C0 vertex fetch: compression byte at cluster +0xA. 0 = float4 at +0x10, 2 = int32 x3 at
  +0x10, 1 = int32 base at +0x10 plus 16-bit deltas at +0x1C, zero-extended (vmrghh with a zero vector) then added.
- 82B24C78 unit size / 82B24D18 unit read: units at cluster + (u16 +4 + 1) * 16; flags & 0xF type, 0x20 edge codes,
  0x40 group id (byte width at mesh +0x57), 0x80 surface id (width at +0x58), ids low byte first.
Compared with tu3.bin: descriptor 82FD56B8, unit read 82AC8A68 (widths at +0x3E/+0x3F, compression at cluster +0xC,
same zero-extended deltas at 82AC8C28). KD-tree leaves are (cluster << 16 | unit byte offset) in both games.
Field table: .superpowers/sdd/plan-a-city/s1-sim-notes.md.

Grind splines: Skate 3's decode_grind_splines reads all 356 of Skate 1's 0xEB0004 sections unchanged."""
import struct, sys
from pathlib import Path

_REPO = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(_REPO), str(_REPO/'tools/vendor/university/tools/vanilla_map_extraction/tools')]
from build_retail_collision_archive import collision_sections
from retail_collision_mesh import decode_clustered_mesh
from retail_grind_splines import decode_grind_splines as decode_s1_grind_splines  # noqa: F401 (reads Skate 1 as is)

HEADER = 96


def _require(condition, message):
    if not condition:
        raise ValueError(f'Skate 1 collision mesh: {message}')


def _cluster(s, start, end):
    """One Skate 1 cluster as a Skate 3 one: u16 total size inserted at +8. 16-bit clusters with a delta >= 0x8000 go
    to 32-bit, so readers that take the deltas signed (retail_collision_mesh.py) agree with the unsigned retail ones."""
    _require(start + 16 <= end, 'cluster header beyond its span')
    units, unit_bytes, unit_start, normal_start = struct.unpack_from('>4H', s, start)
    count, normals, compression = s[start + 8:start + 11]
    vertex_end = start + 16 + unit_start*16
    _require(normals == 0 and normal_start == unit_start and vertex_end + unit_bytes <= end, 'invalid cluster spans')
    vertices = s[start + 16:vertex_end]
    if compression == 1:
        _require(12 + count*6 <= len(vertices), 'cluster vertices overrun the unit stream')
        base = struct.unpack_from('>3i', vertices)
        deltas = struct.unpack_from(f'>{3*count}H', vertices, 12)
        if max(deltas, default=0) >= 0x8000:
            compression = 2
            vertices = struct.pack(f'>{3*count}i', *(base[k % 3] + d for k, d in enumerate(deltas)))
            unit_start = normal_start = -(-len(vertices)//16)
            vertices = vertices.ljust(unit_start*16, b'\0')
    size = -(-(16 + len(vertices) + unit_bytes)//16)*16
    _require(size <= 0xFFFF, 'cluster too large for Skate 3')
    out = struct.pack('>5H3B3x', units, unit_bytes, unit_start, normal_start, size, count, normals, compression)
    return (out + vertices + s[vertex_end:vertex_end + unit_bytes]).ljust(size, b'\0'), unit_bytes


def s1_to_s3_clustered_mesh(section):
    """One Skate 1 ClusteredMesh section as a Skate 3 one (same KD tree, units and ids) that retail_collision_mesh,
    collision_native.rs and the engine's RWCM reader read unchanged."""
    s = bytes(section)
    _require(len(s) >= HEADER + 48, 'too small')
    arena_offset = struct.unpack_from('>I', s, 0x30)[0] - HEADER  # pointers are arena offsets; the KD tree follows the header
    table = struct.unpack_from('>I', s, 0x34)[0] - arena_offset
    count, max_clusters, units, max_units = struct.unpack_from('>4I', s, 0x38)
    size = struct.unpack_from('>I', s, 0x4C)[0]
    branches = struct.unpack_from('>I', s, 0x64)[0]
    _require(HEADER + 48 + branches*32 <= table and table + 4*count <= size <= len(s) and count, 'invalid header')
    offsets = list(struct.unpack_from(f'>{count}I', s, table)) + [size]
    _require(all(a < b for a, b in zip(offsets, offsets[1:])) and offsets[0] >= table + 4*count, 'invalid cluster table')
    clusters = [_cluster(s, a, b) for a, b in zip(offsets, offsets[1:])]
    kd = bytearray(s[HEADER:table])
    struct.pack_into('>I', kd, 0, HEADER + 48 if branches else 0)
    first = -(-(table + 4*count)//16)*16
    starts = [first]
    for data, _ in clusters:
        starts.append(starts[-1] + len(data))
    header = bytearray(s[:HEADER])
    header[0x20:] = bytes(HEADER - 0x20)
    struct.pack_into('>I', header, 0x24, max(b for _, b in clusters).bit_length() + 1 + count.bit_length())  # as Skate 3's
    header[0x28:0x2C] = s[0x28:0x2C]
    struct.pack_into('>2I4s2s2s4I', header, 0x30, HEADER, table, s[0x48:0x4C], s[0x50:0x52], s[0x57:0x59],
                     count, max_clusters, units, max_units)
    struct.pack_into('>I4xII', header, 0x50, starts[-1], 0x80000000, count.bit_length())
    return (bytes(header) + kd + struct.pack(f'>{count}I', *starts[:-1])).ljust(first, b'\0') + b''.join(
        data for data, _ in clusters)


def decode_s1_clustered_mesh(section):
    """One Skate 1 ClusteredMesh section as retail_collision_mesh's ClusteredMesh (its triangles, surface and group ids;
    compression_counts are the rewrite's)."""
    return decode_clustered_mesh(s1_to_s3_clustered_mesh(section))


def decode_s1_arena_collision(arena):
    """Every ClusteredMesh of one Skate 1 RW4 arena, in section order."""
    return [decode_s1_clustered_mesh(section) for section in collision_sections(arena)]


def s3_arena(arena):
    """A Skate 3 RW4xb2 arena holding one Skate 1 arena's collision (rewritten) and grind splines (as they are), the
    two things the preparer and build_archive read from a simulation asset; None when it has neither. Sections sit on
    16-byte boundaries behind a 0x40-byte header (TOC count @0x20, table @0x30, 24-byte records)."""
    count, table = struct.unpack_from('>I', arena, 0x20)[0], struct.unpack_from('>I', arena, 0x30)[0]
    kept = []
    for i in range(count):
        offset, _, size, _, _, kind = struct.unpack_from('>6I', arena, table + 24*i)
        if kind == 0x00080006:
            kept.append((kind, s1_to_s3_clustered_mesh(arena[offset:offset + size])))
        elif kind == 0x00EB0004:
            kept.append((kind, bytes(arena[offset:offset + size])))
    if not kept:
        return None
    out = bytearray(b'\x89RW4xb2'.ljust(0x40, b'\0'))
    records = []
    for kind, data in kept:
        records.append(struct.pack('>6I', len(out), 0, len(data), 0, 0, kind))
        out += data.ljust(-(-len(data)//16)*16, b'\0')
    struct.pack_into('>I', out, 0x20, len(records))
    struct.pack_into('>I', out, 0x30, len(out))
    return bytes(out + b''.join(records))
