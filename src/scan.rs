use eframe::egui;
use notify::{RecursiveMode, Watcher};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct Entry {
    pub name: Box<OsStr>,
    pub bytes: u64,
    pub inode: u64,
    pub folder: Option<Arc<Folder>>,
}

#[derive(Clone, Default)]
pub struct Folder {
    pub items: Vec<Entry>,
    pub files: u64,
    pub skipped: u64,
    errors: u64,
}

impl Entry {
    pub fn find(&self, relative: &Path) -> Option<&Self> {
        let mut current = self;
        for name in relative.iter() {
            current = current
                .folder
                .as_ref()?
                .items
                .iter()
                .find(|item| item.name.as_ref() == name)?;
        }
        Some(current)
    }

    fn from_metadata(path: &Path, meta: &Metadata) -> Self {
        // У жёстких ссылок одни и те же блоки. Распределяем их между именами.
        let bytes = if meta.is_file() {
            meta.blocks() * 512 / meta.nlink().max(1)
        } else {
            0
        };
        Self {
            name: path.file_name().unwrap_or(path.as_os_str()).into(),
            bytes,
            inode: meta.ino(),
            folder: meta.is_dir().then(|| Arc::new(Folder::default())),
        }
    }

    fn contents(&mut self) -> &mut Folder {
        Arc::make_mut(self.folder.as_mut().expect("ожидалась папка"))
    }

    fn finish(&mut self) {
        let folder = self.contents();
        folder
            .items
            .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        folder.files = 0;
        folder.skipped = folder.errors;
        let mut total = 0;
        for item in &folder.items {
            total += item.bytes;
            if let Some(child) = &item.folder {
                folder.files += child.files;
                folder.skipped += child.skipped;
            } else {
                folder.files += 1;
            }
        }
        self.bytes = total;
    }
}

#[derive(Clone)]
pub struct Snapshot {
    pub tree: Entry,
    pub scanning: Option<PathBuf>,
    pub fraction: Option<f32>,
    pub watching: bool,
    pub capacity: Option<(u64, u64)>,
    pub unavailable: bool,
}

#[derive(Default)]
struct Changes {
    rescan: bool,
    paths: BTreeMap<OsString, Changes>,
}

impl Changes {
    fn record(&mut self, root: &Path, path: &Path) {
        let visible;
        let path = if root == Path::new("/")
            && let Ok(relative) = path.strip_prefix("/System/Volumes/Data")
        {
            visible = root.join(relative);
            visible.as_path()
        } else {
            path
        };
        let Ok(relative) = path.strip_prefix(root) else {
            return;
        };
        if excluded(root, path) || relative.as_os_str().is_empty() {
            return;
        }
        let mut branch = self;
        for name in relative.iter() {
            branch = branch.paths.entry(name.to_owned()).or_default();
        }
    }
}

fn excluded(root: &Path, path: &Path) -> bool {
    root == Path::new("/")
        && ["/System/Volumes", "/Volumes", "/dev", "/net", "/home"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

#[derive(Default)]
struct Shared {
    latest: Mutex<Option<Arc<Snapshot>>>,
    changes: Mutex<Changes>,
    stopped: AtomicBool,
    paused: AtomicBool,
}

pub struct Scan {
    pub root: PathBuf,
    shared: Arc<Shared>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Scan {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            shared: Arc::default(),
        }
    }

    pub fn start(&self, ctx: &egui::Context) {
        let mut worker = Worker {
            root: self.root.clone(),
            device: 0,
            shared: self.shared.clone(),
            ctx: ctx.clone(),
            last_send: Instant::now(),
            watching: false,
            stack: Vec::new(),
            visited: 0,
            estimated: None,
        };
        thread::Builder::new()
            .name("diskmap".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || worker.run())
            .expect("не удалось запустить сканирование");
    }

    pub fn snapshot(&self) -> Option<Arc<Snapshot>> {
        self.shared.latest.lock().unwrap().clone()
    }

    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.paused.store(paused, Ordering::Relaxed);
    }

    pub fn interruption(&self) -> Option<&'static str> {
        if self.shared.stopped.load(Ordering::Relaxed) {
            Some("stopped")
        } else if self.shared.paused.load(Ordering::Relaxed) {
            Some("paused")
        } else {
            None
        }
    }

    pub fn changed(&self, path: &Path) {
        self.shared.changes.lock().unwrap().record(&self.root, path);
    }
}

struct Worker {
    root: PathBuf,
    device: u64,
    shared: Arc<Shared>,
    ctx: egui::Context,
    last_send: Instant,
    watching: bool,
    stack: Vec<Entry>,
    visited: u64,
    estimated: Option<u64>,
}

