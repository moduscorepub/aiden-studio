// macOS sampling for bench/perf: libSystem through bun:ffi, no root. Loaded only on darwin
// (bench.ts and sampler.ts import it dynamically), so Linux never dlopens anything.
import { dlopen, FFIType, ptr, toArrayBuffer } from 'bun:ffi';

import { nowMs, type ProcessTree, type Snap, type TreeReport } from './sampler.ts';

const { symbols: lib } = dlopen('/usr/lib/libSystem.B.dylib', {
	proc_listchildpids: { args: [FFIType.i32, FFIType.ptr, FFIType.i32], returns: FFIType.i32 },
	proc_listpgrppids: { args: [FFIType.i32, FFIType.ptr, FFIType.i32], returns: FFIType.i32 },
	proc_pid_rusage: { args: [FFIType.i32, FFIType.i32, FFIType.ptr], returns: FFIType.i32 },
	proc_pidinfo: {
		args: [FFIType.i32, FFIType.i32, FFIType.u64, FFIType.ptr, FFIType.i32],
		returns: FFIType.i32,
	},
	mach_timebase_info: { args: [FFIType.ptr], returns: FFIType.i32 },
	mach_host_self: { args: [], returns: FFIType.u32 },
	mach_task_self: { args: [], returns: FFIType.u32 },
	host_processor_info: {
		args: [FFIType.u32, FFIType.i32, FFIType.ptr, FFIType.ptr, FFIType.ptr],
		returns: FFIType.i32,
	},
	vm_deallocate: { args: [FFIType.u32, FFIType.u64, FFIType.u64], returns: FFIType.i32 },
	pthread_set_qos_class_self_np: { args: [FFIType.u32, FFIType.i32], returns: FFIType.i32 },
});

const RUSAGE_INFO_V4 = 4;
const PROC_PIDTBSDINFO = 3;
const PROC_PIDTASKINFO = 4;
const PROCESSOR_CPU_LOAD_INFO = 2;
const QOS_CLASS_UTILITY = 0x11;
/** Processor load info counts each cpu's time in ticks of 10 ms (CLK_TCK 100, checked on an M4 Max). */
const HOST_TICK_MS = 10;

/**
 * Milliseconds per Mach absolute time unit. `rusage_info` reports CPU times in these units on
 * Apple Silicon (125/3 ns each on the M4 Max), not in nanoseconds as on Intel Macs.
 */
const MACH_MS = (() => {
	const tb = new Uint32Array(2);
	lib.mach_timebase_info(ptr(tb));
	return tb[0] / tb[1] / 1e6;
})();

// Scratch buffers, reused by every call (one sampler per thread).
const pidBuf = new Int32Array(4096);
/** struct rusage_info_v4 (296 bytes): u64 words, ri_uuid occupies words 0-1. */
const ru = new BigUint64Array(37);
/** struct proc_bsdinfo (136 bytes): pbi_ppid at byte 16. */
const bsd = new Uint32Array(34);
/** struct proc_taskinfo (96 bytes): pti_threadnum at byte 84. */
const task = new Int32Array(24);
const hostPort = lib.mach_host_self();
const taskPort = lib.mach_task_self();
const cpuCount = new Uint32Array(1);
const loadInfo = new BigUint64Array(1);
const loadCount = new Uint32Array(1);

function pids(n: number): number[] {
	return n > 0 ? [...pidBuf.subarray(0, Math.min(n, pidBuf.length))] : [];
}

/** Direct children of `pid`, zombies included (they stay listed until reaped). */
export function childPids(pid: number): number[] {
	return pids(lib.proc_listchildpids(pid, ptr(pidBuf), pidBuf.byteLength));
}

/** Processes in process group `pgid`. */
export function groupPids(pgid: number): number[] {
	return pids(lib.proc_listpgrppids(pgid, ptr(pidBuf), pidBuf.byteLength));
}

/** One process; times in ms, memory in KiB. */
export interface Proc {
	pid: number;
	/** 0 when unknown (a zombie that no parent listed). */
	ppid: number;
	/** ri_proc_start_abstime, to tell a reused pid apart. */
	start: bigint;
	/** ri_user_time + ri_system_time: its own threads, live and exited. */
	self: number;
	/** ri_child_user_time + ri_child_system_time: the children it has reaped. */
	child: number;
	/** ri_phys_footprint (Activity Monitor's "Memory"). */
	footprintKb: number;
	threads: number;
}

