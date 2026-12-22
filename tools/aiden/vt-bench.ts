// Times Aiden and Ghostty over identical cached inputs. Throughput uses raw median process
// wall time; empty-input runs are separate startup diagnostics, never subtracted.
//
//   just aiden-vt-bench [--size MiB] [--runs N] [--warmup N] [--corpus a,b] [--parser]
//                      [--cols C] [--rows R] [--scrollback N] [--aiden-bin PATH]
//                      [--fresh] [--save NAME] [--base NAME]
//
// Defaults: 32 MiB, 5 runs, 2 warmups, 120x80, 200000 scrollback rows. Both binaries
// read 64 KiB chunks. Ghostty rounds retention to whole pages; Aiden evicts exact rows
// and clamps retention to at least the viewport height. Parser semantics differ, so
// parser results are diagnostic only and have no cross-engine ratio.
// GHOSTTY_SRC defaults to /work/ghostty. Missing tools are built there, with
// tools/aiden/ghostty-bench-scrollback.patch applied for `--scrollback`. The corpora are
// tools/aiden/corpora.ts's; existing ones are regenerated only with explicit --fresh,
// otherwise a size mismatch is an error. Keep --fresh out of revision comparisons. Never
// run two benchmarks at once.
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { $ } from 'bun';
import { buildGhosttyTools, CORPORA, corpusPath, GEN, GHOSTTY, generate, quote, ROOT, sha256 } from './corpora';

const OUT = join(ROOT, 'target', 'vt-bench');

const flags: Record<string, true> = {
   '--size': true, '--runs': true, '--warmup': true, '--cols': true, '--rows': true,
   '--scrollback': true, '--corpus': true, '--aiden-bin': true, '--save': true, '--base': true,
};
const options = new Map<string, string>();
let parser = false;
let fresh = false;
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
   const flag = args[i];
   if (flag === '--parser') {
      parser = true;
      continue;
   }
   if (flag === '--fresh') {
      fresh = true;
      continue;
   }
   if (!Object.hasOwn(flags, flag)) throw new Error(`unknown option ${flag}`);
   const value = args[++i];
   if (!value || value.startsWith('--')) throw new Error(`${flag}: missing value`);
   if (options.has(flag)) throw new Error(`${flag}: specified more than once`);
   options.set(flag, value);
}
const option = (flag: string, fallback: string) => options.get(flag) ?? fallback;
function integer(flag: string, fallback: string, min: number, max = Number.MAX_SAFE_INTEGER) {
   const value = Number(option(flag, fallback));
   if (!Number.isSafeInteger(value) || value < min || value > max) {
      throw new Error(`${flag}: expected an integer in ${min}..${max}`);
   }
   return value;
}
const size = integer('--size', '32', 1, Math.floor(Number.MAX_SAFE_INTEGER / 2 ** 20));
const runs = integer('--runs', '5', 2);
const warmup = integer('--warmup', '2', 0);
const cols = integer('--cols', '120', 1, 65535);
const rows = integer('--rows', '80', 1, 65535);
const scrollback = integer('--scrollback', '200000', 0);
const names = option('--corpus', Object.keys(CORPORA).join(',')).split(',');
for (const name of names) if (!Object.hasOwn(CORPORA, name)) throw new Error(`unknown corpus ${name}; have ${Object.keys(CORPORA).join(', ')}`);
if (new Set(names).size !== names.length) throw new Error('--corpus: duplicate corpus');
const save = option('--save', '');
const base = option('--base', 'latest');
for (const [flag, name] of [['--save', save], ['--base', base]]) {
   if (name && !/^[a-zA-Z0-9_-]+$/.test(name)) throw new Error(`${flag}: expected a name containing only letters, numbers, _ or -`);
}
const BENCH = {
   ghostty: join(GHOSTTY, 'zig-out', 'bin', 'ghostty-bench'),
   aiden: resolve(option('--aiden-bin', join(ROOT, 'target', 'release', 'examples', 'bench'))),
};
type Side = keyof typeof BENCH;
type Action = 'terminal-stream' | 'terminal-parser';
type Timing = {
   command: string;
   mean: number;
   stddev: number;
   median: number;
   user: number;
   system: number;
   times: number[];
   exit_codes: number[];
   memory_usage_byte?: number[];
};
const timingFields: (keyof Pick<Timing, 'mean' | 'stddev' | 'median' | 'user' | 'system'>)[] = ['mean', 'stddev', 'median', 'user', 'system'];
type Corpus = { bytes: number; sha256: string };
type Run = {
   measurement: 'process-wall-v1';
   size: number;
   cols: number;
   rows: number;
   scrollback: number;
   corpora: Record<string, Corpus>;
   binaries: Record<Side, { path: string; sha256: string }>;
   samples: Record<string, Record<Side, Timing>>;
   startup: Record<string, Record<Side, Timing>>;
   resources: Record<string, Record<Side, { cpu_seconds: number; peak_rss_bytes: number | null }>>;
   mbps: Record<string, Record<Side, number>>;
};

