//! WebExtensions in the window's web views: Safari's `WKWebExtension`
//! (macOS 15.4 and later, pages drawn by `WKWebView`; [`availability`]).
//!
//! One `WKWebExtensionController` serves the process. Every `WKWebView`
//! page joins it as it is made (`configure`), except the pages of the
//! agent's website data store ([`AGENT_STORE`]), so agents browse without
//! the user's extensions. The app names the unpacked extension folders to
//! load ([`set`]); each loads with every permission and site its manifest
//! asks for granted, adding it being the consent, and under a stable unique
//! identifier (its id), so its storage survives restarts. A folder whose
//! `manifest.json` changed loads again.
//!
//! The web views are the extensions' tabs (`opened`, `closed`; the one
//! focused last is the active one, `activated`), all in one window. The
//! app shows each extension's action ([`extensions`]) and performs it on a
//! press ([`perform`]): the extension hears the click, or its popup shows
//! in a popover under the button, in the web view under it as its tab.
//! What extensions show changes as they load and as their actions update
//! (badges, icons, titles): [`on_change`] hears it.

use std::{
	cell::{Cell, RefCell},
	path::{Path, PathBuf},
	rc::Rc,
	time::SystemTime,
};

use block2::{DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::{
	AnyThread as _, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
	rc::{Retained, Weak},
	runtime::{NSObject, ProtocolObject},
};
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage, NSView};
use objc2_core_foundation::CGSize;
use objc2_foundation::{
	NSArray, NSDictionary, NSError, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSize, NSString,
	NSUInteger, NSURL, ns_string,
};
use objc2_web_kit::{
	WKWebExtension, WKWebExtensionAction, WKWebExtensionContext,
	WKWebExtensionContextPermissionStatus, WKWebExtensionController,
	WKWebExtensionControllerConfiguration, WKWebExtensionControllerDelegate, WKWebExtensionTab,
	WKWebExtensionWindow, WKWebView, WKWebViewConfiguration,
};

use super::Post as _;
use crate::{Rect, WebStore, WebViewId};

/// The website data store whose pages run no extensions: the one agents'
/// pages keep their data in.
pub const AGENT_STORE: &str = "agent";

/// The side of an action's icon, in px (16 points at 2×).
const ICON_PX: f64 = 32.0;

/// Whether extensions can run in this process's web views.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
	/// They can.
	Ready,
	/// macOS is older than 15.4.
	OldMacOs,
	/// The pages are drawn by WPE WebKit (ABKit), which has no extensions.
	OtherEngine,
}

/// Whether extensions can run in this process's web views now.
pub fn availability() -> Availability {
	if !objc2::available!(macos = 15.4) {
		Availability::OldMacOs
	} else if super::wpe::enabled() {
		Availability::OtherEngine
	} else {
		Availability::Ready
	}
}

/// One extension the app named ([`set`]), as it shows now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebExtension {
	/// The id the app named it by.
	pub id:          String,
	/// Its name (the id until it loaded).
	pub name:        String,
	/// Its version, empty when it names none.
	pub version:     String,
	/// Its description, empty when it has none.
	pub description: String,
	/// The permissions and site patterns it was granted, sorted.
	pub permissions: Vec<String>,
	/// Where it is.
	pub phase:       WebExtensionPhase,
}

/// Where a [`WebExtension`] is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebExtensionPhase {
	/// It is loading.
	Loading,
	/// It could not load: WebKit's reason.
	Failed(String),
	/// It runs; its toolbar action, when its manifest declares one.
	Ready(Option<WebExtensionAction>),
}

/// An extension's toolbar action for the active tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebExtensionAction {
	/// Its title (the extension's name when it sets none).
	pub label:   String,
	/// Its badge, empty when none.
	pub badge:   String,
	/// Whether it can be performed.
	pub enabled: bool,
	/// Its icon as a PNG, 32 px square, when it has one.
	pub icon:    Option<Vec<u8>>,
}

/// An extension the app named, and where its loading is.
struct Loaded {
	/// The id the app named it by.
	id:         String,
	/// Its folder.
	dir:        PathBuf,
	/// When its `manifest.json` last changed (`None`: unreadable).
	stamp:      Option<SystemTime>,
	/// Its load: a later one replaces it, and an answer for an earlier one
	/// is dropped.
	ticket:     u64,
	/// Its manifest declares a toolbar action.
	has_action: bool,
	/// Where it is.
	phase:      Phase,
}

