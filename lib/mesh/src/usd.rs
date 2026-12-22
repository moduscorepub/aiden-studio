//! Pixar USD layers: `.usda` text and `.usdc` crate binary (`.usd` either,
//! told apart by the `PXR-USDC` signature), composed into a stage and drawn.
//!
//! # Entry points
//!
//! - [`parse`] (`bytes, input, files`): a plain layer file, identified as `""`
//!   (the model itself); its sublayers, references and payloads resolve beside
//!   it through [`Files`].
//! - `parse_stage(root: &[u8], id: &str, resolver: &crate::usdz::Resolver<'_>)
//!   -> Result<Mesh, Error>`: composes the stage whose root layer is `root`
//!   (usda or usdc), identified as `id` (a USDZ package's default layer is
//!   `"[scene.usdc]"`). Every asset path a layer writes is turned into an
//!   identifier by `crate::usdz::anchor(layer id, asset)` and opened with
//!   `resolver.fetch(id)`: found layers compose, `Unknown` paths land in
//!   [`Mesh::requires`], absent ones are drawn without (counted in
//!   `stats.skipped`). Texture maps get `MapSource::Files` candidates of
//!   anchored identifiers, then `resolver.embed` turns package entries into
//!   encoded images. Complete input.
//!
//! # What is drawn
//!
//! Composition follows USD's LIVRPS strength order (see [`compose`]):
//! sublayers with offsets, inherits (implied into the root layer stack),
//! variant sets (the authored selection, else none, as USD's fallback is),
//! references and payloads (internal or external, all payloads loaded),
//! specializes, list-op edits throughout; instanceable prims expand like
//! their prototypes. The stage is drawn as `usdview` shows it by default
//! (see [`geom`]): `upAxis = "Z"` turned Y-up, units kept, attributes at
//! their default value, else at `startTimeCode` (layer offsets applied,
//! linear between samples), else their earliest sample.
//!
//! `MaterialX` documents (`.mtlx`) compose as layers the way USD's `usdMtlx`
//! plugin presents them (see [`mtlx`]).
//!
//! A streamed (partial) text layer draws its complete prims only; prims
//! still open hold their children but draw nothing of their own yet.

mod compose;
mod geom;
mod layer;
mod mtlx;
mod shade;
mod shapes;
mod skel;
#[cfg(test)]
pub mod tests;
mod text;
mod usdc;

use self::{
	compose::Stage,
	layer::{Layer, Names},
};
use crate::{Error, Files, Input, Mesh, usdz::Resolver};

/// Parses the USD layer `bytes` (usda or usdc) and composes its stage with
/// the layers and textures beside it in `files`.
pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Mesh, Error> {
	let resolver = Resolver::new(files);
	compose_stage(bytes, "", input, &resolver)
}

/// Composes and draws the stage whose root layer `root` is identified as
/// `id`, opening every other asset through `resolver` (see the module
/// documentation).
pub fn parse_stage(root: &[u8], id: &str, resolver: &Resolver<'_>) -> Result<Mesh, Error> {
	compose_stage(root, id, Input::Complete, resolver)
}

/// [`parse_stage`] for `input`.
fn compose_stage(
	root: &[u8],
	id: &str,
	input: Input,
	resolver: &Resolver<'_>,
) -> Result<Mesh, Error> {
	let mut names = Names::default();
	let (layer, skipped) = match parse_layer(root, input, &mut names) {
		Ok(parsed) => parsed,
		Err(_) if input == Input::Partial && root.starts_with(b"PXR-USDC") => {
			return Ok(Mesh::default());
		},
		Err(error) => return Err(error),
	};
	let mut stage = Stage::new(resolver, names, layer, id);
	stage.skipped += skipped;
	let mut mesh = geom::build(&mut stage);
	resolver.embed(&mut mesh);
	Ok(mesh)
}

/// Parses one layer (crate binary by its signature, a `MaterialX` document
/// by its XML, else text) into specs; also returns how many fields or
/// statements were lost.
fn parse_layer(bytes: &[u8], input: Input, names: &mut Names) -> Result<(Layer, usize), Error> {
	if bytes.starts_with(b"PXR-USDC") {
		let parsed = usdc::parse(bytes, names)?;
		Ok((parsed.layer, parsed.skipped))
	} else if mtlx::sniff(bytes) {
		Ok((mtlx::parse(bytes, names)?, 0))
	} else {
		let parsed = text::parse(bytes, input == Input::Partial, names)?;
		Ok((parsed.layer, usize::from(parsed.damaged)))
	}
}
