//! XPM (`XPM3`, X11 Pixmap): C string-array format starting with `/* XPM */`,
//! supporting multi-character pixel keys (`cpp`), `c`/`g`/`g4`/`m`/`s` visual
//! keys, hex colors (`#RGB`, `#RRGGBB`, `#RRRGGGBBB`, `#RRRRGGGGBBBB`),
//! `rgb:R/G/B`, transparent `None`, and standard X11 named colors.

use aiden_color::Rgba8;

use crate::{
	Bitmap, ColorType, Error, Format, Info, Limits, decode::admit, info::still, malformed,
};

/// Maximum supported characters per pixel (`cpp`).
const MAX_CPP: usize = 64;

/// Whether `bytes` start with `/* XPM */` (allowing a leading UTF-8 BOM and
/// ASCII whitespace).
pub fn sniff(bytes: &[u8]) -> bool {
	let rest = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	let rest = rest.trim_ascii_start();
	rest.starts_with(b"/* XPM */")
}

/// Parsed values string (`"width height num_colors cpp ..."`).
#[derive(Clone, Copy, Debug)]
struct Values {
	width:      usize,
	height:     usize,
	num_colors: usize,
	cpp:        usize,
}

impl Values {
	fn parse(line: &[u8]) -> Result<Self, Error> {
		let text = std::str::from_utf8(line).map_err(|_| malformed("non-UTF-8 XPM values string"))?;
		let mut parts = text.split_ascii_whitespace();
		let mut next_usize = || -> Result<usize, Error> {
			parts
				.next()
				.ok_or_else(|| malformed("truncated XPM values string"))?
				.parse::<usize>()
				.map_err(|_| malformed("invalid integer in XPM values string"))
		};
		let width = next_usize()?;
		let height = next_usize()?;
		let num_colors = next_usize()?;
		let cpp = next_usize()?;
		if num_colors == 0 || cpp == 0 || cpp > MAX_CPP {
			return Err(malformed("invalid XPM color count or chars-per-pixel"));
		}
		Ok(Self { width, height, num_colors, cpp })
	}
}

/// The header's metadata.
pub fn info(bytes: &[u8]) -> Result<Info, Error> {
	let mut strings = Strings::new(bytes)?;
	let first = strings
		.next_string()?
		.ok_or_else(|| malformed("XPM missing values string"))?;
	let values = Values::parse(&first)?;
	let (Ok(width), Ok(height)) = (u32::try_from(values.width), u32::try_from(values.height)) else {
		return Err(Error::TooLarge);
	};
	Ok(still(Format::Xpm, width, height, 8, ColorType::Indexed))
}

/// Decodes the image.
pub fn decode(bytes: &[u8], limits: Limits) -> Result<Bitmap, Error> {
	let mut strings = Strings::new(bytes)?;
	let first = strings
		.next_string()?
		.ok_or_else(|| malformed("XPM missing values string"))?;
	let values = Values::parse(&first)?;
	let (width, height) = admit(values.width, values.height, limits)?;

	// Every color entry requires at least `cpp + 4` bytes in the source text.
	let max_possible_colors = bytes.len() / (values.cpp + 4).max(1);
	if values.num_colors > max_possible_colors {
		return Err(malformed("XPM color table exceeds file size"));
	}

	let mut single = [None; 256];
	let mut multi: Vec<(Vec<u8>, Rgba8)> = if values.cpp == 1 {
		Vec::new()
	} else {
		Vec::with_capacity(values.num_colors)
	};

	for _ in 0..values.num_colors {
		let entry = strings
			.next_string()?
			.ok_or_else(|| malformed("truncated XPM color table"))?;
		if entry.len() < values.cpp {
			return Err(malformed("XPM color entry shorter than chars-per-pixel"));
		}
		let (key, spec) = entry.split_at(values.cpp);
		let color = parse_color_entry(spec)?;
		if values.cpp == 1 {
			single[usize::from(key[0])] = Some(color);
		} else {
			multi.push((key.to_vec(), color));
		}
	}

	if values.cpp > 1 {
		multi.sort_unstable_by(|a, b| a.0.cmp(&b.0));
	}

	let count = values
		.width
		.checked_mul(values.height)
		.ok_or(Error::TooLarge)?;
	let row_len = values
		.width
		.checked_mul(values.cpp)
		.ok_or(Error::TooLarge)?;
	if count > bytes.len() / values.cpp {
		return Err(malformed("truncated XPM pixel rows"));
	}
	let mut pixels = Vec::with_capacity(count);

	for _ in 0..values.height {
		let row = strings
			.next_string()?
			.ok_or_else(|| malformed("truncated XPM pixel rows"))?;
		if row.len() != row_len {
			return Err(malformed("XPM pixel row length mismatch"));
		}
		if values.cpp == 1 {
			for &b in &row {
				let color =
					single[usize::from(b)].ok_or_else(|| malformed("unknown pixel key in XPM"))?;
				pixels.push(color);
			}
		} else {
			for chunk in row.chunks_exact(values.cpp) {
				let idx = multi
					.binary_search_by(|(k, _)| k.as_slice().cmp(chunk))
					.map_err(|_| malformed("unknown pixel key in XPM"))?;
				pixels.push(multi[idx].1);
			}
		}
	}

	Ok(Bitmap { width, height, pixels })
}

