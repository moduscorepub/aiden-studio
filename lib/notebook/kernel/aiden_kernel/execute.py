"""Running cells: the user namespace, history, display hook and errors."""

import ast
import asyncio
import builtins
import codeop
import getpass
import inspect
import linecache
import os
import queue
import subprocess
import sys
import types
import warnings

from aiden_kernel import autoreload, display, inspection, media, protocol, shim, tracebacks, transform

_AWAIT = getattr(ast, "PyCF_ALLOW_TOP_LEVEL_AWAIT", 0)
_CO_COROUTINE = inspect.CO_COROUTINE


class UsageError(Exception):
    """A magic was misused (shown as its message only, like IPython)."""


class SList(list):
    """``x = !cmd``: the output lines, with IPython's ``.s``, ``.n`` and ``.l``."""

    @property
    def l(self):  # noqa: E743
        return list(self)

    @property
    def s(self):
        return " ".join(self)

    @property
    def n(self):
        return "\n".join(self)

    @property
    def p(self):
        return [p for p in self if os.path.exists(p)]

    def grep(self, pattern, prune=False, field=None):
        import re

        regex = re.compile(pattern)
        keep = lambda line: bool(regex.search(line if field is None else (line.split() + [""] * (field + 1))[field]))
        return SList([line for line in self if keep(line) != prune])

    def fields(self, *indices):
        out = SList()
        for line in self:
            parts = line.split()
            if not indices:
                out.append(" ".join(parts))
            else:
                out.append(" ".join(parts[i] for i in indices if -len(parts) <= i < len(parts)))
        return out


class _Quitter:
    """``exit``/``quit``: raise SystemExit, shown without stopping the kernel."""

    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return "Use %s() to raise SystemExit; the kernel keeps running." % self.name

    def __call__(self, code=None):
        raise SystemExit(code)


