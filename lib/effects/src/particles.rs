//! Finite, seeded particles recorded directly into the instanced scene
//! pipeline, authored with `-aiden-particles` and sampled at
//! `-aiden-time`.
//!
//! CSS and kit share this backend; no kit dependency or painter is required.
//! Birth times and ballistic trajectories are analytic: sampling a run never
//! depends on frame partitioning. One retained allocation holds the run; a
//! particle is never a DOM node, image, timer, or allocation of its own.

use std::{
	cell::RefCell,
	fmt::{self, Display, Formatter},
	sync::OnceLock,
};

use aiden_color::Rgba;
use aiden_hash::HashMap;
use aiden_math::{Size, Vec2};
use aiden_ui::{
	ComputedStyle, Document, ElementExtension, ExtensionDesc, ExtensionId, Interest, NodeId,
	PaintCx,
	css::{
		self, Absolutize, Invalidation, Keyword, NativeValue, PResult, Parser, Property,
		PropertyDesc, Syntax, Value, grammar as css_grammar, invalid,
	},
	gfx, register_extension,
};

use crate::grammar;

/// Shape of each instanced particle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ParticleShape {
	/// A circular analytic primitive.
	#[default]
	Disc,
	/// A narrow rectangular flake, fluttering about its vertical axis.
	Confetti,
}

/// An emission scheduled in seconds relative to a trigger.
#[derive(Clone, Copy, Debug)]
pub struct ParticleBurst {
	/// Seconds after the trigger.
	pub time:  f32,
	/// Number of particles born together.
	pub count: usize,
}

/// Retained emitter configuration. Distances are logical pixels; time is
/// seconds.
#[derive(Clone, Debug)]
pub struct ParticleConfig {
	/// Stable seed. Re-triggering the same configuration reproduces the run.
	pub seed:              u64,
	/// Maximum particles in a run, including manual bursts. Excess births are
	/// dropped in emission order; this is also the retained storage budget.
	pub capacity:          usize,
	/// Origin relative to the content box, in normalized coordinates.
	pub origin:            Vec2,
	/// Random source spread, in logical pixels on each axis.
	pub spread:            Vec2,
	/// Particles per second during `emission_duration`.
	pub rate:              f32,
	/// Finite emission duration in seconds (zero means bursts only).
	pub emission_duration: f32,
	/// Scheduled bursts; entries need not be sorted.
	pub bursts:            Vec<ParticleBurst>,
	/// Minimum and maximum lifetime, seconds.
	pub lifetime:          [f32; 2],
	/// Minimum and maximum launch speed, pixels per second.
	pub speed:             [f32; 2],
	/// Minimum and maximum launch angle, radians; positive y points down.
	pub angle:             [f32; 2],
	/// Constant acceleration, pixels per second squared.
	pub gravity:           Vec2,
	/// Diameter at birth and death; interpolated over normalized lifetime.
	pub size:              [f32; 2],
	/// Color at birth and death, interpolated over normalized lifetime.
	pub color:             [Rgba; 2],
	/// Optional birth palette. Empty uses `color[0]`; death uses `color[1]`.
	pub palette:           Vec<Rgba>,
	/// Default source-over or additive group compositing.
	pub additive:          bool,
	/// Analytic primitive shape.
	pub shape:             ParticleShape,
}

impl Default for ParticleConfig {
	fn default() -> Self {
		Self {
			seed:              1,
			capacity:          256,
			origin:            Vec2::splat(0.5),
			spread:            Vec2::ZERO,
			rate:              0.0,
			emission_duration: 0.0,
			bursts:            vec![ParticleBurst { time: 0.0, count: 32 }],
			lifetime:          [0.35, 0.7],
			speed:             [25.0, 90.0],
			angle:             [0.0, std::f32::consts::TAU],
			gravity:           Vec2::new(0.0, 80.0),
			size:              [4.0, 0.0],
			color:             [Rgba::new(0.5, 0.7, 1.0, 0.85), Rgba::new(0.5, 0.7, 1.0, 0.0)],
			palette:           Vec::new(),
			additive:          false,
			shape:             ParticleShape::Disc,
		}
	}
}

