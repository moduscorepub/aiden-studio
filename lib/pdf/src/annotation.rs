//! PDF page annotations (`/Annots`), link actions, form widget values, and
//! appearance streams.

use std::sync::Arc;

use aiden_color::Rgba;
use aiden_hash::HashMap;
use aiden_math::{Affine2, Rect};

use crate::{
	content::interpret_content,
	object::{Dict, ObjRef, Object, Stream, decode_pdf_string, object_to_matrix, object_to_rect},
	ops::{Op, OperatorList},
	outline::{Destination, parse_destination},
	xref::XRef,
};

/// PDF annotation subtype (`/Subtype`, ISO 32000-1 §12.5.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AnnotationType {
	/// Hyperlink or internal navigation link (`/Link`).
	Link,
	/// Sticky note text annotation (`/Text`).
	Text,
	/// Free-text callout or box (`/FreeText`).
	FreeText,
	/// Straight line (`/Line`).
	Line,
	/// Rectangle (`/Square`).
	Square,
	/// Ellipse/circle (`/Circle`).
	Circle,
	/// Text highlight markup (`/Highlight`).
	Highlight,
	/// Text underline markup (`/Underline`).
	Underline,
	/// Squiggly underline markup (`/Squiggly`).
	Squiggly,
	/// Strike-out markup (`/StrikeOut`).
	StrikeOut,
	/// Rubber stamp (`/Stamp`).
	Stamp,
	/// Freehand ink stroke (`/Ink`).
	Ink,
	/// Pop-up window associated with a markup annotation (`/Popup`).
	Popup,
	/// Interactive form field widget (`/Widget`).
	Widget,
	/// Embedded file attachment (`/FileAttachment`).
	FileAttachment,
	/// Any other annotation subtype.
	Other,
}

impl AnnotationType {
	fn from_name(name: &str) -> Self {
		match name {
			"Link" => Self::Link,
			"Text" => Self::Text,
			"FreeText" => Self::FreeText,
			"Line" => Self::Line,
			"Square" => Self::Square,
			"Circle" => Self::Circle,
			"Highlight" => Self::Highlight,
			"Underline" => Self::Underline,
			"Squiggly" => Self::Squiggly,
			"StrikeOut" => Self::StrikeOut,
			"Stamp" => Self::Stamp,
			"Ink" => Self::Ink,
			"Popup" => Self::Popup,
			"Widget" => Self::Widget,
			"FileAttachment" => Self::FileAttachment,
			_ => Self::Other,
		}
	}
}

/// Action triggered by activating an annotation (`/A` or `/Dest`).
#[derive(Clone, Debug, PartialEq)]
pub enum AnnotationAction {
	/// Open an external URI (`/S /URI`).
	Uri(String),
	/// Navigate to a destination within this document (`/S /GoTo` or `/Dest`).
	GoTo(Destination),
	/// Navigate to a destination in another PDF file (`/S /GoToR`).
	GoToRemote {
		/// File specification path or name (`/F`).
		file: String,
		/// Optional destination inside the remote document (`/D`).
		dest: Option<Destination>,
	},
	/// Execute a named viewer action (`/S /Named`, e.g. `NextPage`, `PrevPage`).
	Named(String),
}

/// A parsed PDF page annotation.
#[derive(Clone, Debug)]
pub struct Annotation {
	/// Annotation subtype.
	pub subtype:     AnnotationType,
	/// Annotation bounding rectangle in default user (page) space.
	pub rect:        Rect,
	/// Text contents (`/Contents`).
	pub contents:    Option<String>,
	/// Title or author label (`/T`).
	pub title:       Option<String>,
	/// Resolved action or destination (`/A` / `/Dest`).
	pub action:      Option<AnnotationAction>,
	/// Annotation color (`/C`).
	pub color:       Option<Rgba>,
	/// Quadrilateral coordinates for text markup annotations (`/QuadPoints`).
	pub quad_points: Vec<[f32; 8]>,
	/// Compiled normal appearance stream (`/AP /N`), transformed into page
	/// coordinates.
	pub appearance:  Option<Arc<OperatorList>>,
	/// `AcroForm` field name (for `/Widget` annotations, including parent
	/// chain).
	pub field_name:  Option<String>,
	/// `AcroForm` field value (`/V`).
	pub field_value: Option<String>,
	/// True if the annotation has the `Hidden` or `NoView` flag set (`/F`).
	pub hidden:      bool,
}

