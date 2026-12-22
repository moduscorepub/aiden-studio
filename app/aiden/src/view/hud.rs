//! Live appearance controls from the palette, one [`Panel`] at a time.
//!
//! A glass card at the top of the window, in the manner of macOS's
//! brightness HUD, with one slider per knob of its panel: the glass's
//! opacity ([`Settings::opacity`]) and blur ([`Settings::blur`]), or the
//! pane cards' gaps between them ([`Settings::pane_gap`]) and at the
//! window's edges ([`Settings::edge_gap`]), or the color adjustments
//! shared with Settings ([`super::colors`]).
//!
//! ←/→ step the focused slider (5 %, 4 pt or 1 px, ⌥ by 1), Home/End go to
//! its ends and ↑/↓ move between the sliders; a press on a track sets it and
//! a drag follows the pointer. Each change shows at once and is saved (a drag
//! when it ends); Esc, ↵ or a press outside the HUD dismisses it.
//!
//! Liquid Glass blurs through the system vibrancy, which has no radius, so
//! a blur change there switches the material to [`Material::Clear`], whose
//! window-server blur takes it.

use std::borrow::Cow;

use aiden_i18n::tr;
use aiden_kit::{
	Popover, PopoverDismiss, PopoverFocus, PopoverHandle, Slider, SliderAction, SliderHandle,
};
use aiden_ui::{
	Document, Event, EventKind, Key, NodeId, PointerButton, RetainedComponent, Tag, ui,
};
use aiden_studio_icons::Icon;

use super::{Aiden, palette, picker, shell, stage};
use crate::settings::{
	DEFAULT_BLUR, Density, FIXED_BLUR, Layout, MAX_BLUR, MAX_GAP, Material, Settings,
};

/// Tick marks under each bar: every tenth of its range.
const TICKS: usize = 11;

/// The knobs the HUD shows together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
	/// The window glass: [`Knob::Opacity`] and [`Knob::Blur`].
	Glass,
	/// The pane cards' spacing: [`Knob::PaneGap`] and [`Knob::EdgeGap`].
	Gaps,
	/// Window-wide color adjustments.
	Colors,
}

impl Panel {
	/// The name `state` reports it by.
	const fn name(self) -> &'static str {
		match self {
			Self::Glass => "glass",
			Self::Gaps => "gaps",
			Self::Colors => "colors",
		}
	}

	fn title(self) -> Cow<'static, str> {
		match self {
			Self::Glass => tr!("stage.glass.glass"),
			Self::Gaps => tr!("stage.gaps.gaps"),
			Self::Colors => tr!("prefs.appearance.color_adjustments"),
		}
	}
}

/// A setting the HUD slides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
	/// [`Settings::opacity`], 0–100 %.
	Opacity,
	/// [`Settings::blur`], 0–[`MAX_BLUR`] pt; off/on ([`DEFAULT_BLUR`]) where
	/// [`FIXED_BLUR`].
	Blur,
	/// [`Settings::pane_gap`], 0–[`MAX_GAP`] px.
	PaneGap,
	/// [`Settings::edge_gap`], 0–[`MAX_GAP`] px.
	EdgeGap,
}

impl Knob {
	const fn panel(self) -> Panel {
		match self {
			Self::Opacity | Self::Blur => Panel::Glass,
			Self::PaneGap | Self::EdgeGap => Panel::Gaps,
		}
	}

	const fn pair(self) -> [Self; 2] {
		match self {
			Self::Opacity | Self::Blur => [Self::Opacity, Self::Blur],
			Self::PaneGap | Self::EdgeGap => [Self::PaneGap, Self::EdgeGap],
		}
	}

