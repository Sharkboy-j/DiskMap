# DiskMap

[Русский](README.ru.md) · [Download for Apple Silicon](https://github.com/Sharkboy-j/DiskMap/releases/latest)

DiskMap shows which files and folders take up space on your Mac. Each rectangle represents allocated disk space. Open a folder to explore its contents, or use the size-sorted sidebar to find files too small to label on the map.

![DiskMap showing a folder with projects, media, downloads and backups](screenshots/en.png)

## Install

1. Download the **arm64 ZIP** from [GitHub Releases](https://github.com/Sharkboy-j/DiskMap/releases), extract it and move **DiskMap.app** to Applications. Requires macOS 13 or later on Apple Silicon.
2. Launch DiskMap. For a more complete map, enable DiskMap in **System Settings → Privacy & Security → Full Disk Access**. You can also continue with limited access.
3. For Russian or English, choose the app language in **System Settings → General → Language & Region → Applications**, then reopen DiskMap.

DiskMap uses a self-signed certificate and is not notarized by Apple. After upgrading from 1.0.0, you may need to grant Full Disk Access again. macOS may block the first launch. Each release includes a Sigstore signature for the ZIP and appcast checksums.

## Explore the map

| Action | Result |
| --- | --- |
| Click a folder or its header | Zoom into the folder |
| Click a file | Reveal it in Finder |
| Right-click a tile or sidebar row | Show in Finder, copy the path, move to Trash or delete permanently. Both removal options require confirmation. |
| Click a group marked “more” | Jump to its members in the sidebar |
| ⌘O / ⌘R / Esc | Choose a folder or volume / rescan / go back |
| Click the cloud icon | Check for updates now |

The map fills in as DiskMap scans. The bottom bar shows the current path, file count and mapped size. Disk percentages are estimates. Individual folders use an animated indicator. After the scan, DiskMap watches for filesystem changes while it stays open.

![Inside the Projects folder with the Russian interface](screenshots/ru.png)

Both screenshots use sample files. DiskMap counts allocated blocks and divides hard-linked files across their names. APFS clones, snapshots, protected folders and filesystem overhead can cause differences from the volume usage bar. The startup scan skips other volumes and symbolic links. Moving an item to Trash does not immediately free space. If access is denied, DiskMap asks Finder to move the item to Trash. Permanent deletion may prompt for administrator credentials. macOS can still block protected items.

The processor menu shows the number of scan threads. Choose Automatic (up to 8) or select 1–8 threads. Changing this setting restarts the scan.

The full map stays in memory. DiskMap saves a local preview with names and sizes of larger items on the startup disk. A cached preview is read-only and disappears as live results arrive. Turn off **Cache disk preview** in the processor menu to delete the preview and stop saving it. Sparkle checks the latest public GitHub release daily and can install updates automatically when the app quits. It verifies the signed feed and downloaded ZIP. No file list is sent to GitHub. Install the first official release manually if you have an older build without Sparkle.

## Local MCP server

DiskMap starts an MCP server by default while the app is open. In a trusted desktop MCP client, select **Streamable HTTP**, enter `http://127.0.0.1:18473/mcp` and use **MCP → Copy token** for Bearer authentication. For a custom header, use `Authorization: Bearer <token>`. Clients that send a browser Origin header are rejected.

- `disk_status` returns the scan root, progress, capacity and skipped entries.
- `disk_list` lists a directory by size or inspects a file. Use `offset` to page through results.
- `disk_largest` finds the largest files recursively.

The last two tools accept an optional absolute `path` inside the current scan and a positive `limit` (default 25). Sizes are in bytes. An authorized client can see names and paths across the entire scan, including protected folders when access is granted. It cannot read file contents.

- `disk_scan` accepts `{"action":"start","path":"/Users"}` to change the scan root. Omit the path to restart the current scan. Other actions take no path. Use `pause` and `resume` to suspend and continue, `stop` to freeze the last map, or `rescan` to rebuild it.
- `disk_reveal` selects the item in Finder.
- `disk_trash` moves the item to Trash. `disk_delete` permanently removes it, including all directory contents.

The last three tools require an absolute `path` from the current map. Each removal requires confirmation in DiskMap. Removal is unavailable while paused or stopped and cannot target the scan root or your home directory.

For multiple items call `disk_remove_batch` once with e.g. `{"paths":["/Users/me/Downloads/old.zip","/Users/me/Downloads/cache"],"mode":"trash"}`. Supply one or more distinct absolute mapped paths. There is no item count limit. Do not include both a directory and its descendants. The default is `trash`. Use `permanent` for irreversible removal.

Uncheck items you want to keep and confirm once in DiskMap. Esc cancels the request. Each path in `results` has a status of `trashed`, `deleted`, `skipped` or `failed`. macOS may still request authorization. Cancelling authorization does not restore items already removed.

The MCP menu lets you rotate the token or disable the server across launches.

## Build locally

Install Xcode Command Line Tools and stable Rust with Cargo, rustfmt and Clippy.

```sh
rustup target add aarch64-apple-darwin
make lint
make app
open build/DiskMap.app
```

The first build downloads the pinned Sparkle distribution and checks its SHA-256. Local builds use an ad hoc signature when the release identity is unavailable. See [architecture notes](ARCHITECTURE.md) for scanner and updater details.
