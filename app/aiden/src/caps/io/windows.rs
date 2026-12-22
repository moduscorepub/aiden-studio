//! Windows: every name below the pane's directory is opened with
//! `NtCreateFile` relative to the handle of the folder before it
//! (`OBJECT_ATTRIBUTES.RootDirectory`), one checked component at a time,
//! with `FILE_OPEN_REPARSE_POINT`: a symbolic link, junction, mount point or
//! any other reparse point is opened as itself and refused, never followed,
//! and a folder renamed or swapped after it was opened leaves its handle on
//! the folder that was checked. Names Win32 would read as something other
//! than the name given ([`plain`]) are refused before any open. A write
//! creates an exclusive, unshared temporary file through the folder's
//! handle, gives it the replaced file's DACL and attributes handle to
//! handle, and renames it over the target relative to that same handle; a
//! failed write deletes the temporary through its own handle.

use std::{
	ffi::OsStr,
	fs::File,
	io::{self, Write as _},
	mem::offset_of,
	os::windows::{
		ffi::OsStrExt as _,
		fs::OpenOptionsExt as _,
		io::{AsRawHandle, FromRawHandle as _, OwnedHandle},
	},
	path::{Path, PathBuf},
	ptr,
};

use windows_sys::{
	Wdk::{
		Foundation::OBJECT_ATTRIBUTES,
		Storage::FileSystem::{
			FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
			FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT, FileRenameInformation,
			FileRenameInformationEx, NtCreateFile, NtSetInformationFile,
		},
	},
	Win32::{
		Foundation::{
			ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED, HANDLE, LocalFree,
			NTSTATUS, OBJ_CASE_INSENSITIVE, RtlNtStatusToDosError, UNICODE_STRING,
		},
		Security::{
			Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
			DACL_SECURITY_INFORMATION, GetKernelObjectSecurity, PSECURITY_DESCRIPTOR,
			SECURITY_ATTRIBUTES, SetKernelObjectSecurity,
		},
		Storage::FileSystem::{
			BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, DELETE, FILE_ATTRIBUTE_ARCHIVE,
			FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
			FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
			FILE_ATTRIBUTE_TAG_INFO, FILE_BASIC_INFO, FILE_DISPOSITION_INFO,
			FILE_FLAG_BACKUP_SEMANTICS, FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
			FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE,
			FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE, FILE_TYPE_DISK, FileAttributeTagInfo,
			FileBasicInfo, FileDispositionInfo, FileFullDirectoryInfo, FileFullDirectoryRestartInfo,
			GetFileInformationByHandle, GetFileInformationByHandleEx, GetFileType,
			LOCKFILE_FAIL_IMMEDIATELY, LockFileEx, READ_CONTROL, SYNCHRONIZE,
			SetFileInformationByHandle, UnlockFileEx, WRITE_DAC,
		},
		System::IO::{IO_STATUS_BLOCK, OVERLAPPED, OVERLAPPED_0_0},
	},
};

/// What a walked folder's handle may do: list, be walked through, be
/// checked, and serve synchronous I/O.
const DIR_ACCESS: u32 = FILE_LIST_DIRECTORY | FILE_TRAVERSE | FILE_READ_ATTRIBUTES | SYNCHRONIZE;
/// Others may keep reading, writing, renaming and deleting what is open.
const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
/// `FILE_RENAME_INFORMATION` flags (ntifs.h), not in windows-sys.
const RENAME_REPLACE_IF_EXISTS: u32 = 0x1;
const RENAME_POSIX_SEMANTICS: u32 = 0x2;
/// SQLite's Windows reader lock (`os_win.c`): a shared lock on the 510
/// bytes after its pending and reserved bytes, at 1 GiB.
const SHARED_FIRST: u32 = 0x4000_0002;
const SHARED_SIZE: u32 = 510;
/// Attributes a replacement keeps from the file it replaces.
const KEPT: u32 = FILE_ATTRIBUTE_HIDDEN
	| FILE_ATTRIBUTE_SYSTEM
	| FILE_ATTRIBUTE_ARCHIVE
	| FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;

