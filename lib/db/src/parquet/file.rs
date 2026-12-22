//! A Parquet file as a [`Table`]: its footer (and page index when it has
//! one) read at open, row groups as chunks, footer and page statistics
//! where the column order makes them bound SQLite's values, and columns
//! decoded by `parquet`'s Arrow reader, skipping pages through the offset
//! index.

use std::{
	ops::Range,
	path::{Path, PathBuf},
	sync::Arc,
};

use arrow_array::{ArrayRef, BooleanArray};
use arrow_schema::{DataType, Field, FieldRef, Fields, Schema};
use parquet::{
	arrow::{
		ProjectionMask,
		arrow_reader::{
			ArrowReaderMetadata, ArrowReaderOptions, ParquetRecordBatchReaderBuilder, RowSelection,
			statistics::StatisticsConverter,
		},
	},
	basic::{ColumnOrder, SortOrder, Type as PhysicalType},
	errors::ParquetError,
	file::metadata::{PageIndexPolicy, ParquetMetaData},
};

use crate::table::{Batches, Error, Statistics, Table, input::Input};

/// An open Parquet file.
#[derive(Debug)]
pub struct File {
	path:   PathBuf,
	input:  Input,
	/// The footer (with the page index when the file has one) and the
	/// Arrow schema the reader decodes into.
	meta:   ArrowReaderMetadata,
	/// Each row group's rows.
	chunks: Vec<Range<u64>>,
	/// Per top-level field: its leaf column, when it is one primitive value
	/// whose statistics describe it.
	leaves: Vec<Option<usize>>,
}

impl File {
	/// Reads the footer and page index of the file at `path`.
	///
	/// # Errors
	///
	/// The file can't be opened, or its footer isn't a Parquet footer (or
	/// is encrypted or corrupt).
	pub fn open(path: &Path) -> Result<Self, Error> {
		let _span = tracing::debug_span!("parquet_open", path = %path.display()).entered();
		let input =
			Input::open(path).map_err(|source| Error::Io { path: path.to_owned(), source })?;
		let indexed = ArrowReaderOptions::new().with_page_index_policy(PageIndexPolicy::Optional);
		let meta = match ArrowReaderMetadata::load(&input, indexed) {
			Ok(meta) => meta,
			Err(error) => {
				tracing::debug!(%error, "unreadable page index; reading without it");
				ArrowReaderMetadata::load(&input, ArrowReaderOptions::new())
					.map_err(|e| failed(path, e))?
			},
		};
		let meta = with_views(meta);
		let metadata = meta.metadata();
		let mut chunks = Vec::with_capacity(metadata.num_row_groups());
		let mut row = 0;
		for group in metadata.row_groups() {
			let end = row + group.num_rows().max(0) as u64;
			chunks.push(row..end);
			row = end;
		}
		let leaves = single_leaves(metadata)
			.into_iter()
			.zip(meta.schema().fields())
			.map(|(leaf, field)| leaf.filter(|_| !field.data_type().is_nested()))
			.collect();
		Ok(Self { path: path.to_owned(), input, meta, chunks, leaves })
	}

	/// The footer.
	pub fn metadata(&self) -> &Arc<ParquetMetaData> {
		self.meta.metadata()
	}

	/// Field `column`'s leaf column, when it is one primitive value.
	pub fn leaf(&self, column: usize) -> Option<usize> {
		self.leaves.get(column).copied().flatten()
	}

	/// The row groups `rows` touches and the selection of `rows` within
	/// them, as the reader takes them.
	fn selection(&self, rows: &[Range<u64>]) -> (Vec<usize>, RowSelection) {
		let mut groups = Vec::new();
		let mut picked = Vec::new();
		// Rows of the groups taken so far: where the next group starts in
		// the reader's numbering.
		let mut base = 0_u64;
		let mut group = 0;
		for range in rows {
			let mut start = range.start;
			while start < range.end {
				while self.chunks[group].end <= start {
					group += 1;
				}
				let Range { start: group_start, end: group_end } = self.chunks[group];
				if groups.last() != Some(&group) {
					groups.push(group);
					base += group_end - group_start;
				}
				// The group's first row in the reader's numbering.
				let first = base - (group_end - group_start);
				let end = range.end.min(group_end);
				picked
					.push((first + start - group_start) as usize..(first + end - group_start) as usize);
				start = end;
			}
		}
		(groups, RowSelection::from_consecutive_ranges(picked.into_iter(), base as usize))
	}

