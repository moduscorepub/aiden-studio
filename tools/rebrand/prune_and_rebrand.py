#!/usr/bin/env python3
"""Deterministic clean-room pruning and rebranding pipeline for Aiden Studio.

Executes Phase 0 sovereignty transformation from the MIT seed into 100% RBC
Aiden Studio identity with strict token-boundary safety (zero substring
corruption of English/code words such as pattern_, extern_, intern_, etc.).
"""

from __future__ import annotations

import json
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
MAP_PATH = Path(__file__).resolve().parent / "rename-map.json"
CFG = json.loads(MAP_PATH.read_text(encoding="utf-8"))

TEXT_EXTS = {
    ".rs", ".toml", ".md", ".txt", ".css", ".html", ".js", ".mjs", ".cjs",
    ".ts", ".tsx", ".json", ".jsonc", ".yml", ".yaml", ".sh", ".ps1", ".iss",
    ".proto", ".py", ".go", ".mod", ".sum", ".luau", ".lua", ".plist", ".rc",
    ".manifest", ".service", ".wgsl", ".xml", ".svg", ".cfg", ".conf", ".ini",
    ".editorconfig", ".gitattributes", ".gitignore", ".npmrc", ".java", ".kt",
    ".swift", ".m", ".mm", ".h", ".c", ".cpp", ".bash", ".zsh", ".fish",
    ".nu", ".xsh", ".sublime-syntax", ".webmanifest", ".aiden-env", ".tern-env",
}
TEXT_NAMES = {
    "justfile", "Dockerfile", "Makefile", "sb",
    "tern-debian", "tern-macos", "tern-redhat",
    "aiden-debian", "aiden-macos", "aiden-redhat",
    "aiden-complete", "aiden-acp", "aiden-ask", "kitty-integration", "native-prompt",
    "tern-complete", "tern-acp", "tern-ask",
}

LIVE_AUDIO_STUB = """//! Enterprise live-audio host interface (policy-gated zero-external-dep implementation).
//!
//! External WebRTC voice dependencies have been removed to maintain an air-gapped,
//! Artifactory-only supply chain. Wire protocol hooks remain intact for future
//! RBC-internal voice gateway integration.

use crate::{
\tdaemon::{
\t\tclient::Client,
\t\twire::{LiveAsk, LiveOp},
\t},
\tsession::hosts::HostId,
\tsettings::Settings,
};

/// Audio processing switches persisted in Settings › Agents › Live voice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioProcessing {
\t/// Acoustic echo cancellation.
\tpub echo_cancellation: bool,
\t/// Background noise suppression.
\tpub noise_suppression: bool,
\t/// Automatic gain control.
\tpub auto_gain:         bool,
}

/// An enumerated system audio device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
\t/// Stable device identifier.
\tpub id:   String,
\t/// Human-readable device label.
\tpub name: String,
}

/// Lists available microphone inputs (empty until RBC internal voice backend is enabled).
pub fn list_inputs() -> Result<Vec<AudioDevice>, String> {
\tOk(Vec::new())
}

/// Lists available speaker outputs (empty until RBC internal voice backend is enabled).
pub fn list_outputs() -> Result<Vec<AudioDevice>, String> {
\tOk(Vec::new())
}

/// The devices a call opens (`None`: the system default) and how its
/// microphone is cleaned (Settings › Agents › Live voice).
#[derive(Clone, Debug, Default)]
pub struct Media {
\t/// The microphone's id.
\tpub input:      Option<String>,
\t/// The speaker's id.
\tpub output:     Option<String>,
\t/// Echo cancellation, noise suppression and auto gain.
\tpub processing: AudioProcessing,
}

impl Media {
\t/// What `settings` says.
\t#[must_use]
\tpub fn of(settings: &Settings) -> Self {
\t\tlet id = |id: &str| (!id.is_empty()).then(|| id.to_owned());
\t\tSelf {
\t\t\tinput:      id(&settings.live_input),
\t\t\toutput:     id(&settings.live_output),
\t\t\tprocessing: AudioProcessing {
\t\t\t\techo_cancellation: settings.live_echo_cancellation,
\t\t\t\tnoise_suppression: settings.live_noise_suppression,
\t\t\t\tauto_gain:         settings.live_auto_gain,
\t\t\t},
\t\t}
\t}
}

/// The live audio calls this window hosts.
#[derive(Clone, Default)]
pub struct LiveAudio;

impl LiveAudio {
\t/// Answers live-audio requests with an explicit enterprise-disabled status
\t/// until an RBC-internal voice relay is configured.
\tpub fn call(
\t\t&self,
\t\t_host: HostId,
\t\tclient: &Client,
\t\t(pane, call, conn): (u64, String, u64),
\t\task: LiveAsk,
\t\t_media: &Media,
\t) {
\t\tif client.conn_id() != conn {
\t\t\treturn;
\t\t}
\t\tlet op = match ask {
\t\t\tLiveAsk::Offer => LiveOp::Offer,
\t\t\tLiveAsk::Answer { .. } => LiveOp::Answer,
\t\t\tLiveAsk::Mute { .. } => LiveOp::Mute,
\t\t\tLiveAsk::Close => {
\t\t\t\tclient.answer_live(pane, call, LiveOp::Close, None, None);
\t\t\t\treturn;
\t\t\t},
\t\t};
\t\tclient.answer_live(
\t\t\tpane,
\t\t\tcall,
\t\t\top,
\t\t\tNone,
\t\t\tSome(String::from("live audio requires an RBC-approved internal voice backend")),
\t\t);
\t}

\t/// No-op on reconnect while live audio is policy-disabled.
\tpub fn reconnected(&self, _host: HostId, _conn: Option<u64>) {}
}
"""


