"""The kernel process: protocol setup, the request loop and side requests.

The main thread runs execute requests in order (user code expects the main
thread: signals, GUI toolkits). A reader thread routes requests: input
replies and interrupts are handled at once, completion, inspection and
variables go to a helper thread so they answer while a cell runs, and
executes queue for the main thread.
"""

import faulthandler
import os
import platform
import queue
import signal
import sys
import threading
import traceback

from aiden_kernel import complete, inspection, media, protocol, shim, variables


def _env_name():
    prefix = sys.prefix
    if prefix != getattr(sys, "base_prefix", prefix):
        return os.path.basename(prefix.rstrip(os.sep)) or None
    if os.path.isdir(os.path.join(prefix, "conda-meta")):
        if os.environ.get("CONDA_PREFIX") == prefix and os.environ.get("CONDA_DEFAULT_ENV"):
            return os.environ["CONDA_DEFAULT_ENV"]
        parent = os.path.basename(os.path.dirname(prefix.rstrip(os.sep)))
        return os.path.basename(prefix.rstrip(os.sep)) if parent == "envs" else "base"
    return None


def _info():
    version = platform.python_version()
    return {
        "version": version,
        "implementation": platform.python_implementation(),
        "executable": sys.executable,
        "env_name": _env_name(),
        "pid": os.getpid(),
        "language_info": {
            "name": "python",
            "version": version,
            "mimetype": media.TEXT_X_PYTHON,
            "file_extension": ".py",
            "pygments_lexer": "ipython3",
            "codemirror_mode": {"name": "ipython", "version": 3},
            "nbconvert_exporter": "python",
        },
    }


def _figure_formats(argv):
    formats = {"png": {"png"}, "retina": {"retina"}, "svg": {"svg"}}
    for index, arg in enumerate(argv):
        if arg == "--figure-format" and index + 1 < len(argv):
            return formats.get(argv[index + 1], {"png"})
        if arg.startswith("--figure-format="):
            return formats.get(arg.split("=", 1)[1], {"png"})
    return {"png"}


#: Seconds the kernel outlives the end of its input before it exits anyway.
_ORPHAN_GRACE = 2.0


class Kernel:
    def __init__(self, argv):
        from aiden_kernel.execute import Shell

        self.shell = Shell(_figure_formats(argv))
        self.main = queue.Queue()
        self.side = queue.Queue()

    def read(self):
        while True:
            try:
                msg = protocol.receive()
            except Exception:
                msg = None
            if msg is None:
                # Aiden is gone (quit or crashed): a running cell is
                # interrupted, and one that ignores it doesn't keep the
                # process alive past a short grace period.
                self.main.put({"type": "shutdown"})
                self.side.put(None)
                self.shell.inputs.put(None)
                self.shell.interrupt()
                deadline = threading.Timer(_ORPHAN_GRACE, os._exit, (0,))
                deadline.daemon = True
                deadline.start()
                return
            kind = msg.get("type")
            if kind == "execute":
                self.main.put(msg)
            elif kind in ("complete", "inspect", "variables"):
                self.side.put(msg)
            elif kind == "input_reply":
                self.shell.inputs.put(str(msg.get("value", "")))
            elif kind == "interrupt":
                self.shell.interrupt()
            elif kind == "shutdown":
                self.main.put(msg)
                self.shell.interrupt()
                self.shell.inputs.put(None)

    def serve_side(self):
        while True:
            msg = self.side.get()
            if msg is None:
                return
            kind = msg.get("type")
            request = msg.get("id", 0)
            code = msg.get("code", "")
            cursor = msg.get("cursor", len(code))
            try:
                if kind == "complete":
                    matches, start, end = complete.complete(code, cursor, self.shell.ns, self.shell.magics.names())
                    reply = {"type": "completions", "id": request, "matches": matches, "start": start, "end": end}
                elif kind == "inspect":
                    found, data = inspection.inspect_code(code, cursor, self.shell.ns, int(msg.get("detail", 0)))
                    reply = {"type": "inspection", "id": request, "found": found, "data": data}
                else:
                    listing = variables.listing(self.shell.ns, self.shell.hidden)
                    reply = {"type": "variables", "id": request, "variables": listing}
            except BaseException:
                protocol.diagnostics().write(traceback.format_exc())
                if kind == "complete":
                    reply = {"type": "completions", "id": request, "matches": [], "start": cursor, "end": cursor}
                elif kind == "inspect":
                    reply = {"type": "inspection", "id": request, "found": False, "data": {}}
                else:
                    reply = {"type": "variables", "id": request, "variables": []}
            protocol.send(reply)

    def next_request(self):
        # A timeout keeps the wait interruptible everywhere (Windows locks
        # ignore Ctrl+C otherwise).
        while True:
            try:
                return self.main.get(timeout=0.5)
            except queue.Empty:
                continue
            except KeyboardInterrupt:
                continue

    def abort_queued(self):
        """stop_on_error: every execute already queued replies ``aborted``."""
        kept = []
        while True:
            try:
                msg = self.main.get_nowait()
            except queue.Empty:
                break
            if msg.get("type") == "execute":
                protocol.send({"type": "done", "id": msg.get("id", 0), "status": "aborted", "count": None})
            else:
                kept.append(msg)
        for msg in kept:
            self.main.put(msg)

    def run(self):
        while True:
            try:
                msg = self.next_request()
                if msg.get("type") == "shutdown":
                    return
                status = self.shell.execute(msg)
                if status == "error" and msg.get("stop_on_error", True):
                    self.abort_queued()
            except KeyboardInterrupt:
                continue


def main(argv):
    protocol.start()
    protocol.capture_output()
    faulthandler.enable(file=protocol.diagnostics(), all_threads=True)
    shim.install()
    kernel = Kernel(argv)
    signal.signal(signal.SIGINT, kernel.shell.on_sigint)
    threading.Thread(target=kernel.read, name="aiden-requests", daemon=True).start()
    threading.Thread(target=kernel.serve_side, name="aiden-side-requests", daemon=True).start()
    protocol.send({"type": "ready", "info": _info()})
    complete.warm()
    try:
        kernel.run()
    finally:
        try:
            protocol.sync()
        except BaseException:
            pass
        protocol.close()
