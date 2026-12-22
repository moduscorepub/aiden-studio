//! Repositories headless runs and goldens stage: the default one a headless
//! git block opens ([`repo`]) and the media changes `git open media`
//! compares ([`media`]).
//!
//! All are built with a pinned identity, pinned dates and neither the
//! user's git configuration (hooks, signing, default branch) nor an
//! enclosing repository's environment, so their commit ids are the same on
//! every machine.

use std::{
	path::{Path, PathBuf},
	process::Command,
};

use aiden_math::{Vec2, Vec3};

/// Unix time a build's clock starts at (2026-01-05 09:00 UTC).
const EPOCH: i64 = 1_767_603_600;

/// Seconds a build's clock advances per git call.
const TICK: i64 = 5_400;

/// Author of [`media`]'s commits.
const AIDEN: &str = "Aiden <aiden@localhost>";
/// An author of [`repo`]'s commits.
const ADA: &str = "Ada Lovelace <ada@example.com>";
/// An author of [`repo`]'s commits.
const GRACE: &str = "Grace Hopper <grace@example.com>";
/// An author of [`repo`]'s commits.
const ALAN: &str = "Alan Turing <alan@example.com>";

/// The repository headless git blocks open by default, `dir/orbit`; returns
/// its worktree root.
///
/// `orbit`, a small Rust library (see [`build`]), is built the first time
/// it is asked for in `dir` (the session's own scratch directory, so no run
/// sees what another one did to it); later calls return it as the session
/// left it.
///
/// # Errors
/// The build failed (git missing or failing, `dir` not writable).
pub fn repo(dir: &Path) -> Result<PathBuf, String> {
	let root = dir.join("orbit");
	if !root.exists() {
		build(dir).map_err(|error| {
			// A partial build would pass for a whole one next time.
			let _ = std::fs::remove_dir_all(&root);
			let _ = std::fs::remove_dir_all(dir.join("origin.git"));
			format!("building the fixture repository: {error}")
		})?;
	}
	Ok(root)
}

/// Builds `orbit` in `dir/orbit`, with a bare `dir/origin.git` as its
/// `origin`: commits by three authors, `feature/lanes` merged and
/// `fix/long-subjects` not, tags `v0.1.0` and `v0.2.0`, `main` two commits
/// ahead of `origin/main`, one stash, and a staged (`src/lib.rs`), an
/// unstaged (`src/graph.rs`: a long line, a formatting-only hunk) and an
/// untracked (`src/palette.rs`) change.
fn build(dir: &Path) -> Result<(), String> {
	let mut b = Build::init(dir.join("orbit"))?;
	b.write("README.md", README)?;
	b.write("Cargo.toml", CARGO)?;
	b.write("src/lib.rs", "//! Orbit: a tiny commit-graph library.\n")?;
	b.commit(ADA, "Start orbit, a tiny commit-graph library")?;
	b.write("src/lib.rs", "//! Orbit: a tiny commit-graph library.\n\npub mod graph;\n")?;
	b.write("src/graph.rs", GRAPH)?;
	b.commit(GRACE, "Lay out commits in lanes")?;
	b.write("src/lib.rs", LIB)?;
	b.write("src/search.rs", SEARCH)?;
	b.commit(ADA, "Search commit subjects")?;
	b.git(&["tag", "-a", "v0.1.0", "-m", "First release"])?;
	b.git(&["checkout", "-q", "-b", "feature/lanes"])?;
	b.write("src/graph.rs", &[GRAPH, LANE_COLORS].concat())?;
	b.commit(ALAN, "Color lanes by branch")?;
	b.write("src/graph.rs", &[GRAPH, LANE_COLORS, COLOR_CACHE].concat())?;
	b.commit(ALAN, "Cache lane colors between frames")?;
	b.git(&["checkout", "-q", "main"])?;
	b.write("src/search.rs", SEARCH_ANY_CASE)?;
	b.commit(GRACE, "Fix case-insensitive search of subjects")?;
	b.git(&["merge", "-q", "--no-ff", "--no-edit", "feature/lanes"])?;
	b.write("docs/guide.md", GUIDE)?;
	b.commit(ADA, "Document the search syntax")?;
	b.git(&["init", "-q", "--bare", "../origin.git"])?;
	b.git(&["remote", "add", "origin", "../origin.git"])?;
	b.git(&["tag", "-a", "v0.2.0", "-m", "Lanes and search"])?;
	// The tags too: a fetch pruning tags must not delete them.
	b.git(&["push", "-q", "-u", "--tags", "origin", "main", "feature/lanes"])?;
	b.write("src/graph.rs", &[GRAPH_FAST, LANE_COLORS, COLOR_CACHE].concat())?;
	b.commit(GRACE, "Speed up layout for deep histories")?;
	b.git(&["checkout", "-q", "-b", "fix/long-subjects"])?;
	b.write("src/lib.rs", LIB_DETAIL)?;
	b.write("src/detail.rs", DETAIL)?;
	b.commit(ALAN, "Wrap long subjects in the detail pane")?;
	b.git(&["checkout", "-q", "main"])?;
	b.write("docs/guide.md", &[GUIDE, GUIDE_LANES].concat())?;
	b.commit(ADA, "Explain lane colors")?;
	b.write("src/search.rs", &[SEARCH_ANY_CASE, SEARCH_FUZZY].concat())?;
	b.git(&["stash", "push", "-q", "-m", "Try fuzzy matching"])?;
	b.write("src/lib.rs", &[LIB, "\npub use graph::{layout, Place};\n"].concat())?;
	b.git(&["add", "src/lib.rs"])?;
	b.write("src/graph.rs", GRAPH_EDITED)?;
	b.write("src/palette.rs", PALETTE)
}

