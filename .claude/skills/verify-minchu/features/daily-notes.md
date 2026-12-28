# Daily notes

Ctrl+D opens the note for today, with the date as its title. Its file, such as `2026-12-21.md`, appears only once the user types something. Alt+Up and Alt+Down go to the previous and the next day that has a note.

## Sub-features

- `day-open` opens today's note without creating a file.
- `day-save` creates the file with the first text.
- `day-move` moves between days that have a note.
- `day-task` opens today's note from the taskbar.

## How to get to it (user POV)

- Press Ctrl+D.
- Press Alt+Up or Alt+Down.
- Right-click the taskbar icon and choose today's note, which starts the exe with `--today`.

## Driving it with control-minchu

Preconditions:

- Only `2020-01-01.md` and `2020-01-05.md` are daily notes.

- **Open today.** Run `control-minchu launch -Name daily-notes`, `control-minchu doctor` and `control-minchu keys ctrl+d`. The title is the weekday and date, and there is no file yet: `control-minchu shot today` and `control-minchu expect-no-file '{today}.md'`.
- **Write.** Run `control-minchu type 'Jonas rang'` and `control-minchu expect-file '{today}.md' -Match '^# .+\nJonas rang$'`.
- **Previous days.** Run `control-minchu keys alt+up`, `control-minchu keys ctrl+end`, `control-minchu type '\nfive'` and `control-minchu expect-file 2020-01-05.md '# Second day\nfive'`. Run `control-minchu keys alt+up`, `control-minchu keys ctrl+end`, `control-minchu type '\none'` and `control-minchu expect-file 2020-01-01.md '# First day\none'`.
- **Next day.** Run `control-minchu keys alt+down`, `control-minchu keys ctrl+end`, `control-minchu type '!'` and `control-minchu expect-file 2020-01-05.md '# Second day\nfive!'`. Run `control-minchu shot second-day`.
- **From the taskbar.** Run `control-minchu open --today`. Today's note gets a window of its own: `control-minchu expect-windows 2`, `control-minchu keys ctrl+end`, `control-minchu type ' twice'`, `control-minchu expect-file '{today}.md' -Match '\nJonas rang twice$'` and `control-minchu shot today-window`.

## Gotchas

- The title follows the language and date format of Windows, so match its shape and not a text.
- Alt+Up in a note that is not a day does nothing. Press Ctrl+D first.
- Close to midnight the date can change between two commands. Run the recipe again.
- The jump list itself belongs to Windows and is not driven. `open --today` is the command that it runs.
