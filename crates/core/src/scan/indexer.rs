//! Background indexing: one coordinator thread owns the write connection,
//! a rayon pool does the heavy work, and a file watcher triggers rescans.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};

use super::diff::diff;
use super::walk::walk;
use super::{Job, JobResult, process};
use crate::db::{Db, Root};
use crate::mesh::Format;
use crate::thumbs::ThumbCache;

/// Upper bound on file bytes held in memory by workers at once.
const MEMORY_BUDGET: u64 = 1536 * 1024 * 1024;
/// How often the UI hears about progress while work is ongoing.
const NOTIFY_INTERVAL: Duration = Duration::from_millis(250);
const WATCH_DEBOUNCE: Duration = Duration::from_millis(1500);
/// Focus-triggered rescans are skipped if a full scan happened this recently.
const RESCAN_MIN_INTERVAL: Duration = Duration::from_secs(30);
const MISSING_RETENTION_SECS: i64 = 30 * 24 * 3600;
/// How long models just written are waited for, to group them once indexed.
const GROUP_WAIT: Duration = Duration::from_secs(60);

/// How the indexer reports back. Implemented by the Tauri shell.
pub trait Events: Send + Sync + 'static {
    fn progress(&self, done: usize, total: usize);
    fn models_changed(&self);
}

enum Msg {
    ScanRoot(i64),
    ScanAll { only_if_stale: bool },
    RootRemoved(i64),
    FsChanged(Vec<PathBuf>),
    Group(String, Vec<PathBuf>),
    Done(JobResult),
}

#[derive(Clone)]
pub struct Indexer {
    tx: Sender<Msg>,
}

impl Indexer {
    /// Starts the coordinator thread and an initial scan of every root.
    pub fn start(db_path: &Path, thumbs: ThumbCache, events: Arc<dyn Events>) -> crate::db::Result<Indexer> {
        let db = Db::open(db_path)?;
        db.requeue_stale()?;
        db.purge_missing(MISSING_RETENTION_SECS)?;
        let reader = Arc::new(Mutex::new(Db::open(db_path)?));

        let (tx, rx) = mpsc::channel();
        let watch_tx = tx.clone();
        let watcher = new_debouncer(WATCH_DEBOUNCE, None, move |res: DebounceEventResult| {
            let Ok(events) = res else { return };
            let paths: Vec<PathBuf> = events
                .into_iter()
                .filter(|e| !e.kind.is_access())
                .flat_map(|e| e.event.paths)
                .collect();
            if !paths.is_empty() {
                let _ = watch_tx.send(Msg::FsChanged(paths));
            }
        })
        .map_err(|e| eprintln!("file watching unavailable: {e}"))
        .ok();

        let workers = thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1).max(1));
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers)
            .thread_name(|i| format!("omo-worker-{i}"))
            .build()
            .expect("failed to start worker threads");

        let mut state = State {
            db,
            reader,
            thumbs,
            events,
            pool,
            budget: Arc::new(Budget::new(MEMORY_BUDGET)),
            tx: tx.clone(),
            watcher,
            watched: HashMap::new(),
            in_flight: HashMap::new(),
            done: 0,
            total: 0,
            changed: false,
            last_notify: Instant::now(),
            last_full_scan: None,
            groups: Vec::new(),
        };
        thread::Builder::new()
            .name("omo-indexer".into())
            .spawn(move || state.run(rx))
            .expect("failed to start indexer thread");

        tx.send(Msg::ScanAll { only_if_stale: false }).ok();
        Ok(Indexer { tx })
    }

    pub fn scan_root(&self, root_id: i64) {
        self.tx.send(Msg::ScanRoot(root_id)).ok();
    }

    pub fn scan_all(&self) {
        self.tx.send(Msg::ScanAll { only_if_stale: false }).ok();
    }

    /// Rescans everything unless a full scan ran in the last few seconds.
    pub fn scan_all_if_stale(&self) {
        self.tx.send(Msg::ScanAll { only_if_stale: true }).ok();
    }

    /// Groups the models at `paths` under `name` once they are indexed (models the
    /// app just wrote, such as the pieces of a cut model); nothing happens if they
    /// are not in a root.
    pub fn group_when_indexed(&self, name: String, paths: Vec<PathBuf>) {
        self.tx.send(Msg::Group(name, paths)).ok();
    }

    /// Call after the root's rows were deleted, to stop watching it.
    pub fn root_removed(&self, root_id: i64) {
        self.tx.send(Msg::RootRemoved(root_id)).ok();
    }
}

