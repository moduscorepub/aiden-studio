# Sourced by the preview's scripts, from the repository root: the simulator
# they drive and what they tell the preview app on it.
#
# The simulator is $AIDEN_PREVIEW_UDID, else the one named "Aiden Activity",
# created (an iPhone 18 Pro on the newest runtime) when there is none.
source tools/ios/env.sh

bundle=ca.rbc.aidenstudio.preview
preview=tools/ios/extensions/preview
bin=target/ios/preview/bin
# The grant and key every preview state is sealed for: the known-answer
# vector's (sealed-v1.json).
grant=EBESExQVFhcYGRobHB0eHw
key=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
seq=$(($(date +%s) * 1000))

# Sets $udid and boots the device; $booted_here says whether it was down.
device() {
	udid=${AIDEN_PREVIEW_UDID:-}
	if [[ -z $udid ]]; then
		udid=$(xcrun simctl list devices available -j |
			jq -r '[.devices[][] | select(.name == "Aiden Activity")][0].udid // empty')
	fi
	if [[ -z $udid ]]; then
		udid=$(xcrun simctl create "Aiden Activity" "iPhone 18 Pro")
	fi
	booted_here=0
	if xcrun simctl boot "$udid" 2>/dev/null; then
		booted_here=1
	fi
	xcrun simctl bootstatus "$udid" -b >/dev/null
}

# Installs a fresh copy of the preview app and stores the preview key where
# the bridge and the extension look for it. The installer takes the bundle
# from a local disk only, and a checkout may be on a network volume.
install() {
	local staging
	staging=$(mktemp -d)
	cp -R target/ios/preview/AidenPreview.app "$staging/"
	xcrun simctl uninstall "$udid" $bundle 2>/dev/null || true
	xcrun simctl install "$udid" "$staging/AidenPreview.app"
	rm -rf "$staging"
	launch
	store_keys
}

# store_keys [LABEL]: hands the launched app the preview key as the keychain
# item's value (shared/KeyStore.swift), the host labelled LABEL (default
# devbox): the name the phone knows the host by, which is the one the
# activity shows. The app stores it, and again before each state it shows.
store_keys() {
	keys_json "${1:-devbox}"
	tell keys
}

# keys_json LABEL: writes the keychain item's value where the app reads it.
keys_json() {
	jq -n --arg grant $grant --arg key "$(xxd -r -p <<<$key | base64 | tr '+/' '-_' | tr -d '=')" --arg host "$1" \
		'{v: 1, keys: [{grant: $grant, key: $key, host: $host}]}' >"$data/Documents/keys.json"
}

# Brings the app to the foreground, unlocking the device; sets $data.
launch() {
	xcrun simctl launch "$udid" $bundle >/dev/null
	data=$(xcrun simctl get_app_container "$udid" $bundle data)
	local waited=0
	until [[ -f $data/Documents/preview.log ]]; do
		sleep 0.2
		((waited += 1))
		((waited < 50)) || { echo "preview: the app did not start" >&2; return 1; }
	done
	sleep 1
}

# tell NAME: sends the app a command and prints the line it logs in answer.
# Only for an app in the foreground: in the background its process is
# throttled and, on a busy Mac, hears a command tens of seconds late.
tell() {
	local log=$data/Documents/preview.log before line
	before=$(wc -l <"$log")
	xcrun simctl spawn "$udid" notifyutil -p "$bundle.cmd.$1"
	for _ in {1..100}; do
		line=$(tail -n +$((before + 1)) "$log" | grep -m1 "^$1" || true)
		if [[ -n $line ]]; then
			echo "$line"
			return
		fi
		sleep 0.1
	done
	echo "preview: the app did not answer $1" >&2
	return 1
}

