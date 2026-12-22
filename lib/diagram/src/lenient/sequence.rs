//! Repairs for sequence diagrams mermaid rejects although their intent is
//! plain.
//!
//! Mermaid ends a statement at a `;` as at a line break, so message and note
//! text can hold neither: `DB-->>P: commit; returns it` and a message
//! wrapped onto the next line are parse errors. [`repair`] keeps such text
//! whole, as `#59;` (the entity mermaid draws as `;`) and `<br/>`:
//!
//! ```text
//! DB-->>P: commit; returns it           DB-->>P: commit#59; returns it
//! S->>A: wrapped as              →      S->>A: wrapped as<br/><input>
//!     <input>
//! ```
//!
//! A `;` still separates statements when another message or note follows it
//! (`A->>B: hi; B->>A: yo`), and a line still starts a statement when it
//! leads with a keyword or is a message.
//!
//! Mermaid's sequence lexer also matches keywords, ignoring case, before
//! participant ids. A participant called `Box`, `End User` or `Note` can be
//! declared but not addressed: `App->>Box: …` and `Note over API,Box: …` are
//! parse errors in mermaid 11.16 and merman alike. [`repair`] then renames
//! such ids to keyword-free ones and keeps the names as labels:
//!
//! ```text
//! participant Box as cloud box          participant _Box as cloud box
//! App->>Box: poll                  →    App->>_Box: poll
//! App->>End User: done                  participant _End_User as End User
//!                                       App->>_End_User: done
//! ```

use std::{fmt::Write, iter, ops::Range};

use aiden_hash::{HashMap, HashSet};

use super::{header, keyword, starts_with_word};
use crate::{Edit, apply_edits};

/// Words mermaid's sequence lexer takes for keywords where a participant id
/// belongs: merman-core's `initial_keyword_precedes_actor`, its menu keywords
/// and the line keywords `title`, `accTitle` and `accDescr`.
const KEYWORDS: &[&str] = &[
	"sequenceDiagram",
	"participant",
	"actor",
	"create",
	"destroy",
	"box",
	"loop",
	"rect",
	"opt",
	"alt",
	"else",
	"par",
	"par_over",
	"and",
	"critical",
	"option",
	"break",
	"end",
	"note",
	"autonumber",
	"off",
	"activate",
	"deactivate",
	"over",
	"links",
	"link",
	"properties",
	"details",
	"title",
	"accTitle",
	"accDescr",
];

/// Note placements, which mermaid matches as a prefix even inside a word.
const PLACEMENTS: &[&str] = &["left of", "right of"];

/// Message arrows in the order merman-core's `signal_type_at` tries them.
const ARROWS: &[&str] = &[
	r"--|\", r"--|/", r"--\\", r"--//", r"/|--", r"\|--", r"//--", r"\\--", r"-|\", r"-|/", r"-\\",
	r"-//", r"/|-", r"\|-", r"//-", r"\\-", "<<-->>", "<<->>", "-->>", "->>", "-->", "->", "--x",
	"-x", "--)", "-)",
];

/// How a statement mentions a participant.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
	/// A `participant`/`actor` declaration; `alias_at` is where ` as <id>`
	/// keeps the id as its label when it has no alias of its own.
	Declare { alias_at: Option<usize> },
	/// A message, note or link menu, which adds the participant when new.
	Use,
	/// `activate`, `deactivate` or `destroy`, which only refer to it.
	Refer,
}

/// A participant id as written in the source.
struct Ref<'a> {
	id:   &'a str,
	at:   Range<usize>,
	role: Role,
}

impl<'a> Ref<'a> {
	fn new(source: &'a str, at: Range<usize>, role: Role) -> Self {
		Self { id: &source[at.clone()], at, role }
	}
}

/// One statement's participant mentions, in source order.
struct Statement<'a> {
	/// Byte offset of its first character, where declarations it needs go.
	start:          usize,
	refs:           Vec<Ref<'a>>,
	/// A message whose sender mermaid reads as a keyword (`Box->>App: …`),
	/// which could also be that keyword's statement (`box …`).
	keyword_sender: bool,
}

