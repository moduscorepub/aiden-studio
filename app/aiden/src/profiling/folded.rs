//! Folded stacks: one line per distinct call stack, its frames outermost
//! first joined by `;`, then a space and how many samples caught it (the
//! format of Brendan Gregg's `stackcollapse` scripts and inferno).
//!
//! Profiles recorded on Linux and Windows are written this way after a
//! header of `# key: value` lines that starts with `# aiden-profile`; under
//! that header the first frame of a line is its thread and a frame may name
//! its binary as `name (in module)`, as `sample` reports do:
//!
//! ```text
//! # aiden-profile
//! # process: aiden
//! # pid: 4242
//! # tool: perf
//! # interval-us: 1001
//! # duration-ms: 5000
//! main;_start (in aiden);aiden::main (in aiden);aiden::view::render (in aiden) 12
//! ```
//!
//! Folded files from other tools (no header) read as one thread named after
//! the file's process: every frame a function. [`super::Parser`] reads them a
//! line at a time, however their text arrives.

use std::{collections::HashMap, fmt::Write as _, io, path::Path};

use super::{Builder, Error, Meta, Profile};

/// The header's first line.
const MAGIC: &str = "# aiden-profile";

/// Folded stacks being gathered: identical stacks add up.
#[derive(Debug, Default)]
pub struct Folder {
	/// Weight by line (thread and frames, without the count).
	lines: HashMap<String, u64>,
}

impl Folder {
	/// No stacks yet.
	pub fn new() -> Self {
		Self::default()
	}

	/// Adds `weight` samples that caught `thread` in `frames` (each a name
	/// and its binary, outermost first).
	pub fn add<'a>(
		&mut self,
		thread: &str,
		frames: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
		weight: u64,
	) {
		let mut line = clean(thread);
		let mut any = false;
		for (name, module) in frames {
			any = true;
			line.push(';');
			line.push_str(&clean(name));
			if let Some(module) = module.filter(|m| !m.is_empty()) {
				let _ = write!(line, " (in {})", clean(module));
			}
		}
		if any && weight > 0 {
			*self.lines.entry(line).or_default() += weight;
		}
	}

	/// Whether nothing was added.
	pub fn is_empty(&self) -> bool {
		self.lines.is_empty()
	}

	/// The header for `meta` and the stacks, one per line in a stable
	/// order.
	pub fn text(&self, meta: &Meta) -> String {
		let mut text = String::from(MAGIC);
		text.push('\n');
		let _ = writeln!(text, "# process: {}", clean(&meta.process));
		let _ = writeln!(text, "# pid: {}", meta.pid);
		if let Some(path) = &meta.path {
			let _ = writeln!(text, "# path: {}", clean(path));
		}
		let _ = writeln!(text, "# tool: {}", clean(&meta.tool));
		let _ = writeln!(text, "# interval-us: {}", meta.interval_us);
		let _ = writeln!(text, "# duration-ms: {}", meta.duration_ms);
		if let Some(started) = &meta.started {
			let _ = writeln!(text, "# started: {}", clean(started));
		}
		let mut lines: Vec<(&String, &u64)> = self.lines.iter().collect();
		lines.sort();
		for (line, weight) in lines {
			let _ = writeln!(text, "{line} {weight}");
		}
		text
	}

	/// Writes [`Folder::text`] to `out`.
	///
	/// # Errors
	/// When `out` cannot be written.
	pub fn write(&self, out: &Path, meta: &Meta) -> io::Result<()> {
		std::fs::write(out, self.text(meta))
	}
}

/// `text` fit for a frame: no separators, no line breaks.
fn clean(text: &str) -> String {
	text
		.chars()
		.map(|c| match c {
			';' => ':',
			'\n' | '\r' | '\t' => ' ',
			c => c,
		})
		.collect()
}

/// Folded stacks, with or without Aiden's header, being read a line at a
/// time.
pub(super) struct Reader {
	/// Under Aiden's header: a line's first frame is its thread.
	ours:    bool,
	/// The profile so far.
	builder: Builder,
	/// Scratch for a stack's frames.
	calls:   Vec<u32>,
	/// The one thread of stacks without the header, once one was read.
	lone:    Option<u32>,
	/// Lines read so far.
	lines:   usize,
}

impl Reader {
	/// A reader past `blank` blank lines whose next line is `first`: Aiden's
	/// header when it is the text's very first line.
	pub(super) fn new(blank: usize, first: &str) -> Self {
		Self {
			ours:    blank == 0 && first.trim() == MAGIC,
			builder: Builder::new(Meta { tool: String::from("folded"), ..Meta::default() }),
			calls:   Vec::new(),
			lone:    None,
			lines:   blank,
		}
	}

	/// Reads the next line.
	///
	/// # Errors
	/// [`Error::Unreadable`] when it is not `frames count`.
	pub(super) fn line(&mut self, line: &str) -> Result<(), Error> {
		let Self { ours, builder, calls, lone, lines } = self;
		let n = *lines;
		*lines += 1;
		let line = line.trim_end();
		if line.is_empty() {
			return Ok(());
		}
		if let Some(rest) = line.strip_prefix('#') {
			if *ours && let Some((key, value)) = rest.split_once(':') {
				header(builder.meta_mut(), key.trim(), value.trim());
			}
			return Ok(());
		}
		let bad = || {
			Error::Unreadable(aiden_i18n::tr!(
				"cli.profiling_folded.line_is_not_folded_stacks",
				value_1 = aiden_i18n::Arg::display(&(n + 1)),
				line = aiden_i18n::Arg::display(&line),
			))
		};
		let (stack, weight) = line.rsplit_once(' ').ok_or_else(bad)?;
		let weight: u64 = weight.parse().map_err(|_| bad())?;
		let mut frames = stack.split(';');
		let thread = if *ours {
			let name = frames.next().unwrap_or_default();
			builder.thread(name)
		} else {
			*lone.get_or_insert_with(|| builder.thread("All threads"))
		};
		calls.clear();
		for frame in frames.filter(|f| !f.is_empty()) {
			let (name, module) = split_module(frame);
			calls.push(builder.frame(name, module));
		}
		builder.stack(thread, calls, weight);
		Ok(())
	}

	/// The profile read.
	pub(super) fn finish(self) -> Profile {
		self.builder.finish()
	}
}

/// Fills `meta` from header line `key: value`.
fn header(meta: &mut Meta, key: &str, value: &str) {
	match key {
		"process" => value.clone_into(&mut meta.process),
		"pid" => meta.pid = value.parse().unwrap_or_default(),
		"path" => meta.path = Some(value.to_owned()),
		"tool" => value.clone_into(&mut meta.tool),
		"interval-us" => meta.interval_us = value.parse().unwrap_or_default(),
		"duration-ms" => meta.duration_ms = value.parse().unwrap_or_default(),
		"started" => meta.started = Some(value.to_owned()),
		_ => {},
	}
}

/// A frame's name and binary: `name (in module)`, or the name alone.
pub(super) fn split_module(frame: &str) -> (&str, Option<&str>) {
	if let Some(inner) = frame.strip_suffix(')')
		&& let Some((name, module)) = inner.rsplit_once(" (in ")
	{
		return (name.trim_end(), Some(module));
	}
	(frame, None)
}
