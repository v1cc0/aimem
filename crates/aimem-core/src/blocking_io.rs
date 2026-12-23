use std::{fs, io, path::Path};

use tokio::runtime::Handle;

// Keep plain library calls usable on executors without a Tokio runtime.
pub(crate) async fn run_blocking<T: Send + 'static>(
    operation: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    match Handle::try_current() {
        Ok(handle) => handle
            .spawn_blocking(operation)
            .await
            .map_err(io::Error::other),
        Err(_) => Ok(operation()),
    }
}

pub(crate) async fn create_dir_all(path: &Path) -> io::Result<()> {
    let path = path.to_path_buf();
    run_blocking(move || fs::create_dir_all(path)).await?
}

pub(crate) async fn read_to_string(path: &Path) -> io::Result<String> {
    let path = path.to_path_buf();
    run_blocking(move || fs::read_to_string(path)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn run_blocking_offloads_under_tokio() -> io::Result<()> {
        let caller = std::thread::current().id();
        let worker = run_blocking(|| std::thread::current().id()).await?;
        assert_ne!(caller, worker);
        Ok(())
    }
}
