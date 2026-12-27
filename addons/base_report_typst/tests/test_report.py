# Copyright 2026 Ledo Enterprises
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl).
import io
import os
import re
import unittest
from unittest.mock import patch

import requests

from odoo.exceptions import UserError
from odoo.tests import HttpCase, TransactionCase, tagged
from odoo.tests.common import TEST_CURSOR_COOKIE_NAME, release_test_lock
from odoo.tools import mute_logger
from odoo.tools.pdf import PdfFileReader

from ..models import ir_actions_report as module

TEMPLATE = """
<t t-name="base_report_typst.test_report">
    <t t-call="web.html_container">
        <t t-foreach="docs" t-as="o">
            <div class="header"><span t-out="'Head ' + o.name"/></div>
            <div class="article" t-att-data-oe-model="o._name" t-att-data-oe-id="o.id">
                <p>Name: <t t-out="o.name"/></p>
                <img t-attf-src="/report/barcode/QR/{{o.id}}?width=80&amp;height=80"/>
                <div t-if="o.comment" style="page-break-before: always">
                    Second page
                </div>
            </div>
            <div class="footer">
                Page <span class="page"/> of <span class="topage"/>
            </div>
        </t>
    </t>
</t>
"""


class Answer:
    """What `requests` returns, for the tests that need no service."""

    def __init__(self, pages="1", status_code=200, text="", content=b"%PDF-"):
        self.status_code, self.text, self.content = status_code, text, content
        self.headers = {"X-Document-Pages": pages}

    def raise_for_status(self):
        pass


class Common:
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.env["ir.ui.view"].create(
            {
                "type": "qweb",
                "name": "base_report_typst.test_report",
                "key": "base_report_typst.test_report",
                "arch": TEMPLATE,
            }
        )
        cls.report = cls.env["ir.actions.report"].create(
            {
                "name": "Typst test",
                "model": "res.partner",
                "report_name": "base_report_typst.test_report",
                "report_type": "qweb-pdf-typst",
                "paperformat_id": cls.env.ref("base.paperformat_euro").id,
                # Core only splits a PDF by record for reports it stores.
                "attachment": "'%s.pdf' % object.name",
            }
        )
        cls.partners = cls.env["res.partner"].create(
            [
                {"name": "Typst One", "comment": "x"},
                {"name": "Typst Two"},
                {"name": "Typst `Three` #panic()"},
            ]
        )
        cls.Report = cls.env["ir.actions.report"].with_context(
            force_report_rendering=True
        )