struct State {
    db: Db,
    /// Separate connection for workers' lookups of already-known content.
    reader: Arc<Mutex<Db>>,
    thumbs: ThumbCache,
    events: Arc<dyn Events>,
    pool: rayon::ThreadPool,
    budget: Arc<Budget>,
    tx: Sender<Msg>,
    watcher: Option<Debouncer<RecommendedWatcher, RecommendedCache>>,
    watched: HashMap<i64, PathBuf>,
    /// file id → (size, mtime) of the job in flight, to avoid queueing twice.
    in_flight: HashMap<i64, (i64, i64)>,
    done: usize,
    total: usize,
    changed: bool,
    last_notify: Instant,
    last_full_scan: Option<Instant>,
    /// Models to group once they are indexed: the group's name, their paths and
    /// when they were asked for.
    groups: Vec<(String, Vec<PathBuf>, Instant)>,
}

impl State {
    fn run(&mut self, rx: Receiver<Msg>) {
        loop {
            let first = match rx.recv_timeout(NOTIFY_INTERVAL) {
                Ok(msg) => Some(msg),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // Handle everything already queued in one go: results are written
            // in a single transaction and repeated scan requests collapse.
            let mut results = Vec::new();
            let mut dirty = BTreeSet::new();
            let mut scan_all = false;
            for msg in first.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                match msg {
                    Msg::Done(r) => results.push(r),
                    Msg::ScanRoot(id) => {
                        dirty.insert(id);
                    }
                    Msg::ScanAll { only_if_stale } => {
                        let stale = self
                            .last_full_scan
                            .is_none_or(|t| t.elapsed() > RESCAN_MIN_INTERVAL);
                        scan_all |= !only_if_stale || stale;
                    }
                    Msg::RootRemoved(id) => self.unwatch(id),
                    Msg::FsChanged(paths) => dirty.extend(self.roots_for(&paths)),
                    Msg::Group(name, paths) => {
                        dirty.extend(self.roots_for(&paths));
                        self.groups.push((name, paths, Instant::now()));
                    }
                }
            }

            if !results.is_empty() {
                self.store(results);
            }
            if scan_all {
                self.last_full_scan = Some(Instant::now());
                match self.db.roots() {
                    Ok(roots) => dirty.extend(roots.iter().map(|r| r.id)),
                    Err(e) => eprintln!("cannot list roots: {e}"),
                }
            }
            for id in dirty {
                if let Err(e) = self.scan(id) {
                    eprintln!("scan of root {id} failed: {e}");
                }
            }
            if !self.groups.is_empty() {
                self.group_indexed();
            }
            self.notify();
        }
    }

    fn scan(&mut self, root_id: i64) -> crate::db::Result<()> {
        let Some(root) = self.db.root(root_id)? else {
            return Ok(());
        };
        self.watch(&root);
        let found = match walk(Path::new(&root.path)) {
            Ok(found) => found,
            // Unavailable (e.g. unplugged drive): keep the index as it is.
            Err(e) => {
                eprintln!("cannot read {}: {e}", root.path);
                return Ok(());
            }
        };
        let diff = diff(&self.db.known_files(root_id)?, found);
        if diff.is_empty() {
            return Ok(());
        }
        let jobs = self.db.apply_scan(&root, &diff)?;
        self.changed = true;
        for job in jobs {
            if self.in_flight.get(&job.file_id) != Some(&(job.size, job.mtime_ns)) {
                self.in_flight.insert(job.file_id, (job.size, job.mtime_ns));
                self.total += 1;
                self.dispatch(job);
            }
        }
        Ok(())
    }

