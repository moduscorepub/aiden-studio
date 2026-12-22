//! Record sets, the changes between them and their JSON forms.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{Asset, AssetId, Id, Meta, Shape};

/// The snapshot format [`Snapshot::to_json`] writes. Readers refuse newer
/// formats rather than drop what they do not know.
pub const FORMAT: u32 = 2;

/// One record write.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(clippy::large_enum_variant, reason = "ops are mostly puts; boxing every shape costs more")]
pub enum Op {
	/// Create or replace a shape.
	Put(Shape),
	/// Remove a shape (nothing when it is absent). Removing a group does not
	/// remove its children: a change that deletes a group removes them too.
	Remove(Id),
	/// Create or replace an asset.
	PutAsset(Asset),
	/// Remove an asset.
	RemoveAsset(AssetId),
	/// Replace the document settings.
	Meta(Meta),
}

/// An ordered batch of record writes: one edit, one undo step, one unit of
/// sync.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
	/// The writes, applied in order.
	pub ops: Vec<Op>,
}

impl From<Op> for Change {
	fn from(op: Op) -> Self {
		Self { ops: vec![op] }
	}
}

impl Change {
	/// Whether the change writes nothing.
	#[must_use]
	pub const fn is_empty(&self) -> bool {
		self.ops.is_empty()
	}

	/// The change as JSON (the sync wire form).
	#[must_use]
	pub fn to_json(&self) -> Vec<u8> {
		serde_json::to_vec(self).expect("changes always serialize")
	}

	/// A change from [`Change::to_json`]'s bytes, its shapes
	/// [sanitized](super::sanitize).
	///
	/// # Errors
	/// [`CodecError::Json`] when the bytes are not a change.
	pub fn from_json(bytes: &[u8]) -> Result<Self, CodecError> {
		let mut change: Self = serde_json::from_slice(bytes)?;
		for op in &mut change.ops {
			if let Op::Put(shape) = op {
				super::sanitize::shape(shape);
			}
		}
		Ok(change)
	}
}

/// A whole document: what a canvas file and a first sync hold.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
	/// [`FORMAT`] when written.
	pub format: u32,
	/// Settings.
	#[serde(default)]
	pub meta:   Meta,
	/// Every shape, sorted by id.
	#[serde(default)]
	pub shapes: Vec<Shape>,
	/// Every asset, sorted by id.
	#[serde(default)]
	pub assets: Vec<Asset>,
}

impl Snapshot {
	/// The snapshot as JSON.
	#[must_use]
	pub fn to_json(&self) -> Vec<u8> {
		serde_json::to_vec(self).expect("snapshots always serialize")
	}

	/// A snapshot from [`Snapshot::to_json`]'s bytes, its shapes
	/// [sanitized](super::sanitize).
	///
	/// # Errors
	/// [`CodecError::Json`] when the bytes are not a snapshot,
	/// [`CodecError::Format`] when a newer Aiden wrote them.
	pub fn from_json(bytes: &[u8]) -> Result<Self, CodecError> {
		let mut snapshot: Self = serde_json::from_slice(bytes)?;
		if snapshot.format > FORMAT {
			return Err(CodecError::Format(snapshot.format));
		}
		super::sanitize::shapes(&mut snapshot.shapes);
		Ok(snapshot)
	}
}

/// Why bytes did not decode.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
	/// Not JSON of the expected shape.
	#[error("{}", aiden_i18n::tr!("error.codec", error = _0.to_string()))]
	Json(#[from] serde_json::Error),
	/// Written in a newer format than this build reads.
	#[error("{}", aiden_i18n::tr!("error.codec_version", version = *_0, format = FORMAT))]
	Format(u32),
}

/// A document's records, with nothing derived.
///
/// What a host keeps to sequence and persist changes; [`crate::doc::Doc`]
/// wraps one with the indexes the editor and renderer need.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Records {
	shapes: HashMap<Id, Shape>,
	assets: HashMap<AssetId, Asset>,
	meta:   Meta,
}

impl Records {
	/// Shape `id`.
	#[must_use]
	pub fn shape(&self, id: Id) -> Option<&Shape> {
		self.shapes.get(&id)
	}

	/// Every shape, in no order.
	pub fn shapes(&self) -> impl ExactSizeIterator<Item = &Shape> {
		self.shapes.values()
	}

