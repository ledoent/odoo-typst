# Copyright 2026 Ledo Enterprises
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl).
"""Fetch a URL of this Odoo from inside the current process.

A report's stylesheets, barcodes and images are served by Odoo itself. Asking for
them over HTTP needs a second worker while the first one waits, and when every
worker prints at the same time there is none left. Core's Paper Muncher engine
avoids that by calling the WSGI application directly. So does this.
"""

import sys
import threading
from io import BytesIO
from urllib.parse import unquote

from odoo.http.router import root
from odoo.http.server_log import reset_thread_info, run_in_isolated_context


def fetch(target, environ=None):
    """GET ``target`` (path and query).

    :returns: ``(status, content type, body)``
    """
    if not hasattr(threading.current_thread(), "query_count"):
        reset_thread_info()  # set by the HTTP server, but not in crons and shells
    return run_in_isolated_context(_fetch, target, environ or {})


def _fetch(target, extra_environ):
    path, _, query = target.partition("?")
    environ = {
        "REQUEST_METHOD": "GET",
        "SCRIPT_NAME": "",
        "PATH_INFO": unquote(path, "latin-1"),
        "QUERY_STRING": query,
        "REQUEST_URI": target,
        "RAW_URI": target,
        "SERVER_PROTOCOL": "HTTP/1.0",
        "HTTP_HOST": "localhost",
        "wsgi.version": (1, 0),
        "wsgi.url_scheme": "http",
        "wsgi.input": BytesIO(),
        "wsgi.errors": sys.stderr,
        "wsgi.multithread": False,
        "wsgi.multiprocess": False,
        "wsgi.run_once": False,
        **extra_environ,
    }
    status, headers = 0, {}

    def start_response(status_line, header_list, exc_info=None):
        nonlocal status, headers
        status = int(status_line.partition(" ")[0])
        headers = {name.lower(): value for name, value in header_list}

    chunks = root(environ, start_response)
    try:
        body = b"".join(chunks)
    finally:
        if hasattr(chunks, "close"):
            chunks.close()
    if sendfile := headers.get("x-sendfile"):
        with open(sendfile, "rb") as file:
            body = file.read()
    return status, headers.get("content-type", ""), body
