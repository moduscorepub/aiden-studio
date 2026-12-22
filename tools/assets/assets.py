# /// script
# requires-python = ">=3.11"
# ///
"""Aiden's binary test fixtures, reference images and documentation figures.

The repository stores none of them (the few binaries builds embed, such as
the app icons, the tray mark, Clawdi's sounds and the fonts, are regular Git
files, not assets). Each lives on cdn.aiden.rbc.com under its
SHA-256 (`https://cdn.aiden.rbc.com/assets/<sha256>`), so a name always
means the same bytes and objects are never replaced or deleted: every commit
fetches what its own manifest names. .gitignore keeps the fetched files out of
Git.

tools/assets/manifest.tsv lists them, one per line, sorted by path:

    <sha256>\t<size in bytes>\t<path from the repository root>

Lines starting with `#` are comments.

Commands (python3 tools/assets/assets.py CMD, Python 3.11+, stdlib only):

    fetch [PREFIX...]  download every asset (or those under the PREFIXes,
                       e.g. `lib app docs/src/figures`) whose file is missing
                       or differs from the manifest, verifying size and
                       SHA-256 (`just assets`). AIDEN_ASSETS_URL overrides the
                       base URL.
    check              verify every asset offline; exit 1 listing the
                       missing and mismatched ones.
    record PATH...     hash the files and add or update their entries.
    upload             send the objects the bucket lacks with rclone
                       (`just assets-upload`, needs write access to the
                       aiden-cdn bucket). AIDEN_ASSETS_REMOTE overrides the
                       rclone destination.

Adding or changing an asset: write the file, `record` it, `upload`, then
commit manifest.tsv.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import secrets
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "tools/assets/manifest.tsv"
HEADER = (
    "# Aiden's binary assets, fetched from cdn.aiden.rbc.com/assets/<sha256> by\n"
    "# `python3 tools/assets/assets.py fetch` (`just assets`).\n"
    "# sha256<TAB>size<TAB>path, sorted by path; `assets.py record PATH...` writes it.\n"
)
BASE_URL = os.environ.get("AIDEN_ASSETS_URL", "https://cdn.aiden.rbc.com/assets").rstrip("/")
REMOTE = os.environ.get("AIDEN_ASSETS_REMOTE", "aiden-cdn:aiden-cdn/aiden/assets").rstrip("/")
JOBS = 16
ATTEMPTS = 4
USER_AGENT = "aiden-assets/1 (+https://github.rbc.com/aiden/aiden-studio)"


@dataclass(frozen=True)
class Asset:
    sha256: str
    size: int
    path: str

    @property
    def file(self) -> Path:
        return ROOT / self.path


class Failed(Exception):
    pass


def load() -> dict[str, Asset]:
    assets = {}
    for n, line in enumerate(MANIFEST.read_text().splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        try:
            sha, size, path = line.split("\t")
            assets[path] = Asset(sha, int(size), path)
        except ValueError:
            sys.exit(f"{MANIFEST.relative_to(ROOT)}:{n}: expected sha256<TAB>size<TAB>path")
    return assets


def save(assets: dict[str, Asset]) -> None:
    lines = [f"{a.sha256}\t{a.size}\t{a.path}\n" for a in sorted(assets.values(), key=lambda a: a.path)]
    tmp = MANIFEST.with_name(MANIFEST.name + ".tmp")
    tmp.write_text(HEADER + "".join(lines))
    tmp.replace(MANIFEST)


def digest(path: Path) -> str:
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def problem(asset: Asset) -> str | None:
    """Why the file is not the asset, or None when it is."""
    try:
        size = asset.file.stat().st_size
    except FileNotFoundError:
        return "missing"
    if size != asset.size:
        return f"size {size}, expected {asset.size}"
    if digest(asset.file) != asset.sha256:
        return "SHA-256 differs"
    return None


def select(assets: dict[str, Asset], prefixes: list[str]) -> list[Asset]:
    roots = [p.removeprefix("./").rstrip("/") for p in prefixes]
    if not roots or "" in roots or "." in roots:
        return list(assets.values())
    chosen = [a for a in assets.values() if any(a.path == r or a.path.startswith(r + "/") for r in roots)]
    unmatched = [r for r in roots if not any(a.path == r or a.path.startswith(r + "/") for a in chosen)]
    if unmatched:
        sys.exit(f"assets: no asset under {', '.join(unmatched)}")
    return chosen


def download(asset: Asset) -> None:
    """Fetch the asset into place: temp file beside it, verified, renamed."""
    url = f"{BASE_URL}/{asset.sha256}"
    asset.file.parent.mkdir(parents=True, exist_ok=True)
    tmp = asset.file.with_name(f".{asset.file.name}.{secrets.token_hex(4)}.part")
    error = ""
    for attempt in range(ATTEMPTS):
        if attempt:
            time.sleep(2**attempt)
        try:
            request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
            h = hashlib.sha256()
            size = 0
            with urllib.request.urlopen(request, timeout=60) as response, open(tmp, "xb") as out:
                while chunk := response.read(1 << 20):
                    h.update(chunk)
                    size += len(chunk)
                    out.write(chunk)
            if size != asset.size or h.hexdigest() != asset.sha256:
                error = f"{url} sent {size} bytes with SHA-256 {h.hexdigest()}"
                continue
            tmp.replace(asset.file)
            return
        except urllib.error.HTTPError as e:
            error = f"{url}: HTTP {e.code}"
            if 400 <= e.code < 500 and e.code not in (408, 429):
                break
        except (OSError, urllib.error.URLError) as e:
            error = f"{url}: {e}"
        finally:
            tmp.unlink(missing_ok=True)
    raise Failed(error)


def fetch(prefixes: list[str]) -> int:
    chosen = select(load(), prefixes)

    def one(asset: Asset) -> tuple[Asset, bool, str | None]:
        if problem(asset) is None:
            return asset, False, None
        try:
            download(asset)
            return asset, True, None
        except Failed as e:
            return asset, False, str(e)

    fetched = 0
    failures = []
    with ThreadPoolExecutor(JOBS) as pool:
        for asset, got, error in pool.map(one, chosen):
            if error:
                failures.append(f"  {asset.path}: {error}")
            elif got:
                fetched += 1
                print(f"fetched {asset.path}", flush=True)
    print(f"assets: {fetched} fetched, {len(chosen) - fetched - len(failures)} up to date", file=sys.stderr)
    if failures:
        print(f"assets: {len(failures)} failed:", *failures, sep="\n", file=sys.stderr)
        return 1
    return 0


def check() -> int:
    assets = list(load().values())
    with ThreadPoolExecutor(JOBS) as pool:
        bad = [f"  {a.path}: {why}" for a, why in zip(assets, pool.map(problem, assets)) if why]
    if bad:
        print(
            f"assets: {len(bad)} of {len(assets)} not as the manifest says (`just assets` fetches them):",
            *bad,
            sep="\n",
            file=sys.stderr,
        )
        return 1
    print(f"assets: {len(assets)} ok", file=sys.stderr)
    return 0


def record(paths: list[str]) -> int:
    assets = load()
    files = []
    for arg in paths:
        file = Path(arg).resolve()
        if not file.is_file():
            sys.exit(f"assets: {arg} is not a file")
        if not file.is_relative_to(ROOT):
            sys.exit(f"assets: {arg} is outside the repository")
        files.append(file)
        changed = []
    for file in files:
        path = file.relative_to(ROOT).as_posix()
        asset = Asset(digest(file), file.stat().st_size, path)
        if assets.get(path) != asset:
            assets[path] = asset
            changed.append(asset)
    save(assets)
    # `<source>:<line>:<pattern>\t<path>`; no pattern or a `!` one: not ignored.
    ignores = subprocess.run(
        ["git", "-C", str(ROOT), "check-ignore", "--verbose", "--non-matching", "--no-index"]
        + [f.relative_to(ROOT).as_posix() for f in files],
        capture_output=True,
        text=True,
    ).stdout
    for line in ignores.splitlines():
        source, path = line.split("\t", 1)
        pattern = source.split(":", 2)[2]
        if not pattern or pattern.startswith("!"):
            print(f"assets: warning: .gitignore does not ignore {path}; Git would commit it", file=sys.stderr)
    for asset in changed:
        print(f"{asset.sha256}\t{asset.size}\t{asset.path}")
    print(
        f"assets: {len(changed)} new or changed; `just assets-upload` sends those the CDN lacks"
        if changed
        else "assets: manifest unchanged",
        file=sys.stderr,
    )
    return 0


def upload() -> int:
    """Stage the objects the bucket lacks as hard links named by SHA-256 and
    `rclone copy` them: names are content hashes, so `--immutable` refuses to
    replace an object with other bytes and nothing is ever deleted."""
    assets = list(load().values())
    listing = subprocess.run(["rclone", "lsf", "--files-only", REMOTE], capture_output=True, text=True)
    # Exit 3: directory not found (nothing uploaded yet).
    if listing.returncode not in (0, 3):
        sys.exit(f"assets: rclone lsf {REMOTE} failed:\n{listing.stderr}")
    present = set(listing.stdout.split()) if listing.returncode == 0 else set()
    send = {a.sha256: a for a in assets if a.sha256 not in present}
    if not send:
        print(f"assets: {REMOTE} has all {len(assets)}", file=sys.stderr)
        return 0
    with ThreadPoolExecutor(JOBS) as pool:
        bad = [f"  {a.path}: {why}" for a, why in zip(send.values(), pool.map(problem, send.values())) if why]
    if bad:
        print("assets: not uploading files that differ from the manifest:", *bad, sep="\n", file=sys.stderr)
        return 1
    with tempfile.TemporaryDirectory(prefix=".assets-upload-", dir=ROOT) as stage:
        for sha, asset in send.items():
            os.link(asset.file, Path(stage) / sha)
        print(f"assets: uploading {len(send)} to {REMOTE}", file=sys.stderr)
        subprocess.run(
            [
                "rclone", "copy", stage, REMOTE,
                "--checksum", "--immutable", "--transfers", "16",
                "--header-upload", "Cache-Control: public, max-age=31536000, immutable",
            ],
            check=True,
        )  # fmt: skip
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("fetch", help="download missing or changed assets").add_argument("prefix", nargs="*")
    commands.add_parser("check", help="verify every asset offline")
    commands.add_parser("record", help="add or update the files' entries").add_argument("path", nargs="+")
    commands.add_parser("upload", help="send the objects the bucket lacks")
    args = parser.parse_args()
    match args.command:
        case "fetch":
            return fetch(args.prefix)
        case "check":
            return check()
        case "record":
            return record(args.path)
        case "upload":
            return upload()
    return 2


if __name__ == "__main__":
    sys.exit(main())
