"""Replay both scopes against the verified, private v0.1 snapshot."""
import csv
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from refresh import EXE, ROOT, SAMPLE, TARGET, digest

BASE = ROOT / ".local/baselines/v0.1"


# Compare against the immutable v0.1 fixtures without rewriting their files or
# changing object names, action order or any fields other than goal identifiers.
FROZEN_GOALS = {"open": "recovery", "style": "style", "load": "startup", "runtime": "runtime", "size": "size"}
CURRENT_GOALS = ("recovery", "startup", "style", "runtime", "size")


def current_goals(snapshot):
    result = snapshot.copy()
    if "policy" in snapshot:
        policy = snapshot["policy"]
        goals = [FROZEN_GOALS[g] for g in policy["goals"]]
        result["policy"] = dict(policy, goals=sorted(goals, key=CURRENT_GOALS.index))
    for field in ("findings", "optional", "actions"):
        if field in snapshot:
            result[field] = [dict(a, goals=[FROZEN_GOALS[g] for g in a["goals"]]) for a in snapshot[field]]
    return result


def run(exe, *args):
    proc = subprocess.run([exe, *args], check=True, capture_output=True)
    return json.loads(proc.stdout)


def require(ok, what):
    if not ok:
        raise ValueError(f"v0.1 mismatch: {what}")


def main():
    subprocess.run([sys.executable, "-B", BASE / "verify.py"], check=True)
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "xlfix"], cwd=ROOT, check=True)
    frozen = BASE / "xlfix.exe"
    for flag in ("-h", "--help"):
        expected_help = subprocess.check_output([frozen, flag]).replace(
            ",".join(FROZEN_GOALS).encode(), ",".join(CURRENT_GOALS).encode())
        require(subprocess.check_output([EXE, flag]) == expected_help, flag)
    with (BASE / "logs/replay.csv").open(encoding="utf8") as stream:
        rows = list(csv.DictReader(stream))
    diagnosed = {}
    for row in rows:
        name, scope = row["file"], row["scope"]
        src = SAMPLE / name
        require(digest(src) == row["input_sha256"], name)
        if name not in diagnosed:
            inspected = run(EXE, "client", "inspect", src)
            require(inspected["report"] == run(EXE, "diagnose", src) == current_goals(run(frozen, "diagnose", src)),
                    f"{name} diagnosis")
            diagnosed[name] = inspected
        plan = BASE / "plans" / scope / (name + ".json")
        applied = BASE / "applied" / scope / (name + ".json")
        expected = current_goals(json.loads(applied.read_text("utf8")))
        require(run(EXE, "plan", src, scope) == current_goals(json.loads(plan.read_text("utf8"))),
                f"{name} {scope} plan")
        with TemporaryDirectory(dir=TARGET) as tmp:
            for command in ([scope, src], ["apply", src, plan]):
                dest = Path(tmp) / (command[0] + src.suffix)
                label = f"{name} {scope} {command[0]}"
                require(run(EXE, *command, dest) == expected, label + " actions")
                require(dest.stat().st_size == int(row["output_bytes"])
                        and digest(dest) == row["output_sha256"], label + " output")
            actions = diagnosed[name][scope]["actions"]
            request = Path(tmp) / "request.json"
            request.write_text(json.dumps({
                "protocol_version": "0.2", "plan": json.loads(plan.read_text("utf8")),
                "confirmed_action_ids": [a["id"] for a in actions if a["requires_confirmation"]],
            }), "utf8")
            dest = Path(tmp) / ("client" + src.suffix)
            result = run(EXE, "client", "execute", src, request, dest)
            require(result["applied"] == diagnosed[name][scope] and
                    result["output_bytes"] == int(row["output_bytes"])
                    and digest(dest) == row["output_sha256"], f"{name} {scope} client replay")
        require(digest(src) == row["input_sha256"], name + " changed")
        print(name, scope, "OK", flush=True)
    print(f"Passed {len(diagnosed)} diagnoses and {len(rows)} plans, direct writes, CLI and v0.2 frozen plan replays.")


if __name__ == "__main__":
    main()
