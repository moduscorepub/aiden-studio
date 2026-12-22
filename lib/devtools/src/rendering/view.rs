//! The drawer's Rendering tab: the overlay options (paint and layout
//! flashing, layer borders, the frame-rate HUD) as checkboxes with what
//! each shows, and the emulated media features as dropdowns.

use aiden_i18n::tr;
use aiden_kit::{CheckAction, Checkbox, CheckboxHandle, Select, SelectAction};
use aiden_ui::{Document, NodeId, Tag, ui};
use aiden_window::Emulation;

use super::{Flag, Request};
use crate::{
	link::{DrawerTab, Request as Top},
	perf::view::{el, text},
	view::{FrontState, Hosts, with_front},
};

/// An emulated media feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Feature {
	/// `prefers-color-scheme`.
	ColorScheme,
	/// `prefers-reduced-motion`.
	ReducedMotion,
	/// `prefers-reduced-transparency`; available with `reduce-transparency`.
	#[cfg(feature = "reduce-transparency")]
	ReducedTransparency,
	/// `prefers-contrast`.
	Contrast,
	/// Differentiate Without Color.
	Differentiate,
	/// The window's key focus.
	Focused,
}

impl Feature {
	/// Every feature, in the tab's order.
	const ALL: &'static [Self] = &[
		Self::ColorScheme,
		Self::ReducedMotion,
		#[cfg(feature = "reduce-transparency")]
		Self::ReducedTransparency,
		Self::Contrast,
		Self::Differentiate,
		Self::Focused,
	];

	/// Its label (the media feature's name).
	fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::ColorScheme => "prefers-color-scheme".into(),
			Self::ReducedMotion => "prefers-reduced-motion".into(),
			#[cfg(feature = "reduce-transparency")]
			Self::ReducedTransparency => "prefers-reduced-transparency".into(),
			Self::Contrast => "prefers-contrast".into(),
			Self::Differentiate => tr!("rendering.differentiate_without_color"),
			Self::Focused => tr!("rendering.focused_page"),
		}
	}

	/// The choices' labels for `Some(true)` and `Some(false)`.
	fn choices(self) -> [std::borrow::Cow<'static, str>; 2] {
		match self {
			Self::ColorScheme => [tr!("rendering.choice_dark"), tr!("rendering.choice_light")],
			Self::ReducedMotion => {
				[tr!("rendering.choice_reduce"), tr!("rendering.choice_no_preference")]
			},
			#[cfg(feature = "reduce-transparency")]
			Self::ReducedTransparency => {
				[tr!("rendering.choice_reduce"), tr!("rendering.choice_no_preference")]
			},
			Self::Contrast => [tr!("rendering.choice_more"), tr!("rendering.choice_no_preference")],
			Self::Differentiate => [tr!("rendering.choice_on"), tr!("rendering.choice_off")],
			Self::Focused => [tr!("rendering.choice_focused"), tr!("rendering.choice_unfocused")],
		}
	}

	/// The field of `media` it sets.
	const fn field(self, media: &mut Emulation) -> &mut Option<bool> {
		match self {
			Self::ColorScheme => &mut media.dark,
			Self::ReducedMotion => &mut media.reduce_motion,
			#[cfg(feature = "reduce-transparency")]
			Self::ReducedTransparency => &mut media.reduce_transparency,
			Self::Contrast => &mut media.increase_contrast,
			Self::Differentiate => &mut media.differentiate_without_color,
			Self::Focused => &mut media.focused,
		}
	}
}

/// The mounted Rendering tab.
pub struct Panel {
	/// Its root element.
	pub root: NodeId,
	/// One checkbox per [`Flag`].
	flags:    Vec<CheckboxHandle>,
	/// One dropdown root per [`Feature`].
	features: Vec<NodeId>,
	/// The model version last rendered.
	seen:     u64,
}

impl Panel {
	/// Mounts the panel into its host.
	pub fn mount(ui: &mut Document, hosts: &Hosts) -> Self {
		let host = hosts.drawer(DrawerTab::Rendering);
		let (mut options, mut emulation) = Default::default();
		let root = ui!(retain ui, host =>
			<div class="dt-rendering">
				<section ref={&mut options} class="rnd-sec" aria-label={tr!("rendering.overlays")}>
					<h3 class="rnd-h">{tr!("rendering.overlays")}</h3>
				</section>
				<section ref={&mut emulation} class="rnd-sec" aria-label={tr!("rendering.emulation")}>
					<div class="rnd-hrow">
						<h3 class="rnd-h">{tr!("rendering.emulate_media_features")}</h3>
						<button class="rnd-reset" title={tr!("rendering.follow_the_system_again")}
							on:click={|doc, _| with_front(doc, |_, dt| {
								dt.send(Top::Rendering(Request::Emulate(Emulation::default())));
							})}>{tr!("rendering.reset")}</button>
					</div>
				</section>
			</div>
		);
		let flags = Flag::ALL
			.iter()
			.map(|&flag| {
				let item = el(ui, options, Tag::Div, "rnd-opt");
				let root = ui.mount_component::<Checkbox<()>>(
					item,
					Checkbox::<()>::default().label(flag.label()),
				);
				ui.on_action::<CheckAction>(root, move |doc, action| {
					let CheckAction::Changed(on) = *action;
					with_front(doc, |_, dt| dt.send(Top::Rendering(Request::Set(flag, on))));
					true
				});
				text(ui, item, "rnd-desc", &flag.description());
				CheckboxHandle { root }
			})
			.collect();
		let features = Feature::ALL
			.iter()
			.map(|&feature| {
				let row = el(ui, emulation, Tag::Div, "rnd-row");
				text(ui, row, "rnd-label", &feature.label());
				let [on, off] = feature.choices();
				let root = ui.mount_component::<Select>(
					row,
					Select::default()
						.option("none".to_owned(), tr!("rendering.no_emulation"))
						.option("true".to_owned(), on)
						.option("false".to_owned(), off)
						.value("none".to_owned())
						.label(tr!("rendering.emulate", feature = feature.label()))
						.sm(true),
				);
				ui.on_action::<SelectAction>(root, move |doc, action| {
					let SelectAction::Change(value) = action;
					let picked = match value.as_str() {
						"true" => Some(true),
						"false" => Some(false),
						_ => None,
					};
					with_front(doc, |_, dt| {
						let mut media = dt.model().rendering.media;
						*feature.field(&mut media) = picked;
						dt.send(Top::Rendering(Request::Emulate(media)));
					});
					true
				});
				root
			})
			.collect();
		Self { root, flags, features, seen: u64::MAX }
	}

	/// Renders what the agent published.
	pub(crate) fn render(ui: &mut Document, dt: &mut FrontState) {
		if !dt.view().drawer_shows(DrawerTab::Rendering) {
			return;
		}
		let (version, flags, mut media) = {
			let model = dt.model();
			let m = &model.rendering;
			(m.version, m.flags, m.media)
		};
		let p = &mut dt.panels.rendering;
		if p.seen == version {
			return;
		}
		p.seen = version;
		for (check, flag) in p.flags.iter().zip(Flag::ALL) {
			check.set_state(ui, flags.get(flag));
		}
		for (&select, feature) in p.features.iter().zip(Feature::ALL) {
			let value = match *feature.field(&mut media) {
				Some(true) => "true",
				Some(false) => "false",
				None => "none",
			};
			Select::set_value(ui, select, Some(value.to_owned()));
		}
	}
}
