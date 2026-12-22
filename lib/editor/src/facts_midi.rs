//! Metadata-card fact provider and content sniffer for Standard MIDI Files
//! (`.mid`, `.midi`, SMF 0/1/2).
//!
//! Walks `MThd` and all `MTrk` chunks with strict bounds checks, full running
//! status support, multi-track `FF 51` Set Tempo integration for accurate
//! duration, and the complete 128-entry General MIDI Level 1 instrument table.

use std::{fmt::Write as _, path::Path};

use aiden_textbuf::encoding::WINDOWS_1252;

use crate::facts::{FactProvider, FactRow, FactSheet};

/// Metadata-card fact provider for Standard MIDI Files (`.mid`, `.midi`).
pub const PROVIDER: FactProvider = FactProvider { name: "midi", extract };

/// 8-byte Standard MIDI File magic: `MThd` followed by big-endian header length
/// `6`.
const MIDI_MAGIC: [u8; 8] = [b'M', b'T', b'h', b'd', 0, 0, 0, 6];

/// Total size of the `MThd` chunk in bytes (`8` header + `6` payload).
const MTHD_TOTAL_LEN: usize = 14;
/// Default MIDI tempo when no `FF 51` Set Tempo meta event is present:
/// `500_000` microseconds per quarter note (`120 BPM`).
const DEFAULT_TEMPO_US: u32 = 500_000;

/// Maximum chunks scanned after `MThd`.
const MAX_CHUNKS: usize = 512;
/// Maximum events processed per `MTrk` chunk.
const MAX_TRACK_EVENTS: usize = 500_000;
/// Maximum total events processed across all tracks in one file.
const MAX_TOTAL_EVENTS: usize = 2_000_000;
/// Maximum deduplicated instruments listed inline before summarizing.
const MAX_INLINE_INSTRUMENTS: usize = 12;
/// Maximum lines included in `text_preview`.
const MAX_PREVIEW_LINES: usize = 64;
/// Maximum bytes kept in `text_preview`.
const MAX_PREVIEW_BYTES: usize = 8192;
/// Maximum byte length decoded from any single meta text event.
const MAX_META_TEXT_BYTES: usize = 512;

/// Complete 128-entry General MIDI Level 1 program name table (`0..=127`).
const GM_INSTRUMENTS: [&str; 128] = [
	// 0..8: Piano
	"Acoustic Grand Piano",
	"Bright Acoustic Piano",
	"Electric Grand Piano",
	"Honky-tonk Piano",
	"Electric Piano 1",
	"Electric Piano 2",
	"Harpsichord",
	"Clavinet",
	// 8..16: Chromatic Percussion
	"Celesta",
	"Glockenspiel",
	"Music Box",
	"Vibraphone",
	"Marimba",
	"Xylophone",
	"Tubular Bells",
	"Dulcimer",
	// 16..24: Organ
	"Drawbar Organ",
	"Percussive Organ",
	"Rock Organ",
	"Church Organ",
	"Reed Organ",
	"Accordion",
	"Harmonica",
	"Tango Accordion",
	// 24..32: Guitar
	"Acoustic Guitar (nylon)",
	"Acoustic Guitar (steel)",
	"Electric Guitar (jazz)",
	"Electric Guitar (clean)",
	"Electric Guitar (muted)",
	"Overdriven Guitar",
	"Distortion Guitar",
	"Guitar Harmonics",
	// 32..40: Bass
	"Acoustic Bass",
	"Electric Bass (finger)",
	"Electric Bass (pick)",
	"Fretless Bass",
	"Slap Bass 1",
	"Slap Bass 2",
	"Synth Bass 1",
	"Synth Bass 2",
	// 40..48: Strings
	"Violin",
	"Viola",
	"Cello",
	"Contrabass",
	"Tremolo Strings",
	"Pizzicato Strings",
	"Orchestral Harp",
	"Timpani",
	// 48..56: Ensemble
	"String Ensemble 1",
	"String Ensemble 2",
	"Synth Strings 1",
	"Synth Strings 2",
	"Choir Aahs",
	"Voice Oohs",
	"Synth Voice",
	"Orchestra Hit",
	// 56..64: Brass
	"Trumpet",
	"Trombone",
	"Tuba",
	"Muted Trumpet",
	"French Horn",
	"Brass Section",
	"Synth Brass 1",
	"Synth Brass 2",
	// 64..72: Reed
	"Soprano Sax",
	"Alto Sax",
	"Tenor Sax",
	"Baritone Sax",
	"Oboe",
	"English Horn",
	"Bassoon",
	"Clarinet",
	// 72..80: Pipe
	"Piccolo",
	"Flute",
	"Recorder",
	"Pan Flute",
	"Blown Bottle",
	"Shakuhachi",
	"Whistle",
	"Ocarina",
	// 80..88: Synth Lead
	"Lead 1 (square)",
	"Lead 2 (sawtooth)",
	"Lead 3 (calliope)",
	"Lead 4 (chiff)",
	"Lead 5 (charang)",
	"Lead 6 (voice)",
	"Lead 7 (fifths)",
	"Lead 8 (bass + lead)",
	// 88..96: Synth Pad
	"Pad 1 (new age)",
	"Pad 2 (warm)",
	"Pad 3 (polysynth)",
	"Pad 4 (choir)",
	"Pad 5 (bowed)",
	"Pad 6 (metallic)",
	"Pad 7 (halo)",
	"Pad 8 (sweep)",
	// 96..104: Synth Effects
	"FX 1 (rain)",
	"FX 2 (soundtrack)",
	"FX 3 (crystal)",
	"FX 4 (atmosphere)",
	"FX 5 (brightness)",
	"FX 6 (goblins)",
	"FX 7 (echoes)",
	"FX 8 (sci-fi)",
	// 104..112: Ethnic
	"Sitar",
	"Banjo",
	"Shamisen",
	"Koto",
	"Kalimba",
	"Bagpipe",
	"Fiddle",
	"Shanai",
	// 112..120: Percussive
	"Tinkle Bell",
	"Agogo",
	"Steel Drums",
	"Woodblock",
	"Taiko Drum",
	"Melodic Tom",
	"Synth Drum",
	"Reverse Cymbal",
	// 120..128: Sound Effects
	"Guitar Fret Noise",
	"Breath Noise",
	"Seashore",
	"Bird Tweet",
	"Telephone Ring",
	"Helicopter",
	"Applause",
	"Gunshot",
];

