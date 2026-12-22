//! SPA PODs, the self-describing values `PipeWire` streams negotiate with:
//! the parameters a capture stream offers (formats, buffers, metadata) and
//! the format the producer settles on. libspa's builder is header-only
//! inline C, so these bytes are laid out here.
//!
//! # Layout
//!
//! A POD is a header of two native-endian `u32`s, the body's size in bytes
//! and its type, then the body, zero-padded to a multiple of 8 bytes (the
//! padding is not part of the size).
//!
//! | Type | Id | Body |
//! |---|---|---|
//! | `Id` | 3 | `u32` (size 4, then 4 bytes of padding) |
//! | `Int` | 4 | `i32` (size 4, then 4 bytes of padding) |
//! | `Rectangle` | 10 | width, height: `u32`s (size 8) |
//! | `Fraction` | 11 | numerator, denominator: `u32`s (size 8) |
//! | `Object` | 15 | object type, object id (the param id): `u32`s; then properties |
//! | `Choice` | 19 | choice type, flags (0): `u32`s; a child header (one value's size and type); the values back to back |
//!
//! A property is its key and flags (`u32`s) followed by one whole POD,
//! padding included. A choice's values are unpadded bodies: default, minimum,
//! maximum for a range (choice type 1); the default, then every allowed
//! value, for an enum (3); one mask for flags (4); just the value for none
//! (0).

/// `SPA_TYPE_Id`.
const TYPE_ID: u32 = 3;
/// `SPA_TYPE_Int`.
const TYPE_INT: u32 = 4;
/// `SPA_TYPE_Rectangle`.
const TYPE_RECTANGLE: u32 = 10;
/// `SPA_TYPE_Fraction`.
const TYPE_FRACTION: u32 = 11;
/// `SPA_TYPE_Object`.
const TYPE_OBJECT: u32 = 15;
/// `SPA_TYPE_Choice`.
const TYPE_CHOICE: u32 = 19;

/// `SPA_TYPE_OBJECT_Format`.
const OBJECT_FORMAT: u32 = 0x40003;
/// `SPA_TYPE_OBJECT_ParamBuffers`.
const OBJECT_PARAM_BUFFERS: u32 = 0x40004;
/// `SPA_TYPE_OBJECT_ParamMeta`.
const OBJECT_PARAM_META: u32 = 0x40005;

/// `SPA_PARAM_EnumFormat`: the formats a port can take.
pub const PARAM_ENUM_FORMAT: u32 = 3;
/// `SPA_PARAM_Format`: the format negotiated.
pub const PARAM_FORMAT: u32 = 4;
/// `SPA_PARAM_Buffers`.
const PARAM_BUFFERS: u32 = 5;
/// `SPA_PARAM_Meta`.
const PARAM_META: u32 = 6;

/// `SPA_FORMAT_mediaType`.
const FORMAT_MEDIA_TYPE: u32 = 1;
/// `SPA_FORMAT_mediaSubtype`.
const FORMAT_MEDIA_SUBTYPE: u32 = 2;
/// `SPA_FORMAT_VIDEO_format`.
const FORMAT_VIDEO_FORMAT: u32 = 0x20001;
/// `SPA_FORMAT_VIDEO_size`.
const FORMAT_VIDEO_SIZE: u32 = 0x20003;
/// `SPA_FORMAT_VIDEO_framerate`.
const FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;
/// `SPA_MEDIA_TYPE_video`.
const MEDIA_TYPE_VIDEO: u32 = 2;
/// `SPA_MEDIA_SUBTYPE_raw`.
const MEDIA_SUBTYPE_RAW: u32 = 1;

/// `SPA_PARAM_BUFFERS_dataType`.
const BUFFERS_DATA_TYPE: u32 = 6;
/// `SPA_PARAM_META_type`.
const META_TYPE: u32 = 1;
/// `SPA_PARAM_META_size`.
const META_SIZE: u32 = 2;

/// `SPA_CHOICE_None`.
const CHOICE_NONE: u32 = 0;
/// `SPA_CHOICE_Range`.
const CHOICE_RANGE: u32 = 1;
/// `SPA_CHOICE_Enum`.
const CHOICE_ENUM: u32 = 3;
/// `SPA_CHOICE_Flags`.
const CHOICE_FLAGS: u32 = 4;

