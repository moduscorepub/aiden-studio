//! What paths and nodes draw with: inks, line styles, arrow tips, node
//! shapes and shadings, and the option values that set them.

use aiden_color::{Rgba8, xcolor};

use crate::geom::P;

/// Points per TeX unit that pgf's own defaults are written in.
pub(crate) const CM: f64 = 72.27 / 2.54;

/// A color: the theme's text color (TikZ's default black) at an opacity,
/// or a fixed color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ink {
	/// The text color (`currentColor`) at this opacity: `black`, and
	/// `black!p` as its tint.
	Fg(f32),
	/// A fixed color.
	Rgba(Rgba8),
}

impl Ink {
	/// The text color.
	pub const FG: Self = Self::Fg(1.0);

	/// Reads xcolor specification `spec` (`red`, `blue!30`, `red!50!black`),
	/// names in `aliases` (`\colorlet`, `\definecolor`) resolved first.
	pub fn parse(spec: &str, aliases: &[(String, Self)]) -> Option<Self> {
		let spec = spec.trim();
		if let Some((_, ink)) = aliases.iter().rev().find(|(name, _)| name == spec) {
			return Some(*ink);
		}
		// Black reads as the theme's text, its tints as that at an opacity,
		// so pictures stay legible in dark themes.
		match spec.strip_prefix("black") {
			Some("") => return Some(Self::FG),
			Some(tint) => {
				if let Some(p) = tint
					.strip_prefix('!')
					.and_then(|p| p.trim().parse::<f32>().ok())
				{
					return Some(Self::Fg((p / 100.0).clamp(0.0, 1.0)));
				}
			},
			None => {},
		}
		xcolor::parse(None, spec).map(Self::Rgba)
	}
}

/// How a path or node takes a color: not at all, in the current color
/// (`color=`), or in its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Use {
	/// Not drawn (filled).
	Off,
	/// In the current color.
	Current,
	/// In this color.
	Ink(Ink),
}

impl Use {
	/// The ink it paints with under current color `color`, if any.
	pub const fn ink(self, color: Ink) -> Option<Ink> {
		match self {
			Self::Off => None,
			Self::Current => Some(color),
			Self::Ink(ink) => Some(ink),
		}
	}
}

/// One length of a dash pattern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Dash {
	/// Points.
	Pt(f64),
	/// The line width (dots).
	LineWidth,
}

/// TikZ's named dash patterns (`dashed`, `densely dotted`, …) as on/off
/// lengths; `solid` has none.
pub(crate) fn named_dash(name: &str) -> Option<Vec<Dash>> {
	use Dash::{LineWidth as W, Pt};
	Some(match name {
		"solid" => Vec::new(),
		"dotted" => vec![W, Pt(2.0)],
		"densely dotted" => vec![W, Pt(1.0)],
		"loosely dotted" => vec![W, Pt(4.0)],
		"dashed" => vec![Pt(3.0), Pt(3.0)],
		"densely dashed" => vec![Pt(3.0), Pt(2.0)],
		"loosely dashed" => vec![Pt(3.0), Pt(6.0)],
		"dash dot" | "dashdotted" => vec![Pt(3.0), Pt(2.0), W, Pt(2.0)],
		"densely dash dot" | "densely dashdotted" => vec![Pt(3.0), Pt(1.0), W, Pt(1.0)],
		"loosely dash dot" | "loosely dashdotted" => vec![Pt(3.0), Pt(4.0), W, Pt(4.0)],
		"dash dot dot" | "dashdotdotted" => vec![Pt(3.0), Pt(2.0), W, Pt(2.0), W, Pt(2.0)],
		"densely dash dot dot" => vec![Pt(3.0), Pt(1.0), W, Pt(1.0), W, Pt(1.0)],
		"loosely dash dot dot" => vec![Pt(3.0), Pt(4.0), W, Pt(4.0), W, Pt(4.0)],
		_ => return None,
	})
}

