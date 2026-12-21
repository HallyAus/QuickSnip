"""Check Rust event handlers against a fixture without moving the system pointer."""

import argparse
import json
import os
import pathlib
import subprocess
import time
from threading import Thread

from bench import RGB, destroy, setup, wait
from clipguard import ClipboardGuard

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("output", nargs="?", type=pathlib.Path)
parser.add_argument(
    "--live-series",
    action="store_true",
    help="Time eight consecutive primary display snips in live mode.",
)
parser.add_argument(
    "--memory",
    action="store_true",
    help="Check captured pixels, recent snips and preview without publishing to the clipboard.",
)
args = parser.parse_args()
if args.memory and args.output:
    parser.error("The memory fixture does not produce clipboard timings")
env = os.environ.copy()
env.pop("QUICKSNIP_LIVE_SERIES", None)
if args.live_series:
    env["QUICKSNIP_LIVE_SERIES"] = "1"

root = pathlib.Path(__file__).resolve().parents[1]
build = subprocess.check_output(
    ["cargo", "test", "--locked", "--release", "--no-run", "--message-format=json"],
    cwd=root,
    text=True,
)
binary = next(
    item["executable"]
    for item in map(json.loads, build.splitlines())
    if item.get("executable")
)
subprocess.run([binary, "--list"], check=True, capture_output=True, timeout=70)
surfaces = setup(pattern=True)
guard = None if args.memory else ClipboardGuard(surfaces[0])
try:
    if guard is not None:
        guard.save()
        guard.assert_current()
        env["QUICKSNIP_SEQUENCE"] = str(guard.sequence)
    else:
        env.pop("QUICKSNIP_SEQUENCE", None)
    proc = subprocess.Popen(
        [binary, "real_pixels", "--ignored", "--nocapture"],
        cwd=root,
        env={
            **env,
            "QUICKSNIP_FIXTURE": "memory-bands-v1"
            if args.memory
            else "coloured-bands-v2",
            "QUICKSNIP_CANVAS": str(surfaces[0]),
            "QUICKSNIP_PYTHON_PID": str(os.getpid()),
        },
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )
    # Drain diagnostics while we pump the test desktop. Windows pipes can fill
    # before the process exits, especially if a graphics driver reports errors.
    output = []
    reader = Thread(target=lambda: output.extend(proc.stdout))
    reader.start()
    deadline = time.monotonic() + 60
    try:
        while proc.poll() is None:
            wait(0.005)
            if time.monotonic() > deadline:
                raise RuntimeError("Test fixture timed out")
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait()
        reader.join()
        proc.stdout.close()
    out = "".join(output)
    print(out)
    if proc.returncode:
        raise RuntimeError(f"Selection workflow failed with {proc.returncode:#x}")
    rows = []
    for line in out.splitlines():
        if args.memory and line.startswith("MEMORY "):
            _, mode, case = line.split()
            rows.append({"mode": mode, "case": case})
        if not args.memory and line.startswith("SAMPLE "):
            (
                _,
                mode,
                case,
                gpu,
                x,
                y,
                x1,
                y1,
                begin,
                moves,
                duration,
                ready,
                posted,
                readable,
            ) = line.split()
            if (
                not 0 < float(ready) <= float(posted) <= float(readable)
                or int(moves) < 40
            ):
                raise RuntimeError("Invalid phase measurements")
            rows.append(
                {
                    "mode": mode,
                    "case": case,
                    "gpu_outputs": int(gpu),
                    "begin_ms": float(begin),
                    "moves": int(moves),
                    "moves_ms": float(duration),
                    "ready_ms": float(ready),
                    "rect": [int(i) for i in (x, y, x1, y1)],
                    "handler_ms": float(posted),
                    "readable_ms": float(readable),
                }
            )
    if args.live_series and (
        len(rows) != 8
        or any(row["case"] != "primary" or row["mode"] != "live" for row in rows)
    ):
        raise RuntimeError("Incomplete live sequence")
    for mode in () if args.live_series else ("live", "freeze"):
        cases = [row["case"] for row in rows if row["mode"] == mode]
        if (
            cases.count("primary") < 5
            or "changing" not in cases
            or "unsettled" not in cases
            or "reverse" not in cases
        ):
            raise RuntimeError(f"Incomplete {mode} test sequence")
    if args.output:
        args.output.write_text(json.dumps(rows, indent=2) + "\n")
finally:
    try:
        if guard is not None and guard.sequence is not None:
            for _ in range(60):
                if guard.read_test(800, 500, RGB):
                    break
                wait(0.005)
            guard.restore()
            print("Clipboard contents restored and verified.")
    finally:
        for h in surfaces:
            destroy(h)
