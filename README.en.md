# RescueForge

[Français](README.md)

Windows application to build and keep up to date a **multiboot rescue USB stick** with [Ventoy](https://www.ventoy.net), or to write a single ISO with [Rufus](https://rufus.ie). A catalogue of ISOs (Linux, rescue utilities, antivirus, Windows…) is scanned online: RescueForge downloads, verifies and installs the latest versions on the stick.

Written in Rust with [egui](https://github.com/emilk/egui). The interface is available in French and English.

![Main window](docs/screenshots/main-en.png)

## Features

- **Up-to-date ISO catalogue**: automatic detection of each tool's latest version (web pages, GitHub, "latest" links, Fido for Windows), with a description and logo for each project (fetched from its official site, then cached).
- **Reliable downloads**: resume after interruption, fallback mirrors, parallel streams, adjustable speed limit.
- **Integrity**: SHA256 / MD5 checks and GPG signatures (RSA and Ed25519). Verifying the ISOs already on the stick produces a detailed report.
- **Drive health check**: writes random data to the free space and reads it back to detect errors and fake capacity, with measured speeds.
- **Two-drive comparison and sync**: lists ISO differences and copies from one stick to the other (optionally deleting extras).
- **Space estimate**: remaining space after the selection is shown live.
- **Adding ISOs**: drag and drop into the window or *USB drive › Add ISOs from this PC…*.
- **Community catalogue**: import tools from a remote catalogue (configurable URL).
- **Broken-link monitoring**: automatic weekly check, affected tools are flagged in the list.
- **Ventoy**: install and update, advanced options, generate, back up and restore `ventoy.json`.
- **Rufus**: install Rufus and write an ISO from the catalogue or from disk.
- **ISO manager**: list, size, hash, delete, test in QEMU.
- **Editable catalogue**: built-in editor, add wizard, JSON import and export.
- **Drive reset**: full format through `diskpart`, with safety checks.
- **Comfort**: search, category filter, completion notification, adjustable text size, RescueForge self-update (exe downloaded from GitHub releases, SHA256 verified).
- **Command line**: catalogue link check for continuous integration.

## Installation

From the [releases](https://github.com/TitouanRoger/RescueForge/releases) page:

- `RescueForge-Setup.exe`: installer (shortcuts, uninstaller);
- `RescueForge.exe`: portable executable.

The executable requests administrator rights, required by Ventoy, Rufus and drive reset.

> When running as administrator, Windows blocks drag and drop from Explorer (privilege isolation). Use *USB drive › Add ISOs from this PC…* instead.

## Building

1. Install Rust from <https://rustup.rs> (`x86_64-pc-windows-msvc` toolchain) and the Visual Studio Build Tools (*Desktop development with C++*).
2. Run `build.bat`, or:

```
cargo build --release
```

The executable is `target\release\rescueforge.exe` (copied to `dist\RescueForge.exe` by `build.bat`). If [Inno Setup 6](https://jrsoftware.org/isinfo.php) is installed, `build.bat` also builds `dist\RescueForge-Setup.exe` from `installer\RescueForge.iss`. In debug mode, `cargo run` starts without elevation.

## Command line

```
rescueforge --check-catalog [--catalog file.json] [--json report.json]
```

Checks the catalogue links and exits with code 1 if any is broken. A GitHub Actions workflow runs it weekly.

## Data and settings

| Item | Location |
|---|---|
| Settings | `%LOCALAPPDATA%\RescueForge\settings.json` |
| User catalogue | `%LOCALAPPDATA%\RescueForge\catalog.user.json` |
| Broken links | `%LOCALAPPDATA%\RescueForge\linkcheck.json` |
| ISO state on the stick | `.rescueforge\state.json` at the stick's root |

## License

[MIT](LICENSE)
