use std::{
	collections::HashMap,
	mem::{Discriminant, discriminant},
};

use super::{MAX_PACKET, UiOp};

// The other half of a transport packet remains available to the service model.
const RETAINED: usize = MAX_PACKET / 2;
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(super) struct Budget {
	used:   usize,
	by_key: HashMap<String, Vec<(Discriminant<UiOp>, String, usize)>>,
}
impl Budget {
	pub(super) fn account(&mut self, op: &UiOp) -> Result<(), String> {
		use UiOp::*;
		let key = op.key();
		let (slot, payload) = match op {
			Remove(_) | Insert(..) | Focus(_) | Reveal(..) | Popup(..) | IntoView(..) => return Ok(()),
			Unset(_, name) => {
				if let Some(row) = self.by_key.get_mut(key) {
					let attr = discriminant(&Attr(String::new(), String::new(), String::new()));
					if let Some(i) = row.iter().position(|(tag, n, _)| *tag == attr && n == name) {
						self.used -= row.swap_remove(i).2;
					}
				}
				return Ok(());
			},
			El(_, p, t) => ("", p.len() + t.len()),
			Attr(_, a, v) => (a.as_str(), v.len()),
			Bind(_, e) => (e.as_str(), 0),
			Text(_, s) | Classes(_, s) | Field(_, s) | Svg(_, s) | Icon(_, s) => ("", s.len()),
			Drag(_, d) => ("", 8 + d.payload.len()),
			Swipe(_, s) => ("", 16 + s.actions.iter().map(String::len).sum::<usize>()),
			Anchor(_, a) => ("", 40 + a.target.len() + a.side.len() + a.sizing.len()),
			Layer(_, l) => ("", l.tier.len() + l.trap.len() + l.focus.len()),
			// Rows are bounded by the window, never by the dataset.
			Rows(_, w) => ("", 16 + w.keys.len() * 16),
			Canvas(_, list) => ("", list.weight()),
			Slider(_, spec) => ("", spec.weight()),
			Embed(_, kind, src) => ("", kind.len() + src.len()),
			Split(_, a, g, b, ..) => ("", a.len() + g.len() + b.len()),
			Shortcut(_, c) => (c.chord.as_str(), c.action.len() + c.label.len() + c.category.len()),
			Scroll(..) | Fragment(_) | Debounce(..) | Motion(..) | Follow(..) => ("", 0),
		};
		let charge = 64 + key.len() + slot.len() + payload;
		let tag = discriminant(op);
		let row = if self.by_key.contains_key(key) {
			self.by_key.get_mut(key).unwrap()
		} else {
			self.by_key.entry(key.to_owned()).or_default()
		};
		if let Some((_, _, prior)) = row.iter_mut().find(|(t, n, _)| *t == tag && n == slot) {
			let used = self.used - *prior + charge;
			if used > RETAINED {
				return Err("UI retained byte budget exceeded".into());
			}
			*prior = charge;
			self.used = used;
		} else {
			if row.len() >= 128 || self.used + charge > RETAINED {
				return Err("UI retained property budget exceeded".into());
			}
			row.push((tag, slot.to_owned(), charge));
			self.used += charge;
		}
		Ok(())
	}

	/// Unset attributes that disappeared from a complete replay (e.g. a lost
	/// live `unset` packet), without resetting unrelated native field state.
	pub(super) fn missing_attrs(
		&mut self,
		wanted: &std::collections::HashSet<(&str, &str)>,
		mut unset: impl FnMut(&str, &str),
	) {
		let attr = discriminant(&UiOp::Attr(String::new(), String::new(), String::new()));
		for (key, row) in &mut self.by_key {
			row.retain(|(tag, name, cost)| {
				if *tag != attr || wanted.contains(&(key.as_str(), name.as_str())) {
					true
				} else {
					unset(key, name);
					self.used -= cost;
					false
				}
			});
		}
	}

	pub(super) fn forget(&mut self, k: &str) {
		if let Some(props) = self.by_key.remove(k) {
			self.used -= props.iter().map(|(_, _, n)| *n).sum::<usize>();
		}
	}

	pub(super) fn retain(&mut self, keep: impl Fn(&str) -> bool) {
		self.by_key.retain(|k, row| {
			if keep(k) {
				true
			} else {
				self.used -= row.iter().map(|(_, _, n)| *n).sum::<usize>();
				false
			}
		});
	}
}