impl ParticleConfig {
	/// Soft expanding dust; the tint should be adapted to the host surface.
	pub fn poof(seed: u64) -> Self {
		Self {
			seed,
			spread: Vec2::new(12.0, 8.0),
			gravity: Vec2::new(0.0, -12.0),
			speed: [8.0, 35.0],
			size: [5.0, 14.0],
			color: [Rgba::new(0.6, 0.65, 0.7, 0.2), Rgba::new(0.6, 0.65, 0.7, 0.0)],
			..Self::default()
		}
	}

	/// Short additive sparks propelled upwards, then pulled down by gravity.
	pub fn sparks(seed: u64) -> Self {
		Self {
			seed,
			angle: [-2.8, -0.35],
			speed: [45.0, 150.0],
			gravity: Vec2::new(0.0, 160.0),
			size: [3.0, 0.0],
			color: [Rgba::new(1.0, 0.75, 0.25, 1.0), Rgba::new(1.0, 0.2, 0.02, 0.0)],
			additive: true,
			..Self::default()
		}
	}

	/// Colored fluttering flakes with finite ballistic descent.
	pub fn confetti(seed: u64) -> Self {
		Self {
			seed,
			bursts: vec![ParticleBurst { time: 0.0, count: 64 }],
			lifetime: [0.8, 1.5],
			angle: [-2.8, -0.35],
			speed: [55.0, 160.0],
			gravity: Vec2::new(0.0, 180.0),
			size: [6.0, 3.0],
			color: [Rgba::new(0.4, 0.6, 1.0, 1.0), Rgba::new(0.4, 0.6, 1.0, 0.0)],
			palette: vec![
				Rgba::new(0.35, 0.6, 1.0, 1.0),
				Rgba::new(1.0, 0.45, 0.55, 1.0),
				Rgba::new(1.0, 0.75, 0.3, 1.0),
			],
			shape: ParticleShape::Confetti,
			..Self::default()
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Particle {
	birth:    f64,
	life:     f32,
	position: Vec2,
	velocity: Vec2,
	color:    Rgba,
	phase:    f32,
}

/// Shared retained particle run used by CSS painting and kit controllers.
/// The caller supplies time; this backend never installs a painter or timer.
pub struct ParticleSystem {
	config:    ParticleConfig,
	particles: Vec<Particle>,
	start:     Option<f64>,
	end:       f64,
	sequence:  u64,
}

impl ParticleSystem {
	/// Allocates one retained particle buffer. The run starts idle.
	pub fn new(mut config: ParticleConfig) -> Self {
		config.bursts.sort_by(|a, b| a.time.total_cmp(&b.time));
		Self {
			particles: Vec::with_capacity(config.capacity),
			config,
			start: None,
			end: 0.0,
			sequence: 0,
		}
	}

	/// Adds an immediate burst, preserving existing live particles. A completed
	/// or idle system starts a new run; the configured capacity stays bounded.
	pub fn burst(&mut self, now: f64, count: usize, reduced: bool) {
		if self.active(now, reduced) {
			let elapsed = (now - self.start.unwrap_or(now)) / 1000.0;
			self
				.particles
				.retain(|p| p.birth + f64::from(p.life) > elapsed);
		} else {
			self.particles.clear();
			self.start = Some(now);
			self.end = 0.0;
			self.sequence = 0;
		}
		let birth = (now - self.start.unwrap_or(now)) / 1000.0;
		self.emit(birth.max(0.0), count);
	}

	/// Drops future births; already-born particles finish naturally.
	pub fn stop(&mut self, now: f64) {
		let elapsed = (now - self.start.unwrap_or(now)) / 1000.0;
		self.particles.retain(|p| p.birth <= elapsed);
		self.end = self
			.particles
			.iter()
			.map(|p| p.birth + f64::from(p.life))
			.fold(0.0, f64::max);
	}

	/// Removes all particles immediately without freeing retained capacity.
	pub fn cancel(&mut self) {
		self.start = None;
		self.particles.clear();
	}

	/// Current visible particle count; reduced motion has one acknowledgement.
	pub fn live_count(&self, now: f64, reduced: bool) -> usize {
		if !self.active(now, reduced) {
			return 0;
		}
		if reduced {
			return 1;
		}
		let elapsed = (now - self.start.unwrap_or(now)) / 1000.0;
		self
			.particles
			.iter()
			.filter(|p| elapsed >= p.birth && elapsed < p.birth + f64::from(p.life))
			.count()
	}

	/// Seeks the run in milliseconds, retaining the deterministic birth
	/// schedule.
	pub fn seek(&mut self, now: f64, elapsed: f64) {
		if self.start.is_some() && elapsed.is_finite() {
			self.start = Some(now - elapsed.max(0.0));
		}
	}

	/// Restarts the seeded schedule at `now`, in milliseconds.
	pub fn trigger(&mut self, now: f64) {
		self.start = Some(now);
		self.end = 0.0;
		self.sequence = 0;
		self.particles.clear();
		let duration = nonnegative(self.config.emission_duration);
		let rate = nonnegative(self.config.rate);
		let regular = (f64::from(duration) * f64::from(rate)).floor() as usize;
		let mut emitted = 0usize;
		// Merge streams in birth order so the storage budget does not privilege
		// scheduled bursts over earlier continuous emissions.
		for index in 0..self.config.bursts.len() {
			let burst = self.config.bursts[index];
			let birth = f64::from(nonnegative(burst.time));
			while emitted < regular && (emitted + 1) as f64 / f64::from(rate) <= birth {
				if self.particles.len() == self.config.capacity {
					return;
				}
				emitted += 1;
				self.emit(emitted as f64 / f64::from(rate), 1);
			}
			self.emit(birth, burst.count);
			if self.particles.len() == self.config.capacity {
				return;
			}
		}
		while emitted < regular && self.particles.len() < self.config.capacity {
			emitted += 1;
			self.emit(emitted as f64 / f64::from(rate), 1);
		}
	}

	fn emit(&mut self, birth: f64, count: usize) {
		for _ in 0..count.min(self.config.capacity.saturating_sub(self.particles.len())) {
			let seed = self
				.config
				.seed
				.wrapping_add(self.sequence.wrapping_mul(0x9e3779b97f4a7c15));
			self.sequence = self.sequence.wrapping_add(1);
			let life = sample(self.config.lifetime, random(seed, 0)).max(0.001);
			let speed = sample(self.config.speed, random(seed, 1));
			let angle = sample(self.config.angle, random(seed, 2));
			let color = if self.config.palette.is_empty() {
				self.config.color[0]
			} else {
				self.config.palette[(random(seed, 5) * self.config.palette.len() as f32) as usize
					% self.config.palette.len()]
			};
			self.particles.push(Particle {
				birth,
				life,
				position: Vec2::new(
					(random(seed, 3) * 2.0 - 1.0) * finite(self.config.spread[0]),
					(random(seed, 4) * 2.0 - 1.0) * finite(self.config.spread[1]),
				),
				velocity: Vec2::new(angle.cos() * speed, angle.sin() * speed),
				color,
				phase: random(seed, 6) * std::f32::consts::TAU,
			});
			self.end = self.end.max(birth + f64::from(life));
		}
	}

	/// Whether particles or scheduled births remain at this millisecond time.
	pub fn active(&self, now: f64, reduced: bool) -> bool {
		self.start.is_some_and(|start| {
			!self.particles.is_empty()
				&& now >= start
				&& now - start < if reduced { 150.0 } else { self.end * 1000.0 }
		})
	}

	/// Conservative local ink bounds for a finite run, including particle travel
	/// and antialiasing. The bound is stable during the run to avoid raster
	/// churn.
	pub fn ink_bounds(&self, content: gfx::Rect, now: f64, reduced: bool) -> Option<gfx::Rect> {
		if !self.active(now, reduced) {
			return None;
		}
		let center = Vec2::new(
			content.x + content.w * finite(self.config.origin.x),
			content.y + content.h * finite(self.config.origin.y),
		);
		if reduced {
			let radius = nonnegative(self.config.size[0]).max(3.0) * 0.5 + 1.0;
			return Some(gfx::Rect::new(
				center.x - radius,
				center.y - radius,
				radius * 2.0,
				radius * 2.0,
			));
		}
		let life = nonnegative(self.config.lifetime[0])
			.max(nonnegative(self.config.lifetime[1]))
			.max(0.001);
		let speed = finite(self.config.speed[0])
			.abs()
			.max(finite(self.config.speed[1]).abs());
		let radius =
			nonnegative(self.config.size[0]).max(nonnegative(self.config.size[1])) * 0.5 + 1.0;
		let extent = Size::new(
			finite(self.config.spread.x).abs()
				+ speed * life
				+ finite(self.config.gravity.x).abs() * life * life * 0.5
				+ radius,
			finite(self.config.spread.y).abs()
				+ speed * life
				+ finite(self.config.gravity.y).abs() * life * life * 0.5
				+ radius,
		);
		Some(gfx::Rect::from_origin_size(center - Vec2::from(extent), extent * 2.0))
	}

	/// Emits ordinary instanced scene primitives at `now` milliseconds. Returns
	/// whether the run remains active; CSS callers let their animation clock
	/// schedule frames rather than starting an implicit ambient loop.
	pub fn paint(
		&self,
		scene: &mut gfx::Scene,
		content: gfx::Rect,
		now: f64,
		reduced: bool,
	) -> bool {
		let Some(start) = self.start else {
			return false;
		};
		let elapsed = ((now - start) / 1000.0).max(0.0);
		if !self.active(now, reduced) {
			return false;
		}
		let center = Vec2::new(
			content.x + content.w * finite(self.config.origin.x),
			content.y + content.h * finite(self.config.origin.y),
		);
		if reduced {
			// A single stationary acknowledgement replaces large travel and
			// bursts.
			let size = nonnegative(self.config.size[0]).max(3.0);
			let mut color = self.config.color[0];
			color.0[3] *= (1.0 - elapsed as f32 / 0.15).clamp(0.0, 1.0);
			scene.fill(
				gfx::Rect::from_origin_size(center - size * 0.5, Size::new(size, size)),
				gfx::Radii::all(size * 0.5),
				&gfx::Paint::Solid(color),
			);
		} else if self.config.additive {
			// The same finite bound is used by capture and layer allocation.
			let Some(bounds) = self.ink_bounds(content, now, false) else {
				return false;
			};
			let mut layer = gfx::Layer::new(bounds);
			layer.blend = gfx::BlendMode::Plus;
			scene.push_layer(layer);
			self.draw_particles(scene, elapsed, center);
			scene.pop_layer();
		} else {
			self.draw_particles(scene, elapsed, center);
		}
		true
	}

	fn draw_particles(&self, scene: &mut gfx::Scene, elapsed: f64, center: Vec2) {
		for particle in &self.particles {
			if let Some((rect, radii, color)) = self.sample_particle(particle, elapsed, center) {
				scene.fill(rect, radii, &gfx::Paint::Solid(color));
			}
		}
	}

	fn sample_particle(
		&self,
		p: &Particle,
		elapsed: f64,
		center: Vec2,
	) -> Option<(gfx::Rect, gfx::Radii, Rgba)> {
		let age = (elapsed - p.birth) as f32;
		if age < 0.0 || age >= p.life {
			return None;
		}
		let progress = age / p.life;
		let size = sample(self.config.size, progress).max(0.0);
		let x = center.x
			+ p.position.x
			+ p.velocity.x * age
			+ 0.5 * finite(self.config.gravity.x) * age * age;
		let y = center.y
			+ p.position.y
			+ p.velocity.y * age
			+ 0.5 * finite(self.config.gravity.y) * age * age;
		let color = Rgba(std::array::from_fn(|i| {
			p.color.0[i] + (self.config.color[1].0[i] - p.color.0[i]) * progress
		}));
		let (width, height, radii) = match self.config.shape {
			ParticleShape::Disc => (size, size, gfx::Radii::all(size * 0.5)),
			ParticleShape::Confetti => {
				(size * (age * 12.0 + p.phase).cos().abs().max(0.12), size * 0.55, gfx::Radii::ZERO)
			},
		};
		Some((gfx::Rect::new(x - width * 0.5, y - height * 0.5, width, height), radii, color))
	}
}

const fn finite(value: f32) -> f32 {
	if value.is_finite() { value } else { 0.0 }
}
const fn nonnegative(value: f32) -> f32 {
	finite(value).max(0.0)
}
fn sample(range: [f32; 2], t: f32) -> f32 {
	finite(range[0]) + (finite(range[1]) - finite(range[0])) * t
}

// Counter-based SplitMix64: independent lanes keep all random choices stable
// without mutable RNG state tied to rendering or frame cadence.
fn random(seed: u64, lane: u64) -> f32 {
	let mut x = seed.wrapping_add(lane.wrapping_mul(0xd1b54a32d192ed03));
	x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
	x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
	(((x ^ (x >> 31)) >> 40) as f32) / 16_777_216.0
}

/// Seeded particle distribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleKind {
	/// Soft radial burst.
	Poof,
	/// Fast luminous sparks.
	Sparks,
	/// Tumbling colored pieces.
	Confetti,
}

/// The distribution keyword.
impl Display for ParticleKind {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		f.write_str(match self {
			Self::Poof => "poof",
			Self::Sparks => "sparks",
			Self::Confetti => "confetti",
		})
	}
}

/// Deterministic CSS particle emitter descriptor: a `-aiden-particles`
/// value other than `none`.
#[derive(Clone, Debug, PartialEq)]
pub struct Particles {
	/// Distribution preset.
	pub kind:     ParticleKind,
	/// Stable random seed.
	pub seed:     u32,
	/// Initial burst size.
	pub count:    u32,
	/// Lifetime in seconds.
	pub lifetime: f32,
	/// Downward acceleration in CSS px/second².
	pub gravity:  f32,
}

/// `particles(kind, seed, count, lifetime, gravity)`.
impl Display for Particles {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		write!(
			f,
			"particles({}, {}, {}, {}s, {})",
			self.kind, self.seed, self.count, self.lifetime, self.gravity
		)
	}
}

