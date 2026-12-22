//! [`FontView`]: the native font inspector (`Mode::Font`).
//!
//! Unpacks and inspects TTF, OTF, TTC, OTC, WOFF 1.0, and WOFF 2.0 files on a
//! background worker (`work::spawn`), then renders:
//! - Hero header with family, subfamily, format badge, and collection face
//!   picker (when the file has more than one face).
//! - Live editable specimen preview drawn directly from `skrifa` vector
//!   outlines onto the GPU (`aiden_gfx::Path`), with selectable sizes and
//!   typographic guide lines.
//! - Live variable-font axis sliders (`wght`, `wdth`, `opsz`, `slnt`, `ital`,
//!   custom axes) that update both the specimen and glyph grid outlines at
//!   interactive frame rates.
//! - Metrics grid and OpenType `name` table metadata.
//! - Filterable, paginated glyph grid rendered from live `skrifa` outlines.

use std::{borrow::Cow, cell::RefCell, rc::Rc, sync::Arc};

use aiden_code::work;
use aiden_gfx::{FillRule, Paint, Path, Radii, Rect, Size};
use aiden_i18n::tr;
use aiden_icons::Icon;
use aiden_kit::{
	ContinuousSliderAction, ContinuousSliderHandle, SLIDER_SHEET, Select, SelectAction,
	SelectOption, Slider,
};
use aiden_math::{Affine2, Vec2};
use aiden_thread::Wake;
use aiden_ui::{
	Document, NodeId, PaintCx, Painted, Tag, css::Property as P, layout::AvailableSpace, ui,
};

use super::{
	FontDocument, FontFaceInfo, SampleLayout, build_glyph_cell_outline, build_sample_layout,
};

/// Default pangram shown in the editable specimen field.
const DEFAULT_SAMPLE: &str = "The quick brown fox jumps over the lazy dog 0123456789";
/// Selectable specimen sizes (CSS px).
const SAMPLE_SIZES: &[f32] = &[24.0, 36.0, 48.0, 72.0, 96.0];
/// Default specimen size (CSS px).
const DEFAULT_SIZE: f32 = 48.0;
/// Number of glyph cells rendered per page in the glyph grid.
const GLYPHS_PER_PAGE: usize = 96;

/// Shared interactive state between [`FontView`], its DOM event handlers, and
/// its GPU [`Painted`] canvases.
struct FontState {
	/// Parsed font document once the worker completes.
	doc:           Option<FontDocument>,
	/// Active face index into `doc.faces`.
	face_index:    usize,
	/// Editable sample text shown in the specimen preview.
	sample_text:   String,
	/// Active specimen font size (CSS px).
	sample_size:   f32,
	/// Current variation coordinates `(tag, value)` for the active face.
	variations:    Vec<([u8; 4], f32)>,
	/// Monotonic generation bumped whenever face, text, size, or axes change.
	specimen_gen:  u64,
	/// Monotonic generation bumped whenever face or variation axes change.
	variation_gen: u64,
	/// Current filter string for the glyph grid.
	glyph_query:   String,
	/// Current 0-based page in the filtered glyph grid.
	glyph_page:    usize,
	/// Visible glyph canvases to repaint when a variation changes.
	glyph_nodes:   Vec<NodeId>,
}

impl FontState {
	fn new() -> Self {
		Self {
			doc:           None,
			face_index:    0,
			sample_text:   String::from(DEFAULT_SAMPLE),
			sample_size:   DEFAULT_SIZE,
			variations:    Vec::new(),
			specimen_gen:  0,
			variation_gen: 0,
			glyph_query:   String::new(),
			glyph_page:    0,
			glyph_nodes:   Vec::new(),
		}
	}

	fn active_face(&self) -> Option<&FontFaceInfo> {
		self.doc.as_ref()?.faces.get(self.face_index)
	}

	fn reset_variations_for_active_face(&mut self) {
		self.variations = self
			.active_face()
			.map_or_else(Vec::new, |face| face.axes.iter().map(|a| (a.tag, a.default)).collect());
		self.variation_gen = self.variation_gen.wrapping_add(1);
		self.specimen_gen = self.specimen_gen.wrapping_add(1);
	}

