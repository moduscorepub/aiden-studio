//! Serde's `Path` encoding requires Unicode. The inspector and target
//! run on the same OS, so use serde's lossless native `OsStr` encoding.

#![expect(clippy::ref_option, reason = "serde's field serializer receives &Field")]

use std::{
	ffi::OsString,
	path::{Path, PathBuf},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub fn serialize<S: Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
	path.as_os_str().serialize(s)
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<PathBuf, D::Error> {
	OsString::deserialize(d).map(PathBuf::from)
}

pub mod optional {
	use super::*;

	pub fn serialize<S: Serializer>(path: &Option<PathBuf>, s: S) -> Result<S::Ok, S::Error> {
		path.as_deref().map(Path::as_os_str).serialize(s)
	}

	pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PathBuf>, D::Error> {
		Option::<OsString>::deserialize(d).map(|path| path.map(PathBuf::from))
	}
}

pub mod outcome {
	use super::*;

	pub fn serialize<S: Serializer>(
		outcome: &Option<Result<PathBuf, String>>,
		s: S,
	) -> Result<S::Ok, S::Error> {
		outcome
			.as_ref()
			.map(|result| result.as_ref().map(|path| path.as_os_str()))
			.serialize(s)
	}

	pub fn deserialize<'de, D: Deserializer<'de>>(
		d: D,
	) -> Result<Option<Result<PathBuf, String>>, D::Error> {
		Option::<Result<OsString, String>>::deserialize(d)
			.map(|outcome| outcome.map(|result| result.map(PathBuf::from)))
	}
}

#[cfg(all(test, desktop, unix))]
mod tests {
	use std::os::unix::ffi::OsStringExt as _;

	use super::*;
	use crate::{perf, recorder};

	fn roundtrip<T: Serialize + serde::de::DeserializeOwned>(value: T) -> T {
		let mut bytes = Vec::new();
		ciborium::into_writer(&value, &mut bytes).unwrap();
		ciborium::from_reader(bytes.as_slice()).unwrap()
	}

	#[test]
	fn traces_and_recorder_saves_preserve_non_unicode_filenames() {
		let path = PathBuf::from(OsString::from_vec(b"logs/\xff.trace".to_vec()));
		let trace = perf::Trace {
			recording: Some(path.clone()),
			saved:     Some(perf::Saved { path: path.clone(), events: 3, bytes: 42 }),
			error:     None,
		};
		assert_eq!(roundtrip(trace.clone()), trace);

		let recorder::Request::Save(received) = roundtrip(recorder::Request::Save(path.clone()))
		else {
			panic!("not a save request");
		};
		assert_eq!(received, path);
		let saved = Some(Ok(path));
		let model = recorder::Model { saved: saved.clone(), ..Default::default() };
		assert_eq!(roundtrip(model).saved, saved);
	}
}
