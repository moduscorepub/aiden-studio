//! Language catalog, path inference, and alias lookup.

use std::{borrow::Cow, fmt, path::Path, sync::LazyLock};

use phf::phf_map;
use serde::Deserialize;

#[cfg(native)]
use crate::{grammar::GrammarSource, parsers};
use crate::{grammar::WasmGrammar, wasm_grammars};

/// Every language supported by the structural engine.
///
/// The 17 core languages link their grammar directly; the remaining languages
/// load on demand as WebAssembly modules from `rbc/aiden-grammars`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
	/// Astro.
	Astro,
	/// Bash / POSIX shell.
	Bash,
	/// C.
	C,
	/// `CMake`.
	Cmake,
	/// C++.
	Cpp,
	/// C#.
	CSharp,
	/// Dart.
	Dart,
	/// Clojure.
	Clojure,
	/// CSS / SCSS.
	Css,
	/// Unified diff / patch.
	Diff,
	/// Dockerfile.
	Dockerfile,
	/// Emacs Lisp.
	EmacsLisp,
	/// Elixir.
	Elixir,
	/// Erlang.
	Erlang,
	/// Fortran.
	Fortran,
	/// Go.
	Go,
	/// GraphQL.
	Graphql,
	/// Haskell.
	Haskell,
	/// HCL / Terraform.
	Hcl,
	/// HTML.
	Html,
	/// INI / config files.
	Ini,
	/// Java.
	Java,
	/// JavaScript / JSX.
	JavaScript,
	/// JSON.
	Json,
	/// Justfile.
	Just,
	/// Julia.
	Julia,
	/// Kotlin.
	Kotlin,
	/// Lua.
	Lua,
	/// Makefile.
	Make,
	/// Markdown.
	Markdown,
	/// Nix.
	Nix,
	/// Objective-C.
	ObjC,
	/// OCaml.
	Ocaml,
	/// Odin.
	Odin,
	/// PHP.
	Php,
	/// PowerShell.
	Powershell,
	/// Protocol Buffers.
	Proto,
	/// Python.
	Python,
	/// R.
	R,
	/// Regular expressions.
	Regex,
	/// Ruby.
	Ruby,
	/// Rust.
	Rust,
	/// Scala.
	Scala,
	/// Solidity.
	Solidity,
	/// SQL.
	Sql,
	/// Starlark / Bazel.
	Starlark,
	/// Svelte.
	Svelte,
	/// Swift.
	Swift,
	/// TOML.
	Toml,
	/// TLA+.
	Tlaplus,
	/// TSX.
	Tsx,
	/// TypeScript.
	TypeScript,
	/// Verilog / `SystemVerilog`.
	Verilog,
	/// Vue.
	Vue,
	/// XML / SVG / plist.
	Xml,
	/// YAML.
	Yaml,
	/// Zig.
	Zig,
}

static SORTED_ALIASES: LazyLock<Box<[&'static str]>> = LazyLock::new(|| {
	let mut aliases = LANG_ALIASES.keys().copied().collect::<Box<[_]>>();
	aliases.sort_unstable();
	aliases
});

