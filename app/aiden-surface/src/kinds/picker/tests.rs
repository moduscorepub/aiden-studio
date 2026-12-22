use super::{fit::Toward, render::ScopeRow, *};

#[test]
fn thousands_groups_digits() {
	assert_eq!(thousands(7), "7");
	assert_eq!(thousands(1604), "1,604");
	assert_eq!(thousands(1_000_000), "1,000,000");
}

#[test]
fn compact_numbers() {
	assert_eq!(compact(272_000.0), "272k");
	assert_eq!(compact(1_600_000.0), "1.6M");
	assert_eq!(compact(96.0), "96");
	assert_eq!(compact(0.5), "0.5");
}

/// A range list as `(start, end)` pairs.
fn pairs(v: &[Range<usize>]) -> Vec<(usize, usize)> {
	v.iter().map(|r| (r.start, r.end)).collect()
}

#[test]
fn utf16_hits_map_to_chars() {
	// "é" is one UTF-16 unit, "𝄞" two.
	assert_eq!(pairs(&utf16_to_chars("a𝄞bc", &[(3, 5)])), [(2, 4)]);
	assert_eq!(pairs(&utf16_to_chars("sonnet", &[(0, 2), (2, 4)])), [(0, 4)]);
	assert!(utf16_to_chars("abc", &[(5, 9)]).is_empty());
}

#[test]
fn text_columns_grow_into_the_room_the_label_leaves() {
	let col = |id: &str, fmt: Fmt, priority: f64| Column {
		id: id.to_owned(),
		head: String::new(),
		fmt,
		priority,
		width: fmt.width(),
		natural: fmt.width(),
	};
	let mut cols = vec![col("model", Fmt::Text, 2.0), col("thinking", Fmt::Dim, 1.0)];
	let items: HashMap<_, _> =
		[("role:smol", "anthropic/claude-haiku-4-5"), ("role:tiny", "auto → x")]
			.into_iter()
			.filter_map(|(id, model)| {
				Item::read(&json!({ "id": id, "label": "R", "facts": { "model": model } }), 0.0)
			})
			.collect();
	measure_columns(&mut cols, &items);
	let natural = fact_px("anthropic/claude-haiku-4-5");
	assert_eq!(cols[0].natural, natural);
	// Room for the whole model: no cut.
	assert_eq!(fit_columns(&cols, 700.0, LABEL_MIN), (vec![natural, 64.0], 0));
	// Less room: the model narrows (not under its default) before any hides.
	let (widths, hidden) = fit_columns(&cols, 480.0, LABEL_MIN);
	assert_eq!(hidden, 0);
	assert!(widths[0] > 96.0 && widths[0] < natural, "{widths:?}");
	assert!((widths[0] + 64.0 + 2.0 * FACT_GAP + LABEL_MIN - 480.0).abs() < 0.01);
	// Too little even at the defaults: the lowest priority hides.
	assert_eq!(fit_columns(&cols, 400.0, LABEL_MIN).1, 0b10);
	// A label line that needs more room than the default hides the
	// lowest priority where the default kept every column.
	assert_eq!(fit_columns(&cols, 460.0, LABEL_MIN).1, 0);
	assert_eq!(fit_columns(&cols, 460.0, 300.0).1, 0b10);
}

#[test]
fn a_dim_value_column_grows_to_its_widest_value() {
	let mut cols = vec![Column {
		id:       "value".to_owned(),
		head:     String::new(),
		fmt:      Fmt::Dim,
		priority: 100.0,
		width:    Fmt::Dim.width(),
		natural:  Fmt::Dim.width(),
	}];
	let items: HashMap<_, _> = [("model", "Gemini 4 Neon (High reasoning)")]
		.into_iter()
		.filter_map(|(id, value)| {
			Item::read(&json!({ "id": id, "label": "Model", "facts": { "value": value } }), 0.0)
		})
		.collect();
	measure_columns(&mut cols, &items);
	let natural = fact_px("Gemini 4 Neon (High reasoning)");
	assert!(natural > Fmt::Dim.width());
	assert_eq!(fit_columns(&cols, 760.0, LABEL_MIN), (vec![natural], 0));
}

#[test]
fn a_composer_sheet_covers_the_composer_when_no_side_has_room() {
	let layer = gfx::Size { w: 900.0, h: 600.0 };
	let at = |y: f32, h: f32, want: f32| {
		let composer = gfx::Rect { x: 40.0, y, w: 820.0, h };
		Rise::beside(layer, composer, want, Rise::width(layer, composer.w))
	};
	// Docked at the bottom with the transcript above: it rises over it.
	let docked = at(460.0, 120.0, RISE_MAX_H);
	assert_eq!((docked.at, docked.edge, docked.room), (Toward::Above, 148.0, 444.0));
	// High in a fresh session: it drops under it.
	let fresh = at(120.0, 160.0, RISE_MAX_H);
	assert_eq!((fresh.at, fresh.edge, fresh.room), (Toward::Below, 288.0, 304.0));
	// A tall draft leaves 154px below and none above: it covers the
	// composer, rising from inside its bottom edge.
	let tall = at(10.0, 420.0, RISE_MAX_H);
	assert_eq!((tall.at, tall.edge, tall.room, tall.left), (Toward::Over, 178.0, 414.0, 48.0));
	// A short list that fits a short side stays beside the composer.
	assert_eq!(at(176.0, 300.0, 150.0).at, Toward::Above);
	assert_eq!(at(176.0, 300.0, RISE_MAX_H).at, Toward::Over);
}