/// `SPA_VIDEO_FORMAT_RGBx`.
pub const VIDEO_RGBX: u32 = 7;
/// `SPA_VIDEO_FORMAT_BGRx`.
pub const VIDEO_BGRX: u32 = 8;
/// `SPA_VIDEO_FORMAT_RGBA`.
pub const VIDEO_RGBA: u32 = 11;
/// `SPA_VIDEO_FORMAT_BGRA`.
pub const VIDEO_BGRA: u32 = 12;
/// `SPA_VIDEO_FORMAT_ARGB`.
pub const VIDEO_ARGB: u32 = 13;
/// `SPA_VIDEO_FORMAT_ABGR`.
pub const VIDEO_ABGR: u32 = 14;

/// `SPA_DATA_MemPtr`.
const DATA_MEM_PTR: u32 = 1;
/// `SPA_DATA_MemFd`.
const DATA_MEM_FD: u32 = 2;

/// `SPA_META_VideoDamage`.
pub const META_VIDEO_DAMAGE: u32 = 3;
/// `SPA_META_Cursor`.
pub const META_CURSOR: u32 = 5;

/// `sizeof(struct spa_meta_region)`: a damaged rectangle.
pub const REGION_SIZE: usize = 16;
/// `sizeof(struct spa_meta_cursor)`.
pub const CURSOR_SIZE: usize = 28;
/// `sizeof(struct spa_meta_bitmap)`.
pub const BITMAP_SIZE: usize = 20;
/// Damaged rectangles a buffer carries at most.
const DAMAGE_RECTS: i32 = 16;

/// A POD's bytes, 8-byte aligned as libspa reads them.
pub struct Pod {
	/// The bytes, in whole words (every POD is padded to 8).
	words: Vec<u64>,
}

impl Pod {
	/// What libpipewire takes (`const struct spa_pod *`).
	pub const fn as_ptr(&self) -> *const u8 {
		self.words.as_ptr().cast()
	}

	/// The encoded bytes.
	#[cfg(test)]
	fn bytes(&self) -> Vec<u8> {
		self
			.words
			.iter()
			.flat_map(|word| word.to_ne_bytes())
			.collect()
	}
}

/// A value a property holds.
#[derive(Clone, Copy)]
enum Value {
	/// An enumeration member (`Id`).
	Id(u32),
	/// A rectangle (`Rectangle`).
	Rectangle(u32, u32),
	/// A fraction (`Fraction`).
	Fraction(u32, u32),
	/// An integer (`Int`).
	Int(i32),
}

impl Value {
	/// Its POD type and unpadded body.
	fn body(self) -> (u32, [u8; 8], usize) {
		let mut body = [0; 8];
		match self {
			Self::Id(id) => {
				body[..4].copy_from_slice(&id.to_ne_bytes());
				(TYPE_ID, body, 4)
			},
			Self::Int(int) => {
				body[..4].copy_from_slice(&int.to_ne_bytes());
				(TYPE_INT, body, 4)
			},
			Self::Rectangle(width, height) => {
				body[..4].copy_from_slice(&width.to_ne_bytes());
				body[4..].copy_from_slice(&height.to_ne_bytes());
				(TYPE_RECTANGLE, body, 8)
			},
			Self::Fraction(num, denom) => {
				body[..4].copy_from_slice(&num.to_ne_bytes());
				body[4..].copy_from_slice(&denom.to_ne_bytes());
				(TYPE_FRACTION, body, 8)
			},
		}
	}
}

/// A property's value: one, or a choice of several of one type.
enum Prop<'a> {
	/// Exactly this.
	One(Value),
	/// `[default, min, max]`.
	Range([Value; 3]),
	/// The default, then every allowed value.
	Enum(&'a [Value]),
	/// A mask of allowed flags.
	Flags(Value),
}

/// Appends PODs to a byte buffer.
#[derive(Default)]
struct Writer {
	/// What is written so far.
	bytes: Vec<u8>,
}

impl Writer {
	/// Appends `value` in native byte order.
	fn u32(&mut self, value: u32) {
		self.bytes.extend_from_slice(&value.to_ne_bytes());
	}

