use super::{Entry, Folder};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
struct Preview {
    device: u64,
    inode: u64,
    limited: bool,
    tree: Tile,
}

// Для первого кадра нужны только видимые уровни карты. Идентификаторы файлов
// не сохраняем: операции с файлами доступны только по результатам живого обхода.
#[derive(Serialize, Deserialize)]
struct Tile {
    name: Vec<u8>,
    bytes: u64,
    totals: Option<(u64, u64)>,
    children: Vec<Tile>,
}

impl Tile {
    fn capture(entry: &Entry, depth: usize, threshold: u64) -> Self {
        let mut children = Vec::new();
        let totals = entry.folder.as_ref().map(|folder| {
            if depth < 5 {
                children = folder
                    .items
                    .iter()
                    .take_while(|item| item.bytes >= threshold)
                    .map(|item| Self::capture(item, depth + 1, threshold))
                    .collect();
            }
            (folder.files, folder.skipped)
        });
        Self {
            name: entry.name.as_bytes().to_vec(),
            bytes: entry.bytes,
            totals,
            children,
        }
    }

    fn valid(&self) -> bool {
        let mut remaining = self.bytes;
        for child in &self.children {
            if child.bytes == 0 || child.bytes > remaining || child.valid() == false {
                return false;
            }
            remaining -= child.bytes;
        }
        true
    }

    fn restore(self) -> Entry {
        Entry {
            name: std::ffi::OsString::from_vec(self.name).into_boxed_os_str(),
            bytes: self.bytes,
            inode: 0,
            folder: self.totals.map(|(files, skipped)| {
                Arc::new(Folder {
                    items: self.children.into_iter().map(Self::restore).collect(),
                    files,
                    skipped,
                    errors: 0,
                })
            }),
        }
    }
}

fn location() -> Option<PathBuf> {
    Some(std::env::home_dir()?.join("Library/Caches/local.diskmap.app/preview-v1.json"))
}

pub(super) fn load(device: u64, inode: u64, limited: bool) -> Option<Entry> {
    let path = location()?;
    let meta = path.symlink_metadata().ok()?;
    if meta.is_file() == false || meta.len() > 8 * 1024 * 1024 {
        return None;
    }
    let preview: Preview = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (preview.device == device
        && preview.inode == inode
        && preview.limited == limited
        && preview.tree.totals.is_some()
        && preview.tree.valid())
    .then(|| preview.tree.restore())
}

pub(super) fn save(tree: &Entry, device: u64, limited: bool) -> Option<()> {
    let path = location()?;
    fs::create_dir_all(path.parent()?).ok()?;
    let preview = Preview {
        device,
        inode: tree.inode,
        limited,
        tree: Tile::capture(tree, 0, (tree.bytes / 2000).max(1)),
    };
    let encoded = serde_json::to_vec(&preview).ok()?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)
        .ok()?;
    if file
        .write_all(&encoded)
        .and_then(|_| fs::rename(&tmp, &path))
        .is_err()
    {
        let _ = fs::remove_file(tmp);
    }
    Some(())
}

pub(super) fn clear() {
    if let Some(path) = location() {
        let _ = fs::remove_file(path);
    }
}

pub(super) fn enabled(root: &Path) -> bool {
    root == Path::new("/") && super::cache_enabled()
}
