# DiskMap

[Русский](README.ru.md) · [Download for Apple Silicon](https://github.com/Sharkboy-j/DiskMap/releases/latest)

DiskMap shows which files and folders take up space on your Mac. Each rectangle represents allocated disk space. Open a folder to explore its contents, or use the size-sorted sidebar to find files too small to label on the map.

![DiskMap showing a folder with projects, media, downloads and backups](screenshots/en.png)

## Install

1. Download the **arm64 ZIP** from [GitHub Releases](https://github.com/Sharkboy-j/DiskMap/releases), extract it and move **DiskMap.app** to Applications. Requires macOS 13 or later on Apple Silicon.
2. Launch DiskMap. For a more complete map, enable DiskMap in **System Settings → Privacy & Security → Full Disk Access**. You can also continue with limited access.
3. For Russian or English, choose the app language in **System Settings → General → Language & Region → Applications**, then reopen DiskMap.

DiskMap uses an ad hoc signature and is not notarized by Apple. macOS may block the first launch. Each release includes a Sigstore signature for the ZIP and appcast checksums.

## Explore the map

| Action | Result |
| --- | --- |
| Click a folder or its header | Zoom into the folder |
| Click a file | Reveal it in Finder |
| Right-click a tile or sidebar row | Reveal, copy the path or move to Trash after confirmation |
| Click a group marked “more” | Jump to its members in the sidebar |
| ⌘O / ⌘R / Esc | Choose a folder or volume / rescan / go back |
| Click the cloud icon | Check for updates now |

The map fills in as DiskMap scans. The bottom bar shows the current path, file count and mapped size. Disk percentages are estimates. Individual folders use an animated indicator. After the scan, DiskMap watches for filesystem changes while it stays open.

![Inside the Projects folder with the Russian interface](screenshots/ru.png)

Both screenshots use sample files. DiskMap counts allocated blocks and divides hard-linked files across their names. APFS clones, snapshots, protected folders and filesystem overhead can cause differences from the volume usage bar. The startup scan skips other volumes and symbolic links. Moving an item to Trash does not immediately free space.

Scan results stay in memory. Sparkle checks the latest public GitHub release daily and can install updates automatically when the app quits. It verifies the signed feed and downloaded ZIP. No file list is sent to GitHub. Install the first official release manually if you have an older build without Sparkle.

## Build locally

Install Xcode Command Line Tools and stable Rust with Cargo, rustfmt and Clippy.

```sh
rustup target add aarch64-apple-darwin
make lint
make app
open build/DiskMap.app
```

The first build downloads the pinned Sparkle distribution and checks its SHA-256. Local builds use an ad hoc signature. See [architecture notes](ARCHITECTURE.md) for scanner and updater details.
