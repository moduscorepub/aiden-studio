//! The document vocabulary of the SVG evaluator.

macro_rules! attrs {
	($($variant:ident = $text:literal),* $(,)?) => {
		/// A name used by SVG geometry, resources, or text, with dense discriminants for interning.
		#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
		pub enum Attr {
			$(#[doc = concat!("`", $text, "`.")] $variant,)*
		}

		impl Attr {
			/// The spelling of each attribute, indexed by its discriminant.
			pub const TEXTS: &'static [&'static str] = &[$($text),*];

			/// Returns the XML spelling of this name.
			pub const fn text(self) -> &'static str { Self::TEXTS[self as usize] }

			const BY_NAME: [Option<Self>; 256] = {
				let mut table = [None; 256];
				$(
					let mut i = Self::name_bucket($text);
					while table[i].is_some() {
						i = (i + 1) & 255;
					}
					table[i] = Some(Self::$variant);
				)*
				table
			};

			const fn name_bucket(name: &str) -> usize {
				let bytes = name.as_bytes();
				let len = bytes.len();
				(bytes[0] as usize + 11 * len + 3 * bytes[len - 1] as usize) & 255
			}

			/// Looks up the exact spelling of an evaluator attribute.
			pub(super) fn from_name(name: &str) -> Option<Self> {
				if name.is_empty() {
					return None;
				}
				let mut i = Self::name_bucket(name);
				while let Some(attr) = Self::BY_NAME[i] {
					if attr.text() == name {
						return Some(attr);
					}
					i = (i + 1) & 255;
				}
				None
			}
		}

	};
}

attrs! {
	ClipPathUnits = "clipPathUnits",
	Cx = "cx",
	Cy = "cy",
	D = "d",
	Dx = "dx",
	Dy = "dy",
	Fx = "fx",
	Fy = "fy",
	Fr = "fr",
	GradientTransform = "gradientTransform",
	GradientUnits = "gradientUnits",
	Height = "height",
	Href = "href",
	MarkerHeight = "markerHeight",
	MarkerUnits = "markerUnits",
	MarkerWidth = "markerWidth",
	Mask = "mask",
	MaskContentUnits = "maskContentUnits",
	MaskUnits = "maskUnits",
	Offset = "offset",
	Orient = "orient",
	PathLength = "pathLength",
	PatternContentUnits = "patternContentUnits",
	PatternTransform = "patternTransform",
	PatternUnits = "patternUnits",
	Points = "points",
	PreserveAspectRatio = "preserveAspectRatio",
	R = "r",
	RefX = "refX",
	RefY = "refY",
	SpreadMethod = "spreadMethod",
	Transform = "transform",
	ViewBox = "viewBox",
	Width = "width",
	X = "x",
	X1 = "x1",
	X2 = "x2",
	XlinkHref = "xlink:href",
	XmlSpace = "xml:space",
	Y = "y",
	Y1 = "y1",
	Y2 = "y2",
	Amplitude = "amplitude",
	Azimuth = "azimuth",
	BaseFrequency = "baseFrequency",
	Bias = "bias",
	DiffuseConstant = "diffuseConstant",
	Divisor = "divisor",
	EdgeMode = "edgeMode",
	Elevation = "elevation",
	Exponent = "exponent",
	FilterUnits = "filterUnits",
	Id = "id",
	In = "in",
	In2 = "in2",
	Intercept = "intercept",
	K1 = "k1",
	K2 = "k2",
	K3 = "k3",
	K4 = "k4",
	KernelMatrix = "kernelMatrix",
	KernelUnitLength = "kernelUnitLength",
	LimitingConeAngle = "limitingConeAngle",
	Mode = "mode",
	NumOctaves = "numOctaves",
	Operator = "operator",
	Order = "order",
	Path = "path",
	PointsAtX = "pointsAtX",
	PointsAtY = "pointsAtY",
	PointsAtZ = "pointsAtZ",
	PreserveAlpha = "preserveAlpha",
	PrimitiveUnits = "primitiveUnits",
	Radius = "radius",
	RequiredExtensions = "requiredExtensions",
	Result = "result",
	Rotate = "rotate",
	Scale = "scale",
	Seed = "seed",
	Slope = "slope",
	SpecularConstant = "specularConstant",
	SpecularExponent = "specularExponent",
	StartOffset = "startOffset",
	StdDeviation = "stdDeviation",
	StitchTiles = "stitchTiles",
	SurfaceScale = "surfaceScale",
	SystemLanguage = "systemLanguage",
	TableValues = "tableValues",
	TargetX = "targetX",
	TargetY = "targetY",
	Type = "type",
	Values = "values",
	XChannelSelector = "xChannelSelector",
	YChannelSelector = "yChannelSelector",
	Z = "z",
	LengthAdjust = "lengthAdjust",
	Method = "method",
	Side = "side",
	TextLength = "textLength",
}

