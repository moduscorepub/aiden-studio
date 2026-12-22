// The byte streams Aiden and Ghostty are timed over: tools/aiden/vt-bench.ts feeds them to the VT
// engines headless, tools/aiden/window-bench.ts to the apps in windows. Ghostty's synthetic
// generators (`ghostty-gen`, built in GHOSTTY_SRC, default /work/ghostty), kitty's
// `kitten __benchmark__` streams (tools/aiden/kitten.ts) and this repository's colored
// `git log -p`, each cut to its size and cached in target/vt-bench/corpus.
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { $ } from 'bun';

export const ROOT = resolve(import.meta.dir, '..', '..');
export const GHOSTTY = resolve(process.env.GHOSTTY_SRC ?? '/work/ghostty');
/** Ghostty's corpus generator. */
export const GEN = join(GHOSTTY, 'zig-out', 'bin', 'ghostty-gen');
/** Where corpora are cached. */
const CORPUS_DIR = join(ROOT, 'target', 'vt-bench', 'corpus');
// POSIX quoting also works with hyperfine's shell-free command argument parser.
export const quote = (value: string) => `'${value.replaceAll("'", "'\\''")}'`;
/** `bun kitten.ts NAME`: kitty benchmark NAME's stream. */
const KITTEN = `${quote(process.execPath)} ${quote(join(import.meta.dir, 'kitten.ts'))}`;

/** Corpus name → the shell pipeline writing it (endless; cut at the corpus size). */
export const CORPORA: Record<string, string> = {
   ascii: `${quote(GEN)} +ascii`,
   lines: `${quote(GEN)} +ascii --line-min=20 --line-max=120`,
   utf8: `${quote(GEN)} +utf8 --seed=42 --ascii-printable-only=true`,
   styled: `${quote(GEN)} +styled --seed=42 --style-rate=0.8`,
   unicode: `${quote(GEN)} +styled --seed=42 --weight-two=1 --weight-three=1 --weight-four=0.5 --grapheme-rate=0.1`,
   mixed: `${quote(GEN)} +styled --seed=42 --style-rate=0.3 --weight-two=0.5 --weight-three=0.25 --weight-four=0.1 --grapheme-rate=0.05 --osc8-rate=0.1`,
   osc: `${quote(GEN)} +osc`,
   gitlog: `while git -C ${quote(ROOT)} log -p --color=always --no-ext-diff; do :; done`,
   'kitten-ascii': `${KITTEN} ascii`,
   'kitten-unicode': `${KITTEN} unicode`,
   'kitten-unique-unicode': `${KITTEN} unique_unicode`,
   'kitten-csi': `${KITTEN} csi`,
   'kitten-images': `${KITTEN} images`,
   'kitten-long-escape-codes': `${KITTEN} long_escape_codes`,
};

/** The cache file of corpus `name` (or a variant of it) at `mib` MiB. */
export const corpusPath = (name: string, mib: number) => join(CORPUS_DIR, `${name}-${mib}M.bin`);

/** Gives `ghostty-bench +terminal-stream` the `--scrollback` row limit vt-bench.ts passes (1.4.0 has none). */
const SCROLLBACK_PATCH = join(import.meta.dir, 'ghostty-bench-scrollback.patch');
/** Where Xcode keeps the Metal compiler Ghostty's shaders need; command line tools alone lack it. */
const XCODE = '/Applications/Xcode.app/Contents/Developer';

/** Builds Ghostty's bench tools (`ghostty-bench`, `ghostty-gen`) in GHOSTTY_SRC, patched for `--scrollback`. */
export async function buildGhosttyTools() {
   console.error(`building Ghostty's bench tools in ${GHOSTTY}…`);
   const stream = join(GHOSTTY, 'src', 'benchmark', 'TerminalStream.zig');
   if (!(await Bun.file(stream).text()).includes('scrollback: ?usize')) {
      await $`patch -p1 --forward -d ${GHOSTTY} -i ${SCROLLBACK_PATCH}`;
   }
   const env = { ...process.env };
   if (process.platform === 'darwin' && (await $`xcrun --find metal`.nothrow().quiet()).exitCode !== 0 && existsSync(XCODE)) {
      env.DEVELOPER_DIR = XCODE;
   }
   await $`zig build -Demit-bench -Doptimize=ReleaseFast -Demit-macos-app=false -Dxcframework-target=native`.cwd(GHOSTTY).env(env);
}

/** Writes the first `mib` MiB of corpus `name` to `path` (needs `ghostty-gen`). */
export async function generate(name: string, path: string, mib: number) {
   console.error(`generating ${name} (${mib} MiB)…`);
   mkdirSync(CORPUS_DIR, { recursive: true });
   await $`sh -c ${`${CORPORA[name]} | head -c ${mib * 2 ** 20} > ${quote(path)}`}`;
}

/** Corpus `name` at `mib` MiB, generated (and `ghostty-gen` built) when missing. */
export async function corpus(name: string, mib: number) {
   const path = corpusPath(name, mib);
   if (existsSync(path)) return path;
   if (!existsSync(GEN)) await buildGhosttyTools();
   await generate(name, path, mib);
   return path;
}

/** `path`'s SHA-256, hex. */
export async function sha256(path: string) {
   const hash = createHash('sha256');
   for await (const chunk of Bun.file(path).stream()) hash.update(chunk);
   return hash.digest('hex');
}
