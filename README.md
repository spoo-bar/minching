# Minching

A notes app for Windows 11 that opens fast and shows only your text. Notes are plain Markdown files, saved as you type.

Version 0.1 has one window with one note, `Documents\Notes\Note.md`. It has no search, tags, links or Markdown styling yet.

**Do not edit the note in another program while Minching has it open.** Minching does not notice, and its next save overwrites the other change.

## Build and test

You need [Rust](https://rustup.rs) and the Visual Studio C++ build tools.

```
cargo run --release
cargo test -- --test-threads=1
```

The tests press real keys, so leave the keyboard and mouse alone while they run.

## Measure the speed

1. Download the `minching` artifact from the latest CI run and extract it.
2. Close Minching, then run `.\minching-perf.exe`. Leave the computer alone until it prints the results.
3. Restart Windows, then run `.\minching-perf.exe --cold` to measure the first launch after a restart.

## Release

1. Set the version in `Cargo.toml`, commit, and push a tag with the same number, such as `v0.2.0`.
2. CI tests it and attaches `Minching-Setup.exe` to the GitHub release. The website downloads the latest one.
3. For the Microsoft Store, download the `packages` artifact from that run and upload `Minching.msix` in Partner Center. The package version is one major number higher (`0.2.0` becomes `1.2.0.0`), because the Store rejects versions that start with 0.

To build both packages yourself, install [Inno Setup 6](https://jrsoftware.org/isinfo.php), then run `cargo build --release` and `.\packaging\build.ps1`.

### Set up once

- **Website:** in the repository's Settings, under Pages, set the source to GitHub Actions. Then run the Website workflow, or push a change in `site/` to `main`.
- **Store:** reserve the app name in [Partner Center](https://partner.microsoft.com/dashboard). Under Product identity, copy the three values into repository variables (Settings, Secrets and variables, Actions): `MSIX_IDENTITY_NAME` (Package/Identity/Name), `MSIX_PUBLISHER` (Package/Identity/Publisher) and `MSIX_PUBLISHER_NAME` (PublisherDisplayName). Use the website's `privacy.html` as the privacy policy.