/// Parses all annotations listed in a page dictionary's `/Annots` array.
pub(crate) fn parse_page_annotations(
	page_dict: &Dict,
	xref: &XRef,
	page_refs: &HashMap<ObjRef, usize>,
	named_dests: &HashMap<String, Destination>,
) -> Vec<Annotation> {
	let Some(annots_obj) = page_dict.get("Annots") else {
		return Vec::new();
	};
	let Ok(Some(annots_arr)) = xref.resolve_array(annots_obj) else {
		return Vec::new();
	};

	let mut result = Vec::with_capacity(annots_arr.len());
	for item in &annots_arr {
		let Ok(Some(dict)) = xref.resolve_dict(item) else {
			continue;
		};
		result.push(parse_annotation(&dict, xref, page_refs, named_dests));
	}
	result
}

fn parse_annotation(
	dict: &Dict,
	xref: &XRef,
	page_refs: &HashMap<ObjRef, usize>,
	named_dests: &HashMap<String, Destination>,
) -> Annotation {
	let subtype = dict
		.get_name("Subtype")
		.map_or(AnnotationType::Other, AnnotationType::from_name);

	let rect = dict
		.get("Rect")
		.and_then(|o| xref.resolve(o).ok())
		.and_then(|o| object_to_rect(&o))
		.unwrap_or(Rect::ZERO);

	let contents = resolve_text_string(dict.get("Contents"), xref);
	let title = resolve_text_string(dict.get("T"), xref);

	let flags = dict.get_i64("F").unwrap_or(0);
	// Bit 2 (0x02) = Hidden, Bit 6 (0x20) = NoView.
	let hidden = (flags & (0x02 | 0x20)) != 0;

	let color = dict
		.get("C")
		.and_then(|o| xref.resolve_array(o).ok().flatten())
		.and_then(|arr| parse_annot_color(&arr));

	let quad_points = dict
		.get("QuadPoints")
		.and_then(|o| xref.resolve_array(o).ok().flatten())
		.map_or_default(|arr| {
			arr.as_chunks::<8>()
				.0
				.iter()
				.filter_map(|chunk| {
					let mut q = [0.0f32; 8];
					for (i, obj) in chunk.iter().enumerate() {
						q[i] = obj.as_f32()?;
					}
					Some(q)
				})
				.collect()
		});

	let action = parse_annotation_action(dict, xref, page_refs, named_dests);

	let (field_name, field_value) = if subtype == AnnotationType::Widget {
		(resolve_field_name(dict, xref), resolve_field_value(dict, xref))
	} else {
		(None, None)
	};

	let appearance = compile_normal_appearance(dict, rect, xref);

	Annotation {
		subtype,
		rect,
		contents,
		title,
		action,
		color,
		quad_points,
		appearance,
		field_name,
		field_value,
		hidden,
	}
}

