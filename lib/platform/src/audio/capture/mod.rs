//! Records the system's playback rather than a microphone input.

use std::path::Path;

use super::AudioError;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;

/// What a [`SystemCapture`] hands its callback.
pub enum Captured<'a> {
	/// Recorded sound at [`SystemCapture::RATE`] Hz, with
	/// [`SystemCapture::CHANNELS`] interleaved channels and a whole number of
	/// frames.
	Samples(&'a [f32]),
	/// Recording stopped for good; nothing follows.
	Failed(AudioError),
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
type Deliver = Box<dyn FnMut(Captured<'_>) + Send>;

/// Records system sound until dropped. Supported on macOS 13+, Windows and
/// Linux with `PulseAudio` or `PipeWire`'s `PulseAudio` service.
pub struct SystemCapture {
	#[cfg(target_os = "macos")]
	_backend: mac::AudioCapture,
	#[cfg(windows)]
	_backend: win::Recording,
	#[cfg(target_os = "linux")]
	_backend: linux::Monitor,
	#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
	_backend: std::convert::Infallible,
}

impl SystemCapture {
	/// Number of interleaved channels (stereo).
	pub const CHANNELS: u16 = 2;
	/// Sample rate in Hz.
	pub const RATE: u32 = 48_000;

	/// Whether this machine can record what it plays.
	#[cfg_attr(
		not(any(target_os = "macos", target_os = "linux")),
		expect(clippy::missing_const_for_fn, reason = "macOS and Linux probe for a capture backend")
	)]
	pub fn available() -> bool {
		#[cfg(target_os = "macos")]
		{
			mac::available()
		}
		#[cfg(windows)]
		{
			win::available()
		}
		#[cfg(target_os = "linux")]
		{
			linux::available()
		}
		#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
		{
			false
		}
	}

	/// Starts recording and calls `deliver` on the capture's thread. Drop the
	/// capture from outside that callback. macOS excludes apps with this
	/// process's bundle identifier.
	///
	/// On Linux, `runtime_dir` is the graphical session's `XDG_RUNTIME_DIR`
	/// (or `None` for this process's default sound server); ignored elsewhere.
	pub fn start(
		runtime_dir: Option<&Path>,
		deliver: Box<dyn FnMut(Captured<'_>) + Send>,
	) -> Result<Self, AudioError> {
		#[cfg(not(target_os = "linux"))]
		let _ = runtime_dir;
		#[cfg(target_os = "macos")]
		{
			mac::open(deliver).map(|backend| Self { _backend: backend })
		}
		#[cfg(windows)]
		{
			win::open(deliver).map(|backend| Self { _backend: backend })
		}
		#[cfg(target_os = "linux")]
		{
			linux::open(runtime_dir, deliver).map(|backend| Self { _backend: backend })
		}
		#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
		{
			drop(deliver);
			Err(AudioError::Unsupported(String::new()))
		}
	}
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn start_failure(error: &(impl std::fmt::Display + ?Sized)) -> AudioError {
	AudioError::Failed(aiden_i18n::tr!("audio.start", error = aiden_i18n::Arg::display(&error)))
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
fn capture_stopped(error: &(impl std::fmt::Display + ?Sized)) -> AudioError {
	AudioError::Failed(aiden_i18n::tr!(
		"audio.stopped",
		error = aiden_i18n::Arg::display(&error)
	))
}

#[cfg(any(target_os = "linux", windows))]
fn no_device() -> AudioError {
	AudioError::NoDevice(aiden_i18n::tr!("audio.no_device").into_owned())
}
