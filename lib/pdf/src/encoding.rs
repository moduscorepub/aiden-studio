//! PDF font encodings (ISO 32000-1 Annex D).
//!
//! Provides complete 256-entry tables for `StandardEncoding`,
//! `WinAnsiEncoding`, `MacRomanEncoding`, `MacExpertEncoding`,
//! `SymbolEncoding`, and `ZapfDingbatsEncoding`, plus custom `/BaseEncoding` +
//! `/Differences` overlays.

use std::sync::Arc;

use aiden_hash::HashMap;

use crate::{agl::glyph_name_to_unicode, object::Object, xref::XRef};

/// A PDF simple-font character encoding mapping 8-bit character codes to
/// PostScript glyph names.
#[derive(Clone, Debug)]
pub enum FontEncoding {
	/// PostScript `StandardEncoding`.
	Standard,
	/// Windows ANSI (`WinAnsiEncoding`, code page 1252).
	WinAnsi,
	/// Macintosh Roman (`MacRomanEncoding`).
	MacRoman,
	/// Macintosh Expert (`MacExpertEncoding`).
	MacExpert,
	/// Adobe `Symbol` encoding.
	Symbol,
	/// Adobe `ZapfDingbats` encoding.
	ZapfDingbats,
	/// Custom encoding dictionary combining a base encoding with `/Differences`
	/// overrides.
	Custom {
		/// Underlying base encoding (defaults to [`FontEncoding::Standard`] if
		/// omitted).
		base:        Box<Self>,
		/// Per-code glyph name overrides from `/Differences`.
		differences: HashMap<u8, Arc<str>>,
	},
}

impl FontEncoding {
	/// Parses a predefined PDF encoding name (without leading `/`).
	pub fn from_name(name: &str) -> Option<Self> {
		match name {
			"StandardEncoding" => Some(Self::Standard),
			"WinAnsiEncoding" => Some(Self::WinAnsi),
			"MacRomanEncoding" => Some(Self::MacRoman),
			"MacExpertEncoding" => Some(Self::MacExpert),
			"SymbolEncoding" | "Symbol" => Some(Self::Symbol),
			"ZapfDingbatsEncoding" | "ZapfDingbats" => Some(Self::ZapfDingbats),
			_ => None,
		}
	}

	/// Parses a PDF `/Encoding` entry (either a predefined Name or an Encoding
	/// dictionary with `/BaseEncoding` and `/Differences`), resolving indirect
	/// references through `xref`.
	pub fn from_obj(obj: &Object, xref: &XRef) -> Self {
		let Ok(resolved) = xref.resolve(obj) else {
			return Self::Standard;
		};

		if let Some(name) = resolved.as_name() {
			return Self::from_name(name).unwrap_or(Self::Standard);
		}

		let Some(dict) = resolved.as_dict() else {
			return Self::Standard;
		};

		let base = dict
			.get("BaseEncoding")
			.and_then(|o| xref.resolve(o).ok())
			.and_then(|o| o.as_name().and_then(Self::from_name))
			.unwrap_or(Self::Standard);

		let mut differences: HashMap<u8, Arc<str>> = HashMap::default();
		if let Some(diff_obj) = dict.get("Differences")
			&& let Ok(Some(arr)) = xref.resolve_array(diff_obj)
		{
			let mut code: u32 = 0;
			for item in arr {
				if let Some(n) = item.as_i64() {
					if (0..=255).contains(&n) {
						code = n as u32;
					} else {
						code = 256;
					}
				} else if let Some(name) = item.as_name()
					&& code <= 255
				{
					differences.insert(code as u8, Arc::from(name));
					code += 1;
				}
			}
		}

		if differences.is_empty() {
			base
		} else {
			Self::Custom { base: Box::new(base), differences }
		}
	}

	/// Looks up the PostScript glyph name assigned to `code`, if any.
	pub fn glyph_name(&self, code: u8) -> Option<&str> {
		match self {
			Self::Standard => STANDARD_ENCODING[code as usize],
			Self::WinAnsi => WIN_ANSI_ENCODING[code as usize],
			Self::MacRoman => MAC_ROMAN_ENCODING[code as usize],
			Self::MacExpert => MAC_EXPERT_ENCODING[code as usize],
			Self::Symbol => SYMBOL_ENCODING[code as usize],
			Self::ZapfDingbats => ZAPF_DINGBATS_ENCODING[code as usize],
			Self::Custom { base, differences } => {
				if let Some(name) = differences.get(&code) {
					if name.as_ref() == ".notdef" {
						None
					} else {
						Some(name.as_ref())
					}
				} else {
					base.glyph_name(code)
				}
			},
		}
	}

