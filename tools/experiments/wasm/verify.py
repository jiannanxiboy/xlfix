"""Run the actual offline HTML against the verified private baseline. Windows / Chromium."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
from zipfile import ZipFile

import psutil
from playwright.sync_api import sync_playwright
from build import OUT, ROOT

sys.path.insert(0, str(ROOT / "tools"))
from check_baseline import BASE, current_goals

MIB = 1 << 20
MONITOR = """
window.lab = {maxGap: 0, ticks: 0, violations: 0};
addEventListener("securitypolicyviolation", () => lab.violations++);
let last;
setInterval(() => {
    const now = performance.now();
    if (last && lab.watch) {
        lab.maxGap = Math.max(lab.maxGap, now-last);
        lab.ticks++;
    }
    last = now;
}, 16);
window.Worker = class extends Worker {
    constructor(...args) {
        super(...args);
        this.addEventListener('message', ({data:m}) => {
            if(m.type === "error") lab.error = m.code;
            if(m.type === "analysis") lab.analysis = m;
            if(m.type === "result") {
                lab.result = {stats:m.stats, data:m.data};
                lab.watch = false;
            }
        });
    }
    postMessage(m, ...other) {
        if(m.type === "inspect") {
            if(lab.limit !== undefined) m.budget = lab.limit;
            Object.assign(lab, {maxGap:0,ticks:0,error:null,result:null,analysis:null,watch:true});
            last = performance.now();
        }
        super.postMessage(m, ...other);
    }
};
"""


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def frozen_plan(path):
    return current_goals(json.loads(path.read_text(encoding="utf8")))


def require(ok, label):
    if not ok:
        raise RuntimeError(label)


class Memory:
    """Sample Windows private bytes for the dedicated browser, excluding Python/driver."""
    def __init__(self, browser):
        info = browser.new_browser_cdp_session().send("SystemInfo.getProcessInfo")
        self.procs = [psutil.Process(p["id"]) for p in info["processInfo"]]
        self.stop = threading.Event()
        self.base = self.peak = self.read()
        self.thread = threading.Thread(target=self.sample, daemon=True)
        self.thread.start()

    def read(self):
        total = 0
        for p in self.procs:
            try:
                total += p.memory_info().private
            except psutil.NoSuchProcess:
                continue
        return total

    def sample(self):
        while not self.stop.wait(0.02):
            self.peak = max(self.peak, self.read())

    def finish(self):
        self.stop.set()
        self.thread.join()
        self.peak = max(self.peak, self.read())
        return dict(base_bytes=self.base, peak_bytes=self.peak, delta_bytes=self.peak - self.base)


def compare_parts(original, actual):
    if original.suffix == ".xls":
        return [] if sha(original) == sha(actual) else ["BIFF"]
    different = []
    with ZipFile(original) as a, ZipFile(actual) as b:
        require(a.namelist() == b.namelist(), "Unexpected change to ZIP order or members")
        for x, y in zip(a.infolist(), b.infolist()):
            with a.open(x) as left, b.open(y) as right:
                while True:
                    block = left.read(MIB)
                    if block != right.read(MIB):
                        different.append(x.filename)
                        break
                    if not block:
                        break
    return different


class Session:
    def __init__(self, pw, channel, online=False):
        self.browser = pw.chromium.launch(channel=channel or None)
        self.requests = []
        context = self.browser.new_context(offline=not online, accept_downloads=True,
                                           service_workers="block", viewport={"width": 1280, "height": 900})
        context.add_init_script(MONITOR)
        # Never serve the repository, even in the simulated online-origin control.
        static = "https://xlfix.test/"
        def route(r):
            if online and r.request.url == static and r.request.is_navigation_request():
                r.fulfill(path=OUT, content_type="text/html; charset=utf-8")
            elif r.request.url.startswith(("http:", "https:")):
                r.abort()
            else:
                r.continue_()
        context.route("**/*", route)
        context.on("request", lambda r: self.requests.append(r.resource_type)
                   if r.url.startswith(("http:", "https:")) else None)
        self.page = p = context.new_page()
        p.on("websocket", lambda _: self.requests.append("websocket"))
        p.on("pageerror", lambda err: self.requests.append("script-error"))
        p.set_default_timeout(90000)
        p.goto(static if online else OUT.as_uri())
        p.wait_for_selector('body[data-state="ready"]')
        require(p.evaluate("navigator.onLine") == online, "Unexpected browser network state")
        require(self.requests == (["document"] if online else []), self.requests)
        self.requests.clear()

    def check_network(self):
        require(not self.requests and not self.page.evaluate("lab.violations"), "Request, page or CSP error")

    def select(self, src, scope, codec):
        p = self.page
        if p.locator("#clear").is_visible():
            p.click("#clear")
        p.select_option("#codec", codec)
        p.locator("label", has=p.locator("#" + scope)).first.click()
        p.set_input_files("#file", src.resolve())

    def wait(self, state):
        p = self.page
        p.wait_for_function("s => [s, 'error'].includes(document.body.dataset.state)", arg=state)
        require(p.get_attribute("body", "data-state") == state, p.inner_text("#details"))

    def run(self, src, scope, codec, output):
        self.select(src, scope, codec)
        p = self.page
        meter = Memory(self.browser)
        try:
            p.click("#action")
            self.wait("preview")
            if p.locator("#risk").is_visible():
                require(p.is_disabled("#action"), "Lossy repair needs confirmation")
                p.check("#confirm")
            p.click("#action")
            self.wait("done")
        finally:
            metrics = meter.finish()
        info = p.evaluate("lab")
        if output:
            with p.expect_download() as pending:
                p.click("#download")
            pending.value.save_as(output)
        self.check_network()
        scan, result = info["analysis"], info["result"]
        end = result["stats"]
        metrics.update(wasm_bytes=end["wasmBytes"], stage_bytes=end["stagingPeak"],
                       before_fallback=end["beforeFallback"],
                       analyze_ms=scan["stats"]["ms"], execute_ms=end["ms"],
                       timer_gap_ms=round(info["maxGap"], 1), ticks=info["ticks"])
        return scan["data"], result["data"], metrics


def native(exe, *args):
    cmd = subprocess.run([exe, *args], capture_output=True)
    require(cmd.returncode == 0, "Native command failed")
    return json.loads(cmd.stdout)


def legacy(plan):
    """Project v0.2 onto all legacy fields. Never discard a legacy action or compare just counts."""
    require(plan["protocol_version"] == "0.2" and plan["engine_version"], "Missing protocol version")
    actions = plan["actions"]
    require(len({a["id"] for a in actions}) == len(actions) and all(
        a["id"].startswith("act_") and a["requires_confirmation"] == (a["risk"] == "lossy")
        for a in actions), "Invalid action metadata")
    return dict(blake3=plan["blake3"], policy=plan["policy"], actions=[
        {k: a[k] for k in ("rule", "scope", "goals", "object", "count", "effect")} for a in actions])


def verify_case(pw, options, folder, src, report, scope, codec):
    name = src.name
    dest = folder / f"{codec}-{scope}" / name
    dest.parent.mkdir(exist_ok=True)
    session = Session(pw, options.channel)
    try:
        analysis, result, metrics = session.run(src, scope, codec, dest)
        version = session.browser.version
    finally:
        session.browser.close()
    expected = frozen_plan(BASE / "applied" / scope / (name + ".json"))
    row = dict(file=name, scope=scope, codec=codec, browser=version, input_bytes=src.stat().st_size,
               diagnosis=report == analysis["report"], plan=legacy(analysis[scope]) == frozen_plan(
                   BASE / "plans" / scope / (name + ".json")), actions=expected == legacy(result["applied"]),
               output_bytes=dest.stat().st_size, sha256=sha(dest), fallback=result["size_fallback"],
               **metrics)
    require(row["output_bytes"] == result["output_bytes"] and row["input_bytes"] == result["input_bytes"],
            "Reported byte count differs")
    with (BASE / "logs/replay.csv").open(encoding="utf8") as f:
        baseline = next(r for r in csv.DictReader(f) if r["file"] == name and r["scope"] == scope)
    row["native_bytes"] = int(baseline["output_bytes"])
    row["exact"] = row["sha256"] == baseline["output_sha256"]
    row["content"] = row["exact"]
    row["changed_parts"] = 0
    if not row["exact"]:
        reference = BASE / "repaired" / name
        if scope == "repair":
            reference = folder / "native" / name
            reference.parent.mkdir(exist_ok=True)
            if not reference.exists():
                native(BASE / "xlfix.exe", "repair", src, reference)
            require(sha(reference) == baseline["output_sha256"], "Native reference mismatch")
        diff = compare_parts(reference, dest)
        row["content"] = not diff
        row["changed_parts"] = len(diff)
        if diff:
            print(name, "part differences:", len(diff))
            require(codec == "fast" and result["size_fallback"] and row["sha256"] == sha(src)
                    and row["before_fallback"] > row["input_bytes"]
                    and legacy(result["applied"]) == dict(expected, actions=[])
                    and all(a["rule"] == "compact-links" for a in expected["actions"])
                    and set(diff) == {a["object"] for a in expected["actions"]},
                    "Unexpected changes after compression fallback")
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", default="", choices=["", "msedge"])
    parser.add_argument("--samples", nargs="+", type=int, default=list(range(1, 16)))
    parser.add_argument("--folder", type=Path, required=True, help="New private run folder")
    parser.add_argument("--quick", action="store_true", help="Run optimizer with Excel compression only")
    parser.add_argument("--rounds", type=int, default=1)
    parser.add_argument("--keep", action="store_true", help="Keep downloads for private Excel verification")
    args = parser.parse_args()
    folder = args.folder.resolve()
    require(folder.is_relative_to((ROOT / ".local/runs").resolve()), "Use .local/runs for private data")
    folder.mkdir(parents=True, exist_ok=False)
    subprocess.run(["py", "-B", BASE / "verify.py"], check=True)
    cases = [("optimize", "excel")] if args.quick else [
        ("repair", "excel"), ("optimize", "excel"), ("optimize", "fast")]
    require(args.rounds > 0 and (args.rounds == 1 or not args.keep), "Use one round with --keep")
    rows = []
    fingerprint = sha(OUT)
    with sync_playwright() as pw, (folder / "results.csv").open("w", newline="", encoding="utf8") as log:
        for idx in args.samples:
            src = next((BASE / "sample").glob(f"workbook{idx}.xls*"))
            report = current_goals(native(BASE / "xlfix.exe", "diagnose", src))
            for scope, codec in cases:
                if codec == "fast" and src.suffix == ".xls":
                    continue
                for trial in range(1, args.rounds + 1):
                    with tempfile.TemporaryDirectory(dir=folder) as temp:
                        row = verify_case(pw, args, folder if args.keep else Path(temp), src, report, scope, codec)
                    row.update(trial=trial, html_sha256=fingerprint)
                    if not rows:
                        writer = csv.DictWriter(log, list(row), lineterminator="\n")
                        writer.writeheader()
                    writer.writerow(row)
                    log.flush()
                    rows.append(row)
                    print(idx, scope, codec, row["analyze_ms"] + row["execute_ms"], "ms",
                          round(row["delta_bytes"] / MIB, 2), "MiB",
                          [k for k in ["diagnosis", "plan", "actions", "exact", "content"] if not row[k]],
                          flush=True)
    require(sha(OUT) == fingerprint, "HTML changed during measurement")
    require(all(r["diagnosis"] and r["plan"] and (
        (r["actions"] and r["content"] and (r["exact"] or r["codec"] == "fast"))
        or (r["codec"] == "fast" and r["fallback"] and r["changed_parts"] > 0)
    ) for r in rows), "Review discrepancies")
    print("Passed", len(rows), "offline cases.", sha(OUT))


if __name__ == "__main__":
    main()