/// Major key names indexed by `sf + 7` for `sf` in `-7..=7`.
const KEY_MAJOR: [&str; 15] = [
	"Cb major", "Gb major", "Db major", "Ab major", "Eb major", "Bb major", "F major", "C major",
	"G major", "D major", "A major", "E major", "B major", "F# major", "C# major",
];

/// Minor key names indexed by `sf + 7` for `sf` in `-7..=7`.
const KEY_MINOR: [&str; 15] = [
	"Ab minor", "Eb minor", "Bb minor", "F minor", "C minor", "G minor", "D minor", "A minor",
	"E minor", "B minor", "F# minor", "C# minor", "G# minor", "D# minor", "A# minor",
];

/// Returns whether `head` starts with the 8-byte Standard MIDI File `MThd`
/// header magic (`MThd` + length `6`).
pub fn sniff_magic(head: &[u8]) -> bool {
	head.len() >= MIDI_MAGIC.len() && head[..MIDI_MAGIC.len()] == MIDI_MAGIC
}

/// Extracts a [`FactSheet`] from Standard MIDI File `bytes`.
pub fn extract(_path: &Path, bytes: &[u8]) -> Option<FactSheet> {
	if bytes.len() < MTHD_TOTAL_LEN || !sniff_magic(bytes) {
		return None;
	}

	let format = read_u16_be(bytes, 8)?;
	let ntrks = read_u16_be(bytes, 10)?;
	let division_raw = read_u16_be(bytes, 12)?;
	let timing = parse_division(division_raw)?;

	let mut state = ParseState::default();
	let mut pos = MTHD_TOTAL_LEN;
	let mut chunks_seen = 0usize;

	while pos + 8 <= bytes.len() && chunks_seen < MAX_CHUNKS {
		let chunk_id = &bytes[pos..pos + 4];
		let chunk_len = read_u32_be(bytes, pos + 4)? as usize;
		let body_start = pos + 8;
		let body_end = body_start
			.checked_add(chunk_len)
			.map_or(bytes.len(), |e| e.min(bytes.len()));
		chunks_seen += 1;

		if chunk_id == b"MTrk" {
			let track_idx = state.tracks_parsed;
			state.tracks_parsed += 1;
			parse_track(&bytes[body_start..body_end], track_idx, &mut state);
		}

		// Stop if this chunk ran to or past EOF (truncated file).
		if body_end >= bytes.len() || body_end - body_start < chunk_len {
			break;
		}
		pos = body_end;
	}

	let (duration_secs, tempo_summary) = compute_timing_summary(format, timing, &state);

	let mut rows = Vec::new();
	push_row(&mut rows, "Format", format_smf_format(format));
	let track_count = usize::from(ntrks).max(state.tracks_parsed);
	push_row(&mut rows, "Tracks", track_count.to_string());
	if let Some(secs) = duration_secs {
		push_row(&mut rows, "Duration", format_duration(secs));
	}
	push_row(&mut rows, "Timing", format_timing(timing));
	if let Some(tempo) = tempo_summary {
		push_row(&mut rows, "Tempo", tempo);
	}
	if let Some(ts) = state.time_signature.take() {
		push_row(&mut rows, "Time Signature", ts);
	}
	if let Some(ks) = state.key_signature.take() {
		push_row(&mut rows, "Key Signature", ks);
	}
	if state.note_count > 0 {
		push_row(&mut rows, "Notes", state.note_count.to_string());
	}
	if let Some(channels) = format_channels(state.channels_mask) {
		push_row(&mut rows, "Channels", channels);
	}
	if let Some(instruments) = format_instruments(&state.instruments) {
		push_row(&mut rows, "Instruments", instruments);
	}

	let text_preview = build_text_preview(&state);

	Some(FactSheet {
		kind: Some(String::from("MIDI Audio")),
		rows,
		text_preview,
		..FactSheet::default()
	})
}

