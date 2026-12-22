#!/usr/bin/env bash
# Shoots the Live Activity in every presentation a headless simulator
# reaches, for each of the given states (default: all of states/, then
# `shared`), into tools/ios/extensions/preview/shots/:
#
#   STATE-island-compact.png    the Dynamic Island on the Home Screen
#   STATE-island-expanded.png   the island as an update's alert expands it
#   STATE-lock-light.png        the Lock Screen, light appearance
#   STATE-lock-dark.png         the Lock Screen, dark appearance
#   shared-island.png           the island shared with another app's activity
#
#   tools/ios/extensions/preview/run.sh [STATE...]
#
# Build first (preview/build.sh). The app is installed afresh and its
# activity ended afterwards. A state with `stale_s` is shot once that time
# has passed (the system marks an activity stale no sooner than two minutes
# after its update), and its expanded island is opened with a long press,
# since an alert would bring fresh content. AIDEN_PREVIEW_SIZE names a Dynamic
# Type size for the run (`xcrun simctl ui` lists them; the shots' names gain
# it).
set -euo pipefail
cd "$(dirname "$0")/../../../.."
source tools/ios/extensions/preview/lib.sh

states=("$@")
if ((${#states[@]} == 0)); then
	states=(working waiting-ask waiting finished failed long many stale unreadable clear-differs shared)
fi
for state in "${states[@]}"; do
	[[ $state == shared || -f $preview/states/$state.json ]] || { echo "run.sh: no state $state" >&2; exit 2; }
done
size=${AIDEN_PREVIEW_SIZE:-}
suffix=${size:+-$size}

# Two apps with an activity each share the island: on iOS 27 as two compact
# presentations of limited width (`isDynamicIslandLimitedInWidth`), before it
# as minimal ones. The other app is a copy of the preview under a second
# bundle id, with its own app group to keep its key in: the id is as long as
# the first, so it can replace it where the copy's executables carry their
# entitlements.
shared() {
	local first=$bundle second=${bundle%.*}.another staging
	staging=$(mktemp -d)
	cp -R target/ios/preview/AidenPreview.app "$staging/"
	/usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $second" "$staging/AidenPreview.app/Info.plist"
	/usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $second.AidenActivity" \
		"$staging/AidenPreview.app/PlugIns/AidenActivity.appex/Info.plist"
	LC_ALL=C sed -i '' "s/${first//./\\.}/$second/g" "$staging/AidenPreview.app/AidenPreview" \
		"$staging/AidenPreview.app/PlugIns/AidenActivity.appex/AidenActivity"
	codesign --force --sign - --timestamp=none "$staging/AidenPreview.app/PlugIns/AidenActivity.appex" 2>/dev/null
	codesign --force --sign - --timestamp=none "$staging/AidenPreview.app" 2>/dev/null
	xcrun simctl install "$udid" "$staging/AidenPreview.app"
	rm -rf "$staging"
	launch
	show waiting
	tell home >/dev/null
	sleep 2
	bundle=$second
	launch
	store_keys >/dev/null
	show working
	tell home >/dev/null
	sleep 3
	shot "shared-island$suffix"
	xcrun simctl uninstall "$udid" "$bundle"
	bundle=$first
}

device
xcrun simctl ui "$udid" appearance light
xcrun simctl ui "$udid" content_size "${size:-large}"
install

for state in "${states[@]}"; do
	if [[ $state == shared ]]; then
		shared
		continue
	fi
	stale=$(jq '.stale_s // 0' "$preview/states/$state.json")
	launch
	show "$state"
	if ((stale)); then
		tell home >/dev/null
		sleep $((stale + 5))
		shot "$state-island-compact$suffix"
		hid tap 0.5 0.045 0.8
		sleep 1
		shot "$state-island-expanded$suffix"
		hid tap 0.5 0.6
		sleep 1
	else
		tell leave >/dev/null
		sleep 2.2
		shot "$state-island-expanded$suffix"
		sleep 6
		shot "$state-island-compact$suffix"
	fi
	lock
	shot "$state-lock-light$suffix"
	xcrun simctl ui "$udid" appearance dark
	sleep 1.5
	shot "$state-lock-dark$suffix"
	xcrun simctl ui "$udid" appearance light
done

xcrun simctl ui "$udid" content_size large
finish