	/// Maps a single byte character code to its Unicode string via glyph name +
	/// Adobe Glyph List.
	pub fn to_unicode(&self, code: u8) -> Option<String> {
		let name = self.glyph_name(code)?;
		// Special case: in Symbol encoding, `mu` is Greek lowercase mu (U+03BC)
		// rather than micro.
		if matches!(self, Self::Symbol) && name == "mu" {
			return Some("\u{03BC}".to_owned());
		}
		if matches!(self, Self::Symbol) && name == "Omega" {
			return Some("\u{03A9}".to_owned());
		}
		if matches!(self, Self::Symbol) && name == "Delta" {
			return Some("\u{0394}".to_owned());
		}
		glyph_name_to_unicode(name)
	}
}

/// ISO 32000-1 Annex D.2 `StandardEncoding` table.
#[rustfmt::skip]
static STANDARD_ENCODING: [Option<&str>; 256] = [
	// 0x00..0x1F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0x20..0x3F
	Some("space"), Some("exclam"), Some("quotedbl"), Some("numbersign"),
	Some("dollar"), Some("percent"), Some("ampersand"), Some("quoteright"),
	Some("parenleft"), Some("parenright"), Some("asterisk"), Some("plus"),
	Some("comma"), Some("hyphen"), Some("period"), Some("slash"),
	Some("zero"), Some("one"), Some("two"), Some("three"),
	Some("four"), Some("five"), Some("six"), Some("seven"),
	Some("eight"), Some("nine"), Some("colon"), Some("semicolon"),
	Some("less"), Some("equal"), Some("greater"), Some("question"),
	// 0x40..0x5F
	Some("at"), Some("A"), Some("B"), Some("C"),
	Some("D"), Some("E"), Some("F"), Some("G"),
	Some("H"), Some("I"), Some("J"), Some("K"),
	Some("L"), Some("M"), Some("N"), Some("O"),
	Some("P"), Some("Q"), Some("R"), Some("S"),
	Some("T"), Some("U"), Some("V"), Some("W"),
	Some("X"), Some("Y"), Some("Z"), Some("bracketleft"),
	Some("backslash"), Some("bracketright"), Some("asciicircum"), Some("underscore"),
	// 0x60..0x7F
	Some("quoteleft"), Some("a"), Some("b"), Some("c"),
	Some("d"), Some("e"), Some("f"), Some("g"),
	Some("h"), Some("i"), Some("j"), Some("k"),
	Some("l"), Some("m"), Some("n"), Some("o"),
	Some("p"), Some("q"), Some("r"), Some("s"),
	Some("t"), Some("u"), Some("v"), Some("w"),
	Some("x"), Some("y"), Some("z"), Some("braceleft"),
	Some("bar"), Some("braceright"), Some("asciitilde"), None,
	// 0x80..0x9F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0xA0..0xBF
	None, Some("exclamdown"), Some("cent"), Some("sterling"),
	Some("fraction"), Some("yen"), Some("florin"), Some("section"),
	Some("currency"), Some("quotesingle"), Some("quotedblleft"), Some("guillemotleft"),
	Some("guilsinglleft"), Some("guilsinglright"), Some("fi"), Some("fl"),
	None, Some("endash"), Some("dagger"), Some("daggerdbl"),
	Some("periodcentered"), None, Some("paragraph"), Some("bullet"),
	Some("quotesinglbase"), Some("quotedblbase"), Some("quotedblright"), Some("guillemotright"),
	Some("ellipsis"), Some("perthousand"), None, Some("questiondown"),
	// 0xC0..0xDF
	None, Some("grave"), Some("acute"), Some("circumflex"),
	Some("tilde"), Some("macron"), Some("breve"), Some("dotaccent"),
	Some("dieresis"), None, Some("ring"), Some("cedilla"),
	None, Some("hungarumlaut"), Some("ogonek"), Some("caron"),
	Some("emdash"), None, None, None,
	None, None, None, None,
	None, None, None, None,
	None, None, None, None,
	// 0xE0..0xFF
	None, Some("AE"), None, Some("ordfeminine"),
	None, None, None, None,
	Some("Lslash"), Some("Oslash"), Some("OE"), Some("ordmasculine"),
	None, None, None, None,
	None, Some("ae"), None, None,
	None, Some("dotlessi"), None, None,
	Some("lslash"), Some("oslash"), Some("oe"), Some("germandbls"),
	None, None, None, None,
];

