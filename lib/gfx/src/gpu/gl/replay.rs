//! Replaying a recorder on the device's thread: passes onto cached
//! framebuffers, groups onto GL's binding points, draws with the first
//! instance and base vertex GL takes or the shader's uniform and buffer
//! offsets where it takes none.

use std::{ffi::c_void, num::NonZeroU32, ptr, sync::Arc};

use glow::HasContext;
use smallvec::SmallVec;

use super::{
	commands::{Begin, Op, Texels},
	conv::{self, Kind},
	platform::Display,
	resources::{Bound, BufferInner, GlBindings, PipelineInner, TextureInner},
	worker::{Gone, Worker},
};
use crate::gpu::types::{Blend, DepthState, Load, MAX_DYNAMIC, MAX_VERTEX_BUFFERS, Step, Store};

/// Sampler binding points a program can pair with texture units.
const SAMPLERS: usize = 16;

type ArraysBaseInstance = unsafe extern "system" fn(u32, i32, i32, i32, u32);
type ElementsBaseInstance = unsafe extern "system" fn(u32, i32, u32, *const c_void, i32, i32, u32);
type MultiArrays = unsafe extern "system" fn(u32, *const c_void, i32, i32);
type MultiElements = unsafe extern "system" fn(u32, u32, *const c_void, i32, i32);

/// GLES extension entry points for native instance-buffer offsets.
pub(super) struct BaseInstance {
	arrays:   ArraysBaseInstance,
	elements: ElementsBaseInstance,
}

impl BaseInstance {
	/// Loads the extension only when both draw forms work.
	pub(super) fn load(gl: &glow::Context, display: &Display) -> Option<Self> {
		if !gl.supported_extensions().contains("GL_EXT_base_instance") {
			return None;
		}
		let arrays = display.proc_address(c"glDrawArraysInstancedBaseInstanceEXT");
		let elements = display.proc_address(c"glDrawElementsInstancedBaseVertexBaseInstanceEXT");
		// SAFETY: both non-null addresses name entry points of the advertised
		// extension.
		(!arrays.is_null() && !elements.is_null()).then(|| unsafe {
			Self {
				arrays:   std::mem::transmute::<*const c_void, ArraysBaseInstance>(arrays),
				elements: std::mem::transmute::<*const c_void, ElementsBaseInstance>(elements),
			}
		})
	}
}

/// Desktop multi-draw and the buffer that holds one batch's arguments.
pub(super) struct MultiDraw {
	arrays:   MultiArrays,
	elements: MultiElements,
	buffer:   Option<glow::NativeBuffer>,
}

impl MultiDraw {
	/// Desktop GL 4.3 has multi-draw indirect; GLES still uses scalar draws.
	pub(super) fn load(display: &Display) -> Option<Self> {
		let arrays = display.proc_address(c"glMultiDrawArraysIndirect");
		let elements = display.proc_address(c"glMultiDrawElementsIndirect");
		// SAFETY: both non-null addresses name entry points of the desktop 4.3
		// context.
		(!arrays.is_null() && !elements.is_null()).then(|| unsafe {
			Self {
				arrays:   std::mem::transmute::<*const c_void, MultiArrays>(arrays),
				elements: std::mem::transmute::<*const c_void, MultiElements>(elements),
				buffer:   None,
			}
		})
	}
}

/// The common multi-draw fields are count, instance count and first vertex or
/// index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DrawKind {
	Arrays,
	Elements,
}

/// Multi-draw amortizes the temporary command-buffer upload over a run of
/// draws.
const MIN_MULTI_DRAWS: usize = 4;
const MAX_MULTI_DRAWS: usize = 32;

impl DrawKind {
	fn arguments(self, op: &Op, index_offset: u64) -> Option<([u32; 5], u32)> {
		let (draw, instances) = match (self, op) {
			(Self::Arrays, Op::Draw { vertices, instances }) => {
				([vertices.end - vertices.start, 0, vertices.start, instances.start, 0], instances)
			},
			(Self::Elements, Op::DrawIndexed { indices, base_vertex, instances }) => {
				let offset = index_offset.checked_add(u64::from(indices.start) * 4)?;
				let offset = i32::try_from(offset).ok()?.cast_unsigned();
				(
					[
						indices.end - indices.start,
						0,
						offset / 4,
						base_vertex.cast_unsigned(),
						instances.start,
					],
					instances,
				)
			},
			_ => return None,
		};
		let mut draw = draw;
		draw[1] = instances.end - instances.start;
		Some((draw, instances.start))
	}
}

