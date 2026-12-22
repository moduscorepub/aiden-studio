//! Helper programs run with a deadline and an output cap: the `tailscale`
//! CLI, `git` and `gh`, another program's `--version`.
//!
//! A program that runs
//! late or writes too much is killed; either way it is reaped before
//! [`output`] returns.
//! One that fails says so with the start of what it wrote to standard
//! error ([`head`]).
//! Child pipes and exit notifications share the user-QoS I/O runtime;
//! callers wait synchronously for its result, never on that runtime's thread.

use std::{
	process::{Command, Stdio},
	time::{Duration, Instant},
};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Why [`output`] has no output.
#[derive(Debug, PartialEq, Eq)]
pub enum Bounded {
	/// The program does not exist.
	NotFound,
	/// It failed (its exit status and the [`head`] of its standard error),
	/// ran late or wrote too much.
	Failed(String),
}

/// How much of a program's standard error is kept, for [`Bounded::Failed`].
const ERROR_HEAD: u64 = 4 << 10;
/// How many characters of a program's output [`head`] shows.
const HEAD_CHARS: usize = 200;
/// How long a failed program's standard error may stay open after it exited
/// (a child of its own holding it).
const ERROR_GRACE: Duration = Duration::from_millis(200);

/// The start of a program's output `out` for a message: its first
/// [`HEAD_CHARS`] characters, trimmed and quoted, control characters
/// escaped (`"usage: …"`; `""` when empty).
pub fn head(out: &[u8]) -> String {
	let text = String::from_utf8_lossy(out);
	let text = text.trim();
	match text.char_indices().nth(HEAD_CHARS) {
		Some((cut, _)) => format!("{:?}…", &text[..cut]),
		None => format!("{text:?}"),
	}
}

/// The standard output of `command` if it exits successfully by
/// `deadline` having written at most `limit` bytes; otherwise it is
/// killed.
///
/// `input` is written to its standard input, which is then
/// closed; with `None` the input is null. Either way the child is reaped
/// before this returns.
pub fn output(
	command: Command,
	input: Option<&[u8]>,
	deadline: Instant,
	limit: usize,
) -> Result<Vec<u8>, Bounded> {
	let input = input.map(<[u8]>::to_vec);
	let (tx, rx) = flume::bounded(1);
	crate::io(aiden_thread::Qos::User).spawn(async move {
		let result = run(command, input, deadline, limit).await;
		let _ = tx.send(result);
	});
	rx.recv()
		.unwrap_or_else(|_| Err(Bounded::Failed("timed out".to_owned())))
}