@tagged("post_install", "-at_install")
class TestTypstRequest(Common, TransactionCase):
    """What is sent to the service, and what happens when it fails."""

    def _payload(self, partners, landscape=None, pages=None):
        with (
            patch.object(module.requests, "get", return_value=Answer()),
            patch.object(module.requests, "post") as post,
            patch.object(module, "fetch", side_effect=self._fetch),
        ):
            post.return_value = Answer(pages or ",".join("1" * len(partners)))
            html = self.Report._render_qweb_html(self.report, partners.ids)[0]
            self.Report._run_pdf_engine("typst", html, self.report, landscape)
        return post.call_args.kwargs["json"]

    def setUp(self):
        super().setUp()
        module._fetch_bundle.cache_clear()
        self.addCleanup(module._fetch_bundle.cache_clear)
        self.fetched, self.environs = [], []

    def _fetch(self, target, environ=None):
        self.fetched.append(target)
        self.environs.append(environ)
        if target.startswith("/web/assets/") or target.endswith(".css"):
            return 200, "text/css", b".x{color:red}"
        return 200, "image/png", b"PNG"

    def _inline(self, page):
        with patch.object(module, "fetch", side_effect=self._fetch):
            environ = {"HTTP_COOKIE": "session_id=mine"}
            return self.Report._typst_inline(page, {}, {}, environ)

    def test_each_record_has_its_own_header(self):
        documents = self._payload(self.partners)["documents"]
        self.assertEqual(len(documents), 3)
        for document, partner in zip(documents, self.partners, strict=True):
            self.assertEqual(document["header"].count("Head Typst"), 1)
            self.assertIn(partner.name, document["header"])
            self.assertIn(partner.name, document["body"])
            self.assertIn("topage", document["footer"])

    def test_nothing_is_left_to_open(self):
        payload = self._payload(self.partners[:2])
        self.assertTrue(payload["stylesheets"])
        for document in payload["documents"]:
            for page in document.values():
                self.assertNotIn("<script", page)
                links = re.findall(r'<link[^>]*href="([^"]*)"', page)
                self.assertTrue(links)
                self.assertLessEqual(set(links), set(payload["stylesheets"]))
                self.assertFalse(
                    [
                        s
                        for s in re.findall(r'src="([^"]*)"', page)
                        if not s.startswith("data:")
                    ]
                )
        # A stylesheet is fetched once, not once per page.
        assets = [t for t in self.fetched if t.startswith("/web/assets/")]
        self.assertEqual(len(assets), len(set(assets)))

    def test_images_elsewhere_are_not_opened(self):
        with (
            patch.object(module, "fetch", side_effect=AssertionError),
            self.assertLogs(module._logger, "WARNING"),
        ):
            page = self.Report._typst_inline(
                '<base href="http://odoo.test/"/><img src="http://169.254.169.254/x"/>',
                {},
                {},
                {},
            )
        self.assertNotIn("169.254", page)

    def test_images_at_the_public_address(self):
        """`report.url` can be internal while a page holds the public address."""
        parameters = self.env["ir.config_parameter"].sudo()
        parameters.set_str("web.base.url", "https://odoo.test")
        parameters.set_str("report.url", "http://127.0.0.1:8069")
        for src in ("/a.png", "http://127.0.0.1:8069/a.png", "https://odoo.test/a.png"):
            self.assertIn("data:image/png", self._inline(f'<img src="{src}"/>'))
        self.assertEqual(self.fetched, ["/a.png"] * 3)

    def test_the_host_is_named(self):
        """A `dbfilter` with %h or %d finds the database by the host."""
        self.env["ir.config_parameter"].sudo().set_str("report.url", "http://odoo.test")
        self._payload(self.partners[:1])
        self.assertTrue(self.fetched)
        self.assertEqual({e.get("HTTP_HOST") for e in self.environs}, {"odoo.test"})

    def test_only_bundles_are_kept(self):
        bundle = "/web/assets/d0dd3d9/web.report_assets_common.min.css"
        for url, fetched in (
            (bundle, 1),
            (bundle.replace("d0dd3d9", "1/d0dd3d9"), 1),
            (bundle.replace("d0dd3d9", "debug"), 2),
            ("/web/content/7/mine.css", 2),
        ):
            with self.subTest(url=url):
                for _again in range(2):
                    self._inline(f'<link rel="stylesheet" href="{url}"/>')
                self.assertEqual(self.fetched.count(url), fetched)
        # What is not a bundle can be private, so it is fetched as the user.
        self.assertIn("HTTP_COOKIE", self.environs[-1])

    def test_a_report_without_articles(self):
        """Core prints it as one body that belongs to no record."""
        view = self.env["ir.ui.view"].search(
            [("key", "=", "base_report_typst.test_report")]
        )
        view.arch = view.arch.replace('class="article"', 'class="page"')
        [document] = self._payload(self.partners, pages="1")["documents"]
        for partner in self.partners:
            self.assertIn(partner.name, document["body"])

    def test_paper_format(self):
        paper = self.report.paperformat_id
        sent = self._payload(self.partners[:1])["paperformat"]
        self.assertEqual(sent["format"], paper.format)
        self.assertEqual(sent["margin_top"], paper.margin_top)
        self.assertEqual(sent["orientation"], paper.orientation)
        self.assertEqual(
            self._payload(self.partners[:1], landscape=True)["paperformat"][
                "orientation"
            ],
            "Landscape",
        )
        overridden = self.Report._typst_paperformat(
            paper,
            None,
            {"data-report-margin-top": "5", "data-report-landscape": "True"},
        )
        self.assertEqual(overridden["margin_top"], 5)
        self.assertEqual(overridden["orientation"], "Landscape")

    def test_service_down(self):
        down = requests.ConnectionError("refused")
        with (
            patch.object(module.requests, "get", side_effect=down),
            self.assertLogs(module._logger, "WARNING"),
        ):
            self.assertEqual(self.Report.get_pdf_engine_state("typst"), "broken")
            with self.assertRaises(UserError):
                self.Report._render_qweb_pdf(self.report, self.partners[:1].ids)

    def test_service_stops_while_printing(self):
        with (
            patch.object(module.requests, "get", return_value=Answer()),
            patch.object(module.requests, "post", side_effect=requests.Timeout("slow")),
            patch.object(module, "fetch", side_effect=self._fetch),
            self.assertLogs(module._logger, "ERROR"),
            self.assertRaisesRegex(UserError, "does not answer"),
        ):
            self.Report._render_qweb_pdf(self.report, self.partners[:1].ids)

    def test_service_refuses(self):
        refusal = Answer(status_code=422, text="unknown paper format")
        with (
            patch.object(module.requests, "get", return_value=Answer()),
            patch.object(module.requests, "post", return_value=refusal),
            patch.object(module, "fetch", side_effect=self._fetch),
            self.assertLogs(module._logger, "ERROR"),
            self.assertRaisesRegex(UserError, "unknown paper format"),
        ):
            self.Report._render_qweb_pdf(self.report, self.partners[:1].ids)

    def test_other_engines_are_untouched(self):
        with patch.object(module.requests, "get", side_effect=AssertionError):
            self.Report.get_pdf_engine_state("wkhtmltopdf")
            self.assertEqual(
                self.Report.get_pdf_engine_state("no-such-engine"), "install"
            )
            with self.assertRaises(NotImplementedError):
                self.Report._run_pdf_engine("no-such-engine", "<p/>")


