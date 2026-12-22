// Records Aiden's feature demo video on macOS: a live window driven over its control channel
// while `screencapture -v` films its frame plus a margin of desktop, then encoded to an mp4.
//
//   bun tools/aiden/demo-video.ts [--bin PATH] [--cwd DIR] [--frame X,Y,W,H] [--pad PX]
//                                [--out FILE] [--keep]
//
// The scene (see `scene`): the glass HUD (opacity 0→100 and blur 0→100, each back to the
// saved value), a blank omp started in --cwd, the three chat styles each with omp's ⌥P model
// menu, a browser block opened beside it (the smooth resize) loading example.com, two more
// tabs, the tab peek and Mission Control.
//
// The window runs on a private config dir (AIDEN_CONFIG_DIR, a copy of the user's
// settings.json, so it looks like the user's Aiden and saves nothing back) with its own
// daemon; both go when the run ends. It is placed at --frame (screen points, top-left
// origin; default 552,685,1269,535) and kept key through System Events (no clicks, so no
// cursor in the shot) whenever another app takes focus. Put the frame over bare wallpaper:
// the glass shows whatever is behind it. The recording is the frame grown by --pad
// (default 48) on every side.
//
// Needs Screen Recording and Accessibility for the terminal running it, and ffmpeg.
// --bin defaults to target/debug/aiden, --cwd to the repo root (the reference take used
// /work/pi), --out to target/demo/aiden-demo.mp4; --keep keeps the raw .mov beside it.
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { homedir, tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

const ROOT = join(import.meta.dir, '..', '..');

const args = process.argv.slice(2);
const option = (flag: string, fallback: string) => {
   const at = args.indexOf(flag);
   return at >= 0 && at + 1 < args.length ? args[at + 1] : fallback;
};
const bin = option('--bin', join(ROOT, 'target', 'debug', 'aiden'));
const cwd = option('--cwd', ROOT);
const frame = option('--frame', '552,685,1269,535').split(',').map(Number);
const pad = Number(option('--pad', '48'));
const out = option('--out', join(ROOT, 'target', 'demo', 'aiden-demo.mp4'));
const keep = args.includes('--keep');
if (frame.length !== 4 || frame.some(n => !Number.isFinite(n))) throw new Error('--frame takes X,Y,W,H');
if (!(pad >= 0)) throw new Error('--pad takes a number');
if (!existsSync(bin)) throw new Error(`no ${bin}: build it first or pass --bin`);
const [x, y, w, h] = frame;

const dir = mkdtempSync(join(tmpdir(), 'aiden-demo-'));
const control = join(dir, 'control.sock');
const env = { ...process.env, AIDEN_CONFIG_DIR: dir };
const settings = join(homedir(), 'Library', 'Application Support', 'Aiden', 'settings.json');
if (existsSync(settings)) copyFileSync(settings, join(dir, 'settings.json'));

/** Sends one control command; its JSON reply. */
async function ctl(...command: string[]) {
   const run = Bun.spawn([bin, 'ctl', '--control', control, ...command], { env, stderr: 'pipe' });
   const reply = await new Response(run.stdout).text();
   if ((await run.exited) !== 0 || reply.includes('"ok":false')) {
      console.error(`ctl ${command.join(' ')}: ${reply.trim()} ${await new Response(run.stderr).text()}`);
   }
   return reply;
}

/** Presses `combo` (`Meta+k`, `Left`, `Control+Alt+Down`, …) and waits `ms`. */
async function key(combo: string, ms = 0) {
   await ctl('key', combo);
   await Bun.sleep(ms);
}

/** Presses `combo` `n` times, `ms` apart: a slider sweep. */
async function repeat(combo: string, n: number, ms = 30) {
   for (let i = 0; i < n; i++) await key(combo, ms);
}

/** Types `text` a key at a time with human gaps around `base` ms (longer after spaces, the odd hesitation). */
async function type(text: string, base = 75) {
   for (const ch of text) {
      await ctl('type', JSON.stringify(ch));
      let gap = Math.min(180, Math.max(35, base + gauss() * 25));
      if (ch === ' ') gap += 20 + Math.random() * 50;
      if (Math.random() < 0.05) gap += 80 + Math.random() * 100;
      await Bun.sleep(gap);
   }
}

/** A standard normal sample (Box–Muller). */
function gauss() {
   return Math.sqrt(-2 * Math.log(1 - Math.random())) * Math.cos(2 * Math.PI * Math.random());
}

/** Waits until `selector` matches in the window; false after `ms`. */
async function until(selector: string, ms: number) {
   for (const end = Date.now() + ms; Date.now() < end; await Bun.sleep(200)) {
      if (/"count":[1-9]/.test(await ctl('tree', selector))) return true;
   }
   console.error(`timed out waiting for ${selector}`);
   return false;
}

/** The `osascript` argv running `lines` against process `pid` (`p`) in System Events. */
function systemEvents(pid: number, ...lines: string[]) {
   const script = ['tell application "System Events"', `set p to first process whose unix id is ${pid}`, ...lines, 'end tell'];
   return ['osascript', ...script.flatMap(line => ['-e', line])];
}

/** The demo: every step's pause is tuned so the whole take runs about 47 s. */
async function scene() {
   // Glass HUD: opacity 60 → 0 → 100 → 60, then blur 44 → 0 → 100 → 44 (the saved values
   // in the reference settings; Esc keeps whatever the sliders end on).
   await key('Meta+k', 300);
   await type('opacity');
   await Bun.sleep(350);
   await key('Enter', 500);
   await repeat('Left', 12);
   await Bun.sleep(350);
   await repeat('Right', 20);
   await Bun.sleep(350);
   await repeat('Left', 8);
   await Bun.sleep(450);
   await key('Down', 300);
   await repeat('Left', 11);
   await Bun.sleep(350);
   await repeat('Right', 25, 25);
   await Bun.sleep(350);
   await repeat('Left', 14);
   await Bun.sleep(500);
   await key('Escape', 400);

   // A blank omp; its transcript mounts as a native surface in the saved chat style.
   await type('omp');
   await Bun.sleep(200);
   await key('Enter');
   await until('.sf-chat-reader, .sf-chat-spine, .sf-chat-console', 30_000);
   await Bun.sleep(800);

   // Chat styles Reader, Spine, Console (palette order), each showing omp's ⌥P model menu.
   for (const downs of [0, 1, 2]) {
      await key('Meta+k', 250);
      await type('chat style', 60);
      await Bun.sleep(350);
      await repeat('Down', downs, 250);
      await key('Enter', 900);
      await key('Alt+p', 1400);
      await key('Escape', 500);
   }

   // A browser block beside omp (the panes resize smoothly), its address typed.
   await key('Shift+Meta+b', 900);
   await type('example.com');
   await Bun.sleep(250);
   await key('Enter', 2200);

   // Two more tabs so the peek and Mission Control have something to show.
   await key('Meta+t', 600);
   await type('git log --oneline --graph', 60);
   await Bun.sleep(150);
   await key('Enter', 900);
   await key('Meta+t', 600);
   await type('top -o cpu', 60);
   await Bun.sleep(150);
   await key('Enter', 1200);

   // Peek strip: back to the omp + browser tab and zoom into it; then Mission Control.
   await key('Control+Alt+Down', 1200);
   await key('Left', 450);
   await key('Left', 600);
   await key('Enter', 1300);
   await key('Control+Alt+Up', 1500);
   for (const arrow of ['Right', 'Right', 'Left']) await key(arrow, 450);
   await key('Left', 600);
   await key('Enter', 1800);
}

const app = Bun.spawn([bin, cwd, '--control', control], { env, stdout: 'ignore', stderr: 'inherit' });
const raw = join(dir, 'take.mov');
let keeper: Timer | undefined;
try {
   for (let i = 0; i < 300 && !existsSync(control); i++) await Bun.sleep(100);
   await ctl('stats');

   // Size before position: macOS keeps a tall window's frame on screen by moving it.
   const windows = systemEvents(app.pid, 'count windows of p');
   for (let i = 0; i < 50 && Bun.spawnSync(windows).stdout.toString().trim() === '0'; i++) await Bun.sleep(100);
   Bun.spawnSync(systemEvents(app.pid, `set size of window 1 of p to {${w}, ${h}}`));
   Bun.spawnSync(systemEvents(app.pid, `set position of window 1 of p to {${x}, ${y}}`));

   // Park the pointer off the shot, raise the window and keep it key (off the event loop,
   // so the scene's timing holds).
   Bun.spawnSync(['cliclick', `m:${x + w + pad + 200},${y}`]);
   const focus = systemEvents(
      app.pid,
      'if not frontmost of p then',
      'set frontmost of p to true',
      'set value of attribute "AXMain" of window 1 of p to true',
      'end if',
   );
   Bun.spawnSync(focus);
   keeper = setInterval(() => Bun.spawn(focus), 400);
   await Bun.sleep(600);

   const recorder = Bun.spawn(['screencapture', '-x', '-v', `-R${x - pad},${y - pad},${w + 2 * pad},${h + 2 * pad}`, raw]);
   await Bun.sleep(1200);
   try {
      await scene();
   } finally {
      await Bun.sleep(600);
      recorder.kill('SIGINT');
      await recorder.exited;
   }

   // Trim most of the pre-roll; h264 wants even dimensions.
   mkdirSync(dirname(out), { recursive: true });
   const [cropW, cropH] = [w + 2 * pad, h + 2 * pad].map(n => n - (n % 2));
   const encode = Bun.spawnSync(
      ['ffmpeg', '-v', 'error', '-y', '-ss', '0.6', '-i', raw, '-vf', `crop=${cropW}:${cropH}:0:0,fps=60`,
         '-c:v', 'libx264', '-preset', 'slow', '-crf', '18', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', out],
      { stderr: 'inherit' },
   );
   if (encode.exitCode !== 0) throw new Error(`ffmpeg: exit ${encode.exitCode}`);
   if (keep) copyFileSync(raw, out.replace(/\.mp4$/, '') + '.mov');
   console.log(out);
} finally {
   clearInterval(keeper);
   await ctl('quit');
   await app.exited;
   Bun.spawnSync(['pkill', '-f', `daemon --socket ${join(dir, 'daemon.sock')}`]);
   rmSync(dir, { recursive: true, force: true });
}