/// One attachment of a framebuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Attachment {
	/// A 2D texture's mip 0.
	Plain(NonZeroU32),
	/// An array texture's mip 0, layer 0.
	Array(NonZeroU32),
	/// A renderbuffer.
	Renderbuffer(NonZeroU32),
}

impl Attachment {
	/// `texture`'s; `None` when it has no storage.
	pub fn of(texture: &TextureInner) -> Option<Self> {
		let name = texture.name.get()?;
		Some(match texture.kind {
			Kind::Plain => Self::Plain(name),
			Kind::Array => Self::Array(name),
			Kind::Renderbuffer => Self::Renderbuffer(name),
		})
	}

	/// Attaches it (layer `layer` of an array) at `attachment` of the
	/// framebuffer bound to `target`.
	///
	/// # Safety
	/// The context is current on this thread.
	pub unsafe fn attach(self, gl: &glow::Context, target: u32, attachment: u32, layer: u32) {
		// SAFETY: the caller's contract.
		unsafe {
			match self {
				Self::Plain(name) => gl.framebuffer_texture_2d(
					target,
					attachment,
					glow::TEXTURE_2D,
					Some(glow::NativeTexture(name)),
					0,
				),
				Self::Array(name) => gl.framebuffer_texture_layer(
					target,
					attachment,
					Some(glow::NativeTexture(name)),
					0,
					layer as i32,
				),
				Self::Renderbuffer(name) => gl.framebuffer_renderbuffer(
					target,
					attachment,
					glow::RENDERBUFFER,
					Some(glow::NativeRenderbuffer(name)),
				),
			}
		}
	}

	/// Whether it is object `name` (a renderbuffer's or a texture's).
	fn is(self, name: NonZeroU32, renderbuffer: bool) -> bool {
		match self {
			Self::Plain(own) | Self::Array(own) => !renderbuffer && own == name,
			Self::Renderbuffer(own) => renderbuffer && own == name,
		}
	}
}

/// What a cached framebuffer has attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Attachments {
	/// The color.
	pub color: Attachment,
	/// The depth.
	pub depth: Option<Attachment>,
}

impl Attachments {
	/// Whether object `name` is attached.
	pub fn names(&self, name: NonZeroU32, renderbuffer: bool) -> bool {
		self.color.is(name, renderbuffer) || self.depth.is_some_and(|d| d.is(name, renderbuffer))
	}
}

/// The fixed-function state of a pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fixed {
	blend:    Option<Blend>,
	depth:    Option<DepthState>,
	cull:     Option<u32>,
	coverage: bool,
}

impl Fixed {
	/// `pipeline`'s.
	const fn of(pipeline: &PipelineInner) -> Self {
		Self {
			blend:    pipeline.blend,
			depth:    pipeline.depth,
			cull:     pipeline.cull,
			coverage: pipeline.coverage,
		}
	}
}

type BufferRange = (glow::NativeBuffer, i32, i32);

/// Binds a slot only when its actual context state needs changing.
fn changed<T: Copy + PartialEq>(slots: &mut Vec<Option<T>>, slot: u8, value: T) -> bool {
	let index = usize::from(slot);
	if slots.len() <= index {
		slots.resize(index + 1, None);
	}
	let at = &mut slots[index];
	if *at == Some(value) {
		return false;
	}
	*at = Some(value);
	true
}

/// Context state that survives passes, submissions and window switches.
#[derive(Debug, Default)]
pub struct Shadow {
	program:        Option<glow::NativeProgram>,
	/// The vertex array bound.
	pub vao:        Option<glow::NativeVertexArray>,
	/// The fixed-function state set (`None`: unknown).
	fixed:          Option<Fixed>,
	/// The depth state was changed since (a pass's depth clear).
	depth_dirty:    bool,
	buffers:        [Vec<Option<BufferRange>>; 2],
	textures:       [Vec<Option<NonZeroU32>>; 2],
	#[expect(
		clippy::option_option,
		reason = "outer `None` is unknown state, inner `None` a known unbound unit"
	)]
	samplers:       Vec<Option<Option<glow::NativeSampler>>>,
	active_texture: u8,
}

impl Shadow {
	/// Texture allocation changes the binding on the current unit.
	pub(super) fn texture_created(&mut self, kind: Kind) {
		let target = match kind {
			Kind::Plain => 0,
			Kind::Array => 1,
			Kind::Renderbuffer => return,
		};
		if let Some(at) = self.textures[target].get_mut(usize::from(self.active_texture)) {
			*at = None;
		}
	}

