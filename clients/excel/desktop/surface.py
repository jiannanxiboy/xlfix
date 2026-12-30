"""Compile the actual Vue landing page to Win32 32-bit surfaces and native hit targets.
Only blank product states are rendered. Neither a workbook nor a user profile is used.
"""
import io
from pathlib import Path
import sys
import zlib

from PIL import Image
from playwright.sync_api import sync_playwright

WIDTH, HEIGHT = 990, 700
# Order matches the native tab order and the entry::paint state table.
TARGETS = ("#drop", "#choose", "#help", "#theme")
BOOT = """
window.chrome ??= {};
window.commands = [];
window.chrome.webview = {
    addEventListener(name, fn){ this.receive = fn }, removeEventListener(){},
    postMessage(cmd) { window.commands.push(cmd.op) }
};
"""

def bounds(page, selector):
    b = page.locator(selector).bounding_box()
    assert b and 0 <= b["x"] < b["x"] + b["width"] <= WIDTH
    assert 0 <= b["y"] < b["y"] + b["height"] <= HEIGHT
    return [round(b["x"]), round(b["y"]), round(b["x"]+b["width"]), round(b["y"]+b["height"])]

def label(page, selector):
    element = page.locator(selector)
    value = (element.get_attribute("aria-label") or element.inner_text()).strip()
    assert value and "\0" not in value
    # Export code units instead of injecting product strings into Rust source.
    data = value.encode("utf-16-le") + b"\0\0"
    return "&" + str([int.from_bytes(data[i:i+2], "little") for i in range(0, len(data), 2)])


def export(out):
    with sync_playwright() as p:
        browser = p.chromium.launch()
        files, errors = [], []
        targets, names = None, {}
        for scale in (1, 2):
            for theme in ("light", "dark"):
                page = browser.new_page(viewport={"width": WIDTH, "height": HEIGHT}, offline=True,
                                        device_scale_factor=scale, color_scheme=theme)
                page.on("pageerror", lambda e: errors.append(str(e)))
                page.on("request", lambda r: errors.append(r.url) if not r.url.startswith("file:") else None)
                page.add_init_script(BOOT)
                page.goto((out/"desktop.html").resolve().as_uri())
                page.locator(".app[inert] .processing").wait_for(timeout=4000)
                page.evaluate("document.fonts.ready")
                assert not page.locator("#cancel, #choose, #help, #theme").count()
                opening = page.screenshot(animations="disabled")
                page.evaluate("chrome.webview.receive({data:{kind:'present'}})")
                page.locator("#choose").wait_for(timeout=4000)
                # Fail if Vue gains a new action with no native counterpart.
                actions = page.locator("button:visible, a:visible, input:visible, [role=button]:visible")
                assert sorted(actions.evaluate_all("els => els.map(el => el.id)")) == [
                    "choose", "help", "home", "theme"], "Update the native picker for new home actions"
                labels = "[" + ",".join(label(page, s) for s in TARGETS) + "]"
                assert names.setdefault(theme, labels) == labels
                rects = [bounds(page, s) for s in TARGETS]
                if targets is None:
                    targets = rects
                assert rects == targets, "Native targets must agree between color schemes and DPI variants"
                assert page.evaluate("commands.includes('ready')") and not errors, errors
                for state in ("idle", "hover", "opening"):
                    if state == "hover":
                        page.locator("#choose").hover()
                        page.wait_for_timeout(230)
                    if state == "opening":
                        page.locator("#choose").click()
                        assert page.evaluate("commands.filter(op=>op==='pick').length") == 1
                    shot = opening if state == "opening" else page.screenshot(animations="disabled")
                    dib = Image.open(io.BytesIO(shot)).convert("RGB").tobytes("raw", "BGRX")
                    assert len(dib) == WIDTH*HEIGHT*scale*scale*4
                    file = f"home-{theme}-{scale}-{state}.z"
                    (out/file).write_bytes(zlib.compress(dib, 6))
                    files.append('include_bytes!("' + file + '")')
                page.close()
        browser.close()
        assert not errors, errors
    (out/"entry.rs").write_text(
        f"pub const WIDTH:i32={WIDTH};\npub const HEIGHT:i32={HEIGHT};\n"
        f"const TARGETS:[[i32;4];4]={targets};\n"
        f"const LABELS:[[&[u16];4];2]=[{names['light']},{names['dark']}];\n"
        "static PIXELS:[&[u8];12]=[\n    " + ",\n    ".join(files) + "\n];\n", encoding="ascii")
    print("Native home exported from Vue", targets)

if __name__ == "__main__":
    export(Path(sys.argv[1]))
