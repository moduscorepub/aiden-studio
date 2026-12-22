// Films a time-lapse of real omp sessions answering side by side in Aiden: half an hour of
// thinking and streaming in a few seconds, every clock on screen running at the real pace.
//
//   bun tools/aiden/timelapse-video.ts record [--bin PATH] [--omp CMD] [--rate K] [--keep] SESSION...
//   bun tools/aiden/timelapse-video.ts film [--bin PATH] [--seconds S] [--fps N] [--slow F]
//                                          [--wallpaper FILE] [--out FILE] [--keep]
//
// record replays each session file's last turn (its last user message and the assistant
// messages after it) through omp in a headless Aiden, as the omp benchmark does
// (tools/aiden/omp-rig.ts): the prompt on omp's command line (its image as an `@file`), the
// answers streamed back by a local server speaking the session's provider API (Anthropic
// Messages or Codex Responses) under the real model's name, cost and thinking level. The server
// paces each answer as recorded: the request's real duration, thinking first, split by the
// reasoning tokens (or the text's, at 2.4 characters a token), each block's text evenly over its
// share. omp runs under tools/aiden/warp-clock.ts at `--rate` (default 20) times real time and the
// server streams that much faster, so a 30-minute turn records in 90 seconds yet reads as 30
// minutes: its thinking times, the turn's duration, tokens per second and the recording's
// timestamps. Each session becomes target/timelapse/NN-idle.jsonl (omp's welcome, its session
// title first) and NN-turn.jsonl (the turn, from the prompt's card to idle), pane NN from the
// left in argument order.
//
// film plays those turns side by side in a headless Aiden (`aiden shot`), each at its recorded
// pace on the virtual clock, and photographs the window every 1/(S×N) of the longest turn
// (--seconds S, default 16; --fps N, default 60): the camera of a time-lapse. Timers, thinking
// times and streamed text run at their real pace between the shots, so each frame shows the
// screen as it was at that moment. The window wears the look of a desktop Aiden (pane cards,
// traffic lights, glass at 55 % opacity), and ffmpeg composites the frames into a 1920×1080
// --out (default target/timelapse/timelapse.mp4) over --wallpaper (default: the main display's
// desktop picture), blurred behind the glass, with rounded corners and a shadow. The first frame
// shows each prompt from its top, the photo in view, for a second; then the panes scroll down to
// the stream and follow it, and the last frame holds two and a half seconds. --slow F (default
// 3) runs the film's clock F times slower while a model streams a figure (a `wrl` fence) in,
// easing in and out, so the models visibly take shape. The frames stay in
// target/timelapse/frames with --keep.
//
// --bin defaults to target/release/aiden, --omp to `omp` (the pi checkout). Needs ffmpeg. The
// recordings and the film hold the sessions' content: review before sharing.
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import type { Server } from 'bun';
import { cutAt, type ModelServer, type Recipe, record, recorded, ROOT, SCRATCH } from './omp-rig';

const OUT = join(ROOT, 'target', 'timelapse');
/** Characters per token of a model's text answer (VRML numbers tokenize densely). */
const TEXT_CHARS_PER_TOKEN = 2.4;
/** Time to first token of a recorded answer (ms), at most 5 % of it. */
const FIRST_TOKEN_MS = 4000;
/** How often the server sends what has come due (real ms). */
const TICK_MS = 30;
/** The recording's viewport: one of two panes side by side in the film's window (points). */
const PANE: [number, number] = [740, 860];
/** The prompt's image in the recording's scratch directory. */
const PHOTO = 'photo.webp';
/** The film's window (points): two panes side by side the recordings' width. */
const WINDOW: [number, number] = [1500, 844];
/** The film's frame (pixels), and the window's margin in it at the least. */
const FRAME: [number, number] = [1920, 1080];
const MARGIN = 48;
/** The window as the user's desktop Aiden draws it: glass opacity (%) and blur, corner radius (points). */
const OPACITY = 55;
const BLUR = 80;
const RADIUS = 12;
/** Shots render at this device scale. */
const SCALE = 2;
/** The film's clock eases into and out of its slow stretches over this much recorded time (ms). */
const EASE_MS = 20_000;
/** Resolution of the film's clock (recorded ms). */
const SAMPLE_MS = 100;
/** Recorded time filmed after the longest turn ends: its last frames settle (ms). */
const TAIL_MS = 4000;
/** The opening scroll from the prompts' tops down to the stream: its length (points) and time (s of film). */
const OPENING_PT = 1200;
const OPENING_S = 0.5;

