#!/usr/bin/env python3
"""Validate packaged defaults and their links without a running desktop or daemon."""
from pathlib import Path
import csv
import datetime
import json
import tomllib
import configparser

root = Path(__file__).resolve().parents[1]
defaults = root / "defaults"
for path in root.glob("**/*.json"):
    if not path.is_relative_to(root / "target"):
        json.loads(path.read_text())
for path in [*root.glob("crates/*/Cargo.toml"), root / "Cargo.toml", defaults/"settings.toml"]:
    tomllib.loads(path.read_text())
acts = json.loads((defaults / "acts.json").read_text())
seasons = json.loads((defaults / "seasons.json").read_text())
groups = list(acts["roles"].values())
for pool in acts["pools"]:
    assert pool["weight"] > 0
    groups.append(pool["ids"])
for slot in acts["slots"]:
    assert 0 <= slot["start"] < slot["end"] <= 1440
    groups.append(slot["ids"])
for season in seasons:
    assert datetime.date.fromisoformat(season["start"]) <= datetime.date.fromisoformat(season["end"])
    groups.append(season["ids"])
assert {name for group in groups for name in group} == set(acts["actions"])
with open(root / "tests/fixtures/animation-bounds.csv", encoding="utf-8-sig") as f:
    rows = list(csv.reader(f))[1:]
assert len(rows) == 106
for phase, name, tier, _, _, lo, hi, _ in rows:
    if phase == "排除":
        assert name not in acts["actions"]
        continue
    a = acts["actions"][name]
    assert a["source"] == name + ".webm"
    assert a["bounds"] == [int(lo),int(hi)]
    assert a["tier"] == ("core" if tier == "核心" else "pool")
for limit, (count, frames) in enumerate([(13,1300),(31,2500),(54,3650),(81,5000),(89,5400)]):
    included = [a for a in acts["actions"].values() if a["phase"] <= limit]
    assert len(included) == count
    assert sum(100 if a["tier"] == "core" else 50 for a in included) == frames
for unit in (root / "systemd").glob("*.service"):
    cfg = configparser.ConfigParser(interpolation=None)
    cfg.read(unit)
    assert cfg["Service"]["ExecStart"].startswith("%h/.local/bin/loqpal ")
    if unit.name != "loqpal-backend.service":
        assert "Install" not in cfg
for d in ("plasma/contents/ui", "quickshell", "dms"):
    assert (root/"frontends"/d/"shared").resolve() == root/"qml/shared"
print("Resource references, calendar, asset tiers, unit paths and package layouts OK")
