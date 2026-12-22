//! Styles agent behavior through the real agent and front-end.

use aiden_math::Insets;
use aiden_ui::{
	Document, InputEvent, Key, Modifiers, NodeId, Physical, Tag,
	css::{self, Property, Value},
};
use aiden_window::Driver as _;

use super::{BlockRef, INSPECTOR_SHEET, Request, Section, Status};
use crate::{Request as Top, SideTab, testing::Pair};

/// A pair inspecting `<body><div class="card">` under `css` (as
/// `app.css`), with the card selected.
fn pair(css: &str) -> (Pair, NodeId) {
	let mut p = Pair::default();
	let doc = p.target.document();
	let errors = doc.add_sheet("app.css", css);
	assert!(errors.is_empty(), "{errors:?}");
	let body = doc.body();
	let card = doc.create(Tag::Div);
	doc.add_class(card, "card");
	doc.append(body, card);
	p.send(Top::Select(Some(card)));
	p.settle();
	(p, card)
}

/// The published author rule sections (not inherited).
fn rules(p: &Pair) -> Vec<Section> {
	p.front
		.model()
		.styles
		.sections
		.iter()
		.filter(|s| {
			s.block
				.as_ref()
				.is_some_and(|b| matches!(b, BlockRef::Rule { .. }))
				&& s.inherited.is_none()
		})
		.cloned()
		.collect()
}

/// `(name, value, status)` of a section's declarations.
fn decls(section: &Section) -> Vec<(String, String, Status)> {
	section
		.decls
		.iter()
		.map(|d| (d.name.clone(), d.value.clone(), d.status))
		.collect()
}

/// The source of sheet `name`.
fn source(doc: &Document, name: &str) -> String {
	doc.sheets()
		.into_iter()
		.find(|s| s.name == name)
		.map_or_default(|s| s.source.to_owned())
}

/// A computed value of `node`.
fn computed(p: &mut Pair, node: NodeId, property: Property) -> Value {
	p.target
		.document()
		.node(node)
		.style()
		.computed
		.get(property)
		.clone()
}

/// A parsed color value.
fn color(text: &str) -> Value {
	css::parse_value(Property::Color, text).expect("a color")
}

#[test]
fn rules_publish_in_cascade_order_with_authored_declarations() {
	let (p, _) =
		pair(".card {\n\tcolor: red;\n\tpadding: 4px 8px;\n}\ndiv.card {\n\tcolor: blue;\n}\n");
	let model = p.front.model();
	let sections = &model.styles.sections;
	assert!(sections[0].selectors.is_empty(), "element.style comes first");
	assert!(matches!(sections[0].block, Some(BlockRef::Inline(_))));
	drop(model);
	let rules = rules(&p);
	assert_eq!(rules[0].selectors, [("div.card".to_owned(), true)]);
	assert_eq!(decls(&rules[0]), [("color".into(), "blue".into(), Status::Applied)]);
	assert_eq!(decls(&rules[1]), [
		("color".into(), "red".into(), Status::Overridden),
		("padding".into(), "4px 8px".into(), Status::Applied),
	]);
	let padding = &rules[1].decls[1];
	let longhands: Vec<_> = padding
		.longhands
		.iter()
		.map(|l| (l.name.as_str(), l.value.as_str()))
		.collect();
	assert_eq!(longhands, [
		("padding-top", "4px"),
		("padding-right", "8px"),
		("padding-bottom", "4px"),
		("padding-left", "8px"),
	]);
	assert_eq!((rules[1].sheet.as_str(), rules[1].line), ("app.css", 1));
}

#[test]
fn editing_a_value_rewrites_the_rule_in_its_sheet() {
	let (mut p, card) = pair("/* app */\n.card {\n\tcolor: red;\n}\n");
	let block = rules(&p)[0].block.clone().expect("editable");
	p.send(Top::Styles(Request::Set { block, index: 0, text: "color: green".into() }));
	p.settle();
	let doc = p.target.document();
	assert_eq!(source(doc, "app.css"), "/* app */\n.card {\n\tcolor: green;\n}\n");
	assert_eq!(computed(&mut p, card, Property::Color), color("green"));
	assert_eq!(decls(&rules(&p)[0]), [("color".into(), "green".into(), Status::Applied)]);
}

