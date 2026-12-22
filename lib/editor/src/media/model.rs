//! [`ModelView`]: the 3D model block's viewer (OBJ, PLY, VRML97 and X3D
//! Classic, STL, glTF and GLB, FBX, USD and USDZ, 3DS; plain or
//! gzip-compressed).
//!
//! DOM: `.ed-mdl` holds the stage `.ed-mdl-stage` (a
//! [`ModelStage`] capturing the wheel: `role=img`, focusable), the loading
//! placeholder `.ed-mdl-ph` (after 50 ms), the error line `.ed-mdl-err` and
//! the `ⓘ` popover `.ed-info.ed-mdl-info` when open. Its toolbar controls
//! (`.ed-mdl-tools`: the navigation mode control `.ed-mdl-nav` when a VRML
//! world allows several modes, Reset view and `ⓘ`) sit in the file view's
//! tools slot; driven by a finger ([`ModelView::set_touch`]), `.ed-mdl-pill`
//! there too: `⌂` and one chip cycling the navigation modes.
//!
//! Loading: the file inflates (gzip) and parses on a worker
//! ([`aiden_archive::gzip::inflate`], then [`aiden_mesh::parse`] in the
//! format its first bytes prove, else its extension says, else OBJ; then
//! [`build`]) and shows at once in the stage's base color, with any pixels it
//! embeds. A VRML scene parses into a [`World`] the stage runs
//! ([`ModelStage::show_world`]: time, sensors, `Anchor`s, navigation and
//! viewpoint binding), `Text` drawn with the app's fonts ([`ModelFonts`]).
//! Then what it names loads through the host's assets
//! ([`EditorAction::Asset`], paths relative to the file's folder, `\` read as
//! `/`):
//!
//! - each file the parse needs beside the model ([`Mesh::requires`]: glTF
//!   buffers, USD layers, VRML `EXTERNPROTO` files, an inlined scene's too),
//!   read into its [`Files`] (or marked absent) and the model parsed again on a
//!   worker with them once every one asked is answered, until a parse needs
//!   nothing new: at most [`MAX_FILES`] files, [`MAX_FILE_BYTES`] together,
//!   [`MAX_ROUNDS`] parses; reloading the same file keeps those read;
//! - each MTL library, applied in the order the file names them whatever order
//!   they arrive in ([`Mesh::apply_library`]: the first definition of a
//!   material wins; a library that cannot be read is passed over);
//! - each VRML `Inline` scene, parsed on a worker and attached under its
//!   `Inline` node ([`World::attach`]), then its own inlines: at most
//!   [`MAX_INLINES`] files, [`MAX_DEPTH`] deep, never a file inside itself;
//! - each map a material names, in every slot (relative to the library that
//!   defined it), and each face of a VRML `Background` panorama, its candidate
//!   files tried in order until one loads and decodes (premultiplied, on a
//!   worker; formats without a signature, like TGA, by extension), then the
//!   file name alone in the model's folder, lowercased and in a `textures`
//!   folder there (tools write paths of the author's disk); `http:` and other
//!   URLs are not fetched. Images the model carries encoded (GLB, `data:` URIs,
//!   USDZ entries) decode on a worker too; one image serves every slot and
//!   material naming it.
//!
//! Every arrival rebuilds the model (on a worker; a VRML scene on its stage,
//! its images by url) and the stage shows it; files that cannot be read are
//! facts in the popover, never errors — those parts keep fallback colors.
//! Remote urls are never fetched. A reload keeps the camera: the stage
//! reframes only when the bounds change.
//!
//! The popover: the `WorldInfo` title (else the file's name) and notes, the
//! counts, the navigation mode, the viewpoints a person can pick (those
//! with a description; a click binds one), the materials, what did not load
//! (remote urls among them) and what is not shown (scripts, movies, sound,
//! text without a font, lights past the GPU's).
//!
//! An activated `Anchor` opens its file through the host
//! ([`EditorAction::Open`], relative to the model's folder, carrying
//! the viewpoint `file.wrl#name` names); [`ModelView::show_viewpoint`] binds
//! such a viewpoint in the file it opened.
//!
//! Keys, while the model has focus: the stage's (drag or arrows orbit,
//! ⇧ pans, `+`/`−` zoom, `0`/Home or a double-click flies home, `N` the
//! navigation mode), `i` for the popover and Esc to close it.

use std::{borrow::Cow, path::Path, sync::Arc};

use aiden_code::{
	CodePolicy, Feel, OpenTarget, within,
	work::{self, Budget, Handle, Task},
};
use aiden_color::Rgba;
use aiden_hash::HashSet;
use aiden_icons::Icon;
use aiden_kit::{IconButton, Segmented, SegmentedAction, decorative_icon};
use aiden_math::Size;
use aiden_mesh::{
	Files, Format, Input, Map, MapSource, Mesh, Resource, Slot,
	vrml::{Action, World},
};
use aiden_model::{
	Built, MAX_MODEL_LIGHTS, ModelFonts, ModelStage, Navigate, Texture, Textures, Wheel, build,
};
use aiden_thread::Wake;
use aiden_ui::{
	Document, Event, EventKind, InlineStyle, Key, Modifiers, NodeId, Tag,
	css::Property as P,
	top_layer::{InputTrap, LayerTier},
	ui,
};

use crate::{EditorAction, host::with_state, human_size};

/// How long a load may run before its placeholder shows (ms).
const PLACEHOLDER_MS: f64 = 50.0;
/// Widest texture kept (px): larger diffuse maps are halved down to it.
const TEXTURE_MAX_PX: u32 = 4096;
/// Most inlined scene files (VRML `Inline`) one model loads.
const MAX_INLINES: usize = 64;
/// Deepest `Inline` nesting followed (the file's own inlines: 1).
const MAX_DEPTH: usize = 8;
/// Most files one model's parses ask for beside it (glTF buffers, USD
/// layers).
const MAX_FILES: usize = 512;
/// Most bytes of those files together.
const MAX_FILE_BYTES: u64 = 2 << 30;
/// Most parses of one model as the files it needs arrive (the first
/// included): USD layers naming layers naming layers.
const MAX_ROUNDS: usize = 16;
/// Map slots per material.
const SLOTS: usize = Slot::ALL.len();

/// What the status facts show for a model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelFacts {
	/// `OBJ`, `PLY`, `VRML`, `STL`, `glTF`, `FBX`, `USD`, `USDZ` or `3DS`
	/// ([`Format::label`]): the format it parsed as, told by its content
	/// before its name (empty before it parsed).
	pub format:    &'static str,
	/// Vertices in the file.
	pub vertices:  usize,
	/// Faces in the file.
	pub faces:     usize,
	/// Triangles drawn (faces triangulated).
	pub triangles: usize,
	/// Line segments drawn.
	pub lines:     usize,
	/// Points drawn (a point cloud's vertices).
	pub points:    usize,
	/// The file's size.
	pub bytes:     u64,
}

impl ModelFacts {
	/// `12,345 vertices`.
	pub fn vertex_count(&self) -> String {
		count(self.vertices, "media_model.vertices")
	}

	/// What it draws: `24,576 triangles`, `3,000 points`, or several joined
	/// by ` · `; empty when it draws nothing.
	pub fn primitives(&self) -> String {
		let mut parts = [
			(self.triangles, "media_model.triangles"),
			(self.lines, "media_model.lines"),
			(self.points, "media_model.points"),
		]
		.into_iter()
		.filter(|(n, _)| *n > 0)
		.map(|(n, key)| count(n, key));
		match (parts.next(), parts.next(), parts.next()) {
			(Some(first), Some(second), Some(third)) => {
				aiden_i18n::tr!(
					"media_model.three_primitives",
					first = first,
					second = second,
					third = third
				)
			},
			(Some(first), Some(second), None) => {
				aiden_i18n::tr!("media_model.two_primitives", first = first, second = second)
			},
			(Some(first), ..) => first,
			_ => String::new(),
		}
	}
}

/// `n` with its digits grouped and the noun agreeing: `1 vertex`,
/// `12,345 vertices`.
fn count(n: usize, key: &str) -> String {
	aiden_i18n::tr!(key, count = n, number = aiden_code::find::thousands(n))
}

/// The worker's parse: the format it read, the mesh, the VRML scene it
/// came from (the stage runs it; inlines attach to it), and its model drawn
/// without libraries, inlines or image files yet.
type Parsed = Result<(Format, Mesh, Option<World>, Built), String>;

/// Inflates, parses and builds a model file on a worker.
struct Parse {
	/// The file's name (its path).
	name:  String,
	/// The file.
	bytes: Arc<[u8]>,
	/// The files it names beside itself read so far.
	files: Arc<Files>,
}

impl Task for Parse {
	type Out = Parsed;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Parsed>) -> bool {
		let _span = tracing::debug_span!("model_parse", bytes = self.bytes.len()).entered();
		out.push(read(&self.name, &self.bytes, Format::Obj, &self.files).map(
			|(format, mesh, world)| {
				let built = build(&mesh, &Textures::default());
				(format, mesh, world, built)
			},
		));
		true
	}
}

/// Inflates and parses an inlined scene file on a worker.
struct ParseInline {
	/// The file.
	bytes: Arc<[u8]>,
	/// The files read beside the model, by path relative to the inlined
	/// file's folder ([`inline_files`]), and the fonts.
	files: Files,
}

impl Task for ParseInline {
	type Out = Result<World, String>;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		let _span = tracing::debug_span!("model_inline", bytes = self.bytes.len()).entered();
		let parsed = aiden_archive::gzip::inflate(&self.bytes).map_err(|e| e.to_string());
		out.push(parsed.and_then(|bytes| {
			World::parse(&bytes, Input::Complete, &self.files).map_err(|e| e.to_string())
		}));
		true
	}
}

/// Model file `name`'s `bytes` inflated (when gzip) and parsed whole with
/// the `files` beside it, in the format [`format_of`] tells, else
/// `fallback`; a VRML file gives its scene too.
fn read(
	name: &str,
	bytes: &[u8],
	fallback: Format,
	files: &Files,
) -> Result<(Format, Mesh, Option<World>), String> {
	let bytes = aiden_archive::gzip::inflate(bytes).map_err(|e| e.to_string())?;
	let format = format_of(name, &bytes).unwrap_or(fallback);
	if format == Format::Vrml {
		let world = World::parse(&bytes, Input::Complete, files).map_err(|e| e.to_string())?;
		let mesh = world.mesh().clone();
		// A bound Background draws without geometry.
		if mesh.is_empty()
			&& mesh.environment.background.is_none()
			&& mesh.inlines.is_empty()
			&& mesh.requires.is_empty()
		{
			return Err(aiden_mesh::Error::Empty.to_string());
		}
		return Ok((format, mesh, Some(world)));
	}
	let mesh =
		aiden_mesh::parse(format, &bytes, Input::Complete, files).map_err(|e| e.to_string())?;
	Ok((format, mesh, None))
}

/// The format of model file `name` holding `bytes` (inflated): the one its
/// signature proves (PLY, VRML and X3D headers, GLB, FBX, USD, USDZ …) — a
/// PLY named `.obj` is a PLY — else the one its extension names, a trailing
/// `.gz` set aside (`wrz`, `x3dvz`: compressed VRML). None when neither
/// tells (OBJ has no signature, nor binary STL).
fn format_of(name: &str, bytes: &[u8]) -> Option<Format> {
	Format::sniff(bytes).or_else(|| {
		let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
		aiden_filetype::FileType::from_name(file.as_bytes()).and_then(Format::from_file_type)
	})
}

/// Rebuilds the GPU model with the materials and textures loaded so far.
struct Rebuild {
	/// The mesh, its libraries applied and inlines merged.
	mesh:     Arc<Mesh>,
	/// The decoded maps, by material and slot.
	textures: Textures,
}

impl Task for Rebuild {
	type Out = Built;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Built>) -> bool {
		out.push(build(&self.mesh, &self.textures));
		true
	}
}

/// Decodes a map's image premultiplied on a worker.
struct Decode {
	/// The image file.
	bytes: Arc<[u8]>,
	/// Its path or name: the extension (or `data:` MIME type) tells formats
	/// without a signature (TGA).
	name:  String,
}

impl Task for Decode {
	type Out = Result<Texture, String>;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		let _span = tracing::debug_span!("model_texture", bytes = self.bytes.len()).entered();
		out.push(Texture::decode(&self.bytes, &self.name, TEXTURE_MAX_PX));
		true
	}
}

/// Asset requests: paths asked of the host and not answered yet (one
/// request serves everything waiting on a path), and those not sent yet.
#[derive(Default)]
struct Requests {
	/// Asked and not answered.
	pending: HashSet<String>,
	/// Not sent to the host yet.
	queue:   Vec<String>,
}

impl Requests {
	/// Asks for `path` unless it is asked already.
	fn ask(&mut self, path: &str) {
		if self.pending.insert(path.to_owned()) {
			self.queue.push(path.to_owned());
		}
	}

	/// Takes `path`'s answer: whether it was asked.
	fn answered(&mut self, path: &str) -> bool {
		self.pending.remove(path)
	}

	/// Forgets every request (a new load).
	fn clear(&mut self) {
		self.pending.clear();
		self.queue.clear();
	}
}

/// Where an MTL library the file names stands.
enum LibraryState {
	/// Asked, not answered yet.
	Waiting,
	/// In, waiting for the libraries named before it.
	Arrived(String),
	/// Applied to the materials.
	Applied,
	/// Could not be read: why.
	Missing(String),
}

/// An MTL library the file names.
struct Library {
	/// Its path as asked (relative to the file's folder).
	path:  String,
	/// Its state.
	state: LibraryState,
}

/// Where a file the parse needs stands.
enum FileState {
	/// Asked, not answered yet.
	Waiting,
	/// In the model's [`Files`].
	Read,
	/// Not read: why.
	Missing(String),
}

/// A file the parse needs beside the model ([`Mesh::requires`]).
struct Required {
	/// Its path, relative to the model's folder.
	path:  String,
	/// Its state.
	state: FileState,
}

/// Where a map stands.
enum TextureState {
	/// Its current candidate is asked, not answered yet.
	Waiting,
	/// Its current candidate is being decoded.
	Decoding(Handle<Result<Texture, String>>),
	/// In.
	Ready(Texture),
	/// No candidate loaded.
	Missing,
}

/// Where a map's image comes from.
#[derive(PartialEq)]
enum Source {
	/// Files asked of the host, in preference order.
	Files {
		/// The files it may come from (relative to the model's folder):
		/// those the model names, then [`fallbacks`].
		candidates: Vec<String>,
		/// How many of `candidates` the model names.
		given:      usize,
	},
	/// An image the model carries.
	Encoded {
		/// Its name, as the model gives it.
		name:  String,
		/// The image file.
		bytes: Arc<[u8]>,
	},
}

/// An image some materials' maps name.
struct TextureFile {
	/// Where it comes from.
	source: Source,
	/// The urls of the maps naming it, as the mesh names them: a VRML
	/// scene's images go to the build by url ([`Textures::insert_file`]),
	/// which outlives the scene re-deriving its materials.
	urls:   Vec<String>,
	/// The candidate asked, or loaded.
	at:     usize,
	/// Its state.
	state:  TextureState,
	/// The model's candidates (or its encoded image) that could not be read
	/// or decoded, and why.
	failed: Vec<(String, String)>,
}