def collect_crate_renames() -> list[tuple[str, str]]:
    """Build exact hyphen & underscore crate renames from actual Cargo.toml files."""
    special = CFG["special_crate_renames"]
    pairs: dict[str, str] = dict(special)
    for toml in (
        list(ROOT.glob("lib/*/Cargo.toml"))
        + list(ROOT.glob("app/*/Cargo.toml"))
        + [ROOT / "sdk/rust/Cargo.toml"]
    ):
        if not toml.exists():
            continue
        m = re.search(r'^name\s*=\s*"([^"]+)"', toml.read_text(encoding="utf-8"), re.M)
        if not m:
            continue
        old = m.group(1)
        if old in special:
            new = special[old]
        elif old.startswith("stencil-"):
            new = "aiden-" + old[len("stencil-"):]
        elif old.startswith("tern-"):
            new = "aiden-" + old[len("tern-"):]
        else:
            continue
        pairs[old] = new
        pairs[old.replace("-", "_")] = new.replace("-", "_")
    return sorted(pairs.items(), key=lambda kv: len(kv[0]), reverse=True)


def preserve_mit_notices() -> None:
    """Preserve upstream MIT license & attribution cleanly in THIRD-PARTY-NOTICES.txt."""
    notices_path = ROOT / "THIRD-PARTY-NOTICES.txt"
    license_path = ROOT / "LICENSE"
    marker = "AIDEN STUDIO — UPSTREAM MIT DERIVATIVE ATTRIBUTION"

    existing_notices = notices_path.read_text(encoding="utf-8")
    if marker not in existing_notices:
        upstream_license = license_path.read_text(encoding="utf-8").strip()
        header = (
            f"{marker}\n"
            + "=" * len(marker)
            + "\n\n"
            + "Aiden Studio (Royal Bank of Canada) incorporates MIT-licensed software\n"
            + "derived from the StencilKit / Tern open-source release (Stencil Labs, Inc.).\n"
            + "In full compliance with the MIT License, the original copyright and\n"
            + "permission notice is preserved verbatim below alongside all third-party\n"
            + "component notices:\n\n"
            + upstream_license
            + "\n\n"
            + "-" * 78
            + "\n\n"
        )
        notices_path.write_text(header + existing_notices, encoding="utf-8")
        print("[stage1] Preserved verbatim MIT attribution in THIRD-PARTY-NOTICES.txt")

    rbc_license = (
        "Aiden Studio — Royal Bank of Canada (RBC)\n"
        "=========================================\n\n"
        "Copyright (c) 2026 Royal Bank of Canada (RBC).\n"
        "All rights reserved for RBC proprietary extensions, branding, and integrations.\n\n"
        "Portions of the underlying UI, terminal, and workspace substrate are derived\n"
        "from MIT-licensed open-source software (Stencil Labs, Inc. and third-party\n"
        "crate authors). Full license texts and copyright notices are preserved in\n"
        "THIRD-PARTY-NOTICES.txt.\n"
    )
    license_path.write_text(rbc_license, encoding="utf-8")
    print("[stage1] Updated root LICENSE with clean RBC + MIT-notices pointer")