/// ISO 32000-1 Annex D.2 `WinAnsiEncoding` table (CP1252).
#[rustfmt::skip]
static WIN_ANSI_ENCODING: [Option<&str>; 256] = [
	// 0x00..0x1F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0x20..0x3F
	Some("space"), Some("exclam"), Some("quotedbl"), Some("numbersign"),
	Some("dollar"), Some("percent"), Some("ampersand"), Some("quotesingle"),
	Some("parenleft"), Some("parenright"), Some("asterisk"), Some("plus"),
	Some("comma"), Some("hyphen"), Some("period"), Some("slash"),
	Some("zero"), Some("one"), Some("two"), Some("three"),
	Some("four"), Some("five"), Some("six"), Some("seven"),
	Some("eight"), Some("nine"), Some("colon"), Some("semicolon"),
	Some("less"), Some("equal"), Some("greater"), Some("question"),
	// 0x40..0x5F
	Some("at"), Some("A"), Some("B"), Some("C"),
	Some("D"), Some("E"), Some("F"), Some("G"),
	Some("H"), Some("I"), Some("J"), Some("K"),
	Some("L"), Some("M"), Some("N"), Some("O"),
	Some("P"), Some("Q"), Some("R"), Some("S"),
	Some("T"), Some("U"), Some("V"), Some("W"),
	Some("X"), Some("Y"), Some("Z"), Some("bracketleft"),
	Some("backslash"), Some("bracketright"), Some("asciicircum"), Some("underscore"),
	// 0x60..0x7F
	Some("grave"), Some("a"), Some("b"), Some("c"),
	Some("d"), Some("e"), Some("f"), Some("g"),
	Some("h"), Some("i"), Some("j"), Some("k"),
	Some("l"), Some("m"), Some("n"), Some("o"),
	Some("p"), Some("q"), Some("r"), Some("s"),
	Some("t"), Some("u"), Some("v"), Some("w"),
	Some("x"), Some("y"), Some("z"), Some("braceleft"),
	Some("bar"), Some("braceright"), Some("asciitilde"), None,
	// 0x80..0x9F
	Some("Euro"), None, Some("quotesinglbase"), Some("florin"),
	Some("quotedblbase"), Some("ellipsis"), Some("dagger"), Some("daggerdbl"),
	Some("circumflex"), Some("perthousand"), Some("Scaron"), Some("guilsinglleft"),
	Some("OE"), None, Some("Zcaron"), None,
	None, Some("quoteleft"), Some("quoteright"), Some("quotedblleft"),
	Some("quotedblright"), Some("bullet"), Some("endash"), Some("emdash"),
	Some("tilde"), Some("trademark"), Some("scaron"), Some("guilsinglright"),
	Some("oe"), None, Some("zcaron"), Some("Ydieresis"),
	// 0xA0..0xBF
	Some("space"), Some("exclamdown"), Some("cent"), Some("sterling"),
	Some("currency"), Some("yen"), Some("brokenbar"), Some("section"),
	Some("dieresis"), Some("copyright"), Some("ordfeminine"), Some("guillemotleft"),
	Some("logicalnot"), Some("hyphen"), Some("registered"), Some("macron"),
	Some("degree"), Some("plusminus"), Some("twosuperior"), Some("threesuperior"),
	Some("acute"), Some("mu"), Some("paragraph"), Some("periodcentered"),
	Some("cedilla"), Some("onesuperior"), Some("ordmasculine"), Some("guillemotright"),
	Some("onequarter"), Some("onehalf"), Some("threequarters"), Some("questiondown"),
	// 0xC0..0xDF
	Some("Agrave"), Some("Aacute"), Some("Acircumflex"), Some("Atilde"),
	Some("Adieresis"), Some("Aring"), Some("AE"), Some("Ccedilla"),
	Some("Egrave"), Some("Eacute"), Some("Ecircumflex"), Some("Edieresis"),
	Some("Igrave"), Some("Iacute"), Some("Icircumflex"), Some("Idieresis"),
	Some("Eth"), Some("Ntilde"), Some("Ograve"), Some("Oacute"),
	Some("Ocircumflex"), Some("Otilde"), Some("Odieresis"), Some("multiply"),
	Some("Oslash"), Some("Ugrave"), Some("Uacute"), Some("Ucircumflex"),
	Some("Udieresis"), Some("Yacute"), Some("Thorn"), Some("germandbls"),
	// 0xE0..0xFF
	Some("agrave"), Some("aacute"), Some("acircumflex"), Some("atilde"),
	Some("adieresis"), Some("aring"), Some("ae"), Some("ccedilla"),
	Some("egrave"), Some("eacute"), Some("ecircumflex"), Some("edieresis"),
	Some("igrave"), Some("iacute"), Some("icircumflex"), Some("idieresis"),
	Some("eth"), Some("ntilde"), Some("ograve"), Some("oacute"),
	Some("ocircumflex"), Some("otilde"), Some("odieresis"), Some("divide"),
	Some("oslash"), Some("ugrave"), Some("uacute"), Some("ucircumflex"),
	Some("udieresis"), Some("yacute"), Some("thorn"), Some("ydieresis"),
];