impl css::Native for Particles {
	/// Lifetime and gravity interpolate between runs of one distribution,
	/// seed and count; anything else flips discretely.
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		(self.kind == other.kind && self.seed == other.seed && self.count == other.count).then(|| {
			Self {
				kind:     self.kind,
				seed:     self.seed,
				count:    self.count,
				lifetime: lerp(self.lifetime, other.lifetime, t),
				gravity:  lerp(self.gravity, other.gravity, t),
			}
		})
	}

	/// Gravity is in CSS px: zoom scales it.
	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		self.gravity *= cx.zoom();
	}
}

/// `a` to `b` at `t`, as CSS interpolates numbers.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
	a + (b - a) * t
}

/// Parses `none | particles(<kind>, <seed>, <count> [, <lifetime>] [,
/// <gravity>])`.
fn parse(input: &mut Parser<'_>) -> PResult<Value> {
	if grammar::none(input) {
		return Ok(Value::Keyword(Keyword::None));
	}
	input.expect_function_matching("particles")?;
	let particles = input.parse_nested_block(|i| {
		let kind = match css_grammar::ident_lower(i)?.as_str() {
			"poof" => ParticleKind::Poof,
			"sparks" => ParticleKind::Sparks,
			"confetti" => ParticleKind::Confetti,
			_ => return invalid(aiden_i18n::tr!("css.particle-distribution")),
		};
		i.expect_comma()?;
		let seed = grammar::unsigned(i)?;
		i.expect_comma()?;
		let count = grammar::unsigned(i)?;
		let lifetime = if grammar::comma(i) {
			grammar::time(i, true)?
		} else {
			1.0
		};
		let gravity = if grammar::comma(i) {
			css_grammar::number(i)?
		} else {
			120.0
		};
		Ok(Particles { kind, seed, count, lifetime, gravity })
	})?;
	Ok(Value::Native(NativeValue::new(particles)))
}