// ---------------------------------------------------------------------------
// MIDI timing & track parsing
// ---------------------------------------------------------------------------

/// Decoded `MThd` division field.
#[derive(Clone, Copy)]
enum Timing {
	/// Metrical timing: ticks per quarter note (`PPQ`).
	Ppq(u16),
	/// Time-code timing: negative SMPTE frames per second and ticks per frame.
	Smpte {
		/// Nominal frame rate (`24`, `25`, `29` for `29.97`, `30`).
		fps: u8,
		/// Sub-frame ticks per SMPTE frame.
		tpf: u8,
	},
}

/// Decodes the 16-bit `MThd` division field into [`Timing`].
const fn parse_division(raw: u16) -> Option<Timing> {
	if raw & 0x8000 == 0 {
		if raw == 0 {
			return None;
		}
		Some(Timing::Ppq(raw))
	} else {
		let fps_signed = (raw >> 8) as i8;
		let fps = fps_signed.unsigned_abs();
		let tpf = (raw & 0x00ff) as u8;
		if fps == 0 || tpf == 0 {
			return None;
		}
		Some(Timing::Smpte { fps, tpf })
	}
}

/// One `FF 51` Set Tempo event.
#[derive(Clone, Copy)]
struct TempoEvent {
	/// Zero-based track index where the event appeared.
	track_idx:      usize,
	/// Absolute tick position within the track.
	tick:           u64,
	/// Microseconds per quarter note.
	us_per_quarter: u32,
}

/// Accumulated state while parsing all `MTrk` chunks.
struct ParseState {
	/// Number of `MTrk` chunks parsed.
	tracks_parsed:  usize,
	/// Total events processed across the entire file.
	total_events:   usize,
	/// Final tick length of each parsed track.
	track_ticks:    Vec<u64>,
	/// All `FF 51` Set Tempo events encountered.
	tempo_events:   Vec<TempoEvent>,
	/// First `FF 58` Time Signature encountered.
	time_signature: Option<String>,
	/// First `FF 59` Key Signature encountered.
	key_signature:  Option<&'static str>,
	/// Total Note On (`0x90..=0x9f`) events with velocity > 0.
	note_count:     u64,
	/// Bitmask of MIDI channels (`0..16`) used by channel voice messages.
	channels_mask:  u16,
	/// Deduplicated General MIDI program numbers (`0..=127`) in encounter order.
	instruments:    Vec<u8>,
	/// Seen flag per GM program number (`0..=127`).
	seen_programs:  [bool; 128],
	/// Copyright notice (`FF 02`).
	copyright:      Option<String>,
	/// Per-track metadata lines (`FF 03` track name, `FF 04` instrument name).
	track_meta:     Vec<(usize, String)>,
	/// General text meta events (`FF 01`).
	text_events:    Vec<String>,
}

impl Default for ParseState {
	fn default() -> Self {
		Self {
			tracks_parsed:  0,
			total_events:   0,
			track_ticks:    Vec::new(),
			tempo_events:   Vec::new(),
			time_signature: None,
			key_signature:  None,
			note_count:     0,
			channels_mask:  0,
			instruments:    Vec::new(),
			seen_programs:  [false; 128],
			copyright:      None,
			track_meta:     Vec::new(),
			text_events:    Vec::new(),
		}
	}
}

