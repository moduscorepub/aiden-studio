# Aiden's native prompt for fish. Sourced by the fish integration when the
# terminal asks for a native prompt (`native-prompt=<style>`, any style),
# with the style, AIDEN_PROMPT_COLUMNS, AIDEN_PROMPT_ENV and AIDEN_PROMPT_FILE
# as arguments.
#
# The style can change while fish runs (a pick in Aiden's settings, or a
# preview while one is hovered): AIDEN_PROMPT_FILE holds one line
# `<style>\t<columns>`, read at every prompt (a builtin `read`, no fork);
# without it the spawn's style and columns stay. A preset style has the
# native prompt below; `imported` (the user's own powerlevel10k
# configuration, which only zsh draws) has the user's own prompt, marked as
# the plain integration marks it. fish reports its state at every prompt
# either way, so Aiden can draw any preset at once.
#
# Aiden computes and draws the whole prompt; fish reports only what the shell
# alone knows. Before each prompt is drawn, fish writes to the terminal
#
#   ESC _ npp;s;<json> ESC \   OSC 133;A
#
# `<json>` is the shell state (aiden-term's `ShellState`):
#
#   {"status":1,"pipestatus":[1,0],"duration_ms":2300,"jobs":1,"uid":501,
#    "env":{"HOME":"/Users/can","PATH":"…"}}
#
# `pipestatus` only for a pipeline of 2+ commands, `duration_ms` only when a
# command line ran since the previous prompt, `env` the AIDEN_PROMPT_ENV
# variables that are set. The mark puts the bar above the prompt's row. The
# prompt fish draws is AIDEN_PROMPT_COLUMNS blank columns, over which Aiden
# draws the prompt character and the frame, then OSC 133;B. No blank line,
# no right prompt, no mode prompt. The state is not part of the prompt:
# fish's redraws don't resend it, and fish measures the prompt as the blank
# columns it is.
#
# Every redraw of the prompt marks its row with OSC 133;A, so the bar
# follows it: fish 4 writes that mark itself, and for fish 3 (or fish 4
# without its mark-prompt feature) the prompt carries it.
#
# The takeover: fish_prompt, fish_right_prompt and fish_mode_prompt are
# claimed at every prompt, before fish runs them, so a prompt the user's
# configuration (config.fish, conf.d, starship, tide, oh-my-fish) defines
# later never draws natively. The user's own are kept (`__npp_user_<name>`)
# for `imported`, taken again whenever the user defines new ones.
#
# No forks per prompt: everything comes from fish's own variables and
# builtins.

# The description of the prompt functions this file defines, which tells
# them from the user's.
set --global __npp_mark "Aiden's native prompt:"
# The spawn's style and columns, and the control file.
set --global __npp_spawn $argv[1] $argv[2]
set --global __npp_file $argv[4]

# The marks fish doesn't write itself around a native prompt's columns: fish
# 4.1 and later write OSC 133;A unless the mark-prompt feature is off, 4.0
# always (`test-feature` doesn't know the feature there), fish 3 never; none
# writes OSC 133;B.
set --global __npp_mark_start ''
status test-feature mark-prompt 2>/dev/null
or begin
	test $status = 2; and not string match -qr '^[0-3]\.' -- $version
end
or set __npp_mark_start \e']133;A'\a

# The variables to report, by name: AIDEN_PROMPT_ENV, colon-separated.
set --global __npp_env_keys (string match -r '^[A-Za-z_][A-Za-z0-9_]*$' -- (string split : -- "$argv[3]"))

# The effective uid, which stays for the session.
set --global __npp_uid "$EUID"
string match -qr '^[0-9]+$' -- "$__npp_uid"; or set __npp_uid (command id -u 2>/dev/null)
string match -qr '^[0-9]+$' -- "$__npp_uid"; or set __npp_uid

# Quotes each argument as a JSON string, one per line: `"` and `\` escaped,
# control characters as `\n`, `\t`, `\r` or `\u00XX`, and bytes that are not
# UTF-8 (fish holds them as U+F600…U+F6FF) as U+FFFD, since the terminal
# drops a message that is not valid UTF-8.
function __npp_q --description "Quotes its arguments as JSON strings"
	for s in $argv
		if string match -qr '["\\\\\x01-\x1f\x{F600}-\x{F6FF}]' -- $s
			set s (string replace -ra '(["\\\\])' '\\\\$1' -- $s | string collect)
			if string match -qr '[\x01-\x1f]' -- $s
				set s (string replace -a \n '\\n' -- $s | string collect)
				set s (string replace -a \t '\\t' -- $s)
				set s (string replace -a \r '\\r' -- $s)
				for c in (string match -ar '[\x01-\x1f]' -- $s)
					set s (string replace -a -- $c (printf '\\\\u%04x' "'$c") $s)
				end
			end
			set s (string replace -ra '[\x{F600}-\x{F6FF}]' '\\\\ufffd' -- $s)
		end
		printf '"%s"\n' $s
	end
end

