//! Native Luau kit behavior across updates, input, and component removal.

#![cfg(native)]

use serde_json::{Value as Json, json};
use aiden_ui::{Document, InputEvent, Key, Modifiers, NodeId, Pointer, PointerButton};
use aiden_extensions::replica::{
	Instance, Popup, Script, Tree, UiEvent, UiOp,
	layer::{Anchoring, Layering},
	slider::SliderSpec,
};

fn inserts(ops: &[UiOp]) -> Vec<(&str, &str, Option<&str>)> {
	ops.iter()
		.filter_map(|op| match op {
			UiOp::Insert(k, p, b) => Some((k.as_str(), p.as_str(), b.as_deref())),
			_ => None,
		})
		.collect()
}

fn removals(ops: &[UiOp]) -> Vec<&str> {
	ops.iter()
		.filter_map(|op| match op {
			UiOp::Remove(k) => Some(k.as_str()),
			_ => None,
		})
		.collect()
}

/// Lanes of keyed cards: each card is keyed in the root scope, so it keeps
/// its identity whichever lane holds it.
const LANES: &str = r#"
	local kit = aiden.kit
	local v = kit.view()
	local function render(ui, d)
		v.render(ui, "", nil, function(root)
			for _, lane in d.lanes do
				local l = kit.el(root, lane.id, "section", { class = "lane" })
				for _, card in lane.cards do
					kit.place(root, card, l, "input", {
						value = card,
						on = { input = function(u, ev) u.send("card", "typed", ev.value) end },
					})
				end
			end
		end)
	end
	return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
"#;

fn lanes(lanes: &[(&str, &[&str])]) -> Json {
	json!({ "lanes": lanes.iter().map(|(id, cards)| json!({ "id": id, "cards": cards })).collect::<Vec<_>>() })
}

#[test]
fn tier_b_tabs_keep_moved_controls_and_retire_removed_controls() {
	let script = Script::new(
		r#"
		local v = aiden.kit.view()
		local function render(ui,data)
			v.render(ui, "", nil, function(root)
				aiden.kit.tabs(root, "tabs", { ["aria-label"] = "Pages" }, data.tabs, data.active)
			end)
		end
		return { mount=render, update=render }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	let data = json!({"active":"c","tabs":[{"id":"a","label":"A"},{"id":"b","label":"B"},{"id":"c","label":"C"}]});
	tree
		.patch(&mut doc, &script.model(true, &data).unwrap())
		.unwrap();
	let (a, b, c) =
		(tree.node("tabs/a").unwrap(), tree.node("tabs/b").unwrap(), tree.node("tabs/c").unwrap());
	let data = json!({"active":"a","tabs":[{"id":"c","label":"C"},{"id":"a","label":"Renamed"}]});
	tree
		.patch(&mut doc, &script.model(false, &data).unwrap())
		.unwrap();
	assert_eq!(doc.children(tree.node("tabs").unwrap()), &[c, a]);
	assert!(!doc.contains(b));
	assert_eq!(doc.text_content(a), "Renamed");
}

#[test]
fn keyed_view_moves_a_node_between_parents_keeping_it_and_its_draft() {
	let script = Script::new(LANES).unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	tree
		.patch(
			&mut doc,
			&script
				.model(true, &lanes(&[("todo", &["x", "y"][..]), ("done", &[][..])]))
				.unwrap(),
		)
		.unwrap();
	let (x, y) = (tree.node("x").unwrap(), tree.node("y").unwrap());

	let ops = script
		.model(false, &lanes(&[("todo", &["y"][..]), ("done", &["x"][..])]))
		.unwrap();
	assert_eq!(inserts(&ops), [("x", "done", None)], "one insert moves the card");
	assert!(
		!ops
			.iter()
			.any(|op| matches!(op, UiOp::El(..) | UiOp::Field(..) | UiOp::Remove(..))),
		"a move neither recreates nor resets the field: {ops:?}"
	);
	tree.patch(&mut doc, &ops).unwrap();
	assert_eq!(tree.node("x"), Some(x));
	assert_eq!(doc.parent(x), tree.node("done"));

	// The old lane goes; the card it still held moves out first and lives.
	let ops = script
		.model(false, &lanes(&[("done", &["y", "x"][..])]))
		.unwrap();
	assert_eq!(removals(&ops), ["todo"], "one removal, at the lane");
	tree.patch(&mut doc, &ops).unwrap();
	assert_eq!(tree.node("y"), Some(y));
	assert_eq!(doc.children(tree.node("done").unwrap()), &[y, x]);
	assert!(tree.node("todo").is_none());
}

#[test]
fn keyed_view_reorders_with_the_fewest_moves_and_idles_when_unchanged() {
	let script = Script::new(LANES).unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	let first = lanes(&[("l", &["a", "b", "c", "d", "e"][..])]);
	tree
		.patch(&mut doc, &script.model(true, &first).unwrap())
		.unwrap();
	assert!(script.model(false, &first).unwrap().is_empty(), "an unchanged pass sends nothing");

	let ops = script
		.model(false, &lanes(&[("l", &["e", "a", "b", "c", "d"][..])]))
		.unwrap();
	assert_eq!(inserts(&ops), [("e", "l", Some("a"))], "the run already in order stays");
	tree.patch(&mut doc, &ops).unwrap();
	let ids: Vec<_> = ["e", "a", "b", "c", "d"]
		.iter()
		.map(|k| tree.node(k).unwrap())
		.collect();
	assert_eq!(doc.children(tree.node("l").unwrap()), ids.as_slice());
}

#[test]
fn keyed_view_rejects_a_duplicate_key_and_stays_faulted() {
	let script = Script::new(LANES).unwrap();
	let err = script
		.model(true, &lanes(&[("l", &["a", "a"][..])]))
		.unwrap_err();
	assert!(err.contains("duplicate UI key a"), "{err}");
	let err = script
		.model(false, &lanes(&[("l", &["a"][..])]))
		.unwrap_err();
	assert!(err.contains("faulted"), "no pass resumes over a half-applied one: {err}");
	// A key one lane uses as a lane and another as a card is a duplicate too.
	let script = Script::new(LANES).unwrap();
	assert!(
		script
			.model(true, &lanes(&[("l", &["l"][..])]))
			.unwrap_err()
			.contains("duplicate UI key l")
	);
}

#[test]
fn keyed_view_retires_handlers_with_their_nodes() {
	let script = Script::new(LANES).unwrap();
	script.model(true, &lanes(&[("l", &["a"][..])])).unwrap();
	script.event(&UiEvent::named("a", "input", "hi")).unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("card", "typed", "hi")]);
	script.model(false, &lanes(&[("l", &[][..])])).unwrap();
	script.event(&UiEvent::named("a", "input", "late")).unwrap();
	assert!(script.take_sent().is_empty(), "a removed node's handler is gone");
}

