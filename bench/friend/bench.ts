// ui-agent-bench: how many tokens an LLM agent spends building a design (tasks/<task>/DESIGN.md)
// in AidenKit, Electron, GPUI and Rune. Each trial gives pi's coding agent (omp, run from a pi
// checkout) a fresh copy of a framework's hello-world starter and the design, lets it work until
// it stops, then shoots the result and has a judge model score it against the task's checklist.
// README.md explains the method; results go to results/<label>/{result.json,report.md}.
//
//   bun bench/friend/bench.ts --model PROVIDER/ID [--thinking LEVEL] [--runs N]
//        [--tasks chat,dashboard,motion] [--frameworks aiden,electron,gpui,rune] [--concurrency N]
//        [--timeout MIN] [--judge PROVIDER/ID] [--pass-score F] [--label NAME] [--pi DIR] [--cache DIR]
//   bun bench/friend/bench.ts setup [--tasks …] [--frameworks …] [--cache DIR]
//   bun bench/friend/bench.ts report results/<label>/result.json
//   bun bench/friend/bench.ts rejudge results/<label>/result.json [--judge …] [--pass-score F]
//   bun bench/friend/bench.ts publish results/<label>/result.json…   (examples/, results/index.html)
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { homedir, hostname } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';

import { type Config, render, type Result, summarize, uncachedTokens } from './report.ts';
import { BENCH, Cache, FRAMEWORKS, type Framework, loadTasks, ROOT, run, setup, type Task } from './setup.ts';
import { type Job, publish } from './site.ts';
import { judge, OMP_CONFIG, passes, runTrial, type TrialConfig } from './trial.ts';

const DEFAULT_JUDGE = 'anthropic/claude-opus-5-5';
const DEFAULT_CACHE = join(homedir(), '.cache/ui-agent-bench');
const DEFAULT_PI = join(ROOT, '../pi');

function log(line: string): void {
	process.stderr.write(`${line}\n`);
}

function positive(raw: string | undefined, flag: string, fallback: number): number {
	if (raw === undefined) return fallback;
	const value = Number(raw);
	if (!(value > 0)) throw new Error(`${flag} must be a positive number, got ${raw}`);
	return value;
}

function share(raw: string | undefined, fallback: number): number {
	if (raw === undefined) return fallback;
	const value = Number(raw);
	if (!(value > 0 && value <= 1)) throw new Error(`--pass-score must be in (0, 1], got ${raw}`);
	return value;
}

/** The items of a comma list `raw` among `known` (all of them when `raw` is absent). */
function pickList<T>(raw: string | undefined, known: readonly T[], name: (item: T) => string, what: string): T[] {
	if (raw === undefined) return [...known];
	return raw.split(',').map(wanted => {
		const item = known.find(candidate => name(candidate) === wanted.trim());
		if (item === undefined) throw new Error(`unknown ${what} ${wanted}; known: ${known.map(name).join(', ')}`);
		return item;
	});
}

async function commit(dir: string): Promise<string> {
	const head = (await run(['git', 'rev-parse', '--short', 'HEAD'], dir)).trim();
	const dirty = (await run(['git', 'status', '--porcelain', '--untracked-files=no'], dir)).trim() !== '';
	return dirty ? `${head}+dirty` : head;
}

function save(path: string, result: Result): void {
	summarize(result);
	writeFileSync(path, `${JSON.stringify(result, null, '\t')}\n`);
	writeFileSync(join(dirname(path), 'report.md'), render(result));
}

/** The trial settings of `config`, whose results live in `jobDir`. */
function trialConfig(cache: Cache, jobDir: string, config: Config, pi: string): TrialConfig {
	return {
		cache,
		pi,
		overlay: join(jobDir, 'omp-config.yml'),
		model: config.model,
		thinking: config.thinking,
		judge: config.judge,
		passScore: config.passScore,
		timeoutMs: config.timeoutMin * 60_000,
		jobDir,
		references: join(jobDir, 'reference'),
		workspaces: new Set(),
	};
}

