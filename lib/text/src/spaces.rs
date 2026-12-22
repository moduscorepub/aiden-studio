//! Whether a face's shaping ever looks across a space: when it never does,
//! the words of a run shape alike apart and together, so the shaper caches
//! them one by one ([`isolated`]).

use skrifa::{
	FontRef, GlyphId, MetadataProvider as _, Tag,
	raw::{
		ReadError, TableProvider as _,
		tables::{
			gpos::{PairPos, PositionLookup, PositionSubtables, SinglePos, ValueRecord},
			gsub::{SingleSubst, SubstitutionLookup, SubstitutionSubtables},
			layout::{ChainedSequenceContext, ClassDef, CoverageTable, SequenceContext},
		},
		types::GlyphId16,
	},
};

/// The randomized-alternates feature.
const RAND: Tag = Tag::new(b"rand");

/// Lookup flag of lookups that skip base glyphs, as a space is one.
const IGNORE_BASE_GLYPHS: u16 = 0x0002;

/// GDEF glyph classes a space may have and still stop every lookup that
/// skips marks or ligatures: unclassified (the shaper classes it by its
/// Unicode category, a base) or base.
const BASE_CLASSES: [u16; 2] = [0, 1];

/// Whether no OpenType lookup of `font` involves its space glyph (U+0020):
/// none matches, substitutes or positions it, as a glyph of its own or of
/// a class, as context or as the second glyph of a pair with a nonzero
/// adjustment, and none skips over it. Then shaping the text before a space
/// and the text after it apart gives the glyphs shaping them together does
/// (Blink's word cache asks the same of a font). Tables other shapers
/// apply (`kern`, `morx`, `kerx`), random alternates (`rand`), glyph
/// deletions and anything unreadable count as involving it.
pub fn isolated(font: &FontRef<'_>) -> bool {
	const OTHER_SHAPING: [Tag; 4] =
		[Tag::new(b"kern"), Tag::new(b"morx"), Tag::new(b"mort"), Tag::new(b"kerx")];
	if OTHER_SHAPING
		.iter()
		.any(|&tag| font.table_data(tag).is_some())
	{
		return false;
	}
	let Some(space) = font.charmap().map(' ') else {
		return false;
	};
	let Ok(space) = u16::try_from(space.to_u32()).map(GlyphId16::new) else {
		return false;
	};
	// Random alternates (`rand`, which the shaper turns on) are drawn from a
	// state each shaping starts afresh: words shaped apart draw others.
	if font.gsub().is_ok_and(|gsub| {
		gsub.feature_list().map_or(true, |features| {
			features
				.feature_records()
				.iter()
				.any(|record| record.feature_tag() == RAND)
		})
	}) {
		return false;
	}
	if let Ok(gdef) = font.gdef()
		&& let Some(classes) = gdef.glyph_class_def()
	{
		let Ok(classes) = classes else { return false };
		if !BASE_CLASSES.contains(&classes.get(space)) {
			return false;
		}
	}
	gsub_isolated(font, space).unwrap_or(false) && gpos_isolated(font, space).unwrap_or(false)
}

/// Whether `coverage` lists `glyph`; an unreadable one may.
fn covers(coverage: Result<CoverageTable<'_>, ReadError>, glyph: GlyphId16) -> bool {
	coverage.map_or(true, |coverage| coverage.get(glyph).is_some())
}

/// Whether `glyphs` holds `glyph`.
fn holds(glyphs: &[skrifa::raw::types::BigEndian<GlyphId16>], glyph: GlyphId16) -> bool {
	glyphs.iter().any(|g| g.get() == glyph)
}

/// The class `classes` gives `glyph`: 0, every glyph it does not list, when
/// it is absent or unreadable (as conservative: class 0 rules match it).
fn class_of(classes: Result<ClassDef<'_>, ReadError>, glyph: GlyphId16) -> Option<u16> {
	classes.ok().map(|classes| classes.get(glyph))
}

/// Whether a sequence context (GSUB 5, GPOS 7) never involves `space`.
fn context_isolated(context: &SequenceContext<'_>, space: GlyphId16) -> Option<bool> {
	Some(match context {
		SequenceContext::Format1(table) => {
			!covers(table.coverage(), space)
				&& table.seq_rule_sets().iter().flatten().all(|set| {
					set.is_ok_and(|set| {
						set.seq_rules()
							.iter()
							.all(|rule| rule.is_ok_and(|rule| !holds(rule.input_sequence(), space)))
					})
				})
		},
		SequenceContext::Format2(table) => {
			let class = class_of(table.class_def(), space)?;
			!covers(table.coverage(), space)
				&& table.class_seq_rule_sets().iter().flatten().all(|set| {
					set.is_ok_and(|set| {
						set.class_seq_rules().iter().all(|rule| {
							rule.is_ok_and(|rule| rule.input_sequence().iter().all(|c| c.get() != class))
						})
					})
				})
		},
		SequenceContext::Format3(table) => table
			.coverages()
			.iter()
			.all(|coverage| !covers(coverage, space)),
	})
}

