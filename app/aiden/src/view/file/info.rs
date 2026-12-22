//! A phone's `ⓘ` on a file page: what the shown image or model is, as a
//! sheet at its Medium detent (`aiden_editor::FileAction::Info`).
//!
//! An image lists its facts as rows (size, kind, file size, color and
//! depth, frames). A model shows its counts as stat tiles (vertices, faces,
//! triangles, size) over its materials, each with its color swatch and its
//! texture's name or its color.

use aiden_color::{Rgb8, Rgba};
use aiden_editor::{ImageFacts, ModelDetails, ModelFacts, human_size};
use aiden_ui::{Document, NodeId, RetainedComponent, ui};

use crate::{
	session::Pane,
	view::{
		Aiden,
		phone_sheet::{self, Detent, Row, Spec},
	},
};

/// What the sheet shows.
enum Facts {
	/// An image's rows.
	Image(Vec<(std::borrow::Cow<'static, str>, String)>),
	/// A model's tiles and materials.
	Model(ModelFacts, ModelDetails),
}

/// Opens the facts of file block `id`'s shown view as a sheet: the
/// image's rows, or the model's tiles and materials.
pub(super) fn info(app: &mut Aiden, id: u64) {
	let Some(name) = app
		.session
		.pane(id)
		.and_then(Pane::file)
		.map(|b| b.file.name().to_owned())
	else {
		return;
	};
	let Some(view) = app
		.stage
		.registered::<aiden_editor::FileHandle>(id)
		.and_then(|h| h.view(&app.ui))
	else {
		return;
	};
	let (sub, facts) = if let Some(f) = view.image_facts(&app.ui) {
		(
			format!("{} × {} · {}", f.width, f.height, human_size(f.bytes)),
			Facts::Image(image_rows(&f)),
		)
	} else if let Some(f) = view.model_facts(&app.ui) {
		let details = view.model_details(&app.ui).unwrap_or_default();
		let sub = format!("{} · {}", f.format, human_size(f.bytes));
		(sub, Facts::Model(f, details))
	} else {
		return;
	};
	let spec = Spec::new(name)
		.sub(sub)
		.at(Detent::Medium)
		.class("fo-info")
		.skins(&[super::PHONE_MEDIA]);
	phone_sheet::open(app, spec, move |app, parts| {
		let ui = &mut app.ui;
		match facts {
			Facts::Image(rows) => {
				let group = phone_sheet::group(
					ui,
					parts.page,
					&aiden_i18n::tr!("files_companion.file_info.facts"),
				);
				for (label, value) in rows {
					Row::new(label).value(value).mount(ui, group);
				}
			},
			Facts::Model(f, details) => model(ui, parts.page, f, details),
		}
	});
}

/// An image's rows: size, kind, file size, then color and depth and the
/// frame count where they apply.
fn image_rows(f: &ImageFacts) -> Vec<(std::borrow::Cow<'static, str>, String)> {
	let mut rows = vec![
		(aiden_i18n::tr!("files_companion.file_info.size"), format!("{} × {}", f.width, f.height)),
		(aiden_i18n::tr!("files_companion.file_info.kind"), f.format.to_owned()),
		(aiden_i18n::tr!("files_companion.file_info.file_size"), human_size(f.bytes)),
	];
	if f.depth > 0 {
		rows.push((
			aiden_i18n::tr!("files_companion.file_info.color"),
			aiden_i18n::tr!(
				"files_companion.file_info.color_depth_bit",
				color = f.color,
				depth = f.depth
			),
		));
	}
	if let Some((_, of)) = f.frame {
		rows.push((aiden_i18n::tr!("files_companion.file_info.frames"), of.to_string()));
	}
	rows
}

/// Inputs to [`ModelInfo`].
struct ModelProps {
	facts:   ModelFacts,
	details: ModelDetails,
}

/// Retained model statistics and material swatches inside the info sheet page.
struct ModelInfo;

impl RetainedComponent for ModelInfo {
	type Action = std::convert::Infallible;
	type Props<'a> = ModelProps;
	type State = ModelProps;

	fn mount(doc: &mut Document, parent: NodeId, props: ModelProps) -> (NodeId, ModelProps) {
		let root = doc.create(aiden_ui::Tag::Div);
		doc.append(parent, root);
		(root, props)
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut ModelProps, props: ModelProps) {
		*state = props;
	}

	fn render(doc: &mut Document, root: NodeId, state: &mut ModelProps) {
		let f = &state.facts;
		let details = &state.details;
		let thousands = aiden_code::find::thousands;
		let mut stats =
			vec![(thousands(f.vertices), aiden_i18n::tr!("files_companion.file_info.vertices"))];
		if f.faces > 0 {
			stats.push((thousands(f.faces), aiden_i18n::tr!("files_companion.file_info.faces")));
		}
		for (n, label) in [
			(f.triangles, aiden_i18n::tr!("files_companion.file_info.triangles")),
			(f.lines, aiden_i18n::tr!("files_companion.file_info.lines")),
			(f.points, aiden_i18n::tr!("files_companion.file_info.points")),
		] {
			if n > 0 {
				stats.push((thousands(n), label));
			}
		}
		// Four tiles fit a row: the size takes the last.
		stats.truncate(3);
		if let Some(size) = &details.size {
			stats.push((size.replace(" × ", "×"), aiden_i18n::tr!("files_companion.file_info.size_2")));
		}
		let dims = details.size.is_some().then(|| stats.len() - 1);
		let mats_label = aiden_i18n::tr!("files_companion.file_info.materials");
		ui!(patch doc, root =>
			<div>
				<div class="fo-stats" role="list"
					aria-label={aiden_i18n::tr!("files_companion.file_info.geometry")}>
					for (index, (value, label)) in stats.into_iter().enumerate(), key = index {
						<div class="fo-stat" class:fo-dims={dims == Some(index)} role="listitem">
							<span class="fo-stat-v">{value}</span>
							<span class="fo-stat-l">{label.into_owned()}</span>
						</div>
					}
				</div>
				if !details.materials.is_empty() {
					<h3 class="ps-section">
						{mats_label.clone()}
						<span class="fo-count">{details.materials.len()}</span>
					</h3>
					<div class="ps-group" role="group" aria-label={mats_label}>
						for (index, m) in details.materials.iter().enumerate(), key = index {
							<button class="ps-row fo-mat" type="button">
								<span class="fo-sw" class:none={m.color.is_none()}
									style:background-color={m.color.map(|rgb| Rgba::from(Rgb8(rgb)))}
									aria-hidden="true"/>
								<span class="ps-lbl">{m.name.clone()}</span>
								<span class="ps-val">{m.note.clone()}</span>
							</button>
						}
					</div>
				}
			</div>
		);
	}
}

/// A model's stat tiles and materials into `page`.
fn model(ui: &mut Document, page: NodeId, facts: ModelFacts, details: ModelDetails) {
	ui.attach_component::<ModelInfo>(page, ModelProps { facts, details });
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn image_rows_name_color_and_frames_only_where_they_apply() {
		let gif = ImageFacts {
			width: 640,
			height: 427,
			format: "GIF",
			depth: 8,
			color: "RGBA",
			bytes: 12_288,
			frame: Some((2, 12)),
			..ImageFacts::default()
		};
		let labels: Vec<_> = image_rows(&gif).into_iter().map(|(l, _)| l).collect();
		assert_eq!(labels, ["Size", "Kind", "File size", "Color", "Frames"]);
		assert_eq!(image_rows(&gif)[3].1, "RGBA · 8-bit");
		assert_eq!(image_rows(&gif)[4].1, "12");
		// A drawing has no depth or frames.
		let svg = ImageFacts { width: 24, height: 24, format: "SVG", ..ImageFacts::default() };
		assert_eq!(image_rows(&svg).len(), 3);
	}
}
