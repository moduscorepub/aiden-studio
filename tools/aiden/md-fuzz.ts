// Fuzzes editing Markdown in Rendered mode: random sessions of typing, editing keys, clicks,
// right-clicks, selections, undo, ⌘A and Source/Rendered switches, each a `aiden shot` scenario
// on a headless Aiden. Every panic, hang or crash is minimized to the fewest operations that
// still fail the same way and saved as a scenario that replays it.
//
//   just aiden-md-fuzz [--sessions N] [--ops N] [--seed S] [--jobs N] [--doc PATH] [--bin PATH]
//                     [--timeout SECONDS] [--no-minimize]
//   just aiden-md-fuzz --replay target/md-fuzz/<failure>.txt [--bin PATH]
//
// Session k of a run is seeded S + k (--seed, default the time), so `--seed S --sessions 1`
// generates session S again. A session opens the document split beside a shell (--doc, default
// the notes.md golden fixture, which holds every construct the Rendered view draws; every run
// edits a fresh copy, never the file itself), auto-saves every 200 ms, then runs --ops
// operations (default 250). --sessions (default 48) run --jobs at a time (default half the
// cores), each given --timeout seconds (default 120) before it counts as a hang. --bin defaults
// to target/debug/aiden (debug assertions on), which the just recipe builds first.
//
// A failure is grouped by where it failed: the panic's file:line, a stack overflow, a hang, or
// the exit status. The first session to fail at each place is minimized (unless --no-minimize):
// operations are dropped while the rest still fail there (ddmin). Each minimized scenario goes
// to target/md-fuzz/<place>-<seed>.txt with the panic as a header comment (and a --doc beside
// it), and replays with `--replay`; one on the default fixture also with
// `target/debug/aiden shot FILE` from app/aiden. Exits 1 when anything failed.
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { cpus } from 'node:os';
import { basename, extname, join, resolve } from 'node:path';
import { ROOT } from './corpora';

const OUT = join(ROOT, 'target', 'md-fuzz');
/** Where scenarios run: `file scratch` finds the golden fixtures from here. */
const CWD = join(ROOT, 'app', 'aiden');
/** The default document: a golden fixture `file scratch` copies by name. */
const FIXTURE = 'notes.md';
/** The viewport; the document opens split to its right half. */
const VIEWPORT = [1280, 800] as const;
/** Where the document's view lies in it (CSS px), for clicks. */
const DOC_X = [660, 1270] as const;
const DOC_Y = [60, 790] as const;
/** Stands for a --doc in a scenario until a run puts its fresh copy's path there. */
const DOC_TOKEN = '@DOC@';
/** A saved failure's line naming the --doc it ran on. */
const DOC_LINE = '# doc: ';

/** Text typed: prose, syntax as it is half typed, and text of every UTF-8 width. */
const TEXTS = [
   'hello',
   'teh ',
   ' ',
   'é😀漢字',
   '👍🏽',
   'a\u0301',
   '👩🏽‍💻',
   '**bold** ',
   '*it*',
   '[link](',
   '](x)',
   '```',
   '```rust',
   '- item',
   '1. one',
   '- [ ] task',
   '| a | b |',
   '|---|---|',
   '# ',
   '## Head',
   '> quote',
   '> [!NOTE]',
   '`code`',
   '~~s~~',
   '$x^2$',
   '$$',
   '<b>',
   '</b>',
   '&amp;',
   '---',
   '    ',
   'x'.repeat(60),
];
/** Keys pressed: the editing commands, moves, selections and chords of the Rendered view. */
const KEYS = [
   'Enter',
   'Shift+Enter',
   'Backspace',
   'Delete',
   'Meta+Delete',
   'Meta+Backspace',
   'Alt+Backspace',
   'Ctrl+k',
   'Ctrl+y',
   'Ctrl+j',
   'Meta+l',
   'Meta+z',
   'Shift+Meta+z',
   'Shift+Right',
   'Shift+Left',
   'Shift+Down',
   'Shift+Up',
   'Up',
   'Down',
   'Left',
   'Right',
   'Meta+a',
   'Tab',
   'Shift+Tab',
   'Escape',
   'Meta+Enter',
   'Alt+Meta+Enter',
   'Home',
   'End',
   'Alt+Up',
   'Alt+Down',
   'Shift+End',
   'Shift+Home',
   'Meta+x',
   'Meta+v',
   'Meta+c',
   'Alt+Right',
   'Alt+Left',
   'Shift+Alt+Right',
   'Meta+b',
   'Meta+i',
   'Meta+d',
];

// ---------------------------------------------------------------------------------------
// Options

