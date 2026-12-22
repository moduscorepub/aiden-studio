//! Running scenario files against a session.

use super::*;

/// Runs one scenario file on fresh documents of `session`, in the `dark`
/// appearance, writing shots to `out_dir` with `suffix` after their names.
/// Returns the shot names.
///
/// Like the harness, leading `size` commands pick the initial viewport so the
/// page boots at that size. App commands the app does not implement yet are
/// reported and skipped; every other failure stops the run.
///
/// # Errors
/// The file cannot be read or parsed, the app does not boot, or a step
/// failed.
pub fn run_file<A: Harness>(
	session: &mut Session<A>,
	path: &Path,
	out_dir: PathBuf,
	sizing: SizeOverride,
	dark: bool,
	suffix: &'static str,
) -> Result<Vec<String>, RunError> {
	run_file_observed(session, path, out_dir, sizing, dark, suffix, &mut |_, _| {})
}

/// [`run_file`], calling `seen` with the session and the shot name after
/// every `shot` step and once more (with `"end"`) when the scenario is over.
/// The session's prelude ([`Session::set_prelude`]) plays before the
/// scenario's own steps.
pub fn run_file_observed<A: Harness>(
	session: &mut Session<A>,
	path: &Path,
	out_dir: PathBuf,
	sizing: SizeOverride,
	dark: bool,
	suffix: &'static str,
	seen: &mut dyn FnMut(&mut Session<A>, &str),
) -> Result<Vec<String>, RunError> {
	let file = path.display().to_string();
	let _span = tracing::debug_span!("scenario", file = %file).entered();
	let source = fs::read_to_string(path)
		.map_err(|source| RunError::Read { path: path.to_owned(), source })?;
	let steps = scenario::parse::<A::World>(&session.commands, &source, &file)?;
	tracing::debug!(steps = steps.len(), "running a scenario");
	let name = path
		.file_stem()
		.map_or_else(|| "scenario".to_owned(), |s| s.to_string_lossy().into_owned());

	let mut viewport = Viewport::of(&A::window(), 2.0);
	if let Some(scale) = sizing.scale {
		viewport.scale = scale;
	}
	let mut first = 0;
	while let Some(Step { cmd: Command::Op(Op::Size { w, h, scale }), .. }) = steps.get(first) {
		[viewport.width, viewport.height] = [*w, *h];
		if let Some(s) = scale {
			viewport.scale = *s;
		}
		first += 1;
	}
	if let Some(size) = sizing.size {
		[viewport.width, viewport.height] = [size.w, size.h];
	}

	outln!(
		"{}",
		aiden_i18n::tr!(
			"session.run_viewport",
			name = &name,
			suffix = suffix,
			width = viewport.width.to_string(),
			height = viewport.height.to_string(),
			scale = viewport.scale.to_string(),
		),
	);
	let step_err = |step: &Step<A::World>, message: String| RunError::Step {
		file: file.clone(),
		line: step.line,
		src: step.src.clone(),
		message,
	};
	session
		.open(&name, out_dir, viewport, dark, suffix)
		.map_err(|message| RunError::Step {
			file: file.clone(),
			line: 0,
			src: String::new(),
			message,
		})?;
	session.reload_sheets();
	let prelude = std::mem::take(&mut session.scene.prelude);
	let mut failed = None;
	for step in &prelude {
		match session.exec(&step.cmd) {
			Ok(_) | Err(ExecError::Unsupported(_)) => {},
			Err(ExecError::Failed(message)) => {
				failed = Some(RunError::Step {
					file: String::from("prelude"),
					line: step.line,
					src: step.src.clone(),
					message,
				});
				break;
			},
			Err(ExecError::Stop(_)) => break,
		}
	}
	session.scene.prelude = prelude;
	if let Some(err) = failed {
		return Err(err);
	}
	let mut shots = Vec::new();
	for step in &steps[first..] {
		let _step = tracing::trace_span!("step", line = step.line).entered();
		match session.exec(&step.cmd) {
			Ok(_) => {},
			Err(ExecError::Unsupported(what)) => {
				errln!(
					"{}",
					aiden_i18n::tr!(
						"session.step_skipped",
						file = &file,
						line = step.line,
						command = step.cmd.to_string(),
						what = what,
					),
				);
			},
			Err(ExecError::Failed(message)) => return Err(step_err(step, message)),
			Err(ExecError::Stop(reason)) => {
				errln!(
					"{}",
					aiden_i18n::tr!(
						"session.step_stopped",
						file = &file,
						line = step.line,
						reason = reason,
					),
				);
				break;
			},
		}
		if let Command::Op(Op::Shot(shot) | Op::Compare { name: shot, .. }) = &step.cmd {
			seen(session, shot);
			shots.push(format!("{shot}{suffix}"));
		}
	}
	if let Some(Err(message)) = session.stop_recording() {
		let src = String::from("record stop");
		return Err(RunError::Step {
			file,
			line: steps.last().map_or_default(|s| s.line),
			src,
			message,
		});
	}
	seen(session, "end");
	Ok(shots)
}
