//! A minimal `ssh-agent` client.
//!
//! It speaks the agent protocol's list-identities and sign requests over the
//! socket `ssh_config`'s `IdentityAgent` names, else
//! `$SSH_AUTH_SOCK` (on Windows, when unset, the OpenSSH agent's pipe), so
//! keys the agent holds (including
//! passphrase-protected and hardware-backed ones) can answer challenges
//! without the application ever seeing them.

#[cfg(unix)]
use std::time::Duration;
use std::{
	io::{self, Read, Write},
	path::{Path, PathBuf},
};

use aiden_i18n::tr;
use aiden_sshkey::{Reader, put_string};

use super::ssh_config::{HostConfig, IdentityAgent};

/// `SSH2_AGENTC_REQUEST_IDENTITIES`.
const REQUEST_IDENTITIES: u8 = 11;
/// `SSH2_AGENT_IDENTITIES_ANSWER`.
const IDENTITIES_ANSWER: u8 = 12;
/// `SSH2_AGENTC_SIGN_REQUEST`.
const SIGN_REQUEST: u8 = 13;
/// `SSH2_AGENT_SIGN_RESPONSE`.
const SIGN_RESPONSE: u8 = 14;
/// Sign-request flag (`SSH_AGENT_RSA_SHA2_512`): RSA keys sign with
/// `rsa-sha2-512` rather than SHA-1 `ssh-rsa`, which SSHSIG does not allow.
pub const RSA_SHA2_512: u32 = 4;
/// The largest agent message accepted.
const MAX_MESSAGE: usize = 256 << 10;

/// Where the Windows OpenSSH agent service listens.
#[cfg(windows)]
const WINDOWS_AGENT: &str = r"\\.\pipe\openssh-ssh-agent";

/// The agent's socket for a host `config`ured as it is: its
/// `IdentityAgent` (none when that is `none`), else `$SSH_AUTH_SOCK`, else
/// on Windows the OpenSSH agent service's pipe.
pub fn socket(config: &HostConfig) -> Option<PathBuf> {
	let env = |name: &str| {
		std::env::var_os(name)
			.filter(|s| !s.is_empty())
			.map(PathBuf::from)
	};
	let set = match &config.agent {
		Some(IdentityAgent::Off) => return None,
		Some(IdentityAgent::Path(path)) => return Some(path.clone()),
		Some(IdentityAgent::Env(name)) => env(name),
		None => env("SSH_AUTH_SOCK"),
	};
	#[cfg(windows)]
	{
		set.or_else(|| Some(PathBuf::from(WINDOWS_AGENT)))
	}
	#[cfg(not(windows))]
	{
		set
	}
}

/// Connects to the agent on `socket` ([`socket`]): a Unix socket, whose
/// reads give up after 30 s, or on Windows a named pipe.
///
/// # Errors
/// When nothing answers there.
pub fn connect(socket: &Path) -> io::Result<Agent<impl Read + Write>> {
	#[cfg(unix)]
	{
		let stream = std::os::unix::net::UnixStream::connect(socket)?;
		stream.set_read_timeout(Some(Duration::from_secs(30)))?;
		Ok(Agent::new(stream))
	}
	#[cfg(windows)]
	{
		let pipe = std::fs::OpenOptions::new()
			.read(true)
			.write(true)
			.open(socket)?;
		Ok(Agent::new(pipe))
	}
}

/// A connection to the agent over a stream `S`.
pub struct Agent<S>(S);

impl<S: Read + Write> Agent<S> {
	/// The agent at the other end of `stream` (any connection [`connect`]
	/// does not make, such as one with the application's own timeouts).
	pub const fn new(stream: S) -> Self {
		Self(stream)
	}

	/// The agent's keys: each public key blob (SSH wire encoding) and its
	/// comment.
	///
	/// # Errors
	/// When the agent fails or answers garbage.
	pub fn identities(&mut self) -> io::Result<Vec<(Vec<u8>, String)>> {
		let reply = self.request(&[REQUEST_IDENTITIES])?;
		let mut r = Reader::new(&reply);
		if r.u8()? != IDENTITIES_ANSWER {
			return Err(garbage());
		}
		let count = r.u32()?;
		(0..count)
			.map(|_| {
				let blob = r.string()?.to_vec();
				let comment = String::from_utf8_lossy(r.string()?).into_owned();
				Ok((blob, comment))
			})
			.collect()
	}

	/// Has the agent sign `data` with the key whose blob is `key`; returns
	/// the signature blob (algorithm name and signature, SSH encoded).
	///
	/// # Errors
	/// When the agent refuses (the key is gone, the user declined a
	/// confirmation) or fails.
	pub fn sign(&mut self, key: &[u8], data: &[u8], flags: u32) -> io::Result<Vec<u8>> {
		let mut message = vec![SIGN_REQUEST];
		put_string(&mut message, key);
		put_string(&mut message, data);
		message.extend_from_slice(&flags.to_be_bytes());
		let reply = self.request(&message)?;
		let mut r = Reader::new(&reply);
		if r.u8()? != SIGN_RESPONSE {
			return Err(io::Error::new(
				io::ErrorKind::PermissionDenied,
				tr!("ssh_agent.refused").into_owned(),
			));
		}
		Ok(r.string()?.to_vec())
	}

	/// Sends one message and reads the answer.
	fn request(&mut self, message: &[u8]) -> io::Result<Vec<u8>> {
		let _span = tracing::debug_span!("ssh_agent_request", bytes = message.len()).entered();
		let len = u32::try_from(message.len())
			.map_err(|_| io::Error::other(tr!("ssh_agent.too_large").into_owned()))?;
		let mut frame = len.to_be_bytes().to_vec();
		frame.extend_from_slice(message);
		self.0.write_all(&frame)?;
		let mut len = [0; 4];
		self.0.read_exact(&mut len)?;
		let len = u32::from_be_bytes(len) as usize;
		if len > MAX_MESSAGE {
			return Err(garbage());
		}
		let mut reply = vec![0; len];
		self.0.read_exact(&mut reply)?;
		Ok(reply)
	}
}

/// A malformed agent message.
fn garbage() -> io::Error {
	io::Error::new(io::ErrorKind::InvalidData, tr!("ssh_agent.malformed").into_owned())
}
