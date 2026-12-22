//! `ORDER BY` served from the file: the key columns alone are decoded (row
//! groups in parallel) and sorted, and the scan then gathers only the rows
//! its `LIMIT … OFFSET …` asks for. SQLite's own sort would read every
//! column of every row first.
//!
//! The order is kept ([`Sorted`]): paging through a sorted table sorts
//! once, and further only when a page lies beyond the rows sorted so far.

use std::sync::Arc;

use arrow_array::{
	Array, ArrayRef, PrimitiveArray, UInt32Array,
	cast::AsArray,
	types::{Float16Type, Float32Type, Float64Type},
};
use arrow_buffer::{BooleanBuffer, NullBuffer};
use arrow_ord::sort::{SortColumn, SortOptions, lexsort_to_indices, sort_to_indices};
use arrow_schema::DataType;
use rayon::prelude::*;
use aiden_thread::Qos;

use crate::table::{Error, cell::Order, source::Source};

/// Most bytes of key columns (decoded size, as the format estimates it) a
/// served sort takes in; larger sorts are SQLite's, which spills to disk.
const BUDGET: u64 = 512 << 20;

/// Fewest rows of the order a sort finds: decoding the keys costs the same
/// for any prefix, so the first sort covers more than a page of Browse
/// Data (whose pages are 50 000 rows by default). Larger prefixes cost
/// more than they save on string and multi-column keys.
const PREFIX: usize = 1 << 16;

/// An `ORDER BY` term on a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
	pub column:     usize,
	pub descending: bool,
}

/// The rows of a source in the order of `keys`: the first `order.len()`
/// rows of the full order (all of them once `order.len()` is the row
/// count).
#[derive(Debug)]
pub struct Sorted {
	keys:  Vec<Key>,
	order: Arc<UInt32Array>,
}

/// Whether the source can serve `keys` itself: every key's values sort in
/// Arrow as SQLite sorts what they become, and the keys fit the budget.
pub fn servable(source: &Source, keys: &[Key]) -> bool {
	let rows_fit = u32::try_from(source.rows()).is_ok();
	let bytes = keys
		.iter()
		.map(|k| source.table.size(k.column))
		.sum::<u64>();
	rows_fit
		&& bytes <= BUDGET
		&& keys.iter().all(|key| {
			let column = &source.columns[key.column];
			match column.kind.order {
				Order::Same => true,
				// Text dates sort as their values only within years
				// 0–9999: every chunk's statistics must show it.
				Order::Years => {
					!column.chunks.is_empty()
						&& column
							.chunks
							.iter()
							.all(|b| b.min.is_some() && b.max.is_some())
				},
				Order::None => false,
			}
		})
}

/// At least the first `needed` rows of `source` in the order of `keys`.
/// `interrupted` is asked between batches of chunks.
///
/// # Errors
///
/// A chunk fails to decode, or `interrupted` says to stop.
pub fn order(
	source: &Source,
	keys: &[Key],
	needed: usize,
	interrupted: &dyn Fn() -> bool,
) -> Result<Arc<UInt32Array>, Error> {
	let rows = source.rows() as usize;
	let needed = needed.min(rows);
	let mut cached = source.sorted.lock();
	let previous = match cached.as_ref() {
		Some(sorted) if sorted.keys == keys => {
			if sorted.order.len() >= needed {
				return Ok(Arc::clone(&sorted.order));
			}
			sorted.order.len()
		},
		_ => 0,
	};
	// Sorting further later costs a full decode again: grow fourfold.
	let limit = needed.max(PREFIX).max(previous.saturating_mul(4)).min(rows);
	let _span = tracing::debug_span!("table_sort", keys = keys.len(), rows, limit).entered();
	let columns = keys
		.iter()
		.map(|key| {
			let values = decode(source, key.column, interrupted)?;
			Ok(SortColumn {
				values,
				options: Some(SortOptions {
					descending:  key.descending,
					// SQLite sorts NULL below every value.
					nulls_first: !key.descending,
				}),
			})
		})
		.collect::<Result<Vec<_>, Error>>()?;
	let limit = (limit < rows).then_some(limit);
	let sorted = match columns.as_slice() {
		[one] => sort_to_indices(&one.values, one.options, limit),
		_ => lexsort_to_indices(&columns, limit),
	}
	.map_err(|e| source.arrow(e))?;
	let order = Arc::new(sorted);
	*cached = Some(Sorted { keys: keys.to_vec(), order: Arc::clone(&order) });
	Ok(order)
}

/// Every value of `column`, decoded a few chunks at a time in parallel,
/// NaN as `NULL` (SQLite has no NaN).
fn decode(
	source: &Source,
	column: usize,
	interrupted: &dyn Fn() -> bool,
) -> Result<ArrayRef, Error> {
	let pool = aiden_thread::pool(Qos::User);
	let chunks = source.chunks();
	let mut parts = Vec::with_capacity(chunks.len());
	for batch in chunks.chunks(pool.current_num_threads().max(1)) {
		if interrupted() {
			return Err(Error::Interrupted);
		}
		let decoded = pool.install(|| {
			batch
				.par_iter()
				.map(|rows| source.read(column, std::slice::from_ref(rows)))
				.collect::<Result<Vec<_>, Error>>()
		})?;
		parts.extend(decoded);
	}
	let values = match parts.len() {
		0 => arrow_array::new_empty_array(source.columns[column].field.data_type()),
		1 => parts.swap_remove(0),
		_ => {
			let parts = parts.iter().map(AsRef::as_ref).collect::<Vec<_>>();
			arrow_select::concat::concat(&parts).map_err(|e| source.arrow(e))?
		},
	};
	Ok(nan_as_null(values))
}

fn nan_as_null(values: ArrayRef) -> ArrayRef {
	fn mark<T: arrow_array::types::ArrowPrimitiveType>(
		array: &PrimitiveArray<T>,
		is_nan: impl Fn(T::Native) -> bool,
	) -> ArrayRef {
		let values = array.values();
		let valid =
			BooleanBuffer::collect_bool(array.len(), |i| array.is_valid(i) && !is_nan(values[i]));
		Arc::new(PrimitiveArray::<T>::new(values.clone(), Some(NullBuffer::new(valid))))
	}
	match values.data_type() {
		DataType::Float16 => mark(values.as_primitive::<Float16Type>(), |v| v.is_nan()),
		DataType::Float32 => mark(values.as_primitive::<Float32Type>(), f32::is_nan),
		DataType::Float64 => mark(values.as_primitive::<Float64Type>(), f64::is_nan),
		_ => values,
	}
}
