//! The native prompt's parts as Settings and the palette pick them.
//!
//! Each [`Part`] of [`Settings::prompt_parts`](super::Settings::prompt_parts)
//! with its options ([`Pick`]), which one a design shows, and how a pick is
//! stored over the preset (`None` when it is the preset's own, so the part
//! keeps following the preset).

use std::borrow::Cow;

use aiden_term::{
	PromptConfig, PromptShape, PromptStyle,
	prompt_bar::design::{
		Clock, DirFormat, Fill, Frame, Gap, GitFormat, Palette, Parts, PromptChar, Resolved,
		Separator,
	},
};

/// A part of the prompt's design with a picker of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
	/// The colors.
	Palette,
	/// Blocks or colored text.
	Fill,
	/// The blocks' shape.
	Shape,
	/// The frame around the bar and the input line.
	Frame,
	/// The frame's right ends.
	LineEnd,
	/// The filler between the bar's sides.
	Gap,
	/// The prompt character.
	Char,
	/// Between text segments.
	Separator,
	/// How git reads.
	Git,
	/// How the directory reads.
	Dir,
	/// Segment icons.
	Icons,
	/// How the time reads.
	Clock,
}

/// One option of a [`Part`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pick {
	/// [`Part::Palette`].
	Palette(Palette),
	/// [`Part::Fill`].
	Fill(Fill),
	/// [`Part::Shape`] (never [`PromptShape::Auto`]).
	Shape(PromptShape),
	/// [`Part::Frame`].
	Frame(Frame),
	/// [`Part::LineEnd`].
	LineEnd(bool),
	/// [`Part::Gap`].
	Gap(Gap),
	/// [`Part::Char`].
	Char(PromptChar),
	/// [`Part::Separator`].
	Separator(Separator),
	/// [`Part::Git`].
	Git(GitFormat),
	/// [`Part::Dir`].
	Dir(DirFormat),
	/// [`Part::Icons`].
	Icons(bool),
	/// [`Part::Clock`].
	Clock(Clock),
}

impl Part {
	/// Every part, in the page's order.
	pub const ALL: [Self; 12] = [
		Self::Palette,
		Self::Fill,
		Self::Shape,
		Self::Frame,
		Self::LineEnd,
		Self::Gap,
		Self::Char,
		Self::Separator,
		Self::Git,
		Self::Dir,
		Self::Icons,
		Self::Clock,
	];

