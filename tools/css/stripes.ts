#!/usr/bin/env bun
// Checks native stylesheets and SDK plugin CSS against the side-stripe ban
// (AGENTS.md & native-app-design: no colored leading/trailing edge bars on
// rounded boxes, cards, notices, fields or selected rows).
//
//   bun tools/css/stripes.ts [<sheet.css>…]   default: {lib,app}/*/styles & sdk/**/*.css
//
// Reports, and exits 1 on either of:
//   inset-stripe   a `box-shadow` inset edge bar (`inset ±2..4px 0 0 <color>`)
//                  whose color is not `transparent` / `none`.
//   border-stripe  a lone `border-left` or `border-right` of `2..4px solid <color>`
//                  (without a matching `border-top`/`border-bottom` in the same
//                  block, which draws a corner/L-shape rather than a side stripe).
//
// Square full-bleed code/diff/stacktrace/merge/status gutters and Markdown
// blockquotes are exempt by selector subject (EXEMPT_SUBJECT).
// A declaration preceded by `/* stripe-lint: allow <why> */` is skipped.
// No dependencies: a small declaration scanner with CSS Nesting resolution.

import { readFileSync } from 'node:fs';
import { Glob } from 'bun';

const ALLOW = /stripe-lint:\s*allow\b/;
const EXEMPT_SUBJECT =
	/(^|[^\w-])(blockquote|\.md-bar|\.sf-ln|\.sf-dg|\.sf-st-ln|\.ed-mg-(?:res|code)|\.sq-x-msg-t)(?![\w-])/;
const INSET_STRIPE = /^inset\s+-?[2-4](?:\.\d+)?px\s+0(?:px)?\s+0(?:px)?(?:\s+0(?:px)?)?\s+(.+)$/i;
const BORDER_STRIPE = /^[2-4](?:\.\d+)?px\s+solid\s+(.+)$/i;
const INVISIBLE_COLOR = /^(?:transparent|none)$/i;

export interface Decl {
	prop: string;
	value: string;
	line: number;
	allowed: boolean;
}

export interface Finding {
	file: string;
	line: number;
	kind: 'inset-stripe' | 'border-stripe';
	selector: string;
	text: string;
}

/** Splits `s` on `sep` outside parentheses and brackets. */
function splitTop(s: string, sep: string): string[] {
	const out: string[] = [];
	let depth = 0;
	let start = 0;
	for (let i = 0; i < s.length; i++) {
		const ch = s[i];
		if (ch === '(' || ch === '[') depth++;
		else if (ch === ')' || ch === ']') depth--;
		else if (ch === sep && depth === 0) {
			out.push(s.slice(start, i));
			start = i + 1;
		}
	}
	out.push(s.slice(start));
	return out;
}

/** Resolves a nested selector list against its parent list. */
function nest(parents: string[], sel: string): string[] {
	const list = splitTop(sel, ',')
		.map(s => s.trim())
		.filter(Boolean);
	if (!parents.length) return list;
	return parents.flatMap(p =>
		list.map(c => (c.includes('&') ? c.replaceAll('&', p) : `${p} ${c}`))
	);
}

/** The last compound of a selector (its subject). */
function subject(sel: string): string {
	const parts = splitTop(sel.replace(/\s*([>+~])\s*/g, ' '), ' ').filter(Boolean);
	return parts.at(-1) ?? '';
}

function checkRule(selectors: string[], decls: Decl[], file: string, out: Finding[]) {
	if (!selectors.length || !decls.length) return;
	const subjects = selectors.map(subject);
	if (subjects.every(s => EXEMPT_SUBJECT.test(s))) return;
	const sel = selectors.find(s => !EXEMPT_SUBJECT.test(subject(s))) ?? selectors[0];
	const hasHorizontalBorder = decls.some(
		d => d.prop === 'border-top' || d.prop === 'border-bottom' || d.prop === 'border'
	);

	for (const d of decls) {
		if (d.allowed) continue;
		const v = d.value.trim();
		if (d.prop === 'box-shadow') {
			for (const layer of splitTop(v, ',')) {
				const m = INSET_STRIPE.exec(layer.trim());
				if (m && !INVISIBLE_COLOR.test(m[1].trim())) {
					out.push({
						file,
						line: d.line,
						kind: 'inset-stripe',
						selector: sel.replace(/\s+/g, ' '),
						text: `${d.prop}: ${layer.trim()}`,
					});
				}
			}
		} else if ((d.prop === 'border-left' || d.prop === 'border-right') && !hasHorizontalBorder) {
			const m = BORDER_STRIPE.exec(v);
			if (m && !INVISIBLE_COLOR.test(m[1].trim())) {
				out.push({
					file,
					line: d.line,
					kind: 'border-stripe',
					selector: sel.replace(/\s+/g, ' '),
					text: `${d.prop}: ${v}`,
				});
			}
		}
	}
}

