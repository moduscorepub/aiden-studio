//! Attachments (`docs/src/elements/data.md`): `attachment`, a file a message
//! carries or a composer is about to send, in three looks picked by
//! `variant`:
//!
//! - `chip` (default): a type tile (the extension on a tint of the file type's
//!   color, or the image's thumbnail), the name, a meta line ("PDF · 2.4 MB")
//!   and action icons;
//! - `tile`: a 68px thumbnail (the image `blob`, else the type icon and
//!   extension) with the name under it (cut in the middle) and a corner × on
//!   hover;
//! - `pill`: a compact inline pill (type icon, name, ×) for composer trays.
//!
//! `state` `uploading`/`processing` shimmers the name and draws a progress
//! line (`progress` 0–1; none: indeterminate); `error` rings it red, shows
//! `error` and offers retry; `done` and `idle` are at rest.
//!
//! DOM: `div.sf.sf-attachment[data-variant][data-state][data-type]
//! [.openable][.busy] > div.att-tile(> span.att-ext | svg.ico,
//! img.sf-thumb) + div.att-body(> span.att-name + span.att-meta) +
//! div.att-acts(> button.att-act[data-act]…) + div.att-bar(> i)`; a tile
//! puts `.att-name` under `.att-tile` and its × as `button.att-act.att-x`
//! inside the tile.
//!
//! A click on an action button sends `action {act}` (`remove`, `retry`, or
//! the program's own `actions`); `remove` also fades the attachment out at
//! once (until the program removes it or changes its `state`). A click
//! anywhere else opens `href`/`path` like other openable nodes (the `open`
//! action). Inert surfaces draw but send nothing.

use serde_json::Value;
use aiden_filetype::{Class, FileType, mime};
use aiden_i18n::tr;
use aiden_term::Node;
use aiden_ui::{Document, EventKind, InlineStyle, NodeId, PointerButton, Tag};

use crate::{
	icons,
	kinds::{chips, media},
	props::Props,
	view::{self, Cx, Mounted, Pass, State, run_action},
};

/// The look picked by `variant`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Variant {
	#[default]
	Chip,
	Tile,
	Pill,
}

/// The `state` prop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
	#[default]
	Idle,
	Uploading,
	Processing,
	Error,
	Done,
}

impl Phase {
	const fn name(self) -> &'static str {
		match self {
			Self::Idle => "idle",
			Self::Uploading => "uploading",
			Self::Processing => "processing",
			Self::Error => "error",
			Self::Done => "done",
		}
	}

	const fn busy(self) -> bool {
		matches!(self, Self::Uploading | Self::Processing)
	}
}

/// One action button.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Action {
	act:   String,
	icon:  String,
	title: String,
}

/// What an attachment shows, progress apart.
#[derive(Clone, Debug, Default, PartialEq)]
struct Look {
	variant:  Variant,
	phase:    Phase,
	name:     String,
	ext:      String,
	kind:     &'static str,
	meta:     String,
	blob:     String,
	error:    String,
	openable: bool,
	acts:     Vec<Action>,
}

/// The drawn attachment.
#[derive(Default)]
struct Drawn {
	look:     Option<Look>,
	progress: Option<f64>,
	/// The progress fill and the meta line, patched as progress moves.
	fill:     Option<NodeId>,
	meta:     Option<NodeId>,
}

/// Builds or patches an `attachment` node.
pub fn render(cx: &mut Cx<'_>, node: &Node, m: &mut Mounted, pass: Pass) {
	if pass.first {
		listen(cx, node, m.el);
	}
	let p = Props(node.props());
	let look = Look::read(p);
	let progress = p.num("progress").map(|v| v.clamp(0.0, 1.0));
	let el = m.el;
	let s = m.state::<Drawn>();
	if s.look.as_ref() == Some(&look) {
		if s.progress != progress {
			s.progress = progress;
			patch_progress(cx.ui, s, &look);
		}
		return;
	}
	if s.look.as_ref().is_some_and(|old| old.phase != look.phase) {
		cx.ui.remove_class(el, "removing");
	}
	s.progress = progress;
	let thumb = draw(cx.ui, el, &look, s);
	s.look = Some(look);
	let blob = s
		.look
		.as_ref()
		.filter(|l| l.kind == "image")
		.map(|l| l.blob.clone());
	let key = thumb_key(node.id());
	match thumb {
		Some((host, radius)) => media::thumb(cx, &key, host, blob.as_deref(), radius),
		None => media::thumb(cx, &key, el, None, 0.0),
	}
}

