"""old_tutorial.ice_grade (design 11-05 #3): a take's NIS grade channels under their overrides, the defaults without;
ice_tint is ICE::XYZ2HSV then HSV2RGB. Needs SKATE_TABLES (ice_params.json), as test_scene_posts."""
import json, os, unittest
from pathlib import Path

from test_scene_posts import T, TABLES, lib

DISC1 = os.environ.get('SKATE1_DISC')


@unittest.skipIf(T is None, 'set SKATE_TABLES to the re-derived tables (ice_params.json)')
class GradeTest(unittest.TestCase):
    def test_channels_read_only_under_their_overrides(self):
        own_spot = {'CONTRAST_OVERRIDE': 1, 'SATURATE_OVERRIDE': 1, 'CONTRAST_NEAR': 0.6, 'CONTRAST_NEAR_MIDPOINT': 0.315,
                    'CONTRAST_FAR': 0.6, 'CONTRAST_FAR_MIDPOINT': 0.441, 'SATURATE_NEAR': -1., 'SATURATE_FAR': -1.,
                    'BRIGHTNESS_NEAR': 0.7, 'INTERPOLATION_NEAR': 9.}
        v = lambda n: own_spot.get(n, 0)
        self.assertEqual(T['ice_grade'](v), [0., 0.6, 0.315, -1., 1., 1., 1., 0., 0.6, 0.441, -1., 1., 1., 1., 150., 40.])
        self.assertEqual(T['ice_grade'](lambda n: 0), T['GRADE_DEFAULT'])

    def test_tint_is_hue_saturation_value(self):
        self.assertEqual(T['ice_tint'](0., 0., 1.), (1., 1., 1.), 'the default: white')
        r, g, b = T['ice_tint'](1., 0., 0.5)
        self.assertEqual((r, g, b), (0.5, 0., 0.), 'hue 0, full saturation: red at the value')
        r, g, b = T['ice_tint'](0., 1., 1.)
        self.assertAlmostEqual(r, 0.5)
        self.assertEqual((g, b), (1., 0.), 'a quarter turn: hue 0.25, between yellow and green')


@unittest.skipUnless(DISC1 and (TABLES/'ice_params1.json').is_file(), 'set SKATE1_DISC and SKATE_TABLES (ice_params1.json)')
class SkateOneFisheyeTest(unittest.TestCase):
    def test_the_fisheye_column_is_the_override_over_skate_1s_scene_multiplier(self):
        """Skate 1's takes (0x824B6398): FISHEYE_MULTIPLIER / 0.225 under FISHEYE_OVERRIDE, 1 without."""
        import s1ice
        from s2big import Big
        S = lib()
        s1ice.use(S, sorted(json.loads((TABLES/'ice_params1.json').read_text(encoding='utf-8')), key=lambda p: p['pos']))
        big = Big(Path(DISC1)/'data/big/scene.big')
        ice = big.read(next(e for e in big.entries if e.path.lower() == 'data/scene/ice.bin'))
        takes = [t for ts in s1ice.ice_cameras(S, ice).values() for t in ts]
        at = [(t, i / 10) for t in takes for i in range(11)]
        on = [(t, u) for t, u in at if S['ice_value'](t, 'FISHEYE_OVERRIDE', u)]
        off = [(t, u) for t, u in at if not S['ice_value'](t, 'FISHEYE_OVERRIDE', u)]
        fisheye = lambda t, u: S['ice_frame'](t, u, shake=False)[9]
        hv = lambda t, u: S['ice_frame'](t, u, shake=False)[32:34]
        for t, u in on:
            self.assertAlmostEqual(fisheye(t, u), S['ice_value'](t, 'FISHEYE_MULTIPLIER', u) / 0.225, places=6)
            self.assertEqual(hv(t, u), [S['ice_value'](t, n, u) for n in ('FISHEYE_HORIZONTAL', 'FISHEYE_VERTICAL')])
        for t, u in off[:200]:
            self.assertEqual((fisheye(t, u), hv(t, u)), (1., [1., 1.]))
        self.assertTrue(any(hv(t, u) != [1., 1.] for t, u in on), 'the ProIntro takes narrow the lens')
        # Some takes override with FISHEYE_MULTIPLIER left at its default 1 (NIS_PRod_ProTutorial_S02_0): 4.4x.
        self.assertAlmostEqual(max(fisheye(t, u) for t, u in on), 1. / 0.225, places=6)


if __name__ == '__main__':
    unittest.main()
