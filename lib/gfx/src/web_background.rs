//! Browser task turns for work that must never run inside paint.

use js_sys::{Function, Object, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::Gpu;

impl Gpu {
	/// Runs `f` outside paint, in a background-priority browser task, an idle
	/// callback, or (on browsers without either API) a timer task. Reports
	/// `false` if the host refuses all three; no queued work is left waiting.
	pub fn schedule_background(f: impl FnOnce(bool) + 'static) {
		let host = js_sys::global();
		let mut posted = None;
		// Use the browser's own promise resolver as the task callback. There
		// is no wasm closure to forget, even if the browser cancels the task.
		let idle = Promise::new(&mut |wake, reject| {
			posted = post_task(&host, &wake);
			if posted.is_none() {
				idle_or_timer(&host, &wake, &reject);
			}
		});
		spawn_local(async move {
			let wait = if let Some(task) = posted {
				if JsFuture::from(task).await.is_ok() {
					f(true);
					return;
				}
				// postTask can reject without ever calling its callback.
				Promise::new(&mut |wake, reject| idle_or_timer(&host, &wake, &reject))
			} else {
				idle
			};
			f(JsFuture::from(wait).await.is_ok());
		});
	}

	/// Calls `f` once after all work submitted so far finishes. A rejected
	/// queue completion or device loss reports `false`.
	pub fn after_background(&self, f: impl FnOnce(bool) + 'static) {
		self.device.after_background(f);
	}
}

/// The posted task's own promise, or `None` if the API is unavailable.
fn post_task(host: &JsValue, wake: &Function) -> Option<Promise> {
	let scheduler = Reflect::get(host, &"scheduler".into()).ok()?;
	if !scheduler.is_object() {
		return None;
	}
	let post = method(&scheduler, "postTask")?;
	let options = Object::new();
	Reflect::set(&options, &"priority".into(), &"background".into()).ok()?;
	post.call2(&scheduler, wake, &options).ok()?.dyn_into().ok()
}

/// An idle deadline with a timeout so continuous interaction cannot starve
/// it forever. Both it and the timer yield to the browser's event loop.
fn idle_or_timer(host: &JsValue, wake: &Function, reject: &Function) {
	if let Some(idle) = method(host, "requestIdleCallback") {
		let options = Object::new();
		if Reflect::set(&options, &"timeout".into(), &250.into()).is_ok()
			&& idle.call2(host, wake, &options).is_ok()
		{
			return;
		}
	}
	let timer = Reflect::get(host, &"setTimeout".into()).and_then(JsCast::dyn_into::<Function>);
	if let Err(error) = timer.and_then(|timer| timer.call2(host, wake, &0.into())) {
		let _ = reject.call1(&JsValue::UNDEFINED, &error);
	}
}

fn method(target: &JsValue, key: &str) -> Option<Function> {
	Reflect::get(target, &key.into()).ok()?.dyn_into().ok()
}
