#!/usr/bin/env bun
// Checks the native stylesheets' shadows against the shadow ladder (the
// native-app-design skill's apple-craft §4: black, layered, never a glow).
//
//   bun tools/css/shadows.ts [<sheet.css>…]   default: every {lib,app}/*/styles sheet
//
// Reports, and exits 1 on any of:
// 1. spread: a drop shadow (box-shadow layer, not inset) whose spread is
//    below −⅓ of its blur, which hides the drop under the box and leaves the
//    sides bare.
// 2. tint: a shadow that casts (an offset or a blur) in a hue: a color built
//    from a hue token (`--accent`, `--tc`, the status hues, …) or a literal
//    that is not black. `--live` (running work's presence) may glow. Rings
//    (`0 0 0 <w> <color>`: no offset, no blur) are strokes, not shadows, and
//    may carry a state color; so may inset layers (they light the inside).
//    `drop-shadow()` in a `filter` is checked the same way.
// 3. ring: a `0 0 0 1px var(--l2|--l3)` gray ring on a floating surface (a
//    rule that also sets a backdrop filter, the glass or modal tokens or a
//    rim): a float's edge is the ladder's `--pop-edge` hairline and its rim.
//
// A declaration preceded by `/* shadow-lint: allow <why> */` is skipped.
// Custom properties are checked when their name says they hold a shadow
// (`--pop-shadow`, `--tp-drop`, `--x-lift`, `--x-press`).
// No dependencies: a small declaration scanner, not a full CSS parser.
import { readFileSync } from "node:fs";
import { Glob } from "bun";

