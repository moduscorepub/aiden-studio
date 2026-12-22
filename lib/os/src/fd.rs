//! Open Unix file descriptors: whether `exec` closes them, whether reads
//! and writes on them wait, and passing them to another process.
//!
//! [`set_on_exec`] sets or clears `FD_CLOEXEC`, keeping a descriptor to this
//! process or handing it to a program it runs; [`set_nonblocking`] sets
//! `O_NONBLOCK` for descriptors a poll loop waits on; [`send`] and [`recv`]
//! pass descriptors over a connected Unix socket (`SCM_RIGHTS`), the
//! receiving process getting its own for the same open files.

use std::{
	io,
	os::fd::{AsFd, AsRawFd as _, BorrowedFd, FromRawFd as _, OwnedFd, RawFd},
};

/// What `exec` does with a descriptor ([`set_on_exec`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnExec {
	/// Closes it (`FD_CLOEXEC`): a descriptor this process keeps to itself.
	Close,
	/// Leaves it open for the program run to inherit.
	Inherit,
}

/// Sets what `exec` does with `fd`.
///
/// # Errors
/// When the descriptor's flags cannot be read or set.
pub fn set_on_exec(fd: impl AsFd, on_exec: OnExec) -> io::Result<()> {
	let fd = fd.as_fd().as_raw_fd();
	// SAFETY: `fd` is borrowed, so open for the call; F_GETFD takes no
	// argument.
	let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
	if flags < 0 {
		return Err(io::Error::last_os_error());
	}
	let flags = match on_exec {
		OnExec::Close => flags | libc::FD_CLOEXEC,
		OnExec::Inherit => flags & !libc::FD_CLOEXEC,
	};
	// SAFETY: as above; F_SETFD takes the new descriptor flags.
	if unsafe { libc::fcntl(fd, libc::F_SETFD, flags) } < 0 {
		return Err(io::Error::last_os_error());
	}
	Ok(())
}

/// Makes reads and writes on `fd` return [`io::ErrorKind::WouldBlock`]
/// instead of waiting (`O_NONBLOCK`).
///
/// # Errors
/// When the descriptor's status flags cannot be read or set.
pub fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
	let fd = fd.as_fd().as_raw_fd();
	// SAFETY: `fd` is borrowed, so open for the call; F_GETFL takes no
	// argument.
	let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
	// SAFETY: as above; F_SETFL takes the new status flags.
	if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
		return Err(io::Error::last_os_error());
	}
	Ok(())
}

/// Most descriptors one [`send`] carries: the kernels' limit per message
/// (Linux `SCM_MAX_FD`, 253) with room to spare.
pub const MAX_FDS: usize = 64;

