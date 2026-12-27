"""Print every PDF report that has data with wkhtmltopdf and with Typst.

    SHARD=0/4 OUT=/out odoo shell -d <db> --no-http --log-level=error < all_reports.py

Needs base_report_typst installed, the service at ODOO_TYPST_URL, and a server of the same
database at REPORT_URL, where wkhtmltopdf gets its stylesheets. Writes to OUT:

    wkhtmltopdf/<report>.pdf    the reference
    typst/<report>.pdf          the same through the Odoo module and the service
    requests/<report>.json      what the module sent, for `odoo-typst render` and run.sh
    <shard>.jsonl               one line per report: seconds, or why it was left out

Nothing is saved in the database. The files show real company data: keep OUT out of the
repository.
"""

import datetime
import json
import os
import pathlib
import time

from odoo.addons.base_report_typst.models import ir_actions_report as typst

env = globals()["env"]
shard, shards = map(int, os.environ.get("SHARD", "0/1").split("/"))
only = os.environ.get("REPORTS")  # report names, comma separated; default: all
limit = int(os.environ.get("RECORDS", "2"))
out = pathlib.Path(os.environ["OUT"])
for name in ("wkhtmltopdf", "typst", "requests"):
    (out / name).mkdir(parents=True, exist_ok=True)

DOMAINS = {
    "account.move": [("move_type", "=", "out_invoice"), ("state", "=", "posted")],
    "account.analytic.line": [("project_id", "!=", False)],
}
Report = env["ir.actions.report"].with_context(force_report_rendering=True)
sent = {}
post = typst.requests.post


def keep(url, json=None, **kwargs):
    sent["payload"] = json
    return post(url, json=json, **kwargs)


typst.requests.post = keep


def wizard(model):
    """A wizard as its form would fill it in, and what its Print button returns."""
    Model = env[model]
    today = datetime.date.today()
    values = {}
    for field, value in (
        ("date_from", today.replace(month=1, day=1).isoformat()),
        ("date_to", today.isoformat()),
        ("date_at", today.isoformat()),
    ):
        if field in Model._fields:
            values[field] = value
    if model == "product.label.layout":
        products = env["product.template"].search([], limit=limit)
        values = {"product_tmpl_ids": [(6, 0, products.ids)], "custom_quantity": 3}
        record = Model.create(values)
        return record, record.process()
    record = Model.create(values)
    return record, record.button_export_pdf()


def from_client(data):
    """What the browser sends back: dates are text by then."""
    return json.loads(json.dumps(data, default=str))


def arguments(report):
    """What to print: (record ids, data), or a reason not to."""
    if report.report_name.startswith("product.report_product_label"):
        _record, action = wizard("product.label.layout")
        return None, from_client(action["data"])
    Model = env.get(report.model)
    if Model is None:
        return "no model"
    if hasattr(Model, "button_export_pdf"):
        record, action = wizard(report.model)
        return record.ids, from_client(action["data"])
    records = Model.search(DOMAINS.get(report.model, []), limit=limit, order="id desc")
    if not records:
        return "no records"
    if report.model == "mis.report.instance":
        return records[:1].ids, {"dummy": True}
    return records.ids, None


reports = Report.search([("report_type", "=like", "qweb-pdf%")], order="id")
if only:
    reports = reports.filtered(lambda r: r.report_name in only.split(","))
first = {}
for report in reports:
    first.setdefault(report.report_name, report)
with open(out / f"{shard}.jsonl", "w") as log:
    for report in list(first.values())[shard::shards]:
        result = {"report": report.report_name}
        ICP = env["ir.config_parameter"].sudo()
        ICP.set_str("report.url", os.environ.get("REPORT_URL", "http://localhost:8069"))
        # Or the reference would be Typst's own on a database that prints with it.
        ICP.set_str("report.pdf_engine_default", "wkhtmltopdf")
        for engine, report_type in (
            ("wkhtmltopdf", "qweb-pdf"),
            ("typst", "qweb-pdf-typst"),
        ):
            try:
                with env.cr.savepoint():
                    what = arguments(report)
                    if isinstance(what, str):
                        result["skipped"] = what
                        break
                    ids, data = what
                    report.report_type = report_type
                    start = time.monotonic()
                    sent.clear()
                    pdf, _ = Report._render_qweb_pdf(report, ids, data=data)
                    result[engine] = round(time.monotonic() - start, 2)
                    (out / engine / f"{report.report_name}.pdf").write_bytes(pdf)
            except Exception as error:  # noqa: BLE001 - one report must not stop the rest
                result[f"{engine}_error"] = f"{type(error).__name__}: {str(error)[-400:]}"
            if engine == "typst" and sent:
                (out / "requests" / f"{report.report_name}.json").write_text(
                    json.dumps(sent["payload"])
                )
        env.cr.rollback()
        env.invalidate_all()
        print(json.dumps(result), file=log, flush=True)
