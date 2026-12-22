//! Media and binary changes: the old and new side side by side, or a
//! picture changed on both sides one over the other under a before/after
//! slider.
//!
//! Each side that has something to show opens in a
//! [`MediaView`](aiden_editor::MediaView), the media viewer file blocks use:
//! its bytes are classified by content ([`aiden_editor::sniff`]) and drawn as
//! what they are (PNG, JPEG, GIF, WebP, animations and SVG at any zoom, 3D
//! models, video and audio; LFS objects resolved from the store where the
//! repository is). Empty sides, text beside media, files over the size
//! guard and LFS objects that are not fetched show as cards; a worktree
//! video or audio file over the guard on this machine still plays from its
//! path.
//!
//! The two viewers share one [`Link`]: pinching, scrolling, dragging or
//! stepping the zoom of either picture moves both, so the same region of
//! the old and new image stays side by side. Each side's header carries its
//! viewer's controls (zoom menu, `ⓘ`); the line under it reads the file's
//! facts and, while the pointer is over a picture, the pixel under it with
//! its color. Keys work on the focused side (see `aiden_editor::media`);
//! ⌘+ / ⌘− / ⌘0 anywhere on the surface zoom the compare instead of the
//! diff text.
//!
//! Under the slider (`.kd-media.swipe`, unless
//! [`diff_image_split`](aiden_git::settings::GitSettings::diff_image_split))
//! the two viewers fill one stage; the new picture shows right of the
//! divider ([`Cut`]), the old one left of it. The divider follows a drag,
//! ←/→ (⇧ for bigger steps), Home/End, and a double click centers it.
//!
//! A 3D model asks for the files it names (materials, textures) by paths
//! relative to its own ([`asset`]): they are read at the side's revision,
//! from the worktree through the file service, from git where the
//! repository is ([`aiden_git::repo::RepoSession::read_blob`]) otherwise.
//! A video or audio side that is no file on this machine plays from a
//! [`LocalCopy`] kept while it shows.
//!
//! Each git block's two sides have viewer ids of their own ([`ids`]),
//! which [`owner`] maps back to the block for sibling asset requests and
//! cancellation.

use std::{path::Path, sync::Arc};

use aiden_code::{Feel, Kind, MenuContext};
use aiden_editor::{
	EditorAction, EditorPolicy, FailureKind, Media as Content, MediaFacts, MediaHandle, MediaView,
	SNIFF_LEN, Zoom as ImageZoom,
	media::{self as editor_media, Link},
};
use aiden_git::{
	asset::{Assets, Blob, MAX_BLOB_BYTES, MAX_FILE_BYTES, Side, side_rev},
	model::{LfsOp, short},
	ops::Op,
};
use aiden_i18n::tr;
use aiden_kit::{Empty, MenuItem};
use aiden_ui::{Document, Event, Key, NodeId, PointerButton, ui};
use aiden_studio_icons::Icon;

use super::{Zoom, split, surface, surface_mut};
use crate::view::{
	Aiden,
	file::{FileRef, LocalCopy, ReadOwner},
	git::{self, Origin},
	touch::{self, Haptic},
};

#[derive(Clone)]
struct MediaAction(Origin);

/// Viewer ids start here (no block or other view has one this high):
/// block `id`'s old side is `IMAGES + 2 id`, its new side the next one.
const IMAGES: u64 = 1 << 62;

/// The viewer ids of git block `block`'s old and new side.
const fn ids(block: u64) -> (u64, u64) {
	let old = IMAGES + 2 * block;
	(old, old + 1)
}

/// The git block a viewer id belongs to and whether it is the new side.
///
/// `None`: not a side's id. Only `[IMAGES, 2 IMAGES)` belongs to git, less
/// the surface media viewers' `0b0111` top nibble
/// ([`crate::view::surface_media::owns`]): ids with the top bit set are the
/// SQLite and notebook blocks' editors, so the schemes never overlap.
pub const fn owner(image: u64) -> Option<(u64, bool)> {
	if image >> 62 != 1 || crate::view::surface_media::owns(image) {
		return None;
	}
	let at = image - IMAGES;
	Some((at / 2, at % 2 == 1))
}

/// The shown change's viewers (dropped, textures, local copies and all,
/// when it changes) and the sibling files they asked of the repository.
#[derive(Default)]
pub struct Media {
	/// The old side's viewer, when it shows media.
	old:   Option<Viewer>,
	/// The new side's viewer.
	new:   Option<Viewer>,
	/// Sibling files read from git for a side ([`asset`]): the read's
	/// ticket, whether the new side asked, and the path as asked.
	asks:  Vec<(u64, bool, String)>,
	/// Wakes the window as the viewers' background work lands (the
	/// repositories' waker).
	waker: aiden_thread::Wake,
	/// `.kd-media`, while the viewers are mounted in it.
	host:  Option<NodeId>,
	/// The slider's divider, `.kd-swipe-h` (its [`Cut`]).
	grip:  NodeId,
}