/// Where a [`Loaded`] extension is.
#[derive(Clone)]
enum Phase {
	/// Its folder is being read.
	Loading,
	/// It runs in this context.
	Ready(Retained<WKWebExtensionContext>),
	/// It could not load.
	Failed(String),
}

/// The process's controller and what it loaded.
struct State {
	/// The controller every joining page has.
	controller: Retained<WKWebExtensionController>,
	/// Its delegate (the controller keeps it weakly).
	_delegate:  Retained<Delegate>,
	/// The one window holding every tab.
	window:     Retained<ExtWindow>,
	/// The extensions the app named, in its order.
	loaded:     Vec<Loaded>,
	/// The last load's ticket.
	tickets:    u64,
}

/// A web view that is an extensions' tab.
struct Tab {
	/// Its id.
	id:   WebViewId,
	/// The tab WebKit knows.
	tab:  Retained<ExtTab>,
	/// The app's view it is in (where a popup anchors).
	view: Weak<NSView>,
}

thread_local! {
	/// The controller, once a page or the app needed it.
	static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
	/// The open tabs, oldest first.
	static TABS: RefCell<Vec<Tab>> = const { RefCell::new(Vec::new()) };
	/// The active tab.
	static ACTIVE: Cell<Option<WebViewId>> = const { Cell::new(None) };
	/// What [`on_change`] registered.
	static LISTENERS: RefCell<Vec<Rc<dyn Fn()>>> = const { RefCell::new(Vec::new()) };
	/// Where the next popup shows: a view and a rectangle in it.
	static ANCHOR: RefCell<Option<(Weak<NSView>, NSRect)>> = const { RefCell::new(None) };
}

/// Runs `f` on the state, made first when extensions can run; `None` when
/// they cannot.
fn with_state<R>(mtm: MainThreadMarker, f: impl FnOnce(&mut State) -> R) -> Option<R> {
	if STATE.with_borrow(Option::is_none) {
		if availability() != Availability::Ready {
			return None;
		}
		let state = start(mtm);
		STATE.with_borrow_mut(|s| *s = Some(state));
	}
	STATE.with_borrow_mut(|s| s.as_mut().map(f))
}

/// A persistent controller with its delegate and window.
fn start(mtm: MainThreadMarker) -> State {
	// SAFETY: the default persistent configuration, on the main thread.
	let configuration = unsafe { WKWebExtensionControllerConfiguration::defaultConfiguration(mtm) };
	// SAFETY: the controller's designated initializer with a configuration.
	let controller =
		unsafe { WKWebExtensionController::initWithConfiguration(mtm.alloc(), &configuration) };
	let delegate = Delegate::new(mtm);
	// SAFETY: the state keeps the delegate alive as long as the controller.
	unsafe { controller.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
	tracing::debug!("web extension controller started");
	State {
		controller,
		_delegate: delegate,
		window: ExtWindow::new(mtm),
		loaded: Vec::new(),
		tickets: 0,
	}
}

/// The controller, when it started.
fn controller() -> Option<Retained<WKWebExtensionController>> {
	STATE.with_borrow(|s| s.as_ref().map(|s| s.controller.clone()))
}

/// The one window, when the controller started.
fn window() -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
	STATE.with_borrow(|s| {
		s.as_ref()
			.map(|s| ProtocolObject::from_retained(s.window.clone()))
	})
}

/// The tab of web view `id`, when it is one.
fn tab(id: WebViewId) -> Option<Retained<ExtTab>> {
	TABS.with_borrow(|tabs| tabs.iter().find(|t| t.id == id).map(|t| t.tab.clone()))
}

/// The active tab, when there is one.
fn active_tab() -> Option<Retained<ExtTab>> {
	ACTIVE.get().and_then(tab)
}

/// Calls everything [`on_change`] registered.
fn notify() {
	let listeners = LISTENERS.with_borrow(Clone::clone);
	for listener in listeners {
		listener();
	}
}