	/// A statistics reader for `leaf`, field `column`.
	fn converter(&self, column: usize, leaf: usize) -> Option<StatisticsConverter<'_>> {
		let metadata = self.metadata();
		let schema = metadata.file_metadata().schema_descr();
		let converter = StatisticsConverter::from_column_index(leaf, &self.fields()[column], schema)
			.inspect_err(|error| tracing::debug!(%error, column, "no statistics"))
			.ok()?;
		Some(
			converter
				.with_missing_null_counts_as_zero(false)
				.with_column_orders(metadata.file_metadata().column_orders().map(Vec::as_slice)),
		)
	}
}

impl Table for File {
	fn path(&self) -> &Path {
		&self.path
	}

	fn fields(&self) -> &Fields {
		self.meta.schema().fields()
	}

	fn chunks(&self) -> &[Range<u64>] {
		&self.chunks
	}

	fn statistics(&self, column: usize) -> Option<Statistics> {
		let leaf = self.leaf(column)?;
		let converter = self.converter(column, leaf)?;
		let metadata = self.metadata();
		let groups = metadata.row_groups();
		let mins = converter.row_group_mins(groups).ok()?;
		let maxes = converter.row_group_maxes(groups).ok()?;
		let nulls = converter.row_group_null_counts(groups).ok();
		// Bounds only where the order they were taken in is SQLite's.
		let trusted = trusted_order(metadata, leaf, false);
		let unusable = groups
			.iter()
			.map(|group| {
				let deprecated = group
					.column(leaf)
					.statistics()
					.is_some_and(|s| s.is_min_max_deprecated());
				Some(!trusted || (deprecated && !trusted_order(metadata, leaf, true)))
			})
			.collect::<BooleanArray>();
		Some(Statistics { mins: nullif(&mins, &unusable)?, maxes: nullif(&maxes, &unusable)?, nulls })
	}

	fn pages(&self, column: usize, chunk: usize) -> Option<(Vec<Range<u64>>, Statistics)> {
		let leaf = self.leaf(column)?;
		let index = self.metadata().page_index()?;
		let locations = index.offset_index(chunk, leaf)?.page_locations();
		let converter = self.converter(column, leaf)?;
		let picked = [chunk];
		let mins = converter.data_page_mins(index.as_ref(), &picked).ok()?;
		let maxes = converter.data_page_maxes(index.as_ref(), &picked).ok()?;
		let nulls = converter
			.data_page_null_counts(index.as_ref(), &picked)
			.ok();
		if mins.len() != locations.len() {
			return None;
		}
		let rows = &self.chunks[chunk];
		let firsts = locations
			.iter()
			.map(|l| rows.start + l.first_row_index.max(0) as u64)
			.collect::<Vec<_>>();
		let ranges = firsts
			.iter()
			.zip(firsts.iter().skip(1).chain(std::iter::once(&rows.end)))
			.map(|(&first, &end)| first..end)
			.collect();
		let unusable =
			BooleanArray::from(vec![!trusted_order(self.metadata(), leaf, false); mins.len()]);
		let statistics =
			Statistics { mins: nullif(&mins, &unusable)?, maxes: nullif(&maxes, &unusable)?, nulls };
		Some((ranges, statistics))
	}

	fn size(&self, column: usize) -> u64 {
		column_bytes(self.metadata(), column)
	}

	fn read(&self, column: usize, rows: &[Range<u64>], batch: usize) -> Result<Batches, Error> {
		let (groups, selection) = self.selection(rows);
		let schema = self.metadata().file_metadata().schema_descr();
		let reader =
			ParquetRecordBatchReaderBuilder::new_with_metadata(self.input.clone(), self.meta.clone())
				.with_projection(ProjectionMask::roots(schema, [column]))
				.with_row_groups(groups)
				.with_row_selection(selection)
				.with_batch_size(batch)
				.build()
				.map_err(|e| failed(&self.path, e))?;
		let path = self.path.clone();
		Ok(Box::new(reader.map(move |batch| {
			batch
				.map(|batch| Arc::clone(batch.column(0)))
				.map_err(|source| Error::Arrow { path: path.clone(), source })
		})))
	}
}

