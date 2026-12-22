//! Application: the agent side.
//!
//! Publishes what the app reports about itself
//! beyond the DOM: its state (`App::state`, the `state` control command),
//! its native menus, its system integration (notifications, dialogs,
//! badge, global shortcuts, secret account names) and the document's web
//! views (with the `webview` feature). Refreshes about once a second while
//! the panel shows (unless auto refresh is off) and on request.

pub mod view;

use serde_json::Value as Json;
use aiden_math::Rect;
use aiden_ui::{Document, NodeId};
#[cfg(feature = "webview")]
use aiden_webview::WebDocument as _;

use crate::{agent::Cx, link::Tab};

/// Auto refresh interval in ms.
const EVERY: f64 = 1000.0;

/// One element's web view.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WebView {
	/// The element whose box the page fills.
	pub node:    NodeId,
	/// The element as the devtools name it (`div#preview.web`).
	pub label:   String,
	/// The address the page shows or loads.
	pub url:     String,
	/// The title the page reported last.
	pub title:   String,
	/// The element's border box in viewport CSS px.
	pub rect:    Rect,
	/// The app hides the page.
	pub hidden:  bool,
	/// The page has keyboard focus.
	pub focused: bool,
}

/// What the Application panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:  u64,
	/// The app's state (`null` when it reports none).
	pub state:    Json,
	/// The document's native menus (`null` without any).
	pub menus:    Json,
	/// The document's system integration (`null` without any).
	pub system:   Json,
	/// The document's web views (none without the `webview` feature).
	pub webviews: Vec<WebView>,
	/// Auto refresh is on.
	pub auto:     bool,
	/// Ms since the inspector opened at the last refresh.
	pub at:       f64,
}

/// What the Application panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Refreshes now.
	Refresh,
	/// Turns auto refresh on or off.
	Auto(bool),
}

/// The agent's Application state for one inspected document.
#[derive(Debug)]
pub struct State {
	/// Refresh at the next publish.
	force:  bool,
	/// Auto refresh is on.
	auto:   bool,
	/// When it last refreshed (ms).
	last:   f64,
	/// The panel showed at the last publish.
	showed: bool,
}

impl Default for State {
	fn default() -> Self {
		Self { force: true, auto: true, last: f64::NEG_INFINITY, showed: false }
	}
}

/// Applies `request`.
pub(crate) const fn serve(
	state: &mut State,
	_cx: &mut Cx<'_>,
	_model: &mut Model,
	request: Request,
) {
	match request {
		Request::Refresh => state.force = true,
		Request::Auto(on) => {
			state.auto = on;
			state.force = true;
		},
	}
}

/// Brings `model` up to date while the panel shows.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let shows = cx.view.tab == Tab::Application;
	let opened = shows && !state.showed;
	state.showed = shows;
	if !shows {
		return;
	}
	let due = state.force || opened || (state.auto && cx.due(&mut state.last, EVERY));
	if !due {
		return;
	}
	state.force = false;
	state.last = cx.now;
	if state.auto {
		cx.again(EVERY);
	}
	let app = cx.target.state();
	let menus = cx.target.menus();
	let system = cx.target.run("system").unwrap_or(Json::Null);
	let webviews = web_views(cx.doc());
	let changed = model.state != app
		|| model.menus != menus
		|| model.system != system
		|| model.webviews != webviews
		|| model.auto != state.auto;
	model.at = cx.now;
	if changed {
		model.state = app;
		model.menus = menus;
		model.system = system;
		model.webviews = webviews;
		model.auto = state.auto;
		cx.bump(&mut model.version);
	}
}

/// The web views of `doc`'s elements.
#[cfg(feature = "webview")]
fn web_views(doc: &Document) -> Vec<WebView> {
	doc.web_slots()
		.filter(|s| doc.contains(s.node))
		.map(|s| {
			let r = doc.rect_now(s.node).raw();
			WebView {
				node:    s.node,
				label:   crate::node::describe(doc, s.node),
				url:     s.url.clone(),
				title:   s.title.clone(),
				rect:    r,
				hidden:  s.hidden,
				focused: s.focused,
			}
		})
		.collect()
}

/// No web views: the devtools were built without the `webview` feature.
#[cfg(not(feature = "webview"))]
const fn web_views(_doc: &Document) -> Vec<WebView> {
	Vec::new()
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::Request;
	use crate::{Request as Top, Tab, testing::Pair};

	#[test]
	fn state_publishes_while_shown_and_follows_the_app() {
		let mut p = Pair::default();
		p.settle();
		assert_eq!(p.front.model().application.state, json!(null), "hidden: nothing read");
		p.front.show(Tab::Application);
		p.settle();
		assert_eq!(p.front.model().application.state, json!({ "open": true }));
		let rows = p.front.ui.query_all(".dt-app .dt-json-row").unwrap().len();
		assert!(rows >= 2, "the state shows as a tree");
		p.target.state = json!({ "open": false });
		p.send(Top::Application(Request::Refresh));
		p.settle();
		assert_eq!(p.front.model().application.state, json!({ "open": false }));
	}
}
