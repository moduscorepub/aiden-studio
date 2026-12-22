//! The rotate cursor: tldraw's curved double arrow (`ROTATE_CORNER_SVG`),
//! black in a white outline with a soft shadow, on a 32-point square turned
//! about its middle, the hotspot. Registered with the hosts' custom cursors
//! the first time it shows and shown as [`Cursor::Custom`] turned in
//! [`STEP`]s.

use std::sync::LazyLock;

use aiden_ui::{Cursor, CursorId, CursorImage, register_cursor};

/// The angle step (degrees) the cursor turns by: fine enough to follow a
/// rotation smoothly, coarse enough that hosts cache every image they draw.
const STEP: u16 = 5;

/// The arrow at a box's top-left corner, its arc bulging up and left, then
/// the white outline around it (even-odd: the ring between its outer and
/// inner edges).
const SVG: &str = "<path d='M22.4789 9.45728L25.9935 12.9942L22.4789 16.5283V14.1032C18.126 \
                   14.1502 14.6071 17.6737 14.5675 22.0283H17.05L13.513 25.543L9.97889 \
                   22.0283H12.5674C12.6071 16.5691 17.0214 12.1503 22.4789 12.1031L22.4789 \
                   9.45728Z' fill='black'/><path d='M21.4789 7.03223L27.4035 12.9945L21.4789 \
                   18.9521V15.1868C18.4798 15.6549 16.1113 18.0273 15.649 21.0284H19.475L13.5128 \
                   26.953L7.55519 21.0284H11.6189C12.1243 15.8155 16.2679 11.6677 21.4789 \
                   11.1559L21.4789 7.03223ZM22.4789 12.1031C17.0214 12.1503 12.6071 16.5691 \
                   12.5674 22.0284H9.97889L13.513 25.543L17.05 22.0284H14.5675C14.5705 21.6896 \
                   14.5947 21.3558 14.6386 21.0284C15.1157 17.4741 17.9266 14.6592 21.4789 \
                   14.1761C21.8063 14.1316 22.1401 14.1069 22.4789 14.1032V16.5284L25.9935 \
                   12.9942L22.4789 9.45729L22.4789 12.1031Z' fill='white' fill-rule='evenodd'/>";

/// The cursor's id, registered on first use (the open hand where a host
/// cannot draw it).
static ROTATE: LazyLock<CursorId> = LazyLock::new(|| {
	register_cursor(CursorImage {
		svg:      SVG,
		hotspot:  aiden_ui::gfx::Vec2::new(16.0, 16.0),
		size:     32,
		shadow:   true,
		fallback: Cursor::Grab,
	})
});

/// The rotate cursor turned `degrees` clockwise from its top-left-corner
/// pose (a multiple of [`STEP`] below 360).
pub(super) fn at(degrees: u16) -> Cursor {
	Cursor::Custom { id: *ROTATE, angle: degrees }
}

/// The rotate cursor turned `radians` clockwise (screen axes, y down) from
/// its top-left-corner pose, to the nearest [`STEP`].
pub(super) fn turned(radians: f64) -> Cursor {
	let step = f64::from(STEP);
	let degrees = ((radians.to_degrees() / step).round() * step).rem_euclid(360.0);
	// In `0..=360` (NaN saturates to 0), so the cast is exact.
	at(degrees as u16 % 360)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn turns_quantize_to_whole_steps_below_a_turn() {
		let deg = |d: f64| turned(d.to_radians());
		assert_eq!(deg(0.0), at(0));
		assert_eq!(deg(47.4), at(45));
		assert_eq!(deg(47.6), at(50));
		assert_eq!(deg(-90.0), at(270), "counter-clockwise wraps");
		assert_eq!(deg(358.0), at(0), "a full turn is none");
		assert_eq!(deg(720.0 + 95.0), at(95));
		assert_eq!(deg(f64::NAN), at(0));
	}
}
