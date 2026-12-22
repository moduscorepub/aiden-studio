//! JSON profiles with recognizable fields in the bounded header.

use crate::FileType as F;

impl F {
	/// Whether this format is a CPU, heap, or trace performance profile.
	pub const fn is_profile(self) -> bool {
		matches!(
			self,
			Self::CpuProfile
				| Self::FirefoxProfile
				| Self::FoldedProfile
				| Self::SpeedscopeProfile
				| Self::TraceProfile
				| Self::PerfText
				| Self::Pprof
				| Self::PerfProfile
				| Self::PprofGz
		)
	}
}

pub fn sniff(bytes: &[u8]) -> Option<F> {
	match bytes.first()? {
		b'{' | b'[' => {},
		_ => return None,
	}
	// The header can end partway through a UTF-8 character.
	let text = bytes.utf8_chunks().next()?.valid();
	if let Some(array) = text.strip_prefix('[') {
		let event = array.trim_start();
		return (event.starts_with('{')
			&& has_phase(event)
			&& ["\"ts\"", "\"pid\"", "\"tid\""]
				.iter()
				.any(|key| event.contains(key)))
		.then_some(F::TraceProfile);
	}
	if text.contains("speedscope.app/file-format-schema.json")
		|| (["\"shared\"", "\"frames\"", "\"profiles\""]
			.iter()
			.all(|key| text.contains(key))
			&& (text.contains("\"evented\"") || text.contains("\"sampled\"")))
	{
		Some(F::SpeedscopeProfile)
	} else if values(text, "\"traceEvents\"").any(|s| s.starts_with('[')) {
		Some(F::TraceProfile)
	} else if text.contains("\"meta\"")
		&& (text.contains("\"preprocessedProfileVersion\"")
			|| (text.contains("\"threads\"") && text.contains("\"stackTable\"")))
	{
		Some(F::FirefoxProfile)
	} else if ["\"nodes\"", "\"callFrame\"", "\"samples\""]
		.iter()
		.all(|key| text.contains(key))
	{
		Some(F::CpuProfile)
	} else {
		None
	}
}

fn values<'a>(text: &'a str, key: &'static str) -> impl Iterator<Item = &'a str> {
	text.match_indices(key).filter_map(move |(at, _)| {
		text[at + key.len()..]
			.trim_start()
			.strip_prefix(':')
			.map(str::trim_start)
	})
}

fn has_phase(text: &str) -> bool {
	values(text, "\"ph\"").any(|s| {
		matches!(s.as_bytes(), [
			b'"',
			b'X' | b'B' | b'E' | b'M' | b'P' | b'I' | b'C' | b'b' | b'e' | b'n' | b's' | b't' | b'f',
			b'"',
			..
		])
	})
}
