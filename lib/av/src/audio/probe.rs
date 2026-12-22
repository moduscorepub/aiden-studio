//! Fast audio metadata probing and waveform amplitude extraction.

use std::sync::Arc;

use symphonia::core::{
	codecs::{
		CodecParameters,
		audio::{AudioCodecId, AudioCodecParameters, AudioDecoderOptions, well_known as audio_id},
		registry::CodecRegistry,
	},
	errors::Error as SymphoniaError,
	formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track, TrackType},
	meta::{MetadataContainer, MetadataOptions, StandardTag, StandardVisualKey},
	units::{Time, TimeBase},
};

use super::{make_codec_registry, map_symphonia_error, open_media_source_stream, source_byte_len};
use crate::{
	error::{AvError, Result},
	source::MediaSource,
};

/// Duration threshold (15 minutes) above which waveform extraction switches
/// from sequential full-stream decoding to sparse seeking.
const WAVEFORM_SPARSE_THRESHOLD_SECS: f64 = 15.0 * 60.0;

/// Maximum frames decoded sequentially during waveform extraction (~15 min at
/// 48 kHz) so corrupt or unseekable multi-hour files cannot stall the worker.
const WAVEFORM_MAX_SEQUENTIAL_FRAMES: u64 = 48_000 * 900;

/// Maximum packets decoded per seek probe in sparse waveform mode.
const WAVEFORM_SPARSE_PACKETS_PER_BIN: usize = 3;

/// Embedded metadata tags and cover artwork extracted from an audio container.
#[derive(Clone, Debug, Default)]
pub struct AudioMetadata {
	/// Track title, if present.
	pub title:     Option<String>,
	/// Artist or performer name, if present.
	pub artist:    Option<String>,
	/// Album title, if present.
	pub album:     Option<String>,
	/// Release or recording year/date string, if present.
	pub year:      Option<String>,
	/// Track number (or `"track/total"`), if present.
	pub track:     Option<String>,
	/// Genre name, if present.
	pub genre:     Option<String>,
	/// Embedded cover art image bytes (JPEG, PNG, etc.), if present.
	pub cover_art: Option<Arc<[u8]>>,
}

/// Stream parameters and metadata probed from an audio container.
#[derive(Clone, Debug, Default)]
pub struct AudioInfo {
	/// Total duration in seconds, if known from the container header.
	pub duration_secs:   Option<f64>,
	/// Sample rate in Hz (e.g. `44_100`, `48_000`).
	pub sample_rate:     u32,
	/// Number of audio channels (`1` for mono, `2` for stereo, etc.).
	pub channels:        u16,
	/// Bits per decoded sample, when reported by the container or codec.
	pub bits_per_sample: Option<u32>,
	/// Human-readable codec name (e.g. `"PCM"`, `"MP3"`, `"FLAC"`, `"Opus"`).
	pub codec:           String,
	/// Approximate average bitrate in kilobits per second, when computable.
	pub bitrate_kbps:    Option<u32>,
	/// Embedded metadata tags and cover art.
	pub metadata:        AudioMetadata,
}

/// Internal result of probing a container for its default audio track.
pub(super) struct ProbedAudioTrack {
	pub(super) track_id:     u32,
	pub(super) codec_params: AudioCodecParameters,
	pub(super) time_base:    Option<TimeBase>,
	pub(super) num_frames:   Option<u64>,
	pub(super) info:         AudioInfo,
}

/// Probes stream parameters, tags, and embedded cover art without decoding the
/// full audio payload.
///
/// # Errors
///
/// Returns [`AvError::Io`] if the source cannot be opened,
/// [`AvError::UnsupportedFormat`] if the container format is unrecognized, or
/// [`AvError::NoAudioTrack`] if the container contains no audio track.
pub fn probe_audio(source: &MediaSource) -> Result<AudioInfo> {
	let (mss, hint) = open_media_source_stream(source)?;
	let mut format = symphonia::default::get_probe()
		.probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
		.map_err(map_symphonia_error)?;
	let registry = make_codec_registry();
	let probed = inspect_audio_track(format.as_mut(), &registry, source_byte_len(source))?;
	Ok(probed.info)
}