# show STATE: shows states/STATE.json in the activity. A state file is a
# content state whose times are relative and whose text is in the clear:
# `state`, `working`, `waiting`, `age_s` (how long ago the state began),
# `stale_s`, `host_label` (the key store's label for the host, default
# devbox) and `text` {host, label, message, ask {id, scopes, expires_in_s}},
# whose `host` is what the host calls itself and is not what the activity
# shows. As a host does, the text and the state are sealed together
# and the state is repeated in the clear beside the seal; `clear` {state,
# working, waiting} makes the clear members say something else, as a gateway
# could, and `forget_key` has the app drop the grant's key once the state is
# on its way, so the extension draws it without one.
show() {
	local result
	((seq += 1))
	result=$(offer "$1")
	[[ $result == "show -> 0" ]] || { echo "preview: $1: $result" >&2; return 1; }
}

# offer STATE [FILTER]: hands the bridge states/STATE.json, sealed with the
# `seq` of the moment, and prints its answer (`show -> CODE`). FILTER, a jq
# program, changes what the app is handed after the host sealed it, as
# something between them could.
offer() {
	local file=$preview/states/$1.json now sealed
	now=$(date +%s)
	keys_json "$(jq -r '.host_label // "devbox"' "$file")"
	sealed=$(jq -c --argjson now "$now" --argjson seq "$seq" '
		{v: (.v // (if (.text.title != null or .text.agents != null or .text.done != null or
			.text.ask.kind != null or .text.ask.text != null or .text.ask.short != null or
			.text.ask.detail != null or .text.ask.options != null) then 2 else 1 end))} +
		(.text | {host, label, message}) +
		(if .text.title != null then {title: .text.title} else {} end) +
		(if .text.agents != null then {agents: [.text.agents[] |
			(. + {since: (if .since != null then .since else ($now - (.age_s // 0)) end)} | del(.age_s))]} else {} end) +
		(if .text.ask != null then {ask: (.text.ask |
			(if .expires_in_s != null then (. + {expires: ($now + .expires_in_s)} | del(.expires_in_s)) else . end))} else {} end) +
		(if .text.done != null then {done: .text.done} else {} end) +
		{state, working, waiting, since: ($now - (.age_s // 0)), at: $now, seq: $seq}' "$file" |
		"$bin/seal" $key $grant $grant.activity activity)
	jq -c --arg grant $grant --arg sealed "$sealed" --argjson now "$now" --argjson seq "$seq" \
		'{grant: $grant, stale_s: (.stale_s // 0), forget_key: (.forget_key // false),
			state: ({state, working, waiting} + (.clear // {}) +
				{since: ($now - (.age_s // 0)), seq: $seq, sealed: $sealed, at: $now})} | '"${2:-.}" \
		"$file" >"$data/Documents/command.json"
	tell show
}

# shot NAME: the screen into shots/NAME.png. --mask=black keeps the Dynamic
# Island in the picture; the image goes through a local file because simctl
# itself cannot write into a checkout on a network volume.
shot() {
	local notes staging
	staging=$(mktemp -d)
	notes=$(xcrun simctl io "$udid" screenshot --mask=black "$staging/shot.png" 2>&1) || {
		echo "$notes" >&2
		return 1
	}
	mkdir -p $preview/shots
	cp "$staging/shot.png" "$preview/shots/$1.png"
	rm -rf "$staging"
	echo "$preview/shots/$1.png"
}

# hid ARGS: a button or a touch on the device (simhid.m).
hid() {
	"$bin/simhid" "$udid" "$@"
}

# Locks the device and wakes it to the Lock Screen.
lock() {
	hid button lock
	sleep 1.5
	hid button lock
	sleep 2
}

# Ends the activity and shuts the device down if device() booted it.
finish() {
	launch
	jq -n --arg grant $grant '{grant: $grant, dismiss_s: 0}' >"$data/Documents/command.json"
	tell end >/dev/null
	sleep 1
	xcrun simctl ui "$udid" appearance light
	if ((booted_here)); then
		xcrun simctl shutdown "$udid"
	fi
}
