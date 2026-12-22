//! The one renderer: a prompt's facts ([`Facts`]: the shell's state and the
//! values Aiden computed) drawn in a design ([`Resolved`]: a preset's parts
//! with the user's picks over them).
//!
//! The layout's elements are formatted into segments, each with a role
//! ([`format`]); the palette gives every role its colors on the screen's
//! background, light or dark ([`colors`]); the fill makes them blocks the
//! terminal draws in the design's shape ([`BarLook::Shaped`]) or colored
//! text with separators between ([`BarLook::Styled`]); the frame, its line
//! ends, the gap and the prompt character make the bar's ends and the
//! prompt drawn over the shell's blank columns.

mod format;
mod icons;
#[cfg(test)]
mod tests;

use self::format::{Piece, Seg, segments};
use super::{
	BarLook, Block, ShapedBar, StyledBar, StyledRun, StyledText,
	design::{
		Fill, Frame, Gap, Palette, Resolved, Role, RoleColors, Separator, TermColors, colors,
		aiden_tinted,
	},
	facts::Facts,
	model::{PromptConfig, ShellState, Values},
};
use crate::cell::Color;

/// The color a payload names: a palette index, `#rrggbb` or one of p10k's
/// color names; the default for anything else.
pub(super) fn color(name: &str) -> Color {
	if let Some(hex) = name.strip_prefix('#')
		&& hex.len() == 6
		&& let Ok(n) = u32::from_str_radix(hex, 16)
	{
		let [_, r, g, b] = n.to_be_bytes();
		return Color::Rgb(aiden_color::Rgb8::new(r, g, b));
	}
	name
		.parse::<u8>()
		.ok()
		.or_else(|| icons::color(name))
		.map_or(Color::Default, Color::Indexed)
}

/// Icon `name` from p10k's `nerdfont-v3` table, with its default padding.
pub(super) fn icon(name: &str) -> Option<std::borrow::Cow<'static, str>> {
	icons::icon(name, false)
}

/// What a Aiden bar draws.
pub(super) struct Drawn {
	/// The bar.
	pub look:      BarLook,
	/// The prompt over the shell's blank columns.
	pub prefix:    StyledText,
	/// A blank row goes above the bar.
	pub spaced:    bool,
	/// What a collapsed bar's row shows: the prompt character without the
	/// frame.
	pub transient: StyledText,
}

/// What `config` draws for `state` and `values` on a screen in directory
/// `cwd` ([`Facts::new`]) with a dark background (`dark`: the palette's
/// variant) and the terminal's colors (`term`, for the `aiden` palette's
/// tints); [`super::PromptStyle::Imported`] draws `aiden`'s design.
pub(super) fn render(
	config: &PromptConfig,
	state: &ShellState,
	values: &Values,
	cwd: &str,
	dark: bool,
	term: Option<&TermColors>,
) -> Drawn {
	let (facts, extra) = Facts::new(state, values, cwd);
	let design = config.resolve();
	let left = segments(&design.layout.left, &facts, &extra, &design);
	let right = segments(&design.layout.right, &facts, &extra, &design);
	Painter { design: &design, dark, term }.draw(&facts, &left, &right)
}

/// Draws segments in a design's colors and pieces.
struct Painter<'a> {
	/// The design.
	design: &'a Resolved,
	/// The background is dark.
	dark:   bool,
	/// The terminal's colors, which the `aiden` palette tints from.
	term:   Option<&'a TermColors>,
}

