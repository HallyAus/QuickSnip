# QuickSnip 0.4.0 capture timings

**Median selection setup fell from 5.67 ms to 2.35 ms** on a Windows 11 PC with three displays. That is a 59% reduction in this part of the instant capture path. The test uses a private Windows desktop. Physical keyboard input, monitor scanout, time to visible dimming, the drag itself and pasting are outside this measurement.

| Warm selection setup | 0.3.0 | 0.4.0 |
| --- | ---: | ---: |
| Samples | 200 | 200 |
| Selection windows | 3 | 1 |
| Median | 5.668 ms | 2.350 ms |
| 95th percentile | 9.299 ms | 4.887 ms |
| Active window left on a hidden selector after cancel, including warmup | 208 of 208 | 0 of 208 |

The new path reuses one compositor target across compatible displays. It retains the separate monitor bounds for capture and snapping. The shortcut skips the floating toolbar. The clipboard receives the completed image first. The preview uses pixels owned by QuickSnip and does not reopen the clipboard.

## Reproduce the background comparison

Use the [build instructions](README.md#build-and-test) on Windows with a Git checkout containing the original 0.3.0 release and the pinned dependencies available locally. Run the following in PowerShell.

```powershell
python tools/compare_background.py --output background.json
```

The [harness](tools/compare_background.py) builds the [reference commit](https://github.com/HallyAus/QuickSnip/commit/4326c45bad94daebe90ac1ddc3602965ce337b24) and current code with the same Rust release profile. Each test thread creates and verifies its own named desktop. The desktop never becomes the interactive desktop. The fixture uses the active window on the test thread in place of the global foreground window for both builds. It disables desktop reads and exercises only the live selector.

The clock starts at entry to `begin_mode` and stops when setup returns. All selection windows must be visible on that private desktop and the test must observe an active selection window. The fixture cancels, checks that its original target window is active, then starts another trial. It keeps all focus outcomes, including four warmup trials in each block. Timing statistics exclude only those predetermined warmups.

| Block order | Version | Measured trials | Median |
| --- | --- | ---: | ---: |
| 1 | 0.3.0 | 100 | 4.131 ms |
| 2 | 0.4.0 | 100 | 2.224 ms |
| 3 | 0.4.0 | 100 | 2.480 ms |
| 4 | 0.3.0 | 100 | 6.636 ms |

[Raw measurements in nanoseconds](benchmarks/v04/background.json) include all 400 timed trials. The 95th percentile is the 190th item in each sorted set of 200.

## Capture correctness

The separate `background_capture_and_paste_focus` test exercises the shortcut message and the New snip button through native windows. On the test PC it checked ten drags, including both directions, all three monitors and both adjoining display boundaries. Each check compares every generated pixel in a bitmap in memory, preview and Recent snips. It checks focus after copying, repeated launches, stale cancellation, Escape and delayed mouse input. No physical keypress, real desktop image, GPU readback or system clipboard is required for this test.

## Earlier development runs

The other [0.4 development logs](benchmarks/v04/) are from earlier builds, before the single window and focus fixes. They measured visible desktop dimming with a different clock. Even the files named `final-04-a.json` and `final-04-b.json` refer to a superseded build. Their median times to first dim were 173.42 and 82.94 ms against 19.28 and 19.78 ms in the corresponding 0.3 runs. These results motivated the changes. Visible dimming has not been timed again on the released build.

The [Microsoft Snipping Tool comparison](COMPARISON.md) used QuickSnip 0.3.0. The private desktop setup numbers cannot be used for a new comparison with Microsoft's app.
