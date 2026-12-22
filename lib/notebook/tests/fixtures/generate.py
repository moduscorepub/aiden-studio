"""Regenerates the notebook fixtures the `aiden-notebook` tests compare against.

Run with a Python that has nbformat 5.10, nbconvert 7, pandas and matplotlib:

    JUPYTER_PATH=/opt/homebrew/share/jupyter \
        /opt/homebrew/bin/python3 crates/notebook/tests/fixtures/generate.py

(`JUPYTER_PATH` points nbconvert at its templates when Homebrew installed them
outside the interpreter's prefix.)

Writes, next to this script:

- `varied.in.ipynb`: a hand-made nbformat 4.4 notebook in an unusual layout
  (unsorted keys, ASCII escapes, joined and split text, no cell ids) holding
  every cell kind and output kind.
- `varied.ipynb`: what Jupyter writes for it (`nbformat.writes` after the 4.5
  upgrade that assigns cell ids).
- `v3.in.ipynb` / `v3.ipynb`: an nbformat 3 notebook and its upgrade.
- `varied.py`, `varied.md` (+ `varied.md.files`, the extracted file names):
  nbconvert's Python and Markdown exports of `varied.ipynb`.
- `pandas.html`, `pandas-repr.html`, `styler.html`: real pandas HTML.
"""

import base64
import json
import os
import random
import struct
import zlib

import nbformat
import pandas as pd

HERE = os.path.dirname(os.path.abspath(__file__))


def path(name):
    return os.path.join(HERE, name)


def save(name, text):
    with open(path(name), "w", encoding="utf-8", newline="") as f:
        f.write(text)


def png(width, height):
    """A tiny real RGB PNG."""
    raw = b"".join(
        b"\x00" + bytes(c for x in range(width) for c in (x * 60 % 256, y * 60 % 256, 128))
        for y in range(height)
    )

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )


df = pd.DataFrame(
    {"name": ["alpha", "beta & <gamma>", "δέλτα"], "value": [1.5, -2.25, 1e-05], "n": [1, 2, 3]},
    index=pd.Index(["a", "b", "c"], name="key"),
)
table_html = df.to_html()
repr_html = df._repr_html_()
styler_html = df.style.background_gradient(subset=["n"]).format(precision=2).set_caption("Styled").to_html()
save("pandas.html", table_html)
save("pandas-repr.html", repr_html)
save("styler.html", styler_html)

png_b64 = base64.b64encode(png(4, 3)).decode("ascii")
attachment_b64 = base64.b64encode(png(2, 2)).decode("ascii")
svg = (
    '<?xml version="1.0" encoding="utf-8"?>\n'
    '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20">\n'
    ' <rect width="40" height="20" fill="#3a7"/>\n'
    " <text x=\"4\" y=\"14\">Σ ok</text>\n"
    "</svg>\n"
)
traceback = [
    "\x1b[31m---------------------------------------------------------------------------\x1b[39m",
    "\x1b[31mZeroDivisionError\x1b[39m                         Traceback (most recent call last)",
    "\x1b[36mCell\x1b[39m\x1b[36m \x1b[39m\x1b[32mIn[3]\x1b[39m\x1b[32m, line 2\x1b[39m\n\x1b[32m      1\x1b[39m x = \x1b[32m1\x1b[39m\n\x1b[32m----> \x1b[39m\x1b[32m2\x1b[39m \x1b[43mx\x1b[49m\x1b[43m \x1b[49m\x1b[43m/\x1b[49m\x1b[43m \x1b[49m\x1b[32m0\x1b[39m\n",
    "\x1b[31mZeroDivisionError\x1b[39m: division by zero",
]

