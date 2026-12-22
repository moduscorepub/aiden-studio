"""``IPython.display`` without IPython.

When IPython is not importable, ``install`` registers small ``IPython``,
``IPython.display``, ``IPython.core``, ``IPython.core.display``,
``IPython.core.display_functions`` and ``IPython.core.getipython`` modules
carrying IPython's display classes and functions (``get_ipython()`` returns
None, as it does outside an IPython shell). When IPython is importable, an
import hook routes its display functions to ours instead.
"""

import base64
import html
import importlib.machinery
import importlib.util
import io
import json
import os
import struct
import sys
import types
import wave
from copy import deepcopy

from aiden_kernel import display as _display
from aiden_kernel import media

display = _display.display
update_display = _display.update_display
clear_output = _display.clear_output
publish_display_data = _display.publish_display_data
DisplayHandle = _display.DisplayHandle


def get_ipython():
    """None: there is no IPython shell."""
    return None


def _safe_exists(path):
    try:
        return os.path.exists(path)
    except (ValueError, TypeError, OSError):
        return False


class DisplayObject:
    """Data shown by a rich representation (IPython's ``DisplayObject``)."""

    _read_flags = "r"
    _show_mem_addr = False
    metadata = None

    def __init__(self, data=None, url=None, filename=None, metadata=None):
        if isinstance(data, os.PathLike):
            data = os.fspath(data)
        if data is not None and isinstance(data, str):
            if data.startswith("http") and url is None:
                url = data
                data = None
            elif _safe_exists(data) and filename is None:
                filename = data
                data = None
        self.url = url
        self.filename = filename
        self.metadata = {} if metadata is None else metadata
        self.data = data
        self.reload()
        self._check_data()

    def __repr__(self):
        if not self._show_mem_addr:
            cls = self.__class__
            return "<%s.%s object>" % (cls.__module__, cls.__name__)
        return object.__repr__(self)

    def _check_data(self):
        pass

    def _data_and_metadata(self):
        if self.metadata:
            return self.data, deepcopy(self.metadata)
        return self.data

    def reload(self):
        """Reloads the data from the file or URL it came from."""
        if self.filename is not None:
            encoding = None if "b" in self._read_flags else "utf-8"
            with open(self.filename, self._read_flags, encoding=encoding) as f:
                self.data = f.read()
        elif self.url is not None:
            from urllib.request import urlopen

            with urlopen(self.url) as response:
                data = response.read()
                charset = response.headers.get_content_charset()
            if "b" not in self._read_flags:
                data = data.decode(charset or "utf-8", "replace")
            self.data = data


class TextDisplayObject(DisplayObject):
    """A display object whose data is text."""

    def _check_data(self):
        if self.data is not None and not isinstance(self.data, str):
            raise TypeError("%s expects text, not %r" % (self.__class__.__name__, self.data))


class Pretty(TextDisplayObject):
    """Plain text shown as is."""

    def _repr_pretty_(self, pp, cycle):
        return pp.text(self.data)


class HTML(TextDisplayObject):
    """HTML."""

    def __init__(self, data=None, url=None, filename=None, metadata=None):
        if isinstance(data, (list, tuple)):
            data = "".join(data)
        super().__init__(data=data, url=url, filename=filename, metadata=metadata)

    def _repr_html_(self):
        return self._data_and_metadata()

    def __html__(self):
        return self._repr_html_()


class Markdown(TextDisplayObject):
    """Markdown."""

    def _repr_markdown_(self):
        return self._data_and_metadata()


class Math(TextDisplayObject):
    """A LaTeX math expression."""

    def _repr_latex_(self):
        text = r"$\displaystyle %s$" % self.data.strip("$")
        if self.metadata:
            return text, deepcopy(self.metadata)
        return text


class Latex(TextDisplayObject):
    """LaTeX."""

    def _repr_latex_(self):
        return self._data_and_metadata()


class SVG(DisplayObject):
    """An SVG image."""

    _read_flags = "rb"

    def _check_data(self):
        if isinstance(self.data, bytes):
            self.data = self.data.decode("utf-8", "replace")
        if isinstance(self.data, str):
            start = self.data.find("<svg")
            if start > 0:
                self.data = self.data[start:]

    def _repr_svg_(self):
        return self._data_and_metadata()


