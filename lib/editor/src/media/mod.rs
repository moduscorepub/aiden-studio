//! Media views: [`ImageView`], the image block's viewer for rasters (PNG,
//! JPEG, GIF, WebP, still or animated) and SVG drawings, and
//! [`ExternalView`] for PDFs, video and audio.
//!
//! The pieces, each its own module:
//!
//! - `camera`: the pose maths — fit, the zoom steps, pinch, pans with a rubber
//!   band, flings and spring flights, pixel readout, mip level and tile
//!   coverage.
//! - `pyramid`: stills. A worker decodes the file, hands over the exact
//!   straight pixels (readout, copy; large ones are released once the view has
//!   been hidden a while and decoded again when needed) and builds a
//!   premultiplied, box-filtered mip pyramid cut into tiles; the view keeps on
//!   the GPU only the level the zoom needs (plus a one-texture cover level to
//!   draw under anything not uploaded yet) and, at the finest level, only the
//!   tiles the viewport covers, premultiplied on the worker on demand, within
//!   an LRU budget.
//! - `anim`: animations. A worker decodes frames ahead into a ring of at most
//!   [`limits::IMAGE_RING`] frames; the view shows each at its delay.
//! - `vector`: SVG. Parsed once on a worker; the stage, bitmap exports and
//!   on-demand pixel readout share the vector source.
//! - `backdrop`: what shows under an image's transparent pixels — black or
//!   white, whichever its content stands out on, else the checkerboard —
//!   measured on the worker that decodes it.
//! - `paint`: the stage's painter — the backdrop, tiles with snapped seams, the
//!   SVG overview and zoom tiles, sampling, the pixel grid.
//! - `link`: [`Link`], views whose cameras move as one (compare mode: the view
//!   being zoomed or panned leads, the others follow in the same frame).
//! - `meta`: the `ⓘ` metadata popover.
//! - `external`: [`ExternalView`], PDFs, video and audio in the platform's web
//!   view (`file:` loads scoped to the file), or the External card where there
//!   is none.
//! - `image`: the view itself: DOM, input, toolbar controls, facts.
//! - `model`: [`ModelView`], 3D models (OBJ, PLY, VRML97/X3D Classic, gzip too)
//!   on an orbiting stage, their MTL materials, inlined scenes and textures
//!   loaded through the host's assets.
//! - `view`: [`MediaView`], the one viewer hosts show a file's media in: it
//!   picks the image, model or external view (or a card) for [`Media`] and
//!   keeps the hidden ones' state.
//!
//! [`limits::IMAGE_RING`]: aiden_code::limits::IMAGE_RING

mod anim;
mod camera;
mod external;
mod image;
pub mod link;
mod meta;
#[cfg(feature = "consumer-media")]
mod model;
#[cfg(not(feature = "consumer-media"))]
mod model_stub;
mod paint;
mod pyramid;
mod vector;
mod view;

pub use camera::STEPS as ZOOM_STEPS;
pub use external::{ExternalHandle, ExternalView};
pub use image::{ImageFacts, ImageHandle, ImageView, Zoom, copy_color, copy_diagram, copy_image};
pub use link::Link;
#[cfg(feature = "consumer-media")]
pub use model::{ModelDetails, ModelFacts, ModelHandle, ModelMaterial, ModelView};
#[cfg(not(feature = "consumer-media"))]
pub use model_stub::{ModelDetails, ModelFacts, ModelHandle, ModelMaterial, ModelView};
pub(crate) use view::Shown;
pub use view::{Media, MediaFacts, MediaHandle, MediaView, tick, tick_handles};