/// `source` with its message and note text kept whole ([`text_edits`]), then
/// every participant id mermaid reads as a keyword renamed ([`rename`]);
/// `None` when `source` is no sequence diagram or needs neither.
pub fn repair(source: &str) -> Option<String> {
	let body = body_start(source)?;
	let edits = text_edits(source, body);
	if edits.is_empty() {
		return rename(source, body);
	}
	let mut whole = source.to_owned();
	apply_edits(&mut whole, edits);
	Some(rename(&whole, body).unwrap_or(whole))
}

/// Edits that keep each message and note's text whole: a `;` in it becomes
/// `#59;` unless another message or note follows, and a line that starts no
/// statement goes on after the text before it, past a `<br/>`.
fn text_edits(source: &str, body: usize) -> Vec<Edit> {
	let mut edits = Vec::new();
	// End of the text that closes the previous line, while the next line may
	// continue it (no comment follows it).
	let mut open: Option<usize> = None;
	let mut acc_descr = false;
	let mut line_start = body;
	for line in xutf::lines_str(&source[body..], xutf::LineEnds::Lf) {
		let line = line.with_end();
		let start = line_start;
		line_start += line.len();
		if acc_descr {
			acc_descr = !line.contains('}');
			continue;
		}
		let code = &line[..code_len(line)];
		let text = code.trim();
		if text.is_empty() || text.starts_with("%%") || opens_acc_descr(text) {
			acc_descr = opens_acc_descr(text) && !text.contains('}');
			open = None;
			continue;
		}
		let lead = start + code.len() - code.trim_start().len();
		let end = lead + text.len();

		let mut texted = if let Some(at) = open
			&& !keyword_led(text)
			&& message(source, lead..end).is_none()
		{
			edits.push(Edit { at: at..lead, text: "<br/>".to_owned() });
			true
		} else {
			false
		};
		let separators: Vec<usize> = separators(code).map(|at| start + at).collect();
		let mut statement = lead;
		for (index, &separator) in separators.iter().enumerate() {
			texted = texted || has_text(source, statement..separator);
			let next = separator + 1..separators.get(index + 1).copied().unwrap_or(end);
			if texted && !source[next.clone()].trim().is_empty() && !has_text(source, next) {
				edits.push(Edit { at: separator..separator + 1, text: "#59;".to_owned() });
			} else {
				statement = separator + 1;
				texted = false;
			}
		}
		texted = texted || has_text(source, statement..end);
		open = (texted && line[code.len()..].trim().is_empty()).then_some(end);
	}
	edits
}

/// Whether the statement `source[range]` is a message or a note, whose text
/// runs to the statement's end.
fn has_text(source: &str, range: Range<usize>) -> bool {
	let text = &source[range.clone()];
	let start = range.end - text.trim_start().len();
	match keyword(&source[start..range.end], "note") {
		Some(n) => note(source, start + n..range.end).is_some(),
		None => message(source, start..range.end).is_some(),
	}
}

/// Length of `line`'s statements: up to its line break or the `#` that starts
/// a comment. A `#`, word and `;` is an entity instead (`#59;`), which mermaid
/// decodes after parsing.
fn code_len(line: &str) -> usize {
	let mut at = 0;
	while let Some(found) = line[at..].find(['#', '\n']) {
		let hash = at + found;
		match entity_len(&line[hash..]) {
			Some(n) => at = hash + n,
			None => return hash,
		}
	}
	line.len()
}

/// Offsets of the `;`s in `code` that end a statement, skipping those that
/// close an entity.
fn separators(code: &str) -> impl Iterator<Item = usize> {
	let mut at = 0;
	iter::from_fn(move || {
		while let Some(found) = code[at..].find(['#', ';']) {
			let index = at + found;
			if let Some(n) = entity_len(&code[index..]) {
				at = index + n;
				continue;
			}
			at = index + 1;
			if code.as_bytes()[index] == b';' {
				return Some(index);
			}
		}
		None
	})
}

