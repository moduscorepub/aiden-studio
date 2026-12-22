// Records omp's TSP output in a headless Aiden: the fake model, the Aiden rig and the recipe
// runner behind tools/aiden/record-omp.ts (the goldens' fixtures) and tools/aiden/omp-bench.ts
// (the benchmark's sessions).
//
// omp speaks TSP only when its terminal does, so every recipe runs it in a headless Aiden
// (`aiden serve`), typing into the pane over the control socket the way a user would; omp logs
// what it writes to the terminal (`PI_TUI_WRITE_LOG`) and `TspLog` turns that into the recording.
// Nothing of the user's leaks in: Aiden starts panes from a fresh login's environment
// (lib/login/src/env.rs), so the shell reads its config from an empty ZDOTDIR and omp
// gets its environment on its command line: a fresh HOME (so omp's agent dir, settings, themes,
// sessions and auth are empty, and git reads no user config), Aiden's fresh config dir, PATH and
// locale. Scripted turns talk to a local fake model, provider `demo`, model `demo` "Demo Model"
// (OpenAI-compatible streaming chat completions served here; each recipe scripts its replies per
// prompt: thinking, text, tool calls). The scratch state in /tmp/omp-rec/<name> (Aiden's control
// socket, the raw recording, the model's request log) is removed afterwards unless `keep`.
import {
   appendFileSync,
   closeSync,
   cpSync,
   existsSync,
   mkdirSync,
   openSync,
   readdirSync,
   readFileSync,
   readSync,
   rmSync,
   statSync,
   writeFileSync,
} from 'node:fs';
import type { Server, Subprocess } from 'bun';
import { join } from 'node:path';

export const ROOT = join(import.meta.dir, '..', '..');
export const AIDEN_DIR = join(ROOT, 'app', 'aiden');
export const SCRATCH = '/tmp/omp-rec';

// ---------------------------------------------------------------------------------------------
// The fake model

/** A tool call a scripted reply makes. */
export interface Call {
   name: string;
   args: Record<string, unknown>;
}

/** One scripted model reply: optional thinking, then text, then tool calls; or a failed request. */
export interface Reply {
   thinking?: string;
   text?: string;
   tools?: Call[];
   /** The request fails instead: HTTP `status` with an OpenAI error body of `message` and `type`. */
   error?: { status: number; message: string; type: string };
}

/** Replies per prompt: the nth reply answers the nth request after that user message. */
export type Script = Record<string, Reply[]>;

/** One chat-completions message as omp sends it. */
interface Message {
   role: string;
   content?: unknown;
}

const TITLE_PROMPT = 'word title';

/** A message's text (string content or its text parts). */
function textOf(message: Message) {
   if (typeof message.content === 'string') return message.content;
   if (!Array.isArray(message.content)) return '';
   return message.content.map(part => (typeof part?.text === 'string' ? part.text : '')).join('');
}

/** `text` cut at a word boundary to about `max` characters. */
export function trim(text: string, max: number) {
   const clean = text.trim();
   if (clean.length <= max) return clean;
   const cut = clean.slice(0, max);
   return `${cut.slice(0, Math.max(cut.lastIndexOf(' '), max / 2))}…`;
}

/** Splits `text` into the pieces a model streams: a few words each, whitespace kept. */
function pieces(text: string) {
   const words = text.match(/\S+\s*|\s+/g) ?? [];
   const out: string[] = [];
   for (let i = 0; i < words.length; i += 3) out.push(words.slice(i, i + 3).join(''));
   return out;
}

/** A local model server omp's providers point at instead of a real one: `Model`, or a recipe's own. */
export interface ModelServer {
   /** Points omp home `home` at the server (its `models.yml`). */
   install(home: string): void;
   /** Waits until every reply scripted for `prompt` has been streamed. */
   finished(prompt: string): Promise<void>;
   stop(): void;
}

/**
 * An OpenAI-compatible `POST /v1/chat/completions` server answering from a script. A
 * session-title request gets `title`; any other request is matched to the last user message
 * holding one of the script's prompts and answered with the reply for the number of assistant
 * turns since it. Streams a piece every `pace` ms (default 35). Every request is appended to
 * `log`. omp sees it as provider `demo`, model `demo` ("Demo Model"), with a context window of
 * `contextWindow` tokens (default 200 000), a reasoning model when `reasoning`. `providers`
 * adds providers of a recipe's own to omp's models.yml; a model list asked for under
 * `<url>/slow/` never comes (discovery still in flight).
 */