/** Scans `text` into nested rules and reports any banned side-stripe declarations. */
export function lintStripes(file: string, text: string): Finding[] {
	const out: Finding[] = [];
	const stack: { selectors: string[] | null | 'skip'; decls: Decl[] }[] = [];
	let buf = '';
	let line = 1;
	let stmtLine = 1;
	let allowed = false;
	let quote: string | null = null;
	let paren = 0;

	const currentSelectors = (): string[] => {
		for (let i = stack.length - 1; i >= 0; i--) {
			const s = stack[i].selectors;
			if (s === 'skip') return [];
			if (s !== null) return s;
		}
		return [];
	};
	const inSkip = () => stack.some(f => f.selectors === 'skip');

	for (let i = 0; i < text.length; i++) {
		const ch = text[i];
		if (ch === '\n') line++;
		if (quote) {
			buf += ch;
			if (ch === '\\' && i + 1 < text.length) {
				buf += text[++i];
				if (text[i] === '\n') line++;
			} else if (ch === quote) quote = null;
			continue;
		}
		if (ch === '/' && text[i + 1] === '*') {
			const end = text.indexOf('*/', i + 2);
			const comment = end === -1 ? text.slice(i + 2) : text.slice(i + 2, end);
			for (const c of comment) if (c === '\n') line++;
			if (ALLOW.test(comment)) allowed = true;
			i = end === -1 ? text.length : end + 1;
			continue;
		}
		if (ch === '"' || ch === "'") {
			if (!buf.trim()) stmtLine = line;
			quote = ch;
			buf += ch;
			continue;
		}
		if (ch === '(') {
			if (!buf.trim()) stmtLine = line;
			paren++;
			buf += ch;
			continue;
		}
		if (ch === ')') {
			paren = Math.max(0, paren - 1);
			buf += ch;
			continue;
		}
		if (ch === '{' && paren === 0) {
			const head = buf.trim();
			buf = '';
			allowed = false;
			if (inSkip() || /^@(?:-webkit-)?keyframes\b/i.test(head)) {
				stack.push({ selectors: 'skip', decls: [] });
			} else if (head.startsWith('@')) {
				stack.push({ selectors: null, decls: [] });
			} else {
				stack.push({ selectors: nest(currentSelectors(), head), decls: [] });
			}
			continue;
		}
		if (ch === ';' && paren === 0) {
			const stmt = buf.trim();
			buf = '';
			const frame = stack.at(-1);
			if (frame && !inSkip() && stmt && !stmt.startsWith('@')) {
				const colon = stmt.indexOf(':');
				if (colon > 0) {
					frame.decls.push({
						prop: stmt.slice(0, colon).trim().toLowerCase(),
						value: stmt.slice(colon + 1).trim(),
						line: stmtLine,
						allowed,
					});
				}
			}
			allowed = false;
			continue;
		}
		if (ch === '}' && paren === 0) {
			const stmt = buf.trim();
			buf = '';
			const frame = stack.pop();
			if (frame && !inSkip()) {
				if (stmt && !stmt.startsWith('@')) {
					const colon = stmt.indexOf(':');
					if (colon > 0) {
						frame.decls.push({
							prop: stmt.slice(0, colon).trim().toLowerCase(),
							value: stmt.slice(colon + 1).trim(),
							line: stmtLine,
							allowed,
						});
					}
				}
				const sels = frame.selectors === null ? currentSelectors() : frame.selectors;
				if (Array.isArray(sels)) checkRule(sels, frame.decls, file, out);
			}
			allowed = false;
			continue;
		}
		if (!buf.trim() && !/\s/.test(ch)) stmtLine = line;
		buf += ch;
	}
	return out;
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	const files = args.length
		? args
		: [
				...new Glob('{lib,app}/*/styles/**/*.css').scanSync({ cwd: process.cwd() }),
				...new Glob('sdk/**/*.css').scanSync({ cwd: process.cwd() }),
			].sort();
	const findings: Finding[] = [];
	for (const file of files) {
		findings.push(...lintStripes(file, readFileSync(file, 'utf8')));
	}
	for (const f of findings) {
		console.log(`${f.file}:${f.line}  ${f.kind}  ${f.selector}  ${f.text}`);
	}
	console.log(`${findings.length} stripe finding(s) in ${files.length} sheet(s)`);
	if (findings.length) process.exit(1);
}