	/// Its name in ids (`palette`, `line_end`…), as [`Parts`] spells it.
	pub const fn name(self) -> &'static str {
		match self {
			Self::Palette => "palette",
			Self::Fill => "fill",
			Self::Shape => "shape",
			Self::Frame => "frame",
			Self::LineEnd => "line_end",
			Self::Gap => "gap",
			Self::Char => "char",
			Self::Separator => "separator",
			Self::Git => "git",
			Self::Dir => "dir",
			Self::Icons => "icons",
			Self::Clock => "clock",
		}
	}

	/// The picker's label.
	pub const fn title(self) -> &'static str {
		match self {
			Self::Palette => "Colors",
			Self::Fill => "Fill",
			Self::Shape => "Shape",
			Self::Frame => "Frame",
			Self::LineEnd => "Line end",
			Self::Gap => "Gap",
			Self::Char => "Prompt character",
			Self::Separator => "Separators",
			Self::Git => "Git",
			Self::Dir => "Directory",
			Self::Icons => "Icons",
			Self::Clock => "Clock",
		}
	}

	/// The display text in the active locale.
	pub fn localized_title(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Palette => aiden_i18n::tr!("core.settings_part_title.colors"),
			Self::Fill => aiden_i18n::tr!("core.settings_part_title.fill"),
			Self::Shape => aiden_i18n::tr!("core.settings_part_title.shape"),
			Self::Frame => aiden_i18n::tr!("core.settings_part_title.frame"),
			Self::LineEnd => aiden_i18n::tr!("core.settings_part_title.line_end"),
			Self::Gap => aiden_i18n::tr!("core.settings_part_title.gap"),
			Self::Char => aiden_i18n::tr!("core.settings_part_title.prompt_character"),
			Self::Separator => aiden_i18n::tr!("core.settings_part_title.separators"),
			Self::Git => aiden_i18n::tr!("core.settings_part_title.git"),
			Self::Dir => aiden_i18n::tr!("core.settings_part_title.directory"),
			Self::Icons => aiden_i18n::tr!("core.settings_part_title.icons"),
			Self::Clock => aiden_i18n::tr!("core.settings_part_title.clock"),
		}
	}

	/// The picker's hint: what the part changes, and when it applies.
	pub const fn hint(self) -> &'static str {
		match self {
			Self::Palette => {
				"Every segment's colors, with a light and a dark variant that follow the theme."
			},
			Self::Fill => "Segments as colored blocks, or as colored text.",
			Self::Shape => "How blocks end and divide. Applies to block fill.",
			Self::Frame => "Lines tying the bar to the input line below it.",
			Self::LineEnd => "The frame's right ends, down the right edge. Applies with a frame.",
			Self::Gap => "What fills the room between the bar's left and right sides.",
			Self::Char => "The character before what you type; it turns red after an error.",
			Self::Separator => "What goes between segments. Applies to text fill.",
			Self::Git => "How the branch and its changes read.",
			Self::Dir => "How much of the working directory shows.",
			Self::Icons => "Segment icons, or words and plain text.",
			Self::Clock => "How the time reads.",
		}
	}

	/// The display text in the active locale.
	pub fn localized_hint(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Palette => {
				aiden_i18n::tr!("core.settings_part_hint.every_segment_s_colors_with_a_light_and_a")
			},
			Self::Fill => aiden_i18n::tr!(
				"core.settings_part_hint.segments_as_colored_blocks_or_as_colored_text"
			),
			Self::Shape => aiden_i18n::tr!(
				"core.settings_part_hint.how_blocks_end_and_divide_applies_to_block_fill"
			),
			Self::Frame => {
				aiden_i18n::tr!("core.settings_part_hint.lines_tying_the_bar_to_the_input_line_below")
			},
			Self::LineEnd => {
				aiden_i18n::tr!("core.settings_part_hint.the_frame_s_right_ends_down_the_right_edge")
			},
			Self::Gap => {
				aiden_i18n::tr!("core.settings_part_hint.what_fills_the_room_between_the_bar_s_left")
			},
			Self::Char => aiden_i18n::tr!(
				"core.settings_part_hint.the_character_before_what_you_type_it_turns_red"
			),
			Self::Separator => aiden_i18n::tr!(
				"core.settings_part_hint.what_goes_between_segments_applies_to_text_fill"
			),
			Self::Git => {
				aiden_i18n::tr!("core.settings_part_hint.how_the_branch_and_its_changes_read")
			},
			Self::Dir => {
				aiden_i18n::tr!("core.settings_part_hint.how_much_of_the_working_directory_shows")
			},
			Self::Icons => {
				aiden_i18n::tr!("core.settings_part_hint.segment_icons_or_words_and_plain_text")
			},
			Self::Clock => aiden_i18n::tr!("core.settings_part_hint.how_the_time_reads"),
		}
	}

	/// Its options, in the picker's order. The prompt character's are the
	/// built-in ones, then `current` when it is the user's own.
	pub fn picks(self, current: &Resolved) -> Vec<Pick> {
		match self {
			Self::Palette => Palette::ALL.iter().map(|&p| Pick::Palette(p)).collect(),
			Self::Fill => Fill::ALL.iter().map(|&f| Pick::Fill(f)).collect(),
			Self::Shape => PromptShape::ALL
				.into_iter()
				.filter(|&s| s != PromptShape::Auto)
				.map(Pick::Shape)
				.collect(),
			Self::Frame => Frame::ALL.iter().map(|&f| Pick::Frame(f)).collect(),
			Self::LineEnd => vec![Pick::LineEnd(true), Pick::LineEnd(false)],
			Self::Gap => Gap::ALL.iter().map(|&g| Pick::Gap(g)).collect(),
			Self::Char => {
				let mut picks: Vec<Pick> = PromptChar::ALL.into_iter().map(Pick::Char).collect();
				if matches!(current.char, PromptChar::Custom(_)) {
					picks.push(Pick::Char(current.char.clone()));
				}
				picks
			},
			Self::Separator => Separator::ALL.iter().map(|&s| Pick::Separator(s)).collect(),
			Self::Git => GitFormat::ALL.iter().map(|&g| Pick::Git(g)).collect(),
			Self::Dir => DirFormat::ALL.iter().map(|&d| Pick::Dir(d)).collect(),
			Self::Icons => vec![Pick::Icons(true), Pick::Icons(false)],
			Self::Clock => Clock::ALL.iter().map(|&c| Pick::Clock(c)).collect(),
		}
	}

	/// The option `design` shows.
	pub fn current(self, design: &Resolved) -> Pick {
		match self {
			Self::Palette => Pick::Palette(design.palette),
			Self::Fill => Pick::Fill(design.fill),
			Self::Shape => Pick::Shape(design.shape),
			Self::Frame => Pick::Frame(design.frame),
			Self::LineEnd => Pick::LineEnd(design.line_end),
			Self::Gap => Pick::Gap(design.gap),
			Self::Char => Pick::Char(design.char.clone()),
			Self::Separator => Pick::Separator(design.separator),
			Self::Git => Pick::Git(design.git),
			Self::Dir => Pick::Dir(design.dir),
			Self::Icons => Pick::Icons(design.icons),
			Self::Clock => Pick::Clock(design.clock),
		}
	}

	/// Whether the part changes anything in `design`: the shape only with
	/// blocks, separators only with text, the line end and gap only with a
	/// frame (the gap also between the sides of a frameless bar).
	pub fn applies(self, design: &Resolved) -> bool {
		match self {
			Self::Shape => design.fill == Fill::Blocks,
			Self::Separator => design.fill == Fill::Text,
			Self::LineEnd => design.frame != Frame::None,
			_ => true,
		}
	}

	/// Whether the user picked this part (it no longer follows the preset).
	pub fn picked(self, parts: &Parts) -> bool {
		match self {
			Self::Palette => parts.palette.is_some(),
			Self::Fill => parts.fill.is_some(),
			Self::Shape => parts.shape != PromptShape::Auto,
			Self::Frame => parts.frame.is_some(),
			Self::LineEnd => parts.line_end.is_some(),
			Self::Gap => parts.gap.is_some(),
			Self::Char => parts.char.is_some(),
			Self::Separator => parts.separator.is_some(),
			Self::Git => parts.git.is_some(),
			Self::Dir => parts.dir.is_some(),
			Self::Icons => parts.icons.is_some(),
			Self::Clock => parts.clock.is_some(),
		}
	}

	/// `config`'s parts with this part on its next option (the palette's
	/// cycle), wrapping after the last.
	pub fn next(self, config: &PromptConfig) -> Parts {
		let design = config.resolve();
		let picks = self.picks(&design);
		let current = self.current(&design);
		let at = picks.iter().position(|p| *p == current).unwrap_or(0);
		let mut parts = config.parts.clone();
		if let Some(next) = picks.get((at + 1) % picks.len().max(1)) {
			next.apply(&mut parts, config.style);
		}
		parts
	}
}

