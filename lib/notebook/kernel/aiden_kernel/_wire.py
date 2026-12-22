"""Source-tree counterpart of the compiled kernel's generated _wire module.

The embedded package gets Python assignments directly from Rust's wire_types!
macro. An interpreter running the checkout reads the very same declarations.
"""

import re
from pathlib import Path

_catalog = (Path(__file__).resolve().parents[3] / "filetype/src/mime.rs").read_text(encoding="utf-8")
globals().update(re.findall(r'^\s*([A-Z][A-Z_0-9]*)\s*=\s*"([^"\n]+)";', _catalog, re.MULTILINE))
