// Films Aiden and Ghostty side by side, both running `time cat` on the same file, started at
// the same instant: the `mixed` corpus of tools/aiden/corpora.ts (Ghostty's own `ghostty-gen`,
// seeded, so anyone can make the same bytes and rerun the command).
//
//   just aiden-race-video [--size MiB] [--display N] [--bin PATH] [--ghostty APP] [--out FILE]
//
// Both apps get tools/aiden/apps.ts's setup on the same grid: Aiden's window (left half of the
// display) sets it, Ghostty (right half) opens on it. Each runs a bash script that prints the
// app, its version and grid, how the file was made and the command, then spins until the file
// `go` exists, which starts both at once. Focus goes back to the app that was frontmost,
// so neither terminal is key. The display (--display, an index into NSScreen.screens, default
// 1: the second) is filmed with `screencapture -v` from 1.5 s before the start to 1.5 s after
// both finished, then encoded to --out (default target/race/mixed-<size>M.mp4).
//
// `time` stops once `cat` has written the last byte. Ghostty has parsed it by then; Aiden's
// daemon has, and its window draws the last of it a moment later, which the video shows.
//
// --size defaults to 512 (MiB: a few seconds of Aiden streaming), --bin to target/release/aiden, --ghostty to
// /Applications/Ghostty.app. Needs Screen Recording and Accessibility for the terminal running
// it, and ffmpeg.
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { parseArgs } from 'node:util';
import { ghosttyFlags, ternSettings } from './apps';
import { CORPORA, corpus, GEN, quote, ROOT } from './corpora';

const { values } = parseArgs({
   options: {
      size: { type: 'string', default: '512' },
      display: { type: 'string', default: '1' },
      bin: { type: 'string', default: join(ROOT, 'target', 'release', 'aiden') },
      ghostty: { type: 'string', default: '/Applications/Ghostty.app' },
      out: { type: 'string' },
   },
});
const mib = Number(values.size);
if (!Number.isSafeInteger(mib) || mib < 1) throw new Error('--size: expected whole MiB');
const bin = resolve(values.bin);
const ghosttyApp = resolve(values.ghostty);
const out = resolve(values.out ?? join(ROOT, 'target', 'race', `mixed-${mib}M.mp4`));
if (!existsSync(bin)) throw new Error(`no ${bin}: build it (cargo build --release -p aiden) or pass --bin`);
if (!existsSync(ghosttyApp)) throw new Error(`no ${ghosttyApp}: pass --ghostty`);
/** Aiden's default scrollback, both apps'. */
const SCROLLBACK = 200_000;
/** Points around and between the windows. */
const MARGIN = 40;

const file = await corpus('mixed', mib);
const made = `${CORPORA.mixed?.replace(quote(GEN), 'ghostty-gen')} | head -c ${mib * 2 ** 20} > ${basename(file)}`;

/** Runs `lines` in System Events; its output. */
function systemEvents(...lines: string[]) {
   const script = ['tell application "System Events"', ...lines, 'end tell'];
   const run = Bun.spawnSync(['osascript', ...script.flatMap(line => ['-e', line])]);
   if (run.exitCode !== 0) throw new Error(`System Events: ${run.stderr.toString().trim()}`);
   return run.stdout.toString().trim();
}
const process_ = (pid: number) => `(first process whose unix id is ${pid})`;
/** Whether `pid` shows a window yet (System Events may not know the process yet either). */
function windowed(pid: number) {
   try {
      return Number(systemEvents(`count windows of ${process_(pid)}`)) > 0 || undefined;
   } catch {
      return undefined;
   }
}

/** Polls `probe` every 50 ms until it gives a value; throws `failure` after `ms`. */
async function until<T>(probe: () => T | undefined, ms: number, failure: string) {
   for (const end = performance.now() + ms; performance.now() < end; await Bun.sleep(50)) {
      const value = probe();
      if (value !== undefined) return value;
   }
   throw new Error(failure);
}

