//! Command sets: who runs a scenario or control line, by its first word.
//!
//! Every line a driver runs starts with a word one [`CommandSet`] owns: the
//! runtime's control commands ([`CONTROL`]: inspection and driver commands,
//! control lines only) and scenario commands ([`SCENARIO`]), the sets the
//! app's extensions contribute
//! ([`Extension::commands`](aiden_window::Extension::commands): the
//! devtools' own `devtools`), and the app's world commands
//! ([`Harness::World`]). [`Commands`]
//! maps each word to its set once, so scenario files and control lines
//! dispatch the same way: one lookup of the head word, then that set alone
//! reads the line, its errors never shadowing another set's words. Two sets
//! claiming one word is an error ([`Collision`]); an app's set panics with
//! it at start ([`Commands::of`]).

use std::collections::HashMap;

use aiden_window::grammar::{CommandSet, Form, Grammar};

use crate::Harness;

/// The runtime's inspection and driver commands: control lines (`ctl`,
/// `serve`, a window's `--control`) run them; scenario files do not.
pub const CONTROL: CommandSet = CommandSet::new("control", &[
	Form::localized("dump", "[SEL]", "command.dump", crate::i18n::t),
	Form::localized("tree", "[SEL]", "command.tree", crate::i18n::t),
	Form::localized("pick", "X Y", "command.pick", crate::i18n::t),
	Form::localized("state", "", "command.state", crate::i18n::t),
	Form::localized("stats", "", "command.stats", crate::i18n::t),
	Form::localized("layers", "", "command.layers", crate::i18n::t),
	Form::localized("menus", "", "command.menus", crate::i18n::t),
	Form::localized("css", "[reload [DIR]|NAME [PATH]]", "command.css", crate::i18n::t),
	Form::localized("perf", "[on|off|reset|mark|since]", "command.perf", crate::i18n::t),
	Form::localized("trace", "[start [DIRECTIVES]|stop]", "command.trace", crate::i18n::t),
	Form::localized("resize", "W H", "command.resize", crate::i18n::t),
	Form::localized("quit", "", "command.quit", crate::i18n::t),
]);

