//! IRC messages between agents: omp's incoming cards (`omp.irc.*`) and the
//! agent's own IRC sends (a `write` tool titled "IRC", or `omp.tool.irc`).
//!
//! Both draw the same DOM so one sheet styles them alike: `.sf-irc` with
//! `data-irc="in"|"out"` on the card or tool, the message's first line in
//! `span.sf-irc-preview` on the head, and a card's age row (`<row><elapsed/>
//! ago</row>`) in `span.sf-irc-age` beside it. Open, a message reads unboxed
//! under its quote bar; collapsed, its body hides and the head is the one
//! line.
//!
//! A message that lands live opens and folds by itself [`FOLD_MS`] later
//! ([`schedule_fold`]), unless the user already opened or folded it; one
//! already old as it is first drawn ([`is_historical`]: a resumed session)
//! starts folded.

use std::rc::Rc;

use aiden_term::{Document, Kind, Node};
use aiden_ui::{Document as UiDocument, NodeId};

use crate::{
	kinds,
	props::Props,
	text,
	view::{Cx, LocalKey, State},
};

/// How long a live message stays open before it folds (ms).
pub const FOLD_MS: f64 = 4000.0;

/// How long a fold waits again while the pointer rests on the message (ms).
pub const RETRY_HOVER_MS: f64 = 2000.0;

/// A message older than this (ms) as it is first drawn starts folded.
pub const HISTORICAL_AGE_MS: f64 = 10_000.0;

/// Longest preview line kept (chars); the sheet ellipsizes it long before.
const PREVIEW_CHARS: usize = 240;

/// Blocks after a message in `main` past which it is history, not news.
const HISTORICAL_BLOCKS: usize = 2;

/// Whether `node` is an IRC card (`card` with an `omp.irc.*` role).
pub fn is_card(node: &Node) -> bool {
	node.kind() == Kind::Card
		&& Props(node.props())
			.str("role")
			.is_some_and(|r| r.starts_with("omp.irc."))
}

/// Whether `node` is an IRC send: a tool with role `omp.tool.irc`, or a
/// `write` whose title starts with "IRC".
pub fn is_tool(node: &Node) -> bool {
	if node.kind() != Kind::Tool {
		return false;
	}
	let p = Props(node.props());
	p.str("role") == Some("omp.tool.irc")
		|| (p.str("name") == Some("write")
			&& p.text("title").first().is_some_and(|s| s.t.trim() == "IRC"))
}

/// Which way IRC card `node`'s message went: `in` from another agent (and
/// relayed), `out` for the agent's own (auto-replies, work pool).
pub fn card_direction(node: &Node) -> &'static str {
	match Props(node.props()).str("role") {
		Some("omp.irc.incoming" | "omp.irc.relay") => "in",
		_ => "out",
	}
}

/// The first non-empty line of `node`'s body text (its `md` and `text`
/// children, depth first, past an age row), on one line: whitespace runs as
/// one space, at most [`PREVIEW_CHARS`]. Empty when it has none.
pub fn preview_line(doc: &Document, node: &Node) -> String {
	let p = Props(node.props());
	let skip = [p.str("head"), p.str("end")];
	let mut stack: Vec<&Node> = doc
		.children(node)
		.filter(|k| !skip.contains(&Some(k.id())))
		.collect();
	stack.reverse();
	while let Some(n) = stack.pop() {
		let np = Props(n.props());
		if np.flag("hidden") {
			continue;
		}
		let found = match n.kind() {
			Kind::Md => first_line(np.str("text").unwrap_or_default()),
			Kind::Text => first_line(&text::plain(&np.spans_or_text())),
			Kind::Row if is_age_row(doc, n) => None,
			_ => {
				let at = stack.len();
				stack.extend(doc.children(n));
				stack[at..].reverse();
				None
			},
		};
		if let Some(line) = found {
			return line;
		}
	}
	String::new()
}

/// `s`'s first non-blank line on one line, capped; `None` when all blank.
fn first_line(s: &str) -> Option<String> {
	let line = s.lines().find(|l| !l.trim().is_empty())?;
	let mut out = String::with_capacity(line.len().min(PREVIEW_CHARS));
	for (n, word) in line.split_whitespace().enumerate() {
		if n > 0 {
			out.push(' ');
		}
		out.push_str(word);
		if out.len() >= PREVIEW_CHARS {
			break;
		}
	}
	if let Some((cut, _)) = out.char_indices().nth(PREVIEW_CHARS) {
		out.truncate(cut);
	}
	Some(out)
}

