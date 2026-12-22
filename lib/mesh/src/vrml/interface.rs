//! The VRML97 interface of every standard node type (§6.2–6.55): each
//! field, exposedField, eventIn and eventOut with its type and default.
//! ROUTEs resolve against it (an exposedField `x` also answers `set_x` and
//! `x_changed`), `IS` links are checked with it, and absent fields read
//! their defaults from it. `PROTO`, `EXTERNPROTO` and `Script` interfaces
//! are declared in the file and use the same [`Declares`] lookup.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use FieldType as T;
use Initial as I;

/// A field type (§5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
	/// `SFBool`.
	SfBool,
	/// `SFColor`.
	SfColor,
	/// `SFFloat`.
	SfFloat,
	/// `SFImage`.
	SfImage,
	/// `SFInt32`.
	SfInt32,
	/// `SFNode`.
	SfNode,
	/// `SFRotation`.
	SfRotation,
	/// `SFString`.
	SfString,
	/// `SFTime`.
	SfTime,
	/// `SFVec2f`.
	SfVec2f,
	/// `SFVec3f`.
	SfVec3f,
	/// `MFColor`.
	MfColor,
	/// `MFFloat`.
	MfFloat,
	/// `MFInt32`.
	MfInt32,
	/// `MFNode`.
	MfNode,
	/// `MFRotation`.
	MfRotation,
	/// `MFString`.
	MfString,
	/// `MFTime`.
	MfTime,
	/// `MFVec2f`.
	MfVec2f,
	/// `MFVec3f`.
	MfVec3f,
}

impl FieldType {
	/// The type a declaration names (`SFVec3f` …); None for others (X3D's
	/// own types among them).
	pub const fn parse(name: &[u8]) -> Option<Self> {
		Some(match name {
			b"SFBool" => Self::SfBool,
			b"SFColor" => Self::SfColor,
			b"SFFloat" => Self::SfFloat,
			b"SFImage" => Self::SfImage,
			b"SFInt32" => Self::SfInt32,
			b"SFNode" => Self::SfNode,
			b"SFRotation" => Self::SfRotation,
			b"SFString" => Self::SfString,
			b"SFTime" => Self::SfTime,
			b"SFVec2f" => Self::SfVec2f,
			b"SFVec3f" => Self::SfVec3f,
			b"MFColor" => Self::MfColor,
			b"MFFloat" => Self::MfFloat,
			b"MFInt32" => Self::MfInt32,
			b"MFNode" => Self::MfNode,
			b"MFRotation" => Self::MfRotation,
			b"MFString" => Self::MfString,
			b"MFTime" => Self::MfTime,
			b"MFVec2f" => Self::MfVec2f,
			b"MFVec3f" => Self::MfVec3f,
			_ => return None,
		})
	}
}

/// How a declaration takes part in events (§4.7, §4.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Access {
	/// `field`: a value no event reaches (X3D `initializeOnly`).
	Field,
	/// `exposedField`: a value that events set (`set_x`) and report
	/// (`x_changed`) (X3D `inputOutput`).
	ExposedField,
	/// `eventIn`: receives events (X3D `inputOnly`).
	EventIn,
	/// `eventOut`: sends events (X3D `outputOnly`).
	EventOut,
}

impl Access {
	/// The access a declaration keyword names, VRML97's or X3D's.
	pub const fn parse(keyword: &[u8]) -> Option<Self> {
		Some(match keyword {
			b"field" | b"initializeOnly" => Self::Field,
			b"exposedField" | b"inputOutput" => Self::ExposedField,
			b"eventIn" | b"inputOnly" => Self::EventIn,
			b"eventOut" | b"outputOnly" => Self::EventOut,
			_ => return None,
		})
	}

	/// Whether it holds a value (fields and exposedFields).
	pub const fn valued(self) -> bool {
		matches!(self, Self::Field | Self::ExposedField)
	}

	/// Whether events can arrive at it.
	pub const fn receives(self) -> bool {
		matches!(self, Self::ExposedField | Self::EventIn)
	}

	/// Whether it can send events.
	pub const fn sends(self) -> bool {
		matches!(self, Self::ExposedField | Self::EventOut)
	}

	/// Whether an interface declaration of this access may be linked by
	/// `IS` to an inner declaration of access `inner` (§4.8.3, Table 4.4).
	pub const fn links_to(self, inner: Self) -> bool {
		match self {
			Self::ExposedField => matches!(inner, Self::ExposedField),
			Self::Field => matches!(inner, Self::Field | Self::ExposedField),
			Self::EventIn => matches!(inner, Self::EventIn | Self::ExposedField),
			Self::EventOut => matches!(inner, Self::EventOut | Self::ExposedField),
		}
	}
}

/// A standard declaration's default value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Initial {
	/// An event: no value.
	None,
	/// `SFBool`.
	Bool(bool),
	/// Numbers (`SFFloat`, vectors, colors, rotations, times, `SFImage`'s
	/// `0 0 0`, and their MF lists).
	Nums(&'static [f64]),
	/// Strings (`SFString`, `MFString`).
	Strs(&'static [&'static str]),
	/// `NULL` (`SFNode`) or `[]` (`MFNode`).
	Nodes,
}

/// A standard node type's declaration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decl {
	/// The name (`translation`).
	pub name:    &'static [u8],
	/// How it takes part in events.
	pub access:  Access,
	/// Its type.
	pub ty:      FieldType,
	/// Its default value.
	pub initial: Initial,
}

