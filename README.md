# odoo-typst

Prints Odoo's PDF reports with [Typst](https://typst.app) instead of wkhtmltopdf.

It is a small HTTP service. Odoo renders a report to HTML as usual, puts the
stylesheets and images in the request, and gets a PDF back. The service opens no
URLs and calls nothing back, so a print never needs a second Odoo worker.

## How it works

1. **CSS** (`src/css.rs`, `src/style.rs`): Odoo's compiled report stylesheets are
   applied to the HTML. The rules are those of wkhtmltopdf's 2011 WebKit, not of a
   modern browser: `var()`, `calc()` and `display: flex` are ignored, and only the
   `-webkit-box` form works. Odoo's print CSS is written around that.
2. **Layout** (`src/boxes.rs`, `src/table.rs`, `src/emit.rs`): widths are worked out
   from the real font metrics, in whole pixels as WebKit does, tables included.
3. **Typst** breaks lines and pages, repeats table headers, and writes the PDF.

Report text only ever reaches Typst as a quoted string, so nothing in it can run.

## Run

```sh
cargo build --release
WEB=/path/to/odoo/addons/web/static
ODOO_TYPST_FONTS=$WEB/fonts:$WEB/src/libs/materialsymbols:$WEB/lib/odoo_ui_icons/fonts \
  ./target/release/odoo-typst
```

The first folder has the text fonts, the other two the icons. Reports that ask for Arial
or Helvetica, such as the OCA ledgers, need the Liberation fonts as well, or the text comes
out in a serif font. Arabic, Hebrew, Chinese, Japanese, Korean and others need the Noto Sans
fonts. The Docker image has all of these.

| Variable | Meaning | Default |
|---|---|---|
| `PORT` | Port | `7777` |
| `ODOO_TYPST_BIND` | Address to listen on | `127.0.0.1` |
| `ODOO_TYPST_FONTS` | Font folders, separated by `:`, searched before the system's. It doesn't start if one has no fonts | none |
| `ODOO_TYPST_SYSTEM_FONTS` | `0` to use only those folders | `1` |

With Docker:

```sh
docker build -t odoo-typst .
docker run -d -p 127.0.0.1:7777:7777 -v /path/to/odoo/addons/web/static:/web:ro odoo-typst
```

There is no authentication. Keep it on localhost or a private network.

`GET /health` answers `{"status": "ok"}`. `POST /render` takes:

```json
{
  "documents": [{ "body": "<html>…", "header": "<html>…", "footer": null }],
  "stylesheets": { "/web/assets/1/report.css": "…css…" },
  "paperformat": { "format": "Letter", "margin_top": 52, "dpi": 90 }
}
```

`stylesheets` holds the CSS for each `<link rel="stylesheet">` in the pages, by its
`href`. Body, header and footer each get only the styles they link to or carry in a
`<style>`, as in wkhtmltopdf.

`paperformat` has the field names and units of `report.paperformat`. Each document
starts on a new page and counts its own pages. The answer's `X-Document-Pages` header
lists how many pages each takes.

`odoo-typst render REQUEST.json OUT.pdf` does the same from a file, and
`odoo-typst source REQUEST.json` prints the generated Typst program.

## In Odoo 20

Install `addons/base_report_typst`. Nothing changes until a report uses it:

- one report: set its type to **PDF (Typst)**;
- every report of type *PDF*: set the system parameter `report.pdf_engine_default` to
  `typst`.

The service address is the system parameter `report.typst_url`, or the environment
variable `ODOO_TYPST_URL`, or `http://127.0.0.1:7777`. If the service does not answer,
printing fails with an error. It does not fall back to wkhtmltopdf.

## Test

```sh
cargo test
odoo-bin -d test_db -i base_report_typst --test-tags /base_report_typst --stop-after-init
```

The Odoo tests that make real PDFs are skipped if the service does not answer. Set
`ODOO_TYPST_REQUIRED=1` to make them fail instead.

The tools in `compare/` need `pymupdf`:

| | |
|---|---|
| `all_reports.py` | Prints every report that has data with both engines, from an Odoo shell |
| `run.sh` | Renders the requests saved by `all_reports.py` with the local build |
| `summary.py` | One line per report: pages, missing words, how many are where they were |
| `moved.py` | For one report, the runs of words that moved, and by how much |
| `compare.py` | The same for each word, and both pages drawn over each other |

For work on the layout, `cargo build --profile quick` takes seconds and
`PROFILE=quick compare/run.sh …` uses it. When a layout looks wrong, print a small page
with wkhtmltopdf and measure it before changing the rule: most of what looks odd in the
code is what the old engine does.

## Benchmark