#[test]
fn keyed_view_never_echoes_typing_back_into_a_field() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.field(root, "f", { ["aria-label"] = "Name", value = d.value })
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let field = |ops: &[UiOp]| {
		ops.iter()
			.filter_map(|op| match op {
				UiOp::Field(k, v) if k == "f" => Some(v.clone()),
				_ => None,
			})
			.collect::<Vec<_>>()
	};
	assert_eq!(field(&script.model(true, &json!({"value": "a"})).unwrap()), ["a"]);
	// The user typed; the model catching up to it is an echo, not a write
	// that would move the caret or end a composition.
	script.event(&UiEvent::named("f", "input", "ab")).unwrap();
	assert!(field(&script.model(false, &json!({"value": "ab"})).unwrap()).is_empty());
	// The model setting something else (a restore) still lands.
	assert_eq!(field(&script.model(false, &json!({"value": "a"})).unwrap()), ["a"]);
}

#[test]
fn keyed_view_skips_a_memo_subtree_and_keeps_its_nodes() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local drawn = 0
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.provide(root, "label", d.label)
				local box = kit.el(root, "box", "section", nil)
				if not kit.memo(box, d.rev) then
					drawn += 1
					for i = 1, 3 do
						kit.el(box, i, "span", { text = kit.use(box, "label") .. i })
					end
				end
				kit.el(root, "drawn", "span", { text = tostring(drawn) })
			end)
		end
		return { mount = render, update = render }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	tree
		.patch(
			&mut doc,
			&script
				.model(true, &json!({"rev": 1, "label": "a"}))
				.unwrap(),
		)
		.unwrap();
	let ops = script
		.model(false, &json!({"rev": 1, "label": "b"}))
		.unwrap();
	assert!(ops.is_empty(), "a kept subtree sends nothing: {ops:?}");
	let ops = script
		.model(false, &json!({"rev": 2, "label": "b"}))
		.unwrap();
	tree.patch(&mut doc, &ops).unwrap();
	assert_eq!(
		doc.text_content(tree.node("box/2").unwrap()),
		"b2",
		"context reaches the redrawn subtree"
	);
	assert_eq!(doc.text_content(tree.node("drawn").unwrap()), "2");
}

#[test]
fn keyed_view_hosts_rows_apart_and_forgets_a_retired_row() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			if d.retire then v.forget("list#7") end
			v.render(ui, "list#7", { class = d.class }, function(row)
				kit.el(row, "name", "span", { text = d.name })
			end)
		end
		return { mount = render, update = render }
	"#,
	)
	.unwrap();
	let ops = script
		.model(true, &json!({"class": "row", "name": "a"}))
		.unwrap();
	assert!(ops.contains(&UiOp::Classes("list#7".into(), "row".into())));
	assert!(ops.contains(&UiOp::El("list#7/name".into(), "list#7".into(), "span".into())));
	let ops = script
		.model(false, &json!({"class": "row on", "name": "a"}))
		.unwrap();
	assert_eq!(ops, [UiOp::Classes("list#7".into(), "row on".into())], "only the change");
	let ops = script
		.model(false, &json!({"class": "row on", "name": "a", "retire": true}))
		.unwrap();
	assert!(
		ops.contains(&UiOp::El("list#7/name".into(), "list#7".into(), "span".into())),
		"a row its list retired and brought back is drawn whole"
	);
}

