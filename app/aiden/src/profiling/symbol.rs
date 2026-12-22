//! Symbol names: Rust demangling, compact display names and the blocking
//! waits a parked thread is caught in.

use std::borrow::Cow;

/// `raw` as a person reads it: Rust symbols demangled, without their hash.
///
/// Legacy `_ZN…E` and v0 `_R…` names, with or without Mach-O's extra
/// underscore and `.llvm.…` suffixes, are demangled; a hash a tool's own
/// demangler left (`aiden::main::h0123456789abcdef`) is dropped. Anything
/// else comes back as it is.
///
/// ```
/// use aiden::profiling::demangle;
///
/// assert_eq!(demangle("_RNvCsii7vCWDu1Iz_4tern4main"), "aiden::main");
/// assert_eq!(demangle("_ZN4tern4main17h0123456789abcdefE"), "aiden::main");
/// assert_eq!(demangle("-[NSApplication run]"), "-[NSApplication run]");
/// ```
pub fn demangle(raw: &str) -> Cow<'_, str> {
	if let Ok(symbol) = rustc_demangle::try_demangle(raw) {
		return Cow::Owned(format!("{symbol:#}"));
	}
	Cow::Borrowed(without_hash(raw))
}

/// `name` without a trailing legacy Rust hash segment (`::h` and 16 hex
/// digits).
fn without_hash(name: &str) -> &str {
	let Some(at) = name.len().checked_sub(19) else {
		return name;
	};
	let Some(tail) = name.get(at..) else {
		return name;
	};
	match tail.strip_prefix("::h") {
		Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => &name[..at],
		_ => name,
	}
}

/// `name` with generic arguments elided (`Vec<…>::push`), for labels.
///
/// Qualified paths (`<T as Trait>::f`) keep their brackets; their own
/// generics go. A name whose brackets don't pair up (C++ operators) comes
/// back whole.
///
/// ```
/// use aiden::profiling::short;
///
/// assert_eq!(short("alloc::vec::Vec<u8, alloc::alloc::Global>::push"), "alloc::vec::Vec<…>::push");
/// assert_eq!(
/// 	short("<std::sync::Mutex<T> as core::fmt::Debug>::fmt"),
/// 	"<std::sync::Mutex<…> as core::fmt::Debug>::fmt"
/// );
/// assert_eq!(short("operator<<"), "operator<<");
/// ```
pub fn short(name: &str) -> Cow<'_, str> {
	if !name.contains('<') {
		return Cow::Borrowed(name);
	}
	let mut out = String::with_capacity(name.len());
	// Per open bracket: whether it is elided.
	let mut open: Vec<bool> = Vec::new();
	let mut prev = ' ';
	for c in name.chars() {
		let eliding = open.iter().any(|&e| e);
		match c {
			'<' => {
				// After a name it opens generic arguments; elsewhere a
				// qualified path.
				let generic = prev.is_alphanumeric() || prev == '_' || prev == '>';
				if !eliding {
					out.push('<');
					if generic {
						out.push('…');
					}
				}
				open.push(generic);
			},
			'>' if prev == '-' => {
				if !eliding {
					out.push('>');
				}
			},
			'>' => {
				let Some(was) = open.pop() else {
					return Cow::Borrowed(name);
				};
				if !open.iter().any(|&e| e) || (!was && !eliding) {
					out.push('>');
				}
			},
			_ if !eliding => out.push(c),
			_ => {},
		}
		prev = c;
	}
	if open.is_empty() {
		Cow::Owned(out)
	} else {
		Cow::Borrowed(name)
	}
}