/// Length of the entity (`#59;`, `#quot;`) `text` starts with.
fn entity_len(text: &str) -> Option<usize> {
	let name = text.strip_prefix('#')?;
	let len = name.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
	(len > 0 && name[len..].starts_with(';')).then_some(len + 2)
}

/// `source` with every participant id mermaid reads as a keyword renamed and
/// its name kept as the label; `None` when it has no such id.
///
/// Participants keep their order: one first added by a message or note gets
/// its declaration right before that statement, as do the participants that
/// statement adds before it.
fn rename(source: &str, body: usize) -> Option<String> {
	let mut statements = statements(source, body);
	// A keyword-led message is taken for one only when the diagram names its
	// sender elsewhere, so `box`, `loop` or `alt` labels that hold an arrow
	// stay as written.
	let named: HashSet<&str> = statements
		.iter()
		.filter(|statement| !statement.keyword_sender)
		.flat_map(|statement| statement.refs.iter().map(|mention| mention.id))
		.collect();
	statements.retain(|statement| {
		!statement.keyword_sender
			|| statement
				.refs
				.first()
				.is_some_and(|sender| named.contains(sender.id))
	});

	let renamed = renamed(&statements);
	if renamed.is_empty() {
		return None;
	}
	let mut taken: HashSet<String> = statements
		.iter()
		.flat_map(|statement| &statement.refs)
		.map(|mention| mention.id.to_owned())
		.collect();
	let names: HashMap<&str, String> = renamed
		.into_iter()
		.map(|id| (id, fresh_id(id, &mut taken)))
		.collect();

	let mut edits = Vec::new();
	let mut seen = HashSet::default();
	for statement in &statements {
		let mut declarations = String::new();
		for mention in &statement.refs {
			let added = mention.role != Role::Refer && seen.insert(mention.id);
			let Some(name) = names.get(mention.id) else {
				continue;
			};
			edits.push(Edit { at: mention.at.clone(), text: name.clone() });
			match mention.role {
				Role::Declare { alias_at: Some(at) } => {
					edits.push(Edit { at: at..at, text: format!(" as {}", mention.id) });
				},
				Role::Use if added => {
					let _ = writeln!(declarations, "participant {name} as {}", mention.id);
				},
				_ => {},
			}
		}
		if !declarations.is_empty() {
			edits.push(Edit { at: statement.start..statement.start, text: declarations });
		}
	}
	let mut repaired = source.to_owned();
	apply_edits(&mut repaired, edits);
	Some(repaired)
}

/// Ids to rename, in order of first mention: those mermaid reads as keywords,
/// plus the participants a statement adds before one of those, whose
/// declarations then go before that statement in the same order.
fn renamed<'a>(statements: &[Statement<'a>]) -> Vec<&'a str> {
	let mut renamed: Vec<&str> = Vec::new();
	let mut seen = HashSet::default();
	for statement in statements {
		let mut added = Vec::new();
		for mention in &statement.refs {
			if keyword_led(mention.id) && !renamed.contains(&mention.id) {
				renamed.push(mention.id);
			}
			if mention.role != Role::Refer && seen.insert(mention.id) {
				added.push(mention);
			}
		}
		let last = added
			.iter()
			.rposition(|mention| mention.role == Role::Use && keyword_led(mention.id));
		if let Some(last) = last {
			for mention in &added[..=last] {
				if !renamed.contains(&mention.id) {
					renamed.push(mention.id);
				}
			}
		}
	}
	renamed
}

/// A keyword-free id for `id` that no participant uses: `_` and its letters
/// and digits, other characters as `_` (`End User` → `_End_User`).
fn fresh_id(id: &str, taken: &mut HashSet<String>) -> String {
	let base: String = iter::once('_')
		.chain(
			id.chars()
				.map(|c| if c.is_alphanumeric() { c } else { '_' }),
		)
		.collect();
	let mut name = base.clone();
	let mut n = 1;
	while !taken.insert(name.clone()) {
		n += 1;
		name = format!("{base}{n}");
	}
	name
}