/// Has `f` run (on the main thread) whenever what [`extensions`] answers
/// may have changed: an extension loaded or failed, the app named others,
/// an action updated.
pub fn on_change(f: impl Fn() + 'static) {
	LISTENERS.with_borrow_mut(|l| l.push(Rc::new(f)));
}

/// Has a page made with `configuration` join the extensions, unless its
/// data is kept in `store` [`AGENT_STORE`] or extensions cannot run.
pub(super) fn configure(configuration: &WKWebViewConfiguration, store: WebStore<'_>) {
	if store == WebStore::Named(AGENT_STORE) {
		return;
	}
	let Some(controller) = with_state(configuration.mtm(), |s| s.controller.clone()) else {
		return;
	};
	// SAFETY: setting the controller of a configuration no view uses yet.
	unsafe { configuration.setWebExtensionController(Some(&controller)) };
}

/// Web view `id` (`web`, in the app's view `view`) opened: a tab, when its
/// page joined the extensions ([`configure`]).
pub(super) fn opened(id: WebViewId, web: &WKWebView, view: &NSView) {
	// A controller exists only on macOS 15.4+ ([`availability`]); before
	// that `webExtensionController` is an unrecognized selector and aborts.
	let Some(controller) = controller() else {
		return;
	};
	// SAFETY: plain property reads on the main thread, on macOS 15.4+.
	if unsafe { web.configuration().webExtensionController() }.is_none() {
		return;
	}
	let tab = ExtTab::new(web.mtm(), id, web);
	TABS.with_borrow_mut(|tabs| tabs.push(Tab { id, tab: tab.clone(), view: Weak::from(view) }));
	// SAFETY: a tab object the tab list keeps alive until it closes.
	unsafe { controller.didOpenTab(ProtocolObject::from_ref(&*tab)) };
}

/// Web view `id` closed.
pub(super) fn closed(id: WebViewId) {
	let Some(gone) = TABS.with_borrow_mut(|tabs| {
		let at = tabs.iter().position(|t| t.id == id)?;
		Some(tabs.remove(at))
	}) else {
		return;
	};
	if ACTIVE.get() == Some(id) {
		ACTIVE.set(None);
	}
	if let Some(controller) = controller() {
		// SAFETY: the closed tab, alive until this returns.
		unsafe {
			controller.didCloseTab_windowIsClosing(ProtocolObject::from_ref(&*gone.tab), false);
		};
	}
}

/// Web view `id` took the keyboard or had an action performed in it: the
/// active tab.
pub(super) fn activated(id: WebViewId) {
	let was = ACTIVE.get();
	if was == Some(id) {
		return;
	}
	let Some(now) = tab(id) else {
		return;
	};
	let before = was.and_then(tab);
	ACTIVE.set(Some(id));
	if let Some(controller) = controller() {
		// SAFETY: two live tab objects.
		unsafe {
			controller.didActivateTab_previousActiveTab(
				ProtocolObject::from_ref(&*now),
				before.as_deref().map(ProtocolObject::from_ref),
			);
		};
	}
	notify();
}

/// When `dir`'s `manifest.json` last changed.
fn stamp(dir: &Path) -> Option<SystemTime> {
	std::fs::metadata(dir.join("manifest.json"))
		.and_then(|m| m.modified())
		.ok()
}

/// Runs the unpacked extensions in `extensions` (an id and a folder each,
/// in the order they show): loads the ones not running (or whose
/// `manifest.json` changed) and unloads the ones not named. Nothing where
/// extensions cannot run ([`availability`]).
pub fn set(extensions: &[(String, PathBuf)]) {
	let Some(mtm) = MainThreadMarker::new() else {
		return;
	};
	let mut gone = Vec::new();
	let mut load = Vec::new();
	let Some((controller, changed)) = with_state(mtm, |state| {
		let named: Vec<_> = extensions
			.iter()
			.map(|(id, dir)| (id, dir, stamp(dir)))
			.collect();
		let before = state.loaded.len();
		state.loaded.retain(|l| {
			let keep = named
				.iter()
				.any(|(id, dir, stamp)| **id == l.id && **dir == l.dir && *stamp == l.stamp);
			if !keep && let Phase::Ready(context) = &l.phase {
				gone.push(context.clone());
			}
			keep
		});
		let mut changed = state.loaded.len() != before;
		for (id, dir, stamp) in named {
			if state.loaded.iter().any(|l| l.id == *id) {
				continue;
			}
			state.tickets += 1;
			let ticket = state.tickets;
			state.loaded.push(Loaded {
				id: id.clone(),
				dir: dir.clone(),
				stamp,
				ticket,
				has_action: false,
				phase: Phase::Loading,
			});
			load.push((id.clone(), dir.clone(), ticket));
			changed = true;
		}
		let order = |l: &Loaded| extensions.iter().position(|(id, _)| *id == l.id);
		state.loaded.sort_by_key(order);
		(state.controller.clone(), changed)
	}) else {
		return;
	};
	for context in gone {
		// SAFETY: a context this controller loaded.
		if let Err(error) = unsafe { controller.unloadExtensionContext_error(&context) } {
			tracing::warn!(error = %error.localizedDescription(), "cannot unload a web extension");
		}
	}
	for (id, dir, ticket) in load {
		read(mtm, id, &dir, ticket);
	}
	if changed {
		notify();
	}
}

