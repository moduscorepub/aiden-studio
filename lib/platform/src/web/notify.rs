//! System notifications through the web Notification API: permission is
//! requested on first use (or ahead of it, from a user gesture,
//! [`Host::request_notification_permission`]), notifications are tagged
//! with their id (so a
//! repost replaces one), clicks reach the app, and the page closes its
//! notifications when it unmounts.

use std::{
	cell::{Cell, RefCell},
	collections::HashMap,
};

use js_sys::Reflect;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{NotificationOptions, NotificationPermission};

use super::{dialog::message, host::Host, shared::Shared};
use crate::{Event, HostError, Notification};

/// The JS function handling a notification's `click` and `close` events.
type Handler = Closure<dyn FnMut(web_sys::Event)>;

/// The page's notifications.
#[derive(Default)]
pub struct Notifications {
	/// Shown notifications by id.
	shown:   RefCell<HashMap<String, web_sys::Notification>>,
	/// Notifications posted while permission is being asked for, shown once
	/// it is granted.
	waiting: RefCell<Vec<Notification>>,
	/// `Notification.requestPermission()` is in flight.
	asking:  Cell<bool>,
	/// The `click` and `close` handler of every shown notification.
	handler: RefCell<Option<Handler>>,
}

impl Host {
	/// Posts `notification` through the browser's Notification API,
	/// replacing a shown one with the same id (its `tag`). The first post
	/// asks the user for permission (browsers may require a user gesture
	/// for that): it and later posts wait for the answer, are shown once it
	/// is granted and dropped if it is refused. The subtitle becomes the
	/// body's first line; action buttons need a service worker and are not
	/// shown. Clicking one focuses the page, closes it and delivers
	/// [`Event::NotificationClicked`] with no action. The page's
	/// notifications close when it unmounts.
	///
	/// # Errors
	///
	/// [`HostError::Unsupported`] without the Notification API;
	/// [`HostError::Failed`] when the user blocked notifications for the
	/// site or the browser refuses page notifications (e.g. Chrome on
	/// Android, which allows them only from service workers).
	pub fn notify(&mut self, notification: &Notification) -> Result<(), HostError> {
		post(&self.shared, notification)
	}

	/// Asks the user for permission to post notifications
	/// (`Notification.requestPermission()`) unless it was answered already
	/// or a request is in flight. Call it from a key or click handler:
	/// browsers may ignore a request without a user gesture, and a post
	/// without one (a background alert) could then never ask.
	pub fn request_notification_permission(&mut self) {
		if supported(&self.shared)
			&& web_sys::Notification::permission() == NotificationPermission::Default
		{
			ask(&self.shared);
		}
	}

	/// Closes the notification posted with `id` (or drops it while waiting
	/// for permission). No-op without one.
	pub fn remove_notification(&mut self, id: &str) {
		let notifications = &self.shared.notifications;
		notifications
			.waiting
			.borrow_mut()
			.retain(|waiting| waiting.id != id);
		let shown = notifications.shown.borrow_mut().remove(id);
		if let Some(shown) = shown {
			shown.close();
		}
	}

	/// Registers with the system's push service. No-op: a page has no
	/// device token (Web Push needs a service worker this host does not
	/// install), so no [`Event::PushToken`] follows.
	pub const fn register_push(&mut self) {}

	/// Replaces the keys pushed payloads are opened with. No-op: nothing is
	/// pushed to a page.
	pub const fn set_push_keys(&mut self, _keys: &[crate::PushKey]) {}

	/// Whether live surfaces can show. Never: a page has none.
	pub const fn live_activities(&self) -> bool {
		false
	}

	/// Shows the live surface `activity`, or updates it when it runs.
	/// Always [`LiveActivityError::Unsupported`](crate::LiveActivityError)
	/// in a browser.
	pub const fn live_activity(
		&mut self,
		_activity: &crate::LiveActivity,
	) -> Result<(), crate::LiveActivityError> {
		Err(crate::LiveActivityError::Unsupported)
	}

	/// Ends the live surface `id`. No-op: a page shows none.
	pub const fn end_live_activity(
		&mut self,
		_id: &str,
		_state: Option<&str>,
		_end: crate::LiveActivityEnd,
	) {
	}
}

/// Whether the page has the Notification API.
fn supported(shared: &Shared) -> bool {
	Reflect::has(&shared.window, &JsValue::from_str("Notification")).unwrap_or(false)
}

