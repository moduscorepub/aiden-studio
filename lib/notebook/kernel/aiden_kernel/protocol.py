"""The wire protocol and the process's standard streams.

Aiden writes requests to the kernel's original stdin and reads events from
its original stdout, one JSON object per line. At start the kernel keeps
private duplicates of those descriptors for the protocol, points fd 0 at
the null device and fds 1 and 2 at pipes it drains on threads, so output
from C extensions and subprocesses lands in the running cell like Python's
own ``print``.

Requests (Aiden → kernel), each with ``type``:

- ``execute`` ``{id, code, silent, store_history, allow_stdin, stop_on_error}``
- ``complete`` ``{id, code, cursor}`` and ``inspect`` ``{id, code, cursor,
  detail}`` (cursor in code points)
- ``variables`` ``{id}``
- ``input_reply`` ``{value}``
- ``interrupt`` (Windows; Unix sends SIGINT to the process group)
- ``shutdown``

Events (kernel → Aiden), each with ``type``:

- ``ready`` ``{info}``
- ``started`` ``{id, count}``
- ``stream`` ``{id, name, text}``
- ``display`` ``{id, data, metadata, display_id}``
- ``result`` ``{id, count, data, metadata}``
- ``error`` ``{id, ename, evalue, traceback}``
- ``clear`` ``{id, wait}``
- ``update`` ``{display_id, data, metadata}``
- ``input`` ``{id, prompt, password}``
- ``set_input`` ``{id, text, replace}`` (``set_next_input``, ``%load``: the
  text becomes the running cell's source when ``replace``, else a new cell
  below it; Jupyter's ``set_next_input`` payload)
- ``done`` ``{id, status, count}`` (status ``ok``, ``error`` or ``aborted``)
- ``completions`` ``{id, matches: [{text, kind, signature}], start, end}``
- ``inspection`` ``{id, found, data}``
- ``variables`` ``{id, variables: [{name, kind, size, summary}]}``
"""

import codecs
import io
import json
import math
import os
import queue
import sys
import threading
import time

# The execute request whose output is being produced: streams, displays and
# input requests are attributed to it. Background threads printing between
# cells keep the last one.
parent = 0

# The kernel's ``sys.stdout`` and ``sys.stderr`` (``OutStream``s) and the fd
# drains feeding them, set by ``capture_output``.
stdout = None
stderr = None
_captures = ()

_outbox = queue.SimpleQueue()
_writer = None
_inbox = None
_diagnostics = None

# Written to fds 1 and 2 to learn when everything before it has been read.
_SENTINEL = b"\x1b]aiden-sync\x07"


def start():
    """Takes over the standard descriptors (see the module doc)."""
    global _writer, _inbox, _diagnostics
    _inbox = os.fdopen(os.dup(0), "rb")
    out = os.dup(1)
    _diagnostics = os.fdopen(os.dup(2), "w", encoding="utf-8", errors="replace", buffering=1)
    null = os.open(os.devnull, os.O_RDONLY)
    os.dup2(null, 0)
    os.close(null)
    _writer = threading.Thread(target=_write_loop, args=(out,), name="aiden-protocol-writer", daemon=True)
    _writer.start()


def diagnostics():
    """The kernel's own stderr (Aiden keeps its tail for crash reports)."""
    return _diagnostics


def send(msg):
    """Queues one event for the writer thread.

    Encoding happens here so errors surface in the caller; writing happens on
    the writer thread so a KeyboardInterrupt in the main thread never cuts a
    message in half.
    """
    try:
        text = json.dumps(msg, ensure_ascii=False, separators=(",", ":"), allow_nan=False, default=_fallback)
    except ValueError:
        text = json.dumps(_finite(msg), ensure_ascii=False, separators=(",", ":"), default=_fallback)
    _outbox.put(text.encode("utf-8", "replace") + b"\n")


def close():
    """Writes every queued event, then stops the writer."""
    _outbox.put(None)
    if _writer is not None:
        _writer.join(5)


def receive():
    """The next request, or None at end of input."""
    while True:
        line = _inbox.readline()
        if not line:
            return None
        line = line.strip()
        if not line:
            continue
        try:
            return json.loads(line.decode("utf-8", "replace"))
        except ValueError as error:
            _diagnostics.write("aiden_kernel: bad request: %s\n" % error)


def _write_loop(fd):
    while True:
        data = _outbox.get()
        if data is None:
            return
        view = memoryview(data)
        try:
            while view:
                view = view[os.write(fd, view):]
        except OSError:
            # Aiden is gone: nothing reads the events any more.
            os._exit(0)


def _fallback(value):
    if isinstance(value, (bytes, bytearray)):
        return bytes(value).decode("utf-8", "replace")
    if isinstance(value, (set, frozenset, tuple)):
        return list(value)
    return str(value)


