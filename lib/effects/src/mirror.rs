//! CSS mirrored background extension (`-aiden-background-extension:
//! mirror`). The first element child is the source.
//!
//! Only its real subtree is rasterized, in the host's coordinate space, and
//! tiled in alternating reflections across the host's padding box. The host's
//! own extension is never part of that source. Unchanged source content,
//! geometry and raster scale reuse the image; class changes and removal drop
//! it. Preparation visits only opted-in hosts and does no discovery scan in
//! ordinary documents.

use std::{cell::RefCell, sync::OnceLock};

use aiden_hash::HashMap;
use aiden_ui::{
	ComputedStyle, Document, ElementExtension, ExtensionDesc, ExtensionId, Interest, NodeId,
	PaintCx,
	css::{self, Invalidation, Property, PropertyDesc, Syntax, Value},
	gfx, paint, register_extension,
	snapshot::{Snapshot, SnapshotStatus},
};

/// `-aiden-background-extension`, registered by [`crate::Effects`].
static PROPERTY: OnceLock<Property> = OnceLock::new();
/// The mirror extension, registered by [`crate::Effects`].
static EXTENSION: OnceLock<ExtensionId> = OnceLock::new();

/// `-aiden-background-extension` (registered by [`crate::Effects`]).
pub fn property() -> Property {
	*PROPERTY
		.get()
		.expect("`aiden_effects::Effects` registers `-aiden-background-extension`")
}

/// Whether `style` mirrors its first element child across its box.
pub fn enabled(style: &ComputedStyle) -> bool {
	matches!(style.get(property()), Value::Ident("mirror"))
}

/// Registers `-aiden-background-extension` and its element extension.
pub(crate) fn register() {
	let property = css::register_property(PropertyDesc {
		name:         "-aiden-background-extension",
		syntax:       Syntax::Ident(&["none", "mirror"]),
		initial:      "none",
		inherited:    false,
		animatable:   false,
		invalidation: Invalidation::Paint,
	});
	if PROPERTY.set(property).is_err() {
		unreachable!("`Effects` registers once");
	}
	let id = register_extension(ExtensionDesc {
		name:       "background-extension",
		properties: vec![property],
		paints:     Some(enabled),
		transforms: None,
		prepare:    Some(prepare),
		finish:     None,
		create:     |_| -> Box<dyn ElementExtension> { Box::new(Mirrors::default()) },
	});
	if EXTENSION.set(id).is_err() {
		unreachable!("`Effects` registers once");
	}
}

/// Extends `snapshot`, drawn at `source`, over `area` using alternating
/// reflected tiles. The center tile is the original image.
///
/// Clips the
/// extension, not its source, and retains the same GPU image rather than
/// allocating copies. False unless the snapshot is ready and both rects are
/// finite and nonempty.
pub fn draw_mirrored(
	snapshot: &Snapshot,
	scene: &mut gfx::Scene,
	source: gfx::Rect,
	area: gfx::Rect,
	opacity: f32,
) -> bool {
	draw_tiles(snapshot, scene, source, area, opacity, true)
}

