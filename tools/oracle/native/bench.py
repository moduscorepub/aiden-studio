#!/usr/bin/env python3
"""Sample existing release binaries; report median-of-rounds ratios (new/old).

Build the candidate pipeline binary with:
  cargo build --release -p aiden-ui --example pipeline_bench
Build the optional candidate SVG test binary and use Cargo's printed path:
  cargo test --release -p aiden-svg-gfx --test svg --no-run

  python3 tools/oracle/native/bench.py run --pipeline PATH --svg-test PATH > new.json
  python3 tools/oracle/native/bench.py run --pipeline OLD_PATH > old.json
  python3 tools/oracle/native/bench.py ratio old.json new.json

Use preserved binaries on the same machine and label the result with their
actual provenance. If an SVG baseline binary is needed, compile svg-bench.rs
unchanged as a aiden-svg-gfx integration test on the starting revision and
pass that test binary to run as well. run always supplies today's fixture to
both binaries; ratio requires matching settings and only pairs measured rows.
"""

import argparse
import hashlib
import json
import os
import re
import statistics
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
FIXTURE = HERE / "fixtures" / "filters.svg"
PIPELINE = ("restyle_leaf", "layout", "scene_scroll")
SVG = ("svg_parse",)
ITERS, WARMUP = 13, 3


def run(args):
    rounds = defaultdict(list)
    env = {**os.environ, "AIDEN_SVG_BENCH_SOURCE": str(FIXTURE)}

    def collect(command, names):
        output = subprocess.check_output(command, text=True, env=env)
        rows = [json.loads(row) for row in re.findall(r'(\{"name":[^\n]+\})', output)]
        if [row["name"] for row in rows] != list(names):
            raise RuntimeError(f"missing benchmark rows for {names}:\n{output}")
        for row in rows:
            rounds[row["name"]].append(row["median_ms"])

    for _ in range(args.rounds):
        for name in PIPELINE:
            collect([str(args.pipeline.resolve()), "--filter", name, "--iters", str(ITERS), "--warmup", str(WARMUP)], [name])
        if args.svg_test:
            collect([str(args.svg_test.resolve()), "svg_microbench", "--ignored", "--nocapture"], SVG)
    json.dump({
        "label": args.label,
        "pipeline": str(args.pipeline.resolve()),
        "svg_test": str(args.svg_test.resolve()) if args.svg_test else None,
        "rounds": args.rounds,
        "pipeline_iters": ITERS,
        "pipeline_warmup": WARMUP,
        "svg_fixture_sha256": hashlib.sha256(FIXTURE.read_bytes()).hexdigest() if args.svg_test else None,
        "median_ms_by_round": rounds,
    }, sys.stdout, indent=2)
    print()


def ratio(args):
    old, new = (json.loads(path.read_text()) for path in (args.old, args.new))
    for key in ("rounds", "pipeline_iters", "pipeline_warmup", "svg_fixture_sha256"):
        if old[key] is not None and new[key] is not None and old[key] != new[key]:
            raise ValueError(f"cannot compare different {key}: {old[key]} vs {new[key]}")
    print(f"{'workload':<16} {old['label']:>18} {new['label']:>18}   new/old")
    for name in (*PIPELINE, *SVG):
        a, b = (data["median_ms_by_round"].get(name) for data in (old, new))
        if not a or not b:
            print(f"{name:<16} not paired")
            continue
        x, y = statistics.median(a), statistics.median(b)
        print(f"{name:<16} {x:>15.5f} ms {y:>15.5f} ms   {y / x:.3f}x")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    collect = commands.add_parser("run")
    collect.add_argument("--pipeline", type=Path, required=True)
    collect.add_argument("--svg-test", type=Path)
    collect.add_argument("--label", default="unlabeled")
    collect.add_argument("--rounds", type=int, default=3, choices=range(1, 10))
    compare = commands.add_parser("ratio")
    compare.add_argument("old", type=Path)
    compare.add_argument("new", type=Path)
    args = parser.parse_args()
    (run if args.command == "run" else ratio)(args)


if __name__ == "__main__":
    main()
