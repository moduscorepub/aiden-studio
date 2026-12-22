//! The event thread: frames of the shared monitor, the cursor, monitor
//! changes and the clipboard, all off one connection.
//!
//! Damage on the root window (`XDamage`, reported once until fetched)
//! marks a frame due; at most [`FRAME`] apart, the thread fetches and clears
//! the damage region, clips it to the monitor and copies those rectangles
//! of the screen into its frame (MIT-SHM `GetImage` into a memfd or System V
//! segment the server shares, plain `GetImage` over a remote connection).
//! Without `XDamage` it compares a full grab every [`POLL`] instead.

use std::{
	os::fd::{AsRawFd, FromRawFd, OwnedFd},
	ptr::NonNull,
	sync::{Arc, atomic::Ordering},
	time::{Duration, Instant},
};

use x11rb::{
	connection::{Connection, RequestConnection},
	errors::ReplyError,
	protocol::{
		Event,
		damage::{self, ConnectionExt as _, ReportLevel},
		randr::{self, ConnectionExt as _, NotifyMask},
		shm::{self, ConnectionExt as _},
		xfixes::{self, ConnectionExt as _, CursorNotifyMask},
		xproto::{self, ConnectionExt as _, ImageFormat, ImageOrder, Window},
	},
	rust_connection::RustConnection,
};

use super::{Monitor, Shared, X, clipboard::Clipboard, failed, failed_id, flush, gone, monitors};
use crate::{
	Failure, FailureKind, Rect,
	proto::Cursor,
	source::{Frame, Sink},
};

/// The shortest time between two frames (60 Hz).
const FRAME: Duration = Duration::from_micros(16_667);

/// How often the screen is compared without `XDamage`.
const POLL: Duration = Duration::from_millis(100);

/// How often the pointer's position is read while it is still.
const POINTER_IDLE: Duration = Duration::from_millis(100);

/// How long the pointer counts as moving after it last moved (read every
/// [`FRAME`] meanwhile).
const POINTER_ACTIVE: Duration = Duration::from_secs(1);

/// Most damage rectangles grabbed one by one; more grab their bounds.
const MAX_GRABS: usize = 16;

/// `XDamage` on the root window.
struct Damage {
	/// The damage object.
	damage: damage::Damage,
	/// The region its damage moves into.
	region: xfixes::Region,
}

/// The event thread's state.
pub(super) struct Capture {
	/// Its connection.
	conn:      RustConnection,
	/// The root window.
	root:      Window,
	/// The monitor shared.
	monitor:   Monitor,
	/// The screen's monitors as last seen.
	known:     Vec<Monitor>,
	/// Where frames go.
	sink:      Sink,
	/// What the session thread shares.
	shared:    Arc<Shared>,
	/// The monitor's pixels, BGRX rows `width × 4` apart.
	frame:     Vec<u8>,
	/// Shared memory with the server; `None`: plain `GetImage`.
	shm:       Option<Shm>,
	/// Damage tracking; `None`: compare every [`POLL`].
	damage:    Option<Damage>,
	/// The server has `XFixes` cursors.
	cursors:   bool,
	/// The clipboard.
	clipboard: Clipboard,
	/// The next frame covers the whole monitor.
	full:      bool,
	/// Damage waits to be captured.
	pending:   bool,
	/// The monitors may have changed.
	rescan:    bool,
	/// The cursor's image may have changed.
	cursor:    bool,
	/// The serial of the cursor image last sent.
	serial:    Option<u32>,
	/// The pointer's last root position.
	pointer:   Option<(i16, i16)>,
	/// When the pointer last moved.
	moved:     Instant,
	/// When the pointer's position is read next.
	next_read: Instant,
	/// When the next frame may go.
	next:      Instant,
}

