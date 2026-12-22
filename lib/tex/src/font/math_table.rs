//! A bounds-checked reader for the OpenType `MATH` table: the layout
//! constants, per-glyph italic corrections, top accent attachments and
//! extended shapes, and the glyph variants and assemblies stretchy glyphs grow
//! with. Every read that runs off the table yields `None` (or the constant's
//! zero), so a malformed table degrades instead of panicking.

/// Big-endian view of a byte range of the table.
#[derive(Clone, Copy)]
struct Data {
	bytes: &'static [u8],
}

impl Data {
	fn u16(self, offset: usize) -> Option<u16> {
		Some(u16::from_be_bytes(*self.bytes.get(offset..)?.first_chunk()?))
	}

	fn i16(self, offset: usize) -> Option<i16> {
		self.u16(offset).map(|value| value as i16)
	}

	/// The subtable at the `Offset16` stored at `offset` (relative to this
	/// view); `None` for a null offset.
	fn table(self, offset: usize) -> Option<Self> {
		let target = self.u16(offset)?;
		if target == 0 {
			return None;
		}
		Some(Self { bytes: self.bytes.get(usize::from(target)..)? })
	}

	/// Index of `glyph` in the Coverage table this view starts at.
	fn coverage(self, glyph: u16) -> Option<usize> {
		match self.u16(0)? {
			1 => {
				let count = usize::from(self.u16(2)?);
				let (mut lo, mut hi) = (0, count);
				while lo < hi {
					let mid = usize::midpoint(lo, hi);
					let entry = self.u16(4 + mid * 2)?;
					match entry.cmp(&glyph) {
						std::cmp::Ordering::Less => lo = mid + 1,
						std::cmp::Ordering::Greater => hi = mid,
						std::cmp::Ordering::Equal => return Some(mid),
					}
				}
				None
			},
			2 => {
				let count = usize::from(self.u16(2)?);
				let (mut lo, mut hi) = (0, count);
				while lo < hi {
					let mid = usize::midpoint(lo, hi);
					let record = 4 + mid * 6;
					let start = self.u16(record)?;
					let end = self.u16(record + 2)?;
					if glyph < start {
						hi = mid;
					} else if glyph > end {
						lo = mid + 1;
					} else {
						let first = usize::from(self.u16(record + 4)?);
						return Some(first + usize::from(glyph - start));
					}
				}
				None
			},
			_ => None,
		}
	}
}

/// Sequential reader for the `MathConstants` record list.
struct Cursor {
	data:   Data,
	offset: usize,
	/// Font units to em.
	unit:   f32,
}

impl Cursor {
	/// A raw `int16` / `UFWORD` read as a length in em.
	fn length(&mut self) -> f32 {
		let value = self.data.i16(self.offset).unwrap_or(0);
		self.offset += 2;
		f32::from(value) * self.unit
	}

	/// A raw `int16` percentage as a fraction.
	fn percent(&mut self) -> f32 {
		let value = self.data.i16(self.offset).unwrap_or(0);
		self.offset += 2;
		f32::from(value) / 100.0
	}

	/// A `MathValueRecord` (value, device table offset) as em; device tables
	/// only matter for hinting and are skipped.
	fn value(&mut self) -> f32 {
		let value = self.length();
		self.offset += 2;
		value
	}
}

