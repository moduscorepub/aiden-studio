//! Registered properties through a real Document: sheet → cascade →
//! computed style, inheritance, `var()` and transitions, and registration
//! after documents exist.
//!
//! The property table is process-wide and append-only, so each test
//! registers longhands of its own.

use aiden_ui::{
	Document, NodeId, Tag,
	css::{Invalidation, Length, Property, PropertyDesc, Syntax, Value, register_property},
};

/// Appends a `div` with `class` to `parent`.
fn element(doc: &mut Document, parent: NodeId, class: &str) -> NodeId {
	let node = doc.create(Tag::Div);
	doc.add_class(node, class);
	doc.append(parent, node);
	node
}

/// The computed value of `p` on `node`.
fn computed(doc: &Document, node: NodeId, p: Property) -> Value {
	doc.node(node).style().computed.get(p).clone()
}

#[test]
fn registered_properties_cascade_inherit_and_transition() {
	let level = register_property(PropertyDesc {
		name:         "-test-level",
		syntax:       Syntax::Number,
		initial:      "0",
		inherited:    false,
		animatable:   true,
		invalidation: Invalidation::Paint,
	});
	let gap = register_property(PropertyDesc {
		name:         "-test-gap",
		syntax:       Syntax::Length,
		initial:      "0",
		inherited:    true,
		animatable:   true,
		invalidation: Invalidation::Layout,
	});

	let mut doc = Document::new();
	let errors = doc.add_sheet(
		"registered.css",
		".outer{-test-level:3;-test-gap:2em;font-size:10px;--n:7}
		 .inner{font-size:20px}
		 .var{-test-level:var(--n)}
		 .reset{-test-gap:initial}
		 .t{-test-level:0;transition:-test-level 1000ms linear}
		 .t.on{-test-level:10}",
	);
	assert!(errors.is_empty(), "{errors:?}");
	let body = doc.body();
	let outer = element(&mut doc, body, "outer");
	let inner = element(&mut doc, outer, "inner");
	let var = element(&mut doc, outer, "var");
	let reset = element(&mut doc, outer, "reset");
	let plain = element(&mut doc, body, "plain");
	let t = element(&mut doc, body, "t");
	assert!(!doc.update(0.0), "nothing animates yet");

	// Declared, initial, and not inherited.
	assert_eq!(computed(&doc, outer, level), Value::Number(3.0));
	assert_eq!(computed(&doc, plain, level), Value::Number(0.0));
	assert_eq!(computed(&doc, inner, level), Value::Number(0.0), "reset longhands do not inherit");
	// Inherited as the parent's computed (absolute) value: `2em` of 10px.
	assert_eq!(computed(&doc, outer, gap), Value::Length(Length::Px(20.0)));
	assert_eq!(computed(&doc, inner, gap), Value::Length(Length::Px(20.0)));
	assert_eq!(computed(&doc, reset, gap), Value::Length(Length::Px(0.0)));
	assert_eq!(computed(&doc, plain, gap), Value::Length(Length::Px(0.0)));
	// `var()` substitutes before the registered grammar parses.
	assert_eq!(computed(&doc, var, level), Value::Number(7.0));
	// Undeclared registered values are shared like built-ins.
	assert!(
		doc.node(plain)
			.style()
			.computed
			.iter()
			.any(|(p, v)| p == level && *v == Value::Number(0.0)),
		"iteration covers registered longhands"
	);

	// Transitions interpolate registered animatable longhands.
	doc.add_class(t, "on");
	assert!(doc.update(16.0), "the transition needs frames");
	doc.update(516.0);
	let Value::Number(halfway) = computed(&doc, t, level) else {
		panic!("a number");
	};
	assert!((halfway - 5.0).abs() < 0.1, "halfway: {halfway}");
	assert!(!doc.update(1100.0), "the finished transition needs no frames");
	assert_eq!(computed(&doc, t, level), Value::Number(10.0));
}

#[test]
fn properties_registered_after_a_document_exists_cascade_there_and_in_later_ones() {
	const CSS: &str = ".outer{-test-late-level:2;-test-late-gap:3px}";
	let mut early = Document::new();
	let body = early.body();
	let outer = element(&mut early, body, "outer");
	let inner = element(&mut early, outer, "inner");
	early.update(0.0);

	let level = register_property(PropertyDesc {
		name:         "-test-late-level",
		syntax:       Syntax::Number,
		initial:      "4",
		inherited:    false,
		animatable:   true,
		invalidation: Invalidation::Paint,
	});
	let gap = register_property(PropertyDesc {
		name:         "-test-late-gap",
		syntax:       Syntax::Length,
		initial:      "1px",
		inherited:    true,
		animatable:   true,
		invalidation: Invalidation::Layout,
	});
	// Styles computed before the registration read the initial values.
	assert_eq!(computed(&early, outer, level), Value::Number(4.0));
	assert_eq!(computed(&early, inner, gap), Value::Length(Length::Px(1.0)));

	// Sheets parsed from now on declare them, in the earlier document too.
	let errors = early.add_sheet("late.css", CSS);
	assert!(errors.is_empty(), "{errors:?}");
	early.update(16.0);
	let later_element = element(&mut early, body, "outer");
	early.update(32.0);
	for doc_outer in [outer, later_element] {
		assert_eq!(computed(&early, doc_outer, level), Value::Number(2.0));
	}
	assert_eq!(computed(&early, inner, level), Value::Number(4.0), "reset longhands do not inherit");
	assert_eq!(computed(&early, inner, gap), Value::Length(Length::Px(3.0)));

	// And in a document created after it.
	let mut doc = Document::new();
	let errors = doc.add_sheet("late.css", CSS);
	assert!(errors.is_empty(), "{errors:?}");
	let body = doc.body();
	let outer = element(&mut doc, body, "outer");
	let inner = element(&mut doc, outer, "inner");
	let plain = element(&mut doc, body, "plain");
	doc.update(0.0);
	assert_eq!(computed(&doc, outer, level), Value::Number(2.0));
	assert_eq!(computed(&doc, inner, gap), Value::Length(Length::Px(3.0)));
	assert_eq!(computed(&doc, plain, level), Value::Number(4.0));
	assert_eq!(computed(&doc, plain, gap), Value::Length(Length::Px(1.0)));
}
