// ui-agent-bench's `result.json` and the Markdown report over it: per task and framework, how
// many runs passed and how many tokens a build took, then each run.
import { FRAMEWORK_NAMES, type Framework } from './setup.ts';
import type { Run } from './trial.ts';

/** Launch settings shared by every run of one invocation. */
export interface Config {
	label: string;
	model: string;
	thinking: string | null;
	judge: string;
	passScore: number;
	tasks: string[];
	frameworks: Framework[];
	runs: number;
	concurrency: number;
	timeoutMin: number;
	/** Commits the run measured: pi's agent and this checkout's frameworks. */
	pi: string;
	aiden: string;
	host: string;
}

/** Aggregates of one task's runs in one framework. Means and medians cover runs that finished (no error). */
export interface Summary {
	runs: number;
	passes: number;
	errors: number;
	/** {@link uncachedTokens} per run. */
	meanUncached: number | null;
	medianUncached: number | null;
	/** Mean over passing runs only: what a successful build costs. */
	meanUncachedPassing: number | null;
	/** {@link Run.totalTokens} per run: every request's whole context, cache reads included. */
	meanProcessed: number | null;
	meanInput: number | null;
	meanCacheRead: number | null;
	meanCacheWrite: number | null;
	meanOutput: number | null;
	meanReasoning: number | null;
	meanCostUsd: number | null;
	medianTurns: number | null;
	medianToolCalls: number | null;
	meanShots: number | null;
	meanFailedShots: number | null;
	medianWallMin: number | null;
	meanScore: number | null;
}

/** `result.json`: rewritten after every finished run. */
export interface Result {
	config: Config;
	startedAt: string;
	finishedAt: string | null;
	/** Planned runs: tasks × frameworks × runs. */
	total: number;
	/** Task → framework → aggregates. */
	summary: Record<string, Partial<Record<Framework, Summary>>>;
	runs: Run[];
}

function mean(values: readonly number[]): number | null {
	return values.length === 0 ? null : values.reduce((total, value) => total + value, 0) / values.length;
}

/**
 * Tokens a run added: uncached input, cache writes and output. Each piece of context counts about
 * once (when it is first sent), where {@link Run.totalTokens} counts it again on every request
 * that re-reads it from the cache. A cache miss counts its context again.
 */
export function uncachedTokens(run: Run): number {
	return run.tokens.input + run.tokens.cacheWrite + run.tokens.output;
}

