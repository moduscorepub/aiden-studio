//! The driver's pipeline cache kept between launches, in the shared store
//! ([`crate::gpu::cache`]): a launch hands the driver what the last one
//! compiled, so its pipelines come out of the cache instead of the shader
//! compiler.
//!
//! The entry is keyed by what decides whether the driver takes it back (the
//! device, the driver's version and its cache UUID) and is checked against
//! the device's own `VkPipelineCacheHeaderVersionOne` before the driver
//! sees it ([`fits`]). It is written off the frame path ([`Saver::tick`])
//! once the pipelines built since the last write stayed as many for
//! [`STABLE_SUBMITS`] submissions, which a launch reaches shortly after its
//! setup and after each later burst (effects, custom kinds), and as the
//! device drops; never when the driver's data is what was kept. A launch
//! that shows a frame and idles submits too few frames for that: the thread
//! that warmed the device writes it once building stops ([`Saver::settle`]).
//!
//! Drivers that keep nothing write nothing: lavapipe (software Vulkan)
//! answers 20 bytes, less than a header, as it compiles every pipeline
//! anew, so it has no entry and every launch builds cold ([`Judged::Empty`]).

use std::{
	sync::{
		Arc,
		atomic::{AtomicBool, AtomicU64, Ordering},
	},
	time::Duration,
};

use ash::vk;
use parking_lot::Mutex;

use super::device::Core;
use crate::gpu::cache::{self, Key};

/// Most bytes kept. The renderer's pipelines (a few dozen to a couple of
/// hundred, plus effects) cache in a few megabytes on desktop drivers; a
/// driver whose data grows past this keeps nothing rather than a store that
/// grows with every pipeline any launch ever built.
pub const MAX_BYTES: usize = 32 << 20;

/// Submissions the count of pipelines built must stay the same for before
/// the cache is written: about a second of frames, after setup's burst.
pub const STABLE_SUBMITS: u32 = 60;

/// How long no pipeline is built before [`Saver::settle`] writes the cache.
const SETTLED: Duration = Duration::from_millis(250);

/// Most waits of [`SETTLED`] [`Saver::settle`] takes for building to stop.
const SETTLE_WAITS: u32 = 20;

/// Bytes of `VkPipelineCacheHeaderVersionOne`.
const HEADER_BYTES: u32 = 32;

/// What decides whether a device's driver takes a pipeline cache back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
	/// `vendorID`.
	pub vendor: u32,
	/// `deviceID`.
	pub device: u32,
	/// `driverVersion`.
	pub driver: u32,
	/// `pipelineCacheUUID`.
	pub uuid:   [u8; vk::UUID_SIZE],
}

impl Identity {
	/// The identity of a device of `properties`.
	pub const fn of(properties: &vk::PhysicalDeviceProperties) -> Self {
		Self {
			vendor: properties.vendor_id,
			device: properties.device_id,
			driver: properties.driver_version,
			uuid:   properties.pipeline_cache_uuid,
		}
	}

	/// Its entry in the store.
	fn key(self) -> Key {
		Key::new("vkpc", &(self, vk::PipelineCacheHeaderVersion::ONE.as_raw()))
	}
}

/// What a blob of pipeline cache data is to a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judged {
	/// Data the device wrote, as far as its header tells: a version-one
	/// header (sizes and fields read least significant byte first, as the
	/// specification writes them) naming the device's vendor, device and
	/// cache UUID, no longer than the data, and the data no larger than
	/// [`MAX_BYTES`].
	Fits,
	/// Shorter than a version-one header: what a driver that keeps nothing
	/// answers (lavapipe's 20 bytes), or a file cut short.
	Empty,
	/// A header of another version or device, or data past the cap.
	Foreign,
}

/// What `blob` is to `identity`'s device.
pub fn judge(blob: &[u8], identity: &Identity) -> Judged {
	let word = |at: usize| {
		blob
			.get(at..at + 4)
			.and_then(|bytes| bytes.try_into().ok())
			.map(u32::from_le_bytes)
	};
	if blob.len() < HEADER_BYTES as usize {
		return Judged::Empty;
	}
	let (Some(size), Some(version), Some(vendor), Some(device)) =
		(word(0), word(4), word(8), word(12))
	else {
		return Judged::Empty;
	};
	let fits = size >= HEADER_BYTES
		&& size as usize <= blob.len()
		&& blob.len() <= MAX_BYTES
		&& version == vk::PipelineCacheHeaderVersion::ONE.as_raw() as u32
		&& vendor == identity.vendor
		&& device == identity.device
		&& blob.get(16..32) == Some(&identity.uuid[..]);
	if fits { Judged::Fits } else { Judged::Foreign }
}

