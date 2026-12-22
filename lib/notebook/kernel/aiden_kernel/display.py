"""The display system: objects to MIME bundles, bundles to events.

``format`` follows IPython's DisplayFormatter: ``_ipython_display_`` displays
itself, ``_repr_mimebundle_`` comes first and the ``_repr_*_`` methods fill
in the types it left out, matplotlib figures render per the inline backend's
figure formats, and ``text/plain`` is always present (``_repr_pretty_``,
pretty-printed containers, else ``repr``). pandas Series, which have no
HTML of their own, get their one-column frame's table.

``rich_print`` replaces ``print``: rich arguments display like a cell's last
line would, the rest print as text.
"""

import builtins
import functools
import pprint
import struct
import sys
import traceback
import uuid
from io import BytesIO

from aiden_kernel import media, protocol


class InlineBackend:
    """``%config InlineBackend.*``: how matplotlib figures are shown."""

    figure_formats = {"png"}
    close_figures = True
    print_figure_kwargs = {"bbox_inches": "tight"}
    rc = {}


# Displays collected by ``%%capture`` instead of being sent.
capture = None


def flush_streams():
    for stream in (protocol.stdout, protocol.stderr):
        if stream is not None:
            stream.flush()


def new_id():
    return uuid.uuid4().hex


def publish(data, metadata=None, transient=None, update=False):
    """Sends a formatted bundle (``publish_display_data``)."""
    display_id = (transient or {}).get("display_id")
    data = media.normalize(data)
    metadata = dict(metadata or {})
    if update:
        if not display_id:
            raise TypeError("update requires a display_id")
        flush_streams()
        protocol.send({"type": "update", "display_id": str(display_id), "data": data, "metadata": metadata})
        return
    if capture is not None:
        capture.append({"data": data, "metadata": metadata, "transient": transient or {}})
        return
    flush_streams()
    msg = {"type": "display", "id": protocol.parent, "data": data, "metadata": metadata}
    if display_id:
        msg["display_id"] = str(display_id)
    protocol.send(msg)


def _real_method(obj, name):
    """IPython's ``_get_real_method``: skips classes and catch-all objects."""
    try:
        import inspect

        if inspect.isclass(obj):
            return None
        if getattr(obj, "_ipython_canary_method_should_not_exist_", None) is not None:
            return None
        method = getattr(obj, name, None)
    except Exception:
        return None
    return method if callable(method) else None


def _formatter_failed(mime):
    sys.stderr.write("Formatting %s failed:\n%s" % (mime, traceback.format_exc()))


def format(obj, include=None, exclude=None):
    """``(data, metadata)`` for ``obj``; empty when it displayed itself."""
    method = _real_method(obj, "_ipython_display_")
    if method is not None:
        try:
            method()
            return {}, {}
        except NotImplementedError:
            pass
    data, metadata = {}, {}
    method = _real_method(obj, "_repr_mimebundle_")
    if method is not None:
        try:
            result = method(include=include, exclude=exclude)
        except TypeError:
            try:
                result = method()
            except Exception:
                _formatter_failed("mimebundle")
                result = None
        except Exception:
            _formatter_failed("mimebundle")
            result = None
        if isinstance(result, tuple) and len(result) == 2:
            data, metadata = dict(result[0] or {}), dict(result[1] or {})
        elif isinstance(result, dict):
            data = dict(result)
    figure = _figure_bundle(obj)
    if figure is not None:
        for mime, value in figure[0].items():
            data.setdefault(mime, value)
        for key, value in figure[1].items():
            metadata.setdefault(key, value)
    for mime, name in media.FORMATTERS:
        if mime in data:
            continue
        method = _real_method(obj, name)
        if method is None:
            continue
        try:
            value = method()
        except NotImplementedError:
            continue
        except Exception:
            _formatter_failed(mime)
            continue
        if isinstance(value, tuple) and len(value) == 2:
            value, md = value
            if md:
                metadata[mime] = md
        if value is not None:
            data[mime] = value
    if media.TEXT_HTML not in data:
        html = _series_html(obj)
        if html is not None:
            data[media.TEXT_HTML] = html
    if media.TEXT_PLAIN not in data:
        data[media.TEXT_PLAIN] = pretty(obj)
    if include:
        data = {k: v for k, v in data.items() if k in include}
    if exclude:
        data = {k: v for k, v in data.items() if k not in exclude}
    return media.normalize(data), metadata


class _Printer:
    """The subset of IPython's PrettyPrinter ``_repr_pretty_`` methods use."""

    def __init__(self):
        self._parts = []
        self._indent = 0
        self._stack = []

    def text(self, value):
        self._parts.append(str(value))

    def breakable(self, sep=" "):
        self._parts.append(sep)

    def break_(self):
        self._parts.append("\n" + " " * self._indent)

    def pretty(self, obj):
        self._parts.append(pretty(obj))

    def begin_group(self, indent=0, open=""):
        self._stack.append(indent)
        self._indent += indent
        if open:
            self.text(open)

    def end_group(self, dedent=0, close=""):
        self._indent -= self._stack.pop() if self._stack else dedent
        if close:
            self.text(close)

    def group(self, indent=0, open="", close=""):
        printer = self

        class _Group:
            def __enter__(self):
                printer.begin_group(indent, open)

            def __exit__(self, *exc):
                printer.end_group(indent, close)

        return _Group()

    def indent(self, indent):
        printer = self

        class _Indent:
            def __enter__(self):
                printer._indent += indent

            def __exit__(self, *exc):
                printer._indent -= indent

        return _Indent()

    def flush(self):
        pass

    def getvalue(self):
        return "".join(self._parts)