impl Capture {
	/// Sets up capture of `monitor` (one of `known`) on `x`.
	pub(super) fn new(
		x: X,
		monitor: Monitor,
		known: Vec<Monitor>,
		sink: Sink,
		shared: Arc<Shared>,
	) -> Result<Self, Failure> {
		let X { conn, root, local } = x;
		check_format(&conn, root)?;
		let has = |name| {
			conn
				.extension_information(name)
				.map(|info| info.is_some())
				.map_err(gone)
		};
		let xfixes = has(xfixes::X11_EXTENSION_NAME)?
			&& conn
				.xfixes_query_version(5, 0)
				.map_err(gone)?
				.reply()
				.map_err(failed)?
				.major_version
				>= 2;
		let damage = if xfixes && has(damage::X11_EXTENSION_NAME)? {
			conn
				.damage_query_version(1, 1)
				.map_err(gone)?
				.reply()
				.map_err(failed)?;
			let damage = conn.generate_id().map_err(failed_id)?;
			conn
				.damage_create(damage, root, ReportLevel::NON_EMPTY)
				.map_err(gone)?;
			let region = conn.generate_id().map_err(failed_id)?;
			conn.xfixes_create_region(region, &[]).map_err(gone)?;
			Some(Damage { damage, region })
		} else {
			tracing::debug!("the X server has no XDamage: comparing frames");
			None
		};
		if has(randr::X11_EXTENSION_NAME)? {
			conn
				.randr_select_input(
					root,
					NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE | NotifyMask::OUTPUT_CHANGE,
				)
				.map_err(gone)?;
		}
		if xfixes {
			conn
				.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR)
				.map_err(gone)?;
		}
		let shm = if local && has(shm::X11_EXTENSION_NAME)? {
			Shm::new(&conn, bytes(monitor.rect))?
		} else {
			None
		};
		tracing::debug!(shm = shm.is_some(), damage = damage.is_some(), "x11 capture set up");
		let clipboard = Clipboard::new(&conn, root, xfixes)?;
		flush(&conn)?;
		let now = Instant::now();
		Ok(Self {
			frame: vec![0; bytes(monitor.rect)],
			conn,
			root,
			monitor,
			known,
			sink,
			shared,
			shm,
			damage,
			cursors: xfixes,
			clipboard,
			full: true,
			pending: true,
			rescan: false,
			cursor: xfixes,
			serial: None,
			pointer: None,
			moved: now,
			next_read: now,
			next: now,
		})
	}

	/// Runs until the session ends or the server goes away (reported to the
	/// sink).
	pub(super) fn run(mut self) {
		if let Err(failure) = self.serve()
			&& !self.stopped()
		{
			tracing::debug!(kind = ?failure.kind, "x11 capture failed");
			self.sink.fail(failure);
		}
		tracing::debug!("x11 capture stopped");
	}

	/// Whether the session ended.
	fn stopped(&self) -> bool {
		self.shared.stop.load(Ordering::Relaxed)
	}

	/// The event loop.
	fn serve(&mut self) -> Result<(), Failure> {
		loop {
			if self.stopped() {
				return Ok(());
			}
			self.shared.waker.drain();
			while let Ok(request) = self.shared.inbox.try_recv() {
				self.clipboard.set(&self.conn, request)?;
			}
			while let Some(event) = self.conn.poll_for_event().map_err(gone)? {
				self.handle(event)?;
			}
			let now = Instant::now();
			if self.rescan {
				self.rescan()?;
			}
			if self.cursor {
				self.update_cursor()?;
			}
			if now >= self.next_read {
				self.read_pointer(now)?;
			}
			if self.pending && now >= self.next {
				// Without damage every poll compares.
				self.pending = self.damage.is_none();
				self.next = now + if self.damage.is_some() { FRAME } else { POLL };
				self.capture()?;
			}
			let clipboard = self.clipboard.tick(&self.conn, now)?;
			flush(&self.conn)?;
			// Events read while waiting for replies above.
			if let Some(event) = self.conn.poll_for_event().map_err(gone)? {
				self.handle(event)?;
				continue;
			}
			let mut deadline = self.next_read;
			if self.pending {
				deadline = deadline.min(self.next);
			}
			if let Some(at) = clipboard {
				deadline = deadline.min(at);
			}
			self.wait(deadline.saturating_duration_since(Instant::now()));
		}
	}

	/// Sleeps until the server sends something, the session wakes the
	/// thread or `timeout` passes.
	fn wait(&self, timeout: Duration) {
		let mut fds = [
			libc::pollfd {
				fd:      self.conn.stream().as_raw_fd(),
				events:  libc::POLLIN,
				revents: 0,
			},
			libc::pollfd {
				fd:      self.shared.waker.0.as_raw_fd(),
				events:  libc::POLLIN,
				revents: 0,
			},
		];
		let ms = timeout.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
		// SAFETY: `fds` is a live array of two initialized pollfds. EINTR and
		// other failures just end the wait early.
		let _ = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) };
	}

	/// Handles one event from the server.
	fn handle(&mut self, event: Event) -> Result<(), Failure> {
		match event {
			Event::DamageNotify(_) => self.pending = true,
			Event::XfixesCursorNotify(e) => self.cursor |= Some(e.cursor_serial) != self.serial,
			Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_) => self.rescan = true,
			Event::Error(e) => tracing::debug!(error = ?e.error_kind, "x11 request failed"),
			event => self.clipboard.handle(&self.conn, &self.shared, event)?,
		}
		Ok(())
	}

	/// Reads the monitors again: reports a change, follows the shared one's
	/// new geometry, fails when it is gone.
	fn rescan(&mut self) -> Result<(), Failure> {
		self.rescan = false;
		let monitors = monitors(&self.conn, self.root)?;
		if monitors != self.known {
			self.known.clone_from(&monitors);
			if !self.stopped() {
				self.sink.displays_changed();
			}
		}
		let Some(monitor) = monitors.into_iter().find(|m| m.name == self.monitor.name) else {
			return Err(Failure::new(
				FailureKind::DisplayGone,
				aiden_i18n::tr!("capture.disconnected"),
			));
		};
		if monitor.rect != self.monitor.rect {
			tracing::debug!(
				width = monitor.rect.width,
				height = monitor.rect.height,
				"x11 shared monitor changed"
			);
			*self.shared.geometry.lock() = monitor.rect;
			self.frame = vec![0; bytes(monitor.rect)];
			if let Some(shm) = self.shm.take() {
				let _ = self.conn.shm_detach(shm.seg);
				drop(shm);
				self.shm = Shm::new(&self.conn, bytes(monitor.rect))?;
			}
			self.full = true;
			self.pending = true;
		}
		self.monitor = monitor;
		Ok(())
	}

	/// Sends the cursor's image when it changed.
	fn update_cursor(&mut self) -> Result<(), Failure> {
		self.cursor = false;
		if !self.cursors {
			return Ok(());
		}
		let reply = self
			.conn
			.xfixes_get_cursor_image()
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		if self.serial == Some(reply.cursor_serial) {
			return Ok(());
		}
		self.serial = Some(reply.cursor_serial);
		let cursor = cursor(&reply);
		if !self.stopped() {
			self.sink.cursor(cursor);
		}
		Ok(())
	}

	/// Reads the pointer's position and sends it when it moved.
	fn read_pointer(&mut self, now: Instant) -> Result<(), Failure> {
		let reply = self
			.conn
			.query_pointer(self.root)
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		let at = (reply.root_x, reply.root_y);
		if reply.same_screen && self.pointer != Some(at) {
			self.pointer = Some(at);
			self.moved = now;
			if !self.stopped() {
				let rect = self.monitor.rect;
				self
					.sink
					.cursor_at(f32::from(at.0) - rect.x as f32, f32::from(at.1) - rect.y as f32);
			}
		}
		let active = now.duration_since(self.moved) < POINTER_ACTIVE;
		self.next_read = now + if active { FRAME } else { POINTER_IDLE };
		Ok(())
	}

	/// Grabs what changed and hands it to the sink.
	fn capture(&mut self) -> Result<(), Failure> {
		let _span = tracing::trace_span!("x11_frame").entered();
		let rect = self.monitor.rect;
		let whole = Rect { x: 0, y: 0, width: rect.width, height: rect.height };
		let mut grabs = Vec::new();
		if let Some(damage) = &self.damage {
			self
				.conn
				.damage_subtract(damage.damage, x11rb::NONE, damage.region)
				.map_err(gone)?;
			let region = self
				.conn
				.xfixes_fetch_region(damage.region)
				.map_err(gone)?
				.reply()
				.map_err(failed)?;
			if !self.full {
				grabs = plan(clip(&region.rectangles, rect));
				if grabs.is_empty() {
					return Ok(());
				}
			}
		}
		let full = self.full;
		if grabs.is_empty() {
			grabs.push(whole);
		}
		// Without damage, compare to find what changed (not on the first
		// frame, which goes whole).
		let compare = self.damage.is_none() && !full;
		let mut dirty = Vec::with_capacity(grabs.len());
		for grab in grabs {
			match self.grab(grab, compare) {
				Ok(Some(changed)) => dirty.push(changed),
				Ok(None) => {},
				Err(ReplyError::ConnectionError(e)) => return Err(gone(e)),
				Err(ReplyError::X11Error(e)) => {
					// The screen changed under the grab (a mode switch).
					tracing::debug!(error = ?e.error_kind, "x11 grab failed");
					self.rescan = true;
					self.full = true;
					self.pending = true;
					return Ok(());
				},
			}
		}
		if dirty.is_empty() || self.stopped() {
			return Ok(());
		}
		self.full = false;
		self.sink.frame(&Frame {
			width:  rect.width,
			height: rect.height,
			stride: rect.width as usize * 4,
			pixels: &self.frame,
			dirty:  if full { &[] } else { &dirty },
		});
		Ok(())
	}

	/// Copies `rect` (monitor px) of the screen into the frame; with
	/// `compare`, returns the rows of it that changed (`None`: nothing did).
	fn grab(&mut self, rect: Rect, compare: bool) -> Result<Option<Rect>, ReplyError> {
		let monitor = self.monitor.rect;
		let (x, y) = ((monitor.x + rect.x) as i16, (monitor.y + rect.y) as i16);
		let (width, height) = (rect.width as u16, rect.height as u16);
		let row = rect.width as usize * 4;
		let len = row * rect.height as usize;
		let plain;
		let data: &[u8] = if let Some(shm) = &self.shm {
			let reply = self
				.conn
				.shm_get_image(
					self.root,
					x,
					y,
					width,
					height,
					!0,
					ImageFormat::Z_PIXMAP.into(),
					shm.seg,
					0,
				)?
				.reply()?;
			&shm.bytes()[..len.min(reply.size as usize)]
		} else {
			plain = self
				.conn
				.get_image(ImageFormat::Z_PIXMAP, self.root, x, y, width, height, !0)?
				.reply()?;
			&plain.data
		};
		let stride = monitor.width as usize * 4;
		let mut changed: Option<(u32, u32)> = None;
		for (i, source) in data
			.chunks_exact(row)
			.take(rect.height as usize)
			.enumerate()
		{
			let start = (rect.y as usize + i) * stride + rect.x as usize * 4;
			let target = &mut self.frame[start..start + row];
			if compare && target == source {
				continue;
			}
			target.copy_from_slice(source);
			let i = i as u32;
			changed = Some(changed.map_or((i, i), |(first, _)| (first, i)));
		}
		Ok(changed.map(|(first, last)| Rect {
			x:      rect.x,
			y:      rect.y + first,
			width:  rect.width,
			height: last - first + 1,
		}))
	}
}