`bench/run.sh` prints Odoo 20's own reports with every engine: wkhtmltopdf, this one,
[PDFKiln](https://github.com/pdfkiln/pdfkiln) and Odoo's
[Paper Muncher](https://github.com/odoo/paper-muncher). It needs only Docker, and uses the
official Odoo image with its demo data.

On an Apple M3 Max, in a 12-CPU arm64 virtual machine, December 2026:

| | One document | 20 invoices | 50 invoices | Memory, peak | Same page count | Words within 5 pt |
|---|---:|---:|---:|---:|---:|---:|
| wkhtmltopdf | 2.13 s | 3.2 s, 555 KB | 5.5 s, 1388 KB | 664 MB | 43 of 43 | 100% |
| wkhtmltopdf, 200 ms delay | 0.53 s | 1.6 s, 555 KB | 3.7 s, 1388 KB | 619 MB | 43 of 43 | 99.5% |
| odoo-typst | 0.05 s | 0.5 s, 705 KB | 1.1 s, 1763 KB | 624 MB | 43 of 43 | 97.8% |
| PDFKiln 1.7.0 | 0.53 s | 2.5 s, 953 KB | 6.6 s, 2383 KB | 1318 MB | 41 of 43 | 79.7% |

- Times are for a click in Odoo, with the web server's own work in them.
- Pages and words are compared with wkhtmltopdf's own, at its default delay of a second, for
  the 43 of 49 reports that have text.
- Memory is Odoo's and the engine's together.
- Paper Muncher has no arm64 build, so it is only in the next table.
- Six more reports need a form filled in first, and print with none of the engines.

On GitHub's amd64 runner, 4 CPUs (Intel Xeon Platinum 8573C):

| | One document | 20 invoices | 50 invoices | Memory, peak | Same page count | Words within 5 pt |
|---|---:|---:|---:|---:|---:|---:|
| wkhtmltopdf | 2.19 s | 3.8 s, 555 KB | 7.0 s, 1388 KB | 618 MB | 43 of 43 | 100% |
| wkhtmltopdf, 200 ms delay | 0.59 s | 2.2 s, 555 KB | 5.4 s, 1388 KB | 615 MB | 43 of 43 | 99.5% |
| odoo-typst | 0.10 s | 0.8 s, 705 KB | 1.9 s, 1763 KB | 624 MB | 43 of 43 | 97.8% |
| PDFKiln 1.7.0 | 1.02 s | 6.5 s, 953 KB | 17.9 s, 2383 KB | 1289 MB | 41 of 43 | 79.7% |
| Paper Muncher 0.11.0 | 0.67 s | 6.0 s, 770 KB | 15.9 s, 2046 KB | 14886 MB | 33 of 43 | 15.2% |

Paper Muncher is an alpha version. It stopped with an error on six of the 49 reports.

The same reports in Arabic and in Chinese have as many pages as wkhtmltopdf's, all 49 of them.

## What differs from wkhtmltopdf

- **Row heights.** wkhtmltopdf makes some table rows a few pixels too tall, and breaks
  long tables early. Which rows depends on the size of its invisible window, and not on
  the report: one timesheet took 17, 20, 25 or 30 pages with different `--viewport-size`.
  This service gives rows the height of their content. What stands below such a table is
  a little higher than it was, and long tables can take fewer pages.
- **Page ends.** A page can end up to 2 px earlier, so now and then a line moves to the next
  page.
- **Margins.** wkhtmltopdf cuts off what sticks out into the page margin. Here it is drawn,
  such as the edge of the name box on the employee CV.
- **Line ends.** A word that fits or misses by less than a pixel can end up on the other
  line.
- **Extra-bold.** The price on the small product label is bold, not extra-bold: that page
  links one stylesheet twice, and the old engine counted its `bolder` twice.
- **Icons** can be copied from the PDF as their name, not as an unknown character.
- **Right to left.** Brackets around Latin words in Arabic or Hebrew text face the right way.
  Odoo needs `rtlcss` for these reports, whichever engine prints them.
- **Search.** Arabic, Chinese and other text can be found in the PDF. wkhtmltopdf stores some
  characters as others that look the same.

## Not supported

- `transform`, except moving a box with `translate()`.
- Background images, except the one-pixel ones Odoo's *boxed* tables use as lines.
- Scripts. The page number spans `page` and `topage` are filled in; nothing else runs.
- `@font-face`. Fonts come from the folders given to the service, as TrueType, OpenType or
  WOFF files. WOFF2 is not read, and was not by wkhtmltopdf.
- Rendering to an image (`_run_image_engine`): leave that to wkhtmltoimage.

## Licence

LGPL-3.0, like Odoo. See `LICENSE` and `COPYING`.
