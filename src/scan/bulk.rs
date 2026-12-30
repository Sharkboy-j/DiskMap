use super::{Entry, Folder, Shared, excluded};
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::os::fd::AsRawFd;
use std::os::unix::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
};
use std::path::Path;
use std::sync::Arc;

const COMMON: u32 = libc::ATTR_CMN_RETURNED_ATTRS
    | libc::ATTR_CMN_NAME
    | libc::ATTR_CMN_DEVID
    | libc::ATTR_CMN_OBJTYPE
    | libc::ATTR_CMN_FILEID;
const FILE: u32 = libc::ATTR_FILE_LINKCOUNT | libc::ATTR_FILE_ALLOCSIZE;

pub(super) struct Listing {
    pub files: Vec<Entry>,
    pub dirs: Vec<Entry>,
    pub visited: u64,
    pub errors: u64,
}

impl Listing {
    fn new() -> Self {
        Self {
            files: Vec::new(),
            dirs: Vec::new(),
            visited: 0,
            errors: 0,
        }
    }

    fn push(&mut self, entry: Entry) {
        if entry.folder.is_some() {
            self.dirs.push(entry)
        } else {
            self.files.push(entry)
        }
    }
}

pub(super) fn list(
    root: &Path,
    path: &Path,
    device: u64,
    shared: &Shared,
    buf: &mut [u8],
) -> Listing {
    if let Some(listing) = bulk(root, path, device, shared, buf) {
        return listing;
    }
    // Если файловая система не отдаёт весь набор атрибутов, перечитываем каталог целиком.
    let mut listing = Listing::new();
    if path
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_dir() && meta.dev() == device)
        == false
    {
        listing.errors = 1;
        return listing;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        listing.errors = 1;
        return listing;
    };
    for result in entries {
        if shared.stopped() {
            break;
        }
        listing.visited += 1;
        match result.and_then(|e| Ok((e.path(), e.metadata()?))) {
            Ok((child, meta))
                if meta.dev() == device
                    && (meta.is_file() || meta.is_dir())
                    && excluded(root, &child) == false =>
            {
                listing.push(Entry::from_metadata(&child, &meta))
            }
            Err(_) => listing.errors += 1,
            _ => {}
        }
    }
    listing
}

fn word(record: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(
        record.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
fn wide(record: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_ne_bytes(
        record.get(offset..offset + 8)?.try_into().ok()?,
    ))
}

fn bulk(root: &Path, path: &Path, device: u64, shared: &Shared, buf: &mut [u8]) -> Option<Listing> {
    let dir = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .ok()?;
    let mut attrs = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: COMMON,
        volattr: 0,
        dirattr: libc::ATTR_DIR_MOUNTSTATUS,
        fileattr: FILE,
        forkattr: 0,
    };
    let mut listing = Listing::new();
    while shared.stopped() == false {
        // Ядро заполняет буфер записями с выравниванием полей по 4 байтам.
        let count = unsafe {
            libc::getattrlistbulk(
                dir.as_raw_fd(),
                std::ptr::from_mut(&mut attrs).cast(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                libc::FSOPT_PACK_INVAL_ATTRS.into(),
            )
        };
        if count < 0 {
            return None;
        }
        if count == 0 {
            break;
        }
        listing.visited += count as u64;
        let mut rest = &buf[..];
        for _ in 0..count {
            let len = word(rest, 0)? as usize;
            let (record, tail) = rest.split_at_checked(len)?;
            rest = tail;
            // После длины и attribute_set_t идут attrreference, dev, тип, inode.
            if word(record, 4)? & COMMON != COMMON {
                return None;
            }
            let kind = word(record, 36)?;
            const VREG: u32 = 1;
            const VDIR: u32 = 2;
            if u64::from(word(record, 32)?) != device || matches!(kind, VREG | VDIR) == false {
                continue;
            }
            // Для точки монтирования DEVID может относиться к родительскому тому.
            if kind == VDIR {
                if word(record, 12)? & libc::ATTR_DIR_MOUNTSTATUS == 0 {
                    return None;
                }
                if word(record, 48)? & libc::DIR_MNTSTATUS_MNTPOINT != 0 {
                    continue;
                }
            }
            let start = 24 + word(record, 24)? as usize;
            let raw = record
                .get(start..start + word(record, 28)? as usize)?
                .strip_suffix(&[0])?;
            if raw.is_empty()
                || raw == b"."
                || raw == b".."
                || raw.contains(&b'/')
                || raw.contains(&0)
            {
                return None;
            }
            let name = OsStr::from_bytes(raw);
            if (path == Path::new("/") || path == Path::new("/System"))
                && excluded(root, &path.join(name))
            {
                continue;
            }
            let bytes = if kind == VREG {
                if word(record, 16)? & FILE != FILE {
                    return None;
                }
                wide(record, 52)? / u64::from(word(record, 48)?.max(1))
            } else {
                0
            };
            listing.push(Entry {
                name: name.into(),
                bytes,
                inode: wide(record, 40)?,
                folder: (kind == VDIR).then(|| Arc::new(Folder::default())),
            });
        }
    }
    Some(listing)
}
