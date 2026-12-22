//! What a pass does with its attachments on a tile-based GPU: load and
//! store operations, the layouts around it, its render area
//! ([`plan`]), and the render passes that carry them where the device has
//! no dynamic rendering ([`create`]).

use ash::vk;
use aiden_color::PremulRgba;

use crate::gpu::{Load, Store};

/// What a pass does with one attachment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ops {
	/// What it holds as the pass begins.
	pub load:   vk::AttachmentLoadOp,
	/// Whether its texels are kept as the pass ends.
	pub store:  vk::AttachmentStoreOp,
	/// Its layout before the pass (`UNDEFINED`: its texels do not matter).
	pub before: vk::ImageLayout,
	/// Its layout in the pass.
	pub during: vk::ImageLayout,
	/// Its layout after the pass: the one it rests in.
	pub after:  vk::ImageLayout,
}

/// One attachment of a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Attachment {
	/// Its format.
	pub format:  vk::Format,
	/// Its samples.
	pub samples: u32,
	/// What the pass does with it.
	pub ops:     Ops,
}

/// Everything about a pass a render pass object is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PassKey {
	/// The color attachment.
	pub color:   Attachment,
	/// The single-sample attachment the color resolves into.
	pub resolve: Option<Attachment>,
	/// The depth attachment.
	pub depth:   Option<Attachment>,
}

/// A texture as a pass attaches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
	/// Its format.
	pub format:  vk::Format,
	/// Its samples.
	pub samples: u32,
	/// The layout it rests in between uses.
	pub rest:    vk::ImageLayout,
	/// Width and height.
	pub size:    [u32; 2],
}

/// A pass as the API runs it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
	/// Its attachments.
	pub key:   PassKey,
	/// The only texels (`[x, y, width, height]`) it loads, changes and
	/// stores: the render area.
	pub area:  [u32; 4],
	/// The color it clears to.
	pub clear: PremulRgba,
}

/// The pass of `color` (resolving into `resolve`, with `depth`) that
/// begins with `load`, ends with `store` and changes only `area` (the
/// whole attachment when `None`).
///
/// A cleared attachment's old texels do not matter (`UNDEFINED`) and are
/// never loaded; a discarded one is not stored; depth is cleared and never
/// stored; a resolve target keeps what lies outside the area. Each
/// attachment ends in the layout it rests in.
pub fn plan(
	color: Target,
	resolve: Option<Target>,
	depth: Option<Target>,
	load: Load,
	store: Store,
	area: Option<[u32; 4]>,
) -> Plan {
	let whole = [0, 0, color.size[0], color.size[1]];
	let area = area.unwrap_or(whole);
	let (load_op, before, clear) = match load {
		Load::Clear(clear) => (vk::AttachmentLoadOp::CLEAR, vk::ImageLayout::UNDEFINED, clear),
		Load::Load => (vk::AttachmentLoadOp::LOAD, color.rest, PremulRgba([0.0; 4])),
	};
	let store_op = match store {
		Store::Store => vk::AttachmentStoreOp::STORE,
		Store::Discard => vk::AttachmentStoreOp::DONT_CARE,
	};
	let color = Attachment {
		format:  color.format,
		samples: color.samples,
		ops:     Ops {
			load: load_op,
			store: store_op,
			before,
			during: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
			after: color.rest,
		},
	};
	let resolve = resolve.map(|target| Attachment {
		format:  target.format,
		samples: 1,
		ops:     Ops {
			load:   vk::AttachmentLoadOp::DONT_CARE,
			store:  vk::AttachmentStoreOp::STORE,
			// A resolve writes only the render area: what lies outside stays.
			before: if area == whole {
				vk::ImageLayout::UNDEFINED
			} else {
				target.rest
			},
			during: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
			after:  target.rest,
		},
	});
	let depth = depth.map(|target| Attachment {
		format:  target.format,
		samples: target.samples,
		ops:     Ops {
			load:   vk::AttachmentLoadOp::CLEAR,
			store:  vk::AttachmentStoreOp::DONT_CARE,
			before: vk::ImageLayout::UNDEFINED,
			during: vk::ImageLayout::DEPTH_AIDEN_ATTACHMENT_OPTIMAL,
			after:  target.rest,
		},
	});
	Plan { key: PassKey { color, resolve, depth }, area, clear }
}

/// The key of the render pass a pipeline drawing into `format` with
/// `samples` (and a depth attachment of `depth`) is made for: any pass of
/// the same formats and samples is compatible with it.
pub fn pipeline_key(format: vk::Format, samples: u32, depth: Option<vk::Format>) -> PassKey {
	let target = |format| Target {
		format,
		samples,
		rest: vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL,
		size: [1, 1],
	};
	let depth = depth.map(|format| Target {
		rest: vk::ImageLayout::DEPTH_AIDEN_ATTACHMENT_OPTIMAL,
		..target(format)
	});
	plan(target(format), None, depth, Load::Clear(PremulRgba([0.0; 4])), Store::Store, None).key
}