/// Inspects an already-probed [`FormatReader`] to extract the default audio
/// track parameters and [`AudioInfo`].
pub(super) fn inspect_audio_track(
	format: &mut dyn FormatReader,
	registry: &CodecRegistry,
	byte_len: Option<u64>,
) -> Result<ProbedAudioTrack> {
	let track = format
		.default_track(TrackType::Audio)
		.ok_or(AvError::NoAudioTrack)?
		.clone();
	let codec_params = track
		.codec_params
		.as_ref()
		.and_then(CodecParameters::audio)
		.ok_or(AvError::NoAudioTrack)?
		.clone();

	let sample_rate = resolve_sample_rate(&codec_params);
	let channels = resolve_channels(&codec_params);
	let bits_per_sample = codec_params
		.bits_per_sample
		.or(codec_params.bits_per_coded_sample);
	let duration_secs = resolve_duration_secs(&track, format, sample_rate);
	let codec = codec_display_name(codec_params.codec, registry, format.format_info().short_name);
	let metadata = extract_metadata(format, track.id);

	let bitrate_kbps = compute_bitrate_kbps(byte_len, duration_secs, metadata.cover_art.as_deref());

	let info = AudioInfo {
		duration_secs,
		sample_rate,
		channels,
		bits_per_sample,
		codec,
		bitrate_kbps,
		metadata,
	};

	Ok(ProbedAudioTrack {
		track_id: track.id,
		codec_params,
		time_base: track.time_base,
		num_frames: track.num_frames,
		info,
	})
}

/// Decodes audio into `bins` normalized `[0.0..=1.0]` amplitude bars suitable
/// for waveform rendering.
///
/// For tracks longer than 15 minutes with a known duration, sparse coarse
/// seeking is used to sample across the file quickly; shorter tracks are
/// decoded sequentially in streaming O(`bins`) memory.
///
/// # Errors
///
/// Returns an [`AvError`] if the source cannot be opened, probed, or decoded.
pub fn extract_waveform(source: &MediaSource, bins: usize) -> Result<Vec<f32>> {
	if bins == 0 {
		return Ok(Vec::new());
	}

	let (mss, hint) = open_media_source_stream(source)?;
	let mut format = symphonia::default::get_probe()
		.probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
		.map_err(map_symphonia_error)?;
	let registry = make_codec_registry();
	let probed = inspect_audio_track(format.as_mut(), &registry, source_byte_len(source))?;

	let mut decoder = registry
		.make_audio_decoder(&probed.codec_params, &AudioDecoderOptions::default())
		.map_err(map_symphonia_error)?;

	// For very long files with known duration, sample across the timeline via
	// coarse seeking so waveform extraction stays responsive.
	if let Some(duration) = probed.info.duration_secs
		&& duration > WAVEFORM_SPARSE_THRESHOLD_SECS
		&& let Some(bars) =
			extract_waveform_sparse(format.as_mut(), decoder.as_mut(), probed.track_id, duration, bins)
	{
		return Ok(normalize_bars(bars));
	}

	let expected_frames = probed.num_frames.or_else(|| {
		probed
			.info
			.duration_secs
			.map(|d| (d * f64::from(probed.info.sample_rate)).round().max(0.0) as u64)
	});

	let bars = match expected_frames {
		Some(total) if total > 0 && total <= WAVEFORM_MAX_SEQUENTIAL_FRAMES => {
			extract_waveform_fixed_bins(
				format.as_mut(),
				decoder.as_mut(),
				probed.track_id,
				total,
				bins,
			)
		},
		_ => extract_waveform_streaming(format.as_mut(), decoder.as_mut(), probed.track_id, bins),
	};

	Ok(normalize_bars(bars))
}