/// Cursor yielding the unescaped C string literals inside an XPM array.
struct Strings<'a> {
	bytes: &'a [u8],
	at:    usize,
}

impl<'a> Strings<'a> {
	fn new(bytes: &'a [u8]) -> Result<Self, Error> {
		if !sniff(bytes) {
			return Err(malformed("not an XPM image"));
		}
		let mut at = if bytes.starts_with(b"\xef\xbb\xbf") {
			3
		} else {
			0
		};
		// Skip past `/* XPM */` and find the opening `{` of the string array.
		while at < bytes.len() {
			skip_ws_and_comments(bytes, &mut at)?;
			match bytes.get(at) {
				Some(b'{') => {
					at += 1;
					return Ok(Self { bytes, at });
				},
				Some(_) => at += 1,
				None => break,
			}
		}
		Err(malformed("XPM missing array brace"))
	}

	fn next_string(&mut self) -> Result<Option<Vec<u8>>, Error> {
		loop {
			skip_ws_and_comments(self.bytes, &mut self.at)?;
			match self.bytes.get(self.at) {
				Some(b',') => self.at += 1,
				Some(b'"') => {
					self.at += 1;
					let mut out = Vec::new();
					loop {
						let &b = self
							.bytes
							.get(self.at)
							.ok_or_else(|| malformed("unterminated XPM string"))?;
						self.at += 1;
						match b {
							b'"' => return Ok(Some(out)),
							b'\\' => {
								let &esc = self
									.bytes
									.get(self.at)
									.ok_or_else(|| malformed("truncated XPM escape"))?;
								self.at += 1;
								let decoded = match esc {
									b'n' => b'\n',
									b'r' => b'\r',
									b't' => b'\t',
									other => other,
								};
								out.push(decoded);
							},
							other => out.push(other),
						}
					}
				},
				Some(b'}') | None => return Ok(None),
				Some(_) => return Err(malformed("unexpected token in XPM array")),
			}
		}
	}
}

fn skip_ws_and_comments(bytes: &[u8], at: &mut usize) -> Result<(), Error> {
	loop {
		while let Some(&b) = bytes.get(*at) {
			if b.is_ascii_whitespace() {
				*at += 1;
			} else {
				break;
			}
		}
		if bytes.get(*at..*at + 2) == Some(b"/*") {
			*at += 2;
			let mut closed = false;
			while *at + 1 < bytes.len() {
				if &bytes[*at..*at + 2] == b"*/" {
					*at += 2;
					closed = true;
					break;
				}
				*at += 1;
			}
			if !closed {
				return Err(malformed("unterminated comment in XPM"));
			}
		} else if bytes.get(*at..*at + 2) == Some(b"//") {
			*at += 2;
			while let Some(&b) = bytes.get(*at) {
				*at += 1;
				if b == b'\n' {
					break;
				}
			}
		} else {
			return Ok(());
		}
	}
}

/// Parses the `<key> <color>` pairs following the `cpp` pixel key bytes.
fn parse_color_entry(spec: &[u8]) -> Result<Rgba8, Error> {
	let text =
		std::str::from_utf8(spec).map_err(|_| malformed("non-UTF-8 XPM color specification"))?;
	let tokens: Vec<&str> = text.split_ascii_whitespace().collect();

	// Visual priority: c (color) > g (grayscale) > g4 (4-level gray) > m (mono).
	let mut best: Option<(u8, Rgba8)> = None;
	let mut i = 0;
	while i < tokens.len() {
		let key = tokens[i];
		let priority = match key {
			"c" => Some(4u8),
			"g" => Some(3u8),
			"g4" => Some(2u8),
			"m" => Some(1u8),
			"s" => Some(0u8),
			_ => None,
		};
		let Some(prio) = priority else {
			i += 1;
			continue;
		};
		i += 1;
		let val_start = i;
		while i < tokens.len() && !matches!(tokens[i], "c" | "g" | "g4" | "m" | "s") {
			i += 1;
		}
		if prio == 0 || val_start == i {
			continue;
		}
		let value = tokens[val_start..i].join(" ");
		if let Some(color) = parse_color(&value)
			&& best.is_none_or(|(best_prio, _)| prio > best_prio)
		{
			best = Some((prio, color));
		}
	}

	best
		.map(|(_, color)| color)
		.ok_or_else(|| malformed("unrecognized XPM color specification"))
}

