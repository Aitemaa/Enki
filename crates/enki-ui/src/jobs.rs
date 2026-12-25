//! Background work: decoding, thumbnails, folder records, dialogs, and exports.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::SystemTime;

use enki_codec::ImageMetadata;
use enki_engine::{SourceImage, WorkingImage};

use crate::state::{Dialog, ThumbImage};

/// Decoded photo ready to edit.
#[derive(Clone)]
pub struct Loaded {
    pub working: WorkingImage,
    pub metadata: ImageMetadata,
    pub is_raw: bool,
    /// The camera's embedded JPEG, shown until the RAW develop finishes.
    pub embedded: bool,
}

/// A photo kept for instant switching; its previews are rebuilt when it opens again.
pub struct Recent {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub source: Arc<SourceImage>,
    pub metadata: ImageMetadata,
    pub is_raw: bool,
}

/// Rating, flag, and edit state of one folder photo.
pub struct Curation {
    pub index: usize,
    pub edited: bool,
    pub rating: u8,
    pub flag: i8,
}

pub enum Done {
    Image {
        ticket: u64,
        result: Result<Box<Loaded>, String>,
    },
    Prefetched {
        path: PathBuf,
        photo: Option<Box<Recent>>,
    },
    PresetThumbs {
        ticket: u64,
        thumbs: Vec<ThumbImage>,
    },
    Curation {
        folder: u64,
        items: Vec<Curation>,
    },
    Thumb {
        folder: u64,
        index: usize,
        thumb: Option<ThumbImage>,
    },
    ExportStep {
        ok: bool,
    },
    ExportFinished {
        message: String,
    },
    Dialog(Dialog, Option<PathBuf>),
    Dropped(Vec<PathBuf>),
    Notice(String),
}

pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Sends results back to the UI thread and wakes its event loop.
#[derive(Clone)]
pub struct Outbox {
    tx: Sender<Done>,
    waker: Option<Waker>,
}

impl Outbox {
    pub fn send(&self, done: Done) {
        let _ = self.tx.send(done);
        if let Some(w) = &self.waker {
            w();
        }
    }
}

static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// Hands freed decode buffers back to the system once the last job ends.
struct Running;

impl Running {
    fn start() -> Self {
        RUNNING.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if RUNNING.fetch_sub(1, Ordering::Relaxed) == 1 {
            trim_heap();
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn trim_heap() {
    unsafe extern "C" {
        fn malloc_trim(pad: usize) -> i32;
    }
    // SAFETY: glibc allows this call from any thread and it takes no pointers.
    unsafe { malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
const fn trim_heap() {}

/// Without a waker (CLI, screenshots, tests) jobs run inline for deterministic results.
pub struct Jobs {
    out: Outbox,
    rx: Receiver<Done>,
}

impl Default for Jobs {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            out: Outbox { tx, waker: None },
            rx,
        }
    }
}

impl Jobs {
    pub fn set_waker(&mut self, waker: Waker) {
        self.out.waker = Some(waker);
    }

    pub fn is_async(&self) -> bool {
        self.out.waker.is_some()
    }

    pub fn outbox(&self) -> Outbox {
        self.out.clone()
    }

    pub fn run(&self, job: impl FnOnce(&Outbox) + Send + 'static) {
        let out = self.out.clone();
        if self.is_async() {
            let spawned = thread::Builder::new()
                .name("enki-job".to_string())
                .spawn(move || {
                    let _running = Running::start();
                    job(&out);
                });
            if spawned.is_err() {
                self.out
                    .send(Done::Notice("The system refused a background task.".into()));
            }
        } else {
            job(&out);
        }
    }

    pub fn next(&self) -> Option<Done> {
        self.rx.try_recv().ok()
    }
}