/// Sparse seek-based waveform extraction for very long tracks (> 15 min).
/// Returns `None` if seeking is unsupported so the caller falls back to
/// capped sequential decoding.
fn extract_waveform_sparse(
	format: &mut dyn FormatReader,
	decoder: &mut dyn symphonia::core::codecs::audio::AudioDecoder,
	track_id: u32,
	duration_secs: f64,
	bins: usize,
) -> Option<Vec<f32>> {
	let mut bars = vec![0.0_f32; bins];
	let mut samples = Vec::<f32>::new();
	let mut any_seek_ok = false;

	for (i, bar) in bars.iter_mut().enumerate() {
		let target_secs = ((i as f64 + 0.5) / bins as f64) * duration_secs;
		let time = Time::try_from_secs_f64(target_secs).unwrap_or(Time::ZERO);
		let seek_ok = format
			.seek(SeekMode::Coarse, SeekTo::Time { time, track_id: Some(track_id) })
			.is_ok();
		if !seek_ok {
			if !any_seek_ok {
				return None;
			}
			continue;
		}
		any_seek_ok = true;
		decoder.reset();

		let mut peak = 0.0_f32;
		let mut sum_sq = 0.0_f64;
		let mut count = 0u64;
		let mut packets = 0usize;

		while packets < WAVEFORM_SPARSE_PACKETS_PER_BIN {
			let Ok(Some(packet)) = format.next_packet() else {
				break;
			};
			if packet.track_id != track_id {
				continue;
			}
			packets += 1;
			let Ok(buf) = decoder.decode(&packet) else {
				continue;
			};
			let n = buf.samples_interleaved();
			if n == 0 {
				continue;
			}
			samples.resize(n, 0.0);
			buf.copy_to_slice_interleaved(&mut samples);
			for &s in &samples {
				let a = s.abs();
				if a > peak {
					peak = a;
				}
				sum_sq += f64::from(s) * f64::from(s);
				count += 1;
			}
		}

		if count > 0 {
			let rms = (sum_sq / count as f64).sqrt() as f32;
			*bar = 0.65 * peak + 0.35 * rms;
		}
	}

	Some(bars)
}

/// Sequential waveform extraction when total frame count is known up front,
/// accumulating directly into `bins` buckets in O(`bins`) memory.
fn extract_waveform_fixed_bins(
	format: &mut dyn FormatReader,
	decoder: &mut dyn symphonia::core::codecs::audio::AudioDecoder,
	track_id: u32,
	expected_frames: u64,
	bins: usize,
) -> Vec<f32> {
	let mut peaks = vec![0.0_f32; bins];
	let mut sum_sq = vec![0.0_f64; bins];
	let mut counts = vec![0u64; bins];
	let mut samples = Vec::<f32>::new();
	let mut frame_cursor = 0u64;

	while frame_cursor < WAVEFORM_MAX_SEQUENTIAL_FRAMES {
		let Ok(Some(packet)) = format.next_packet() else {
			break;
		};
		if packet.track_id != track_id {
			continue;
		}
		let buf = match decoder.decode(&packet) {
			Ok(buf) => buf,
			Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => continue,
			Err(_) => break,
		};

		let channels = buf.num_planes().max(1);
		let frames = buf.frames();
		let total_samples = buf.samples_interleaved();
		if frames == 0 || total_samples == 0 {
			continue;
		}
		samples.resize(total_samples, 0.0);
		buf.copy_to_slice_interleaved(&mut samples);

		for f in 0..frames {
			let pos = frame_cursor + f as u64;
			let bin =
				((pos.saturating_mul(bins as u64)) / expected_frames).min((bins - 1) as u64) as usize;
			let base = f * channels;
			let mut frame_peak = 0.0_f32;
			let mut frame_sq = 0.0_f64;
			for ch in 0..channels {
				let s = samples[base + ch];
				let a = s.abs();
				if a > frame_peak {
					frame_peak = a;
				}
				frame_sq += f64::from(s) * f64::from(s);
			}
			if frame_peak > peaks[bin] {
				peaks[bin] = frame_peak;
			}
			sum_sq[bin] += frame_sq / channels as f64;
			counts[bin] += 1;
		}
		frame_cursor += frames as u64;
	}

	let mut bars = vec![0.0_f32; bins];
	for i in 0..bins {
		if counts[i] > 0 {
			let rms = (sum_sq[i] / counts[i] as f64).sqrt() as f32;
			bars[i] = 0.65 * peaks[i] + 0.35 * rms;
		}
	}

	// If the clip was shorter than `bins` frames, fill any untouched bins from
	// their nearest populated neighbor so short clips still render smoothly.
	if frame_cursor > 0 && frame_cursor < bins as u64 {
		fill_sparse_gaps(&mut bars, &counts);
	}

	bars
}

