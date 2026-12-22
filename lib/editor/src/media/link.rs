//! [`Link`]: image views whose cameras move as one (compare mode: the old
//! and new side of a change, side by side).
//!
//! Views join a link with [`ImageView::link`](super::ImageView::link). Every
//! tick a linked view compares its camera with the pose it last published or
//! adopted: when its own input or motion moved it (a pinch, a drag, a fling,
//! a spring flight, a zoom step) it **publishes** its view; otherwise, when
//! another view published since it last looked, it **adopts** that view.
//! So the view under the user's hands leads, the others follow frame for
//! frame (flights and rubber bands included), and leadership passes to
//! whichever view is touched next. [`tick`] ticks a set of linked views and
//! re-ticks any that ticked before a later one published, so followers
//! never lag a frame behind.
//!
//! What is shared is the view in image-relative terms: the visible center
//! as a fraction of the image and the scale per image side (the geometric
//! mean of width and height), so images of equal size line up pixel for
//! pixel and a resized image (an `@2x` asset, a re-export) shows the same
//! region at the same on-screen size. Fit is shared as Fit: each view fits
//! its own image. Nothing here allocates after [`Link::new`].

use std::{cell::RefCell, rc::Rc};

use aiden_math::{Size, Vec2};
use aiden_ui::Document;

use super::{
	ImageHandle, ImageView,
	camera::{Camera, Pose},
};

/// A group of linked image views (see the module docs). Cloning shares it.
#[derive(Clone, Debug, Default)]
pub struct Link(Rc<RefCell<Shared>>);

impl Link {
	/// A new, empty link.
	pub fn new() -> Self {
		Self::default()
	}
}

/// What the link holds: the last published view and its generation.
#[derive(Debug, Default)]
struct Shared {
	/// Bumped by every publish.
	generation: u64,
	/// The last published view.
	view:       Option<View>,
}

/// A camera's view in image-relative terms.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
	/// Fit: every view fits its own image.
	fit:    bool,
	/// The visible center as a fraction of the image (`0..1` inside it).
	center: Vec2,
	/// CSS px per image side ([`side`]).
	scale:  f32,
	/// The publisher's pose, image size and viewport: a camera with the same
	/// size and viewport takes the pose as is (no rounding through the
	/// relative terms).
	exact:  (Pose, Size, Size),
}

/// The image's side length for scale sharing: the geometric mean of its
/// width and height (so equal-size and equal-aspect images agree exactly).
fn side(size: Size) -> f32 {
	(size.w.max(1.0) * size.h.max(1.0)).sqrt()
}

impl View {
	/// `cam`'s view.
	fn of(cam: &Camera) -> Self {
		let Pose { k, origin } = cam.pose();
		let (size, view) = (cam.size(), cam.view());
		let (sv, vv) = (Vec2::from(size), Vec2::from(view));
		let center = Vec2::from([0, 1].map(|i| (vv[i] / 2.0 - origin[i]) / k / sv[i].max(1.0)));
		Self { fit: cam.is_fit(), center, scale: k * side(size), exact: (cam.pose(), size, view) }
	}

	/// The pose showing this view in `cam` (Fit: `cam`'s own fit).
	fn pose_in(self, cam: &Camera) -> Pose {
		if self.fit {
			return cam.fit_pose();
		}
		let (size, view) = (cam.size(), cam.view());
		if (self.exact.1, self.exact.2) == (size, view) {
			return self.exact.0;
		}
		let sv = Vec2::from(size);
		let vv = Vec2::from(view);
		let k = self.scale / side(size);
		let origin = Vec2::from([0, 1].map(|i| vv[i] / 2.0 - self.center[i] * sv[i] * k));
		Pose { k, origin }
	}
}

/// One view's membership: the link and what it last saw of it.
#[derive(Debug)]
pub(super) struct Member {
	/// The link.
	link: Link,
	/// The generation last published or adopted.
	seen: u64,
	/// The pose after that (`None` until the view's camera first synced).
	pose: Option<Pose>,
	/// Its Fit flag.
	fit:  bool,
}

impl Member {
	/// Joins `link`.
	pub(super) const fn new(link: Link) -> Self {
		Self { link, seen: 0, pose: None, fit: true }
	}

	/// Whether another view published since this one last synced.
	pub(super) fn behind(&self) -> bool {
		self.link.0.borrow().generation != self.seen
	}

	/// Publishes `cam`'s view when it moved on its own, else adopts a view
	/// published since.
	pub(super) fn sync(&mut self, cam: &mut Camera) {
		let mut shared = self.link.0.borrow_mut();
		let (pose, fit) = (cam.pose(), cam.is_fit());
		let moved = self.pose.is_some_and(|p| p != pose || self.fit != fit);
		// A view joining a link that already has a view takes it.
		let first = self.pose.is_none() && shared.view.is_none();
		if moved || first {
			shared.generation += 1;
			shared.view = Some(View::of(cam));
		} else if let Some(view) = shared.view
			&& shared.generation != self.seen
		{
			let to = view.pose_in(cam);
			if to != pose || view.fit != fit {
				cam.jump(to, view.fit);
			}
		}
		self.seen = shared.generation;
		self.pose = Some(cam.pose());
		self.fit = cam.is_fit();
	}
}

