//! Secure storage in the browser: unsupported. Pages have no synchronous
//! secret store (Web Crypto and `IndexedDB` are asynchronous, and page
//! storage is readable by any script on the origin), so every function fails
//! with [`HostError::Unsupported`].
#![expect(
	clippy::missing_const_for_fn,
	reason = "same signatures as the native hosts, which the front end calls without `const`"
)]

use crate::HostError;

/// [`HostError::Unsupported`].
pub fn get(_service: &str, _account: &str) -> Result<Option<Vec<u8>>, HostError> {
	Err(HostError::Unsupported)
}

/// [`HostError::Unsupported`].
pub fn set(_service: &str, _account: &str, _secret: &[u8]) -> Result<(), HostError> {
	Err(HostError::Unsupported)
}

/// [`HostError::Unsupported`].
pub fn delete(_service: &str, _account: &str) -> Result<bool, HostError> {
	Err(HostError::Unsupported)
}

/// [`HostError::Unsupported`].
pub fn encrypt(_service: &str, _plain: &[u8]) -> Result<Vec<u8>, HostError> {
	Err(HostError::Unsupported)
}

/// [`HostError::Unsupported`].
pub fn decrypt(_service: &str, _cipher: &[u8]) -> Result<Vec<u8>, HostError> {
	Err(HostError::Unsupported)
}
