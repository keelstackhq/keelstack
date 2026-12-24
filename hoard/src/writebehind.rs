//! Write-behind uploads (spec §5, PUT): a PUT is answered once its body is spooled to a local
//! file; background workers upload the spool files to the store, and shutdown drains them.
//!
//! - Bodies are streamed to disk, never held in memory, and length-checked on the way
//!   (`ExactLength`), so only complete artifacts are queued.
//! - Workers upload with [`Store::put`]: an if-not-exists write of the complete envelope.
//!   A worker aborted mid-upload (drain timeout) leaves no object at the key.
//! - Workers respect the [`RateGate`]: while uploads are paused they wait, and a 429 closes
//!   the gate and retries the item after the pause (not counted as `rate_limited`).
//! - A key already queued or uploading is not spooled again (`Duplicate`).
//! - A body that would push the spool past its cap, one arriving after the drain started, or
//!   any body while the spool dir is missing, is handed back (`Declined`) for a synchronous upload.
//! - A GET of a key that is still queued is a miss; Turborepo has the artifact locally.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures::{Stream, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use tracing::warn;

use crate::envelope::Header;
use crate::ratelimit::RateGate;
use crate::redact::redacted;
use crate::server::body::ExactLength;
use crate::stats::Stats;
use crate::store::{PutOutcome, Store, StoreError};

/// Uploads in flight at once.
pub const CONCURRENCY: usize = 8;

/// How long shutdown waits for the queue; what is left is dropped and counted as `put_errors`.
pub const DRAIN_TIMEOUT: Duration = Duration::from_secs(120);

/// Most bytes spooled at once (queued plus uploading). A PUT that would exceed it is
/// uploaded synchronously instead.
pub const SPOOL_CAP: u64 = 2_000_000_000;

/// Write buffer while spooling and read size while uploading from a spool file.
const IO_CHUNK: usize = 1 << 20;

/// `<RUNNER_TEMP or ./.hoard>/hoard-spool-<random>`: a fresh directory per server.
pub fn default_spool_dir() -> PathBuf {
    let name = format!(
        "hoard-spool-{}",
        rand::random::<[u8; 8]>()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    match std::env::var_os("RUNNER_TEMP") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join(name),
        _ => PathBuf::from("./.hoard").join(name),
    }
}

/// What [`WriteBehind::enqueue`] did with a body.
pub enum Enqueued<S> {
    /// Spooled completely; a worker uploads it.
    Spooled,
    /// The key is already queued or uploading; the body was not read.
    Duplicate,
    /// Not queued (spool full, or the queue is draining); the unread body is handed back for
    /// a synchronous upload.
    Declined(S),
}

impl<S> std::fmt::Debug for Enqueued<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Spooled => "Spooled",
            Self::Duplicate => "Duplicate",
            Self::Declined(_) => "Declined",
        })
    }
}

/// Outcome of [`WriteBehind::drain`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DrainReport {
    /// Items this queue uploaded (created) over its lifetime.
    pub uploaded: u64,
    /// Items still queued or uploading when the drain timed out; counted as `put_errors`.
    pub dropped: u64,
}

pub struct WriteBehind {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<Store>,
    stats: Arc<Stats>,
    gate: Arc<RateGate>,
    spool_dir: PathBuf,
    cap: u64,
    permits: Semaphore,
    state: Mutex<State>,
    /// Items reserved and not yet finished (spooling, queued or uploading).
    pending: watch::Sender<u64>,
    uploaded: AtomicU64,
    next_file: AtomicU64,
    warned_full: AtomicBool,
    warned_missing: AtomicBool,
}

#[derive(Default)]
struct State {
    /// Keys queued or uploading.
    keys: HashSet<String>,
    /// Declared sizes of the reserved items.
    spooled_bytes: u64,
    /// Set when the drain starts: new bodies are declined.
    closed: bool,
    /// Upload tasks; taken (and aborted) by a drain that times out, after which no task is
    /// added.
    tasks: Option<JoinSet<()>>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Plain bookkeeping; a panic elsewhere cannot leave it half-updated.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One item from reservation to the end of its upload. Dropping it (finished, failed,
/// aborted, or a PUT handler cancelled mid-spool) removes the spool file and frees the key,
/// the spool bytes and the pending slot.
struct Reservation {
    inner: Arc<Inner>,
    key: String,
    size: u64,
    path: PathBuf,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.path)
            && e.kind() != io::ErrorKind::NotFound
        {
            warn!(path = %self.path.display(), error = %e, "cannot remove spool file");
        }
        let mut st = self.inner.lock();
        st.keys.remove(&self.key);
        st.spooled_bytes -= self.size;
        drop(st);
        self.inner.pending.send_modify(|n| *n -= 1);
    }
}