/// Whether `node` is a `row` holding an `elapsed` (omp's "3m ago").
fn is_age_row(doc: &Document, node: &Node) -> bool {
	node.kind() == Kind::Row && doc.children(node).any(|k| k.kind() == Kind::Elapsed)
}

/// The id of `node`'s age row: its first child when that is a `row`
/// holding an `elapsed` (`<row gap="xs"><elapsed/> ago</row>`).
pub fn age_row<'a>(doc: &'a Document, node: &'a Node) -> Option<&'a str> {
	let first = node.children().first()?;
	doc.get(first)
		.filter(|k| is_age_row(doc, k))
		.map(|_| &**first)
}

/// Whether message `node` is already old as it is first drawn.
///
/// Old: its age row says more than [`HISTORICAL_AGE_MS`], or more than
/// [`HISTORICAL_BLOCKS`] shown blocks follow its block in `main` (a resumed
/// session's history).
pub fn is_historical(doc: &Document, node: &Node) -> bool {
	let aged = age_row(doc, node)
		.and_then(|id| doc.get(id))
		.is_some_and(|row| {
			doc.children(row).any(|k| {
				k.kind() == Kind::Elapsed
					&& Props(k.props())
						.num("age")
						.is_some_and(|a| a > HISTORICAL_AGE_MS)
			})
		});
	aged || blocks_after(doc, node) > HISTORICAL_BLOCKS
}

/// Shown blocks after `node`'s block in `main`; 0 outside `main`.
fn blocks_after(doc: &Document, node: &Node) -> usize {
	let mut block = node;
	while block.parent() != Some("main") {
		match block.parent().and_then(|p| doc.get(p)) {
			Some(parent) => block = parent,
			None => return 0,
		}
	}
	let Some(main) = doc.get("main") else {
		return 0;
	};
	doc.children(main)
		.skip_while(|k| k.id() != block.id())
		.skip(1)
		.filter(|k| !Props(k.props()).flag("hidden"))
		.count()
}

/// Folds message `id` (element `el`, local identity `key`) [`FOLD_MS`]
/// from now.
///
/// Not once the user opened or folded it; while the pointer rests on it,
/// [`RETRY_HOVER_MS`] later again. A local fold: the program hears no
/// `toggle`.
pub fn schedule_fold(cx: &mut Cx<'_>, id: &str, key: LocalKey<'static>, el: NodeId) {
	arm(cx.ui, Rc::clone(cx.rc), FOLD_MS, id.to_owned(), key, el);
}

/// Runs [`fold`] `ms` from now.
fn arm(
	ui: &mut UiDocument,
	rc: Rc<std::cell::RefCell<State>>,
	ms: f64,
	id: String,
	key: LocalKey<'static>,
	el: NodeId,
) {
	ui.after_for(el, ms, move |ui| {
		// The pointer resting on this message, not anywhere else in the
		// document (another pane's chat).
		if ui.contains(el) && ui.hovered_within(el).is_some() {
			arm(ui, rc, RETRY_HOVER_MS, id, key, el);
			return;
		}
		if let Ok(mut st) = rc.try_borrow_mut() {
			fold(&mut st, ui, &id, key, el);
		}
	});
}

/// Folds message `id` when it is still drawn as `el`, open, and neither the
/// user nor the program decided its state since it landed.
fn fold(st: &mut State, ui: &mut UiDocument, id: &str, key: LocalKey<'static>, el: NodeId) {
	if st.local.collapsed.get(&key).is_some() || !ui.contains(el) {
		return;
	}
	let Some(m) = st.nodes.get_mut(id).filter(|m| m.el == el) else {
		return;
	};
	let flipped = match m.kind {
		Kind::Tool if kinds::tool::foldable(m) => kinds::tool::toggle(ui, m),
		Kind::Card if kinds::layout::foldable(m) => kinds::layout::toggle(ui, m),
		_ => None,
	};
	if flipped.is_none() {
		return;
	}
	let kids = m.kids.clone();
	st.local.collapsed.insert(key, true);
	st.refit_below(&kids);
	st.refit.push(id.to_owned());
	st.dirty = true;
}
