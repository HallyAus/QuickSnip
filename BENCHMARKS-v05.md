# QuickSnip 0.5.0 performance

These tests ran on Windows 11 with three displays and an NVIDIA GeForce RTX 3060. The GPU test used an offscreen Direct3D 11 texture filled with generated pixels. The selection tests ran on private Windows desktops with a simulated clipboard. The results cover individual parts of a snip. They do not measure physical keypresses, the first visible frame, real desktop acquisition, Windows clipboard publication or paste latency.

## GPU readback and preview

All times are milliseconds. Lower is faster. The p95 column shows the 95th percentile. Each pair uses the same GPU, source image and build, alternating the order of the two methods. The table uses the [final regression report](benchmarks/v05/check.json).

| Stage and pixels | Reference median | New median | Change | Reference p95 | New p95 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Readback and bitmap, 800 × 500 | 0.506 | 0.474 | -6.3% | 0.761 | 0.670 |
| Readback and bitmap, 3840 × 2160 | 7.851 | 7.881 | +0.4% | 9.135 | 9.285 |
| Preview, 800 × 500 | 0.390 | 0.332 | -14.9% | 0.529 | 0.507 |
| Preview, 3840 × 2160 | 7.953 | 6.057 | -23.8% | 10.080 | 7.648 |

**Readback and bitmap.** The reference allocates a staging texture per read. The new path reuses a suitable texture on the same device after warmup. Timing includes the selected region copy, mapping, preparation of the Windows bitmap in private memory and unmapping. It excludes disposal of the bitmap and resource after the timed call. The 64 measured reads required 64 new staging textures in the reference path and zero in the warm path. A first capture, a bigger region, an expired texture or a device change can still require an allocation.

**Preview.** The 0.4.0 method copies all rows, then applies opacity. The new method does both in one pass. The timer covers just the pixel conversion after mapping. This work starts after the capture worker sends the bitmap to the controller. The app also signals the controller when the preview becomes available. The suite tests this wakeup with the retry timer disabled. Neither rendering nor time saved by that notification is part of the preview numbers.

**Rotation.** A 1280 × 720 image rotated to 720 × 1280 took 2.531 ms at the median and 3.101 ms at p95, including readback, rotation and bitmap delivery to a local channel. The suite checks all four orientations with narrow crops of varying widths. It checks the selected pixels, opacity, padding, allocation growth and expiry after a partial overwrite. Decoding and correctness checks run outside the timers.

## Instant shortcut

The [comparison](benchmarks/v05/selection.json) builds the original [0.4.0 commit](https://github.com/HallyAus/QuickSnip/commit/455a3c99ed17ad766c90cc0f7e5b3777128fa4bc) and this checkout. Each trial starts at `begin_mode` and ends when selection setup returns. A live selection window must be visible and active on the private desktop. The fixture checks focus again after cancellation.

| Warm setup | 0.4.0 | 0.5.0 |
| --- | ---: | ---: |
| Timed trials | 800 | 800 |
| Median | 1.113 ms | 1.214 ms |
| 95th percentile | 2.170 ms | 2.338 ms |
| Focus misses including warmup | 0 of 832 | 0 of 832 |

Median setup took 0.101 ms longer in this run. The release keeps the 0.4.0 selection setup code. Its GPU changes start later, when taking the snip. The comparison ran four rounds of four blocks, alternating which build ran first. Each block includes four warmup trials followed by 100 measured trials. The focus check counts all 832 trials per build. Timing can vary with system load even when the code in the timed section is identical.

During development an [initial comparison](benchmarks/v05/selection-before.json) led to an experiment that cached the cursor and skipped a cursor position lookup. A [short check](benchmarks/v05/selection-short.json) and a [longer comparison](benchmarks/v05/selection-experiment.json) failed to show a benefit. In the longer run the median changed from 0.918 ms to 1.079 ms. That experiment was removed before release.

## Run it locally

Use the [build prerequisites](README.md#build-and-test), Python 3.10 or newer and a Windows session with a hardware D3D11 device. Cache Cargo dependencies before running the offline suite. The last command also requires a Git checkout with the 0.4.0 commit.

```powershell
python tools/perf.py
python tools/perf.py --record-baseline target/baseline.json
python tools/perf.py --baseline target/baseline.json --output target/check.json
python -m unittest tools.test_perf
python tools/compare_background.py --reference 0.4.0 --rounds 4
```

[The runner](tools/perf.py) builds the locked release test binary once and runs five exact test names. It checks selection, focus, preview delivery and cancellation, gaps between displays and GPU output. On this layout it checked ten simulated copy and preview workflows. It does not launch the app, switch desktops, capture the display or publish to the clipboard. Manual desktop tests are outside the suite.

Each GPU series includes four warmups followed by 32 measured samples. Selection setup in the regression suite uses 100 timed trials after four warmups. The report stores raw nanoseconds, medians and nearest rank p95. The suite checks all samples and requires zero focus misses. It rejects a missing test, malformed measurements, unexpected allocations and a baseline from a different GPU model or different display coverage.

* The direct comparisons fail when the new median exceeds the reference median by more than 20% plus 0.25 ms.
* A saved baseline adds checks for all ten series. The median allowance is 25% plus 0.25 ms. The p95 allowance is 50% plus 1 ms. These allowances account for timing variation. A passing result can still include slower samples.
* Exit code 0 means the checks passed, 1 means a timing limit was exceeded and 2 indicates a failed fixture, invalid input or execution error. An optional output file records timing regressions without replacing the baseline.

The [development baseline](benchmarks/v05/baseline.json) and [initial check](benchmarks/v05/check-before.json) preceded the cursor experiment. Two more development reports cover its [short](benchmarks/v05/check-short.json) and [extended](benchmarks/v05/check-experiment.json) tests. The final build was compared with the original baseline. Record a new local baseline for your machine. The [Snipping Tool comparison](COMPARISON.md) covers an older release and uses different measurements.
