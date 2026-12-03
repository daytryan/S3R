"""Skate 1 materials and textures for the map preparer (Xbox 360 RW4 arenas; 24-byte material parameter records).

Every Skate 1 material parameter record carries the id of the texture it references, and each texture arena exports
its id in its TABLEOFCONTENTS; most textures carry no name, and baked lightmap pages' ids are not in their names.
Textures are keyed and bound by that id. Skate 1 also has no mesh descriptors (Skate 3's 0x00EB0023): the render
model lists each mesh with a subreference, which the arena's subreference table points at its material. Needs the
vendored vanilla_map_extraction tools on sys.path.
"""
import re, struct

import prepare_hawaiian_dream as prep
import retail_lightmap_uv as uv

TEXTURE_EXPORTS = 0x00EB000B  # TABLEOFCONTENTS
RENDER_MODEL = 0x00EB0001
MATERIAL = 0x00EB0005  # RENDERMATERIAL
SUBREF = 0x00800000  # high bits of a reference to the arena's subreference N
SUBREFERENCES = 0x00010007  # RW4 ArenaSectionSubreferences
_name_id = prep._texture_id  # kept before convert_s1 swaps texture_id in
_metadata = prep._material_metadata
GROUP_IDS = {}  # id(bound material group) -> {parameter: (texture id, last word)}, for the arena bind() saw last


def sections(data, kind):
    """(offset, size) of every TOC record of this type: count @0x20, table @0x30, 24-byte records, type at +20."""
    count, table = struct.unpack_from('>I', data, 0x20)[0], struct.unpack_from('>I', data, 0x30)[0]
    for i in range(count):
        offset, _, size, _, _, t = struct.unpack_from('>6I', data, table + i * 24)
        if t == kind:
            yield offset, size


def exported_ids(data):
    out = []
    for o, _ in sections(data, TEXTURE_EXPORTS):
        count, start = struct.unpack_from('>2I', data, o)
        for i in range(count):
            _, _, hi, lo, _, _ = struct.unpack_from('>6I', data, o + start + i * 24)
            out.append(hi << 32 | lo)
    return out


def texture_id(data, asset_id):
    ids = exported_ids(data)
    return f'0x{ids[0]:016x}' if len(ids) == 1 else _name_id(data, asset_id)


def material_ids(data):
    """Per material of the arena's table, {parameter: (the id its record carries, its last word)}: header (count,
    params, table), per material (param count, 0, offset), records (kind offset, value offset, id hi, id lo, 0, word).
    A lightmap's word is its channel of the layer page (monoLightmap_Dot: 0 R, 1 G, 2 B; the others are empty)."""
    (o, _), = sections(data, MATERIAL)
    count, _, table = struct.unpack_from('>3I', data, o)
    out = []
    for i in range(count):
        params, _, at = struct.unpack_from('>3I', data, o + table + i * 12)
        ids = {}
        for r in range(params):
            kind, _, hi, lo, _, word = struct.unpack_from('>6I', data, o + at + r * 24)
            ids.setdefault(data[o + kind:data.index(b'\0', o + kind)].decode('ascii'), (hi << 32 | lo, word))
        out.append(ids)
    return out


def subreferences(data):
    """The arena's subreference table, [(TOC record, byte offset in it)]: the section manifest (@0x34: type, count,
    offset of its list of section offsets, each from the manifest) holds the subreferences section (type, count, 3
    words, the records' offset)."""
    manifest = struct.unpack_from('>I', data, 0x34)[0]
    _, count, listing = struct.unpack_from('>3I', data, manifest)
    for i in range(count):
        at = manifest + struct.unpack_from('>I', data, manifest + listing + 4 * i)[0]
        kind, n = struct.unpack_from('>2I', data, at)
        if kind == SUBREFERENCES:
            records = struct.unpack_from('>I', data, at + 20)[0]
            return [struct.unpack_from('>2I', data, records + 8 * k) for k in range(n)]
    raise ValueError('the arena has no subreference section')


def material_slots(data):
    """{subreference: material index}: the subreferences that point at an entry of the RENDERMATERIAL table (12-byte
    entries from the offset in its header's third word). A render model names its meshes' materials this way, and
    the subreference order is not the table's."""
    count, toc = struct.unpack_from('>I', data, 0x20)[0], struct.unpack_from('>I', data, 0x30)[0]
    record, = (i for i in range(count) if struct.unpack_from('>I', data, toc + 24 * i + 20)[0] == MATERIAL)
    table = struct.unpack_from('>I', data, struct.unpack_from('>I', data, toc + 24 * record)[0] + 8)[0]
    return {n: (offset - table) // 12 for n, (r, offset) in enumerate(subreferences(data))
            if r == record and offset >= table and (offset - table) % 12 == 0}


