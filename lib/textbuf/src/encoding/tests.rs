use super::*;
use crate::testutil::Rng;

/// `lines` joined per `eol` (Mixed alternates LF, CRLF, CR).
fn join(lines: &[&str], eol: Eol, final_newline: bool) -> String {
	let mut s = String::new();
	for (i, line) in lines.iter().enumerate() {
		s.push_str(line);
		if i + 1 < lines.len() || final_newline {
			s.push_str(match eol {
				Eol::Mixed => ["\n", "\r\n", "\r"][i % 3],
				e => e.as_str(),
			});
		}
	}
	s
}

/// `text` stored as `encoding` with or without its BOM.
fn store(text: &str, encoding: &'static Encoding, bom: bool) -> Vec<u8> {
	let mut out = Vec::new();
	if bom {
		out.extend_from_slice(bom_of(encoding).unwrap());
	}
	if std::ptr::eq(encoding, UTF_16LE) || std::ptr::eq(encoding, UTF_16BE) {
		for u in text.encode_utf16() {
			out.extend_from_slice(&if std::ptr::eq(encoding, UTF_16BE) {
				u.to_be_bytes()
			} else {
				u.to_le_bytes()
			});
		}
	} else {
		let (bytes, _, unmappable) = encoding.encode(text);
		assert!(!unmappable);
		out.extend_from_slice(&bytes);
	}
	out
}

/// Decodes `bytes` streamed in blocks from `sizes`, restarting as the hub
/// does.
fn stream(bytes: &[u8], rng: &mut Rng) -> (String, Meta, bool) {
	'restart: for fixed in [None, Some(WINDOWS_1252)] {
		let mut dec = fixed.map_or_else(Decoder::new, Decoder::with_encoding);
		let mut text = String::new();
		let mut at = 0;
		loop {
			let n = if rng.one_in(3) {
				rng.below(4)
			} else {
				rng.below(64) + 1
			};
			let end = (at + n).min(bytes.len());
			let last = end == bytes.len();
			match dec.feed(&bytes[at..end], last) {
				Ok(s) => text.push_str(s),
				Err(Restart) => continue 'restart,
			}
			at = end;
			if last {
				let lossy = dec.lossy();
				return (text, dec.finish(), lossy);
			}
		}
	}
	unreachable!("Windows-1252 never restarts")
}