/// The runtime's scenario commands, the same in every app
/// ([`crate::scenario::Op`]; `tools/ref/scenario.ts` shares the harness's).
pub const SCENARIO: CommandSet = CommandSet::new("scenario", &[
	Form::localized("size", "W H [SCALE]", "command.size", crate::i18n::t),
	Form::localized("wait", "MS", "command.wait", crate::i18n::t),
	Form::localized("estimate-frame-costs", "", "command.estimate_frame_costs", crate::i18n::t),
	Form::localized("move", "X Y", "command.move", crate::i18n::t),
	Form::localized("down", "[X Y]", "command.down", crate::i18n::t),
	Form::localized("up", "[X Y]", "command.up", crate::i18n::t),
	Form::localized(
		"click",
		"X Y|SEL [right|middle] [ctrl] [meta] [alt] [shift]",
		"command.click",
		crate::i18n::t,
	),
	Form::localized("dblclick", "X Y|SEL [OPTIONS]", "command.dblclick", crate::i18n::t),
	Form::localized("hover", "SEL", "command.hover", crate::i18n::t),
	Form::localized("wheel", "DX DY [OPTIONS]", "command.wheel", crate::i18n::t),
	Form::localized("pinch", "X Y SCALE [steps N]", "command.pinch", crate::i18n::t),
	Form::localized("rotate", "X Y DEGREES [steps N]", "command.rotate", crate::i18n::t),
	Form::localized("smart-magnify", "X Y", "command.smart_magnify", crate::i18n::t),
	Form::localized(
		"swipe",
		"left|right|up|down [X Y] [discrete|fingers] [to P] [hold]",
		"command.swipe",
		crate::i18n::t,
	),
	Form::localized("force-click", "X Y|SEL", "command.force_click", crate::i18n::t),
	Form::localized(
		"touch",
		"down|move|up ID X Y [steps N] | cancel ID",
		"command.touch",
		crate::i18n::t,
	),
	Form::localized("key", "COMBO", "command.key", crate::i18n::t),
	Form::localized("keydown", "COMBO", "command.keydown", crate::i18n::t),
	Form::localized("keyup", "COMBO", "command.keyup", crate::i18n::t),
	Form::localized("type", "\"TEXT\"", "command.type", crate::i18n::t),
	Form::localized("preedit", "\"TEXT\"", "command.preedit", crate::i18n::t),
	Form::localized("commit", "\"TEXT\" [COMBO]", "command.commit", crate::i18n::t),
	Form::localized("select-text", "ANCHOR FOCUS", "command.select_text", crate::i18n::t),
	Form::localized("window-focus", "on|off", "command.window_focus", crate::i18n::t),
	Form::localized("appearance", "light|dark", "command.appearance", crate::i18n::t),
	Form::localized("locale", "TAG|auto", "command.locale", crate::i18n::t),
	Form::localized("reduce-motion", "on|off", "command.reduce_motion", crate::i18n::t),
	Form::localized("battery", "on|off", "command.battery", crate::i18n::t),
	#[cfg(feature = "reduce-transparency")]
	Form::localized("reduce-transparency", "on|off", "command.reduce_transparency", crate::i18n::t),
	Form::localized("increase-contrast", "on|off", "command.increase_contrast", crate::i18n::t),
	Form::localized(
		"differentiate-without-color",
		"on|off",
		"command.differentiate_without_color",
		crate::i18n::t,
	),
	Form::localized("freeze-anims", "", "command.freeze_anims", crate::i18n::t),
	Form::localized("thaw", "", "command.thaw", crate::i18n::t),
	Form::localized("motion-at", "MS", "command.motion_at", crate::i18n::t),
	Form::localized("advance", "MS", "command.advance", crate::i18n::t),
	Form::localized("shot", "NAME", "command.shot", crate::i18n::t),
	Form::localized("compare", "NAME PNG", "command.compare", crate::i18n::t),
	Form::localized("boxes", "[SEL]", "command.boxes", crate::i18n::t),
	Form::localized(
		"record",
		"start NAME [fps N] [speed X] | speed X | stop",
		"command.record",
		crate::i18n::t,
	),
	Form::localized("target", "NAME", "command.target", crate::i18n::t),
	Form::localized("menu", "ID", "command.menu", crate::i18n::t),
	Form::localized("menu-close", "", "command.menu_close", crate::i18n::t),
	Form::localized("a11y", "[ACTION SEL [VALUE]]", "command.a11y", crate::i18n::t),
	Form::localized(
		"drop",
		"X Y|SEL [file PATH]... [text \"T\"] [url U]... [copy|move|link] [hold]",
		"command.drop",
		crate::i18n::t,
	),
	Form::localized("drag-end", "[copy|move|link|none]", "command.drag_end", crate::i18n::t),
	Form::localized(
		"clipboard",
		"[text \"T\"] [html \"H\"] [file PATH]... [flavor TYPE PATH]... | clear",
		"command.clipboard",
		crate::i18n::t,
	),
]);

/// Who runs a line, by its first word ([`Commands::owner`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
	/// The runtime's control commands ([`CONTROL`]).
	Control,
	/// The runtime's scenario commands ([`SCENARIO`]).
	Scenario,
	/// The extension whose set has this name
	/// ([`Extension::commands`](aiden_window::Extension::commands)).
	Extension(&'static str),
	/// The app's world commands ([`Harness::World`]).
	World,
}

/// Two command sets claim one word ([`Commands::new`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Collision {
	/// The word.
	pub head:   &'static str,
	/// The set that claimed it first.
	pub first:  &'static str,
	/// The set that claimed it again.
	pub second: &'static str,
}

impl std::fmt::Display for Collision {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&aiden_i18n::tr!(
			"control.command_collision",
			first = self.first,
			second = self.second,
			head = self.head,
		))
	}
}

impl std::error::Error for Collision {}

/// Every command set a driver of one app runs and the owner of each word
/// (see the [module docs](self)).
#[derive(Clone, Debug)]
pub struct Commands {
	/// The sets in help order: the runtime's, the extensions', the app's.
	sets:  Vec<(Owner, CommandSet)>,
	/// Each word's owner.
	heads: HashMap<&'static str, Owner>,
}