const [command = '', ...args] = process.argv.slice(2);
const option = (flag: string, fallback: string) => {
   const at = args.indexOf(flag);
   return at >= 0 ? (args[at + 1] ?? fallback) : fallback;
};
const valued = ['--bin', '--omp', '--rate', '--seconds', '--fps', '--slow', '--wallpaper', '--out'];
const positional = args.filter((arg, i) => !arg.startsWith('--') && !valued.includes(args[i - 1] ?? ''));

// ---------------------------------------------------------------------------------------------
// The session's last turn

/** A content block of a recorded answer. */
interface Block {
   kind: 'thinking' | 'text';
   text: string;
}

/** Token counts as omp recorded them. */
interface Usage {
   input: number;
   output: number;
   cacheRead: number;
   cacheWrite: number;
   reasoningTokens?: number;
}

/** An assistant message answering the turn. */
interface Answer {
   blocks: Block[];
   usage: Usage;
   /** It stopped at the output limit. */
   length: boolean;
   /** From its request to its last token (ms). */
   ms: number;
}

/** A session file's last turn. */
interface Turn {
   title: string;
   /** `provider/id`. */
   model: string;
   thinking: string;
   /** The prompt's text, its image's marker (`[Image #1, 612x408]`) included. */
   prompt: string;
   /** The prompt's image, a file in the user's omp blob store. */
   image: string | undefined;
   answers: Answer[];
}

/** A session file line, as far as the turn reads it. */
interface Entry {
   type: string;
   timestamp?: string;
   title?: string;
   thinkingLevel?: string;
   message?: {
      role: string;
      content: string | { type: string; text?: string; thinking?: string; data?: string }[];
      provider?: string;
      model?: string;
      usage?: Usage;
      stopReason?: string;
      timestamp?: number;
   };
}

/** The last user message of session file `text` and the assistant messages after it. */
function lastTurn(text: string): Turn {
   const entries: Entry[] = text
      .split('\n')
      .filter(line => line.trim() !== '')
      .map(line => JSON.parse(line));
   const at = entries.findLastIndex(e => e.type === 'message' && e.message?.role === 'user');
   const user = entries[at]?.message;
   if (!user || typeof user.content === 'string') throw new Error('no user message with parts');
   const blob = user.content.find(part => part.type === 'image')?.data?.match(/^blob:sha256:([0-9a-f]{64})$/)?.[1];
   const store = join(homedir(), '.omp', 'agent', 'blobs');
   const image = blob && [`${blob}.webp`, `${blob}.png`, `${blob}.jpg`, blob].map(name => join(store, name)).find(existsSync);
   const answers: Answer[] = [];
   let model = '';
   for (const entry of entries.slice(at + 1)) {
      const message = entry.message;
      if (entry.type !== 'message' || message?.role !== 'assistant' || typeof message.content === 'string') continue;
      // Consecutive thinking blocks stream as one: OpenAI's reasoning summaries come as many short
      // ones, each its own section, and sections swapping in and out jolt every frame of a film.
      const blocks: Block[] = [];
      for (const part of message.content) {
         const text = part.type === 'thinking' ? part.thinking : part.type === 'text' ? part.text : undefined;
         if (!text) continue;
         const kind = part.type === 'thinking' ? 'thinking' : 'text';
         const last = blocks.at(-1);
         if (kind === 'thinking' && last?.kind === 'thinking') last.text += `\n\n${text}`;
         else blocks.push({ kind, text });
      }
      if (blocks.length === 0 || !message.usage || !message.timestamp || !entry.timestamp) continue;
      model = `${message.provider}/${message.model}`;
      answers.push({
         blocks,
         usage: message.usage,
         length: message.stopReason === 'length',
         ms: Date.parse(entry.timestamp) - message.timestamp,
      });
   }
   if (answers.length === 0) throw new Error('the last user message has no answer');
   return {
      title: entries.find(e => e.type === 'title' || e.type === 'session')?.title ?? 'omp',
      model,
      thinking: entries.slice(0, at).findLast(e => e.type === 'thinking_level_change')?.thinkingLevel ?? 'high',
      prompt: user.content.flatMap(part => (part.type === 'text' && part.text ? [part.text] : [])).join('\n'),
      image,
      answers,
   };
}