def excise_clawdi_and_omp_voice() -> None:
    """Cleanly excise clawdi desktop pet, omp-voice external git dep, and stale goldens."""
    for rel in CFG["excise_paths"]:
        target = ROOT / rel
        if target.exists():
            if target.is_dir():
                shutil.rmtree(target)
            else:
                target.unlink()
            print(f"[stage2] Excised {rel}")

    root_cargo = ROOT / "Cargo.toml"
    txt = root_cargo.read_text(encoding="utf-8")
    txt = re.sub(r'^tern-clawdi\s*=.*\n', '', txt, flags=re.M)
    txt = re.sub(r'^# omp\'s voice engine[\s\S]*?^omp-voice\s*=.*\n', '', txt, flags=re.M)
    txt = re.sub(r'^# omp-voice\'s libopus.*\n^opusic-sys\s*=.*\n', '', txt, flags=re.M)
    txt = re.sub(r'^omp-voice\s*=.*\n', '', txt, flags=re.M)
    txt = re.sub(r'^opusic-sys\s*=.*\n', '', txt, flags=re.M)
    root_cargo.write_text(txt, encoding="utf-8")

    app_cargo = ROOT / "app/tern/Cargo.toml"
    if app_cargo.exists():
        txt = app_cargo.read_text(encoding="utf-8")
        txt = re.sub(r'^# The live audio a viewer hosts.*\n^omp-voice\.workspace\s*=.*\n', '', txt, flags=re.M)
        txt = re.sub(r'^omp-voice\.workspace\s*=.*\n', '', txt, flags=re.M)
        txt = re.sub(r'^# omp-voice\'s libopus[\s\S]*?^opusic-sys\s*=.*\n', '', txt, flags=re.M)
        txt = re.sub(r'^opusic-sys.*\n', '', txt, flags=re.M)
        txt = re.sub(r'^tern-clawdi\s*=.*\n', '', txt, flags=re.M)
        txt = txt.replace("# The desktop pet (Clawdi) the palette turns on (`view::clawdi`): its window,\n", "")
        txt = txt.replace("# agent hooks and usage limits, on the hosts that open its window. tempfile:\n", "# tempfile:\n")
        txt = txt.replace('devtools = ["dep:stencil-devtools", "tern-clawdi/devtools"]',
                          'devtools = ["dep:stencil-devtools"]')
        app_cargo.write_text(txt, encoding="utf-8")

    live_audio = ROOT / "app/tern/src/live_audio.rs"
    if live_audio.exists():
        live_audio.write_text(LIVE_AUDIO_STUB, encoding="utf-8")

    prefs_agents = ROOT / "app/tern/src/view/prefs/agents.rs"
    if prefs_agents.exists():
        txt = prefs_agents.read_text(encoding="utf-8")
        txt = txt.replace(
            "omp_voice::VoiceResult<Vec<omp_voice::device::AudioDevice>>",
            "Result<Vec<crate::live_audio::AudioDevice>, String>",
        )
        txt = txt.replace("omp_voice::device::list_inputs()", "crate::live_audio::list_inputs()")
        txt = txt.replace("omp_voice::device::list_outputs()", "crate::live_audio::list_outputs()")
        prefs_agents.write_text(txt, encoding="utf-8")

    view_app = ROOT / "app/tern/src/view/app.rs"
    if view_app.exists():
        txt = view_app.read_text(encoding="utf-8")
        txt = txt.replace("\ttern_clawdi::render::outline::filter();\n", "")
        txt = txt.replace(
            '\t\t#[cfg(any(target_os = "macos", target_os = "linux", windows))]\n'
            '\t\tsuper::clawdi::Commands,\n',
            "",
        )
        view_app.write_text(txt, encoding="utf-8")

    view_mod = ROOT / "app/tern/src/view/mod.rs"
    if view_mod.exists():
        txt = view_mod.read_text(encoding="utf-8")
        txt = txt.replace(
            '#[cfg(any(target_os = "macos", target_os = "linux", windows))]\n'
            'pub mod clawdi;\n',
            "",
        )
        txt = re.sub(
            r'\t/// The desktop pet\'s setting.*\n'
            r'\t#\[cfg\(any\(target_os = "macos", target_os = "linux", windows\)\)\]\n'
            r'\tpub clawdi:\s+clawdi::Seen,\n',
            "",
            txt,
        )
        txt = txt.replace(
            '\t\t\t#[cfg(any(target_os = "macos", target_os = "linux", windows))]\n'
            '\t\t\tclawdi::changed(self);\n',
            "",
        )
        view_mod.write_text(txt, encoding="utf-8")

    view_win = ROOT / "app/tern/src/view/window.rs"
    if view_win.exists():
        txt = view_win.read_text(encoding="utf-8")
        txt = re.sub(
            r'\t// The pet goes with the last window[\s\S]*?super::clawdi::quit\(\);\n\t\}\n',
            "",
            txt,
        )
        txt = txt.replace(
            '\t\t\t#[cfg(any(target_os = "macos", target_os = "linux", windows))]\n'
            '\t\t\tsuper::clawdi::sync(self, host);\n',
            "",
        )
        view_win.write_text(txt, encoding="utf-8")

    view_cmds = ROOT / "app/tern/src/view/commands.rs"
    if view_cmds.exists():
        txt = view_cmds.read_text(encoding="utf-8")
        txt = re.sub(r'\t/// Put Clawdi, the desktop pet[\s\S]*?\tClawdi,\n', "", txt)
        txt = re.sub(r'^\s*Self::Clawdi\s*=>.*\n', "", txt, flags=re.M)
        view_cmds.write_text(txt, encoding="utf-8")

    settings_rs = ROOT / "app/tern/src/settings.rs"
    if settings_rs.exists():
        txt = settings_rs.read_text(encoding="utf-8")
        txt = re.sub(r'\t/// Clawdi, the desktop pet[\s\S]*?\tpub clawdi:\s+bool,\n', "", txt)
        settings_rs.write_text(txt, encoding="utf-8")

    session_rs = ROOT / "app/tern/src/session.rs"
    if session_rs.exists():
        txt = session_rs.read_text(encoding="utf-8")
        txt = re.sub(r'\n\t/// Shows or hides the desktop pet[\s\S]*?pub fn set_clawdi\([\s\S]*?\n\t\}\n', "\n", txt)
        session_rs.write_text(txt, encoding="utf-8")

    sb_mod = ROOT / "lib/shader-bench/src/cases/mod.rs"
    if sb_mod.exists():
        txt = sb_mod.read_text(encoding="utf-8")
        txt = txt.replace("mod clawdi_outline;\n", "")
        txt = txt.replace("\t\tclawdi_outline::cases(),\n", "")
        sb_mod.write_text(txt, encoding="utf-8")

    for gfx_test in [ROOT / "lib/gfx/tests/hlsl.rs", ROOT / "lib/gfx/tests/msl.rs"]:
        if gfx_test.exists():
            txt = gfx_test.read_text(encoding="utf-8")
            txt = re.sub(
                r'\t\t\(\n\t\t\t"outline filter",\n\t\t\tfilter\(FILTER, include_str!\("\.\./\.\./\.\./app/tern-clawdi/src/render/outline\.wgsl"\)\),\n\t\t\),\n',
                "",
                txt,
            )
            gfx_test.write_text(txt, encoding="utf-8")

    # Clean dead clawdi sections in locales & residual comments/fixtures
    for loc_rel in ("app/tern/locales/core.toml", "app/tern/locales/widgets.toml"):
        lp = ROOT / loc_rel
        if lp.exists():
            lines = lp.read_text(encoding="utf-8").splitlines(keepends=True)
            out = []
            skip = False
            for line in lines:
                s = line.strip()
                if s.startswith("[") and s.endswith("]"):
                    skip = "clawdi" in s.lower()
                if not skip:
                    out.append(line.replace(" or clawdi help", "").replace(" ou clawdi help", ""))
            lp.write_text("".join(out), encoding="utf-8")

    residual_edits = [
        ("app/tern/src/agent_snapshot.rs", [("(`view/push/live.rs`, `view/clawdi/watch.rs`)", "(`view/push/live.rs`)")]),
        ("lib/login/src/omp.rs", [(", and Clawdi's usage limits (`omp usage --json`),", "")]),
        ("app/tern-icons/Cargo.toml", [("Clawdi", "Companion"), ("clawdi", "companion")]),
        ("app/tern-icons/src/model.rs", [("Clawdi's provider badges", "Provider badges")]),
        ("app/tern-acpchat/src/transcript/tests.rs", [("an_edit_with_a_diff_carries_clawdis_props", "an_edit_with_a_diff_carries_compact_props")]),
        ("lib/deps/src/just/tests.rs", [("clawdi", "studio"), ("Clawdi", "Studio")]),
        ("app/tern/src/signed.rs", [("can1357/oh-my-pi#22420", "rbc/coding-harness#release-keys")]),
        ("app/tern/src/view/git/menus.rs", [("can1357", "rbc-dev")]),
        ("app/tern-lens/src/git_history.rs", [("can1357 <me@can.ac>", "rbcdev <dev@rbc.com>"), ("can1357", "rbcdev")]),
    ]
    for rel, reps in residual_edits:
        fp = ROOT / rel
        if fp.exists():
            t = fp.read_text(encoding="utf-8")
            for a, b in reps:
                t = t.replace(a, b)
            fp.write_text(t, encoding="utf-8")

    fixtures_dir = ROOT / "app/tern-lens/tests/fixtures"
    if fixtures_dir.exists():
        for fp in fixtures_dir.rglob("*.txt"):
            t = fp.read_text(encoding="utf-8", errors="ignore")
            if "can1357" in t or "me@can.ac" in t:
                t = t.replace("can1357 <me@can.ac>", "rbcdev <dev@rbc.com>").replace("can1357", "rbcdev")
                fp.write_text(t, encoding="utf-8")

    print("[stage2] Removed clawdi, omp-voice, and upstream fixture author handles")


