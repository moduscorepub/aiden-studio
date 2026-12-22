//! The name of an embedded ICC profile: its `desc` tag, in the version 2
//! `textDescriptionType` or the version 4 `multiLocalizedUnicodeType`
//! (English preferred). Profiles are named, not applied: pixels stay in the
//! file's encoding and viewers say so.
//!
//! Bounds-checked throughout, like the EXIF reader: a malformed profile
//! yields `None`, never a panic.

/// Longest name kept, in characters.
const MAX_NAME: usize = 96;

/// The profile's description, trimmed; `None` when it has none or it is
/// unreadable.
pub fn name(profile: &[u8]) -> Option<String> {
	let be32 =
		|at: usize| -> Option<u32> { Some(u32::from_be_bytes(*profile.get(at..)?.first_chunk()?)) };
	let tags = be32(128)? as usize;
	let (offset, size) = (0..tags.min(profile.len() / 12)).find_map(|i| {
		let at = 132 + i * 12;
		(profile.get(at..at + 4)? == b"desc")
			.then(|| Some((be32(at + 4)? as usize, be32(at + 8)? as usize)))?
	})?;
	let tag = profile.get(offset..offset.checked_add(size)?)?;
	let text = match tag.get(..4)? {
		b"desc" => {
			let len = u32::from_be_bytes(*tag.get(8..)?.first_chunk()?) as usize;
			let ascii = tag.get(12..12usize.checked_add(len)?)?;
			let ascii = ascii.split(|&b| b == 0).next().unwrap_or_default();
			String::from_utf8_lossy(ascii).into_owned()
		},
		b"mluc" => {
			let be = |at: usize| -> Option<u32> {
				Some(u32::from_be_bytes(tag.get(at..at.checked_add(4)?)?.try_into().ok()?))
			};
			let records = be(8)? as usize;
			let record = be(12)? as usize;
			if record < 12 {
				return None;
			}
			let at = |i: usize| 16 + i * record;
			let count = records.min(tag.len().saturating_sub(16) / record);
			let pick = (0..count)
				.find(|&i| tag.get(at(i)..at(i) + 2) == Some(b"en"))
				.or_else(|| (count > 0).then_some(0))?;
			let (len, start) = (be(at(pick) + 4)? as usize, be(at(pick) + 8)? as usize);
			let utf16 = tag.get(start..start.checked_add(len)?)?;
			let units = utf16
				.as_chunks::<2>()
				.0
				.iter()
				.map(|&u| u16::from_be_bytes(u));
			char::decode_utf16(units)
				.map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
				.take_while(|&c| c != '\0')
				.collect()
		},
		_ => return None,
	};
	let text: String = text
		.chars()
		.filter(|c| !c.is_control())
		.take(MAX_NAME)
		.collect();
	let text = text.trim();
	(!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
pub mod tests {
	use super::*;

	/// A profile holding only a `desc` tag with body `tag`.
	pub fn profile(tag: &[u8]) -> Vec<u8> {
		let mut p = vec![0; 128];
		p.extend_from_slice(&1u32.to_be_bytes());
		p.extend_from_slice(b"desc");
		p.extend_from_slice(&144u32.to_be_bytes());
		p.extend_from_slice(&(tag.len() as u32).to_be_bytes());
		p.extend_from_slice(tag);
		p
	}

	/// A version 2 `desc` tag.
	pub fn desc_v2(name: &str) -> Vec<u8> {
		let mut t = b"desc\0\0\0\0".to_vec();
		t.extend_from_slice(&(name.len() as u32 + 1).to_be_bytes());
		t.extend_from_slice(name.as_bytes());
		t.push(0);
		t.extend_from_slice(&[0; 12]);
		t
	}

	fn mluc(records: &[(&[u8; 2], &str)]) -> Vec<u8> {
		let mut t = b"mluc\0\0\0\0".to_vec();
		t.extend_from_slice(&(records.len() as u32).to_be_bytes());
		t.extend_from_slice(&12u32.to_be_bytes());
		let mut strings = Vec::new();
		let base = 16 + 12 * records.len();
		for (lang, s) in records {
			let utf16: Vec<u8> = s.encode_utf16().flat_map(u16::to_be_bytes).collect();
			t.extend_from_slice(*lang);
			t.extend_from_slice(b"US");
			t.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
			t.extend_from_slice(&((base + strings.len()) as u32).to_be_bytes());
			strings.extend_from_slice(&utf16);
		}
		t.extend_from_slice(&strings);
		t
	}

	#[test]
	fn names_version_2_and_4_profiles() {
		assert_eq!(
			name(&profile(&desc_v2("sRGB IEC61966-2.1"))).as_deref(),
			Some("sRGB IEC61966-2.1")
		);
		let v4 = profile(&mluc(&[(b"de", "Anzeige P3"), (b"en", "Display P3")]));
		assert_eq!(name(&v4).as_deref(), Some("Display P3"));
		let other = profile(&mluc(&[(b"fr", "Écran")]));
		assert_eq!(name(&other).as_deref(), Some("Écran"));
		assert_eq!(name(&profile(&desc_v2("  "))), None);
	}

	#[test]
	fn broken_profiles_yield_none_without_panicking() {
		let good = profile(&mluc(&[(b"en", "Display P3")]));
		for len in 0..good.len() {
			let _ = name(&good[..len]);
		}
		let mut rng = crate::exif::tests::Rng(7);
		for _ in 0..5_000 {
			let mut p = good.clone();
			let at = rng.below(p.len());
			p[at] = rng.next() as u8;
			let _ = name(&p);
		}
		// A record size of zero would divide by zero; a huge tag count reads
		// only what exists.
		let mut zero = mluc(&[(b"en", "x")]);
		zero[12..16].copy_from_slice(&0u32.to_be_bytes());
		assert_eq!(name(&profile(&zero)), None);
		let mut many = profile(&desc_v2("x"));
		many[128..132].copy_from_slice(&u32::MAX.to_be_bytes());
		assert_eq!(name(&many).as_deref(), Some("x"));
	}
}