	fn label(self) -> Cow<'static, str> {
		match self {
			Self::Opacity => tr!("stage.glass.opacity"),
			Self::Blur => tr!("stage.glass.blur"),
			Self::PaneGap => tr!("stage.gaps.between_panes"),
			Self::EdgeGap => tr!("stage.gaps.at_the_edges"),
		}
	}

	/// The largest value.
	const fn max(self) -> u8 {
		match self {
			Self::Opacity => 100,
			Self::Blur if FIXED_BLUR => DEFAULT_BLUR,
			Self::Blur => MAX_BLUR,
			Self::PaneGap | Self::EdgeGap => MAX_GAP,
		}
	}

	/// Whether the slider only has its two ends (on/off).
	const fn binary(self) -> bool {
		matches!(self, Self::Blur) && FIXED_BLUR
	}

	/// A keyboard step (⌥ steps by 1).
	fn step(self) -> i16 {
		match self {
			Self::Opacity => 5,
			Self::Blur if FIXED_BLUR => i16::from(DEFAULT_BLUR),
			Self::Blur => 4,
			Self::PaneGap | Self::EdgeGap => 1,
		}
	}

	/// The setting's value as this window shows it.
	fn get(self, app: &Aiden) -> u8 {
		let s = &app.session.settings;
		match self {
			Self::Opacity => s.opacity,
			Self::Blur if FIXED_BLUR && s.blur > 0 => DEFAULT_BLUR,
			Self::Blur => s.blur,
			Self::PaneGap => s.gaps(shell::layout(app)).pane,
			Self::EdgeGap => s.gaps(shell::layout(app)).edge,
		}
	}

	/// Whether the window's look ignores it: any glass knob on Solid, blur
	/// on Liquid Glass, the gaps without pane cards.
	fn off(self, app: &Aiden) -> bool {
		let s = &app.session.settings;
		match self {
			Self::Opacity => s.material == Material::Solid,
			Self::Blur => s.material != Material::Clear,
			Self::PaneGap | Self::EdgeGap => !cards(app),
		}
	}

	/// The value as the HUD reads it: `60%`, `64 pt`, `Off`, `8 px`.
	fn text(self, v: u8) -> String {
		match self {
			Self::Opacity => format!("{v}%"),
			Self::Blur if v == 0 => tr!("stage.glass.off").into_owned(),
			Self::Blur if FIXED_BLUR => tr!("stage.glass.on").into_owned(),
			Self::Blur => format!("{v} pt"),
			Self::PaneGap | Self::EdgeGap => format!("{v} px"),
		}
	}

	/// Kit steps are one unit apart, except for a platform's off/on blur.
	fn step_value(self, step: usize) -> u8 {
		if self.binary() && step != 0 {
			DEFAULT_BLUR
		} else {
			u8::try_from(step).expect("HUD slider step")
		}
	}

	/// Sets the setting to `v`.
	const fn set(self, s: &mut Settings, v: u8) {
		match self {
			Self::Opacity => s.opacity = v,
			Self::Blur => s.blur = v,
			Self::PaneGap => s.pane_gap = Some(v),
			Self::EdgeGap => s.edge_gap = Some(v),
		}
	}
}

/// Whether the window's panes are cards with gaps: Tiles, or the Islands
/// density (`styles/style.css`).
fn cards(app: &Aiden) -> bool {
	shell::layout(app) == Some(Layout::Tiles) || app.session.settings.density == Density::Islands
}

/// The overlay owns focus restoration and the lifetime of both controls.
pub struct Hud {
	layer: Option<PopoverHandle>,
	panel: Panel,
}

impl Default for Hud {
	fn default() -> Self {
		Self { layer: None, panel: Panel::Glass }
	}
}

/// The Glass HUD's label, endpoints and ticked level, shared with Settings.
/// A kit slider mounted in `track` owns the whole hit area, ticks included.
#[derive(Clone, Copy)]
pub(super) struct Level {
	pub root:  NodeId,
	pub track: NodeId,
	pub value: NodeId,
}

impl Level {
	pub fn mount(doc: &mut Document, parent: NodeId, label: &str, icon: Option<Icon>) -> Self {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		let [mut track, mut value, mut lo, mut hi] = [NodeId::default(); 4];
		ui!(patch doc, root =>
			<div class="tn-op-knob" class:color={icon.is_some()}>
				<div class="tn-op-label">
					<span class="nm">{label}</span>
					<span ref={&mut value} class="v"/>
				</div>
				<div class="tn-op-row">
					<i ref={&mut lo} class="tn-op-end lo" aria-hidden="true"/>
					<div ref={&mut track} class="tn-op-track">
						<div class="tn-op-ticks" aria-hidden="true">
							for i in 0..TICKS, key = i {
								<i/>
							}
						</div>
					</div>
					<i ref={&mut hi} class="tn-op-end hi" aria-hidden="true"/>
				</div>
			</div>
		);
		if let Some(icon) = icon {
			for end in [lo, hi] {
				aiden_kit::decorative_icon(doc, icon, end);
			}
		}
		Self { root, track, value }
	}
}

/// The HUD supplies its own skin and keyboard increments. The kit owns
/// pointer capture, stepping on the bar, and ending or cancelling a drag.
struct HudSlider {
	level:  Level,
	handle: SliderHandle,
}

struct Slide<'a> {
	knob:  Knob,
	value: u8,
	chip:  &'a str,
	focus: bool,
	off:   bool,
}

