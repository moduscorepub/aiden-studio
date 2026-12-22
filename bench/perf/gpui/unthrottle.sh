#!/usr/bin/env bash
# Writes the GPUI crates that ui-bench patches (README "Unthrottled frames")
# into target/patched/: the exact crates.io sources, checked against the
# checksums Cargo.lock had before the patch, with unthrottle.patch applied.
# Cargo.toml's [patch.crates-io] points there, so run this before any cargo
# command. It does nothing when target/patched/ is already up to date.
set -euo pipefail
cd "$(dirname "$0")"

# name version sha256 (of the .crate, as crates.io's index records it)
crates=(
	"gpui_platform_apple 0.3.0 40c66e5c761edd470af0006b280667165bc660767e4baf1f426eed6315ee7c52"
	"gpui_platform_linux 0.3.0 661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51"
	"gpui_renderer_wgpu 0.3.0 4e18c61ed6fc8c58788a14d847138a601f80e35298c7a51c03e5063624ab1a60"
)

sha256() {
	if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

out=target/patched
stamp="$(sha256 unthrottle.patch) $(sha256 "$0")"
if [[ -f $out/.stamp && $(<"$out/.stamp") == "$stamp" ]]; then
	exit 0
fi

rm -rf "$out"
mkdir -p "$out/crates"
for entry in "${crates[@]}"; do
	read -r name version sum <<<"$entry"
	file="$out/crates/$name-$version.crate"
	cached=$(compgen -G "${CARGO_HOME:-$HOME/.cargo}/registry/cache/*/$name-$version.crate" | head -n1 || true)
	if [[ -n $cached ]]; then
		cp "$cached" "$file"
	else
		curl -fsSL -o "$file" "https://static.crates.io/crates/$name/$name-$version.crate"
	fi
	if [[ $(sha256 "$file") != "$sum" ]]; then
		echo "unthrottle.sh: $name-$version.crate does not match its crates.io checksum" >&2
		exit 1
	fi
	tar -xzf "$file" -C "$out"
done
rm -r "$out/crates"
patch -d "$out" -p1 --forward --quiet <unthrottle.patch
echo "$stamp" >"$out/.stamp"
