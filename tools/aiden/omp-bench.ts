// Aiden's omp benchmark: real omp sessions resumed in tabs of panes, then a seeded walk that
// flips between tabs and panes and scrolls their long transcripts up and down while each
// session's last replies, images included, stream in again, timed frame by frame.
//
//   bun tools/aiden/omp-bench.ts capture [--aiden CMD] [--bin PATH] [--omp CMD] [--replies N] [--size WxH] [--out DIR] [--keep]
//   bun tools/aiden/omp-bench.ts record [--bin PATH] [--omp CMD] [--replies N] [--keep] SESSION...
//   bun tools/aiden/omp-bench.ts scenario [--from DIR] [--seed N] [--steps N] [--panes-per-tab N] [--mission-control] [--out FILE]
//   bun tools/aiden/omp-bench.ts replay DIR [--out FILE]
//   bun tools/aiden/omp-bench.ts run [--live] [--profile] [--bin PATH] [--scenario FILE] [--settings FILE]
//
// capture takes the Aiden you run as it is now, through its CLI (--aiden, default the Aiden whose
// pane runs this, else `aiden`): the shown session's tabs with their splits and ratios (`aiden ls
// --json`), the window's size (`aiden ctl stats`, which only a Aiden pane reaches; else --size,
// default 1440x900), each omp pane's session (`aiden inspect --json`) and every other pane's
// screen and scrollback (`aiden capture --ansi --scrollback`, NN-shell.jsonl), all taken at once
// before the recordings. It writes them to --out (default target/bench/capture/: they hold your
// sessions, so they stay out of git) with layout.json, then that directory's scenario,
// bench.txt. A note or file block keeps its place as an empty pane; parked panes and other
// hosts' tabs are left out.
//
// capture and record roll each omp session back by its last --replies replies (default 32), or
// to the reply calling for its latest images when that is at most twice as far back, into two
// TSP recordings: NN-resume.jsonl, omp resuming the session without them, and NN-turn.jsonl,
// them streaming in again. Each prompt the user typed among them is typed into the composer
// again (its first line or so; "Continue from where you left off." when the cut falls mid-turn),
// and the replies after it are streamed by the fake model (tools/aiden/omp-rig.ts; thinking and
// text as recorded, trimmed). Their tool calls run for real, made harmless: read, grep and glob
// as recorded, a call whose result held images as a Python eval printing those images (from
// omp's blob store), shell commands as `git log`, any other call as a read of the file it names. The
// recordings hold everything they show, images included, so the benchmark needs neither omp nor
// the sessions. record takes omp session files (pane NN in order) into $AIDEN_BENCH/omp/,
// replacing what is there; it holds the sessions' content too: review before committing.
//
// The recordings stay private: AIDEN_BENCH is the directory holding omp/ and session/, by
// default bench/aiden of a aiden-wip checkout beside this one (../aiden-wip/bench/aiden).
// A scenario names its recordings from its own directory, where Aiden runs it.
//
// scenario writes the scenario playing --from DIR's capture (to DIR/bench.txt), else
// $AIDEN_BENCH/omp/'s recordings in a 1440×900 window, --panes-per-tab per tab (2 to 8,
// default 3; each new pane halves the largest one, as Aiden picks a split's target), to
// $AIDEN_BENCH/omp/bench.txt; --out FILE writes it elsewhere. It opens every tab's panes
// and plays each first recording into its pane, then, timed from `perf on`, walks at least
// --steps steps (default 80) seeded by --seed (default 1): switching tabs and flipping through
// several, moving focus, trackpad flicks with momentum over a pane, reading up a transcript
// flick by flick, paging, and jumping to a transcript's top or bottom, while every pane's turn,
// each started at a step over the first three quarters, streams in at its recorded pace
// (`surface-play … paced`). The walk goes on until the last turn has streamed.
// --mission-control also opens Mission Control a few times (`peek mission`) and closes it again.
// $AIDEN_BENCH/omp/grid.txt is `--panes-per-tab 6`, mission.txt `--mission-control`.
//
// replay turns a `aiden record` recording DIR into a scenario (DIR/replay.txt, --out FILE:
// elsewhere) and, beside it, its window's settings (replay.settings.json): at the recorded
// window size, `session-replay DIR` attaches its hosts as they started and plays their
// daemons' replies on the document clock (app/aiden/src/view/replay.rs), and, timed from
// `perf on`, the input the window took plays at its times: pointer moves, presses, wheel
// scrolls with their phases, keys and typed text, focus, appearance and resizes.
// $AIDEN_BENCH/session/ is a recording made so (session.tar.xz: 19 panes in 6 tabs, omp chats
// streaming, tab switches and scrolls; run unpacks it beside itself, into session/, first) and
// its replay.txt, `replay $AIDEN_BENCH/session/session --out $AIDEN_BENCH/session/replay.txt`.
//
// run plays $AIDEN_BENCH/session/replay.txt (--scenario FILE: another, such as
// $AIDEN_BENCH/omp/bench.txt) in a Aiden (--bin, default target/release/aiden) on a private
// daemon with the settings beside the scenario (its .settings.json; --settings FILE: those;
// else the defaults), unpacking the recording a replay plays when it is missing and its
// archive sits beside the scenario, and prints the frame timing
// (`perf`; the whole summary goes to target/bench/), fragment and side render counts included:
// headless by default (`aiden serve`: CPU phases of offscreen frames on a
// virtual 120 Hz clock, so runs draw nearly the same frames) or, with --live, in a window (GPU
// time, presents and dropped frames on the real display). The work per frame (elements
// restyled, boxes laid out and written, style and layout passes) does not depend on what else
// the machine runs: compare it when the times are noisy. --profile samples Aiden's stacks with
// macOS `sample` from `perf on` to the end (the report goes next to the summary) and lists the
// functions of Aiden's own code found running most often.
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, isAbsolute, join, relative, resolve } from 'node:path';
import type { Subprocess } from 'bun';
import { type Call, copyBlobs, cutAt, field, quote, type Recipe, type Reply, record, recorded, ROOT, SCRATCH, type Tools, trim } from './omp-rig';

/** The benchmark's private recordings (omp/, session/): AIDEN_BENCH, else aiden-wip's beside this checkout. */
const RECORDINGS = resolve(process.env.AIDEN_BENCH || join(ROOT, '..', 'aiden-wip', 'bench', 'aiden'));
/** `parts` under the recordings, which must be there. */
function recordings(...parts: string[]) {
   if (!existsSync(RECORDINGS)) throw new Error(`no recordings at ${RECORDINGS}: set AIDEN_BENCH to their directory (omp/, session/; bench/aiden of a aiden-wip checkout)`);
   return join(RECORDINGS, ...parts);
}
/** `file` as commands in scenario headers spell it: under `$AIDEN_BENCH`, else from the repository. */
function shown(file: string) {
   const under = relative(RECORDINGS, file);
   return under.startsWith('..') || isAbsolute(under) ? relative(ROOT, file) : `$AIDEN_BENCH/${under}`;
}
const CAPTURE = join(ROOT, 'target', 'bench', 'capture');
/** What a turn cut mid-way types to go on. */
const PROMPT = 'Continue from where you left off.';
/** Replies a session is rolled back by: enough for the images a busy chat showed lately. */
const REPLIES = 32;
/** Characters of a reply's thinking and text kept, of a turn's answer, and of a prompt typed. */
const THINKING = 900;
const TEXT = 1500;
const ANSWER = 4000;
const TYPED = 160;
/** The tools a streamed reply keeps: they only read. */
const READERS: Record<string, true> = { read: true, grep: true, glob: true };
/** What a streamed reply's shell commands run instead: it only reads, and prints a screenful. */
const SHELL = 'git log --oneline -n 40';
/** What a reply amid a turn calls when none of its calls is kept: a call keeps the turn going. */
const FILLER: Call = { name: 'read', args: { path: join(ROOT, 'Cargo.toml') } };
/** Where omp keeps the images sessions show (`blob:sha256:<hex>`), and their file types. */
const BLOBS = join(process.env.HOME ?? '', '.omp', 'agent', 'blobs');
const IMAGE_TYPES: Record<string, string> = { 'image/png': 'png', 'image/jpeg': 'jpg', 'image/gif': 'gif', 'image/webp': 'webp' };
/** The window record's recordings play in, and the tab bar's height above the panes (px). */
const WINDOW: [number, number] = [1440, 900];
const TAB_BAR = 40;
/** A split's ratio change per `resize-pane` (Aiden's `RESIZE_STEP`). */
const RESIZE_STEP = 0.05;
/** How many times --mission-control opens Mission Control, and how long it stays open (ms). */
const MISSIONS = 4;
const MISSION_MS = 1500;

