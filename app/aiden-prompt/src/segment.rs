//! The [`Segment`] trait and what a segment says about itself: when its
//! value goes stale ([`Watch`]), what it computed ([`Out`]) and where the
//! segment designer lists it ([`Family`]).

use std::time::Duration;

use aiden_term::{
	Values,
	prompt_bar::model::{Context, Core, Dir, Generic, Vcs},
};

use crate::Cx;

/// One element of the prompt bar, computed by Aiden off the UI thread.
///
/// The engine calls [`Segment::compute`] on a worker thread whenever one of
/// the triggers of [`Segment::watch`] fires for a pane that shows the
/// element; the rest is metadata for the segment designer.
pub trait Segment: Send + Sync + 'static {
	/// p10k's element name (`vcs`, `kubecontext`, `battery`, …); unique.
	fn name(&self) -> &'static str;
	/// The designer's name for it ("Kubernetes context").
	fn title(&self) -> std::borrow::Cow<'static, str>;
	/// One line for the designer: what it shows and when it hides.
	fn about(&self) -> std::borrow::Cow<'static, str>;
	/// The designer's group.
	fn family(&self) -> Family;
	/// What makes its value stale.
	fn watch(&self) -> Watch;
	/// Computes the value. Runs on a worker thread; may block on files and
	/// programs (through `cx`, which caches and times programs out).
	fn compute(&self, cx: &Cx<'_>) -> Out;
	/// A representative value for previews, drawn even when the segment
	/// would not apply here.
	fn sample(&self) -> Out;
}

/// When a segment's value goes stale; the engine recomputes on any of these.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Watch {
	/// The directory changed.
	pub cwd:    bool,
	/// These environment variables (they are also what the shell reports:
	/// `AIDEN_PROMPT_ENV` is the catalog's union plus `PATH` and `HOME`).
	/// Every segment also depends on `PATH`, `HOME` and the shell's uid.
	pub env:    &'static [&'static str],
	/// File names looked up from the directory upward ([`Cx::find_up`]:
	/// `package.json`, `.nvmrc`, `.terraform/environment`), or `~/…` paths
	/// (`~/.kube/config`): one created, changed or removed recomputes. A
	/// segment with files depends on the directory, like [`Watch::cwd`].
	pub files:  &'static [&'static str],
	/// At least this often while shown (time, battery, load…).
	pub every:  Option<Duration>,
	/// At every new prompt (after a command: git after `git commit`, …).
	pub prompt: bool,
}

impl Watch {
	/// No trigger: computed once when the pane starts showing it (and again
	/// when `PATH`, `HOME` or the uid change).
	pub const NONE: Self =
		Self { cwd: false, env: &[], files: &[], every: None, prompt: false };

	/// Whether the value depends on the directory: [`Watch::cwd`], or
	/// [`Watch::files`] holding a name looked up from it.
	#[must_use]
	pub fn cwd_dependent(&self) -> bool {
		self.cwd || self.files.iter().any(|f| !f.starts_with("~/"))
	}
}

/// A segment's value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
	/// Not shown.
	Hidden,
	/// A core fact (merged into `Values::core`).
	Core(CoreFact),
	/// Generic p10k segments (`Values::extra[name]`).
	Segments(Vec<Generic>),
}

impl Out {
	/// Merges this value of element `name` into `values`: a core fact into
	/// `core`, segments into `extra[name]`; hidden changes nothing.
	pub fn apply(self, name: &str, values: &mut Values) {
		match self {
			Self::Hidden => {},
			Self::Core(fact) => fact.apply(&mut values.core),
			Self::Segments(list) => {
				values.extra.insert(name.to_owned(), list);
			},
		}
	}
}

/// One [`Core`] field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreFact {
	/// [`Core::os`].
	Os(String),
	/// [`Core::dir`].
	Dir(Dir),
	/// [`Core::vcs`].
	Vcs(Option<Vcs>),
	/// [`Core::direnv`].
	Direnv(bool),
	/// [`Core::venv`].
	Venv(String),
	/// [`Core::conda`].
	Conda(String),
	/// [`Core::node`].
	Node(String),
	/// [`Core::go`].
	Go(String),
	/// [`Core::rust`].
	Rust(String),
	/// [`Core::context`].
	Context(Context),
	/// [`Core::time`].
	Time(String),
}

impl CoreFact {
	/// Sets its field of `core`.
	pub fn apply(self, core: &mut Core) {
		match self {
			Self::Os(v) => core.os = v,
			Self::Dir(v) => core.dir = Some(v),
			Self::Vcs(v) => core.vcs = v,
			Self::Direnv(v) => core.direnv = v,
			Self::Venv(v) => core.venv = v,
			Self::Conda(v) => core.conda = v,
			Self::Node(v) => core.node = v,
			Self::Go(v) => core.go = v,
			Self::Rust(v) => core.rust = v,
			Self::Context(v) => core.context = v,
			Self::Time(v) => core.time = v,
		}
	}

	/// Resets its field of `core` to the default (not applicable).
	pub fn clear(&self, core: &mut Core) {
		match self {
			Self::Os(_) => core.os = String::new(),
			Self::Dir(_) => core.dir = None,
			Self::Vcs(_) => core.vcs = None,
			Self::Direnv(_) => core.direnv = false,
			Self::Venv(_) => core.venv = String::new(),
			Self::Conda(_) => core.conda = String::new(),
			Self::Node(_) => core.node = String::new(),
			Self::Go(_) => core.go = String::new(),
			Self::Rust(_) => core.rust = String::new(),
			Self::Context(_) => core.context = Context::default(),
			Self::Time(_) => core.time = String::new(),
		}
	}
}

/// The segment designer's groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
	/// The directory, git, who and where, the shell's own state.
	Core,
	/// Language versions and version managers.
	Languages,
	/// Cloud accounts and Kubernetes.
	Cloud,
	/// The machine: battery, load, memory, disks, network.
	System,
	/// Environment markers: tools the shell runs inside, task lists.
	Environment,
}

impl Family {
	/// Every family, in the designer's order.
	pub const ALL: [Self; 5] =
		[Self::Core, Self::Languages, Self::Cloud, Self::System, Self::Environment];

	/// The designer's heading.
	#[must_use]
	pub fn title(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Core => aiden_i18n::tr!("family.core"),
			Self::Languages => aiden_i18n::tr!("family.languages"),
			Self::Cloud => aiden_i18n::tr!("family.cloud"),
			Self::System => aiden_i18n::tr!("family.system"),
			Self::Environment => aiden_i18n::tr!("family.environment"),
		}
	}
}