def prune_locales() -> None:
    """Prune 43 languages down to RBC's 5 institutional locales (en, en-CA, en-GB, en-US, fr, fr-CA)."""
    keep_cols = set(CFG["catalog_locale_columns"])  # {"en", "fr"}
    toml_files = list(ROOT.glob("lib/*/locales/*.toml")) + list(ROOT.glob("app/*/locales/*.toml"))
    bytes_before = 0
    bytes_after = 0
    key_rx = re.compile(r'^([A-Za-z0-9_-]+)\s*=')

    for f in toml_files:
        raw = f.read_text(encoding="utf-8")
        bytes_before += len(raw.encode("utf-8"))
        out_lines = []
        in_table = False
        for line in raw.splitlines(keepends=True):
            stripped = line.strip()
            if stripped.startswith("[") and stripped.endswith("]"):
                in_table = True
                out_lines.append(line)
                continue
            if not in_table or stripped == "" or stripped.startswith("#"):
                out_lines.append(line)
                continue
            m = key_rx.match(stripped)
            if m:
                lang = m.group(1)
                if lang in keep_cols or lang in {"en-CA", "en-GB", "en-US", "fr-CA"}:
                    out_lines.append(line)
            else:
                if out_lines and not out_lines[-1].strip().startswith("["):
                    out_lines.append(line)
        new_text = "".join(out_lines)
        bytes_after += len(new_text.encode("utf-8"))
        f.write_text(new_text, encoding="utf-8")

    bs_path = ROOT / "app/tern-web/bootstrap.json"
    if bs_path.exists():
        bs = json.loads(bs_path.read_text(encoding="utf-8"))
        pruned_bs = {k: v for k, v in bs.items() if k in keep_cols}
        bs_path.write_text(json.dumps(pruned_bs, indent=3, ensure_ascii=False) + "\n", encoding="utf-8")

    loc_rs = ROOT / "lib/i18n/src/locale.rs"
    if loc_rs.exists():
        txt = loc_rs.read_text(encoding="utf-8")
        anchor = '\t\tmeta!("en", "English", "English"),\n'
        rbc_locales = (
            '\t\tmeta!("en", "English", "English"),\n'
            '\t\tmeta!("en-CA", "English (Canada)", "English (Canada)"),\n'
            '\t\tmeta!("en-GB", "English (UK)", "English (UK)"),\n'
            '\t\tmeta!("en-US", "English (US)", "English (US)"),\n'
            '\t\tmeta!("fr-CA", "Français (Canada)", "French (Canada)"),\n'
        )
        if 'meta!("en-CA"' not in txt and anchor in txt:
            txt = txt.replace(anchor, rbc_locales, 1)
            loc_rs.write_text(txt, encoding="utf-8")

    print(
        f"[stage2] Pruned {len(toml_files)} locale catalogs: "
        f"{bytes_before / 1_048_576:.1f} MiB -> {bytes_after / 1_048_576:.1f} MiB"
    )


