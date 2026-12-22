//! The native prompt in bash, fish, nushell and PowerShell: each shell, started
//! on a pseudoterminal with the native prompt in a preset, draws the preset's
//! bar from its first prompt on, whatever prompt its startup files set. Shells
//! that aren't installed are skipped. (zsh's are unit tests in `pty`.) Every
//! integrated shell, zsh too, also keeps the directories the terminal names
//! first on `PATH` ([`path_first`]).

#![cfg(unix)]

mod bash;
mod fish;
mod nu;
mod path_first;
mod pwsh;
mod support;
