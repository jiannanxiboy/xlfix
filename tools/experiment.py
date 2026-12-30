"""Run a development command with disposable copies of selected samples."""
from pathlib import Path
import os
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]


def main(args):
    if "--" not in args or args[0] == "--" or args[-1] == "--":
        raise SystemExit("usage: py tools/experiment.py SAMPLE_NAME ... -- COMMAND ...")
    split = args.index("--")
    with TemporaryDirectory(dir=ROOT / "target", prefix="experiment-") as work:
        folder = Path(work)
        samples = folder / "sample"
        samples.mkdir()
        for name in args[:split]:
            if (Path(name).name != name or name.startswith("~$")
                    or Path(name).suffix.lower() not in (".xls", ".xlsx")):
                raise SystemExit(f"Expected a workbook filename: {name}")
            shutil.copyfile(ROOT / "sample" / name, samples / name)
        shutil.copytree(ROOT / "tools", folder / "tools",
                        ignore=shutil.ignore_patterns("__pycache__"))
        release = folder / "target/release"
        release.mkdir(parents=True)
        exe = ROOT / "target/release/xlfix.exe"
        if exe.exists():
            shutil.copyfile(exe, release / exe.name)
        env = dict(os.environ, XLFIX_RUNS=str(folder / ".local/runs"))
        return subprocess.run(args[split + 1:], cwd=folder, env=env).returncode


if __name__ == "__main__":
    (ROOT / "target").mkdir(exist_ok=True)
    sys.exit(main(sys.argv[1:]))
