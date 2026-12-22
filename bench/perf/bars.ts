// Small-multiple bar charts as SVG, in a light and a dark theme for GitHub's `<picture>` switch.
// Each panel lists the frameworks top to bottom with one bar per series (a machine, a model), the
// best bar of each series in the accent. Every panel has its own linear scale, shared by its
// series; when one framework's bars are over three times the next framework's, they are cut short
// with a break and keep their numbers, so one outlier doesn't flatten the rest of its panel.
// ui-bench's charts.ts and ui-agent-bench's site.ts draw with it.

/** The winning bar takes `accent`, the others `other`; the `2` shades are for the second series. */
export const THEMES = {
	light: {
		ink: '#17191c',
		muted: '#6b7280',
		accent: '#0a6cf5',
		accent2: '#93bdf9',
		other: '#b9bec6',
		other2: '#e0e3e7',
		rule: '#e4e6ea',
	},
	dark: {
		ink: '#e8eaed',
		muted: '#8f96a1',
		accent: '#3d9bff',
		accent2: '#22568f',
		other: '#5b626d',
		other2: '#363b43',
		rule: '#2a2e35',
	},
};
export type Theme = (typeof THEMES)['light'];

/** One small multiple: `values[framework][series]`, lower is better unless `higher`. */
export type Panel = {
	title: string;
	note: string;
	values: number[][];
	higher?: boolean;
	/** Shown muted after each value, `[framework][series]`: the frame rate beside CPU time. */
	suffix?: string[][];
};

/** A framework a panel shows, in panel order. */
export type Framework = { id: string; name: string };

/** A whole chart: its heading, the frameworks every panel lists, the series' legend names, its panels. */
export type Chart = {
	title: string;
	subtitle: string;
	frameworks: readonly Framework[];
	/** One name per bar of a framework; with more than one, a legend names them under the subtitle. */
	series: readonly string[];
	panels: readonly Panel[];
};

const W = 960;
const PAD = 24;
const COLS = 3;
const GUTTER = 36;
const COL_W = (W - 2 * PAD - (COLS - 1) * GUTTER) / COLS;
const LABEL_W = 80;
const VALUE_W = 76;
/** Room for a value plus its suffix (`0.28 · 2,973 fps`). */
const VALUE_SUFFIX_W = 108;
const PANEL_TOP = 40;
const PANEL_GAP = 24;
const FONT = "Geist, ui-sans-serif, -apple-system, 'Segoe UI', Helvetica, Arial, sans-serif";

/** Three significant digits, no thousands separator: 1.12, 32.2, 170, 1011. */
export function fmt(v: number): string {
	if (v >= 100) return String(Math.round(v));
	return v.toFixed(v >= 10 ? 1 : 2);
}