/// Bytes of a BGRX frame of `rect`.
const fn bytes(rect: Rect) -> usize {
	rect.width as usize * rect.height as usize * 4
}

/// Fails unless the root window's pixels are 32-bit little-endian
/// `0x00RRGGBB` (BGRX bytes): depth 24 or 32 true color.
fn check_format(conn: &RustConnection, root: Window) -> Result<(), Failure> {
	let setup = conn.setup();
	let unsupported = |what: String| {
		Failure::new(
			FailureKind::Unsupported,
			aiden_i18n::tr!("x11.pixels_unsupported", detail = what),
		)
	};
	let Some(screen) = setup.roots.iter().find(|s| s.root == root) else {
		return Err(unsupported(aiden_i18n::tr!("x11.no_screen").into_owned()));
	};
	let depth = screen.root_depth;
	let bpp = setup
		.pixmap_formats
		.iter()
		.find(|f| f.depth == depth)
		.map(|f| f.bits_per_pixel);
	let visual = screen
		.allowed_depths
		.iter()
		.flat_map(|d| &d.visuals)
		.find(|v| v.visual_id == screen.root_visual);
	let masks = visual.map(|v| (v.red_mask, v.green_mask, v.blue_mask));
	if !matches!(depth, 24 | 32)
		|| bpp != Some(32)
		|| masks != Some((0xff_0000, 0xff00, 0xff))
		|| setup.image_byte_order != ImageOrder::LSB_FIRST
	{
		return Err(unsupported(aiden_i18n::tr!(
			"x11.pixel_depth",
			depth = depth,
			bpp = bpp.unwrap_or(0)
		)));
	}
	Ok(())
}

