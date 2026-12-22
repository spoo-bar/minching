# Minching

Minching is a notes app for Windows 11 that opens fast and shows only your text. Your notes are plain Markdown files. It needs no account.

## What 0.1 does

Version 0.1 exists to prove the riskiest part, a text editor built from scratch. It has:

- one window with one note
- typing, selection, copy and paste, and undo until you close the app
- autosave, with no save button
- dictation (Win+H), the emoji panel (Win+.) and input for languages such as Japanese
- light and dark mode, and a caret in your Windows accent colour

It has no search, tags, links or Markdown styling. Those come in 1.0.

**If another program changes the note while Minching has it open, Minching does not notice.** The last save wins, so your next edit in Minching overwrites the other program's change. Version 1.0 fixes this.

## Where your files are

- Your note is `Documents\Notes\Note.md`. You can choose another folder on the first launch, before you type anything.
- If `Note.md` exists but is not readable text, Minching leaves it alone and uses `Note 2.md`.
- The window position and the notes folder are in `%LOCALAPPDATA%\Minching\settings.ini`.

Minching saves 0.3 seconds after you start to type and keeps saving while you type. A crash loses at most one second of typing. Each save writes a complete new file and then swaps it in, so a crash leaves the old version or the new one, never half of each.

## Build and test

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools. `rust-toolchain.toml` sets the Rust version, and `rustup` installs it on the first `cargo` command.

```
cargo run --release
cargo test -- --test-threads=1
```

The app tests press real keys, so leave the keyboard and mouse alone while they run. They need one thread because they share the keyboard focus.

The modules outside `src/win` also build and pass their tests on Linux.

## What CI checks

`.github/workflows/ci.yml` runs three jobs on Windows for every push:

- **lint** checks the formatting and runs Clippy.
- **test** runs all tests. One of them kills the save code while it types and checks the note afterwards. The app tests save screenshots, which you can download as `screenshots` from the run's page.
- **perf** measures launch and typing speed and compares them with the last release. Before the first release it compares with the `main` commit that the branch started from, or with the previous commit if that one has no app. A build that is more than 10% slower fails, unless the difference could be noise. The results are on the run's summary page.

## Measure the 0.1 gate on your laptop

Release 0.1 is done when P1 to P4 are measured on your laptop and none of them is over one second.

1. On GitHub, open the latest CI run and download the `minching` artifact.
2. Extract `minching.exe` and `minching-perf.exe` into one folder. Neither file is signed, so Windows may ask you to confirm before it runs them.
3. Close Minching if it is open.
4. In a terminal in that folder, run `.\minching-perf.exe`. It opens Minching about 20 times and types into it for about a minute. Do not use the computer until it prints the table.
5. Restart Windows. Use **Restart**, because **Shut down** keeps parts of Windows loaded.
6. In a terminal in that folder, run `.\minching-perf.exe --cold`. This measures P2, the first launch after a restart, so it only counts once per restart.

The tool uses its own temporary folder and does not touch your notes. It fails if a median is over one second. A missed target from the PRD shows as `missed` and does not fail.

P3 is the time from the hotkey to a visible window. The hotkey arrives in 1.0, so for now the tool hides the window, shows it again and measures that.
