"""Check that empty plans preserve both stored and native Excel archives byte for byte."""
import argparse
import csv
import json
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from check_excel_compression import compare, equal


def run(source, folder, exe, log):
    plain = folder / "stored.xlsx"
    with ZipFile(source) as z, ZipFile(plain, "x") as stored:
        for info in z.infolist():
            with z.open(info) as src, stored.open(info.filename, "w", force_zip64=info.file_size >= 2**31) as dst:
                shutil.copyfileobj(src, dst, 1 << 20)
    for variant, path in (("stored", plain), ("native", source)):
        output = folder / f"{variant}-out.xlsx"
        cmd = subprocess.run([exe, "repair", path, output, "--goals", "recovery"],
                             capture_output=True, check=True)
        if json.loads(cmd.stdout)["actions"] or any(
            json.loads(line)["stage"] in ("write", "seal", "size-fallback") for line in cmd.stderr.splitlines()
        ):
            raise RuntimeError(f"{source.name}: expected a direct copy without detected repairs")
        row = compare(output, path)
        with output.open("rb") as a, path.open("rb") as b:
            identical = equal(a, b)
        log.writerow([variant, source.stem, *row, int(identical)])
        if any(row[4:7]):
            raise RuntimeError(f"{source.name}: parts changed")
        if not identical:
            raise RuntimeError(f"{source.name}: empty plan changed the input")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--exe", type=Path, default=Path("target/release/xlfix.exe"))
    args = parser.parse_args()
    inputs = sorted(args.source.glob("*.xlsx"))
    if not inputs:
        parser.error("expected Excel-saved XLSX files")
    log = csv.writer(sys.stdout, lineterminator="\n")
    log.writerow("source sample output_bytes input_bytes same_stream different_stream rewritten added "
                 "removed different_parts identical_file".split())
    for path in inputs:
        with TemporaryDirectory(dir="target") as folder:
            run(path, Path(folder), args.exe, log)


if __name__ == "__main__":
    main()
