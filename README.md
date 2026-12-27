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
2. **Layout** (`src/boxes.rs`, `src/table.rs`, `src/emit/`): widths are worked out
   from the real font metrics, in whole pixels as WebKit does, tables included.
3. **Typst** breaks lines and pages, repeats table headers, and writes the PDF.

It works with Odoo 20.0, the first version where a module can add a PDF engine.

Report text only ever reaches Typst as a quoted string, so nothing in it can run.

## Run

There is no published image yet, so build it. It needs the fonts and icons that Odoo ships:

```sh
docker build -t odoo-typst https://github.com/ledoent/odoo-typst.git
docker run -d --restart unless-stopped -p 127.0.0.1:7777:7777 \
  -v /path/to/odoo/addons/web/static:/web:ro odoo-typst
```

If Odoo itself runs in Docker, copy them out of its image. `-L` is needed, because some are
links to files elsewhere in the image:

```sh
docker run --rm -u 0 -v odoo-web:/web odoo:20.0 \
  cp -rL /usr/lib/python3/dist-packages/odoo/addons/web/static/. /web/
docker run -d --restart unless-stopped --network odoo-net --name odoo-typst \
  -v odoo-web:/web:ro odoo-typst
```

Without Docker:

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
| `ODOO_TYPST_BIND` | Address to listen on | `127.0.0.1`, in the image `0.0.0.0` |
| `ODOO_TYPST_FONTS` | Font folders, separated by `:`, searched before the system's. It doesn't start if one has no fonts | none, in the image those under `/web` |
| `ODOO_TYPST_SYSTEM_FONTS` | `0` to use only those folders | `1` |
| `RUST_LOG` | What to log, such as `odoo_typst=warn` | `odoo_typst=info` |

There is no authentication. Keep it on localhost or a private network.

It prints as many reports at once as it has cores, and the others wait. When it is asked to
stop, it finishes the prints under way first.

## In Odoo

Put `addons/base_report_typst` in the addons path and install it. Nothing changes until a
report uses it:

- one report: set its type to **PDF (Typst)**;
- every report of type *PDF*: set the system parameter `report.pdf_engine_default` to
  `typst`.

The service address is the system parameter `report.typst_url`, or the environment
variable `ODOO_TYPST_URL`, or `http://127.0.0.1:7777`.

There is no silent change to wkhtmltopdf. When the service does not answer, the web client
says so and opens the report as a web page, as it does for any engine that is broken. It
remembers that until the page is reloaded. A print from elsewhere, such as an email, fails
with an error. So does one that takes longer than 300 seconds, or than Odoo's own
`limit_time_real`.

Update the service and the module together, from the same version of this repository.

## Requests

`GET /health` answers `{"status": "ok", "version": "…"}`. `POST /render` takes up to 256 MB:

```json
{
  "documents": [{ "body": "<html>…", "header": "<html>…", "footer": null }],
  "stylesheets": { "/web/assets/1/report.css": "…css…" },
  "paperformat": { "format": "Letter", "margin_top": 52, "dpi": 90 }
}
```

`stylesheets` holds the CSS for each `<link rel="stylesheet">` in the pages, by its
`href`. Body, header and footer each get only the styles they link to or carry in a
`<style>`, as in wkhtmltopdf. Images have to be `data:` addresses.

`paperformat` has the field names and units of `report.paperformat`. Each document
starts on a new page and counts its own pages. The answer is the PDF, and its
`X-Document-Pages` header lists how many pages each document takes.

A request that cannot be printed is answered with status 422 and the reason as text. What
was left out of a report, such as an image that cannot be read, is a warning in the log.

`odoo-typst render REQUEST.json OUT.pdf` does the same from a file, and
`odoo-typst source REQUEST.json` prints the generated Typst program.

## Test

```sh
cargo test
odoo-bin --addons-path=/path/to/odoo/addons,addons -d test_db -i base_report_typst \
  --test-tags /base_report_typst --stop-after-init
```

The Odoo tests that make real PDFs are skipped if the service does not answer. Set
`ODOO_TYPST_REQUIRED=1` to make them fail instead.

The tools in `compare/` need Python with `pymupdf`, `pillow` and `numpy`:

| | |
|---|---|
| `all_reports.py` | Prints every report that has data with both engines, from an Odoo shell |
| `run.sh` | Renders the requests saved by `all_reports.py` with the local build |
| `summary.py` | One line per report: pages, missing words, how many are where they were |
| `compare.py` | For one report, the runs of words that moved and by how much, and both pages drawn over each other |