	/// Uploads switch to unit 0 and change its texture binding.
	pub(super) fn texture_uploaded(&mut self, kind: Kind) {
		self.active_texture = 0;
		self.texture_created(kind);
	}

	/// Deletes can unbind objects and make their names available for reuse.
	pub(super) fn forget_resource(&mut self, gone: Gone) {
		match gone {
			Gone::Texture(name) => {
				for at in self.textures.iter_mut().flatten() {
					if *at == Some(name) {
						*at = None;
					}
				}
			},
			Gone::Buffer(name) => {
				for at in self.buffers.iter_mut().flatten() {
					if at.is_some_and(|(buffer, ..)| buffer.0 == name) {
						*at = None;
					}
				}
			},
			Gone::Sampler(name) => {
				for at in &mut self.samplers {
					if *at == Some(Some(glow::NativeSampler(name))) {
						*at = None;
					}
				}
			},
			_ => {},
		}
	}

	/// Forgets the program and vertex array: their names may be reused.
	pub const fn forget_program(&mut self) {
		self.program = None;
		self.vao = None;
	}
}

/// The pass being replayed.
#[derive(Debug)]
struct Pass {
	/// Nothing of it runs: its framebuffer could not be made.
	skip:  bool,
	fbo:   Option<glow::NativeFramebuffer>,
	begin: Box<Begin>,
	/// The texels it touches.
	area:  [u32; 4],
}

/// Draw state of the recorder being replayed.
#[derive(Debug)]
pub struct Replay {
	pass:           Option<Pass>,
	scissoring:     bool,
	pipeline:       Option<Arc<PipelineInner>>,
	/// The first-instance uniform of the pipeline currently bound.
	first_instance: Option<glow::NativeUniformLocation>,
	/// The samplers bound at each sampler point.
	samplers:       [Option<glow::NativeSampler>; SAMPLERS],
	samplers_dirty: bool,
	vertices:       [Option<(Arc<BufferInner>, u64)>; MAX_VERTEX_BUFFERS],
	vertices_dirty: u8,
	index:          Option<(Arc<BufferInner>, u64)>,
	index_dirty:    bool,
	/// The first instance and base vertex the vertex buffers were bound
	/// for, where GL does not take them.
	shift:          (u32, i32),
}

impl Default for Replay {
	fn default() -> Self {
		Self {
			pass:           None,
			scissoring:     false,
			pipeline:       None,
			first_instance: None,
			samplers:       [None; SAMPLERS],
			samplers_dirty: false,
			vertices:       [const { None }; MAX_VERTEX_BUFFERS],
			vertices_dirty: 0,
			index:          None,
			index_dirty:    false,
			shift:          (0, 0),
		}
	}
}

impl Replay {
	/// Whether a pass was begun and not ended.
	pub const fn in_pass(&self) -> bool {
		self.pass.is_some()
	}

	/// Whether the ops of the current pass are skipped.
	fn skipping(&self) -> bool {
		self.pass.as_ref().is_some_and(|pass| pass.skip)
	}
}

/// The GL name of `buffer`.
fn buffer_name(buffer: &BufferInner) -> Option<glow::NativeBuffer> {
	buffer.name.get().map(glow::NativeBuffer)
}

/// GL takes nonnegative 32-bit offsets; reject a shift that cannot be
/// represented.
fn shifted_offset(offset: u64, step: Step, stride: u32, shift: (u32, i32)) -> Option<i32> {
	let offset = match step {
		Step::Instance => offset.checked_add(u64::from(shift.0) * u64::from(stride)),
		Step::Vertex => offset.checked_add_signed(i64::from(shift.1) * i64::from(stride)),
	}?;
	i32::try_from(offset).ok()
}

impl Worker {
	/// Replays one command list, without batching across state changes or
	/// passes.
	pub(super) fn replay(&mut self, ops: Vec<Op>) {
		let mut replay = Replay::default();
		let mut ops = ops.into_iter();
		while let Some(op) = ops.next() {
			let batched = if self.multi_draw.is_some()
				&& matches!(
					(&op, ops.as_slice()),
					(Op::Draw { .. }, [Op::Draw { .. }, Op::Draw { .. }, Op::Draw { .. }, ..])
						| (Op::DrawIndexed { .. }, [
							Op::DrawIndexed { .. },
							Op::DrawIndexed { .. },
							Op::DrawIndexed { .. },
							..
						])
				)
				&& !replay.skipping()
			{
				self.try_multi_draw(&mut replay, &op, ops.as_slice())
			} else {
				0
			};
			if batched == 0 {
				self.op(&mut replay, op);
			} else {
				// The first draw was already consumed by `next`.
				drop(ops.nth(batched - 2));
			}
		}
		if replay.in_pass() {
			self.end_pass(&mut replay);
		}
	}

