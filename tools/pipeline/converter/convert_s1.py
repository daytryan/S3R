"""Convert the Skate 1 city (the BAM world stream on the Skate 1 Xbox 360 disc) into a Skate3Rust .skate map.

Runs the engine's own Xbox map pipeline (prepare -> collision archive -> map writer -> game load check),
with the preparer's district stream served from Skate 1's single BAM.xsf (s1_streams): textures and models as
'Pres' (s1_materials binds them), and as 'Sim' every model or simulation arena's collision, rewritten into Skate
3's ClusteredMesh layout, with its grind splines (s1_sim.s3_arena).

usage (needs numpy + Pillow):
  python convert_s1.py --repo REPO --disc DISC --name NAME --install INSTALL_DIR --game-exe EXE
  then the same with --check: the game's load check of the written map
"""
import argparse, dataclasses, json, shutil, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
STREAM = 'data/content/world/stream'
DISTRICT = 'BAM'


def parser():
    p = argparse.ArgumentParser()
    p.add_argument('--repo', type=Path, required=True)
    p.add_argument('--disc', type=Path, required=True, help='the extracted Skate 1 disc folder')
    p.add_argument('--name', required=True, help='output map name, e.g. Skate_1_San_Vanelona')
    p.add_argument('--install', type=Path, required=True, help='data/installations/<id> folder')
    p.add_argument('--game-exe', type=Path, required=True)
    p.add_argument('--work', type=Path, default=HERE / 'work')
    p.add_argument('--lightmap-downscale', type=int, default=1,
                   help='divide lightmap page resolution (the runtime uploads them as RGBA16F: 8 bytes/pixel)')
    p.add_argument('--check', action='store_true',
                   help="only the game's load check, in its own process: the converter's memory is gone by then")
    return p


def run(a):
    import map_common
    work = a.work / a.name
    final = a.install / 'maps' / (a.name + '.skate')
    if a.check:
        return map_common.check(a.game_exe, a.install, a.name, work, final)
    sys.path[:0] = [str(a.repo), str(a.repo / 'tools/vendor/utt'),
                    str(a.repo / 'tools/vendor/university/tools/vanilla_map_extraction/tools')]
    import prepare_hawaiian_dream as prep, s1_coplanar, s1_materials, s1_sim, s1_streams
    from skate3_streams import ASSET_TYPE_MODEL, ASSET_TYPE_SIMULATION
    from build_retail_collision_archive import build_archive
    from tools.asset_pipeline.map_writer import write as write_map

    prep._texture_id = s1_materials.texture_id
    prep._bind_material_groups_by_guid = s1_materials.bind
    prep._material_metadata = s1_materials.material_metadata
    prep.decode_decal_uvs = s1_materials.decal_uvs

    stream = a.disc / STREAM
    # The runtime has no streaming: a far cell's low-detail copies would draw on top of the full-detail world.
    low = s1_streams.low_detail_assets(stream, DISTRICT)
    assets = [x for x in s1_streams.load_stream(stream, DISTRICT) if x.record.asset_id not in low]
    pres =[x for x in assets if x.record.asset_type != ASSET_TYPE_SIMULATION]
    # Skate 1 keeps most collision and rails in its model arenas (919 of 1,094 meshes, all 356 spline sections).
    sim = [dataclasses.replace(x, record=dataclasses.replace(x.record, asset_type=ASSET_TYPE_SIMULATION), data=data)
           for x in assets if x.record.asset_type in (ASSET_TYPE_SIMULATION, ASSET_TYPE_MODEL)
           and (data := s1_sim.s3_arena(x.data)) is not None]
    del assets
    prep.load_district_stream = lambda _directory, name, _district: {'Pres': pres, 'Sim': sim}.get(name, [])

    shutil.rmtree(work, ignore_errors=True)
    t0 = time.perf_counter()
    spawn = map_common.CentreSpawn()
    manifest = prep.prepare(
        stream_directory=stream, output_root=work / 'intermediate', utt_root=a.repo / 'tools/vendor/utt',
        district_name=DISTRICT, map_name=a.name, package_name='Skate 1 disc', cache_format='skate3-rust-map-v1',
        raw_texture_cache=True, collision_consumer=spawn.consider, write_render_sources=False)
    pres.clear(); sim.clear()
    print(f'prepare {time.perf_counter() - t0:.1f}s', flush=True)
    m = json.loads(manifest.read_text())  # one read and one write of the (large) manifest for both edits
    map_common.prune_missing(m)
    s1_materials.finish(m)
    t1 = time.perf_counter()
    moved = s1_coplanar.later_wins(m, manifest.parent)
    print(f'coplanar faces drawn over: {moved}, {time.perf_counter() - t1:.1f}s', flush=True)
    map_common.downscale_lightmaps(m, manifest.parent, a.lightmap_downscale)
    manifest.write_text(json.dumps(m))
    del m  # build_archive and write_map read the file, not this dict
    collision = work / 'collision.rwcmset'
    # No drop_triggers: Skate 1's 0xEB000A records are not Skate 3's. The engine leaves out Xbox (.xsf#) meshes without
    # surface ids at load, Skate 1's 323 trigger boxes among them.
    print(json.dumps(build_archive(manifest, collision)), flush=True)
    start = spawn.result(a.name)
    del spawn
    write_map(manifest, final, collision, lambda s: print(s, flush=True), prepared_spawn=start)
    print(f'written {final} {final.stat().st_size} bytes, {time.perf_counter() - t0:.1f}s', flush=True)


if __name__ == '__main__':
    sys.path.insert(0, str(HERE))
    run(parser().parse_args())