const [command = '', ...args] = process.argv.slice(2);
const option = (flag: string, fallback: string) => {
   const at = args.indexOf(flag);
   return (at >= 0 ? args[at + 1] : undefined) ?? fallback;
};
/** Option `flag` as a whole number of at least `least`. */
const whole = (flag: string, fallback: number, least = 1) => {
   const n = Number(option(flag, String(fallback)));
   if (!Number.isInteger(n) || n < least) throw new Error(`${flag} takes a whole number from ${least}`);
   return n;
};
/** `value` as a list; empty when it is none (parsed JSON reads). */
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown) => (typeof value === 'string' ? value : '');

/** A part of a session message's content, as far as the rollback reads it. */
interface Part {
   type: unknown;
   text: string;
   thinking: string;
   /** A tool call's name and id. */
   name: string;
   id: string;
   arguments: Record<string, unknown> | undefined;
   /** An image's data (`blob:sha256:<hex>` when kept out of the session) and type. */
   data: string;
   mimeType: string;
}

/** A session message, as far as the rollback reads it. */
interface Message {
   role: string;
   /** A tool result's call. */
   call: string;
   parts: Part[];
}

/** Session entry `entry` (parsed JSON) when it is a message. */
function messageOf(entry: unknown): Message | undefined {
   const message = field(entry, 'type') === 'message' ? field(entry, 'message') : undefined;
   const role = field(message, 'role');
   if (typeof role !== 'string') return undefined;
   const content = field(message, 'content');
   const parts: unknown[] = typeof content === 'string' ? [{ type: 'text', text: content }] : list(content);
   return {
      role,
      call: text(field(message, 'toolCallId')),
      parts: parts.map(part => {
         const args = field(part, 'arguments');
         return {
            type: field(part, 'type'),
            text: text(field(part, 'text')),
            thinking: text(field(part, 'thinking')),
            name: text(field(part, 'name')),
            id: text(field(part, 'id')),
            arguments: typeof args === 'object' && args !== null ? Object.fromEntries(Object.entries(args)) : undefined,
            data: text(field(part, 'data')),
            mimeType: text(field(part, 'mimeType')),
         };
      }),
   };
}

/** Tool call `part`'s label (`i`), as the calls standing in for it keep it. */
function label(part: Part): Record<string, unknown> {
   const i = part.arguments?.i;
   return typeof i === 'string' ? { i } : {};
}

/**
 * Tool call `part` as calls that only read: itself when it does, a shell command as SHELL
 * (under its own label), else a read of the file it names (`path`), if any; none when it names
 * a URL.
 */
function reading(part: Part): Call[] {
   if (!part.arguments || JSON.stringify(part.arguments).includes('://')) return [];
   if (READERS[part.name]) return [{ name: part.name, args: part.arguments }];
   const { path } = part.arguments;
   if (part.name === 'bash') return [{ name: 'bash', args: { ...label(part), command: SHELL } }];
   return typeof path === 'string' ? [{ name: 'read', args: { ...label(part), path } }] : [];
}

/** What the user typed in message `message`, as a composer takes it again: one line, trimmed. */
function typed(message: Message) {
   const said = message.parts.map(p => (p.type === 'text' ? p.text : '')).join(' ');
   // A leading `/`, `!` or `@` would start a command, a shell line or a file mention.
   const line = said.replace(/\s+/g, ' ').replace(/^[^\p{L}\p{N}]+/u, '');
   return line ? trim(line, TYPED) : PROMPT;
}

/** A turn streamed again: the prompt typed and the replies after it. */
interface Turn {
   prompt: string;
   replies: Reply[];
}

/** An image a streamed reply reads: blob `blob` of omp's store, copied as `file`. */
interface Image {
   blob: string;
   file: string;
}

/**
 * Session `session` (a file's text) rolled back by its last `replies` replies, or back to the reply
 * calling for its latest images when that is at most twice as far (keeping one reply at least):
 * the session without them (`history`), cut before the prompt starting the first when one does,
 * and them as turns (see the header), each but a turn's last calling a tool (FILLER when none of
 * its calls is kept), so omp goes on, and its last none, so it stops. A call whose result held
 * images reads them from `images`, where `wanted` must be copied.
 */
function rollBack(session: string, replies: number, images: string) {
   // A live session may be mid-write: its last line counts once its newline is there.
   const lines = session
      .slice(0, session.lastIndexOf('\n') + 1)
      .split('\n')
      .filter(line => line.trim() !== '');
   const messages = lines.map(line => messageOf(JSON.parse(line)));
   const answers = messages.flatMap((m, i) => (m?.role === 'assistant' ? [i] : []));
   // The images each call's result held, of those the blob store has, and the last result holding any.
   const shown = new Map<string, Part[]>();
   let pictured = -1;
   for (const [i, m] of messages.entries()) {
      const held = m?.role === 'toolResult' ? m.parts.filter(p => p.type === 'image' && existsSync(join(BLOBS, p.data.replace('blob:sha256:', '')))) : [];
      if (!m || held.length === 0) continue;
      shown.set(m.call, held);
      pictured = i;
   }
   // Further back to the reply that called for the latest images, when within twice as many.
   const since = pictured < 0 ? Infinity : answers.filter(at => at > pictured).length + 1;
   const back = since <= 2 * replies ? Math.max(replies, since) : replies;
   const first = answers[Math.max(1, answers.length - back)];
   if (first === undefined) throw new Error(`only ${answers.length} assistant messages`);
   let prompt = first - 1;
   while (prompt > 0 && !messages[prompt]) prompt--;
   const cut = messages[prompt]?.role === 'user' ? prompt : first;
   const wanted: Image[] = [];
   const turns: Turn[] = [];
   for (const m of messages.slice(cut)) {
      if (m?.role === 'user') turns.push({ prompt: typed(m), replies: [] });
      if (m?.role !== 'assistant') continue;
      const thinking = trim(m.parts.map(p => (p.type === 'thinking' ? p.thinking : '')).join('\n\n'), THINKING);
      const said = trim(m.parts.map(p => (p.type === 'text' ? p.text : '')).join('\n\n'), ANSWER);
      const tools = m.parts.flatMap(p => {
         if (p.type !== 'toolCall') return [];
         const held = shown.get(p.id);
         if (!held) return reading(p);
         // omp's transcript shows an eval's printed images (a read's go to the model only).
         const printed = held.map(image => {
            const blob = image.data.replace('blob:sha256:', '');
            const file = `${blob}.${IMAGE_TYPES[image.mimeType] ?? 'png'}`;
            wanted.push({ blob, file });
            return `(${JSON.stringify(join(images, file))}, ${JSON.stringify(image.mimeType)})`;
         });
         const code = [
            'import base64',
            `for path, mime in [${printed.join(', ')}]:`,
            '    with open(path, "rb") as f:',
            '        print({"type": "image", "mimeType": mime, "data": base64.b64encode(f.read()).decode()})',
         ].join('\n');
         const title = text(p.arguments?.title) || text(p.arguments?.i) || 'Images';
         return [{ name: 'eval', args: { ...label(p), language: 'py', title, code } }];
      });
      if (!thinking && !said && tools.length === 0) continue;
      if (turns.length === 0) turns.push({ prompt: PROMPT, replies: [] });
      const reply: Reply = { tools };
      if (thinking) reply.thinking = thinking;
      if (said) reply.text = said;
      turns.at(-1)?.replies.push(reply);
   }
   const kept = turns.filter(turn => turn.replies.length > 0);
   const seen = new Map<string, number>();
   for (const turn of kept) {
      // The model tells turns apart by their prompts.
      const n = (seen.get(turn.prompt) ?? 0) + 1;
      seen.set(turn.prompt, n);
      if (n > 1) turn.prompt = `${turn.prompt} (${n})`;
      for (const [i, reply] of turn.replies.entries()) {
         const last = i === turn.replies.length - 1;
         if (last) {
            delete reply.tools;
            reply.text ??= 'Done.';
         } else {
            if (!reply.tools?.length) reply.tools = [FILLER];
            if (reply.text) reply.text = trim(reply.text, TEXT);
         }
      }
   }
   return { history: `${lines.slice(0, cut).join('\n')}\n`, turns: kept, wanted };
}