impl Slide<'_> {
	fn step(&self) -> usize {
		if self.knob.binary() {
			usize::from(self.value != 0)
		} else {
			usize::from(self.value)
		}
	}

	fn apply(&self, doc: &mut Document, slider: &HudSlider) {
		let HudSlider { handle, level } = slider;
		handle.set_value(doc, self.step());
		let text = self.knob.text(self.value);
		doc.set_text(level.value, &text);
		doc.toggle_class(level.root, "off", self.off);
		doc.set_attr(handle.track, "aria-valuetext", format!("{text}, {}", self.chip));
		if self.focus {
			doc.focus(handle.track);
		}
	}
}

impl RetainedComponent for HudSlider {
	type Action = SliderAction;
	type Props<'a> = Slide<'a>;
	type State = Self;

	fn mount(doc: &mut Document, parent: NodeId, props: Slide<'_>) -> (NodeId, Self) {
		let knob = props.knob;
		let level = Level::mount(doc, parent, &knob.label(), None);
		doc.toggle_class(level.root, "blur", knob == Knob::Blur);
		doc.toggle_class(level.root, "gap", knob.panel() == Panel::Gaps);
		let max = if knob.binary() {
			1
		} else {
			usize::from(knob.max())
		};
		let steps = (0..=max).map(|i| knob.text(knob.step_value(i))).collect();
		let mut slider: Slider = Slider::new(knob.label(), steps).value(props.step());
		if knob.binary() {
			slider = slider.values(vec!["0".to_owned(), DEFAULT_BLUR.to_string()]);
		}
		let handle = slider.render(doc, level.track);
		doc.on_capture(handle.root, EventKind::KeyDown, move |doc, ev| keydown(doc, ev, knob));
		if knob == Knob::Blur {
			// A press on the existing step emits no Input, but still takes
			// blur away from Liquid Glass immediately, before the lift.
			doc.on_capture(handle.root, EventKind::PointerDown, move |doc, ev| {
				if ev.button == PointerButton::Primary {
					super::defer(doc, move |app| {
						if app.session.settings.material == Material::Glass {
							let value = knob.step_value(handle.value(&app.ui));
							preview(app, knob, value);
						}
					});
				}
			});
		}
		let slider = Self { level, handle };
		props.apply(doc, &slider);
		(level.root, slider)
	}

	fn patch(doc: &mut Document, _: NodeId, slider: &mut Self, props: Slide<'_>) {
		props.apply(doc, slider);
	}
}

/// Initializes the HUD, which is mounted when opened.
pub fn mount(app: &mut Aiden) {
	app.hud = Hud::default();
}

/// Mounts the HUD for `panel` in a registered overlay.
fn build(app: &mut Aiden, panel: Panel) {
	let ui = &mut app.ui;
	let layer = Popover::new()
		.dismiss(PopoverDismiss::Modal)
		.focus(PopoverFocus::Restore)
		.role("dialog", panel.title())
		.open_window_with(ui, |doc| super::defer(doc, close));
	let root = layer.root;
	if let Some(backdrop) = ui.parent(root) {
		ui.set_attr(backdrop, "id", "hud");
		ui.add_class(backdrop, "tn-op-layer");
	}
	ui.set_focus_boundary(root, true);
	app.hud = Hud { layer: Some(layer), panel };
}

/// Whether the HUD shows.
pub const fn is_open(app: &Aiden) -> bool {
	app.hud.layer.is_some()
}

/// The panel showing (`glass`, `gaps`, `colors`), for the world state.
pub fn state(app: &Aiden) -> Option<&'static str> {
	is_open(app).then(|| app.hud.panel.name())
}

/// Shows the HUD on the current settings, `knob`'s panel with its slider
/// focused; another panel showing closes first.
pub fn open(app: &mut Aiden, knob: Knob) {
	present(app, knob.panel());
	show(app, Some(knob));
}

/// Opens the color sliders with the window visible behind them.
pub fn open_colors(app: &mut Aiden) {
	present(app, Panel::Colors);
}

fn present(app: &mut Aiden, panel: Panel) {
	super::menus::close(app);
	palette::close(app);
	if is_open(app) && app.hud.panel != panel {
		close(app);
	}
	if !is_open(app) {
		build(app, panel);
		if panel == Panel::Colors {
			show(app, None);
		}
	}
}

/// Hides the HUD and gives the focus back to the terminal.
pub fn close(app: &mut Aiden) {
	let Some(layer) = app.hud.layer.take() else {
		return;
	};
	layer.close(&mut app.ui);
	app.render();
	let focused = app.ui.focused();
	stage::return_focus(app, focused);
}