/// Damage rectangles (root coordinates) inside `monitor`, in monitor px.
fn clip(rects: &[xproto::Rectangle], monitor: Rect) -> Vec<Rect> {
	let (left, top) = (i64::from(monitor.x), i64::from(monitor.y));
	let (right, bottom) = (left + i64::from(monitor.width), top + i64::from(monitor.height));
	rects
		.iter()
		.filter_map(|r| {
			let x0 = i64::from(r.x).max(left);
			let y0 = i64::from(r.y).max(top);
			let x1 = (i64::from(r.x) + i64::from(r.width)).min(right);
			let y1 = (i64::from(r.y) + i64::from(r.height)).min(bottom);
			(x0 < x1 && y0 < y1).then(|| Rect {
				x:      (x0 - left) as u32,
				y:      (y0 - top) as u32,
				width:  (x1 - x0) as u32,
				height: (y1 - y0) as u32,
			})
		})
		.collect()
}

/// What to grab for `rects`: each of them, or their bounds when they are
/// many or cover most of it anyway.
fn plan(rects: Vec<Rect>) -> Vec<Rect> {
	if rects.len() <= 1 {
		return rects;
	}
	let x0 = rects.iter().map(|r| r.x).min().unwrap_or(0);
	let y0 = rects.iter().map(|r| r.y).min().unwrap_or(0);
	let x1 = rects.iter().map(|r| r.x + r.width).max().unwrap_or(0);
	let y1 = rects.iter().map(|r| r.y + r.height).max().unwrap_or(0);
	let bounds = Rect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
	let area: u64 = rects
		.iter()
		.map(|r| u64::from(r.width) * u64::from(r.height))
		.sum();
	if rects.len() > MAX_GRABS || area * 2 > u64::from(bounds.width) * u64::from(bounds.height) {
		vec![bounds]
	} else {
		rects
	}
}