/**
 * When each block of `answer` streams, as [start, end] ms after its request: the first token
 * after FIRST_TOKEN_MS, then the thinking blocks and the text blocks, each phase taking its
 * share of the tokens and each block its share of the phase's characters.
 */
function schedule(answer: Answer): [number, number][] {
   const chars = (kind: Block['kind']) =>
      answer.blocks.filter(b => b.kind === kind).reduce((sum, b) => sum + Math.max(b.text.length, 40), 0);
   const first = Math.min(FIRST_TOKEN_MS, answer.ms * 0.05);
   const thinkingTokens =
      answer.usage.reasoningTokens ?? Math.max(0, answer.usage.output - chars('text') / TEXT_CHARS_PER_TOKEN);
   const share = chars('text') === 0 ? 1 : chars('thinking') === 0 ? 0 : Math.min(1, thinkingTokens / answer.usage.output);
   const phase = { thinking: (answer.ms - first) * share, text: (answer.ms - first) * (1 - share) };
   let at = first;
   return answer.blocks.map(block => {
      const ms = (phase[block.kind] * Math.max(block.text.length, 40)) / chars(block.kind);
      at += ms;
      return [at - ms, at];
   });
}

// ---------------------------------------------------------------------------------------------
// The provider APIs

/** One provider API's server-sent events for a streamed answer. */
interface Wire {
   open(answer: Answer): string;
   start(index: number, block: Block): string;
   delta(index: number, block: Block, text: string): string;
   stop(index: number, block: Block): string;
   close(answer: Answer): string;
}

/** An SSE event. */
function sse(event: string, data: Record<string, unknown>) {
   return `event: ${event}\ndata: ${JSON.stringify({ type: event, ...data })}\n\n`;
}

/** Anthropic Messages streaming (`POST /v1/messages`). */
function anthropic(model: string, id: string): Wire {
   const usage = (u: Usage) => ({
      input_tokens: u.input,
      cache_read_input_tokens: u.cacheRead,
      cache_creation_input_tokens: u.cacheWrite,
   });
   return {
      open: answer =>
         sse('message_start', {
            message: {
               id,
               type: 'message',
               role: 'assistant',
               model,
               content: [],
               stop_reason: null,
               stop_sequence: null,
               usage: { ...usage(answer.usage), output_tokens: 1 },
            },
         }),
      start: (index, block) =>
         sse('content_block_start', {
            index,
            content_block: block.kind === 'thinking' ? { type: 'thinking', thinking: '', signature: '' } : { type: 'text', text: '' },
         }),
      delta: (index, block, text) =>
         sse('content_block_delta', {
            index,
            delta: block.kind === 'thinking' ? { type: 'thinking_delta', thinking: text } : { type: 'text_delta', text },
         }),
      stop: (index, block) =>
         (block.kind === 'thinking'
            ? sse('content_block_delta', { index, delta: { type: 'signature_delta', signature: `replayed-${id}-${index}` } })
            : '') + sse('content_block_stop', { index }),
      close: answer =>
         sse('message_delta', {
            delta: { stop_reason: answer.length ? 'max_tokens' : 'end_turn', stop_sequence: null },
            usage: { ...usage(answer.usage), output_tokens: answer.usage.output },
         }) + sse('message_stop', {}),
   };
}

