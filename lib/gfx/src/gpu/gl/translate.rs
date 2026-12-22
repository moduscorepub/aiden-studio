//! WGSL to GLSL as the OpenGL backend compiles it: the dialect of the
//! context, the binding points of the pipeline's layout, each texture
//! paired with the sampler it is read through.
//!
//! Pure naga and std, with nothing of the backend or the system, so the
//! `gles` tests include this file (`#[path]`) and prove on any host that
//! every pipeline's shaders translate.

use std::borrow::Cow;

use naga::{
	Arena, Binding, Block, Expression, Function, FunctionArgument, FunctionResult, GlobalVariable,
	Handle, Interpolation, Module, Range, ResourceBinding, Scalar, ScalarKind, ShaderStage, Span,
	Statement, Type, TypeInner, UniqueArena, VectorSize,
	back::glsl::{self, BindingMap, Version, WriterFlags},
	proc::{BoundsCheckPolicies, BoundsCheckPolicy},
	valid::{Capabilities, FunctionInfo, ModuleInfo, ValidationFlags, Validator},
};

/// The GL namespace a resource is bound in: GL numbers uniform blocks,
/// storage blocks, texture units and samplers apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
	/// A uniform block (`glBindBufferRange(GL_UNIFORM_BUFFER, ...)`).
	Uniform,
	/// A shader storage block (`GL_SHADER_STORAGE_BUFFER`).
	Storage,
	/// A texture unit.
	Texture,
	/// A sampler, applied to the texture units it is read through.
	Sampler,
}

/// How many [`Class`]es there are.
pub const CLASSES: usize = 4;

impl Class {
	/// Its position among the [`CLASSES`].
	#[must_use]
	pub const fn index(self) -> usize {
		match self {
			Self::Uniform => 0,
			Self::Storage => 1,
			Self::Texture => 2,
			Self::Sampler => 3,
		}
	}
}

/// Binding points of a pipeline layout: the groups' entries numbered from 0
/// in each [`Class`], group after group, entry after entry (as wgpu's GL
/// backend numbered them).
#[derive(Clone, Debug, Default)]
pub struct Slots {
	/// The next free point of each class.
	next: [u8; CLASSES],
	map:  BindingMap,
}

impl Slots {
	/// The first point of each class the next group's entries take: what
	/// `@group(g)`'s `n`-th entry of a class adds its `n` to.
	#[must_use]
	pub const fn base(&self) -> [u8; CLASSES] {
		self.next
	}

	/// Gives `@group(group) @binding(binding)` the next point of `class`.
	pub fn add(&mut self, group: u32, binding: u32, class: Class) -> u8 {
		let slot = self.next[class.index()];
		self.next[class.index()] = slot.saturating_add(1);
		self.map.insert(ResourceBinding { group, binding }, slot);
		slot
	}

	/// The points given, for the writer.
	#[must_use]
	pub fn into_map(self) -> BindingMap {
		self.map
	}
}

/// The GLSL a context compiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Dialect {
	/// OpenGL ES (`#version 3x0 es`) rather than desktop GLSL.
	pub es:              bool,
	/// GLSL ES 3.20 rather than 3.10 (`sample` interpolation is core).
	pub es32:            bool,
	/// Desktop GLSL 4.50 rather than 4.30: a GL 4.5 context. The writer
	/// translates every vector `select` to `mix(reject, accept, condition)`,
	/// which picks integer and boolean vectors only from GLSL 4.50 (and
	/// GLSL ES 3.10) on; GLSL 4.30 picks floats alone, so there
	/// [`translate`] calls a function choosing component by component
	/// instead.
	pub glsl450:         bool,
	/// `ARB_shader_draw_parameters`: `instance_index` is
	/// `gl_BaseInstanceARB + gl_InstanceID` and draws pass their first
	/// instance. Without it the first instance is a uniform
	/// ([`Stage::first_instance`]).
	pub draw_parameters: bool,
}