#[test]
fn disabling_every_declaration_keeps_the_rule_until_reenabled() {
	let (mut p, card) = pair(".card {\n\tcolor: red;\n}\n");
	let block = rules(&p)[0].block.clone().expect("editable");
	p.send(Top::Styles(Request::Toggle { block, index: 0, on: false }));
	p.settle();
	assert_eq!(source(p.target.document(), "app.css"), ".card {\n\t/* color: red; */\n}\n");
	assert_ne!(computed(&mut p, card, Property::Color), color("red"));
	let rules = rules(&p);
	assert_eq!(rules.len(), 1, "the emptied rule still shows");
	assert_eq!(decls(&rules[0]), [("color".into(), "red".into(), Status::Disabled)]);
	let block = rules[0].block.clone().expect("editable");
	p.send(Top::Styles(Request::Toggle { block, index: 0, on: true }));
	p.settle();
	assert_eq!(source(p.target.document(), "app.css"), ".card {\n\tcolor: red;\n}\n");
	assert_eq!(computed(&mut p, card, Property::Color), color("red"));
}

#[test]
fn new_rules_go_to_the_inspector_sheet_and_take_declarations() {
	let (mut p, card) = pair(".card { color: red }");
	p.send(Top::Styles(Request::NewRule));
	p.settle();
	assert_eq!(source(p.target.document(), INSPECTOR_SHEET), ".card {\n}\n");
	let (fresh, block) = {
		let model = p.front.model();
		(model.styles.fresh, model.styles.fresh_block.clone().expect("the new rule"))
	};
	assert_eq!(fresh, 1);
	let shown = rules(&p);
	assert_eq!(shown[0].block.as_ref(), Some(&block), "the empty rule shows first");
	p.send(Top::Styles(Request::Add { block, index: 0, text: "margin-top: 3px".into() }));
	p.settle();
	assert_eq!(source(p.target.document(), INSPECTOR_SHEET), ".card {\n\tmargin-top: 3px;\n}\n");
	assert_eq!(computed(&mut p, card, Property::MarginTop), Value::Length(css::Length::Px(3.0)));
	let shown = rules(&p);
	assert_eq!(shown.len(), 2);
	assert_eq!(decls(&shown[0]), [("margin-top".into(), "3px".into(), Status::Applied)]);
}

#[test]
fn nested_rules_edit_their_own_block() {
	let src = ".card {\n\tcolor: red;\n\t& .b {\n\t\tcolor: blue;\n\t}\n}\n";
	let (mut p, card) = pair(src);
	let doc = p.target.document();
	let b = doc.create(Tag::Span);
	doc.add_class(b, "b");
	doc.append(card, b);
	p.send(Top::Select(Some(b)));
	p.settle();
	let rules = rules(&p);
	assert_eq!(rules[0].selectors, [(".card .b".to_owned(), true)]);
	let block = rules[0].block.clone().expect("editable");
	p.send(Top::Styles(Request::Add { block, index: 1, text: "width: 2px".into() }));
	p.settle();
	assert_eq!(
		source(p.target.document(), "app.css"),
		".card {\n\tcolor: red;\n\t& .b {\n\t\tcolor: blue;\n\t\twidth: 2px;\n\t}\n}\n"
	);
	assert_eq!(computed(&mut p, b, Property::Width), Value::Length(css::Length::Px(2.0)));
	assert_eq!(computed(&mut p, card, Property::Color), color("red"));
}