impl TextureFile {
	/// The file it shows as: the candidate asked or loaded (the image's
	/// name), else the first the model names.
	fn path(&self) -> &str {
		match &self.source {
			Source::Files { candidates, given } => candidates
				.get(self.at)
				.filter(|_| !matches!(self.state, TextureState::Missing))
				.or_else(|| candidates.first().filter(|_| *given > 0))
				.or_else(|| self.failed.first().map(|(path, _)| path))
				.map_or_default(String::as_str),
			Source::Encoded { name, .. } => name,
		}
	}

	/// The candidate asked or loaded.
	fn candidate(&self) -> Option<&str> {
		match &self.source {
			Source::Files { candidates, .. } => candidates.get(self.at).map(String::as_str),
			Source::Encoded { .. } => None,
		}
	}

	/// Whether it is still on its way.
	const fn pending(&self) -> bool {
		matches!(self.state, TextureState::Waiting | TextureState::Decoding(_))
	}
}

/// Where an inlined scene stands.
enum InlineState {
	/// Its current candidate is asked, not answered yet.
	Waiting,
	/// Its current candidate is being parsed.
	Parsing(Handle<Result<World, String>>),
	/// Merged into the mesh.
	Merged,
	/// Not loaded.
	Missing,
}

/// A scene a VRML `Inline` pulls in.
struct InlineFile {
	/// Index into the mesh's inlines.
	index:      usize,
	/// The files it may come from (relative to the model's folder), in
	/// preference order.
	candidates: Vec<String>,
	/// The candidate asked, or merged.
	at:         usize,
	/// How deep it nests: the model's own inlines are 1.
	depth:      usize,
	/// The files it sits in, outermost (the model) first: a candidate among
	/// them would inline a file into itself.
	chain:      Vec<String>,
	/// Its state.
	state:      InlineState,
	/// Candidates that could not be read or parsed, and why.
	failed:     Vec<(String, String)>,
}

impl InlineFile {
	/// Whether it is still on its way.
	const fn pending(&self) -> bool {
		matches!(self.state, InlineState::Waiting | InlineState::Parsing(_))
	}
}

/// Handle to a mounted [`ModelView`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModelHandle {
	pub(crate) root: NodeId,
}

impl ModelHandle {
	/// Mounts an empty model view into `parent` and its toolbar controls into
	/// `tools`.
	pub fn mount(doc: &mut Document, parent: NodeId, tools: NodeId) -> Self {
		ModelView::mount(doc, parent, tools)
	}

	/// Wraps an already-mounted `.ed-mdl` root node.
	#[must_use]
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// `.ed-mdl`.
	#[must_use]
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// Borrows the mounted [`ModelView`].
	#[must_use]
	pub fn get(self, doc: &Document) -> Option<&ModelView> {
		doc.state(self.root)
	}

	/// Borrows the mounted [`ModelView`] mutably alongside `doc`.
	pub fn with<R>(
		self,
		doc: &mut Document,
		f: impl FnOnce(&mut Document, &mut ModelView) -> R,
	) -> Option<R> {
		with_state::<ModelView, R>(doc, self.root, f)
	}

	/// Advances one frame of the view's tick; see [`ModelView::tick`].
	pub fn tick(self, doc: &mut Document, now: f64) -> bool {
		self.with(doc, |doc, v| v.tick(doc, now)).unwrap_or(false)
	}

	/// Unmounts the view and removes its DOM nodes.
	pub fn unmount(self, doc: &mut Document) {
		if let Some(view) = doc.take_state::<ModelView>(self.root) {
			view.unmount(doc);
		}
	}
}

/// The model view (see the module docs).
pub struct ModelView {
	/// `.ed-mdl`.
	root:         NodeId,
	/// `.ed-mdl-stage`.
	stage_el:     NodeId,
	/// `.ed-mdl-ph`.
	ph:           NodeId,
	/// `.ed-mdl-err`.
	err:          NodeId,
	/// `.ed-mdl-tools`.
	tools:        NodeId,
	/// The `ⓘ` button.
	info_btn:     NodeId,
	/// The open popover.
	popover:      Option<NodeId>,
	/// The popover's viewpoint buttons: index into the scene's viewpoints,
	/// and the button.
	vp_buttons:   Vec<(usize, NodeId)>,
	/// The viewpoint the popover marks bound.
	bound:        Option<usize>,
	/// `.ed-mdl-nav`: the navigation mode control's slot.
	nav_el:       NodeId,
	/// The navigation modes and active mode currently mounted in `nav_el`.
	nav:          Option<(Vec<Navigate>, Navigate)>,
	/// The stage: camera, input and painter.
	stage:        ModelStage,
	/// The file's name (its path).
	name:         String,
	/// The file's size.
	bytes:        u64,
	/// The format it parsed as (None before its first parse landed).
	format:       Option<Format>,
	/// The file's bytes, for parsing again as the files it needs arrive.
	source:       Option<Arc<[u8]>>,
	/// The parse running.
	parse:        Option<Handle<Parsed>>,
	/// The files read beside it that its parses need.
	files:        Arc<Files>,
	/// Their bytes together.
	file_bytes:   u64,
	/// The files its parses needed, in the order asked.
	required:     Vec<Required>,
	/// Parses started for this load.
	rounds:       usize,
	/// A needed file was read since the last parse started.
	grown:        bool,
	/// The rebuild running (models other than VRML scenes, which the stage
	/// rebuilds itself).
	build:        Option<Handle<Built>>,
	/// Materials, textures or inlines changed since the last build started.
	stale:        bool,
	/// The mesh, its loaded libraries applied and inlines merged (a VRML
	/// scene's as its world derived it at load and at each attach).
	mesh:         Option<Arc<Mesh>>,
	/// The libraries the mesh names, in its order.
	libraries:    Vec<Library>,
	/// How many of `libraries` are settled (applied or passed over), in
	/// order.
	applied:      usize,
	/// The images its materials' maps name.
	textures:     Vec<TextureFile>,
	/// Per material, per slot ([`Slot::ALL`] order): its entry in
	/// `textures`.
	texture_of:   Vec<[Option<usize>; SLOTS]>,
	/// Per material: the folder its map paths are relative to (that of the
	/// library defining it; empty: the model's).
	bases:        Vec<String>,
	/// Per panorama face of each VRML `Background` ([`Mesh::backgrounds`],
	/// six apiece): its entry in `textures`.
	face_of:      Vec<Option<usize>>,
	/// The inlined scenes, in the order they were found.
	inlines:      Vec<InlineFile>,
	/// Inlined files asked for so far (at most [`MAX_INLINES`]).
	inline_count: usize,
	/// Asset requests.
	requests:     Requests,
	/// Why it cannot be shown.
	failure:      Option<String>,
	/// The error line says the model shows nothing (its inlines failed).
	hollow:       bool,
	/// The window's waker (from the last load).
	wake:         Wake,
	/// When the load started (ms), until something shows.
	opened:       Option<f64>,
	/// The viewpoint to bind, by name, once the scene parsed (an `Anchor`
	/// to `file.wrl#name` opened this file).
	viewpoint:    Option<String>,
	/// The view's size last tick.
	view:         Size,
	/// In a picture-in-picture glance: home, no input.
	glance:       bool,
	/// The phone's parts ([`ModelView::set_touch`]), mounted the first time
	/// a finger drives the view.
	touch_parts:  Option<TouchParts>,
	/// The pill's `⌂` sent the camera home: it ticks when it lands.
	homing:       bool,
}

/// The phone's parts in the tools slot (the pill there): `⌂` and the
/// navigation chip (`Walk · Fly · Examine`, one tap to the next), which
/// stand for the desktop's icon strip.
#[derive(Clone, Copy, Debug)]
struct TouchParts {
	/// `.ed-mdl-navchip`: the navigation chip.
	nav:   NodeId,
	/// What the chip shows.
	shown: Option<Navigate>,
}

/// What the `ⓘ` sheet shows of a model beyond [`ModelFacts`]: its size and
/// its materials ([`ModelView::details`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelDetails {
	/// The bounds' extent, `7 × 3.9 × 6.5` (`None`: nothing drawn).
	pub size:      Option<String>,
	/// Its materials, in the file's order.
	pub materials: Vec<ModelMaterial>,
}

/// A material as the `ⓘ` sheet lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelMaterial {
	/// Its name.
	pub name:  String,
	/// Its diffuse color, for the swatch (`None`: not defined).
	pub color: Option<[u8; 3]>,
	/// What it shows: its texture's name, `#5C9945`, `embedded image`,
	/// `not defined`, `unlit · …`.
	pub note:  String,
}

impl ModelView {
	/// Mounts an empty view into `parent`, its toolbar controls into `tools`
	/// (the file view's tools slot).
	pub fn mount(doc: &mut Document, parent: NodeId, tools: NodeId) -> ModelHandle {
		let (mut stage_el, mut ph, mut err, mut nav_el) =
			(NodeId::default(), NodeId::default(), NodeId::default(), NodeId::default());
		let root = ui!(retain doc, parent =>
			<div class="ed-mdl">
				<div ref={&mut stage_el} class="ed-mdl-stage" role="img" aria-label={aiden_i18n::tr!("media_model.stage")}/>
				<div ref={&mut ph} class="ed-mdl-ph" aria-hidden="true"/>
				<div ref={&mut err} class="ed-mdl-err" role="status"/>
			</div>
		);
		decorative_icon(doc, Icon::Cube, ph);
		doc.on(root, EventKind::KeyDown, move |doc, ev| key(doc, root, ev));
		let tools_root = ui!(retain doc, tools =>
			<span class="ed-mdl-tools">
				<span ref={&mut nav_el} class="ed-mdl-nav"/>
			</span>
		);
		doc.on_action::<SegmentedAction>(nav_el, move |doc, action| {
			let SegmentedAction::Select(value) = action;
			navigate(doc, root, value);
			true
		});
		let reset_btn = IconButton::default()
			.icon(Icon::Home)
			.label(aiden_i18n::tr!("media_model.reset"))
			.title(aiden_i18n::tr!("media_model.reset_hint"))
			.mount_in(doc, tools_root);
		let info_btn = IconButton::default()
			.icon(Icon::Info)
			.label(aiden_i18n::tr!("media_image.info"))
			.title(aiden_i18n::tr!("media_common.info_hint"))
			.mount_in(doc, tools_root);
		doc.add_class(reset_btn, "ed-mdl-reset");
		doc.add_class(info_btn, "ed-info-btn");
		doc.set_attr(info_btn, "aria-expanded", "false");
		for button in [reset_btn, info_btn] {
			doc.on(button, EventKind::PointerDown, |_, ev| ev.stop());
		}
		doc.on(reset_btn, EventKind::Click, move |doc, _| reset(doc, root));
		doc.on(info_btn, EventKind::Click, move |doc, _| info(doc, root));
		let stage = ModelStage::new(Wheel::Capture);
		stage.mount(doc, stage_el);
		let view = Self {
			root,
			stage_el,
			ph,
			err,
			tools: tools_root,
			info_btn,
			popover: None,
			vp_buttons: Vec::new(),
			bound: None,
			nav_el,
			nav: None,
			stage,
			name: String::new(),
			bytes: 0,
			format: None,
			source: None,
			parse: None,
			files: Arc::default(),
			file_bytes: 0,
			required: Vec::new(),
			rounds: 0,
			grown: false,
			build: None,
			stale: false,
			mesh: None,
			libraries: Vec::new(),
			applied: 0,
			textures: Vec::new(),
			texture_of: Vec::new(),
			bases: Vec::new(),
			face_of: Vec::new(),
			inlines: Vec::new(),
			inline_count: 0,
			requests: Requests::default(),
			failure: None,
			hollow: false,
			wake: Wake::Noop,
			opened: None,
			viewpoint: None,
			view: Size::ZERO,
			glance: false,
			touch_parts: None,
			homing: false,
		};
		doc.set_state(root, view);
		ModelHandle { root }
	}

	/// Whether a finger drives the view (a phone, `.ed.touch`): the tools
	/// slot (the pill there) shows `⌂` and, for a scene with several
	/// navigation modes, one chip cycling them, in place of the desktop's
	/// icon strip (hidden by the phone's stylesheet); orbiting drags
	/// rubber-band at the poles.
	pub fn set_touch(&mut self, doc: &mut Document, on: bool) {
		self.stage.set_elastic(on);
		if !on || self.touch_parts.is_some() {
			return;
		}
		let root = self.root;
		let (mut home, mut nav) = (NodeId::default(), NodeId::default());
		let pill = ui!(retain doc, self.tools =>
			<span class="ed-ph ed-mdl-pill">
				<button ref={&mut home} class="ed-mdl-home" aria-label={aiden_i18n::tr!("media_model.home")}
					on:pointerdown={|_: &mut Document, ev| ev.stop()}
					on:click={move |doc: &mut Document, _| touch_home(doc, root)}/>
				<button ref={&mut nav} class="ed-mdl-navchip" hidden
					on:pointerdown={|_: &mut Document, ev| ev.stop()}
					on:click={move |doc: &mut Document, _| touch_navigate(doc, root)}/>
			</span>
		);
		decorative_icon(doc, Icon::Home, home);
		if let Some(&first) = doc.children(self.tools).first()
			&& first != pill
		{
			doc.insert_before(self.tools, pill, Some(first));
		}
		self.touch_parts = Some(TouchParts { nav, shown: None });
		self.sync_nav(doc);
	}

	/// The size and materials the `ⓘ` sheet lists (empty before it
	/// parsed).
	pub fn details(&self) -> ModelDetails {
		let Some(mesh) = &self.mesh else {
			return ModelDetails::default();
		};
		let materials = mesh
			.materials
			.iter()
			.enumerate()
			.map(|(at, mat)| ModelMaterial {
				name:  mat.name.clone(),
				color: mat.diffuse.filter(|_| mat.defined).map(|[r, g, b]| {
					let [r, g, b, _] = Rgba::new(r, g, b, 1.0).to_rgba8().0;
					[r, g, b]
				}),
				note:  self.material_note(at, mat),
			})
			.collect();
		ModelDetails { size: extent(mesh), materials }
	}

	/// `.ed-mdl`.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// `.ed-mdl-tools`: its toolbar controls (the viewer hides them with
	/// the view).
	pub(super) const fn tools(&self) -> NodeId {
		self.tools
	}

	/// Removes the view and its toolbar controls.
	pub fn unmount(self, doc: &mut Document) {
		for node in [self.root, self.tools].into_iter().chain(self.popover) {
			if doc.contains(node) {
				doc.remove(node);
			}
		}
	}

	/// Flies the camera home, as Reset view does; the turntable stops.
	pub fn reset(&self, doc: &mut Document) {
		self.stage.reset(doc);
	}

	/// Starts or stops the turntable ([`ModelStage::set_spin`]).
	pub fn set_spin(&self, doc: &mut Document, on: bool) {
		self.stage.set_spin(doc, on);
	}

	/// Whether the turntable turns the model.
	pub fn spinning(&self) -> bool {
		self.stage.spinning()
	}

	/// Gives the model keyboard focus.
	pub fn focus(&self, doc: &mut Document) {
		doc.focus(self.stage_el);
	}

