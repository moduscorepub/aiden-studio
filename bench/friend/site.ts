// Publishing ui-agent-bench results: one passing run per task, framework and model becomes that
// cell's example, its source copied into examples/; results/index.html shows every cell's tokens,
// then per task the reference beside each example's final shot and code; and
// results/charts/tokens-{light,dark}.svg draws the tokens the way ../perf draws its measurements.
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, extname, join } from 'node:path';

import { chart, THEMES } from '../perf/bars.ts';
import { type Result, tok, uncachedTokens } from './report.ts';
import { BENCH, FRAMEWORK_NAMES, type Framework, loadTasks, referenceFrames, run, type Task } from './setup.ts';
import type { Run } from './trial.ts';

/** A model's results and the directory they live in. */
export interface Job {
	result: Result;
	dir: string;
}

/** The run a cell shows, and its source files (relative to its work directory). */
interface Example {
	run: Run;
	files: string[];
}

const EXAMPLES = join(BENCH, 'examples');
/** What of an agent's work is source: everything else it left (tree dumps, scratch output) is not shown. */
const SOURCE: Record<string, string> = { '.rs': 'rust', '.css': 'css', '.html': 'html', '.js': 'js', '.ts': 'js', '.toml': 'toml' };
const MODEL_NAMES: Record<string, string> = {
	'anthropic/claude-opus-5-5': 'Claude Opus 5.5',
	'anthropic/claude-sonnet-5-5': 'Claude Sonnet 5.5',
	'aiden/deepseek/deepseek-v4.1-flash': 'DeepSeek V4.1 Flash',
};