const bytes = size * 2 ** 20;
const paths = Object.fromEntries(names.map(name => [name, corpusPath(name, size)]));
function checkSize(path: string) {
   const actual = statSync(path).size;
   if (actual !== bytes) throw new Error(`${path}: expected ${bytes} bytes, found ${actual}; refusing to regenerate or benchmark`);
}
// Check all existing inputs before building, generating or timing anything.
let missingCorpus = false;
for (const name in paths) {
   if (!existsSync(paths[name])) missingCorpus = true;
   else if (!fresh) checkSize(paths[name]);
}
if (!existsSync(BENCH.aiden)) throw new Error(`no ${BENCH.aiden}: build with \`just aiden-vt-bench\` or supply --aiden-bin`);
mkdirSync(OUT, { recursive: true });
if (!existsSync(BENCH.ghostty) || ((fresh || missingCorpus) && !existsSync(GEN))) await buildGhosttyTools();
const corpora: Record<string, Corpus> = {};
for (const name of names) {
   const path = paths[name];
   if (fresh || !existsSync(path)) await generate(name, path, size);
   checkSize(path);
   corpora[name] = { bytes: statSync(path).size, sha256: await sha256(path) };
}
const run: Run = {
   measurement: 'process-wall-v1', size, cols, rows, scrollback, corpora,
   binaries: {
      ghostty: { path: BENCH.ghostty, sha256: await sha256(BENCH.ghostty) },
      aiden: { path: BENCH.aiden, sha256: await sha256(BENCH.aiden) },
   },
   samples: {}, startup: {}, resources: {}, mbps: {},
};

/** Empty input means startup diagnostics, not a throughput correction. */
function command(side: Side, action: Action, data?: string) {
   const parts = [BENCH[side], `+${action}`];
   if (data) parts.push(`--data=${data}`);
   if (action === 'terminal-stream') {
      parts.push(`--terminal-cols=${cols}`, `--terminal-rows=${rows}`, `--scrollback=${scrollback}`);
   }
   return parts.map(quote).join(' ');
}

/** One command in hyperfine 2's `--export-json` (`schema_version` 2). */
type Hyperfine = {
   command: string;
   summary: Record<'time_wall_clock' | 'time_user' | 'time_system', { mean: number; stddev: number; median: number }>;
   measurements: { time_wall_clock: { value: number }; memory_peak_resident?: { value: number }; exit_code: number }[];
};

/** Times each command in its own hyperfine run, as wall, CPU and RSS samples per run. */
async function time(commands: string[], options: { runs: number; warmup: number }): Promise<Record<Side, Timing>> {
   const json = join(OUT, 'hyperfine.json');
   // On macOS hyperfine's child RSS high-water mark spans commands in one
   // invocation. Isolate binaries so Ghostty's pages cannot become Aiden's RSS.
   const results: Timing[] = [];
   for (const cmd of commands) {
      await $`hyperfine -N --style none --warmup ${options.warmup} --runs ${options.runs} --export-json ${json} ${cmd}`.quiet();
      const payload: { schema_version: number; results: Hyperfine[] } = JSON.parse(readFileSync(json, 'utf8'));
      if (payload.schema_version !== 2) throw new Error(`hyperfine: expected JSON schema 2, got ${payload.schema_version}`);
      if (!Array.isArray(payload.results) || payload.results.length !== 1) throw new Error('hyperfine: missing timing result');
      const { command, summary, measurements } = payload.results[0];
      const memory = measurements.map(m => m.memory_peak_resident?.value);
      const wall = summary.time_wall_clock;
      results.push({
         command,
         mean: wall.mean,
         stddev: wall.stddev,
         median: wall.median,
         user: summary.time_user.mean,
         system: summary.time_system.mean,
         times: measurements.map(m => m.time_wall_clock.value),
         exit_codes: measurements.map(m => m.exit_code),
         ...(memory.every((bytes): bytes is number => bytes !== undefined) && { memory_usage_byte: memory }),
      });
   }
   if (!Array.isArray(results) || results.length !== commands.length) throw new Error('hyperfine: missing timing results');
   for (const [i, result] of results.entries()) {
      if (result.command !== commands[i]) throw new Error('hyperfine: unexpected command order');
      for (const field of timingFields) {
         if (!Number.isFinite(result[field]) || result[field] < 0) throw new Error(`hyperfine: invalid ${field} for ${result.command}`);
      }
      if (result.median <= 0 || !Array.isArray(result.times) || result.times.length !== options.runs || result.times.some(t => !Number.isFinite(t) || t <= 0)) {
         throw new Error(`hyperfine: non-positive or missing timing for ${result.command}`);
      }
      if (!Array.isArray(result.exit_codes) || result.exit_codes.length !== options.runs || result.exit_codes.some(code => code !== 0)) {
         throw new Error(`hyperfine: failed or missing exit codes for ${result.command}`);
      }
      if (result.memory_usage_byte !== undefined && (!Array.isArray(result.memory_usage_byte) || result.memory_usage_byte.length !== options.runs || result.memory_usage_byte.some(n => !Number.isFinite(n) || n < 0))) {
         throw new Error(`hyperfine: invalid memory evidence for ${result.command}`);
      }
   }
   return { ghostty: results[0], aiden: results[1] };
}
const resources = (timing: Timing) => ({
   cpu_seconds: timing.user + timing.system,
   // hyperfine may retain earlier sample peaks; the maximum remains valid.
   peak_rss_bytes: timing.memory_usage_byte ? timing.memory_usage_byte.reduce((peak, bytes) => Math.max(peak, bytes), 0) : null,
});
const change = (after: number, before: number) => `${after >= before ? '+' : ''}${((after / before - 1) * 100).toFixed(1)}%`;
const rss = (value: number | null) => value === null ? 'n/a' : (value / 2 ** 20).toFixed(2);