class ProgressBar(DisplayObject):
    """A progress bar updated in place by iterating it."""

    def __init__(self, total):
        self.total = total
        self._progress = 0
        self.html_width = "60ex"
        self.text_width = 60
        self._display_id = _display.new_id()

    def __repr__(self):
        fraction = self.progress / self.total if self.total else 0
        filled = "=" * int(round(fraction * self.text_width))
        return "[{}{}] {}/{}".format(filled, " " * (self.text_width - len(filled)), self.progress, self.total)

    def _repr_html_(self):
        return "<progress style='width:{}' max='{}' value='{}'></progress>".format(
            self.html_width, self.total, self.progress
        )

    def display(self):
        display(self, display_id=self._display_id)

    def update(self):
        display(self, display_id=self._display_id, update=True)

    @property
    def progress(self):
        return self._progress

    @progress.setter
    def progress(self, value):
        self._progress = value
        self.update()

    def __iter__(self):
        self.display()
        self._progress = -1
        return self

    def __next__(self):
        self.progress += 1
        if self.progress < self.total:
            return self.progress
        raise StopIteration()


class JSON(DisplayObject):
    """A JSON tree."""

    def __init__(self, data=None, url=None, filename=None, expanded=False, metadata=None, root="root", **kwargs):
        self.metadata = {"expanded": expanded, "root": root}
        if metadata:
            self.metadata.update(metadata)
        if kwargs:
            self.metadata.update(kwargs)
        super().__init__(data=data, url=url, filename=filename)

    def _check_data(self):
        if self.data is not None and not isinstance(self.data, (dict, list)):
            raise TypeError("%s expects JSONable dict or list, not %r" % (self.__class__.__name__, self.data))

    @property
    def data(self):
        return self._data

    @data.setter
    def data(self, data):
        if isinstance(data, os.PathLike):
            data = os.fspath(data)
        if isinstance(data, str):
            if self.filename is None and self.url is None:
                data = json.loads(data)
        self._data = data

    def reload(self):
        super().reload()
        if isinstance(self._data, (str, bytes)):
            self._data = json.loads(self._data)

    def _data_and_metadata(self):
        return self.data, self.metadata

    def _repr_json_(self):
        return self._data_and_metadata()


class Javascript(TextDisplayObject):
    """JavaScript run in the output, optionally after loading libraries."""

    def __init__(self, data=None, url=None, filename=None, lib=None, css=None):
        if isinstance(lib, str):
            lib = [lib]
        elif lib is None:
            lib = []
        if isinstance(css, str):
            css = [css]
        elif css is None:
            css = []
        self.lib = lib
        self.css = css
        super().__init__(data=data, url=url, filename=filename)

    def _repr_javascript_(self):
        result = ""
        for css in self.css:
            result += 'var link = document.createElement("link"); link.rel = "stylesheet"; link.type = "%s"; link.href = "%s"; document.head.appendChild(link);\n' % (media.TEXT_CSS, css)
        if self.lib:
            loads = ""
            for lib in self.lib:
                loads += "await new Promise(function (resolve) { var s = document.createElement('script'); s.src = %s; s.onload = resolve; document.head.appendChild(s); });\n" % json.dumps(lib)
            result += "(async function () {\n%s%s\n})();\n" % (loads, self.data or "")
        else:
            result += self.data or ""
        return result


def _image_size(data, fmt):
    """Pixel size of PNG, JPEG, GIF or WebP data."""
    try:
        if fmt == "png" and data[12:16] == b"IHDR":
            return struct.unpack(">ii", data[16:24])
        if fmt == "gif" and len(data) >= 10:
            return struct.unpack("<HH", data[6:10])
        if fmt == "webp" and data[12:16] == b"VP8X":
            width = int.from_bytes(data[24:27], "little") + 1
            height = int.from_bytes(data[27:30], "little") + 1
            return width, height
        if fmt == "jpeg":
            index = 2
            while index < len(data):
                while data[index] == 0xFF:
                    index += 1
                marker = data[index]
                index += 1
                if 0xC0 <= marker <= 0xCF and marker not in (0xC4, 0xC8, 0xCC):
                    height, width = struct.unpack(">HH", data[index + 3:index + 7])
                    return width, height
                index += struct.unpack(">H", data[index:index + 2])[0]
    except (struct.error, IndexError):
        pass
    return None


