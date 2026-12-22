// /proc sampling for bench/perf/bench.ts. Imported by the harness for the helpers; run as a
// Bun Worker it samples one app's process tree every 50 ms off the main thread, so the main
// thread's timestamps on the apps' stdout lines never wait behind a /proc scan.
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';

/** Milliseconds per USER_HZ tick, the unit of /proc/<pid>/stat and /proc/stat times. */
export const TICK_MS =
	1000 / (Number(spawnSync('getconf', ['CLK_TCK'], { encoding: 'utf8' }).stdout?.trim()) || 100);
/** Sampling period of the process tree. */
export const SAMPLE_MS = 50;
/** Period of the (costlier) PSS reads; `done` always reads PSS. */
export const PSS_MS = 200;

/** One process from /proc/<pid>/stat; times in ms. */
export interface Stat {
	pid: number;
	comm: string;
	ppid: number;
	sid: number;
	/** utime + stime: the process's own threads, live and exited. */
	self: number;
	/** cutime + cstime: the children it has reaped. */
	child: number;
	threads: number;
	/** starttime, to tell a reused pid apart. */
	start: number;
}

/** Reads /proc/<pid>/stat, or `undefined` once the process is gone. */
export function readStat(pid: number): Stat | undefined {
	let text: string;
	try {
		text = readFileSync(`/proc/${pid}/stat`, 'latin1');
	} catch {
		return undefined;
	}
	const open = text.indexOf('(');
	const close = text.lastIndexOf(')');
	const f = text.slice(close + 2).split(' ');
	return {
		pid: Number(text.slice(0, open)),
		comm: text.slice(open + 1, close),
		ppid: Number(f[1]),
		sid: Number(f[3]),
		self: (Number(f[11]) + Number(f[12])) * TICK_MS,
		child: (Number(f[13]) + Number(f[14])) * TICK_MS,
		threads: Number(f[17]),
		start: Number(f[19]),
	};
}

/** Every process on the host (~1,400 on xeon: ~6 ms). */
export function scanProcs(): Map<number, Stat> {
	const all = new Map<number, Stat>();
	for (const name of readdirSync('/proc')) {
		const c = name.charCodeAt(0);
		if (c < 48 || c > 57) continue;
		const s = readStat(Number(name));
		if (s) all.set(s.pid, s);
	}
	return all;
}

/** Busy ms of the whole host and of each cpu from /proc/stat (guest time is inside user). */
function readCpuBusy(): { host: number; cpu: number[] } {
	const cpu: number[] = [];
	let host = 0;
	for (const line of readFileSync('/proc/stat', 'latin1').split('\n')) {
		if (!line.startsWith('cpu')) break;
		const f = line.split(/\s+/);
		// user nice system idle iowait irq softirq steal
		const busy = (+f[1] + +f[2] + +f[3] + +f[6] + +f[7] + +f[8]) * TICK_MS;
		if (f[0] === 'cpu') host = busy;
		else cpu[Number(f[0].slice(3))] = busy;
	}
	return { host, cpu };
}

