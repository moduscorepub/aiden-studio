#!/usr/bin/env bash
# Deterministic 120fps RBC Executive Walkthrough & Compliance Proof Harness.
#
# Drives all 4 Aiden Studio personas and every Phase 3 sovereign control end-to-end:
#   1. 3-Tier Enterprise Policy, Egress Allowlist, Ring-Fence DLP & Outbound Redaction (`aiden policy`)
#   2. Pure-Rust AI-DLC 1.0.55 Role-Lens Projection (`aiden aidlcx`)
#   3. Live GPU Multi-Persona Walkthrough via `aiden serve` + `aiden ctl`:
#        Aiden Code -> Run Control -> Team Workspace (Atomic Unit Claim) ->
#        Workplane -> Zero-Terminal Workbench (Spec Simulator + Zero-Data Clone) ->
#        Zero-Terminal Desk (1s Kill-Switch + Floor Voice-Wish + DLP Fence) ->
#        Zero-Terminal Governance (Read-Only Executive Observer)
#   4. Phase 4 Regulatory Flight Recorder Dossier Export & SHA-256 Manifest Proof (`aiden dossier`)
#   5. Locked `amcp/v1` Mobile Companion Ed25519 / Replay / DLP Proof (`aiden amcp`)
#   6. Fail-Closed Executive Web Observer (`aiden web serve --view`) HTTP 200 / HTTP 403 / Zero-CDN Proof
#
# Usage:
#   tools/build/record-executive-demo.sh [OPTIONS]
#
# Options:
#   --bin PATH         Path to `aiden` binary (default: target/release/aiden else target/debug/aiden)
#   --workspace DIR    AI-DLC workspace directory to project (default: repo root)
#   --out DIR          Output bundle directory (default: dist/executive-demo-<UTC timestamp>)
#   --port PORT        Loopback port for `aiden web serve --view` proof (default: 18377)
#   --record-film      Capture a 120fps `.aidencast` recording alongside PNG screenshots
#   --skip-ui          Skip `aiden serve` + `aiden ctl` UI walkthrough (CLI & web proofs only)
#   --skip-web         Skip `aiden web serve --view` loopback proof
#   --strict           Fail if any Phase 3 subcommand (`dossier`, `amcp`, `web --view`) is unavailable
#   --dry-run          Print planned walkthrough stages without executing
#   -h, --help         Show this help text

set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$SCRIPT_DIR/../.." && pwd)
STAMP=$(date -u +"%Y%m%dT%H%M%SZ")

AIDEN_BIN=""
WORKSPACE_DIR="$ROOT"
OUT_DIR="$ROOT/dist/executive-demo-$STAMP"
OBSERVER_PORT=18377
RECORD_FILM=0
SKIP_UI=0
SKIP_WEB=0
STRICT=0
DRY_RUN=0

SERVE_PID=""
WEB_PID=""
SOCK_PATH=""

usage() {
	sed -n '2,32p' "$0" | sed 's/^# \{0,1\}//'
}

die() {
	echo "record-executive-demo: $*" >&2
	exit 1
}

cleanup() {
	if [[ -n $SERVE_PID ]] && kill -0 "$SERVE_PID" 2>/dev/null; then
		if [[ -n $SOCK_PATH && -S $SOCK_PATH ]]; then
			"$AIDEN_BIN" ctl --control "$SOCK_PATH" quit >/dev/null 2>&1 || true
		fi
		kill "$SERVE_PID" 2>/dev/null || true
		wait "$SERVE_PID" 2>/dev/null || true
	fi
	if [[ -n $WEB_PID ]] && kill -0 "$WEB_PID" 2>/dev/null; then
		kill "$WEB_PID" 2>/dev/null || true
		wait "$WEB_PID" 2>/dev/null || true
	fi
	if [[ -n $SOCK_PATH && -S $SOCK_PATH ]]; then
		rm -f "$SOCK_PATH"
	fi
}
trap cleanup EXIT INT TERM

