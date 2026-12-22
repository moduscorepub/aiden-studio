//! `screen …` world commands.
//!
//! They open a screen block, drive the focused one's modes and send its host
//! input directly (in display px), waiting for the frames that answer.
//! Headless runs share the synthetic test pattern, never the real screen.

use std::{fmt, str::FromStr, time::Duration};

use aiden_harness::{CommandError, Settle};
use aiden_i18n::tr;
use aiden_screen::{Buttons, Mods, keys::Code, proto::Request};
use aiden_window::grammar::{Arg, Grammar, OnOff};

use super::{Phase, ScreenView, Aiden, focused, input::send, open, paint::Zoom};
use crate::session::{ScreenCodec, ScreenKeys, ScreenQuality};

/// Settle after a command (ms of app time).
const SETTLED_MS: f64 = 300.0;
/// Real time without a new frame after which the host has drawn what it
/// was sent.
const QUIET: Duration = Duration::from_millis(250);
/// Real time after which input the host drew nothing for counts as done.
const UNDRAWN: Duration = Duration::from_secs(2);

/// A `screen` world command: drives screen blocks.
#[derive(Clone, Debug, PartialEq, Grammar)]
pub enum Script {
	/// Opens a screen block beside the focused pane.
	///
	/// Settles once its first frame shows (or sharing failed).
	#[op("screen open")]
	Open,
	/// Shares the host's main display in the focused screen block.
	#[op("screen display main")]
	MainDisplay,
	/// Shares a display by its id in the focused screen block.
	#[op("screen display {id}")]
	Display(String),
	/// Scales the focused screen block's display to fit the block.
	#[op("screen fit")]
	Fit,
	/// Shows the focused screen block's display at its actual size.
	#[op("screen actual")]
	Actual,
	/// Fits the focused screen block's display to the block.
	#[op("screen zoom fit")]
	ZoomFit,
	/// Zooms the focused screen block one step in.
	#[op("screen zoom in")]
	ZoomIn,
	/// Zooms the focused screen block one step out.
	#[op("screen zoom out")]
	ZoomOut,
	/// Zooms the focused screen block to a percentage (100: actual size).
	#[op("screen zoom {percent}")]
	ZoomTo(u32),
	/// Pans the focused screen block's zoomed display to center a display
	/// point (display px).
	#[op("screen pan {x} {y}")]
	Pan(f32, f32),
	/// Shows the focused screen block full screen or puts it back.
	#[op("screen full {on}")]
	Full(OnOff),
	/// Grabs the focused screen block's pointer or lets it go.
	///
	/// Grabbing needs control on and sharing.
	#[op("screen grab {on}")]
	Grab(OnOff),
	/// Asks the focused screen block's host for a custom quality: a codec
	/// (`lossless` or `jpeg`), a JPEG quality (1–100) and a bitrate cap in
	/// kbit/s (0: none).
	#[op("screen quality custom {codec} {jpeg} {kbps}")]
	Custom(CodecArg, u32, u32),
	/// Asks the focused screen block's host for a quality preset: `auto`,
	/// `lossless`, `high`, `balanced` or `low`.
	#[op("screen quality {preset}")]
	Quality(PresetArg),
	/// Sets how shortcuts go to the focused screen block's host: `translate` or
	/// `pressed`.
	#[op("screen keys {mode}")]
	Keys(KeysArg),
	/// Turns playback of the focused screen block's host sound on or off.
	#[op("screen sound {on}")]
	Sound(OnOff),
	/// Turns sending input to the focused screen block's host on or off.
	#[op("screen control {on}")]
	Control(OnOff),
	/// Sends a primary click at a point of the focused screen block's display.
	///
	/// `x` and `y` are display px.
	#[op("screen click {x} {y}")]
	Click(f32, f32),
	/// Sends a key press and release to the focused screen block's host.
	#[op("screen key {key}")]
	Key(HidKey),
	/// Sends text to the focused screen block's host as an input method's
	/// commit.
	#[op("screen type {text}")]
	Type(String),
	/// Waits until the focused screen block's host has drawn the input sent
	/// last.
	#[op("screen wait")]
	Wait,
}

/// A key `screen key` sends: `a`–`z`, `0`–`9`, `enter`, `escape`,
/// `backspace`, `tab`, `space` or an arrow (`left`, `right`, `up`,
/// `down`), with its USB HID usage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HidKey {
	/// Its name.
	name:  String,
	/// Its USB HID usage.
	usage: u16,
}

impl FromStr for HidKey {
	type Err = String;

	fn from_str(name: &str) -> Result<Self, Self::Err> {
		hid(name)
			.map(|usage| Self { name: name.to_owned(), usage })
			.ok_or_else(|| tr!("widgets.screen_world.expected_screen_key").into_owned())
	}
}

impl fmt::Display for HidKey {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.name)
	}
}

impl Arg for HidKey {}

/// A codec `screen quality custom` names: `lossless` or `jpeg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodecArg(ScreenCodec);

impl FromStr for CodecArg {
	type Err = String;