/// ISO 32000-1 Annex D.2 `MacRomanEncoding` table.
#[rustfmt::skip]
static MAC_ROMAN_ENCODING: [Option<&str>; 256] = [
	// 0x00..0x1F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0x20..0x3F
	Some("space"), Some("exclam"), Some("quotedbl"), Some("numbersign"),
	Some("dollar"), Some("percent"), Some("ampersand"), Some("quotesingle"),
	Some("parenleft"), Some("parenright"), Some("asterisk"), Some("plus"),
	Some("comma"), Some("hyphen"), Some("period"), Some("slash"),
	Some("zero"), Some("one"), Some("two"), Some("three"),
	Some("four"), Some("five"), Some("six"), Some("seven"),
	Some("eight"), Some("nine"), Some("colon"), Some("semicolon"),
	Some("less"), Some("equal"), Some("greater"), Some("question"),
	// 0x40..0x5F
	Some("at"), Some("A"), Some("B"), Some("C"),
	Some("D"), Some("E"), Some("F"), Some("G"),
	Some("H"), Some("I"), Some("J"), Some("K"),
	Some("L"), Some("M"), Some("N"), Some("O"),
	Some("P"), Some("Q"), Some("R"), Some("S"),
	Some("T"), Some("U"), Some("V"), Some("W"),
	Some("X"), Some("Y"), Some("Z"), Some("bracketleft"),
	Some("backslash"), Some("bracketright"), Some("asciicircum"), Some("underscore"),
	// 0x60..0x7F
	Some("grave"), Some("a"), Some("b"), Some("c"),
	Some("d"), Some("e"), Some("f"), Some("g"),
	Some("h"), Some("i"), Some("j"), Some("k"),
	Some("l"), Some("m"), Some("n"), Some("o"),
	Some("p"), Some("q"), Some("r"), Some("s"),
	Some("t"), Some("u"), Some("v"), Some("w"),
	Some("x"), Some("y"), Some("z"), Some("braceleft"),
	Some("bar"), Some("braceright"), Some("asciitilde"), None,
	// 0x80..0x9F
	Some("Adieresis"), Some("Aring"), Some("Ccedilla"), Some("Eacute"),
	Some("Ntilde"), Some("Odieresis"), Some("Udieresis"), Some("aacute"),
	Some("agrave"), Some("acircumflex"), Some("adieresis"), Some("atilde"),
	Some("aring"), Some("ccedilla"), Some("eacute"), Some("egrave"),
	Some("ecircumflex"), Some("edieresis"), Some("iacute"), Some("igrave"),
	Some("icircumflex"), Some("idieresis"), Some("ntilde"), Some("oacute"),
	Some("ograve"), Some("ocircumflex"), Some("odieresis"), Some("otilde"),
	Some("uacute"), Some("ugrave"), Some("ucircumflex"), Some("udieresis"),
	// 0xA0..0xBF
	Some("dagger"), Some("degree"), Some("cent"), Some("sterling"),
	Some("section"), Some("bullet"), Some("paragraph"), Some("germandbls"),
	Some("registered"), Some("copyright"), Some("trademark"), Some("acute"),
	Some("dieresis"), None, Some("AE"), Some("Oslash"),
	None, Some("plusminus"), None, None,
	Some("yen"), Some("mu"), None, None,
	None, None, None, Some("ordfeminine"),
	Some("ordmasculine"), None, Some("ae"), Some("oslash"),
	// 0xC0..0xDF
	Some("questiondown"), Some("exclamdown"), Some("logicalnot"), None,
	Some("florin"), None, None, Some("guillemotleft"),
	Some("guillemotright"), Some("ellipsis"), Some("space"), Some("Agrave"),
	Some("Atilde"), Some("Otilde"), Some("OE"), Some("oe"),
	Some("endash"), Some("emdash"), Some("quotedblleft"), Some("quotedblright"),
	Some("quoteleft"), Some("quoteright"), Some("divide"), None,
	Some("ydieresis"), Some("Ydieresis"), Some("fraction"), Some("currency"),
	Some("guilsinglleft"), Some("guilsinglright"), Some("fi"), Some("fl"),
	// 0xE0..0xFF
	Some("daggerdbl"), Some("periodcentered"), Some("quotesinglbase"), Some("quotedblbase"),
	Some("perthousand"), Some("Acircumflex"), Some("Ecircumflex"), Some("Aacute"),
	Some("Edieresis"), Some("Egrave"), Some("Iacute"), Some("Icircumflex"),
	Some("Idieresis"), Some("Igrave"), Some("Oacute"), Some("Ocircumflex"),
	None, Some("Ograve"), Some("Uacute"), Some("Ucircumflex"),
	Some("Ugrave"), Some("dotlessi"), Some("circumflex"), Some("tilde"),
	Some("macron"), Some("breve"), Some("dotaccent"), Some("ring"),
	Some("cedilla"), Some("hungarumlaut"), Some("ogonek"), Some("caron"),
];

