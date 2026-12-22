"""Completion: jedi when importable (bounded by a timeout), else our own.

Our completer knows magics, import statements, dict and DataFrame keys and
file paths inside string literals, keyword arguments of the call around the
cursor, attributes (listed with ``dir()``; kinds read statically so
properties don't run) and plain names (user namespace, builtins, keywords).
"""

import builtins
import inspect
import keyword
import os
import pkgutil
import queue
import re
import sys
import threading
import types

from aiden_kernel import inspection

LIMIT = 1000
JEDI_TIMEOUT = 2.0

use_jedi = True

_ATTRIBUTE = re.compile(r"((?:[A-Za-z_]\w*)(?:\.[A-Za-z_]\w*)*)\.(\w*)$")
_NAME = re.compile(r"[A-Za-z_]\w*$")
_IMPORT = re.compile(r"^\s*import\s+(?:[\w.]+\s*(?:as\s+\w+)?\s*,\s*)*([\w.]*)$")
_FROM = re.compile(r"^\s*from\s+([\w.]*)$")
_FROM_IMPORT = re.compile(r"^\s*from\s+([\w.]+)\s+import\s+(?:\(?\s*(?:\w+\s*(?:as\s+\w+)?\s*,\s*)*)(\w*)$")
_KEY = re.compile(r"((?:[A-Za-z_]\w*)(?:\.[A-Za-z_]\w*)*)\s*\[\s*$")
_MAGIC = re.compile(r"^(\s*)(%{1,2})(\w*)$")


def _kind(obj):
    if isinstance(obj, types.ModuleType):
        return "module"
    if inspect.isclass(obj):
        return "class"
    if isinstance(obj, property):
        return "property"
    if inspect.isroutine(obj) or isinstance(obj, (staticmethod, classmethod)):
        return "function"
    return "instance"


def _signature(obj, name):
    if isinstance(obj, (staticmethod, classmethod)):
        obj = obj.__func__
    if not (inspect.isroutine(obj) or inspect.isclass(obj)):
        return None
    try:
        return name + str(inspect.signature(obj))
    except (TypeError, ValueError):
        return None


def _sort_key(text):
    stripped = text.lstrip("%")
    if stripped.startswith("__"):
        group = 2
    elif stripped.startswith("_"):
        group = 1
    else:
        group = 0
    return group, stripped.lower(), text


def _filter(names, prefix):
    hide_private = not prefix.startswith("_")
    out = []
    for name in names:
        if not name.startswith(prefix):
            continue
        if hide_private and name.startswith("_"):
            continue
        out.append(name)
    return out


class _Matches:
    def __init__(self):
        self.items = []
        self.seen = set()

    def add(self, text, kind, signature=None):
        if text in self.seen:
            return
        self.seen.add(text)
        self.items.append({"text": text, "kind": kind, "signature": signature})

    def sorted(self):
        return sorted(self.items, key=lambda m: _sort_key(m["text"]))[:LIMIT]


# Module names for import completion, keyed by sys.path.
_modules_cache = (None, ())


def _top_modules():
    global _modules_cache
    key = tuple(sys.path)
    if _modules_cache[0] == key:
        return _modules_cache[1]
    names = set(sys.builtin_module_names)
    for module in pkgutil.iter_modules():
        names.add(module.name)
    names = tuple(sorted(n for n in names if n.isidentifier()))
    _modules_cache = (key, names)
    return names


def _submodules(package):
    try:
        module = __import__(package, fromlist=["_"])
    except Exception:
        return []
    # Submodules registered under the package's name count too (``os.path``).
    names = [
        name
        for name, value in vars(module).items()
        if isinstance(value, types.ModuleType) and sys.modules.get("%s.%s" % (package, name)) is value
    ]
    path = getattr(module, "__path__", None)
    if path:
        try:
            names.extend(m.name for m in pkgutil.iter_modules(path))
        except Exception:
            pass
    return names


def _modules(prefix, matches):
    if "." in prefix:
        package, _, rest = prefix.rpartition(".")
        for name in _filter(_submodules(package), rest):
            matches.add(name, "module")
        return len(rest)
    for name in _filter(_top_modules(), prefix):
        matches.add(name, "module")
    return len(prefix)


def _string_state(line):
    """The open quote's index in ``line`` when the end is inside a string."""
    i = 0
    quote = None
    start = -1
    while i < len(line):
        c = line[i]
        if quote:
            if c == "\\":
                i += 2
                continue
            if line.startswith(quote, i):
                i += len(quote)
                quote = None
                continue
        elif c == "#":
            return -1
        elif c in "'\"":
            quote = c * 3 if line.startswith(c * 3, i) else c
            start = i + len(quote) - 1
            i += len(quote)
            continue
        i += 1
    return start if quote else -1


