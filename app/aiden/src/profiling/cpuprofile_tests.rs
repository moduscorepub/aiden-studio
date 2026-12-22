use super::{Error, Parser, Shape, parse};

const PROFILE: &str = r#"{
  "nodes": [
    {"id": 30, "callFrame": {"functionName": "ƒ", "url": "https://example/app.js", "lineNumber": 4, "columnNumber": 2}},
    {"id": 10, "callFrame": {"functionName": "(root)", "url": "", "lineNumber": -1, "columnNumber": -1}, "children": [20]},
    {"id": 20, "callFrame": {"functionName": "outer", "url": "app.js", "lineNumber": 0, "columnNumber": 0}, "children": [30]}
  ],
  "startTime": 1000, "endTime": 16000,
  "samples": [30, 20, 30], "timeDeltas": [100, 300, 700]
}"#;

#[test]
fn weighted_samples_build_outer_to_inner_stacks_and_tree() {
	let p = parse(PROFILE).unwrap();
	assert!(p.meta.time_weighted);
	assert_eq!(p.meta.duration_ms, 15);
	assert_eq!(p.meta.interval_us, 0);
	assert_eq!(p.samples(), 1100);
	let names = |stack: &super::Stack| {
		p.calls(stack)
			.iter()
			.map(|&f| p.frames[f as usize].name.as_str())
			.collect::<Vec<_>>()
	};
	let inner = p.stacks.iter().find(|s| s.weight == 800).unwrap();
	assert_eq!(names(inner), ["outer:1:1", "ƒ:5:3"]);
	assert_eq!(p.module(p.calls(inner)[1]), Some("https://example/app.js"));
	let outer = p.stacks.iter().find(|s| s.weight == 300).unwrap();
	assert_eq!(names(outer), ["outer:1:1"]);
	let tree = p.tree(Shape::default());
	assert_eq!(tree.nodes[0].total, 1100);
}

#[test]
fn arbitrary_chunk_boundaries_preserve_json_and_utf8() {
	let expected = parse(PROFILE).unwrap();
	for size in [1, 2, 7, 64, 4096] {
		let mut parser = Parser::new();
		for chunk in PROFILE.as_bytes().chunks(size) {
			parser.feed(chunk).unwrap();
		}
		let actual = parser.finish().unwrap();
		assert_eq!(actual.meta, expected.meta);
		assert_eq!(actual.frames, expected.frames);
		assert_eq!(actual.stacks, expected.stacks);
	}
}

#[test]
fn missing_or_all_zero_deltas_use_counts() {
	for text in [
		PROFILE.replace(", \"timeDeltas\": [100, 300, 700]", ""),
		PROFILE.replace("[100, 300, 700]", "[0, 0, 0]"),
	] {
		let p = parse(&text).unwrap();
		assert!(!p.meta.time_weighted);
		assert_eq!(p.samples(), 3);
	}
	let p = parse(&PROFILE.replace("[100, 300, 700]", "[0, 300, 700]")).unwrap();
	assert!(p.meta.time_weighted);
	assert_eq!(p.samples(), 1000);
}

#[test]
fn malformed_json_graphs_and_weights_are_rejected() {
	let bad = [
		String::from("{broken"),
		PROFILE.replace("\"id\": 30", "\"id\": 20"),
		PROFILE.replace("\"children\": [20]", "\"children\": [99]"),
		PROFILE.replace("\"children\": [30]", "\"children\": [30, 30]"),
		PROFILE.replace("\"children\": [30]", "\"children\": [10]"),
		PROFILE.replace("[30, 20, 30]", "[30, 20, 99]"),
		PROFILE.replace("[100, 300, 700]", "[1, 2]"),
		PROFILE.replace("[100, 300, 700]", "[18446744073709551615, 1, 0]"),
		PROFILE.replace("\"endTime\": 16000", "\"endTime\": 1"),
	];
	for text in bad {
		assert!(matches!(parse(&text), Err(Error::Unreadable(_))), "{text}");
	}
}
