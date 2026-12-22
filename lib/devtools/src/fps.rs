//! The FPS meter: a readout in the window's bottom-right corner of the
//! frames drawn per second.
//!
//! The `fps [on|off]` command of the
//! [`Devtools`](crate::Devtools) extension shows or hides it; an app with its
//! own commands calls [`toggle`] (Aiden's palette: Debug: Show FPS).
//!
//! [`tick`] counts the frame a document draws and, while the meter shows,
//! turns the count into the readout once a second, asking for a frame at
//! the next sample ([`Document::wake_at`]). The `Devtools` extension ticks
//! it after every frame's update; on the web (wasm32), where the rest of
//! this crate is not built, the app ticks it from its own frame tick
//! (`Doc::tick`). Ticking twice in one frame counts the frame once. Frames
//! are drawn on demand, so an idle window reads about 1 fps: the readout's
//! own repaint. The meter never asks for frames otherwise, which would pin
//! it at the display's rate.
//!
//! It is DOM, like the devtools' overlay: a `div[data-devtools=fps]`
//! ([`ATTR`]) appended to `<body>` while it shows, `aria-hidden`, its
//! readout in a `span`. Its neutral look comes from a user-origin sheet
//! ([`SHEET`]), so any app rule beats it: an app restyles the meter with
//! `[data-devtools="fps"]`.

use aiden_i18n::tr;
use aiden_ui::{Document, NodeId, Sheet, SheetOrigin, Tag, sheet};

use crate::ATTR;

/// How often the readout updates (ms).
const SAMPLE_MS: f64 = 1000.0;

/// The meter's neutral look, added to the inspected document in the user
/// origin (every property an app sets on `[data-devtools="fps"]` wins).
pub const SHEET: Sheet = sheet!("devtools-fps.css", "../styles/fps.css");

/// The meter in one document ([`Document::ext`]).
#[derive(Debug, Default)]
struct Meter {
	/// `div[data-devtools=fps]` and its readout while it shows.
	shown:  Option<[NodeId; 2]>,
	/// When the count started (document ms); `None` until the next tick
	/// starts it.
	since:  Option<f64>,
	/// Frames counted since `since`.
	frames: u32,
	/// The document time of the frame counted last.
	last:   f64,
	/// Its sheet was added to the document.
	styled: bool,
}

/// Whether the meter shows in `doc`.
pub fn is_open(doc: &Document) -> bool {
	doc.ext_ref::<Meter>().is_some_and(|m| m.shown.is_some())
}

/// Shows the meter in `doc`, or hides it.
pub fn toggle(doc: &mut Document) {
	let meter = doc.ext::<Meter>();
	meter.since = None;
	if let Some([root, _]) = meter.shown.take() {
		doc.remove(root);
		return;
	}
	if !meter.styled {
		meter.styled = true;
		doc.replace_sheet_in(SHEET.name, SHEET.css, SheetOrigin::User);
	}
	let root = doc.create(Tag::Div);
	doc.set_attr(root, ATTR, "fps");
	doc.set_attr(root, "aria-hidden", "true");
	let value = doc.create(Tag::Span);
	doc.append_text(value, &tr!("fps.idle"));
	doc.append(root, value);
	let body = doc.body();
	doc.append(body, root);
	doc.ext::<Meter>().shown = Some([root, value]);
}

/// Shows the meter in `doc` (`Some(true)`), hides it (`Some(false)`) or
/// toggles it (`None`): the `fps` command.
#[cfg(native)]
pub(crate) fn set(doc: &mut Document, on: Option<bool>) {
	if on.is_none_or(|on| on != is_open(doc)) {
		toggle(doc);
	}
}

/// Ticks the meter in `doc`; returns whether it changed the document.
///
/// While the meter shows: counts the frame drawn at the document's
/// time (once however often it is called), starts the count or, once a
/// sample is due, turns it into the readout, and asks for a frame at the
/// next sample.
pub fn tick(doc: &mut Document) -> bool {
	let now = doc.now;
	let Some(&Meter { shown: Some([root, value]), since, frames, last, .. }) =
		doc.ext_ref::<Meter>()
	else {
		return false;
	};
	if !doc.is_attached(root) {
		// The app cleared `<body>`.
		doc.ext::<Meter>().shown = None;
		return false;
	}
	let counted = frames + u32::from(now != last);
	let Some(since) = since else {
		let meter = doc.ext::<Meter>();
		(meter.since, meter.frames, meter.last) = (Some(now), 0, now);
		doc.wake_at(now + SAMPLE_MS);
		return false;
	};
	let due = since + SAMPLE_MS;
	if now < due {
		let meter = doc.ext::<Meter>();
		(meter.frames, meter.last) = (counted, now);
		doc.wake_at(due);
		return false;
	}
	let fps = f64::from(counted) * 1000.0 / (now - since).max(1.0);
	let meter = doc.ext::<Meter>();
	(meter.since, meter.frames, meter.last) = (Some(now), 0, now);
	doc.set_text(value, &tr!("fps.value", rate = format!("{fps:.0}")));
	doc.wake_at(now + SAMPLE_MS);
	true
}

#[cfg(test)]
mod tests {
	use aiden_ui::Document;

	use super::{is_open, tick, toggle};

	/// The meter's text, or `None` while it is hidden.
	fn readout(doc: &Document) -> Option<String> {
		let found = doc.query_all("[data-devtools=\"fps\"]").unwrap();
		found.first().map(|&root| doc.text_content(root))
	}

	/// `doc` at time `ms`, ticked `times` times.
	fn frame(doc: &mut Document, ms: f64, times: usize) -> bool {
		doc.now = ms;
		(0..times).fold(false, |changed, _| tick(doc) | changed)
	}

	#[test]
	fn the_meter_reads_the_frames_drawn_each_second() {
		let mut doc = Document::new();
		toggle(&mut doc);
		assert!(is_open(&doc));
		assert_eq!(readout(&doc).as_deref(), Some("– fps"));
		assert!(!frame(&mut doc, 0.0, 1), "the first tick starts the count");
		for i in 1..30 {
			assert!(!frame(&mut doc, f64::from(i) * 33.0, 2), "a frame ticked twice counts once");
		}
		assert!(frame(&mut doc, 1000.0, 1));
		assert_eq!(readout(&doc).as_deref(), Some("30 fps"));
		toggle(&mut doc);
		assert!(!is_open(&doc));
		assert_eq!(readout(&doc), None);
	}
}