/// `-aiden-particles`, registered by [`crate::Effects`].
static PROPERTY: OnceLock<Property> = OnceLock::new();
/// The particles extension, registered by [`crate::Effects`].
static EXTENSION: OnceLock<ExtensionId> = OnceLock::new();

/// `-aiden-particles` (registered by [`crate::Effects`]).
pub fn property() -> Property {
	*PROPERTY
		.get()
		.expect("`aiden_effects::Effects` registers `-aiden-particles`")
}

/// The descriptor `style` emits particles with; `None` for `none`.
pub fn of(style: &ComputedStyle) -> Option<&Particles> {
	style.get(property()).native::<Particles>()
}

/// Registers `-aiden-particles` and its element extension.
pub(crate) fn register() {
	let property = css::register_property(PropertyDesc {
		name:         "-aiden-particles",
		syntax:       Syntax::Native { parse, interpolate: None },
		initial:      "none",
		inherited:    false,
		animatable:   true,
		invalidation: Invalidation::Paint,
	});
	if PROPERTY.set(property).is_err() {
		unreachable!("`Effects` registers once");
	}
	let id = register_extension(ExtensionDesc {
		name:       "particles",
		properties: vec![property],
		paints:     Some(|style| of(style).is_some()),
		transforms: None,
		prepare:    None,
		finish:     None,
		create:     |_| -> Box<dyn ElementExtension> { Box::new(Extension::default()) },
	});
	if EXTENSION.set(id).is_err() {
		unreachable!("`Effects` registers once");
	}
}

