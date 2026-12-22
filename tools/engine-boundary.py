#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Report how well the framework/app boundary holds.

Framework crates live in `lib/`, Aiden's in `app/`. Checks two things for every
framework crate:

1. Dependency rules over normal and build dependencies: a framework crate may
   depend only on other framework crates. Any other workspace package (`app/`,
   `sdk/`, tools) is a violation. Dev-dependencies breaking the same rule are
   reported separately as warnings.
2. App names in each crate's `src/`: case-insensitive word matches of the app
   names below (`_`, `-` and `::` count as word boundaries, so `aiden_lens`
   matches) plus the literal `ca.rbc.aidenstudio`. Test code is skipped: `tests/`
   directories, files named `tests.rs` and `#[cfg(test)] mod name { ... }`
   blocks. Hits on comment lines are counted; hits in code are listed.

Usage: uv run tools/engine-boundary.py [--strict] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LIB = ROOT / "lib"

APP_NAMES = re.compile(
	r"(?<![A-Za-z0-9])(?:aiden-studio-icons|aiden_studio_icons|aiden-companion|aiden_companion|aiden-lens|aiden_lens|aiden-surface|aiden_surface|aiden-extensions|aiden_extensions|aiden-prompt|aiden_prompt|aiden-acpchat|aiden_acpchat|aiden-ask|aiden_ask|aiden-docs|aiden_docs|aiden-tray|aiden_tray|aiden-web|aiden_web)(?![A-Za-z0-9])",
	re.IGNORECASE,
)
BUNDLE_PREFIX = "ca.rbc.aidenstudio"