/// Parses one `MTrk` chunk payload into `state`.
fn parse_track(track: &[u8], track_idx: usize, state: &mut ParseState) {
	let mut pos = 0usize;
	let mut tick = 0u64;
	let mut running_status: Option<u8> = None;
	let mut track_name: Option<String> = None;
	let mut inst_name: Option<String> = None;
	let mut events = 0usize;

	while pos < track.len() && events < MAX_TRACK_EVENTS && state.total_events < MAX_TOTAL_EVENTS {
		let Some(delta) = read_vlq(track, &mut pos) else {
			break;
		};
		tick = tick.saturating_add(u64::from(delta));
		events += 1;
		state.total_events += 1;

		let Some(&byte) = track.get(pos) else {
			break;
		};

		if byte == 0xff {
			// Meta event cancels running status.
			running_status = None;
			pos += 1;
			let Some(&meta_type) = track.get(pos) else {
				break;
			};
			pos += 1;
			let Some(len_u32) = read_vlq(track, &mut pos) else {
				break;
			};
			let len = len_u32 as usize;
			let Some(end) = pos.checked_add(len) else {
				break;
			};
			let Some(payload) = track.get(pos..end) else {
				break;
			};
			pos = end;

			match meta_type {
				0x01 => {
					if state.text_events.len() < MAX_PREVIEW_LINES
						&& let Some(text) = decode_meta_text(payload)
					{
						state.text_events.push(text);
					}
				},
				0x02 => {
					if state.copyright.is_none() {
						state.copyright = decode_meta_text(payload);
					}
				},
				0x03 => {
					if track_name.is_none() {
						track_name = decode_meta_text(payload);
					}
				},
				0x04 => {
					if inst_name.is_none() {
						inst_name = decode_meta_text(payload);
					}
				},
				0x2f => {
					// End of Track.
					break;
				},
				0x51 => {
					if payload.len() == 3 {
						let us = (u32::from(payload[0]) << 16)
							| (u32::from(payload[1]) << 8)
							| u32::from(payload[2]);
						if us > 0 {
							state
								.tempo_events
								.push(TempoEvent { track_idx, tick, us_per_quarter: us });
						}
					}
				},
				0x58 => {
					if state.time_signature.is_none() && payload.len() >= 2 {
						let num = payload[0];
						let den = 1u32 << payload[1].min(15);
						if num > 0 {
							state.time_signature = Some(format!("{num}/{den}"));
						}
					}
				},
				0x59 if state.key_signature.is_none() && payload.len() == 2 => {
					state.key_signature = decode_key_signature(payload[0], payload[1]);
				},
				_ => {},
			}
		} else if byte == 0xf0 || byte == 0xf7 {
			// SysEx event cancels running status.
			running_status = None;
			pos += 1;
			let Some(len_u32) = read_vlq(track, &mut pos) else {
				break;
			};
			let Some(end) = pos.checked_add(len_u32 as usize) else {
				break;
			};
			if end > track.len() {
				break;
			}
			pos = end;
		} else if (0x80..0xf0).contains(&byte) {
			// Channel voice message with explicit status byte.
			running_status = Some(byte);
			pos += 1;
			if !consume_channel_message(track, &mut pos, byte, None, state) {
				break;
			}
		} else if byte < 0x80 {
			// Running status: `byte` is the first data byte.
			let Some(status) = running_status else {
				break;
			};
			pos += 1;
			if !consume_channel_message(track, &mut pos, status, Some(byte), state) {
				break;
			}
		} else {
			// System common / real-time byte (rare in SMF).
			running_status = None;
			pos += 1;
			let skip = match byte {
				0xf1 | 0xf3 => 1,
				0xf2 => 2,
				_ => 0,
			};
			let Some(end) = pos.checked_add(skip) else {
				break;
			};
			if end > track.len() {
				break;
			}
			pos = end;
		}
	}

	state.track_ticks.push(tick);

	if state.track_meta.len() < MAX_PREVIEW_LINES {
		let label = match (track_name, inst_name) {
			(Some(tn), Some(ins)) if tn != ins => Some(format!("{tn} ({ins})")),
			(Some(tn), _) => Some(tn),
			(None, Some(ins)) => Some(ins),
			(None, None) => None,
		};
		if let Some(l) = label {
			state.track_meta.push((track_idx + 1, l));
		}
	}
}

/// Consumes data bytes for one channel voice message (`0x80..=0xef`), updating
/// channel mask, note count and General MIDI program list.
fn consume_channel_message(
	track: &[u8],
	pos: &mut usize,
	status: u8,
	first_data: Option<u8>,
	state: &mut ParseState,
) -> bool {
	let kind = status & 0xf0;
	let channel = status & 0x0f;

	let data1 = if let Some(b) = first_data {
		b
	} else {
		let Some(&b) = track.get(*pos) else {
			return false;
		};
		*pos += 1;
		b
	};

	let needs_two = !matches!(kind, 0xc0 | 0xd0);
	let data2 = if needs_two {
		let Some(&b) = track.get(*pos) else {
			return false;
		};
		*pos += 1;
		b
	} else {
		0
	};

	state.channels_mask |= 1u16 << channel;

	match kind {
		0x90 if data2 > 0 => {
			state.note_count = state.note_count.saturating_add(1);
		},
		0xc0 if channel != 9 => {
			let prog = data1 & 0x7f;
			let idx = usize::from(prog);
			if !state.seen_programs[idx] {
				state.seen_programs[idx] = true;
				state.instruments.push(prog);
			}
		},
		_ => {},
	}
	true
}

