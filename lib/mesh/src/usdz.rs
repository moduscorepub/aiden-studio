//! USDZ packages (Pixar's USDZ file format specification): a ZIP archive of
//! USD layers and the assets they use, whose first file is the default
//! layer the stage opens.
//!
//! The layers inside compose through [`crate::usd::parse_stage`], which
//! names assets with the identifiers [`anchor`] builds and opens them with
//! [`Resolver::fetch`]: a package-relative path `pkg.usdz[inner/path.png]`
//! names an entry of a package, `[inner/path.png]` an entry of the package
//! being parsed, and packages nest (`a.usdz[b.usdz[c.png]]`). Relative paths
//! inside a package stay inside it unless they climb out of its root, which
//! reaches the files beside the package (fetched by the viewer through
//! [`Mesh::requires`] as usual). [`Resolver::embed`] then hands the package
//! textures to the viewer as encoded images.
//!
//! Readers need not care for the 64-byte alignment packages promise, and
//! deflated entries (tools ignoring the spec's "uncompressed") read too.

use std::{borrow::Cow, sync::Arc};

use aiden_archive::{
	Error as ArchiveError,
	zip::{Archive, Entry},
};
use aiden_hash::HashMap;

use crate::{Error, Files, Input, Lookup, MapSource, Mesh, Slot, resolve};

/// Deepest package nesting (`a.usdz[b.usdz[…]]`) followed: identifiers are
/// recursive, a hostile one must not exhaust the stack.
const MAX_NESTING: usize = 16;

/// Parses the USDZ package `bytes`: the stage of its default layer.
///
/// Errors with [`Error::Malformed`] when the archive is corrupt or its first
/// file is not a USD layer. A partial input whose archive is incomplete
/// gives an empty mesh.
pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Mesh, Error> {
	let archive = match Archive::open(bytes) {
		Ok(archive) => archive,
		Err(_) if input == Input::Partial => return Ok(Mesh::default()),
		Err(err) => return Err(err.into()),
	};
	let first = archive.first().ok_or_else(|| {
		Error::Malformed(aiden_i18n::tr!("error.the_usdz_package_holds_no_files").into_owned())
	})?;
	if !is_layer(&first.name) {
		return Err(Error::Malformed(aiden_i18n::tr!(
			"error.the_usdz_package_starts_with_not_a_usd",
			detail = &first.name
		)));
	}
	let root = archive.read(first)?;
	let id = format!("[{}]", first.name);
	let resolver = Resolver { files, package: Some(archive) };
	crate::usd::parse_stage(&root, &id, &resolver)
}

/// Opens the assets of a USD stage: files beside the model (through
/// [`Files`]) and the entries of USDZ packages, the model's own included.
pub struct Resolver<'a> {
	/// The files the viewer read beside the model.
	files:   &'a Files,
	/// The model itself when it is a package: `[entry]` names its entries.
	package: Option<Archive<'a>>,
}

/// What [`Resolver::fetch`] found for an identifier.
pub enum Asset<'a> {
	/// The asset's bytes.
	Found {
		/// The identifier its own relative paths [`anchor`] to: a package
		/// opens on its default layer (`pkg.usdz` → `pkg.usdz[scene.usdc]`).
		id:    String,
		/// The bytes.
		bytes: Cow<'a, [u8]>,
	},
	/// It cannot be read: draw without it.
	Absent,
	/// The viewer has not looked for this file yet: list it in
	/// [`Mesh::requires`].
	Unknown(String),
}

/// What an identifier names before packages open on their default layer.
enum Raw<'a> {
	/// The bytes.
	Found(Cow<'a, [u8]>),
	/// Unreadable.
	Absent,
	/// This file (relative to the model's folder) is not read yet.
	Unknown(String),
}

impl Raw<'_> {
	/// The same answer owning its bytes.
	fn into_owned(self) -> Raw<'static> {
		match self {
			Self::Found(bytes) => Raw::Found(Cow::Owned(bytes.into_owned())),
			Self::Absent => Raw::Absent,
			Self::Unknown(path) => Raw::Unknown(path),
		}
	}
}

impl<'a> Resolver<'a> {
	/// A resolver for a model that is not a package (`.usda`, `.usdc`): the
	/// files beside it only.
	pub const fn new(files: &'a Files) -> Self {
		Self { files, package: None }
	}