/// TikZ's named line widths (`thin`, `very thick`, …) in points.
pub(crate) fn named_width(name: &str) -> Option<f64> {
	Some(match name {
		"ultra thin" => 0.1,
		"very thin" => 0.2,
		"thin" => 0.4,
		"semithick" => 0.6,
		"thick" => 0.8,
		"very thick" => 1.2,
		"ultra thick" => 1.6,
		_ => return None,
	})
}

/// TikZ's named opacities (`semitransparent`, …).
pub(crate) fn named_opacity(name: &str) -> Option<f64> {
	Some(match name {
		"opaque" => 1.0,
		"nearly opaque" => 0.75,
		"semitransparent" => 0.5,
		"nearly transparent" => 0.25,
		"very nearly transparent" => 0.1,
		"ultra nearly transparent" => 0.05,
		"transparent" => 0.0,
		_ => return None,
	})
}

/// An arrow tip's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TipKind {
	/// `>` and `<`: whatever `>=` names when the path is drawn.
	Default,
	/// TikZ's `to` (and `>` unless set): an open, curved Computer Modern
	/// head.
	To,
	/// `latex` / `Latex`: a filled triangle.
	Latex,
	/// `stealth` / `Stealth`: a filled dart.
	Stealth,
	/// `|` / `Bar`.
	Bar,
	/// `*` / `Circle` (`o`: open).
	Circle,
	/// `Square`.
	Square,
	/// `Diamond`.
	Diamond,
}

/// An arrow tip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tip {
	/// Its shape.
	pub kind:  TipKind,
	/// Drawn as an outline (`open`, `o`).
	pub open:  bool,
	/// Its length in points, or the default for the line width.
	pub len:   Option<f64>,
	/// Its width in points, or the default for its length.
	pub width: Option<f64>,
	/// A factor on both.
	pub scale: f64,
}

impl Tip {
	/// A tip of `kind` at its default size.
	pub const fn new(kind: TipKind) -> Self {
		Self { kind, open: false, len: None, width: None, scale: 1.0 }
	}
}

/// The tips one end of an arrow specification names (`>`, `>>`,
/// `{Stealth[length=3mm]}`, `latex`); `None` when it names something
/// else.
fn tips(spec: &str) -> Option<Vec<Tip>> {
	let mut out = Vec::new();
	let mut rest = spec.trim();
	while !rest.is_empty() {
		let (name, opts, after) = if let Some(group) = rest.strip_prefix('{') {
			let end = group.find('}')?;
			let inner = &group[..end];
			let (name, opts) = match inner.find('[') {
				Some(open) => (&inner[..open], inner[open + 1..].strip_suffix(']')),
				None => (inner, None),
			};
			(name.trim(), opts, &group[end + 1..])
		} else {
			// One tip name: a word (`latex`, `Stealth`, `triangle 45`) or a
			// symbol.
			let first = rest.chars().next()?;
			let len = if first.is_ascii_alphabetic() {
				rest
					.find(|c: char| !(c.is_ascii_alphanumeric() || c == ' '))
					.unwrap_or(rest.len())
			} else {
				first.len_utf8()
			};
			(rest[..len].trim(), None, &rest[len..])
		};
		let mut tip = match name {
			">" | "<" => Tip::new(TipKind::Default),
			"" => {
				rest = after.trim_start();
				continue;
			},
			name => tip_named(name)?,
		};
		for opt in opts.into_iter().flat_map(|o| o.split(',')) {
			let (key, value) = opt
				.split_once('=')
				.map_or_else(|| (opt.trim(), ""), |(k, v)| (k.trim(), v));
			let length = || crate::expr::eval(value).ok().map(|v| v.value);
			match key {
				"length" => tip.len = length(),
				"width" => tip.width = length(),
				"scale" => tip.scale = length().unwrap_or(1.0),
				"open" => tip.open = true,
				_ => {},
			}
		}
		out.push(tip);
		rest = after.trim_start();
	}
	Some(out)
}