def rename_directories_and_files() -> None:
    """Rename workspace directories and branded filenames cleanly."""
    for src_rel, dst_rel in CFG["dir_renames"]:
        src = ROOT / src_rel
        dst = ROOT / dst_rel
        if src.exists() and not dst.exists():
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.move(str(src), str(dst))
            print(f"[stage3] dir {src_rel} -> {dst_rel}")

    fb = ROOT / "tools/framework-boundary.py"
    eb = ROOT / "tools/engine-boundary.py"
    if fb.exists() and not eb.exists():
        fb.rename(eb)
        print("[stage3] file tools/framework-boundary.py -> tools/engine-boundary.py")

    preserve_dirs = set(CFG["preserve_dirs"])
    candidates: list[Path] = []
    for p in ROOT.rglob("*"):
        if any(part in preserve_dirs for part in p.parts):
            continue
        name = p.name
        if name.startswith("mi-") and "stencil" in name:
            continue
        low = name.lower()
        if any(tok in low for tok in ("tern", "stencil", "carly", "ompcast")):
            candidates.append(p)

    candidates.sort(key=lambda x: len(x.parts), reverse=True)
    renamed_count = 0
    for p in candidates:
        if not p.exists():
            continue
        old_name = p.name
        new_name = old_name
        subs = [
            ("Tern Tray.app", "Aiden Studio Tray.app"),
            ("Tern.app", "Aiden Studio.app"),
            ("so.stencil.tern", "ca.rbc.aidenstudio"),
            ("so.stencil", "ca.rbc.aidenstudio"),
            ("tern-console", "aiden-console"),
            ("tern-setup", "aiden-setup"),
            ("package-tern", "package-aiden"),
            ("provider-stencil", "provider-aiden"),
            ("tile-carly", "tile-companion"),
            ("files_carly", "files_companion"),
            (".ompcast", ".aidencast"),
        ]
        exact_file_subs = {
            "tern.d.luau": "aiden.d.luau",
            "tern.rc": "aiden.rc",
            "tern.manifest": "aiden.manifest",
            "tern.icns": "aiden.icns",
            "tern.ico": "aiden.ico",
            "tern.svg": "aiden.svg",
        }
        if new_name in exact_file_subs:
            new_name = exact_file_subs[new_name]
        else:
            for a, b in subs:
                new_name = new_name.replace(a, b)
        new_name = re.sub(r'(?<![A-Za-z0-9])Tern(?![A-Za-z0-9])', 'Aiden', new_name)
        new_name = re.sub(r'(?<![A-Za-z0-9])tern(?![A-Za-z0-9])', 'aiden', new_name)
        new_name = re.sub(r'(?<![A-Za-z0-9])Stencil(?![A-Za-z0-9])', 'Aiden', new_name)
        new_name = re.sub(r'(?<![A-Za-z0-9])stencil(?![A-Za-z0-9])', 'aiden', new_name)
        new_name = re.sub(r'(?<![A-Za-z0-9])Carly(?![A-Za-z0-9])', 'Companion', new_name)
        new_name = re.sub(r'(?<![A-Za-z0-9])carly(?![A-Za-z0-9])', 'companion', new_name)
        if new_name != old_name:
            target = p.with_name(new_name)
            if not target.exists():
                p.rename(target)
                renamed_count += 1
    print(f"[stage3] Renamed {renamed_count} branded files/subdirectories")