/// Reads the extension in `dir`, then loads it as `id` ([`finish`]).
fn read(mtm: MainThreadMarker, id: String, dir: &Path, ticket: u64) {
	let Some(url) = NSURL::from_directory_path(dir) else {
		finish(ticket, &id, Err(aiden_i18n::tr!("webext.not_a_folder").into_owned()));
		return;
	};
	tracing::debug!(id, dir = %dir.display(), "loading a web extension");
	let done = RcBlock::new(move |extension: *mut WKWebExtension, error: *mut NSError| {
		// SAFETY: WebKit hands an extension or null, and an error or null.
		let outcome = match unsafe { (extension.as_ref(), error.as_ref()) } {
			(Some(extension), _) => Ok(extension),
			(None, Some(error)) => Err(error.localizedDescription().to_string()),
			(None, None) => Err(aiden_i18n::tr!("webext.unreadable").into_owned()),
		};
		finish(ticket, &id, outcome);
	});
	// SAFETY: a directory URL and a completion block WebKit copies.
	unsafe { WKWebExtension::extensionWithResourceBaseURL_completionHandler(&url, &done, mtm) };
}

/// Loads `extension` as `id` (load `ticket`) into the controller, unless
/// the app named others since.
fn finish(ticket: u64, id: &str, extension: Result<&WKWebExtension, String>) {
	let wanted = STATE.with_borrow(|s| {
		s.as_ref()
			.filter(|s| s.loaded.iter().any(|l| l.ticket == ticket))
			.map(|s| s.controller.clone())
	});
	let Some(controller) = wanted else {
		return;
	};
	let has_action = extension.as_ref().is_ok_and(|e| declares_action(e));
	let phase = match extension.and_then(|e| run(&controller, e, id)) {
		Ok(context) => {
			tracing::info!(id, "web extension loaded");
			Phase::Ready(context)
		},
		Err(error) => {
			tracing::warn!(id, %error, "web extension failed to load");
			Phase::Failed(error)
		},
	};
	STATE.with_borrow_mut(|s| {
		if let Some(loaded) = s
			.as_mut()
			.and_then(|s| s.loaded.iter_mut().find(|l| l.ticket == ticket))
		{
			loaded.phase = phase;
			loaded.has_action = has_action;
		}
	});
	notify();
}

/// Whether `extension`'s manifest declares a toolbar action.
fn declares_action(extension: &WKWebExtension) -> bool {
	// SAFETY: a plain property read on the main thread.
	let manifest = unsafe { extension.manifest() };
	[ns_string!("action"), ns_string!("browser_action"), ns_string!("page_action")]
		.into_iter()
		.any(|key| manifest.objectForKey(key).is_some())
}

/// A context for `extension` under unique identifier `id`, granted what it
/// asks for, loaded into `controller`.
fn run(
	controller: &WKWebExtensionController,
	extension: &WKWebExtension,
	id: &str,
) -> Result<Retained<WKWebExtensionContext>, String> {
	// SAFETY: a context for a loaded extension, configured before it loads,
	// on the main thread.
	unsafe {
		let context = WKWebExtensionContext::contextForExtension(extension);
		context.setUniqueIdentifier(&NSString::from_str(id));
		context.setInspectable(crate::webview_policy().inspectable);
		let granted = WKWebExtensionContextPermissionStatus::GrantedExplicitly;
		for permission in extension.requestedPermissions().to_vec() {
			context.setPermissionStatus_forPermission(granted, &permission);
		}
		for pattern in extension.allRequestedMatchPatterns().to_vec() {
			context.setPermissionStatus_forMatchPattern(granted, &pattern);
		}
		controller
			.loadExtensionContext_error(&context)
			.map_err(|error| error.localizedDescription().to_string())?;
		Ok(context)
	}
}