/// `git open media`'s repository, `dir/brand-kit`, built the first time it
/// is asked for in `dir` as [`repo`] is; returns its root, resolved (as git
/// reports repository roots).
///
/// # Errors
/// The build failed (git missing or failing, `dir` not writable).
pub fn media(dir: &Path) -> Result<PathBuf, String> {
	let root = dir.join("brand-kit");
	if !root.exists() {
		build_media(dir).map_err(|error| {
			let _ = std::fs::remove_dir_all(&root);
			format!("building the image fixture: {error}")
		})?;
	}
	Ok(root.canonicalize().unwrap_or(root))
}

/// Builds [`media`]'s repository in `dir/brand-kit`; returns its root.
///
/// It commits a 480 × 320 PNG badge (`assets/badge.png`: a rounded card
/// with transparent corners, a blue gradient and a disc), an SVG mark
/// (`icons/mark.svg`) and a binary STL stand (`models/stand.stl`: a slab),
/// then leaves all three changed in the working tree: the badge recolored
/// with its disc moved, the mark's shape redrawn, the stand grown an
/// upright and a lip.
fn build_media(dir: &Path) -> Result<PathBuf, String> {
	let mut b = Build::init(dir.join("brand-kit"))?;
	b.write("README.md", "# Brand kit\n\nBadges and marks.\n")?;
	b.write("assets/badge.png", &badge([[59, 108, 255], [68, 207, 255]], Vec2::new(340.0, 150.0)))?;
	b.write("icons/mark.svg", MARK_OLD)?;
	b.write("models/stand.stl", &stl(&STAND_OLD))?;
	b.commit(AIDEN, "Add the badge, the mark and the stand")?;
	b.write("assets/badge.png", &badge([[124, 58, 237], [255, 138, 76]], Vec2::new(150.0, 170.0)))?;
	b.write("icons/mark.svg", MARK_NEW)?;
	b.write("models/stand.stl", &stl(&STAND_NEW))?;
	Ok(b.root)
}

/// [`media`]'s committed stand: one slab (`lo`, `hi` corners in mm).
const STAND_OLD: [[Vec3; 2]; 1] = [[Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 6.0)]];

