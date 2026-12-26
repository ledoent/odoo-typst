"""Where two PDFs of a report drift apart: runs of words that moved by the same amount.

    moved.py wkhtmltopdf.pdf typst.pdf [PAGE] [LINES]

A jump in dy is where a height differs, a jump in dx where a width does.
"""

import difflib
import sys

import pymupdf as fitz
from pdfwords import words

STEP = 0.7  # points


def read(path, only):
    with fitz.open(path) as document:
        return [
            (number + 1, *w[:3])
            for number, page in enumerate(document)
            if not only or number + 1 == only
            for w in words(page)
        ]


only = int(sys.argv[3]) if len(sys.argv) > 3 else 0
lines = int(sys.argv[4]) if len(sys.argv) > 4 else 40
old, new = read(sys.argv[1], only), read(sys.argv[2], only)
matcher = difflib.SequenceMatcher(None, [w[1] for w in old], [w[1] for w in new], False)
pairs = [
    (old[i + k], new[j + k]) for i, j, size in matcher.get_matching_blocks() for k in range(size)
]
runs = []
for a, b in pairs:
    dx, dy = b[2] - a[2], b[3] - a[3]
    last = runs[-1] if runs else None
    if last and last[0] == (a[0], b[0]) and abs(last[1] - dx) < STEP and abs(last[2] - dy) < STEP:
        last[4] += 1
        continue
    runs.append([(a[0], b[0]), dx, dy, a, 1])
for (page, page2), dx, dy, (_, text, x, y), count in runs[:lines]:
    print(f"p{page}->{page2} {x:6.1f} {y:6.1f}  dx {dx:+6.1f} dy {dy:+6.1f}  {count:4} words from {text[:30]!r}")
