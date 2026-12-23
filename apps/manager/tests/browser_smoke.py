"""Check the real production frontend, with an isolated headless browser, no native IPC."""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
from urllib.parse import urlsplit
from playwright.sync_api import sync_playwright


class Quiet(SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def check(chromium):
    dist = Path(__file__).resolve().parents[1] / "dist"
    assert (dist / "index.html").is_file(), "build the production frontend first"
    with ThreadingHTTPServer(("127.0.0.1", 0), partial(Quiet, directory=str(dist))) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            with sync_playwright() as pw:
                browser = pw.chromium.launch(executable_path=chromium)
                try:
                    page = browser.new_page(viewport={"width": 1060, "height": 710})
                    failures, remote = [], []
                    page.on("pageerror", lambda e: failures.append(str(e)))
                    page.on("request", lambda r: remote.append(r.url)
                            if urlsplit(r.url).netloc != f"127.0.0.1:{server.server_port}" else None)
                    page.goto(f"http://127.0.0.1:{server.server_port}/")
                    assert page.get_by_role("status").inner_text() == "Веб-предпросмотр"
                    assert page.get_by_role("button", name="Установить", exact=True).is_disabled()
                    page.keyboard.press("Tab")
                    assert page.locator(":focus").inner_text() == "К основному содержимому"
                    page.keyboard.press("Enter")
                    assert page.locator(":focus").get_attribute("id") == "content"
                    page.get_by_role("button", name="Switch to English").click()
                    assert page.locator("html").get_attribute("lang") == "en"
                    assert page.get_by_role("status").inner_text() == "Web preview"
                    assert page.get_by_role("button", name="Refresh status").is_disabled()
                    page.get_by_text("What does the manager check?", exact=True).focus()
                    page.keyboard.press("Space")
                    assert page.locator("details").get_attribute("open") is not None
                    assert page.get_by_text("No session data", exact=True).is_visible()
                    for width in (960, 640, 320):
                        page.set_viewport_size({"width": width, "height": 710})
                        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), width
                    assert not failures, failures
                    assert not remote, remote
                finally:
                    browser.close()
        finally:
            server.shutdown()
    print("PASS: built React screen, RU/EN, semantic keyboard path, no invented game data, "
          "responsive widths, no external requests or JS errors.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("chromium", help="Path to local Chromium-based executable")
    check(parser.parse_args().chromium)
