#!/usr/bin/env python3
"""Checks an SVG logo against its reference raster, ignoring placement.

    uv run --with pillow --with numpy python3 tools/icons/logo-match.py REF.png ICON.svg [--side OUT.png]

Renders ICON.svg with resvg (the renderer aiden-icons uses), fits it onto REF.png by
uniform scale, sub-pixel translation, a <=2px blur and a >=0.5 global opacity (soft
references); the viewBox and padding are free; aspect,
shape and color are not), and prints the residual. `currentColor` renders as the
reference's mean opaque color. Exit 0 = MATCH.

Metrics (0..1, over the union of both shapes' coverage):
  alpha  Σ|Δ coverage| / Σ max cov    MATCH needs <= 0.20
  bad    share of pixels |Δα| > 0.5   MATCH needs <= 0.05
  color  mean |Δ rgb| where opaque   warns above 0.08 (the PNGs' colors are lossy)
Calibrated on the soft 64px references: the right source scores alpha ~0.1, a wrong
logo >= 0.6.
--side writes ref | svg | diff (8× upscaled) to inspect.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from PIL import Image

N = 64


def render(svg: str, color: str, s: float, tx: float, ty: float, vb: list[float], size: int) -> np.ndarray:
    inner = re.sub(r"<\?xml[^>]*>|<!DOCTYPE[^>]*>", "", svg)
    m = re.search(r"<svg\b[^>]*>", inner)
    tag = re.sub(r'\s(width|height|x|y)="[^"]*"', "", m.group(0))
    tag = tag[:-1].rstrip("/") + f' x="{tx}" y="{ty}" width="{vb[2] * s}" height="{vb[3] * s}">'
    inner = inner[: m.start()] + tag + inner[m.end() :]
    wrap = f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" color="{color}">{inner}</svg>'
    with tempfile.TemporaryDirectory() as d:
        src, out = Path(d, "a.svg"), Path(d, "a.png")
        src.write_text(wrap)
        subprocess.run(["resvg", str(src), str(out)], check=True, capture_output=True)
        return np.asarray(Image.open(out).convert("RGBA"), dtype=np.float32) / 255


def blur(x: np.ndarray, sigma: float) -> np.ndarray:
    """Gaussian blur on premultiplied RGBA: references are often soft upscales."""
    if sigma <= 0:
        return x
    r = int(np.ceil(sigma * 3))
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    k /= k.sum()
    out = np.concatenate([x[..., :3] * x[..., 3:], x[..., 3:]], -1)
    for axis in (0, 1):
        out = np.apply_along_axis(lambda v: np.convolve(v, k, "same"), axis, out)
    a = out[..., 3:]
    return np.concatenate([np.where(a > 1e-4, out[..., :3] / np.maximum(a, 1e-4), 0), a], -1)


def score(ref: np.ndarray, got: np.ndarray) -> tuple[float, float, float]:
    ra, ga = ref[..., 3], got[..., 3]
    # References are often exported at a global opacity below 1: fit it.
    ga = ga * float(np.clip((ra * ga).sum() / max((ga * ga).sum(), 1e-6), 0.5, 1.0))
    mask = (ra > 0.02) | (ga > 0.02)
    if not mask.any():
        return 1.0, 1.0, 1.0
    d = np.abs(ra - ga)
    alpha = float(d.sum() / np.maximum(ra, ga).sum())
    bad = float((d > 0.5)[mask].mean())
    both = (ra > 0.5) & (ga > 0.5)
    color = float(np.abs(ref[..., :3] - got[..., :3])[both].mean()) if both.any() else 1.0
    return alpha, bad, color


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("ref")
    ap.add_argument("svg")
    ap.add_argument("--side")
    a = ap.parse_args()
    ref = np.asarray(Image.open(a.ref).convert("RGBA").resize((N, N)), dtype=np.float32) / 255
    svg = Path(a.svg).read_text()
    # Vectors only: no embedded rasters or pixel-by-pixel tracing.
    cheat = re.search(r"<image|<foreignObject|data:image", svg) or len(
        re.findall(r"[hHvV]-?1(?![\d.])", svg)
    ) > 40
    if cheat or len(svg) > 16_000:
        print("REJECT not a real vector (embedded raster, pixel tracing or >16KB)")
        return 2
    vbm = re.search(r'viewBox="([^"]+)"', svg)
    vb = [float(v) for v in re.split(r"[\s,]+", vbm.group(1).strip())]
    op = ref[..., 3] > 0.5
    color = "#%02x%02x%02x" % tuple(int(c * 255) for c in ref[..., :3][op].mean(0))
    # Coarse fit: area and centroid at a big render.
    big = 256
    s0 = big / max(vb[2], vb[3])
    hi = render(svg, color, s0, 0, 0, vb, big)[..., 3]

    def moments(al: np.ndarray) -> tuple[float, float, float]:
        ys, xs = np.mgrid[: al.shape[0], : al.shape[1]]
        m = al.sum()
        return m, (al * xs).sum() / m, (al * ys).sum() / m

    rm, rx, ry = moments(ref[..., 3])
    hm, hx, hy = moments(hi)
    s = s0 * np.sqrt(rm / hm)
    k = s / s0
    p = [s, rx + 0.5 - (hx + 0.5) * k, ry + 0.5 - (hy + 0.5) * k]

    p.append(0.0)

    def cost(q: list[float]) -> float:
        if q[3] < 0 or q[3] > 2:
            return 9.0
        al, bad, col = score(ref, blur(render(svg, color, q[0], q[1], q[2], vb, N), q[3]))
        return al + bad + 0.5 * col

    best = cost(p)
    steps = [s * 0.02, 0.5, 0.5, 0.4]
    for _ in range(5):
        for i in range(4):
            for sign in (-1, 1):
                while True:
                    q = list(p)
                    q[i] += sign * steps[i]
                    c = cost(q)
                    if c < best:
                        best, p = c, q
                    else:
                        break
        steps = [x / 2 for x in steps]
    got = blur(render(svg, color, p[0], p[1], p[2], vb, N), p[3])
    alpha, bad, col = score(ref, got)
    ok = alpha <= 0.20 and bad <= 0.05
    note = "" if col <= 0.08 else " (colors differ: fine if the source is the brand's official SVG)"
    print(f"{'MATCH' if ok else 'MISMATCH'} alpha={alpha:.4f} bad={bad:.4f} color={col:.4f} blur={p[3]:.2f}{note}")
    if a.side:
        def bg(x: np.ndarray) -> np.ndarray:
            g = np.full(x.shape[:2] + (3,), 0.5, np.float32)
            return x[..., :3] * x[..., 3:] + g * (1 - x[..., 3:])
        diff = np.abs(ref - got).max(-1)
        heat = np.stack([diff, diff * 0.3, np.zeros_like(diff)], -1)
        row = np.concatenate([bg(ref), bg(got), heat], 1)
        Image.fromarray((row * 255).astype(np.uint8)).resize((row.shape[1] * 8, N * 8), Image.NEAREST).save(a.side)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
