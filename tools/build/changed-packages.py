#!/usr/bin/env python3
"""Print the workspace packages affected by changes since a Git revision."""

import argparse
import json
import os
from collections import defaultdict
from pathlib import Path
import subprocess
import sys


def git(*args, cwd=None):
    return subprocess.check_output(["git", *args], cwd=cwd)


def changed_paths(root, base):
    commit = git(
        "rev-parse", "--verify", "--end-of-options", f"{base}^{{commit}}", cwd=root
    ).strip().decode("ascii")
    diff = ("diff", "--name-only", "-z", "--no-renames", "--ignore-submodules=none")
    paths = set()
    for args in (
        (*diff, commit, "HEAD", "--"),
        (*diff, "--cached", "HEAD", "--"),
        (*diff, "--"),
        ("ls-files", "--others", "--exclude-standard", "-z", "--"),
    ):
        # Keep all layers separately: a working-tree edit can undo an index change.
        paths.update(Path(os.fsdecode(path)) for path in git(*args, cwd=root).split(b"\0") if path)
    return paths


def shared(path):
    # These build and test inputs have cross-package consumers that aren't
    # represented in Cargo's dependency graph.
    return (
        len(path.parts) == 1
        or ".cargo" in path.parts
        or path.name in {"clippy.toml", ".clippy.toml", "rust-toolchain", "rust-toolchain.toml"}
        or path.suffix in {".css", ".wgsl", ".ttf"}
        or path.parts[:2] == ("app", "aiden-web")
        or path in {
            Path("app/aiden-extensions/types/aiden.d.luau"),
            Path("lib/term/tests/fixtures/tsp/shell.json"),
            Path("app/aiden/goldens/fixtures/files/report.docx"),
        }
    )


def affected_packages(root, paths, metadata):
    """Return affected names, or None if a workspace-wide run is needed."""
    members = set(metadata["workspace_members"])
    packages = {
        Path(package["manifest_path"]).parent: package
        for package in metadata["packages"]
        if package["id"] in members
    }
    pending = set()
    for path in paths:
        for directory in (root / path).parents:
            if directory == root:
                return None
            if directory in packages:
                pending.add(directory)
                break
        else:
            return None

    reverse = defaultdict(set)
    for directory, package in packages.items():
        for dependency in package["dependencies"]:
            # Unlike the resolved graph, these declarations include dev/build,
            # platform-specific and disabled optional path dependencies.
            if path := dependency.get("path"):
                provider = Path(path)
                if provider in packages:
                    reverse[provider].add(directory)

    affected = set(pending)
    while pending:
        newly_affected = reverse[pending.pop()] - affected
        pending.update(newly_affected)
        affected.update(newly_affected)
    return sorted({packages[directory]["name"] for directory in affected})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", help="Git revision to compare with")
    args = parser.parse_args()
    try:
        root = Path(os.fsdecode(git("rev-parse", "--show-toplevel").removesuffix(b"\n"))).resolve()
        paths = changed_paths(root, args.base)
    except (OSError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"{parser.prog}: cannot determine changes: {error}\n")
    if not paths:
        return
    if any(map(shared, paths)):
        print("Workspace-wide run: shared inputs changed.", file=sys.stderr)
        print("all")
        return

    try:
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--format-version", "1", "--locked", "--offline", "--no-deps"],
            cwd=root,
        ))
    except (OSError, subprocess.CalledProcessError, ValueError) as error:
        print(f"{parser.prog}: cannot load workspace metadata: {error}", file=sys.stderr)
        print("all")
        return

    names = affected_packages(root, paths, metadata)
    if names is None:
        print("Workspace-wide run: changes outside current workspace packages.", file=sys.stderr)
        print("all")
    elif names:
        print("\n".join(names))


if __name__ == "__main__":
    main()
