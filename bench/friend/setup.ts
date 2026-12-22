// Workspaces for ui-agent-bench: the tasks, the shared caches (fonts, Electron's node_modules,
// Cargo's build directory, a snapshot of AidenKit's source), one warm template per framework,
// the reference renders, and the trial copies made from the templates. All of it lives outside
// this repository (trial copies in fresh temp dirs), so an agent's cwd has no aiden ancestor (no
// project config, Cargo config or context files leak in) and AidenKit's source leads nowhere
// near this benchmark's references, results or examples.
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

/** The frameworks under test, in report order. */
export const FRAMEWORKS = ['aiden', 'electron', 'gpui', 'rune'] as const;
export type Framework = (typeof FRAMEWORKS)[number];

/** How the prompt and the report name each framework. */
export const FRAMEWORK_NAMES: Record<Framework, string> = {
	aiden: 'AidenKit',
	electron: 'Electron',
	gpui: 'GPUI',
	rune: 'Rune',
};

/** The repository root. */
export const ROOT = join(import.meta.dir, '../..');
/** This benchmark's directory. */
export const BENCH = import.meta.dir;

const STARTERS = join(BENCH, 'starters');
const TASKS = join(BENCH, 'tasks');
const GEIST = join(ROOT, 'lib/theme-rbc/fonts/GeistVariable.ttf');
/**
 * What of this checkout the AidenKit snapshot holds: the workspace manifest, lockfile and
 * toolchain, the crates, the patched sources and the docs. Not `bench/`, where this benchmark's
 * references, results and examples live.
 */
const SNAPSHOT = ['Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', 'lib', 'app', 'vendor', 'docs'];
/** Static Geist instances GPUI's macOS text system needs (it picks no weight from the variable font). */
const GEIST_INSTANCES: Record<string, number> = { 'Geist-Medium.ttf': 500, 'Geist-SemiBold.ttf': 600, 'Geist-Bold.ttf': 700 };
const FONTS: Record<Framework, string[]> = {
	aiden: ['GeistVariable.ttf'],
	electron: ['GeistVariable.ttf'],
	gpui: ['GeistVariable.ttf', ...Object.keys(GEIST_INSTANCES)],
	rune: ['GeistVariable.ttf'],
};
/** Build output a copy never carries: each trial builds into its own `target/`. */
const UNCOPIED: Record<string, true> = { target: true, node_modules: true, 'shot.png': true };

/** A checklist item the judge scores. */
export interface Check {
	id: string;
	check: string;
}

/**
 * A design to build: `tasks/<id>/` holds the agent's spec (`DESIGN.md`), its reference source
 * (`reference.html`, never given to the agent) and `task.json`.
 */
export interface Task {
	id: string;
	dir: string;
	/** Times (ms after the first frame) the reference and the work are shot at; `null` for a still screen, shot once as it first appears. */
	frames: number[] | null;
	checks: Check[];
}

/** One reference image: a still (`ms` null) or the frame at `ms`, named as the workspace's `design/` holds it. */
export interface Frame {
	ms: number | null;
	file: string;
}

/** Every task under `tasks/`, sorted by id. */
export function loadTasks(): Task[] {
	return readdirSync(TASKS, { withFileTypes: true })
		.filter(entry => entry.isDirectory())
		.map(entry => entry.name)
		.sort()
		.map(id => {
			const dir = join(TASKS, id);
			const spec: { frames?: number[]; checks: Check[] } = JSON.parse(readFileSync(join(dir, 'task.json'), 'utf8'));
			return { id, dir, frames: spec.frames ?? null, checks: spec.checks };
		});
}

/** `task`'s reference images: `reference.png` for a still, `reference-<ms>ms.png` per frame. */
export function referenceFrames(task: Task): Frame[] {
	return task.frames === null
		? [{ ms: null, file: 'reference.png' }]
		: task.frames.map(ms => ({ ms, file: `reference-${ms}ms.png` }));
}

/** The cache directory's layout. */
export class Cache {
	constructor(readonly dir: string) {}
	/** Cargo's shared build directory: intermediate artifacts every Rust workspace reuses. */
	get cargoBuild(): string {
		return join(this.dir, 'cargo-build');
	}
	get fonts(): string {
		return join(this.dir, 'fonts');
	}
	/** Electron's install, symlinked into every Electron workspace. */
	get electron(): string {
		return join(this.dir, 'electron');
	}
	template(framework: Framework): string {
		return join(this.dir, 'templates', framework);
	}
	/** The AidenKit snapshot the AidenKit starter builds against ({@link SNAPSHOT}). */
	get stencilkit(): string {
		return join(this.dir, 'stencilkit');
	}
	/** Each task's reference images, for `setup` alone (a run renders its own into its job dir). */
	get references(): string {
		return join(this.dir, 'references');
	}
	/** The environment every build, shot and agent session runs with. */
	env(): Record<string, string | undefined> {
		return { ...process.env, CARGO_BUILD_BUILD_DIR: this.cargoBuild };
	}
}

