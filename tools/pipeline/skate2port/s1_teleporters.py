"""Skate 1's global teleporters: the X Games entrance, exit and ramp elevators, the Matrix Plaza elevators and the Plan B
warehouse doors. old_challenges.py writes what this reads to challenges-skate1/teleporters.json for
crates/skate-game/src/skate1_teleporters.rs.

Each is a global challenge row (vault class Hash_8876E0B556740E36, parent Hash_7FE75C3527A2BE63). Its Lua (step `initial`)
shows the action overlay (state 16) while the player is in its trigger box, and on the popup's YES calls
RepositionAI(player, TeleportSpawnLocator, 0): the locator's child 0, with no session marker and no streaming load.
"""
import struct

# The rows in scope. Left out: the two DannyWayTaxi rows (type 6). UNTRACED: what offers them in the career.
ROWS = ['xgames_entrance', 'xgames_exit', 'xgames_upelevator', 'xgames_downelevator', 'matrix_upelevator',
        'matrix_downelevator', 'plan_b_entrance', 'plan_b_exit']
# The rows' own fields, by hash: eSk8HUDTeleporterType, the overlay's label, the popup's title.
TYPE, OVERLAY, TITLE = 'Hash_E2362979B1F673C7', 'Hash_692857C466FEF270', 'Hash_F9C998A8AADE139C'
# The popup's body by type (RETAIL S1 0x8235538C); the Matrix rows have their own.
BODIES = ['ID_TELEPORTER_ELEVATOR_UP_CONFIRM_DESC', 'ID_TELEPORTER_ELEVATOR_DOWN_CONFIRM_DESC',
          'ID_TELEPORTER_XGAMES_ENTRY_CONFIRM_DESC', 'ID_TELEPORTER_XGAMES_EXIT_CONFIRM_DESC',
          'ID_TELEPORTER_PLANB_ENTRY_CONFIRM_DESC', 'ID_TELEPORTER_PLANB_EXIT_CONFIRM_DESC',
          'ID_TELEPORTER_DWAYTAXI_CONFIRM_DESC']
MATRIX_BODIES = {'matrix_upelevator': 'ID_TELEPORTER_MATRIX_UP_CONFIRM_DESCRIPTION',
                 'matrix_downelevator': 'ID_TELEPORTER_MATRIX_DOWN_CONFIRM_DESCRIPTION'}
# The overlay's icon by type (RETAIL S1 0x8243BDBC; another type reads chal_xgames).
ICONS = ['elevator', 'elevator', 'chal_xgames', 'chal_xgames', 'misc_planb', 'misc_planb', 'Danny_Way']
# The popup's two choices (xgames_popup's MenuPicker).
CHOICES = ['ID_COMMON_YES', 'ID_COMMON_NO']
TRIGGERS, LOCATORS = 0xEB0019, 0xEB0009


def sections(arena, kind):
    """Offsets of an RW4 arena's sections of `kind` (24-byte table entries: offset +0, kind +20)."""
    count, table = struct.unpack_from('>I', arena, 0x20)[0], struct.unpack_from('>I', arena, 0x30)[0]
    for i in range(count):
        at, _, _, _, _, k = struct.unpack_from('>6I', arena, table + 24 * i)
        if k == kind:
            yield at


def _name(arena, at, field):
    o = at + struct.unpack_from('>I', arena, field)[0]
    return arena[o:arena.index(b'\0', o)].decode('latin-1').split('_0x', 1)[0]


def _agree(out, name, value, key):
    """A record the high- and low-detail cells both carry must say the same."""
    if name in out and any(abs(a - b) > 1e-3 for a, b in zip(key(out[name]), key(value))):
        raise ValueError(f'{name}: two copies differ')
    out.setdefault(name, value)


def triggers(arenas):
    """TRIGGERINSTANCE (0xEB0019) world boxes by volume name, one per instance id (the two Danny Way taxis' volumes
    share a name): header (magic, n, n, first), then 0xF0-byte records: matrix +0 (identity), AABB +0x40 / +0x50,
    instance id +0xB8, name +0xE0 (section-relative, '<name>_0x<ids>')."""
    out = {}
    for arena in arenas:
        for at in sections(arena, TRIGGERS):
            _, n, _, first = struct.unpack_from('>4I', arena, at)
            for r in range(n):
                o = at + first + 0xF0 * r
                box = {'min': list(struct.unpack_from('>3f', arena, o + 0x40)),
                       'max': list(struct.unpack_from('>3f', arena, o + 0x50)),
                       'id': struct.unpack_from('>Q', arena, o + 0xB8)[0]}
                _agree(out.setdefault(_name(arena, at, o + 0xE0), {}), box['id'], box, lambda b: b['min'] + b['max'])
    return {name: list(by_id.values()) for name, by_id in out.items()}


def locators(arenas):
    """LOCATIONDESC (0xEB0009) children by locator name: n +0, records from +12, 0x80 bytes each: matrix +0 (row-major,
    translation last), child count +0x60, child table +0x64 (0x40-byte matrices), name +0x68 (offsets section-relative).
    The BAM stream's children are bare matrices, not missions.big's 112-byte named ones (global_locators)."""
    out = {}
    for arena in arenas:
        for at in sections(arena, LOCATORS):
            n, _, _, start = struct.unpack_from('>4I', arena, at)
            for j in range(n):
                o = at + start + 0x80 * j
                kids, table = struct.unpack_from('>2I', arena, o + 0x60)
                children = [[list(struct.unpack_from('>4f', arena, at + table + 0x40 * k + 16 * row)) for row in range(4)]
                            for k in range(kids)]
                _agree(out, _name(arena, at, o + 0x68), children, lambda c: [v for m in c for row in m for v in row])
    return out


def export(rows, boxes, places, text):
    """`rows`: name -> the row's merged vault fields as old_challenges.challenge reads them (`self`); `boxes`/`places`:
    triggers() / locators(); `text`: label -> English. The destination is the spawn locator's child 0 (RepositionAI slot
    0, RETAIL S1 0x823d9088), rows x, y, z (forward) and the position, as travel_to takes them."""
    out, labels = [], set(CHOICES)
    for name in ROWS:
        me = rows[name]
        kind = me[TYPE]
        found = boxes[me['TeleporterTrigger']]
        if len(found) != 1:
            raise ValueError(f'{name}: {len(found)} volumes named {me["TeleporterTrigger"]}')
        box = found[0]
        destination = places[me['TeleportSpawnLocator']][0]
        body = MATRIX_BODIES.get(name) or BODIES[kind]
        out.append({'name': name, 'type': kind, 'icon': ICONS[kind] if kind < len(ICONS) else 'chal_xgames',
                    'min': box['min'], 'max': box['max'], 'to': destination,
                    'overlay': me[OVERLAY], 'title': me[TITLE], 'body': body})
        labels |= {me[OVERLAY], me[TITLE], body}
    missing = sorted(label for label in labels if label not in text)
    if missing:
        raise ValueError(f'no English for {missing}')
    return {'map': 'Skate_1_San_Vanelona', 'teleporters': out, 'strings': {k: text[k] for k in sorted(labels)}}