impl Worker {
    fn watch(&self) -> notify::Result<notify::RecommendedWatcher> {
        let shared = self.shared.clone();
        let root = self.root.clone();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                let mut pending = shared.changes.lock().unwrap();
                match result {
                    Ok(event) if event.need_rescan() == false => {
                        for path in event.paths {
                            pending.record(&root, &path);
                        }
                    }
                    _ => pending.rescan = true,
                }
            })?;
        watcher.watch(&self.root, RecursiveMode::Recursive)?;
        Ok(watcher)
    }

    fn run(&mut self) {
        let watcher = self.watch().ok();
        self.watching = watcher.is_some();
        let root = self.root.clone();
        let mut tree = Entry::default();
        let mut rescan = true;
        while self.stopped() == false {
            let Some(meta) = root.symlink_metadata().ok().filter(Metadata::is_dir) else {
                self.watching = false;
                self.send(Entry::default(), None);
                return;
            };
            if rescan || meta.ino() != tree.inode || meta.dev() != self.device {
                self.device = meta.dev();
                self.visited = 0;
                self.estimated = crate::mac::estimated_objects(&root);
                tree = self.read_folder(&root, Entry::from_metadata(&root, &meta), true);
                if self.stopped() {
                    return;
                }
                self.send(tree.clone(), None);
            }
            thread::sleep(Duration::from_millis(750));
            if self.stopped() {
                return;
            }
            let changes = std::mem::take(&mut *self.shared.changes.lock().unwrap());
            rescan = changes.rescan;
            if rescan == false
                && changes.paths.is_empty() == false
                && self.update(&root, &mut tree, changes)
            {
                self.send(tree.clone(), None);
            }
        }
    }

    fn stopped(&self) -> bool {
        while self.shared.paused.load(Ordering::Relaxed)
            && self.shared.stopped.load(Ordering::Relaxed) == false
        {
            thread::sleep(Duration::from_millis(100));
        }
        self.shared.stopped.load(Ordering::Relaxed)
    }

    fn send(&mut self, tree: Entry, scanning: Option<PathBuf>) {
        let snapshot = Snapshot {
            unavailable: tree.folder.is_none(),
            tree,
            fraction: self
                .estimated
                .map(|total| (self.visited as f32 / total as f32).min(0.99)),
            scanning,
            watching: self.watching,
            capacity: crate::mac::capacity(&self.root),
        };
        *self.shared.latest.lock().unwrap() = Some(Arc::new(snapshot));
        self.ctx.request_repaint();
        self.last_send = Instant::now();
    }

    fn progress(&mut self, path: &Path) {
        // Копируем только открытые папки. Готовые поддеревья разделяются с интерфейсом через Arc.
        let mut partial = None;
        for ancestor in self.stack.iter().rev() {
            let mut copy = ancestor.clone();
            if let Some(child) = partial {
                copy.contents().items.push(child);
            }
            copy.finish();
            partial = Some(copy);
        }
        if let Some(tree) = partial {
            self.send(tree, Some(path.to_owned()));
        }
    }

    fn read_folder(&mut self, path: &Path, mut folder: Entry, initial: bool) -> Entry {
        let Ok(entries) = fs::read_dir(path) else {
            folder.contents().errors = 1;
            folder.finish();
            return folder;
        };
        self.stack.push(folder);
        for result in entries {
            if self.stopped() {
                break;
            }
            if initial {
                self.visited += 1;
                if self.last_send.elapsed() >= Duration::from_millis(350) {
                    self.progress(path);
                }
            }
            let item = result.and_then(|entry| {
                let path = entry.path();
                if excluded(&self.root, &path) {
                    return Ok(None);
                }
                let meta = entry.metadata()?;
                Ok(self.read_item(&path, &meta, initial))
            });
            let current = self.stack.last_mut().unwrap().contents();
            match item {
                Ok(Some(item)) => current.items.push(item),
                Err(_) => current.errors += 1,
                Ok(None) => {}
            }
        }
        let mut folder = self.stack.pop().unwrap();
        folder.finish();
        folder.contents().items.shrink_to_fit();
        folder
    }

    fn read_item(&mut self, path: &Path, meta: &Metadata, initial: bool) -> Option<Entry> {
        if meta.dev() != self.device {
            return None;
        }
        if meta.is_dir() {
            Some(self.read_folder(path, Entry::from_metadata(path, meta), initial))
        } else if meta.is_file() {
            Some(Entry::from_metadata(path, meta))
        } else {
            None
        }
    }

    fn update(&mut self, path: &Path, folder: &mut Entry, changes: Changes) -> bool {
        let mut modified = false;
        for (name, branch) in changes.paths {
            if self.stopped() {
                break;
            }
            let target = path.join(&name);
            let meta = match target.symlink_metadata() {
                Ok(meta) if meta.dev() == self.device => Some(meta),
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => continue,
                _ => None,
            };
            let items = &folder.folder.as_ref().unwrap().items;
            let index = items.iter().position(|item| *item.name == *name);
            if let (Some(i), Some(meta)) = (index, &meta)
                && items[i].inode == meta.ino()
            {
                if meta.is_dir() && items[i].folder.is_some() {
                    if branch.paths.is_empty() == false {
                        modified |= self.update(&target, &mut folder.contents().items[i], branch);
                    }
                    continue;
                }
                if meta.is_file() && items[i].bytes == Entry::from_metadata(&target, meta).bytes {
                    continue;
                }
            }
            if let Some(i) = index {
                folder.contents().items.swap_remove(i);
                modified = true;
            }
            if let Some(item) = meta.and_then(|meta| self.read_item(&target, &meta, false)) {
                folder.contents().items.push(item);
                modified = true;
            }
        }
        if modified {
            folder.finish()
        }
        modified
    }
}
