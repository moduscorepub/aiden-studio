//! Every case, one module per shader agent (`smoke` checks the harness).

mod fx_blur;
mod fx_dissolve;
mod fx_field;
mod fx_flux;
mod fx_perimeter;
mod fx_ripple;
mod fx_warp;
mod gfx_common;
mod gfx_composite;
mod gfx_filter;
mod gfx_filter_spatial;
mod gfx_glass;
mod gfx_prim;
mod gfx_shape;
mod gfx_turbulence;
mod model_background;
mod model_model;
mod smoke;
mod aiden_monochrome;
mod aiden_power_off;

use crate::harness::Case;

/// Every case, in module order.
pub fn all() -> Vec<Case> {
	[
		fx_blur::cases(),
		fx_dissolve::cases(),
		fx_field::cases(),
		fx_flux::cases(),
		fx_perimeter::cases(),
		fx_ripple::cases(),
		fx_warp::cases(),
		gfx_common::cases(),
		gfx_composite::cases(),
		gfx_filter::cases(),
		gfx_filter_spatial::cases(),
		gfx_glass::cases(),
		gfx_prim::cases(),
		gfx_shape::cases(),
		gfx_turbulence::cases(),
		model_background::cases(),
		model_model::cases(),
		smoke::cases(),
		aiden_monochrome::cases(),
		aiden_power_off::cases(),
	]
	.into_iter()
	.flatten()
	.collect()
}