#[test]
fn kit_helpers_take_the_product_style_from_context() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.style(root, { icon = "my-ico", caption = "my-cap", inline = false, seg = "seg" })
				kit.segmented(root, "mode", { ["aria-label"] = "Mode" }, d.options, d.value, function() end)
				kit.checkbox(root, "done", {}, d.done, "check")
			end)
		end
		return { mount = render, update = render }
	"#,
	)
	.unwrap();
	let data = json!({"options": [{"id": "a", "label": "A"}, {"id": "b", "label": "B"}], "value": "b", "done": true});
	let ops = script.model(true, &data).unwrap();
	for op in [
		UiOp::Attr("mode".into(), "role".into(), "radiogroup".into()),
		UiOp::Classes("mode/b".into(), "seg on".into()),
		UiOp::Attr("mode/b".into(), "aria-checked".into(), "true".into()),
		UiOp::Classes("mode/a/l".into(), "my-cap".into()),
		UiOp::Attr("done".into(), "role".into(), "checkbox".into()),
		UiOp::Attr("done".into(), "aria-checked".into(), "true".into()),
		UiOp::Classes("done/i".into(), "my-ico".into()),
	] {
		assert!(ops.contains(&op), "{op:?} missing from {ops:?}");
	}
}

#[test]
fn kit_el_handles_follow_canvas_and_split_as_reserved_props() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.el(root, "log", "div", { follow = d.follow })
				kit.el(root, "cv", "div", {
					canvas = if d.clear_canvas then nil else {
						{ "clip", 0, 0, 40, 20, { { "rect", 0, 0, d.w, 10, fill = "--accent" } } },
					},
				})
				local sp = kit.el(root, "sp", "div", {
					split = { first = "left", grip = "grip", second = "right", bp = d.bp, column = false },
				})
				kit.el(sp, "left", "div", nil)
				kit.el(sp, "grip", "div", nil)
				kit.el(sp, "right", "div", nil)
			end)
		end
		return { mount = render, update = render }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	let first = json!({ "follow": true, "w": 12, "bp": 4000, "clear_canvas": false });
	let ops = script.model(true, &first).unwrap();
	assert!(
		!ops.iter().any(|op| matches!(op, UiOp::Attr(_, name, _) if matches!(name.as_str(), "follow" | "canvas" | "split"))),
		"reserved props must not be emitted as attributes: {ops:?}"
	);
	assert!(ops.contains(&UiOp::Follow("log".into(), true)));
	assert!(
		ops.iter()
			.any(|op| matches!(op, UiOp::Canvas(k, list) if k == "cv" && list.items.len() == 1))
	);
	assert!(ops.contains(&UiOp::Split(
		"sp".into(),
		"sp/left".into(),
		"sp/grip".into(),
		"sp/right".into(),
		4000,
		false,
	)));
	tree.patch(&mut doc, &ops).unwrap();
	assert!(doc.has_class(tree.node("sp").unwrap(), "sv"));
	assert!(doc.has_class(tree.node("sp/left").unwrap(), "sv-pane"));
	assert!(doc.has_class(tree.node("sp/grip").unwrap(), "sv-grip"));

	let idle = script.model(false, &first).unwrap();
	assert!(idle.is_empty(), "unchanged follow, nested canvas, and split send nothing: {idle:?}");

	let updated = script
		.model(false, &json!({ "follow": false, "w": 24, "bp": 6000, "clear_canvas": false }))
		.unwrap();
	assert!(updated.contains(&UiOp::Follow("log".into(), false)));
	assert!(
		updated
			.iter()
			.any(|op| matches!(op, UiOp::Canvas(k, _) if k == "cv"))
	);
	assert!(updated.contains(&UiOp::Split(
		"sp".into(),
		"sp/left".into(),
		"sp/grip".into(),
		"sp/right".into(),
		6000,
		false,
	)));
	tree.patch(&mut doc, &updated).unwrap();

	let cleared = script
		.model(false, &json!({ "follow": false, "w": 24, "bp": 6000, "clear_canvas": true }))
		.unwrap();
	// A canvas can't turn back into a plain node in place: it is drawn again.
	assert_eq!(removals(&cleared), ["cv"], "{cleared:?}");
	assert!(cleared.contains(&UiOp::El("cv".into(), String::new(), "div".into())));
	assert!(!cleared.iter().any(|op| matches!(op, UiOp::Canvas(..))));
	tree.patch(&mut doc, &cleared).unwrap();
	assert!(tree.node("cv").is_some());
}

