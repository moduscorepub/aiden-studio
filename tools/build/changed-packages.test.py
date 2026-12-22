#!/usr/bin/env python3
"""Run with python3 tools/build/changed-packages.test.py; does not need Cargo."""

from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().with_name("changed-packages.py")
SELECTOR = runpy.run_path(str(SCRIPT))


class ChangedPackagesTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.git("init", "-q")
        self.git("config", "user.name", "Fixture")
        self.git("config", "user.email", "fixture@example.invalid")
        self.write(".gitignore", "*.ignored\n")
        self.write("crates/core/src/old\nname.rs")
        self.write("crates/top/src/remove.rs", "delete me\n")
        self.base = self.commit_tree()

    def git(self, *args):
        return SELECTOR["git"](*args, cwd=self.root)

    def commit_tree(self, *parents):
        self.git("add", "--all")
        tree = self.git("write-tree").strip().decode("ascii")
        commit = self.git("commit-tree", tree, *parents, "-m", "fixture").strip().decode("ascii")
        self.git("update-ref", "HEAD", commit)
        return commit

    def write(self, name, text="fixture\n"):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return path

    def metadata(self):
        def dependency(name, **kwargs):
            return {"path": str(self.root / "crates" / name), **kwargs}

        edges = {
            "core": [],
            "middle": [dependency("core", rename="renamed", optional=True, target="cfg(windows)")],
            "top": [dependency("middle", kind="dev")],
            "tool": [dependency("core", kind="build")],
            "unrelated": [{"name": "core", "path": None}],
        }
        return {
            "workspace_members": list(edges),
            "packages": [
                {
                    "id": name,
                    "name": name,
                    "manifest_path": str(self.root / "crates" / name / "Cargo.toml"),
                    "dependencies": dependencies,
                }
                for name, dependencies in edges.items()
            ],
        }

    def test_direct_and_transitive_reverse_dependencies(self):
        select = SELECTOR["affected_packages"]
        self.assertEqual(
            select(self.root, {Path("crates/core/src/lib.rs")}, self.metadata()),
            ["core", "middle", "tool", "top"],
        )
        self.assertIsNone(select(self.root, {Path("crates/core-extra/src/lib.rs")}, self.metadata()))

    def test_committed_rename_staged_deletion_and_worktree_changes(self):
        renamed = self.root / "crates/unrelated/src/new name.rs"
        renamed.parent.mkdir(parents=True)
        (self.root / "crates/core/src/old\nname.rs").rename(renamed)
        self.commit_tree("-p", self.base)
        self.git("rm", "--", "crates/top/src/remove.rs")
        self.write("crates/top/src/remove.rs")  # Recreate a staged deletion in the worktree.
        self.write("crates/unrelated/src/new name.rs", "changed\n")
        self.write("crates/tool/src/untracked.rs")
        self.write("crates/core/skip.ignored")
        local_changes = {
            Path("crates/unrelated/src/new name.rs"),
            Path("crates/top/src/remove.rs"),
            Path("crates/tool/src/untracked.rs"),
        }
        changed_paths = SELECTOR["changed_paths"]
        self.assertEqual(changed_paths(self.root, "HEAD"), local_changes)
        self.assertEqual(
            changed_paths(self.root, self.base),
            local_changes | {Path("crates/core/src/old\nname.rs")},
        )

    def test_cli_clean_and_shared_input(self):
        def run():
            return subprocess.run(
                [sys.executable, str(SCRIPT), "HEAD"], cwd=self.root,
                capture_output=True, text=True, check=True,
            ).stdout

        self.assertEqual(run(), "")
        self.write("crates/core/styles/linked.css")
        self.assertEqual(run(), "all\n")


if __name__ == "__main__":
    unittest.main()
