//! Deterministic content and per-frame state for every ui-bench case: the
//! byte-for-byte Rust port of `data.js`, which is the contract (see
//! `../SPEC.md`). The AidenKit and GPUI apps include this file as
//! `#[path = "…/shared/data.rs"] mod data;`; it depends on std only. Change
//! both files together: the harness checks every app's `checksum` against
//! `data.js`.

use std::f64::consts::TAU;

/// Window content size in logical pixels, at device scale 1.
pub const WINDOW: (u32, u32) = (1280, 800);

/// Every case, in the order the harness runs them.
pub const CASES: [&str; 6] = ["startup", "list", "list-idiomatic", "text", "grid", "anim"];

/// Frames an animated case runs (`startup`: 0, it idles), or `None` for an
/// unknown case.
pub fn frames(case: &str) -> Option<u32> {
	Some(match case {
		"startup" => 0,
		"list" | "list-idiomatic" | "grid" | "anim" => 600,
		"text" => 360,
		_ => return None,
	})
}

/// Avatar and card backgrounds, indexed `i % 8` (CSS classes `.c0`…`.c7`).
pub const PALETTE: [&str; 8] =
	["#3b82f6", "#22c55e", "#eab308", "#ef4444", "#a855f7", "#06b6d4", "#f97316", "#ec4899"];

/// 128 words; every one starts with an ASCII letter, a few carry Latin-1
/// accents.
pub const WORDS: [&str; 128] = [
	"alpha",
	"anchor",
	"apple",
	"arrow",
	"atlas",
	"autumn",
	"badge",
	"basket",
	"beacon",
	"bird",
	"blossom",
	"border",
	"bridge",
	"bright",
	"buffer",
	"cabin",
	"café",
	"canvas",
	"carbon",
	"castle",
	"cedar",
	"channel",
	"circle",
	"cloud",
	"cobalt",
	"comet",
	"copper",
	"coral",
	"cotton",
	"crystal",
	"delta",
	"desert",
	"déjà",
	"ember",
	"engine",
	"falcon",
	"façade",
	"feather",
	"fern",
	"field",
	"flame",
	"forest",
	"frame",
	"garden",
	"glacier",
	"glass",
	"granite",
	"harbor",
	"hazel",
	"horizon",
	"island",
	"ivory",
	"jalapeño",
	"jasmine",
	"kernel",
	"kettle",
	"lantern",
	"layer",
	"lemon",
	"linen",
	"lotus",
	"magnet",
	"maple",
	"marble",
	"meadow",
	"mirror",
	"motion",
	"naïve",
	"needle",
	"nickel",
	"north",
	"oasis",
	"ocean",
	"olive",
	"orbit",
	"paper",
	"pebble",
	"pepper",
	"piñata",
	"pixel",
	"planet",
	"prism",
	"quartz",
	"quiet",
	"rabbit",
	"raven",
	"résumé",
	"ribbon",
	"river",
	"rocket",
	"saddle",
	"scarlet",
	"shadow",
	"signal",
	"silver",
	"sketch",
	"socket",
	"spark",
	"spiral",
	"aiden",
	"stone",
	"summer",
	"tangle",
	"thread",
	"thunder",
	"timber",
	"tower",
	"travel",
	"tulip",
	"umbra",
	"valley",
	"velvet",
	"vessel",
	"violet",
	"walnut",
	"willow",
	"window",
	"winter",
	"wonder",
	"yarrow",
	"zenith",
	"zephyr",
	"marrow",
	"lattice",
	"compass",
	"harvest",
	"meridian",
	"cascade",
];

/// mulberry32: the only randomness any case uses.
pub struct Rng(u32);

impl Rng {
	/// A generator at `seed`.
	pub const fn new(seed: u32) -> Self {
		Self(seed)
	}

	/// Next value in `[0, 2^32)`.
	pub const fn u32(&mut self) -> u32 {
		self.0 = self.0.wrapping_add(0x6d2b_79f5);
		let mut t = self.0;
		t = (t ^ (t >> 15)).wrapping_mul(t | 1);
		t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
		t ^ (t >> 14)
	}

	/// Integer in `[0, n)`.
	pub const fn int(&mut self, n: u32) -> u32 {
		((self.u32() as u64 * n as u64) >> 32) as u32
	}