#[test]
fn keyed_split_hears_its_drag_reset_and_rebinds_when_its_slots_change() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				local sp = kit.el(root, "sp", "div", {
					split = d.split and { first = "a", grip = "g", second = d.second, bp = d.bp, column = d.column },
				})
				kit.el(sp, "a", "div", nil)
				kit.el(sp, "g", "div", nil)
				if not d.drop then
					kit.el(sp, d.second, "div", nil)
				end
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	let at = |bp: u32, second: &str, column: bool| json!({ "split": true, "bp": bp, "second": second, "column": column });
	tree
		.patch(&mut doc, &script.model(true, &at(4000, "b", false)).unwrap())
		.unwrap();

	// The user dragged to 70%: the model catching up is an echo.
	script
		.event(&UiEvent::named("sp", "resize", "0.7"))
		.unwrap();
	assert!(
		script
			.model(false, &at(7000, "b", false))
			.unwrap()
			.is_empty()
	);
	// Restating the basis it started from moves it back.
	let ops = script.model(false, &at(4000, "b", false)).unwrap();
	assert_eq!(ops, [UiOp::Split(
		"sp".into(),
		"sp/a".into(),
		"sp/g".into(),
		"sp/b".into(),
		4000,
		false
	)]);
	tree.patch(&mut doc, &ops).unwrap();

	// New slots or a new axis rebind it on a fresh node, its children anew.
	let old = tree.node("sp").unwrap();
	let ops = script.model(false, &at(4000, "c", true)).unwrap();
	assert_eq!(removals(&ops), ["sp"]);
	assert!(ops.contains(&UiOp::Split(
		"sp".into(),
		"sp/a".into(),
		"sp/g".into(),
		"sp/c".into(),
		4000,
		true
	)));
	tree.patch(&mut doc, &ops).unwrap();
	assert!(!doc.contains(old));
	assert!(doc.has_class(tree.node("sp/c").unwrap(), "sv-pane"));

	// Dropping the split leaves a plain node.
	let ops = script
		.model(false, &json!({ "split": false, "second": "c" }))
		.unwrap();
	assert_eq!(removals(&ops), ["sp"]);
	assert!(!ops.iter().any(|op| matches!(op, UiOp::Split(..))));
	tree.patch(&mut doc, &ops).unwrap();
	assert!(!doc.has_class(tree.node("sp").unwrap(), "sv"));

	// A bound split's slot can't go missing.
	let script2 = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				local sp = kit.el(root, "sp", "div", { split = { first = "a", grip = "g", second = "b", bp = 5000 } })
				kit.el(sp, "a", "div", nil)
				kit.el(sp, "g", "div", nil)
				if not d.drop then kit.el(sp, "b", "div", nil) end
			end)
		end
		return { mount = render, update = render }
	"#,
	)
	.unwrap();
	script2.model(true, &json!({ "drop": false })).unwrap();
	let err = script2.model(false, &json!({ "drop": true })).unwrap_err();
	assert!(err.contains("split slot sp/b"), "{err}");
}

#[test]
fn keyed_slider_prop_drives_the_native_slider_and_hears_its_steps() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.el(root, "zoom", "div", {
					slider = d.on and {
						label = "Zoom", min = 50, max = 200, step = 50, value = d.value, disabled = d.disabled,
					},
					on = { change = function(u, ev) u.send("zoom", "set", ev.value) end },
				})
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	let at =
		|value: u32, disabled: bool| json!({ "on": true, "value": value, "disabled": disabled });
	let ops = script.model(true, &at(100, false)).unwrap();
	let spec = |value: u32, disabled: bool| {
		UiOp::Slider("zoom".into(), SliderSpec {
			label: "Zoom".into(),
			steps: ["50", "100", "150", "200"].map(String::from).to_vec(),
			value,
			disabled,
			values: ["50", "100", "150", "200"].map(String::from).to_vec(),
		})
	};
	assert!(ops.contains(&spec(1, false)), "{ops:?}");
	assert!(
		!ops
			.iter()
			.any(|op| matches!(op, UiOp::Bind(_, e) if e == "change")),
		"slider events need no binding"
	);
	assert!(
		!ops
			.iter()
			.any(|op| matches!(op, UiOp::Attr(_, name, _) if name == "slider"))
	);
	tree.patch(&mut doc, &ops).unwrap();
	let zoom = tree.node("zoom").unwrap();
	// The kit's `.sld` holds its `role=slider` track first.
	let track = doc.children(doc.children(zoom)[0])[0];
	assert_eq!(doc.attr(track, "role").and_then(|v| v.text()).as_deref(), Some("slider"));
	// The track speaks the number the step stands for, not the step index.
	assert_eq!(
		doc.attr(track, "aria-valuenow")
			.and_then(|v| v.text())
			.as_deref(),
		Some("100")
	);
	assert_eq!(
		doc.attr(track, "aria-valuemax")
			.and_then(|v| v.text())
			.as_deref(),
		Some("200")
	);
	assert_eq!(
		doc.attr(track, "aria-label")
			.and_then(|v| v.text())
			.as_deref(),
		Some("Zoom")
	);

	// The user moved it to 200: the handler hears the 0-based step, the
	// model catching up is an echo, and restating the old value moves it back.
	script
		.event(&UiEvent::named("zoom", "change", "3"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("zoom", "set", "3")]);
	assert!(script.model(false, &at(200, false)).unwrap().is_empty());
	assert_eq!(script.model(false, &at(100, false)).unwrap(), [spec(1, false)]);
	assert_eq!(script.model(false, &at(100, true)).unwrap(), [spec(1, true)]);

	// Dropping it draws the node again as a plain one.
	let ops = script.model(false, &json!({ "on": false })).unwrap();
	assert_eq!(removals(&ops), ["zoom"]);
	assert!(ops.contains(&UiOp::El("zoom".into(), String::new(), "div".into())));
}