const args = process.argv.slice(2);
const VALUED = ['--sessions', '--ops', '--seed', '--jobs', '--doc', '--bin', '--timeout', '--replay'];
const options = new Map<string, string>();
let minimize = true;
for (let i = 0; i < args.length; i++) {
   const flag = args[i] ?? '';
   if (flag === '--no-minimize') {
      minimize = false;
      continue;
   }
   if (!VALUED.includes(flag)) throw new Error(`md-fuzz: unknown option ${flag} (see the header)`);
   const value = args[++i];
   if (!value || value.startsWith('--')) throw new Error(`${flag}: missing value`);
   options.set(flag, value);
}
function integer(flag: string, fallback: number, min: number): number {
   const raw = options.get(flag);
   if (raw === undefined) return fallback;
   const value = Number(raw);
   if (!Number.isSafeInteger(value) || value < min) throw new Error(`${flag}: expected an integer >= ${min}`);
   return value;
}
const bin = resolve(options.get('--bin') ?? join(ROOT, 'target', 'debug', 'aiden'));
const docArg = options.get('--doc');
const timeoutMs = integer('--timeout', 120, 1) * 1000;
const jobs = integer('--jobs', Math.max(1, Math.floor(cpus().length / 2)), 1);

// ---------------------------------------------------------------------------------------
// Scenarios

/** One operation: the scenario lines it takes (a right-click closes its menu again). */
type Op = string[];

/** A seeded generator (mulberry32): the same seed makes the same session. */
function random(seed: number) {
   let state = seed >>> 0;
   const next = () => {
      state = (state + 0x6d2b79f5) >>> 0;
      let t = state;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
   };
   const int = (lo: number, hi: number) => lo + Math.floor(next() * (hi - lo + 1));
   const pick = <T>(list: readonly T[]): T => list[int(0, list.length - 1)] as T;
   return { next, int, pick };
}

/** Session `seed`'s operations. */
function operations(seed: number, count: number): Op[] {
   const rng = random(seed);
   const ops: Op[] = [];
   for (let i = 0; i < count; i++) {
      const r = rng.next();
      if (r < 0.15) {
         ops.push([`file goto ${rng.int(1, 120)}:${rng.int(1, 50)}`]);
      } else if (r < 0.45) {
         ops.push([`type "${rng.pick(TEXTS)}"`]);
      } else if (r < 0.85) {
         ops.push([`key ${rng.pick(KEYS)}`]);
      } else if (r < 0.96) {
         // A click, double click or right-click somewhere on the document.
         const how = rng.pick(['click', 'dblclick', 'right']);
         const at = `${rng.int(DOC_X[0], DOC_X[1])} ${rng.int(DOC_Y[0], DOC_Y[1])}`;
         ops.push(how === 'right' ? [`click ${at} right`, 'wait 50', 'key Escape'] : [`${how} ${at}`]);
      } else if (r < 0.98) {
         ops.push(['file mode source', `type "${rng.pick(TEXTS)}"`, 'file mode rendered']);
      } else {
         ops.push([`wait ${rng.pick([50, 250, 400])}`]);
      }
   }
   return ops;
}

/** A scenario running `ops` on a fresh copy of the document. */
function scenario(ops: Op[]): string {
   const open = docArg ? `file open ${DOC_TOKEN} split` : `file scratch ${FIXTURE} split`;
   const head = ['ready', `size ${VIEWPORT[0]} ${VIEWPORT[1]}`, open, 'file wait', 'file autosave 200'];
   return [...head, ...ops.flat(), 'wait 300'].join('\n') + '\n';
}

// ---------------------------------------------------------------------------------------
// Running

/** How a run failed: where (grouping failures) and what it said. */
interface Failure {
   place: string;
   message: string;
}

let runs = 0;
/** Runs `script` (a scenario's text) on a fresh copy of `doc` when it opens one; its failure,
 * if any. */
async function run(script: string, doc = docArg): Promise<Failure | undefined> {
   const n = runs++;
   const file = join(OUT, 'work', `${process.pid}-${n}.txt`);
   const shots = join(OUT, 'work', `${process.pid}-${n}`);
   if (script.includes(DOC_TOKEN)) {
      if (!doc) throw new Error('the scenario opens a --doc, but none was given');
      const copy = join(shots, 'doc', basename(doc));
      mkdirSync(join(shots, 'doc'), { recursive: true });
      cpSync(resolve(doc), copy);
      script = script.replaceAll(DOC_TOKEN, copy);
   }
   writeFileSync(file, script);
   const proc = Bun.spawn([bin, 'shot', file, '--out', shots, '--flat', '--theme', 'light'], {
      cwd: CWD,
      stdout: 'pipe',
      stderr: 'pipe',
   });
   let hung = false;
   const timer = setTimeout(() => {
      hung = true;
      proc.kill('SIGKILL');
   }, timeoutMs);
   const [out, err, code] = await Promise.all([
      new Response(proc.stdout).text(),
      new Response(proc.stderr).text(),
      proc.exited,
   ]);
   clearTimeout(timer);
   rmSync(file, { force: true });
   rmSync(shots, { recursive: true, force: true });
   const text = out + err;
   const at = /panicked at (\S+?:\d+):\d+/.exec(text);
   if (at) {
      const message = /panicked: (.*)/.exec(text)?.[1] ?? text.split('\n').find(l => l.includes('panicked')) ?? '';
      return { place: at[1] ?? 'panic', message };
   }
   if (text.includes('has overflowed its stack')) return { place: 'stack-overflow', message: 'stack overflow' };
   if (hung) return { place: 'hang', message: `no exit within ${timeoutMs / 1000} s` };
   if (code !== 0) return { place: `exit-${code}`, message: text.trim().split('\n').slice(-5).join(' | ') };
   return undefined;
}