impl Painter<'_> {
	/// `role`'s colors.
	fn colors(&self, role: Role) -> RoleColors {
		match self.term {
			Some(term) if self.design.palette == Palette::Aiden => aiden_tinted(role, term),
			_ => colors(self.design.palette, role, self.dark),
		}
	}

	/// `text` in `role`'s text color.
	fn text(&self, text: impl Into<String>, role: Role) -> StyledRun {
		StyledRun { text: text.into(), fg: self.colors(role).text, ..StyledRun::default() }
	}

	/// The bar, its prompt and transient prompt for `left` and `right`.
	fn draw(&self, facts: &Facts, left: &[Seg], right: &[Seg]) -> Drawn {
		let d = self.design;
		let framed = d.frame != Frame::None;
		let (top, bottom) = match d.frame {
			Frame::Square => ("┌─", "└─"),
			_ => ("╭─", "╰─"),
		};
		let piece = |text: &str| -> StyledText {
			if text.is_empty() {
				StyledText::default()
			} else {
				StyledText(vec![self.text(text, Role::Frame)])
			}
		};
		let ends = framed && d.line_end;
		let prefix = piece(if framed { top } else { "" });
		let suffix = piece(if ends { "─╮" } else { "" });
		let end = piece(if ends { "─╯" } else { "" });
		let gap = match d.gap {
			Gap::None => None,
			Gap::Line => Some(piece("─")),
			Gap::Dots => Some(piece("·")),
		};
		let look = match d.fill {
			Fill::Blocks => BarLook::Shaped(ShapedBar {
				prefix,
				suffix,
				gap,
				left: left.iter().map(|seg| self.block(seg)).collect(),
				right: right.iter().map(|seg| self.block(seg)).collect(),
				indent: 0,
				end,
				form: d.shape.form(),
			}),
			Fill::Text => {
				// A framed text bar's segments start a column after the frame.
				let prefix = if framed {
					piece(&format!("{top} "))
				} else {
					prefix
				};
				let suffix = if ends { piece(" ─╮") } else { suffix };
				BarLook::Styled(StyledBar {
					prefix,
					left: self.texts(left),
					gap,
					right: self.texts(right),
					suffix,
					end,
					indent: 0,
				})
			},
		};
		let char = self.char(facts);
		let mut prompt = StyledText(Vec::new());
		if framed {
			prompt.0.push(self.text(bottom, Role::Frame));
		}
		prompt.0.extend(char.0.iter().cloned());
		Drawn { look, prefix: prompt, spaced: d.spaced, transient: char }
	}

	/// The prompt character and a space: in [`Role::CharErr`] after a
	/// failure, else [`Role::CharOk`]; mirrored in vi's command mode, `V` in
	/// visual mode, `▶` overtyping.
	fn char(&self, facts: &Facts) -> StyledText {
		let role = if facts.status == 0 {
			Role::CharOk
		} else {
			Role::CharErr
		};
		let glyph = match facts.vi.as_str() {
			"normal" => self.design.char.normal_glyph(),
			"visual" => "V",
			"overtype" => "▶",
			_ => self.design.char.glyph(),
		};
		StyledText(vec![StyledRun { bold: true, ..self.text(glyph, role) }, StyledRun {
			text: " ".into(),
			..StyledRun::default()
		}])
	}

	/// A segment as a block: its icon and text in the role's color on its
	/// block's, a space each side.
	fn block(&self, seg: &Seg) -> Block {
		let colors = self.colors(seg.role);
		let fg = if colors.on_block == Color::Default {
			self.colors(Role::TextOnBlock).on_block
		} else {
			colors.on_block
		};
		let mut text = String::from(" ");
		if let Some(icon) = &seg.icon {
			text += icon;
			if !seg.pieces.iter().all(|p| p.text.is_empty()) {
				text.push(' ');
			}
		}
		let mut runs = vec![StyledRun { text, fg, ..StyledRun::default() }];
		runs.extend(seg.pieces.iter().map(|p| StyledRun {
			text: p.text.clone(),
			fg,
			bold: p.bold,
			..StyledRun::default()
		}));
		runs.push(StyledRun { text: " ".into(), fg, ..StyledRun::default() });
		Block { bg: colors.block, text: merge(runs), joined: false }
	}

	/// Segments as colored text, each with the separator before it (none
	/// before the first).
	fn texts(&self, segs: &[Seg]) -> Vec<StyledText> {
		segs
			.iter()
			.enumerate()
			.map(|(at, seg)| {
				let mut runs = if at == 0 {
					Vec::new()
				} else {
					self.separator(seg)
				};
				let fg = self.colors(seg.role).text;
				if let Some(icon) = &seg.icon {
					let mut icon = icon.clone();
					if !seg.pieces.iter().all(|p| p.text.is_empty()) {
						icon.push(' ');
					}
					runs.push(StyledRun { text: icon, fg, ..StyledRun::default() });
				}
				runs.extend(seg.pieces.iter().map(|p: &Piece| StyledRun {
					text: p.text.clone(),
					fg: p.role.map_or(fg, |role| self.colors(role).text),
					bold: p.bold,
					..StyledRun::default()
				}));
				merge(runs)
			})
			.collect()
	}

	/// What goes before `seg` after another segment: the design's
	/// separator, Starship's word for it with [`Separator::Words`].
	fn separator(&self, seg: &Seg) -> Vec<StyledRun> {
		let sep = |text: &str| vec![self.text(text, Role::Separator)];
		match self.design.separator {
			Separator::Space => vec![StyledRun { text: " ".into(), ..StyledRun::default() }],
			Separator::Dot => sep(" · "),
			Separator::Bar => sep(" | "),
			Separator::Words => {
				let word = match seg.role {
					_ if seg.element == "command_execution_time" => "took",
					_ if seg.element == "time" => "at",
					Role::VcsClean | Role::VcsDirty | Role::VcsConflict | Role::Cloud => "on",
					Role::Lang => "via",
					_ => "",
				};
				if word.is_empty() {
					sep(" ")
				} else {
					sep(&format!(" {word} "))
				}
			},
		}
	}
}

/// `runs` with neighbors in the same style joined and empty ones dropped.
fn merge(runs: Vec<StyledRun>) -> StyledText {
	let mut out: Vec<StyledRun> = Vec::new();
	for run in runs.into_iter().filter(|r| !r.text.is_empty()) {
		match out.last_mut() {
			Some(last) if last.same_style(&run) => {
				last.text += &run.text;
			},
			_ => out.push(run),
		}
	}
	StyledText(out)
}