/// The `-aiden-time` clock of `style`, in milliseconds.
fn css_time(style: &ComputedStyle) -> f64 {
	match style.get(crate::props::time()) {
		Value::Time(seconds) => f64::from(*seconds) * 1000.0,
		_ => 0.0,
	}
}

struct CssRun {
	parameters: Particles,
	tint:       Rgba,
	zoom:       f32,
	/// The preset's implicit geometry before zooming: spread (a vector), the
	/// speed interval and the size interval.
	spread:     Vec2,
	speed:      [f32; 2],
	size:       [f32; 2],
	system:     ParticleSystem,
}

impl CssRun {
	fn new(parameters: &Particles, tint: Rgba, zoom: f32) -> Self {
		let mut config = match parameters.kind {
			ParticleKind::Poof => ParticleConfig::poof(u64::from(parameters.seed)),
			ParticleKind::Sparks => ParticleConfig::sparks(u64::from(parameters.seed)),
			ParticleKind::Confetti => ParticleConfig::confetti(u64::from(parameters.seed)),
		};
		config.capacity = parameters.count as usize;
		let (spread, speed, size) = (config.spread, config.speed, config.size);
		let mut run = Self {
			parameters: parameters.clone(),
			tint,
			zoom,
			spread,
			speed,
			size,
			system: ParticleSystem::new(config),
		};
		run.update(parameters, tint, zoom);
		run
	}