#[test]
fn tier_b_select_opens_menu_and_forwards_picked_option() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.select(
					root,
					"theme",
					{ ["aria-label"] = "Theme", disabled = d.disabled },
					d.options,
					d.value,
					function(u, id) u.send("theme", "pick", id) end,
					"Choose"
				)
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let options = json!([
		{ "id": "light", "label": "Light", "icon": "check" },
		{ "id": "dark", "label": "Dark", "icon": "check" },
	]);
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);

	let ops = script
		.model(true, &json!({ "options": options, "value": Json::Null, "disabled": false }))
		.unwrap();
	tree.patch(&mut doc, &ops).unwrap();
	let btn = tree.node("theme").unwrap();
	let val = tree.node("theme/v").unwrap();
	assert_eq!(doc.text_content(val), "Choose");
	assert!(doc.has_class(val, "ph"));
	assert_eq!(doc.attr(btn, "role").and_then(|v| v.text()).as_deref(), Some("combobox"));

	let ops = script
		.model(false, &json!({ "options": options, "value": "dark", "disabled": false }))
		.unwrap();
	tree.patch(&mut doc, &ops).unwrap();
	assert_eq!(doc.text_content(tree.node("theme/v").unwrap()), "Dark");
	assert!(tree.node("theme/i").is_some());

	let click_ops = script.event(&UiEvent::named("theme", "click", "")).unwrap();
	assert!(
		click_ops.iter().any(|op| matches!(
			op,
			UiOp::Popup(k, Popup::Menu { items, select: Some(s), .. })
				if k == "theme" && items.len() == 2 && s == "dark"
		)),
		"click opens host menu with current selection: {click_ops:?}"
	);

	script.event(&UiEvent::named("theme", "menu", "")).unwrap();
	assert!(script.take_sent().is_empty(), "cancelling the menu does not pick");

	script
		.event(&UiEvent::named("theme", "menu", "light"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("theme", "pick", "light")]);

	let ops = script
		.model(false, &json!({ "options": options, "value": "dark", "disabled": true }))
		.unwrap();
	tree.patch(&mut doc, &ops).unwrap();
	assert!(doc.has_class(tree.node("theme").unwrap(), "disabled"));
	let disabled_click = script.event(&UiEvent::named("theme", "click", "")).unwrap();
	assert!(disabled_click.is_empty(), "disabled select ignores clicks");
}

#[test]
fn tier_b_switch_toggles_state_and_renders_label_and_hint() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.switch(
					root,
					"autosave",
					{},
					d.on,
					function(u, nextOn) u.send("autosave", "change", tostring(nextOn)) end,
					"Auto save",
					"Save edits automatically"
				)
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);

	tree
		.patch(&mut doc, &script.model(true, &json!({ "on": false })).unwrap())
		.unwrap();
	let sw = tree.node("autosave").unwrap();
	assert_eq!(doc.attr(sw, "role").and_then(|v| v.text()).as_deref(), Some("switch"));
	assert_eq!(
		doc.attr(sw, "aria-checked")
			.and_then(|v| v.text())
			.as_deref(),
		Some("false")
	);
	assert!(doc.has_class(sw, "sf-switch"));
	assert!(doc.has_class(sw, "row"));
	assert!(!doc.has_class(sw, "on"));
	assert_eq!(doc.text_content(tree.node("autosave/text/l").unwrap()), "Auto save");
	assert_eq!(doc.text_content(tree.node("autosave/text/h").unwrap()), "Save edits automatically");
	assert!(tree.node("autosave/track/knob").is_some());

	script
		.event(&UiEvent::named("autosave", "click", ""))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("autosave", "change", "true")]);

	tree
		.patch(&mut doc, &script.model(false, &json!({ "on": true })).unwrap())
		.unwrap();
	assert_eq!(
		doc.attr(sw, "aria-checked")
			.and_then(|v| v.text())
			.as_deref(),
		Some("true")
	);
	assert!(doc.has_class(sw, "on"));
	script
		.event(&UiEvent::named("autosave", "click", ""))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("autosave", "change", "false")]);
}

