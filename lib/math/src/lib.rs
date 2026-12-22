//! Aiden's geometry vocabulary, defined once: vectors ([`Vec2`], [`Vec3`],
//! [`Vec4`]), matrices ([`Mat2`], [`Mat3`], [`Mat4`]), quaternions
//! ([`Quat`]), 2D affine transforms ([`Affine2`]), and the [`Size`], [`Rect`],
//! per-side [`Insets`] and per-corner [`Corners`] the host, renderer and
//! document share; a position is a [`Vec2`].
//! Each comes in `f32` and, `D`-prefixed, in `f64` ([`DVec2`], [`DMat4`],
//! [`DRect`], …).
//!
//! # SIMD
//!
//! Values are plain `#[repr(C)]` structs with named fields (`v.x`, struct
//! literals, patterns), laid out like the arrays they replace: `Vec3` is 12
//! bytes, `DVec2` 16. Every operation loads its operands into
//! [`std::simd`] lanes, computes there and stores back, so chained math stays
//! in vector registers (NEON on Arm, SSE2 on x86, simd128 on wasm) while
//! values keep the layout GPU buffers and file formats expect. Comparisons
//! reduce as masks in those registers, and rounding is an instruction or a
//! few lane ops on every target, never a libm call per lane (`round`).
//!
//! Every float type is [`bytemuck::Pod`] and converts to and from its array
//! form (`[f32; 2]` for `Vec2`, `[f32; 16]` and `[[f32; 4]; 4]` for `Mat4`,
//! `[x, y, w, h]` for `Rect`) by value, by reference and as a zero-copy view
//! (`AsRef`/`AsMut`, `<&Vec2>::from(&[f32; 2])`), so GPU structs, vertex
//! buffers and wire formats hold these types directly.
//!
//! The API follows glam's names and semantics, which this crate replaced;
//! results match it bit for bit where its formula is scalar, and its NEON
//! results where it vectorizes.
//!
//! # Example
//! ```
//! use aiden_math::{Affine2, Rect, Vec2};
//!
//! let t = Affine2::from_scale_angle_translation(Vec2::splat(2.0), 0.0, Vec2::new(10.0, 0.0));
//! let r = Rect::new(0.0, 0.0, 4.0, 3.0).transform(&t);
//! assert_eq!(r, Rect::new(10.0, 0.0, 8.0, 6.0));
//! ```

#![feature(portable_simd)]

mod affine2;
mod bvec;
pub mod camera;
mod conv;
mod corners;
mod finite;
mod float;
mod insets;
mod mat;
mod mat2;
mod mat3;
mod mat4;
mod quat;
mod rect;
mod round;
#[cfg(feature = "serde")]
mod serde;
mod vec;
mod vec2;
mod vec3;
mod vec4;

pub use affine2::{Affine2, DAffine2};
pub use bvec::{BVec2, BVec3, BVec4};
pub use corners::{Corners, DCorners};
pub use finite::{FiniteF32, NotFinite};
pub use insets::{DInsets, Insets};
pub use mat2::{DMat2, Mat2};
pub use mat3::{DMat3, Mat3};
pub use mat4::{DMat4, Mat4};
pub use quat::{DQuat, Quat};
pub use rect::{DRect, DSize, Rect, Size};
pub use vec2::{DVec2, Vec2};
pub use vec3::{DVec3, Vec3};
pub use vec4::{DVec4, Vec4};

/// Shorthand for [`Vec2::new`].
#[inline(always)]
pub const fn vec2(x: f32, y: f32) -> Vec2 {
	Vec2::new(x, y)
}

/// Shorthand for [`Vec3::new`].
#[inline(always)]
pub const fn vec3(x: f32, y: f32, z: f32) -> Vec3 {
	Vec3::new(x, y, z)
}

/// Shorthand for [`Vec4::new`].
#[inline(always)]
pub const fn vec4(x: f32, y: f32, z: f32, w: f32) -> Vec4 {
	Vec4::new(x, y, z, w)
}

/// Shorthand for [`DVec2::new`].
#[inline(always)]
pub const fn dvec2(x: f64, y: f64) -> DVec2 {
	DVec2::new(x, y)
}

/// Shorthand for [`DVec3::new`].
#[inline(always)]
pub const fn dvec3(x: f64, y: f64, z: f64) -> DVec3 {
	DVec3::new(x, y, z)
}

/// Shorthand for [`DVec4::new`].
#[inline(always)]
pub const fn dvec4(x: f64, y: f64, z: f64, w: f64) -> DVec4 {
	DVec4::new(x, y, z, w)
}
