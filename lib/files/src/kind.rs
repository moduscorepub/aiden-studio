//! What an entry is, for its icon: [`FileKind::of`] classifies by name
//! (and the executable bit), never by reading the file.

use aiden_filetype::{Class, FileType};

/// The icon family of an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileKind {
	/// A folder.
	Folder,
	/// Source code (`rs`, `ts`, `go`, `py`, `c`, `swift`, …).
	Code,
	/// Markdown (`md`, `mdx`, `markdown`).
	Markdown,
	/// Data or configuration (`json`, `yaml`, `toml`, `ini`, `env`, …).
	Data,
	/// A lock file (`*.lock`, `package-lock.json`).
	Lock,
	/// An image (`png`, `jpg`, `gif`, `webp`, `svg`, `ico`, …).
	Image,
	/// A 3D model (`obj`, `ply`, `wrl`, `vrml`, `x3dv`, `stl`, `gltf`, `glb`,
	/// `fbx`, `usd`, `usda`, `usdc`, `usdz`, `3ds`).
	Model,
	/// An archive (`zip`, `tar`, `gz`, `xz`, `zst`, …).
	Archive,
	/// A shell script or an executable.
	Script,
	/// A Dockerfile or compose file.
	Docker,
	/// A Makefile or justfile.
	Build,
	/// `package.json`.
	Node,
	/// `.gitignore`, `.gitattributes`, `.gitmodules`.
	Git,
	/// README, LICENSE and plain text.
	Text,
	/// A font file (`ttf`, `otf`, `ttc`, `otc`, `woff`, `woff2`).
	Font,
	/// Anything else.
	Other,
}

impl FileKind {
	/// Classifies an entry named `name` (a folder with `dir`; `exec` when a
	/// file has an executable bit).
	pub fn of(name: &[u8], dir: bool, exec: bool) -> Self {
		if dir {
			return Self::Folder;
		}
		let kind = FileType::from_name(name).map_or(Self::Other, Self::from);
		if kind == Self::Other && exec {
			Self::Script
		} else {
			kind
		}
	}
}

impl From<FileType> for FileKind {
	fn from(file: FileType) -> Self {
		use FileType as F;

		match file {
			F::Dockerfile | F::Compose | F::DockerIgnore => Self::Docker,
			F::Makefile | F::Justfile | F::CMakeLists | F::Rakefile => Self::Build,
			F::PackageJson => Self::Node,
			F::CargoLock
			| F::NpmLock
			| F::PnpmLock
			| F::YarnLock
			| F::BunLock
			| F::BunLockb
			| F::GemLock
			| F::PoetryLock
			| F::FlakeLock
			| F::GoSum
			| F::Lockfile
			| F::Lockb => Self::Lock,
			F::GitIgnore | F::GitAttributes | F::GitModules | F::GitBlameIgnoreRevs | F::Mailmap => {
				Self::Git
			},
			F::Markdown | F::Mdx => Self::Markdown,
			F::Xml => Self::Code,
			F::PprofGz => Self::Archive,
			F::PerfText => Self::Text,
			_ => match file.class() {
				Class::Code => Self::Code,
				Class::Script | Class::Executable => Self::Script,
				Class::Text | Class::Document | Class::Presentation => Self::Text,
				Class::Config | Class::Data | Class::Table | Class::Database => Self::Data,
				Class::Image | Class::Diagram => Self::Image,
				Class::Model => Self::Model,
				Class::Archive => Self::Archive,
				Class::Font => Self::Font,
				Class::Audio | Class::Video => Self::Other,
			},
		}
	}
}

#[cfg(test)]
mod tests {
	use super::FileKind;

	#[test]
	fn names_beat_extensions_and_exec_marks_unknown_files() {
		assert_eq!(FileKind::of(b"package.json", false, false), FileKind::Node);
		assert_eq!(FileKind::of(b"tsconfig.json", false, false), FileKind::Data);
		assert_eq!(FileKind::of(b"Cargo.lock", false, false), FileKind::Lock);
		assert_eq!(FileKind::of(b"README.md", false, false), FileKind::Markdown);
		assert_eq!(FileKind::of(b"Dockerfile.dev", false, false), FileKind::Docker);
		assert_eq!(FileKind::of(b"build", false, true), FileKind::Script);
		assert_eq!(FileKind::of(b"build", false, false), FileKind::Other);
		assert_eq!(FileKind::of(b".bashrc", false, false), FileKind::Script);
		assert_eq!(FileKind::of(b".private", false, false), FileKind::Other);
		assert_eq!(FileKind::of(b"src", true, false), FileKind::Folder);
		assert_eq!(FileKind::of(b"house.OBJ", false, false), FileKind::Model);
		assert_eq!(FileKind::of(b"scan.ply", false, false), FileKind::Model);
		assert_eq!(FileKind::of(b"scene.wrl", false, false), FileKind::Model);
		for name in [
			"part.STL",
			"duck.gltf",
			"duck.glb",
			"rig.FBX",
			"stage.usd",
			"stage.usda",
			"stage.usdc",
			"toy.usdz",
			"ship.3ds",
			"world.x3dv",
			"rig.dae",
		] {
			assert_eq!(FileKind::of(name.as_bytes(), false, false), FileKind::Model, "{name}");
		}
		assert_eq!(FileKind::of(b"house.mtl", false, false), FileKind::Data);
		for name in ["flow.mmd", "arch.mermaid", "deps.dot", "graph.gv"] {
			assert_eq!(FileKind::of(name.as_bytes(), false, false), FileKind::Image, "{name}");
		}
		assert_eq!(
			FileKind::of(
				"a-very-long-name-with-ünïcode-that-goes-on-and-on.rs".as_bytes(),
				false,
				false
			),
			FileKind::Code
		);
	}

	#[test]
	fn threemf_and_amf_classify_as_model() {
		for name in ["part.3mf", "PART.3MF", "part.amf", "PART.AMF"] {
			assert_eq!(FileKind::of(name.as_bytes(), false, false), FileKind::Model, "{name}");
		}
	}

	#[test]
	fn x3d_off_and_pointclouds_classify_as_model() {
		for name in
			["scene.x3d", "scene.x3dz", "mesh.off", "scan.xyz", "scan.pts", "cloud.pcd", "lidar.las"]
		{
			assert_eq!(FileKind::of(name.as_bytes(), false, false), FileKind::Model, "{name}");
		}
	}

	#[test]
	fn font_extensions_classify_as_font() {
		for name in [
			"Geist.ttf",
			"GEIST.TTF",
			"Inter.otf",
			"PingFang.ttc",
			"Noto.otc",
			"web.woff",
			"web.woff2",
		] {
			assert_eq!(FileKind::of(name.as_bytes(), false, false), FileKind::Font, "{name}");
		}
	}
}
