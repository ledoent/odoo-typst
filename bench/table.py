"""The results as a table: table.py OUT_DIR

Pages are compared with wkhtmltopdf's, at its default delay: the share of the reports with
as many pages, and the share of all words that are on the same page, and within 5 pt.
"""

import json
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path

import pymupdf

sys.path.insert(0, str(Path(__file__).parent.parent / "compare"))
from pdfwords import words

out = Path(sys.argv[1])
REFERENCE = "wkhtmltopdf"


def read(path):
    with pymupdf.open(path) as document:
        return [[(w[0], w[1], w[2]) for w in words(page)] for page in document]


def compare(engine):
    same = total = near = there = pages = reports = 0
    for reference in sorted((out / REFERENCE / "pdf").glob("*.pdf")):
        wanted = read(reference)
        count = sum(map(len, wanted))
        if not count:
            continue
        reports += 1
        total += count
        path = out / engine / "pdf" / reference.name
        if not path.exists():
            continue
        got = read(path)
        same += len(got) == len(wanted)
        found = [Counter(w[0] for page in document for w in page) for document in (wanted, got)]
        there += (found[0] & found[1]).total()
        for one, other in zip(wanted, got):
            pages += (Counter(w[0] for w in one) & Counter(w[0] for w in other)).total()
            places = defaultdict(list)
            for text, x, y in other:
                places[text].append((x, y))
            near += sum(
                any(abs(x - a) <= 5 and abs(y - b) <= 5 for a, b in places[text]) for text, x, y in one
            )
    return same, reports, 100 * there / total, 100 * pages / total, 100 * near / total


print("| Engine | One document | 20 invoices | 50 invoices | Memory, peak | Same page count "
      "| Words present | on the same page | within 5 pt | Failed |")
print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
for folder in ("wkhtmltopdf", "wkhtmltopdf-200", "typst", "pdfkiln", "paper-muncher"):
    if not (out / folder / "times.json").exists():
        continue
    times = json.loads((out / folder / "times.json").read_text())
    memory = json.loads((out / folder / "memory.json").read_text())
    medians = [statistics.median(t) for t in times["single"].values() if None not in t]
    batch = [
        f"{b['seconds']:.1f} s, {b['kb']} KB" if (b := times["batch"].get(n)) else "failed"
        for n in ("20", "50")
    ]
    same, reports, there, page, near = compare(folder)
    print(f"| {folder} | {statistics.median(medians):.2f} s | {batch[0]} | {batch[1]} "
          f"| {memory['odoo'] + memory['service']} MB | {same}/{reports} | {there:.1f}% | {page:.1f}% "
          f"| {near:.1f}% | {len(times['failed'])} |")