impl Lang {
	/// Every language in the catalog.
	pub const fn all() -> &'static [Self] {
		use Lang::*;
		&[
			Astro, Bash, C, Cmake, Cpp, CSharp, Dart, Clojure, Css, Diff, Dockerfile, EmacsLisp,
			Elixir, Erlang, Fortran, Go, Graphql, Haskell, Hcl, Html, Ini, Java, JavaScript, Json,
			Just, Julia, Kotlin, Lua, Make, Markdown, Nix, ObjC, Ocaml, Odin, Php, Powershell, Proto,
			Python, R, Regex, Ruby, Rust, Scala, Solidity, Sql, Starlark, Svelte, Swift, Toml,
			Tlaplus, Tsx, TypeScript, Verilog, Vue, Xml, Yaml, Zig,
		]
	}

	/// The canonical lowercase identifier for this language.
	pub const fn canonical_name(self) -> &'static str {
		match self {
			Self::Astro => "astro",
			Self::Bash => "bash",
			Self::C => "c",
			Self::Cmake => "cmake",
			Self::Cpp => "cpp",
			Self::CSharp => "csharp",
			Self::Dart => "dart",
			Self::Clojure => "clojure",
			Self::Css => "css",
			Self::Diff => "diff",
			Self::Dockerfile => "dockerfile",
			Self::EmacsLisp => "emacs-lisp",
			Self::Elixir => "elixir",
			Self::Erlang => "erlang",
			Self::Fortran => "fortran",
			Self::Go => "go",
			Self::Graphql => "graphql",
			Self::Haskell => "haskell",
			Self::Hcl => "hcl",
			Self::Html => "html",
			Self::Ini => "ini",
			Self::Java => "java",
			Self::JavaScript => "javascript",
			Self::Json => "json",
			Self::Just => "just",
			Self::Julia => "julia",
			Self::Kotlin => "kotlin",
			Self::Lua => "lua",
			Self::Make => "make",
			Self::Markdown => "markdown",
			Self::Nix => "nix",
			Self::ObjC => "objc",
			Self::Ocaml => "ocaml",
			Self::Odin => "odin",
			Self::Php => "php",
			Self::Powershell => "powershell",
			Self::Proto => "protobuf",
			Self::Python => "python",
			Self::R => "r",
			Self::Regex => "regex",
			Self::Ruby => "ruby",
			Self::Rust => "rust",
			Self::Scala => "scala",
			Self::Solidity => "solidity",
			Self::Sql => "sql",
			Self::Starlark => "starlark",
			Self::Svelte => "svelte",
			Self::Swift => "swift",
			Self::Toml => "toml",
			Self::Tlaplus => "tlaplus",
			Self::Tsx => "tsx",
			Self::TypeScript => "typescript",
			Self::Verilog => "verilog",
			Self::Vue => "vue",
			Self::Xml => "xml",
			Self::Yaml => "yaml",
			Self::Zig => "zig",
		}
	}

	/// Looks up a language from a case-insensitive alias or display name.
	pub fn from_alias(value: &str) -> Option<Self> {
		let lowered = value.trim().to_ascii_lowercase();
		LANG_ALIASES.get(lowered.as_str()).copied()
	}

	/// Infers the language from a file path (filename or extension).
	pub fn from_path(path: &Path) -> Option<Self> {
		use aiden_filetype::FileType as F;

		// In Unix source trees uppercase .C and .H specifically select the C++
		// grammar.
		if path.extension().is_some_and(|ext| ext == "C" || ext == "H") {
			return Some(Self::Cpp);
		}
		Some(match F::from_path(path)?.syntax() {
			F::Astro => Self::Astro,
			F::Bash | F::Zsh | F::Shell | F::Dotenv | F::Cgi | F::Tmux => Self::Bash,
			F::C => Self::C,
			F::CMakeLists => Self::Cmake,
			F::Cpp | F::Cuda => Self::Cpp,
			F::CSharp => Self::CSharp,
			F::Dart => Self::Dart,
			F::Clojure => Self::Clojure,
			F::Css | F::Scss => Self::Css,
			F::Patch => Self::Diff,
			F::Dockerfile => Self::Dockerfile,
			F::EmacsLisp => Self::EmacsLisp,
			F::Elixir => Self::Elixir,
			F::Erlang => Self::Erlang,
			F::Fortran => Self::Fortran,
			F::Go => Self::Go,
			F::Graphql => Self::Graphql,
			F::Haskell => Self::Haskell,
			F::Hcl | F::Terraform => Self::Hcl,
			F::Html | F::Xhtml => Self::Html,
			F::Ini | F::Conf | F::Properties => Self::Ini,
			F::Java => Self::Java,
			F::JavaScript | F::Jsx => Self::JavaScript,
			F::Json | F::Jsonc => Self::Json,
			F::Justfile => Self::Just,
			F::Julia => Self::Julia,
			F::Kotlin => Self::Kotlin,
			F::Lua => Self::Lua,
			F::Makefile => Self::Make,
			F::Markdown | F::Mdx => Self::Markdown,
			F::Nix => Self::Nix,
			F::ObjectiveC => Self::ObjC,
			F::OCaml => Self::Ocaml,
			F::Odin => Self::Odin,
			F::Php => Self::Php,
			F::PowerShell => Self::Powershell,
			F::Proto => Self::Proto,
			F::Python => Self::Python,
			F::R => Self::R,
			F::Ruby => Self::Ruby,
			F::Rust => Self::Rust,
			F::Scala => Self::Scala,
			F::Solidity => Self::Solidity,
			F::Sql => Self::Sql,
			F::Starlark => Self::Starlark,
			F::Svelte => Self::Svelte,
			F::Swift => Self::Swift,
			F::Toml => Self::Toml,
			F::Tla => Self::Tlaplus,
			F::Tsx => Self::Tsx,
			F::TypeScript => Self::TypeScript,
			F::Verilog | F::SystemVerilog => Self::Verilog,
			F::Vue => Self::Vue,
			F::Xml | F::Xslt | F::Svg | F::Plist => Self::Xml,
			F::Yaml => Self::Yaml,
			F::Zig => Self::Zig,
			_ => return None,
		})
	}

	/// All accepted aliases, sorted alphabetically.
	pub fn sorted_aliases() -> &'static [&'static str] {
		&SORTED_ALIASES
	}

	/// The WebAssembly grammar this language downloads on demand, or `None` if
	/// its grammar is linked into the binary.
	pub const fn wasm_grammar(self) -> Option<&'static WasmGrammar> {
		match self {
			Self::Astro => Some(&wasm_grammars::ASTRO),
			Self::Clojure => Some(&wasm_grammars::CLOJURE),
			Self::Cmake => Some(&wasm_grammars::CMAKE),
			Self::CSharp => Some(&wasm_grammars::CSHARP),
			Self::Dart => Some(&wasm_grammars::DART),
			Self::Dockerfile => Some(&wasm_grammars::DOCKERFILE),
			Self::Elixir => Some(&wasm_grammars::ELIXIR),
			Self::EmacsLisp => Some(&wasm_grammars::EMACS_LISP),
			Self::Erlang => Some(&wasm_grammars::ERLANG),
			Self::Fortran => Some(&wasm_grammars::FORTRAN),
			Self::Graphql => Some(&wasm_grammars::GRAPHQL),
			Self::Haskell => Some(&wasm_grammars::HASKELL),
			Self::Hcl => Some(&wasm_grammars::HCL),
			Self::Ini => Some(&wasm_grammars::INI),
			Self::Julia => Some(&wasm_grammars::JULIA),
			Self::Just => Some(&wasm_grammars::JUST),
			Self::Kotlin => Some(&wasm_grammars::KOTLIN),
			Self::Lua => Some(&wasm_grammars::LUA),
			Self::Make => Some(&wasm_grammars::MAKE),
			Self::Nix => Some(&wasm_grammars::NIX),
			Self::ObjC => Some(&wasm_grammars::OBJC),
			Self::Ocaml => Some(&wasm_grammars::OCAML),
			Self::Odin => Some(&wasm_grammars::ODIN),
			Self::Php => Some(&wasm_grammars::PHP),
			Self::Powershell => Some(&wasm_grammars::POWERSHELL),
			Self::Proto => Some(&wasm_grammars::PROTOBUF),
			Self::R => Some(&wasm_grammars::R),
			Self::Ruby => Some(&wasm_grammars::RUBY),
			Self::Scala => Some(&wasm_grammars::SCALA),
			Self::Solidity => Some(&wasm_grammars::SOLIDITY),
			Self::Sql => Some(&wasm_grammars::SQL),
			Self::Starlark => Some(&wasm_grammars::STARLARK),
			Self::Svelte => Some(&wasm_grammars::SVELTE),
			Self::Swift => Some(&wasm_grammars::SWIFT),
			Self::Tlaplus => Some(&wasm_grammars::TLAPLUS),
			Self::Verilog => Some(&wasm_grammars::VERILOG),
			Self::Vue => Some(&wasm_grammars::VUE),
			Self::Xml => Some(&wasm_grammars::XML),
			Self::Zig => Some(&wasm_grammars::ZIG),
			Self::Bash
			| Self::C
			| Self::Cpp
			| Self::Css
			| Self::Diff
			| Self::Go
			| Self::Html
			| Self::Java
			| Self::JavaScript
			| Self::Json
			| Self::Markdown
			| Self::Python
			| Self::Regex
			| Self::Rust
			| Self::Toml
			| Self::Tsx
			| Self::TypeScript
			| Self::Yaml => None,
		}
	}

	/// Whether this language's grammar is linked directly into the binary.
	pub const fn is_builtin(self) -> bool {
		self.wasm_grammar().is_none()
	}

	/// Whether this language can parse right now without downloading a module.
	pub fn is_available(self) -> bool {
		match self.wasm_grammar() {
			None => cfg!(native),
			Some(grammar) => cfg!(desktop) && grammar.is_installed(),
		}
	}

	/// Where this language's tree-sitter grammar comes from.
	#[cfg(native)]
	pub const fn grammar(self) -> GrammarSource {
		match self {
			Self::Bash => GrammarSource::Native(parsers::language_bash),
			Self::C => GrammarSource::Native(parsers::language_c),
			Self::Cpp => GrammarSource::Native(parsers::language_cpp),
			Self::Css => GrammarSource::Native(parsers::language_css),
			Self::Diff => GrammarSource::Native(parsers::language_diff),
			Self::Go => GrammarSource::Native(parsers::language_go),
			Self::Html => GrammarSource::Native(parsers::language_html),
			Self::Java => GrammarSource::Native(parsers::language_java),
			Self::JavaScript => GrammarSource::Native(parsers::language_javascript),
			Self::Json => GrammarSource::Native(parsers::language_json),
			Self::Markdown => GrammarSource::Native(parsers::language_markdown),
			Self::Python => GrammarSource::Native(parsers::language_python),
			Self::Regex => GrammarSource::Native(parsers::language_regex),
			Self::Rust => GrammarSource::Native(parsers::language_rust),
			Self::Toml => GrammarSource::Native(parsers::language_toml),
			Self::Tsx => GrammarSource::Native(parsers::language_tsx),
			Self::TypeScript => GrammarSource::Native(parsers::language_typescript),
			Self::Yaml => GrammarSource::Native(parsers::language_yaml),
			_ => match self.wasm_grammar() {
				Some(w) => GrammarSource::Wasm(w),
				None => unreachable!(),
			},
		}
	}
}

