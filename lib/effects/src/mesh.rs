//! Triangle mesh images with interpolated vertex colors.
//!
//! `mesh-gradient(vertices(vertex(<color>, x y), …), triangles(triangle(i j
//! k), …))` produces an `<image>` using gfx's [`gfx::Mesh`] paint. Positions
//! are relative to the image tile; indices are exact unsigned 32-bit integers.
//!
//! Vertices animate
//! componentwise while the connectivity holds; a changed topology switches
//! discretely.

use std::{
	fmt::{self, Display, Formatter},
	sync::LazyLock,
};

use aiden_color::Rgba;
use aiden_math::Vec2;
use aiden_ui::{
	ComputedStyle, ImageFnId,
	css::{
		Absolutize, CssColor, Length, Native, NativeValue, PResult, Parser, Value,
		grammar as css_grammar, invalid, lerp_color,
	},
	gfx,
};

use crate::grammar;

/// One vertex of a colored mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshVertex {
	/// Straight sRGB vertex color.
	pub color:    Rgba,
	/// Local vertex coordinates.
	pub position: [Length; 2],
}

/// `mesh-gradient()`'s arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshGradient {
	/// Vertex data.
	pub vertices:  Vec<MeshVertex>,
	/// Zero-based triangle indices in painter order.
	pub triangles: Vec<[u32; 3]>,
}

/// `vertex(color, x y)`.
impl Display for MeshVertex {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		let [x, y] = &self.position;
		write!(f, "vertex({}, {x} {y})", CssColor(self.color))
	}
}

/// `vertices(…), triangles(triangle(i j k), …)` (what `mesh-gradient(…)`
/// holds).
impl Display for MeshGradient {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		f.write_str("vertices(")?;
		for (n, vertex) in self.vertices.iter().enumerate() {
			if n > 0 {
				f.write_str(", ")?;
			}
			write!(f, "{vertex}")?;
		}
		f.write_str("), triangles(")?;
		for (n, [i, j, k]) in self.triangles.iter().enumerate() {
			if n > 0 {
				f.write_str(", ")?;
			}
			write!(f, "triangle({i} {j} {k})")?;
		}
		f.write_str(")")
	}
}

impl Native for MeshGradient {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		(self.vertices.len() == other.vertices.len() && self.triangles == other.triangles).then(
			|| Self {
				vertices:  self
					.vertices
					.iter()
					.zip(&other.vertices)
					.map(|(a, b)| MeshVertex {
						color:    lerp_color(a.color, b.color, t),
						position: crate::lengths(&a.position, &b.position, t),
					})
					.collect(),
				triangles: self.triangles.clone(),
			},
		)
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		for vertex in &mut self.vertices {
			vertex.position.iter_mut().for_each(|l| cx.length(l));
		}
	}
}

/// `mesh-gradient()`.
static ID: LazyLock<ImageFnId> =
	LazyLock::new(|| aiden_ui::register_image_fn("mesh-gradient", parse, to_gfx));

/// Registers `mesh-gradient()`.
pub(crate) fn register() {
	LazyLock::force(&ID);
}

/// Parses the vertices and triangles.
fn parse(i: &mut Parser<'_>) -> PResult<Vec<Value>> {
	i.expect_function_matching("vertices")?;
	let vertices = i.parse_nested_block(|i| {
		i.parse_comma_separated(|i| {
			i.expect_function_matching("vertex")?;
			i.parse_nested_block(|i| {
				let color = css_grammar::color(i)?;
				i.expect_comma()?;
				Ok(MeshVertex { color, position: grammar::pair(i)? })
			})
		})
	})?;
	i.expect_comma()?;
	i.expect_function_matching("triangles")?;
	let triangles = i.parse_nested_block(|i| {
		i.parse_comma_separated(|i| {
			i.expect_function_matching("triangle")?;
			i.parse_nested_block(|i| {
				Ok([grammar::unsigned(i)?, grammar::unsigned(i)?, grammar::unsigned(i)?])
			})
		})
	})?;
	if vertices.len() < 3
		|| triangles.is_empty()
		|| triangles.iter().any(|t| {
			t.iter().any(|&n| n as usize >= vertices.len())
				|| t[0] == t[1]
				|| t[1] == t[2]
				|| t[0] == t[2]
		}) {
		return invalid(aiden_i18n::tr!("css.mesh-topology"));
	}
	Ok(vec![Value::Native(NativeValue::new(MeshGradient { vertices, triangles }))])
}

/// The mesh over a `w` × `h` tile.
fn to_gfx(style: &ComputedStyle, args: &[Value], size: gfx::Size) -> Option<gfx::Paint> {
	let (w, h) = (size.w, size.h);
	let mesh = args.first()?.native::<MeshGradient>()?;
	let cx = style.length_context(w);
	let cy = style.length_context(h);
	Some(gfx::Paint::Mesh(gfx::Mesh {
		vertices:  mesh
			.vertices
			.iter()
			.map(|v| gfx::MeshVertex {
				position: Vec2::new(v.position[0].resolve(&cx), v.position[1].resolve(&cy)),
				color:    v.color,
			})
			.collect::<Vec<_>>()
			.into(),
		triangles: mesh.triangles.clone().into(),
		tile:      None,
	}))
}