/// The `MathConstants` subtable, lengths in em and percentages as fractions.
#[derive(Clone, Debug, Default)]
#[expect(
	dead_code,
	reason = "the table is read whole; the layout has no multi-line leading, flattened accents, \
	          skewed fractions or delimiter gate"
)]
pub struct Constants {
	/// Script size relative to the base size (`0.7`).
	pub script_percent_scale_down: f32,
	/// Script-script size relative to the base size (`0.5`).
	pub script_script_percent_scale_down: f32,
	/// Minimum content height+depth for delimiters to grow around it.
	pub delimited_sub_formula_min_height: f32,
	/// Minimum height of a display-style large operator.
	pub display_operator_min_height: f32,
	/// White space between consecutive lines of a math block.
	pub math_leading: f32,
	/// Height of the math axis above the baseline.
	pub axis_height: f32,
	/// Base height up to which accents need not be raised.
	pub accent_base_height: f32,
	/// Base height from which flattened accents are used.
	pub flattened_accent_base_height: f32,
	/// Standard subscript drop.
	pub subscript_shift_down: f32,
	/// Maximum height of a subscript's ink top.
	pub subscript_top_max: f32,
	/// Minimum subscript drop below a non-character base's bottom.
	pub subscript_baseline_drop_min: f32,
	/// Standard superscript rise.
	pub superscript_shift_up: f32,
	/// Superscript rise in cramped styles.
	pub superscript_shift_up_cramped: f32,
	/// Minimum height of a superscript's ink bottom.
	pub superscript_bottom_min: f32,
	/// Maximum superscript drop below a non-character base's top.
	pub superscript_baseline_drop_max: f32,
	/// Minimum gap between a superscript and a subscript.
	pub sub_superscript_gap_min: f32,
	/// Superscript bottom height below which it rises when a subscript
	/// pushes the pair apart.
	pub superscript_bottom_max_with_subscript: f32,
	/// Space after a script.
	pub space_after_script: f32,
	/// Minimum gap between an upper limit and the operator.
	pub upper_limit_gap_min: f32,
	/// Minimum rise of an upper limit's baseline above the operator.
	pub upper_limit_baseline_rise_min: f32,
	/// Minimum gap between a lower limit and the operator.
	pub lower_limit_gap_min: f32,
	/// Minimum drop of a lower limit's baseline below the operator.
	pub lower_limit_baseline_drop_min: f32,
	/// Numerator rise of a bar-less stack.
	pub stack_top_shift_up: f32,
	/// Numerator rise of a bar-less stack in display style.
	pub stack_top_display_style_shift_up: f32,
	/// Denominator drop of a bar-less stack.
	pub stack_bottom_shift_down: f32,
	/// Denominator drop of a bar-less stack in display style.
	pub stack_bottom_display_style_shift_down: f32,
	/// Minimum gap between the halves of a bar-less stack.
	pub stack_gap_min: f32,
	/// Minimum gap between the halves of a bar-less stack in display style.
	pub stack_display_style_gap_min: f32,
	/// Rise of the element above a stretched glyph.
	pub stretch_stack_top_shift_up: f32,
	/// Drop of the element below a stretched glyph.
	pub stretch_stack_bottom_shift_down: f32,
	/// Minimum gap above a stretched glyph.
	pub stretch_stack_gap_above_min: f32,
	/// Minimum gap below a stretched glyph.
	pub stretch_stack_gap_below_min: f32,
	/// Numerator rise.
	pub fraction_numerator_shift_up: f32,
	/// Numerator rise in display style.
	pub fraction_numerator_display_style_shift_up: f32,
	/// Denominator drop.
	pub fraction_denominator_shift_down: f32,
	/// Denominator drop in display style.
	pub fraction_denominator_display_style_shift_down: f32,
	/// Minimum gap between the numerator and the bar.
	pub fraction_numerator_gap_min: f32,
	/// Minimum gap between the numerator and the bar in display style.
	pub fraction_num_display_style_gap_min: f32,
	/// Fraction bar thickness.
	pub fraction_rule_thickness: f32,
	/// Minimum gap between the bar and the denominator.
	pub fraction_denominator_gap_min: f32,
	/// Minimum gap between the bar and the denominator in display style.
	pub fraction_denom_display_style_gap_min: f32,
	/// Horizontal gap of a skewed fraction.
	pub skewed_fraction_horizontal_gap: f32,
	/// Vertical gap of a skewed fraction.
	pub skewed_fraction_vertical_gap: f32,
	/// Gap between an overbar and the content.
	pub overbar_vertical_gap: f32,
	/// Overbar thickness.
	pub overbar_rule_thickness: f32,
	/// Space above an overbar.
	pub overbar_extra_ascender: f32,
	/// Gap between the content and an underbar.
	pub underbar_vertical_gap: f32,
	/// Underbar thickness.
	pub underbar_rule_thickness: f32,
	/// Space below an underbar.
	pub underbar_extra_descender: f32,
	/// Gap between a radicand and the radical bar.
	pub radical_vertical_gap: f32,
	/// Gap between a radicand and the radical bar in display style.
	pub radical_display_style_vertical_gap: f32,
	/// Radical bar thickness.
	pub radical_rule_thickness: f32,
	/// Space above the radical bar.
	pub radical_extra_ascender: f32,
	/// Space before a radical degree.
	pub radical_kern_before_degree: f32,
	/// Space after a radical degree (negative: it tucks into the surd).
	pub radical_kern_after_degree: f32,
	/// Height of the degree's bottom as a fraction of the surd's
	/// height+depth.
	pub radical_degree_bottom_raise_percent: f32,
}