	/// A random entry of [`WORDS`].
	pub const fn word(&mut self) -> &'static str {
		WORDS[self.int(WORDS.len() as u32) as usize]
	}

	/// `n` words joined by single spaces.
	pub fn words(&mut self, n: u32) -> String {
		let mut out = String::new();
		for i in 0..n {
			if i > 0 {
				out.push(' ');
			}
			out.push_str(self.word());
		}
		out
	}
}

/// Uppercases the first (always ASCII) letter.
pub fn cap(word: &str) -> String {
	let mut out = word.to_owned();
	out[..1].make_ascii_uppercase();
	out
}

fn pad2(n: u32) -> String {
	format!("{n:02}")
}

// ── startup: a settings page ─────────────────────────────────────────────────

/// Sidebar entries; the first is `.active`.
pub const NAV: [&str; 12] = [
	"General",
	"Appearance",
	"Keyboard",
	"Profiles",
	"Terminal",
	"Editor",
	"Git",
	"Agents",
	"Plugins",
	"Network",
	"Privacy",
	"About",
];
/// Section titles of the settings page.
pub const SECTIONS: [&str; 4] = ["Window", "Text", "Behavior", "Advanced"];
/// Settings rows under each section.
pub const SETTINGS_PER_SECTION: u32 = 6;

/// The settings page of `startup`.
pub struct Startup {
	/// Titlebar text.
	pub title:    &'static str,
	/// Sidebar entries ([`NAV`]).
	pub nav:      [&'static str; 12],
	/// Content sections in order.
	pub sections: Vec<Section>,
}

/// One titled group of settings rows.
pub struct Section {
	/// Section heading.
	pub title:    &'static str,
	/// Its rows.
	pub settings: Vec<Setting>,
}

/// One settings row: label, description and a toggle.
pub struct Setting {
	/// Row label.
	pub label: String,
	/// Muted description under the label.
	pub desc:  String,
	/// Whether the toggle is `.on`.
	pub on:    bool,
}

/// Builds the `startup` page.
pub fn startup() -> Startup {
	let mut rng = Rng::new(7);
	let sections = SECTIONS
		.iter()
		.enumerate()
		.map(|(s, &title)| Section {
			title,
			settings: (0..SETTINGS_PER_SECTION)
				.map(|j| Setting {
					label: format!("{title} option {}", j + 1),
					desc:  cap(&rng.words(8)),
					on:    (s as u32 * SETTINGS_PER_SECTION + j).is_multiple_of(3),
				})
				.collect(),
		})
		.collect();
	Startup { title: "Settings", nav: NAV, sections }
}

// ── list / list-idiomatic: 10,000 rows scrolled 120 px per frame ────────────

/// Rows in the list.
pub const LIST_ROWS: u32 = 10_000;
/// Row height in px.
pub const ROW_HEIGHT: u32 = 56;
/// Scroll distance per frame in px.
pub const SCROLL_PER_FRAME: u32 = 120;
/// Badge texts; every third row carries one.
pub const BADGES: [&str; 6] = ["new", "urgent", "review", "draft", "merged", "stale"];

/// One list row.
pub struct Row {
	/// Two uppercase letters in the avatar.
	pub initials: String,
	/// Bold first line.
	pub title:    String,
	/// Muted second line, ellipsized.
	pub sub:      String,
	/// Pill on every third row.
	pub badge:    Option<&'static str>,
	/// `HH:MM` at the trailing edge.
	pub time:     String,
	/// Avatar background index into [`PALETTE`].
	pub color:    usize,
}

/// Builds the 10,000 rows of `list` and `list-idiomatic`.
pub fn list() -> Vec<Row> {
	let mut rng = Rng::new(42);
	(0..LIST_ROWS)
		.map(|i| {
			let a = rng.word();
			let b = rng.word();
			let n = 10 + rng.int(20);
			let sub = rng.words(n);
			let hh = rng.int(24);
			let mm = rng.int(60);
			let badge = i
				.is_multiple_of(3)
				.then(|| BADGES[rng.int(BADGES.len() as u32) as usize]);
			let mut initials = String::with_capacity(2);
			initials.push(a.as_bytes()[0].to_ascii_uppercase() as char);
			initials.push(b.as_bytes()[0].to_ascii_uppercase() as char);
			Row {
				initials,
				title: format!("{} {}", cap(a), cap(b)),
				sub,
				badge,
				time: format!("{}:{}", pad2(hh), pad2(mm)),
				color: (i % 8) as usize,
			}
		})
		.collect()
}

/// Scroll offset (px) of the list at frame `k`; 600 frames reach 72,000 of
/// its 560,000 px.
pub const fn list_scroll(k: u32) -> u32 {
	k * SCROLL_PER_FRAME
}

// ── text: ~18,000 words of styled prose reflowed to a new width every frame ──

/// Sections in the document.
pub const TEXT_SECTIONS: u32 = 60;
/// Paragraphs per section.
pub const TEXT_PARAGRAPHS: u32 = 5;

/// How a run of a paragraph is styled (CSS classes `.bold`, `.italic`,
/// `.code`; plain runs are bare text).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
	/// Unstyled text, including the spaces and periods between words.
	Plain,
	/// One bold word.
	Bold,
	/// One italic word.
	Italic,
	/// One code-styled word.
	Code,
}