/// Which way an event name is used: received (`set_x`, a ROUTE's target)
/// or sent (`x_changed`, a ROUTE's source).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
	/// An eventIn, or an exposedField's `set_` side.
	In,
	/// An eventOut, or an exposedField's `_changed` side.
	Out,
}

/// A list of declarations names can be looked up in (standard, `PROTO`,
/// `Script`).
pub trait Declares {
	/// How many there are.
	fn count(&self) -> usize;

	/// The name of declaration `i`.
	fn name(&self, i: usize) -> &[u8];

	/// The access of declaration `i`.
	fn access(&self, i: usize) -> Access;

	/// The declaration named exactly `name`.
	fn find(&self, name: &[u8]) -> Option<usize> {
		(0..self.count()).find(|&i| self.name(i) == name)
	}

	/// The declaration an event name means used `direction` (§4.10.2): an
	/// eventIn or eventOut of that name, an exposedField by its own name or
	/// by `set_x` (in) or `x_changed` (out), else the event `set_` + name
	/// (in) or name + `_changed` (out).
	fn event(&self, name: &[u8], direction: Direction) -> Option<usize> {
		let usable = |i: usize| match direction {
			Direction::In => self.access(i).receives(),
			Direction::Out => self.access(i).sends(),
		};
		if let Some(i) = self.find(name).filter(|&i| usable(i)) {
			return Some(i);
		}
		let base = match direction {
			Direction::In => name.strip_prefix(b"set_"),
			Direction::Out => name.strip_suffix(b"_changed"),
		};
		if let Some(i) = base
			.and_then(|base| self.find(base))
			.filter(|&i| self.access(i) == Access::ExposedField)
		{
			return Some(i);
		}
		let full = match direction {
			Direction::In => [&b"set_"[..], name].concat(),
			Direction::Out => [name, &b"_changed"[..]].concat(),
		};
		self.find(&full).filter(|&i| usable(i))
	}

	/// The declaration an `IS` statement's inner name means: any declaration
	/// of that name, else the exposedField `set_x` or `x_changed` names.
	fn linkable(&self, name: &[u8]) -> Option<usize> {
		self
			.find(name)
			.or_else(|| self.event(name, Direction::In))
			.or_else(|| self.event(name, Direction::Out))
	}
}

impl Declares for [Decl] {
	fn count(&self) -> usize {
		self.len()
	}

	fn name(&self, i: usize) -> &[u8] {
		self[i].name
	}

	fn access(&self, i: usize) -> Access {
		self[i].access
	}
}

/// A `field`.
const fn field(ty: FieldType, name: &'static [u8], initial: Initial) -> Decl {
	Decl { name, access: Access::Field, ty, initial }
}

/// An `exposedField`.
const fn exposed(ty: FieldType, name: &'static [u8], initial: Initial) -> Decl {
	Decl { name, access: Access::ExposedField, ty, initial }
}

/// An `eventIn`.
const fn event_in(ty: FieldType, name: &'static [u8]) -> Decl {
	Decl { name, access: Access::EventIn, ty, initial: Initial::None }
}

/// An `eventOut`.
const fn event_out(ty: FieldType, name: &'static [u8]) -> Decl {
	Decl { name, access: Access::EventOut, ty, initial: Initial::None }
}