impl Constants {
	fn read(data: Data, unit: f32) -> Self {
		let mut c = Cursor { data, offset: 0, unit };
		Self {
			script_percent_scale_down: c.percent(),
			script_script_percent_scale_down: c.percent(),
			delimited_sub_formula_min_height: c.length(),
			display_operator_min_height: c.length(),
			math_leading: c.value(),
			axis_height: c.value(),
			accent_base_height: c.value(),
			flattened_accent_base_height: c.value(),
			subscript_shift_down: c.value(),
			subscript_top_max: c.value(),
			subscript_baseline_drop_min: c.value(),
			superscript_shift_up: c.value(),
			superscript_shift_up_cramped: c.value(),
			superscript_bottom_min: c.value(),
			superscript_baseline_drop_max: c.value(),
			sub_superscript_gap_min: c.value(),
			superscript_bottom_max_with_subscript: c.value(),
			space_after_script: c.value(),
			upper_limit_gap_min: c.value(),
			upper_limit_baseline_rise_min: c.value(),
			lower_limit_gap_min: c.value(),
			lower_limit_baseline_drop_min: c.value(),
			stack_top_shift_up: c.value(),
			stack_top_display_style_shift_up: c.value(),
			stack_bottom_shift_down: c.value(),
			stack_bottom_display_style_shift_down: c.value(),
			stack_gap_min: c.value(),
			stack_display_style_gap_min: c.value(),
			stretch_stack_top_shift_up: c.value(),
			stretch_stack_bottom_shift_down: c.value(),
			stretch_stack_gap_above_min: c.value(),
			stretch_stack_gap_below_min: c.value(),
			fraction_numerator_shift_up: c.value(),
			fraction_numerator_display_style_shift_up: c.value(),
			fraction_denominator_shift_down: c.value(),
			fraction_denominator_display_style_shift_down: c.value(),
			fraction_numerator_gap_min: c.value(),
			fraction_num_display_style_gap_min: c.value(),
			fraction_rule_thickness: c.value(),
			fraction_denominator_gap_min: c.value(),
			fraction_denom_display_style_gap_min: c.value(),
			skewed_fraction_horizontal_gap: c.value(),
			skewed_fraction_vertical_gap: c.value(),
			overbar_vertical_gap: c.value(),
			overbar_rule_thickness: c.value(),
			overbar_extra_ascender: c.value(),
			underbar_vertical_gap: c.value(),
			underbar_rule_thickness: c.value(),
			underbar_extra_descender: c.value(),
			radical_vertical_gap: c.value(),
			radical_display_style_vertical_gap: c.value(),
			radical_rule_thickness: c.value(),
			radical_extra_ascender: c.value(),
			radical_kern_before_degree: c.value(),
			radical_kern_after_degree: c.value(),
			radical_degree_bottom_raise_percent: c.percent(),
		}
	}
}

/// The parsed `MATH` table: constants up front, per-glyph data looked up on
/// demand.
pub struct MathTable {
	/// Layout constants.
	pub constants:   Constants,
	/// Minimum overlap of connecting parts in a glyph assembly, em.
	pub min_overlap: f32,
	italics:         Option<Data>,
	top_accents:     Option<Data>,
	extended_shapes: Option<Data>,
	variants:        Option<Data>,
	unit:            f32,
}

impl MathTable {
	/// Reads the table; an absent table yields zero constants and no
	/// per-glyph data.
	pub fn new(table: Option<&'static [u8]>, unit: f32) -> Self {
		let root = table.map(|bytes| Data { bytes });
		let constants = root
			.and_then(|root| root.table(4))
			.map_or_default(|data| Constants::read(data, unit));
		let glyph_info = root.and_then(|root| root.table(6));
		let variants = root.and_then(|root| root.table(8));
		Self {
			constants,
			min_overlap: variants
				.and_then(|v| v.u16(0))
				.map_or_default(|v| f32::from(v) * unit),
			italics: glyph_info.and_then(|info| info.table(0)),
			top_accents: glyph_info.and_then(|info| info.table(2)),
			extended_shapes: glyph_info.and_then(|info| info.table(4)),
			variants,
			unit,
		}
	}

