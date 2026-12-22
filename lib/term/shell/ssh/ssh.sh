# ssh for the shells the terminal integrated, run as `sh ssh.sh [ssh arguments]`
# by their `ssh` function, and by `aiden ssh` where no such function is (scripts,
# tmux bindings, `command ssh`). It ends by running the real ssh in its place.
#
# ssh hands TERM to the host but not TERMINFO, and the entry TERM names
# (xterm-kitty) is in the terminal's own TERMINFO directory: a host with no such
# entry of its own knows nothing about the terminal (`tput: unknown terminal`),
# and programs there lose their colors and more. So the first session with a
# pseudoterminal on a host copies the compiled entry into the host's
# ~/.terminfo, as x/xterm-kitty and as 78/xterm-kitty (macOS's layout). It is
# copied over a connection of its own, which the session then shares
# (ControlMaster), so a password is asked for once; the host needs no tic,
# since the entry is compiled already. A host that cannot take the entry gets
# TERM=xterm-256color instead.
#
# What each host got is kept in `hosts`, next to this file: lines of
# `user@hostname:port` and the checksum of the entry copied, or `no`, the last
# line for a host counting. A new entry is copied again; deleting the file has
# every host tried again.
#
# COLORTERM, TERM_PROGRAM and TERM_PROGRAM_VERSION go along (SendEnv), for the
# host's sshd to take or not (AcceptEnv).
#
# ssh runs as asked, with nothing added, when TERM is not the terminal's own
# (no entry of that name in TERMINFO, and not xterm-kitty), when ssh is not to
# start a session with a pseudoterminal (a command without -t, stdin not a
# terminal, -T, -N, -W, -f, -s), for -G, -O, -Q and -V, and for options ssh
# would refuse. xterm-kitty without its entry here (TERMINFO unset, the entry
# gone from it) has nothing to copy: the host gets TERM=xterm-256color.
# Nothing is copied with -M or -S (the user's own shared connections), -n
# (stdin, which carries the entry, is closed) or -w (a shared connection gives
# the session no tunnel): a host that has the entry keeps it, any other gets
# TERM=xterm-256color.

# Never forward a local OSC 7577 program resume token off this machine.
unset OSC7577_TOKEN

# Prints when the entry is copied; anything else the host prints is ignored.
marker=terminfo-installed

# What the host runs with `e`, `h` and `n` set to the entry's two names under
# ~/.terminfo and its size: a shell other than sh may be the login shell, so
# the script goes to sh, in single quotes, which none of them looks into.
script='exec 2>/dev/null; t=$HOME/.terminfo; mkdir -p "$t/${e%/*}" "$t/${h%/*}" && cat > "$t/$e.$$" && [ $(wc -c < "$t/$e.$$") -eq "$n" ] && cp "$t/$e.$$" "$t/$h.$$" && mv -f "$t/$e.$$" "$t/$e" && mv -f "$t/$h.$$" "$t/$h" && echo '$marker'; rm -f "$t/$e.$$" "$t/$h.$$"'

# Asks the host's sshd for these variables; it takes what its AcceptEnv allows.
send='SendEnv COLORTERM TERM_PROGRAM TERM_PROGRAM_VERSION'

# ssh's option letters, those that take a value followed by `:` (ssh.c); the
# leading `:` keeps getopts quiet, since ssh reports a bad option itself.
letters=:1246ab:c:e:fgi:kl:m:no:p:qstvxAB:CD:E:F:GI:J:KL:MNO:P:Q:R:S:TVw:W:XYy

# Reads options as ssh's getopt does. Fails on an option that means no
# session, or one ssh would refuse; clears `own` for one that keeps the entry
# from being copied.
options() {
	while getopts "$letters" letter; do
		case $letter in
			[GNOQVWfs:?]) return 1 ;;
			[MSnw]) own= ;;
		esac
	done
}

