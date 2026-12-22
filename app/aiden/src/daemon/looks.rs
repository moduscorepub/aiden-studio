//! How every screen looks and behaves ([`Looks`]): what a window sets, the
//! daemon client keeps for the screens it hands out and every daemon applies
//! to its panes.

use aiden_term::{PromptConfig, SurfaceEnv, Theme};

/// The screen settings a window gives every pane, its own and its daemons':
/// colors, the surface `hello`, scrollback, native prompts and the prompt bar.
#[derive(Clone, Debug)]
pub struct Looks {
	/// The colors programs see.
	pub theme:         Theme,
	/// What screens tell programs in the surface `hello`, and whether new
	/// shells get lenses and native completion.
	pub surfaces:      SurfaceEnv,
	/// Lines of scrollback each pane keeps.
	pub scrollback:    usize,
	/// Shells draw native prompt bars (off: a daemon forks shells without).
	pub native_prompt: bool,
	/// How Aiden-rendered prompts look.
	pub prompt:        PromptConfig,
	/// A preview shown instead of [`Self::prompt`] while the user hovers a
	/// choice.
	pub preview:       Option<PromptConfig>,
}

/// The look before anyone says otherwise: default colors, surfaces off,
/// [`crate::profile::SCROLLBACK_LINES`] of scrollback, native prompts on, the
/// default prompt bar and no preview. A daemon client starts from it until
/// its window tells it more; the daemon replaces the surfaces with its
/// settings' at once.
impl Default for Looks {
	fn default() -> Self {
		Self {
			theme:         Theme::default(),
			surfaces:      SurfaceEnv::default(),
			scrollback:    crate::profile::SCROLLBACK_LINES,
			native_prompt: true,
			prompt:        PromptConfig::default(),
			preview:       None,
		}
	}
}
