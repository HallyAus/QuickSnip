# QuickSnip timing report

21 December 2026. Windows build 26300, Snipping Tool 11.2610.26.0, QuickSnip 0.1.0. The desktop had a 3840 × 2160 primary display, a 2560 × 1440 display to its left and a 1440 × 2560 portrait display to its right. The local build used Rust 1.100.0 for x64 Windows with release optimisation.

## Everyday use

Leave QuickSnip running in the tray. Two batches of seven requests on the delivered binary gave these results.

| Event from a resident capture request | Median | Observed range |
| --- | ---: | ---: |
| Selection window at the test point | 3.1 ms | 2.4 to 4.6 ms |
| First dimmed desktop pixel sampled | 16.3 ms | 13.8 to 26.9 ms |

The request was posted directly to the same controller used by the keyboard shortcut. This excludes the keyboard, shortcut dispatch and actual monitor scanout. An earlier five run tuning batch on the same code produced a 54 ms median for dimming. Desktop load matters.

## Comparison from a fresh process

The benchmark placed the same solid blue test pattern across all screens and sampled the same point on the primary display. The timer started before asking the Windows shell to launch QuickSnip.exe or the Windows capture URI `ms-screenclip:`. Both tools were closed at the start of each trial. These figures include Windows launch overhead and any local antivirus checks. They measure software observations, not physical key presses.

| Fresh process trial | QuickSnip window | Windows window | QuickSnip dim | Windows dim |
| --- | ---: | ---: | ---: | ---: |
| 1 | 172 ms | 762 ms | 215 ms | 803 ms |
| 2 | 670 ms | 3116 ms | 1079 ms | No sample |
| 3 | 1097 ms | 2636 ms | 1493 ms | 3933 ms |
| 4 | 528 ms | 698 ms | 920 ms | 733 ms |
| 5 | 160 ms | 669 ms | 345 ms | 713 ms |
| 6 | 153 ms | 2173 ms | 347 ms | 2895 ms |

QuickSnip's window appeared first in all six pairs. Median time to the window was 350 ms for QuickSnip and 1468 ms for Snipping Tool. Window presence is an earlier event than visible feedback. QuickSnip visibly dimmed first in four of five complete pairs. Comparing only those five pairs, median dimming took 347 ms and 803 ms. Including QuickSnip's unpaired measurement raised its median to 633 ms. The spread is too large for a guaranteed speed ratio.

The first three pairs followed one another closely. The next three allowed ten seconds between samples. Windows trial 2 returned an overlay window but no dimming sample within the observation window. Trials used a new test process each time. Only the newly launched Windows benchmark overlay process was stopped at the end of each trial. The benchmark did not change Windows settings.

With the editor already open, Windows created a separate capture process in three further trials. The shell request to dim took 800 to 3906 ms. A shell relaunch of the resident QuickSnip executable took 160 to 201 ms. These are different activation paths from the resident controller test above. The Windows key combination was not timed.

## Copying an 800 × 500 selection

Two runs of the Rust desktop fixture made 36 snips in total. Each snip checked all 400,000 pixels before writing the DIB, then opened the clipboard and requested the bitmap. Every image passed. The test calls the app's Rust mouse event handlers directly and includes cleanup before the clipboard read. It does not measure a paste inside a separate application.

| Mode | Primary display, 10 trials | All positions, 18 trials | Range across positions |
| --- | ---: | ---: | ---: |
| Live | 17.9 ms median | 18.2 ms median | 12 to 76 ms |
| Frozen | 61.5 ms median | 45.3 ms median | 34 to 107 ms |

Other positions included dragging backwards, crossing displays, negative coordinates and portrait orientation. The synthetic pattern tests tint contamination and dimensions. Unit tests with different pixel values also checked row order, stride, crop position and display offsets. The first clipboard restoration raised a sequence check after Windows added a synthetic format. The original PNG, DIB and flags were back, but that first run did not verify byte equality. The corrected check compared restored bytes after closing the clipboard and passed on the second run. The current clipboard was restored. Windows clipboard history may contain the test colour.

The Windows overlay did not expose a targetable selection surface to the desktop test interface. There is no Windows mouse release to clipboard result. Do not infer one from launch latency.

## Repeating the measurements

Use an unlocked test desktop with no sensitive content. Python 3.12 and the standard library are sufficient. The test surface covers the displays. Use Escape to dismiss a selection when prompted.

```powershell
.\target\release\quicksnip.exe --tray
python tools/bench.py --engine rust --warm --probe --rounds 7
python tools/bench.py --engine rust --warm --freeze --probe --rounds 3
python tools/bench.py --engine windows
```

For the shell comparison, start with both apps closed. Run `python tools/bench.py --engine rust` or `python tools/bench.py --engine windows`. Cancel the overlay with Escape and quit the app before the next fresh trial. For a manual clipboard comparison, run `python tools/bench.py --engine both --drag` and draw similar rectangles on the blue canvas. This optional manual mode replaces the clipboard, and Windows may save the screenshots. It uses polling and was not used to obtain the timings above.

The separate `python tools/workflow.py` test temporarily uses the real clipboard. It only proceeds with supported clipboard formats and requires this display geometry for all cases. Do not use the clipboard during this test. Its fixture only exists in test builds.

The [raw observations](benchmarks/) include the two resident runs, fresh process pairs, launches with the apps open and both clipboard workflows. No screenshot data is stored in these files.