/** Runs `tasks` at most `jobs` at a time. */
async function pool<T>(tasks: (() => Promise<T>)[]): Promise<T[]> {
   const results: T[] = new Array(tasks.length);
   let next = 0;
   const worker = async () => {
      while (next < tasks.length) {
         const i = next++;
         results[i] = await (tasks[i] as () => Promise<T>)();
      }
   };
   await Promise.all(Array.from({ length: Math.min(jobs, tasks.length) }, worker));
   return results;
}

/** The fewest of `ops` still failing at `place` (ddmin over whole operations). */
async function shrink(ops: Op[], place: string): Promise<Op[]> {
   let current = ops;
   let parts = 2;
   while (current.length >= 2) {
      const size = Math.ceil(current.length / parts);
      let reduced = false;
      for (let start = 0; start < current.length; start += size) {
         const candidate = [...current.slice(0, start), ...current.slice(start + size)];
         if ((await run(scenario(candidate)))?.place === place) {
            current = candidate;
            parts = Math.max(parts - 1, 2);
            reduced = true;
            break;
         }
      }
      if (!reduced) {
         if (size === 1) break;
         parts = Math.min(parts * 2, current.length);
      }
   }
   return current;
}

// ---------------------------------------------------------------------------------------
// Main

mkdirSync(join(OUT, 'work'), { recursive: true });
const replay = options.get('--replay');
if (replay) {
   const script = readFileSync(resolve(replay), 'utf8');
   const doc = script
      .split('\n')
      .find(line => line.startsWith(DOC_LINE))
      ?.slice(DOC_LINE.length);
   const failure = await run(script, doc ?? docArg);
   console.log(failure ? `FAILED at ${failure.place}: ${failure.message}` : 'passed');
   process.exit(failure ? 1 : 0);
}

const sessions = integer('--sessions', 48, 1);
const count = integer('--ops', 250, 1);
const base = integer('--seed', Date.now() % 1_000_000_000, 0);
console.log(`${sessions} sessions of ${count} operations, seeds ${base}..${base + sessions - 1}, ${jobs} at a time`);
const results = await pool(
   Array.from({ length: sessions }, (_, k) => async () => {
      const seed = base + k;
      const failure = await run(scenario(operations(seed, count)));
      console.log(`seed ${seed}: ${failure ? `FAILED at ${failure.place}` : 'ok'}`);
      return { seed, failure };
   })
);

/** The first failing seed per place. */
const firsts = new Map<string, { seed: number; failure: Failure; count: number }>();
for (const { seed, failure } of results) {
   if (!failure) continue;
   const seen = firsts.get(failure.place);
   if (seen) seen.count++;
   else firsts.set(failure.place, { seed, failure, count: 1 });
}
if (firsts.size === 0) {
   console.log(`\nall ${sessions} sessions passed`);
   process.exit(0);
}

console.log(`\n${sessions - [...firsts.values()].reduce((n, f) => n + f.count, 0)} of ${sessions} passed`);
await pool(
   [...firsts.entries()].map(([place, { seed, failure, count: times }]) => async () => {
      const ops = operations(seed, count);
      const kept = minimize ? await shrink(ops, place) : ops;
      const name = `${place.replace(/[^A-Za-z0-9.-]+/g, '_')}-${seed}`;
      const header = [
         `# md-fuzz seed ${seed}, ${kept.length} of ${ops.length} operations (${times} sessions failed here)`,
         `# ${place}: ${failure.message}`,
      ];
      if (docArg) {
         // The document beside the scenario: replays copy it as the run did.
         const saved = join(OUT, `${name}${extname(docArg)}`);
         cpSync(resolve(docArg), saved);
         header.push(`${DOC_LINE}${saved}`);
      }
      writeFileSync(join(OUT, `${name}.txt`), header.join('\n') + '\n' + scenario(kept));
      console.log(`\n${place} (${times}x): ${failure.message}\n  target/md-fuzz/${name}\n  ${kept.flat().join('\n  ')}`);
   })
);
process.exit(1);
