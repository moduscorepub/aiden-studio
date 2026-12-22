//! Secure storage behind [`crate::secrets`]: Credential Manager generic
//! credentials (target `<service>/<account>`, persisted for the user on
//! this machine) and DPAPI (`CryptProtectData`, bound to the user, with the
//! service as extra entropy).

use std::{io, ptr, slice};

use windows_sys::Win32::{
	Foundation::{ERROR_NOT_FOUND, LocalFree},
	Security::{
		Credentials::{
			CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_MAX_GENERIC_TARGET_NAME_LENGTH,
			CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
			CredReadW, CredWriteW,
		},
		Cryptography::{
			CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
		},
	},
};

use crate::HostError;

/// The secret stored for `service` + `account`, `None` when there is none.
pub fn get(service: &str, account: &str) -> Result<Option<Vec<u8>>, HostError> {
	let target = target(service, account)?;
	let mut credential: *mut CREDENTIALW = ptr::null_mut();
	// SAFETY: `target` is NUL-terminated; `credential` receives a buffer
	// freed below.
	if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &raw mut credential) } == 0 {
		return absent_or_failed(None);
	}
	// SAFETY: the read succeeded: `credential` points to a credential whose
	// blob holds `CredentialBlobSize` bytes until `CredFree`, called once.
	let secret = unsafe {
		let found = &*credential;
		let secret = bytes(found.CredentialBlob, found.CredentialBlobSize);
		CredFree(credential.cast_const().cast());
		secret
	};
	Ok(Some(secret))
}

/// Stores `secret` for `service` + `account`, replacing any.
pub fn set(service: &str, account: &str, secret: &[u8]) -> Result<(), HostError> {
	let size = u32::try_from(secret.len())
		.ok()
		.filter(|&size| size <= CRED_MAX_CREDENTIAL_BLOB_SIZE)
		.ok_or_else(|| {
			HostError::Failed(format!(
				"the secret is {} bytes; Credential Manager stores at most \
				 {CRED_MAX_CREDENTIAL_BLOB_SIZE}",
				secret.len()
			))
		})?;
	let mut target = target(service, account)?;
	let credential = CREDENTIALW {
		Type: CRED_TYPE_GENERIC,
		TargetName: target.as_mut_ptr(),
		CredentialBlobSize: size,
		CredentialBlob: secret.as_ptr().cast_mut(),
		Persist: CRED_PERSIST_LOCAL_MACHINE,
		..CREDENTIALW::default()
	};
	// SAFETY: every pointer in `credential` is valid for the call, which only
	// reads them.
	if unsafe { CredWriteW(&raw const credential, 0) } == 0 {
		return Err(last_error());
	}
	Ok(())
}

/// Deletes the secret for `service` + `account`; whether there was one.
pub fn delete(service: &str, account: &str) -> Result<bool, HostError> {
	let target = target(service, account)?;
	// SAFETY: `target` is NUL-terminated and outlives the call.
	if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
		return absent_or_failed(false);
	}
	Ok(true)
}

/// Encrypts `plain` for this user with DPAPI (`service` as entropy).
pub fn encrypt(service: &str, plain: &[u8]) -> Result<Vec<u8>, HostError> {
	dpapi(service, plain, Direction::Protect)
}

/// Decrypts what [`encrypt`] returned for the same service and user.
pub fn decrypt(service: &str, cipher: &[u8]) -> Result<Vec<u8>, HostError> {
	dpapi(service, cipher, Direction::Unprotect)
}

/// Which way [`dpapi`] goes.
#[derive(Clone, Copy)]
enum Direction {
	/// `CryptProtectData`.
	Protect,
	/// `CryptUnprotectData`.
	Unprotect,
}

