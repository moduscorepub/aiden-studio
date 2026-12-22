//! Autodesk 3D Studio `.3ds` files (and `.prj` projects, which share the
//! layout): a tree of chunks — a u16 id and a u32 length counting the 6-byte
//! header — holding the editor's meshes, materials and cameras and the
//! keyframer's node hierarchy. Unknown chunks are skipped by their length;
//! a truncated file keeps what was read.
//!
//! Mesh vertices are stored in world space. A mesh no keyframer node names
//! is drawn as stored; otherwise every object node naming it places a copy
//! as 3ds Max and lib3ds do: the mesh's own coordinate system
//! (`MESH_MATRIX`, mirrored ones flipped back) is undone, the pivot offset
//! applied and the node's frame-0 position, rotation and scale composed up
//! its parents, so instances appear. 3DS is Z-up: the result is turned
//! Y-up and scaled by the master scale.

mod build;
mod keyframer;
mod material;
#[cfg(test)]
mod tests;

use aiden_math::{Mat4, Vec2, Vec3, Vec4};

use crate::{Error, Files, Input, Mesh};

/// `.3ds` root.
const M3DMAGIC: u16 = 0x4d4d;
/// `.prj` root.
const CMAGIC: u16 = 0xc23d;
/// `.mli` material library root.
const MLIBMAGIC: u16 = 0x3daa;
/// Editor data: materials, objects, master scale.
const MDATA: u16 = 0x3d3d;
/// Units per… the file's unit scale.
const MASTER_SCALE: u16 = 0x0100;
/// A material definition.
const MAT_ENTRY: u16 = 0xafff;
/// A named object: mesh, camera or light.
const NAMED_OBJECT: u16 = 0x4000;
/// The object is hidden.
const OBJ_HIDDEN: u16 = 0x4010;
/// A triangle mesh.
const N_TRI_OBJECT: u16 = 0x4100;
/// Vertex positions.
const POINT_ARRAY: u16 = 0x4110;
/// Triangles with edge visibility and wrap flags.
const FACE_ARRAY: u16 = 0x4120;
/// Faces drawn with a material.
const MSH_MAT_GROUP: u16 = 0x4130;
/// One texture coordinate per vertex.
const TEX_VERTS: u16 = 0x4140;
/// 32-bit smoothing group masks, one per face.
const SMOOTH_GROUP: u16 = 0x4150;
/// The mesh's local coordinate system.
const MESH_MATRIX: u16 = 0x4160;
/// A camera.
const N_CAMERA: u16 = 0x4700;
/// Keyframer data.
const KFDATA: u16 = 0xb000;

/// Face flag: the face's texture coordinates cross the u seam.
const WRAP_U: u16 = 0x0008;
/// Face flag: the face's texture coordinates cross the v seam.
const WRAP_V: u16 = 0x0010;
/// Face flags: edge visibility of AB, BC and CA.
const EDGE_AB: u16 = 0x0004;
/// See [`EDGE_AB`].
const EDGE_BC: u16 = 0x0002;
/// See [`EDGE_AB`].
const EDGE_CA: u16 = 0x0001;

/// Parses 3DS `bytes` (a binary format: `Input` changes nothing, a cut-off
/// file keeps what it holds; textures are named, not read, so `Files` is
/// not consulted).
pub fn parse(bytes: &[u8], _input: Input, _files: &Files) -> Result<Mesh, Error> {
	let Some(root) = Chunks::new(bytes).next() else {
		return Err(Error::Malformed(
			aiden_i18n::tr!("error.the_file_ends_before_its_first_chunk").into_owned(),
		));
	};
	let mut scene = Scene::default();
	match root.id {
		M3DMAGIC | CMAGIC => scene.read_main(root.body),
		MDATA | MLIBMAGIC => scene.read_editor(root.body),
		id => {
			return Err(Error::Malformed(aiden_i18n::tr!(
				"error.chunk_does_not_start_a_3ds_file",
				id = format!("{:#06x}", id)
			)));
		},
	}
	Ok(build::build(&scene))
}

