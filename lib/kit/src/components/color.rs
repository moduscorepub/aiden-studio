//! Color choosing: [`ColorPicker`], a glass popover with a palette tuned
//! to the current theme, a "none"/default swatch, recent colors and a hex
//! field; and [`ColorWell`], the button showing a color that opens it.
//! Colors are `#rrggbb` (or `#rrggbbaa`) strings; none is `None`.
//!
//! All three are retained, Document-level components behind one render/state
//! path: [`ColorSpectrum`] and [`ColorWell`] mount in retained markup, and
//! [`ColorPicker`] builds its popover body as a [`RetainedComponent`] a host
//! (the well, or [`ColorPicker::open`]) shows as a top layer. Live effects
//! leave as typed actions ([`SpectrumAction`], [`ColorPickerAction`],
//! [`ColorWellAction`]) the host receives via [`Document::on_action`].

use std::{marker::PhantomData, rc::Rc};

use aiden_math::Vec2;
use aiden_ui::{
	Document, Event, EventKind, Handle, Key, NodeId, PatchStyle, Props, RetainedComponent, Sheet,
	Tag,
	color::{Rgb8, Rgba},
	css::{Length, Property},
	sheet,
};

use super::{
	FieldHandle, TextField, TextFieldState,
	popover::{OverlayHome, PopoverOwner, overlay_home, show_overlay},
};
use crate::{Glyphs, Installed, Theme};

/// The color components' sheet (`:host`/`::part`).
pub const COLOR_SHEET: Sheet = sheet!("kit-color.css", "../../styles/color.css");

/// Pick callback: the chosen color, `None` for none / default.
type OnPick = Rc<dyn Fn(&mut Document, &Option<String>)>;
/// Close callback.
type OnClose = Rc<dyn Fn(&mut Document)>;

/// Swatches per palette row ([`Swatches`]).
pub const SWATCH_COLUMNS: usize = 9;

/// The light theme's palette: neutrals, strong hues (text, marks), mid
/// tints, soft tints (cell backgrounds).
const LIGHT: [[&str; SWATCH_COLUMNS]; 4] = [
	[
		"#000000", "#1b1c20", "#55575f", "#8a8c94", "#b3b5bb", "#d9dadd", "#ececea", "#f6f6f4",
		"#ffffff",
	],
	[
		"#e5484d", "#f76b15", "#d98a0b", "#2fae74", "#12a594", "#3d6fff", "#6e56cf", "#a86af4",
		"#d6409f",
	],
	[
		"#f2a5a7", "#fbb88a", "#f0c66d", "#8fd6b2", "#7fd3c7", "#9db6ff", "#b5a7ea", "#d3b4fa",
		"#ee9fcb",
	],
	[
		"#fde7e7", "#feeadd", "#fdf1d7", "#dff5ea", "#d9f4f0", "#e3ebff", "#ebe7fb", "#f2e9fd",
		"#fbe5f1",
	],
];

/// The dark theme's palette, tuned for a black page: neutrals, bright
/// hues, mid tones, deep tints (cell backgrounds).
const DARK: [[&str; SWATCH_COLUMNS]; 4] = [
	[
		"#ffffff", "#ededed", "#a1a1a1", "#757575", "#4f4f4f", "#2a2a2c", "#1c1c1e", "#111113",
		"#000000",
	],
	[
		"#ff6166", "#ff8b3e", "#f5a524", "#3ecf8e", "#2ec4b0", "#4f86ff", "#8e7cf0", "#b98cff",
		"#f065b5",
	],
	[
		"#a8383c", "#b35a20", "#a36d14", "#23845b", "#1e7f72", "#2f56b8", "#5a4aa8", "#7a4fb8",
		"#a3407a",
	],
	[
		"#3a1a1c", "#3a2414", "#392a10", "#10301f", "#0f2e2a", "#142449", "#221c40", "#2b1b40",
		"#3a1729",
	],
];

/// The [`ColorPicker`]'s palettes, one per theme, as rows of
/// [`SWATCH_COLUMNS`] `#rrggbb` swatches: a theme pack's
/// ([`crate::ThemePack::swatches`]), read at mount through [`Swatches::of`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Swatches {
	/// Under the light theme.
	pub light: &'static [[&'static str; SWATCH_COLUMNS]],
	/// Under the dark theme.
	pub dark:  &'static [[&'static str; SWATCH_COLUMNS]],
}

impl Swatches {
	/// Neutrals, strong hues, mid tints and soft tints, tuned per theme.
	pub const DEFAULT: Self = Self { light: &LIGHT, dark: &DARK };

	/// The palette for `theme`.
	#[must_use]
	pub const fn palette(&self, theme: Theme) -> &'static [[&'static str; SWATCH_COLUMNS]] {
		match theme {
			Theme::Light => self.light,
			Theme::Dark => self.dark,
		}
	}

	/// The swatches of the pack installed in `doc` ([`Installed`]), the
	/// defaults where none was.
	pub fn of(doc: &Document) -> &'static Self {
		doc.ext_ref::<Installed>()
			.map_or(&Self::DEFAULT, |i| i.swatches)
	}
}

/// `text` as a normalized lowercase `#rrggbb` / `#rrggbbaa` color: accepts
/// 3, 4, 6 or 8 hex digits with or without `#` (short forms expand).
pub fn parse_hex(text: &str) -> Option<String> {
	let digits = text.trim().trim_start_matches('#');
	if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
		return None;
	}
	let digits = digits.to_ascii_lowercase();
	match digits.len() {
		3 | 4 => Some(
			digits
				.chars()
				.flat_map(|c| [c, c])
				.fold(String::from("#"), |mut s, c| {
					s.push(c);
					s
				}),
		),
		6 | 8 => Some(format!("#{digits}")),
		_ => None,
	}
}

/// Puts `color` first in `recent` (once, any case), keeping at most `max`.
pub fn push_recent(recent: &mut Vec<String>, color: &str, max: usize) {
	recent.retain(|c| !c.eq_ignore_ascii_case(color));
	recent.insert(0, color.to_owned());
	recent.truncate(max);
}

/// How many recent colors the picker shows.
pub const RECENT_MAX: usize = SWATCH_COLUMNS;

/// Classes for the slots of an inline [`ColorSpectrum`]. Empty strings add no
/// class.
#[derive(Clone, Copy, Debug, Default)]
pub struct ColorSpectrumClasses {
	/// Outer container.
	pub root:         &'static str,
	/// Swatch group.
	pub swatches:     &'static str,
	/// Spectrum field.
	pub field:        &'static str,
	/// Spectrum knob.
	pub knob:         &'static str,
	/// Recent colors group.
	pub recent:       &'static str,
	/// Recent colors label.
	pub recent_label: &'static str,
	/// Recent color buttons' container.
	pub chips:        &'static str,
}