	/// Shows `bytes`, the file `name` (its path): inflated when gzip and
	/// parsed on a worker (its content tells the format, else its name),
	/// then what it names asked of the host. `waker` wakes the window as
	/// results land. The camera stays where it is unless the bounds change;
	/// files a parse of the same file read beside it are kept, those that
	/// could not be read are asked again.
	pub fn load(&mut self, doc: &mut Document, bytes: Arc<[u8]>, name: &str, waker: &Wake) {
		let _span = tracing::debug_span!("model_load", name, bytes = bytes.len()).entered();
		self.wake = waker.clone();
		aiden_model::adopt_fonts(&doc.fonts);
		let mut kept = Files::default();
		kept.set_fonts(ModelFonts::shared());
		if self.name == name {
			for (path, bytes) in self.files.iter() {
				kept.insert(path, Arc::clone(bytes));
			}
		}
		self.file_bytes = kept.iter().map(|(_, bytes)| bytes.len() as u64).sum();
		self.files = Arc::new(kept);
		self.required.clear();
		self.rounds = 1;
		self.grown = false;
		name.clone_into(&mut self.name);
		self.bytes = bytes.len() as u64;
		self.failure = None;
		self.hollow = false;
		self.build = None;
		self.stale = false;
		self.libraries.clear();
		self.applied = 0;
		self.textures.clear();
		self.texture_of.clear();
		self.bases.clear();
		self.face_of.clear();
		self.inlines.clear();
		self.inline_count = 0;
		self.requests.clear();
		self.opened = Some(doc.now);
		self.source = Some(Arc::clone(&bytes));
		let task = Parse { name: name.to_owned(), bytes, files: Arc::clone(&self.files) };
		self.parse = Some(work::spawn(task, waker.clone()));
		doc.set_text(self.err, "");
		doc.remove_class(self.err, "on");
		doc.add_class(self.root, "loading");
	}

	/// An asset the view asked for arrived (`Err`: why it could not be
	/// read): a file the parse needs joins its [`Files`] (the model parses
	/// again once every one asked is answered), a library applies to the
	/// materials in its turn, a texture decodes, an inlined scene parses; a
	/// failure moves on to the next candidate file. Answers to anything not
	/// asked are ignored.
	pub fn asset(&mut self, doc: &mut Document, path: &str, bytes: Result<Arc<[u8]>, String>) {
		if !self.requests.answered(path) {
			return;
		}
		let mut needed = false;
		for file in &mut self.required {
			if file.path != path || !matches!(file.state, FileState::Waiting) {
				continue;
			}
			needed = true;
			file.state = match &bytes {
				Ok(bytes) if self.file_bytes + bytes.len() as u64 > MAX_FILE_BYTES => {
					Arc::make_mut(&mut self.files).mark_absent(path);
					FileState::Missing(aiden_i18n::tr!(
						"media_model.file_bytes",
						limit = human_size(MAX_FILE_BYTES)
					))
				},
				Ok(bytes) => {
					tracing::debug!(name = %self.name, file = path, bytes = bytes.len(), "model file read");
					Arc::make_mut(&mut self.files).insert(path, Arc::clone(bytes));
					self.file_bytes += bytes.len() as u64;
					self.grown = true;
					FileState::Read
				},
				Err(why) => {
					tracing::debug!(name = %self.name, file = path, why, "model file missing");
					Arc::make_mut(&mut self.files).mark_absent(path);
					FileState::Missing(why.clone())
				},
			};
		}
		let mut libraries = false;
		for lib in &mut self.libraries {
			if lib.path != path || !matches!(lib.state, LibraryState::Waiting) {
				continue;
			}
			libraries = true;
			lib.state = match &bytes {
				Ok(bytes) => {
					tracing::debug!(name = %self.name, library = path, "material library loaded");
					LibraryState::Arrived(String::from_utf8_lossy(bytes).into_owned())
				},
				Err(why) => {
					tracing::debug!(name = %self.name, library = path, why, "material library missing");
					LibraryState::Missing(why.clone())
				},
			};
		}
		let mut texture_failures = Vec::new();
		for (at, tex) in self.textures.iter_mut().enumerate() {
			if !matches!(tex.state, TextureState::Waiting) || tex.candidate() != Some(path) {
				continue;
			}
			match &bytes {
				Ok(bytes) => {
					let task = Decode { bytes: Arc::clone(bytes), name: path.to_owned() };
					tex.state = TextureState::Decoding(work::spawn(task, self.wake.clone()));
				},
				Err(why) => texture_failures.push((at, why.clone())),
			}
		}
		let mut inline_failures = Vec::new();
		for (at, load) in self.inlines.iter_mut().enumerate() {
			if !matches!(load.state, InlineState::Waiting)
				|| load.candidates.get(load.at).is_none_or(|c| c != path)
			{
				continue;
			}
			match &bytes {
				Ok(bytes) => {
					let files = inline_files(&self.files, &self.required, &folder(path));
					let task = ParseInline { bytes: Arc::clone(bytes), files };
					load.state = InlineState::Parsing(work::spawn(task, self.wake.clone()));
				},
				Err(why) => inline_failures.push((at, why.clone())),
			}
		}
		if libraries {
			self.apply_libraries();
		}
		for (at, why) in texture_failures {
			self.texture_failed(at, why);
		}
		for (at, why) in inline_failures {
			self.inline_failed(at, why);
		}
		if needed {
			self.reparse();
		}
		self.flush(doc);
		self.wake.wake();
	}

	/// Asks for the files a parse needs (`requires`, relative to the model's
	/// folder) that no parse asked for yet, unless the limits say no (a
	/// fact then, and absent to the parses).
	fn ask_files(&mut self, requires: &[String]) {
		for path in requires {
			if self.required.iter().any(|r| r.path == *path) {
				continue;
			}
			let refused = if is_url(path) {
				Some(aiden_i18n::tr!("media_model.remote_files").into_owned())
			} else if self.required.len() >= MAX_FILES {
				Some(aiden_i18n::tr!("media_model.file_count", limit = MAX_FILES))
			} else if self.rounds >= MAX_ROUNDS {
				Some(aiden_i18n::tr!("media_model.file_depth", limit = MAX_ROUNDS))
			} else {
				None
			};
			let state = if let Some(why) = refused {
				tracing::debug!(name = %self.name, file = %path, why, "model file not loaded");
				Arc::make_mut(&mut self.files).mark_absent(path);
				FileState::Missing(why)
			} else {
				self.requests.ask(path);
				FileState::Waiting
			};
			self.required.push(Required { path: path.clone(), state });
		}
	}

	/// Parses the model again with the files read since the last parse
	/// started, once every file asked is answered.
	fn reparse(&mut self) {
		if !self.grown
			|| self.parse.is_some()
			|| self
				.required
				.iter()
				.any(|r| matches!(r.state, FileState::Waiting))
		{
			return;
		}
		let Some(bytes) = &self.source else {
			return;
		};
		self.grown = false;
		self.rounds += 1;
		tracing::debug!(name = %self.name, round = self.rounds, "model parsed again with its files");
		let task = Parse {
			name:  self.name.clone(),
			bytes: Arc::clone(bytes),
			files: Arc::clone(&self.files),
		};
		self.parse = Some(work::spawn(task, self.wake.clone()));
	}

	/// Asks for the libraries the mesh names that are not asked yet (the
	/// mesh only ever appends them).
	fn ask_libraries(&mut self) {
		let Some(mesh) = &self.mesh else {
			return;
		};
		for name in mesh.libraries.iter().skip(self.libraries.len()) {
			let path = resolve("", name);
			self.requests.ask(&path);
			self
				.libraries
				.push(Library { path, state: LibraryState::Waiting });
		}
	}

