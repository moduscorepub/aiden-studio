// What the prototype's `renderMarkdown` draws, brought to the omp rich-block spec the Rust parser
// and kit's view follow (`lib/markdown/src/lib.rs`, `Block::Callout`):
//
// - A quote whose first line is `> [!KIND] Title` (or names a kind by an alias: `info`, `hint`,
//   `warn`, `danger`, `error`) is a callout; the prototype left those quotes. The title is the rest
//   of the marker line (plain text in the fixtures).
// - Every callout's body opens with its title line, `div.co-title`: the title, else the kind's
//   label.
// - A code span that is one file location (`src/foo.ts:42`) is a chip: `code.md-loc.ref` with
//   `data-go` the location's `#L…` target (`lib/markdown/src/location.rs`), a tab stop and the
//   file glyph, the text after them; a workspace artifact path (`docs/a.md`) is `code.ref` with
//   `data-go` the path as written (`lib/markdown-view/src/lib.rs`, `loc_chip`).
//
// `gen.ts` runs it on every rendered page; `bun tools/oracle/markdown/spec.ts` runs it on the
// fixtures already written (the prototype page need not be at hand).

import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const KINDS: Record<string, string> = {
	note: 'note',
	info: 'note',
	tip: 'tip',
	hint: 'tip',
	important: 'important',
	warning: 'warning',
	warn: 'warning',
	caution: 'caution',
	danger: 'caution',
	error: 'caution',
	insight: 'insight',
};

const LABELS: Record<string, string> = {
	note: 'Note',
	tip: 'Tip',
	important: 'Important',
	warning: 'Warning',
	caution: 'Caution',
	insight: 'Insight',
};

// The prototype's callout icons (`IC.warn` for warning and caution, `IC.info` for the rest).
const ICON_INFO =
	'<svg class="ico co-ic" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="6.25"/><path d="M8 7.25v3.75M8 4.9v.1"/></svg>';
const ICON_WARN =
	'<svg class="ico co-ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2.25 14.25 13H1.75z"/><path d="M8 6.5v3M8 11.25v.1"/></svg>';

// A location chip's file glyph (`Icon::File`): kit paints icons, so the element itself is empty.
const CHIP_ICON = '<svg class="ico md-loc-ic"></svg>';

/** `s` as a whole file location (`src/a.rs:3`, `a.rs:3:7`, `a.rs:10-20`), as the `#L…` target
 *  [`Location::href`] writes (`lib/markdown/src/location.rs`). */
function locationHref(s: string): string | null {
	const pathByte = (c: string | undefined) => c !== undefined && /[A-Za-z0-9_.@+-]/.test(c);
	const digits = (at: number): [number, number] | null => {
		let n = 0;
		while (at + n < s.length && s[at + n] >= '0' && s[at + n] <= '9') n++;
		return n >= 1 && n <= 7 ? [Number(s.slice(at, at + n)), at + n] : null;
	};
	let i = 0;
	let slash = false;
	if (s[i] === '/') {
		i = 1;
		slash = true;
	} else if (s.startsWith('~/')) {
		i = 2;
		slash = true;
	} else {
		while (s.startsWith('./', i) || s.startsWith('../', i)) {
			i += s.startsWith('../', i) ? 3 : 2;
			slash = true;
		}
	}
	let segment = i;
	for (;;) {
		segment = i;
		while (pathByte(s[i])) i++;
		if (i === segment) return null;
		if (s[i] === '/' && pathByte(s[i + 1])) {
			i++;
			slash = true;
		} else break;
	}
	const name = s.slice(segment, i);
	const dot = name.lastIndexOf('.');
	const ext = dot > 0 ? name.slice(dot + 1) : '';
	const extension = ext.length >= 1 && ext.length <= 12 && /^[A-Za-z][A-Za-z0-9]*$/.test(ext);
	if (!slash && !extension) return null;
	if (s[i] !== ':') return null;
	const line = digits(i + 1);
	if (line === null || line[0] < 1) return null;
	const [number, afterLine] = line;
	const path = s.slice(0, i);
	const col = s[afterLine] === ':' ? digits(afterLine + 1) : null;
	const dash = s[afterLine] === '-' ? 1 : s.startsWith('–', afterLine) ? 1 : 0;
	const end = dash ? digits(afterLine + dash) : null;
	if (col && col[1] === s.length) return `${path}#L${number}C${col[0]}`;
	if (end && end[1] === s.length) return `${path}#L${number}-L${end[0]}`;
	return afterLine === s.length ? `${path}#L${number}` : null;
}

