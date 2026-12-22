//! `ui!` retained/patch markup against the real runtime: element trees,
//! refs, props, components and slots.

use std::{cell::Cell, path::Path, rc::Rc};

use aiden_ui::{
	Document, EventKind, InlineStyle, NodeId, Props, RetainedComponent, css, sheet, ui,
};

#[derive(Props)]
struct RowProps<'a> {
	label: &'a str,
}

struct RowState {
	label: String,
	text:  NodeId,
	meta:  NodeId,
}

struct Row;

impl RetainedComponent for Row {
	type Action = ();
	type Props<'a> = RowProps<'a>;
	type State = RowState;

	fn mount(doc: &mut Document, parent: NodeId, props: Self::Props<'_>) -> (NodeId, Self::State) {
		let root = doc.create(aiden_ui::Tag::Button);
		doc.append(parent, root);
		let (mut text, mut meta) = (NodeId::default(), NodeId::default());
		ui!(patch doc, root =>
			<button class="nav-row">
				<span ref={&mut text} class="lbl"/>
				<span ref={&mut meta} class="meta"/>
			</button>
		);
		(root, RowState { label: props.label.to_owned(), text, meta })
	}

	fn slot(_doc: &Document, _root: NodeId, state: &Self::State) -> NodeId {
		state.meta
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut Self::State, props: Self::Props<'_>) {
		state.label.clear();
		state.label.push_str(props.label);
	}

	fn render(doc: &mut Document, _root: NodeId, state: &mut Self::State) {
		let label = state.label.as_str();
		ui!(patch doc, state.text => <span class="lbl">{label}</span>);
	}
}

#[test]
fn optional_style_bindings_restore_the_cascade_on_the_same_node() {
	fn render(doc: &mut Document, width: Option<u16>, height: Option<css::Length>) -> NodeId {
		let body = doc.body();
		ui!(retain doc, body =>
			<aside class="preview" style:width={width} style:--preview-h={height}
				style:padding-left={4} style:opacity={0.75}/>
		)
	}
	let mut doc = Document::new();
	doc.add_style(css! {
		.preview { box-sizing: border-box; width: 120px; height: var(--preview-h, 30px) }
	});
	let preview = render(&mut doc, Some(240), Some(css::Length::Px(80.0)));
	doc.style(preview).set(css::Property::MarginTop, 7);
	doc.update(0.0);
	assert_eq!(doc.box_size(preview).w, 240.0);
	assert_eq!(doc.box_size(preview).h, 80.0);

	assert_eq!(render(&mut doc, None, None), preview);
	doc.update(1.0);
	assert_eq!(doc.box_size(preview).w, 120.0);
	assert_eq!(doc.box_size(preview).h, 30.0);
	let computed = &doc.node(preview).style().computed;
	assert_eq!(computed.number(css::Property::Opacity), Some(0.75));
	assert_eq!(computed.get(css::Property::MarginTop), &css::Value::Length(css::Length::Px(7.0)));
	let generation = doc.generation();
	render(&mut doc, None, None);
	assert_eq!(doc.generation(), generation);
	render(&mut doc, Some(180), None);
	doc.update(2.0);
	assert_eq!(doc.box_size(preview).w, 180.0);
}

#[test]
fn mounts_elements_refs_and_control_flow() {
	let mut ui = Document::new();
	let body = ui.body();
	let items = ["a", "b"];
	let flag = true;
	let clicks = Rc::new(Cell::new(0_u32));
	let on_click = clicks.clone();
	let (mut root, mut label, mut maybe, mut go) =
		(NodeId::default(), NodeId::default(), None::<NodeId>, NodeId::default());
	ui!(retain &mut ui, body =>
		<div ref={&mut root} class="nav-group" class:on={flag} style="display:flex;gap:1px" data-id="x">
			<span ref={&mut label} class="lbl">"Canvas"</span>
			for item in items, key = item { <i class="dot">{item}</i> }
			if flag { <b ref={&mut maybe}>"yes"</b> }
			<button ref={&mut go} on:click={move |_, _| on_click.set(on_click.get() + 1)}>"go"</button>
		</div>
	);
	assert_eq!(ui.parent(root), Some(body));
	assert!(ui.has_class(root, "nav-group") && ui.has_class(root, "on"));
	assert_eq!(ui.text_content(label), "Canvas");
	let second_dot = ui.children(root)[2];
	assert_eq!(ui.text_content(second_dot), "b");
	assert!(maybe.is_some());
	assert!(ui.has_handler(go, EventKind::Click));
	ui.click(go);
	assert_eq!(clicks.get(), 1);
	assert_eq!(ui.attr(root, "data-id").and_then(|v| v.text()).as_deref(), Some("x"));
	// `gap` expands to row-gap + column-gap.
	assert_eq!(
		ui.node(root)
			.inline
			.as_deref()
			.map_or_default(InlineStyle::len),
		3
	);
}

#[test]
fn mounts_components_with_props_and_slots() {
	let mut ui = Document::new();
	let body = ui.body();
	let mut row = NodeId::default();
	ui!(retain &mut ui, body =>
		<nav>
			<Row ref={&mut row} label="Review" class="on">
				<span class="badge rv-count">"4"</span>
			</Row>
		</nav>
	);
	assert!(ui.has_class(row, "on"));
	let label_node = ui.children(row)[0];
	assert_eq!(ui.text_content(label_node), "Review");
	assert_eq!(ui.text_content(row), "Review4");
}

