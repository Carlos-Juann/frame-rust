//! Fills the picture index in the background, and the grid thumbnails along with it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};

use frame_scene::media_index::{INDEX_FILE_NAME, ImageRecord, MediaIndex, image_dimensions};

use crate::ipc::UiWallpaperItem;
use crate::protocol::load_or_build_thumbnail;

/// The index is written after this many new records, and when the last one arrives.
const SAVE_EVERY: usize = 500;

struct Job {
    norm_key: String,
    key: String,
    path: PathBuf,
    size: u64,
    mtime: u64,
}

#[derive(Default)]
pub(crate) struct Indexer {
    file: PathBuf,
    index: MediaIndex,
    results: Option<Receiver<(String, ImageRecord)>>,
    cancel: Arc<AtomicBool>,
    pending: usize,
    unsaved: usize,
}

fn is_picture(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| {
            ["png", "jpg", "jpeg", "webp", "bmp", "gif"]
                .iter()
                .any(|known| e.eq_ignore_ascii_case(known))
        })
}

impl Indexer {
    /// Pictures still to be read.
    pub(crate) fn pending(&self) -> usize {
        self.pending
    }

    /// Gives each picture in `items` what the index of `folder` knows, without opening it, and
    /// reads in the background those that are new or changed.
    pub(crate) fn refresh(&mut self, folder: &Path, items: &mut [UiWallpaperItem]) {
        self.cancel.store(true, Ordering::Relaxed);
        self.drain(items);
        self.save();
        let file = folder.join(INDEX_FILE_NAME);
        if file != self.file {
            self.index = MediaIndex::load(&file);
            self.file = file;
        }

        let mut jobs = Vec::new();
        for item in items {
            if item.file_size == 0 || !is_picture(&item.path) {
                continue;
            }
            match self
                .index
                .get(&item.norm_key, item.file_size, item.updated_at)
            {
                Some(record) => (item.width, item.height) = (record.width, record.height),
                None => jobs.push(Job {
                    norm_key: item.norm_key.clone(),
                    key: item.key.clone(),
                    path: PathBuf::from(&item.path),
                    size: item.file_size,
                    mtime: item.updated_at,
                }),
            }
        }
        self.start(jobs);
    }

    fn start(&mut self, jobs: Vec<Job>) {
        self.results = None;
        self.pending = 0;
        // Tests must not write thumbnails into the user's cache.
        if jobs.is_empty() || cfg!(test) {
            return;
        }
        self.pending = jobs.len();
        self.cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.results = Some(rx);
        // One core stays free for the window and the wallpaper.
        let threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .saturating_sub(1)
            .clamp(1, 4);
        let queue = Arc::new(Mutex::new(jobs.into_iter()));
        for _ in 0..threads {
            let (queue, tx, cancel) = (Arc::clone(&queue), tx.clone(), Arc::clone(&self.cancel));
            std::thread::spawn(move || {
                while !cancel.load(Ordering::Relaxed) {
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                    let Some(job) = next else { break };
                    let (width, height) = image_dimensions(&job.path).unwrap_or_default();
                    // Ready before the card scrolls into view.
                    let _ = load_or_build_thumbnail(&job.key, &job.path);
                    let record = ImageRecord {
                        size: job.size,
                        mtime: job.mtime,
                        width,
                        height,
                    };
                    if tx.send((job.norm_key, record)).is_err() {
                        break;
                    }
                }
            });
        }
    }

    /// Takes what the background threads read, and returns `(key, width, height)` of the items
    /// that changed.
    pub(crate) fn drain(&mut self, items: &mut [UiWallpaperItem]) -> Vec<(String, u32, u32)> {
        let Some(results) = &self.results else {
            return Vec::new();
        };
        let fresh: HashMap<String, ImageRecord> = results.try_iter().collect();
        if fresh.is_empty() {
            return Vec::new();
        }
        let mut changed = Vec::with_capacity(fresh.len());
        for item in items {
            if let Some(record) = fresh.get(&item.norm_key) {
                (item.width, item.height) = (record.width, record.height);
                changed.push((item.key.clone(), record.width, record.height));
            }
        }
        self.pending = self.pending.saturating_sub(fresh.len());
        self.unsaved += fresh.len();
        for (key, record) in fresh {
            self.index.insert(key, record);
        }
        if self.pending == 0 || self.unsaved >= SAVE_EVERY {
            self.save();
        }
        changed
    }

    pub(crate) fn save(&mut self) {
        if self.unsaved == 0 {
            return;
        }
        if let Err(err) = self.index.save(&self.file) {
            tracing::warn!("the picture index was not saved: {err}");
        }
        self.unsaved = 0;
    }
}
