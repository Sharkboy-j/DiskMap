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

pub fn remove_many(items: &[(&Path, u64)], permanent: bool) -> Vec<Result<(), String>> {
    let mut pending = Vec::new();
    let mut results = Vec::with_capacity(items.len());
    for (index, &(path, inode)) in items.iter().enumerate() {
        let result = try_remove(path, inode, permanent);
        match result {
            Ok(Some(meta)) => {
                pending.push((index, path, meta));
                results.push(Ok(()));
            }
            Ok(None) => results.push(verify_removed(path)),
            Err(error) => results.push(Err(error)),
        }
    }
    // Ограничение macOS относится к байтам аргументов процесса, а не к числу объектов.
    // Учитываем экранирование кавычек и команды проверки для каждого пути.
    let mut remaining = pending.as_slice();
    while remaining.is_empty() == false {
        let mut bytes = 0;
        let count = remaining
            .iter()
            .take_while(|(_, path, _)| {
                bytes += 512 + 5 * path.as_os_str().len();
                bytes <= 128 * 1024
            })
            .count()
            .max(1);
        let (group, rest) = remaining.split_at(count);
        let authorization = authorize_removal(group, permanent);
        for &(index, path, _) in group {
            results[index] = verify_removed(path)
                .map_err(|error| authorization.as_ref().err().cloned().unwrap_or(error));
        }
        if let Err(error) = authorization {
            for &(index, _, _) in rest {
                results[index] = Err(format!(
                    "{}: {error}",
                    tr!("Операция прервана", "Operation interrupted")
                ));
            }
            break;
        }
        remaining = rest;
    }
    results
}

// При отказе в доступе откладываем объект до общего запроса авторизации.
fn try_remove(
    path: &Path,
    inode: u64,
    permanent: bool,
) -> Result<Option<std::fs::Metadata>, String> {
    let meta = path.symlink_metadata().map_err(|e| e.to_string())?;
    if meta.ino() != inode
        || meta.is_symlink()
        || path.parent().is_none()
        || path.canonicalize().map_err(|e| e.to_string())?.as_os_str() != path.as_os_str()
    {
        return Err(tr!("Объект изменился", "Item changed").into());
    }
    if permanent {
        return match delete_permanently(path) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Ok(Some(meta)),
            other => other.map(|_| None).map_err(|e| e.to_string()),
        };
    }
    let url = NSURL::from_path(path, meta.is_dir(), None)
        .ok_or(tr!("Недопустимый путь", "Invalid path"))?;
    match NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None) {
        Ok(()) => Ok(None),
        Err(err) => {
            let denied = match err.domain().to_string().as_str() {
                "NSCocoaErrorDomain" => matches!(err.code(), 257 | 513),
                "NSPOSIXErrorDomain" => matches!(err.code() as i32, libc::EPERM | libc::EACCES),
                _ => false,
            };
            if denied {
                Ok(Some(meta))
            } else {
                Err(err.localizedDescription().to_string())
            }
        }
    }
}

fn verify_removed(path: &Path) -> Result<(), String> {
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
fn authorize_removal(
    items: &[(usize, &Path, std::fs::Metadata)],
    permanent: bool,
) -> Result<(), String> {
    let script = r#"on run argv
    set permanentMode to (item 1 of argv) is "permanent"
    set commands to ""
    set finderItems to {}
    repeat with i from 3 to (count of argv) by 4
        set folderPath to item i of argv
        set leafName to item (i + 1) of argv
        set leafPath to "./" & leafName
        set checkCommand to "cd -P " & quoted form of folderPath & " && test \"$(/usr/bin/stat -f '%d:%i' .)\" = " & quoted form of (item (i + 2) of argv) & " && test \"$(/usr/bin/stat -f '%d:%i' " & quoted form of leafPath & ")\" = " & quoted form of (item (i + 3) of argv)
        if permanentMode then
            set commands to commands & "(" & checkCommand & " && exec /bin/rm -rx " & quoted form of leafPath & ") || failed=1" & linefeed
        else
            try
                do shell script checkCommand
                set targetPath to folderPath & "/" & leafName
                set end of finderItems to (POSIX file targetPath as alias)
            end try
        end if
    end repeat
    if permanentMode then
        do shell script ("failed=0" & linefeed & commands & "exit $failed") with prompt (item 2 of argv) with administrator privileges
    else if (count of finderItems) > 0 then
        tell application "Finder" to delete finderItems
    end if
end run"#;
    let prompt = if items.len() == 1 {
        localized!(
            "DiskMap: удалить навсегда {}",
            "DiskMap: permanently delete {}",
            items[0].1.display()
        )
    } else {
        localized!(
            "DiskMap: удалить навсегда выбранные объекты ({})",
            "DiskMap: permanently delete selected items ({})",
            items.len()
        )
    };
    let mut command = Command::new("/usr/bin/osascript");
    command
        .arg("-e")
        .arg(script)
        .arg(if permanent { "permanent" } else { "trash" })
        .arg(prompt);
    let invalid = tr!("Недопустимый путь", "Invalid path");
    let identity = |m: &std::fs::Metadata| format!("{}:{}", m.dev() as i32, m.ino());
    for (_, path, meta) in items {
        let parent = path.parent().ok_or(invalid)?;
        let name = path.file_name().and_then(|n| n.to_str()).ok_or(invalid)?;
        let directory = parent.metadata().map_err(|e| e.to_string())?;
        command
            .arg(parent)
            .arg(name)
            .arg(identity(&directory))
            .arg(identity(meta));
    }
    let output = command.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .chars()
            .take(500)
            .collect())
    }
}
