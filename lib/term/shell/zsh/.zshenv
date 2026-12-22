# Sourced by zsh as $ZDOTDIR/.zshenv when the terminal installed its shell
# integration. Puts the user's own ZDOTDIR back, reads the startup file zsh
# would otherwise have read, and then turns the integration on.

# Aliases can be in effect here, so everything is quoted.
if [[ -n "${KITTY_ORIG_ZDOTDIR+x}" ]]; then
	'builtin' 'export' ZDOTDIR="$KITTY_ORIG_ZDOTDIR"
	'builtin' 'unset' 'KITTY_ORIG_ZDOTDIR'
else
	'builtin' 'unset' 'ZDOTDIR'
fi

{
	# zsh treats an empty ZDOTDIR as "/", and so do we. The `~` stays outside
	# the quotes: quoted, it is not expanded and names no file.
	'builtin' 'typeset' _ksi_zshenv=${ZDOTDIR-~}"/.zshenv"
	[[ ! -r "$_ksi_zshenv" ]] || 'builtin' 'source' '--' "$_ksi_zshenv"
} always {
	if [[ -o interactive && -n "${KITTY_SHELL_INTEGRATION-}" ]]; then
		# `${(%):-%x}` is this file; take its directory.
		'builtin' 'typeset' _ksi_dir="${${(%):-%x}:A:h}"
		[[ ! -r "$_ksi_dir/kitty-integration" ]] ||
			'builtin' 'source' '--' "$_ksi_dir/kitty-integration"
	fi
	'builtin' 'unset' '_ksi_zshenv' '_ksi_dir'
}
