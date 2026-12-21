"""Check QuickSnip's isolated selection and synthetic GPU benchmarks."""

import argparse
import json
import re
import statistics
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FOCUS = "overlay::background::background_capture_and_paste_focus"
GAPS = "overlay::background::synthetic_capture_fills_monitor_gaps_with_black"
WAKE = "overlay::background::gpu_preview_wakes_controller"
SETUP = "overlay::background::background_selection_setup"
GPU = "gpu::perf::background_gpu"
SIZES = ("800x500", "4k")
SAMPLES = 32
PAIRS = (("reuse", "fresh"), ("preview", "previous_preview"))
GPU_KEYS = {f"{mode}_{size}" for pair in PAIRS for mode in pair for size in SIZES}
GPU_KEYS.add("portrait")
# Each limit adds both a relative allowance and a fixed floor in nanoseconds.
DIRECT = {"median": (20, 250_000)}
BASELINE = {"median": (25, 250_000), "p95": (50, 1_000_000)}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique_object(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), "Duplicate JSON field")
    return obj


def run(command, timeout):
    result = subprocess.run(
        command,
        check=False,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        cwd=ROOT,
        capture_output=True,
        encoding="utf-8",
        timeout=timeout,
    )
    if result.returncode:
        raise ValueError(
            f"Command failed ({result.returncode})\n{result.stderr}\n{result.stdout[-3000:]}"
        )
    return result.stdout


def fixtures():
    build = run(
        [
            "cargo",
            "test",
            "--offline",
            "--locked",
            "--release",
            "--no-run",
            "--message-format=json",
        ],
        600,
    )
    binaries = [
        item["executable"]
        for item in map(json.loads, build.splitlines())
        if item.get("reason") == "compiler-artifact"
        and item["target"]["name"] == "quicksnip"
        and item["target"]["kind"] == ["bin"]
        and item["profile"]["test"] is True
        and item.get("executable")
    ]
    require(len(binaries) == 1, "Expected exactly one QuickSnip test binary")
    logs = {}
    for name in (FOCUS, GAPS, WAKE, SETUP, GPU):
        command = [binaries[0], "--exact", name, "--test-threads=1", "--nocapture"]
        if name in (SETUP, GPU):
            command.append("--ignored")
        text = run(command, 120)
        # libtest succeeds even when an exact filter matches zero tests.
        require(
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;" in text,
            f"Expected one successful test for {name}\n{text[-1000:]}",
        )
        # In single threaded mode the first println may share libtest's line.
        logs[name] = text.replace(f"test {name} ... ", "", 1)
    return logs


def line(text, prefix):
    matches = [s for s in text.splitlines() if s.startswith(prefix)]
    require(len(matches) == 1, f"Expected exactly one {prefix.strip()} result")
    return matches[0][len(prefix) :]


def parse(logs):
    checked = re.fullmatch(
        r"(\d+) copy and preview paths on (\d+) isolated outputs",
        line(logs[FOCUS], "Checked "),
    )
    focus = re.fullmatch(
        r"0/104, initial 104, held 104, hidden 0, panels (\d+)",
        line(logs[SETUP], "focus misses "),
    )
    require(
        checked and focus,
        "Missing copy checks or focus did not return on all 104 trials",
    )
    gpu = json.loads(line(logs[GPU], "GPU_METRICS "), object_pairs_hook=unique_object)
    require(
        isinstance(gpu, dict)
        and set(gpu) == {"vendor", "device", "samples_ns", "allocations"},
        "Invalid GPU metrics",
    )
    series = gpu["samples_ns"]
    require(
        isinstance(series, dict) and set(series) == GPU_KEYS, "Incomplete GPU scenarios"
    )
    series["setup"] = json.loads(line(logs[SETUP], "SETUP_NS "))
    report = {
        "schema": 1,
        "checks": {
            "paths": int(checked[1]),
            "outputs": int(checked[2]),
            "panels": int(focus[1]),
            "focus_misses": 0,
        },
        "gpu": {"vendor": gpu["vendor"], "device": gpu["device"]},
        "allocations": gpu["allocations"],
        "samples_ns": series,
    }
    report["stats_ns"] = summarize(report)
    return report