// The display's visible area, in points from the main display's top left.
const jxa = `ObjC.import('AppKit');
   const screens = $.NSScreen.screens, s = screens.objectAtIndex(${Number(values.display)});
   const top = screens.objectAtIndex(0).frame.size.height, v = s.visibleFrame;
   JSON.stringify(screens.count > ${Number(values.display)} && { x: v.origin.x, y: top - v.origin.y - v.size.height, width: v.size.width, height: v.size.height });`;
const area: { x: number; y: number; width: number; height: number } | false = JSON.parse(Bun.spawnSync(['osascript', '-l', 'JavaScript', '-e', jxa]).stdout.toString());
if (!area) throw new Error(`no display ${values.display}`);
const frontmost = Number(systemEvents('get unix id of first process whose frontmost is true'));

const dir = mkdtempSync('/tmp/race-');
const go = join(dir, 'go');
const script = join(dir, 'race.sh');
// $1 is the app's directory: it reports the grid there until `show`, then `ready` and `done`.
writeFileSync(
   script,
   `cd ${quote(dirname(file))} || exit 1
until [ -e "$1/show" ]; do stty size >"$1/grid.tmp" && mv "$1/grid.tmp" "$1/grid"; sleep 0.1; done
read -r rows cols < <(stty size)
printf '\\033[H\\033[2J\\033[3J%s %s, %s×%s\\n# %s\\n$ time cat %s\\n' "$TERM_PROGRAM" "$TERM_PROGRAM_VERSION" "$cols" "$rows" ${quote(made)} ${quote(basename(file))}
: >"$1/ready"
until [[ -e ${quote(go)} ]]; do :; done
time cat ${quote(basename(file))}
printf '$ '
: >"$1/done"
exec sleep 86400
`,
);
const appDir = (app: string) => {
   const path = join(dir, app);
   mkdirSync(path);
   return path;
};
/** `app`'s grid once it has held still for half a second. */
async function gridOf(path: string) {
   let last = '';
   let held = 0;
   return until(
      () => {
         const now = existsSync(join(path, 'grid')) ? readFileSync(join(path, 'grid'), 'utf8').trim() : '';
         held = now && now === last ? held + 1 : 0;
         last = now;
         return held >= 10 ? now : undefined;
      },
      15_000,
      `no steady grid in ${path}`,
   );
}