/// Whether mermaid reads `id` as a keyword where a participant belongs.
fn keyword_led(id: &str) -> bool {
	KEYWORDS.iter().any(|word| starts_with_word(id, word))
		|| PLACEMENTS.iter().any(|placement| {
			id.get(..placement.len())
				.is_some_and(|head| head.eq_ignore_ascii_case(placement))
		})
}

/// Byte offset where the statements of the sequence diagram in `source`
/// begin: past front matter, comments and the `sequenceDiagram` header.
fn body_start(source: &str) -> Option<usize> {
	let header = header(source)?;
	starts_with_word(&source[header.clone()], "sequenceDiagram")
		.then_some(header.start + "sequenceDiagram".len())
}

/// The statements from `body` on that mention participants: one per line or
/// `;`-separated part of one, skipping comments and `accDescr { … }` blocks.
fn statements(source: &str, body: usize) -> Vec<Statement<'_>> {
	let mut statements = Vec::new();
	let mut acc_descr = false;
	let mut line_start = body;
	for line in xutf::lines_str(&source[body..], xutf::LineEnds::Lf) {
		let line = line.with_end();
		let start = line_start;
		line_start += line.len();
		if acc_descr {
			acc_descr = !line.contains('}');
			continue;
		}
		let code = &line[..code_len(line)];
		if code.trim_start().starts_with("%%") {
			continue;
		}
		let mut part_start = 0;
		for part_end in separators(code).chain(iter::once(code.len())) {
			let part = &code[part_start..part_end];
			let at = start + part_end - part.trim_start().len();
			part_start = part_end + 1;
			let text = part.trim();
			if text.is_empty() {
				continue;
			}
			if opens_acc_descr(text) {
				acc_descr = !text.contains('}');
				continue;
			}
			statements.extend(statement(source, at..at + text.len()));
		}
	}
	statements
}

/// Whether `text` opens a multi-line `accDescr { … }` block.
fn opens_acc_descr(text: &str) -> bool {
	let word = "accDescr";
	text
		.get(..word.len())
		.is_some_and(|head| head.eq_ignore_ascii_case(word))
		&& text[word.len()..].trim_start().starts_with('{')
}

/// The participants the trimmed statement `source[range]` mentions; `None`
/// when it mentions none.
fn statement(source: &str, range: Range<usize>) -> Option<Statement<'_>> {
	let Range { start, end } = range;
	let text = &source[range.clone()];
	let one = |refs| Some(Statement { start, refs, keyword_sender: false });

	let declared = keyword(text, "create").map_or(start, |n| start + n);
	let declaration_text = &source[declared..end];
	if let Some(n) =
		keyword(declaration_text, "participant").or_else(|| keyword(declaration_text, "actor"))
	{
		return one(vec![declaration(source, declared + n..end)?]);
	}
	if let Some(n) = keyword(text, "note")
		&& let Some(refs) = note(source, start + n..end)
	{
		return one(refs);
	}
	for word in ["activate", "deactivate", "destroy"] {
		if let Some(n) = keyword(text, word) {
			let at =
				id_until(source, start + n..end, |rest| rest.starts_with([',', ':', '<', '>', '@']))?;
			return one(vec![Ref::new(source, at, Role::Refer)]);
		}
	}
	for word in ["links", "link", "properties", "details"] {
		if let Some(n) = keyword(text, word)
			&& let Some(at) = labeled(source, start + n..end)
		{
			return one(vec![Ref::new(source, at, Role::Use)]);
		}
	}

	let refs = message(source, range)?;
	let keyword_sender = keyword_led(refs[0].id);
	Some(Statement { start, refs, keyword_sender })
}