macro_rules! elements {
	($($variant:ident = $text:literal),* $(,)?) => {
		/// The kind of a node visible to an SVG host, independent of how the host stores tags.
		#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
		pub enum Element {
			$(#[doc = concat!("`", $text, "`.")] $variant,)*
			/// Unrecognized SVG element that participates in selecting a filter template's body.
			UnknownFilterPrimitive,
			/// Another element in the SVG namespace.
			Other,
			/// An element outside the SVG namespace.
			Foreign,
			/// A character data node.
			Characters,
			/// A node such as a comment, processing instruction, or document container.
			NonElement,
		}

		impl Element {
			/// The canonical SVG local name, or an empty string for a generic node kind.
			pub const fn name(self) -> &'static str {
				match self {
					$(Self::$variant => $text,)*
					_ => "",
				}
			}

			/// Looks up a named SVG element, folding ASCII case for CSS type selectors.
			pub const fn from_css_name(name: &str) -> Option<Self> {
				$(if name.eq_ignore_ascii_case($text) {
					return Some(Self::$variant);
				})*
				None
			}

			/// Identifies a case-sensitive local name in the SVG namespace.
			pub fn from_name(name: &str) -> Self {
				match name {
					$($text => Self::$variant,)*
					_ if name.starts_with("fe") => Self::UnknownFilterPrimitive,
					_ => Self::Other,
				}
			}
		}
	};
}

elements! {
	Svg = "svg",
	G = "g",
	A = "a",
	Switch = "switch",
	Use = "use",
	Symbol = "symbol",
	Rect = "rect",
	Circle = "circle",
	Ellipse = "ellipse",
	Line = "line",
	Polyline = "polyline",
	Polygon = "polygon",
	Path = "path",
	Image = "image",
	Text = "text",
	Tspan = "tspan",
	Tref = "tref",
	TextPath = "textPath",
	Defs = "defs",
	Marker = "marker",
	LinearGradient = "linearGradient",
	RadialGradient = "radialGradient",
	Stop = "stop",
	Pattern = "pattern",
	ClipPath = "clipPath",
	Mask = "mask",
	Filter = "filter",
	Title = "title",
	Desc = "desc",
	Style = "style",
	Metadata = "metadata",
	FeBlend = "feBlend",
	FeColorMatrix = "feColorMatrix",
	FeComponentTransfer = "feComponentTransfer",
	FeComposite = "feComposite",
	FeConvolveMatrix = "feConvolveMatrix",
	FeDiffuseLighting = "feDiffuseLighting",
	FeDisplacementMap = "feDisplacementMap",
	FeDistantLight = "feDistantLight",
	FeDropShadow = "feDropShadow",
	FeFlood = "feFlood",
	FeFuncA = "feFuncA",
	FeFuncB = "feFuncB",
	FeFuncG = "feFuncG",
	FeFuncR = "feFuncR",
	FeGaussianBlur = "feGaussianBlur",
	FeImage = "feImage",
	FeMerge = "feMerge",
	FeMergeNode = "feMergeNode",
	FeMorphology = "feMorphology",
	FeOffset = "feOffset",
	FePointLight = "fePointLight",
	FeSpecularLighting = "feSpecularLighting",
	FeSpotLight = "feSpotLight",
	FeTile = "feTile",
	FeTurbulence = "feTurbulence",
}

impl Element {
	pub(super) const fn filter_primitive(self) -> bool {
		matches!(
			self,
			Self::UnknownFilterPrimitive
				| Self::FeBlend
				| Self::FeColorMatrix
				| Self::FeComponentTransfer
				| Self::FeComposite
				| Self::FeConvolveMatrix
				| Self::FeDiffuseLighting
				| Self::FeDisplacementMap
				| Self::FeDistantLight
				| Self::FeDropShadow
				| Self::FeFlood
				| Self::FeFuncA
				| Self::FeFuncB
				| Self::FeFuncG
				| Self::FeFuncR
				| Self::FeGaussianBlur
				| Self::FeImage
				| Self::FeMerge
				| Self::FeMergeNode
				| Self::FeMorphology
				| Self::FeOffset
				| Self::FePointLight
				| Self::FeSpecularLighting
				| Self::FeSpotLight
				| Self::FeTile
				| Self::FeTurbulence
		)
	}
}
