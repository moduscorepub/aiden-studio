#!/usr/bin/env bun
/**
 * Names the executable's frames in a profile's stack samples.
 *
 *   bun tools/aiden/symbolicate-trace.ts TRACE --obj DEBUG_FILE [--module aiden] [-o OUT]
 *
 * A Aiden profile (`<logs>/*.trace.json`, or a performance report's
 * `trace.json.gz`) holds each thread's stack samples as V8 CPU profile events
 * (`ProfileChunk`s, lib/trace/src/profile.rs) whose call frames name their
 * function. A shipped Aiden has no symbols, so the frames in its executable
 * read `0x1a2b3c` (the offset from where the executable was loaded) with the
 * module (`url`) `aiden`. This resolves those offsets with `llvm-symbolizer`
 * against the build's debug file, from the version's symbols archive
 * (`https://artifactory.rbc.com/artifactory/aiden-release/d/aiden/symbols/<version>/Aiden-<version>-<target>-symbols.*`):
 * `aiden.dSYM/Contents/Resources/DWARF/aiden` on macOS, `aiden/aiden.debug` on
 * Linux, `aiden/aiden.pdb` on Windows. A frame resolves to the function holding
 * it (inlined callees fold into it), demangled. The result, `TRACE` with
 * `.symbolicated.trace.json` for its extension unless `-o` says otherwise,
 * opens in https://ui.perfetto.dev with the threads' flame graphs named.
 *
 * `llvm-symbolizer` is found on PATH, in Homebrew's llvm, or at
 * `$LLVM_SYMBOLIZER`.
 */
import { existsSync } from 'node:fs';
import { parseArgs } from 'node:util';

/** An unresolved frame's name: the offset in its module. */
const OFFSET = /^0x[0-9a-f]+$/i;
/** Where a 64-bit Mach-O executable's `__TEXT` segment starts: offsets add it. */
const MACHO_TEXT = 0x1_0000_0000n;

/** A call frame of a `cpuProfile` node. */
interface CallFrame {
   functionName: string;
   url: string;
}

/** A trace entry, as far as this reads it. */
interface Entry {
   ph?: string;
   name?: string;
   args?: { data?: { cpuProfile?: { nodes?: { callFrame?: CallFrame }[] } } };
}

/** How the debug file maps an offset to the address `llvm-symbolizer` takes: what the
 * module's load address corresponds to there, and whether addresses go in as offsets. */
interface Layout {
   base: bigint;
   relative: boolean;
}

/** `obj`'s layout: a PDB takes offsets (`--relative-address`); a Mach-O executable is
 * linked at its `__TEXT` segment; an ELF file at its first loaded segment (0 for a
 * position-independent executable). */
async function layout(obj: string): Promise<Layout> {
   if (obj.toLowerCase().endsWith('.pdb')) return { base: 0n, relative: true };
   const file = Bun.file(obj);
   const head = new DataView(await file.slice(0, 64).arrayBuffer());
   if (head.getUint32(0, true) === 0xfeedfacf) return { base: MACHO_TEXT, relative: false };
   // ELF64: the program headers' table, then the lowest PT_LOAD's p_vaddr.
   const [phoff, size, count] = [head.getBigUint64(0x20, true), head.getUint16(0x36, true), head.getUint16(0x38, true)];
   const table = new DataView(
      await file.slice(Number(phoff), Number(phoff) + size * count).arrayBuffer()
   );
   let base: bigint | undefined;
   for (let i = 0; i < count; i++) {
      if (table.getUint32(i * size, true) !== 1) continue;
      const vaddr = table.getBigUint64(i * size + 0x10, true);
      if (base === undefined || vaddr < base) base = vaddr;
   }
   return { base: base ?? 0n, relative: false };
}

/** `llvm-symbolizer`'s path. */
function symbolizer(): string {
   const found =
      process.env.LLVM_SYMBOLIZER ??
      Bun.which('llvm-symbolizer') ??
      ['/opt/homebrew/opt/llvm/bin/llvm-symbolizer', '/usr/local/opt/llvm/bin/llvm-symbolizer'].find(
         path => existsSync(path)
      );
   if (!found) throw new Error('llvm-symbolizer not found: install LLVM or set LLVM_SYMBOLIZER');
   return found;
}

/** The functions holding `offsets` in `obj`, demangled; '' where it names none. */
async function resolve(obj: string, offsets: string[]): Promise<string[]> {
   const { base, relative } = await layout(obj);
   const addresses = offsets.map(offset => `0x${(base + BigInt(offset)).toString(16)}`);
   const args = [
      symbolizer(),
      `--obj=${obj}`,
      '--demangle',
      '--no-inlines',
      '--output-style=JSON',
      ...(relative ? ['--relative-address'] : []),
   ];
   const child = Bun.spawn(args, { stdin: 'pipe', stdout: 'pipe', stderr: 'inherit' });
   child.stdin.write(`${addresses.join('\n')}\n`);
   await child.stdin.end();
   const out = await new Response(child.stdout).text();
   if ((await child.exited) !== 0) throw new Error(`llvm-symbolizer exited with ${child.exitCode}`);
   const lines = out.split('\n').filter(line => line.trim());
   return lines.map(line => {
      const answer = JSON.parse(line) as { Symbol?: { FunctionName?: string }[] };
      const name = answer.Symbol?.[0]?.FunctionName ?? '';
      return name === '??' ? '' : name;
   });
}

/** The trace at `path`, gunzipped when it is gzip. */
async function read(path: string): Promise<Entry[]> {
   const bytes = new Uint8Array(await Bun.file(path).arrayBuffer());
   const text = new TextDecoder().decode(
      bytes[0] === 0x1f && bytes[1] === 0x8b ? Bun.gunzipSync(bytes) : bytes
   );
   return JSON.parse(text) as Entry[];
}

const { values, positionals } = parseArgs({
   args: Bun.argv.slice(2),
   options: {
      obj: { type: 'string' },
      module: { type: 'string', default: 'aiden' },
      out: { type: 'string', short: 'o' },
   },
   allowPositionals: true,
});
const [trace] = positionals;
if (!trace || !values.obj) {
   console.error('usage: bun tools/aiden/symbolicate-trace.ts TRACE --obj DEBUG_FILE [--module aiden] [-o OUT]');
   process.exit(2);
}
const modules = new Set([values.module, `${values.module}.exe`]);
const entries = await read(trace);
const frames: CallFrame[] = [];
for (const entry of entries) {
   if (entry.ph !== 'P' || entry.name !== 'ProfileChunk') continue;
   for (const node of entry.args?.data?.cpuProfile?.nodes ?? []) {
      const frame = node.callFrame;
      if (frame && modules.has(frame.url) && OFFSET.test(frame.functionName)) frames.push(frame);
   }
}
const offsets = [...new Set(frames.map(frame => frame.functionName.toLowerCase()))];
const names = new Map<string, string>();
if (offsets.length > 0) {
   const resolved = await resolve(values.obj, offsets);
   offsets.forEach((offset, i) => {
      const name = resolved[i];
      if (name) names.set(offset, name);
   });
}
for (const frame of frames) {
   const name = names.get(frame.functionName.toLowerCase());
   if (name) frame.functionName = name;
}
const out = values.out ?? `${trace.replace(/\.trace\.json(\.gz)?$|\.json(\.gz)?$/, '')}.symbolicated.trace.json`;
await Bun.write(out, JSON.stringify(entries));
console.log(`${names.size} of ${offsets.length} offsets named: ${out}`);
