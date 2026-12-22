//! Lean JSON-RPC 2.0 `Content-Length` framing over stdio streams.

use std::io::{self, BufRead, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::LspError;

/// Maximum accepted JSON-RPC payload size (64 MiB) to guard against corrupt
/// headers.
const MAX_PAYLOAD: usize = 64 * 1024 * 1024;

/// A JSON-RPC 2.0 request ID (integer or string).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
	/// Numeric ID (preferred by this client).
	Num(i64),
	/// String ID (may be sent by servers).
	Str(String),
}

impl From<i64> for RequestId {
	fn from(v: i64) -> Self {
		Self::Num(v)
	}
}

/// JSON-RPC 2.0 error object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RpcError {
	/// Numeric error code.
	pub code:    i64,
	/// Error message.
	pub message: String,
	/// Optional structured error data.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub data:    Option<Value>,
}

/// Outgoing JSON-RPC 2.0 request.
#[derive(Clone, Debug, Serialize)]
pub struct OutgoingRequest<'a> {
	/// Always `"2.0"`.
	pub jsonrpc: &'static str,
	/// Request identifier.
	pub id:      RequestId,
	/// Method name.
	pub method:  &'a str,
	/// Optional parameters.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub params:  Option<Value>,
}

/// Outgoing JSON-RPC 2.0 notification.
#[derive(Clone, Debug, Serialize)]
pub struct OutgoingNotification<'a> {
	/// Always `"2.0"`.
	pub jsonrpc: &'static str,
	/// Method name.
	pub method:  &'a str,
	/// Optional parameters.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub params:  Option<Value>,
}

/// Outgoing JSON-RPC 2.0 response (in reply to a server-initiated request).
#[derive(Clone, Debug, Serialize)]
pub struct OutgoingResponse {
	/// Always `"2.0"`.
	pub jsonrpc: &'static str,
	/// Matching request ID.
	pub id:      RequestId,
	/// Success result (mutually exclusive with `error`).
	#[serde(skip_serializing_if = "Option::is_none")]
	pub result:  Option<Value>,
	/// Error payload.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub error:   Option<RpcError>,
}

/// Any incoming JSON-RPC 2.0 message from a language server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IncomingMessage {
	/// Response to one of our requests.
	Response {
		/// Request ID.
		id:     RequestId,
		/// Result value on success.
		result: Option<Value>,
		/// Error object on failure.
		error:  Option<RpcError>,
	},
	/// Server-initiated request expecting a response.
	Request {
		/// Server request ID.
		id:     RequestId,
		/// Method name.
		method: String,
		/// Parameters.
		params: Value,
	},
	/// Server-initiated notification.
	Notification {
		/// Method name.
		method: String,
		/// Parameters.
		params: Value,
	},
}

/// Writes one `Content-Length` framed JSON-RPC message to `writer` and flushes.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, message: &T) -> Result<(), LspError> {
	let body = serde_json::to_vec(message)?;
	write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
	writer.write_all(&body)?;
	writer.flush()?;
	Ok(())
}

