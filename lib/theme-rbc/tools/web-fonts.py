# /// script
# requires-python = ">=3.11"
# dependencies = ["fonttools[woff]>=4.53"]
# ///
"""Bundles the theme's emoji face (all platforms) and its text fallbacks (web)
into `lib/theme-rbc/fonts/web/`.

A browser gives wasm none of its installed fonts, so whatever the page fonts
(Geist, Ioskeley Mono, Excalifont) lack would draw as `.notdef` boxes: keycaps
(⌘ ⌥ ⏎), check marks, spinner stars, arrows, Greek. Native builds find
those in the system's fonts.

- Inter (the 4.1 release, made static at weight 400): first, as the closest
  to the page's Geist.
- DejaVu Sans (the 2.37 release): the rest of the symbol blocks.
- Twemoji Mozilla (twemoji-colr v1.0.0): Unicode 17 emoji, as COLR color glyphs.

Each release is downloaded once into `target/web-fonts` and checked against
its pinned SHA-256.

The cascade never walks the page fonts: a page family draws only text that
names it, so these faces must cover what any one of them lacks (a Greek letter
in Geist text, say, even though Ioskeley Mono maps it). The subsets drop only
the characters every page font maps, and each drops what the fallback faces
before it map, as the cascade tries them in order. CJK, Hangul and Indic
scripts stay out of these built-in faces. Aiden's web client asks `aiden web
serve` for the host's installed fonts; standalone canvases load pinned Noto
fonts on demand (`app/aiden/src/web/fonts/public.rs`), with previously
cached fonts available offline. Output is byte-reproducible; run with
`just web-fonts`.
"""

import hashlib
import urllib.request
import zipfile
from io import BytesIO
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

ROOT = Path(__file__).resolve().parents[3]
PAGE_FONTS = ROOT / 'lib/theme-rbc/fonts'
OUT = PAGE_FONTS / 'web'
CACHE = ROOT / 'target/web-fonts'

# The page families `aiden_theme_rbc` registers (one face each suffices: a
# family's faces map the same characters).
PAGE = ['GeistVariable.ttf', 'IoskeleyMonoTerm-Regular.ttf', 'Excalifont-Regular.ttf']

INTER_URL = 'https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip'
INTER_SHA256 = '9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e'
INTER_MEMBER = 'web/InterVariable.woff2'

DEJAVU_URL = (
    'https://github.com/dejavu-fonts/dejavu-fonts/releases/download/'
    'version_2_37/dejavu-fonts-ttf-2.37.zip'
)
DEJAVU_SHA256 = '7576310b219e04159d35ff61dd4a4ec4cdba4f35c00e002a136f00e96a908b0a'
DEJAVU_MEMBER = 'dejavu-fonts-ttf-2.37/ttf/DejaVuSans.ttf'

TWEMOJI_URL = (
    'https://repo.palemoon.org/MoonchildProductions/twemoji-colr/releases/download/'
    'v1.0.0/TwemojiMozilla-17.0.zip'
)
TWEMOJI_SHA256 = '43cdce8662a9c9b3c2a6bccc6f0fe4cb283f3f6ef7b01a8ab3050f109ec4a635'

# Latin supplements and extensions, IPA, combining marks, Greek, Cyrillic,
# Vietnamese, then every punctuation, symbol, arrow, math, technical, shape
# and dingbat block from General Punctuation to Misc Symbols and Arrows, and
# the replacement character.
RANGES = [
    (0x0080, 0x036F),
    (0x0370, 0x052F),
    (0x1E00, 0x1EFF),
    (0x2000, 0x2BFF),
    (0xFFFD, 0xFFFD),
]


def mapped(font: TTFont) -> set[int]:
    return set(font.getBestCmap())


def download(url: str, sha256: str) -> Path:
    path = CACHE / url.rsplit('/', 1)[1]
    if not path.is_file():
        CACHE.mkdir(parents=True, exist_ok=True)
        print(f'downloading {url}')
        urllib.request.urlretrieve(url, path)
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    if digest != sha256:
        raise SystemExit(f'{path}: sha256 {digest}, expected {sha256}')
    return path


def unzipped(url: str, sha256: str, member: str) -> BytesIO:
    with zipfile.ZipFile(download(url, sha256)) as files:
        return BytesIO(files.read(member))


def subsetted(font: TTFont, unicodes: set[int]) -> TTFont:
    options = subset.Options()
    options.layout_features = ['*']
    options.name_IDs = ['*']  # keeps the license notices
    options.hinting = False
    options.notdef_outline = True
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=unicodes)
    subsetter.subset(font)
    return font


def save(font: TTFont, name: str) -> None:
    font.flavor = None
    path = OUT / name
    font.save(path)
    print(f'{path.relative_to(ROOT)}: {len(mapped(font))} characters, {path.stat().st_size / 1024:.0f} kB')


def main() -> None:
    wanted = set()
    for lo, hi in RANGES:
        wanted.update(range(lo, hi + 1))
    wanted -= set.intersection(*(mapped(TTFont(PAGE_FONTS / name)) for name in PAGE))
    OUT.mkdir(exist_ok=True)

    # Instance after subsetting: limiting axes first leaves gvar without
    # entries for delta-less glyphs, which the subsetter chokes on.
    inter = TTFont(unzipped(INTER_URL, INTER_SHA256, INTER_MEMBER), recalcTimestamp=False)
    inter = subsetted(inter, wanted)
    inter = instancer.instantiateVariableFont(inter, {'wght': 400, 'opsz': 14})
    save(inter, 'Inter-Fallback.ttf')
    wanted -= mapped(inter)

    dejavu = TTFont(unzipped(DEJAVU_URL, DEJAVU_SHA256, DEJAVU_MEMBER), recalcTimestamp=False)
    save(subsetted(dejavu, wanted), 'DejaVuSans-Fallback.ttf')

    with zipfile.ZipFile(download(TWEMOJI_URL, TWEMOJI_SHA256)) as files:
        (OUT / 'Twemoji.ttf').write_bytes(files.read('TwemojiMozilla.ttf'))


if __name__ == '__main__':
    main()
