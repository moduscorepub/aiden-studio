#!/usr/bin/env bun
/**
 * Dumps what went into a Aiden release, for writing its CHANGELOG.md section:
 * the commits between the previous `v<version>` tag and this version's tag,
 * and the omp prompts typed in this repo (or its worktrees) during that window,
 * grouped by session with the session's title and recaps, since prompts carry
 * the intent that commit messages leave out.
 *
 *   bun tools/build/release-context.ts aiden 0.2.5
 *   bun tools/build/release-context.ts aiden 0.2.7 --max-prompt 0   # untagged: up to HEAD, full prompts
 *
 * An untagged version ends at HEAD and now (the upcoming release); the first
 * tag starts at the beginning of history. Prompts come from omp's
 * `~/.omp/agent/history.db` (`$OMP_HISTORY_DB` overrides); prompts longer than
 * `--max-prompt` characters (default 2000, 0 = unlimited) are cut.
 */
import { Database } from 'bun:sqlite';
import { homedir } from 'node:os';
import { basename, join } from 'node:path';
import { parseArgs } from 'node:util';
import { $ } from 'bun';
import { releaseTags } from './release-tags';

const { positionals, values } = parseArgs({
   allowPositionals: true,
   options: { 'max-prompt': { type: 'string', default: '2000' } },
});
const [product, version] = positionals;
if (product !== 'aiden' || !version) {
   console.error('usage: bun tools/build/release-context.ts aiden VERSION [--max-prompt N]');
   process.exit(2);
}
const maxPrompt = Number(values['max-prompt']);

const root = (await $`git rev-parse --show-toplevel`.text()).trim();
const git = (...args: string[]) => $`git -C ${root} ${args}`.text();

/** A release boundary: its ref for `git log` and its commit time in unix seconds. */
interface Bound {
   ref: string;
   time: number;
}

async function bound(ref: string): Promise<Bound> {
   return { ref, time: Number((await git('log', '-1', '--format=%ct', ref)).trim()) };
}

const tags = await releaseTags();
const tag = `v${version}`;
const at = tags.indexOf(tag);
const end: Bound = at < 0 ? { ref: 'HEAD', time: Math.floor(Date.now() / 1000) } : await bound(tag);
// Untagged: the release follows the newest tag; tagged: the one before it.
const priorTag = tags[at + 1];
const start: Bound = priorTag ? await bound(priorTag) : { ref: '', time: 0 };

const iso = (t: number) => (t ? new Date(t * 1000).toISOString().replace('.000Z', 'Z') : 'beginning');
const out: string[] = [
   `# ${product} ${version} release context`,
   '',
   `- Range: ${start.ref || '(root)'}..${end.ref}${at < 0 ? ' (untagged: upcoming release)' : ''}`,
   `- Window: ${iso(start.time)} → ${iso(end.time)}`,
   '',
];

// Commits: ancestry range, not the time window, so cherry-picks land where they shipped.
const range = start.ref ? `${start.ref}..${end.ref}` : end.ref;
const log = await git('log', '--reverse', '--format=%x1e%h %cI%n%B', '--stat=160,20', range);
const commits = log.split('\x1e').filter(c => c.trim());
out.push(`## Commits (${commits.length})`, '');
for (const commit of commits) out.push(`### ${commit.trim().replace('\n', '\n\n')}`, '');

// Prompts: anything typed in this checkout, its subdirectories, its worktrees,
// or an omp session directory for it.
const worktrees = (await git('worktree', 'list', '--porcelain'))
   .split('\n')
   .filter(line => line.startsWith('worktree '))
   .map(line => line.slice('worktree '.length));
const prefixes = [...new Set([...worktrees, join('/work/.tree', basename(root))])];
const sessionDir = `/.omp/agent/sessions/-${root.replaceAll('/', '-')}--/`;
const inRepo = (cwd: string | null) =>
   !!cwd && (prefixes.some(p => cwd === p || cwd.startsWith(`${p}/`)) || cwd.includes(sessionDir));

const db = new Database(process.env.OMP_HISTORY_DB ?? join(homedir(), '.omp/agent/history.db'), { readonly: true });

interface Prompt {
   created_at: number;
   cwd: string | null;
   session_id: string | null;
   prompt: string;
}
const prompts = db
   .query<Prompt, [number, number]>(
      'SELECT created_at, cwd, session_id, prompt FROM history WHERE created_at > ? AND created_at <= ? ORDER BY created_at',
   )
   .all(start.time, end.time)
   // Bare slash commands (`/resume`, `/computer on`) carry no intent.
   .filter(p => inRepo(p.cwd) && !/^\/\S+(\s\S+)?\s*$/.test(p.prompt));

const sessions = Map.groupBy(prompts, p => p.session_id ?? '');
const title = db.query<{ title: string }, [string]>('SELECT title FROM session_titles WHERE session_id = ?');
const recaps = db.query<{ created_at: number; recap: string }, [string, number, number]>(
   'SELECT created_at, recap FROM session_recaps WHERE session_id = ? AND created_at > ? AND created_at <= ? ORDER BY created_at',
);

out.push(`## Prompts (${prompts.length} in ${sessions.size} sessions)`, '');
for (const [id, list] of sessions) {
   out.push(`### ${(id && title.get(id)?.title) || '(untitled)'} — ${iso(list[0].created_at)}`, '');
   for (const p of list) {
      const cut = maxPrompt > 0 && p.prompt.length > maxPrompt;
      const text = cut ? `${p.prompt.slice(0, maxPrompt)} […${p.prompt.length - maxPrompt} more chars]` : p.prompt;
      out.push(`- ${iso(p.created_at).slice(11, 16)} \`${p.cwd}\`:`, '', text.replace(/^/gm, '  > '), '');
   }
   // Recaps written up to a day after the release still describe its sessions.
   for (const r of id ? recaps.all(id, start.time, end.time + 86400) : []) {
      out.push(`- Recap ${iso(r.created_at).slice(11, 16)}: ${r.recap}`, '');
   }
}

console.log(out.join('\n'));
