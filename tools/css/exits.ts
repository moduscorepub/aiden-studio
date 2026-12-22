#!/usr/bin/env bun
// Checks that every transient's exit can run: no arrival `animation` outranks
// the `.closing` rule that animates it out.
//
//   bun tools/css/exits.ts [<sheet.css>…]   default: every {lib,app}/*/styles sheet
//
// kit::motion::leave marks a closing transient `.closing` and keeps it drawn
// for its `--leave`; theme-geist's `:root .closing` (and a surface's own
// `….closing …` rules) animate it out. A rule that sets `animation` (or
// `animation-name`, `none` included) on the same element with a selector at
// least as specific wins the cascade, so the exit never plays: the surface
// holds for `--leave` and then vanishes in one frame. Such arrival rules must
// say `:not(.closing)` (on the compound that closes) rather than exits
// growing `!important`.
//
// A surface that closes itself: a class or id in a compound that carries
// `.closing` in some selector, or in the subject of a rule declaring
// `--leave` (unless it marks its exit `.leaving` instead, as kit prefs sheets
// do); `:root .closing` (0,2,0) exits it. Every rule animating a `.closing`
// selector is an exit for its subject (`#pal.closing > .cmdk`: `.cmdk`). A
// rule that sets an animation and mentions neither `.closing` nor `.leaving`
// is reported when no exit that applies to its subject (one naming a subset
// or a superset of its classes and ids) outranks it: higher specificity, or
// equal and later in the same sheet. Ancestors are not compared, so a
// narrowly scoped exit may hide a conflict elsewhere; false alarms are rare
// and cost a `:not(.closing)`.
//
// A rule preceded by `/* exit-lint: allow <why> */` is skipped.
// No dependencies: a small scanner with CSS Nesting resolution, not a full parser.
import { readFileSync } from "node:fs";
import { Glob } from "bun";

/** Specificity (ids, classes, types) packed into one comparable number. */
type Spec = number;
const spec = (a: number, b: number, c: number): Spec => a * 1e6 + b * 1e3 + c;
const showSpec = (s: Spec) => `(${Math.floor(s / 1e6)},${Math.floor(s / 1e3) % 1e3},${s % 1e3})`;
/** `:root .closing`. */
const GLOBAL_EXIT = spec(0, 2, 0);
const ALLOW = /exit-lint:\s*allow\b/;
const ANIMATES = /^(animation|animation-name)$/;

interface Rule {
	file: string;
	line: number;
	selectors: string[];
	props: Map<string, string>;
	allowed: boolean;
}

/** Splits `s` at top-level occurrences of `sep` (outside parentheses and brackets). */
function splitTop(s: string, sep: string): string[] {
	const out: string[] = [];
	let depth = 0;
	let cur = "";
	for (const ch of s) {
		if (ch === "(" || ch === "[") depth++;
		else if (ch === ")" || ch === "]") depth--;
		if (depth === 0 && ch === sep) {
			out.push(cur.trim());
			cur = "";
			continue;
		}
		cur += ch;
	}
	if (cur.trim()) out.push(cur.trim());
	return out;
}

/** Resolves nested selector `child` against its parents' (already resolved) list. */
function resolve(parents: string[], child: string): string[] {
	const own = splitTop(child, ",");
	if (!parents.length) return own;
	const out: string[] = [];
	for (const p of parents) {
		for (const c of own) out.push(c.includes("&") ? c.replaceAll("&", p) : `${p} ${c}`);
	}
	return out;
}

/** The text inside the parentheses opening at `s[open]`, and the index after them. */
function group(s: string, open: number): [string, number] {
	let depth = 0;
	for (let i = open; i < s.length; i++) {
		if (s[i] === "(") depth++;
		else if (s[i] === ")" && --depth === 0) return [s.slice(open + 1, i), i + 1];
	}
	return [s.slice(open + 1), s.length];
}

/** A selector's specificity. */
function specificity(sel: string): Spec {
	let total = 0;
	let i = 0;
	while (i < sel.length) {
		const ch = sel[i];
		if (ch === "#") {
			total += spec(1, 0, 0);
			i = skipIdent(sel, i + 1);
		} else if (ch === ".") {
			total += spec(0, 1, 0);
			i = skipIdent(sel, i + 1);
		} else if (ch === "[") {
			total += spec(0, 1, 0);
			i = sel.indexOf("]", i) + 1 || sel.length;
		} else if (ch === ":") {
			const element = sel[i + 1] === ":";
			const start = i + (element ? 2 : 1);
			const end = skipIdent(sel, start);
			const name = sel.slice(start, end).toLowerCase();
			let args: string | null = null;
			i = end;
			if (sel[i] === "(") [args, i] = group(sel, i);
			if (element || ["before", "after", "first-line", "first-letter"].includes(name)) total += spec(0, 0, 1);
			else if (name === "where") total += 0;
			else if (["is", "not", "has", "matches"].includes(name) && args !== null) {
				total += Math.max(0, ...splitTop(args, ",").map(specificity));
			} else total += spec(0, 1, 0);
		} else if (/[a-zA-Z_-]/.test(ch) || ch.charCodeAt(0) > 127) {
			total += spec(0, 0, 1);
			i = skipIdent(sel, i);
		} else i++;
	}
	return total;
}