enum Reserve {
    Ok(Reservation),
    Duplicate,
    Declined,
}

impl WriteBehind {
    /// A queue that spools into `spool_dir` (the caller creates it; [`Self::drain`] removes it)
    /// and uploads at most `concurrency` items at once. Workers update `stats` and obey
    /// `gate`, shared with the request handlers.
    pub fn new(
        store: Arc<Store>,
        stats: Arc<Stats>,
        gate: Arc<RateGate>,
        spool_dir: PathBuf,
        concurrency: usize,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                stats,
                gate,
                spool_dir,
                cap: SPOOL_CAP,
                permits: Semaphore::new(concurrency.max(1)),
                state: Mutex::new(State {
                    tasks: Some(JoinSet::new()),
                    ..State::default()
                }),
                pending: watch::Sender::new(0),
                uploaded: AtomicU64::new(0),
                next_file: AtomicU64::new(0),
                warned_full: AtomicBool::new(false),
                warned_missing: AtomicBool::new(false),
            }),
        }
    }

    /// Replaces the spool cap ([`SPOOL_CAP`]); call before the first enqueue (tests).
    pub fn with_spool_cap(mut self, cap: u64) -> Self {
        Arc::get_mut(&mut self.inner)
            .expect("with_spool_cap before the queue is shared")
            .cap = cap;
        self
    }

    pub fn spool_dir(&self) -> &Path {
        &self.inner.spool_dir
    }

    /// Admission. `closed` is read and `pending` bumped under the state lock, and the drain
    /// sets `closed` under the same lock, so once the drain is waiting no new item can slip in.
    fn reserve(&self, key: &str, size: u64) -> Reserve {
        let inner = &self.inner;
        // The dir is created at startup; if it is gone, upload synchronously.
        if !inner.spool_dir.is_dir() {
            if !inner.warned_missing.swap(true, Ordering::Relaxed) {
                warn!(
                    path = %inner.spool_dir.display(),
                    "write-behind spool dir is missing; uploading PUTs synchronously"
                );
            }
            return Reserve::Declined;
        }
        let mut st = inner.lock();
        if st.closed {
            return Reserve::Declined;
        }
        if st.keys.contains(key) {
            return Reserve::Duplicate;
        }
        if st.spooled_bytes.saturating_add(size) > inner.cap {
            drop(st);
            if !inner.warned_full.swap(true, Ordering::Relaxed) {
                warn!(
                    cap = inner.cap,
                    "write-behind spool is full; uploading the PUTs that do not fit synchronously"
                );
            }
            return Reserve::Declined;
        }
        st.keys.insert(key.to_owned());
        st.spooled_bytes += size;
        inner.pending.send_modify(|n| *n += 1);
        drop(st);
        let n = inner.next_file.fetch_add(1, Ordering::Relaxed);
        Reserve::Ok(Reservation {
            inner: inner.clone(),
            key: key.to_owned(),
            size,
            path: inner.spool_dir.join(format!("{n}.spool")),
        })
    }

    /// Spools `body` to a file and queues its upload; returns once the body is on disk and is
    /// exactly `header.size` bytes long. An error (disk full, a short or long body, the queue
    /// aborted by a drain) leaves no spool file and nothing queued.
    pub async fn enqueue<S>(&self, key: String, header: Header, body: S) -> io::Result<Enqueued<S>>
    where
        S: Stream<Item = io::Result<Bytes>> + Send + Unpin,
    {
        let res = match self.reserve(&key, header.size) {
            Reserve::Ok(r) => r,
            Reserve::Duplicate => return Ok(Enqueued::Duplicate),
            Reserve::Declined => return Ok(Enqueued::Declined(body)),
        };
        spool(&res.path, ExactLength::new(body, header.size)).await?;
        let mut st = self.inner.lock();
        let Some(tasks) = st.tasks.as_mut() else {
            return Err(io::Error::other("the upload queue was dropped at shutdown"));
        };
        // Reap finished tasks so the set does not grow with the run.
        while tasks.try_join_next().is_some() {}
        tasks.spawn(upload(res, header));
        Ok(Enqueued::Spooled)
    }

    /// Stops accepting bodies and waits up to `timeout` for every queued upload. Uploads still
    /// running then are aborted (no object is left at their keys) and counted as `put_errors`.
    /// Removes the spool directory.
    pub async fn drain(&self, timeout: Duration) -> DrainReport {
        let inner = &self.inner;
        inner.lock().closed = true;
        let mut pending = inner.pending.subscribe();
        let finished = tokio::time::timeout(timeout, pending.wait_for(|n| *n == 0))
            .await
            .is_ok();
        let mut dropped = 0;
        if !finished {
            let tasks = inner.lock().tasks.take();
            if let Some(mut tasks) = tasks {
                tasks.abort_all();
                while let Some(r) = tasks.join_next().await {
                    if r.is_err_and(|e| e.is_cancelled()) {
                        dropped += 1;
                    }
                }
            }
            if dropped > 0 {
                inner.stats.put_errors.fetch_add(dropped, Ordering::Relaxed);
                warn!(
                    dropped,
                    "upload queue did not drain within {}s: {dropped} uploads dropped",
                    timeout.as_secs_f32()
                );
            }
        }
        match std::fs::remove_dir_all(&inner.spool_dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                warn!(path = %inner.spool_dir.display(), error = %e, "cannot remove spool dir")
            }
        }
        DrainReport {
            uploaded: inner.uploaded.load(Ordering::Relaxed),
            dropped,
        }
    }
}

