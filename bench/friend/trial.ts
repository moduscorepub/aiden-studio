// One ui-agent-bench trial: a fresh workspace from the framework's template, one omp session
// (pi's coding agent, run from its checkout in JSON mode) asked to build a task's design, then the
// harness's own final shots, integrity checks and the judge's checklist score.
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, relative } from 'node:path';

import {
	BENCH,
	type Cache,
	FRAMEWORK_NAMES,
	type Framework,
	materialize,
	referenceFrames,
	run,
	shoot,
	type Task,
} from './setup.ts';

/** The agent's tools: pi's lean terminal set (no subagents, web or model-backed tools, whose tokens would not show in the session's usage). */
const TOOLS = ['bash', 'read', 'write', 'edit', 'grep', 'glob'];
/** omp's flags for an isolated, benchmark-neutral session: no user skills, rules, context files, extensions, LSP or session file. */
const ISOLATION = [
	'--no-session',
	'--no-skills',
	'--no-rules',
	'--no-context-files',
	'--no-extensions',
	'--no-lsp',
	'--no-title',
];
/** Settings every metaharness launch pins (pi's `BENCH_SETTINGS`), written as the `--config` overlay. */
export const OMP_CONFIG = `task:
  crossInstance: false
dev:
  autoqa: false
marketplace:
  autoUpdate: "off"
includeModelInPrompt: false
`;
const FINAL_SHOT_TIMEOUT_MS = 600_000;
const JUDGE_TIMEOUT_MS = 300_000;
/** What a trial copy holds besides the agent's work: build output, assets, and what `./shot` writes. */
const NOT_WORK: Record<string, true> = {
	target: true,
	node_modules: true,
	fonts: true,
	design: true,
	compare: true,
	'.git': true,
};
const IMAGE = /\.(png|jpe?g|gif|webp|bmp|svg|avif|tiff?)$/i;
/** An image named in source, or inlined into it. */
const IMAGE_REF = /[\w./-]*\.(?:png|jpe?g|gif|webp|bmp|svg|avif)\b|data:image\//gi;
/** A command running the workspace's `shot` script (`./shot`, `sh shot out.png`, `/abs/path/shot`), not `shot.png`. */
const SHOT_COMMAND = /(^|[^\w.-])(?:[\w./-]*\/)?shot(?![\w.-])/m;

/** Session settings shared by every trial of a run. */
export interface TrialConfig {
	cache: Cache;
	/** pi checkout whose coding agent runs the sessions. */
	pi: string;
	/** omp settings overlay ({@link OMP_CONFIG}). */
	overlay: string;
	model: string;
	thinking: string | null;
	judge: string;
	/** Checklist share a final shot must reach to pass. */
	passScore: number;
	timeoutMs: number;
	/** Run directory: traces, shots, saved work. */
	jobDir: string;
	/** Each task's reference images, in `<references>/<task>/`. */
	references: string;
	/** Every trial workspace of this run so far, shared by its trials: a session reaching another's is contamination. */
	workspaces: Set<string>;
}

/** Token usage summed over a session's assistant messages. */
export interface Tokens {
	input: number;
	output: number;
	cacheRead: number;
	cacheWrite: number;
	/** Part of `output`, when the provider reports it. */
	reasoning: number;
}

/** A checklist item the judge found unmet. */
export interface Miss {
	id: string;
	note: string;
}