	/// Applies the libraries that arrived, in the mesh's order, up to the
	/// first still on its way: a library defines the materials no earlier
	/// one did, and their maps resolve from its folder. Then asks for the
	/// maps that names.
	fn apply_libraries(&mut self) {
		while let Some(lib) = self.libraries.get_mut(self.applied) {
			match std::mem::replace(&mut lib.state, LibraryState::Applied) {
				LibraryState::Waiting => {
					lib.state = LibraryState::Waiting;
					break;
				},
				LibraryState::Arrived(text) => {
					if let Some(mesh) = self.mesh.as_mut() {
						let mesh = Arc::make_mut(mesh);
						#[expect(
							clippy::needless_collect,
							reason = "`apply_library` mutates `mesh`, which the filter reads"
						)]
						let undefined: Vec<usize> = (0..mesh.materials.len())
							.filter(|&at| !mesh.materials[at].defined)
							.collect();
						mesh.apply_library(&text);
						let base = folder(&lib.path);
						for at in undefined
							.into_iter()
							.filter(|&at| mesh.materials[at].defined)
						{
							if self.bases.len() <= at {
								self.bases.resize(at + 1, String::new());
							}
							self.bases[at].clone_from(&base);
						}
					}
					tracing::debug!(name = %self.name, library = %lib.path, "material library applied");
					self.stale = true;
				},
				missing @ LibraryState::Missing(_) => lib.state = missing,
				LibraryState::Applied => {},
			}
			self.applied += 1;
		}
		self.ask_textures();
	}

	/// Starts loading the maps of materials, in every slot, and the panorama
	/// faces of every VRML `Background`, not started yet: a map naming files
	/// asks for its first local candidate (relative to the folder of the
	/// library that defined the material), an encoded image decodes. Maps
	/// naming the same files or image share one texture; embedded pixels
	/// need nothing ([`build`] draws them).
	fn ask_textures(&mut self) {
		let Some(mesh) = self.mesh.clone() else {
			return;
		};
		if self.texture_of.len() < mesh.materials.len() {
			self.texture_of.resize(mesh.materials.len(), [None; SLOTS]);
		}
		for (at, m) in mesh.materials.iter().enumerate() {
			for (slot, map) in m.maps() {
				if self.texture_of[at][slot as usize].is_none() {
					let base = self.bases.get(at).cloned().unwrap_or_default();
					self.texture_of[at][slot as usize] = self.texture(map, &base);
				}
			}
		}
		let faces = mesh.backgrounds.iter().flatten();
		self.face_of.resize(mesh.backgrounds.len() * 6, None);
		for (at, map) in faces.enumerate() {
			if let Some(map) = map
				&& self.face_of[at].is_none()
			{
				self.face_of[at] = self.texture(map, "");
			}
		}
	}

	/// The entry in `textures` of `map` (its paths relative to folder
	/// `base`), started now unless a map naming the same files or image
	/// started it; None for embedded pixels.
	fn texture(&mut self, map: &Map, base: &str) -> Option<usize> {
		let (source, remote) = match &map.source {
			MapSource::Files(paths) => {
				let mut candidates: Vec<String> = Vec::with_capacity(paths.len());
				for path in paths.iter().filter(|p| !is_url(p)) {
					let path = resolve(base, path);
					if !candidates.contains(&path) {
						candidates.push(path);
					}
				}
				let given = candidates.len();
				fallbacks(&mut candidates);
				(Source::Files { candidates, given }, paths.first())
			},
			MapSource::Encoded { name, bytes } => {
				let source = Source::Encoded { name: name.clone(), bytes: Arc::clone(bytes) };
				(source, None)
			},
			MapSource::Pixels(_) => return None,
		};
		let urls = match &map.source {
			MapSource::Files(paths) => paths.as_slice(),
			_ => &[],
		};
		if let Some(shared) = self.textures.iter().position(|t| t.source == source) {
			let known = &mut self.textures[shared].urls;
			for url in urls {
				if !known.contains(url) {
					known.push(url.clone());
				}
			}
			return Some(shared);
		}
		let mut tex = TextureFile {
			source,
			urls: urls.to_vec(),
			at: 0,
			state: TextureState::Waiting,
			failed: Vec::new(),
		};
		match (&tex.source, &self.wake) {
			(Source::Files { candidates, .. }, _) => {
				if let Some(path) = candidates.first() {
					self.requests.ask(path);
				} else {
					let why = aiden_i18n::tr!("media_model.remote_images").into_owned();
					tex.failed.push((remote.cloned().unwrap_or_default(), why));
					tex.state = TextureState::Missing;
				}
			},
			(Source::Encoded { name, bytes }, _) => {
				let task = Decode { bytes: Arc::clone(bytes), name: name.clone() };
				tex.state = TextureState::Decoding(work::spawn(task, self.wake.clone()));
			},
		}
		self.textures.push(tex);
		Some(self.textures.len() - 1)
	}

	/// Texture `at`'s current candidate could not be read or decoded
	/// (`why`): the next is asked, or the texture is missing. Only the
	/// failures of the files the model names (not of [`fallbacks`]) and of
	/// encoded images are kept, for the popover.
	fn texture_failed(&mut self, at: usize, why: String) {
		let Some(tex) = self.textures.get_mut(at) else {
			return;
		};
		let Source::Files { candidates, given } = &tex.source else {
			if let Source::Encoded { name, .. } = &tex.source {
				tracing::debug!(name = %self.name, texture = %name, why, "model image not decoded");
				tex.failed.push((name.clone(), why));
			}
			tex.state = TextureState::Missing;
			return;
		};
		if let Some(path) = candidates.get(tex.at) {
			tracing::debug!(name = %self.name, texture = %path, why, "model texture not loaded");
			if tex.at < *given {
				tex.failed.push((path.clone(), why));
			}
		}
		tex.at += 1;
		match candidates.get(tex.at) {
			Some(next) => {
				tex.state = TextureState::Waiting;
				self.requests.ask(next);
			},
			None => tex.state = TextureState::Missing,
		}
	}

	/// Starts loading the mesh's inline `index`, `depth` deep inside the
	/// files `chain`, unless the limits say no (a fact then).
	fn queue_inline(&mut self, index: usize, depth: usize, chain: Vec<String>) {
		let Some(inline) = self.mesh.as_ref().and_then(|m| m.inlines.get(index)) else {
			return;
		};
		let mut candidates: Vec<String> = Vec::with_capacity(inline.urls.len());
		for url in inline.urls.iter().filter(|u| !is_url(u)) {
			let path = resolve("", url);
			if !candidates.contains(&path) {
				candidates.push(path);
			}
		}
		let shown = candidates
			.first()
			.or_else(|| inline.urls.first())
			.cloned()
			.unwrap_or_default();
		let refused = if candidates.is_empty() {
			Some(aiden_i18n::tr!("media_model.remote_scenes").into_owned())
		} else if depth > MAX_DEPTH {
			Some(aiden_i18n::tr!("media_model.inline_depth", limit = MAX_DEPTH))
		} else if self.inline_count >= MAX_INLINES {
			Some(aiden_i18n::tr!("media_model.inline_count", limit = MAX_INLINES))
		} else {
			None
		};
		let mut load = InlineFile {
			index,
			candidates,
			at: 0,
			depth,
			chain,
			state: InlineState::Missing,
			failed: Vec::new(),
		};
		let at = self.inlines.len();
		if let Some(why) = refused {
			tracing::debug!(name = %self.name, inline = %shown, why, "inline not loaded");
			load.failed.push((shown, why));
			self.inlines.push(load);
		} else {
			self.inline_count += 1;
			self.inlines.push(load);
			self.try_inline(at);
		}
	}

	/// Asks for inline `k`'s current candidate, passing over those that
	/// would inline a file into itself; missing when none is left.
	fn try_inline(&mut self, k: usize) {
		let Some(load) = self.inlines.get_mut(k) else {
			return;
		};
		while let Some(path) = load.candidates.get(load.at) {
			if load.chain.contains(path) {
				load
					.failed
					.push((path.clone(), aiden_i18n::tr!("media_model.self_inline").into_owned()));
				load.at += 1;
				continue;
			}
			load.state = InlineState::Waiting;
			self.requests.ask(path);
			return;
		}
		load.state = InlineState::Missing;
	}

	/// Inline `k`'s current candidate could not be read or parsed (`why`):
	/// the next is tried.
	fn inline_failed(&mut self, k: usize, why: String) {
		let Some(load) = self.inlines.get_mut(k) else {
			return;
		};
		if let Some(path) = load.candidates.get(load.at) {
			tracing::debug!(name = %self.name, inline = %path, why, "inline not loaded");
			load.failed.push((path.clone(), why));
		}
		load.at += 1;
		self.try_inline(k);
	}

	/// Attaches `inlined`, the scene inline `k` loaded, under its `Inline`
	/// (its paths rebased from its folder), then starts on what it names:
	/// its own inlines, libraries and maps.
	fn merge_inline(&mut self, doc: &mut Document, k: usize, inlined: World) {
		let Some(load) = self.inlines.get_mut(k) else {
			return;
		};
		let Some(path) = load.candidates.get(load.at).cloned() else {
			return;
		};
		load.state = InlineState::Merged;
		let (index, depth) = (load.index, load.depth);
		let mut chain = load.chain.clone();
		chain.push(path.clone());
		let triangles = inlined.mesh().stats.triangles;
		let base = folder(&path);
		// The stage runs the scene: it rebuilds what it draws itself.
		let Some((mesh, before)) = self.stage.world(doc, |world| {
			let before = world.mesh().inlines.len();
			world.attach(index, inlined, &base);
			(world.mesh().clone(), before)
		}) else {
			return;
		};
		let after = mesh.inlines.len();
		// Prototype files the inlined scene names: once read, the model
		// parses again and its inlines with them.
		self.ask_files(&mesh.requires);
		self.mesh = Some(Arc::new(mesh));
		tracing::debug!(
			name = %self.name,
			inline = %path,
			triangles,
			inlines = after - before,
			"inline merged"
		);
		for index in before..after {
			self.queue_inline(index, depth + 1, chain.clone());
		}
		self.ask_libraries();
		self.ask_textures();
		// Images already in may texture the inlined scene's maps too (by
		// urls the stage does not have yet).
		self.stale |= self
			.textures
			.iter()
			.any(|t| matches!(t.state, TextureState::Ready(_)));
	}

	/// Sends the queued asset requests to the host.
	fn flush(&mut self, doc: &mut Document) {
		if self.requests.queue.is_empty() {
			return;
		}
		let asks = std::mem::take(&mut self.requests.queue);
		let root = self.root;
		doc.after_for(root, 0.0, move |doc| {
			for path in asks {
				doc.emit(root, EditorAction::Asset(path));
			}
		});
	}

	/// Whether the load finished: parsed and shown (or failed), every
	/// library, inline and texture answered and the last rebuild on screen.
	/// Scenarios settle on it.
	pub fn settled(&self) -> bool {
		self.parse.is_none()
			&& (self.failure.is_some()
				|| (self.build.is_none()
					&& !self.stale
					&& self.requests.queue.is_empty()
					&& !self
						.required
						.iter()
						.any(|r| matches!(r.state, FileState::Waiting))
					&& self
						.libraries
						.iter()
						.all(|l| matches!(l.state, LibraryState::Applied | LibraryState::Missing(_)))
					&& !self.textures.iter().any(TextureFile::pending)
					&& !self.inlines.iter().any(InlineFile::pending)))
	}

	/// The status facts.
	pub fn facts(&self) -> ModelFacts {
		let Some(mesh) = &self.mesh else {
			return ModelFacts { bytes: self.bytes, ..ModelFacts::default() };
		};
		let s = mesh.stats;
		ModelFacts {
			format:    self.format.map_or_default(Format::label),
			vertices:  s.vertices,
			faces:     s.faces,
			triangles: s.triangles,
			lines:     s.lines,
			points:    s.points,
			bytes:     self.bytes,
		}
	}

	/// The toolbar's summary: `12,345 vertices` (empty before it parsed).
	pub fn summary(&self) -> String {
		if self.mesh.is_none() {
			return String::new();
		}
		self.facts().vertex_count()
	}

	/// Advances the view to `now` (ms): lands the parse, inlines, rebuilds
	/// and decoded textures, asks for assets, shows the placeholder.
	/// Returns whether frames are needed (the stage asks for its own while
	/// it moves).
	pub fn tick(&mut self, doc: &mut Document, now: f64) -> bool {
		work::drive(doc);
		self.land(doc);
		if self.stale && self.format == Some(Format::Vrml) {
			// The stage runs the scene and rebuilds it with the images.
			self.stale = false;
			self.stage.set_textures(doc, self.decoded());
		} else if self.stale
			&& self.build.is_none()
			&& let Some(mesh) = &self.mesh
		{
			self.stale = false;
			let textures = self.decoded();
			let task = Rebuild { mesh: Arc::clone(mesh), textures };
			self.build = Some(work::spawn(task, self.wake.clone()));
		}
		self.open_anchors(doc);
		self.sync_nav(doc);
		if self.homing {
			if self.stage.touched() {
				doc.wake_at(now + 16.0);
			} else {
				// Home: a light tick as it lands.
				self.homing = false;
				let root = self.root;
				doc.after_for(root, 0.0, move |doc| {
					doc.emit(root, EditorAction::Feel(Feel::Light));
				});
			}
		}
		if self.popover.is_some() {
			self.mark_bound(doc);
		}
		self.flush(doc);
		let size = doc.box_size(self.stage_el);
		if size.w > 0.0 && size.h > 0.0 && size != self.view {
			self.view = size;
			let glance = within(doc, self.root, "pip-glance");
			if glance && !self.glance {
				self.stage.reset(doc);
			}
			self.glance = glance;
		}
		if let Some(at) = self.opened {
			if now - at >= PLACEHOLDER_MS {
				doc.add_class(self.ph, "on");
			} else {
				doc.wake_at(at + PLACEHOLDER_MS);
			}
		}
		false
	}

	/// The maps decoded so far: a VRML scene's by the urls naming them
	/// (background faces too), other models' by material and slot.
	fn decoded(&self) -> Textures {
		let mut textures = Textures::default();
		if self.format == Some(Format::Vrml) {
			for tex in &self.textures {
				if let TextureState::Ready(texture) = &tex.state {
					for url in &tex.urls {
						textures.insert_file(url, texture.clone());
					}
				}
			}
			return textures;
		}
		for (at, slots) in self.texture_of.iter().enumerate() {
			for (slot, tex) in Slot::ALL.into_iter().zip(slots) {
				if let Some(TextureState::Ready(texture)) =
					tex.and_then(|t| self.textures.get(t)).map(|t| &t.state)
				{
					textures.insert(at, slot, texture.clone());
				}
			}
		}
		textures
	}

	/// Lands worker results: the parse, inlined scenes, decoded textures,
	/// rebuilds.
	fn land(&mut self, doc: &mut Document) {
		let mut parsed = None;
		if let Some(parse) = &self.parse
			&& parse.drain(|out| parsed = Some(out))
		{
			self.parse = None;
		}
		match parsed {
			Some(Ok((format, mesh, world, built))) => {
				tracing::debug!(
					name = %self.name,
					format = format.label(),
					vertices = mesh.stats.vertices,
					triangles = mesh.stats.triangles,
					points = mesh.stats.points,
					libraries = mesh.libraries.len(),
					inlines = mesh.inlines.len(),
					requires = mesh.requires.len(),
					round = self.rounds,
					"model parsed"
				);
				self.format = Some(format);
				let viewpoint = mesh.viewpoint.clone();
				let inlines = mesh.inlines.len();
				// A parse again (with more files) replaces the mesh: what its
				// materials and inlines named starts over, the images loaded
				// stay for the maps naming them still.
				self.libraries.clear();
				self.applied = 0;
				self.bases.clear();
				self.texture_of.clear();
				self.face_of.clear();
				self.inlines.clear();
				self.inline_count = 0;
				self.build = None;
				self.ask_files(&mesh.requires);
				self.mesh = Some(Arc::new(mesh));
				self.ask_libraries();
				// Inline `newmtl` blocks, VRML, PLY and the newer formats name
				// maps already.
				self.ask_textures();
				// Images loaded for an earlier parse texture this one too.
				self.stale = self
					.texture_of
					.iter()
					.flatten()
					.chain(&self.face_of)
					.flatten()
					.filter_map(|&t| self.textures.get(t))
					.any(|t| matches!(t.state, TextureState::Ready(_)));
				let top = vec![resolve("", &file_name(&self.name))];
				for index in 0..inlines {
					self.queue_inline(index, 1, top.clone());
				}
				match world {
					// The stage runs a VRML scene: time, sensors, navigation.
					Some(world) => self
						.stage
						.show_world(doc, world, Textures::default(), built),
					None => self.stage.show(doc, Some(built), viewpoint),
				}
				self.bind_named(doc);
				let label = aiden_i18n::tr!(
					"media_model.stage_detail",
					name = &self.name,
					vertices = self.facts().vertex_count()
				);
				doc.set_attr(self.stage_el, "aria-label", label);
				self.shown(doc);
			},
			Some(Err(why)) => {
				tracing::warn!(name = %self.name, error = %why, "cannot read a model");
				self.failure = Some(why.clone());
				self.mesh = None;
				self.viewpoint = None;
				self.stage.show(doc, None, None);
				doc.set_text(self.err, &aiden_i18n::tr!("media_model.parse_error", reason = &why));
				doc.add_class(self.err, "on");
				self.shown(doc);
			},
			None => {},
		}
		for k in 0..self.inlines.len() {
			let InlineState::Parsing(handle) = &self.inlines[k].state else {
				continue;
			};
			let mut out = None;
			let done = handle.drain(|r| out = Some(r));
			match out {
				Some(Ok(inlined)) => self.merge_inline(doc, k, inlined),
				Some(Err(why)) => self.inline_failed(k, why),
				None if done => {
					self.inline_failed(k, aiden_i18n::tr!("media_model.not_parsed").into_owned());
				},
				None => {},
			}
		}
		for k in 0..self.textures.len() {
			let TextureState::Decoding(handle) = &self.textures[k].state else {
				continue;
			};
			let mut out = None;
			let done = handle.drain(|d| out = Some(d));
			match out {
				Some(Ok(texture)) => {
					self.textures[k].state = TextureState::Ready(texture);
					self.stale = true;
				},
				Some(Err(why)) => self.texture_failed(k, why),
				None if done => {
					self.texture_failed(k, aiden_i18n::tr!("media_model.not_decoded").into_owned());
				},
				None => {},
			}
		}
		let mut built = None;
		if let Some(build) = &self.build
			&& build.drain(|out| built = Some(out))
		{
			self.build = None;
		}
		if let Some(built) = built {
			let viewpoint = self.mesh.as_ref().and_then(|m| m.viewpoint.clone());
			self.stage.show(doc, Some(built), viewpoint);
		}
		// A scene of inlines only, or a model whose geometry is in files
		// beside it, none of which loaded, shows nothing (a bound Background
		// alone is something).
		let hollow = self
			.mesh
			.as_ref()
			.is_some_and(|m| m.is_empty() && m.environment.background.is_none())
			&& self.parse.is_none()
			&& !self.inlines.iter().any(InlineFile::pending)
			&& !self
				.required
				.iter()
				.any(|r| matches!(r.state, FileState::Waiting));
		if hollow != self.hollow {
			self.hollow = hollow;
			let text = if hollow {
				aiden_i18n::tr!("media_model.hollow")
			} else {
				Cow::Borrowed("")
			};
			doc.set_text(self.err, &text);
			doc.toggle_class(self.err, "on", hollow);
		}
	}

	/// Something shows (or the failure does): the placeholder goes.
	fn shown(&mut self, doc: &mut Document) {
		self.opened = None;
		doc.remove_class(self.root, "loading");
		doc.remove_class(self.ph, "on");
	}

	/// Opens or closes the popover; input outside it and the `ⓘ` button
	/// closes it too ([`Document::set_layer_light_dismiss`]).
	fn toggle_info(&mut self, doc: &mut Document) {
		if let Some(pop) = self.popover.take() {
			if doc.contains(pop) {
				doc.remove(pop);
			}
			self.vp_buttons.clear();
			doc.set_attr(self.info_btn, "aria-expanded", "false");
			doc.remove_class(self.info_btn, "on");
			return;
		}
		let Some(mesh) = self.mesh.clone() else {
			return;
		};
		let mesh = &*mesh;
		// A VRML world's `WorldInfo` title names it (§6.55), else its file.
		let title = mesh
			.info
			.as_ref()
			.map(|i| i.title.trim())
			.filter(|t| !t.is_empty())
			.map_or_else(|| file_name(&self.name), str::to_owned);
		let (mut about, mut dl) = (NodeId::default(), NodeId::default());
		let pop = doc.create(Tag::Div);
		doc.append(self.root, pop);
		ui!(patch doc, pop =>
			<div class="ed-info ed-mdl-info" role="dialog" aria-label={aiden_i18n::tr!("media_model.info_dialog")}>
				<div class="ed-info-t" title={title.clone()}>{title}</div>
				<div ref={&mut about} class="ed-mdl-about"/>
				<dl ref={&mut dl} class="ed-info-dl"/>
			</div>
		);
		for line in mesh.info.iter().flat_map(|i| &i.info) {
			let line = line.trim();
			if !line.is_empty() {
				let p = doc.create(Tag::P);
				doc.append(about, p);
				doc.set_text(p, line);
			}
		}
		let mut rows = rows(self.format.unwrap_or(Format::Obj), mesh, self.bytes);
		if mesh.navigation.is_some() {
			rows.push((
				aiden_i18n::tr!("media_model.navigation"),
				self.stage.mode().label().into_owned(),
			));
		}
		for (label, value) in rows {
			let dt = doc.create(Tag::Dt);
			doc.append(dl, dt);
			doc.set_text(dt, &label);
			let dd = doc.create(Tag::Dd);
			doc.append(dl, dd);
			doc.set_text(dd, &value);
		}
		// The viewpoints a person can pick: those with a description (§6.53
		// recommends not presenting the others).
		self.vp_buttons.clear();
		let viewpoints = self.stage.viewpoints();
		if !viewpoints.is_empty() {
			let mut list = NodeId::default();
			let sec = doc.create(Tag::Div);
			doc.append(pop, sec);
			ui!(patch doc, sec =>
				<div class="ed-mdl-sec">
					<div class="ed-mdl-h">{aiden_i18n::tr!("media_model.viewpoints")}</div>
					<ul ref={&mut list} class="ed-mdl-list"/>
				</div>
			);
			let root = self.root;
			for (index, description) in viewpoints {
				let mut btn = NodeId::default();
				let li = doc.create(Tag::Li);
				doc.append(list, li);
				ui!(patch doc, li =>
					<li>
						<button ref={&mut btn} class="ed-mdl-vp" aria-pressed="false" title={description.clone()}
							on:click={move |doc: &mut Document, _| view_from(doc, root, index)}>{description}</button>
					</li>
				);
				self.vp_buttons.push((index, btn));
			}
			self.bound = None;
			self.mark_bound(doc);
		}
		if !mesh.materials.is_empty() {
			let mut list = NodeId::default();
			let sec = doc.create(Tag::Div);
			doc.append(pop, sec);
			ui!(patch doc, sec =>
				<div class="ed-mdl-sec">
					<div class="ed-mdl-h">{aiden_i18n::tr!("media_model.materials")}</div>
					<ul ref={&mut list} class="ed-mdl-list"/>
				</div>
			);
			for (at, mat) in mesh.materials.iter().enumerate() {
				let note = self.material_note(at, mat);
				let mut sw = NodeId::default();
				let row = doc.create(Tag::Li);
				doc.append(list, row);
				ui!(patch doc, row =>
					<li class="ed-mdl-mat">
						<span ref={&mut sw} class="ed-mdl-sw" aria-hidden="true"/>
						<span class="ed-mdl-mn">{mat.name.clone()}</span>
						<span class="ed-mdl-mx">{note}</span>
					</li>
				);
				doc.toggle_class(row, "missing", !mat.defined);
				match mat.diffuse.filter(|_| mat.defined) {
					Some([r, g, b]) => {
						doc.set_style(
							sw,
							InlineStyle::new().with(P::BackgroundColor, Rgba::new(r, g, b, 1.0)),
						);
					},
					None => doc.add_class(sw, "none"),
				}
			}
		}
		let sections = [
			(aiden_i18n::tr!("media_model.not_loaded"), self.not_loaded(mesh)),
			(aiden_i18n::tr!("media_model.not_shown"), not_shown(mesh, self.stage.lights_dropped())),
		];
		for (heading, facts) in sections {
			if facts.is_empty() {
				continue;
			}
			let mut list = NodeId::default();
			let sec = doc.create(Tag::Div);
			doc.append(pop, sec);
			ui!(patch doc, sec =>
				<div class="ed-mdl-sec">
					<div class="ed-mdl-h">{heading}</div>
					<ul ref={&mut list} class="ed-mdl-list"/>
				</div>
			);
			for (what, why) in facts {
				let li = doc.create(Tag::Li);
				doc.append(list, li);
				ui!(patch doc, li =>
					<li class="ed-mdl-miss" title={why.clone()}>
						<span class="ed-mdl-mn">{what}</span>
						<span class="ed-mdl-mx">{why}</span>
					</li>
				);
			}
		}
		self.popover = Some(pop);
		doc.set_attr(self.info_btn, "aria-expanded", "true");
		doc.add_class(self.info_btn, "on");
		doc.show_top_layer(pop, LayerTier::Popover, InputTrap::None);
		doc.set_layer_light_dismiss(pop, Some(self.info_btn));
		let root = self.root;
		doc.on_event(pop, EventKind::Dismiss, move |doc, ev| {
			if ev.target == pop {
				ev.prevent();
				with_state::<ModelView, _>(doc, root, |doc, v| {
					v.close_info(doc);
				});
			}
		});
	}

	/// What material `at` shows, as the popover and the `ⓘ` sheet note it:
	/// its diffuse texture's name (`… missing` when it did not load), an
	/// embedded image, its color `#5C9945`, or `not defined`; `unlit · `
	/// before it when it ignores the lights.
	fn material_note(&self, at: usize, mat: &aiden_mesh::Material) -> String {
		let tex = self
			.texture_of
			.get(at)
			.and_then(|slots| slots[Slot::Diffuse as usize])
			.and_then(|t| self.textures.get(t));
		let embedded = matches!(&mat.diffuse_map, Some(Map { source: MapSource::Pixels(_), .. }));
		let note = match (mat.defined, tex) {
			(false, _) => aiden_i18n::tr!("media_model.not_defined").into_owned(),
			(true, Some(t)) if matches!(t.state, TextureState::Missing) => {
				aiden_i18n::tr!("media_model.image_missing", name = image_name(t.path()))
			},
			(true, Some(t)) => image_name(t.path()),
			(true, None) if embedded => aiden_i18n::tr!("media_model.embedded_image").into_owned(),
			(true, None) => mat.diffuse.map_or_default(|[r, g, b]| {
				let [r, g, b, _] = Rgba::new(r, g, b, 1.0).to_rgba8().0;
				format!("#{r:02X}{g:02X}{b:02X}")
			}),
		};
		match (mat.unlit, note.is_empty()) {
			(true, true) => aiden_i18n::tr!("media_model.unlit").into_owned(),
			(true, false) => aiden_i18n::tr!("media_model.unlit_detail", note = note),
			(false, _) => note,
		}
	}

	/// What did not load, and why: files the parse needed, libraries,
	/// inlined scenes, maps none of whose candidates loaded, and what a
	/// VRML scene names remotely (never fetched).
	fn not_loaded(&self, mesh: &Mesh) -> Vec<(String, String)> {
		let required = self.required.iter().filter_map(|r| match &r.state {
			FileState::Missing(why) => Some((r.path.as_str(), why.as_str())),
			_ => None,
		});
		let libraries = self.libraries.iter().filter_map(|l| match &l.state {
			LibraryState::Missing(why) => Some((l.path.as_str(), why.as_str())),
			_ => None,
		});
		let inlines = self
			.inlines
			.iter()
			.flat_map(|i| &i.failed)
			.map(|(p, w)| (p.as_str(), w.as_str()));
		let textures = self
			.textures
			.iter()
			.filter(|t| matches!(t.state, TextureState::Missing))
			.flat_map(|t| &t.failed)
			.map(|(p, w)| (display(p), w.as_str()));
		let remote = mesh
			.unsupported
			.remote
			.iter()
			.map(|(resource, url)| (url.as_str(), remote_why(*resource)));
		required
			.chain(libraries)
			.chain(inlines)
			.chain(textures)
			.map(|(what, why)| (what.to_owned(), why.to_owned()))
			.chain(remote.map(|(what, why)| (what.to_owned(), why.into_owned())))
			.collect()
	}

	/// Closes the popover; true when it was open.
	fn close_info(&mut self, doc: &mut Document) -> bool {
		if self.popover.is_some() {
			self.toggle_info(doc);
			true
		} else {
			false
		}
	}

	/// Marks the popover's button of the viewpoint bound now (a click, an
	/// `Anchor` or the scene's own events bind them).
	fn mark_bound(&mut self, doc: &mut Document) {
		let bound = self.stage.bound_viewpoint();
		if bound == self.bound {
			return;
		}
		self.bound = bound;
		for &(index, btn) in &self.vp_buttons {
			let on = Some(index) == bound;
			doc.toggle_class(btn, "on", on);
			doc.set_attr(btn, "aria-pressed", if on { "true" } else { "false" });
		}
	}

	/// Binds viewpoint `index` of the scene (the popover's list): the view
	/// goes there.
	pub fn bind_viewpoint(&mut self, doc: &mut Document, index: usize) {
		self.stage.bind_viewpoint(doc, index);
		self.mark_bound(doc);
	}

	/// Binds the scene's viewpoint named `name` (an `Anchor` to
	/// `file.wrl#name` opened this file): now when a scene shows and no
	/// parse runs, else once the next parse lands. Nothing happens when the
	/// scene has no viewpoint by that name.
	pub fn show_viewpoint(&mut self, doc: &mut Document, name: &str) {
		self.viewpoint = Some(name.to_owned());
		self.bind_named(doc);
	}

	/// Binds the viewpoint [`Self::show_viewpoint`] named, once a scene is
	/// shown and no parse runs.
	fn bind_named(&mut self, doc: &mut Document) {
		if self.parse.is_some() || self.mesh.is_none() {
			return;
		}
		let Some(name) = self.viewpoint.take() else {
			return;
		};
		let found = self.mesh.as_ref().and_then(|m| {
			m.viewpoints
				.iter()
				.position(|v| v.name.as_deref() == Some(name.as_str()))
		});
		if let Some(index) = found {
			self.bind_viewpoint(doc, index);
		} else {
			tracing::debug!(name = %self.name, viewpoint = %name, "no such viewpoint");
		}
	}

	/// Shows the navigation mode control when the scene allows several
	/// modes, pressing the mode in effect (a key, or the scene binding
	/// another `NavigationInfo`, may change either).
	fn sync_nav(&mut self, doc: &mut Document) {
		let modes = self.stage.modes();
		let mode = self.stage.mode();
		// The phone's chip: the mode in effect, while there are several.
		if let Some(p) = self.touch_parts.as_mut() {
			let shown = (modes.len() > 1).then_some(mode);
			if p.shown != shown {
				p.shown = shown;
				doc.set_attr(p.nav, "hidden", shown.is_none());
				if let Some(mode) = shown {
					let label = mode.label();
					doc.set_text(p.nav, &label);
					doc.set_attr(
						p.nav,
						"aria-label",
						aiden_i18n::tr!("media_model.navigation_mode", mode = label),
					);
				}
			}
		}
		if let Some((shown, active)) = &self.nav
			&& *shown == modes
			&& *active == mode
		{
			return;
		}
		let rows = (modes.len() >= 2).then(|| (self.nav_el, (), (modes.clone(), mode)));
		doc.reconcile_children(
			self.nav_el,
			rows,
			|doc, parent, (), (modes, mode)| {
				let seg_root =
					doc.mount_component::<Segmented<()>>(parent, nav_segmented(modes, *mode));
				doc.set_attr(seg_root, "aria-label", aiden_i18n::tr!("media_model.navigation"));
				seg_root
			},
			|doc, seg_root, (), (modes, mode)| {
				doc.patch_component::<Segmented<()>>(seg_root, nav_segmented(modes, *mode));
			},
		);
		self.nav = (modes.len() >= 2).then_some((modes, mode));
	}

	/// Opens what the scene's `Anchor`s ask for: the file, relative to the
	/// model's folder, through the host (seen from its viewpoint when the
	/// url names one); beside this view when the `Anchor`'s `parameter`
	/// names a new target (`target=_blank`), else in its place (§6.2).
	fn open_anchors(&self, doc: &mut Document) {
		let root = self.root;
		for action in self.stage.actions() {
			let Action::Open { url, viewpoint, parameter } = action;
			let path = resolve("", &url);
			if path.is_empty() {
				continue;
			}
			tracing::debug!(name = %self.name, url, ?viewpoint, "anchor opens a file");
			let beside = parameter.iter().any(|p| new_target(p));
			let target = OpenTarget::Path { path, line: None, col: None, fragment: viewpoint };
			let mods = Modifiers { alt: beside, ..Modifiers::default() };
			doc.after_for(root, 0.0, move |doc| {
				doc.emit(root, EditorAction::Open { target, mods });
			});
		}
	}
}

