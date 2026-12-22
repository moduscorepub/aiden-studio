#!/usr/bin/env bun
// Find bare class rules that conflict with another crate's class definition.
// bun tools/css/scopes.ts [--app aiden] [--class NAME] [--ignore NAME] [sheet.css ...]
// A bare rule is one whose selector is only a class and optional state pseudos.
// Another definition is either a bare rule or a compound such as .picker.mode;
// descendant references alone are often intentional overrides of shared UI.
// This is a collision heuristic, not a DOM/cascade proof. It cannot see classes
// used only in markup or generated CSS, or infer whether components coexist.
import { readFileSync } from 'node:fs';
import { basename, dirname, normalize } from 'node:path';
import { Glob } from 'bun';

type Rule = { file: string; line: number; selectors: string[]; declarations: boolean };

function splitList(s: string): string[] {
	const parts: string[] = [];
	let start = 0;
	let depth = 0;
	let quote = '';
	for (let i = 0; i < s.length; i++) {
		const c = s[i];
		if (quote) {
			if (c === '\\') i++;
			else if (c === quote) quote = '';
		} else if (c === '"' || c === "'") quote = c;
		else if (c === '(' || c === '[') depth++;
		else if (c === ')' || c === ']') depth--;
		else if (c === ',' && depth === 0) {
			parts.push(s.slice(start, i).trim());
			start = i + 1;
		}
	}
	parts.push(s.slice(start).trim());
	return parts.filter(Boolean);
}

function resolve(parents: string[], child: string): string[] {
	const children = splitList(child);
	if (!parents.length) return children;
	return parents.flatMap(p =>
		children.map(c => (c.includes('&') ? c.replaceAll('&', p) : `${p} ${c}`))
	);
}

function scan(file: string, text: string): Rule[] {
	type Block = { kind: 'rule'; rule: Rule } | { kind: 'group' | 'skip' };
	const rules: Rule[] = [];
	const stack: Block[] = [];
	let seg = '';
	let line = 1;
	let segLine = 1;
	let depth = 0;
	const declaration = () => {
		const top = stack.at(-1);
		if (top?.kind === 'rule' && /^\s*[-\w]+\s*:/.test(seg)) top.rule.declarations = true;
		seg = '';
	};
	for (let i = 0; i < text.length; i++) {
		const ch = text[i];
		if (ch === '/' && text[i + 1] === '*') {
			const end = text.indexOf('*/', i + 2);
			const comment = text.slice(i, end < 0 ? text.length : end + 2);
			line += comment.split('\n').length - 1;
			i = end < 0 ? text.length : end + 1;
			continue;
		}
		if (ch === '\n') line++;
		if (ch === '"' || ch === "'") {
			let end = i + 1;
			while (end < text.length && text[end] !== ch) end += text[end] === '\\' ? 2 : 1;
			const str = text.slice(i, Math.min(end + 1, text.length));
			line += str.split('\n').length - 1;
			seg += str;
			i = end;
			continue;
		}
		if (depth === 0 && !seg.trim() && !/\s/.test(ch)) segLine = line;
		if (ch === '(' || ch === '[') depth++;
		else if (ch === ')' || ch === ']') depth--;
		if (depth > 0) {
			seg += ch;
			continue;
		}
		if (ch === '{') {
			const prelude = seg.trim();
			seg = '';
			const parent = stack.findLast(b => b.kind === 'rule');
			if (stack.some(b => b.kind === 'skip')) stack.push({ kind: 'skip' });
			else if (prelude.startsWith('@'))
				stack.push({
					kind: /^@(media|supports|layer|container|scope|document)\b/i.test(prelude)
						? 'group'
						: 'skip',
				});
			else {
				const rule = {
					file,
					line: segLine,
					selectors: resolve(
						parent?.kind === 'rule' ? parent.rule.selectors : [],
						prelude.replace(/\s+/g, ' ')
					),
					declarations: false,
				};
				rules.push(rule);
				stack.push({ kind: 'rule', rule });
			}
		} else if (ch === ';') declaration();
		else if (ch === '}') {
			declaration();
			stack.pop();
		} else seg += ch;
	}
	return rules;
}

function owner(file: string): string {
	const path = normalize(file).replaceAll('\\', '/');
	const match = path.match(/(?:^|\/)(?:lib|app)\/([^/]+)\/styles\/(.+)\.css$/);
	if (!match) return dirname(path);
	const [, crate, sheet] = match;
	// Related sheets such as sqlite.css and sqlite-phone.css belong together.
	// A nested directory is itself a subsystem (e.g. aiden/styles/cards).
	const component = sheet.includes('/') ? sheet.split('/')[0] : basename(sheet).split('-')[0];
	return `${crate}/${component}`;
}