varied = {
    "nbformat_minor": 4,
    "nbformat": 4,
    "metadata": {
        "language_info": {
            "version": "3.14.0",
            "name": "python",
            "codemirror_mode": {"version": 3, "name": "ipython"},
            "file_extension": ".py",
            "mimetype": "text/x-python",
            "pygments_lexer": "ipython3",
            "nbconvert_exporter": "python",
        },
        "kernelspec": {"name": "python3", "language": "python", "display_name": "Python 3 (ipykernel)"},
        "zz_custom": {
            "numbers": [1, -1, 0.1, 1e-05, 1e16, 1e15, 2.5e-300, 3.0, -0.0, 9223372036854775808, 123456789.125],
            "nested": {"b": {"z": None, "a": [True, False, {}, []]}, "a": "é \u2028 x"},
            "empty": {},
        },
        "orig_nbformat": 3,
        "signature": "sha256:dropped",
    },
    "cells": [
        {
            "source": ["# Title ✨\n", "\n", "Some *markdown* with ![pic](attachment:pic.png) and émoji 🧪.\n", "Line with tab\there"],
            "metadata": {"tags": ["intro", "z"], "jp-MarkdownHeadingCollapsed": True},
            "cell_type": "markdown",
            "attachments": {"pic.png": {"image/png": [attachment_b64[:20] + "\n", attachment_b64[20:]]}},
        },
        {
            "cell_type": "code",
            "execution_count": 1,
            "metadata": {"trusted": True, "collapsed": False, "scrolled": True, "jupyter": {"source_hidden": False, "outputs_hidden": False}},
            "source": "import sys\nfor i in range(3):\n    print(i)\nprint('err', file=sys.stderr)",
            "outputs": [
                {"output_type": "stream", "name": "stdout", "text": ["0\n", "1\n", "2\n"]},
                {"name": "stderr", "output_type": "stream", "text": "err\n"},
            ],
        },
        {
            "cell_type": "code",
            "execution_count": 2,
            "metadata": {},
            "source": ["df  # the table\n", "crlf\r\n", "lone\rcr"],
            "outputs": [
                {
                    "output_type": "execute_result",
                    "execution_count": 2,
                    "metadata": {},
                    "data": {"text/plain": repr(df), "text/html": repr_html},
                }
            ],
        },
        {
            "cell_type": "code",
            "execution_count": 3,
            "metadata": {"tags": []},
            "source": "x = 1\nx / 0\n",
            "outputs": [
                {"output_type": "error", "ename": "ZeroDivisionError", "evalue": "division by zero", "traceback": traceback}
            ],
        },
        {
            "cell_type": "code",
            "execution_count": 4,
            "metadata": {},
            "source": "display(fig)\ndisplay(svg)\ndisplay(data)\n",
            "outputs": [
                {
                    "output_type": "display_data",
                    "metadata": {"image/png": {"width": 400, "height": 300}, "needs_background": "light"},
                    "data": {"text/plain": ["<Figure size 640x480 with 1 Axes>"], "image/png": png_b64},
                },
                {"output_type": "display_data", "metadata": {}, "data": {"image/svg+xml": svg, "text/plain": "<SVG>"}},
                {
                    "output_type": "display_data",
                    "metadata": {"application/json": {"expanded": False, "root": "root"}},
                    "data": {
                        "application/json": {"z": [1, 2, {"y": "multi\nline"}], "a": None, "m": "text\nhere"},
                        "application/vnd.custom+json": ["not", "joined\n", "kept"],
                        "text/plain": "<IPython.core.display.JSON object>",
                    },
                },
                {
                    "output_type": "display_data",
                    "metadata": {},
                    "data": {
                        "text/latex": "$$\n\\int_0^1 x\\,dx\n$$",
                        "text/markdown": "**bold** result\n\n- item",
                        "application/javascript": "console.log(1);\nconsole.log(2);\n",
                        "text/plain": "<multi>",
                    },
                },
                {"output_type": "display_data", "metadata": {}, "data": {"text/html": "  <b>x</b>\n\n    <i>y</i>\n", "text/plain": "<HTML>"}},
                {"output_type": "execute_result", "execution_count": None, "metadata": {}, "data": {"text/plain": "''"}},
            ],
        },
        {"cell_type": "raw", "metadata": {"raw_mimetype": "text/x-python", "format": "text/x-python"}, "source": "raw = True\n"},
        {"cell_type": "raw", "metadata": {}, "source": ["plain raw\n", "text"]},
        {"cell_type": "code", "execution_count": None, "metadata": {}, "source": [], "outputs": []},
        {"cell_type": "markdown", "metadata": {}, "source": ""},
        {"cell_type": "markdown", "metadata": {}, "source": "\f\nsep\x1c\x1d\x1e\x85 line\u2028next\u2029end\r\nlone\rcr\vvt\r\n\r\n"},
        {
            "cell_type": "code",
            "metadata": {},
            "execution_count": None,
            "outputs": [],
            "source": "%matplotlib inline\nfiles = !ls -la\nt = %time sum([1, 2])\nif True:\n    !echo 'it''s' \"q\"\n    print('a')\n!!date\n\n\n# end",
        },
        {"cell_type": "code", "metadata": {}, "execution_count": 7, "outputs": [], "source": "%%bash -e\necho \"hi\" 'there'\n"},
    ],
}

