"""Export anonymous raw timings and check coverage and balanced run order."""
import argparse
from collections import Counter
from csv import DictWriter
from io import StringIO
from itertools import permutations
import json
from statistics import median

from build import ROOT, LAB, put
from cases import SHAPES
from measure import binary, cached_shapes, sha, summary


def rows(csv,first,all_real=False):
    folder=LAB/("paired-first" if first else "runs")
    prefix="first-" if first else ""
    for mode,subject in (("client","trial"),("web","trial"),("web","trial-recheck"),("client","trial-stress"),
                         ("web","trial-stress"),("repair","windows"),("client","trial-stress-recheck"),
                         ("web","trial-stress-recheck"),("repair","windows-recheck"),("client","trial-recheck"),
                         ("web","trial-cached"),("client","trial-cached"),("repair","adaptive"),("repair","adaptive-stress"),
                         ("repair","bounded"),("repair","bounded-stress")):
        if not all_real and (subject=="windows-recheck" or mode=="client" and subject=="trial-recheck"):continue
        path=folder/f"{mode}-{subject}-pairs.json"
        if subject.endswith("-recheck") and not path.exists():continue
        if subject in ("trial-cached","adaptive","adaptive-stress","bounded","bounded-stress") and not (all_real and path.exists()):continue
        data=json.loads(path.read_bytes())
        stress="-stress" in subject
        keys=SHAPES if stress else ("workbook13","workbook15")
        if all_real and subject in ("trial","windows-recheck","adaptive","bounded"):
            keys=tuple(f"workbook{i}" for i in range(1,16))
        if all_real and subject=="trial-recheck":
            valid=[f"workbook{i}" for i in range(1,16)]
            assert data and set(data).issubset(valid)
            keys=tuple(k for k in valid if k in data)
        if subject=="trial-stress-recheck":
            assert data and set(data).issubset(SHAPES)
            keys=tuple(k for k in SHAPES if k in data)
        if subject=="trial-cached":
            pins=cached_shapes()
            assert {v["sha"] for v in data.values()}==set(pins) and len(pins)==len(data)
            keys=sorted(data)
        assert set(keys)==set(data)
        for key in keys:
            result=data[key]
            builds=result["builds"]
            for k,identity in builds.items():
                variant=subject.split("-")[0]
                file=binary(mode,variant if variant in ("adaptive","bounded") and k=="trial" else k)
                if first and k=="trial":
                    file=folder/file.relative_to(LAB)
                assert sha(file.read_bytes())==identity,(mode,k,"stale build")
            assert len(set(builds.values()))==len(builds)
            pairs=result["rows"]
            orders=Counter(tuple(p["order"]) for p in pairs)
            assert set(orders)==set(permutations(builds)) and len(set(orders.values()))==1
            previous=[p["previous"]["us"] for p in pairs if "previous" in p]
            failures=0
            for i,p in enumerate(pairs,1):
                base=p["base"]["us"]
                trial=p["trial"]["us"]
                extra=trial-base
                bad=extra>2_000_000 or 2*extra>base
                failures+=bad
                label=pins[result["sha"]]["name"] if subject=="trial-cached" else key
                csv.writerow(dict(series=prefix+subject,mode=mode,input=label,round=i,order=" ".join(p["order"]),
                    base_us=base,previous_us=p.get("previous",{}).get("us",""),trial_us=trial,
                    **(prior_delta(p,trial) if all_real else {}),
                    delta_us=extra,relative_pct=round(extra*100/base,3),over_budget=int(bad),
                    full_sheets=p["full"],partial_sheets=p["partial"],read_formulas=p["observed"],
                    main_cells=p.get("main_cells",""),
                    **({k:p.get(k,"") for k in ("main_large_areas","main_large_bounds","main_volatile")}
                       if "main_large_areas" in csv.fieldnames else {})))
            before=round(median(previous)/1000,2) if previous else None
            cells=[p["main_cells"] for p in pairs if "main_cells" in p]
            if first:continue
            print(mode,subject,key,len(pairs),"previous",before,"timings",*summary(pairs),
                  "exceptions",failures,"full",sum(p["partial"]==0 for p in pairs),
                  "observed",median(p["observed"] for p in pairs),
                  "cells",(min(cells),median(cells),max(cells)) if cells else "-")

def prior_delta(p,trial):
    if "previous" not in p:
        return {}
    before=p["previous"]["us"]
    diff=trial-before
    return dict(from_previous_us=diff,from_previous_pct=round(100*diff/before,3),
                previous_over_budget=int(diff>2_000_000 or 2*diff>before),
                previous_full_sheets=p["prior_full"],previous_partial_sheets=p["prior_partial"],
                previous_read_formulas=p["prior_observed"],
                **(fixed_delta(p,trial) if "windows" in p else {}))


def fixed_delta(p,trial):
    fixed=p["windows"]["us"]
    extra=trial-fixed
    return dict(fixed_us=fixed,from_fixed_us=extra,from_fixed_pct=round(100*extra/fixed,3),
                fixed_over_budget=int(extra>2_000_000 or 2*extra>fixed),
                fixed_partial_sheets=p["fixed_partial"],fixed_read_formulas=p["fixed_observed"])


def publish(history, verdicts=False, calculation=False):
    output=StringIO()
    cols=("series","mode","input","round","order","base_us","previous_us","trial_us","delta_us",
          "relative_pct","over_budget","full_sheets","partial_sheets","read_formulas","main_cells")
    if verdicts or calculation:
        cols+=("main_large_areas","main_large_bounds","main_volatile")
    if calculation:
        cols+=("from_previous_us","from_previous_pct","previous_over_budget",
               "previous_full_sheets","previous_partial_sheets","previous_read_formulas",
               "fixed_us","from_fixed_us","from_fixed_pct","fixed_over_budget","fixed_partial_sheets","fixed_read_formulas")
    csv=DictWriter(output,cols,lineterminator="\n")
    csv.writeheader()
    rows(csv,False,calculation)
    if history:rows(csv,True)
    filename="performance-verdicts-times.csv" if verdicts else "performance-report-times.csv"
    if calculation:
        filename="performance-calculation-overhead.csv"
    put(ROOT/"docs/research"/filename,output.getvalue().encode())


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--history", action="store_true", help="append the first paired observer comparison from the local archive")
    parser.add_argument("--verdicts", action="store_true", help="write the diagnosis experiment separately")
    parser.add_argument("--calculation", action="store_true", help="save the opening + calculation trial separately")
    args=parser.parse_args()
    publish(args.history, args.verdicts, args.calculation)
