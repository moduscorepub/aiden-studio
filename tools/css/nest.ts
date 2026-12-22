#!/usr/bin/env bun
// Rewrites flat stylesheets into CSS Nesting form without changing the cascade.
//
//   bun tools/css/nest.ts <sheet.css>…            rewrite each sheet in place
//   bun tools/css/nest.ts --out DIR <sheet.css>…  write copies under DIR/<sheet path> instead
//   bun tools/css/nest.ts --check <sheet.css>…    only report which sheets would change
//
// Consecutive rules sharing one parent selector `P` become a `P{…}` block
// whose rules are written relative to it (`.x` for `P .x`, `>.x`, `&.on`,
// `&:hover::before`, `[data-theme=dark] &`); the block recurses on what is
// left, three levels deep at most. Rules never reorder; a run breaks at blank
// lines, at-rules and selector lists that do not all fit. A block needs at
// least two rules under it, of which at least one (or the parent's own rule
// heading it) starts with `P`. A later rule on exactly `P` ends the run and
// heads the next block rather than becoming a `&{…}` wrapper. Declaration
// blocks are copied verbatim; continuation lines are re-indented except
// inside `var()`/`light-dark()`/custom-property values (the engine stores
// that text raw), which keep their bytes.
//
// Prove the result with the engine before trusting it:
//   cargo run -p aiden-css --example equiv -- before.css after.css
//
// Setup: `bun install --cwd tools/css` (postcss, postcss-selector-parser).
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import postcss, { type AtRule, type ChildNode, type Comment, type Declaration, type Rule } from "postcss";
import selectorParser from "postcss-selector-parser";

/** Deepest block level a rule may sit in (top level is 0). */
const MAX_LEVEL = 3;
/** One level of indentation, as the surface sheets write it. */
const TAB = "  ";

/** A compound selector: its simple selectors in written order. */
type Compound = string[];
/** A complex selector: compounds and the combinator before each but the first (` `, `>`, `+`). */
interface Complex {
	compounds: Compound[];
	combinators: string[];
}

/** A rule's selectors once parsed (`null` when one uses something the converter leaves alone). */
const kSelectors = Symbol("nest.selectors");
interface ParsedRule extends Rule {
	[kSelectors]?: Complex[] | null;
}

/** How a selector sits under its parent: starting with it (`&.on`, `.x`) or around it (`.ctx &`). */
interface Fit {
	text: string;
	context: boolean;
}

/** What one sheet's conversion did. */
interface Report {
	nested: number;
	linesBefore: number;
	linesAfter: number;
	changed: boolean;
}

// ---------- selectors

/** Parses a selector list; `null` when any part is outside the supported model. */
function parseSelectors(selector: string): Complex[] | null {
	let root;
	try {
		root = selectorParser().astSync(selector);
	} catch {
		return null;
	}
	const out: Complex[] = [];
	for (const sel of root.nodes) {
		const compounds: Compound[] = [];
		const combinators: string[] = [];
		let current: Compound = [];
		for (const node of sel.nodes) {
			if (node.type === "combinator") {
				const value = node.value.trim();
				if (value !== "" && value !== ">" && value !== "+") return null;
				if (current.length === 0) return null;
				compounds.push(current);
				combinators.push(value === "" ? " " : value);
				current = [];
				continue;
			}
			if (node.type === "nesting" || node.type === "comment") return null;
			const text = String(node).trim();
			if (text === "") return null;
			current.push(text);
		}
		if (current.length === 0) return null;
		compounds.push(current);
		out.push({ compounds, combinators });
	}
	return out;
}

/** Text of `s.compounds[from..to]` with their combinators; `lead` adds the combinator before `from`. */
function span(s: Complex, from: number, to: number, lead: boolean): string {
	let out = lead ? s.combinators[from - 1] : "";
	for (let i = from; i < to; i++) out += (i > from ? s.combinators[i - 1] : "") + s.compounds[i].join("");
	return out;
}

