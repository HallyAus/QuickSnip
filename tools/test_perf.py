"""Synthetic tests. No Rust build, Windows session or GPU required."""

import io
import json
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import patch

if __package__:
    from . import perf
else:
    import perf


def logs():
    gpu = {
        "vendor": 4318,
        "device": 1234,
        "samples_ns": {name: [1_000_000] * 32 for name in perf.GPU_KEYS},
        "allocations": {"fresh": 64, "reuse": 0},
    }
    return {
        perf.FOCUS: "Checked 10 copy and preview paths on 3 isolated outputs",
        perf.GAPS: "",
        perf.WAKE: "",
        perf.SETUP: "focus misses 0/104, initial 104, held 104, hidden 0, panels 1\n"
        + "SETUP_NS "
        + json.dumps(list(range(100, 0, -1))),
        perf.GPU: "GPU_METRICS " + json.dumps(gpu),
    }


def report():
    result = perf.parse(logs())
    perf.compare(result)
    return result


class PerfTests(unittest.TestCase):
    def test_build_once_and_only_run_exact_tests(self):
        artifact = {
            "reason": "compiler-artifact",
            "target": {"name": "quicksnip", "kind": ["bin"]},
            "profile": {"test": True},
            "executable": "test-binary",
        }
        build = json.dumps(artifact)
        success = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 55 filtered out;"
        outputs = [
            f"test {name} ... {text}\nok\n{success}" for name, text in logs().items()
        ]
        with patch.object(perf, "run", side_effect=[build, *outputs]) as run:
            self.assertEqual(perf.parse(perf.fixtures())["checks"]["paths"], 10)
        commands = [c.args[0] for c in run.call_args_list]
        self.assertEqual(
            commands[0],
            [
                "cargo",
                "test",
                "--offline",
                "--locked",
                "--release",
                "--no-run",
                "--message-format=json",
            ],
        )
        names = (perf.FOCUS, perf.GAPS, perf.WAKE, perf.SETUP, perf.GPU)
        self.assertEqual(len(commands), 6)
        for name, cmd in zip(names, commands[1:]):
            expected = [
                "test-binary",
                "--exact",
                name,
                "--test-threads=1",
                "--nocapture",
            ]
            if name in (perf.SETUP, perf.GPU):
                expected.append("--ignored")
            self.assertEqual(cmd, expected)
        for i, name in enumerate(names):
            missing = success.replace("1 passed", "0 passed")
            with (
                self.subTest(missing=name),
                patch.object(perf, "run", side_effect=[build, *outputs[:i], missing]),
                self.assertRaises(ValueError),
            ):
                perf.fixtures()

    def test_median_and_nearest_rank_keep_raw_order(self):
        result = report()
        result["samples_ns"]["portrait"] = list(range(32, 0, -1))
        stats = perf.summarize(result)
        self.assertEqual(stats["setup"], {"median": 50.5, "p95": 95})
        self.assertEqual(stats["portrait"], {"median": 16.5, "p95": 31})
        self.assertEqual(result["samples_ns"]["portrait"][0], 32)

    def test_reject_missing_duplicate_or_failed_checks(self):
        for key, before, after in [
            (perf.FOCUS, "Checked 10", "Checked 0"),
            (perf.SETUP, "0/104", "1/104"),
            (perf.SETUP, "SETUP_NS ", "SETUP_NS []\nSETUP_NS "),
            (perf.SETUP, "100, 99,", "99,"),
            (perf.GPU, '"portrait"', '"other"'),
            (perf.GPU, '"previous_preview_4k"', '"other"'),
            (perf.GPU, '"previous_preview_800x500"', '"other"'),
            (perf.GPU, '"vendor": 4318', '"vendor": 0, "vendor": 4318'),
            (perf.GPU, '"reuse": 0', '"reuse": 1'),
            (perf.GPU, '"fresh": 64', '"fresh": 0'),
            (perf.GPU, "1000000, ", ""),
            (perf.GPU, "1000000", "true"),
            (perf.GPU, "1000000", "-1"),
        ]:
            with self.subTest(change=(before, after)):
                data = logs()
                data[key] = data[key].replace(before, after, 1)
                with self.assertRaises(ValueError):
                    perf.parse(data)

    def test_direct_gate_checks_only_median_with_both_allowances(self):
        for reuse_ns, failed in [(1_450_000, False), (1_450_001, True)]:
            data = report()
            data["samples_ns"]["reuse_4k"] = [reuse_ns] * 30 + [9_000_000] * 2
            data["stats_ns"] = perf.summarize(data)
            perf.compare(data)
            direct = data["comparisons"]["reuse vs fresh 4k"]
            self.assertEqual(direct["p95"]["change_pct"], 800)
            self.assertEqual(bool(data["failures"]), failed)

    def test_baseline_rejects_changes_to_gpu_coverage_and_raw_measurements(self):
        for key, field, value in [
            ("gpu", "device", 42),
            ("gpu", "vendor", 42),
            ("checks", "outputs", 4),
            ("samples_ns", "portrait", [2] * 32),
            ("samples_ns", "setup", []),
        ]:
            with self.subTest(field=field):
                baseline = report()
                baseline[key][field] = value
                with self.assertRaises(ValueError):
                    perf.compare(report(), baseline)

    def test_direct_preview_compares_each_size_to_its_own_previous_copy(self):
        data = report()
        for size, previous in [("800x500", 100_000), ("4k", 5_000_000)]:
            data["samples_ns"][f"previous_preview_{size}"] = [previous] * 32
            limit = previous * 120 // 100 + 250_000
            data["samples_ns"][f"preview_{size}"] = [limit] * 30 + [12_000_000] * 2
        data["stats_ns"] = perf.summarize(data)
        perf.compare(data)
        self.assertFalse(data["failures"])
        for size in ("800x500", "4k"):
            row = data["comparisons"][f"preview vs previous_preview {size}"]
            self.assertNotIn("limit_ns", row["p95"])
            data["samples_ns"][f"preview_{size}"] = [
                int(row["median"]["limit_ns"]) + 1
            ] * 32
        data["stats_ns"] = perf.summarize(data)
        perf.compare(data)
        self.assertCountEqual(
            data["failures"],
            [
                "preview vs previous_preview 800x500 median",
                "preview vs previous_preview 4k median",
            ],
        )

    def test_baseline_gates_preview_median_and_portrait_tail(self):
        current = report()
        current["samples_ns"]["preview_4k"] = [1_500_001] * 32
        current["samples_ns"]["previous_preview_4k"] = [1_500_001] * 32
        current["samples_ns"]["previous_preview_800x500"][-2:] = [2_500_001] * 2
        current["samples_ns"]["portrait"][-2:] = [2_500_001] * 2
        current["stats_ns"] = perf.summarize(current)
        perf.compare(current, report())
        self.assertCountEqual(
            current["failures"],
            [
                "preview_4k vs baseline median",
                "previous_preview_4k vs baseline median",
                "previous_preview_800x500 vs baseline p95",
                "portrait vs baseline p95",
            ],
        )

    def test_failed_run_writes_output_but_never_records_baseline(self):
        data = logs()
        gpu = json.loads(data[perf.GPU].split(" ", 1)[1])
        gpu["samples_ns"]["reuse_4k"] = [10_000_000] * 32
        data[perf.GPU] = "GPU_METRICS " + json.dumps(gpu)
        with (
            patch.object(perf, "fixtures", return_value=data),
            patch.object(perf.Path, "write_text", autospec=True) as write,
            redirect_stdout(io.StringIO()),
            redirect_stderr(io.StringIO()),
        ):
            code = perf.main(
                ["--output", "run.json", "--record-baseline", "baseline.json"]
            )
        self.assertEqual(code, 1)
        write.assert_called_once()
        path, text = write.call_args.args
        self.assertEqual(path.name, "run.json")
        self.assertEqual(json.loads(text)["failures"], ["reuse vs fresh 4k median"])

    def test_record_and_compare_a_passing_baseline(self):
        with (
            patch.object(perf, "fixtures", return_value=logs()),
            patch.object(perf.Path, "write_text") as write,
            redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(perf.main(["--record-baseline", "base.json"]), 0)
            saved = write.call_args.args[0]
            with patch.object(perf.Path, "read_text", return_value=saved):
                self.assertEqual(
                    perf.main(["--baseline", "base.json", "--output", "run.json"]), 0
                )
        comparisons = json.loads(write.call_args.args[0])["comparisons"]
        self.assertEqual(len(comparisons), 14)
        self.assertEqual(comparisons["setup vs baseline"]["median"]["change_pct"], 0)

    def test_baseline_cannot_alias_output(self):
        with patch.object(perf, "fixtures") as fixtures, redirect_stderr(io.StringIO()):
            for flag in ("--baseline", "--record-baseline"):
                self.assertEqual(
                    perf.main([flag, "base.json", "--output", "./base.json"]), 2
                )
            fixtures.assert_not_called()


if __name__ == "__main__":
    unittest.main()