	/// Issues compatible consecutive draws together; returns 0 for scalar
	/// replay.
	fn try_multi_draw(&mut self, replay: &mut Replay, op: &Op, rest: &[Op]) -> usize {
		let Some(pipeline) = &replay.pipeline else {
			return 0;
		};
		let (kind, offset) = match op {
			Op::Draw { .. } => (DrawKind::Arrays, 0),
			Op::DrawIndexed { .. } => {
				let Some((buffer, offset)) = &replay.index else {
					return 0;
				};
				if buffer_name(buffer).is_none() || !offset.is_multiple_of(4) {
					return 0;
				}
				(DrawKind::Elements, *offset)
			},
			_ => return 0,
		};
		let (mode, needs_uniform) = (pipeline.topology, replay.first_instance.is_some());
		let Some((first, first_instance)) = kind.arguments(op, offset) else {
			return 0;
		};
		let mut arguments = SmallVec::<[[u32; 5]; MAX_MULTI_DRAWS]>::new();
		arguments.push(first);
		for op in rest.iter().take(MAX_MULTI_DRAWS - 1) {
			let Some((next, instance)) = kind.arguments(op, offset) else {
				break;
			};
			if needs_uniform && instance != first_instance {
				break;
			}
			arguments.push(next);
		}
		let count = arguments.len();
		if count < MIN_MULTI_DRAWS {
			return 0;
		}
		// SAFETY: the desktop context is current on this thread. All draws share
		// the first-instance uniform if they read it, and desktop GL applies both
		// offsets.
		unsafe {
			if !self.prepare(replay, first_instance, 0) {
				return 0;
			}
			let Some(multi) = &mut self.multi_draw else {
				return 0;
			};
			if multi.buffer.is_none() {
				let Ok(buffer) = self.gl.create_buffer() else {
					return 0;
				};
				self
					.gl
					.bind_buffer(glow::DRAW_INDIRECT_BUFFER, Some(buffer));
				multi.buffer = Some(buffer);
			}
			self.gl.buffer_data_u8_slice(
				glow::DRAW_INDIRECT_BUFFER,
				bytemuck::cast_slice(arguments.as_slice()),
				glow::STREAM_DRAW,
			);
			tracing::trace!(draws = count, "gl_multi_draw");
			let stride = size_of::<[u32; 5]>() as i32;
			match kind {
				DrawKind::Arrays => (multi.arrays)(mode, ptr::null(), count as i32, stride),
				DrawKind::Elements => {
					(multi.elements)(mode, glow::UNSIGNED_INT, ptr::null(), count as i32, stride);
				},
			}
		}
		count
	}

