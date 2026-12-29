use objc2_foundation::{NSFileManager, NSOperatingSystemVersion, NSProcessInfo, NSURL};
use std::ffi::CString;
use std::mem::MaybeUninit;
use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
use std::path::Path;
use std::process::Command;

pub fn disk_access_limited() -> bool {
    let Some(home) = std::env::home_dir() else {
        return false;
    };
    // У macOS нет публичного запроса статуса Full Disk Access. Проверяем только
    // возможность перечислить защищённые папки, без чтения содержимого файлов.
    [
        "Library/Mail",
        "Library/Messages",
        "Library/Safari",
        ".Trash",
    ]
    .iter()
    .any(|folder| {
        std::fs::read_dir(home.join(folder))
            .and_then(|mut entries| entries.next().transpose())
            .is_err_and(|error| error.raw_os_error() == Some(libc::EPERM))
    })
}

pub fn open_privacy_settings() -> Result<(), String> {
    let modern =
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 27,
            minorVersion: 3,
            patchVersion: 0,
        });
    // Начиная с 27.3 macOS не поддерживает прямой переход к Privacy_AllFiles.
    let url = if modern {
        "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension"
    } else {
        "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
    };
    let status = Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .map_err(|err| err.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(tr!("Откройте «Системные настройки» → «Конфиденциальность и безопасность» → «Полный доступ к диску».", "Open System Settings → Privacy & Security → Full Disk Access.").into())
    }
}

fn volume_stats(root: &Path) -> Option<libc::statfs> {
    let path = CString::new(root.as_os_str().as_bytes()).ok()?;
    let mut info = MaybeUninit::uninit();
    // statfs заполняет всю структуру при успешном завершении.
    unsafe {
        if libc::statfs(path.as_ptr(), info.as_mut_ptr()) != 0 {
            return None;
        }
        Some(info.assume_init())
    }
}

pub fn estimated_objects(root: &Path) -> Option<u64> {
    let stats = volume_stats(root)?;
    let used = |volume: &libc::statfs| volume.f_files.saturating_sub(volume.f_ffree);
    let mut total = used(&stats);
    if root == Path::new("/") {
        // В объединённом дереве macOS файлы пользователя лежат на отдельном томе.
        if let Some(data) = volume_stats(Path::new("/System/Volumes/Data")) {
            total = total.saturating_add(used(&data));
        }
    } else if root.parent()?.metadata().ok()?.dev() == root.metadata().ok()?.dev() {
        return None;
    }
    (total > 0).then_some(total)
}

pub fn capacity(root: &Path) -> Option<(u64, u64)> {
    let stats = volume_stats(root)?;
    Some((
        stats.f_blocks * stats.f_bsize as u64,
        stats.f_bavail * stats.f_bsize as u64,
    ))
}

pub fn reveal(path: &Path) -> Result<(), String> {
    let status = Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .status()
        .map_err(|err| err.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(tr!(
            "Finder не смог показать объект",
            "Finder could not reveal this item"
        )
        .into())
    }
}

pub fn trash(path: &Path, inode: u64) -> Result<(), String> {
    let meta = path.symlink_metadata().map_err(|err| err.to_string())?;
    if meta.ino() != inode || meta.is_symlink() {
        return Err(tr!(
            "Объект изменился. Обновите карту и выберите его заново.",
            "This item changed. Refresh the map and select it again."
        )
        .into());
    }
    let url = NSURL::from_path(path, meta.is_dir(), None)
        .ok_or(tr!("Недопустимый путь", "Invalid path"))?;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|err| err.localizedDescription().to_string())
}