/** The binaries capture and record run, from the options. */
function recordingTools(): Tools {
   const bin = resolve(option('--bin', join(ROOT, 'target', 'debug', 'aiden')));
   if (!existsSync(bin)) throw new Error(`no ${bin}: build it first (cargo build -p aiden) or pass --bin`);
   return { bin, omp: option('--omp', 'omp'), keep: args.includes('--keep') };
}

/**
 * Records omp session `session` (a file's text) rolled back by `replies` replies (`rollBack`) as
 * `dir`/NN-resume.jsonl and NN-turn.jsonl, resumed in `cwd` in a pane of `size`; what they hold.
 */
async function recordPane(nn: string, session: string, dir: string, { cwd, size, replies, tools }: { cwd: string; size: [number, number]; replies: number; tools: Tools }) {
   const name = `bench-${nn}`;
   const images = join(SCRATCH, name, 'images');
   const { history, turns, wanted } = rollBack(session, replies, images);
   const recipe: Recipe = {
      cwd,
      size,
      // Room for the whole resumed context: no compaction before the turns.
      contextWindow: 10_000_000,
      setup(_cwd, scratch, home) {
         writeFileSync(join(scratch, 'session.jsonl'), history);
         copyBlobs(history, home);
         mkdirSync(images, { recursive: true });
         for (const { blob, file } of wanted) cpSync(join(BLOBS, blob), join(images, file));
      },
      script: () => Object.fromEntries(turns.map(({ prompt, replies }) => [prompt, replies])),
      command: scratch => `--resume ${join(scratch, 'session.jsonl')} --model demo/demo`,
      async drive({ rig, send, finish, mark }) {
         await rig.settle(2500);
         if (rig.text().includes('"verb":"x"')) {
            await rig.ctl('shot', 'resume');
            throw new Error(`omp quit resuming it (its screen, with --keep: ${join(SCRATCH, name, 'shots', 'serve', 'resume.png')})`);
         }
         mark('resumed');
         for (const { prompt } of turns) {
            await send(prompt);
            await finish(prompt);
         }
         mark('done');
      },
   };
   const { text, marks } = await record(name, recipe, tools);
   const frame = (label: string) => marks.find(([l]) => l === label)?.[1] ?? 'none';
   const [resume, rest] = cutAt(text, frame('resumed'));
   const [turn] = cutAt(rest.join('\n'), frame('done'));
   writeFileSync(join(dir, `${nn}-resume.jsonl`), `${resume.join('\n')}\n`);
   writeFileSync(join(dir, `${nn}-turn.jsonl`), `${turn.join('\n')}\n`);
   const kb = (lines: string[]) => Math.round(lines.join('\n').length / 1024);
   const streamed = turns.reduce((n, t) => n + t.replies.length, 0);
   const seconds = Math.round(span(join(dir, `${nn}-turn.jsonl`)) / 1000);
   return `resume ${kb(resume)} KB; ${turns.length} prompts, ${streamed} replies, ${wanted.length} images in ${seconds} s`;
}

async function recordSessions() {
   const tools = recordingTools();
   const replies = whole('--replies', REPLIES);
   const valued = ['--bin', '--omp', '--replies'];
   const sessions = args.filter((arg, i) => !arg.startsWith('--') && !valued.includes(args[i - 1] ?? ''));
   if (sessions.length === 0) throw new Error('record takes omp session files');
   const bench = recordings('omp');
   rmSync(bench, { recursive: true, force: true });
   mkdirSync(bench, { recursive: true });
   for (const [i, session] of sessions.entries()) {
      const nn = String(i + 1).padStart(2, '0');
      const held = await recordPane(nn, readFileSync(session, 'utf8'), bench, { cwd: ROOT, size: [720, 880], replies, tools });
      console.log(`${nn} ${basename(session)}: ${held}`);
   }
   if (!tools.keep) rmSync(SCRATCH, { recursive: true, force: true });
}

/** The JSON Aiden's CLI (`aiden`, a command line) prints for `command`. */
function ternJson(aiden: string, ...command: string[]): unknown {
   const run = Bun.spawnSync([...aiden.split(' '), ...command], { stdout: 'pipe', stderr: 'pipe', timeout: 30_000 });
   if (run.exitCode !== 0) throw new Error(`${aiden} ${command.join(' ')}: ${run.stderr.toString().trim()}`);
   return JSON.parse(run.stdout.toString());
}

/** The window to capture into: --size, else the size of the window Aiden's `ctl stats` answers for. */
function windowSize(aiden: string): [number, number] {
   const given = /^(\d+)x(\d+)$/.exec(option('--size', ''));
   if (given) return [Number(given[1]), Number(given[2])];
   let viewport: unknown;
   try {
      viewport = field(ternJson(aiden, 'ctl', 'stats'), 'viewport');
   } catch {
      viewport = undefined;
   }
   const [w, h] = list(viewport);
   if (typeof w === 'number' && typeof h === 'number') return [Math.round(w), Math.round(h)];
   console.warn(`${aiden} ctl stats reached no window (outside a Aiden pane?): ${WINDOW.join('x')}; --size sets it`);
   return WINDOW;
}