def bind(data, groups, mesh_count, **_):
    """The preparer's _bind_material_groups_by_guid for Skate 1: (groups in mesh order, one binding per mesh)."""
    entries = {}  # mesh record -> material reference, over every render model in the arena
    for o, _ in sections(data, RENDER_MODEL):
        listing = struct.unpack_from('>I', data, o + 0x24)[0]
        for i in range(struct.unpack_from('>H', data, o + 0x30)[0]):
            record, ref = struct.unpack_from('>2I', data, o + listing + i * 8)
            if entries.setdefault(record, ref) != ref:
                raise ValueError(f'mesh record {record} has two materials')
    if len(entries) != mesh_count:
        raise ValueError(f'render models list {len(entries)} meshes, parsed {mesh_count}')
    ids = material_ids(data)
    if len(ids) != len(groups):
        raise ValueError(f'{len(ids)} materials in the table, {len(groups)} parsed')
    slots = material_slots(data)
    GROUP_IDS.clear()
    bound, bindings = [], []
    for _, ref in sorted(entries.items()):  # parsed meshes come in TOC order
        index = slots.get(ref & 0x7FFFFF, len(groups))
        if ref & ~0x7FFFFF != SUBREF or index >= len(groups):
            raise ValueError(f'mesh material reference 0x{ref:08X} with {len(groups)} materials')
        bound.append(groups[index])
        GROUP_IDS[id(groups[index])] = ids[index]
        bindings.append({'group_index': index, 'material_guid': 0, 'external_reference_guid': 0,
                         'material_handle': ref, 'strategy': 'render_model_subref'})
    return bound, bindings


# Skate 1 shader (AttribulatorMaterialName, 'model_<base>') -> the runtime's Skate 3 material (retail_material families).
# The lit world, trees and transparent surfaces as the Skate1Map mod's map drew them (the look the user signed off);
# the decal shaders, which the mod left out, as environment.decal: decalenvironment, the art layered over the base by
# its own UVs, as Skate 1 draws them. Prefixes: xgames / p01-p05 = X Games and park variants, stencil = alpha test.
SIMPLE = frozenset({'lightmap', 'specmap', 'specnormalmap', 'environmentmap', 'environmentsimplemap', 'd3s1n2uv3',
                    'detaillightmap', 'detailspeclightmap', 'detailnormallightmap', 'terrain', 'groundlayereddiffusemap',
                    'layeredlightmap', 'railmap', 'watermap', 'diffuseanimmap', 'diffuseanim2map', 'decalnormalmap'})
LAYERED_DECALS = frozenset({'decalground', 'decalspecmap', 'decalterrain', 'decallightmap', 'decalenvironmentmap',
                            'decalgroundlayereddiffuse', 'decal2ground', 'decaldetailspeclightmap',
                            'decal2environmentmap', 'decal2specmap'})
TRANSPARENT = frozenset({'transparentlightmap', 'spectransmap', 'specnormaltransmap', 'environmenttransmap', 'decalmap',
                         'decalincandescentmap', 'lightcone'})
INCANDESCENT = frozenset({'incandescent', 'transparentincandescent', 'glare', 'trafficlight_1', 'trafficlight_2',
                          'diffusevideo'})
# Overlays lying on the surface they cover (signs, posters): decal.vsh / decalincandescent.vsh draw them nearer the
# camera (Out.Pos.z -= 0.0001 * Out.Pos.z); retail_render.rs gives a 'zbias' material a depth bias for it.
OVERLAY_DECALS = frozenset({'decalmap', 'decalincandescentmap'})
HIDDEN = frozenset({'occlusion', 'default'})  # occluders and untextured placeholders: not drawn


def _base(shader):
    """('<base>', stencil) of a Skate 1 shader name."""
    s = (shader or '').lower()
    if s == 'default_default':
        return 'default', False
    if not s.startswith('model_'):
        raise ValueError(f'not a Skate 1 shader: {shader!r}')
    s = re.sub(r'^(xgames|p0[1-5])', '', s[6:])
    return s.removeprefix('stencil'), s.startswith('stencil')


