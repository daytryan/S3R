"""Skate 1's world stream (<name>.xst + <name>.xsf): ATOC/SFIL version 2.

The table is Skate 3's version 3 layout (24-byte header, 64-byte records, the same asset type codes). The stream is one
file holding every streaming cell's copy of its assets (BAM.xsf: 37,130 copies of 7,331 assets), each a RefPack blob
behind a 128-byte header (id, stored size, header size, stride)."""
import bisect, mmap, struct, sys
from pathlib import Path

_REPO = Path(__file__).resolve().parents[3]
sys.path[:0] = [str(_REPO), str(_REPO/'tools/vendor/university/tools/vanilla_map_extraction/tools')]
from skate3_streams import ATOC_HEADER_SIZE, ATOC_RECORD_SIZE, AssetRecord, StreamAsset, StreamFormatError
from tools.owned_game.refpack import decompress


def read_atoc_v2(path):
    source = Path(path)
    data = source.read_bytes()
    if data[:4] != b'ATOC' or len(data) < ATOC_HEADER_SIZE or struct.unpack_from('>I', data, 4)[0] != 2:
        raise StreamFormatError(f'{source} is not a version 2 ATOC table')
    count = struct.unpack_from('>I', data, 16)[0]
    if ATOC_HEADER_SIZE + count * ATOC_RECORD_SIZE != len(data):
        raise StreamFormatError(f'{source} has {len(data)} bytes; expected {ATOC_HEADER_SIZE + count * ATOC_RECORD_SIZE}')
    records = []
    for at in range(ATOC_HEADER_SIZE, len(data), ATOC_RECORD_SIZE):
        raw = data[at:at + ATOC_RECORD_SIZE]
        asset_id, processor, total, header, alignment = struct.unpack_from('>QIIII', raw, 0)
        gpu, kind = struct.unpack_from('>II', raw, 32)
        records.append(AssetRecord(asset_id, processor, total, header, alignment, gpu, kind, raw))
    return records


def _copies(m, path):
    """(offset, asset id, stored size, header size) of every copy in an SFIL stream, in file order."""
    if m[:4] != b'SFIL':
        raise StreamFormatError(f'{path} is not an SFIL stream')
    cursor = struct.unpack_from('>I', m, 16)[0]
    while cursor + 24 <= len(m):
        asset_id, stored, header, stride = struct.unpack_from('>QIII', m, cursor)
        if asset_id == 0:
            if any(m[cursor:]):
                raise StreamFormatError(f'{path}: data after padding at 0x{cursor:X}')
            return
        if stride < max(header + stored, 24) or cursor + stride > len(m):
            raise StreamFormatError(f'SFIL asset 0x{asset_id:016X} in {path} has invalid stride 0x{stride:X}')
        yield cursor, asset_id, stored, header
        cursor += stride


def low_detail_assets(stream_dir, name):
    """Ids of the assets only the far, low-detail cells hold: <name>.xsm (CMAP) gives each collection's span of the
    stream, <name>.xss (CSPA) lists the streaming cells with their detail level at +8 (BAM: 216 cells at 0 and 213 at 1,
    one of each per 200 m square that has two). The game draws a square's low cell or its high one, never both."""
    root = Path(stream_dir)
    cmap, cspa = (root/f'{name}.xsm').read_bytes(), (root/f'{name}.xss').read_bytes()
    collections, cells = struct.unpack_from('>I', cmap, 16)[0], struct.unpack_from('>I', cspa, 16)[0]
    if cmap[:4] != b'CMAP' or len(cmap) < 32 + 40*collections or cspa[:4] != b'CSPA' or len(cspa) != 24 + 80*cells:
        raise StreamFormatError(f'{root/name}: collection map and cell table do not fit their counts')
    span = {}
    for at in range(32, 32 + 40*collections, 40):
        collection, _, offset, size = struct.unpack_from('>QQII', cmap, at)
        span[collection] = (offset, offset + size)
    low = sorted(span[struct.unpack_from('>Q', cspa, at)[0]] for at in range(24, len(cspa), 80) if cspa[at + 8])
    starts = [start for start, _ in low]
    inside, outside = set(), set()
    path = root/f'{name}.xsf'
    with open(path, 'rb') as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
        for cursor, asset_id, _, _ in _copies(m, path):
            k = bisect.bisect_right(starts, cursor) - 1
            (inside if k >= 0 and cursor < low[k][1] else outside).add(asset_id)
    return inside - outside


def load_stream(stream_dir, name):
    """Every asset of the table once, decompressed, in table order. Later cell copies must match the first."""
    root = Path(stream_dir)
    records = read_atoc_v2(root/f'{name}.xst')
    by_id = {r.asset_id: r for r in records}
    found, first = {}, {}
    path = root/f'{name}.xsf'
    with open(path, 'rb') as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as m:
        for cursor, asset_id, stored, header in _copies(m, path):
            record = by_id.get(asset_id)
            if record is None:
                raise StreamFormatError(f'SFIL asset 0x{asset_id:016X} is absent from its ATOC')
            payload = m[cursor + header:cursor + header + stored]
            if asset_id in first:
                if payload != first[asset_id]:
                    raise StreamFormatError(f'asset 0x{asset_id:016X} has conflicting copies in {path}')
            else:
                first[asset_id] = payload
                found[asset_id] = StreamAsset(record, path, cursor, stored, decompress(payload, record.total_size))
    missing = set(by_id) - set(found)
    if missing:
        raise StreamFormatError(f'{len(missing)} ATOC assets missing from {path}, first 0x{min(missing):016X}')
    return [found[r.asset_id] for r in records]