/// ISO 32000-1 Annex D.4 `MacExpertEncoding` table.
#[rustfmt::skip]
static MAC_EXPERT_ENCODING: [Option<&str>; 256] = [
	// 0x00..0x1F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0x20..0x3F
	Some("space"), Some("exclamsmall"), Some("Hungarumlautsmall"), Some("centoldstyle"),
	Some("dollaroldstyle"), Some("dollarsuperior"), Some("ampersandsmall"), Some("Acutesmall"),
	Some("parenleftsuperior"), Some("parenrightsuperior"), Some("twodotenleader"), Some("onedotenleader"),
	Some("comma"), Some("hyphen"), Some("period"), Some("fraction"),
	Some("zerooldstyle"), Some("oneoldstyle"), Some("twooldstyle"), Some("threeoldstyle"),
	Some("fouroldstyle"), Some("fiveoldstyle"), Some("sixoldstyle"), Some("sevenoldstyle"),
	Some("eightoldstyle"), Some("nineoldstyle"), Some("colon"), Some("semicolon"),
	None, Some("threequartersemdash"), None, Some("questionsmall"),
	// 0x40..0x5F
	None, None, None, None,
	Some("Ethsmall"), None, None, Some("onequarter"),
	Some("onehalf"), Some("threequarters"), Some("oneeighth"), Some("threeeighths"),
	Some("fiveeighths"), Some("seveneighths"), Some("onethird"), Some("twothirds"),
	None, None, None, None,
	None, None, Some("ff"), Some("fi"),
	Some("fl"), Some("ffi"), Some("ffl"), Some("parenleftinferior"),
	None, Some("parenrightinferior"), Some("Circumflexsmall"), Some("hypheninferior"),
	// 0x60..0x7F
	Some("Gravesmall"), Some("Asmall"), Some("Bsmall"), Some("Csmall"),
	Some("Dsmall"), Some("Esmall"), Some("Fsmall"), Some("Gsmall"),
	Some("Hsmall"), Some("Ismall"), Some("Jsmall"), Some("Ksmall"),
	Some("Lsmall"), Some("Msmall"), Some("Nsmall"), Some("Osmall"),
	Some("Psmall"), Some("Qsmall"), Some("Rsmall"), Some("Ssmall"),
	Some("Tsmall"), Some("Usmall"), Some("Vsmall"), Some("Wsmall"),
	Some("Xsmall"), Some("Ysmall"), Some("Zsmall"), Some("colonmonetary"),
	Some("onefitted"), Some("rupiah"), Some("Tildesmall"), None,
	// 0x80..0x9F
	None, Some("asuperior"), Some("centsuperior"), None,
	None, None, None, Some("Aacutesmall"),
	Some("Agravesmall"), Some("Acircumflexsmall"), Some("Adieresissmall"), Some("Atildesmall"),
	Some("Aringsmall"), Some("Ccedillasmall"), Some("Eacutesmall"), Some("Egravesmall"),
	Some("Ecircumflexsmall"), Some("Edieresissmall"), Some("Iacutesmall"), Some("Igravesmall"),
	Some("Icircumflexsmall"), Some("Idieresissmall"), Some("Ntildesmall"), Some("Oacutesmall"),
	Some("Ogravesmall"), Some("Ocircumflexsmall"), Some("Odieresissmall"), Some("Otildesmall"),
	Some("Uacutesmall"), Some("Ugravesmall"), Some("Ucircumflexsmall"), Some("Udieresissmall"),
	// 0xA0..0xBF
	None, Some("eightsuperior"), Some("fourinferior"), Some("threeinferior"),
	Some("sixinferior"), Some("eightinferior"), Some("seveninferior"), Some("Scaronsmall"),
	None, Some("centinferior"), Some("twoinferior"), None,
	Some("Dieresissmall"), None, Some("Caronsmall"), Some("osuperior"),
	Some("fiveinferior"), None, Some("commainferior"), Some("periodinferior"),
	Some("Yacutesmall"), None, Some("dollarinferior"), None,
	None, Some("Thornsmall"), None, Some("nineinferior"),
	Some("zeroinferior"), Some("Zcaronsmall"), Some("AEsmall"), Some("Oslashsmall"),
	// 0xC0..0xDF
	Some("questiondownsmall"), Some("oneinferior"), Some("Lslashsmall"), None,
	None, None, None, None,
	None, Some("Cedillasmall"), None, None,
	None, None, None, Some("OEsmall"),
	Some("figuredash"), Some("hyphensuperior"), None, None,
	None, None, Some("exclamdownsmall"), None,
	Some("Ydieresissmall"), None, Some("onesuperior"), Some("twosuperior"),
	Some("threesuperior"), Some("foursuperior"), Some("fivesuperior"), Some("sixsuperior"),
	// 0xE0..0xFF
	Some("sevensuperior"), Some("ninesuperior"), Some("zerosuperior"), None,
	Some("esuperior"), Some("rsuperior"), Some("tsuperior"), None,
	None, Some("isuperior"), Some("ssuperior"), Some("dsuperior"),
	None, None, None, None,
	None, Some("lsuperior"), Some("Ogoneksmall"), Some("Brevesmall"),
	Some("Macronsmall"), Some("bsuperior"), Some("nsuperior"), Some("msuperior"),
	Some("commasuperior"), Some("periodsuperior"), Some("Dotaccentsmall"), Some("Ringsmall"),
	None, None, None, None,
];