/// The tip TikZ name `name` stands for.
fn tip_named(name: &str) -> Option<Tip> {
	let (kind, open) = match name {
		"to" | "To" | "Computer Modern Rightarrow" | "angle 45" | "angle 60" | "angle 90" => {
			(TipKind::To, false)
		},
		"latex" | "Latex" | "triangle 45" | "triangle 60" | "triangle 90" | "Triangle" => {
			(TipKind::Latex, false)
		},
		"latex'" | "open triangle 45" | "open triangle 60" | "open triangle 90" => {
			(TipKind::Latex, true)
		},
		"stealth" | "Stealth" | "stealth'" => (TipKind::Stealth, false),
		"|" | "Bar" | "bar" => (TipKind::Bar, false),
		"*" | "Circle" => (TipKind::Circle, false),
		"o" => (TipKind::Circle, true),
		"Square" | "square" => (TipKind::Square, false),
		"Diamond" | "diamond" => (TipKind::Diamond, false),
		_ => return None,
	};
	Some(Tip { open, ..Tip::new(kind) })
}

/// The start and end tips arrow specification `spec` (`->`, `<->`,
/// `latex-latex`, `-{Stealth[length=2mm]}`, `|<->|`) names; `None` when it
/// is no arrow specification.
pub(crate) fn arrows(spec: &str) -> Option<(Vec<Tip>, Vec<Tip>)> {
	// The dash separating the ends: the first one outside braces that does
	// not start a tip name.
	let b = spec.as_bytes();
	let mut depth = 0usize;
	let mut split = None;
	for (at, &c) in b.iter().enumerate() {
		match c {
			b'{' => depth += 1,
			b'}' => depth = depth.saturating_sub(1),
			b'-' if depth == 0 => {
				split = Some(at);
				break;
			},
			_ => {},
		}
	}
	let split = split?;
	let start = tips(&spec[..split])?;
	let end = tips(&spec[split + 1..])?;
	Some((start, end))
}

/// The tip `>=` value `spec` names (`stealth`, `latex`, `{Stealth[…]}`).
pub(crate) fn default_tip(spec: &str) -> Option<Tip> {
	tips(spec)?
		.first()
		.copied()
		.filter(|t| t.kind != TipKind::Default)
}

/// A node's outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShapeKind {
	/// The default box.
	Rectangle,
	/// A circle around the text.
	Circle,
	/// An ellipse around the text.
	Ellipse,
	/// A diamond around the text.
	Diamond,
	/// A point: `coordinate`, or the `coordinate` shape.
	Point,
}

impl ShapeKind {
	/// The shape named `name`.
	pub fn named(name: &str) -> Option<Self> {
		Some(match name {
			"rectangle" | "rounded rectangle" | "rectangle split" => Self::Rectangle,
			"circle" | "circle split" | "double circle" => Self::Circle,
			"ellipse" => Self::Ellipse,
			"diamond" => Self::Diamond,
			"coordinate" => Self::Point,
			_ => return None,
		})
	}
}

/// A gradient fill (`shade`, `left color=`, `ball color=`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shading {
	/// Along an axis, bottom to top or left to right, between its end
	/// colors through an optional middle one.
	Axis {
		/// The color at the bottom (left).
		from:       Ink,
		/// The color in the middle.
		mid:        Option<Ink>,
		/// The color at the top (right).
		to:         Ink,
		/// Left to right instead of bottom to top.
		horizontal: bool,
	},
	/// From an inner color at the center to an outer one.
	Radial {
		/// The center color.
		inner: Ink,
		/// The edge color.
		outer: Ink,
	},
	/// A lit sphere of this color.
	Ball(Ink),
}