impl Dialect {
	/// Desktop GLSL 4.50 or 4.30 (GL 4.3 is the first with the storage
	/// blocks the renderer reads), GLSL ES 3.20 or 3.10.
	#[must_use]
	pub const fn version(self) -> Version {
		match (self.es, self.es32, self.glsl450) {
			(false, _, true) => Version::Desktop(450),
			(false, _, false) => Version::Desktop(430),
			(true, true, _) => Version::new_gles(320),
			(true, false, _) => Version::new_gles(310),
		}
	}

	/// Whether `@interpolate(_, sample)` translates: per-sample shading,
	/// which multisampled pipelines need.
	#[must_use]
	pub const fn per_sample(self) -> bool {
		!self.es || self.es32
	}
}

/// One stage's GLSL and what binding it needs beyond the layout's points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stage {
	/// The source, `#version` first.
	pub source:         String,
	/// The textures it samples and the sampler each is read through, as
	/// WGSL names them; textures it only loads have none.
	pub pairs:          Vec<(ResourceBinding, Option<ResourceBinding>)>,
	/// Whether its `instance_index` adds the uniform
	/// [`glsl::FIRST_INSTANCE_BINDING`], the draw's first instance.
	pub first_instance: bool,
}

/// Translates entry point `entry` of `stage` from `module` (already cut down
/// to it, overrides resolved) into `dialect`, resources at `bindings`.
///
/// What the conventions ask of every backend: clip space flipped and its
/// depth stretched to GL's -1..1 (`ADJUST_COORDINATE_SPACE`; the backend
/// winds front faces clockwise and flips at present to match), texel loads
/// outside their texture reading zero where GLSL can check (desktop's
/// `textureQueryLevels`). GLSL ES has no
/// `noperspective`: `linear` inputs interpolate with perspective there,
/// which differs only where `w` is not 1. Desktop GLSL 4.30 has no `mix` of
/// integer or boolean vectors: such a `select` calls a function there.
///
/// # Errors
/// The writer's message when the module does not translate.
pub fn translate(
	module: &Module,
	info: &ModuleInfo,
	stage: ShaderStage,
	entry: &str,
	dialect: Dialect,
	bindings: &BindingMap,
) -> Result<Stage, String> {
	let lowered;
	let (module, info) = if dialect.es {
		(without_linear(module), info)
	} else if !dialect.glsl450
		&& let Some(owned) = without_integer_mix(module, info)
	{
		// Validated as `process_overrides` validates the stages it makes.
		lowered = Validator::new(ValidationFlags::all(), Capabilities::all())
			.validate_resolved_overrides(&owned)
			.map_err(|e| format!("{stage:?} entry point `{entry}`: {e}"))?;
		(Cow::Owned(owned), &lowered)
	} else {
		(Cow::Borrowed(module), info)
	};
	let mut flags = WriterFlags::ADJUST_COORDINATE_SPACE;
	flags.set(WriterFlags::DRAW_PARAMETERS, dialect.draw_parameters);
	let options = glsl::Options {
		version: dialect.version(),
		writer_flags: flags,
		binding_map: bindings.clone(),
		zero_initialize_workgroup_memory: false,
	};
	let pipeline = glsl::PipelineOptions {
		shader_stage: stage,
		entry_point:  entry.to_owned(),
		multiview:    None,
	};
	// The GLSL writer applies only the texel-load policy (array and buffer
	// indices are written as they are; the backend's robust context keeps
	// buffer reads inside their buffers). A texel load outside its texture
	// reads zero, as on every other backend (Vulkan's robust image access,
	// wgpu's GL backend): the renderer's filters read past their source's
	// edges and expect nothing there. Checking needs the image's level
	// count, which only desktop GLSL can ask for; GLSL ES leaves it to the
	// robust context.
	let policies = BoundsCheckPolicies {
		index:         BoundsCheckPolicy::Unchecked,
		buffer:        BoundsCheckPolicy::Unchecked,
		image_load:    if dialect.es {
			BoundsCheckPolicy::Unchecked
		} else {
			BoundsCheckPolicy::ReadZeroSkipWrite
		},
		binding_array: BoundsCheckPolicy::Unchecked,
	};
	let mut source = String::new();
	let reflection = glsl::Writer::new(&mut source, &module, info, &options, &pipeline, policies)
		.and_then(|mut writer| writer.write())
		.map_err(|e| format!("{stage:?} entry point `{entry}`: {e}"))?;
	let binding = |handle: Handle<GlobalVariable>| module.global_variables[handle].binding;
	let mut pairs: Vec<_> = reflection
		.texture_mapping
		.values()
		.filter_map(|mapping| Some((binding(mapping.texture)?, mapping.sampler.and_then(binding))))
		.collect();
	pairs.sort_unstable_by_key(|(texture, _)| (texture.group, texture.binding));
	let first_instance = stage == ShaderStage::Vertex
		&& !dialect.draw_parameters
		&& source.contains(glsl::FIRST_INSTANCE_BINDING);
	Ok(Stage { source, pairs, first_instance })
}

