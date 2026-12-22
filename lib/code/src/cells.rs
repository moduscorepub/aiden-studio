//! Column arithmetic on the cell grid: every grapheme cluster of a line
//! covers a whole number of cells, so x ↔ byte conversions are arithmetic,
//! never shaping.
//!
//! - A cluster covers its xutf width, kitty's: that of its first character (CJK
//!   and emoji: 2, combining marks join their base, zero-width format
//!   characters: 0), resized only by a variation selector or Thai/Lao AM.
//! - A tab advances to the next multiple of the tab width, measured from the
//!   line's start (its logical column), so a tab keeps its width on a wrapped
//!   continuation row.
//! - Control characters (C0 and DEL) cover one cell and draw as their Unicode
//!   control pictures (`␀`…`␡`); C1 controls draw as `�`.
//!
//! Lines longer than [`limits::COLUMN_INDEX_BYTES`] keep a [`ColumnIndex`]:
//! (byte, column) checkpoints every [`limits::COLUMN_STEP`] columns, so
//! locating column 500,000 of a 5 MB minified line starts at the nearest
//! checkpoint instead of column 0.

use xutf::StrGraphemeIndices;

use crate::limits;

/// The grapheme clusters of a line with their byte offsets.
pub struct Clusters<'a> {
	/// The starting boundary's byte in the line.
	at:    usize,
	/// The clusters from the starting boundary on.
	inner: StrGraphemeIndices<'a>,
}

impl<'a> Clusters<'a> {
	/// The clusters of `s` from byte `at` (a cluster boundary).
	pub fn from(s: &'a str, at: usize) -> Self {
		Self { at, inner: xutf::grapheme_indices_str(&s[at..]) }
	}
}

