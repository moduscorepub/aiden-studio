use std::{fmt, mem::discriminant, sync::Arc};

use aiden_math::Vec2;

use super::{PathBuilder, Scanner};

/// SVG path commands retained before conversion to drawing segments.
/// Coordinates are absolute, but shorthand curves, axis-aligned lines and arcs
/// retain their command identity for interpolation.
#[derive(Clone, Debug)]
pub struct PathData(Commands);

#[derive(Clone, Debug)]
enum Commands {
	Static(&'static [Command]),
	Shared(Arc<[Command]>),
}

impl PartialEq for PathData {
	fn eq(&self, other: &Self) -> bool {
		let (a, b) = (self.commands(), other.commands());
		std::ptr::eq(a, b) || a == b
	}
}

impl PathData {
	/// The absolute commands the stylesheet compiler embeds without serializing
	/// SVG text.
	#[doc(hidden)]
	pub fn commands(&self) -> &[Command] {
		match &self.0 {
			Commands::Static(commands) => commands,
			Commands::Shared(commands) => commands,
		}
	}

	/// Builds path data from commands already parsed by the stylesheet compiler.
	#[doc(hidden)]
	pub const fn from_static(commands: &'static [Command]) -> Self {
		Self(Commands::Static(commands))
	}

	/// Parses a complete SVG path-data string.
	pub fn parse(d: &str) -> Option<Self> {
		let mut commands = Vec::new();
		parse_commands(d, |cmd| commands.push(cmd)).then(|| Self(Commands::Shared(commands.into())))
	}

	/// Parses an SVG attribute, keeping the valid prefix before a syntax error.
	pub fn parse_prefix(d: &str) -> Option<Self> {
		let mut commands = Vec::new();
		parse_commands(d, |cmd| commands.push(cmd));
		(!commands.is_empty()).then(|| Self(Commands::Shared(commands.into())))
	}

	/// Appends the drawing geometry without going through path-data syntax.
	pub fn append_to(&self, out: &mut PathBuilder) {
		let mut pen = Pen::default();
		for &cmd in self.commands() {
			pen.draw(out, cmd);
		}
	}

	/// Interpolates identical command sequences. Other pairs animate discretely.
	pub fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		let (a, b) = (self.commands(), other.commands());
		if std::ptr::eq(a, b) {
			return Some(self.clone());
		}
		if a.len() != b.len() {
			return None;
		}
		let pairs = a.iter().zip(b);
		let equal = pairs.clone().try_fold(true, |equal, (a, b)| {
			(discriminant(a) == discriminant(b)).then(|| equal && a == b)
		})?;
		if equal || t == 0.0 {
			return Some(self.clone());
		}
		if t == 1.0 {
			return Some(other.clone());
		}
		Some(Self(Commands::Shared(pairs.map(|(&a, &b)| a.interpolate(b, t)).collect())))
	}
}

impl fmt::Display for PathData {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		use Command as C;
		for &cmd in self.commands() {
			match cmd {
				C::Move(p) => write!(f, "M{} {}", p.x, p.y),
				C::Line(p) => write!(f, "L{} {}", p.x, p.y),
				C::Horizontal(x) => write!(f, "H{x}"),
				C::Vertical(y) => write!(f, "V{y}"),
				C::Cubic(a, b, p) => write!(f, "C{} {} {} {} {} {}", a.x, a.y, b.x, b.y, p.x, p.y),
				C::SmoothCubic(b, p) => write!(f, "S{} {} {} {}", b.x, b.y, p.x, p.y),
				C::Quad(a, p) => write!(f, "Q{} {} {} {}", a.x, a.y, p.x, p.y),
				C::SmoothQuad(p) => write!(f, "T{} {}", p.x, p.y),
				C::Arc { radii, rotate, large, sweep, end } => write!(
					f,
					"A{} {} {rotate} {} {} {} {}",
					radii.x,
					radii.y,
					u8::from(large),
					u8::from(sweep),
					end.x,
					end.y
				),
				C::Close => f.write_str("Z"),
			}?;
		}
		Ok(())
	}
}