	/// Runs one recorded op.
	pub(super) fn op(&mut self, replay: &mut Replay, op: Op) {
		if replay.skipping() && !matches!(op, Op::End) {
			return;
		}
		// SAFETY: the context is current on this thread (every GL call of
		// the replay), and the front hands only live resources, complete
		// draw state and rectangles inside their targets.
		unsafe {
			match op {
				Op::Begin(begin) => self.begin_pass(replay, begin),
				Op::End => self.end_pass(replay),
				Op::Viewport(rect) => self.gl.viewport(
					rect.x.round() as i32,
					rect.y.round() as i32,
					rect.w.round() as i32,
					rect.h.round() as i32,
				),
				Op::Scissor([x, y, width, height]) => {
					if !replay.scissoring {
						self.gl.enable(glow::SCISSOR_TEST);
						replay.scissoring = true;
					}
					self
						.gl
						.scissor(x as i32, y as i32, width as i32, height as i32);
				},
				Op::Pipeline(pipeline) => self.set_pipeline(replay, &pipeline.0),
				Op::Bind { group, bindings, offsets } => self.bind(replay, group, &bindings, offsets),
				Op::Vertices { slot, buffer, offset } => {
					if let Some(at) = replay.vertices.get_mut(slot as usize)
						&& !at
							.as_ref()
							.is_some_and(|(old, from)| Arc::ptr_eq(old, &buffer) && *from == offset)
					{
						*at = Some((buffer, offset));
						replay.vertices_dirty |= 1 << slot;
					}
				},
				Op::Indices { buffer, offset } => {
					replay.index_dirty |= !replay
						.index
						.as_ref()
						.is_some_and(|(old, _)| Arc::ptr_eq(old, &buffer));
					replay.index = Some((buffer, offset));
				},
				Op::Draw { vertices, instances } => {
					if !self.prepare(replay, instances.start, 0) {
						return;
					}
					let Some(pipeline) = &replay.pipeline else {
						return;
					};
					let count = vertices.len() as i32;
					let instance_count = instances.len() as i32;
					if instances.start == 0 {
						self.gl.draw_arrays_instanced(
							pipeline.topology,
							vertices.start as i32,
							count,
							instance_count,
						);
					} else if !self.features.dialect.es {
						self.gl.draw_arrays_instanced_base_instance(
							pipeline.topology,
							vertices.start as i32,
							count,
							instance_count,
							instances.start,
						);
					} else if let Some(base) = &self.base_instance {
						(base.arrays)(
							pipeline.topology,
							vertices.start as i32,
							count,
							instance_count,
							instances.start,
						);
					} else {
						self.gl.draw_arrays_instanced(
							pipeline.topology,
							vertices.start as i32,
							count,
							instance_count,
						);
					}
				},
				Op::DrawIndexed { indices, base_vertex, instances } => {
					self.draw_indexed(replay, indices, base_vertex, instances);
				},
				Op::Copy(copy) => self.copy(&copy),
			}
		}
	}

