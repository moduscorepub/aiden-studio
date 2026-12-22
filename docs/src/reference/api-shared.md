# Shared API

These members exist in both the host and the window context. They behave the
same in both, except where a note says which context's machine, thread or
`cx` is involved. The view builders (`aiden.ui`) and parsers (`aiden.parse`)
are shared too and have their own page, [UI Builders](ui.md).

## Identity

### `aiden.context`

```lua
aiden.context: "host" | "window"
```

Which half this VM runs: `"host"` for the `host` entry, `"window"` for the
`window` entry. Use it in modules both entries `require`.

### `aiden.plugin`

```lua
aiden.plugin: PluginInfo

type PluginInfo = {
	id: string,
	name: string,
	dir: string,
	data: string,
}
```

| Field | Value |
| --- | --- |
| `id` | Manifest `id` |
| `name` | Manifest `name` |
| `dir` | Absolute path of the package directory (the link target for a linked package) |
| `data` | Absolute path of the plugin's data directory, `<state>/plugin-data/<id>`, created before the entry runs |

The data directory belongs to the plugin; `aiden.kv` keeps `kv.json` there and
processes started with `aiden.process.run` or `aiden.process.spawn` see it as
`AIDEN_PLUGIN_DATA`.

### `aiden.runtime`

```lua
aiden.runtime: RuntimeInfo

type RuntimeInfo = {
	os: string,
	jit: boolean,
}
```

| Field | Value |
| --- | --- |
| `os` | `"macos"`, `"linux"`, `"windows"` or `"ios"` |
| `jit` | `true` when Luau native code generation is active for this VM; always `false` on iOS and in development builds |

