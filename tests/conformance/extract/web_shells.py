# SPDX-License-Identifier: Apache-2.0
"""Record jinja2 renders of the admin web shells for the minijinja port.

For every language in apps/omlx-web/omlx_web/i18n and each of login.html,
dashboard.html and chat.html, this renders the page through the unchanged
omlx_web.routes module (WebUIHost, _sync_locale, TemplateResponse) and records
the context together with the length and SHA-256 of the response body.

Run from the repository root:

    python -m tests.conformance.extract.web_shells [--out DIR] [--dump DIR]

--dump also writes every rendered page as <lang>-<page> for diffing.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
WEB_ROOT = REPO_ROOT / "apps" / "omlx-web"
DEFAULT_OUT = REPO_ROOT / "tests" / "conformance" / "goldens" / "unit" / "web_shells"
PAGES = ("login.html", "dashboard.html", "chat.html")
VERSION = "1.2.3-golden"
STATIC_VERSION = 1_700_000_000
API_KEY = "sk-'<&>\"é"
CUSTOM_THEME = {
    "light": {"accent": "#ff0000", "surface": "</script><b>"},
    "dark": {"accent": "#00ff00"},
}


def _languages() -> list[str]:
    return sorted(p.stem for p in (WEB_ROOT / "omlx_web" / "i18n").glob("*.json"))


def render_all() -> list[tuple[dict, str]]:
    sys.path.insert(0, str(WEB_ROOT))
    from omlx_web import routes
    from omlx_web.routes import WebUIHost
    from starlette.requests import Request

    state: dict = {}

    async def require_admin(request):
        return True

    routes.set_host(
        WebUIHost(
            version=VERSION,
            require_admin=require_admin,
            is_admin=lambda request: False,
            ui_language=lambda: state["language"],
            main_api_key=lambda: state["api_key"],
            custom_theme=lambda: state["custom_theme"],
        )
    )
    routes.templates.env.globals["static"] = lambda path: (
        f"/admin/static/{path}?v={STATIC_VERSION}"
    )
    request = Request(
        {
            "type": "http",
            "method": "GET",
            "path": "/admin",
            "headers": [],
            "query_string": b"",
            "server": ("127.0.0.1", 8000),
            "scheme": "http",
            "root_path": "",
        }
    )
    results = []
    for index, language in enumerate(_languages()):
        state["language"] = language
        state["api_key"] = API_KEY if index % 2 == 0 else None
        state["custom_theme"] = CUSTOM_THEME if index % 3 == 0 else None
        routes._sync_locale()
        for page in PAGES:
            if page == "login.html":
                context = {"api_key_configured": bool(state["api_key"])}
            elif page == "chat.html":
                context = {"api_key": state["api_key"] or ""}
            else:
                context = {}
            response = routes.templates.TemplateResponse(request, page, dict(context))
            body = bytes(response.body)
            case = {
                "language": language,
                "page": page,
                "version": VERSION,
                "static_version": STATIC_VERSION,
                "main_api_key": state["api_key"],
                "custom_theme": state["custom_theme"],
                "context": context,
                "length": len(body),
                "sha256": hashlib.sha256(body).hexdigest(),
            }
            results.append((case, body.decode("utf-8")))
    return results


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=DEFAULT_OUT)
    parser.add_argument("--dump", type=Path, default=None)
    args = parser.parse_args(argv)
    results = render_all()
    args.out.mkdir(parents=True, exist_ok=True)
    with open(args.out / "renders.jsonl", "w", encoding="utf-8") as handle:
        for case, _ in results:
            handle.write(json.dumps(case, sort_keys=True, ensure_ascii=False) + "\n")
    if args.dump is not None:
        args.dump.mkdir(parents=True, exist_ok=True)
        for case, html in results:
            (args.dump / f"{case['language']}-{case['page']}").write_text(
                html, encoding="utf-8"
            )
    return 0


if __name__ == "__main__":
    sys.exit(main())
