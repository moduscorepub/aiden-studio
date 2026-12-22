//! Form layout for dialog bodies and sheets (`.fm-*`).
//!
//! Built on the preferences'
//! metrics: sections with a dim title, rows of a fixed-width label beside
//! its control (or stacked over a wide one), help text under the control
//! that an inline error replaces, and two-column grids of rows.
//!
//! ```text
//! <section class="fm-sec"><h3 class="fm-sec-t">Title</h3>
//!   <div class="fm-rows">
//!     <div class="fm-row"><label class="fm-lbl">Name</label>
//!       <div class="fm-cell"><div class="fm-ctl">control</div><p class="fm-note">help or error</p></div>
//!     </div>
//!   </div>
//! </section>
//! ```
//!
//! The label column is `--fm-lbl` wide (120px; set it on any ancestor).

use aiden_ui::{Document, NodeId, RetainedComponent, Sheet, Tag, sheet};

/// The [`Form`] component sheet (`:host`/`::part`).
pub const FORM_SHEET: Sheet = sheet!("kit-form.css", "../../styles/form.css");

/// Retained form field row (`<div class="fm-row">`) with `label`, `control`,
/// and `note` parts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
	label:    String,
	help:     Option<String>,
	error:    Option<String>,
	disabled: bool,
	stacked:  bool,
}

impl Form {
	/// Sets the row's label.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}

	/// Sets the help note under the control.
	#[must_use]
	pub fn help(mut self, help: impl Into<String>) -> Self {
		self.help = Some(help.into());
		self
	}

	/// Sets the validation error note under the control.
	#[must_use]
	pub fn error(mut self, error: Option<impl Into<String>>) -> Self {
		self.error = error.map(Into::into);
		self
	}

	/// Dims the row and its label.
	#[must_use]
	pub const fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}

	/// Stacks the label over a full-width control (`.fm-row.stack`).
	#[must_use]
	pub const fn stacked(mut self, stacked: bool) -> Self {
		self.stacked = stacked;
		self
	}
}

impl RetainedComponent for Form {
	type Action = std::convert::Infallible;
	type Props<'a> = Self;
	type State = FormRow;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("form", &FORM_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Self) -> (NodeId, FormRow) {
		let class = if props.stacked {
			"fm-row stack"
		} else {
			"fm-row"
		};
		let mut row = make_row(doc, parent, &props.label, class);
		row.set_help(doc, props.help.as_deref());
		row.set_error(doc, props.error.as_deref());
		row.set_disabled(doc, props.disabled);
		(row.root, row)
	}

	fn patch(doc: &mut Document, _root: NodeId, state: &mut FormRow, props: Self) {
		doc.toggle_class(state.root, "stack", props.stacked);
		if doc.text_content(state.label) != props.label {
			doc.set_text(state.label, &props.label);
		}
		state.set_help(doc, props.help.as_deref());
		state.set_error(doc, props.error.as_deref());
		state.set_disabled(doc, props.disabled);
	}
}

/// Content slots of a skinnable form row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormSlots {
	/// Label container.
	pub label:      NodeId,
	/// Decorative label icon container.
	pub label_icon: NodeId,
	/// Label content.
	pub label_text: NodeId,
	/// Required marker.
	pub required:   NodeId,
	/// Control children container.
	pub control:    NodeId,
	/// Note container.
	pub note:       NodeId,
	/// Decorative note icon container.
	pub note_icon:  NodeId,
	/// Note content.
	pub message:    NodeId,
}

impl FormSlots {
	/// Builds a row in an existing root with classes for each content slot.
	///
	/// Classes are label, icon, label text, marker, control, note, message and
	/// hidden.
	pub fn mount_into(ui: &mut Document, root: NodeId, classes: [&str; 8]) -> Self {
		ui.set_attr(root, "role", "group");
		let label = el(ui, root, Tag::Div, classes[0]);
		ui.set_attr(label, "part", "label");
		let label_icon = el(ui, label, Tag::Span, classes[1]);
		ui.set_attr(label_icon, "aria-hidden", "true");
		ui.add_class(label_icon, classes[7]);
		let label_text = el(ui, label, Tag::Span, classes[2]);
		let required = el(ui, label, Tag::Span, classes[3]);
		ui.set_attr(required, "title", aiden_i18n::tr!("form.required"));
		ui.append_text(required, "*");
		let control = el(ui, root, Tag::Div, classes[4]);
		ui.set_attr(control, "part", "control");
		let note = el(ui, root, Tag::Div, classes[5]);
		ui.set_attr(note, "part", "note");
		let note_icon = el(ui, note, Tag::Span, classes[1]);
		ui.set_attr(note_icon, "aria-hidden", "true");
		ui.add_class(note_icon, classes[7]);
		let message = el(ui, note, Tag::Span, classes[6]);
		Self { label, label_icon, label_text, required, control, note, note_icon, message }
	}
}