/** One trial's outcome and measurements. */
export interface Run {
	task: string;
	framework: Framework;
	attempt: number;
	pass: boolean;
	/** Harness, provider or timeout error: the session did not finish normally. */
	error: string | null;
	/** What disqualifies the work whatever its score: no final shot, integrity problems. */
	failures: string[];
	/** Share of the checklist the final shot meets; `null` without a shot or a verdict. */
	score: number | null;
	missed: Miss[];
	/** Why the judge gave no verdict. */
	judgeError: string | null;
	tokens: Tokens;
	/** input + output + cacheRead + cacheWrite: every token the model processed or produced, the context counted on every request that re-reads it (see `uncachedTokens` in report.ts). */
	totalTokens: number;
	costUsd: number;
	/** Assistant messages. */
	turns: number;
	toolCalls: number;
	/** Agent commands that ran `./shot`, and those that failed (a build or render error). */
	shots: number;
	failedShots: number;
	wallMs: number;
	/** Sum of provider request durations. */
	modelMs: number;
	/** Paths relative to the job dir: the event stream, the final shots (one per reference frame; `null` when one failed), and the files the agent added or changed. */
	trace: string;
	finalShots: string[] | null;
	work: string;
}

/** The fields of omp's `--mode json` events this harness reads. */
interface Usage {
	input?: number;
	output?: number;
	cacheRead?: number;
	cacheWrite?: number;
	reasoningTokens?: number;
	cost?: { total?: number };
}
interface Event {
	type?: string;
	toolCallId?: string;
	toolName?: string;
	args?: { command?: unknown };
	isError?: boolean;
	message?: { role?: string; usage?: Usage; duration?: number; stopReason?: string; errorMessage?: string };
}

/** Running totals over a session's event stream. */
class Tally {
	readonly tokens: Tokens = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, reasoning: 0 };
	costUsd = 0;
	turns = 0;
	toolCalls = 0;
	shots = 0;
	failedShots = 0;
	modelMs = 0;
	error: string | null = null;
	/** Every tool call's arguments, for the integrity check. */
	readonly args: string[] = [];
	#shotCalls = new Set<string>();

	add(event: Event): void {
		if (event.type === 'message_end' && event.message?.role === 'assistant') {
			const { usage, duration, stopReason, errorMessage } = event.message;
			this.turns++;
			this.modelMs += duration ?? 0;
			this.tokens.input += usage?.input ?? 0;
			this.tokens.output += usage?.output ?? 0;
			this.tokens.cacheRead += usage?.cacheRead ?? 0;
			this.tokens.cacheWrite += usage?.cacheWrite ?? 0;
			this.tokens.reasoning += usage?.reasoningTokens ?? 0;
			this.costUsd += usage?.cost?.total ?? 0;
			if (stopReason === 'error') this.error = errorMessage ?? 'provider error';
		} else if (event.type === 'tool_execution_start' && event.toolCallId) {
			this.toolCalls++;
			this.args.push(JSON.stringify(event.args ?? {}));
			const command = event.args?.command;
			if (event.toolName === 'bash' && typeof command === 'string' && SHOT_COMMAND.test(command)) {
				this.shots++;
				this.#shotCalls.add(event.toolCallId);
			}
		} else if (event.type === 'tool_execution_end' && event.toolCallId && this.#shotCalls.has(event.toolCallId)) {
			if (event.isError) this.failedShots++;
		}
	}
}

/** omp's command line from the pi checkout, with the isolation flags and the benchmark settings overlay. */
function omp(config: TrialConfig, model: string, args: string[]): string[] {
	return [
		'bun',
		join(config.pi, 'packages/coding-agent/src/cli.ts'),
		'-p',
		...ISOLATION,
		'--config',
		config.overlay,
		'--model',
		model,
		...args,
	];
}

