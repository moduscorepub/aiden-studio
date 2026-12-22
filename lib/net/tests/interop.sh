#!/bin/sh
# Old ↔ new Aiden remoting interop (plan 01 P1, a permanent guard for D8.7):
# each Aiden serves `--user` in turn while the other logs in with
# `aiden remote doctor`, whose `auth` check runs a full login and prints the
# identity the host accepted (`accepted: <principal> via <method> from
# <addr> as <user>@<host>`: the acting hop `aiden whoami` shows in a pane).
# A case passes when that identity, without its `from`, equals the one the
# new client gets from the new server.
#
# Usage: lib/net/tests/interop.sh OLD_AIDEN NEW_AIDEN
#
# OLD_AIDEN is the last released Aiden built from its tag, for example:
#   old=$(ovnfs new --name aiden-release --rev v0.9.61)
#   (cd "$old" && cango build --release --bin aiden)
# NEW_AIDEN is this branch's: cango build -p aiden --release --bin aiden
#
# The cases run over UDP on loopback with the server's relay off
# (`--relay none`); an old Aiden also gets `--pkarr none` when it knows the
# flag (only releases before the Aiden relay do). A new server starts on
# a host key the old release made, as an upgraded host does: it keeps that
# Ed25519 key for old clients until the legacy cutoff and vouches with it for
# its post-quantum key. An old client pins the legacy key; a new client pins
# the new key, or, in `new-client-legacy-pin-new-serve-udp`, the legacy key
# its host had before the upgrade, which the vouching key must satisfy
# (doctor only checks; moving the pin is `serve/tests.rs`'s
# `a_device_pinned_to_a_hosts_legacy_key_moves_to_its_new_one`). There are
# no relay cases: Aiden releases before the Aiden relay speak iroh's relay,
# which current hosts and clients don't, so old and new reach each other
# directly only.
#
# Each case prints `PASS`/`FAIL` with doctor's report; the exit status is
# the number of failed cases.
set -u

old=$1
new=$2
work=$(mktemp -d)
trap 'kill $(jobs -p) 2>/dev/null; rm -rf "$work"' EXIT
ssh-keygen -q -t ed25519 -N '' -C interop -f "$work/id_ed25519"
failed=0
port=18476

case_run() {
	server=$1 client=$2 name=$3 pin=${4:-fingerprint}
	dir=$work/$name
	mkdir -p "$dir/server" "$dir/home/.ssh" "$dir/client"
	cp "$work/id_ed25519" "$work/id_ed25519.pub" "$dir/home/.ssh/"
	cp "$work/id_ed25519.pub" "$dir/authorized_keys"
	port=$((port + 1))
	if [ "$server" = "$new" ]; then
		"$old" remote host-key --state-dir "$dir/server" >/dev/null
	fi
	set -- --relay none
	if [ "$server" = "$old" ] && ! timeout 2 "$server" remote serve --pkarr none --relay none \
		--state-dir "$work/pkarr-probe" --listen 127.0.0.1:0 2>&1 | grep -q 'unknown argument --pkarr'; then
		set -- "$@" --pkarr none
	fi
	"$server" remote serve --user --state-dir "$dir/server" \
		--listen "127.0.0.1:$port" "$@" \
		--authorized-keys "$dir/authorized_keys" >"$dir/serve.log" 2>&1 &
	serving=$!
	sleep 2
	key=$("$server" remote host-key --state-dir "$dir/server")
	if [ "$client" = "$old" ]; then
		pin=legacy_fingerprint
	fi
	fingerprint=$(printf '%s' "$key" | sed -n "s/.*\"$pin\": *\"\([^\"]*\)\".*/\1/p")
	[ -n "$fingerprint" ] || fingerprint=$(printf '%s' "$key" | sed -n 's/.*"fingerprint": *"\([^"]*\)".*/\1/p')
	target=$(id -un)@127.0.0.1:$port
	host=${target#*@}
	env -u SSH_AUTH_SOCK HOME="$dir/home" AIDEN_CONFIG_DIR="$dir/client" \
		"$client" remote trust "$host" "$fingerprint" >/dev/null
	report=$(env -u SSH_AUTH_SOCK HOME="$dir/home" AIDEN_CONFIG_DIR="$dir/client" \
		"$client" remote doctor "$target" 2>&1)
	status=$?
	kill "$serving" 2>/dev/null
	wait "$serving" 2>/dev/null
	# Other checks (the relay, which is off; an old client's pkarr lookup)
	# may fail without bearing on the login, so doctor's exit status is not
	# used.
	accepted=$(printf '%s\n' "$report" | sed -n 's/.*auth.*accepted: //p' | sed 's/ from [^ ]* as / as /')
	if [ -n "$accepted" ] && { [ -z "${expected:-}" ] || [ "$accepted" = "$expected" ]; }; then
		echo "PASS $name: $accepted"
		expected=$accepted
	else
		echo "FAIL $name (doctor exit $status; identity '${accepted}' vs '${expected:-}')"
		printf '%s\n' "$report" | sed 's/^/    /'
		sed 's/^/    serve: /' "$dir/serve.log" | tail -20
		failed=$((failed + 1))
	fi
}

expected=
case_run "$new" "$new" new-client-new-serve-udp
case_run "$new" "$new" new-client-legacy-pin-new-serve-udp legacy_fingerprint
case_run "$new" "$old" old-client-new-serve-udp
case_run "$old" "$new" new-client-old-serve-udp
exit $failed
