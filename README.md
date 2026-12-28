# Minchu

A notes app for Windows 11 that opens fast and shows only your text. Notes are plain Markdown files in `Documents\Notes`, saved as you type.

## Shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+K | Find or create a note (Ctrl+Enter creates) |
| Ctrl+D | Today's note |
| Alt+Up / Alt+Down | Previous / next day with a note |
| Alt+Left | Go back |
| Ctrl+Enter or Ctrl+click | Follow a `[[link]]` or `#hashtag` |
| Tab | Accept a suggested link or hashtag |
| Ctrl+Alt+N | Quick note from any app |

To delete the open note, press Ctrl+K and type `delete`. It goes to the Recycle Bin.

Closing the window keeps Minchu running beside the clock. Right-click its icon to quit or change settings.

## Build and test

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
cargo run --release
cargo test -- --test-threads=1
```

The tests press real keys, so leave the keyboard and mouse alone while they run.

## Measure the speed

Download the `minchu` artifact from the latest Performance run, quit Minchu, and run `.\minchu-perf.exe`. Add `--cold` after a restart for first-launch time, or `--notepad` (with Notepad closed) to compare with Notepad.
