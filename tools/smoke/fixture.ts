// Executed inside a real pane so both the window and the daemon see the TSP
// transcript. A cut-down omp.session capture with a completed, expanded tool
// whose result is a code node with no lines (the 0.9.9 launch crash).
import { closeSync, openSync } from 'node:fs';

// A daemon restart must restore output from disk, never regenerate it.
try {
   closeSync(openSync('.smoke-chat-sent', 'wx'));
} catch (error) {
   if ((error as NodeJS.ErrnoException).code === 'EEXIST') process.exit(0);
   throw error;
}

const frame = (verb: string, body: unknown) => `\x1b_tsp;${verb};${JSON.stringify(body)}\x1b\\`;
const sf = 's:1';
if (process.stdin.isTTY) process.stdin.setRawMode(true);
process.stdout.write(
   frame('q', { q: 'hello', v: [1], app: 'omp', features: [] }) +
   frame('o', { id: sf, mode: 'inline', title: 'omp', role: 'omp.session' }) +
   frame('f', {
      sf,
      s: 1,
      ops: [
         ['add', 'main', sf, null, { id: 'main', k: 'col' }],
         ['add', 'user', 'main', null, { id: 'user', k: 'md', p: { text: 'Smoke: run the empty tool.' } }],
         ['add', 'tool', 'main', null, {
            id: 'tool', k: 'tool', p: {
               role: 'omp.tool.bash', key: 'call_smoke', name: 'bash', title: 'Smoke empty tool',
               command: 'true', status: 'done', frame: 'card', collapsible: true, collapsed: false,
            },
            c: [{ id: 'result', k: 'code', p: { role: 'omp.tool.bash.output', lang: 'text', text: '' } }],
         }],
      ],
   }) +
   frame('x', { id: sf, keep: true }),
);
