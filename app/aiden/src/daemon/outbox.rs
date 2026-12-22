//! Outgoing replies share a byte budget per viewer, across its writers and
//! through the last socket write. An overrun ends the connection: dropping a
//! frame and continuing would leave the viewer's mirror out of sequence.

use std::{
	ops::Deref,
	sync::{Arc, Weak},
};

use bytes::{Buf as _, Bytes};
use flume::{Receiver, Sender};
use parking_lot::Mutex;
use tokio::sync::Notify;

use super::wire::MAX_CHECKPOINT;

/// Ordinary output, separate from the allowance for large snapshots and
/// images so their following sync/control replies still have room.
pub(super) const BACKLOG: usize = 16 << 20;
/// A single large frame uses the bulk allowance instead of crowding out
/// control.
const BULK_FRAME: usize = 8 << 20;
/// Even a tiny frame occupies a channel entry and owns a buffer handle.
const MIN_CHARGE: usize = 256;

#[derive(Debug, Default)]
struct Usage {
	bytes: usize,
	large: usize,
	full:  bool,
}

#[derive(Debug)]
struct Account {
	limit: usize,
	bulk:  usize,
	usage: Mutex<Usage>,
	wake:  Notify,
}

impl Account {
	fn is_bulk(&self, size: usize) -> bool {
		size > self.limit.min(BULK_FRAME)
	}
}

/// The capacity shared by all outgoing lanes of one connection.
#[derive(Debug)]
pub struct Budget(Arc<Account>);

impl Default for Budget {
	fn default() -> Self {
		Self::new(BACKLOG)
	}
}

impl Budget {
	/// A large checkpoint and its framing use a separate allowance from
	/// ordinary replies, including control traffic.
	pub(super) fn new(bytes: usize) -> Self {
		Self::with_limits(bytes, MAX_CHECKPOINT + (1 << 20))
	}

	fn with_limits(limit: usize, bulk: usize) -> Self {
		Self(Arc::new(Account { limit, bulk, usage: Mutex::default(), wake: Notify::new() }))
	}

	/// An ordered lane charged to this viewer, not a new budget.
	pub(crate) fn channel(&self) -> (Outbox, Inbox) {
		let (tx, rx) = flume::unbounded();
		let lane = Arc::new(Lane { account: Arc::clone(&self.0), tx: Mutex::new(Some(tx)) });
		let inbox = Inbox { rx, lane: Arc::downgrade(&lane) };
		(Outbox(lane), inbox)
	}

	/// Wakes the connection supervisor on overrun, including one before it
	/// waited.
	pub(super) async fn overflowed(&self) {
		let wake = self.0.wake.notified();
		tokio::pin!(wake);
		wake.as_mut().enable();
		if !self.0.usage.lock().full {
			wake.await;
		}
	}
}

/// The receiver holds the lane weakly: the last producer going away must
/// finish the writer after it drains its final replies.
#[derive(Debug)]
struct Lane {
	account: Arc<Account>,
	tx:      Mutex<Option<Sender<Frame>>>,
}

/// A producer of ordered replies for one viewer.
#[derive(Clone, Debug)]
pub struct Outbox(Arc<Lane>);

/// Why a reply cannot be delivered on this lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
	/// The viewer must reconnect and resynchronize.
	#[error("{}", aiden_i18n::tr!("daemon.outbox.client_output_backlog_exceeded"))]
	Full,
	/// The writer for this lane has stopped.
	#[error("{}", aiden_i18n::tr!("daemon.outbox.client_output_stream_closed"))]
	Closed,
}

impl Outbox {
	/// Enqueues a frame without waiting for a socket or for capacity.
	pub(crate) fn send(&self, bytes: Bytes) -> Result<(), SendError> {
		self.send_frame(bytes.into())
	}

	/// Enqueues the whole frame as one ordered entry and charges both parts.
	pub(super) fn send_frame(&self, bytes: SharedFrame) -> Result<(), SendError> {
		self.enqueue(bytes)
	}