/// What a retained [`ColorSpectrum`] reports ([`Document::emit`]).
#[derive(Clone, Copy, Debug)]
pub enum SpectrumAction {
	/// A live pointer drag moved the point.
	Preview(Vec2),
	/// The pointer was released, or an arrow key moved the point.
	Commit(Vec2),
	/// A drag was cancelled; the caller restores its previous point.
	Cancel,
}

/// Inline swatch and recent-color slots around a two-dimensional HSL spectrum.
///
/// The application owns the swatches, recent colors and selection. Populate the
/// slots with [`ColorSpectrumHandle::swatch`], and synchronize the field with
/// [`ColorSpectrumHandle::set_point`]. Pointer drags preview until release;
/// cancellation restores the previous point. Arrow keys commit immediately.
pub struct ColorSpectrum<A: 'static = ()> {
	classes:        ColorSpectrumClasses,
	root_role:      Option<String>,
	label:          String,
	swatches_label: String,
	field_label:    String,
	field_title:    Option<String>,
	recent_label:   String,
	recent_text:    String,
	_marker:        PhantomData<fn() -> A>,
}

impl<A: 'static> ColorSpectrum<A> {
	/// Creates an inline spectrum with caller-supplied slot classes.
	pub fn new(classes: ColorSpectrumClasses) -> Self {
		Self {
			classes,
			root_role: Some("dialog".into()),
			label: aiden_i18n::tr!("color.colors").into(),
			swatches_label: aiden_i18n::tr!("color.swatches").into(),
			field_label: aiden_i18n::tr!("color.custom").into(),
			field_title: Some(aiden_i18n::tr!(
				"color.custom_help",
				horizontal = "←→",
				vertical = "↑↓"
			)),
			recent_label: aiden_i18n::tr!("color.recent_colors").into(),
			recent_text: aiden_i18n::tr!("color.recent").into(),
			_marker: PhantomData,
		}
	}

	/// Overrides the root role; `None` leaves it without an explicit role.
	#[must_use]
	pub fn root_role(mut self, role: Option<&str>) -> Self {
		self.root_role = role.map(str::to_owned);
		self
	}

	/// Sets the accessible name of the root.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}

	/// Sets the accessible name of the swatches group.
	#[must_use]
	pub fn swatches_label(mut self, label: impl Into<String>) -> Self {
		self.swatches_label = label.into();
		self
	}

	/// Sets the accessible name of the spectrum field.
	#[must_use]
	pub fn field_label(mut self, label: impl Into<String>) -> Self {
		self.field_label = label.into();
		self
	}

	/// Sets or removes the spectrum field's tooltip.
	#[must_use]
	pub fn field_title(mut self, title: Option<&str>) -> Self {
		self.field_title = title.map(str::to_owned);
		self
	}

	/// Sets the accessible name of the recent colors group.
	#[must_use]
	pub fn recent_label(mut self, label: impl Into<String>) -> Self {
		self.recent_label = label.into();
		self
	}

	/// Sets the visible recent colors heading.
	#[must_use]
	pub fn recent_text(mut self, text: impl Into<String>) -> Self {
		self.recent_text = text.into();
		self
	}
}

/// Retained nodes and slot operations for an inline [`ColorSpectrum`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorSpectrumHandle {
	/// Outer container.
	pub root:         NodeId,
	/// Swatches group.
	pub swatches:     NodeId,
	/// Keyboard and pointer spectrum field.
	pub field:        NodeId,
	/// Spectrum knob.
	pub knob:         NodeId,
	/// Recent colors group.
	pub recent:       NodeId,
	/// Recent colors label.
	pub recent_label: NodeId,
	/// Recent color buttons' container.
	pub chips:        NodeId,
}

impl Handle for ColorSpectrumHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl ColorSpectrumHandle {
	/// Restores the last keyboard point without changing the displayed knob.
	pub fn seed_point(self, doc: &mut Document, point: Vec2) {
		let _ = doc.update_component::<ColorSpectrum<()>, _>(self.root, |_, s| s.point = Some(point));
	}

	/// Shows a point, or hides the knob while retaining the last keyboard point.
	pub fn set_point(self, doc: &mut Document, point: Option<Vec2>) {
		let _ = doc.update_component::<ColorSpectrum<()>, _>(self.root, |_, s| {
			s.shown = point;
			if point.is_some() {
				s.point = point;
			}
		});
		show_spectrum(doc, self, point);
	}

	/// Marks whether the recent slot is empty, retaining its layout space.
	pub fn set_recent_empty(self, doc: &mut Document, empty: bool) {
		set_recent_empty(doc, self, empty);
	}

	/// Appends a radio swatch with a background color and document action.
	pub fn swatch(
		self,
		doc: &mut Document,
		parent: NodeId,
		label: &str,
		background: impl PatchStyle<Property>,
		button_class: &str,
		chip_class: &str,
		action: impl Fn(&mut Document) + 'static,
	) -> NodeId {
		let button = doc.create(Tag::Button);
		spectrum_class(doc, button, button_class);
		doc.set_attr(button, "role", "radio");
		doc.set_attr(button, "aria-label", label.to_owned());
		doc.set_attr(button, "title", label.to_owned());
		doc.set_attr(button, "aria-checked", "false");
		let chip = doc.create(Tag::Span);
		spectrum_class(doc, chip, chip_class);
		doc.patch_property(chip, Property::BackgroundColor, background);
		doc.append(button, chip);
		doc.append(parent, button);
		doc.set_attr(button, "data-preserve-focus", "");
		doc.on_event(button, EventKind::Click, move |doc, _| action(doc));
		button
	}

	/// Updates a swatch's `on` class and radio selection state.
	pub fn select(self, doc: &mut Document, node: NodeId, selected: bool) {
		doc.toggle_class(node, "on", selected);
		doc.set_attr(node, "aria-pressed", if selected { "true" } else { "false" });
		doc.set_attr(node, "aria-checked", if selected { "true" } else { "false" });
	}
}

/// A mounted spectrum's selection and active drag.
pub struct SpectrumState {
	point:        Option<Vec2>,
	shown:        Option<Vec2>,
	before:       Option<Vec2>,
	before_point: Option<Vec2>,
	dragging:     bool,
}

/// Adds a class only when supplied.
fn spectrum_class(ui: &mut Document, node: NodeId, class: &str) {
	for name in class.split_whitespace() {
		ui.add_class(node, name);
	}
}