/// The extensions the app named ([`set`]), in its order, as they show for
/// the active tab now.
pub fn extensions() -> Vec<WebExtension> {
	let named: Vec<(String, Phase, bool)> = STATE.with_borrow(|s| {
		s.as_ref().map_or_else(Vec::new, |s| {
			s.loaded
				.iter()
				.map(|l| (l.id.clone(), l.phase.clone(), l.has_action))
				.collect()
		})
	});
	let active = active_tab();
	named
		.into_iter()
		.map(|(id, phase, has_action)| describe(id, &phase, has_action, active.as_deref()))
		.collect()
}

/// Extension `id` in `phase` as it shows in tab `active`.
fn describe(id: String, phase: &Phase, has_action: bool, active: Option<&ExtTab>) -> WebExtension {
	let context = match phase {
		Phase::Loading => {
			return WebExtension {
				name: id.clone(),
				id,
				version: String::new(),
				description: String::new(),
				permissions: Vec::new(),
				phase: WebExtensionPhase::Loading,
			};
		},
		Phase::Failed(error) => {
			return WebExtension {
				name: id.clone(),
				id,
				version: String::new(),
				description: String::new(),
				permissions: Vec::new(),
				phase: WebExtensionPhase::Failed(error.clone()),
			};
		},
		Phase::Ready(context) => context,
	};
	let text = |s: Option<Retained<NSString>>| s.map_or_default(|s| s.to_string());
	// SAFETY: plain reads of a loaded context and its extension, on the main
	// thread.
	unsafe {
		let extension = context.webExtension();
		let mut permissions: Vec<String> = extension
			.requestedPermissions()
			.to_vec()
			.iter()
			.map(ToString::to_string)
			.chain(
				extension
					.allRequestedMatchPatterns()
					.to_vec()
					.iter()
					.map(|p| p.string().to_string()),
			)
			.collect();
		permissions.sort();
		permissions.dedup();
		let name = Some(text(extension.displayName())).filter(|n| !n.is_empty());
		let action = has_action
			.then(|| context.actionForTab(active.map(ProtocolObject::from_ref)))
			.flatten()
			.map(|action| WebExtensionAction {
				label:   action.label().to_string(),
				badge:   action.badgeText().to_string(),
				enabled: action.isEnabled(),
				icon:    action
					.iconForSize(CGSize::new(ICON_PX / 2.0, ICON_PX / 2.0))
					.and_then(|image| png(&image)),
			});
		WebExtension {
			name: name.unwrap_or_else(|| id.clone()),
			id,
			version: text(extension.displayVersion()),
			description: text(extension.displayDescription()),
			permissions,
			phase: WebExtensionPhase::Ready(action),
		}
	}
}

/// `image` drawn [`ICON_PX`] square, as a PNG.
fn png(image: &NSImage) -> Option<Vec<u8>> {
	let mut rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(ICON_PX, ICON_PX));
	// SAFETY: a rectangle on the stack; no context or hints.
	let cg = unsafe { image.CGImageForProposedRect_context_hints(&mut rect, None, None) }?;
	let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
	// SAFETY: a valid file type and an empty property dictionary.
	let data = unsafe {
		rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
	}?;
	Some(data.to_vec())
}

/// Performs extension `id`'s action for the web view under `anchor` (the
/// button's rectangle in the app's view, view points: viewport CSS px), its
/// popup showing under `anchor`, from the main queue once the app's
/// callback returned. Nothing when it is not running.
pub fn perform(id: &str, anchor: Rect) {
	let id = id.to_owned();
	DispatchQueue::main().post(move || act(&id, anchor));
}