/// What a `parquet` failure on `path` is to a table.
fn failed(path: &Path, source: ParquetError) -> Error {
	Error::Format { path: path.to_owned(), format: "Parquet", source: Box::new(source) }
}

/// `array` with the entries `unusable` marks as `NULL` (unknown).
fn nullif(array: &ArrayRef, unusable: &BooleanArray) -> Option<ArrayRef> {
	arrow_select::nullif::nullif(array.as_ref(), unusable).ok()
}

/// The metadata with string and binary fields read as views, which decode
/// without copying values out of their pages; as it was when the reader
/// can't.
fn with_views(meta: ArrowReaderMetadata) -> ArrowReaderMetadata {
	let viewed = |field: &FieldRef| -> FieldRef {
		let data_type = match field.data_type() {
			DataType::Utf8 | DataType::LargeUtf8 => DataType::Utf8View,
			DataType::Binary | DataType::LargeBinary => DataType::BinaryView,
			_ => return Arc::clone(field),
		};
		Arc::new(Field::clone(field).with_data_type(data_type))
	};
	let schema = meta.schema();
	let fields = schema.fields().iter().map(viewed).collect::<Vec<_>>();
	if fields
		.iter()
		.zip(schema.fields())
		.all(|(a, b)| Arc::ptr_eq(a, b))
	{
		return meta;
	}
	let schema = Arc::new(Schema::new_with_metadata(fields, schema.metadata().clone()));
	let options = ArrowReaderOptions::new().with_schema(schema);
	match ArrowReaderMetadata::try_new(Arc::clone(meta.metadata()), options) {
		Ok(viewed) => viewed,
		Err(error) => {
			tracing::debug!(%error, "string views refused; decoding plain strings");
			meta
		},
	}
}

/// For each top-level field, its leaf column when it has exactly one.
fn single_leaves(metadata: &ParquetMetaData) -> Vec<Option<usize>> {
	let schema = metadata.file_metadata().schema_descr();
	let mut leaves = vec![None; schema.root_schema().get_fields().len()];
	let mut counts = vec![0_usize; leaves.len()];
	for leaf in 0..schema.num_columns() {
		let root = schema.get_column_root_idx(leaf);
		counts[root] += 1;
		leaves[root] = Some(leaf);
	}
	leaves
		.into_iter()
		.zip(counts)
		.map(|(leaf, count)| leaf.filter(|_| count == 1))
		.collect()
}

/// The decoded size of top-level field `root` over every row group.
fn column_bytes(metadata: &ParquetMetaData, root: usize) -> u64 {
	let schema = metadata.file_metadata().schema_descr();
	let leaves = (0..schema.num_columns())
		.filter(|&leaf| schema.get_column_root_idx(leaf) == root)
		.collect::<Vec<_>>();
	metadata
		.row_groups()
		.iter()
		.flat_map(|group| {
			leaves
				.iter()
				.map(move |&leaf| group.column(leaf).uncompressed_size())
		})
		.map(|size| size.max(0) as u64)
		.sum()
}

/// Whether min/max statistics of leaf `leaf` can bound SQLite's values:
/// the file says which order they follow and it is the type's own, or
/// (files from before column orders) the type compares signed, which is
/// what those writers did. `deprecated`: the statistics are in the old
/// `min`/`max` fields, which also compared signed.
fn trusted_order(metadata: &ParquetMetaData, leaf: usize, deprecated: bool) -> bool {
	let descr = metadata.file_metadata().schema_descr().column(leaf);
	let natural = ColumnOrder::column_order_for_type(
		descr.logical_type_ref(),
		descr.converted_type(),
		descr.physical_type(),
	)
	.sort_order();
	let signed_number = matches!(
		descr.physical_type(),
		PhysicalType::BOOLEAN
			| PhysicalType::INT32
			| PhysicalType::INT64
			| PhysicalType::FLOAT
			| PhysicalType::DOUBLE
	) && matches!(natural, SortOrder::SIGNED | SortOrder::TOTAL_ORDER);
	match metadata.file_metadata().column_order(leaf) {
		ColumnOrder::UNDEFINED => signed_number,
		ColumnOrder::UNKNOWN => false,
		_ => !deprecated || signed_number,
	}
}