/// `module` with its `linear` inputs and outputs `perspective`: GLSL ES
/// has no `noperspective`. Borrowed when it has none.
fn without_linear(module: &Module) -> Cow<'_, Module> {
	let linear = |binding: &Option<Binding>| {
		matches!(binding, Some(Binding::Location { interpolation: Some(Interpolation::Linear), .. }))
	};
	let in_types = module.types.iter().any(|(_, ty)| match &ty.inner {
		TypeInner::Struct { members, .. } => members.iter().any(|m| linear(&m.binding)),
		_ => false,
	});
	let in_entries = module.entry_points.iter().any(|ep| {
		ep.function.arguments.iter().any(|a| linear(&a.binding))
			|| ep
				.function
				.result
				.as_ref()
				.is_some_and(|r| linear(&r.binding))
	});
	if !in_types && !in_entries {
		return Cow::Borrowed(module);
	}
	let mut owned = module.clone();
	let perspective = |binding: &mut Option<Binding>| {
		if let Some(Binding::Location { interpolation, .. }) = binding
			&& *interpolation == Some(Interpolation::Linear)
		{
			*interpolation = Some(Interpolation::Perspective);
		}
	};
	// Struct members cannot be reached mutably through the arena's
	// iterator; rebuilding the arena keeps every handle, as WGSL names
	// every struct and so no two become equal.
	let mut types = UniqueArena::new();
	for (_, ty) in owned.types.iter() {
		let mut ty = ty.clone();
		if let TypeInner::Struct { members, .. } = &mut ty.inner {
			for member in members {
				perspective(&mut member.binding);
			}
		}
		types.insert(ty, Span::UNDEFINED);
	}
	if types.len() != owned.types.len() {
		return Cow::Borrowed(module);
	}
	owned.types = types;
	for ep in &mut owned.entry_points {
		for argument in &mut ep.function.arguments {
			perspective(&mut argument.binding);
		}
		if let Some(result) = &mut ep.function.result {
			perspective(&mut result.binding);
		}
	}
	Cow::Owned(owned)
}

/// A vector `select` of integers or booleans, which
/// [`without_integer_mix`] makes a call of its helper.
struct Select {
	/// The `select`, the call's result.
	expr:   Handle<Expression>,
	/// Its helper, by position among the helpers.
	helper: usize,
	/// The helper's arguments: `reject`, `accept`, `condition`.
	args:   [Handle<Expression>; 3],
}