_CONTAINERS = (dict, list, tuple, set, frozenset)


def pretty(obj):
    """``text/plain`` like IPython's pretty printer."""
    method = _real_method(obj, "_repr_pretty_")
    if method is not None:
        printer = _Printer()
        try:
            method(printer, False)
            return printer.getvalue()
        except Exception:
            pass
    try:
        if type(obj) in _CONTAINERS or (
            isinstance(obj, _CONTAINERS) and type(obj).__repr__ in (dict.__repr__, list.__repr__, tuple.__repr__)
        ):
            return pprint.pformat(obj, width=79, sort_dicts=False)
        return repr(obj)
    except Exception as error:
        return "<repr of %s failed: %s>" % (type(obj).__name__, error)


def _series_html(obj):
    """A pandas Series as its one-column frame's table (headed by its name),
    truncated like the Series' own repr."""
    pandas = sys.modules.get("pandas")
    if pandas is None or not isinstance(obj, pandas.Series):
        return None
    try:
        return obj.to_frame(name="" if obj.name is None else obj.name)._repr_html_()
    except Exception:
        _formatter_failed(media.TEXT_HTML)
        return None


def _figure_bundle(obj):
    figure_module = sys.modules.get("matplotlib.figure")
    if figure_module is None or not isinstance(obj, figure_module.Figure):
        return None
    try:
        return figure_data(obj, InlineBackend.figure_formats)
    except Exception:
        _formatter_failed("figure")
        return None


def print_figure(fig, fmt, **kwargs):
    """IPython's ``print_figure``: the figure's bytes, None when empty."""
    if not fig.axes and not getattr(fig, "lines", None):
        return None
    dpi = fig.dpi
    if fmt == "retina":
        dpi = dpi * 2
        fmt = "png"
    options = {
        "format": fmt,
        "facecolor": fig.get_facecolor(),
        "edgecolor": fig.get_edgecolor(),
        "dpi": dpi,
        "bbox_inches": "tight",
    }
    options.update(InlineBackend.print_figure_kwargs)
    options.update(kwargs)
    if fig.canvas is None:
        from matplotlib.backend_bases import FigureCanvasBase

        FigureCanvasBase(fig)
    buffer = BytesIO()
    fig.canvas.print_figure(buffer, **options)
    return buffer.getvalue()


def _png_size(data):
    if data[:8] == b"\x89PNG\r\n\x1a\n" and data[12:16] == b"IHDR":
        return struct.unpack(">ii", data[16:24])
    return None


