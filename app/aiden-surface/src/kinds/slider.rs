//! Surface slider props and change-event mapping.

use serde_json::{Value, json};
use aiden_kit::{RangeFormat, RangeSlider, RangeSpec, slider_decimals, slider_default_step};
use aiden_term::Node;
use aiden_ui::EventKind;

use crate::{
	kinds::button,
	props::Props,
	view::{Cx, Mounted, Pass, State},
};

const STEP_TICKS: usize = 40;
const MAX_TICKS: usize = 100;
const MAX_DECIMALS: usize = 6;

fn spec(p: Props<'_>) -> RangeSpec {
	let min = p.num("min").unwrap_or(0.0);
	let max = p.num("max").unwrap_or(100.0).max(min);
	let given = p.num("step").filter(|s| *s > 0.0);
	let step = given.unwrap_or_else(|| slider_default_step(max - min));
	let decimals = slider_decimals(step)
		.max(slider_decimals(min))
		.min(MAX_DECIMALS);
	let format = match p.str("format") {
		Some("percent") => RangeFormat::Percent,
		Some("duration") => RangeFormat::Duration,
		_ => RangeFormat::Number,
	};
	let mut spec = RangeSpec {
		min,
		max,
		step,
		decimals,
		format,
		unit: p.str("unit").unwrap_or_default().trim().to_owned(),
		range: p.arr("value").len() >= 2,
		accent: p.str("variant") == Some("accent"),
		disabled: button::disabled(p).is_some(),
		ticks: Vec::new(),
	};
	spec.ticks = ticks(&spec, p.get("ticks"), given.is_some());
	spec
}

/// Tick fractions for the `ticks` prop.
fn ticks(spec: &RangeSpec, prop: Option<&Value>, stepped: bool) -> Vec<f64> {
	let span = spec.max - spec.min;
	if span <= 0.0 {
		return Vec::new();
	}
	let every_step = |cap: usize| {
		let n = (span / spec.step + 1e-9).floor();
		if n < 1.0 || n > cap as f64 {
			return Vec::new();
		}
		let n = n as usize;
		let mut out: Vec<f64> = (0..=n).map(|i| i as f64 * spec.step / span).collect();
		if out.last().is_some_and(|l| *l < 1.0 - 1e-9) {
			out.push(1.0);
		}
		out
	};
	match prop {
		None | Some(Value::Null) if spec.accent && stepped => every_step(STEP_TICKS),
		Some(Value::Bool(true)) => every_step(MAX_TICKS),
		Some(Value::Number(n)) => {
			let n = n.as_f64().unwrap_or(0.0).floor();
			if !(1.0..=MAX_TICKS as f64).contains(&n) {
				return Vec::new();
			}
			let n = n as usize;
			(0..=n).map(|i| i as f64 / n as f64).collect()
		},
		Some(Value::Array(values)) => values
			.iter()
			.filter_map(Value::as_f64)
			.filter(|v| (spec.min..=spec.max).contains(v))
			.take(MAX_TICKS)
			.map(|v| (v - spec.min) / span)
			.collect(),
		_ => Vec::new(),
	}
}

/// Reads one value or two ordered values; absent, uses the bounds.
fn value(spec: &RangeSpec, p: Props<'_>) -> [f64; 2] {
	let num = |v: Option<&Value>| v.and_then(Value::as_f64).filter(|v| v.is_finite());
	if spec.range {
		let vals = p.arr("value");
		let a = spec.snap(num(vals.first()).unwrap_or(spec.min));
		let b = spec.snap(num(vals.get(1)).unwrap_or(spec.max));
		[a.min(b), a.max(b)]
	} else {
		let v = spec.snap(num(p.get("value")).unwrap_or(spec.min));
		[v, v]
	}
}

/// `v` as JSON: an integer when it is whole (Lua tells them apart).
fn number(v: f64) -> Value {
	if v.fract() == 0.0 && v.abs() < 9e15 {
		Value::from(v as i64)
	} else {
		json!(v)
	}
}

/// Slider values as an event's `value`: one number, or `[lo, hi]`.
fn event_value(range: bool, vals: [f64; 2]) -> Value {
	if range {
		json!([number(vals[0]), number(vals[1])])
	} else {
		number(vals[0])
	}
}

/// A slider node's kind state: the kit's slider and whether its program
/// asked for `input` events while dragging (the `input` prop).
#[derive(Default)]
struct Live {
	slider: RangeSlider,
	inputs: bool,
}

/// What a press or drag that `moved` slider `id` sends its program, when it
/// asked for `input` events.
fn send_input(st: &mut State, id: &str, moved: Option<[f64; 2]>) {
	let Some(m) = st.nodes.get_mut(id) else {
		return;
	};
	let live = m.state::<Live>();
	let Some(vals) = moved.filter(|_| live.inputs) else {
		return;
	};
	let value = event_value(live.slider.is_range(), vals);
	st.event(json!({ "ev": "input", "id": id, "value": value }));
	st.dirty = true;
}

/// Builds or patches a slider.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	let root = m.el;
	if pass.first {
		let slider = RangeSlider::mount(cx.ui, root, "sf-slider");
		let track = slider.track();
		m.state::<Live>().slider = slider;
		let id = node.id().to_owned();
		let down = id.clone();
		cx.on(track, EventKind::PointerDown, move |st, ui, ev| {
			let enabled = st.host.listens;
			let Some(m) = st.nodes.get_mut(&down) else {
				return;
			};
			let root = m.el;
			let moved = m.state::<Live>().slider.press(ui, root, ev, enabled);
			send_input(st, &down, moved);
		});
		let over = id.clone();
		cx.on(track, EventKind::PointerMove, move |st, ui, ev| {
			let Some(m) = st.nodes.get_mut(&over) else {
				return;
			};
			let moved = m.state::<Live>().slider.follow(ui, ev);
			send_input(st, &over, moved);
		});
		for kind in [EventKind::PointerUp, EventKind::PointerCancel, EventKind::LostPointerCapture] {
			let up = id.clone();
			cx.on(track, kind, move |st, ui, _| {
				let Some(m) = st.nodes.get_mut(&up) else {
					return;
				};
				let root = m.el;
				let slider = &mut m.state::<Live>().slider;
				let Some(vals) = slider.release(ui, root) else {
					return;
				};
				let value = event_value(slider.is_range(), vals);
				st.event(json!({ "ev": "change", "id": up, "value": value }));
				st.dirty = true;
			});
		}
		cx.on(track, EventKind::Click, |_: &mut State, _ui, ev| ev.stop());
	}
	let p = Props(node.props());
	let spec = spec(p);
	let prop = value(&spec, p);
	let label = p.str("label").unwrap_or_default();
	let reason = button::disabled(p).filter(|r| !r.is_empty());
	let live = m.state::<Live>();
	live.inputs = p.bool("input").unwrap_or(false);
	live.slider.sync(cx.ui, root, spec, prop, label, reason);
}
