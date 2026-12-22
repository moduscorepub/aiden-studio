//! The Disassembler page: preferences for Aiden's binary analysis workspace
//! (`Settings › Disassembler`, [`DisasmSettings`]).

use aiden_disasm::BackendChoice;
#[cfg(native)]
use aiden_disasm::{BackendConfig, BackendId, BackendProbe};
use aiden_kit::prefs::{self as kit, section, segmented, switch, text};
#[cfg(native)]
use aiden_kit::prefs::{PrefsAction, row};
use aiden_ui::Document;
#[cfg(native)]
use aiden_ui::{NodeId, Tag};

use super::AidenPrefsModel;
use crate::settings::disasm::{DefaultDisasmView, DisasmSettings};

/// Builds the `Settings › Disassembler` preferences page.
pub fn build(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	general(doc, prefs, model);
	storage(doc, prefs, model);
	backends(doc, prefs, model);
	display(doc, prefs, model);
}

/// `settings` without text fields edited live while typing so keystrokes never
/// rebuild the page and drop focus.
pub fn discrete(settings: &DisasmSettings) -> DisasmSettings {
	DisasmSettings {
		ida_install_dir: String::new(),
		ida_python: String::new(),
		ghidra_install_dir: String::new(),
		binja_install_dir: String::new(),
		binja_python: String::new(),
		store_dir: String::new(),
		..settings.clone()
	}
}

/// General: opening behavior, backend selection, and live detected backends.
fn general(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, "General");
	switch(
		doc,
		prefs,
		model,
		sec,
		"Open executables in Disassembler workspace",
		"Open ELF, Mach-O, PE, WebAssembly binaries and .i64/.idb/.bndb databases in the \
		 Disassembler block. Quick preview stays on the metadata card.",
		|s| s.disasm.open_executables,
		|s, v| s.disasm.open_executables = v,
	);
	segmented(
		doc,
		prefs,
		model,
		sec,
		"Active backend",
		"Auto prefers IDA Pro when installed, then Ghidra. Binary Ninja is opt-in.",
		&[
			(BackendChoice::Auto, "Auto"),
			(BackendChoice::Ida, "IDA Pro"),
			(BackendChoice::Ghidra, "Ghidra"),
			(BackendChoice::Binja, "Binary Ninja"),
			(BackendChoice::StaticOnly, "Static"),
		],
		|s| s.disasm.backend,
		|s, v| s.disasm.backend = v,
	);

	#[cfg(native)]
	probe_rows(doc, prefs, model, sec);
}

/// Backend probe results kept on the prefs root, and the rows showing them:
/// page builds (a search builds every page) read these instead of probing
/// the filesystem, and a probe on a pool thread fills them in.
#[cfg(native)]
struct Probes {
	/// The sheet whose root holds this state.
	prefs:      kit::Prefs,
	/// Latest results and the config they were probed with.
	results:    Option<(BackendConfig, Vec<BackendProbe>)>,
	/// Whether `results` predate this opening of Settings (a backend may
	/// have been installed since).
	stale:      bool,
	/// Config of the probe in flight.
	running:    Option<BackendConfig>,
	/// Generation of the latest probe started; older ones' results are dropped.
	generation: u64,
	/// Rows built so far, patched in place as results arrive.
	rows:       Vec<ProbeRow>,
}

#[cfg(native)]
impl Probes {
	/// Whether a probe for `config` must start: no current results for it and
	/// none on the way.
	fn wants(&self, config: &BackendConfig) -> bool {
		let current = !self.stale && self.results.as_ref().is_some_and(|(c, _)| c == config);
		!current && self.running.as_ref() != Some(config)
	}
}

/// One backend's row on a built page.
#[cfg(native)]
struct ProbeRow {
	backend: BackendId,
	/// The `.pf-row` carrying the search text.
	line:    NodeId,
	/// Its help line under the title.
	hint:    Option<NodeId>,
	/// The status pill.
	pill:    NodeId,
}

/// What a backend's row says.
#[cfg(native)]
struct Status {
	hint: String,
	pill: String,
	/// Pill tone class; none is the neutral pill.
	tone: Option<&'static str>,
}

/// Every pill tone class.
#[cfg(native)]
const TONES: [&str; 3] = ["is-ok", "is-warn", "is-off"];

#[cfg(native)]
impl Status {
	/// Shown until the first probe answers.
	fn checking() -> Self {
		Self {
			hint: String::from("Looking for an installation"),
			pill: String::from("Checking…"),
			tone: None,
		}
	}

