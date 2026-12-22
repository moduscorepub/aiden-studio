use super::*;

/// Every entry's name and bytes.
fn contents(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
	let archive = Archive::open(bytes).unwrap();
	archive
		.entries()
		.iter()
		.map(|entry| (entry.name.clone(), archive.read(entry).unwrap().into_owned()))
		.collect()
}

/// Text long and repetitive enough that deflate shrinks it.
fn text() -> Vec<u8> {
	b"#usda 1.0\ndef Mesh \"m\" {}\n".repeat(40)
}

#[test]
fn stored_entries_borrow_the_archive() {
	let zip = Builder::new()
		.stored("scene.usda", b"#usda 1.0\n")
		.stored("textures/wood.png", b"\x89PNG")
		.finish(b"");
	let archive = Archive::open(&zip).unwrap();
	let entry = archive.find("textures/wood.png").unwrap();
	assert!(matches!(archive.read(entry).unwrap(), Cow::Borrowed(b"\x89PNG")));
	assert_eq!(archive.first().unwrap().name, "scene.usda");
	assert_eq!(contents(&zip)[0], (String::from("scene.usda"), b"#usda 1.0\n".to_vec()));
}

#[test]
fn deflated_entries_inflate() {
	let zip = Builder::new()
		.deflated("scene.usda", &text())
		.stored("e", b"")
		.finish(b"");
	assert!(zip.len() < text().len());
	assert_eq!(contents(&zip), [
		(String::from("scene.usda"), text()),
		(String::from("e"), Vec::new()),
	]);
}

#[test]
fn data_descriptors_and_comments() {
	let zip = Builder::new()
		.descriptor()
		.stored("a.usda", b"#usda 1.0\n")
		.deflated("b.txt", &text())
		.finish(b"made by a tool PK\x05\x06 with a fake signature");
	assert_eq!(contents(&zip), [
		(String::from("a.usda"), b"#usda 1.0\n".to_vec()),
		(String::from("b.txt"), text()),
	]);
}

#[test]
fn zip64_sizes_offsets_and_end_record() {
	let zip = Builder::new()
		.zip64()
		.stored("a.usdc", b"PXR-USDC")
		.descriptor()
		.deflated("b.txt", &text())
		.finish(b"");
	assert_eq!(contents(&zip), [
		(String::from("a.usdc"), b"PXR-USDC".to_vec()),
		(String::from("b.txt"), text()),
	]);
}

#[test]
fn prepended_bytes_shift_offsets() {
	let mut zip = b"#!/bin/sh\nexit 0\n".to_vec();
	zip.extend(Builder::new().stored("a.usda", b"#usda 1.0\n").finish(b""));
	assert_eq!(contents(&zip)[0].1, b"#usda 1.0\n");
	let mut zip64 = b"stub".to_vec();
	zip64.extend(
		Builder::new()
			.zip64()
			.stored("a.usda", b"#usda 1.0\n")
			.finish(b""),
	);
	assert_eq!(contents(&zip64)[0].1, b"#usda 1.0\n");
}

#[test]
fn names_normalize_and_directories_drop() {
	let zip = Builder::new()
		.stored("dir/", b"")
		.stored("./dir\\x.png", b"x")
		.entry(b"caf\x82.png", b"c", Method::Stored, 0)
		.finish(b"");
	let archive = Archive::open(&zip).unwrap();
	let names: Vec<&str> = archive.entries().iter().map(|e| e.name.as_str()).collect();
	assert_eq!(names, ["dir/x.png", "café.png"]);
	assert!(archive.find("dir/x.png").is_some());
	assert!(archive.find("/dir/x.png").is_some());
	assert!(archive.find("DIR/X.PNG").is_some());
	assert!(archive.find("dir/y.png").is_none());
}

#[test]
fn unicode_path_extra_field_names_the_entry() {
	let raw = b"caf?.png";
	let mut field = vec![1];
	field.extend_from_slice(&crc32(raw).to_le_bytes());
	field.extend_from_slice("café.png".as_bytes());
	let mut extra = UNICODE_PATH.to_le_bytes().to_vec();
	extra.extend_from_slice(&(field.len() as u16).to_le_bytes());
	extra.extend_from_slice(&field);
	let mut zip = Builder::new()
		.entry(raw, b"c", Method::Stored, 0)
		.finish(b"");
	// Splice the extra field into the central header (after its name).
	let central = zip
		.array_windows()
		.position(|&w| w == CENTRAL.to_le_bytes())
		.unwrap();
	zip[central + 30..central + 32].copy_from_slice(&(extra.len() as u16).to_le_bytes());
	let name_end = central + CENTRAL_LEN + raw.len();
	zip.splice(name_end..name_end, extra.iter().copied());
	let end = zip.len() - END_LEN;
	let size = u32::from_le_bytes(zip[end + 12..end + 16].try_into().unwrap());
	zip[end + 12..end + 16].copy_from_slice(&(size + extra.len() as u32).to_le_bytes());
	let archive = Archive::open(&zip).unwrap();
	assert_eq!(archive.entries()[0].name, "café.png");
}

#[test]
fn first_is_the_lowest_offset() {
	let mut zip = Builder::new()
		.stored("a.usda", b"a")
		.stored("b.png", b"b")
		.finish(b"");
	// Swap the two central headers: directory order no longer matches.
	let start = zip
		.array_windows()
		.position(|&w| w == CENTRAL.to_le_bytes())
		.unwrap();
	let len = CENTRAL_LEN + "a.usda".len();
	let first: Vec<u8> = zip[start..start + len].to_vec();
	let end = zip.len() - END_LEN;
	let second: Vec<u8> = zip[start + len..end].to_vec();
	zip.splice(start..end, second.into_iter().chain(first));
	let archive = Archive::open(&zip).unwrap();
	assert_eq!(archive.entries()[0].name, "b.png");
	assert_eq!(archive.first().unwrap().name, "a.usda");
}

