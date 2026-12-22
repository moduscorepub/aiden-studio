# Aiden's native prompt in bash (`native-prompt=<style>` in
# KITTY_SHELL_INTEGRATION).
#
# The style can change while the shell runs (Settings, or a preview while the
# user hovers a style): AIDEN_PROMPT_FILE names a file holding one line,
# `<style>\t<columns>`, which is read at every prompt (a builtin read, no
# fork). A preset style draws the native prompt described below; `imported`
# (the user's powerlevel10k, which only zsh draws) is the shell's own prompt,
# PS1 as the user's startup files and prompt commands make it, with the
# integration's marks. Either way the shell state goes to the terminal, so
# Aiden can draw (and preview) any preset at any prompt. Without the file, or
# while it can't be read, the style and width the shell started with apply.
#
# The prompt is native: Aiden computes what the bar shows (the directory, git,
# tool versions, …) and draws the bar and the prompt character itself. The
# shell reports only what nothing but the shell knows: before each prompt it
# writes that state to the terminal, `ESC _ npp;s;<json> ESC \` (see
# aiden-term's prompt_bar: the last status, the pipeline's statuses, how
# long the command line took, the background jobs, the uid, and the
# environment variables AIDEN_PROMPT_ENV names), and PS1 is nothing but blank
# columns between the prompt's marks: the terminal attaches the bar at the
# prompt's `OSC 133;A` and paints the style's prompt character and frame over
# those columns. AIDEN_PROMPT_COLUMNS says how many. The state is not in PS1,
# so readline's redraws of the prompt do not send it again: they only move
# the current bar along.
#
# kitty.bash reads this file after the user's startup files, with their
# aliases off, and calls three hooks: `_npp_preexec` when a command line
# starts, `_npp_begin` first thing in the prompt command and `_npp_precmd`
# last in it. bash has no hook that runs after the user's prompt code, so the
# prompt command ends with ours: whatever PS1 the startup files, a theme or a
# framework (starship, oh-my-bash, bash-it, liquidprompt, …) set from their
# prompt commands, `_npp_precmd` replaces it before bash draws the prompt,
# from the first prompt on. Their prompt commands still run, for what else
# they do (history, direnv, …), but PS1 is no longer theirs: nothing it would
# have run for drawing runs.
#
# A prompt forks nothing. It works with bash 3.2 (macOS's /bin/bash) as with
# 5.x: no associative arrays, and `${x@P}` and EPOCHREALTIME only where bash
# has them.

_npp_lf=$'\n'
_npp_tab=$'\t'

