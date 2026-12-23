#!/usr/bin/env bash
# Native macOS arm64 / x86_64 / universal sovereign packager for RBC Aiden Studio.
#
# Assembles a notarization-ready `Aiden Studio.app` (`ca.rbc.aidenstudio`,
# `aiden://` URL scheme), embeds `LICENSE`, `THIRD-PARTY-NOTICES.txt`, and the
# Tier-1 enterprise MDM policy sample (`enterprise/policy.toml`) inside
# `Contents/Resources/`, optionally signs with `Developer ID Application`,
# builds a compressed `.dmg` via `hdiutil`, and emits both a SHA-256 checksum
# manifest and a CycloneDX 1.5 JSON SBOM targeting RBC Artifactory:
#   https://artifactory.rbc.com/artifactory/aiden-release
#
# Usage:
#   tools/build/package-rbc-macos-dmg.sh [OPTIONS]
#
# Options:
#   --arch arm64|x86_64|universal  Target architecture (default: host arch)
#   --version X.Y.Z                Release version (default: workspace Cargo.toml)
#   --bin PATH                     Use prebuilt `aiden` binary instead of cargo build
#   --tray-bin PATH                Optional prebuilt `aiden-tray` helper binary
#   --out DIR                      Output directory (default: dist/macos)
#   --policy PATH                  Tier-1 MDM sample policy (default: enterprise/policy.toml)
#   --entitlements PATH            Entitlements plist (default: app/aiden/assets/macos-entitlements.plist)
#   --identity NAME                Codesign identity (e.g. "Developer ID Application: ...")
#   --artifactory-url URL          Artifactory release base URL
#   --stage-only                   Stage & verify .app + SHA-256 + SBOM; skip hdiutil DMG
#   --dry-run                      Validate inputs and print planned actions without writing
#   -h, --help                     Show this help text

set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$SCRIPT_DIR/../.." && pwd)

ARCH=""
VERSION=""
BIN_PATH=""
TRAY_BIN_PATH=""
OUT_DIR="$ROOT/dist/macos"
POLICY_SAMPLE="$ROOT/enterprise/policy.toml"
ENTITLEMENTS="$ROOT/app/aiden/assets/macos-entitlements.plist"
SIGN_IDENTITY="${AIDEN_MACOS_SIGN_IDENTITY:-}"
ARTIFACTORY_BASE="${AIDEN_ARTIFACTORY_URL:-https://artifactory.rbc.com/artifactory/aiden-release}"
CARGO_REGISTRY_URL="${AIDEN_CARGO_REGISTRY_URL:-https://artifactory.rbc.com/artifactory/api/cargo/rust-virtual}"
STAGE_ONLY=0
DRY_RUN=0

usage() {
	sed -n '2,28p' "$0" | sed 's/^# \{0,1\}//'
}

die() {
	echo "package-rbc-macos-dmg: $*" >&2
	exit 1
}

while (($# > 0)); do
	case "$1" in
	--arch)
		[[ -n ${2:-} ]] || die "--arch requires arm64|x86_64|universal"
		ARCH="$2"
		shift 2
		;;
	--version)
		[[ -n ${2:-} ]] || die "--version requires X.Y.Z"
		VERSION="$2"
		shift 2
		;;
	--bin)
		[[ -n ${2:-} ]] || die "--bin requires a binary path"
		BIN_PATH="$2"
		shift 2
		;;
	--tray-bin)
		[[ -n ${2:-} ]] || die "--tray-bin requires a binary path"
		TRAY_BIN_PATH="$2"
		shift 2
		;;
	--out)
		[[ -n ${2:-} ]] || die "--out requires a directory path"
		OUT_DIR="$2"
		shift 2
		;;
	--policy)
		[[ -n ${2:-} ]] || die "--policy requires a file path"
		POLICY_SAMPLE="$2"
		shift 2
		;;
	--entitlements)
		[[ -n ${2:-} ]] || die "--entitlements requires a plist path"
		ENTITLEMENTS="$2"
		shift 2
		;;
	--identity)
		[[ -n ${2:-} ]] || die "--identity requires a signing identity name"
		SIGN_IDENTITY="$2"
		shift 2
		;;
	--artifactory-url)
		[[ -n ${2:-} ]] || die "--artifactory-url requires a URL"
		ARTIFACTORY_BASE="${2%/}"
		shift 2
		;;
	--stage-only)
		STAGE_ONLY=1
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

if [[ -z $ARCH ]]; then
	case "$(uname -m)" in
	arm64 | aarch64) ARCH="arm64" ;;
	x86_64) ARCH="x86_64" ;;
	*) die "unsupported host architecture: $(uname -m)" ;;
	esac