#[test]
fn tier_b_slider_is_the_native_slider_and_reports_model_values_from_real_input() {
	let src = r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.slider(
					root,
					"vol",
					{ ["aria-label"] = "Volume", disabled = d.disabled },
					d.value,
					{ min = 0, max = 100, step = 10, label = "Volume", unit = "%", width = 240 },
					function(u, nextVal) u.send("vol", "change", tostring(nextVal)) end
				)
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#;
	let mut doc = Document::new();
	doc.set_viewport(400.0, 300.0, 1.0);
	let body = doc.body();
	let a = Instance::mount(src, &mut doc, body, json!({ "value": 30, "disabled": false })).unwrap();
	let attr = |doc: &Document, n: NodeId, name: &str| {
		doc.attr(n, name)
			.and_then(|v| v.text())
			.map(|v| v.into_owned())
	};
	let parts = |doc: &Document| {
		let nodes = doc
			.query_all_in(a.root(), ".sf-slider, .sf-slider-label, .sf-slider-track [role=slider]")
			.unwrap();
		let &[vol, label, slider] = nodes.as_slice() else {
			panic!("expected the volume control, its label and a single native slider: {nodes:?}");
		};
		(vol, label, slider)
	};
	let (vol, label, slider) = parts(&doc);
	assert_eq!(doc.text_content(label), "Volume");
	assert_eq!(attr(&doc, vol, "role"), None, "only the native track is a slider");
	assert_eq!(attr(&doc, slider, "role").as_deref(), Some("slider"));
	assert_eq!(attr(&doc, slider, "aria-label").as_deref(), Some("Volume"));
	assert_eq!(attr(&doc, slider, "aria-valuemin").as_deref(), Some("0"));
	assert_eq!(attr(&doc, slider, "aria-valuemax").as_deref(), Some("100"));
	assert_eq!(attr(&doc, slider, "aria-valuenow").as_deref(), Some("30"));
	assert_eq!(attr(&doc, slider, "aria-valuetext").as_deref(), Some("30%"));

	let key = |doc: &mut Document, key: Key| {
		doc.handle_input(InputEvent::KeyDown {
			key,
			mods: Modifiers::default(),
			repeat: false,
			physical: Default::default(),
		});
	};
	doc.focus(slider);
	key(&mut doc, Key::Right);
	key(&mut doc, Key::End);
	key(&mut doc, Key::Home);
	let sent = |vals: &[&str]| {
		vals
			.iter()
			.map(|v| UiEvent::named("vol", "change", v))
			.collect::<Vec<_>>()
	};
	assert_eq!(
		a.drain_service_events(),
		sent(&["40", "100", "0"]),
		"each key's value once, in model units"
	);
	assert_eq!(attr(&doc, slider, "aria-valuenow").as_deref(), Some("0"));

	// A model write moves the native slider without feeding back a change.
	a.update(&mut doc, json!({ "value": 30, "disabled": false }))
		.unwrap();
	assert!(a.drain_service_events().is_empty());
	assert_eq!(attr(&doc, slider, "aria-valuenow").as_deref(), Some("30"));
	assert_eq!(parts(&doc).2, slider, "a value write patches the same control");

	// The authored width, not a fixed 160px: a press at the bar's start and a
	// drag to its end run the kit's own pointer loop.
	let bar = doc.children(slider)[0];
	let r = doc.rect(bar).raw();
	assert!((220.0..=241.0).contains(&r.w), "the authored 240px track, not 112 or 160: {}", r.w);
	let (pointer, mods, button) = (Pointer::MOUSE, Modifiers::default(), PointerButton::Primary);
	let y = r.y + r.h / 2.0;
	doc.handle_input(InputEvent::PointerDown { x: r.x, y, button, clicks: 1, pointer, mods });
	doc.handle_input(InputEvent::PointerMove { x: r.x + r.w, y, pointer, mods });
	doc.handle_input(InputEvent::PointerUp { x: r.x + r.w, y, button, pointer, mods });
	assert_eq!(a.drain_service_events(), sent(&["0", "100"]));

	// Disabled, it is out of reach of the keys and says so.
	a.update(&mut doc, json!({ "value": 100, "disabled": true }))
		.unwrap();
	let (vol, _, slider) = parts(&doc);
	assert!(doc.has_class(vol, "disabled"));
	assert_eq!(attr(&doc, slider, "aria-disabled").as_deref(), Some("true"));
	assert_eq!(attr(&doc, slider, "aria-valuenow").as_deref(), Some("100"));
	doc.focus(slider);
	key(&mut doc, Key::Home);
	assert!(a.drain_service_events().is_empty());
}

#[test]
fn tier_b_slider_keeps_an_undivided_range_and_its_exact_ends() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.slider(root, "r", {}, d.value, { min = 0.5, max = 95, step = 10, unit = "%" },
					function(u, x, ev) u.send("r", ev.ev, tostring(x)) end)
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let spec = |ops: &[UiOp]| {
		ops.iter()
			.find_map(|op| match op {
				UiOp::Slider(k, s) if k == "r/track" => Some(s.clone()),
				_ => None,
			})
			.expect("a slider op")
	};
	let s = spec(&script.model(true, &json!({ "value": 95 })).unwrap());
	assert_eq!(s.steps.first().map(String::as_str), Some("0.5%"));
	assert_eq!(s.steps[9], "90.5%");
	assert_eq!(s.steps.last().map(String::as_str), Some("95%"), "the range still ends at max");
	assert_eq!(
		(s.values.first().unwrap().as_str(), s.values.last().unwrap().as_str()),
		("0.5", "95")
	);
	assert_eq!(s.value, 10);
	// 92 lies nearer 90.5 than 95.
	assert_eq!(spec(&script.model(false, &json!({ "value": 92 })).unwrap()).value, 9);
	// The native step 10 is the model's 95; the step it already shows is no
	// change.
	script
		.event(&UiEvent::named("r/track", "step", "10"))
		.unwrap();
	script
		.event(&UiEvent::named("r/track", "change", "10"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("r", "step", "95")]);
	script
		.event(&UiEvent::named("r/track", "change", "0"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("r", "change", "0.5")]);
}

#[test]
fn tier_b_tooltip_layers_and_anchors_to_target() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				local btn = kit.button(root, "btn", {}, nil, "Copy")
				if d.show then
					kit.tooltip(root, "tip", btn, "Copy path", { side = "above", keys = { "⌘", "C" } })
				end
			end)
		end
		return { mount = render, update = render }
	"#,
	)
	.unwrap();
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);

	let ops = script.model(true, &json!({ "show": true })).unwrap();
	assert!(ops.iter().any(|op| matches!(
		op,
		UiOp::Layer(k, Layering { tier, .. }) if k == "tip" && tier == "tooltip"
	)));
	assert!(ops.iter().any(|op| matches!(
		op,
		UiOp::Anchor(k, Anchoring { target, side, .. }) if k == "tip" && target == "btn" && side == "above"
	)));
	tree.patch(&mut doc, &ops).unwrap();
	let tip = tree.node("tip").unwrap();
	assert_eq!(doc.attr(tip, "role").and_then(|v| v.text()).as_deref(), Some("tooltip"));
	assert!(doc.has_class(tip, "tooltip"));
	assert!(doc.has_class(tip, "above"));
	assert_eq!(doc.text_content(tree.node("tip/l").unwrap()), "Copy path");
	assert!(tree.node("tip/k").is_some());

	let ops = script.model(false, &json!({ "show": false })).unwrap();
	tree.patch(&mut doc, &ops).unwrap();
	assert!(tree.node("tip").is_none());
}