/// Patch both controls in place, moving focus only on a navigation request.
fn show(app: &mut Aiden, focus: Option<Knob>) {
	let Hud { layer: Some(layer), panel } = app.hud else {
		return;
	};
	let s = &app.session.settings;
	let (chip, note) = match panel {
		Panel::Glass | Panel::Colors => (
			match s.material {
				Material::Glass => tr!("stage.glass.liquid_glass"),
				Material::Clear => tr!("stage.glass.clear"),
				Material::Solid => tr!("stage.glass.solid"),
			},
			(panel == Panel::Glass && s.material == Material::Glass)
				.then(|| tr!("stage.glass.liquid_glass_blurs_on_its_own_moving")),
		),
		Panel::Gaps => (
			if shell::layout(app) == Some(Layout::Tiles) {
				Layout::Tiles.localized_label()
			} else {
				s.density.localized_label()
			},
			(!cards(app)).then(|| tr!("stage.gaps.only_cards")),
		),
	};
	let pair = match panel {
		Panel::Glass => Some(Knob::Opacity.pair()),
		Panel::Gaps => Some(Knob::PaneGap.pair()),
		Panel::Colors => None,
	};
	let knobs = pair.map(|pair| pair.map(|knob| (knob, knob.get(app), knob.off(app))));
	let mut reset = NodeId::default();
	let ui = &mut app.ui;
	ui!(patch ui, layer.root =>
		<div class:tn-op={true} class:tn-colors={panel == Panel::Colors}>
			<div class="tn-op-head">
				<span class="tn-op-t">{panel.title()}</span>
				<span class="tn-op-chip">{&*chip}</span>
				if panel == Panel::Colors {
					<button ref={&mut reset} class="btn quiet sm tn-color-reset"
						aria-label={tr!("core.commands.reset_colors")} title={tr!("core.commands.reset_colors")}>
						<i:undo/>
					</button>
				}
			</div>
			for (knob, value, off) in knobs.into_iter().flatten(), key = knob as u8 {
				<HudSlider props={Slide { knob, value, chip: &chip, focus: focus == Some(knob), off }}
					on:action={move |doc, _, action: &SliderAction| {
						let action = *action;
						super::defer(doc, move |app| {
							match action {
								SliderAction::Input(i) => preview(app, knob, knob.step_value(i)),
								SliderAction::Commit(_) => commit(app),
							}
						});
						true
					}}/>
			}
			if let Some(note) = note {
				<div class="tn-op-note">{&*note}</div>
			}
		</div>
	);
	if panel == Panel::Colors {
		super::colors::hud(ui, layer.root, s.color_adjustments, reset);
	}
}

/// Sets `knob` to `v` on the window (unsaved); a blur change on Liquid Glass
/// switches the material to Clear.
fn preview(app: &mut Aiden, knob: Knob, v: u8) {
	let v = v.min(knob.max());
	let to_clear = knob == Knob::Blur && app.session.settings.material == Material::Glass;
	if knob.get(app) == v && !to_clear {
		return;
	}
	let s = &mut app.session.settings;
	knob.set(s, v);
	if to_clear {
		s.material = Material::Clear;
	}
	app.session.settings_changed();
	if to_clear {
		app.render();
	} else {
		picker::sync_style(app);
	}
	show(app, None);
}

/// Saves the settings and re-renders.
fn commit(app: &mut Aiden) {
	app.session.save_settings();
	app.render();
}

/// ←/→ and Home/End set `knob`, ↑/↓ (Tab, ⇧Tab) move to the panel's other
/// slider, Esc and ↵ dismiss.
fn keydown(doc: &mut Document, ev: &mut Event, knob: Knob) {
	let Some(key) = ev.key else {
		return;
	};
	if ev.mods.primary || ev.mods.secondary {
		return;
	}
	if !matches!(
		key,
		Key::Left | Key::Right | Key::Home | Key::End | Key::Up | Key::Down | Key::Enter
	) && !(key == Key::Tab && !ev.mods.alt)
	{
		return;
	}
	ev.prevent();
	ev.stop();
	let alt = ev.mods.alt;
	super::defer(doc, move |app| key_step(app, knob, key, alt));
}

fn key_step(app: &mut Aiden, knob: Knob, key: Key, alt: bool) {
	let step = if alt && !knob.binary() {
		1
	} else {
		knob.step()
	};
	let now = i16::from(knob.get(app));
	let max = i16::from(knob.max());
	let [first, second] = knob.pair();
	let to = match key {
		Key::Left => now - step,
		Key::Right => now + step,
		Key::Home => 0,
		Key::End => max,
		Key::Up => {
			show(app, Some(first));
			return;
		},
		Key::Down => {
			show(app, Some(second));
			return;
		},
		Key::Tab => {
			show(app, Some(if knob == first { second } else { first }));
			return;
		},
		Key::Enter => {
			close(app);
			return;
		},
		_ => return,
	};
	preview(app, knob, u8::try_from(to.clamp(0, max)).unwrap_or(u8::MAX));
	commit(app);
}