@tagged("post_install", "-at_install")
class TestTypstService(Common, HttpCase):
    """Real PDFs. Needs the service, and is skipped without it."""

    def setUp(self):
        super().setUp()
        with mute_logger(module._logger.name):
            state = self.Report.get_pdf_engine_state("typst")
        if state != "ok":
            if os.getenv("ODOO_TYPST_REQUIRED"):
                self.fail("the odoo-typst service does not answer")
            raise unittest.SkipTest("the odoo-typst service does not answer")
        # The pages the engine fetches from this process must see the test's records.
        # Core's Paper Muncher tests do the same.
        fetch, case = module.fetch, self

        def fetch_in_test(target, environ=None):
            environ = dict(environ or {})
            cookies = [environ.get("HTTP_COOKIE"), f"{TEST_CURSOR_COOKIE_NAME}=typst"]
            environ["HTTP_COOKIE"] = "; ".join(filter(None, cookies))
            with (
                patch.object(case, "http_request_key", "typst"),
                release_test_lock(),
                patch("odoo.tests.common._disable_flushing_cursor", True),
            ):
                return fetch(target, environ)

        self.startPatcher(patch.object(module, "fetch", fetch_in_test))

    def _text(self, pdf):
        """The text of each page, without its spaces: older versions of the PDF
        library also put one where two letters are set closer together."""
        reader = PdfFileReader(io.BytesIO(pdf))
        return ["".join(page.extract_text().split()) for page in reader.pages]

    def assertPrinted(self, text, page):
        self.assertIn("".join(text.split()), page)

    def test_one_record(self):
        pdf = self.Report._render_qweb_pdf(self.report, self.partners[2].ids)[0]
        [page] = self._text(pdf)
        self.assertPrinted("Name: Typst `Three` #panic()", page)
        self.assertPrinted("Head Typst", page)
        self.assertPrinted("Page 1 of 1", page)

    def test_records_are_split_into_their_own_files(self):
        streams = self.Report._render_qweb_pdf_prepare_streams(
            self.report, {}, self.partners.ids
        )
        self.assertEqual(list(streams), self.partners.ids)
        pages = [self._text(s["stream"].getvalue()) for s in streams.values()]
        self.assertEqual([len(p) for p in pages], [2, 1, 1])
        self.assertPrinted("Page 2 of 2", pages[0][1])
        for text, partner in zip(pages, self.partners, strict=True):
            self.assertPrinted(partner.name, text[0])

    def test_a_pdf_without_a_report(self):
        pdf = self.Report._run_pdf_engine_without_processing(
            "typst", ["<p>One</p>", "<p>Two</p>"], header="<div>Same</div>"
        )
        pages = self._text(pdf)
        self.assertEqual(len(pages), 2)
        self.assertTrue(all("Same" in page for page in pages))
