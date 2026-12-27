"""One line per report: how close Typst's PDFs are to wkhtmltopdf's, the worst first.

    summary.py REFERENCE_DIR NEW_DIR

pages, the share of the reference's words that are there, the share within 1 pt and within
5 pt of where wkhtmltopdf put them on the same page, and the share within 1 pt of the same
place across the page. The last one does not mind when everything below some point sits
higher or lower: wkhtmltopdf makes table rows too tall now and then (see the README).
"""

import sys
from collections import Counter
from pathlib import Path

from pdfwords import pairs, read, score

references = sorted(Path(sys.argv[1]).glob("*.pdf"))
if not references:
    sys.exit(f"no PDFs in {sys.argv[1]}")
rows = []
for reference in references:
    new = Path(sys.argv[2]) / reference.name
    if not new.exists():
        rows.append((-1, reference.stem, "NO PDF"))
        continue
    (pages, wanted), (pages2, got) = read(reference), read(new)
    found = score(wanted, got)
    across = sum(abs(a.x - b.x) <= 1 for a, b in pairs(wanted, got))
    if wanted:
        share = [100 * n / found.total for n in (found.there, found.near1, found.near5, across)]
    else:
        share = [0.0 if got else 100.0] * 4
    text = f"pages {pages}->{pages2}  words {found.total:5}  there {share[0]:5.1f}%  "
    text += f"1pt {share[1]:5.1f}%  5pt {share[2]:5.1f}%  across {share[3]:5.1f}%"
    before, after = (Counter(w.text for w in side) for side in (wanted, got))
    if before != after:
        text += f"  missing {list(before - after)[:4]} extra {list(after - before)[:4]}"
    rows.append((share[2] + share[1] / 1000 - (pages != pages2) * 0.5, reference.stem, text))
for _, name, text in sorted(rows):
    print(f"{name:58} {text}")