# The shell state's JSON.
function __npp_state --description "The native prompt's shell state"
	set --local f "\"status\":$__npp_status"
	set -q __npp_pipestatus[2]; and set --append f "\"pipestatus\":["(string join , -- $__npp_pipestatus)"]"
	set -q __npp_duration[1]; and set --append f "\"duration_ms\":$__npp_duration"
	set --append f "\"jobs\":"(count (jobs -p 2>/dev/null))
	set -q __npp_uid[1]; and set --append f "\"uid\":$__npp_uid"
	# A list is reported the way fish exports it: joined by `:` for a path
	# variable (PATH, MANPATH, …), by spaces otherwise.
	set --local env
	for key in $__npp_env_keys
		set -q $key; or continue
		set --append env (__npp_q $key)":"(__npp_q "$$key")
	end
	set --append f "\"env\":{"(string join , -- $env)"}"
	printf '{%s}' (string join , -- $f)
end

# Sends the state of the prompt fish is about to draw. With the native
# prompt, also the mark that puts its bar above the row the cursor is on:
# the prompt's (the user's own prompt marks itself when fish draws it).
function __npp_send --description "Sends the native prompt's shell state"
	__ksi_printf '\e_npp;s;%s\e\\\\' (__npp_state)
	set -q __npp_line[1]; and __ksi_prompt_start
end

# The style for this prompt, from the control file or the spawn: sets
# `__npp_line` (the native prompt: the blank columns and their marks) for a
# preset, erases it for `imported`.
function __npp_style --description "Picks the prompt's style"
	set --local spec $__npp_spawn
	if test -n "$__npp_file" -a -f "$__npp_file" -a -r "$__npp_file"
		read --local line <$__npp_file
		set --local fields (string split \t -- "$line")
		test -n "$fields[1]" -a -n "$fields[2]"; and set spec $fields[1..2]
	end
	if test "$spec[1]" = imported; or not string match -qr '^[0-9]+$' -- "$spec[2]"
		set --erase __npp_line
	else if not set -q __npp_line[1]; or test "$spec[2]" != "$__npp_columns"
		set --global __npp_columns $spec[2]
		set --global __npp_line "$__npp_mark_start"(string repeat -n $spec[2] ' ')\e']133;B'\a
	end
end

# Keeps the user's own prompt functions (what config.fish, a theme or the
# functions directory defines, autoloaded here) and puts the native
# prompt's in their place.
function __npp_claim --description "Makes the native prompt fish's prompt"
	for name in fish_prompt fish_right_prompt fish_mode_prompt
		functions -q $name; or continue
		# Ours say so in their description (where fish says a function
		# comes from depends on how it was run).
		set --local details (functions --details --verbose $name)
		test "$details[5]" = "$__npp_mark $name"; and continue
		functions --erase __npp_user_$name
		functions --copy $name __npp_user_$name
	end
	function fish_prompt --description "$__npp_mark fish_prompt"
		set --local last $status
		if set -q __npp_line[1]
			printf %s $__npp_line
			return
		end
		# `imported`: the user's own prompt, seeing the last command's status,
		# in the marks: the start now, before fish draws it, the end after it.
		# (On its last line: a prompt that ends its output with a newline, as
		# `echo` does, is not one line longer.)
		__ksi_prompt_start
		printf '%s\e]133;B\a' (string join \n -- (__npp_user fish_prompt $last) | string collect)
	end
	function fish_right_prompt --description "$__npp_mark fish_right_prompt"
		set --local last $status
		set -q __npp_line[1]; or __npp_user fish_right_prompt $last
	end
	function fish_mode_prompt --description "$__npp_mark fish_mode_prompt"
		set --local last $status
		set -q __npp_line[1]; or __npp_user fish_mode_prompt $last
	end
end

# Runs the user's own prompt function `name`, with `$status` back at `last`.
function __npp_user --argument-names name last --description "Runs the user's own prompt function"
	functions -q __npp_user_$name; or return 0
	__npp_return $last
	__npp_user_$name
end

function __npp_return --argument-names code --description "Sets the status"
	return $code
end

set --global __npp_status 0
set --global __npp_pipestatus 0

# The status of the last command line, and how long it took. Both statuses
# in one `set`: the next would see its own.
function __npp_postexec --on-event fish_postexec --description "Notes how a command line ended"
	set --local codes $status $pipestatus
	set --global __npp_status $codes[1]
	set --global __npp_pipestatus $codes[2..-1]
	set --global __npp_ran_duration
	string match -qr '^[0-9]+$' -- "$CMD_DURATION"; and set __npp_ran_duration $CMD_DURATION
end

# Every prompt starts here, on the prompt's row, before fish runs
# fish_prompt.
function __npp_prompt --on-event fish_prompt --description "Takes the prompt and sends its state"
	__npp_style
	__npp_claim
	# A duration only when a command line ran since the last prompt.
	set --global __npp_duration $__npp_ran_duration
	set --erase __npp_ran_duration
	__npp_send
end

# Ctrl+C abandons the line and fish draws the prompt again: a prompt of its
# own, without the last command's duration.
function __npp_cancel --on-event fish_cancel --description "Starts a new prompt after Ctrl+C"
	set --erase __npp_duration
	__npp_send
end