def figure_data(fig, formats):
    """``(data, metadata)`` for a matplotlib figure in the given formats."""
    data, metadata = {}, {}
    for fmt in sorted(formats):
        fmt = fmt.lower()
        if fmt == "png":
            png = print_figure(fig, "png")
            if png:
                data[media.IMAGE_PNG] = png
        elif fmt in ("retina", "png2x"):
            png = print_figure(fig, "retina")
            if png:
                data[media.IMAGE_PNG] = png
                size = _png_size(png)
                if size:
                    metadata[media.IMAGE_PNG] = {"width": size[0] // 2, "height": size[1] // 2}
        elif fmt == "svg":
            svg = print_figure(fig, "svg")
            if svg:
                data[media.IMAGE_SVG_XML] = svg.decode("utf-8")
        elif fmt in ("jpg", "jpeg"):
            jpeg = print_figure(fig, "jpeg")
            if jpeg:
                data[media.IMAGE_JPEG] = jpeg
        elif fmt == "pdf":
            pdf = print_figure(fig, "pdf")
            if pdf:
                data[media.APPLICATION_PDF] = pdf
    if data:
        background = _needs_background(fig)
        if background:
            metadata["needs_background"] = background
    return data, metadata


def _needs_background(fig):
    """matplotlib-inline's hint: transparent figures with light or dark ticks."""
    try:
        from matplotlib import colors

        if colors.to_rgba(fig.get_facecolor())[3] >= 0.5:
            return None
        light = []
        for axes in fig.axes:
            for axis in (axes.xaxis, axes.yaxis):
                for label in axis.get_ticklabels():
                    r, g, b, _ = colors.to_rgba(label.get_color())
                    light.append(r * 0.299 + g * 0.587 + b * 0.114 > 0.5)
        if light and all(v == light[0] for v in light):
            return "dark" if light[0] else "light"
    except Exception:
        pass
    return None


def display(*objs, include=None, exclude=None, metadata=None, transient=None, display_id=None, raw=False, clear=False, **kwargs):
    """Displays objects in the running cell's output (IPython's ``display``)."""
    update = kwargs.pop("update", False)
    if transient is None:
        transient = {}
    else:
        transient = dict(transient)
    if display_id:
        if display_id is True:
            display_id = new_id()
        transient["display_id"] = display_id
    if update and "display_id" not in transient:
        raise TypeError("display_id required for update_display")
    if clear:
        clear_output(wait=True)
    for obj in objs:
        if raw:
            publish(obj, metadata, transient, update)
            continue
        data, md = format(obj, include, exclude)
        if not data:
            continue
        if metadata:
            md = _merge(md, metadata)
        publish(data, md, transient, update)
    if display_id:
        return DisplayHandle(display_id)
    return None


_print = builtins.print

# Types ``print`` writes as text without looking for a rich form.
_PLAIN = frozenset(
    (str, int, float, bool, complex, type(None), bytes, bytearray, list, tuple, dict, set, frozenset, range)
)

# Methods that may give an object a rich form.
_RICH_METHODS = ("_ipython_display_", "_repr_mimebundle_") + tuple(name for _, name in media.FORMATTERS)


def _rich_candidate(obj):
    """Whether ``print`` should format ``obj``: it has a ``_repr_*_`` method,
    displays itself, or is a matplotlib figure or pandas Series."""
    cls = type(obj)
    if cls in _PLAIN or isinstance(obj, type):
        return False
    for name in _RICH_METHODS:
        if hasattr(cls, name):
            return True
    for module, name in (("pandas", "Series"), ("matplotlib.figure", "Figure")):
        module = sys.modules.get(module)
        if module is not None and isinstance(obj, getattr(module, name)):
            return True
    return False


def _printed_figure(obj):
    """Keeps the inline backend from showing a printed figure again at the
    end of the cell."""
    backend = sys.modules.get("aiden_kernel.mpl_backend")
    figure_module = sys.modules.get("matplotlib.figure")
    if backend is not None and figure_module is not None and isinstance(obj, figure_module.Figure):
        backend.printed(obj)


@functools.wraps(_print)
def rich_print(*args, sep=" ", end="\n", file=None, flush=False):
    if (
        (file is None or file is sys.stdout)
        and sys.stdout is protocol.stdout
        and isinstance(sep, (str, type(None)))
        and isinstance(end, (str, type(None)))
        and any(_rich_candidate(arg) for arg in args)
    ):
        _print_rich(args, " " if sep is None else sep, "\n" if end is None else end, flush)
    else:
        _print(*args, sep=sep, end=end, file=file, flush=flush)


def _print_rich(args, sep, end, flush):
    """Runs of plain arguments as text joined by ``sep``, each rich argument
    as a display in between; a rich last argument takes the place of a
    ``\\n`` end."""
    stream = sys.stdout
    joined = False
    rich_last = False
    for arg in args:
        if _rich_candidate(arg):
            data, metadata = format(arg)
            if not data or len(data) > 1 or media.TEXT_PLAIN not in data:
                if data:
                    publish(data, metadata)
                    _printed_figure(arg)
                joined = False
                rich_last = True
                continue
        text = str(arg)
        stream.write(sep + text if joined else text)
        joined = True
        rich_last = False
    if end and not (rich_last and end == "\n"):
        stream.write(end)
    if flush:
        stream.flush()


def _merge(base, extra):
    merged = dict(base)
    for key, value in extra.items():
        if isinstance(value, dict) and isinstance(merged.get(key), dict):
            merged[key] = _merge(merged[key], value)
        else:
            merged[key] = value
    return merged


def update_display(obj, *, display_id, **kwargs):
    """Replaces what an earlier ``display(..., display_id=...)`` showed."""
    kwargs["update"] = True
    display(obj, display_id=display_id, **kwargs)


def clear_output(wait=False):
    """Clears the running cell's output, now or just before the next one."""
    flush_streams()
    protocol.send({"type": "clear", "id": protocol.parent, "wait": bool(wait)})


def set_next_input(text, replace=False):
    """Puts ``text`` in a new cell below the running one, or (``replace``)
    makes it the running cell's source (IPython's ``set_next_input``)."""
    flush_streams()
    protocol.send({"type": "set_input", "id": protocol.parent, "text": str(text), "replace": bool(replace)})


def publish_display_data(data, metadata=None, source=None, *, transient=None, **kwargs):
    """IPython's ``publish_display_data``."""
    publish(data, metadata, transient, kwargs.get("update", False))


class DisplayHandle:
    """A display that can be updated later (``display(..., display_id=True)``)."""

    def __init__(self, display_id=None):
        if display_id is None:
            display_id = new_id()
        self.display_id = display_id

    def __repr__(self):
        return "<%s display_id=%s>" % (type(self).__name__, self.display_id)

    def display(self, obj, **kwargs):
        display(obj, display_id=self.display_id, **kwargs)

    def update(self, obj, **kwargs):
        update_display(obj, display_id=self.display_id, **kwargs)
