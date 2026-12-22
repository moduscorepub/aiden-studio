//! Direct GSUB and native-layout reproduction of the Geist SVG actor label.

use harfrust::{
	Direction, Feature, ShapeOptions, ShaperData, ShaperInstance, Tag, UnicodeBuffer, Variation,
};
use skrifa::{MetadataProvider, raw::TableProvider};
use aiden_css::{Property, parse_value, values::Ligatures};
use aiden_text::{Family, FontSystem, InlineItem, ParagraphStyle, TextStyle, layout};

const BYTES: &[u8] = include_bytes!("fixtures/GeistVariable.ttf");
const FAMILY: &str = "Geist Attacker fixture";
const SIZE: f32 = 16.0;
const SPACING: f32 = -0.042;
const WHOLE: &[&str] = &["Attacker"];
const SPLIT: &[&str] = &["At", "tacker"];
// Geist's post and GSUB tables: t = 361, t_t.liga = 490.
const JOINED: &[(u16, u32)] = &[(490, 1)];
const SEPARATE: &[(u16, u32)] = &[(361, 1), (361, 2)];

type Positioned = (u16, u32, f32);

fn assert_t_clusters(case: &str, glyphs: &[Positioned], expected: &[(u16, u32)]) {
	let actual: Vec<_> = glyphs
		.iter()
		.filter(|(_, cluster, _)| (1..=2).contains(cluster))
		.map(|&(glyph, cluster, _)| (glyph, cluster))
		.collect();
	assert_eq!(actual, expected, "{case}: {glyphs:?}");
}

#[test]
fn common_ligatures_respect_tracking_and_preserve_carets() {
	let mut fonts = FontSystem::new();
	fonts
		.add_face_data(FAMILY, BYTES, (100.0, 900.0), false)
		.unwrap();
	let common = parse_value(Property::FontVariantLigatures, "common-ligatures")
		.unwrap()
		.ligatures();
	let word = WHOLE[0];
	let [normal, _, _, tracked] = [
		("normal", Ligatures::default(), 0.0, JOINED),
		("normal tracked", Ligatures::default(), SPACING, SEPARATE),
		("none", Ligatures::NONE, 0.0, SEPARATE),
		("explicit common tracked", common, SPACING, JOINED),
	]
	.map(|(case, ligatures, letter_spacing, expected)| {
		let style = TextStyle {
			size: SIZE,
			ligatures,
			letter_spacing,
			..TextStyle::with_families(vec![Family::Named(FAMILY.into())])
		};
		let items = [InlineItem::Text { text: word.into(), style: style.clone(), span: 0 }];
		let paragraph = layout(&mut fonts, &items, None, &ParagraphStyle::default());
		let glyphs: Vec<_> = paragraph.lines[0]
			.runs
			.iter()
			.flat_map(|run| run.glyphs.iter().map(|g| (g.glyph, g.cluster, g.advance)))
			.collect();
		assert_t_clusters(case, &glyphs, expected);

		let mut glyphs = Vec::new();
		fonts.shape_vector_line(word, &[(0..word.len(), style)], false, false, |_, _, _, g| {
			glyphs.push((g.glyph, g.cluster, g.advance))
		});
		assert_t_clusters(case, &glyphs, expected);
		paragraph
	});

	let width_delta = tracked.lines[0].width - normal.lines[0].width;
	assert!((width_delta - word.len() as f32 * SPACING).abs() < 1e-3);
	for byte in 0..=word.len() {
		let delta = tracked.caret(0, byte).0 - normal.caret(0, byte).0;
		assert!((delta - byte as f32 * SPACING).abs() < 1e-3, "caret at byte {byte}");
	}
	let inside = tracked.caret(0, 2).0;
	assert!(tracked.caret(0, 1).0 < inside && inside < tracked.caret(0, 3).0);
}

#[test]
fn geist_attacker_glyph_ids() {
	let mut fonts = FontSystem::new();
	fonts
		.add_face_data(FAMILY, BYTES, (100.0, 900.0), false)
		.unwrap();
	let face = harfrust::FontRef::from_index(BYTES, 0).unwrap();
	let tables = skrifa::FontRef::from_index(BYTES, 0).unwrap();
	let unit = SIZE / f32::from(tables.head().unwrap().units_per_em());
	let data = ShaperData::new(&face);
	let wght = Tag::new(b"wght");

	for design_weight in [400.0, 700.0] {
		let location = tables.axes().location([(wght, design_weight)]);
		println!(
			"wght={design_weight}, normalized={:?}; glyph tuples = (ID, byte cluster, advance px)",
			location.coords()
		);
		let instance =
			ShaperInstance::from_variations(&face, [Variation { tag: wght, value: design_weight }]);
		let shaper = data.shaper(&face).instance(Some(&instance)).build();
		for (case, pieces, liga, expected) in [
			("raw default", WHOLE, None, JOINED),
			("raw liga=1", WHOLE, Some(1), JOINED),
			("raw liga=0", WHOLE, Some(0), SEPARATE),
			("raw liga=1 split at t|t", SPLIT, Some(1), SEPARATE),
		] {
			let feature = liga.map(|value| Feature::new(Tag::new(b"liga"), value, ..));
			let mut glyphs = Vec::new();
			let mut offset = 0;
			for &piece in pieces {
				let mut buffer = UnicodeBuffer::default();
				buffer.push_str(piece);
				buffer.set_direction(Direction::LeftToRight);
				buffer.guess_segment_properties();
				let output = shaper.shape(
					buffer,
					ShapeOptions::new()
						.features(feature.as_slice())
						.point_size(Some(SIZE)),
				);
				glyphs.extend(
					output
						.glyph_infos()
						.iter()
						.zip(output.glyph_positions())
						.map(|(info, pos)| {
							(info.glyph_id as u16, offset + info.cluster, pos.x_advance as f32 * unit)
						}),
				);
				offset += piece.len() as u32;
			}
			println!("{case}: {glyphs:?}");
			assert_t_clusters(case, &glyphs, expected);
		}

		for (case, pieces, letter_spacing, expected) in [
			("native one run", WHOLE, 0.0, JOINED),
			// Pieces of one style shape together: kerning and ligatures cross
			// them.
			("native split at t|t", SPLIT, 0.0, JOINED),
			("native one run, diagram spacing", WHOLE, SPACING, SEPARATE),
			("native split at t|t, diagram spacing", SPLIT, SPACING, SEPARATE),
		] {
			let style = TextStyle {
				size: SIZE,
				letter_spacing,
				variations: (design_weight != 400.0).then(|| [(*b"wght", design_weight)].into()),
				..TextStyle::with_families(vec![Family::Named(FAMILY.into())])
			};
			let mut offset = 0;
			let items: Vec<_> = pieces
				.iter()
				.map(|&piece| {
					let span = offset;
					offset += piece.len() as u32;
					InlineItem::Text { text: piece.into(), style: style.clone(), span }
				})
				.collect();
			let paragraph = layout(&mut fonts, &items, None, &ParagraphStyle::default());
			let glyphs: Vec<_> = paragraph.lines[0]
				.runs
				.iter()
				.flat_map(|run| {
					run.glyphs
						.iter()
						.map(move |glyph| (glyph.glyph, run.span + glyph.cluster, glyph.advance))
				})
				.collect();
			println!("{case}: {glyphs:?}");
			assert_t_clusters(case, &glyphs, expected);
		}
	}
}