v3 = {
    "metadata": {"name": "old", "signature": "sha256:x", "kernel_info": {"name": "python2"}},
    "nbformat": 3,
    "nbformat_minor": 0,
    "worksheets": [
        {
            "metadata": {},
            "cells": [
                {"cell_type": "heading", "level": 2, "metadata": {}, "source": ["Old\n", "heading"]},
                {"cell_type": "markdown", "metadata": {}, "source": ["Some *text*\n", "here"]},
                {
                    "cell_type": "code",
                    "collapsed": False,
                    "input": ["a = 1\n", "a"],
                    "language": "python",
                    "metadata": {"tags": ["t"]},
                    "outputs": [
                        {"output_type": "stream", "stream": "stdout", "text": ["hi\n", "there\n"]},
                        {
                            "output_type": "pyout",
                            "prompt_number": 1,
                            "metadata": {"png": {"width": 10}},
                            "text": ["1"],
                            "html": ["<b>1</b>\n", "<i>x</i>"],
                            "png": png_b64,
                            "json": "{\"k\": [1, 2]}",
                        },
                        {"output_type": "display_data", "metadata": {}, "svg": ["<svg>\n", "</svg>"], "latex": "$x$"},
                        {"output_type": "pyerr", "ename": "E", "evalue": "v", "traceback": ["tb1", "tb2"]},
                    ],
                    "prompt_number": 1,
                },
                {"cell_type": "code", "collapsed": True, "input": [], "language": "python", "metadata": {}, "outputs": []},
                {"cell_type": "raw", "metadata": {}, "source": "raw"},
            ],
        }
    ],
}

# The Python reference: read (dropping transient keys, joining lines), upgrade
# to 4.5 (fresh cell ids, seeded so regenerating is stable), write.
random.seed(1)
save("varied.in.ipynb", json.dumps(varied, indent=2, ensure_ascii=True))
nb = nbformat.reads(json.dumps(varied, ensure_ascii=True), as_version=4)
nb = nbformat.v4.upgrade(nb)
save("varied.ipynb", nbformat.writes(nb) + "\n")

save("v3.in.ipynb", json.dumps(v3, indent=1))
old = nbformat.reads(json.dumps(v3), as_version=4)
save("v3.ipynb", nbformat.writes(old) + "\n")

from nbconvert import MarkdownExporter, PythonExporter  # noqa: E402

final = nbformat.read(path("varied.ipynb"), as_version=4)
script, _ = PythonExporter().from_notebook_node(final)
save("varied.py", script)
markdown, resources = MarkdownExporter().from_notebook_node(final, resources={"unique_key": "output", "output_files_dir": "varied_files"})
save("varied.md", markdown)
save("varied.md.files", "".join(name + "\n" for name in sorted(resources["outputs"])))
