# A line that starts with `?` asks omp instead of running (`aiden ask`, see
# app/aiden/src/ask.rs). Sourced by kitty.bash when the pane names Aiden's
# executable (AIDEN_EXE).
#
# Enter becomes a macro of two key sequences, as Tab does for the native
# completion: the first runs __aiden_ask_enter (`bind -x`), which binds the
# second to accept-line for any other line, and to a redraw for a `?` line,
# which it answers itself. bash clears the line before a `bind -x` command
# runs, so the function writes the prompt's last line and the question back
# first; the exchange follows as that line's output, between the marks of a
# command's start and end. A command the user takes from the answer becomes
# the line readline shows at the next prompt, and the `?` line goes to
# history as typed. omp hears the last command and the status it left.
#
# The question is written back as a question, not as shell code: the `?`
# bold in the palette's magenta, the rest in italics. While it is typed it
# looks as readline shows any line, which has no styling of its own.
#
# Enter is taken over only where it is bound to accept-line, and not under
# ble.sh, which reads keys its own way. Needs bash 4.4 (`${PS1@P}`).

[[ $- == *i* && -n ${AIDEN_EXE-} && -z ${BLE_VERSION-} ]] || return 0
(( BASH_VERSINFO[0] > 4 || ( BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4 ) )) || return 0

# Enter's first half: a `?` line is answered here, any other goes on.
__aiden_ask_enter() {
	if [[ ! $READLINE_LINE =~ ^[[:space:]]*\? ]]; then
		if builtin declare -F __aiden_acp_enter > /dev/null; then
			__aiden_acp_enter
			return $?
		fi
		builtin bind '"\C-x\C-_r": accept-line'
		return 0
	fi
	builtin bind '"\C-x\C-_r": redraw-current-line'
	builtin local line="$READLINE_LINE" status="${_ksi_status:-0}" last='' entry prompt out lead
	builtin local -i ret
	# The last command run: the newest entry that isn't a question.
	while IFS= builtin read -r entry; do
		entry=${entry#"${entry%%[![:space:]]*}"}
		[[ -z $entry || $entry == \?* ]] && continue
		last=$entry
		break
	done < <(builtin fc -lnr -20 2>/dev/null)
	builtin history -s -- "$line"
	# The prompt's last line as bash drew it (its marks included), and the
	# question after it.
	prompt=${PS1@P}
	prompt=${prompt##*$'\n'}
	prompt=${prompt//[$'\001\002']/}
	lead=${line%%\?*}
	builtin printf '%s%s\e[1;35m?\e[22;39m\e[3m%s\e[23m\n' "$prompt" "$lead" "${line#*\?}" > /dev/tty
	(( ${_ksi_marks:-0} )) && _ksi_command_start "$line"
	out=$(command mktemp "${TMPDIR:-/tmp}/aiden-ask.XXXXXX") || return 0
	builtin local -a args
	args=(ask --shell bash --status "$status" --out "$out")
	[[ -z $last ]] || args+=(--last "$last")
	command "$AIDEN_EXE" "${args[@]}" -- "${line#*\?}"
	ret=$?
	(( ${_ksi_marks:-0} )) && _ksi_osc "133;D;$ret"
	_ksi_set_title "$PWD"
	# The native prompt's next bar: the one the `?` line showed stays there.
	if (( ${_ksi_npp:-0} )) && builtin declare -F _npp_state > /dev/null; then
		_npp_status=$ret _npp_pipestatus='' _npp_duration=''
		_npp_state
		_ksi_emit $'\e_npp;s;'"$_npp_r"$'\e\\'
	fi
	READLINE_LINE=$(< "$out")
	READLINE_POINT=${#READLINE_LINE}
	command rm -f -- "$out"
	# 124: readline draws the whole prompt again, on the row after the
	# exchange.
	return 124
}

# Takes over Enter where it is bound to accept-line.
__aiden_ask_install() {
	builtin local keymap key bound
	for keymap in emacs vi-insert vi-command; do
		bound=$(builtin bind -m "$keymap" -p 2>/dev/null)
		for key in '\C-m' '\C-j'; do
			[[ $'\n'$bound$'\n' == *$'\n'"\"$key\": accept-line"$'\n'* ]] || continue
			builtin bind -m "$keymap" -x '"\C-x\C-_q": __aiden_ask_enter'
			builtin bind -m "$keymap" '"\C-x\C-_r": accept-line'
			builtin bind -m "$keymap" "\"$key\": \"\\C-x\\C-_q\\C-x\\C-_r\""
		done
	done
}
__aiden_ask_install
builtin unset -f __aiden_ask_install
