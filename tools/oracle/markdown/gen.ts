// Markdown oracle: runs the prototype's own `renderMarkdown` (extracted from index.html by line
// range) under Bun and writes JSON fixtures for `lib/markdown/tests/oracle.rs` and kit's
// `markdown_dom.rs`. Code blocks are recorded plain: the prototype's keyword tokenizer `hl` is
// replaced by its escaper, since Aiden highlights code with syntect instead.
// Callouts are then brought to the omp rich-block spec (`spec.ts`): titled `> [!KIND] Title`
// quotes and aliases are callouts, and every callout opens with its title line.
//
//   bun tools/oracle/markdown/gen.ts [path/to/index.html]
//
// Writes `lib/markdown/tests/fixtures/<name>.json` = { src, skipTitle, html, mermaid, heads }
// for every seed page, every doc the Engine writes (several prompts), their shelf-preview
// variants, and synthetic edge cases.
import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { followSpec } from './spec';

const ROOT = join(import.meta.dir, '..', '..', '..');
const HTML = process.argv[2] ?? join(ROOT, 'research', 'explorations', 'agent-canvas', 'workspace', 'index.html');
const OUT = join(ROOT, 'lib', 'markdown', 'tests', 'fixtures');

const page = readFileSync(HTML, 'utf8');
const lines = page.split('\n');

/** 1-based inclusive line range, checked against the expected first/last line so a drifted
 * index.html fails loudly instead of producing a silently wrong oracle. */
function range(from: number, to: number, first: string, last: string): string {
	const body = lines.slice(from - 1, to);
	if (!body[0].startsWith(first)) throw new Error(`L${from}: expected ${JSON.stringify(first)}, got ${JSON.stringify(body[0])}`);
	if (!body[body.length - 1].startsWith(last)) throw new Error(`L${to}: expected ${JSON.stringify(last)}, got ${JSON.stringify(body[body.length - 1])}`);
	return body.join('\n');
}

const escSrc = range(966, 966, 'const esc = ', 'const esc = ');
const iconSrc = range(1002, 1030, 'const IC = {', 'const icon = ');
const mdSrc = range(1068, 1200, 'const ART_PATH = ', '}');
let engineSrc = range(1309, 2024, 'const Engine = (() => {', '})();');

// Expose the Engine's private doc builders (and the tracer, whose return value is the `trace`
// argument of `auditMd`).
const EXPORT_ANCHOR = '  return {\n    analyze,';
if (engineSrc.split(EXPORT_ANCHOR).length !== 2) throw new Error('Engine export anchor not found exactly once');
engineSrc = engineSrc.replace(EXPORT_ANCHOR, '  return {\n    auditMd, changeMd, tracer,\n    analyze,');

// `hl` is a function declaration, so its binding can be replaced with the plain escaper.
const factory = new Function('Clock', [
	escSrc,
	iconSrc,
	mdSrc,
	engineSrc,
	'hl = code => esc(code);',
	'return { renderMarkdown, Engine };'
].join('\n'));

const fakeClock = { now: () => 0, sleep: async () => {} };
// Agent stand-in for the tracer script: every action resolves immediately.
const quiet = { think: async () => {}, tool: async () => {}, say: async () => {} };
const api = factory(fakeClock) as {
	renderMarkdown: (src: string, opt?: { skipTitle?: boolean }) => { html: string; mermaid: string[]; heads: { id: string; text: string }[] };
	// The run context `analyze` returns is only threaded back into the Engine, never inspected.
	Engine: {
		analyze: (prompt: string) => unknown;
		auditMd: (c: unknown, trace: string) => string;
		changeMd: (c: unknown) => string;
		tracer: (a: typeof quiet, c: unknown) => Promise<string>;
	};
};

/* ---- sources ---- */

