"""IPython's line (``%name``) and cell (``%%name``) magics.

Each magic is a ``line_<name>`` / ``cell_<name>`` method whose docstring is
its ``%name?`` help. Line arguments get ``$name``/``{expr}`` expansion
except for the timing magics, which take Python source.
"""

import builtins
import importlib
import io
import json
import math
import os
import re
import shlex
import shutil
import subprocess
import sys
import time as _time
import timeit as _timeit
import tokenize

from aiden_kernel import complete, display, inspection, protocol, shim, transform
from aiden_kernel.execute import UsageError

_NO_EXPAND = frozenset(("time", "timeit", "config"))

if os.name == "nt":
    _ALIASES = {
        "ls": "dir /on",
        "ddir": "dir /ad /on",
        "ldir": "dir /ad /on",
        "mkdir": "mkdir",
        "rmdir": "rmdir",
        "ren": "ren",
        "copy": "copy",
        "echo": "echo",
        "cls": "cls",
    }
else:
    _ALIASES = {
        "cat": "cat",
        "cp": "cp",
        "ls": "ls -F",
        "ll": "ls -F -l",
        "lf": "ls -F -l | grep ^-",
        "lk": "ls -F -l | grep ^l",
        "ldir": "ls -F -l | grep /$",
        "lx": "ls -F -l | grep ^-..x",
        "mkdir": "mkdir",
        "mv": "mv",
        "rm": "rm",
        "rmdir": "rmdir",
        "clear": "clear",
        "less": "less",
        "man": "man",
    }

_SENSITIVE = ("KEY", "TOKEN", "SECRET", "PASS", "SIGNATURE")


def _split(line):
    return shlex.split(line, posix=os.name != "nt")