function skipIdent(s: string, i: number): number {
	while (i < s.length && /[\w-]|\\/.test(s[i])) i += s[i] === "\\" ? 2 : 1;
	return i;
}

/** A selector's compounds, split at top-level combinators. */
function compounds(sel: string): string[] {
	const out: string[] = [];
	let depth = 0;
	let cur = "";
	for (const ch of sel) {
		if (ch === "(" || ch === "[") depth++;
		else if (ch === ")" || ch === "]") depth--;
		if (depth === 0 && /[\s>+~]/.test(ch)) {
			if (cur) out.push(cur);
			cur = "";
			continue;
		}
		cur += ch;
	}
	if (cur) out.push(cur);
	return out;
}

/** The classes and ids a compound requires (`:is()` alternatives included; `:not()`, `:where()`, `:has()` not). */
function tokens(compound: string): string[] {
	const out: string[] = [];
	let i = 0;
	while (i < compound.length) {
		const ch = compound[i];
		if (ch === "." || ch === "#") {
			const end = skipIdent(compound, i + 1);
			out.push(compound.slice(i, end));
			i = end;
		} else if (ch === ":") {
			const end = skipIdent(compound, i + (compound[i + 1] === ":" ? 2 : 1));
			const name = compound.slice(i, end).replace(/^:+/, "");
			i = end;
			if (compound[i] === "(") {
				const [args, next] = group(compound, i);
				if (name === "is" || name === "matches") for (const alt of splitTop(args, ",")) out.push(...tokens(alt));
				i = next;
			}
		} else if (ch === "[") i = compound.indexOf("]", i) + 1 || compound.length;
		else i++;
	}
	return out.filter((t) => t !== ".closing");
}

/** Whether a compound requires `.closing` itself (not under `:not()`). */
function closes(compound: string): boolean {
	return /\.closing(?![\w-])/.test(compound.replace(/:not\([^)]*\)/g, ""));
}

/** Scans `text` into rules with resolved selectors (keyframes and other at-rule bodies skipped). */
function scan(file: string, text: string, out: Rule[]) {
	// The open blocks: a rule's resolved selectors, an at-rule that holds rules (null: keep the parent's), or a skipped body.
	type Block = { kind: "rule"; rule: Rule } | { kind: "group" } | { kind: "skip" };
	const stack: Block[] = [];
	let seg = "";
	let segLine = 1;
	let line = 1;
	let depth = 0;
	let allow = false;
	const decl = () => {
		const s = seg.trim();
		seg = "";
		const top = stack.at(-1);
		if (!top || top.kind !== "rule") return;
		const colon = s.indexOf(":");
		if (colon > 0) top.rule.props.set(s.slice(0, colon).trim().toLowerCase(), s.slice(colon + 1).trim());
	};
	for (let i = 0; i < text.length; i++) {
		const ch = text[i];
		if (ch === "/" && text[i + 1] === "*") {
			const end = text.indexOf("*/", i + 2);
			const comment = text.slice(i, end < 0 ? text.length : end + 2);
			line += comment.split("\n").length - 1;
			if (!seg.trim() && ALLOW.test(comment)) allow = true;
			i = end < 0 ? text.length : end + 1;
			continue;
		}
		if (ch === "\n") line++;
		if (ch === '"' || ch === "'") {
			const end = text.indexOf(ch, i + 1);
			const str = text.slice(i, end < 0 ? text.length : end + 1);
			line += str.split("\n").length - 1;
			seg += str;
			i = end < 0 ? text.length : end;
			continue;
		}
		if (depth === 0 && !seg.trim() && !/\s/.test(ch)) segLine = line;
		if (ch === "(") depth++;
		else if (ch === ")") depth--;
		if (depth > 0) {
			seg += ch;
			continue;
		}
		if (ch === "{") {
			const prelude = seg.trim();
			seg = "";
			const parent = stack.findLast((b) => b.kind === "rule");
			if (stack.some((b) => b.kind === "skip")) stack.push({ kind: "skip" });
			else if (prelude.startsWith("@")) {
				const holds = /^@(media|supports|layer|container|scope|document)\b/.test(prelude);
				stack.push(holds ? { kind: "group" } : { kind: "skip" });
			} else {
				const rule: Rule = {
					file,
					line: segLine,
					selectors: resolve(parent?.kind === "rule" ? parent.rule.selectors : [], prelude.replace(/\s+/g, " ")),
					props: new Map(),
					allowed: allow,
				};
				out.push(rule);
				stack.push({ kind: "rule", rule });
			}
			allow = false;
		} else if (ch === ";") {
			decl();
			allow = false;
		} else if (ch === "}") {
			decl();
			stack.pop();
			allow = false;
		} else seg += ch;
	}
}

