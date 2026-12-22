#!/usr/bin/env python3
"""Fail-closed Aiden Studio Sovereignty CI Gate (aiden-audit).

Verifies seven enterprise clean-room invariants:
  A1. Source White-Label: zero leaked upstream brand tokens or external URLs
      across lib/, app/, sdk/, Cargo.toml, and .cargo/.
  A2. Air-Gap Supply Chain: zero direct GitHub/external git dependencies in
      Cargo.toml or Cargo.lock.
  A3. MIT Legal Compliance: THIRD-PARTY-NOTICES.txt retains verbatim upstream
      MIT copyright & permission notice.
  A4. Engine Boundary: tools/engine-boundary.py confirms lib/* crates never
      depend on app/* or sdk/*.
  A5. Compiled Binary Leak Scan (optional --binary PATH): verifies compiled
      binary contains zero hardcoded Stencil/Tern external service endpoints.
  A6. Phase 3 Governance & Zero-CDN Integrity: verifies Flight Recorder,
      AMCP, InfoSec/OSPO compliance docs, and zero external CDN tags in the
      Executive Web Observer and HTML compliance exports.
  A7. Phase 4 Ontology, LMD & Rust Parity Integrity: verifies Phase 4 crates
      (ontology, lmd, aidlcx-mut, pilot-telemetry), Day 61-90 rollout runbook,
      read-only AQL/PG17 mutation-blocking guards, and zero unguarded external
      network calls in ontology query builders.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent

SKIP_DIRS = {".git", "target", "vendor", "node_modules", "tools"}
SKIP_FILES = {"THIRD-PARTY-NOTICES.txt", "LICENSE", "CHANGELOG.md", "NOTICE.md"}

FORBIDDEN_PATTERNS = [
    ("upstream_url", re.compile(r"(?:build|cloud|auth|push|docs)\.stencil\.so|stencil\.so|stencil-hq|can1357|so\.stencil", re.I)),
    ("upstream_brand_tern", re.compile(r"(?<![A-Za-z0-9])tern(?![A-Za-z0-9])", re.I)),
    ("upstream_brand_stencil", re.compile(r"(?<![A-Za-z0-9])stencil(?![A-Za-z0-9])", re.I)),
    ("upstream_brand_carly", re.compile(r"(?<![A-Za-z0-9])carly(?![A-Za-z0-9])", re.I)),
    ("upstream_brand_clawdi", re.compile(r"clawdi", re.I)),
]

ALLOWLIST_LINE_SUBSTRINGS = (
    "mi-stencil",
    "mi-folder-stencil",
    "MiStencil",
    "MiFolderStencil",
    "stencil.config",
    "THIRD-PARTY-NOTICES.txt",
    # Technical graphics/GPU terminology (depth/stencil buffer)
    "depth_stencil",
    "DepthStencil",
    "stencil_ops",
    "stencil_face",
    "stencil_ref",
    "stencil_mask",
    "stencil_read_mask",
    "stencil_write_mask",
    "stencil_clear",
    "stencil_load",
    "stencil_store",
    "StencilOperation",
    "StencilFace",
    "StencilState",
    "GL_STENCIL",
    "VK_IMAGE_ASPECT_STENCIL",
    "DXGI_FORMAT_D24_UNORM_S8",
    "MTLStencil",
    "MTLPixelFormatDepth",
    "depth-stencil",
    "stencil buffer",
    "stencil test",
    "stencil mask",
    "stencil attachment",
    "stencil pass",
)

BINARY_FORBIDDEN = [
    b"build.stencil.so",
    b"cloud.stencil.so",
    b"auth.stencil.so",
    b"push.stencil.so",
    b"docs.stencil.so",
    b"so.stencil.tern",
    b"github.com/stencil-hq",
    b"github.com/can1357",
    b"tern-clawdi",
    b"omp-voice",
]


def gate_a1_source_white_label() -> tuple[bool, list[dict]]:
    hits = []
    scan_roots = [ROOT / "lib", ROOT / "app", ROOT / "sdk", ROOT / "Cargo.toml", ROOT / ".cargo"]
    files: list[Path] = []
    for sr in scan_roots:
        if sr.is_file():
            files.append(sr)
        elif sr.is_dir():
            for p in sr.rglob("*"):
                if p.is_file() and not any(part in SKIP_DIRS for part in p.parts):
                    if p.name not in SKIP_FILES:
                        files.append(p)

    for p in files:
        if p.suffix.lower() in {".png", ".jpg", ".ico", ".icns", ".ttf", ".otf", ".woff2", ".wasm", ".bin", ".aidencast", ".pdf", ".zip"}:
            continue
        try:
            text = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        if "\0" in text:
            continue
        rel = p.relative_to(ROOT).as_posix()
        for lineno, line in enumerate(text.splitlines(), 1):
            if any(ok in line for ok in ALLOWLIST_LINE_SUBSTRINGS):
                continue
            for kind, rx in FORBIDDEN_PATTERNS:
                if rx.search(line):
                    hits.append({"file": rel, "line": lineno, "kind": kind, "snippet": line.strip()[:140]})
                    break
    return len(hits) == 0, hits


def gate_a2_airgap_cargo() -> tuple[bool, list[str]]:
    issues = []
    for name in ("Cargo.toml", "Cargo.lock"):
        p = ROOT / name
        if not p.exists():
            continue
        for lineno, line in enumerate(p.read_text(encoding="utf-8").splitlines(), 1):
            if re.search(r'git\s*=\s*"https?://|source\s*=\s*"git\+', line):
                issues.append(f"{name}:{lineno}: {line.strip()}")
    return len(issues) == 0, issues


def gate_a3_mit_notices() -> tuple[bool, str]:
    notices = ROOT / "THIRD-PARTY-NOTICES.txt"
    if not notices.exists():
        return False, "THIRD-PARTY-NOTICES.txt is missing"
    head = notices.read_text(encoding="utf-8")[:6000]
    required = [
        "MIT License",
        "Permission is hereby granted, free of charge",
        "Stencil Labs",
    ]
    missing = [r for r in required if r not in head]
    if missing:
        return False, f"Missing required MIT notice clauses: {missing}"
    return True, "Verbatim MIT attribution intact in THIRD-PARTY-NOTICES.txt"


def gate_a4_engine_boundary() -> tuple[bool, str]:
    script = ROOT / "tools/engine-boundary.py"
    if not script.exists():
        return False, "tools/engine-boundary.py missing"
    # Run with cargo on PATH from rustup nightly if available
    env = dict(**__import__("os").environ)
    try:
        rustc = subprocess.check_output(["rustup", "which", "rustc"], cwd=ROOT, text=True).strip()
        env["PATH"] = f"{Path(rustc).parent}:{env.get('PATH', '')}"
    except Exception:
        pass
    proc = subprocess.run(
        [sys.executable, str(script), "--json"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        env=env,
    )
    if proc.returncode != 0:
        return False, f"engine-boundary failed: {(proc.stderr or proc.stdout).strip()[:400]}"
    data = json.loads(proc.stdout)
    violations = data.get("violations", [])
    if violations:
        return False, f"{len(violations)} engine->app dependency violations: {violations[:5]}"
    count = data.get("framework") or data.get("crates") or data.get("framework_crates")
    n = len(count) if isinstance(count, list) else (count if isinstance(count, int) else "?")
    return True, f"0 dependency violations across {n} engine crates"


def gate_a5_binary_scan(binary_path: Path) -> tuple[bool, list[str]]:
    if not binary_path.exists():
        return False, [f"Binary not found: {binary_path}"]
    blob = binary_path.read_bytes()
    found = [needle.decode("ascii") for needle in BINARY_FORBIDDEN if needle in blob]
    return len(found) == 0, found


EXTERNAL_CDN_TAG_RE = re.compile(
    r"""<(?:script\b[^>]*\bsrc|link\b[^>]*\bhref)\s*=\s*\\?["']https?:|@import\s+url\(\\?["']?https?:""",
    re.I,
)