	/// Zero-pads to the next multiple of 8 bytes.
	fn pad(&mut self) {
		self.bytes.resize(self.bytes.len().next_multiple_of(8), 0);
	}

	/// One whole value: header, body, padding.
	fn value(&mut self, value: Value) {
		let (kind, body, len) = value.body();
		self.u32(len as u32);
		self.u32(kind);
		self.bytes.extend_from_slice(&body[..len]);
		self.pad();
	}

	/// A choice of `values` (all of one type).
	fn choice(&mut self, choice: u32, values: &[Value]) {
		let (kind, _, len) = values[0].body();
		self.u32((16 + len * values.len()) as u32);
		self.u32(TYPE_CHOICE);
		self.u32(choice);
		self.u32(0);
		self.u32(len as u32);
		self.u32(kind);
		for &value in values {
			self.bytes.extend_from_slice(&value.body().1[..len]);
		}
		self.pad();
	}

	/// An object of `kind` for param `id` with `props` (key, value).
	fn object(kind: u32, id: u32, props: &[(u32, Prop<'_>)]) -> Pod {
		let mut writer = Self::default();
		writer.u32(0); // the body's size, known at the end
		writer.u32(TYPE_OBJECT);
		writer.u32(kind);
		writer.u32(id);
		for (key, prop) in props {
			writer.u32(*key);
			writer.u32(0);
			match prop {
				Prop::One(value) => writer.value(*value),
				Prop::Range(values) => writer.choice(CHOICE_RANGE, values),
				Prop::Enum(values) => writer.choice(CHOICE_ENUM, values),
				Prop::Flags(value) => writer.choice(CHOICE_FLAGS, &[*value]),
			}
		}
		let size = (writer.bytes.len() - 8) as u32;
		writer.bytes[..4].copy_from_slice(&size.to_ne_bytes());
		let words = writer
			.bytes
			.as_chunks::<8>()
			.0
			.iter()
			.map(|word| u64::from_ne_bytes(*word))
			.collect();
		Pod { words }
	}
}

/// The formats a capture stream takes: raw video in 4-byte BGR or RGB
/// orders (`BGRx` first: what the sink takes as is), any size up to 16384²
/// (`width` × `height` preferred), any frame rate. No DRM modifier: only
/// buffers in shared memory, never DMA-BUFs.
pub fn enum_format(width: u32, height: u32) -> Pod {
	let formats = [
		Value::Id(VIDEO_BGRX),
		Value::Id(VIDEO_BGRX),
		Value::Id(VIDEO_BGRA),
		Value::Id(VIDEO_RGBX),
		Value::Id(VIDEO_RGBA),
	];
	Writer::object(OBJECT_FORMAT, PARAM_ENUM_FORMAT, &[
		(FORMAT_MEDIA_TYPE, Prop::One(Value::Id(MEDIA_TYPE_VIDEO))),
		(FORMAT_MEDIA_SUBTYPE, Prop::One(Value::Id(MEDIA_SUBTYPE_RAW))),
		(FORMAT_VIDEO_FORMAT, Prop::Enum(&formats)),
		(
			FORMAT_VIDEO_SIZE,
			Prop::Range([
				Value::Rectangle(width, height),
				Value::Rectangle(1, 1),
				Value::Rectangle(16384, 16384),
			]),
		),
		(
			FORMAT_VIDEO_FRAMERATE,
			Prop::Range([Value::Fraction(60, 1), Value::Fraction(0, 1), Value::Fraction(1000, 1)]),
		),
	])
}

/// The buffers a capture stream takes: memory it can map (a pointer or a
/// memfd), never DMA-BUFs.
pub fn buffers() -> Pod {
	Writer::object(OBJECT_PARAM_BUFFERS, PARAM_BUFFERS, &[(
		BUFFERS_DATA_TYPE,
		Prop::Flags(Value::Int((1 << DATA_MEM_PTR) | (1 << DATA_MEM_FD))),
	)])
}

/// `CURSOR_META_SIZE(side, side)`: a cursor with a `side`² RGBA bitmap.
const fn cursor_meta_size(side: i32) -> i32 {
	(CURSOR_SIZE + BITMAP_SIZE) as i32 + side * side * 4
}

/// Cursor metadata on every buffer: the pointer's position, and its bitmap
/// (up to 1024² px) when it changes.
pub fn meta_cursor() -> Pod {
	Writer::object(OBJECT_PARAM_META, PARAM_META, &[
		(META_TYPE, Prop::One(Value::Id(META_CURSOR))),
		(
			META_SIZE,
			Prop::Range([
				Value::Int(cursor_meta_size(256)),
				Value::Int(cursor_meta_size(1)),
				Value::Int(cursor_meta_size(1024)),
			]),
		),
	])
}

/// Damage metadata on every buffer: up to 16 rectangles that changed.
pub fn meta_damage() -> Pod {
	let region = REGION_SIZE as i32;
	Writer::object(OBJECT_PARAM_META, PARAM_META, &[
		(META_TYPE, Prop::One(Value::Id(META_VIDEO_DAMAGE))),
		(
			META_SIZE,
			Prop::Range([
				Value::Int(region * DAMAGE_RECTS),
				Value::Int(region),
				Value::Int(region * DAMAGE_RECTS),
			]),
		),
	])
}

/// The raw video format a producer settled on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoFormat {
	/// `SPA_VIDEO_FORMAT_*`.
	pub format: u32,
	/// Frame width in px.
	pub width:  u32,
	/// Frame height in px.
	pub height: u32,
}

/// Reads `bytes` as a `Format` object of raw video: its pixel format and
/// size. A value still wrapped in a choice counts as its default (the first
/// value). `None` when the bytes are not that or are truncated.
pub fn video_format(bytes: &[u8]) -> Option<VideoFormat> {
	let (kind, body) = pod(bytes)?;
	if kind != TYPE_OBJECT || word(body, 0)? != OBJECT_FORMAT {
		return None;
	}
	let mut rest = body.get(8..)?;
	let (mut format, mut size, mut video, mut raw) = (None, None, false, false);
	while rest.len() >= 16 {
		let key = word(rest, 0)?;
		let value = rest.get(8..)?;
		let (kind, body) = pod(value)?;
		match first_value(kind, body) {
			Some((TYPE_ID, body)) if key == FORMAT_MEDIA_TYPE => {
				video = word(body, 0)? == MEDIA_TYPE_VIDEO;
			},
			Some((TYPE_ID, body)) if key == FORMAT_MEDIA_SUBTYPE => {
				raw = word(body, 0)? == MEDIA_SUBTYPE_RAW;
			},
			Some((TYPE_ID, body)) if key == FORMAT_VIDEO_FORMAT => format = Some(word(body, 0)?),
			Some((TYPE_RECTANGLE, body)) if key == FORMAT_VIDEO_SIZE => {
				size = Some((word(body, 0)?, word(body, 4)?));
			},
			_ => {},
		}
		let len = 8 + 8 + (word(value, 0)? as usize).next_multiple_of(8);
		rest = rest.get(len..)?;
	}
	let (width, height) = size?;
	(video && raw).then_some(VideoFormat { format: format?, width, height })
}

/// The type and body of the POD at the start of `bytes`.
fn pod(bytes: &[u8]) -> Option<(u32, &[u8])> {
	let size = word(bytes, 0)? as usize;
	Some((word(bytes, 4)?, bytes.get(8..8 + size)?))
}

/// A value's type and body, or a choice's first (default) value.
fn first_value(kind: u32, body: &[u8]) -> Option<(u32, &[u8])> {
	if kind != TYPE_CHOICE {
		return Some((kind, body));
	}
	let choice = word(body, 0)?;
	if ![CHOICE_NONE, CHOICE_RANGE, CHOICE_ENUM].contains(&choice) {
		return None;
	}
	let len = word(body, 8)? as usize;
	Some((word(body, 12)?, body.get(16..16 + len)?))
}

/// The native-endian `u32` at `at`.
fn word(bytes: &[u8], at: usize) -> Option<u32> {
	Some(u32::from_ne_bytes(*bytes.get(at..)?.first_chunk()?))
}

#[cfg(test)]
mod tests {
	use super::*;

