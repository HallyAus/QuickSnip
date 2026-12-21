# QuickSnip and Microsoft Snipping Tool

This comparison covers **QuickSnip 0.3.0**. See [0.4.0 capture timings](BENCHMARKS-v04.md) for the instant shortcut and updated test results. Version 0.4.0 adds a main window, a floating toolbar, recent images, previews and manual PNG export.

QuickSnip 0.3.0 is built for copying rectangles, keeping visual references on top and stitching a long page. Microsoft Snipping Tool is the more complete choice for recording, capturing entire windows, redacting text and saving files in different locations. They can coexist.

![Median time to dim the test point was 1,357 ms with QuickSnip and 5,373 ms with Snipping Tool](assets/comparison.png)

## The experiment

On this PC, **QuickSnip dimmed the screen first in five of six pairs**. Snipping Tool won pair five by 426 ms. Median time to the first dimmed pixel was **1.36 seconds for QuickSnip and 5.37 seconds for Snipping Tool**. With QuickSnip already in the tray, its median was **47.48 ms** over eight separate requests.

The launch routes differ. These numbers describe this PC and these requests. They do not establish a general speed multiplier, the latency of Windows keyboard shortcuts, or how much of the difference comes from using Rust.

| Paired launches from closed apps | QuickSnip | Microsoft Snipping Tool |
| --- | ---: | ---: |
| Selection window detected, median | 832 ms | 3,312 ms |
| First dimmed pixel, median | 1,357 ms | 5,373 ms |
| Fastest dim | 596 ms | 1,094 ms |
| Slowest dim | 1,865 ms | 7,361 ms |
| First to dim | 5 of 6 | 1 of 6 |

### All six trials

Both launchers ran separately on the same desktop. The order alternated. Values below are milliseconds. A window can exist before its contents are visible.

| Pair | Launched first | QuickSnip window | Microsoft window | QuickSnip dim | Microsoft dim |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | QuickSnip | 992.70 | 4116.93 | **1463.93** | 7330.52 |
| 2 | Microsoft | 336.29 | 4591.38 | **595.94** | 7361.16 |
| 3 | QuickSnip | 313.72 | 3543.80 | **695.23** | 5272.16 |
| 4 | Microsoft | 1167.71 | 3046.10 | **1865.13** | 5474.66 |
| 5 | QuickSnip | 1016.08 | 1048.92 | 1520.68 | **1094.46** |
| 6 | Microsoft | 671.80 | 3080.95 | **1250.54** | 5102.45 |

### QuickSnip during everyday use

| QuickSnip only | Samples | Median | 90th percentile | Maximum |
| --- | ---: | ---: | ---: | ---: |
| Tray request to selection window | 8 | 11.59 ms | 100.23 ms | 100.23 ms |
| Tray request to dimmed pixel | 8 | 47.48 ms | 156.43 ms | 156.43 ms |
| Live release to clipboard publication | 38 | 5.38 ms | 123.89 ms | 209.15 ms |
| Live release to verified clipboard read | 38 | 9.38 ms | 190.31 ms | 313.90 ms |
| Frozen release to clipboard publication | 22 | 1.59 ms | 12.39 ms | 28.33 ms |
| Frozen release to verified clipboard read | 22 | 93.59 ms | 197.15 ms | 327.43 ms |

The tray test posts a request to the running controller. Live and frozen clipboard tests invoke the Rust mouse handlers inside a release test build. Publication means Windows accepted the image and the clipboard closed. The verified read happens after the handler finishes cleanup and the fixture reopens the clipboard to request the bitmap. Frozen mode does more work before the drag and during cleanup. No equivalent Microsoft clipboard test was run.

**Variability mattered.** During two runs of eight consecutive live captures, median time to the verified read was 177.25 ms and 8.88 ms respectively. Both runs are included above. The 90th percentile uses nearest rank. Use the ranges when planning around latency.

## Features