def material_for(shader):
    """The Skate 3 shader a Skate 1 one draws as; None: not drawn."""
    base, _ = _base(shader)
    for names, material in ((HIDDEN, None), ({'tree'}, 'tree.default'), ({'diffuse'}, 'environmentsimple.diffuse'),
                            (LAYERED_DECALS, 'environment.decal'), (TRANSPARENT, 'environment.transparent'),
                            (INCANDESCENT, 'incandescent.default'), (SIMPLE, 'environmentsimple.default')):
        if base in names:
            return material
    raise ValueError(f'unmapped Skate 1 shader {shader!r}')


def decal_uvs(data, *, vertex_buffer_offset, vertex_count, vertex_stride, attributes):
    """The preparer's decode_decal_uvs for Skate 1, whose decal meshes hold the art's UVs in their third TEXCOORD (the
    second is the lightmap's) or, with two, draw it by the base UVs, tiling; Skate 3 keeps them in the first's zw."""
    texcoords = uv._texture_coordinates(attributes)
    if not texcoords:
        return None
    usage, _, attribute = texcoords[2] if len(texcoords) > 2 else texcoords[0]
    try:
        got = uv.decode_lightmap_uvs(data, vertex_buffer_offset=vertex_buffer_offset, vertex_count=vertex_count,
                                     vertex_stride=vertex_stride, attributes=[attribute, attribute])  # reads the 2nd
    except ValueError as error:
        if 'non-finite' not in str(error):
            raise
        return None  # not UVs: some world meshes' third TEXCOORD holds other data (no decal mesh's does)
    return uv.DecalUvDecode(got.values, got.format_code, got.offset, usage)


def finish(m):
    """Manifest edits after prepare: meshes material_for does not draw leave (the map writer reads meshes by index), and
    so do the LowLOD copies (Skate 1 streams both levels; the runtime has no LOD switch, and every LowLOD footprint has
    HighLOD geometry over it); decals tile (environment.decal_tileable: not clamped), as every decal sampler in
    render.big's .fxml effects wraps (BilinearAniso8FilteredWrap); a decal mesh without UVs keeps its base only."""
    for model in m['models']:
        model['meshes'] = [mesh for mesh in model['meshes']
                           if mesh.get('shader_name') and not mesh.get('name', '').endswith('LowLOD')]
        for mesh in model['meshes']:
            if mesh['shader_name'] != 'environment.decal':
                continue
            if mesh.get('decal_uv') is None:
                mesh['retail_texture_ids'].pop('decal', None)
                mesh['shader_name'] = 'environmentsimple.default'
            else:
                mesh['shader_name'] = 'environment.decal_tileable'
    # The map writer writes every texture listed: keep those a remaining mesh draws with.
    used = {t for model in m['models'] for mesh in model['meshes']
            for t in (mesh.get('texture_id'), *(mesh.get('retail_texture_ids') or {}).values())}
    m['textures'] = {name: entry for name, entry in m['textures'].items() if name in used}


def material_metadata(groups, index):
    """The preparer's _material_metadata for the Skate 3 shader material_for gives (so its alpha rules apply), each
    texture role bound by the id its parameter carries; retail_parameters keep the Skate 1 shader name."""
    group = groups[index] if index < len(groups) else {}
    original = (group.get('AttribulatorMaterialName') or [None])[0]
    shader = material_for(original)
    meta = _metadata([{**group, 'AttribulatorMaterialName': [shader] if shader else []}], 0)
    meta['retail_parameters']['AttribulatorMaterialName'] = [original]
    base, stencil = _base(original)
    if stencil and not meta['alpha_mode']:
        meta['alpha_mode'] = 1
    if base == 'transparentlightmap' and not stencil:  # render.big transparentlightmap.fxml: alpha tested, not blended
        meta['alpha_mode'] = 1
    ids = GROUP_IDS.get(id(group), {})
    for role, (guid, _) in ids.items():
        if role in prep.RETAIL_TEXTURE_CHANNELS and guid:
            meta['retail_texture_ids'][role] = f'0x{guid:016x}'
    if 'lightmap' in ids:  # retail_render.rs: the runtime picks this channel and applies Skate 1's colour ramp
        meta['retail_parameters']['lightmap_channel'] = [str(ids['lightmap'][1])]
    if base in OVERLAY_DECALS:
        meta['retail_parameters']['zbias'] = ['1']
    if meta['texture_channel'] in meta['retail_texture_ids']:
        meta['texture_id'] = meta['retail_texture_ids'][meta['texture_channel']]
    return meta