class Image(DisplayObject):
    """An image: PNG, JPEG, GIF or WebP, embedded or by URL."""

    _read_flags = "rb"

    def __init__(self, data=None, url=None, filename=None, format=None, embed=None, width=None, height=None, retina=False, unconfined=False, metadata=None, alt=None):
        if isinstance(data, os.PathLike):
            data = os.fspath(data)
        if filename is not None:
            ext = self._find_ext(filename)
        elif url is not None:
            ext = self._find_ext(url)
        elif data is None:
            raise ValueError("No image data found. Expecting filename, url, or data.")
        elif isinstance(data, str) and (data.startswith("http") or _safe_exists(data)):
            ext = self._find_ext(data)
        else:
            ext = None
        self._format_hint = format
        self._ext_hint = ext
        self.format = media.image_format(None, ext, format)
        self.embed = embed if embed is not None else (url is None and not (isinstance(data, str) and data.startswith("http")))
        if self.embed and self.format not in media.EMBEDDED_IMAGES:
            raise ValueError("Cannot embed the '%s' image format" % self.format)
        self.width = width
        self.height = height
        self.retina = retina
        self.unconfined = unconfined
        self.alt = alt
        super().__init__(data=data, url=url, filename=filename, metadata=metadata)
        if self.width is None and self.metadata.get("width", {}):
            self.width = self.metadata["width"]
        if self.height is None and self.metadata.get("height", {}):
            self.height = self.metadata["height"]
        if self.alt is None and self.metadata.get("alt", {}):
            self.alt = self.metadata["alt"]
        if retina:
            self._retina_shape()

    @staticmethod
    def _find_ext(path):
        base, ext = os.path.splitext(path)
        return ext[1:].lower() if ext else base.lower()

    def _retina_shape(self):
        if not isinstance(self.data, bytes):
            return
        size = _image_size(self.data, self.format)
        if size:
            self.width = size[0] // 2
            self.height = size[1] // 2

    def reload(self):
        if self.embed:
            super().reload()
            self.format = media.image_format(self.data, self._ext_hint, self._format_hint)
            self._mimetype = media.EMBEDDED_IMAGES[self.format]
            if self.retina:
                self._retina_shape()

    def _repr_html_(self):
        if not self.embed:
            width = ' width="%d"' % self.width if self.width else ""
            height = ' height="%d"' % self.height if self.height else ""
            klass = ' class="unconfined"' if self.unconfined else ""
            alt = ' alt="%s"' % html.escape(self.alt) if self.alt else ""
            return '<img src="%s"%s%s%s%s/>' % (html.escape(self.url or ""), width, height, klass, alt)
        return None

    def _repr_mimebundle_(self, include=None, exclude=None):
        if not self.embed:
            return {media.TEXT_HTML: self._repr_html_()}
        data = self.data
        # Text data is taken to be base64 already.
        encoded = data if isinstance(data, str) else base64.b64encode(data).decode("ascii")
        metadata = {}
        if self.width:
            metadata["width"] = self.width
        if self.height:
            metadata["height"] = self.height
        if self.unconfined:
            metadata["unconfined"] = self.unconfined
        if self.alt:
            metadata["alt"] = self.alt
        bundle = {self._mimetype: encoded, media.TEXT_PLAIN: "<IPython.core.display.Image object>"}
        if metadata:
            return bundle, {self._mimetype: metadata}
        return bundle

    def _repr_png_(self):
        if self.embed and self.format == "png":
            return self.data
        return None

    def _repr_jpeg_(self):
        if self.embed and self.format == "jpeg":
            return self.data
        return None


class IFrame:
    """An embedded page."""

    iframe = """
        <iframe
            width="{width}"
            height="{height}"
            src="{src}{params}"
            frameborder="0"
            allowfullscreen
            {extras}
        ></iframe>
        """

    def __init__(self, src, width, height, extras=None, **kwargs):
        self.src = src
        self.width = width
        self.height = height
        self.extras = list(extras or [])
        self.params = kwargs

    def _repr_html_(self):
        from urllib.parse import urlencode

        params = "?" + urlencode(self.params) if self.params else ""
        return self.iframe.format(src=self.src, width=self.width, height=self.height, params=params, extras=" ".join(self.extras))


class YouTubeVideo(IFrame):
    """A YouTube video by id."""

    def __init__(self, id, width=400, height=300, allow_autoplay=False, **kwargs):
        self.id = id
        src = "https://www.youtube.com/embed/{0}".format(id)
        if allow_autoplay:
            kwargs.update(autoplay=1)
        super().__init__(src, width, height, extras=['allow="autoplay"'] if allow_autoplay else None, **kwargs)


