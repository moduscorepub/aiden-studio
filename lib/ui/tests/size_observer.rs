//! Size observers: told after the first layout, then only when the border
//! box changed, within `Document::finish_layout`'s rounds; gone with their
//! node.

use std::{cell::RefCell, rc::Rc};

use aiden_ui::{Document, NodeId, Tag, finish_layout_with, gfx};

#[derive(Clone, Default)]
struct Told(Rc<RefCell<Vec<(NodeId, gfx::Size)>>>);

struct App {
	doc:  Document,
	told: Told,
}

fn new_app() -> App {
	let mut doc = Document::new();
	doc.set_viewport(400.0, 300.0, 1.0);
	let told = Told::default();
	let root = doc.root();
	doc.set_state(root, told.clone());
	App { doc, told }
}

fn told(doc: &mut Document, node: NodeId, size: gfx::Size) {
	if let Some(log) = doc.state::<Told>(doc.root()) {
		log.0.borrow_mut().push((node, size));
	}
}

/// One host frame: a layout batch finished with no fit of its own.
fn frame(app: &mut App) {
	app.doc.begin_layout_batch();
	app.doc.update(app.doc.now);
	finish_layout_with(app, |a| &mut a.doc, |_| {});
}

#[test]
fn observers_hear_the_first_layout_and_each_change() {
	let mut app = new_app();
	let body = app.doc.body();
	let el = app.doc.create(Tag::Div);
	app.doc.append(body, el);
	app.doc.set_style(el, "width:120px;height:40px");
	app.doc.observe_size(el, told);
	frame(&mut app);
	assert_eq!(*app.told.0.borrow(), [(el, gfx::Size::new(120.0, 40.0))]);
	frame(&mut app);
	assert_eq!(app.told.0.borrow().len(), 1, "an unchanged box is not told again");
	app.doc.set_style(el, "width:80px;height:40px");
	frame(&mut app);
	assert_eq!(app.told.0.borrow()[1..], [(el, gfx::Size::new(80.0, 40.0))]);
	app.doc.renotify_sizes();
	frame(&mut app);
	assert_eq!(app.told.0.borrow().len(), 3, "renotified at the same size");
	app.doc.remove(el);
	frame(&mut app);
	assert_eq!(app.told.0.borrow().len(), 3, "a removed node's observer goes with it");
}

#[test]
fn one_node_is_renotified_and_a_closure_keeps_what_it_captured() {
	let mut app = new_app();
	let body = app.doc.body();
	let [a, b] = [(); 2].map(|()| {
		let el = app.doc.create(Tag::Div);
		app.doc.append(body, el);
		app.doc.set_style(el, "width:50px;height:10px");
		el
	});
	let key = b;
	app.doc.observe_size(a, told);
	let out = app.told.clone();
	app.doc
		.observe_size(b, move |_, _, size| out.0.borrow_mut().push((key, size)));
	frame(&mut app);
	assert_eq!(app.told.0.borrow().len(), 2);
	app.doc.renotify_size(b);
	frame(&mut app);
	assert_eq!(app.told.0.borrow()[2..], [(b, gfx::Size::new(50.0, 10.0))], "only b is told again");
}