def _finite(value):
    if isinstance(value, float) and not math.isfinite(value):
        return None
    if isinstance(value, dict):
        return {str(k): _finite(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_finite(v) for v in value]
    return value


class _Flusher:
    """Flushes streams a short while after they were written to."""

    DELAY = 0.05

    def __init__(self):
        self._cond = threading.Condition()
        self._due = {}
        self._thread = None

    def schedule(self, stream):
        with self._cond:
            if stream in self._due:
                return
            self._due[stream] = time.monotonic() + self.DELAY
            if self._thread is None:
                self._thread = threading.Thread(target=self._run, name="aiden-stream-flusher", daemon=True)
                self._thread.start()
            self._cond.notify()

    def cancel(self, stream):
        with self._cond:
            self._due.pop(stream, None)

    def _run(self):
        while True:
            with self._cond:
                while not self._due:
                    self._cond.wait()
                now = time.monotonic()
                ready = [s for s, due in self._due.items() if due <= now]
                if not ready:
                    self._cond.wait(min(self._due.values()) - now)
                    continue
                for stream in ready:
                    del self._due[stream]
            for stream in ready:
                stream.flush()


_flusher = _Flusher()


class _Bytes(io.RawIOBase):
    """``sys.stdout.buffer``: bytes decoded as UTF-8 into the text stream."""

    def __init__(self, stream):
        super().__init__()
        self._stream = stream
        self._decoder = codecs.getincrementaldecoder("utf-8")("replace")

    def writable(self):
        return True

    def write(self, data):
        self._stream.write(self._decoder.decode(bytes(data)))
        return len(data)

    def flush(self):
        self._stream.flush()


class OutStream(io.TextIOBase):
    """``sys.stdout`` / ``sys.stderr``: text batched into ``stream`` events.

    A write flushes at once when it completes a line and nothing was sent in
    the last 50 ms, or when the buffer grows large; otherwise a timer flushes
    it 50 ms later. Displays and input requests flush first so order holds.
    """

    MAX = 65536

    def __init__(self, name, fd):
        super().__init__()
        self.name = name
        self._fd = fd
        self._lock = threading.RLock()
        self._buf = []
        self._size = 0
        self._last = 0.0
        self.capture = None
        self.buffer = _Bytes(self)

    @property
    def encoding(self):
        return "utf-8"

    @property
    def errors(self):
        return "replace"

    def isatty(self):
        return False

    def fileno(self):
        return self._fd

    def readable(self):
        return False

    def writable(self):
        return True

    def seekable(self):
        return False

    def close(self):
        self.flush()

    @property
    def closed(self):
        return False

    def write(self, text):
        if not isinstance(text, str):
            raise TypeError("write() argument must be str, not %s" % type(text).__name__)
        if not text:
            return 0
        with self._lock:
            if self.capture is not None:
                self.capture.append(text)
                return len(text)
            self._buf.append(text)
            self._size += len(text)
            now = time.monotonic()
            if self._size >= self.MAX or ("\n" in text and now - self._last >= _Flusher.DELAY):
                self._flush_locked()
                return len(text)
        _flusher.schedule(self)
        return len(text)

    def writelines(self, lines):
        for line in lines:
            self.write(line)

    def flush(self):
        with self._lock:
            self._flush_locked()

    def _flush_locked(self):
        _flusher.cancel(self)
        if not self._buf:
            return
        text = "".join(self._buf)
        self._buf = []
        self._size = 0
        self._last = time.monotonic()
        send({"type": "stream", "id": parent, "name": self.name, "text": text})


class FdCapture:
    """Drains a pipe installed on fd 1 or 2 into an ``OutStream``."""

    def __init__(self, fd, stream):
        read, write = os.pipe()
        os.dup2(write, fd)
        os.close(write)
        self._fd = fd
        self._read = read
        self._stream = stream
        self._cond = threading.Condition()
        self._sent = 0
        self._seen = 0
        thread = threading.Thread(target=self._run, name="aiden-fd-%d" % fd, daemon=True)
        thread.start()

    def _run(self):
        decoder = codecs.getincrementaldecoder("utf-8")("replace")
        pending = b""
        while True:
            try:
                chunk = os.read(self._read, 65536)
            except InterruptedError:
                continue
            except OSError:
                return
            if not chunk:
                return
            data = pending + chunk
            pending = b""
            hits = data.count(_SENTINEL)
            if hits:
                data = data.replace(_SENTINEL, b"")
            for size in range(len(_SENTINEL) - 1, 0, -1):
                if data.endswith(_SENTINEL[:size]):
                    pending = data[-size:]
                    data = data[:-size]
                    break
            text = decoder.decode(data)
            if text:
                self._stream.write(text)
            if hits:
                with self._cond:
                    self._seen += hits
                    self._cond.notify_all()

    def sync(self, timeout=0.5):
        """Waits until everything written to the fd so far reached the stream."""
        with self._cond:
            self._sent += 1
            target = self._sent
        try:
            os.write(self._fd, _SENTINEL)
        except OSError:
            return
        deadline = time.monotonic() + timeout
        with self._cond:
            while self._seen < target:
                left = deadline - time.monotonic()
                if left <= 0:
                    return
                self._cond.wait(left)


def capture_output():
    """Installs ``sys.stdout``/``sys.stderr`` streams and drains fds 1 and 2
    into them."""
    global stdout, stderr, _captures
    stdout = OutStream("stdout", 1)
    stderr = OutStream("stderr", 2)
    _captures = (FdCapture(1, stdout), FdCapture(2, stderr))
    sys.stdout = stdout
    sys.stderr = stderr


def sync():
    """Delivers everything written so far, at every level: C stdio buffers,
    fds 1 and 2, then the Python streams."""
    flush_c_stdio()
    for capture in _captures:
        capture.sync()
    for stream in (stdout, stderr):
        if stream is not None:
            stream.flush()


def flush_c_stdio():
    """``fflush(NULL)``: pushes C stdio buffers into the fd pipes."""
    global _libc
    if _libc is False:
        return
    if _libc is None:
        try:
            import ctypes

            if os.name == "nt":
                _libc = ctypes.CDLL("msvcrt")
            else:
                _libc = ctypes.CDLL(None)
            _libc.fflush.argtypes = [ctypes.c_void_p]
        except Exception:
            _libc = False
            return
    try:
        _libc.fflush(None)
    except Exception:
        pass


_libc = None