Microsoft features below come from its [Windows 11 Snipping Tool guide](https://support.microsoft.com/en-us/windows/apps/use-snipping-tool-to-capture-screenshots) and [Text Extractor announcement](https://blogs.windows.com/windows-insider/2025/04/15/text-extractor-in-snipping-tool-begins-rolling-out-to-windows-insiders/). Features can vary by Windows build, hardware and app version. “Not listed” means the cited guide does not describe an equivalent function.

| Task | QuickSnip 0.3.0 | Microsoft Snipping Tool |
| --- | --- | --- |
| Select a rectangle | Ctrl+Shift+F9 or tray click, then drag to copy | Win+Shift+S and rectangle mode |
| Capture other shapes | Manual rectangle only | Window, full screen and freeform modes |
| Capture moving content | Live on release or freeze displays before selection | Standard screen clipping and a delay timer |
| Work across displays | Tested on three displays, including a rotated one and a drag across a boundary | Standard desktop snips. Cross display pixel accuracy was not tested here |
| Paste immediately | Copies the rectangle on release | Copies screenshots to the clipboard |
| Keep a reference above other windows | Draggable pins with zoom, pan and return to edit | Dedicated screenshot pins not listed |
| Capture a long page | Manual downward scrolling, verified overlap and stitching up to 32 MP | Scrolling capture not listed |
| Extract text | Ctrl+Shift+F8, select and paste. Uses local Windows OCR where available | Local Text Actions and direct Text Extractor on supported versions |
| Annotate | Arrows, highlights, blur, undo, redo and reset | Pen, highlighter, shapes, emoji, crop and Quick markup on supported versions |
| Hide sensitive data | Visual blur only. It can leave information readable | Quick redact for recognised email addresses and phone numbers |
| Keep files | Optional ten image PNG history, off by default. No Save As dialog | Configurable autosave and manual file saving |
| Record video and export GIFs | No | Yes, including microphone options |
| Pick colours or adjust the selection automatically | No | Colour picker and Perfect screenshot where available |
| Share | Paste in another app | Built in sharing and optional visual search |
| Installation | Portable 695.5 KiB executable or per user setup. Unsigned | Microsoft app included with Windows 11 |
| Start and shortcuts | Search for **Snip with QuickSnip** after setup. Optional login launch | Search for **Snipping Tool**. Windows manages the system shortcuts |
| Default capture handler | Registers as an option for basic MS-SCREENCLIP requests. Windows asks you to choose | Supports the broader [Microsoft screen capture protocol](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-snipping-tool) |

QuickSnip does not upload captures. Windows clipboard sync, backups and apps you paste into have their own data handling. QuickSnip's OCR worked with English on the test system. [Microsoft documents a package identity requirement](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr), which may affect the portable build elsewhere.

## Methods and evidence

Tests ran on 21 December 2026 with Windows 11 build 26300, Snipping Tool 11.2610.26.0 and a Rust 1.100.0 x64 release build of QuickSnip 0.3.0. The desktop had a 3840 × 2160 primary display, a 2560 × 1440 display on the left and a 1440 × 2560 portrait display on the right. The PC was in regular use with background activity. OS file caches and antivirus checks were left in place.

The launch probe draws the same blue pattern and checks point (620, 640). QuickSnip uses Windows shell activation of the executable. The Microsoft test uses `Launcher.launch_uri_async` with `ms-screenclip:` targeted at `Microsoft.ScreenSketch_8wekyb3d8bbwe`. PyWinRT imports and URI setup happen before timing. A matching process must own the window at that point. The probe samples the displayed pixel until it darkens. These are software observations, excluding monitor scanout, physical keyboard input, dragging and pasting. Each application was closed after its own trial.

[Raw measurements](benchmarks/v03/) include every `pair-*.json` result. The unpaired QuickSnip files `cold-rust-1.json`, `launch-rust-1.json` and `paired-rust-1.json` are setup probes. Their Microsoft counterparts opened a chooser, opened the editor or encountered a harness error. One initial QuickSnip launch also missed the original six second timeout. No timed pair was discarded from the final protocol. Earlier versions used different conditions and activation paths. See [0.1 timings](BENCHMARKS-v01.md) and [0.2 timings](BENCHMARKS.md).

The clipboard fixture compared every pixel of 60 completed 800 × 500 images with a generated pattern before publication. It checked both drag directions, monitor boundaries, changing content and a last moment change in the selection. Two preliminary runs stopped because the Windows app chooser and a pointer overlay obscured the fixture. The complete runs used the same coordinates and assertions once the obstructions were clear. The harness restored and verified the previous clipboard after each run. No screenshots or clipboard contents are stored in the measurements.

### Reproduce locally

Build [as described here](README.md#build-and-test). Use an unlocked test desktop and a disposable clipboard. Windows clipboard history or sync may keep test images even after restoration. Leave screenshot history off. Close existing capture apps before each fresh launch and cancel each overlay before the next sample. QuickSnip stays in the tray until you exit it. Repeat six times, reversing the order each time.

```powershell
python -m pip install winrt-runtime winrt-Windows.System winrt-Windows.Foundation
python tools/bench.py --engine rust --measure-only --launch-timeout 20
python tools/bench.py --engine windows --target-package --measure-only --launch-timeout 20
```

For the separate QuickSnip tests, run the release executable with `--tray` first. The fixture briefly covers the screens. The full set of display positions requires a compatible monitor layout.

```powershell
python tools/bench.py --engine rust --warm --probe --rounds 8
python tools/workflow.py
python tools/workflow.py --live-series
cargo test --locked --release -- --ignored --test-threads=1 hidden_editor_and_pin windows_engine_reads_two_lines_from_memory manual_scroll_window
```

The three opt in feature checks use a hidden editor window, two lines of synthetic English text and a temporary scrolling test window. The scrolling test verifies extension, rejection of lost overlap, recovery and cancellation. Separate tests validate the final stitched image. The chart can be rebuilt with Node, Sharp and `node tools/make-chart.cjs`.