export class Model implements ModelServer {
   readonly #script: Script;
   readonly #title: string;
   readonly #log: string;
   readonly #pace: number;
   readonly #contextWindow: number;
   readonly #reasoning: boolean;
   readonly #providers: ((url: string) => string) | undefined;
   readonly #server: Server<undefined>;
   /** Replies streamed to the end, per prompt. */
   readonly #served = new Map<string, number>();
   #calls = 0;
   #first: number | undefined;

   constructor(
      script: Script,
      title: string,
      log: string,
      {
         pace = 35,
         contextWindow = 200_000,
         reasoning = false,
         providers,
      }: { pace?: number; contextWindow?: number; reasoning?: boolean; providers?: (url: string) => string } = {},
   ) {
      this.#script = script;
      this.#title = title;
      this.#log = log;
      this.#pace = pace;
      this.#contextWindow = contextWindow;
      this.#reasoning = reasoning;
      this.#providers = providers;
      this.#server = Bun.serve({ hostname: '127.0.0.1', port: 0, fetch: request => this.#fetch(request) });
   }

   get url() {
      return `http://127.0.0.1:${this.#server.port}/v1`;
   }

   /** When the first chat request arrived (`performance.now()`), once one has. */
   get firstRequest() {
      return this.#first;
   }

   stop() {
      this.#server.stop(true);
   }

   install(home: string) {
      writeFileSync(
         join(home, '.omp', 'agent', 'models.yml'),
         [
            'providers:',
            '  demo:',
            `    baseUrl: ${this.url}`,
            '    api: openai-completions',
            '    auth: none',
            '    models:',
            '      - id: demo',
            '        name: Demo Model',
            `        reasoning: ${this.#reasoning}`,
            '        input: [text]',
            `        contextWindow: ${this.#contextWindow}`,
            '        maxTokens: 16384',
            '        cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 }',
            this.#providers?.(this.url.replace(/\/v1$/, '')) ?? '',
         ].join('\n'),
      );
   }

   /** Waits until every reply scripted for `prompt` has been streamed; throws once none has for `ms`. */
   async finished(prompt: string, ms = 60_000) {
      const want = this.#script[prompt]?.length ?? 0;
      let served = -1;
      let since = Date.now();
      for (;; await Bun.sleep(50)) {
         const now = this.#served.get(prompt) ?? 0;
         if (now >= want) return;
         if (now !== served) {
            served = now;
            since = Date.now();
         } else if (Date.now() - since >= ms) {
            throw new Error(`model: "${prompt}" got ${now} of ${want} replies`);
         }
      }
   }