	fn update(&mut self, parameters: &Particles, tint: Rgba, zoom: f32) {
		let config = &mut self.system.config;
		config.seed = u64::from(parameters.seed);
		config.capacity = parameters.count as usize;
		config.bursts[0].count = config.capacity;
		config.lifetime = [parameters.lifetime; 2];
		config.gravity = Vec2::new(0.0, parameters.gravity);
		// Authored gravity has already been normalized by the cascade. Only
		// the preset's implicit logical-pixel geometry still needs zoom.
		config.spread = self.spread * zoom;
		config.speed = self.speed.map(|value| value * zoom);
		config.size = self.size.map(|value| value * zoom);
		// CSS `color` is the explicit tint, including on confetti. The Rust
		// preset palette is not an independent hidden override of that property.
		config.palette.clear();
		let alpha = match parameters.kind {
			ParticleKind::Poof => 0.2,
			ParticleKind::Sparks | ParticleKind::Confetti => 1.0,
		};
		config.color = [
			Rgba::new(tint.0[0], tint.0[1], tint.0[2], tint.0[3] * alpha),
			Rgba::new(tint.0[0], tint.0[1], tint.0[2], 0.0),
		];
		if self.system.particles.capacity() < config.capacity {
			self
				.system
				.particles
				.reserve(config.capacity - self.system.particles.len());
		}
		self.parameters = parameters.clone();
		self.tint = tint;
		self.zoom = zoom;
		self.system.trigger(0.0);
	}
}