fi

case "$ARCH" in
arm64 | x86_64 | universal) ;;
*) die "invalid --arch '$ARCH' (expected arm64, x86_64, or universal)" ;;
esac

if [[ -z $VERSION ]]; then
	VERSION=$(awk '
		/^\[workspace\.package\]/ { in_ws = 1; next }
		/^\[/ && in_ws { in_ws = 0 }
		in_ws && /^version[[:space:]]*=/ {
			gsub(/.*=[[:space:]]*"/, "", $0)
			gsub(/".*/, "", $0)
			print $0
			exit
		}
	' "$ROOT/Cargo.toml")
	[[ -n $VERSION ]] || VERSION="0.1.0"
fi

# Resolve relative paths against repo root when needed.
resolve_path() {
	local raw="$1"
	if [[ $raw == /* ]]; then
		printf '%s\n' "$raw"
	elif [[ -e "$raw" ]]; then
		printf '%s/%s\n' "$(cd "$(dirname "$raw")" && pwd)" "$(basename "$raw")"
	else
		printf '%s/%s\n' "$ROOT" "$raw"
	fi
}

if [[ -n $BIN_PATH ]]; then
	BIN_PATH=$(resolve_path "$BIN_PATH")
fi
if [[ -n $TRAY_BIN_PATH ]]; then
	TRAY_BIN_PATH=$(resolve_path "$TRAY_BIN_PATH")
fi
POLICY_SAMPLE=$(resolve_path "$POLICY_SAMPLE")
ENTITLEMENTS=$(resolve_path "$ENTITLEMENTS")

# Mandatory compliance & bundle template checks (fail closed before work begins).
for req in "$ROOT/LICENSE" "$ROOT/THIRD-PARTY-NOTICES.txt" "$POLICY_SAMPLE" "$ENTITLEMENTS"; do
	[[ -f $req ]] || die "required file missing: $req"
done

BUNDLE_TEMPLATE="$ROOT/app/aiden/assets/macos/Aiden Studio.app"
ICON_ICNS="$ROOT/app/aiden/assets/icon/aiden.icns"
[[ -d $BUNDLE_TEMPLATE ]] || die "macOS bundle template missing: $BUNDLE_TEMPLATE"
[[ -f $ICON_ICNS ]] || die "macOS icon missing: $ICON_ICNS"

if [[ -n $BIN_PATH && ! -f $BIN_PATH ]]; then
	die "provided --bin does not exist: $BIN_PATH"
fi
if [[ -n $TRAY_BIN_PATH && ! -f $TRAY_BIN_PATH ]]; then
	die "provided --tray-bin does not exist: $TRAY_BIN_PATH"
fi

ARTIFACT_BASENAME="Aiden-Studio-${VERSION}-macos-${ARCH}"
DMG_NAME="${ARTIFACT_BASENAME}.dmg"
SBOM_NAME="${ARTIFACT_BASENAME}.cdx.json"
MANIFEST_NAME="SHA256SUMS.txt"
ARTIFACTORY_TARGET="${ARTIFACTORY_BASE}/macos/${ARCH}/${VERSION}"

if ((DRY_RUN)); then
	cat <<EOF
[dry-run] RBC Aiden Studio macOS Sovereign Packager
  Root:             $ROOT
  Version:          $VERSION
  Architecture:     $ARCH
  Binary Source:    ${BIN_PATH:-cargo build --release --locked (registry: $CARGO_REGISTRY_URL)}
  Tray Source:      ${TRAY_BIN_PATH:-auto-detect or omit}
  Bundle Template:  $BUNDLE_TEMPLATE
  Bundle ID:        ca.rbc.aidenstudio (URL scheme: aiden://)
  Policy Sample:    $POLICY_SAMPLE -> Contents/Resources/policy.toml
  Notices:          LICENSE, THIRD-PARTY-NOTICES.txt -> Contents/Resources/
  Signing Identity: ${SIGN_IDENTITY:-ad-hoc (-)}
  Stage Only:       $STAGE_ONLY
  Output Dir:       $OUT_DIR
  Planned Outputs:
    - $OUT_DIR/Aiden Studio.app
    - $OUT_DIR/$MANIFEST_NAME
    - $OUT_DIR/$SBOM_NAME
$( ((STAGE_ONLY == 0)) && printf '    - %s/%s\n' "$OUT_DIR" "$DMG_NAME" )
  Artifactory Target:
    $ARTIFACTORY_TARGET/
EOF
	exit 0
fi

[[ $(uname -s) == Darwin ]] || die "native macOS packaging requires a Darwin host"

mkdir -p "$OUT_DIR"
OUT_DIR=$(cd "$OUT_DIR" && pwd)

TMP_WORK=$(mktemp -d)
trap 'rm -rf "$TMP_WORK"' EXIT

build_target_pair() {
	local rust_triple="$1"
	local rustc_bin
	if command -v rustup >/dev/null 2>&1; then
		rustc_bin=$(dirname "$(rustup which rustc)")
		export PATH="$rustc_bin:$PATH"
	fi
	export AIDEN_VERSION="$VERSION"
	export AIDEN_BUILD_COMMIT="${AIDEN_BUILD_COMMIT:-$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo sovereign)}"
	export CARGO_INCREMENTAL=0
	(
		cd "$ROOT"
		cargo build --release --locked --target "$rust_triple" -p aiden --bin aiden --no-default-features --features "workplane"
		cargo build --release --locked --target "$rust_triple" -p aiden-tray --bin aiden-tray
	) >&2
}

if [[ -z $BIN_PATH ]]; then
	case "$ARCH" in
	arm64)
		build_target_pair "aarch64-apple-darwin"
		BIN_PATH="$ROOT/target/aarch64-apple-darwin/release/aiden"
		TRAY_BIN_PATH="$ROOT/target/aarch64-apple-darwin/release/aiden-tray"
		;;
	x86_64)
		build_target_pair "x86_64-apple-darwin"
		BIN_PATH="$ROOT/target/x86_64-apple-darwin/release/aiden"
		TRAY_BIN_PATH="$ROOT/target/x86_64-apple-darwin/release/aiden-tray"
		;;
	universal)
		build_target_pair "aarch64-apple-darwin"
		build_target_pair "x86_64-apple-darwin"
		BIN_PATH="$TMP_WORK/aiden-universal"
		TRAY_BIN_PATH="$TMP_WORK/aiden-tray-universal"
		lipo -create \
			"$ROOT/target/aarch64-apple-darwin/release/aiden" \
			"$ROOT/target/x86_64-apple-darwin/release/aiden" \
			-output "$BIN_PATH"
		lipo -create \
			"$ROOT/target/aarch64-apple-darwin/release/aiden-tray" \
			"$ROOT/target/x86_64-apple-darwin/release/aiden-tray" \
			-output "$TRAY_BIN_PATH"
		;;
	esac
else
	if [[ -z $TRAY_BIN_PATH && -x "$(dirname "$BIN_PATH")/aiden-tray" ]]; then
		TRAY_BIN_PATH="$(dirname "$BIN_PATH")/aiden-tray"
	fi
fi

APP_BUNDLE="$OUT_DIR/Aiden Studio.app"
rm -rf "$APP_BUNDLE"
cp -R "$BUNDLE_TEMPLATE" "$APP_BUNDLE"

# Patch version tokens safely in staged bundle Info.plist files.
sed -i '' "s/@VERSION@/${VERSION}/g" "$APP_BUNDLE/Contents/Info.plist"

HELPER_BUNDLE="$APP_BUNDLE/Contents/Helpers/Aiden Studio Tray.app"
if [[ -n $TRAY_BIN_PATH && -f $TRAY_BIN_PATH ]]; then
	mkdir -p "$HELPER_BUNDLE/Contents/MacOS" "$HELPER_BUNDLE/Contents/Resources"
	sed -i '' "s/@VERSION@/${VERSION}/g" "$HELPER_BUNDLE/Contents/Info.plist"
	cp "$TRAY_BIN_PATH" "$HELPER_BUNDLE/Contents/MacOS/aiden"
	chmod 0755 "$HELPER_BUNDLE/Contents/MacOS/aiden"
	cp "$ICON_ICNS" "$HELPER_BUNDLE/Contents/Resources/aiden.icns"
else
	# Remove unpopulated helper bundle so strict bundle/codesign validation passes.
	rm -rf "$HELPER_BUNDLE"
fi

mkdir -p "$APP_BUNDLE/Contents/MacOS" "$APP_BUNDLE/Contents/Resources"
# Use APFS copy-on-write clone when supported for fast staging of large debug/release binaries.
if ! cp -c "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/aiden" 2>/dev/null; then
	cp "$BIN_PATH" "$APP_BUNDLE/Contents/MacOS/aiden"
fi
chmod 0755 "$APP_BUNDLE/Contents/MacOS/aiden"

cp "$ICON_ICNS" "$APP_BUNDLE/Contents/Resources/aiden.icns"
cp "$ROOT/LICENSE" "$APP_BUNDLE/Contents/Resources/LICENSE"
cp "$ROOT/THIRD-PARTY-NOTICES.txt" "$APP_BUNDLE/Contents/Resources/THIRD-PARTY-NOTICES.txt"
cp "$POLICY_SAMPLE" "$APP_BUNDLE/Contents/Resources/policy.toml"
chmod 0644 \
	"$APP_BUNDLE/Contents/Resources/aiden.icns" \
	"$APP_BUNDLE/Contents/Resources/LICENSE" \
	"$APP_BUNDLE/Contents/Resources/THIRD-PARTY-NOTICES.txt" \
	"$APP_BUNDLE/Contents/Resources/policy.toml"

# Verify Info.plist syntax, bundle identifier, and aiden:// URL scheme.
plutil -lint "$APP_BUNDLE/Contents/Info.plist" >/dev/null
BUNDLE_ID=$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$APP_BUNDLE/Contents/Info.plist")
URL_SCHEME=$(/usr/libexec/PlistBuddy -c "Print :CFBundleURLTypes:0:CFBundleURLSchemes:0" "$APP_BUNDLE/Contents/Info.plist")
[[ $BUNDLE_ID == "ca.rbc.aidenstudio" ]] || die "unexpected CFBundleIdentifier: $BUNDLE_ID"
[[ $URL_SCHEME == "aiden" ]] || die "unexpected URL scheme: $URL_SCHEME"

# Code signing (Developer ID Application when --identity is supplied, else ad-hoc).
if command -v codesign >/dev/null 2>&1; then
	if [[ -n $SIGN_IDENTITY ]]; then
		if [[ -d $HELPER_BUNDLE ]]; then
			codesign --force --options runtime --timestamp \
				--entitlements "$ENTITLEMENTS" \
				--sign "$SIGN_IDENTITY" "$HELPER_BUNDLE"
		fi
		codesign --force --options runtime --timestamp \
			--entitlements "$ENTITLEMENTS" \
			--sign "$SIGN_IDENTITY" "$APP_BUNDLE"
		codesign --verify --deep --strict "$APP_BUNDLE"
	else
		if [[ -d $HELPER_BUNDLE ]]; then
			codesign --force --entitlements "$ENTITLEMENTS" --sign - "$HELPER_BUNDLE" >/dev/null 2>&1
		fi
		codesign --force --entitlements "$ENTITLEMENTS" --sign - "$APP_BUNDLE" >/dev/null 2>&1
		codesign --verify --deep --strict "$APP_BUNDLE"
	fi
fi

DMG_PATH=""
if ((STAGE_ONLY == 0)); then
	DMG_STAGE="$TMP_WORK/dmg-root"
	mkdir -p "$DMG_STAGE"
	if ! cp -c -R "$APP_BUNDLE" "$DMG_STAGE/Aiden Studio.app" 2>/dev/null; then
		cp -R "$APP_BUNDLE" "$DMG_STAGE/Aiden Studio.app"
	fi
	ln -s /Applications "$DMG_STAGE/Applications"
	cp "$POLICY_SAMPLE" "$DMG_STAGE/enterprise-policy.sample.toml"

	DMG_PATH="$OUT_DIR/$DMG_NAME"
	rm -f "$DMG_PATH"
	hdiutil create \
		-volname "Aiden Studio $VERSION" \
		-srcfolder "$DMG_STAGE" \
		-ov \
		-format UDZO \
		"$DMG_PATH" >/dev/null

	if [[ -n $SIGN_IDENTITY ]] && command -v codesign >/dev/null 2>&1; then
		codesign --force --timestamp --sign "$SIGN_IDENTITY" "$DMG_PATH"
	fi
fi

# Generate SHA-256 checksum manifest.
MANIFEST_PATH="$OUT_DIR/$MANIFEST_NAME"
{
	(
		cd "$OUT_DIR"
		shasum -a 256 \
			"Aiden Studio.app/Contents/MacOS/aiden" \
			"Aiden Studio.app/Contents/Info.plist" \
			"Aiden Studio.app/Contents/Resources/LICENSE" \
			"Aiden Studio.app/Contents/Resources/THIRD-PARTY-NOTICES.txt" \
			"Aiden Studio.app/Contents/Resources/policy.toml"
		if [[ -n $DMG_PATH ]]; then
			shasum -a 256 "$DMG_NAME"
		fi
	)
} >"$MANIFEST_PATH"

# Generate CycloneDX 1.5 JSON SBOM summary using stdlib Python.
SBOM_PATH="$OUT_DIR/$SBOM_NAME"
python3 - "$ROOT" "$OUT_DIR" "$VERSION" "$ARCH" "$ARTIFACTORY_TARGET" "$MANIFEST_PATH" "$SBOM_PATH" <<'PY'
import hashlib
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

root = Path(sys.argv[1])
out_dir = Path(sys.argv[2])
version = sys.argv[3]
arch = sys.argv[4]
artifactory_target = sys.argv[5]
manifest_path = Path(sys.argv[6])
sbom_path = Path(sys.argv[7])

cargo_lock = root / "Cargo.lock"
lock_packages = []
if cargo_lock.exists():
    name = None
    ver = None
    for line in cargo_lock.read_text(encoding="utf-8").splitlines():
        if line == "[[package]]":
            if name and ver:
                lock_packages.append((name, ver))
            name, ver = None, None
        elif line.startswith('name = "'):
            name = line.split('"', 2)[1]
        elif line.startswith('version = "'):
            ver = line.split('"', 2)[1]
    if name and ver:
        lock_packages.append((name, ver))

artifact_hashes = []
for line in manifest_path.read_text(encoding="utf-8").splitlines():
    parts = line.split(None, 1)
    if len(parts) == 2:
        artifact_hashes.append({"path": parts[1].strip(), "sha256": parts[0].strip()})

aiden_crates = sorted({(n, v) for n, v in lock_packages if n.startswith("aiden")})
third_party_count = len(lock_packages) - len(aiden_crates)
lock_sha = hashlib.sha256(cargo_lock.read_bytes()).hexdigest() if cargo_lock.exists() else ""

sbom = {
    "bomFormat": "CycloneDX",
    "specVersion": "1.5",
    "version": 1,
    "metadata": {
        "timestamp": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "supplier": {
            "name": "Royal Bank of Canada (RBC)",
            "url": ["https://aiden.rbc.com"],
        },
        "component": {
            "type": "application",
            "name": "Aiden Studio",
            "version": version,
            "purl": f"pkg:generic/rbc/aiden-studio@{version}?arch={arch}&os=macos",
            "licenses": [{"license": {"id": "MIT"}}],
            "properties": [
                {"name": "rbc:bundle-id", "value": "ca.rbc.aidenstudio"},
                {"name": "rbc:url-scheme", "value": "aiden://"},
                {"name": "rbc:artifactory-target", "value": artifactory_target},
                {"name": "rbc:cargo-lock-sha256", "value": lock_sha},
                {"name": "rbc:workspace-crate-count", "value": str(len(aiden_crates))},
                {"name": "rbc:third-party-crate-count", "value": str(third_party_count)},
                {"name": "rbc:external-git-deps", "value": "0"},
            ],
        },
    },
    "components": [
        {
            "type": "library",
            "name": crate_name,
            "version": crate_ver,
            "purl": f"pkg:cargo/{crate_name}@{crate_ver}",
            "licenses": [{"license": {"id": "MIT"}}],
        }
        for crate_name, crate_ver in aiden_crates
    ],
    "rbcArtifacts": artifact_hashes,
}

sbom_path.write_text(json.dumps(sbom, indent=2) + "\n", encoding="utf-8")
PY

echo "=== RBC Aiden Studio macOS Sovereign Package Ready ==="
echo "  App Bundle:         $APP_BUNDLE"
echo "  Bundle Identifier:  $BUNDLE_ID (scheme: ${URL_SCHEME}://)"
echo "  Signing Mode:       ${SIGN_IDENTITY:-ad-hoc (-)}"
if [[ -n $DMG_PATH ]]; then
	echo "  Disk Image:         $DMG_PATH"
else
	echo "  Disk Image:         skipped (--stage-only)"
fi
echo "  SHA-256 Manifest:   $MANIFEST_PATH"
echo "  CycloneDX SBOM:     $SBOM_PATH"
echo "  Artifactory Target: $ARTIFACTORY_TARGET/"
echo "  Upload Command:"
echo "    curl -fsS -H \"Authorization: Bearer \$RBC_ARTIFACTORY_TOKEN\" \\"
echo "      -T \"$MANIFEST_PATH\" \"$ARTIFACTORY_TARGET/$MANIFEST_NAME\""
echo "    curl -fsS -H \"Authorization: Bearer \$RBC_ARTIFACTORY_TOKEN\" \\"
echo "      -T \"$SBOM_PATH\" \"$ARTIFACTORY_TARGET/$SBOM_NAME\""
if [[ -n $DMG_PATH ]]; then
	echo "    curl -fsS -H \"Authorization: Bearer \$RBC_ARTIFACTORY_TOKEN\" \\"
	echo "      -T \"$DMG_PATH\" \"$ARTIFACTORY_TARGET/$DMG_NAME\""
fi
