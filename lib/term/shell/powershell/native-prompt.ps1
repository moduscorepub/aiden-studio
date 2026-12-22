# Aiden's native prompt for Windows PowerShell 5.1 and PowerShell 7: the
# terminal draws the prompt in a preset style (the bar above the prompt, the
# prompt character, the spacing) and computes what the bar shows itself; the
# shell reports only what the shell alone knows, and its prompt is blank
# columns.
#
# kitty-integration.ps1, next to this file, runs it with the style and the
# values of AIDEN_PROMPT_COLUMNS, AIDEN_PROMPT_ENV and AIDEN_PROMPT_FILE when
# KITTY_SHELL_INTEGRATION asks for a native prompt (native-prompt=<style>).
# From then on, at every prompt from the first one on and whatever prompt the
# profiles set up (oh-my-posh, starship, posh-git), the integration's prompt
# function writes the shell's state before the prompt:
#
#   APC npp;s;<json> ST  {"status":1,"duration_ms":2300,"jobs":0,"uid":501,
#                        "env":{"HOME":"/Users/can",...}}: the next prompt's
#                        state, which the terminal keeps for
#   OSC 133;A ...        the prompt's start (and the integration's reports)
#   <columns>            blank, for the prompt character the terminal draws
#   OSC 133;B
#
# and returns the prompt from OSC 133;A on; in the `imported` style (the
# user's own powerlevel10k configuration, which only zsh draws) the profile's
# prompt goes between the marks instead, and the state is still reported, so
# the terminal can show any preset at once. The style can change at every
# prompt: AIDEN_PROMPT_FILE holds the one to draw now (`<style>\t<columns>\n`,
# replaced by the terminal when the user picks another), the startup values
# stand when it can't be read. PSReadLine redraws the prompt
# that is up from that string alone, which the terminal takes for the same
# prompt. The state costs no program runs: the status (the integration's),
# how long the command line took (its history entry; absent when none ran),
# the background jobs that run, the uid (read once) and the environment
# variables AIDEN_PROMPT_ENV names that are set.
#
# Arguments: the style at startup, how many columns its prompt leaves blank
# for the terminal (AIDEN_PROMPT_COLUMNS), the names of the environment
# variables to report, colon-separated (AIDEN_PROMPT_ENV), and the file with
# the style to draw now (AIDEN_PROMPT_FILE).

param([string] $Style, [string] $Columns, [string] $Names, [string] $File)

# Whatever strict mode the profile chose is not this file's.
Set-StrictMode -Off

$blank = 0
if (-not [int]::TryParse($Columns, [ref] $blank) -or $blank -lt 0) { $blank = $null }