/// [`media`]'s changed stand: the slab, an upright at its back and a lip
/// at its front.
const STAND_NEW: [[Vec3; 2]; 3] = [
	[Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 6.0)],
	[Vec3::new(0.0, 30.0, 6.0), Vec3::new(60.0, 40.0, 50.0)],
	[Vec3::new(0.0, 0.0, 6.0), Vec3::new(60.0, 4.0, 12.0)],
];

/// A binary STL of axis-aligned `boxes` (`lo`, `hi` corners): an 80-byte
/// header (not starting `solid`, which would read as ASCII), the triangle
/// count, then 12 outward-facing triangles per box.
fn stl(boxes: &[[Vec3; 2]]) -> Vec<u8> {
	let mut out = Vec::with_capacity(84 + boxes.len() * 12 * 50);
	let mut header = [b' '; 80];
	let name = b"brand-kit stand";
	header[..name.len()].copy_from_slice(name);
	out.extend_from_slice(&header);
	let count = u32::try_from(boxes.len() * 12).expect("a few boxes");
	out.extend_from_slice(&count.to_le_bytes());
	for &[lo, hi] in boxes {
		let (x0, y0, z0) = (lo.x, lo.y, lo.z);
		let (x1, y1, z1) = (hi.x, hi.y, hi.z);
		let corner = |i: usize| {
			Vec3::new(
				if i & 1 == 0 { x0 } else { x1 },
				if i & 2 == 0 { y0 } else { y1 },
				if i & 4 == 0 { z0 } else { z1 },
			)
		};
		// Each face: its normal and its corners counter-clockwise from outside.
		let faces: [(Vec3, [usize; 4]); 6] = [
			(Vec3::new(-1.0, 0.0, 0.0), [0, 4, 6, 2]),
			(Vec3::new(1.0, 0.0, 0.0), [1, 3, 7, 5]),
			(Vec3::new(0.0, -1.0, 0.0), [0, 1, 5, 4]),
			(Vec3::new(0.0, 1.0, 0.0), [2, 6, 7, 3]),
			(Vec3::new(0.0, 0.0, -1.0), [0, 2, 3, 1]),
			(Vec3::new(0.0, 0.0, 1.0), [4, 5, 7, 6]),
		];
		for (normal, [a, b, c, d]) in faces {
			for tri in [[a, b, c], [a, c, d]] {
				for v in normal
					.to_array()
					.into_iter()
					.chain(tri.into_iter().map(corner).flat_map(|c| c.to_array()))
				{
					out.extend_from_slice(&v.to_le_bytes());
				}
				out.extend_from_slice(&0_u16.to_le_bytes());
			}
		}
	}
	out
}

/// [`media`]'s PNG badge: a 480 × 320 card with 56 px rounded (transparent,
/// antialiased) corners, a diagonal gradient from `from` to `to` and a
/// white disc of radius 72 centered at `disc`.
fn badge(colors: [[u8; 3]; 2], disc: Vec2) -> Vec<u8> {
	const W: u16 = 480;
	const H: u16 = 320;
	const R: f32 = 56.0;
	let (wf, hf) = (f32::from(W), f32::from(H));
	let mut pixels = Vec::with_capacity(usize::from(W) * usize::from(H));
	for y in 0..H {
		for x in 0..W {
			let (px, py) = (f32::from(x) + 0.5, f32::from(y) + 0.5);
			// Signed distance past the rounded rectangle's edge, for coverage.
			let (dx, dy) =
				((px - wf / 2.0).abs() - (wf / 2.0 - R), (py - hf / 2.0).abs() - (hf / 2.0 - R));
			let outside = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - R;
			let alpha = (0.5 - outside).clamp(0.0, 1.0);
			let t = f32::midpoint(px / wf, py / hf);
			let mut rgb = [0, 1, 2].map(|i| {
				f32::from(colors[0][i]) + (f32::from(colors[1][i]) - f32::from(colors[0][i])) * t
			});
			let d = (px - disc.x).hypot(py - disc.y) - 72.0;
			let white = (0.5 - d).clamp(0.0, 1.0) * 0.92;
			for c in &mut rgb {
				*c += (255.0 - *c) * white;
			}
			#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "0–255")]
			let [r, g, b, a] = [rgb[0], rgb[1], rgb[2], alpha * 255.0].map(|v| v.round() as u8);
			pixels.push(aiden_color::Rgba8([r, g, b, a]));
		}
	}
	let mut png = Vec::new();
	aiden_image::encode_png(W.into(), H.into(), &pixels, &mut png).expect("encoding to memory");
	png
}