/// Everything read from the file, before the mesh is built.
struct Scene {
	/// `MASTER_SCALE`, 1 when absent or unusable.
	scale:     f32,
	/// Material entries in file order.
	materials: Vec<material::Entry>,
	/// Visible meshes in file order.
	meshes:    Vec<TriMesh>,
	/// Visible cameras in file order.
	cameras:   Vec<Camera>,
	/// Keyframer nodes in file order.
	nodes:     Vec<keyframer::Node>,
}

impl Default for Scene {
	fn default() -> Self {
		Self {
			scale:     1.0,
			materials: Vec::new(),
			meshes:    Vec::new(),
			cameras:   Vec::new(),
			nodes:     Vec::new(),
		}
	}
}

/// A triangle mesh as stored (world-space vertices).
#[derive(Default)]
struct TriMesh {
	/// The object's name, which keyframer nodes refer to.
	name:       String,
	/// Vertex positions, Z-up world space.
	points:     Vec<Vec3>,
	/// Texture coordinates, one per vertex (fewer: the rest are 0).
	uvs:        Vec<Vec2>,
	/// Triangles.
	faces:      Vec<Face>,
	/// Smoothing group masks, one per face (0: flat).
	smoothing:  Vec<u32>,
	/// Material names of the mesh's `MSH_MAT_GROUP`s.
	groups:     Vec<String>,
	/// Per face, its index in `groups` ([`NO_GROUP`]: no material).
	face_group: Vec<u32>,
	/// `MESH_MATRIX`: the mesh's local axes and origin in world space.
	matrix:     Mat4,
}

/// A face without a material group.
const NO_GROUP: u32 = u32::MAX;

/// One triangle of a [`TriMesh`].
#[derive(Clone, Copy)]
struct Face {
	/// Vertex indices A, B, C (counterclockwise from the front).
	corners: [u16; 3],
	/// Edge visibility (`EDGE_*`) and seam (`WRAP_*`) flags.
	flags:   u16,
}

/// A target camera as the editor stores it.
struct Camera {
	/// The object's name, which keyframer nodes refer to.
	name:     String,
	/// Eye position.
	position: Vec3,
	/// The point it looks at.
	target:   Vec3,
	/// Roll about the view direction, degrees.
	roll:     f32,
	/// Lens focal length, millimetres.
	lens:     f32,
}

impl Scene {
	/// Reads the `M3DMAGIC`/`CMAGIC` root: editor and keyframer data.
	fn read_main(&mut self, body: &[u8]) {
		for chunk in Chunks::new(body) {
			match chunk.id {
				MDATA => self.read_editor(chunk.body),
				KFDATA => self.nodes = keyframer::read(chunk.body),
				_ => {},
			}
		}
	}

	/// Reads `MDATA`: master scale, materials and named objects.
	fn read_editor(&mut self, body: &[u8]) {
		for chunk in Chunks::new(body) {
			match chunk.id {
				MASTER_SCALE => {
					if let Some(scale) = Reader::new(chunk.body).f32()
						&& scale.is_finite()
						&& scale > 0.0
					{
						self.scale = scale;
					}
				},
				MAT_ENTRY => self.materials.push(material::read(chunk.body)),
				NAMED_OBJECT => self.read_object(chunk.body),
				_ => {},
			}
		}
	}

	/// Reads a `NAMED_OBJECT`: its name, then a mesh or camera unless
	/// hidden (lights draw nothing).
	fn read_object(&mut self, body: &[u8]) {
		let mut r = Reader::new(body);
		let Some(name) = r.cstr() else {
			return;
		};
		let name = text(name);
		let mut hidden = false;
		let mut mesh = None;
		let mut camera = None;
		for chunk in Chunks::new(r.rest()) {
			match chunk.id {
				OBJ_HIDDEN => hidden = true,
				N_TRI_OBJECT => mesh = Some(read_mesh(chunk.body)),
				N_CAMERA => camera = read_camera(chunk.body),
				_ => {},
			}
		}
		if hidden {
			return;
		}
		if let Some(mut mesh) = mesh {
			mesh.name.clone_from(&name);
			self.meshes.push(mesh);
		}
		if let Some(mut camera) = camera {
			camera.name = name;
			self.cameras.push(camera);
		}
	}
}