/// Absolute SVG commands retained by [`PathData`] for path interpolation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
	/// Start a subpath.
	Move(Vec2),
	/// Straight line to a point.
	Line(Vec2),
	/// Horizontal line to x.
	Horizontal(f32),
	/// Vertical line to y.
	Vertical(f32),
	/// Cubic curve with two control points and an endpoint.
	Cubic(Vec2, Vec2, Vec2),
	/// Cubic curve with a reflected first control point.
	SmoothCubic(Vec2, Vec2),
	/// Quadratic curve with a control point and endpoint.
	Quad(Vec2, Vec2),
	/// Quadratic curve with a reflected control point.
	SmoothQuad(Vec2),
	/// Rotated elliptical arc to an endpoint.
	Arc {
		/// Ellipse radii along its local axes.
		radii:  Vec2,
		/// Rotation of the ellipse's x axis.
		rotate: f32,
		/// Take the longer arc.
		large:  bool,
		/// Sweep in the positive-angle direction.
		sweep:  bool,
		/// Absolute endpoint.
		end:    Vec2,
	},
	/// Close the subpath.
	Close,
}

impl Command {
	fn interpolate(self, other: Self, t: f32) -> Self {
		let n = |a: f32, b: f32| if a == b { a } else { a * (1.0 - t) + b * t };
		let p = |a: Vec2, b: Vec2| Vec2::new(n(a.x, b.x), n(a.y, b.y));
		// SVG treats an interpolated arc flag as true whenever it is nonzero.
		let flag = |a, b| n(f32::from(u8::from(a)), f32::from(u8::from(b))) != 0.0;
		match (self, other) {
			(Self::Move(a), Self::Move(b)) => Self::Move(p(a, b)),
			(Self::Line(a), Self::Line(b)) => Self::Line(p(a, b)),
			(Self::Horizontal(a), Self::Horizontal(b)) => Self::Horizontal(n(a, b)),
			(Self::Vertical(a), Self::Vertical(b)) => Self::Vertical(n(a, b)),
			(Self::Cubic(a1, a2, a3), Self::Cubic(b1, b2, b3)) => {
				Self::Cubic(p(a1, b1), p(a2, b2), p(a3, b3))
			},
			(Self::SmoothCubic(a1, a2), Self::SmoothCubic(b1, b2)) => {
				Self::SmoothCubic(p(a1, b1), p(a2, b2))
			},
			(Self::Quad(a1, a2), Self::Quad(b1, b2)) => Self::Quad(p(a1, b1), p(a2, b2)),
			(Self::SmoothQuad(a), Self::SmoothQuad(b)) => Self::SmoothQuad(p(a, b)),
			(
				Self::Arc { radii, rotate, large, sweep, end },
				Self::Arc {
					radii: b_radii,
					rotate: b_rotate,
					large: b_large,
					sweep: b_sweep,
					end: b_end,
				},
			) => Self::Arc {
				radii:  p(radii, b_radii),
				rotate: n(rotate, b_rotate),
				large:  flag(large, b_large),
				sweep:  flag(sweep, b_sweep),
				end:    p(end, b_end),
			},
			(Self::Close, Self::Close) => Self::Close,
			_ => unreachable!("command compatibility was checked"),
		}
	}
}

/// Parses directly into a drawing builder, without retaining typed commands.
pub fn parse_into(d: &str, out: &mut PathBuilder) -> bool {
	let mut pen = Pen::default();
	parse_commands(d, |cmd| pen.draw(out, cmd))
}