fn nt(status: NTSTATUS) -> io::Result<()> {
	if status >= 0 {
		return Ok(());
	}
	// SAFETY: a pure status conversion.
	let code = unsafe { RtlNtStatusToDosError(status) };
	Err(io::Error::from_raw_os_error(code as i32))
}

fn last<T>() -> io::Result<T> {
	Err(io::Error::last_os_error())
}

/// `name` as UTF-16 when it is one plain name that Win32 and NT read the
/// same way: not empty, `.` or `..`; no separator, drive or stream colon,
/// wildcard, quote, pipe or control character; no trailing dot or space
/// (Win32 drops them); not a DOS device name (`CON`, `nul.txt`, `COM1`…).
pub(super) fn plain(name: &OsStr) -> io::Result<Vec<u16>> {
	let units: Vec<u16> = name.encode_wide().collect();
	let bad = || {
		io::Error::new(
			io::ErrorKind::InvalidInput,
			format!("{} is not a plain name", name.to_string_lossy()),
		)
	};
	let end = *units.last().ok_or_else(bad)?;
	let unsafe_unit = |u: u16| {
		u < 0x20
			|| matches!(
				char::from_u32(u32::from(u)),
				Some('\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
			)
	};
	if units.len() > 255
		|| end == u16::from(b'.')
		|| end == u16::from(b' ')
		|| units.iter().any(|&u| unsafe_unit(u))
		|| device(name)
	{
		return Err(bad());
	}
	Ok(units)
}

/// Win32 reserves DOS device stems even with an extension or a space before the
/// dot.
fn device(name: &OsStr) -> bool {
	let stem = name
		.as_encoded_bytes()
		.split(|&b| b == b'.')
		.next()
		.unwrap_or_default();
	let stem = stem.trim_ascii_end();
	if [b"CON".as_slice(), b"PRN", b"AUX", b"NUL", b"CONIN$", b"CONOUT$"]
		.iter()
		.any(|dev| stem.eq_ignore_ascii_case(dev))
	{
		return true;
	}
	let Some((port, digit)) = stem.split_first_chunk::<3>() else {
		return false;
	};
	(port.eq_ignore_ascii_case(b"COM") || port.eq_ignore_ascii_case(b"LPT"))
		&& matches!(digit, [b'0'..=b'9'] | [0xc2, 0xb9 | 0xb2 | 0xb3])
}

/// The attributes of what `handle` has open, which must be on a disk (not a
/// device or pipe).
fn attributes(handle: &impl AsRawHandle) -> io::Result<u32> {
	let handle = handle.as_raw_handle();
	let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
	// SAFETY: an open handle and a record of the size given.
	let ok = unsafe {
		GetFileInformationByHandleEx(
			handle,
			FileAttributeTagInfo,
			(&raw mut tag).cast(),
			size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
		)
	};
	if ok == 0 {
		return last();
	}
	// SAFETY: an open handle.
	if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
		return Err(io::Error::other("not a file on disk"));
	}
	Ok(tag.FileAttributes)
}

/// The attributes of what a relative open found, which must be no reparse
/// point and a directory exactly when `dir`.
fn checked(handle: &OwnedHandle, dir: bool) -> io::Result<u32> {
	let attributes = attributes(handle)?;
	if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
		return Err(io::Error::new(io::ErrorKind::PermissionDenied, "a link or other reparse point"));
	}
	match (attributes & FILE_ATTRIBUTE_DIRECTORY != 0, dir) {
		(true, true) | (false, false) => Ok(attributes),
		(false, true) => Err(io::Error::other("not a directory")),
		(true, false) => Err(io::Error::other("not a regular file")),
	}
}

/// An open directory: the authority every path below it is resolved from.
pub(super) struct Dir(OwnedHandle);

