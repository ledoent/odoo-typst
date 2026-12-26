Nothing changes until a report uses the engine:

- for one report, set its type to *PDF (Typst)*;
- for every report of type *PDF*, set the system parameter `report.pdf_engine_default` to
  `typst`.

The address of the service is the system parameter `report.typst_url`, or the environment
variable `ODOO_TYPST_URL`, or `http://127.0.0.1:7777`.

If the service does not answer, printing fails with an error. It does not fall back to
wkhtmltopdf.