/// What a path draws with: the graphic options in force.
#[derive(Clone, Debug)]
pub(crate) struct Style {
	/// The current color (`color=`, a bare color name).
	pub color:           Ink,
	/// Stroking.
	pub draw:            Use,
	/// Filling.
	pub fill:            Use,
	/// A shading instead of the fill.
	pub shade:           Option<Shading>,
	/// Node text color.
	pub text:            Use,
	/// Stroke width in points.
	pub line_width:      f64,
	/// The dash pattern, if dashed.
	pub dash:            Option<Vec<Dash>>,
	/// Where the dash pattern starts, in points.
	pub dash_phase:      f64,
	/// SVG line cap.
	pub cap:             &'static str,
	/// SVG line join.
	pub join:            &'static str,
	/// Stroke opacity.
	pub draw_opacity:    f64,
	/// Fill opacity.
	pub fill_opacity:    f64,
	/// Text opacity.
	pub text_opacity:    f64,
	/// Tips at the path's start.
	pub start_tips:      Vec<Tip>,
	/// Tips at the path's end.
	pub end_tips:        Vec<Tip>,
	/// What `>` and `<` stand for (`>=`).
	pub tip:             Tip,
	/// Shortening of the path's start and end, in points.
	pub shorten:         (f64, f64),
	/// The radius of rounded corners, if rounded.
	pub rounded:         Option<f64>,
	/// Even-odd filling.
	pub even_odd:        bool,
	/// Text size factor (`font=\small`, node `scale`).
	pub font_scale:      f64,
	/// Text font command wrapping node text (`\textbf`), if any.
	pub font:            Option<&'static str>,
	/// Node outline.
	pub shape:           ShapeKind,
	/// Inner separation (x, y) in points.
	pub inner_sep:       (f64, f64),
	/// Minimum width and height in points.
	pub min_size:        (f64, f64),
	/// The anchor a node is placed by.
	pub anchor:          Option<String>,
	/// A shift of the node from its placement on the canvas, in points
	/// (`above=2pt`, `xshift=`).
	pub node_shift:      P,
	/// Placement relative to another node (`right=of a`, `right of=a`).
	pub of:              Option<Of>,
	/// `node distance` (x, y) in points.
	pub node_distance:   (f64, f64),
	/// Centers are spaced by the node distance (`on grid`).
	pub on_grid:         bool,
	/// Position along the segment a node is on.
	pub pos:             Option<f64>,
	/// Nodes turn with their segment.
	pub sloped:          bool,
	/// Nodes go beside their segment: left of it, or right when swapped.
	pub auto:            Option<bool>,
	/// The node name (`name=`).
	pub name:            Option<String>,
	/// Labels (`label=`) of a node: their option text.
	pub labels:          Vec<String>,
	/// A node's own rotation (degrees).
	pub node_rotate:     f64,
	/// A node's own scale (x, y).
	pub node_scale:      (f64, f64),
	/// Nodes take the picture's transformation (`transform shape`).
	pub transform_shape: bool,
	/// Text alignment of multi-line nodes: -1 left, 0 center, 1 right.
	pub align:           i8,
	/// `to` and `edge` bend: out and in angles relative to the line.
	pub bend:            Option<f64>,
	/// `to` and `edge` absolute out angle.
	pub out:             Option<f64>,
	/// `to` and `edge` absolute in angle.
	pub in_:             Option<f64>,
	/// The control distance factor of curved `to` paths.
	pub looseness:       f64,
	/// A loop's (out, in) angles.
	pub looped:          Option<(f64, f64)>,
	/// Circle and arc radii (x, y) as written: the length or number.
	pub radius:          (Option<String>, Option<String>),
	/// Arc angles: start, end, delta.
	pub arc:             (Option<f64>, Option<f64>, Option<f64>),
	/// Grid step (x, y), each in points or units (`dim`).
	pub step:            ((f64, bool), (f64, bool)),
	/// Plot domain.
	pub domain:          (String, String),
	/// Plot samples.
	pub samples:         usize,
	/// Plot sample points (`samples at`).
	pub samples_at:      Option<String>,
	/// Plot variable name (without the backslash).
	pub variable:        String,
	/// Plot curve through the points: `Some(closed)`.
	pub smooth:          Option<bool>,
	/// Plot mark name.
	pub mark:            Option<String>,
	/// Plot mark radius in points.
	pub mark_size:       f64,
	/// Plot marks without the line.
	pub only_marks:      bool,
	/// The path clips (`\clip`, `clip`).
	pub clip:            bool,
	/// The path is the picture's bounding box (`use as bounding box`).
	pub bounding_box:    bool,
}

