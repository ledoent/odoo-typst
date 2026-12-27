#!/usr/bin/env python3
"""Where two PDFs of a report drift apart: runs of words that moved by the same amount.

    compare.py wkhtmltopdf.pdf typst.pdf [OUT_DIR]

Words are matched in reading order, distances are in points. A jump in dy is where a height
differs, a jump in dx where a width does. With OUT_DIR, a picture per page shows the
reference, the new one, and the two overlaid (red is only in the reference, blue only in
the new one).
"""

import sys
from collections import Counter
from pathlib import Path

import numpy as np
import pymupdf
from PIL import Image
from pdfwords import pairs, read, score

STEP = 0.7  # points that still count as the same amount
LINES = 40


def raster(page, dpi=110):
    pix = page.get_pixmap(dpi=dpi, colorspace=pymupdf.csGRAY)
    return np.frombuffer(pix.samples, np.uint8).reshape(pix.height, pix.stride)[:, : pix.width]


def overlay(one, other):
    """Both pages and the two over each other, side by side."""
    x, y = raster(one), raster(other)
    h, w = max(x.shape[0], y.shape[0]), max(x.shape[1], y.shape[1])
    x, y = (
        np.pad(i, ((0, h - i.shape[0]), (0, w - i.shape[1])), constant_values=255) for i in (x, y)
    )
    both = np.stack([y, np.maximum(x, y) // 2 + np.minimum(x, y) // 2, x], axis=2)
    grey_x, grey_y = (np.repeat(i[:, :, None], 3, axis=2) for i in (x, y))
    line = np.zeros((h, 3, 3), np.uint8)
    return Image.fromarray(np.hstack([grey_x, line, grey_y, line, both]))


def main():
    (pages, wanted), (pages2, got) = read(sys.argv[1]), read(sys.argv[2])
    found = score(wanted, got)
    print(f"pages: {pages} and {pages2}")
    print(f"words: {found.total} and {len(got)}, {found.near1} within 1 pt, {found.near5} within 5 pt")
    before, after = (Counter(w.text for w in side) for side in (wanted, got))
    if before != after:
        print("only in reference:", list(before - after)[:25])
        print("only in new:      ", list(after - before)[:25])
    runs = []
    for a, b in pairs(wanted, got):
        dx, dy, where = b.x - a.x, b.y - a.y, (a.page, b.page)
        last = runs[-1] if runs else None
        if last and last[0] == where and abs(last[1] - dx) < STEP and abs(last[2] - dy) < STEP:
            last[4] += 1
        else:
            runs.append([where, dx, dy, a, 1])
        if abs(a.size - b.size) > 0.15 or a.colour != b.colour:
            print(f"  {a.text!r}: size {a.size} colour {a.colour:06x} -> {b.size} {b.colour:06x}")
    for (page, page2), dx, dy, first, count in runs[:LINES]:
        print(f"p{page + 1}->{page2 + 1} {first.x:6.1f} {first.y:6.1f}  dx {dx:+6.1f} dy {dy:+6.1f}  "
              f"{count:4} words from {first.text[:30]!r}")
    if len(runs) > LINES:
        print(f"and {len(runs) - LINES} more runs")
    if len(sys.argv) > 3:
        out = Path(sys.argv[3])
        out.mkdir(parents=True, exist_ok=True)
        with pymupdf.open(sys.argv[1]) as ref, pymupdf.open(sys.argv[2]) as new:
            for number, (one, other) in enumerate(zip(ref, new), 1):
                overlay(one, other).save(out / f"page{number}.png")


main()
