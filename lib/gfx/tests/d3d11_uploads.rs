//! Direct3D 11 uploads and replay checked through actual draw results.

#![cfg(windows)]

use aiden_color::PremulRgba;
use aiden_gfx::gpu::{
	Adapter, Bind, BufferDesc, BufferUses, Cull, Device, Entry, EntryKind, Format, InstanceDesc,
	LayoutDesc, Load, PassDesc, PipelineDesc, Stages, TextureCopy, TextureDesc, TextureWrite,
	Topology, UNIFORM_ALIGN, Uses, d3d11::Direct3D11,
};

fn device() -> Device<Direct3D11> {
	pollster::block_on(async {
		for adapter in Adapter::<Direct3D11>::list(InstanceDesc::default()).await {
			if let Ok(device) = adapter.open().await {
				return device;
			}
		}
		panic!("no Direct3D 11 device");
	})
}

#[test]
fn uploads_do_not_change_draws_already_submitted() {
	let device = device();
	let mark = device.faults().mark();
	let shader = device.shader(
		"upload colors",
		"
		@group(0) @binding(0) var<uniform> colors: array<vec4u, 2>;
		@group(0) @binding(1) var<storage, read> blue: array<u32>;
		@group(0) @binding(2) var<storage, read> alpha: array<u32>;

		@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
			let p = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
			return vec4f(p[i], 0.0, 1.0);
		}
		@fragment fn ps() -> @location(0) vec4f {
			let rgba = vec4u(colors[0].x + colors[1].x, colors[1].y, blue[0], alpha[0]);
			return vec4f(rgba) / 255.0;
		}
	",
	);
	let entry = |binding, kind| Entry { binding, stages: Stages::Fragment, kind };
	let layout = device.layout(&LayoutDesc {
		label:  "upload colors",
		groups: &[&[
			entry(0, EntryKind::Uniform { size: 32, dynamic: false }),
			entry(1, EntryKind::Storage),
			entry(2, EntryKind::Storage),
		]],
	});
	let pipe = device.pipeline(&PipelineDesc {
		label:             "upload colors",
		layout:            &layout,
		shader:            &shader,
		vertex:            "vs",
		fragment:          "ps",
		constants:         &[],
		buffers:           &[],
		topology:          Topology::Triangles,
		cull:              Cull::None,
		format:            Format::Rgba8,
		blend:             None,
		depth:             None,
		samples:           1,
		alpha_to_coverage: false,
	});
	let mut colors = [0_u8; 256];
	colors[0] = 10;
	colors[16] = 22;
	colors[20] = 64;
	let uniform = device.buffer(
		&BufferDesc {
			label: "color uniform",
			size:  colors.len() as u64,
			uses:  BufferUses::UNIFORM,
		},
		Some(&colors),
	);
	let alpha = device.buffer(
		&BufferDesc { label: "alpha", size: 4, uses: BufferUses::STORAGE },
		Some(&255_u32.to_le_bytes()),
	);
	let mut blue = device.stream("blue", 16, BufferUses::STORAGE);
	assert!(blue.write(4, |bytes| bytes.copy_from_slice(&96_u32.to_le_bytes())));
	let bindings = device.bindings(&layout, 0, &[
		Bind::buffer(&uniform, 0, 32),
		Bind::stream(&blue, 0, 4),
		Bind::buffer(&alpha, 0, 4),
	]);
	let size = [1, 1];
	let target =
		device.texture(&TextureDesc::new("draw", Format::Rgba8, size, Uses::TARGET | Uses::COPY_SRC));
	let snapshot = device.texture(&TextureDesc::new(
		"old pixel",
		Format::Rgba8,
		size,
		Uses::COPY_DST | Uses::COPY_SRC,
	));
	let draw = |copy_old| {
		let mut commands = device.commands();
		{
			let mut pass = commands.pass(&PassDesc::new(
				"upload colors",
				&target,
				Load::Clear(PremulRgba([0.0; 4])),
			));
			pass.pipeline(&pipe);
			pass.bind(0, &bindings, &[]);
			pass.draw(0..3, 0..1);
		}
		if copy_old {
			commands.copy(&TextureCopy {
				src: &target,
				src_at: [0; 2],
				dst: &snapshot,
				dst_at: [0; 2],
				size,
				layers: 1,
				dst_layer: 0,
			});
		}
		device.submit([commands], None);
	};

	draw(true);
	device.write_buffer(&uniform, 20, &128_u32.to_le_bytes());
	assert!(blue.write(4, |bytes| bytes.copy_from_slice(&160_u32.to_le_bytes())));
	draw(false);
	device.wait();
	assert_eq!(device.faults().take_since(mark), None);
	assert_eq!(device.read_texture(&snapshot, [0, 0, 1, 1]), [32, 64, 96, 255]);
	assert_eq!(device.read_texture(&target, [0, 0, 1, 1]), [32, 128, 160, 255]);
}

