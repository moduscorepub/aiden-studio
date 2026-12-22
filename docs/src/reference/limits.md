# Limits

Every fixed cap, timeout and default the plugin runtime applies, with its
value and what happens at the edge. None of them
are configurable. The concept pages explain why each exists; this page is the
lookup table.

## Packages and manifests

| Limit | Value | At the limit |
| --- | --- | --- |
| `plugin.toml` size | 64 KiB | Problem `plugin.toml is larger than 64 KiB` |
| Manifest schema | `1` | Problem `unsupported schema N` |
| Plugin, block and lens ids | `^[a-z][a-z0-9-]{0,31}$` (1–32 bytes) | Problem `invalid id …`, `invalid block id …`, `invalid lens id …` |
| Plugin `name` | 1–64 Unicode characters | Problem `name must be 1-64 characters` |
| Lens `match` patterns | At least 1 per lens | Problem `lens "x" needs at least one match pattern` |
| Total `styles` size | 256 KiB, after joining, with every `[ui.<name>] styles` | Problem `styles are larger than 256 KiB` |
| `[ui.<name>]` entry, modules and messages | 1 MiB of raw source, comments included; module names count | Problem `ui.<name>: its entry, modules and messages are over the 1048576-byte UI source limit (comments count)` |
| `[ui.<name>]` modules | 32 | Problem `ui.<name>: more than 32 modules` |
| Plugins per host | 64 valid packages, by id | Problem `too many plugins` for each past the 64th |
| `aiden.command` ids, `aiden.css` names | ASCII letters, digits, `_`, `-`; not empty; not `bind` / `styles` | Raises at the call |
| Default icon | `puzzle` | Used for an unknown or absent icon |

See [Manifest Reference](manifest.md).

## VMs and budgets

| Limit | Value | At the limit |
| --- | --- | --- |
| Memory per VM | 256 MiB | The allocating call raises a Luau memory error |
| Host call budget | 2 s of Lua time per call, including running `host.luau` | Raises `aiden: <hook> exceeded 2000 ms`; the hook pauses in that VM |
| Window call budget | 50 ms of Lua time per call, including running `window.luau` | Raises `aiden: <hook> exceeded 50 ms`; hook paused |
| Chrome formatters and `available` | 4 ms of Lua time per call | Raises `aiden: <hook> exceeded 4 ms`; hook paused |
| Thread CPU time per call, native calls included | 10 budgets (20 s, 500 ms, 40 ms) | Raises `aiden: <hook> exceeded <n> ms of CPU time, native calls included`; hook paused |
| Wall time per call, blocked native calls included | 100 budgets (200 s, 5 s, 400 ms) | Raises `aiden: <hook> exceeded <n> ms of wall time, blocked native calls included`; hook paused |
| Nested calls | The outer call's deadline when earlier | |
| Paused hook | 5 s after a first trip; doubled for a trip within 10 min of the last pause's end, up to 5 min; back to 5 s after 10 min without one. A reload ends it | Calls are skipped: `aiden: <hook> is paused for <n> s after exceeding its budget`, logged at debug; due timer, process, fetch and await callbacks run when it ends |

