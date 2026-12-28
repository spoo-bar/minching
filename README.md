# Minching

A notes app for Windows 11 that opens fast and shows only your text. Notes are plain Markdown files, saved as you type.

Notes are in `Documents\Notes`. Press Ctrl+K to find a note by its title or text, or to create one with Ctrl+Enter. Type `#` there to browse your hashtags, such as `#baking`. In a note, Ctrl+Enter or a Ctrl+click follows a hashtag to the other notes that have it. `[[Shopping]]` is a link to the note with that title. Ctrl+Enter or a Ctrl+click follows it, and creates the note if it does not exist yet, which a dotted line shows. While you type a hashtag or link, Minching suggests the rest: Tab accepts it, and Down shows the next match. Alt+Left goes back to the previous note. Ctrl+D opens the note for today, which gets a file such as `2026-12-21.md` once you type something. Alt+Up and Alt+Down go to the previous and the next day that has a note. Ctrl+Alt+N opens a small window for a quick note from any app. Closing the main window leaves Minching running beside the clock. Right-click its icon there to quit, to choose other keys, or to stop it from starting with Windows. To delete the open note, type `delete` there and choose the row that offers it. The note goes to the Recycle Bin. The first heading is the note's title, and the file is named after it as soon as you leave that line. Links to the note, such as `[[Shopping]]`, change with it. It styles headings, bold text, lists and checkboxes (`- [ ]` or `[ ]` at the start of a line) as you type, and a click ticks a checkbox.

Misspelled words get a wavy line. Minching uses the spell checker of Windows with every language in your Windows settings, and marks a word only if it is wrong in all of them. Right-click the word, or press Shift+F10 in it, for suggestions or to add it to your dictionary. To turn this off, turn off **Highlight misspelled words** in the typing settings of Windows.

Right-click the taskbar icon for today's note, a quick note and the five notes that changed last.

Minching can open any `.md` file. In File Explorer, right-click one, choose **Open with**, **Choose another app**, then Minching and **Always**, and a double click opens it from then on. A file outside the notes folder is saved where it is, and keeps its name.

While Minching is open, a file that you open from File Explorer or the taskbar icon gets a new window. If the note is open already, its window comes to the front. Notes that you open from inside a window, for example with Ctrl+K, replace the one in it. Closing a new window closes only that note.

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
2. Quit Minching from its icon beside the clock, then run `.\minching-perf.exe`. Leave the computer alone until it prints the results.
3. Restart Windows, then run `.\minching-perf.exe --cold` to measure the first launch after a restart.
4. Close Notepad, then run `.\minching-perf.exe --notepad` to compare Minching with the Notepad on your computer: launch, key presses and memory. The Performance run on GitHub does the same, and shows the result in its summary.
