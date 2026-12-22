#!/bin/bash
# The terminal side of tools/aiden/window-bench.ts: runs in the terminal under test and carries
# out the harness's commands. Each line read from the FIFO DIR/cmd is `N VERB [ARG]`; the answer
# to command N lands in DIR/N, written whole and then renamed into place. Answer 0, the grid as
# `rows cols`, says the terminal is up.
#
#   size        the grid now (`rows cols`)
#   clear       ends any open escape string, resets the pen, clears the screen and drops the
#               scrollback (ESC [3J)
#   cat FILE    writes FILE to the terminal
#   run FILE    runs the bash script FILE in the foreground; answers its exit status
#   exit        ends the script, which closes the window
dir=$1
answer() { printf '%s\n' "$2" >"$dir/$1.tmp" && mv "$dir/$1.tmp" "$dir/$1"; }
# Echo stays on: a canonical tty without it reads to Ghostty as a password prompt, which turns
# on secure input and its animated lock.
answer 0 "$(stty size)"
while read -r n verb arg <"$dir/cmd"; do
   case $verb in
   size) answer "$n" "$(stty size)" ;;
   clear) printf '\033\\\033[0m\033[H\033[2J\033[3J' && answer "$n" ok ;;
   cat) cat "$arg" && answer "$n" ok ;;
   run) /bin/bash "$arg"; answer "$n" "$?" ;;
   exit) answer "$n" ok && exit 0 ;;
   *) answer "$n" "unknown command: $verb" ;;
   esac
done
