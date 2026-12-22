# Releases

Minching is published in the Microsoft Store, on winget and on Chocolatey.

## Publish a version

1. Set the version in `Cargo.toml`, commit, and push a tag with the same number, such as `v0.2.0`.
2. CI tests it, attaches `Minching-Setup.exe` to the GitHub release, and submits it to winget and Chocolatey. winget and Chocolatey download the installer from that release.
3. For the Microsoft Store, download the `packages` artifact from that run and upload `Minching.msix` in Partner Center. The package version is one major number higher (`0.2.0` becomes `1.2.0.0`), because the Store rejects versions that start with 0.

Both winget and Chocolatey review a submission before users can install it.

To build the packages yourself, install [Inno Setup 6](https://jrsoftware.org/isinfo.php) and [Chocolatey](https://chocolatey.org/install), then run `cargo build --release` and `.\packaging\build.ps1`.

## Set up once

- **Store:** reserve the app name in [Partner Center](https://partner.microsoft.com/dashboard). Under Product identity, copy the three values into repository variables (Settings, Secrets and variables, Actions): `MSIX_IDENTITY_NAME` (Package/Identity/Name), `MSIX_PUBLISHER` (Package/Identity/Publisher) and `MSIX_PUBLISHER_NAME` (PublisherDisplayName). Use `PRIVACY.md` on GitHub as the privacy policy.
- **winget:** create a GitHub classic token with the `public_repo` scope and save it as the repository secret `WINGET_TOKEN`. It opens a pull request on [winget-pkgs](https://github.com/microsoft/winget-pkgs) from your account. You must accept Microsoft's contributor agreement on the first one.
- **Chocolatey:** create an account on [chocolatey.org](https://community.chocolatey.org) and save its API key as the repository secret `CHOCOLATEY_API_KEY`.

Without a secret, CI skips that store.