class FileLink:
    """A link to a local file."""

    html_link_str = "<a href='%s' target='_blank'>%s</a>"

    def __init__(self, path, url_prefix="", result_html_prefix="", result_html_suffix="<br>"):
        if os.path.isdir(path):
            raise ValueError("Cannot display a directory using FileLink. Use FileLinks to display '%s'." % path)
        self.path = os.fsdecode(path)
        self.url_prefix = url_prefix
        self.result_html_prefix = result_html_prefix
        self.result_html_suffix = result_html_suffix

    def _format_path(self):
        fp = "".join([self.url_prefix, html.escape(self.path)])
        return "".join([self.result_html_prefix, self.html_link_str % (fp, html.escape(self.path, quote=False)), self.result_html_suffix])

    def _repr_html_(self):
        if not os.path.exists(self.path):
            return (
                "Path (<tt>%s</tt>) doesn't exist. It may still be in the process of being generated, or you may have the incorrect path."
                % html.escape(self.path)
            )
        return self._format_path()

    def __repr__(self):
        return os.path.abspath(self.path)


class FileLinks(FileLink):
    """Links to every file under a directory."""

    def __init__(self, path, url_prefix="", included_suffixes=None, result_html_prefix="", result_html_suffix="<br>", recursive=True):
        if os.path.isfile(path):
            raise ValueError("Cannot display a file using FileLinks. Use FileLink to display '%s'." % path)
        self.included_suffixes = included_suffixes
        self.recursive = recursive
        self.path = os.fsdecode(path)
        self.url_prefix = url_prefix
        self.result_html_prefix = result_html_prefix
        self.result_html_suffix = result_html_suffix

    def _files(self):
        for root, dirs, files in os.walk(self.path):
            dirs.sort()
            yield root, sorted(
                f for f in files if not self.included_suffixes or os.path.splitext(f)[1] in self.included_suffixes
            )
            if not self.recursive:
                break

    def _repr_html_(self):
        parts = []
        for root, files in self._files():
            parts.append("%s/<br>" % html.escape(root))
            for name in files:
                path = os.path.join(root, name)
                parts.append("&nbsp;&nbsp;" + self.html_link_str % (self.url_prefix + html.escape(path), html.escape(name)) + "<br>")
        return "\n".join(parts)

    def __repr__(self):
        lines = []
        for root, files in self._files():
            lines.append("%s/" % root)
            lines.extend("  %s" % name for name in files)
        return "\n".join(lines)


def _wav(data, rate, normalize):
    """Little-endian 16-bit PCM WAV bytes from samples (channels × frames or frames)."""
    try:
        import numpy as np

        array = np.asarray(data, dtype=float)
        if array.ndim == 1:
            channels = 1
        elif array.ndim == 2:
            channels = array.shape[0]
            array = array.T.ravel()
        else:
            raise ValueError("encoding of stereo PCM signals are unsupported")
        peak = float(np.max(np.abs(array))) if array.size else 0.0
        scale = 1.0 / peak if normalize and peak else 1.0
        samples = (array * scale * 32767).clip(-32767, 32767).astype("<h").tobytes()
    except ImportError:
        rows = list(data)
        if rows and isinstance(rows[0], (list, tuple)):
            channels = len(rows)
            flat = [v for frame in zip(*rows) for v in frame]
        else:
            channels = 1
            flat = [float(v) for v in rows]
        peak = max((abs(v) for v in flat), default=0.0)
        scale = 1.0 / peak if normalize and peak else 1.0
        samples = b"".join(struct.pack("<h", int(max(-32767, min(32767, v * scale * 32767)))) for v in flat)
    out = io.BytesIO()
    with wave.open(out, "wb") as w:
        w.setnchannels(channels)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(samples)
    return out.getvalue()