#[test]
fn submissions_past_the_backlog_wait_and_keep_what_each_one_read() {
	// Three times the submissions the backend lets the GPU fall behind,
	// none presenting: each rewrites the uniform stream it draws with (its
	// buffer renamed by the map its bind uploads with), so each pixel shows
	// the value of its own submission.
	const FRAMES: u32 = 48;
	let device = device();
	let mark = device.faults().mark();
	let shader = device.shader(
		"frame shade",
		"
		@group(0) @binding(0) var<uniform> shade: vec4u;

		@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
			let p = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
			return vec4f(p[i], 0.0, 1.0);
		}
		@fragment fn ps() -> @location(0) vec4f {
			return vec4f(shade) / 255.0;
		}
	",
	);
	let layout = device.layout(&LayoutDesc {
		label:  "frame shade",
		groups: &[&[Entry {
			binding: 0,
			stages:  Stages::Fragment,
			kind:    EntryKind::Uniform { size: 16, dynamic: false },
		}]],
	});
	let pipe = device.pipeline(&PipelineDesc {
		label:             "frame shade",
		layout:            &layout,
		shader:            &shader,
		vertex:            "vs",
		fragment:          "ps",
		constants:         &[],
		buffers:           &[],
		topology:          Topology::Triangles,
		cull:              Cull::None,
		format:            Format::Rgba8,
		blend:             None,
		depth:             None,
		samples:           1,
		alpha_to_coverage: false,
	});
	let mut shade = device.stream("frame shade", UNIFORM_ALIGN, BufferUses::UNIFORM);
	let bindings = device.bindings(&layout, 0, &[Bind::stream(&shade, 0, 16)]);
	let target = device.texture(&TextureDesc::new(
		"frame",
		Format::Rgba8,
		[1, 1],
		Uses::TARGET | Uses::COPY_SRC,
	));
	let frames = device.texture(&TextureDesc::new(
		"frames",
		Format::Rgba8,
		[FRAMES, 1],
		Uses::COPY_DST | Uses::COPY_SRC,
	));
	for frame in 0..FRAMES {
		let texel = [frame, 255 - frame, frame * 2, 255];
		assert!(shade.write(16, |bytes| {
			for (word, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(texel) {
				*word = value.to_le_bytes();
			}
		}));
		let mut commands = device.commands();
		{
			let mut pass =
				commands.pass(&PassDesc::new("frame", &target, Load::Clear(PremulRgba([0.0; 4]))));
			pass.pipeline(&pipe);
			pass.bind(0, &bindings, &[]);
			pass.draw(0..3, 0..1);
		}
		commands.copy(&TextureCopy {
			src:       &target,
			src_at:    [0; 2],
			dst:       &frames,
			dst_at:    [frame, 0],
			size:      [1, 1],
			layers:    1,
			dst_layer: 0,
		});
		device.submit([commands], None);
	}
	device.wait();
	assert_eq!(device.faults().take_since(mark), None);
	let expected: Vec<u8> = (0..FRAMES)
		.flat_map(|frame| [frame as u8, (255 - frame) as u8, (frame * 2) as u8, 255])
		.collect();
	assert_eq!(device.read_texture(&frames, [0, 0, FRAMES, 1]), expected);
}