#[test]
fn a_sheet_with_a_scope_bar_never_covers_the_composer() {
	let layer = gfx::Size { w: 900.0, h: 600.0 };
	let composer = gfx::Rect { x: 40.0, y: 10.0, w: 820.0, h: 420.0 };
	// Where a sheet without the bar covers a tall draft, it drops into the
	// 154px under it.
	let rise = Rise::clear_of(layer, composer, RISE_MAX_H, Rise::bar_width(layer, composer.w));
	assert_eq!((rise.at, rise.edge, rise.room), (Toward::Below, 438.0, 154.0));
}

#[test]
fn a_caret_sheet_sits_by_the_caret_line() {
	let layer = gfx::Size { w: 900.0, h: 600.0 };
	let at =
		|x: f32, y: f32| Rise::by_caret(layer, gfx::Rect { x, y, w: 1.0, h: 20.0 }, 200.0, 520.0);
	// Room under the line: it drops 4px under it, starting 16px left of the
	// caret.
	let under = at(300.0, 150.0);
	assert_eq!((under.at, under.edge, under.left), (Toward::Below, 174.0, 284.0));
	// A line at the pane's foot: it rises, its bottom 4px over the line.
	let over = at(300.0, 540.0);
	assert_eq!((over.at, over.edge), (Toward::Above, 64.0));
	// A caret near the right edge keeps the sheet inside the layer.
	assert_eq!(at(880.0, 150.0).left, 900.0 - RISE_GAP - 520.0);
}

#[test]
fn mono_paths_split_after_the_last_slash() {
	let read = |v| Item::read(&v, 0.0).expect("item").1;
	let item = read(json!({ "id": "a", "label": "groq/openai/gpt-oss-20b", "mono": true }));
	assert_eq!(path_split(&item), Some(("groq/openai/", "gpt-oss-20b")));
	// Sans labels and labels without a slash stay whole.
	assert_eq!(path_split(&read(json!({ "id": "b", "label": "a/b" }))), None);
	assert_eq!(path_split(&read(json!({ "id": "c", "label": "demo", "mono": true }))), None);
}

#[test]
fn hits_split_across_the_path_parts() {
	// "openai/gpt" with hits on "ai/g": the dir keeps "ai/", the name "g".
	let marks = std::iter::once(4..8).collect::<Vec<_>>();
	assert_eq!(pairs(&marks_in(&marks, 0..7)), [(4, 7)]);
	assert_eq!(pairs(&marks_in(&marks, 7..usize::MAX)), [(0, 1)]);
	let early = std::iter::once(0..2).collect::<Vec<_>>();
	assert!(marks_in(&early, 7..usize::MAX).is_empty());
}

#[test]
fn the_aside_card_takes_the_roomier_side_of_the_sheet() {
	use super::fit::Aside;
	let rise =
		|left: f32, room: f32| Rise { left, width: 520.0, edge: 60.0, room, at: Toward::Above };
	// Right of a sheet near the layer's left: as wide as allowed, the sheet's
	// edge shared, at least ASIDE_MIN_H tall.
	let a = Aside::beside(rise(100.0, 400.0), 1400.0, 200.0, 0.0, ASIDE_MIN_H)
		.expect("room on the right");
	assert!(!a.on_left);
	assert_eq!((a.left, a.width, a.edge, a.height), (630.0, ASIDE_MAX_W, 60.0, ASIDE_MIN_H));
	// A sheet near the right edge: the card goes left, ending ASIDE_GAP before
	// it.
	let a =
		Aside::beside(rise(800.0, 400.0), 1400.0, 200.0, 0.0, ASIDE_MIN_H).expect("room on the left");
	assert!(a.on_left);
	assert_eq!(a.left + a.width + ASIDE_GAP, 800.0);
	// Equal room both ways: the right.
	let a = Aside::beside(rise(450.0, 400.0), 1420.0, 0.0, 0.0, ASIDE_MIN_H).expect("room");
	assert!(!a.on_left && a.width < ASIDE_MAX_W, "{a:?}");
	// Too little room either side hides it.
	assert_eq!(Aside::beside(rise(100.0, 400.0), 900.0, 200.0, 0.0, ASIDE_MIN_H), None);
}

