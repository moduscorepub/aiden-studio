//! The documented theme API. This is the contract kit exposes to theme
//! authors, not an inventory of variables required by the CSS compiler.

use std::sync::LazyLock;

pub use aiden_ui::css::syntax::ValueSyntax;
use aiden_ui::css::{DeclValue, Declaration, Stylesheet};

use crate::ThemePack;

/// One theme property that kit reads without a fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
	/// CSS custom property name, including the leading dashes.
	pub name:   String,
	/// Accepted CSS values.
	pub syntax: ValueSyntax,
	/// What the property controls.
	pub doc:    String,
}

macro_rules! theme {
	($($name:literal, $syntax:literal, $doc:literal;)*) => {
		/// The theme contract as text, one property per line.
		pub const CONTRACT: &str = concat!($( $name, " ", $syntax, " ", stringify!($doc), "\n", )*);

		static TOKENS: LazyLock<Vec<Token>> = LazyLock::new(|| {
			[$(($name, $syntax, $doc)),*].into_iter().map(|(name, syntax, doc)| Token {
				name: name.into(),
				syntax: ValueSyntax::parse(syntax).expect("valid kit token syntax"),
				doc: doc.into(),
			}).collect()
		});
	};
}

theme! {
	"--t1", "<color>", "Primary text: labels, values, the active row.";
	"--t2", "<color>", "Secondary text: buttons and rows at rest, keycaps.";
	"--t3", "<color>", "Tertiary text: hints, group heads, icons.";
	"--t4", "<color>", "Faint text: counts, disabled items, idle status dots.";
	"--l1", "<color>", "The faintest hairline: separators, card rings.";
	"--l2", "<color>", "Segmented outlines and popover edges.";
	"--l3", "<color>", "Hovered rims and stronger rules.";
	"--l4", "<color>", "The strongest line: grid rules.";
	"--bg-1", "<color>", "Sunken surface: text and search fields.";
	"--bg-2", "<color>", "The page: window chrome and the sidebar's ground.";
	"--bg-3", "<color>", "The pane content sits on: trees, web views, preferences.";
	"--bg-4", "<color>", "A card on the pane: settings groups, code blocks, table heads.";
	"--bg-5", "<color>", "A raised card: hovered cards, secondary raised surfaces.";
	"--fill-1", "<color>", "The faintest wash: a container or card on glass, zebra stripes.";
	"--fill-2", "<color>", "A flat control or hovered row at rest, inline chips.";
	"--fill-3", "<color>", "A hovered control, an idle selection, an active chip.";
	"--fill-4", "<color>", "A pressed control or row.";
	"--pop-fill", "<color>", "What paints over floating glass: transparent, or a layout's solid material.";
	"--pop-filter", "<filter-value-list> | none", "The material of floating glass (`glass()`): menus, popovers, tooltips, bars.";
	"--pop-shadow", "<shadow>", "The edge and drop shadow of floating glass.";
	"--pop-shadow-busy", "<shadow>", "That shadow, deeper over a busy backdrop.";
	"--glass-t1", "<color>", "Primary text on small glass: tooltips.";
	"--glass-t2", "<color>", "Secondary text on small glass.";
	"--glass-t3", "<color>", "Tertiary text on small glass: shortcuts.";
	"--glass-t4", "<color>", "Faint text on small glass.";
	"--glass-l1", "<color>", "The faintest line on small glass.";
	"--glass-l2", "<color>", "Rims and keycap edges on small glass.";
	"--accent", "<color>", "Focus edges, selection marks, active controls.";
	"--accent-ink", "<color>", "Accent text and glyphs on neutral or tinted surfaces.";
	"--accent-fill", "<color>", "Accent under white text or glyphs (checked boxes).";
	"--accent-fill-hover", "<color>", "`--accent-fill` under the pointer.";
	"--accent-fill-press", "<color>", "`--accent-fill` while pressed.";
	"--accent-tint", "<color>", "A soft accent wash: chips, callouts, hovered tints.";
	"--accent-tint-strong", "<color>", "A strong accent wash: active tinted controls, search hits.";
	"--accent-border", "<color>", "The hairline around an accent-tinted chip or callout.";
	"--accent-ring", "<color>", "An accent focus ring, active border or drop-target outline.";
	"--ok", "<color>", "Success: done status dots.";
	"--ok-ink", "<color>", "Success text and glyphs.";
	"--ok-tint", "<color>", "A soft success wash.";
	"--warn", "<color>", "Warnings.";
	"--warn-ink", "<color>", "Warning text and glyphs.";
	"--warn-tint", "<color>", "A soft warning wash.";
	"--warn-border", "<color>", "The hairline around a warning-tinted chip.";
	"--bad", "<color>", "Errors and destructive actions.";
	"--bad-ink", "<color>", "Danger text and glyphs on danger tints.";
	"--bad-fill", "<color>", "Errors under white text (destructive buttons).";
	"--bad-fill-hover", "<color>", "`--bad-fill` under the pointer.";
	"--bad-fill-press", "<color>", "`--bad-fill` while pressed.";
	"--bad-tint", "<color>", "A soft danger wash.";
	"--bad-tint-strong", "<color>", "A strong danger wash.";
	"--bad-border", "<color>", "The hairline around a danger-tinted chip.";
	"--bad-ring", "<color>", "A danger ring or outline.";
	"--live", "<color>", "Live activity: the pinging status dot.";
	"--grad", "<image>", "The fill of accent buttons.";
	"--grad-ink", "<color>", "Text and glyphs on `--grad`.";
	"--modal-fill", "<color>", "What paints over a dialog card's glass: transparent, or a layout's solid material.";
	"--modal-filter", "<filter-value-list> | none", "The material of dialog cards (`glass()`).";
	"--modal-shadow", "<shadow>", "The edge and drop shadow of dialog cards.";
	"--modal-shadow-busy", "<shadow>", "That shadow, deeper over a busy backdrop.";
	"--modal-dim", "<color>", "The dim over what a dialog covers.";
	"--modal-dim-filter", "<filter-value-list> | none", "The backdrop filter of that dim.";
	"--row-cur", "<color>", "The plate under the current row: the theme's selection face, ink on glass.";
	"--row-press", "<color>", "The plate under a row while pressed.";
	"--row-focus", "<shadow>", "The ring of a row the keyboard is on.";
	"--sel-bg", "<color>", "The lifted card under the selected row of a sidebar-like list.";
	"--sel-shadow", "<shadow>", "The ring and drop of that lifted card.";
	"--sans", "<font-family>", "Interface text.";
	"--mono", "<font-family>", "Keycaps, counts, code and identifiers.";
	"--r-chip", "<length>", "Corner radius for chips.";
	"--row-r", "<length>", "Corner radius of row plates.";
	"--ctl-h-sm", "<length>", "Height of dense controls.";
	"--ctl-h", "<length>", "Height of regular controls.";
	"--ctl-h-lg", "<length>", "Height of the hero action.";
	"--ctl-r-sm", "<length>", "Corner radius of dense controls.";
	"--ctl-r", "<length>", "Corner radius of regular controls and fields.";
	"--ctl-r-touch", "<length>", "Corner radius of touch-size controls.";
	"--menu-row", "<length>", "Height of a menu row.";
	"--menu-pad", "<length>", "Inset of a menu's rows from its edge.";
	"--kbd-tip", "<length>", "Size of a keycap in a tooltip.";
	"--fs-chrome", "<length>", "Font size of interface chrome.";
	"--lh-chrome", "<length>", "Line height of interface chrome.";
	"--fs-meta", "<length>", "Font size of metadata: counts, hints.";
	"--fs-cap", "<length>", "Font size of caps: group heads, badges.";
	"--leave-pop", "<time>", "How long a popover's exit fade runs.";
	"--leave-modal", "<time>", "How long a dialog's exit fade runs.";
	"--ease", "<easing-function>", "Fades and color changes.";
	"--out", "<easing-function>", "Arrivals and moves: popovers, thumbs, rows.";
}