class Audio(DisplayObject):
    """An audio player (``<audio>``), embedded or by URL."""

    _read_flags = "rb"

    def __init__(self, data=None, filename=None, url=None, embed=None, rate=None, autoplay=False, normalize=True, *, element_id=None):
        if filename is None and url is None and data is None:
            raise ValueError("No audio data found. Expecting filename, url, or data.")
        if embed is False and url is None:
            raise ValueError("No url found. Expecting url when embed=False")
        self.embed = embed if embed is not None else url is None
        self.autoplay = autoplay
        self.element_id = element_id
        super().__init__(data=data, url=url, filename=filename)
        if self.data is not None and not isinstance(self.data, bytes):
            if rate is None:
                raise ValueError("rate must be specified when data is a numpy array or list of audio samples.")
            self.data = _wav(data, rate, normalize)
        self.mimetype = media.audio_type(self.filename or (self.url if not self.embed else None))

    def reload(self):
        if self.embed:
            super().reload()

    def _repr_html_(self):
        autoplay = 'autoplay="autoplay"' if self.autoplay else ""
        element_id = 'id="%s"' % self.element_id if self.element_id else ""
        if self.embed and self.data is not None:
            src = "data:%s;base64,%s" % (self.mimetype, base64.b64encode(self.data).decode("ascii"))
        else:
            src = self.url
        return (
            '<audio %s controls="controls" %s>\n<source src="%s" type="%s" />\nYour browser does not support the audio element.\n</audio>'
            % (element_id, autoplay, html.escape(src or ""), self.mimetype)
        )


class Video(DisplayObject):
    """A video player (``<video>``), embedded or by URL."""

    def __init__(self, data=None, url=None, filename=None, embed=False, mimetype=None, width=None, height=None, html_attributes="controls"):
        if isinstance(data, os.PathLike):
            data = os.fspath(data)
        if url is None and isinstance(data, str) and data.startswith(("http:", "https:")):
            url = data
            data = None
        elif isinstance(data, str) and _safe_exists(data):
            filename = data
            data = None
        if data and not embed:
            raise ValueError("To embed videos, you must pass embed=True (this may make your notebook files huge)")
        self.mimetype = mimetype
        self.embed = embed
        self.width = width
        self.height = height
        self.html_attributes = html_attributes
        super().__init__(data=data, url=url, filename=filename)

    def reload(self):
        pass

    def _repr_html_(self):
        width = ' width="%d"' % self.width if self.width else ""
        height = ' height="%d"' % self.height if self.height else ""
        if not self.embed:
            src = self.url or self.filename
            return '<video src="%s" %s%s%s>\n      Your browser does not support the <code>video</code> element.\n    </video>' % (
                html.escape(src or ""), self.html_attributes, width, height
            )
        mimetype = media.video_type(self.mimetype, self.filename)
        if self.filename is not None:
            with open(self.filename, "rb") as f:
                video = f.read()
        else:
            video = self.data
        if isinstance(video, str):
            b64 = video
        else:
            b64 = base64.b64encode(video).decode("ascii")
        return '<video %s%s%s>\n <source src="data:%s;base64,%s" type="%s">\n Your browser does not support the video tag.\n </video>' % (
            self.html_attributes, width, height, mimetype, b64, mimetype
        )


class Code(TextDisplayObject):
    """Source code shown monospaced."""

    def __init__(self, data=None, url=None, filename=None, language=None):
        self.language = language
        super().__init__(data=data, url=url, filename=filename)

    def _repr_html_(self):
        language = ' class="language-%s"' % html.escape(self.language) if self.language else ""
        return "<pre><code%s>%s</code></pre>" % (language, html.escape(self.data or ""))

    def _repr_markdown_(self):
        return "```%s\n%s\n```" % (self.language or "", self.data or "")

    def _repr_pretty_(self, pp, cycle):
        pp.text(self.data or "")


def _display_mime(mime, objs, raw=False, metadata=None):
    if metadata:
        metadata = {mime: metadata}
    if raw:
        for obj in objs:
            publish_display_data({mime: obj}, metadata)
    else:
        display(*objs, metadata=metadata, include=[mime])


def display_pretty(*objs, **kwargs):
    """Displays the ``text/plain`` representation."""
    _display_mime(media.TEXT_PLAIN, objs, **kwargs)


def display_html(*objs, **kwargs):
    """Displays the HTML representation (``raw=True``: objs are HTML)."""
    _display_mime(media.TEXT_HTML, objs, **kwargs)


def display_markdown(*objs, **kwargs):
    """Displays the Markdown representation."""
    _display_mime(media.TEXT_MARKDOWN, objs, **kwargs)


def display_svg(*objs, **kwargs):
    """Displays the SVG representation."""
    _display_mime(media.IMAGE_SVG_XML, objs, **kwargs)


def display_png(*objs, **kwargs):
    """Displays the PNG representation."""
    _display_mime(media.IMAGE_PNG, objs, **kwargs)


def display_jpeg(*objs, **kwargs):
    """Displays the JPEG representation."""
    _display_mime(media.IMAGE_JPEG, objs, **kwargs)


