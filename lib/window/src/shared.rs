//! [`Shared`]: state several documents of one app read and change on the UI
//! thread (its windows, a window and its popup), with change notification.

use std::{
	cell::{Cell, Ref, RefCell, RefMut},
	rc::Rc,
};

use aiden_thread::Wake;

/// A value shared by documents, cloned as a handle.
///
/// Every change through
/// [`Shared::update`] (or a [`Shared::notify`] after [`Shared::borrow_mut`])
/// bumps [`Shared::revision`] and wakes each document that
/// [`Shared::watch`]es it, whose [`Doc::refresh`](crate::Doc::refresh) then
/// picks the change up.
pub struct Shared<T> {
	/// The value and who hears of its changes, shared by every handle.
	inner: Rc<Inner<T>>,
}

/// What every handle of a [`Shared`] points at.
struct Inner<T> {
	/// The value.
	value:    RefCell<T>,
	/// Bumped by every change.
	revision: Cell<u64>,
	/// Wakes the documents watching.
	watchers: RefCell<Vec<Wake>>,
}

impl<T> Shared<T> {
	/// Shares `value`; documents join with [`Self::watch`].
	pub fn new(value: T) -> Self {
		Self {
			inner: Rc::new(Inner {
				value:    RefCell::new(value),
				revision: Cell::new(0),
				watchers: RefCell::new(Vec::new()),
			}),
		}
	}

	/// Calls `wake` on every change (typically in
	/// [`Doc::waker`](crate::Doc::waker)).
	pub fn watch(&self, wake: Wake) {
		self.inner.watchers.borrow_mut().push(wake);
	}

	/// The value.
	///
	/// # Panics
	/// A [`Self::borrow_mut`] or [`Self::update`] of it is in progress.
	pub fn borrow(&self) -> Ref<'_, T> {
		self.inner.value.borrow()
	}

	/// The value to change quietly: nobody hears of it until
	/// [`Self::notify`].
	///
	/// # Panics
	/// The value is borrowed.
	pub fn borrow_mut(&self) -> RefMut<'_, T> {
		self.inner.value.borrow_mut()
	}

	/// Changes the value with `change` and tells every watching document
	/// ([`Self::notify`]).
	///
	/// # Panics
	/// The value is borrowed.
	pub fn update<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
		let result = change(&mut self.inner.value.borrow_mut());
		self.notify();
		result
	}

	/// Marks a change: bumps [`Self::revision`] and wakes every watching
	/// document.
	pub fn notify(&self) {
		self
			.inner
			.revision
			.update(|revision| revision.wrapping_add(1));
		for wake in self.inner.watchers.borrow().iter() {
			wake.wake();
		}
	}

	/// Bumped by every change, for documents that compare it instead of
	/// watching.
	pub fn revision(&self) -> u64 {
		self.inner.revision.get()
	}
}

impl<T> Clone for Shared<T> {
	fn clone(&self) -> Self {
		Self { inner: Rc::clone(&self.inner) }
	}
}
