"""tools/skate3_career_minimap.py: the minimap part of the career export (research-minimap.md 5.1)."""
import json
import os
import tempfile
import unittest
from pathlib import Path

import skate3_career as c
import skate3_career_minimap as m
from test_skate3_career import CareerFake, Scripted, bank, minimal_world


def definition(key, parent="", texture=None, hide=None):
    fields = {}
    if texture is not None:
        fields[m.TEXTURE] = {"data": texture}
    if hide is not None:
        fields[m.HIDE] = {"data": hide}
    return {"class": m.ICON_CLASS, "key": key, "parent": parent, "fields": fields}


class IconDefsTest(unittest.TestCase):
    def test_a_definition_reads_its_texture_and_hide_through_its_parents(self):
        defs = m.icon_defs([definition("teleport", texture="mini_teleport", hide="43FA0000"),
                            definition("Hash_966CA3D2FBF9B293", parent="teleport"),
                            definition("race_gate", texture="mini_gate", hide="00000000")])
        self.assertEqual(defs["%016X" % c.key_hash("teleport")], {"name": "teleport", "texture": "mini_teleport", "hide": 500.0})
        self.assertEqual(defs["966CA3D2FBF9B293"], {"name": None, "texture": "mini_teleport", "hide": 500.0})
        self.assertEqual(defs["%016X" % c.key_hash("race_gate")]["hide"], m.POOL_HIDE, "no hide distance: the pool's 1000")

    def test_should_track_drops_the_untracked_types_and_untagged_one_ups(self):
        self.assertTrue(m.shown(17, [], "mini_spotfilm"))
        for kind in m.UNTRACKED:
            self.assertFalse(m.shown(kind, ["Pro"], "mini_skate"), kind)
        self.assertFalse(m.shown(32, ["Street"], "mini_1up"))
        self.assertTrue(m.shown(32, ["Map"], "mini_1up") and m.shown(32, ["Pro"], "mini_1up"))
        self.assertFalse(m.shown(17, [], None), "no icon")


class ExportMinimapTest(Scripted):
    def test_export_writes_the_minimap_part_beside_the_career(self):
        seen = []

        def part(db, dlcs, rows, work):
            seen.append(sorted(rows))
            png = Path(work) / "mini_gate.png"
            png.parent.mkdir(parents=True, exist_ok=True)
            png.write_bytes(b"\x89PNG")
            return {"minimap/minimap.json": {"version": 1, "icons": {}, "rows": {}}, "screens/minimap/mini_gate.png": png}, {"icons": 0}
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "out"
            summary = c.export(CareerFake(minimal_world(), bank()), out, minimap=part)
            self.assertEqual(summary["minimap"], {"icons": 0})
            self.assertEqual(json.loads((out / "minimap/minimap.json").read_text(encoding="utf-8"))["version"], 1)
            self.assertEqual((out / "screens/minimap/mini_gate.png").read_bytes(), b"\x89PNG")
            career = json.loads((out / "career.json").read_text(encoding="utf-8"))
            self.assertEqual(seen, [sorted(career["rows"])])

    def test_without_the_part_no_minimap_is_written(self):
        with tempfile.TemporaryDirectory() as d:
            summary = c.export(CareerFake(minimal_world(), bank()), Path(d))
            self.assertIsNone(summary["minimap"])
            self.assertFalse((Path(d) / "minimap").exists())


@unittest.skipUnless(os.environ.get("SKATE3_DISC"), "set SKATE3_DISC to the extracted Skate 3 disc folder")
class MinimapDiscTest(unittest.TestCase):
    """The disc's table against research-minimap.md's (work/minimap/rows_icons.json: 312 rows, 190 tracked)."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        disc = Path(os.environ["SKATE3_DISC"])
        db = c.CareerDb(disc, Path(cls.tmp.name))
        rows = c.career_rows(db, {r for g in c.progression(db)["groups"].values() for r in g})
        cls.files, cls.summary = m.minimap_part(disc, db, rows, Path(cls.tmp.name) / "work")
        cls.table = cls.files["minimap/minimap.json"]

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_the_rows_carry_their_retail_icons(self):
        rows = self.table["rows"]
        self.assertEqual((self.summary["rows"], self.summary["tracked"]), (312, 190))
        for row, texture in (("ftl_univ_02", "mini_follow"), ("photo_univ_08", "mini_spotphoto"), ("film_univ_05", "mini_spotfilm"),
                             ("tut_sksc_01", "mini_tutorial"), ("tele_school_to_world", "mini_teleport")):
            self.assertEqual((rows[row]["texture"], rows[row]["tracked"]), (texture, True), row)
        self.assertTrue(rows["ftl_univ_02"]["ai_dot"] and not rows["photo_univ_08"]["ai_dot"])
        self.assertEqual((rows["race_dwtn_01"]["max_icons"], rows["film_univ_05"]["max_icons"]), (3, 128))
        self.assertEqual(rows["tele_school_to_world"]["hide"], 500.0)
        self.assertEqual(rows["vert_skp5_01"]["signup"], {"world": "dist_university", "location": "vert_skp5_01_sign_up_univ_01"})

    def test_the_atlas_has_every_tracked_texture_and_the_needle(self):
        have = {Path(k).stem for k in self.files if k.startswith("screens/minimap/")}
        self.assertIn("north_pointer", have)
        self.assertLessEqual({r["texture"] for r in self.table["rows"].values() if r["tracked"]}, have)
        self.assertEqual(self.table["icons"]["%016X" % c.key_hash("race_gate")]["texture"], "mini_gate")


@unittest.skipUnless(os.environ.get("SKATE3_DISC") and os.environ.get("SKATE3_DLC"), "set SKATE3_DISC and SKATE3_DLC (the DLC packages)")
class MinimapDlcTest(unittest.TestCase):
    """P16-DLC: each package's rows (85 over four packages) read their icons from the package's own bank."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.TemporaryDirectory()
        disc = Path(os.environ["SKATE3_DISC"])
        db = c.CareerDb(disc, Path(cls.tmp.name))
        dlcs = c.load_dlcs(Path(os.environ["SKATE3_DLC"]), db, Path(cls.tmp.name) / "dlc", say=lambda *a: None)
        cls.rows = {}
        for d in dlcs:
            cls.rows.update(c.career_rows(d, pack=d.banks[0].stem, base=db))
        files, _ = m.minimap_part(disc, db, cls.rows, Path(cls.tmp.name) / "work", dlcs)
        cls.table = files["minimap/minimap.json"]["rows"]

    @classmethod
    def tearDownClass(cls):
        cls.tmp.cleanup()

    def test_every_package_row_has_its_icon(self):
        self.assertEqual(sorted(self.table), sorted(self.rows))
        self.assertGreaterEqual(len(self.rows), 85)
        self.assertEqual((self.table["ftl_dwgh_01"]["texture"], self.table["ftl_dwgh_01"]["ai_dot"]), ("mini_follow", True))
        self.assertEqual((self.table["race_dwgh_01"]["texture"], self.table["race_dwgh_01"]["max_icons"]), ("mini_deathrace", 3))
        self.assertTrue(self.table["teleport_dwmc_01"]["tracked"] and self.table["photo_mmcn_01"]["tracked"])
        self.assertFalse(self.table["ots_dwmc_01"]["tracked"], "Own the Spot never gets a sign-up icon")


if __name__ == "__main__":
    unittest.main()