impl fmt::Display for Lang {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.canonical_name())
	}
}

impl<'de> Deserialize<'de> for Lang {
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let alias = <Cow<'de, str>>::deserialize(deserializer)?;
		Self::from_alias(&alias)
			.ok_or_else(|| serde::de::Error::custom(format!("unsupported language `{alias}`")))
	}
}

static LANG_ALIASES: phf::Map<&'static str, Lang> = phf_map! {
	"astro"          => Lang::Astro,
	"bash"           => Lang::Bash,
	"bourne again shell (bash)" => Lang::Bash,
	"sh"             => Lang::Bash,
	"shell"          => Lang::Bash,
	"zsh"            => Lang::Bash,
	"ksh"            => Lang::Bash,
	"bats"           => Lang::Bash,
	"c"              => Lang::C,
	"h"              => Lang::C,
	"cmake"          => Lang::Cmake,
	"cpp"            => Lang::Cpp,
	"c++"            => Lang::Cpp,
	"cc"             => Lang::Cpp,
	"cxx"            => Lang::Cpp,
	"hh"             => Lang::Cpp,
	"hpp"            => Lang::Cpp,
	"cu"             => Lang::Cpp,
	"cuh"            => Lang::Cpp,
	"ino"            => Lang::Cpp,
	"csharp"         => Lang::CSharp,
	"c#"             => Lang::CSharp,
	"cs"             => Lang::CSharp,
	"dart"           => Lang::Dart,
	"css"            => Lang::Css,
	"scss"           => Lang::Css,
	"clj"            => Lang::Clojure,
	"cljc"           => Lang::Clojure,
	"cljs"           => Lang::Clojure,
	"clojure"        => Lang::Clojure,
	"clojurescript"  => Lang::Clojure,
	"edn"            => Lang::Clojure,
	"diff"           => Lang::Diff,
	"patch"          => Lang::Diff,
	"docker"         => Lang::Dockerfile,
	"dockerfile"     => Lang::Dockerfile,
	"containerfile"  => Lang::Dockerfile,
	"emacs-lisp"     => Lang::EmacsLisp,
	"emacslisp"      => Lang::EmacsLisp,
	"elisp"          => Lang::EmacsLisp,
	"el"             => Lang::EmacsLisp,
	"elixir"         => Lang::Elixir,
	"ex"             => Lang::Elixir,
	"exs"            => Lang::Elixir,
	"erlang"         => Lang::Erlang,
	"erl"            => Lang::Erlang,
	"hrl"            => Lang::Erlang,
	"fortran"        => Lang::Fortran,
	"f90"            => Lang::Fortran,
	"f95"            => Lang::Fortran,
	"f03"            => Lang::Fortran,
	"f08"            => Lang::Fortran,
	"go"             => Lang::Go,
	"golang"         => Lang::Go,
	"graphql"        => Lang::Graphql,
	"gql"            => Lang::Graphql,
	"haskell"        => Lang::Haskell,
	"hs"             => Lang::Haskell,
	"hcl"            => Lang::Hcl,
	"tf"             => Lang::Hcl,
	"tfvars"         => Lang::Hcl,
	"terraform"      => Lang::Hcl,
	"html"           => Lang::Html,
	"htm"            => Lang::Html,
	"xhtml"          => Lang::Html,
	"ini"            => Lang::Ini,
	"cfg"            => Lang::Ini,
	"conf"           => Lang::Ini,
	"config"         => Lang::Ini,
	"properties"     => Lang::Ini,
	"java"           => Lang::Java,
	"javascript"     => Lang::JavaScript,
	"js"             => Lang::JavaScript,
	"jsx"            => Lang::JavaScript,
	"mjs"            => Lang::JavaScript,
	"cjs"            => Lang::JavaScript,
	"json"           => Lang::Json,
	"jsonc"          => Lang::Json,
	"just"           => Lang::Just,
	"justfile"       => Lang::Just,
	"julia"          => Lang::Julia,
	"jl"             => Lang::Julia,
	"kotlin"         => Lang::Kotlin,
	"kt"             => Lang::Kotlin,
	"kts"            => Lang::Kotlin,
	"ktm"            => Lang::Kotlin,
	"lua"            => Lang::Lua,
	"make"           => Lang::Make,
	"makefile"       => Lang::Make,
	"gnumake"        => Lang::Make,
	"mk"             => Lang::Make,
	"mak"            => Lang::Make,
	"markdown"       => Lang::Markdown,
	"md"             => Lang::Markdown,
	"mdx"            => Lang::Markdown,
	"nix"            => Lang::Nix,
	"objc"           => Lang::ObjC,
	"obj-c"          => Lang::ObjC,
	"objective-c"    => Lang::ObjC,
	"m"              => Lang::ObjC,
	"mm"             => Lang::ObjC,
	"ocaml"          => Lang::Ocaml,
	"ml"             => Lang::Ocaml,
	"odin"           => Lang::Odin,
	"php"            => Lang::Php,
	"powershell"     => Lang::Powershell,
	"ps1"            => Lang::Powershell,
	"psm1"           => Lang::Powershell,
	"protobuf"       => Lang::Proto,
	"proto"          => Lang::Proto,
	"python"         => Lang::Python,
	"py"             => Lang::Python,
	"py3"            => Lang::Python,
	"pyi"            => Lang::Python,
	"r"              => Lang::R,
	"regex"          => Lang::Regex,
	"re"             => Lang::Regex,
	"ruby"           => Lang::Ruby,
	"rb"             => Lang::Ruby,
	"rbw"            => Lang::Ruby,
	"gemspec"        => Lang::Ruby,
	"rust"           => Lang::Rust,
	"rs"             => Lang::Rust,
	"scala"          => Lang::Scala,
	"sc"             => Lang::Scala,
	"sbt"            => Lang::Scala,
	"solidity"       => Lang::Solidity,
	"sol"            => Lang::Solidity,
	"sql"            => Lang::Sql,
	"starlark"       => Lang::Starlark,
	"star"           => Lang::Starlark,
	"bzl"            => Lang::Starlark,
	"bazel"          => Lang::Starlark,
	"skylark"        => Lang::Starlark,
	"svelte"         => Lang::Svelte,
	"swift"          => Lang::Swift,
	"toml"           => Lang::Toml,
	"tla"            => Lang::Tlaplus,
	"tla+"           => Lang::Tlaplus,
	"tlaplus"        => Lang::Tlaplus,
	"pluscal"        => Lang::Tlaplus,
	"pcal"           => Lang::Tlaplus,
	"tsx"            => Lang::Tsx,
	"typescript"     => Lang::TypeScript,
	"typescriptreact" => Lang::TypeScript,
	"ts"             => Lang::TypeScript,
	"mts"            => Lang::TypeScript,
	"cts"            => Lang::TypeScript,
	"verilog"        => Lang::Verilog,
	"systemverilog"  => Lang::Verilog,
	"sv"             => Lang::Verilog,
	"svh"            => Lang::Verilog,
	"vh"             => Lang::Verilog,
	"v"              => Lang::Verilog,
	"vue"            => Lang::Vue,
	"xml"            => Lang::Xml,
	"xsl"            => Lang::Xml,
	"xslt"           => Lang::Xml,
	"svg"            => Lang::Xml,
	"plist"          => Lang::Xml,
	"yaml"           => Lang::Yaml,
	"yml"            => Lang::Yaml,
	"zig"            => Lang::Zig,
};