/// Sequential waveform extraction when total frame count is unknown up front.
/// Accumulates chunk summaries (1024 frames each) and resamples to `bins`.
fn extract_waveform_streaming(
	format: &mut dyn FormatReader,
	decoder: &mut dyn symphonia::core::codecs::audio::AudioDecoder,
	track_id: u32,
	bins: usize,
) -> Vec<f32> {
	const CHUNK_FRAMES: usize = 1024;
	let mut chunk_vals = Vec::<f32>::new();
	let mut samples = Vec::<f32>::new();
	let mut frame_cursor = 0u64;

	let mut cur_peak = 0.0_f32;
	let mut cur_sq = 0.0_f64;
	let mut cur_count = 0usize;

	while frame_cursor < WAVEFORM_MAX_SEQUENTIAL_FRAMES {
		let Ok(Some(packet)) = format.next_packet() else {
			break;
		};
		if packet.track_id != track_id {
			continue;
		}
		let buf = match decoder.decode(&packet) {
			Ok(buf) => buf,
			Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => continue,
			Err(_) => break,
		};

		let channels = buf.num_planes().max(1);
		let frames = buf.frames();
		let total_samples = buf.samples_interleaved();
		if frames == 0 || total_samples == 0 {
			continue;
		}
		samples.resize(total_samples, 0.0);
		buf.copy_to_slice_interleaved(&mut samples);

		for f in 0..frames {
			let base = f * channels;
			let mut frame_peak = 0.0_f32;
			let mut frame_sq = 0.0_f64;
			for ch in 0..channels {
				let s = samples[base + ch];
				let a = s.abs();
				if a > frame_peak {
					frame_peak = a;
				}
				frame_sq += f64::from(s) * f64::from(s);
			}
			if frame_peak > cur_peak {
				cur_peak = frame_peak;
			}
			cur_sq += frame_sq / channels as f64;
			cur_count += 1;

			if cur_count >= CHUNK_FRAMES {
				let rms = (cur_sq / cur_count as f64).sqrt() as f32;
				chunk_vals.push(0.65 * cur_peak + 0.35 * rms);
				cur_peak = 0.0;
				cur_sq = 0.0;
				cur_count = 0;
			}
		}
		frame_cursor += frames as u64;
	}

	if cur_count > 0 {
		let rms = (cur_sq / cur_count as f64).sqrt() as f32;
		chunk_vals.push(0.65 * cur_peak + 0.35 * rms);
	}

	if chunk_vals.is_empty() {
		return vec![0.0; bins];
	}

	// Resample `chunk_vals` into `bins` buckets.
	let n = chunk_vals.len();
	let mut bars = vec![0.0_f32; bins];
	for (i, bar) in bars.iter_mut().enumerate() {
		let start = (i * n) / bins;
		let end = (((i + 1) * n) / bins).max(start + 1).min(n);
		let mut peak = 0.0_f32;
		for &v in &chunk_vals[start..end] {
			if v > peak {
				peak = v;
			}
		}
		*bar = peak;
	}
	bars
}

