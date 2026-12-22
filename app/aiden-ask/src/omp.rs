//! The omp child: `omp --mode rpc`, one JSON object per line each way.
//!
//! A reader thread parses stdout into [`Said::Frame`]s, calling the wake
//! after each, and reports [`Said::Ended`] once stdout closes, with the first
//! line omp left on stderr. Dropping the handle kills omp: an exchange the
//! user left has nothing to keep (`--no-session`).

use std::{
	collections::VecDeque,
	io::{self, BufRead as _, BufReader, Write as _},
	process::{Child, ChildStdin, Command, Stdio},
};

use serde_json::Value;
use aiden_thread::{Builder, Qos};

/// The stderr lines kept to say why omp ended.
const STDERR_LINES: usize = 20;

/// What omp said.
#[derive(Debug)]
pub enum Said {
	/// A frame from stdout.
	Frame(Value),
	/// It ended (or its output did), and why.
	Ended(String),
}

/// A running `omp --mode rpc`.
pub struct Omp {
	/// The process, killed on drop.
	child: Child,
	/// Its input; `None` once a write failed (the reader reports the end).
	stdin: Option<ChildStdin>,
	/// What it said, in order.
	said:  flume::Receiver<Said>,
}

impl Omp {
	/// Starts `command` with `args`; `wake` runs on the reader thread after
	/// each thing omp says.
	///
	/// # Errors
	/// omp could not start, or its reader threads could not.
	pub fn start(
		mut command: Command,
		args: &[String],
		wake: impl Fn() + Send + 'static,
	) -> io::Result<Self> {
		command
			.args(args)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());
		let mut child = command.spawn()?;
		let (Some(stdin), Some(stdout), Some(stderr)) =
			(child.stdin.take(), child.stdout.take(), child.stderr.take())
		else {
			let _ = child.kill();
			let _ = child.wait();
			return Err(io::Error::other(aiden_i18n::tr!("error.missing_pipes").into_owned()));
		};
		let (said_tx, said) = flume::unbounded();
		let (left_tx, left) = flume::bounded::<VecDeque<String>>(1);
		Builder::new("ask-omp-stderr", Qos::Utility).spawn(move || {
			let mut kept = VecDeque::with_capacity(STDERR_LINES);
			for line in BufReader::new(stderr).lines() {
				let Ok(line) = line else { break };
				if kept.len() == STDERR_LINES {
					kept.pop_front();
				}
				kept.push_back(line);
			}
			let _ = left_tx.send(kept);
		})?;
		Builder::new("ask-omp", Qos::User).spawn(move || {
			for line in BufReader::new(stdout).lines() {
				let Ok(line) = line else { break };
				if let Ok(frame) = serde_json::from_str::<Value>(&line) {
					let _ = said_tx.send(Said::Frame(frame));
					wake();
				} else {
					tracing::warn!(bytes = line.len(), "omp printed a line that is not JSON");
				}
			}
			let left = left.recv().unwrap_or_default();
			let _ = said_tx.send(Said::Ended(reason(&left)));
			wake();
		})?;
		Ok(Self { child, stdin: Some(stdin), said })
	}

	/// Writes `frame` to omp's stdin.
	pub fn send(&mut self, frame: &Value) {
		let Some(stdin) = &mut self.stdin else {
			return;
		};
		let mut line = frame.to_string();
		line.push('\n');
		if stdin
			.write_all(line.as_bytes())
			.and_then(|()| stdin.flush())
			.is_err()
		{
			self.stdin = None;
		}
	}

	/// What omp said, in order.
	pub const fn said(&self) -> &flume::Receiver<Said> {
		&self.said
	}
}

impl Drop for Omp {
	fn drop(&mut self) {
		self.stdin = None;
		let _ = self.child.kill();
		let _ = self.child.wait();
	}
}

/// Why omp's output ended, from the last lines of its stderr: the first one
/// that says something.
fn reason(left: &VecDeque<String>) -> String {
	left
		.iter()
		.map(|line| line.trim())
		.find(|line| !line.is_empty())
		.map_or_else(
			|| String::from(aiden_i18n::tr!("error.stopped")),
			|line| {
				aiden_i18n::tr!(
					"error.stop_detail",
					error = line.strip_prefix("Error: ").unwrap_or(line)
				)
			},
		)
}