#[test]
fn every_encoding_eol_and_bom_round_trips_byte_exact() {
	let lines = ["café € naïve", "", "  indent\ttab", "Ünïcödé ok"];
	let cases: [(&'static Encoding, bool); 5] =
		[(UTF_8, false), (UTF_8, true), (UTF_16LE, true), (UTF_16BE, true), (WINDOWS_1252, false)];
	let mut rng = Rng::new(51);
	for (encoding, bom) in cases {
		for eol in [Eol::Lf, Eol::CrLf, Eol::Cr, Eol::Mixed] {
			for final_newline in [false, true] {
				let text = join(&lines, eol, final_newline);
				let bytes = store(&text, encoding, bom);
				let d = decode(&bytes);
				assert!(!d.lossy);
				assert_eq!(d.rope, *text, "{} {eol:?}", encoding.name());
				assert_eq!(d.meta.encoding, encoding);
				assert_eq!(d.meta.bom, bom);
				assert_eq!(d.meta.eol, eol);
				assert_eq!(d.meta.final_newline, final_newline);
				assert_ne!(d.meta.newline, Eol::Mixed);
				let back: Vec<u8> = encode(&d.rope, &d.meta).flat_map(Cow::into_owned).collect();
				assert_eq!(back, bytes, "{} {eol:?} final {final_newline}", encoding.name());
				for _ in 0..8 {
					let (streamed, meta, lossy) = stream(&bytes, &mut rng);
					assert_eq!(streamed, text);
					assert_eq!(meta, d.meta);
					assert!(!lossy);
				}
			}
		}
	}
}

#[test]
fn any_bytes_that_are_not_utf8_round_trip_as_windows_1252() {
	let all: Vec<u8> = (0..=255u8).collect();
	let d = decode(&all);
	assert_eq!(d.meta.encoding, WINDOWS_1252);
	assert!(!d.lossy);
	let back: Vec<u8> = encode(&d.rope, &d.meta).flat_map(Cow::into_owned).collect();
	assert_eq!(back, all);
	let mut rng = Rng::new(52);
	for _ in 0..200 {
		let mut bytes = rng.text_below(300).into_bytes();
		let at = rng.below(bytes.len() + 1);
		bytes.insert(at, 0x80 + rng.below(128) as u8);
		let d = decode(&bytes);
		let back: Vec<u8> = encode(&d.rope, &d.meta).flat_map(Cow::into_owned).collect();
		assert_eq!(back, bytes);
		let (streamed, meta, _) = stream(&bytes, &mut rng);
		assert_eq!(d.rope, *streamed);
		assert_eq!(meta, d.meta);
	}
}

#[test]
fn utf8_streams_zero_copy_across_split_chars() {
	let mut rng = Rng::new(53);
	for _ in 0..300 {
		let text = rng.text_below(500);
		let (streamed, meta, lossy) = stream(text.as_bytes(), &mut rng);
		assert_eq!(streamed, text);
		assert_eq!(meta.encoding, UTF_8);
		assert!(!lossy);
	}
	let mut dec = Decoder::new();
	let block = "hello wörld".as_bytes();
	assert_eq!(dec.feed(&block[..2], false), Ok(""), "the BOM window waits for 3 bytes");
	let s = dec.feed(&block[2..], true).unwrap();
	assert_eq!(s, "hello wörld");
}

#[test]
fn damaged_input_is_marked_lossy() {
	let d = decode(b"\xef\xbb\xbfok\xff");
	assert_eq!(d.meta.encoding, UTF_8);
	assert!(d.lossy, "invalid UTF-8 after a UTF-8 BOM is replaced");
	let d = decode(b"\xff\xfea\x00b");
	assert_eq!(d.meta.encoding, UTF_16LE);
	assert!(d.lossy, "an odd trailing byte is replaced");
	let d = decode_as("中".as_bytes(), WINDOWS_1252);
	assert!(!d.lossy);
	assert_eq!(d.rope.len_chars(), 3);
	let meta = Meta { encoding: WINDOWS_1252, ..Meta::default() };
	let rope = Rope::from("a中");
	let mut enc = encode(&rope, &meta);
	let bytes: Vec<u8> = enc.by_ref().flat_map(Cow::into_owned).collect();
	assert_eq!(bytes, b"a&#20013;");
	assert!(enc.unmappable());
}

#[test]
fn eol_counts_pair_cr_lf_across_pieces() {
	let mut c = EolCounts::default();
	for piece in ["a\r", "\nb\r", "c\n", "\r"] {
		c.feed(piece);
	}
	let c = c.settled();
	assert_eq!((c.lf, c.crlf, c.cr), (1, 1, 2));
	assert_eq!(c.eol(), Eol::Mixed);
	assert_eq!(c.dominant(), Eol::Cr);
	assert_eq!(EolCounts::of(&Rope::from("no breaks")).eol(), Eol::Lf);
}

#[test]
fn indentation_is_detected_from_indented_lines() {
	let spaces = "fn a() {\n  if x {\n    y();\n  }\n}\n\n  z\n";
	assert_eq!(Indent::detect(&Rope::from(spaces)), Some(Indent::Spaces(2)));
	let tabs = "a {\n\tb\n\t\tc\n\td\n    e\n}";
	assert_eq!(Indent::detect(&Rope::from(tabs)), Some(Indent::Tabs));
	let four = "a\n    b\n        c\n    d\n";
	assert_eq!(Indent::detect(&Rope::from(four)), Some(Indent::Spaces(4)));
	assert_eq!(Indent::detect(&Rope::from("flat\ntext\n")), None);
	assert_eq!(Indent::Spaces(2).unit(), "  ");
}