	fn of(probe: &BackendProbe) -> Self {
		let hint = if let Some(dir) = &probe.install_dir {
			format!("{} — {}", probe.detail, dir.display())
		} else {
			probe.detail.clone()
		};
		let (pill, tone) = if probe.available {
			let label = match &probe.version {
				Some(ver) if !ver.is_empty() => format!("Ready · {ver}"),
				_ => String::from("Ready"),
			};
			(label, "is-ok")
		} else if probe.provisionable {
			(String::from("Auto-provision"), "is-warn")
		} else {
			(String::from("Not found"), "is-off")
		};
		Self { hint, pill, tone: Some(tone) }
	}
}

/// The detected backends' rows, from cached results (a neutral checking
/// state until there are some); starts a probe when they are missing, stale
/// or for another config.
#[cfg(native)]
fn probe_rows(doc: &mut Document, prefs: kit::Prefs, model: &AidenPrefsModel, sec: NodeId) {
	let root = prefs.root();
	let config = model.settings.disasm.backend_config();
	if doc.state::<Probes>(root).is_none() {
		doc.set_state(root, Probes {
			prefs,
			results: None,
			stale: false,
			running: None,
			generation: 0,
			rows: Vec::new(),
		});
		doc.receive_action(root, closed);
	}
	let statuses = {
		let results = doc
			.state::<Probes>(root)
			.and_then(|p| p.results.as_ref())
			.filter(|(c, _)| *c == config)
			.map(|(_, r)| r.as_slice())
			.unwrap_or_default();
		BackendId::ALL.map(|b| {
			results
				.iter()
				.find(|p| p.backend == b)
				.map_or_else(Status::checking, Status::of)
		})
	};
	let mut built = Vec::with_capacity(statuses.len());
	for (backend, status) in BackendId::ALL.into_iter().zip(statuses) {
		let ctl = row(doc, prefs, sec, backend.label(), &status.hint);
		let pill = doc.create(Tag::Span);
		doc.append(ctl, pill);
		doc.add_class(pill, "da-probe-pill");
		paint(doc, pill, &status);
		let line = doc.parent(ctl).unwrap_or(ctl);
		let hint = doc.children(line).first().and_then(|&lbl| {
			doc.children(lbl)
				.iter()
				.copied()
				.find(|&n| doc.has_class(n, "h"))
		});
		built.push(ProbeRow { backend, line, hint, pill });
	}
	let Some(p) = doc.state_mut::<Probes>(root) else {
		return;
	};
	let mut rows = std::mem::take(&mut p.rows);
	rows.retain(|r| doc.contains(r.line));
	rows.extend(built);
	let Some(p) = doc.state_mut::<Probes>(root) else {
		return;
	};
	p.rows = rows;
	if p.wants(&config) {
		spawn(doc, root, config);
	}
}

/// Closing Settings makes the results stale: the next opening probes again.
#[cfg(native)]
fn closed(doc: &mut Document, root: NodeId, action: &PrefsAction) -> bool {
	if matches!(action, PrefsAction::Closed)
		&& let Some(p) = doc.state_mut::<Probes>(root)
	{
		p.stale = true;
		p.running = None;
	}
	false
}

/// Probes every backend for `config` on a pool thread; [`arrived`] takes the
/// results on the UI thread.
#[cfg(native)]
fn spawn(doc: &mut Document, root: NodeId, config: BackendConfig) {
	let Some(p) = doc.state_mut::<Probes>(root) else {
		return;
	};
	p.generation += 1;
	p.running = Some(config.clone());
	p.stale = false;
	let generation = p.generation;
	let (tx, rx) = flume::bounded::<(BackendConfig, Vec<BackendProbe>)>(1);
	let wake = doc.receive(root, rx, move |doc, (config, probes)| {
		arrived(doc, root, generation, config, probes);
	});
	aiden_thread::pool(aiden_thread::Qos::User).spawn(move || {
		let _span = tracing::debug_span!("disasm_probe").entered();
		let probes = aiden_disasm::supervisor::probe_all(&config);
		if tx.send((config, probes)).is_ok() {
			wake.wake();
		}
	});
}

/// Keeps the latest probe's results, patches the built rows in place and
/// hands the results to the app.
#[cfg(native)]
fn arrived(
	doc: &mut Document,
	root: NodeId,
	generation: u64,
	config: BackendConfig,
	probes: Vec<BackendProbe>,
) {
	let Some(p) = doc.state_mut::<Probes>(root) else {
		return;
	};
	if p.generation != generation {
		return;
	}
	p.running = None;
	let prefs = p.prefs;
	let mut rows = std::mem::take(&mut p.rows);
	p.results = Some((config, probes.clone()));
	rows.retain(|r| doc.contains(r.line));
	for r in &rows {
		if let Some(probe) = probes.iter().find(|p| p.backend == r.backend) {
			show(doc, r, &Status::of(probe));
		}
	}
	if let Some(p) = doc.state_mut::<Probes>(root) {
		p.rows = rows;
	}
	// The rows' search text changed: filter the results again.
	if prefs.is_open(doc) && !prefs.query(doc).is_empty() {
		kit::sync(doc, prefs);
	}
	crate::view::defer_tracked(doc, move |app| app.disasm.probes = probes);
}

