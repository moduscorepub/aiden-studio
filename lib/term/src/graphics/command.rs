//! Parsing of the kitty graphics protocol control data: the comma separated
//! `key=value` list and the base64 payload of an `APC G … ST` command.
//!
//! The same keys and value types as the protocol, and the same rejection of
//! unknown keys, missing `=`, and missing
//! or oversized numbers. The payload is handed back still base64 encoded;
//! its consumer decodes it leniently, see
//! [`decode_prefix_into`](aiden_encoding::base64::decode_prefix_into).
//! Malformed control data is *not* answered: kitty logs it and drops the
//! command.

/// The overall action of a graphics command, kitty's `a` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	/// `a=f`: transmit data for an animation frame.
	Frame,
	/// `a=a`: control an animation.
	Animate,
	/// `a=c`: compose animation frames.
	Compose,
	/// `a=d`: delete images and/or placements.
	Delete,
	/// `a=p`: put (display) a previously transmitted image.
	Put,
	/// `a=q`: try to load the image and reply, but do not store it.
	Query,
	/// `a=T` (the default action): transmit data and display the image.
	TransmitAndPut,
	/// `a=t`: transmit image data without displaying it.
	Transmit,
}

/// Where the image data comes from, kitty's `t` key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transmission {
	/// `t=d` (the default): the data is in the escape code itself.
	Direct,
	/// `t=f`: the data is in a regular file.
	File,
	/// `t=t`: the data is in a temporary file the terminal must delete.
	TempFile,
	/// `t=s`: the data is in a POSIX shared memory object.
	Shm,
}

/// Which placements or images a delete command (kitty's `d` key) targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteKind {
	/// `a`/`A`: every placement visible on screen (never affects cell images).
	All,
	/// `c`/`C`: every placement that intersects the cursor cell.
	Cursor,
	/// `f`/`F`: animation frames.
	Frames,
	/// `i`/`I`: every placement of the image given by `i` (or one placement when
	/// `p` is given as well).
	Image,
	/// `n`/`N`: like `Image` but the image is picked by its `I` number.
	Number,
	/// `p`/`P`: every placement that intersects the cell at `x`,`y`.
	Cell,
	/// `q`/`Q`: like `Cell`, but only placements with the `z` z-index.
	CellWithZ,
	/// `r`/`R`: every image whose id is between `x` and `y` inclusive.
	IdRange,
	/// `x`/`X`: every placement that intersects column `x`.
	Column,
	/// `y`/`Y`: every placement that intersects row `y`.
	Row,
	/// `z`/`Z`: every placement with the z-index `z`.
	Z,
}

/// A delete command's `d` key: what to delete and whether to free image data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteSpec {
	/// Which images/placements to delete.
	pub kind: DeleteKind,
	/// The uppercase variant of the key, which also frees the image data
	/// (`true`) rather than only removing the placements (`false`).
	pub free: bool,
}

impl Default for DeleteSpec {
	/// The default delete action, kitty's absent `d` key: `d=a`, the plain
	/// lowercase form.
	fn default() -> Self {
		Self { kind: DeleteKind::All, free: false }
	}
}

