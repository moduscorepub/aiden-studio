//! Reading shared storage (`/sdcard`) on Android.
//!
//! It holds folders other apps keep there, such as a configuration Termux
//! shares. From Android 11 a
//! non-media file there is readable only with all files access
//! (`MANAGE_EXTERNAL_STORAGE`), which the user turns on in the system's
//! settings page for the app; before it, the `READ_EXTERNAL_STORAGE`
//! permission (with the manifest's legacy storage on Android 10) does.

use jni::{
	Env, JavaVM, jni_sig, jni_str,
	objects::{JObject, JValue},
};

/// The permission that reads shared storage before Android 11.
const READ: &str = "android.permission.READ_EXTERNAL_STORAGE";
/// Android 11 (R): all files access replaces [`READ`].
const ALL_FILES_SDK: i32 = 30;
/// The settings page with this app's all files access switch.
const APP_PAGE: &str = "android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION";
/// The settings page listing every app's switch, where a system without
/// [`APP_PAGE`] goes.
const LIST_PAGE: &str = "android.settings.MANAGE_ALL_FILES_ACCESS_PERMISSION";

/// Runs `f` with this thread attached to the VM and the activity in hand;
/// a Java exception `f` leaves pending becomes the error.
pub(super) fn with_activity<T>(
	f: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
) -> Result<T, String> {
	let app = super::activity().ok_or("no activity")?;
	// SAFETY: the activity's VM pointer stays valid for the process.
	let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
	vm.attach_current_thread(|env| {
		// SAFETY: a global reference the glue owns for the activity's life;
		// it is borrowed here, never deleted.
		let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
		f(env, &activity)
	})
	.map_err(|error: jni::errors::Error| error.to_string())
}

/// The system's API level (`Build.VERSION.SDK_INT`).
pub(super) fn sdk(env: &mut Env<'_>) -> jni::errors::Result<i32> {
	env.get_static_field(jni_str!("android/os/Build$VERSION"), jni_str!("SDK_INT"), jni_sig!("I"))?
		.i()
}

/// Whether the app may read shared storage: all files access from Android 11,
/// the read permission before.
pub fn all_files_access() -> bool {
	let held = with_activity(|env, activity| {
		if sdk(env)? >= ALL_FILES_SDK {
			return env
				.call_static_method(
					jni_str!("android/os/Environment"),
					jni_str!("isExternalStorageManager"),
					jni_sig!("()Z"),
					&[],
				)?
				.z();
		}
		let name = env.new_string(READ)?;
		let state = env
			.call_method(
				activity,
				jni_str!("checkSelfPermission"),
				jni_sig!("(Ljava/lang/String;)I"),
				&[JValue::Object(&name)],
			)?
			.i()?;
		Ok(state == 0)
	});
	held.unwrap_or_else(|error| {
		tracing::warn!(%error, "cannot read the shared storage access");
		false
	})
}

/// Asks for shared storage access.
///
/// It opens the system's all files access page for the app (else the page
/// listing every app) from Android 11, asks for the read permission before. The
/// answer shows in [`all_files_access`] once the user comes back.
pub fn request_all_files_access() {
	let sdk = with_activity(|env, _| sdk(env));
	let asked = match sdk {
		Ok(sdk) if sdk >= ALL_FILES_SDK => open_page(APP_PAGE, true).or_else(|error| {
			tracing::debug!(%error, "no all files access page for the app");
			open_page(LIST_PAGE, false)
		}),
		Ok(_) => with_activity(|env, activity| {
			let name = env.new_string(READ)?;
			let names = env.new_object_array(1, jni_str!("java/lang/String"), &name)?;
			env.call_method(
				activity,
				jni_str!("requestPermissions"),
				jni_sig!("([Ljava/lang/String;I)V"),
				&[JValue::Object(&names), JValue::Int(2)],
			)?;
			Ok(())
		}),
		Err(error) => Err(error),
	};
	if let Err(error) = asked {
		tracing::warn!(%error, "cannot ask for shared storage access");
	}
}

/// Starts the settings page `action`, about this app when `package`.
fn open_page(action: &str, package: bool) -> Result<(), String> {
	with_activity(|env, activity| {
		let action = env.new_string(action)?;
		let intent = if package {
			let name = env
				.call_method(
					activity,
					jni_str!("getPackageName"),
					jni_sig!("()Ljava/lang/String;"),
					&[],
				)?
				.l()?;
			let prefix = env.new_string("package:")?;
			let spec = env
				.call_method(
					&prefix,
					jni_str!("concat"),
					jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
					&[JValue::Object(&name)],
				)?
				.l()?;
			let uri = env
				.call_static_method(
					jni_str!("android/net/Uri"),
					jni_str!("parse"),
					jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
					&[JValue::Object(&spec)],
				)?
				.l()?;
			env.new_object(
				jni_str!("android/content/Intent"),
				jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
				&[JValue::Object(&action), JValue::Object(&uri)],
			)?
		} else {
			env.new_object(jni_str!("android/content/Intent"), jni_sig!("(Ljava/lang/String;)V"), &[
				JValue::Object(&action),
			])?
		};
		env.call_method(
			activity,
			jni_str!("startActivity"),
			jni_sig!("(Landroid/content/Intent;)V"),
			&[JValue::Object(&intent)],
		)?;
		Ok(())
	})
}