def build_replacer(crate_renames: list[tuple[str, str]]):
    """Compile strictly boundary-safe token & URL replacements."""
    # Exact long/path/URL literals that cannot collide with English substrings
    literals: list[tuple[str, str]] = []
    for a, b in CFG["url_rewrites"]:
        literals.append((a, b))

    literals.extend([
        ("lib/theme-geist", "lib/theme-rbc"),
        ("theme-geist", "theme-rbc"),
        ("lib/e2b", "lib/compute"),
        ("app/tern-icons", "app/aiden-studio-icons"),
        ("app/tern-carly", "app/aiden-companion"),
        ("app/tern-plugins", "app/aiden-extensions"),
        ("app/tern-acpchat", "app/aiden-acpchat"),
        ("app/tern-ask", "app/aiden-ask"),
        ("app/tern-console", "app/aiden-console"),
        ("app/tern-docs", "app/aiden-docs"),
        ("app/tern-lens", "app/aiden-lens"),
        ("app/tern-player", "app/aiden-player"),
        ("app/tern-prompt", "app/aiden-prompt"),
        ("app/tern-surface", "app/aiden-surface"),
        ("app/tern-tray", "app/aiden-tray"),
        ("app/tern-web", "app/aiden-web"),
        ("app/tern/", "app/aiden/"),
        ('"app/tern"', '"app/aiden"'),
        ("sdk/go/tern", "sdk/go/aiden"),
        ("tools/tern", "tools/aiden"),
        ("tools/framework-boundary.py", "tools/engine-boundary.py"),
        ("Stencil Labs, Inc.", "Royal Bank of Canada (RBC)"),
        ("Stencil Labs", "RBC Aiden Engineering"),
        ("StencilKit", "AidenKit"),
        ("Tern Tray.app", "Aiden Studio Tray.app"),
        ("Tern.app", "Aiden Studio.app"),
        ("Tern Tray", "Aiden Studio Tray"),
        ("Tern Surface Protocol", "Aiden Surface Protocol"),
        ("files_carly.toml", "files_companion.toml"),
        ("provider-stencil", "provider-aiden"),
        ("ProviderStencil", "ProviderAiden"),
        ("tile-carly", "tile-companion"),
        ("TileCarly", "TileCompanion"),
        (".ompcast", ".aidencast"),
        ("ompcast", "aidencast"),
        # Surface Protocol APC/OSC wire prefixes (Aiden Surface Protocol = asp;)
        (r'b"\x1b_tsp;', r'b"\x1b_asp;'),
        (r'"\x1b_tsp;', r'"\x1b_asp;'),
        ('b"tsp;b;"', 'b"asp;b;"'),
        ('b"tsp;"', 'b"asp;"'),
        ('b"877;tsp;"', 'b"877;asp;"'),
        ('b"_tsp;b;', 'b"_asp;b;'),
        ("ESC _ tsp;", "ESC _ asp;"),
        ("ESC ] 877;tsp;", "ESC ] 877;asp;"),
        ("`tsp;b;`", "`asp;b;`"),
    ])

    # Build one fast boundary-aware regex for exact crate names (longest first)
    crate_map = dict(crate_renames)
    crate_rx = re.compile(
        r'(?<![A-Za-z0-9])(' + "|".join(re.escape(k) for k, _ in crate_renames) + r')(?![A-Za-z0-9])'
    ) if crate_renames else None

    # Strictly boundary-checked regexes — NEVER corrupt pattern_/extern_/intern_/etc.!
    regexes: list[tuple[re.Pattern[str], str]] = [
        # Env var and prefix tokens ONLY when preceded by non-alnum (e.g. `_tern_`, `$TERN_`, `"tern-`)
        (re.compile(r'(?<![A-Za-z0-9])STENCIL_'), "AIDEN_"),
        (re.compile(r'(?<![A-Za-z0-9])TERN_'), "AIDEN_"),
        (re.compile(r'(?<![A-Za-z0-9])CARLY_'), "COMPANION_"),
        (re.compile(r'(?<![A-Za-z0-9])tern-'), "aiden-"),
        (re.compile(r'(?<![A-Za-z0-9])tern_'), "aiden_"),
        (re.compile(r'(?<![A-Za-z0-9])stencil-'), "aiden-"),
        (re.compile(r'(?<![A-Za-z0-9])carly-'), "companion-"),
        (re.compile(r'(?<![A-Za-z0-9])carly_'), "companion_"),
        # CamelCase leading or trailing brand identifiers
        (re.compile(r'(?<![A-Za-z0-9])Tern(?=[A-Z0-9_])'), "Aiden"),
        (re.compile(r'(?<![A-Za-z0-9])Stencil(?=[A-Z0-9_])'), "Aiden"),
        (re.compile(r'(?<![A-Za-z0-9])Carly(?=[A-Z0-9_])'), "Companion"),
        (re.compile(r'(?<=[a-z0-9_])Tern(?![a-z])'), "Aiden"),
        (re.compile(r'(?<=[a-z0-9_])Stencil(?![a-z])'), "Aiden"),
        (re.compile(r'(?<=[a-z0-9_])Carly(?![a-z])'), "Companion"),
        # Exact standalone word matches (underscore counts as boundary in shell vars like `__tern`)
        (re.compile(r'(?<![A-Za-z0-9])Tern(?![A-Za-z0-9])'), "Aiden"),
        (re.compile(r'(?<![A-Za-z0-9])tern(?![A-Za-z0-9])'), "aiden"),
        (re.compile(r'(?<![A-Za-z0-9])TERN(?![A-Za-z0-9])'), "AIDEN"),
        (re.compile(r'(?<![A-Za-z0-9])Stencil(?![A-Za-z0-9])'), "Aiden"),
        (re.compile(r'(?<![A-Za-z0-9])stencil(?![A-Za-z0-9])'), "aiden"),
        (re.compile(r'(?<![A-Za-z0-9])STENCIL(?![A-Za-z0-9])'), "AIDEN"),
        (re.compile(r'(?<![A-Za-z0-9])Carly(?![A-Za-z0-9])'), "Companion"),
        (re.compile(r'(?<![A-Za-z0-9])carly(?![A-Za-z0-9])'), "companion"),
        (re.compile(r'(?<![A-Za-z0-9])CARLY(?![A-Za-z0-9])'), "COMPANION"),
    ]

    # Protect Material file-icon entries for StencilJS & GPU/PDF hardware depth/stencil APIs
    # Note: placeholders MUST be purely numeric (__P000__) so regexes never mutate them.
    protected_originals = [
        "mi-folder-stencil-open",
        "mi-folder-stencil",
        "mi-stencil",
        "MiFolderStencilOpen",
        "MiFolderStencil",
        "MiStencil",
        "stencil.config.ts",
        "stencil.config.js",
        "stencil.config",
        "ClearDepthStencilValue",
        "depth_stencil_attachment",
        "depth_stencil_state",
        "set_depth_stencil_attachment",
        "set_depth_stencil",
        "depth_stencil",
        "DepthStencil",
        "stencil_load_op",
        "stencil_store_op",
        "stencil_ops",
        "stencil_face",
        "stencil_ref",
        "stencil_mask",
        "stencil_read_mask",
        "stencil_write_mask",
        "stencil: 0",
        "GL_STENCIL",
        "VK_IMAGE_ASPECT_STENCIL",
        "MTLStencil",
        "StencilOperation",
        "StencilFace",
        "StencilState",
    ]
    protected = [(orig, f"__P{idx:03d}__") for idx, orig in enumerate(protected_originals)]

    def transform(text: str) -> str:
        for orig, tok in protected:
            if orig in text:
                text = text.replace(orig, tok)
        for a, b in literals:
            if a in text:
                text = text.replace(a, b)
        if crate_rx is not None:
            text = crate_rx.sub(lambda m: crate_map[m.group(1)], text)
        for rx, repl in regexes:
            text = rx.sub(repl, text)
        for orig, tok in protected:
            if tok in text:
                text = text.replace(tok, orig)
        return text

    return transform