function esc(s: string): string {
	return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

/** A text element; `tail` is markup appended after the escaped `s` (a `<tspan>`). */
function text(x: number, y: number, s: string, attrs: string, tail = ''): string {
	return `<text x="${x.toFixed(1)}" y="${y.toFixed(1)}" ${attrs}>${esc(s)}${tail}</text>`;
}

/** Bar geometry for `n` series of `frameworks` rows: thinner bars when they share a framework's row. */
function rows(n: number, frameworks: number) {
	const bar = n > 1 ? 10 : 14;
	const pitch = bar + 3;
	const group = n * pitch - 3 + 10;
	return { bar, pitch, group, height: PANEL_TOP + frameworks * group - 10 };
}

function panel(p: Panel, frameworks: readonly Framework[], x: number, y: number, t: Theme, n: number): string {
	const out: string[] = [];
	out.push(text(x, y + 14, p.title, `font-size="14" font-weight="600" fill="${t.ink}"`));
	out.push(text(x, y + 31, p.note, `font-size="12" fill="${t.muted}"`));
	// Scale to the runner-up framework when one framework is over three times it, in any series.
	const tops = p.values.map(v => Math.max(...v)).sort((a, b) => b - a);
	const broken = tops[0] > 3 * tops[1];
	const max = broken ? tops[1] * 1.35 : tops[0];
	const pick = p.higher ? Math.max : Math.min;
	const best = Array.from({ length: n }, (_, m) => pick(...p.values.map(v => v[m])));
	const { bar, pitch, group } = rows(n, frameworks.length);
	const barX = x + LABEL_W;
	const barW = COL_W - LABEL_W - (p.suffix ? VALUE_SUFFIX_W : VALUE_W);
	frameworks.forEach((fw, f) => {
		const top = y + PANEL_TOP + f * group;
		const labelY = top + (n * pitch - 3) / 2 + 4;
		out.push(text(x, labelY, fw.name, `font-size="12" fill="${t.ink}"`));
		p.values[f].forEach((v, m) => {
			const rowY = top + m * pitch;
			const win = v === best[m];
			const fill = `fill="${m > 0 ? (win ? t.accent2 : t.other2) : win ? t.accent : t.other}"`;
			const cut = v > max;
			const w = cut ? barW : Math.max(2, (v / max) * barW);
			if (cut) {
				// Slanted gap near the end: the bar is longer than the panel shows.
				const g = barX + w - 12;
				out.push(
					`<polygon points="${barX},${rowY} ${g + 2},${rowY} ${g - 2},${rowY + bar} ${barX},${rowY + bar}" ${fill}/>`,
					`<polygon points="${g + 6},${rowY} ${barX + w},${rowY} ${barX + w},${rowY + bar} ${g + 2},${rowY + bar}" ${fill}/>`
				);
			} else {
				out.push(`<rect x="${barX}" y="${rowY}" width="${w.toFixed(1)}" height="${bar}" rx="2" ${fill}/>`);
			}
			const suffix = p.suffix?.[f][m];
			out.push(
				text(
					barX + w + 6,
					rowY + bar / 2 + 4,
					fmt(v),
					`font-size="12" font-weight="${win ? 600 : 400}" fill="${win ? t.ink : t.muted}"`,
					// `dx`, not a leading space: renderers drop whitespace at a tspan's start.
					suffix ? `<tspan dx="4" font-weight="400" fill="${t.muted}">·\u00a0${esc(suffix)}</tspan>` : ''
				)
			);
		});
	});
	return out.join('\n');
}

/** `c` as an SVG document in theme `t`: three panels a line. */
export function chart(c: Chart, t: Theme): string {
	const n = c.series.length;
	// A legend line under the subtitle when bars stand for more than one series.
	const head = n > 1 ? 112 : 88;
	const panelH = rows(n, c.frameworks.length).height;
	const lines = Math.ceil(c.panels.length / COLS);
	const h = head + lines * panelH + (lines - 1) * PANEL_GAP + PAD;
	const out = [
		`<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${h}" viewBox="0 0 ${W} ${h}" font-family="${FONT}" style="font-variant-numeric: tabular-nums">`,
		text(PAD, PAD + 18, c.title, `font-size="20" font-weight="600" fill="${t.ink}"`),
		text(PAD, PAD + 40, c.subtitle, `font-size="13" fill="${t.muted}"`),
	];
	if (n > 1) {
		// Each legend entry: the series' accent and neutral swatches, then its name.
		let x = PAD;
		c.series.forEach((label, i) => {
			out.push(
				`<rect x="${x}" y="${PAD + 54}" width="14" height="10" rx="2" fill="${i > 0 ? t.accent2 : t.accent}"/>`,
				`<rect x="${x + 16}" y="${PAD + 54}" width="14" height="10" rx="2" fill="${i > 0 ? t.other2 : t.other}"/>`,
				text(x + 38, PAD + 63, label, `font-size="13" fill="${t.ink}"`)
			);
			x += 38 + label.length * 7.2 + 28;
		});
	}
	out.push(
		`<line x1="${PAD}" y1="${head - 14}" x2="${W - PAD}" y2="${head - 14}" stroke="${t.rule}" stroke-width="1"/>`
	);
	c.panels.forEach((p, i) => {
		const x = PAD + (i % COLS) * (COL_W + GUTTER);
		const y = head + Math.floor(i / COLS) * (panelH + PANEL_GAP);
		out.push(panel(p, c.frameworks, x, y, t, n));
	});
	out.push('</svg>', '');
	return out.join('\n');
}
