# Write a note

The window shows only the text of a note. What the user types is saved at once as a Markdown file, styled as they type, and there again at the next start.

## Sub-features

- `write-save` saves typed text without a save command.
- `write-check` ticks a checkbox with a click.
- `write-undo` takes back the last change.
- `write-title` names the file after its first heading and updates the links to it.
- `write-spell` marks a misspelled word and offers corrections.
- `write-restart` opens the same note again.
- `write-empty` creates no file for a note without text.

## How to get to it (user POV)

- Start Minchu and type.
- Click a checkbox.
- Press Ctrl+Z, and Ctrl+Y or Ctrl+Shift+Z to redo.
- Right-click a marked word, or press Shift+F10 in it.

## Driving it with control-minchu

Preconditions:

- English is one of the languages of Windows, for `write-spell`.

- **Start.** Run `control-minchu launch -Name writing` and `control-minchu doctor`. No line says `FAIL`.
- **Before.** Run `control-minchu shot before`. The title is large, `milk` and `eggs` have empty checkboxes, and nothing but text is visible.
- **Type.** Run `control-minchu type ' and butter'`. The file follows: `control-minchu expect-file Shopping.md '# Shopping\n- [ ] milk\n[ ] eggs and butter'`.
- **Tick a checkbox.** Click the box of the third line. Run `control-minchu click 9 103`. Then `control-minchu expect-file Shopping.md '# Shopping\n- [ ] milk\n[x] eggs and butter'`. The box is filled and the line is dimmed: `control-minchu shot ticked`.
- **Undo.** Run `control-minchu keys ctrl+z`. The tick is gone: `control-minchu expect-file Shopping.md '# Shopping\n- [ ] milk\n[ ] eggs and butter'`.
- **Change the title.** Run `control-minchu keys ctrl+home end`, then `control-minchu type ' list'`. The file keeps its name until the caret leaves the line: `control-minchu expect-file Shopping.md '# Shopping list\n- [ ] milk\n[ ] eggs and butter'`. Run `control-minchu keys down`.
- **Confirm the new name.** Run `control-minchu expect-file 'Shopping list.md' '# Shopping list\n- [ ] milk\n[ ] eggs and butter'` and `control-minchu expect-no-file Shopping.md`. The link in the other note changed too: `control-minchu expect-file Plan.md '# Plan\nBuy [[Shopping list]], then [[Soup: hot]]'`.
- **Misspell a word.** Run `control-minchu keys ctrl+end` and `control-minchu type '\nsome mispeled text'`. Run `control-minchu expect-trace misspelled mispeled`. A wavy line is under that word only: `control-minchu shot misspelled`.
- **Correct it.** Open the menu in the word and choose the first suggestion. Run `control-minchu keys ctrl+left left shift+f10 down enter`. Then `control-minchu expect-file 'Shopping list.md' '# Shopping list\n- [ ] milk\n[ ] eggs and butter\n[ ] some misspelled text'`.
- **Restart.** Run `control-minchu quit` and `control-minchu launch -Name writing -Keep`. The same note is open: `control-minchu type '!'` and `control-minchu expect-file 'Shopping list.md' '# Shopping list\n- [ ] milk\n[ ] eggs and butter\n[ ] some misspelled text!'`. Run `control-minchu shot after-restart`, then `control-minchu clean`.
- **First launch.** Run `control-minchu launch -Name writing-empty -Empty` and `control-minchu shot first-launch`. Press a key that adds no text and close the window: `control-minchu keys left alt+f4`, `control-minchu expect-windows 0` and `control-minchu expect-no-file Note.md`. Run `control-minchu clean`.

## Gotchas

- Enter in a list or checkbox line starts the next one, so `\n` after `[ ] eggs` gives `\n[ ] `. Enter again in an empty item ends the list.
- The word at the caret is not marked until the caret leaves it.
- Spelling uses every language in the settings of Windows. A word is marked only if it is wrong in all of them, so another language can hide `mispeled`.
- The position of the checkbox depends on the lines above it: a title takes 52, a list item 36, other text 30.
- Copy and paste use the clipboard of the user. This recipe leaves it alone.