	fn filtered_glyph_indices(&self) -> Vec<usize> {
		let Some(face) = self.active_face() else {
			return Vec::new();
		};
		let query = self.glyph_query.trim();
		if query.is_empty() {
			return (0..face.glyphs.len()).collect();
		}
		let lower = query.to_ascii_lowercase();
		let hex_query = lower
			.strip_prefix("u+")
			.or_else(|| lower.strip_prefix("0x"))
			.and_then(|h| u32::from_str_radix(h, 16).ok());
		let single_char = if query.chars().count() == 1 {
			query.chars().next()
		} else {
			None
		};
		face
			.glyphs
			.iter()
			.enumerate()
			.filter(|(_, g)| {
				if let Some(ch) = single_char
					&& g.codepoint == Some(ch)
				{
					return true;
				}
				if let Some(cp) = hex_query
					&& g.codepoint.is_some_and(|c| u32::from(c) == cp)
				{
					return true;
				}
				if let Some(c) = g.codepoint {
					let u_hex = format!("u+{:04x}", u32::from(c));
					if u_hex.contains(&lower) {
						return true;
					}
				}
				if let Some(name) = &g.name
					&& name.to_ascii_lowercase().contains(&lower)
				{
					return true;
				}
				format!("#{}", g.id).contains(&lower) || g.id.to_string() == lower
			})
			.map(|(i, _)| i)
			.collect()
	}
}

/// Interactive native font inspector view (`Mode::Font`).
pub struct FontView {
	/// `div.ed-font`: scrollable root, focusable.
	root:    NodeId,
	/// `.ed-font-col`: centered content column.
	col:     NodeId,
	/// Bytes currently shown or being parsed.
	bytes:   Option<Arc<[u8]>>,
	/// In-flight background parse task.
	reading: Option<work::Handle<Result<FontDocument, String>>>,
	/// Shared interactive inspector state.
	state:   Rc<RefCell<FontState>>,
}

impl FontView {
	/// Mounts an empty font view into `parent`.
	pub fn mount(ui: &mut Document, parent: NodeId) -> Self {
		let mut col = NodeId::default();
		let root = ui!(retain ui, parent =>
			<div class="ed-font" tabindex="0" role="region" aria-label={tr!("data_font.region")}>
				<div ref={&mut col} class="ed-font-col"/>
			</div>
		);
		Self { root, col, bytes: None, reading: None, state: Rc::new(RefCell::new(FontState::new())) }
	}

	/// `.ed-font`, the view's root node.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Inspects font `bytes` on a background worker (`work::spawn`); cheap when
	/// the exact same `Arc` is already shown.
	pub fn show(&mut self, ui: &mut Document, bytes: &Arc<[u8]>, waker: &Wake) {
		if self.bytes.as_ref().is_some_and(|b| Arc::ptr_eq(b, bytes)) {
			return;
		}
		self.clear(ui);
		self.bytes = Some(Arc::clone(bytes));
		self.reading =
			Some(work::spawn(ParseFontTask { bytes: Arc::clone(bytes), done: false }, waker.clone()));
		ui.add_class(self.root, "loading");
	}

	/// Whether background font parsing has finished.
	pub const fn settled(&self) -> bool {
		self.reading.is_none()
	}

	/// One-line summary for the file toolbar facts.
	pub fn summary(&self) -> String {
		let state = self.state.borrow();
		let Some(doc) = state.doc.as_ref() else {
			return String::new();
		};
		let Some(face) = state.active_face() else {
			return String::new();
		};
		let fmt = face.format_label(doc.format);
		let glyphs = tr!("data_font.glyphs_count", count = face.glyph_count);
		if doc.faces.len() > 1 {
			let faces = tr!("data_font.faces", count = doc.faces.len());
			format!("{fmt} · {faces} · {glyphs}")
		} else {
			format!("{fmt} · {glyphs}")
		}
	}