/// Shows the field's current hue and lightness.
fn show_spectrum(ui: &mut Document, handle: ColorSpectrumHandle, point: Option<Vec2>) {
	if let Some(Vec2 { x: h, y: l }) = point {
		let color = spectrum_rgb(h, l);
		let x = h / 360.0 * 100.0;
		let y = (0.92 - l) / 0.84 * 100.0;
		ui.set_attr(handle.knob, "hidden", false);
		let percent = |v: f32| Length::Percent((v * 100.0).round() / 100.0);
		ui.style(handle.knob)
			.set(Property::Left, percent(x))
			.set(Property::Top, percent(y))
			.set(Property::BackgroundColor, Rgba::from(color));
		ui.set_attr(handle.field, "aria-valuetext", color.to_string());
	} else {
		ui.set_attr(handle.knob, "hidden", true);
		ui.set_attr(handle.field, "aria-valuetext", aiden_i18n::tr!("color.none"));
	}
}

/// Marks whether the recent slot is empty, retaining its layout space.
fn set_recent_empty(ui: &mut Document, handle: ColorSpectrumHandle, empty: bool) {
	ui.toggle_class(handle.recent, "empty", empty);
	ui.set_attr(handle.recent, "aria-hidden", if empty { "true" } else { "false" });
}

/// Converts a fully saturated HSL point to the displayed RGB color.
#[expect(
	clippy::cast_possible_truncation,
	clippy::cast_sign_loss,
	reason = "HSL sectors and rounded color channels are converted to bytes"
)]
fn spectrum_rgb(h: f32, l: f32) -> Rgb8 {
	let h = h.rem_euclid(360.0) / 60.0;
	let c = 1.0 - (2.0 * l - 1.0).abs();
	let x = c * (1.0 - (h % 2.0 - 1.0).abs());
	let (r, g, b) = match h as u8 {
		0 => (c, x, 0.0),
		1 => (x, c, 0.0),
		2 => (0.0, c, x),
		3 => (0.0, x, c),
		4 => (x, 0.0, c),
		_ => (c, 0.0, x),
	};
	let m = l - c / 2.0;
	let byte = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
	Rgb8::new(byte(r), byte(g), byte(b))
}

/// Updates the point from a pointer event and emits preview or commit.
fn spectrum_pointer(doc: &mut Document, handle: ColorSpectrumHandle, ev: &mut Event, phase: u8) {
	if doc
		.component_state::<ColorSpectrum<()>>(handle.root)
		.is_none()
	{
		return;
	}
	if phase == 0 {
		doc.update_component::<ColorSpectrum<()>, _>(handle.root, |_, s| {
			s.before = s.shown;
			s.before_point = s.point;
			s.dragging = true;
		});
	} else if !doc
		.component_state::<ColorSpectrum<()>>(handle.root)
		.is_some_and(|s| s.dragging)
	{
		return;
	}
	ev.stop();
	if phase == 0 {
		ev.keep_focus();
		doc.set_pointer_capture(handle.field);
	}
	let r = doc.rect(handle.field).raw();
	let x = ((ev.x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
	let y = ((ev.y - r.y) / r.h.max(1.0)).clamp(0.0, 1.0);
	let point = Vec2::new(x * 360.0, 0.92 - 0.84 * y);
	doc.update_component::<ColorSpectrum<()>, _>(handle.root, |_, s| {
		s.point = Some(point);
		s.shown = Some(point);
	});
	show_spectrum(doc, handle, Some(point));
	if phase == 2 {
		doc.update_component::<ColorSpectrum<()>, _>(handle.root, |_, s| s.dragging = false);
		doc.release_pointer_capture();
		doc.emit(handle.root, SpectrumAction::Commit(point));
	} else {
		doc.emit(handle.root, SpectrumAction::Preview(point));
	}
}

/// The private binding sites of a spectrum's field.
struct SpectrumPointerDown;
struct SpectrumPointerMove;
struct SpectrumPointerUp;
struct SpectrumPointerCancel;
struct SpectrumKeys;

impl RetainedComponent for ColorSpectrum<()> {
	type Action = SpectrumAction;
	type Props<'a> = ColorSpectrum<()>;
	type State = SpectrumState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("colorspectrum", &COLOR_SHEET));

	fn mount(
		doc: &mut Document,
		parent: NodeId,
		props: ColorSpectrum<()>,
	) -> (NodeId, SpectrumState) {
		let root = doc.create(Tag::Div);
		spectrum_class(doc, root, props.classes.root);
		if let Some(role) = &props.root_role {
			doc.set_attr(root, "role", role.clone());
		}
		doc.set_attr(root, "aria-label", props.label.clone());
		doc.set_attr(root, "part", "root");
		doc.append(parent, root);
		let swatches = doc.create(Tag::Div);
		spectrum_class(doc, swatches, props.classes.swatches);
		doc.set_attr(swatches, "role", "radiogroup");
		doc.set_attr(swatches, "aria-label", props.swatches_label.clone());
		doc.append(root, swatches);
		let field = doc.create(Tag::Div);
		spectrum_class(doc, field, props.classes.field);
		doc.set_attr(field, "role", "slider");
		doc.set_attr(field, "tabindex", "0");
		doc.set_attr(field, "aria-label", props.field_label.clone());
		if let Some(title) = &props.field_title {
			doc.set_attr(field, "title", title.clone());
		}
		doc.set_attr(field, "part", "field");
		doc.append(root, field);
		let knob = doc.create(Tag::Span);
		spectrum_class(doc, knob, props.classes.knob);
		doc.set_attr(knob, "part", "knob");
		doc.append(field, knob);
		let recent = doc.create(Tag::Div);
		spectrum_class(doc, recent, props.classes.recent);
		doc.set_attr(recent, "role", "radiogroup");
		doc.set_attr(recent, "aria-label", props.recent_label.clone());
		doc.set_attr(recent, "part", "recent");
		doc.append(root, recent);
		let recent_label = doc.create(Tag::Span);
		spectrum_class(doc, recent_label, props.classes.recent_label);
		doc.append_text(recent_label, &props.recent_text);
		doc.append(recent, recent_label);
		let chips = doc.create(Tag::Div);
		spectrum_class(doc, chips, props.classes.chips);
		doc.append(recent, chips);
		let handle = ColorSpectrumHandle { root, swatches, field, knob, recent, recent_label, chips };
		show_spectrum(doc, handle, None);
		set_recent_empty(doc, handle, true);
		doc.bind_event::<SpectrumPointerDown, _>(field, EventKind::PointerDown, move |doc, ev| {
			spectrum_pointer(doc, handle, ev, 0);
		});
		doc.bind_event::<SpectrumPointerMove, _>(field, EventKind::PointerMove, move |doc, ev| {
			spectrum_pointer(doc, handle, ev, 1);
		});
		doc.bind_event::<SpectrumPointerUp, _>(field, EventKind::PointerUp, move |doc, ev| {
			spectrum_pointer(doc, handle, ev, 2);
		});
		doc.bind_event::<SpectrumPointerCancel, _>(
			field,
			EventKind::PointerCancel,
			move |doc, ev| {
				let handled = doc.update_component::<ColorSpectrum<()>, _>(handle.root, |_, s| {
					if !s.dragging {
						return false;
					}
					s.dragging = false;
					s.point = s.before_point;
					s.shown = s.before;
					true
				});
				if handled != Some(true) {
					return;
				}
				let point = doc
					.component_state::<ColorSpectrum<()>>(handle.root)
					.and_then(|s| s.shown);
				ev.stop();
				show_spectrum(doc, handle, point);
				doc.release_pointer_capture();
				doc.emit(handle.root, SpectrumAction::Cancel);
			},
		);
		doc.bind_event::<SpectrumKeys, _>(field, EventKind::KeyDown, move |doc, ev| {
			let step = match ev.key {
				Some(Key::Left) => Vec2::new(-6.0, 0.0),
				Some(Key::Right) => Vec2::new(6.0, 0.0),
				Some(Key::Up) => Vec2::new(0.0, 0.04),
				Some(Key::Down) => Vec2::new(0.0, -0.04),
				_ => return,
			};
			ev.prevent();
			ev.stop();
			let Some(point) = doc.update_component::<ColorSpectrum<()>, _>(handle.root, |_, s| {
				let Vec2 { x: h, y: l } = s.point.unwrap_or(Vec2::new(210.0, 0.5));
				let point = Vec2::new((h + step.x).rem_euclid(360.0), (l + step.y).clamp(0.08, 0.92));
				s.point = Some(point);
				s.shown = Some(point);
				point
			}) else {
				return;
			};
			show_spectrum(doc, handle, Some(point));
			doc.emit(handle.root, SpectrumAction::Commit(point));
		});
		(root, SpectrumState {
			point:        None,
			shown:        None,
			before:       None,
			before_point: None,
			dragging:     false,
		})
	}

	fn patch(
		_doc: &mut Document,
		_root: NodeId,
		_state: &mut SpectrumState,
		_props: ColorSpectrum<()>,
	) {
	}
}

/// What a retained [`ColorPicker`] reports ([`Document::emit`]).
#[derive(Clone, Debug)]
pub enum ColorPickerAction {
	/// A color was chosen, or none (the theme's).
	Pick(Option<String>),
	/// It closed without a choice (Esc, input or focus elsewhere).
	Cancel,
}

/// A color popover: [`ColorPicker::open`] / [`ColorPicker::open_below`].
///
/// Keys: arrows move between swatches (rows keep the column), ⏎/Space
/// choose, Tab reaches the hex field (⏎ there applies a valid color), Esc
/// closes. Input outside it and its anchor or focus
/// leaving it closes it.
///
/// In retained markup, mount it with `ui!(retain …)`/`props={…}` and receive
/// its [`ColorPickerAction`]; [`ColorPicker::open`] shows it as a top layer
/// and routes the action to `on_pick`/`on_close`.
#[derive(Props)]
pub struct ColorPicker<A: 'static = ()> {
	/// Sets the current color (marked in the palette, filled in the field).
	#[prop(option)]
	value:    Option<String>,
	/// Offers a "none" swatch labeled with this (`"Default"`, `"No color"`)
	/// that picks `None`.
	#[prop(into)]
	none:     Option<String>,
	/// Sets the recent colors (newest first; the app keeps them).
	recent:   Vec<String>,
	/// Sets the callback run with the choice; the picker has closed.
	#[prop(skip)]
	on_pick:  Option<OnPick>,
	/// Sets the callback run when it closed without a pick (Esc, input or
	/// focus elsewhere).
	#[prop(skip)]
	on_close: Option<OnClose>,
	/// The control it opened under ([`ColorPicker::open_below`]), whose
	/// own toggle closes it.
	#[prop(skip)]
	invoker:  Option<NodeId>,
	#[prop(skip)]
	_marker:  PhantomData<fn() -> A>,
}