See [Runtime, Budgets, and JIT](../concepts/runtime.md#jit).

## Localization

`aiden.i18n` is available in both contexts and in Companion. Each VM has its
own message bundle. It automatically loads `<locale>.toml` and
`<locale>.json` catalogs from the package's
[`locales` directory](manifest.md#localization), if one exists.

```lua
local i18n = aiden.i18n
local text = i18n.t("inbox.unread", { count = 3 })
```

A catalog uses strings and tables. Nested keys join with dots: `[inbox]`
in TOML or an `inbox` object in JSON can contain `unread`. Messages support
ICU interpolation (`{name}`), plurals
(`{count, plural, one {# message} other {# messages}}`) and selects
(`{kind, select, error {Error} other {Notice}}`). A leaf table whose keys
are plural categories (`zero`, `one`, `two`, `few`, `many`, `other`) or exact
integer matches such as `"=0"` is a plural message, selected by `args.count`.
`#` is the formatted count in either kind of plural message.

| Function | Result |
| --- | --- |
| `locale()` | The active language tag, such as `"fr-CA"` |
| `dir()` | `"ltr"` or `"rtl"` for the active locale |
| `fallback_chain()` | The active tag, its parents and `"en"`, in lookup order |
| `locales()` | Sorted tags loaded in this VM |
| `t(key, args?)` | Formats a message with string, number or boolean arguments. `args.locale` overrides the active locale; a missing message returns `args.default` or `key` |
| `has(key, locale?)` | Whether lookup finds the key, including fallbacks |
| `load(catalogs)` | Merges a Lua table keyed by locale, using the same nesting and plural rules as files; returns the number of messages inserted or replaced |
| `load_dir(rel_path?)` | Merges locale files from a path inside the package (default `"locales"`); returns the number of locale tags loaded |
| `plural(n, opts?)` | CLDR plural category; `{ ordinal = true }` asks for the ordinal category instead |
| `number(n, opts?)` | Grouped number, with optional `decimals` (0–100). `percent = true` formats a ratio (`0.5` as `50%` in English); `bytes = true` formats a byte count with IEC units such as KiB |
| `ago(unix_secs, opts?)` | Relative age with `form = "compact"` (default) or `"prose"`; `now` overrides the current Unix timestamp in seconds |
| `list(items, opts?)` | Joins strings using `style = "and"` (default), `"or"` or `"unit"` |
| `host_t(domain, key, args?)` | Formats a message from a registered built-in catalog, or returns `nil` if absent; accepts `args.locale` |

All formatting options accept a `locale` override. Plugin message lookup
tries the requested locale and its parents, then the package's
`default_locale` and its parents before falling back to English.
`load_dir` rejects absolute paths, `..`, and symlinks that escape the
package. It reads at most 64 locale files of at most 512 KiB each.

See the [host `locale` event](events.md#locale) for reacting to locale
changes in a running host plugin.

## Logging

### `aiden.log`

```lua
aiden.log.debug: (...any) -> ()
aiden.log.info: (...any) -> ()
aiden.log.warn: (...any) -> ()
aiden.log.error: (...any) -> ()
```

Writes one record to Aiden's log at that level, target `aiden::plugin`, with
field `plugin` set to the plugin id. Arguments are converted with `tostring`
and joined with tabs, as `print` does. Global `print` is `aiden.log.info`.

```lua
aiden.log.warn("cache miss", key, #entries)
```

Nothing is returned and nothing raises. Aiden's default log filter is
`warn,aiden=info`, so only `warn` and `error` records from `aiden::plugin`
are kept; set `AIDEN_LOG=warn,aiden=info,aiden::plugin=debug` to keep
`info` (and `print`) and `debug`. See [Debugging](../guides/debugging.md) for
where the log is.

## JSON

The same conversion carries view trees, block state, `kv` values and events,
so its rules apply wherever a Lua value becomes JSON.

| Lua | JSON |
| --- | --- |
| `nil`, `aiden.json.null` | `null` |
| boolean | boolean |
| integer, or a float with no fraction within ±2^53 | integer |
| other finite float | number |
| string | string (invalid UTF-8 replaced) |
| table with keys exactly `1..n`, `n > 0` | array |
| empty table tagged by `aiden.json.array` or decoded from `[]` | `[]` |
| empty untagged table | `{}` |
| any other table | object, keys sorted; number keys become their text |

Functions, userdata other than `aiden.json.null`, threads, NaN and infinities
cannot be encoded; nesting deeper than 128 tables (which a cycle reaches) is
refused.

### `aiden.json.encode`

```lua
aiden.json.encode: (value: any, pretty: boolean?) -> string
```

| Parameter | Type | Meaning |
| --- | --- | --- |
| `value` | `any` | Value to encode |
| `pretty` | `boolean?` | Indent the output (default `false`) |

Returns the JSON text.

Raises `cannot encode a <type> as JSON`, `cannot encode a <type> key as JSON`,
`cannot encode <n> as JSON` (non-finite number) or `cannot encode tables
nested this deep (or cyclic) as JSON`.

### `aiden.json.decode`

```lua
aiden.json.decode: (text: string) -> any
```

Decodes `text`. Arrays come back as tables tagged as arrays (so they
re-encode as arrays even when empty); `null` inside an array becomes
`aiden.json.null`; object members whose value is `null` are dropped. Integers
come back as integers.

Raises `aiden.json.decode: <parser message>` for invalid JSON.

```lua
local cfg = aiden.json.decode(aiden.fs.read("config.json"))
local port = cfg.port or 8080
```

### `aiden.json.array`

```lua
aiden.json.array: (<T>(t: T) -> T) & (() -> { any })
```

Tags `t` (or a new empty table) as a JSON array and returns it, so an empty
one encodes as `[]` rather than `{}`. A non-empty table with keys `1..n`
encodes as an array with or without the tag.

```lua
aiden.json.encode({ items = aiden.json.array() })  --> {"items":[]}
```

### `aiden.json.null`

```lua
aiden.json.null: JsonNull
```

A value that stands for JSON `null` where Lua `nil` cannot (array items,
explicit nulls in objects).

## Binary data

### `aiden.base64`

```lua
aiden.base64.encode: (bytes: string, opts: { url: boolean? }?) -> string
aiden.base64.decode: (text: string) -> string
```

Converts binary strings to and from base64 text, for HTTP APIs, tokens and
files. Both halves and Companion's VM have it.

| Function | Behavior |
| --- | --- |
| `encode(bytes)` | The standard alphabet (`+`, `/`) with `=` padding |
| `encode(bytes, { url = true })` | The URL-safe alphabet (`-`, `_`) without padding, as JWTs and Gmail's `raw` use |
| `decode(text)` | The bytes `text` encodes in either alphabet (not both in one text), padding optional; ASCII whitespace (line breaks of MIME bodies) is ignored |

`decode` raises `aiden.base64.decode: <reason>` for anything else:
``invalid character `<c>` ``, `invalid byte 0x<hh>`, `misplaced padding`,
`truncated input` or `nonzero trailing bits`.

```lua
local auth = "Basic " .. aiden.base64.encode(user .. ":" .. password)
local body = aiden.base64.decode(part.body.data) -- URL-safe, unpadded
```

### `aiden.sha256`

```lua
aiden.sha256: (data: string) -> string
```

The SHA-256 of `data`'s bytes as 64 lowercase hex digits, to check a download
or find a file by the content hash another program recorded. Both halves and
Companion's VM have it. A digest given in base64 compares after
`aiden.base64.decode` and hex encoding, or hash the other way round:

```lua
local ok = aiden.sha256(aiden.fs.read(path, 64 * 1024 * 1024)) == expected_hex
```

## Time and environment

### `aiden.now`

```lua
aiden.now: () -> number
```

Milliseconds on a monotonic clock, with a fractional part. The origin is the
first call in the process, so only differences mean anything. In the host
context of a headless run (`aiden shot`, `aiden serve`), it reads the run's
virtual time. That time only moves on `wait` and settles, so a busy loop on
`aiden.now` never ends there.

### `aiden.getenv`

```lua
aiden.getenv: (name: string) -> string?
```

The value of environment variable `name` in this context's process, or `nil`
when it is unset or not valid Unicode. The host context reads the session
daemon's environment (or the window's, when no daemon runs); the window
context reads the Aiden app's.

### `aiden.timer`

```lua
aiden.timer: (ms: number, fn: (cx: WindowCx?) -> ()) -> TimerHandle

declare extern type TimerHandle with
	function cancel(self): ()
end
```

| Parameter | Type | Meaning |
| --- | --- | --- |
| `ms` | `number` | Delay in milliseconds; negative counts as 0 |
| `fn` | function | Called once when the delay has passed |

Returns a handle; `handle:cancel()` removes the timer and does nothing once
it fired or the VM is gone.

The callback runs on the thread that owns the VM, never concurrently with
another handler of the same plugin and context, under the context's normal
budget, as hook `timer`. In the window context it receives a fresh window
`cx`; in the host context it receives nothing. A failing host timer is
toasted to every window. Host timers and `aiden.sleep` in a headless run come
due on its virtual time, so a scenario's `wait` fires them.

Raises `aiden.timer: ms must be finite` for `inf` or `nan`, `aiden.timer: ms is
too large` for a delay past what the system clock can schedule, and `the
plugin is gone` when called after the VM was dropped (from a callback that
outlived a reload).

```lua
local function tick(cx)
	cx:toast("info", "Still here")
	aiden.timer(60000, tick)
end
aiden.timer(60000, tick)
```

Timers do not repeat; reschedule from the callback. A reload drops every
pending timer with its VM.

### Awaitables and `aiden.sleep`

```lua
type Awaitable<T> = {
	kind: string,
	id: number,
	next: (self: Awaitable<T>, fn: (result: T?, err: string?, cx: WindowCx?) -> ()) -> (),
}
aiden.sleep: (ms: number) -> Awaitable<nil>
```

An awaitable holds an async operation's VM-local identity and result.
`a:next(fn)` queues `fn(result, err, cx?)` on the VM's owning thread as
hook `await`, under the normal callback budget. On success `err` is nil;
on failure `result` is nil and `err` is a string. Window callbacks receive
a fresh `cx`. Callbacks registered after completion are still queued,
never called inline. Multiple callbacks may observe the same result.

`aiden.sleep(ms)` resolves with nil after finite, nonnegative milliseconds.
The owner schedules it alongside ordinary timers; it does not block the VM.

```lua
aiden.sleep(100):next(function(_, err, cx)
	if err then error(err) end
	cx:toast("info", "Finished waiting")
end)
```

Companion's `lua` calls use `await(a)` instead of callbacks. Her VM captures `print`,
has a 64 MiB memory limit and exposes `loadstring`. `require("name")` loads a saved
snippet; use `aiden.fs.read` and `loadstring` for source from any path. Her
environment, filesystem, process and network APIs have ordinary window-plugin
capabilities, including in async callbacks. Relative filesystem paths resolve
against her VM's working directory; plugin registration APIs remain unavailable.
Normal argument validation, operation failures, deadlines and resource budgets
still apply. Ordinary plugin globals and budgets are unchanged.

## Storage

### `aiden.kv`

```lua
aiden.kv.get: (key: string) -> any
aiden.kv.set: (key: string, value: any) -> ()
```

A persistent map of JSON values in `<data>/kv.json`. It is a plain file:
window halves keep credentials in [`aiden.secrets`](api-window.md#ternsecrets).

| Function | Behavior |
| --- | --- |
| `get(key)` | The value stored under `key`, converted from JSON, or `nil` |
| `set(key, value)` | Stores `value`; `nil` (or `aiden.json.null`) deletes the key. The whole file is rewritten atomically (temp file and rename), pretty-printed |

A missing store is an empty map. Both `get` and `set` raise when the store
cannot be read or contains invalid JSON; these failures do not silently
return `nil` or overwrite it. The last successfully loaded cache is retained,
but is not served as a successful fallback: the next call retries loading.
`set` also raises the JSON conversion errors listed under [JSON](#json), and
`aiden.kv.set: <io error>` when the file cannot be written.

Both halves and every window's window half share the one file. Each VM
keeps the map in memory and reads `kv.json` again when its modification
time or length changed, so `get` sees other VMs' writes and `set` changes
the current map instead of writing back a stale copy. Simultaneous sets
from two VMs race; the last rename wins.

```lua
local runs = (aiden.kv.get("runs") or 0) + 1
aiden.kv.set("runs", runs)
```

### `aiden.fs`

```lua
aiden.fs.read: (path: string, max_bytes: number?) -> string
aiden.fs.write: (path: string, text: string) -> ()
aiden.fs.list: (path: string) -> { string }
aiden.fs.exists: (path: string) -> boolean
aiden.fs.mkdir: (path: string) -> ()
aiden.fs.remove: (path: string) -> ()
```

Synchronous file access on the machine this context runs on. A relative path
resolves against the plugin directory (`aiden.plugin.dir`), not a pane's
working directory; `~` is not expanded.

| Function | Behavior | Raises |
| --- | --- | --- |
| `read(path, max_bytes?)` | Raw bytes (not checked for UTF-8); an optional nonnegative integer byte bound requires a regular, non-symlink file | `aiden.fs.read <path>: <error>` |
| `write(path, text)` | Creates or truncates the file and writes `text`; parent directories must exist | `aiden.fs.write <path>: <error>` |
| `list(path)` | Entry names of a directory, sorted, as an array | `aiden.fs.list <path>: <error>` |
| `exists(path)` | Whether the path exists (follows symlinks) | never |
| `mkdir(path)` | Creates the directory and missing parents; an existing directory is fine | `aiden.fs.mkdir <path>: <error>` |
| `remove(path)` | Removes a file or symlink, or a directory with everything in it | `aiden.fs.remove <path>: <error>` |

The path in the error is the resolved absolute path.

Use `aiden.fs.read(path, 64 * 1024)` for untrusted small files. With a bound,
directories, FIFOs, devices, and final-component symlinks/reparse points
are rejected. The opened handle is checked, not just an earlier path stat:
replacement races cannot redirect a read into a blocking FIFO or device.
An oversized file is rejected before its contents are allocated or read;
growth after the check is detected with at most `max_bytes` buffered bytes
and a one-byte probe. This is implemented on both Unix and Windows.
Symlinks in ancestor directories are still resolved normally. Without the
bound, `read` retains ordinary filesystem read semantics, including following
symlinks and unbounded allocation. A bound is not a wall-clock deadline:
regular-file reads on slow disks or network filesystems can still block.

Every call blocks the context's thread. In the window context that is the UI
thread under a 50 ms budget: keep reads small, and move large or slow work to
`aiden.process.run`.

```lua
local notes = aiden.plugin.data .. "/notes"
aiden.fs.mkdir(notes)
aiden.fs.write(notes .. "/today.md", "# Today\n")
```

## Processes

### `aiden.process.run`

```lua
aiden.process.run: ((argv: { string }, opts: ProcessOptions?, cb: (result: ProcessResult, cx: WindowCx?) -> ()) -> ())
	& ((argv: { string }, cb: (result: ProcessResult, cx: WindowCx?) -> ()) -> ())
	& ((argv: { string }, opts: ProcessOptions?) -> Awaitable<ProcessResult>)

type ProcessOptions = {
	cwd: string?,
	env: { [string]: string }?,
	stdin: string?,
	timeout_ms: number?,
}

type ProcessResult = {
	status: number,
	stdout: string,
	stderr: string,
	timed_out: boolean,
}
```

Starts `argv[1]` with arguments `argv[2..]` directly (no shell), on this
context's machine, and returns at once. When the process exits and its
output is read, `cb` runs on the VM's thread as hook `process`.

Without `cb`, `run(argv, opts?)` returns an `Awaitable<ProcessResult>`.
Use `:next(function(result, err, cx) ... end)` in a plugin or
`await(aiden.process.run(argv, opts))` in Companion's `lua` tool. Spawn failures
still raise at the call; process failures are represented by the result's
status, not an await error.

| Parameter | Type | Meaning |
| --- | --- | --- |
| `argv` | `{ string }` | Program and arguments; the program is looked up on `PATH` (below) |
| `opts` | `ProcessOptions?` | May be omitted entirely: `run(argv, cb)` |
| `cb` | function | Receives the result; in the window context also a fresh window `cx` |

| Option | Default | Meaning |
| --- | --- | --- |
| `cwd` | the plugin directory | Working directory; a relative path resolves against the plugin directory |
| `env` | none | Variables added to the inherited environment |
| `stdin` | empty | Bytes written to stdin, which then closes |
| `timeout_ms` | none | Kills the process after this many milliseconds (values ≤ 0 mean none) |

| Result field | Meaning |
| --- | --- |
| `status` | Exit code; `-1` when killed by the timeout or ended by a signal |
| `stdout` | Captured standard output, at most 16 MiB (the rest is read and discarded) |
| `stderr` | Captured standard error, at most 16 MiB |
| `timed_out` | `true` when `timeout_ms` elapsed and the process was killed |

Every process also gets `AIDEN_PLUGIN_DATA` set to `aiden.plugin.data`. In
the window context it also gets `AIDEN_WINDOW_KEY` set to the window's key
([`cx:window_key()`](api-window.md#window-cx)), so `aiden …` commands it
runs work on that window's sessions; `opts.env` can override either.

On macOS and Linux a process runs with the `PATH` the user's login shell
builds, and its program is looked up there, as a terminal's prompt finds it:
a Aiden started from the Dock or a desktop launcher otherwise has only the
system's. `PATH` in `opts.env` replaces it; when the login shell gives no
answer, a process keeps Aiden's own `PATH`. `aiden.process.spawn` does the same.

Raises at the call:

- `aiden.process.run(argv, opts?, cb): bad arguments` when the arguments are
  not `(argv, cb)`, `(argv, opts, cb)` or `(argv, nil, cb)`;
- `aiden.process.run: argv is empty`;
- `aiden.process.run <program>: <error>` when the program cannot be started
  (not found, not executable, bad `cwd`);
- `aiden.process is not available on iOS` on iOS, in every case.

A non-zero exit is not an error: check `status`. Pending callbacks are
dropped when the VM is (a reload, a daemon upgrade in place); the process
itself keeps running to its end, `timeout_ms` included, and the plugin's
new VM hears that end as a
[`process_exit` event](events.md#unload-and-process_exit) (pid, status, the
last 64 KiB of each stream). A failing host callback is toasted to every
window.

```lua
local repo = (aiden.getenv("HOME") or "") .. "/src/project"
aiden.process.run({ "git", "rev-parse", "--abbrev-ref", "HEAD" }, { cwd = repo, timeout_ms = 2000 }, function(r, cx)
	if r.status == 0 then
		cx:toast("info", "On branch " .. r.stdout:gsub("%s+$", ""))
	end
end)
```

(This sample is a window entry; in a host entry `cx` is `nil`.)

### `aiden.process.spawn`

```lua
aiden.process.spawn: (argv: { string }, opts: SpawnOptions?) -> Child

type SpawnOptions = {
	cwd: string?,
	env: { [string]: string }?,
	split: ("lines" | "chunks")?,
	stdout: ((data: string, cx: WindowCx?) -> ())?,
	stderr: ((data: string, cx: WindowCx?) -> ())?,
	exit: ((result: SpawnExit, cx: WindowCx?) -> ())?,
}

type SpawnExit = {
	pid: number,
	status: number,
	stderr: string,
}

declare extern type Child with
	pid: number
	function write(self, data: string): ()
	function close_stdin(self): ()
	function kill(self, signal: ("terminate" | "interrupt" | "kill")?): ()
end
```

Starts `argv[1]` with arguments `argv[2..]` directly (no shell), on this
context's machine and on the calling thread, like `run`, and returns its
handle at once. Its output streams to `stdout` and `stderr` and its end to
`exit`, each on the VM's thread as hook `process`, in the order they
happened; `exit` comes after the last of the output.

| Option | Default | Meaning |
| --- | --- | --- |
| `cwd` | the plugin directory | Working directory; a relative path resolves against the plugin directory |
| `env` | none | Variables added to the inherited environment |
| `split` | `"lines"` | `"lines"`: each complete line without its `\n` or `\r\n`, then what is left unterminated at the stream's end; `"chunks"`: the bytes of each read. A line past 16 MiB comes in pieces of 16 MiB |
| `stdout` | none | Called with standard output as it arrives; without it the output is read and dropped |
| `stderr` | none | Called with standard error as it arrives; without it `exit` gets its last 64 KiB |
| `exit` | none | Called once when the process ended |

| `SpawnExit` field | Meaning |
| --- | --- |
| `pid` | Its process id |
| `status` | Exit code; `-1` when a signal ended it (`child:kill` included) |
| `stderr` | The last 64 KiB of its standard error when no `stderr` callback took it, else empty |

| `Child` member | Meaning |
| --- | --- |
| `pid` | Its process id |
| `write(data)` | Queues `data` for its stdin in order, without blocking; raises `aiden.process.spawn: the child's stdin is closed` once `close_stdin` ran or the child ended |
| `close_stdin()` | Closes its stdin after what was queued |
| `kill(signal?)` | `"terminate"` (SIGTERM, default), `"interrupt"` (SIGINT) or `"kill"` (SIGKILL); on Windows each ends the process. No effect once it ended |

A child gets the same environment as `run`'s (`AIDEN_PLUGIN_DATA`, and
`AIDEN_WINDOW_KEY` in the window context). Its stdin stays open until
`close_stdin` or the VM's end.

At most 16 MiB of output waits for the callbacks (each line or chunk counts
64 bytes more); past that Aiden stops reading, and the child blocks on its
next write until the VM's owner has taken what waits. While hook `process`
is paused, its output waits the same way.

Raises at the call:

- `aiden.process.spawn: argv is empty`;
- `aiden.process.spawn <program>: <error>` when the program cannot be started;
- `aiden.process.spawn: split must be "lines" or "chunks", not <value>`;
- `aiden.process.spawn is not available to Companion` in Companion's VM;
- `aiden.process is not available on iOS` on iOS, in every case.

`child:kill` raises on any other signal name.

When the VM that spawned it goes (a reload, a daemon upgrade in place), the
child's stdin closes after what was queued and its callbacks are dropped;
the child runs on, its output is read and dropped, and the plugin's new VM
hears its end as a [`process_exit` event](events.md#unload-and-process_exit)
(pid, status, the last 64 KiB of each stream). A daemon upgrade in place
hands it over like `run`'s children.

```lua
local tail = aiden.process.spawn({ "tail", "-F", "/var/log/app.log" }, {
	stdout = function(line)
		if line:find("ERROR", 1, true) then
			aiden.log.warn(line)
		end
	end,
})
aiden.on("unload", function()
	tail:kill()
end)
```

## Network

### `aiden.fetch`

```lua
aiden.fetch: ((url: string, opts: FetchOptions?, cb: (result: FetchResult, cx: WindowCx?) -> ()) -> ())
	& ((url: string, cb: (result: FetchResult, cx: WindowCx?) -> ()) -> ())
	& ((url: string, opts: FetchOptions?) -> Awaitable<FetchResult>)

type FetchOptions = {
	method: string?,
	headers: { [string]: string }?,
	body: string?,
	timeout_ms: number?,
	stream: ((chunk: string, head: FetchHead, cx: WindowCx?) -> boolean?)?,
}

type FetchHead = {
	status: number,
	headers: { [string]: string },
}

type FetchResult = {
	status: number,
	headers: { [string]: string },
	body: string,
	error: string?,
	timed_out: boolean,
}
```

Sends one HTTP/1.1 request from this context's machine, off the VM's thread,
and returns at once (nothing with a callback, an awaitable without one).
In the host context that is the session
daemon's machine, so a remote host's plugins fetch from that host; in the
window context it is the machine showing the window. When the whole response
has been read, or the request failed, `cb` runs on the VM's thread as hook
`fetch`. Unlike `aiden.process.run`, it works on iOS. At most 16 requests of
all plugins in the process run at once; the rest wait their turn, and their
timeouts start when they do.

Without `cb`, `fetch(url, opts?)` returns an `Awaitable<FetchResult>`.
Network errors still set `result.error`; malformed arguments still raise
at the call. The callback forms retain their existing signatures and hooks.

| Parameter | Type | Meaning |
| --- | --- | --- |
| `url` | `string` | An absolute `http://` or `https://` URL, already percent-encoded (nothing is encoded for you) |
| `opts` | `FetchOptions?` | May be omitted entirely: `fetch(url, cb)` |
| `cb` | function | Receives the result; in the window context also a fresh window `cx` |

| Option | Default | Meaning |
| --- | --- | --- |
| `method` | `"GET"` | Any HTTP method token, case-insensitive (sent uppercase), so `"propfind"` works |
| `headers` | none | Request headers, name → value; `User-Agent` is `Aiden` unless set here |
| `body` | none | Request body bytes, sent with `Content-Length`. Without `body` no body is sent; `""` sends an empty one |
| `timeout_ms` | `30000` | The whole exchange (connecting, TLS, sending, response headers and body, every redirect) must finish within it, or the request fails with `timed_out = true`. Values ≤ 0 mean the default; `math.huge` means no practical limit |
| `stream` | none | Called with the response body as it arrives instead of collecting it; see [Streaming a response](#streaming-a-response) |

| Result field | Meaning |
| --- | --- |
| `status` | The HTTP status. Every status is a response: 404 or 500 is not an error. `0` when `error` is set |
| `headers` | Response headers by lowercase name; a repeated header's values joined with `", "`. Empty when `error` is set |
| `body` | Response body bytes (not checked for UTF-8), at most 16 MiB. `""` when `error` is set or `stream` took the body |
| `error` | `nil` when a whole response arrived; otherwise why not (no such host, connection refused, TLS failure, timeout, too many redirects, a body over 16 MiB, `stopped` by `stream`, …) |
| `timed_out` | `true` when `timeout_ms` (or the 30 s default) ended the request |

The `error` text comes from the HTTP client (for example `timeout: global`,
`too many redirects`, `io: Connection refused (os error 61)`); show it, don't
parse it.

Raises at the call (network failures never raise; they arrive in
`result.error`):

- `aiden.fetch(url, opts?, cb): bad arguments` when the arguments are not
  `(url, cb)`, `(url, opts, cb)` or `(url, nil, cb)`;
- `aiden.fetch <url>: not an absolute http or https URL` for another scheme,
  a relative URL or no host;
- `aiden.fetch <url>: <reason>` when the URL, method, a header name or a
  header value is malformed; `<reason>` comes from the HTTP library (for
  example `invalid uri character`, `invalid HTTP method`,
  `invalid HTTP header name`, `failed to parse header value`).

Redirects are followed, up to 10 (more fails with `error`). An
`Authorization` header is not sent again after a redirect. A 307 or 308
redirect of a request with a body fails with `error` instead of resending
the body.

HTTPS certificates are checked against the operating system's trust store.
The context process's proxy variables (`ALL_PROXY`, `HTTPS_PROXY`,
`HTTP_PROXY`, `NO_PROXY`, either case) are honored. No compression is
requested and no cookies are kept between requests. Connections are kept
alive and reused across one VM's requests. There is no cap on the number of
requests in flight.

Pending callbacks are dropped when the VM is (a reload); the request itself
runs to its end, unless it streams. A failing host callback is toasted to
every window.

#### Streaming a response

With `opts.stream`, the request hands the body over as it reads it instead
of collecting it: `stream(chunk, head, cx?)` runs on the VM's thread as
hook `fetch` for each read, in order, and `cb` (or the awaitable) gets the
result after the last of them.

- `chunk` is the bytes of one read (at most 64 KiB), not cut at lines or
  characters.
- `head` is `{status, headers}`, the response's status and headers as the
  result has them; the same table every call of one request.
- The result's `body` is `""` and the 16 MiB cap does not apply.
  `timeout_ms` still bounds the whole exchange, body included: raise it for
  a long stream.
- At most 16 MiB waits for `stream` (each chunk counting 64 bytes more);
  past that the request stops reading until the calls catch up, and while
  hook `fetch` is paused.
- Return exactly `false` from `stream` to stop the request: `stream` is not
  called again, and the result has `status` 0 and `error = "stopped"`. Any
  other return value goes on.
- When the VM goes (a reload), the request stops at its next read.

A streaming request holds one of the 16 request threads until it ends.
`stream` raises `aiden.fetch: stream is not available to Companion` in Companion's
VM.

```lua
-- Server-sent events: one `data:` line per event.
local pending = ""
aiden.fetch("https://api.example.com/events", {
	headers = { Accept = "text/event-stream" },
	timeout_ms = 10 * 60 * 1000,
	stream = function(chunk, head)
		if head.status ~= 200 then
			return false
		end
		pending = pending .. chunk
		for line in pending:gmatch("([^\n]*)\n") do
			local data = line:match("^data: (.*)")
			if data then
				aiden.log.info("event", data)
			end
		end
		pending = pending:match("[^\n]*$")
	end,
}, function(r)
	if r.error then
		aiden.log.warn("stream ended", r.error)
	end
end)
```

```lua
aiden.fetch("https://api.github.com/repos/neovim/neovim/releases/latest", {
	headers = { Accept = "application/vnd.github+json" },
	timeout_ms = 10000,
}, function(r, cx)
	if r.error then
		aiden.log.warn("release check failed", r.error)
	elseif r.status == 200 then
		cx:toast("info", "Neovim " .. aiden.json.decode(r.body).tag_name)
	end
end)
```

(This sample is a window entry; in a host entry `cx` is `nil`.)

```lua
aiden.fetch("https://hooks.example.com/build", {
	method = "POST",
	headers = { ["Content-Type"] = "application/json" },
	body = aiden.json.encode({ status = "done" }),
}, function(r)
	if r.error or r.status >= 300 then
		aiden.log.warn("webhook failed", r.error or r.status)
	end
end)
```

## Related pages

- [UI Builders](ui.md) for `aiden.ui` and `aiden.parse`.
- [Files, Processes, and Storage](../guides/io.md) for patterns built on
  these members, `aiden.fetch` included.
- [Limits](limits.md) for every cap mentioned here.