def summarize(report):
    require(
        type(report["schema"]) is int and report["schema"] == 1,
        "Unsupported report schema",
    )
    checks = report["checks"]
    require(
        isinstance(checks, dict)
        and set(checks) == {"paths", "outputs", "panels", "focus_misses"}
        and all(type(n) is int for n in checks.values())
        and checks["focus_misses"] == 0
        and 1 <= checks["panels"] <= checks["outputs"]
        and checks["paths"] % 2 == 0
        and 2 * checks["outputs"] <= checks["paths"] <= 4 * checks["outputs"],
        "Invalid copy coverage or focus checks",
    )
    gpu = report["gpu"]
    require(
        isinstance(gpu, dict)
        and set(gpu) == {"vendor", "device"}
        and all(type(n) is int and 0 < n <= 65535 for n in gpu.values()),
        "Invalid GPU identity",
    )
    allocations = report["allocations"]
    require(
        allocations == {"fresh": 2 * SAMPLES, "reuse": 0}
        and all(type(n) is int for n in allocations.values()),
        "Expected 64 fresh and zero additional reused staging allocations",
    )
    series = report["samples_ns"]
    require(
        isinstance(series, dict) and set(series) == GPU_KEYS | {"setup"},
        "Incomplete benchmark scenarios",
    )
    stats = {}
    for name, values in series.items():
        count = 100 if name == "setup" else SAMPLES
        require(
            isinstance(values, list)
            and len(values) == count
            and all(type(ns) is int and 0 < ns < 2**63 for ns in values),
            f"Expected {count} positive nanosecond timings for {name}",
        )
        stats[name] = {
            "median": statistics.median(values),
            "p95": sorted(values)[(95 * count - 1) // 100],  # nearest rank
        }
    return stats


def compare(report, baseline=None):
    stats = report["stats_ns"]
    failures = []
    comparisons = {}

    def check(label, current, reference, limits):
        rows = comparisons[label] = {}
        for key in ("median", "p95"):
            old, new = reference[key], current[key]
            row = rows[key] = {
                "reference_ns": old,
                "current_ns": new,
                "change_pct": round(100 * (new - old) / old, 2),
            }
            if key in limits:
                percent, extra = limits[key]
                row["limit_ns"] = old * (100 + percent) / 100 + extra
                if new > row["limit_ns"]:
                    failures.append(f"{label} {key}")

    for size in SIZES:
        for current, reference in PAIRS:
            check(
                f"{current} vs {reference} {size}",
                stats[f"{current}_{size}"],
                stats[f"{reference}_{size}"],
                DIRECT,
            )
    if baseline is not None:
        previous = summarize(baseline)
        require(
            previous == baseline["stats_ns"] and baseline["failures"] == [],
            "Invalid baseline",
        )
        require(baseline["gpu"] == report["gpu"], "GPU differs from the baseline")
        require(
            baseline["checks"] == report["checks"],
            "Display coverage differs from the baseline",
        )
        for name, current in stats.items():
            check(f"{name} vs baseline", current, previous[name], BASELINE)
    report.update(comparisons=comparisons, failures=failures)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument(
        "--record-baseline", type=Path, help="Save this run as a baseline if it passes"
    )
    group.add_argument(
        "--baseline", type=Path, help="Check medians and p95 against a saved run"
    )
    parser.add_argument(
        "--output", type=Path, help="Write JSON including raw timings and comparisons"
    )
    args = parser.parse_args(argv)
    try:
        protected = args.baseline or args.record_baseline
        if args.output and protected:
            require(
                args.output.resolve() != protected.resolve()
                and not (
                    args.output.exists()
                    and protected.exists()
                    and args.output.samefile(protected)
                ),
                "Use separate files for the output and baseline",
            )
        baseline = None
        if args.baseline:
            baseline = json.loads(
                args.baseline.read_text(encoding="utf-8"),
                object_pairs_hook=unique_object,
            )
            require(isinstance(baseline, dict), "Expected a baseline report")
        report = parse(fixtures())
        compare(report, baseline)
        print(
            f"Checked {report['checks']['paths']} copy and preview paths, zero focus misses"
        )
        print("Times in ms                 median        p95")
        for name, stats in report["stats_ns"].items():
            print(f"{name:<24}{stats['median'] / 1e6:10.3f} {stats['p95'] / 1e6:10.3f}")
        for name, rows in report["comparisons"].items():
            print(
                f"{name:<28} median {rows['median']['change_pct']:+.2f}%"
                f"  p95 {rows['p95']['change_pct']:+.2f}%"
            )
        data = json.dumps(report, indent=2) + "\n"
        if args.output:
            args.output.write_text(data, encoding="utf-8")
        if report["failures"]:
            print("Regression in " + ", ".join(report["failures"]), file=sys.stderr)
            return 1
        if args.record_baseline:
            args.record_baseline.write_text(data, encoding="utf-8")
        return 0
    except (
        OSError,
        subprocess.TimeoutExpired,
        ValueError,
        KeyError,
        TypeError,
    ) as error:
        print(f"Benchmark failed. {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