	/// Advances background parsing and mounts the inspector once ready.
	pub fn tick(&mut self, ui: &mut Document) -> bool {
		let mut busy = false;
		if let Some(reading) = &self.reading {
			let mut out = None;
			let done = reading.drain(|res| out = Some(res));
			match out {
				Some(Ok(doc)) => {
					self.reading = None;
					self.draw(ui, doc);
				},
				Some(Err(error)) => {
					self.reading = None;
					self.fail(ui, &error);
				},
				None if done => {
					self.reading = None;
					self.fail(ui, &tr!("data_font.read_stopped"));
				},
				None => busy = true,
			}
		}
		#[cfg(wasm)]
		if busy {
			work::drive(ui);
		}
		busy
	}

	/// Releases resources before the view is unmounted or reset.
	pub fn release(&mut self, ui: &mut Document) {
		self.clear(ui);
		self.bytes = None;
	}

	fn clear(&mut self, ui: &mut Document) {
		self.reading = None;
		{
			let mut st = self.state.borrow_mut();
			st.doc = None;
			st.face_index = 0;
			st.variations.clear();
			st.glyph_query.clear();
			st.glyph_page = 0;
			st.glyph_nodes.clear();
		}
		self.patch_column(ui, None);
		ui.remove_class(self.root, "loading");
		ui.remove_class(self.root, "failed");
	}

	fn draw(&self, ui: &mut Document, doc: FontDocument) {
		ui.remove_class(self.root, "loading");
		{
			let mut st = self.state.borrow_mut();
			st.doc = Some(doc);
			st.reset_variations_for_active_face();
		}
		self.patch_column(ui, None);
	}

	fn fail(&self, ui: &mut Document, why: &str) {
		tracing::warn!(error = why, "cannot read font");
		ui.remove_class(self.root, "loading");
		ui.add_class(self.root, "failed");
		self.patch_column(ui, Some(why));
	}

	/// One template owns the loading, failed and loaded branches. Dropping
	/// the loaded branch retires the picker and its face's handlers together.
	fn patch_column(&self, ui: &mut Document, error: Option<&str>) {
		let st = self.state.borrow();
		let mut host = None;
		let mut picker = None;
		ui!(patch ui, self.col =>
			<div class="ed-font-col">
				if let Some(why) = error {
					<div class="ed-err" role="status">
						<span class="ed-err-ic"><i:type/></span>
						<div class="ed-err-t">{tr!("data_font.read_failed")}</div>
						<div class="ed-err-s">{why}</div>
					</div>
				} else if let Some(doc) = &st.doc {
					if doc.faces.len() > 1 {
						<div class="ed-font-coll">
							<span class="ed-font-coll-lbl">{tr!("data_font.face")}</span>
							<span class="ed-font-coll-pick">
								<Select ref={&mut picker} props={Select::default()
									.options(doc.faces.iter().enumerate().map(|(i, face)| {
										let option = SelectOption::new(i.to_string(), face.display_label());
										if face.axes.is_empty() { option } else { option.detail("VF") }
									}).collect::<Vec<_>>())
									.value(st.face_index.to_string())
									.label(tr!("data_font.face"))
									.sm(true)}/>
							</span>
							<span class="ed-font-coll-n">{tr!("data_font.faces", count = doc.faces.len())}</span>
						</div>
					}
					<div ref={&mut host} class="ed-font-face"/>
				}
			</div>
		);
		drop(st);
		let Some(host) = host else {
			return;
		};
		if let Some(picker) = picker {
			let state = Rc::clone(&self.state);
			ui.on_action::<SelectAction>(picker, move |ui, action| {
				let SelectAction::Change(value) = action;
				let Ok(idx) = value.parse::<usize>() else {
					return true;
				};
				{
					let mut st = state.borrow_mut();
					if st.face_index == idx {
						return true;
					}
					st.face_index = idx;
					st.glyph_page = 0;
					st.reset_variations_for_active_face();
				}
				patch_face(ui, host, &state);
				true
			});
		}
		patch_face(ui, host, &self.state);
	}
}

#[derive(Clone, Copy)]
enum FontAction {
	Sample,
	Size(f32),
	Reset,
	Filter,
	Previous,
	Next,
	Append(Option<char>),
}