	/// Reserves a whole pane delivery (asset group, replay, or checkpoint)
	/// before queuing any frame, so a retry never duplicates a prefix.
	pub(super) fn try_send_pane_batch<'a, I>(
		&self,
		frames: I,
		headroom: usize,
	) -> Result<(), SendError>
	where
		I: IntoIterator<Item = &'a SharedFrame>,
		I::IntoIter: Clone,
	{
		let frames = frames.into_iter();
		let tx = self.0.tx.lock();
		let tx = tx.as_ref().ok_or(SendError::Closed)?;
		let account = &self.0.account;
		let mut ordinary = 0;
		let mut large = 0;
		for frame in frames.clone() {
			let size = frame.len().max(MIN_CHARGE);
			if account.is_bulk(size) {
				large += size;
			} else {
				ordinary += size;
			}
		}
		{
			let mut usage = account.usage.lock();
			if usage.full
				|| ordinary
					> account
						.limit
						.saturating_sub(headroom)
						.saturating_sub(usage.bytes)
				|| large > account.bulk.saturating_sub(usage.large)
			{
				return Err(SendError::Full);
			}
			usage.bytes += ordinary;
			usage.large += large;
		}
		let mut closed = false;
		for bytes in frames.cloned() {
			let size = bytes.len().max(MIN_CHARGE);
			let charge = Charge { account: Arc::clone(account), size };
			// If the receiver left, failed sends release each reservation
			// as the frame is dropped.
			closed |= tx.send(Frame { bytes, _charge: charge }).is_err();
		}
		(!closed).ok_or(SendError::Closed)
	}

	/// How many ordinary output bytes are currently queued/in-flight on this
	/// viewer's connection.
	pub(super) fn ordinary_used(&self) -> usize {
		self.0.account.usage.lock().bytes
	}

	/// This viewer cannot continue without missing a frame. Retire every
	/// lane and wake the connection supervisor, just as on a fatal overrun.
	pub(super) fn disconnect(&self) {
		let account = &self.0.account;
		account.usage.lock().full = true;
		account.wake.notify_waiters();
	}

	/// The connection's ordinary byte budget limit.
	pub(super) fn ordinary_limit(&self) -> usize {
		self.0.account.limit
	}

	fn enqueue(&self, bytes: SharedFrame) -> Result<(), SendError> {
		let tx = self.0.tx.lock();
		let tx = tx.as_ref().ok_or(SendError::Closed)?;
		let account = &self.0.account;
		let size = bytes.len().max(MIN_CHARGE);
		{
			let mut usage = account.usage.lock();
			if usage.full {
				return Err(SendError::Full);
			}
			let (held, limit) = if account.is_bulk(size) {
				(&mut usage.large, account.bulk)
			} else {
				(&mut usage.bytes, account.limit)
			};
			if size > limit.saturating_sub(*held) {
				usage.full = true;
				drop(usage);
				account.wake.notify_waiters();
				return Err(SendError::Full);
			}
			*held += size;
		}
		let charge = Charge { account: Arc::clone(account), size };
		tx.send(Frame { bytes, _charge: charge })
			.map_err(|_| SendError::Closed)
	}
}

/// A frame's wire bytes, including its length prefix. An image keeps its
/// immutable trailing payload separate, shared with the screen and viewers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SharedFrame {
	head: Bytes,
	body: Bytes,
}

impl From<Bytes> for SharedFrame {
	fn from(head: Bytes) -> Self {
		Self { head, body: Bytes::new() }
	}
}

impl SharedFrame {
	pub(super) const fn split(head: Bytes, body: Bytes) -> Self {
		Self { head, body }
	}

	pub(super) const fn len(&self) -> usize {
		self.head.len() + self.body.len()
	}

	/// The downstream relay charges the protobuf payload, *without* the
	/// daemon socket's length prefix. A locally bulk frame at the boundary
	/// may therefore still use ordinary space at the relay.
	pub(super) fn relay_ordinary_bytes(&self) -> u64 {
		let payload = self.len() - size_of::<u32>();
		if payload > BULK_FRAME {
			0
		} else {
			payload.max(MIN_CHARGE) as u64
		}
	}

	/// The remote service reads whole frames off its daemon socket, so its
	/// compressor receives the original allocation through the first branch.
	#[cfg(any(test, hosts))]
	pub(super) fn into_bytes(self) -> Bytes {
		if self.body.is_empty() {
			return self.head;
		}
		let len = self.len();
		self.head.chain(self.body).copy_to_bytes(len)
	}

	/// Write the parts in order, using a vectored write where supported.
	pub(super) async fn write_to(
		&self,
		w: &mut (impl tokio::io::AsyncWrite + Unpin),
	) -> std::io::Result<()> {
		use tokio::io::AsyncWriteExt as _;

		if self.body.is_empty() {
			return super::wire::write_frame_async(w, &self.head).await;
		}
		w.write_all_buf(&mut self.head.as_ref().chain(self.body.as_ref()))
			.await?;
		w.flush().await
	}
}

/// A frame and its reservation, kept together until written or discarded.
#[derive(Debug)]
pub struct Frame {
	/// The original encoded bytes; a writer may take them without copying.
	pub(super) bytes: SharedFrame,
	_charge:          Charge,
}