/// [`media`]'s committed SVG mark.
const MARK_OLD: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="0 0 96 96">
  <rect x="8" y="8" width="80" height="80" rx="20" fill="#3b6cff"/>
  <path d="M30 62 L48 30 L66 62 Z" fill="#fff"/>
</svg>
"##;

/// [`media`]'s redrawn SVG mark.
const MARK_NEW: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="96" viewBox="0 0 96 96">
  <rect x="8" y="8" width="80" height="80" rx="40" fill="#7c3aed"/>
  <circle cx="48" cy="48" r="18" fill="#fff"/>
  <circle cx="48" cy="48" r="8" fill="#ff8a4c"/>
</svg>
"##;

/// A repository being built, on a clock that advances [`TICK`] per git call.
struct Build {
	/// The worktree.
	root: PathBuf,
	/// Unix time of the last git call.
	at:   i64,
}

impl Build {
	/// Creates `root` and an empty repository in it, configured with
	/// [`AIDEN`]'s identity and signing off: what a scenario commits, merges
	/// or stashes there works without a user's configuration (a fresh home
	/// has no identity) and comes out the same whatever it holds.
	fn init(root: PathBuf) -> Result<Self, String> {
		std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
		let mut b = Self { root, at: EPOCH };
		b.git(&["init", "-q"])?;
		for (key, value) in [
			("user.name", "Aiden"),
			("user.email", "aiden@localhost"),
			("commit.gpgsign", "false"),
			("tag.gpgsign", "false"),
		] {
			// Off the build's clock: configuration dates nothing.
			git(&b.root, b.at, &["config", key, value])?;
		}
		Ok(b)
	}

	/// Writes `text` to the worktree-relative `path`, creating its parents.
	fn write(&self, path: &str, text: &(impl AsRef<[u8]> + ?Sized)) -> Result<(), String> {
		let path = self.root.join(path);
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
		}
		std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
	}

	/// Runs `git args` in the worktree, the clock advanced.
	fn git(&mut self, args: &[&str]) -> Result<(), String> {
		self.at += TICK;
		git(&self.root, self.at, args)
	}

	/// Stages everything and commits it as `author` (`Name <email>`).
	fn commit(&mut self, author: &str, message: &str) -> Result<(), String> {
		self.git(&["add", "-A"])?;
		self.git(&["commit", "-q", "--author", author, "-m", message])
	}
}

/// Runs `git args` in `cwd` as [`AIDEN`], author and committer dated `at`
/// (Unix seconds), without the system or global configuration or an
/// enclosing repository's environment.
fn git(cwd: &Path, at: i64, args: &[&str]) -> Result<(), String> {
	let date = format!("@{at} +0000");
	let out = Command::new("git")
		.args(["-c", "user.name=Aiden", "-c", "user.email=aiden@localhost"])
		.args(["-c", "init.defaultBranch=main", "-c", "commit.gpgsign=false"])
		.args(["-c", "tag.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
		.args(args)
		.current_dir(cwd)
		.env("GIT_AUTHOR_DATE", &date)
		.env("GIT_COMMITTER_DATE", &date)
		.env("GIT_CONFIG_NOSYSTEM", "1")
		.env("GIT_CONFIG_GLOBAL", "/dev/null")
		.env_remove("GIT_DIR")
		.env_remove("GIT_WORK_TREE")
		.env_remove("GIT_INDEX_FILE")
		.output()
		.map_err(|e| format!("git: {e}"))?;
	out.status.success().ok_or_else(|| {
		format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())
	})
}

/// `orbit`'s `README.md`.
const README: &str = r"# Orbit

A tiny commit-graph library: lanes, colors and search for drawing git
history.

    let places = orbit::graph::layout(&parents);
";

/// `orbit`'s `Cargo.toml`.
const CARGO: &str = r#"[package]
name = "orbit"
version = "0.2.0"
edition = "2021"
"#;

/// `orbit`'s `src/lib.rs` once search landed.
const LIB: &str = r"//! Orbit: a tiny commit-graph library.

pub mod graph;
pub mod search;
";

/// `orbit`'s `src/lib.rs` on `fix/long-subjects`.
const LIB_DETAIL: &str = r"//! Orbit: a tiny commit-graph library.

pub mod detail;
pub mod graph;
pub mod search;
";

/// `src/graph.rs` as first committed.
const GRAPH: &str = r"//! Lane layout for the commit graph.

/// A commit's place in the graph: its row (newest first) and lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub lane: usize,
}