	fn from_str(name: &str) -> Result<Self, Self::Err> {
		match name {
			"lossless" => Ok(Self(ScreenCodec::Lossless)),
			"jpeg" => Ok(Self(ScreenCodec::Jpeg)),
			_ => Err(tr!("widgets.screen_world.expected_codec").into_owned()),
		}
	}
}

impl fmt::Display for CodecArg {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self.0 {
			ScreenCodec::Lossless => "lossless",
			ScreenCodec::Jpeg => "jpeg",
		})
	}
}

impl Arg for CodecArg {}

/// A quality preset `screen quality` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresetArg(ScreenQuality);

/// The presets by name.
const PRESETS: [(&str, ScreenQuality); 5] = [
	("auto", ScreenQuality::Auto),
	("lossless", ScreenQuality::Lossless),
	("high", ScreenQuality::High),
	("balanced", ScreenQuality::Balanced),
	("low", ScreenQuality::Low),
];

impl FromStr for PresetArg {
	type Err = String;

	fn from_str(name: &str) -> Result<Self, Self::Err> {
		PRESETS
			.iter()
			.find(|(n, _)| *n == name)
			.map(|&(_, q)| Self(q))
			.ok_or_else(|| tr!("widgets.screen_world.expected_quality").into_owned())
	}
}

impl fmt::Display for PresetArg {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let name = PRESETS
			.iter()
			.find(|(_, q)| *q == self.0)
			.map_or("auto", |(n, _)| n);
		f.write_str(name)
	}
}

impl Arg for PresetArg {}

/// A keyboard mode `screen keys` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeysArg(ScreenKeys);

impl FromStr for KeysArg {
	type Err = &'static str;

	fn from_str(name: &str) -> Result<Self, Self::Err> {
		match name {
			"translate" => Ok(Self(ScreenKeys::Translate)),
			"pressed" => Ok(Self(ScreenKeys::AsPressed)),
			_ => Err("expected translate or pressed"),
		}
	}
}

impl fmt::Display for KeysArg {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(match self.0 {
			ScreenKeys::Translate => "translate",
			ScreenKeys::AsPressed => "pressed",
		})
	}
}

impl Arg for KeysArg {}

impl Script {
	/// Runs it on the focused screen block (`open`: a new one).
	///
	/// # Errors
	///
	/// When no screen block has focus (all but `open`).
	pub fn run(&self, app: &mut Aiden) -> Result<Settle<Aiden>, CommandError> {
		if *self == Self::Open {
			open(app);
			return Ok(Settle::Until { done: started, then: SETTLED_MS });
		}
		let id = app
			.session
			.focus_id()
			.filter(|_| focused(app))
			.ok_or_else(|| {
				CommandError::Failed(tr!("widgets.screen_world.no_screen_block_has_focus").into_owned())
			})?;
		match self {
			Self::Open | Self::Wait => {},
			Self::MainDisplay => app.session.set_screen_display(id, None),
			Self::Display(display) => app.session.set_screen_display(id, Some(display.clone())),
			Self::Fit => app.session.set_screen_actual(id, false),
			Self::Actual => app.session.set_screen_actual(id, true),
			Self::ZoomFit => super::set_zoom(app, id, Zoom::Fit, None),
			Self::ZoomIn => super::zoom_step(app, id, true),
			Self::ZoomOut => super::zoom_step(app, id, false),
			#[expect(clippy::cast_precision_loss, reason = "a percentage")]
			Self::ZoomTo(percent) => {
				let scale =
					(*percent as f32 / 100.0).clamp(super::paint::MIN_SCALE, super::paint::MAX_SCALE);
				super::set_zoom(app, id, Zoom::Scale(scale), None);
			},
			Self::Pan(x, y) => {
				if let Some(view) = app.stage.registered::<crate::view::screen::ScreenView>(id) {
					let mut scene = view.scene.borrow_mut();
					if scene.zoom != Zoom::Fit {
						scene.center = Some(aiden_math::Vec2::new(*x, *y));
					}
					drop(scene);
					app.ui.mark_paint(view.canvas(&app.ui));
				}
				app.render();
				return Ok(Settle::After(SETTLED_MS));
			},
			Self::Full(on) => {
				super::set_full(app, id, on.on());
				return Ok(Settle::After(SETTLED_MS));
			},
			Self::Grab(on) => {
				if on.on() {
					driven(app, id)?;
				}
				super::grab(app, id, on.on());
				return Ok(Settle::After(SETTLED_MS));
			},
			Self::Custom(codec, jpeg, kbps) => {
				let jpeg = u8::try_from((*jpeg).clamp(1, 100)).unwrap_or(100);
				let bitrate = std::num::NonZeroU32::new(*kbps);
				app.session.set_screen_quality(id, ScreenQuality::Custom {
					codec: codec.0,
					jpeg,
					bitrate,
				});
			},
			Self::Quality(preset) => app.session.set_screen_quality(id, preset.0),
			Self::Keys(mode) => {
				app.session.set_screen_keys(id, mode.0);
				app.render();
				return Ok(Settle::After(SETTLED_MS));
			},
			Self::Sound(on) => {
				app.session.set_screen_sound(id, on.on());
				app.render();
				return Ok(Settle::After(SETTLED_MS));
			},
			Self::Control(control) => {
				app.session.set_screen_control(id, control.on());
				app.render();
				return Ok(Settle::After(SETTLED_MS));
			},
			Self::Click(x, y) => {
				let view = driven(app, id)?;
				let (x, y) = (*x, *y);
				let left = aiden_screen::Button::Left.bit();
				for buttons in [Buttons(0), left, Buttons(0)] {
					send(view, Request::Pointer { x, y, buttons, mods: Mods::NONE });
				}
			},
			Self::Key(key) => {
				let view = driven(app, id)?;
				let code = Code(key.usage);
				for down in [true, false] {
					send(view, Request::Key { code, down, mods: Mods::NONE });
				}
			},
			Self::Type(text) => send(driven(app, id)?, Request::Text(text.clone())),
		}
		if matches!(
			self,
			Self::MainDisplay
				| Self::Display(_)
				| Self::Fit
				| Self::Actual
				| Self::ZoomFit
				| Self::ZoomIn
				| Self::ZoomOut
				| Self::ZoomTo(_)
				| Self::Custom(..)
				| Self::Quality(_)
		) {
			// The host starts over: wait for its next frame.
			if let Some(view) = app
				.stage
				.registered_mut::<crate::view::screen::ScreenView>(id)
			{
				view.held.sent = Some(web_time::Instant::now());
			}
		}
		app.render();
		Ok(Settle::Until { done: drawn, then: SETTLED_MS })
	}
}

