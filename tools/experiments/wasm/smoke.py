"""Public, network-off browser/SDK checks. Requires no private workbook or Excel."""
import argparse
import base64
import json
import os
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZIP_DEFLATED

from playwright.sync_api import sync_playwright
from build import BINARY, ROOT, SDK
from controls import tiny
from verify import BASE, Session, current_goals, legacy, native, require, sha

# Exercise the exported SDK itself as well as the exact packaged HTML below.
PROBE = r"""
async ({worker, encoded}) => {
  const {openSession, capabilities} = window.sdk;
  const file = document.querySelector("input").files[0];
  const url = URL.createObjectURL(new Blob([worker], {type:"text/javascript"}));
  const sent = [], progress = [];
  const open = () => openSession({encoded, onProgress: e => progress.push(e.stage),
    createWorker() {
      const w = new Worker(url);
      const send = w.postMessage.bind(w);
      w.postMessage = m => { sent.push(m.type); send(m); };
      return w;
    }
  });
  const expectError = async (promise, code) => {
    try { await promise; } catch(e) { if (e.code === code) return; throw e; }
    throw Error("Expected " + code);
  };
  const session = open();
  try {
    const profile = await session.capabilities();
    const rules = await session.rules();
    const analysis = (await session.analyze(file)).data;
    await expectError(session.preview({scope:"repair", include:["dead-names"]}), "SELECTION");
    await expectError(session.preview({scope:"optimize", include:["normal-view"]}), "SELECTION");
    const repair = await session.preview({scope:"repair"});
    const optimize = await session.preview({scope:"optimize", goals:["size"]});
    const custom = await session.preview({scope:"optimize", dead_names:"single", include:["unused-names"]});
    const result = await session.execute(optimize);
    if (sent.filter(t => t === "inspect").length !== 1) throw Error("Repeated scan");
    await expectError(session.execute(repair), "DISPOSED");
    for (const kind of ["duplicate", "changed", "fingerprint"]) {
      const invalid = open();
      try {
        const plan = (await invalid.analyze(file)).data.optimize;
        if (kind === "duplicate") plan.actions.push(plan.actions[0]);
        if (kind === "changed") plan.actions[0].count++;
        if (kind === "fingerprint") plan.blake3 = "wrong";
        await expectError(invalid.execute(plan), {duplicate:"DUPLICATE_ACTION",
          changed:"INVALID_PLAN", fingerprint:"INPUT_CHANGED"}[kind]);
      } finally { invalid.dispose(); }
    }
    const cancelled = open();
    const job = cancelled.analyze(file);
    cancelled.cancel();
    await expectError(job, "CANCELLED");
    return {analysis, profile, rules, repair, optimize, custom, result:result.data, progress,
            size:result.blob.size, capabilities:capabilities()};
  } finally {
    session.dispose();
    URL.revokeObjectURL(url);
  }
}
"""


def compare_failures(page, resources, src, exe):
    """Both adapters must reject the same inputs before issuing a plan."""
    for code, extra in [
        ("SIGNED", "_xmlsignatures/sig1.xml"),
        ("MACRO_ENABLED", "xl/vbaProject.bin"),
        ("BINARY_WORKBOOK", "xl/workbook.bin"),
        ("ZIP_LIMIT", "xl/padding.bin"),
        ("CORRUPT", "broken"),
        ("FORMAT_MISMATCH", None),
    ]:
        path = src.with_name(code + (".xlsx" if extra else ".xls"))
        path.write_bytes(src.read_bytes() if extra != "broken" else b"PK\x03\x04")
        if extra and extra != "broken":
            with ZipFile(path, "a", compression=ZIP_DEFLATED) as z:
                z.writestr(extra, bytes(2 << 20) if code == "ZIP_LIMIT" else b"sample")
        proc = subprocess.run([exe, "client", "inspect", path], capture_output=True)
        require(proc.returncode != 0 and not proc.stdout, code + " must not return analysis")
        failure = json.loads(proc.stderr.splitlines()[-1])
        page.set_input_files("input", path)
        browser = page.evaluate("""async ({worker, encoded}) => {
          const url = URL.createObjectURL(new Blob([worker], {type:"text/javascript"}));
          const job = window.sdk.openSession({encoded, createWorker: () => new Worker(url)});
          try {
            await job.analyze(document.querySelector("input").files[0]);
            throw Error("Unexpected success");
          } catch ({code, stage, recovery, protocol_version, engine_version}) {
            return {code, stage, recovery, protocol_version, engine_version};
          } finally { job.dispose(); URL.revokeObjectURL(url); }
        }""", resources)
        require(browser == failure and failure["code"] == code and failure["stage"] == "inspect", code)