/**
 * Runs `argv` in `cwd` and returns its standard output.
 * @throws when it exits non-zero or outlives `timeoutMs`, with its standard error and output.
 */
export async function run(
	argv: string[],
	cwd: string,
	env?: Record<string, string | undefined>,
	timeoutMs = 1_800_000
): Promise<string> {
	const proc = Bun.spawn(argv, { cwd, env, stdin: 'ignore', stdout: 'pipe', stderr: 'pipe', timeout: timeoutMs });
	const [stdout, stderr, code] = await Promise.all([
		new Response(proc.stdout).text(),
		new Response(proc.stderr).text(),
		proc.exited,
	]);
	if (code !== 0) {
		const why = proc.signalCode ? `was killed (${proc.signalCode})` : `exited ${code}`;
		throw new Error(`\`${argv.join(' ')}\` ${why}:\n${`${stderr}\n${stdout}`.trim()}`);
	}
	return stdout;
}

function copyTree(from: string, to: string): void {
	cpSync(from, to, {
		recursive: true,
		filter: source => !UNCOPIED[source.slice(source.lastIndexOf('/') + 1)],
	});
}

/** Geist and its static instances, made once with fontTools. */
async function prepareFonts(cache: Cache): Promise<void> {
	mkdirSync(cache.fonts, { recursive: true });
	cpSync(GEIST, join(cache.fonts, 'GeistVariable.ttf'));
	for (const file in GEIST_INSTANCES) {
		const out = join(cache.fonts, file);
		if (existsSync(out)) continue;
		await run(
			['uvx', 'fonttools', 'varLib.instancer', GEIST, `wght=${GEIST_INSTANCES[file]}`, '--static', '--update-name-table', '-o', out],
			cache.dir
		);
	}
}

/** Electron's node_modules, installed from the starter's lockfile whenever that changes. */
async function prepareElectron(cache: Cache): Promise<void> {
	const lock = readFileSync(join(STARTERS, 'electron/bun.lock'), 'utf8');
	const stamp = join(cache.electron, 'bun.lock');
	if (existsSync(stamp) && readFileSync(stamp, 'utf8') === lock && existsSync(join(cache.electron, 'node_modules'))) {
		return;
	}
	rmSync(cache.electron, { recursive: true, force: true });
	mkdirSync(cache.electron, { recursive: true });
	cpSync(join(STARTERS, 'electron/package.json'), join(cache.electron, 'package.json'));
	writeFileSync(stamp, lock);
	await run(['bun', 'install', '--frozen-lockfile'], cache.electron);
}

/**
 * Refreshes the AidenKit snapshot: {@link SNAPSHOT} cloned from this checkout (APFS clones,
 * so it costs no space). Trials build against it rather than this checkout, so an agent reading
 * AidenKit's source finds the framework and nothing of this benchmark.
 */
async function prepareAidenKit(cache: Cache): Promise<void> {
	rmSync(cache.stencilkit, { recursive: true, force: true });
	mkdirSync(cache.stencilkit, { recursive: true });
	for (const entry of SNAPSHOT) await run(['cp', '-cR', join(ROOT, entry), cache.stencilkit], ROOT);
}

/**
 * The snapshot's `[patch.crates-io]` entries as name → absolute path, so the AidenKit starter
 * builds the crates as their workspace does.
 * @throws when an entry is anything but `name = { path = "…" }`.
 */
function stencilKitPatches(snapshot: string): Map<string, string> {
	const header = '[patch.crates-io]\n';
	const manifest = readFileSync(join(snapshot, 'Cargo.toml'), 'utf8');
	const patches = new Map<string, string>();
	const at = manifest.indexOf(header);
	if (at < 0) return patches;
	const section = manifest.slice(at + header.length).split('\n[', 1)[0];
	for (const line of section.split('\n')) {
		if (line.trim() === '' || line.startsWith('#')) continue;
		const entry = /^([\w-]+) = \{ path = "([^"]+)" \}$/.exec(line);
		if (!entry) throw new Error(`Cargo.toml: [patch.crates-io] entry is not \`name = { path = "…" }\`: ${line}`);
		patches.set(entry[1], join(snapshot, entry[2]));
	}
	return patches;
}

/** The AidenKit starter's manifest: path dependencies into `snapshot`, then `patches`. */
function stencilManifest(snapshot: string, patches: ReadonlyMap<string, string>): string {
	const manifest = readFileSync(join(STARTERS, 'aiden/Cargo.toml'), 'utf8').replaceAll('@STENCILKIT@', snapshot);
	const lines = [...patches].map(([name, path]) => `${name} = { path = ${JSON.stringify(path)} }`);
	return `${manifest}\n[patch.crates-io]\n${lines.join('\n')}\n`;
}

