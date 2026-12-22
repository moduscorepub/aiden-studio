# A line that starts with `?` asks omp instead of running (`aiden ask`, see
# app/aiden/src/ask.rs). Sourced by the integration when the pane names
# Aiden's executable (AIDEN_EXE).
#
# Enter on such a line runs nothing: the line stays on screen and goes to
# history as typed, the exchange follows as its output, between the marks of
# a command's start and end, and fish draws a new prompt under it whose line
# is the command the user took from the answer, if any. Any other line runs
# as Enter would run it. omp hears the last command and the status it left.
#
# The line stays as a question, not as shell code: Enter's first command
# empties the line, which fish draws again as an empty prompt before the
# second runs, and the second writes the question after that prompt, the `?`
# bold in the palette's magenta and the rest in italics. While it is typed,
# fish colors it as code: it has no way to style a line by its text.
#
# Enter (and Ctrl+J) is taken over at the first prompt, unless the user's
# configuration bound it.

# The status the last command left.
set --global __aiden_ask_status 0

function __aiden_ask_status --on-event fish_postexec --description "Keeps the last command's status for a question"
	set --global __aiden_ask_status $status
end

function __aiden_ask_enter --description "Holds a ? line for __aiden_ask_run, or runs any other"
	set --local line (commandline | string collect)
	if not string match -qr '^\s*\?' -- $line
		if functions -q __aiden_acp_enter
			__aiden_acp_enter
			return
		end
		commandline -f execute
		return
	end
	set --global __aiden_ask_line $line
	commandline -r ''
end

function __aiden_ask_run --description "Asks omp the ? line __aiden_ask_enter held"
	if not set -q __aiden_ask_line
		functions -q __aiden_acp_run; and __aiden_acp_run
		return
	end
	set --local line $__aiden_ask_line
	set --erase __aiden_ask_line
	# The last command run: the newest entry that isn't a question.
	set --local last
	for entry in $history[1..20]
		string match -qr '^\s*\?' -- $entry; and continue
		set last $entry
		break
	end
	history append -- $line 2>/dev/null
	set --local parts (string match -r '(?s)^(\s*)\?(.*)$' -- $line)
	printf '\e[K%s\e[1;35m?\e[22;39m\e[3m%s\e[23m\n' $parts[2] $parts[3] >/dev/tty
	test "$__ksi_marks_on" = 1; and __ksi_printf '\e]133;C;cmdline_url=%s\a' (string escape --style=url -- $line)
	__ksi_title $line
	set --local out (command mktemp (set -q TMPDIR; and echo $TMPDIR; or echo /tmp)/aiden-ask.XXXXXX)
	or return
	set --local args ask --shell fish --status $__aiden_ask_status --out $out
	test -n "$last"; and set --append args --last $last
	command $AIDEN_EXE $args -- (string replace -r '^\s*\?' '' -- $line)
	set --local ret $status
	test "$__ksi_marks_on" = 1; and __ksi_printf '\e]133;D;%s\a' $ret
	__ksi_title $PWD
	commandline -r -- (command cat $out | string collect)
	command rm -f -- $out
	commandline -f repaint
end

function __aiden_ask_install --on-event fish_prompt --description "Takes over Enter unless the user's configuration bound it"
	functions --erase __aiden_ask_install
	for key in enter ctrl-j
		bind --user $key >/dev/null 2>&1; and continue
		# Two commands: fish draws the line the first leaves before the
		# second runs. After any other line's `execute`, the second runs at
		# the next prompt and does nothing.
		bind $key __aiden_ask_enter __aiden_ask_run
		bind -M insert $key __aiden_ask_enter __aiden_ask_run
	end
end
