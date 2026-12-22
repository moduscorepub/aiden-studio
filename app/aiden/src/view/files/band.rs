//! The Files pane's views in the title bar, over the pane.
//!
//! Tiles with horizontal tabs keep the band of the tab bar over the Files
//! pane free (the lead's `--ft-free`, files-layout.css). While the pane
//! shows a git checkout, its views sit there as a small segmented control
//! (`.tb-fv`, files.css), right aligned a gap before where the pane's edge
//! lands, fading in there as the pane slides in: Files, Changes and
//! Branches & tags (unless `file_tree.view_tabs` is off). A click on
//! another view shows it; on the one shown, it hides the pane, and the
//! control fades out where it stands: the pane tools' Files toggle opens it
//! again.
//!
//! Where the band has no room for it beside the session button's name, the
//! name folds away and the button keeps its glyph (its name still its
//! tooltip and accessible name). Where it has no room even so (a narrow
//! pane, a large avatar: [`fit`] measures each frame), it leaves the band,
//! the name comes back and the header's title drops the views down instead
//! ([`super::switch`]), as in every other layout, where the control never
//! shows. While it shows, the Changes sheet leaves out what it says: its ±
//! (`.ft.tabs`).
//!
//! DOM (the tab bar's `.tb-lead`, after the session button):
//!
//! ```text
//! div.tb-fv[role=group]  (.out: out of the band (pane hidden, no views or no room), inert;
//!                         the lead .st-icon: the session name folded)
//!   button.fv-b ×3       Files · Changes · Branches & tags (.on: shown)
//! span.tb-fv-at          where the control ends while the pane shows ([`fit`])
//! ```

use aiden_ui::{NodeId, css::Length, ui};
use aiden_studio_icons::Icon;

use super::{FilesTab, Aiden};
use crate::view::{tabbar, zoom};

/// Room (CSS px, the tab bar's zoom) kept between the lead's last button
/// and the control.
const TO: f32 = 4.0;

/// The session name's room (CSS px) beyond the name: 6 before it, 2 after
/// (files-layout.css, `.tn-session-tab .nm`).
const NAME_ROOM: f32 = 8.0;

/// The control in the band ([`mount`], [`fit`]).
#[derive(Debug, Default)]
pub struct Band {
	/// `div.tb-fv`.
	root: NodeId,
	/// `span.tb-fv-at`.
	at:   NodeId,
	/// The layout has the band: the control shows (as measured).
	here: bool,
	/// How the control stands beside the shown pane.
	fit:  Fit,
	/// The session name's frame width last given (`--st-nm`, CSS px).
	name: f32,
	/// The lead's width without that frame last given (`--tb-lead-bare`,
	/// viewport px).
	bare: f32,
}

/// Whether the band beside the shown pane has room for the control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fit {
	/// Beside the session button whole.
	#[default]
	Full,
	/// Only with the session button's name folded away.
	Icon,
	/// Not at all: the header's title drops the views down.
	Out,
}

#[derive(Clone, Copy)]
struct Pick(FilesTab);

/// The views, in their segments' order.
const VIEWS: [FilesTab; 3] = [FilesTab::Files, FilesTab::Changes, FilesTab::Refs];

fn view_name(tab: FilesTab) -> std::borrow::Cow<'static, str> {
	match tab {
		FilesTab::Files => aiden_i18n::tr!("files_companion.files_mod.files"),
		FilesTab::Changes => aiden_i18n::tr!("files_companion.files_mod.changes"),
		FilesTab::Refs => aiden_i18n::tr!("files_companion.files_mod.branches_and_tags"),
	}
}

/// Mounts the control at the end of the tab bar's lead (after the session
/// button, [`crate::view::sessions::mount`]).
pub fn mount(app: &mut Aiden) {
	let lead = tabbar::lead(app);
	let ui = &mut app.ui;
	let root = ui!(retain ui, lead =>
		<div class="tb-fv" role="group"
			aria-label={aiden_i18n::tr!("files_companion.files_mod.files_pane")}>
			<button class="fv-b" type="button" aria-label={view_name(FilesTab::Files)}
				on:click={Pick(FilesTab::Files)}><i:files/></button>
			<button class="fv-b" type="button" aria-label={view_name(FilesTab::Changes)}
				on:click={Pick(FilesTab::Changes)}><i:diff/></button>
			<button class="fv-b" type="button" aria-label={view_name(FilesTab::Refs)}
				on:click={Pick(FilesTab::Refs)}><i:branch/></button>
		</div>
	);
	let at = ui!(retain ui, lead => <span class="tb-fv-at" aria-hidden="true"/>);
	ui.on_action::<Pick>(root, |doc, pick| {
		let tab = pick.0;
		crate::view::defer(doc, move |app| self::pick(app, tab));
		true
	});
	app.tree.band = Band { root, at, ..Band::default() };
	sync(app);
}

/// A click on `tab`'s segment: the view shown hides the pane; another view
/// shows.
fn pick(app: &mut Aiden, tab: FilesTab) {
	if tab == super::tab(app) {
		super::toggle(app);
	} else {
		super::switch::choose(app, tab);
	}
}

/// Whether the pane has views to switch: a git checkout, with View tabs on.
fn views(app: &Aiden) -> bool {
	super::in_repo(app) && app.session.settings.file_tree.view_tabs
}

/// Whether the control shows the views in the band beside the shown pane.
pub(super) fn holds(app: &Aiden) -> bool {
	let band = &app.tree.band;
	band.here && band.fit != Fit::Out && super::shows(app) && views(app)
}