/// [`perform`]'s work.
fn act(id: &str, anchor: Rect) {
	let anchor = anchor.as_drect();
	let context = STATE.with_borrow(|s| {
		s.as_ref()?.loaded.iter().find_map(|l| match &l.phase {
			Phase::Ready(context) if l.id == id => Some(context.clone()),
			_ => None,
		})
	});
	let Some(context) = context else {
		return;
	};
	let rect = NSRect::new(
		NSPoint::new(anchor.x, anchor.y),
		NSSize::new(anchor.w.max(1.0), anchor.h.max(1.0)),
	);
	let under = tab_under(rect);
	let anchor = under.as_ref().map(|(_, view)| (Weak::from(&**view), rect));
	ANCHOR.with_borrow_mut(|a| *a = anchor);
	let chosen = under.and_then(|(id, _)| id).and_then(|id| {
		activated(id);
		tab(id)
	});
	// SAFETY: a loaded context and a live tab (or none: the default action).
	unsafe { context.performActionForTab(chosen.as_deref().map(ProtocolObject::from_ref)) };
}

/// The shown tab in the key window right under `rect` (the toolbar button
/// over it) and the app's view holding both; else that view with no tab.
fn tab_under(rect: NSRect) -> Option<(Option<WebViewId>, Retained<NSView>)> {
	let mid = rect.origin.x + rect.size.width / 2.0;
	let bottom = rect.origin.y + rect.size.height;
	TABS.with_borrow(|tabs| {
		let mut best: Option<(f64, WebViewId, Retained<NSView>)> = None;
		let mut host = None;
		for t in tabs {
			let Some(view) = t.view.load() else {
				continue;
			};
			if !view.window().is_some_and(|w| w.isKeyWindow()) {
				continue;
			}
			host.get_or_insert_with(|| view.clone());
			let Some(web) = t.tab.ivars().web.load() else {
				continue;
			};
			if web.isHiddenOrHasHiddenAncestor() {
				continue;
			}
			let frame = web.convertRect_toView(web.bounds(), Some(&*view));
			let gap = frame.origin.y - bottom;
			let across = frame.origin.x <= mid && mid <= frame.origin.x + frame.size.width;
			if across && gap >= -1.0 && best.as_ref().is_none_or(|(g, ..)| gap < *g) {
				best = Some((gap, t.id, view));
			}
		}
		match best {
			Some((_, id, view)) => Some((Some(id), view)),
			None => host.map(|view| (None, view)),
		}
	})
}

/// Shows `action`'s popup under the button [`perform`] pressed, then tells
/// WebKit through `done`.
fn present(action: &WKWebExtensionAction, done: &DynBlock<dyn Fn(*mut NSError)>) {
	let anchor = ANCHOR.with_borrow(|a| {
		a.as_ref()
			.and_then(|(view, rect)| Some((view.load()?, *rect)))
	});
	// SAFETY: a plain property read on the main thread.
	let popover = unsafe { action.popupPopover() };
	if let (Some(popover), Some((view, rect))) = (popover, anchor) {
		// The app's view is flipped: the maximum-y edge is the bottom one.
		popover.showRelativeToRect_ofView_preferredEdge(rect, &view, NSRectEdge::MaxY);
		done.call((std::ptr::null_mut(),));
	} else {
		let error = NSError::new(0, ns_string!("AidenWebExtensions"));
		done.call((Retained::as_ptr(&error).cast_mut(),));
	}
}

/// Instance variables of [`ExtTab`].
struct TabIvars {
	/// The web view's id.
	id:  WebViewId,
	/// The web view.
	web: Weak<WKWebView>,
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `ExtTab` does not implement `Drop`.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	#[ivars = TabIvars]
	struct ExtTab;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for ExtTab {}

	// SAFETY: the method signatures match `WKWebExtensionTab`.
	unsafe impl WKWebExtensionTab for ExtTab {
		#[unsafe(method_id(windowForWebExtensionContext:))]
		fn window_for(
			&self,
			_context: &WKWebExtensionContext,
		) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
			window()
		}

		#[unsafe(method(indexInWindowForWebExtensionContext:))]
		fn index_for(&self, _context: &WKWebExtensionContext) -> NSUInteger {
			let id = self.ivars().id;
			TABS.with_borrow(|tabs| tabs.iter().position(|t| t.id == id).unwrap_or(0))
		}

