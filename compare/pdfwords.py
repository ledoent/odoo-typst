"""Words and their places in a PDF, for the scripts here."""

# Spaces of no width: wkhtmltopdf writes some into numbers.
INVISIBLE = "\u200b\ufeff\xad"


def words(page):
    """The words of a page: (text, x, baseline, size, colour, right edge), top to bottom.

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
                            out.append((word, *start, end))
                        word, start, end = "", None, 0
                    else:
                        if start is None:
                            start = (*char["origin"], round(span["size"], 2), span["color"])
                        word += char["c"]
                        end = char["bbox"][2]
            if word:
                out.append((word, *start, end))
    return sorted(out, key=lambda w: (round(w[2]), w[1]))
