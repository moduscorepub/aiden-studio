#!/usr/bin/env bun
// Checks the native stylesheets' interactive controls against the flat-controls
// policy (the native-app-design skill: no words in capsules, no rimmed gray
// buttons, no raised plates).
//
//   bun tools/css/controls.ts [<sheet.css>…]   default: every {lib,app}/*/styles sheet
//
// A rule is a control rule when its selector subject (the last compound, with
// CSS nesting resolved) names an interactive control: `button`, `.btn`, or a
// class ending in -btn, -seg, -chip, -pill, -tab, -toggle, -done, -cancel,
// -thumb, or `.mthumb`. In those rules it reports:
//
//   capsule   a radius of 999px, 9999px, 50% or 100%, or a px radius of at least
//             half a px `height` declared in the same rule: text controls are
//             flat chips (4/6px desktop, 8px phone), never capsules or circles.
//   rim       a fill together with an `inset 0 0 0 1px` ring at rest: the gray
//             rimmed button. State rules (:hover, :active, :focus*, :checked,
//             .on/.sel/.active/.cur, [aria-*]) may ring; outlined groups with no
//             fill (the segmented recipe) are fine.
//   raised    a drop (non-inset) box-shadow, a gradient background, or a
//             backdrop-filter on a control: no plates, gloss or glass on controls.
//
// Legitimate shapes are skipped by name so they need few allow comments: data
// chips (tag, badge, count, branch, kernel, status), switches, sliders, checks,
// avatars, toasts, tooltips, layout tabs (studio/rail/dock), floating bars,
// scrollbars, and icon-only buttons (`ico`/`icon` in the class), whose
// circles are fine on desktop. Raised checks also skip floating pills (the
// composer, "↓ Latest", folded-lines) by name.
//
// A declaration preceded by `/* controls-lint: allow <why> */` is skipped.

import { Glob } from "bun";

const ALLOW = /controls-lint:\s*allow\b/;
const CONTROL =
	/(^|[^\w-])button\b|\.btn\b|\.mthumb\b|\.[\w-]+-(btn|seg|chip|pill|tab|toggle|done|cancel|thumb)(?![\w-])/;
const EXEMPT =
	/(switch|slider|range|check|radio|avatar|badge|count|tag|branch|kernel|status|toast|tip|scroll|studio|rail|dock|ico|icon|latest|fold|composer|swatch|dot|knob|sld)/i;
