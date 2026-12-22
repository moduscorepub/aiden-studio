#!/usr/bin/env bash
# bash tools/smoke/linux.sh weston|sway|x11 vulkan|gl PACKAGE_OR_BINARY [LOG_DIRECTORY]
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)

inside=false
if [[ ${1:-} == --inside ]]; then inside=true; shift; fi
case "${1:-}:${2:-}" in
	weston:vulkan|weston:gl|sway:vulkan|sway:gl|x11:vulkan) ;;
	*) echo "usage: $0 weston|sway|x11 vulkan|gl PACKAGE_OR_BINARY [LOG_DIRECTORY]" >&2; exit 2 ;;
esac
compositor=$1 gpu=$2 package=${3:?provide an unpacked Linux package or executable}
logs=${4:-$root/target/smoke/$compositor-$gpu}
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)

if ! $inside; then
	package=$(cd "$(dirname "$package")" && pwd)/$(basename "$package")
	[[ -f "$package" || -d "$package" ]] || { echo "No package: $package" >&2; exit 2; }
	uid=$(id -u)
	if ((uid == 0)); then
		# Sway refuses to run as root. The root group still owns the logs.
		uid=1000
		chmod g+w "$logs"
	fi
	docker build --target smoke -t "aiden-linux-smoke:$uid-$(id -g)" \
		--build-arg "SMOKE_UID=$uid" --build-arg "SMOKE_GID=$(id -g)" \
		- <"$root/tools/linux/Dockerfile"
	# Keeping the package tree together preserves runtime dependencies and notices.
	if [[ -f "$package" ]]; then mount=/artifact/aiden; else mount=/artifact; fi
	exec docker run --rm --init \
		-v "$package:$mount:ro" -v "$here:/smoke:ro" -v "$logs:/out" \
		"aiden-linux-smoke:$uid-$(id -g)" bash /smoke/linux.sh --inside "$compositor" "$gpu" "$mount" /out
fi

# shellcheck source=tools/smoke/display.sh
source "$here/display.sh"
export XDG_RUNTIME_DIR
XDG_RUNTIME_DIR=$(mktemp -d)
cleanup() {
	stop_displays
	rm -f "$XDG_RUNTIME_DIR/sway.conf"
	rmdir "$XDG_RUNTIME_DIR" 2>/dev/null || true
}
trap cleanup EXIT

export AIDEN_GPU=cpu AIDEN_GPU_API=$gpu LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe
case $gpu in
	vulkan) export SMOKE_EXPECT_GPU='llvmpipe.*\(Vulkan[),]' ;;
	gl) export SMOKE_EXPECT_GPU='llvmpipe.*\(OpenGL' ;;
esac
# The name includes the architecture on some Debian/Mesa versions.
icds=(/usr/share/vulkan/icd.d/lvp_icd*.json)
[[ -f "${icds[0]}" ]] || { echo 'lavapipe ICD is missing' >&2; exit 1; }
export VK_DRIVER_FILES=${icds[0]}
case $compositor in
	weston) start_weston "$logs/weston.log" ;;
	sway) start_sway "$logs/sway.log" "$XDG_RUNTIME_DIR/sway.conf" ;;
	x11) start_xvfb "$logs/xvfb.log"; start_openbox "$logs/openbox.log" ;;
esac
case $compositor in
	weston) echo "Weston on $WAYLAND_DISPLAY ($gpu)" ;;
	sway) echo "sway on $WAYLAND_DISPLAY ($gpu)" ;;
	x11) echo "Xvfb + Openbox on $DISPLAY ($gpu)" ;;
esac
bun "$here/launch.ts" "$package" "$logs"