#[test]
fn tier_b_table_renders_columns_rows_selection_sort_and_empty_state() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.table(root, "tbl", {}, d.cols, d.rows, {
					selected = d.selected,
					sort = d.sort,
					empty = "Nothing here",
					onSort = function(u, col, dir) u.send("tbl", "sort", col .. ":" .. dir) end,
					onSelect = function(u, id) u.send("tbl", "select", id) end,
					onActivate = function(u, id) u.send("tbl", "activate", id) end,
				})
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let cols = json!([
		{ "id": "name", "head": "Name", "sortable": true },
		{ "id": "status", "head": "Status", "align": "end", "mono": true },
	]);
	let rows = json!([
		{ "id": "r1", "cells": { "name": "alpha", "status": { "badge": { "text": "ok", "tone": "success" } } } },
		{ "id": "r2", "cells": { "name": "beta", "status": "idle" }, "disabled": true },
	]);
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);

	let ops = script
		.model(
			true,
			&json!({ "cols": cols, "rows": rows, "selected": "r1", "sort": { "col": "name", "dir": "asc" } }),
		)
		.unwrap();
	tree.patch(&mut doc, &ops).unwrap();

	let tbl = tree.node("tbl").unwrap();
	assert!(doc.has_class(tbl, "sf-table"));
	assert!(doc.has_class(tbl, "selectable"));
	assert_eq!(
		doc.attr(tree.node("tbl/tbl").unwrap(), "role")
			.and_then(|v| v.text())
			.as_deref(),
		Some("table")
	);
	let head = tree.node("tbl/tbl/head/name").unwrap();
	assert_eq!(doc.attr(head, "role").and_then(|v| v.text()).as_deref(), Some("columnheader"));
	assert_eq!(
		doc.attr(head, "aria-sort")
			.and_then(|v| v.text())
			.as_deref(),
		Some("ascending")
	);
	assert!(doc.has_class(head, "sortable"));
	assert!(doc.has_class(head, "sorted"));
	assert!(doc.has_class(head, "asc"));

	let r1 = tree.node("tbl/tbl/body/r1").unwrap();
	let r2 = tree.node("tbl/tbl/body/r2").unwrap();
	assert!(doc.has_class(r1, "sel"));
	assert_eq!(
		doc.attr(r1, "aria-selected")
			.and_then(|v| v.text())
			.as_deref(),
		Some("true")
	);
	assert!(doc.has_class(r2, "dis"));
	assert!(doc.has_class(r2, "last"));
	assert_eq!(
		doc.attr(r2, "aria-disabled")
			.and_then(|v| v.text())
			.as_deref(),
		Some("true")
	);
	assert_eq!(doc.text_content(tree.node("tbl/tbl/body/r1/status/b/label").unwrap()), "ok");

	script
		.event(&UiEvent::named("tbl/tbl/head/name", "click", ""))
		.unwrap();
	script
		.event(&UiEvent::named("tbl/tbl/body/r1", "click", ""))
		.unwrap();
	script
		.event(&UiEvent::named("tbl/tbl/body/r1", "dblclick", ""))
		.unwrap();
	script
		.event(&UiEvent::named("tbl/tbl/body/r2", "click", ""))
		.unwrap();
	assert_eq!(script.take_sent(), [
		UiEvent::named("tbl", "sort", "name:desc"),
		UiEvent::named("tbl", "select", "r1"),
		UiEvent::named("tbl", "activate", "r1"),
	]);

	let empty_ops = script
		.model(
			false,
			&json!({ "cols": cols, "rows": [], "selected": Json::Null, "sort": Json::Null }),
		)
		.unwrap();
	tree.patch(&mut doc, &empty_ops).unwrap();
	assert_eq!(doc.text_content(tree.node("tbl/tbl/body/empty").unwrap()), "Nothing here");
}

#[test]
fn tier_b_select_steps_over_separators_and_disabled_options_from_the_keyboard() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.select(root, "size", { ["aria-label"] = "Size" }, d.options, d.value,
					function(u, id, ev) u.send("size", ev.ev, id) end)
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let options = json!([
		{ "id": "s", "label": "Small" },
		"-",
		{ "id": "m", "label": "Medium", "disabled": true },
		{ "id": "l", "label": "Large" },
	]);
	let ops = script
		.model(true, &json!({ "options": options, "value": "s" }))
		.unwrap();
	let actions: Vec<_> = ops
		.iter()
		.filter_map(|op| match op {
			UiOp::Shortcut(k, c) if k == "size" => Some(c.action.as_str()),
			_ => None,
		})
		.collect();
	assert!(actions.contains(&"kit.select.prev") && actions.contains(&"kit.select.next"), "{ops:?}");

	script
		.event(&UiEvent::named("size", "shortcut", "kit.select.next"))
		.unwrap();
	assert_eq!(
		script.take_sent(),
		[UiEvent::named("size", "shortcut", "l")],
		"skips `-` and the disabled row"
	);
	script
		.model(false, &json!({ "options": options, "value": "l" }))
		.unwrap();
	script
		.event(&UiEvent::named("size", "shortcut", "kit.select.next"))
		.unwrap();
	assert!(script.take_sent().is_empty(), "the last option stays");
	script
		.event(&UiEvent::named("size", "shortcut", "kit.select.prev"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("size", "shortcut", "s")]);
	// Choosing the option already shown changes nothing.
	script.event(&UiEvent::named("size", "menu", "l")).unwrap();
	assert!(script.take_sent().is_empty());
}