// Thumbnails, not segmented thumbs.
const THUMBNAIL = /\.(sf|ed|tp|sf-ed|sf-carousel)-thumb\b/;
const STATE = /:(hover|active|focus[\w-]*|checked)|\.(on|sel|active|cur|selected|pressed)\b|\[aria-/;

interface Decl {
	prop: string;
	value: string;
	line: number;
	allowed: boolean;
}
interface Finding {
	file: string;
	line: number;
	kind: "capsule" | "rim" | "raised";
	selector: string;
	text: string;
}

/** Splits `s` on `sep` outside parentheses and brackets. */
function splitTop(s: string, sep: string): string[] {
	const out: string[] = [];
	let depth = 0;
	let cur = "";
	for (const ch of s) {
		if (ch === "(" || ch === "[") depth++;
		else if (ch === ")" || ch === "]") depth--;
		if (ch === sep && depth === 0) {
			out.push(cur);
			cur = "";
		} else cur += ch;
	}
	out.push(cur);
	return out;
}

/** Resolves a nested selector list against its parent list. */
function nest(parents: string[], sel: string): string[] {
	const own = splitTop(sel, ",").map((s) => s.trim()).filter(Boolean);
	if (!parents.length) return own;
	const out: string[] = [];
	for (const p of parents)
		for (const s of own) out.push(s.includes("&") ? s.replaceAll("&", p) : `${p} ${s}`);
	return out;
}

/** The last compound of a selector (its subject). */
function subject(sel: string): string {
	const parts = splitTop(sel.replace(/\s*([>+~])\s*/g, " "), " ").filter(Boolean);
	return parts.at(-1) ?? "";
}

const px = (v: string): number | null => {
	const m = /^(-?[\d.]+)px$/.exec(v.trim());
	return m ? Number(m[1]) : null;
};

function checkRule(selectors: string[], decls: Decl[], file: string, out: Finding[]) {
	// Floating pills (folded lines, ↓ Latest) are skipped by any compound naming them.
	selectors = selectors.filter((s) => !/\b(fold|latest|toast)\b/.test(s));
	const subjects = selectors.map(subject).filter((s) => CONTROL.test(s) && !EXEMPT.test(s.replace(/:[\w-]+(\([^)]*\))?/g, "")) && !THUMBNAIL.test(s));
	if (!subjects.length) return;
	const sel = selectors[selectors.findIndex((s) => subjects.includes(subject(s)))] ?? selectors[0];
	const atRest = subjects.some((s) => !STATE.test(s));
	const get = (p: string) => decls.findLast((d) => d.prop === p);
	const height = px(get("height")?.value ?? "") ?? px(get("min-height")?.value ?? "");
	const push = (d: Decl, kind: Finding["kind"], text: string) =>
		out.push({ file, line: d.line, kind, selector: sel.replace(/\s+/g, " "), text });
	for (const d of decls) {
		if (d.allowed) continue;
		const v = d.value.trim();
		if (d.prop === "border-radius") {
			if (/\b(999|9999)px\b|\b(50|100)%/.test(v)) push(d, "capsule", `border-radius: ${v}`);
			else if (height) {
				const r = Math.max(...v.split(/\s+/).map((x) => px(x) ?? 0));
				if (r * 2 >= height) push(d, "capsule", `border-radius: ${v} on height ${height}px`);
			}
		} else if (d.prop === "box-shadow" && v !== "none") {
			for (const layer of splitTop(v, ",")) {
				if (!/\binset\b/.test(layer) && !/^\s*(none|0)\s*$/.test(layer) && !/^\s*0(px)?\s+0(px)?\s+0(px)?\s+[\d.]+px\b/.test(layer) && !/^\s*var\(/.test(layer)) {
					push(d, "raised", `drop shadow: ${layer.trim()}`);
					break;
				}
			}
		} else if (/^background(-image)?$/.test(d.prop) && /gradient\(/.test(v)) {
			push(d, "raised", `gradient: ${v.slice(0, 60)}`);
		} else if (/^backdrop-filter$/.test(d.prop) && v !== "none") {
			push(d, "raised", `backdrop-filter: ${v}`);
		}
	}
	if (atRest) {
		const fill = decls.find(
			(d) => !d.allowed && /^background(-color)?$/.test(d.prop) && !/^(none|transparent|unset|initial)$/.test(d.value.trim()),
		);
		const ring = decls.find((d) => !d.allowed && d.prop === "box-shadow" && /inset\s+0(px)?\s+0(px)?\s+0(px)?\s+1px/.test(d.value));
		if (fill && ring) push(ring, "rim", `fill ${fill.value.trim().slice(0, 40)} + ring`);
	}
}

/** Scans `text` into rules, resolving nesting, and checks each rule's own declarations. */
function lint(file: string, text: string, out: Finding[]) {
	// Each frame: resolved selectors (null for at-rules that are transparent, "skip" for keyframes) and declarations.
	type Frame = { sels: string[] | null; skip: boolean; decls: Decl[] };
	const stack: Frame[] = [{ sels: null, skip: false, decls: [] }];
	let seg = "";
	let segLine = 1;
	let line = 1;
	let paren = 0;
	let allow = false;
	const flushDecl = () => {
		const s = seg.trim();
		const colon = s.indexOf(":");
		const top = stack.at(-1)!;
		if (colon > 0 && !s.startsWith("@"))
			top.decls.push({
				prop: s.slice(0, colon).trim().toLowerCase(),
				value: s.slice(colon + 1).replace(/!important\s*$/, "").trim(),
				line: segLine,
				allowed: allow,
			});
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
		if (ch === '"' || ch === "'") {
			const end = text.indexOf(ch, i + 1);
			const str = text.slice(i, end < 0 ? text.length : end + 1);
			line += str.split("\n").length - 1;
			seg += str;
			i = end < 0 ? text.length : end;
			continue;
		}
		if (ch === "\n") line++;
		if (!seg.trim() && !/\s/.test(ch)) segLine = line;
		if (ch === "(") paren++;
		else if (ch === ")") paren--;
		if (paren > 0) {
			seg += ch;
			continue;
		}
		if (ch === ";") flushDecl();
		else if (ch === "{") {
			const head = seg.trim();
			const parent = stack.at(-1)!;
			let frame: Frame;
			if (head.startsWith("@")) {
				frame = { sels: parent.sels, skip: parent.skip || /^@(keyframes|font-face|property)/.test(head), decls: [] };
			} else {
				frame = { sels: nest(parent.sels ?? [], head), skip: parent.skip, decls: [] };
			}
			stack.push(frame);
			seg = "";
			allow = false;
		} else if (ch === "}") {
			flushDecl();
			const f = stack.pop();
			// An at-rule inside a rule shares its parent's selectors; its declarations are checked as their own block.
			if (f && !f.skip && f.sels) checkRule(f.sels, f.decls, file, out);
			if (!stack.length) stack.push({ sels: null, skip: false, decls: [] });
		} else seg += ch;
	}
}

const args = process.argv.slice(2);
const files = args.length
	? args
	: [...new Glob("{lib,app}/*/styles/**/*.css").scanSync({ cwd: process.cwd() })].sort();
const findings: Finding[] = [];
for (const f of files) lint(f, await Bun.file(f).text(), findings);
for (const f of findings) console.log(`${f.file}:${f.line}  ${f.kind}  ${f.selector}  ${f.text}`);
if (findings.length) {
	const by = new Map<string, number>();
	for (const f of findings) by.set(f.file, (by.get(f.file) ?? 0) + 1);
	console.error(`\n${findings.length} control finding(s) in ${by.size} file(s) (see tools/css/controls.ts header)`);
	process.exit(1);
}
