"""Offline acceptance of the P00.3 wireframes; no server or bundled browser required."""
import argparse
from pathlib import Path
from playwright.sync_api import sync_playwright


def run(executable):
    url = (Path(__file__).parent / "wireframes.html").resolve().as_uri()
    with sync_playwright() as pw:
        browser = pw.chromium.launch(executable_path=executable, headless=True)
        page = browser.new_page(viewport={"width": 1280, "height": 720})
        unexpected = []
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.on("request", lambda r: unexpected.append(r.url) if not r.url.startswith("file:") else None)
        page.goto(url)
        assert page.locator("#manager").is_visible() and not page.locator("#overlay").is_visible()
        assert page.get_by_role("button", name="Установить", exact=True).is_disabled()
        page.get_by_role("button", name="Пресеты", exact=True).focus()
        page.keyboard.press("Enter")
        page.locator("#look").select_option("Cinematic")
        page.locator("#quality").select_option("Quality")
        assert page.locator("#draft").inner_text() == "Cinematic / Quality"
        assert page.get_by_role("button", name="Применить в игре").is_disabled()
        for value, marker in (("pending", "ещё нет"), ("conflict", "не применены"), ("applied", "совпали")):
            page.locator("#scenario").select_option(value)
            assert marker in page.locator("#receipt").inner_text()
        page.locator("#look").select_option("Natural")
        assert page.locator("#scenario").input_value() == "offline"
        page.locator("#language").click()
        assert page.locator("html").get_attribute("lang") == "en"
        assert page.locator("#manager-title").inner_text() == "Presets"
        assert "Nothing was sent" in page.locator("#receipt").inner_text()
        page.locator("#link-overlay").focus()
        page.keyboard.press("Enter")
        page.locator("#overlay").wait_for()
        page.get_by_text("Why are controls unavailable?").focus()
        page.keyboard.press("Space")
        assert page.locator("details").get_attribute("open") is not None
        assert page.get_by_text("Not measured", exact=True).is_visible()
        for width in (960, 640, 320):
            page.set_viewport_size({"width": width, "height": 740})
            for view in ("overlay", "manager"):
                page.locator("#link-" + view).click()
                page.locator("#" + view).wait_for()
                assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), (width, view)
        page.reload()
        assert page.locator("#draft").text_content() == "Natural / Balanced"
        assert not errors, errors
        assert not unexpected, unexpected
        browser.close()
    print("PASS: RU/EN, panels, keyboard, offline/pending/conflict/matching ACK, "
          "draft reset, widths 960/640/320, no remote requests or JavaScript errors.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("chromium", help="Path to local Chromium-based executable")
    run(parser.parse_args().chromium)
