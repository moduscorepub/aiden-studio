//! The ring-fence's word when it holds a paste back (`#ad-dlp-bar`): a bar over
//! the panel's top that moves nothing under it, until it is dismissed. The tab
//! overview has the panel to itself; the bar is back once that closes.

use aiden_studio_icons::Icon;
use aiden_ui::ui;

use super::{StudioAction, page};
use crate::view::{Aiden, peek};

pub(super) fn render(app: &mut Aiden) {
	let held = app.studio.dlp_alert.as_ref().map(|r| {
		(
			format!(
				"Text copied in {} can’t be pasted in {}.",
				page::place(&r.source_entity),
				page::place(&r.target_entity)
			),
			if r.locked_by_mdm {
				"Your organization set this rule. Clone the work as a blueprint instead."
			} else {
				"Clone the work as a blueprint instead."
			},
		)
	});
	let hidden = held.is_none() || peek::level(app) != peek::Level::Closed;
	let (what, instead) = held.unwrap_or_default();
	let root = app.studio.dlp_root;
	let doc = &mut app.ui;
	ui!(patch doc, root =>
		<div id="ad-dlp-bar" role="alert" hidden={hidden}>
			<i:shield-alert/>
			<p><span>{what}</span><span class="instead">{instead}</span></p>
			<button class="btn sm" type="button" on:click={StudioAction::DismissDlp}>"Dismiss"</button>
		</div>
	);
}
