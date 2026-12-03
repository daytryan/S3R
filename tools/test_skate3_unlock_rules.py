"""skate3_unlock_rules on the checked-in table (work/unlocks/s12_unlock_map.json, no install needed)."""
import json
import re
import unittest
from pathlib import Path

import skate3_unlock_rules as r

TABLE = Path(__file__).resolve().parents[1] / "docs/superpowers/specs/skate3-story-mode-reference/work/unlocks/s12_unlock_map.json"


class Generated(unittest.TestCase):
    def test_the_generated_table_is_sorted_and_complete(self):
        table = json.loads(TABLE.read_text(encoding="utf-8"))
        text = r.source(table)
        self.assertTrue(text.startswith(r.HEADER))
        tags = re.findall(r'^    \("([^"]+)", ', text, re.M)
        self.assertEqual(tags, sorted(tags))
        self.assertEqual(len(tags), len(set(tags)))
        for tag in table["tags"]:
            self.assertEqual(tags.count(tag), 1, tag)
        self.assertIn("pub const EVERYTHING_ONLY: &[&str] = &[];", text)
        self.assertNotIn("everything-only", text)
        for tag in ("s3:cac_dlc_unlock_test", "s3:cac_pack_dwgh_dlc_test"):
            self.assertIn('    ("%s", Rule::Hidden),' % tag, text)
        self.assertIn('    ("s2mq:dr_pepper", Rule::OwnStory(Game::Skate2)),', text)
        self.assertIn('    ("s2:cac_throwback_pack_inventory", Rule::Start),', text)
        self.assertIn('    ("s2mq:fabio", Rule::Dlc("15")),', text)
        self.assertIn('    ("s2mq:isaak", Rule::OwnStory(Game::Skate2)),', text)

    def test_skate1_and_skate2_items_follow_their_own_story(self):
        # D9 (user 11-07): no Skate 1 / Skate 2 tag points at a Skate 3 reward or character; start and DLC rules stay.
        table = json.loads(TABLE.read_text(encoding="utf-8"))
        text = r.source(table)
        self.assertTrue(text.startswith(r.HEADER + "use super::unlocks::{Game, Rule};\n"))
        port = re.findall(r'^    \("(s1|s2|s2mq):[^"]+", Rule::(\w+)', text, re.M)
        self.assertEqual(len(port), 224)
        self.assertEqual(sorted({kind for _, kind in port}), ["Dlc", "OwnStory", "Start"])
        own = re.findall(r'^    \("(s1|s2|s2mq):[^"]+", Rule::OwnStory\(Game::(Skate1|Skate2)\)\),', text, re.M)
        self.assertEqual(len(own), 220)
        self.assertTrue(all((prefix == "s1") == (game == "Skate1") for prefix, game in own))
        self.assertIn('    ("s1:pro_rob_dyrdek", Rule::OwnStory(Game::Skate1)),', text)
        self.assertIn('    ("s1:r_progressionstart", Rule::Start),', text)
        self.assertIn('    ("s3:cac_promo_drpepper1", Rule::Rewards(&["bs_group_22"])),', text)


if __name__ == "__main__":
    unittest.main()