/// Assigns every commit a lane; a commit continues its first child's lane.
pub fn layout(parents: &[Vec<usize>]) -> Vec<Place> {
    let mut lanes: Vec<Option<usize>> = Vec::new();
    let mut places = Vec::with_capacity(parents.len());
    for (row, ps) in parents.iter().enumerate() {
        let lane = lanes.iter().position(|l| *l == Some(row)).unwrap_or(lanes.len());
        if lane == lanes.len() {
            lanes.push(None);
        }
        lanes[lane] = ps.first().copied();
        lanes.extend(ps.iter().skip(1).map(|&p| Some(p)));
        places.push(Place { row, lane });
    }
    places
}
";

/// `src/graph.rs` from `Speed up layout for deep histories` on, before
/// [`LANE_COLORS`] and [`COLOR_CACHE`].
const GRAPH_FAST: &str = r"//! Lane layout for the commit graph.

use std::collections::HashMap;

/// A commit's place in the graph: its row (newest first) and lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub lane: usize,
}

/// Assigns every commit a lane; a commit continues its first child's lane.
pub fn layout(parents: &[Vec<usize>]) -> Vec<Place> {
    // Row → the lane waiting for it: one lookup per row instead of a scan.
    let mut waiting: HashMap<usize, usize> = HashMap::new();
    let mut width = 0;
    let mut places = Vec::with_capacity(parents.len());
    for (row, ps) in parents.iter().enumerate() {
        let lane = waiting.remove(&row).unwrap_or(width);
        width = width.max(lane + 1);
        for (i, &p) in ps.iter().enumerate() {
            let next = if i == 0 { lane } else { width + i - 1 };
            waiting.entry(p).or_insert(next);
        }
        width += ps.len().saturating_sub(1);
        places.push(Place { row, lane });
    }
    places
}
";

/// What `Color lanes by branch` appends to `src/graph.rs`.
const LANE_COLORS: &str = r"
/// The colors lanes cycle through.
pub const COLORS: [u32; 6] = [0x4f8cff, 0x2fbf71, 0xf5a524, 0xe5484d, 0x8e4ec6, 0x12a594];

/// The color of `lane`.
pub fn color(lane: usize) -> u32 {
    COLORS[lane % COLORS.len()]
}
";

/// What `Cache lane colors between frames` appends to `src/graph.rs`.
const COLOR_CACHE: &str = r"
/// Every place's color, computed once per layout rather than every frame.
pub fn colors(places: &[Place]) -> Vec<u32> {
    places.iter().map(|p| color(p.lane)).collect()
}
";

/// `src/graph.rs` as edited in the worktree: a long first line, merges
/// marked, the colors reflowed (formatting only) and a new function.
const GRAPH_EDITED: &str = r"//! Lane layout for the commit graph: every commit gets a row (newest first) and a lane, a commit continues its first child's lane, and each merge opens lanes to the right of the ones in use, so branches read left to right from the oldest.

use std::collections::HashMap;