fn parse_commands(d: &str, mut emit: impl FnMut(Command)) -> bool {
	use Command as C;
	let mut s = Scanner { b: d.as_bytes(), i: 0 };
	let mut cmd = 0u8;
	let mut cur = Vec2::ZERO;
	let mut start = Vec2::ZERO;
	let mut first = true;
	loop {
		s.skip_ws();
		let Some(&c) = s.b.get(s.i) else {
			return true;
		};
		if c.is_ascii_alphabetic() {
			cmd = c;
			s.i += 1;
		} else if cmd == 0
			|| matches!(cmd, b'Z' | b'z')
			|| !(c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
		{
			return false;
		} else if cmd == b'M' {
			cmd = b'L';
		} else if cmd == b'm' {
			cmd = b'l';
		}
		let data_start = s.i;
		let base = if cmd.is_ascii_lowercase() {
			cur
		} else {
			Vec2::ZERO
		};
		let mut read = || {
			Some(match cmd.to_ascii_uppercase() {
				b'M' => C::Move(base + s.point()?),
				b'L' => C::Line(base + s.point()?),
				b'H' => C::Horizontal(base.x + s.number()?),
				b'V' => C::Vertical(base.y + s.number()?),
				b'C' => C::Cubic(base + s.point()?, base + s.point()?, base + s.point()?),
				b'S' => C::SmoothCubic(base + s.point()?, base + s.point()?),
				b'Q' => C::Quad(base + s.point()?, base + s.point()?),
				b'T' => C::SmoothQuad(base + s.point()?),
				b'A' => C::Arc {
					radii:  s.point()?.abs(),
					rotate: s.number()?,
					large:  s.flag()?,
					sweep:  s.flag()?,
					end:    base + s.point()?,
				},
				b'Z' => C::Close,
				_ => return None,
			})
		};
		let Some(command) = read() else {
			return false;
		};
		if first && !matches!(command, C::Move(_)) {
			return false;
		}
		first = false;
		match command {
			C::Move(p) => {
				cur = p;
				start = p;
			},
			C::Horizontal(x) => cur.x = x,
			C::Vertical(y) => cur.y = y,
			C::Line(p)
			| C::Cubic(_, _, p)
			| C::SmoothCubic(_, p)
			| C::Quad(_, p)
			| C::SmoothQuad(p)
			| C::Arc { end: p, .. } => cur = p,
			C::Close => cur = start,
		}
		emit(command);
		// A separator comma can introduce another implicit command, not end
		// the data or precede an explicit command letter.
		if s.b.get(s.i).is_none_or(u8::is_ascii_alphabetic)
			&& s.b[data_start..s.i]
				.iter()
				.rfind(|b| !b.is_ascii_whitespace())
				== Some(&b',')
		{
			return false;
		}
	}
}

#[derive(Default)]
struct Pen {
	current: Vec2,
	start:   Vec2,
	cubic:   Option<Vec2>,
	quad:    Option<Vec2>,
}

impl Pen {
	fn draw(&mut self, out: &mut PathBuilder, cmd: Command) {
		use Command as C;
		let (mut cubic, mut quad) = (None, None);
		self.current = match cmd {
			C::Move(p) => {
				out.move_to(p);
				self.start = p;
				p
			},
			C::Line(p) => {
				out.line_to(p);
				p
			},
			C::Horizontal(x) => {
				let p = Vec2::new(x, self.current.y);
				out.line_to(p);
				p
			},
			C::Vertical(y) => {
				let p = Vec2::new(self.current.x, y);
				out.line_to(p);
				p
			},
			C::Cubic(a, b, p) => {
				out.cubic_to(a, b, p);
				cubic = Some(b);
				p
			},
			C::SmoothCubic(b, p) => {
				let a = self.cubic.map_or(self.current, |c| self.current * 2.0 - c);
				out.cubic_to(a, b, p);
				cubic = Some(b);
				p
			},
			C::Quad(a, p) => {
				out.quad_to(a, p);
				quad = Some(a);
				p
			},
			C::SmoothQuad(p) => {
				let a = self.quad.map_or(self.current, |c| self.current * 2.0 - c);
				out.quad_to(a, p);
				quad = Some(a);
				p
			},
			C::Arc { radii, rotate, large, sweep, end } => {
				out.arc(self.current, end, radii.x, radii.y, rotate, large, sweep);
				end
			},
			C::Close => {
				out.close();
				self.start
			},
		};
		self.cubic = cubic;
		self.quad = quad;
	}
}