/// Sparse CSS particle runs by emitter. Plain documents allocate no map or
/// particle buffers; runs go with their owning nodes.
#[derive(Default)]
struct Runs {
	runs: Option<Box<HashMap<NodeId, CssRun>>>,
}

impl Runs {
	fn system(&mut self, node: NodeId, style: &ComputedStyle) -> Option<&ParticleSystem> {
		let Some(parameters) = of(style) else {
			self.remove(node);
			return None;
		};
		let tint = style.color(Property::Color);
		let zoom = style.zoom();
		let runs = self.runs.get_or_insert_default();
		let run = runs
			.entry(node)
			.or_insert_with(|| CssRun::new(parameters, tint, zoom));
		if run.parameters.kind != parameters.kind {
			*run = CssRun::new(parameters, tint, zoom);
		} else if run.parameters != *parameters || run.tint != tint || run.zoom != zoom {
			run.update(parameters, tint, zoom);
		}
		Some(&run.system)
	}

	fn remove(&mut self, node: NodeId) {
		if let Some(runs) = &mut self.runs {
			runs.remove(&node);
			if runs.is_empty() {
				self.runs = None;
			}
		}
	}
}

/// CSS particles as an element extension: holds the document's runs for its
/// tracked emitters.
#[derive(Default)]
struct Extension {
	/// Runs by emitter, built lazily while painting.
	runs: RefCell<Runs>,
}

impl ElementExtension for Extension {
	fn style_changed(
		&mut self,
		_doc: &mut Document,
		node: NodeId,
		style: &ComputedStyle,
	) -> Interest {
		if of(style).is_some() {
			Interest::Track
		} else {
			self.runs.get_mut().remove(node);
			Interest::Ignore
		}
	}

	/// Emits CSS-authored particles in the node's current local paint space.
	/// `-aiden-time` is the sole clock: CSS animations already request
	/// frames.
	fn paint(&self, cx: &mut PaintCx<'_>) {
		let reduced = cx.doc.reduced_motion;
		if let Some(system) = self.runs.borrow_mut().system(cx.node, cx.style) {
			system.paint(cx.scene, cx.content.raw(), css_time(cx.style), reduced);
		}
	}

	/// Finite local particle extent, to union with ordinary content before
	/// clipping or mapping the node's ink bounds into a capture/layer
	/// coordinate space.
	fn ink(
		&self,
		doc: &Document,
		node: NodeId,
		style: &ComputedStyle,
		content: gfx::Rect,
	) -> Option<gfx::Rect> {
		self
			.runs
			.borrow_mut()
			.system(node, style)
			.and_then(|system| system.ink_bounds(content, css_time(style), doc.reduced_motion))
	}

	fn removed(&mut self, _doc: &mut Document, node: NodeId) {
		self.runs.get_mut().remove(node);
	}
}

/// CSS particle queries on a [`Document`].
pub trait DocumentParticles {
	/// Visible particles produced by `-aiden-particles` at the current
	/// computed CSS clock. Returns zero before the node has painted or after
	/// removal.
	fn css_particle_count(&self, node: NodeId) -> usize;
}