#[test]
fn the_aside_card_stays_within_the_sheets_room() {
	use super::fit::Aside;
	let rise = Rise { left: 100.0, width: 520.0, edge: 60.0, room: 200.0, at: Toward::Below };
	// As tall as the sheet (its rows, capped), never past the room there.
	let a = Aside::beside(rise, 1400.0, 0.0, 0.0, ASIDE_MIN_H).expect("room");
	assert_eq!(a.height, 200.0);
	let tall = Rise { room: 600.0, ..rise };
	assert_eq!(
		Aside::beside(tall, 1400.0, 0.0, 0.0, ASIDE_MIN_H).map(|a| a.height),
		Some(RISE_MAX_H)
	);
	// A scope bar between the sheet and its anchor lifts the shared edge.
	let a = Aside::beside(tall, 1400.0, 300.0, 40.0, ASIDE_MIN_H).expect("room");
	assert_eq!((a.edge, a.height), (100.0, 300.0));
}

/// The scope column's entries are a group's heading, its scopes, then the
/// next group's heading — or, in the rail, a separator parting them (never
/// before the first).
#[test]
fn scopes_group_into_headings_or_separators() {
	let scopes = [
		json!({ "id": "a", "label": "Alpha", "group": "Models" }),
		json!({ "id": "b", "label": "Beta", "group": "Models" }),
		json!({ "id": "c", "label": "Gamma", "group": "Tools" }),
	];
	let (rows, out) = render::scope_rows(&scopes, false);
	assert!(matches!(rows.first(), Some(ScopeRow::Group(g)) if g == "Models"));
	assert!(matches!(rows.get(1), Some(ScopeRow::Scope(_))));
	assert!(matches!(rows.get(2), Some(ScopeRow::Scope(_))));
	assert!(matches!(rows.get(3), Some(ScopeRow::Group(g)) if g == "Tools"));
	assert_eq!(out, [
		("a".to_owned(), "Alpha".to_owned()),
		("b".to_owned(), "Beta".to_owned()),
		("c".to_owned(), "Gamma".to_owned()),
	]);
	// The rail parts groups with a hairline and starts with a scope.
	let (rows, _) = render::scope_rows(&scopes, true);
	assert!(matches!(rows.first(), Some(ScopeRow::Scope(_))));
	assert!(matches!(rows.get(2), Some(ScopeRow::Sep)));
	assert!(matches!(rows.get(3), Some(ScopeRow::Scope(_))));
	// A groupless list is one run: no heading, no separator.
	let (rows, _) = render::scope_rows(&[json!({ "id": "a", "label": "A" })], true);
	assert!(rows.iter().all(|r| matches!(r, ScopeRow::Scope(_))));
}

/// An unchanged scope keeps its row (and its slot): a scope read again from
/// the same props is equal, a changed count is not.
#[test]
fn an_unchanged_scope_keeps_its_row() {
	let one = json!({ "id": "a", "label": "Alpha", "count": 2 });
	let (rows, _) = render::scope_rows(std::slice::from_ref(&one), false);
	let (again, _) = render::scope_rows(std::slice::from_ref(&one), false);
	assert_eq!(rows, again);
	let (more, _) = render::scope_rows(&[json!({ "id": "a", "label": "Alpha", "count": 3 })], false);
	assert_ne!(rows, more);
}

/// A locked scope is a disabled kit tab that keeps its label slot, and its
/// reason reads from `true` or the string; an enabled one is not disabled.
#[test]
fn a_locked_scope_is_a_disabled_tab() {
	let scopes = [
		json!({ "id": "a", "label": "Alpha", "disabled": true }),
		json!({ "id": "b", "label": "Beta", "disabled": "sign in" }),
	];
	let (rows, _) = render::scope_rows(&scopes, false);
	let Some(ScopeRow::Scope(a)) = rows.first() else {
		panic!("a scope")
	};
	assert_eq!(a.reason.as_deref(), Some(""));
	let tab = render::scope_tab(&rows[0]);
	assert_eq!((tab.value.as_str(), tab.disabled, tab.label_slot), ("a", true, true));
	let Some(ScopeRow::Scope(b)) = rows.get(1) else {
		panic!("a scope")
	};
	assert_eq!(b.reason.as_deref(), Some("sign in"));
	let (rows, _) = render::scope_rows(&[json!({ "id": "c", "label": "C" })], false);
	assert!(!render::scope_tab(&rows[0]).disabled);
}

/// A group's heading is a kit group entry: not a tab, its label its text.
#[test]
fn a_group_heading_is_a_kit_heading() {
	let (rows, _) =
		render::scope_rows(&[json!({ "id": "a", "label": "A", "group": "Models" })], false);
	let head = render::scope_tab(&rows[0]);
	assert!(head.heading && head.separator && !head.label_slot);
	assert_eq!(head.label, "Models");
}

/// The active scope is found for reveal through the column's kit list: the
/// `.on` button sits under the vertical tab list, so the scopes
/// container's own children do not carry it.
#[test]
fn the_active_tab_is_found_through_the_scope_columns_kit_list() {
	let mut ui = Document::new();
	let outer = ui.body();
	let scopes = el(&mut ui, outer, Tag::Div, "pk-scopes");
	let list = el(&mut ui, scopes, Tag::Div, "kit-tabs");
	let on = el(&mut ui, list, Tag::Button, "kit-tab on");
	assert_eq!(fit::active_tab(&ui, scopes), Some(on));
}
