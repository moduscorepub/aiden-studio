"""The variables listing: user names with type, size and a short repr."""

import inspect
import reprlib
import types

SUMMARY = 200

_SKIP = (types.ModuleType, types.FunctionType, types.BuiltinFunctionType, types.MethodType, type)

_repr = reprlib.Repr()
_repr.maxstring = SUMMARY
_repr.maxother = SUMMARY
_repr.maxlist = 20
_repr.maxtuple = 20
_repr.maxdict = 20
_repr.maxset = 20


def _size(value):
    try:
        shape = inspect.getattr_static(type(value), "shape", None)
        if shape is not None:
            shape = value.shape
            if isinstance(shape, tuple):
                return " × ".join(str(n) for n in shape) if shape else "()"
    except Exception:
        pass
    if hasattr(type(value), "__len__") and not isinstance(value, type):
        try:
            return str(len(value))
        except Exception:
            return None
    return None


def _summary(value):
    try:
        if isinstance(value, (str, bytes, list, tuple, dict, set, frozenset, int, float, complex)):
            text = _repr.repr(value)
        else:
            text = repr(value)
    except Exception as error:
        return "<repr failed: %s>" % error
    text = " ".join(text.split())
    if len(text) > SUMMARY:
        text = text[: SUMMARY - 1] + "…"
    return text


def listing(namespace, hidden):
    """``[{name, kind, size, summary}]`` sorted by name."""
    out = []
    for name, value in list(namespace.items()):
        if name.startswith("_"):
            continue
        if name in hidden and hidden[name] is value:
            continue
        if isinstance(value, _SKIP) or inspect.isclass(value):
            continue
        out.append({"name": name, "kind": type(value).__name__, "size": _size(value), "summary": _summary(value)})
    out.sort(key=lambda v: (v["name"].lower(), v["name"]))
    return out