/// Parses a single XPM color value: `None`, `#RGB`/`#RRGGBB`/`#RRRGGGBBB`/
/// `#RRRRGGGGBBBB`, `rgb:R/G/B`, or an X11 color name.
fn parse_color(value: &str) -> Option<Rgba8> {
	let trimmed = value.trim();
	if trimmed.eq_ignore_ascii_case("none") {
		return Some(Rgba8::TRANSPARENT);
	}
	if let Some(hex) = trimmed.strip_prefix('#') {
		return parse_hex_color(hex);
	}
	if let Some(rest) = trimmed
		.as_bytes()
		.get(..4)
		.filter(|p| p.eq_ignore_ascii_case(b"rgb:"))
		.and_then(|_| trimmed.get(4..))
	{
		return parse_rgb_colon(rest);
	}
	parse_named_color(trimmed)
}

fn parse_hex_color(hex: &str) -> Option<Rgba8> {
	if !hex.is_ascii() {
		return None;
	}
	let channel = |s: &str| -> Option<u8> {
		let v = u16::from_str_radix(s, 16).ok()?;
		Some(match s.len() {
			1 => (v as u8) * 17,
			2 => v as u8,
			3 => (v >> 4) as u8,
			4 => (v >> 8) as u8,
			_ => return None,
		})
	};
	let step = match hex.len() {
		3 => 1,
		6 => 2,
		9 => 3,
		12 => 4,
		_ => return None,
	};
	let r = channel(&hex[..step])?;
	let g = channel(&hex[step..2 * step])?;
	let b = channel(&hex[2 * step..3 * step])?;
	Some(Rgba8([r, g, b, 255]))
}

fn parse_rgb_colon(spec: &str) -> Option<Rgba8> {
	let mut parts = spec.split('/');
	let mut ch = || -> Option<u8> {
		let s = parts.next()?;
		if !(1..=4).contains(&s.len()) {
			return None;
		}
		let v = u16::from_str_radix(s, 16).ok()?;
		Some(match s.len() {
			1 => (v as u8) * 17,
			2 => v as u8,
			3 => (v >> 4) as u8,
			4 => (v >> 8) as u8,
			_ => return None,
		})
	};
	let (r, g, b) = (ch()?, ch()?, ch()?);
	if parts.next().is_some() {
		return None;
	}
	Some(Rgba8([r, g, b, 255]))
}

fn parse_named_color(name: &str) -> Option<Rgba8> {
	let mut norm = String::with_capacity(name.len());
	for b in name.bytes() {
		if !b.is_ascii_whitespace() {
			norm.push(char::from(b.to_ascii_lowercase()));
		}
	}
	let norm = norm.replace("grey", "gray");
	if let Some(num) = norm.strip_prefix("gray")
		&& !num.is_empty()
		&& let Ok(pct) = num.parse::<u32>()
		&& pct <= 100
	{
		let v = ((pct * 255 + 50) / 100) as u8;
		return Some(Rgba8([v, v, v, 255]));
	}
	let idx = X11_COLORS
		.binary_search_by_key(&norm.as_str(), |&(k, _)| k)
		.ok()?;
	let [r, g, b] = X11_COLORS[idx].1;
	Some(Rgba8([r, g, b, 255]))
}

