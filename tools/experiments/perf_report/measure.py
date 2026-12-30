"""Balanced runs against matching production sources. Only anonymous summaries leave target/."""
import argparse
import base64
from contextlib import nullcontext
import hashlib
import json
from itertools import permutations
import os
from statistics import median
import subprocess

from build import ROOT, LAB, TARGET, put

WEB = """async ({encoded, script}) => {
  const file = document.querySelector("input").files[0];
  const start = performance.now();
  const url = URL.createObjectURL(new Blob([script], {type:'text/javascript'}));
  const w = new Worker(url);
  try {
    return await new Promise((done, fail) => {
      w.onerror = e => fail(e.message);
      w.onmessage = e => {
        const d = e.data;
        if (d.type === 'analysis') done({time:Math.round((performance.now()-start)*1000),data:d.data,mem:d.stats.wasmBytes,ms:d.stats.ms});
        else if (d.type === 'error') fail(d.code);
      };
      w.postMessage({type:"inspect", file, encoded, fast:false});
    });
  } finally {
    w.terminate(); URL.revokeObjectURL(url);
  }
}"""


def binary(mode, name):
    if name not in {"base","trial","full","windows","previous","adaptive","bounded"}:
        raise ValueError(f"Unknown build {name!r}")
    root = LAB / (name if name in {"base","previous","adaptive","bounded"} else "trial") / "target"
    return (root / TARGET / "release/xlfix_wasm.wasm" if mode == "web" else
            root / "release/examples" / ("report.exe" if os.name == "nt" else "report"))


def sha(s):
    return hashlib.sha256(s).hexdigest()