/// Whether `blob` is pipeline cache data `identity`'s device wrote
/// ([`Judged::Fits`]): the only data handed to the driver.
pub fn fits(blob: &[u8], identity: &Identity) -> bool {
	judge(blob, identity) == Judged::Fits
}

/// A hash of pipeline cache data, to tell whether it changed.
fn digest(data: &[u8]) -> u64 {
	aiden_hash::hash(data)
}

/// What a device's [`Saver`] last saw and kept.
#[derive(Debug, Default)]
struct State {
	/// Pipelines built at the last tick.
	seen:   u64,
	/// Ticks since that count changed.
	stable: u32,
	/// Pipelines built as the last write was decided.
	saved:  u64,
	/// The data kept or loaded last.
	digest: Option<u64>,
	/// The build time was logged for this count.
	logged: u64,
}

/// Loads a device's pipeline cache from the store and writes it back.
#[derive(Debug)]
pub struct Saver {
	identity: Identity,
	/// Pipelines built so far.
	built:    AtomicU64,
	/// Nanoseconds the driver spent building them, summed across the
	/// threads that built them at once: CPU time, not wall time.
	nanos:    AtomicU64,
	/// A write runs.
	saving:   AtomicBool,
	/// Bytes the launch started from (0: none).
	loaded:   usize,
	state:    Mutex<State>,
	/// Held through a write ([`Self::save`]): the submissions' background
	/// writes ([`Self::tick`]) and the settled or final ones ([`Self::flush`])
	/// take turns.
	writer:   Mutex<()>,
}

impl Saver {
	/// The kept pipeline cache of `identity`'s device, when the app named a
	/// folder and the entry fits the device, with the saver that writes it
	/// back.
	pub fn load(identity: Identity) -> (Self, Option<Vec<u8>>) {
		let blob = cache::dir().and_then(|dir| {
			let _span = tracing::debug_span!("vulkan_pipeline_cache_load").entered();
			let key = identity.key();
			let Some(blob) = key.load(dir) else {
				tracing::debug!("no vulkan pipeline cache kept for this driver");
				return None;
			};
			if !fits(&blob, &identity) {
				tracing::warn!(
					path = %key.path(dir).display(),
					bytes = blob.len(),
					"vulkan pipeline cache entry does not fit the device"
				);
				return None;
			}
			Some(blob)
		});
		let loaded = blob.as_ref().map_or(0, Vec::len);
		let state = State { digest: blob.as_deref().map(digest), ..State::default() };
		let saver = Self {
			identity,
			built: AtomicU64::new(0),
			nanos: AtomicU64::new(0),
			saving: AtomicBool::new(false),
			loaded,
			state: Mutex::new(state),
			writer: Mutex::new(()),
		};
		(saver, blob)
	}

	/// The launch starts from no data after all: the driver refused it.
	pub fn refused(&mut self) {
		self.loaded = 0;
		self.state.get_mut().digest = None;
	}

	/// Counts a pipeline the driver built in `took`.
	pub fn built(&self, took: Duration) {
		self.built.fetch_add(1, Ordering::Relaxed);
		self
			.nanos
			.fetch_add(took.as_nanos().try_into().unwrap_or(u64::MAX), Ordering::Relaxed);
	}

	/// After a frame's submission: once the pipelines built stayed as many
	/// for [`STABLE_SUBMITS`] submissions, logs how long the driver took for
	/// them and writes the cache on a background thread if pipelines were
	/// built since the last write.
	pub fn tick(core: &Arc<Core>) {
		let saver = &core.cache;
		let built = saver.built.load(Ordering::Relaxed);
		let mut state = saver.state.lock();
		if built != state.seen {
			state.seen = built;
			state.stable = 0;
			return;
		}
		if built == state.saved || state.stable >= STABLE_SUBMITS {
			return;
		}
		state.stable += 1;
		if state.stable < STABLE_SUBMITS {
			return;
		}
		if state.logged != built {
			state.logged = built;
			saver.log(built);
		}
		if cache::dir().is_none() || saver.saving.swap(true, Ordering::AcqRel) {
			return;
		}
		state.saved = built;
		drop(state);
		let core = Arc::clone(core);
		aiden_thread::pool(aiden_thread::Qos::Background).spawn(move || {
			core.cache.save(&core);
			core.cache.saving.store(false, Ordering::Release);
		});
	}

