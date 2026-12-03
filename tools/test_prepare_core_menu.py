"""prepare_core_menu's clip events: component parameters set in onClipEvent(construct) or (initialize) become placement
init values (P13b-GLYPHS: photoselect's prev / next glyphs are initialize events); anything else is dropped."""
import struct
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import prepare_core_menu  # noqa: E402


class Acts:
    """Actions.stream for one clip event's ops."""
    def __init__(self, rows):
        self.rows = rows

    def stream(self, _offset):
        return self.rows


def record(flags):
    """One clip-event record at 0 (count 1, events at 8): `flags`, its actions at 99."""
    return struct.pack(">II", 1, 8) + struct.pack(">III", flags, 0, 99)


PAIR = [{"opcode": 0xA1, "operand": "mButtonImage"}, {"opcode": 0xA6, "operand": "L_Trigger"}, {"opcode": 0}]


class ClipParameters(unittest.TestCase):
    def test_construct_and_initialize_pairs_are_parameters(self):
        for flags in (0x40000, 0x200):
            self.assertEqual(prepare_core_menu._parameters(record(flags), Acts(PAIR), 0), {"mButtonImage": "L_Trigger"}, hex(flags))

    def test_other_events_and_other_code_are_dropped(self):
        self.assertIsNone(prepare_core_menu._parameters(record(0x1), Acts(PAIR), 0), "onClipEvent(load)")
        call = [{"opcode": 0xA1, "operand": "f"}, {"opcode": 0x3D}, {"opcode": 0}]
        self.assertIsNone(prepare_core_menu._parameters(record(0x200), Acts(call), 0), "a call")


if __name__ == "__main__":
    unittest.main()