def stable(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()


class Browser:
    def __enter__(self):
        from playwright.sync_api import sync_playwright
        self.runner = sync_playwright().start()
        self.browser = self.runner.chromium.launch()
        self.page = self.browser.new_page()
        self.page.set_content('<input type="file">')
        self.script = (ROOT / 'packages/sdk/src/worker.js').read_text('utf-8')
        print("Chromium", self.browser.version, flush=True)
        return self

    def __exit__(self, *ex):
        self.browser.close()
        self.runner.stop()

    def inspect(self, item, file):
        self.page.locator("input").set_input_files(item)
        data = self.page.evaluate(WEB, dict(encoded=base64.b64encode(file.read_bytes()).decode(), script=self.script))
        return data['data'], dict(us=data["time"], worker_ms=data["ms"], wasm=data["mem"])


def run(item, mode, name, browser):
    file = binary(mode, name)
    if mode == 'web':
        return browser.inspect(item, file)
    env = dict(os.environ)
    env.pop("BG_FULL_REPAIR", None)
    env.pop("BG_WINDOW_REPAIR", None)
    # A three-build comparison of the quick CLI must use the same
    # eight capture windows on both versions of the observer.
    if name in ("windows","adaptive","bounded") or (mode == "repair" and name == "previous"):
        env["BG_WINDOW_REPAIR"] = "1"
    if name == 'full':
        env['BG_FULL_REPAIR'] = '1'
    r = subprocess.run([file, mode, item], capture_output=True, env=env, check=True)
    return json.loads(r.stdout), dict(us=int(r.stderr))


def summary(rows):
    a = [x['base']['us']/1000 for x in rows]
    b = [x['trial']['us']/1000 for x in rows]
    return [round(x, 2) for x in (median(a), median(b), median(b)-median(a),
             100*(median(b)/median(a)-1), max(y-x for x, y in zip(a,b)), max(100*(y/x-1) for x,y in zip(a,b)))]


def cached_shapes():
    records=json.loads((ROOT/'docs/research/performance-calculation-controls.json').read_bytes())
    return {item['digest']:item for item in records if item['side']=='cached'}


def cached_files(directory):
    """Only pinned, generated Excel-saved controls. No timing of Excel itself."""
    from pathlib import Path
    pins=cached_shapes()
    sources={}
    work=Path(directory)
    for item in json.loads((work/'cached.json').read_bytes()):
        key=item['sha']
        assert pins[key]['name']==item['name'] and item['file']==f"workbook{int(item['id'])}.xlsx"
        path=work/'copies'/'cached'/item['file']
        assert sha(path.read_bytes())==key and key not in sources
        sources[key]=path
    assert sources and set(sources)==set(pins)
    return list(sources.values())


def bench(mode, items, rounds, warm, name, previous=False, stress=False, recheck=False, retain_limits=False, cached=False):
    root=LAB/"runs"
    result={item.stem:dict(sha=sha(item.read_bytes()),rows=[]) for item in items}
    seen={}
    sides=("base","previous","trial") if previous else ("base","trial")
    if name in ("adaptive","bounded"):
        assert mode=="repair" and previous and not cached
        sides=("base","previous","windows","trial")
    orders=list(permutations(sides))
    builds={side:sha(binary(mode,name if side=="trial" else side).read_bytes()) for side in sides}
    if len(set(builds.values()))!=len(sides):
        raise ValueError("The benchmark must use a different executable for each side")
    print("builds",mode,builds,flush=True)
    for item in result.values():
        item["builds"]=builds
    group=f"{mode}-{name}" + ("-stress" if stress else "-cached" if cached else "") + ("-recheck" if recheck else "")
    with (Browser() if mode=="web" else nullcontext()) as browser:
        for r in range(-warm,rounds):
            for item in items[::1 if r%2==0 else -1]:
                key=item.stem
                order=orders[(r+items.index(item))%len(orders)]
                rec={"order":order}
                for side in order:
                    variant=name if side=="trial" else side
                    raw,rec[side]=run(item,mode,variant,browser)
                    report=raw["report"] if isinstance(raw,dict) else raw[0]
                    info=report.pop("profile",None)
                    assert (side=="base")==(info is None)
                    old=sha(stable(raw))
                    assert seen.setdefault(key,old)==old,(key,"old report or plan changed")
                    if side=="windows":
                        rec["fixed_partial"]=sum(s["coverage"]!="full" for s in info["sheets"])
                        rec["fixed_observed"]=sum(s["bodies"] for s in info["sheets"])
                        assert seen.setdefault((key,"windows"),sha(stable(info)))==sha(stable(info))
                    if side=="previous":
                        sheets=info["sheets"]
                        rec["prior_full"]=sum(s["coverage"]=="full" for s in sheets)
                        rec["prior_partial"]=sum(s["coverage"] in ("budget","sampled","partial") for s in sheets)
                        rec["prior_observed"]=sum(s["bodies"] for s in sheets)
                        # Record the archived observer's own budget fallbacks.
                        # Baseline and repair assertions still apply to every run.
                        if not stress and mode!="repair" and item.suffix.lower()==".xlsx":
                            assert len(sheets)==report["metrics"]["sheets"],(mode,key,r,"missing previous arm")
                    if side=="trial":
                        sheets=info["sheets"]
                        rec["full"]=sum(s["coverage"]=="full" for s in sheets)
                        rec["partial"]=sum(s["coverage"] in ("budget","sampled","partial") for s in sheets)
                        rec["observed"]=sum(s["bodies"] for s in sheets)
                        rec["bytes"]=sum(s["examined"] for s in sheets)
                        rec["observed_cells"]=sum(s["cells"] for s in sheets)
                        rec["observed_rows"]=sum(s["rows"] for s in sheets)
                        rec["total_bytes"]=sum(s["bytes"] for s in sheets)
                        if stress:
                            rec["main_cells"]=sheets[0]["cells"]
                            rec["main_large_areas"]=sheets[0].get("large_areas")
                            rec["main_large_bounds"]=sheets[0]["refs"].get("large_bounds")
                            rec["main_volatile"]=sheets[0]["volatile"]
                        if not stress and name not in ("windows","adaptive","bounded"):
                            # Retain every timing, including genuine time-budget
                            # fallbacks. Never substitute a partial summary for
                            # the complete one used by the XML audit.
                            if mode!="repair" and item.suffix.lower()==".xlsx":
                                assert len(sheets)==report["metrics"]["sheets"],(mode,key,r,"missing sheets")
                                assert all(s["coverage"] in ("full","budget","sampled") for s in sheets)
                            if rec["partial"]:
                                assert retain_limits,(mode,key,r,"incomplete inspection")
                                rec["limited"]=sha(stable(info))
                                put(root/"limited"/(rec["limited"]+".json"),stable(info))
                            else:
                                assert seen.setdefault((key,name),sha(stable(info)))==sha(stable(info)),(key,"unstable")
                        if name in ("windows","adaptive","bounded") and previous:
                            assert seen.setdefault((key,name),sha(stable(info)))==sha(stable(info)),(key,"unstable CLI sample")
                        if stress:
                            from cases import check, MODERATE, N
                            check(key,sheets,MODERATE if name in ("adaptive","bounded") else N)
                        if "limited" not in rec:
                            result[key].update(original=old,report=sha(stable(info)),size=len(stable(info)))
                            # Contains local display labels. Publish only anonymous aggregates.
                            put(root/f"{group}-{key}.json",stable(dict(original=raw,profile=info)))
                print(mode,name,key,r,*summary([rec])[:4],"partial",rec["partial"],"bodies",rec["observed"],flush=True)
                if r>=0:
                    result[key]["rows"].append(rec)
                    put(root/f"{group}-pairs.json",stable(result))
    for key,v in result.items():
        if v["rows"]:
            print("median, change, worst",mode,name,key,*summary(v["rows"]),flush=True)


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--modes",nargs="+",default=["client","web"],choices=["client","repair","web"])
    parser.add_argument("--rounds",type=int,default=12)
    parser.add_argument("--warm",type=int,default=1)
    controls=parser.add_mutually_exclusive_group()
    controls.add_argument("--full",action="store_true")
    controls.add_argument("--windows",action="store_true")
    controls.add_argument("--adaptive",action="store_true",help="compare both sampling policies and the previous and unmodified builds")
    controls.add_argument("--bounded",action="store_true",help="add a per-worker limit to the adaptive CLI experiment")
    parser.add_argument("--previous",action="store_true",help="compare a previously saved prototype as a third arm")
    parser.add_argument("--stress",action="store_true",help="benchmark generated dense XLSX cases instead of originals")
    parser.add_argument("--cached",metavar="LAB_DIR",help="test the Excel-saved, matched calculation controls")
    parser.add_argument("--focus",help="repeat only one generated shape, with --stress --recheck")
    parser.add_argument("--recheck",action="store_true",help="save a separate repeat without replacing the original measurements")
    parser.add_argument("--samples",nargs="+",type=int,default=[13,15])
    parser.add_argument("--retain-limits",action="store_true",help="preserve timed budget fallbacks separately from complete reference data")
    args=parser.parse_args()
    cli="bounded" if args.bounded else "adaptive" if args.adaptive else None
    if cli and (args.modes!=["repair"] or not args.previous or args.rounds%24 or args.recheck or args.cached):
        parser.error(f"--{cli} requires --modes repair --previous and complete sets of 24 rounds")
    if args.focus and not (args.stress and args.recheck):
        parser.error("--focus needs --stress --recheck to preserve the main series")
    if args.cached:
        if args.stress or args.recheck or "repair" in args.modes:
            parser.error("--cached uses the separate client and web control series")
        inputs=cached_files(args.cached)
    elif args.stress:
        from cases import CASES, SHAPES
        if args.focus and args.focus not in SHAPES:
            parser.error(f"choose a shape from {SHAPES}")
        if cli:
            # Shorter versions land near the size where the fixed windows
            # approach a full scan. Keep the dense fixtures intact.
            from cases import shape_book, MODERATE
            inputs=[shape_book(n,MODERATE,folder=CASES/"moderate") for n in SHAPES]
        else:
            inputs=[CASES/(n+".xlsx") for n in SHAPES if not args.focus or n==args.focus]
    else:
        inputs=[next((ROOT/"sample").glob(f"workbook{n}.xls*")) for n in args.samples]
    for m in args.modes:
        if (args.full or args.windows) and m!="repair": raise ValueError("controls apply only to CLI repair")
        if m=="repair" and args.previous and not (args.windows or cli):
            parser.error("CLI comparisons require --windows, --adaptive or --bounded")
        variant=cli if cli else "full" if args.full else "windows" if args.windows else "trial"
        bench(m,inputs,args.rounds,args.warm,variant,
              args.previous,args.stress,args.recheck,args.retain_limits,bool(args.cached))