/** PSS (KiB) of one process, or its RSS when smaps_rollup is not readable (`missing`). */
function readPss(pid: number): { kb: number; missing: boolean } | undefined {
	try {
		const m = /^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/smaps_rollup`, 'latin1'));
		if (m) return { kb: Number(m[1]), missing: false };
	} catch {
		// Not dumpable or gone: fall back to RSS, which /proc/<pid>/status always shows.
	}
	try {
		const m = /^VmRSS:\s+(\d+)/m.exec(readFileSync(`/proc/${pid}/status`, 'latin1'));
		return { kb: m ? Number(m[1]) : 0, missing: true };
	} catch {
		return undefined;
	}
}

function sumBusy(busy: number[], set: readonly number[]) {
	let total = 0;
	for (const c of set) total += busy[c] ?? 0;
	return total;
}

/** Absolute ms, comparable between the harness thread and this worker. */
export const nowMs = () => performance.timeOrigin + performance.now();

/** Cumulative counters at one instant; every time in ms. */
export interface Snap {
	/** ms since the app was spawned. */
	t: number;
	/** CPU of the app's whole process tree, exited members included. */
	tree: number;
	procs: number;
	threads: number;
	/** Summed PSS (KiB) when this snapshot read it. */
	pss?: number;
	/** Busy time of the whole host, of the app's cpus and of their SMT siblings. */
	host: number;
	cpuset: number;
	siblings: number;
	/** CPU of the X server, of the harness process and of every qemu process. */
	x: number;
	harness: number;
	qemu: number;
}

/** What the sampler sends back when a run ends. */
export interface TreeReport {
	snaps: Record<string, Snap>;
	/** `[t, tree CPU, processes, threads, PSS KiB | null]` per sample. */
	samples: (number | null)[][];
	peakPss: number;
	peakProcs: number;
	peakThreads: number;
	/** Most tree members at once whose PSS was unreadable (their RSS was counted instead). */
	pssMissing: number;
	/** Pids in the tree at the last sample. */
	members: number[];
}

/** Which cpus to watch and which pids are the X server and the harness. */
export interface SamplerConfig {
	appCpus: number[];
	siblingCpus: number[];
	xPid: number;
}

/**
 * Follows one app's process tree: the root, its descendants by ppid and anything else in its
 * session (a double-forked helper reparented to init). Tree CPU is the sum over live members of
 * utime+stime+cutime+cstime; when a member exits, its last-seen total moves into `lost` unless its
 * parent's cutime grew by at least as much (it was reaped inside the tree), so CPU neither vanishes
 * from the sum nor counts twice.
 */
class Tree {
	members = new Map<number, Stat>();
	lost = 0;
	lastPss = -Infinity;
	readonly report: TreeReport = {
		snaps: {},
		samples: [],
		peakPss: 0,
		peakProcs: 0,
		peakThreads: 0,
		pssMissing: 0,
		members: [],
	};

	constructor(
		readonly root: number,
		readonly t0: number,
		readonly config: SamplerConfig
	) {}

	sample(wantPss: boolean): Snap {
		const t = nowMs() - this.t0;
		// A full /proc scan (~6 ms here, on the harness's own cores) every sample: walking only the
		// tree's /proc/<pid>/task/*/children files is cheaper but misses a short-lived helper that a
		// double fork reparented to init between two scans.
		const all = scanProcs();
		const kids = new Map<number, number[]>();
		const stack = [this.root, ...this.members.keys()];
		let qemu = 0;
		for (const s of all.values()) {
			const k = kids.get(s.ppid);
			if (k) k.push(s.pid);
			else kids.set(s.ppid, [s.pid]);
			if (s.sid === this.root) stack.push(s.pid);
			if (s.comm.startsWith('qemu')) qemu += s.self;
		}
		// Membership is sticky: a process stays in the tree until it exits, even after a double
		// fork or setsid moved it elsewhere.
		const now = new Map<number, Stat>();
		while (stack.length) {
			const pid = stack.pop() as number;
			const s = all.get(pid);
			if (!s || now.has(pid)) continue;
			const known = this.members.get(pid)?.start === s.start;
			if (!known && pid !== this.root && s.sid !== this.root && !now.has(s.ppid)) continue;
			now.set(pid, s);
			for (const k of kids.get(pid) ?? []) stack.push(k);
		}
		const departed = new Map<number, number>();
		for (const [pid, old] of this.members) {
			if (now.get(pid)?.start === old.start) continue;
			const parent = now.get(old.ppid);
			if (parent && this.members.get(old.ppid)?.start === parent.start)
				departed.set(old.ppid, (departed.get(old.ppid) ?? 0) + old.self + old.child);
			else this.lost += old.self + old.child;
		}
		for (const [ppid, gone] of departed) {
			const gained = (now.get(ppid) as Stat).child - (this.members.get(ppid) as Stat).child;
			this.lost += Math.max(0, gone - gained);
		}
		this.members = now;
		let tree = this.lost;
		let threads = 0;
		for (const s of now.values()) {
			tree += s.self + s.child;
			threads += s.threads;
		}
		const busy = readCpuBusy();
		const x = all.get(this.config.xPid);
		const snap: Snap = {
			t,
			tree,
			procs: now.size,
			threads,
			host: busy.host,
			cpuset: sumBusy(busy.cpu, this.config.appCpus),
			siblings: sumBusy(busy.cpu, this.config.siblingCpus),
			x: x ? x.self + x.child : 0,
			harness: all.get(process.pid)?.self ?? 0,
			qemu,
		};
		const r = this.report;
		if (wantPss || t - this.lastPss >= PSS_MS) {
			let kb = 0;
			let missing = 0;
			for (const pid of now.keys()) {
				const p = readPss(pid);
				if (!p) continue;
				kb += p.kb;
				if (p.missing) missing++;
			}
			this.lastPss = t;
			snap.pss = kb;
			r.peakPss = Math.max(r.peakPss, kb);
			r.pssMissing = Math.max(r.pssMissing, missing);
		}
		r.peakProcs = Math.max(r.peakProcs, snap.procs);
		r.peakThreads = Math.max(r.peakThreads, threads);
		r.samples.push([
			Math.round(t * 10) / 10,
			Math.round(tree),
			snap.procs,
			threads,
			snap.pss ?? null,
		]);
		return snap;
	}
}

/** What the worker drives: Tree on Linux, darwin.ts's DarwinTree on macOS. */
export interface ProcessTree {
	readonly report: TreeReport;
	readonly members: ReadonlyMap<number, unknown>;
	sample(wantPss: boolean): Snap;
}

/** Messages the harness sends this worker. */
export type SamplerMessage =
	| { type: 'begin'; root: number; t0: number; config: SamplerConfig }
	| { type: 'mark'; name: string }
	| { type: 'end' };

if (!Bun.isMainThread) {
	// macOS: libSystem instead of /proc (darwin.ts), on a utility-QoS thread.
	const darwin = process.platform === 'darwin' ? await import('./darwin.ts') : undefined;
	darwin?.utilityQos();
	let tree: ProcessTree | undefined;
	let timer: ReturnType<typeof setInterval> | undefined;
	self.onmessage = (e: MessageEvent<SamplerMessage>) => {
		const msg = e.data;
		if (msg.type === 'begin') {
			tree = darwin
				? new darwin.DarwinTree(msg.root, msg.t0)
				: new Tree(msg.root, msg.t0, msg.config);
			tree.report.snaps.spawn = tree.sample(false);
			const t = tree;
			timer = setInterval(() => t.sample(false), SAMPLE_MS);
		} else if (msg.type === 'mark' && tree) {
			tree.report.snaps[msg.name] = tree.sample(msg.name === 'done');
		} else if (msg.type === 'end' && tree) {
			clearInterval(timer);
			tree.report.members = [...tree.members.keys()];
			postMessage(tree.report);
			tree = undefined;
		}
	};
}
