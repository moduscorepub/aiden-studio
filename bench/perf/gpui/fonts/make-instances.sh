#!/bin/sh
# Regenerates the static Geist instances GPUI needs (see ../README.md, "Fonts") from the
# variable font the other apps use. Requires fontTools (`uvx fonttools`, 4.67.0 used).
set -eu
cd "$(dirname "$0")"
src=../../../../lib/theme-rbc/fonts/GeistVariable.ttf
fonttools varLib.instancer "$src" wght=600 --static --update-name-table -o Geist-SemiBold.ttf
fonttools varLib.instancer "$src" wght=700 --static --update-name-table -o Geist-Bold.ttf