// Aiden, on a private daemon and settings, sized and placed on the left.
const ternDir = appDir('aiden');
const shell = join(ternDir, 'shell');
writeFileSync(shell, `#!/bin/sh\nexec /bin/bash ${quote(script)} ${quote(ternDir)}\n`, { mode: 0o755 });
writeFileSync(join(ternDir, 'settings.json'), JSON.stringify({ ...ternSettings(SCROLLBACK), shell }));
const daemon = join(ternDir, 'daemon.sock');
const control = join(ternDir, 'control.sock');
const { AIDEN_PERF: _printed, ...inherited } = process.env;
const aiden = Bun.spawn([bin, '--control', control], {
   cwd: ternDir,
   env: { ...inherited, AIDEN_DAEMON_SOCKET: daemon, AIDEN_CONFIG_DIR: ternDir },
   stdout: 'ignore',
   stderr: 'ignore',
});
let ghostty = 0;
let recorder: Bun.Subprocess | undefined;
const raw = join(dir, 'take.mov');
try {
   await until(() => windowed(aiden.pid), 30_000, 'Aiden never showed a window');
   const width = Math.floor((area.width - 3 * MARGIN) / 2);
   const height = Math.floor(Math.min(area.height - 2 * MARGIN, width * 0.72));
   const top = area.y + Math.floor((area.height - height) / 2);
   // Size before position: macOS keeps a tall window's frame on screen by moving it.
   systemEvents(`set size of window 1 of ${process_(aiden.pid)} to {${width}, ${height}}`, `set position of window 1 of ${process_(aiden.pid)} to {${area.x + MARGIN}, ${top}}`);
   const grid = await gridOf(ternDir);

   // Ghostty on Aiden's grid, placed on the right.
   const ghosttyDir = appDir('ghostty');
   const flags = [...ghosttyFlags(SCROLLBACK, grid), `--working-directory=${ghosttyDir}`, '-e', '/bin/bash', script, ghosttyDir];
   if (Bun.spawnSync(['open', '-n', '-a', ghosttyApp, '--args', ...flags]).exitCode !== 0) throw new Error(`open ${ghosttyApp} failed`);
   ghostty = await until(() => Number(Bun.spawnSync(['pgrep', '-n', '-f', '--', `--working-directory=${ghosttyDir}`]).stdout.toString()) || undefined, 15_000, 'Ghostty never started');
   await until(() => windowed(ghostty), 15_000, 'Ghostty never showed a window');
   // Moved onto another display's scale, Ghostty sizes its cells anew: it is nudged a cell's
   // worth at a time until its grid is Aiden's again.
   const window = `window 1 of ${process_(ghostty)}`;
   const [rows = 0, cols = 0] = grid.split(' ').map(Number);
   for (let tries = 0; ; tries++) {
      const [w = 0, h = 0] = systemEvents(`get size of ${window}`).split(', ').map(Number);
      systemEvents(`set position of ${window} to {${area.x + area.width - MARGIN - w}, ${top}}`);
      const now = await gridOf(ghosttyDir);
      if (now === grid) break;
      if (tries === 8) throw new Error(`Ghostty's grid is ${now}, Aiden's ${grid}`);
      const [r = 1, c = 1] = now.split(' ').map(Number);
      const size = [w + Math.sign(cols - c) * Math.ceil((w - 20) / c), h + Math.sign(rows - r) * Math.ceil((h - 20) / r)];
      systemEvents(`set size of ${window} to {${size.join(', ')}}`);
   }

   systemEvents(`set frontmost of ${process_(frontmost)} to true`);
   for (const app of [ternDir, ghosttyDir]) writeFileSync(join(app, 'show'), '');
   await until(() => (existsSync(join(ternDir, 'ready')) && existsSync(join(ghosttyDir, 'ready'))) || undefined, 10_000, 'the scripts never got ready');

   recorder = Bun.spawn(['screencapture', '-x', '-v', `-R${area.x},${area.y},${area.width},${area.height}`, raw], { stdin: 'pipe' });
   await Bun.sleep(1500);
   // Both scripts spin on a shell builtin until `go` exists, so they start within microseconds.
   writeFileSync(go, '');
   console.error(`racing ${basename(file)} on ${grid} (rows cols)…`);
   await until(() => (existsSync(join(ternDir, 'done')) && existsSync(join(ghosttyDir, 'done'))) || undefined, 600_000, 'the race never finished');
   await Bun.sleep(1500);
   // A key on its stdin ends the recording.
   recorder.stdin.write('\n');
   await recorder.stdin.end();
   await recorder.exited;

   mkdirSync(dirname(out), { recursive: true });
   const encode = Bun.spawnSync(
      ['ffmpeg', '-v', 'error', '-y', '-i', raw, '-vf', "scale='min(3840,iw)':-2", '-c:v', 'libx264', '-preset', 'medium', '-crf', '18', '-pix_fmt', 'yuv420p', '-movflags', '+faststart', out],
      { stderr: 'inherit' },
   );
   if (encode.exitCode !== 0) throw new Error(`ffmpeg: exit ${encode.exitCode}`);
   console.log(out);
} finally {
   recorder?.kill();
   Bun.spawnSync([bin, 'ctl', '--control', control, 'quit']);
   if (ghostty) process.kill(ghostty, 'SIGTERM');
   await Promise.race([aiden.exited, Bun.sleep(5000)]);
   aiden.kill('SIGKILL');
   Bun.spawnSync(['pkill', '-KILL', '-f', '--', `daemon --socket ${daemon}`]);
   rmSync(dir, { recursive: true, force: true });
}