async function runBench(argv: string[]): Promise<void> {
	const { values } = parseArgs({
		args: argv,
		options: {
			model: { type: 'string', short: 'm' },
			thinking: { type: 'string' },
			tasks: { type: 'string' },
			frameworks: { type: 'string' },
			runs: { type: 'string' },
			concurrency: { type: 'string' },
			timeout: { type: 'string' },
			judge: { type: 'string' },
			'pass-score': { type: 'string' },
			label: { type: 'string' },
			pi: { type: 'string' },
			cache: { type: 'string' },
		},
		strict: true,
	});
	const model = values.model;
	if (!model) throw new Error('--model PROVIDER/ID is required');
	const cache = new Cache(resolve(values.cache ?? DEFAULT_CACHE));
	const pi = resolve(values.pi ?? DEFAULT_PI);
	const tasks = pickList(values.tasks, loadTasks(), task => task.id, 'task');
	const frameworks = pickList(values.frameworks, FRAMEWORKS, framework => framework, 'framework');
	const runs = positive(values.runs, '--runs', 5);
	const concurrency = positive(values.concurrency, '--concurrency', 1);
	const label =
		values.label ??
		`${new Date().toISOString().slice(0, 10)}-${model.replace(/[^\w.]+/g, '-')}${values.thinking ? `-${values.thinking}` : ''}`;
	const jobDir = join(BENCH, 'results', label);
	for (const sub of ['traces', 'shots', 'work']) mkdirSync(join(jobDir, sub), { recursive: true });

	const config: Config = {
		label,
		model,
		thinking: values.thinking ?? null,
		judge: values.judge ?? DEFAULT_JUDGE,
		passScore: share(values['pass-score'], 0.9),
		tasks: tasks.map(task => task.id),
		frameworks,
		runs,
		concurrency,
		timeoutMin: positive(values.timeout, '--timeout', 60),
		pi: await commit(pi),
		aiden: await commit(ROOT),
		host: hostname().replace(/\.local$/, ''),
	};
	const trial = trialConfig(cache, jobDir, config, pi);
	writeFileSync(trial.overlay, OMP_CONFIG);
	log(`ui-agent-bench ${label}: ${model}, ${config.tasks.join(', ')} × ${frameworks.join(', ')} × ${runs}, concurrency ${concurrency}`);
	await setup(cache, frameworks, tasks, trial.references, line => log(`setup: ${line}`));

	const resultPath = join(jobDir, 'result.json');
	const result: Result = {
		config,
		startedAt: new Date().toISOString(),
		finishedAt: null,
		total: tasks.length * frameworks.length * runs,
		summary: {},
		runs: [],
	};
	save(resultPath, result);
	// Frameworks take turns, the first rotating every attempt, so drift over a long run (provider
	// load, cache warmth) spreads across all of them.
	const queue: Array<{ task: Task; framework: Framework; attempt: number }> = [];
	for (let attempt = 1; attempt <= runs; attempt++) {
		for (const task of tasks) {
			for (let i = 0; i < frameworks.length; i++) {
				queue.push({ task, framework: frameworks[(i + attempt - 1) % frameworks.length], attempt });
			}
		}
	}
	const worker = async (): Promise<void> => {
		for (let job = queue.shift(); job; job = queue.shift()) {
			const id = `${job.task.id}-${job.framework}-${job.attempt}`;
			log(`${id}: started`);
			const done = await runTrial(trial, job.task, job.framework, job.attempt);
			result.runs.push(done);
			save(resultPath, result);
			const why = done.error ?? [...done.failures, done.judgeError].filter(Boolean).join('; ');
			log(
				`${done.pass ? '✓' : '✗'} ${id}: ${(uncachedTokens(done) / 1000).toFixed(0)}k uncached tokens (${(done.totalTokens / 1000).toFixed(0)}k processed), ${done.turns} turns, ${done.shots} shots, ${(done.wallMs / 60_000).toFixed(1)} min, checklist ${done.score === null ? '—' : `${(done.score * 100).toFixed(0)}%`}${why ? `  ${why}` : ''}`
			);
		}
	};
	await Promise.all(Array.from({ length: Math.min(concurrency, queue.length) }, worker));
	result.finishedAt = new Date().toISOString();
	save(resultPath, result);
	log(`report: ${join(jobDir, 'report.md')}`);
}