	/// The asset identifier `id` names (as [`anchor`] builds them); a USDZ
	/// package opens on its first file, the default layer.
	pub fn fetch(&self, id: &str) -> Asset<'a> {
		let mut bytes = match self.raw(id) {
			Raw::Found(bytes) => bytes,
			Raw::Absent => return Asset::Absent,
			Raw::Unknown(path) => return Asset::Unknown(path),
		};
		let mut id = id.to_owned();
		while is_package(leaf(&id)) || bytes.starts_with(b"PK\x03\x04") {
			if nesting(&id) >= MAX_NESTING {
				return Asset::Absent;
			}
			let Some((name, layer)) = default_layer(bytes) else {
				tracing::debug!(package = %id, "usdz package without a default layer");
				return Asset::Absent;
			};
			id = nest(&id, &name);
			bytes = layer;
		}
		Asset::Found { id, bytes }
	}

	/// Turns every texture of `mesh` naming a package entry into
	/// [`MapSource::Encoded`] with the entry's bytes (the first candidate
	/// found wins), listing packages not read yet in [`Mesh::requires`]; a
	/// map left without any candidate is dropped (counted as skipped).
	pub fn embed(&self, mesh: &mut Mesh) {
		let mut found: HashMap<String, Arc<[u8]>> = HashMap::default();
		let Mesh { materials, requires, stats, .. } = mesh;
		for material in materials {
			for slot in Slot::ALL {
				let entry = material.map_mut(slot);
				let Some(map) = entry.as_mut() else {
					continue;
				};
				let MapSource::Files(candidates) = &mut map.source else {
					continue;
				};
				if !candidates
					.iter()
					.any(|candidate| split(candidate).is_some())
				{
					continue;
				}
				let mut encoded = None;
				let mut pending = false;
				for candidate in candidates.iter().filter(|c| split(c).is_some()) {
					if let Some(bytes) = found.get(candidate.as_str()) {
						encoded = Some((leaf(candidate).to_owned(), Arc::clone(bytes)));
						break;
					}
					match self.raw(candidate) {
						Raw::Found(bytes) => {
							let bytes: Arc<[u8]> = Arc::from(&*bytes);
							found.insert(candidate.clone(), Arc::clone(&bytes));
							encoded = Some((leaf(candidate).to_owned(), bytes));
							break;
						},
						Raw::Absent => {},
						Raw::Unknown(path) => {
							pending = true;
							if !requires.contains(&path) {
								requires.push(path);
							}
						},
					}
				}
				if let Some((name, bytes)) = encoded {
					map.source = MapSource::Encoded { name, bytes };
					continue;
				}
				candidates.retain(|candidate| split(candidate).is_none());
				if candidates.is_empty() {
					*entry = None;
					if !pending {
						stats.skipped += 1;
					}
				}
			}
		}
	}

	/// What `id` names, packages left closed.
	fn raw(&self, id: &str) -> Raw<'a> {
		if nesting(id) > MAX_NESTING {
			return Raw::Absent;
		}
		match split(id) {
			None => match self.files.get(id) {
				Lookup::Found(bytes) => Raw::Found(Cow::Borrowed(bytes)),
				Lookup::Absent => Raw::Absent,
				Lookup::Unknown => Raw::Unknown(resolve("", id)),
			},
			Some(("", inner)) => match &self.package {
				Some(archive) => within(archive, inner),
				None => Raw::Absent,
			},
			Some((package, inner)) => match self.raw(package) {
				Raw::Found(bytes) => within_bytes(bytes, inner),
				other => other,
			},
		}
	}
}

/// The identifier of asset path `asset` as the layer identified by `layer`
/// writes it: relative paths join the layer's folder (inside its package
/// when it is in one; a package is a folder of its own, so climbing out of
/// its root reaches the folder the package is in), absolute paths and URLs
/// stay, and a written package-relative path `pkg.usdz[inner]` anchors its
/// package part.
pub fn anchor(layer: &str, asset: &str) -> String {
	let asset = asset.trim();
	if asset.is_empty() || nesting(layer) > MAX_NESTING || nesting(asset) > MAX_NESTING {
		return String::new();
	}
	if let Some((package, inner)) = split(asset)
		&& !package.is_empty()
	{
		return nest(&anchor(layer, package), &resolve("", inner));
	}
	let normalized = resolve("", asset);
	if normalized.starts_with('/') || normalized.contains(':') {
		return normalized;
	}
	match split(layer) {
		Some((package, inner)) => {
			let joined = anchor(inner, asset);
			match joined.strip_prefix("..") {
				Some(rest) if rest.is_empty() || rest.starts_with('/') => {
					anchor(package, rest.trim_start_matches('/'))
				},
				_ => format!("{package}[{joined}]"),
			}
		},
		None => resolve(folder(layer), asset),
	}
}