	/// Begins a pass: binds its framebuffer, sets the viewport and scissor
	/// over it and clears what it clears.
	///
	/// # Safety
	/// The context is current on this thread.
	unsafe fn begin_pass(&mut self, replay: &mut Replay, begin: Box<Begin>) {
		if replay.pass.is_some() {
			self.end_pass(replay);
		}
		let whole = [0, 0, begin.color.size[0], begin.color.size[1]];
		let area = begin.area.unwrap_or(whole);
		*replay = Replay::default();
		let fbo = self.framebuffer(&begin.color, begin.depth.as_deref());
		let Some(fbo) = fbo else {
			// Its stamps were counted as submitted: they answer, lost.
			if let Some((watch, lap)) = &begin.opening {
				watch.record(*lap, true, None);
			}
			replay.pass = Some(Pass { skip: true, fbo: None, begin, area });
			return;
		};
		// The lap starts with the pass's clears.
		if let Some((watch, lap)) = &begin.opening {
			self.stamp(watch, *lap, true);
		}
		let gl = &self.gl;
		// SAFETY: the caller's contract.
		unsafe {
			gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbo));
			gl.viewport(0, 0, whole[2] as i32, whole[3] as i32);
			let full = area == whole;
			if full || begin.depth.is_some() {
				gl.disable(glow::SCISSOR_TEST);
			}
			if begin.depth.is_some() {
				// Depth always matches the target and is discarded, including
				// outside the draw area.
				gl.depth_mask(true);
				gl.clear_buffer_f32_slice(glow::DEPTH, 0, &[1.0]);
				self.shadow.depth_dirty = true;
			}
			if !full {
				gl.enable(glow::SCISSOR_TEST);
				gl.scissor(area[0] as i32, area[1] as i32, area[2] as i32, area[3] as i32);
				replay.scissoring = true;
			}
			if let Load::Clear(color) = begin.load {
				gl.clear_buffer_f32_slice(glow::COLOR, 0, &color.0);
			}
		}
		replay.pass = Some(Pass { skip: false, fbo: Some(fbo), begin, area });
	}

	/// Ends the pass: resolves its area, then lets go of what it does not
	/// keep (tile-based GPUs then store nothing of it).
	pub(super) fn end_pass(&mut self, replay: &mut Replay) {
		let Some(pass) = replay.pass.take() else {
			return;
		};
		let (Some(fbo), false) = (pass.fbo, pass.skip) else {
			if let Some((watch, lap)) = &pass.begin.closing {
				watch.record(*lap, false, None);
			}
			return;
		};
		let [x, y, width, height] = pass.area.map(|n| n as i32);
		let resolve = pass
			.begin
			.resolve
			.as_ref()
			.and_then(|resolve| self.framebuffer(resolve, None));
		let gl = &self.gl;
		// SAFETY: the context is current on this thread.
		unsafe {
			if let Some(resolved) = resolve {
				gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
				gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(resolved));
				gl.disable(glow::SCISSOR_TEST);
				gl.blit_framebuffer(
					x,
					y,
					x + width,
					y + height,
					x,
					y,
					x + width,
					y + height,
					glow::COLOR_BUFFER_BIT,
					glow::NEAREST,
				);
				gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
			}
			let gone: &[_] = match (pass.begin.store == Store::Discard, pass.begin.depth.is_some()) {
				(true, true) => &[glow::COLOR_ATTACHMENT0, glow::DEPTH_ATTACHMENT],
				(true, false) => &[glow::COLOR_ATTACHMENT0],
				(false, true) => &[glow::DEPTH_ATTACHMENT],
				(false, false) => &[],
			};
			if !gone.is_empty() {
				// Resolving, including a failed FBO construction, can change the
				// draw binding.
				if pass.begin.resolve.is_some() {
					gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(fbo));
				}
				gl.invalidate_framebuffer(glow::DRAW_FRAMEBUFFER, gone);
			}
		}
		if let Some((watch, lap)) = &pass.begin.closing {
			self.stamp(watch, *lap, false);
		}
	}

	/// Draws with `pipeline` from here on.
	///
	/// # Safety
	/// The context is current on this thread.
	unsafe fn set_pipeline(&mut self, replay: &mut Replay, pipeline: &Arc<PipelineInner>) {
		if replay
			.pipeline
			.as_ref()
			.is_some_and(|current| Arc::ptr_eq(current, pipeline))
		{
			return;
		}
		let linked = match pipeline.program.resolve(self) {
			Ok(linked) => linked,
			Err(error) => {
				// Never issue this draw with the previous program.
				replay.pipeline = None;
				self.shared.faults.raise(error.clone());
				return;
			},
		};
		replay.first_instance = linked.first_instance;
		replay.pipeline = Some(Arc::clone(pipeline));
		replay.samplers_dirty = true;
		replay.vertices_dirty = u8::MAX;
		replay.index_dirty = true;
		let gl = &self.gl;
		let shadow = &mut self.shadow;
		// SAFETY: the caller's contract.
		unsafe {
			if shadow.program != Some(linked.program) {
				gl.use_program(Some(linked.program));
				shadow.program = Some(linked.program);
			}
			let vao = linked.vao.unwrap_or(self.empty);
			if shadow.vao != Some(vao) {
				gl.bind_vertex_array(Some(vao));
				shadow.vao = Some(vao);
			}
			let fixed = Fixed::of(pipeline);
			let old = shadow.fixed.filter(|_| !shadow.depth_dirty);
			let old_depth = old.map(|old| old.depth);
			let old = shadow.fixed;
			if old.is_none_or(|old| old.blend != fixed.blend) {
				match pipeline.blend {
					Some(blend) => {
						gl.enable(glow::BLEND);
						gl.blend_func_separate(
							conv::factor(blend.color[0]),
							conv::factor(blend.color[1]),
							conv::factor(blend.alpha[0]),
							conv::factor(blend.alpha[1]),
						);
					},
					None => gl.disable(glow::BLEND),
				}
			}
			if old_depth != Some(fixed.depth) {
				match pipeline.depth {
					Some(depth) => {
						gl.enable(glow::DEPTH_TEST);
						gl.depth_func(conv::compare(depth.compare));
						gl.depth_mask(depth.write);
					},
					None => gl.disable(glow::DEPTH_TEST),
				}
			}
			if old.is_none_or(|old| old.cull != fixed.cull) {
				match pipeline.cull {
					Some(face) => {
						gl.enable(glow::CULL_FACE);
						gl.cull_face(face);
					},
					None => gl.disable(glow::CULL_FACE),
				}
			}
			if old.is_none_or(|old| old.coverage != fixed.coverage) {
				if pipeline.coverage {
					gl.enable(glow::SAMPLE_ALPHA_TO_COVERAGE);
				} else {
					gl.disable(glow::SAMPLE_ALPHA_TO_COVERAGE);
				}
			}
			shadow.fixed = Some(fixed);
			shadow.depth_dirty = false;
		}
	}

	/// Binds group `group` at the binding points the current pipeline's
	/// layout gives it.
	///
	/// # Safety
	/// The context is current on this thread.
	unsafe fn bind(
		&mut self,
		replay: &mut Replay,
		group: u8,
		bindings: &GlBindings,
		offsets: [u32; MAX_DYNAMIC],
	) {
		let Some(pipeline) = &replay.pipeline else {
			return;
		};
		let Some(base) = pipeline.bases.get(group as usize) else {
			return;
		};
		let gl = &self.gl;
		let mut dynamic = offsets.into_iter();
		for (class, index, bound) in &bindings.0.entries {
			let slot = base[class.index()].saturating_add(*index);
			// SAFETY: the caller's contract.
			unsafe {
				match bound {
					Bound::Uniform { buffer, offset, size, dynamic: moves } => {
						let extra = if *moves {
							dynamic.next().unwrap_or(0)
						} else {
							0
						};
						let offset = offset + u64::from(extra);
						if let Some(name) = buffer_name(buffer) {
							let (offset, size) = (offset as i32, *size as i32);
							if changed(&mut self.shadow.buffers[0], slot, (name, offset, size)) {
								gl.bind_buffer_range(
									glow::UNIFORM_BUFFER,
									u32::from(slot),
									Some(name),
									offset,
									size,
								);
							}
						}
					},
					Bound::Storage { buffer, offset, size } => {
						if let Some(name) = buffer_name(buffer) {
							let (offset, size) = (*offset as i32, *size as i32);
							if changed(&mut self.shadow.buffers[1], slot, (name, offset, size)) {
								gl.bind_buffer_range(
									glow::SHADER_STORAGE_BUFFER,
									u32::from(slot),
									Some(name),
									offset,
									size,
								);
							}
						}
					},
					Bound::Texture(texture) => {
						if let Some(name) = texture.name.get() {
							let target = match texture.kind {
								Kind::Plain => 0,
								Kind::Array => 1,
								Kind::Renderbuffer => continue,
							};
							if changed(&mut self.shadow.textures[target], slot, name) {
								if self.shadow.active_texture != slot {
									gl.active_texture(glow::TEXTURE0 + u32::from(slot));
									self.shadow.active_texture = slot;
								}
								gl.bind_texture(texture.kind.target(), Some(glow::NativeTexture(name)));
							}
						}
					},
					Bound::Sampler(sampler) => {
						let raw = sampler.name.get().map(glow::NativeSampler);
						if let Some(at) = replay.samplers.get_mut(slot as usize)
							&& *at != raw
						{
							*at = raw;
							replay.samplers_dirty = true;
						}
					},
				}
			}
		}
	}

	/// Readies a draw of instances from `first_instance` with vertices
	/// from `base_vertex`: samplers on the texture units they sample,
	/// vertex buffers (moved by what GL does not add itself), the index
	/// buffer and the first-instance uniform. False when the draw cannot
	/// run.
	///
	/// # Safety
	/// The context is current on this thread.
	unsafe fn prepare(
		&mut self,
		replay: &mut Replay,
		first_instance: u32,
		base_vertex: i32,
	) -> bool {
		let Some(pipeline) = &replay.pipeline else {
			return false;
		};
		let features = self.features;
		let shift = (
			if !features.dialect.es || self.base_instance.is_some() {
				0
			} else {
				first_instance
			},
			if features.base_vertex || self.base_instance.is_some() {
				0
			} else {
				base_vertex
			},
		);
		let mut dirty = replay.vertices_dirty;
		if shift != replay.shift {
			for (slot, layout) in pipeline.slots.iter().enumerate() {
				let shifted = match layout.step {
					Step::Instance => shift.0 != replay.shift.0,
					Step::Vertex => shift.1 != replay.shift.1,
				};
				if shifted {
					dirty |= 1 << slot;
				}
			}
		}
		let mut offsets = [None; MAX_VERTEX_BUFFERS];
		if dirty != 0 {
			// Validate every changed slot before touching its VAO or committing
			// the shift.
			for (slot, layout) in pipeline.slots.iter().enumerate() {
				if dirty & (1 << slot) != 0
					&& let Some((buffer, offset)) = &replay.vertices[slot]
				{
					let Some(offset) = shifted_offset(*offset, layout.step, layout.stride, shift) else {
						return false;
					};
					offsets[slot] = Some((buffer_name(buffer), offset, layout.stride as i32));
				}
			}
		}
		let gl = &self.gl;
		// SAFETY: the caller's contract.
		unsafe {
			if dirty != 0 {
				for (slot, binding) in offsets.into_iter().enumerate() {
					if let Some((buffer, offset, stride)) = binding {
						gl.bind_vertex_buffer(slot as u32, buffer, offset, stride);
					}
				}
				replay.shift = shift;
				replay.vertices_dirty = 0;
			}
			if replay.samplers_dirty {
				replay.samplers_dirty = false;
				for &(unit, sampler) in &pipeline.pairs {
					let raw = sampler.and_then(|s| replay.samplers.get(s as usize).copied().flatten());
					if changed(&mut self.shadow.samplers, unit, raw) {
						gl.bind_sampler(u32::from(unit), raw);
					}
				}
			}
			if replay.index_dirty {
				replay.index_dirty = false;
				let buffer = replay
					.index
					.as_ref()
					.and_then(|(buffer, _)| buffer_name(buffer));
				gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, buffer);
			}
			if let Some(location) = &replay.first_instance
				&& pipeline
					.first_value
					.swap(first_instance, std::sync::atomic::Ordering::Relaxed)
					!= first_instance
			{
				gl.uniform_1_u32(Some(location), first_instance);
			}
		}
		true
	}

	/// Draws indices.
	///
	/// # Safety
	/// The context is current on this thread.
	unsafe fn draw_indexed(
		&mut self,
		replay: &mut Replay,
		indices: std::ops::Range<u32>,
		base_vertex: i32,
		instances: std::ops::Range<u32>,
	) {
		// SAFETY: the caller's contract.
		unsafe {
			if !self.prepare(replay, instances.start, base_vertex) {
				return;
			}
			let (Some(pipeline), Some((buffer, index_offset))) = (&replay.pipeline, &replay.index)
			else {
				return;
			};
			if buffer_name(buffer).is_none() {
				return;
			}
			let gl = &self.gl;
			let mode = pipeline.topology;
			let count = indices.len() as i32;
			let offset = (index_offset + u64::from(indices.start) * 4) as i32;
			let instance_count = instances.len() as i32;
			if !self.features.dialect.es && instances.start != 0 {
				gl.draw_elements_instanced_base_vertex_base_instance(
					mode,
					count,
					glow::UNSIGNED_INT,
					offset,
					instance_count,
					base_vertex,
					instances.start,
				);
			} else if let Some(base) = &self.base_instance
				&& (instances.start != 0 || base_vertex != 0)
			{
				(base.elements)(
					mode,
					count,
					glow::UNSIGNED_INT,
					ptr::without_provenance(offset as usize),
					instance_count,
					base_vertex,
					instances.start,
				);
			} else if base_vertex != 0 && self.features.base_vertex {
				gl.draw_elements_instanced_base_vertex(
					mode,
					count,
					glow::UNSIGNED_INT,
					offset,
					instance_count,
					base_vertex,
				);
			} else {
				gl.draw_elements_instanced(mode, count, glow::UNSIGNED_INT, offset, instance_count);
			}
		}
	}

	/// Copies texels between textures: in one call where the GL copies
	/// images, else blitting layer by layer.
	///
	/// # Safety
	/// The context is current on this thread.
	unsafe fn copy(&self, copy: &Texels) {
		let (Some(src), Some(dst)) = (Attachment::of(&copy.src), Attachment::of(&copy.dst)) else {
			return;
		};
		let [sx, sy] = copy.src_at.map(|n| n as i32);
		let [dx, dy] = copy.dst_at.map(|n| n as i32);
		let [width, height] = copy.size.map(|n| n as i32);
		let gl = &self.gl;
		// SAFETY: the caller's contract.
		unsafe {
			if self.features.copy_image {
				let name = |at: Attachment| match at {
					Attachment::Plain(n) | Attachment::Array(n) | Attachment::Renderbuffer(n) => {
						glow::NativeTexture(n)
					},
				};
				gl.copy_image_sub_data(
					name(src),
					copy.src.kind.target(),
					0,
					sx,
					sy,
					0,
					name(dst),
					copy.dst.kind.target(),
					0,
					dx,
					dy,
					copy.dst_layer as i32,
					width,
					height,
					copy.layers as i32,
				);
				return;
			}
			let [read, draw] = self.scratch;
			gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(read));
			gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(draw));
			gl.disable(glow::SCISSOR_TEST);
			for layer in 0..copy.layers {
				src.attach(gl, glow::READ_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, layer);
				dst.attach(gl, glow::DRAW_FRAMEBUFFER, glow::COLOR_ATTACHMENT0, copy.dst_layer + layer);
				gl.blit_framebuffer(
					sx,
					sy,
					sx + width,
					sy + height,
					dx,
					dy,
					dx + width,
					dy + height,
					glow::COLOR_BUFFER_BIT,
					glow::NEAREST,
				);
			}
			gl.bind_framebuffer(glow::READ_FRAMEBUFFER, None);
			gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
		}
	}
}
