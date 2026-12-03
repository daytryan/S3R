"""Skate 1's teleporters (s1_teleporters.py). SKATE1_DISC (the extracted Skate 1 disc folder) runs the disc test:
py -3 -m unittest discover -s tools/pipeline/skate2port -p "test_s1_teleporters.py" """
import os, struct, sys, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent/'converter')]
import s1_teleporters as t

DISC = os.environ.get('SKATE1_DISC')


def arena(kind, section):
    """An RW4 arena holding one section of `kind` at 0x40 (the table at 0x30 lists it)."""
    head = bytearray(0x40)
    head[0:4] = b'\x89RW4'
    struct.pack_into('>I', head, 0x20, 1)
    struct.pack_into('>I', head, 0x30, 0x40 + len(section))
    return bytes(head) + section + struct.pack('>6I', 0x40, 0, len(section), 0, 0, kind)


def trigger_section(name, lo, hi, instance):
    record = bytearray(0xF0)
    struct.pack_into('>3f', record, 0x40, *lo)
    struct.pack_into('>3f', record, 0x50, *hi)
    struct.pack_into('>Q', record, 0xB8, instance)
    struct.pack_into('>I', record, 0xE0, 0x20 + 0xF0)  # the name follows the one record
    return struct.pack('>4I', 0x46DB86E5, 1, 1, 0x20) + bytes(16) + bytes(record) + name.encode() + b'_0x0000004003e38705\0'


def locator_section(name, children):
    record = bytearray(0x80)
    kids_at = 0x10 + 0x80
    struct.pack_into('>3I', record, 0x60, len(children), kids_at, kids_at + 0x40 * len(children))
    kids = b''.join(struct.pack('>16f', *[v for row in m for v in row]) for m in children)
    return struct.pack('>4I', 1, 0, 0, 0x10) + bytes(record) + kids + name.encode() + b'\0'


DOOR = [[0., 0., 1., 0.], [0., 1., 0., 0.], [-1., 0., 0., 0.], [8.18, -26.8, 1988.5, 1.]]


class Unit(unittest.TestCase):
    def test_a_trigger_is_its_world_box_by_volume_name(self):
        a = arena(t.TRIGGERS, trigger_section('Xgames_Entrance_Volume', (452., -62., 1117.), (463., -51., 1131.), 0x3A2B803E38706))
        self.assertEqual(t.triggers([a]), {'Xgames_Entrance_Volume': [{
            'min': [452., -62., 1117.], 'max': [463., -51., 1131.], 'id': 0x3A2B803E38706}]})

    def test_a_locator_lists_its_children_as_matrices(self):
        a = arena(t.LOCATORS, locator_section('Xgames_Entrance_Locator', [DOOR]))
        got = t.locators([a])['Xgames_Entrance_Locator'][0]
        self.assertEqual([[round(v, 3) for v in row] for row in got], DOOR)

    def test_two_copies_that_differ_are_an_error(self):
        a = arena(t.TRIGGERS, trigger_section('V', (0., 0., 0.), (1., 1., 1.), 1))
        b = arena(t.TRIGGERS, trigger_section('V', (0., 0., 0.), (2., 1., 1.), 1))
        other = arena(t.TRIGGERS, trigger_section('V', (5., 0., 0.), (6., 1., 1.), 2))  # another instance, same name
        self.assertEqual(len(t.triggers([a, a])['V']), 1)
        self.assertEqual(len(t.triggers([a, other])['V']), 2)
        with self.assertRaises(ValueError):
            t.triggers([a, b])

    def test_export_takes_child_zero_the_type_icon_and_body(self):
        rows = {n: {t.TYPE: 2, t.OVERLAY: 'ID_O', t.TITLE: 'ID_T', 'TeleporterTrigger': 'Box', 'TeleportSpawnLocator': 'Loc'}
                for n in t.ROWS}
        rows['matrix_upelevator'][t.TYPE] = 0
        text = {k: k.lower() for k in ('ID_O', 'ID_T', *t.BODIES, *t.MATRIX_BODIES.values(), *t.CHOICES)}
        box = {'Box': [{'min': [0] * 3, 'max': [1] * 3, 'id': 1}]}
        out = t.export(rows, box, {'Loc': [DOOR, None]}, text)
        door = out['teleporters'][0]
        self.assertEqual((door['name'], door['icon'], door['to'], door['body']),
                         ('xgames_entrance', 'chal_xgames', DOOR, 'ID_TELEPORTER_XGAMES_ENTRY_CONFIRM_DESC'))
        lift = next(x for x in out['teleporters'] if x['name'] == 'matrix_upelevator')
        self.assertEqual((lift['icon'], lift['body']), ('elevator', 'ID_TELEPORTER_MATRIX_UP_CONFIRM_DESCRIPTION'))
        self.assertEqual(out['strings']['ID_COMMON_YES'], 'id_common_yes')
        with self.assertRaises(ValueError):  # a label without English
            t.export(rows, box, {'Loc': [DOOR]}, {})
        with self.assertRaises(ValueError):  # two volumes of that name
            t.export(rows, {'Box': box['Box'] * 2}, {'Loc': [DOOR]}, text)


@unittest.skipUnless(DISC, 'set SKATE1_DISC')
class Disc(unittest.TestCase):
    def test_the_x_games_door_and_its_destination(self):
        import s1_streams
        bam = [a.data for a in s1_streams.load_stream(Path(DISC)/'data/content/world/stream', 'BAM') if a.data[:4] == b'\x89RW4']
        boxes, places = t.triggers(bam), t.locators(bam)
        [door] = boxes['Xgames_Entrance_Volume']
        self.assertEqual(([round(v, 3) for v in door['min']], [round(v, 3) for v in door['max']], door['id']),
                         ([452.327, -62.68, 1117.899], [463.564, -51.577, 1131.888], 0x0003A2B803E38706))
        inside = places['Xgames_Entrance_Locator'][0]
        self.assertEqual([round(v, 3) for v in inside[3][:3]], [8.18, -26.816, 1988.511])
        self.assertLess(inside[2][0], -0.99)  # facing -x, into the stadium
        up, down = places['Xgames_UpElevator_Locator'][0], places['Xgames_DownElevator_Locator'][0]
        self.assertEqual(([round(v, 2) for v in up[3][:3]], [round(v, 2) for v in down[3][:3]]),
                         ([9.85, 8.73, 2003.39], [-0.96, -26.84, 1996.07]))  # up to the ramp top, down to the floor
        for name in ('Xgames_Exit_Volume', 'Xgames_UpElevator_Volume', 'Xgames_DownElevator_Volume', 'Plan_B_Entrance_Volume',
                     'Plan_B_Exit_Volume', 'MatrixElevator_UpElevator_Volume', 'MatrixElevator_DownElevator_Volume'):
            self.assertIn(name, boxes)


if __name__ == '__main__':
    unittest.main()
