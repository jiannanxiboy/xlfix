"""Export the Vue home screen and live hit rectangle for the temporary Win32 control."""
import io
from pathlib import Path
import zlib

from PIL import Image
from playwright.sync_api import sync_playwright

OUT = Path(__file__).resolve().parent / "out"
WIDTH, HEIGHT = 990, 700

def export():
    with sync_playwright() as p:
        browser = p.chromium.launch()
        errors, requests = [], []
        for theme in ("light", "dark"):
            page = browser.new_page(viewport=dict(width=WIDTH, height=HEIGHT), color_scheme=theme, offline=True)
            page.on("pageerror", lambda e: errors.append(str(e)))
            page.on("request", lambda r: requests.append(r.url) if not r.url.startswith("file:") else None)
            page.add_init_script("""window.events = []; window.chrome ??= {};
              window.chrome.webview = {addEventListener(){}, postMessage(s){ events.push(s) }}""")
            page.goto((OUT / "app.html").as_uri())
            page.locator("#choose").wait_for(timeout=4000)
            for _ in range(80):
                if page.evaluate("events.includes('painted')"):
                    break
                page.wait_for_timeout(50)
            assert page.evaluate("events.includes('painted')"), errors
            page.evaluate("document.documentElement.dataset.boot = ''")
            page.evaluate("document.fonts.ready")
            box = page.locator("#drop").bounding_box()
            button = page.locator("#choose").bounding_box()
            assert box and button and box["y"] + box["height"] < HEIGHT
            assert not errors and not requests, (errors, requests)
            dims = [WIDTH, HEIGHT, int(box["x"]), int(box["y"]), int(box["x"] + box["width"]),
                    int(box["y"] + box["height"]), round(button["x"] + button["width"]/2),
                    round(button["y"] + button["height"]/2)]
            if theme == "light":
                (OUT / "geometry.rs").write_text(str(dims), encoding="ascii")
            else:
                assert str(dims) == (OUT / "geometry.rs").read_text(encoding="ascii")
            for state in ("", "-hot", "-busy"):
                if state == "-hot":
                    page.locator("#choose").hover()
                elif state == "-busy":
                    page.mouse.move(0, 0)
                    page.locator("#choose").click()
                    assert page.evaluate("events.filter(e => e === 'open').length") == 1
                    page.mouse.move(0, 0)
                    page.locator(".drop-actions").evaluate("el => el.textContent='已选择工作簿，正在载入诊断界面…'")
                png = page.screenshot(animations="disabled")
                # Encode the browser's exact test frame in the top-down 32-bit Windows DIB format.
                pixels = Image.open(io.BytesIO(png)).convert("RGB").tobytes("raw", "BGRX")
                (OUT / (theme + state + ".z")).write_bytes(zlib.compress(pixels, 9))
            print(theme, dims, "Vue bridge and native hit target OK")
            page.close()
        browser.close()

if __name__ == "__main__":
    export()