	/// Asset `id`.
	#[must_use]
	pub fn asset(&self, id: AssetId) -> Option<&Asset> {
		self.assets.get(&id)
	}

	/// Every asset, in no order.
	pub fn assets(&self) -> impl ExactSizeIterator<Item = &Asset> {
		self.assets.values()
	}

	/// The settings.
	#[must_use]
	pub const fn meta(&self) -> &Meta {
		&self.meta
	}

	/// Applies `change` in order and returns the change that undoes it.
	pub fn apply(&mut self, change: &Change) -> Change {
		let mut undo = Vec::with_capacity(change.ops.len());
		for op in &change.ops {
			let inverse = match op {
				Op::Put(shape) => Some(match self.shapes.insert(shape.id, shape.clone()) {
					Some(old) => Op::Put(old),
					None => Op::Remove(shape.id),
				}),
				Op::Remove(id) => self.shapes.remove(id).map(Op::Put),
				Op::PutAsset(asset) => Some(match self.assets.insert(asset.id, asset.clone()) {
					Some(old) => Op::PutAsset(old),
					None => Op::RemoveAsset(asset.id),
				}),
				Op::RemoveAsset(id) => self.assets.remove(id).map(Op::PutAsset),
				Op::Meta(meta) => Some(Op::Meta(std::mem::replace(&mut self.meta, *meta))),
			};
			undo.extend(inverse);
		}
		undo.reverse();
		Change { ops: undo }
	}

	/// The records as a snapshot (shapes and assets sorted by id).
	#[must_use]
	pub fn to_snapshot(&self) -> Snapshot {
		let mut shapes: Vec<Shape> = self.shapes.values().cloned().collect();
		shapes.sort_unstable_by_key(|s| s.id);
		let mut assets: Vec<Asset> = self.assets.values().cloned().collect();
		assets.sort_unstable_by_key(|a| a.id);
		Snapshot { format: FORMAT, meta: self.meta, shapes, assets }
	}
}

impl From<Snapshot> for Records {
	fn from(snapshot: Snapshot) -> Self {
		Self {
			shapes: snapshot.shapes.into_iter().map(|s| (s.id, s)).collect(),
			assets: snapshot.assets.into_iter().map(|a| (a.id, a)).collect(),
			meta:   snapshot.meta,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::model::{Ids, Kind, Look, ZIndex};

	fn group(ids: &mut Ids) -> Shape {
		Shape::new(ids.mint(), ZIndex::first(), Kind::Group)
	}

	#[test]
	fn undo_restores_every_kind_of_write() {
		let mut ids = Ids::new(9);
		let (a, b) = (group(&mut ids), group(&mut ids));
		let mut records = Records::default();
		records.apply(&Change::from(Op::Put(a.clone())));
		let before = records.clone();

		let mut moved = a.clone();
		moved.x = 40.0;
		let change = Change {
			ops: vec![
				Op::Put(moved),
				Op::Put(b.clone()),
				Op::Remove(a.id),
				Op::Remove(Id(1)),
				Op::Meta(Meta { look: Look::Sketch, ..Meta::default() }),
			],
		};
		let undo = records.apply(&change);
		assert!(records.shape(a.id).is_none());
		assert_eq!(records.shape(b.id), Some(&b));
		assert_eq!(records.meta().look, Look::Sketch);

		let redo = records.apply(&undo);
		assert_eq!(records, before);
		records.apply(&redo);
		assert!(records.shape(a.id).is_none() && records.shape(b.id).is_some());
	}

	#[test]
	fn snapshots_round_trip_and_refuse_newer_formats() {
		let mut ids = Ids::new(4);
		let mut records = Records::default();
		records.apply(&Change { ops: vec![Op::Put(group(&mut ids)), Op::Put(group(&mut ids))] });
		let snapshot = records.to_snapshot();
		let back = Snapshot::from_json(&snapshot.to_json()).unwrap();
		assert_eq!(Records::from(back), records);

		let newer = format!(r#"{{"format": {}, "shapes": []}}"#, FORMAT + 1);
		assert!(matches!(
			Snapshot::from_json(newer.as_bytes()),
			Err(CodecError::Format(f)) if f == FORMAT + 1
		));
	}
}