/// One labeled row: put the control in [`FormRow::control`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormRow {
	/// The `.fm-row`.
	pub root:    NodeId,
	/// The `<label class="fm-lbl">`.
	pub label:   NodeId,
	/// The `.fm-ctl` slot (a flex row: controls side by side).
	pub control: NodeId,
	/// The `.fm-note` under the control (help or error).
	pub note:    NodeId,
	/// The help text it shows while there is no error.
	help:        Option<String>,
}

impl FormRow {
	/// Shows `help` under the control (`None` hides it), unless an error
	/// is showing.
	pub fn set_help(&mut self, ui: &mut Document, help: Option<&str>) {
		self.help = help.map(str::to_owned);
		if !ui.has_class(self.root, "bad") {
			show_note(ui, self.note, help);
		}
	}

	/// Shows `error` under the control in `--bad` (the row and its field
	/// marked invalid), or clears it back to the help text.
	pub fn set_error(&self, ui: &mut Document, error: Option<&str>) {
		ui.toggle_class(self.root, "bad", error.is_some());
		match error {
			Some(e) => show_note(ui, self.note, Some(e)),
			None => show_note(ui, self.note, self.help.as_deref()),
		}
	}

	/// Dims the row and its label (the control disables itself).
	pub fn set_disabled(&self, ui: &mut Document, disabled: bool) {
		ui.toggle_class(self.root, "off", disabled);
	}
}

/// Sets the note's text, hiding it while empty.
fn show_note(ui: &mut Document, note: NodeId, text: Option<&str>) {
	for child in ui.children(note).to_vec() {
		ui.remove(child);
	}
	match text.filter(|t| !t.is_empty()) {
		Some(t) => {
			ui.append_text(note, t);
			ui.remove_attr(note, "hidden");
		},
		None => ui.set_attr(note, "hidden", true),
	}
}

/// Appends an element of `tag` with `class` to `parent`.
fn el(ui: &mut Document, parent: NodeId, tag: Tag, class: &str) -> NodeId {
	let n = ui.create(tag);
	for c in class.split_whitespace() {
		ui.add_class(n, c);
	}
	ui.append(parent, n);
	n
}

/// Appends a section (with a dim title unless `None`) to `parent`; returns
/// its rows container for [`row`] / [`stack`].
pub fn section(ui: &mut Document, parent: NodeId, title: Option<&str>) -> NodeId {
	let sec = el(ui, parent, Tag::Section, "fm-sec");
	if let Some(t) = title {
		let h = el(ui, sec, Tag::H3, "fm-sec-t");
		ui.append_text(h, t);
	}
	el(ui, sec, Tag::Div, "fm-rows")
}

/// Appends a row with `label` beside its control to `rows`.
pub fn row(ui: &mut Document, rows: NodeId, label: &str) -> FormRow {
	make_row(ui, rows, label, "fm-row")
}

/// Appends a row with `label` over a full-width control (a text area, a
/// preview, a list) to `rows`.
pub fn stack(ui: &mut Document, rows: NodeId, label: &str) -> FormRow {
	make_row(ui, rows, label, "fm-row stack")
}

/// Appends a row without a label (a checkbox naming itself, a button row)
/// aligned with the other rows' controls.
pub fn bare(ui: &mut Document, rows: NodeId) -> FormRow {
	make_row(ui, rows, "", "fm-row bare")
}

/// Builds a row.
fn make_row(ui: &mut Document, rows: NodeId, label: &str, class: &str) -> FormRow {
	let root = el(ui, rows, Tag::Div, class);
	let lbl = el(ui, root, Tag::Label, "fm-lbl");
	ui.set_attr(lbl, "part", "label");
	ui.append_text(lbl, label);
	let cell = el(ui, root, Tag::Div, "fm-cell");
	let control = el(ui, cell, Tag::Div, "fm-ctl");
	ui.set_attr(control, "part", "control");
	let note = el(ui, cell, Tag::P, "fm-note");
	ui.set_attr(note, "part", "note");
	ui.set_attr(note, "hidden", true);
	FormRow { root, label: lbl, control, note, help: None }
}

/// Appends a two-column grid to `parent`; returns each column's rows
/// container (narrow scopes stack them).
pub fn columns(ui: &mut Document, parent: NodeId) -> [NodeId; 2] {
	let grid = el(ui, parent, Tag::Div, "fm-cols");
	[el(ui, grid, Tag::Div, "fm-rows"), el(ui, grid, Tag::Div, "fm-rows")]
}

/// Appends a paragraph of help text (`--t3`, 12.5px) to `parent`.
pub fn help(ui: &mut Document, parent: NodeId, text: &str) -> NodeId {
	let p = el(ui, parent, Tag::P, "fm-help");
	ui.append_text(p, text);
	p
}

/// Appends an inline error line (`--bad`, hidden while empty) to `parent`;
/// set it with [`set_error_line`].
pub fn error_line(ui: &mut Document, parent: NodeId) -> NodeId {
	let p = el(ui, parent, Tag::P, "fm-error");
	ui.set_attr(p, "role", "alert");
	ui.set_attr(p, "hidden", true);
	p
}

/// Shows `error` on an [`error_line`] (or hides it).
pub fn set_error_line(ui: &mut Document, line: NodeId, error: Option<&str>) {
	show_note(ui, line, error);
}
