// Vendors omp's built-in themes into Aiden: `dark.json`, `light.json` and every
// theme in `defaults.json` (a `{ <name>: <theme> }` map) from omp's theme data directory, bundled as one JSON file that
// `app/aiden/src/themes.rs` embeds.
//
//   bun tools/aiden/omp-themes.ts [path/to/pi] [--out FILE]
//
// Writes `app/aiden/themes/omp.json` (or FILE: the theme gallery's preview bundle, read through
// `AIDEN_THEMES`) = { source, themes: { <name>: <theme json without $schema> } }, names sorted,
// `source` the pi commit the themes came from. The pi checkout defaults to `OMP_SRC` or /work/pi.
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';

const ROOT = join(import.meta.dir, '..', '..');
const args = process.argv.slice(2);
const outAt = args.indexOf('--out');
const OUT_FILE =
   outAt === -1 ? join(ROOT, 'app', 'aiden', 'themes', 'omp.json') : args.splice(outAt, 2)[1];
if (!OUT_FILE) throw new Error('--out needs a file');
const PI = args[0] ?? process.env.OMP_SRC ?? '/work/pi';
const DIR = join(PI, 'packages', 'tui', 'src', 'theme', 'data');

const read = (file: string) => JSON.parse(readFileSync(join(DIR, file), 'utf8'));
const entries: [string, Record<string, unknown>][] = [
   ['dark.json', read('dark.json')],
   ['light.json', read('light.json')],
];
const defaults: Record<string, Record<string, unknown>> = read('defaults.json');
for (const name in defaults) entries.push([`defaults.json#${name}`, defaults[name]]);

const themes: Record<string, unknown> = {};
for (const [file, { $schema: _, ...theme }] of entries) {
   if (typeof theme.name !== 'string' || typeof theme.colors !== 'object') {
      throw new Error(`${file}: not an omp theme (needs name and colors)`);
   }
   if (theme.name in themes) throw new Error(`${file}: duplicate theme ${theme.name}`);
   themes[theme.name] = theme;
}

const sorted = Object.fromEntries(Object.keys(themes).sort().map(name => [name, themes[name]]));
const head = Bun.spawnSync(['git', '-C', PI, 'rev-parse', 'HEAD']);
const source = head.success ? head.stdout.toString().trim() : 'unknown';

mkdirSync(dirname(OUT_FILE), { recursive: true });
writeFileSync(OUT_FILE, `${JSON.stringify({ source, themes: sorted }, null, '\t')}\n`);
console.log(`${Object.keys(sorted).length} themes from ${PI} @ ${source.slice(0, 12)}`);
