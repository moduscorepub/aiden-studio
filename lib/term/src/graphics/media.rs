//! The image data side of the graphics protocol: the transmission media
//! (direct payload, files, temporary files, POSIX shared memory), zlib
//! decompression and PNG decoding.
//!
//! Everything here is deliberately free of terminal state: the functions take
//! bytes and return bytes or an error code and message that go straight into a
//! reply.

use std::{
	io::{Read, Seek, SeekFrom},
	path::{Path, PathBuf},
};

use aiden_image::{Bitmap, Format, Limits};

use super::{MAX_IMAGE_DIMENSION, TEMP_FILE_MARKER, command::Transmission, reply::Code};

/// Decompress a zlib stream of exactly `expected` bytes, as kitty requires: a
/// stream that decompresses to anything else is an error.
pub fn inflate_zlib(data: &[u8], expected: usize) -> Result<Vec<u8>, (Code, String)> {
	match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, expected) {
		Ok(out) => {
			if out.len() != expected {
				return Err((
					Code::EInval,
					aiden_i18n::tr!(
						"graphics_media.image_data_size_post_inflation_does_not_match_expected_size"
					)
					.into_owned(),
				));
			}
			Ok(out)
		},
		Err(e) => {
			// kitty names the zlib error: too much output is Z_BUF_ERROR, any
			// other failure is reported as corrupt data.
			let name = match e.status {
				miniz_oxide::inflate::TINFLStatus::HasMoreOutput => "Z_BUF_ERROR",
				_ => "Z_DATA_ERROR",
			};
			Err((
				Code::EInval,
				aiden_i18n::tr!(
					"graphics_media.failed_to_inflate_image_data_with_error",
					name = name
				),
			))
		},
	}
}

/// Decode a PNG image into RGBA8 pixels, expanding palette, gray and 16-bit
/// images just as kitty's libpng setup does. Failures are the code and
/// message kitty replies with.
pub fn decode_png(data: &[u8]) -> Result<Bitmap, (Code, String)> {
	let _span = tracing::debug_span!("kitty_image_decode", bytes = data.len()).entered();
	let limits = Limits { side: MAX_IMAGE_DIMENSION, ..Limits::NONE };
	aiden_image::decode(Format::Png, data, limits).map_err(|e| match e {
		aiden_image::Error::TooLarge => {
			(Code::ENoMem, aiden_i18n::tr!("graphics_media.png_image_is_too_large").into_owned())
		},
		aiden_image::Error::Malformed(message) => (Code::EBadPng, message),
	})
}

/// Read the data of a file, temporary file or shared memory object medium.
///
/// `name` is the payload of the command interpreted as a path. `size` and
/// `offset` are the `S` and `O` keys: zero must be passed for "not given", in
/// which case the whole file from `offset` on is read. At most `limit` bytes
/// are taken (`MAX_DATA_SZ`, as for a direct upload): a range holding more is
/// refused before anything is read, so a client naming a huge file or object
/// cannot make the terminal hold it.
///
/// Errors are the code and message to put into the reply.
pub fn read_medium(
	kind: Transmission,
	name: &str,
	offset: u32,
	size: u32,
	limit: usize,
) -> Result<Vec<u8>, (Code, String)> {
	match kind {
		Transmission::Shm => read_shm(name, offset, size, limit),
		Transmission::File | Transmission::TempFile => {
			let data = read_file(name, offset, size, limit);
			// A temporary file is deleted whether or not it could be read, as
			// long as it is where temporary files belong and carries the marker
			// that says the client meant it to be temporary.
			if kind == Transmission::TempFile
				&& name.contains(TEMP_FILE_MARKER)
				&& is_path_in_temp_dir(Path::new(name))
				&& let Err(e) = std::fs::remove_file(name)
			{
				tracing::debug!(error = %e, "cannot remove temporary image file");
			}
			data
		},
		Transmission::Direct => unreachable!("direct payloads are not read from a medium"),
	}
}