#[test]
fn tier_b_hover_tooltip_follows_keyboard_focus_and_presses_on_its_trigger() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				local btn = kit.button(root, "btn", { on = { click = function(u) u.send("btn", "copy", "") end } }, nil, "Copy")
				kit.tooltip(root, "tip", btn, "Copy path", { hover = true })
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let layer = |ops: &[UiOp]| {
		ops.iter()
			.filter_map(|op| match op {
				UiOp::Layer(k, Layering { tier, .. }) if k == "tip" => Some(tier.clone()),
				_ => None,
			})
			.collect::<Vec<_>>()
	};
	let ops = script.model(true, &json!({})).unwrap();
	assert_eq!(layer(&ops), ["hidden"], "hidden until asked for");
	for ev in ["pointerenter", "pointerleave", "pointerdown", "focus", "blur", "keydown", "click"] {
		assert!(ops.contains(&UiOp::Bind("btn".into(), ev.into())), "{ev} not bound: {ops:?}");
	}

	assert_eq!(layer(&script.event(&UiEvent::named("btn", "focus", "")).unwrap()), ["tooltip"]);
	assert!(
		script.model(false, &json!({})).unwrap().is_empty(),
		"the next pass agrees with the handler"
	);
	assert_eq!(
		layer(
			&script
				.event(&UiEvent::named("btn", "keydown", "Escape"))
				.unwrap()
		),
		["hidden"]
	);
	assert!(script.model(false, &json!({})).unwrap().is_empty());

	// A press hides it and the focus it gives is not keyboard focus; the
	// trigger's own click still runs.
	assert!(
		layer(
			&script
				.event(&UiEvent::named("btn", "pointerdown", ""))
				.unwrap()
		)
		.is_empty()
	);
	assert!(layer(&script.event(&UiEvent::named("btn", "focus", "")).unwrap()).is_empty());
	script.event(&UiEvent::named("btn", "click", "")).unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("btn", "copy", "")]);
}

#[test]
fn tier_b_table_moves_its_selection_and_activates_from_the_keyboard() {
	let script = Script::new(
		r#"
		local kit = aiden.kit
		local v = kit.view()
		local function render(ui, d)
			v.render(ui, "", nil, function(root)
				kit.table(root, "t", {}, { { id = "name", head = "Name" } }, d.rows, {
					selected = d.selected,
					onSelect = function(u, id, ev) u.send("t", "select", id .. ":" .. ev.ev) end,
					onActivate = function(u, id, ev) u.send("t", "activate", id .. ":" .. ev.ev) end,
				})
			end)
		end
		return { mount = render, update = render, event = function(ui, ev) v.event(ui, ev) end }
	"#,
	)
	.unwrap();
	let rows = |ids: &[&str]| {
		json!(
			ids.iter()
				.map(|id| json!({ "id": id, "cells": { "name": id }, "disabled": *id == "b" }))
				.collect::<Vec<_>>()
		)
	};
	let mut doc = Document::new();
	let body = doc.body();
	let mut tree = Tree::mount(&mut doc, body);
	tree
		.patch(
			&mut doc,
			&script
				.model(true, &json!({ "rows": rows(&["a", "b", "c"]), "selected": "a" }))
				.unwrap(),
		)
		.unwrap();
	assert_eq!(
		doc.attr(tree.node("t").unwrap(), "tabindex")
			.and_then(|v| v.text())
			.as_deref(),
		Some("0")
	);

	let ops = script
		.event(&UiEvent::named("t", "shortcut", "kit.table.next"))
		.unwrap();
	assert_eq!(
		script.take_sent(),
		[UiEvent::named("t", "select", "c:shortcut")],
		"skips the disabled row"
	);
	assert!(ops.contains(&UiOp::IntoView("t/tbl/body/c".into(), "nearest".into())), "{ops:?}");
	script
		.event(&UiEvent::named("t", "shortcut", "kit.table.last"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("t", "select", "c:shortcut")]);
	script
		.event(&UiEvent::named("t", "shortcut", "kit.table.open"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("t", "activate", "a:shortcut")]);

	// Rows are keyed: a reorder moves the existing rows, a removal removes one.
	let (a, c) = (tree.node("t/tbl/body/a").unwrap(), tree.node("t/tbl/body/c").unwrap());
	let ops = script
		.model(false, &json!({ "rows": rows(&["c", "a"]), "selected": "c" }))
		.unwrap();
	assert_eq!(removals(&ops), ["t/tbl/body/b"]);
	tree.patch(&mut doc, &ops).unwrap();
	assert_eq!(doc.children(tree.node("t/tbl/body").unwrap()), &[c, a]);
	script
		.event(&UiEvent::named("t", "shortcut", "kit.table.next"))
		.unwrap();
	assert_eq!(script.take_sent(), [UiEvent::named("t", "select", "a:shortcut")]);
}