/// Standard X11 `rgb.txt` + CSS named colors, lowercase without spaces and
/// using `gray` spelling, sorted lexicographically for binary search.
const X11_COLORS: &[(&str, [u8; 3])] = &[
	("aliceblue", [240, 248, 255]),
	("antiquewhite", [250, 235, 215]),
	("aqua", [0, 255, 255]),
	("aquamarine", [127, 255, 212]),
	("azure", [240, 255, 255]),
	("beige", [245, 245, 220]),
	("bisque", [255, 228, 196]),
	("black", [0, 0, 0]),
	("blanchedalmond", [255, 235, 205]),
	("blue", [0, 0, 255]),
	("blueviolet", [138, 43, 226]),
	("brown", [165, 42, 42]),
	("burlywood", [222, 184, 135]),
	("cadetblue", [95, 158, 160]),
	("chartreuse", [127, 255, 0]),
	("chocolate", [210, 105, 30]),
	("coral", [255, 127, 80]),
	("cornflowerblue", [100, 149, 237]),
	("cornsilk", [255, 248, 220]),
	("crimson", [220, 20, 60]),
	("cyan", [0, 255, 255]),
	("darkblue", [0, 0, 139]),
	("darkcyan", [0, 139, 139]),
	("darkgoldenrod", [184, 134, 11]),
	("darkgray", [169, 169, 169]),
	("darkgreen", [0, 100, 0]),
	("darkkhaki", [189, 183, 107]),
	("darkmagenta", [139, 0, 139]),
	("darkolivegreen", [85, 107, 47]),
	("darkorange", [255, 140, 0]),
	("darkorchid", [153, 50, 204]),
	("darkred", [139, 0, 0]),
	("darksalmon", [233, 150, 122]),
	("darkseagreen", [143, 188, 143]),
	("darkslateblue", [72, 61, 139]),
	("darkslategray", [47, 79, 79]),
	("darkturquoise", [0, 206, 209]),
	("darkviolet", [148, 0, 211]),
	("deeppink", [255, 20, 147]),
	("deepskyblue", [0, 191, 255]),
	("dimgray", [105, 105, 105]),
	("dodgerblue", [30, 144, 255]),
	("firebrick", [178, 34, 34]),
	("floralwhite", [255, 250, 240]),
	("forestgreen", [34, 139, 34]),
	("fuchsia", [255, 0, 255]),
	("gainsboro", [220, 220, 220]),
	("ghostwhite", [248, 248, 255]),
	("gold", [255, 215, 0]),
	("goldenrod", [218, 165, 32]),
	("gray", [190, 190, 190]),
	("green", [0, 255, 0]),
	("greenyellow", [173, 255, 47]),
	("honeydew", [240, 255, 240]),
	("hotpink", [255, 105, 180]),
	("indianred", [205, 92, 92]),
	("indigo", [75, 0, 130]),
	("ivory", [255, 255, 240]),
	("khaki", [240, 230, 140]),
	("lavender", [230, 230, 250]),
	("lavenderblush", [255, 240, 245]),
	("lawngreen", [124, 252, 0]),
	("lemonchiffon", [255, 250, 205]),
	("lightblue", [173, 216, 230]),
	("lightcoral", [240, 128, 128]),
	("lightcyan", [224, 255, 255]),
	("lightgoldenrod", [238, 221, 130]),
	("lightgoldenrodyellow", [250, 250, 210]),
	("lightgray", [211, 211, 211]),
	("lightgreen", [144, 238, 144]),
	("lightpink", [255, 182, 193]),
	("lightsalmon", [255, 160, 122]),
	("lightseagreen", [32, 178, 170]),
	("lightskyblue", [135, 206, 250]),
	("lightslateblue", [132, 112, 255]),
	("lightslategray", [119, 136, 153]),
	("lightsteelblue", [176, 196, 222]),
	("lightyellow", [255, 255, 224]),
	("lime", [0, 255, 0]),
	("limegreen", [50, 205, 50]),
	("linen", [250, 240, 230]),
	("magenta", [255, 0, 255]),
	("maroon", [176, 48, 96]),
	("mediumaquamarine", [102, 205, 170]),
	("mediumblue", [0, 0, 205]),
	("mediumorchid", [186, 85, 211]),
	("mediumpurple", [147, 112, 219]),
	("mediumseagreen", [60, 179, 113]),
	("mediumslateblue", [123, 104, 238]),
	("mediumspringgreen", [0, 250, 154]),
	("mediumturquoise", [72, 209, 204]),
	("mediumvioletred", [199, 21, 133]),
	("midnightblue", [25, 25, 112]),
	("mintcream", [245, 255, 250]),
	("mistyrose", [255, 228, 225]),
	("moccasin", [255, 228, 181]),
	("navajowhite", [255, 222, 173]),
	("navy", [0, 0, 128]),
	("navyblue", [0, 0, 128]),
	("oldlace", [253, 245, 230]),
	("olive", [128, 128, 0]),
	("olivedrab", [107, 142, 35]),
	("orange", [255, 165, 0]),
	("orangered", [255, 69, 0]),
	("orchid", [218, 112, 214]),
	("palegoldenrod", [238, 232, 170]),
	("palegreen", [152, 251, 152]),
	("paleturquoise", [175, 238, 238]),
	("palevioletred", [219, 112, 147]),
	("papayawhip", [255, 239, 213]),
	("peachpuff", [255, 218, 185]),
	("peru", [205, 133, 63]),
	("pink", [255, 192, 203]),
	("plum", [221, 160, 221]),
	("powderblue", [176, 224, 230]),
	("purple", [160, 32, 240]),
	("rebeccapurple", [102, 51, 153]),
	("red", [255, 0, 0]),
	("rosybrown", [188, 143, 143]),
	("royalblue", [65, 105, 225]),
	("saddlebrown", [139, 69, 19]),
	("salmon", [250, 128, 114]),
	("sandybrown", [244, 164, 96]),
	("seagreen", [46, 139, 87]),
	("seashell", [255, 245, 238]),
	("sienna", [160, 82, 45]),
	("silver", [192, 192, 192]),
	("skyblue", [135, 206, 235]),
	("slateblue", [106, 90, 205]),
	("slategray", [112, 128, 144]),
	("snow", [255, 250, 250]),
	("springgreen", [0, 255, 127]),
	("steelblue", [70, 130, 180]),
	("tan", [210, 180, 140]),
	("teal", [0, 128, 128]),
	("thistle", [216, 191, 216]),
	("tomato", [255, 99, 71]),
	("turquoise", [64, 224, 208]),
	("violet", [238, 130, 238]),
	("violetred", [208, 32, 144]),
	("wheat", [245, 222, 179]),
	("white", [255, 255, 255]),
	("whitesmoke", [245, 245, 245]),
	("yellow", [255, 255, 0]),
	("yellowgreen", [154, 205, 50]),
];