/// `module` with each vector `select` of integers or booleans a call of a
/// function choosing component by component: the writer translates vector
/// selects to `mix`, which picks floats alone in desktop GLSL 4.30. `None`
/// when it has none.
fn without_integer_mix(module: &Module, info: &ModuleInfo) -> Option<Module> {
	// The helpers' vectors, in order of first use.
	let mut kinds = Vec::new();
	let mut find = |function: &Function, info: &FunctionInfo| {
		integer_selects(function, info, &module.types, &mut kinds)
	};
	let in_functions: Vec<_> = module
		.functions
		.iter()
		.map(|(handle, function)| find(function, &info[handle]))
		.collect();
	let in_entries: Vec<_> = module
		.entry_points
		.iter()
		.enumerate()
		.map(|(index, ep)| find(&ep.function, info.get_entry_point(index)))
		.collect();
	if kinds.is_empty() {
		return None;
	}
	let mut owned = module.clone();
	// The validator takes callees before their callers: the helpers come
	// first, every function moves behind them.
	let mut functions = Arena::new();
	let helpers: Vec<_> = kinds
		.into_iter()
		.map(|(size, scalar)| {
			functions.append(helper(size, scalar, &mut owned.types), Span::UNDEFINED)
		})
		.collect();
	let moved: Vec<_> = owned
		.functions
		.drain()
		.map(|(_, function, span)| functions.append(function, span))
		.collect();
	owned.functions = functions;
	let calls = Calls { helpers: &helpers, moved: &moved };
	let functions = owned.functions.iter_mut().skip(helpers.len());
	for ((_, function), selects) in functions.zip(&in_functions) {
		calls.apply(function, selects);
	}
	for (ep, selects) in owned.entry_points.iter_mut().zip(&in_entries) {
		calls.apply(&mut ep.function, selects);
	}
	Some(owned)
}

/// The vector `select`s of integers or booleans in `function`, in handle
/// order, each helper's vector in `kinds`.
fn integer_selects(
	function: &Function,
	info: &FunctionInfo,
	types: &UniqueArena<Type>,
	kinds: &mut Vec<(VectorSize, Scalar)>,
) -> Vec<Select> {
	function
		.expressions
		.iter()
		.filter_map(|(expr, expression)| {
			let Expression::Select { condition, accept, reject } = *expression else {
				return None;
			};
			// A scalar condition is written `?:`, which picks any type.
			let TypeInner::Vector { .. } = info[condition].ty.inner_with(types) else {
				return None;
			};
			let TypeInner::Vector { size, scalar } = *info[accept].ty.inner_with(types) else {
				return None;
			};
			if scalar.kind == ScalarKind::Float {
				return None;
			}
			let helper = kinds
				.iter()
				.position(|&kind| kind == (size, scalar))
				.unwrap_or_else(|| {
					kinds.push((size, scalar));
					kinds.len() - 1
				});
			Some(Select { expr, helper, args: [reject, accept, condition] })
		})
		.collect()
}

/// `fn(reject, accept, condition: vecN<bool>) -> vecN<T>`, of `size` and
/// `scalar`: `select` component by component, each a scalar `select` the
/// writer translates to `?:`.
fn helper(size: VectorSize, scalar: Scalar, types: &mut UniqueArena<Type>) -> Function {
	let mut vector = |scalar| {
		types.insert(Type { name: None, inner: TypeInner::Vector { size, scalar } }, Span::UNDEFINED)
	};
	let value = vector(scalar);
	let condition = vector(Scalar::BOOL);
	let mut expressions = Arena::new();
	let [reject, accept, pick] = [0, 1, 2]
		.map(|index| expressions.append(Expression::FunctionArgument(index), Span::UNDEFINED));
	let start = expressions.len();
	let components = (0..size as u32)
		.map(|index| {
			let [condition, accept, reject] = [pick, accept, reject].map(|base| {
				expressions.append(Expression::AccessIndex { base, index }, Span::UNDEFINED)
			});
			expressions.append(Expression::Select { condition, accept, reject }, Span::UNDEFINED)
		})
		.collect();
	let result = expressions.append(Expression::Compose { ty: value, components }, Span::UNDEFINED);
	let argument =
		|name: &str, ty| FunctionArgument { name: Some(name.to_owned()), ty, binding: None };
	let prefix = match scalar.kind {
		ScalarKind::Sint => 'i',
		ScalarKind::Uint => 'u',
		_ => 'b',
	};
	Function {
		name: Some(format!("select_{prefix}vec{}", size as u8)),
		arguments: vec![
			argument("reject", value),
			argument("accept", value),
			argument("condition", condition),
		],
		result: Some(FunctionResult { ty: value, binding: None }),
		body: Block::from_vec(vec![
			Statement::Emit(expressions.range_from(start)),
			Statement::Return { value: Some(result) },
		]),
		expressions,
		..Function::default()
	}
}