/// Builds the retained navigation-mode segmented control props.
fn nav_segmented(modes: &[Navigate], mode: Navigate) -> Segmented<()> {
	let mut seg = Segmented::default()
		.value(navigate_name(mode))
		.class("mode-seg");
	for &m in modes {
		seg = seg.icon_option(navigate_name(m), navigate_icon(m), navigate_title(m));
	}
	seg
}

/// Whether `Anchor` parameter `p` names a target other than the current
/// world's place (`target=_blank`, a frame name): the file opens beside.
fn new_target(p: &str) -> bool {
	p.split_once('=').is_some_and(|(key, value)| {
		key.trim().eq_ignore_ascii_case("target")
			&& !matches!(value.trim(), "" | "_self" | "_top" | "_parent")
	})
}

/// A navigation mode as the mode control's value.
const fn navigate_name(mode: Navigate) -> &'static str {
	match mode {
		Navigate::Examine => "examine",
		Navigate::Walk => "walk",
		Navigate::Fly => "fly",
		Navigate::None => "none",
	}
}

/// A navigation mode's icon on the mode control.
const fn navigate_icon(mode: Navigate) -> Icon {
	match mode {
		Navigate::Examine => Icon::Refresh,
		Navigate::Walk => Icon::Footprints,
		Navigate::Fly => Icon::Send,
		Navigate::None => Icon::Lock,
	}
}

/// A navigation mode's tooltip on the mode control (N goes to the next).
fn navigate_title(mode: Navigate) -> Cow<'static, str> {
	match mode {
		Navigate::Examine => aiden_i18n::tr!("media_model.nav_examine"),
		Navigate::Walk => aiden_i18n::tr!("media_model.nav_walk"),
		Navigate::Fly => aiden_i18n::tr!("media_model.nav_fly"),
		Navigate::None => aiden_i18n::tr!("media_model.nav_fixed"),
	}
}

/// The navigation mode control: the stage moves the way picked.
fn navigate(doc: &mut Document, root: NodeId, value: &str) {
	let Some(mode) = Navigate::ALL
		.into_iter()
		.find(|&m| navigate_name(m) == value)
	else {
		return;
	};
	with_state::<ModelView, _>(doc, root, |doc, v| {
		v.stage.set_mode(doc, mode);
		v.focus(doc);
	});
}

/// The pill's `⌂`: the camera flies home, ticking as it lands.
fn touch_home(doc: &mut Document, root: NodeId) {
	with_state::<ModelView, _>(doc, root, |doc, v| {
		v.stage.reset(doc);
		v.homing = true;
		let now = doc.now;
		doc.wake_at(now);
	});
}

/// The pill's navigation chip: the scene's next navigation mode
/// (`Walk · Fly · Examine`), with a selection tick.
fn touch_navigate(doc: &mut Document, root: NodeId) {
	let moved = with_state::<ModelView, _>(doc, root, |doc, v| {
		let modes = v.stage.modes();
		let at = modes.iter().position(|&m| m == v.stage.mode())?;
		let next = *modes.get((at + 1) % modes.len())?;
		v.stage.set_mode(doc, next);
		v.sync_nav(doc);
		Some(())
	})
	.flatten();
	if moved.is_some() {
		doc.emit(root, EditorAction::Feel(Feel::Selection));
	}
}

/// A viewpoint button of the popover: the view goes there.
fn view_from(doc: &mut Document, root: NodeId, index: usize) {
	with_state::<ModelView, _>(doc, root, |doc, v| v.bind_viewpoint(doc, index));
}

/// Why a remote url a VRML scene names did not load ([`Resource`]).
fn remote_why(resource: Resource) -> Cow<'static, str> {
	match resource {
		Resource::Texture | Resource::Background => aiden_i18n::tr!("media_model.remote_images"),
		Resource::Scene => aiden_i18n::tr!("media_model.remote_scenes"),
		Resource::Prototype => aiden_i18n::tr!("media_model.remote_files"),
		Resource::Anchor => aiden_i18n::tr!("media_model.remote_links"),
	}
}

/// What a scene holds that Aiden does not play or draw, and why: VRML
/// scripts (never run), movie textures and sound (§6.28, §6.3, §6.42),
/// text no font draws, and lights past the GPU's (`dropped` of them).
fn not_shown(mesh: &Mesh, dropped: usize) -> Vec<(String, String)> {
	let u = &mesh.unsupported;
	let mut out = Vec::new();
	for (n, key, why) in [
		(u.scripts, "media_model.scripts", aiden_i18n::tr!("media_model.not_run")),
		(u.movies, "media_model.movie_textures", aiden_i18n::tr!("media_model.not_played")),
		(u.sounds, "media_model.sounds", aiden_i18n::tr!("media_model.no_audio")),
	] {
		if n > 0 {
			out.push((count(n, key), why.into_owned()));
		}
	}
	if mesh.fonts_missing {
		out.push((
			aiden_i18n::tr!("media_model.text").into_owned(),
			aiden_i18n::tr!("media_model.missing_characters").into_owned(),
		));
	}
	if dropped > 0 {
		let why = aiden_i18n::tr!("media_model.light_limit", limit = MAX_MODEL_LIGHTS);
		out.push((count(dropped, "media_model.lights"), why));
	}
	out
}

