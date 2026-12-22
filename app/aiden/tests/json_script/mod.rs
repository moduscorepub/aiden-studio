//! A JSON script's connection to a test daemon: `u32` LE length-prefixed
//! JSON frames, as omp writes them (its `browser` tool, its `/fork`).

use std::{
	io::{Read as _, Write as _},
	os::unix::net::UnixStream,
	path::Path,
	thread,
	time::{Duration, Instant},
};

use serde_json::{Value, json};

/// A JSON script's connection to the daemon.
pub struct JsonScript(UnixStream);

impl JsonScript {
	/// Connects to the daemon on `socket` (waiting for it to listen) and
	/// greets it; the connection and the welcome it heard.
	pub fn connect(socket: &Path) -> (Self, Value) {
		let deadline = Instant::now() + Duration::from_secs(10);
		let stream = loop {
			match UnixStream::connect(socket) {
				Ok(stream) => break stream,
				Err(error) if Instant::now() >= deadline => {
					panic!("no daemon on {}: {error}", socket.display())
				},
				Err(_) => thread::sleep(Duration::from_millis(20)),
			}
		};
		stream
			.set_read_timeout(Some(Duration::from_secs(10)))
			.expect("a read timeout");
		let mut script = Self(stream);
		script.send(&json!({ "hello": {} }));
		let welcome = script.next();
		assert!(welcome["welcome"].is_object(), "not a welcome: {welcome}");
		(script, welcome)
	}

	/// Sends `frame`.
	pub fn send(&mut self, frame: &Value) {
		let payload = frame.to_string();
		let len = u32::try_from(payload.len()).expect("a small frame");
		self.0.write_all(&len.to_le_bytes()).expect("write");
		self.0.write_all(payload.as_bytes()).expect("write");
	}

	/// The next frame the daemon sends, parsed.
	pub fn next(&mut self) -> Value {
		let mut len = [0; 4];
		self.0.read_exact(&mut len).expect("a frame");
		let mut payload = vec![0; usize::try_from(u32::from_le_bytes(len)).expect("fits")];
		self.0.read_exact(&mut payload).expect("a frame");
		serde_json::from_slice(&payload).expect("frames are JSON")
	}
}
