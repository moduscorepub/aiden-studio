# Sourced by the Linux artifact smoke and the Linux verifier.
weston_pid=
sway_pid=
xvfb_pid=
wm_pid=

wait_display() {
	local attempt
	for ((attempt=0; attempt<100; attempt++)); do
		if "$@"; then return; fi
		sleep 0.1
	done
	"$@"
}

start_weston() {
	local log=$1
	shift
	unset DISPLAY WAYLAND_SOCKET
	export WAYLAND_DISPLAY=wayland-aiden
	weston --backend=headless --renderer=pixman --width=1920 --height=1200 \
		--socket="$WAYLAND_DISPLAY" --shell=desktop --idle-time=0 --log="$log" "$@" &
	weston_pid=$!
	wait_display test -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" || { cat "$log" >&2; return 1; }
}

start_sway() {
	local log=$1 config=$2
	unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET
	printf 'output * resolution 1920x1200\n' >"$config"
	WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=1 WLR_RENDERER=pixman sway -c "$config" >"$log" 2>&1 &
	sway_pid=$!
	wait_display sway_socket || { cat "$log" >&2; return 1; }
}

sway_socket() {
	local socket
	for socket in "$XDG_RUNTIME_DIR"/wayland-*; do
		if [[ -S "$socket" ]]; then
			export WAYLAND_DISPLAY=${socket##*/}
			return
		fi
	done
	return 1
}

start_xvfb() {
	local log=$1
	export DISPLAY=:99
	unset WAYLAND_DISPLAY WAYLAND_SOCKET
	Xvfb "$DISPLAY" -screen 0 1920x1200x24 -dpi 96 +extension GLX +extension RANDR -nolisten tcp \
		>"$log" 2>&1 &
	xvfb_pid=$!
	wait_display xvfb_ready || { cat "$log" >&2; return 1; }
}

xvfb_ready() { xdpyinfo >/dev/null 2>&1; }
wm_running() { xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null | grep -q 'window id'; }

start_openbox() {
	local log=$1
	openbox --sm-disable >"$log" 2>&1 &
	wm_pid=$!
	wait_display wm_running || { cat "$log" >&2; return 1; }
}

stop_displays() {
	local pid
	for pid in "$weston_pid" "$sway_pid" "$wm_pid" "$xvfb_pid"; do
		if [[ -n "$pid" ]]; then
			kill "$pid" 2>/dev/null || true
			wait "$pid" 2>/dev/null || true
		fi
	done
}
