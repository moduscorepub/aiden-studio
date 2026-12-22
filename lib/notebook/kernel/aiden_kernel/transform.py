"""IPython syntax to Python, before ``ast.parse``.

- ``%%name line`` on a cell's first line: the whole cell goes to the cell
  magic.
- ``%name args``, ``!cmd``, ``!!cmd``, ``x = %name args``, ``x = !cmd`` and
  ``obj?``/``obj??``/``?obj`` wherever a statement can start (not inside
  brackets, strings or after a backslash continuation).
- A one-line cell starting with a line magic's name (``pwd``, ``cd dir``,
  ``pip install x``) runs that magic when the name isn't a defined variable
  (IPython's automagic).

The calls go to ``_aiden_*`` builtins the kernel installs.
"""

import keyword
import re

_ASSIGN = re.compile(r"^(?P<lhs>[A-Za-z_][\w.\[\]'\", ()*]*?)\s*=\s*(?P<kind>!|%)(?P<rest>.*)$", re.S)
_HELP = re.compile(r"^(?P<pre>\?\??)?(?P<name>%{0,2}[A-Za-z_][\w.]*|%{1,2})(?P<post>\?\??)?$")
_AUTOMAGIC = re.compile(r"^(?P<name>[A-Za-z_]\w*)(?P<rest>(?:\s.*)?)$", re.S)
# A one-line cell `name <op> ...` with these is Python, not a magic call.
_ASSIGNMENT_OPERATORS = ("+=", "-=", "*=", "/=", "//=", "%=", "**=", "@=", "&=", "|=", "^=", ">>=", "<<=", ":")


def _magic_call(text, indent):
    """``%name args`` (without the ``%``) as a call."""
    name, _, args = text.partition(" ")
    if "\t" in name:
        name, _, more = name.partition("\t")
        args = more + " " + args if args else more
    return "%s_aiden_line_magic(%r, %r)" % (indent, name, args.strip())


def _scan(line, quote, depth):
    """Updates the open string (its delimiter) and bracket depth past ``line``;
    returns them and whether the line continues with a backslash."""
    i = 0
    n = len(line)
    while i < n:
        c = line[i]
        if quote:
            if c == "\\":
                i += 2
                continue
            if line.startswith(quote, i):
                i += len(quote)
                quote = None
                continue
            i += 1
            continue
        if c == "#":
            break
        if c in "'\"":
            if line.startswith(c * 3, i):
                quote = c * 3
                i += 3
            else:
                quote = c
                i += 1
            continue
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth = max(0, depth - 1)
        i += 1
    stripped = line.rstrip()
    continued = stripped.endswith("\\") and (quote is None or len(quote) == 1)
    if quote is not None and len(quote) == 1 and not continued:
        quote = None
    return quote, depth, continued


def _line(line):
    """A statement-start line transformed, or None when it is plain Python."""
    stripped = line.lstrip()
    indent = line[: len(line) - len(stripped)]
    body = stripped.rstrip("\r\n")
    if not body:
        return None
    if body.startswith("!!"):
        return "%s_aiden_getoutput(%r)" % (indent, body[2:])
    if body.startswith("!"):
        return "%s_aiden_system(%r)" % (indent, body[1:])
    if body.startswith("%") and not body.startswith("%%"):
        if body.rstrip().endswith("?") and _HELP.match(body.rstrip()):
            return _help(body.rstrip(), indent)
        return _magic_call(body[1:], indent)
    match = _ASSIGN.match(body)
    if match:
        lhs, kind, rest = match.group("lhs"), match.group("kind"), match.group("rest")
        if kind == "!":
            return "%s%s = _aiden_getoutput(%r)" % (indent, lhs, rest)
        if not rest.startswith("%"):
            name, _, args = rest.partition(" ")
            return "%s%s = _aiden_line_magic(%r, %r)" % (indent, lhs, name, args.strip())
    text = body.rstrip()
    if text.endswith("?") or text.startswith("?"):
        if _HELP.match(text):
            return _help(text, indent)
    return None


def _help(text, indent):
    match = _HELP.match(text)
    marks = match.group("post") or match.group("pre") or "?"
    return "%s_aiden_help(%r, %d)" % (indent, match.group("name"), len(marks) - 1)


def transform_lines(source):
    """Line-level transforms (no cell magic, no automagic)."""
    lines = source.splitlines(True)
    out = []
    quote, depth, continued = None, 0, False
    for line in lines:
        if quote is None and depth == 0 and not continued:
            replaced = _line(line)
            if replaced is not None:
                ending = line[len(line.rstrip("\r\n")):] or ""
                out.append(replaced + (ending or ""))
                continue
        quote, depth, continued = _scan(line, quote, depth)
        out.append(line)
    return "".join(out)


def transform_cell(source, magics=(), shadowed=lambda name: False):
    """The cell as Python: cell magic, automagic, then line transforms.

    ``magics`` names the line magics automagic may call; ``shadowed(name)``
    tells whether a user variable or builtin takes precedence.
    """
    lines = source.splitlines(True)
    while lines and not lines[0].strip():
        lines.pop(0)
    if not lines:
        return ""
    cell = "".join(lines)
    if not cell.endswith("\n"):
        cell += "\n"
    if cell.startswith("%%"):
        first, _, body = cell.partition("\n")
        name, _, line = first[2:].partition(" ")
        return "_aiden_cell_magic(%r, %r, %r)\n" % (name.strip(), line.strip(), body)
    stripped = cell.strip()
    if "\n" not in stripped:
        match = _AUTOMAGIC.match(stripped)
        if match:
            name = match.group("name")
            rest = match.group("rest").strip()
            if (
                name in magics
                and not keyword.iskeyword(name)
                and not shadowed(name)
                and not (rest.startswith("=") and not rest.startswith("=="))
                and not rest.startswith(_ASSIGNMENT_OPERATORS)
            ):
                return "_aiden_line_magic(%r, %r)\n" % (name, rest)
    return transform_lines(cell)


def last_line_quiet(source):
    """Whether the cell's last statement ends with ``;`` (no display)."""
    import io
    import tokenize

    tokens = []
    try:
        for token in tokenize.generate_tokens(io.StringIO(source).readline):
            tokens.append(token)
    except (tokenize.TokenError, IndentationError, SyntaxError):
        pass
    for token in reversed(tokens):
        if token.type in (
            tokenize.ENDMARKER,
            tokenize.NL,
            tokenize.NEWLINE,
            tokenize.COMMENT,
            tokenize.DEDENT,
            tokenize.INDENT,
        ):
            continue
        return token.type == tokenize.OP and token.string == ";"
    return False