def _strip_rust_test_block(text: str) -> str:
    marker = re.search(r"^\s*#\[cfg\(test\)\]", text, re.M)
    return text[: marker.start()] if marker else text


def _phase3_wired_in_workspace() -> bool:
    cargo_toml = ROOT / "Cargo.toml"
    if not cargo_toml.exists():
        return False
    text = cargo_toml.read_text(encoding="utf-8")
    return "aiden-flight-recorder" in text or "aiden-amcp" in text


def gate_a6_phase3_governance(strict_phase3: bool = False) -> tuple[bool, list[str], str]:
    issues: list[str] = []

    always_required = [
        ROOT / "docs/enterprise/INFOSEC-OSPO-SIGNOFF-PACKET.md",
    ]
    phase3_artifacts = [
        ROOT / "lib/flight-recorder/Cargo.toml",
        ROOT / "lib/amcp/Cargo.toml",
        ROOT / "docs/protocols/AMCP-V1-SPEC.md",
        ROOT / "app/aiden/src/daemon/web/observer.rs",
    ]

    for req in always_required:
        if not req.is_file():
            issues.append(f"missing required governance doc: {req.relative_to(ROOT).as_posix()}")

    enforce_all = strict_phase3 or _phase3_wired_in_workspace()
    present_phase3 = [p for p in phase3_artifacts if p.is_file()]
    missing_phase3 = [p for p in phase3_artifacts if not p.is_file()]

    if enforce_all:
        for req in missing_phase3:
            issues.append(f"missing Phase 3 artifact: {req.relative_to(ROOT).as_posix()}")

    cdn_scan_targets = [
        ROOT / "app/aiden/src/daemon/web/observer.rs",
        ROOT / "lib/flight-recorder/src/export.rs",
    ]
    cdn_hits = 0
    scanned_count = 0
    for target in cdn_scan_targets:
        if not target.is_file():
            continue
        scanned_count += 1
        rel = target.relative_to(ROOT).as_posix()
        prod_text = _strip_rust_test_block(target.read_text(encoding="utf-8"))
        for lineno, line in enumerate(prod_text.splitlines(), 1):
            if EXTERNAL_CDN_TAG_RE.search(line):
                cdn_hits += 1
                issues.append(f"{rel}:{lineno}: external CDN reference forbidden: {line.strip()[:120]}")

    ok = len(issues) == 0
    mode_note = "strict" if enforce_all else ("complete" if not missing_phase3 else "pre-wire")
    summary = (
        f"mode={mode_note}, {len(present_phase3)}/{len(phase3_artifacts)} Phase 3 artifacts, "
        f"{scanned_count} surface(s) scanned, {cdn_hits} external CDN hits"
    )
    return ok, issues, summary