impl Dir {
	/// The pane's directory itself: the user's own working directory,
	/// whatever links led there.
	pub(super) fn root(path: &Path) -> io::Result<Self> {
		let file = std::fs::OpenOptions::new()
			.access_mode(DIR_ACCESS)
			.share_mode(SHARE_ALL)
			.custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
			.open(path)?;
		if attributes(&file)? & FILE_ATTRIBUTE_DIRECTORY == 0 {
			return Err(io::Error::other("not a directory"));
		}
		Ok(Self(file.into()))
	}

	pub(super) fn child(&self, name: &OsStr) -> io::Result<Self> {
		let handle =
			self.open(&plain(name)?, DIR_ACCESS, SHARE_ALL, 0, FILE_OPEN, FILE_DIRECTORY_FILE)?;
		checked(&handle, true)?;
		Ok(Self(handle))
	}

	/// One checked component `name` opened relative to this handle: a
	/// reparse point is opened as itself, never followed.
	fn open(
		&self,
		name: &[u16],
		access: u32,
		share: u32,
		attributes: u32,
		disposition: u32,
		options: u32,
	) -> io::Result<OwnedHandle> {
		let length =
			u16::try_from(name.len() * 2).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
		let object = UNICODE_STRING {
			Length:        length,
			MaximumLength: length,
			Buffer:        name.as_ptr().cast_mut(),
		};
		let object_attributes = OBJECT_ATTRIBUTES {
			Length:                   size_of::<OBJECT_ATTRIBUTES>() as u32,
			RootDirectory:            self.0.as_raw_handle(),
			ObjectName:               &raw const object,
			Attributes:               OBJ_CASE_INSENSITIVE,
			SecurityDescriptor:       ptr::null(),
			SecurityQualityOfService: ptr::null(),
		};
		let mut handle: HANDLE = ptr::null_mut();
		let mut status = IO_STATUS_BLOCK::default();
		// SAFETY: valid out pointers, a name and attributes that outlive the
		// call, and no extended attributes.
		nt(unsafe {
			NtCreateFile(
				&raw mut handle,
				access,
				&raw const object_attributes,
				&raw mut status,
				ptr::null(),
				attributes,
				share,
				disposition,
				options | FILE_SYNCHRONOUS_IO_NONALERT | FILE_OPEN_REPARSE_POINT,
				ptr::null(),
				0,
			)
		})?;
		// SAFETY: `NtCreateFile` succeeded and returned a handle owned here.
		Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
	}

	/// Regular file `name` here, opened read-only without following a
	/// reparse point; anything else is refused.
	pub(super) fn file(&self, name: &OsStr) -> io::Result<File> {
		let handle = self.open(
			&plain(name)?,
			FILE_GENERIC_READ,
			SHARE_ALL,
			0,
			FILE_OPEN,
			FILE_NON_DIRECTORY_FILE,
		)?;
		checked(&handle, false)?;
		Ok(File::from(handle))
	}

	/// Whether anything (a reparse point included, unfollowed) is named
	/// `name` here. What cannot be checked counts as there.
	pub(super) fn has(&self, name: &OsStr) -> bool {
		let Ok(name) = plain(name) else { return true };
		match self.open(&name, FILE_READ_ATTRIBUTES | SYNCHRONIZE, SHARE_ALL, 0, FILE_OPEN, 0) {
			Ok(_) => true,
			Err(e) => e.kind() != io::ErrorKind::NotFound,
		}
	}