/// The handles [`without_integer_mix`] gives the functions: its helpers',
/// and each function's (by its old handle's index) behind them.
struct Calls<'a> {
	helpers: &'a [Handle<Function>],
	moved:   &'a [Handle<Function>],
}

impl Calls<'_> {
	/// Points `function`'s calls at their callees' new handles and makes
	/// each of `selects` (in `function`, in handle order) a call.
	fn apply(&self, function: &mut Function, selects: &[Select]) {
		for (_, expression) in function.expressions.iter_mut() {
			if let Expression::CallResult(callee) = expression {
				*callee = self.moved[callee.index()];
			}
		}
		for select in selects {
			function.expressions[select.expr] = Expression::CallResult(self.helpers[select.helper]);
		}
		self.block(&mut function.body, selects);
	}

	/// [`Self::apply`] on the statements of `block` and the blocks they
	/// hold: a call result is never emitted, so each `Emit` holding a
	/// select splits around its call. The select's operands precede it in
	/// the arena, so are emitted before the call.
	fn block(&self, block: &mut Block, selects: &[Select]) {
		for (mut statement, span) in std::mem::take(block).span_into_iter() {
			match &mut statement {
				Statement::Emit(range) => {
					let mut run = None;
					for expr in range.clone() {
						let Ok(at) = selects.binary_search_by_key(&expr, |select| select.expr) else {
							run = Some((run.map_or(expr, |(first, _)| first), expr));
							continue;
						};
						emit(block, run.take(), span);
						let select = &selects[at];
						let call = Statement::Call {
							function:  self.helpers[select.helper],
							arguments: select.args.to_vec(),
							result:    Some(expr),
						};
						block.push(call, span);
					}
					emit(block, run, span);
					continue;
				},
				Statement::Block(inner) => self.block(inner, selects),
				Statement::If { accept, reject, .. } => {
					self.block(accept, selects);
					self.block(reject, selects);
				},
				Statement::Switch { cases, .. } => {
					for case in cases {
						self.block(&mut case.body, selects);
					}
				},
				Statement::Loop { body, continuing, .. } => {
					self.block(body, selects);
					self.block(continuing, selects);
				},
				Statement::Call { function, .. } => *function = self.moved[function.index()],
				_ => {},
			}
			block.push(statement, span);
		}
	}
}

/// Emits the expressions `first..=last` of `run` into `block`.
fn emit(block: &mut Block, run: Option<(Handle<Expression>, Handle<Expression>)>, span: Span) {
	if let Some((first, last)) = run {
		block.push(Statement::Emit(Range::new_from_bounds(first, last)), span);
	}
}

#[cfg(test)]
mod tests {
	use naga::{
		ShaderStage,
		back::pipeline_constants,
		front::wgsl,
		valid::{Capabilities, ValidationFlags, Validator},
	};

	use super::{Class, Dialect, Slots, translate};

	const SOURCE: &str = "
		struct Out {
			@builtin(position) position: vec4f,
			@location(0) @interpolate(linear) uv: vec2f,
		}
		@group(0) @binding(0) var<uniform> scale: vec4f;
		@group(0) @binding(1) var lin: sampler;
		@group(1) @binding(0) var tex: texture_2d<f32>;
		@vertex fn vs(@builtin(instance_index) i: u32) -> Out {
			return Out(vec4f(f32(i)) * scale, vec2f(0.5));
		}
		@fragment fn fs(input: Out) -> @location(0) vec4f {
			return textureSample(tex, lin, input.uv) * scale;
		}
	";