def private_selections(page, resources, folder, exe):
    """Preview two scopes in one session, then replay a custom v0.1 plan."""
    frozen = BASE / "xlfix.exe"
    for i in range(1, 16):
        src, = (BASE / "sample").glob(f"workbook{i}.xls*")
        if src.suffix == ".xlsx":
            flags = ["--dead-names", "single", "--include", "unused-names"]
            options = dict(scope="optimize", dead_names="single", include=["unused-names"])
        else:
            flags = ["--include", "normal-view"]
            options = dict(scope="optimize", include=["normal-view"])
        frozen_plan = native(frozen, "plan", src, "optimize", *flags)
        plan = current_goals(frozen_plan)
        require(plan == native(exe, "plan", src, "optimize", *flags), src.name + " custom plan")
        with TemporaryDirectory(dir=folder) as temp:
            old = Path(temp) / ("old" + src.suffix)
            new = Path(temp) / ("new" + src.suffix)
            applied = current_goals(native(frozen, "optimize", src, old, *flags))
            require(applied == native(exe, "optimize", src, new, *flags) and sha(old) == sha(new),
                    src.name + " native custom execution")
            page.set_input_files("input", src)
            data = page.evaluate("""async ({worker, encoded, options, plan}) => {
                const url = URL.createObjectURL(new Blob([worker], {type:"text/javascript"}));
                const job = window.sdk.openSession({encoded, createWorker: () => new Worker(url)});
                try {
                    await job.analyze(document.querySelector("input").files[0]);
                    const repair = await job.preview({scope:"repair", goals:["recovery"]});
                    const custom = await job.preview(options);
                    const ids = custom.actions.filter(a => a.requires_confirmation).map(a => a.id);
                    if (ids.length) {
                        try { await job.execute(plan); throw Error("Missing risk check"); }
                        catch (e) { if (e.code !== "CONFIRMATION_REQUIRED" || e.recovery !== "confirm") throw e; }
                    }
                    const {data, blob} = await job.execute(plan, ids);
                    const bytes = await crypto.subtle.digest("SHA-256", await blob.arrayBuffer());
                    const sha = Array.from(new Uint8Array(bytes), n => n.toString(16).padStart(2, "0")).join("");
                    return {repair, custom, result:data, sha};
                } finally { job.dispose(); URL.revokeObjectURL(url); }
            }""", dict(resources, options=options, plan=frozen_plan))
            require(legacy(data["repair"]) == native(exe, "plan", src, "repair", "--goals", "recovery")
                    and legacy(data["custom"]) == plan, src.name + " browser selections")
            require(legacy(data["result"]["applied"]) == applied and data["sha"] == sha(old), src.name + " browser replay")
            options_file = Path(temp) / "options.json"
            options_file.write_text(json.dumps({"protocol_version": "0.2", "options": options}), "utf8")
            require(data["custom"] == native(exe, "client", "plan", src, options_file), "Action identity")
            request = Path(temp) / "request.json"
            request.write_text(json.dumps({"protocol_version": "0.2", "plan": data["custom"],
                "confirmed_action_ids": [a["id"] for a in data["custom"]["actions"] if a["requires_confirmation"]]}), "utf8")
            dest = Path(temp) / ("result" + src.suffix)
            require(data["result"] == native(exe, "client", "execute", src, request, dest)
                    and sha(dest) == sha(old), src.name + " v0.2 result")
            print(src.name, "custom preview and v0.1 replay OK", flush=True)