impl ColorPicker<()> {
	/// Creates an inline spectrum layout with application-owned color slots.
	pub fn spectrum(classes: ColorSpectrumClasses) -> ColorSpectrum<()> {
		ColorSpectrum::new(classes)
	}

	/// Sets the callback run with the choice; the picker has closed.
	#[must_use]
	pub fn on_pick(mut self, f: impl Fn(&mut Document, &Option<String>) + 'static) -> Self {
		self.on_pick = Some(Rc::new(f));
		self
	}

	/// Sets the callback run when the picker closed without a pick.
	#[must_use]
	pub fn on_close(mut self, f: impl Fn(&mut Document) + 'static) -> Self {
		self.on_close = Some(Rc::new(f));
		self
	}
}

/// A mounted [`ColorPicker`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorPickerHandle {
	/// The `.pop.cp` popover.
	pub root:    NodeId,
	/// Where focus was when it opened.
	pub restore: Option<NodeId>,
}

impl Handle for ColorPickerHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl ColorPickerHandle {
	/// Removes the popover (no-op when closed), giving focus back.
	pub fn close(self, doc: &mut Document) {
		if !doc.contains(self.root) {
			return;
		}
		let inside = doc
			.focused()
			.is_none_or(|f| f == self.root || doc.ancestors(f).any(|a| a == self.root));
		doc.retire_top_layer(self.root);
		doc.remove(self.root);
		if inside && let Some(r) = self.restore.filter(|&r| doc.contains(r)) {
			doc.focus(r);
		}
	}

	/// Whether it is still mounted.
	pub fn is_open(self, doc: &Document) -> bool {
		doc.contains(self.root)
	}
}

/// An open picker's live state, on its popover.
pub struct PickerState {
	/// Swatch rows for arrow keys.
	rows: Vec<Vec<NodeId>>,
	/// Set once a pick closed it (so a later focus-out is not a cancel).
	done: bool,
}

/// The private binding sites of a picker's popover.
struct PickerSwatch;
struct PickerNone;
struct PickerHexInput;
struct PickerHexEnter;
struct PickerKeys;
struct PickerDismiss;
struct PickerFocusOut;
struct PickerClick;

/// The well root a mounted picker reports to (set on the popover root by the
/// [`ColorWell`] that opened it).
#[derive(Clone, Copy)]
struct WellRoot(NodeId);

