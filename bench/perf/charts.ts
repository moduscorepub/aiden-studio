// Draws ui-bench results as SVG charts, each in a light and a dark variant for GitHub's `<picture>`
// theme switch. Given results from several machines (a Linux and a macOS run), every panel shows
// each framework once per machine, the first file's bar on top:
//
//   bun bench/perf/charts.ts <linux-results.json> [<macos-results.json>] [--out DIR]
//
// Writes cpu (each value followed by its frame rate when every run was `--unthrottled`), memory and
// launch as `<name>-light.svg` / `<name>-dark.svg` to DIR (default `charts/` beside the first
// results file). bars.ts draws them: a scale per panel, outliers (GPUI's 10,000-row list) cut short.
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import { chart, fmt, type Panel, type Theme, THEMES } from './bars.ts';

type Stat = { median: number; n: number };
type Results = {
	summary: Record<string, Record<string, Record<string, Stat>>>;
	footprint: Record<string, { bytes: number }>;
	options: { unthrottled: boolean };
	environment: {
		/** Missing in results written before macOS support: Linux. */
		platform?: 'linux' | 'darwin';
		/** First comma-separated part is the GPU model. */
		gpu: string;
		refreshHz?: number;
		/** Linux runs before `refreshHz`: `… 60.00 Hz`. */
		xrandr?: string;
		electron: string;
		gpui: string;
		/** Missing in results written before Rune joined. */
		rune?: string;
	};
};

/** One machine's run: its results and how the legend names it. */
type Machine = { r: Results; mac: boolean; label: string };

/** Every framework a panel can show, top to bottom. */
const ALL_FRAMEWORKS = [
	{ id: 'aiden', name: 'AidenKit' },
	{ id: 'electron', name: 'Electron' },
	{ id: 'gpui', name: 'GPUI' },
	{ id: 'rune', name: 'Rune' },
];
/** The frameworks every machine's results measured (set once the results are read). */
let FRAMEWORKS = ALL_FRAMEWORKS;

/** A chart of `panels` with one bar per machine, named in the legend when there are several. */
function machineChart(title: string, subtitle: string, panels: Panel[], machines: Machine[], t: Theme): string {
	return chart({ title, subtitle, panels, frameworks: FRAMEWORKS, series: machines.map(m => m.label) }, t);
}

const NOTES: Record<string, string> = {
	list: '10,000 rows, all in the tree, scrolling',
	'list-idiomatic': 'the same list, each framework’s own idiom',
	text: '18,000 words reflowed every frame',
	grid: '640 cells, 160 updates a frame',
	anim: '1,000 cards moving and fading',
};
const ANIMATED = ['list', 'list-idiomatic', 'text', 'grid', 'anim'];

function charts(machines: Machine[]): Record<string, (t: Theme) => string> {
	const get = (c: string, metric: string) =>
		FRAMEWORKS.map(fw => machines.map(m => m.r.summary[c][fw.id][metric].median));
	const e = machines[0].r.environment;
	const unthrottled = machines.every(m => m.r.options.unthrottled);
	const versions = [
		`Electron ${e.electron.match(/electron (\d+)/)?.[1] ?? '?'}`,
		`GPUI ${e.gpui.match(/^\d+\.\d+/)?.[0] ?? '?'}`,
		...(FRAMEWORKS.some(fw => fw.id === 'rune') ? [`Rune ${e.rune?.match(/#([0-9a-f]{7})/)?.[1] ?? '?'}`] : []),
	].join(', ');
	const one = machines.length === 1 ? ` · ${machines[0].label}` : '';
	const pacing = unthrottled
		? 'vsync off'
		: machines
				.map(m => `${Math.round(m.r.environment.refreshHz ?? Number(m.r.environment.xrandr?.match(/([\d.]+) Hz/)?.[1]))} Hz`)
				.join(' / ');
	// A partial rerun can change the sample count for just one row.
	const setup = (cases: string[]) => {
		const counts = new Set<number>();
		for (const { r } of machines) {
			for (const c of cases) {
				const metric = c === 'startup' ? 'launch_ms' : 'fps';
				for (const fw of FRAMEWORKS) counts.add(r.summary[c][fw.id][metric].n);
			}
		}
		const runs = [...counts].sort((a, b) => a - b).join(' or ');
		return `Median of ${runs} runs${one} · ${pacing} · ${versions}`;
	};
	const anyMac = machines.some(m => m.mac);
	const memory = anyMac
		? machines.length > 1
			? 'Linux: PSS, macOS: physical footprint'
			: 'physical footprint'
		: 'PSS';
	// Paced runs hold the display's refresh in most cases, so only unthrottled frame rates are shown.
	const fps = (c: string) => (unthrottled ? get(c, 'fps').map(v => v.map(f => `${fmt(f)} fps`)) : undefined);
	return {
		cpu: t =>
			machineChart(
				'CPU time per frame, ms · lower is better',
				`${setup(ANIMATED)}${unthrottled ? ' · frames per second after each value' : ''}`,
				ANIMATED.map(c => ({ title: c, note: NOTES[c], values: get(c, 'cpu_ms_per_frame'), suffix: fps(c) })),
				machines,
				t
			),
		memory: t =>
			machineChart(
				'Memory, MiB · lower is better',
				`${setup(['startup', ...ANIMATED])} · ${memory} · process tree, peak except at startup`,
				[
					{ title: 'startup', note: 'a settings page, idle', values: get('startup', 'idle_pss_mib') },
					...ANIMATED.map(c => ({ title: c, note: NOTES[c], values: get(c, 'peak_pss_mib') })),
				],
				machines,
				t
			),
		launch: t =>
			machineChart(
				'Launch and size · lower is better',
				`${setup(['startup'])} · warm start of a settings page`,
				[
					{ title: 'Launch to first frame', note: 'ms, spawn to presented frame', values: get('startup', 'launch_ms') },
					{ title: 'CPU until first frame', note: 'ms, all threads and processes', values: get('startup', 'launch_cpu_ms') },
					{
						title: 'Size on disk',
						note: 'MiB, binary and runtime files',
						values: FRAMEWORKS.map(fw => machines.map(m => m.r.footprint[fw.id].bytes / 2 ** 20)),
					},
				],
				machines,
				t
			),
	};
}

const args = process.argv.slice(2);
const outAt = args.indexOf('--out');
const inputs = args.filter((a, i) => !a.startsWith('--') && (outAt < 0 || i !== outAt + 1));
if (!inputs.length) {
	console.error('usage: bun bench/perf/charts.ts <results.json>... [--out DIR]');
	process.exit(2);
}
const machines: Machine[] = inputs.map(path => {
	const r: Results = JSON.parse(readFileSync(path, 'utf8'));
	const mac = r.environment.platform === 'darwin';
	const gpu = r.environment.gpu.split(',')[0].replace(/^NVIDIA GeForce /, '');
	return { r, mac, label: `${mac ? 'macOS' : 'Linux'} · ${gpu}` };
});
FRAMEWORKS = ALL_FRAMEWORKS.filter(fw => machines.every(m => fw.id in m.r.footprint));
const out = outAt >= 0 ? args[outAt + 1] : join(dirname(inputs[0]), 'charts');
mkdirSync(out, { recursive: true });
const drawn = charts(machines);
let written = 0;
for (const name in drawn) {
	for (const theme in THEMES) {
		writeFileSync(join(out, `${name}-${theme}.svg`), drawn[name](THEMES[theme as keyof typeof THEMES]));
		written++;
	}
}
console.log(`wrote ${written} charts to ${out}`);
