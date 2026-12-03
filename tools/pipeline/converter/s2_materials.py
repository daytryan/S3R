"""Skate 2 materials and lightmaps for the map preparer (Xbox 360 RW4 arenas from the Skate 2 disc and its DLC).

Materials name their textures by the GUID each texture arena exports (0x00EB000B), and several lightmap pages share
one name, so textures are bound by GUID, as convert_ps3 does for the RPCS3 mod's PS3 copy of the same data.

Skate 2 lights by layer pages: up to three greyscale lightmaps per page (R, G, B; the material's lightmap record picks
one by the u16 at +6 & 3, 3 = their mean: i_monoLightmap_Dot) times a chromaticity page. The runtime's Skate 2 path
reads one page holding sqrt(3 L^2 C) (retail_world.wgsl; old_room.bake), which finish() bakes per (layer page, layer,
chromaticity page). Needs the vendored vanilla_map_extraction tools, tools/pipeline/skate2port and the repo on
sys.path.
"""
import hashlib, struct
from pathlib import Path

import numpy as np

import prepare_hawaiian_dream as prep
import rx2_parser
from old_room import SELECT, bake
from tools.asset_pipeline.backdrop import texture_groups
from tools.asset_pipeline.retail_material import TERRAIN_CHANNELS, TERRAIN_SCALARS, terrain_scalar

TEXTURE_EXPORTS = 0x00EB000B  # TABLEOFCONTENTS
MATERIAL = 0x00EB0005  # RENDERMATERIAL: 32-byte parameter records, each material opened by its 'Name'
GUID_TEXTURE = {}  # exported texture GUID -> manifest texture id
UNIQUE_TEXTURE = {}  # asset id -> texture id, for one name carried by different pixels
PENDING = []  # texture assets loaded and not yet indexed
GROUP_GUIDS = {}  # id(bound material group) -> {role: texture GUID}, for the arena bind() saw last
GROUP_LAYER = {}  # id(bound material group) -> its lightmap layer (0-3), or None
_texture_id = prep._texture_id
_bind = prep._bind_material_groups_by_guid
_metadata = prep._material_metadata


def table(data):
    parsed = rx2_parser.RX2File(data)
    parsed.parse()
    return parsed


def exported_guids(data):
    guids = []
    for entry in table(data).entries:
        if entry.type_id == TEXTURE_EXPORTS:
            count, start = struct.unpack_from('>2I', data, entry.f0)
            for i in range(count):
                _, _, hi, lo, _, _ = struct.unpack_from('>6I', data, entry.f0 + start + i * 24)
                guids.append(hi << 32 | lo)
    return guids


def remember(assets):
    """The district loader's texture assets; indexed together at the first texture_id (every stream loads first)."""
    PENDING.extend(a for a in assets if a.record.asset_type == 0x1000)


def _index():
    pending = PENDING[:]
    PENDING.clear()  # texture_id below must not index again
    by_name = {}
    for asset in pending:
        by_name.setdefault(_texture_id(asset.data, asset.record.asset_id), {}).setdefault(
            hashlib.sha256(asset.data).digest(), []).append(asset.record.asset_id)
    for name, versions in by_name.items():
        if len(versions) > 1:  # same name, different pixels: keep each one addressable
            for ids in versions.values():
                for aid in ids:
                    UNIQUE_TEXTURE[aid] = f'{name}_{ids[0]:016x}'
    for asset in pending:
        for guid in exported_guids(asset.data):
            GUID_TEXTURE[guid] = texture_id(asset.data, asset.record.asset_id)
    shared = sum(len(v) > 1 for v in by_name.values())
    print(f'indexed {len(GUID_TEXTURE)} texture GUIDs; {shared} names shared by different textures', flush=True)


def texture_id(data, asset_id):
    if PENDING:
        _index()
    return UNIQUE_TEXTURE.get(asset_id) or _texture_id(data, asset_id)


def lightmap_layers(data, parsed):
    """Per material (texture_groups' order), the layer its lightmap record selects, or None without a lightmap."""
    out = []
    for section in parsed.entries:
        if section.type_id != MATERIAL:
            continue
        o = section.f0
        h = struct.unpack_from('>8I', data, o)
        for j in range(h[1]):
            at = o + h[3] + j * 32
            name = o + struct.unpack_from('>I', data, at)[0]
            kind = data[name:data.index(b'\0', name)]
            if kind == b'Name':
                out.append(None)
            elif kind == b'lightmap' and out:
                out[-1] = struct.unpack_from('>H', data, at + 6)[0] & 3
    return out


