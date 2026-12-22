#![no_main]

use std::{
	io::{self, Cursor, Write},
	sync::LazyLock,
};

use libfuzzer_sys::fuzz_target;

const MAX_INPUT: usize = 1024 * 1024;
const MAX_OUTPUT: usize = 1024 * 1024;

static RESIDUAL_OLD: LazyLock<Vec<u8>> = LazyLock::new(|| {
	let mut state = 0x1234_5678_u32;
	(0..262_144)
		.map(|_| {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			state as u8
		})
		.collect()
});

#[derive(Default)]
struct BoundedOutput {
	written:   usize,
	exhausted: bool,
}

impl Write for BoundedOutput {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		if bytes.len() > MAX_OUTPUT - self.written {
			self.exhausted = true;
			return Err(io::Error::other("fuzz output budget exhausted"));
		}
		self.written += bytes.len();
		Ok(bytes.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

fuzz_target!(|input: &[u8]| {
	if input.len() > MAX_INPUT {
		return;
	}
	let Some((&selector, patch)) = input.split_first() else {
		return;
	};
	// Seed envelope: one old-source selector byte followed by unchanged
	// HDIFFSF20 bytes. 0 = empty, 1 = old.bin, 2 = deterministic upstream
	// residual source. Selector 3 additionally consumes a little-endian u16
	// old length, then that many old bytes (clamped to available input),
	// followed by arbitrary patch bytes.
	let (old, patch) = match selector % 4 {
		0 => (&[][..], patch),
		1 => (include_bytes!("../../tests/fixtures/old.bin").as_slice(), patch),
		2 => (RESIDUAL_OLD.as_slice(), patch),
		_ => {
			if patch.len() < 2 {
				return;
			}
			let length = usize::from(u16::from_le_bytes([patch[0], patch[1]])).min(patch.len() - 2);
			patch[2..].split_at(length)
		},
	};
	let mut output = BoundedOutput::default();
	// No preflight patch parser: compressed allocation amplification remains a
	// finding, subject to libFuzzer's process memory/timeout limits.
	let result = aiden_hpatch::apply(&mut Cursor::new(old), &mut Cursor::new(patch), &mut output);
	if let Ok(length) = result {
		assert!(!output.exhausted, "output budget error was swallowed");
		assert_eq!(length, output.written as u64);
	}
});