/// Integrates tempo changes across ticks to compute total duration (in seconds)
/// and a formatted BPM summary string.
fn compute_timing_summary(
	format: u16,
	timing: Timing,
	state: &ParseState,
) -> (Option<f64>, Option<String>) {
	match timing {
		Timing::Smpte { fps, tpf } => {
			let total_ticks = if format == 2 {
				state
					.track_ticks
					.iter()
					.copied()
					.fold(0u64, u64::saturating_add)
			} else {
				state.track_ticks.iter().copied().max().unwrap_or(0)
			};
			let fps_f = if fps == 29 { 29.97 } else { f64::from(fps) };
			let ticks_per_sec = fps_f * f64::from(tpf);
			let duration = (total_ticks > 0).then_some(total_ticks as f64 / ticks_per_sec);
			(duration, None)
		},
		Timing::Ppq(ppq) => {
			let ppq_f = f64::from(ppq);
			let mut total_us = 0.0f64;
			let mut min_us = u32::MAX;
			let mut max_us = 0u32;

			if format == 2 {
				for (idx, &end_tick) in state.track_ticks.iter().enumerate() {
					let mut events: Vec<(u64, u32)> = state
						.tempo_events
						.iter()
						.filter(|e| e.track_idx == idx)
						.map(|e| (e.tick, e.us_per_quarter))
						.collect();
					events.sort_by_key(|&(t, _)| t);
					let (us, lo, hi) = integrate_ppq_tempos(end_tick, ppq_f, &events);
					total_us += us;
					if lo <= hi {
						min_us = min_us.min(lo);
						max_us = max_us.max(hi);
					}
				}
			} else {
				let max_tick = state.track_ticks.iter().copied().max().unwrap_or(0);
				let mut events: Vec<(u64, u32)> = state
					.tempo_events
					.iter()
					.map(|e| (e.tick, e.us_per_quarter))
					.collect();
				events.sort_by_key(|&(t, _)| t);
				let (us, lo, hi) = integrate_ppq_tempos(max_tick, ppq_f, &events);
				total_us = us;
				if lo <= hi {
					min_us = lo;
					max_us = hi;
				}
			}

			// Fallback tempo when all tracks have zero tick length.
			if min_us > max_us {
				let fallback = state
					.tempo_events
					.first()
					.map_or(DEFAULT_TEMPO_US, |e| e.us_per_quarter);
				min_us = fallback;
				max_us = fallback;
			}

			let duration = (total_us > 0.0).then_some(total_us / 1_000_000.0);
			let tempo = Some(format_tempo_range(min_us, max_us));
			(duration, tempo)
		},
	}
}

/// Integrates sorted `(tick, us_per_quarter)` tempo events over `0..end_tick`
/// and returns `(total_microseconds, min_active_us, max_active_us)`.
fn integrate_ppq_tempos(end_tick: u64, ppq: f64, events: &[(u64, u32)]) -> (f64, u32, u32) {
	let mut cur_tick = 0u64;
	let mut cur_tempo = DEFAULT_TEMPO_US;
	let mut total_us = 0.0f64;
	let mut min_us = u32::MAX;
	let mut max_us = 0u32;

	for &(t, new_tempo) in events {
		if t > end_tick {
			break;
		}
		if t > cur_tick {
			let dt = t - cur_tick;
			total_us += dt as f64 * f64::from(cur_tempo) / ppq;
			min_us = min_us.min(cur_tempo);
			max_us = max_us.max(cur_tempo);
			cur_tick = t;
		}
		cur_tempo = new_tempo;
	}

	if end_tick > cur_tick {
		let dt = end_tick - cur_tick;
		total_us += dt as f64 * f64::from(cur_tempo) / ppq;
		min_us = min_us.min(cur_tempo);
		max_us = max_us.max(cur_tempo);
	}

	(total_us, min_us, max_us)
}

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

/// Formats the SMF format number.
fn format_smf_format(format: u16) -> String {
	match format {
		0 => String::from("SMF 0 (Single Track)"),
		1 => String::from("SMF 1 (Multi-Track)"),
		2 => String::from("SMF 2"),
		other => format!("SMF {other}"),
	}
}

/// Formats `Timing` as `"480 PPQ"` or `"SMPTE 29.97 fps, 40 ticks/frame"`.
fn format_timing(timing: Timing) -> String {
	match timing {
		Timing::Ppq(ppq) => format!("{ppq} PPQ"),
		Timing::Smpte { fps, tpf } => {
			if fps == 29 {
				format!("SMPTE 29.97 fps, {tpf} ticks/frame")
			} else {
				format!("SMPTE {fps} fps, {tpf} ticks/frame")
			}
		},
	}
}

/// Formats a tempo range given minimum and maximum `us_per_quarter` values.
/// Note: smaller `us_per_quarter` means faster BPM.
fn format_tempo_range(min_us: u32, max_us: u32) -> String {
	let lo_bpm = 60_000_000.0 / f64::from(max_us);
	let hi_bpm = 60_000_000.0 / f64::from(min_us);
	let lo_str = format_bpm_number(lo_bpm);
	let hi_str = format_bpm_number(hi_bpm);
	if lo_str == hi_str {
		format!("{lo_str} BPM")
	} else {
		format!("{lo_str}–{hi_str} BPM")
	}
}

/// Formats one BPM value as a whole integer when within `0.05` of an integer,
/// otherwise with one decimal place.
fn format_bpm_number(bpm: f64) -> String {
	let tenths = (bpm * 10.0).round() as u64;
	if tenths.is_multiple_of(10) {
		format!("{}", tenths / 10)
	} else {
		format!("{}.{}", tenths / 10, tenths % 10)
	}
}

