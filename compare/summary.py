"""One line per report: how close Typst's PDFs are to wkhtmltopdf's, the worst first.

    summary.py REFERENCE_DIR NEW_DIR

pages, the share of the reference's words that are there, the share within 1 pt and within
5 pt of where wkhtmltopdf put them on the same page, and the share within 1 pt of the same
place across the page. The last one does not mind when everything below some point sits
higher or lower: wkhtmltopdf makes table rows too tall now and then (see the README).
"""

import collections
import difflib
import re
import sys
from pathlib import Path

import pymupdf as fitz
from pdfwords import words

# The time of printing.
CLOCK = re.compile(r"^\d{1,2}:\d{2}(:\d{2})?$")


def read(path):
    with fitz.open(path) as document:
        found = [
            (w[0], number, w[1], w[2])
            for number, page in enumerate(document)
            for w in words(page)
        ]
        return document.page_count, [w for w in found if not CLOCK.match(w[0])]


rows = []
for reference in sorted(Path(sys.argv[1]).glob("*.pdf")):
    new = Path(sys.argv[2]) / reference.name
    if not new.exists():
        rows.append((-1, reference.stem, "NO PDF"))
        continue
    (pages, wanted), (pages2, got) = read(reference), read(new)
    there = collections.Counter(w[0] for w in wanted) & collections.Counter(w[0] for w in got)
    extra = collections.Counter(w[0] for w in got) - collections.Counter(w[0] for w in wanted)
    places = collections.defaultdict(list)
    for text, page, x, y in got:
        places[text, page].append((x, y))
    near = {1: 0, 5: 0}
    for text, page, x, y in wanted:
        gap = min((max(abs(x - a), abs(y - b)) for a, b in places[text, page]), default=999)
        for limit in near:
            near[limit] += gap <= limit
    total = max(len(wanted), 1)
    matcher = difflib.SequenceMatcher(None, [w[0] for w in wanted], [w[0] for w in got], False)
    across = sum(
        abs(wanted[i + k][2] - got[j + k][2]) <= 1
        for i, j, size in matcher.get_matching_blocks()
        for k in range(size)
    )
    share = [100 * n / total for n in (sum(there.values()), near[1], near[5])]
    if not wanted:
        share = [100.0 if not got else 0.0] * 3
    text = f"pages {pages}->{pages2}  words {len(wanted):5}  there {share[0]:5.1f}%  "
    text += f"1pt {share[1]:5.1f}%  5pt {share[2]:5.1f}%  across {100 * across / total:5.1f}%"
    missing = collections.Counter(w[0] for w in wanted) - collections.Counter(w[0] for w in got)
    if missing or extra:
        text += f"  missing {list(missing)[:4]} extra {list(extra)[:4]}"
    rows.append((share[2] + share[1] / 1000 - (pages != pages2) * 0.5, reference.stem, text))
for _, name, text in sorted(rows):
    print(f"{name:58} {text}")