/// Ticks linked `views` to `now` (ms), followers in the leader's frame.
///
/// Views that ticked before a later one published tick again. Returns
/// whether frames are needed (as [`ImageView::tick`]).
pub fn tick(doc: &mut Document, views: &mut [&mut ImageView], now: f64) -> bool {
	tick_by(doc, views, now, |view| Some(&mut **view))
}

/// [`tick`] over the image views `image` finds in `views` (the media
/// viewers' shown pictures).
pub(super) fn tick_by<T>(
	doc: &mut Document,
	views: &mut [T],
	now: f64,
	image: fn(&mut T) -> Option<&mut ImageView>,
) -> bool {
	let mut more = false;
	for view in views.iter_mut() {
		if let Some(view) = image(view) {
			more |= view.tick(doc, now);
		}
	}
	for view in views.iter_mut() {
		if let Some(view) = image(view)
			&& view.link_behind()
		{
			more |= view.tick(doc, now);
		}
	}
	more
}

/// Ticks linked `handles` to `now` (ms), followers in the leader's frame.
///
/// Views that ticked before a later one published tick again. Returns
/// whether frames are needed (as [`ImageHandle::tick`]).
pub fn tick_handles(doc: &mut Document, handles: &[ImageHandle], now: f64) -> bool {
	tick_by_handle(doc, handles, now, |handle| Some(*handle))
}

/// [`tick_handles`] over the image handles `image` finds in `views`.
pub(super) fn tick_by_handle<T>(
	doc: &mut Document,
	views: &[T],
	now: f64,
	image: fn(&T) -> Option<ImageHandle>,
) -> bool {
	let mut more = false;
	for view in views {
		if let Some(handle) = image(view) {
			more |= handle.tick(doc, now);
		}
	}
	for view in views {
		if let Some(handle) = image(view)
			&& handle.get(doc).is_some_and(ImageView::link_behind)
		{
			more |= handle.tick(doc, now);
		}
	}
	more
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A camera on a `size` image in a 400 × 300 view.
	fn camera(size: Size) -> Camera {
		let mut cam = Camera::new(size, 1.0);
		cam.set_view(Size::new(400.0, 300.0));
		cam
	}

	#[test]
	fn the_moved_camera_leads_and_the_other_follows_exactly() {
		let link = Link::new();
		let (mut a, mut b) = (Member::new(link.clone()), Member::new(link));
		let (mut ca, mut cb) = (camera(Size::new(800.0, 600.0)), camera(Size::new(800.0, 600.0)));
		a.sync(&mut ca);
		b.sync(&mut cb);
		assert!(ca.is_fit() && cb.is_fit());

		ca.zoom_to(2.0, Vec2::new(100.0, 50.0), true);
		a.sync(&mut ca);
		assert!(b.behind());
		b.sync(&mut cb);
		assert_eq!(cb.pose(), ca.pose());
		assert!(!cb.is_fit());
		// Quiet frames change nothing.
		let (pa, pb) = (ca.pose(), cb.pose());
		a.sync(&mut ca);
		b.sync(&mut cb);
		assert!(!a.behind() && !b.behind());
		assert_eq!((ca.pose(), cb.pose()), (pa, pb));

		// Leadership passes to whichever moves next; Fit is shared as Fit.
		cb.fit(true);
		b.sync(&mut cb);
		a.sync(&mut ca);
		assert!(ca.is_fit());
		assert_eq!(ca.pose(), ca.fit_pose());
	}

	#[test]
	fn different_sizes_share_the_same_region_at_the_same_size() {
		let link = Link::new();
		let (mut a, mut b) = (Member::new(link.clone()), Member::new(link));
		// The same picture at half and full resolution.
		let (mut ca, mut cb) = (camera(Size::new(400.0, 300.0)), camera(Size::new(800.0, 600.0)));
		a.sync(&mut ca);
		b.sync(&mut cb);
		ca.zoom_to(3.0, Vec2::new(300.0, 100.0), true);
		a.sync(&mut ca);
		b.sync(&mut cb);
		let (ra, rb) = (ca.rect(), cb.rect());
		assert!((ra.x - rb.x).abs() < 1e-3, "{ra:?} vs {rb:?}");
		assert!((ra.y - rb.y).abs() < 1e-3, "{ra:?} vs {rb:?}");
		assert!((ra.w - rb.w).abs() < 1e-3, "{ra:?} vs {rb:?}");
		assert!((ra.h - rb.h).abs() < 1e-3, "{ra:?} vs {rb:?}");
		assert!((cb.zoom() * 2.0 - ca.zoom()).abs() < 1e-4);
	}

	#[test]
	fn a_late_view_takes_the_links_view() {
		let link = Link::new();
		let mut a = Member::new(link.clone());
		let mut ca = camera(Size::new(800.0, 600.0));
		a.sync(&mut ca);
		ca.zoom_to(4.0, Vec2::new(200.0, 150.0), true);
		a.sync(&mut ca);
		// The other side's image arrives later: it adopts, not overrides.
		let (mut b, mut cb) = (Member::new(link), camera(Size::new(800.0, 600.0)));
		b.sync(&mut cb);
		a.sync(&mut ca);
		assert_eq!(cb.pose(), ca.pose());
		assert!((ca.zoom() - 4.0).abs() < 1e-4);
	}
}