/// Emits `action` from picker `root` once.
fn picker_finish(doc: &mut Document, root: NodeId, action: ColorPickerAction) {
	let Some(already) =
		doc.update_component::<ColorPicker<()>, _>(root, |_, s| std::mem::replace(&mut s.done, true))
	else {
		return;
	};
	if already {
		return;
	}
	doc.emit(root, action);
}

impl RetainedComponent for ColorPicker<()> {
	type Action = ColorPickerAction;
	type Props<'a> = ColorPicker<()>;
	type State = PickerState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("colorpicker", &COLOR_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: ColorPicker<()>) -> (NodeId, PickerState) {
		let restore = doc.focused();
		let invoker = props.invoker;
		let root = doc.create(Tag::Div);
		doc.add_class(root, "pop");
		doc.add_class(root, "cp");
		doc.set_attr(root, "role", "dialog");
		doc.set_attr(root, "aria-label", aiden_i18n::tr!("color.picker"));
		doc.set_attr(root, "tabindex", "-1");
		doc.set_attr(root, "part", "root");
		doc.append(parent, root);
		let current = props.value.as_deref().and_then(parse_hex);
		let mut rows: Vec<Vec<NodeId>> = Vec::new();
		let mut focus = None;

		if let Some(label) = &props.none {
			let b = doc.create(Tag::Button);
			doc.add_class(b, "cp-none");
			doc.set_attr(b, "part", "none");
			doc.toggle_class(b, "on", current.is_none());
			doc.set_attr(b, "aria-pressed", if current.is_none() { "true" } else { "false" });
			let sw = doc.create(Tag::Span);
			doc.add_class(sw, "cp-sw");
			doc.add_class(sw, "none");
			doc.set_attr(sw, "aria-hidden", "true");
			doc.append(b, sw);
			doc.append_text(b, label);
			doc.append(root, b);
			rows.push(vec![b]);
			doc.bind_event::<PickerNone, _>(b, EventKind::Click, move |doc, ev| {
				ev.stop();
				picker_finish(doc, root, ColorPickerAction::Pick(None));
			});
			if current.is_none() {
				focus = Some(b);
			}
		}
		let grid = doc.create(Tag::Div);
		doc.add_class(grid, "cp-grid");
		doc.append(root, grid);
		for row in Swatches::of(doc).palette(Theme::current(doc)) {
			let line = doc.create(Tag::Div);
			doc.add_class(line, "cp-row");
			doc.append(grid, line);
			let mut nodes = Vec::new();
			for &hex in row {
				let b = swatch(doc, line, hex, current.as_deref());
				let color = hex.to_owned();
				doc.bind_event::<PickerSwatch, _>(b, EventKind::Click, move |doc, ev| {
					ev.stop();
					picker_finish(doc, root, ColorPickerAction::Pick(Some(color.clone())));
				});
				if current.as_deref() == Some(hex) {
					focus = Some(b);
				}
				nodes.push(b);
			}
			rows.push(nodes);
		}
		let recent: Vec<String> = props
			.recent
			.iter()
			.filter_map(|c| parse_hex(c))
			.take(RECENT_MAX)
			.collect();
		if !recent.is_empty() {
			let t = doc.create(Tag::Div);
			doc.add_class(t, "cp-sec");
			doc.append_text(t, &aiden_i18n::tr!("color.recent"));
			doc.append(root, t);
			let line = doc.create(Tag::Div);
			doc.add_class(line, "cp-row");
			doc.append(root, line);
			let mut nodes = Vec::new();
			for hex in recent {
				let b = swatch(doc, line, &hex, current.as_deref());
				let color = hex.clone();
				doc.bind_event::<PickerSwatch, _>(b, EventKind::Click, move |doc, ev| {
					ev.stop();
					picker_finish(doc, root, ColorPickerAction::Pick(Some(color.clone())));
				});
				if focus.is_none() && current.as_deref() == Some(hex.as_str()) {
					focus = Some(b);
				}
				nodes.push(b);
			}
			rows.push(nodes);
		}
		let hexrow = doc.create(Tag::Div);
		doc.add_class(hexrow, "cp-hex");
		doc.append(root, hexrow);
		let prev = doc.create(Tag::Span);
		doc.add_class(prev, "cp-prev");
		doc.set_attr(prev, "aria-hidden", "true");
		doc.append(hexrow, prev);
		let fld_root = doc.mount_component::<TextField<()>>(
			hexrow,
			TextField::<()>::default()
				.label(aiden_i18n::tr!("color.hex"))
				.placeholder("#rrggbb")
				.sm(true)
				.value(current.clone().unwrap_or_default()),
		);
		let field = doc
			.component_state::<TextField<()>>(fld_root)
			.map(TextFieldState::field)
			.unwrap_or(FieldHandle { root: fld_root, input: fld_root, clear: None });
		set_preview(doc, prev, current.as_deref());

		let first = rows.first().and_then(|r| r.first().copied());
		let input = field.input;
		doc.bind_event::<PickerHexInput, _>(input, EventKind::Input, move |doc, _| {
			let text = field.value(doc);
			let parsed = parse_hex(&text);
			field.set_invalid(doc, parsed.is_none() && !text.trim().is_empty());
			if let Some(c) = parsed {
				set_preview(doc, prev, Some(&c));
			}
		});
		doc.bind_event::<PickerHexEnter, _>(input, EventKind::KeyDown, move |doc, ev| {
			if ev.key != Some(Key::Enter) {
				return;
			}
			ev.prevent();
			ev.stop();
			match parse_hex(&field.value(doc)) {
				Some(c) => picker_finish(doc, root, ColorPickerAction::Pick(Some(c))),
				None => field.set_invalid(doc, true),
			}
		});
		doc.bind_event::<PickerKeys, _>(root, EventKind::KeyDown, move |doc, ev| {
			if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
				return;
			}
			let Some(key) = ev.key else {
				return;
			};
			if key == Key::Escape {
				ev.prevent();
				ev.stop();
				picker_finish(doc, root, ColorPickerAction::Cancel);
				return;
			}
			let next = {
				let Some(s) = doc.component_state::<ColorPicker<()>>(root) else {
					return;
				};
				let Some(at) = doc.focused().and_then(|f| locate(&s.rows, f)) else {
					return;
				};
				arrow(&s.rows, at, key).map(|n| s.rows[n.0][n.1])
			};
			if let Some(to) = next {
				ev.prevent();
				ev.stop();
				doc.focus(to);
			}
		});
		doc.bind_event::<PickerClick, _>(root, EventKind::Click, |_, ev| ev.stop());
		doc.bind_event::<PickerDismiss, _>(root, EventKind::Dismiss, move |doc, ev| {
			if ev.target == root {
				ev.prevent();
				picker_finish(doc, root, ColorPickerAction::Cancel);
			}
		});
		doc.bind_event::<PickerFocusOut, _>(root, EventKind::FocusOut, move |doc, _| {
			if !doc.contains(root) {
				return;
			}
			let stays = doc.focused().is_some_and(|to| {
				Some(to) == restore
					|| doc
						.inclusive_ancestors(to)
						.any(|a| a == root || Some(a) == invoker)
			});
			if !stays {
				picker_finish(doc, root, ColorPickerAction::Cancel);
			}
		});
		doc.focus(focus.or(first).unwrap_or(root));
		(root, PickerState { rows, done: false })
	}

	fn patch(_doc: &mut Document, _root: NodeId, _state: &mut PickerState, _props: ColorPicker<()>) {
	}
}