/** OpenAI Codex Responses streaming (`POST <baseUrl>/codex/responses`). */
function codex(model: string, id: string): Wire {
   const item = (index: number, block: Block, text: string) =>
      block.kind === 'thinking'
         ? { type: 'reasoning', id: `rs_${id}_${index}`, summary: text ? [{ type: 'summary_text', text }] : [] }
         : {
              type: 'message',
              id: `msg_${id}_${index}`,
              role: 'assistant',
              status: text ? 'completed' : 'in_progress',
              content: text ? [{ type: 'output_text', text, annotations: [] }] : [],
           };
   const part = (block: Block, text: string) =>
      block.kind === 'thinking' ? { type: 'summary_text', text } : { type: 'output_text', text, annotations: [] };
   const at = (index: number, block: Block) => ({
      item_id: item(index, block, '').id,
      output_index: index,
      ...(block.kind === 'thinking' ? { summary_index: 0 } : { content_index: 0 }),
   });
   return {
      open: () => sse('response.created', { response: { id: `resp_${id}`, object: 'response', status: 'in_progress', model } }),
      start: (index, block) =>
         sse('response.output_item.added', { output_index: index, item: item(index, block, '') }) +
         sse(block.kind === 'thinking' ? 'response.reasoning_summary_part.added' : 'response.content_part.added', {
            ...at(index, block),
            part: part(block, ''),
         }),
      delta: (index, block, text) =>
         sse(block.kind === 'thinking' ? 'response.reasoning_summary_text.delta' : 'response.output_text.delta', {
            ...at(index, block),
            delta: text,
         }),
      stop: (index, block) =>
         sse(block.kind === 'thinking' ? 'response.reasoning_summary_text.done' : 'response.output_text.done', {
            ...at(index, block),
            text: block.text,
         }) +
         sse(block.kind === 'thinking' ? 'response.reasoning_summary_part.done' : 'response.content_part.done', {
            ...at(index, block),
            part: part(block, block.text),
         }) +
         sse('response.output_item.done', { output_index: index, item: item(index, block, block.text) }),
      close: answer =>
         sse(answer.length ? 'response.incomplete' : 'response.completed', {
            response: {
               id: `resp_${id}`,
               object: 'response',
               status: answer.length ? 'incomplete' : 'completed',
               ...(answer.length ? { incomplete_details: { reason: 'max_output_tokens' } } : {}),
               model,
               output: answer.blocks.map((block, index) => item(index, block, block.text)),
               usage: {
                  input_tokens: answer.usage.input + answer.usage.cacheRead,
                  input_tokens_details: { cached_tokens: answer.usage.cacheRead },
                  output_tokens: answer.usage.output,
                  output_tokens_details: { reasoning_tokens: answer.usage.reasoningTokens ?? 0 },
                  total_tokens: answer.usage.input + answer.usage.cacheRead + answer.usage.output,
               },
            },
         }),
   };
}

// ---------------------------------------------------------------------------------------------
// The replay server

/**
 * Serves a turn's answers to omp as its provider would, `rate` times faster than recorded:
 * the nth request that is not a session-title one gets the nth answer, a title request the
 * session's title. Every request is appended to `log`.
 */
class Replay implements ModelServer {
   readonly #turn: Turn;
   readonly #rate: number;
   readonly #log: string;
   readonly #server: Server<undefined>;
   #requests = 0;
   #served = 0;

   constructor(turn: Turn, rate: number, log: string) {
      this.#turn = turn;
      this.#rate = rate;
      this.#log = log;
      this.#server = Bun.serve({ hostname: '127.0.0.1', port: 0, idleTimeout: 0, fetch: request => this.#fetch(request) });
   }

   /** Points the turn's provider at the server, with a placeholder key and SSE (not WebSockets). */
   install(home: string) {
      const [provider = '', id = ''] = this.#turn.model.split('/');
      const base = `http://127.0.0.1:${this.#server.port}`;
      writeFileSync(
         join(home, '.omp', 'agent', 'models.yml'),
         [
            'providers:',
            `  ${provider}:`,
            `    baseUrl: ${provider === 'openai-codex' ? `${base}/backend-api` : base}`,
            '    apiKey: placeholder',
            '    modelOverrides:',
            `      ${id}:`,
            '        preferWebsockets: false',
            '',
         ].join('\n'),
      );
   }