/// Rewrites a built row for `status`, as [`row`] builds it.
#[cfg(native)]
fn show(doc: &mut Document, r: &ProbeRow, status: &Status) {
	let q = format!("{} {}", r.backend.label(), status.hint).to_lowercase();
	doc.set_attr(r.line, "data-q", q);
	if let Some(hint) = r.hint {
		doc.set_text(hint, &status.hint);
	}
	paint(doc, r.pill, status);
}

/// Sets a pill's text and tone.
#[cfg(native)]
fn paint(doc: &mut Document, pill: NodeId, status: &Status) {
	doc.set_text(pill, &status.pill);
	for tone in TONES {
		doc.toggle_class(pill, tone, status.tone == Some(tone));
	}
}

/// Storage: shared database store with `omp`/`pi` or custom store location.
fn storage(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, "Storage");
	switch(
		doc,
		prefs,
		model,
		sec,
		"Share database store with omp/pi (~/.omp/agent)",
		"Reuse .i64, Ghidra projects, and .bndb databases alongside coding agents. When off, stores \
		 databases inside Aiden's config directory.",
		|s| s.disasm.share_agent_store,
		|s, v| s.disasm.share_agent_store = v,
	);
	text(
		doc,
		prefs,
		model,
		sec,
		"Custom store directory",
		"Overrides the default database store location when set.",
		"~/.omp/agent (default)",
		|s| s.disasm.store_dir.clone(),
		|s, v| s.disasm.store_dir = v,
	);
}

/// Backends: explicit install directories and Python interpreters.
fn backends(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, "Backends");
	text(
		doc,
		prefs,
		model,
		sec,
		"IDA install directory",
		"Directory containing libidalib. Leave empty to auto-detect.",
		"Auto-detect",
		|s| s.disasm.ida_install_dir.clone(),
		|s, v| s.disasm.ida_install_dir = v,
	);
	text(
		doc,
		prefs,
		model,
		sec,
		"IDA Python",
		"Python interpreter with idapro and ida_domain installed. Leave empty to auto-detect.",
		"Auto-detect",
		|s| s.disasm.ida_python.clone(),
		|s, v| s.disasm.ida_python = v,
	);
	text(
		doc,
		prefs,
		model,
		sec,
		"Ghidra install directory",
		"Ghidra 12+ installation directory. Leave empty to auto-detect or provision.",
		"Auto-detect",
		|s| s.disasm.ghidra_install_dir.clone(),
		|s, v| s.disasm.ghidra_install_dir = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		"Auto-provision Ghidra 12 & JDK",
		"Automatically download and configure Ghidra 12, Temurin JDK, and PyGhidra when IDA Pro is \
		 unavailable.",
		|s| s.disasm.auto_provision_ghidra,
		|s, v| s.disasm.auto_provision_ghidra = v,
	);
	text(
		doc,
		prefs,
		model,
		sec,
		"Binary Ninja install directory",
		"Binary Ninja installation directory or .app bundle. Leave empty to auto-detect.",
		"Auto-detect",
		|s| s.disasm.binja_install_dir.clone(),
		|s, v| s.disasm.binja_install_dir = v,
	);
	text(
		doc,
		prefs,
		model,
		sec,
		"Binary Ninja Python",
		"Python interpreter with the binaryninja module. Leave empty to auto-detect.",
		"Auto-detect",
		|s| s.disasm.binja_python.clone(),
		|s, v| s.disasm.binja_python = v,
	);
}

/// Display: default workspace surface, split pseudocode, opcode bytes, and
/// demangling.
fn display(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	let sec = section(doc, prefs, "Display");
	segmented(
		doc,
		prefs,
		model,
		sec,
		"Default view",
		"Primary disassembly surface opened for new binaries.",
		&[
			(DefaultDisasmView::Linear, DefaultDisasmView::Linear.label()),
			(DefaultDisasmView::Graph, DefaultDisasmView::Graph.label()),
		],
		|s| s.disasm.default_view,
		|s, v| s.disasm.default_view = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		"Open Pseudocode split by default",
		"Show the synchronized decompiler beside disassembly on wide panes.",
		|s| s.disasm.split_pseudocode,
		|s, v| s.disasm.split_pseudocode = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		"Show raw opcode bytes",
		"Display the hex instruction bytes column in Linear Disassembly.",
		|s| s.disasm.show_bytes,
		|s, v| s.disasm.show_bytes = v,
	);
	switch(
		doc,
		prefs,
		model,
		sec,
		"Demangle symbol names",
		"Display human-readable C++, Rust, and Swift symbol names when available.",
		|s| s.disasm.demangle_names,
		|s, v| s.disasm.demangle_names = v,
	);
}