	// Every expected byte string below is what libspa 1.4's own builder
	// (`spa_pod_builder_add_object`, `spa_format_video_raw_build`) wrote
	// for the same parameters on a little-endian host.

	#[test]
	#[cfg(target_endian = "little")]
	fn enum_format_matches_libspa() {
		let expected: &[u8] = &[
			0xe0, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x03, 0x00, 0x00,
			0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00,
			0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00,
			0x00, 0x13, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00,
			0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0c,
			0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
			0x03, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x13, 0x00, 0x00,
			0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0a, 0x00,
			0x00, 0x00, 0x80, 0x07, 0x00, 0x00, 0x38, 0x04, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
			0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x04, 0x00, 0x02, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x13, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0b, 0x00, 0x00, 0x00, 0x3c, 0x00,
			0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0xe8,
			0x03, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
		];
		assert_eq!(enum_format(1920, 1080).bytes(), expected);
	}

	#[test]
	#[cfg(target_endian = "little")]
	fn buffers_match_libspa() {
		let expected: &[u8] = &[
			0x30, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x04, 0x00, 0x04, 0x00, 0x05, 0x00, 0x00,
			0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0x13, 0x00,
			0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04,
			0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
		];
		assert_eq!(buffers().bytes(), expected);
	}

	#[test]
	#[cfg(target_endian = "little")]
	fn metas_match_libspa() {
		let cursor: &[u8] = &[
			0x50, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x05, 0x00, 0x04, 0x00, 0x06, 0x00, 0x00,
			0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00,
			0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00, 0x13, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x30, 0x00, 0x04,
			0x00, 0x34, 0x00, 0x00, 0x00, 0x30, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00,
		];
		let damage: &[u8] = &[
			0x50, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x05, 0x00, 0x04, 0x00, 0x06, 0x00, 0x00,
			0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00,
			0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x1c, 0x00, 0x00, 0x00, 0x13, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
			0x00, 0x10, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
		];
		assert_eq!(meta_cursor().bytes(), cursor);
		assert_eq!(meta_damage().bytes(), damage);
	}

