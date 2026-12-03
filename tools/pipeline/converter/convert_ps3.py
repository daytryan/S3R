"""Convert a Skate 3 PS3 district stream (e.g. the RPCS3 New San Van mod) into a Skate3Rust .skate map.

Runs the engine's own Xbox map pipeline (prepare -> collision archive -> map writer ->
game load check) with the PS3 readers patched in:
  * .pst/.psf streams with 72-byte ATOC records and PS3 payload packing (ps3_streams)
  * CellGcm textures (ps3_textures)
  * RW4ps3 models via the vendored mdl_parser PS3 path
  * RSX vertex elements translated to the Xenos descriptors the UV/frame decoders read
  * simulation arenas relabelled RW4xb2: their TOC and big-endian collision/grind data match

usage (needs numpy + Pillow):
  python convert_ps3.py --repo REPO --pres DIR [--sim DIR] --name NAME --install INSTALL_DIR --game-exe EXE
  then the same with --check: the game's load check of the written map
"""
import argparse, dataclasses, hashlib, json, shutil, struct, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument('--repo', type=Path, required=True)
p.add_argument('--pres', type=Path, required=True, help='district stream folder with the presentation (Pres) stream')
p.add_argument('--sim', type=Path, help='district stream folder with the Sim stream (default: --pres)')
p.add_argument('--name', required=True, help='output map name, e.g. New_San_Vanelona')
p.add_argument('--install', type=Path, required=True, help='data/installations/<id> folder')
p.add_argument('--game-exe', type=Path, required=True)
p.add_argument('--work', type=Path, default=HERE / 'work')
p.add_argument('--lightmap-downscale', type=int, default=1,
               help='divide lightmap page resolution (the runtime uploads them as RGBA16F: 8 bytes/pixel)')
p.add_argument('--check', action='store_true',
               help="only the game's load check, in its own process: the converter's memory is gone by then")
a = p.parse_args()
a.sim = a.sim or a.pres

sys.path.insert(0, str(a.repo))
tools = a.repo / 'tools/vendor/university/tools/vanilla_map_extraction/tools'
sys.path[:0] = [str(HERE), str(a.repo / 'tools/vendor/utt'), str(tools)]
import mdl_parser, rx2_parser, prepare_hawaiian_dream as prep, retail_lightmap_uv as uv
import ps3_streams, ps3_textures
from skate3_streams import ASSET_TYPE_MODEL, ASSET_TYPE_SIMULATION, ASSET_TYPE_TEXTURE, StreamAsset
from build_retail_collision_archive import build_archive
from tools.asset_pipeline.map_writer import write as write_map
from tools.asset_pipeline.backdrop import texture_groups
from tools.asset_pipeline.retail_material import TERRAIN_CHANNELS, TERRAIN_FRAME_SHADERS, TERRAIN_SCALARS, terrain_scalar
import retail_collision_mesh as rcm
from map_common import CentreSpawn, check, downscale_lightmaps, prune_missing, unsigned_cluster_offsets

unsigned_cluster_offsets(rcm)  # Skate 2's collision: map_common


# --- streams: PS3 RW4 types -> the Xbox ATOC type codes the preparer switches on
PS3_TYPES = {0x80: ASSET_TYPE_TEXTURE, 0x10: ASSET_TYPE_MODEL, 0x1: ASSET_TYPE_SIMULATION}
SOURCES = {'Pres': a.pres, 'Sim': a.sim, 'Tex': a.pres}  # Tex: separate texture stream (Skate 1 San Van)


def load_district_stream(_directory, stream_name, _district):
    root = SOURCES.get(stream_name)
    if root is None:
        return []
    out = []
    for asset in ps3_streams.load_district_stream(root, stream_name, root.name):
        kind = PS3_TYPES.get(asset.record.asset_type, asset.record.asset_type)
        data = asset.data
        if kind == ASSET_TYPE_SIMULATION:
            data = b'\x89RW4xb2' + data[7:]
        out.append(StreamAsset(dataclasses.replace(asset.record, asset_type=kind),
                               asset.source_path, asset.source_offset, asset.stored_size, data))
    index_textures([x for x in out if x.record.asset_type == ASSET_TYPE_TEXTURE])
    return out


prep.load_district_stream = load_district_stream

# --- texture binding by GUID. Materials reference textures by the GUID each texture arena
# exports (0x00EB000B), as the game does. The preparer matches by name instead, and the mod
# ships distinct lightmap pages under one name ([0x..]/[Rx..]/[Bx..]); name matching bound
# about half of them to the wrong (often black) page.
GUID_TEXTURE = {}    # exported texture GUID -> manifest texture id
UNIQUE_TEXTURE = {}  # asset id -> texture id, for names shared by different textures
_texture_id = prep._texture_id


def exported_guids(data):
    table = ps3_textures.PS3Texture(data)
    table.parse()
    guids = []
    for entry in table.entries:
        if entry.type_id == 0x00EB000B:
            count, start = struct.unpack_from('>2I', data, entry.f0)
            for i in range(count):
                _, _, hi, lo, _, _ = struct.unpack_from('>6I', data, entry.f0 + start + i * 24)
                guids.append(hi << 32 | lo)
    return guids