/// Every custom property kit's sheets read from a theme without a fallback,
/// with its syntax and what kit paints with it, in contract order.
#[must_use]
pub fn tokens() -> &'static [Token] {
	&TOKENS
}

/// The [`tokens`] no sheet of `pack` declares (in any rule), in contract
/// order.
///
/// Empty for a complete design system; most of them for an overlay
/// that extends one. Visits every compiled declaration: for tests and tools,
/// not per frame.
#[must_use]
pub fn missing_tokens(pack: &ThemePack) -> Vec<&'static Token> {
	let mut declared = Vec::new();
	for sheet in pack.tokens.iter().chain(pack.skins) {
		declared.extend(declarations(sheet.compiled).filter_map(|d| match &d.value {
			DeclValue::Custom { name, .. } if name.starts_with("--") => Some(name.as_str()),
			_ => None,
		}));
	}
	tokens()
		.iter()
		.filter(|token| !declared.iter().any(|name| *name == token.name))
		.collect()
}

/// Every declaration of `sheet`: its rules', then its keyframes'.
fn declarations(sheet: &Stylesheet) -> impl Iterator<Item = &Declaration> {
	let rules = sheet.rules.iter().flat_map(|rule| &rule.declarations);
	let frames = sheet
		.keyframes
		.iter()
		.flat_map(|keyframes| &keyframes.frames)
		.flat_map(|frame| &frame.declarations);
	rules.chain(frames)
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeSet;

	use aiden_ui::css::{DeclValue, parse_stylesheet};

	use super::{declarations, tokens};
	use crate::{
		FIELD_SHEET, KBD_SHEET, POPOVER_SHEET, SHEETS, SLIDER_SHEET, TOAST_SHEET, TOOLTIP_SHEET,
		sheets::BASE,
	};

	/// Custom properties kit's widgets set inline (`ui.style(el).var(..)`):
	/// a segmented control's segment count, a tree node's depth, a grid's
	/// header and filter row heights.
	const INLINE: &[&str] = &["--n", "--d", "--gr-head-h", "--gr-extra-h"];

	/// The custom properties `text` reads through `var()` without a
	/// fallback.
	fn unfallbacked(text: &str, out: &mut BTreeSet<String>) {
		let mut rest = text;
		while let Some(at) = rest.find("var(") {
			rest = rest[at + 4..].trim_start();
			let end = rest
				.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
				.unwrap_or(rest.len());
			let (name, after) = rest.split_at(end);
			if name.starts_with("--") && after.trim_start().starts_with(')') {
				out.insert(name.to_owned());
			}
			rest = after;
		}
	}

	/// Every `var(--x)` without a fallback in kit's sheets names a token or
	/// a property kit defines itself, and every token is read that way.
	#[test]
	fn tokens_are_what_kit_reads() {
		let mut read = BTreeSet::new();
		let mut defined: BTreeSet<String> = INLINE.iter().map(|&n| n.to_owned()).collect();
		<crate::Kit as aiden_ui::Plugin>::register();
		for sheet in SHEETS.iter().chain([
			&BASE,
			&TOAST_SHEET,
			&TOOLTIP_SHEET,
			&POPOVER_SHEET,
			&SLIDER_SHEET,
			&FIELD_SHEET,
			&KBD_SHEET,
		]) {
			let (parsed, errors) = parse_stylesheet(sheet.css, sheet.name);
			assert!(errors.is_empty(), "{}: {errors:?}", sheet.name);
			for decl in declarations(&parsed) {
				match &decl.value {
					DeclValue::Unresolved(text) => unfallbacked(text, &mut read),
					DeclValue::Custom { name, value } => {
						defined.insert(name.to_string());
						unfallbacked(value, &mut read);
					},
					DeclValue::Value(_) | DeclValue::Bound(_) => {},
				}
			}
		}
		let tokens: BTreeSet<String> = tokens().iter().map(|t| t.name.clone()).collect();
		let untyped: Vec<_> = read
			.difference(&tokens)
			.filter(|n| !defined.contains(*n))
			.collect();
		assert!(
			untyped.is_empty(),
			"kit reads undocumented theme properties without a fallback: {untyped:?}"
		);
		let unread: Vec<_> = tokens.difference(&read).collect();
		assert!(unread.is_empty(), "no kit sheet reads these theme properties: {unread:?}");
	}

	#[test]
	fn compiled_rail_grammars_match_the_registered_longhands() {
		<crate::Kit as aiden_ui::Plugin>::register();
		let mut rail = aiden_ui::css::syntax::Extensions::default();
		rail.rail();
		assert!(!rail.properties.is_empty());
		for extension in &rail.properties {
			let property = aiden_ui::css::Property::from_name(extension.name)
				.unwrap_or_else(|| panic!("kit registers no `{}`", extension.name));
			for sample in extension.syntax.samples().unwrap_or_default() {
				assert!(
					aiden_ui::css::parse_value(property, &sample).is_ok(),
					"{}: {sample}",
					extension.name
				);
			}
		}
	}
}