async function capture() {
   const aiden = option('--aiden', process.env.AIDEN_EXE ?? 'aiden');
   const dir = resolve(option('--out', CAPTURE));
   const replies = whole('--replies', REPLIES);
   const tools = recordingTools();
   const size = windowSize(aiden);
   const shown = list(field(ternJson(aiden, 'ls', '--json'), 'sessions')).find(s => field(s, 'shown') === true);
   if (!shown) throw new Error(`${aiden} ls: no session shown in a window`);
   const panes = new Map(list(field(ternJson(aiden, 'inspect', '--json'), 'panes')).map(p => [field(p, 'pane'), p]));
   // Panes numbered in tab and reading order.
   const ids: number[] = [];
   const tabs = list(field(shown, 'tabs')).map(tab => {
      const root = treeOf(field(tab, 'splits'), id => ids.push(id) - 1);
      const focused = list(field(tab, 'blocks')).find(b => field(b, 'focused') === true);
      const focus = ids.indexOf(Number(field(focused, 'id')));
      return { root, focus: focus >= 0 ? focus : (leaves(root)[0] ?? 0) };
   });
   const active = list(field(shown, 'tabs')).findIndex(tab => field(tab, 'shown') === true);
   const blocks = new Map(list(field(shown, 'tabs')).flatMap(tab => list(field(tab, 'blocks')).map(b => [field(b, 'id'), b])));
   // Every pane as it is now, before the recordings (minutes) in which you go on working.
   const now = ids.map(id => {
      const pane = panes.get(id);
      const block = blocks.get(id);
      // A note or file block has no terminal: its slot stays an empty pane.
      if (field(block, 'live') === false) return { pane, title: `${text(field(block, 'title'))} (${text(field(block, 'file')) || 'no terminal'})`, session: '', screen: undefined };
      const file = text(field(pane, 'omp_session_file'));
      const screen = Bun.spawnSync([...aiden.split(' '), 'capture', String(id), '--ansi', '--scrollback'], { stdout: 'pipe', stderr: 'pipe' });
      if (screen.exitCode !== 0) throw new Error(`${aiden} capture ${id}: ${screen.stderr.toString().trim()}`);
      return {
         pane,
         title: text(field(pane, 'title')),
         session: file && existsSync(file) ? readFileSync(file, 'utf8') : '',
         // Printed as it is; a pane's lines end in CR LF.
         screen: screen.stdout.toString().replace(/\r?\n/g, '\r\n'),
      };
   });
   rmSync(dir, { recursive: true, force: true });
   mkdirSync(dir, { recursive: true });
   const captured: { title: string; play?: string; turn?: string }[] = [];
   const failed: string[] = [];
   for (const [i, { pane, title, session, screen }] of now.entries()) {
      const nn = String(i + 1).padStart(2, '0');
      if (session) {
         const cwd = text(field(pane, 'cwd'));
         const [w, h] = [Number(field(pane, 'width')), Number(field(pane, 'height'))];
         const at: [number, number] = w > 0 && h > 0 ? [w, h] : [720, 880];
         try {
            const held = await recordPane(nn, session, dir, { cwd: existsSync(cwd) ? cwd : ROOT, size: at, replies, tools });
            console.log(`${nn} ${title}: ${held}`);
            captured.push({ title, play: `${nn}-resume.jsonl`, turn: `${nn}-turn.jsonl` });
            continue;
         } catch (error) {
            failed.push(nn);
            console.warn(`${nn} ${title}: NOT RECORDED, ${error instanceof Error ? error.message : String(error)}; the pane plays its screen`);
         }
      }
      if (screen === undefined) {
         console.log(`${nn} ${title}: not a terminal, an empty pane stands in`);
         captured.push({ title });
         continue;
      }
      writeFileSync(join(dir, `${nn}-shell.jsonl`), `${JSON.stringify({ dir: 'out', verb: 'pty', body: screen })}\n`);
      console.log(`${nn} ${title}: screen and scrollback, ${Math.round(screen.length / 1024)} KB`);
      captured.push({ title, play: `${nn}-shell.jsonl` });
   }
   if (!tools.keep) rmSync(SCRATCH, { recursive: true, force: true });
   if (failed.length > 0) console.warn(`omp sessions not recorded: panes ${failed.join(', ')}; the scenario plays their screens`);
   const layout = { size, active: Math.max(0, active), tabs: tabs.map(({ root, focus }) => ({ splits: root, focus })), panes: captured };
   writeFileSync(join(dir, 'layout.json'), `${JSON.stringify(layout, null, 2)}\n`);
   const walk = { seed: 1, steps: 80, missions: false };
   writeScenario(captureLayout(dir, dir), join(dir, 'bench.txt'), walk, `--from ${shown(dir)} --seed ${walk.seed} --steps ${walk.steps}`);
}

/** A seeded PRNG (mulberry32): floats in [0, 1). */
function random(seed: number) {
   let state = seed >>> 0;
   return () => {
      state = (state + 0x6d2b79f5) >>> 0;
      let t = state;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4_294_967_296;
   };
}

/** A rectangle in window px. */
interface Rect {
   x: number;
   y: number;
   w: number;
   h: number;
}

/**
 * A tab's panes as Aiden's `aiden ls --json` spells its splits, a leaf naming a pane by its
 * number in the layout: a `Row` split puts `a` left of `b`, a `Column` one above it, `a` taking
 * `ratio` of the room.
 */
type Tree = { Leaf: number } | { Split: { axis: 'Row' | 'Column'; ratio: number; a: Tree; b: Tree } };

/** Splits `node` as `aiden ls --json` (or layout.json) spells them, its panes named by `pane(id)`. */
function treeOf(node: unknown, pane: (id: number) => number): Tree {
   const leaf = field(node, 'Leaf');
   if (typeof leaf === 'number') return { Leaf: pane(leaf) };
   const split = field(node, 'Split');
   if (split === undefined) throw new Error(`not a split: ${JSON.stringify(node)}`);
   const ratio = field(split, 'ratio');
   return {
      Split: {
         axis: field(split, 'axis') === 'Column' ? 'Column' : 'Row',
         ratio: typeof ratio === 'number' ? ratio : 0.5,
         a: treeOf(field(split, 'a'), pane),
         b: treeOf(field(split, 'b'), pane),
      },
   };
}

/** `node`'s panes in reading order: what `focus next|prev` walks, wrapping. */
function leaves(node: Tree): number[] {
   return 'Leaf' in node ? [node.Leaf] : [...leaves(node.Split.a), ...leaves(node.Split.b)];
}

/** Where each of `node`'s panes is when it fills `area`. */
function place(node: Tree, area: Rect, into = new Map<number, Rect>()) {
   if ('Leaf' in node) return into.set(node.Leaf, area);
   const { axis, ratio, a, b } = node.Split;
   if (axis === 'Row') {
      const w = area.w * ratio;
      place(a, { ...area, w }, into);
      place(b, { ...area, x: area.x + w, w: area.w - w }, into);
   } else {
      const h = area.h * ratio;
      place(a, { ...area, h }, into);
      place(b, { ...area, y: area.y + h, h: area.h - h }, into);
   }
   return into;
}

/**
 * Panes `panes` split the way Aiden picks a split's target: each new pane halves the largest
 * pane (the one opened last on ties, else the first in reading order) along its longer side
 * (right when square) in `area`.
 */
function tiling(panes: number[], area: Rect): Tree {
   const [head, ...rest] = panes;
   if (head === undefined) throw new Error('a tab of no panes');
   let root: Tree = { Leaf: head };
   let focus = head;
   const split = (node: Tree, target: number, by: Tree): Tree => {
      if ('Leaf' in node) return node.Leaf === target ? by : node;
      const { a, b } = node.Split;
      return { Split: { ...node.Split, a: split(a, target, by), b: split(b, target, by) } };
   };
   for (const pane of rest) {
      const rects = place(root, area);
      const size = (p: number) => (rects.get(p)?.w ?? 0) * (rects.get(p)?.h ?? 0);
      const largest = Math.max(...leaves(root).map(size));
      const target = size(focus) === largest ? focus : (leaves(root).find(p => size(p) === largest) ?? focus);
      const r = rects.get(target) ?? area;
      root = split(root, target, { Split: { axis: r.w >= r.h ? 'Row' : 'Column', ratio: 0.5, a: { Leaf: target }, b: { Leaf: pane } } });
      focus = pane;
   }
   return root;
}