impl ColorPicker<()> {
	/// Opens the picker under `<body>` at viewport (`x`, `y`), focused on
	/// the current color's swatch (else the first). Window ownership, for an
	/// explicit global open; use [`ColorPicker::open_below`] to hang it on a
	/// control.
	pub fn open(self, doc: &mut Document, x: f32, y: f32) -> ColorPickerHandle {
		self.mount_at(
			doc,
			OverlayHome::window(doc),
			aiden_ui::top_layer::Anchor::Point([x, y].into()),
		)
	}

	/// Opens the picker below `anchor` under the slot that owns it, or `None`
	/// when that slot is gone or detached (refused; never promoted to the
	/// window). The picker mounts under the slot so its lifetime follows it and
	/// escapes the slot's clipping in the regular top layer.
	pub fn open_below(self, doc: &mut Document, anchor: NodeId) -> Option<ColorPickerHandle> {
		let owner = doc.parent(anchor).map(PopoverOwner::Node)?;
		self.open_below_owned(doc, owner, anchor)
	}

	/// Opens the picker below `anchor` under `owner` (a pane, panel or widget
	/// slot), or `None` when that owner is gone or detached.
	pub fn open_below_owned(
		mut self,
		doc: &mut Document,
		owner: PopoverOwner,
		anchor: NodeId,
	) -> Option<ColorPickerHandle> {
		self.invoker = Some(anchor);
		let home = overlay_home(doc, owner)?;
		Some(self.mount_at(doc, home, aiden_ui::top_layer::Anchor::Node(anchor)))
	}

	/// Mounts the picker under `home` and presents it in the regular top layer,
	/// focused on the current color's swatch (else the first). The engine flips
	/// it on overflow and clamps it into the viewport; the picker's own
	/// geometry is its intrinsic box.
	fn mount_at(
		self,
		doc: &mut Document,
		home: OverlayHome,
		anchor: aiden_ui::top_layer::Anchor,
	) -> ColorPickerHandle {
		let restore = doc.focused();
		let on_pick = self.on_pick.clone();
		let on_close = self.on_close.clone();
		let invoker = self.invoker;
		let props = ColorPicker::<()> {
			value: self.value,
			none: self.none,
			recent: self.recent,
			on_pick: None,
			on_close: None,
			invoker,
			_marker: PhantomData,
		};
		let root = doc.mount_component::<ColorPicker<()>>(home.parent, props);
		show_overlay(
			doc,
			root,
			home.confine,
			aiden_ui::top_layer::LayerTier::Popover,
			aiden_ui::top_layer::InputTrap::None,
		);
		doc.set_layer_light_dismiss(root, invoker);
		place_picker(doc, root, anchor);
		doc.on_action::<ColorPickerAction>(root, move |doc, action| {
			match action {
				ColorPickerAction::Pick(color) => {
					close_popover(doc, root, restore);
					if let Some(f) = &on_pick {
						f(doc, color);
					}
				},
				ColorPickerAction::Cancel => {
					close_popover(doc, root, restore);
					if let Some(f) = &on_close {
						f(doc);
					}
				},
			}
			true
		});
		ColorPickerHandle { root, restore }
	}
}

/// Removes the popover `root` (a no-op once gone) and restores focus when it
/// was inside.
fn close_popover(doc: &mut Document, root: NodeId, restore: Option<NodeId>) {
	ColorPickerHandle { root, restore }.close(doc);
}

/// Places picker `pop` relative to `anchor` (a viewport point for an explicit
/// open, a node for an owned well): it opens below, flips above on overflow,
/// and clamps its intrinsic box into the viewport. The picker's own geometry
/// and the viewport clipping stay separate — the engine sizes and clips.
fn place_picker(doc: &mut Document, pop: NodeId, anchor: aiden_ui::top_layer::Anchor) {
	doc.set_layer_anchor_sizing(
		pop,
		Some(aiden_ui::top_layer::AnchorPlacement {
			anchor,
			prefer: aiden_ui::placement::Side::Below,
			gap: 4.0,
			margin: 8.0,
		}),
		aiden_ui::top_layer::AnchorSizing::Fixed(aiden_ui::placement::Overflow::Flip),
	);
}

/// Appends a swatch button for `hex` to `parent` (`.on` when current).
fn swatch(doc: &mut Document, parent: NodeId, hex: &str, current: Option<&str>) -> NodeId {
	let b = doc.create(Tag::Button);
	doc.add_class(b, "cp-sw");
	doc.set_attr(b, "part", "swatch");
	doc.style(b).var("--c", hex);
	doc.set_attr(b, "aria-label", hex.to_owned());
	doc.set_attr(b, "title", hex.to_owned());
	let on = current == Some(hex);
	doc.toggle_class(b, "on", on);
	doc.set_attr(b, "aria-pressed", if on { "true" } else { "false" });
	doc.append(parent, b);
	b
}

/// Paints the hex row's preview chip.
fn set_preview(doc: &mut Document, prev: NodeId, color: Option<&str>) {
	match color {
		Some(c) => {
			doc.style(prev).var("--c", c);
			doc.remove_class(prev, "none");
		},
		None => doc.add_class(prev, "none"),
	}
}

/// Where `node` sits in `rows`.
fn locate(rows: &[Vec<NodeId>], node: NodeId) -> Option<(usize, usize)> {
	rows
		.iter()
		.enumerate()
		.find_map(|(r, row)| row.iter().position(|&n| n == node).map(|c| (r, c)))
}

