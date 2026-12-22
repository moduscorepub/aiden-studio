//! Live smoke test for macOS multi-window hosting (a card plus popup): a
//! frameless, floating 340x640 "card" over the Sidebar vibrancy material
//! opens a hidden 680x700 "popup" over the HUD material from its `attached`
//! and shows it inactive beside the card: to the right with a 10 pt gap, or
//! to the left when that would leave the work area; re-placed whenever the
//! card moves. Both render translucent shapes over a transparent clear so the
//! vibrancy shows through. The popup's material grows like a droplet from a
//! small rounded rect to the full window (`Host::set_material_clip`, driven
//! by frames over 600 ms) before the clip is removed; clicking the popup
//! replays it. Drag the card to move it; keys are logged.
//!
//! `cargo run -p aiden-platform --example windows [card-x card-y]` (screen
//! points, top-left origin; the card is centered without them).

#[cfg(target_os = "macos")]
fn main() {
	mac::main();
}

#[cfg(not(target_os = "macos"))]
fn main() {
	eprintln!("the windows example needs macOS");
}

#[cfg(target_os = "macos")]
mod mac {
	use std::rc::Rc;

	use aiden_color::{Rgb8, Rgba};
	use aiden_gfx::{
		GlyphImage, GlyphKey, GlyphSource, Gpu, Paint, Radii, Renderer, Scene, Surface,
	};
	use aiden_platform::{
		App, Chrome, Event, FrameTime, Host, Level, Material, Rect, Size, Vec2, Window, WindowOptions,
	};

	/// Card size in points.
	const CARD: Size = Size::new(340.0, 640.0);
	/// Popup size in points.
	const POPUP: Size = Size::new(680.0, 700.0);
	/// Gap between the card and the popup.
	const GAP: f32 = 10.0;
	/// Duration of the popup's droplet in seconds.
	const DROPLET: f64 = 0.6;
	/// Side of the droplet's starting square in points.
	const DROPLET_START: f32 = 48.0;
	/// Corner radius of the grown droplet in points.
	const DROPLET_RADIUS: f32 = 12.0;

	/// The demo draws no text.
	struct NoGlyphs;

