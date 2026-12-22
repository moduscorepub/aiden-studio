//! 3D models (OBJ, PLY, VRML97/X3D Classic, STL, glTF, FBX, USD, 3DS) as
//! elements, drawn through gfx's render nodes.
//!
//! [`Model`]s ([`ModelNode`]) render offscreen per draw, depth-tested and
//! multisampled, lit in linear light internally, and composite like images.
//! [`ModelStage`] draws a model with orbit controls, or runs a live VRML
//! scene ([`aiden_mesh::vrml::World`]) with its animation, sensors,
//! viewpoints and navigation ([`Navigate`]); [`build`] turns a parsed
//! [`aiden_mesh::Mesh`] (and the [`Textures`] its maps and panoramas
//! decoded to) into the [`Built`] GPU model and the state it draws under.
//!
//! The file viewer (`aiden-editor`) and kit markdown's model fences share
//! both: a mesh parses on a worker, [`build`] runs there too, and the stage
//! on the UI thread only frames and draws what arrives. The [`Models`]
//! plugin makes markdown views draw ```` ```obj ```` / ```` ```ply ```` /
//! ```` ```wrl ```` … fences as model figures and offscreen captures wait
//! for their streamed models ([`settle_models`]).
//! ```ignore
//! let stage = ModelStage::new(Wheel::Capture);
//! stage.mount(ui, node);
//! let mesh = aiden_mesh::parse(Format::Obj, bytes, Input::Complete,
//! &Files::default())?; let built = build(&mesh, &Textures::default());
//! stage.show(ui, Some(built), mesh.viewpoint);
//! ```

mod build;
mod fence;
mod fonts;
/// Translations for model controls and markdown fences.
pub mod i18n;
mod markdown;
mod model;
mod render;
mod stage;
mod walk;

use std::sync::Once;

use aiden_ui::{
	Document, Plugin,
	headless::{self, Phase},
};

#[cfg(windows)]
pub use self::render::register_pipelines;
pub use self::{
	build::{Built, Texture, Textures, build},
	fence::{settle_models, source_at as fence_source},
	fonts::{ModelFonts, adopt_fonts},
	model::{
		MAX_MODEL_LIGHTS, Model, ModelAlpha, ModelBackground, ModelChannel, ModelFog, ModelLight,
		ModelLightKind, ModelLighting, ModelMap, ModelMaterial, ModelPart, ModelPbr, ModelSlot,
		ModelState, ModelVertex, ModelView, ModelWrap, Topology,
	},
	render::ModelNode,
	stage::{ModelStage, Navigate, Wheel},
};

/// Model fences as a [`Plugin`] (`#[app(plugins = [..])]`, after
/// `aiden_markdown_view::Markdown`).
///
/// Registers the settler offscreen captures wait for streamed models with
/// ([`aiden_ui::headless`]), and
/// makes the app's kit markdown views draw model fences as 3D figures
/// ([`aiden_markdown_view::register_embed`]).
pub struct Models;

impl Plugin for Models {
	fn register() {
		static SETTLERS: Once = Once::new();
		SETTLERS.call_once(|| {
			i18n::init();
			headless::register(Phase::Updates, settle_models);
		});
	}

	fn install(_doc: &mut Document) {
		aiden_markdown_view::register_embed(markdown::embed());
	}
}