/// `(package, inner)` of a package-relative identifier `package[inner]`
/// (the package empty for the model's own entries); None for a plain path.
fn split(id: &str) -> Option<(&str, &str)> {
	let open = id.strip_suffix(']')?;
	let at = open.find('[')?;
	let package = &open[..at];
	(package.is_empty() || is_package(package)).then_some((package, &open[at + 1..]))
}

/// `inner` inside the asset `outer` identifies: `pkg.usdz` + `a.png` →
/// `pkg.usdz[a.png]`, `a.usdz[b.usdz]` + `c.png` → `a.usdz[b.usdz[c.png]]`.
fn nest(outer: &str, inner: &str) -> String {
	match split(outer) {
		Some((package, rest)) => format!("{package}[{}]", nest(rest, inner)),
		None => format!("{outer}[{inner}]"),
	}
}

/// The innermost path of an identifier: the entry or file it ends at.
fn leaf(id: &str) -> &str {
	let mut id = id;
	while let Some((_, inner)) = split(id) {
		id = inner;
	}
	id
}

/// How many package levels an identifier opens.
fn nesting(id: &str) -> usize {
	id.bytes().filter(|&b| b == b'[').count()
}

/// The folder of `path` (empty: the model's).
fn folder(path: &str) -> &str {
	path.rfind('/').map_or_default(|at| &path[..at])
}

/// Whether `path` names a USDZ package by its extension.
fn is_package(path: &str) -> bool {
	has_extension(path, &["usdz"])
}

/// Whether `path` names a USD layer by its extension.
fn is_layer(path: &str) -> bool {
	has_extension(path, &["usd", "usda", "usdc"])
}

/// Whether `path`'s extension is one of `extensions` (ASCII
/// case-insensitive).
fn has_extension(path: &str, extensions: &[&str]) -> bool {
	path.rsplit_once('.').is_some_and(|(_, ext)| {
		extensions
			.iter()
			.any(|known| ext.eq_ignore_ascii_case(known))
	})
}

/// The entry `inner` (itself maybe package-relative) of the package
/// `archive`.
fn within<'a>(archive: &Archive<'a>, inner: &str) -> Raw<'a> {
	if let Some((package, rest)) = split(inner) {
		if package.is_empty() {
			return Raw::Absent;
		}
		return match read(archive, archive.find(package)) {
			Some(bytes) => within_bytes(bytes, rest),
			None => Raw::Absent,
		};
	}
	read(archive, archive.find(inner)).map_or(Raw::Absent, Raw::Found)
}

/// The entry `inner` of the package whose bytes are `package`.
fn within_bytes<'a>(package: Cow<'a, [u8]>, inner: &str) -> Raw<'a> {
	match package {
		Cow::Borrowed(bytes) => match Archive::open(bytes) {
			Ok(archive) => within(&archive, inner),
			Err(err) => unreadable(&err),
		},
		Cow::Owned(bytes) => match Archive::open(&bytes) {
			Ok(archive) => within(&archive, inner).into_owned(),
			Err(err) => unreadable(&err),
		},
	}
}

/// The name and bytes of the first file of the package `package`, when it
/// is a USD layer.
fn default_layer(package: Cow<'_, [u8]>) -> Option<(String, Cow<'_, [u8]>)> {
	let first = |archive: &Archive<'_>| archive.first().filter(|e| is_layer(&e.name)).cloned();
	match package {
		Cow::Borrowed(bytes) => {
			let archive = Archive::open(bytes).ok()?;
			let entry = first(&archive)?;
			let layer = read(&archive, Some(&entry))?;
			Some((entry.name, layer))
		},
		Cow::Owned(bytes) => {
			let archive = Archive::open(&bytes).ok()?;
			let entry = first(&archive)?;
			let layer = read(&archive, Some(&entry))?.into_owned();
			Some((entry.name, Cow::Owned(layer)))
		},
	}
}

/// The bytes of `entry` in `archive`; None (logged) when there is no such
/// entry or it cannot be read.
fn read<'a>(archive: &Archive<'a>, entry: Option<&Entry>) -> Option<Cow<'a, [u8]>> {
	archive
		.read(entry?)
		.map_err(|err| tracing::debug!(%err, "usdz entry unreadable"))
		.ok()
}

/// A package that cannot be opened: absent, logged.
fn unreadable(err: &ArchiveError) -> Raw<'static> {
	tracing::debug!(%err, "nested usdz package unreadable");
	Raw::Absent
}

#[cfg(test)]
mod tests;