	#[test]
	#[cfg(target_endian = "little")]
	fn reads_a_fixated_format() {
		// `spa_format_video_raw_build`: RGBx 1280×720, framerate 0/1, max 60/1.
		let bytes: &[u8] = &[
			0x98, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x04, 0x00, 0x00,
			0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00,
			0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
			0x00, 0x03, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00,
			0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00, 0x00,
			0x05, 0x00, 0x00, 0xd0, 0x02, 0x00, 0x00, 0x04, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00,
			0x08, 0x00, 0x00, 0x00, 0x0b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
			0x00, 0x05, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0b, 0x00,
			0x00, 0x00, 0x3c, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
		];
		assert_eq!(
			video_format(bytes),
			Some(VideoFormat { format: VIDEO_RGBX, width: 1280, height: 720 })
		);
	}

	#[test]
	#[cfg(target_endian = "little")]
	fn reads_a_format_still_in_choices() {
		// BGRA as a one-value enum, 2560×1600 as the default of a range.
		let bytes: &[u8] = &[
			0x98, 0x00, 0x00, 0x00, 0x0f, 0x00, 0x00, 0x00, 0x03, 0x00, 0x04, 0x00, 0x04, 0x00, 0x00,
			0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00,
			0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
			0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00,
			0x00, 0x13, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00,
			0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x0c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03,
			0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x13, 0x00, 0x00, 0x00,
			0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x00,
			0x00, 0x00, 0x0a, 0x00, 0x00, 0x40, 0x06, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00,
			0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00,
		];
		assert_eq!(
			video_format(bytes),
			Some(VideoFormat { format: VIDEO_BGRA, width: 2560, height: 1600 })
		);
	}

	#[test]
	fn rejects_what_is_not_raw_video() {
		// Our own EnumFormat reads back as its defaults.
		let offer = enum_format(800, 600).bytes();
		assert_eq!(
			video_format(&offer),
			Some(VideoFormat { format: VIDEO_BGRX, width: 800, height: 600 })
		);
		// Truncated anywhere: nothing, never a panic.
		for len in 0..offer.len() {
			let _ = video_format(&offer[..len]);
		}
		assert_eq!(video_format(&offer[..offer.len() - 8]), None);
		// Buffers are not a format.
		assert_eq!(video_format(&buffers().bytes()), None);
	}
}