#[test]
fn readback_preserves_pixels_when_the_extent_or_format_changes() {
	let device = device();
	let mark = device.faults().mark();
	let make = |format, pixels: &[u8]| {
		let size = [3, 2];
		let desc = TextureDesc::new("readback source", format, size, Uses::COPY_SRC | Uses::COPY_DST);
		let texture = device.texture(&desc);
		let stride = (pixels.len() / 2) as u32;
		let write = TextureWrite { at: [0, 0], size, layer: 0, mip: 0, stride };
		device.write_texture(&texture, &write, pixels);
		texture
	};
	let rgba = make(Format::Rgba8, &[
		1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
	]);
	let red = make(Format::R8, &[1, 2, 3, 4, 5, 6]);
	assert_eq!(device.read_texture(&rgba, [1, 0, 1, 2]), [5, 6, 7, 8, 17, 18, 19, 20]);
	assert_eq!(device.read_texture(&rgba, [1, 1, 2, 1]), [17, 18, 19, 20, 21, 22, 23, 24]);
	assert_eq!(device.read_texture(&red, [1, 1, 2, 1]), [5, 6]);
	assert_eq!(device.read_texture(&rgba, [1, 1, 2, 1]), [17, 18, 19, 20, 21, 22, 23, 24]);
	assert_eq!(device.faults().take_since(mark), None);
}

#[test]
fn superseded_patches_preserve_overlaps_and_distinct_mips() {
	let device = device();
	let mark = device.faults().mark();
	let mut desc = TextureDesc::new("patches", Format::R8, [4, 4], Uses::COPY_SRC | Uses::COPY_DST);
	desc.mips = 2;
	let texture = device.texture(&desc);
	let left = TextureWrite { at: [0, 0], size: [2, 2], layer: 0, mip: 0, stride: 3 };
	let right = TextureWrite { at: [1, 0], size: [3, 2], ..left };
	device.write_texture(&texture, &left, &[1, 2, 0, 3, 4]);
	device.write_texture(&texture, &right, &[21, 22, 23, 24, 25, 26]);
	// The new left patch must land after the right patch, not in the old
	// left patch's place. The same coordinates at mip 1 replace neither.
	device.write_texture(&texture, &left, &[30, 31, 0, 32, 33]);
	device.write_texture(&texture, &TextureWrite { mip: 1, ..left }, &[40, 41, 0, 42, 43]);
	assert_eq!(device.read_texture(&texture, [0, 0, 4, 2]), [30, 31, 22, 23, 32, 33, 25, 26]);
	assert_eq!(device.faults().take_since(mark), None);
}

#[test]
fn concurrent_readbacks_and_stream_writes_stay_consistent() {
	let device = device();
	let mark = device.faults().mark();
	let size = [4, 2];
	let pixels: Vec<u8> = (0..(4 * 2 * 4) as u8).collect();
	let texture = device.texture(&TextureDesc::new(
		"concurrent readback",
		Format::Rgba8,
		size,
		Uses::COPY_SRC | Uses::COPY_DST,
	));
	device.write_texture(
		&texture,
		&TextureWrite { at: [0, 0], size, layer: 0, mip: 0, stride: 16 },
		&pixels,
	);
	let mut uniform = device.stream("concurrent uniform", UNIFORM_ALIGN, BufferUses::UNIFORM);
	let mut storage = device.stream("concurrent storage", 64, BufferUses::STORAGE);
	std::thread::scope(|scope| {
		let dev = device.clone();
		let tex = texture.clone();
		let expected = pixels.clone();
		let reader = aiden_thread::Builder::new("readback-test", aiden_thread::Qos::User)
			.spawn_scoped(scope, move || {
				for _ in 0..8 {
					assert_eq!(dev.read_texture(&tex, [0, 0, 4, 2]), expected);
				}
			})
			.unwrap();
		for iter in 0..32u32 {
			assert!(uniform.write(16, |bytes| bytes[..4].copy_from_slice(&iter.to_le_bytes())));
			assert!(storage.write(16, |bytes| bytes[..4].copy_from_slice(&iter.to_le_bytes())));
		}
		reader.join().unwrap();
	});
	assert_eq!(device.faults().take_since(mark), None);
}