impl Pick {
	/// The part it is an option of.
	pub const fn part(&self) -> Part {
		match self {
			Self::Palette(_) => Part::Palette,
			Self::Fill(_) => Part::Fill,
			Self::Shape(_) => Part::Shape,
			Self::Frame(_) => Part::Frame,
			Self::LineEnd(_) => Part::LineEnd,
			Self::Gap(_) => Part::Gap,
			Self::Char(_) => Part::Char,
			Self::Separator(_) => Part::Separator,
			Self::Git(_) => Part::Git,
			Self::Dir(_) => Part::Dir,
			Self::Icons(_) => Part::Icons,
			Self::Clock(_) => Part::Clock,
		}
	}

	/// Its label in the picker.
	pub fn title(&self) -> Cow<'_, str> {
		match self {
			Self::Palette(p) => p.title(),
			Self::Fill(f) => f.title(),
			Self::Shape(s) => s.title(),
			Self::Frame(f) => f.title(),
			Self::LineEnd(on) | Self::Icons(on) => Cow::Borrowed(if *on { "On" } else { "Off" }),
			Self::Gap(g) => g.title(),
			Self::Char(PromptChar::Custom(text)) => Cow::Owned(format!("Your own: {text}")),
			Self::Char(c) => Cow::Borrowed(c.title()),
			Self::Separator(s) => s.title(),
			Self::Git(g) => g.title(),
			Self::Dir(d) => d.title(),
			Self::Clock(c) => c.title(),
		}
	}

	/// Its stored name (`data-pick` in the page).
	pub fn name(&self) -> String {
		match self {
			Self::Palette(p) => p.name().to_owned(),
			Self::Fill(f) => f.name().to_owned(),
			Self::Shape(s) => s.name().to_owned(),
			Self::Frame(f) => f.name().to_owned(),
			Self::LineEnd(on) | Self::Icons(on) => String::from(if *on { "on" } else { "off" }),
			Self::Gap(g) => g.name().to_owned(),
			Self::Char(c) => c.name().into_owned(),
			Self::Separator(s) => s.name().to_owned(),
			Self::Git(g) => g.name().to_owned(),
			Self::Dir(d) => d.name().to_owned(),
			Self::Clock(c) => c.name().to_owned(),
		}
	}

	/// Stores this option in `parts` over preset `style`: `None` (the
	/// preset's) when it is the preset's own choice.
	pub fn apply(&self, parts: &mut Parts, style: PromptStyle) {
		let preset = style.parts();
		/// The pick, unless it is the preset's.
		fn over<T: PartialEq>(pick: T, preset: T) -> Option<T> {
			(pick != preset).then_some(pick)
		}
		match self.clone() {
			Self::Palette(p) => parts.palette = over(p, preset.palette),
			Self::Fill(f) => parts.fill = over(f, preset.fill),
			Self::Shape(s) => {
				parts.shape = over(s, preset.shape).unwrap_or(PromptShape::Auto);
			},
			Self::Frame(f) => parts.frame = over(f, preset.frame),
			Self::LineEnd(on) => parts.line_end = over(on, preset.line_end),
			Self::Gap(g) => parts.gap = over(g, preset.gap),
			Self::Char(c) => parts.char = over(c, preset.char),
			Self::Separator(s) => parts.separator = over(s, preset.separator),
			Self::Git(g) => parts.git = over(g, preset.git),
			Self::Dir(d) => parts.dir = over(d, preset.dir),
			Self::Icons(on) => parts.icons = over(on, preset.icons),
			Self::Clock(c) => parts.clock = over(c, preset.clock),
		}
	}
}