/// The last component of `path`.
fn file_name(path: &str) -> String {
	Path::new(path)
		.file_name()
		.map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// `path` as the popover lists it: a `data:` URI by its MIME type alone
/// (`data:image/png`), not its payload.
fn display(path: &str) -> &str {
	if aiden_encoding::data_url::strip_scheme(path).is_some() {
		path.split([';', ',']).next().unwrap_or(path)
	} else {
		path
	}
}

/// The image at `path` (a file, a `data:` URI or a name like
/// `image/png`) as a material's note names it: a file by its name.
fn image_name(path: &str) -> String {
	if aiden_encoding::data_url::strip_scheme(path).is_some()
		|| aiden_filetype::mime::is_family(path, "image")
	{
		display(path).to_owned()
	} else {
		file_name(path)
	}
}

/// Appends where an image `candidates` name may be besides: tools write
/// paths of the author's disk (`C:\Users\x\wood.TGA`), and file systems
/// that tell case apart miss a name written in another case. So each
/// relative candidate lowercased, then each one's file name in the model's
/// folder, lowercased, and in a `textures` folder there: `wood.TGA`,
/// `wood.tga`, `textures/wood.TGA`, `textures/wood.tga`.
fn fallbacks(candidates: &mut Vec<String>) {
	let mut more = Vec::new();
	for path in candidates.iter() {
		let absolute =
			path.starts_with('/') || path.starts_with('~') || path.as_bytes().get(1) == Some(&b':');
		if !absolute {
			more.push(path.to_lowercase());
		}
	}
	for path in candidates.iter() {
		let name = file_name(path);
		if name.is_empty() || name == ".." {
			continue;
		}
		let lower = name.to_lowercase();
		let filed = [format!("textures/{name}"), format!("textures/{lower}")];
		more.push(name);
		more.push(lower);
		more.extend(filed);
	}
	for path in more {
		if !candidates.contains(&path) {
			candidates.push(path);
		}
	}
}

/// The popover's rows: label and value.
fn rows(format: Format, mesh: &Mesh, bytes: u64) -> Vec<(Cow<'static, str>, String)> {
	let s = mesh.stats;
	let mut rows = vec![
		(aiden_i18n::tr!("media_common.format"), format.label().to_owned()),
		(aiden_i18n::tr!("media_model.vertices_label"), aiden_code::find::thousands(s.vertices)),
	];
	if s.faces > 0 {
		rows.push((aiden_i18n::tr!("media_model.faces"), aiden_code::find::thousands(s.faces)));
	}
	for (label, n) in [
		(aiden_i18n::tr!("media_model.triangles_label"), s.triangles),
		(aiden_i18n::tr!("media_model.lines_label"), s.lines),
		(aiden_i18n::tr!("media_model.points_label"), s.points),
	] {
		if n > 0 {
			rows.push((label, aiden_code::find::thousands(n)));
		}
	}
	if let Some(size) = extent(mesh) {
		rows.push((aiden_i18n::tr!("media_common.size"), size));
	}
	rows.push((aiden_i18n::tr!("media_common.file_size"), human_size(bytes)));
	if s.skipped > 0 {
		rows
			.push((aiden_i18n::tr!("media_model.skipped"), count(s.skipped, "media_model.records")));
	}
	rows
}

/// The bounds' extent, `7 × 3.9 × 6.5` (`None` when nothing is drawn).
fn extent(mesh: &Mesh) -> Option<String> {
	let b = mesh.bounds()?;
	let [x, y, z] = std::array::from_fn(|i| fmt_len(b.max[i] - b.min[i]));
	Some(aiden_i18n::tr!("media_model.extent", x = x, y = y, z = z))
}

/// A model length to three significant digits, without a pointless
/// fraction (`2`, `1.25`, `0.0312`, `1250`).
fn fmt_len(v: f32) -> String {
	if v == 0.0 {
		return String::from("0");
	}
	let digits = (2 - v.abs().log10().floor() as i32).clamp(0, 6) as usize;
	let s = format!("{v:.digits$}");
	if s.contains('.') {
		s.trim_end_matches('0').trim_end_matches('.').to_owned()
	} else {
		s
	}
}

/// The model's keys beyond the stage's: `i` toggles the popover, Esc
/// closes it.
fn key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	let Some(press) = ev.key_press() else {
		return;
	};
	let host_keeps = doc
		.context::<CodePolicy>(root)
		.and_then(|p| p.keeps.as_ref())
		.is_some_and(|f| f(doc, root, &press));
	if host_keeps || doc.closest(ev.target, "input,textarea").is_some() {
		return;
	}
	let mods = press.mods;
	if mods.primary || mods.secondary || mods.alt {
		return;
	}
	let handled = match press.latin_key() {
		Key::Char('i') => {
			with_state::<ModelView, _>(doc, root, |doc, v| v.toggle_info(doc)).is_some()
		},
		Key::Escape => {
			with_state::<ModelView, _>(doc, root, |doc, v| v.close_info(doc)).unwrap_or(false)
		},
		_ => false,
	};
	if handled {
		ev.prevent();
		ev.stop();
	}
}

/// The Reset view button: the camera flies home.
fn reset(doc: &mut Document, root: NodeId) {
	with_state::<ModelView, _>(doc, root, |doc, v| {
		v.stage.reset(doc);
		v.focus(doc);
	});
}

/// The `ⓘ` button.
fn info(doc: &mut Document, root: NodeId) {
	with_state::<ModelView, _>(doc, root, |doc, v| v.toggle_info(doc));
}

/// `path` (as a file names it, relative to folder `base` of the model's
/// folder; empty: that folder) relative to the model's folder: `\` read as
/// `/` (paths written on Windows), `.` and `..` folded. Absolute paths
/// (`/…`, `~/…`, `C:/…`) stay absolute.
fn resolve(base: &str, path: &str) -> String {
	let path = path.replace('\\', "/");
	let absolute =
		path.starts_with('/') || path.starts_with('~') || path.as_bytes().get(1) == Some(&b':');
	let joined = if base.is_empty() || absolute {
		path
	} else {
		format!("{base}/{path}")
	};
	let rooted = joined.starts_with('/');
	let mut parts: Vec<&str> = Vec::new();
	for part in joined.split('/') {
		match part {
			"" | "." => {},
			".." if parts.last().is_some_and(|&p| p != "..") => {
				parts.pop();
			},
			".." if rooted => {},
			part => parts.push(part),
		}
	}
	let tidy = parts.join("/");
	if rooted { format!("/{tidy}") } else { tidy }
}

/// The folder of `path` (a [`resolve`]d file): empty for one in the
/// model's folder.
fn folder(path: &str) -> String {
	match path.rsplit_once('/') {
		Some(("", _)) => String::from("/"),
		Some((dir, _)) => dir.to_owned(),
		None => String::new(),
	}
}

/// The files read beside the model (`files`) and those that could not be
/// read (the `required` ones missing) as a file in folder `base` names them,
/// with the fonts: what an inlined scene there parses with (its
/// `EXTERNPROTO`s). Files outside `base`'s reach (above a folder outside
/// the model's) are left out: the inline lists them again.
fn inline_files(files: &Files, required: &[Required], base: &str) -> Files {
	let mut out = Files::default();
	out.set_fonts(ModelFonts::shared());
	for (path, bytes) in files.iter() {
		if let Some(path) = relative(base, path) {
			out.insert(&path, Arc::clone(bytes));
		}
	}
	for file in required {
		if matches!(file.state, FileState::Missing(_))
			&& let Some(path) = relative(base, &file.path)
		{
			out.mark_absent(&path);
		}
	}
	out
}

/// `path` (relative to the model's folder) as a file in folder `base` (a
/// [`folder`] of a [`resolve`]d path) names it: `sub/a.wrl` from `sub` is
/// `a.wrl`, `a.wrl` from `sub` is `../a.wrl`. Absolute paths stay as they
/// are. None when `base` climbs above the model's folder and `path` is not
/// inside it (the way back down is not known).
fn relative(base: &str, path: &str) -> Option<String> {
	let absolute =
		|p: &str| p.starts_with('/') || p.starts_with('~') || p.as_bytes().get(1) == Some(&b':');
	if base.is_empty() || absolute(path) {
		return Some(path.to_owned());
	}
	if absolute(base) {
		return None;
	}
	let mut from: Vec<&str> = base.split('/').collect();
	let mut to: Vec<&str> = path.split('/').collect();
	let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
	if from[common..].contains(&"..") {
		return None;
	}
	from.drain(..common);
	to.drain(..common);
	let mut out: Vec<&str> = vec![".."; from.len()];
	out.extend(to);
	Some(out.join("/"))
}

/// Whether `url` names a URL with a scheme (`http:`, `https:`, `data:`, …)
/// rather than a file: those are not fetched (`C:` is a drive).
fn is_url(url: &str) -> bool {
	url.split_once(':').is_some_and(|(scheme, _)| {
		scheme.len() > 1
			&& scheme.starts_with(|c: char| c.is_ascii_alphabetic())
			&& scheme
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
	})
}

#[cfg(test)]
mod tests {
	use std::{
		cell::RefCell,
		rc::Rc,
		time::{Duration, Instant},
	};

	use aiden_color::Rgba8;
	use aiden_ui::Tag;

	use super::*;

	#[test]
	fn facts_count_what_it_draws() {
		let f = ModelFacts {
			format: "OBJ",
			vertices: 12_345,
			faces: 1,
			triangles: 24_576,
			points: 1,
			..ModelFacts::default()
		};
		assert_eq!(f.vertex_count(), "12,345 vertices");
		assert_eq!(f.primitives(), "24,576 triangles · 1 point");
	}

	#[test]
	fn lengths_keep_three_digits() {
		assert_eq!(fmt_len(2.0), "2");
		assert_eq!(fmt_len(1.25), "1.25");
		assert_eq!(fmt_len(0.031_25), "0.0312");
		assert_eq!(fmt_len(1250.0), "1250");
	}

	#[test]
	fn rows_describe_the_mesh() {
		let obj = b"v 0 0 0\nv 2 0 0\nv 2 1 0\nv 0 1 3\nf 1 2 3 4\nbogus\n";
		let mesh =
			aiden_mesh::parse(Format::Obj, obj, Input::Complete, &aiden_mesh::Files::default())
				.unwrap();
		let rows = rows(Format::Obj, &mesh, 2_400);
		let get = |l: &str| rows.iter().find(|(k, _)| *k == l).map(|(_, v)| v.as_str());
		assert_eq!(get("Format"), Some("OBJ"));
		assert_eq!(get("Vertices"), Some("4"));
		assert_eq!(get("Triangles"), Some("2"));
		assert_eq!(get("Size"), Some("2 × 1 × 3"));
		assert_eq!(get("File size"), Some("2.4 KB"));
	}

	#[test]
	fn the_signature_tells_the_format_before_the_name() {
		let ply = b"ply\nformat ascii 1.0\nelement vertex 0\nend_header\n";
		assert_eq!(format_of("scan.obj", ply), Some(Format::Ply), "a PLY named .obj");
		assert_eq!(format_of("scan.wrl", ply), Some(Format::Ply));
		assert_eq!(format_of("notes.txt", ply), Some(Format::Ply));
		let wrl = b"#VRML V2.0 utf8\nGroup {}\n";
		assert_eq!(format_of("house.obj", wrl), Some(Format::Vrml));
		// Without a signature the name says it, `.gz` set aside.
		assert_eq!(format_of("dir/house.obj", b"v 0 0 0\n"), Some(Format::Obj));
		assert_eq!(format_of("C:\\m\\SCAN.PLY.GZ", b"garbage"), Some(Format::Ply));
		assert_eq!(format_of("world.wrz", b"Group {}"), Some(Format::Vrml));
		assert_eq!(format_of("world.x3dvz", b"Group {}"), Some(Format::Vrml));
		assert_eq!(format_of("world.x3dv", b"Group {}"), Some(Format::Vrml));
		// Binary STL has no signature: its name tells.
		assert_eq!(format_of("PART.STL", &[0; 84]), Some(Format::Stl));
		assert_eq!(format_of("duck.glb.gz", b"garbage"), Some(Format::Gltf));
		assert_eq!(format_of("toy.usdz", b"garbage"), Some(Format::Usdz));
		assert_eq!(format_of("ship.3ds", b"garbage"), Some(Format::ThreeDs));
		assert_eq!(format_of("stage.usd", b"#usda 1.0\n"), Some(Format::Usd));
		assert_eq!(format_of("rig.txt", b"Kaydara FBX Binary  \0"), Some(Format::Fbx));
		assert_eq!(format_of("notes.txt", b"v 0 0 0\n"), None);
		assert_eq!(format_of("Makefile", b"v 0 0 0\n"), None);
	}

	#[test]
	fn paths_resolve_against_their_folder_with_windows_separators() {
		assert_eq!(resolve("", "dir\\a.mtl"), "dir/a.mtl");
		assert_eq!(resolve("mats", "..\\tex/./wood.png"), "tex/wood.png");
		assert_eq!(resolve("sub", "../../up.wrl"), "../up.wrl");
		assert_eq!(resolve("sub", "/abs/a.png"), "/abs/a.png");
		assert_eq!(resolve("/", "a.png"), "/a.png");
		assert_eq!(resolve("x", "C:\\tex\\a.png"), "C:/tex/a.png");
		assert_eq!(folder("dir/a.mtl"), "dir");
		assert_eq!(folder("a.mtl"), "");
		assert_eq!(folder("/a.mtl"), "/");
		assert!(is_url("http://example.com/a.png") && is_url("data:image/png;base64,AA"));
		assert!(!is_url("C:/a.png") && !is_url("a.png") && !is_url("tex/a:b.png"));
	}

	/// A host holding one model view: records what it is asked for.
	struct App {
		/// The document.
		doc:    Document,
		/// Handle to the mounted view.
		model:  ModelHandle,
		/// Assets asked, oldest first.
		asked:  Rc<RefCell<Vec<String>>>,
		/// Links opened, oldest first.
		opened: Rc<RefCell<Vec<(OpenTarget, Modifiers)>>>,
		/// Document time (ms).
		now:    f64,
	}

	impl App {
		/// Mounts an empty view and records actions on its body.
		fn empty() -> Self {
			let mut doc = Document::new();
			let body = doc.body();
			let tools = doc.create(Tag::Div);
			doc.append(body, tools);
			let asked = Rc::new(RefCell::new(Vec::new()));
			let opened = Rc::new(RefCell::new(Vec::new()));
			let asked_c = asked.clone();
			let opened_c = opened.clone();
			doc.on_action::<EditorAction>(body, move |_, action| {
				match action {
					EditorAction::Asset(path) => asked_c.borrow_mut().push(path.clone()),
					EditorAction::Open { target, mods } => {
						opened_c.borrow_mut().push((target.clone(), *mods));
					},
					_ => {},
				}
				true
			});
			let model = ModelHandle::mount(&mut doc, body, tools);
			Self { doc, model, asked, opened, now: 0.0 }
		}

		/// A model view loading `bytes` as the file `name`, parsed.
		fn open(bytes: &[u8], name: &str) -> Self {
			let mut app = Self::empty();
			app.with_model(|doc, m| m.load(doc, Arc::from(bytes), name, &Wake::Noop));
			app.until("the parse", |app| app.model().parse.is_none());
			app
		}