/// Where the bytes a medium of `len` bytes yields for the `O` (`offset`) and
/// `S` (`size`, 0: to the end) keys start, and how many there are, both cut at
/// its end.
///
/// # Errors
/// [`Code::EBig`] when there are more than `limit`.
fn span(len: u64, offset: u32, size: u32, limit: usize) -> Result<(u64, usize), (Code, String)> {
	let start = u64::from(offset).min(len);
	let rest = len - start;
	let count = match size {
		0 => rest,
		size => rest.min(u64::from(size)),
	};
	match usize::try_from(count) {
		Ok(count) if count <= limit => Ok((start, count)),
		_ => Err((Code::EBig, aiden_i18n::tr!("graphics_media.too_much_data").into_owned())),
	}
}

/// Read the data of a regular file: at most `limit` bytes ([`span`]).
fn read_file(name: &str, offset: u32, size: u32, limit: usize) -> Result<Vec<u8>, (Code, String)> {
	let path = Path::new(name);
	// Check without opening so that a FIFO or device file cannot block us.
	let meta = std::fs::metadata(path).map_err(|e| open_error(&e))?;
	if !meta.is_file() {
		tracing::debug!(kind = "kitty_graphics", reason = "not a regular file", "image read denied");
		return Err((
			Code::EPerm,
			aiden_i18n::tr!("graphics_media.permission_denied_to_read_image_file").into_owned(),
		));
	}
	if !readable_path(path) {
		tracing::debug!(
			kind = "kitty_graphics",
			reason = "path outside allowed directories",
			"image read denied"
		);
		return Err((
			Code::EPerm,
			aiden_i18n::tr!("graphics_media.permission_denied_to_read_image_file").into_owned(),
		));
	}
	let (start, count) = span(meta.len(), offset, size, limit)?;
	let mut file = std::fs::File::open(path).map_err(|e| open_error(&e))?;
	if start != 0 {
		file
			.seek(SeekFrom::Start(start))
			.map_err(|e| read_error(&e))?;
	}
	let mut data = Vec::new();
	// No more than was checked: a file growing meanwhile yields no more.
	file
		.take(count as u64)
		.read_to_end(&mut data)
		.map_err(|e| read_error(&e))?;
	Ok(data)
}

/// The error reply for a file that could not be opened or inspected.
fn open_error(e: &std::io::Error) -> (Code, String) {
	(
		Code::EBadF,
		aiden_i18n::tr!(
			"graphics_media.failed_to_open_file_for_graphics_transmission_with_error",
			os_error_e = os_error(e)
		),
	)
}

/// The error reply for a file that could not be read.
fn read_error(e: &std::io::Error) -> (Code, String) {
	(
		Code::EBadF,
		aiden_i18n::tr!(
			"graphics_media.failed_to_read_file_for_graphics_transmission_with_error",
			os_error_e = os_error(e)
		),
	)
}

/// Format an I/O error as `[errno] message`.
fn os_error(e: &std::io::Error) -> String {
	match e.raw_os_error() {
		#[cfg(unix)]
		Some(errno) => format!("[{errno}] {}", strerror(errno)),
		#[cfg(not(unix))]
		Some(errno) => format!("[{errno}] {e}"),
		None => e.to_string(),
	}
}

/// The system's description of an errno, like C's `strerror`.
#[cfg(unix)]
fn strerror(errno: i32) -> String {
	// SAFETY: strerror returns a pointer to a static NUL terminated string for
	// any integer, and we only read it until the NUL.
	unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) }
		.to_string_lossy()
		.into_owned()
}

/// Whether the file may be read: symlinks are followed
/// but the process, system and device filesystems are refused (except
/// `/dev/shm`, where shared memory objects live).
fn readable_path(path: &Path) -> bool {
	let Ok(real) = std::fs::canonicalize(path) else {
		return false;
	};
	let mut parts = real.components().filter_map(|c| match c {
		std::path::Component::Normal(p) => Some(p.to_string_lossy().into_owned()),
		_ => None,
	});
	match parts.next().as_deref() {
		Some("sys" | "proc") => false,
		Some("dev") => parts.next().as_deref() == Some("shm"),
		_ => true,
	}
}

