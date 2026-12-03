"""add_teleports on Skate 1's own BAM.loc gives the baseline's 19 Skate 1 Teleport Spots (ids kept; positions within 1 cm)
plus X Games (11-04, Skate 1's own location list), and the Zen Plaza spawn. SKATE1_DISC (the extracted Skate 1 disc folder) and the plan's baseline run it:
py -3 -m unittest discover -s tools/pipeline/converter -p "test_s1_teleports.py" """
import json, math, os, struct, subprocess, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
DISC = os.environ.get('SKATE1_DISC')
LOC = Path(DISC or 'unset')/'data/content/world/stream/BAM.loc'
BASELINE = HERE.parents[2]/'.superpowers/sdd/2026-11-03-skate1-map-disc/baseline/teleports-skate1.json'
NAME = 'Skate_1_San_Vanelona'


def fake_install(root, map_name=NAME):
    """installation.json + a .skate whose header holds a spawn and whose WMET manifest gives one huge collision box."""
    inst = root/'inst'
    (inst/'maps').mkdir(parents=True)
    (inst/'assets/private').mkdir(parents=True)
    manifest = json.dumps({'district_name': 'BAM', 'simulation_assets': [{'collision_meshes': [
        {'bounds': {'minimum': [-5000, -500, -5000], 'maximum': [5000, 1000, 5000]}}]}]}).encode()
    name = map_name.encode()
    skate = (b'SKATE14\0' + struct.pack('<II', 0, len(name)) + name + struct.pack('<4f', 0, 0, 0, 0)
             + b'WMET' + struct.pack('<IIII', 0, 0, 0, len(manifest)) + manifest)
    (inst/'maps'/f'{map_name}.skate').write_bytes(skate)
    (inst/'assets/private/teleports.json').write_text(json.dumps({'destinations': []}))
    (inst/'maps.json').write_text('[]')
    (root/'installation.json').write_text(json.dumps({'directory': 'inst', 'outputs': {}}))
    return inst


class AliasTests(unittest.TestCase):
    def test_skate1_aliases_stay_out_of_other_maps(self):
        """New San Van's DIST_NewSanVan_Sim.loc has its own Z_MegaPark (and Skate 2 Center's .loc a Z_Community): only a
        Skate 1 BAM.loc renames Z_ locators to the Skate 1 ids."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            inst = fake_install(root, 'New_San_Vanelona')
            loc = root/'DIST_NewSanVan_Sim.loc'
            loc.write_text(''.join(f'<Locator><Name>{n}</Name><Transform>1,0,0,0,0,1,0,0,0,0,1,0,{x},0,0,1</Transform>'
                                   f'</Locator>' for n, x in (('Z_MegaPark', 10), ('A_RobsPark', 20))))
            run = subprocess.run([sys.executable, str(HERE/'add_teleports.py'), str(root), 'New_San_Vanelona', str(loc)],
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            got = json.loads((inst/'assets/private/teleports.json').read_text())['destinations']
            self.assertEqual([d['name'] for d in got], ["Rob's Park"])


@unittest.skipUnless(DISC and BASELINE.is_file(), 'set SKATE1_DISC (and keep the plan baseline)')
class TeleportTests(unittest.TestCase):
    def test_teleports_match_the_baseline(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            inst = fake_install(root)
            run = subprocess.run([sys.executable, str(HERE/'add_teleports.py'), str(root), NAME, str(LOC),
                                  'freeskate_sanvanelona_zen_plaza_locator'], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            got = {d['id']: d for d in json.loads((inst/'assets/private/teleports.json').read_text())['destinations']}
            want = {d['id']: d for d in json.loads(BASELINE.read_text(encoding='utf-8'))}
            xgames = f'{NAME.lower()}_freeskate_sanvanelona_xgames_locator'
            self.assertEqual(sorted(got), sorted([*want, xgames]))
            self.assertEqual(got[xgames]['name'], 'X Games')
            self.assertLess(math.dist(got[xgames]['matrix'][3][:3], (8.18, -26.816, 1988.511)), 0.01)  # in the stadium
            for i, d in want.items():
                self.assertLess(math.dist(got[i]['matrix'][3][:3], d['matrix'][3][:3]), 0.01, i)
                self.assertEqual(got[i]['name'], d['name'])
            skate = (inst/'maps'/f'{NAME}.skate').read_bytes()
            spawn = struct.unpack_from('<3f', skate, 16 + len(NAME))
            zen = want[f'{NAME.lower()}_freeskate_sanvanelona_zen_plaza_locator']['matrix'][3]
            self.assertLess(math.dist(spawn, (zen[0], zen[1] + 1, zen[2])), 0.01)


if __name__ == '__main__':
    unittest.main()