	impl GlyphSource for NoGlyphs {
		fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
			None
		}
	}

	/// Which of the two windows a [`Pane`] drives.
	enum Role {
		/// The card, owning the popup's handle.
		Card { popup: Option<Window> },
		/// The popup and its droplet.
		Popup(Droplet),
	}

	/// The popup's material clip animation.
	#[derive(Clone, Copy)]
	enum Droplet {
		/// Starts on the next frame.
		Pending,
		/// Growing since this host time, currently clipped to this rounded
		/// rect.
		Growing(f64, Rect, f64),
		/// Grown; the clip is removed.
		Done,
	}

	/// The droplet clip `t` (0 to 1, eased out) of the way from a small square
	/// at the center of `size` to all of it.
	fn droplet(size: Size, t: f64) -> (Rect, f64) {
		let t = (1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)) as f32;
		let w = DROPLET_START + (size.w - DROPLET_START) * t;
		let h = DROPLET_START + (size.h - DROPLET_START) * t;
		let rect = Rect::from_center_size(Vec2::from(size) * 0.5, Size::new(w, h));
		(rect, f64::from(DROPLET_START / 2.0 + (DROPLET_RADIUS - DROPLET_START / 2.0) * t))
	}

	/// One window's renderer and swapchain.
	struct Pane {
		/// Card or popup.
		role:     Role,
		/// Device shared by both windows.
		gpu:      Rc<Gpu>,
		/// This window's renderer.
		renderer: Renderer,
		/// Non-opaque swapchain on the window's layer.
		surface:  Option<Surface>,
		/// View size in points.
		size:     Size,
		/// Backing scale.
		scale:    f64,
	}

	impl Pane {
		fn new(role: Role, gpu: Rc<Gpu>) -> Self {
			let renderer = Renderer::new(&gpu);
			Self { role, gpu, renderer, surface: None, size: Size::default(), scale: 1.0 }
		}

		/// Rounded translucent panels over a transparent background; a
		/// growing droplet only tints its clip.
		fn scene(&self) -> Scene {
			let Size { w, h } = self.size;
			let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
			let tint = match self.role {
				Role::Card { .. } => Rgba::from(Rgb8::new(40, 90, 220)).with_alpha(0.35),
				Role::Popup(Droplet::Growing(_, rect, radius)) => {
					scene.fill(
						rect,
						Radii::all(radius as f32),
						&Paint::Solid(Rgba::from(Rgb8::new(220, 70, 40)).with_alpha(0.2)),
					);
					return scene;
				},
				Role::Popup(_) => Rgba::from(Rgb8::new(220, 70, 40)).with_alpha(0.35),
			};
			scene.fill(
				aiden_gfx::Rect::new(16.0, 16.0, w - 32.0, 120.0),
				Radii::all(12.0),
				&Paint::Solid(tint),
			);
			scene.fill(
				aiden_gfx::Rect::new(16.0, 152.0, w - 32.0, h - 168.0),
				Radii::all(12.0),
				&Paint::Solid(Rgba::from(Rgb8::new(255, 255, 255)).with_alpha(0.18)),
			);
			scene.fill(
				aiden_gfx::Rect::new(32.0, 176.0, (w - 64.0) * 0.6, 14.0),
				Radii::all(7.0),
				&Paint::Solid(Rgba::from(Rgb8::new(24, 26, 44)).with_alpha(0.9)),
			);
			scene
		}
	}

	/// The popup frame beside `card`: right of it with a gap, or left when
	/// that would leave `area`; y clamped into `area`.
	fn beside(card: Rect, area: Rect) -> Rect {
		let mut x = card.right() + GAP;
		if x + POPUP.w > area.right() {
			x = card.x - GAP - POPUP.w;
		}
		let bottom = (area.bottom() - POPUP.h).max(area.y);
		let y = card.y.clamp(area.y, bottom);
		Rect::from_origin_size(Vec2::new(x, y), POPUP)
	}

	/// Places `popup` beside the card window.
	fn place(card: &Window, popup: &Window) {
		let frame = beside(card.frame(), card.work_area());
		eprintln!("card {:?} -> popup {frame:?}", card.frame());
		popup.set_frame(frame);
	}

	impl App for Pane {
		fn attached(&mut self, host: &mut Host) {
			// SAFETY: the layer lives as long as the view, which outlives the
			// app (it is dropped when the window closes).
			let mut surface =
				unsafe { Surface::from_metal_layer(&self.gpu, host.metal_layer()) }.expect("surface");
			assert!(surface.set_opaque(&self.gpu, false), "no transparent alpha mode");
			self.surface = Some(surface);
			eprintln!(
				"attached: {:?} inset {} visible {}",
				host.window(),
				host.traffic_lights_inset(),
				host.window().is_visible()
			);
			if let Role::Card { popup } = &mut self.role {
				let options = WindowOptions {
					title: String::from("Example popup"),
					size: POPUP,
					min_size: POPUP,
					chrome: Chrome::None,
					material: Some(Material::Hud),
					level: Level::Floating,
					visible: false,
					..WindowOptions::default()
				};
				let window = host.open_window(
					options,
					Self::new(Role::Popup(Droplet::Pending), Rc::clone(&self.gpu)),
				);
				place(&host.window(), &window);
				window.show_attached(&host.window());
				*popup = Some(window);
			}
		}

		fn resized(&mut self, _host: &mut Host, size: Size, scale: f64) {
			self.size = size;
			self.scale = scale;
			if let Some(surface) = &mut self.surface {
				surface.configure(
					&self.gpu,
					(f64::from(size.w) * scale).round() as u32,
					(f64::from(size.h) * scale).round() as u32,
				);
			}
		}

		fn frame(&mut self, host: &mut Host, time: FrameTime) {
			if let Role::Popup(state) = &mut self.role {
				let start = match *state {
					Droplet::Pending => Some(time.now),
					Droplet::Growing(start, ..) => Some(start),
					Droplet::Done => None,
				};
				if let Some(start) = start {
					let t = (time.now - start) / DROPLET;
					if t >= 1.0 {
						host.set_material_clip(None);
						*state = Droplet::Done;
					} else {
						let (rect, radius) = droplet(self.size, t);
						host.set_material_clip(Some((rect, radius)));
						*state = Droplet::Growing(start, rect, radius);
						host.request_frame();
					}
				}
			}
			let scene = self.scene();
			if let Some(surface) = &mut self.surface {
				surface.set_presentation_mode(aiden_gfx::PresentationMode::for_resize(
					host.live_resizing(),
				));
				if self.renderer.draw(
					&self.gpu,
					surface,
					&scene,
					&mut NoGlyphs,
					self.scale as f32,
					Rgba::TRANSPARENT,
				) {
					self.renderer.present(&self.gpu, surface);
				}
			}
		}

		fn event(&mut self, host: &mut Host, event: Event) -> bool {
			let name = match self.role {
				Role::Card { .. } => "card",
				Role::Popup(_) => "popup",
			};
			match event {
				Event::PointerMove { .. } => return false,
				Event::PointerDown { .. } => {
					if let Role::Popup(state) = &mut self.role {
						*state = Droplet::Pending;
						host.request_frame();
					}
					host.begin_window_drag();
				},
				Event::WindowMoved => {
					if let Role::Card { popup: Some(popup) } = &self.role {
						place(&host.window(), popup);
					}
				},
				_ => {},
			}
			eprintln!("{name}: {event:?}");
			false
		}
	}

	pub fn main() {
		aiden_platform::set_app_identity(aiden_platform::AppIdentity {
			id:     String::from("com.example.platform-windows"),
			name:   String::from("Windows"),
			icon:   None,
			bundle: aiden_platform::BundleConfig::DEFAULT,
		});
		let mut args = std::env::args().skip(1).map(|arg| arg.parse::<f32>());
		let position = match (args.next(), args.next()) {
			(Some(Ok(x)), Some(Ok(y))) => Some(Vec2::new(x, y)),
			_ => None,
		};
		let gpu = Rc::new(Gpu::new().expect("gpu"));
		let options = WindowOptions {
			title: String::from("Example"),
			size: CARD,
			min_size: CARD,
			chrome: Chrome::None,
			resizable: false,
			material: Some(Material::Sidebar),
			level: Level::Floating,
			position,
			..WindowOptions::default()
		};
		aiden_platform::run(options, Pane::new(Role::Card { popup: None }, gpu));
	}
}
