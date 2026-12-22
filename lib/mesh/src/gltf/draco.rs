//! `KHR_draco_mesh_compression`: decodes a primitive's Draco stream with
//! the pure-Rust `draco-core` decoder (`EdgeBreaker` standard and valence,
//! sequential and point-cloud streams, every prediction scheme and
//! transform) into triangle indices and attributes by unique id.

use draco_core::{DataType, DecoderBuffer, MeshDecoder};

use super::data::Values;

/// A decoded Draco primitive.
pub struct Decoded {
	/// The decoder's mesh: points and their attributes.
	mesh:          draco_core::Mesh,
	/// Triangle list indices; empty for a point cloud.
	pub triangles: Vec<u32>,
}

impl Decoded {
	/// Decodes `bytes`; None when the stream is broken.
	pub fn new(bytes: &[u8]) -> Option<Self> {
		// The decoder validates its input, but it is a dependency: a panic
		// on a hostile stream drops this primitive instead of the viewer.
		let decoded = std::panic::catch_unwind(|| {
			let mut mesh = draco_core::Mesh::new();
			let mut buffer = DecoderBuffer::new(bytes);
			MeshDecoder::new()
				.decode(&mut buffer, &mut mesh)
				.map(|()| mesh)
		});
		let mesh = match decoded {
			Ok(Ok(mesh)) => mesh,
			Ok(Err(error)) => {
				tracing::debug!(%error, "glTF Draco stream does not decode");
				return None;
			},
			Err(_) => {
				tracing::debug!("glTF Draco decoder panicked");
				return None;
			},
		};
		let triangles = mesh
			.faces()
			.iter()
			.flat_map(|face| face.map(|p| p.0))
			.collect();
		Some(Self { mesh, triangles })
	}

	/// How many points (vertices) it has.
	pub fn points(&self) -> usize {
		self.mesh.num_points()
	}

	/// The attribute with `unique_id`, as floats per point; integer data is
	/// mapped onto 0..=1 or −1..=1 when `normalized` (the accessor's flag)
	/// or the stream says so.
	pub fn attribute(&self, unique_id: u32, normalized: bool) -> Option<Values> {
		let attribute = self.mesh.attribute_by_unique_id(unique_id)?;
		let width = usize::from(attribute.num_components());
		if width == 0 {
			return None;
		}
		let mut data = attribute.read_f32s(self.points(), width);
		let scale = match attribute.data_type() {
			DataType::Int8 => 127.0,
			DataType::Uint8 => 255.0,
			DataType::Int16 => 32767.0,
			DataType::Uint16 => 65535.0,
			DataType::Int32 => 2_147_483_647.0,
			DataType::Uint32 => 4_294_967_295.0,
			_ => 1.0,
		};
		if (normalized || attribute.normalized()) && scale != 1.0 {
			for v in &mut data {
				*v = (*v / scale).max(-1.0);
			}
		}
		Some(Values { data, width })
	}
}
