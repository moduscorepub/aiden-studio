//! Resource loaders hosts install into `aiden-ui` documents.
//!
//! [`FileLoader`] is the [`UrlLoader`] for CSS `url()` images that name local
//! files (paths and `file://` URLs) or are `data:` rasters and SVG with
//! `<text>`: it reads and decodes them on the user worker pool, so painting
//! never waits on disk, decoding or SVG typesetting. SVG text draws with the
//! document's fonts, and the document repaints what used the images once they
//! land.
//!
//! Apps list [`Files`] in `#[app(plugins = [..])]`, which installs one on
//! the app's document; other documents install their own:
//!
//! ```ignore
//! ui.set_url_loader(aiden_ui_loaders::FileLoader::new());
//! ```
//!
//! Headless captures stay deterministic without a synchronous mode: the
//! first loader registers a [`settle`] settler ([`Phase::Scene`]) that waits
//! for the loads requested so far, so a shot draws every image a window
//! draws once its loads land, and windows never block on the disk.

use std::{
	cell::RefCell,
	rc::{Rc, Weak},
	sync::Once,
};

use aiden_encoding::data_url;
use aiden_hash::{HashMap, HashSet};
use aiden_media::{Svg, SvgFonts};
use aiden_ui::{
	Document, ImageLimits, Plugin, UrlLoader, UrlResource, decode_image_url, gfx,
	headless::{self, Phase},
};

/// A finished load: its URL and what it loaded as.
type Done = (String, UrlResource);

/// Loads `url()` images from local files and `data:` rasters on a worker
/// pool ([`aiden_thread::Qos::User`]).
///
/// Text-free `data:` SVG never reaches it (the document decodes those
/// itself). One per document: a finished load is handed to the first
/// document that asks for it again.
pub struct FileLoader {
	/// Loads in flight and finished.
	state:    RefCell<State>,
	/// Given to each worker job.
	#[cfg(native)]
	sender:   flume::Sender<Done>,
	/// Finished loads, drained by [`UrlLoader::poll`] (and by the settler).
	receiver: flume::Receiver<Done>,
}

/// Where the loads of a [`FileLoader`] stand.
#[derive(Default)]
struct State {
	/// URLs a worker is loading.
	loading: HashSet<String>,
	/// Finished loads the document has not taken yet.
	done:    HashMap<String, UrlResource>,
	/// Finished loads not yet reported to the document.
	arrived: Vec<String>,
}

thread_local! {
	/// This thread's loaders, which [`settle_files`] waits on.
	static LOADERS: RefCell<Vec<Weak<FileLoader>>> = const { RefCell::new(Vec::new()) };
}

/// Guards the settler registration ([`register_settler`]).
static SETTLER: Once = Once::new();

/// Registers the settler headless captures wait for loads with, once per
/// process.
fn register_settler() {
	SETTLER.call_once(|| headless::register(Phase::Scene, settle_files));
}

/// [`FileLoader`] as a [`Plugin`] (`#[app(plugins = [..])]`): the app's
/// document loads local `url()` images.
pub struct Files;

impl Plugin for Files {
	fn register() {
		register_settler();
	}

	fn install(doc: &mut Document) {
		doc.set_url_loader(FileLoader::new());
	}
}

impl FileLoader {
	/// A loader for a document of this thread, to install with
	/// `Document::set_url_loader`. The first in the process registers the
	/// settler headless captures wait for loads with.
	pub fn new() -> Rc<Self> {
		register_settler();
		#[cfg_attr(
			wasm,
			expect(unused_variables, reason = "the browser loads in place, with no workers")
		)]
		let (sender, receiver) = flume::unbounded();
		let loader = Rc::new(Self {
			state: RefCell::default(),
			#[cfg(native)]
			sender,
			receiver,
		});
		LOADERS.with_borrow_mut(|loaders| {
			loaders.retain(|loader| loader.strong_count() > 0);
			loaders.push(Rc::downgrade(&loader));
		});
		loader
	}

	/// Files a finished load.
	fn receive(&self, (url, resource): Done) {
		let mut state = self.state.borrow_mut();
		state.loading.remove(&url);
		state.done.insert(url.clone(), resource);
		state.arrived.push(url);
	}

	/// Blocks until every load in flight has landed; whether any landed
	/// (the next build reports it to the document through
	/// [`UrlLoader::poll`]).
	fn settle(&self) -> bool {
		let mut any = false;
		while let Ok(done) = self.receiver.try_recv() {
			self.receive(done);
			any = true;
		}
		while !self.state.borrow().loading.is_empty() {
			// Every job sends once; the loader holds a sender itself.
			let Ok(done) = self.receiver.recv() else {
				break;
			};
			self.receive(done);
			any = true;
		}
		any
	}

	/// Starts loading `url` on the worker pool.
	#[cfg(native)]
	fn spawn(&self, url: &str, limits: ImageLimits, fonts: &SvgFonts) -> UrlResource {
		use std::panic::{AssertUnwindSafe, catch_unwind};

		self.state.borrow_mut().loading.insert(url.to_owned());
		let (url, fonts, sender) = (url.to_owned(), fonts.clone(), self.sender.clone());
		aiden_thread::pool(aiden_thread::Qos::User).spawn(move || {
			let resource = catch_unwind(AssertUnwindSafe(|| load(&url, limits, &fonts)))
				.unwrap_or_else(|_| {
					tracing::warn!(bytes = url.len(), "decoding a CSS image panicked");
					UrlResource::Failed
				});
			if sender.send((url, resource)).is_err() {
				tracing::trace!("a CSS image loaded after its loader was dropped");
			}
		});
		UrlResource::Pending
	}

	/// Loads `url` now: the browser has no worker threads.
	#[cfg(wasm)]
	#[expect(clippy::unused_self, reason = "the native loader's signature")]
	fn spawn(&self, url: &str, limits: ImageLimits, fonts: &SvgFonts) -> UrlResource {
		load(url, limits, fonts)
	}
}

