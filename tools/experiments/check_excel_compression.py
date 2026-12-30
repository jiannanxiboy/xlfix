"""Separate XLSX part edits from raw ZIP compression differences after Excel saves."""
import argparse
import csv
from pathlib import Path
import struct
import sys
from zipfile import ZipFile


def compressed(file, info):
    file.seek(info.header_offset + 26)
    name, extra = struct.unpack("<HH", file.read(4))
    file.seek(name + extra, 1)
    for remaining in range(info.compress_size, 0, -(1 << 20)):
        n = min(remaining, 1 << 20)
        chunk = file.read(n)
        if len(chunk) != n:
            raise EOFError(info.filename)
        yield chunk


def equal(a, b):
    while True:
        left = a.read(1 << 20)
        if left != b.read(1 << 20):
            return False
        if not left:
            return True


def compare(source, reference):
    same, different, rewritten = [], [], []
    with ZipFile(source) as a, ZipFile(reference) as b, source.open("rb") as fa, reference.open("rb") as fb:
        names, saved = set(a.namelist()), set(b.namelist())
        assert len(names) == len(a.infolist()) and len(saved) == len(b.infolist())
        for name in sorted(names & saved):
            x, y = a.getinfo(name), b.getinfo(name)
            if (x.file_size, x.CRC) != (y.file_size, y.CRC):
                rewritten.append(name)
                continue
            with a.open(x) as left, b.open(y) as right:
                if not equal(left, right):
                    rewritten.append(name)
                    continue
            if (x.compress_type, x.compress_size) == (y.compress_type, y.compress_size) and all(
                left == right for left, right in zip(compressed(fa, x), compressed(fb, y), strict=True)
            ):
                same.append(name)
            else:
                different.append(name)
        return [source.stat().st_size, reference.stat().st_size,
                len(same), len(different), len(rewritten), len(saved - names), len(names - saved),
                " ".join(different)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("resaved", type=Path)
    parser.add_argument("--rounds", type=int, default=2)
    parser.add_argument("--exact-file", action="store_true",
                        help="also require full file equality, including Excel's own edits")
    args = parser.parse_args()
    inputs = sorted(args.source.glob("*.xlsx"))
    if not inputs or args.rounds <= 0:
        parser.error("expected XLSX inputs and positive round count")
    log = csv.writer(sys.stdout, lineterminator="\n")
    log.writerow("round sample input_bytes output_bytes same_stream different_stream rewritten added "
                 "removed different_parts identical_file".split())
    failed = False
    for i in range(1, args.rounds + 1):
        folder = args.resaved / str(i)
        comparable = 0
        for path in inputs:
            saved = folder / path.name
            row = compare(path, saved)
            with path.open("rb") as left, saved.open("rb") as right:
                identical = equal(left, right)
            log.writerow([i, path.stem, *row, int(identical)])
            comparable += row[2] + row[3]
            if not row[2] and not row[3]:
                print(f"{path.name} round {i}: no identical parts to compare", file=sys.stderr)
            failed |= row[3] != 0 or (args.exact_file and not identical)
        failed |= comparable == 0
        inputs = [folder / path.name for path in inputs]
    if failed:
        raise SystemExit("comparison failed or no comparable members; see CSV")


if __name__ == "__main__":
    main()