/// Formats a duration in seconds as `M:SS` or `H:MM:SS`.
fn format_duration(secs: f64) -> String {
	let total = secs.round() as u64;
	let hours = total / 3600;
	let mins = (total % 3600) / 60;
	let rem = total % 60;
	if hours > 0 {
		format!("{hours}:{mins:02}:{rem:02}")
	} else {
		format!("{mins}:{rem:02}")
	}
}

/// Decodes `FF 59` Key Signature `(sf, mi)` to e.g. `"C major"` or `"A minor"`.
const fn decode_key_signature(sf_byte: u8, mi: u8) -> Option<&'static str> {
	let sf = sf_byte as i8;
	if !matches!(sf, -7..=7) {
		return None;
	}
	let idx = (sf + 7) as usize;
	match mi {
		0 => Some(KEY_MAJOR[idx]),
		1 => Some(KEY_MINOR[idx]),
		_ => None,
	}
}

/// Formats a 16-bit MIDI channel usage mask as compact 1-based ranges (e.g.
/// `"1–4, 10 (Drums)"`), keeping channel 10 distinct with a `(Drums)` suffix.
fn format_channels(mask: u16) -> Option<String> {
	if mask == 0 {
		return None;
	}
	let mut parts: Vec<String> = Vec::new();
	let mut ch = 1u8;
	while ch <= 16 {
		if mask & (1u16 << (ch - 1)) == 0 {
			ch += 1;
			continue;
		}
		if ch == 10 {
			parts.push(String::from("10 (Drums)"));
			ch += 1;
			continue;
		}
		let start = ch;
		let mut end = ch;
		while end < 16 && end + 1 != 10 && mask & (1u16 << end) != 0 {
			end += 1;
		}
		if start == end {
			parts.push(start.to_string());
		} else if end == start + 1 {
			parts.push(format!("{start}, {end}"));
		} else {
			parts.push(format!("{start}–{end}"));
		}
		ch = end + 1;
	}
	Some(parts.join(", "))
}

/// Formats deduplicated General MIDI program numbers into a comma-separated
/// summary list.
fn format_instruments(programs: &[u8]) -> Option<String> {
	if programs.is_empty() {
		return None;
	}
	let shown: Vec<&str> = programs
		.iter()
		.take(MAX_INLINE_INSTRUMENTS)
		.map(|&p| GM_INSTRUMENTS[usize::from(p & 0x7f)])
		.collect();
	if programs.len() > MAX_INLINE_INSTRUMENTS {
		let extra = programs.len() - MAX_INLINE_INSTRUMENTS;
		Some(format!("{}, … (+{extra} more)", shown.join(", ")))
	} else {
		Some(shown.join(", "))
	}
}

/// Builds the monospace `text_preview` from copyright, track/instrument names,
/// and text meta events.
fn build_text_preview(state: &ParseState) -> Option<String> {
	let mut out = String::new();
	let mut lines = 0usize;

	let mut push_line = |line: &str| {
		if lines >= MAX_PREVIEW_LINES || out.len() + line.len() + 1 > MAX_PREVIEW_BYTES {
			return;
		}
		let _ = writeln!(out, "{line}");
		lines += 1;
	};

	if let Some(copy) = state.copyright.as_deref() {
		push_line(&format!("Copyright: {copy}"));
	}
	for (track_no, name) in &state.track_meta {
		push_line(&format!("Track {track_no}: {name}"));
	}
	for text in &state.text_events {
		push_line(text);
	}

	while out.ends_with('\n') {
		out.pop();
	}
	if out.is_empty() { None } else { Some(out) }
}

// ---------------------------------------------------------------------------
// Low-level byte & VLQ readers
// ---------------------------------------------------------------------------

/// Appends one [`FactRow`] to `rows`.
fn push_row(rows: &mut Vec<FactRow>, label: &str, value: impl Into<String>) {
	rows.push(FactRow { label: label.to_owned(), value: value.into() });
}

/// Reads a big-endian `u16` at `offset`.
fn read_u16_be(bytes: &[u8], offset: usize) -> Option<u16> {
	let end = offset.checked_add(2)?;
	let arr: [u8; 2] = bytes.get(offset..end)?.try_into().ok()?;
	Some(u16::from_be_bytes(arr))
}

/// Reads a big-endian `u32` at `offset`.
fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
	let end = offset.checked_add(4)?;
	let arr: [u8; 4] = bytes.get(offset..end)?.try_into().ok()?;
	Some(u32::from_be_bytes(arr))
}

/// Reads a standard MIDI Variable-Length Quantity (`VLQ`, 1–4 bytes).
fn read_vlq(bytes: &[u8], pos: &mut usize) -> Option<u32> {
	let mut val = 0u32;
	for i in 0..4 {
		let b = *bytes.get(*pos)?;
		*pos += 1;
		val = (val << 7) | u32::from(b & 0x7f);
		if b & 0x80 == 0 {
			return Some(val);
		}
		if i == 3 {
			return None;
		}
	}
	None
}