/// Fills zero-count bins from the nearest populated bin when a clip has fewer
/// frames than requested waveform bins.
fn fill_sparse_gaps(bars: &mut [f32], counts: &[u64]) {
	let mut last = 0.0_f32;
	for (bar, &c) in bars.iter_mut().zip(counts.iter()) {
		if c > 0 {
			last = *bar;
		} else {
			*bar = last;
		}
	}
}

/// Normalizes waveform bars to `[0.0..=1.0]`, preserving pure silence as `0.0`.
fn normalize_bars(mut bars: Vec<f32>) -> Vec<f32> {
	let max_val = bars.iter().copied().fold(0.0_f32, f32::max);
	if max_val <= 1e-6 {
		bars.fill(0.0);
		return bars;
	}
	for bar in &mut bars {
		*bar = (*bar / max_val).clamp(0.0, 1.0);
	}
	bars
}

/// Resolves an effective playback sample rate from codec parameters.
fn resolve_sample_rate(params: &AudioCodecParameters) -> u32 {
	if let Some(rate) = params.sample_rate
		&& rate > 0
	{
		return rate;
	}
	// Opus always decodes at 48 kHz when the container omits a sample rate.
	if params.codec == audio_id::CODEC_ID_OPUS {
		return 48_000;
	}
	44_100
}

/// Resolves an effective channel count from codec parameters (including RFC
/// 7845 `OpusHead` fallback when `channels` is absent).
fn resolve_channels(params: &AudioCodecParameters) -> u16 {
	if let Some(channels) = params.channels.as_ref() {
		let count = channels.count();
		if count > 0 {
			return count.min(u16::MAX as usize) as u16;
		}
	}
	if params.codec == audio_id::CODEC_ID_OPUS
		&& let Some(extra) = params.extra_data.as_deref()
		&& extra.len() >= 10
		&& extra.starts_with(b"OpusHead")
		&& extra[9] > 0
	{
		return u16::from(extra[9]);
	}
	2
}

/// Computes track duration in seconds from track timebase/duration, frame
/// count, or container-level `MediaInfo`.
fn resolve_duration_secs(
	track: &Track,
	format: &dyn FormatReader,
	sample_rate: u32,
) -> Option<f64> {
	if let (Some(tb), Some(dur)) = (track.time_base, track.duration)
		&& let Some(time) = tb.calc_duration(dur)
	{
		let secs = time.as_secs_f64();
		if secs.is_finite() && secs >= 0.0 {
			return Some(secs);
		}
	}
	if let Some(frames) = track.num_frames
		&& sample_rate > 0
	{
		return Some(frames as f64 / f64::from(sample_rate));
	}
	let media_info = format.media_info();
	if let (Some(tb), Some(dur)) = (media_info.time_base, media_info.duration)
		&& let Some(time) = tb.calc_duration(dur)
	{
		let secs = time.as_secs_f64();
		if secs.is_finite() && secs >= 0.0 {
			return Some(secs);
		}
	}
	None
}

/// Estimates average bitrate in kbps from file size and duration, subtracting
/// any embedded cover art bytes so artwork does not inflate short clips.
fn compute_bitrate_kbps(
	byte_len: Option<u64>,
	duration_secs: Option<f64>,
	cover_art: Option<&[u8]>,
) -> Option<u32> {
	let bytes = byte_len?;
	let dur = duration_secs?;
	if !dur.is_finite() || dur <= 0.05 {
		return None;
	}
	let art_bytes = cover_art.map_or(0, |a| a.len() as u64);
	let audio_bytes = bytes.saturating_sub(art_bytes);
	let kbps = ((audio_bytes as f64 * 8.0) / (dur * 1000.0)).round();
	if kbps >= 1.0 && kbps <= f64::from(u32::MAX) {
		Some(kbps as u32)
	} else {
		None
	}
}