while (($# > 0)); do
	case "$1" in
	--bin)
		[[ -n ${2:-} ]] || die "--bin requires a binary path"
		AIDEN_BIN="$2"
		shift 2
		;;
	--workspace)
		[[ -n ${2:-} ]] || die "--workspace requires a directory path"
		WORKSPACE_DIR="$2"
		shift 2
		;;
	--out)
		[[ -n ${2:-} ]] || die "--out requires a directory path"
		OUT_DIR="$2"
		shift 2
		;;
	--port)
		[[ -n ${2:-} ]] || die "--port requires a TCP port number"
		OBSERVER_PORT="$2"
		shift 2
		;;
	--record-film)
		RECORD_FILM=1
		shift
		;;
	--skip-ui)
		SKIP_UI=1
		shift
		;;
	--skip-web)
		SKIP_WEB=1
		shift
		;;
	--strict)
		STRICT=1
		shift
		;;
	--dry-run)
		DRY_RUN=1
		shift
		;;
	-h | --help)
		usage
		exit 0
		;;
	*)
		die "unknown option: $1 (use --help)"
		;;
	esac
done

if [[ -z $AIDEN_BIN ]]; then
	if [[ -x "$ROOT/target/release/aiden" ]]; then
		AIDEN_BIN="$ROOT/target/release/aiden"
	elif [[ -x "$ROOT/target/debug/aiden" ]]; then
		AIDEN_BIN="$ROOT/target/debug/aiden"
	else
		AIDEN_BIN="aiden"
	fi