/// A parsed graphics command: every key of both the `GraphicsCommand` and the
/// control-data reference.
///
/// Several keys mean different things depending on the action; the field
/// documentation names both meanings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
	/// `a`, the action; `None` when the key was absent (kitty's default is
	/// transmit, except for a chunk continuing an `a=f` upload).
	pub action:              Option<Action>,
	/// `o`: whether the payload is zlib compressed (`o=z`).
	pub compressed:          bool,
	/// `d`, the delete action; `None` when the key was absent (defaults to
	/// [`DeleteSpec::default`]).
	pub delete_action:       Option<DeleteSpec>,
	/// `t`, the transmission medium; `None` when the key was absent, in which
	/// case the payload travels in the command itself.
	pub transmission:        Option<Transmission>,
	/// `f`: the format of the data, 24 (RGB), 32 (RGBA) or 100 (PNG); 0 means
	/// "not given", i.e. RGBA.
	pub format:              u32,
	/// `m`: whether more chunks of this upload follow.
	pub more:                bool,
	/// `i`: the image id.
	pub id:                  u32,
	/// `I`: the image number (an alternative to `i`, not unique).
	pub image_number:        u32,
	/// `p`: the placement id.
	pub placement_id:        u32,
	/// `q`: response suppression, 1 for `OK`, 2 for everything.
	pub quiet:               u32,
	/// `w`: the pixel width of the source rectangle to display, or of the
	/// rectangle an animation frame's data covers.
	pub width:               u32,
	/// `h`: the pixel height of the source rectangle to display, or of the
	/// rectangle an animation frame's data covers.
	pub height:              u32,
	/// `x`: the left edge in pixels of the source rectangle to display, the left
	/// pixel of an animation frame, or the destination `x` of a compose command.
	pub x:                   u32,
	/// `y`: the top edge in pixels of the source rectangle to display, the top
	/// pixel of an animation frame, or the destination `y` of a compose command.
	pub y:                   u32,
	/// `s`: the width in pixels of the transmitted image data.
	pub data_width:          u32,
	/// `v`: the height in pixels of the transmitted image data.
	pub data_height:         u32,
	/// `S`: how many bytes of a file or shared memory object to read.
	pub data_size:           u32,
	/// `O`: the offset in a file or shared memory object to read from.
	pub data_offset:         u32,
	/// `c`: the width of the placement in cells, the 1-based frame number of an
	/// animation frame to create, or the destination frame of a compose command.
	pub num_cells:           u32,
	/// `r`: the height of the placement in cells, the 1-based frame number an
	/// animation command affects, or the source frame of a compose command.
	pub num_lines:           u32,
	/// `X`: the pixel offset within the first cell, or the source `x` of a
	/// compose command.
	pub cell_x:              u32,
	/// `Y`: the pixel offset within the first cell, or the source `y` of a
	/// compose command.
	pub cell_y:              u32,
	/// `z`: the z-index of the placement, the gap in milliseconds of an
	/// animation frame, or the z-index a delete command selects.
	pub z:                   i32,
	/// `C`: the cursor movement policy (1 = do not move the cursor), or the
	/// compose mode (`C=1` = overwrite instead of blending).
	pub cursor_movement:     u32,
	/// `U`: whether to create an invisible *virtual* placement for use by
	/// Unicode placeholders (`U=1`).
	pub unicode_placement:   bool,
	/// `P`: the id of the image a relative placement is positioned against.
	pub parent_id:           u32,
	/// `Q`: the placement id within the parent image, 0 for its first placement.
	pub parent_placement_id: u32,
	/// `N`: usage hints from the client (only `N=1`, transient, is defined).
	pub usage_hints:         u32,
	/// `H`: how many cells to the right of its parent a relative placement is.
	pub h_offset:            i32,
	/// `V`: how many cells below its parent a relative placement is.
	pub v_offset:            i32,
}

/// Why a graphics command could not be parsed. Kitty only logs these (it sends
/// no reply), so the caller decides what to do with them.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
	/// A control data key that is not part of the protocol.
	#[error("Malformed graphics command control block, invalid key character: 0x{0:x}")]
	InvalidKey(u8),
	/// A key not followed by `=`.
	#[error("Malformed graphics command control block, no = after key")]
	NoEquals,
	/// A flag key (`a`, `d`, `t`, `o`) without a value or with an unknown one.
	#[error("Malformed graphics command control block, invalid flag value for key {0}: 0x{1:x}")]
	InvalidFlag(u8, u8),
	/// A flag key with no value at all, at the end of the command.
	#[error("Malformed graphics command control block, expecting a flag value for key: {0}")]
	NoFlagValue(u8),
	/// A numeric key without any digits.
	#[error("Malformed graphics command control block, expecting an integer value for key: {0}")]
	NoNumber(u8),
	/// A numeric value larger than a 32-bit integer.
	#[error("Malformed graphics command control block, number is too large")]
	NumberTooLarge,
	/// Something other than `,` or `;` after a value.
	#[error(
		"Malformed graphics command control block, expecting a , or semi-colon after a value, \
		 found: 0x{0:x}"
	)]
	ExpectedSeparator(u8),
	/// `a=q` without an image id, which kitty logs and ignores.
	#[error("Query graphics command without image id")]
	QueryWithoutImageId,
	/// `a=p` (or an animation command) without an image id or number.
	#[error("Put graphics command without image id or number")]
	PutWithoutImage,
}