	/// Its entries: name, whether a directory, size of a regular file.
	/// Reparse points are listed as what they are, never followed.
	pub(super) fn entries(&self, max: usize) -> io::Result<(Vec<(String, bool, u64)>, usize)> {
		// 64 KiB, aligned for `FILE_FULL_DIR_INFO`.
		let mut buf = vec![0u64; 8192];
		let len = (buf.len() * size_of::<u64>()) as u32;
		let mut class = FileFullDirectoryRestartInfo;
		let mut out = Vec::new();
		let mut more = 0;
		loop {
			// SAFETY: an open directory handle and a writable buffer of `len`
			// bytes.
			if unsafe {
				GetFileInformationByHandleEx(
					self.0.as_raw_handle(),
					class,
					buf.as_mut_ptr().cast(),
					len,
				)
			} == 0
			{
				let e = io::Error::last_os_error();
				if e.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
					break;
				}
				return Err(e);
			}
			class = FileFullDirectoryInfo;
			let base = buf.as_ptr().cast::<u8>();
			let mut offset = 0;
			loop {
				// SAFETY: the system wrote whole, 8-byte aligned entries chained
				// by `NextEntryOffset` inside the buffer, each name
				// `FileNameLength` bytes long.
				let (name, attributes, end, next) = unsafe {
					let entry = base.add(offset).cast::<FILE_FULL_DIR_INFO>();
					let name = std::slice::from_raw_parts(
						(&raw const (*entry).FileName).cast::<u16>(),
						(*entry).FileNameLength as usize / 2,
					);
					(name, (*entry).FileAttributes, (*entry).EndOfFile, (*entry).NextEntryOffset)
				};
				if name != [u16::from(b'.')] && name != [u16::from(b'.'); 2] {
					if out.len() < max {
						let link = attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0;
						let dir = !link && attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
						let size = if link || dir {
							0
						} else {
							u64::try_from(end).unwrap_or(0)
						};
						out.push((String::from_utf16_lossy(name), dir, size));
					} else {
						more += 1;
					}
				}
				if next == 0 {
					break;
				}
				offset += next as usize;
			}
		}
		Ok((out, more))
	}

	/// Replaces regular file `name` here (or creates it) with `bytes`: an
	/// exclusive, unshared temporary file created next to it with its DACL
	/// and attributes, synced, then renamed over it relative to this
	/// handle. A reparse point or a directory in its place is refused, never
	/// followed; a failed write deletes the temporary through its handle.
	pub(super) fn replace(&self, name: &OsStr, bytes: &[u8]) -> io::Result<()> {
		let target = plain(name)?;
		let (attributes, security) = match self.open(
			&target,
			READ_CONTROL | FILE_READ_ATTRIBUTES | SYNCHRONIZE,
			SHARE_ALL,
			0,
			FILE_OPEN,
			0,
		) {
			Ok(existing) => {
				let kept = checked(&existing, false)? & KEPT;
				(
					if kept == 0 {
						FILE_ATTRIBUTE_NORMAL
					} else {
						kept
					},
					Some(dacl(&existing)?),
				)
			},
			Err(e) if e.kind() == io::ErrorKind::NotFound => (FILE_ATTRIBUTE_NORMAL, None),
			Err(e) => return Err(e),
		};
		let file = self.exclusive(attributes)?;
		let renamed = (|| {
			if let Some(security) = &security {
				// SAFETY: a handle open with WRITE_DAC and the self-relative
				// descriptor read from the replaced file.
				if unsafe {
					SetKernelObjectSecurity(
						file.as_raw_handle(),
						DACL_SECURITY_INFORMATION,
						security.as_ptr().cast_mut().cast(),
					)
				} == 0
				{
					return last();
				}
			}
			(&file).write_all(bytes)?;
			file.sync_all()?;
			self.rename(&file, &target)
		})();
		if renamed.is_err() {
			dispose(&file);
		}
		renamed
	}

	/// A new file with an unpredictable name, created exclusively
	/// (`FILE_CREATE`) and unshared in this directory.
	fn exclusive(&self, attributes: u32) -> io::Result<File> {
		for _ in 0..16 {
			let name: Vec<u16> = super::bound::temp_name()?.encode_utf16().collect();
			match self.open(
				&name,
				FILE_GENERIC_WRITE | DELETE | WRITE_DAC,
				0,
				attributes,
				FILE_CREATE,
				FILE_NON_DIRECTORY_FILE,
			) {
				Ok(handle) => return Ok(File::from(handle)),
				Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {},
				Err(e) => return Err(e),
			}
		}
		Err(io::Error::from(io::ErrorKind::AlreadyExists))
	}

	/// Renames open `file` to checked name `target` in this directory,
	/// replacing what is there: POSIX semantics where the system has them
	/// (a target others hold open is still replaced), else a plain replace.
	fn rename(&self, file: &File, target: &[u16]) -> io::Result<()> {
		let name_len = target.len() * 2;
		let size =
			(offset_of!(FILE_RENAME_INFO, FileName) + name_len).max(size_of::<FILE_RENAME_INFO>());
		let mut buf = vec![0u64; size.div_ceil(size_of::<u64>())];
		let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
		// SAFETY: `buf` is zeroed, 8-byte aligned and holds the record and
		// the name.
		unsafe {
			(*info).RootDirectory = self.0.as_raw_handle();
			(*info).FileNameLength = name_len as u32;
			let name = (&raw mut (*info).FileName).cast::<u16>();
			std::slice::from_raw_parts_mut(name, target.len()).copy_from_slice(target);
		}
		let set = |flags: u32, class| {
			let mut status = IO_STATUS_BLOCK::default();
			// SAFETY: as above; `file` is open with DELETE access and the
			// record is `size` bytes.
			nt(unsafe {
				(*info).Anonymous.Flags = flags;
				NtSetInformationFile(
					file.as_raw_handle(),
					&raw mut status,
					info.cast(),
					size as u32,
					class,
				)
			})
		};
		match set(RENAME_REPLACE_IF_EXISTS | RENAME_POSIX_SEMANTICS, FileRenameInformationEx) {
			Err(e)
				if matches!(e.raw_os_error(), Some(code)
					if code == ERROR_INVALID_PARAMETER as i32 || code == ERROR_NOT_SUPPORTED as i32) =>
			{
				// Before Windows 10 1709, or a file system without POSIX
				// renames: `ReplaceIfExists`, a BOOLEAN in the union's low byte.
				set(1, FileRenameInformation)
			},
			done => done,
		}
	}
}

