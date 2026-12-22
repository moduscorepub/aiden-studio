//! Typed transport and E2B refusals, shared by the lifecycle and envd clients.
//!
//! Status-specific variants let Aiden distinguish authentication, absence and
//! limits without depending on provider-specific error messages.
//!
//! ```ignore
//! match client.get("sandbox") {
//!     Err(aiden_compute::Error::NotFound) => forget_machine(),
//!     result => handle(result),
//! }
//! ```

use std::fmt;

use serde::Deserialize;
use aiden_i18n::tr;

/// A failed E2B or envd request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
	/// The supplied credential was refused, including after a bearer refresh.
	Unauthorized,
	/// The sandbox, template or file does not exist.
	NotFound,
	/// The operation conflicts with the resource's current state.
	Conflict(String),
	/// The provider's rate or resource limit was reached.
	Limit(String),
	/// Another API refusal, preserving its HTTP status and E2B envelope.
	Api {
		/// HTTP response status.
		status:  u16,
		/// E2B error code, or the HTTP status when no envelope was returned.
		code:    i64,
		/// Provider message, or the standard HTTP status text.
		message: String,
	},
	/// A transport, response-body or token-source failure.
	Unreachable(String),
	/// A successful response has an unexpected status or invalid JSON shape.
	Malformed(String),
}

impl fmt::Display for Error {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Unauthorized => f.write_str(&tr!("error.unauthorized")),
			Self::NotFound => f.write_str(&tr!("error.not-found")),
			Self::Conflict(message) => f.write_str(&tr!("error.conflict", message = message)),
			Self::Limit(message) => f.write_str(&tr!("error.limit", message = message)),
			Self::Api { status, code, message } => {
				f.write_str(&tr!("error.api", status = *status, code = *code, message = message))
			},
			Self::Unreachable(message) => f.write_str(&tr!("error.unreachable", message = message)),
			Self::Malformed(message) => f.write_str(&tr!("error.malformed", message = message)),
		}
	}
}

impl std::error::Error for Error {}

/// The result of an E2B or envd operation.
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Deserialize)]
struct Failure {
	code:    i64,
	message: String,
}

impl Error {
	/// Interprets the E2B error envelope, falling back to the HTTP reason
	/// phrase.
	pub(super) fn refusal(status: u16, body: &[u8]) -> Self {
		let failure = serde_json::from_slice::<Failure>(body).ok();
		let code = failure
			.as_ref()
			.map_or_else(|| i64::from(status), |failure| failure.code);
		let message = failure
			.map(|failure| failure.message)
			.filter(|message| !message.trim().is_empty())
			.unwrap_or_else(|| {
				ureq::http::StatusCode::from_u16(status)
					.ok()
					.and_then(|status| status.canonical_reason())
					.map_or_else(|| tr!("error.unknown-http-status").into_owned(), str::to_owned)
			});
		match status {
			401 => Self::Unauthorized,
			404 => Self::NotFound,
			409 => Self::Conflict(message),
			429 => Self::Limit(message),
			_ => Self::Api { status, code, message },
		}
	}
}
