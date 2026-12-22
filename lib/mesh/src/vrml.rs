//! VRML97 (VRML 2.0, UTF-8) scenes, and X3D ClassicVRML files using the same
//! nodes: a live [`World`] and the [`Mesh`] it draws as.
//!
//! The file parses into a node tree (`syntax`) and becomes a [`World`]: an
//! arena of nodes holding every standard node type's fields (§6, defaults
//! from `interface`), prototype instances with their whole bodies (the first
//! node draws, §4.8.3) and their `IS` links, `Script` declarations (scripts
//! are not run), the routes of every name scope (`set_` and `_changed`
//! optional, types checked, §4.10.2), and `EXTERNPROTO` implementations found
//! in the [`crate::Files`] (unknown files listed in [`Mesh::requires`], remote
//! urls never fetched; until found, instances draw nothing).
//!
//! The scene graph is walked (`eval`): `Transform` (full VRML97
//! composition), `Group`, `Anchor` and `Collision` (children; a proxy is not
//! drawn), `Billboard` (turned to face the viewer each frame, §6.6), `Switch`
//! and `LOD` (the level by the viewer's distance each frame, §6.26; without
//! ranges, the first). Geometry hangs from rig nodes ([`Mesh::rig`]) where a
//! frame can change at runtime; static scenes have none. Each `Shape`'s
//! geometry (`geometry`, `text`) goes into the shared vertex arrays; normals
//! (given, or generated per `creaseAngle` in the geometry's own coordinates)
//! go through the inverse transpose. Each `Inline` with a local url becomes
//! one of [`Mesh::inlines`]; the viewer parses it and attaches it
//! ([`World::attach`]) in its own name scope.
//!
//! Bindable nodes (`Viewpoint`, `NavigationInfo`, `Background`, `Fog`): the
//! first of each type in read order binds at load, wherever it is in the
//! scene graph (unchosen `Switch` choices, other `LOD` levels and prototype
//! instances included, inlined scenes not, §4.6.10); without one the spec's
//! defaults apply ([`Mesh::viewpoint`] at 0 0 10, [`Mesh::navigation`] WALK
//! with the headlight on, a black sky). [`Mesh::viewpoints`] lists every
//! `Viewpoint` of the file. `NavigationInfo` sizes are scaled by the bound
//! viewpoint's frame (§6.29). The first `WorldInfo` is [`Mesh::info`].
//!
//! Lights ([`crate::Environment`]): `DirectionalLight`, `PointLight` and
//! `SpotLight` in their own frames (reach and falloff exact under any scale)
//! and the bound `NavigationInfo`'s headlight; a `DirectionalLight` lights
//! only its parent group's descendants (§6.16; [`Mesh::scopes`]); lights
//! under choices and levels not drawn are off. A scene with no light is lit
//! by its headlight alone.
//!
//! Materials: a `Shape` with a `Material` becomes a lit material (diffuse,
//! specular, shininess · 128, ambientIntensity, 1 − transparency, emissive);
//! its `Color` node replaces the diffuse color (the diffuse becomes white, as
//! VRML97 lighting prescribes). Without a `Material` lighting is off: a white
//! unlit material, its colors as written. Lines and points are unlit and
//! opaque (Table 4.5) in their emissive color (or their `Color` node).
//! `solid` faces (and the closed primitives) are one-sided. Materials that
//! look the same are shared, so shapes sharing a look merge into one part;
//! the name is the `Material`'s `DEF` name, else `vrml<N>`. A `Material`
//! that routes reach keeps its own material ([`crate::Material::dynamic`]).
//!
//! Textures: an `ImageTexture`'s urls that are not remote (as written, in
//! order), or a `PixelTexture`'s image, with `repeatS`/`repeatT` FALSE
//! clamping; the material keeps its authored diffuse and transparency and
//! the map composes per VRML97 ([`crate::Blend::Vrml`]) once the image
//! loads. A `MovieTexture` is not decoded (untextured). An
//! `Appearance.textureTransform` moves every texture coordinate.
//!
//! Events (`events`, §4.10): sensors, time and the viewer start cascades
//! along the routes and through prototype interfaces (`IS`, §4.8.3), all
//! at one timestamp, each eventOut sending at most once per timestamp
//! (which breaks loops). Exposed fields take and pass on what arrives;
//! `set_x` eventIns set their field `x`; interpolators (`interpolate`,
//! §4.6.8: HSV colours, shortest-arc orientations and normals) evaluate
//! `set_fraction`; `addChildren`/`removeChildren` regroup (§4.6.5);
//! `set_bind` moves bindable nodes on their stacks with `isBound` and
//! `bindTime` (§4.6.10), a `Viewpoint` jumping or keeping the view per its
//! `jump` and un-jumping to the view stored with it (§6.53); a bound node
//! removed from the scene graph is unbound. Time-dependent nodes (`time`,
//! §4.6.9): `TimeSensor` (§6.50) with its read-time, `stopTime`, `loop`,
//! `enabled` and ignored-while-active rules; `AudioClip` and
//! `MovieTexture` never load, so they send `duration_changed` −1 and run
//! only while looping. Sensors (`sensors`, §4.6.7): `ProximitySensor`
//! (enter and exit times interpolated along the viewer's move, position
//! and orientation in its frame, the union of its instances),
//! `VisibilitySensor` (its box against the view volume), and the pointer's
//! `TouchSensor`, `PlaneSensor`, `CylinderSensor`, `SphereSensor` and
//! `Anchor` ([`World::pointer`]: the lowest enabled sensors above the
//! first hit take it, a press grabs it until the release; `offset`,
//! `autoOffset`, minimum and maximum per §6.15, §6.34, §6.44). An `Anchor`
//! acts on release over its geometry: `#name` binds that `Viewpoint`
//! (jumping), a local file becomes an [`Action::Open`] (`file.wrl#name`
//! with the viewpoint's name). `Collision` (§6.8): [`World::collide`]
//! sweeps the avatar's sphere through the collidable geometry (not
//! `Text`, lines or points, nothing under `collide` FALSE, a `proxy`
//! instead of the children) and fires `collideTime`, as the first tick
//! does where the avatar starts; [`World::ground`] measures down to it
//! along [`World::down`]. [`World::pick`] finds the shape instance under a
//! ray (`pick`): every triangle maps back to its shape instance's path.
//!
//! Runtime: what events set reaches the [`Pose`] at [`World::tick`]: rig
//! matrices, dynamic materials, re-tessellated vertices ([`Patch`]; a
//! changing `TextureTransform` re-maps its shapes' texture coordinates this
//! way) when a shape's vertex count and indices hold, else a re-derived
//! mesh ([`Pose::rebuilt`], [`World::generation`]); and lights, fog,
//! background, the bound viewpoint and navigation. Shapes whose geometry
//! routes reach keep a vertex per corner so their counts do not depend on
//! the values. [`World::animating`] says whether to keep ticking.
//!
//! Not done, by design: remote urls (any scheme but `file:`) are never
//! fetched, scripts are not run (they receive events and never send),
//! sound is not played and movies are not decoded; [`Mesh::unsupported`]
//! lists them for the viewer.
//!
//! Limits: every node visit, shape, vertex, index and light counts against
//! the scene's budgets (checked before geometry is built); past one the walk
//! stops, keeping what it emitted, and counts a skip. Non-finite positions,
//! normals or texture coordinates (numbers beyond `f32`, degenerate
//! transforms) skip the faces, lines or points they touch. A node used in
//! several places (`USE`) is placed, for binding, where it is first met;
//! inside choices and levels that never draw, frames are
//! taken as read (routes there do not move them). A `Background` under a
//! moving frame turns with that frame's rotation part (its columns made
//! orthonormal). Inlined scenes' viewpoints are neither bound at load nor
//! listed in [`Mesh::viewpoints`]. Events are sampled at ticks: a
//! time-dependent node that would start and finish between two ticks (or
//! before the read) sends nothing, one stopped and started again at the
//! same timestamp starts at the next (its `isActive` already sent), and a
//! viewer crossing a `ProximitySensor`'s box between two ticks is not
//! seen. A drag off a `CylinderSensor`'s cylinder or a `SphereSensor`'s
//! sphere maps the bearing's point nearest the axis (centre) onto it; a
//! `PlaneSensor` bearing parallel to or away from its plane sends nothing.
//! Lines and points are not picked. `hitTexCoord_changed` is the texture
//! coordinate the shape's texture is drawn with (its `TextureTransform`
//! applied; 0 0 for untextured shapes). An `Anchor`'s `#name` finds the
//! `Viewpoint` of that `DEF` name in the anchor's own file (or inlined
//! scene) first, without prototype name scopes.
//!
//! Streaming (partial input): what has arrived is evaluated; indexed sets
//! keep the faces and polylines their −1 closed, other geometry, textures,
//! lights, bindable nodes and inlines appear once their `}` arrived. Stats:
//! `faces` counts source faces and the faces of tessellated primitives.

