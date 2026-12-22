#!/usr/bin/env bash
# Builds Aiden for the simulator, boots one, installs and launches the app,
# then screenshots it.
#
#   tools/ios/run-sim.sh [--device NAME] [--shot FILE] [--wait SECONDS] [-- APP ARGS...]
#
# NAME defaults to the booted simulator, else the first available iPhone.
# APP ARGS go to Aiden (e.g. `--control 7777` serves the control channel on
# 127.0.0.1:7777, which `aiden ctl --control 7777 …` on the Mac reaches).
# AIDEN_* variables in the environment are passed to the app
# (SIMCTL_CHILD_AIDEN_*), e.g. AIDEN_DEVICE_KEY=/path/to/id_ed25519.
set -euo pipefail
cd "$(dirname "$0")/../.."
source tools/ios/env.sh

device= shot=target/ios/sim/shot.png wait=5 args=()
while (($#)); do
	case $1 in
	--device) device=$2; shift 2 ;;
	--shot) shot=$2; shift 2 ;;
	--wait) wait=$2; shift 2 ;;
	--) shift; args=("$@"); break ;;
	*) echo "run-sim.sh: unknown argument $1" >&2; exit 2 ;;
	esac
done

tools/ios/build.sh sim >/dev/null

devices=$(xcrun simctl list devices available -j)
if [[ -n $device ]]; then
	udid=$(jq -r --arg n "$device" '[.devices[][] | select(.name == $n)][0].udid // empty' <<<"$devices")
else
	udid=$(jq -r '[.devices[][] | select(.state == "Booted")][0].udid // empty' <<<"$devices")
	[[ -n $udid ]] || udid=$(jq -r '[.devices[][] | select(.name | startswith("iPhone"))][0].udid // empty' <<<"$devices")
fi
[[ -n $udid ]] || { echo "run-sim.sh: no simulator (install one in Xcode)" >&2; exit 1; }

xcrun simctl boot "$udid" 2>/dev/null || true
xcrun simctl bootstatus "$udid" -b >/dev/null
xcrun simctl install "$udid" target/ios/sim/Aiden Studio.app
xcrun simctl terminate "$udid" ca.rbc.aidenstudio 2>/dev/null || true
while IFS='=' read -r name value; do
	export "SIMCTL_CHILD_$name=$value"
done < <(env | grep '^AIDEN_' || true)
xcrun simctl launch "$udid" ca.rbc.aidenstudio "${args[@]}"
sleep "$wait"
mkdir -p "$(dirname "$shot")"
xcrun simctl io "$udid" screenshot "$shot"
echo "screenshot: $shot"
echo "app data: $(xcrun simctl get_app_container "$udid" ca.rbc.aidenstudio data)"