/// Nodes shared by the face's actions. The receiver on the face owns these,
/// not the parsed font or a particular page of glyphs.
#[derive(Default)]
struct FaceControls {
	sample: NodeId,
	canvas: NodeId,
	sizes:  NodeId,
	axes:   Vec<(ContinuousSliderHandle, NodeId, f32)>,
	filter: NodeId,
	prev:   NodeId,
	label:  NodeId,
	next:   NodeId,
	grid:   NodeId,
}

impl FaceControls {
	fn act(&self, ui: &mut Document, state: &Rc<RefCell<FontState>>, action: FontAction) {
		let mut st = state.borrow_mut();
		match action {
			FontAction::Sample => ui.input_value(self.sample).clone_into(&mut st.sample_text),
			FontAction::Size(size) => {
				st.sample_size = size;
				patch_sizes(ui, self.sizes, size);
			},
			FontAction::Reset => {
				st.reset_variations_for_active_face();
				for &(handle, value, default) in &self.axes {
					handle.set_value(ui, f64::from(default));
					ui.set_text(value, &format_axis_value(default));
				}
				repaint_variations(ui, self.canvas, &st);
				return;
			},
			FontAction::Append(Some(ch)) => {
				st.sample_text.push(ch);
				ui.set_input_value(self.sample, &st.sample_text);
			},
			FontAction::Append(None) => return,
			FontAction::Filter | FontAction::Previous | FontAction::Next => {
				if matches!(action, FontAction::Filter) {
					ui.input_value(self.filter).clone_into(&mut st.glyph_query);
					st.glyph_page = 0;
				} else if matches!(action, FontAction::Previous) {
					st.glyph_page = st.glyph_page.saturating_sub(1);
				} else {
					st.glyph_page += 1;
				}
				drop(st);
				self.patch_glyph_page(ui, state);
				return;
			},
		}
		st.specimen_gen = st.specimen_gen.wrapping_add(1);
		ui.update_painted::<SpecimenPainted, _>(self.canvas, |_| {});
	}

	/// Key by the face and glyph, not the filtered position. Surviving
	/// glyphs keep their painted outlines when the query changes.
	fn patch_glyph_page(&self, ui: &mut Document, state: &Rc<RefCell<FontState>>) {
		let mut st = state.borrow_mut();
		let indices = st.filtered_glyph_indices();
		let pages = indices.len().div_ceil(GLYPHS_PER_PAGE).max(1);
		st.glyph_page = st.glyph_page.min(pages - 1);
		let page = st.glyph_page;
		let start = page * GLYPHS_PER_PAGE;
		let visible = &indices[start..(start + GLYPHS_PER_PAGE).min(indices.len())];
		ui.set_text(self.label, &tr!("data_font.page_of", page = page + 1, pages = pages));
		ui.set_attr(self.prev, "disabled", page == 0);
		ui.set_attr(self.next, "disabled", page + 1 >= pages);

		let mut nodes = std::mem::take(&mut st.glyph_nodes);
		nodes.resize(visible.len(), NodeId::default());
		let face = st.active_face().expect("mounted font face");
		let cells = visible.iter().enumerate().map(|(slot, &idx)| {
			let glyph = &face.glyphs[idx];
			let gid = glyph.id;
			let cp = glyph
				.codepoint
				.map_or_else(|| format!("#{gid}"), |ch| format!("U+{:04X}", u32::from(ch)));
			let name = glyph
				.name
				.as_deref()
				.map_or_else(|| Cow::Owned(format!("gid {gid}")), Cow::Borrowed);
			let tip = if let Some(ch) = glyph.codepoint {
				format!("{ch}  {cp}  {name} (#{gid})")
			} else {
				format!("{name} (#{gid})")
			};
			(slot, glyph, cp, name, tip)
		});
		ui!(patch ui, self.grid =>
			<div class="ed-font-glyphs-grid">
				if visible.is_empty() {
					<div class="ed-font-empty">{tr!("data_font.no_glyphs")}</div>
				}
				for (slot, glyph, cp, name, tip) in cells, key = (face.index, glyph.id) {
					<button class="ed-font-glyph" title={tip}
						on:pointerdown={|_, ev| ev.stop()} on:click={FontAction::Append(glyph.codepoint)}>
						<div ref={&mut nodes[slot]} class="ed-font-glyph-vec"/>
						<span class="ed-font-glyph-cp">{cp}</span>
						<span class="ed-font-glyph-nm">{name}</span>
					</button>
				}
			</div>
		);
		for (&node, &idx) in nodes.iter().zip(visible) {
			if ui.painted::<GlyphCellPainted>(node).is_none() {
				ui.set_painted(node, GlyphCellPainted::new(state, face.glyphs[idx].id));
			}
		}
		st.glyph_nodes = nodes;
	}
}

