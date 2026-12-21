# QuickSnip

**Press Ctrl+Shift+F9, drag a rectangle and paste.** QuickSnip is a native Rust screenshot app for Windows 11 x64. Use the shortcut from any app, or open QuickSnip to choose a capture mode, review recent images and change settings.

[Download QuickSnip for Windows](https://github.com/HallyAus/QuickSnip/releases/latest/download/QuickSnip-Windows.zip) Â· [GPU and selection timings](BENCHMARKS-v05.md) Â· [Snipping Tool comparison for 0.3](COMPARISON.md) Â· [Release notes and checksums](https://github.com/HallyAus/QuickSnip/releases)

<img src="assets/home.png" width="718" alt="QuickSnip with New snip, Freeze, Text, Scroll, Settings and recent captures">

## Start in seconds

1. Extract the ZIP and run **QuickSnip.exe**. This release is unsigned.
2. Select **New snip** or press **Ctrl+N**. Choose a tool at the top of the screen and drag. The toolbar hides as soon as you begin selecting.
3. In **Copy** mode, release to copy the image. Paste straight away with **Ctrl+V**. The preview lets you **Edit**, **Pin** or **Save** a PNG without taking keyboard focus.

<img src="assets/toolbar.png" width="590" alt="Floating capture toolbar with Copy, Edit, Pin, Text and Scroll">

QuickSnip 0.5.0 reuses a Direct3D texture for consecutive snips and prepares the preview in one pass on standard landscape displays. [See the measurements and limits](BENCHMARKS-v05.md).

Closing the window leaves QuickSnip in the notification area. Click the teal crop icon to reopen it. Right click for capture commands or **Exit**. **Ctrl+Shift+F9** goes directly to selection, skipping the window and toolbar.

| Action | Shortcut or command |
| --- | --- |
| Open the main window | Start â†’ Snip with QuickSnip, tray icon or `QuickSnip.exe` |
| Select an area immediately | Ctrl+Shift+F9 or `--instant` |
| Start with the floating toolbar | New snip, Ctrl+N in QuickSnip or `--snip` |
| Freeze all displays before selecting | Ctrl+Shift+F10 or `--freeze` |
| Copy text from a rectangle | Ctrl+Shift+F8 or `--text` |
| Pin the selection above other windows | `--pin` |
| Mark up a selection | `--edit` |
| Capture a scrolling region | `--scroll` |
| Cancel a selection | Esc or right click |
| Start quietly or exit | `--tray` or `--quit` |

While the screen is dimmed, press **P** for pin, **E** for edit, **T** for text, **S** for scrolling or **C** for a normal copy. If another app owns a shortcut, use the main window or tray menu.

## Windows integration

For a portable copy, keep the executable wherever you like. To install for the current Windows account, run the following from the extracted folder in PowerShell.

```powershell
.\Setup-QuickSnip.ps1 -StartAtLogin -OpenSettings
```

* Search **snip** in Start and choose **Snip with QuickSnip**. The installer copies the program to `%LOCALAPPDATA%\Programs\QuickSnip`.
* To make QuickSnip the default for basic screen clipping, choose **MS-SCREENCLIP â†’ QuickSnip â†’ Set default** in Windows Settings. Reopen that page from **Settings â†’ Default apps** in QuickSnip. Windows controls the choice and search ranking. The Print Screen preference is under **Settings â†’ Accessibility â†’ Keyboard**.
* Omit `-StartAtLogin` to leave startup unchanged. Toggle **Start with Windows** from the tray at any time. If you enable this on a portable copy, keep its path stable.
* Keep Microsoft Snipping Tool installed. QuickSnip asks Windows to forward advanced requests such as recording to the Microsoft package. Some callers need [package identity or callback support](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-snipping-tool). Use Microsoft's app directly for those workflows.
* To update, save any work you want to keep, exit from the tray, run Setup from the new ZIP and open the Start shortcut. To uninstall, first switch **MS-SCREENCLIP** back to Snipping Tool, then run `.\Setup-QuickSnip.ps1 -Remove`. This removes the matching startup entry and clears preview, recent snip and history preferences. Saved PNGs stay on disk.

## Preview and settings

<img src="assets/preview.png" width="352" alt="QuickSnip preview with Edit, Pin and Save">

QuickSnip copies the image first. The preview then appears at the bottom right of the display under your pointer. Click the image to edit, choose **Pin** to keep it visible or **Save** to pick a PNG location. The preview closes after eight seconds. Hover to keep it open, or right click to dismiss it.

Open **Settings** in the main window to choose what happens after a capture.

| Setting | Default | What it does |
| --- | --- | --- |
| Show a preview | On | Shows the preview after an image capture, including Ctrl+Shift+F9. |
| Remember recent snips | On | Keeps up to six captures in memory, with a combined limit of 32 megapixels. Turning it off clears the list. |
| Save PNG history | Off | Saves the last ten copied images in a local folder. |
| Start with Windows | Off unless enabled during setup | Starts QuickSnip in the tray when you sign in. |

The **Recent snips** list clears when you choose **Clear recent** or exit QuickSnip. **Saved** shows the six newest images from PNG history. Click a thumbnail in either view to edit it. Right click to copy, pin or save a PNG.

## Pin and edit

Drag a pin to move it. Press **E** to edit or **P** to switch between the editor and pin. Pins are temporary.

| Action | Shortcut |
| --- | --- |
| Draw an arrow, highlight or blur | A, H or B, then drag |
| Undo or redo, including Reset | Ctrl+Z or Ctrl+Y |
| Zoom, pan or fit | Ctrl+wheel, Space+drag or 0 |
| Copy or save a PNG at original resolution | Ctrl+C or Ctrl+S |
| Cancel a gesture or close the window | Esc |

Blur can leave text readable. Keep sensitive content outside your selection before sharing.

## Text and scrolling

**Copy text.** Select text on screen and paste it where you need it. Recognition runs locally using installed Windows OCR languages. An empty result leaves the clipboard alone. If you copy something else while recognition runs, QuickSnip keeps the newer copy. The portable build passed an English test on our test PC. [Microsoft documents package identity requirements](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr), so availability can vary.

**Scrolling snip.** Select the scrolling content and leave room for a small toolbar outside the rectangle. Wait for the dimensions to appear. Scroll down in small overlapping steps. If QuickSnip loses its place, scroll back until it recognises the overlap. Select **Finish** to copy the long image or **Cancel** to discard it. Keep other windows clear. Animated content and repetitive layouts can confuse the matcher. The minimum region is 80 Ã— 80 pixels. Capture stops at 32 megapixels or three minutes.

## Privacy and history

QuickSnip has no account, telemetry or screenshot upload service. It never imports clipboard images from other apps. The preview uses QuickSnip’s own pixels, so it never has to reopen the clipboard. Clearing recent snips leaves the clipboard and saved files intact. Windows clipboard history and cloud sync follow your Windows settings.

With **Save PNG history** enabled, QuickSnip writes copied images in the background to `%LOCALAPPDATA%\QuickSnip\History`. Use **Saved â†’ Open folder** to review or delete the files. Turning history off stops future saves and keeps existing files. Text extraction and edits you haven't copied stay out of history. A busy encoder or disk error can cause a missed save. QuickSnip reports this through Windows notifications.

You can always save a PNG manually. Files saved elsewhere won't appear in **Saved**.

## Under the hood

On supported display layouts, one reusable selection window covers the entire desktop. QuickSnip keeps the individual display bounds for edge snapping and pixel reads. It falls back to separate windows for very large layouts. The resident app waits for requests. It does not poll the desktop while idle. Live mode draws with Windows Composition and reads the region on release, so moving content can change while you drag. Frozen mode captures all displays at the start and shows the selection size. It uses more time and memory. If composition is unavailable, the app falls back to frozen capture.

Direct3D desktop duplication handles supported displays. QuickSnip falls back to a GDI screen read when needed. The capture path uses physical pixels, including negative coordinates and rotated monitors. Gaps between screens can appear black. Secure desktops, protected media and calibrated HDR capture are outside the supported scope.

For live snips, the capture worker can reuse one temporary texture on the same device. Each read copies a fresh region and ignores any unused rows and padding. The texture can hold up to 8,847,360 pixels (33.75 MiB plus driver overhead). The worker releases it after five idle seconds. Smaller selections keep the original expiry so leftover pixels cannot extend their lifetime. Frozen captures use temporary allocations. The preview can wake the window as soon as the image is ready, after the worker sends the clipboard bitmap.

## Build and test

Install the pinned Rust toolchain, MSVC x64 build tools and Windows SDK. The build uses the checked in ICO and the SDK resource compiler. Set `RC` to its full path if detection fails.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo build --locked --release
```

The executable is `target\release\quicksnip.exe`. To test installation from source, copy it as `QuickSnip.exe` beside a copy of `tools\Setup-QuickSnip.ps1` in an empty folder.

## Background tests

Run the [performance suite](tools/perf.py) on Windows with Python 3.10 or newer, Direct3D 11 hardware and the Cargo dependencies already cached. It uses generated images, a private Windows desktop and a simulated clipboard. It never activates that desktop or sends keyboard or mouse input. Nothing runs at startup or on a schedule.

```powershell
python tools/perf.py --record-baseline target/baseline.json
python tools/perf.py --baseline target/baseline.json --output target/check.json
python -m unittest tools.test_perf
```

Record the baseline once, then use the second command after changes on the same PC. Running `python tools/perf.py` alone compares the two GPU paths and both preview methods within one run. A timing regression returns exit code 1. An invalid report or failed fixture returns 2. [Read the test boundaries, thresholds and raw results](BENCHMARKS-v05.md).

To compare warm selection setup with an earlier release, use a Git checkout containing that release. The default reference is [0.3.0](BENCHMARKS-v04.md).

```powershell
python tools/compare_background.py --reference 0.4.0 --rounds 4
```

## Optional tests on a dedicated display

**These commands visibly cover the screen.** Use a dedicated test PC with an unlocked desktop to check capture pixels, the preview and recent snips. The primary display must fit the test rectangle from (620, 640) to (1420, 1140).

```powershell
python tools/workflow.py --memory
python tools/workflow.py --memory --live-series
```

The first command checks live and frozen captures. The second checks eight consecutive live captures on the primary display. Both verify that the clipboard sequence stays unchanged. Leave the clipboard alone during the run.

Running without `--memory` uses the real clipboard for timing. Windows may keep test images in clipboard history or sync them. See the [capture timings and test notes](BENCHMARKS-v04.md) before running those tests.

The interface images above were drawn by the app’s native rendering code with example content.

[Third party notices](THIRD-PARTY-NOTICES.txt) cover the included dependencies. QuickSnip is an independent project.