/// [`Host::notify`].
fn post(shared: &Shared, notification: &Notification) -> Result<(), HostError> {
	if !supported(shared) {
		return Err(HostError::Unsupported);
	}
	match web_sys::Notification::permission() {
		NotificationPermission::Granted => show(shared, notification),
		NotificationPermission::Default => {
			wait(shared, notification);
			Ok(())
		},
		_ => {
			tracing::debug!("notifications are blocked for this site");
			Err(HostError::Failed(aiden_i18n::tr!("notification_error.blocked").into_owned()))
		},
	}
}

/// Keeps `notification` until permission is answered, asking for it unless
/// a request is in flight.
fn wait(shared: &Shared, notification: &Notification) {
	let notifications = &shared.notifications;
	{
		let mut waiting = notifications.waiting.borrow_mut();
		waiting.retain(|waiting| waiting.id != notification.id);
		waiting.push(notification.clone());
	}
	ask(shared);
}

/// Asks for the notification permission unless a request is in flight; the
/// notifications waiting show once it is granted.
fn ask(shared: &Shared) {
	let notifications = &shared.notifications;
	if notifications.asking.replace(true) {
		return;
	}
	let Ok(request) = web_sys::Notification::request_permission() else {
		tracing::debug!("cannot request the notification permission");
		notifications.asking.set(false);
		notifications.waiting.take();
		return;
	};
	let weak = shared.weak();
	wasm_bindgen_futures::spawn_local(async move {
		let answer = wasm_bindgen_futures::JsFuture::from(request).await;
		let Some(shared) = weak.upgrade() else {
			return;
		};
		let notifications = &shared.notifications;
		notifications.asking.set(false);
		let waiting = notifications.waiting.take();
		let granted =
			answer.is_ok() && web_sys::Notification::permission() == NotificationPermission::Granted;
		if granted {
			for notification in &waiting {
				if let Err(e) = show(&shared, notification) {
					tracing::debug!(error = %e, "cannot show a notification");
				}
			}
		} else {
			tracing::debug!(dropped = waiting.len(), "notification permission denied");
		}
	});
}

/// Shows `notification` now (permission is granted).
fn show(shared: &Shared, notification: &Notification) -> Result<(), HostError> {
	let options = NotificationOptions::new();
	let body = match &notification.subtitle {
		Some(subtitle) if notification.body.is_empty() => subtitle.clone(),
		Some(subtitle) => format!("{subtitle}\n{}", notification.body),
		None => notification.body.clone(),
	};
	options.set_body(&body);
	options.set_tag(&notification.id);
	if notification.silent {
		options.set_silent(Some(true));
	}
	let shown = web_sys::Notification::new_with_options(&notification.title, &options)
		.map_err(|error| HostError::Failed(message(&error)))?;
	let notifications = &shared.notifications;
	{
		let mut handler = notifications.handler.borrow_mut();
		let handler = handler.get_or_insert_with(|| {
			let weak = shared.weak();
			Closure::new(move |event: web_sys::Event| {
				if let Some(shared) = weak.upgrade() {
					handle(&shared, &event);
				}
			})
		});
		shown.set_onclick(Some(handler.as_ref().unchecked_ref()));
		shown.set_onclose(Some(handler.as_ref().unchecked_ref()));
	}
	let replaced = notifications
		.shown
		.borrow_mut()
		.insert(notification.id.clone(), shown);
	// The browser replaced it by its tag already; this closes it where not.
	if let Some(replaced) = replaced {
		detach(&replaced);
		replaced.close();
	}
	Ok(())
}

/// A shown notification was clicked (focus the page, close it, tell the
/// app) or closed (forget it).
fn handle(shared: &Shared, event: &web_sys::Event) {
	let Some(target) = event.target() else {
		return;
	};
	let target: &JsValue = target.as_ref();
	let id = shared
		.notifications
		.shown
		.borrow()
		.iter()
		.find(|(_, shown)| AsRef::<JsValue>::as_ref(*shown) == target)
		.map(|(id, _)| id.clone());
	let Some(id) = id else {
		return;
	};
	let shown = shared.notifications.shown.borrow_mut().remove(&id);
	if let Some(shown) = &shown {
		detach(shown);
	}
	if event.type_() != "click" {
		return;
	}
	let _ = shared.window.focus();
	if let Some(shown) = shown {
		shown.close();
	}
	shared.dispatch(Event::NotificationClicked { id, action: None });
}

/// Unhooks the host's handler from `notification`.
fn detach(notification: &web_sys::Notification) {
	notification.set_onclick(None);
	notification.set_onclose(None);
}

/// Closes the page's notifications and forgets waiting ones (unmount).
pub fn unmount(shared: &Shared) {
	let notifications = &shared.notifications;
	notifications.waiting.take();
	for (_, shown) in notifications.shown.take() {
		detach(&shown);
		shown.close();
	}
	notifications.handler.take();
}