function sameComplex(a: Complex, b: Complex): boolean {
	return (
		a.compounds.length === b.compounds.length &&
		a.compounds.every((c, i) => c.length === b.compounds[i].length && c.every((x, j) => x === b.compounds[i][j])) &&
		a.combinators.every((c, i) => c === b.combinators[i])
	);
}

/**
 * `s` written relative to parent `p` as a nested selector, or `null` when it does not fit. Forms: continuation
 * (`p <comb> rest` → `rest`), subject extension (`&extra`, optionally continued) and context prefix (`X <comb> p` →
 * `X &`, extension allowed, continuation not: `#sidebar &.on .row` reads badly).
 */
function fit(s: Complex, p: Complex): Fit | null {
	const n = p.compounds.length;
	for (let k = 0; k + n <= s.compounds.length; k++) {
		let ok = true;
		for (let j = 0; j + 1 < n && ok; j++) {
			const a = s.compounds[k + j];
			const b = p.compounds[j];
			ok = a.length === b.length && a.every((x, i) => x === b[i]) && s.combinators[k + j] === p.combinators[j];
		}
		if (!ok) continue;
		const subject = p.compounds[n - 1];
		const here = s.compounds[k + n - 1];
		if (here.length < subject.length || !subject.every((x, i) => x === here[i])) continue;
		const extra = here.slice(subject.length).join("");
		const last = k + n - 1;
		const continued = last + 1 < s.compounds.length;
		if (k === 0) {
			const rest = continued ? span(s, last + 1, s.compounds.length, true) : "";
			return { text: continued && extra === "" ? rest.trimStart() : "&" + extra + rest, context: false };
		}
		if (continued) continue;
		return { text: span(s, 0, k, false) + s.combinators[k - 1] + "&" + extra, context: true };
	}
	return null;
}