fn patch_sizes(ui: &mut Document, sizes: NodeId, selected: f32) {
	ui!(patch ui, sizes =>
		<div class="ed-font-sizes">
			for &size in SAMPLE_SIZES, key = size.to_bits() {
				<button class="ed-font-sz" class:on={(size - selected).abs() < 0.5}
					on:pointerdown={|_, ev| ev.stop()} on:click={FontAction::Size(size)}>
					{format!("{}px", size as u32)}
				</button>
			}
		</div>
	);
}

fn repaint_variations(ui: &mut Document, canvas: NodeId, st: &FontState) {
	ui.update_painted::<SpecimenPainted, _>(canvas, |_| {});
	for &node in &st.glyph_nodes {
		ui.mark_paint(node);
	}
}

/// Switching faces patches the same specimen and filter. Only the axes and
/// glyphs belong to a specific face in the collection.
fn patch_face(ui: &mut Document, host: NodeId, state: &Rc<RefCell<FontState>>) {
	let st = state.borrow();
	let doc = st.doc.as_ref().expect("loaded font");
	let face = &doc.faces[st.face_index];
	let title = if !face.family.is_empty() {
		Cow::Borrowed(face.family.as_str())
	} else if !face.full_name.is_empty() {
		Cow::Borrowed(face.full_name.as_str())
	} else {
		Cow::Owned(face.display_label())
	};
	let fmt_badge = face.format_label(doc.format);
	let mut controls = FaceControls::default();
	let mut axis_slots = vec![(NodeId::default(), NodeId::default()); face.axes.len()];
	let mut names = NodeId::default();
	let metrics = [
		(tr!("data_font.upem"), face.upem.to_string()),
		(tr!("data_font.ascender"), format_metric(face.ascender)),
		(tr!("data_font.descender"), format_metric(face.descender)),
		(tr!("data_font.line_gap"), format_metric(face.line_gap)),
		(
			tr!("data_font.cap_height"),
			face
				.cap_height
				.map_or_else(|| String::from("—"), format_metric),
		),
		(
			tr!("data_font.x_height"),
			face
				.x_height
				.map_or_else(|| String::from("—"), format_metric),
		),
		(tr!("data_font.glyph_count"), face.glyph_count.to_string()),
		(tr!("data_font.format"), String::from(fmt_badge)),
	];

	ui!(patch ui, host =>
		<div class="ed-font-face">
			<div class="ed-font-hero">
				<div class="ed-font-hero-main">
					<div class="ed-font-title">{title}</div>
					<span class="ed-font-sub">{face.subfamily.as_str()}</span>
				</div>
				<div class="ed-font-badges">
					<span class="ed-font-badge">{fmt_badge}</span>
					<span class="ed-font-badge muted">{tr!("data_font.glyphs_count", count = face.glyph_count)}</span>
				</div>
			</div>
			<section class="ed-font-sec">
				<div class="ed-font-sec-head">
					<span class="ed-font-sec-t">{tr!("data_font.specimen")}</span>
					<div ref={&mut controls.sizes} class="ed-font-sizes"/>
				</div>
				<div class="ed-font-spec-card">
					<input ref={&mut controls.sample} class="ed-font-sample-in" autocomplete="off" spellcheck="false"
						aria-label={tr!("data_font.sample_input")} on:input={FontAction::Sample}
						placeholder={tr!("data_font.sample_placeholder")}/>
					<div ref={&mut controls.canvas} class="ed-font-specimen-canvas"/>
				</div>
			</section>
			if !face.axes.is_empty() {
				<section class="ed-font-sec">
					<div class="ed-font-sec-head">
						<span class="ed-font-sec-t">{tr!("data_font.axes")}</span>
						<button class="ed-font-reset" on:pointerdown={|_, ev| ev.stop()}
							on:click={FontAction::Reset}>{tr!("data_font.reset_axes")}</button>
					</div>
					<div class="ed-font-axes">
						for (i, axis) in face.axes.iter().enumerate(), key = (face.index, i) {
							<div class="ed-font-axis">
								<div class="ed-font-axis-meta">
									<span class="ed-font-axis-name">{axis.name.as_str()}</span>
									<span class="ed-font-axis-tag">{axis.tag_str.as_str()}</span>
								</div>
								<span ref={&mut axis_slots[i].0} class="ed-font-axis-sld"/>
								<span ref={&mut axis_slots[i].1} class="ed-font-axis-val">{format_axis_value(st.variations[i].1)}</span>
							</div>
						}
					</div>
				</section>
			}
			<div class="ed-font-info-grid">
				<section class="ed-font-sec">
					<div class="ed-font-sec-head">
						<span class="ed-font-sec-t">{tr!("data_font.metrics")}</span>
					</div>
					<div class="ed-font-metrics">
						for (i, (label, value)) in metrics.into_iter().enumerate(), key = i {
							<div class="ed-font-metric">
								<span class="ed-font-metric-l">{label}</span>
								<span class="ed-font-metric-v">{value}</span>
							</div>
						}
					</div>
				</section>
				<section class="ed-font-sec">
					<div class="ed-font-sec-head">
						<span class="ed-font-sec-t">{tr!("data_font.names")}</span>
					</div>
					<dl ref={&mut names} class="ed-font-dl"/>
				</section>
			</div>
			<section class="ed-font-sec">
				<div class="ed-font-sec-head ed-font-glyphs-head">
					<span class="ed-font-sec-t">{tr!("data_font.glyphs")}</span>
					<input ref={&mut controls.filter} class="ed-font-filter" autocomplete="off" spellcheck="false"
						aria-label={tr!("data_font.filter_glyphs")} on:input={FontAction::Filter}
						placeholder={tr!("data_font.filter_glyphs")}/>
					<div class="ed-font-pager">
						<button ref={&mut controls.prev} class="ed-font-pg-btn" on:pointerdown={|_, ev| ev.stop()}
							on:click={FontAction::Previous}>{tr!("data_font.prev_page")}</button>
						<span ref={&mut controls.label} class="ed-font-pg-lbl"/>
						<button ref={&mut controls.next} class="ed-font-pg-btn" on:pointerdown={|_, ev| ev.stop()}
							on:click={FontAction::Next}>{tr!("data_font.next_page")}</button>
					</div>
				</div>
				<div ref={&mut controls.grid} class="ed-font-glyphs-grid"/>
			</section>
		</div>
	);
	patch_sizes(ui, controls.sizes, st.sample_size);
	ui.set_input_value(controls.sample, &st.sample_text);
	ui.set_input_value(controls.filter, &st.glyph_query);
	let canvas = controls.canvas;
	if ui.painted::<SpecimenPainted>(canvas).is_none() {
		ui.set_painted(canvas, SpecimenPainted::new(state));
	} else {
		ui.update_painted::<SpecimenPainted, _>(canvas, |_| {});
	}

	controls.axes.reserve(face.axes.len());
	for (i, (axis, (slot, value))) in face.axes.iter().zip(axis_slots).enumerate() {
		let min = f64::from(axis.min);
		let max = f64::from(axis.max);
		let span = (max - min).abs();
		let handle = Slider::<()>::continuous(&axis.name, min, max, f64::from(st.variations[i].1))
			.render(ui, slot);
		ui.attach_component_sheets(handle.root, "slider", [&SLIDER_SHEET]);
		let state = Rc::clone(state);
		ui.on_action::<ContinuousSliderAction>(handle.root, move |ui, action| {
			let ContinuousSliderAction::Input(val) = *action else {
				return false;
			};
			let snapped = if span >= 50.0 {
				val.round() as f32
			} else {
				((val * 10.0).round() / 10.0) as f32
			};
			ui.set_text(value, &format_axis_value(snapped));
			let mut st = state.borrow_mut();
			st.variations[i].1 = snapped;
			st.variation_gen = st.variation_gen.wrapping_add(1);
			st.specimen_gen = st.specimen_gen.wrapping_add(1);
			repaint_variations(ui, canvas, &st);
			true
		});
		controls.axes.push((handle, value, axis.default));
	}

	let name_rows = [
		(tr!("data_font.family"), &face.family),
		(tr!("data_font.subfamily"), &face.subfamily),
		(tr!("data_font.full_name"), &face.full_name),
		(tr!("data_font.postscript_name"), &face.postscript_name),
		(tr!("data_font.version"), &face.version),
		(tr!("data_font.designer"), &face.designer),
		(tr!("data_font.manufacturer"), &face.manufacturer),
		(tr!("data_font.license"), &face.license),
		(tr!("data_font.copyright"), &face.copyright),
	];
	// A definition list needs two sibling nodes per populated field.
	ui.reconcile_children(
		names,
		name_rows
			.iter()
			.enumerate()
			.filter(|(_, (_, value))| !value.is_empty())
			.flat_map(|(i, (label, value))| {
				[(names, (i, Tag::Dt), label.as_ref()), (names, (i, Tag::Dd), value.as_str())]
			}),
		|ui, parent, &(_, tag), text| {
			let node = ui.create(tag);
			ui.append(parent, node);
			ui.set_text(node, text);
			node
		},
		|ui, node, _, text| {
			ui.set_text(node, text);
		},
	);
	drop(st);
	controls.patch_glyph_page(ui, state);
	let state = Rc::clone(state);
	ui.on_action::<FontAction>(host, move |ui, action| {
		controls.act(ui, &state, *action);
		true
	});
}

