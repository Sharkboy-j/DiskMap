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

pub fn remove(path: &Path, inode: u64, permanent: bool) -> Result<(), String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.ino() != inode || meta.is_symlink() || path.parent().is_none() {
        return Err(tr!("Объект изменился", "Item changed").into());
    }
    let result = if permanent {
        match delete_permanently(path) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                authorize_removal(path, &meta, true)
            }
            other => other.map_err(|e| e.to_string()),
        }
    } else {
        trash(path, &meta)
    };
    result?;
    match path.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
        Ok(_) => Err(tr!(
            "Объект по-прежнему существует по исходному пути.",
            "The original path still exists."
        )
        .into()),
    }
}

fn trash(path: &Path, meta: &std::fs::Metadata) -> Result<(), String> {
    let url = NSURL::from_path(path, meta.is_dir(), None)
        .ok_or(tr!("Недопустимый путь", "Invalid path"))?;
    match NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None) {
        Ok(()) => Ok(()),
        Err(err) => {
            let denied = match err.domain().to_string().as_str() {
                "NSCocoaErrorDomain" => matches!(err.code(), 257 | 513),
                "NSPOSIXErrorDomain" => matches!(err.code() as i32, libc::EPERM | libc::EACCES),
                _ => false,
            };
            if denied {
                authorize_removal(path, meta, false)
            } else {
                Err(err.localizedDescription().to_string())
            }
        }
    }
}

fn delete_permanently(path: &Path) -> std::io::Result<()> {
    unsafe extern "C" {
        fn removefile(
            path: *const libc::c_char,
            state: *mut libc::c_void,
            flags: u32,
        ) -> libc::c_int;
    }
    // Рекурсивное удаление без перехода на вложенные тома.
    const REMOVEFILE_RECURSIVE: u32 = 1;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    if unsafe { removefile(name.as_ptr(), std::ptr::null_mut(), REMOVEFILE_RECURSIVE) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

// Имя передаётся отдельно от программы. После авторизации повторно проверяем
// каталог и объект относительно открытого рабочего каталога.
fn authorize_removal(path: &Path, meta: &std::fs::Metadata, permanent: bool) -> Result<(), String> {
    let invalid = tr!("Недопустимый путь", "Invalid path");
    let parent = path.parent().ok_or(invalid)?;
    let name = path.file_name().and_then(|n| n.to_str()).ok_or(invalid)?;
    let directory = parent.metadata().map_err(|e| e.to_string())?;
    let identity = |m: &std::fs::Metadata| format!("{}:{}", m.dev() as i32, m.ino());
    let script = r#"on run argv
    set folderPath to item 1 of argv
    set leafPath to "./" & (item 2 of argv)
    set checkCommand to "cd -P " & quoted form of folderPath & " && test \"$(/usr/bin/stat -f '%d:%i' .)\" = " & quoted form of (item 3 of argv) & " && test \"$(/usr/bin/stat -f '%d:%i' " & quoted form of leafPath & ")\" = " & quoted form of (item 4 of argv)
    if (item 5 of argv) is "permanent" then
        do shell script (checkCommand & " && exec /bin/rm -rx " & quoted form of leafPath) with prompt (item 6 of argv) with administrator privileges
    else
        do shell script checkCommand
        set targetItem to POSIX file (item 7 of argv) as alias
        tell application "Finder" to delete targetItem
    end if
end run"#;
    let prompt = localized!(
        "DiskMap: удалить навсегда {}",
        "DiskMap: permanently delete {}",
        path.display()
    );
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(script)
        .arg(parent)
        .arg(name)
        .arg(identity(&directory))
        .arg(identity(meta))
        .arg(if permanent { "permanent" } else { "trash" })
        .arg(prompt)
        .arg(path)
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}