# The effective uid, 0 for root. Windows has none: an elevated administrator
# counts as root, anyone else as unknown. Elsewhere `id -u` tells, asked once
# (.NET has no getuid) and not as a native command, which would set
# $LASTEXITCODE.
$uid = $null
if ([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) {
	try {
		$identity = [System.Security.Principal.WindowsIdentity]::GetCurrent()
		$principal = [System.Security.Principal.WindowsPrincipal] $identity
		if ($principal.IsInRole([System.Security.Principal.WindowsBuiltInRole]::Administrator)) { $uid = 0 }
	} catch {}
} else {
	$process = $null
	try {
		$info = [System.Diagnostics.ProcessStartInfo]::new('id', '-u')
		$info.UseShellExecute = $false
		# All three streams its own: it leaves the terminal alone.
		$info.RedirectStandardInput = $true
		$info.RedirectStandardOutput = $true
		$info.RedirectStandardError = $true
		$process = [System.Diagnostics.Process]::Start($info)
		$process.StandardInput.Close()
		$out = $process.StandardOutput.ReadToEnd()
		$process.WaitForExit()
		$value = [uint32] 0
		if ($process.ExitCode -eq 0 -and [uint32]::TryParse($out.Trim(), [ref] $value)) { $uid = $value }
	} catch {
	} finally {
		if ($process) { $process.Dispose() }
	}
}

# PSReadLine's options, which each prompt sets for its own (see __npp_state).
$options = $null
if ($global:__ksi.readline) {
	try { $options = Get-PSReadLineOption } catch {}
}

$global:__npp = @{
	# The style and columns at startup, and the control file with what to
	# draw now: its last text, and the style and columns it says ($null when
	# malformed).
	start   = @($Style, $blank)
	file    = $File
	text    = $null
	read    = $null
	# The columns this prompt leaves blank for the terminal; $null when the
	# profile's prompt draws it.
	blank   = $null
	# The profile's PSReadLine options that a Aiden-drawn prompt overrides.
	extra   = $null
	prompt  = $null
	uid     = $uid
	names   = @($Names.Split([char[]] ':', [System.StringSplitOptions]::RemoveEmptyEntries))
	options = $options
	special = [regex] '[\x00-\x1f"\\]'
	escape  = [System.Text.RegularExpressions.MatchEvaluator] { param($m) '\u{0:x4}' -f [int] $m.Value[0] }
}

# The `s` message with the state of a new prompt: `ran` tells whether a
# command line ran since the last prompt, which `entry` (its history entry)
# describes.
function global:__npp_state([bool] $ran, $entry) {
	Set-StrictMode -Off
	$n = $global:__npp
	# Whatever fails here is not the user's to see in $Error.
	$failure = $global:Error[0]
	# Who draws this prompt: the terminal, in a preset, over blank columns;
	# the profile's prompt in `imported`.
	$style, $columns = $n.start
	if ($n.file -and [System.IO.File]::Exists($n.file)) {
		$text = $null
		try { $text = [System.IO.File]::ReadAllText($n.file) } catch {}
		if ($null -ne $text -and $text -cne $n.text) {
			$n.text = $text
			$n.read = $null
			$fields = $text.Split("`n")[0].TrimEnd("`r").Split("`t")
			$value = 0
			if ($fields[0] -eq 'imported') {
				$n.read = @('imported', $null)
			} elseif ($fields[0] -and $fields.Count -ge 2 -and [int]::TryParse($fields[1], [ref] $value) -and
				$value -ge 0) {
				$n.read = @($fields[0], $value)
			}
		}
		if ($null -ne $text -and $n.read) { $style, $columns = $n.read }
	}
	$n.blank = $null
	if ($style -ne 'imported' -and $null -ne $columns) { $n.blank = ' ' * $columns }
	if ($n.options) {
		try {
			if ($null -ne $n.blank) {
				# PSReadLine redraws a prompt from as many lines above its own as
				# a profile's prompt had (this one has none), and on a parse error
				# repaints in red the text it was told ends the prompt, over the
				# columns the terminal draws in. The profile's values come back
				# with its prompt.
				if ($n.options.ExtraPromptLineCount -ne 0) {
					$n.extra = $n.options.ExtraPromptLineCount
					$n.options.ExtraPromptLineCount = 0
				}
				if ($n.options.PromptText) {
					$n.prompt = $n.options.PromptText
					$n.options.PromptText = ''
				}
			} else {
				if ($null -ne $n.extra) { $n.options.ExtraPromptLineCount = $n.extra }
				if ($null -ne $n.prompt) { $n.options.PromptText = $n.prompt }
				$n.extra = $null
				$n.prompt = $null
			}
		} catch {}
	}
	$json = '{"status":' + $global:__ksi.status
	if ($ran) {
		$ms = [long] [System.Math]::Max(0, ($entry.EndExecutionTime - $entry.StartExecutionTime).TotalMilliseconds)
		$json += ',"duration_ms":' + $ms
	}
	# Jobs that run, but not the event subscriptions (Register-EngineEvent's
	# -Action, which profiles use), which run from their first event on.
	$jobs = 0
	foreach ($job in Get-Job -State Running -ErrorAction Ignore) {
		if ($job -isnot [System.Management.Automation.PSEventJob]) { $jobs++ }
	}
	$json += ',"jobs":' + $jobs
	if ($null -ne $n.uid) { $json += ',"uid":' + $n.uid }
	$vars = foreach ($name in $n.names) {
		$value = [System.Environment]::GetEnvironmentVariable($name)
		# Windows sets no HOME: PowerShell's own is the user's profile.
		if ($null -eq $value -and $name -eq 'HOME' -and $HOME) { $value = $HOME }
		if ($null -ne $value) { (__npp_str $name) + ':' + (__npp_str $value) }
	}
	$json += ',"env":{' + ($vars -join ',') + '}}'
	while ($global:Error.Count -and -not [object]::ReferenceEquals($global:Error[0], $failure)) {
		$global:Error.RemoveAt(0)
	}
	"$([char]27)_npp;s;$json$([char]27)\"
}

# `text` as a JSON string.
function global:__npp_str([string] $text) {
	'"' + $global:__npp.special.Replace($text, $global:__npp.escape) + '"'
}
