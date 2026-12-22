You are setting up a cloud environment for {{project}}, checked out at `{{dir}}` on this fresh cloud machine. The user is watching and may steer you; otherwise work on your own until the draft is written.

Goal: find out exactly what a fresh machine of this image needs to build and test the project, prove it by doing it here, then write that recipe as a draft. Aiden builds a snapshot from it that every later machine for this project starts from.

<!-- fix -->
## Fix the failed build

The project's saved environment failed to build on a fresh machine. Its definition:

{{definition}}

The last lines of the failed build's log:

{{log}}

Find why it failed. Fix `setup` (and whatever else needs it) so a fresh machine passes, and write the whole corrected definition as the draft.

<!-- /fix -->
## Steps

1. Read before you act: manifests and lockfiles (`package.json`, `Cargo.toml`, `go.mod`, `pyproject.toml`, `Gemfile`, …), toolchain pins (`.tool-versions`, `rust-toolchain`, `rust-toolchain.toml`, `.nvmrc`, `.node-version`, `.python-version`, …), CI workflows (`.github/workflows`, `.gitlab-ci.yml`, …), `.devcontainer/devcontainer.json`, Dockerfiles and compose files, the README, `AGENTS.md` and `CONTRIBUTING.md`.
2. Install what the project needs (toolchains at their pinned versions, system packages, dependencies), build it, and run its tests. Iterate until they pass. Where a test needs something no fresh machine can have (a secret, a paid service), leave it out and say so.
3. Write `~/.config/aiden/environment.draft.json` with exactly these keys and no others:

   ```json
   {
     "dir": "{{dir}}",
     "size": "default",
     "setup": "…",
     "maintenance": "…",
     "start": "…",
     "env": {},
     "notes": "…"
   }
   ```

4. Validate it: `jq -e 'keys == ["dir","env","maintenance","notes","setup","size","start"] and (.setup | length > 0) and (.size | IN("small","default","large"))' ~/.config/aiden/environment.draft.json` must print `true`. Aiden picks the draft up by itself and opens it for the user to review.
5. Say when you're done: what `setup` does, and anything you left out.

## Rules for the draft

- `dir`: where the checkout lives, `{{dir}}`.
- `size`: `small`, `default` or `large`. `large` only when the build needs it; `small` when the project is light.
- `setup`: only commands you ran successfully here, in order. It runs in `dir` as `bash -euo pipefail` on a fresh machine with the checkout in place. Non-interactive (`-y`, `--yes`, `CI=1`; never a prompt) and idempotent (safe to run twice).
- `maintenance`: quick and incremental, run after new commits arrive (installing changed dependencies, say); empty when nothing is needed.
- `start`: long-running services the project needs (databases, dev servers); empty when none.
- `env`: non-secret variables only; names match `[A-Za-z_][A-Za-z0-9_]*`.
- `notes`: at most 16 KiB of Markdown for agents on later machines: how to build, test and run the project, and anything surprising you learned.
- No secrets or credentials anywhere: not in any field, and not in any file `setup` writes (no tokens, keys, passwords, logged-in CLIs, `.env` files with secrets). This machine carries the user's sign-ins; the snapshot must not.