/** The frameworks' versions as the starters pin them: `Electron 45, GPUI 0.3, Rune fd7aa09`. */
function versions(): string {
	const starter = (path: string) => readFileSync(join(BENCH, 'starters', path), 'utf8');
	const electron = starter('electron/package.json').match(/"electron": "(\d+)/)?.[1];
	const gpui = starter('gpui/Cargo.toml').match(/^gpui = \{ version = "=(\d+\.\d+)/m)?.[1];
	const rune = starter('rune/Cargo.toml').match(/rev = "([0-9a-f]{7})/)?.[1];
	return `Electron ${electron}, GPUI ${gpui}, Rune ${rune}`;
}

/**
 * Writes results/charts/tokens-{light,dark}.svg: a panel per task and model (tasks down, models
 * across), each framework's mean uncached tokens in thousands with its median turns after it.
 */
function writeCharts(jobs: readonly Job[], tasks: readonly Task[], frameworks: readonly Framework[]): void {
	const runs = jobs.flatMap(job => job.result.runs);
	const passed = runs.filter(run => run.pass).length;
	const perCell = [...new Set(jobs.map(job => job.result.config.runs))].join(' or ');
	const panels = tasks.flatMap(task =>
		jobs.map(job => {
			const cells = frameworks.map(framework => job.result.summary[task.id]?.[framework]);
			return {
				title: task.id,
				note: modelName(job.result.config.model),
				values: cells.map(cell => [(cell?.meanUncached ?? 0) / 1000]),
				suffix: cells.map(cell => [`${cell?.medianTurns ?? '—'} turns`]),
			};
		})
	);
	const spec = {
		title: 'Agent tokens per build, thousands · lower is better',
		subtitle: `Mean of ${perCell} omp sessions · ${passed === runs.length ? 'every run passed' : `${passed} of ${runs.length} runs passed`} · median turns after each value · ${versions()}`,
		frameworks: frameworks.map(id => ({ id, name: FRAMEWORK_NAMES[id] })),
		series: ['tokens'],
		panels,
	};
	const dir = join(BENCH, 'results/charts');
	mkdirSync(dir, { recursive: true });
	writeFileSync(join(dir, 'tokens-light.svg'), chart(spec, THEMES.light));
	writeFileSync(join(dir, 'tokens-dark.svg'), chart(spec, THEMES.dark));
}

/** `anthropic/claude-opus-5-5` → `opus-5.5`: a model's directory name under examples/. */
function slug(model: string): string {
	return model
		.slice(model.lastIndexOf('/') + 1)
		.replace(/^claude-/, '')
		.replace(/-(\d+)-(\d+)$/, '-$1.$2');
}

function modelName(model: string): string {
	return MODEL_NAMES[model] ?? slug(model);
}

/** Source files under `dir`, relative to it. */
function sources(dir: string, at = ''): string[] {
	const files: string[] = [];
	for (const entry of readdirSync(join(dir, at), { withFileTypes: true })) {
		const rel = at ? `${at}/${entry.name}` : entry.name;
		if (entry.isDirectory()) files.push(...sources(dir, rel));
		else if (entry.isFile() && SOURCE[extname(entry.name)]) files.push(rel);
	}
	return files.sort();
}

/** The cell's example: of its passing runs, the best checklist score, then the fewest uncached tokens. */
function pick(job: Job, task: string, framework: Framework): Example | null {
	const best = job.result.runs
		.filter(run => run.task === task && run.framework === framework && run.pass)
		.toSorted((a, b) => (b.score ?? 0) - (a.score ?? 0) || uncachedTokens(a) - uncachedTokens(b))[0];
	return best === undefined ? null : { run: best, files: sources(join(job.dir, best.work)) };
}

/** Every cell's example, keyed `task/framework/model-slug`. */
function examples(jobs: readonly Job[], tasks: readonly Task[], frameworks: readonly Framework[]): Map<string, Example> {
	const picked = new Map<string, Example>();
	for (const job of jobs) {
		for (const task of tasks) {
			for (const framework of frameworks) {
				const example = pick(job, task.id, framework);
				if (example !== null) picked.set(`${task.id}/${framework}/${slug(job.result.config.model)}`, example);
			}
		}
	}
	return picked;
}

/** Lines that are not blank. */
function lines(code: string): number {
	return code.split('\n').filter(line => line.trim() !== '').length;
}

/** Replaces examples/ with the picked examples' source and their README. */
function writeExamples(jobs: readonly Job[], tasks: readonly Task[], frameworks: readonly Framework[], picked: Map<string, Example>): void {
	for (const task of tasks) rmSync(join(EXAMPLES, task.id), { recursive: true, force: true });
	const rows: string[] = [];
	for (const task of tasks) {
		for (const framework of frameworks) {
			for (const job of jobs) {
				const key = `${task.id}/${framework}/${slug(job.result.config.model)}`;
				const example = picked.get(key);
				if (example === undefined) continue;
				for (const file of example.files) {
					const to = join(EXAMPLES, key, file);
					mkdirSync(dirname(to), { recursive: true });
					cpSync(join(job.dir, example.run.work, file), to);
				}
				const { run: ran } = example;
				rows.push(
					`| \`${task.id}\` | ${framework} | ${slug(job.result.config.model)} | \`${task.id}-${framework}-${ran.attempt}\` | ${tok(uncachedTokens(ran))} | ${tok(ran.totalTokens)} | ${ran.turns} | ${ran.shots} | ${((ran.score ?? 0) * 100).toFixed(0)}% |`
				);
			}
		}
	}
	const labels = jobs.map(job => `\`../results/${job.result.config.label}\``).join(', ');
	const readme = `# Examples

Implementations agents wrote in ui-agent-bench runs, one per task, framework and model: of that model's passing runs, the one with the best checklist score and then the fewest uncached tokens. Each holds only the source files the agent added or changed; everything else is the framework's starter. \`bench.ts publish\` writes this directory and \`../results/index.html\`, which shows each example's final shot beside its code.

\`\`\`
examples/<task>/<framework>/<model>/
\`\`\`

| Task | Framework | Model | Run | Uncached tokens | Processed tokens | Turns | Shots | Checklist |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
${rows.join('\n')}

Runs are those of ${labels}.

To build one, lay it over a copy of the framework's template, which \`bench.ts setup\` makes (fonts, toolchain and AidenKit's generated manifest included):

\`\`\`sh
bun bench/friend/bench.ts setup
cp -R ~/.cache/ui-agent-bench/templates/aiden /tmp/app
cp -R bench/friend/examples/motion/aiden/opus-5.5/. /tmp/app/
cd /tmp/app && CARGO_BUILD_BUILD_DIR=~/.cache/ui-agent-bench/cargo-build ./shot shot.png 1100
\`\`\`

Benchmark sessions never see these: AidenKit trials build against a snapshot that leaves out \`bench/\`, and a session that reaches this directory fails its integrity check.
`;
	writeFileSync(join(EXAMPLES, 'README.md'), readme);
}

function escape(text: string): string {
	return text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
}

/** Token patterns per language, each group a highlight class: c comment, s string, k keyword, n number, t tag or property. */
const GRAMMARS: Record<string, RegExp> = {
	rust: /(?<c>\/\/[^\n]*|\/\*[\s\S]*?\*\/)|(?<s>r#*"[\s\S]*?"#*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])')|(?<k>\b(?:as|break|const|continue|crate|else|enum|fn|for|if|impl|in|let|loop|match|mod|move|mut|pub|ref|return|self|Self|static|struct|super|trait|type|use|where|while|true|false)\b)|(?<t>\b[a-z_]\w*!|\b[A-Z]\w*\b)|(?<n>\b\d[\d_]*(?:\.\d+)?(?:[eE][+-]?\d+)?(?:_?[iuf](?:8|16|32|64|128|size))?\b|0x[\da-fA-F_]+)/g,
	css: /(?<c>\/\*[\s\S]*?\*\/)|(?<s>"[^"]*"|'[^']*')|(?<t>[\w-]+(?=\s*:[^:{]*[;}]))|(?<n>#[\da-fA-F]{3,8}\b|-?\b\d+(?:\.\d+)?(?:px|ms|s|deg|%|em|rem|fr|vw|vh)?\b)|(?<k>@[\w-]+)/g,
	html: /(?<c><!--[\s\S]*?-->)|(?<t><\/?[\w-]+|\/?>)|(?<s>"[^"]*")|(?<k>\b[\w-]+(?==))/g,
	js: /(?<c>\/\/[^\n]*|\/\*[\s\S]*?\*\/)|(?<s>`(?:\\.|[^`\\])*`|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*')|(?<k>\b(?:async|await|break|case|class|const|continue|else|export|for|from|function|if|import|in|let|new|of|return|switch|this|true|false|null|undefined|var|while)\b)|(?<n>\b\d+(?:\.\d+)?\b)/g,
	toml: /(?<c>#[^\n]*)|(?<s>"[^"]*")|(?<t>^\s*\[[^\]]*\])|(?<n>\b\d+(?:\.\d+)?\b)/gm,
};

/** `code` as HTML, its tokens wrapped in highlight spans. */
function highlight(code: string, language: string): string {
	const grammar = GRAMMARS[language];
	let html = '';
	let at = 0;
	for (const match of code.matchAll(grammar)) {
		const kind = Object.entries(match.groups ?? {}).find(([, value]) => value !== undefined)?.[0];
		if (kind === undefined || match[0] === '') continue;
		html += `${escape(code.slice(at, match.index))}<span class="${kind}">${escape(match[0])}</span>`;
		at = match.index + match[0].length;
	}
	return html + escape(code.slice(at));
}

/** Makes JPEG thumbnails with sips and returns them as data URLs. */
class Thumbnails {
	readonly #dir = mkdtempSync(join(tmpdir(), 'uab-thumbs-'));
	#count = 0;

	/** `png` `width` px wide; with `center`, only the window's middle 640×400, where an animated task's motion is. */
	async of(png: string, width: number, { center = false } = {}): Promise<string | null> {
		if (!existsSync(png)) return null;
		const id = this.#count++;
		const out = join(this.#dir, `${id}.jpg`);
		let source = png;
		if (center) {
			// sips resamples before it crops when given both, so the crop is its own pass.
			source = join(this.#dir, `${id}.png`);
			await run(['sips', '--cropToHeightWidth', '400', '640', png, '--out', source], this.#dir);
		}
		await run(['sips', '-s', 'format', 'jpeg', '-s', 'formatOptions', '78', '--resampleWidth', String(width), source, '--out', out], this.#dir);
		return `data:image/jpeg;base64,${readFileSync(out).toString('base64')}`;
	}

	dispose(): void {
		rmSync(this.#dir, { recursive: true, force: true });
	}
}

/** A table cell's tint: none at the row's cheapest, full at 8× it. */
function tint(value: number, min: number): string {
	const strength = Math.min(1, Math.log2(value / min) / 3);
	return `color-mix(in oklab, var(--hot) ${(strength * 38).toFixed(0)}%, transparent)`;
}

/** Each task's token table: models down, frameworks across. */
function tokenTables(jobs: readonly Job[], tasks: readonly Task[], frameworks: readonly Framework[]): string {
	return tasks
		.map(task => {
			const head = frameworks.map(framework => `<th>${FRAMEWORK_NAMES[framework]}</th>`).join('');
			const rows = jobs.map(job => {
				const cells = frameworks.map(framework => job.result.summary[task.id]?.[framework]);
				const min = Math.min(...cells.map(cell => cell?.meanUncached ?? Infinity));
				const tds = cells
					.map(cell => {
						if (cell === undefined || cell.meanUncached === null) return '<td>—</td>';
						return `<td style="background:${tint(cell.meanUncached, min)}"><b>${tok(cell.meanUncached)}</b><small>${tok(cell.meanProcessed)} processed · ${cell.medianTurns} turns · ${cell.passes}/${cell.runs}</small></td>`;
					})
					.join('');
				return `<tr><th>${modelName(job.result.config.model)}</th>${tds}</tr>`;
			});
			return `<h3><a href="#${task.id}">${task.id}</a></h3><table class="tokens"><tr><th></th>${head}</tr>${rows.join('')}</table>`;
		})
		.join('\n');
}

/** One task: its reference, then per model each framework's example shot and code. */
async function taskSection(
	jobs: readonly Job[],
	task: Task,
	frameworks: readonly Framework[],
	picked: Map<string, Example>,
	thumbs: Thumbnails
): Promise<string> {
	const frames = referenceFrames(task);
	const animated = frames.length > 1;
	const width = animated ? 300 : 640;
	const shotWidth = animated ? 160 : 400;
	const label = (ms: number | null): string => (ms === null ? '' : `<figcaption>${ms} ms</figcaption>`);
	const references = await Promise.all(
		frames.map(async frame => {
			const src = await thumbs.of(join(jobs[0].dir, 'reference', task.id, frame.file), width, { center: animated });
			return `<figure><img src="${src}" alt="reference">${label(frame.ms)}</figure>`;
		})
	);
	const sizes: string[] = [];
	const panels: string[] = [];
	for (const job of jobs) {
		const model = slug(job.result.config.model);
		const cards: string[] = [];
		const sizeCells: string[] = [];
		for (const framework of frameworks) {
			const example = picked.get(`${task.id}/${framework}/${model}`);
			if (example === undefined) {
				cards.push(`<article><h4>${FRAMEWORK_NAMES[framework]}</h4><p>No passing run.</p></article>`);
				sizeCells.push('<td>—</td>');
				continue;
			}
			const { run: ran, files } = example;
			const code = files.map(file => ({ file, text: readFileSync(join(job.dir, ran.work, file), 'utf8') }));
			const total = code.reduce((sum, { text }) => sum + lines(text), 0);
			const bytes = code.reduce((sum, { text }) => sum + Buffer.byteLength(text), 0);
			sizeCells.push(`<td><b>${total}</b><small>${(bytes / 1024).toFixed(1)} KB</small></td>`);
			const shots = await Promise.all(
				(ran.finalShots ?? []).map(async (shot, i) => {
					const src = await thumbs.of(join(job.dir, shot), shotWidth, { center: animated });
					return src === null ? '' : `<figure><img src="${src}" alt="final shot">${label(frames[i].ms)}</figure>`;
				})
			);
			const blocks = code
				.map(
					({ file, text }) =>
						`<details open><summary>${escape(file)} <small>${lines(text)} lines</small></summary><pre><code>${highlight(text, SOURCE[extname(file)])}</code></pre></details>`
				)
				.join('');
			cards.push(
				`<article><h4>${FRAMEWORK_NAMES[framework]} <small>${task.id}-${framework}-${ran.attempt}</small></h4><p class="stats">${tok(uncachedTokens(ran))} uncached · ${tok(ran.totalTokens)} processed · ${ran.turns} turns · ${ran.shots} shots · ${total} lines</p><div class="shots">${shots.join('')}</div>${blocks}</article>`
			);
		}
		sizes.push(`<tr><th>${modelName(job.result.config.model)}</th>${sizeCells.join('')}</tr>`);
		panels.push(`<div class="panel" data-model="${model}">${cards.join('')}</div>`);
	}
	const tabs = jobs
		.map((job, i) => `<button data-model="${slug(job.result.config.model)}"${i === 0 ? ' aria-pressed="true"' : ''}>${modelName(job.result.config.model)}</button>`)
		.join('');
	const head = frameworks.map(framework => `<th>${FRAMEWORK_NAMES[framework]}</th>`).join('');
	const intro = readFileSync(join(task.dir, 'DESIGN.md'), 'utf8').split('\n\n')[1] ?? '';
	return `<section id="${task.id}" data-model="${slug(jobs[0].result.config.model)}">
<h2>${task.id}</h2>
<p>${escape(intro).replaceAll(/`([^`]+)`/g, '<code>$1</code>')}</p>
<div class="references">${references.join('')}</div>
<h3>Code size</h3>
<p>Non-blank lines of the example's source files (what the agent added or changed in the starter).</p>
<table class="sizes"><tr><th></th>${head}</tr>${sizes.join('')}</table>
<h3>Examples</h3>
<div class="tabs">${tabs}</div>
${panels.join('\n')}
</section>`;
}

const STYLE = `
:root { color-scheme: light dark; --bg: #fff; --fg: #171717; --muted: #6b6b6b; --line: #e6e6e6; --plate: #f6f6f6; --hot: #e5484d;
	--c: #6b7280; --s: #0a7f4f; --k: #7c3aed; --n: #b45309; --t: #0369a1; }
@media (prefers-color-scheme: dark) { :root { --bg: #111; --fg: #ededed; --muted: #9a9a9a; --line: #2a2a2a; --plate: #1a1a1a;
	--c: #8b949e; --s: #7ee2a8; --k: #c4a7ff; --n: #f5b86c; --t: #7cc7ff; } }
* { box-sizing: border-box; }
body { margin: 0; padding: 32px 40px 80px; background: var(--bg); color: var(--fg); font: 14px/1.5 -apple-system, BlinkMacSystemFont, "Geist", sans-serif; }
h1 { font-size: 26px; margin: 0 0 4px; }
h2 { font-size: 22px; margin: 56px 0 8px; padding-top: 24px; border-top: 1px solid var(--line); }
h3 { font-size: 15px; margin: 28px 0 10px; }
h3 a { color: inherit; text-decoration: none; }
h4 { font-size: 15px; margin: 0 0 4px; }
small { color: var(--muted); font-weight: 400; }
p { max-width: 900px; }
.meta { color: var(--muted); margin: 0 0 24px; }
nav a { margin-right: 16px; color: var(--fg); }
table { border-collapse: collapse; }
th, td { border: 1px solid var(--line); padding: 8px 12px; text-align: left; vertical-align: top; }
td b { display: block; font-size: 16px; }
td small { display: block; font-size: 12px; }
.references, .shots { display: flex; flex-wrap: wrap; gap: 8px; margin: 12px 0; }
figure { margin: 0; }
figure img { display: block; border: 1px solid var(--line); border-radius: 6px; }
figcaption { font-size: 12px; color: var(--muted); }
.tabs { display: flex; gap: 6px; margin: 8px 0 16px; }
.tabs button { font: inherit; padding: 6px 12px; border: 1px solid var(--line); border-radius: 8px; background: none; color: var(--fg); cursor: pointer; }
.tabs button[aria-pressed="true"] { background: var(--plate); font-weight: 600; }
.panel { display: none; grid-template-columns: repeat(4, minmax(320px, 1fr)); gap: 16px; overflow-x: auto; }
section[data-model] .panel.on { display: grid; }
article { min-width: 0; border: 1px solid var(--line); border-radius: 10px; padding: 14px; }
.stats { font-size: 12px; color: var(--muted); margin: 0; }
.shots img { max-width: 100%; }
details { margin-top: 10px; }
summary { cursor: pointer; font: 12px ui-monospace, SFMono-Regular, Menlo, monospace; }
pre { margin: 6px 0 0; max-height: 560px; overflow: auto; background: var(--plate); border-radius: 6px; padding: 10px; font: 11.5px/1.45 ui-monospace, SFMono-Regular, Menlo, monospace; tab-size: 4; scrollbar-width: thin; }
.c { color: var(--c); } .s { color: var(--s); } .k { color: var(--k); } .n { color: var(--n); } .t { color: var(--t); }
`;

const SCRIPT = `
for (const section of document.querySelectorAll('section[data-model]')) {
	const show = model => {
		section.dataset.model = model;
		for (const panel of section.querySelectorAll('.panel')) panel.classList.toggle('on', panel.dataset.model === model);
		for (const button of section.querySelectorAll('.tabs button')) button.setAttribute('aria-pressed', String(button.dataset.model === model));
	};
	for (const button of section.querySelectorAll('.tabs button')) button.addEventListener('click', () => show(button.dataset.model));
	show(section.dataset.model);
}
`;

/** Writes results/index.html: the token tables, then each task's reference, code sizes and examples. */
async function writePage(jobs: readonly Job[], tasks: readonly Task[], frameworks: readonly Framework[], picked: Map<string, Example>): Promise<string> {
	const thumbs = new Thumbnails();
	try {
		const sections: string[] = [];
		for (const task of tasks) sections.push(await taskSection(jobs, task, frameworks, picked, thumbs));
		const { config } = jobs[0].result;
		const dates = jobs.map(job => job.result.startedAt.slice(0, 10)).toSorted();
		const page = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>ui-agent-bench</title>
<style>${STYLE}</style>
</head>
<body>
<h1>ui-agent-bench</h1>
<p class="meta">Tokens pi's coding agent spends building the same design in ${frameworks.map(framework => FRAMEWORK_NAMES[framework]).join(', ')}. ${config.runs} runs per cell, ${dates[0]}${dates.at(-1) === dates[0] ? '' : ` to ${dates.at(-1)}`}; judged by ${escape(config.judge)}; pi ${escape(config.pi)}, aiden ${escape(config.aiden)}.</p>
<nav>${tasks.map(task => `<a href="#${task.id}">${task.id}</a>`).join('')}</nav>
<h2 id="tokens">Tokens</h2>
<picture><source media="(prefers-color-scheme: dark)" srcset="charts/tokens-dark.svg"><img src="charts/tokens-light.svg" alt="Mean uncached tokens per build for each framework, task and model" width="960"></picture>
<p>Mean uncached tokens per session (uncached input + cache writes + output: each piece of context counted about once), tinted against the row's cheapest; below it, mean processed tokens (cache reads included), median turns and passing runs.</p>
${tokenTables(jobs, tasks, frameworks)}
${sections.join('\n')}
<script>${SCRIPT}</script>
</body>
</html>
`;
		const out = join(BENCH, 'results/index.html');
		writeFileSync(out, page);
		return out;
	} finally {
		thumbs.dispose();
	}
}

/**
 * Publishes `jobs` (one per model, in table order): refreshes examples/ with each cell's example
 * and writes the token charts and results/index.html. Returns the page's path.
 */
export async function publish(jobs: readonly Job[]): Promise<string> {
	const tasks = loadTasks().filter(task => jobs.some(job => job.result.config.tasks.includes(task.id)));
	const frameworks = [...new Set(jobs.flatMap(job => job.result.config.frameworks))];
	const picked = examples(jobs, tasks, frameworks);
	writeExamples(jobs, tasks, frameworks, picked);
	writeCharts(jobs, tasks, frameworks);
	return writePage(jobs, tasks, frameworks, picked);
}
