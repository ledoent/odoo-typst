"""Words and their places in a PDF, and how alike two PDFs are, for the scripts here."""

import difflib
import re
from collections import Counter, defaultdict, namedtuple

import pymupdf

# Spaces of no width: wkhtmltopdf writes some into numbers.
INVISIBLE = "\u200b\ufeff\xad"
# The time of printing: never the same in two PDFs.
CLOCK = re.compile(r"\d{1,2}:\d{2}(:\d{2})?")

Word = namedtuple("Word", "text page x y size colour")
Score = namedtuple("Score", "total there page near1 near5")


def words(page):
    """The words of a page, top to bottom.

    By the baseline and not by the font's box, which the two engines describe differently.
    """
    out = []
    for block in page.get_text("rawdict", flags=0)["blocks"]:
        for line in block.get("lines", []):
            word, start = "", None
            for span in line["spans"]:
                for char in span["chars"]:
                    if char["c"].isspace() or char["c"] in INVISIBLE:
                        if word:
                            out.append(Word(word, page.number, *start))
                        word, start = "", None
                    else:
                        if start is None:
                            start = (*char["origin"], round(span["size"], 2), span["color"])
                        word += char["c"]
            if word:
                out.append(Word(word, page.number, *start))
    return sorted(out, key=lambda w: (round(w.y), w.x))


def read(path):
    """How many pages a PDF has, and its words without the time of printing."""
    with pymupdf.open(path) as document:
        found = [w for page in document for w in words(page) if not CLOCK.fullmatch(w.text)]
        return document.page_count, found


def pairs(wanted, got):
    """The words that both have, matched in reading order."""
    matcher = difflib.SequenceMatcher(None, [w.text for w in wanted], [w.text for w in got], False)
    return [
        (wanted[i + k], got[j + k])
        for i, j, size in matcher.get_matching_blocks()
        for k in range(size)
    ]


def common(wanted, got, key):
    return (Counter(map(key, wanted)) & Counter(map(key, got))).total()


def score(wanted, got):
    """How many of the wanted words are there, on the same page, and within 1 and 5 pt."""
    places = defaultdict(list)
    for w in got:
        places[w.text, w.page].append(w)
    gaps = [
        min((max(abs(w.x - o.x), abs(w.y - o.y)) for o in places[w.text, w.page]), default=999)
        for w in wanted
    ]
    return Score(
        len(wanted),
        common(wanted, got, lambda w: w.text),
        common(wanted, got, lambda w: w[:2]),
        sum(gap <= 1 for gap in gaps),
        sum(gap <= 5 for gap in gaps),
    )