/// Lets go of the thumbnail when the node unmounts.
pub fn unmount(ui: &mut Document, st: &mut State, m: &Mounted) {
	let id = ui
		.node(m.el)
		.attr("data-id".into())
		.and_then(|v| v.text())
		.map(|id| id.into_owned());
	if let Some(id) = id {
		media::thumb_release(ui, st, &thumb_key(&id));
	}
}

/// Thumbnail key of node `id`.
fn thumb_key(id: &str) -> String {
	format!("{id}#attachment")
}

/// Clicks: an action button sends its act, the rest opens.
fn listen(cx: &mut Cx<'_>, node: &Node, el: NodeId) {
	cx.on(el, EventKind::PointerDown, |_: &mut State, _ui, ev| {
		if ev.button == PointerButton::Primary {
			ev.keep_focus();
		}
	});
	let id = node.id().to_owned();
	cx.on(el, EventKind::Click, move |st: &mut State, ui, ev| {
		let act = std::iter::once(ev.target)
			.chain(ui.ancestors(ev.target))
			.take_while(|&at| at != el)
			.find_map(|at| {
				ui.attr(at, "data-act")
					.and_then(|v| v.text())
					.map(|v| v.into_owned())
			});
		let act = match act {
			Some(act) => act,
			None if ui.has_class(el, "openable") => "open".to_owned(),
			None => return,
		};
		ev.stop();
		if !st.host.listens || ui.has_class(el, "removing") {
			return;
		}
		if act == "remove" {
			ui.add_class(el, "removing");
		}
		run_action(st, ui, &id, &act, ev);
	});
}

impl Look {
	fn read(p: Props<'_>) -> Self {
		let variant = match p.str("variant") {
			Some("tile") => Variant::Tile,
			Some("pill") => Variant::Pill,
			_ => Variant::Chip,
		};
		let phase = match p.str("state") {
			Some("uploading") => Phase::Uploading,
			Some("processing") => Phase::Processing,
			Some("error") => Phase::Error,
			Some("done") => Phase::Done,
			_ => Phase::Idle,
		};
		let name = p.str("name").unwrap_or_default().to_owned();
		let mime = p.str("mime").unwrap_or_default();
		let hint = p.str("ext").map(|e| e.trim_start_matches('.'));
		let kind = file_kind(&name, hint, mime);
		let ext = hint
			.or_else(|| {
				name
					.rsplit_once('.')
					.filter(|(stem, e)| !stem.is_empty() && !e.is_empty() && e.len() <= 5)
					.map(|(_, e)| e)
			})
			.or_else(|| mime::subtype(mime).filter(|e| e.len() <= 5))
			.unwrap_or_default()
			.to_ascii_lowercase();
		let meta = p.str("meta").map_or_else(
			|| {
				let mut parts = Vec::new();
				if !ext.is_empty() {
					parts.push(ext.to_ascii_uppercase());
				}
				if let Some(size) = p.num("size") {
					parts.push(human_size(size));
				}
				parts.join(" · ")
			},
			str::to_owned,
		);
		let removable = p.flag("removable");
		let mut acts: Vec<Action> = p
			.arr("actions")
			.iter()
			.filter_map(|a| {
				let act = a.get("act").and_then(Value::as_str)?.to_owned();
				let field = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_owned);
				Some(Action {
					icon: field("icon").unwrap_or_else(|| act.clone()),
					title: field("title").unwrap_or_else(|| label(&act)),
					act,
				})
			})
			.collect();
		if phase == Phase::Error && !acts.iter().any(|a| a.act == "retry") {
			acts.push(Action {
				act:   "retry".into(),
				icon:  "refresh".into(),
				title: tr!("attachment.retry").into(),
			});
		}
		if removable && !acts.iter().any(|a| a.act == "remove") {
			let title = if phase.busy() {
				tr!("attachment.cancel_upload")
			} else {
				tr!("attachment.remove")
			};
			acts.push(Action { act: "remove".into(), icon: "x".into(), title: title.into() });
		}
		Self {
			variant,
			phase,
			name,
			ext,
			kind,
			meta,
			blob: p.str("blob").unwrap_or_default().to_owned(),
			error: p.str("error").unwrap_or_default().to_owned(),
			openable: p.str("href").or_else(|| p.str("path")).is_some(),
			acts,
		}
	}

	/// The meta line under the name.
	fn status(&self, progress: Option<f64>) -> String {
		let pct = |word: &str| match progress {
			#[expect(clippy::cast_possible_truncation, reason = "a percentage")]
			Some(v) => format!("{word} · {}%", (v * 100.0).round() as i64),
			None => format!("{word}…"),
		};
		match self.phase {
			Phase::Uploading => pct(&tr!("attachment.uploading")),
			Phase::Processing => pct(&tr!("attachment.processing")),
			Phase::Error if !self.error.is_empty() => self.error.clone(),
			Phase::Error => tr!("attachment.upload_failed").into(),
			_ => self.meta.clone(),
		}
	}
}