def display_latex(*objs, **kwargs):
    """Displays the LaTeX representation."""
    _display_mime(media.TEXT_LATEX, objs, **kwargs)


def display_json(*objs, **kwargs):
    """Displays the JSON representation."""
    _display_mime(media.APPLICATION_JSON, objs, **kwargs)


def display_javascript(*objs, **kwargs):
    """Displays the JavaScript representation."""
    _display_mime(media.APPLICATION_JAVASCRIPT, objs, **kwargs)


def display_pdf(*objs, **kwargs):
    """Displays the PDF representation."""
    _display_mime(media.APPLICATION_PDF, objs, **kwargs)


def set_matplotlib_formats(*formats, **kwargs):
    """Sets the inline backend's figure formats (``'png'``, ``'retina'``, ``'svg'``…)."""
    _display.InlineBackend.figure_formats = set(formats) or {"png"}
    if kwargs:
        _display.InlineBackend.print_figure_kwargs = dict(_display.InlineBackend.print_figure_kwargs, **kwargs)


def set_matplotlib_close(close=True):
    """Whether figures close after each cell shows them."""
    _display.InlineBackend.close_figures = bool(close)


_EXPORTS = (
    "display", "update_display", "clear_output", "publish_display_data", "DisplayHandle",
    "DisplayObject", "TextDisplayObject", "Pretty", "HTML", "Markdown", "Math", "Latex", "SVG",
    "ProgressBar", "JSON", "Javascript", "Image", "IFrame", "YouTubeVideo", "FileLink",
    "FileLinks", "Audio", "Video", "Code", "display_pretty", "display_html", "display_markdown",
    "display_svg", "display_png", "display_jpeg", "display_latex", "display_json",
    "display_javascript", "display_pdf", "set_matplotlib_formats", "set_matplotlib_close",
)

_FUNCTIONS = ("display", "update_display", "clear_output", "publish_display_data", "DisplayHandle")


def _module(name, attrs, package=False):
    module = types.ModuleType(name)
    module.__spec__ = importlib.machinery.ModuleSpec(name, None, is_package=package)
    module.__loader__ = None
    if package:
        module.__path__ = []
    for attr in attrs:
        setattr(module, attr, globals()[attr])
    module.__all__ = list(attrs)
    sys.modules[name] = module
    return module


def install():
    """Installs the shim or the routing hook (see the module doc)."""
    try:
        real = importlib.util.find_spec("IPython") is not None
    except (ImportError, ValueError):
        real = False
    if real:
        sys.meta_path.insert(0, _Hook())
        return
    root = _module("IPython", ("get_ipython",), package=True)
    root.__version__ = "0+aiden"
    root.version_info = (0, 0, 0, "aiden")
    core = _module("IPython.core", (), package=True)
    functions = _module("IPython.core.display_functions", _FUNCTIONS)
    core_display = _module("IPython.core.display", _EXPORTS)
    getipython = _module("IPython.core.getipython", ("get_ipython",))
    shown = _module("IPython.display", _EXPORTS)
    root.core = core
    root.display = shown
    core.display_functions = functions
    core.display = core_display
    core.getipython = getipython


# Reprs (the text/plain of every display) name the classes as IPython does.
for _name in _EXPORTS:
    _value = globals()[_name]
    if isinstance(_value, type) and _value.__module__ == __name__:
        _value.__module__ = "IPython.core.display"
del _name, _value


class _Loader:
    """Runs the real loader, then points the module's display functions at ours."""

    def __init__(self, loader):
        self._loader = loader

    def __getattr__(self, name):
        return getattr(self._loader, name)

    def create_module(self, spec):
        return self._loader.create_module(spec)

    def exec_module(self, module):
        self._loader.exec_module(module)
        for name in _FUNCTIONS[:4]:
            if hasattr(module, name):
                setattr(module, name, globals()[name])


class _Hook:
    """A meta path finder wrapping the loaders of IPython's display modules."""

    TARGETS = ("IPython.core.display_functions", "IPython.display")

    def find_spec(self, fullname, path, target=None):
        if fullname not in self.TARGETS:
            return None
        for finder in sys.meta_path:
            if finder is self:
                continue
            find = getattr(finder, "find_spec", None)
            if find is None:
                continue
            spec = find(fullname, path, target)
            if spec is not None:
                break
        else:
            return None
        if spec.loader is not None:
            spec.loader = _Loader(spec.loader)
        return spec