fn format_axis_value(v: f32) -> String {
	if (v - v.round()).abs() < 0.05 {
		format!("{}", v.round() as i32)
	} else {
		format!("{v:.1}")
	}
}

/// Formats an unscaled metric value cleanly.
fn format_metric(v: f32) -> String {
	if (v - v.round()).abs() < 0.05 {
		format!("{}", v.round() as i32)
	} else {
		format!("{v:.1}")
	}
}

// ------------------------------------------------------------- GPU painters

/// Painted canvas drawing the live editable sample text directly from `skrifa`
/// outlines with typographic guide lines.
struct SpecimenPainted {
	state:        Rc<RefCell<FontState>>,
	cached_gen:   u64,
	cached_width: f32,
	layout:       Option<SampleLayout>,
}

impl SpecimenPainted {
	fn new(state: &Rc<RefCell<FontState>>) -> Self {
		Self {
			state:        Rc::clone(state),
			cached_gen:   u64::MAX,
			cached_width: -1.0,
			layout:       None,
		}
	}

	fn ensure_layout(&mut self, width: f32) {
		let st = self.state.borrow();
		let width_q = width.max(120.0).round();
		if self.layout.is_some()
			&& self.cached_gen == st.specimen_gen
			&& (self.cached_width - width_q).abs() < 1.0
		{
			return;
		}
		self.cached_gen = st.specimen_gen;
		self.cached_width = width_q;
		self.layout = st.doc.as_ref().map(|doc| {
			build_sample_layout(
				&doc.sfnt,
				st.face_index as u32,
				&st.sample_text,
				st.sample_size,
				width_q,
				&st.variations,
			)
		});
	}
}