const args = process.argv.slice(2);
const files = args.length
	? args
	: [...new Glob("{lib,app}/*/styles/**/*.css").scanSync({ cwd: process.cwd() })].sort();
const rules: Rule[] = [];
for (const file of files) scan(file, readFileSync(file, "utf8"), rules);

/** An exit rule's selector: the classes and ids its subject requires, its specificity, where it is written. */
interface Exit {
	subject: Set<string>;
	spec: Spec;
	file: string;
	order: number;
}
/** Classes and ids of elements that close themselves (`:root .closing` animates them). */
const closing = new Set<string>();
const exitRules: Exit[] = [];
// A surface that marks its own exit `.leaving` (kit prefs sheets) reads `--leave` without `.closing`.
const leaving = new Set(
	rules.flatMap((r) =>
		r.selectors.flatMap((sel) =>
			compounds(sel)
				.filter((c) => /\.leaving(?![\w-])/.test(c))
				.flatMap(tokens),
		),
	),
);
rules.forEach((rule, order) => {
	const animates = [...rule.props.keys()].some((p) => ANIMATES.test(p));
	for (const sel of rule.selectors) {
		const parts = compounds(sel);
		const subject = tokens(parts.at(-1) ?? "");
		if (rule.props.has("--leave")) for (const t of subject) if (!leaving.has(t)) closing.add(t);
		if (!parts.some(closes)) continue;
		for (const part of parts.filter(closes)) for (const t of tokens(part)) closing.add(t);
		// An exit on every child of a closing surface (`.x.closing > *`) names nothing a rule could outrank.
		if (animates && (subject.length || closes(parts.at(-1) ?? ""))) {
			exitRules.push({ subject: new Set(subject), spec: specificity(sel), file: rule.file, order });
		}
	}
});

interface Finding {
	file: string;
	line: number;
	text: string;
}
const findings: Finding[] = [];
rules.forEach((rule, order) => {
	if (rule.allowed || ![...rule.props.keys()].some((p) => ANIMATES.test(p))) return;
	for (const sel of rule.selectors) {
		// An exit itself, or a surface's own (`.leaving`: Aiden's sheets and ghosts).
		if (/\.(closing|leaving)(?![\w-])/.test(sel)) continue;
		const subject = tokens(compounds(sel).at(-1) ?? "");
		if (!subject.length) continue;
		// The exits that animate what this rule does: `:root .closing` when it closes itself, and every exit
		// whose subject names a subset or a superset of its own (`.cmdk.tn-cmdk` for `.tn-cmdk`); failing
		// that, any naming one of its classes (a child exit's target).
		const self = subject.some((t) => closing.has(t));
		let applies = exitRules.filter((e) =>
			e.subject.size
				? [...e.subject].every((t) => subject.includes(t)) || subject.every((t) => e.subject.has(t))
				: self,
		);
		if (self && !applies.some((e) => !e.subject.size)) {
			applies.push({ subject: new Set(), spec: GLOBAL_EXIT, file: "", order: -1 });
		}
		if (!applies.length) applies = exitRules.filter((e) => subject.some((t) => e.subject.has(t)));
		if (!applies.length) continue;
		const s = specificity(sel);
		const outranked = applies.some((e) => e.spec > s || (e.spec === s && e.file === rule.file && e.order > order));
		if (outranked) continue;
		const best = Math.max(...applies.map((e) => e.spec));
		findings.push({
			file: rule.file,
			line: rule.line,
			text: `${sel} ${showSpec(s)} sets an animation that outranks its exit ${showSpec(best)}: add :not(.closing)`,
		});
		break;
	}
});
for (const f of findings) console.log(`${f.file}:${f.line}: exit: ${f.text}`);
console.log(`${findings.length} exit finding(s) in ${files.length} sheet(s)`);
process.exit(findings.length ? 1 : 0);