/// `area` grown to whole multiples of `granularity` (the device's render
/// area granularity, where an area costs least), inside `size`.
pub fn align_area(area: [u32; 4], granularity: vk::Extent2D, size: [u32; 2]) -> [u32; 4] {
	let (gw, gh) = (granularity.width.max(1), granularity.height.max(1));
	let x0 = area[0] / gw * gw;
	let y0 = area[1] / gh * gh;
	let x1 = (area[0] + area[2]).next_multiple_of(gw).min(size[0]);
	let y1 = (area[1] + area[3]).next_multiple_of(gh).min(size[1]);
	[x0, y0, x1 - x0, y1 - y0]
}

/// The Vulkan rectangle of `area`.
pub const fn rect(area: [u32; 4]) -> vk::Rect2D {
	vk::Rect2D {
		offset: vk::Offset2D { x: area[0] as i32, y: area[1] as i32 },
		extent: vk::Extent2D { width: area[2], height: area[3] },
	}
}

/// A render pass with the granularity its render areas cost least at.
#[derive(Clone, Copy, Debug)]
pub struct RenderPass {
	/// The render pass.
	pub raw:         vk::RenderPass,
	/// Its render area granularity.
	pub granularity: vk::Extent2D,
}

/// The description of `attachment`.
fn description(attachment: &Attachment) -> vk::AttachmentDescription {
	vk::AttachmentDescription::default()
		.format(attachment.format)
		.samples(super::conv::samples(attachment.samples))
		.load_op(attachment.ops.load)
		.store_op(attachment.ops.store)
		.stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
		.stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
		.initial_layout(attachment.ops.before)
		.final_layout(attachment.ops.after)
}

/// The render pass of `key`: one subpass, its attachments in the order
/// color, resolve, depth. Its dependencies are the same for every key, so
/// any two of the same formats and samples are compatible: what a pass
/// waits for beyond them comes from the barrier before it.
pub fn create(device: &ash::Device, key: &PassKey) -> Result<RenderPass, vk::Result> {
	let mut attachments = vec![description(&key.color)];
	let color = [vk::AttachmentReference { attachment: 0, layout: key.color.ops.during }];
	let resolve = key.resolve.map(|resolve| {
		attachments.push(description(&resolve));
		[vk::AttachmentReference {
			attachment: attachments.len() as u32 - 1,
			layout:     resolve.ops.during,
		}]
	});
	let depth = key.depth.map(|depth| {
		attachments.push(description(&depth));
		vk::AttachmentReference {
			attachment: attachments.len() as u32 - 1,
			layout:     depth.ops.during,
		}
	});
	let mut subpass = vk::SubpassDescription::default()
		.pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
		.color_attachments(&color);
	// Without a resolve the list stays null (Adreno runs out of memory on an
	// empty one).
	if let Some(resolve) = &resolve {
		subpass = subpass.resolve_attachments(resolve);
	}
	if let Some(depth) = &depth {
		subpass = subpass.depth_stencil_attachment(depth);
	}
	let dependencies = [
		vk::SubpassDependency {
			src_subpass:      vk::SUBPASS_EXTERNAL,
			dst_subpass:      0,
			src_stage_mask:   super::device::sync::PASS,
			dst_stage_mask:   super::device::sync::PASS,
			src_access_mask:  super::device::sync::PASS_WRITE_ACCESS,
			dst_access_mask:  super::device::sync::PASS_ACCESS,
			dependency_flags: vk::DependencyFlags::empty(),
		},
		vk::SubpassDependency {
			src_subpass:      0,
			dst_subpass:      vk::SUBPASS_EXTERNAL,
			src_stage_mask:   super::device::sync::PASS_WRITES,
			dst_stage_mask:   super::device::sync::AFTER_PASS,
			src_access_mask:  super::device::sync::PASS_WRITE_ACCESS,
			dst_access_mask:  super::device::sync::LATER_ACCESS,
			dependency_flags: vk::DependencyFlags::empty(),
		},
	];
	let subpasses = [subpass];
	let info = vk::RenderPassCreateInfo::default()
		.attachments(&attachments)
		.subpasses(&subpasses)
		.dependencies(&dependencies);
	// SAFETY: `info` and everything it points to is complete and alive.
	let raw = unsafe { device.create_render_pass(&info, None) }?;
	// SAFETY: the render pass was just made on `device`.
	let granularity = unsafe { device.get_render_area_granularity(raw) };
	Ok(RenderPass { raw, granularity })
}

#[cfg(test)]
mod tests {
	use ash::vk::{
		AttachmentLoadOp as L, AttachmentStoreOp as S, Extent2D, Format, ImageLayout as I,
	};
	use aiden_color::PremulRgba;

	use super::{Target, align_area, pipeline_key, plan};
	use crate::gpu::{Load, Store};