/// A styled run of a paragraph.
pub struct Run {
	/// Its style.
	pub style: Style,
	/// Its text.
	pub text:  String,
}

/// A heading and its paragraphs.
pub struct DocSection {
	/// `N. Words…`.
	pub heading:    String,
	/// Paragraphs, each a list of runs.
	pub paragraphs: Vec<Vec<Run>>,
}

/// Builds the `text` document.
pub fn text() -> Vec<DocSection> {
	let mut rng = Rng::new(1234);
	(0..TEXT_SECTIONS)
		.map(|s| {
			let heading_words = 3 + rng.int(4);
			let heading = format!("{}. {}", s + 1, cap(&rng.words(heading_words)));
			let paragraphs = (0..TEXT_PARAGRAPHS).map(|_| paragraph(&mut rng)).collect();
			DocSection { heading, paragraphs }
		})
		.collect()
}

fn paragraph(rng: &mut Rng) -> Vec<Run> {
	fn plain(runs: &mut Vec<Run>, text: &str) {
		if text.is_empty() {
			return;
		}
		match runs.last_mut() {
			Some(last) if last.style == Style::Plain => last.text.push_str(text),
			_ => runs.push(Run { style: Style::Plain, text: text.to_owned() }),
		}
	}
	let n = 40 + rng.int(41);
	let mut runs = Vec::new();
	for j in 0..n {
		let word = rng.word();
		let roll = rng.int(100);
		let word = if j % 12 == 0 {
			cap(word)
		} else {
			word.to_owned()
		};
		let end = if j % 12 == 11 || j == n - 1 { "." } else { "" };
		let sep = if j == n - 1 { "" } else { " " };
		let style = match roll {
			0..6 => Style::Bold,
			6..12 => Style::Italic,
			12..16 => Style::Code,
			_ => Style::Plain,
		};
		if style == Style::Plain {
			plain(&mut runs, &format!("{word}{end}{sep}"));
		} else {
			runs.push(Run { style, text: word });
			plain(&mut runs, &format!("{end}{sep}"));
		}
	}
	runs
}

/// Document width (px) at frame `k`: 480 → 800 → 480 over 120 frames.
pub fn text_width(k: u32) -> u32 {
	480 + (320.0 * (1.0 - (TAU * f64::from(k) / 120.0).cos()) / 2.0).round() as u32
}

// ── grid: 640 ticker cells, 160 updates per frame ───────────────────────────

/// Rows of cells (below the header row).
pub const GRID_ROWS: u32 = 40;
/// Columns.
pub const GRID_COLS: u32 = 16;
/// Cell updates per frame (indices may repeat).
pub const GRID_UPDATES: u32 = 160;
/// Column headers `A`…`P`.
pub const GRID_HEAD: [&str; 16] =
	["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P"];

/// A cell's text: integer cents as `D.CC`.
pub fn cents(c: u32) -> String {
	format!("{}.{}", c / 100, pad2(c % 100))
}

/// Ticker state, row-major.
pub struct Grid {
	/// Each cell's value in cents.
	pub cents: Vec<u32>,
	/// 0 (no class), 1 (`.up`) or -1 (`.down`).
	pub dirs:  Vec<i8>,
}

/// The ticker's initial state.
pub fn grid() -> Grid {
	let mut rng = Rng::new(12345);
	let len = (GRID_ROWS * GRID_COLS) as usize;
	let cents = (0..len).map(|_| 10_000 + rng.int(90_000)).collect();
	Grid { cents, dirs: vec![0; len] }
}