/** Tokens that carry a hue: a shadow built from one is tinted. */
const HUES = [
	"tc", "a1", "a2", "grad", "ink-pen", "tv-sel-a", "tv-sel-b", "tn-sel", "sf-info", "sf-user", "cc", "tg", "lc",
	"pk-c", "rail",
	...["accent", "ok", "warn", "bad"].flatMap((h) => [
		h, `${h}-ink`, `${h}-fill`, `${h}-fill-hover`, `${h}-fill-press`, `${h}-tint`, `${h}-tint-strong`, `${h}-border`, `${h}-ring`,
	]),
];
const HUE_REF = new RegExp(`var\\(\\s*--(?:${HUES.join("|")}|data-(?:tint-)?\\d)\\b`);
/** Declarations that make a rule a floating surface. */
const FLOATS = /^(-webkit-)?backdrop-filter$|^-aiden-rim$/;
const FLOAT_VALUES = /var\(--(pop-glass|pop-bg|modal-bg|pop-shadow|modal-shadow|pop-filter|modal-filter)\b/;
/** Custom properties that hold a shadow list. */
const SHADOW_VARS = /^--[\w-]*(shadow|-drop|-lift|-press)$/;
const ALLOW = /shadow-lint:\s*allow\b/;

interface Decl {
	prop: string;
	value: string;
	line: number;
	allowed: boolean;
}

interface Finding {
	file: string;
	line: number;
	kind: "spread" | "tint" | "ring";
	text: string;
}

/** Splits `s` at top-level occurrences of `sep` (outside parentheses). */
function splitTop(s: string, sep: string): string[] {
	const out: string[] = [];
	let depth = 0;
	let cur = "";
	for (const ch of s) {
		if (ch === "(") depth++;
		else if (ch === ")") depth--;
		if (depth === 0 && (sep === " " ? /\s/.test(ch) : ch === sep)) {
			if (cur.trim()) out.push(cur.trim());
			cur = "";
			continue;
		}
		cur += ch;
	}
	if (cur.trim()) out.push(cur.trim());
	return out;
}

/** A length token's px, `null` for anything else (a color, `calc()`, `var()`). */
function px(token: string): number | null {
	const m = /^(-?(?:\d+\.?\d*|\.\d+))(px)?$/.exec(token);
	if (!m) return null;
	if (!m[2] && Number(m[1]) !== 0) return null;
	return Number(m[1]);
}

/** Whether a literal color is black (any alpha) or no color at all. */
function blackLiteral(color: string): boolean {
	const c = color.toLowerCase().replace(/\s+/g, " ").trim();
	if (c === "black" || c === "transparent" || c === "currentcolor") return true;
	const hex = /^#([0-9a-f]{3,8})$/.exec(c);
	if (hex) {
		const h = hex[1];
		const rgb = h.length <= 4 ? h.slice(0, 3) : h.slice(0, 6);
		return /^0+$/.test(rgb);
	}
	const fn = /^(rgba?|hsla?)\((.*)\)$/.exec(c);
	if (fn && !fn[2].includes("from") && !fn[2].includes("var(")) {
		const parts = fn[2].split(/[\s,/]+/).filter(Boolean);
		if (fn[1].startsWith("rgb")) return parts.slice(0, 3).every((p) => parseFloat(p) === 0);
		return parseFloat(parts[2] ?? "1") === 0;
	}
	return false;
}

/** Why a shadow's color is tinted, or `null` when it is black, neutral or unknowable here. */
function tinted(color: string): string | null {
	const c = color.trim();
	if (/var\(\s*--live\b/.test(c) && !HUE_REF.test(c)) return null;
	const ld = /^light-dark\((.*)\)$/s.exec(c);
	if (ld) {
		for (const arm of splitTop(ld[1], ",")) {
			const why = tinted(arm);
			if (why) return why;
		}
		return null;
	}
	if (HUE_REF.test(c)) return "built from a hue token";
	// A token alone, or a color relative to a neutral one (--t*, --l*): left to its definition.
	if (c.includes("var(")) return null;
	if (/^(rgba?|hsla?|#|[a-z]+$)/i.test(c) && !blackLiteral(c)) return "a color that is not black";
	if (/^(oklch|oklab|lab|lch|color-mix|color)\(/i.test(c)) return "a color that is not black";
	return null;
}

/** One shadow layer's parts. */
interface Layer {
	inset: boolean;
	lengths: number[];
	color: string;
}

function layer(text: string): Layer | null {
	const tokens = splitTop(text, " ");
	let inset = false;
	const lengths: number[] = [];
	const colors: string[] = [];
	for (const t of tokens) {
		if (t === "inset") inset = true;
		else {
			const n = px(t);
			if (n !== null) lengths.push(n);
			else if (/^(calc|var|max|min|clamp)\(/.test(t) && !lengths.length && !colors.length) return null;
			else if (/^(calc|max|min|clamp)\(/.test(t)) return null;
			else colors.push(t);
		}
	}
	if (lengths.length < 2) return null;
	return { inset, lengths, color: colors.join(" ") };
}

function checkShadowList(value: string, decl: Decl, file: string, floating: boolean, out: Finding[]) {
	for (const text of splitTop(value, ",")) {
		const l = layer(text);
		if (!l) continue;
		const [x, y, blur = 0, spread = 0] = l.lengths;
		const casts = x !== 0 || y !== 0 || blur !== 0;
		if (!l.inset && blur > 0 && spread < -blur / 3 - 1e-6) {
			out.push({ file, line: decl.line, kind: "spread", text: `${text}: spread ${spread} under −⅓ of blur ${blur}` });
		}
		if (!l.inset && casts) {
			const why = tinted(l.color);
			if (why) out.push({ file, line: decl.line, kind: "tint", text: `${text}: ${why}` });
		}
		if (floating && !l.inset && !casts && spread === 1 && /^var\(--l[23]\)$/.test(l.color.trim())) {
			out.push({ file, line: decl.line, kind: "ring", text: `${text}: a gray ring on a floating surface` });
		}
	}
}

function checkFilter(value: string, decl: Decl, file: string, out: Finding[]) {
	for (const m of value.matchAll(/drop-shadow\(/g)) {
		let depth = 1;
		let i = (m.index ?? 0) + m[0].length;
		const start = i;
		for (; i < value.length && depth > 0; i++) {
			if (value[i] === "(") depth++;
			else if (value[i] === ")") depth--;
		}
		const inner = value.slice(start, i - 1);
		const l = layer(inner);
		if (!l) continue;
		const [x, y, blur = 0] = l.lengths;
		if (x === 0 && y === 0 && blur === 0) continue;
		const why = tinted(l.color);
		if (why) out.push({ file, line: decl.line, kind: "tint", text: `drop-shadow(${inner}): ${why}` });
	}
}

/** Checks one block's own declarations. */
function checkBlock(decls: Decl[], file: string, out: Finding[]) {
	const floating = decls.some(
		(d) => (FLOATS.test(d.prop) && !/^none$/.test(d.value.trim())) || FLOAT_VALUES.test(d.value),
	);
	for (const d of decls) {
		if (d.allowed) continue;
		if (d.prop === "box-shadow" || SHADOW_VARS.test(d.prop)) checkShadowList(d.value, d, file, floating, out);
		else if (d.prop === "filter" || d.prop === "-webkit-filter") checkFilter(d.value, d, file, out);
	}
}

/** Scans `text` into blocks of declarations and checks each block as it closes. */
function lint(file: string, text: string, out: Finding[]) {
	const stack: Decl[][] = [[]];
	let seg = "";
	let segLine = 1;
	let line = 1;
	let depth = 0;
	let allow = false;
	const flush = () => {
		const s = seg.trim();
		const colon = s.indexOf(":");
		if (colon > 0) {
			stack.at(-1)?.push({
				prop: s.slice(0, colon).trim().toLowerCase(),
				value: s.slice(colon + 1).replace(/!important\s*$/, "").trim(),
				line: segLine,
				allowed: allow,
			});
		}
		seg = "";
		allow = false;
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
			seg = "";
			allow = false;
			stack.push([]);
		} else if (ch === ";") {
			flush();
		} else if (ch === "}") {
			flush();
			const block = stack.pop();
			if (block) checkBlock(block, file, out);
			if (!stack.length) stack.push([]);
		} else {
			seg += ch;
		}
	}
	flush();
	for (const block of stack) checkBlock(block, file, out);
}

const args = process.argv.slice(2);
const files = args.length
	? args
	: [...new Glob("{lib,app}/*/styles/**/*.css").scanSync({ cwd: process.cwd() })].sort();
const findings: Finding[] = [];
for (const file of files) lint(file, readFileSync(file, "utf8"), findings);
for (const f of findings) console.log(`${f.file}:${f.line}: ${f.kind}: ${f.text}`);
console.log(`${findings.length} shadow finding(s) in ${files.length} sheet(s)`);
process.exit(findings.length ? 1 : 0);