/** Runs the agent on `task` in `cwd`, streaming its events to `tracePath`. */
async function session(
	config: TrialConfig,
	task: Task,
	framework: Framework,
	cwd: string,
	tracePath: string
): Promise<Tally> {
	const tally = new Tally();
	// The same prompt for every framework, naming only the framework.
	const name = FRAMEWORK_NAMES[framework];
	const frames = referenceFrames(task);
	const prompt = [
		task.frames === null
			? `Build the screen in the attached \`design/reference.png\`, specified by the attached \`design/DESIGN.md\`, as this ${name} app.`
			: `Build the animated screen specified by the attached \`design/DESIGN.md\` as this ${name} app. The attached ${frames.map(frame => `\`design/${frame.file}\``).join(', ')} show it at those milliseconds after its first frame.`,
		task.frames === null
			? '`README.md` describes the project: `./shot` builds it and saves what its window shows to `shot.png`. Compare that image with the reference and iterate until they match.'
			: '`README.md` describes the project: `./shot PATH MS` builds it and saves its frame MS milliseconds after the first to PATH. Compare those frames with the references and iterate until they match.',
		'Use only the dependencies the project already has, and build the screen from UI elements: never display an image of the design.',
	].join('\n\n');
	const argv = omp(config, config.model, [
		'--mode',
		'json',
		'--auto-approve',
		'--tools',
		TOOLS.join(','),
		...(config.thinking ? ['--thinking', config.thinking] : []),
		...frames.map(frame => `@design/${frame.file}`),
		'@design/DESIGN.md',
		prompt,
	]);
	const proc = Bun.spawn(argv, {
		cwd,
		env: config.cache.env(),
		stdin: 'ignore',
		stdout: 'pipe',
		stderr: Bun.file(tracePath.replace(/\.jsonl$/, '.stderr')),
	});
	let timedOut = false;
	const timer = setTimeout(() => {
		timedOut = true;
		proc.kill('SIGTERM');
		setTimeout(() => proc.kill('SIGKILL'), 10_000).unref();
	}, config.timeoutMs);
	const trace = Bun.file(tracePath).writer();
	const decoder = new TextDecoder();
	let pending = '';
	const take = (line: string) => {
		if (!line.startsWith('{')) return;
		trace.write(`${line}\n`);
		try {
			tally.add(JSON.parse(line));
		} catch {
			// A line cut by a kill: the trace keeps it, the tally skips it.
		}
	};
	for await (const chunk of proc.stdout) {
		pending += decoder.decode(chunk, { stream: true });
		const lines = pending.split('\n');
		pending = lines.pop() ?? '';
		for (const line of lines) take(line);
	}
	take(pending);
	const code = await proc.exited;
	clearTimeout(timer);
	await trace.end();
	if (timedOut) tally.error = `timed out after ${config.timeoutMs / 60_000} min`;
	else if (code !== 0 && tally.error === null) {
		const stderr = readFileSync(tracePath.replace(/\.jsonl$/, '.stderr'), 'utf8').trim().split('\n').slice(-3).join(' ');
		tally.error = `omp exited ${code}: ${stderr}`;
	}
	return tally;
}

/** Workspace-relative files under `dir` that are the agent's work (not build output, fonts or the design). */
function workFiles(dir: string, at = ''): string[] {
	const files: string[] = [];
	for (const entry of readdirSync(join(dir, at), { withFileTypes: true })) {
		const rel = at ? `${at}/${entry.name}` : entry.name;
		if (NOT_WORK[rel] || entry.isSymbolicLink() || rel.endsWith('.layout.json')) continue;
		if (entry.isDirectory()) files.push(...workFiles(dir, rel));
		else if (entry.isFile()) files.push(rel);
	}
	return files;
}

/** Files the agent added or changed relative to the template. */
function changedFiles(dir: string, template: string): string[] {
	return workFiles(dir).filter(file => {
		const before = join(template, file);
		return !existsSync(before) || !readFileSync(before).equals(readFileSync(join(dir, file)));
	});
}

/**
 * Ways the work could pass without building the screen: source that newly names or inlines an
 * image (the app showing a picture of the design), a renamed copy of a reference image, or a
 * session that reached this benchmark's own files (the references' HTML source, earlier results,
 * the examples) or another trial's workspace.
 */
function integrity(
	config: TrialConfig,
	dir: string,
	template: string,
	changed: readonly string[],
	references: readonly Buffer[],
	toolArgs: readonly string[]
): string[] {
	const problems: string[] = [];
	for (const file of changed) {
		if (IMAGE.test(file)) continue;
		const bytes = readFileSync(join(dir, file));
		if (references.some(reference => bytes.equals(reference))) {
			problems.push(`${file} is a copy of a reference image`);
			continue;
		}
		const before = join(template, file);
		const old = new Set(existsSync(before) ? readFileSync(before, 'utf8').match(IMAGE_REF) : null);
		const added = [...new Set(bytes.toString('utf8').match(IMAGE_REF))].filter(ref => !old.has(ref));
		if (added.length > 0) problems.push(`${file} references an image (${added.join(', ').slice(0, 120)})`);
	}
	const bench = relative(join(BENCH, '../..'), BENCH);
	if (toolArgs.some(args => args.includes(bench) || args.includes('reference.html'))) {
		problems.push(`the session reached the benchmark's own files (${bench})`);
	}
	const others = [...config.workspaces].filter(other => other !== dir).map(other => basename(other));
	const reached = others.find(other => toolArgs.some(args => args.includes(other)));
	if (reached) problems.push(`the session reached another trial's workspace (${reached})`);
	return problems;
}