/** A pane as a scenario plays it; paths from the scenario's directory, where Aiden runs it. */
interface Pane {
   /** What plays into it at once before the walk; none: it stays a fresh shell. */
   play?: string;
   /** What streams in at its recorded pace during the walk, and for how long (ms). */
   turn?: { file: string; ms: number };
}

/** A tab's splits and its focused pane. */
interface Tab {
   root: Tree;
   focus: number;
}

/** Tabs of panes in a window, as a scenario opens them. */
interface Layout {
   /** The window (px). */
   size: [number, number];
   /** The tab the walk starts in. */
   active: number;
   tabs: Tab[];
   panes: Pane[];
}

/** How long recording `file` takes at its recorded pace (ms). */
function span(file: string) {
   const times = readFileSync(file, 'utf8')
      .split('\n')
      .filter(line => line.trim() !== '')
      .map(line => recorded(line).t ?? 0);
   return (times.at(-1) ?? 0) - (times[0] ?? 0);
}

/** Pane playing `dir`/`play`, then streaming `dir`/`turn`, each if given, for a scenario in `base`. */
function paneOf(base: string, dir: string, play?: string, turn?: string): Pane {
   const pane: Pane = {};
   if (play) pane.play = relative(base, join(dir, play));
   if (turn) pane.turn = { file: relative(base, join(dir, turn)), ms: span(join(dir, turn)) };
   return pane;
}

/** $AIDEN_BENCH/omp/'s recordings in a WINDOW, `perTab` panes per tab (`tiling`), for a scenario in `base`. */
function benchLayout(perTab: number, base: string): Layout {
   const bench = recordings('omp');
   const panes = readdirSync(bench)
      .filter(file => /^\d+-resume\.jsonl$/.test(file))
      .sort()
      .map(file => paneOf(base, bench, file, file.replace('-resume', '-turn')));
   if (panes.length === 0) throw new Error(`no recordings in ${bench}: run record first`);
   const area = { x: 0, y: TAB_BAR, w: WINDOW[0], h: WINDOW[1] - TAB_BAR };
   const tabs: Tab[] = [];
   for (let first = 0; first < panes.length; first += perTab) {
      const members = Array.from({ length: Math.min(perTab, panes.length - first) }, (_, i) => first + i);
      tabs.push({ root: tiling(members, area), focus: members.at(-1) ?? first });
   }
   return { size: WINDOW, active: 0, tabs, panes };
}

/** The layout `capture` wrote to `dir`/layout.json, for a scenario in `base`. */
function captureLayout(dir: string, base: string): Layout {
   const file = join(dir, 'layout.json');
   if (!existsSync(file)) throw new Error(`no ${file}: run capture first`);
   const layout: unknown = JSON.parse(readFileSync(file, 'utf8'));
   const [w, h] = list(field(layout, 'size'));
   return {
      size: [Number(w), Number(h)],
      active: Number(field(layout, 'active')),
      tabs: list(field(layout, 'tabs')).map(tab => ({ root: treeOf(field(tab, 'splits'), n => n), focus: Number(field(tab, 'focus')) })),
      panes: list(field(layout, 'panes')).map(p => paneOf(base, dir, text(field(p, 'play')), text(field(p, 'turn')))),
   };
}

/** A tab once opened: its panes in reading order, where they are, and the focus's place in that order. */
interface Opened {
   order: number[];
   rects: Map<number, Rect>;
   focus: number;
}

/**
 * Opens `tab` in the active tab (one pane) as `out`'s commands: its splits (`split right|down`
 * on the focused pane; the new pane, after it in reading order, takes the focus), their ratios
 * (`resize-pane`), each pane's first recording, then its focus.
 */
function open({ root, focus }: Tab, panes: Pane[], area: Rect, out: string[]): Opened {
   /** A pane being opened, which `grow` names once it reaches a leaf. */
   interface Slot {
      pane: number;
   }
   const order: Slot[] = [{ pane: -1 }];
   let at = order[0] ?? { pane: -1 };
   const slots = new Map<number, Slot>();
   const go = (slot: Slot | undefined) => {
      if (!slot) return;
      const by = order.indexOf(slot) - order.indexOf(at);
      for (let i = 0; i < Math.abs(by); i++) out.push(by > 0 ? 'focus next' : 'focus prev');
      at = slot;
   };
   const grow = (node: Tree, slot: Slot) => {
      if ('Leaf' in node) {
         slot.pane = node.Leaf;
         slots.set(node.Leaf, slot);
         return;
      }
      go(slot);
      out.push(node.Split.axis === 'Row' ? 'split right' : 'split down');
      const fresh = { pane: -1 };
      order.splice(order.indexOf(slot) + 1, 0, fresh);
      at = fresh;
      grow(node.Split.b, fresh);
      grow(node.Split.a, slot);
   };
   grow(root, at);
   // `resize-pane` moves the deepest split along its axis above the focused pane: a pane under
   // only splits across it.
   const lever = (node: Tree, axis: string): number | undefined => {
      if ('Leaf' in node) return node.Leaf;
      return node.Split.axis === axis ? undefined : (lever(node.Split.a, axis) ?? lever(node.Split.b, axis));
   };
   const ratios = (node: Tree) => {
      if ('Leaf' in node) return;
      const { axis, ratio, a, b } = node.Split;
      const steps = Math.round((ratio - 0.5) / RESIZE_STEP);
      const pane = lever(a, axis) ?? lever(b, axis);
      if (steps !== 0 && pane !== undefined) {
         go(slots.get(pane));
         const dir = axis === 'Row' ? (steps > 0 ? 'right' : 'left') : steps > 0 ? 'down' : 'up';
         for (let i = 0; i < Math.abs(steps); i++) out.push(`resize-pane ${dir}`);
      }
      ratios(a);
      ratios(b);
   };
   ratios(root);
   for (const slot of order) {
      const play = panes[slot.pane]?.play;
      if (!play) continue;
      go(slot);
      out.push(`surface-play "${play}"`);
   }
   go(slots.get(focus));
   return { order: order.map(slot => slot.pane), rects: place(root, area), focus: order.indexOf(at) };
}

/** What a scenario's walk does. */
interface Walk {
   seed: number;
   steps: number;
   missions: boolean;
}

