---
name: verify-minchu
description: Drive the real Minchu app (a Windows 11 Markdown notes window) with real keys and clicks, and capture proof - screenshots, the saved .md files and a log of steps. Use to verify a change to Minchu's window, search, links, daily notes, quick note, file handling or autosave, to reproduce a bug in the app, or to take a screenshot of it. Also works from Linux or a cloud session, through a Windows runner on GitHub.
---

# Verify Minchu

Minchu is a native Win32 app in Rust: one exe, no server, no accounts, no network. Its text is drawn with Direct2D, so there are no accessible controls to select. The handles are its **shortcuts**, its **files** and its **trace** (`--trace` prints what the app does). `control-minchu.ps1` drives all three, with the same technique as `tests/app/session.rs`.

It needs a Windows 11 or Windows Server desktop that is unlocked. On any other system the exe only prints `Minchu runs only on Windows.`, so go to [Without a Windows desktop](#without-a-windows-desktop).

The feature map in [features/README.md](features/README.md) has the recipes. Read the file of the feature you changed before you drive.

**One driver at a time.** Real keys go to whatever is in front, and Ctrl+Alt+N belongs to the first Minchu that starts, so two runs on one desktop break each other. If a person uses the computer, ask them before you start, and to leave the keyboard and mouse alone. Notes and settings are isolated: every launch gets `--state-dir` and `--notes-dir` in `target\verify-minchu\scratch`, and with `--state-dir` Minchu does not register itself for `.md` files or for the start of Windows.

## Launch

In PowerShell (5.1 or 7), from the root of the repository:

```powershell
cargo build --locked --bin minchu
Set-Alias control-minchu "$PWD\.claude\skills\verify-minchu\control-minchu.ps1"
control-minchu launch -Name my-change
```

If each of your commands runs in a new shell, or in Bash, set no alias and write `pwsh -NoProfile -File .claude/skills/verify-minchu/control-minchu.ps1 launch -Name my-change`. Without PowerShell 7, use `powershell -NoProfile -ExecutionPolicy Bypass -File ...`.

`launch` returns once Minchu printed `ready`, its window is in front, it has read the notes folder and it no longer draws. The notes folder then has six notes, written by the script (`$seed`), and `Shopping.md` is open with the caret at its end.

| Option | Effect |
| --- | --- |
| `-Name x` | Evidence goes to `target\verify-minchu\evidence\x`. An earlier `x` is replaced. |
| `-Empty` | No notes, as on a first launch. |
| `-Keep` | Keeps the notes and settings of the last run, to verify a restart. `quit` first, and give the same `-Name`. |
| `-Arguments '--tray'` | More options for the exe: `--tray`, `--quick` or `--today`. |
| `-Exe path` | Another build, such as `target\release\minchu.exe`. |

## Doctor

```powershell
control-minchu doctor
```

It only reads. It checks that our process runs, that the exe is newer than the sources, that it answers, that no other Minchu holds Ctrl+Alt+N, and that the desktop takes input. It also prints the theme and the size of the window. Any `FAIL` line makes it exit with 1. Run it after `launch`, and first whenever something looks off.

## Drive

| Command | What it does |
| --- | --- |
| `type 'milk\ntea'` | Types text. `\n` is Enter. |
| `keys ctrl+k down enter` | Presses shortcuts one after the other. A menu closes when the focus changes, so open it and choose in one call. |
| `keys ctrl+alt+n -Global` | Presses keys while Minchu has no window. |
| `click 9 103` | Clicks at a place relative to the top left of the text column, in units of 1/96 inch. `-Control`, `-Double`. `-FromWindow` counts from the window's corner. |
| `move 300 200` | Moves the mouse, which shows the buttons and the word count. |
| `open 'Plan.md'`, `open --today`, `open` | Starts the exe a second time, as File Explorer and the taskbar do. |
| `write-file 'Plan.md' 'text'` | Changes a note as another program would. |
| `expect-file 'Plan.md' 'text'` | Waits up to 10 s until the file has exactly this text. `-Match` takes a regular expression instead. `{today}` in a name is today's date. |
| `expect-no-file`, `expect-recycled` | A file is gone; the Recycle Bin has a note with this text. |
| `expect-windows 1` | Waits until this many windows show, and prints their titles. |
| `expect-trace misspelled 'mispeled'` | Waits until the latest trace line with this name has this value. |
| `files`, `trace`, `shot name` | Prints all notes; prints the trace; saves a picture of the front window. |

Each input brings Minchu to the front, refuses to type if another app takes the focus, and waits until Minchu has drawn. So never add a sleep.

Trace lines: `window N`, `quick N` (window handles), `ready`, `library N` (notes read), `mode light|dark`, `caret #RRGGBB`, `misspelled a|b`, `jump a|b` (taskbar list) and `frame ...` (one per drawing).

To run every command of a feature file as it is written, or of all of them:

```powershell
.\.claude\skills\verify-minchu\replay.ps1 search
.\.claude\skills\verify-minchu\replay.ps1
```

It cleans up after each feature, saves `failure.png` when a step fails, and exits with 1.

## Evidence

`target\verify-minchu\evidence\<name>` has `steps.log` (each action and check, with its result), the pictures, and after `clean` also the trace and a copy of the notes. Git ignores `target`, and `cargo clean` deletes it, so copy a proof that must last.

A proof has:

- **The real path.** Use the shortcut or click a person would use. A unit test, or a note edited on disk, does not prove a feature of the window.
- **The action and the result.** Take a `shot` before and after, not only of the last state.
- **The side effect.** What Minchu shows is not yet saved. Check the file with `expect-file`, and also that nothing else changed, with `files`.
- **Your eyes.** `replay.ps1` checks files and windows. Styling, suggestions, underlines and search rows are only in the pictures, so open them.
- **Every entry point** that the feature file lists, or a line that says which one you skipped and why.

Nothing is mocked. `--state-dir` only keeps the settings apart and leaves out the entries in the registry, the notice "Minchu is still running" and the menu item for the start of Windows. Those need the installed app: see `packaging\test.ps1`, which runs only in CI.

## Cleanup

```powershell
control-minchu clean
```

It asks Minchu to quit, and only if that fails kills the process that it started. It deletes `target\verify-minchu\scratch` and the notes that this run put in the Recycle Bin, and keeps the evidence. Run it after a failed run too. Never use `Stop-Process -Name minchu`: the user may have their own Minchu open with unsaved text.

## Without a Windows desktop

GitHub's `windows-latest` has a desktop that takes input. On your own branch, never on `main`:

1. `cp .claude/skills/verify-minchu/windows-runner.yml .github/workflows/verify-minchu.yml`. To run only some features, add their names after `replay.ps1`. To drive something that no file covers, add it to the feature map first.
2. Commit and push. The run is called **Verify Minchu**. The push starts the usual CI too.
3. Read the log of the job, download the artifact `verify-minchu` and look at the pictures. A cloud session may not reach the host that serves artifacts. The log has the pictures too: save it with `gh api repos/{owner}/{repo}/actions/jobs/{job_id}/logs > job.log`, then run `python3 .claude/skills/verify-minchu/pictures.py job.log <folder>`.
4. Delete `.github/workflows/verify-minchu.yml`, commit and push. The artifact stays on GitHub for its retention time.

Find a mistake sooner on Linux: `cargo check --all-targets --target x86_64-pc-windows-msvc` checks the Windows code, and `cargo test --lib` runs the tests of the parts that are not about Windows.

The runner is Windows Server, not Windows 11. Snap layouts, Mica, more than one monitor, other scales than 100 % and other languages than English stay unverified there.

## Existing tests

`cargo test --test app <name>` drives the same exe and also checks pixels. Use it for regressions, and this skill for a proof that someone can look at. Do not run both at the same time.