fn parse_annotation_action(
	dict: &Dict,
	xref: &XRef,
	page_refs: &HashMap<ObjRef, usize>,
	named_dests: &HashMap<String, Destination>,
) -> Option<AnnotationAction> {
	if let Some(action_obj) = dict.get("A")
		&& let Ok(Some(action_dict)) = xref.resolve_dict(action_obj)
	{
		match action_dict.get_name("S") {
			Some("URI") => {
				if let Some(uri) = resolve_text_string(action_dict.get("URI"), xref) {
					return Some(AnnotationAction::Uri(uri));
				}
			},
			Some("GoTo") => {
				if let Some(d) = action_dict.get("D")
					&& let Some(dest) = parse_destination(d, xref, page_refs, Some(named_dests))
				{
					return Some(AnnotationAction::GoTo(dest));
				}
			},
			Some("GoToR") => {
				let file = extract_file_spec(action_dict.get("F"), xref).unwrap_or_default();
				let dest = action_dict
					.get("D")
					.and_then(|d| parse_destination(d, xref, page_refs, None));
				return Some(AnnotationAction::GoToRemote { file, dest });
			},
			Some("Named") => {
				if let Some(name) = action_dict
					.get("N")
					.and_then(|o| xref.resolve(o).ok())
					.and_then(|o| o.as_name().map(str::to_owned))
				{
					return Some(AnnotationAction::Named(name));
				}
			},
			_ => {},
		}
	}

	if let Some(dest_obj) = dict.get("Dest")
		&& let Some(dest) = parse_destination(dest_obj, xref, page_refs, Some(named_dests))
	{
		return Some(AnnotationAction::GoTo(dest));
	}

	None
}

fn extract_file_spec(obj: Option<&Object>, xref: &XRef) -> Option<String> {
	let obj = obj?;
	let resolved = xref.resolve(obj).ok()?;
	match resolved.as_ref() {
		Object::String(bytes) => Some(decode_pdf_string(bytes)),
		Object::Dict(dict) => resolve_text_string(dict.get("UF"), xref)
			.or_else(|| resolve_text_string(dict.get("F"), xref)),
		_ => None,
	}
}

fn parse_annot_color(arr: &[Object]) -> Option<Rgba> {
	match arr.len() {
		1 => {
			let g = arr[0].as_f32()?.clamp(0.0, 1.0);
			Some(Rgba::new(g, g, g, 1.0))
		},
		3 => {
			let r = arr[0].as_f32()?.clamp(0.0, 1.0);
			let g = arr[1].as_f32()?.clamp(0.0, 1.0);
			let b = arr[2].as_f32()?.clamp(0.0, 1.0);
			Some(Rgba::new(r, g, b, 1.0))
		},
		4 => {
			let c = arr[0].as_f32()?.clamp(0.0, 1.0);
			let m = arr[1].as_f32()?.clamp(0.0, 1.0);
			let y = arr[2].as_f32()?.clamp(0.0, 1.0);
			let k = arr[3].as_f32()?.clamp(0.0, 1.0);
			let r = (1.0 - c) * (1.0 - k);
			let g = (1.0 - m) * (1.0 - k);
			let b = (1.0 - y) * (1.0 - k);
			Some(Rgba::new(r, g, b, 1.0))
		},
		_ => None,
	}
}

fn resolve_text_string(obj: Option<&Object>, xref: &XRef) -> Option<String> {
	let obj = obj?;
	let resolved = xref.resolve(obj).ok()?;
	match resolved.as_ref() {
		Object::String(bytes) => Some(decode_pdf_string(bytes)),
		Object::Name(name) => Some(name.to_string()),
		_ => None,
	}
}

fn resolve_field_name(dict: &Dict, xref: &XRef) -> Option<String> {
	let mut parts = Vec::new();
	if let Some(t) = resolve_text_string(dict.get("T"), xref) {
		parts.push(t);
	}
	let mut parent_obj = dict.get("Parent").cloned();
	let mut depth = 0usize;
	while let Some(p) = parent_obj {
		if depth >= 16 {
			break;
		}
		depth += 1;
		let Ok(Some(pdict)) = xref.resolve_dict(&p) else {
			break;
		};
		if let Some(t) = resolve_text_string(pdict.get("T"), xref) {
			parts.push(t);
		}
		parent_obj = pdict.get("Parent").cloned();
	}
	if parts.is_empty() {
		return None;
	}
	parts.reverse();
	Some(parts.join("."))
}