/// Maps a `symphonia` [`AudioCodecId`] into a concise human-readable codec
/// name.
fn codec_display_name(
	id: AudioCodecId,
	registry: &CodecRegistry,
	container_short_name: &str,
) -> String {
	let name = match id {
		audio_id::CODEC_ID_PCM_S32LE
		| audio_id::CODEC_ID_PCM_S32LE_PLANAR
		| audio_id::CODEC_ID_PCM_S32BE
		| audio_id::CODEC_ID_PCM_S32BE_PLANAR
		| audio_id::CODEC_ID_PCM_S24LE
		| audio_id::CODEC_ID_PCM_S24LE_PLANAR
		| audio_id::CODEC_ID_PCM_S24BE
		| audio_id::CODEC_ID_PCM_S24BE_PLANAR
		| audio_id::CODEC_ID_PCM_S16LE
		| audio_id::CODEC_ID_PCM_S16LE_PLANAR
		| audio_id::CODEC_ID_PCM_S16BE
		| audio_id::CODEC_ID_PCM_S16BE_PLANAR
		| audio_id::CODEC_ID_PCM_S8
		| audio_id::CODEC_ID_PCM_S8_PLANAR
		| audio_id::CODEC_ID_PCM_U32LE
		| audio_id::CODEC_ID_PCM_U32LE_PLANAR
		| audio_id::CODEC_ID_PCM_U32BE
		| audio_id::CODEC_ID_PCM_U32BE_PLANAR
		| audio_id::CODEC_ID_PCM_U24LE
		| audio_id::CODEC_ID_PCM_U24LE_PLANAR
		| audio_id::CODEC_ID_PCM_U24BE
		| audio_id::CODEC_ID_PCM_U24BE_PLANAR
		| audio_id::CODEC_ID_PCM_U16LE
		| audio_id::CODEC_ID_PCM_U16LE_PLANAR
		| audio_id::CODEC_ID_PCM_U16BE
		| audio_id::CODEC_ID_PCM_U16BE_PLANAR
		| audio_id::CODEC_ID_PCM_U8
		| audio_id::CODEC_ID_PCM_U8_PLANAR
		| audio_id::CODEC_ID_PCM_F32LE
		| audio_id::CODEC_ID_PCM_F32LE_PLANAR
		| audio_id::CODEC_ID_PCM_F32BE
		| audio_id::CODEC_ID_PCM_F32BE_PLANAR
		| audio_id::CODEC_ID_PCM_F64LE
		| audio_id::CODEC_ID_PCM_F64LE_PLANAR
		| audio_id::CODEC_ID_PCM_F64BE
		| audio_id::CODEC_ID_PCM_F64BE_PLANAR
		| audio_id::CODEC_ID_PCM_ALAW
		| audio_id::CODEC_ID_PCM_MULAW => "PCM",
		audio_id::CODEC_ID_ADPCM_G722
		| audio_id::CODEC_ID_ADPCM_G726
		| audio_id::CODEC_ID_ADPCM_G726LE
		| audio_id::CODEC_ID_ADPCM_MS
		| audio_id::CODEC_ID_ADPCM_IMA_WAV
		| audio_id::CODEC_ID_ADPCM_IMA_QT => "ADPCM",
		audio_id::CODEC_ID_MP1 => "MP1",
		audio_id::CODEC_ID_MP2 => "MP2",
		audio_id::CODEC_ID_MP3 => "MP3",
		audio_id::CODEC_ID_AAC => "AAC",
		audio_id::CODEC_ID_FLAC => "FLAC",
		audio_id::CODEC_ID_VORBIS => "Vorbis",
		audio_id::CODEC_ID_OPUS => "Opus",
		audio_id::CODEC_ID_ALAC => "ALAC",
		audio_id::CODEC_ID_AC3 => "AC-3",
		audio_id::CODEC_ID_EAC3 => "E-AC-3",
		audio_id::CODEC_ID_WAVPACK => "WavPack",
		_ => {
			if let Some(reg) = registry.get_audio_decoder(id) {
				return reg.codec.info.short_name.to_ascii_uppercase();
			}
			return container_short_name.to_ascii_uppercase();
		},
	};
	name.to_string()
}

