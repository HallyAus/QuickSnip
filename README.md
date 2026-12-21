# QuickSnip

**Drag a rectangle. Release. Paste.** QuickSnip is a small Rust screenshot utility for Windows 11 x64. Leave it in the notification area for fast captures across multiple displays. Pin a reference, mark up an image, copy text or stitch a long page when you need more than a rectangle.

[Download QuickSnip for Windows](https://github.com/HallyAus/QuickSnip/releases/latest/download/QuickSnip-Windows.zip) · [Compare with Microsoft Snipping Tool](COMPARISON.md) · [Release notes and checksums](https://github.com/HallyAus/QuickSnip/releases)

[![QuickSnip and Snipping Tool benchmark on Windows 11](assets/comparison.png)](COMPARISON.md)

## Start in seconds

1. Extract the ZIP. Run **QuickSnip.exe** to select a region immediately. The release is unsigned.
2. Drag with the left mouse button. Release to copy. Press **Ctrl+V** in the destination app.
3. Press **Ctrl+Shift+F9** for the next snip. Right click the teal crop icon in the notification area for all modes, preferences and Exit.

| Action | Shortcut or command |
| --- | --- |
| Capture live content | Ctrl+Shift+F9 or left click the tray icon |
| Freeze all displays before selecting | Ctrl+Shift+F10 or `--freeze` |
| Copy text from a rectangle | Ctrl+Shift+F8 or `--text` |
| Pin the selection above other windows | `--pin` |
| Mark up a selection | `--edit` |
| Capture a scrolling region | `--scroll` |
| Cancel a selection | Esc or right click |
| Start quietly or exit | `--tray` or `--quit` |

While the screen is dimmed, press **P** for pin, **E** for edit, **T** for text, **S** for scrolling or **C** for a normal copy. The tray menu shows which global shortcuts Windows made available. If another app owns a shortcut, you can still use every mode from the menu.

## Windows integration

For a portable copy, keep the executable wherever you like. To install for the current Windows account, run the following from the extracted folder in PowerShell.

```powershell
.\Setup-QuickSnip.ps1 -StartAtLogin -OpenSettings
```

* Search **snip** in Start and choose **Snip with QuickSnip**. The installer copies the program to `%LOCALAPPDATA%\Programs\QuickSnip`.
* To make QuickSnip the default for basic screen clipping, choose **MS-SCREENCLIP → QuickSnip → Set default** in Windows Settings. You can revisit this from the tray. Windows controls the choice and search ranking. The Print Screen preference is under **Settings → Accessibility → Keyboard**.
* Omit `-StartAtLogin` to leave startup unchanged. Toggle **Start with Windows** from the tray at any time. If you enable this on a portable copy, keep its path stable.
* Keep Microsoft Snipping Tool installed. QuickSnip asks Windows to forward advanced requests such as recording to the Microsoft package. Some callers need [package identity or callback support](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-snipping-tool). Use Microsoft's app directly for those workflows.
* To update, finish captures, close pins and rerun Setup from the new ZIP. To uninstall, first switch **MS-SCREENCLIP** back to Snipping Tool, then run `.\Setup-QuickSnip.ps1 -Remove`. The installer removes its matching startup entry and clears the history preference. Saved PNGs remain yours.

## Beyond a rectangle

**Pin and edit.** Drag a pin to move it. Press **E** to edit or **P** to switch between the editor and pin. Use **A** for arrows, **H** for highlights and **B** for blur, then drag over the image. **Ctrl+Z** undoes and **Ctrl+Y** redoes. Reset is undoable. **Ctrl+C** copies at the original resolution. Use Ctrl+wheel to zoom, Space+drag to pan and **0** to fit. Esc cancels a gesture or closes the window. Pins are temporary. Blur can leave text readable. Remove sensitive content before sharing.

**Copy text.** Select text on screen and paste it where you need it. Recognition runs locally using installed Windows OCR languages. An empty result leaves the clipboard alone. If you copy something else while recognition runs, QuickSnip keeps the newer copy. The portable build passed an English test on our test PC. [Microsoft documents package identity requirements](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr), so availability can vary.

**Scrolling snip.** Select the scrolling content and leave room for a small toolbar outside the rectangle. Wait for the dimensions to appear. Scroll down in small overlapping steps. If QuickSnip loses its place, scroll back until it recognises the overlap. Select **Finish** to copy the long image or **Cancel** to discard it. Keep other windows clear. Animated content and repetitive layouts can confuse the matcher. The minimum region is 80 × 80 pixels. Capture stops at 32 megapixels or three minutes.

**Local history.** Off by default. Enable **Save history** in the tray to keep up to ten recent copied images as PNGs in `%LOCALAPPDATA%\QuickSnip\History`. Use **Open history folder** to review or delete them. Text extraction and uncommitted edits do not enter history. Turning history off stops future saves and keeps existing files. A busy encoder or disk error can cause a missed save. QuickSnip reports this through Windows notifications.

## Under the hood

The resident app waits for requests. It does not poll the desktop while idle. Live mode draws with Windows Composition and reads the region on release, so moving content can change while you drag. Frozen mode captures all displays at the start and shows the selection size. It uses more time and memory. If composition is unavailable, the app falls back to frozen capture.

Direct3D desktop duplication handles supported displays. QuickSnip falls back to a GDI screen read when needed. The capture path uses physical pixels, including negative coordinates and rotated monitors. Gaps between screens can appear black. Secure desktops, protected media and calibrated HDR capture are outside the supported scope.

QuickSnip has no account, telemetry or screenshot upload service. Windows clipboard history and cloud sync still follow your Windows settings. During scrolling capture, anything that enters your selected rectangle may be included in the result.

## Build and test

Install the pinned Rust toolchain, MSVC x64 build tools and Windows SDK. The build uses the checked in ICO and the SDK resource compiler. Set `RC` to its full path if detection fails.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --release
cargo build --locked --release
```

The executable is `target\release\quicksnip.exe`. To test installation from source, copy it as `QuickSnip.exe` beside a copy of `tools\Setup-QuickSnip.ps1` in an empty folder. [See the comparison and reproduction steps](COMPARISON.md) before using desktop fixtures, which temporarily cover the displays and exercise the clipboard.

[Third party notices](THIRD-PARTY-NOTICES.txt) cover the included dependencies. QuickSnip is an independent project.