def is_text_file(p: Path) -> bool:
    if p.name in TEXT_NAMES or p.suffix.lower() in TEXT_EXTS:
        return True
    if "shell" in p.parts and p.suffix == "":
        return True
    return False


def apply_text_rebrand(crate_renames: list[tuple[str, str]]) -> None:
    preserve_dirs = set(CFG["preserve_dirs"])
    preserve_files = set(CFG["preserve_files"])
    transform = build_replacer(crate_renames)

    changed_files = 0
    scanned_files = 0
    for p in ROOT.rglob("*"):
        if not p.is_file():
            continue
        rel = p.relative_to(ROOT).as_posix()
        if rel in preserve_files or any(part in preserve_dirs for part in p.parts):
            continue
        if not is_text_file(p):
            continue
        scanned_files += 1
        try:
            raw = p.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        if "\0" in raw:
            continue
        updated = transform(raw)
        if updated != raw:
            p.write_text(updated, encoding="utf-8")
            changed_files += 1

    print(f"[stage4] Rebranded {changed_files}/{scanned_files} text files cleanly")


def fix_known_edge_cases() -> None:
    """Apply targeted semantic adjustments after clean-room rebrand."""
    root_cargo = ROOT / "Cargo.toml"
    txt = root_cargo.read_text(encoding="utf-8")
    txt = txt.replace(
        'aiden-icons = { path = "app/aiden-studio-icons" }',
        'aiden-studio-icons = { path = "app/aiden-studio-icons" }',
    )
    root_cargo.write_text(txt, encoding="utf-8")

    i18n_rs = ROOT / "app/aiden/src/i18n.rs"
    if i18n_rs.exists():
        txt = i18n_rs.read_text(encoding="utf-8")
        txt = txt.replace('domain: "aiden-aiden"', 'domain: "aiden-studio"')
        i18n_rs.write_text(txt, encoding="utf-8")

    app_cargo = ROOT / "app/aiden/Cargo.toml"
    if app_cargo.exists():
        txt = app_cargo.read_text(encoding="utf-8")
        txt = re.sub(
            r'^description\s*=\s*"[^"]*"',
            'description = "Aiden Studio: RBC sovereign GPU-native multi-persona workstation (Aiden Code, Aiden Workbench, Aiden Desk, Aiden Governance, Aiden Companion)."',
            txt,
            count=1,
            flags=re.M,
        )
        app_cargo.write_text(txt, encoding="utf-8")

    eb = ROOT / "tools/engine-boundary.py"
    if eb.exists():
        txt = eb.read_text(encoding="utf-8")
        txt = re.sub(
            r'APP_NAMES\s*=\s*re\.compile\([\s\S]*?\)',
            'APP_NAMES = re.compile(\n'
            '\tr"(?<![A-Za-z0-9])(?:aiden-studio-icons|aiden_studio_icons|aiden-companion|aiden_companion|aiden-lens|aiden_lens|aiden-surface|aiden_surface|aiden-extensions|aiden_extensions|aiden-prompt|aiden_prompt|aiden-acpchat|aiden_acpchat|aiden-ask|aiden_ask|aiden-docs|aiden_docs|aiden-tray|aiden_tray|aiden-web|aiden_web)(?![A-Za-z0-9])",\n'
            '\tre.IGNORECASE,\n'
            ')',
            txt,
            count=1,
        )
        eb.write_text(txt, encoding="utf-8")

    print("[stage5] Applied post-rebrand semantic adjustments")


def main() -> int:
    print(f"=== Aiden Studio Clean-Room Sovereignty Pipeline ({ROOT}) ===")
    crate_renames = collect_crate_renames()
    print(f"[stage0] Collected {len(crate_renames)} exact crate rename pairs")
    preserve_mit_notices()
    excise_clawdi_and_omp_voice()
    prune_locales()
    rename_directories_and_files()
    apply_text_rebrand(crate_renames)
    fix_known_edge_cases()
    print("=== Pipeline complete ===")
    return 0


if __name__ == "__main__":
    sys.exit(main())