    /// Makes the groups whose models are all indexed by now; drops those waited for too long.
    fn group_indexed(&mut self) {
        let waiting = std::mem::take(&mut self.groups);
        for (name, paths, since) in waiting {
            let ids: Option<Vec<i64>> = paths.iter().map(|p| self.db.file_at(p).ok().flatten()).collect();
            match ids {
                Some(ids) => match self.db.create_group(&name, &ids) {
                    Ok(_) => self.changed = true,
                    Err(e) => eprintln!("cannot group {name}: {e}"),
                },
                None if since.elapsed() < GROUP_WAIT => self.groups.push((name, paths, since)),
                None => {}
            }
        }
    }

    fn dispatch(&self, job: Job) {
        let reader = Arc::clone(&self.reader);
        let thumbs = self.thumbs.clone();
        let budget = Arc::clone(&self.budget);
        let tx = self.tx.clone();
        self.pool.spawn(move || {
            let _permit = budget.acquire(memory_cost(&job));
            let known = |hash: &[u8; 32]| reader.lock().ok()?.mesh_meta(hash).ok().flatten();
            let result = process(&job, known, &thumbs);
            let _ = tx.send(Msg::Done(result));
        });
    }

    fn store(&mut self, results: Vec<JobResult>) {
        for r in &results {
            if self.in_flight.get(&r.file_id) == Some(&(r.size, r.mtime_ns)) {
                self.in_flight.remove(&r.file_id);
            }
        }
        self.done += results.len();
        if let Err(e) = self.db.apply_results(&results) {
            eprintln!("cannot store results: {e}");
        }
        self.changed = true;
    }

    /// Sends throttled progress and change notifications.
    fn notify(&mut self) {
        let idle = self.in_flight.is_empty();
        if !idle && self.last_notify.elapsed() < NOTIFY_INTERVAL {
            return;
        }
        if self.total > 0 {
            self.events.progress(self.done.min(self.total), self.total);
        }
        if self.changed {
            self.events.models_changed();
            self.changed = false;
        }
        if idle {
            self.done = 0;
            self.total = 0;
        }
        self.last_notify = Instant::now();
    }

    fn watch(&mut self, root: &Root) {
        if self.watched.contains_key(&root.id) {
            return;
        }
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        let path = PathBuf::from(&root.path);
        match watcher.watch(&path, RecursiveMode::Recursive) {
            Ok(()) => {
                self.watched.insert(root.id, path);
            }
            Err(e) => eprintln!("cannot watch {}: {e}", root.path),
        }
    }

    fn unwatch(&mut self, root_id: i64) {
        if let (Some(path), Some(watcher)) = (self.watched.remove(&root_id), self.watcher.as_mut()) {
            let _ = watcher.unwatch(&path);
        }
    }

    /// Roots affected by changed paths. Paths reported in an unexpected form
    /// (symlinks, case differences) fall back to rescanning every watched root.
    fn roots_for(&self, paths: &[PathBuf]) -> HashSet<i64> {
        let mut out = HashSet::new();
        for p in paths {
            let before = out.len();
            out.extend(
                self.watched
                    .iter()
                    .filter(|(_, root)| p.starts_with(root))
                    .map(|(id, _)| *id),
            );
            if out.len() == before {
                return self.watched.keys().copied().collect();
            }
        }
        out
    }
}

/// Rough peak memory of processing a file, relative to its size on disk.
fn memory_cost(job: &Job) -> u64 {
    let size = job.size.max(0) as u64;
    match job.format {
        Format::Stl => size,
        // Compressed XML expands into vertex arrays and a triangle soup.
        Format::ThreeMf => size * 6,
        // Text becomes a vertex array plus a triangle soup a bit larger than the file.
        Format::Obj => size * 3,
        // Indexed vertices expand into a triangle soup about twice the file size.
        Format::Ctp => size * 3,
        // Possibly zstd-compressed, then indexed meshes expanded into a triangle soup.
        Format::Blend => size * 10,
    }
}

/// Counting semaphore over bytes. A single request larger than the whole budget
/// is clamped so it can still run, alone.
struct Budget {
    cap: u64,
    used: Mutex<u64>,
    freed: Condvar,
}