/// Sends `bytes` over the connected Unix socket `socket` with `fds`
/// attached (`SCM_RIGHTS`).
///
/// The process that [`recv`]s them gets descriptors of its own for the same
/// open files. Those stay open there whatever this process does with its own.
/// Returns how many bytes went.
///
/// A stream socket carries descriptors only with data: `bytes` holds one
/// at least, and the receiver gets the descriptors with the first of them.
///
/// # Errors
/// When `bytes` is empty, `fds` holds more than [`MAX_FDS`], or the send
/// fails.
pub fn send(socket: impl AsFd, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<usize> {
	if bytes.is_empty() || fds.len() > MAX_FDS {
		return Err(io::Error::new(
			io::ErrorKind::InvalidInput,
			aiden_i18n::tr!("descriptor.send_invalid", limit = "MAX_FDS"),
		));
	}
	let payload = (fds.len() * size_of::<RawFd>()) as u32;
	// SAFETY: CMSG_SPACE only computes a size.
	let space = unsafe { libc::CMSG_SPACE(payload) } as usize;
	// `u64`s: a control buffer aligned for `cmsghdr`.
	let mut control = vec![0u64; space.div_ceil(size_of::<u64>())];
	let mut iov = libc::iovec { iov_base: bytes.as_ptr().cast_mut().cast(), iov_len: bytes.len() };
	// SAFETY: zero is a valid `msghdr`: no name, no buffers.
	let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
	msg.msg_iov = &raw mut iov;
	msg.msg_iovlen = 1;
	if !fds.is_empty() {
		msg.msg_control = control.as_mut_ptr().cast();
		msg.msg_controllen = space as _;
		// SAFETY: `msg` names a control buffer of `space` bytes, room for
		// one header and `fds`' numbers, which the writes below fill; the
		// data may be unaligned for `RawFd`.
		unsafe {
			let header = libc::CMSG_FIRSTHDR(&raw const msg);
			(*header).cmsg_level = libc::SOL_SOCKET;
			(*header).cmsg_type = libc::SCM_RIGHTS;
			(*header).cmsg_len = libc::CMSG_LEN(payload) as _;
			let data = libc::CMSG_DATA(header).cast::<RawFd>();
			for (at, fd) in fds.iter().enumerate() {
				data.add(at).write_unaligned(fd.as_raw_fd());
			}
		}
	}
	loop {
		// SAFETY: `msg` points at `iov`, `bytes` and `control`, which
		// outlive the call; the socket is borrowed, so open.
		let sent = unsafe { libc::sendmsg(socket.as_fd().as_raw_fd(), &raw const msg, 0) };
		if let Ok(sent) = usize::try_from(sent) {
			return Ok(sent);
		}
		let error = io::Error::last_os_error();
		if error.kind() != io::ErrorKind::Interrupted {
			return Err(error);
		}
	}
}

/// Receives up to `buf.len()` bytes from the connected Unix socket
/// `socket`, and the descriptors [`send`] attached to them (each closed on
/// `exec`): how many bytes came (0: the peer closed), and the descriptors.
///
/// # Errors
/// When the receive fails, or more than [`MAX_FDS`] descriptors came with
/// the bytes (the kernel closed those it could not hand over).
pub fn recv(socket: impl AsFd, buf: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
	let room = (MAX_FDS * size_of::<RawFd>()) as u32;
	// SAFETY: CMSG_SPACE only computes a size.
	let space = unsafe { libc::CMSG_SPACE(room) } as usize;
	let mut control = vec![0u64; space.div_ceil(size_of::<u64>())];
	let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
	// SAFETY: zero is a valid `msghdr`: no name, no buffers.
	let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
	msg.msg_iov = &raw mut iov;
	msg.msg_iovlen = 1;
	msg.msg_control = control.as_mut_ptr().cast();
	msg.msg_controllen = space as _;
	#[cfg(any(target_os = "linux", target_os = "android"))]
	let flags = libc::MSG_CMSG_CLOEXEC;
	#[cfg(not(any(target_os = "linux", target_os = "android")))]
	let flags = 0;
	let read = loop {
		// SAFETY: `msg` points at `iov`, `buf` and `control`, which outlive
		// the call and are writable for their lengths.
		let read = unsafe { libc::recvmsg(socket.as_fd().as_raw_fd(), &raw mut msg, flags) };
		if let Ok(read) = usize::try_from(read) {
			break read;
		}
		let error = io::Error::last_os_error();
		if error.kind() != io::ErrorKind::Interrupted {
			return Err(error);
		}
	};
	let mut fds = Vec::new();
	// SAFETY: `recvmsg` filled `msg`'s control buffer with whole headers
	// up to `msg_controllen`, which CMSG_FIRSTHDR and CMSG_NXTHDR walk;
	// each SCM_RIGHTS header's data holds descriptor numbers this process
	// owns now, read unaligned.
	unsafe {
		let mut header = libc::CMSG_FIRSTHDR(&raw const msg);
		while !header.is_null() {
			if (*header).cmsg_level == libc::SOL_SOCKET && (*header).cmsg_type == libc::SCM_RIGHTS {
				let data = libc::CMSG_DATA(header);
				let len = (*header).cmsg_len as usize - data.offset_from(header.cast::<u8>()) as usize;
				let data = data.cast::<RawFd>();
				for at in 0..len / size_of::<RawFd>() {
					fds.push(OwnedFd::from_raw_fd(data.add(at).read_unaligned()));
				}
			}
			header = libc::CMSG_NXTHDR(&raw const msg, header);
		}
	}
	if msg.msg_flags & libc::MSG_CTRUNC != 0 {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			aiden_i18n::tr!("descriptor.receive_limit", limit = "MAX_FDS"),
		));
	}
	#[cfg(not(any(target_os = "linux", target_os = "android")))]
	for fd in &fds {
		set_on_exec(fd, OnExec::Close)?;
	}
	Ok((read, fds))
}

#[cfg(test)]
mod tests {
	use std::{
		io::{Read as _, Write as _},
		os::unix::net::UnixStream,
	};

	use super::*;

	/// Descriptors sent stay open in the receiver after the sender closed
	/// its own: what goes into the received pipe end comes out of the
	/// sender's other end.
	#[test]
	fn a_sent_descriptor_outlives_the_senders_copy() {
		let (left, right) = UnixStream::pair().expect("socket pair");
		let (mut reader, writer) = std::io::pipe().expect("pipe");
		let (_, other) = std::io::pipe().expect("pipe");
		assert_eq!(send(&left, b"x", &[writer.as_fd(), other.as_fd()]).expect("sends"), 1);
		drop(writer);
		let mut buf = [0; 8];
		let (read, mut fds) = recv(&right, &mut buf).expect("receives");
		assert_eq!((read, buf[0], fds.len()), (1, b'x', 2));
		let mut received = std::fs::File::from(fds.swap_remove(0));
		received.write_all(b"through").expect("writes");
		drop(received);
		let mut out = String::new();
		reader.read_to_string(&mut out).expect("reads");
		assert_eq!(out, "through");
	}

	#[test]
	fn bytes_without_descriptors_bring_none() {
		let (left, right) = UnixStream::pair().expect("socket pair");
		send(&left, b"ab", &[]).expect("sends");
		let mut buf = [0; 2];
		let (read, fds) = recv(&right, &mut buf).expect("receives");
		assert_eq!((read, &buf, fds.len()), (2, b"ab", 0));
		drop(left);
		assert_eq!(recv(&right, &mut buf).expect("the end").0, 0, "the peer closed");
	}
}