/// Reads an `N_TRI_OBJECT`.
fn read_mesh(body: &[u8]) -> TriMesh {
	// The default matrix is the identity.
	let mut mesh = TriMesh::default();
	for chunk in Chunks::new(body) {
		let mut r = Reader::new(chunk.body);
		match chunk.id {
			POINT_ARRAY => {
				let count = r.u16().map_or_default(usize::from);
				mesh.points = r.records(count, 12, Reader::vec3);
			},
			TEX_VERTS => {
				let count = r.u16().map_or_default(usize::from);
				mesh.uvs = r.records(count, 8, |r| Some(Vec2::new(r.f32()?, r.f32()?)));
			},
			FACE_ARRAY => read_faces(&mut mesh, chunk.body),
			MESH_MATRIX => {
				if let Some(matrix) = read_matrix(&mut r) {
					mesh.matrix = matrix;
				}
			},
			_ => {},
		}
	}
	mesh
}

/// Reads a `MESH_MATRIX`: the X, Y and Z axes, then the origin.
fn read_matrix(r: &mut Reader) -> Option<Mat4> {
	let [x, y, z, origin] = [r.vec3()?, r.vec3()?, r.vec3()?, r.vec3()?];
	Some(Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), origin.extend(1.0)))
}

/// Reads a `FACE_ARRAY`: the triangles, then their material groups and
/// smoothing groups.
fn read_faces(mesh: &mut TriMesh, body: &[u8]) {
	let mut r = Reader::new(body);
	let count = r.u16().map_or_default(usize::from);
	mesh.faces = r.records(count, 8, |r| {
		Some(Face { corners: [r.u16()?, r.u16()?, r.u16()?], flags: r.u16()? })
	});
	mesh.smoothing = vec![0; mesh.faces.len()];
	mesh.face_group = vec![NO_GROUP; mesh.faces.len()];
	for chunk in Chunks::new(r.rest()) {
		let mut r = Reader::new(chunk.body);
		match chunk.id {
			MSH_MAT_GROUP => {
				let (Some(name), Ok(group)) = (r.cstr(), u32::try_from(mesh.groups.len())) else {
					continue;
				};
				mesh.groups.push(text(name));
				let members = r.u16().unwrap_or(0);
				for _ in 0..members {
					let Some(face) = r.u16() else {
						break;
					};
					// A face listed in several groups takes the last.
					if let Some(slot) = mesh.face_group.get_mut(usize::from(face)) {
						*slot = group;
					}
				}
			},
			SMOOTH_GROUP => {
				for slot in &mut mesh.smoothing {
					let Some(mask) = r.u32() else {
						break;
					};
					*slot = mask;
				}
			},
			_ => {},
		}
	}
}

/// Reads an `N_CAMERA`: position, target, roll and lens.
fn read_camera(body: &[u8]) -> Option<Camera> {
	let mut r = Reader::new(body);
	Some(Camera {
		name:     String::new(),
		position: r.vec3()?,
		target:   r.vec3()?,
		roll:     r.f32()?,
		lens:     r.f32()?,
	})
}

/// Turns 3DS's Z-up world Y-up: (x, y, z) → (x, z, −y).
const Z_UP_TO_Y_UP: Mat4 = Mat4::from_cols(Vec4::X, Vec4::NEG_Z, Vec4::Y, Vec4::W);

/// A name as stored: UTF-8 when it is, else Latin-1 (DOS-era names).
fn text(bytes: &[u8]) -> String {
	match std::str::from_utf8(bytes) {
		Ok(text) => text.to_owned(),
		Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
	}
}

