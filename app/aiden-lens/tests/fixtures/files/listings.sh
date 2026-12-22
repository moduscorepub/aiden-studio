#!/usr/bin/env bash
# Captures listings.txt: what BSD ls, GNU ls (gls), eza and lsd print for one
# directory, each case run under a terminal so colors, icons and quoting are
# what users see. Every case starts with `$ TAGS COMMAND`: TAGS name the
# entries the listing holds and the checks that don't apply to it (see
# `listing_corpus` in files.rs). Needs macOS (BSD ls, xattr, ACLs) with eza,
# coreutils and lsd installed (LSD=/path/to/lsd picks another lsd).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
lsd=${LSD:-lsd}
dir=$(mktemp -d /tmp/listings.XXXXXX)
trap 'chmod -N "$dir/new.txt" 2>/dev/null; rm -rf "$dir"' EXIT

cd "$dir"
git init -q
mkdir -p docs src sub/deep
echo hi >README.md
echo x >'my notes.txt'
printf '#!/bin/sh\n' >run.sh
chmod +x run.sh
ln -s README.md readme-link
dd if=/dev/zero of=big.bin bs=1k count=300 2>/dev/null
echo '*.log' >.gitignore
echo a >app.log
echo 'fn main(){}' >src/main.rs
git add README.md src .gitignore
git -c user.email=lens@example.com -c user.name=lens commit -qm init
echo changed >>README.md
echo new >new.txt
echo s >staged.txt
git add staged.txt
xattr -w com.example.note hi README.md
chmod +a "everyone deny delete" new.txt
touch -h -t 202610290018 * .gitignore src/main.rs sub/deep
touch -t 202401151230 docs

cases=(
	# BSD ls
	'base ls'
	'base ls -1'
	'base ls -G'
	'base ls -x'
	'base ls -F'
	'base ls -m'
	'base ls -i'
	'base ls -s'
	'base ls -is'
	'base ls -l'
	'base ls -lh'
	'dots ls -la'
	'all ls -lA'
	'base ls -lG'
	'base ls -lT'
	'base ls -lF'
	'base ls -lO'
	'base ls -lisn'
	'base ls -le@O'
	'base ls -lgo'
	'base ls -l -,'
	'base,nodate ls -l -D %s'
	'base,nodate ls -lc'
	'pair ls -ld docs src'
	'rec ls -R'
	'rec ls -lR'
	# GNU ls
	'base gls'
	'base gls --color=always'
	'base gls -x'
	'base gls -1'
	'base gls -m'
	'base gls -i'
	'base gls -s'
	'base gls -sh'
	'base gls -isZ'
	'base gls -l --color=always'
	'base gls -lh'
	'dots gls -la'
	'all gls -lA --group-directories-first'
	'base gls -lisZ --author'
	'base gls -lD'
	'base gls -lgo'
	'base gls -lG'
	'base gls -ln'
	'base gls -lk'
	'base gls -l --si'
	"base gls -l --block-size=\\'1"
	'base gls -lF'
	'base gls -lQ'
	'base gls -lb'
	'base gls -lN'
	'base gls -l --quoting-style=c'
	'base gls -l --quoting-style=locale'
	'base gls -l --hyperlink=always'
	'base gls -l --full-time'
	'base gls -l --time-style=long-iso'
	'base gls -l --time-style=iso'
	'base gls -l --time-style=locale'
	"base gls -l '--time-style=+%Y-%m-%d %H:%M'"
	'base,nodate gls -l --time-style=+%s'
	'base,nodate gls -lc'
	'rec gls -lR'
	# eza
	'base eza'
	'base eza -1'
	'base eza -x'
	'base eza -F'
	'base eza --icons=always'
	'base eza -l'
	'base eza -l --icons=always'
	'all eza -la'
	'dots eza -laa'
	'all,git eza -lah --icons=auto --git'
	'base,git eza -l --git'
	'base,git eza -lh --git --icons=always'
	'base,git eza -l -i -o -H -S -g -O -Z --git'
	'base,git,nodate eza -lh --no-time --git'
	'base,git eza -l --git-repos'
	'base,git eza -l --git-repos-no-status'
	'base eza -l -m -u -U --changed'
	'base eza -l --time-style=iso'
	'base eza -l --time-style=long-iso'
	'base eza -l --time-style=full-iso'
	"base eza -l '--time-style=+%Y-%m-%d %H:%M'"
	'base,nodate eza -l --time-style=relative'
	'base,nodate eza -l --time-style=+%s'
	'base,nodate eza -l --time-style=+%c'
	'base,nodate eza -l --no-quotes --time-style=+%c'
	'base eza -l --no-quotes'
	'base,nosize,nomode eza -l --no-permissions --no-filesize --no-user'
	'base,nodate eza -l --no-time'
	'base eza -lG'
	'base eza -l -@'
	'base eza -lb'
	'base eza -lB'
	'base eza -l --total-size'
	'base eza -l -n'
	'base eza -lF'
	'base eza -l --hyperlink'
	'base eza -l --smart-group -g'
	'base eza -l --loc'
	'dirs eza -lD'
	'rec eza -lh -R'
	'tree eza -T'
	'tree eza -lT'
	'tree,git eza -lT --git --icons=always'
	# lsd
	'base lsd'
	'base lsd -1'
	'base lsd -l'
	'dots lsd -la'
	'dots,git lsd -la --git'
	'base,git lsd -lg'
	'base lsd -l --header'
	'base lsd -li'
	'base lsd -l --icon never'
	'base lsd -l --size short'
	'base lsd -l --size bytes'
	'base lsd -l --total-size'
	'base lsd -l --permission octal'
	'base lsd -l --blocks permission,user,size,date,name'
	'base,git,nosize,nodate,nomode lsd -l --blocks inode,links,git,name'
	'base,nodate lsd -l --date relative'
	'base,nodate lsd -l --date +%s'
	'base,nodate lsd -l --date locale'
	'rec lsd -lR'
	'tree lsd --tree'
	'tree lsd -l --tree'
)

out="$here/listings.txt"
: >"$out"
for case in "${cases[@]}"; do
	tags=${case%% *}
	cmd=${case#* }
	run=${cmd/#lsd/$lsd}
	printf '$ %s %s\n' "$tags" "$cmd" >>"$out"
	# `script` gives the command a terminal; drop its echoed ^D and CRs.
	COLUMNS=160 script -q /dev/null sh -c "$run" </dev/null \
		| LC_ALL=C sed -e $'s/^\\^D\b\b//' -e $'s/\r$//' >>"$out" || true
done
