# Search

Ctrl+K replaces the note on the screen with a search over all notes. From there the user opens, creates or deletes a note, or browses hashtags. Escape goes back.

## Sub-features

- `search-find` finds notes by title or text, titles first.
- `search-escape` returns to the same place in the note.
- `search-create` creates a note with the searched text as its title.
- `search-tag` lists hashtags, and the notes that have one.
- `search-delete` moves the open note to the Recycle Bin.

## How to get to it (user POV)

- Press Ctrl+K, then type.
- Type `#` in the search.
- Type `delete` in the search.
- Choose a row with Up, Down and Enter, or click it.

## Driving it with control-minchu

Preconditions:

- `Flour.md` has the word in its title and `Bread.md` only in its text.

- **Open search.** Run `control-minchu launch -Name search`, `control-minchu doctor` and `control-minchu keys ctrl+k`. All notes are listed, the newest first: `control-minchu shot recent`.
- **Find.** Run `control-minchu type flour`. `Flour` is the first row and is selected. `Bread` follows with the line that matches, and the last row offers no note named `flour`, because there is one: `control-minchu shot results`.
- **Open the second row.** Run `control-minchu keys down enter`. The note is open: `control-minchu keys ctrl+end`, `control-minchu type '!'` and `control-minchu expect-file Bread.md '# Bread\nRye flour #baking!'`.
- **Escape.** Run `control-minchu keys ctrl+k`, `control-minchu type volcano` and `control-minchu shot no-match`. The only row creates the note. Run `control-minchu keys escape` and `control-minchu type '?'`. The caret did not move: `control-minchu expect-file Bread.md '# Bread\nRye flour #baking!?'`. Run `control-minchu expect-no-file volcano.md`.
- **Create.** Run `control-minchu keys ctrl+k`, `control-minchu type 'Ideas: new'` and `control-minchu keys ctrl+enter`. The caret is below the title: `control-minchu type first` and `control-minchu expect-file 'Ideas new.md' '# Ideas: new\nfirst'`.
- **Browse hashtags.** Run `control-minchu keys ctrl+k` and `control-minchu type '#'`. The rows are the hashtags with their number of notes: `control-minchu shot hashtags`. Run `control-minchu type balcony` and `control-minchu keys enter`. `Flour` opens: `control-minchu keys ctrl+end`, `control-minchu type '!'` and `control-minchu expect-file Flour.md '# Flour\n#baking #balcony!'`.
- **Delete.** Run `control-minchu keys ctrl+k`, `control-minchu type delete` and `control-minchu shot delete`. The first row offers to delete `Flour`. Run `control-minchu keys enter`. Then `control-minchu expect-no-file Flour.md` and `control-minchu expect-recycled '# Flour\n#baking #balcony!'`. Another note is open: `control-minchu shot deleted`.
- **Nothing else changed.** Run `control-minchu files`. Only `Flour.md` is missing.

## Gotchas

- Ctrl+Enter opens a note if one has exactly this title, and creates it only if none does.
- The delete row needs at least three letters of `delete this note`. A note that matches these letters comes first, so look at the picture before you press Enter.
- `clean` takes the deleted note out of the Recycle Bin. Run `expect-recycled` before it.
- A colon and other characters that a file name cannot have are left out of the name, not of the title.