/// One side's viewer, where its file is stored and the nodes around it.
struct Viewer {
	/// The mounted media viewer handle on `.kd-mbox`.
	view:    MediaHandle,
	/// `.kd-mbox`, its frame.
	frame:   NodeId,
	/// `.kd-mmeta`, the facts line.
	meta:    NodeId,
	/// The file's repository-relative path on this side.
	path:    String,
	/// The revision it is stored at (`<rev>:<path>`); `None`: the worktree.
	rev:     Option<String>,
	/// What it is.
	kind:    Kind,
	/// Its size.
	size:    u64,
	/// `LFS <oid>` when it was resolved from LFS.
	lfs:     Option<String>,
	/// A picture shows (its failure swaps in a card).
	picture: bool,
	/// The copy a video or audio side that is no local file plays
	/// from.
	_copy:   Option<LocalCopy>,
	/// The facts line's parts last shown.
	facts:   Vec<String>,
	/// Last pixel readout rendered in `.kd-px`.
	readout: String,
}

/// Unmounts block `id`'s viewers, releasing their textures and local copies,
/// and forgets the sibling files they asked for (the surface closed or shows
/// something else).
pub fn clear(app: &mut Aiden, id: u64) {
	let (old_id, new_id) = ids(id);
	crate::view::file::cancel_fetches(app, old_id);
	crate::view::file::cancel_fetches(app, new_id);
	let asks = surface_mut(app, id).map(|d| std::mem::take(&mut d.media.asks));
	if let Some(asks) = asks.filter(|a| !a.is_empty())
		&& let Some(repo) = git::repo_mut(app, id)
	{
		for (ticket, ..) in asks {
			repo.cancel_blob(ticket);
		}
	}
	let Some((ui, diff)) = split(app, id) else {
		return;
	};
	let media = &mut diff.media;
	media.host = None;
	for viewer in [media.old.take(), media.new.take()].into_iter().flatten() {
		viewer.view.unmount(ui);
	}
}

/// `1.2 KB`-style size.
pub fn bytes(n: u64) -> String {
	const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
	if n < 1024 {
		return format!("{n} B");
	}
	#[expect(clippy::cast_precision_loss, reason = "a display approximation")]
	let mut value = n as f64 / 1024.0;
	let mut unit = 0;
	while value >= 1024.0 && unit + 1 < UNITS.len() {
		value /= 1024.0;
		unit += 1;
	}
	if value < 10.0 {
		format!("{value:.1} {}", UNITS[unit])
	} else {
		format!("{value:.0} {}", UNITS[unit])
	}
}

/// What change of `path` `assets` are, for the diff header: `Media` when a
/// side previews (a picture, 3D model, video or audio by its content),
/// else `LFS` for LFS objects, else `Binary`.
pub fn change_kind(assets: &Assets, path: &str) -> std::borrow::Cow<'static, str> {
	let previews = |side: &Side| match side {
		Side::Media { bytes, .. } => matches!(
			aiden_editor::sniff(Path::new(path), &bytes[..bytes.len().min(SNIFF_LEN)]),
			Kind::Image | Kind::Vector | Kind::Model | Kind::External
		),
		_ => false,
	};
	if previews(&assets.old) || previews(&assets.new) {
		tr!("git.diff_media.media")
	} else if assets.old.lfs_oid().is_some() || assets.new.lfs_oid().is_some() {
		"LFS".into()
	} else {
		tr!("git.diff_media.binary")
	}
}

