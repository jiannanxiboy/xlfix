"""Exercise the shipped desktop page against replies from a real Rust session.
No Office, registry, network, private sample, or native dialogs are required.
"""
import argparse
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from playwright.sync_api import sync_playwright

EXCEL = Path(__file__).resolve().parents[1]
INIT = """
window.chrome ??= {};
const listeners = new Set();
window.sent = [];
window.violations = 0;
window.deliver = data => listeners.forEach(fn => fn({data}));
window.chrome.webview = {
    addEventListener(name, fn) { if (name === 'message') listeners.add(fn) },
    removeEventListener(name, fn) { listeners.delete(fn) },
    postMessage(command) { window.sent.push(structuredClone(command)) },
    postMessageWithAdditionalObjects(command, objects) {
        if (command.op !== 'drop' || objects.length !== 1 || !(objects[0] instanceof File)) throw Error();
        window.sent.push(command)
    }
};
addEventListener('securitypolicyviolation', () => violations++);
window.Worker = class { constructor(){ throw Error('unexpected worker') } };
URL.createObjectURL = () => { throw Error('unexpected Blob') };
"""


def build(folder):
    path = folder / "transcript.json"
    run = subprocess.run(
        ["cargo", "test", "--locked", "-p", "xlfix-desktop", "--message-format=json-render-diagnostics",
         "session_handshake_replay_cancellation_and_result_lifetime"],
        cwd=EXCEL, stdout=subprocess.PIPE, env=dict(os.environ, XLFIX_TEST_TRANSCRIPT=str(path)))
    if run.returncode:
        print(run.stdout[-3000:].decode("utf-8", errors="replace"))
        run.check_returncode()
    artifacts = [json.loads(line) for line in run.stdout.splitlines() if line.startswith(b"{")]
    out, = [Path(a["out_dir"]) for a in artifacts if a["reason"] == "build-script-executed"
            and (Path(a["out_dir"]) / "desktop.json").exists()]
    html = out / "desktop.html"
    meta = json.loads((out / "desktop.json").read_bytes())
    assert meta["sha256"] == hashlib.sha256(html.read_bytes()).hexdigest()
    assert meta["excel"] and "wasm_sha256" not in meta
    return html, meta, json.loads(path.read_bytes())


def assert_default_choices(page):
    checked = page.eval_on_selector_all("[data-rule]", """rows => rows.map(row =>
        [row.dataset.rule, row.querySelector('[role=checkbox]').getAttribute('aria-checked')])""")
    assert len(checked) == 4 and dict(checked) == {"formula": "true", "copies": "true", "dead-names": "false", "unused-names": "false"}