#[test]
fn footer_and_kbd_tags_with_ua_styles_and_text_transform() {
	let mut ui = Document::new();
	let _ = ui.add_sheet(
		"t.css",
		"body{margin:0;font:12px sans-serif} .up{text-transform:uppercase} kbd{border:1px solid}",
	);
	let body = ui.body();
	let (mut foot, mut up, mut key, mut plain) =
		(NodeId::default(), NodeId::default(), NodeId::default(), NodeId::default());
	ui!(retain &mut ui, body =>
		<footer ref={&mut foot}>
			<span ref={&mut up} class="up">"real straße"<kbd ref={&mut key}>"j"</kbd></span>
			<div><span ref={&mut plain}>"REAL STRASSE"<kbd>"J"</kbd></span></div>
		</footer>
	);
	ui.update(0.0);
	let style = |n: NodeId| ui.node(n).style().computed.clone();
	assert_eq!(
		style(foot).keyword(aiden_ui::css::Property::Display),
		Some(aiden_ui::css::Keyword::Block)
	);
	assert_eq!(
		style(key).keyword(aiden_ui::css::Property::Display),
		Some(aiden_ui::css::Keyword::Inline)
	);
	assert!(matches!(
		style(key).get(aiden_ui::css::Property::FontFamily),
		aiden_ui::css::Value::FontFamilies(f)
			if f[..] == [aiden_ui::css::FontFamily::Generic(aiden_ui::css::GenericFamily::Monospace)]
	));
	// The DOM keeps the source text; layout shapes the uppercased text (the
	// transform inherits into the kbd).
	assert_eq!(ui.text_content(up), "real straßej");
	let (up, plain) = (ui.rect(up).raw(), ui.rect(plain).raw());
	assert!((up.w - plain.w).abs() < 0.01, "{} vs {}", up.w, plain.w);
}

#[test]
fn compiled_rule_trees_match_loaded_css() {
	const INLINE: aiden_ui::Sheet = css! {
		@layer layout {
			:root { --gap: 4px }
			.card.active .label[data-kind="title"]:not(:first-child) {
				margin: 1px 2px !important;
				padding: var(--gap);
				font: 14px "Geist", sans-serif;
				background: linear-gradient(90deg, #fff, #171717);
				transform: translateX(calc(50% - 4px)) scale(1.25);
				animation: pulse 2s ease-in-out infinite;
				&:hover { opacity: .5 }
			}
		}
		@media (prefers-reduced-transparency: reduce) {
			@container (width > 200px) { .card { opacity: .75 } }
		}
		@keyframes pulse { from { opacity: .25 } to { opacity: 1 } }
		@font-face { font-family: Geist; src: url("geist.ttf") }
		.icon { clip-path: path("M0 0 L10 0 L10 20 Z") }
		.label::highlight(search) { color: red }
		.grid {
			grid-template-columns: repeat(auto-fit, minmax(64px, 1fr));
			font-variation-settings: "wght" 500;
			box-shadow: 0 2px 8px rgb(0 0 0 / 15%);
			transition: opacity 100ms, --progress 150ms;
		}
	};
	const FILE: aiden_ui::Sheet = sheet!("../src/style/ua.css");
	for source in [INLINE, FILE] {
		let (loaded, errors) = css::parse_stylesheet(source.css, source.name);
		assert!(errors.is_empty(), "{errors:?}");
		assert_eq!(source.compiled, &loaded);
	}
}

#[test]
fn editing_a_compiled_tree_detaches_only_the_changed_buffers() {
	const SHEET: aiden_ui::Sheet = css! {
		.title { color: red }
		.label { color: blue }
	};
	let mut edited = SHEET.compiled.clone();
	edited.rules[0].declarations[0].important = true;
	let original = &SHEET.compiled.rules;
	assert!(!original[0].declarations[0].important);
	assert!(edited.rules[0].declarations[0].important);
	assert!(std::ptr::eq(original[0].selectors.as_slice(), edited.rules[0].selectors.as_slice()));
	assert!(std::ptr::eq(
		original[1].declarations.as_slice(),
		edited.rules[1].declarations.as_slice()
	));
}

#[test]
fn only_file_sheets_reload_and_inline_styles_keep_their_slot() {
	let mut doc = Document::new();
	doc.remove_sheet("ua.css");
	doc.add_style(sheet!("../src/style/ua.css",));
	doc.add_style(css!("/* inline */ .item { font-size: 1.2em; opacity: .25 }"));
	let body = doc.body();
	let item = ui!(retain &mut doc, body => <div class="item"/>);

	let stripped = cfg!(any(aiden_shipping, feature = "strip-css"));
	let reloads = doc.reload_sheets(|path| {
		assert_eq!(path, Path::new("lib/ui/src/style/ua.css"));
		Ok::<_, ()>(".item { opacity: .5 }".to_owned())
	});
	if stripped {
		assert!(reloads.is_empty());
	} else {
		assert_eq!(reloads.len(), 1);
		assert_eq!(reloads[0].name, "ua.css");
	}
	let inline = doc
		.sheets()
		.into_iter()
		.find(|s| s.name == "markup.css")
		.unwrap();
	assert!(inline.file.is_none());
	assert_eq!(inline.source.contains("/* inline */"), !stripped);
	let opacity = |doc: &Document| {
		doc.node(item)
			.style()
			.computed
			.number(css::Property::Opacity)
	};
	doc.update(0.0);
	assert_eq!(opacity(&doc), Some(0.25));
	if !stripped {
		doc.remove_sheet("markup.css");
		doc.update(1.0);
		assert_eq!(opacity(&doc), Some(0.5));
	}
}
