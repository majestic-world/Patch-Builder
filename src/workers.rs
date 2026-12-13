//! Scan and Build share a CPU budget, independent of the UI and Rayon's global pool.

use std::sync::LazyLock;
use std::thread;

use rayon::{ThreadPool, ThreadPoolBuildError, ThreadPoolBuilder};
#[cfg(windows)]
use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

use crate::error::BuildError;

static POOL: LazyLock<Result<ThreadPool, ThreadPoolBuildError>> = LazyLock::new(|| {
    let cpus = thread::available_parallelism().map_or(1, usize::from);
    ThreadPoolBuilder::new()
        .num_threads((cpus / 2).clamp(1, 12))
        .thread_name(|index| format!("patch-{index}"))
        .start_handler(|_| {
            #[cfg(windows)]
            // SAFETY: the pseudo-handle refers only to this worker. The thread limit
            // still applies if Windows declines the priority change.
            unsafe {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
        })
        .build()
});

pub fn run<T: Send>(work: impl FnOnce() -> Result<T, BuildError> + Send) -> Result<T, BuildError> {
    let pool = POOL.as_ref().map_err(|error| BuildError::Workers(error.to_string()))?;
    // Nested parallel operations, including BLAKE3's mmap path, inherit this pool.
    pool.install(work)
}