/// Extracts tags and cover art across all queued metadata revisions (`ID3v1`,
/// `ID3v2`, APE, Vorbis comments, MP4 atoms, RIFF INFO, Matroska tags).
fn extract_metadata(format: &mut dyn FormatReader, track_id: u32) -> AudioMetadata {
	let mut acc = MetadataAccumulator::default();
	let mut meta = format.metadata();
	loop {
		if let Some(rev) = meta.current() {
			acc.ingest_container(&rev.media);
			for per_track in &rev.per_track {
				if per_track.track_id == u64::from(track_id) {
					acc.ingest_container(&per_track.metadata);
				}
			}
		}
		if meta.pop().is_none() {
			break;
		}
	}
	acc.finish()
}

/// Accumulates metadata fields across multiple revisions.
#[derive(Default)]
struct MetadataAccumulator {
	title:           Option<String>,
	artist:          Option<String>,
	fallback_artist: Option<String>,
	album:           Option<String>,
	year:            Option<String>,
	track_num:       Option<u64>,
	track_total:     Option<u64>,
	track_raw:       Option<String>,
	genre:           Option<String>,
	front_cover:     Option<Arc<[u8]>>,
	fallback_cover:  Option<Arc<[u8]>>,
}

impl MetadataAccumulator {
	fn ingest_container(&mut self, container: &MetadataContainer) {
		for tag in &container.tags {
			if let Some(std_tag) = &tag.std {
				self.ingest_standard_tag(std_tag);
			} else {
				self.ingest_raw_tag(&tag.raw.key, &tag.raw.value.to_string());
			}
		}

		for visual in &container.visuals {
			if visual.data.is_empty() {
				continue;
			}
			if visual.usage == Some(StandardVisualKey::FrontCover) {
				self.front_cover = Some(Arc::from(&*visual.data));
			} else if self.fallback_cover.is_none() {
				self.fallback_cover = Some(Arc::from(&*visual.data));
			}
		}
	}

	fn ingest_standard_tag(&mut self, tag: &StandardTag) {
		match tag {
			StandardTag::TrackTitle(s) => set_non_empty(&mut self.title, s),
			StandardTag::Artist(s) => set_non_empty(&mut self.artist, s),
			StandardTag::AlbumArtist(s) | StandardTag::Performer(s) => {
				set_non_empty(&mut self.fallback_artist, s);
			},
			StandardTag::Album(s) => set_non_empty(&mut self.album, s),
			StandardTag::ReleaseYear(y)
			| StandardTag::RecordingYear(y)
			| StandardTag::OriginalReleaseYear(y)
			| StandardTag::OriginalRecordingYear(y) => {
				self.year = Some(y.to_string());
			},
			StandardTag::ReleaseDate(s)
			| StandardTag::RecordingDate(s)
			| StandardTag::OriginalReleaseDate(s)
			| StandardTag::OriginalRecordingDate(s) => {
				if self.year.is_none() {
					let trimmed = s.trim();
					if !trimmed.is_empty() {
						let extracted = trimmed
							.get(..4)
							.filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
							.unwrap_or(trimmed);
						self.year = Some(extracted.to_string());
					}
				}
			},
			StandardTag::TrackNumber(n) => self.track_num = Some(*n),
			StandardTag::TrackTotal(t) => self.track_total = Some(*t),
			StandardTag::Genre(s) => set_non_empty(&mut self.genre, s),
			_ => {},
		}
	}

	fn ingest_raw_tag(&mut self, key: &str, value: &str) {
		let trimmed = value.trim();
		if trimmed.is_empty() {
			return;
		}
		match key.to_ascii_uppercase().as_str() {
			"TITLE" | "TIT2" | "INAM" => set_if_none(&mut self.title, trimmed),
			"ARTIST" | "TPE1" | "IART" => set_if_none(&mut self.artist, trimmed),
			"ALBUM" | "TALB" | "IPRD" => set_if_none(&mut self.album, trimmed),
			"YEAR" | "DATE" | "TYER" | "TDRC" | "ICRD" => set_if_none(&mut self.year, trimmed),
			"TRACK" | "TRACKNUMBER" | "TRCK" | "ITRK" => set_if_none(&mut self.track_raw, trimmed),
			"GENRE" | "TCON" | "IGNR" => set_if_none(&mut self.genre, trimmed),
			_ => {},
		}
	}