const previousPath = join(OUT, `${base}.json`);
const previous: Partial<Run> | undefined = existsSync(previousPath) ? JSON.parse(readFileSync(previousPath, 'utf8')) : undefined;
const comparable = previous?.measurement === run.measurement && previous.size === size && previous.cols === cols && previous.rows === rows && previous.scrollback === scrollback && names.every(name => previous.corpora?.[name]?.bytes === corpora[name].bytes && previous.corpora?.[name]?.sha256 === corpora[name].sha256);
if (previous && !comparable) console.error(`incompatible baseline ${base}: measurement, size, dimensions, retention or selected corpus hashes differ; no deltas`);
else if (!previous) console.error(`no baseline ${base}; no deltas`);
console.error('Raw process-wall-v1; 64 KiB reads; matched requested scrollback rows (Ghostty whole-page rounding, Aiden row-exact eviction with viewport-height minimum).');
console.error('CPU is mean user + system seconds; RSS is peak across each isolated binary invocation (n/a if hyperfine omits it).');
if (parser) console.error('Parser diagnostics use different decoding/batching semantics; no cross-engine parser ratio.');
const actions: Action[] = parser ? ['terminal-stream', 'terminal-parser'] : ['terminal-stream'];
const sides: Side[] = ['ghostty', 'aiden'];
for (const action of actions) run.startup[action] = await time(sides.map(side => command(side, action)), { runs: 20, warmup: 3 });

const header = ['bench', 'corpus', 'ghostty MB/s', 'aiden MB/s', 'aiden/ghostty', 'ghostty CPU s', 'aiden CPU s', 'ghostty peak RSS MiB', 'aiden peak RSS MiB'];
if (comparable) header.push(`aiden vs ${base}`, 'aiden CPU change', 'aiden peak RSS change');
console.log(header.join('\t'));
for (const action of actions) {
   for (const name of names) {
      const timings = await time(sides.map(side => command(side, action, paths[name])), { runs, warmup });
      const key = `${action}/${name}`;
      run.samples[key] = timings;
      run.resources[key] = { ghostty: resources(timings.ghostty), aiden: resources(timings.aiden) };
      run.mbps[key] = {
         ghostty: corpora[name].bytes / 1e6 / timings.ghostty.median,
         aiden: corpora[name].bytes / 1e6 / timings.aiden.median,
      };
      const { ghostty, aiden } = run.mbps[key];
      const usage = run.resources[key];
      const row = [action, name, ghostty.toFixed(2), aiden.toFixed(2), action === 'terminal-stream' ? `${(aiden / ghostty).toFixed(3)}×` : 'n/a', usage.ghostty.cpu_seconds.toFixed(6), usage.aiden.cpu_seconds.toFixed(6), rss(usage.ghostty.peak_rss_bytes), rss(usage.aiden.peak_rss_bytes)];
      if (comparable) {
         const before = previous?.mbps?.[key]?.aiden;
         const timing = previous?.samples?.[key]?.aiden;
         const old = timing ? resources(timing) : undefined;
         row.push(before && Number.isFinite(before) && before > 0 ? change(aiden, before) : 'n/a');
         row.push(old && old.cpu_seconds > 0 ? change(usage.aiden.cpu_seconds, old.cpu_seconds) : 'n/a');
         row.push(old?.peak_rss_bytes && usage.aiden.peak_rss_bytes !== null ? change(usage.aiden.peak_rss_bytes, old.peak_rss_bytes) : 'n/a');
      }
      console.log(row.join('\t'));
   }
}

// Only complete successful runs replace saved evidence.
writeFileSync(join(OUT, 'latest.json'), JSON.stringify(run, null, 2));
if (save) writeFileSync(join(OUT, `${save}.json`), JSON.stringify(run, null, 2));
