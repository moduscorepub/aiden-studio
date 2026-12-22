/**
 * GUI debugging tools for the native Aiden apps (`aiden-app`, Aiden,
 * Reel): one tool per control-channel command of `aiden-window`, sent over
 * the app's `--control` endpoint (a live window, or a headless `serve`).
 *
 * Start an app first: `just serve` (headless, /tmp/aiden-app.sock), `just live`
 * (window, /tmp/aiden-app-live.sock), or
 * `just aiden . --control 0` (prints the TCP port). Commands are listed in
 * `commands.ts`; `gui_ctl` reaches app-defined ones.
 */
import { resolve } from 'node:path';
import type { CustomToolFactory } from '@oh-my-pi/pi-coding-agent';
import { commands } from './commands';
import { DEFAULT_ENDPOINT, DEFAULT_TIMEOUT_MS, send } from './control';

const factory: CustomToolFactory = pi =>
   commands(pi.zod).map(cmd => ({
      name: cmd.name,
      label: cmd.name.replace('gui_', 'GUI ').replaceAll('_', ' '),
      description: cmd.description,
      parameters: cmd.params,
      approval: cmd.tier,
      async execute(_toolCallId, params, _onUpdate, _ctx, signal) {
         const plan = cmd.plan(params);
         const endpoint = plan.endpoint ?? process.env.AIDEN_GUI_CONTROL ?? DEFAULT_ENDPOINT;
         const reply = await send(endpoint, plan.line, {
            timeoutMs: plan.timeoutMs ?? DEFAULT_TIMEOUT_MS,
            signal,
         });
         if (!reply.ok) throw new Error(`${plan.line}: ${reply.error ?? 'failed'}`);

         // A base64 image goes out as the image alone, not again in the text.
         const { data: base64, ...rest } = reply.fields;
         const mime = rest.mime;
         const inline =
            cmd.image === 'data' && typeof base64 === 'string' && typeof mime === 'string' && mime.startsWith('image/');
         const fields = inline ? rest : reply.fields;
         const text = Object.keys(fields).length === 0 ? 'ok' : JSON.stringify(fields);
         if (inline) {
            return {
               content: [
                  { type: 'text', text },
                  { type: 'image', data: base64, mimeType: mime },
               ],
               details: fields,
            };
         }
         const png = cmd.image === 'file' ? reply.fields.png : undefined;
         if (typeof png !== 'string') return { content: [{ type: 'text', text }], details: reply.fields };

         // The app writes shots relative to its own cwd, which is the repo root for `just` recipes.
         const file = Bun.file(resolve(pi.cwd, png));
         if (!(await file.exists())) {
            return {
               content: [{ type: 'text', text: `${text}\n(image not readable from ${pi.cwd}: ${png})` }],
               details: reply.fields,
            };
         }
         const data = Buffer.from(await file.arrayBuffer()).toString('base64');
         return {
            content: [
               { type: 'text', text },
               { type: 'image', data, mimeType: 'image/png' },
            ],
            details: reply.fields,
         };
      },
   }));

export default factory;
