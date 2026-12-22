//! The browser's WebGPU, as far as this backend calls it.
//!
//! These are bindings of its own rather than `web-sys`' generated ones,
//! which exist only under the `--cfg=web_sys_unstable_apis` rustflag. That
//! flag would have to reach every crate of every wasm32 build (and a
//! `RUSTFLAGS` in the environment silently replaces it); these few dozen
//! imports compile with the crate instead, and they take exactly the
//! arguments the hot calls pass: views into wasm memory, interned strings,
//! plain numbers.
//!
//! Descriptors are [`Dict`]s: plain objects filled through property
//! setters, one import per property, never `Reflect::set`.

use js_sys::{ArrayBuffer, Object, Promise, Uint8Array, Uint32Array};
use wasm_bindgen::prelude::*;

/// `GPUBufferUsage` flags.
pub mod buffer_usage {
	/// `MAP_READ`.
	pub const MAP_READ: u32 = 0x1;
	/// `COPY_SRC`.
	pub const COPY_SRC: u32 = 0x4;
	/// `COPY_DST`.
	pub const COPY_DST: u32 = 0x8;
	/// `INDEX`.
	pub const INDEX: u32 = 0x10;
	/// `VERTEX`.
	pub const VERTEX: u32 = 0x20;
	/// `UNIFORM`.
	pub const UNIFORM: u32 = 0x40;
	/// `STORAGE`.
	pub const STORAGE: u32 = 0x80;
	/// `QUERY_RESOLVE`.
	pub const QUERY_RESOLVE: u32 = 0x200;
}

/// `GPUTextureUsage` flags.
pub mod texture_usage {
	/// `COPY_SRC`.
	pub const COPY_SRC: u32 = 0x1;
	/// `COPY_DST`.
	pub const COPY_DST: u32 = 0x2;
	/// `TEXTURE_BINDING`.
	pub const TEXTURE_BINDING: u32 = 0x4;
	/// `RENDER_ATTACHMENT`.
	pub const RENDER_ATTACHMENT: u32 = 0x10;
}

/// `GPUShaderStage` flags.
pub mod stage {
	/// `VERTEX`.
	pub const VERTEX: u32 = 0x1;
	/// `FRAGMENT`.
	pub const FRAGMENT: u32 = 0x2;
}

/// `GPUMapMode.READ`.
pub const MAP_READ: u32 = 0x1;