/// `"download"` → `"Download"`.
fn label(act: &str) -> String {
	let mut c = act.chars();
	c.next()
		.map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

/// The attachment family which tints the tile, independent of its short
/// extension badge.
fn file_kind(name: &str, hint: Option<&str>, mime: &str) -> &'static str {
	let kind = hint
		.and_then(FileType::from_extension)
		.or_else(|| FileType::from_name(name.as_bytes()))
		.or_else(|| FileType::from_mime(mime));
	match kind.map(FileType::class).or_else(|| mime::class(mime)) {
		Some(Class::Image) => "image",
		Some(Class::Audio) => "audio",
		Some(Class::Video) => "video",
		Some(Class::Table | Class::Database) => "sheet",
		Some(Class::Code | Class::Script) => "code",
		Some(Class::Data | Class::Config) if kind.is_some_and(FileType::is_text) => "code",
		Some(Class::Archive) => "archive",
		Some(Class::Document) if kind == Some(FileType::Pdf) => "pdf",
		Some(Class::Document | Class::Text | Class::Presentation) => "doc",
		_ => "file",
	}
}

/// The type icon of file family `kind`.
fn kind_icon(kind: &str) -> &'static str {
	match kind {
		"image" => "file-image",
		"pdf" => "file-pdf",
		"code" => "file-code",
		"sheet" => "table",
		"archive" => "box",
		"audio" => "mi-audio",
		_ => "file",
	}
}

/// `bytes` for people: `"2.4 MB"`, `"312 KB"`, `"18 B"` (decimal units).
fn human_size(bytes: f64) -> String {
	const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
	let mut v = bytes.max(0.0);
	let mut unit = 0;
	while v >= 1000.0 && unit < UNITS.len() - 1 {
		v /= 1000.0;
		unit += 1;
	}
	if unit == 0 || v >= 10.0 {
		format!("{v:.0} {}", UNITS[unit])
	} else {
		format!("{v:.1} {}", UNITS[unit])
	}
}

/// `name` cut in the middle to at most `max` chars, keeping the extension
/// and the stem's end: `"homepage-feedback.pdf"` → `"homep…back.pdf"`.
fn middle(name: &str, max: usize) -> String {
	let chars: Vec<char> = name.chars().collect();
	if chars.len() <= max {
		return name.to_owned();
	}
	let tail_len = name
		.rfind('.')
		.map_or(0, |at| name[at..].chars().count())
		.min(max / 2)
		+ (max / 4).max(1);
	let tail_len = tail_len.min(max.saturating_sub(2));
	let head_len = max - 1 - tail_len;
	let mut out: String = chars[..head_len].iter().collect();
	out.push('…');
	out.extend(&chars[chars.len() - tail_len..]);
	out
}

