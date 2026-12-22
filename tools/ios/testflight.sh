#!/usr/bin/env bash
# Builds Aiden for iOS devices as App Store Connect takes it, packages the
# .ipa and, with --upload, uploads it, from where TestFlight hands it to
# testers once processed.
#
#   tools/ios/testflight.sh VERSION OUT_DIR [--objects TAR] [--upload | --unsigned]
#
# --objects packages what tools/ios/compile.sh compiled on Linux for the same
# VERSION: this Mac links it, and needs no Rust toolchain.
# --unsigned packages a branch build without distribution credentials.
# The resulting .ipa cannot be uploaded to TestFlight.
#
#   AIDEN_IOS_IDENTITY='Apple Distribution' AIDEN_IOS_PROFILE=Aiden.mobileprovision \
#     AIDEN_IOS_PROFILE_NOTIFY=AidenNotify.mobileprovision \
#     AIDEN_IOS_PROFILE_ACTIVITY=AidenActivity.mobileprovision \
#     AIDEN_IOS_PROFILE_SHARE=AidenShare.mobileprovision \
#     AIDEN_IOS_BUILD_NUMBER=412 tools/ios/testflight.sh 0.9.0 dist --upload
#
# tools/ios/build.sh builds the `ci` profile as package-aiden.sh ships it, but
# without Luau's native code generator (iOS lets no app map executable
# memory), and signs it with AIDEN_IOS_IDENTITY, an Apple Distribution
# identity, and AIDEN_IOS_PROFILE, an App Store Connect provisioning profile
# for ca.rbc.aidenstudio. AIDEN_IOS_PROFILE_NOTIFY, one for
# ca.rbc.aidenstudio.AidenNotify, embeds and signs the Notification Service
# Extension; without it the build has none and pushed notifications show
# only the gateway's fallback text. AIDEN_IOS_PROFILE_ACTIVITY, one for
# ca.rbc.aidenstudio.AidenActivity, does the same for the Live Activity's
# extension, without which the activity does not show, and
# AIDEN_IOS_PROFILE_SHARE, one for ca.rbc.aidenstudio.AidenShare, for the Share
# Extension, without which Aiden is not in the share sheet. Every profile must
# carry the app group group.ca.rbc.aidenstudio, the app's also Push
# Notifications (its
# `aps-environment` is then `production`). The app's version is VERSION's
# MAJOR.MINOR.PATCH; App Store Connect takes each build number once per
# version, so $AIDEN_IOS_BUILD_NUMBER (CI: the workflow's run number) must be
# new for it.
#
# It writes into OUT_DIR, printing each file's path on a line of its own:
# Aiden-VERSION-ios.ipa, Aiden Studio.app with the Symbols App Store Connect
# symbolicates TestFlight crash reports with, and
# Aiden-VERSION-ios-symbols.zip, aiden.dSYM, which `atos` and LLDB read.
#
# --upload sends the .ipa with Xcode's altool and an App Store Connect API key
# of the Developer role or above, the one package-aiden.sh notarizes with:
# $APPLE_API_KEY_PATH (its .p8), $APPLE_API_KEY_ID and $APPLE_API_ISSUER_ID.
set -euo pipefail

upload=
unsigned=
objects=
args=()
while (($#)); do
	case $1 in
	--upload) upload=1 ;;
	--unsigned) unsigned=1 ;;
	--objects)
		objects=${2:-}
		if [[ ! -f $objects ]]; then
			echo "$0: --objects needs the archive tools/ios/compile.sh wrote" >&2
			exit 2
		fi
		objects=$(cd "$(dirname "$objects")" && pwd)/${objects##*/}
		shift
		;;
	*) args+=("$1") ;;
	esac
	shift
done
if ((${#args[@]} != 2)) || [[ -n $upload && -n $unsigned ]]; then
	echo "usage: $0 VERSION OUT_DIR [--objects TAR] [--upload | --unsigned]" >&2
	exit 2
fi
version=${args[0]}
mkdir -p "${args[1]}"
out=$(cd "${args[1]}" && pwd)
cd "$(dirname "$0")/../.."
source tools/ios/env.sh

if [[ -n $unsigned ]]; then
	unset AIDEN_IOS_IDENTITY AIDEN_IOS_PROFILE AIDEN_IOS_PROFILE_{NOTIFY,ACTIVITY,SHARE}
else
	: "${AIDEN_IOS_IDENTITY:?is unset: name an Apple Distribution identity}"
	: "${AIDEN_IOS_PROFILE:?is unset: name an App Store Connect provisioning profile}"
fi
if [[ -n $upload ]]; then
	: "${APPLE_API_KEY_PATH:?is unset: name the App Store Connect API key (.p8)}"
	: "${APPLE_API_KEY_ID:?is unset}" "${APPLE_API_ISSUER_ID:?is unset}"
fi

export AIDEN_VERSION=$version
export AIDEN_BUILD_COMMIT=${AIDEN_BUILD_COMMIT:-${GITHUB_SHA:-}}
# As package-aiden.sh: no incremental state, and rustc writes the line tables
# to aiden.dSYM before build.sh strips the executable.
export CARGO_INCREMENTAL=0 CARGO_PROFILE_CI_SPLIT_DEBUGINFO=packed
bash tools/ios/test-extensions.sh >&2
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
if [[ -n $objects ]]; then
	mkdir "$stage/objects"
	tar -C "$stage/objects" -xf "$objects"
	tools/ios/build.sh device --profile ci --objects "$stage/objects" >&2
	rm -rf "$stage/objects"
else
	tools/ios/build.sh device --profile ci -- --no-default-features --features devtools --locked >&2
fi

app=target/ios/device/Aiden Studio.app
dsym=target/aarch64-apple-ios/ci/aiden.dSYM
name=Aiden-$version-ios
mkdir "$stage/Payload" "$stage/Symbols"
ditto "$app" "$stage/Payload/Aiden Studio.app"
xcrun symbols -noTextInSOD -noDaemon -arch all -symbolsPackageDir "$stage/Symbols" "$dsym" >&2
ipa=$out/$name.ipa
symbols=$out/$name-symbols.zip
rm -f "$ipa" "$symbols"
(cd "$stage" && zip -qry -X "$ipa" Payload Symbols)
# Cargo links aiden.dSYM to rustc's; zip stores what the link points at.
(cd "$(dirname "$dsym")" && zip -qr -X "$symbols" aiden.dSYM)

if [[ -n $upload ]]; then
	# altool finds the key by its ID in a directory of AuthKey_<ID>.p8 files.
	mkdir "$stage/keys"
	cp "$APPLE_API_KEY_PATH" "$stage/keys/AuthKey_$APPLE_API_KEY_ID.p8"
	API_PRIVATE_KEYS_DIR=$stage/keys xcrun altool --upload-package "$ipa" \
		--api-key "$APPLE_API_KEY_ID" --api-issuer "$APPLE_API_ISSUER_ID" >&2
fi
echo "$ipa"
echo "$symbols"