/// Reads the next `Content-Length` framed JSON-RPC message from `reader`.
///
/// Returns `Ok(None)` cleanly on EOF before any header line.
pub fn read_frame<R: BufRead>(reader: &mut R) -> Result<Option<IncomingMessage>, LspError> {
	let mut content_length: Option<usize> = None;
	let mut saw_header = false;
	let mut line = String::new();
	loop {
		line.clear();
		let n = reader.read_line(&mut line)?;
		if n == 0 {
			if !saw_header {
				return Ok(None);
			}
			return Err(LspError::Io(io::Error::new(
				io::ErrorKind::UnexpectedEof,
				"EOF while reading LSP headers",
			)));
		}
		let trimmed = line.trim_end_matches(['\r', '\n']);
		if trimmed.is_empty() {
			if saw_header {
				break;
			}
			continue;
		}
		saw_header = true;
		if let Some((name, val)) = trimmed.split_once(':')
			&& name.trim().eq_ignore_ascii_case("Content-Length")
		{
			let len: usize = val.trim().parse().map_err(|_| {
				LspError::Io(io::Error::new(
					io::ErrorKind::InvalidData,
					format!("invalid Content-Length: {val}"),
				))
			})?;
			content_length = Some(len);
		}
	}
	let len = content_length.ok_or_else(|| {
		LspError::Io(io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length header"))
	})?;
	if len > MAX_PAYLOAD {
		return Err(LspError::Io(io::Error::new(
			io::ErrorKind::InvalidData,
			format!("LSP payload too large: {len} bytes"),
		)));
	}
	let mut buf = vec![0u8; len];
	reader.read_exact(&mut buf)?;
	let raw: Value = serde_json::from_slice(&buf)?;
	parse_incoming(raw).map(Some)
}

fn parse_incoming(mut raw: Value) -> Result<IncomingMessage, LspError> {
	let Some(obj) = raw.as_object_mut() else {
		return Err(LspError::Io(io::Error::new(
			io::ErrorKind::InvalidData,
			"JSON-RPC message is not an object",
		)));
	};
	let id = obj
		.remove("id")
		.filter(|v| !v.is_null())
		.map(serde_json::from_value::<RequestId>)
		.transpose()?;
	let method = obj
		.remove("method")
		.and_then(|v| v.as_str().map(str::to_owned));
	match (id, method) {
		(Some(id), Some(method)) => {
			let params = obj.remove("params").unwrap_or(Value::Null);
			Ok(IncomingMessage::Request { id, method, params })
		},
		(None, Some(method)) => {
			let params = obj.remove("params").unwrap_or(Value::Null);
			Ok(IncomingMessage::Notification { method, params })
		},
		(Some(id), None) => {
			let result = obj.remove("result");
			let error = obj
				.remove("error")
				.filter(|v| !v.is_null())
				.map(serde_json::from_value::<RpcError>)
				.transpose()?;
			Ok(IncomingMessage::Response { id, result, error })
		},
		(None, None) => Err(LspError::Io(io::Error::new(
			io::ErrorKind::InvalidData,
			"JSON-RPC message has neither id nor method",
		))),
	}
}

#[cfg(test)]
mod tests {
	use std::io::Cursor;

	use serde_json::json;

	use super::*;

	#[test]
	fn frame_roundtrip_request_response_notification() {
		let mut wire = Vec::new();
		write_frame(&mut wire, &OutgoingRequest {
			jsonrpc: "2.0",
			id:      RequestId::Num(1),
			method:  "textDocument/hover",
			params:  Some(json!({"line": 1})),
		})
		.unwrap();
		write_frame(&mut wire, &OutgoingNotification {
			jsonrpc: "2.0",
			method:  "textDocument/publishDiagnostics",
			params:  Some(json!({"uri": "file:///a.rs", "diagnostics": []})),
		})
		.unwrap();
		write_frame(&mut wire, &OutgoingResponse {
			jsonrpc: "2.0",
			id:      RequestId::Num(1),
			result:  Some(json!({"contents": "hi"})),
			error:   None,
		})
		.unwrap();

		let mut cursor = Cursor::new(wire);
		assert!(matches!(
			read_frame(&mut cursor).unwrap().unwrap(),
			IncomingMessage::Request { id: RequestId::Num(1), method, .. } if method == "textDocument/hover"
		));
		assert!(matches!(
			read_frame(&mut cursor).unwrap().unwrap(),
			IncomingMessage::Notification { method, .. } if method == "textDocument/publishDiagnostics"
		));
		assert!(matches!(read_frame(&mut cursor).unwrap().unwrap(), IncomingMessage::Response {
			id:     RequestId::Num(1),
			result: Some(_),
			error:  None,
		}));
		assert!(read_frame(&mut cursor).unwrap().is_none());
	}
}