/// `config` with `pick` applied (what a hovered option previews).
pub fn with(config: &PromptConfig, pick: &Pick) -> PromptConfig {
	let mut config = config.clone();
	pick.apply(&mut config.parts, config.style);
	config
}

#[cfg(test)]
mod tests {
	use super::*;

	fn config(style: PromptStyle) -> PromptConfig {
		PromptConfig { style, parts: Parts::default() }
	}

	#[test]
	fn the_presets_own_choice_is_stored_as_none() {
		let classic = config(PromptStyle::Classic);
		let preset = PromptStyle::Classic.parts();
		let mut parts = Parts::default();
		Pick::Palette(Palette::Nord).apply(&mut parts, PromptStyle::Classic);
		assert_eq!(parts.palette, Some(Palette::Nord));
		Pick::Palette(preset.palette).apply(&mut parts, PromptStyle::Classic);
		assert_eq!(parts.palette, None);
		Pick::Shape(preset.shape).apply(&mut parts, PromptStyle::Classic);
		assert_eq!(parts.shape, PromptShape::Auto);
		assert!(parts.is_preset());
		assert!(!Part::Palette.picked(&classic.parts));
	}

	#[test]
	fn every_part_shows_the_designs_choice_among_its_options() {
		for style in PromptStyle::ALL
			.into_iter()
			.filter(|&s| s != PromptStyle::Imported)
		{
			let design = config(style).resolve();
			for part in Part::ALL {
				let picks = part.picks(&design);
				assert!(picks.contains(&part.current(&design)), "{style:?} {part:?}");
				assert!(picks.iter().all(|p| p.part() == part));
			}
		}
	}

	#[test]
	fn cycling_a_part_steps_through_its_options_and_wraps() {
		let mut config = config(PromptStyle::Aiden);
		let start = Part::Clock.current(&config.resolve());
		let count = Part::Clock.picks(&config.resolve()).len();
		let mut seen = Vec::new();
		for _ in 0..count {
			config.parts = Part::Clock.next(&config);
			seen.push(Part::Clock.current(&config.resolve()));
		}
		assert_eq!(seen.last(), Some(&start), "wraps back");
		seen.sort_by_key(Pick::name);
		seen.dedup();
		assert_eq!(seen.len(), count, "visits every option");
		assert!(config.parts.is_preset(), "back at the preset's");
	}

	#[test]
	fn parts_that_do_nothing_in_a_design_say_so() {
		let mut parts = Parts::default();
		Pick::Fill(Fill::Text).apply(&mut parts, PromptStyle::Classic);
		Pick::Frame(Frame::None).apply(&mut parts, PromptStyle::Classic);
		let design = PromptConfig { style: PromptStyle::Classic, parts }.resolve();
		assert!(!Part::Shape.applies(&design));
		assert!(Part::Separator.applies(&design));
		assert!(!Part::LineEnd.applies(&design));
		assert!(Part::Palette.applies(&design));
	}

	#[test]
	fn a_custom_prompt_character_is_an_option_while_chosen() {
		let mut parts = Parts::default();
		let own = PromptChar::custom("»").expect("one column");
		Pick::Char(own.clone()).apply(&mut parts, PromptStyle::Aiden);
		let design = PromptConfig { style: PromptStyle::Aiden, parts }.resolve();
		assert_eq!(Part::Char.current(&design), Pick::Char(own.clone()));
		assert_eq!(Part::Char.picks(&design).last(), Some(&Pick::Char(own)));
		assert_eq!(Pick::Char(PromptChar::custom("»").unwrap()).title(), "Your own: »");
	}
}
