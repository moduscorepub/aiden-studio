#!/usr/bin/env bash
# Makes or renews, through the Xcode account, the development provisioning
# profiles a local device build of Aiden signs with (`just aiden-ios-signed`):
# `iOS Team Provisioning Profile: ca.rbc.aidenstudio` and one for each of its
# extensions (….AidenNotify, ….AidenActivity, ….AidenShare). The team's wildcard
# profile, which signs it otherwise, grants neither Push Notifications
# (`aps-environment`) nor the app group group.ca.rbc.aidenstudio, and build.sh
# embeds an extension only with a profile of its own: without these a local
# build gets no notifications and no Live Activity.
#
#   tools/ios/dev-profiles.sh
#
# xcodegen generates a throwaway project with an app target for each bundle
# identifier, entitled as tools/ios's entitlements entitle that bundle (less
# the identifiers a signature fills in), and xcodebuild builds it with
# -allowProvisioningUpdates. Xcode then registers the App IDs and connected
# devices the team lacks, enables a capability an App ID lacks (which
# invalidates that App ID's App Store profile), and remakes a profile that
# misses a device or capability. Run it again after adding a device.
# AIDEN_IOS_TEAM names the team (default VTLHGQC72S).
set -euo pipefail
cd "$(dirname "$0")/../.."
source tools/ios/env.sh

command -v xcodegen >/dev/null || {
	echo "dev-profiles.sh: xcodegen is missing (brew install xcodegen)" >&2
	exit 1
}
team=${AIDEN_IOS_TEAM:-VTLHGQC72S}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Target, bundle identifier and entitlements of each bundle of Aiden Studio.app.
bundles=(
	"Aiden ca.rbc.aidenstudio tools/ios/Aiden.entitlements"
	"AidenNotify ca.rbc.aidenstudio.AidenNotify tools/ios/extensions/notify/AidenNotify.entitlements"
	"AidenActivity ca.rbc.aidenstudio.AidenActivity tools/ios/extensions/activity/AidenActivity.entitlements"
	"AidenShare ca.rbc.aidenstudio.AidenShare tools/ios/extensions/share/AidenShare.entitlements"
)
echo 'int main(void) { return 0; }' >"$work/main.c"
cat >"$work/project.yml" <<EOF
name: AidenProfiles
options:
  deploymentTarget:
    iOS: "17.0"
settings:
  base:
    DEVELOPMENT_TEAM: $team
    CODE_SIGN_STYLE: Automatic
    GENERATE_INFOPLIST_FILE: "YES"
    INFOPLIST_KEY_UIRequiresFullScreen: "YES"
targets:
EOF
for bundle in "${bundles[@]}"; do
	read -r name identifier entitlements <<<"$bundle"
	cp "$entitlements" "$work/$name.entitlements"
	for key in application-identifier keychain-access-groups; do
		plutil -remove "$key" "$work/$name.entitlements" >/dev/null 2>&1 || true
	done
	cat >>"$work/project.yml" <<EOF
  $name:
    type: application
    platform: iOS
    sources: [main.c]
    settings:
      base:
        PRODUCT_BUNDLE_IDENTIFIER: $identifier
        CODE_SIGN_ENTITLEMENTS: $name.entitlements
EOF
done
xcodegen generate --quiet --spec "$work/project.yml" --project "$work"
xcodebuild -quiet -project "$work/AidenProfiles.xcodeproj" -alltargets -sdk iphoneos \
	-allowProvisioningUpdates -allowProvisioningDeviceRegistration \
	SYMROOT="$work/build" OBJROOT="$work/obj" CONFIGURATION_BUILD_DIR="$work/products" build

# Each profile as the build embedded it: name, expiry, push environment and
# app groups.
field() { plutil -extract "$1" raw -o - "$work/profile.plist" 2>/dev/null || echo none; }
for bundle in "${bundles[@]}"; do
	read -r name _ <<<"$bundle"
	security cms -D -i "$work/products/$name.app/embedded.mobileprovision" >"$work/profile.plist"
	printf '%s: expires %s, aps-environment %s, app group %s\n' "$(field Name)" \
		"$(field ExpirationDate)" "$(field Entitlements.aps-environment)" \
		"$(field Entitlements.com\\.apple\\.security\\.application-groups.0)"
done
