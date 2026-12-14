#!/usr/bin/env python3
"""Generate seven level-99 v96 expansion characters for offline testing (Python 3.9+).

    python generate_roster.py --game DIR --hero D2HERO --server D2_SERVER --out DIR

Supply a classic 1.14d installation, d2hero and a release d2-server executable.
Use a new or empty output directory. Only a successful run promotes pending/
to saves/. The recipes, validation reports and manifest go in evidence/.
"""
import argparse
import csv
import hashlib
import json
import os
import struct
import subprocess
from pathlib import Path
from typing import NamedTuple


class Build(NamedTuple):
    hero_class: str
    code: str
    name: str
    dexterity: int
    first_skill: int
    focus: tuple
    arms: tuple


def unique(name):
    return {"unique": name}


def word(code, name):
    return {"code": code, "runeword": name}


SPIRIT = word("uit", "Spirit")
GRIEF = word("7cr", "Grief")
OAK = word("fla", "Heart of the Oak")
CALL = word("crs", "Call to Arms")

# Class ID also selects the seed. Keep the order of items stable within each recipe.
BUILDS = (
    Build("Amazon", "ama", "StormQuiver", 140, 6, (35, 24, 34, 26, 33),
          (unique("Titan's Revenge"), SPIRIT, unique("Lycander's Aim"), {"code": "aqv"})),
    Build("Sorceress", "sor", "FrostEmber", 60, 36, (64, 39, 47, 61, 65),
          (unique("The Oculus"), SPIRIT, CALL, SPIRIT)),
    Build("Necromancer", "nec", "BoneCaller", 90, 66, (69, 70, 74, 84, 89),
          (unique("Arm of King Leoric"), unique("Homunculus"), unique("Fleshripper"), SPIRIT)),
    Build("Paladin", "pal", "SunOath", 140, 96, (106, 122, 96, 117, 112),
          (GRIEF, unique("Herald of Zakarum"), OAK, SPIRIT)),
    Build("Barbarian", "bar", "IronRoar", 145, 126, (127, 147, 149, 151, 140),
          (GRIEF, GRIEF, unique("Warshrike"), unique("Lacerator"))),
    Build("Druid", "dru", "GaleClaw", 60, 221, (245, 250, 235, 248, 224),
          (OAK, SPIRIT, unique("Ribcracker"))),
    Build("Assassin", "ass", "DuskTalon", 110, 251, (252, 260, 271, 276, 263),
          (unique("Cutthroat1"), unique("Jadetalon"), CALL, SPIRIT)),
)
SEED = 12129900
LAST_PLAYED = 1797033600
SLOTS = "head neck torso weapon shield rring lring belt boots gloves rarm2 larm2".split()
BODY_LOCS = "head neck tors rarm larm rrin lrin belt feet glov rarm larm".split()
WORD_KEYS = {"Chains of Honor": "Bound by Duty", "Grief": "Widowmaker"}


def recipe(build):
    physical = build.code in ("ama", "ass", "bar", "pal")
    head = {"bar": "Arreat's Face", "dru": "Jalal's Mane"}.get(build.code, "Harlequin Crest")
    slots = {
        "head": unique(head), "torso": word("utp", "Chains of Honor"),
        "neck": unique("Highlord's Wrath" if physical else "Mara's Kaleidoscope"),
        "rring": unique("Raven Frost"), "lring": unique("The Stone of Jordan"),
        "gloves": unique("Dracul's Grasp" if physical else "Magefist"),
        "belt": unique("Arachnid Mesh"), "boots": unique("Sandstorm Trek"),
    }
    slots.update(zip(("weapon", "shield", "rarm2", "larm2"), build.arms))
    items = [dict(slot=slot, **item) for slot, item in slots.items()]
    items.extend(dict(belt=i, code=code) for i, code in enumerate(("hp5", "mp5", "rvl", "rvl") * 4))
    items.extend([
        dict(where="inventory", code="tbk"), dict(where="inventory", code="ibk"),
        dict(where="inventory", unique="Hellfire Torch"), dict(where="inventory", unique="Annihilus"),
        dict(where="inventory", code="cm1", count=8, magic=dict(prefix="Shimmering", suffix="of Vita")),
        dict(where="stash", code="box"), dict(where="stash", code="rvl", count=8),
    ])
    ranks = {"all": 1, **{str(k): 20 for k in build.focus[:-1]}, str(build.focus[-1]): 5}
    return {
        "class": build.hero_class, "name": build.name, "level": 99, "expansion": True, "hardcore": False,
        "quests": "all", "waypoints": "all", "difficulty": "hell", "act": 1,
        "attributes": {"strength": 156, "dexterity": build.dexterity}, "skills": ranks,
        "items": items, "gold": 990000, "stash_gold": 2500000,
    }


