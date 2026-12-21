use rustx_common::app::SelfPipe;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};

#[derive(Clone)]
pub struct Progress {
    pub label: &'static str,
    pub total: usize,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
}

impl Progress {
    pub fn new(label: &'static str, total: usize) -> Self {
        Self {
            label,
            total,
            done: Arc::default(),
            cancel: Arc::default(),
        }
    }
    pub fn count(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn advance(&self, pipe: &SelfPipe) {
        self.done.fetch_add(1, Ordering::Relaxed);
        pipe.wake();
    }
}

pub fn run_batch<T>(
    items: Vec<T>,
    progress: &Progress,
    pipe: &SelfPipe,
    mut work: impl FnMut(&T) -> Result<(), String>,
) -> (Vec<T>, Vec<String>) {
    let mut completed = Vec::new();
    let mut errors = Vec::new();
    let mut omitted = 0;
    for item in items {
        if progress.cancelled() {
            break;
        }
        match work(&item) {
            Ok(()) => completed.push(item),
            Err(error) if progress.cancelled() && error == "Cancelled" => break,
            // Cancellation can race a real error, including failure to
            // clean up the source after a cross-device move was published.
            Err(error) if errors.len() < 5 => errors.push(error),
            Err(_) => omitted += 1,
        }
        progress.advance(pipe);
    }
    if omitted > 0 {
        errors.push(format!("{omitted} more errors"));
    }
    (completed, errors)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_stops_batch_at_item_boundary() {
        let progress = Progress::new("Copying", 3);
        let (finished, errors) =
            run_batch(vec![1, 2, 3], &progress, &SelfPipe::new().unwrap(), |_| {
                progress.cancel();
                Ok(())
            });
        assert_eq!(finished, [1]);
        assert_eq!(progress.count(), 1);
        assert!(errors.is_empty());
    }

    #[test]
    fn cancellation_does_not_hide_cleanup_errors() {
        let progress = Progress::new("Moving", 2);
        let (finished, errors) =
            run_batch(vec![1, 2], &progress, &SelfPipe::new().unwrap(), |_| {
                progress.cancel();
                Err("Source cleanup failed".into())
            });
        assert!(finished.is_empty());
        assert_eq!(errors, ["Source cleanup failed"]);
        assert_eq!(progress.count(), 1);
    }
}
