//! Binary-to-text encodings for the workspace, one module per encoding, so
//! every crate shares the fastest implementation and its lenient variants
//! instead of growing its own.
//!
//! - [`base64`]: SIMD engines per configuration, [`base64::decode_lenient`] and
//!   [`base64::decode_forgiving`].
//! - [`base32`]: RFC 4648 lowercase without padding, and a strict fixed-size
//!   decoder (keys in links and QR codes).
//! - [`hex`]: SIMD encoders and strict decoders, appending and fixed-size
//!   variants.
//! - [`percent`] and [`data_url`]: URI escapes and inline resources.

pub mod base32;
pub mod base64;
pub mod data_url;
pub mod hex;
pub mod percent;