fn draw_tiles(
	snapshot: &Snapshot,
	scene: &mut gfx::Scene,
	source: gfx::Rect,
	area: gfx::Rect,
	opacity: f32,
	center: bool,
) -> bool {
	if snapshot.status() != SnapshotStatus::Ready {
		return false;
	}
	if source.w <= 0.0
		|| source.h <= 0.0
		|| area.w <= 0.0
		|| area.h <= 0.0
		|| ![source.x, source.y, source.w, source.h, area.x, area.y, area.w, area.h]
			.into_iter()
			.all(f32::is_finite)
	{
		return false;
	}
	let left = ((area.x - source.x) / source.w).floor() as i32;
	let right = ((area.right() - source.x) / source.w).ceil() as i32;
	let top = ((area.y - source.y) / source.h).floor() as i32;
	let bottom = ((area.bottom() - source.y) / source.h).ceil() as i32;
	scene.push_clip(area, gfx::Radii::ZERO);
	for y in top..bottom {
		for x in left..right {
			if !center && x == 0 && y == 0 {
				continue;
			}
			let sx = if x.rem_euclid(2) == 0 { 1.0 } else { -1.0 };
			let sy = if y.rem_euclid(2) == 0 { 1.0 } else { -1.0 };
			let tx = source.x + x as f32 * source.w + if sx < 0.0 { source.w } else { 0.0 };
			let ty = source.y + y as f32 * source.h + if sy < 0.0 { source.h } else { 0.0 };
			let mut tile =
				gfx::Layer::new(gfx::Rect::from_origin_size(gfx::Vec2::ZERO, source.size()));
			tile.transform =
				aiden_math::Mat4::from_translation(aiden_math::Vec3::new(tx, ty, 0.0))
					* aiden_math::Mat4::from_scale(aiden_math::Vec3::new(sx, sy, 1.0));
			scene.push_layer(tile);
			snapshot.draw(scene, gfx::Rect::from_origin_size(gfx::Vec2::ZERO, source.size()), opacity);
			scene.pop_layer();
		}
	}
	scene.pop_clip();
	true
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
	source:     NodeId,
	generation: u64,
	transform:  aiden_math::Mat4,
	scale:      f32,
}

#[derive(Default)]
struct Mirror {
	key:          Option<Key>,
	snapshot:     Option<Snapshot>,
	bounds:       gfx::Rect,
	dependencies: Vec<(gfx::ImageId, Option<u64>)>,
}

/// Only CSS-enabled hosts enter the map; ordinary nodes allocate nothing.
#[derive(Default)]
struct State {
	entries:  HashMap<NodeId, Mirror>,
	order:    Vec<NodeId>,
	captures: u64,
}

/// A document's mirrors. Interior mutability: [`prepare`] runs with the
/// instance in place, so hosts nested in a source paint their own mirrors
/// into its capture.
#[derive(Default)]
struct Mirrors {
	state: RefCell<State>,
}

impl State {
	/// Whether `node` is the captured source of some host.
	fn sources(&self, node: NodeId) -> bool {
		self
			.entries
			.values()
			.any(|mirror| mirror.key.is_some_and(|key| key.source == node))
	}
}

impl ElementExtension for Mirrors {
	/// Hosts join and leave with their style; sources stay tracked to hear
	/// of their removal.
	fn style_changed(
		&mut self,
		_doc: &mut Document,
		node: NodeId,
		style: &ComputedStyle,
	) -> Interest {
		let state = self.state.get_mut();
		if enabled(style) {
			state.entries.entry(node).or_default();
			return Interest::Track;
		}
		state.entries.remove(&node);
		if state.sources(node) {
			Interest::Track
		} else {
			Interest::Ignore
		}
	}

	fn removed(&mut self, _doc: &mut Document, node: NodeId) {
		let state = self.state.get_mut();
		state.entries.remove(&node);
		for mirror in state.entries.values_mut() {
			if mirror.key.is_some_and(|key| key.source == node) {
				// The host is still opted in. Its next source may appear without
				// changing its style, so release the image but keep registration.
				*mirror = Mirror::default();
			}
		}
	}

	/// Skips the center tile: the actual first child paints there once,
	/// avoiding doubled opacity for translucent sources.
	fn paint(&self, cx: &mut PaintCx<'_>) {
		let state = self.state.borrow();
		let Some(mirror) = state.entries.get(&cx.node) else {
			return;
		};
		let Some(snapshot) = &mirror.snapshot else {
			return;
		};
		let (area, radii) = cx.padding_box();
		let area = area.raw();
		cx.scene.push_clip(area, radii);
		draw_tiles(
			snapshot,
			cx.scene,
			mirror.bounds.translate(cx.origin[0], cx.origin[1]),
			area,
			1.0,
			false,
		);
		cx.scene.pop_clip();
	}
}