/** Every selector `s` could be nested under: contiguous compound slices, the last cut at any simple selector. */
function candidates(s: Complex): Complex[] {
	const out: Complex[] = [];
	const seen: Record<string, true> = {};
	for (let k = 0; k < s.compounds.length; k++) {
		for (let j = k; j < s.compounds.length; j++) {
			for (let m = 1; m <= s.compounds[j].length; m++) {
				const p: Complex = {
					compounds: [...s.compounds.slice(k, j), s.compounds[j].slice(0, m)],
					combinators: s.combinators.slice(k, j),
				};
				// `&` cannot stand for a pseudo-element's rule; `*` and a lone type selector or pseudo-class
				// (`html`, `:root`) make poor block heads.
				const subject = p.compounds[p.compounds.length - 1];
				if (subject.some((x) => x.startsWith("::") || /^:(before|after|first-line|first-letter)$/i.test(x))) continue;
				if (p.compounds.length === 1 && subject.length === 1 && !/^[.#[]/.test(subject[0])) continue;
				const key = span(p, 0, p.compounds.length, false);
				if (seen[key]) continue;
				seen[key] = true;
				out.push(p);
			}
		}
	}
	return out;
}

// ---------- layout

/** A run of consecutive rules that fit under `p`. */
interface Run {
	p: Complex;
	/** Index after the last rule of the run. */
	end: number;
	/** Rules in it, the head's own declarations included. */
	count: number;
}

class Sheet {
	readonly src: string;
	nested = 0;
	blocks = 0;

	constructor(src: string) {
		this.src = src;
	}

	selectors(node: Rule): Complex[] | null {
		const rule = node as ParsedRule;
		if (!(kSelectors in rule)) rule[kSelectors] = parseSelectors(node.selector);
		return rule[kSelectors]!;
	}

	exactly(node: Rule, p: Complex): boolean {
		const selectors = this.selectors(node);
		return selectors !== null && selectors.length === 1 && sameComplex(selectors[0], p);
	}

	slice(node: ChildNode): string {
		return this.src.slice(node.source!.start!.offset, node.source!.end!.offset);
	}

	/** Blank lines kept between items. */
	gap(node: ChildNode, out: string[]): void {
		const blanks = (node.raws.before ?? "").split("\n").length - 2;
		for (let i = 0; i < blanks; i++) out.push("");
	}

	/** A comment at `indent`; one without a newline before it stays on the previous line. */
	comment(node: Comment, indent: string, out: string[]): void {
		const lines = this.slice(node).split("\n");
		if (!(node.raws.before ?? "").includes("\n") && out.length > 0) {
			out[out.length - 1] += (node.raws.before ?? " ") + lines[0];
		} else {
			out.push(indent + lines[0]);
		}
		for (const line of lines.slice(1)) out.push(line.trim() === "" ? "" : indent + "   " + line.trim());
	}

	/** A rule's declaration block text at `indent`, as lines; the first without its indent, none for an empty block. */
	body(rule: Rule, indent: string): string[] {
		const start = rule.source!.start!.offset;
		const offset = start + (rule.raws.selector?.raw ?? rule.selector).length + (rule.raws.between ?? "").length + 1;
		const text = this.src.slice(offset, rule.source!.end!.offset - 1).trimEnd();
		if (text === "") return [];
		const lines = text.split("\n");
		const out = [lines[0].trimEnd()];
		let at = offset + lines[0].length;
		for (const line of lines.slice(1)) {
			const decl = rule.nodes.find(
				(d): d is Declaration => d.type === "decl" && d.source!.start!.offset < at && at < d.source!.end!.offset,
			);
			const raw = decl === undefined ? "" : decl.prop.startsWith("--") ? "var(" : this.slice(decl);
			out.push(/\b(var|light-dark)\(/.test(raw) ? line.trimEnd() : indent + TAB + line.trim());
			at += line.length + 1;
		}
		return out;
	}

	/** One rule written whole at `indent`: its selector as given or relative to `parent`. */
	ruleLines(node: Rule, parent: Complex | null, indent: string): string[] {
		const selector =
			parent === null
				? (node.raws.selector?.raw ?? node.selector)
				: this.selectors(node)!
						.map((s) => fit(s, parent)!.text)
						.join(",");
		const body = this.body(node, indent);
		if (body.length === 0) return [indent + selector + "{}"];
		body[body.length - 1] += "}";
		return [indent + selector + "{" + body[0], ...body.slice(1)];
	}

	/** The run from `i` with the most rules under one parent (deeper parents break ties), or `null` when none is worth a block. */
	bestRun(nodes: ChildNode[], i: number, parent: Complex | null, level: number): Run | null {
		if (level + 1 > MAX_LEVEL) return null;
		const first = nodes[i] as Rule;
		const firstSelectors = this.selectors(first);
		if (firstSelectors === null) return null;
		let best: Run | null = null;
		for (const s of firstSelectors) {
			for (const p of candidates(s)) {
				if (parent !== null && (sameComplex(p, parent) || fit(p, parent) === null)) continue;
				const headed = this.exactly(first, p);
				let count = headed && first.nodes.length > 0 ? 1 : 0;
				let starts = headed ? 1 : 0;
				let end = i;
				for (let j = headed ? i + 1 : i; j < nodes.length; j++) {
					const node = nodes[j];
					if (j > i && /\n[ \t]*\n/.test(node.raws.before ?? "")) break;
					if (node.type === "comment") continue;
					if (node.type !== "rule") break;
					const selectors = this.selectors(node);
					if (selectors === null) break;
					const fits = selectors.map((x) => fit(x, p));
					if (fits.some((f) => f === null) || this.exactly(node, p)) break;
					count++;
					if (fits.some((f) => !f!.context)) starts++;
					end = j + 1;
				}
				if (end <= (headed ? i + 1 : i) || count < 2 || starts < 1 || (!headed && starts < 2)) continue;
				const deeper =
					best !== null &&
					count === best.count &&
					(p.compounds.length > best.p.compounds.length ||
						(p.compounds.length === best.p.compounds.length &&
							span(p, 0, p.compounds.length, false).length > span(best.p, 0, best.p.compounds.length, false).length));
				if (best === null || count > best.count || deeper) best = { p, end, count };
			}
		}
		return best;
	}

	/** Lays out a container's items at `level`, nesting runs under their parents. */
	layout(nodes: ChildNode[], parent: Complex | null, level: number): string[] {
		const indent = TAB.repeat(level);
		const out: string[] = [];
		let i = 0;
		while (i < nodes.length) {
			const node = nodes[i];
			if (i > 0) this.gap(node, out);
			if (node.type === "comment") {
				this.comment(node, indent, out);
				i++;
				continue;
			}
			if (node.type === "atrule") {
				out.push(...this.atRule(node, level));
				i++;
				continue;
			}
			if (node.type === "decl") {
				out.push(indent + this.slice(node));
				i++;
				continue;
			}
			const run = this.bestRun(nodes, i, parent, level);
			if (run === null) {
				out.push(...this.ruleLines(node, parent, indent));
				i++;
				continue;
			}
			const headed = this.exactly(node, run.p);
			const header =
				parent === null
					? headed
						? (node.raws.selector?.raw ?? node.selector)
						: span(run.p, 0, run.p.compounds.length, false)
					: fit(run.p, parent)!.text;
			const lines = [indent + header + "{"];
			if (headed) {
				const body = this.body(node, indent);
				if (body.length > 0) {
					if (!body[body.length - 1].endsWith(";")) body[body.length - 1] += ";";
					lines[0] += body[0];
					lines.push(...body.slice(1));
				}
			}
			const inner = nodes.slice(headed ? i + 1 : i, run.end);
			this.nested += inner.filter((n) => n.type === "rule").length;
			this.blocks++;
			lines.push(...this.layout(inner, run.p, level + 1));
			lines.push(indent + "}");
			out.push(...lines);
			i = run.end;
		}
		return out;
	}

	/** `@media` blocks group their rules like the top level; every other at-rule is copied as is. */
	atRule(node: AtRule, level: number): string[] {
		const indent = TAB.repeat(level);
		const verbatim = this.slice(node)
			.split("\n")
			.map((l, i) => indent + (i === 0 ? l : TAB + l.trim()));
		if (node.name !== "media" || !node.nodes) return verbatim;
		const before = this.blocks;
		const inner = this.layout(node.nodes, null, level + 1);
		if (this.blocks === before) return verbatim;
		const head = `@${node.name}${node.raws.afterName ?? " "}${node.raws.params?.raw ?? node.params}`;
		return [indent + head + "{", ...inner, indent + "}"];
	}

	convert(): string {
		const root = postcss.parse(this.src);
		const text = this.layout(root.nodes, null, 0).join("\n");
		return this.src.endsWith("\n") ? text + "\n" : text;
	}
}

/** Converts one sheet's text, reporting what changed. */
export function nest(src: string): { out: string; report: Report } {
	const sheet = new Sheet(src);
	const out = sheet.convert();
	return {
		out,
		report: {
			nested: sheet.nested,
			linesBefore: src.split("\n").length - (src.endsWith("\n") ? 1 : 0),
			linesAfter: out.split("\n").length - (out.endsWith("\n") ? 1 : 0),
			changed: out !== src,
		},
	};
}

function main(argv: string[]): number {
	let outDir: string | null = null;
	let check = false;
	const files: string[] = [];
	for (let i = 0; i < argv.length; i++) {
		if (argv[i] === "--out") outDir = argv[++i];
		else if (argv[i] === "--check") check = true;
		else files.push(argv[i]);
	}
	if (files.length === 0) {
		console.error("usage: bun tools/css/nest.ts [--check] [--out DIR] <sheet.css>…");
		return 2;
	}
	let changed = 0;
	for (const file of files) {
		const src = readFileSync(file, "utf8");
		const { out, report } = nest(src);
		const status = report.changed ? "nested" : "unchanged";
		console.log(`${file}: ${status}, ${report.linesBefore} -> ${report.linesAfter} lines, ${report.nested} rules nested`);
		if (report.changed) changed++;
		if (check) continue;
		const target = outDir === null ? file : join(outDir, file);
		if (outDir !== null) mkdirSync(dirname(target), { recursive: true });
		if (report.changed || outDir !== null) writeFileSync(target, out);
	}
	console.log(`${changed} of ${files.length} sheets changed`);
	return 0;
}

if (import.meta.main) process.exit(main(process.argv.slice(2)));
