"""Demo data for the benchmark, and what to print. For `odoo shell`; prints one JSON line.

50 posted invoices of 6 lines each; then every PDF report that has records, with up to
three of them.
"""

import json
import logging

env = globals()["env"]
logging.disable(logging.ERROR)

INVOICES = 50
move = env["account.move"]
partners = env["res.partner"].search([("street", "!=", False), ("email", "!=", False)], limit=10)
products = env["product.product"].search([("sale_ok", "=", True), ("list_price", ">", 0)], limit=12)
invoices = move.search([("ref", "=like", "bench %")], order="id")
if not invoices:
    invoices = move.create([
        {
            "move_type": "out_invoice",
            "ref": f"bench {n}",
            "invoice_date": "2026-12-01",
            "partner_id": partners[n % len(partners)].id,
            "invoice_line_ids": [
                (0, 0, {"product_id": products[(n + k) % len(products)].id, "quantity": 1 + k})
                for k in range(6)
            ],
        }
        for n in range(INVOICES)
    ])
    invoices.action_post()

ICP = env["ir.config_parameter"].sudo()
ICP.set_str("report.url", "http://localhost:8069")
env.cr.commit()

DOMAINS = {
    "account.move": [("id", "in", invoices.ids)],
    "account.analytic.line": [("project_id", "!=", False)],
    "sale.order": [("order_line", "!=", False)],
}
reports = {}
for report in env["ir.actions.report"].search([("report_type", "=", "qweb-pdf")], order="id"):
    model = env.get(report.model)
    if model is None or model._transient or model._abstract or report.report_name in reports:
        continue
    ids = model.search(DOMAINS.get(report.model, []), limit=3, order="id desc").ids
    if ids:
        reports[report.report_name] = ids
print("TARGETS " + json.dumps({"reports": reports, "batch": invoices.ids}))
