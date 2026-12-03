"""Skate 3's minimap (HUD2 MiniMap, FE screen 53 hud2/hudminimap) for the career export: one part of tools/skate3_career.py.

Output (research-minimap.md 5.1, every address there):
- screens/minimap/<texture>.png: the HUD's icon atlas data/fe/source/images/icons/minimap.rx2 (fedynamic.big; loaded by the component's
  +0x08, 0x826651A0): every mini_* icon and north_pointer, decoded as the screens' textures are. The atlas's other art (arrows, key and
  marker strips, icon_youarehere, boards_career, bullhorn_challenges) is drawn by no HUD path and is left out.
- minimap/minimap.json {"version": 1, "icons": {key: {"name", "texture", "hide"}}, "rows": {row: {...}}}:
  - icons: every skatercollections record of class F788504A8D922CED (the icon definitions) by its key hash (16 hex digits, the key
    AddIcon / Map.* hash their names to): the record's name when the vault spells it, its texture FCFE787CCF2F775E and its hide
    distance 2CF25B33B439DDCD (> 0, else the pool's 1000: 0x8268CB40), each through the record's parents.
  - rows: per career row the sign-up icon MiniMapManager's Refresh adds (0x8254DF70): "icon" (the challenge_global_data field
    E616ACDF5A36BFAC, tChallengeIconDefinition {class, key}: the key), "texture", "hide", "tracked" (ShouldTrack 0x8254DC68: a valid
    icon, not ChallengeType 4 / 9 / 42 / 51, a 1-Up (32) only with tag "Pro" or "Map"), "ai_dot" (B7D4C1528E49806D: SpawnAIAtLocation's
    slot+0x7A, 0x8284A248), "max_icons" (MaxMiniMapIcons, F9B0D8DD44ADA713, the challenge group's max at OnChallengeStart 0x8254DB30;
    absent: 128) and "signup" (SignUpLocation 55B212BCEE52C04B, a tWorldLocationID {u64 class, u64 world, u64 0, u32 locator, u32 0},
  where the row has one: {"world", "location"}, 0x82D53ED8; else null: the row's own World and Location).
Retail data: --out only. Not tested in play.
"""
import struct
from pathlib import Path

from skate3_career import Bank, Refused, cstr, flag, key_hash, local_data, name_table, normalised, norm, u32, world_name

ATLAS = "data/fe/source/images/icons/minimap.rx2"
NEEDLE = "north_pointer"
ICON_CLASS = "Hash_F788504A8D922CED"
TEXTURE, HIDE = "Hash_FCFE787CCF2F775E", "Hash_2CF25B33B439DDCD"
GLOBAL_DATA, KIND, TAGS = "Hash_A4F35B159D7432B5", "Hash_02B828CCDB4785E4", "Hash_FBEE0A4276F904BA"
ICON, AI_DOT, SIGNUP_LOCATION = "Hash_E616ACDF5A36BFAC", "Hash_B7D4C1528E49806D", "Hash_55B212BCEE52C04B"
MAX_ICONS = norm("MaxMiniMapIcons")
# 0x8254DC68: S.K.A.T.E., Own the Spot, the lot activity lists and Domination never get a sign-up icon; a 1-Up only with these tags.
UNTRACKED, ONE_UP, ONE_UP_TAGS = (4, 9, 42, 51), 32, ("Pro", "Map")
ALL = 128           # a group's max when the row names none: every visible icon, unsorted (0x8268CB40)
POOL_HIDE = 1000.0  # an icon whose definition has no hide distance (> 0) fades out to here


def f32(value):
    return struct.unpack(">f", bytes.fromhex(value["data"])[:4])[0]


def icon_defs(records):
    """{key hex: {"name", "texture", "hide"}} of the icon definitions (skatercollections records, as Bank reads them)."""
    bank = Bank(normalised(records))
    out = {}
    for r in bank.of(ICON_CLASS):
        tex, hide = bank.get(r, TEXTURE), bank.get(r, HIDE)
        name = None if r["key"].startswith("Hash_") else r["key"]
        out["%016X" % key_hash(r["key"])] = {"name": name, "texture": (tex or {}).get("data") or None,
                                             "hide": f32(hide) if hide and f32(hide) > 0 else POOL_HIDE}
    return out


def shown(kind, tags, texture):
    """ShouldTrack (0x8254DC68) for a row of ChallengeType `kind` with MapCategoryTags `tags` whose icon names `texture`."""
    if not texture or kind in UNTRACKED:
        return False
    return kind != ONE_UP or any(t in tags for t in ONE_UP_TAGS)