def _paths(typed, matches):
    expanded = os.path.expanduser(typed)
    directory, partial = os.path.split(expanded)
    try:
        entries = os.listdir(directory or ".")
    except OSError:
        return len(typed)
    shown_dir = typed[: len(typed) - len(partial)]
    for entry in entries:
        if not entry.startswith(partial):
            continue
        if entry.startswith(".") and not partial.startswith("."):
            continue
        full = os.path.join(directory or ".", entry)
        suffix = "/" if os.path.isdir(full) else ""
        matches.add(shown_dir + entry + suffix, "path")
    return len(typed)


def _keys(obj, prefix, matches):
    keys = None
    try:
        columns = getattr(type(obj), "columns", None)
        if columns is not None and hasattr(obj, "columns"):
            keys = list(obj.columns)
        elif hasattr(obj, "keys") and callable(obj.keys):
            keys = list(obj.keys())
    except Exception:
        keys = None
    for key in keys or []:
        if isinstance(key, str) and key.startswith(prefix):
            matches.add(key, "key")


def _call_target(code, cursor):
    """The dotted name before the innermost ``(`` still open at the cursor,
    plus the keyword names already passed."""
    depth = 0
    i = cursor - 1
    while i >= 0:
        c = code[i]
        if c in ")]}":
            depth += 1
        elif c in "([{":
            if depth == 0:
                if c != "(":
                    return None, ()
                match = re.search(r"([A-Za-z_][\w.]*)\s*$", code[:i])
                if not match:
                    return None, ()
                used = tuple(re.findall(r"(\w+)\s*=(?!=)", code[i + 1:cursor]))
                return match.group(1), used
            depth -= 1
        i -= 1
    return None, ()


def _parameters(code, cursor, namespace, prefix, matches):
    target, used = _call_target(code, cursor)
    if not target:
        return
    obj = inspection.resolve(target, namespace)
    if inspection.missing(obj):
        return
    try:
        signature = inspect.signature(obj)
    except (TypeError, ValueError):
        return
    for parameter in signature.parameters.values():
        if parameter.kind not in (parameter.POSITIONAL_OR_KEYWORD, parameter.KEYWORD_ONLY):
            continue
        if parameter.name in used or not parameter.name.startswith(prefix):
            continue
        matches.add(parameter.name + "=", "param")


def _attributes(obj, prefix, matches):
    try:
        names = dir(obj)
    except Exception:
        return
    for name in _filter(names, prefix):
        try:
            value = inspect.getattr_static(obj, name)
        except AttributeError:
            try:
                value = getattr(obj, name) if isinstance(obj, types.ModuleType) else None
            except Exception:
                value = None
        if isinstance(value, (types.MemberDescriptorType, types.GetSetDescriptorType)):
            kind = "instance"
        else:
            kind = _kind(value)
        matches.add(name, kind, _signature(value, name) if kind in ("function", "class") else None)


def _names(namespace, prefix, matches, magics):
    for name in _filter(list(namespace), prefix):
        value = namespace.get(name)
        kind = _kind(value)
        matches.add(name, kind, _signature(value, name) if kind in ("function", "class") else None)
    for name in _filter(dir(builtins), prefix):
        if name.startswith("_aiden"):
            continue
        value = getattr(builtins, name, None)
        kind = _kind(value)
        matches.add(name, kind, _signature(value, name) if kind in ("function", "class") else None)
    for name in keyword.kwlist:
        if name.startswith(prefix):
            matches.add(name, "keyword")


