# `ssh` for the nushell integration: carries the terminal's terminfo entry to
# the host (see ../ssh/ssh.sh). The terminal has nu read this file after
# aiden-integration.nu, on Unix and unless KITTY_SHELL_INTEGRATION has
# no-ssh, so it stands in for an `ssh` the user's own files define.

const __aiden_ssh_script = path self ../ssh/ssh.sh

def --wrapped ssh [...args] {
	if ($__aiden_ssh_script | path exists) {
		^sh $__aiden_ssh_script ...$args
	} else {
		^ssh ...$args
	}
}