def index_textures(assets):
    by_name = {}
    for asset in assets:
        by_name.setdefault(_texture_id(asset.data, asset.record.asset_id), {}).setdefault(
            hashlib.sha256(asset.data).digest(), []).append(asset.record.asset_id)
    for name, versions in by_name.items():
        if len(versions) > 1:  # same name, different pixels: keep each one addressable
            for ids in versions.values():
                for aid in ids:
                    UNIQUE_TEXTURE[aid] = f'{name}_{ids[0]:016x}'
    for asset in assets:
        for guid in exported_guids(asset.data):
            GUID_TEXTURE[guid] = texture_id(asset.data, asset.record.asset_id)
    shared = sum(len(v) > 1 for v in by_name.values())
    print(f'indexed {len(GUID_TEXTURE)} texture GUIDs; {shared} names shared by different textures', flush=True)


def texture_id(data, asset_id):
    return UNIQUE_TEXTURE.get(asset_id) or _texture_id(data, asset_id)


prep._texture_id = texture_id

GROUP_GUIDS = {}  # id(bound material group) -> {role: texture GUID}
_bind = prep._bind_material_groups_by_guid


def bind(data, groups, mesh_count, **kw):
    bound, bindings = _bind(data, groups, mesh_count, **kw)
    GROUP_GUIDS.clear()
    if bytes(data[:7]) == ps3_textures.MAGIC_PS3:
        table = ps3_textures.PS3Texture(data)
        table.parse()
        channels = texture_groups(data, table, prep.RETAIL_TEXTURE_CHANNELS + TERRAIN_CHANNELS)
        for group, binding in zip(bound, bindings):
            GROUP_GUIDS[id(group)] = channels[binding['group_index']]
    return bound, bindings


prep._bind_material_groups_by_guid = bind
_metadata = prep._material_metadata


def material_metadata(groups, index):
    meta = _metadata(groups, index)
    guids = GROUP_GUIDS.get(id(groups[index])) if index < len(groups) else None
    for role, guid in (guids or {}).items():
        if role in TERRAIN_SCALARS:
            meta['retail_parameters'][role] = [terrain_scalar(guid)]
        elif guid in GUID_TEXTURE:
            meta['retail_texture_ids'][role] = GUID_TEXTURE[guid]
    channel = meta['texture_channel']
    if guids and guids.get(channel) in GUID_TEXTURE:
        meta['texture_id'] = GUID_TEXTURE[guids[channel]]
    return meta


prep._material_metadata = material_metadata
# Skate 2 terrain carries the exact retail normal and tangent frame too (retail_material.TERRAIN_FRAME_SHADERS).
prep.RETAIL_WORLD_FRAME_SHADER_PREFIXES += TERRAIN_FRAME_SHADERS

# --- textures and models
_parse_rx2 = rx2_parser.parse_rx2
rx2_parser.parse_rx2 = lambda d: ps3_textures.parse(d) if bytes(d[:7]) == ps3_textures.MAGIC_PS3 else _parse_rx2(d)
mdl_parser.parse_rx2 = mdl_parser.parse_model

from ps3_vertex import xenos

for fn in ('decode_lightmap_uvs', 'decode_decal_uvs', 'decode_retail_world_frame'):
    original = getattr(uv, fn)
    setattr(prep, fn, lambda data, *, attributes, _f=original, **kw: _f(data, attributes=xenos(attributes), **kw))


def run():
    work = a.work / a.name
    final = a.install / 'maps' / (a.name + '.skate')
    if a.check:
        return check(a.game_exe, a.install, a.name, work, final)
    shutil.rmtree(work, ignore_errors=True)
    t0 = time.perf_counter()
    district = a.pres.name
    spawn = CentreSpawn()
    manifest = prep.prepare(
        stream_directory=a.pres, output_root=work / 'intermediate', utt_root=a.repo / 'tools/vendor/utt',
        district_name=district, map_name=a.name, package_name='Skate 3 PS3 stream', cache_format='skate3-rust-map-v1',
        allow_material_import_order_fallback=True, raw_texture_cache=True,
        texture_stream_names=('Tex',) if any(a.pres.glob('cTex_*.psf')) else (),
        collision_consumer=spawn.consider, write_render_sources=False)
    print(f'prepare {time.perf_counter() - t0:.1f}s', flush=True)
    m = json.loads(manifest.read_text())  # one read and one write of the (large) manifest for both edits
    prune_missing(m)
    downscale_lightmaps(m, manifest.parent, a.lightmap_downscale)
    manifest.write_text(json.dumps(m))
    del m  # build_archive and write_map read the file, not this dict
    collision = work / 'collision.rwcmset'
    # Skate 2's trigger volumes are not solid (retail rides through them).
    print(json.dumps(build_archive(manifest, collision, drop_triggers=True)), flush=True)
    start = spawn.result(a.name)
    del spawn  # its collision points: ~300 MB on Skate 1, freed before write_map's buffers
    write_map(manifest, final, collision, lambda s: print(s, flush=True), prepared_spawn=start)
    print(f'written {final} {final.stat().st_size} bytes, {time.perf_counter() - t0:.1f}s', flush=True)


if __name__ == '__main__':
    run()