/// ISO 32000-1 Annex D.5 `SymbolEncoding` table.
#[rustfmt::skip]
static SYMBOL_ENCODING: [Option<&str>; 256] = [
	// 0x00..0x1F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0x20..0x3F
	Some("space"), Some("exclam"), Some("universal"), Some("numbersign"),
	Some("existential"), Some("percent"), Some("ampersand"), Some("suchthat"),
	Some("parenleft"), Some("parenright"), Some("asteriskmath"), Some("plus"),
	Some("comma"), Some("minus"), Some("period"), Some("slash"),
	Some("zero"), Some("one"), Some("two"), Some("three"),
	Some("four"), Some("five"), Some("six"), Some("seven"),
	Some("eight"), Some("nine"), Some("colon"), Some("semicolon"),
	Some("less"), Some("equal"), Some("greater"), Some("question"),
	// 0x40..0x5F
	Some("congruent"), Some("Alpha"), Some("Beta"), Some("Chi"),
	Some("Delta"), Some("Epsilon"), Some("Phi"), Some("Gamma"),
	Some("Eta"), Some("Iota"), Some("theta1"), Some("Kappa"),
	Some("Lambda"), Some("Mu"), Some("Nu"), Some("Omicron"),
	Some("Pi"), Some("Theta"), Some("Rho"), Some("Sigma"),
	Some("Tau"), Some("Upsilon"), Some("sigma1"), Some("Omega"),
	Some("Xi"), Some("Psi"), Some("Zeta"), Some("bracketleft"),
	Some("therefore"), Some("bracketright"), Some("perpendicular"), Some("underscore"),
	// 0x60..0x7F
	Some("radicalex"), Some("alpha"), Some("beta"), Some("chi"),
	Some("delta"), Some("epsilon"), Some("phi"), Some("gamma"),
	Some("eta"), Some("iota"), Some("phi1"), Some("kappa"),
	Some("lambda"), Some("mu"), Some("nu"), Some("omicron"),
	Some("pi"), Some("theta"), Some("rho"), Some("sigma"),
	Some("tau"), Some("upsilon"), Some("omega1"), Some("omega"),
	Some("xi"), Some("psi"), Some("zeta"), Some("braceleft"),
	Some("bar"), Some("braceright"), Some("similar"), None,
	// 0x80..0x9F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0xA0..0xBF
	Some("Euro"), Some("Upsilon1"), Some("minute"), Some("lessequal"),
	Some("fraction"), Some("infinity"), Some("florin"), Some("club"),
	Some("diamond"), Some("heart"), Some("spade"), Some("arrowboth"),
	Some("arrowleft"), Some("arrowup"), Some("arrowright"), Some("arrowdown"),
	Some("degree"), Some("plusminus"), Some("second"), Some("greaterequal"),
	Some("multiply"), Some("proportional"), Some("partialdiff"), Some("bullet"),
	Some("divide"), Some("notequal"), Some("equivalence"), Some("approxequal"),
	Some("ellipsis"), Some("arrowvertex"), Some("arrowhorizex"), Some("carriagereturn"),
	// 0xC0..0xDF
	Some("aleph"), Some("Ifraktur"), Some("Rfraktur"), Some("weierstrass"),
	Some("circlemultiply"), Some("circleplus"), Some("emptyset"), Some("intersection"),
	Some("union"), Some("propersuperset"), Some("reflexsuperset"), Some("notsubset"),
	Some("propersubset"), Some("reflexsubset"), Some("element"), Some("notelement"),
	Some("angle"), Some("gradient"), Some("registerserif"), Some("copyrightserif"),
	Some("trademarkserif"), Some("product"), Some("radical"), Some("dotmath"),
	Some("logicalnot"), Some("logicaland"), Some("logicalor"), Some("arrowdblboth"),
	Some("arrowdblleft"), Some("arrowdblup"), Some("arrowdblright"), Some("arrowdbldown"),
	// 0xE0..0xFF
	Some("lozenge"), Some("angleleft"), Some("registersans"), Some("copyrightsans"),
	Some("trademarksans"), Some("summation"), Some("parenlefttp"), Some("parenleftex"),
	Some("parenleftbt"), Some("bracketlefttp"), Some("bracketleftex"), Some("bracketleftbt"),
	Some("bracelefttp"), Some("braceleftmid"), Some("braceleftbt"), Some("braceex"),
	None, Some("angleright"), Some("integral"), Some("integraltp"),
	Some("integralex"), Some("integralbt"), Some("parenrighttp"), Some("parenrightex"),
	Some("parenrightbt"), Some("bracketrighttp"), Some("bracketrightex"), Some("bracketrightbt"),
	Some("bracerighttp"), Some("bracerightmid"), Some("bracerightbt"), None,
];

