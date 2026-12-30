"""Paired offline Web timings. Never execute a plan or retain document content."""
import argparse
import csv
import hashlib
import json
from pathlib import Path
from statistics import median
from zipfile import ZipFile

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[2]
PAGE = ROOT / "dist/xlfix-web.html"
OUT = ROOT / "target/web-performance-integration"


def sha(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


TRACE = """
const trace=window.trace={requests:[]}
const post=Worker.prototype.postMessage
Worker.prototype.postMessage=function(m,...args){
  trace.requests.push(m.type)
  return post.call(this,m,...args)
}
addEventListener('change',e=>{
  if(e.target.id==='file')trace.start=performance.now()
},true)
addEventListener('click',e=>{
  if(e.target.closest('#diagnosis-tab'))trace.click=performance.now()
},true)
new MutationObserver(()=>{
  if(trace.start && !trace.ready && document.querySelector('.app[data-phase=review] #execute:enabled')?.offsetWidth){
    trace.ready=performance.now()
    trace.atReview=trace.requests.length
  }
  if(trace.click && !trace.open && document.querySelector('.perf-projects')?.offsetWidth)trace.open=performance.now()
}).observe(document,{subtree:true,childList:true,attributes:true,attributeFilter:['data-phase']})
"""


# Test-only host instrumentation. Count source reads and compare the complete
# inspection and preview responses in memory. Never add these hooks to timings.
COMPARE = r"""
const makeURL=URL.createObjectURL.bind(URL)
const observer=() => {
  const instantiate=WebAssembly.instantiate.bind(WebAssembly)
  const post=self.postMessage.bind(self)
  const io={calls:0,bytes:0}
  WebAssembly.instantiate=(bytes,imports)=>{
    const read=imports.lab.read_at
    imports.lab.read_at=(handle,offset,ptr,n)=>{
      const count=read(handle,offset,ptr,n)
      if(handle===0){io.calls++;io.bytes+=count}
      return count
    }
    return instantiate(bytes,imports)
  }
  self.postMessage=(m,...args)=>{
    if(m.type==='analysis')m.inputReads=io
    return post(m,...args)
  }
}
URL.createObjectURL=blob=>makeURL(blob.type==='text/javascript'
  ?new Blob(['('+observer.toString()+')();\n',blob],{type:blob.type}):blob)
const replies=[]
const workerPost=Worker.prototype.postMessage
Worker.prototype.postMessage=function(m,...args){
  if(m.type==='inspect')this.addEventListener('message',({data:m})=>{
    if(m.type==='analysis'){
      const {performance,...rest}=m.data
      trace.io=m.inputReads
      trace.memory=m.stats.wasmBytes
      trace.evidence=performance?.sheets.map(s=>s.coverage)??null
      trace.storage=performance?.storage?.map(p=>p.compressed)??null
      replies.push(rest)
    }else if(m.type==='plan')replies.push(m.data)
  })
  if(m.type==='plan')replies.push(m.selection)
  return workerPost.call(this,m,...args)
}
window.snapshot=async()=>{
  const canonical=JSON.stringify(replies,(_,v)=>v&&typeof v==='object'&&!Array.isArray(v)
    ?Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])):v)
  const digest=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(canonical))
  return {...trace,signature:[...new Uint8Array(digest)],messages:replies.length}
}
"""


def compare_clients(page, baseline, files, stream, builds):
    for position, (i, src) in enumerate(files.items()):
        measure(page, baseline, src)
        before = page.evaluate("snapshot()")
        measure(page, PAGE, src)
        after = page.evaluate("snapshot()")
        assert isinstance(after["evidence"], list), i
        if before["evidence"] is not None:
            assert len(before["evidence"]) == len(after["evidence"]), i
        assert before["requests"] == after["requests"], i
        plans = after["requests"].count("plan")
        assert before["messages"] == after["messages"] == 1 + 2 * plans, i
        assert before["signature"] == after["signature"], ("inspection or plan changed", i)
        io = after["io"]
        assert io["bytes"] >= src.stat().st_size and io["calls"] > 0 and io == before["io"], i
        first = page.locator(".perf-projects article:not([data-project=size])").first
        state = first.get_attribute("data-grade")
        evidence = after["evidence"]
        assert all(kind in {"full", "sampled", "partial", "budget"} for kind in evidence)
        assert bool(evidence) == (src.suffix.lower() == ".xlsx"), i
        # Independently verify every nonempty compressed member, outside the
        # timed runs. No member name or workbook data goes into the CSV.
        if src.suffix.lower() == ".xlsx":
            with ZipFile(src) as archive:
                members = [p.compress_size for p in archive.infolist() if p.compress_size]
            assert sorted(after["storage"]) == sorted(members), ("compressed bytes", i)
        else:
            assert after["storage"] is None, i
        row = dict(sample=i, plan_calls=plans, reads=io["calls"], read_bytes=io["bytes"],
                   identical=True, base_wasm_bytes=before["memory"], trial_wasm_bytes=after["memory"],
                   full=evidence.count("full"), sampled=evidence.count("sampled"), partial=evidence.count("partial"),
                   budget=evidence.count("budget"), state=state,
                   project=first.get_attribute("data-project") if state in ("blocked", "high", "watch") else "",
                   base=builds[0], trial=builds[1])
        if position == 0:
            writer = csv.DictWriter(stream, fieldnames=row.keys(), lineterminator="\n")
            writer.writeheader()
        writer.writerow(row)
        stream.flush()
        print(i, "same inspection, plans and reads", io["calls"], row["state"], row["project"], flush=True)


def measure(page, variant, src):
    page.goto(variant.as_uri())
    page.set_input_files("#file", src)
    page.locator(".app[data-phase=review],.app[data-phase=error]").wait_for(timeout=120000)
    assert page.locator("#execute").is_visible() and page.locator("#execute").is_enabled()
    # Also allow a recent baseline that already has the speed report.
    has_report = page.locator("#diagnosis-tab").count() == 1
    assert has_report or variant != PAGE
    if has_report:
        page.click("#diagnosis-tab")
        page.locator(".perf-projects").wait_for()
    t = page.evaluate("trace")
    jobs = t["requests"]
    assert jobs.count("inspect") == 1 and "execute" not in jobs and t["atReview"] == len(jobs)
    assert t["ready"] > t["start"] and (not has_report or t["open"] >= t["click"])
    return round(t["ready"] - t["start"], 2), round(t.get("open", 0) - t.get("click", 0), 2), jobs


def summarize(rows):
    if not rows or len({(r["base"], r["trial"], r["chromium"]) for r in rows}) != 1:
        raise ValueError("Expected a single pair of builds in the same browser")
    rounds = max(int(r["round"]) for r in rows)
    misses = 0
    for i in sorted({r["sample"] for r in rows}, key=int):
        pairs = [r for r in rows if r["sample"] == i]
        if (sorted(int(r["round"]) for r in pairs) != list(range(1, rounds+1))
                or any(2 * sum(r["first"] == v for r in pairs) != rounds for v in ("base", "trial"))):
            raise ValueError(f"Missing or unbalanced timing pairs for sample {i}")
        base, trial, view = [median(float(r[k]) for r in pairs)
                             for k in ("base_ms", "trial_ms", "view_ms")]
        delta, ratio = trial-base, trial/base-1
        failed = int(delta > 2000 or ratio > 0.5)
        misses += failed
        print(i, len(pairs), f"{base:.1f} {trial:.1f} {delta:+.1f} ms {ratio:+.2%} view {view:.2f} ms",
              "over budget" if failed else "ok", flush=True)
    slow = sum(float(r["trial_ms"]) - float(r["base_ms"]) > 2000
               or float(r["trial_ms"]) > 1.5 * float(r["base_ms"]) for r in rows)
    print("medians over budget", misses, "individual pairs over budget", slow, "of", len(rows), flush=True)
    if misses or slow:
        raise SystemExit(1)


def bench(baseline, rounds, cases, out, compare):
    assert rounds >= 2 and rounds % 2 == 0
    assert baseline.is_file() and not baseline.samefile(PAGE), "Pass the pre-integration HTML and its adjacent JSON manifest"
    assert cases and len(cases) == len(set(cases)) and set(cases) <= set(range(1, 16))
    assert out.suffix == ".csv"
    files = {i:next((ROOT/"sample").glob(f"workbook{i}.xls*")) for i in cases}
    with (ROOT/"docs/repaired.csv").open(encoding="utf-8-sig") as f:
        inputs = {r["file"]:r["sample_sha256"] for r in csv.DictReader(f)}
    for src in files.values():
        assert sha(src) == inputs[src.name]
    builds = []
    for page in (baseline, PAGE):
        meta = json.loads(page.with_suffix(".json").read_bytes())
        assert sha(page) == meta["sha256"]
        builds.append(meta["build"])
    rows = []
    out.parent.mkdir(parents=True, exist_ok=True)
    with sync_playwright() as pw, out.open("w", newline="", encoding="utf-8") as stream:
        browser = pw.chromium.launch()
        print("Chromium", browser.version, builds, flush=True)
        ctx = browser.new_context(offline=True, viewport={"width":1360, "height":900})
        ctx.add_init_script(TRACE + (COMPARE if compare else ""))
        page = ctx.new_page()
        page.set_default_timeout(12000)
        if compare:
            compare_clients(page, baseline, files, stream, builds)
            browser.close()
            return
        # One warm-up per client, then alternate which client sees each file first.
        for variant in (baseline, PAGE):
            measure(page, variant, files[min(files)])
        for r in range(rounds):
            for i in cases[r % len(cases):] + cases[:r % len(cases)]:
                first = "base" if (i+r) % 2 else "trial"
                order = (baseline, PAGE) if first=="base" else (PAGE, baseline)
                values = {v:measure(page, v, files[i]) for v in order}
                base, base_view, calls = values[baseline]
                trial, view, checks = values[PAGE]
                assert calls == checks
                row = dict(sample=i, round=r+1, first=first, base_ms=base, trial_ms=trial, view_ms=view,
                           base_view_ms=base_view, plan_calls=calls.count("plan"), base=builds[0], trial=builds[1], chromium=browser.version)
                if not rows:
                    writer = csv.DictWriter(stream, fieldnames=row.keys(), lineterminator="\n")
                    writer.writeheader()
                rows.append(row)
                writer.writerow(row)
                stream.flush()
                print(f"round {r+1} sample {i} {base} -> {trial} ms, view {view} ms",flush=True)
        browser.close()
    summarize(rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--only", nargs="+", type=int, default=list(range(1,16)))
    parser.add_argument("--rounds", type=int, default=8)
    parser.add_argument("--baseline", type=Path, default=OUT / "before/dist/xlfix-web.html")
    parser.add_argument("--out", type=Path)
    parser.add_argument("--compare", action="store_true", help="check request/response and input read parity outside timings")
    parser.add_argument("--summarize", action="store_true")
    args = parser.parse_args()
    args.out = args.out or OUT / ("parity.csv" if args.compare else "pairs.csv")
    if args.summarize:
        with args.out.open(encoding="utf-8") as f:
            summarize(list(csv.DictReader(f)))
    else:
        bench(args.baseline.resolve(), args.rounds, args.only, args.out, args.compare)