struct Permit<'a> {
    budget: &'a Budget,
    amount: u64,
}

impl Budget {
    fn new(cap: u64) -> Budget {
        Budget {
            cap,
            used: Mutex::new(0),
            freed: Condvar::new(),
        }
    }

    fn acquire(&self, amount: u64) -> Permit<'_> {
        let amount = amount.min(self.cap);
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        while *used + amount > self.cap {
            used = self.freed.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        *used += amount;
        Permit { budget: self, amount }
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut used = self.budget.used.lock().unwrap_or_else(|e| e.into_inner());
        *used -= self.amount;
        self.budget.freed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::ModelQuery;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn budget_blocks_until_memory_is_released() {
        let budget = Arc::new(Budget::new(100));
        let first = budget.acquire(70);
        let b = Arc::clone(&budget);
        let waiter = thread::spawn(move || {
            let _p = b.acquire(50);
        });
        thread::sleep(Duration::from_millis(50));
        assert!(!waiter.is_finished());
        drop(first);
        waiter.join().unwrap();
        // Oversized requests are clamped instead of waiting forever.
        drop(budget.acquire(10_000));
    }

    #[derive(Default)]
    struct Recorder {
        changes: AtomicUsize,
    }

    impl Events for Recorder {
        fn progress(&self, _: usize, _: usize) {}
        fn models_changed(&self) {
            self.changes.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn indexes_a_folder_end_to_end() {
        let dir = std::env::temp_dir().join(format!("omo-indexer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let models = dir.join("models");
        fs::create_dir_all(models.join("sub")).unwrap();
        let stl = "solid t\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendsolid\n";
        fs::write(models.join("a.stl"), stl).unwrap();
        fs::write(models.join("sub/b.stl"), "broken").unwrap();
        crate::archive::tests::write_zip(&models.join("sub/pack.zip"), &[("c.stl", stl.as_bytes())]);

        let db_path = dir.join("index.sqlite");
        let root = Db::open(&db_path)
            .unwrap()
            .add_root(models.to_str().unwrap())
            .unwrap();
        let events = Arc::new(Recorder::default());
        let _indexer = Indexer::start(
            &db_path,
            ThumbCache::new(&dir.join("thumbs")).unwrap(),
            events.clone(),
        )
        .unwrap();

        let reader = Db::open(&db_path).unwrap();
        let q = ModelQuery {
            root_id: Some(root.id),
            limit: 10,
            ..Default::default()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        let page = loop {
            let page = reader.query_models(&q).unwrap();
            if page.total == 3 && page.items.iter().all(|m| m.status != "pending") {
                break page;
            }
            assert!(Instant::now() < deadline, "indexing did not finish: {page:?}");
            thread::sleep(Duration::from_millis(20));
        };
        let status: Vec<_> = page
            .items
            .iter()
            .map(|m| (m.name.as_str(), m.status, m.has_thumb, m.archive.as_deref()))
            .collect();
        assert_eq!(
            status,
            [
                ("a.stl", "ok", true, None),
                ("b.stl", "error", false, None),
                ("c.stl", "ok", true, Some("sub/pack.zip")),
            ]
        );
        assert_eq!(
            page.items[2].copies, 2,
            "the copy inside the archive is a duplicate"
        );
        // Notified at least once; give the throttled notification time to land.
        thread::sleep(NOTIFY_INTERVAL * 2);
        assert!(events.changes.load(Ordering::SeqCst) > 0);

        // Models the app writes are grouped once indexed.
        let pieces = [models.join("a part 1.stl"), models.join("a part 2.stl")];
        for p in &pieces {
            fs::write(p, stl).unwrap();
        }
        _indexer.group_when_indexed("a".into(), pieces.to_vec());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let groups = reader.groups().unwrap();
            if groups.iter().any(|g| g.name == "a" && g.count == 2) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the pieces were not grouped: {groups:?}"
            );
            thread::sleep(Duration::from_millis(20));
        }
        // Best effort: the indexer thread keeps the database open for the rest of
        // the process, and Windows refuses to delete open files.
        let _ = fs::remove_dir_all(&dir);
    }
}