   async #fetch(request: Request) {
      const url = new URL(request.url);
      if (url.pathname.startsWith('/slow/')) return new Promise<Response>(() => {});
      if (request.method === 'GET' && url.pathname.endsWith('/models')) {
         return Response.json({ object: 'list', data: [{ id: 'demo', object: 'model', owned_by: 'demo' }] });
      }
      if (request.method !== 'POST' || !url.pathname.endsWith('/chat/completions')) {
         return new Response('not found', { status: 404 });
      }
      this.#first ??= performance.now();
      const body = (await request.json()) as { messages: Message[] };
      appendFileSync(this.#log, `${JSON.stringify(body)}\n`);
      const messages = body.messages ?? [];
      const system = messages.filter(m => m.role === 'system' || m.role === 'developer').map(textOf).join('\n');
      if (system.includes(TITLE_PROMPT)) return this.#stream({ text: `<title>${this.#title}</title>` }, messages);

      let prompt: string | undefined;
      let at = -1;
      for (let i = messages.length - 1; i >= 0 && prompt === undefined; i--) {
         const message = messages[i];
         if (message?.role !== 'user') continue;
         const text = textOf(message);
         prompt = Object.keys(this.#script)
            .filter(key => text.includes(key))
            .sort((a, b) => b.length - a.length)[0];
         at = i;
      }
      if (prompt === undefined) {
         const last = textOf(messages.at(-1) ?? { role: '' }).slice(0, 80);
         console.error(`model: unscripted request (last message: ${JSON.stringify(last)})`);
         return this.#stream({ text: 'Done.' }, messages);
      }
      const turn = messages.slice(at + 1).filter(m => m.role === 'assistant').length;
      const reply = this.#script[prompt]?.[turn];
      if (!reply) {
         console.error(`model: "${prompt}" has no reply ${turn + 1}`);
         return this.#stream({ text: 'Done.' }, messages);
      }
      if (reply.error) {
         this.#served.set(prompt, turn + 1);
         const { status, ...error } = reply.error;
         return Response.json({ error }, { status });
      }
      return this.#stream(reply, messages, () => this.#served.set(prompt, turn + 1));
   }

   #stream(reply: Reply, messages: Message[], done?: () => void) {
      const id = `chatcmpl-demo-${++this.#calls}`;
      const pace = this.#pace;
      const chunk = (delta: Record<string, unknown>, finish: string | null = null, usage?: Record<string, number>) =>
         `data: ${JSON.stringify({
            id,
            object: 'chat.completion.chunk',
            created: 1_790_000_000,
            model: 'demo',
            choices: [{ index: 0, delta, finish_reason: finish }],
            ...(usage ? { usage } : {}),
         })}\n\n`;
      const tools = reply.tools ?? [];
      const output = (reply.thinking ?? '') + (reply.text ?? '') + JSON.stringify(tools);
      const usage = {
         prompt_tokens: 1200 + 150 * messages.filter(m => m.role !== 'system' && m.role !== 'developer').length,
         completion_tokens: Math.ceil(output.length / 4),
      };
      const stream = new ReadableStream<string>({
         async start(controller) {
            controller.enqueue(chunk({ role: 'assistant', content: '' }));
            for (const piece of pieces(reply.thinking ?? '')) {
               await Bun.sleep(pace);
               controller.enqueue(chunk({ reasoning_content: piece }));
            }
            for (const piece of pieces(reply.text ?? '')) {
               await Bun.sleep(pace);
               controller.enqueue(chunk({ content: piece }));
            }
            for (const [index, tool] of tools.entries()) {
               await Bun.sleep(pace);
               const call = {
                  index,
                  id: `call_${id.slice(-4)}_${index}`,
                  type: 'function',
                  function: { name: tool.name, arguments: JSON.stringify(tool.args) },
               };
               controller.enqueue(chunk({ tool_calls: [call] }));
            }
            controller.enqueue(chunk({}, tools.length > 0 ? 'tool_calls' : 'stop'));
            const total = usage.prompt_tokens + usage.completion_tokens;
            controller.enqueue(chunk({}, null, { ...usage, total_tokens: total }));
            controller.enqueue('data: [DONE]\n\n');
            controller.close();
            done?.();
         },
      });
      return new Response(stream, { headers: { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' } });
   }
}

// ---------------------------------------------------------------------------------------------
// The headless Aiden and the recording

/** `value`'s field `key`; `undefined` when `value` is no object or lacks it (parsed JSON reads). */
export function field(value: unknown, key: string): unknown {
   return typeof value === 'object' && value !== null ? Reflect.get(value, key) : undefined;
}

/** A recorded TSP message (a line of a [`TspLog`] recording), as far as replays read it. */
export interface Recorded {
   /** When omp sent or read it (ms). */
   t: number | undefined;
   /** omp sent it (else Aiden did). */
   out: boolean;
   /** A frame's `surface-play` mark, `<sf>#<seq>`. */
   frame: string | undefined;
}

/** Reads recording line `line`. */
export function recorded(line: string): Recorded {
   const value: unknown = JSON.parse(line);
   const t = field(value, 't');
   const body = field(value, 'body');
   return {
      t: typeof t === 'number' ? t : undefined,
      out: field(value, 'dir') === 'out',
      frame: field(value, 'verb') === 'f' ? `${String(field(body, 'sf'))}#${String(field(body, 's'))}` : undefined,
   };
}

/** A recording's `out` messages through frame `frame` (`<sf>#<seq>`), and the rest. */
export function cutAt(text: string, frame: string): [string[], string[]] {
   const out = text.split('\n').filter(line => line.trim() !== '' && recorded(line).out);
   const at = out.findIndex(line => recorded(line).frame === frame);
   if (at < 0) throw new Error(`no frame ${frame} in the recording`);
   return [out.slice(0, at + 1), out.slice(at + 1)];
}

/** `text` as a quoted scenario argument. */
export function quote(text: string) {
   return `"${text.replace(/[\\"]/g, m => `\\${m}`).replace(/\n/g, '\\n')}"`;
}

const APC = Buffer.from('\x1b_');
const ST = Buffer.from('\x1b\\');
const TSP = Buffer.from('tsp;');
/** A TSP parameter segment (`key=value`, lib/term/src/surface/wire.rs). */
const PARAMETER = /^([A-Za-z0-9_-]+)=([\x21-\x3a\x3c-\x7e]*)$/;

/**
 * omp's terminal output (`PI_TUI_WRITE_LOG`, `raw`) turned into a TSP recording (`out`) as it
 * grows: each `ESC _ asp;<verb>[;<key>=<value>]*;<body> ESC \` message, its chunks (`c=<id>`,
 * `m=1` on all but the last) joined, becomes one `{"t","dir":"out","verb","params","body"}`
 * line, the format `surface-play` replays: a blob's (`b`) body its base64 text, any other its
 * JSON. `t` is when the message was read. Everything else omp prints is dropped.
 */
export class TspLog {
   readonly raw: string;
   readonly out: string;
   #offset = 0;
   #pending = Buffer.alloc(0);
   /** Chunk bodies so far, per chunk id. */
   readonly #chunks = new Map<string, Buffer[]>();

   constructor(raw: string, out: string) {
      this.raw = raw;
      this.out = out;
   }

   /** Appends the messages omp wrote since the last call. */
   drain() {
      const size = existsSync(this.raw) ? statSync(this.raw).size : 0;
      if (size <= this.#offset) return;
      const fresh = Buffer.alloc(size - this.#offset);
      const fd = openSync(this.raw, 'r');
      try {
         readSync(fd, fresh, 0, fresh.length, this.#offset);
      } finally {
         closeSync(fd);
      }
      this.#offset = size;
      const bytes = Buffer.concat([this.#pending, fresh]);
      const lines: string[] = [];
      let at = 0;
      for (;;) {
         const start = bytes.indexOf(APC, at);
         if (start < 0) {
            at = bytes.at(-1) === 0x1b ? bytes.length - 1 : bytes.length;
            break;
         }
         const end = bytes.indexOf(ST, start + APC.length);
         if (end < 0) {
            at = start;
            break;
         }
         at = end + ST.length;
         const inner = bytes.subarray(start + APC.length, end);
         if (inner.subarray(0, TSP.length).equals(TSP)) {
            const line = this.#line(inner.subarray(TSP.length));
            if (line) lines.push(line);
         }
      }
      this.#pending = Buffer.from(bytes.subarray(at));
      if (lines.length > 0) appendFileSync(this.out, `${lines.join('\n')}\n`);
   }

   /** The recording line for message `message` (after `tsp;`), once its last chunk is in. */
   #line(message: Buffer): string | undefined {
      let semi = message.indexOf(0x3b);
      const verb = (semi < 0 ? message : message.subarray(0, semi)).toString('latin1');
      const params: Record<string, string> = {};
      let pos = semi < 0 ? message.length : semi + 1;
      while ((semi = message.indexOf(0x3b, pos)) >= 0) {
         const param = PARAMETER.exec(message.subarray(pos, semi).toString('latin1'));
         if (!param) break;
         params[param[1] ?? ''] = param[2] ?? '';
         pos = semi + 1;
      }
      let body = message.subarray(pos);
      const { c: chunk, m: more, ...rest } = params;
      if (chunk !== undefined) {
         const parts = this.#chunks.get(chunk) ?? [];
         parts.push(Buffer.from(body));
         if (more === '1') {
            this.#chunks.set(chunk, parts);
            return undefined;
         }
         this.#chunks.delete(chunk);
         body = Buffer.concat(parts);
      }
      const text = body.toString('utf8');
      let value: unknown = text;
      if (verb !== 'b') {
         try {
            value = JSON.parse(text);
         } catch {
            value = text;
         }
      }
      return JSON.stringify({ t: Date.now(), dir: 'out', verb, params: rest, body: value });
   }
}

/** A headless Aiden (`aiden serve`) whose pane runs omp, and omp's TSP recording. */
export class Rig {
   readonly #bin: string;
   readonly #control: string;
   readonly #tsp: TspLog;
   readonly #pump: Timer;
   readonly #serve: Subprocess;

   constructor(bin: string, dir: string, home: string, env: Record<string, string>) {
      this.#bin = bin;
      this.#control = join(dir, 'control.sock');
      this.#tsp = new TspLog(join(dir, 'omp-out.log'), join(dir, 'tsp.jsonl'));
      this.#pump = setInterval(() => this.#tsp.drain(), 20);
      this.#serve = Bun.spawn([bin, 'serve', '--control', this.#control, '--out', join(dir, 'shots'), '--dir', home], {
         cwd: AIDEN_DIR,
         env,
         stdout: 'ignore',
         stderr: 'ignore',
      });
   }

   /** Where omp logs its terminal output (its `PI_TUI_WRITE_LOG`). */
   get writeLog() {
      return this.#tsp.raw;
   }

   async start() {
      for (let i = 0; i < 300 && !existsSync(this.#control); i++) await Bun.sleep(100);
      await this.ctl('ready');
   }

   /** Sends one control command; its reply. */
   async ctl(...command: string[]) {
      const run = Bun.spawn([this.#bin, 'ctl', '--control', this.#control, ...command], { stdout: 'pipe', stderr: 'pipe' });
      const reply = await new Response(run.stdout).text();
      if ((await run.exited) !== 0 || reply.includes('"ok":false')) {
         throw new Error(`ctl ${command.join(' ')}: ${reply.trim()} ${(await new Response(run.stderr).text()).trim()}`);
      }
      return reply;
   }

   /** Presses `combo` (`Enter`, `Control+d`, `Shift+l`, …), then waits `ms`. */
   async key(combo: string, ms = 150) {
      await this.ctl('key', combo);
      await Bun.sleep(ms);
   }

   /** Types `text` a character at a time, `gap` ms apart. */
   async type(text: string, gap = 45) {
      for (const ch of text) {
         await this.ctl('type', quote(ch));
         await Bun.sleep(gap);
      }
   }

   /** The recording's last frame so far as a `surface-play` frame (`<sf>#<seq>`). */
   lastFrame() {
      const lines = this.text().trimEnd().split('\n');
      for (let i = lines.length - 1; i >= 0; i--) {
         const { out, frame } = recorded(lines[i] || '{}');
         if (out && frame) return frame;
      }
      return 'none';
   }

   /** The recording so far. */
   text() {
      this.#tsp.drain();
      return existsSync(this.#tsp.out) ? readFileSync(this.#tsp.out, 'utf8') : '';
   }

   /** Waits until the recording holds `needle` at or after index `from`; throws after `ms`. */
   async waitFor(needle: string, ms = 30_000, from = 0) {
      for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(50)) {
         if (this.text().indexOf(needle, from) >= 0) return;
      }
      throw new Error(`recording never showed ${JSON.stringify(needle)}`);
   }

   /** Waits until omp has sent nothing for `quiet` ms. */
   async settle(quiet = 1500, ms = 60_000) {
      let size = -1;
      let since = Date.now();
      for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(50)) {
         this.#tsp.drain();
         const now = existsSync(this.#tsp.out) ? statSync(this.#tsp.out).size : 0;
         if (now !== size) {
            size = now;
            since = Date.now();
         } else if (Date.now() - since >= quiet) {
            return;
         }
      }
      throw new Error('omp never went quiet');
   }

   async stop() {
      clearInterval(this.#pump);
      this.#tsp.drain();
      try {
         await this.ctl('quit');
      } catch {
         this.#serve.kill();
      }
      await this.#serve.exited;
   }
}

/** What a recipe's `drive` gets. */
export interface Run {
   rig: Rig;
   /** Types `text` into omp's composer and sends it. */
   send(text: string): Promise<void>;
   /** Waits for the scripted turn for `text` to finish and omp to settle. */
   finish(text: string): Promise<void>;
   /** `send`, then `finish`. */
   prompt(text: string): Promise<void>;
   /** Types a slash command, lets its completion list catch up, runs it and waits for omp to settle. */
   slash(command: string): Promise<void>;
   /** Notes the last frame as the state `label`, a golden's `until` (printed at the end). */
   mark(label: string): void;
}

export interface Recipe {
   /** Where omp runs. */
   cwd: string;
   /** The scratch directory `setup` builds `cwd` in, removed afterwards (unless `keep`). */
   workspace?: string;
   /** Pane viewport in points (default: the `aiden serve` default, as the goldens). */
   size?: [number, number];
   /** The demo model's context window in tokens (default 200 000). */
   contextWindow?: number;
   /** The demo model is a reasoning model: omp shows its thinking level (default false). */
   reasoning?: boolean;
   /** Milliseconds between the pieces the demo model streams (default 35). */
   pace?: number;
   /** Providers of the recipe's own for omp's models.yml (YAML under `providers:`), given the demo server's root URL. */
   providers?(url: string): string;
   /**
    * The model's replies per prompt, built after `setup`. `tag(path)` is the snapshot tag
    * omp's read gives a workspace file now, which a hashline edit must name.
    */
   script?(tag: (path: string) => string): Script;
   /**
    * The model server instead of the demo model answering `script`, made after `setup`; it
    * appends the requests it gets to `log`.
    */
   server?(log: string): ModelServer;
   /** Session title the model gives. */
   title?: string;
   /** Extra environment for omp. */
   env?: Record<string, string>;
   /**
    * Rebuilds the workspace (`cwd`); `scratch` is this run's private directory and `home` the
    * HOME omp runs with.
    */
   setup(cwd: string, scratch: string, home: string): void;
   /** The omp command line (arguments after the omp command). */
   command(scratch: string): string;
   /**
    * Drive from omp's first frame on rather than once it has gone quiet: a prompt on its
    * command line starts streaming at once.
    */
   eager?: boolean;
   /** Drives omp once its first frame is drawn; omp is quit afterwards. */
   drive(run: Run): Promise<void>;
   /** Quits omp (default: Ctrl+D in the empty composer). */
   quit?(rig: Rig): Promise<void>;
}

/** The binaries a recording runs and what it keeps. */
export interface Tools {
   /** The Aiden binary serving the pane. */
   bin: string;
   /** The omp command line run in the pane. */
   omp: string;
   /** Keep the scratch state and workspace. */
   keep: boolean;
}

/** A finished recording: omp's TSP messages (JSONL) and the frames `mark` noted, in order. */
export interface Recording {
   text: string;
   marks: [label: string, frame: string][];
}

/** Recreates `dir` empty. */
export function fresh(dir: string) {
   rmSync(dir, { recursive: true, force: true });
   mkdirSync(dir, { recursive: true });
}

/** Runs git in `cwd` as a fixed identity at a fixed time: a checkout rebuilt with it has every run's hashes. */
export function git(cwd: string, ...command: string[]) {
   const config = ['user.name=Demo', 'user.email=demo@example.invalid', 'commit.gpgsign=false', 'init.defaultBranch=main'];
   const date = '2026-09-28T12:00:00Z';
   const run = Bun.spawnSync(['git', ...config.flatMap(c => ['-c', c]), ...command], {
      cwd,
      env: { PATH: process.env.PATH ?? '', HOME: cwd, GIT_AUTHOR_DATE: date, GIT_COMMITTER_DATE: date },
   });
   if (run.exitCode !== 0) throw new Error(`git ${command.join(' ')}: ${run.stderr.toString()}`);
}

/**
 * Copies the blobs session file `text` names (`blob:sha256:<hex>`: images kept out of the
 * session) from the user's omp blob store into `home`'s, so the resumed transcript shows them
 * and the recording carries their bytes. Returns how many of them it found.
 */
export function copyBlobs(text: string, home: string) {
   const wanted = new Set([...text.matchAll(/blob:sha256:([0-9a-f]{64})/g)].map(m => m[1]));
   if (wanted.size === 0) return 0;
   const store = join(process.env.HOME ?? '', '.omp', 'agent', 'blobs');
   const target = join(home, '.omp', 'agent', 'blobs');
   mkdirSync(target, { recursive: true });
   let found = 0;
   for (const file of existsSync(store) ? readdirSync(store) : []) {
      if (!wanted.has(file.slice(0, 64))) continue;
      cpSync(join(store, file), join(target, file));
      found++;
   }
   if (found < wanted.size) console.warn(`   ${wanted.size - found} of ${wanted.size} blobs missing from ${store}`);
   return found;
}

/** The environment the pane's shell (and so omp) gets: no user config, no credentials. */
export function paneEnv(home: string): Record<string, string> {
   const env: Record<string, string> = { HOME: home, AIDEN_CONFIG_DIR: join(home, '..', 'aiden'), SHELL: '/bin/zsh', LANG: 'en_US.UTF-8' };
   for (const name of ['PATH', 'USER', 'LOGNAME', 'TMPDIR']) {
      const value = process.env[name];
      if (value) env[name] = value;
   }
   return env;
}

/**
 * Makes `home` a fresh omp home. No onboarding wizard or update banner: the transcript starts
 * like a configured omp's. No ghost-text word completion, typo marks or predicted next prompts
 * either: they arrive at timing-dependent frames (a prediction asks the model too). `Model.install`
 * adds the model.
 */
export function ompHome(home: string) {
   mkdirSync(join(home, '.omp', 'agent'), { recursive: true });
   writeFileSync(
      join(home, '.omp', 'agent', 'config.yml'),
      'startup:\n  setupWizard: false\n  checkUpdate: false\nspelling:\n  typoDetection: false\n  autocomplete: "off"\ncomposer:\n  predictions: false\n',
   );
}

/** Runs `recipe` as `name` (its scratch state under /tmp/omp-rec/<name>) and returns the recording. */
export async function record(name: string, recipe: Recipe, tools: Tools): Promise<Recording> {
   const dir = join(SCRATCH, name);
   fresh(dir);
   const home = join(dir, 'home');
   ompHome(home);
   writeFileSync(join(home, '.zshrc'), '');
   mkdirSync(join(dir, 'aiden'), { recursive: true });
   recipe.setup(recipe.cwd, dir, home);

   const [ompHead = 'omp', ...ompArgs] = tools.omp.split(' ');
   const omp = [Bun.which(ompHead) ?? ompHead, ...ompArgs].join(' ');
   const env = { ...paneEnv(home), ...recipe.env };
   const tag = (path: string) => {
      const read = Bun.spawnSync([...omp.split(' '), 'read', path], { cwd: recipe.cwd, env });
      const head = /^\[[^\]\n]+#[0-9A-F]{4}\]/m.exec(read.stdout.toString());
      if (!head) throw new Error(`omp read ${path}: no snapshot tag in ${read.stdout.toString().slice(0, 200)}`);
      return head[0];
   };
   const log = join(dir, 'requests.jsonl');
   const model =
      recipe.server?.(log) ??
      new Model(recipe.script?.(tag) ?? {}, recipe.title ?? 'Demo', log, {
         contextWindow: recipe.contextWindow,
         reasoning: recipe.reasoning,
         pace: recipe.pace,
         providers: recipe.providers,
      });
   model.install(home);

   // The shell reads its startup files from the empty ZDOTDIR; omp's own environment goes on its
   // command line (panes start from a fresh login's environment, whatever Aiden's).
   const rig = new Rig(tools.bin, dir, home, { ...paneEnv(home), ZDOTDIR: home });
   const assignments = Object.entries({ ...env, PI_TUI_WRITE_LOG: rig.writeLog })
      .map(([key, value]) => `${key}='${value.replace(/'/g, `'\\''`)}'`)
      .join(' ');
   try {
      await rig.start();
      if (recipe.size) await rig.ctl('size', String(recipe.size[0]), String(recipe.size[1]));
      await rig.ctl('run', quote(`cd ${recipe.cwd} && clear && env ${assignments} ${omp} ${recipe.command(dir)}`));
      await rig.waitFor('"verb":"f"', 60_000);
      if (!recipe.eager) await rig.settle();
      const send = async (text: string) => {
         await rig.type(text);
         await rig.key('Enter');
      };
      const finish = async (text: string) => {
         await model.finished(text);
         await rig.settle();
      };
      const prompt = async (text: string) => {
         await send(text);
         await finish(text);
      };
      const slash = async (command: string) => {
         await rig.type(command);
         await rig.settle(400);
         await rig.key('Enter');
         await rig.settle(800);
      };
      const marks: [string, string][] = [];
      const mark = (label: string) => marks.push([label, rig.lastFrame()]);
      await recipe.drive({ rig, send, finish, prompt, slash, mark });
      const before = rig.text().length;
      await (recipe.quit ? recipe.quit(rig) : rig.key('Control+d', 300));
      await rig.waitFor('"verb":"x"', 15_000, before);
      await rig.settle(800);
      return { text: rig.text(), marks };
   } finally {
      await rig.stop();
      model.stop();
      if (!tools.keep) {
         rmSync(dir, { recursive: true, force: true });
         if (recipe.workspace) rmSync(recipe.workspace, { recursive: true, force: true });
      }
   }
}