Bug reports and changes are welcome. The most useful report has the page as HTML and what
wkhtmltopdf makes of it. A change needs a test, and has to pass `cargo fmt --check` and
`cargo clippy --all-targets -- -D warnings`.

For work on the layout, `cargo build --profile quick` takes seconds and
`PROFILE=quick compare/run.sh …` uses it. When a layout looks wrong, print a small page
with wkhtmltopdf and measure it before changing the rule: most of what looks odd in the
code is what the old engine does.

## Benchmark

`bench/run.sh` prints Odoo 20's own reports with every engine: wkhtmltopdf, this one,
[PDFKiln](https://github.com/pdfkiln/pdfkiln) and Odoo's
[Paper Muncher](https://github.com/odoo/paper-muncher). It needs Docker, `curl` and the
network, and uses the official Odoo image with its demo data.

On GitHub's amd64 runner, 4 CPUs (AMD EPYC 9V74), December 2026:

| | One document | 20 invoices | 50 invoices | Memory, peak | Same page count | Words within 5 pt |
|---|---:|---:|---:|---:|---:|---:|
| wkhtmltopdf | 2.18 s | 3.7 s, 555 KB | 6.9 s, 1388 KB | 638 MB | 43 of 43 | 100% |
| wkhtmltopdf, 200 ms delay | 0.58 s | 2.1 s, 555 KB | 5.4 s, 1388 KB | 617 MB | 43 of 43 | 100% |
| odoo-typst | 0.10 s | 0.8 s, 705 KB | 1.9 s, 1763 KB | 633 MB | 43 of 43 | 98.3% |
| PDFKiln 1.7.0 | 0.92 s | 6.0 s, 953 KB | 16.1 s, 2383 KB | 1306 MB | 41 of 43 | 80.3% |
| Paper Muncher 0.11.0 | 0.64 s | 5.5 s, 770 KB | 14.4 s, 2046 KB | 14898 MB | 33 of 43 | 15.4% |

- Times are for a click in Odoo, with the web server's own work in them. *One document* is
  the median of seven reports, each printed three times.
- Pages and words are compared with wkhtmltopdf's own, at its default delay of a second, for
  the 43 of 49 reports that have text. No word is missing: those that count against
  odoo-typst are mostly icons, which have a name in its PDFs.
- Memory is the highest of Odoo plus the highest of the engine, so together they never used
  more.
- Six more reports print with none of the engines. Four need a form filled in first, one
  needs an accountant's rights, and one a document that the demo data does not have.
- Paper Muncher is an alpha version. It stopped with an error on six of the 49 reports. It
  has no arm64 build, so on such a machine the others are compared without it.

In a separate check, the same 49 reports in Arabic and in Chinese had as many pages as
wkhtmltopdf's.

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
- **Slanted text.** A font without an italic face stays upright.
- **Text beside a float.** A paragraph that starts beside a float stays narrow to its end.
  wkhtmltopdf uses the full width again below the float.
- **Nothing to print.** A timesheet report without timesheets is an empty page in
  wkhtmltopdf. Here it has its header and footer.
- **Deep nesting.** Of more than 20 boxes, or five floats, inside each other, the innermost
  lose their borders and sizes, but no text. The log says so.
- **Icons** can be copied from the PDF as their name, not as an unknown character.
- **Right to left.** Brackets around Latin words in Arabic or Hebrew text face the right way.
  Odoo needs `rtlcss` for these reports, whichever engine prints them.
- **Search.** Arabic, Chinese and other text can be found in the PDF. wkhtmltopdf stores some
  characters as others that look the same.

## Not supported

- `transform`, except moving a box with `translate()`.
- Background images, except the one-pixel ones Odoo's *boxed* tables use as lines.
- Scripts. The page number spans `page` and `topage` are filled in; nothing else runs.
- Fonts by address in `@font-face`. They come from the folders given to the service, as
  TrueType, OpenType or WOFF files. WOFF2 is not read, and was not by wkhtmltopdf.
- Form fields, CSS counters, and page breaks inside a float.
- Bookmarks and a title in the PDF.
- Rendering to an image (`_run_image_engine`): leave that to wkhtmltoimage.

## Licence

LGPL-3.0-or-later. See `LICENSE` and `COPYING`.
