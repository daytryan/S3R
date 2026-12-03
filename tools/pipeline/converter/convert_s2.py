"""Convert a Skate 2 district (Xbox 360) into a Skate3Rust .skate map: New San Vanelona (the BAM district in the Skate 2
disc's data/content/worldbam.big) or the Maloof Money Cup park (its DLC's maloof_money_cup_xbox2.big).

The district is Skate 3's own stream layout (<district>_{Pres,Sim,Tex}.xst + c*_*.xsf), extracted from the BIG into the
work folder, and runs the engine's own Xbox map pipeline (prepare -> collision archive -> map writer -> game load
check). s2_materials binds textures by GUID and bakes the layer + chromaticity lightmaps the runtime's Skate 2 path
reads. --mission draws a Skate 2 mission stream (data/content/missions/<name> in missions.big, the same layout) into
the map as part of the city: the world-state sets Skate 2 loads by story progress or for a contest.

usage (needs numpy + Pillow):
  python convert_s2.py --repo REPO --big BIG --district BAM [--missions BIG --mission NAME ...] --name NAME
                       --install INSTALL_DIR --game-exe EXE
  then the same with --check: the game's load check of the written map
"""
import argparse, json, shutil, sys, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
STREAM = 'data/content/world/stream'


def parser():
    p = argparse.ArgumentParser()
    p.add_argument('--repo', type=Path, required=True)
    p.add_argument('--big', type=Path, required=True, help='the BIG holding the district (worldbam.big, a DLC .big)')
    p.add_argument('--district', required=True, help='its stream folder, e.g. BAM or DLC_MaloofMoneyCup')
    p.add_argument('--missions', type=Path, help="the BIG with Skate 2's mission streams (data/content/missions.big)")
    p.add_argument('--mission', action='append', default=[], help='a mission stream drawn into the map (repeatable)')
    p.add_argument('--locators', type=Path, help="copy the district's <district>_Sim.loc here (add_teleports reads it)")
    p.add_argument('--name', required=True, help='output map name, e.g. New_San_Vanelona')
    p.add_argument('--install', type=Path, required=True, help='data/installations/<id> folder')
    p.add_argument('--game-exe', type=Path, required=True)
    p.add_argument('--work', type=Path, default=HERE / 'work')
    p.add_argument('--lightmap-downscale', type=int, default=1,
                   help='divide lightmap page resolution (the runtime uploads them as RGBA16F: 8 bytes/pixel)')
    p.add_argument('--check', action='store_true',
                   help="only the game's load check, in its own process: the converter's memory is gone by then")
    return p


def extract(big, folder, out):
    """A stream folder's files from the BIG into out (flat, as the stream loader reads them); their count."""
    from s2big import Big
    archive = Big(big)
    prefix = f'{folder}/'.lower()
    entries = [e for e in archive.entries if e.path.replace('\\', '/').lower().startswith(prefix)]
    if not entries:
        raise SystemExit(f'{big} has no {folder}')
    out.mkdir(parents=True, exist_ok=True)
    for e in entries:
        (out / Path(e.path).name).write_bytes(archive.read(e))
    return len(entries)


def run(a):
    import map_common
    work = a.work / a.name
    final = a.install / 'maps' / (a.name + '.skate')
    if a.check:
        return map_common.check(a.game_exe, a.install, a.name, work, final)
    sys.path[:0] = [str(a.repo), str(a.repo / 'tools/vendor/utt'), str(a.repo / 'tools/pipeline/skate2port'),
                    str(a.repo / 'tools/vendor/university/tools/vanilla_map_extraction/tools')]
    import prepare_hawaiian_dream as prep, retail_collision_mesh as rcm, s2_materials
    from build_retail_collision_archive import build_archive
    from tools.asset_pipeline.map_writer import write as write_map
    from tools.asset_pipeline.retail_material import TERRAIN_FRAME_SHADERS

    map_common.unsigned_cluster_offsets(rcm)
    prep._texture_id = s2_materials.texture_id
    prep._bind_material_groups_by_guid = s2_materials.bind
    prep._material_metadata = s2_materials.material_metadata
    # Skate 2 terrain carries the exact retail normal and tangent frame too (retail_material.TERRAIN_FRAME_SHADERS).
    prep.RETAIL_WORLD_FRAME_SHADER_PREFIXES += TERRAIN_FRAME_SHADERS
    load = prep.load_district_stream

    shutil.rmtree(work, ignore_errors=True)
    t0 = time.perf_counter()
    stream = work / 'stream' / a.district
    missions = [work / 'stream' / name for name in a.mission]
    n = extract(a.big, f'{STREAM}/{a.district}', stream) + sum(
        extract(a.missions, f'data/content/missions/{m.name}', m) for m in missions)
    print(f'extracted {n} files in {time.perf_counter() - t0:.1f}s', flush=True)
    if a.locators:
        a.locators.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(stream / f'{a.district}_Sim.loc', a.locators)

    def load_and_remember(directory, name, district):
        assets = load(directory, name, district) + [x for m in missions for x in load(m, name, m.name)]
        s2_materials.remember(assets)
        return assets
    prep.load_district_stream = load_and_remember
    spawn = map_common.CentreSpawn()
    manifest = prep.prepare(
        stream_directory=stream, output_root=work / 'intermediate', utt_root=a.repo / 'tools/vendor/utt',
        district_name=a.district, map_name=a.name, package_name='Skate 2 disc', cache_format='skate3-rust-map-v1',
        allow_material_import_order_fallback=True, raw_texture_cache=True,
        texture_stream_names=('Tex',) if any(stream.glob('cTex_*.xsf')) else (),
        collision_consumer=spawn.consider, write_render_sources=False)
    shutil.rmtree(work / 'stream')  # ~2.4 GB for the city
    print(f'prepare {time.perf_counter() - t0:.1f}s', flush=True)
    m = json.loads(manifest.read_text())  # one read and one write of the (large) manifest for every edit
    map_common.prune_missing(m)
    s2_materials.finish(m, manifest.parent)
    map_common.downscale_lightmaps(m, manifest.parent, a.lightmap_downscale)
    manifest.write_text(json.dumps(m))
    del m  # build_archive and write_map read the file, not this dict
    collision = work / 'collision.rwcmset'
    # Skate 2's trigger volumes are not solid (retail rides through them).
    print(json.dumps(build_archive(manifest, collision, drop_triggers=True)), flush=True)
    start = spawn.result(a.name)
    del spawn
    write_map(manifest, final, collision, lambda s: print(s, flush=True), prepared_spawn=start)
    print(f'written {final} {final.stat().st_size} bytes, {time.perf_counter() - t0:.1f}s', flush=True)


if __name__ == '__main__':
    sys.path.insert(0, str(HERE))
    run(parser().parse_args())