/** Reads one process (zombies too), or `undefined` once it is reaped or not ours to read. */
export function readProc(pid: number, ppidHint = 0): Proc | undefined {
	if (lib.proc_pid_rusage(pid, RUSAGE_INFO_V4, ptr(ru)) !== 0) return undefined;
	// A zombie answers rusage but not bsdinfo or taskinfo.
	const ppid =
		lib.proc_pidinfo(pid, PROC_PIDTBSDINFO, 0n, ptr(bsd), bsd.byteLength) === bsd.byteLength
			? bsd[4]
			: ppidHint;
	const threads =
		lib.proc_pidinfo(pid, PROC_PIDTASKINFO, 0n, ptr(task), task.byteLength) === task.byteLength
			? task[21]
			: 0;
	return {
		pid,
		ppid,
		start: ru[10],
		self: Number(ru[2] + ru[3]) * MACH_MS,
		child: Number(ru[12] + ru[13]) * MACH_MS,
		footprintKb: Number(ru[9]) / 1024,
		threads,
	};
}

/**
 * Busy ms (user + system + nice) summed over every cpu of the host, from the per-cpu counters
 * (`host_processor_info`). `host_statistics(HOST_CPU_LOAD_INFO)` would be simpler, but on this M4
 * Max it advances in bursts about a second apart, useless over a run's window.
 */
export function hostBusyMs(): number {
	if (
		lib.host_processor_info(
			hostPort,
			PROCESSOR_CPU_LOAD_INFO,
			ptr(cpuCount),
			ptr(loadInfo),
			ptr(loadCount)
		) !== 0
	)
		return Number.NaN;
	const bytes = loadCount[0] * 4;
	const ticks = new Uint32Array(toArrayBuffer(Number(loadInfo[0]), 0, bytes));
	let busy = 0;
	// Per cpu: USER, SYSTEM, IDLE, NICE.
	for (let c = 0; c < cpuCount[0]; c++) busy += ticks[c * 4] + ticks[c * 4 + 1] + ticks[c * 4 + 3];
	lib.vm_deallocate(taskPort, loadInfo[0], BigInt(bytes));
	return busy * HOST_TICK_MS;
}

/** Puts the calling thread at utility QoS (the sampler: off the apps' default-QoS P-cores first). */
export function utilityQos(): void {
	lib.pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
}

/**
 * What of an app is still running after it was told to stop: its process group plus the tree
 * members the sampler last saw, if their pid still answers.
 */
export function leftover(root: number, members: ReadonlySet<number>): number[] {
	const out = new Set(groupPids(root));
	for (const pid of members) if (readProc(pid)) out.add(pid);
	return [...out];
}

/**
 * The darwin counterpart of sampler.ts's Tree: the root, its descendants (`proc_listchildpids`,
 * which lists unreaped zombies too) and anything else in the root's process group (a
 * double-forked helper reparented to launchd); membership is sticky until a process is reaped.
 * Tree CPU is the sum over live members of their own plus reaped children's CPU; a departed
 * member's last-seen total moves into `lost` unless its parent's child time grew by as much.
 * Memory is ri_phys_footprint summed over the tree, read every sample.
 */
export class DarwinTree implements ProcessTree {
	members = new Map<number, Proc>();
	lost = 0;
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
		readonly t0: number
	) {}

	sample(_wantPss: boolean): Snap {
		const t = nowMs() - this.t0;
		const group = new Set(groupPids(this.root));
		const stack: [number, number][] = [[this.root, 0]];
		for (const [pid, p] of this.members) stack.push([pid, p.ppid]);
		for (const pid of group) stack.push([pid, 0]);
		const now = new Map<number, Proc>();
		while (stack.length) {
			const [pid, hint] = stack.pop() as [number, number];
			if (now.has(pid)) continue;
			const old = this.members.get(pid);
			const p = readProc(pid, hint || old?.ppid);
			if (!p) continue;
			const known = old?.start === p.start;
			if (!known && pid !== this.root && !group.has(pid) && !now.has(p.ppid)) continue;
			now.set(pid, p);
			for (const k of childPids(pid)) stack.push([k, pid]);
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
			const gained = (now.get(ppid) as Proc).child - (this.members.get(ppid) as Proc).child;
			this.lost += Math.max(0, gone - gained);
		}
		this.members = now;
		let tree = this.lost;
		let threads = 0;
		let kb = 0;
		for (const p of now.values()) {
			tree += p.self + p.child;
			threads += p.threads;
			kb += p.footprintKb;
		}
		kb = Math.round(kb);
		const harness = readProc(process.pid);
		const snap: Snap = {
			t,
			tree,
			procs: now.size,
			threads,
			pss: kb,
			host: hostBusyMs(),
			cpuset: 0,
			siblings: 0,
			x: 0,
			harness: harness?.self ?? 0,
			qemu: 0,
		};
		const r = this.report;
		r.peakPss = Math.max(r.peakPss, kb);
		r.peakProcs = Math.max(r.peakProcs, snap.procs);
		r.peakThreads = Math.max(r.peakThreads, threads);
		r.samples.push([Math.round(t * 10) / 10, Math.round(tree), snap.procs, threads, kb]);
		return snap;
	}
}