#[cfg(test)]
impl Frame {
	/// The bytes captured by a test connection without a socket.
	pub(crate) fn into_bytes(self) -> Bytes {
		self.bytes.into_bytes()
	}
}

#[derive(Debug)]
struct Charge {
	account: Arc<Account>,
	size:    usize,
}

impl Drop for Charge {
	fn drop(&mut self) {
		let mut usage = self.account.usage.lock();
		if self.account.is_bulk(self.size) {
			usage.large -= self.size;
		} else {
			usage.bytes -= self.size;
		}
	}
}

/// The sole writer of a lane. Retiring it releases queued bytes even if a
/// file worker or a remote stream map still holds a producer.
#[derive(Debug)]
pub struct Inbox {
	rx:   Receiver<Frame>,
	lane: Weak<Lane>,
}

impl Deref for Inbox {
	type Target = Receiver<Frame>;

	fn deref(&self) -> &Self::Target {
		&self.rx
	}
}

impl Drop for Inbox {
	fn drop(&mut self) {
		if let Some(lane) = self.lane.upgrade() {
			lane.tx.lock().take();
		}
		// The receiver now owns the last reference to the channel, so dropping
		// it (and thus its queued Frames) returns their capacity to other lanes.
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test]
	async fn in_flight_and_queued_replies_share_one_limit_across_lanes() {
		let budget = Budget::new(1024);
		let (pane, reader) = budget.channel();
		let (control, _control) = budget.channel();
		pane
			.send_frame(SharedFrame::split(Bytes::from(vec![0; 256]), Bytes::from(vec![0; 512])))
			.unwrap();
		let writing = reader.try_recv().unwrap();
		control.send(Bytes::from_static(b"ack")).unwrap();
		assert_eq!(pane.send(Bytes::from_static(b"next")), Err(SendError::Full));
		budget.overflowed().await;
		drop(writing);
		assert_eq!(control.send(Bytes::new()), Err(SendError::Full));
	}

	#[test]
	fn a_pane_batch_that_does_not_fit_leaves_no_partial_replay() {
		let budget = Budget::new(1024);
		let (tx, rx) = budget.channel();
		tx.send(Bytes::from_static(b"control")).unwrap();
		let batch = [Bytes::from_static(b"snapshot").into(), Bytes::from_static(b"synced").into()];
		assert_eq!(tx.try_send_pane_batch(&batch, 512), Err(SendError::Full));
		assert_eq!(rx.try_recv().unwrap().into_bytes().as_ref(), b"control");
		assert!(rx.is_empty());
		tx.try_send_pane_batch(&batch, 512).unwrap();
		assert_eq!(rx.try_recv().unwrap().into_bytes().as_ref(), b"snapshot");
		assert_eq!(rx.try_recv().unwrap().into_bytes().as_ref(), b"synced");
	}

	#[tokio::test]
	async fn a_partial_write_spans_the_header_and_body_without_a_second_frame() {
		use tokio::io::AsyncReadExt as _;

		let (mut writer, mut reader) = tokio::io::duplex(1);
		let frame = SharedFrame::split(Bytes::from_static(b"head"), Bytes::from_static(b"body"));
		let mut received = Vec::new();
		let (written, read) = tokio::join!(
			async move { frame.write_to(&mut writer).await },
			reader.read_to_end(&mut received)
		);
		written.unwrap();
		assert_eq!(read.unwrap(), 8);
		assert_eq!(received.as_slice(), b"headbody");
	}

	#[test]
	fn retiring_a_lane_releases_its_snapshot_without_closing_its_viewer() {
		let budget = Budget::with_limits(512, 2048);
		let (pane, reader) = budget.channel();
		let (control, replies) = budget.channel();
		let piece = Bytes::from(vec![0; 1024]);
		control.send(Bytes::from_static(b"welcome")).unwrap();
		pane.send(piece.clone()).unwrap();
		pane.send(piece.clone()).unwrap();
		control.send(Bytes::from_static(b"synced")).unwrap();
		drop(reader);
		assert_eq!(pane.send(piece.clone()), Err(SendError::Closed));
		control.send(piece.clone()).unwrap();
		control.send(piece.clone()).unwrap();
		assert_eq!(replies.try_recv().unwrap().into_bytes().as_ref(), b"welcome");
		assert_eq!(replies.try_recv().unwrap().into_bytes().as_ref(), b"synced");
		assert_eq!(control.send(piece), Err(SendError::Full));
	}
}