type Doc = { name: string; src: string; skipTitle: boolean };
const docs: Doc[] = [];
const addDoc = (name: string, src: string) => {
	docs.push({ name, src, skipTitle: true });
	docs.push({ name: `${name}.full`, src, skipTitle: false });
	// Shelf-tile preview (index.html L2570): drop `# ` lines and mermaid fences, clip to 900. As in
	// aiden-app's `preview_source`, a clip moves back to the last line break: a mid-line cut
	// leaves fragments (a bare `##`, a trailing space) that CommonMark reads differently from the
	// prototype's regexes.
	const kept = src.split('\n').filter(l => !/^#\s/.test(l)).join('\n').replace(/```mermaid[\s\S]*?```/g, '');
	const clipped = kept.slice(0, 900);
	const lineEnd = clipped.lastIndexOf('\n');
	const short = kept.length <= 900 || lineEnd < 0 ? clipped : clipped.slice(0, lineEnd);
	docs.push({ name: `${name}.preview`, src: short, skipTitle: false });
};

// Seed docs, read exactly like `seedText` does. Diagram seeds hold mermaid sources, which the
// prototype never renders as markdown.
const docSeeds = new Set([...page.matchAll(/kind: 'doc'[^\n]*seedText\('seed-([^']+)'\)/g)].map(m => m[1]));
for (const m of page.matchAll(/<script type="text\/markdown" id="seed-([^"]+)">([\s\S]*?)<\/script>/g)) {
	if (!docSeeds.has(m[1])) continue;
	addDoc(`seed-${m[1]}`, m[2].replace(/^\n+/, '').replace(/\s+$/, '') + '\n');
}

// Docs the Engine writes, for a spread of prompts (auth/non-auth × rate/cache/retry/log/generic).
const PROMPTS = [
	'audit the auth module and add rate limiting',
	'refactor the billing service and add caching',
	'review the payments service, then add retries',
	'harden the search module and add logging',
	'clean up the notifications module',
	'investigate the export pipeline and add a rate limit',
	'improve the checkout flow and add input validation',
	'secure the session handling, then fix password reset emails'
];
for (const prompt of PROMPTS) {
	const c = api.Engine.analyze(prompt);
	const trace = await api.Engine.tracer(quiet, c);
	const base = `engine-${prompt.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '')}`;
	addDoc(`${base}-audit`, api.Engine.auditMd(c, trace));
	addDoc(`${base}-change`, api.Engine.changeMd(c));
}

// Synthetic edge cases.
const EDGE: Record<string, string> = {
	'escaping': `Less < more & "quotes" and 'apostrophes' > all.\n\nA \`<b>tag</b> & "code"\` span.`,
	'inline-code-refs': 'See `docs/auth-architecture.md`, `diagrams/request-flow.mmd`, `docs/bad path.md`, `docs/x.txt` and `src/auth/session.ts`.',
	'inline-links': 'Read [the audit](docs/billing-audit.md), [MDN](https://developer.mozilla.org/en-US/) and [`code` link](docs/a.md).\n\nBroken [link] (x) and [spaced](a b).\n\nA [link with & amp](https://example.com/?a=1&b=2).',
	'inline-emphasis': '**bold** and *em* and _em_ and ~~gone~~.\n\n(*paren*) *end*. *comma*, *semi*; *colon*: and snake_case_name and a * lone star.\n\n~~del **bold**~~ and *em with `code`*.',
	'inline-code-in-strong': '**`POST /login`** is the `hot` path; *`em code`* and ~~`del code`~~.',
	'headings': '# Title\n\n## Second level\n\n### Third: with `code` & "punct"!\n\n#### Fourth\n\n####### Seventh is a paragraph\n\n#NoSpace is a paragraph\n\n##   Padded heading   \n\n## Ünïcödé — dashes -- here',
	'headings-title-not-first': 'Intro paragraph.\n\n# Title after text\n\n# Another title',
	'rules': 'Above\n\n---\n\n***\n\n  -----  \n\nBelow',
	'quotes': '> A quote\n> across lines\n\n> > nested quote\n\n>no space\n> - list in quote\n> - second',
	'callouts': '> [!NOTE]\n> Note body with `code`.\n\n> [!TIP]\n> Tip.\n\n> [!WARNING]\n> Warn.\n\n> [!IMPORTANT]\n> Important.\n\n> [!CAUTION]\n> Caution.\n\n> [!note]\n> lowercase kind\n\n> [!NOTE] trailing text makes it a quote\n\n> [!DANGER]\n> unknown kind is a quote',
	'callout-rich': '> [!WARNING]\n> ## Heading inside\n>\n> - item one\n> - [x] done item\n>\n> ```ts\n> const x = 1;\n> ```\n>\n> ```mermaid\n> flowchart LR\n>   a --> b\n> ```\n\n```mermaid\ngraph TD\n  x --> y\n```',
	'tables': '| Left | Center | Right | None |\n| :--- | :---: | ---: | --- |\n| a | b | c | d |\n| `code` | **bold** | [l](docs/a.md) | e |\n\nno | pipes | edge\n--- | --- | ---\n1 | 2 | 3\n\n| Missing | Cells | Here |\n| --- | --- | --- |\n| only one |\n| x | y | z | extra |\n| | empty first | |',
	'table-severity': '| Sev | Label | Notes |\n| --- | --- | --- |\n| High | high | HIGH |\n| Medium | medium | Mid |\n| Low | low | lower |\n| critical | High risk | high |',
	'table-edge': '| Head only | Table |\n| --- | --- |\n\nText | with pipe but no delimiter\nnext line\n\n| A | B |\n|:---:|---:|\n| 1 | 2 |\n\nafter table',
	'lists-unordered': '- one\n- two\n  continued lazily\n- three\n\nBetween.\n\n* star\n\nAnd.\n\n+ plus',
	'lists-ordered': '1. first\n2. second\n10. tenth',
	'lists-nested': '- parent\n  - child one\n  - child two\n    - grandchild\n  back in child\n- parent two\n  1. ordered child\n  2. ordered child two',
	'lists-tasks': '- [ ] open\n- [x] done\n- [X] done upper\n- [y] not a task\n- [ ]no space\n- plain in task list\n  - [x] nested done',
	'code-fences': '```ts\nimport { a } from "./b";\nexport const x = 1_000; // comment\n```\n\n~~~bash\n# comment\necho "hi" $HOME\n~~~\n\n```\nplain <text> & stuff\n```\n\n```TS\nconst Upper = 1;\n```\n\n``` c++ \nint main() { return 0; }\n```\n\n```ts\nunterminated fence\nconst y = 2;',
	'code-fence-empty': '```js\n```\n\n```yaml\nkey: "value" # trailing\nlist:\n  - 1.5\n```\n\n```mermaid\n```\n\n```mermaid\n   sequenceDiagram\n  A->>B: hi\n```',
	'paragraph-interrupts': 'para line one\npara line two\n# heading interrupts\npara\n```\nfence interrupts\n```\npara\n> quote interrupts\n\npara\n- list interrupts\n\npara\n1. ordered interrupts',
	'crlf': '# Title\r\n\r\nLine one\r\nLine two\rclassic mac\r\n\r\n- a\r\n- b\r\n',
	'unicode': 'Emoji 🚀 and **fête** and *naïve* and `ünï.md` and ~~ß~~.\n\n## Straße & Café 🚀\n\nNBSP\u00a0*em*\u00a0here and\u3000*ideographic*\u3000space.',
	'whitespace-only': '   \n\t\n',
	'empty': ''
};
for (const name in EDGE) {
	docs.push({ name: `edge-${name}`, src: EDGE[name], skipTitle: false });
	docs.push({ name: `edge-${name}.skip`, src: EDGE[name], skipTitle: true });
}

/* ---- write ---- */

mkdirSync(OUT, { recursive: true });
for (const f of readdirSync(OUT)) if (f.endsWith('.json')) rmSync(join(OUT, f));

const seen = new Set<string>();
for (const d of docs) {
	if (seen.has(d.name)) throw new Error(`duplicate fixture ${d.name}`);
	seen.add(d.name);
	const r = api.renderMarkdown(d.src, { skipTitle: d.skipTitle });
	const fixture = { src: d.src, skipTitle: d.skipTitle, html: followSpec(d.src, r.html), mermaid: r.mermaid, heads: r.heads };
	writeFileSync(join(OUT, `${d.name}.json`), JSON.stringify(fixture, null, '\t') + '\n');
}

console.log(`wrote ${docs.length} markdown fixtures to ${OUT}`);
