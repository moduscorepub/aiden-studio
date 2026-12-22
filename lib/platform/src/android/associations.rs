//! File-type and URL-scheme registration on Android: unsupported at run
//! time. An app declares what it opens with intent filters in its manifest,
//! fixed when the package is built.
#![expect(
	clippy::missing_const_for_fn,
	reason = "same signatures as the desktop hosts, which the front end calls without `const`"
)]

use crate::{AppIdentity, Associations, HostError};

/// [`HostError::Unsupported`]: the manifest's intent filters declare them.
pub fn register(_app: &AppIdentity, _associations: &Associations) -> Result<(), HostError> {
	Err(HostError::Unsupported)
}

/// [`HostError::Unsupported`]: see [`register`].
pub fn unregister(_app: &AppIdentity, _associations: &Associations) -> Result<(), HostError> {
	Err(HostError::Unsupported)
}

/// Always `false`: the system's choice of handler is not the app's to read.
pub fn is_default_for_scheme(_app: &AppIdentity, _scheme: &str) -> bool {
	false
}