/// A commit's place in the graph: its row (newest first) and lane, and
/// whether it merges other lanes into its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub lane: usize,
    pub merge: bool,
}

/// Assigns every commit a lane; a commit continues its first child's lane.
pub fn layout(parents: &[Vec<usize>]) -> Vec<Place> {
    // Row → the lane waiting for it: one lookup per row instead of a scan.
    let mut waiting: HashMap<usize, usize> = HashMap::new();
    let mut width = 0;
    let mut places = Vec::with_capacity(parents.len());
    for (row, ps) in parents.iter().enumerate() {
        let lane = waiting.remove(&row).unwrap_or(width);
        width = width.max(lane + 1);
        for (i, &p) in ps.iter().enumerate() {
            let next = if i == 0 { lane } else { width + i - 1 };
            waiting.entry(p).or_insert(next);
        }
        width += ps.len().saturating_sub(1);
        places.push(Place { row, lane, merge: ps.len() > 1 });
    }
    places
}

/// The colors lanes cycle through.
pub const COLORS: [u32; 6] = [
    0x4f8cff, 0x2fbf71, 0xf5a524, 0xe5484d, 0x8e4ec6, 0x12a594,
];

/// The color of `lane`.
pub fn color(lane: usize) -> u32 {
    COLORS[lane % COLORS.len()]
}

/// Every place's color, computed once per layout rather than every frame.
pub fn colors(places: &[Place]) -> Vec<u32> {
    places.iter().map(|p| color(p.lane)).collect()
}

/// How many lanes the graph needs: one past the rightmost.
pub fn width(places: &[Place]) -> usize {
    places.iter().map(|p| p.lane + 1).max().unwrap_or(0)
}
";

/// `src/search.rs` as first committed.
const SEARCH: &str = r"//! Graph search over commit subjects.

/// Rows whose subject contains `query`.
pub fn hits(subjects: &[&str], query: &str) -> Vec<usize> {
    subjects
        .iter()
        .enumerate()
        .filter(|(_, s)| s.contains(query))
        .map(|(i, _)| i)
        .collect()
}
";

/// `src/search.rs` once it ignores case.
const SEARCH_ANY_CASE: &str = r"//! Graph search over commit subjects.

/// Rows whose subject contains `query`, ignoring case.
pub fn hits(subjects: &[&str], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    subjects
        .iter()
        .enumerate()
        .filter(|(_, s)| s.to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect()
}
";

/// What the stash appends to `src/search.rs`.
const SEARCH_FUZZY: &str = r#"
/// Rows whose subject has `query`'s characters in order ("lcs" finds
/// "lane colors").
pub fn fuzzy(subjects: &[&str], query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    subjects
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            let subject = s.to_lowercase();
            let mut rest = subject.chars();
            query.chars().all(|q| rest.any(|c| c == q))
        })
        .map(|(i, _)| i)
        .collect()
}
"#;

/// `src/detail.rs` on `fix/long-subjects`.
const DETAIL: &str = r"//! The commit detail pane.

/// `subject` broken at spaces into lines of at most `width` characters.
pub fn wrap(subject: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in subject.split(' ') {
        match lines.last_mut() {
            Some(line) if line.len() + 1 + word.len() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}
";

/// The untracked `src/palette.rs`.
const PALETTE: &str = r"//! Lane colors for light and dark themes.

/// `color` darkened for light backgrounds.
pub fn on_light(color: u32) -> u32 {
    let [_, r, g, b] = color.to_be_bytes();
    u32::from_be_bytes([0, r / 4 * 3, g / 4 * 3, b / 4 * 3])
}
";

/// `docs/guide.md` as first committed.
const GUIDE: &str = r#"# Search

Type in the graph's search field to find commits by subject. Matching
ignores case: `fix` finds "Fix case-insensitive search of subjects".
"#;

/// What `Explain lane colors` appends to `docs/guide.md`.
const GUIDE_LANES: &str = r"
# Lanes

A branch keeps its lane from its tip down to where it forks; lanes cycle
through six colors.
";