def row_icons(db, rows, defs, base=None):
    """{row: {...}} (see the module docstring) for each name of `rows` that is a challenge of `db`'s bank (its challenge_global_data
    through GLOBAL_REF); a row the bank does not hold is left out. For a DLC package (a DlcDb) `base` is the disc's db: the
    package's own copy of `default` is dropped so the disc's stays the chain's root, as career_rows reads it."""
    from skate3_career import CHALLENGE, GLOBAL_REF, Template, ref_key
    records = normalised(db.collections("challengebanks/main"))
    if base is not None:
        head = len(base.collections("challengebanks/main"))
        records = records[:head] + [r for r in records[head:] if r["key"] != "default"]
    bank = Bank(records)
    bank.names = {**name_table(db), **bank.names}
    binary = db.bin("challengebanks/main")
    framework = {key_hash(k): r for k, r in Template(db, local_parents=True).framework.items()}
    out = {}
    for ch in bank.of(CHALLENGE):
        name = ch["key"]
        if name not in rows:
            continue
        ref = bank.get(ch, GLOBAL_REF)
        g = bank.by.get(("Hash_%016X" % struct.unpack(">Q", bytes.fromhex(ref["data"])[:8])[0], ref_key(ref))) if ref else None
        if g is None:
            raise Refused("missing", name, "its challenge_global_data record is not in the bank")
        icon = bank.get(g, ICON)
        key = "%016X" % int(icon["data"][16:32], 16) if icon else None
        d = defs.get(key) or {}
        kind = u32(bank.get(g, KIND)) if bank.get(g, KIND) else 0
        tags = list((bank.get(g, TAGS) or {}).get("array", {}).get("text_items", []))
        local = local_data(db, framework, name, bank.names)
        limit = (local[1] if local else {}).get(MAX_ICONS) or bank.get(g, MAX_ICONS)
        limit = (round(f32(limit)) if "Float" in limit.get("type", "") else u32(limit)) if limit else ALL
        where = bank.get(g, SIGNUP_LOCATION)
        raw = bytes.fromhex(where["data"]) if where else b""
        out[name] = {"icon": key, "texture": d.get("texture"), "hide": d.get("hide", POOL_HIDE),
                     "tracked": shown(kind, tags, d.get("texture")), "ai_dot": flag(bank.get(g, AI_DOT)), "max_icons": limit,
                     "signup": {"world": world_name(bank.names, struct.unpack(">Q", raw[8:16])[0], name, "SignUpLocation World"),
                                "location": cstr(binary, struct.unpack(">I", raw[24:28])[0], name)} if raw else None}
    return out


def atlas_pngs(disc, work):
    """{"screens/minimap/<name>.png": Path in work}: the atlas's mini_* icons and north_pointer, decoded."""
    from PIL import Image
    from skate3_online import big
    from vendor.skate3_ui.rw4 import parse_textures
    from vendor.skate3_ui.xenos import decode_rgba, parse_fetch_constant
    archive = big(disc, "data/big/fedynamic.big")
    entry = next((e for e in archive.entries if e.path.lower() == ATLAS), None)
    if entry is None:
        raise Refused("missing", ATLAS, "fedynamic.big holds no minimap atlas")
    _, textures = parse_textures(archive.read(entry), ATLAS)
    out = {}
    folder = Path(work) / "minimap-png"
    folder.mkdir(parents=True, exist_ok=True)
    for t in textures:
        name = t.name.split("/")[-1].split("\\")[-1].removesuffix(".Texture")
        if not (name.startswith("mini_") or name == NEEDLE):
            continue
        m = t.metadata
        w, h = m["width"], m["height"]
        rgba = decode_rgba(t.data, parse_fetch_constant(bytes.fromhex(m["fetch_constant_hex"])))
        path = folder / f"{name}.png"
        Image.frombytes("RGBA", (w, h), rgba[:w * h * 4]).save(path)
        out[f"screens/minimap/{name}.png"] = path
    if f"screens/minimap/{NEEDLE}.png" not in out:
        raise Refused("missing", NEEDLE, "the minimap atlas has no north pointer")
    return out


def minimap_part(disc, db, rows, work, dlcs=()):
    """({"minimap/minimap.json": dict, "screens/minimap/<name>.png": Path}, summary) for the career rows `rows` (names): the disc's
    rows from its own bank, each DLC package's (`dlcs`: DlcDbs) from the package's (whose records use the disc's icon
    definitions: a DlcDb reads the disc's skatercollections)."""
    defs = icon_defs(db.collections("skatercollections"))
    table = row_icons(db, set(rows), defs)
    for d in dlcs:
        table.update(row_icons(d, set(rows) - set(table), defs, base=db))
    pngs = atlas_pngs(disc, work)
    have = {Path(p).stem for p in pngs}
    missing = sorted({r["texture"] for r in table.values() if r["tracked"] and r["texture"] not in have})
    if missing:
        raise Refused("missing", ", ".join(missing), "tracked rows name icons the atlas lacks")
    files = {"minimap/minimap.json": {"version": 1, "icons": defs, "rows": dict(sorted(table.items()))}, **pngs}
    return files, {"icons": len(defs), "rows": len(table), "tracked": sum(r["tracked"] for r in table.values()), "textures": len(pngs)}