/// The DACL of what `handle` (open with READ_CONTROL) has open, as a
/// self-relative security descriptor, read from the handle alone.
fn dacl(handle: &OwnedHandle) -> io::Result<Vec<u64>> {
	let mut needed = 0u32;
	// SAFETY: a size query: no buffer, a valid out pointer.
	unsafe {
		GetKernelObjectSecurity(
			handle.as_raw_handle(),
			DACL_SECURITY_INFORMATION,
			ptr::null_mut(),
			0,
			&raw mut needed,
		);
	}
	if needed == 0 {
		return last();
	}
	let mut buf = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
	// SAFETY: a buffer of at least `needed` bytes, aligned for a descriptor.
	if unsafe {
		GetKernelObjectSecurity(
			handle.as_raw_handle(),
			DACL_SECURITY_INFORMATION,
			buf.as_mut_ptr().cast(),
			needed,
			&raw mut needed,
		)
	} == 0
	{
		return last();
	}
	Ok(buf)
}

/// Marks `file` (open with DELETE) to be deleted when its handle closes.
fn dispose(file: &File) {
	let info = FILE_DISPOSITION_INFO { DeleteFile: true };
	// SAFETY: an open handle and a record of the size given.
	unsafe {
		SetFileInformationByHandle(
			file.as_raw_handle(),
			FileDispositionInfo,
			(&raw const info).cast(),
			size_of::<FILE_DISPOSITION_INFO>() as u32,
		);
	}
}

/// What says a file changed: volume and file id, length, write and change
/// times.
#[derive(PartialEq, Eq)]
pub(super) struct Stamp {
	/// Its length in bytes.
	pub(super) len: u64,
	id:             (u32, u64),
	times:          (i64, i64),
}

