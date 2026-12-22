# Releases

## Publish a version

1. Set the version in `Cargo.toml`, commit, and push a tag with the same number, such as `v0.2.0`.
2. CI tests it and attaches `Minching-Setup.exe` to the GitHub release. The website downloads the latest one.
3. For the Microsoft Store, download the `packages` artifact from that run and upload `Minching.msix` in Partner Center. The package version is one major number higher (`0.2.0` becomes `1.2.0.0`), because the Store rejects versions that start with 0.

To build both packages yourself, install [Inno Setup 6](https://jrsoftware.org/isinfo.php), then run `cargo build --release` and `.\packaging\build.ps1`.

## Set up once

- **Website:** in the repository's Settings, under Pages, set the source to GitHub Actions. Then run the Website workflow, or push a change in `site/` to `main`.
- **Store:** reserve the app name in [Partner Center](https://partner.microsoft.com/dashboard). Under Product identity, copy the three values into repository variables (Settings, Secrets and variables, Actions): `MSIX_IDENTITY_NAME` (Package/Identity/Name), `MSIX_PUBLISHER` (Package/Identity/Publisher) and `MSIX_PUBLISHER_NAME` (PublisherDisplayName). Use the website's `privacy.html` as the privacy policy.