/// Mounts both sides of `assets` into `host` (`div.kd-media`); `labels`
/// name the old and new side. Pictures open fitted, linked.
pub fn mount(app: &mut Aiden, id: u64, host: NodeId, assets: &Assets, labels: (String, String)) {
	clear(app, id);
	let Some((old_name, new_name, scope)) = super::open(app, id).map(|o| {
		let new = o.request.path.clone();
		(o.request.old_path.clone().unwrap_or_else(|| new.clone()), new, o.request.scope.clone())
	}) else {
		return;
	};
	let mut old_col = NodeId::default();
	let mut new_col = NodeId::default();
	let mut grip = NodeId::default();
	ui!(patch &mut app.ui, host =>
		<div class="kd-media">
			<div ref={&mut old_col} class="kd-mcol o"/>
			<div ref={&mut new_col} class="kd-mcol n"/>
			<div class="kd-swipe">
				<div ref={&mut grip} class="kd-swipe-h" role="slider" tabindex="0"
					aria-label={tr!("git.diff_media.divider_between_old_and_new")}
					aria-valuemin="0" aria-valuemax="100"
					on:pointerdown={|doc, ev| {
						if ev.button != PointerButton::Primary {
							return;
						}
						ev.prevent();
						ev.stop();
						doc.focus(ev.current);
						doc.set_pointer_capture(ev.current);
						doc.add_class(ev.current, "held");
						if let Some(c) = doc.state_mut::<Cut>(ev.current) {
							c.held = true;
						}
						follow(doc, ev);
					}}
					on:pointermove={|doc, ev| {
						if doc.state::<Cut>(ev.current).is_some_and(|c| c.held) {
							follow(doc, ev);
						}
					}}
					on:pointerup={|doc, ev| release(doc, ev)}
					on:pointercancel={|doc, ev| release(doc, ev)}
					on:lostpointercapture={|doc, ev| release(doc, ev)}
					on:dblclick={|doc, ev| {
						ev.stop();
						cut(doc, ev.current, 0.5);
					}}
					on:keydown={|doc, ev| {
						if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
							return;
						}
						let at = doc.state::<Cut>(ev.current).map_or(0.5, |c| c.at);
						let step = if ev.mods.shift { 0.1 } else { 0.02 };
						let to = match ev.key {
							Some(Key::Left) => at - step,
							Some(Key::Right) => at + step,
							Some(Key::Home) => 0.0,
							Some(Key::End) => 1.0,
							_ => return,
						};
						ev.prevent();
						ev.stop();
						cut(doc, ev.current, to);
					}}>
					<span class="kd-swipe-k"><i:chevrons-lr/></span>
				</div>
			</div>
		</div>
	);
	cut(&mut app.ui, grip, 0.5);
	let link = Link::new();
	let waker = aiden_thread::Wake::Later(app.session.repos.waker().clone());
	let (old_id, new_id) = ids(id);
	let old = At { view: old_id, path: old_name, rev: side_rev(&scope, false) };
	let new = At { view: new_id, path: new_name, rev: side_rev(&scope, true) };
	let old = side(app, id, old_col, &assets.old, old, &labels.0, &link, &waker);
	let new = side(app, id, new_col, &assets.new, new, &labels.1, &link, &waker);
	if let Some(diff) = surface_mut(app, id) {
		diff.media.old = old;
		diff.media.new = new;
		diff.media.waker = waker;
		diff.media.host = Some(host);
		diff.media.grip = grip;
	}
	layout(app, id);
}

/// Whether `assets` are a picture on both sides (by their content): the
/// changes the before/after slider compares.
pub fn pictures(assets: &Assets, path: &str) -> bool {
	let picture = |side: &Side| match side {
		Side::Media { bytes, .. } => matches!(
			aiden_editor::sniff(Path::new(path), &bytes[..bytes.len().min(SNIFF_LEN)]),
			Kind::Image | Kind::Vector
		),
		_ => false,
	};
	picture(&assets.old) && picture(&assets.new)
}

/// Whether block `id`'s open change is a picture on both sides.
pub fn compares(app: &Aiden, id: u64) -> bool {
	super::open(app, id).is_some_and(|o| {
		o.diff()
			.and_then(|d| d.assets.as_deref())
			.is_some_and(|a| pictures(a, &o.request.path))
	})
}

/// Lays block `id`'s change out as the setting says (pictures side by side
/// or under the slider).
pub fn layout(app: &mut Aiden, id: u64) {
	let side = app.session.settings.git.diff_image_split;
	if let Some((ui, diff)) = split(app, id) {
		lay(ui, &diff.media, side);
	}
}

/// Puts `media`'s two pictures one over the other under the slider
/// (`.kd-media.swipe`) unless `side` (side by side) or a side shows no
/// picture (empty, a card, a model or a player).
fn lay(ui: &mut Document, media: &Media, side: bool) {
	let Some(host) = media.host else {
		return;
	};
	let pictures = [&media.old, &media.new]
		.into_iter()
		.all(|v| v.as_ref().is_some_and(|v| v.picture));
	ui.toggle_class(host, "swipe", pictures && !side);
}

/// Where the before/after slider divides the stage (on its divider,
/// `.kd-swipe-h`).
struct Cut {
	/// The share of the stage's width, from its left, that shows the old
	/// picture.
	at:   f32,
	/// The divider is being dragged.
	held: bool,
}

/// Moves divider `grip` to `at` (a share of the stage's width): the new
/// picture shows right of it (`--kd-cut` on `.kd-media`).
fn cut(doc: &mut Document, grip: NodeId, at: f32) {
	let at = at.clamp(0.0, 1.0);
	let held = doc.state::<Cut>(grip).is_some_and(|c| c.held);
	doc.set_state(grip, Cut { at, held });
	if let Some(host) = doc.parent(grip).and_then(|rail| doc.parent(rail)) {
		doc.style(host).var("--kd-cut", at);
	}
	doc.set_attr(grip, "aria-valuenow", format!("{}", (at * 100.0).round()));
}

/// Moves the divider `ev` lands on under the pointer.
fn follow(doc: &mut Document, ev: &Event) {
	let Some(rail) = doc.parent(ev.current) else {
		return;
	};
	let r = doc.rect(rail).raw();
	cut(doc, ev.current, (ev.x - r.x) / r.w.max(1.0));
}

/// Ends a drag of the divider `ev` lands on.
fn release(doc: &mut Document, ev: &Event) {
	let held = doc
		.state_mut::<Cut>(ev.current)
		.is_some_and(|c| std::mem::take(&mut c.held));
	if held {
		doc.remove_class(ev.current, "held");
		doc.release_pointer_capture();
	}
}