/** Patches Cargo recorded in `dir`'s lockfile as unused, which it would warn about on every build. */
function unusedPatches(dir: string): string[] {
	const lock = readFileSync(join(dir, 'Cargo.lock'), 'utf8');
	return [...lock.matchAll(/^\[\[patch\.unused\]\]\nname = "([^"]+)"$/gm)].map(match => match[1]);
}

/**
 * Makes `framework`'s template from its starter: fonts, Electron's node_modules (a symlink), the
 * toolchain, and AidenKit's generated manifest and pruned lockfile.
 */
async function prepareTemplate(cache: Cache, framework: Framework): Promise<void> {
	const dir = cache.template(framework);
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	copyTree(join(STARTERS, framework), dir);
	mkdirSync(join(dir, 'fonts'));
	for (const font of FONTS[framework]) cpSync(join(cache.fonts, font), join(dir, 'fonts', font));
	if (framework === 'electron') {
		symlinkSync(join(cache.electron, 'node_modules'), join(dir, 'node_modules'));
		return;
	}
	cpSync(join(ROOT, 'rust-toolchain.toml'), join(dir, 'rust-toolchain.toml'));
	if (framework === 'aiden') {
		const snapshot = cache.stencilkit;
		const patches = stencilKitPatches(snapshot);
		writeFileSync(join(dir, 'Cargo.toml'), stencilManifest(snapshot, patches));
		cpSync(join(snapshot, 'Cargo.lock'), join(dir, 'Cargo.lock'));
		await run(['cargo', 'metadata', '--format-version', '1', '--quiet'], dir, cache.env());
		const unused = unusedPatches(dir);
		if (unused.length > 0) {
			for (const name of unused) patches.delete(name);
			writeFileSync(join(dir, 'Cargo.toml'), stencilManifest(snapshot, patches));
			await run(['cargo', 'metadata', '--format-version', '1', '--quiet'], dir, cache.env());
		}
	}
}

/** `framework`'s template copied to `dir`, without build output: a fresh hello world. */
function copyTemplate(cache: Cache, framework: Framework, dir: string): void {
	rmSync(dir, { recursive: true, force: true });
	mkdirSync(dir, { recursive: true });
	copyTree(cache.template(framework), dir);
	if (framework === 'electron') symlinkSync(join(cache.electron, 'node_modules'), join(dir, 'node_modules'));
}

/**
 * A fresh workspace for one trial at `dir`: the template, plus `design/DESIGN.md` and the task's
 * reference images (from `references`) in `design/`.
 */
export function materialize(cache: Cache, framework: Framework, dir: string, task: Task, references: string): void {
	copyTemplate(cache, framework, dir);
	mkdirSync(join(dir, 'design'));
	cpSync(join(task.dir, 'DESIGN.md'), join(dir, 'design/DESIGN.md'));
	for (const frame of referenceFrames(task)) cpSync(join(references, frame.file), join(dir, 'design', frame.file));
}

/**
 * Runs `./shot out [ms]` in `dir`: the window as it first appears, or its frame `ms` after the first.
 * @throws with the build or render error when it fails.
 */
export async function shoot(
	cache: Cache,
	dir: string,
	out: string,
	ms: number | null,
	timeoutMs = 1_800_000
): Promise<void> {
	await run(['./shot', out, ...(ms === null ? [] : [String(ms)])], dir, cache.env(), timeoutMs);
}

/**
 * Prepares the caches and the templates of `frameworks` (and Electron's, which renders the
 * references), warming each with a shot of its hello world (`<cache>/hello-<framework>.png`) so
 * the shared build directory holds every dependency a trial would compile. Then renders each
 * task's `reference.html` through the Electron template, at each of its frames, into
 * `<references>/<task>/`.
 */
export async function setup(
	cache: Cache,
	frameworks: readonly Framework[],
	tasks: readonly Task[],
	references: string,
	log: (line: string) => void
): Promise<void> {
	log('fonts');
	await prepareFonts(cache);
	if (frameworks.includes('aiden')) {
		log('stencilkit snapshot');
		await prepareAidenKit(cache);
	}
	log('electron install');
	await prepareElectron(cache);
	for (const framework of FRAMEWORKS) {
		if (framework !== 'electron' && !frameworks.includes(framework)) continue;
		const started = performance.now();
		await prepareTemplate(cache, framework);
		await shoot(cache, cache.template(framework), join(cache.dir, `hello-${framework}.png`), null);
		log(`${framework} template, hello world shot in ${((performance.now() - started) / 1000).toFixed(1)}s`);
	}
	const scratch = join(cache.dir, 'scratch');
	for (const task of tasks) {
		copyTemplate(cache, 'electron', scratch);
		cpSync(join(task.dir, 'reference.html'), join(scratch, 'index.html'));
		mkdirSync(join(references, task.id), { recursive: true });
		for (const frame of referenceFrames(task)) {
			await shoot(cache, scratch, join(references, task.id, frame.file), frame.ms);
		}
		log(`${task.id} reference, ${referenceFrames(task).length} frame(s)`);
	}
	rmSync(scratch, { recursive: true, force: true });
}