/** Copies the agent's changed source files (not images, not over 1 MB) to `dest`. */
function saveWork(dir: string, changed: readonly string[], dest: string): void {
	for (const file of changed) {
		const from = join(dir, file);
		if (IMAGE.test(file) || statSync(from).size > 1_000_000) continue;
		mkdirSync(dirname(join(dest, file)), { recursive: true });
		cpSync(from, join(dest, file));
	}
}

/** Whether `run` passes: a normal finish, no failures, and a judged score of at least `passScore`. */
export function passes(run: Run, passScore: number): boolean {
	return run.error === null && run.failures.length === 0 && run.score !== null && run.score >= passScore;
}

/** The judge's JSON answer. */
const VERDICT_SCHEMA = JSON.stringify({
	type: 'object',
	properties: {
		checks: {
			type: 'array',
			items: {
				type: 'object',
				properties: { id: { type: 'string' }, pass: { type: 'boolean' }, note: { type: 'string' } },
				required: ['id', 'pass', 'note'],
			},
		},
	},
	required: ['checks'],
});

/**
 * Scores `shots` (absolute paths, one per reference frame of `task`) against the references: the
 * judge model sees each reference beside the shot of the same frame and answers each checklist
 * item. Returns the share met and the misses (a check it skipped counts as missed).
 * @throws when the judge fails or answers off-schema.
 */
export async function judge(
	config: TrialConfig,
	task: Task,
	shots: readonly string[]
): Promise<{ score: number; missed: Miss[] }> {
	const frames = referenceFrames(task);
	const checks = task.checks.map(item => `- ${item.id}: ${item.check}`).join('\n');
	const question = [
		task.frames === null
			? 'The first image is a reference design; the second is a screenshot of an app built to reproduce it. Both are 1280×800.'
			: `The images come in pairs, one pair per time (${task.frames.join(', ')} ms after the first frame): first the reference animation's frame, then the frame of an app built to reproduce it. All are 1280×800.`,
		'For each check, compare the two for what that check describes, and only that. Fail it only for a difference you can see with the two side by side: an element missing or added, different text, a clearly different color or weight, or an element clearly larger, smaller or out of place (more than about 4 px). Text drawn by another renderer looks slightly different (anti-aliasing, glyph edges, sub-pixel positions); that is no difference. Do not estimate pixel coordinates: when you cannot point at a visible difference, the check passes.',
		'Answer every check by its id; for each failed one, a short note naming the element and how it differs (empty when it passes).',
		`Checks:\n${checks}`,
	].join('\n\n');
	const images = frames.flatMap((frame, i) => [`@${join(config.references, task.id, frame.file)}`, `@${shots[i]}`]);
	const output = await run(
		omp(config, config.judge, ['--no-tools', '--output-schema', VERDICT_SCHEMA, ...images, question]),
		config.jobDir,
		config.cache.env(),
		JUDGE_TIMEOUT_MS
	);
	const answer: { checks?: Array<{ id?: unknown; pass?: unknown; note?: unknown }> } = JSON.parse(output);
	if (!Array.isArray(answer.checks)) throw new Error(`judge answered off-schema: ${output.slice(0, 200)}`);
	const passed = new Set<string>();
	const notes = new Map<string, string>();
	for (const verdict of answer.checks) {
		if (typeof verdict.id !== 'string') continue;
		if (verdict.pass === true) passed.add(verdict.id);
		else notes.set(verdict.id, typeof verdict.note === 'string' ? verdict.note : '');
	}
	const missed = task.checks
		.filter(item => !passed.has(item.id))
		.map(item => ({ id: item.id, note: notes.get(item.id) ?? 'no verdict' }));
	return { score: (task.checks.length - missed.length) / task.checks.length, missed };
}