const fn value_state_for(key: u8) -> Option<State> {
	match key {
		b'a' | b'd' | b't' | b'o' => Some(State::Flag),
		b'f' | b'm' | b'i' | b'I' | b'p' | b'q' | b'w' | b'h' | b'x' | b'y' | b'v' | b's' | b'S'
		| b'O' | b'c' | b'r' | b'X' | b'Y' | b'C' | b'U' | b'P' | b'Q' | b'N' => Some(State::Uint),
		b'z' | b'H' | b'V' => Some(State::Int),
		_ => None,
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
	Key,
	Equal,
	Flag,
	Uint,
	Int,
	AfterValue,
	Payload,
}

/// The maximum number of digits of a numeric value; the rest are ignored, as in
/// kitty.
const MAX_DIGITS: usize = 10;

/// Parse the body of a graphics command: everything after the `G` of the APC,
/// i.e. `<control data>[;<base64 payload>]`.
///
/// The returned command is parsed from the control data, alongside the payload
/// following the `;`, still base64 encoded (empty
/// without one); callers that need kitty's behavior must ignore the command
/// (and send no reply) when this fails.
pub fn parse(body: &[u8]) -> Result<(Command, &[u8]), ParseError> {
	let mut payload: &[u8] = &[];
	let mut cmd = Command::default();
	let mut pos = 0;
	let mut state = State::Key;
	let mut value_state = State::Flag;
	let mut key = b'a';
	if body.first() == Some(&b';') {
		state = State::AfterValue;
	}
	while pos < body.len() {
		match state {
			State::Key => {
				key = body[pos];
				pos += 1;
				value_state = value_state_for(key).ok_or(ParseError::InvalidKey(key))?;
				state = State::Equal;
			},
			State::Equal => {
				let b = *body.get(pos).ok_or(ParseError::NoEquals)?;
				if b != b'=' {
					return Err(ParseError::NoEquals);
				}
				pos += 1;
				state = value_state;
			},
			State::Flag => {
				let value = body[pos];
				pos += 1;
				store_flag(&mut cmd, key, value)?;
				state = State::AfterValue;
			},
			State::Uint => {
				let value = read_number(body, &mut pos, key)?;
				store_uint(&mut cmd, key, value);
				state = State::AfterValue;
			},
			State::Int => {
				let negative = body.get(pos) == Some(&b'-');
				if negative {
					pos += 1;
				}
				let value = read_number(body, &mut pos, key)?;
				let value = if negative {
					(value as i32).wrapping_neg()
				} else {
					value as i32
				};
				store_int(&mut cmd, key, value);
				state = State::AfterValue;
			},
			State::AfterValue => {
				let b = body[pos];
				pos += 1;
				match b {
					b',' => state = State::Key,
					b';' => state = State::Payload,
					_ => return Err(ParseError::ExpectedSeparator(b)),
				}
			},
			State::Payload => {
				payload = &body[pos..];
				pos = body.len();
			},
		}
	}
	match state {
		State::Key | State::AfterValue | State::Payload => {},
		State::Equal => return Err(ParseError::NoEquals),
		State::Flag => return Err(ParseError::NoFlagValue(key)),
		State::Uint | State::Int => return Err(ParseError::NoNumber(key)),
	}
	Ok((cmd, payload))
}

/// Read an unsigned 32-bit value, as kitty does: at most ten digits, the value
/// must not exceed `u32::MAX`.
fn read_number(body: &[u8], pos: &mut usize, key: u8) -> Result<u32, ParseError> {
	let start = *pos;
	let mut value: u64 = 0;
	while *pos < body.len() && *pos - start < MAX_DIGITS {
		let digit = body[*pos].wrapping_sub(b'0');
		if digit > 9 {
			break;
		}
		value = value * 10 + u64::from(digit);
		*pos += 1;
	}
	if *pos == start {
		return Err(ParseError::NoNumber(key));
	}
	u32::try_from(value).map_err(|_| ParseError::NumberTooLarge)
}

/// Store a single character flag value, rejecting unknown ones.
fn store_flag(cmd: &mut Command, key: u8, value: u8) -> Result<(), ParseError> {
	let flag_error = || ParseError::InvalidFlag(key, value);
	match key {
		b'a' => {
			cmd.action = Some(match value {
				b'a' => Action::Animate,
				b'c' => Action::Compose,
				b'd' => Action::Delete,
				b'f' => Action::Frame,
				b'p' => Action::Put,
				b'q' => Action::Query,
				b'T' => Action::TransmitAndPut,
				b't' => Action::Transmit,
				_ => return Err(flag_error()),
			});
		},
		b'd' => {
			cmd.delete_action = Some(DeleteSpec {
				kind: match value.to_ascii_lowercase() {
					b'a' => DeleteKind::All,
					b'c' => DeleteKind::Cursor,
					b'f' => DeleteKind::Frames,
					b'i' => DeleteKind::Image,
					b'n' => DeleteKind::Number,
					b'p' => DeleteKind::Cell,
					b'q' => DeleteKind::CellWithZ,
					b'r' => DeleteKind::IdRange,
					b'x' => DeleteKind::Column,
					b'y' => DeleteKind::Row,
					b'z' => DeleteKind::Z,
					_ => return Err(flag_error()),
				},
				free: value.is_ascii_uppercase(),
			});
		},
		b't' => {
			cmd.transmission = Some(match value {
				b'd' => Transmission::Direct,
				b'f' => Transmission::File,
				b's' => Transmission::Shm,
				b't' => Transmission::TempFile,
				_ => return Err(flag_error()),
			});
		},
		b'o' => {
			if value != b'z' {
				return Err(flag_error());
			}
			cmd.compressed = true;
		},
		_ => return Err(flag_error()),
	}
	Ok(())
}

/// Store an unsigned value.
const fn store_uint(cmd: &mut Command, key: u8, value: u32) {
	match key {
		b'f' => cmd.format = value,
		b'm' => cmd.more = value != 0,
		b'i' => cmd.id = value,
		b'I' => cmd.image_number = value,
		b'p' => cmd.placement_id = value,
		b'q' => cmd.quiet = value,
		b'w' => cmd.width = value,
		b'h' => cmd.height = value,
		b'x' => cmd.x = value,
		b'y' => cmd.y = value,
		b'v' => cmd.data_height = value,
		b's' => cmd.data_width = value,
		b'S' => cmd.data_size = value,
		b'O' => cmd.data_offset = value,
		b'c' => cmd.num_cells = value,
		b'r' => cmd.num_lines = value,
		b'X' => cmd.cell_x = value,
		b'Y' => cmd.cell_y = value,
		b'C' => cmd.cursor_movement = value,
		b'U' => cmd.unicode_placement = value != 0,
		b'P' => cmd.parent_id = value,
		b'Q' => cmd.parent_placement_id = value,
		b'N' => cmd.usage_hints = value,
		_ => {},
	}
}

/// Store a signed value.
const fn store_int(cmd: &mut Command, key: u8, value: i32) {
	match key {
		b'z' => cmd.z = value,
		b'H' => cmd.h_offset = value,
		b'V' => cmd.v_offset = value,
		_ => {},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn body(s: &str) -> Vec<u8> {
		s.as_bytes().to_vec()
	}

	/// The command `body` parses to, its payload dropped.
	fn parse(body: &[u8]) -> Result<Command, ParseError> {
		super::parse(body).map(|(cmd, _)| cmd)
	}

	#[test]
	fn every_key_parses() {
		let cmd = parse(&body(
			"a=T,f=24,t=f,o=z,m=1,i=1,I=2,p=3,q=4,w=5,h=6,x=7,y=8,s=9,v=10,S=11,O=12,c=13,r=14,X=15,\
			 Y=16,z=-17,C=1,U=1,P=18,Q=19,N=1,H=-20,V=21",
		))
		.unwrap();
		assert_eq!(cmd.action, Some(Action::TransmitAndPut));
		assert_eq!(cmd.format, 24);
		assert_eq!(cmd.transmission, Some(Transmission::File));
		assert!(cmd.compressed);
		assert!(cmd.more);
		assert_eq!((cmd.id, cmd.image_number, cmd.placement_id, cmd.quiet), (1, 2, 3, 4));
		assert_eq!((cmd.width, cmd.height), (5, 6));
		assert_eq!((cmd.x, cmd.y), (7, 8));
		assert_eq!((cmd.data_width, cmd.data_height), (9, 10));
		assert_eq!((cmd.data_size, cmd.data_offset), (11, 12));
		assert_eq!((cmd.num_cells, cmd.num_lines), (13, 14));
		assert_eq!((cmd.cell_x, cmd.cell_y), (15, 16));
		assert_eq!(cmd.z, -17);
		assert_eq!(cmd.cursor_movement, 1);
		assert!(cmd.unicode_placement);
		assert_eq!((cmd.parent_id, cmd.parent_placement_id), (18, 19));
		assert_eq!(cmd.usage_hints, 1);
		assert_eq!((cmd.h_offset, cmd.v_offset), (-20, 21));
	}

	#[test]
	fn actions_and_flags() {
		for (text, action) in [
			("a=t", Action::Transmit),
			("a=T", Action::TransmitAndPut),
			("a=q", Action::Query),
			("a=p", Action::Put),
			("a=d", Action::Delete),
			("a=f", Action::Frame),
			("a=a", Action::Animate),
			("a=c", Action::Compose),
		] {
			assert_eq!(parse(&body(text)).unwrap().action, Some(action), "{text}");
		}
		for (text, kind, free) in [
			("d=a", DeleteKind::All, false),
			("d=A", DeleteKind::All, true),
			("d=c", DeleteKind::Cursor, false),
			("d=C", DeleteKind::Cursor, true),
			("d=f", DeleteKind::Frames, false),
			("d=F", DeleteKind::Frames, true),
			("d=i", DeleteKind::Image, false),
			("d=I", DeleteKind::Image, true),
			("d=n", DeleteKind::Number, false),
			("d=N", DeleteKind::Number, true),
			("d=p", DeleteKind::Cell, false),
			("d=P", DeleteKind::Cell, true),
			("d=q", DeleteKind::CellWithZ, false),
			("d=Q", DeleteKind::CellWithZ, true),
			("d=r", DeleteKind::IdRange, false),
			("d=R", DeleteKind::IdRange, true),
			("d=x", DeleteKind::Column, false),
			("d=X", DeleteKind::Column, true),
			("d=y", DeleteKind::Row, false),
			("d=Y", DeleteKind::Row, true),
			("d=z", DeleteKind::Z, false),
			("d=Z", DeleteKind::Z, true),
		] {
			let cmd = parse(&body(text)).unwrap();
			assert_eq!(cmd.delete_action, Some(DeleteSpec { kind, free }), "{text}");
		}
		for (text, transmission) in [
			("t=d", Transmission::Direct),
			("t=f", Transmission::File),
			("t=t", Transmission::TempFile),
			("t=s", Transmission::Shm),
		] {
			assert_eq!(parse(&body(text)).unwrap().transmission, Some(transmission), "{text}");
		}
	}

	#[test]
	fn signed_values_wrap_like_kitty() {
		assert_eq!(parse(&body("z=-1")).unwrap().z, -1);
		assert_eq!(parse(&body("z=2147483647")).unwrap().z, i32::MAX);
		assert_eq!(parse(&body("z=-2147483648")).unwrap().z, i32::MIN);
		// Values above i32::MAX wrap: kitty negates the cast value in C.
		assert_eq!(parse(&body("z=3000000000")).unwrap().z, 3000000000u32 as i32);
		assert_eq!(parse(&body("z=-3000000000")).unwrap().z, (3000000000u32 as i32).wrapping_neg());
		assert_eq!(parse(&body("H=-3,V=4")).unwrap().h_offset, -3);
		assert_eq!(parse(&body("H=-3,V=4")).unwrap().v_offset, 4);
	}

	#[test]
	fn payload_is_everything_after_the_semicolon() {
		assert_eq!(super::parse(b"a=t;YWJjZA==").unwrap().1, b"YWJjZA==");
		assert_eq!(super::parse(b"a=t;").unwrap().1, b"");
		assert_eq!(super::parse(b"a=t").unwrap().1, b"");
		assert_eq!(parse(&body(";YWJj")).unwrap().action, None);
		assert_eq!(super::parse(b";YWJj").unwrap().1, b"YWJj");
	}

	#[test]
	fn missing_action_is_none() {
		let cmd = parse(&body("i=1")).unwrap();
		assert_eq!(cmd.action, None);
		assert_eq!(cmd.id, 1);
		assert_eq!(parse(&body("")).unwrap(), Command::default());
	}

	#[test]
	fn trailing_comma_is_accepted() {
		assert_eq!(parse(&body("i=1,")).unwrap().id, 1);
	}

	#[test]
	fn malformed_commands_are_rejected() {
		assert_eq!(parse(&body("j=1")), Err(ParseError::InvalidKey(b'j')));
		assert_eq!(parse(&body(",a=t")), Err(ParseError::InvalidKey(b',')));
		assert_eq!(parse(&body("i")), Err(ParseError::NoEquals));
		assert_eq!(parse(&body("i1")), Err(ParseError::NoEquals));
		assert_eq!(parse(&body("a=x")), Err(ParseError::InvalidFlag(b'a', b'x')));
		assert_eq!(parse(&body("d=k")), Err(ParseError::InvalidFlag(b'd', b'k')));
		assert_eq!(parse(&body("t=x")), Err(ParseError::InvalidFlag(b't', b'x')));
		assert_eq!(parse(&body("o=x")), Err(ParseError::InvalidFlag(b'o', b'x')));
		assert_eq!(parse(&body("i=x")), Err(ParseError::NoNumber(b'i')));
		assert_eq!(parse(&body("i=")), Err(ParseError::NoNumber(b'i')));
		assert_eq!(parse(&body("a")), Err(ParseError::NoEquals));
		assert_eq!(parse(&body("a=")), Err(ParseError::NoFlagValue(b'a')));
		assert_eq!(parse(&body("i=1x")), Err(ParseError::ExpectedSeparator(b'x')));
		assert_eq!(parse(&body("i=1,")), Ok(parse(&body("i=1")).unwrap()));
	}

	#[test]
	fn numbers_are_capped_at_ten_digits() {
		// Only the first ten digits are read; the eleventh is then an unexpected
		// character, exactly as in kitty.
		assert_eq!(parse(&body("i=12345678901")), Err(ParseError::ExpectedSeparator(b'1')));
		// Ten digits that overflow a 32-bit integer are rejected.
		assert_eq!(parse(&body("i=9999999999")), Err(ParseError::NumberTooLarge));
		assert_eq!(parse(&body("i=4294967296")), Err(ParseError::NumberTooLarge));
		// Ten digits that fit are accepted.
		assert_eq!(parse(&body("i=4294967295")), Ok(Command { id: u32::MAX, ..Command::default() }));
		assert_eq!(
			parse(&body("i=1000000000")),
			Ok(Command { id: 1000000000, ..Command::default() })
		);
	}

	#[test]
	fn quiet_and_more_are_numbers_and_flags() {
		let cmd = parse(&body("q=2,m=3")).unwrap();
		assert_eq!(cmd.quiet, 2);
		assert!(cmd.more);
		assert!(!parse(&body("m=0")).unwrap().more);
		assert!(parse(&body("U=2")).unwrap().unicode_placement);
		assert!(parse(&body("U=1")).unwrap().unicode_placement);
	}
}