	/// Blocks until no pipeline was built for [`SETTLED`] (or after
	/// [`SETTLE_WAITS`] of them), then writes the cache as [`Self::flush`]
	/// does.
	pub fn settle(core: &Arc<Core>) {
		let saver = &core.cache;
		let mut seen = saver.built.load(Ordering::Relaxed);
		for _ in 0..SETTLE_WAITS {
			std::thread::sleep(SETTLED);
			let built = saver.built.load(Ordering::Relaxed);
			if built == seen {
				break;
			}
			seen = built;
		}
		let _span = tracing::debug_span!("vulkan_pipeline_cache_settle").entered();
		saver.flush(core);
	}

	/// Logs the driver's build time of the `built` pipelines so far.
	/// `summed_ms` is the driver's time in `vkCreateGraphicsPipelines`
	/// summed across threads (pipelines build in parallel), not wall time.
	fn log(&self, built: u64) {
		let summed_ms = self.nanos.load(Ordering::Relaxed) as f64 / 1.0e6;
		tracing::info!(
			pipelines = built,
			summed_ms,
			cache_bytes = self.loaded,
			"vulkan pipelines built"
		);
	}

	/// Writes the cache as the device drops, if pipelines were built since
	/// the last write.
	pub fn flush(&self, core: &Core) {
		let built = self.built.load(Ordering::Relaxed);
		{
			let mut state = self.state.lock();
			if state.logged != built {
				state.logged = built;
				self.log(built);
			}
			if built == state.saved {
				tracing::debug!(
					pipelines = built,
					"no vulkan pipelines built since the cache was kept"
				);
				return;
			}
			state.saved = built;
		}
		self.save(core);
	}

	/// Writes the driver's pipeline cache data to the store, unless it is
	/// what was kept, too large, or not the device's.
	fn save(&self, core: &Core) {
		let Some(dir) = cache::dir() else {
			tracing::debug!("no shader cache folder: the vulkan pipeline cache is not kept");
			return;
		};
		if core.lost() || core.pipeline_cache == vk::PipelineCache::null() {
			tracing::debug!(lost = core.lost(), "no vulkan pipeline cache to keep");
			return;
		}
		// One write at a time, each reading the driver's data as it writes:
		// a later write never renames an older snapshot over a newer one.
		let _writing = self.writer.lock();
		let _span = tracing::debug_span!("vulkan_pipeline_cache_save").entered();
		// SAFETY: the core holds the cache, which pipeline creation on other
		// threads may use meanwhile (pipeline caches synchronize themselves).
		let data = match unsafe { core.raw.get_pipeline_cache_data(core.pipeline_cache) } {
			Ok(data) => data,
			Err(error) => {
				tracing::warn!(%error, "cannot read the vulkan pipeline cache");
				return;
			},
		};
		if data.len() > MAX_BYTES {
			tracing::info!(
				bytes = data.len(),
				max = MAX_BYTES,
				"vulkan pipeline cache too large to keep"
			);
			return;
		}
		match judge(&data, &self.identity) {
			Judged::Fits => {},
			Judged::Empty => {
				tracing::debug!(bytes = data.len(), "the driver keeps nothing in its pipeline cache");
				return;
			},
			Judged::Foreign => {
				tracing::warn!(
					bytes = data.len(),
					header = ?data.get(..32),
					identity = ?self.identity,
					"the driver's pipeline cache has no header of its device"
				);
				return;
			},
		}
		let digest = digest(&data);
		{
			let mut state = self.state.lock();
			if state.digest == Some(digest) {
				tracing::debug!(bytes = data.len(), "vulkan pipeline cache unchanged");
				return;
			}
			state.digest = Some(digest);
		}
		self.identity.key().store(dir, &data);
		tracing::info!(bytes = data.len(), "vulkan pipeline cache kept");
	}
}

