# Links and hashtags

`[[Shopping]]` links to the note with that title, and `#baking` to the other notes with that hashtag. The user follows both, goes back, and gets the rest of a name suggested while typing.

## Sub-features

- `link-look` shows a dotted line under a link without a note.
- `link-follow` opens the note of a link.
- `link-back` returns to the previous note.
- `link-create` creates the note of a link that has none.
- `tag-follow` lists the notes with a hashtag.
- `suggest` completes a hashtag or link.

## How to get to it (user POV)

- Ctrl+click a link or hashtag.
- Press Ctrl+Enter with the caret in it.
- Press Alt+Left to go back.
- Type `[[` or `#` and some letters. Tab accepts, Down shows the next match, Escape hides it.

## Driving it with control-minchu

Preconditions:

- `Plan.md` links to `shopping`, which exists, and to `Soup: hot`, which does not.

- **Open the plan.** Run `control-minchu launch -Name links`, `control-minchu doctor`, `control-minchu keys ctrl+k`, `control-minchu type plan` and `control-minchu keys enter`. `shopping` has a solid line and `Soup: hot` a dotted one: `control-minchu shot links`.
- **Ctrl+click.** Run `control-minchu click 70 67 -Control`. `Shopping` opens: `control-minchu shot followed`. Run `control-minchu keys ctrl+end`, `control-minchu type '!'` and `control-minchu expect-file Shopping.md '# Shopping\n- [ ] milk\n[ ] eggs!'`.
- **Back.** Run `control-minchu keys alt+left`. `Plan` is open again: `control-minchu shot back`.
- **Create from a link.** Put the caret in the last link and follow it. Run `control-minchu keys ctrl+end ctrl+enter`, `control-minchu type leek` and `control-minchu expect-file 'Soup hot.md' '# Soup: hot\nleek'`. Run `control-minchu keys alt+left`. The dotted line is solid now: `control-minchu shot link-exists`.
- **Follow a hashtag.** Run `control-minchu keys ctrl+k`, `control-minchu type bread`, `control-minchu keys enter` and `control-minchu keys ctrl+end ctrl+enter`. The search lists `Bread` and `Flour` for `#baking`: `control-minchu shot tagged`. Run `control-minchu keys down enter`. `Flour` opens.
- **Complete a link.** Run `control-minchu keys ctrl+end` and `control-minchu type ' [[sho'`. The rest is shown dimmed and the bottom of the window explains the keys: `control-minchu shot suggestion`. Run `control-minchu keys tab` and `control-minchu expect-file Flour.md '# Flour\n#baking #balcony [[Shopping]]'`.
- **Complete a hashtag.** Run `control-minchu type ' #b'`, then take the next match: `control-minchu keys down` and `control-minchu shot next-suggestion`. Run `control-minchu keys tab` and `control-minchu expect-file Flour.md -Match '\[\[Shopping\]\] #(baking|balcony)$'`.

## Gotchas

- The hashtag list includes the open note, so the first row may be the note you came from.
- Case does not matter in links and hashtags. A suggestion uses the case of the note's title.
- Ctrl+Enter outside a link or hashtag follows nothing. The caret counts as inside at both ends.
- The place for the Ctrl+click is for the second line below a title. It changes with the text before the link.