impl Painted for SpecimenPainted {
	fn measure(
		&self,
		_doc: &Document,
		_node: NodeId,
		known: [Option<f32>; 2],
		avail: [AvailableSpace; 2],
	) -> Option<Size> {
		let width = known[0]
			.or(match avail[0] {
				AvailableSpace::Definite(w) => Some(w),
				_ => None,
			})
			.unwrap_or(520.0)
			.max(120.0);
		let st = self.state.borrow();
		let h = st.doc.as_ref().map_or(st.sample_size * 1.8, |doc| {
			build_sample_layout(
				&doc.sfnt,
				st.face_index as u32,
				&st.sample_text,
				st.sample_size,
				width,
				&st.variations,
			)
			.height
		});
		Some(Size::new(width, h))
	}

	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		self.ensure_layout(cx.content.raw().w);
		let Some(layout) = self.layout.as_ref() else {
			return;
		};
		let origin = cx.content.raw().origin();
		let ink = cx.style.color(P::Color);
		let base_guide = Paint::Solid(ink.with_alpha(ink.a() * 0.12));
		let ext_guide = Paint::Solid(ink.with_alpha(ink.a() * 0.06));
		let line_w = (cx.content.raw().w - 16.0).max(0.0);

		for line in &layout.lines {
			let base_y = origin.y + line.baseline_y;
			let cap_y = origin.y + line.cap_y;
			let desc_y = origin.y + line.desc_y;
			cx.scene
				.fill(Rect::new(origin.x + 8.0, base_y, line_w, 1.0), Radii::ZERO, &base_guide);
			cx.scene
				.fill(Rect::new(origin.x + 8.0, cap_y, line_w, 1.0), Radii::ZERO, &ext_guide);
			cx.scene
				.fill(Rect::new(origin.x + 8.0, desc_y, line_w, 1.0), Radii::ZERO, &ext_guide);
		}