		/// The mounted view.
		fn model(&self) -> &ModelView {
			self.model.get(&self.doc).expect("model state")
		}

		/// Mutates the mounted view alongside the document.
		fn with_model<R>(&mut self, f: impl FnOnce(&mut Document, &mut ModelView) -> R) -> R {
			self.model.with(&mut self.doc, f).expect("model state")
		}

		/// One frame: the view's tick, then due callbacks (its requests).
		fn frame(&mut self) {
			self.now += 1.0;
			let now = self.now;
			self.doc.update(now);
			self.model.tick(&mut self.doc, now);
			self.doc.run_callbacks();
		}

		/// Frames (with real time for the workers) until `done`.
		fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
			let start = Instant::now();
			loop {
				self.frame();
				if done(self) {
					return;
				}
				assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
				std::thread::sleep(Duration::from_millis(1));
			}
		}

		/// Frames until the view settled.
		fn settle(&mut self) {
			self.until("the view to settle", |app| app.model().settled());
		}

		/// The assets asked since the last call (after a frame sends them).
		fn asks(&mut self) -> Vec<String> {
			self.frame();
			std::mem::take(&mut *self.asked.borrow_mut())
		}

		/// Answers the request for `path`.
		fn answer(&mut self, path: &str, bytes: Result<&[u8], &str>) {
			self.with_model(|doc, m| m.asset(doc, path, bytes.map(Arc::from).map_err(str::to_owned)));
		}

		/// The mesh shown.
		fn mesh(&self) -> &Mesh {
			self.model().mesh.as_deref().expect("parsed")
		}

		/// The model on the stage.
		fn shown(&self) -> Arc<aiden_model::Model> {
			self.model().stage.model().expect("a model")
		}

