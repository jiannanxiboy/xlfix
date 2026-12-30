"""Build isolated copies of the same workspace. Never edit the live engine."""
import argparse
import hashlib
import os
import shutil
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
LAB = Path(os.environ.get("XLFIX_PERF_LAB", ROOT / "target" / "perf-report")).resolve()
TARGET = "wasm32-wasip1"


def put(path, data):
    if not path.exists() or path.read_bytes() != data:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)


def snapshot():
    inputs = [ROOT / "Cargo.toml", ROOT / "Cargo.lock",
              *sorted((ROOT / "src").rglob("*.rs")), *sorted((ROOT / "examples").rglob("*.rs")),
              *sorted((ROOT / "crates").rglob("*"))]
    contents = {p.relative_to(ROOT).as_posix(): p.read_bytes() for p in inputs
                if p.is_file() and p.suffix in (".rs", ".toml", ".lock", ".json", ".txt", ".csv")}
    contents["examples/report.rs"] = (HERE / "native.rs").read_bytes()
    return contents


def prepare(variant, inputs=None):
    work = LAB / variant
    contents = dict(inputs if inputs is not None else snapshot())
    if variant in ("previous", "trial", "adaptive", "bounded"):
        from overlay import instrument
        archived = LAB / "v1-original/lab" if variant == "previous" else None
        instrument(contents, variant, archived)
    elif variant != "base":
        raise ValueError(variant)
    for path, data in contents.items():
        put(work / path, data)
    return work


def build(variant, wasm=False, inputs=None):
    work = prepare(variant, inputs)
    env = dict(os.environ, CARGO_TARGET_DIR=str(work / "target"), CARGO_NET_OFFLINE="true")
    if wasm:
        env["PATH"] = str(ROOT / ".local/toolchains/zig/ziglang") + os.pathsep + env["PATH"]
        if not shutil.which("zig", path=env["PATH"]):
            raise SystemExit("See tools/experiments/wasm/README.md for Zig setup")
        env.update(CC_wasm32_wasip1="zig cc -target wasm32-wasi -O3", AR_wasm32_wasip1="zig ar",
                   CRATE_CC_NO_DEFAULTS="1")
        cmd = ["cargo", "rustc", "-p", "xlfix-wasm", "--locked", "--lib", "--release", "--target",
               TARGET, "--", "-C", "link-arg=--max-memory=268435456", "-C", "strip=symbols"]
        binary = work / "target" / TARGET / "release/xlfix_wasm.wasm"
    else:
        cmd = ["cargo", "build", "--locked", "--release", "-p", "xlfix", "--example", "report"]
        binary = work / "target/release/examples" / ("report.exe" if os.name == "nt" else "report")
    subprocess.run(cmd, cwd=work, env=env, check=True)
    print(variant, binary.name, hashlib.sha256(binary.read_bytes()).hexdigest(), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variants", nargs="+", choices=["base", "trial", "previous", "adaptive", "bounded"])
    parser.add_argument("--target", choices=["native", "web", "both"], default="both")
    args = parser.parse_args()
    if set(args.variants) & {"adaptive", "bounded"} and args.target != "native":
        parser.error("optional direct CLI variants require --target native")
    inputs = snapshot()
    for name in args.variants:
        for web in ([False, True] if args.target == "both" else [args.target == "web"]):
            build(name, web, inputs)
