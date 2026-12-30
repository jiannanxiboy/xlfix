"""Run the same read-only checks locally and on CI. No workbooks are published."""
import argparse
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def run(*args):
    print("+", *args, flush=True)
    subprocess.run(args, cwd=ROOT, check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--samples", action="store_true", help="also test the private workbook set")
    parser.add_argument("--strict", action="store_true", help="fail on stale benchmark documentation")
    args = parser.parse_args()
    flags = (["--samples"] if args.samples else []) + (["--strict"] if args.strict else [])
    run(sys.executable, "-B", "tools/check_docs.py", *flags)
    run("cargo", "fmt", "--all", "--", "--check")
    run("cargo", "clippy", "--workspace", "--locked", "--all-targets", "--all-features", "--", "-D", "warnings")
    run("cargo", "test", "--workspace", "--locked")
    # Standalone experiments import their helpers from the same directory.
    tools = ROOT / "tools"
    for script in tools.rglob("*.py"):
        compile(script.read_bytes(), str(script), "exec")
    for directory in sorted({test.parent for test in tools.rglob("test_*.py")}):
        run(sys.executable, "-B", "-m", "unittest", "discover",
            "-s", str(directory.relative_to(ROOT)), "-p", "test_*.py")
    if args.samples:
        run("cargo", "test", "--workspace", "--release", "--locked", "--features", "sample-tests")


if __name__ == "__main__":
    main()