type Use = {
	file: string;
	line: number;
	selector: string;
	owner: string;
	bare: boolean;
	compound: boolean;
};
export type Finding = { className: string; bare: Use; other: Use };

export function collisions(sheets: { file: string; text: string }[]): Finding[] {
	const uses = new Map<string, Use[]>();
	for (const { file, text } of sheets)
		for (const rule of scan(file, text)) {
			if (!rule.declarations) continue;
			for (const selector of rule.selectors) {
				// Ignore negative tests and attribute values: neither asserts class ownership.
				const positive = selector.replace(/:not\([^()]*\)/g, '').replace(/\[[^\]]*\]/g, '');
				const classes = new Set([...positive.matchAll(/\.([_a-zA-Z][\w-]*)/g)].map(m => m[1]));
				const bareMatch = selector.match(/^\.([_a-zA-Z][\w-]*)(?::[\w-]+(?:\([^()]*\))?)*$/);
				for (const name of classes) {
					const compounds = positive.split(/[\s>+~]+/);
					const compound = compounds.some(part => {
						const names = [...part.matchAll(/\.([_a-zA-Z][\w-]*)/g)].map(m => m[1]);
						return names.includes(name) && new Set(names).size > 1;
					});
					const use = {
						file,
						line: rule.line,
						selector,
						owner: owner(file),
						bare: bareMatch?.[1] === name,
						compound,
					};
					const list = uses.get(name) ?? [];
					list.push(use);
					uses.set(name, list);
				}
			}
		}
	const findings: Finding[] = [];
	for (const [className, list] of uses) {
		const seen = new Set<string>();
		for (const bare of list.filter(u => u.bare))
			for (const other of list) {
				if (bare.owner === other.owner || (!other.bare && !other.compound)) continue;
				const key = other.bare
					? [bare.owner, other.owner].sort().join(':')
					: `${bare.owner}:${other.owner}`;
				if (seen.has(key)) continue;
				seen.add(key);
				findings.push({ className, bare, other });
			}
	}
	return findings;
}

// Aiden installs these packs in app/aiden/src/view/mod.rs. This deliberately
// includes all sheets in each pack, not only the ones registered today.
export function appFiles(files: string[], app: string | undefined): string[] {
	if (app === undefined) return files;
	if (app !== 'aiden') throw new Error(`Unknown app: ${app}`);
	const packs = new Set([
		'aiden',
		'theme-geist',
		'kit',
		'surface',
		'termview',
		'markdown-view',
		'editor',
	]);
	return files.filter(file => {
		const crate = normalize(file)
			.replaceAll('\\', '/')
			.match(/(?:^|\/)(?:lib|app)\/([^/]+)\/styles\//)?.[1];
		return crate !== undefined && packs.has(crate);
	});
}

if (import.meta.main) {
	const args = process.argv.slice(2);
	const files: string[] = [];
	const only = new Set<string>();
	const ignored = new Set<string>();
	let app: string | undefined;
	for (let i = 0; i < args.length; i++) {
		const arg = args[i];
		if (arg === '--help') {
			console.log(
				'Usage: bun tools/css/scopes.ts [--app aiden] [--class NAME] [--ignore NAME] [sheet.css ...]\nDefaults to {lib,app}/*/styles/**/*.css. Class filters can be repeated; names omit the leading dot.'
			);
			process.exit(0);
		}
		if (arg === '--app') {
			app = args[++i];
			if (!app || app.startsWith('--')) throw new Error('--app requires an app name');
		} else if (arg === '--class' || arg === '--ignore') {
			const name = args[++i];
			if (!name || name.startsWith('--')) throw new Error(`${arg} requires a class name`);
			(arg === '--class' ? only : ignored).add(name.replace(/^\./, ''));
		} else if (arg.startsWith('--')) throw new Error(`Unknown option: ${arg}`);
		else files.push(arg);
	}
	if (!files.length)
		files.push(
			...[...new Glob('{lib,app}/*/styles/**/*.css').scanSync({ cwd: process.cwd() })].sort()
		);
	const selected = appFiles(files, app);
	const findings = collisions(
		selected.map(file => ({ file, text: readFileSync(file, 'utf8') }))
	).filter(f => (!only.size || only.has(f.className)) && !ignored.has(f.className));
	for (const { className, bare, other } of findings) {
		console.log(
			`${bare.file}:${bare.line}: scope: .${className} (${bare.owner}: ${bare.selector}) is unscoped; also defined by ${other.owner} at ${other.file}:${other.line} (${other.selector})`
		);
	}
	console.log(`${findings.length} scope finding(s) in ${selected.length} sheet(s)`);
	process.exitCode = findings.length ? 1 : 0;
}
