# Quick note

Ctrl+Alt+N opens a small window for a quick note over any app. Minchu keeps running beside the clock after its window closes, and can start there without a window.

## Sub-features

- `quick-close` keeps Minchu running after the window closes.
- `quick-write` saves a quick note and hides it with Escape.
- `quick-full` continues a quick note in the main window.
- `quick-task` opens a quick note from the taskbar.
- `quick-tray` starts Minchu without a window.

## How to get to it (user POV)

- Press Ctrl+Alt+N in any app.
- Right-click the taskbar icon and choose the quick note, which starts the exe with `--quick`.
- Start Windows, which starts Minchu with `--tray`.
- Start Minchu again to get its window back.

## Driving it with control-minchu

Preconditions:

- No other Minchu runs. It would answer Ctrl+Alt+N.

- **Close the window.** Run `control-minchu launch -Name quick-note`, `control-minchu doctor`, `control-minchu keys alt+f4` and `control-minchu expect-windows 0`. The process still runs: `control-minchu doctor`.
- **Write a quick note.** Run `control-minchu keys ctrl+alt+n -Global` and `control-minchu expect-windows 1`. Run `control-minchu type 'Ask Jonas: shelf\nand the drill'` and `control-minchu shot quick`. The window is small and has the text. Run `control-minchu keys escape`, `control-minchu expect-windows 0` and `control-minchu expect-file 'Ask Jonas shelf.md' 'Ask Jonas: shelf\nand the drill'`.
- **Continue in the main window.** Run `control-minchu keys ctrl+alt+n -Global`, `control-minchu expect-windows 1`, `control-minchu type Tea` and `control-minchu keys ctrl+o`. The quick note is gone and the main window has it: `control-minchu expect-windows 1`, `control-minchu type ' and cake'`, `control-minchu expect-file Tea.md 'Tea and cake'` and `control-minchu shot full-size`.
- **From the taskbar.** Run `control-minchu open --quick` and `control-minchu expect-windows 2`. Run `control-minchu keys escape` and `control-minchu expect-windows 1`. An empty quick note leaves no file: `control-minchu files`. Run `control-minchu clean`.
- **Start in the tray.** Run `control-minchu launch -Name quick-note-tray -Arguments '--tray'` and `control-minchu expect-windows 0`. Run `control-minchu keys ctrl+alt+n -Global`, `control-minchu expect-windows 1`, `control-minchu type two`, `control-minchu keys escape` and `control-minchu expect-file two.md two`.
- **Bring the window back.** Run `control-minchu open` and `control-minchu expect-windows 1`. Run `control-minchu shot from-tray`. The main window shows a note.

## Gotchas

- `keys` needs `-Global` while Minchu has no window, because there is nothing to bring to the front.
- If another app owns Ctrl+Alt+N, Minchu says so in its window and `expect-windows 1` times out. `doctor` finds only another Minchu.
- Right after Escape Minchu gives the focus back to the app that had it before.
- The menu of the icon beside the clock is not driven. Use `quit` or `clean` to quit.
