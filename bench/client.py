"""Print through Odoo's web server and time it: client.py TARGETS.json OUT_DIR

- every report once, four at a time, to compare the pages (not timed);
- the documents a business sends every day, one at a time, three different records each;
- 20 and 50 invoices in one PDF.
"""

import http.client
import json
import sys
import time
import urllib.parse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

DAILY = (
    "account.report_invoice_with_payments",
    "sale.report_saleorder",
    "purchase.report_purchaseorder",
    "stock.report_deliveryslip",
    "stock.report_picking",
    "mrp.report_mrporder",
    "account.report_payment_receipt",
    "hr_timesheet.report_timesheet",
)
CONTEXT = urllib.parse.urlencode({"context": json.dumps({"force_report_rendering": True})})


class Client:
    def __init__(self):
        self.http = http.client.HTTPConnection("localhost", 8069, timeout=600)
        login = {"db": "bench", "login": "admin", "password": "admin"}
        self.http.request(
            "POST",
            "/web/session/authenticate",
            json.dumps({"jsonrpc": "2.0", "method": "call", "params": login}),
            {"Content-Type": "application/json"},
        )
        answer = self.http.getresponse()
        assert "result" in json.loads(answer.read()), "cannot log in"
        self.cookie = answer.getheader("Set-Cookie").split(";")[0]

    def print(self, name, ids):
        path = f"/report/pdf/{name}/{','.join(map(str, ids))}?{CONTEXT}"
        start = time.perf_counter()
        self.http.request("GET", path, headers={"Cookie": self.cookie})
        answer = self.http.getresponse()
        body = answer.read()
        took = time.perf_counter() - start
        return took, body if answer.status == 200 and body[:4] == b"%PDF" else None


failed = []


def every(work, out):
    client = Client()
    for name, ids in work:
        _took, pdf = client.print(name, ids[:1])
        if pdf:
            (out / f"{name}.pdf").write_bytes(pdf)
        else:
            failed.append(name)


targets = json.loads(Path(sys.argv[1]).read_text())
out = Path(sys.argv[2])
(out / "pdf").mkdir(parents=True, exist_ok=True)
work = list(targets["reports"].items())
with ThreadPoolExecutor(4) as pool:
    list(pool.map(lambda k: every(work[k::4], out / "pdf"), range(4)))

client, single = Client(), {}
for turn in range(3):
    for name in DAILY:
        ids = targets["reports"].get(name, [])
        if name not in failed and len(ids) == 3:
            took, pdf = client.print(name, ids[turn : turn + 1])
            single.setdefault(name, []).append(round(took, 3) if pdf else None)
batch = {}
for size in (20, 50):
    took, pdf = client.print("account.report_invoice_with_payments", targets["batch"][:size])
    batch[size] = {"seconds": round(took, 2), "kb": len(pdf) // 1024} if pdf else None
    if pdf:
        (out / f"batch{size}.pdf").write_bytes(pdf)
(out / "times.json").write_text(json.dumps({"failed": failed, "single": single, "batch": batch}))
