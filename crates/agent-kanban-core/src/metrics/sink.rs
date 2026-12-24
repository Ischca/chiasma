use super::record::{Attrs, Key, Label, Record};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const ACTIVE_FILE: &str = "events.jsonl";

#[derive(Clone, Debug)]
pub struct SinkConfig {
    pub dir: PathBuf,
    /// The active file rotates once it would exceed this size.
    pub max_file_bytes: u64,
    /// Total files kept, including the active one (`events.jsonl`, `events.1.jsonl`, ...).
    pub max_files: usize,
    /// Records beyond this many unwritten ones are dropped and counted.
    pub queue_capacity: usize,
    /// How often latency windows and the drop counter are written.
    pub window_interval: Duration,
}

impl SinkConfig {
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            max_file_bytes: 4 * 1024 * 1024,
            max_files: 5,
            queue_capacity: 4096,
            window_interval: Duration::from_secs(60),
        }
    }
}

enum Message {
    Record(Box<Record>),
    Flush(mpsc::Sender<()>),
}

const BUCKET_KEYS: [(u64, Key); 5] = [
    (10, Key::Le10Ms),
    (50, Key::Le50Ms),
    (100, Key::Le100Ms),
    (250, Key::Le250Ms),
    (1000, Key::Le1000Ms),
];

#[derive(Default)]
struct LatencyWindow {
    count: u64,
    total_ms: u64,
    max_ms: u64,
    buckets: [u64; 6],
}

impl LatencyWindow {
    fn add(&mut self, ms: u64) {
        self.count += 1;
        self.total_ms = self.total_ms.saturating_add(ms);
        self.max_ms = self.max_ms.max(ms);
        let idx = BUCKET_KEYS
            .iter()
            .position(|(limit, _)| ms <= *limit)
            .unwrap_or(BUCKET_KEYS.len());
        if let Some(slot) = self.buckets.get_mut(idx) {
            *slot += 1;
        }
    }

    fn into_attrs(self, label: Label) -> Attrs {
        let mut attrs = Attrs::new()
            .with(Key::Route, label)
            .with(Key::Count, self.count)
            .with(Key::TotalMs, self.total_ms)
            .with(Key::MaxMs, self.max_ms);
        for (i, (_, key)) in BUCKET_KEYS.iter().enumerate() {
            attrs.push(*key, self.buckets.get(i).copied().unwrap_or(0));
        }
        attrs.push(Key::Gt1000Ms, self.buckets.get(BUCKET_KEYS.len()).copied().unwrap_or(0));
        attrs
    }
}