def bind(data, groups, mesh_count, **kw):
    bound, bindings = _bind(data, groups, mesh_count, **kw)
    GROUP_GUIDS.clear()
    GROUP_LAYER.clear()
    parsed = table(data)
    channels = texture_groups(data, parsed, prep.RETAIL_TEXTURE_CHANNELS + TERRAIN_CHANNELS)
    layers = lightmap_layers(data, parsed)
    for group, binding in zip(bound, bindings):
        GROUP_GUIDS[id(group)] = channels[binding['group_index']]
        GROUP_LAYER[id(group)] = layers[binding['group_index']]
    return bound, bindings


def material_metadata(groups, index):
    """convert_ps3's rules: textures by GUID, terrain scalars from their GUIDs; plus the lightmap layer for finish()."""
    meta = _metadata(groups, index)
    group = groups[index] if index < len(groups) else None
    guids = GROUP_GUIDS.get(id(group)) if group is not None else None
    for role, guid in (guids or {}).items():
        if role in TERRAIN_SCALARS:
            meta['retail_parameters'][role] = [terrain_scalar(guid)]
        elif guid in GUID_TEXTURE:
            meta['retail_texture_ids'][role] = GUID_TEXTURE[guid]
    channel = meta['texture_channel']
    if guids and guids.get(channel) in GUID_TEXTURE:
        meta['texture_id'] = GUID_TEXTURE[guids[channel]]
    layer = GROUP_LAYER.get(id(group)) if group is not None else None
    if layer is not None:
        meta['retail_parameters']['lightmap_layer'] = [str(layer)]  # finish() bakes it and removes it
    return meta


def pixels(root, entry):
    return (root / entry['rgba']).read_bytes()


def finish(m, root):
    """Bake every mesh's (layer page, layer, chromaticity page) into the one page the runtime reads, then keep only the
    textures a mesh still draws with (the map writer writes every texture listed). A layer page without its
    chromaticity page keeps its layer alone (C = 1/3: page = L)."""
    textures, baked, out = m['textures'], {}, Path('textures') / 'baked'
    (root / out).mkdir(parents=True, exist_ok=True)
    counts = {'baked meshes': 0, 'no chromaticity': 0, 'no layer': 0}
    for model in m['models']:
        for mesh in model['meshes']:
            ids = mesh.get('retail_texture_ids') or {}
            layer = ((mesh.get('retail_parameters') or {}).pop('lightmap_layer', None) or [None])[0]
            chroma = ids.pop('chromaticity', None)  # the runtime never samples it: baked in below
            page = ids.get('lightmap')
            if page not in textures:
                continue
            if layer is None:
                counts['no layer'] += 1
                continue
            chroma = chroma if chroma in textures else None
            counts['no chromaticity'] += chroma is None
            key = (page, int(layer), chroma)
            if key not in baked:
                name = f'{page}_L{layer}' + (f'_{hashlib.sha1(chroma.encode()).hexdigest()[:12]}' if chroma else '')
                e = textures[page]
                if chroma:
                    c = textures[chroma]
                    rgba = bake(pixels(root, e), e['width'], e['height'], pixels(root, c), c['width'], c['height'],
                                int(layer))
                else:
                    rgba = bake(pixels(root, e), e['width'], e['height'], b'\x55\x55\x55\xff', 1, 1, int(layer))
                path = out / f'{len(baked):06d}.rgba'
                (root / path).write_bytes(rgba)
                textures[name] = {**e, 'rgba': str(path), 'cube_faces': 1, 'baked_from': [page, chroma]}
                baked[key] = name
            ids['lightmap'] = baked[key]
            counts['baked meshes'] += 1
    used = {t for model in m['models'] for mesh in model['meshes']
            for t in (mesh.get('texture_id'), *(mesh.get('retail_texture_ids') or {}).values())}
    m['textures'] = {name: entry for name, entry in textures.items() if name in used}
    print(f'lightmaps baked: {len(baked)} pages; {counts}', flush=True)
    return counts