/// What a side's viewer shows from.
#[derive(Clone, Copy)]
enum Source<'a> {
	/// The side's bytes.
	Bytes(&'a Arc<[u8]>),
	/// The worktree file on this machine (too large to read).
	File(&'a Path),
}

/// Where one side's file is: its viewer id, repository-relative path and
/// revision (`None`: the worktree).
struct At {
	/// The side's viewer id ([`ids`]).
	view: u64,
	/// The file's path on this side.
	path: String,
	/// The revision it is stored at.
	rev:  Option<String>,
}

/// One side of block `id`'s change: its label with the viewer's tools, the
/// viewer or a card, and a facts line; the side's viewer when it shows
/// media.
#[expect(clippy::too_many_arguments, reason = "one side's rendering inputs")]
fn side(
	app: &mut Aiden,
	id: u64,
	col: NodeId,
	side: &Side,
	at: At,
	label: &str,
	link: &Link,
	waker: &aiden_thread::Wake,
) -> Option<Viewer> {
	let new = owner(at.view).is_some_and(|(_, new)| new);
	let origin = Origin::block(app, id);
	// The worktree file on this machine, when this side is it.
	let local = git::root(app, id)
		.filter(|p| at.rev.is_none() && crate::session::hosts::on_this_machine(p.host))
		.map(|p| p.root.join(&at.path));
	let ui = &mut app.ui;
	let pm = if new { "+" } else { "−" };
	let mut tools = NodeId::default();
	let mut frame = NodeId::default();
	let mut meta_node = NodeId::default();
	ui!(retain ui, col =>
		<div class="kd-w">
			<div class="kd-mlab">
				<span class="pm">{pm}</span><span class="lb" title={label}>{label}</span>
				<span ref={&mut tools} class="kd-mtools"/>
			</div>
			<div ref={&mut frame} class="kd-mbox" class:none={matches!(side, Side::Empty)} on:pointerdown={|_, ev| {
				if ev.button == PointerButton::Secondary && ev.is_prevented() {
					ev.stop();
				}
			}}/>
			<div ref={&mut meta_node} class="kd-mmeta"/>
		</div>
	);
	let lfs = side.lfs_oid().map(|oid| format!("LFS {}", short(oid)));
	let mut meta: Vec<String> = Vec::new();
	let path = Path::new(&at.path);
	let shown = match (side, local.as_deref()) {
		(Side::Media { bytes, size, .. }, _) if !bytes.is_empty() => {
			let kind = aiden_editor::sniff(path, &bytes[..bytes.len().min(SNIFF_LEN)]);
			Some((kind, *size, Source::Bytes(bytes)))
		},
		// Too large to read, but a player streams it from the file itself.
		(Side::TooLarge { size, .. }, Some(file)) if Kind::guess(path) == Kind::External => {
			Some((Kind::External, *size, Source::File(file)))
		},
		_ => None,
	};
	if let Some((kind, size, source)) = shown {
		let view_id = at.view;
		let waker_c = waker.clone();
		ui.provide(frame, EditorPolicy {
			waker: Some(std::rc::Rc::new(move |_, _| waker_c.clone())),
			..Default::default()
		});
		ui.on_action::<EditorAction>(frame, move |doc, action| match action {
			EditorAction::Asset(path) => {
				let path = path.clone();
				crate::view::defer(doc, move |app| asset(app, view_id, &path));
				true
			},
			EditorAction::CopyImage(data) => {
				let data = data.clone();
				crate::view::defer(doc, move |app| app.system.set_clipboard(data));
				true
			},
			EditorAction::Menu { x, y, at: MenuContext::Image { pixel } } => {
				let (x, y, pixel) = (*x, *y, pixel.is_some());
				crate::view::defer(doc, move |app| menu(app, frame, x, y, pixel));
				true
			},
			EditorAction::Feel(feel) => {
				let haptic = match feel {
					Feel::Selection => Haptic::Selection,
					Feel::Light => Haptic::Light,
					Feel::Medium => Haptic::Medium,
					Feel::Success => Haptic::Success,
					Feel::Warning => Haptic::Warning,
					Feel::Error => Haptic::Error,
				};
				crate::view::defer(doc, move |app| touch::haptic(app, haptic));
				true
			},
			_ => false,
		});
		let mut raw = MediaView::new(frame, tools).with_readout();
		raw.link(ui, Some(link));
		// A video or audio file plays from a path on this machine: the
		// worktree file itself, else a copy of the bytes.
		let copy = match (kind, source) {
			(Kind::External, Source::Bytes(bytes)) if local.is_none() => {
				let name = path.file_name().unwrap_or(path.as_os_str());
				LocalCopy::write(at.view, name, bytes)
					.inspect_err(
						|error| tracing::warn!(path = %at.path, %error, "no local copy of a git side"),
					)
					.ok()
			},
			_ => None,
		};
		let file = copy.as_ref().map(LocalCopy::path).or(local.as_deref());
		let content = match source {
			Source::Bytes(bytes) => Content::of(kind, bytes, file),
			Source::File(file) => Content::External(file),
		};
		let picture = matches!(content, Content::Picture(_));
		let drawn = matches!(content, Content::Picture(_) | Content::Model(_) | Content::External(_));
		ui.toggle_class(frame, "img", drawn);
		raw.show(ui, content, &at.path, waker);
		let view = MediaHandle::mount_view(ui, raw);
		let mut viewer = Viewer {
			view,
			frame,
			meta: meta_node,
			path: at.path,
			rev: at.rev,
			kind,
			size,
			lfs,
			picture,
			_copy: copy,
			facts: Vec::new(),
			readout: String::new(),
		};
		facts_line(ui, &mut viewer);
		return Some(viewer);
	}
	let props = match side {
		Side::Empty => {
			let text = if new {
				tr!("git.diff_media.deleted")
			} else {
				tr!("git.diff_media.did_not_exist")
			};
			let hint = if new {
				tr!("git.diff_media.the_file_is_gone_on_this")
			} else {
				tr!("git.diff_media.the_file_is_new_on_this")
			};
			Empty::default().title(text).body(hint)
		},
		Side::Text { size, .. } => {
			meta.push(tr!("git.diff_media.text").into_owned());
			meta.push(bytes(*size));
			Empty::default()
				.icon(Icon::Doc)
				.title(tr!("git.diff_media.text_content"))
				.body(tr!("git.diff_media.not_comparable_with_the_other_side"))
		},
		// An older host sends a binary side's size only.
		Side::Media { size, .. } => {
			meta.push(tr!("git.diff_media.binary").into_owned());
			meta.push(bytes(*size));
			Empty::default()
				.icon(Icon::Box)
				.title(tr!("git.diff_media.binary_file"))
				.body(tr!("git.diff_media.no_preview_for_this_format"))
		},
		Side::TooLarge { size, .. } => {
			meta.push(bytes(*size));
			Empty::default()
				.icon(Icon::Warn)
				.title(tr!("git.diff_media.too_large_to_show"))
				.body(tr!(
					"git.diff_media.value_is_over_the_value2_limit",
					value = bytes(*size),
					value2 = bytes(MAX_FILE_BYTES)
				))
		},
		Side::LfsMissing { oid, size } => {
			meta.push(bytes(*size));
			Empty::default()
				.icon(Icon::Database)
				.title(tr!("git.diff_media.lfs_object_not_fetched"))
				.body(format!("{} · {}", short(oid), bytes(*size)))
		},
	}
	.skin(aiden_kit::EmptySkin {
		root: "kd-mcard",
		icon: "kd-card-ic",
		title: "t",
		body: "s",
		..Default::default()
	});
	let missing = matches!(side, Side::LfsMissing { .. });
	let card = ui!(retain ui, frame =>
		<Empty props={props} class:warn={matches!(side, Side::TooLarge { .. })} class:lfs={missing}/>
	);
	if missing
		&& let Some(origin) = origin
		&& let Some(actions) = ui.component_state::<Empty>(card).map(|s| s.actions)
	{
		ui.on_action::<MediaAction>(actions, |doc, act| {
			let origin = act.0.clone();
			crate::view::defer(doc, move |app| {
				git::run(app, &origin, Op::Lfs(LfsOp::Pull));
				app.render();
			});
			true
		});
		ui!(retain ui, actions =>
			<button class="btn sm" title="git lfs pull" on:click={MediaAction(origin)}>
				<i:download/>{tr!("git.diff_media.pull_lfs_objects")}
			</button>
		);
	}
	meta.extend(lfs);
	patch_meta(ui, meta_node, &meta, None);
	None
}

/// Patches facts line `meta` with `parts` (`·`-separated) and optional pixel
/// readout (visible while nonempty).
fn patch_meta(doc: &mut Document, meta: NodeId, parts: &[String], px: Option<&str>) {
	let tokens = parts.iter().enumerate().flat_map(|(i, part)| {
		(i != 0)
			.then_some((i, true, "·"))
			.into_iter()
			.chain([(i, false, part.as_str())])
	});
	ui!(patch doc, meta =>
		<div class="kd-mmeta">
			for (i, sep, text) in tokens, key = (i, sep) {
				<span class:sep={sep}>{text}</span>
			}
			if let Some(readout) = px {
				<span class="kd-px" class:on={!readout.is_empty()} aria-live="polite">{readout}</span>
			}
		</div>
	);
}

/// Brings `viewer`'s facts line up to what it shows: the format and size
/// a picture or model reports once read (else the kind), the file's size
/// and LFS object, then the pixel under the pointer.
fn facts_line(ui: &mut Document, viewer: &mut Viewer) {
	let facts = viewer.view.get(ui).and_then(|v| v.facts(ui));
	let mut now = Vec::new();
	match &facts {
		Some(MediaFacts::Image(f)) if f.width > 0 => {
			now.push(f.format.to_owned());
			now.push(format!("{}×{}", f.width, f.height));
		},
		Some(MediaFacts::Model(f)) if !f.format.is_empty() => {
			now.push(f.format.to_owned());
			now.extend(Some(f.primitives()).filter(|p| !p.is_empty()));
		},
		_ => now.push(viewer.kind.label().into_owned()),
	}
	now.push(bytes(viewer.size));
	now.extend(viewer.lfs.clone());
	let readout = match &facts {
		Some(MediaFacts::Image(f)) => f.readout().unwrap_or_default(),
		_ => String::new(),
	};
	if now != viewer.facts || readout != viewer.readout {
		patch_meta(ui, viewer.meta, &now, Some(&readout));
		viewer.facts = now;
		viewer.readout = readout;
	}
}

/// Advances block `id`'s viewers (worker results, camera motion, the link,
/// models and players), swaps a picture that cannot decode for a card and
/// keeps the facts lines in step; true while they need frames.
pub fn tick(app: &mut Aiden, id: u64, now: f64) -> bool {
	let side = app.session.settings.git.diff_image_split;
	let Some((ui, diff)) = split(app, id) else {
		return false;
	};
	let media = &mut diff.media;
	let mut handles = Vec::with_capacity(2);
	if let Some(v) = &media.old {
		handles.push(v.view);
	}
	if let Some(v) = &media.new {
		handles.push(v.view);
	}
	if handles.is_empty() {
		return false;
	}
	let more = editor_media::tick_handles(ui, &handles, now);
	let mut failed = false;
	for viewer in [&mut media.old, &mut media.new].into_iter().flatten() {
		let failure = if viewer.picture {
			viewer
				.view
				.get(ui)
				.and_then(|v| v.image())
				.and_then(|i| i.get(ui))
				.and_then(|i| i.failure())
				.map(|f| (matches!(f.kind, FailureKind::TooLarge(_)), f.detail.clone()))
		} else {
			None
		};
		if let Some((large, detail)) = failure {
			let title = if large {
				tr!("git.diff_media.too_large_to_show")
			} else {
				tr!("git.diff_media.can_t_show_this_image")
			};
			viewer.picture = false;
			failed = true;
			ui.remove_class(viewer.frame, "img");
			let card = Content::Card { icon: Icon::Warn.any(), title: &title, detail: &detail };
			let waker = &media.waker;
			viewer
				.view
				.with(ui, |ui, v| v.show(ui, card, &viewer.path, waker));
		}
		if viewer
			.view
			.with(ui, |ui, v| v.take_facts_changed(ui))
			.unwrap_or(false)
		{
			facts_line(ui, viewer);
		}
	}
	// A picture that cannot decode leaves nothing to slide over.
	if failed {
		lay(ui, media, side);
	}
	more
}

/// Answers the sibling files block `id`'s viewers asked of git that arrived
/// (after the repositories' poll).
pub fn poll(app: &mut Aiden, id: u64) {
	let Some(diff) = surface_mut(app, id) else {
		return;
	};
	if diff.media.asks.is_empty() {
		return;
	}
	let mut asks = std::mem::take(&mut diff.media.asks);
	let mut answers = Vec::new();
	if let Some(repo) = git::repo_mut(app, id) {
		asks.retain(|(ticket, new, path)| {
			let Some(blob) = repo.take_blob(*ticket) else {
				return true;
			};
			answers.push((*new, path.clone(), answer(blob)));
			false
		});
	}
	let Some((ui, diff)) = split(app, id) else {
		return;
	};
	diff.media.asks = asks;
	for (new, path, bytes) in answers {
		let slot = if new {
			&mut diff.media.new
		} else {
			&mut diff.media.old
		};
		if let Some(viewer) = slot {
			viewer.view.with(ui, |ui, v| v.asset(ui, &path, bytes));
		}
	}
}

/// A sibling file read from git as a viewer takes it.
fn answer(blob: Blob) -> Result<Arc<[u8]>, String> {
	match blob {
		Blob::Bytes { bytes, .. } => Ok(bytes),
		Blob::Missing => Err(tr!("git.diff_media.not_in_this_revision").into_owned()),
		Blob::TooLarge { size } => Err(tr!(
			"git.diff_media.value_is_over_the_value2_limit_2",
			value = bytes(size),
			value2 = bytes(MAX_BLOB_BYTES)
		)),
		Blob::LfsMissing { oid, .. } => {
			Err(tr!("git.diff_media.lfs_object_value_not_fetched", value = short(&oid)))
		},
		Blob::Failed(error) => Err(error),
	}
}

/// `rel` (a model's sibling file, relative to the model) beside
/// repository-relative `path`, normalized; `None` when it leaves the
/// repository.
fn sibling(path: &str, rel: &str) -> Option<String> {
	if rel.starts_with('/') {
		return None;
	}
	let mut parts: Vec<&str> = path.split('/').collect();
	parts.pop();
	for part in rel.split(['/', '\\']) {
		match part {
			"" | "." => {},
			".." => {
				parts.pop()?;
			},
			part => parts.push(part),
		}
	}
	(!parts.is_empty()).then(|| parts.join("/"))
}

/// Answers a viewer's request for the file `rel` beside its own.
///
/// Viewer `view` (a side's id, see [`owner`]) is served through
/// [`EditorAction::Asset`]: read at the side's revision, from the worktree
/// through the file service, else from git where the repository is
/// ([`poll`] answers).
pub fn asset(app: &mut Aiden, view: u64, rel: &str) {
	let Some((block, new)) = owner(view) else {
		return;
	};
	let Some(viewer) = surface(app, block).and_then(|d| {
		if new {
			d.media.new.as_ref()
		} else {
			d.media.old.as_ref()
		}
	}) else {
		return;
	};
	let (path, rev) = (sibling(&viewer.path, rel), viewer.rev.clone());
	let place = git::root(app, block);
	let deliver = move |app: &mut Aiden, rel: &str, bytes: Result<Arc<[u8]>, String>| {
		let Some((ui, diff)) = split(app, block) else {
			return;
		};
		let slot = if new {
			&diff.media.new
		} else {
			&diff.media.old
		};
		if let Some(viewer) = slot {
			viewer.view.with(ui, |ui, v| v.asset(ui, rel, bytes));
		}
	};
	let (Some(path), Some(place)) = (path, place) else {
		return deliver(app, rel, Err(tr!("git.diff_media.outside_the_repository").into_owned()));
	};
	let Some(rev) = rev else {
		let file = FileRef {
			host: place.host,
			path: aiden_files::proto::join(&place.root, path.as_bytes()),
		};
		let rel_owned = rel.to_owned();
		crate::view::file::read_through(
			app,
			ReadOwner::Viewer(view),
			&file,
			Vec::new(),
			u64::MAX,
			move |app, read| {
				deliver(
					app,
					&rel_owned,
					read
						.map(|(bytes, _)| Arc::from(bytes))
						.map_err(|err| err.to_string()),
				);
			},
		);
		return;
	};
	let Some(repo) = git::repo_mut(app, block) else {
		return deliver(app, rel, Err(tr!("git.diff_media.the_repository_is_not_open").into_owned()));
	};
	let ticket = repo.read_blob(format!("{rev}:{path}"));
	if let Some(diff) = surface_mut(app, block) {
		diff.media.asks.push((ticket, new, rel.to_owned()));
	}
}

/// Whether block `id`'s open change is fully presented as far as media go.
///
/// Its content is decided (no loading skeleton or streaming diff) and
/// every viewer finished its background work (pictures on screen or
/// failed, models parsed with their files, players loaded). Scenarios
/// settle on it for text and media changes alike.
pub fn settled(app: &Aiden, id: u64) -> bool {
	super::body::decided(app, id)
		&& surface(app, id).is_some_and(|d| {
			[&d.media.old, &d.media.new]
				.into_iter()
				.flatten()
				.all(|v| v.view.get(&app.ui).is_none_or(|view| view.settled(&app.ui)))
		})
}

/// The `state` JSON's `media` of block `id`.
///
/// Each viewer side's kind and, for a picture, its zoom (percent) and
/// rectangle in its view (`[x, y, w, h]`, CSS px), for a model its format
/// and triangles; `null` sides show no viewer. `slider`: the share of the
/// stage left of the divider while the pictures are under the slider, else
/// `null`.
pub fn state(app: &Aiden, id: u64) -> serde_json::Value {
	let side = |v: &Option<Viewer>| {
		v.as_ref().map(|v| {
			let view = v.view.get(&app.ui);
			match view.and_then(|view| view.facts(&app.ui)) {
				Some(MediaFacts::Image(f)) => serde_json::json!({
					"kind": v.kind.label(),
					"zoom": f.zoom,
					"rect": view
						.and_then(|view| view.image())
						.and_then(|i| i.get(&app.ui))
						.and_then(|i| i.image_rect()),
				}),
				Some(MediaFacts::Model(f)) => serde_json::json!({
					"kind": v.kind.label(),
					"format": f.format,
					"triangles": f.triangles,
				}),
				None => serde_json::json!({ "kind": v.kind.label() }),
			}
		})
	};
	surface(app, id).map_or(serde_json::Value::Null, |d| {
		let slider = d
			.media
			.host
			.filter(|&host| app.ui.has_class(host, "swipe"))
			.and_then(|_| app.ui.state::<Cut>(d.media.grip))
			.map(|c| c.at);
		serde_json::json!({
			"old": side(&d.media.old),
			"new": side(&d.media.new),
			"slider": slider,
		})
	})
}

/// ⌘+ / ⌘− / ⌘0 while block `id`'s surface compares pictures: zooms the
/// focused side's (else the new one's; the link moves the other). False
/// when no picture shows (the keys then size the diff text).
pub fn zoom(app: &mut Aiden, id: u64, step: Zoom) -> bool {
	let Some((ui, diff)) = split(app, id) else {
		return false;
	};
	let media = &mut diff.media;
	let focused = |v: &Viewer| {
		ui.focused()
			.is_some_and(|f| ui.ancestors(f).any(|a| a == v.frame))
	};
	let old = media.old.as_mut().filter(|v| v.picture);
	let new = media.new.as_mut().filter(|v| v.picture);
	let viewer = match (old, new) {
		(Some(old), _) if focused(old) => old,
		(_, Some(new)) => new,
		(Some(old), None) => old,
		(None, None) => return false,
	};
	let Some(img) = viewer.view.get(ui).and_then(|v| v.image()) else {
		return false;
	};
	img.with(ui, |ui, view| match step {
		Zoom::In => view.step_zoom(ui, true),
		Zoom::Out => view.step_zoom(ui, false),
		Zoom::Reset => view.zoom(ui, ImageZoom::Fit, None),
	});
	true
}

/// The context menu of image view `media_root` at viewport (`x`, `y`); `pixel`:
/// the pointer is over the image (Copy color applies). Fit and Actual size
/// share a Zoom row, Fit's plate lit while the image is fitted.
pub fn menu(app: &mut Aiden, media_root: NodeId, x: f32, y: f32, pixel: bool) {
	let mut items = vec![
		MenuItem::new(tr!("git.diff_media.copy_image"))
			.lead(Icon::Copy)
			.sub(crate::view::menus::spelled("cmd+c"))
			.on_click(move |doc| editor_media::copy_image(doc, media_root)),
	];
	if pixel {
		items.push(
			MenuItem::new(tr!("git.diff_media.copy_color"))
				.lead(Icon::Image)
				.sub(crate::view::menus::spelled("shift+cmd+c"))
				.on_click(move |doc| editor_media::copy_color(doc, media_root)),
		);
	}
	let fitted = MediaHandle::from_root(media_root)
		.with(&mut app.ui, |doc, view| {
			view
				.image()
				.and_then(|img| img.with(doc, |_, v| v.fitted()))
		})
		.flatten()
		.unwrap_or(true);
	let zoom = move |to: ImageZoom| -> std::rc::Rc<dyn Fn(&mut Aiden)> {
		std::rc::Rc::new(move |app: &mut Aiden| {
			MediaHandle::from_root(media_root).with(&mut app.ui, |doc, view| {
				if let Some(img) = view.image() {
					img.with(doc, |doc, v| v.zoom(doc, to, None));
				}
			});
		})
	};
	let fit = tr!("git.diff_media.fit");
	let fit = match "cmd+0".parse::<aiden_ui::Shortcut>() {
		Ok(keys) => {
			let caps = crate::view::keymap::caps(&[keys]);
			format!("{fit}  {}", crate::view::keymap::label(&caps))
		},
		Err(_) => fit.into_owned(),
	};
	items.push(MenuItem::separator());
	items.push(crate::view::menus::icon_row(tr!("git.diff_media.zoom"), Icon::ZoomIn, vec![
		crate::view::menus::RowButton {
			icon:  Icon::Fit,
			title: fit,
			on:    fitted,
			run:   zoom(ImageZoom::Fit),
		},
		crate::view::menus::RowButton {
			icon:  Icon::Expand,
			title: tr!("git.diff_media.actual_size").into_owned(),
			on:    false,
			run:   zoom(ImageZoom::Hundred),
		},
	]));
	crate::view::menus::open_at(app, x, y, items);
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use aiden_git::asset::{Assets, Side};

	use super::{bytes, ids, owner, pictures, sibling};

	#[test]
	fn only_a_picture_on_both_sides_slides() {
		let png = || Side::Media {
			size:  16,
			lfs:   None,
			bytes: Arc::from(&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..]),
		};
		let changed = Assets { old: png(), new: png() };
		assert!(pictures(&changed, "badge.png"));
		// Added or deleted: one side has nothing to slide over.
		let added = Assets { old: Side::Empty, new: png() };
		assert!(!pictures(&added, "badge.png"));
		let deleted = Assets { old: png(), new: Side::Empty };
		assert!(!pictures(&deleted, "badge.png"));
	}

	#[test]
	fn sizes_read_in_binary_units() {
		assert_eq!(bytes(512), "512 B");
		assert_eq!(bytes(1536), "1.5 KB");
		assert_eq!(bytes(40 * 1024 * 1024), "40 MB");
	}

	#[test]
	fn viewer_ids_map_back_to_their_block_and_side() {
		let (old, new) = ids(7);
		assert_eq!(owner(old), Some((7, false)));
		assert_eq!(owner(new), Some((7, true)));
		assert_eq!(owner(7), None);
		// Surface media viewers' ids are theirs.
		assert_eq!(owner(0b0111 << 60 | 3), None);
		assert_eq!(owner(1 << 63), None);
	}

	#[test]
	fn siblings_resolve_beside_the_file_inside_the_repository() {
		assert_eq!(sibling("models/house.obj", "house.mtl").as_deref(), Some("models/house.mtl"));
		assert_eq!(
			sibling("models/house.obj", "./tex/brick.png").as_deref(),
			Some("models/tex/brick.png")
		);
		assert_eq!(sibling("models/house.obj", "../brick.png").as_deref(), Some("brick.png"));
		assert_eq!(sibling("house.obj", "tex\\brick.png").as_deref(), Some("tex/brick.png"));
		assert_eq!(sibling("house.obj", "../brick.png"), None);
		assert_eq!(sibling("models/house.obj", "/etc/passwd"), None);
	}
}
