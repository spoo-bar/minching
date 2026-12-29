# Minchu verification map

This folder is the maintained source for verifying what a user can do in Minchu. Read the index, then use the file of the feature as the recipe.

## Baseline preconditions

- `cargo build --locked --bin minchu` succeeded, and `control-minchu` is set up as in [SKILL.md](../SKILL.md).
- Each recipe starts with its own `launch` and works in its own disposable folder.
- `control-minchu doctor` has no `FAIL` line.
- The notes are `Shopping.md` (open, caret at the end), `Plan.md`, `Bread.md`, `Flour.md`, `2020-01-05.md` and `2020-01-01.md`, from the newest to the oldest. Their text is in `$seed` in `control-minchu.ps1`.
- Never drive a Minchu that this run did not start.

## Driving conventions

- Every command is literal. `replay.ps1` runs them in the order of the file, so a command in backticks under `Driving it` must work as it stands.
- Within a file each step continues from the one before. To start in the middle, run the steps above it first.
- Find a note with its shortcut, not by a position on the screen. Only checkboxes and Ctrl+click need `click`.
- After you open a note from search or a link, the caret is at its start. Press `ctrl+end` before you type.

## Proof and skip reporting

- Look at the pictures. A replay without a failure does not prove what is drawn.
- For a change to a note, show the file as well as the window.
- Name the feature ID and the entry point with each proof.
- Report a path you could not reach with the command and the reason. Do not report it as verified by another path.

## Feature entry contract

Each file has an H1, one paragraph about what the user sees, and exactly these H2 sections: `Sub-features`, `How to get to it (user POV)`, `Driving it with control-minchu` (starts with `Preconditions:`) and `Gotchas`. Keep implementation details out.

## Features

- [Write a note](./writing.md): autosave, undo, checkboxes, titles and file names, spelling, restart, first launch.
- [Search](./search.md): find, open, create and delete notes, and browse hashtags with Ctrl+K.
- [Links and hashtags](./links.md): follow, create, go back, and suggestions with Tab.
- [Daily notes](./daily-notes.md): today's note and moving between days.
- [Quick note](./quick-note.md): the small window from any app, and Minchu beside the clock.
- [Files and windows](./files.md): files from elsewhere, several windows, and changes by other programs.

Not mapped yet: the tray menu, choosing the notes folder, the window buttons and snap layouts, light and dark theme, the taskbar jump list, and two programs changing a note at the same time. `tests/app/main.rs` covers all of them except the tray menu and the folder.
