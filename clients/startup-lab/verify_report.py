"""Check the standalone comparison in an offline browser, without opening an OS window."""
from argparse import ArgumentParser
from pathlib import Path

from playwright.sync_api import sync_playwright

LAB = Path(__file__).resolve().parent

def verify(report, screenshots):
    errors, network = [], []
    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(offline=True, viewport={"width":1320, "height":920})
        page.set_default_timeout(4000)
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on("request", lambda r: network.append(r.url) if not r.url.startswith(("file:", "data:")) else None)
        page.goto(report.resolve().as_uri())
        assert not errors, errors
        assert page.locator("#windows .scene").count() == 3
        assert page.locator("#flow tr").count() == 4
        assert page.locator("#cost tr").count() == 2
        assert page.locator("#display tr").count() == 2

        def phases():
            return page.locator(".scene").evaluate_all("els=>els.map(x=>x.dataset.phase)")

        def jump(value):
            page.locator("#clock").evaluate("""(el,v) => {
                el.value = v === 'max' ? el.max : String(v)
                el.dispatchEvent(new Event('input', {bubbles:true}))
            }""",value)

        def select(tab, value):
            button = page.locator(f'#{tab} button[value="{value}"]')
            button.click()
            assert button.get_attribute("aria-pressed") == "true"
            assert page.locator(f'#{tab} button[aria-pressed="true"]').count() == 1

        def check_images():
            page.evaluate("Promise.all([...document.images].map(img=>img.decode()))")
            assert page.evaluate("[...document.images].every(img=>img.naturalWidth===990 && img.naturalHeight===700)")
            assert not page.locator("body").get_by_text("NaN").count()

        if screenshots:
            screenshots.mkdir(exist_ok=True, parents=True)
        check_images()
        for width in (1320, 820, 590, 375, 320):
            page.set_viewport_size({"width":width,"height":900})
            assert page.evaluate("document.documentElement.scrollWidth<=innerWidth"), width
            if screenshots and width in (1320,375):
                page.screenshot(path=screenshots / f"report-{width}.png",full_page=True)
        page.set_viewport_size({"width":1320,"height":920})
        assert phases() == ["full","full","native"]
        jump(0)
        assert phases()==["start"]*3
        jump("max")
        page.locator("#play").click()
        page.wait_for_timeout(100)
        page.locator("#play").click()
        assert page.locator("#clock").evaluate("el=>Number(el.value)>0 && Number(el.value)<Number(el.max)")
        page.emulate_media(color_scheme="dark")
        for cpu in ("all","two"):
            select("cpu",cpu)
            for render in ("-sw",""):
                select("render",render)
                for strategy in ("fast","defer"):
                    select("strategy",strategy)
                    jump(0)
                    assert phases()==["start"]*3
                    jump("max")
                    assert phases()==["full","full","full" if strategy=="fast" else "native"]
                    check_images()
                select("dwell","quick")
                quick=page.locator("#flow").inner_text()
                select("dwell","flow")
                assert page.locator("#flow").inner_text() != quick
        page.locator("details:not([open]) summary").first.click()
        assert page.locator("details[open]").count()==2
        if screenshots:
            page.screenshot(path=screenshots/"report-dark.png", full_page=True)
        assert not errors and not network, (errors,network)
        browser.close()
    print("Offline report OK: 5 widths, 2 themes, 4 controls, time slider, playback, screenshots, no external requests")

if __name__=="__main__":
    ap = ArgumentParser(description=__doc__)
    ap.add_argument("report",type=Path,nargs="?",default=LAB/"compare.html")
    ap.add_argument("--screenshots",type=Path)
    args=ap.parse_args()
    verify(args.report, args.screenshots)