/// The swatch an arrow key moves to from `at`: ←→ along the row (wrapping
/// into the neighbor rows), ↑↓ to the row above/below at the same column
/// (clamped to its length). `None` for other keys and past the edges.
fn arrow(rows: &[Vec<NodeId>], at: (usize, usize), key: Key) -> Option<(usize, usize)> {
	let (r, c) = at;
	match key {
		Key::Right if c + 1 < rows[r].len() => Some((r, c + 1)),
		Key::Right if r + 1 < rows.len() => Some((r + 1, 0)),
		Key::Left if c > 0 => Some((r, c - 1)),
		Key::Left if r > 0 => Some((r - 1, rows[r - 1].len() - 1)),
		Key::Down if r + 1 < rows.len() => Some((r + 1, c.min(rows[r + 1].len() - 1))),
		Key::Up if r > 0 => Some((r - 1, c.min(rows[r - 1].len() - 1))),
		_ => None,
	}
}

/// What a retained [`ColorWell`] reports ([`Document::emit`]) after a pick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColorWellAction {
	/// The color changed.
	Change(Option<String>),
}

/// A button showing a color (swatch + hex, or the none label) that
/// opens a [`ColorPicker`] under itself; picks update it and the recent
/// colors it keeps.
#[derive(Props)]
pub struct ColorWell<A: 'static = ()> {
	/// Sets the color.
	#[prop(option)]
	value:   Option<String>,
	/// Allows no color, shown and offered as this label (`None`: a color is
	/// required).
	#[prop(into)]
	none:    Option<String>,
	/// Names the well (`"Text color"`).
	#[prop(into)]
	label:   Option<String>,
	/// Sets the recent colors, shared by the app's wells if it passes the
	/// same list.
	recent:  Vec<String>,
	#[prop(skip)]
	_marker: PhantomData<fn() -> A>,
}

/// A [`ColorWell`]'s live state, on its `.cw` button.
pub struct WellState {
	/// Its swatch.
	chip:    NodeId,
	/// Its text node.
	text:    NodeId,
	/// The color.
	value:   Option<String>,
	/// The none label.
	none:    Option<String>,
	/// Recent colors.
	recent:  Vec<String>,
	/// The open picker.
	open:    Option<ColorPickerHandle>,
	/// A press on the well closed the picker: the click must not reopen it.
	toggled: bool,
}

/// The private binding sites of a well's button.
struct WellPress;
struct WellClick;

/// A mounted [`ColorWell`]: its `.cw` button, whose state it reads.
pub struct ColorWellHandle<A: 'static = ()> {
	/// The `.cw` button.
	root:   NodeId,
	/// The state's type.
	marker: PhantomData<fn() -> A>,
}

impl<A: 'static> Clone for ColorWellHandle<A> {
	fn clone(&self) -> Self {
		*self
	}
}

impl<A: 'static> Copy for ColorWellHandle<A> {}

impl<A: 'static> Handle for ColorWellHandle<A> {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl<A: 'static> ColorWellHandle<A> {
	/// The color.
	pub fn value(self, doc: &Document) -> Option<String> {
		doc.component_state::<ColorWell<()>>(self.root)
			.and_then(|s| s.value.clone())
	}

	/// Shows `value` (no callback runs).
	pub fn set_value(self, doc: &mut Document, value: Option<String>) {
		let _ = doc.update_component::<ColorWell<()>, _>(self.root, |_, s| s.value = value);
		render_well(doc, self.root);
	}

	/// The recent colors (newest first), to persist.
	pub fn recent(self, doc: &Document) -> Vec<String> {
		doc.component_state::<ColorWell<()>>(self.root)
			.map_or_default(|s| s.recent.clone())
	}

	/// Replaces the recent colors.
	pub fn set_recent(self, doc: &mut Document, recent: Vec<String>) {
		let _ = doc.update_component::<ColorWell<()>, _>(self.root, |_, s| s.recent = recent);
	}
}

impl ColorWellHandle<()> {
	/// Wraps an already-mounted [`ColorWell`] root (`.cw` button).
	pub const fn from_root(root: NodeId) -> Self {
		Self { root, marker: PhantomData }
	}
}

/// Shows the color of the well `root`.
fn render_well(ui: &mut Document, root: NodeId) {
	let Some((chip, text, value, none)) = ui
		.component_state::<ColorWell<()>>(root)
		.map(|s| (s.chip, s.text, s.value.clone(), s.none.clone()))
	else {
		return;
	};
	paint_well(ui, root, chip, text, value.as_deref(), none.as_deref());
}

/// Paints a well's swatch and label from its values.
fn paint_well(
	ui: &mut Document,
	root: NodeId,
	chip: NodeId,
	text: NodeId,
	value: Option<&str>,
	none: Option<&str>,
) {
	let empty = value.is_none();
	let label = value.or(none).unwrap_or("");
	if empty {
		ui.add_class(chip, "none");
	} else {
		ui.style(chip).var("--c", label);
		ui.remove_class(chip, "none");
	}
	ui.set_text(text, label);
	ui.toggle_class(root, "empty", empty);
}

/// Opens the picker under well `root`, keeping the well's recent colors.
fn well_open(doc: &mut Document, root: NodeId) {
	// Mount under the slot that owns the well (never the button itself), so
	// the picker retires with it; refuse a gone or detached slot.
	let Some(owner) = doc.parent(root).map(PopoverOwner::Node) else {
		return;
	};
	let Some(home) = overlay_home(doc, owner) else {
		return;
	};
	let Some((value, recent, none)) = doc
		.component_state::<ColorWell<()>>(root)
		.map(|s| (s.value.clone(), s.recent.clone(), s.none.clone()))
	else {
		return;
	};
	let mut props = ColorPicker::<()>::default().value(value).recent(recent);
	if let Some(none) = none {
		props = props.none(none);
	}
	props.invoker = Some(root);
	let restore = doc.focused();
	let pop = doc.mount_component::<ColorPicker<()>>(home.parent, props);
	doc.set_state(pop, WellRoot(root));
	doc.receive_action::<ColorPickerAction>(pop, well_picker_action);
	show_overlay(
		doc,
		pop,
		home.confine,
		aiden_ui::top_layer::LayerTier::Popover,
		aiden_ui::top_layer::InputTrap::None,
	);
	doc.set_layer_light_dismiss(pop, Some(root));
	place_picker(doc, pop, aiden_ui::top_layer::Anchor::Node(root));
	let _ = doc.update_component::<ColorWell<()>, _>(root, |_, s| {
		s.open = Some(ColorPickerHandle { root: pop, restore });
	});
}

