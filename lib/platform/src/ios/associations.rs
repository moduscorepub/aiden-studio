//! URL schemes and file types on iOS are declared by the app's
//! `Info.plist` (`CFBundleURLTypes`, `CFBundleDocumentTypes`) when it is
//! built; there is no registration at run time. Opened links and files
//! arrive through the scene ([`Event::OpenUrl`](crate::Event::OpenUrl),
//! [`Event::OpenFiles`](crate::Event::OpenFiles)).

use objc2::{ClassType, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::{NSArray, NSBundle, NSDictionary, NSString};

use crate::{AppIdentity, Associations, HostError};

/// iOS registers nothing at run time: the bundle declares its schemes and
/// types.
///
/// # Errors
/// Always [`HostError::Unsupported`].
#[expect(clippy::missing_const_for_fn, reason = "same signature as the other hosts")]
pub fn register(_app: &AppIdentity, _associations: &Associations) -> Result<(), HostError> {
	Err(HostError::Unsupported)
}

/// See [`register`].
///
/// # Errors
/// Always [`HostError::Unsupported`].
#[expect(clippy::missing_const_for_fn, reason = "same signature as the other hosts")]
pub fn unregister(_app: &AppIdentity, _associations: &Associations) -> Result<(), HostError> {
	Err(HostError::Unsupported)
}

/// Whether the bundle declares `scheme` (iOS picks among the apps declaring
/// a scheme itself).
pub fn is_default_for_scheme(_app: &AppIdentity, scheme: &str) -> bool {
	let key = NSString::from_str("CFBundleURLTypes");
	let Some(types) = NSBundle::mainBundle().objectForInfoDictionaryKey(&key) else {
		return false;
	};
	let Some(types) = array(types) else {
		return false;
	};
	let schemes_key = NSString::from_str("CFBundleURLSchemes");
	types.iter().any(|entry| {
		// SAFETY: `isKindOfClass:` takes a class; `objectForKey:` on a
		// dictionary takes a key.
		let schemes: Option<Retained<AnyObject>> = unsafe {
			let is_dictionary: bool =
				msg_send![&*entry, isKindOfClass: NSDictionary::<AnyObject, AnyObject>::class()];
			if !is_dictionary {
				return false;
			}
			msg_send![&*entry, objectForKey: &*schemes_key]
		};
		schemes.and_then(array).is_some_and(|schemes| {
			schemes.iter().any(|name| {
				name
					.downcast::<NSString>()
					.is_ok_and(|name| name.to_string().eq_ignore_ascii_case(scheme))
			})
		})
	})
}

/// `object` as an array, when it is one.
fn array(object: Retained<AnyObject>) -> Option<Retained<NSArray<AnyObject>>> {
	// SAFETY: `isKindOfClass:` takes a class; an object of the array class
	// cluster is an `NSArray` of objects.
	unsafe {
		let is_array: bool = msg_send![&*object, isKindOfClass: NSArray::<AnyObject>::class()];
		is_array.then(|| Retained::cast_unchecked(object))
	}
}