def own(code, cursor, namespace, magics):
    """Our completer: ``(matches, start, end)``."""
    line_start = code.rfind("\n", 0, cursor) + 1
    line = code[line_start:cursor]
    matches = _Matches()

    magic = _MAGIC.match(line)
    if magic:
        cell = magic.group(2) == "%%"
        names = magics[1] if cell else magics[0]
        for name in sorted(names):
            if name.startswith(magic.group(3)):
                matches.add(magic.group(2) + name, "magic")
        return matches.sorted(), line_start + len(magic.group(1)), cursor

    quote = _string_state(line)
    if quote >= 0:
        typed = line[quote + 1:]
        key = _KEY.search(line[: quote])
        if key:
            obj = inspection.resolve(key.group(1), namespace)
            if not inspection.missing(obj):
                _keys(obj, typed, matches)
                if matches.items:
                    return matches.sorted(), cursor - len(typed), cursor
        length = _paths(typed, matches)
        return matches.sorted(), cursor - length, cursor

    for pattern in (_IMPORT, _FROM):
        found = pattern.match(line)
        if found:
            length = _modules(found.group(1), matches)
            return matches.sorted(), cursor - length, cursor
    found = _FROM_IMPORT.match(line)
    if found:
        module, prefix = found.group(1), found.group(2)
        for name in _filter(_submodules(module), prefix):
            matches.add(name, "module")
        try:
            obj = __import__(module, fromlist=["_"])
            _attributes(obj, prefix, matches)
        except Exception:
            pass
        return matches.sorted(), cursor - len(prefix), cursor

    attribute = _ATTRIBUTE.search(line)
    if attribute and not re.search(r"\d$", line[: attribute.start(1)] or ""):
        obj = inspection.resolve(attribute.group(1), namespace)
        prefix = attribute.group(2)
        if not inspection.missing(obj):
            _attributes(obj, prefix, matches)
        return matches.sorted(), cursor - len(prefix), cursor

    name = _NAME.search(line)
    prefix = name.group(0) if name else ""
    _parameters(code, cursor, namespace, prefix, matches)
    if prefix or line.rstrip().endswith(("(", ",")):
        _names(namespace, prefix, matches, magics)
    return matches.sorted(), cursor - len(prefix), cursor


class _Jedi:
    """A worker thread running jedi so a slow completion can be abandoned."""

    def __init__(self):
        self._requests = queue.Queue()
        self._busy = False
        self._module = None
        self._failed = False
        self._thread = None

    def available(self):
        if self._failed:
            return False
        if self._thread is None:
            try:
                import importlib.util

                if importlib.util.find_spec("jedi") is None:
                    self._failed = True
                    return False
            except (ImportError, ValueError):
                self._failed = True
                return False
            self._thread = threading.Thread(target=self._run, name="aiden-jedi", daemon=True)
            self._thread.start()
            self.warm()
        return True

    def warm(self):
        self._requests.put((None, None))

    def _run(self):
        while True:
            job, reply = self._requests.get()
            self._busy = True
            try:
                if self._module is None:
                    import jedi

                    self._module = jedi
                if job is not None:
                    try:
                        reply.put(("ok", job(self._module)))
                    except BaseException as error:
                        reply.put(("error", error))
            except BaseException:
                self._failed = True
                if reply is not None:
                    reply.put(("error", None))
            finally:
                self._busy = False

    def run(self, job, timeout):
        if self._busy and self._module is not None:
            # An abandoned completion is still running.
            return None
        reply = queue.Queue()
        self._requests.put((job, reply))
        try:
            status, value = reply.get(timeout=timeout)
        except queue.Empty:
            return None
        return value if status == "ok" else None


_jedi = _Jedi()


def _with_jedi(code, cursor, namespace):
    line = code.count("\n", 0, cursor) + 1
    column = cursor - (code.rfind("\n", 0, cursor) + 1)

    def job(jedi):
        completions = jedi.Interpreter(code, [namespace]).complete(line, column)
        out = []
        for index, completion in enumerate(completions[:LIMIT]):
            name = completion.name_with_symbols
            typed = len(completion.name) - len(completion.complete or "")
            signature = None
            if index < 50 and completion.type in ("function", "class"):
                try:
                    signatures = completion.get_signatures()
                    if signatures:
                        signature = signatures[0].to_string()
                except Exception:
                    signature = None
            out.append((name, typed, completion.type, signature))
        return out

    result = _jedi.run(job, JEDI_TIMEOUT)
    if result is None:
        return None
    if not result:
        return [], cursor, cursor
    start = min(cursor - typed for _, typed, _, _ in result)
    matches = []
    seen = set()
    for name, typed, kind, signature in result:
        own_start = cursor - typed
        text = code[start:own_start] + name
        if text in seen:
            continue
        seen.add(text)
        matches.append({"text": text, "kind": kind or "statement", "signature": signature})
    return matches, start, cursor


def complete(code, cursor, namespace, magics):
    """``(matches, start, end)`` for a complete request."""
    cursor = max(0, min(cursor, len(code)))
    line = code[code.rfind("\n", 0, cursor) + 1:cursor]
    if not _MAGIC.match(line) and use_jedi and _jedi.available():
        result = _with_jedi(code, cursor, namespace)
        if result is not None and result[0]:
            return result
    return own(code, cursor, namespace, magics)


def warm():
    """Starts importing jedi in the background so the first completion is quick."""
    if use_jedi:
        _jedi.available()
