//! Development hook rewriting WGSL sources as their modules are created.
//!
//! The built-in shaders are compiled in (`include_str!`); with the
//! `shader-patch` feature, a patch installed by [`set_shader_patch`] sees
//! each module's full source (after concatenation and substitutions) and may
//! return a replacement. `shader-bench` uses it to run edited shader files
//! without rebuilding. Without the feature [`patch_wgsl`] returns the source
//! unchanged.

use std::borrow::Cow;
#[cfg(feature = "shader-patch")]
use std::sync::OnceLock;

/// Rewrites a module's source, or `None` to keep it.
#[cfg(feature = "shader-patch")]
pub type ShaderPatch = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[cfg(feature = "shader-patch")]
static PATCH: OnceLock<ShaderPatch> = OnceLock::new();

/// Installs the process's shader patch, before any module is created;
/// returns `false` (keeping the first) when one is already installed.
#[cfg(feature = "shader-patch")]
pub fn set_shader_patch(patch: impl Fn(&str) -> Option<String> + Send + Sync + 'static) -> bool {
	PATCH.set(Box::new(patch)).is_ok()
}

/// The source to create a WGSL module from: `src`, rewritten by the
/// installed [`set_shader_patch`] patch (feature `shader-patch`). Every
/// `create_shader_module` of a repo shader goes through it.
pub fn patch_wgsl(src: &str) -> Cow<'_, str> {
	#[cfg(feature = "shader-patch")]
	if let Some(patched) = PATCH.get().and_then(|patch| patch(src)) {
		return Cow::Owned(patched);
	}
	Cow::Borrowed(src)
}