impl Default for Style {
	fn default() -> Self {
		Self {
			color:           Ink::FG,
			draw:            Use::Off,
			fill:            Use::Off,
			shade:           None,
			text:            Use::Current,
			line_width:      0.4,
			dash:            None,
			dash_phase:      0.0,
			cap:             "butt",
			join:            "miter",
			draw_opacity:    1.0,
			fill_opacity:    1.0,
			text_opacity:    1.0,
			start_tips:      Vec::new(),
			end_tips:        Vec::new(),
			tip:             Tip::new(TipKind::To),
			shorten:         (0.0, 0.0),
			rounded:         None,
			even_odd:        false,
			font_scale:      1.0,
			font:            None,
			shape:           ShapeKind::Rectangle,
			inner_sep:       (10.0 / 3.0, 10.0 / 3.0),
			min_size:        (1.0, 1.0),
			anchor:          None,
			node_shift:      P::ZERO,
			of:              None,
			node_distance:   (CM, CM),
			on_grid:         false,
			pos:             None,
			sloped:          false,
			auto:            None,
			name:            None,
			labels:          Vec::new(),
			node_rotate:     0.0,
			node_scale:      (1.0, 1.0),
			transform_shape: false,
			align:           0,
			bend:            None,
			out:             None,
			in_:             None,
			looseness:       1.0,
			looped:          None,
			radius:          (None, None),
			arc:             (None, None, None),
			step:            ((CM, true), (CM, true)),
			domain:          ("-5".to_owned(), "5".to_owned()),
			samples:         25,
			samples_at:      None,
			variable:        "x".to_owned(),
			smooth:          None,
			mark:            None,
			mark_size:       2.0,
			only_marks:      false,
			clip:            false,
			bounding_box:    false,
		}
	}
}

impl Style {
	/// The style a node starts from inside a path drawn with `self`: the
	/// current color, line and text options carry over; what the path does
	/// (drawing, filling, arrows, node placement) does not.
	pub fn for_node(&self) -> Self {
		Self {
			draw: Use::Off,
			fill: Use::Off,
			shade: None,
			start_tips: Vec::new(),
			end_tips: Vec::new(),
			shorten: (0.0, 0.0),
			pos: None,
			anchor: None,
			node_shift: P::ZERO,
			of: None,
			name: None,
			labels: Vec::new(),
			clip: false,
			bounding_box: false,
			..self.clone()
		}
	}
}

/// A node placed beside another (`right=of a`, the positioning library;
/// `right of=a`, the old form).
#[derive(Clone, Debug)]
pub(crate) struct Of {
	/// The direction: each component -1, 0 or 1.
	pub dir:     (f64, f64),
	/// The distances (x, y) in points, else the node distance.
	pub dist:    Option<(f64, f64)>,
	/// The other node's name.
	pub node:    String,
	/// The centers are the distance apart (the old form), not the
	/// facing borders.
	pub centers: bool,
}

/// The unit direction a placement word names (`above` → (0, 1), `below
/// left` → (-1, -1)) and the anchor a node so placed is placed by.
pub(crate) fn placement(word: &str) -> Option<((f64, f64), &'static str)> {
	Some(match word {
		"above" => ((0.0, 1.0), "south"),
		"below" => ((0.0, -1.0), "north"),
		"left" => ((-1.0, 0.0), "east"),
		"right" => ((1.0, 0.0), "west"),
		"above left" => ((-1.0, 1.0), "south east"),
		"above right" => ((1.0, 1.0), "south west"),
		"below left" => ((-1.0, -1.0), "north east"),
		"below right" => ((1.0, -1.0), "north west"),
		_ => return None,
	})
}

/// The anchor of a node placed in direction `dir` (its far side), by
/// angle: what `auto` and labels at an angle pick.
pub(crate) fn anchor_facing(dir: (f64, f64)) -> &'static str {
	let angle = dir.1.atan2(dir.0).to_degrees().rem_euclid(360.0);
	// Eight sectors of 45°, centered on the compass directions.
	match ((angle + 22.5) / 45.0) as u32 % 8 {
		0 => "west",
		1 => "south west",
		2 => "south",
		3 => "south east",
		4 => "east",
		5 => "north east",
		6 => "north",
		_ => "north west",
	}
}