CFG_TEST = re.compile(r"#\[cfg\(test\)\]")
MOD_OPEN = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{")
MOD_DECL = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*;")


@dataclass
class Edge:
	"""A dependency edge that breaks the boundary rules."""

	crate: str
	dep: str
	kind: str


@dataclass
class Hit:
	"""An app-name match in a framework crate's source."""

	crate: str
	path: str
	line: int
	kind: str
	text: str


def metadata() -> dict:
	"""Run `cargo metadata` for the workspace without resolving dependencies."""
	out = subprocess.run(
		["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"],
		cwd=ROOT,
		check=True,
		capture_output=True,
		text=True,
	)
	return json.loads(out.stdout)


def framework_crates(packages: dict[str, dict]) -> list[str]:
	"""The workspace packages whose manifests live in `lib/`, sorted."""
	return sorted(n for n, p in packages.items() if Path(p["manifest_path"]).resolve().is_relative_to(LIB))


def check_deps(packages: dict[str, dict], framework: list[str]) -> tuple[list[Edge], list[Edge]]:
	"""Return (violations, dev-dependency warnings) for every framework crate."""
	allowed = set(framework)
	violations: list[Edge] = []
	warnings: list[Edge] = []
	for name in framework:
		seen: set[tuple[str, str]] = set()
		for dep in packages[name]["dependencies"]:
			dep_name = dep["name"]
			kind = dep["kind"] or "normal"
			if dep_name == name or dep_name not in packages or dep_name in allowed:
				continue
			if (dep_name, kind) in seen:
				continue
			seen.add((dep_name, kind))
			edge = Edge(name, dep_name, kind)
			(warnings if kind == "dev" else violations).append(edge)
	return violations, warnings


def scan_file(crate: str, path: Path) -> list[Hit]:
	"""Find app names in one source file, skipping `#[cfg(test)]` modules."""
	try:
		text = path.read_text(encoding="utf-8")
	except (UnicodeDecodeError, OSError):
		return []
	if "\0" in text:
		return []
	rust = path.suffix == ".rs"
	rel = path.relative_to(ROOT).as_posix()
	hits: list[Hit] = []
	pending_test = False
	skip_depth = 0
	in_block_comment = False
	for number, line in enumerate(text.splitlines(), start=1):
		if rust:
			if skip_depth > 0:
				skip_depth += line.count("{") - line.count("}")
				continue
			if CFG_TEST.search(line):
				pending_test = True
				rest = line[CFG_TEST.search(line).end() :]
				if MOD_OPEN.match(rest):
					skip_depth = rest.count("{") - rest.count("}")
					pending_test = False
					if skip_depth > 0:
						continue
				elif rest.strip():
					pending_test = False
			elif pending_test:
				stripped = line.strip()
				if MOD_OPEN.match(line):
					skip_depth = line.count("{") - line.count("}")
					pending_test = False
					if skip_depth > 0:
						continue
				elif MOD_DECL.match(line):
					pending_test = False
				elif stripped and not stripped.startswith(("#[", "//")):
					pending_test = False
		stripped = line.lstrip()
		comment = in_block_comment or stripped.startswith(("//", "/*"))
		if in_block_comment:
			if "*/" in line:
				in_block_comment = False
		elif stripped.startswith("/*") and "*/" not in stripped[2:]:
			in_block_comment = True
		if not (APP_NAMES.search(line) or BUNDLE_PREFIX in line):
			continue
		hits.append(Hit(crate, rel, number, "comment" if comment else "code", line.strip()))
	return hits


def scan_crate(crate: str, manifest: Path) -> list[Hit]:
	"""Scan a crate's `src/` tree, skipping `tests/` directories and `tests.rs` files."""
	src = manifest.parent / "src"
	if not src.is_dir():
		return []
	hits: list[Hit] = []
	for path in sorted(src.rglob("*")):
		if not path.is_file() or path.name == "tests.rs":
			continue
		if "tests" in path.relative_to(src).parts[:-1]:
			continue
		hits.extend(scan_file(crate, path))
	return hits


def main() -> int:
	"""Parse arguments, run both checks and print the report."""
	parser = argparse.ArgumentParser(description="Report framework/app boundary violations.")
	parser.add_argument("--strict", action="store_true", help="exit 1 on any dependency violation or code hit")
	parser.add_argument("--json", action="store_true", help="print a machine-readable report")
	args = parser.parse_args()

	packages = {p["name"]: p for p in metadata()["packages"]}
	framework = framework_crates(packages)
	violations, warnings = check_deps(packages, framework)
	hits: list[Hit] = []
	for name in framework:
		hits.extend(scan_crate(name, Path(packages[name]["manifest_path"])))

	counts = {name: {"comment": 0, "code": 0} for name in framework}
	for hit in hits:
		counts[hit.crate][hit.kind] += 1
	code_hits = [h for h in hits if h.kind == "code"]
	comment_hits = len(hits) - len(code_hits)

	if args.json:
		report = {
			"violations": [vars(e) for e in violations],
			"dev_warnings": [vars(e) for e in warnings],
			"app_names": counts,
			"code_hits": [{k: v for k, v in vars(h).items() if k != "kind"} for h in code_hits],
			"totals": {
				"violations": len(violations),
				"dev_warnings": len(warnings),
				"code_hits": len(code_hits),
				"comment_hits": comment_hits,
			},
		}
		json.dump(report, sys.stdout, indent=2)
		print()
	else:
		print("Dependency violations:")
		for e in violations:
			print(f"  {e.crate} -> {e.dep} ({e.kind})")
		if not violations:
			print("  none")
		print("Dev-dependency warnings:")
		for e in warnings:
			print(f"  {e.crate} -> {e.dep} ({e.kind})")
		if not warnings:
			print("  none")
		print("App names (code / comment):")
		for name in framework:
			c = counts[name]
			if c["code"] or c["comment"]:
				print(f"  {name}: {c['code']} code, {c['comment']} comment")
		if not hits:
			print("  none")
		if code_hits:
			print("Code hits:")
			for h in code_hits:
				print(f"  {h.path}:{h.line}: {h.text}")
		print(
			f"Summary: {len(violations)} dependency violations, {len(warnings)} dev-dependency warnings, "
			f"{len(code_hits)} code hits, {comment_hits} comment hits across {len(framework)} framework crates"
		)

	if args.strict and (violations or code_hits):
		return 1
	return 0


if __name__ == "__main__":
	sys.exit(main())