impl UrlLoader for FileLoader {
	fn load(&self, url: &str, limits: ImageLimits, fonts: &SvgFonts) -> UrlResource {
		{
			let mut state = self.state.borrow_mut();
			if let Some(resource) = state.done.remove(url) {
				return resource;
			}
			if state.loading.contains(url) {
				return UrlResource::Pending;
			}
		}
		self.spawn(url, limits, fonts)
	}

	fn poll(&self, loaded: &mut dyn FnMut(&str)) {
		while let Ok(done) = self.receiver.try_recv() {
			self.receive(done);
		}
		let arrived = std::mem::take(&mut self.state.borrow_mut().arrived);
		for url in &arrived {
			loaded(url);
		}
	}
}

/// The settler: waits for every load this thread's loaders have in flight;
/// whether any landed, so the scene builds again to show it.
fn settle_files() -> bool {
	let loaders: Vec<Rc<FileLoader>> =
		LOADERS.with_borrow(|loaders| loaders.iter().filter_map(Weak::upgrade).collect());
	loaders
		.iter()
		.fold(false, |any, loader| loader.settle() | any)
}

/// Reads `url` (a `data:` URL, a `file://` URL or a local path) and decodes
/// it within `limits`: rasters to premultiplied pixels, anything else as SVG
/// (its text drawn with `fonts`).
fn load(url: &str, limits: ImageLimits, fonts: &SvgFonts) -> UrlResource {
	let Some(bytes) = read(url) else {
		return UrlResource::Failed;
	};
	decode(&bytes, limits, fonts)
}

/// The bytes `url` names; `None` (logged) when it cannot be read.
fn read(url: &str) -> Option<Vec<u8>> {
	if data_url::strip_scheme(url).is_some() {
		let bytes = decode_image_url(url);
		if bytes.is_none() {
			tracing::debug!("cannot decode a data: CSS image");
		}
		return bytes;
	}
	let path = url.strip_prefix("file://").unwrap_or(url);
	let _span = tracing::debug_span!("css_image_read", path).entered();
	std::fs::read(path)
		.map_err(|error| tracing::debug!(path, %error, "cannot read CSS image"))
		.ok()
}

/// `bytes` as a raster when `aiden-image` knows the format, else as SVG,
/// typesetting any SVG text with `fonts`.
fn decode(bytes: &[u8], limits: ImageLimits, fonts: &SvgFonts) -> UrlResource {
	let limits = aiden_image::Limits { side: limits.side, pixels: limits.pixels };
	if let Some(format) = aiden_image::Format::sniff(bytes) {
		return match aiden_image::decode(format, bytes, limits) {
			Ok(bitmap) => {
				let bitmap = bitmap.premultiply();
				UrlResource::Bitmap(gfx::ImageData {
					width:  bitmap.width,
					height: bitmap.height,
					format: gfx::ImageFormat::Rgba8Premul,
					bytes:  bytemuck::cast_vec(bitmap.pixels),
				})
			},
			Err(error) => {
				tracing::debug!(bytes = bytes.len(), %error, "cannot decode CSS image");
				UrlResource::Failed
			},
		};
	}
	match Svg::parse(bytes, Some(fonts)) {
		Ok(svg) => UrlResource::Svg(svg),
		Err(error) => {
			tracing::debug!(bytes = bytes.len(), %error, "cannot parse SVG CSS image");
			UrlResource::Failed
		},
	}
}

#[cfg(test)]
mod tests {
	use std::path::{Path, PathBuf};

	use aiden_math::Size;

	use super::*;

	const LIMITS: ImageLimits = ImageLimits { side: 4096, pixels: 16_777_216 };