/// The id of the declaration whose id starts `range`, and where its label
/// goes when it has no alias (after the id or its `@{ … }` config).
fn declaration(source: &str, range: Range<usize>) -> Option<Ref<'_>> {
	let text = &source[range.clone()];
	// As in mermaid, ` as ` ends the id only while the id has no whitespace.
	let mut spaced = false;
	let mut end = text.len();
	for (i, c) in text.char_indices() {
		if matches!(c, ',' | ':' | '<' | '>' | '@') {
			end = i;
			break;
		}
		if c.is_whitespace() {
			if !spaced && alias_follows(&text[i..]) {
				end = i;
				break;
			}
			spaced = true;
		}
	}
	let id = text[..end].trim_end();
	if id.is_empty() {
		return None;
	}
	let id_end = range.start + id.len();
	let after = &text[id.len()..];
	let (label_at, rest) = match after.trim_start().strip_prefix("@{") {
		Some(config) => {
			let close = config.find('}')?;
			(range.end - config.len() + close + 1, &config[close + 1..])
		},
		None => (id_end, after),
	};
	let alias_at = (!alias_follows(rest)).then_some(label_at);
	Some(Ref::new(source, range.start..id_end, Role::Declare { alias_at }))
}

/// Whether `text` is whitespace and then a declaration's `as <label>`.
fn alias_follows(text: &str) -> bool {
	let rest = text.trim_start();
	rest.len() < text.len() && keyword(rest, "as").is_some()
}

/// The participants of the note whose placement starts `range` (`left of A:
/// …`, `right of A: …`, `over A: …`, `over A,B: …`).
fn note(source: &str, range: Range<usize>) -> Option<Vec<Ref<'_>>> {
	let text = &source[range.clone()];
	let n = PLACEMENTS
		.iter()
		.chain(&["over"])
		.find_map(|placement| keyword(text, placement))?;
	let first = id_until(source, range.start + n..range.end, actor_stop)?;
	let rest = source[first.end..range.end].trim_start();
	let mut refs = vec![Ref::new(source, first, Role::Use)];
	match rest.strip_prefix(',') {
		Some(after) => {
			let second = labeled(source, range.end - after.len()..range.end)?;
			refs.push(Ref::new(source, second, Role::Use));
		},
		None if rest.starts_with(':') => {},
		None => return None,
	}
	Some(refs)
}

/// The sender and receiver of the message `source[range]` (`A->>B: …`,
/// `A->>+B: …`, `A()->>()B: …`).
fn message(source: &str, range: Range<usize>) -> Option<Vec<Ref<'_>>> {
	let from = id_until(source, range.clone(), actor_stop)?;
	let mut rest = source[from.end..range.end].trim_start();
	rest = rest.strip_prefix("()").map_or(rest, str::trim_start);
	rest = rest[arrow_at(rest)?.len()..].trim_start();
	rest = rest.strip_prefix(['+', '-']).map_or(rest, str::trim_start);
	rest = rest.strip_prefix("()").unwrap_or(rest);
	let to = labeled(source, range.end - rest.len()..range.end)?;
	Some(vec![Ref::new(source, from, Role::Use), Ref::new(source, to, Role::Use)])
}

/// The id starting `range` when a `:` and the statement's text follow it.
fn labeled(source: &str, range: Range<usize>) -> Option<Range<usize>> {
	let at = id_until(source, range.clone(), actor_stop)?;
	source[at.end..range.end]
		.trim_start()
		.starts_with(':')
		.then_some(at)
}

/// Where a participant id ends in a message, note or menu, as in mermaid.
fn actor_stop(rest: &str) -> bool {
	rest.starts_with([',', ':', '<', '>', '+', '/', '\\', '(', ')'])
		|| rest.starts_with("--")
		|| arrow_at(rest).is_some()
}

/// The message arrow `rest` starts with.
fn arrow_at(rest: &str) -> Option<&'static str> {
	ARROWS.iter().copied().find(|arrow| rest.starts_with(arrow))
}

/// The trimmed id at the start of `range`, ending where `stop` holds for the
/// rest of the range.
fn id_until(
	source: &str,
	range: Range<usize>,
	stop: impl Fn(&str) -> bool,
) -> Option<Range<usize>> {
	let text = &source[range.clone()];
	let lead = text.len() - text.trim_start().len();
	let text = &text[lead..];
	let end = text
		.char_indices()
		.map(|(i, _)| i)
		.find(|&i| stop(&text[i..]))
		.unwrap_or(text.len());
	let id = text[..end].trim_end();
	let start = range.start + lead;
	(!id.is_empty()).then(|| start..start + id.len())
}