/// Brings the control up to the pane: its views with the one shown marked
/// while it [`holds`] them, else faded out of the band.
pub fn sync(app: &mut Aiden) {
	let root = app.tree.band.root;
	if root == NodeId::default() {
		return;
	}
	let out = !holds(app);
	let shown = super::tab(app);
	let lead = tabbar::lead(app);
	app.ui
		.toggle_class(lead, "st-icon", !out && app.tree.band.fit == Fit::Icon);
	app.ui
		.memo::<Band, _>(root, (shown, out, aiden_i18n::revision()), |doc, root| {
			doc.toggle_class(root, "out", out);
			if out {
				doc.set_attr(root, "inert", true);
			} else {
				doc.remove_attr(root, "inert");
			}
			let buttons = doc.children(root).to_vec();
			for (&button, tab) in buttons.iter().zip(VIEWS) {
				let on = tab == shown;
				let title = if on {
					super::toggle_title(true)
				} else {
					view_name(tab).into_owned()
				};
				doc.toggle_class(button, "on", on);
				doc.set_attr(button, "aria-pressed", if on { "true" } else { "false" });
				doc.set_attr(button, "title", title);
			}
		});
}

/// Measures whether the control has room in the band beside the shown pane
/// (each frame, after layout): from the lead's last button and [`TO`] to
/// where it ends (`.tb-fv-at`, a gap before the pane's edge), counted as if
/// the session button showed its name whole, then as if it showed none
/// ([`Fit`]). The name keeps its width however much of it shows and nothing
/// else in the lead hangs on the answer, so the room measured is the same
/// whatever the answer: no answer flips the next.
pub fn fit(app: &mut Aiden) {
	let Band { root, at, here, fit, .. } = app.tree.band;
	if root == NodeId::default() {
		return;
	}
	measure_lead(app);
	let now_here = app.ui.rendered(root);
	let mut now_fit = fit;
	let zoom = zoom::factor(app);
	let name = now_here.then(|| session_name(app)).flatten();
	// The name's frame is as wide as the name and its room, so its fold
	// glides from there.
	if let Some((_, full)) = name {
		let px = full / zoom;
		if (px - app.tree.band.name).abs() > 0.01 {
			app.tree.band.name = px;
			let lead = tabbar::lead(app);
			app.ui.style(lead).var("--st-nm", Length::Px(px));
		}
	}
	// Measured once the pane's room is the stage's (`sync_width`), not in
	// a frame between the pane turning on and its sync.
	if now_here && app.tree.open && super::shows(app) && views(app) {
		let lead = tabbar::lead(app);
		let children = app.ui.children(lead).to_vec();
		let mut start = app.ui.rect(lead).raw().x;
		// Its buttons, not the session hairline (`::after`), which stands
		// past the room.
		for n in children {
			if n != root && n != at && app.ui.node(n).pseudo.is_none() && app.ui.rendered(n) {
				let r = app.ui.rect(n).raw();
				if r.w > 0.0 {
					start = start.max(r.x + r.w);
				}
			}
		}
		let end = app.ui.rect(at).raw().x;
		let need = app.ui.rect(root).raw().w - 0.5;
		// The name's frame shows `shown` of its `full` width now.
		let (shown, full) = name.unwrap_or_default();
		let whole = end - start - TO * zoom - (full - shown);
		now_fit = if whole >= need {
			Fit::Full
		} else if whole + full >= need {
			Fit::Icon
		} else {
			Fit::Out
		};
	}
	if (now_here, now_fit) == (here, fit) {
		return;
	}
	app.tree.band.here = now_here;
	app.tree.band.fit = now_fit;
	sync(app);
	app.render();
}

/// Gives the band's room (files-layout.css) the lead's width from the last
/// layout: `--tb-lead-w` as it stands, which tiles' tabs keep clear of the
/// pane by, and `--tb-lead-bare` without the session name's frame, which a
/// glide beside the sliding pane counts at its landing width instead. The
/// name folds on its own spring meanwhile; a target measured from it each
/// frame would restart the glide every frame.
fn measure_lead(app: &mut Aiden) {
	let lead = tabbar::lead(app);
	let w = app.ui.box_size(lead).w;
	let name = name_frame(app).map_or(0.0, |frame| app.ui.box_size(frame).w);
	app.ui.style(lead).var("--tb-lead-w", Length::Px(w));
	// Lead and frame both move as the name folds: their difference only
	// stands still within layout's rounding.
	let bare = w - name;
	if (bare - app.tree.band.bare).abs() > 0.25 {
		app.tree.band.bare = bare;
		app.ui.style(lead).var("--tb-lead-bare", Length::Px(bare));
	}
}

/// The session button's name frame (`.nmw`, files-layout.css); `None` while
/// the button is hidden (one session).
fn name_frame(app: &Aiden) -> Option<NodeId> {
	let bar = crate::view::sessions::bar(app);
	if !app.ui.rendered(bar) {
		return None;
	}
	app.ui
		.children(bar)
		.iter()
		.copied()
		.find(|&n| app.ui.has_class(n, "nmw"))
}

/// The session button's name frame ([`name_frame`]): the width it shows now
/// and the name's own with its room, viewport px.
fn session_name(app: &mut Aiden) -> Option<(f32, f32)> {
	let frame = name_frame(app)?;
	let name = app.ui.children(frame).first().copied()?;
	let shown = app.ui.rect(frame).raw().w;
	let full = app.ui.rect(name).raw().w + NAME_ROOM * zoom::factor(app);
	Some((shown, full))
}