/// Screen block `id`'s view while it shares with control on.
fn driven(app: &mut Aiden, id: u64) -> Result<&mut ScreenView, CommandError> {
	let control = super::block_of(app, id).control;
	app.stage
		.registered_mut::<crate::view::screen::ScreenView>(id)
		.filter(|v| v.live(control))
		.ok_or_else(|| {
			CommandError::Failed(
				tr!("widgets.screen_world.the_screen_block_isn_t_sharing_with_control").into_owned(),
			)
		})
}

/// The USB HID usage of key `name`.
fn hid(name: &str) -> Option<u16> {
	if let &[b] = name.as_bytes() {
		return match b {
			b'a'..=b'z' => Some(0x04 + u16::from(b - b'a')),
			b'1'..=b'9' => Some(0x1e + u16::from(b - b'1')),
			b'0' => Some(0x27),
			_ => None,
		};
	}
	Some(match name {
		"enter" => 0x28,
		"escape" => 0x29,
		"backspace" => 0x2a,
		"tab" => 0x2b,
		"space" => 0x2c,
		"right" => 0x4f,
		"left" => 0x50,
		"down" => 0x51,
		"up" => 0x52,
		_ => return None,
	})
}

/// The focused screen block's view.
fn view_of(app: &Aiden) -> Option<&ScreenView> {
	app.stage
		.registered::<crate::view::screen::ScreenView>(app.session.focus_id()?)
}

/// Whether the focused screen block shows its first frame, settled, or
/// failed.
fn started(app: &Aiden) -> bool {
	view_of(app).is_some_and(|v| {
		matches!(v.phase, Phase::Failed(_))
			|| (v.frames > 0 && v.shown_at.is_some_and(|t| t.elapsed() >= QUIET))
	})
}

/// Whether the focused screen block's host has drawn what it was sent last:
/// a frame came after it and none since for [`QUIET`] (or it drew nothing
/// for [`UNDRAWN`]).
fn drawn(app: &Aiden) -> bool {
	view_of(app).is_some_and(|v| {
		let Some(sent) = v.held.sent else {
			return started(app);
		};
		let after = v.shown_at.is_some_and(|t| t > sent && t.elapsed() >= QUIET);
		after || sent.elapsed() >= UNDRAWN || matches!(v.phase, Phase::Failed(_))
	})
}

#[cfg(test)]
mod tests {
	use super::Script;

	#[test]
	fn world_commands_print_back_as_they_parse() {
		for text in [
			"screen open",
			"screen display main",
			"screen display synthetic",
			"screen fit",
			"screen actual",
			"screen zoom fit",
			"screen zoom in",
			"screen zoom out",
			"screen zoom 200",
			"screen pan 640 400",
			"screen full on",
			"screen grab off",
			"screen quality low",
			"screen quality custom jpeg 40 2000",
			"screen quality custom lossless 80 0",
			"screen keys translate",
			"screen keys pressed",
			"screen sound on",
			"screen sound off",
			"screen control off",
			"screen click 120 64.5",
			"screen key enter",
			"screen type hello",
			"screen type \"hello world\"",
			"screen wait",
		] {
			let script: Script = text.parse().expect(text);
			assert_eq!(script.to_string(), text);
		}
		let quoted = "screen type \"!\"".parse::<Script>();
		assert_eq!(quoted, Ok(Script::Type(String::from("!"))));
		assert!("screen key f13".parse::<Script>().is_err(), "only the keys it names");
		assert!("screen quality best".parse::<Script>().is_err(), "only the presets it names");
		assert!("screen quality custom webp 40 0".parse::<Script>().is_err(), "only known codecs");
	}
}
