#!/usr/bin/env bash
# The Go relay (the platform repo's apps/relay, GET /node) against
# aiden-net's client: the gate that both implementations of the relay
# protocol agree on the wire, beyond the vectors (node-frames.txt, one copy in
# each repo) both test suites read.
#
# Usage: lib/net/tests/relay-interop.sh [NETFIELD]
#
# NETFIELD is aiden-net's field tool, built with
#   cango build --release -p aiden-net --features testing --example netfield
# (default: target/release/examples/netfield). Go builds the relay here from
# RELAY_SRC (default: apps/relay of a platform checkout beside this one).
#
# On loopback, over a plain WebSocket (`http://` relay URL), it runs:
# 1. the relay, and a server node (`netfield serve`) linked to it;
# 2. `netfield connect --to relay` from fresh client nodes: they link, reach
#    the server only through the relay (`--expect-path relayed`), echo,
#    stream, and get `NoPeer` for an id nobody linked;
# 3. a relay restart (SIGTERM, then the same port again): the server's link
#    comes back on its own, and a second `connect` passes as the first did;
# 4. teardown, then a leak check of everything it started.
#
# Every process is bounded (`timeout -s KILL`) and leads a process group of
# its own (`set -m`), killed whole on exit. Each step prints PASS/FAIL; the
# exit status is the number of failed steps (and 1 when it cannot start).
# Ports: RELAY_INTEROP_PORT (TCP, the relay; default 18460) and the next one
# (UDP, the server).
set -uo pipefail
set -m

export PATH="/opt/homebrew/bin:$PATH"
root=$(cd "$(dirname "$0")/../../.." && pwd)
netfield=${1:-$root/target/release/examples/netfield}
relay_src=${RELAY_SRC:-$root/../platform/apps/relay}
relay_port=${RELAY_INTEROP_PORT:-18460}
server_port=$((relay_port + 1))
relay_url=http://127.0.0.1:$relay_port
work=$(mktemp -d)
failed=0
groups=()

# stop_all: kills every process group this script started, then removes its
# files.
stop_all() {
	local group
	for group in "${groups[@]}"; do
		kill -KILL -- "-$group" 2>/dev/null
	done
	rm -rf "$work"
}
trap stop_all EXIT

say() { printf '%s %s\n' "$(date +%H:%M:%S)" "$*"; }
pass() { say "PASS $*"; }
fail() {
	say "FAIL $*"
	failed=$((failed + 1))
}

# start SECS LOG CMD...: CMD in the background, bounded by SECS, leading a
# process group of its own, output in LOG; its pid (the group) in $started.
start() {
	local secs=$1 log=$2
	shift 2
	timeout -s KILL "$secs" "$@" >"$log" 2>&1 &
	started=$!
	groups+=("$started")
}

# wait_for SECS FILE REGEX: whether REGEX shows up in FILE within SECS.
wait_for() {
	local secs=$1 file=$2 regex=$3 i
	for ((i = 0; i < secs * 10; i++)); do
		grep -Eq -- "$regex" "$file" 2>/dev/null && return 0
		sleep 0.1
	done
	return 1
}

# relay_up LOG: starts the relay on the relay port, logging to LOG, and
# waits for its health check.
relay_up() {
	start 300 "$1" env RELAY_BIND="127.0.0.1:$relay_port" SHARE_DIR="$work/share" RELAY_CH_DSN= \
		"$work/relay"
	relay=$started
	local i
	for ((i = 0; i < 100; i++)); do
		curl -sf "http://127.0.0.1:$relay_port/healthz" >/dev/null && return 0
		sleep 0.1
	done
	return 1
}

# relayed_connect NAME: fresh clients through the relay to the server.
relayed_connect() {
	timeout -s KILL 120 "$netfield" connect --to relay --id "$server_id" --relay "$relay_url" \
		--samples 5 --bytes 8388608 --expect-path relayed --name "$1" >"$work/$1.log" 2>&1
	local status=$?
	grep -E '^(MEASURE|CHECK|INFO)' "$work/$1.log"
	if [[ $status == 0 ]] && grep -q "^CHECK $1.no_peer ok" "$work/$1.log"; then
		pass "$1: linked, relayed, echoed, streamed, NoPeer for an unknown id"
	else
		fail "$1 (exit $status)"
		sed 's/^/    /' "$work/$1.log" | tail -20
	fi
}

[[ -x $netfield ]] || {
	say "no $netfield: cango build --release -p aiden-net --features testing --example netfield"
	exit 1
}
command -v go >/dev/null || {
	say "no go: the relay is built here"
	exit 1
}
(cd "$relay_src" && timeout -s KILL 300 go build -o "$work/relay" .) || {
	say "the relay does not build ($relay_src; set RELAY_SRC)"
	exit 1
}
say "relay built; serving on $relay_url"

# 1. The relay, and the server node linked to it.
if relay_up "$work/relay-1.log"; then
	pass "relay up"
else
	fail "relay up"
	cat "$work/relay-1.log"
	exit "$failed"
fi
server_id=$(timeout -s KILL 30 "$netfield" id --key-dir "$work/keys/server" | awk '/^node /{print $2}')
start 300 "$work/serve.log" "$netfield" serve --key-dir "$work/keys/server" \
	--listen "127.0.0.1:$server_port" --relay "$relay_url" --name relay-interop-serve
server=$started
if wait_for 20 "$work/serve.log" '^ways ' && grep -q '^INFO relay.up=true' "$work/serve.log" \
	&& grep -q "\"node registered\".*\"node\":\"$server_id\"" "$work/relay-1.log"; then
	pass "the server ($server_id) linked and registered"
else
	fail "the server linked"
	cat "$work/serve.log" "$work/relay-1.log"
fi

# 2. Clients through the relay.
relayed_connect relay-interop

# 3. A relay restart: asked back, the server links again.
kill -TERM "$relay" 2>/dev/null
wait "$relay" 2>/dev/null
if grep -q '"node relay stopped"' "$work/relay-1.log"; then
	pass "the relay stopped gracefully, asking its links back"
else
	fail "a graceful relay stop"
	tail -5 "$work/relay-1.log"
fi
if relay_up "$work/relay-2.log" \
	&& wait_for 20 "$work/relay-2.log" "\"node registered\".*\"node\":\"$server_id\""; then
	pass "after the restart the server linked again"
else
	fail "the server's link came back"
	cat "$work/relay-2.log"
fi
relayed_connect relay-interop-again

# 4. Teardown and the leak check.
kill -INT "$server" 2>/dev/null
kill -TERM "$relay" 2>/dev/null
wait "$server" "$relay" 2>/dev/null
for group in "${groups[@]}"; do
	kill -KILL -- "-$group" 2>/dev/null
done
sleep 0.5
left=$(pgrep -lf "$work/relay|[-]-name relay-interop" || true)
if [[ -z $left ]]; then
	pass "leak check: nothing left"
else
	fail "leak check: left over"
	printf '%s\n' "$left"
fi
say "relay interop: $failed failed"
exit "$failed"