	const fn target(rest: I, samples: u32) -> Target {
		Target { format: Format::R8G8B8A8_UNORM, samples, rest, size: [100, 80] }
	}

	#[test]
	fn a_partial_redraw_loads_and_stores_only_its_area() {
		let canvas = target(I::SHADER_READ_ONLY_OPTIMAL, 1);
		let plan = plan(canvas, None, None, Load::Load, Store::Store, Some([10, 20, 30, 5]));
		assert_eq!(plan.area, [10, 20, 30, 5]);
		let ops = plan.key.color.ops;
		assert_eq!((ops.load, ops.store), (L::LOAD, S::STORE));
		// It keeps what it loads: the layout it rests in, before and after.
		assert_eq!(
			(ops.before, ops.during, ops.after),
			(I::SHADER_READ_ONLY_OPTIMAL, I::COLOR_ATTACHMENT_OPTIMAL, I::SHADER_READ_ONLY_OPTIMAL)
		);
	}

	#[test]
	fn a_clear_never_loads_and_covers_the_whole_attachment() {
		let canvas = target(I::SHADER_READ_ONLY_OPTIMAL, 1);
		let plan = plan(
			canvas,
			None,
			None,
			Load::Clear(PremulRgba([0.0, 0.0, 0.0, 1.0])),
			Store::Store,
			None,
		);
		assert_eq!(plan.area, [0, 0, 100, 80]);
		assert_eq!(plan.clear, PremulRgba([0.0, 0.0, 0.0, 1.0]));
		let ops = plan.key.color.ops;
		assert_eq!((ops.load, ops.before), (L::CLEAR, I::UNDEFINED));
	}

	#[test]
	fn msaa_resolves_from_tile_memory_and_never_stores_its_samples_or_depth() {
		let samples = target(I::COLOR_ATTACHMENT_OPTIMAL, 4);
		let resolved = target(I::SHADER_READ_ONLY_OPTIMAL, 1);
		let depth = Target {
			format: Format::D32_SFLOAT,
			rest: I::DEPTH_AIDEN_ATTACHMENT_OPTIMAL,
			..samples
		};
		let plan = plan(
			samples,
			Some(resolved),
			Some(depth),
			Load::Clear(PremulRgba([0.0; 4])),
			Store::Discard,
			None,
		);
		let color = plan.key.color.ops;
		assert_eq!((color.load, color.store), (L::CLEAR, S::DONT_CARE));
		let resolve = plan.key.resolve.unwrap();
		assert_eq!(resolve.samples, 1);
		assert_eq!((resolve.ops.load, resolve.ops.store), (L::DONT_CARE, S::STORE));
		// A whole-area resolve overwrites every texel: nothing is kept.
		assert_eq!(
			(resolve.ops.before, resolve.ops.after),
			(I::UNDEFINED, I::SHADER_READ_ONLY_OPTIMAL)
		);
		let depth = plan.key.depth.unwrap().ops;
		assert_eq!((depth.load, depth.store, depth.before), (L::CLEAR, S::DONT_CARE, I::UNDEFINED));
		assert_eq!(depth.during, I::DEPTH_AIDEN_ATTACHMENT_OPTIMAL);
	}

	#[test]
	fn a_partial_resolve_keeps_what_lies_outside_its_area() {
		let samples = target(I::COLOR_ATTACHMENT_OPTIMAL, 4);
		let resolved = target(I::SHADER_READ_ONLY_OPTIMAL, 1);
		let plan =
			plan(samples, Some(resolved), None, Load::Load, Store::Store, Some([0, 0, 10, 10]));
		assert_eq!(plan.key.resolve.unwrap().ops.before, I::SHADER_READ_ONLY_OPTIMAL);
	}

	#[test]
	fn pipelines_of_one_format_share_a_render_pass_whatever_their_passes_do() {
		let key = pipeline_key(Format::R8G8B8A8_UNORM, 4, Some(Format::D32_SFLOAT));
		assert_eq!(key, pipeline_key(Format::R8G8B8A8_UNORM, 4, Some(Format::D32_SFLOAT)));
		assert_eq!(key.color.samples, 4);
		assert_eq!(key.depth.unwrap().samples, 4);
		assert_ne!(key, pipeline_key(Format::R8G8B8A8_UNORM, 1, None));
	}

	#[test]
	fn render_areas_grow_to_the_granularity_inside_the_attachment() {
		let tile = Extent2D { width: 16, height: 16 };
		assert_eq!(align_area([10, 20, 30, 5], tile, [100, 80]), [0, 16, 48, 16]);
		assert_eq!(align_area([90, 70, 10, 10], tile, [100, 80]), [80, 64, 20, 16]);
		// A granularity of 0 or 1 leaves the area as it is.
		let none = Extent2D { width: 0, height: 1 };
		assert_eq!(align_area([3, 4, 5, 6], none, [100, 80]), [3, 4, 5, 6]);
	}
}