/// The cursor `reply` shows (premultiplied ARGB) as straight RGBA; `None`
/// when it is invisible.
fn cursor(reply: &xfixes::GetCursorImageReply) -> Option<Cursor> {
	let mut rgba = Vec::with_capacity(reply.cursor_image.len() * 4);
	for &pixel in &reply.cursor_image {
		let [b, g, r, a] = pixel.to_le_bytes();
		let straight = |c: u8| {
			if a == 0 {
				0
			} else {
				((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
			}
		};
		rgba.extend_from_slice(&[straight(r), straight(g), straight(b), a]);
	}
	if reply.width == 0 || reply.height == 0 || !rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0) {
		return None;
	}
	Some(Cursor {
		width: u32::from(reply.width),
		height: u32::from(reply.height),
		hotspot: [u32::from(reply.xhot), u32::from(reply.yhot)],
		rgba,
	})
}

/// A shared memory segment the server writes images into.
struct Shm {
	/// The server's name for it.
	seg:  shm::Seg,
	/// Its mapping in this process.
	ptr:  NonNull<u8>,
	/// Its size in bytes.
	len:  usize,
	/// A System V segment (`shmat`), else a memfd mapping (`mmap`).
	sysv: bool,
}

// SAFETY: the mapping is plain memory owned by this value; only the thread
// holding it reads it.
unsafe impl Send for Shm {}

impl Shm {
	/// A segment of `len` bytes the server attached: a memfd it receives
	/// (MIT-SHM 1.2), else a System V segment; `None` when neither attaches.
	fn new(conn: &RustConnection, len: usize) -> Result<Option<Self>, Failure> {
		let version = conn
			.shm_query_version()
			.map_err(gone)?
			.reply()
			.map_err(failed)?;
		if (version.major_version, version.minor_version) >= (1, 2)
			&& let Some(shm) = Self::memfd(conn, len)?
		{
			return Ok(Some(shm));
		}
		Self::sysv(conn, len)
	}

	/// A memfd mapping handed to the server.
	fn memfd(conn: &RustConnection, len: usize) -> Result<Option<Self>, Failure> {
		let seg = conn.generate_id().map_err(failed_id)?;
		// SAFETY: plain syscall with a NUL-terminated name; checked below.
		let fd = unsafe { libc::memfd_create(c"aiden-screen".as_ptr(), libc::MFD_CLOEXEC) };
		if fd < 0 {
			return Ok(None);
		}
		// SAFETY: `fd` is a new descriptor nothing else owns.
		let fd = unsafe { OwnedFd::from_raw_fd(fd) };
		// SAFETY: plain syscall on the owned descriptor.
		if unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
			return Ok(None);
		}
		// SAFETY: maps `len` bytes of the memfd sized above, shared, at an
		// address of the kernel's choosing; checked below.
		let ptr = unsafe {
			libc::mmap(
				std::ptr::null_mut(),
				len,
				libc::PROT_READ | libc::PROT_WRITE,
				libc::MAP_SHARED,
				fd.as_raw_fd(),
				0,
			)
		};
		if ptr == libc::MAP_FAILED {
			return Ok(None);
		}
		let Some(ptr) = NonNull::new(ptr.cast::<u8>()) else {
			return Ok(None);
		};
		// Unmapped on drop when the server refuses it.
		let shm = Self { seg, ptr, len, sysv: false };
		match conn.shm_attach_fd(seg, fd, false).map_err(gone)?.check() {
			Ok(()) => Ok(Some(shm)),
			Err(ReplyError::ConnectionError(e)) => Err(gone(e)),
			Err(ReplyError::X11Error(e)) => {
				tracing::debug!(error = ?e.error_kind, "x11 shm memfd refused");
				Ok(None)
			},
		}
	}

	/// A System V segment the server attaches by id (removed once both sides
	/// detach).
	fn sysv(conn: &RustConnection, len: usize) -> Result<Option<Self>, Failure> {
		let seg = conn.generate_id().map_err(failed_id)?;
		// SAFETY: plain syscall; checked below.
		let id = unsafe { libc::shmget(libc::IPC_PRIVATE, len, libc::IPC_CREAT | 0o600) };
		if id < 0 {
			return Ok(None);
		}
		// SAFETY: attaches the segment just created at an address of the
		// kernel's choosing; checked below.
		let ptr = unsafe { libc::shmat(id, std::ptr::null(), 0) };
		let ptr = if ptr as isize == -1 {
			None
		} else {
			NonNull::new(ptr.cast::<u8>())
		};
		// Detached on drop when the server refuses it.
		let shm = ptr.map(|ptr| Self { seg, ptr, len, sysv: true });
		let check = shm.as_ref().map(|_| {
			conn
				.shm_attach(seg, id as u32, false)
				.map(|cookie| cookie.check())
		});
		// The segment goes once the server and this process detach.
		// SAFETY: plain syscall on the segment created above.
		unsafe { libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut()) };
		match check {
			None => Ok(None),
			Some(Err(e)) => Err(gone(e)),
			Some(Ok(Ok(()))) => Ok(shm),
			Some(Ok(Err(ReplyError::ConnectionError(e)))) => Err(gone(e)),
			Some(Ok(Err(ReplyError::X11Error(e)))) => {
				tracing::debug!(error = ?e.error_kind, "x11 shm segment refused");
				Ok(None)
			},
		}
	}

	/// The segment's bytes (what the server's last image wrote).
	const fn bytes(&self) -> &[u8] {
		// SAFETY: `ptr` maps `len` bytes for this value's lifetime; the server
		// writes only during a `GetImage` this thread waits for.
		unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
	}
}