type Windows = Mutex<BTreeMap<(&'static str, Label), LatencyWindow>>;

/// Bounded, non-blocking JSONL writer. Callers never wait on disk: a full queue drops the record.
pub struct Sink {
    tx: SyncSender<Message>,
    dropped: Arc<AtomicU64>,
    windows: Arc<Windows>,
}

impl Sink {
    /// Creates the directory and starts the writer thread.
    ///
    /// # Errors
    /// Returns an error when the directory or active file cannot be opened.
    pub fn start(config: &SinkConfig) -> Result<Self, String> {
        fs::create_dir_all(&config.dir).map_err(|e| e.to_string())?;
        let writer = RotatingWriter::open(config)?;
        let (tx, rx) = mpsc::sync_channel::<Message>(config.queue_capacity.max(1));
        let dropped = Arc::new(AtomicU64::new(0));
        let windows: Arc<Windows> = Arc::new(Mutex::new(BTreeMap::new()));
        let state = WriterLoop {
            writer,
            dropped: Arc::clone(&dropped),
            windows: Arc::clone(&windows),
            interval: config.window_interval,
        };
        thread::Builder::new()
            .name("chiasma-metrics".into())
            .spawn(move || state.run(&rx))
            .map_err(|e| e.to_string())?;
        Ok(Self { tx, dropped, windows })
    }

    pub fn record(&self, record: Record) {
        match self.tx.try_send(Message::Record(Box::new(record))) {
            Ok(()) => {}
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn observe_latency(&self, name: &'static str, label: Label, duration: Duration) {
        let ms = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
        let mut windows = crate::lock_or_recover(&self.windows);
        windows.entry((name, label)).or_default().add(ms);
    }

    /// Writes pending windows and waits until everything queued so far is on disk.
    #[must_use]
    pub fn flush_blocking(&self, timeout: Duration) -> bool {
        let (done_tx, done_rx) = mpsc::channel();
        if self.tx.send(Message::Flush(done_tx)).is_err() {
            return false;
        }
        done_rx.recv_timeout(timeout).is_ok()
    }

    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

struct WriterLoop {
    writer: RotatingWriter,
    dropped: Arc<AtomicU64>,
    windows: Arc<Windows>,
    interval: Duration,
}

impl WriterLoop {
    fn run(mut self, rx: &mpsc::Receiver<Message>) {
        loop {
            match rx.recv_timeout(self.interval) {
                Ok(message) => {
                    self.handle(message);
                    while let Ok(next) = rx.try_recv() {
                        self.handle(next);
                    }
                    self.writer.flush();
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.write_windows();
                    self.writer.flush();
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.write_windows();
                    self.writer.flush();
                    return;
                }
            }
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Record(record) => self.writer.write_line(&record.to_json_line()),
            Message::Flush(done) => {
                self.write_windows();
                self.writer.flush();
                let _ = done.send(());
            }
        }
    }

    fn write_windows(&mut self) {
        let taken = std::mem::take(&mut *crate::lock_or_recover(&self.windows));
        for ((name, label), window) in taken {
            if window.count > 0 {
                self.writer
                    .write_line(&Record::event(name, window.into_attrs(label)).to_json_line());
            }
        }
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            let attrs = Attrs::new().with(Key::Dropped, dropped);
            self.writer
                .write_line(&Record::event("metrics.dropped", attrs).to_json_line());
        }
    }
}

struct RotatingWriter {
    dir: PathBuf,
    max_file_bytes: u64,
    max_files: usize,
    file: Option<BufWriter<File>>,
    size: u64,
}

impl RotatingWriter {
    fn open(config: &SinkConfig) -> Result<Self, String> {
        let mut writer = Self {
            dir: config.dir.clone(),
            max_file_bytes: config.max_file_bytes.max(1024),
            max_files: config.max_files.max(1),
            file: None,
            size: 0,
        };
        writer.reopen().map_err(|e| e.to_string())?;
        Ok(writer)
    }

    fn reopen(&mut self) -> std::io::Result<()> {
        let path = self.dir.join(ACTIVE_FILE);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        self.size = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.file = Some(BufWriter::new(file));
        Ok(())
    }

    fn rotated_path(&self, index: usize) -> PathBuf {
        self.dir.join(format!("events.{index}.jsonl"))
    }

    fn rotate(&mut self) {
        self.flush();
        self.file = None;
        if self.max_files <= 1 {
            let _ = fs::remove_file(self.dir.join(ACTIVE_FILE));
        } else {
            let _ = fs::remove_file(self.rotated_path(self.max_files - 1));
            for index in (1..self.max_files - 1).rev() {
                let _ = fs::rename(self.rotated_path(index), self.rotated_path(index + 1));
            }
            let _ = fs::rename(self.dir.join(ACTIVE_FILE), self.rotated_path(1));
        }
        let _ = self.reopen();
    }

    fn write_line(&mut self, line: &str) {
        let len = line.len() as u64 + 1;
        if self.size > 0 && self.size + len > self.max_file_bytes {
            self.rotate();
        }
        if let Some(file) = self.file.as_mut() {
            if file.write_all(line.as_bytes()).and_then(|()| file.write_all(b"\n")).is_ok() {
                self.size += len;
            }
        }
    }

    fn flush(&mut self) {
        if let Some(file) = self.file.as_mut() {
            let _ = file.flush();
        }
    }
}