/// ISO 32000-1 Annex D.6 `ZapfDingbatsEncoding` table.
#[rustfmt::skip]
static ZAPF_DINGBATS_ENCODING: [Option<&str>; 256] = [
	// 0x00..0x1F
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0x20..0x3F
	Some("space"), Some("a1"), Some("a2"), Some("a202"),
	Some("a3"), Some("a4"), Some("a5"), Some("a119"),
	Some("a118"), Some("a117"), Some("a11"), Some("a12"),
	Some("a13"), Some("a14"), Some("a15"), Some("a16"),
	Some("a105"), Some("a17"), Some("a18"), Some("a19"),
	Some("a20"), Some("a21"), Some("a22"), Some("a23"),
	Some("a24"), Some("a25"), Some("a26"), Some("a27"),
	Some("a28"), Some("a6"), Some("a7"), Some("a8"),
	// 0x40..0x5F
	Some("a9"), Some("a10"), Some("a29"), Some("a30"),
	Some("a31"), Some("a32"), Some("a33"), Some("a34"),
	Some("a35"), Some("a36"), Some("a37"), Some("a38"),
	Some("a39"), Some("a40"), Some("a41"), Some("a42"),
	Some("a43"), Some("a44"), Some("a45"), Some("a46"),
	Some("a47"), Some("a48"), Some("a49"), Some("a50"),
	Some("a51"), Some("a52"), Some("a53"), Some("a54"),
	Some("a55"), Some("a56"), Some("a57"), Some("a58"),
	// 0x60..0x7F
	Some("a59"), Some("a60"), Some("a61"), Some("a62"),
	Some("a63"), Some("a64"), Some("a65"), Some("a66"),
	Some("a67"), Some("a68"), Some("a69"), Some("a70"),
	Some("a71"), Some("a72"), Some("a73"), Some("a74"),
	Some("a203"), Some("a75"), Some("a204"), Some("a76"),
	Some("a77"), Some("a78"), Some("a79"), Some("a81"),
	Some("a82"), Some("a83"), Some("a84"), Some("a97"),
	Some("a98"), Some("a99"), Some("a100"), None,
	// 0x80..0x9F
	Some("a89"), Some("a90"), Some("a93"), Some("a94"),
	Some("a91"), Some("a92"), Some("a205"), Some("a85"),
	Some("a206"), Some("a86"), Some("a87"), Some("a88"),
	Some("a95"), Some("a96"), None, None,
	None, None, None, None, None, None, None, None,
	None, None, None, None, None, None, None, None,
	// 0xA0..0xBF
	None, Some("a101"), Some("a102"), Some("a103"),
	Some("a104"), Some("a106"), Some("a107"), Some("a108"),
	Some("a112"), Some("a111"), Some("a110"), Some("a109"),
	Some("a120"), Some("a121"), Some("a122"), Some("a123"),
	Some("a124"), Some("a125"), Some("a126"), Some("a127"),
	Some("a128"), Some("a129"), Some("a130"), Some("a131"),
	Some("a132"), Some("a133"), Some("a134"), Some("a135"),
	Some("a136"), Some("a137"), Some("a138"), Some("a139"),
	// 0xC0..0xDF
	Some("a140"), Some("a141"), Some("a142"), Some("a143"),
	Some("a144"), Some("a145"), Some("a146"), Some("a147"),
	Some("a148"), Some("a149"), Some("a150"), Some("a151"),
	Some("a152"), Some("a153"), Some("a154"), Some("a155"),
	Some("a156"), Some("a157"), Some("a158"), Some("a159"),
	Some("a160"), Some("a161"), Some("a163"), Some("a164"),
	Some("a196"), Some("a165"), Some("a192"), Some("a166"),
	Some("a167"), Some("a168"), Some("a169"), Some("a170"),
	// 0xE0..0xFF
	Some("a171"), Some("a172"), Some("a173"), Some("a162"),
	Some("a174"), Some("a175"), Some("a176"), Some("a177"),
	Some("a178"), Some("a179"), Some("a193"), Some("a180"),
	Some("a199"), Some("a181"), Some("a200"), Some("a182"),
	None, Some("a201"), Some("a183"), Some("a184"),
	Some("a197"), Some("a185"), Some("a194"), Some("a198"),
	Some("a186"), Some("a195"), Some("a187"), Some("a188"),
	Some("a189"), Some("a190"), Some("a191"), None,
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn predefined_encodings_map_key_codes() {
		assert_eq!(FontEncoding::WinAnsi.to_unicode(0x80).as_deref(), Some("\u{20AC}"));
		assert_eq!(FontEncoding::WinAnsi.to_unicode(0x96).as_deref(), Some("\u{2013}"));
		assert_eq!(FontEncoding::WinAnsi.to_unicode(0x97).as_deref(), Some("\u{2014}"));
		assert_eq!(FontEncoding::Standard.glyph_name(0xae), Some("fi"));
		assert_eq!(FontEncoding::Standard.to_unicode(0xae).as_deref(), Some("\u{FB01}"));
		assert_eq!(FontEncoding::MacRoman.to_unicode(0x80).as_deref(), Some("\u{00C4}"));
		assert_eq!(FontEncoding::MacRoman.to_unicode(0xd1).as_deref(), Some("\u{2014}"));
		assert_eq!(FontEncoding::Symbol.to_unicode(0x61).as_deref(), Some("\u{03B1}"));
		assert_eq!(FontEncoding::Symbol.to_unicode(0x6d).as_deref(), Some("\u{03BC}"));
		assert_eq!(FontEncoding::ZapfDingbats.glyph_name(0x21), Some("a1"));
		assert_eq!(FontEncoding::ZapfDingbats.to_unicode(0x21).as_deref(), Some("\u{2701}"));
		assert_eq!(FontEncoding::ZapfDingbats.to_unicode(0xa4).as_deref(), Some("\u{2764}"));
	}

	#[test]
	fn custom_differences_override_base() {
		let mut differences: HashMap<u8, Arc<str>> = HashMap::default();
		differences.insert(65, Arc::from("Euro"));
		differences.insert(66, Arc::from(".notdef"));
		let enc = FontEncoding::Custom { base: Box::new(FontEncoding::WinAnsi), differences };
		assert_eq!(enc.glyph_name(65), Some("Euro"));
		assert_eq!(enc.to_unicode(65).as_deref(), Some("\u{20AC}"));
		assert_eq!(enc.glyph_name(66), None);
		assert_eq!(enc.glyph_name(67), Some("C"));
	}
}