#[wasm_bindgen]
extern "C" {
	/// A WebGPU dictionary: a plain object whose members are set one by
	/// one.
	#[wasm_bindgen(extends = Object)]
	#[derive(Clone, Debug)]
	pub type Dict;

	#[wasm_bindgen(method, setter = "label")]
	pub fn set_label(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "size")]
	pub fn set_size(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "size")]
	pub fn set_extent(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "width")]
	pub fn set_width(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "height")]
	pub fn set_height(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "depthOrArrayLayers")]
	pub fn set_depth_or_array_layers(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "x")]
	pub fn set_x(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "y")]
	pub fn set_y(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "z")]
	pub fn set_z(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "format")]
	pub fn set_format(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "mipLevelCount")]
	pub fn set_mip_level_count(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "sampleCount")]
	pub fn set_sample_count(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "dimension")]
	pub fn set_dimension(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "usage")]
	pub fn set_usage(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "baseMipLevel")]
	pub fn set_base_mip_level(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "baseArrayLayer")]
	pub fn set_base_array_layer(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "arrayLayerCount")]
	pub fn set_array_layer_count(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "addressModeU")]
	pub fn set_address_mode_u(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "addressModeV")]
	pub fn set_address_mode_v(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "magFilter")]
	pub fn set_mag_filter(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "minFilter")]
	pub fn set_min_filter(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "mipmapFilter")]
	pub fn set_mipmap_filter(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "maxAnisotropy")]
	pub fn set_max_anisotropy(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "code")]
	pub fn set_code(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "entries")]
	pub fn set_entries(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "binding")]
	pub fn set_binding(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "visibility")]
	pub fn set_visibility(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "buffer")]
	pub fn set_buffer(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "texture")]
	pub fn set_texture(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "sampler")]
	pub fn set_sampler(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "resource")]
	pub fn set_resource(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "type")]
	pub fn set_type(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "hasDynamicOffset")]
	pub fn set_has_dynamic_offset(this: &Dict, value: bool);
	#[wasm_bindgen(method, setter = "minBindingSize")]
	pub fn set_min_binding_size(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "sampleType")]
	pub fn set_sample_type(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "viewDimension")]
	pub fn set_view_dimension(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "bindGroupLayouts")]
	pub fn set_bind_group_layouts(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "layout")]
	pub fn set_layout(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "offset")]
	pub fn set_offset(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "vertex")]
	pub fn set_vertex(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "fragment")]
	pub fn set_fragment(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "primitive")]
	pub fn set_primitive(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "depthAiden")]
	pub fn set_depth_stencil(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "multisample")]
	pub fn set_multisample(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "module")]
	pub fn set_module(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "entryPoint")]
	pub fn set_entry_point(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "buffers")]
	pub fn set_buffers(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "constants")]
	pub fn set_constants(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "targets")]
	pub fn set_targets(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "arrayStride")]
	pub fn set_array_stride(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "stepMode")]
	pub fn set_step_mode(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "attributes")]
	pub fn set_attributes(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "shaderLocation")]
	pub fn set_shader_location(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "topology")]
	pub fn set_topology(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "cullMode")]
	pub fn set_cull_mode(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "frontFace")]
	pub fn set_front_face(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "stripIndexFormat")]
	pub fn set_strip_index_format(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "depthWriteEnabled")]
	pub fn set_depth_write_enabled(this: &Dict, value: bool);
	#[wasm_bindgen(method, setter = "depthCompare")]
	pub fn set_depth_compare(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "count")]
	pub fn set_count(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "alphaToCoverageEnabled")]
	pub fn set_alpha_to_coverage_enabled(this: &Dict, value: bool);
	#[wasm_bindgen(method, setter = "blend")]
	pub fn set_blend(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "writeMask")]
	pub fn set_write_mask(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "color")]
	pub fn set_color(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "alpha")]
	pub fn set_alpha(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "srcFactor")]
	pub fn set_src_factor(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "dstFactor")]
	pub fn set_dst_factor(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "operation")]
	pub fn set_operation(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "colorAttachments")]
	pub fn set_color_attachments(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "depthAidenAttachment")]
	pub fn set_depth_stencil_attachment(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "timestampWrites")]
	pub fn set_timestamp_writes(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "view")]
	pub fn set_view(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "resolveTarget")]
	pub fn set_resolve_target(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "clearValue")]
	pub fn set_clear_value(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "loadOp")]
	pub fn set_load_op(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "storeOp")]
	pub fn set_store_op(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "r")]
	pub fn set_r(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "g")]
	pub fn set_g(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "b")]
	pub fn set_b(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "a")]
	pub fn set_a(this: &Dict, value: f64);
	#[wasm_bindgen(method, setter = "depthClearValue")]
	pub fn set_depth_clear_value(this: &Dict, value: f32);
	#[wasm_bindgen(method, setter = "depthLoadOp")]
	pub fn set_depth_load_op(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "depthStoreOp")]
	pub fn set_depth_store_op(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "querySet")]
	pub fn set_query_set(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "beginningOfPassWriteIndex")]
	pub fn set_beginning_of_pass_write_index(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "beginningOfPassWriteIndex")]
	pub fn unset_beginning_of_pass_write_index(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "endOfPassWriteIndex")]
	pub fn set_end_of_pass_write_index(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "endOfPassWriteIndex")]
	pub fn unset_end_of_pass_write_index(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "mipLevel")]
	pub fn set_mip_level(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "origin")]
	pub fn set_origin(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "bytesPerRow")]
	pub fn set_bytes_per_row(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "rowsPerImage")]
	pub fn set_rows_per_image(this: &Dict, value: u32);
	#[wasm_bindgen(method, setter = "powerPreference")]
	pub fn set_power_preference(this: &Dict, value: &str);
	#[wasm_bindgen(method, setter = "forceFallbackAdapter")]
	pub fn set_force_fallback_adapter(this: &Dict, value: bool);
	#[wasm_bindgen(method, setter = "requiredFeatures")]
	pub fn set_required_features(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "requiredLimits")]
	pub fn set_required_limits(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "device")]
	pub fn set_device(this: &Dict, value: &JsValue);
	#[wasm_bindgen(method, setter = "alphaMode")]
	pub fn set_alpha_mode(this: &Dict, value: &str);

	/// `navigator.gpu`.
	#[derive(Clone, Debug)]
	pub type Gpu;

	#[wasm_bindgen(method, js_name = "requestAdapter")]
	pub fn request_adapter(this: &Gpu, options: &Dict) -> Promise;
	#[wasm_bindgen(method, js_name = "getPreferredCanvasFormat")]
	pub fn preferred_canvas_format(this: &Gpu) -> String;

	/// `GPUAdapter`.
	#[derive(Clone, Debug)]
	pub type GpuAdapter;

	#[wasm_bindgen(method, getter)]
	pub fn features(this: &GpuAdapter) -> GpuFeatures;
	#[wasm_bindgen(method, getter)]
	pub fn limits(this: &GpuAdapter) -> Object;
	#[wasm_bindgen(method, getter)]
	pub fn info(this: &GpuAdapter) -> JsValue;
	#[wasm_bindgen(method, js_name = "requestDevice")]
	pub fn request_device(this: &GpuAdapter, desc: &Dict) -> Promise;

	/// `GPUSupportedFeatures`.
	#[derive(Clone, Debug)]
	pub type GpuFeatures;

	#[wasm_bindgen(method)]
	pub fn has(this: &GpuFeatures, feature: &str) -> bool;

	/// `GPUDevice`.
	#[derive(Clone, Debug)]
	pub type GpuDevice;

	#[wasm_bindgen(method, getter)]
	pub fn queue(this: &GpuDevice) -> GpuQueue;
	#[wasm_bindgen(method, getter)]
	pub fn lost(this: &GpuDevice) -> Promise;
	#[wasm_bindgen(method, getter)]
	pub fn limits(this: &GpuDevice) -> Object;
	#[wasm_bindgen(method, setter = "onuncapturederror")]
	pub fn set_onuncapturederror(this: &GpuDevice, handler: &JsValue);
	#[wasm_bindgen(method)]
	pub fn destroy(this: &GpuDevice);
	#[wasm_bindgen(method, catch, js_name = "createBuffer")]
	pub fn create_buffer(this: &GpuDevice, desc: &Dict) -> Result<GpuBuffer, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createTexture")]
	pub fn create_texture(this: &GpuDevice, desc: &Dict) -> Result<GpuTexture, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createSampler")]
	pub fn create_sampler(this: &GpuDevice, desc: &Dict) -> Result<GpuSampler, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createShaderModule")]
	pub fn create_shader_module(this: &GpuDevice, desc: &Dict) -> Result<GpuShaderModule, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createBindGroupLayout")]
	pub fn create_bind_group_layout(
		this: &GpuDevice,
		desc: &Dict,
	) -> Result<GpuBindGroupLayout, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createPipelineLayout")]
	pub fn create_pipeline_layout(
		this: &GpuDevice,
		desc: &Dict,
	) -> Result<GpuPipelineLayout, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createBindGroup")]
	pub fn create_bind_group(this: &GpuDevice, desc: &Dict) -> Result<GpuBindGroup, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createRenderPipeline")]
	pub fn create_render_pipeline(
		this: &GpuDevice,
		desc: &Dict,
	) -> Result<GpuRenderPipeline, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createCommandEncoder")]
	pub fn create_command_encoder(this: &GpuDevice) -> Result<GpuCommandEncoder, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createQuerySet")]
	pub fn create_query_set(this: &GpuDevice, desc: &Dict) -> Result<GpuQuerySet, JsValue>;

	/// `GPUQueue`.
	#[derive(Clone, Debug)]
	pub type GpuQueue;

	#[wasm_bindgen(method, catch)]
	pub fn submit(this: &GpuQueue, buffers: &js_sys::Array) -> Result<(), JsValue>;
	#[wasm_bindgen(method, catch, js_name = "onSubmittedWorkDone")]
	pub fn on_submitted_work_done(this: &GpuQueue) -> Result<Promise, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "writeBuffer")]
	pub fn write_buffer(
		this: &GpuQueue,
		buffer: &GpuBuffer,
		offset: f64,
		data: &Uint8Array,
		data_offset: f64,
		size: f64,
	) -> Result<(), JsValue>;
	#[wasm_bindgen(method, catch, js_name = "writeTexture")]
	pub fn write_texture(
		this: &GpuQueue,
		destination: &Dict,
		data: &Uint8Array,
		layout: &Dict,
		size: &Dict,
	) -> Result<(), JsValue>;

	/// `GPUBuffer`.
	#[derive(Clone, Debug)]
	pub type GpuBuffer;

	#[wasm_bindgen(method)]
	pub fn destroy(this: &GpuBuffer);
	#[wasm_bindgen(method, js_name = "mapAsync")]
	pub fn map_async(this: &GpuBuffer, mode: u32, offset: f64, size: f64) -> Promise;
	#[wasm_bindgen(method, catch, js_name = "getMappedRange")]
	pub fn get_mapped_range(
		this: &GpuBuffer,
		offset: f64,
		size: f64,
	) -> Result<ArrayBuffer, JsValue>;
	#[wasm_bindgen(method)]
	pub fn unmap(this: &GpuBuffer);

	/// `GPUTexture`.
	#[derive(Clone, Debug)]
	pub type GpuTexture;

	#[wasm_bindgen(method, catch, js_name = "createView")]
	pub fn create_view(this: &GpuTexture) -> Result<GpuTextureView, JsValue>;
	#[wasm_bindgen(method, catch, js_name = "createView")]
	pub fn create_view_with(this: &GpuTexture, desc: &Dict) -> Result<GpuTextureView, JsValue>;
	#[wasm_bindgen(method)]
	pub fn destroy(this: &GpuTexture);
	#[wasm_bindgen(method, getter)]
	pub fn width(this: &GpuTexture) -> u32;
	#[wasm_bindgen(method, getter)]
	pub fn height(this: &GpuTexture) -> u32;

	/// `GPUTextureView`.
	#[derive(Clone, Debug)]
	pub type GpuTextureView;

	/// `GPUSampler`.
	#[derive(Clone, Debug)]
	pub type GpuSampler;

	/// `GPUShaderModule`.
	#[derive(Clone, Debug)]
	pub type GpuShaderModule;

	/// `GPUBindGroupLayout`.
	#[derive(Clone, Debug)]
	pub type GpuBindGroupLayout;

	/// `GPUPipelineLayout`.
	#[derive(Clone, Debug)]
	pub type GpuPipelineLayout;

	/// `GPUBindGroup`.
	#[derive(Clone, Debug)]
	pub type GpuBindGroup;

	/// `GPURenderPipeline`.
	#[derive(Clone, Debug)]
	pub type GpuRenderPipeline;

	/// `GPUQuerySet`.
	#[derive(Clone, Debug)]
	pub type GpuQuerySet;

	#[wasm_bindgen(method)]
	pub fn destroy(this: &GpuQuerySet);

	/// `GPUCommandBuffer`.
	#[derive(Clone, Debug)]
	pub type GpuCommandBuffer;

	/// `GPUCommandEncoder`.
	#[derive(Clone, Debug)]
	pub type GpuCommandEncoder;

	#[wasm_bindgen(method, js_name = "beginRenderPass")]
	pub fn begin_render_pass(this: &GpuCommandEncoder, desc: &Dict) -> GpuRenderPassEncoder;
	#[wasm_bindgen(method, js_name = "copyTextureToTexture")]
	pub fn copy_texture_to_texture(this: &GpuCommandEncoder, src: &Dict, dst: &Dict, size: &Dict);
	#[wasm_bindgen(method, js_name = "copyBufferToBuffer")]
	pub fn copy_buffer_to_buffer(
		this: &GpuCommandEncoder,
		src: &GpuBuffer,
		src_offset: f64,
		dst: &GpuBuffer,
		dst_offset: f64,
		size: f64,
	);
	#[wasm_bindgen(method, js_name = "resolveQuerySet")]
	pub fn resolve_query_set(
		this: &GpuCommandEncoder,
		set: &GpuQuerySet,
		first: u32,
		count: u32,
		dst: &GpuBuffer,
		dst_offset: f64,
	);
	#[wasm_bindgen(method)]
	pub fn finish(this: &GpuCommandEncoder) -> GpuCommandBuffer;

	/// `GPURenderPassEncoder`.
	#[derive(Clone, Debug)]
	pub type GpuRenderPassEncoder;

	#[wasm_bindgen(method, js_name = "setViewport")]
	pub fn set_viewport(
		this: &GpuRenderPassEncoder,
		x: f32,
		y: f32,
		width: f32,
		height: f32,
		min_depth: f32,
		max_depth: f32,
	);
	#[wasm_bindgen(method, js_name = "setScissorRect")]
	pub fn set_scissor_rect(this: &GpuRenderPassEncoder, x: u32, y: u32, width: u32, height: u32);
	#[wasm_bindgen(method, js_name = "setPipeline")]
	pub fn set_pipeline(this: &GpuRenderPassEncoder, pipeline: &GpuRenderPipeline);
	#[wasm_bindgen(method, js_name = "setBindGroup")]
	pub fn set_bind_group(this: &GpuRenderPassEncoder, index: u32, group: &GpuBindGroup);
	#[wasm_bindgen(method, js_name = "setBindGroup")]
	pub fn set_bind_group_with_offsets(
		this: &GpuRenderPassEncoder,
		index: u32,
		group: &GpuBindGroup,
		data: &Uint32Array,
		start: f64,
		length: u32,
	);
	#[wasm_bindgen(method, js_name = "setVertexBuffer")]
	pub fn set_vertex_buffer(
		this: &GpuRenderPassEncoder,
		slot: u32,
		buffer: &GpuBuffer,
		offset: f64,
	);
	#[wasm_bindgen(method, js_name = "setIndexBuffer")]
	pub fn set_index_buffer(
		this: &GpuRenderPassEncoder,
		buffer: &GpuBuffer,
		format: &JsValue,
		offset: f64,
	);
	#[wasm_bindgen(method)]
	pub fn draw(
		this: &GpuRenderPassEncoder,
		vertices: u32,
		instances: u32,
		first_vertex: u32,
		first_instance: u32,
	);
	#[wasm_bindgen(method, js_name = "drawIndexed")]
	pub fn draw_indexed(
		this: &GpuRenderPassEncoder,
		indices: u32,
		instances: u32,
		first_index: u32,
		base_vertex: i32,
		first_instance: u32,
	);
	#[wasm_bindgen(method)]
	pub fn end(this: &GpuRenderPassEncoder);

	/// `GPUCanvasContext`.
	#[derive(Clone, Debug)]
	pub type GpuCanvasContext;

	#[wasm_bindgen(method, catch)]
	pub fn configure(this: &GpuCanvasContext, config: &Dict) -> Result<(), JsValue>;
	#[wasm_bindgen(method)]
	pub fn unconfigure(this: &GpuCanvasContext);
	#[wasm_bindgen(method, catch, js_name = "getCurrentTexture")]
	pub fn get_current_texture(this: &GpuCanvasContext) -> Result<GpuTexture, JsValue>;

	/// `GPUUncapturedErrorEvent`.
	#[derive(Clone, Debug)]
	pub type GpuUncapturedErrorEvent;

	#[wasm_bindgen(method, getter)]
	pub fn error(this: &GpuUncapturedErrorEvent) -> GpuError;

	/// `GPUError`.
	#[derive(Clone, Debug)]
	pub type GpuError;

	#[wasm_bindgen(method, getter)]
	pub fn message(this: &GpuError) -> String;

	/// `GPUOutOfMemoryError`, for telling it from the other errors.
	#[wasm_bindgen(js_name = "GPUOutOfMemoryError")]
	#[derive(Clone, Debug)]
	pub type GpuOutOfMemoryError;

	/// `GPUDeviceLostInfo`.
	#[derive(Clone, Debug)]
	pub type GpuDeviceLostInfo;

	#[wasm_bindgen(method, getter)]
	pub fn reason(this: &GpuDeviceLostInfo) -> String;
	#[wasm_bindgen(method, getter)]
	pub fn message(this: &GpuDeviceLostInfo) -> String;
}

impl Dict {
	/// An empty dictionary.
	pub fn new() -> Self {
		Object::new().unchecked_into()
	}
}

impl Default for Dict {
	fn default() -> Self {
		Self::new()
	}
}