/// Draws `look` into `el` (see the module docs); returns the thumbnail's
/// host and corner radius when the look has one.
fn draw(ui: &mut Document, el: NodeId, look: &Look, s: &mut Drawn) -> Option<(NodeId, f32)> {
	let variant = match look.variant {
		Variant::Chip => "chip",
		Variant::Tile => "tile",
		Variant::Pill => "pill",
	};
	ui.set_attr(el, "data-variant", variant);
	ui.set_attr(el, "data-state", look.phase.name());
	ui.set_attr(el, "data-type", look.kind);
	ui.toggle_class(el, "openable", look.openable);
	ui.toggle_class(el, "busy", look.phase.busy());
	ui.set_attr(el, "role", "group");
	ui.set_attr(el, "aria-label", look.name.clone());
	if look.phase.busy() {
		ui.set_attr(el, "aria-busy", "true");
	} else {
		ui.remove_attr(el, "aria-busy");
	}
	let mut title = look.name.clone();
	if look.phase == Phase::Error && !look.error.is_empty() {
		title = format!("{title} · {}", look.error);
	}
	ui.set_attr(el, "title", title);
	s.fill = None;
	s.meta = None;
	let ext = look.ext.to_ascii_uppercase();
	let mut host = None;
	let tile = look.variant == Variant::Tile;
	let chip = look.variant == Variant::Chip;
	let busy = look.phase.busy();
	let parts = [
		Some(if tile || chip {
			(Tag::Div, "att-tile")
		} else {
			(Tag::Span, "att-ic")
		}),
		Some(if chip {
			(Tag::Div, "att-body")
		} else {
			(Tag::Span, "att-name")
		}),
		(tile && busy).then_some((Tag::Span, "att-meta att-sr")),
		(!tile && !look.acts.is_empty()).then_some((Tag::Div, "att-acts")),
		(!tile && busy).then_some((Tag::Div, "att-bar")),
	];
	for (node, part) in view::slots(ui, el, parts.into_iter().flatten()) {
		match part {
			"att-tile" => {
				host = Some((node, if tile { 10.0 } else { 8.0 }));
				if chip {
					ui.set_attr(node, "aria-hidden", "true");
				} else {
					ui.remove_attr(node, "aria-hidden");
				}
				acts(ui, node, look, true);
				let face = [
					Some(if chip {
						(Tag::Span, "att-ext")
					} else {
						(Tag::Div, "att-face")
					}),
					(tile && busy).then_some((Tag::Div, "att-bar")),
				];
				for (child, class) in view::slots(ui, node, face.into_iter().flatten()) {
					match class {
						"att-bar" => bar(ui, child, s),
						"att-face" => {
							ui.set_attr(child, "aria-hidden", "true");
							let parts = std::iter::once(("icon", ()))
								.chain((!ext.is_empty()).then_some(("ext", ())));
							ui.reconcile_children(
								child,
								parts.map(|(key, ())| (child, key, ())),
								|ui, _, &key, _| {
									if key == "icon" {
										chips::append_icon(ui, child, glyph(kind_icon(look.kind)))
									} else {
										let badge = ui.create(Tag::Span);
										ui.add_class(badge, "att-ext");
										ui.set_text(badge, &ext);
										badge
									}
								},
								|ui, el, &key, _| {
									if key == "icon" {
										chips::patch_icon_node(ui, el, glyph(kind_icon(look.kind)));
									} else {
										ui.set_text(el, &ext);
									}
								},
							);
						},
						_ if ext.is_empty() => {
							chips::set_icon(ui, child, Some(glyph(kind_icon(look.kind))))
						},
						_ => ui.set_text(child, &ext),
					}
				}
			},
			"att-body" => {
				for (child, class) in
					view::slots(ui, node, [(Tag::Span, "att-name"), (Tag::Span, "att-meta")])
				{
					if class == "att-name" {
						name(ui, child, look, &look.name);
					} else {
						s.meta = Some(child);
					}
				}
			},
			"att-name" => name(ui, node, look, &middle(&look.name, if tile { 10 } else { 24 })),
			"att-meta att-sr" => s.meta = Some(node),
			"att-acts" => acts(ui, node, look, false),
			"att-bar" => bar(ui, node, s),
			_ => {
				ui.set_attr(node, "aria-hidden", "true");
				chips::set_icon(ui, node, Some(glyph(kind_icon(look.kind))));
			},
		}
	}
	patch_progress(ui, s, look);
	host
}

