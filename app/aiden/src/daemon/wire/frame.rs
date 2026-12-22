//! Length-prefixed framing over blocking and async streams.

use super::*;

/// The 4-byte little-endian length prefix for a `len`-byte payload.
pub(super) fn frame_prefix(len: usize) -> io::Result<[u8; 4]> {
	let len = u32::try_from(len).map_err(|_| io::Error::other("frame too large"))?;
	Ok(len.to_le_bytes())
}

/// `msg` (a daemon `pb::Reply` or `pb::Request`) as a whole frame in one
/// exactly sized allocation: the prefix, then the protobuf encoded in place.
///
/// # Errors
/// When the payload passes `u32::MAX` bytes.
pub fn encode_frame(msg: &impl Message) -> io::Result<Bytes> {
	encode_sized_frame(msg, msg.encoded_len())
}

/// Encodes with a previously measured size.
pub(super) fn encode_sized_frame(msg: &impl Message, len: usize) -> io::Result<Bytes> {
	let prefix = frame_prefix(len)?;
	let mut frame = Vec::with_capacity(len + 4);
	frame.extend_from_slice(&prefix);
	msg.encode_raw(&mut frame);
	Ok(Bytes::from(frame))
}

/// The generated `metadata` message has its final bytes field taken out.
/// Encode its envelope and that field's key/length only; the socket writer
/// appends `tail` itself, without copying it into a protobuf buffer.
#[cfg(native)]
pub(super) fn frame_with_tail(
	kind: u32,
	metadata: &impl Message,
	field: u32,
	tail: Bytes,
	limit: usize,
) -> io::Result<Option<super::super::outbox::SharedFrame>> {
	use prost::encoding::{
		WireType::LengthDelimited, encode_key, encode_varint, encoded_len_varint, key_len,
	};

	let inner = metadata.encoded_len() + prost::encoding::bytes::encoded_len(field, &tail);
	let len = key_len(kind) + encoded_len_varint(inner as u64) + inner;
	let Some(size) = len.checked_add(4).filter(|&size| size <= limit) else {
		return Ok(None);
	};
	let prefix = frame_prefix(len)?;
	let mut head = Vec::with_capacity(size - tail.len());
	head.extend_from_slice(&prefix);
	encode_key(kind, LengthDelimited, &mut head);
	encode_varint(inner as u64, &mut head);
	metadata.encode_raw(&mut head);
	encode_key(field, LengthDelimited, &mut head);
	encode_varint(tail.len() as u64, &mut head);
	Ok(Some(super::super::outbox::SharedFrame::split(Bytes::from(head), tail)))
}

/// An already encoded `payload` (a JSON script's) as a whole frame.
///
/// # Errors
/// When the payload passes `u32::MAX` bytes.
pub fn frame(payload: &[u8]) -> io::Result<Bytes> {
	let mut frame = Vec::with_capacity(payload.len() + 4);
	frame.extend_from_slice(&frame_prefix(payload.len())?);
	frame.extend_from_slice(payload);
	Ok(Bytes::from(frame))
}

/// Writes one prebuilt frame ([`Reply::frame`], [`Request::frame`],
/// [`frame`]) and flushes.
///
/// # Errors
/// When the stream fails.
pub fn write_frame(w: &mut impl Write, frame: &[u8]) -> io::Result<()> {
	w.write_all(frame)?;
	w.flush()
}

/// Reads one frame's payload.
///
/// # Errors
/// When the stream fails or ends, or the frame is larger than [`MAX_FRAME`].
pub fn read_frame(r: &mut impl Read) -> io::Result<Vec<u8>> {
	let mut len = [0; 4];
	r.read_exact(&mut len)?;
	let len = usize::try_from(u32::from_le_bytes(len)).unwrap_or(usize::MAX);
	if len > MAX_FRAME {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
	}
	// Read into spare capacity: no zeroing pass over a large payload.
	let mut payload = Vec::with_capacity(len);
	r.take(len as u64).read_to_end(&mut payload)?;
	if payload.len() < len {
		return Err(io::ErrorKind::UnexpectedEof.into());
	}
	Ok(payload)
}

/// Writes and flushes one prebuilt frame without blocking the IO driver.
///
/// # Errors
/// When the stream fails.
#[cfg(native)]
pub async fn write_frame_async(
	w: &mut (impl tokio::io::AsyncWrite + Unpin),
	frame: &[u8],
) -> io::Result<()> {
	use tokio::io::AsyncWriteExt as _;

	w.write_all(frame).await?;
	w.flush().await
}

/// Reads one frame's payload without blocking the IO driver.
///
/// # Errors
/// When the stream fails or ends, or the frame is larger than [`MAX_FRAME`].
#[cfg(native)]
pub async fn read_frame_async(r: &mut (impl tokio::io::AsyncRead + Unpin)) -> io::Result<Vec<u8>> {
	use tokio::io::AsyncReadExt as _;

	let mut len = [0; 4];
	r.read_exact(&mut len).await?;
	let len = usize::try_from(u32::from_le_bytes(len)).unwrap_or(usize::MAX);
	if len > MAX_FRAME {
		return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
	}
	let mut payload = Vec::with_capacity(len);
	r.take(len as u64).read_to_end(&mut payload).await?;
	if payload.len() < len {
		return Err(io::ErrorKind::UnexpectedEof.into());
	}
	Ok(payload)
}
