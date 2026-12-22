#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;

struct Choices<'a> {
	bytes:    &'a [u8],
	position: usize,
}

impl Choices<'_> {
	fn byte(&mut self) -> u8 {
		let value = self.bytes.get(self.position).copied().unwrap_or(0);
		self.position += 1;
		value
	}

	fn bytes(&mut self, length: usize) -> Vec<u8> {
		(0..length).map(|_| self.byte()).collect()
	}
}

// HDiffPatch integers are MSB-first. Signed old deltas reserve bit 7 for
// the sign and bit 6 for continuation in their first byte.
fn integer(mut value: usize, negative: Option<bool>, output: &mut Vec<u8>) {
	let first_limit = if negative.is_some() { 64 } else { 128 };
	let mut suffix = [0u8; 10];
	let mut count = 0;
	while value >= first_limit {
		suffix[count] = (value & 127) as u8;
		count += 1;
		value >>= 7;
	}
	output.push(
		value as u8
			| if negative == Some(true) { 128 } else { 0 }
			| if count != 0 { first_limit as u8 } else { 0 },
	);
	for index in (0..count).rev() {
		output.push(suffix[index] | if index != 0 { 128 } else { 0 });
	}
}

fn uint(value: usize, output: &mut Vec<u8>) {
	integer(value, None, output);
}

fuzz_target!(|input: &[u8]| {
	if input.len() > 16 * 1024 {
		return;
	}
	// Independently exercise the production encoder with arbitrary byte strings.
	// This oracle does not depend on the crafted raw patch encoder below.
	let split = input.first().copied().map_or_default(usize::from) * 8;
	let (source, target) = input.split_at(split.min(input.len()));
	let source = &source[..source.len().min(2048)];
	let target = &target[..target.len().min(2048)];
	let mut encoded_storage = [0u8; 64 * 1024];
	let mut encoded = Cursor::new(encoded_storage.as_mut_slice());
	let encoded_size =
		aiden_hpatch::diff(source, target, &mut encoded).expect("bounded byte strings must encode");
	assert_eq!(encoded_size, encoded.position());
	let mut decoded_storage = [0u8; 2048];
	let mut decoded = Cursor::new(decoded_storage.as_mut_slice());
	let decoded_size = aiden_hpatch::apply(
		&mut Cursor::new(source),
		&mut Cursor::new(&encoded.get_ref()[..encoded_size as usize]),
		&mut decoded,
	)
	.expect("production-generated patch must apply");
	assert_eq!(decoded_size, target.len() as u64);
	assert_eq!(decoded.position(), decoded_size);
	assert_eq!(&decoded.get_ref()[..decoded_size as usize], target);

	let mut choices = Choices { bytes: input, position: 0 };
	let steps = 2 + usize::from(choices.byte() % 7);
	let old = choices.bytes(512);
	let mut expected = Vec::new();
	let mut payload = Vec::new();
	let mut old_end = 0;
	let mut cover_count = 0;
	let mut memory = 0;
	for step in 0..steps {
		let count = 2 + usize::from(choices.byte() % 3);
		let mut covers = Vec::new();
		let mut literals = Vec::new();
		let mut slices = Vec::new();
		for index in 0..count {
			// Alternate high/low source positions to guarantee both signs,
			// retaining old_end across step boundaries.
			let position = usize::from(choices.byte() % 192) + if index % 2 == 0 { 256 } else { 0 };
			let length = 1 + usize::from(choices.byte() % 64);
			let gap_length = usize::from(choices.byte() % 17);
			let gap = choices.bytes(gap_length);
			integer(position.abs_diff(old_end), Some(position < old_end), &mut covers);
			uint(gap.len(), &mut covers);
			uint(length, &mut covers);
			literals.extend_from_slice(&gap);
			slices.push((position, length, gap));
			old_end = position + length;
			cover_count += 1;
		}
		let total: usize = slices.iter().map(|(_, length, _)| length).sum();
		// Every step starts a fresh zero run; alternating zero-prefix lengths
		// exercise reset even when the preceding step ended in a literal run.
		// Runs span cover boundaries independently of literal gaps.
		let zeros = if step % 2 == 0 {
			0
		} else {
			usize::from(choices.byte()) % (total + 1)
		};
		let additions = choices.bytes(total - zeros);
		let mut residual = Vec::new();
		uint(zeros, &mut residual);
		uint(additions.len(), &mut residual);
		residual.extend_from_slice(&additions);
		let mut offset = 0;
		for (position, length, gap) in slices {
			expected.extend_from_slice(&gap);
			for &byte in &old[position..position + length] {
				let delta = if offset < zeros {
					0
				} else {
					additions[offset - zeros]
				};
				expected.push(byte.wrapping_add(delta));
				offset += 1;
			}
		}
		if step + 1 == steps {
			let trailing_length = usize::from(choices.byte() % 33);
			let trailing = choices.bytes(trailing_length);
			integer(0, Some(false), &mut covers);
			uint(trailing.len(), &mut covers);
			uint(0, &mut covers);
			literals.extend_from_slice(&trailing);
			expected.extend_from_slice(&trailing);
			cover_count += 1;
		}
		memory = memory.max(covers.len() + residual.len());
		uint(covers.len(), &mut payload);
		uint(residual.len(), &mut payload);
		payload.extend_from_slice(&covers);
		payload.extend_from_slice(&residual);
		payload.extend_from_slice(&literals);
	}
	let mut patch = b"HDIFFSF20&\0".to_vec();
	for value in [expected.len(), old.len(), cover_count, memory, payload.len(), 0] {
		uint(value, &mut patch);
	}
	patch.extend_from_slice(&payload);
	// Generated sizes are bounded by 8 * 4 * (64 + 16) + 32 = 2592 bytes.
	// A fixed writer also catches accidental overproduction without allocating.
	let mut storage = [0u8; 2592];
	let mut output = Cursor::new(storage.as_mut_slice());
	let length =
		aiden_hpatch::apply(&mut Cursor::new(&old), &mut Cursor::new(&patch), &mut output)
			.expect("generated valid patch must apply");
	assert_eq!(length, expected.len() as u64);
	assert_eq!(output.position(), length);
	assert_eq!(&output.get_ref()[..length as usize], expected.as_slice());
});
