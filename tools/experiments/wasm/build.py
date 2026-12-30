"""Build a WASI reactor and embed it in an offline HTML file."""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
SDK = ROOT / "packages/sdk"
BINARY = ROOT / "target/wasm32-wasip1/release/xlfix_wasm.wasm"
OUT = ROOT / "dist/xlfix-offline.html"
TARGET = "wasm32-wasip1"


def replace(text, old, new):
    if text.count(old) != 1:
        raise ValueError(f"Review platform adapter, expected one occurrence of {old!r}")
    return text.replace(old, new)


def write_if_changed(dest, data):
    dest.parent.mkdir(parents=True, exist_ok=True)
    if not dest.exists() or dest.read_bytes() != data:
        dest.write_bytes(data)


def build():
    env = dict(os.environ)
    env["PATH"] = str(ROOT / ".local/toolchains/zig/ziglang") + os.pathsep + env["PATH"]
    if not shutil.which("zig", path=env["PATH"]):
        raise SystemExit("Install ziglang 0.14.1 as described in README.md")
    env.update(CC_wasm32_wasip1="zig cc -target wasm32-wasi -O3", AR_wasm32_wasip1="zig ar",
               CRATE_CC_NO_DEFAULTS="1", CARGO_TARGET_DIR=str(ROOT / "target"))
    # Panic locations in dependencies otherwise disclose the builder's home directory.
    flags = (env["CARGO_ENCODED_RUSTFLAGS"].split("\x1f") if "CARGO_ENCODED_RUSTFLAGS" in env
             else env.get("RUSTFLAGS", "").split())
    cargo_home = Path(env.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    flags.extend([f"--remap-path-prefix={cargo_home}=/cargo", f"--remap-path-prefix={ROOT}=/xlfix"])
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    subprocess.run(["cargo", "rustc", "-p", "xlfix-wasm", "--locked", "--lib", "--release", "--target", TARGET,
                    "--", "-C", "link-arg=--max-memory=268435456",
                    "-C", "strip=symbols"], cwd=ROOT, env=env, check=True)
    print("WASM", BINARY.stat().st_size, hashlib.sha256(BINARY.read_bytes()).hexdigest())


def package():
    subprocess.run(["node", "node_modules/typescript/bin/tsc", "-p", "tsconfig.json"], cwd=SDK, check=True)
    wasm = BINARY.read_bytes()
    worker = (SDK / "src/worker.js").read_text("utf8")
    app = (SDK / "dist/index.js").read_text("utf8") + "\n" + (HERE / "app.js").read_text("utf8")
    app = replace(app, "__WORKER_SOURCE__", json.dumps(worker, ensure_ascii=False))
    app = replace(app, "__WASM__", base64.b64encode(wasm).decode())
    css = (HERE / "style.css").read_text("utf8")
    html = (HERE / "index.html").read_text("utf8")
    for key, data in [("SCRIPT", app), ("STYLE", css)]:
        digest = base64.b64encode(hashlib.sha256(data.encode()).digest()).decode()
        html = replace(html, f"__{key}_HASH__", digest)
        html = replace(html, f"__{key}__", data)
    write_if_changed(OUT, html.encode("utf8"))
    print(OUT, OUT.stat().st_size, hashlib.sha256(OUT.read_bytes()).hexdigest())


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    choice = cli.add_mutually_exclusive_group()
    choice.add_argument("--wasm-only", action="store_true")
    choice.add_argument("--html-only", action="store_true")
    args = cli.parse_args()
    if not args.html_only:
        build()
    if not args.wasm_only:
        package()