		#[unsafe(method_id(webViewForWebExtensionContext:))]
		fn web_view_for(&self, _context: &WKWebExtensionContext) -> Option<Retained<WKWebView>> {
			self.ivars().web.load()
		}

		#[unsafe(method(isSelectedForWebExtensionContext:))]
		fn is_selected_for(&self, _context: &WKWebExtensionContext) -> bool {
			ACTIVE.get() == Some(self.ivars().id)
		}
	}
);

impl ExtTab {
	/// The tab of web view `id`, `web`.
	fn new(mtm: MainThreadMarker, id: WebViewId, web: &WKWebView) -> Retained<Self> {
		let this = mtm
			.alloc::<Self>()
			.set_ivars(TabIvars { id, web: Weak::from(web) });
		// SAFETY: NSObject's designated initializer.
		unsafe { msg_send![super(this), init] }
	}
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `ExtWindow` does not implement `Drop`.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	struct ExtWindow;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for ExtWindow {}

	// SAFETY: the method signatures match `WKWebExtensionWindow`.
	unsafe impl WKWebExtensionWindow for ExtWindow {
		#[unsafe(method_id(tabsForWebExtensionContext:))]
		fn tabs_for(
			&self,
			_context: &WKWebExtensionContext,
		) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionTab>>> {
			let tabs: Vec<Retained<ProtocolObject<dyn WKWebExtensionTab>>> =
				TABS.with_borrow(|tabs| {
					tabs
						.iter()
						.map(|t| ProtocolObject::from_retained(t.tab.clone()))
						.collect()
				});
			NSArray::from_retained_slice(&tabs)
		}

		#[unsafe(method_id(activeTabForWebExtensionContext:))]
		fn active_tab_for(
			&self,
			_context: &WKWebExtensionContext,
		) -> Option<Retained<ProtocolObject<dyn WKWebExtensionTab>>> {
			active_tab().map(ProtocolObject::from_retained)
		}
	}
);

impl ExtWindow {
	/// The window.
	fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = mtm.alloc::<Self>().set_ivars(());
		// SAFETY: NSObject's designated initializer.
		unsafe { msg_send![super(this), init] }
	}
}

define_class!(
	// SAFETY:
	// - NSObject has no subclassing requirements.
	// - `Delegate` does not implement `Drop`.
	#[unsafe(super(NSObject))]
	#[thread_kind = MainThreadOnly]
	struct Delegate;

	// SAFETY: `NSObjectProtocol` has no safety requirements.
	unsafe impl NSObjectProtocol for Delegate {}

	// SAFETY: the method signatures match `WKWebExtensionControllerDelegate`.
	unsafe impl WKWebExtensionControllerDelegate for Delegate {
		#[unsafe(method_id(webExtensionController:openWindowsForExtensionContext:))]
		fn open_windows(
			&self,
			_controller: &WKWebExtensionController,
			_context: &WKWebExtensionContext,
		) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionWindow>>> {
			window().map_or_else(NSArray::new, |w| NSArray::from_retained_slice(&[w]))
		}

		#[unsafe(method_id(webExtensionController:focusedWindowForExtensionContext:))]
		fn focused_window(
			&self,
			_controller: &WKWebExtensionController,
			_context: &WKWebExtensionContext,
		) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
			window()
		}

		#[unsafe(method(webExtensionController:didUpdateAction:forExtensionContext:))]
		fn did_update_action(
			&self,
			_controller: &WKWebExtensionController,
			_action: &WKWebExtensionAction,
			_context: &WKWebExtensionContext,
		) {
			notify();
		}

		#[unsafe(method(webExtensionController:presentPopupForAction:forExtensionContext:completionHandler:))]
		fn present_popup(
			&self,
			_controller: &WKWebExtensionController,
			action: &WKWebExtensionAction,
			_context: &WKWebExtensionContext,
			done: &DynBlock<dyn Fn(*mut NSError)>,
		) {
			present(action, done);
		}
	}
);

impl Delegate {
	/// The delegate.
	fn new(mtm: MainThreadMarker) -> Retained<Self> {
		let this = mtm.alloc::<Self>().set_ivars(());
		// SAFETY: NSObject's designated initializer.
		unsafe { msg_send![super(this), init] }
	}
}