def require(condition, message):
    if not condition:
        raise ValueError(message)


def checksum(data):
    value = 0
    for i, byte in enumerate(data):
        value = ((value << 1) + (value >> 31) + (0 if 12 <= i < 16 else byte)) & 0xffffffff
    return value


def normalize(path, class_id, name):
    """Validate the generated file before replacing its variable last-played time."""
    require(path.is_file() and not path.is_symlink() and 765 <= path.stat().st_size < 8192,
            f"{path.name}: expected a regular save of 765..8191 bytes")
    data = bytearray(path.read_bytes())
    magic, version, size, check = struct.unpack_from("<4I", data)
    require((magic, version, size) == (0xaa55aa55, 96, len(data)), f"{name}: invalid v96 header")
    require(check == checksum(data), f"{name}: bad generated checksum")
    require(path.stem == name and data[20:36] == name.encode("ascii").ljust(16, b"\0"),
            f"{name}: character name mismatch")
    require((data[36], data[37], data[40], data[43]) == (32, 15, class_id, 99),
            f"{name}: wrong status, progression, class or level")
    struct.pack_into("<I", data, 48, LAST_PLAYED)
    struct.pack_into("<I", data, 12, checksum(data))
    path.write_bytes(data)
    return data


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


class Tools:
    def __init__(self, game, hero, server, out):
        self.game, self.hero, self.server, self.out = game, hero, server, out
        keep = ("PATH", "SYSTEMROOT", "WINDIR", "SYSTEMDRIVE", "COMSPEC", "PATHEXT",
                "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE")
        self.env = {k: v for k, v in os.environ.items() if k.upper() in keep}
        self.env.update(TMP=str(out), TEMP=str(out), TMPDIR=str(out))

    def run(self, *args):
        result = subprocess.run(args, cwd=self.out, env=self.env, capture_output=True, timeout=60)
        if result.returncode:
            detail = (result.stderr + result.stdout).decode(errors="replace")[-1500:]
            raise RuntimeError(f"{args[0]} {args[1]} exited {result.returncode}: {detail}")
        return result.stdout

    def d2hero(self, command, *args):
        return self.run(self.hero, command, "--game", self.game, *args)

    def table(self, name, key):
        raw = self.d2hero("cat", f"data/global/excel/{name}.txt")
        rows = csv.DictReader(raw.decode("latin1").splitlines(), delimiter="\t", quoting=csv.QUOTE_NONE)
        result = {}
        for row in rows:
            fields = {k.lower(): v.strip() for k, v in row.items() if k and v is not None}
            if fields.get(key):
                result[fields[key]] = fields
        require(result, f"missing {key} entries in {name}")
        return result