#[cfg(test)]
mod tests {
	use super::*;
	use crate::decode;

	#[test]
	fn x11_color_table_is_sorted() {
		for pair in X11_COLORS.windows(2) {
			assert!(pair[0].0 < pair[1].0, "{} >= {}", pair[0].0, pair[1].0);
		}
	}

	#[test]
	fn decodes_named_hex_and_transparent_colors() {
		let xpm = br#"/* XPM */
static char * icon_xpm[] = {
"3 2 6 1",
"  c None",
"r c #f00",
"g c #00ff00",
"b c #00000000ffff",
"n s bg c light blue m white",
"y c grey50",
"rgb",
" ny"
};"#;
		assert_eq!(Format::sniff(xpm), Some(Format::Xpm));
		let bmp = decode(Format::Xpm, xpm, Limits::NONE).unwrap();
		assert_eq!((bmp.width, bmp.height), (3, 2));
		assert_eq!(bmp.pixels, [
			Rgba8([255, 0, 0, 255]),
			Rgba8([0, 255, 0, 255]),
			Rgba8([0, 0, 255, 255]),
			Rgba8::TRANSPARENT,
			Rgba8([173, 216, 230, 255]),
			Rgba8([128, 128, 128, 255]),
		]);
		let meta = crate::info(xpm).unwrap();
		assert_eq!((meta.width, meta.height, meta.depth, meta.color), (3, 2, 8, ColorType::Indexed));
	}

	#[test]
	fn decodes_multi_char_cpp_and_escaped_keys() {
		let xpm = br#"  /* XPM */
static const char * multi[] = {
"2 1 2 2",
"a\" c red",
"\\b c green",
"a\"\\b"
};"#;
		assert_eq!(Format::sniff(xpm), Some(Format::Xpm));
		let bmp = decode(Format::Xpm, xpm, Limits::NONE).unwrap();
		assert_eq!(bmp.pixels, [Rgba8([255, 0, 0, 255]), Rgba8([0, 255, 0, 255])]);
	}

	#[test]
	fn rejects_truncated_zero_oversized_and_wrong_magic() {
		let valid =
			b"/* XPM */\nstatic char *x[] = {\n\"2 2 1 1\",\n\". c white\",\n\"..\",\n\"..\"\n};";
		assert!(decode(Format::Xpm, valid, Limits::NONE).is_ok());
		// Cutting before the closing quote of the last row must error.
		let last_quote = valid.len() - 4;
		for cut in 0..=last_quote {
			assert!(decode(Format::Xpm, &valid[..cut], Limits::NONE).is_err(), "cut {cut}");
		}
		assert_eq!(
			decode(Format::Xpm, valid, Limits { side: 1, ..Limits::NONE }),
			Err(Error::TooLarge)
		);
		let zero = b"/* XPM */\nstatic char *x[] = {\"0 1 1 1\", \". c red\"};";
		assert!(decode(Format::Xpm, zero, Limits::NONE).is_err());
		let wrong = b"/* not xpm */\nstatic char *x[] = {\"1 1 1 1\", \". c red\", \".\"};";
		assert!(!sniff(wrong));
		assert!(decode(Format::Xpm, wrong, Limits::NONE).is_err());
	}
}