impl Drop for Shm {
	fn drop(&mut self) {
		if self.sysv {
			// SAFETY: detaches the attachment this value owns.
			unsafe { libc::shmdt(self.ptr.as_ptr().cast()) };
		} else {
			// SAFETY: unmaps the mapping this value owns.
			unsafe { libc::munmap(self.ptr.as_ptr().cast(), self.len) };
		}
	}
}

#[cfg(test)]
mod tests {
	use x11rb::protocol::xproto::Rectangle;

	use super::{clip, plan};
	use crate::Rect;

	#[test]
	fn damage_clips_to_the_monitor() {
		let monitor = Rect { x: 1920, y: 0, width: 1280, height: 1024 };
		let rects = [
			Rectangle { x: 1900, y: -10, width: 40, height: 30 },
			Rectangle { x: 0, y: 0, width: 100, height: 100 },
			Rectangle { x: 3190, y: 1020, width: 50, height: 50 },
		];
		assert_eq!(clip(&rects, monitor), [Rect { x: 0, y: 0, width: 20, height: 20 }, Rect {
			x:      1270,
			y:      1020,
			width:  10,
			height: 4,
		}]);
	}

	#[test]
	fn sparse_damage_grabs_each_rect_dense_its_bounds() {
		let a = Rect { x: 0, y: 0, width: 10, height: 10 };
		let b = Rect { x: 500, y: 500, width: 10, height: 10 };
		assert_eq!(plan(vec![a, b]), [a, b]);
		let c = Rect { x: 10, y: 0, width: 10, height: 10 };
		assert_eq!(plan(vec![a, c]), [Rect { x: 0, y: 0, width: 20, height: 10 }]);
	}
}
