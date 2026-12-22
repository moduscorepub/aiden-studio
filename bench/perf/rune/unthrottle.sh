#!/usr/bin/env bash
# macOS only (README "Unthrottled frames"): vendors the Rune crates Cargo.lock pins into
# target/patched/vendor/ with unthrottle.patch applied, and writes target/patched/config.toml,
# a Cargo source replacement that builds the pinned Rune git source from that directory:
#
#   ./unthrottle.sh && cargo build --release --config target/patched/config.toml
#
# Cargo.lock and Cargo.toml stay as they are (a source replacement keeps the locked git
# source), and builds without the --config, as on Linux, use the pristine pinned revision.
# The patch is inert unless RUNE_UNTHROTTLED=1, which the app sets for --unthrottled on macOS.
# It does nothing when target/patched/ is already up to date.
set -euo pipefail
cd "$(dirname "$0")"

sha256() {
	if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

out=target/patched
stamp="$(sha256 unthrottle.patch) $(sha256 "$0") $(sha256 Cargo.lock)"
if [[ -f $out/.stamp && $(<"$out/.stamp") == "$stamp" ]]; then
	exit 0
fi

# The pinned source, as Cargo.lock records it: git+https://github.com/anomalyco/rune?rev=<rev>.
source=$(grep -m1 -o 'git+https://github.com/anomalyco/rune?rev=[0-9a-f]*' Cargo.lock)
rev=${source##*rev=}

rm -rf "$out"
mkdir -p "$out/vendor"
# Every locked dependency, exactly as Cargo resolved it (workspace inheritance resolved), then
# only the packages that come from Rune's git source are kept.
cargo vendor --locked --quiet "$out/all" >/dev/null
awk -v src="$source" '
	/^\[\[package\]\]/ { name = "" }
	/^name = / { gsub(/"/, "", $3); name = $3 }
	/^source = / && index($0, src) { print name }
' Cargo.lock | while read -r name; do
	mv "$out/all/$name" "$out/vendor/$name"
done
rm -rf "$out/all"

patch -d "$out/vendor" -p1 --forward --quiet <unthrottle.patch
# Cargo checks vendored files against .cargo-checksum.json; the patched crates list none.
for crate in $(sed -n 's#^+++ b/\([^/]*\)/.*#\1#p' unthrottle.patch | sort -u); do
	echo '{"files":{},"package":null}' >"$out/vendor/$crate/.cargo-checksum.json"
done

cat >"$out/config.toml" <<EOF
[source."$source"]
git = "https://github.com/anomalyco/rune"
rev = "$rev"
replace-with = "rune-unthrottled"

[source.rune-unthrottled]
directory = "$PWD/$out/vendor"
EOF
echo "$stamp" >"$out/.stamp"