impl Commands {
	/// The runtime's sets, then `extensions`' and the app's `world`.
	///
	/// # Errors
	/// Two sets claim one word.
	pub fn new(
		extensions: impl IntoIterator<Item = CommandSet>,
		world: CommandSet,
	) -> Result<Self, Collision> {
		let mut sets = vec![(Owner::Control, CONTROL), (Owner::Scenario, SCENARIO)];
		sets.extend(
			extensions
				.into_iter()
				.map(|set| (Owner::Extension(set.name), set)),
		);
		sets.push((Owner::World, world));
		let mut heads: HashMap<&'static str, (Owner, &'static str)> = HashMap::new();
		for (owner, set) in &sets {
			for head in set.heads() {
				if let Some((_, first)) = heads.insert(head, (*owner, set.name)) {
					return Err(Collision { head, first, second: set.name });
				}
			}
		}
		let heads = heads
			.into_iter()
			.map(|(head, (owner, _))| (head, owner))
			.collect();
		Ok(Self { sets, heads })
	}

	/// The runtime's sets alone: a window other than an app's runs only
	/// those.
	pub fn runtime() -> Self {
		Self::new(std::iter::empty(), CommandSet::new("world", &[]))
			.expect("the runtime's sets are disjoint")
	}

	/// The runtime's sets and world commands `W`, without extensions: what
	/// reads an app's scenarios where no app runs (tests).
	///
	/// # Panics
	/// `W` claims one of the runtime's words.
	pub fn world<W: Grammar>() -> Self {
		Self::new(std::iter::empty(), CommandSet::new("world", W::FORMS))
			.unwrap_or_else(|collision| panic!("{collision}"))
	}

	/// App `A`'s: its extensions' sets
	/// ([`App::extensions`](aiden_window::App::extensions)) and its world
	/// commands ([`Harness::World`]), named after the app.
	///
	/// # Panics
	/// Two sets claim one word: the message names the word and both sets.
	pub fn of<A: Harness>() -> Self {
		let extensions = A::extensions::<A>().commands();
		let world = CommandSet::new(A::NAME, <A::World as Grammar>::FORMS);
		Self::new(extensions, world).unwrap_or_else(|collision| panic!("{collision}"))
	}

	/// The set that owns `head`; `None` for a word no set has.
	pub fn owner(&self, head: &str) -> Option<Owner> {
		self.heads.get(head).copied()
	}

	/// Every set in help order: the runtime's, the extensions', the app's.
	pub fn sets(&self) -> impl Iterator<Item = (Owner, CommandSet)> + '_ {
		self.sets.iter().copied()
	}
}

#[cfg(test)]
mod tests {
	use aiden_window::grammar::{Args, tokenize};

	use super::*;
	use crate::{control::Control, scenario::Op};

	/// The devtools' set as an extension contributes it.
	const DEVTOOLS: CommandSet =
		CommandSet::new("devtools", &[Form::text("devtools", "[open|close]", "the devtools")]);

	#[test]
	fn every_word_belongs_to_the_set_that_reads_it() {
		let commands = Commands::new(
			[DEVTOOLS],
			CommandSet::new(
				"app",
				Vec::leak(vec![Form::text("resize-pane", "<dir>", "resizes a pane")]),
			),
		)
		.expect("disjoint sets");
		assert_eq!(commands.owner("dump"), Some(Owner::Control));
		assert_eq!(commands.owner("resize"), Some(Owner::Control));
		assert_eq!(commands.owner("click"), Some(Owner::Scenario));
		assert_eq!(commands.owner("a11y"), Some(Owner::Scenario));
		assert_eq!(commands.owner("devtools"), Some(Owner::Extension("devtools")));
		assert_eq!(commands.owner("resize-pane"), Some(Owner::World));
		assert_eq!(commands.owner("nope"), None);
		for head in CONTROL.heads() {
			assert!(Control::parse(head).is_some(), "`{head}` is a control command");
		}
		for head in SCENARIO.heads() {
			let tokens = tokenize(head).expect("a word");
			let a = Args::new(&tokens).expect("a head");
			assert!(Op::parse(&a) != Ok(None), "`{head}` is a scenario command");
		}
	}

	#[test]
	fn a_word_two_sets_claim_is_rejected_naming_both() {
		let world =
			CommandSet::new("app", Vec::leak(vec![Form::text("resize", "<dir>", "resizes a pane")]));
		assert_eq!(
			Commands::new([DEVTOOLS], world).map(|_| ()),
			Err(Collision { head: "resize", first: "control", second: "app" })
		);
		let twice = CommandSet::new("other", Vec::leak(vec![Form::text("devtools", "", "again")]));
		let error = Commands::new([DEVTOOLS, twice], CommandSet::new("app", &[]))
			.expect_err("two extensions claim `devtools`");
		assert_eq!(
			error.to_string(),
			"the command sets `devtools` and `other` both claim the word `devtools`"
		);
	}
}
