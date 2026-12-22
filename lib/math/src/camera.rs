//! Camera matrices for right-handed, Y-up world and view spaces.
//!
//! # Example
//! ```
//! use aiden_math::{
//! 	Vec3,
//! 	camera::rh::{proj::directx::perspective, view::look_at_mat4},
//! };
//!
//! let view = look_at_mat4(Vec3::new(0.0, 0.0, 5.0), Vec3::ZERO, Vec3::Y);
//! let clip = perspective(60f32.to_radians(), 16.0 / 9.0, 0.1, 100.0) * view;
//! assert!(clip.is_finite());
//! ```

/// Right-handed conventions: the camera looks down -z.
pub mod rh {
	/// View matrices: world space to view space.
	pub mod view {
		use crate::{Mat4, Vec3};

		/// The view matrix of a camera at `eye` looking at `center`, with
		/// `up` (normalized) above it.
		#[inline]
		pub fn look_at_mat4(eye: Vec3, center: Vec3, up: Vec3) -> Mat4 {
			look_to_mat4(eye, (center - eye).normalize(), up)
		}

		/// The view matrix of a camera at `eye` looking along `dir`
		/// (normalized), with `up` (normalized) above it.
		#[inline]
		pub fn look_to_mat4(eye: Vec3, dir: Vec3, up: Vec3) -> Mat4 {
			debug_assert!(
				dir.is_normalized() && up.is_normalized(),
				"look_to_mat4: expected unit vectors"
			);
			let f = dir;
			let s = f.cross(up).normalize();
			let u = s.cross(f);
			Mat4::from_cols(
				Vec3::new(s.x, u.x, -f.x).extend(0.0),
				Vec3::new(s.y, u.y, -f.y).extend(0.0),
				Vec3::new(s.z, u.z, -f.z).extend(0.0),
				Vec3::new(-eye.dot(s), -eye.dot(u), eye.dot(f)).extend(1.0),
			)
		}
	}

	/// Projection matrices: view space to clip space.
	pub mod proj {
		/// DirectX and WebGPU clip space: NDC z in `0..=1`, y up.
		pub mod directx {
			use crate::{Mat4, Vec4};

			/// A perspective projection with `vertical_fov` in radians.
			#[inline]
			pub fn perspective(vertical_fov: f32, aspect_ratio: f32, near: f32, far: f32) -> Mat4 {
				debug_assert!(
					vertical_fov > 0.0 && vertical_fov < std::f32::consts::PI && aspect_ratio != 0.0,
					"perspective: invalid field of view or aspect ratio",
				);
				debug_assert!(
					near > 0.0 && far > 0.0 && near != far,
					"perspective: invalid depth range"
				);
				let (sin_fov, cos_fov) = (0.5 * vertical_fov).sin_cos();
				let h = cos_fov / sin_fov;
				let z_range_inv = 1.0 / (far - near);
				Mat4::from_cols(
					Vec4::new(h / aspect_ratio, 0.0, 0.0, 0.0),
					Vec4::new(0.0, h, 0.0, 0.0),
					Vec4::new(0.0, 0.0, -far * z_range_inv, -1.0),
					Vec4::new(0.0, 0.0, -near * far * z_range_inv, 0.0),
				)
			}

			/// An orthographic projection of the box `left..right`,
			/// `bottom..top`, `near..far`.
			#[inline]
			pub fn orthographic(
				left: f32,
				right: f32,
				bottom: f32,
				top: f32,
				near: f32,
				far: f32,
			) -> Mat4 {
				debug_assert!(left != right && bottom != top && near != far, "orthographic: empty box");
				let width_inv = 1.0 / (right - left);
				let height_inv = 1.0 / (top - bottom);
				let depth_inv = 1.0 / (far - near);
				Mat4::from_cols(
					Vec4::new(width_inv + width_inv, 0.0, 0.0, 0.0),
					Vec4::new(0.0, height_inv + height_inv, 0.0, 0.0),
					Vec4::new(0.0, 0.0, -depth_inv, 0.0),
					Vec4::new(
						-(left + right) * width_inv,
						-(top + bottom) * height_inv,
						-near * depth_inv,
						1.0,
					),
				)
			}
		}
	}
}