class GearTables:
    def __init__(self, tools):
        self.bases = {}
        for name in ("weapons", "armor", "misc"):
            self.bases.update(tools.table(name, "code"))
        self.types = tools.table("itemtypes", "code")
        self.words = tools.table("runes", "rune name")
        self.uniques = tools.table("uniqueitems", "index")

    def verify_item(self, build, stats, slot, item, wanted):
        code = item["code"]
        base = self.bases[code]
        label = f"{build.name} {SLOTS[slot - 1]} ({code})"
        require(item["identified"] and item.get("durability", 1) > 0 and item.get("quantity", 1) > 0,
                f"{label}: unusable item")
        require(code == wanted.get("code", code) and item.get("unique") == wanted.get("unique"),
                f"{label}: wrong item")
        kind = self.types[base["type"]]
        require(BODY_LOCS[slot - 1] in (kind["bodyloc1"], kind["bodyloc2"]), f"{label}: wrong slot")
        seen = set()
        while kind:
            require(kind["code"] not in seen, f"{label}: cyclic item type")
            seen.add(kind["code"])
            require(kind.get("class", "") in ("", build.code), f"{label}: wrong class")
            kind = self.types.get(kind.get("equiv1"))

        strength = int(base.get("reqstr") or 0)
        dexterity = int(base.get("reqdex") or 0)
        level = int(base.get("levelreq") or 0)
        if "unique" in wanted:
            special = self.uniques[wanted["unique"]]
            require(code == special["code"], f"{label}: wrong unique base")
            level = max(level, int(special["lvl req"] or 0))
        if "runeword" in wanted:
            key = WORD_KEYS.get(wanted["runeword"], wanted["runeword"])
            row = self.words[key]
            require(item.get("runeword") == key and row["complete"] == "1", f"{label}: wrong runeword")
            runes = [row[f"rune{n}"] for n in range(1, 7) if row.get(f"rune{n}")]
            require(runes and [r["code"] for r in item["socketed"]] == runes, f"{label}: wrong runes")
            level = max(level, *(int(self.bases[r]["levelreq"] or 0) for r in runes))
        require(stats[0] >= strength and stats[2] >= dexterity and stats[12] >= level,
                f"{label}: requires {strength} strength, {dexterity} dexterity and level {level}")
        return dict(slot=SLOTS[slot - 1], code=code, item=wanted.get("unique") or wanted.get("runeword") or item["base"],
                    need_str=strength, need_dex=dexterity, need_level=level, quantity=item.get("quantity"))

    def verify(self, items, class_id, stats, loadout):
        build = BUILDS[class_id]
        equipped = [item for item in items if item["mode"] == 1]
        gear = {item["body_loc"]: item for item in equipped}
        expected = {SLOTS.index(e["slot"]) + 1: e for e in loadout["items"] if "slot" in e}
        require(gear.keys() == expected.keys() and len(gear) == len(equipped), f"{build.name}: wrong slots")
        belt = sorted((e["x"], e["code"]) for e in items if e["mode"] == 2)
        require(belt == sorted((e["belt"], e["code"]) for e in loadout["items"] if "belt" in e),
                f"{build.name}: wrong belt contents")
        torches = [e for e in items if e.get("unique") == "Hellfire Torch" and e["page"] == 1]
        require(len(torches) == 1 and any(s["id"] == 83 and s.get("param", 0) == class_id and s["value"] == 3
                                         for s in torches[0]["stats"][0]), f"{build.name}: wrong class charm")
        if build.code == "ama":
            require(gear[11]["code"] == "am7" and gear[12]["code"] == "aqv" and gear[12]["quantity"] == 350,
                    f"{build.name}: expected bow and full quiver")
        if build.code == "dru":
            require(gear[11]["code"] == "8ls" and 12 not in gear, f"{build.name}: expected two-handed staff")
        return [self.verify_item(build, stats, slot, gear[slot], expected[slot]) for slot in sorted(gear)]


def verify_character(save, build, loadout):
    name = build.name
    require((save["class"], save["name"], save["level"], save["status"], save["progression"])
            == (build.hero_class, name, 99, 32, 15), f"{name}: wrong character")
    require(save["difficulty"] == "000080" and save["waypoints"] == ["7fffffffff"] * 3,
            f"{name}: wrong difficulty or waypoints")
    require(not save["merc_items"] and not save["corpses"] and not save["tail_bytes"],
            f"{name}: unexpected mercenary items, corpses or trailing data")
    stats = {s["id"]: s["value"] for s in save["stats"]}
    require(len(stats) == len(save["stats"]), f"{name}: duplicate character stats")
    require(all(stats[i] == stats[i + 1] > 0 for i in (6, 8, 10)), f"{name}: expected full resources")
    require((stats[0], stats[2], stats[12], stats[13]) == (156, build.dexterity, 99, 3520485254),
            f"{name}: wrong attributes, level or experience")
    require((stats[14], stats[15]) == (loadout["gold"], loadout["stash_gold"]), f"{name}: wrong gold")
    skills = {s["id"]: s["rank"] for s in save["skills"]}
    expected = {i: loadout["skills"].get(str(i), 1) for i in range(build.first_skill, build.first_skill + 30)}
    require(len(save["skills"]) == 30 and sum(skills.values()) == 110 and skills == expected,
            f"{name}: wrong skills or ranks")
    return stats


