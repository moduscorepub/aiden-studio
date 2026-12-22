//! The portable canvas file (`.stx` format 3) and opening older ones.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::ExportError;
use crate::{
	doc::Doc,
	model::{CodecError, FORMAT as SNAPSHOT_FORMAT, Ids, Snapshot, sanitize, stx},
};

/// The portable file's extension (without the dot).
pub const EXTENSION: &str = "stx";
/// The `aiden` version [`file`] writes.
pub const FORMAT: u64 = 3;

/// A format 3 file, as written.
#[derive(Serialize)]
struct Out<'a> {
	aiden:  u64,
	snapshot: &'a Snapshot,
}

/// A format 3 file, as read.
#[derive(Deserialize)]
struct In {
	snapshot: Snapshot,
}

/// What [`open`] looks at first to tell the formats apart; everything else
/// is skipped unread.
#[derive(Deserialize)]
struct Probe {
	#[serde(default)]
	aiden: Option<Value>,
	#[serde(default)]
	format:  Option<Value>,
}

/// The whole document as a portable `.stx` file:
/// `{"aiden": 3, "snapshot": …}`, its pictures inline (base64).
#[must_use]
pub fn file(doc: &Doc) -> Vec<u8> {
	let _span = tracing::debug_span!("export_file").entered();
	let snapshot = doc.snapshot();
	serde_json::to_vec(&Out { aiden: FORMAT, snapshot: &snapshot })
		.expect("snapshots always serialize")
}

/// Reads a canvas file as a snapshot.
///
/// It reads a format 3 [`file`], a bare snapshot (a store's `canvas.json`
/// with its assets inline), or anything older [`stx::import`] reads (the
/// format 2 envelope, the earlier engines' bare snapshots and record tables),
/// whose shapes get fresh ids from `ids`.
///
/// # Errors
/// [`ExportError::Version`] for a file from a newer Aiden,
/// [`ExportError::Codec`] for a format 3 file or bare snapshot that does
/// not decode, [`ExportError::Import`] for anything else that is not a
/// canvas.
pub fn open(bytes: &[u8], ids: &mut Ids) -> Result<Snapshot, ExportError> {
	let _span = tracing::debug_span!("open_file", bytes = bytes.len()).entered();
	// Not an object (or not JSON): the importer says why.
	let Ok(probe) = serde_json::from_slice::<Probe>(bytes) else {
		return Ok(stx::import(bytes, ids)?);
	};
	match probe.aiden.as_ref().map(Value::as_u64) {
		Some(Some(FORMAT)) => {
			let mut file: In = serde_json::from_slice(bytes).map_err(CodecError::from)?;
			if file.snapshot.format > SNAPSHOT_FORMAT {
				return Err(CodecError::Format(file.snapshot.format).into());
			}
			sanitize::shapes(&mut file.snapshot.shapes);
			Ok(file.snapshot)
		},
		Some(Some(v)) if v > FORMAT => Err(ExportError::Version(v)),
		None if probe.format.is_some() => Ok(Snapshot::from_json(bytes)?),
		_ => Ok(stx::import(bytes, ids)?),
	}
}