   /** Waits until every answer has been streamed (whatever `_prompt`: the turn has one). */
   async finished(_prompt: string) {
      const total = this.#turn.answers.reduce((sum, a) => sum + a.ms, 0) / this.#rate;
      for (const end = Date.now() + total + 120_000; Date.now() < end; await Bun.sleep(100)) {
         if (this.#served >= this.#turn.answers.length) return;
      }
      throw new Error(`replay: ${this.#served} of ${this.#turn.answers.length} answers streamed`);
   }

   stop() {
      this.#server.stop(true);
   }

   async #fetch(request: Request) {
      const url = new URL(request.url);
      if (request.method !== 'POST') return new Response('not found', { status: 404 });
      const body = await request.text();
      writeFileSync(this.#log, `${url.pathname} ${body}\n`, { flag: 'a' });
      const id = this.#turn.model.split('/')[1] ?? '';
      const wire = url.pathname.endsWith('/messages')
         ? anthropic(id, `msg_${++this.#requests}`)
         : url.pathname.endsWith('/responses')
           ? codex(id, String(++this.#requests))
           : undefined;
      if (!wire) return new Response('not found', { status: 404 });
      if (body.includes('You name coding-agent sessions')) {
         const title = `<title>${this.#turn.title}</title>`;
         const usage = { input: 400, output: 12, cacheRead: 0, cacheWrite: 0 };
         return this.#stream(wire, { blocks: [{ kind: 'text', text: title }], usage, length: false, ms: 1500 });
      }
      const answer = this.#turn.answers[this.#served];
      if (!answer) {
         console.error(`replay: request ${this.#requests} past the turn's answers (${url.pathname})`);
         return new Response('no more answers', { status: 500 });
      }
      return this.#stream(wire, answer, () => this.#served++);
   }

   /** Streams `answer` over `wire` on its schedule, then calls `done`. */
   #stream(wire: Wire, answer: Answer, done?: () => void) {
      const rate = this.#rate;
      const spans = schedule(answer);
      const stream = new ReadableStream<string>({
         async start(controller) {
            const begun = performance.now();
            controller.enqueue(wire.open(answer));
            // Characters of each block sent so far; -1 before its start.
            const sent = answer.blocks.map(() => -1);
            for (let i = 0; i < answer.blocks.length; ) {
               await Bun.sleep(TICK_MS);
               const now = (performance.now() - begun) * rate;
               let out = '';
               for (; i < answer.blocks.length; i++) {
                  const block = answer.blocks[i];
                  const [from, to] = spans[i] ?? [0, 0];
                  if (!block || now < from) break;
                  if (sent[i] === -1) {
                     out += wire.start(i, block);
                     sent[i] = 0;
                  }
                  const due = Math.min(block.text.length, Math.ceil((block.text.length * (now - from)) / (to - from)));
                  if (due > (sent[i] ?? 0)) out += wire.delta(i, block, block.text.slice(sent[i], due));
                  sent[i] = due;
                  if (now < to) break;
                  out += wire.stop(i, block);
               }
               if (out) controller.enqueue(out);
            }
            controller.enqueue(wire.close(answer));
            controller.close();
            done?.();
         },
      });
      return new Response(stream, { headers: { 'content-type': 'text/event-stream', 'cache-control': 'no-cache' } });
   }
}

// ---------------------------------------------------------------------------------------------
// record

async function recordSessions() {
   const bin = resolve(option('--bin', join(ROOT, 'target', 'release', 'aiden')));
   const omp = option('--omp', 'omp');
   const rate = Number(option('--rate', '20'));
   const keep = args.includes('--keep');
   if (positional.length === 0) throw new Error('record takes omp session files');
   if (!existsSync(bin)) throw new Error(`no ${bin}: build it first (cargo build -p aiden) or pass --bin`);
   if (!(rate >= 1)) throw new Error('--rate takes a number of at least 1');
   mkdirSync(OUT, { recursive: true });
   for (const [i, session] of positional.entries()) {
      const nn = String(i + 1).padStart(2, '0');
      const turn = lastTurn(readFileSync(session, 'utf8'));
      let replay: Replay | undefined;
      const recipe: Recipe = {
         cwd: ROOT,
         size: PANE,
         env: {
            BUN_OPTIONS: `--preload ${join(import.meta.dir, 'warp-clock.ts')}`,
            WARP_CLOCK_RATE: String(rate),
            PI_STREAM_FIRST_EVENT_TIMEOUT_MS: '0',
            PI_STREAM_IDLE_TIMEOUT_MS: '0',
         },
         setup(_cwd, scratch) {
            writeFileSync(join(scratch, 'prompt.txt'), turn.prompt);
            if (turn.image) copyFileSync(turn.image, join(scratch, PHOTO));
         },
         server: log => (replay = new Replay(turn, rate, log)),
         // The prompt goes in on omp's command line, its image as an `@file`: in Aiden, a pasted
         // image or a dropped file reaches omp as text (its paste event offers only text/plain).
         command: scratch =>
            [
               `--model ${turn.model} --thinking ${turn.thinking}`,
               turn.image ? `@${join(scratch, PHOTO)}` : '',
               `"$(cat ${join(scratch, 'prompt.txt')})"`,
            ].join(' '),
         eager: true,
         async drive({ finish, mark }) {
            await finish('');
            mark('done');
         },
      };
      const started = performance.now();
      const recording = await record(`timelapse-${nn}`, recipe, { bin, omp, keep });
      // omp puts an `@file` image's path before the prompt as `<file name="…"></file>`; the card
      // shows the prompt as typed.
      const tag = JSON.stringify(`<file name="${join(SCRATCH, `timelapse-${nn}`, PHOTO)}"></file>\n`).slice(1, -1);
      const text = recording.text.replaceAll(tag, '');
      const done = recording.marks.find(([label]) => label === 'done')?.[1] ?? 'none';
      const [idle, rest] = cutAt(text, beforePrompt(text));
      const [played] = cutAt(rest.join('\n'), done);
      const title = JSON.stringify({ dir: 'out', verb: 'osc', body: `2;${turn.title}` });
      writeFileSync(join(OUT, `${nn}-idle.jsonl`), `${[title, ...idle].join('\n')}\n`);
      writeFileSync(join(OUT, `${nn}-turn.jsonl`), `${played.join('\n')}\n`);
      const seconds = Math.round((performance.now() - started) / 1000);
      console.log(`${nn} ${turn.model}: ${turn.answers.length} answers, ${played.length} messages, recorded in ${seconds}s`);
      replay?.stop();
   }
}

/** The frame before the first one showing the prompt's card (`<sf>#<seq>`). */
function beforePrompt(text: string) {
   let before: string | undefined;
   for (const line of text.split('\n')) {
      if (!line.trim()) continue;
      const { out, frame } = recorded(line);
      if (!out || !frame) continue;
      if (line.includes('"role":"omp.user"')) {
         if (!before) break;
         return before;
      }
      before = frame;
   }
   throw new Error('the recording shows the prompt in no frame after its first');
}

// ---------------------------------------------------------------------------------------------
// film

/** Runs `argv`, throwing with its output when it fails. */
function run(argv: string[], cwd = ROOT) {
   const result = Bun.spawnSync(argv, { cwd, stdout: 'pipe', stderr: 'pipe' });
   if (result.exitCode !== 0) {
      throw new Error(`${argv[0]} failed:\n${result.stdout.toString().slice(-2000)}${result.stderr.toString().slice(-4000)}`);
   }
   return result.stdout.toString();
}

/** The main display's desktop picture. */
function desktopPicture() {
   return run(['osascript', '-e', 'tell application "System Events" to get picture of desktop 1']).trim();
}

/** A TSP node, as far as `timeline` reads it. */
interface Node {
   id?: string;
   k?: string;
   p?: { text?: unknown; stream?: unknown };
   c?: Node[];
}

/** A recorded TSP message, as far as `timeline` reads it. */
interface Message {
   t?: number;
   verb?: string;
   body?: { ops?: [kind: string, id: string, ...rest: (string | Node | null)[]][] };
}

/**
 * How long recording `file` plays (ms, its first message to its last), and when it streams a
 * fenced block into the transcript (a figure a model writes, such as `wrl`): from the block's
 * first text to its last, in ms after the first message.
 */
function timeline(file: string) {
   const messages: Message[] = readFileSync(file, 'utf8')
      .split('\n')
      .filter(line => line.trim() !== '')
      .map(line => JSON.parse(line));
   const start = messages.find(m => m.t !== undefined)?.t ?? 0;
   const figures = new Map<string, [number, number]>();
   const visit = (node: Node, at: number) => {
      const text = node.p?.text;
      if (node.id && node.k === 'md' && node.p?.stream && typeof text === 'string' && text.startsWith('```')) {
         figures.set(node.id, [at, at]);
      }
      for (const child of node.c ?? []) visit(child, at);
   };
   let at = 0;
   for (const message of messages) {
      at = (message.t ?? start + at) - start;
      for (const [kind, id, ...rest] of message.verb === 'f' ? (message.body?.ops ?? []) : []) {
         const node = rest[2];
         if (kind === 'add' && typeof node === 'object' && node) visit(node, at);
         const figure = figures.get(id);
         if (kind === 'text' && figure) figure[1] = at;
      }
   }
   return { ms: at, figures: [...figures.values()] };
}

/** Scenario lines running `command` in each of `count` panes in a row, from the focused rightmost one back to it. */
function everyPane(count: number, command: string) {
   const left = Array.from({ length: count - 1 }, () => ['focus left', command]).flat();
   return [command, ...left, ...Array.from({ length: count - 1 }, () => 'focus right')];
}

/**
 * Scenario lines scrolling all `count` panes before shot `i`: from the prompt's top (shot 0)
 * down OPENING_PT points over the next `shots` shots, easing in and out, then to the live end,
 * which they follow from then on.
 */
function opening(i: number, count: number, shots: number) {
   if (i === 0 || i > shots + 1) return [];
   if (i === shots + 1) return everyPane(count, 'scroll -1000000');
   const ease = (f: number) => f * f * (3 - 2 * f);
   const step = Math.round(OPENING_PT * (ease(i / shots) - ease((i - 1) / shots)));
   return everyPane(count, `scroll -${step}`);
}

/**
 * When to take each of `count` + 1 shots over [0, `end`] ms: evenly on a clock that runs `slow`
 * times slower while a figure streams in (`figures`), easing in and out over EASE_MS.
 */
function shotTimes(end: number, figures: [number, number][], count: number, slow: number) {
   const weights: number[] = [];
   for (let t = 0; t < end; t += SAMPLE_MS) {
      const covered = Math.max(0, ...figures.map(([from, to]) => Math.min(to, t + EASE_MS) - Math.max(from, t - EASE_MS)));
      weights.push(1 + (slow - 1) * Math.min(1, covered / (2 * EASE_MS)));
   }
   const total = weights.reduce((sum, w) => sum + w, 0);
   const times = [0];
   let sum = 0;
   let k = 0;
   for (let i = 1; i <= count; i++) {
      const target = (total * i) / count;
      while (k < weights.length - 1 && sum + (weights[k] ?? 1) < target) sum += weights[k++] ?? 1;
      times.push(Math.min(end, (k + (target - sum) / (weights[k] ?? 1)) * SAMPLE_MS));
   }
   return times;
}

async function film() {
   const bin = resolve(option('--bin', join(ROOT, 'target', 'release', 'aiden')));
   const seconds = Number(option('--seconds', '16'));
   const fps = Number(option('--fps', '60'));
   const slow = Number(option('--slow', '3'));
   const out = resolve(option('--out', join(OUT, 'timelapse.mp4')));
   const keep = args.includes('--keep');
   if (!existsSync(bin)) throw new Error(`no ${bin}: build it first (cargo build --release -p aiden) or pass --bin`);
   if (!(seconds > 0) || !Number.isInteger(fps) || fps < 1) throw new Error('--seconds takes a positive number, --fps a whole one');
   if (!(slow >= 1)) throw new Error('--slow takes a number of at least 1');
   const wallpaper = resolve(option('--wallpaper', desktopPicture()));
   const panes = (existsSync(OUT) ? readdirSync(OUT) : [])
      .filter(file => /^\d+-turn\.jsonl$/.test(file))
      .sort()
      .map(file => file.slice(0, -'-turn.jsonl'.length));
   if (panes.length === 0) throw new Error(`no recordings in ${OUT}: run record first`);

   // The window, then each pane's welcome at once and its turn at its pace, then the shots.
   const frames = Math.round(seconds * fps);
   const turns = panes.map(nn => timeline(join(OUT, `${nn}-turn.jsonl`)));
   const end = Math.max(...turns.map(turn => turn.ms)) + TAIL_MS;
   const times = shotTimes(end, turns.flatMap(turn => turn.figures), frames, slow);
   const dir = join(OUT, 'frames');
   rmSync(dir, { recursive: true, force: true });
   mkdirSync(dir, { recursive: true });
   const scenario = [
      `size ${WINDOW[0]} ${WINDOW[1]} ${SCALE}`,
      'ready',
      'style islands',
      'decorations lights',
      `glass ${OPACITY}`,
      ...panes.flatMap((nn, i) => [
         ...(i > 0 ? ['split right'] : []),
         `surface-play "${join(OUT, `${nn}-idle.jsonl`)}"`,
         `surface-play "${join(OUT, `${nn}-turn.jsonl`)}" paced`,
      ]),
      // The first shot shows each prompt from its top (the photo), once laid out.
      'wait 300',
      ...everyPane(panes.length, 'scroll 1000'),
      ...times.flatMap((t, i) => [
         ...opening(i, panes.length, Math.round(OPENING_S * fps)),
         ...(i > 0 ? [`wait ${t - (times[i - 1] ?? 0)}`] : []),
         `shot f${String(i).padStart(5, '0')}`,
      ]),
   ];
   writeFileSync(join(dir, 'timelapse.txt'), `${scenario.join('\n')}\n`);
   let started = performance.now();
   run([bin, 'shot', join(dir, 'timelapse.txt'), '--out', dir, '--flat', '--theme', 'light', '--dir', ROOT]);
   const minutes = end / 60_000;
   console.log(`${frames + 1} shots of ${minutes.toFixed(1)} minutes in ${Math.round((performance.now() - started) / 1000)}s`);

   started = performance.now();
   composite(dir, wallpaper, fps, out);
   console.log(`${out} in ${Math.round((performance.now() - started) / 1000)}s`);
   if (!keep) rmSync(dir, { recursive: true, force: true });
}

/**
 * Encodes the shots in `dir` (`fNNNNN.png`, the window with its glass's alpha) at `fps` into
 * `out`: the window centered on `wallpaper` with MARGIN around it at the least, the wallpaper
 * blurred behind the glass, rounded corners and a soft shadow.
 */
function composite(dir: string, wallpaper: string, fps: number, out: string) {
   const even = (n: number) => 2 * Math.round(n / 2);
   const fit = Math.min((FRAME[0] - 2 * MARGIN) / WINDOW[0], (FRAME[1] - 2 * MARGIN) / WINDOW[1]);
   const [w, h] = [even(WINDOW[0] * fit), even(WINDOW[1] * fit)];
   const [x, y] = [(FRAME[0] - w) / 2, (FRAME[1] - h) / 2];
   const radius = RADIUS * fit;
   // The window server's blur radius as a Gaussian's sigma; the shadow's spread, as macOS's.
   const blur = (BLUR * fit) / 3;
   const shadow = { sigma: 22 * fit, pad: 70, drop: 14 * fit, alpha: 0.45 };
   const pad = shadow.pad;
   // The stills: the desktop with the window's shadow on it, the blurred desktop behind the
   // window, and the window's rounded shape.
   const [desk, backdrop, mask] = ['desk.png', 'backdrop.png', 'mask.png'].map(name => join(dir, name));
   const outside = (v: string, size: string) => `max(max(${radius}-${v},${v}-(${size}-1-${radius})),0)`;
   const stills = [
      `[1:v]format=gray,geq=lum='255*clip(${radius}+0.5-hypot(${outside('X', 'W')},${outside('Y', 'H')}),0,1)',split[mask][shape]`,
      `[shape]pad=iw+${2 * pad}:ih+${2 * pad}:${pad}:${pad}:black,gblur=sigma=${shadow.sigma}[halo]`,
      `color=c=black:s=${w + 2 * pad}x${h + 2 * pad}[ink]`,
      `[ink][halo]alphamerge,colorchannelmixer=aa=${shadow.alpha}[shade]`,
      `[0:v]scale=${FRAME[0]}:${FRAME[1]}:force_original_aspect_ratio=increase,crop=${FRAME[0]}:${FRAME[1]},setsar=1,format=rgb24,split[wall][under]`,
      `[under]crop=${w}:${h}:${x}:${y},gblur=sigma=${blur}[backdrop]`,
      `[wall][shade]overlay=${x - pad}:${y - pad + shadow.drop}[desk]`,
   ].join(';');
   run([
      'ffmpeg', '-y', '-v', 'error', '-i', wallpaper, '-f', 'lavfi', '-i', `color=c=black:s=${w}x${h}`,
      '-filter_complex', stills,
      '-map', '[desk]', '-frames:v', '1', desk,
      '-map', '[backdrop]', '-frames:v', '1', backdrop,
      '-map', '[mask]', '-frames:v', '1', mask,
   ]);
   // Each shot over the blurred desktop, cut to the window's shape, onto the desktop.
   const graph = [
      `[0:v]scale=${w}:${h}:flags=lanczos,format=rgba[window]`,
      `[1:v][window]overlay=shortest=1,format=rgb24[glass]`,
      `[glass][2:v]alphamerge[rounded]`,
      `[3:v][rounded]overlay=${x}:${y}:shortest=1,tpad=start_duration=1:start_mode=clone:stop_duration=2.5:stop_mode=clone,format=yuv420p[v]`,
   ].join(';');
   const rate = String(fps);
   mkdirSync(join(out, '..'), { recursive: true });
   // The mask is one frame, which alphamerge repeats: looped, it would never end.
   run([
      'ffmpeg', '-y', '-v', 'error',
      '-framerate', rate, '-i', join(dir, 'f%05d.png'),
      '-loop', '1', '-framerate', rate, '-i', backdrop,
      '-i', mask,
      '-loop', '1', '-framerate', rate, '-i', desk,
      '-filter_complex', graph, '-map', '[v]',
      '-c:v', 'libx264', '-preset', 'slow', '-crf', '18', '-r', rate, '-movflags', '+faststart', out,
   ]);
}

if (command === 'record') await recordSessions();
else if (command === 'film') await film();
else throw new Error('timelapse-video takes record SESSION... or film (see the header)');
