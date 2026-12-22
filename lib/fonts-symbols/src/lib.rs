//! The private-use symbol face (Nerd Fonts symbols: Symbols Nerd Font 3.5.1,
//! the proportional one) apps register as a fallback for icon glyphs
//! (`FontSystem::add_private_use_fallback` in aiden-text), so private-use
//! characters typed, pasted or printed take it when no family of their style
//! maps them. One `static` so the 2.5 MB face is linked once. Its licenses
//! (Nerd Fonts' and its icon sets'): `NOTICE.md`.

/// Symbols Nerd Font's bytes, which apps pass to
/// `FontSystem::add_private_use_fallback` when they set up their fonts.
pub static SYMBOLS: &[u8] = include_bytes!("../fonts/SymbolsNerdFont-Regular.ttf");