# The style the shell started with and the columns its prompt takes (none
# for `imported`), the control file, and the style and columns the last prompt
# was drawn with, with the native PS1 for those columns.
_npp_style0=$_ksi_native_prompt
_npp_columns0=$_ksi_npp_columns
[[ $_npp_columns0 == [0-9]* && $_npp_columns0 != *[!0-9]* ]] || _npp_columns0=
_npp_file=$_ksi_npp_file
[[ $_npp_file == /* ]] || _npp_file=
_npp_style=
_npp_columns=
_npp_ps1=
_npp_ps1_columns=

# The user's own prompt, which `imported` shows: PS1 as the startup files left
# it (kitty.bash has marked it), then whatever the user's prompt commands set
# it to. `_npp_set` is the PS1 this file set last: a PS1 that differs from it
# when the prompt command ends is the user's.
_npp_user_ps1=$PS1
_npp_set=

# Sets `_npp_style` and `_npp_columns` for this prompt: the control file's
# line when it holds a style and a width, else the spawn's.
_npp_mode() {
	builtin local line='' style columns
	if [[ -n $_npp_file && -r $_npp_file ]]; then
		IFS= builtin read -r line < "$_npp_file" 2> /dev/null
	fi
	style=${line%%"$_npp_tab"*}
	columns=${line#*"$_npp_tab"}
	if [[ $line == *"$_npp_tab"* && -n $style && $style != *[!a-z0-9_-]* &&
		$columns == [0-9]* && $columns != *[!0-9]* ]]; then
		_npp_style=$style
		_npp_columns=$columns
	else
		_npp_style=$_npp_style0
		_npp_columns=$_npp_columns0
	fi
}

# The variables the state reports when they are set: PATH and HOME, which
# Aiden needs for any directory and program, and the ones AIDEN_PROMPT_ENV
# names (colon-separated), each once. A name that is not one is left out.
_npp_env_names=(PATH HOME)
_npp_seen=:PATH:HOME:
_npp_t=$_ksi_npp_env:
while [[ -n $_npp_t ]]; do
	_npp_i=${_npp_t%%:*}
	_npp_t=${_npp_t#*:}
	[[ $_npp_i == [A-Za-z_]* && $_npp_i != *[!A-Za-z0-9_]* && $_npp_seen != *:"$_npp_i":* ]] || continue
	_npp_env_names+=("$_npp_i")
	_npp_seen+=$_npp_i:
done

# `${x@P}` (bash 4.4) counts the jobs as `\j` would; older bash lists them to
# a file. EPOCHREALTIME (bash 5) times commands to the microsecond; older
# bash has whole seconds.
_npp_at_p=0
(( BASH_VERSINFO[0] > 4 || ( BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4 ) )) && _npp_at_p=1
_npp_fine=0
(( BASH_VERSINFO[0] >= 5 )) && _npp_fine=1

# JSON escapes for the control characters, which a string must not hold raw:
# the character at index N is `_npp_ctl[N]`, its escape `_npp_ctl_js[N]`.
_npp_ctl=()
_npp_ctl_js=()
for (( _npp_i = 1; _npp_i < 32; _npp_i++ )); do
	builtin printf -v _npp_t '\\%03o' "$_npp_i"
	builtin printf -v _npp_t "$_npp_t"
	_npp_ctl[_npp_i]=$_npp_t
	builtin printf -v _npp_t '\\u%04x' "$_npp_i"
	_npp_ctl_js[_npp_i]=$_npp_t
done

# _npp_r = `$1` as a JSON string.
_npp_js() {
	_npp_r=$1
	case $_npp_r in
		*[\\\"[:cntrl:]]*)
			builtin local bs='\' q='"' i
			_npp_r=${_npp_r//"$bs"/"$bs$bs"}
			_npp_r=${_npp_r//"$q"/"$bs$q"}
			if [[ $_npp_r == *[[:cntrl:]]* ]]; then
				for (( i = 1; i < 32; i++ )); do
					[[ $_npp_r != *"${_npp_ctl[i]}"* ]] ||
						_npp_r=${_npp_r//"${_npp_ctl[i]}"/"${_npp_ctl_js[i]}"}
				done
			fi
			;;
	esac
	_npp_r=\"$_npp_r\"
}

# What the last command line left: its status, its pipeline's statuses
# (space-separated), how long it took in milliseconds, and the background
# jobs; when the running line started, with its text.
_npp_prompts=0
_npp_status=0
_npp_pipestatus=
_npp_duration=
_npp_jobs=0
_npp_start=
_npp_line=

# _npp_r = the microseconds (bash 5) or seconds since a fixed point. The
# fraction's separator follows the locale.
_npp_now() {
	if (( _npp_fine )); then
		builtin local t="$EPOCHREALTIME"
		_npp_r=$(( ${t%%[.,]*} * 1000000 + 10#${t#*[.,]} ))
	else
		_npp_r=$SECONDS
	fi
}

# Whether command line `$1` is a single pipeline: a list (`;`, `&&`, `||`,
# `&`, a newline) reports its last command's status alone, as zsh's pipestatus
# does. `|&`, `>&`, `<&` and `&>` are pipes and redirections.
_npp_one_pipeline() {
	builtin local line="$1"
	line=${line//'|&'/'|'}
	line=${line//'>&'/}
	line=${line//'<&'/}
	line=${line//'&>'/}
	case $line in
		*'&'*|*';'*|*'||'*|*"$_npp_lf"*) return 1 ;;
	esac
	return 0
}

# Where bash before 4.4 lists its jobs to count them without a fork: a file of
# this shell's own in the user's cache, made the first time. An EXIT trap could
# not be relied on to remove it (a closed tab's shell may be killed, and the
# startup files' own EXIT trap would replace it), so making it removes those
# of shells that are gone.
_npp_jobs_file=
_npp_jobs_failed=0

# Runs command `$@` from the prompt command without leaving a job behind: in
# bash 3.2 a foreground command run there stays in the job table, which
# `jobs` then counts, while a command substitution never enters it.
_npp_run() {
	: "$("$@" 2>&1)"
}

# Picks this shell's jobs file, once, and removes those of shells that are
# gone.
_npp_jobs_init() {
	[[ -z $_npp_jobs_file ]] || return 0
	(( ! _npp_jobs_failed )) || return 1
	builtin local dir="${XDG_CACHE_HOME:-$HOME/.cache}/aiden-term/bash-prompt" file pid failglob=0
	builtin local -a gone
	[[ -d $dir ]] || _npp_run builtin command mkdir -p -- "$dir"
	if [[ ! -d $dir ]]; then
		_npp_jobs_failed=1
		return 1
	fi
	builtin shopt -q failglob && failglob=1
	builtin shopt -u failglob
	for file in "$dir"/*.jobs; do
		pid=${file##*/}
		pid=${pid%.jobs}
		[[ -e $file && $pid != "$$" && -n $pid && $pid != *[!0-9]* ]] || continue
		builtin kill -0 "$pid" 2> /dev/null || gone+=("$file")
	done
	(( ! failglob )) || builtin shopt -s failglob
	(( ${#gone[@]} == 0 )) || _npp_run builtin command rm -f -- "${gone[@]}"
	_npp_jobs_file=$dir/$$.jobs
}

# Runs when a command line starts (kitty.bash's trap): `$1` is its text, `$2`
# the text with its aliases expanded, if any.
_npp_preexec() {
	_npp_line=${2:-$1}
	_npp_now
	_npp_start=$_npp_r
}

# Runs first in the prompt command, before the user's: what the command line
# that just finished left. kitty.bash's `_ksi_state` says whether one ran: 1
# yes, 2 no (an empty line, Ctrl+C, a syntax error: the status stays), 0 when
# its trap was replaced and cannot tell. The first prompt follows the startup
# files, whose status is not the user's: it shows 0.
_npp_begin() {
	_npp_now
	builtin local now="$_npp_r" ran="$_ksi_state"
	_npp_duration=
	if (( ! _npp_prompts )); then
		_npp_status=0
		_npp_pipestatus=
	elif [[ $ran != 2 ]]; then
		_npp_status=$_ksi_status
		_npp_pipestatus=
		[[ ${_ksi_pipestatus-} != *' '* ]] || ! _npp_one_pipeline "$_npp_line" ||
			_npp_pipestatus=$_ksi_pipestatus
		if [[ $ran == 1 && -n $_npp_start ]]; then
			builtin local d="$(( now - _npp_start ))"
			(( d >= 0 )) || d=0
			if (( _npp_fine )); then
				_npp_duration=$(( d / 1000 ))
			else
				_npp_duration=$(( d * 1000 ))
			fi
		fi
	fi
	_npp_start=
	_npp_line=
	_ksi_pipestatus=
	# Counted now, before the user's prompt commands start jobs of their own.
	builtin local j='\j'
	if (( _npp_at_p )); then
		_npp_jobs=${j@P}
	elif _npp_jobs_init; then
		_npp_jobs=0
		if { builtin jobs -p >| "$_npp_jobs_file"; } 2> /dev/null; then
			while builtin read -r j; do
				_npp_jobs=$(( _npp_jobs + 1 ))
			done < "$_npp_jobs_file"
		fi
	fi
	[[ -n $_npp_jobs && $_npp_jobs != *[!0-9]* ]] || _npp_jobs=0
}

# _npp_r = the state JSON: what `_npp_begin` found, the uid and the reported
# variables that are set.
_npp_state() {
	builtin local s="{\"status\":$_npp_status" name sep=''
	[[ -z $_npp_pipestatus ]] || s+=',"pipestatus":['${_npp_pipestatus// /,}']'
	[[ -z $_npp_duration ]] || s+=',"duration_ms":'$_npp_duration
	(( _npp_jobs == 0 )) || s+=',"jobs":'$_npp_jobs
	s+=',"uid":'$EUID',"env":{'
	for name in "${_npp_env_names[@]}"; do
		[[ -n ${!name+set} ]] || continue
		_npp_js "${!name}"
		s+=$sep\"$name\":$_npp_r
		sep=,
	done
	_npp_r=$s'}}'
}

# Runs last in the prompt command, after the user's: the state of the prompt
# bash is about to draw goes to the terminal (as the marks do), and PS1
# becomes the native prompt's blank columns for a preset, whatever the user's
# prompt commands made it, or the user's own prompt, marked, for `imported`
# (and a preset whose width is unknown).
_npp_precmd() {
	[[ $PS1 == "$_npp_set" ]] || _npp_user_ps1=$PS1
	_npp_mode
	_npp_state
	_ksi_emit $'\e_npp;s;'"$_npp_r"$'\e\\'
	if [[ $_npp_style != imported && -n $_npp_columns ]]; then
		if [[ $_npp_ps1_columns != "$_npp_columns" ]]; then
			builtin printf -v _npp_ps1 '\\[\e]133;A\a\\]%*s\\[\e]133;B\a\\]' "$_npp_columns" ''
			_npp_ps1_columns=$_npp_columns
		fi
		PS1=$_npp_ps1
	else
		# The marks, as kitty.bash puts them into the prompt it finds.
		PS1=$_npp_user_ps1
		[[ $PS1 == *$'\e]133;A\a'* ]] || PS1='\['$'\e]133;A\a''\]'$PS1
		[[ $PS1 == *$'\e]133;B\a'* ]] || PS1=$PS1'\['$'\e]133;B\a''\]'
	fi
	_npp_set=$PS1
	_npp_prompts=$(( _npp_prompts + 1 ))
	return 0
}

builtin unset _npp_t _npp_i _npp_seen
_ksi_npp=1