/// The [`ColorPickerAction`] a well's picker reports: take the color on the
/// well recorded on the popover root ([`WellRoot`]).
fn well_picker_action(doc: &mut Document, node: NodeId, action: &ColorPickerAction) -> bool {
	let Some(root) = doc.state::<WellRoot>(node).map(|r| r.0) else {
		return false;
	};
	let Some(Some(open)) = doc.update_component::<ColorWell<()>, _>(root, |_, s| {
		s.open.take_if(|picker| picker.root == node)
	}) else {
		return false;
	};
	open.close(doc);
	match action {
		ColorPickerAction::Cancel => true,
		ColorPickerAction::Pick(color) => {
			let color = color.clone();
			let _ = doc.update_component::<ColorWell<()>, _>(root, |_, s| {
				if let Some(c) = &color {
					push_recent(&mut s.recent, c, RECENT_MAX);
				}
				s.value = color.clone();
			});
			render_well(doc, root);
			doc.emit(root, ColorWellAction::Change(color));
			true
		},
	}
}

impl RetainedComponent for ColorWell<()> {
	type Action = ColorWellAction;
	type Props<'a> = ColorWell<()>;
	type State = WellState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("colorwell", &COLOR_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: ColorWell<()>) -> (NodeId, WellState) {
		let root = doc.create(Tag::Button);
		doc.add_class(root, "cw");
		doc.set_attr(root, "part", "root");
		doc.set_attr(root, "aria-haspopup", "dialog");
		if let Some(l) = &props.label {
			doc.set_attr(root, "aria-label", l.clone());
			doc.set_attr(root, "title", l.clone());
		}
		let chip = doc.create(Tag::Span);
		doc.add_class(chip, "cp-sw");
		doc.set_attr(chip, "part", "swatch");
		doc.set_attr(chip, "aria-hidden", "true");
		doc.append(root, chip);
		let t = doc.create(Tag::Span);
		doc.add_class(t, "v");
		let text = doc.append_text(t, "");
		doc.append(root, t);
		let chev = Glyphs::of(doc).chev;
		super::decorative_icon(doc, chev, root);
		doc.append(parent, root);
		doc.bind_event::<WellPress, _>(root, EventKind::PointerDown, move |doc, _| {
			if let Some(Some(open)) = doc.update_component::<ColorWell<()>, _>(root, |_, s| {
				let open = s.open.take()?;
				s.toggled = true;
				Some(open)
			}) {
				open.close(doc);
			}
		});
		doc.bind_event::<WellClick, _>(root, EventKind::Click, move |doc, ev| {
			ev.stop();
			let toggled = doc
				.update_component::<ColorWell<()>, _>(root, |_, s| std::mem::take(&mut s.toggled))
				.unwrap_or(false);
			if toggled {
				return;
			}
			well_open(doc, root);
		});
		(root, WellState {
			chip,
			text,
			value: props.value.as_deref().and_then(parse_hex),
			none: props.none,
			recent: props.recent,
			open: None,
			toggled: false,
		})
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut WellState, props: ColorWell<()>) {
		if let Some(l) = &props.label {
			doc.set_attr(root, "aria-label", l.clone());
			doc.set_attr(root, "title", l.clone());
		} else {
			doc.remove_attr(root, "aria-label");
			doc.remove_attr(root, "title");
		}
		state.value = props.value.as_deref().and_then(parse_hex);
		state.none = props.none;
		state.recent = props.recent;
		paint_well(doc, root, state.chip, state.text, state.value.as_deref(), state.none.as_deref());
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut WellState) {
		paint_well(doc, root, state.chip, state.text, state.value.as_deref(), state.none.as_deref());
	}
}

#[cfg(test)]
mod tests {
	use aiden_ui::{Document, InputEvent, Key, Modifiers, Tag};

	use super::{ColorSpectrum, ColorSpectrumClasses, arrow, parse_hex, push_recent};

	#[test]
	fn hex_normalizes_short_and_long_forms() {
		assert_eq!(parse_hex("#ABC").as_deref(), Some("#aabbcc"));
		assert_eq!(parse_hex(" 3d6fff ").as_deref(), Some("#3d6fff"));
		assert_eq!(parse_hex("#3d6fff80").as_deref(), Some("#3d6fff80"));
		assert_eq!(parse_hex("f0a8").as_deref(), Some("#ff00aa88"));
		assert_eq!(parse_hex("#12345"), None);
		assert_eq!(parse_hex("#ggg"), None);
		assert_eq!(parse_hex(""), None);
	}

	#[test]
	fn recent_keeps_one_of_each_newest_first() {
		let mut r = vec!["#111111".to_owned(), "#222222".to_owned(), "#333333".to_owned()];
		push_recent(&mut r, "#222222", 3);
		assert_eq!(r, ["#222222", "#111111", "#333333"]);
		push_recent(&mut r, "#444444", 3);
		assert_eq!(r, ["#444444", "#222222", "#111111"]);
	}

	#[test]
	fn arrows_keep_the_column_and_clamp_short_rows() {
		let mut doc = Document::new();
		let mut n = || doc.create(Tag::Div);
		let rows = vec![vec![n()], vec![n(), n(), n()], vec![n(), n()]];
		assert_eq!(arrow(&rows, (0, 0), Key::Down), Some((1, 0)));
		assert_eq!(arrow(&rows, (1, 2), Key::Down), Some((2, 1)));
		assert_eq!(arrow(&rows, (1, 2), Key::Right), Some((2, 0)));
		assert_eq!(arrow(&rows, (1, 0), Key::Left), Some((0, 0)));
		assert_eq!(arrow(&rows, (2, 1), Key::Down), None);
		assert_eq!(arrow(&rows, (0, 0), Key::Up), None);
	}

	#[test]
	fn arrow_keys_move_the_spectrum_point() {
		let mut doc = Document::new();
		crate::install(&mut doc, &[&crate::testing::GEIST]);
		doc.set_viewport(800.0, 600.0, 1.0);
		let body = doc.body();
		let root = doc.mount_component::<ColorSpectrum<()>>(
			body,
			ColorSpectrum::new(ColorSpectrumClasses::default()),
		);
		doc.update(0.0);
		let field = doc
			.children(root)
			.iter()
			.copied()
			.find(|&n| doc.attr(n, "role").and_then(|v| v.text()).as_deref() == Some("slider"))
			.expect("the spectrum has a slider");
		doc.focus(field);
		doc.handle_input(InputEvent::KeyDown {
			key:      Key::Right,
			mods:     Modifiers::default(),
			repeat:   false,
			physical: Default::default(),
		});
		doc.update(0.0);
		let point = doc
			.component_state::<ColorSpectrum<()>>(root)
			.and_then(|s| s.point);
		assert!(
			point.is_some_and(|p| (p.x - 216.0).abs() < 0.01),
			"→ moves the hue six degrees and retains the lightness, got {point:?}"
		);
	}
}
