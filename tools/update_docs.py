"""Derive all live tables and regression findings from saved, unrounded trials."""
import hashlib
import json
from pathlib import Path
from statistics import median
from tempfile import NamedTemporaryFile

from refresh import ROOT

LATEST = ROOT / "docs/measurements/latest.json"
ARCHIVE = ROOT / "docs/archive/measurements/benchmarks"
START = "<!-- xlfix:benchmark:start -->"
END = "<!-- xlfix:benchmark:end -->"


def fingerprint(root=ROOT):
    """Include uncommitted modules and generated scores, independent of checkout EOL."""
    paths = [root / "Cargo.lock"]
    for package in [root, *sorted((root / "crates").glob("*"))]:
        paths.extend([package / "Cargo.toml", package / "build.rs"])
        paths.extend(sorted((package / "src").rglob("*"), key=lambda p: p.parts))
    h = hashlib.sha256()
    for path in paths:
        if path.is_file():
            h.update(path.relative_to(root).as_posix().encode() + b"\0")
            h.update(hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).digest())
    return h.hexdigest()


def encode(data):
    return json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n"


def identity(data):
    return hashlib.sha256(encode(data).encode()).hexdigest()


def baseline(data):
    key = data["previous"]
    if key is None:
        return None
    if len(key) != 64 or not all(c in "0123456789abcdef" for c in key):
        raise ValueError("Invalid previous benchmark ID")
    old = json.loads((ARCHIVE / f"{key}.json").read_text(encoding="utf-8"))
    if identity(old) != key:
        raise ValueError("Archived benchmark checksum mismatch")
    return old


def batch(data, metric):
    # Each column is one full run. Per-file medians are not additive.
    files = data["samples"].values()
    return median(round(sum(values), 2) for values in
                  zip(*(item[metric] for item in files), strict=True))


def compare(old, new):
    """Only compare the same inputs. Return performance warnings and review items."""
    warnings, review = [], []
    if not old:
        return warnings, review
    before, after = old["samples"], new["samples"]
    same_set = before.keys() == after.keys()

    def slower(label, a, b, pct, minimum=0):
        delta = round(b - a, 6)
        if delta > minimum and delta > round(a * pct / 100, 6):
            warnings.append(f"{label}耗时从 {a:,.2f} 增至 {b:,.2f} ms")

    def larger(label, a, b):
        if b * 100 > a * 101:
            warnings.append(f"{label} 输出从 {a:,} 增至 {b:,} 字节")

    for name in sorted(before.keys() | after.keys()):
        a, b = before.get(name), after.get(name)
        if not a or not b or a["input_sha256"] != b["input_sha256"]:
            review.append(f"{name} 原件集合或指纹改变，跳过该文件及整批比较")
            same_set = False
            continue
        for field, label in (("wall_ms", "CLI"), ("engine_ms", "引擎")):
            slower(f"{name} {label} ", median(a[field]), median(b[field]), 20, 100)
        larger(name, a["output_bytes"], b["output_bytes"])
        if a["rules"] != b["rules"]:
            review.append(f"{name} 规则命中数变化 {a['rules']} → {b['rules']}")
        elif a["actions_sha256"] != b["actions_sha256"]:
            review.append(f"{name} 动作明细变化")
        if a["output_sha256"] != b["output_sha256"]:
            change = ("解压内容或 XLS 变化" if a["content_sha256"] != b["content_sha256"]
                      else "解压内容一致")
            review.append(f"{name} 输出指纹变化（{change}）")
    if same_set:
        for field, label in (("wall_ms", "CLI"), ("engine_ms", "引擎")):
            slower(f"整批 {label} ", batch(old, field), batch(new, field), 10)
        larger("整批", sum(x["output_bytes"] for x in before.values()),
               sum(x["output_bytes"] for x in after.values()))
    return warnings, review


def file_size(size):
    if size >= 1024 ** 2:
        return f"{size / 1024 ** 2:.2f} MiB"
    if size >= 1024:
        return f"{size / 1024:.2f} KiB"
    return f"{size} B"


