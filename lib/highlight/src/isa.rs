//! The instruction set of an assembly source. `.s`, `.S` and `.asm` name
//! none, while x86 and ARM64 assembly differ in comment characters,
//! registers and immediates: a word of the path decides, else this
//! machine's.

/// An instruction set with an assembly grammar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Isa {
	/// x86 and x86-64.
	X86,
	/// 64-bit ARM.
	Arm64,
}

impl Isa {
	/// This machine's: the one its compilers emit by default.
	pub(super) const HOST: Self = if cfg!(target_arch = "aarch64") {
		Self::Arm64
	} else {
		Self::X86
	};

	/// The one a whole word of `path` names, nearest the file name first:
	/// `arch/arm64/kernel/head.S`, Go's `memmove_amd64.s`, `x86_64-mont.S`.
	pub(super) fn named(path: &str) -> Option<Self> {
		path
			.rsplit(|c: char| !c.is_ascii_alphanumeric())
			.find_map(|word| {
				let is = |names: &[&str]| names.iter().any(|n| word.eq_ignore_ascii_case(n));
				if is(&["x86", "x64", "amd64", "i386", "i686", "386"]) {
					Some(Self::X86)
				} else if is(&["arm64", "aarch64", "armv8"]) {
					Some(Self::Arm64)
				} else {
					None
				}
			})
	}
}

#[cfg(test)]
mod tests {
	use super::Isa;

	#[test]
	fn path_words_name_the_isa() {
		assert_eq!(Isa::named("linux/arch/arm64/kernel/head.S"), Some(Isa::Arm64));
		assert_eq!(Isa::named("runtime/memmove_amd64.s"), Some(Isa::X86));
		assert_eq!(Isa::named("crypto/X86_64-mont.S"), Some(Isa::X86));
		// The word nearest the file wins.
		assert_eq!(Isa::named("x86-tools/src/arm64/start.s"), Some(Isa::Arm64));
		// Whole words only: `linux64` names none.
		assert_eq!(Isa::named("boot/linux64.s"), None);
		assert_eq!(Isa::named("start.s"), None);
	}
}
