/**
 * Client for the aiden-window control protocol (`lib/window/src/control.rs`).
 *
 * One command line in, one JSON line out: `{"ok":true,…}` or
 * `{"ok":false,"error":"…"}`. Endpoints are Unix-domain socket paths or
 * loopback TCP ports, exactly as `<app> --control EP` / `<app> ctl --control EP`.
 */
import { createConnection } from 'node:net';

/** Endpoint used when neither the call nor `AIDEN_GUI_CONTROL` names one: `just serve`. */
export const DEFAULT_ENDPOINT = '/tmp/aiden-app.sock';

/** Ceiling for one command; long ones (`wait`, world `run`) raise it per call. */
export const DEFAULT_TIMEOUT_MS = 30_000;

/** A parsed reply line: `ok` (with `error` when false) plus the command's result fields. */
export interface Reply {
   ok: boolean;
   error: string | undefined;
   fields: Record<string, unknown>;
}

/** A DSL string token: `"…"` with `\"` and `\\` escaped, so `#` and spaces survive tokenizing. */
export function quote(text: string): string {
   return `"${text.replaceAll('\\', '\\\\').replaceAll('"', '\\"')}"`;
}

/** Parses one reply line. */
function parseReply(line: string): Reply {
   const parsed: unknown = JSON.parse(line);
   if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
      throw new Error(`unexpected reply: ${line}`);
   }
   const entries = Object.entries(parsed);
   const error = entries.find(([key]) => key === 'error')?.[1];
   return {
      ok: entries.some(([key, value]) => key === 'ok' && value === true),
      error: typeof error === 'string' ? error : undefined,
      fields: Object.fromEntries(entries.filter(([key]) => key !== 'ok' && key !== 'error')),
   };
}

/**
 * Sends `line` to the app listening on `endpoint` (a bare number is a loopback
 * TCP port, anything else a socket path) and resolves with its reply.
 *
 * Rejects when nothing listens there, the app closes without replying,
 * `timeoutMs` passes, or `signal` aborts.
 */
export function send(
   endpoint: string,
   line: string,
   opts: { timeoutMs: number; signal: AbortSignal | undefined }
): Promise<Reply> {
   const { promise, resolve, reject } = Promise.withResolvers<Reply>();
   const port = /^\d+$/.test(endpoint) ? Number(endpoint) : NaN;
   const socket =
      port <= 65535
         ? createConnection({ host: '127.0.0.1', port })
         : createConnection({ path: endpoint });
   let buffer = '';
   let settled = false;
   const settle = (finish: () => void) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      opts.signal?.removeEventListener('abort', onAbort);
      socket.destroy();
      finish();
   };
   const fail = (message: string) => settle(() => reject(new Error(message)));
   const onAbort = () => fail(`${line}: aborted`);
   const timer = setTimeout(
      () => fail(`${endpoint}: no reply to ${JSON.stringify(line)} in ${opts.timeoutMs} ms`),
      opts.timeoutMs
   );
   if (opts.signal?.aborted) onAbort();
   opts.signal?.addEventListener('abort', onAbort);

   socket.setEncoding('utf8');
   socket.on('connect', () => socket.write(`${line.replaceAll('\n', ' ')}\n`));
   socket.on('data', chunk => {
      buffer += chunk;
      const end = buffer.indexOf('\n');
      if (end < 0) return;
      const reply = buffer.slice(0, end);
      settle(() => {
         try {
            resolve(parseReply(reply));
         } catch (err) {
            reject(err);
         }
      });
   });
   socket.on('error', err =>
      fail(`${endpoint}: ${err.message} (is an app running with --control, or \`serve\`?)`)
   );
   socket.on('close', () => fail(`${endpoint}: closed before replying`));
   return promise;
}