pub(super) fn stamp(file: &File) -> io::Result<Stamp> {
	let handle = file.as_raw_handle();
	// SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid.
	let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
	// SAFETY: an open handle and a record that outlives the call.
	if unsafe { GetFileInformationByHandle(handle, &raw mut info) } == 0 {
		return last();
	}
	let mut basic = FILE_BASIC_INFO::default();
	// SAFETY: an open handle and a record of the size given.
	if unsafe {
		GetFileInformationByHandleEx(
			handle,
			FileBasicInfo,
			(&raw mut basic).cast(),
			size_of::<FILE_BASIC_INFO>() as u32,
		)
	} == 0
	{
		return last();
	}
	Ok(Stamp {
		len:   u64::from(info.nFileSizeHigh) << 32 | u64::from(info.nFileSizeLow),
		id:    (
			info.dwVolumeSerialNumber,
			u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
		),
		times: (basic.LastWriteTime, basic.ChangeTime),
	})
}

/// SQLite's shared reader lock on `file`, held until dropped.
pub(super) struct Reader<'a>(&'a File);

fn shared_range() -> OVERLAPPED {
	let mut at = OVERLAPPED::default();
	at.Anonymous.Anonymous = OVERLAPPED_0_0 { Offset: SHARED_FIRST, OffsetHigh: 0 };
	at
}

/// Takes SQLite's reader lock on `file` as its Windows VFS does: refused at
/// once while a writer holds the range exclusively, and keeping a writer
/// from taking it (to change the file) until dropped.
pub(super) fn reader(file: &File) -> io::Result<Reader<'_>> {
	let mut at = shared_range();
	// SAFETY: an open synchronous handle and an OVERLAPPED naming the range.
	if unsafe {
		LockFileEx(file.as_raw_handle(), LOCKFILE_FAIL_IMMEDIATELY, 0, SHARED_SIZE, 0, &raw mut at)
	} == 0
	{
		return last();
	}
	Ok(Reader(file))
}

impl Drop for Reader<'_> {
	fn drop(&mut self) {
		let mut at = shared_range();
		// SAFETY: releases the range this guard locked on the same handle.
		unsafe { UnlockFileEx(self.0.as_raw_handle(), 0, SHARED_SIZE, 0, &raw mut at) };
	}
}

/// A fresh folder in the temporary directory that only its owner may open
/// (a protected DACL granting Owner Rights alone), created exclusively.
pub(super) fn private_folder() -> io::Result<PathBuf> {
	let sddl: Vec<u16> = "D:P(A;OICI;FA;;;OW)".encode_utf16().chain([0]).collect();
	let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
	// SAFETY: a NUL-terminated SDDL string and an out pointer the call fills.
	if unsafe {
		ConvertStringSecurityDescriptorToSecurityDescriptorW(
			sddl.as_ptr(),
			SDDL_REVISION_1,
			&raw mut descriptor,
			ptr::null_mut(),
		)
	} == 0
	{
		return last();
	}
	let security = SECURITY_ATTRIBUTES {
		nLength:              size_of::<SECURITY_ATTRIBUTES>() as u32,
		lpSecurityDescriptor: descriptor,
		bInheritHandle:       0,
	};
	let made = (|| {
		for _ in 0..16 {
			let path = std::env::temp_dir().join(super::bound::temp_name()?);
			let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
			// SAFETY: a NUL-terminated path and attributes that outlive the call.
			if unsafe { CreateDirectoryW(wide.as_ptr(), &raw const security) } != 0 {
				return Ok(path);
			}
			let e = io::Error::last_os_error();
			if e.kind() != io::ErrorKind::AlreadyExists {
				return Err(e);
			}
		}
		Err(io::Error::from(io::ErrorKind::AlreadyExists))
	})();
	// SAFETY: the descriptor the conversion allocated with `LocalAlloc`.
	unsafe { LocalFree(descriptor) };
	made
}

/// New file `path` in a private folder, created exclusively (never over
/// anything already there, a link included) and unshared while written.
pub(super) fn private_file(path: &Path) -> io::Result<File> {
	std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.share_mode(0)
		.open(path)
}