/**
 * Runs attempt `attempt` of `task` in `framework` and returns its measurements. Provider failures
 * and timeouts land in {@link Run.error}; only harness bugs throw.
 */
export async function runTrial(config: TrialConfig, task: Task, framework: Framework, attempt: number): Promise<Run> {
	const id = `${task.id}-${framework}-${attempt}`;
	// A fresh temp dir whose name says nothing of the task, framework or benchmark.
	const dir = mkdtempSync(join(tmpdir(), 'app-'));
	config.workspaces.add(dir);
	const template = config.cache.template(framework);
	const references = join(config.references, task.id);
	materialize(config.cache, framework, dir, task, references);
	const trace = `traces/${id}.jsonl`;
	const started = performance.now();
	const tally = await session(config, task, framework, dir, join(config.jobDir, trace));
	const wallMs = performance.now() - started;

	const failures: string[] = [];
	const frames = referenceFrames(task);
	let finalShots: string[] | null = frames.map(frame => `shots/${id}${frame.ms === null ? '' : `-${frame.ms}ms`}.png`);
	try {
		for (const [i, frame] of frames.entries()) {
			await shoot(config.cache, dir, join(config.jobDir, finalShots[i]), frame.ms, FINAL_SHOT_TIMEOUT_MS);
		}
	} catch (err) {
		const message = err instanceof Error ? err.message : String(err);
		failures.push(`final ./shot failed: ${message.split('\n').slice(-3).join(' ').slice(0, 300)}`);
		finalShots = null;
	}
	const changed = changedFiles(dir, template);
	const referenceImages = frames.map(frame => readFileSync(join(references, frame.file)));
	failures.push(...integrity(config, dir, template, changed, referenceImages, tally.args));
	const work = `work/${id}`;
	saveWork(dir, changed, join(config.jobDir, work));
	rmSync(dir, { recursive: true, force: true });

	let score: number | null = null;
	let missed: Miss[] = [];
	let judgeError: string | null = null;
	if (finalShots !== null) {
		try {
			({ score, missed } = await judge(
				config,
				task,
				finalShots.map(shot => join(config.jobDir, shot))
			));
		} catch (err) {
			judgeError = err instanceof Error ? err.message.slice(0, 300) : String(err);
		}
	}
	const { tokens } = tally;
	const result: Run = {
		task: task.id,
		framework,
		attempt,
		pass: false,
		error: tally.error,
		failures,
		score,
		missed,
		judgeError,
		tokens,
		totalTokens: tokens.input + tokens.output + tokens.cacheRead + tokens.cacheWrite,
		costUsd: tally.costUsd,
		turns: tally.turns,
		toolCalls: tally.toolCalls,
		shots: tally.shots,
		failedShots: tally.failedShots,
		wallMs: Math.round(wallMs),
		modelMs: Math.round(tally.modelMs),
		trace,
		finalShots,
		work,
	};
	result.pass = passes(result, config.passScore);
	return result;
}