UNGUARDED_NET_CALL_RE = re.compile(
    r"""\b(?:ureq|reqwest|hyper)\s*::|\b(?:std|tokio)::net\b|\b(?:TcpStream|UdpSocket)::(?:connect|bind)\b|Command::new\(\s*["'](?:curl|wget)["']\s*\)""",
)

PG17_MUTATION_KEYWORDS = ("INSERT", "UPDATE", "DELETE", "DROP", "ALTER", "TRUNCATE")


def _strip_rust_comments(text: str) -> str:
    """Remove Rust line and block comments for production code safety scans."""
    no_block = re.sub(r"/\*[\s\S]*?\*/", "", text)
    lines = []
    for line in no_block.splitlines():
        stripped = line.lstrip()
        if stripped.startswith("//"):
            lines.append("")
        else:
            lines.append(line)
    return "\n".join(lines)


def _phase4_wired_in_workspace() -> bool:
    cargo_toml = ROOT / "Cargo.toml"
    if not cargo_toml.exists():
        return False
    text = cargo_toml.read_text(encoding="utf-8")
    return any(
        crate in text
        for crate in ("aiden-ontology", "aiden-lmd", "aiden-aidlcx-mut", "aiden-pilot-telemetry")
    )


def gate_a7_phase4_integrity(strict_phase4: bool = False) -> tuple[bool, list[str], str]:
    issues: list[str] = []

    always_required = [
        ROOT / "lib/pilot-telemetry/Cargo.toml",
        ROOT / "docs/enterprise/PHASE4-PILOT-ROLLOUT-RUNBOOK.md",
    ]
    phase4_artifacts = [
        ROOT / "lib/ontology/Cargo.toml",
        ROOT / "lib/lmd/Cargo.toml",
        ROOT / "lib/aidlcx-mut/Cargo.toml",
        ROOT / "lib/pilot-telemetry/Cargo.toml",
        ROOT / "docs/enterprise/PHASE4-PILOT-ROLLOUT-RUNBOOK.md",
    ]

    for req in always_required:
        if not req.is_file():
            issues.append(f"missing required Phase 4 pilot asset: {req.relative_to(ROOT).as_posix()}")

    enforce_all = strict_phase4 or _phase4_wired_in_workspace()
    present_phase4 = [p for p in phase4_artifacts if p.is_file()]
    missing_phase4 = [p for p in phase4_artifacts if not p.is_file()]

    if enforce_all:
        for req in missing_phase4:
            issues.append(f"missing Phase 4 artifact: {req.relative_to(ROOT).as_posix()}")

    aql_path = ROOT / "lib/ontology/src/aql.rs"
    pg17_path = ROOT / "lib/ontology/src/pg17.rs"
    guards_checked = 0
    net_hits = 0

    if aql_path.is_file():
        guards_checked += 1
        rel = aql_path.relative_to(ROOT).as_posix()
        prod_text = _strip_rust_test_block(aql_path.read_text(encoding="utf-8"))
        code_text = _strip_rust_comments(prod_text)
        if "assert_read_only_aql" not in code_text:
            issues.append(f"{rel}: missing required read-only guard 'assert_read_only_aql'")
        if not all(kw in code_text.upper() for kw in ("INSERT", "UPDATE", "REMOVE", "UPSERT")):
            issues.append(f"{rel}: missing AQL mutation-blocking keyword guards (INSERT/UPDATE/REMOVE/UPSERT)")
        for lineno, line in enumerate(code_text.splitlines(), 1):
            if UNGUARDED_NET_CALL_RE.search(line):
                net_hits += 1
                issues.append(f"{rel}:{lineno}: unguarded external network call forbidden: {line.strip()[:120]}")
    elif enforce_all:
        issues.append("missing Phase 4 read-only guard file: lib/ontology/src/aql.rs")

    if pg17_path.is_file():
        guards_checked += 1
        rel = pg17_path.relative_to(ROOT).as_posix()
        prod_text = _strip_rust_test_block(pg17_path.read_text(encoding="utf-8"))
        code_text = _strip_rust_comments(prod_text)
        upper_code = code_text.upper()
        matched_dml = [kw for kw in PG17_MUTATION_KEYWORDS if kw in upper_code]
        if "SELECT" not in upper_code or len(matched_dml) < 4:
            issues.append(
                f"{rel}: missing SELECT-only / DDL-DML mutation-blocking guard "
                f"(found SELECT={'SELECT' in upper_code}, blocked_keywords={matched_dml})"
            )
        for lineno, line in enumerate(code_text.splitlines(), 1):
            if UNGUARDED_NET_CALL_RE.search(line):
                net_hits += 1
                issues.append(f"{rel}:{lineno}: unguarded external network call forbidden: {line.strip()[:120]}")
    elif enforce_all:
        issues.append("missing Phase 4 read-only guard file: lib/ontology/src/pg17.rs")

    ok = len(issues) == 0
    mode_note = "strict" if enforce_all else ("complete" if not missing_phase4 else "pre-wire")
    summary = (
        f"mode={mode_note}, {len(present_phase4)}/{len(phase4_artifacts)} Phase 4 artifacts, "
        f"{guards_checked}/2 ontology read-only guard(s) verified, {net_hits} unguarded network hits"
    )
    return ok, issues, summary