/// The document's mirror state; the instance stays in place through
/// [`prepare`].
fn state(doc: &Document, id: ExtensionId) -> &RefCell<State> {
	match doc.extension::<Mirrors>(id) {
		Some(mirrors) => &mirrors.state,
		None => unreachable!("the mirror extension is in place outside its hooks"),
	}
}

/// Refreshes stale source rasters before the scene paints.
fn prepare(id: ExtensionId, doc: &mut Document, gpu: &gfx::Gpu, renderer: &mut gfx::Renderer) {
	let mut order = {
		let mut state = state(doc, id).borrow_mut();
		if state.entries.is_empty() {
			return;
		}
		let mut order = std::mem::take(&mut state.order);
		order.clear();
		order.extend(state.entries.keys().copied());
		order
	};
	// Nested sources see their already-refreshed child extensions, never a
	// recursive capture request or stale parent extension.
	order.sort_unstable_by_key(|&node| std::cmp::Reverse(doc.inclusive_ancestors(node).count()));
	for &host in &order {
		let Some(mut mirror) = state(doc, id).borrow_mut().entries.remove(&host) else {
			continue;
		};
		if !doc.contains(host) {
			continue;
		}
		let source = doc.children(host).iter().copied().find(|&node| {
			let node = doc.node(node);
			node.tag().is_some() && node.pseudo.is_none()
		});
		let Some(source) = source else {
			mirror.key = None;
			mirror.snapshot = None;
			mirror.dependencies.clear();
			state(doc, id).borrow_mut().entries.insert(host, mirror);
			continue;
		};
		let host_to_viewport = paint::to_viewport(doc, host);
		let source_to_host = host_to_viewport.inverse() * paint::to_viewport(doc, source);
		let size = doc.node(host).layout();
		let scale = doc.scale
			* gfx::transform_scale(
				&host_to_viewport,
				&gfx::Rect::new(0.0, 0.0, size.width, size.height),
			);
		let key = Key {
			source,
			generation: doc.node(source).paint().generation,
			transform: source_to_host,
			scale,
		};
		let images_changed = mirror
			.dependencies
			.iter()
			.any(|&(image, version)| renderer.image_version(image) != version);
		if mirror.key != Some(key) || images_changed {
			mirror.snapshot = None;
			mirror.dependencies.clear();
			if let Ok(capture) = doc.capture_subtree_in(source, host, gpu, renderer) {
				mirror.snapshot = Some(capture.snapshot);
				mirror.bounds = capture.bounds;
				mirror.dependencies = capture.dependencies;
				state(doc, id).borrow_mut().captures += 1;
			}
			// Remember failures too: empty/invisible sources retry only when
			// content/geometry changes, not every unchanged frame.
			mirror.key = Some(key);
			// Its removal resets the host's mirror.
			doc.track_extension(id, source);
			// The host paints the new raster: recordings showing it are stale.
			doc.stale_recordings(host);
		}
		state(doc, id).borrow_mut().entries.insert(host, mirror);
	}
	state(doc, id).borrow_mut().order = order;
}

/// CSS background-extension queries on a [`Document`].
pub trait DocumentMirrors {
	/// Number of retained GPU source images for CSS
	/// `-aiden-background-extension:mirror`. The first element child is
	/// mirrored across its parent box; the child itself paints normally.
	fn background_extension_images(&self) -> usize;

	/// Completed mirror-source rasterizations, useful for inspecting whether
	/// unchanged CSS background extensions reuse their GPU image.
	fn background_extension_captures(&self) -> u64;
}

impl DocumentMirrors for Document {
	fn background_extension_images(&self) -> usize {
		EXTENSION
			.get()
			.and_then(|&id| self.extension::<Mirrors>(id))
			.map_or(0, |mirrors| {
				mirrors
					.state
					.borrow()
					.entries
					.values()
					.filter(|entry| entry.snapshot.is_some())
					.count()
			})
	}

	fn background_extension_captures(&self) -> u64 {
		EXTENSION
			.get()
			.and_then(|&id| self.extension::<Mirrors>(id))
			.map_or(0, |mirrors| mirrors.state.borrow().captures)
	}
}