def verify_server_stats(saved, stats, name):
    base = {}
    for line in saved.decode().splitlines():
        if line.startswith("base\t"):
            fields = dict(f.split("=", 1) for f in line.split("\t")[1:])
            stat = int(fields["id"])
            require(stat not in base and fields["layer"] == "0", f"{name}: unexpected base stat {stat}")
            base[stat] = int(fields["raw"], 16)
    require(base == stats, f"{name}: server base stats differ from d2hero ({base} vs {stats})")


def generate_one(tools, tables, class_id, path):
    build = BUILDS[class_id]
    name = build.name
    loadout = recipe(build)
    evidence = tools.out / "evidence"
    spec = evidence / f"{name}.json"
    write_json(spec, loadout)
    result = tools.d2hero("gen", spec.relative_to(tools.out), "--seed", str(SEED + class_id), "-o", path)
    (evidence / f"{name}.gen.txt").write_bytes(result)
    data = normalize(tools.out / path, class_id, name)
    dump = tools.d2hero("dump", path)
    (evidence / f"{name}.dump.json").write_bytes(dump)
    save = json.loads(dump)
    stats = verify_character(save, build, loadout)
    gear = tables.verify(save["items"], class_id, stats, loadout)

    msg = tools.run(tools.server, "check-save", path).decode().strip()
    require(msg == f'version=96 bytes={len(data)} name="{name}" class={class_id} level=99 status=0x20',
            f"{name}: unexpected check-save response: {msg}")
    saved = tools.run(tools.server, "check-save", "--saved-stats", "--data-dir", tools.game, "--data", "legacy", path)
    (evidence / f"{name}.stats.txt").write_bytes(saved)
    verify_server_stats(saved, stats, name)
    print(msg, flush=True)
    return dict(name=name, hero_class=build.hero_class, sha256=hashlib.sha256(data).hexdigest(),
                checksum=f"{checksum(data):08x}", server=msg, hp=stats[6] / 256, mana=stats[8] / 256,
                strength=stats[0], dexterity=stats[2], skills=[s for s in save["skills"] if s["rank"] > 1], gear=gear)


def generate(tools):
    out = tools.out
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        raise FileExistsError(f"Choose a new or empty --out directory: {out}")
    pending = out / "pending"
    pending.mkdir()
    (out / "evidence").mkdir()
    tables = GearTables(tools)
    paths = [Path("pending") / f"{b.name}.d2s" for b in BUILDS]
    require(len(set(paths)) == len(paths) == 7, "expected seven different characters")
    results = [generate_one(tools, tables, i, path) for i, path in enumerate(paths)]
    rt = tools.d2hero("roundtrip", *paths).decode()
    print(rt, flush=True)
    exact = [line for line in rt.splitlines() if line.startswith("EXACT ")]
    expected = [f"EXACT {path} ({(out / path).stat().st_size} bytes)" for path in paths]
    require(sorted(exact) == sorted(expected), "expected an exact round trip for each save")
    require(set(pending.iterdir()) == {out / p for p in paths}, "unexpected files in pending")
    for path, result in zip(paths, results):
        require(not (out / path).is_symlink() and sha(out / path) == result["sha256"],
                f"{path}: changed during validation")
    write_json(out / "evidence" / "manifest.json", dict(hero_sha256=sha(tools.hero), server_sha256=sha(tools.server),
                                                        results=results, roundtrip=rt))
    pending.rename(out / "saves")
    print("READY", out / "saves")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--game", type=Path, required=True, help="installed classic game directory")
    parser.add_argument("--hero", type=Path, required=True, help="d2hero executable")
    parser.add_argument("--server", type=Path, required=True, help="release d2-server executable")
    parser.add_argument("--out", type=Path, default=Path.cwd(), help="new or empty directory (default: current)")
    args = parser.parse_args()
    if not args.game.is_dir() or not args.hero.is_file() or not args.server.is_file():
        parser.error("expected a game directory and two executable files")
    try:
        generate(Tools(args.game.resolve(), args.hero.resolve(), args.server.resolve(), args.out.resolve()))
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired, KeyError, IndexError, TypeError) as err:
        parser.exit(1, f"generate_roster: {err}\n")


if __name__ == "__main__":
    main()
