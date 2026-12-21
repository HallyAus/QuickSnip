"""Compare warm selection setup on a private Windows desktop. No screen reads or clipboard writes."""

import argparse
import io
import json
import os
import re
import statistics
import subprocess
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RELEASES = {
    "0.3.0": "4326c45bad94daebe90ac1ddc3602965ce337b24",
    "0.4.0": "455a3c99ed17ad766c90cc0f7e5b3777128fa4bc",
}
TEST = "overlay::background::background_selection_setup"


def reference(path, version):
    # Only known revisions with an isolated fixture or adapter are allowed.
    source = subprocess.check_output(
        [
            "git",
            "archive",
            "--format=zip",
            RELEASES[version],
            "Cargo.toml",
            "Cargo.lock",
            "build.rs",
            "src",
            "assets",
        ],
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        cwd=ROOT,
    )
    with zipfile.ZipFile(io.BytesIO(source)) as files:
        files.extractall(path)
    if version == "0.4.0":
        # This release already includes the isolated timing fixture.
        return
    with (path / "Cargo.toml").open("a", encoding="utf8") as file:
        file.write(
            "\n[dev-dependencies]"
            + (ROOT / "Cargo.toml")
            .read_text(encoding="utf8")
            .split("[dev-dependencies]")[1]
        )
    fixture = (
        (ROOT / "src/background.rs")
        .read_text(encoding="utf8")
        .split("// Integration path")[0]
    )
    fixture = fixture.replace(
        "crate::actions::Mode::Copy, false", "crate::actions::Mode::Copy"
    )
    # The earlier release can leave a hidden selection active. Keep reporting
    # misses, but allow its run to return timings even when that happens.
    fixture = fixture.replace('assert_eq!(stuck, 0, "paste target lost focus");', "")
    (path / "src/background.rs").write_text(fixture, encoding="utf8")
    panel = path / "src/overlay.rs"
    code = panel.read_text(encoding="utf8").replace(
        "SetForegroundWindow(windows[0]);", "SetActiveWindow(windows[0]);"
    )
    panel.write_text(
        code + '\n#[cfg(test)]\n#[path="background.rs"]\npub(crate) mod background;\n',
        encoding="utf8",
    )
    capture = path / "src/capture.rs"
    signature = "pub fn grab(areas: &[Area]) -> Result<Vec<Frame>> {"
    code = capture.read_text(encoding="utf8")
    if code.count(signature) != 1:
        raise RuntimeError("Unexpected reference capture path")
    capture.write_text(
        code.replace(
            signature,
            signature
            + '\n    if crate::overlay::background::ACTIVE.get() { return Err("Desktop reads disabled."); }',
        ),
        encoding="utf8",
    )


def build(path):
    data = subprocess.check_output(
        [
            "cargo",
            "test",
            "--release",
            "--locked",
            "--offline",
            "--no-run",
            "--message-format=json",
        ],
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        cwd=path,
        env={**os.environ, "CARGO_TARGET_DIR": str(ROOT / "target")},
        text=True,
    )
    (binary,) = [
        item["executable"]
        for item in map(json.loads, data.splitlines())
        if item.get("executable")
    ]
    return binary


def run(binary):
    text = subprocess.check_output(
        [binary, "--ignored", "--exact", TEST, "--nocapture", "--test-threads=1"],
        text=True,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        timeout=90,
    )
    stats = re.search(
        r"focus misses (\d+)/104, initial 104, held 104, hidden (\d+), panels (\d+)",
        text,
    )
    if not stats:
        raise RuntimeError("The fixture did not acquire selection focus")
    times = json.loads(text.split("SETUP_NS ")[1].splitlines()[0])
    if len(times) != 100 or min(times) <= 0:
        raise RuntimeError("Incomplete timing series")
    return {
        "focus_misses": int(stats[1]),
        "hidden_active": int(stats[2]),
        "panels": int(stats[3]),
        "setup_ns": times,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--reference", choices=RELEASES, default="0.3.0")
    parser.add_argument(
        "--rounds",
        type=int,
        choices=range(1, 9),
        default=1,
        help="Number of four block comparisons, reversing the starting build each round",
    )
    args = parser.parse_args()
    (ROOT / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as name:
        path = Path(name)
        reference(path, args.reference)
        binaries = {"reference": build(path), "candidate": build(ROOT)}
        blocks = []
        a, b = "reference", "candidate"
        order = [
            label
            for n in range(args.rounds)
            for label in ((a, b, b, a) if n % 2 == 0 else (b, a, a, b))
        ]
        for label in order:
            result = run(binaries[label])
            print(label, statistics.median(result["setup_ns"]) / 1e6, "ms", flush=True)
            blocks.append({"build": label, **result})
        for label in binaries:
            ns = sorted(
                t
                for block in blocks
                if block["build"] == label
                for t in block["setup_ns"]
            )
            misses = sum(
                block["focus_misses"] for block in blocks if block["build"] == label
            )
            print(
                f"{label}: {len(ns)} samples, median {statistics.median(ns) / 1e6:.3f} ms, p95 {ns[len(ns) * 95 // 100 - 1] / 1e6:.3f} ms, {misses} focus misses"
            )
        if args.output:
            args.output.write_text(
                json.dumps(
                    {"reference_commit": RELEASES[args.reference], "blocks": blocks},
                    indent=2,
                )
                + "\n",
                encoding="utf8",
            )


if __name__ == "__main__":
    main()
