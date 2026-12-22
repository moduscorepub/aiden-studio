#!/usr/bin/env bash
# Checks the activity's buttons end to end: shows the approval of
# states/waiting-ask.json, locks the device, taps Allow and then Deny on the
# Lock Screen, and requires each answer to reach the app's answer handler
# (the line the preview app logs for it) with the grant, the ask id and
# `allow-once` or `deny`.
#
#   tools/ios/extensions/preview/answer.sh
#
# Build first (preview/build.sh). The taps are where a freshly installed
# app's activity puts the buttons on an iPhone 18 Pro, above the system's
# "Allow Live Activities from Aiden?" row; shots/answer-lock.png is what was
# tapped.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
source tools/ios/extensions/preview/lib.sh

# press X Y ANSWER: taps the button at X, Y and waits for the handler's line
# for ANSWER in the app's log. A freshly installed app's intents take the
# system a while to index, and a tap before that does nothing, so the tap is
# repeated.
press() {
	local before line
	before=$(wc -l <"$data/Documents/preview.log")
	for _ in {1..6}; do
		hid tap "$1" "$2"
		for _ in {1..80}; do
			line=$(tail -n +$((before + 1)) "$data/Documents/preview.log" |
				grep -m1 "^answer grant=$grant ask=preview-ask answer=$3 " || true)
			if [[ -n $line ]]; then
				echo "$line"
				return
			fi
			sleep 0.1
		done
	done
	echo "answer.sh: no $3 reached the app (see $preview/shots/answer-lock.png for where the buttons are)" >&2
	return 1
}

device
xcrun simctl ui "$udid" appearance light
xcrun simctl ui "$udid" content_size large
install
show waiting-ask
tell home >/dev/null
sleep 3
lock
shot answer-lock

press 0.718 0.691 allow-once
press 0.28 0.691 deny
finish