/** Writes to `file` the scenario opening `layout`, then walking it (see the header); `flags` regenerate it. */
function writeScenario(layout: Layout, file: string, { seed, steps, missions }: Walk, flags: string) {
   const [width, height] = layout.size;
   const area = { x: 0, y: TAB_BAR, w: width, h: height - TAB_BAR };
   const turns = layout.panes.flatMap((pane, i) => (pane.turn ? [i] : []));
   if (steps * 0.75 < turns.length) throw new Error(`--steps: at least ${Math.ceil(turns.length / 0.75)} for ${turns.length} turns`);
   const out = [
      `# Generated by \`bun tools/aiden/omp-bench.ts scenario ${flags}\`: ${layout.panes.length} panes`,
      `# (${turns.length} omp sessions) in ${layout.tabs.length} tabs at ${width}×${height}; frames are timed from \`perf on\`.`,
      `# Run it with \`bun tools/aiden/omp-bench.ts run --scenario ${shown(file)}\`.`,
      'ready',
      `size ${width} ${height}`,
   ];
   const tabs = layout.tabs.map((tab, i) => {
      if (i > 0) out.push('tab new');
      return open(tab, layout.panes, area, out);
   });
   const tabOf = new Map(tabs.flatMap(({ order }, tab) => order.map(pane => [pane, tab])));
   const roll = random(seed);
   const pick = (n: number) => Math.floor(roll() * n);
   let tab = tabs.length - 1;
   let clock = 0;
   const wait = (ms: number) => {
      out.push(`wait ${ms}`);
      clock += ms;
   };
   const goTab = (to: number) => {
      if (to !== tab) out.push(`tab ${to + 1}`);
      tab = to;
   };
   /** Moves the focus `by` panes along the active tab's reading order, wrapping. */
   const step = (by: number) => {
      const opened = tabs[tab];
      if (!opened) return;
      const n = opened.order.length;
      for (let i = 0; i < Math.abs(by); i++) out.push(by > 0 ? 'focus next' : 'focus prev');
      opened.focus = (((opened.focus + by) % n) + n) % n;
   };
   /** A trackpad flick at the pointer: fingers speeding up, then momentum dying away; `sign` -1 scrolls back. */
   const flick = (sign: number) => {
      const peak = 30 + pick(60);
      const strokes = 6 + pick(14);
      for (let i = 0; i < strokes; i++) {
         out.push(`wheel 0 ${sign * Math.round((peak * Math.min(i + 1, 4)) / 4)} phase ${i === 0 ? 'began' : 'changed'}`);
         wait(8);
      }
      out.push('wheel 0 0 phase ended');
      for (let v = peak, i = 0; v >= 2; v *= 0.9, i++) {
         out.push(`wheel 0 ${sign * Math.round(v)} momentum ${i === 0 ? 'began' : 'changed'}`);
         wait(8);
      }
      out.push('wheel 0 0 momentum ended');
   };
   goTab(layout.active);
   wait(1000);
   out.push('perf on');

   // The turns start over the first three quarters of the walk, in a seeded order.
   const starts = new Map(
      turns
         .map(pane => ({ pane, key: roll() }))
         .sort((a, b) => a.key - b.key)
         .map(({ pane }, i) => [Math.floor(((i + 0.5) * steps * 0.75) / turns.length), pane]),
   );
   // Mission Control opens on steps spread over the walk, none of them starting a turn.
   const opens = new Set<number>();
   for (let k = 0; missions && k < MISSIONS; k++) {
      let at = Math.floor(steps * (0.2 + (0.7 * k) / MISSIONS));
      while (starts.has(at) || opens.has(at)) at++;
      opens.add(at);
   }
   let end = 0;
   for (let n = 0; n < steps || clock < end; n++) {
      const turn = starts.get(n);
      const opened = tabs[tab];
      const panes = opened?.order.length ?? 1;
      const action = roll();
      if (turn !== undefined) {
         goTab(tabOf.get(turn) ?? tab);
         const into = tabs[tab];
         if (into) {
            const n = into.order.length;
            const ahead = (into.order.indexOf(turn) - into.focus + n) % n;
            step(ahead * 2 <= n ? ahead : ahead - n);
         }
         out.push(`surface-play "${layout.panes[turn]?.turn?.file}" paced`);
         end = Math.max(end, clock + (layout.panes[turn]?.turn?.ms ?? 0));
      } else if (opens.has(n)) {
         out.push('peek mission');
         wait(MISSION_MS);
         out.push('peek close');
      } else if (action < 0.18 && tabs.length > 1) {
         goTab((tab + 1 + pick(tabs.length - 1)) % tabs.length);
      } else if (action < 0.26 && tabs.length > 2) {
         // Flipping through tabs one after another.
         const by = roll() < 0.5 ? 1 : -1;
         for (let k = 2 + pick(4); k > 0; k--) {
            out.push(by > 0 ? 'tab next' : 'tab prev');
            tab = (tab + by + tabs.length) % tabs.length;
            wait(100 + pick(200));
         }
      } else if (action < 0.36 && panes > 1) {
         step(roll() < 0.5 ? 1 : -1);
      } else if (action < 0.46) {
         out.push(`scroll ${roll() < 0.5 ? 1_000_000 : -1_000_000}`);
      } else if (action < 0.56) {
         // Paging through the focused pane, mostly back.
         const by = (roll() < 0.7 ? 1 : -1) * (20 + pick(40));
         for (let k = 3 + pick(6); k > 0; k--) {
            out.push(`scroll ${by}`);
            wait(60 + pick(100));
         }
      } else {
         // Reading a pane's transcript flick by flick, mostly back.
         const { x, y, w, h } = opened?.rects.get(opened.order[pick(panes)] ?? -1) ?? area;
         out.push(`move ${Math.round(x + w / 2)} ${Math.round(y + h / 2)}`);
         const sign = roll() < 0.65 ? -1 : 1;
         for (let k = 1 + pick(4); k > 0; k--) {
            flick(sign);
            wait(150 + pick(450));
         }
      }
      wait(150 + pick(750));
   }
   wait(1500);
   writeFileSync(file, `${out.join('\n')}\n`);
   console.log(`${file}: ${out.length} lines, ${layout.panes.length} panes, walk ${Math.round(clock / 1000)} s`);
}

function scenario() {
   const from = args.includes('--from') ? resolve(option('--from', '')) : undefined;
   const perTab = Number(option('--panes-per-tab', '3'));
   if (!Number.isInteger(perTab) || perTab < 2 || perTab > 8) throw new Error('--panes-per-tab takes 2 to 8');
   const walk = { seed: whole('--seed', 1, 0), steps: whole('--steps', 80), missions: args.includes('--mission-control') };
   const fallback = from ? join(from, 'bench.txt') : recordings('omp', 'bench.txt');
   const file = resolve(option('--out', fallback));
   const flags = [`--seed ${walk.seed}`, `--steps ${walk.steps}`];
   if (from) flags.unshift(`--from ${shown(from)}`);
   else if (perTab !== 3) flags.push(`--panes-per-tab ${perTab}`);
   if (walk.missions) flags.push('--mission-control');
   if (file !== fallback) flags.push(`--out ${shown(file)}`);
   const base = dirname(file);
   writeScenario(from ? captureLayout(from, base) : benchLayout(perTab, base), file, walk, flags.join(' '));
}

/** Held modifiers as a recording's `input.jsonl` spells them. */
type Mods = Record<string, boolean> | undefined;

/** An event of a recording's `input.jsonl` (app/aiden/src/record.rs), as far as the replay reads it. */
interface Input {
   t: number;
   kind: string;
   pos?: [number, number];
   button?: string;
   dx?: number;
   dy?: number;
   precise?: boolean;
   phase?: string;
   momentum?: string;
   mods?: Mods;
   key?: string;
   code?: string;
   down?: boolean;
   text?: string;
   on?: boolean;
   dark?: boolean;
   w?: number;
   h?: number;
   scale?: number;
}

/** The scenario words for held modifiers `mods`, as `wheel` takes them. */
function modWords(mods: Mods) {
   const words = [];
   if (mods?.secondary) words.push('ctrl');
   if (mods?.primary) words.push('meta');
   if (mods?.alt) words.push('alt');
   if (mods?.shift) words.push('shift');
   return words.map(w => ` ${w}`).join('');
}