/// Streams `body` into a new file at `path`. On error the caller's reservation removes it.
pub(crate) async fn spool<S>(path: &Path, mut body: S) -> io::Result<()>
where
    S: Stream<Item = io::Result<Bytes>> + Unpin,
{
    let file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await?;
    let mut w = tokio::io::BufWriter::with_capacity(IO_CHUNK, file);
    while let Some(chunk) = body.next().await {
        w.write_all(&chunk?).await?;
    }
    w.flush().await?;
    w.into_inner().shutdown().await
}

/// The spool file as a body stream of at most [`IO_CHUNK`]-byte chunks.
fn file_stream(file: tokio::fs::File) -> impl Stream<Item = io::Result<Bytes>> + Send + Unpin {
    Box::pin(futures::stream::try_unfold(file, |mut f| async move {
        let mut buf = vec![0u8; IO_CHUNK];
        let n = f.read(&mut buf).await?;
        if n == 0 {
            return Ok(None);
        }
        buf.truncate(n);
        Ok(Some((Bytes::from(buf), f)))
    }))
}

/// One worker run: wait for a permit and an open rate gate, upload, count the outcome. A
/// rate limit closes the gate and the item is retried once it opens.
async fn upload(res: Reservation, header: Header) {
    let inner = res.inner.clone();
    let Ok(_permit) = inner.permits.acquire().await else {
        return;
    };
    let stats = &inner.stats;
    loop {
        loop {
            let wait = inner.gate.remaining_pause(Instant::now());
            if wait.is_zero() {
                break;
            }
            tokio::time::sleep(wait).await;
        }
        let file = match tokio::fs::File::open(&res.path).await {
            Ok(f) => f,
            Err(e) => {
                warn!(key = %res.key, error = %e, "write-behind: cannot open the spool file, not cached");
                stats.put_errors.fetch_add(1, Ordering::Relaxed);
                return;
            }
        };
        let body = ExactLength::new(file_stream(file), header.size);
        match inner.store.put(&res.key, &header, body).await {
            Ok(PutOutcome::Created) => {
                stats.puts.fetch_add(1, Ordering::Relaxed);
                stats.bytes_up.fetch_add(header.size, Ordering::Relaxed);
                inner.uploaded.fetch_add(1, Ordering::Relaxed);
            }
            Ok(PutOutcome::AlreadyExists) => {
                stats.put_skipped_existing.fetch_add(1, Ordering::Relaxed);
            }
            // Not counted as `rate_limited` (that counts PUTs skipped by the handler): the item
            // is retried, and one that never gets through ends as dropped (`put_errors`).
            Err(StoreError::RateLimited { retry_after }) => {
                stats.throttled.fetch_add(1, Ordering::Relaxed);
                inner.gate.on_rate_limited(Instant::now(), retry_after);
                continue;
            }
            Err(e) => {
                warn!(key = %res.key, error = %redacted(&e), "write-behind: storage error, not cached");
                stats.put_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
        return;
    }
}

/// A spool dir without a lock file (or an orphaned lock file) older than this is nobody's:
/// longer than any CI job.
const STALE_SPOOL_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// `.<dir>.lock`, next to the spool dir (hidden, so it is not taken for one): the drain
/// removes the dir, not the lock.
fn lock_path(dir: &Path) -> PathBuf {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    dir.with_file_name(format!(".{name}.lock"))
}

/// Held while a process uses a spool dir. The OS releases the lock when the process dies,
/// whatever its pid is reused for.
pub struct SpoolLock {
    _file: std::fs::File,
    dir: PathBuf,
}

impl Drop for SpoolLock {
    fn drop(&mut self) {
        // A dir that was not drained keeps its (now free) lock file: the next sweep takes both.
        if !self.dir.exists() {
            let _ = std::fs::remove_file(lock_path(&self.dir));
        }
    }
}

/// Claims `dir` for this process; call before creating it, so [`sweep_spools`] never sees
/// it unclaimed.
pub fn lock_spool(dir: &Path) -> io::Result<SpoolLock> {
    let path = lock_path(dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create_new(&path)?;
    if let Err(e) = file.try_lock() {
        // No lock on this filesystem: without the file the dir is only swept by age.
        let _ = std::fs::remove_file(&path);
        return Err(e.into());
    }
    Ok(SpoolLock {
        _file: file,
        dir: dir.to_path_buf(),
    })
}

/// `hoard-spool-<16 hex>`, the names [`default_spool_dir`] makes.
fn is_spool_name(name: &str) -> bool {
    name.strip_prefix("hoard-spool-")
        .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn older_than(path: &Path, age: Duration) -> bool {
    std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|a| a > age)
}

/// Removes the spool dirs under `root` that no live process owns: those whose lock is free,
/// and old ones without a lock file. Errors only cost disk space: they are warnings.
pub fn sweep_spools(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let path = entry.path();
        let stem = name.strip_prefix('.').and_then(|n| n.strip_suffix(".lock"));
        let removed = match stem {
            Some(stem) if is_spool_name(stem) => {
                // A lock file whose dir exists is handled with the dir; a young one may be
                // a server that is about to create its dir.
                if root.join(stem).exists() || !older_than(&path, STALE_SPOOL_AGE) {
                    continue;
                }
                std::fs::remove_file(&path)
            }
            None if is_spool_name(name) && entry.file_type().is_ok_and(|t| t.is_dir()) => {
                let lock = lock_path(&path);
                match std::fs::File::options().read(true).write(true).open(&lock) {
                    Ok(file) => match file.try_lock() {
                        Ok(()) => std::fs::remove_dir_all(&path)
                            .and_then(|()| std::fs::remove_file(&lock)),
                        Err(std::fs::TryLockError::WouldBlock) => continue,
                        Err(e) => Err(e.into()),
                    },
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        if !older_than(&path, STALE_SPOOL_AGE) {
                            continue;
                        }
                        std::fs::remove_dir_all(&path)
                    }
                    Err(e) => Err(e),
                }
            }
            _ => continue,
        };
        if let Err(e) = removed
            && e.kind() != io::ErrorKind::NotFound
        {
            warn!(path = %path.display(), error = %e, "cannot remove a stale spool entry");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::time::SystemTime;

    fn spool_dir(root: &Path, hex: char) -> PathBuf {
        let d = root.join(format!("hoard-spool-{}", hex.to_string().repeat(16)));
        fs::create_dir(&d).unwrap();
        fs::write(d.join("0.spool"), b"x").unwrap();
        d
    }

    fn age(p: &Path) {
        let then = SystemTime::now() - Duration::from_secs(8 * 24 * 3600);
        File::open(p).unwrap().set_modified(then).unwrap();
    }

    /// A held lock protects a spool dir however old it is; a released one frees it at once.
    #[test]
    fn sweep_removes_only_dirs_without_a_live_owner() {
        let root = tempfile::tempdir().unwrap();
        let live = root.path().join("hoard-spool-aaaaaaaaaaaaaaaa");
        let dead = root.path().join("hoard-spool-bbbbbbbbbbbbbbbb");
        let lock = lock_spool(&live).unwrap();
        spool_dir(root.path(), 'a');
        age(&live);
        let gone = lock_spool(&dead).unwrap();
        spool_dir(root.path(), 'b');
        drop(gone); // the owner ends without draining
        sweep_spools(root.path());
        assert!(live.join("0.spool").exists());
        assert!(!dead.exists());
        assert!(!lock_path(&dead).exists());
        drop(lock);
        sweep_spools(root.path());
        assert!(!live.exists());
    }

    /// Dirs without a lock file (older versions) go only when old; other names never.
    #[test]
    fn sweep_keeps_young_unlocked_dirs_and_foreign_names() {
        let root = tempfile::tempdir().unwrap();
        let young = spool_dir(root.path(), 'c');
        let old = spool_dir(root.path(), 'd');
        let foreign = root.path().join("hoard-spool-mine");
        fs::create_dir(&foreign).unwrap();
        age(&old);
        age(&foreign);
        sweep_spools(root.path());
        assert!(young.exists() && foreign.exists());
        assert!(!old.exists());
    }

    /// A drained (removed) spool dir takes its lock file with it.
    #[test]
    fn a_drained_spool_leaves_no_lock_file() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("hoard-spool-eeeeeeeeeeeeeeee");
        drop(lock_spool(&dir).unwrap());
        assert!(!lock_path(&dir).exists());
    }
}
