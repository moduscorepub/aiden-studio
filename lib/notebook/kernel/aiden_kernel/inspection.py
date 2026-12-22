"""Object help: the name at a cursor, resolved without calling user code,
described like IPython's ``obj?`` / ``obj??``."""

import builtins
import inspect
import io
import keyword
import os
import tokenize
import types

from aiden_kernel import media

RED = "\x1b[31m"
RESET = "\x1b[0m"

_MISSING = object()


def token_at_cursor(code, cursor):
    """IPython's ``token_at_cursor``: the dotted name under the cursor, or the
    callable whose argument list holds it."""
    names = []
    calls = []
    offsets = [0]
    for line in code.splitlines(True):
        offsets.append(offsets[-1] + len(line))
    previous = None
    try:
        for token in tokenize.generate_tokens(io.StringIO(code).readline):
            kind, text, _, (end_line, end_col), _ = token
            if kind == tokenize.NAME and not keyword.iskeyword(text):
                if names and previous is not None and previous[0] == tokenize.OP and previous[1] == ".":
                    names[-1] = "%s.%s" % (names[-1], text)
                else:
                    names.append(text)
            elif kind == tokenize.OP:
                if text == "=" and names:
                    names.pop()
                if text == "(" and names:
                    calls.append(names[-1])
                elif text == ")" and calls:
                    calls.pop()
            previous = (kind, text)
            if end_line - 1 < len(offsets) and offsets[end_line - 1] + end_col > cursor:
                break
    except (tokenize.TokenError, IndentationError, SyntaxError):
        pass
    if calls:
        return calls[-1]
    if names:
        return names[-1]
    return ""


def safe_getattr(obj, name):
    """``getattr`` that returns properties and other data descriptors
    unevaluated instead of running them."""
    try:
        static = inspect.getattr_static(obj, name)
    except AttributeError:
        if isinstance(obj, types.ModuleType):
            return getattr(obj, name)
        raise
    if isinstance(static, (types.MemberDescriptorType, types.GetSetDescriptorType)):
        return getattr(obj, name)
    if isinstance(static, property) or (inspect.isdatadescriptor(static) and not inspect.isclass(obj)):
        return static
    if hasattr(type(static), "__get__"):
        return getattr(obj, name)
    return static


def resolve(name, namespace):
    """The object a dotted name refers to, or ``_MISSING``."""
    parts = name.split(".")
    if not parts or not parts[0].isidentifier():
        return _MISSING
    head = parts[0]
    if head in namespace:
        obj = namespace[head]
    elif hasattr(builtins, head):
        obj = getattr(builtins, head)
    else:
        return _MISSING
    for part in parts[1:]:
        if not part.isidentifier():
            return _MISSING
        try:
            obj = safe_getattr(obj, part)
        except Exception:
            return _MISSING
    return obj


def missing(obj):
    return obj is _MISSING


def _signature(obj, name):
    try:
        return name + str(inspect.signature(obj))
    except (TypeError, ValueError):
        return None


def _file(obj):
    try:
        path = inspect.getsourcefile(obj) or inspect.getfile(obj)
    except (TypeError, OSError):
        try:
            path = inspect.getfile(type(obj))
        except (TypeError, OSError):
            return None
    if path and os.path.exists(path):
        return path
    return None


def _source(obj):
    for target in (obj, getattr(obj, "fget", None), type(obj)):
        if target is None:
            continue
        try:
            return inspect.getsource(target).rstrip("\n")
        except (TypeError, OSError, IndentationError):
            continue
    return None


def _string_form(obj):
    try:
        text = str(obj)
    except Exception as error:
        return "<str() failed: %s>" % error
    if len(text) > 200:
        half = (200 - 5) // 2
        text = text[:half] + " <...> " + text[-half:]
    return text


def _is_callable_like(obj):
    return inspect.isclass(obj) or inspect.isroutine(obj) or isinstance(obj, (types.FunctionType, types.MethodType))


def info(obj, name, detail=0):
    """``obj?`` (detail 0) or ``obj??`` (detail 1) as ``text/plain``."""
    fields = []
    short = name.split(".")[-1]
    try:
        doc = inspect.getdoc(obj)
    except Exception:
        doc = None
    source = _source(obj) if detail > 0 else None
    if _is_callable_like(obj):
        if inspect.isclass(obj):
            signature = _signature(obj, short)
            if signature:
                fields.append(("Init signature", signature))
        else:
            signature = _signature(obj, short)
            if signature:
                fields.append(("Signature", signature))
        # The source already holds the docstring.
        if not (source and doc and doc.splitlines()[0] in source):
            fields.append(("Docstring", doc or "<no docstring>"))
        if source:
            fields.append(("Source", source))
        elif inspect.isclass(obj):
            init = getattr(obj, "__init__", None)
            init_doc = inspect.getdoc(init) if init is not None and init is not object.__init__ else None
            if init_doc and init_doc != doc and init_doc != inspect.getdoc(object.__init__):
                fields.append(("Init docstring", init_doc))
        path = _file(obj)
        if path:
            fields.append(("File", path))
        fields.append(("Type", type(obj).__name__))
        if inspect.isclass(obj):
            try:
                subclasses = obj.__subclasses__()
            except TypeError:
                subclasses = []
            if subclasses:
                listed = ", ".join(c.__name__ for c in subclasses[:10])
                if len(subclasses) > 10:
                    listed += ", ..."
                fields.append(("Subclasses", listed))
    else:
        if callable(obj) and not isinstance(obj, property):
            signature = _signature(obj, short)
            if signature:
                fields.append(("Call signature", signature))
        fields.append(("Type", type(obj).__name__))
        if not isinstance(obj, types.ModuleType):
            fields.append(("String form", _string_form(obj)))
        try:
            length = len(obj) if hasattr(type(obj), "__len__") and not inspect.isclass(obj) else None
        except Exception:
            length = None
        if length is not None:
            fields.append(("Length", str(length)))
        path = _file(obj) if isinstance(obj, types.ModuleType) or detail > 0 else None
        if path:
            fields.append(("File", path))
        if source and not isinstance(obj, types.ModuleType):
            fields.append(("Source", source))
        else:
            fields.append(("Docstring", doc or "<no docstring>"))
        class_doc = inspect.getdoc(type(obj))
        if class_doc and class_doc != doc and not isinstance(obj, types.ModuleType):
            fields.append(("Class docstring", class_doc))
    return format_fields(fields)


def format_fields(fields):
    width = max(len(title) + 2 for title, _ in fields)
    out = []
    for title, content in fields:
        if len(content.splitlines()) > 1:
            head = RED + title + ":" + RESET + "\n"
        else:
            head = RED + (title + ":").ljust(width) + RESET
        out.append(head + content)
    return "\n".join(out)


def inspect_code(code, cursor, namespace, detail):
    """``(found, data)`` for an inspect request."""
    name = token_at_cursor(code, cursor)
    if not name:
        return False, {}
    obj = resolve(name, namespace)
    if obj is _MISSING:
        return False, {}
    try:
        text = info(obj, name, detail)
    except Exception:
        return False, {}
    return True, {media.TEXT_PLAIN: text}
