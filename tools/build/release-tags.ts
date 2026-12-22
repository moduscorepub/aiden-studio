import { $ } from 'bun';

/** A changelog version, without the release tag's leading `v`. */
export const VERSION = /^\d+\.\d+\.\d+([-+][0-9A-Za-z.+-]+)?$/;

/** Aiden release tags, newest first. Git's suffix rule puts v1.0.0 ahead of v1.0.0-rc.1. */
export async function releaseTags(): Promise<string[]> {
   const tags = await $`git -c versionsort.suffix=- tag --list 'v[0-9]*' --sort=-v:refname`.text();
   return tags.split('\n').filter(tag => VERSION.test(tag.slice(1)));
}

// release.sh bumps the newest version, or starts from Cargo when there are no tags.
if (import.meta.main) {
   const [latest] = await releaseTags();
   if (latest) console.log(latest.slice(1));
}
