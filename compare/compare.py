#!/usr/bin/env python3
"""Compare two PDFs of the same report: where each word sits, and how pages look.

    compare.py wkhtmltopdf.pdf typst.pdf [OUT_DIR]

Words are matched in reading order. Distances are in points. With OUT_DIR, a
picture per page shows the reference, the new one, and the two overlaid (red is
only in the reference, blue only in the new one).
"""

import difflib
import sys
from pathlib import Path

import pymupdf as fitz
import numpy as np
from PIL import Image
from pdfwords import words

LIMIT = 6  # how many of the furthest words to list


def raster(page, dpi=110):
    pix = page.get_pixmap(dpi=dpi, colorspace=fitz.csGRAY)
    return np.frombuffer(pix.samples, np.uint8).reshape(pix.height, pix.stride)[:, : pix.width]


def main():
    ref, new = fitz.open(sys.argv[1]), fitz.open(sys.argv[2])
    out = Path(sys.argv[3]) if len(sys.argv) > 3 else None
    print(f"pages: {len(ref)} and {len(new)}")
    for n in range(min(len(ref), len(new))):
        a, b = words(ref[n]), words(new[n])
        matcher = difflib.SequenceMatcher(None, [w[0] for w in a], [w[0] for w in b], False)
        same = [
            (i + k, j + k) for i, j, size in matcher.get_matching_blocks() for k in range(size)
        ]
        pairs = [(a[i], b[j]) for i, j in same]
        found_a, found_b = {i for i, _ in same}, {j for _, j in same}
        lost = [w[0] for i, w in enumerate(a) if i not in found_a]
        extra = [w[0] for j, w in enumerate(b) if j not in found_b]
        dx = np.array([q[1] - p[1] for p, q in pairs])
        dy = np.array([q[2] - p[2] for p, q in pairs])
        print(f"page {n + 1}: {len(a)} words, {len(b)} new, {len(pairs)} matched")
        if len(pairs):
            for name, d in (("dx", dx), ("dy", dy)):
                worst = d[np.abs(d).argmax()]
                near = np.mean(np.abs(d) <= 1)
                print(f"  {name}: median {np.median(d):+.2f}  worst {worst:+.2f}  within 1pt {near:.0%}")
        if lost or extra:
            print("  only in reference:", lost[:25])
            print("  only in new:      ", extra[:25])
        worst = sorted(pairs, key=lambda p: -max(abs(p[1][1] - p[0][1]), abs(p[1][2] - p[0][2])))
        for p, q in worst[:LIMIT]:
            if max(abs(q[1] - p[1]), abs(q[2] - p[2])) > 1:
                print(f"    {p[0]!r:32} ({p[1]:.1f},{p[2]:.1f}) -> ({q[1]:.1f},{q[2]:.1f})")
        for p, q in pairs:
            if abs(p[3] - q[3]) > 0.15 or p[4] != q[4]:
                print(f"    {p[0]!r}: size {p[3]} colour {p[4]:06x} -> {q[3]} {q[4]:06x}")
                break
        if out:
            out.mkdir(parents=True, exist_ok=True)
            x, y = raster(ref[n]), raster(new[n])
            h, w = max(x.shape[0], y.shape[0]), max(x.shape[1], y.shape[1])
            x, y = (
                np.pad(i, ((0, h - i.shape[0]), (0, w - i.shape[1])), constant_values=255)
                for i in (x, y)
            )
            overlay = np.stack([y, np.maximum(x, y) // 2 + np.minimum(x, y) // 2, x], axis=2)
            grey_x, grey_y = (np.repeat(i[:, :, None], 3, axis=2) for i in (x, y))
            line = np.zeros((h, 3, 3), np.uint8)
            Image.fromarray(np.hstack([grey_x, line, grey_y, line, overlay])).save(out / f"page{n + 1}.png")


main()