async function setupOnly(argv: string[]): Promise<void> {
	const { values } = parseArgs({
		args: argv,
		options: { tasks: { type: 'string' }, frameworks: { type: 'string' }, cache: { type: 'string' } },
		strict: true,
	});
	const cache = new Cache(resolve(values.cache ?? DEFAULT_CACHE));
	await setup(
		cache,
		pickList(values.frameworks, FRAMEWORKS, framework => framework, 'framework'),
		pickList(values.tasks, loadTasks(), task => task.id, 'task'),
		cache.references,
		log
	);
	log(`references: ${cache.references}`);
}

/** Re-scores every recorded set of final shots with the current checklists, optionally with another judge or threshold. */
async function rejudge(argv: string[]): Promise<void> {
	const { values, positionals } = parseArgs({
		args: argv,
		options: {
			judge: { type: 'string' },
			'pass-score': { type: 'string' },
			pi: { type: 'string' },
			cache: { type: 'string' },
		},
		allowPositionals: true,
		strict: true,
	});
	if (positionals.length !== 1) throw new Error('usage: rejudge results/<label>/result.json');
	const path = resolve(positionals[0]);
	const result: Result = JSON.parse(readFileSync(path, 'utf8'));
	result.config.judge = values.judge ?? result.config.judge;
	result.config.passScore = share(values['pass-score'], result.config.passScore);
	const cache = new Cache(resolve(values.cache ?? DEFAULT_CACHE));
	const trial = trialConfig(cache, dirname(path), result.config, resolve(values.pi ?? DEFAULT_PI));
	const tasks = new Map(loadTasks().map(task => [task.id, task]));
	await Promise.all(
		result.runs.map(async recorded => {
			const task = tasks.get(recorded.task);
			if (recorded.finalShots === null || task === undefined) return;
			try {
				const verdict = await judge(
					trial,
					task,
					recorded.finalShots.map(shot => join(trial.jobDir, shot))
				);
				recorded.score = verdict.score;
				recorded.missed = verdict.missed;
				recorded.judgeError = null;
			} catch (err) {
				recorded.score = null;
				recorded.missed = [];
				recorded.judgeError = err instanceof Error ? err.message : String(err);
			}
			recorded.pass = passes(recorded, result.config.passScore);
			log(
				`${recorded.task}-${recorded.framework}-${recorded.attempt}: ${recorded.score === null ? recorded.judgeError : `${(recorded.score * 100).toFixed(0)}%`}`
			);
		})
	);
	save(path, result);
}

async function main(argv: string[]): Promise<void> {
	switch (argv[0]) {
		case 'setup':
			return setupOnly(argv.slice(1));
		case 'report': {
			const path = resolve(argv[1] ?? '');
			const result: Result = JSON.parse(readFileSync(path, 'utf8'));
			save(path, result);
			process.stdout.write(render(result));
			return;
		}
		case 'rejudge':
			return rejudge(argv.slice(1));
		case 'publish': {
			if (argv.length < 2) throw new Error('usage: publish results/<label>/result.json…');
			const jobs = argv.slice(1).map((path): Job => {
				const result: Result = JSON.parse(readFileSync(path, 'utf8'));
				return { result, dir: dirname(resolve(path)) };
			});
			log(`page: ${await publish(jobs)}`);
			return;
		}
		default:
			return runBench(argv);
	}
}

main(process.argv.slice(2)).catch(err => {
	log(err instanceof Error ? (err.stack ?? err.message) : String(err));
	process.exit(1);
});
