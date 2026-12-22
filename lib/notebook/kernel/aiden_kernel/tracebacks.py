"""IPython-style ANSI tracebacks.

``format`` returns ``(ename, evalue, traceback)`` where ``traceback`` is the
list of entries Jupyter stores (rule, header, one entry per frame, the
exception line). Cell frames read ``Cell In[3], line 2``, library frames
``File /path/mod.py:12, in func(a, b)``; each shows two lines of context
around a ``---->`` marker. Frames inside the kernel are left out.
"""

import linecache
import os
import traceback

RED = "\x1b[31m"
GREEN = "\x1b[32m"
BLUE = "\x1b[34m"
CYAN = "\x1b[36m"
BOLD = "\x1b[1m"
RESET = "\x1b[0m"
NORMAL = "\x1b[39m"

_KERNEL_DIR = os.path.dirname(os.path.abspath(__file__))
_WIDTH = 75
_CONTEXT = 2

_CAUSE = "The above exception was the direct cause of the following exception:"
_CONTEXT_MSG = "During handling of the above exception, another exception occurred:"


def _hidden(filename):
    try:
        return os.path.abspath(filename).startswith(_KERNEL_DIR + os.sep)
    except (TypeError, ValueError):
        return False


def _frames(tb):
    frames = []
    while tb is not None:
        if not _hidden(tb.tb_frame.f_code.co_filename):
            frames.append((tb.tb_frame, tb.tb_lineno))
        tb = tb.tb_next
    return frames


def _arguments(code):
    count = code.co_argcount + code.co_kwonlyargcount
    names = list(code.co_varnames[:count])
    flags = code.co_flags
    if flags & 0x04:
        names.append("*" + code.co_varnames[count])
        count += 1
    if flags & 0x08:
        names.append("**" + code.co_varnames[count])
    return ", ".join(names)


def _frame_entry(frame, lineno, label):
    code = frame.f_code
    filename = code.co_filename
    function = code.co_name
    cell = label(filename)
    if cell is not None:
        head = "Cell %s%s%s, line %s%d%s" % (GREEN, cell, NORMAL, GREEN, lineno, NORMAL)
    else:
        head = "File %s%s:%d%s" % (GREEN, filename, lineno, NORMAL)
    if function != "<module>" or cell is None:
        head += ", in %s%s%s%s(%s)%s" % (CYAN, function, NORMAL, BLUE, _arguments(code), NORMAL)
    linecache.checkcache(filename)
    lines = linecache.getlines(filename, frame.f_globals)
    body = []
    if lines:
        first = max(1, lineno - _CONTEXT)
        last = min(len(lines), lineno + _CONTEXT)
        for number in range(first, last + 1):
            text = lines[number - 1].rstrip("\r\n")
            if number == lineno:
                marker = "-" * max(0, 5 - len(str(number))) + "> " + str(number)
                body.append("%s%s%s %s%s%s" % (GREEN, marker.rjust(7), NORMAL, BOLD, text, RESET))
            else:
                body.append("%s%7d%s %s" % (GREEN, number, NORMAL, text))
    return head + "\n" + "\n".join(body) + ("\n" if body else "")


def _exception_lines(value, label):
    """The ``Name: message`` line (plus a SyntaxError's location and caret)."""
    ename = type(value).__name__
    if isinstance(value, SyntaxError):
        lines = traceback.format_exception_only(type(value), value)
        out = []
        for line in lines[:-1]:
            stripped = line.strip()
            if stripped.startswith('File "') and value.filename is not None:
                cell = label(value.filename)
                if cell is not None:
                    line = "  %sCell %s%s, line %s%s\n" % (CYAN, GREEN, cell, value.lineno, NORMAL)
                else:
                    line = "  %sFile %s%s:%s%s\n" % (CYAN, GREEN, value.filename, value.lineno, NORMAL)
            out.append(line)
        message = value.msg if value.msg is not None else ""
        out.append("%s%s%s: %s\n" % (RED, ename, NORMAL, message))
        return "".join(out)
    try:
        evalue = str(value)
    except Exception:
        evalue = "<exception str() failed>"
    line = "%s%s%s: %s" % (RED, ename, NORMAL, evalue) if evalue else "%s%s%s" % (RED, ename, NORMAL)
    notes = getattr(value, "__notes__", None)
    if isinstance(notes, (list, tuple)):
        for note in notes:
            line += "\n" + str(note)
    return line


def _chain(value):
    chain = []
    seen = set()
    while value is not None and id(value) not in seen:
        seen.add(id(value))
        if value.__cause__ is not None:
            chain.append((value, _CAUSE))
            value = value.__cause__
        elif value.__context__ is not None and not value.__suppress_context__:
            chain.append((value, _CONTEXT_MSG))
            value = value.__context__
        else:
            chain.append((value, None))
            value = None
    chain.reverse()
    return chain


def evalue_of(value):
    if isinstance(value, SyntaxError):
        return value.msg or ""
    try:
        return str(value)
    except Exception:
        return "<exception str() failed>"


def format(value, label):
    """``(ename, evalue, entries)`` for an exception; ``label(filename)`` gives
    ``In[N]`` for cell files, else None."""
    entries = ["%s%s%s" % (RED, "-" * _WIDTH, NORMAL)]
    chain = _chain(value)
    for index, (exc, link) in enumerate(chain):
        frames = _frames(exc.__traceback__)
        only_syntax = isinstance(exc, SyntaxError) and not frames
        if not only_syntax:
            name = type(exc).__name__
            right = "Traceback (most recent call last)"
            entries.append("%s%s%s%s%s" % (RED, name, NORMAL, " " * max(1, _WIDTH - len(name) - len(right)), right))
        for frame, lineno in frames:
            entries.append(_frame_entry(frame, lineno, label))
        entries.append(_exception_lines(exc, label))
        if index + 1 < len(chain):
            # `link` belongs to the next (newer) exception in the chain.
            entries.append("\n%s\n" % chain[index + 1][1] if chain[index + 1][1] else "\n")
    if len(chain) == 1 and isinstance(value, SyntaxError) and not _frames(value.__traceback__):
        entries = [entries[-1]]
    return type(value).__name__, evalue_of(value), entries


def format_exit(value):
    """``SystemExit`` as IPython shows it: no frames."""
    code = value.code
    text = "" if code is None else str(code)
    line = "%sSystemExit%s: %s" % (RED, NORMAL, text) if text else "%sSystemExit%s" % (RED, NORMAL)
    return "SystemExit", text, ["An exception has occurred, use %tb to see the full traceback.\n", line + "\n"]


def format_usage(message):
    """IPython's ``UsageError``: just the message."""
    return "UsageError", message, ["%sUsageError%s: %s" % (RED, NORMAL, message)]