fn resolve_field_value(dict: &Dict, xref: &XRef) -> Option<String> {
	if let Some(v) = resolve_text_string(dict.get("V"), xref) {
		return Some(v);
	}
	let mut parent_obj = dict.get("Parent").cloned();
	let mut depth = 0usize;
	while let Some(p) = parent_obj {
		if depth >= 16 {
			break;
		}
		depth += 1;
		let Ok(Some(pdict)) = xref.resolve_dict(&p) else {
			break;
		};
		if let Some(v) = resolve_text_string(pdict.get("V"), xref) {
			return Some(v);
		}
		parent_obj = pdict.get("Parent").cloned();
	}
	None
}

fn compile_normal_appearance(
	dict: &Dict,
	annot_rect: Rect,
	xref: &XRef,
) -> Option<Arc<OperatorList>> {
	let ap_dict = xref.resolve_dict(dict.get("AP")?).ok()??;
	let n_obj = ap_dict.get("N")?;
	let (stream, obj_ref) = resolve_appearance_stream(n_obj, dict.get_name("AS"), xref)?;
	let bytes = xref.resolve_stream_bytes(&stream, obj_ref).ok()?;

	let resources = stream
		.dict
		.get("Resources")
		.and_then(|o| xref.resolve_dict(o).ok().flatten());
	let form_matrix = stream
		.dict
		.get("Matrix")
		.and_then(|o| xref.resolve(o).ok())
		.and_then(|o| object_to_matrix(&o))
		.unwrap_or(Affine2::IDENTITY);
	let bbox = stream
		.dict
		.get("BBox")
		.and_then(|o| xref.resolve(o).ok())
		.and_then(|o| object_to_rect(&o));

	let placement = compute_appearance_matrix(annot_rect, bbox, form_matrix);
	let inner = interpret_content(&bytes, resources.as_ref(), xref, placement).ok()?;

	let mut wrapped = OperatorList::new();
	wrapped.push(Op::BeginGroup { bbox, matrix: placement, isolated: false, knockout: false });
	wrapped.ops.extend(inner.ops);
	wrapped.push(Op::EndGroup);
	Some(Arc::new(wrapped))
}

fn resolve_appearance_stream(
	obj: &Object,
	state: Option<&str>,
	xref: &XRef,
) -> Option<(Stream, Option<ObjRef>)> {
	let obj_ref = obj.as_ref();
	let resolved = xref.resolve(obj).ok()?;
	match resolved.as_ref() {
		Object::Stream(s) => Some((s.clone(), obj_ref)),
		Object::Dict(sub) => {
			let chosen = state
				.and_then(|name| sub.get(name))
				.or_else(|| sub.iter().next().map(|(_, v)| v))?;
			let chosen_ref = chosen.as_ref();
			let chosen_resolved = xref.resolve(chosen).ok()?;
			chosen_resolved.as_stream().map(|s| (s.clone(), chosen_ref))
		},
		_ => None,
	}
}

fn compute_appearance_matrix(
	annot_rect: Rect,
	bbox: Option<Rect>,
	form_matrix: Affine2,
) -> Affine2 {
	let Some(bbox) = bbox else {
		return Affine2::from_cols_array(&[1.0, 0.0, 0.0, 1.0, annot_rect.x, annot_rect.y])
			* form_matrix;
	};
	let transformed = bbox.transform(&form_matrix);
	if transformed.w.abs() < 1e-6 || transformed.h.abs() < 1e-6 {
		return form_matrix;
	}
	let sx = annot_rect.w / transformed.w;
	let sy = annot_rect.h / transformed.h;
	let tx = annot_rect.x - transformed.x * sx;
	let ty = annot_rect.y - transformed.y * sy;
	let fit = Affine2::from_cols_array(&[sx, 0.0, 0.0, sy, tx, ty]);
	fit * form_matrix
}