impl Grid {
	/// Applies frame `k`'s updates and replaces `changed` with the touched cell
	/// indices in order (may repeat).
	pub fn step(&mut self, k: u32, changed: &mut Vec<usize>) {
		let mut rng = Rng::new(1000 + k);
		changed.clear();
		for _ in 0..GRID_UPDATES {
			let idx = rng.int(GRID_ROWS * GRID_COLS) as usize;
			let delta = rng.int(201) as i32 - 100;
			self.cents[idx] = (self.cents[idx] as i32 + delta).max(100) as u32;
			self.dirs[idx] = if delta >= 0 { 1 } else { -1 };
			changed.push(idx);
		}
	}
}

// ── anim: 1,000 cards on Lissajous paths ────────────────────────────────────

/// Cards on the stage.
pub const CARDS: u32 = 1000;
/// Card width in px.
pub const CARD_W: f64 = 72.0;
/// Card height in px.
pub const CARD_H: f64 = 44.0;

/// Card `i`'s text.
pub fn card_label(i: u32) -> String {
	format!("#{i}")
}

/// A card's top-left offset (px, in the 1280×800 stage) and opacity.
pub struct Pose {
	/// Left offset.
	pub x:       f64,
	/// Top offset.
	pub y:       f64,
	/// Opacity in `[0.1, 1]`.
	pub opacity: f64,
}

/// Card `i`'s pose at frame `k`.
pub fn anim_pose(i: u32, k: u32) -> Pose {
	let t = f64::from(k) / 60.0;
	let i = f64::from(i);
	Pose {
		x:       (f64::from(WINDOW.0) - CARD_W) / 2.0 * (1.0 + (1.3 * t + i * 0.61).sin()),
		y:       (f64::from(WINDOW.1) - CARD_H) / 2.0 * (1.0 + (1.7 * t + i * 0.37).sin()),
		opacity: 0.45f64.mul_add((2.1 * t + i * 0.13).sin(), 0.55),
	}
}

// ── checksums ────────────────────────────────────────────────────────────────

/// Every text string a case shows, in document order, or `None` for an
/// unknown case.
pub fn texts(case: &str) -> Option<Vec<String>> {
	let mut out = Vec::new();
	match case {
		"startup" => {
			let d = startup();
			out.push(d.title.to_owned());
			out.extend(d.nav.iter().map(|&s| s.to_owned()));
			for s in d.sections {
				out.push(s.title.to_owned());
				for x in s.settings {
					out.push(x.label);
					out.push(x.desc);
				}
			}
		},
		"list" | "list-idiomatic" => {
			for r in list() {
				out.push(r.initials);
				out.push(r.title);
				out.push(r.sub);
				out.extend(r.badge.map(str::to_owned));
				out.push(r.time);
			}
		},
		"text" => {
			for s in text() {
				out.push(s.heading);
				out.extend(s.paragraphs.into_iter().flatten().map(|r| r.text));
			}
		},
		"grid" => {
			out.extend(GRID_HEAD.iter().map(|&s| s.to_owned()));
			out.extend(grid().cents.into_iter().map(cents));
		},
		"anim" => out.extend((0..CARDS).map(card_label)),
		_ => return None,
	}
	Some(out)
}

/// FNV-1a (32-bit) over each string's UTF-8 bytes followed by `\n`, as 8
/// lowercase hex digits.
pub fn fnv1a<S: AsRef<str>>(strings: impl IntoIterator<Item = S>) -> String {
	let mut h: u32 = 0x811c_9dc5;
	for s in strings {
		for &b in s.as_ref().as_bytes().iter().chain(b"\n") {
			h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
		}
	}
	format!("{h:08x}")
}

/// What an app reports as `checksum` in its `ready` event, or `None` for an
/// unknown case.
pub fn checksum(case: &str) -> Option<String> {
	texts(case).map(fnv1a)
}

/// What the grid app reports as `final` in its `done` event: every cell's text
/// after `frames` frames.
pub fn grid_final_checksum(frames: u32) -> String {
	let mut state = grid();
	let mut changed = Vec::new();
	for k in 0..frames {
		state.step(k, &mut changed);
	}
	fnv1a(state.cents.into_iter().map(cents))
}