class Shell:
    """The notebook's interpreter state and the execute request."""

    def __init__(self, figure_formats):
        self.module = types.ModuleType("__main__", "Automatically created module for the notebook namespace.")
        self.ns = self.module.__dict__
        self.ns["__builtins__"] = builtins
        self._kernel_main = sys.modules.get("__main__")
        sys.modules["__main__"] = self.module
        sys.argv = [""]
        self.count = 1
        self.In = [""]
        self.raw_history = [""]
        self.Out = {}
        self.dh = [os.getcwd()]
        self.ns.update(
            {
                "In": self.In,
                "Out": self.Out,
                "_ih": self.In,
                "_oh": self.Out,
                "_dh": self.dh,
                "_i": "",
                "_ii": "",
                "_iii": "",
                "_": "",
                "__": "",
                "___": "",
                "exit": _Quitter("exit"),
                "quit": _Quitter("quit"),
                "get_ipython": shim.get_ipython,
            }
        )
        self.hidden = dict(self.ns)
        self.compiler = codeop.Compile()
        self.compiler.flags |= _AWAIT
        self.loop = None
        self.executing = False
        self.allow_stdin = False
        self.inputs = queue.Queue()
        self.reloader = autoreload.Reloader()
        self._labels = {}
        self._quiet = False
        self._store = False
        self._result_count = None
        # IPython's InteractiveShell.ast_node_interactivity.
        self.interactivity = "last_expr"
        display.InlineBackend.figure_formats = set(figure_formats)

        from aiden_kernel import magics

        self.magics = magics.Magics(self)

        for name, value in (
            ("print", display.rich_print),
            ("display", display.display),
            ("update_display", display.update_display),
            ("clear_output", display.clear_output),
            ("set_next_input", display.set_next_input),
            ("DisplayHandle", display.DisplayHandle),
            ("_aiden_line_magic", self.magics.line),
            ("_aiden_cell_magic", self.magics.cell),
            ("_aiden_system", self.system),
            ("_aiden_getoutput", self.getoutput),
            ("_aiden_help", self.help),
        ):
            setattr(builtins, name, value)
        builtins.input = self.input
        getpass.getpass = self.getpass
        sys.displayhook = self.displayhook
        warnings.filterwarnings("default", category=DeprecationWarning, module="__main__")

    # Cells as files -------------------------------------------------------

    def cell_file(self, label, source, offset=0):
        """Registers ``source`` in linecache under a fresh ``<cell In[N]>``
        name; ``offset`` blank lines keep a cell magic body's line numbers."""
        base = "<cell %s>" % label
        filename = base
        serial = 1
        while filename in self._labels:
            serial += 1
            filename = "<cell %s #%d>" % (label, serial)
        self._labels[filename] = label
        source = "\n" * offset + source
        linecache.cache[filename] = (len(source), None, source.splitlines(True), filename)
        return filename, source

    def label(self, filename):
        return self._labels.get(filename)

    # Running --------------------------------------------------------------

    def on_sigint(self, signum, frame):
        """SIGINT interrupts running code and is ignored between cells."""
        if self.executing:
            raise KeyboardInterrupt

    def interrupt(self):
        """The protocol's interrupt (Windows)."""
        if self.executing:
            import _thread

            _thread.interrupt_main()

    def _loop(self):
        if self.loop is None or self.loop.is_closed():
            self.loop = asyncio.new_event_loop()
        asyncio.set_event_loop(self.loop)
        return self.loop

    def _exec(self, code):
        value = eval(code, self.ns)
        if code.co_flags & _CO_COROUTINE:
            loop = self._loop()
            task = loop.create_task(value)
            try:
                value = loop.run_until_complete(task)
            except BaseException:
                if not task.done():
                    task.cancel()
                    try:
                        loop.run_until_complete(task)
                    except BaseException:
                        pass
                raise
        return value

    def parse(self, source, filename):
        return compile(source, filename, "exec", ast.PyCF_ONLY_AST | _AWAIT, dont_inherit=True)

    def run_ast(self, tree, filename, last="display"):
        """Runs a parsed cell. ``last``: ``display`` per the interactivity
        setting (``last_expr`` by default), ``return`` the last expression's
        value, or ``none``."""
        body = list(tree.body)
        mode = self.interactivity if last == "display" else last
        if mode == "last_expr_or_assign" and body:
            node = body[-1]
            target = None
            if isinstance(node, ast.Assign) and len(node.targets) == 1:
                target = node.targets[0]
            elif isinstance(node, (ast.AugAssign, ast.AnnAssign)) and getattr(node, "value", None) is not None:
                target = node.target
            if isinstance(target, ast.Name):
                expr = ast.Expr(ast.Name(target.id, ast.Load()))
                ast.copy_location(expr, node)
                ast.copy_location(expr.value, node)
                body.append(expr)
            mode = "last_expr"
        if mode == "all":
            for node in body:
                if isinstance(node, ast.Expr):
                    self._exec(self.compiler(ast.Interactive([node]), filename, "single"))
                else:
                    self._exec(self.compiler(ast.Module([node], type_ignores=[]), filename, "exec"))
            return None
        tail = None
        if mode in ("last_expr", "return") and body and isinstance(body[-1], ast.Expr):
            tail = body.pop()
        elif mode == "last" and body:
            tail = body.pop()
        if body:
            self._exec(self.compiler(ast.Module(body, type_ignores=[]), filename, "exec"))
        if tail is None:
            return None
        if mode == "return":
            return self._exec(self.compiler(ast.Expression(tail.value), filename, "eval"))
        return self._exec(self.compiler(ast.Interactive([tail]), filename, "single"))

    def run_source(self, source, last="display", offset=0):
        """Transforms, registers and runs nested IPython source (cell magic
        bodies, ``%run`` notebooks) in the user namespace."""
        code = transform.transform_lines(source)
        filename, code = self.cell_file("In[%d]" % self.count, code, offset)
        tree = self.parse(code, filename)
        quiet = self._quiet
        if last == "display":
            self._quiet = transform.last_line_quiet(code)
        try:
            return self.run_ast(tree, filename, last)
        finally:
            self._quiet = quiet

    def displayhook(self, value):
        """``sys.displayhook``: an ``execute_result`` plus ``_``, ``_N``, ``Out``."""
        if value is None or self._quiet:
            return
        count = self._result_count
        if self._store and count is not None:
            self.ns["___"] = self.ns.get("__", "")
            self.ns["__"] = self.ns.get("_", "")
            self.ns["_"] = value
            self.ns["_%d" % count] = value
            self.Out[count] = value
        data, metadata = display.format(value)
        if not data:
            return
        if display.capture is not None:
            display.capture.append({"data": data, "metadata": metadata, "transient": {}})
            return
        display.flush_streams()
        protocol.send({"type": "result", "id": protocol.parent, "count": count, "data": media.normalize(data), "metadata": metadata})

    def send_error(self, ename, evalue, entries):
        display.flush_streams()
        protocol.send({"type": "error", "id": protocol.parent, "ename": ename, "evalue": evalue, "traceback": entries})

    def show_exception(self, value):
        if isinstance(value, UsageError):
            self.send_error(*tracebacks.format_usage(str(value)))
        elif isinstance(value, SystemExit):
            self.send_error(*tracebacks.format_exit(value))
            sys.stderr.write("UserWarning: To exit: use 'exit', 'quit', or Ctrl-D.\n")
        else:
            self.send_error(*tracebacks.format(value, self.label))

    def execute(self, msg):
        """Runs an execute request; returns ``ok`` or ``error``."""
        request = msg.get("id", 0)
        code = msg.get("code", "")
        silent = bool(msg.get("silent", False))
        store = bool(msg.get("store_history", True)) and not silent
        count = self.count
        display.flush_streams()
        protocol.parent = request
        protocol.send({"type": "started", "id": request, "count": count})
        self.allow_stdin = bool(msg.get("allow_stdin", True))
        self._store = store
        self._result_count = count
        status = "ok"
        self.executing = True
        try:
            try:
                self.reloader.check()
                source = transform.transform_cell(code, self.magics.automagic(), self._shadowed)
                if store:
                    stored = source.rstrip("\n")
                    self.In.append(stored)
                    self.raw_history.append(code.rstrip("\n"))
                    self.ns["_iii"] = self.ns.get("_ii", "")
                    self.ns["_ii"] = self.ns.get("_i", "")
                    self.ns["_i"] = stored
                    self.ns["_i%d" % count] = stored
                filename, source = self.cell_file("In[%d]" % count, source)
                tree = self.parse(source, filename)
                self._quiet = silent or transform.last_line_quiet(source)
                self.run_ast(tree, filename, "none" if silent else "display")
            except BaseException as error:
                status = "error"
                self.executing = False
                if not silent:
                    self.show_exception(error)
            finally:
                self.executing = False
                self._quiet = False
            self._post_execute()
        except KeyboardInterrupt:
            # An interrupt landing after the cell finished.
            pass
        finally:
            self.executing = False
            if store:
                self.count += 1
            protocol.sync()
            protocol.send({"type": "done", "id": request, "status": status, "count": count if store else None})
        return status

    def _post_execute(self):
        backend = sys.modules.get("aiden_kernel.mpl_backend")
        if backend is not None:
            try:
                backend.flush_figures()
            except Exception as error:
                self.show_exception(error)
        self.reloader.record()

    def _shadowed(self, name):
        return name in self.ns or hasattr(builtins, name)

    # Shell commands -------------------------------------------------------

    def var_expand(self, text):
        """IPython's ``$name`` / ``{expr}`` expansion; unchanged on failure."""
        import re

        if "$" not in text and "{" not in text:
            return text
        try:
            out = []
            index = 0
            pattern = re.compile(r"\$\$|\$([A-Za-z_][\w.]*)|\{([^{}]+)\}|\{\{|\}\}")
            for match in pattern.finditer(text):
                out.append(text[index:match.start()])
                token = match.group(0)
                if token == "$$":
                    out.append("$")
                elif token == "{{":
                    out.append("{")
                elif token == "}}":
                    out.append("}")
                elif match.group(1) is not None:
                    name = match.group(1)
                    value = inspection.resolve(name, self.ns)
                    if inspection.missing(value):
                        out.append(token)
                    else:
                        out.append(str(value))
                else:
                    out.append(str(eval(match.group(2), self.ns)))
                index = match.end()
            out.append(text[index:])
            return "".join(out)
        except Exception:
            return text

    def system(self, command, expand=True):
        """``!cmd``: runs through the shell, output streamed into the cell."""
        if expand:
            command = self.var_expand(command)
        display.flush_streams()
        protocol.flush_c_stdio()
        process = subprocess.Popen(command, shell=True, stdin=subprocess.DEVNULL)
        try:
            code = process.wait()
        except BaseException:
            try:
                process.wait(1)
            except BaseException:
                process.kill()
                process.wait()
            raise
        finally:
            # wait() reaps the child, not the threads reading its stdout/stderr.
            protocol.sync()
        self.ns["_exit_code"] = code

    def getoutput(self, command):
        """``x = !cmd``: the command's output lines."""
        command = self.var_expand(command)
        result = subprocess.run(command, shell=True, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.ns["_exit_code"] = result.returncode
        return SList(result.stdout.decode("utf-8", "replace").splitlines())

    # Help -----------------------------------------------------------------

    def help(self, name, detail):
        """``obj?`` / ``obj??``."""
        if name.startswith("%"):
            text = self.magics.help(name)
            if text is None:
                print("Object `%s` not found." % name)
                return
        else:
            obj = inspection.resolve(name, self.ns)
            if inspection.missing(obj):
                print("Object `%s` not found." % name)
                return
            text = inspection.info(obj, name, detail)
        display.publish({media.TEXT_PLAIN: text})

    # Input ----------------------------------------------------------------

    def _request_input(self, prompt, password):
        if not self.allow_stdin:
            raise EOFError("input was called, but this frontend does not support input requests.")
        display.flush_streams()
        while True:
            try:
                self.inputs.get_nowait()
            except queue.Empty:
                break
        protocol.send({"type": "input", "id": protocol.parent, "prompt": prompt, "password": password})
        while True:
            try:
                value = self.inputs.get(timeout=0.1)
                break
            except queue.Empty:
                continue
        if value is None:
            raise EOFError("the kernel is shutting down")
        return value

    def input(self, prompt=""):
        """``input()`` answered by the notebook."""
        return self._request_input(str(prompt), False)

    def getpass(self, prompt="Password: ", stream=None):
        """``getpass.getpass()`` answered by the notebook (hidden entry)."""
        return self._request_input(str(prompt), True)

    # Reset ----------------------------------------------------------------

    def reset(self):
        """``%reset``: forgets user names and output history."""
        for name in list(self.ns):
            if name not in self.hidden or self.ns[name] is not self.hidden[name]:
                del self.ns[name]
        self.ns.update(self.hidden)
        self.ns["__builtins__"] = builtins
        self.Out.clear()
        for key in ("_", "__", "___"):
            self.ns[key] = ""
