#!/usr/bin/env bash
# Checks that the bridge shows only what the host sealed, in the host's
# order, whatever the members beside the seal say:
#
#   a state whose sealed text was changed on the way      refused (4)
#   a state for a grant the app has no key for            refused (4)
#   a state whose sealed `seq` is below the one shown,    dropped: the Lock
#     its clear `seq` raised above it                       Screen stays as it was
#   the next state of the host                            shown: it changes
#
#   tools/ios/extensions/preview/refuse.sh
#
# Build first (preview/build.sh). The Lock Screen is compared by its lower
# part, where the activity is, in shots/refuse-*.png.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
source tools/ios/extensions/preview/lib.sh

# expect CODE WHAT ANSWER: requires the bridge's ANSWER to be CODE.
expect() {
	[[ $3 == "show -> $1" ]] || { echo "refuse.sh: $2: expected $1, got: $3" >&2; exit 1; }
	echo "ok    $2: $1"
}

# lower NAME: leaves the app, locks the device and shoots the part of the
# Lock Screen the activity is in to shots/refuse-NAME.png.
lower() {
	tell home >/dev/null
	sleep 3
	lock
	shot "refuse-$1" >/dev/null
	sips -c 1100 1206 --cropOffset 1300 0 "$preview/shots/refuse-$1.png" >/dev/null
}

device
xcrun simctl ui "$udid" appearance light
xcrun simctl ui "$udid" content_size large
install >/dev/null

((seq += 1))
expect 4 "a text changed on the way is refused" \
	"$(offer waiting-ask '.state.sealed |= (if endswith("A") then .[:-1] + "B" else .[:-1] + "A" end)')"
expect 4 "a grant without a key is refused" "$(offer waiting-ask '.grant += "x"')"
show finished
lower shown

launch
((seq -= 1))
expect 0 "an older state is taken" "$(offer failed '.state.seq += 1000000')"
lower older
cmp -s "$preview/shots/refuse-shown.png" "$preview/shots/refuse-older.png" || {
	echo "refuse.sh: a state with an older sealed seq replaced the one shown (shots/refuse-older.png)" >&2
	exit 1
}
echo "ok    and dropped: the Lock Screen did not change"

launch
((seq += 1))
show failed
lower newer
if cmp -s "$preview/shots/refuse-shown.png" "$preview/shots/refuse-newer.png"; then
	echo "refuse.sh: the host's next state did not show (shots/refuse-newer.png)" >&2
	exit 1
fi
echo "ok    the host's next state is shown"
finish