/// The name, shimmering while busy.
fn name(ui: &mut Document, n: NodeId, look: &Look, text: &str) {
	ui.toggle_class(n, "sf-fx-shimmer", look.phase.busy());
	ui.set_text(n, text);
}

/// The progress line (`div.att-bar > i`).
fn bar(ui: &mut Document, b: NodeId, s: &mut Drawn) {
	ui.set_attr(b, "role", "progressbar");
	s.fill = view::slots(ui, b, [(Tag::I, "")])
		.next()
		.map(|(fill, _)| fill);
}

/// Moves the progress line and the meta's percentage to `s.progress`.
fn patch_progress(ui: &mut Document, s: &Drawn, look: &Look) {
	if let Some(fill) = s.fill {
		let bar = ui.parent(fill);
		if let Some(v) = s.progress {
			ui.style(fill).var("--v", v.clamp(0.0, 1.0));
			if let Some(bar) = bar {
				ui.remove_class(bar, "indeterminate");
				#[expect(clippy::cast_possible_truncation, reason = "a percentage")]
				ui.set_attr(bar, "aria-valuenow", ((v * 100.0).round() as i64).to_string());
			}
		} else {
			ui.set_style(fill, InlineStyle::new());
			if let Some(bar) = bar {
				ui.add_class(bar, "indeterminate");
				ui.remove_attr(bar, "aria-valuenow");
			}
		}
	}
	if let Some(meta) = s.meta {
		ui.set_text(meta, &look.status(s.progress));
	}
}

/// The action buttons; `corner` draws only a tile's corner ×, retry on
/// the face and the rest nowhere (a tile has no room).
fn acts(ui: &mut Document, parent: NodeId, look: &Look, corner: bool) {
	let actions = look.acts.iter().filter(|a| {
		!corner || (look.variant == Variant::Tile && matches!(a.act.as_str(), "remove" | "retry"))
	});
	let buttons = view::keyed_rows(ui, parent, actions.map(|a| (a.act.clone(), a)), |ui, &a| {
		let b = ui.create(Tag::Button);
		ui.add_class(b, "att-act");
		if corner {
			ui.add_class(
				b,
				if a.act == "remove" {
					"att-x"
				} else {
					"att-retry"
				},
			);
		}
		ui.set_attr(b, "data-act", a.act.clone());
		b
	});
	for (b, a) in buttons {
		ui.set_attr(b, "title", a.title.clone());
		ui.set_attr(b, "aria-label", a.title.clone());
		chips::set_icon(ui, b, Some(glyph(&a.icon)));
	}
}

fn glyph(name: &str) -> aiden_studio_icons::Icon {
	icons::named(name).unwrap_or(aiden_studio_icons::Icon::File)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tile_family_is_independent_of_badge_length_and_covers_unknown_image_mimes() {
		assert_eq!(file_kind("data.parquet", None, ""), "sheet");
		assert_eq!(file_kind("source", None, "Image/x-private"), "image");
		assert_eq!(file_kind("download", None, "application/pdf; name=a"), "pdf");
	}

	#[test]
	fn sizes_read_as_people_say_them() {
		assert_eq!(human_size(18.0), "18 B");
		assert_eq!(human_size(2_400_000.0), "2.4 MB");
		assert_eq!(human_size(312_000.0), "312 KB");
	}

	#[test]
	fn long_names_keep_their_extension() {
		assert_eq!(middle("a.pdf", 12), "a.pdf");
		let cut = middle("homepage-feedback.pdf", 12);
		assert_eq!(cut.chars().count(), 12);
		assert!(cut.rsplit('.').next() == Some("pdf") && cut.contains('…'), "{cut}");
	}
}