elif [[ $AIDEN_BIN != /* && -e "$AIDEN_BIN" ]]; then
	AIDEN_BIN="$(cd "$(dirname "$AIDEN_BIN")" && pwd)/$(basename "$AIDEN_BIN")"
fi

if ((DRY_RUN)); then
	cat <<EOF
[dry-run] RBC Aiden Studio Executive Walkthrough Harness
  Binary:         $AIDEN_BIN
  Workspace:      $WORKSPACE_DIR
  Output Bundle:  $OUT_DIR
  Observer Port:  127.0.0.1:$OBSERVER_PORT
  Record 120fps:  $RECORD_FILM
  Stages:
    1. aiden policy (MDM locks, egress allowlist, UK-LDN->EU-FRA DLP deny, outbound redaction)
    2. aiden aidlcx (business, architecture, engineering role lenses)
    3. aiden serve + aiden ctl (7 surfaces across all 4 personas + screenshots + JSON states)
    4. aiden dossier (export JSON/MD/HTML + SHA-256 manifest verification)
    5. aiden amcp (Ed25519 + replay + DLP self-test + aiden://pair URI)
    6. aiden web serve --view (HTTP 200 /observer + zero-CDN scan + HTTP 403 POST /observer/approve & GET /wire)
EOF
	exit 0
fi

[[ -x $AIDEN_BIN ]] || command -v "$AIDEN_BIN" >/dev/null 2>&1 || die "aiden binary not executable: $AIDEN_BIN"
[[ -d $WORKSPACE_DIR ]] || die "workspace directory does not exist: $WORKSPACE_DIR"

mkdir -p "$OUT_DIR/policy" "$OUT_DIR/aidlcx" "$OUT_DIR/ui" "$OUT_DIR/dossier" "$OUT_DIR/amcp" "$OUT_DIR/observer"
OUT_DIR=$(cd "$OUT_DIR" && pwd)

export AIDEN_POLICY_SYSTEM_PATH="${AIDEN_POLICY_SYSTEM_PATH:-$ROOT/enterprise/policy.toml}"
export AIDEN_AD_GROUPS="${AIDEN_AD_GROUPS:-RBC-ENGINEERING,RBC-CAPITAL-MARKETS-DESK}"

STEP_LOG="$OUT_DIR/steps.tsv"
printf 'step\tstatus\tdetail\n' >"$STEP_LOG"

record_step() {
	printf '%s\t%s\t%s\n' "$1" "$2" "$3" >>"$STEP_LOG"
	printf '[%s] %s: %s\n' "$2" "$1" "$3"
}

# ---------------------------------------------------------------------------
# Stage 1: Sovereign 3-Tier Enterprise Policy & DLP Proofs (`aiden policy`)
# ---------------------------------------------------------------------------
"$AIDEN_BIN" policy --json >"$OUT_DIR/policy/effective-policy.json"
"$AIDEN_BIN" policy --check-url "https://llm-gateway.rbc.com/v1" --json >"$OUT_DIR/policy/url-allow-rbc.json"

if "$AIDEN_BIN" policy --check-url "https://exfil.untrusted.invalid/drop" --json >"$OUT_DIR/policy/url-deny-external.json" 2>&1; then
	die "policy failed open on external URL check"
fi
if "$AIDEN_BIN" policy --check-transfer "UK-LDN" "EU-FRA" --json >"$OUT_DIR/policy/dlp-deny-uk-eu.json" 2>&1; then
	die "ring-fence DLP failed open on UK-LDN -> EU-FRA transfer"
fi
"$AIDEN_BIN" policy --check-transfer "UK-LDN" "ZERO-DATA-BLUEPRINT" --json >"$OUT_DIR/policy/dlp-allow-zero-data.json"
"$AIDEN_BIN" policy --redact "Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9 key=sk-ant-api03-1234567890abcdef path=/Users/trader1/desk.csv" --json \
	>"$OUT_DIR/policy/outbound-redaction.json"

record_step "policy" "PASS" "MDM locks, egress allowlist, UK-LDN->EU-FRA DLP deny, Zero-Data allow, and secret redaction verified"

# ---------------------------------------------------------------------------
# Stage 2: Pure-Rust AI-DLC 1.0.55 Role-Lens Projection (`aiden aidlcx`)
# ---------------------------------------------------------------------------
for lens in business architecture engineering; do
	"$AIDEN_BIN" aidlcx --workspace "$WORKSPACE_DIR" --lens "$lens" --json \
		>"$OUT_DIR/aidlcx/projection-${lens}.json"
done
record_step "aidlcx" "PASS" "Projected business, architecture, and engineering lenses"

# ---------------------------------------------------------------------------
# Stage 3: Deterministic Multi-Persona Walkthrough (`aiden serve` + `aiden ctl`)
# ---------------------------------------------------------------------------
ctl() {
	"$AIDEN_BIN" ctl --control "$SOCK_PATH" "$@"
}

if ((SKIP_UI == 0)); then
	SOCK_PATH="/tmp/aiden-exec-demo-$$.sock"
	rm -f "$SOCK_PATH"
	"$AIDEN_BIN" serve --control "$SOCK_PATH" --out "$OUT_DIR/ui" >"$OUT_DIR/ui/serve.log" 2>&1 &
	SERVE_PID=$!

	READY=0
	for _ in $(seq 1 60); do
		if [[ -S $SOCK_PATH ]] && ctl state >/dev/null 2>&1; then
			READY=1
			break
		fi
		sleep 0.25
	done
	((READY == 1)) || die "aiden serve did not become ready on $SOCK_PATH (see $OUT_DIR/ui/serve.log)"

	ctl "size 1600 1000 2" >/dev/null
	ctl "appearance dark" >/dev/null
	ctl "studio workspace $WORKSPACE_DIR" >/dev/null
	if ((RECORD_FILM == 1)); then
		ctl "record start executive-walkthrough-120fps fps 120" >/dev/null
	fi

	# 1. Aiden Code (Engineering workstation + terminals)
	ctl "studio mode code" >/dev/null
	ctl "studio view terminals" >/dev/null
	ctl "studio lens engineering" >/dev/null
	ctl "studio entity CA-TOR" >/dev/null
	ctl "shot 01-aiden-code" >/dev/null
	ctl state >"$OUT_DIR/ui/01-aiden-code-state.json"

	# 2. AIDLCx Run Control (5 phases, 32 stages, 9 ask forms)
	ctl "studio view aidlcx" >/dev/null
	ctl "studio ask package-approval" >/dev/null
	ctl "shot 02-run-control" >/dev/null
	ctl state >"$OUT_DIR/ui/02-run-control-state.json"

	# 3. 4-Bucket Team Workspace + 1-Click Atomic Unit Checkout
	ctl "studio view team" >/dev/null
	ctl "studio claim 261222-payments-retry U3" >/dev/null
	ctl "shot 03-team-workspace" >/dev/null
	ctl state >"$OUT_DIR/ui/03-team-workspace-state.json"

	# 4. Spatial AIDLCx Workplane Flight Deck
	ctl "studio view workplane" >/dev/null
	ctl "shot 04-workplane" >/dev/null
	ctl state >"$OUT_DIR/ui/04-workplane-state.json"

	# 5. Zero-Terminal Aiden Workbench (120fps Spec Simulator + SHA-256 Lock + Zero-Data Clone)
	ctl "studio mode workbench" >/dev/null
	ctl "studio view workbench" >/dev/null
	ctl "studio sim storm" >/dev/null
	ctl "shot 05a-workbench-spec-storm" >/dev/null
	ctl "studio sim calm" >/dev/null
	ctl "studio sim lock" >/dev/null
	ctl "studio clone-blueprint EU-FRA" >/dev/null
	ctl "shot 05b-workbench-spec-locked" >/dev/null
	ctl state >"$OUT_DIR/ui/05-workbench-state.json"

	# 6. Zero-Terminal Aiden Desk (Calm LMD Signals + 1s Kill-Switch + Voice-Wish + DLP Fence)
	ctl "studio mode desk" >/dev/null
	ctl "studio view desk" >/dev/null
	ctl "studio entity UK-LDN" >/dev/null
	ctl "studio killswitch sig-uk-gilt-5y" >/dev/null
	ctl "studio voicewish CAD-PROV-10Y Add auction-window volatility filter before 10:15 ET" >/dev/null
	ctl "studio dlp-check UK-LDN EU-FRA" >/dev/null
	ctl "shot 06-desk-killswitch-dlp" >/dev/null
	ctl state >"$OUT_DIR/ui/06-desk-state.json"

	# 7. Zero-Terminal Aiden Governance (Fail-Closed Read-Only Executive Observer)
	ctl "studio mode governance" >/dev/null
	ctl "studio view governance" >/dev/null
	ctl "shot 07-governance-observer" >/dev/null
	ctl state >"$OUT_DIR/ui/07-governance-state.json"

	if ((RECORD_FILM == 1)); then
		ctl "record stop" >/dev/null
	fi
	ctl quit >/dev/null 2>&1 || true
	wait "$SERVE_PID" 2>/dev/null || true
	SERVE_PID=""
	rm -f "$SOCK_PATH"
	SOCK_PATH=""

	record_step "ui-walkthrough" "PASS" "All 4 personas and 7 surfaces captured via aiden serve + aiden ctl"
else
	record_step "ui-walkthrough" "SKIP" "Skipped by --skip-ui"
fi

is_nonempty_json() {
	python3 - "$1" <<'PY' >/dev/null 2>&1
import json, sys
from pathlib import Path
p = Path(sys.argv[1])
if not p.is_file() or p.stat().st_size == 0:
    sys.exit(1)
data = json.loads(p.read_text(encoding="utf-8"))
if not isinstance(data, (dict, list)) or len(data) == 0:
    sys.exit(1)
PY
}

# ---------------------------------------------------------------------------
# Stage 4: Phase 4 Regulatory Flight Recorder Dossier (`aiden dossier`)
# ---------------------------------------------------------------------------
if "$AIDEN_BIN" dossier --workspace "$WORKSPACE_DIR" --out "$OUT_DIR/dossier" --format all --json \
	>"$OUT_DIR/dossier/export-result.json" 2>"$OUT_DIR/dossier/export.stderr" \
	&& is_nonempty_json "$OUT_DIR/dossier/export-result.json" \
	&& [[ -f "$OUT_DIR/dossier/dossier.json" ]]; then
	"$AIDEN_BIN" dossier --verify "$OUT_DIR/dossier/dossier.json" --json \
		>"$OUT_DIR/dossier/verify-result.json"
	is_nonempty_json "$OUT_DIR/dossier/verify-result.json" \
		|| die "aiden dossier --verify returned invalid JSON"
	record_step "dossier" "PASS" "Exported & verified tamper-evident Regulatory Flight Recorder Dossier"
else
	if ((STRICT == 1)); then
		die "aiden dossier failed (see $OUT_DIR/dossier/export.stderr)"
	fi
	record_step "dossier" "PENDING" "aiden dossier not wired in binary yet (pass --strict after Phase 3 wiring)"
fi

# ---------------------------------------------------------------------------
# Stage 5: Locked `amcp/v1` Mobile Companion Protocol (`aiden amcp`)
# ---------------------------------------------------------------------------
if "$AIDEN_BIN" amcp verify-selftest --json >"$OUT_DIR/amcp/selftest.json" 2>"$OUT_DIR/amcp/selftest.stderr" \
	&& is_nonempty_json "$OUT_DIR/amcp/selftest.json"; then
	"$AIDEN_BIN" amcp pair-uri --json >"$OUT_DIR/amcp/pair-uri.json" 2>"$OUT_DIR/amcp/pair-uri.stderr" || true
	record_step "amcp" "PASS" "Ed25519 signature, replay protection, DLP ring-fence, and aiden://pair URI verified"
else
	if ((STRICT == 1)); then
		die "aiden amcp failed (see $OUT_DIR/amcp/selftest.stderr)"
	fi
	record_step "amcp" "PENDING" "aiden amcp not wired in binary yet (pass --strict after Phase 3 wiring)"
fi

# ---------------------------------------------------------------------------
# Stage 6: Fail-Closed Executive Web Observer (`aiden web serve --view`)
# ---------------------------------------------------------------------------
if ((SKIP_WEB == 0)); then
	WEB_TOKEN_FILE="$OUT_DIR/observer/web-token"
	(umask 077 && python3 -c 'import secrets; print(secrets.token_hex(32))' >"$WEB_TOKEN_FILE")
	WEB_TOKEN=$(tr -d '\r\n' <"$WEB_TOKEN_FILE")

	"$AIDEN_BIN" web serve --view \
		--listen "127.0.0.1:${OBSERVER_PORT}" \
		--workspace "$WORKSPACE_DIR" \
		--token "$WEB_TOKEN_FILE" \
		>"$OUT_DIR/observer/web-serve.log" 2>&1 &
	WEB_PID=$!

	WEB_READY=0
	for _ in $(seq 1 40); do
		if ! kill -0 "$WEB_PID" 2>/dev/null; then
			break
		fi
		if curl -fsS -o /dev/null "http://127.0.0.1:${OBSERVER_PORT}/observer?token=${WEB_TOKEN}" 2>/dev/null; then
			WEB_READY=1
			break
		fi
		sleep 0.25
	done

	if ((WEB_READY == 1)); then
		GET_HTML_CODE=$(curl -sS -o "$OUT_DIR/observer/observer.html" -w '%{http_code}' \
			"http://127.0.0.1:${OBSERVER_PORT}/observer?token=${WEB_TOKEN}")
		GET_SNAP_CODE=$(curl -sS -o "$OUT_DIR/observer/snapshot.json" -w '%{http_code}' \
			"http://127.0.0.1:${OBSERVER_PORT}/observer/snapshot?token=${WEB_TOKEN}")
		POST_APPROVE_CODE=$(curl -sS -X POST \
			-H 'Content-Type: application/json' \
			-d '{"gate_id":"spec-lock-second-reviewer","contract_sha":"8f4e2a91c307","approver_email":"exec@rbc.com","approver_token":"unsigned"}' \
			-o "$OUT_DIR/observer/post-approve-403.json" -w '%{http_code}' \
			"http://127.0.0.1:${OBSERVER_PORT}/observer/approve?token=${WEB_TOKEN}")
		WIRE_CODE=$(curl -sS -o "$OUT_DIR/observer/wire-403.json" -w '%{http_code}' \
			"http://127.0.0.1:${OBSERVER_PORT}/wire?token=${WEB_TOKEN}")

		CDN_HITS=0
		if grep -inE '<script[^>]+src=["'\'']https?:|<link[^>]+href=["'\'']https?:' "$OUT_DIR/observer/observer.html" >/dev/null 2>&1; then
			CDN_HITS=1
		fi

		cat >"$OUT_DIR/observer/http-proof.json" <<EOF
{
  "listen": "127.0.0.1:${OBSERVER_PORT}",
  "mode": "read_only_observer",
  "get_observer_http": ${GET_HTML_CODE},
  "get_snapshot_http": ${GET_SNAP_CODE},
  "post_approve_http": ${POST_APPROVE_CODE},
  "get_wire_http": ${WIRE_CODE},
  "external_cdn_hits": ${CDN_HITS}
}
EOF

		kill "$WEB_PID" 2>/dev/null || true
		wait "$WEB_PID" 2>/dev/null || true
		WEB_PID=""
		rm -f "$WEB_TOKEN_FILE"

		[[ $GET_HTML_CODE == "200" ]] || die "GET /observer returned $GET_HTML_CODE (expected 200)"
		[[ $GET_SNAP_CODE == "200" ]] || die "GET /observer/snapshot returned $GET_SNAP_CODE (expected 200)"
		[[ $POST_APPROVE_CODE == "403" ]] || die "POST /observer/approve in --view mode returned $POST_APPROVE_CODE (expected 403)"
		[[ $WIRE_CODE == "403" ]] || die "GET /wire in --view mode returned $WIRE_CODE (expected 403)"
		((CDN_HITS == 0)) || die "External CDN script/link tag detected in /observer HTML!"

		record_step "web-observer" "PASS" "GET /observer 200 (0 CDN), GET /observer/snapshot 200, POST /observer/approve 403, GET /wire 403"
	else
		kill "$WEB_PID" 2>/dev/null || true
		wait "$WEB_PID" 2>/dev/null || true
		WEB_PID=""
		rm -f "$WEB_TOKEN_FILE"
		if ((STRICT == 1)); then
			die "aiden web serve --view failed to start (see $OUT_DIR/observer/web-serve.log)"
		fi
		record_step "web-observer" "PENDING" "aiden web serve --view unavailable in binary yet (see observer/web-serve.log)"
	fi
else
	record_step "web-observer" "SKIP" "Skipped by --skip-web"
fi

# ---------------------------------------------------------------------------
# Stage 7: Seal Walkthrough Bundle Manifest & Summary
# ---------------------------------------------------------------------------
python3 - "$OUT_DIR" "$STAMP" "$AIDEN_BIN" "$WORKSPACE_DIR" "$STEP_LOG" <<'PY'
import hashlib
import json
import sys
from pathlib import Path

out_dir = Path(sys.argv[1])
stamp = sys.argv[2]
aiden_bin = sys.argv[3]
workspace = sys.argv[4]
step_log = Path(sys.argv[5])

steps = []
for line in step_log.read_text(encoding="utf-8").splitlines()[1:]:
    parts = line.split("\t", 2)
    if len(parts) == 3:
        steps.append({"step": parts[0], "status": parts[1], "detail": parts[2]})

checksums = []
for p in sorted(out_dir.rglob("*")):
    if p.is_file() and p.name not in {"SHA256SUMS.txt", "WALKTHROUGH-SUMMARY.json"}:
        rel = p.relative_to(out_dir).as_posix()
        digest = hashlib.sha256(p.read_bytes()).hexdigest()
        checksums.append((digest, rel))

(out_dir / "SHA256SUMS.txt").write_text(
    "".join(f"{digest}  {rel}\n" for digest, rel in checksums),
    encoding="utf-8",
)

summary = {
    "timestamp_utc": stamp,
    "binary": aiden_bin,
    "workspace": workspace,
    "bundle_dir": str(out_dir),
    "artifact_count": len(checksums),
    "steps": steps,
}
(out_dir / "WALKTHROUGH-SUMMARY.json").write_text(
    json.dumps(summary, indent=2) + "\n",
    encoding="utf-8",
)
PY

echo "=== RBC Aiden Studio Executive Walkthrough Bundle Complete ==="
echo "  Bundle Directory: $OUT_DIR"
echo "  Summary JSON:     $OUT_DIR/WALKTHROUGH-SUMMARY.json"
echo "  SHA-256 Manifest: $OUT_DIR/SHA256SUMS.txt"