/// `name` with each path cut to its last module, for labels.
///
/// `aiden::view::stage::sync` reads `stage::sync`,
/// `<aiden_ui::tree::Document>::flush` reads `<tree::Document>::flush`.
/// Type and namespace segments (capitalized, as C++ classes are) stay.
///
/// ```
/// use aiden::profiling::compact;
///
/// assert_eq!(compact("aiden::view::stage::sync"), "stage::sync");
/// assert_eq!(
/// 	compact("<flate2::zlib::write::ZlibEncoder<…> as std::io::Write>::write"),
/// 	"<write::ZlibEncoder<…> as io::Write>::write"
/// );
/// assert_eq!(compact("CA::Transaction::commit()"), "CA::Transaction::commit()");
/// ```
pub fn compact(name: &str) -> Cow<'_, str> {
	let ident = |c: char| c.is_alphanumeric() || c == '_';
	let module = |seg: &str| {
		!seg.is_empty()
			&& seg
				.chars()
				.all(|c| c.is_lowercase() || c.is_ascii_digit() || c == '_')
	};
	let mut out = String::with_capacity(name.len());
	let mut rest = name;
	let mut changed = false;
	let mut prev: Option<char> = None;
	while let Some(c) = rest.chars().next() {
		if !ident(c) || prev.is_some_and(ident) {
			out.push(c);
			prev = Some(c);
			rest = &rest[c.len_utf8()..];
			continue;
		}
		// A path from here: its segments while each is followed by `::`.
		let mut segs: Vec<&str> = Vec::new();
		let mut at = rest;
		loop {
			let len = at.find(|c: char| !ident(c)).unwrap_or(at.len());
			match at[len..].strip_prefix("::") {
				Some(after) if len > 0 => {
					segs.push(&at[..len]);
					at = after;
				},
				_ => break,
			}
		}
		let modules = segs.iter().take_while(|s| module(s)).count();
		let drop = modules.saturating_sub(1);
		changed |= drop > 0;
		for seg in &segs[drop..] {
			out.push_str(seg);
			out.push_str("::");
		}
		prev = Some(':');
		rest = at;
		if segs.is_empty() {
			// Not a path: the identifier as it is.
			let len = rest.find(|c: char| !ident(c)).unwrap_or(rest.len());
			out.push_str(&rest[..len]);
			prev = rest[..len].chars().last();
			rest = &rest[len..];
		}
	}
	if changed {
		Cow::Owned(out)
	} else {
		Cow::Borrowed(name)
	}
}

/// Whether a stack ending in `name` caught its thread parked in a blocking
/// wait (a Mach message, a workqueue, a condition variable, a poll, a
/// sleep): the leaves of idle threads on macOS, Linux and Windows.
///
/// ```
/// use aiden::profiling::is_idle;
///
/// assert!(is_idle("mach_msg2_trap"));
/// assert!(is_idle("__psynch_cvwait"));
/// assert!(is_idle("ZwWaitForSingleObject"));
/// assert!(!is_idle("aiden::view::render"));
/// ```
pub fn is_idle(name: &str) -> bool {
	const WAITS: &[&str] = &[
		// macOS: Mach traps and BSD waits.
		"mach_msg_trap",
		"mach_msg2_trap",
		"mach_wait_until",
		"semaphore_wait_trap",
		"semaphore_timedwait_trap",
		"workq_kernreturn",
		"psynch_cvwait",
		"psynch_mutexwait",
		"psynch_rw_rdlock",
		"psynch_rw_wrlock",
		"ulock_wait",
		"ulock_wait2",
		"semwait_signal",
		"semwait_signal_nocancel",
		"kevent",
		"kevent64",
		"kevent_id",
		"kevent_qos",
		"select",
		"select_nocancel",
		"pselect",
		"poll",
		"poll_nocancel",
		"sigsuspend",
		"sigsuspend_nocancel",
		"wait4",
		"wait4_nocancel",
		"accept",
		"recvfrom",
		"recvfrom_nocancel",
		"recvmsg",
		"read",
		"read_nocancel",
		"waitid",
		"waitpid",
		"start_wqthread",
		// Linux: glibc's blocking calls.
		"epoll_wait",
		"epoll_pwait",
		"epoll_pwait2",
		"ppoll",
		"nanosleep",
		"clock_nanosleep",
		"futex_wait",
		"futex_abstimed_wait_common",
		"futex_abstimed_wait_common64",
		"pthread_cond_wait",
		"pthread_cond_timedwait",
		"lll_lock_wait",
		"lll_lock_wait_private",
		// Windows: ntdll's waits (`Zw` spellings are folded into `Nt`).
		"NtWaitForSingleObject",
		"NtWaitForMultipleObjects",
		"NtWaitForAlertByThreadId",
		"NtWaitForKeyedEvent",
		"NtWaitForWorkViaWorkerFactory",
		"NtRemoveIoCompletion",
		"NtRemoveIoCompletionEx",
		"NtDelayExecution",
		"NtSignalAndWaitForSingleObject",
		"NtUserMsgWaitForMultipleObjectsEx",
		"NtUserGetMessage",
		"NtUserWaitMessage",
	];
	let mut bare = name.trim_start_matches('_');
	for prefix in ["GI_", "libc_"] {
		if let Some(rest) = bare.strip_prefix(prefix) {
			bare = rest.trim_start_matches('_');
		}
	}
	let folded;
	if let Some(rest) = bare.strip_prefix("Zw") {
		folded = format!("Nt{rest}");
		bare = &folded;
	}
	WAITS.contains(&bare)
}