	/// Looks `glyph` up in a coverage-indexed `MathValueRecord` list
	/// (`MathItalicsCorrectionInfo`, `MathTopAccentAttachment`).
	fn value_record(&self, table: Option<Data>, glyph: u16) -> Option<f32> {
		let table = table?;
		let index = table.table(0)?.coverage(glyph)?;
		if index >= usize::from(table.u16(2)?) {
			return None;
		}
		Some(f32::from(table.i16(4 + index * 4)?) * self.unit)
	}

	/// Italic correction of `glyph`, em (0 when absent).
	pub fn italic(&self, glyph: u16) -> f32 {
		self.value_record(self.italics, glyph).unwrap_or(0.0)
	}

	/// Horizontal top accent attachment of `glyph`, em.
	pub fn top_accent(&self, glyph: u16) -> Option<f32> {
		self.value_record(self.top_accents, glyph)
	}

	/// Whether `glyph` is an extended shape (a large variant or assembly
	/// part), which scripts treat as a box rather than a character.
	pub fn is_extended(&self, glyph: u16) -> bool {
		self
			.extended_shapes
			.and_then(|coverage| coverage.coverage(glyph))
			.is_some()
	}

	/// Construction of `glyph` from the vertical or horizontal list, given
	/// the offsets of that list's coverage and count fields.
	fn construction(&self, glyph: u16, coverage_at: usize, count_at: usize) -> Option<Construction> {
		let variants = self.variants?;
		let index = variants.table(coverage_at)?.coverage(glyph)?;
		let vertical_count = usize::from(variants.u16(6)?);
		let count = usize::from(variants.u16(count_at)?);
		if index >= count {
			return None;
		}
		let base = if count_at == 6 {
			10
		} else {
			10 + vertical_count * 2
		};
		Some(Construction { data: variants.table(base + index * 2)?, unit: self.unit })
	}

	/// How `glyph` grows vertically (delimiters, radicals, large operators).
	pub fn vertical(&self, glyph: u16) -> Option<Construction> {
		self.construction(glyph, 2, 6)
	}

	/// How `glyph` grows horizontally (wide accents, arrows, braces).
	pub fn horizontal(&self, glyph: u16) -> Option<Construction> {
		self.construction(glyph, 4, 8)
	}
}

/// A `MathGlyphConstruction`: size variants in increasing size and an
/// optional assembly for larger sizes.
#[derive(Clone, Copy)]
pub struct Construction {
	data: Data,
	unit: f32,
}

impl Construction {
	/// Size variants as (glyph, size along the stretch direction in em),
	/// smallest first.
	pub fn variants(self) -> impl Iterator<Item = (u16, f32)> {
		let count = usize::from(self.data.u16(2).unwrap_or(0));
		(0..count).map_while(move |i| {
			let record = 4 + i * 4;
			Some((self.data.u16(record)?, f32::from(self.data.u16(record + 2)?) * self.unit))
		})
	}

	/// The glyph assembly for sizes beyond the variants.
	pub fn assembly(self) -> Option<Assembly> {
		Some(Assembly { data: self.data.table(0)?, unit: self.unit })
	}
}

/// A `GlyphAssembly`: parts listed bottom-to-top or left-to-right.
#[derive(Clone, Copy)]
pub struct Assembly {
	data: Data,
	unit: f32,
}

/// One part of an [`Assembly`], lengths in em.
#[derive(Clone, Copy, Debug)]
pub struct Part {
	/// The part's glyph.
	pub glyph:    u16,
	/// Connector length at the start (bottom / left).
	pub start:    f32,
	/// Connector length at the end (top / right).
	pub end:      f32,
	/// Full advance along the stretch direction.
	pub advance:  f32,
	/// Repeats as often as needed.
	pub extender: bool,
}

impl Assembly {
	/// The parts in stacking order.
	pub fn parts(self) -> impl Iterator<Item = Part> {
		let count = usize::from(self.data.u16(4).unwrap_or(0));
		(0..count).map_while(move |i| {
			let record = 6 + i * 10;
			let length = |at: usize| self.data.u16(record + at).map(|v| f32::from(v) * self.unit);
			Some(Part {
				glyph:    self.data.u16(record)?,
				start:    length(2)?,
				end:      length(4)?,
				advance:  length(6)?,
				extender: self.data.u16(record + 8)? & 1 != 0,
			})
		})
	}
}