def format_time(timespan, precision=3):
    """IPython's ``_format_time``: ``1.23 ms``, ``2min 3s``."""
    if timespan >= 60.0:
        parts = [("d", 60 * 60 * 24), ("h", 60 * 60), ("min", 60), ("s", 1)]
        out = []
        leftover = timespan
        for suffix, length in parts:
            value = int(leftover / length)
            if value > 0:
                leftover = leftover % length
                out.append("%s%s" % (value, suffix))
            if leftover < 1:
                break
        return " ".join(out)
    units = ["s", "ms", "\xb5s", "ns"]
    scaling = [1, 1e3, 1e6, 1e9]
    if timespan > 0.0:
        order = min(-int(math.floor(math.log10(timespan)) // 3), 3)
    else:
        order = 3
    return "%.*g %s" % (precision, timespan * scaling[order], units[order])


class TimeitResult:
    """What ``%timeit -o`` returns."""

    def __init__(self, loops, repeat, best, worst, all_runs, compile_time, precision):
        self.loops = loops
        self.repeat = repeat
        self.best = best
        self.worst = worst
        self.all_runs = all_runs
        self.compile_time = compile_time
        self._precision = precision
        self.timings = [dt / self.loops for dt in all_runs]

    @property
    def average(self):
        return math.fsum(self.timings) / len(self.timings)

    @property
    def stdev(self):
        mean = self.average
        return (math.fsum([(x - mean) ** 2 for x in self.timings]) / len(self.timings)) ** 0.5

    def __str__(self):
        return "{mean} \xb1 {std} per loop (mean \xb1 std. dev. of {runs} run{run_plural}, {loops:,} loop{loop_plural} each)".format(
            runs=self.repeat,
            loops=self.loops,
            loop_plural="" if self.loops == 1 else "s",
            run_plural="" if self.repeat == 1 else "s",
            mean=format_time(self.average, self._precision),
            std=format_time(self.stdev, self._precision),
        )

    def _repr_pretty_(self, p, cycle):
        p.text("<TimeitResult : " + str(self) + ">")


class RichOutput:
    """One display captured by ``%%capture``."""

    def __init__(self, data=None, metadata=None, transient=None):
        self.data = data or {}
        self.metadata = metadata or {}
        self.transient = transient or {}

    def display(self):
        display.publish(self.data, self.metadata, self.transient)

    def _repr_mimebundle_(self, include=None, exclude=None):
        return self.data, self.metadata


class CapturedIO:
    """What ``%%capture var`` stores: ``stdout``, ``stderr``, ``outputs``;
    calling it (or ``show()``) replays them."""

    def __init__(self, stdout, stderr, outputs):
        self._stdout = stdout
        self._stderr = stderr
        self._outputs = outputs

    def __str__(self):
        return self._stdout

    @property
    def stdout(self):
        return self._stdout

    @property
    def stderr(self):
        return self._stderr

    @property
    def outputs(self):
        return [RichOutput(**o) for o in self._outputs]

    def show(self):
        sys.stdout.write(self._stdout)
        sys.stderr.write(self._stderr)
        for output in self.outputs:
            output.display()

    __call__ = show


class Magics:
    """The magics bound to a shell."""

    def __init__(self, shell):
        self.shell = shell
        self._line = {}
        self._cell = {}
        for attr in dir(self):
            if attr.startswith("line_"):
                self._line[attr[5:]] = getattr(self, attr)
            elif attr.startswith("cell_"):
                self._cell[attr[5:]] = getattr(self, attr)
        for alias in _ALIASES:
            self._line.setdefault(alias, self._alias(alias))

    def _alias(self, name):
        command = _ALIASES[name]

        def run(line):
            self.shell.system(command + (" " + line if line else ""))

        run.__doc__ = "Alias for `%s`." % command
        return run

    def automagic(self):
        """The line magics a bare one-line cell may call."""
        return self._line

    def names(self):
        """``(line magic names, cell magic names)``."""
        return set(self._line), set(self._cell)

    def line(self, name, line):
        """Runs ``%name line``."""
        func = self._line.get(name)
        if func is None:
            if name in self._cell:
                raise UsageError(
                    "Line magic function `%%%s` not found (But cell magic `%%%%%s` exists, did you mean that instead?)." % (name, name)
                )
            raise UsageError("Line magic function `%%%s` not found." % name)
        if name not in _NO_EXPAND:
            line = self.shell.var_expand(line)
        return func(line)

    def cell(self, name, line, body):
        """Runs ``%%name line`` over ``body``."""
        func = self._cell.get(name)
        if func is None:
            raise UsageError("Cell magic `%%%%%s` not found." % name)
        if name not in _NO_EXPAND:
            line = self.shell.var_expand(line)
        return func(line, body)

    def help(self, name):
        """``%name?``: the magic's docstring, or None."""
        cell = name.startswith("%%")
        key = name.lstrip("%")
        func = (self._cell if cell else self._line).get(key) or self._line.get(key) or self._cell.get(key)
        if func is None:
            return None
        return inspection.format_fields([("Docstring", (func.__doc__ or "<no docstring>").strip()), ("Type", "Magic function")])

    # Directories and environment -------------------------------------------

    def line_cd(self, line):
        """Changes the working directory: ``%cd dir``, ``%cd`` (home), ``%cd -``
        (previous), ``%cd -N`` (``_dh[N]``), ``-q`` quiet."""
        args = line.strip()
        quiet = False
        if args.startswith("-q"):
            quiet = True
            args = args[2:].strip()
        if args == "-":
            if len(self.shell.dh) < 2:
                raise UsageError("cd -: no previous directory")
            target = self.shell.dh[-2]
        elif re.fullmatch(r"-\d+", args):
            index = int(args[1:])
            if index >= len(self.shell.dh):
                raise UsageError("cd -%d: directory history has %d entries" % (index, len(self.shell.dh)))
            target = self.shell.dh[index]
        elif not args:
            target = os.path.expanduser("~")
        else:
            try:
                parts = _split(args)
            except ValueError:
                parts = [args]
            target = os.path.expanduser(parts[0] if len(parts) == 1 else args)
        try:
            os.chdir(target)
        except OSError as error:
            print(error)
            return
        self.shell.dh.append(os.getcwd())
        if not quiet:
            print(os.getcwd())

    def line_pwd(self, line):
        """The working directory."""
        return os.getcwd()

    def line_env(self, line):
        """``%env`` lists the environment, ``%env VAR`` reads one,
        ``%env VAR=value`` or ``%env VAR value`` sets one."""
        line = line.strip()
        if not line:
            return {
                k: ("<hidden>" if any(word in k.upper() for word in _SENSITIVE) else v)
                for k, v in os.environ.items()
            }
        if "=" in line.split(" ", 1)[0] or ("=" in line and " " not in line):
            name, value = line.split("=", 1)
        elif " " in line:
            name, value = line.split(None, 1)
        else:
            try:
                return os.environ[line]
            except KeyError:
                raise UsageError("Environment does not have key: %s" % line) from None
        name = name.strip()
        os.environ[name] = value
        print("env: %s=%s" % (name, value))
        return None

    def line_set_env(self, line):
        """Sets an environment variable: ``%set_env VAR value``."""
        parts = line.strip().split(None, 1) if "=" not in line else line.strip().split("=", 1)
        if len(parts) != 2:
            raise UsageError("usage is 'set_env var=value' or 'set_env var value'")
        os.environ[parts[0].strip()] = parts[1]
        print("env: %s=%s" % (parts[0].strip(), parts[1]))

    # Timing ---------------------------------------------------------------

    def _times(self):
        try:
            import resource

            usage = resource.getrusage(resource.RUSAGE_SELF)
            return usage.ru_utime, usage.ru_stime
        except ImportError:
            times = os.times()
            return times[0], times[1]

    def _report(self, start, end, wall):
        user = end[0] - start[0]
        system = end[1] - start[1]
        if os.name == "nt":
            print("CPU times: total: %s" % format_time(user + system))
        else:
            print("CPU times: user %s, sys: %s, total: %s" % (format_time(user), format_time(system), format_time(user + system)))
        print("Wall time: %s" % format_time(wall))

    def line_time(self, line):
        """Times one statement or expression: ``%time expr`` (returns its value)."""
        shell = self.shell
        code = transform.transform_lines(line)
        filename, code = shell.cell_file("In[%d]" % shell.count, code)
        tree = shell.parse(code, filename)
        start = self._times()
        wall = _time.perf_counter()
        value = shell.run_ast(tree, filename, "return")
        wall = _time.perf_counter() - wall
        self._report(start, self._times(), wall)
        return value

    def cell_time(self, line, body):
        """Times the cell: ``%%time`` (returns the last expression's value)."""
        start = self._times()
        wall = _time.perf_counter()
        if line.strip():
            self.shell.run_source(line, "none")
        value = self.shell.run_source(body, "return", offset=1)
        wall = _time.perf_counter() - wall
        self._report(start, self._times(), wall)
        return value

    def _timeit_options(self, line):
        options = {"n": 0, "r": 7, "p": 3, "q": False, "o": False}
        rest = line
        pattern = re.compile(r"^\s*-(?:([nrp])\s*(\d+)|([qotc]))(?=\s|$)")
        while True:
            match = pattern.match(rest)
            if not match:
                break
            if match.group(1):
                options[match.group(1)] = int(match.group(2))
            elif match.group(3) in ("q", "o"):
                options[match.group(3)] = True
            rest = rest[match.end():]
        return options, rest.strip()

    def _timeit(self, line, body):
        options, rest = self._timeit_options(line)
        if body is None:
            stmt, setup = rest, "pass"
        else:
            stmt, setup = body, rest or "pass"
        stmt = transform.transform_lines(stmt).strip("\n") or "pass"
        setup = transform.transform_lines(setup).strip("\n") or "pass"
        started = _time.perf_counter()
        timer = _timeit.Timer(stmt, setup, timer=_time.perf_counter, globals=self.shell.ns)
        compile_time = _time.perf_counter() - started
        number = options["n"]
        if number <= 0:
            for index in range(10):
                number = 10 ** index
                if timer.timeit(number) >= 0.2:
                    break
        repeat = max(1, options["r"])
        runs = timer.repeat(repeat, number)
        best = min(runs) / number
        worst = max(runs) / number
        result = TimeitResult(number, repeat, best, worst, runs, compile_time, options["p"])
        if not options["q"]:
            if worst > 4 * best and best > 0 and worst > 1e-6:
                print(
                    "The slowest run took %0.2f times longer than the fastest. This could mean that an intermediate result is being cached."
                    % (worst / best)
                )
            print(result)
            if compile_time > 2.0:
                print("Compiler time: %.2f s" % compile_time)
        if options["o"]:
            return result
        return None

    def line_timeit(self, line):
        """Times a statement over many loops: ``%timeit [-n N] [-r R] [-p P] [-q] [-o] stmt``."""
        return self._timeit(line, None)

    def cell_timeit(self, line, body):
        """Times the cell over many loops; the magic's line is setup code."""
        return self._timeit(line, body)

    # Packages -------------------------------------------------------------

    def _note(self):
        print("Note: you may need to restart the kernel to use updated packages.")

    def _quote(self, path):
        if os.name == "nt":
            return subprocess.list2cmdline([path])
        return shlex.quote(path)

    def line_pip(self, line):
        """Runs pip for this kernel's interpreter: ``%pip install pkg``."""
        self.shell.system("%s -m pip %s" % (self._quote(sys.executable), line), expand=False)
        self._note()

    def line_conda(self, line):
        """Runs conda against this kernel's environment: ``%conda install pkg``."""
        conda = os.environ.get("CONDA_EXE") or shutil.which("conda") or shutil.which("mamba") or shutil.which("micromamba")
        if not conda:
            raise UsageError("Couldn't find a conda executable (conda, mamba or micromamba) on PATH or in $CONDA_EXE.")
        args = _split(line)
        command = args[0] if args else ""
        extra = []
        if command in ("install", "list", "remove", "uninstall", "update", "upgrade"):
            if not {"-p", "--prefix", "-n", "--name"} & set(args):
                extra += ["--prefix", sys.prefix]
        if command in ("install", "remove", "uninstall", "update", "upgrade"):
            if not {"-y", "--yes"} & set(args):
                extra.append("--yes")
        rest = line.strip()[len(command):]
        quoted = " ".join(self._quote(a) for a in extra)
        self.shell.system("%s %s %s%s" % (self._quote(conda), command, quoted, rest), expand=False)
        self._note()

    # Namespace ------------------------------------------------------------

    def _user_names(self):
        ns = self.shell.ns
        hidden = self.shell.hidden
        return sorted(
            name for name in ns if not name.startswith("_") and not (name in hidden and hidden[name] is ns[name])
        )

    def line_who_ls(self, line):
        """The user's variable names (optionally only of the given types)."""
        types = set(line.split())
        names = self._user_names()
        if types:
            names = [n for n in names if type(self.shell.ns[n]).__name__ in types]
        return names

    def line_who(self, line):
        """Lists the user's variables (optionally only of the given types)."""
        names = self.line_who_ls(line)
        if not names:
            if line.split():
                print("No variables match your requested type.")
            else:
                print("Interactive namespace is empty.")
            return
        print("\t".join(names))

    def line_whos(self, line):
        """Tabulates the user's variables with type and value."""
        names = self.line_who_ls(line)
        if not names:
            if line.split():
                print("No variables match your requested type.")
            else:
                print("Interactive namespace is empty.")
            return
        ns = self.shell.ns
        kinds = [type(ns[n]).__name__ for n in names]
        name_width = max(max(map(len, names)), len("Variable")) + 3
        type_width = max(max(map(len, kinds)), len("Type")) + 3
        print("Variable".ljust(name_width) + "Type".ljust(type_width) + "Data/Info")
        print("-" * (name_width + type_width + len("Data/Info") + 1))
        for name, kind in zip(names, kinds):
            value = ns[name]
            try:
                shape = getattr(value, "shape", None) if type(value).__name__ == "ndarray" else None
                if shape is not None:
                    text = "%s: %s elems, type `%s`, %s bytes" % ("x".join(map(str, shape)), value.size, value.dtype, value.nbytes)
                else:
                    text = str(value).replace(os.linesep, "").replace("\n", "")
                    if len(text) >= 50:
                        text = text[:25] + "<...>" + text[-25:]
            except Exception as error:
                text = "<%s>" % error
            print(name.ljust(name_width) + kind.ljust(type_width) + text)

    def line_reset(self, line):
        """Forgets every user variable: ``%reset [-f] [in|out|dhist]``."""
        args = line.split()
        force = "-f" in args
        targets = [a for a in args if not a.startswith("-")]
        if not force:
            answer = self.shell.input("Once deleted, variables cannot be recovered. Proceed (y/[n])? ")
            if answer.strip().lower() not in ("y", "yes"):
                print("Nothing done.")
                return
        if not targets:
            self.shell.reset()
            return
        for target in targets:
            if target == "out":
                self.shell.Out.clear()
                for key in ("_", "__", "___"):
                    self.shell.ns[key] = ""
                for name in [n for n in self.shell.ns if re.fullmatch(r"_\d+", n)]:
                    del self.shell.ns[name]
            elif target == "in":
                del self.shell.In[1:]
                del self.shell.raw_history[1:]
                for name in [n for n in self.shell.ns if re.fullmatch(r"_i\d*|_i{2,3}", n)]:
                    self.shell.ns[name] = ""
            elif target == "dhist":
                del self.shell.dh[:-1]
            else:
                raise UsageError("Unknown %%reset target: %s" % target)

    # Running and loading files ----------------------------------------------

    def _read(self, path):
        with tokenize.open(path) as f:
            return f.read()

    def line_run(self, line):
        """Runs a script, module (``-m``) or notebook as ``__main__``; its
        globals land in the namespace. ``-i`` runs in the namespace itself,
        ``-n`` leaves ``__name__`` alone, ``-e`` ignores ``SystemExit``."""
        args = _split(line)
        interactive = False
        main = True
        ignore_exit = False
        module = None
        while args and args[0].startswith("-"):
            option = args.pop(0)
            if option == "-i":
                interactive = True
            elif option == "-n":
                main = False
            elif option == "-e":
                ignore_exit = True
            elif option == "-m":
                if not args:
                    raise UsageError("%run -m needs a module name")
                module = args.pop(0)
                break
            else:
                raise UsageError("%%run option %s is not supported" % option)
        saved_argv = sys.argv
        try:
            if module is not None:
                import runpy

                sys.argv = [module] + args
                try:
                    result = runpy.run_module(module, run_name="__main__" if main else module, alter_sys=True)
                except SystemExit as exit:
                    if not (ignore_exit or exit.code in (0, None)):
                        raise
                    return
                self._merge(result)
                return
            if not args:
                raise UsageError("%run needs a file name")
            path = os.path.expanduser(args[0])
            if not os.path.exists(path) and os.path.exists(path + ".py"):
                path += ".py"
            if not os.path.isfile(path):
                raise UsageError("File `%s` not found." % args[0])
            sys.argv = [path] + args[1:]
            if path.endswith(".ipynb"):
                with open(path, encoding="utf-8") as f:
                    notebook = json.load(f)
                for cell in notebook.get("cells", []):
                    if cell.get("cell_type") == "code":
                        source = cell.get("source", "")
                        if isinstance(source, list):
                            source = "".join(source)
                        self.shell.run_source(transform.transform_cell(source), "none")
                return
            source = self._read(path)
            ns = self.shell.ns if interactive else {"__builtins__": builtins}
            if not interactive:
                ns["__name__"] = "__main__" if main else os.path.splitext(os.path.basename(path))[0]
                ns["__file__"] = os.path.abspath(path)
            code = compile(source, os.path.abspath(path), "exec", dont_inherit=True)
            try:
                exec(code, ns)
            except SystemExit as exit:
                if not (ignore_exit or exit.code in (0, None)):
                    raise
            if not interactive:
                self._merge(ns)
        finally:
            sys.argv = saved_argv

    def _merge(self, ns):
        for key, value in ns.items():
            if key in ("__name__", "__file__", "__builtins__", "__doc__", "__loader__", "__spec__", "__package__", "__cached__"):
                continue
            self.shell.ns[key] = value

    def line_load(self, line):
        """Replaces the cell with a file's, URL's or object's source (``-r 3-8
        10`` picks lines), headed by the ``# %load`` line, as IPython does."""
        args = _split(line)
        ranges = None
        if "-r" in args:
            index = args.index("-r")
            ranges = args[index + 1] if index + 1 < len(args) else ""
            del args[index:index + 2]
        if not args:
            raise UsageError("%load needs a file, URL or object name")
        target = args[0]
        path = os.path.expanduser(target)
        if os.path.isfile(path):
            text = self._read(path)
        elif target.startswith(("http://", "https://")):
            from urllib.request import urlopen

            with urlopen(target) as response:
                text = response.read().decode("utf-8", "replace")
        else:
            obj = inspection.resolve(target, self.shell.ns)
            if inspection.missing(obj):
                raise UsageError("%s was not found in history, as a file, url, nor in the user namespace." % target)
            import inspect

            try:
                text = inspect.getsource(obj)
            except (OSError, TypeError) as error:
                raise UsageError("No source for %s: %s" % (target, error)) from None
        if ranges:
            lines = text.splitlines(True)
            picked = []
            for part in ranges.replace(",", " ").split():
                first, dash, last = part.partition("-")
                start = int(first) if first else 1
                end = int(last) if last else (len(lines) if dash else start)
                picked.extend(lines[start - 1:end])
            text = "".join(picked)
        display.set_next_input("# %%load %s\n%s" % (line.strip(), text), replace=True)

    # Extensions and autoreload -----------------------------------------------

    def line_load_ext(self, line):
        """Loads an extension; ``autoreload`` is built in."""
        name = line.strip()
        if not name:
            raise UsageError("Missing module name.")
        if name == "autoreload":
            self.shell.reloader.loaded = True
            return
        module = importlib.import_module(name)
        hook = getattr(module, "load_ipython_extension", None)
        if hook is None:
            print("The %s module is not an IPython extension." % name)
            return
        try:
            hook(shim.get_ipython())
        except Exception as error:
            sys.stderr.write("The %s extension needs IPython's shell, which this kernel doesn't have (%s).\n" % (name, error))

    def line_reload_ext(self, line):
        """Reloads an extension."""
        return self.line_load_ext(line)

    def line_unload_ext(self, line):
        """Unloads an extension (turns autoreload off)."""
        if line.strip() == "autoreload":
            self.shell.reloader.loaded = False
            self.shell.reloader.mode = 0

    def _need_autoreload(self, name):
        if not self.shell.reloader.loaded:
            raise UsageError("Line magic function `%%%s` not found." % name)

    def line_autoreload(self, line):
        """``%autoreload 2`` reloads every changed module before each cell,
        ``1`` only those named with ``%aimport``, ``0`` none, bare: now."""
        self._need_autoreload("autoreload")
        mode = line.strip().split()[0] if line.strip() else "now"
        reloader = self.shell.reloader
        if mode == "now":
            reloader.check(force=True)
            return
        modes = {"0": 0, "off": 0, "1": 1, "explicit": 1, "2": 2, "all": 2, "3": 2, "complete": 2}
        if mode not in modes:
            raise UsageError("Unrecognized autoreload mode %r." % mode)
        reloader.mode = modes[mode]
        reloader.record()

    def line_aimport(self, line):
        """``%aimport mod`` marks modules for mode 1, ``%aimport -mod`` excludes."""
        self._need_autoreload("aimport")
        reloader = self.shell.reloader
        names = [n.strip() for n in line.replace(",", " ").split() if n.strip()]
        if not names:
            print("Modules to reload:\n%s\n\nModules to skip:\n%s" % (" ".join(sorted(reloader.included)), " ".join(sorted(reloader.excluded))))
            return
        for name in names:
            if name.startswith("-"):
                reloader.excluded.add(name[1:])
                reloader.included.discard(name[1:])
                continue
            reloader.excluded.discard(name)
            reloader.included.add(name)
            module = importlib.import_module(name)
            self.shell.ns[name.split(".")[0]] = sys.modules[name.split(".")[0]] if "." in name else module
        reloader.record()

    # Introspection of the kernel ---------------------------------------------

    def line_lsmagic(self, line):
        """Lists the magics."""
        lines, cells = self.names()
        print("Available line magics:")
        print("  ".join("%" + n for n in sorted(lines)))
        print()
        print("Available cell magics:")
        print("  ".join("%%" + n for n in sorted(cells)))
        print()
        print("Automagic is ON, % prefix IS NOT needed for line magics.")

    def line_history(self, line):
        """This session's inputs: ``%history [-n] [-l N] [-g pattern] [range]``."""
        args = _split(line)
        numbers = False
        last = None
        pattern = None
        ranges = []
        while args:
            arg = args.pop(0)
            if arg == "-n":
                numbers = True
            elif arg == "-l":
                last = int(args.pop(0)) if args else 10
            elif arg == "-g":
                pattern = args.pop(0) if args else ""
            elif arg.startswith("-"):
                continue
            else:
                ranges.append(arg)
        history = self.shell.raw_history
        indices = list(range(1, len(history)))
        if ranges:
            chosen = []
            for part in ranges:
                first, dash, end = part.partition("-")
                start = int(first)
                stop = int(end) if end else (len(history) - 1 if dash else start)
                chosen.extend(i for i in range(start, stop + 1) if 0 < i < len(history))
            indices = chosen
        if pattern is not None:
            import fnmatch

            indices = [i for i in indices if fnmatch.fnmatch(history[i], "*%s*" % pattern)]
        if last is not None:
            indices = indices[-last:]
        width = len(str(indices[-1])) if indices else 1
        for i in indices:
            text = history[i]
            if numbers:
                if "\n" in text.strip("\n"):
                    print()
                print("%s: %s" % (str(i).rjust(width), text))
            else:
                print(text)

    def line_matplotlib(self, line):
        """Picks matplotlib's backend: ``%matplotlib inline`` (the default here)."""
        gui = line.strip().split()[0] if line.strip() else "inline"
        if gui in ("-l", "--list"):
            print("Available matplotlib backends: ['inline', 'agg', 'osx', 'qt', 'tk', 'gtk3', 'gtk4', 'wx']")
            return
        import matplotlib

        if gui in ("inline", "auto"):
            from aiden_kernel import mpl_backend

            mpl_backend.activate()
            return
        if gui in ("widget", "ipympl", "notebook", "nbagg"):
            raise UsageError("%%matplotlib %s needs Jupyter widgets, which this kernel doesn't support; use %%matplotlib inline." % gui)
        backends = {"qt": "qtagg", "qt5": "qt5agg", "qt6": "qtagg", "osx": "macosx", "tk": "tkagg", "gtk": "gtk3agg", "gtk3": "gtk3agg", "gtk4": "gtk4agg", "wx": "wxagg"}
        import matplotlib.pyplot as plt

        plt.switch_backend(backends.get(gui, gui))
        matplotlib.interactive(True)

    def line_config(self, line):
        """Sets options: ``%config InlineBackend.figure_format = 'retina'``,
        ``InlineBackend.figure_formats``, ``InlineBackend.close_figures``,
        ``InlineBackend.print_figure_kwargs``, ``InlineBackend.rc``,
        ``InteractiveShell.ast_node_interactivity``, ``IPCompleter.use_jedi``."""
        line = line.strip()
        backend = display.InlineBackend
        if not line:
            print("Available objects for config:\n    IPCompleter\n    InlineBackend\n    InteractiveShell")
            return
        if "=" not in line:
            if line == "InlineBackend":
                print("InlineBackend(PylabConfig) options\n" + "-" * 34)
                print("InlineBackend.figure_formats=%r" % (backend.figure_formats,))
                print("InlineBackend.close_figures=%r" % (backend.close_figures,))
                print("InlineBackend.print_figure_kwargs=%r" % (backend.print_figure_kwargs,))
                print("InlineBackend.rc=%r" % (backend.rc,))
                return
            if line == "InteractiveShell":
                print("InteractiveShell.ast_node_interactivity=%r" % self.shell.interactivity)
                return
            if line == "IPCompleter":
                print("IPCompleter.use_jedi=%r" % complete.use_jedi)
                return
            raise UsageError("Invalid config statement: %r, should be `Class.trait = value`." % line)
        target, _, source = line.partition("=")
        owner, _, attr = target.strip().partition(".")
        value = eval(source.strip(), self.shell.ns)
        if owner == "InlineBackend":
            if attr == "figure_format":
                backend.figure_formats = {value}
            elif attr == "figure_formats":
                backend.figure_formats = {value} if isinstance(value, str) else set(value)
            elif attr == "close_figures":
                backend.close_figures = bool(value)
            elif attr == "print_figure_kwargs":
                backend.print_figure_kwargs = dict(value)
            elif attr == "rc":
                backend.rc = dict(value)
                if "matplotlib" in sys.modules:
                    sys.modules["matplotlib"].rcParams.update(backend.rc)
            else:
                raise UsageError("InlineBackend has no option %r." % attr)
        elif owner in ("InteractiveShell", "ZMQInteractiveShell"):
            if attr != "ast_node_interactivity":
                raise UsageError("%s.%s is not supported." % (owner, attr))
            if value not in ("all", "last", "last_expr", "none", "last_expr_or_assign"):
                raise UsageError("Invalid ast_node_interactivity %r." % (value,))
            self.shell.interactivity = value
        elif owner == "IPCompleter":
            if attr == "use_jedi":
                complete.use_jedi = bool(value)
        else:
            raise UsageError("Unknown configurable %r." % owner)

    # Shell ----------------------------------------------------------------

    def line_sx(self, line):
        """Runs a shell command and returns its output lines."""
        return self.shell.getoutput(line)

    def line_system(self, line):
        """Runs a shell command and returns its output lines."""
        return self.shell.getoutput(line)

    def _script(self, command, line, body):
        args = _split(line)
        out_var = err_var = None
        raise_error = True
        rest = []
        while args:
            arg = args.pop(0)
            if arg == "--out":
                out_var = args.pop(0) if args else None
            elif arg == "--err":
                err_var = args.pop(0) if args else None
            elif arg == "--no-raise-error":
                raise_error = False
            elif arg in ("--bg", "--proc"):
                raise UsageError("%s is not supported" % arg)
            else:
                rest.append(arg)
        argv = (command if command else []) + rest
        if not argv:
            raise UsageError("%%script needs a program")
        display.flush_streams()
        protocol.flush_c_stdio()
        try:
            process = subprocess.Popen(
                argv,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE if out_var else None,
                stderr=subprocess.PIPE if err_var else None,
            )
        except OSError as error:
            raise UsageError("Couldn't find program: %r (%s)" % (argv[0], error)) from None
        try:
            out, err = process.communicate(body.encode("utf-8"))
        except BaseException:
            try:
                process.wait(1)
            except BaseException:
                process.kill()
                process.wait()
            raise
        finally:
            if not (out_var and err_var):
                # Inherited descriptors still have asynchronous readers.
                protocol.sync()
        if out_var:
            self.shell.ns[out_var] = out.decode("utf-8", "replace")
        if err_var:
            self.shell.ns[err_var] = err.decode("utf-8", "replace")
        if process.returncode and raise_error:
            raise subprocess.CalledProcessError(process.returncode, body)

    def cell_script(self, line, body):
        """Runs the cell with a program: ``%%script python3``."""
        args = _split(line)
        if not args:
            raise UsageError("%%script needs a program")
        return self._script([args[0]], " ".join(shlex.quote(a) for a in args[1:]), body)

    def cell_bash(self, line, body):
        """Runs the cell with bash."""
        return self._script(["bash"], line, body)

    def cell_sh(self, line, body):
        """Runs the cell with sh."""
        return self._script(["sh"], line, body)

    def cell_python(self, line, body):
        """Runs the cell in a new Python process (this interpreter)."""
        return self._script([sys.executable], line, body)

    def cell_python3(self, line, body):
        """Runs the cell in a new Python process (this interpreter)."""
        return self._script([sys.executable], line, body)

    def cell_perl(self, line, body):
        """Runs the cell with perl."""
        return self._script(["perl"], line, body)

    def cell_ruby(self, line, body):
        """Runs the cell with ruby."""
        return self._script(["ruby"], line, body)

    def cell_writefile(self, line, body):
        """Writes the cell to a file: ``%%writefile [-a] path``."""
        args = _split(line)
        append = False
        if args and args[0] in ("-a", "--append"):
            append = True
            args.pop(0)
        if not args:
            raise UsageError("%%writefile needs a file name")
        path = os.path.expanduser(args[0])
        exists = os.path.exists(path)
        if append:
            print("Appending to %s" % args[0])
        elif exists:
            print("Overwriting %s" % args[0])
        else:
            print("Writing %s" % args[0])
        with io.open(path, "a" if append else "w", encoding="utf-8") as f:
            f.write(body)

    def cell_file(self, line, body):
        """Alias for ``%%writefile``."""
        return self.cell_writefile(line, body)

    # Rich cells -----------------------------------------------------------

    def cell_html(self, line, body):
        """Shows the cell as HTML."""
        display.display(shim.HTML(body))

    def cell_markdown(self, line, body):
        """Shows the cell as Markdown."""
        display.display(shim.Markdown(body))

    def cell_latex(self, line, body):
        """Shows the cell as LaTeX."""
        display.display(shim.Latex(body))

    def cell_javascript(self, line, body):
        """Runs the cell as JavaScript in the output."""
        display.display(shim.Javascript(body))

    def cell_js(self, line, body):
        """Runs the cell as JavaScript in the output."""
        display.display(shim.Javascript(body))

    def cell_svg(self, line, body):
        """Shows the cell as an SVG image."""
        display.display(shim.SVG(body))

    def cell_capture(self, line, body):
        """Captures the cell's output: ``%%capture [--no-stdout] [--no-stderr]
        [--no-display] [var]``; ``var`` keeps it (``var()`` shows it)."""
        args = _split(line)
        names = [a for a in args if not a.startswith("--")]
        want_out = "--no-stdout" not in args
        want_err = "--no-stderr" not in args
        want_display = "--no-display" not in args
        protocol.sync()
        out, err, shown = [], [], []
        saved = (protocol.stdout.capture, protocol.stderr.capture, display.capture)
        if want_out:
            protocol.stdout.capture = out
        if want_err:
            protocol.stderr.capture = err
        if want_display:
            display.capture = shown
        try:
            self.shell.run_source(body, "display", offset=1)
        finally:
            protocol.sync()
            protocol.stdout.capture, protocol.stderr.capture, display.capture = saved
            result = CapturedIO("".join(out), "".join(err), shown)
            if names:
                self.shell.ns[names[0]] = result
