"""``%autoreload``: reload modules whose source changed before each cell.

Modes as IPython's: 0 off, 1 only modules named with ``%aimport``, 2 every
module (except those excluded with ``%aimport -name``). Reloading patches
old functions and classes in place so existing references see new code.
"""

import importlib
import os
import sys
import traceback
import types


class Reloader:
    def __init__(self):
        self.mode = 0
        self.loaded = False
        self.mtimes = {}
        self.included = set()
        self.excluded = set()

    def _source(self, module):
        path = getattr(module, "__file__", None)
        if not path:
            return None
        if path.endswith((".pyc", ".pyo")):
            path = path[:-1]
        if not path.endswith(".py"):
            return None
        return path

    def _candidates(self):
        for name, module in list(sys.modules.items()):
            if module is None or name == "__main__" or name.startswith("aiden_kernel"):
                continue
            if name in self.excluded:
                continue
            if self.mode == 1 and name not in self.included:
                continue
            path = self._source(module)
            if path is None:
                continue
            try:
                mtime = os.stat(path).st_mtime
            except OSError:
                continue
            yield name, module, mtime

    def record(self):
        """Remembers modules seen for the first time."""
        if self.mode == 0:
            return
        for name, _, mtime in self._candidates():
            self.mtimes.setdefault(name, mtime)

    def check(self, force=False):
        """Reloads changed modules (``force``: even in mode 0)."""
        if self.mode == 0 and not force:
            return
        for name, module, mtime in list(self._candidates()):
            seen = self.mtimes.get(name)
            self.mtimes[name] = mtime
            if seen is None or mtime <= seen:
                continue
            try:
                superreload(module)
            except Exception:
                sys.stderr.write("[autoreload of %s failed: %s]\n" % (name, traceback.format_exc()))


def _update_function(old, new):
    for name in ("__code__", "__defaults__", "__kwdefaults__", "__doc__", "__dict__", "__annotations__"):
        try:
            setattr(old, name, getattr(new, name))
        except (AttributeError, TypeError, ValueError):
            pass


def _update_class(old, new):
    for key in list(old.__dict__):
        if key in ("__dict__", "__weakref__", "__doc__", "__module__"):
            continue
        if key not in new.__dict__:
            try:
                delattr(old, key)
            except (AttributeError, TypeError):
                pass
    for key, value in new.__dict__.items():
        if key in ("__dict__", "__weakref__"):
            continue
        current = old.__dict__.get(key)
        if current is not None and _update(current, value):
            continue
        try:
            setattr(old, key, value)
        except (AttributeError, TypeError):
            pass


def _update(old, new):
    if isinstance(old, types.FunctionType) and isinstance(new, types.FunctionType):
        _update_function(old, new)
        return True
    if isinstance(old, (staticmethod, classmethod)) and isinstance(new, type(old)):
        return _update(old.__func__, new.__func__)
    if isinstance(old, property) and isinstance(new, property):
        for part in ("fget", "fset", "fdel"):
            a, b = getattr(old, part), getattr(new, part)
            if a is not None and b is not None:
                _update(a, b)
        return True
    if isinstance(old, type) and isinstance(new, type):
        _update_class(old, new)
        return True
    return False


def superreload(module):
    """Reloads ``module`` and patches its old functions and classes."""
    old = dict(module.__dict__)
    module = importlib.reload(module)
    for name, value in module.__dict__.items():
        previous = old.get(name)
        if previous is None or previous is value:
            continue
        if getattr(previous, "__module__", None) != module.__name__:
            continue
        _update(previous, value)
    return module