def render(data):
    files = data["samples"]
    src = sum(x["input_bytes"] for x in files.values())
    dst = sum(x["output_bytes"] for x in files.values())
    engine, wall = batch(data, "engine_ms"), batch(data, "wall_ms")
    line = (f"默认 `optimize` 处理 {len(files)} 份样本，体积从 {file_size(src)} "
            f"变为 {file_size(dst)}（缩减 {1-dst/src:.2%}），"
            f"引擎用时 {engine/1000:.3f} 秒，CLI 总耗时 {wall/1000:.3f} 秒。")
    failed = sum(x["input_open_ms"] is None for x in files.values())
    copied = [Path(name).stem.removeprefix("workbook") for name, x in files.items()
              if x["input_sha256"] == x["output_sha256"]]
    status = (f"原件中有 {failed} 份无法正常打开，" if failed else "原件均能正常打开，")
    status += f"{len(files)} 份副本均可正常打开。"
    if copied:
        status += f"样本 {'、'.join(copied)} 为原样复制。"
    rows = [
        "## 最新引擎实测", "", line, "",
        status, "",
        "| 样本 | 工作表数 | 原件体积 | 副本体积 | 缩减比例 | 原件打开 ms | 副本打开 ms | 引擎执行 ms |",
        "|---|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for name, x in sorted(files.items(), key=lambda pair: int(Path(pair[0]).stem.removeprefix("workbook"))):
        a, b = x["input_bytes"], x["output_bytes"]
        opened = "失败" if x["input_open_ms"] is None else f"{x['input_open_ms']:,}"
        saved = f"{1-b/a:.2%}" if b <= a else f"增加 {b-a:,} 字节"
        rows.append(f"| {Path(name).stem.removeprefix('workbook')} | {x['sheets']} | "
                    f"{file_size(a)} | {file_size(b)} | {saved} | {opened} | "
                    f"{x['output_open_ms']:,} | {median(x['engine_ms']):,} |")
    rows += ["", f"{data['measured_at'][:10]} 在 Windows 上使用 release 版实测。"
             f"引擎和 CLI 耗时取 {data['rounds']} 轮中位数，均不含 Excel 打开时间。",
             "", f"Excel {data['excel']['version']} 在独立实例中只读打开原件和副本各一次，"
             "不计 Excel 启动时间。工作表数以副本为准。"]
    if copied:
        rows[-1] += "原样复制的文件内容相同，打开耗时差异属于测量波动。"
    if data["excel"].get("reused"):
        rows += ["", f"Excel 打开记录沿用 {data['excel']['measured_at'][:10]} 的实测数据。"
                 "本轮逐份核对原件和副本的 SHA-256，全部一致。"]
    if "rebuild-biff" in files.get("workbook5.xls", {}).get("rules", {}):
        rows += ["", "样本 5 重建时会丢弃部分内容，其体积缩减不能计作无损优化收益。"]
    rows += ["", f"<!-- snapshot-sha256: {identity(data)} -->"]
    return {
        ROOT / "README.md": f"[最新引擎实测](docs/samples.md#最新引擎实测) · {line}",
        ROOT / "docs/samples.md": "\n".join(rows),
    }


def replace_block(text, block):
    if text.count(START) != 1 or text.count(END) != 1 or text.index(START) > text.index(END):
        raise ValueError("Missing, reversed or duplicate benchmark markers")
    return text.split(START)[0] + START + "\n" + block + "\n" + END + text.split(END)[1]


def atomic_write(path, body):
    path.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        tmp = Path(stream.name)
    try:
        tmp.write_bytes(body)
        tmp.replace(path)
    finally:
        tmp.unlink(missing_ok=True)


def publish(data, previous):
    """Archive the old record first, install latest last, roll back partial updates."""
    if previous and data != previous:
        archive = ARCHIVE / f"{identity(previous)}.json"
        if not archive.exists():
            atomic_write(archive, encode(previous).encode())
    baseline(data)  # Verify the comparison record before publishing.
    blocks = render(data)
    original = {p: p.read_bytes() for p in blocks}
    updates = {p: replace_block(original[p].decode(), block).encode() for p, block in blocks.items()}
    original[LATEST] = LATEST.read_bytes() if LATEST.exists() else None
    if (json.loads(original[LATEST]) if original[LATEST] else None) != previous:
        raise ValueError("Baseline changed during measurement")
    updates[LATEST] = encode(data).encode()
    changed = []
    try:
        for path, body in updates.items():
            if (path.read_bytes() if path.exists() else None) != original[path]:
                raise ValueError(f"Concurrent edit: {path}")
            if body == original[path]:
                continue
            atomic_write(path, body)
            changed.append(path)
    except BaseException:
        for path in reversed(changed):
            if original[path] is None:
                path.unlink(missing_ok=True)
            else:
                atomic_write(path, original[path])
        raise


if __name__ == "__main__":
    # Re-render after a template change. Never relabel stale measurements.
    from check_docs import check_inputs

    snapshot = json.loads(LATEST.read_text(encoding="utf-8"))
    check_inputs(snapshot, strict=True)
    publish(snapshot, snapshot)