#[test]
fn element_style_edits_and_toggles_the_inline_style() {
	let (mut p, card) = pair(".card { color: red }");
	p.target
		.document()
		.set_style(card, "width: 10px; color: blue");
	p.wait(super::REFRESH_MS);
	let inline = BlockRef::Inline(card);
	let names = |p: &Pair| -> Vec<(String, Status)> {
		p.front.model().styles.sections[0]
			.decls
			.iter()
			.map(|d| (d.name.clone(), d.status))
			.collect()
	};
	let color_at = names(&p)
		.iter()
		.position(|(n, _)| n == "color")
		.expect("color");
	p.send(Top::Styles(Request::Toggle { block: inline.clone(), index: color_at, on: false }));
	p.settle();
	assert_eq!(computed(&mut p, card, Property::Color), color("red"));
	let listed = names(&p);
	assert!(listed.contains(&("color".into(), Status::Disabled)), "{listed:?}");
	let off = listed
		.iter()
		.position(|(n, _)| n == "color")
		.expect("color");
	p.send(Top::Styles(Request::Toggle { block: inline.clone(), index: off, on: true }));
	p.settle();
	assert_eq!(computed(&mut p, card, Property::Color), color("blue"));
	let width_at = names(&p)
		.iter()
		.position(|(n, _)| n == "width")
		.expect("width");
	p.send(Top::Styles(Request::Set {
		block: inline,
		index: width_at,
		text:  "width: 12px".into(),
	}));
	p.settle();
	assert_eq!(computed(&mut p, card, Property::Width), Value::Length(css::Length::Px(12.0)));
}

#[test]
fn ancestors_show_what_is_inherited() {
	let (mut p, card) = pair(".outer { color: red; width: 3px }");
	let doc = p.target.document();
	let body = doc.body();
	let outer = doc.create(Tag::Div);
	doc.add_class(outer, "outer");
	doc.append(body, outer);
	doc.append(outer, card);
	p.wait(super::REFRESH_MS);
	let model = p.front.model();
	let inherited: Vec<&Section> = model
		.styles
		.sections
		.iter()
		.filter(|s| s.inherited.as_ref().is_some_and(|(n, _)| *n == outer))
		.collect();
	assert_eq!(inherited.len(), 1);
	assert_eq!(inherited[0].inherited.as_ref().map(|(_, l)| l.as_str()), Some("div.outer"));
	assert_eq!(decls(inherited[0]), [
		("color".into(), "red".into(), Status::Applied),
		("width".into(), "3px".into(), Status::NotInherited),
	]);
}

#[test]
fn computed_lists_values_with_their_declarations_and_the_box_model() {
	let (mut p, card) =
		pair(".card { color: red; padding: 2px; margin: 1px 4px; width: 20px } div { color: blue }");
	p.front.show_side(SideTab::Computed);
	p.settle();
	let model = p.front.model();
	let styles = &model.styles;
	let row = styles
		.computed
		.iter()
		.find(|c| c.property == Property::Color.name())
		.expect("color");
	assert!(row.declared);
	let trace: Vec<(&str, bool)> = row
		.trace
		.iter()
		.map(|t| (t.label.as_str(), t.applied))
		.collect();
	assert_eq!(trace[..2], [(".card", true), ("div", false)]);
	let unset = styles
		.computed
		.iter()
		.find(|c| c.property == Property::ZIndex.name())
		.expect("z-index");
	assert!(!unset.declared);
	let boxes = styles.boxes.as_ref().expect("a box");
	assert_eq!(boxes.margin, Insets::new(1.0, 4.0, 1.0, 4.0));
	assert_eq!(boxes.padding, Insets::splat(2.0));
	assert!((boxes.content.w - 20.0).abs() < 0.01, "{:?}", boxes.content);
	drop(model);
	assert_eq!(computed(&mut p, card, Property::Color), color("red"));
}

#[test]
fn the_declaration_checkbox_disables_it() {
	let (mut p, card) = pair(".card {\n\tcolor: red;\n}\n");
	let boxes = p
		.front
		.ui
		.query_all(".dt-styles .dt-st-chk")
		.expect("selector");
	let first = *boxes.first().expect("a checkbox");
	p.front.ui.click(first);
	p.settle();
	p.settle();
	assert_ne!(computed(&mut p, card, Property::Color), color("red"));
	let unchecked = p
		.front
		.ui
		.query_all(".dt-styles .dt-st-chk[aria-checked=false]")
		.expect("selector");
	assert_eq!(unchecked.len(), 1, "the rule still shows, unchecked");
}