impl DocumentParticles for Document {
	fn css_particle_count(&self, node: NodeId) -> usize {
		if !self.contains(node) {
			return 0;
		}
		let style = &self.node(node).style().computed;
		let Some(parameters) = of(style) else {
			return 0;
		};
		let Some(extension) = EXTENSION
			.get()
			.and_then(|&id| self.extension::<Extension>(id))
		else {
			return 0;
		};
		let runs = extension.runs.borrow();
		let Some(run) = runs.runs.as_ref().and_then(|runs| runs.get(&node)) else {
			return 0;
		};
		if run.parameters != *parameters {
			return 0;
		}
		run.system.live_count(css_time(style), self.reduced_motion)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn state(config: ParticleConfig) -> ParticleSystem {
		ParticleSystem {
			particles: Vec::with_capacity(config.capacity),
			config,
			start: None,
			end: 0.0,
			sequence: 0,
		}
	}

	#[test]
	fn css_lifetime_gravity_seed_count_and_tint_reach_the_shared_trajectory() {
		let mut parameters = Particles {
			kind:     ParticleKind::Sparks,
			seed:     42,
			count:    7,
			lifetime: 1.0,
			gravity:  0.0,
		};
		let tint = Rgba::new(0.2, 0.4, 0.8, 0.6);
		let mut run = CssRun::new(&parameters, tint, 1.0);
		assert_eq!(run.system.live_count(999.0, false), 7);
		assert_eq!(run.system.live_count(1000.0, false), 0);
		let before = run
			.system
			.sample_particle(&run.system.particles[0], 0.5, Vec2::splat(0.0))
			.unwrap();
		assert_eq!(before.2, Rgba::new(0.2, 0.4, 0.8, 0.3));
		parameters.gravity = 80.0;
		run.update(&parameters, tint, 1.0);
		let after = run
			.system
			.sample_particle(&run.system.particles[0], 0.5, Vec2::splat(0.0))
			.unwrap();
		assert!((after.0.y - before.0.y - 10.0).abs() < 0.0001);
		let velocity = run.system.particles[0].velocity;
		parameters.seed += 1;
		parameters.count = 3;
		run.update(&parameters, tint, 1.0);
		assert_ne!(run.system.particles[0].velocity, velocity);
		assert_eq!(run.system.live_count(0.0, false), 3);
		assert_eq!(run.system.live_count(-1.0, false), 0);
		assert_eq!(run.system.live_count(150.0, true), 0);
		let size = run.system.config.size;
		parameters.gravity = 160.0; // already zoom-normalized by the cascade
		run.update(&parameters, tint, 2.0);
		assert_eq!(run.system.config.size, size.map(|v| v * 2.0));
		assert_eq!(run.system.config.gravity, Vec2::new(0.0, 160.0));
		run.update(&parameters, tint, 1.0);
		assert_eq!(run.system.config.size, size);
	}

	#[test]
	fn partitioning_does_not_change_ballistics_and_completion_is_finite() {
		let mut run = state(ParticleConfig {
			rate: 10.0,
			emission_duration: 0.4,
			bursts: vec![ParticleBurst { time: 0.15, count: 2 }],
			lifetime: [0.5, 0.5],
			..ParticleConfig::default()
		});
		run.trigger(1000.0);
		assert_eq!(run.particles.len(), 6);
		assert_eq!(run.particles[0].birth, 0.1);
		let sample = run.sample_particle(&run.particles[0], 0.35, Vec2::splat(0.0));
		for t in [0.12, 0.2, 0.28] {
			let _ = run.sample_particle(&run.particles[0], t, Vec2::splat(0.0));
		}
		assert_eq!(sample, run.sample_particle(&run.particles[0], 0.35, Vec2::splat(0.0)));
		assert!(run.active(1899.0, false));
		assert!(!run.active(1901.0, false));
		assert!(!run.active(1150.0, true));
		run.trigger(1000.0);
		assert_eq!(sample, run.sample_particle(&run.particles[0], 0.35, Vec2::splat(0.0)));
	}
}
