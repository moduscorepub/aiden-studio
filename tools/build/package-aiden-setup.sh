#!/usr/bin/env bash
# Builds Aiden's Windows installer from a portable package.
#
#   tools/build/package-aiden-setup.sh ZIP VERSION ARCH OUT_DIR
#
#   tools/build/package-aiden-setup.sh dist/Aiden-0.1.0-windows-arm64.zip 0.1.0 arm64 dist
#
# ARCH is x86_64 or arm64. Unpacks ZIP (package-aiden.sh's aiden/ folder:
# aiden.exe, aiden.com, conpty.dll, OpenConsole.exe, LICENSE,
# THIRD-PARTY-NOTICES.txt; it fails when one is missing),
# compiles tools/build/aiden-setup.iss around it and writes
# OUT_DIR/Aiden-VERSION-windows-ARCH-setup.exe, printing its path last. Runs on
# Linux with Docker: Inno Setup's compiler runs under Wine in the
# amake/innosetup image (pinned below; linux/amd64, emulated on other
# hosts), which compiles installers for either architecture.
set -euo pipefail

if (($# != 4)); then
	echo "usage: $0 ZIP VERSION ARCH OUT_DIR" >&2
	exit 2
fi
zip=$1
version=$2
arch=$3
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$4"
out=$(cd "$4" && pwd)
case $arch in
x86_64) inno=x64 ;;
arm64) inno=arm64 ;;
*)
	echo "$0: unknown arch $arch" >&2
	exit 2
	;;
esac

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
unzip -q "$zip" -d "$stage"
for file in aiden.exe aiden.com conpty.dll OpenConsole.exe LICENSE THIRD-PARTY-NOTICES.txt; do
	if [[ ! -f $stage/aiden/$file ]]; then
		echo "$0: $zip holds no aiden/$file" >&2
		exit 1
	fi
done

name=Aiden-$version-windows-$arch-setup
# The image's user (not the host's) reads the package from the stage
# (mktemp's is owner-only) and writes the installer; Wine sees / as Z:.
chmod 0755 "$stage"
mkdir -m 0777 "$stage/out"
docker run --rm --platform linux/amd64 -v "$root:/work/src:ro" -v "$stage:/work/stage" \
	amake/innosetup:innosetup6@sha256:81713b854eb12278021045dcb57701fe35312030b2dc1d37710184f294a23f81 \
	/Q "/DAppVersion=$version" "/DArch=$inno" \
	'/DSource=Z:\work\stage\aiden' '/DOutputDir=Z:\work\stage\out' "/DOutputName=$name" \
	'Z:\work\src\tools\build\aiden-setup.iss' >&2
mv "$stage/out/$name.exe" "$out/"
echo "$out/$name.exe"