/// Whether a chained sequence context (GSUB 6, GPOS 8) never involves
/// `space`.
fn chain_isolated(context: &ChainedSequenceContext<'_>, space: GlyphId16) -> Option<bool> {
	Some(match context {
		ChainedSequenceContext::Format1(table) => {
			!covers(table.coverage(), space)
				&& table.chained_seq_rule_sets().iter().flatten().all(|set| {
					set.is_ok_and(|set| {
						set.chained_seq_rules().iter().all(|rule| {
							rule.is_ok_and(|rule| {
								!holds(rule.backtrack_sequence(), space)
									&& !holds(rule.input_sequence(), space)
									&& !holds(rule.lookahead_sequence(), space)
							})
						})
					})
				})
		},
		ChainedSequenceContext::Format2(table) => {
			let backtrack = class_of(table.backtrack_class_def(), space)?;
			let input = class_of(table.input_class_def(), space)?;
			let lookahead = class_of(table.lookahead_class_def(), space)?;
			!covers(table.coverage(), space)
				&& table
					.chained_class_seq_rule_sets()
					.iter()
					.flatten()
					.all(|set| {
						set.is_ok_and(|set| {
							set.chained_class_seq_rules().iter().all(|rule| {
								rule.is_ok_and(|rule| {
									rule
										.backtrack_sequence()
										.iter()
										.all(|c| c.get() != backtrack)
										&& rule.input_sequence().iter().all(|c| c.get() != input)
										&& rule
											.lookahead_sequence()
											.iter()
											.all(|c| c.get() != lookahead)
								})
							})
						})
					})
		},
		ChainedSequenceContext::Format3(table) => {
			table
				.backtrack_coverages()
				.iter()
				.all(|coverage| !covers(coverage, space))
				&& table
					.input_coverages()
					.iter()
					.all(|coverage| !covers(coverage, space))
				&& table
					.lookahead_coverages()
					.iter()
					.all(|coverage| !covers(coverage, space))
		},
	})
}

/// Whether no GSUB lookup involves `space` (`None`: unreadable).
fn gsub_isolated(font: &FontRef<'_>, space: GlyphId16) -> Option<bool> {
	let Ok(gsub) = font.gsub() else {
		return Some(font.table_data(Tag::new(b"GSUB")).is_none());
	};
	let lookups = gsub.lookup_list().ok()?;
	for lookup in lookups.lookups().iter() {
		let lookup: SubstitutionLookup<'_> = lookup.ok()?;
		if lookup.lookup_flag().to_bits() & IGNORE_BASE_GLYPHS != 0 {
			return Some(false);
		}
		let fine = match lookup.subtables().ok()? {
			SubstitutionSubtables::Single(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| match table {
					SingleSubst::Format1(table) => {
						let delta = table.delta_glyph_id();
						table.coverage().is_ok_and(|coverage| {
							coverage.iter().all(|glyph| {
								glyph != space
									&& GlyphId::from(glyph)
										.to_u32()
										.wrapping_add_signed(i32::from(delta))
										& 0xffff
										!= u32::from(space.to_u16())
							})
						})
					},
					SingleSubst::Format2(table) => {
						!covers(table.coverage(), space) && !holds(table.substitute_glyph_ids(), space)
					},
				})
			}),
			SubstitutionSubtables::Multiple(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.coverage(), space)
						&& table.sequences().iter().all(|sequence| {
							// A deletion merges clusters differently at the start
							// of a buffer than inside it.
							sequence.is_ok_and(|sequence| {
								let glyphs = sequence.substitute_glyph_ids();
								!glyphs.is_empty() && !holds(glyphs, space)
							})
						})
				})
			}),
			SubstitutionSubtables::Alternate(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.coverage(), space)
						&& table
							.alternate_sets()
							.iter()
							.all(|set| set.is_ok_and(|set| !holds(set.alternate_glyph_ids(), space)))
				})
			}),
			SubstitutionSubtables::Ligature(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.coverage(), space)
						&& table.ligature_sets().iter().all(|set| {
							set.is_ok_and(|set| {
								set.ligatures().iter().all(|ligature| {
									ligature.is_ok_and(|ligature| {
										ligature.ligature_glyph() != space
											&& !holds(ligature.component_glyph_ids(), space)
									})
								})
							})
						})
				})
			}),
			SubstitutionSubtables::Contextual(tables) => tables
				.iter()
				.all(|table| table.is_ok_and(|table| context_isolated(&table, space) == Some(true))),
			SubstitutionSubtables::ChainContextual(tables) => tables
				.iter()
				.all(|table| table.is_ok_and(|table| chain_isolated(&table, space) == Some(true))),
			SubstitutionSubtables::Reverse(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.coverage(), space)
						&& !holds(table.substitute_glyph_ids(), space)
						&& table
							.backtrack_coverages()
							.iter()
							.all(|coverage| !covers(coverage, space))
						&& table
							.lookahead_coverages()
							.iter()
							.all(|coverage| !covers(coverage, space))
				})
			}),
			SubstitutionSubtables::EmptyExtension => true,
		};
		if !fine {
			return Some(false);
		}
	}
	Some(true)
}

