//! `ui.slider`: aiden-kit's discrete [`Slider`] on a keyed node. The kit
//! owns its pointer drag, its keys (←/→, Home, End), its `role=slider`
//! semantics and its look; the instance hears each step the slider moves to
//! as `step` and the step a press, drag or key ended on as `change`, both
//! with the 0-based step as their value. Steps may carry the numbers they
//! stand for, which the track then reports as its `aria-value*` range.
use serde::{Deserialize, Serialize};
use aiden_kit::{Slider, SliderAction, SliderHandle};
use aiden_ui::{Document, NodeId};

use super::{Events, Listener, UiEvent, emit};

/// Most steps one slider takes.
pub const MAX_STEPS: usize = 1001;
/// Longest label or step text, in bytes.
const MAX_TEXT: usize = 128;
/// Longest step number, in bytes.
const MAX_NUMBER: usize = 32;

/// A slider's accessible name, each step's text (low to high), the step it
/// shows (0-based) and whether it is disabled.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SliderSpec {
	/// Accessible name.
	pub label:    String,
	/// Each step's text, low to high (shown beside the track, spoken as its
	/// value).
	pub steps:    Vec<String>,
	/// The step shown, 0-based.
	pub value:    u32,
	/// Dimmed, out of the Tab order, deaf to the pointer and the keys.
	pub disabled: bool,
	/// The number each step stands for (`aria-valuemin`, `aria-valuemax`,
	/// `aria-valuenow`); empty leaves the track's range in steps.
	pub values:   Vec<String>,
}
impl SliderSpec {
	pub(super) fn validate(&self) -> Result<(), String> {
		if self.steps.is_empty() || self.steps.len() > MAX_STEPS {
			return Err(format!("a slider takes 1 to {MAX_STEPS} steps"));
		}
		if self.label.len() > MAX_TEXT || self.steps.iter().any(|s| s.len() > MAX_TEXT) {
			return Err("slider text too long".into());
		}
		if !self.values.is_empty()
			&& (self.values.len() != self.steps.len()
				|| self
					.values
					.iter()
					.any(|v| v.len() > MAX_NUMBER || v.parse::<f64>().map_or(true, |x| !x.is_finite())))
		{
			return Err("slider values are one finite number per step".into());
		}
		if self.value as usize >= self.steps.len() {
			return Err("slider value out of range".into());
		}
		Ok(())
	}

	/// The op's budget cost beyond its key.
	pub(super) fn weight(&self) -> usize {
		self.label.len()
			+ self.steps.iter().map(String::len).sum::<usize>()
			+ self.values.iter().map(String::len).sum::<usize>()
	}

	fn mount(&self, doc: &mut Document, parent: NodeId) -> SliderHandle {
		let props = Slider::new(self.label.clone(), self.steps.clone())
			.values(self.values.clone())
			.value(self.value as usize)
			.disabled(self.disabled);
		let root = doc.mount_component::<Slider>(parent, props);
		doc.component_state::<Slider>(root)
			.expect("mounted slider")
			.handle()
	}
}

/// Routes the native control's actions to the instance owning its key.
struct Route {
	key:      String,
	events:   Events,
	listener: Option<Listener>,
}

fn route(doc: &mut Document, node: NodeId, action: &SliderAction) -> bool {
	let (name, step) = match *action {
		SliderAction::Input(i) => ("step", i),
		SliderAction::Commit(i) => ("change", i),
	};
	let Some((ev, events, listener)) = doc.state::<Route>(node).map(|r| {
		(UiEvent::named(&r.key, name, &step.to_string()), r.events.clone(), r.listener.clone())
	}) else {
		return false;
	};
	emit(doc, &events, &listener, &ev);
	true
}

/// A mounted slider and the configuration that defines its steps.
pub(super) struct Live {
	control: SliderHandle,
	spec:    SliderSpec,
}
impl Live {
	pub(super) fn mount(
		doc: &mut Document,
		n: NodeId,
		key: &str,
		spec: &SliderSpec,
		events: Events,
		listener: Option<Listener>,
	) -> Self {
		doc.set_state(n, Route { key: key.to_owned(), events, listener });
		doc.receive_action::<SliderAction>(n, route);
		Self { control: spec.mount(doc, n), spec: spec.clone() }
	}

	pub(super) fn update(&mut self, doc: &mut Document, n: NodeId, spec: &SliderSpec) {
		if spec.label == self.spec.label
			&& spec.steps == self.spec.steps
			&& spec.disabled == self.spec.disabled
			&& spec.values == self.spec.values
		{
			self.control.set_value(doc, spec.value as usize);
			return;
		}
		let focused = doc.focused() == Some(self.control.track);
		doc.remove(self.control.root);
		self.control = spec.mount(doc, n);
		if focused && !spec.disabled {
			doc.focus(self.control.track);
		}
		self.spec.clone_from(spec);
	}
}
