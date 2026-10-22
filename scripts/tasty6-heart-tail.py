#!/usr/bin/env python3
"""Pretty-print the two-clock heart JSONL or the latest heart.json snapshot."""

from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path


def compact(snapshot: dict) -> str:
    source = snapshot.get("source") or {}
    mag = snapshot.get("magazine") or {}
    hot = snapshot.get("hot") or {}
    focus = snapshot.get("focus") or {}
    sim = snapshot.get("sim") or {}
    traces = snapshot.get("traces") or []
    primaries = ",".join(
        f"{item.get('symbol')}={item.get('primary')}"
        for item in traces
        if item.get("primary")
    )
    reasons = mag.get("blockedReasons") or {}
    reason_text = ",".join(f"{k}:{v}" for k, v in list(reasons.items())[:4])
    return (
        f"{snapshot.get('now', '')} "
        f"clk={snapshot.get('clock')} "
        f"rec={source.get('records')} lag={source.get('lagMs')}ms "
        f"recov={source.get('recovering')} sim={source.get('simulationActive')} "
        f"mode={source.get('performanceMode')} "
        f"w/h/a={len(focus.get('watch') or [])}/{len(focus.get('hot') or [])}/{len(focus.get('attack') or [])} "
        f"mag t/s/b={mag.get('tickets')}/{mag.get('staged')}/{mag.get('blocked')} "
        f"[{reason_text}] "
        f"fires={hot.get('fires')} sub={hot.get('submissions')} "
        f"sel/fill={sim.get('selected')}/{sim.get('filled')} "
        f"{primaries}"
    )


def follow_jsonl(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.touch(exist_ok=True)
    with path.open() as handle:
        handle.seek(0, 2)
        while True:
            line = handle.readline()
            if not line:
                time.sleep(0.2)
                continue
            try:
                print(compact(json.loads(line)), flush=True)
            except json.JSONDecodeError:
                continue


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "path",
        nargs="?",
        default="/tmp/tasty6-heart/heart.jsonl",
        help="heart.jsonl to follow, or heart.json to print once",
    )
    args = parser.parse_args()
    path = Path(args.path)
    if path.suffix == ".json" and path.is_file():
        print(compact(json.loads(path.read_text())))
        return 0
    follow_jsonl(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