#[cfg(test)]
mod tests {
	use std::{fs, process::Command};

	use serde_json::json;

	use super::*;
	use crate::caps::{Query, io::run};

	/// A junction `link` to folder `target`: a reparse point any user may
	/// make (`mklink /J`), unlike a symbolic link.
	fn junction(link: &Path, target: &Path) {
		let made = Command::new("cmd")
			.arg("/c")
			.arg("mklink")
			.arg("/J")
			.arg(link)
			.arg(target)
			.output()
			.unwrap();
		assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
	}

	#[test]
	fn names_win32_reads_differently_are_refused_before_any_open() {
		for bad in [
			"", ".", "..", "a.", "a ", "a:b", "a::$DATA", "a*", "a?", "a\"", "a<", "a|", "a\\b",
			"a/b", "CON", "con", "nul.txt", "Aux .md", "COM1", "lpt9.log", "COM¹", "CONIN$", "\u{1}x",
		] {
			assert!(plain(OsStr::new(bad)).is_err(), "{bad:?}");
		}
		for good in ["a.txt", ".env", "CONSOLE", "COM10", "nul_x", "résumé.md", "a b"] {
			assert!(plain(OsStr::new(good)).is_ok(), "{good:?}");
		}
	}

	#[test]
	fn directory_requests_stay_below_the_pane_directory_handle_and_never_follow_reparse_points() {
		let tmp = tempfile::tempdir().unwrap();
		let outside = tempfile::tempdir().unwrap();
		let dir = tmp.path();
		fs::write(dir.join("a.txt"), "hé!").unwrap();
		fs::create_dir(dir.join("sub")).unwrap();
		fs::write(outside.path().join("secret"), "no").unwrap();
		junction(&dir.join("away"), outside.path());
		let read = |path: &str, max| run(&Query::FilesRead { path: path.into(), max }, dir);
		assert_eq!(
			read("a.txt", 2).unwrap(),
			json!({ "text": "h", "truncated": true }),
			"a cut character is dropped"
		);
		assert_eq!(read("A.TXT", 9).unwrap(), json!({ "text": "hé!", "truncated": false }));
		for bad in [
			"away/secret",
			"away",
			"../a.txt",
			"sub/../a.txt",
			"a.txt:stream",
			"a.txt.",
			"nul",
			"C:/Windows/win.ini",
		] {
			assert!(read(bad, 9).is_err(), "{bad}");
		}
		assert!(
			run(&Query::FilesList("away".into()), dir).is_err(),
			"a junction is not listed through"
		);
		let listing = run(&Query::FilesList(String::new()), dir).unwrap();
		let names: Vec<_> = listing["entries"]
			.as_array()
			.unwrap()
			.iter()
			.map(|e| e["name"].clone())
			.collect();
		assert_eq!(
			names,
			[json!("sub"), json!("a.txt"), json!("away")],
			"folders first; a junction is no folder"
		);
		assert_eq!(listing["entries"][1]["size"], 4);

		run(&Query::FilesWrite { path: "a.txt".into(), text: "bye".into() }, dir).unwrap();
		assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "bye");
		run(&Query::FilesWrite { path: "sub/new.txt".into(), text: "n".into() }, dir).unwrap();
		assert_eq!(fs::read_to_string(dir.join("sub/new.txt")).unwrap(), "n");
		for bad in ["away/secret", "away", "sub", "CON", "a.txt:s", "x/y.txt"] {
			assert!(
				run(&Query::FilesWrite { path: bad.into(), text: "x".into() }, dir).is_err(),
				"{bad}"
			);
		}
		assert_eq!(fs::read_to_string(outside.path().join("secret")).unwrap(), "no");
		let leftovers = fs::read_dir(dir)
			.unwrap()
			.flatten()
			.filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
			.count();
		assert_eq!(leftovers, 0, "no temporary file is left behind");
	}

	#[test]
	fn a_failed_replace_deletes_its_temporary_through_the_handle() {
		let tmp = tempfile::tempdir().unwrap();
		let dir = tmp.path();
		fs::write(dir.join("ro.txt"), "keep").unwrap();
		let mut permissions = fs::metadata(dir.join("ro.txt")).unwrap().permissions();
		permissions.set_readonly(true);
		fs::set_permissions(dir.join("ro.txt"), permissions.clone()).unwrap();
		assert!(run(&Query::FilesWrite { path: "ro.txt".into(), text: "x".into() }, dir).is_err());
		assert_eq!(
			fs::read_to_string(dir.join("ro.txt")).unwrap(),
			"keep",
			"a read-only file is not replaced"
		);
		let leftovers = fs::read_dir(dir)
			.unwrap()
			.flatten()
			.filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
			.count();
		assert_eq!(leftovers, 0);
		#[allow(clippy::permissions_set_readonly_false, reason = "lets the folder be removed")]
		permissions.set_readonly(false);
		fs::set_permissions(dir.join("ro.txt"), permissions).unwrap();
	}

	#[test]
	fn a_folder_swapped_for_a_junction_after_the_walk_does_not_redirect_a_write() {
		let tmp = tempfile::tempdir().unwrap();
		let outside = tempfile::tempdir().unwrap();
		let dir = tmp.path();
		fs::create_dir(dir.join("sub")).unwrap();
		let handle = Dir::root(dir).unwrap().walk(Path::new("sub")).unwrap();
		fs::rename(dir.join("sub"), dir.join("moved")).unwrap();
		junction(&dir.join("sub"), outside.path());
		handle.replace(OsStr::new("f.txt"), b"x").unwrap();
		assert!(dir.join("moved/f.txt").exists(), "written into the folder that was walked");
		assert!(!outside.path().join("f.txt").exists(), "never through the junction");
	}

	#[test]
	fn sqlite_reads_a_locked_coherent_snapshot_through_the_checked_handle() {
		let tmp = tempfile::tempdir().unwrap();
		let dir = tmp.path();
		let db = rusqlite::Connection::open(dir.join("t.db")).unwrap();
		db.execute_batch(
			"CREATE TABLE t (n INTEGER, s TEXT); INSERT INTO t VALUES (1, 'x'), (2, 'y');",
		)
		.unwrap();
		let tables = run(&Query::DbTables("t.db".into()), dir).unwrap();
		assert_eq!(
			tables["tables"][0]["name"], "t",
			"a quiet file another connection holds open reads"
		);
		let page =
			run(&Query::DbRows { path: "t.db".into(), table: "t".into(), from: 1, rows: 5 }, dir)
				.unwrap();
		assert_eq!(page["rows"], json!([[2, "y"]]));
		// A writer holding the database exclusively (mid-commit) keeps the
		// snapshot out instead of letting it copy half-written pages.
		db.execute_batch("BEGIN EXCLUSIVE;").unwrap();
		assert!(run(&Query::DbTables("t.db".into()), dir).is_err());
		db.execute_batch("COMMIT;").unwrap();
		drop(db);

		fs::create_dir(dir.join("real")).unwrap();
		fs::copy(dir.join("t.db"), dir.join("real/t.db")).unwrap();
		junction(&dir.join("via"), &dir.join("real"));
		assert!(run(&Query::DbTables("via/t.db".into()), dir).is_err(), "not through a junction");
		assert!(run(&Query::DbTables("real/t.db:x".into()), dir).is_err(), "no alternate stream");

		let wal = rusqlite::Connection::open(dir.join("w.db")).unwrap();
		wal.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t (n);")
			.unwrap();
		drop(wal);
		let refused = run(&Query::DbTables("w.db".into()), dir).unwrap_err();
		assert!(refused.contains("WAL") || refused.contains("-wal"), "{refused}");
		fs::write(dir.join("t.db-journal"), b"hot").unwrap();
		assert!(
			run(&Query::DbTables("t.db".into()), dir)
				.unwrap_err()
				.contains("-journal")
		);
	}
}
