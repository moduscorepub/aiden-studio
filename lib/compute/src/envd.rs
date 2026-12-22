//! Streaming envd file requests, authenticated with a sandbox-scoped token.
//!
//! Base-URL routing supports Aiden's facade and self-hosted ingress; domain
//! routing uses the E2B sandbox host form without routing headers. Lifecycle
//! credentials never cross into these requests.
//!
//! ```ignore
//! use aiden_compute::SandboxRef;
//! let sandbox = SandboxRef { id: machine.sandbox_id, envd_token: token };
//! client.write_file(&sandbox, "/home/user/checkout.bundle", std::fs::File::open(bundle)?)?;
//! let status = client.read_file(&sandbox, "/tmp/aiden-build/status.json")?;
//! ```

use std::io::Read;

use aiden_i18n::{Arg, tr};

use crate::{Client, Error, Result, Sandboxes, encode, expect, response_bytes};

/// A machine and its credential, sufficient for envd file access.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxRef {
	/// Provider sandbox identifier.
	pub id:         String,
	/// The `envdAccessToken` returned on creation or connection.
	pub envd_token: String,
}

impl Client {
	/// Writes a file as `user`, streaming the reader directly without buffering
	/// it.
	///
	/// # Errors
	/// Reading or uploading the body failed, or envd refused the request.
	pub fn write_file(&self, sandbox: &SandboxRef, path: &str, mut body: impl Read) -> Result<()> {
		let _span = tracing::debug_span!("e2b_write_file", path).entered();
		let request = self
			.file_request("POST", sandbox, path)
			.header("Content-Type", aiden_filetype::mime::APPLICATION_OCTET_STREAM)
			.body(ureq::SendBody::from_reader(&mut body))
			.map_err(|error| Error::Malformed(error.to_string()))?;
		let response = self
			.agent
			.run(request)
			.map_err(|error| Error::Unreachable(error.to_string()))?;
		let (status, _) = response_bytes(response)?;
		expect(status, 200)
	}

	/// Reads a file as `user`; a missing path (404) returns `None`.
	///
	/// # Errors
	/// envd refused the request or the connection/body could not be read.
	pub fn read_file(&self, sandbox: &SandboxRef, path: &str) -> Result<Option<Vec<u8>>> {
		let _span = tracing::debug_span!("e2b_read_file", path).entered();
		let request = self
			.file_request("GET", sandbox, path)
			.body("")
			.map_err(|error| Error::Malformed(error.to_string()))?;
		let response = self
			.agent
			.run(request)
			.map_err(|error| Error::Unreachable(error.to_string()))?;
		if !response.status().is_success() {
			return match response_bytes(response) {
				Err(Error::NotFound) => Ok(None),
				Err(error) => Err(error),
				Ok(_) => Err(Error::Malformed(tr!("error.unexpected-envd-status").into_owned())),
			};
		}
		expect(response.status().as_u16(), 200)?;
		let mut bytes = Vec::new();
		response
			.into_body()
			.into_reader()
			.read_to_end(&mut bytes)
			.map_err(|error| {
				Error::Unreachable(tr!("error.read-file", error = Arg::display(&error)))
			})?;
		Ok(Some(bytes))
	}

	fn file_request(
		&self,
		method: &str,
		sandbox: &SandboxRef,
		path: &str,
	) -> ureq::http::request::Builder {
		let mut request = ureq::http::Request::builder()
			.method(method)
			.uri(file_url(&self.config.sandbox, &sandbox.id, path))
			.header("X-Access-Token", &sandbox.envd_token);
		if matches!(&self.config.sandbox, Sandboxes::Base(_)) {
			request = request
				.header("E2b-Sandbox-Id", &sandbox.id)
				.header("E2b-Sandbox-Port", "49983");
		}
		request
	}
}

fn file_url(routing: &Sandboxes, id: &str, path: &str) -> String {
	let base = match routing {
		Sandboxes::Base(base) => base.trim_end_matches('/').to_owned(),
		Sandboxes::Domain(domain) => format!("https://49983-{id}.{domain}"),
	};
	format!("{base}/files?path={}&username=user", encode(path))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn domain_routes_by_host_without_ingress_headers() {
		let client = Client::new(crate::Config {
			api:     "https://api.example".into(),
			sandbox: Sandboxes::Domain("example.test".into()),
			auth:    crate::Auth::ApiKey("never-forward-this".into()),
			timeout: std::time::Duration::from_secs(1),
		});
		let sandbox =
			SandboxRef { id: "machine123".into(), envd_token: "envd-secret".into() };
		let request = client
			.file_request("GET", &sandbox, "/home/user/a b&?.txt")
			.body("")
			.unwrap();
		assert_eq!(request.uri().host(), Some("49983-machine123.example.test"));
		assert_eq!(request.uri().scheme_str(), Some("https"));
		assert_eq!(
			request.uri().path_and_query().unwrap().as_str(),
			"/files?path=%2Fhome%2Fuser%2Fa%20b%26%3F.txt&username=user"
		);
		assert_eq!(request.headers()["x-access-token"], "envd-secret");
		for header in ["e2b-sandbox-id", "e2b-sandbox-port", "x-api-key", "authorization"] {
			assert!(!request.headers().contains_key(header));
		}
	}
}