def main() -> int:
    ap = argparse.ArgumentParser(description="Aiden Studio Sovereignty CI Gate")
    ap.add_argument("--binary", type=Path, help="Optional compiled binary to scan for leaked endpoints")
    ap.add_argument("--max-hits", type=int, default=40, help="Max A1 hits to print")
    ap.add_argument(
        "--phase3",
        action="store_true",
        help="Require all Phase 3 crates, protocol docs, and observer files to be present",
    )
    ap.add_argument(
        "--phase4",
        action="store_true",
        help="Require all Phase 4 crates, rollout runbook, and read-only ontology guards to be present",
    )
    args = ap.parse_args()

    ok = True
    a1_ok, a1_hits = gate_a1_source_white_label()
    print(f"[Gate A1: Source White-Label]   {'PASS' if a1_ok else 'FAIL'} ({len(a1_hits)} hits)")
    for h in a1_hits[: args.max_hits]:
        print(f"  - {h['file']}:{h['line']} [{h['kind']}] {h['snippet']}")
    ok &= a1_ok

    a2_ok, a2_issues = gate_a2_airgap_cargo()
    print(f"[Gate A2: Air-Gap Supply Chain] {'PASS' if a2_ok else 'FAIL'} ({len(a2_issues)} external git deps)")
    for i in a2_issues[:10]:
        print(f"  - {i}")
    ok &= a2_ok

    a3_ok, a3_msg = gate_a3_mit_notices()
    print(f"[Gate A3: MIT Legal Notices]    {'PASS' if a3_ok else 'FAIL'} ({a3_msg})")
    ok &= a3_ok

    a4_ok, a4_msg = gate_a4_engine_boundary()
    print(f"[Gate A4: Engine Boundary]      {'PASS' if a4_ok else 'FAIL'} ({a4_msg})")
    ok &= a4_ok

    if args.binary:
        a5_ok, a5_found = gate_a5_binary_scan(args.binary)
        print(f"[Gate A5: Binary Leak Scan]     {'PASS' if a5_ok else 'FAIL'} ({a5_found or '0 leaks'})")
        ok &= a5_ok

    a6_ok, a6_issues, a6_msg = gate_a6_phase3_governance(strict_phase3=args.phase3)
    print(f"[Gate A6: Phase 3 & Zero-CDN]   {'PASS' if a6_ok else 'FAIL'} ({a6_msg})")
    for i in a6_issues[:20]:
        print(f"  - {i}")
    ok &= a6_ok

    a7_ok, a7_issues, a7_msg = gate_a7_phase4_integrity(strict_phase4=args.phase4)
    print(f"[Gate A7: Phase 4 Integrity]    {'PASS' if a7_ok else 'FAIL'} ({a7_msg})")
    for i in a7_issues[:20]:
        print(f"  - {i}")
    ok &= a7_ok

    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