	/// A scratch directory holding a 16×8 SVG `a.svg` and a 3×2 blue PNG
	/// `b.png`.
	fn files(name: &str) -> PathBuf {
		let dir =
			std::env::temp_dir().join(format!("aiden-ui-loaders-{name}-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		std::fs::write(
			dir.join("a.svg"),
			"<svg xmlns='http://www.w3.org/2000/svg' width='16' height='8'><rect width='16' \
			 height='8' fill='red'/></svg>",
		)
		.unwrap();
		let mut bytes = Vec::new();
		aiden_image::encode_png(3, 2, &[aiden_color::Rgba8::new(0, 0, 255, 255); 6], &mut bytes)
			.unwrap();
		std::fs::write(dir.join("b.png"), bytes).unwrap();
		dir
	}

	fn path(dir: &Path, name: &str) -> String {
		dir.join(name).to_string_lossy().into_owned()
	}

	/// A document's fonts with Excalifont registered.
	fn fonts() -> SvgFonts {
		let mut fonts = aiden_ui::text::FontSystem::new();
		fonts
			.add_face_data(
				"Excalifont",
				include_bytes!("../../theme-rbc/fonts/Excalifont-Regular.ttf").as_slice(),
				(400.0, 400.0),
				false,
			)
			.unwrap();
		SvgFonts::of(&mut fonts)
	}

	#[test]
	fn loads_local_svg_and_raster_files() {
		let dir = files("sync");
		let fonts = SvgFonts::of(&mut aiden_ui::text::FontSystem::new());
		let UrlResource::Svg(drawing) = load(&path(&dir, "a.svg"), LIMITS, &fonts) else {
			panic!("SVG geometry must stay vector");
		};
		assert_eq!(drawing.size(), Size::new(16.0, 8.0));
		let file_url = format!("file://{}", path(&dir, "a.svg"));
		assert!(
			matches!(load(&file_url, LIMITS, &fonts), UrlResource::Svg(_)),
			"file:// URLs read the path"
		);
		let UrlResource::Bitmap(data) = load(&path(&dir, "b.png"), LIMITS, &fonts) else {
			panic!("PNG must retain its raster pixels");
		};
		assert_eq!((data.width, data.height), (3, 2), "a raster's CSS size is its pixel size");
		assert_eq!(data.bytes, [0, 0, 255, 255].repeat(6));
		let tiny = ImageLimits { side: 2, pixels: 4 };
		assert!(
			matches!(load(&path(&dir, "b.png"), tiny, &fonts), UrlResource::Failed),
			"over the limits"
		);
		assert!(matches!(load(&path(&dir, "missing.svg"), LIMITS, &fonts), UrlResource::Failed));
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn svg_text_draws_with_the_documents_fonts() {
		let dir = files("text");
		let markup = "<svg xmlns='http://www.w3.org/2000/svg' width='64' height='16'><text y='12' \
		              font-family='Excalifont' font-size='12'>vB</text></svg>";
		std::fs::write(dir.join("t.svg"), markup).unwrap();
		let UrlResource::Svg(drawing) = load(&path(&dir, "t.svg"), LIMITS, &fonts()) else {
			panic!("an SVG with text must parse");
		};
		assert!(drawing.drawing().shapes() > 0, "the text is drawn: its glyphs are shapes");
		let url = format!("DaTa:IMAGE/SVG+XML;charset=utf-8,{markup}");
		let UrlResource::Svg(drawing) = load(&url, LIMITS, &fonts()) else {
			panic!("the loader must recognize an uppercase data URL scheme");
		};
		assert!(drawing.drawing().shapes() > 0);
		let fontless =
			aiden_svg::Tree::from_data(markup.as_bytes(), &aiden_svg::Options::default()).unwrap();
		assert!(fontless.root().children.is_empty(), "no fonts, no glyphs");
		std::fs::remove_dir_all(dir).unwrap();
	}

	#[test]
	fn a_pending_load_lands_through_poll_and_the_settler() {
		let dir = files("async");
		let loader = FileLoader::new();
		let url = path(&dir, "b.png");
		let fonts = SvgFonts::of(&mut aiden_ui::text::FontSystem::new());
		assert!(matches!(loader.load(&url, LIMITS, &fonts), UrlResource::Pending));
		assert!(matches!(loader.load(&url, LIMITS, &fonts), UrlResource::Pending), "one job per URL");
		assert!(settle_files(), "the settler waits for the load");
		let mut reported = Vec::new();
		loader.poll(&mut |url| reported.push(url.to_owned()));
		assert_eq!(reported, std::slice::from_ref(&url));
		assert!(matches!(loader.load(&url, LIMITS, &fonts), UrlResource::Bitmap(_)));
		assert!(!settle_files(), "nothing left to wait for");
		std::fs::remove_dir_all(dir).unwrap();
	}
}