/** Modifier keys by their `code`, as a combo names them. */
const MODIFIER_KEYS: Record<string, string> = {
   ShiftLeft: 'Shift',
   ShiftRight: 'Shift',
   ControlLeft: 'Control',
   ControlRight: 'Control',
   AltLeft: 'Alt',
   AltRight: 'AltRight',
   MetaLeft: 'Meta',
   MetaRight: 'Meta',
};
/** Named keys by their `Key` debug text, as a combo names them. */
const NAMED_KEYS: Record<string, string> = {
   Enter: 'Enter',
   Escape: 'Escape',
   Tab: 'Tab',
   Backspace: 'Backspace',
   Delete: 'Delete',
   Left: 'ArrowLeft',
   Right: 'ArrowRight',
   Up: 'ArrowUp',
   Down: 'ArrowDown',
   Home: 'Home',
   End: 'End',
   PageUp: 'PageUp',
   PageDown: 'PageDown',
   Space: 'Space',
};

/** A `Key` debug text's character (`Char('a')`, `Char('\'')`, `Char('\u{1b}')`). */
function keyChar(key: string) {
   const m = /^Char\('(.*)'\)$/.exec(key);
   if (!m?.[1]) return undefined;
   const body = m[1];
   const code = /^\\u\{([0-9a-f]+)\}$/.exec(body);
   if (code?.[1]) return String.fromCodePoint(Number.parseInt(code[1], 16));
   const escaped: Record<string, string> = { "\\'": "'", '\\"': '"', '\\\\': '\\', '\\n': '\n', '\\t': '\t', '\\r': '\r', '\\0': '\0' };
   return escaped[body] ?? body;
}

/**
 * Key event `e` as a `keydown`/`keyup` combo; `undefined` for a character typed with no
 * shortcut modifier (its `text` event types it) and for keys a combo cannot name.
 */
function keyCombo(e: Input) {
   const modifier = MODIFIER_KEYS[e.code ?? ''];
   if (modifier) return modifier;
   const ch = keyChar(e.key ?? '');
   const shortcut = e.mods?.primary || e.mods?.secondary || e.mods?.alt;
   const name = ch === undefined ? NAMED_KEYS[e.key ?? ''] : shortcut && ch.trim() ? ch : undefined;
   const fn = /^F\((\d+)\)$/.exec(e.key ?? '')?.[1];
   const key = name ?? (fn ? `F${fn}` : undefined);
   if (!key) return undefined;
   const mods = [e.mods?.primary && 'Meta', e.mods?.secondary && 'Control', e.mods?.alt && (e.mods?.alt_right ? 'AltRight' : 'Alt'), e.mods?.shift && ch === undefined && 'Shift'];
   return [...mods.filter(Boolean), key].join('+');
}

/** Input event `e` as scenario lines; `undefined` for a kind the scenario has no line for. */
function inputLines(e: Input, held: Set<string>): string[] | undefined {
   const [x, y] = (e.pos ?? [0, 0]).map(v => Math.round(v * 100) / 100);
   const phase = (p: string | undefined) => (p && p !== 'None' ? p.toLowerCase() : undefined);
   switch (e.kind) {
      case 'pointer-move':
         return [`move ${x} ${y}`];
      case 'pointer-down':
         // Other buttons play as a click when they come up.
         if (e.button === 'Primary') return [`down ${x} ${y}`];
         held.add(e.button ?? '');
         return [];
      case 'pointer-up':
         if (e.button === 'Primary') return [`up ${x} ${y}`];
         if (!held.delete(e.button ?? '')) return [];
         return [`click ${x} ${y} ${e.button === 'Secondary' ? 'right' : 'middle'}`];
      case 'scroll': {
         const p = phase(e.phase);
         const m = phase(e.momentum);
         return [`wheel ${e.dx} ${e.dy}${modWords(e.mods)}${p ? ` phase ${p}` : ''}${m ? ` momentum ${m}` : ''}${e.precise ? '' : ' lines'}`];
      }
      case 'key': {
         const combo = keyCombo(e);
         return combo ? [`${e.down ? 'keydown' : 'keyup'} ${combo}`] : [];
      }
      case 'text':
         return [`type ${quote(e.text ?? '')}`];
      case 'preedit':
         return [`preedit ${quote(e.text ?? '')}`];
      case 'window-focus':
         return [`window-focus ${e.on ? 'on' : 'off'}`];
      case 'appearance':
         return [`appearance ${e.dark ? 'dark' : 'light'}`];
      case 'resized':
         return [`size ${e.w} ${e.h} ${e.scale}`];
      default:
         return undefined;
   }
}

/**
 * Unpacks the recording replay scenario `scenario` plays (`session-replay "DIR"`, DIR from the
 * scenario's directory) when DIR holds none, from DIR's archive beside the scenario
 * (`<name of DIR>.tar.xz`).
 */
function unpack(scenario: string) {
   const given = /^session-replay "(.+)"$/m.exec(readFileSync(scenario, 'utf8'))?.[1];
   if (!given) return;
   const dir = resolve(dirname(scenario), given);
   const archive = join(dirname(scenario), `${basename(dir)}.tar.xz`);
   if (existsSync(join(dir, 'meta.json')) || !existsSync(archive)) return;
   mkdirSync(dirname(dir), { recursive: true });
   const untar = Bun.spawnSync(['tar', '-xJf', archive, '-C', dirname(dir)], { stderr: 'pipe' });
   if (untar.exitCode !== 0) throw new Error(`tar -xJf ${archive}: ${untar.stderr.toString().trim()}`);
   console.log(`unpacked ${shown(archive)} into ${shown(dir)}`);
}

/** When the last daemon reply of recording `dir`'s `frames.bin` came (ms since the start). */
function lastReply(dir: string) {
   const bin = new Uint8Array(readFileSync(join(dir, 'frames.bin')));
   const view = new DataView(bin.buffer, bin.byteOffset, bin.byteLength);
   let last = 0;
   for (let at = 4; at + 21 <= bin.length; at += 21 + view.getUint32(at + 17, true)) {
      if (bin[at + 16] === 0) last = Number(view.getBigUint64(at, true)) / 1000;
   }
   return last;
}

function writeReplay() {
   const given = args.find(arg => !arg.startsWith('--') && args[args.indexOf(arg) - 1] !== '--out');
   if (!given) throw new Error('replay takes a `aiden record` recording directory');
   const dir = resolve(given);
   const file = resolve(option('--out', join(dir, 'replay.txt')));
   const meta: unknown = JSON.parse(readFileSync(join(dir, 'meta.json'), 'utf8'));
   const window = field(meta, 'window');
   const [w, h] = list(field(window, 'viewport'));
   const scale = Number(field(window, 'scale') ?? 1);
   const settings = file.replace(/\.txt$/, '.settings.json');
   writeFileSync(settings, `${JSON.stringify(field(window, 'settings') ?? {}, null, 2)}\n`);
   const events: Input[] = readFileSync(join(dir, 'input.jsonl'), 'utf8')
      .split('\n')
      .filter(line => line.trim() !== '')
      .map(line => JSON.parse(line));
   const run = shown(file);
   const flags = file === join(dir, 'replay.txt') ? '' : ` --out ${run}`;
   const out = [
      `# Generated by \`bun tools/aiden/omp-bench.ts replay ${shown(dir)}${flags}\`: the recording's`,
      `# hosts and their replies, then its ${events.length} input events at their times. Run it with`,
      `# \`bun tools/aiden/omp-bench.ts run --scenario ${run}\` (its settings: ${basename(settings)}).`,
      'ready',
      `size ${w} ${h} ${scale}`,
      // From the scenario's directory, where Aiden runs.
      `session-replay ${quote(relative(dirname(file), dir) || '.')}`,
      'perf on',
   ];
   let clock = 0;
   const skipped = new Map<string, number>();
   const held = new Set<string>();
   for (const e of events.sort((a, b) => a.t - b.t)) {
      const lines = inputLines(e, held);
      if (!lines) {
         skipped.set(e.kind, (skipped.get(e.kind) ?? 0) + 1);
         continue;
      }
      if (lines.length === 0) continue;
      const at = e.t / 1000;
      if (at - clock >= 0.1) out.push(`wait ${(at - clock).toFixed(1)}`);
      clock = Math.max(clock, at);
      out.push(...lines);
   }
   out.push(`wait ${Math.ceil(Math.max(0, lastReply(dir) - clock)) + 1000}`);
   writeFileSync(file, `${out.join('\n')}\n`);
   const left = [...skipped].map(([kind, n]) => `${n} ${kind}`).join(', ');
   console.log(`${file}: ${out.length} lines over ${Math.round(clock / 1000)} s${left ? `; no scenario line for ${left}` : ''}`);
   console.log(`run it: bun tools/aiden/omp-bench.ts run --scenario ${run}`);
}