function median(values: readonly number[]): number | null {
	if (values.length === 0) return null;
	const sorted = values.toSorted((a, b) => a - b);
	const mid = sorted.length >> 1;
	return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

function summary(runs: readonly Run[]): Summary {
	const done = runs.filter(run => run.error === null);
	const pick = (field: (run: Run) => number) => done.map(field);
	return {
		runs: runs.length,
		passes: runs.filter(run => run.pass).length,
		errors: runs.length - done.length,
		meanUncached: mean(pick(uncachedTokens)),
		medianUncached: median(pick(uncachedTokens)),
		meanUncachedPassing: mean(done.filter(run => run.pass).map(uncachedTokens)),
		meanProcessed: mean(pick(run => run.totalTokens)),
		meanInput: mean(pick(run => run.tokens.input)),
		meanCacheRead: mean(pick(run => run.tokens.cacheRead)),
		meanCacheWrite: mean(pick(run => run.tokens.cacheWrite)),
		meanOutput: mean(pick(run => run.tokens.output)),
		meanReasoning: mean(pick(run => run.tokens.reasoning)),
		meanCostUsd: mean(pick(run => run.costUsd)),
		medianTurns: median(pick(run => run.turns)),
		medianToolCalls: median(pick(run => run.toolCalls)),
		meanShots: mean(pick(run => run.shots)),
		meanFailedShots: mean(pick(run => run.failedShots)),
		medianWallMin: median(pick(run => run.wallMs / 60_000)),
		meanScore: mean(done.flatMap(run => (run.score === null ? [] : [run.score]))),
	};
}

/** Recomputes {@link Result.summary} from its runs. */
export function summarize(result: Result): void {
	result.summary = {};
	for (const task of result.config.tasks) {
		const byFramework: Partial<Record<Framework, Summary>> = {};
		for (const framework of result.config.frameworks) {
			const runs = result.runs.filter(run => run.task === task && run.framework === framework);
			if (runs.length > 0) byFramework[framework] = summary(runs);
		}
		result.summary[task] = byFramework;
	}
}

/** Tokens as `812`, `412k` or `1.28M`. */
export function tok(value: number | null): string {
	if (value === null) return '—';
	if (value < 1e3) return value.toFixed(0);
	return value < 1e6 ? `${(value / 1e3).toFixed(0)}k` : `${(value / 1e6).toFixed(2)}M`;
}

function num(value: number | null, digits = 0): string {
	return value === null ? '—' : value.toFixed(digits);
}

function pct(value: number | null): string {
	return value === null ? '—' : `${(value * 100).toFixed(0)}%`;
}

/** Why a run did not pass, in one cell. */
function why(run: Run, passScore: number): string {
	if (run.error !== null) return `error: ${run.error}`;
	const reasons = [...run.failures];
	if (run.judgeError !== null) reasons.push(`judge failed: ${run.judgeError}`);
	else if (run.score !== null && run.score < passScore) {
		reasons.push(`missed ${run.missed.map(miss => miss.id).join(', ')}`);
	}
	return reasons.join('; ').replaceAll('|', '\\|').replaceAll('\n', ' ');
}

/** One task's tables: outcome and tokens, then where the tokens went, then the checks its runs missed. */
function renderTask(result: Result, task: string): string[] {
	const { config } = result;
	const summaries = config.frameworks.flatMap(framework => {
		const s = result.summary[task]?.[framework];
		return s ? [{ framework, s }] : [];
	});
	const lines = [
		`## ${task}`,
		'',
		'| Framework | Pass | Uncached tokens, mean | Uncached, median | Uncached, mean of passing | Processed tokens, mean | Cost | Checklist |',
		'| --- | --- | --- | --- | --- | --- | --- | --- |',
	];
	for (const { framework, s } of summaries) {
		const errors = s.errors > 0 ? ` (${s.errors} errored)` : '';
		lines.push(
			`| ${FRAMEWORK_NAMES[framework]} | ${s.passes}/${s.runs}${errors} | ${tok(s.meanUncached)} | ${tok(s.medianUncached)} | ${tok(s.meanUncachedPassing)} | ${tok(s.meanProcessed)} | ${s.meanCostUsd === null ? '—' : `$${s.meanCostUsd.toFixed(2)}`} | ${pct(s.meanScore)} |`
		);
	}
	lines.push(
		'',
		'| Framework | Uncached input | Cache reads | Cache writes | Output | of which reasoning | Turns | Tool calls | Shots (failed) | Wall min |',
		'| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |'
	);
	for (const { framework, s } of summaries) {
		lines.push(
			`| ${FRAMEWORK_NAMES[framework]} | ${tok(s.meanInput)} | ${tok(s.meanCacheRead)} | ${tok(s.meanCacheWrite)} | ${tok(s.meanOutput)} | ${tok(s.meanReasoning)} | ${num(s.medianTurns)} | ${num(s.medianToolCalls)} | ${num(s.meanShots, 1)} (${num(s.meanFailedShots, 1)}) | ${num(s.medianWallMin, 1)} |`
		);
	}
	const misses: string[] = [];
	for (const { framework } of summaries) {
		const counts = new Map<string, number>();
		for (const run of result.runs) {
			if (run.task !== task || run.framework !== framework) continue;
			for (const miss of run.missed) counts.set(miss.id, (counts.get(miss.id) ?? 0) + 1);
		}
		if (counts.size === 0) continue;
		const ranked = [...counts].toSorted((a, b) => b[1] - a[1]).map(([id, count]) => `${id} ×${count}`);
		misses.push(`- ${FRAMEWORK_NAMES[framework]}: ${ranked.join(', ')}`);
	}
	if (misses.length > 0) lines.push('', 'Checklist misses:', '', ...misses);
	return lines;
}

/** The Markdown report. */
export function render(result: Result): string {
	const { config } = result;
	const lines = [
		`# ui-agent-bench: ${config.label}`,
		'',
		`Agent \`${config.model}\` (thinking ${config.thinking ?? 'default'}) · judge \`${config.judge}\`, pass at ≥ ${pct(config.passScore)} of the checklist · ${result.runs.length}/${result.total} runs · pi \`${config.pi}\` · aiden \`${config.aiden}\` · ${config.host} · ${result.startedAt.slice(0, 10)}`,
		'',
		'*Uncached tokens* are uncached input + cache writes + output over a session’s model requests: each piece of context counts about once, when it is first sent. *Processed tokens* add the cache reads: the whole context, re-read on every request. Means and medians cover runs that finished; *mean of passing* covers the runs whose final shots met the checklist. Turns, tool calls and wall time are medians; *shots* counts the agent’s `./shot` commands, *failed* those that did not build or render.',
	];
	for (const task of config.tasks) lines.push('', ...renderTask(result, task));
	lines.push(
		'',
		'## Runs',
		'',
		'| Run | Pass | Uncached tokens | Processed tokens | Cost | Turns | Tool calls | Shots (failed) | Wall min | Checklist | Why not |',
		'| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |'
	);
	const order = (run: Run) =>
		(config.tasks.indexOf(run.task) * 100 + config.frameworks.indexOf(run.framework)) * 1000 + run.attempt;
	for (const run of result.runs.toSorted((a, b) => order(a) - order(b))) {
		lines.push(
			`| ${run.task}-${run.framework}-${run.attempt} | ${run.pass ? '✓' : '✗'} | ${tok(uncachedTokens(run))} | ${tok(run.totalTokens)} | $${run.costUsd.toFixed(2)} | ${run.turns} | ${run.toolCalls} | ${run.shots} (${run.failedShots}) | ${(run.wallMs / 60_000).toFixed(1)} | ${pct(run.score)} | ${run.pass ? '' : why(run, config.passScore)} |`
		);
	}
	return `${lines.join('\n')}\n`;
}