/// Runs `data` through DPAPI with `service` as the optional entropy (none
/// when empty), never prompting.
fn dpapi(service: &str, data: &[u8], direction: Direction) -> Result<Vec<u8>, HostError> {
	let input = blob(data)?;
	let entropy = blob(service.as_bytes())?;
	let entropy: *const CRYPT_INTEGER_BLOB = if service.is_empty() {
		ptr::null()
	} else {
		&raw const entropy
	};
	let mut output = CRYPT_INTEGER_BLOB::default();
	// SAFETY: `input` and `entropy` point to live bytes the call only reads;
	// no description or prompt; `output` receives a `LocalAlloc`ed buffer
	// freed below.
	let done = unsafe {
		match direction {
			Direction::Protect => CryptProtectData(
				&raw const input,
				ptr::null(),
				entropy,
				ptr::null(),
				ptr::null(),
				CRYPTPROTECT_UI_FORBIDDEN,
				&raw mut output,
			),
			Direction::Unprotect => CryptUnprotectData(
				&raw const input,
				ptr::null_mut(),
				entropy,
				ptr::null(),
				ptr::null(),
				CRYPTPROTECT_UI_FORBIDDEN,
				&raw mut output,
			),
		}
	};
	if done == 0 {
		return Err(last_error());
	}
	// SAFETY: the call succeeded: `output` holds `cbData` bytes, freed once
	// here.
	let result = unsafe {
		let result = bytes(output.pbData, output.cbData);
		LocalFree(output.pbData.cast());
		result
	};
	Ok(result)
}

/// A DPAPI blob over `data` (only read by the calls it is passed to).
fn blob(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB, HostError> {
	let size = u32::try_from(data.len()).map_err(|_| {
		HostError::Failed(aiden_i18n::tr!("secret_error.data_too_large").into_owned())
	})?;
	Ok(CRYPT_INTEGER_BLOB { cbData: size, pbData: data.as_ptr().cast_mut() })
}

/// A copy of the `size` bytes at `data` (none when null).
///
/// # Safety
/// A non-null `data` must be valid for reads of `size` bytes.
unsafe fn bytes(data: *const u8, size: u32) -> Vec<u8> {
	if data.is_null() {
		return Vec::new();
	}
	// SAFETY: the caller guarantees `size` readable bytes at `data`.
	unsafe { slice::from_raw_parts(data, size as usize) }.to_vec()
}

/// The generic credential target for `service` + `account`:
/// `<service>/<account>`, NUL-terminated.
fn target(service: &str, account: &str) -> Result<Vec<u16>, HostError> {
	let mut target: Vec<u16> = service
		.encode_utf16()
		.chain([u16::from(b'/')])
		.chain(account.encode_utf16())
		.collect();
	if target.contains(&0) {
		return Err(HostError::Failed(aiden_i18n::tr!("secret_error.nul_name").into_owned()));
	}
	if target.len() > CRED_MAX_GENERIC_TARGET_NAME_LENGTH as usize {
		return Err(HostError::Failed(format!(
			"credential target names are at most {CRED_MAX_GENERIC_TARGET_NAME_LENGTH} characters"
		)));
	}
	target.push(0);
	Ok(target)
}

/// `absent` when the last error is `ERROR_NOT_FOUND`, else that error.
fn absent_or_failed<T>(absent: T) -> Result<T, HostError> {
	let error = io::Error::last_os_error();
	if error.raw_os_error() == Some(ERROR_NOT_FOUND.cast_signed()) {
		tracing::debug!("no credential stored");
		Ok(absent)
	} else {
		tracing::warn!(
			status = ?error.raw_os_error(),
			error = %error,
			"credential manager call failed"
		);
		Err(HostError::Failed(error.to_string()))
	}
}

/// The calling thread's last error.
fn last_error() -> HostError {
	let error = io::Error::last_os_error();
	tracing::warn!(
		status = ?error.raw_os_error(),
		error = %error,
		"credential manager or dpapi call failed"
	);
	HostError::Failed(error.to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn target_joins_service_and_account() {
		let target = target("ca.rbc.aidenstudio.app", "ünïcode").unwrap();
		assert_eq!(target.last(), Some(&0));
		assert_eq!(
			String::from_utf16(&target[..target.len() - 1]).unwrap(),
			"ca.rbc.aidenstudio.app/ünïcode"
		);
	}

	#[test]
	fn target_rejects_nul_and_overlong_names() {
		assert!(target("app\0evil", "me").is_err());
		assert!(target("app", "me\0").is_err());
		let limit = CRED_MAX_GENERIC_TARGET_NAME_LENGTH as usize;
		// `<service>/` plus the account: exactly at the limit, then one over.
		let service = "s".repeat(limit - 2);
		assert!(target(&service, "a").is_ok());
		assert!(target(&service, "ab").is_err());
		// The limit counts UTF-16 units: an astral character takes two.
		assert!(target(&"s".repeat(limit - 3), "𝄞").is_ok());
		assert!(target(&"s".repeat(limit - 2), "𝄞").is_err());
	}
}