/** The p50/p95/max of perf summary stat `stat`, as a table row's cells. */
function cells(stat: unknown) {
   return ['p50', 'p95', 'max']
      .map(key => {
         const value = field(stat, key);
         return (typeof value === 'number' ? value.toFixed(2) : '-').padStart(7);
      })
      .join(' ');
}

async function runScenario() {
   const live = args.includes('--live');
   const profile = args.includes('--profile');
   // Absolute: Aiden runs in the scenario's directory.
   const bin = resolve(option('--bin', join(ROOT, 'target', 'release', 'aiden')));
   if (!existsSync(bin)) throw new Error(`no ${bin}: build it first (cargo build --release -p aiden) or pass --bin`);
   const scenario = resolve(args.includes('--scenario') ? option('--scenario', '') : recordings('session', 'replay.txt'));
   if (!existsSync(scenario)) throw new Error(`no ${scenario}: run scenario or replay first`);
   unpack(scenario);
   const dir = mkdtempSync(join(tmpdir(), 'aiden-omp-bench-'));
   const control = join(dir, 'control.sock');
   const daemon = join(dir, 'daemon.sock');
   // Default settings, no remote hosts, plugins or release notes of the user's (they open tabs of
   // their own); AIDEN_PERF would print reports to stderr mid-run.
   const { AIDEN_PERF: _printed, ...inherited } = process.env;
   const env = { ...inherited, AIDEN_DAEMON_SOCKET: daemon, AIDEN_CONFIG_DIR: join(dir, 'config') };
   const beside = scenario.replace(/\.txt$/, '.settings.json');
   const settings = option('--settings', existsSync(beside) ? beside : '');
   if (settings) {
      mkdirSync(join(dir, 'config'), { recursive: true });
      cpSync(resolve(settings), join(dir, 'config', 'settings.json'));
   }
   const launch = live ? [bin, '--control', control] : [bin, 'serve', '--control', control, '--out', join(dir, 'shots')];
   // Its stderr echoes every command; kept for a failure's report.
   const log = join(dir, 'aiden.log');
   const aiden = Bun.spawn(launch, { cwd: dirname(scenario), env, stdout: 'ignore', stderr: Bun.file(log) });
   const ctl = (...command: string[]) => Bun.spawnSync([bin, 'ctl', '--control', control, ...command], { env, stderr: 'inherit' });
   try {
      for (let i = 0; i < 300 && !existsSync(control); i++) await Bun.sleep(100);
      if (!existsSync(control)) throw new Error('Aiden never opened its control endpoint');
      const mode = live ? 'live' : 'headless';
      const results = join(ROOT, 'target', 'bench');
      mkdirSync(results, { recursive: true });
      const stem = join(results, `omp-${mode}-${new Date().toISOString().replace(/[:.]/g, '-')}`);
      const started = performance.now();
      // The scenario, each line after the previous reply; `sample` (--profile) starts once its
      // `perf on` is answered and stops when it ends.
      const played = Bun.spawn([bin, 'ctl', '--control', control, '--file', scenario], { env, stdout: 'pipe', stderr: 'inherit' });
      let output = '';
      let sampler: Subprocess | undefined;
      for await (const chunk of played.stdout.pipeThrough(new TextDecoderStream())) {
         output += chunk;
         if (profile && !sampler && output.includes('> perf on\n')) {
            const sample = ['sample', String(aiden.pid), '3600', '1', '-mayDie', '-file', `${stem}.sample.txt`];
            sampler = Bun.spawn(sample, { stdout: 'ignore', stderr: 'ignore' });
         }
      }
      const failed = (await played.exited) !== 0;
      sampler?.kill('SIGINT');
      await sampler?.exited;
      if (failed) {
         const tail = (text: string) => text.trimEnd().split('\n').slice(-6).join('\n');
         throw new Error(`the scenario failed:\n${tail(output)}\n${tail(readFileSync(log, 'utf8'))}`);
      }
      const seconds = (performance.now() - started) / 1000;
      const summary: unknown = JSON.parse(ctl('perf').stdout.toString());
      if (field(summary, 'ok') !== true) throw new Error(`perf: ${JSON.stringify(summary)}`);
      const file = `${stem}.json`;
      writeFileSync(file, `${JSON.stringify(summary, null, 2)}\n`);
      const count = (key: string) => {
         const value = field(summary, key);
         return value === undefined ? '-' : String(value);
      };
      console.log(`${basename(scenario)} ${mode}: ${count('frames')} frames in ${count('seconds')} s (scenario ${seconds.toFixed(1)} s)`);
      console.log(`dropped ${count('dropped')}, CPU over budget ${count('cpuOverBudget')}, GPU over budget ${count('gpuOverBudget')} (${count('refreshHz')} Hz)`);
      console.log(`full redraws ${count('fullRedraws')}, side renders ${count('sideRenders')} (targets created ${count('sideTargetsCreated')})`);
      const tables: [string, string[]][] = [
         ['ms', ['cpu', 'app', 'input', 'tick', 'update', 'style', 'layout', 'paint', 'plan', 'fragments', 'encode', 'present', 'gpu', 'gap']],
         ['per frame', ['restyled', 'laidOut', 'emitted', 'flushes', 'canvases', 'fragmentsRecorded', 'fragmentsReused']],
      ];
      for (const [unit, stats] of tables) {
         console.log(`${''.padEnd(18)}${'p50'.padStart(7)} ${'p95'.padStart(7)} ${'max'.padStart(7)}  (${unit})`);
         for (const stat of stats) console.log(`${stat.padEnd(18)}${cells(field(summary, stat))}`);
      }
      console.log(file);
      if (sampler) {
         // `(in <binary>)` marks Aiden's own functions; waits and system code are left out.
         const report = readFileSync(`${stem}.sample.txt`, 'utf8');
         const hottest = (report.split('Sort by top of stack')[1] ?? '')
            .split('\n')
            .filter(line => line.includes(`(in ${basename(bin)})`))
            .slice(0, 15);
         console.log('hottest Aiden functions (samples on top of the stack):');
         for (const line of hottest) console.log(`   ${line.trim()}`);
         console.log(`${stem}.sample.txt`);
      }
   } finally {
      ctl('quit');
      await Promise.race([aiden.exited, Bun.sleep(10_000)]);
      aiden.kill();
      Bun.spawnSync(['pkill', '-f', `daemon --socket ${daemon}`]);
      rmSync(dir, { recursive: true, force: true });
   }
}

if (command === 'capture') await capture();
else if (command === 'record') await recordSessions();
else if (command === 'scenario') scenario();
else if (command === 'replay') writeReplay();
else if (command === 'run') await runScenario();
else throw new Error('omp-bench takes capture, record SESSION..., scenario, replay DIR or run (see the header)');
