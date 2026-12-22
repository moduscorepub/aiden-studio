// Measures Aiden's launch: N launches of the window with `--exit-after-first-frame`, each
// printing its launch marks (JSON, ms since `main`) once its first frame is presented and
// the run loop takes input again, then exiting. Prints p50/p95/max of every mark, of
// exec→main (the time before `main`: dyld, static init) and of exec→interactive.
//
//   bun tools/aiden/launch-bench.ts [--runs N] [--mode reopen|cold] [--tabs T] [--bin PATH]
//
// Marks: boot (app boot done; Aiden's `daemon` inside it = daemon handshake + restore, or
// the daemon's launch), gpu (device open, on its own thread), gpu_warm (its built-in
// pipelines built, which the window waits for), gpu_joined (the window took it), attached,
// hooks, frame (first frame submitted), interactive.
//
// --mode reopen (default): a daemon already runs with a full session (T tabs, every
//   other one split; default 6), restored by each launch: the warm reopen.
// --mode cold: no daemon; each launch starts one (stopped before the next run).
// Both use a private daemon socket (AIDEN_DAEMON_SOCKET), so the user's sessions are
// untouched. The first launch of a mode is a discarded warm-up (disk caches, daemon).
// --bin defaults to target/release/aiden (build it with `cargo build --release -p aiden`).
//
// Target: p95 main→interactive ≤ 250 ms (exit status 1 when missed).
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const TARGET_MS = 250;
const ROOT = join(import.meta.dir, '..', '..');

const args = process.argv.slice(2);
const option = (flag: string, fallback: string) => {
   const at = args.indexOf(flag);
   return at >= 0 && at + 1 < args.length ? args[at + 1] : fallback;
};
const runs = Number(option('--runs', '20'));
const mode = option('--mode', 'reopen');
const tabs = Number(option('--tabs', '6'));
const bin = option('--bin', join(ROOT, 'target', 'release', 'aiden'));
if (!['reopen', 'cold'].includes(mode)) throw new Error(`--mode: expected reopen or cold, got ${mode}`);
if (!(runs > 0) || !(tabs >= 0)) throw new Error('--runs and --tabs take numbers');
if (!existsSync(bin)) throw new Error(`no ${bin}: build it first or pass --bin`);

const dir = mkdtempSync(join(tmpdir(), 'aiden-launch-'));
const socket = join(dir, 'daemon.sock');
const env = { ...process.env, AIDEN_DAEMON_SOCKET: socket };
delete env.AIDEN_PERF;

const now = () => performance.timeOrigin + performance.now();

/** Stops the private daemon, if one runs, and waits for its socket to go. */
async function stopDaemon() {
   Bun.spawnSync(['pkill', '-f', `daemon --socket ${socket}`]);
   for (let i = 0; i < 100 && existsSync(socket); i++) await Bun.sleep(20);
   rmSync(socket, { force: true });
}

/** Sends one control command to the window listening on `control`. */
function ctl(control: string, command: string) {
   const run = Bun.spawnSync([bin, 'ctl', '--control', control, command], { env, stderr: 'inherit' });
   if (run.exitCode !== 0) throw new Error(`ctl ${command}: exit ${run.exitCode}`);
}

/** Opens a window on the private daemon, builds the session a reopen restores, quits. */
async function buildSession() {
   const control = join(dir, 'control.sock');
   const window = Bun.spawn([bin, '--control', control], { env, stdout: 'ignore', stderr: 'inherit' });
   for (let i = 0; i < 500 && !existsSync(control); i++) await Bun.sleep(20);
   if (!existsSync(control)) throw new Error('the window never opened its control endpoint');
   ctl(control, 'ready');
   for (let i = 0; i < tabs; i++) {
      ctl(control, 'tab new');
      if (i % 2 === 0) ctl(control, 'split right');
   }
   ctl(control, 'ready');
   ctl(control, 'quit');
   await window.exited;
}

type Marks = Record<string, number>;

/** One launch: its marks plus exec→main, exec→interactive and the whole process. */
function launch(): Marks {
   const start = now();
   const run = Bun.spawnSync([bin, '--exit-after-first-frame'], { env, stderr: 'inherit' });
   const end = now();
   if (run.exitCode !== 0) throw new Error(`launch: exit ${run.exitCode}`);
   const line = run.stdout.toString().trim().split('\n').pop() ?? '';
   const { main_epoch_ms: epoch, ...marks } = JSON.parse(line) as Marks;
   if (marks.interactive === undefined) throw new Error(`launch: no interactive mark in ${line}`);
   const exec = epoch - start;
   return { ...marks, 'exec→main': exec, 'exec→interactive': exec + marks.interactive, process: end - start };
}

const quantile = (sorted: number[], q: number) => sorted[Math.round((sorted.length - 1) * q)];

try {
   await stopDaemon();
   if (mode === 'reopen') await buildSession();
   const samples: Marks[] = [];
   for (let i = 0; i <= runs; i++) {
      if (mode === 'cold') await stopDaemon();
      const marks = launch();
      if (i > 0) samples.push(marks);
   }
   const names = [...new Set(samples.flatMap(s => Object.keys(s)))];
   console.log(`aiden launch, ${mode}${mode === 'reopen' ? ` (${tabs} tabs)` : ''}, ${runs} runs: ms (p50 / p95 / max)`);
   for (const name of names) {
      const values = samples.map(s => s[name]).filter(v => v !== undefined).sort((a, b) => a - b);
      const cell = (v: number) => v.toFixed(1).padStart(7);
      console.log(`  ${name.padEnd(18)}${cell(quantile(values, 0.5))} ${cell(quantile(values, 0.95))} ${cell(values[values.length - 1])}`);
   }
   const interactive = samples.map(s => s.interactive).sort((a, b) => a - b);
   const p95 = quantile(interactive, 0.95);
   const pass = p95 <= TARGET_MS;
   console.log(`target: p95 main→interactive ${p95.toFixed(1)} ms ≤ ${TARGET_MS} ms: ${pass ? 'met' : 'MISSED'}`);
   process.exitCode = pass ? 0 : 1;
} finally {
   await stopDaemon();
   rmSync(dir, { recursive: true, force: true });
}
