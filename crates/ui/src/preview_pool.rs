//! A few threads that answer preview requests, so that decoding a large picture never holds up
//! the window.

use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

type Job = Box<dyn FnOnce() + Send>;

static QUEUE: Mutex<Vec<Job>> = Mutex::new(Vec::new());
static QUEUED: Condvar = Condvar::new();
static STARTED: OnceLock<()> = OnceLock::new();

/// Runs `job` on a worker. The newest is taken first: it is what is on screen now.
pub(crate) fn run(job: impl FnOnce() + Send + 'static) {
    STARTED.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map_or(2, usize::from)
            .clamp(2, 6);
        for _ in 0..threads {
            std::thread::spawn(work);
        }
    });
    QUEUE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Box::new(job));
    QUEUED.notify_one();
}

fn work() {
    loop {
        let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
        while queue.is_empty() {
            queue = QUEUED.wait(queue).unwrap_or_else(PoisonError::into_inner);
        }
        let job = queue.pop();
        drop(queue);
        if let Some(job) = job {
            job();
        }
    }
}