/// Presses `key` in the devtools window (the focused editor gets it).
fn press(p: &mut Pair, key: Key, shift: bool) {
	let mods = Modifiers { shift, ..Modifiers::default() };
	let event = InputEvent::KeyDown { key, mods, repeat: false, physical: Physical::default() };
	p.front.ui.handle_input(event);
}

#[test]
fn values_edit_in_place_with_live_arrow_steps() {
	let (mut p, card) = pair(".card {\n\twidth: 10px;\n}\n");
	let values = p
		.front
		.ui
		.query_all(".dt-styles .dt-st-val.edit")
		.expect("selector");
	p.front.ui.click(values[0]);
	let input = p.front.ui.query_all(".dt-st-in").expect("selector")[0];
	assert_eq!(p.front.ui.input_value(input), "10px");
	press(&mut p, Key::Up, true);
	assert_eq!(p.front.ui.input_value(input), "20px");
	p.settle();
	let px = |v: f32| Value::Length(css::Length::Px(v));
	assert_eq!(computed(&mut p, card, Property::Width), px(20.0), "previewed live");
	press(&mut p, Key::Up, false);
	p.settle();
	assert_eq!(computed(&mut p, card, Property::Width), px(21.0));
	press(&mut p, Key::Escape, false);
	p.settle();
	assert_eq!(computed(&mut p, card, Property::Width), px(10.0), "Esc undoes the preview");
	let values = p
		.front
		.ui
		.query_all(".dt-styles .dt-st-val.edit")
		.expect("selector");
	p.front.ui.click(values[0]);
	let input = p.front.ui.query_all(".dt-st-in").expect("selector")[0];
	p.front.ui.set_input_value(input, "3em");
	press(&mut p, Key::Enter, false);
	p.settle();
	assert_eq!(source(p.target.document(), "app.css"), ".card {\n\twidth: 3em;\n}\n");
	assert!(
		p.front
			.ui
			.query_all(".dt-st-in")
			.expect("selector")
			.is_empty(),
		"the editor closed"
	);
}

#[test]
fn animated_values_publish_while_they_run() {
	let (mut p, _) = pair(
		"@keyframes fade { from { opacity: 0 } to { opacity: 1 } } .card { animation: fade 1s \
		 linear infinite }",
	);
	let opacity = |p: &Pair| {
		let model = p.front.model();
		model
			.styles
			.animating
			.iter()
			.find(|l| l.name == "opacity")
			.map(|l| l.value.clone())
	};
	p.settle();
	let first = opacity(&p).expect("opacity animates");
	for _ in 0..6 {
		p.settle();
	}
	// Republishing is throttled by wall time.
	std::thread::sleep(std::time::Duration::from_millis(120));
	p.settle();
	let later = opacity(&p).expect("opacity animates");
	assert_ne!(first, later, "the value follows the animation");
}

#[test]
fn a_click_in_a_rule_adds_a_declaration_name_then_value() {
	let (mut p, card) = pair(".card {\n\tcolor: red;\n}\n");
	let close = p
		.front
		.ui
		.query_all(".dt-styles .dt-st-sec.edit .dt-st-close")
		.expect("selector");
	// `.card` is the second editable section, after `element.style`.
	p.front.ui.click(close[1]);
	let name = p.front.ui.query_all(".dt-st-in.name").expect("selector")[0];
	p.front.ui.set_input_value(name, "margin-left");
	press(&mut p, Key::Tab, false);
	let value = p.front.ui.query_all(".dt-st-in.value").expect("selector")[0];
	p.front.ui.set_input_value(value, "5px");
	press(&mut p, Key::Enter, false);
	p.settle();
	assert_eq!(
		source(p.target.document(), "app.css"),
		".card {\n\tcolor: red;\n\tmargin-left: 5px;\n}\n"
	);
	assert_eq!(computed(&mut p, card, Property::MarginLeft), Value::Length(css::Length::Px(5.0)));
}
