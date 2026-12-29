# Files and windows

Minchu opens any `.md` file, saves it where it is, and gives each file opened from File Explorer its own window. It shows a change by another program at once.

## Sub-features

- `file-elsewhere` edits a file outside the notes folder in place.
- `file-window` opens a second window, and only one for each note.
- `file-close` closes only that window.
- `file-changed` shows a change by another program, which can be undone.

## How to get to it (user POV)

- Double-click a `.md` file in File Explorer, or open it with Minchu.
- Choose a recent note from the taskbar icon.
- Save an open note in another program.

## Driving it with control-minchu

Preconditions:

- `Shopping.md` is open in the first window.

- **Open a file from elsewhere.** Run `control-minchu launch -Name files`, `control-minchu doctor`, `control-minchu write-file '..\elsewhere\Read me.md' '# Read me\nfirst'` and `control-minchu open '..\elsewhere\Read me.md'`. It has its own window: `control-minchu expect-windows 2` and `control-minchu shot second-window`.
- **Edit it.** Run `control-minchu keys ctrl+end`, `control-minchu type '!'` and `control-minchu expect-file '..\elsewhere\Read me.md' '# Read me\nfirst!'`. No copy is in the notes folder: `control-minchu expect-no-file 'Read me.md'`.
- **Open it again.** Run `control-minchu open '..\elsewhere\Read me.md'` and `control-minchu expect-windows 2`.
- **Close it.** Run `control-minchu keys alt+f4` and `control-minchu expect-windows 1`.
- **Change the open note elsewhere.** Run `control-minchu shot before-change`, `control-minchu write-file Shopping.md '# Shopping\n- [ ] tea'` and `control-minchu shot after-change`. The second picture has `tea` without any key pressed.
- **Keep writing.** Run `control-minchu keys ctrl+end`, `control-minchu type '!'` and `control-minchu expect-file Shopping.md '# Shopping\n- [ ] tea!'`. Only one side changed, so there is no copy: `control-minchu expect-no-file 'Shopping (other version).md'`.
- **Undo the change.** Run `control-minchu keys ctrl+z ctrl+z` and `control-minchu expect-file Shopping.md '# Shopping\n- [ ] milk\n[ ] eggs'`.

## Gotchas

- A file from elsewhere keeps its name when its title changes.
- `open` runs the exe with a path, as File Explorer does. The registration for `.md` files is not covered.
- A real conflict needs the other program to hold the file while the user types, which `write-file` does not do. Use `cargo test --test app changes_on_both_sides_are_both_kept`.
