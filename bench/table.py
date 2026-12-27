"""The results as a table: table.py OUT_DIR

Pages are compared with wkhtmltopdf's, at its default delay: the share of the reports with
as many pages, and the share of all words that are on the same page, and within 5 pt.
"""

import json
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent.parent / "compare"))
from pdfwords import read, score

out = Path(sys.argv[1])
REFERENCE = "wkhtmltopdf"


def compare(engine):
    """Same page count, and the shares of all words, over the reports that have text."""
    same = reports = 0
    found = []
    for reference in sorted((out / REFERENCE / "pdf").glob("*.pdf")):
        pages, wanted = read(reference)
        if not wanted:
            continue
        reports += 1
        path = out / engine / "pdf" / reference.name
        pages2, got = read(path) if path.exists() else (0, [])
        same += pages == pages2
        found.append(score(wanted, got))
    if not reports:
        return ["-"] * 4
    total, there, page, _near1, near5 = map(sum, zip(*found))
    return [f"{same}/{reports}", *(f"{100 * n / total:.1f}%" for n in (there, page, near5))]


print("| Engine | One document | 20 invoices | 50 invoices | Memory, peak | Same page count "
      "| Words present | on the same page | within 5 pt | Failed |")
print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
for folder in (REFERENCE, "wkhtmltopdf-200", "typst", "pdfkiln", "paper-muncher"):
    if not (out / folder / "times.json").exists():
        continue
    times = json.loads((out / folder / "times.json").read_text())
    memory = json.loads((out / folder / "memory.json").read_text())
    medians = [statistics.median(t) for t in times["single"].values() if None not in t]
    cells = [folder, f"{statistics.median(medians):.2f} s" if medians else "failed"]
    for size in ("20", "50"):
        batch = times["batch"].get(size)
        cells.append(f"{batch['seconds']:.1f} s, {batch['kb']} KB" if batch else "failed")
    cells += [f"{memory['odoo'] + memory['service']} MB", *compare(folder), str(len(times["failed"]))]
    print(f"| {' | '.join(cells)} |")