/** `s` as a workspace artifact path (`docs/a.md`, `diagrams/b.mmd`), as written. */
function artifactPath(s: string): string | null {
	const file = s.startsWith('docs/') ? s.slice(5) : s.startsWith('diagrams/') ? s.slice(9) : null;
	if (file === null) return null;
	const name =
		file.endsWith('.md') ? file.slice(0, -3) : file.endsWith('.mmd') ? file.slice(0, -4) : null;
	return name !== null && name.length > 0 && /^[A-Za-z0-9_.-]+$/.test(name) ? s : null;
}

/** `html` (the prototype's rendering of `src`) as the spec draws it. */
export function followSpec(src: string, html: string): string {
	// The marker lines of the top-level quotes, in order: what each `<blockquote><p>[!…` holds.
	const markers = [...src.matchAll(/^> ?\[!([A-Za-z]+)\]([^\n]*)$/gm)].map(m => ({ name: m[1], title: m[2].trim() }));
	let marker = 0;
	let out = html.replace(/<blockquote><p>\[!([A-Za-z]+)\]([\s\S]*?)<\/p>([\s\S]*?)<\/blockquote>/g, (whole, name: string, rest: string, after: string) => {
		const kind = KINDS[name.toLowerCase()];
		const text = rest.trimStart();
		// Its marker line: the next one of the name that titles this paragraph, else the next one
		// of the name (marker lines of callouts the prototype drew come between).
		const escaped = (t: string) => t.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
		const later = markers.slice(marker).filter(m => m.name === name);
		const m = later.find(m => m.title && text.startsWith(escaped(m.title))) ?? later.find(m => !m.title);
		if (!kind || !m) return whole;
		marker = markers.indexOf(m) + 1;
		const title = escaped(m.title);
		// The paragraph joined the marker line and the lines after it with a space.
		const body = text.slice(title.length).trim();
		const head = title ? `<div class="co-title">${title}</div>` : '';
		const icon = kind === 'warning' || kind === 'caution' ? ICON_WARN : ICON_INFO;
		return `<div class="callout ${kind}">${icon}<div class="co-body">${head}${body ? `<p>${body}</p>` : ''}${after}</div></div>`;
	});
	// Untitled callouts take their kind's label.
	out = out.replace(/(<div class="callout ([a-z]+)"><svg[^>]*>(?:(?!<\/svg>)[\s\S])*<\/svg><div class="co-body">)(?!<div class="co-title">)/g, (_, open: string, kind: string) => `${open}<div class="co-title">${LABELS[kind]}</div>`);
	// A code span that is a file reference draws as its chip. Fence code is never one, and a chip
	// already written carries attributes, so running this again leaves it be.
	out = out.replace(/<pre[\s\S]*?<\/pre>|<code>([^<>&]+)<\/code>/g, (whole: string, text?: string) => {
		if (text === undefined) return whole;
		const href = locationHref(text);
		if (href !== null) {
			return `<code class="md-loc ref" data-go="${href}" tabindex="0">${CHIP_ICON}${text}</code>`;
		}
		return artifactPath(text) !== null
			? `<code class="ref" data-go="${text}">${text}</code>`
			: whole;
	});
	return out;
}


if (import.meta.main) {
	const dir = join(import.meta.dir, '..', '..', '..', 'lib', 'markdown', 'tests', 'fixtures');
	let changed = 0;
	for (const file of readdirSync(dir).filter(f => f.endsWith('.json'))) {
		const path = join(dir, file);
		const fixture = JSON.parse(readFileSync(path, 'utf8'));
		const html = followSpec(fixture.src, fixture.html);
		if (html !== fixture.html) {
			fixture.html = html;
			writeFileSync(path, JSON.stringify(fixture, null, '\t') + '\n');
			changed++;
		}
	}
	console.log(`brought ${changed} fixtures to the spec`);
}