/// Decodes a MIDI meta text payload (`UTF-8` with `Windows-1252` fallback),
/// stripping NULs and control whitespace.
fn decode_meta_text(raw: &[u8]) -> Option<String> {
	let capped = &raw[..raw.len().min(MAX_META_TEXT_BYTES)];
	let decoded = match std::str::from_utf8(capped) {
		Ok(s) => s.to_owned(),
		Err(_) => WINDOWS_1252
			.decode_without_bom_handling(capped)
			.0
			.into_owned(),
	};
	let cleaned: String = decoded
		.chars()
		.map(|c| {
			if c == '\r' || c == '\n' || c == '\t' {
				' '
			} else {
				c
			}
		})
		.filter(|c| !c.is_control())
		.collect();
	let trimmed = cleaned.trim();
	if trimmed.is_empty() {
		None
	} else {
		Some(trimmed.to_owned())
	}
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
	use super::*;

	fn row<'a>(sheet: &'a FactSheet, label: &str) -> Option<&'a str> {
		sheet
			.rows
			.iter()
			.find(|r| r.label == label)
			.map(|r| r.value.as_str())
	}

	fn push_vlq(buf: &mut Vec<u8>, mut val: u32) {
		let mut stack = [0u8; 4];
		let mut n = 0usize;
		stack[n] = (val & 0x7f) as u8;
		n += 1;
		val >>= 7;
		while val > 0 && n < 4 {
			stack[n] = ((val & 0x7f) as u8) | 0x80;
			n += 1;
			val >>= 7;
		}
		for i in (0..n).rev() {
			buf.push(stack[i]);
		}
	}

	fn push_meta(buf: &mut Vec<u8>, delta: u32, meta_type: u8, payload: &[u8]) {
		push_vlq(buf, delta);
		buf.push(0xff);
		buf.push(meta_type);
		push_vlq(buf, payload.len() as u32);
		buf.extend_from_slice(payload);
	}

	fn build_midi(format: u16, division: u16, tracks: &[Vec<u8>]) -> Vec<u8> {
		let mut out = Vec::new();
		out.extend_from_slice(&MIDI_MAGIC);
		out.extend_from_slice(&format.to_be_bytes());
		out.extend_from_slice(&(tracks.len() as u16).to_be_bytes());
		out.extend_from_slice(&division.to_be_bytes());
		for trk in tracks {
			out.extend_from_slice(b"MTrk");
			out.extend_from_slice(&(trk.len() as u32).to_be_bytes());
			out.extend_from_slice(trk);
		}
		out
	}

	#[test]
	fn parses_multi_track_multi_tempo_midi_with_exact_duration() {
		// PPQ = 480.
		// Track 1 (Tempo map):
		//   tick 0:    120 BPM (500_000 us/qn = 0x07a120) -> 0.5 s / quarter
		//   tick 1920:  60 BPM (1_000_000 us/qn = 0x0f4240) -> 1.0 s / quarter
		//   4 quarters at 120 BPM = 2.0 s
		//   8 quarters (ticks 1920..5760) at 60 BPM = 8.0 s
		//   Total duration = 10.0 s ("0:10").
		let mut t0 = Vec::new();
		push_meta(&mut t0, 0, 0x02, b"(C) 2026 Aiden Music");
		push_meta(&mut t0, 0, 0x03, b"Tempo Track");
		push_meta(&mut t0, 0, 0x58, &[4, 2, 24, 8]); // 4/4
		push_meta(&mut t0, 0, 0x59, &[0xfd, 0]); // -3 flats, major = Eb major
		push_meta(&mut t0, 0, 0x51, &[0x07, 0xa1, 0x20]); // 120 BPM at tick 0
		push_meta(&mut t0, 1920, 0x51, &[0x0f, 0x42, 0x40]); // 60 BPM at tick 1920
		push_meta(&mut t0, 0, 0x2f, &[]);

		// Track 2: Piano on ch 1, Violin on ch 2, Synth Bass on ch 3, Flute on ch
		// 4, Drums on ch 10. Uses running status for Note On / Note Off (vel 0).
		let mut t1 = Vec::new();
		push_meta(&mut t1, 0, 0x03, b"Lead & Rhythm");
		push_meta(&mut t1, 0, 0x04, b"Grand Piano");
		push_meta(&mut t1, 0, 0x01, b"Recorded live");
		// Program changes
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0xc0, 0]); // Ch 1: Acoustic Grand Piano
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0xc1, 40]); // Ch 2: Violin
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0xc2, 0]); // Ch 3: Acoustic Grand Piano (duplicate)
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0xc3, 73]); // Ch 4: Flute
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0xc9, 0]); // Ch 10 (Drums): should not add melodic piano
		// Note On ch 1 with running status (2 real notes + 1 velocity-0 note off)
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0x90, 60, 100]); // Note 1 on at tick 0
		push_vlq(&mut t1, 480);
		t1.extend_from_slice(&[60, 0]); // Running status vel 0 (not counted) at tick 480
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[64, 90]); // Note 2 on via running status at tick 480
		// SysEx event cancels running status cleanly
		push_vlq(&mut t1, 0);
		t1.extend_from_slice(&[0xf0, 0x03, 0x7e, 0x7f, 0xf7]);
		// Drum hit on ch 10 at tick 5760 (end of 10.0 s piece)
		push_vlq(&mut t1, 5280);
		t1.extend_from_slice(&[0x99, 36, 110]); // Note 3 on ch 10 at tick 5760
		push_meta(&mut t1, 0, 0x2f, &[]);

		let midi = build_midi(1, 480, &[t0, t1]);
		assert!(sniff_magic(&midi));

		let sheet = extract(Path::new("piece.mid"), &midi).expect("SMF 1 parses");
		assert_eq!(sheet.kind.as_deref(), Some("MIDI Audio"));
		assert_eq!(row(&sheet, "Format"), Some("SMF 1 (Multi-Track)"));
		assert_eq!(row(&sheet, "Tracks"), Some("2"));
		assert_eq!(row(&sheet, "Duration"), Some("0:10"));
		assert_eq!(row(&sheet, "Timing"), Some("480 PPQ"));
		assert_eq!(row(&sheet, "Tempo"), Some("60–120 BPM"));
		assert_eq!(row(&sheet, "Time Signature"), Some("4/4"));
		assert_eq!(row(&sheet, "Key Signature"), Some("Eb major"));
		assert_eq!(row(&sheet, "Notes"), Some("3"));
		assert_eq!(row(&sheet, "Channels"), Some("1–4, 10 (Drums)"));
		assert_eq!(row(&sheet, "Instruments"), Some("Acoustic Grand Piano, Violin, Flute"),);

		let preview = sheet.text_preview.as_deref().expect("text preview present");
		assert!(preview.contains("Copyright: (C) 2026 Aiden Music"));
		assert!(preview.contains("Track 1: Tempo Track"));
		assert!(preview.contains("Track 2: Lead & Rhythm (Grand Piano)"));
		assert!(preview.contains("Recorded live"));
	}

	#[test]
	fn parses_smf0_smpte_and_minor_key_signature() {
		// SMPTE: -25 fps (0xe7), 40 ticks/frame -> 1000 ticks/sec.
		let division = u16::from_be_bytes([(-25i8) as u8, 40]);
		let mut trk = Vec::new();
		push_meta(&mut trk, 0, 0x59, &[0, 1]); // 0 sharps, minor = A minor
		push_vlq(&mut trk, 0);
		trk.extend_from_slice(&[0x90, 69, 80]);
		push_meta(&mut trk, 65_000, 0x2f, &[]); // 65.0 seconds = "1:05"

		let midi = build_midi(0, division, &[trk]);
		let sheet = extract(Path::new("cue.midi"), &midi).expect("SMF 0 SMPTE parses");
		assert_eq!(row(&sheet, "Format"), Some("SMF 0 (Single Track)"));
		assert_eq!(row(&sheet, "Timing"), Some("SMPTE 25 fps, 40 ticks/frame"));
		assert_eq!(row(&sheet, "Duration"), Some("1:05"));
		assert_eq!(row(&sheet, "Tempo"), None);
		assert_eq!(row(&sheet, "Key Signature"), Some("A minor"));
		assert_eq!(row(&sheet, "Notes"), Some("1"));
		assert_eq!(row(&sheet, "Channels"), Some("1"));
	}

	#[test]
	fn handles_truncated_corrupt_and_non_midi_inputs() {
		assert!(!sniff_magic(b""));
		assert!(!sniff_magic(b"MThd\x00\x00\x00\x07"));
		assert!(!sniff_magic(b"RIFF\x00\x00\x00\x00WAVE"));
		assert_eq!(extract(Path::new("empty.mid"), b""), None);
		assert_eq!(extract(Path::new("short.mid"), &MIDI_MAGIC), None);

		// Division = 0 is invalid and rejected cleanly.
		let zero_div = build_midi(0, 0, &[]);
		assert_eq!(extract(Path::new("bad_div.mid"), &zero_div), None);

		// Truncated MTrk claiming 1 GiB length and an invalid 5-byte VLQ degrades
		// safely.
		let mut trunc = Vec::new();
		trunc.extend_from_slice(&MIDI_MAGIC);
		trunc.extend_from_slice(&1u16.to_be_bytes());
		trunc.extend_from_slice(&1u16.to_be_bytes());
		trunc.extend_from_slice(&480u16.to_be_bytes());
		trunc.extend_from_slice(b"MTrk");
		trunc.extend_from_slice(&0x4000_0000u32.to_be_bytes()); // oversized chunk len
		trunc.extend_from_slice(&[0x00, 0x90, 60, 100]); // 1 valid note before corrupt VLQ
		trunc.extend_from_slice(&[0x81, 0x81, 0x81, 0x81, 0x00]); // invalid 5-byte VLQ

		let sheet = extract(Path::new("trunc.mid"), &trunc).expect("truncated midi safe");
		assert_eq!(row(&sheet, "Tracks"), Some("1"));
		assert_eq!(row(&sheet, "Notes"), Some("1"));
	}
}