		if let Some(path) = &layout.path {
			cx.scene.fill_path(
				path,
				FillRule::NonZero,
				Affine2::from_translation(Vec2::new(origin.x, origin.y)),
				&Paint::Solid(ink),
			);
		}
	}
}

/// Painted glyph preview inside one cell of the paginated glyph grid.
struct GlyphCellPainted {
	state:      Rc<RefCell<FontState>>,
	glyph_id:   u32,
	cached_gen: u64,
	cached_sz:  (u32, u32),
	path:       Option<Path>,
}

impl GlyphCellPainted {
	fn new(state: &Rc<RefCell<FontState>>, glyph_id: u32) -> Self {
		Self {
			state: Rc::clone(state),
			glyph_id,
			cached_gen: u64::MAX,
			cached_sz: (0, 0),
			path: None,
		}
	}
}

impl Painted for GlyphCellPainted {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let w = cx.content.raw().w;
		let h = cx.content.raw().h;
		if w <= 2.0 || h <= 2.0 {
			return;
		}
		let sz_key = (w.round() as u32, h.round() as u32);
		let st = self.state.borrow();
		if self.cached_gen != st.variation_gen || self.cached_sz != sz_key {
			self.cached_gen = st.variation_gen;
			self.cached_sz = sz_key;
			self.path = st.doc.as_ref().and_then(|doc| {
				build_glyph_cell_outline(
					&doc.sfnt,
					st.face_index as u32,
					self.glyph_id,
					w,
					h,
					&st.variations,
				)
			});
		}
		if let Some(path) = &self.path {
			let ink = cx.style.color(P::Color);
			let origin = cx.content.raw().origin();
			cx.scene.fill_path(
				path,
				FillRule::NonZero,
				Affine2::from_translation(Vec2::new(origin.x, origin.y)),
				&Paint::Solid(ink),
			);
		}
	}
}

// ------------------------------------------------------------ worker task

/// Parses font bytes off the UI thread.
struct ParseFontTask {
	bytes: Arc<[u8]>,
	done:  bool,
}

impl work::Task for ParseFontTask {
	type Out = Result<FontDocument, String>;

	fn run(&mut self, _budget: &work::Budget, out: &mut Vec<Self::Out>) -> bool {
		if !self.done {
			self.done = true;
			out.push(super::parse(&self.bytes).map_err(|e| e.to_string()));
		}
		true
	}
}