/// `Anchor` (§6.2).
const ANCHOR: &[Decl] = &[
	event_in(T::MfNode, b"addChildren"),
	event_in(T::MfNode, b"removeChildren"),
	exposed(T::MfNode, b"children", I::Nodes),
	exposed(T::SfString, b"description", I::Strs(&[""])),
	exposed(T::MfString, b"parameter", I::Strs(&[])),
	exposed(T::MfString, b"url", I::Strs(&[])),
	field(T::SfVec3f, b"bboxCenter", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxSize", I::Nums(&[-1.0, -1.0, -1.0])),
];

/// `Appearance` (§6.3).
const APPEARANCE: &[Decl] = &[
	exposed(T::SfNode, b"material", I::Nodes),
	exposed(T::SfNode, b"texture", I::Nodes),
	exposed(T::SfNode, b"textureTransform", I::Nodes),
];

/// `AudioClip` (§6.4).
const AUDIO_CLIP: &[Decl] = &[
	exposed(T::SfString, b"description", I::Strs(&[""])),
	exposed(T::SfBool, b"loop", I::Bool(false)),
	exposed(T::SfFloat, b"pitch", I::Nums(&[1.0])),
	exposed(T::SfTime, b"startTime", I::Nums(&[0.0])),
	exposed(T::SfTime, b"stopTime", I::Nums(&[0.0])),
	exposed(T::MfString, b"url", I::Strs(&[])),
	event_out(T::SfTime, b"duration_changed"),
	event_out(T::SfBool, b"isActive"),
];

/// `Background` (§6.5).
const BACKGROUND: &[Decl] = &[
	event_in(T::SfBool, b"set_bind"),
	exposed(T::MfFloat, b"groundAngle", I::Nums(&[])),
	exposed(T::MfColor, b"groundColor", I::Nums(&[])),
	exposed(T::MfString, b"backUrl", I::Strs(&[])),
	exposed(T::MfString, b"bottomUrl", I::Strs(&[])),
	exposed(T::MfString, b"frontUrl", I::Strs(&[])),
	exposed(T::MfString, b"leftUrl", I::Strs(&[])),
	exposed(T::MfString, b"rightUrl", I::Strs(&[])),
	exposed(T::MfString, b"topUrl", I::Strs(&[])),
	exposed(T::MfFloat, b"skyAngle", I::Nums(&[])),
	exposed(T::MfColor, b"skyColor", I::Nums(&[0.0, 0.0, 0.0])),
	event_out(T::SfBool, b"isBound"),
];

/// `Billboard` (§6.6).
const BILLBOARD: &[Decl] = &[
	event_in(T::MfNode, b"addChildren"),
	event_in(T::MfNode, b"removeChildren"),
	exposed(T::SfVec3f, b"axisOfRotation", I::Nums(&[0.0, 1.0, 0.0])),
	exposed(T::MfNode, b"children", I::Nodes),
	field(T::SfVec3f, b"bboxCenter", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxSize", I::Nums(&[-1.0, -1.0, -1.0])),
];

/// `Box` (§6.7).
const BOX: &[Decl] = &[field(T::SfVec3f, b"size", I::Nums(&[2.0, 2.0, 2.0]))];

/// `Collision` (§6.8).
const COLLISION: &[Decl] = &[
	event_in(T::MfNode, b"addChildren"),
	event_in(T::MfNode, b"removeChildren"),
	exposed(T::MfNode, b"children", I::Nodes),
	exposed(T::SfBool, b"collide", I::Bool(true)),
	field(T::SfVec3f, b"bboxCenter", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxSize", I::Nums(&[-1.0, -1.0, -1.0])),
	field(T::SfNode, b"proxy", I::Nodes),
	event_out(T::SfTime, b"collideTime"),
];

/// `Color` (§6.9).
const COLOR: &[Decl] = &[exposed(T::MfColor, b"color", I::Nums(&[]))];

/// `ColorInterpolator` (§6.10).
const COLOR_INTERPOLATOR: &[Decl] = &[
	event_in(T::SfFloat, b"set_fraction"),
	exposed(T::MfFloat, b"key", I::Nums(&[])),
	exposed(T::MfColor, b"keyValue", I::Nums(&[])),
	event_out(T::SfColor, b"value_changed"),
];

/// `Cone` (§6.11).
const CONE: &[Decl] = &[
	field(T::SfFloat, b"bottomRadius", I::Nums(&[1.0])),
	field(T::SfFloat, b"height", I::Nums(&[2.0])),
	field(T::SfBool, b"side", I::Bool(true)),
	field(T::SfBool, b"bottom", I::Bool(true)),
];

/// `Coordinate` (§6.12).
const COORDINATE: &[Decl] = &[exposed(T::MfVec3f, b"point", I::Nums(&[]))];

/// `CoordinateInterpolator` (§6.13).
const COORDINATE_INTERPOLATOR: &[Decl] = &[
	event_in(T::SfFloat, b"set_fraction"),
	exposed(T::MfFloat, b"key", I::Nums(&[])),
	exposed(T::MfVec3f, b"keyValue", I::Nums(&[])),
	event_out(T::MfVec3f, b"value_changed"),
];

/// `Cylinder` (§6.14).
const CYLINDER: &[Decl] = &[
	field(T::SfBool, b"bottom", I::Bool(true)),
	field(T::SfFloat, b"height", I::Nums(&[2.0])),
	field(T::SfFloat, b"radius", I::Nums(&[1.0])),
	field(T::SfBool, b"side", I::Bool(true)),
	field(T::SfBool, b"top", I::Bool(true)),
];

/// `CylinderSensor` (§6.15).
const CYLINDER_SENSOR: &[Decl] = &[
	exposed(T::SfBool, b"autoOffset", I::Bool(true)),
	exposed(T::SfFloat, b"diskAngle", I::Nums(&[0.262])),
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	exposed(T::SfFloat, b"maxAngle", I::Nums(&[-1.0])),
	exposed(T::SfFloat, b"minAngle", I::Nums(&[0.0])),
	exposed(T::SfFloat, b"offset", I::Nums(&[0.0])),
	event_out(T::SfBool, b"isActive"),
	event_out(T::SfRotation, b"rotation_changed"),
	event_out(T::SfVec3f, b"trackPoint_changed"),
];

/// `DirectionalLight` (§6.16).
const DIRECTIONAL_LIGHT: &[Decl] = &[
	exposed(T::SfFloat, b"ambientIntensity", I::Nums(&[0.0])),
	exposed(T::SfColor, b"color", I::Nums(&[1.0, 1.0, 1.0])),
	exposed(T::SfVec3f, b"direction", I::Nums(&[0.0, 0.0, -1.0])),
	exposed(T::SfFloat, b"intensity", I::Nums(&[1.0])),
	exposed(T::SfBool, b"on", I::Bool(true)),
];

/// `ElevationGrid` (§6.17).
const ELEVATION_GRID: &[Decl] = &[
	event_in(T::MfFloat, b"set_height"),
	exposed(T::SfNode, b"color", I::Nodes),
	exposed(T::SfNode, b"normal", I::Nodes),
	exposed(T::SfNode, b"texCoord", I::Nodes),
	field(T::MfFloat, b"height", I::Nums(&[])),
	field(T::SfBool, b"ccw", I::Bool(true)),
	field(T::SfBool, b"colorPerVertex", I::Bool(true)),
	field(T::SfFloat, b"creaseAngle", I::Nums(&[0.0])),
	field(T::SfBool, b"normalPerVertex", I::Bool(true)),
	field(T::SfBool, b"solid", I::Bool(true)),
	field(T::SfInt32, b"xDimension", I::Nums(&[0.0])),
	field(T::SfFloat, b"xSpacing", I::Nums(&[1.0])),
	field(T::SfInt32, b"zDimension", I::Nums(&[0.0])),
	field(T::SfFloat, b"zSpacing", I::Nums(&[1.0])),
];

/// `Extrusion` (§6.18).
const EXTRUSION: &[Decl] = &[
	event_in(T::MfVec2f, b"set_crossSection"),
	event_in(T::MfRotation, b"set_orientation"),
	event_in(T::MfVec2f, b"set_scale"),
	event_in(T::MfVec3f, b"set_spine"),
	field(T::SfBool, b"beginCap", I::Bool(true)),
	field(T::SfBool, b"ccw", I::Bool(true)),
	field(T::SfBool, b"convex", I::Bool(true)),
	field(T::SfFloat, b"creaseAngle", I::Nums(&[0.0])),
	field(
		T::MfVec2f,
		b"crossSection",
		I::Nums(&[1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0, 1.0, 1.0, 1.0]),
	),
	field(T::SfBool, b"endCap", I::Bool(true)),
	field(T::MfRotation, b"orientation", I::Nums(&[0.0, 0.0, 1.0, 0.0])),
	field(T::MfVec2f, b"scale", I::Nums(&[1.0, 1.0])),
	field(T::SfBool, b"solid", I::Bool(true)),
	field(T::MfVec3f, b"spine", I::Nums(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0])),
];

/// `Fog` (§6.19).
const FOG: &[Decl] = &[
	exposed(T::SfColor, b"color", I::Nums(&[1.0, 1.0, 1.0])),
	exposed(T::SfString, b"fogType", I::Strs(&["LINEAR"])),
	exposed(T::SfFloat, b"visibilityRange", I::Nums(&[0.0])),
	event_in(T::SfBool, b"set_bind"),
	event_out(T::SfBool, b"isBound"),
];

/// `FontStyle` (§6.20).
const FONT_STYLE: &[Decl] = &[
	field(T::MfString, b"family", I::Strs(&["SERIF"])),
	field(T::SfBool, b"horizontal", I::Bool(true)),
	field(T::MfString, b"justify", I::Strs(&["BEGIN"])),
	field(T::SfString, b"language", I::Strs(&[""])),
	field(T::SfBool, b"leftToRight", I::Bool(true)),
	field(T::SfFloat, b"size", I::Nums(&[1.0])),
	field(T::SfFloat, b"spacing", I::Nums(&[1.0])),
	field(T::SfString, b"style", I::Strs(&["PLAIN"])),
	field(T::SfBool, b"topToBottom", I::Bool(true)),
];

/// `Group` (§6.21).
const GROUP: &[Decl] = &[
	event_in(T::MfNode, b"addChildren"),
	event_in(T::MfNode, b"removeChildren"),
	exposed(T::MfNode, b"children", I::Nodes),
	field(T::SfVec3f, b"bboxCenter", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxSize", I::Nums(&[-1.0, -1.0, -1.0])),
];

/// `ImageTexture` (§6.22).
const IMAGE_TEXTURE: &[Decl] = &[
	exposed(T::MfString, b"url", I::Strs(&[])),
	field(T::SfBool, b"repeatS", I::Bool(true)),
	field(T::SfBool, b"repeatT", I::Bool(true)),
];

/// `IndexedFaceSet` (§6.23).
const INDEXED_FACE_SET: &[Decl] = &[
	event_in(T::MfInt32, b"set_colorIndex"),
	event_in(T::MfInt32, b"set_coordIndex"),
	event_in(T::MfInt32, b"set_normalIndex"),
	event_in(T::MfInt32, b"set_texCoordIndex"),
	exposed(T::SfNode, b"color", I::Nodes),
	exposed(T::SfNode, b"coord", I::Nodes),
	exposed(T::SfNode, b"normal", I::Nodes),
	exposed(T::SfNode, b"texCoord", I::Nodes),
	field(T::SfBool, b"ccw", I::Bool(true)),
	field(T::MfInt32, b"colorIndex", I::Nums(&[])),
	field(T::SfBool, b"colorPerVertex", I::Bool(true)),
	field(T::SfBool, b"convex", I::Bool(true)),
	field(T::MfInt32, b"coordIndex", I::Nums(&[])),
	field(T::SfFloat, b"creaseAngle", I::Nums(&[0.0])),
	field(T::MfInt32, b"normalIndex", I::Nums(&[])),
	field(T::SfBool, b"normalPerVertex", I::Bool(true)),
	field(T::SfBool, b"solid", I::Bool(true)),
	field(T::MfInt32, b"texCoordIndex", I::Nums(&[])),
];

/// `IndexedLineSet` (§6.24).
const INDEXED_LINE_SET: &[Decl] = &[
	event_in(T::MfInt32, b"set_colorIndex"),
	event_in(T::MfInt32, b"set_coordIndex"),
	exposed(T::SfNode, b"color", I::Nodes),
	exposed(T::SfNode, b"coord", I::Nodes),
	field(T::MfInt32, b"colorIndex", I::Nums(&[])),
	field(T::SfBool, b"colorPerVertex", I::Bool(true)),
	field(T::MfInt32, b"coordIndex", I::Nums(&[])),
];

/// `Inline` (§6.25).
const INLINE: &[Decl] = &[
	exposed(T::MfString, b"url", I::Strs(&[])),
	field(T::SfVec3f, b"bboxCenter", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxSize", I::Nums(&[-1.0, -1.0, -1.0])),
];

/// `LOD` (§6.26).
const LOD: &[Decl] = &[
	exposed(T::MfNode, b"level", I::Nodes),
	field(T::SfVec3f, b"center", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::MfFloat, b"range", I::Nums(&[])),
];

/// `Material` (§6.27).
const MATERIAL: &[Decl] = &[
	exposed(T::SfFloat, b"ambientIntensity", I::Nums(&[0.2])),
	exposed(T::SfColor, b"diffuseColor", I::Nums(&[0.8, 0.8, 0.8])),
	exposed(T::SfColor, b"emissiveColor", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfFloat, b"shininess", I::Nums(&[0.2])),
	exposed(T::SfColor, b"specularColor", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfFloat, b"transparency", I::Nums(&[0.0])),
];

/// `MovieTexture` (§6.28).
const MOVIE_TEXTURE: &[Decl] = &[
	exposed(T::SfBool, b"loop", I::Bool(false)),
	exposed(T::SfFloat, b"speed", I::Nums(&[1.0])),
	exposed(T::SfTime, b"startTime", I::Nums(&[0.0])),
	exposed(T::SfTime, b"stopTime", I::Nums(&[0.0])),
	exposed(T::MfString, b"url", I::Strs(&[])),
	field(T::SfBool, b"repeatS", I::Bool(true)),
	field(T::SfBool, b"repeatT", I::Bool(true)),
	event_out(T::SfTime, b"duration_changed"),
	event_out(T::SfBool, b"isActive"),
];

/// `NavigationInfo` (§6.29).
const NAVIGATION_INFO: &[Decl] = &[
	event_in(T::SfBool, b"set_bind"),
	exposed(T::MfFloat, b"avatarSize", I::Nums(&[0.25, 1.6, 0.75])),
	exposed(T::SfBool, b"headlight", I::Bool(true)),
	exposed(T::SfFloat, b"speed", I::Nums(&[1.0])),
	exposed(T::MfString, b"type", I::Strs(&["WALK", "ANY"])),
	exposed(T::SfFloat, b"visibilityLimit", I::Nums(&[0.0])),
	event_out(T::SfBool, b"isBound"),
];

/// `Normal` (§6.30).
const NORMAL: &[Decl] = &[exposed(T::MfVec3f, b"vector", I::Nums(&[]))];

/// `NormalInterpolator` (§6.31).
const NORMAL_INTERPOLATOR: &[Decl] = &[
	event_in(T::SfFloat, b"set_fraction"),
	exposed(T::MfFloat, b"key", I::Nums(&[])),
	exposed(T::MfVec3f, b"keyValue", I::Nums(&[])),
	event_out(T::MfVec3f, b"value_changed"),
];

/// `OrientationInterpolator` (§6.32).
const ORIENTATION_INTERPOLATOR: &[Decl] = &[
	event_in(T::SfFloat, b"set_fraction"),
	exposed(T::MfFloat, b"key", I::Nums(&[])),
	exposed(T::MfRotation, b"keyValue", I::Nums(&[])),
	event_out(T::SfRotation, b"value_changed"),
];

/// `PixelTexture` (§6.33).
const PIXEL_TEXTURE: &[Decl] = &[
	exposed(T::SfImage, b"image", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfBool, b"repeatS", I::Bool(true)),
	field(T::SfBool, b"repeatT", I::Bool(true)),
];

/// `PlaneSensor` (§6.34).
const PLANE_SENSOR: &[Decl] = &[
	exposed(T::SfBool, b"autoOffset", I::Bool(true)),
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	exposed(T::SfVec2f, b"maxPosition", I::Nums(&[-1.0, -1.0])),
	exposed(T::SfVec2f, b"minPosition", I::Nums(&[0.0, 0.0])),
	exposed(T::SfVec3f, b"offset", I::Nums(&[0.0, 0.0, 0.0])),
	event_out(T::SfBool, b"isActive"),
	event_out(T::SfVec3f, b"trackPoint_changed"),
	event_out(T::SfVec3f, b"translation_changed"),
];

/// `PointLight` (§6.35).
const POINT_LIGHT: &[Decl] = &[
	exposed(T::SfFloat, b"ambientIntensity", I::Nums(&[0.0])),
	exposed(T::SfVec3f, b"attenuation", I::Nums(&[1.0, 0.0, 0.0])),
	exposed(T::SfColor, b"color", I::Nums(&[1.0, 1.0, 1.0])),
	exposed(T::SfFloat, b"intensity", I::Nums(&[1.0])),
	exposed(T::SfVec3f, b"location", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfBool, b"on", I::Bool(true)),
	exposed(T::SfFloat, b"radius", I::Nums(&[100.0])),
];

/// `PointSet` (§6.36).
const POINT_SET: &[Decl] =
	&[exposed(T::SfNode, b"color", I::Nodes), exposed(T::SfNode, b"coord", I::Nodes)];

/// `PositionInterpolator` (§6.37).
const POSITION_INTERPOLATOR: &[Decl] = &[
	event_in(T::SfFloat, b"set_fraction"),
	exposed(T::MfFloat, b"key", I::Nums(&[])),
	exposed(T::MfVec3f, b"keyValue", I::Nums(&[])),
	event_out(T::SfVec3f, b"value_changed"),
];

/// `ProximitySensor` (§6.38).
const PROXIMITY_SENSOR: &[Decl] = &[
	exposed(T::SfVec3f, b"center", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfVec3f, b"size", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	event_out(T::SfBool, b"isActive"),
	event_out(T::SfVec3f, b"position_changed"),
	event_out(T::SfRotation, b"orientation_changed"),
	event_out(T::SfTime, b"enterTime"),
	event_out(T::SfTime, b"exitTime"),
];

/// `ScalarInterpolator` (§6.39).
const SCALAR_INTERPOLATOR: &[Decl] = &[
	event_in(T::SfFloat, b"set_fraction"),
	exposed(T::MfFloat, b"key", I::Nums(&[])),
	exposed(T::MfFloat, b"keyValue", I::Nums(&[])),
	event_out(T::SfFloat, b"value_changed"),
];

/// `Script` (§6.40).
const SCRIPT: &[Decl] = &[
	exposed(T::MfString, b"url", I::Strs(&[])),
	field(T::SfBool, b"directOutput", I::Bool(false)),
	field(T::SfBool, b"mustEvaluate", I::Bool(false)),
];

/// `Shape` (§6.41).
const SHAPE: &[Decl] =
	&[exposed(T::SfNode, b"appearance", I::Nodes), exposed(T::SfNode, b"geometry", I::Nodes)];

/// `Sound` (§6.42).
const SOUND: &[Decl] = &[
	exposed(T::SfVec3f, b"direction", I::Nums(&[0.0, 0.0, 1.0])),
	exposed(T::SfFloat, b"intensity", I::Nums(&[1.0])),
	exposed(T::SfVec3f, b"location", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfFloat, b"maxBack", I::Nums(&[10.0])),
	exposed(T::SfFloat, b"maxFront", I::Nums(&[10.0])),
	exposed(T::SfFloat, b"minBack", I::Nums(&[1.0])),
	exposed(T::SfFloat, b"minFront", I::Nums(&[1.0])),
	exposed(T::SfFloat, b"priority", I::Nums(&[0.0])),
	exposed(T::SfNode, b"source", I::Nodes),
	field(T::SfBool, b"spatialize", I::Bool(true)),
];

/// `Sphere` (§6.43).
const SPHERE: &[Decl] = &[field(T::SfFloat, b"radius", I::Nums(&[1.0]))];

/// `SphereSensor` (§6.44).
const SPHERE_SENSOR: &[Decl] = &[
	exposed(T::SfBool, b"autoOffset", I::Bool(true)),
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	exposed(T::SfRotation, b"offset", I::Nums(&[0.0, 1.0, 0.0, 0.0])),
	event_out(T::SfBool, b"isActive"),
	event_out(T::SfRotation, b"rotation_changed"),
	event_out(T::SfVec3f, b"trackPoint_changed"),
];

/// `SpotLight` (§6.45).
const SPOT_LIGHT: &[Decl] = &[
	exposed(T::SfFloat, b"ambientIntensity", I::Nums(&[0.0])),
	exposed(T::SfVec3f, b"attenuation", I::Nums(&[1.0, 0.0, 0.0])),
	exposed(T::SfFloat, b"beamWidth", I::Nums(&[FRAC_PI_2])),
	exposed(T::SfColor, b"color", I::Nums(&[1.0, 1.0, 1.0])),
	exposed(T::SfFloat, b"cutOffAngle", I::Nums(&[FRAC_PI_4])),
	exposed(T::SfVec3f, b"direction", I::Nums(&[0.0, 0.0, -1.0])),
	exposed(T::SfFloat, b"intensity", I::Nums(&[1.0])),
	exposed(T::SfVec3f, b"location", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfBool, b"on", I::Bool(true)),
	exposed(T::SfFloat, b"radius", I::Nums(&[100.0])),
];

/// `Switch` (§6.46).
const SWITCH: &[Decl] = &[
	exposed(T::MfNode, b"choice", I::Nodes),
	exposed(T::SfInt32, b"whichChoice", I::Nums(&[-1.0])),
];

/// `Text` (§6.47).
const TEXT: &[Decl] = &[
	exposed(T::MfString, b"string", I::Strs(&[])),
	exposed(T::SfNode, b"fontStyle", I::Nodes),
	exposed(T::MfFloat, b"length", I::Nums(&[])),
	exposed(T::SfFloat, b"maxExtent", I::Nums(&[0.0])),
];

/// `TextureCoordinate` (§6.48).
const TEXTURE_COORDINATE: &[Decl] = &[exposed(T::MfVec2f, b"point", I::Nums(&[]))];

/// `TextureTransform` (§6.49).
const TEXTURE_TRANSFORM: &[Decl] = &[
	exposed(T::SfVec2f, b"center", I::Nums(&[0.0, 0.0])),
	exposed(T::SfFloat, b"rotation", I::Nums(&[0.0])),
	exposed(T::SfVec2f, b"scale", I::Nums(&[1.0, 1.0])),
	exposed(T::SfVec2f, b"translation", I::Nums(&[0.0, 0.0])),
];

/// `TimeSensor` (§6.50).
const TIME_SENSOR: &[Decl] = &[
	exposed(T::SfTime, b"cycleInterval", I::Nums(&[1.0])),
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	exposed(T::SfBool, b"loop", I::Bool(false)),
	exposed(T::SfTime, b"startTime", I::Nums(&[0.0])),
	exposed(T::SfTime, b"stopTime", I::Nums(&[0.0])),
	event_out(T::SfTime, b"cycleTime"),
	event_out(T::SfFloat, b"fraction_changed"),
	event_out(T::SfBool, b"isActive"),
	event_out(T::SfTime, b"time"),
];

/// `TouchSensor` (§6.51).
const TOUCH_SENSOR: &[Decl] = &[
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	event_out(T::SfVec3f, b"hitNormal_changed"),
	event_out(T::SfVec3f, b"hitPoint_changed"),
	event_out(T::SfVec2f, b"hitTexCoord_changed"),
	event_out(T::SfBool, b"isActive"),
	event_out(T::SfBool, b"isOver"),
	event_out(T::SfTime, b"touchTime"),
];

/// `Transform` (§6.52).
const TRANSFORM: &[Decl] = &[
	event_in(T::MfNode, b"addChildren"),
	event_in(T::MfNode, b"removeChildren"),
	exposed(T::SfVec3f, b"center", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::MfNode, b"children", I::Nodes),
	exposed(T::SfRotation, b"rotation", I::Nums(&[0.0, 0.0, 1.0, 0.0])),
	exposed(T::SfVec3f, b"scale", I::Nums(&[1.0, 1.0, 1.0])),
	exposed(T::SfRotation, b"scaleOrientation", I::Nums(&[0.0, 0.0, 1.0, 0.0])),
	exposed(T::SfVec3f, b"translation", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxCenter", I::Nums(&[0.0, 0.0, 0.0])),
	field(T::SfVec3f, b"bboxSize", I::Nums(&[-1.0, -1.0, -1.0])),
];

/// `Viewpoint` (§6.53).
const VIEWPOINT: &[Decl] = &[
	event_in(T::SfBool, b"set_bind"),
	exposed(T::SfFloat, b"fieldOfView", I::Nums(&[FRAC_PI_4])),
	exposed(T::SfBool, b"jump", I::Bool(true)),
	exposed(T::SfRotation, b"orientation", I::Nums(&[0.0, 0.0, 1.0, 0.0])),
	exposed(T::SfVec3f, b"position", I::Nums(&[0.0, 0.0, 10.0])),
	field(T::SfString, b"description", I::Strs(&[""])),
	event_out(T::SfTime, b"bindTime"),
	event_out(T::SfBool, b"isBound"),
];

/// `VisibilitySensor` (§6.54).
const VISIBILITY_SENSOR: &[Decl] = &[
	exposed(T::SfVec3f, b"center", I::Nums(&[0.0, 0.0, 0.0])),
	exposed(T::SfBool, b"enabled", I::Bool(true)),
	exposed(T::SfVec3f, b"size", I::Nums(&[0.0, 0.0, 0.0])),
	event_out(T::SfTime, b"enterTime"),
	event_out(T::SfTime, b"exitTime"),
	event_out(T::SfBool, b"isActive"),
];

/// `WorldInfo` (§6.55).
const WORLD_INFO: &[Decl] =
	&[field(T::MfString, b"info", I::Strs(&[])), field(T::SfString, b"title", I::Strs(&[""]))];

/// Every standard node type, in the order of §6.
#[cfg(test)]
const STANDARD: [&[u8]; 54] = [
	b"Anchor",
	b"Appearance",
	b"AudioClip",
	b"Background",
	b"Billboard",
	b"Box",
	b"Collision",
	b"Color",
	b"ColorInterpolator",
	b"Cone",
	b"Coordinate",
	b"CoordinateInterpolator",
	b"Cylinder",
	b"CylinderSensor",
	b"DirectionalLight",
	b"ElevationGrid",
	b"Extrusion",
	b"Fog",
	b"FontStyle",
	b"Group",
	b"ImageTexture",
	b"IndexedFaceSet",
	b"IndexedLineSet",
	b"Inline",
	b"LOD",
	b"Material",
	b"MovieTexture",
	b"NavigationInfo",
	b"Normal",
	b"NormalInterpolator",
	b"OrientationInterpolator",
	b"PixelTexture",
	b"PlaneSensor",
	b"PointLight",
	b"PointSet",
	b"PositionInterpolator",
	b"ProximitySensor",
	b"ScalarInterpolator",
	b"Script",
	b"Shape",
	b"Sound",
	b"Sphere",
	b"SphereSensor",
	b"SpotLight",
	b"Switch",
	b"Text",
	b"TextureCoordinate",
	b"TextureTransform",
	b"TimeSensor",
	b"TouchSensor",
	b"Transform",
	b"Viewpoint",
	b"VisibilitySensor",
	b"WorldInfo",
];

/// The declarations of standard node type `kind` (`Transform` …); None for
/// other types.
pub const fn standard(kind: &[u8]) -> Option<&'static [Decl]> {
	Some(match kind {
		b"Anchor" => ANCHOR,
		b"Appearance" => APPEARANCE,
		b"AudioClip" => AUDIO_CLIP,
		b"Background" => BACKGROUND,
		b"Billboard" => BILLBOARD,
		b"Box" => BOX,
		b"Collision" => COLLISION,
		b"Color" => COLOR,
		b"ColorInterpolator" => COLOR_INTERPOLATOR,
		b"Cone" => CONE,
		b"Coordinate" => COORDINATE,
		b"CoordinateInterpolator" => COORDINATE_INTERPOLATOR,
		b"Cylinder" => CYLINDER,
		b"CylinderSensor" => CYLINDER_SENSOR,
		b"DirectionalLight" => DIRECTIONAL_LIGHT,
		b"ElevationGrid" => ELEVATION_GRID,
		b"Extrusion" => EXTRUSION,
		b"Fog" => FOG,
		b"FontStyle" => FONT_STYLE,
		b"Group" => GROUP,
		b"ImageTexture" => IMAGE_TEXTURE,
		b"IndexedFaceSet" => INDEXED_FACE_SET,
		b"IndexedLineSet" => INDEXED_LINE_SET,
		b"Inline" => INLINE,
		b"LOD" => LOD,
		b"Material" => MATERIAL,
		b"MovieTexture" => MOVIE_TEXTURE,
		b"NavigationInfo" => NAVIGATION_INFO,
		b"Normal" => NORMAL,
		b"NormalInterpolator" => NORMAL_INTERPOLATOR,
		b"OrientationInterpolator" => ORIENTATION_INTERPOLATOR,
		b"PixelTexture" => PIXEL_TEXTURE,
		b"PlaneSensor" => PLANE_SENSOR,
		b"PointLight" => POINT_LIGHT,
		b"PointSet" => POINT_SET,
		b"PositionInterpolator" => POSITION_INTERPOLATOR,
		b"ProximitySensor" => PROXIMITY_SENSOR,
		b"ScalarInterpolator" => SCALAR_INTERPOLATOR,
		b"Script" => SCRIPT,
		b"Shape" => SHAPE,
		b"Sound" => SOUND,
		b"Sphere" => SPHERE,
		b"SphereSensor" => SPHERE_SENSOR,
		b"SpotLight" => SPOT_LIGHT,
		b"Switch" => SWITCH,
		b"Text" => TEXT,
		b"TextureCoordinate" => TEXTURE_COORDINATE,
		b"TextureTransform" => TEXTURE_TRANSFORM,
		b"TimeSensor" => TIME_SENSOR,
		b"TouchSensor" => TOUCH_SENSOR,
		b"Transform" => TRANSFORM,
		b"Viewpoint" => VIEWPOINT,
		b"VisibilitySensor" => VISIBILITY_SENSOR,
		b"WorldInfo" => WORLD_INFO,
		_ => return None,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_standard_type_resolves_without_duplicate_names() {
		for kind in STANDARD {
			let decls = standard(kind).expect("standard type resolves");
			for (i, decl) in decls.iter().enumerate() {
				assert_eq!(decls.find(decl.name), Some(i), "{:?}", decl.name);
			}
		}
		assert!(standard(b"Transformer").is_none());
	}

	#[test]
	fn events_resolve_aliases_and_defaults_match_the_spec() {
		let transform = standard(b"Transform").unwrap();
		let translation = transform.find(b"translation");
		assert!(translation.is_some());
		assert_eq!(transform.event(b"set_translation", Direction::In), translation);
		assert_eq!(transform.event(b"translation_changed", Direction::Out), translation);
		assert_eq!(transform.event(b"children_changed", Direction::Out), transform.find(b"children"),);
		assert_eq!(transform.event(b"addChildren", Direction::Out), None);

		let time = standard(b"TimeSensor").unwrap();
		let fraction = time.event(b"fraction_changed", Direction::Out).unwrap();
		assert_eq!(time[fraction].name, b"fraction_changed");
		assert_eq!(time[fraction].access, Access::EventOut);
		assert_eq!(default(time, b"cycleInterval"), Initial::Nums(&[1.0]));
		assert_eq!(default(time, b"loop"), Initial::Bool(false));

		let cube = standard(b"Box").unwrap();
		assert!(cube.find(b"size").is_some());
		assert_eq!(cube.event(b"size", Direction::In), None);
		assert_eq!(cube.event(b"size", Direction::Out), None);
		assert_eq!(cube.event(b"set_size", Direction::In), None);
		assert_eq!(cube.event(b"size_changed", Direction::Out), None);

		let view = standard(b"Viewpoint").unwrap();
		assert_eq!(default(view, b"position"), Initial::Nums(&[0.0, 0.0, 10.0]));
		assert_eq!(default(view, b"fieldOfView"), Initial::Nums(&[FRAC_PI_4]));
		let nav = standard(b"NavigationInfo").unwrap();
		assert_eq!(default(nav, b"type"), Initial::Strs(&["WALK", "ANY"]));
		assert_eq!(default(nav, b"avatarSize"), Initial::Nums(&[0.25, 1.6, 0.75]));
	}

	/// The default of `decls`' declaration `name`.
	fn default(decls: &[Decl], name: &[u8]) -> Initial {
		decls[decls.find(name).unwrap()].initial
	}
}