def smoke(pw, folder, exe, samples):
    src = folder / "synthetic.xlsx"
    tiny(src)
    report = native(exe, "diagnose", src)
    session = Session(pw, "")
    try:
        for scope in ("repair", "optimize"):
            dest = folder / (scope + ".xlsx")
            expected = folder / ("native-" + scope + ".xlsx")
            plan = native(exe, "plan", src, scope)
            applied = native(exe, scope, src, expected)
            analysis, result, _ = session.run(src, scope, "excel", dest)
            require(analysis["report"] == report and legacy(analysis[scope]) == plan, "Packaged preview")
            require(applied == legacy(result["applied"]) and sha(expected) == sha(dest), "Packaged download")
        page = session.page.context.new_page()
        harness = folder / "sdk.html"
        harness.write_text('<input type="file">', encoding="utf8")
        page.goto(harness.as_uri())
        page.set_input_files("input", src)
        module = (SDK / "dist/index.js").read_text("utf8")
        page.add_script_tag(type="module", content=module + "\nwindow.sdk = {openSession, capabilities};")
        page.wait_for_function("!!window.sdk")
        resources = {
            "worker": (SDK / "src/worker.js").read_text("utf8"),
            "encoded": base64.b64encode(BINARY.read_bytes()).decode("ascii")
        }
        data = page.evaluate(PROBE, resources)
        caps = data["capabilities"]
        require(caps["available"] and caps["offline"] and caps["workers"] == 1, "Capabilities")
        host = native(exe, "client", "capabilities")
        require(data["profile"]["goals"] == host["goals"] == ["recovery", "startup", "style", "runtime", "size"]
                and data["profile"]["rules"] == host["rules"] == data["rules"]
                and data["profile"]["protocol_version"] == host["protocol_version"] == "0.2"
                and data["profile"]["limits"]["input_bytes"] == caps["inputBytes"], "Cross-platform metadata")
        require(data["analysis"] == native(exe, "client", "inspect", src), "Client diagnosis and plans")
        rules = {rule["id"]: rule for rule in data["rules"]}
        require(len(rules) == 14 and rules["dead-names"]["optional"], "Rule catalog")
        require(data["analysis"]["report"] == report and "hash" in data["progress"], "Diagnosis/progress")
        require(legacy(data["repair"]) == native(exe, "plan", src, "repair"), "Repair preview")
        require(legacy(data["optimize"]) == native(exe, "plan", src, "optimize", "--goals", "size"), "Size goal")
        require(legacy(data["custom"]) == native(exe, "plan", src, "optimize", "--dead-names", "single",
                                         "--include", "unused-names"), "Name options")
        require(data["result"]["size_fallback"] and not data["result"]["applied"]["actions"]
                and data["size"] == src.stat().st_size, "Size fallback")
        compare_failures(page, resources, src, exe)
        if samples:
            private_selections(page, resources, folder, exe)
        session.check_network()
        print("Offline SDK and bundled page passed on Chromium", session.browser.version)
    finally:
        session.browser.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--samples", action="store_true", help="also replay private v0.1 custom plans")
    args = parser.parse_args()
    if args.samples:
        subprocess.run([sys.executable, "-B", BASE / "verify.py"], check=True)
    exe = ROOT / "target/release" / ("xlfix.exe" if os.name == "nt" else "xlfix")
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "xlfix"], cwd=ROOT, check=True)
    with sync_playwright() as pw, TemporaryDirectory(dir=ROOT / "target") as temp:
        smoke(pw, Path(temp), exe, args.samples)
