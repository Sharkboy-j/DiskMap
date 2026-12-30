use super::{Entry, Worker, bulk};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Clone)]
struct Branch {
    parent: Option<u64>,
    entry: Entry,
    remaining: usize,
}

struct Job {
    parent: Option<u64>,
    entry: Entry,
    path: PathBuf,
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    open: BTreeMap<u64, Branch>,
    next_id: u64,
    result: Option<Entry>,
    visited: u64,
    current: PathBuf,
}

#[derive(Default)]
struct Pool {
    queue: Mutex<Queue>,
    work: Condvar,
    finished: Condvar,
}

impl Pool {
    fn run(&self, root: &std::path::Path, device: u64, shared: &super::Shared) {
        let mut buf = vec![0; 65536];
        while shared.stopped() == false {
            let mut queue = self.queue.lock().unwrap();
            let Some(Job {
                mut parent,
                mut entry,
                path,
            }) = queue.jobs.pop()
            else {
                if queue.result.is_some() {
                    return;
                }
                drop(
                    self.work
                        .wait_timeout(queue, Duration::from_millis(100))
                        .unwrap(),
                );
                continue;
            };
            drop(queue);
            let listing = bulk::list(root, &path, device, shared, &mut buf);
            if shared.stopped() {
                return;
            }
            let folder = entry.contents();
            folder.items = listing.files;
            folder.errors = listing.errors;
            let mut queue = self.queue.lock().unwrap();
            queue.visited += listing.visited;
            if listing.dirs.is_empty() == false {
                let id = queue.next_id;
                queue.next_id += 1;
                queue.open.insert(
                    id,
                    Branch {
                        parent,
                        entry,
                        remaining: listing.dirs.len(),
                    },
                );
                for child in listing.dirs {
                    queue.jobs.push(Job {
                        parent: Some(id),
                        path: path.join(child.name.as_ref()),
                        entry: child,
                    });
                }
                queue.current = path;
                self.work.notify_all();
                continue;
            }
            // Последний готовый потомок завершает родителя. Сортируем вне блокировки.
            loop {
                drop(queue);
                entry.finish();
                entry.contents().items.shrink_to_fit();
                queue = self.queue.lock().unwrap();
                let Some(id) = parent else {
                    queue.result = Some(entry);
                    self.finished.notify_one();
                    self.work.notify_all();
                    return;
                };
                let branch = queue.open.get_mut(&id).unwrap();
                branch.entry.contents().items.push(entry);
                branch.remaining -= 1;
                if branch.remaining != 0 {
                    break;
                }
                let branch = queue.open.remove(&id).unwrap();
                parent = branch.parent;
                entry = branch.entry;
            }
        }
    }
}

// Идентификатор родителя всегда меньше идентификаторов его детей.
fn preview(mut open: BTreeMap<u64, Branch>) -> Option<Entry> {
    while let Some((_, mut branch)) = open.pop_last() {
        branch.entry.finish();
        if let Some(id) = branch.parent {
            open.get_mut(&id)?.entry.contents().items.push(branch.entry);
        } else {
            return Some(branch.entry);
        }
    }
    None
}

impl Worker {
    pub(super) fn parallel(&mut self, entry: Entry) -> Entry {
        let pool = Pool::default();
        pool.queue.lock().unwrap().jobs.push(Job {
            entry,
            parent: None,
            path: self.root.clone(),
        });
        let root = self.root.clone();
        let device = self.device;
        let shared = self.shared.clone();
        std::thread::scope(|scope| {
            for _ in 0..self.threads {
                scope.spawn(|| pool.run(&root, device, &shared));
            }
            loop {
                if self.stopped() {
                    return Entry::default();
                }
                let queue = pool.queue.lock().unwrap();
                let (queue, _) = pool
                    .finished
                    .wait_timeout_while(queue, Duration::from_millis(350), |q| q.result.is_none())
                    .unwrap();
                self.visited = queue.visited;
                if let Some(result) = queue.result.as_ref() {
                    return result.clone();
                }
                let open = queue.open.clone();
                let current = queue.current.clone();
                drop(queue);
                if let Some(tree) = preview(open) {
                    self.send(tree, Some(current));
                }
            }
        })
    }
}
