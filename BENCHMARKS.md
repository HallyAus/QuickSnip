# QuickSnip 0.2.0 timing report

21 December 2026 · Windows 11 build 26300 · Rust 1.100.0 · x64 release build

[Open the interactive report](Timings.html) or [see the original comparison with Windows Snipping Tool](Timings-v01.html). The primary display was 3840 × 2160. The left display was 2560 × 1440 at (−2560, 117). The right display was 1440 × 2560 in portrait orientation.

## Clipboard and input

Each build completed two sets of 22 patterned captures and two sets of eight consecutive live captures. The selected rectangle was always 800 × 500 pixels. All 60 reported captures per build passed the pixel and clipboard checks. Test clipboard contents were restored and verified after each batch.

| Median in milliseconds | Snips per build | 0.1.0 | 0.2.0 |
| --- | ---: | ---: | ---: |
| Release to clipboard, all live snips | 38 | 39.30 | 12.69 |
| Release to clipboard, live in the mixed test | 22 | 21.21 | 12.69 |
| Release to clipboard, consecutive live snips | 16 | 54.76 | 29.22 |
| Release to clipboard, frozen | 22 | 1.29 | 1.31 |
| Release handler finished, live | 38 | 41.20 | 13.92 |
| Release handler finished, frozen | 22 | 77.49 | 40.61 |
| Processing 48 mouse moves, live | 38 | 0.354 | 0.122 |
| Processing 48 mouse moves, frozen | 22 | 1.484 | 0.008 |

Live copy time fell by about 68% at the median. The 90th percentile fell from 65.55 to 61.56 ms, and the maximum rose from 91.51 to 133.39 ms. Times varied considerably even on the same setup. In the consecutive tests the original ran first in one pair, then the updated build went first in the other. The new medians were 58.90 and 4.40 ms respectively. Separate batches experience different desktop load and presentation timing. Treat the medians as local observations.

The GPU supplied 18 of the 38 final live captures. These had a median of 5.38 ms. The 20 GDI captures had a median of 15.22 ms. The automatic choice depends on the display, selection and timing, so the two groups have different conditions. The GPU also supplied six individual display images across the 22 three display freezes. A missing or late frame, unsupported device or selection spanning displays can use the fallback.

The two live captures that crossed screens took 20.76 and 12.22 ms on 0.2.0, compared with 23.41 and 9.12 ms on 0.1.0. This small sample shows no clear improvement. An experimental build splitting abutting screens into separate reads was slower and sometimes stalled. The final version uses a single read for continuous selections and separate reads for gaps.

## Starting a selection

The resident tray applications received the same controller messages as their shortcuts. A separate process measured the window appearing at the test point and sampled a dimmed pixel on the primary display. These samples exclude keyboard dispatch and physical display scanout.

| Median in milliseconds | Requests per build | 0.1.0 | 0.2.0 |
| --- | ---: | ---: | ---: |
| Live selection window | 6 | 2.75 | 2.49 |
| Live screen dimmed | 6 | 13.35 | 13.43 |
| Frozen selection window | 3 | 149.15 | 135.67 |
| Frozen screen dimmed | 3 | 200.67 | 200.20 |

The visible start was essentially unchanged. The main gains were in copying live selections, processing repeated movements and finishing frozen selections. The resident process used about 44 MiB of working memory after the probes, compared with about 22 MiB previously. The graphics worker waits for requests and does not poll the desktop while idle.

The [original timing notes](BENCHMARKS-v01.md) cover launching QuickSnip 0.1.0 and Windows Snipping Tool 11.2610.26.0 from closed. The historical clipboard metric included cleanup and readback. The current comparison uses a fresh baseline for 0.1.0 and ends at clipboard publication. A Windows release to clipboard measurement is unavailable.

## Method and raw observations

* The release test binary invokes the app's own mouse handlers on a controlled desktop. A separate process draws colour bands with a different identifier for each display and frame. Cases cover reverse drags, display offsets, a selection across a boundary, portrait orientation, a change during the drag and movement immediately before release.
* Each bitmap must match all 400,000 expected pixels before clipboard ownership changes. The fixture reopens the clipboard and checks bitmap availability and ownership. The clipboard guard saves supported formats in memory, verifies the sequence before replacing content and checks restored bytes. Windows clipboard history can retain the test pattern.
* `ready_ms` runs from button release to closing the clipboard after writing CF_DIB. It includes the test pixel comparison. `handler_ms` includes synchronous cleanup. `readable_ms` also includes reopening the clipboard. These are software timings. No paste into another application was automated.
* `moves_ms` measures dispatch of 48 movement events. Frozen mode combines movement updates before repainting. The test separately confirms the expected frozen paint ran. The movement timer is not a frame rate. `begin_ms` measures the internal start handler only.
* [Raw results](benchmarks/v02/) include the original build at `db13fc4` with the revised test pattern, clipboard guard and timer added to its test harness. The mixed runs are `old-a`, `old-b`, `release-d` and `release-e`. The live runs use `old-series`, `new-series`, `new-repeat` and `old-repeat`. The 90th percentile uses the nearest rank method.
* [Development trials](benchmarks/v02/trials/) used an earlier display stitching implementation. The final medians exclude these trials. During development, some test runs stopped on a pixel mismatch, a blocked diagnostic pipe or a crash during concurrent GPU access. The final code drains diagnostics during testing and keeps all graphics device operations on one worker. The reported final runs had no failures.

## Repeat the tests

Use an unlocked test desktop. These tests temporarily cover all displays. The workflow tests temporarily use the real clipboard, so avoid copying other content during a run. The complete positional suite requires this monitor arrangement. Python 3.12 and the standard library are sufficient alongside the Rust toolchain.

```powershell
cargo test --release --locked
cargo build --release --locked
.\target\release\quicksnip.exe --tray
python tools/bench.py --engine rust --warm --probe --rounds 6
python tools/bench.py --engine rust --warm --probe --freeze --rounds 3
python tools/workflow.py
python tools/workflow.py --live-series
cargo test --release --locked bench_dib_prepare -- --ignored --nocapture
```

The synthetic bitmap test only measures memory preparation. In 31 measured samples per size the two source median was 0.42 ms at 800 × 500 and 6.71 ms at 3840 × 2160. Screen acquisition and clipboard publication are excluded.
