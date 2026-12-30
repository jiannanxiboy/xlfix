"""Check the measurement set, summarize medians and nearest-rank P95, export offline replay."""
import argparse
import base64
import csv
from html import escape
import json
import math
from pathlib import Path
from statistics import median

LAB = Path(__file__).resolve().parent
CASES = {
    "home": (30, "slint web web-sw fast fast-sw defer"),
    "fresh": (10, "slint web web-sw"),
    "idle": (5, "slint web web-sw defer"),
    "quick": (7, "slint web web-sw fast fast-sw defer defer-sw"),
    "flow": (7, "slint web web-sw fast fast-sw defer defer-sw"),
    "saved": (10, "slint web web-sw"),
    "reopen": (5, "slint web web-sw"),
    "display": (10, "slint slint-bg web web-bg"),
}
FIELDS = ("visible_ms", "button_ms", "full_ms", "dialog_ms", "responsive_ms",
          "confirm_to_report_ms", "total_ms", "private_mib", "processes",
          "internal_controller_ms", "internal_loaded_ms")

def validate(r):
    case, kind = r["case"], r["kind"].removesuffix("-bg")
    if case != "saved":
        assert 0 < float(r["visible_ms"]) <= float(r["button_ms"])
    if case in ("quick", "flow"):
        assert float(r["button_ms"]) <= float(r["dialog_ms"]) <= float(r["responsive_ms"])
        assert float(r["responsive_ms"]) < float(r["total_ms"])
        assert 0 < float(r["confirm_to_report_ms"]) < float(r["total_ms"])
        elapsed = float(r["total_ms"]) - float(r["confirm_to_report_ms"]) - float(r["responsive_ms"])
        assert elapsed >= (99 if case == "quick" else 1499), r
        assert r["target"] == ("Window Class" if kind == "slint" else
            "Chrome_RenderWidgetHostHWND" if kind.startswith("web") else "XlfixFirstPick")
        if kind.startswith("defer"):
            assert float(r["internal_clicked_ms"]) <= float(r["internal_start_ms"])
    if kind == "defer" and case in ("home","idle"):
        assert r["processes"]=="1" and not r["internal_start_ms"] and not r["full_ms"]
        return
    if case not in ("quick", "flow", "saved"):
        assert float(r["full_ms"]) >= float(r["button_ms"])
    if kind == "slint":
        assert r["processes"]=="1"
        return
    assert int(r["processes"]) >= 4
    mounted = float(r["internal_loaded_ms"])
    assert 0 < float(r["internal_controller_ms"]) <= mounted
    if case in ("quick", "flow", "saved"):
        assert mounted <= float(r["total_ms"])
    elif kind.startswith("fast"):
        assert mounted <= float(r["internal_handoff_ms"]) <= float(r["full_ms"])
    else:
        assert mounted <= float(r["button_ms"])

def summarize(folder, strict=True):
    data = {}
    for case, (n, kinds) in CASES.items():
        path = folder / (case+".csv")
        if not strict and not path.exists():
            continue
        rows = [r for r in csv.DictReader(path.read_text(encoding="utf-8-sig").splitlines()) if int(r["round"]) >= 0]
        assert all(r["case"] == case for r in rows)
        if strict:
            assert len(rows) == n * 2 * len(kinds.split()), (case,len(rows))
        for cpu in ("all","two"):
            for kind in kinds.split():
                samples = [r for r in rows if r["kind"]==kind and r["cpu"]==cpu]
                if strict:
                    assert sorted(int(r["round"]) for r in samples) == list(range(n)), (cpu,case,kind)
                if not samples:
                    continue
                for r in samples:
                    validate(r)
                item = {"n":len(samples), "gaps":sum(int(r["gap_frames"] or 0) > 0 for r in samples)}
                for key in FIELDS:
                    values = sorted(float(r[key]) for r in samples if r.get(key))
                    if not values:
                        continue
                    assert len(values)==len(samples), (case,kind,key)
                    item[key] = round(median(values),2)
                    if key == "confirm_to_report_ms":
                        item[key+"_max"] = values[-1]
                    if len(values)>=20:
                        item[key+"_p95"] = values[math.ceil(.95*len(values))-1]
                data.setdefault(case,{}).setdefault(cpu,{})[kind] = item
    return data

def flatten(data, file):
    with file.open("w",encoding="utf8",newline="") as stream:
        cols = ["case","cpu","kind","n","gaps"] + list(FIELDS) + [f+"_p95" for f in FIELDS]
        cols.append("confirm_to_report_ms_max")
        writer = csv.DictWriter(stream, fieldnames=cols)
        writer.writeheader()
        for case, groups in data.items():
            for cpu, group in groups.items():
                for kind, values in group.items():
                    writer.writerow(dict(case=case,cpu=cpu,kind=kind,**values))

def render(data, dest, images, folder):
    content = (LAB/"report.template.html").read_text(encoding="utf8")
    info = folder / "environment.json"
    meta = json.loads(info.read_text(encoding="utf8")) if info.exists() else {}
    content = content.replace("@@date@@",escape(meta.get("date", "本机复测")))
    content = content.replace("@@device@@",escape(meta.get("device", "本次复测未附设备记录。")))
    content = content.replace("@@limited@@",escape(meta.get("limited", "限制到两个物理核心")))
    content = content.replace("@@compact@@",escape(meta.get("compact", "仅 2 个核心")))
    content = content.replace("@@data@@", json.dumps(data, separators=(',',':')))
    for key in ("slint","web","defer"):
        png = (images/(key+".png")).read_bytes()
        assert png.startswith(b"\x89PNG")
        content = content.replace("@@"+key+"@@", "data:image/png;base64," + base64.b64encode(png).decode("ascii"))
    assert "@@" not in content
    dest.write_text(content,encoding="utf8")
    print(dest,dest.stat().st_size)

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder",type=Path,nargs="?",default=LAB/"results")
    parser.add_argument("--output",type=Path,default=LAB/"out/compare.html")
    parser.add_argument("--images",type=Path)
    args=parser.parse_args()
    data=summarize(args.folder)
    flatten(data,args.folder/"summary.csv")
    args.output.parent.mkdir(exist_ok=True,parents=True)
    render(data,args.output,args.images or args.folder,args.folder)