Lua time leaves out native calls (Aiden's API, `aiden.fs`, `aiden.kv`, starting
a process, compiling a module, long builtins) and waits for the CPU. Budgets
are checked at Luau's interrupt (function calls, returns and loop
iterations): a native call finishes before the check, and one that never
returns (an unbounded `aiden.fs.read` of a FIFO) hangs its thread. See
[Runtime, Budgets, and JIT](../concepts/runtime.md#budgets).

## Host workers

| Limit | Value | At the limit |
| --- | --- | --- |
| `spawn` filter wait | 50 ms per plugin | That plugin's answer is discarded; logged `plugin spawn filter took over 50 ms; skipped` |
| Retiring worker on reload | 3 s to release its blocks | Logged `plugin worker didn't retire in time`; the reload goes on |
| `cx` request rounds after one call | 8 | Requests still queued (a `view` that calls `cx:render`) are dropped; logged `plugin keeps re-rendering; requests dropped` |
| Lens capture states per plugin | 256 | Finished captures are dropped first, least recently used first; a dropped capture is rebuilt from the block's output on its next event |
| Lens blocks whose plugin the host remembers | 4096 | The oldest are forgotten; their events are routed by re-claiming the block's command |
| `aiden plugin reload` wait | 60 s | `the session daemon did not answer`, exit 124 |

## Lenses

| Limit | Value | At the limit |
| --- | --- | --- |
| View tick while the command runs | One `view` per 250 ms per block, and only after new lines | Lines accumulate until the next tick; `finish` always triggers a final `view` |
| Captured output per command | 16 MiB | The capture is abandoned; the output stays ordinary terminal text |
| A lens view waiting for its block | 5 s | A view that reaches a window before the window shows its lens block is retried until the block appears, then dropped after 5 s or when the pane goes |
| `aiden.parse.json_tree` nodes | 5000 | The rest is summarized by an overflow line |

Aiden's built-in lenses also stop at 5000 rows and add
`aiden.ui.overflow(n)`'s line; plugin builders such as `aiden.ui.table` don't
truncate, so cap long views yourself.

## Blocks

| Limit | Value | At the limit |
| --- | --- | --- |
| Frame message size | 64 KiB | Larger frames are split into chunks the surface protocol reassembles |
| Pending input from the pane | 16 MiB | An incomplete sequence larger than this is dropped |
| CSI or SS3 key sequence | 64 bytes | Longer sequences are dropped |

## Window half

| Limit | Value | At the limit |
| --- | --- | --- |
| Window events and ready callbacks | Up to 64 events and 64 callbacks per poll, 4 ms per group | Finishes the current event or callback, then schedules the next poll |
| Pending window events | 512 events with listeners | Prioritizes [focus and lifecycle changes](events.md#delivery-and-ordering) over shell commands, titles and working directories |
| Chrome formatter cache | 256 inputs per formatter | The cache is cleared and refilled |
| Pane and tab ids in Lua | The host's own id below 2^44; a remote host's tag above it | Ids stay exact in a Lua number |
| Companion export arguments and answers | 1 MiB of encoded JSON | A longer string answer is cut and ends with `[… N bytes cut]`; anything else fails |
| `call:fail` message | 16 KiB | The rest is dropped |
| `aiden.secrets` value | 64 KiB | The awaitable fails |
| `aiden.secrets` name | `[a-z0-9][a-z0-9._-]{0,63}` | The awaitable fails |
| Widget card rows | 32; 3 buttons per row (6 as `tabs`); a chart's newest 120 bars and 4 marks | Rows past 32 and the chart's oldest bars are dropped; a row over the rest is left out and logged |
| Selection source ranges | 256 per `cx.session:selection` | `source.more` counts the rest |
| Notes (`cx.session:annotate`) | 1–16 ranges; `id` 1–64, `badge` 1–32, `title` 200 characters | Raises `cx.session:annotate: <why>` |
| `cx.hosts:send` answer wait | 30 s by default, `timeout_ms` up to 600 s | The awaitable fails as timed out |

## Shared API

| Limit | Value | At the limit |
| --- | --- | --- |
| `aiden.process.run` output | 16 MiB per stream | The rest is read and discarded |
| `aiden.process.run` timeout | None unless `timeout_ms` is given | The process is killed, `timed_out = true`, `status = -1` |
| `aiden.process.spawn` output waiting for its callbacks | 16 MiB per child, each line or chunk counting 64 bytes more | Aiden stops reading: the child blocks on its next write until the callbacks catch up |
| `aiden.process.spawn` line (`split = "lines"`) | 16 MiB | The line comes in pieces of 16 MiB |
| `aiden.process.spawn` `exit` result's `stderr` | The last 64 KiB, only without a `stderr` callback | Earlier bytes are dropped |
| `process_exit` `stdout` and `stderr` (a `run` or `spawn` child that outlived its VM) | The last 64 KiB of each | Earlier bytes are dropped |
| `process_exit` ends kept while no VM takes them | 64 per plugin | The oldest are dropped, with a warning in the log |
| `aiden.process.spawn` in Companion's VM | Not available | Raises `aiden.process.spawn is not available to Companion` |
| `aiden.fetch` response body | 16 MiB, none with `stream` | The request fails with `error` (nothing is truncated) |
| `aiden.fetch` body waiting for `stream` | 16 MiB per request, each chunk counting 64 bytes more | The request stops reading until the `stream` calls catch up |
| `aiden.fetch` `stream` chunk | 64 KiB (one read) | The next read is the next chunk |
| `aiden.fetch` `stream` in Companion's VM | Not available | Raises `aiden.fetch: stream is not available to Companion` |
| `aiden.fetch` timeout | 30 s unless `timeout_ms` is given | The request fails with `timed_out = true` |
| `aiden.fetch` redirects | 10 | The request fails with `error` |
| `aiden.json.encode` nesting | 128 levels | Raises `cannot encode tables nested this deep (or cyclic) as JSON` |
| Integers in JSON | Exact up to 2^53 | Larger integral numbers encode as floats |
| `aiden.process` on iOS | Not available | Raises `aiden.process is not available on iOS` |

Timers, processes, requests in flight, `aiden.kv` keys and `aiden.fs` reads
have no count or size caps of their own; the VM's memory limit and the call
budget bound them.

## Watching and reload

| Limit | Value | Meaning |
| --- | --- | --- |
| Change batching | 300 ms | Changes within this window cause one reload |
| Fallback poll interval | 2 s | Where no native watch is live (iOS, network volumes, inotify exhausted) |
| Poll fingerprint depth | 8 directory levels | Deeper changes aren't noticed by the poll |
| Poll fingerprint size | 10,000 entries | Entries past this aren't noticed by the poll |

See [Lifecycle and Reload](../concepts/lifecycle.md#watching).

## Logs

| Limit | Value | Meaning |
| --- | --- | --- |
| Default filter | `warn,aiden=info` | `aiden.log.info`, `debug` and `print` are dropped unless `AIDEN_LOG` enables `aiden::plugin` |
| Log file rotation | 16 MiB per file, two old files kept | Applies to the whole Aiden log the plugin writes into |

See [Runtime, Budgets, and JIT](../concepts/runtime.md#logs).

## Related pages

- [Runtime, Budgets, and JIT](../concepts/runtime.md)
- [Errors](errors.md) for the messages these limits produce.