	fn finish(self) -> AudioMetadata {
		let track = match (self.track_num, self.track_total) {
			(Some(n), Some(t)) => Some(format!("{n}/{t}")),
			(Some(n), None) => Some(n.to_string()),
			(None, _) => self.track_raw,
		};
		AudioMetadata {
			title: self.title,
			artist: self.artist.or(self.fallback_artist),
			album: self.album,
			year: self.year,
			track,
			genre: self.genre,
			cover_art: self.front_cover.or(self.fallback_cover),
		}
	}
}

fn set_non_empty(slot: &mut Option<String>, value: &str) {
	let trimmed = value.trim();
	if !trimmed.is_empty() {
		*slot = Some(trimmed.to_string());
	}
}

fn set_if_none(slot: &mut Option<String>, value: &str) {
	if slot.is_none() && !value.is_empty() {
		*slot = Some(value.to_string());
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::audio::test_support::{synth_wav_pcm16, synth_wav_pcm16_with_envelope};

	#[test]
	fn probe_audio_reads_wav_stream_parameters() {
		let wav = synth_wav_pcm16(44_100, 2, 440.0, 1.0, 0.8);
		let source = MediaSource::bytes(wav, Some("wav".to_string()));
		let info = probe_audio(&source).expect("WAV probe should succeed");

		assert_eq!(info.sample_rate, 44_100);
		assert_eq!(info.channels, 2);
		assert_eq!(info.bits_per_sample, Some(16));
		assert_eq!(info.codec, "PCM");
		let dur = info.duration_secs.expect("WAV duration should be known");
		assert!((dur - 1.0).abs() < 0.02, "expected ~1.0s duration, got {dur}");
		let kbps = info.bitrate_kbps.expect("bitrate should be computed");
		assert!(kbps > 1_300 && kbps < 1_500, "expected ~1411 kbps, got {kbps}");
	}

	#[test]
	fn extract_waveform_captures_envelope_and_normalizes() {
		// First half quiet (0.2), second half loud (0.9).
		let wav =
			synth_wav_pcm16_with_envelope(44_100, 1, 440.0, 0.5, |t| if t < 0.5 { 0.2 } else { 0.9 });
		let source = MediaSource::bytes(wav, Some("wav".to_string()));
		let bars = extract_waveform(&source, 64).expect("waveform extraction should succeed");

		assert_eq!(bars.len(), 64);
		assert!(bars.iter().all(|&b| (0.0..=1.0).contains(&b)));
		let max_bar = bars.iter().copied().fold(0.0_f32, f32::max);
		assert!((max_bar - 1.0).abs() < 1e-4, "expected peak normalized to 1.0, got {max_bar}");

		let first_avg = bars[4..28].iter().sum::<f32>() / 24.0;
		let second_avg = bars[36..60].iter().sum::<f32>() / 24.0;
		assert!(
			second_avg > first_avg * 2.5,
			"second half ({second_avg}) should be noticeably louder than first half ({first_avg})"
		);
	}

	#[test]
	fn extract_waveform_handles_silence_and_zero_bins() {
		let silence = synth_wav_pcm16(22_050, 1, 440.0, 0.2, 0.0);
		let source = MediaSource::bytes(silence, Some("wav".to_string()));

		assert!(
			extract_waveform(&source, 0)
				.expect("zero bins ok")
				.is_empty()
		);
		let bars = extract_waveform(&source, 32).expect("silence waveform ok");
		assert_eq!(bars.len(), 32);
		assert!(bars.iter().all(|&b| b == 0.0));
	}
}