impl<'a> Iterator for Clusters<'a> {
	type Item = (usize, &'a str);

	fn next(&mut self) -> Option<Self::Item> {
		let (offset, cluster) = self.inner.next()?;
		Some((self.at + offset, cluster))
	}
}

/// Cells a (non-tab) cluster covers.
pub fn width(cluster: &str) -> u32 {
	let Some(c) = cluster.chars().next() else {
		return 0;
	};
	if control_picture(c).is_some() {
		return 1;
	}
	if cluster.len() == 1 {
		return 1;
	}
	xutf::width_str(cluster) as u32
}

/// Cells `cluster` covers at logical column `col` with tab stops every
/// `tab` cells.
pub fn advance(cluster: &str, col: u32, tab: u32) -> u32 {
	if cluster == "\t" {
		let tab = tab.max(1);
		tab - col % tab
	} else {
		width(cluster)
	}
}

/// The picture a control character draws as (`None`: not a control).
pub const fn control_picture(c: char) -> Option<char> {
	match c as u32 {
		// Tab is whitespace, not a picture.
		0x09 => None,
		n @ 0x00..=0x1f => char::from_u32(0x2400 + n),
		0x7f => Some('\u{2421}'),
		0x80..=0x9f => Some('\u{fffd}'),
		_ => None,
	}
}

/// Whether a cluster is whitespace (drawn as `·`/`→` according to the
/// whitespace rendering mode).
pub fn is_blank(cluster: &str) -> bool {
	cluster == " " || cluster == "\t"
}

/// Whether ASCII byte `b` can participate in a programming font ligature
/// (e.g. `->`, `=>`, `!=`, `===`, `<=`, `>=`, `::`, `&&`, `||`, `..=`).
#[inline]
#[must_use]
pub const fn is_ligature_byte(b: u8) -> bool {
	matches!(
		b,
		b'!'
			| b'#'
			| b'$'
			| b'%'
			| b'&'
			| b'*'
			| b'+'
			| b'-'
			| b'.'
			| b'/'
			| b':'
			| b';'
			| b'<'
			| b'='
			| b'>'
			| b'?'
			| b'@'
			| b'\\'
			| b'^'
			| b'|'
			| b'~'
	)
}

/// Fast-path check for programming ligature candidates in `text`.
///
/// Returns `true` only when `text` contains at least one run of 2 or more
/// consecutive ligature-candidate ASCII bytes. Rows without any candidate run
/// stay on the O(1) per-cluster cell grid path.
#[inline]
#[must_use]
pub fn has_ligature_candidate(text: &str) -> bool {
	let mut prev = false;
	for &b in text.as_bytes() {
		let cur = is_ligature_byte(b);
		if cur && prev {
			return true;
		}
		prev = cur;
	}
	false
}

/// Finds all maximal runs `(start_byte, end_byte)` of length `2..=max_len`
/// consisting of consecutive [`is_ligature_byte`] ASCII bytes in `text`.
#[must_use]
pub fn ligature_runs(text: &str, max_len: usize) -> Vec<(usize, usize)> {
	let bytes = text.as_bytes();
	let max_len = max_len.max(2);
	let mut out = Vec::new();
	let mut i = 0;
	while i < bytes.len() {
		if !is_ligature_byte(bytes[i]) {
			i += 1;
			continue;
		}
		let start = i;
		while i < bytes.len() && is_ligature_byte(bytes[i]) {
			i += 1;
		}
		let len = i - start;
		if len >= 2 {
			// Split very long punctuation runs (e.g. `========`) into bounded
			// chunks so the cluster cache never grows unboundedly.
			let mut pos = start;
			while pos + 2 <= i {
				let end = (pos + max_len).min(i);
				out.push((pos, end));
				pos = end;
			}
		}
	}
	out
}

/// Logical column of byte `byte` of `line` (snapped down to its cluster),
/// walking from `(from_byte, from_col)` (a cluster boundary before it).
pub fn col_from(line: &str, from: (usize, u32), byte: usize, tab: u32) -> u32 {
	let mut col = from.1;
	for (at, cluster) in Clusters::from(line, from.0) {
		if at + cluster.len() > byte {
			break;
		}
		col += advance(cluster, col, tab);
	}
	col
}

/// The cluster boundary of `line` nearest to logical column `x`, as byte and
/// column.
///
/// `x` is in fractional cells; the walk starts from `(from_byte, from_col)`.
/// Past the end: the end. A point inside a wide cluster or a tab snaps to the
/// nearer edge.
pub fn byte_from(line: &str, from: (usize, u32), x: f64, tab: u32) -> (usize, u32) {
	let mut col = from.1;
	if x <= f64::from(col) {
		return from;
	}
	for (at, cluster) in Clusters::from(line, from.0) {
		let w = advance(cluster, col, tab);
		let next = col + w;
		if x < f64::from(next) {
			let mid = f64::from(col) + f64::from(w) / 2.0;
			return if x < mid || w == 0 {
				(at, col)
			} else {
				(at + cluster.len(), next)
			};
		}
		col = next;
	}
	(line.len(), col)
}

/// The cluster covering logical column `col` (or starting at it) of `line`,
/// walking from `from`: its byte and starting column; the end past it.
pub fn cluster_at(line: &str, from: (usize, u32), col: u32, tab: u32) -> (usize, u32) {
	let mut c = from.1;
	for (at, cluster) in Clusters::from(line, from.0) {
		let next = c + advance(cluster, c, tab);
		if next > col {
			return (at, c);
		}
		c = next;
	}
	(line.len(), c)
}

/// Logical columns `line` covers.
pub fn line_cols(line: &str, tab: u32) -> u32 {
	col_from(line, (0, 0), line.len(), tab)
}

/// Checkpoints `(byte, column)` of one long line, every
/// [`limits::COLUMN_STEP`] columns (see the module docs).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColumnIndex {
	/// Cluster boundaries at or just past each multiple of the step, in
	/// order; the first is `(0, 0)`.
	points: Vec<(u32, u32)>,
	/// The line's width in columns.
	cols:   u32,
}

impl ColumnIndex {
	/// Indexes `line` with tab stops every `tab` cells.
	pub fn build(line: &str, tab: u32) -> Self {
		let mut points = vec![(0, 0)];
		let mut col = 0u32;
		let mut next = limits::COLUMN_STEP;
		for (at, cluster) in Clusters::from(line, 0) {
			if col >= next {
				points.push((at as u32, col));
				next = (col / limits::COLUMN_STEP + 1) * limits::COLUMN_STEP;
			}
			col += advance(cluster, col, tab);
		}
		Self { points, cols: col }
	}

	/// The line's width in columns.
	pub const fn cols(&self) -> u32 {
		self.cols
	}

	/// The last checkpoint at or before byte `byte`.
	pub fn before_byte(&self, byte: usize) -> (usize, u32) {
		let i = self.points.partition_point(|&(b, _)| b as usize <= byte);
		let (b, c) = self.points[i.saturating_sub(1)];
		(b as usize, c)
	}

	/// The last checkpoint at or before column `col` and the byte of the one
	/// after it (`None`: none follows): the cluster covering `col` lies
	/// between them.
	pub fn around_col(&self, col: u32) -> ((usize, u32), Option<usize>) {
		let i = self.points.partition_point(|&(_, c)| c <= col);
		let (b, c) = self.points[i.saturating_sub(1)];
		((b as usize, c), self.points.get(i).map(|&(b, _)| b as usize))
	}