# Splits the arguments as ssh does: options, the destination, then more options
# unless a `--` ended them, then the command. Sets `dest`, `before` and `after`,
# the number of arguments the options take up on either side of the
# destination (with the `--` that ends them), and `commands`, the number of
# words in the command. Fails as `options` does, or when there is no
# destination.
split() {
	own=1
	OPTIND=1
	options "$@" || return 1
	before=$((OPTIND - 1)) ended=
	# ssh's own test: options ended with `--` when the last argument read is one.
	if [ "$before" -gt 0 ] && eval "[ \"\${$before}\" = -- ]"; then
		ended=1
	fi
	shift "$before"
	[ $# -gt 0 ] || return 1
	dest=$1
	shift
	after=0
	if [ -z "$ended" ] && [ $# -gt 0 ]; then
		OPTIND=1
		options "$@" || return 1
		after=$((OPTIND - 1))
	fi
	commands=$(($# - after))
}

# Runs function $1 with the options among the arguments after it, as `split`
# found them: in order, without the destination, the command, or the `--` that
# ended them.
with_options() {
	fn=$1 i=0
	shift
	for arg in "$@"; do
		shift
		i=$((i + 1))
		if [ "$i" -eq $((before + 1)) ] || [ "$i" -gt $((before + 1 + after)) ]; then
			continue
		fi
		if [ "$arg" = -- ] && { [ "$i" -eq "$before" ] || [ "$i" -eq $((before + 1 + after)) ]; }; then
			continue
		fi
		set -- "$@" "$arg"
	done
	"$fn" "$@"
}

# What ssh makes of the options for the destination. What it says besides
# (warnings, errors) the session says again.
settings() {
	ssh -G "$@" -- "$dest" 2>/dev/null
}

# Copies the entry over a new connection, which stays open for the session to
# share: without the session's port forwardings (it asks for them itself)
# and without a pseudoterminal, so that the entry arrives on stdin as it is.
copy() {
	ssh -o ControlPersist=10 -o ClearAllForwardings=yes ${remotecommand:+-o RemoteCommand=none} \
		-M -S "$dir/socket" "$@" -T -- "$dest" \
		"sh -c 'e=$first/$TERM h=$hashed/$TERM n=$size; $script'" < "$entry"
}

# Records what the host got, if the file can be written.
remember() {
	printf '%s %s\n' "$key" "$1" 2>/dev/null >> "$hosts"
}

# Runs ssh with TERM set to $1.
run() {
	TERM=$1
	export TERM
	shift
	exec ssh "$@"
}

# TERM's entry, when it is the terminal's own.
case ${TERM-} in
	'' | *[!A-Za-z0-9._+-]*) exec ssh "$@" ;;
esac
first=${TERM%"${TERM#?}"}
entry=${TERMINFO-}/$first/$TERM
if [ -z "${TERMINFO-}" ] || [ ! -f "$entry" ] || [ ! -r "$entry" ]; then
	# Another terminal's TERM is not this script's to change.
	[ "$TERM" = xterm-kitty ] || exec ssh "$@"
	entry=
fi

split "$@" || exec ssh "$@"
config=$(with_options settings "$@") || exec ssh "$@"
user= hostname= port= tty= session= fork= stdinnull= remotecommand=
while read -r name value; do
	case $name in
		user) user=$value ;;
		hostname) hostname=$value ;;
		port) port=$value ;;
		requesttty) tty=$value ;;
		sessiontype) session=$value ;;
		forkafterauthentication) fork=$value ;;
		stdinnull) stdinnull=$value ;;
		remotecommand) remotecommand=$value ;;
	esac
done <<EOF
$config
EOF

# TERM goes along with a pseudoterminal only, and ssh asks for one as
# ssh.c decides: always when forced, else only for a terminal on stdin, and
# by default only when there is no command to run.
case $session in '' | default) ;; *) exec ssh "$@" ;; esac
case $fork in yes | true) exec ssh "$@" ;; esac
case $tty in
	force) ;;
	no | false) exec ssh "$@" ;;
	*)
		[ -t 0 ] && [ "$stdinnull" != yes ] || exec ssh "$@"
		case $tty in
			yes | true) ;;
			*) [ "$commands" -eq 0 ] && [ -z "$remotecommand" ] || exec ssh "$@" ;;
		esac
		;;
esac

if [ -z "$entry" ]; then
	printf 'ssh: no %s terminfo entry to install on %s; using TERM=xterm-256color\n' \
		"$TERM" "$hostname" >&2
	run xterm-256color -o "$send" "$@"
fi

key=$user@$hostname:$port
case $0 in
	*/*) hosts=${0%/*}/hosts ;;
	*) hosts=hosts ;;
esac
read -r sum size <<EOF
$(cksum < "$entry")
EOF
got=
if [ -r "$hosts" ]; then
	while read -r name value; do
		[ "$name" = "$key" ] && got=$value
	done < "$hosts"
fi

if [ "$got" = "$sum" ]; then
	run "$TERM" -o "$send" "$@"
fi
if [ "$got" = no ] || [ -z "$own" ]; then
	run xterm-256color -o "$send" "$@"
fi
dir=$(mktemp -d /tmp/ssh-terminfo.XXXXXX) || run xterm-256color -o "$send" "$@"
trap 'rm -rf "$dir"; exit 130' INT
trap 'rm -rf "$dir"; exit 129' HUP
trap 'rm -rf "$dir"; exit 143' TERM

hashed=$(printf %x "'$first")
out=$(with_options copy "$@")
status=$?
case $out in
	*"$marker"*)
		remember "$sum"
		term=$TERM
		;;
	*)
		# No connection to share and ssh's own failure: ssh has said why, and
		# would only say it again.
		if [ ! -e "$dir/socket" ] && [ "$status" -eq 255 ]; then
			rm -rf "$dir"
			exit 255
		fi
		# A connection lost on the way (ssh's own failure again) says nothing
		# about the host, which is tried again next time.
		if [ "$status" -ne 255 ]; then
			remember no
		fi
		printf 'ssh: could not install the %s terminfo entry on %s; using TERM=xterm-256color\n' \
			"$TERM" "$hostname" >&2
		term=xterm-256color
		;;
esac

# The session connects to the shared connection at once; the directory goes
# once it surely has (even if the terminal closes meanwhile), and the
# connection itself with the session.
trap - INT HUP TERM
(trap '' HUP; sleep 15; rm -rf "$dir") > /dev/null 2>&1 &
run "$term" -o ControlMaster=no -S "$dir/socket" -o "$send" "$@"