/// Drive the child and its pipes without blocking the shared I/O thread.
async fn run(
	command: Command,
	input: Option<Vec<u8>>,
	deadline: Instant,
	limit: usize,
) -> Result<Vec<u8>, Bounded> {
	let failed = |why: &str| Bounded::Failed(why.to_owned());
	let stdin = if input.is_some() {
		Stdio::piped()
	} else {
		Stdio::null()
	};
	let mut command = tokio::process::Command::from(command);
	let mut child = match command
		.stdin(stdin)
		.stdout(Stdio::piped())
		.stderr(Stdio::piped())
		.spawn()
	{
		Ok(child) => child,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Err(Bounded::NotFound),
		Err(error) => return Err(Bounded::Failed(error.to_string())),
	};
	let Some(stdout) = child.stdout.take() else {
		let _ = child.kill().await;
		let _ = child.wait().await;
		return Err(failed("no output pipe"));
	};
	let stderr = child.stderr.take();
	let stdin = child.stdin.take();
	// Keep the head, but drain the rest so a full error pipe cannot stall the
	// child.
	let errors = async move {
		let mut head = Vec::new();
		if let Some(mut stderr) = stderr {
			let _ = (&mut stderr).take(ERROR_HEAD).read_to_end(&mut head).await;
			let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
		}
		head
	};
	// Input must progress alongside output: a child may answer before reading it
	// all.
	let writer = async move {
		if let (Some(input), Some(mut stdin)) = (input, stdin) {
			let _ = stdin.write_all(&input).await;
			let _ = stdin.flush().await;
		}
	};
	tokio::pin!(errors, writer);
	let mut said = None;
	let mut written = false;
	let result = {
		let operation = async {
			let mut out = Vec::new();
			let take = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
			stdout
				.take(take)
				.read_to_end(&mut out)
				.await
				.map_err(|error| Bounded::Failed(error.to_string()))?;
			if out.len() > limit {
				return Err(failed("too much output"));
			}
			let status = child.wait().await.map_err(|_| failed("timed out"))?;
			Ok((out, status))
		};
		let operation = tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), operation);
		tokio::pin!(operation);
		loop {
			tokio::select! {
				result = &mut operation => break result.unwrap_or_else(|_| Err(failed("timed out"))),
				head = &mut errors, if said.is_none() => said = Some(head),
				() = &mut writer, if !written => written = true,
			}
		}
	};
	let (out, status) = match result {
		Ok(result) => result,
		Err(error) => {
			let _ = child.kill().await;
			let _ = child.wait().await;
			return Err(error);
		},
	};
	if status.success() {
		return Ok(out);
	}
	let said = match said {
		Some(head) => Some(head),
		None => tokio::time::timeout(ERROR_GRACE, &mut errors).await.ok(),
	}
	.filter(|said| !said.trim_ascii().is_empty());
	Err(Bounded::Failed(match said {
		Some(said) => format!("{status}: {}", head(&said)),
		None => status.to_string(),
	}))
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A hang guard: a tighter deadline would trip on a loaded run.
	#[cfg(unix)]
	const TIMEOUT: Duration = Duration::from_secs(10);
	#[cfg(unix)]
	const LIMIT: usize = 4 << 20;

	#[cfg(unix)]
	fn sh(script: &str) -> Command {
		let mut command = Command::new("/bin/sh");
		command.args(["-c", script]);
		command
	}

	#[test]
	#[cfg(unix)]
	fn helper_programs_are_killed_when_late_or_flooding() {
		let start = Instant::now();
		assert_eq!(output(sh("echo hi"), None, start + TIMEOUT, LIMIT), Ok(b"hi\n".to_vec()));
		assert_eq!(
			output(sh("exit 3"), None, start + TIMEOUT, LIMIT),
			Err(Bounded::Failed(String::from("exit status: 3")))
		);
		assert_eq!(
			output(Command::new("/no/such/tailscale"), None, start + TIMEOUT, LIMIT),
			Err(Bounded::NotFound)
		);
		// One that never exits: late.
		let deadline = Instant::now() + Duration::from_millis(300);
		let late = output(sh("exec sleep 60"), None, deadline, LIMIT);
		assert_eq!(late, Err(Bounded::Failed(String::from("timed out"))));
		// One that floods its output: stopped at the cap, killed and reaped.
		let pid_file = tempfile::NamedTempFile::new().expect("tmp");
		let script = format!("echo $$ > {}; exec yes", pid_file.path().display());
		assert_eq!(
			output(sh(&script), None, Instant::now() + Duration::from_secs(20), LIMIT),
			Err(Bounded::Failed(String::from("too much output")))
		);
		let pid: u32 = std::fs::read_to_string(pid_file.path())
			.expect("pid")
			.trim()
			.parse()
			.expect("a pid");
		// SAFETY: signal 0 only asks whether `pid` names a process.
		let alive = unsafe { libc::kill(pid.cast_signed(), 0) } == 0;
		assert!(!alive, "the child is gone (killed and reaped)");
	}

	#[test]
	fn heads_are_trimmed_quoted_and_cut() {
		assert_eq!(head(b"  usage: x\n"), r#""usage: x""#);
		assert_eq!(head(b""), r#""""#);
		let long = "é".repeat(HEAD_CHARS + 5);
		assert_eq!(head(long.as_bytes()), format!("\"{}\"…", "é".repeat(HEAD_CHARS)));
	}

	#[test]
	#[cfg(unix)]
	fn input_reaches_the_program_and_its_end_is_seen() {
		let big = vec![b'x'; 256 << 10];
		let out = output(sh("wc -c"), Some(&big), Instant::now() + TIMEOUT, LIMIT).expect("wc");
		assert_eq!(String::from_utf8_lossy(&out).trim(), "262144");
		assert_eq!(
			output(sh("cat"), Some(b""), Instant::now() + TIMEOUT, LIMIT),
			Ok(Vec::new()),
			"empty input still closes stdin"
		);
	}
}