/// The pipeline cache of `device`, started from `initial` where the driver
/// takes it (then with `true`), else empty; a null handle (no cache) where
/// the driver makes none.
pub fn create(device: &ash::Device, initial: Option<&[u8]>) -> (vk::PipelineCache, bool) {
	if let Some(initial) = initial {
		let info = vk::PipelineCacheCreateInfo::default().initial_data(initial);
		// SAFETY: `initial` passed `fits` for this device; the driver checks
		// the rest and may still refuse it.
		match unsafe { device.create_pipeline_cache(&info, None) } {
			Ok(cache) => return (cache, true),
			Err(error) => tracing::warn!(%error, "the driver refused the kept vulkan pipeline cache"),
		}
	}
	let empty = vk::PipelineCacheCreateInfo::default();
	// SAFETY: the device is live.
	let empty = unsafe { device.create_pipeline_cache(&empty, None) };
	(empty.unwrap_or_default(), false)
}

#[cfg(test)]
mod tests {
	use super::{Identity, Judged, MAX_BYTES, fits, judge};

	const DEVICE: Identity = Identity { vendor: 0x10de, device: 0x2c05, driver: 7, uuid: [3; 16] };

	/// A version-one header of `identity` with `extra` bytes of cache data.
	fn blob(identity: &Identity, extra: usize) -> Vec<u8> {
		let mut bytes = Vec::new();
		for word in [32_u32, 1, identity.vendor, identity.device] {
			bytes.extend_from_slice(&word.to_le_bytes());
		}
		bytes.extend_from_slice(&identity.uuid);
		bytes.resize(32 + extra, 0xab);
		bytes
	}

	#[test]
	fn the_devices_own_data_fits() {
		assert!(fits(&blob(&DEVICE, 0), &DEVICE));
		assert!(fits(&blob(&DEVICE, 4096), &DEVICE));
		// The driver version is the key's to tell, not the header's.
		assert!(fits(&blob(&DEVICE, 16), &Identity { driver: 8, ..DEVICE }));
	}

	#[test]
	fn truncated_or_damaged_data_never_reaches_the_driver() {
		let whole = blob(&DEVICE, 16);
		for cut in [0, 3, 15, 31] {
			assert!(!fits(&whole[..cut], &DEVICE), "cut at {cut}");
		}
		// A header claiming more bytes than there are.
		let mut long = whole.clone();
		long[..4].copy_from_slice(&64_u32.to_le_bytes());
		assert!(!fits(&long[..48], &DEVICE));
		// A header shorter than version one's, or of another version.
		let mut short = whole.clone();
		short[..4].copy_from_slice(&16_u32.to_le_bytes());
		assert!(!fits(&short, &DEVICE));
		let mut other = whole;
		other[4..8].copy_from_slice(&2_u32.to_le_bytes());
		assert!(!fits(&other, &DEVICE));
		// Larger than is ever kept.
		assert!(!fits(&blob(&DEVICE, MAX_BYTES), &DEVICE));
	}

	#[test]
	fn another_devices_data_does_not_fit() {
		let data = blob(&DEVICE, 16);
		for other in
			[Identity { uuid: [4; 16], ..DEVICE }, Identity { vendor: 0x1002, ..DEVICE }, Identity {
				device: 0x2c02,
				..DEVICE
			}] {
			assert!(!fits(&data, &other));
			// A whole header naming another device is worth a warning.
			assert_eq!(judge(&data, &other), Judged::Foreign);
		}
	}

	#[test]
	fn a_driver_that_keeps_nothing_is_told_from_a_foreign_one() {
		// lavapipe's answer: 20 bytes, less than a header.
		assert_eq!(judge(&[0; 20], &DEVICE), Judged::Empty);
		assert_eq!(judge(&[], &DEVICE), Judged::Empty);
		assert_eq!(judge(&blob(&DEVICE, 0), &DEVICE), Judged::Fits);
		let mut other = blob(&DEVICE, 0);
		other[4..8].copy_from_slice(&2_u32.to_le_bytes());
		assert_eq!(judge(&other, &DEVICE), Judged::Foreign);
	}
}