/// Whether `value` moves or resizes a glyph (a device or variation table
/// counts, whatever it holds).
fn adjusts(value: &ValueRecord) -> bool {
	[value.x_placement(), value.y_placement(), value.x_advance(), value.y_advance()]
		.into_iter()
		.any(|v| v.is_some_and(|v| v != 0))
		|| !value.x_placement_device.get().is_null()
		|| !value.y_placement_device.get().is_null()
		|| !value.x_advance_device.get().is_null()
		|| !value.y_advance_device.get().is_null()
}

/// Whether no GPOS lookup involves `space` (`None`: unreadable).
fn gpos_isolated(font: &FontRef<'_>, space: GlyphId16) -> Option<bool> {
	let Ok(gpos) = font.gpos() else {
		return Some(font.table_data(Tag::new(b"GPOS")).is_none());
	};
	let lookups = gpos.lookup_list().ok()?;
	for lookup in lookups.lookups().iter() {
		let lookup: PositionLookup<'_> = lookup.ok()?;
		if lookup.lookup_flag().to_bits() & IGNORE_BASE_GLYPHS != 0 {
			return Some(false);
		}
		let fine = match lookup.subtables().ok()? {
			PositionSubtables::Single(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| match table {
					SinglePos::Format1(table) => !covers(table.coverage(), space),
					SinglePos::Format2(table) => !covers(table.coverage(), space),
				})
			}),
			PositionSubtables::Pair(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| match table {
					PairPos::Format1(table) => {
						!covers(table.coverage(), space)
							&& table.pair_sets().iter().all(|set| {
								set.is_ok_and(|set| {
									set.pair_value_records().iter().all(|record| {
										record.is_ok_and(|record| record.second_glyph() != space)
									})
								})
							})
					},
					PairPos::Format2(table) => {
						let Some(class) = class_of(table.class_def2(), space) else {
							return false;
						};
						!covers(table.coverage(), space)
							&& table.class1_records().iter().all(|record| {
								record.is_ok_and(|record| {
									record
										.class2_records()
										.get(usize::from(class))
										.is_ok_and(|pair| {
											!adjusts(pair.value_record1()) && !adjusts(pair.value_record2())
										})
								})
							})
					},
				})
			}),
			PositionSubtables::Cursive(tables) => tables
				.iter()
				.all(|table| table.is_ok_and(|table| !covers(table.coverage(), space))),
			PositionSubtables::MarkToBase(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.mark_coverage(), space) && !covers(table.base_coverage(), space)
				})
			}),
			PositionSubtables::MarkToLig(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.mark_coverage(), space) && !covers(table.ligature_coverage(), space)
				})
			}),
			PositionSubtables::MarkToMark(tables) => tables.iter().all(|table| {
				table.is_ok_and(|table| {
					!covers(table.mark1_coverage(), space) && !covers(table.mark2_coverage(), space)
				})
			}),
			PositionSubtables::Contextual(tables) => tables
				.iter()
				.all(|table| table.is_ok_and(|table| context_isolated(&table, space) == Some(true))),
			PositionSubtables::ChainContextual(tables) => tables
				.iter()
				.all(|table| table.is_ok_and(|table| chain_isolated(&table, space) == Some(true))),
			PositionSubtables::EmptyExtension => true,
		};
		if !fine {
			return Some(false);
		}
	}
	Some(true)
}