def exercise(p, html, tx):
    errors = []
    p.set_default_timeout(4000)
    p.on("pageerror", lambda e: errors.append(str(e)))
    p.on("request", lambda r: errors.append(r.url) if not r.url.startswith("file:") else None)
    p.add_init_script(INIT)
    p.goto(html.as_uri())

    def deliver(data):
        p.evaluate("data => deliver(data)", data)

    def take(op):
        p.wait_for_function("() => window.sent.length > 0")
        msg = p.evaluate("sent.shift()")
        assert msg["op"] == op, msg
        return msg

    assert take("ready") == {"op": "ready", "bridge": 1, "protocol": "0.2"}
    assert not p.query_selector("#choose")
    deliver({"kind": "present"})
    take("painted")
    assert not p.query_selector("#file, #engine, #download")
    deliver({"kind": "theme", "dark": True})
    p.locator("#theme[aria-label='切换浅色模式']").wait_for()
    p.click("#theme")
    p.click("#choose")
    assert take("pick") == {"op": "pick"}
    deliver({"kind": "rejected", "code": "MACRO_ENABLED"})
    assert "宏" in p.inner_text("[role=alert]")

    selected = deepcopy(tx["selected"])
    selected["file"]["origin"] = "dirty"
    deliver(selected)
    assert take("analyze") == {"op": "analyze", "ticket": 1, "request": 2}
    for event in tx["events"]:
        deliver(event)
    for key, req in (("regular", 3), ("single", 4)):
        command = take("preview")
        assert command["ticket"] == 1 and command["request"] == req
        assert command["options"]["scope"] == "optimize"
        assert (command["options"].get("dead_names") == "single") == (key == "single")
        deliver(tx[key])
    assert take("review") == {"op": "review", "ticket": 1}
    assert "未包含" in p.inner_text("#source")
    assert_default_choices(p)
    p.click("#diagnosis-tab")
    p.locator(".performance").wait_for()
    p.click("#view-size")
    p.locator("#allocation").wait_for()
    p.click("#plan-tab")
    p.click("[data-rule=dead-names] [role=checkbox]")
    assert p.is_visible("#confirm-note") and p.evaluate("sent.length") == 0
    p.click("#execute")
    assert not p.locator("dialog:modal").count()
    execute = take("execute")
    assert set(execute) == {"op", "ticket", "request", "singles", "selected", "confirmed"}
    actions = tx["regular"]["data"]["actions"]
    lossy, = [a["id"] for a in actions if a["rule"] == "dead-names"]
    assert execute["confirmed"] == [lossy] and lossy in execute["selected"]
    assert not execute["singles"] and execute["request"] == 5
    # A response for a different window or prior request cannot finish this task.
    deliver({**tx["dismissed"], "ticket": 99})
    deliver(tx["regular"])
    assert p.is_visible("#cancel")
    deliver(tx["dismissed"])
    assert p.is_visible("#confirm-note")
    p.click("[data-rule=dead-names] [role=checkbox]")
    p.click("#all-建议修复")
    p.click("#execute")
    execute = take("execute")
    assert execute["selected"] == execute["confirmed"] == []
    deliver(tx["conflict"])
    assert "已存在" in p.inner_text("[role=alert]")
    p.click("#execute")
    assert take("execute")["request"] == 7
    deliver(tx["done"])
    assert take("release") == {"op": "release", "ticket": 1}
    assert "副本已保存" in p.inner_text("#page-title")
    assert not p.query_selector("#download")
    p.click("#reveal")
    assert take("reveal") == {"op": "reveal"}
    deliver({"kind": "reveal_failed"})
    assert "文件夹" in p.inner_text("[role=alert]")
    p.click("#help")
    p.click("#help-log")
    p.click("#log-toggle")
    log = p.input_value("#log-preview")
    for text in ("excel_webview2", "review.ready", "save.dismiss", "save.complete", "OUTPUT_EXISTS"):
        assert text in log, text
    for text in ("原件.xlsx", "副本.xlsx", "Sheet_TopSecret", "RemoveMe", "wasm_mib=", lossy):
        assert text not in log, text
    p.keyboard.press("Escape")
    p.click("#clear")
    take("home")

    # Reuse the page. The JS side has no path to send, only the drop object.
    p.evaluate("""() => {
        const dataTransfer = new DataTransfer();
        dataTransfer.items.add(new File(['test'], 'demo.xlsx'));
        window.dispatchEvent(new DragEvent('drop', {dataTransfer}));
    }""")
    assert take("drop") == {"op": "drop"}
    selected["file"].update(ticket=2, origin="snapshot")
    deliver(selected)
    assert take("analyze")["ticket"] == 2
    p.click("#cancel")
    assert take("cancel") == {"op": "cancel", "ticket": 2}
    assert p.is_disabled("#cancel")
    deliver(tx["cancelled"])
    assert take("release")["ticket"] == 2
    assert "已取消" in p.inner_text("[role=alert]")
    # Cancel can cross a successful analyze response already queued by Rust.
    # No review should be resurrected from that response.
    selected["file"]["ticket"] = 3
    deliver(selected)
    assert take("analyze")["ticket"] == 3
    p.click("#cancel")
    assert take("cancel")["ticket"] == 3
    deliver({**tx["events"][-1], "ticket": 3})
    assert take("release")["ticket"] == 3
    assert p.is_visible("#choose") and not p.is_visible("#execute")
    assert not errors and p.evaluate("violations === 0 && sent.length === 0"), errors


def compare_web(browser, folder, desktop, tx):
    """An independently built Worker/WASM must give the same decisions and evidence."""
    html = EXCEL.parents[1] / "dist/xlfix-web.html"
    meta = json.loads(html.with_suffix(".json").read_bytes())
    assert meta["sha256"] == hashlib.sha256(html.read_bytes()).hexdigest()
    for field in ("version", "sdk", "engine", "protocol", "ui_source_sha256", "style_sha256"):
        assert desktop[field] == meta[field], f"Rebuild both clients, mismatched {field}"
    page = browser.new_page(offline=True, viewport={"width": 990, "height": 700})
    page.set_default_timeout(12000)
    page.add_init_script("""
        window.replies = [];
        window.Worker = class extends Worker {
            constructor(...args) {
                super(...args);
                this.addEventListener('message', ({data}) => {
                    if (['analysis', 'plan'].includes(data.type)) replies.push(data.data)
                });
            }
        };
    """)
    page.goto(html.as_uri())
    page.set_input_files("#file", str(folder/"transcript.xlsx"))
    page.locator("#execute").wait_for()
    actual = page.evaluate("replies")
    expected = [tx["events"][-1]["data"], tx["regular"]["data"], tx["single"]["data"]]
    assert len(actual) == len(expected)
    for i, (web, native) in enumerate(zip(actual, expected)):
        assert web == native, (i, [key for key in set(web) | set(native) if web.get(key) != native.get(key)])
    assert_default_choices(page)
    page.click("#execute")
    with page.expect_download() as download:
        page.click("#download")
    assert download.value.path().read_bytes() == (folder / "transcript.native.xlsx").read_bytes()
    print("Browser WASM = Excel native (analysis, performance, storage, both plans and output)")
    page.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--compare-web", action="store_true", help="Requires a fresh dist/xlfix-web.html")
    args = parser.parse_args()
    with TemporaryDirectory() as tmp, sync_playwright() as pw:
        html, metadata, transcript = build(Path(tmp))
        browser = pw.chromium.launch()
        try:
            if args.compare_web:
                compare_web(browser, Path(tmp), metadata, transcript)
            for width, height in ((990, 700), (480, 600)):
                page = browser.new_page(offline=True, viewport={"width": width, "height": height})
                exercise(page, html, transcript)
                page.close()
                print(f"Desktop Vue + Rust transcript OK ({width}x{height})")
        finally:
            browser.close()