/// Whether a path is inside one of the platform's temporary directories, which
/// gates deletion of the temporary file medium.
fn is_path_in_temp_dir(path: &Path) -> bool {
	let Ok(real) = std::fs::canonicalize(path) else {
		return false;
	};
	let mut candidates: Vec<PathBuf> = vec![PathBuf::from("/tmp"), PathBuf::from("/dev/shm")];
	candidates.push(std::env::temp_dir());
	if let Some(dir) = std::env::var_os("TMPDIR") {
		candidates.push(PathBuf::from(dir));
	}
	candidates
		.into_iter()
		.filter_map(|c| std::fs::canonicalize(c).ok())
		.any(|c| real.starts_with(c))
}

/// Read a POSIX shared memory object (at most `limit` bytes, [`span`]) and
/// unlink it, as kitty does.
#[cfg(unix)]
fn read_shm(name: &str, offset: u32, size: u32, limit: usize) -> Result<Vec<u8>, (Code, String)> {
	use std::os::fd::FromRawFd;
	let cname = std::ffi::CString::new(name).map_err(|_| {
		(
			Code::EBadF,
			"Failed to open file for graphics transmission with error: [22] Invalid argument"
				.to_string(),
		)
	})?;
	// SAFETY: shm_open only reads the NUL terminated name we pass it and returns
	// a file descriptor we own. It sets close-on-exec itself, as POSIX has it;
	// macOS refuses `O_CLOEXEC` with EINVAL.
	let fd = unsafe { crate::shm::open(cname.as_ptr(), libc::O_RDONLY, 0) };
	if fd == -1 {
		let e = std::io::Error::last_os_error();
		return Err(open_error(&e));
	}
	// SAFETY: fd is a fresh, valid descriptor that nothing else owns.
	let file = unsafe { std::fs::File::from_raw_fd(fd) };
	let result = mapped(&file, offset, size, limit);
	// SAFETY: shm_unlink only reads the NUL terminated name.
	unsafe { crate::shm::unlink(cname.as_ptr()) };
	result
}

/// The bytes of shared memory object `file` the `O` and `S` keys name, at
/// most `limit` ([`span`]). Read through a mapping: macOS cannot read(2) a
/// shared memory object (ENXIO).
#[cfg(unix)]
fn mapped(
	file: &std::fs::File,
	offset: u32,
	size: u32,
	limit: usize,
) -> Result<Vec<u8>, (Code, String)> {
	use std::os::fd::AsRawFd as _;
	let len = file.metadata().map_err(|e| read_error(&e))?.len();
	let (start, count) = span(len, offset, size, limit)?;
	if count == 0 {
		return Ok(Vec::new());
	}
	let len = usize::try_from(len).map_err(|_| {
		read_error(&std::io::Error::other(aiden_i18n::tr!("graphics_media.too_large").into_owned()))
	})?;
	// `start + count` is at most `len`, which fits.
	let start = start as usize;
	let end = start + count;
	// SAFETY: maps `len` readable bytes of the open object; unmapped below,
	// once, before returning.
	let map = unsafe {
		libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, file.as_raw_fd(), 0)
	};
	if map == libc::MAP_FAILED {
		return Err(read_error(&std::io::Error::last_os_error()));
	}
	// SAFETY: `map` points at `len` mapped, readable bytes until the munmap
	// below, and `start..end` lies within them.
	let data = unsafe { std::slice::from_raw_parts(map.cast::<u8>(), len) }[start..end].to_vec();
	// SAFETY: `map` and `len` are the mapping made above.
	unsafe { libc::munmap(map, len) };
	Ok(data)
}

/// Shared memory objects do not exist on this platform.
#[cfg(not(unix))]
fn read_shm(
	_name: &str,
	_offset: u32,
	_size: u32,
	_limit: usize,
) -> Result<Vec<u8>, (Code, String)> {
	Err((
		Code::ENotSup,
		aiden_i18n::tr!("graphics_media.posix_shared_memory_is_not_supported_on_this_platform")
			.into_owned(),
	))
}