	/// The GLSL of `entry` of `source` in `dialect`, with what it pairs.
	fn glsl(source: &str, stage: ShaderStage, entry: &str, dialect: Dialect) -> super::Stage {
		let module = wgsl::parse_str(source).unwrap();
		let info = Validator::new(ValidationFlags::all(), Capabilities::default())
			.validate(&module)
			.unwrap();
		let (module, info) = pipeline_constants::process_overrides(
			&module,
			&info,
			Some((stage, entry)),
			&Default::default(),
		)
		.unwrap();
		let mut slots = Slots::default();
		slots.add(0, 0, Class::Uniform);
		slots.add(0, 1, Class::Sampler);
		slots.add(1, 0, Class::Texture);
		translate(&module, &info, stage, entry, dialect, &slots.into_map()).unwrap()
	}

	#[test]
	fn textures_pair_with_their_samplers_at_the_layouts_points() {
		let es = Dialect {
			es:              true,
			es32:            true,
			glsl450:         false,
			draw_parameters: false,
		};
		let fragment = glsl(SOURCE, ShaderStage::Fragment, "fs", es);
		let rb = |group, binding| naga::ResourceBinding { group, binding };
		assert_eq!(fragment.pairs, [(rb(1, 0), Some(rb(0, 1)))]);
		assert!(fragment.source.starts_with("#version 320 es"));
		assert!(fragment.source.contains("binding = 0"));
		// GLSL ES has no `noperspective`.
		assert!(!fragment.source.contains("noperspective"));
		let desktop = Dialect {
			es:              false,
			es32:            false,
			glsl450:         false,
			draw_parameters: false,
		};
		assert!(
			glsl(SOURCE, ShaderStage::Fragment, "fs", desktop)
				.source
				.contains("noperspective")
		);
	}

	/// GLSL 4.30's `mix` picks floats alone: a `mix` of integer or boolean
	/// vectors does not compile there (Mesa: "no matching function").
	#[test]
	fn integer_selects_compile_without_mix_on_glsl_430() {
		const SELECTS: &str = "
			fn flip(a: vec2i, b: vec2i, c: vec2<bool>) -> vec2i {
				return select(a, b, c);
			}
			@fragment fn fs(@builtin(position) p: vec4f) -> @location(0) vec4u {
				let c = p.xy > vec2f(0.5);
				let i = flip(vec2i(1), vec2i(-1), c);
				let u = select(vec4u(0u), vec4u(7u), vec4<bool>(c, !c));
				let b = select(vec2<bool>(false), c, c.yx);
				let f = select(p.zw, p.xy, c);
				return u + vec4u(vec2u(i), vec2u(b)) + vec4u(vec2u(f), 0u, 0u);
			}
		";
		let desktop = Dialect {
			es:              false,
			es32:            false,
			glsl450:         false,
			draw_parameters: false,
		};
		let source = glsl(SELECTS, ShaderStage::Fragment, "fs", desktop).source;
		let mixes: Vec<_> = source
			.lines()
			.filter(|line| line.contains("mix("))
			.collect();
		// The float select keeps its `mix`, which GLSL 4.30 has.
		assert_eq!(mixes.len(), 1, "{source}");
		assert!(mixes[0].contains("vec2 "), "{source}");
	}

	#[test]
	fn the_first_instance_is_a_uniform_without_draw_parameters() {
		let plain = Dialect {
			es:              true,
			es32:            false,
			glsl450:         false,
			draw_parameters: false,
		};
		assert!(glsl(SOURCE, ShaderStage::Vertex, "vs", plain).first_instance);
		let drawn = Dialect {
			es:              false,
			es32:            false,
			glsl450:         false,
			draw_parameters: true,
		};
		let vertex = glsl(SOURCE, ShaderStage::Vertex, "vs", drawn);
		assert!(!vertex.first_instance);
		assert!(vertex.source.contains("gl_BaseInstance"));
	}
}
