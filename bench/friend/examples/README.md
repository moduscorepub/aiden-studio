# Examples

Implementations agents wrote in ui-agent-bench runs, one per task, framework and model: of that model's passing runs, the one with the best checklist score and then the fewest uncached tokens. Each holds only the source files the agent added or changed; everything else is the framework's starter. `bench.ts publish` writes this directory and `../results/index.html`, which shows each example's final shot beside its code.

```
examples/<task>/<framework>/<model>/
```

| Task | Framework | Model | Run | Uncached tokens | Processed tokens | Turns | Shots | Checklist |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `chat` | aiden | opus-5.5 | `chat-aiden-4` | 34k | 238k | 9 | 3 | 100% |
| `chat` | aiden | sonnet-5.5 | `chat-aiden-4` | 36k | 208k | 8 | 4 | 100% |
| `chat` | aiden | deepseek-v4.1-flash | `chat-aiden-3` | 40k | 289k | 12 | 4 | 100% |
| `chat` | electron | opus-5.5 | `chat-electron-2` | 29k | 190k | 8 | 2 | 100% |
| `chat` | electron | sonnet-5.5 | `chat-electron-4` | 25k | 106k | 5 | 3 | 100% |
| `chat` | electron | deepseek-v4.1-flash | `chat-electron-5` | 67k | 993k | 28 | 5 | 100% |
| `chat` | gpui | opus-5.5 | `chat-gpui-3` | 67k | 872k | 23 | 5 | 100% |
| `chat` | gpui | sonnet-5.5 | `chat-gpui-4` | 39k | 213k | 8 | 4 | 100% |
| `chat` | gpui | deepseek-v4.1-flash | `chat-gpui-4` | 383k | 3.03M | 61 | 8 | 100% |
| `chat` | rune | opus-5.5 | `chat-rune-2` | 31k | 239k | 10 | 4 | 100% |
| `chat` | rune | sonnet-5.5 | `chat-rune-3` | 31k | 192k | 9 | 2 | 100% |
| `chat` | rune | deepseek-v4.1-flash | `chat-rune-3` | 244k | 2.97M | 63 | 15 | 100% |
| `dashboard` | aiden | opus-5.5 | `dashboard-aiden-4` | 28k | 152k | 7 | 2 | 100% |
| `dashboard` | aiden | sonnet-5.5 | `dashboard-aiden-5` | 26k | 123k | 6 | 3 | 100% |
| `dashboard` | aiden | deepseek-v4.1-flash | `dashboard-aiden-4` | 33k | 567k | 21 | 11 | 100% |
| `dashboard` | electron | opus-5.5 | `dashboard-electron-5` | 22k | 138k | 7 | 2 | 100% |
| `dashboard` | electron | sonnet-5.5 | `dashboard-electron-5` | 20k | 95k | 5 | 2 | 100% |
| `dashboard` | electron | deepseek-v4.1-flash | `dashboard-electron-1` | 19k | 239k | 13 | 4 | 100% |
| `dashboard` | gpui | opus-5.5 | `dashboard-gpui-2` | 34k | 274k | 11 | 5 | 100% |
| `dashboard` | gpui | sonnet-5.5 | `dashboard-gpui-5` | 25k | 103k | 5 | 3 | 100% |
| `dashboard` | gpui | deepseek-v4.1-flash | `dashboard-gpui-3` | 70k | 1.57M | 46 | 17 | 100% |
| `dashboard` | rune | opus-5.5 | `dashboard-rune-1` | 38k | 427k | 17 | 4 | 100% |
| `dashboard` | rune | sonnet-5.5 | `dashboard-rune-5` | 35k | 360k | 15 | 3 | 100% |
| `dashboard` | rune | deepseek-v4.1-flash | `dashboard-rune-3` | 81k | 2.15M | 56 | 5 | 100% |
| `motion` | aiden | opus-5.5 | `motion-aiden-3` | 28k | 192k | 7 | 1 | 100% |
| `motion` | aiden | sonnet-5.5 | `motion-aiden-3` | 25k | 128k | 5 | 2 | 100% |
| `motion` | aiden | deepseek-v4.1-flash | `motion-aiden-2` | 42k | 494k | 17 | 6 | 100% |
| `motion` | electron | opus-5.5 | `motion-electron-5` | 27k | 206k | 8 | 2 | 100% |
| `motion` | electron | sonnet-5.5 | `motion-electron-5` | 31k | 190k | 7 | 3 | 100% |
| `motion` | electron | deepseek-v4.1-flash | `motion-electron-4` | 84k | 979k | 29 | 6 | 100% |
| `motion` | gpui | opus-5.5 | `motion-gpui-1` | 57k | 790k | 21 | 3 | 100% |
| `motion` | gpui | sonnet-5.5 | `motion-gpui-5` | 40k | 482k | 15 | 2 | 100% |
| `motion` | gpui | deepseek-v4.1-flash | `motion-gpui-3` | 142k | 4.80M | 79 | 3 | 100% |
| `motion` | rune | opus-5.5 | `motion-rune-1` | 95k | 2.43M | 44 | 5 | 100% |
| `motion` | rune | sonnet-5.5 | `motion-rune-5` | 71k | 1.25M | 27 | 8 | 100% |
| `motion` | rune | deepseek-v4.1-flash | `motion-rune-4` | 244k | 12.51M | 119 | 6 | 100% |

Runs are those of `../results/2026-12-19-anthropic-claude-opus-5-5`, `../results/2026-12-19-anthropic-claude-sonnet-5-5`, `../results/2026-12-19-aiden-deepseek-deepseek-v4.1-flash`.

To build one, lay it over a copy of the framework's template, which `bench.ts setup` makes (fonts, toolchain and AidenKit's generated manifest included):

```sh
bun bench/friend/bench.ts setup
cp -R ~/.cache/ui-agent-bench/templates/aiden /tmp/app
cp -R bench/friend/examples/motion/aiden/opus-5.5/. /tmp/app/
cd /tmp/app && CARGO_BUILD_BUILD_DIR=~/.cache/ui-agent-bench/cargo-build ./shot shot.png 1100
```

Benchmark sessions never see these: AidenKit trials build against a snapshot that leaves out `bench/`, and a session that reaches this directory fails its integrity check.