#[test]
fn corruption_is_malformed() {
	let zip = Builder::new().stored("a.usda", b"#usda 1.0\n").finish(b"");
	let malformed = |bytes: &[u8]| match Archive::open(bytes) {
		Err(Error::Malformed(_)) => true,
		Err(_) => false,
		Ok(archive) => archive
			.entries()
			.iter()
			.any(|entry| matches!(archive.read(entry), Err(Error::Malformed(_)))),
	};
	assert!(malformed(b""));
	assert!(malformed(b"PK\x03\x04 not really"));
	assert!(malformed(&zip[..zip.len() - 1]));
	assert!(malformed(&zip[20..]));
	let mut crc = zip.clone();
	crc[LOCAL_LEN + "a.usda".len()] ^= 1;
	assert!(malformed(&crc));
	let mut directory = zip.clone();
	let at = directory
		.array_windows()
		.position(|&w| w == CENTRAL.to_le_bytes())
		.unwrap();
	directory[at] = b'X';
	assert!(malformed(&directory));
	let mut offset = zip.clone();
	offset[at + 42..at + 46].copy_from_slice(&1000u32.to_le_bytes());
	assert!(malformed(&offset));
	let mut size = zip;
	size[at + 20..at + 24].copy_from_slice(&999u32.to_le_bytes());
	size[at + 24..at + 28].copy_from_slice(&999u32.to_le_bytes());
	assert!(malformed(&size));
}

#[test]
fn deflate_lies_are_rejected() {
	let zip = Builder::new().deflated("a.txt", &text()).finish(b"");
	let at = zip
		.array_windows()
		.position(|&w| w == CENTRAL.to_le_bytes())
		.unwrap();
	let mut short_lie = zip.clone();
	short_lie[at + 24..at + 28].copy_from_slice(&1u32.to_le_bytes());
	let archive = Archive::open(&short_lie).unwrap();
	assert!(matches!(archive.read(&archive.entries()[0]), Err(Error::Malformed(_))));

	let mut huge_lie = zip.clone();
	huge_lie[at + 24..at + 28].copy_from_slice(&0x7fff_ffffu32.to_le_bytes());
	assert!(matches!(Archive::open(&huge_lie), Err(Error::TooLarge(_))));
	let open_unbounded = Archive::open_with_limits(&huge_lie, Limits::NONE).unwrap();
	assert!(matches!(
		open_unbounded.read_with_limits(&open_unbounded.entries()[0], Limits::DEFAULT),
		Err(Error::TooLarge(_))
	));
	assert!(matches!(
		open_unbounded.read_with_limits(&open_unbounded.entries()[0], Limits::NONE),
		Err(Error::Malformed(_))
	));

	let mut garbage = zip;
	garbage[LOCAL_LEN + "a.txt".len()] = 0xff;
	let archive = Archive::open(&garbage).unwrap();
	assert!(archive.read(&archive.entries()[0]).is_err());
}

#[test]
fn encrypted_and_unknown_methods_report_clear_errors() {
	let encrypted = Builder::new()
		.entry(b"a", b"x", Method::Stored, 1)
		.finish(b"");
	let archive = Archive::open(&encrypted).unwrap();
	assert!(archive.entries()[0].is_encrypted());
	assert!(matches!(archive.read(&archive.entries()[0]), Err(Error::Encrypted(_))));

	let lzma = Builder::new()
		.entry(b"a", b"x", Method::Other(14), UTF8)
		.finish(b"");
	let archive = Archive::open(&lzma).unwrap();
	assert_eq!(archive.entries()[0].method(), Method::Other(14));
	assert!(matches!(archive.read(&archive.entries()[0]), Err(Error::Unsupported(_))));
}

#[test]
fn limits_guard_entries_sizes_and_ratios() {
	let payload = b"A".repeat(8192);
	let zip = Builder::new()
		.deflated("a.txt", &payload)
		.stored("b.txt", b"hello")
		.finish(b"");

	let too_many = Limits { max_entries: 1, ..Limits::DEFAULT };
	assert!(matches!(Archive::open_with_limits(&zip, too_many), Err(Error::TooLarge(_))));

	let too_much_total = Limits { max_total_size: 4096, ..Limits::DEFAULT };
	assert!(matches!(Archive::open_with_limits(&zip, too_much_total), Err(Error::TooLarge(_))));

	let archive = Archive::open(&zip).unwrap();
	let a = archive.find("a.txt").unwrap();
	let too_large_entry = Limits { max_entry_size: 1024, ..Limits::DEFAULT };
	assert!(matches!(archive.read_with_limits(a, too_large_entry), Err(Error::TooLarge(_))));

	let tight_ratio = Limits { max_ratio: 10, ..Limits::DEFAULT };
	assert!(matches!(archive.read_with_limits(a, tight_ratio), Err(Error::TooLarge(_))));
}

#[test]
fn dos_timestamp_decodes_known_dates() {
	// 1980-01-01 00:00:00 UTC
	assert_eq!(dos_timestamp(0, 0x0021), Some(315_532_800));
	// 2000-03-01 12:30:00 UTC (leap year)
	let date = ((2000 - 1980) << 9) | (3 << 5) | 1;
	let time = (12 << 11) | (30 << 5);
	assert_eq!(dos_timestamp(time, date), Some(951_913_800));
	// Zero date means unset
	assert_eq!(dos_timestamp(0, 0), None);
}