		/// The popover's "Not loaded" paths of inlines and textures, sorted
		/// (workers land in any order).
		fn failed(&self) -> Vec<&str> {
			let m = self.model();
			let mut paths: Vec<&str> = m
				.inlines
				.iter()
				.flat_map(|i| &i.failed)
				.chain(m.textures.iter().flat_map(|t| &t.failed))
				.map(|(path, _)| path.as_str())
				.collect();
			paths.sort_unstable();
			paths
		}
	}

	/// A gzip file of `data` (stored deflate blocks).
	fn gzip(data: &[u8]) -> Vec<u8> {
		let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
		let mut chunks = data.chunks(0xffff).peekable();
		if chunks.peek().is_none() {
			out.extend([1, 0, 0, 0xff, 0xff]);
		}
		while let Some(chunk) = chunks.next() {
			let len = chunk.len() as u16;
			out.push(u8::from(chunks.peek().is_none()));
			out.extend(len.to_le_bytes());
			out.extend((!len).to_le_bytes());
			out.extend_from_slice(chunk);
		}
		let crc = !data.iter().fold(!0u32, |mut c, &b| {
			c ^= u32::from(b);
			for _ in 0..8 {
				c = if c & 1 == 0 {
					c >> 1
				} else {
					0xedb8_8320 ^ (c >> 1)
				};
			}
			c
		});
		out.extend(crc.to_le_bytes());
		out.extend((data.len() as u32).to_le_bytes());
		out
	}

	/// A `width × 1` PNG of `pixels`.
	fn png(pixels: &[Rgba8]) -> Vec<u8> {
		let mut out = Vec::new();
		aiden_image::encode_png(pixels.len() as u32, 1, pixels, &mut out).expect("encodes");
		out
	}

	/// The diffuse of material `name`.
	fn diffuse(mesh: &Mesh, name: &str) -> Option<[f32; 3]> {
		mesh.materials.iter().find(|m| m.name == name)?.diffuse
	}

	#[test]
	fn compressed_files_inflate_and_their_content_names_the_format() {
		let ply = b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\n\
			property float z\nelement face 1\nproperty list uchar int vertex_indices\nend_header\n\
			0 0 0\n1 0 0\n0 1 0\n3 0 1 2\n";
		let mut app = App::open(&gzip(ply), "scan.obj.gz");
		app.settle();
		let facts = app.model().facts();
		assert_eq!((facts.format, facts.triangles), ("PLY", 1), "{facts:?}");
		let wrl = b"#VRML V2.0 utf8\nShape { geometry Box {} }\n";
		let mut app = App::open(&gzip(wrl), "world.wrz");
		app.settle();
		assert_eq!(app.model().facts().format, "VRML");
		assert_eq!(app.mesh().stats.triangles, 12);
		let mut app = App::open(&gzip(wrl)[..20], "world.wrz");
		app.settle();
		assert!(
			app.model()
				.failure
				.as_deref()
				.is_some_and(|w| w.contains("decompress"))
		);
	}

	#[test]
	fn libraries_apply_in_the_order_named_whatever_order_they_arrive() {
		let obj = b"mtllib a.mtl b.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl paint\nf 1 2 3\n";
		let red = b"newmtl paint\nKd 1 0 0\n";
		let blue = b"newmtl paint\nKd 0 0 1\nmap_Kd b.png\n";
		let mut app = App::open(obj, "models/house.obj");
		assert_eq!(app.asks(), ["a.mtl", "b.mtl"]);
		app.answer("b.mtl", Ok(blue));
		assert_eq!(diffuse(app.mesh(), "paint"), None, "b waits for a");
		app.answer("a.mtl", Ok(red));
		app.settle();
		assert_eq!(diffuse(app.mesh(), "paint"), Some([1.0, 0.0, 0.0]), "a, named first, wins");
		assert!(app.asks().is_empty(), "b's map is not the material's");

		// A first library that fails passes the turn on.
		let mut app = App::open(obj, "models/house.obj");
		assert_eq!(app.asks().len(), 2);
		app.answer("b.mtl", Ok(blue));
		app.answer("a.mtl", Err("not found"));
		assert_eq!(diffuse(app.mesh(), "paint"), Some([0.0, 0.0, 1.0]));
		assert_eq!(app.asks(), ["b.png"]);
	}

	#[test]
	fn windows_library_paths_ask_with_slashes_and_maps_resolve_from_the_library() {
		let obj = b"mtllib mats\\a.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\n\
			usemtl wood\nf 1/1 2/2 3/3\n";
		let mut app = App::open(obj, "house.obj");
		assert_eq!(app.asks(), ["mats/a.mtl"]);
		app.answer("mats/a.mtl", Ok(b"newmtl wood\nmap_Kd tex\\oak.png\n"));
		assert_eq!(app.asks(), ["mats/tex/oak.png"]);
	}

	#[test]
	fn a_texture_falls_back_to_its_next_candidate_until_one_decodes() {
		let wrl = b"#VRML V2.0 utf8\nShape { appearance Appearance { texture ImageTexture {\n\
			url [\"http://example.com/a.png\" \"missing.png\" \"bad.png\" \"good.png\"] } }\n\
			geometry Box {} }\n";
		let mut app = App::open(wrl, "scene.wrl");
		assert_eq!(app.asks(), ["missing.png"], "the remote one is not fetched");
		app.answer("missing.png", Err("no such file"));
		assert_eq!(app.asks(), ["bad.png"]);
		app.answer("bad.png", Ok(b"not an image"));
		app.until("the decode to fail", |app| !app.asked.borrow().is_empty());
		assert_eq!(app.asks(), ["good.png"]);
		app.answer("good.png", Ok(&png(&[Rgba8::new(0, 128, 255, 255)])));
		app.settle();
		assert_eq!(app.failed(), ["bad.png", "missing.png"]);
		let model = app.shown();
		assert_eq!(model.textures().len(), 1);
		assert!(
			model
				.materials()
				.iter()
				.any(|m| m.maps.iter().any(Option::is_some))
		);
	}

	#[test]
	fn embedded_images_texture_the_model_without_any_request() {
		let wrl = b"#VRML V2.0 utf8\nShape { appearance Appearance {\n\
			texture PixelTexture { image 2 1 3 0xFF0000 0x0000FF } } geometry Box {} }\n";
		let mut app = App::open(wrl, "scene.wrl");
		app.settle();
		assert!(app.asks().is_empty());
		let model = app.shown();
		assert_eq!(model.textures().len(), 1);
		assert_eq!(model.textures()[0].bytes[..4], [255, 0, 0, 255]);
	}

	#[test]
	fn inlines_merge_nested_skipping_cycles_and_falling_back_past_missing_files() {
		let top = b"#VRML V2.0 utf8\nInline { url \"a.wrl\" }\n\
			Transform { translation 5 0 0 children Inline { url [\"missing.wrl\" \"sub/b.wrl\"] } }\n";
		// `a.wrl` inlines the top file back: a cycle, not followed.
		let a = b"#VRML V2.0 utf8\nShape { geometry Box {} }\nInline { url \"top.wrl\" }\n";
		// Relative to its own folder: `sub/c.wrl`.
		let b = b"#VRML V2.0 utf8\nShape { geometry Box { size 1 1 1 } }\nInline { url \"c.wrl\" }\n";
		let mut app = App::open(top, "models/top.wrl");
		assert!(app.mesh().is_empty(), "a scene of inlines only still shows");
		assert_eq!(app.asks(), ["a.wrl", "missing.wrl"]);
		app.answer("missing.wrl", Err("no such file"));
		assert_eq!(app.asks(), ["sub/b.wrl"]);
		app.answer("a.wrl", Ok(&gzip(a)));
		app.answer("sub/b.wrl", Ok(b));
		app.until("both merged", |app| app.mesh().stats.triangles == 24);
		assert_eq!(app.asks(), ["sub/c.wrl"]);
		app.answer("sub/c.wrl", Err("no such file"));
		app.settle();
		assert_eq!(app.failed(), ["missing.wrl", "sub/c.wrl", "top.wrl"]);
		let bounds = app.mesh().bounds().expect("geometry");
		assert!(bounds.max[0] >= 5.4, "b sits under its transform: {bounds:?}");
		assert_eq!(app.shown().parts().len(), app.mesh().parts.len());
		assert!(!app.model().hollow);
	}

	#[test]
	fn a_world_of_a_background_alone_shows_its_sky() {
		let mut app = App::open(b"#VRML V2.0 utf8\nBackground { skyColor 0 0 1 }\n", "sky.wrl");
		app.settle();
		assert!(app.model().failure.is_none(), "{:?}", app.model().failure);
		assert!(!app.model().hollow);
		assert!(app.shown().is_empty());
		let sky = app
			.model()
			.stage
			.look()
			.background
			.clone()
			.expect("a backdrop");
		assert_eq!(sky.sky_colors, [[0.0, 0.0, 1.0]]);
	}

	#[test]
	fn a_scene_whose_inlines_all_fail_says_it_shows_nothing() {
		let top = b"#VRML V2.0 utf8\nInline { url \"gone.wrl\" }\n";
		let mut app = App::open(top, "top.wrl");
		assert_eq!(app.asks(), ["gone.wrl"]);
		app.answer("gone.wrl", Err("no such file"));
		app.settle();
		assert!(app.model().hollow);
		assert!(app.model().failure.is_none(), "not an error: the popover still lists why");
	}

	/// A glTF whose one triangle is in the buffer `tri.bin` beside it.
	const GLTF: &[u8] = br#"{"asset":{"version":"2.0"},
		"buffers":[{"uri":"tri.bin","byteLength":36}],
		"bufferViews":[{"buffer":0,"byteLength":36}],
		"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3",
			"min":[0,0,0],"max":[1,1,0]}],
		"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
		"nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}],"scene":0}"#;

	/// `tri.bin`: the triangle's three positions.
	fn tri_bin() -> Vec<u8> {
		[0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
			.iter()
			.flat_map(|v| v.to_le_bytes())
			.collect()
	}

	/// The states of the files the parses needed, by path.
	fn needed(app: &App) -> Vec<(&str, &str)> {
		app.model()
			.required
			.iter()
			.map(|r| {
				let state = match &r.state {
					FileState::Waiting => "waiting",
					FileState::Read => "read",
					FileState::Missing(_) => "missing",
				};
				(r.path.as_str(), state)
			})
			.collect()
	}

	#[test]
	fn the_files_a_model_needs_load_and_it_parses_again_with_them() {
		let mut app = App::open(GLTF, "models/duck.gltf");
		assert_eq!(app.model().facts().format, "glTF");
		assert!(app.mesh().is_empty(), "the geometry waits for its buffer");
		assert!(!app.model().hollow, "not hollow while the buffer is on its way");
		assert_eq!(app.asks(), ["tri.bin"], "relative to the model's folder");
		assert!(!app.model().settled());
		app.answer("tri.bin", Ok(&tri_bin()));
		app.until("the parse again", |app| {
			app.model().parse.is_none() && app.mesh().stats.triangles == 1
		});
		app.settle();
		assert_eq!(needed(&app), [("tri.bin", "read")]);
		assert_eq!(app.model().rounds, 2);
		assert!(app.asks().is_empty(), "nothing more is needed");
		assert!(!app.model().hollow);
		assert_eq!(app.shown().parts().len(), app.mesh().parts.len());

		// Loading the same file again keeps the files read for it.
		app.with_model(|doc, m| m.load(doc, Arc::from(GLTF), "models/duck.gltf", &Wake::Noop));
		app.until("the parse", |app| app.model().parse.is_none());
		assert!(app.asks().is_empty());
		assert_eq!(app.mesh().stats.triangles, 1);
		assert_eq!(app.model().rounds, 1);
	}

	#[test]
	fn a_file_a_model_needs_that_cannot_be_read_is_a_fact_and_asked_once() {
		let mut app = App::open(GLTF, "duck.gltf");
		assert_eq!(app.asks(), ["tri.bin"]);
		app.answer("tri.bin", Err("no such file"));
		app.settle();
		// Nothing new was read: no parse again, no request again.
		assert_eq!(app.model().rounds, 1);
		assert!(app.asks().is_empty());
		assert_eq!(needed(&app), [("tri.bin", "missing")]);
		assert_eq!(app.model().files.get("tri.bin"), aiden_mesh::Lookup::Absent);
		assert!(app.model().hollow, "its geometry is in the missing file");
		assert!(app.model().failure.is_none(), "not an error: the popover lists why");
		// A late or repeated answer changes nothing.
		app.answer("tri.bin", Ok(&tri_bin()));
		app.settle();
		assert_eq!(app.model().rounds, 1);
	}

	#[test]
	fn needed_files_past_the_limits_are_facts_not_requests() {
		let mut app = App::open(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", "a.obj");
		app.with_model(|_, model| {
			model.ask_files(&[String::from("http://example.com/b.bin"), String::from("a.bin")]);
			assert_eq!(model.requests.queue, ["a.bin"], "a URL is not fetched");
			assert_eq!(model.files.get("http://example.com/b.bin"), aiden_mesh::Lookup::Absent);
			// Asked already: not again.
			model.ask_files(&[String::from("a.bin")]);
			assert_eq!(model.required.len(), 2);
			let many: Vec<String> = (0..MAX_FILES).map(|i| format!("part{i}.bin")).collect();
			model.ask_files(&many);
			assert_eq!(model.required.len(), MAX_FILES + 2);
			let over = model.required.last().expect("asked");
			assert!(matches!(&over.state, FileState::Missing(why) if why.contains("512 files")));
			// The refused URL counts among them.
			assert_eq!(model.requests.queue.len(), MAX_FILES - 1);
			model.required.clear();
			model.rounds = MAX_ROUNDS;
			model.ask_files(&[String::from("deep.usda")]);
			assert!(
				matches!(&model.required[0].state, FileState::Missing(why) if why.contains("deep"))
			);
		});
	}

	#[test]
	fn texture_candidates_fall_back_to_the_bare_name_in_either_case() {
		let mut paths = vec![String::from("C:/Users/x/wood.TGA")];
		fallbacks(&mut paths);
		assert_eq!(paths, [
			"C:/Users/x/wood.TGA",
			"wood.TGA",
			"wood.tga",
			"textures/wood.TGA",
			"textures/wood.tga"
		]);
		let mut paths = vec![String::from("Maps/Brick.PNG"), String::from("brick.png")];
		fallbacks(&mut paths);
		assert_eq!(paths, [
			"Maps/Brick.PNG",
			"brick.png",
			"maps/brick.png",
			"Brick.PNG",
			"textures/Brick.PNG",
			"textures/brick.png"
		]);

		// A Windows path from the author's disk: the TGA beside the model,
		// lowercased in a textures folder, loads (by its extension: TGA has
		// no signature).
		let obj = b"newmtl wood\nmap_Kd C:\\Users\\x\\wood.TGA\nv 0 0 0\nv 1 0 0\nv 0 1 0\n\
			vt 0 0\nvt 1 0\nvt 0 1\nusemtl wood\nf 1/1 2/2 3/3\n";
		let mut app = App::open(obj, "chair.obj");
		for path in ["C:/Users/x/wood.TGA", "wood.TGA", "wood.tga", "textures/wood.TGA"] {
			assert_eq!(app.asks(), [path]);
			app.answer(path, Err("no such file"));
		}
		assert_eq!(app.asks(), ["textures/wood.tga"]);
		// An uncompressed true-color 1 × 1 TGA: a blue pixel (BGR).
		let mut tga = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 24, 0];
		tga.extend([255, 0, 0]);
		app.answer("textures/wood.tga", Ok(&tga));
		app.settle();
		assert!(matches!(app.model().textures[0].state, TextureState::Ready(_)));
		assert_eq!(app.failed(), ["C:/Users/x/wood.TGA"], "only the path the model names");
		assert_eq!(app.shown().textures().len(), 1);
	}

	#[test]
	fn maps_in_every_slot_load_and_one_image_serves_every_map_naming_it() {
		let obj = b"newmtl a\nKd 1 0 0\nnewmtl b\nKd 0 1 0\nv 0 0 0\nv 1 0 0\nv 0 1 0\n\
			vt 0 0\nvt 1 0\nvt 0 1\nusemtl a\nf 1/1 2/2 3/3\nusemtl b\nf 1/1 3/3 2/2\n";
		let mut app = App::open(obj, "kit.obj");
		assert!(app.asks().is_empty());
		let image: Arc<[u8]> = Arc::from(png(&[Rgba8::new(10, 20, 30, 255)]));
		let encoded = |name: &str, bytes: Arc<[u8]>| {
			Some(Map::new(MapSource::Encoded { name: name.to_owned(), bytes }))
		};
		app.with_model(|_, model| {
			let mesh = Arc::make_mut(model.mesh.as_mut().expect("parsed"));
			let [a, b] = &mut mesh.materials[..] else {
				panic!("two materials");
			};
			a.diffuse_map = Some(Map::file(String::from("wood.png")));
			a.normal_map = Some(Map::file(String::from("n.png")));
			b.diffuse_map = Some(Map::file(String::from("wood.png")));
			b.metallic_map = encoded("image/png", Arc::clone(&image));
			// The same image in another allocation: still decoded once.
			b.roughness_map = encoded("image/png", Arc::from(&image[..]));
			b.emissive_map = encoded("data:image/png;base64,AAAA", Arc::from(&b"not an image"[..]));
			b.occlusion_map = Some(Map::new(MapSource::Pixels(Arc::new(aiden_mesh::Pixels {
				width:      1,
				height:     1,
				rgba:       vec![Rgba8::new(255, 255, 255, 255)],
				components: 1,
			}))));
			model.ask_textures();
			model.stale = true;
		});
		assert_eq!(app.asks(), ["wood.png", "n.png"], "encoded images ask for nothing");
		let of =
			|app: &App, material: usize, slot: Slot| app.model().texture_of[material][slot as usize];
		assert_eq!(of(&app, 0, Slot::Diffuse), of(&app, 1, Slot::Diffuse));
		assert_eq!(of(&app, 1, Slot::Metallic), of(&app, 1, Slot::Roughness));
		assert_eq!(of(&app, 1, Slot::Occlusion), None, "the build draws embedded pixels");
		assert_eq!(app.model().textures.len(), 4);
		app.answer("wood.png", Ok(&png(&[Rgba8::new(200, 100, 50, 255)])));
		app.answer("n.png", Ok(&png(&[Rgba8::new(128, 128, 255, 255)])));
		app.settle();
		let ready = app
			.model()
			.textures
			.iter()
			.filter(|t| matches!(t.state, TextureState::Ready(_)))
			.count();
		assert_eq!(ready, 3);
		assert_eq!(app.failed(), ["data:image/png;base64,AAAA"]);
		assert_eq!(display(app.failed()[0]), "data:image/png", "the popover hides the payload");
		assert_eq!(image_name("image/png"), "image/png");
		assert_eq!(image_name("tex/wood.png"), "wood.png");
	}

	/// `lib/thing.wrl`: the prototype `Thing`, a box.
	const THING: &[u8] = b"#VRML V2.0 utf8\nPROTO Thing [] { Shape { geometry Box {} } }\n";

	#[test]
	fn externproto_files_are_asked_and_used() {
		let top = b"#VRML V2.0 utf8\n\
			EXTERNPROTO Thing [] [\"http://example.com/t.wrl\" \"lib/thing.wrl\"]\nThing {}\n";
		let mut app = App::open(top, "models/top.wrl");
		assert!(app.mesh().is_empty(), "the instance waits for its prototype");
		assert_eq!(app.asks(), ["lib/thing.wrl"], "the remote url is passed over");
		app.answer("lib/thing.wrl", Ok(THING));
		app.until("the parse again", |app| {
			app.model().parse.is_none() && app.mesh().stats.triangles == 12
		});
		app.settle();
		assert_eq!(app.model().rounds, 2);
		assert!(!app.model().hollow);

		// An inlined scene's prototype file is relative to the inline's
		// folder; once read, the scene parses again with it.
		let top = b"#VRML V2.0 utf8\nInline { url \"sub/a.wrl\" }\n";
		let a = b"#VRML V2.0 utf8\nEXTERNPROTO Thing [] \"lib/thing.wrl\"\nThing {}\n";
		let mut app = App::open(top, "top.wrl");
		assert_eq!(app.asks(), ["sub/a.wrl"]);
		app.answer("sub/a.wrl", Ok(a));
		app.until("its prototype asked", |app| {
			app.asked.borrow().iter().any(|p| p == "sub/lib/thing.wrl")
		});
		app.asked.borrow_mut().clear();
		app.answer("sub/lib/thing.wrl", Ok(THING));
		app.until("the inline asked again", |app| {
			app.asked.borrow().iter().any(|p| p == "sub/a.wrl")
		});
		app.asked.borrow_mut().clear();
		app.answer("sub/a.wrl", Ok(a));
		app.until("the instance drawn", |app| app.mesh().stats.triangles == 12);
		app.settle();
		assert!(app.asks().is_empty(), "nothing more is needed");
	}

	#[test]
	fn inline_files_name_the_model_files_from_the_inline_folder() {
		assert_eq!(relative("sub", "sub/lib/a.wrl").as_deref(), Some("lib/a.wrl"));
		assert_eq!(relative("sub/deep", "a.wrl").as_deref(), Some("../../a.wrl"));
		assert_eq!(relative("sub/x", "sub/y/a.wrl").as_deref(), Some("../y/a.wrl"));
		assert_eq!(relative("", "a.wrl").as_deref(), Some("a.wrl"));
		assert_eq!(relative("sub", "/abs/a.wrl").as_deref(), Some("/abs/a.wrl"));
		assert_eq!(relative("../up", "a.wrl"), None, "no way back down from above");
		assert_eq!(relative("../up", "../up/a.wrl").as_deref(), Some("a.wrl"));
		assert_eq!(relative("/abs", "a.wrl"), None);
		let mut files = Files::default();
		files.insert("sub/lib/a.wrl", Arc::from(&b"x"[..]));
		files.insert("b.wrl", Arc::from(&b"y"[..]));
		let gone =
			Required { path: String::from("sub/gone.wrl"), state: FileState::Missing(String::new()) };
		let rebased = inline_files(&files, &[gone], "sub");
		assert_eq!(rebased.get("lib/a.wrl"), aiden_mesh::Lookup::Found(b"x"));
		assert_eq!(rebased.get("../b.wrl"), aiden_mesh::Lookup::Found(b"y"));
		assert_eq!(rebased.get("gone.wrl"), aiden_mesh::Lookup::Absent);
		assert_eq!(rebased.get("sub/lib/a.wrl"), aiden_mesh::Lookup::Unknown);
		assert!(rebased.fonts().is_some(), "inlined text draws too");
	}

	#[test]
	fn panorama_faces_load_like_maps() {
		let wrl = b"#VRML V2.0 utf8\nBackground { skyColor 0 0 1 frontUrl \"sky/front.png\"\n\
			backUrl \"http://example.com/back.png\" topUrl [\"missing.png\" \"sky/top.png\"] }\n\
			Shape { geometry Box {} }\n";
		let mut app = App::open(wrl, "harbour.wrl");
		assert_eq!(app.asks(), ["sky/front.png", "missing.png"], "front, then top");
		app.answer("sky/front.png", Ok(&png(&[Rgba8::new(0, 0, 255, 255)])));
		app.answer("missing.png", Err("no such file"));
		assert_eq!(app.asks(), ["sky/top.png"]);
		app.answer("sky/top.png", Ok(&png(&[Rgba8::new(255, 255, 255, 255)])));
		app.settle();
		assert_eq!(app.failed(), ["missing.png"]);
		let textures = app.model().decoded();
		assert!(textures.file("sky/front.png").is_some() && textures.file("sky/top.png").is_some());
		assert!(textures.file("missing.png").is_some(), "by every url the face names");
		let mesh = app.mesh().clone();
		let not_loaded = app.model().not_loaded(&mesh);
		assert!(not_loaded.contains(&(
			String::from("http://example.com/back.png"),
			String::from(remote_why(Resource::Background))
		)));
		assert_eq!(app.shown().textures().len(), 2, "both faces reach the model");
	}

	/// The texts of the elements matching `selector`.
	fn texts(app: &App, selector: &str) -> Vec<String> {
		app.doc
			.query_all(selector)
			.expect("a selector")
			.into_iter()
			.map(|n| app.doc.text_content(n))
			.collect()
	}

	#[test]
	fn the_popover_names_the_world_its_viewpoints_and_what_is_not_shown() {
		let wrl = b"#VRML V2.0 utf8\n\
			WorldInfo { title \"Harbour\" info [\"Built in 1997\" \"\"] }\n\
			Viewpoint { description \"Pier\" }\n\
			Viewpoint { description \"\" }\n\
			DEF Tower Viewpoint { position 0 50 0 description \"Tower\" }\n\
			Script { url \"javascript: function f() {}\" }\n\
			Sound { source AudioClip { url \"horn.wav\" } }\n\
			Shape { appearance Appearance { texture MovieTexture { url \"http://example.com/m.mpg\" } }\n\
				geometry Box {} }\n\
			Inline { url \"http://example.com/far.wrl\" }\n\
			Anchor { url \"https://example.com/\" children Shape { geometry Sphere {} } }\n";
		let mut app = App::open(wrl, "models/harbour.wrl");
		app.settle();
		app.with_model(|doc, model| model.toggle_info(doc));
		assert_eq!(texts(&app, ".ed-mdl-info .ed-info-t"), ["Harbour"], "WorldInfo names it");
		assert_eq!(texts(&app, ".ed-mdl-about p"), ["Built in 1997"]);
		assert_eq!(texts(&app, ".ed-mdl-vp"), ["Pier", "Tower"], "no description: not listed");
		assert_eq!(texts(&app, ".ed-mdl-vp.on"), ["Pier"], "the first is bound at load");
		app.with_model(|doc, model| model.bind_viewpoint(doc, 2));
		app.frame();
		assert_eq!(texts(&app, ".ed-mdl-vp.on"), ["Tower"]);
		let missing = texts(&app, ".ed-mdl-miss .ed-mdl-mn");
		for url in ["http://example.com/m.mpg", "http://example.com/far.wrl", "https://example.com/"]
		{
			assert!(missing.iter().any(|m| m == url), "{url} in {missing:?}");
		}
		for fact in ["1 script", "1 movie texture", "1 sound"] {
			assert!(missing.iter().any(|m| m == fact), "{fact} in {missing:?}");
		}
		assert!(!missing.iter().any(|m| m == "horn.wav"), "audio is not asked for at all");

		let mut mesh = app.mesh().clone();
		mesh.fonts_missing = true;
		let shown = not_shown(&mesh, 3);
		assert!(shown.iter().any(|(what, _)| what == "Text"));
		assert!(shown.iter().any(|(what, _)| what == "3 lights"));
		mesh.unsupported = aiden_mesh::Unsupported::default();
		mesh.fonts_missing = false;
		assert!(not_shown(&mesh, 0).is_empty());
	}

	#[test]
	fn a_named_viewpoint_binds_once_the_scene_parsed() {
		let wrl = b"#VRML V2.0 utf8\nViewpoint { description \"Pier\" }\n\
			DEF Tower Viewpoint { position 0 50 0 description \"Tower\" }\nShape { geometry Box {} }\n";
		let mut app = App::empty();
		app.with_model(|doc, model| {
			model.show_viewpoint(doc, "Tower");
			model.load(doc, Arc::from(&wrl[..]), "harbour.wrl", &Wake::Noop);
		});
		app.settle();
		assert_eq!(app.model().stage.bound_viewpoint(), Some(1));
		app.with_model(|doc, model| model.show_viewpoint(doc, "Nowhere"));
		assert_eq!(app.model().stage.bound_viewpoint(), Some(1), "an unknown name changes nothing");
	}

	#[test]
	fn an_anchor_click_opens_its_file_from_the_model_folder() {
		let wrl = b"#VRML V2.0 utf8\n\
			Anchor { url \"../next/b.wrl#Tower\" parameter \"target=_blank\"\n\
				children Shape { geometry Box {} } }\n";
		let mut app = App::open(wrl, "models/a.wrl");
		app.settle();
		let click = |down| aiden_mesh::vrml::Pointer {
			origin: [0.0, 0.0, 10.0].into(),
			direction: [0.0, 0.0, -1.0].into(),
			down,
			over_stage: true,
		};
		for down in [true, false] {
			app.with_model(|doc, model| {
				model.stage.world(doc, |w| w.pointer(w.now(), &click(down)));
			});
		}
		app.until("the open", |app| !app.opened.borrow().is_empty());
		let opened = app.opened.borrow();
		let (target, mods) = &opened[0];
		assert_eq!(target, &OpenTarget::Path {
			path:     String::from("../next/b.wrl"),
			line:     None,
			col:      None,
			fragment: Some(String::from("Tower")),
		});
		assert!(mods.alt, "target=_blank opens beside");
		assert!(new_target("target=frame2") && !new_target("target=_self") && !new_target("x=1"));
	}
}