/// Create a POSIX shared memory object holding `data`, for tests.
#[cfg(all(test, unix))]
pub fn write_shm(name: &str, data: &[u8]) -> std::io::Result<()> {
	use std::os::fd::{AsRawFd as _, FromRawFd};
	let cname = std::ffi::CString::new(name).expect("valid shm name");
	// SAFETY: shm_open only reads the NUL terminated name; the descriptor it
	// returns is only used through File. No `O_CLOEXEC`: macOS refuses it.
	let fd = unsafe { crate::shm::open(cname.as_ptr(), libc::O_RDWR | libc::O_CREAT, 0o600) };
	if fd == -1 {
		return Err(std::io::Error::last_os_error());
	}
	// SAFETY: fd is a fresh, valid descriptor that nothing else owns.
	let file = unsafe { std::fs::File::from_raw_fd(fd) };
	// Sized, then written through a mapping: macOS cannot write(2) one.
	file.set_len(u64::try_from(data.len()).map_err(std::io::Error::other)?)?;
	// SAFETY: maps the `data.len()` bytes the object was just sized to;
	// unmapped below, once.
	let map = unsafe {
		libc::mmap(
			std::ptr::null_mut(),
			data.len(),
			libc::PROT_READ | libc::PROT_WRITE,
			libc::MAP_SHARED,
			file.as_raw_fd(),
			0,
		)
	};
	if map == libc::MAP_FAILED {
		return Err(std::io::Error::last_os_error());
	}
	// SAFETY: `map` points at `data.len()` writable bytes, apart from `data`.
	unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), map.cast::<u8>(), data.len()) };
	// SAFETY: `map` is the mapping made above.
	unsafe { libc::munmap(map, data.len()) };
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::{super::MAX_DATA_SZ, *};

	#[test]
	fn inflate_requires_the_exact_size() {
		let raw: Vec<u8> = (0..600u32).map(|i| i as u8).collect();
		let deflated = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
		assert_eq!(inflate_zlib(&deflated, 600).unwrap(), raw);
		// More data than expected: zlib runs out of output room.
		let err = inflate_zlib(&deflated, 599).unwrap_err();
		assert_eq!(err.0, Code::EInval);
		assert_eq!(err.1, "Failed to inflate image data with error: Z_BUF_ERROR");
		// Less data than expected: the stream ends with room to spare.
		let err = inflate_zlib(&deflated, 601).unwrap_err();
		assert_eq!(err.0, Code::EInval);
		assert_eq!(err.1, "Image data size post inflation does not match expected size");
		let err = inflate_zlib(b"not zlib at all", 10).unwrap_err();
		assert_eq!(err.0, Code::EInval);
		assert_eq!(err.1, "Failed to inflate image data with error: Z_DATA_ERROR");
	}

	#[test]
	fn png_errors_use_the_kitty_code() {
		let (code, _) = decode_png(b"definitely not a png").unwrap_err();
		assert_eq!(code, Code::EBadPng);
	}

	#[test]
	fn sensitive_paths_are_refused() {
		assert!(!readable_path(Path::new("/proc/self/environ")));
		assert!(!readable_path(Path::new("/sys/kernel")));
		assert!(!readable_path(Path::new("/dev/null")));
		let tmp = std::env::temp_dir().join("aiden-graphics-test-file");
		std::fs::write(&tmp, b"x").unwrap();
		assert!(readable_path(&tmp));
		let _ = std::fs::remove_file(&tmp);
	}

	#[test]
	fn temp_dirs_are_recognized() {
		let path = std::env::temp_dir().join("tty-graphics-protocol-test");
		std::fs::write(&path, b"x").unwrap();
		assert!(is_path_in_temp_dir(&path));
		let _ = std::fs::remove_file(&path);
		assert!(!is_path_in_temp_dir(Path::new("/etc/passwd")));
	}

	#[test]
	fn non_regular_files_are_refused() {
		let dir = std::env::temp_dir();
		let (code, msg) =
			read_medium(Transmission::File, dir.to_str().unwrap(), 0, 0, MAX_DATA_SZ).unwrap_err();
		assert_eq!(code, Code::EPerm);
		assert_eq!(msg, "Permission denied to read image file");
		let (code, _) =
			read_medium(Transmission::File, "/definitely/not/here", 0, 0, MAX_DATA_SZ).unwrap_err();
		assert_eq!(code, Code::EBadF);
	}

	#[test]
	fn files_are_read_with_offset_and_size() {
		let path = std::env::temp_dir().join("aiden-graphics-offset-test");
		std::fs::write(&path, b"0123456789").unwrap();
		let name = path.to_str().unwrap();
		let read = |offset, size| read_medium(Transmission::File, name, offset, size, MAX_DATA_SZ);
		assert_eq!(read(0, 0).unwrap(), b"0123456789");
		assert_eq!(read(3, 4).unwrap(), b"3456");
		assert_eq!(read(8, 0).unwrap(), b"89");
		assert_eq!(read(20, 4).unwrap(), b"");
		let _ = std::fs::remove_file(&path);
	}

	/// A file or object holding more than the limit for the range asked is
	/// refused (kitty's `EFBIG`) instead of read; a range within it reads.
	#[test]
	fn media_past_the_limit_are_refused() {
		let path = std::env::temp_dir().join("aiden-graphics-limit-test");
		std::fs::write(&path, b"0123456789").unwrap();
		let name = path.to_str().unwrap();
		let read = |offset, size, limit| read_medium(Transmission::File, name, offset, size, limit);
		assert_eq!(read(0, 0, 9).unwrap_err().0, Code::EBig);
		assert_eq!(read(0, 10, 9).unwrap_err().0, Code::EBig);
		assert_eq!(read(2, 0, 8).unwrap(), b"23456789");
		assert_eq!(read(0, 9, 9).unwrap(), b"012345678");
		let _ = std::fs::remove_file(&path);
		#[cfg(unix)]
		{
			let shm = format!("/aiden-graphics-limit-{}", std::process::id());
			if write_shm(&shm, b"shared memory payload").is_ok() {
				assert_eq!(read_medium(Transmission::Shm, &shm, 0, 0, 4).unwrap_err().0, Code::EBig);
			}
		}
	}

	#[test]
	fn temp_files_are_deleted_only_when_they_look_like_them() {
		let named = std::env::temp_dir().join("tty-graphics-protocol-delete-me");
		std::fs::write(&named, b"payload").unwrap();
		assert_eq!(
			read_medium(Transmission::TempFile, named.to_str().unwrap(), 0, 0, MAX_DATA_SZ).unwrap(),
			b"payload"
		);
		assert!(!named.exists(), "a temporary file carrying the marker must be deleted");

		let unnamed = std::env::temp_dir().join("aiden-graphics-keep-me");
		std::fs::write(&unnamed, b"payload").unwrap();
		assert_eq!(
			read_medium(Transmission::TempFile, unnamed.to_str().unwrap(), 0, 0, MAX_DATA_SZ).unwrap(),
			b"payload"
		);
		assert!(unnamed.exists(), "a file without the marker must be kept");
		let _ = std::fs::remove_file(&unnamed);
	}

	#[cfg(unix)]
	#[test]
	fn shm_objects_are_read_and_unlinked() {
		let name = format!("/aiden-graphics-test-{}", std::process::id());
		// Some systems (macOS under a sandbox, for instance) refuse to create
		// shared memory objects at all; the failure path is checked regardless.
		// macOS rounds an object up to its page size, so the read names the
		// size, as clients do (`S`).
		let read =
			|name: &str, offset, size| read_medium(Transmission::Shm, name, offset, size, MAX_DATA_SZ);
		if write_shm(&name, b"shared memory payload").is_ok() {
			assert_eq!(read(&name, 7, 6).unwrap(), b"memory");
			// The object was unlinked, so a second read fails.
			assert_eq!(read(&name, 0, 0).unwrap_err().0, Code::EBadF);
		}
		assert_eq!(read("/aiden-graphics-not-here", 0, 0).unwrap_err().0, Code::EBadF);
	}
}