mod eval;
mod events;
mod geometry;
pub(crate) mod interface;
mod interpolate;
mod pick;
mod sensors;
mod syntax;
#[cfg(test)]
mod tests;
mod text;
mod time;
mod world;

pub use self::{
	interface::{Access, Direction, FieldType},
	world::{
		Action, BoundView, Declared, Hit, Link, NodeId, NodeRef, Patch, Pointer, Pose, Route, Stacks,
		Value, Viewer, World,
	},
};
use crate::{Error, Files, Input, Mesh};

/// A VRML version a header line names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
	/// `#VRML V1.0`: not supported.
	One,
	/// `#VRML V2.0` (VRML97).
	Two,
	/// `#X3D V3.x` or `#X3D V4.x`: X3D's ClassicVRML encoding, read as
	/// VRML97 (X3D-only nodes count as unknown).
	X3d,
}

/// The version the `#VRML` or `#X3D` header at the start of `head` names.
pub fn header(head: &[u8]) -> Option<Version> {
	let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
	if head.starts_with(b"#VRML V2.0") {
		Some(Version::Two)
	} else if head.starts_with(b"#VRML V1.0") {
		Some(Version::One)
	} else if head.starts_with(b"#X3D V3.") || head.starts_with(b"#X3D V4.") {
		Some(Version::X3d)
	} else {
		None
	}
}

/// Parses VRML97 `bytes` (a header is optional) into the mesh its world
/// draws as at load.
pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Mesh, Error> {
	World::parse(bytes, input, files).map(World::into_mesh)
}

/// Whether a url names a remote resource by its scheme (`http:`, `https:`,
/// `ftp:` …; never fetched) rather than a local file (a path, or a `file:`
/// url, which [`crate::resolve`] reads as a path). A one-letter scheme is a
/// drive letter (`C:`), a path.
fn remote(url: &str) -> bool {
	let url = url.trim_start().as_bytes();
	let scheme = url
		.iter()
		.take_while(|&&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
		.count();
	scheme >= 2
		&& url[0].is_ascii_alphabetic()
		&& url.get(scheme) == Some(&b':')
		&& !url[..scheme].eq_ignore_ascii_case(b"file")
}