	/// The last checkpoint at or before column `col`.
	pub fn before_col(&self, col: f64) -> (usize, u32) {
		let i = self.points.partition_point(|&(_, c)| f64::from(c) <= col);
		let (b, c) = self.points[i.saturating_sub(1)];
		(b as usize, c)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn clusters_keep_combining_marks_and_emoji_sequences_whole() {
		let s = "ae\u{301}🇨🇭👩‍💻x";
		let got: Vec<&str> = Clusters::from(s, 0).map(|(_, c)| c).collect();
		assert_eq!(got, ["a", "e\u{301}", "🇨🇭", "👩‍💻", "x"]);
		// Byte offsets tile the line.
		let mut end = 0;
		for (at, c) in Clusters::from(s, 0) {
			assert_eq!(at, end);
			end = at + c.len();
		}
		assert_eq!(end, s.len());
	}

	#[test]
	fn widths_of_wide_zero_width_and_control_clusters() {
		assert_eq!(width("a"), 1);
		assert_eq!(width("中"), 2);
		assert_eq!(width("👩‍💻"), 2);
		assert_eq!(width("e\u{301}"), 1);
		assert_eq!(width("\u{200b}"), 0);
		assert_eq!(width("\u{1}"), 1);
		assert_eq!(control_picture('\0'), Some('␀'));
		assert_eq!(control_picture('\u{7f}'), Some('␡'));
		assert_eq!(control_picture('\t'), None);
	}

	#[test]
	fn tabs_advance_to_the_next_stop_from_the_line_start() {
		// "a\tb": the tab covers columns 1..4.
		assert_eq!(col_from("a\tb", (0, 0), 2, 4), 4);
		assert_eq!(col_from("abcd\tb", (0, 0), 5, 4), 8);
		assert_eq!(line_cols("\t\t", 4), 8);
	}

	#[test]
	fn hit_testing_snaps_to_the_nearer_cluster_edge() {
		let s = "a中b";
		// Column 1.9 is inside 中 (1..3), nearer its start.
		assert_eq!(byte_from(s, (0, 0), 1.9, 4), (1, 1));
		assert_eq!(byte_from(s, (0, 0), 2.1, 4), (4, 3));
		assert_eq!(byte_from(s, (0, 0), 3.4, 4), (4, 3));
		assert_eq!(byte_from(s, (0, 0), 99.0, 4), (s.len(), 4));
		assert_eq!(byte_from(s, (0, 0), -3.0, 4), (0, 0));
		// A tab (1..4) splits at its middle.
		assert_eq!(byte_from("a\tb", (0, 0), 2.4, 4), (1, 1));
		assert_eq!(byte_from("a\tb", (0, 0), 2.6, 4), (2, 4));
		// A combining sequence is one caret stop.
		assert_eq!(byte_from("e\u{301}x", (0, 0), 0.8, 4), (3, 1));
	}

	#[test]
	fn cluster_at_finds_the_cell_owner() {
		assert_eq!(cluster_at("a中b", (0, 0), 2, 4), (1, 1));
		assert_eq!(cluster_at("a中b", (0, 0), 3, 4), (4, 3));
		assert_eq!(cluster_at("ab", (0, 0), 7, 4), (2, 2));
	}

	#[test]
	fn column_index_agrees_with_a_walk_from_the_start() {
		let line: String = "ab\t中x".repeat(9_000);
		let tab = 4;
		let index = ColumnIndex::build(&line, tab);
		assert_eq!(index.cols(), line_cols(&line, tab));
		for byte in [0, 1, 7, 4_095, 20_000, 55_551, line.len()] {
			let byte = line.floor_char_boundary(byte);
			let from = index.before_byte(byte);
			assert!(from.0 <= byte);
			assert_eq!(col_from(&line, from, byte, tab), col_from(&line, (0, 0), byte, tab));
		}
		for x in [0.0, 3.3, 4_096.0, 30_001.6, 60_000.0] {
			let from = index.before_col(x);
			assert_eq!(byte_from(&line, from, x, tab), byte_from(&line, (0, 0), x, tab), "{x}");
		}
	}

	#[test]
	fn ligature_fast_path_and_run_detection() {
		assert!(!has_ligature_candidate("let count = 1 + 2;"));
		assert!(!has_ligature_candidate("fn foo(x: i32)"));
		assert!(has_ligature_candidate("fn foo(x: i32) -> Result<()>"));
		assert!(has_ligature_candidate("if a !== b && c <= d || e >= f {}"));
		assert!(has_ligature_candidate("match x { 0..=10 => std::fmt::Result }"));

		let line = "a -> b => c === d && e != f :: g ..= h";
		let runs: Vec<&str> = ligature_runs(line, 6)
			.into_iter()
			.map(|(a, b)| &line[a..b])
			.collect();
		assert_eq!(runs, ["->", "=>", "===", "&&", "!=", "::", "..="]);
	}
}