/// One chunk: its id and body (after the 6-byte header), cut to the bytes
/// present.
#[derive(Clone, Copy)]
struct Chunk<'a> {
	/// What it holds.
	id:   u16,
	/// Its data and sub-chunks.
	body: &'a [u8],
}

/// The chunks laid end to end in a body.
struct Chunks<'a> {
	/// Bytes not yet read.
	rest: &'a [u8],
}

impl<'a> Chunks<'a> {
	/// The chunks of `bytes`.
	const fn new(bytes: &'a [u8]) -> Self {
		Self { rest: bytes }
	}
}

impl<'a> Iterator for Chunks<'a> {
	type Item = Chunk<'a>;

	fn next(&mut self) -> Option<Chunk<'a>> {
		let mut r = Reader::new(self.rest);
		let (Some(id), Some(len)) = (r.u16(), r.u32()) else {
			self.rest = &[];
			return None;
		};
		let len = usize::try_from(len).unwrap_or(usize::MAX);
		if len < 6 {
			// A length that cannot even hold its header: nothing after it
			// can be found.
			self.rest = &[];
			return None;
		}
		let end = len.min(self.rest.len());
		let body = &self.rest[6..end];
		self.rest = &self.rest[end..];
		Some(Chunk { id, body })
	}
}

/// Little-endian reads from a chunk body; every read is bounds-checked.
struct Reader<'a> {
	/// Bytes not yet read.
	bytes: &'a [u8],
}

impl<'a> Reader<'a> {
	/// Reads `bytes` from the start.
	const fn new(bytes: &'a [u8]) -> Self {
		Self { bytes }
	}

	/// The next `n` bytes.
	fn take(&mut self, n: usize) -> Option<&'a [u8]> {
		let (head, rest) = self.bytes.split_at_checked(n)?;
		self.bytes = rest;
		Some(head)
	}

	/// The next `N` bytes as an array.
	fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
		let (head, rest) = self.bytes.split_first_chunk()?;
		self.bytes = rest;
		Some(*head)
	}

	/// A u16.
	fn u16(&mut self) -> Option<u16> {
		self.array().map(u16::from_le_bytes)
	}

	/// An i16.
	fn i16(&mut self) -> Option<i16> {
		self.array().map(i16::from_le_bytes)
	}

	/// A u32.
	fn u32(&mut self) -> Option<u32> {
		self.array().map(u32::from_le_bytes)
	}

	/// An i32.
	fn i32(&mut self) -> Option<i32> {
		self.array().map(i32::from_le_bytes)
	}

	/// An f32.
	fn f32(&mut self) -> Option<f32> {
		self.array().map(f32::from_le_bytes)
	}

	/// Three f32s.
	fn vec3(&mut self) -> Option<Vec3> {
		Some(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
	}

	/// A NUL-terminated string (without the NUL; an unterminated one runs to
	/// the end); None when nothing is left.
	fn cstr(&mut self) -> Option<&'a [u8]> {
		if self.bytes.is_empty() {
			return None;
		}
		let end = self
			.bytes
			.iter()
			.position(|&b| b == 0)
			.unwrap_or(self.bytes.len());
		let text = &self.bytes[..end];
		self.bytes = self.bytes.get(end + 1..).unwrap_or(&[]);
		Some(text)
	}

	/// What is left.
	const fn rest(&self) -> &'a [u8] {
		self.bytes
	}

	/// Up to `count` records of `size` bytes each, read by `read`, stopping
	/// where the bytes end.
	fn records<T>(
		&mut self,
		count: usize,
		size: usize,
		mut read: impl FnMut(&mut Self) -> Option<T>,
	) -> Vec<T> {
		let mut records = Vec::with_capacity(count.min(self.bytes.len() / size.max(1)));
		for _ in 0..count {
			let Some(record) = read(self) else {
				break;
			};
			records.push(record);
		}
		records
	}
}
