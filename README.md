# Minching

A notes app for Windows 11 that opens fast and shows only your text. Notes are plain Markdown files, saved as you type.

Version 0.1 has one window with one note in `Documents\Notes`. The first heading is the note's title, and the file is named after it as soon as you leave that line. Links to the note, such as `[[Shopping]]`, change with it. It styles headings, bold text, lists and checkboxes (`- [ ]` or `[ ]` at the start of a line) as you type, and a click ticks a checkbox. It has no search, tags or links yet.

You can edit the note in another program while Minching has it open. Minching shows the change at once. If both changed the note at the same time, Minching keeps your text in the note and puts the other version beside it, for example in `Shopping (other version).md`.

## Build and test

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
cargo run --release
cargo test -- --test-threads=1
```

The tests press real keys, so leave the keyboard and mouse alone while they run.

## Measure the speed

1. Download the `minching` artifact from the latest Performance run and extract it.
2. Close Minching, then run `.\minching-perf.exe`. Leave the computer alone until it prints the results.
3. Restart Windows, then run `.\minching-perf.exe --cold` to measure the first launch after a restart.
