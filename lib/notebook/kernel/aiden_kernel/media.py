"""Media representations for Aiden's stdlib-only Jupyter kernel."""

import base64
import json
import mimetypes

from ._wire import (
    APPLICATION_JAVASCRIPT, APPLICATION_JSON, APPLICATION_PDF, AUDIO_WAV,
    IMAGE_GIF, IMAGE_JPEG, IMAGE_PNG, IMAGE_SVG_XML, IMAGE_WEBP,
    TEXT_CSS, TEXT_HTML, TEXT_LATEX, TEXT_MARKDOWN, TEXT_PLAIN, TEXT_X_PYTHON,
    VIDEO_MP4,
)

# IPython's formatter order (the frontend ranks the resulting representations).
FORMATTERS = (
    (TEXT_HTML, "_repr_html_"), (TEXT_MARKDOWN, "_repr_markdown_"),
    (IMAGE_SVG_XML, "_repr_svg_"), (IMAGE_PNG, "_repr_png_"),
    (IMAGE_JPEG, "_repr_jpeg_"), (TEXT_LATEX, "_repr_latex_"),
    (APPLICATION_JSON, "_repr_json_"), (APPLICATION_JAVASCRIPT, "_repr_javascript_"),
    (APPLICATION_PDF, "_repr_pdf_"),
)
EMBEDDED_IMAGES = {"png": IMAGE_PNG, "jpeg": IMAGE_JPEG, "gif": IMAGE_GIF, "webp": IMAGE_WEBP}


def normalize(data):
    """Keep the offered keys, with binary bytes encoded, JSON values preserved and lines joined."""
    out = {}
    for key, value in (data or {}).items():
        if value is None:
            continue
        key = str(key)
        essence = key.partition(";")[0].strip().lower()
        family, _, subtype = essence.partition("/")
        if essence == APPLICATION_PDF or (family == "image" and subtype and essence != IMAGE_SVG_XML):
            if isinstance(value, (bytes, bytearray, memoryview)):
                value = base64.b64encode(value).decode("ascii")
            value = str(value)
        elif essence == APPLICATION_JSON or subtype.endswith("+json"):
            if isinstance(value, (bytes, bytearray)):
                value = value.decode("utf-8", "replace")
            if isinstance(value, str):
                try:
                    value = json.loads(value)
                except ValueError:
                    pass
        elif isinstance(value, (bytes, bytearray)):
            value = value.decode("utf-8", "replace")
        elif isinstance(value, (list, tuple)) and all(isinstance(v, str) for v in value):
            value = "".join(value)
        out[key] = value
    return out


def image_format(data, ext, requested):
    """IPython's explicit format override, then signature, then filename hint."""
    if requested is not None:
        if isinstance(requested, str):
            requested = requested.lower()
            return "jpeg" if requested == "jpg" else requested
        return requested
    if isinstance(data, bytes):
        if data.startswith(b"\x89PNG\r\n\x1a\n"):
            return "png"
        if data.startswith(b"\xff\xd8\xff"):
            return "jpeg"
        if data.startswith((b"GIF87a", b"GIF89a")):
            return "gif"
        if data.startswith(b"RIFF") and data[8:12] == b"WEBP":
            return "webp"
    if ext == "jpg":
        return "jpeg"
    return ext if ext in EMBEDDED_IMAGES else "png"


def audio_type(path):
    return (path and mimetypes.guess_type(path)[0]) or AUDIO_WAV


def video_type(requested, path):
    return requested or (path and mimetypes.guess_type(path)[0]) or VIDEO_MP4
