//! Coalesce read-only UI requests (e.g. navigating through photos).
use crate::app::SelfPipe;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

struct State<I, O> {
    pending: Option<I>,
    result: Option<O>,
    discard: bool,
    closed: bool,
}

/// One running job and at most one queued request. Submitting a request
/// invalidates even an unread result for the same file. Drop joins the worker
/// so any child process or temporary directory has time to be cleaned up.
pub struct LatestWorker<I, O> {
    shared: Arc<(Mutex<State<I, O>>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl<I: Send + 'static, O: Send + 'static> LatestWorker<I, O> {
    pub fn new(pipe: SelfPipe, run: impl Fn(I) -> O + Send + 'static) -> Self {
        let state = State {
            pending: None,
            result: None,
            discard: false,
            closed: false,
        };
        let shared = Arc::new((Mutex::new(state), Condvar::new()));
        let worker = shared.clone();
        let handle = thread::spawn(move || {
            let (lock, ready) = &*worker;
            loop {
                let mut state = lock.lock().unwrap();
                while state.pending.is_none() && !state.closed {
                    state = ready.wait(state).unwrap();
                }
                if state.closed {
                    break;
                }
                let input = state.pending.take().unwrap();
                state.discard = false;
                drop(state);
                let output = run(input);
                let mut state = lock.lock().unwrap();
                if !state.discard && !state.closed {
                    state.result = Some(output);
                    pipe.wake();
                }
            }
        });
        Self {
            shared,
            handle: Some(handle),
        }
    }

    pub fn submit(&self, input: I) {
        let mut state = self.shared.0.lock().unwrap();
        state.pending = Some(input);
        state.result = None;
        state.discard = true;
        self.shared.1.notify_one();
    }

    pub fn cancel(&self) {
        let mut state = self.shared.0.lock().unwrap();
        state.pending = None;
        state.result = None;
        state.discard = true;
    }

    pub fn take(&self) -> Option<O> {
        self.shared.0.lock().unwrap().result.take()
    }
}

impl<I, O> Drop for LatestWorker<I, O> {
    fn drop(&mut self) {
        self.shared.0.lock().unwrap().closed = true;
        self.shared.1.notify_one();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn skips_superseded_work_and_discards_stale_results() {
        let (started, calls) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let pipe = SelfPipe::new().unwrap();
        let worker = LatestWorker::new(pipe.clone(), move |n| {
            started.send(n).unwrap();
            if n == 1 {
                gate.recv().unwrap();
            }
            n
        });
        worker.submit(1);
        assert_eq!(calls.recv_timeout(Duration::from_secs(3)).unwrap(), 1);
        worker.submit(2);
        worker.submit(3);
        release.send(()).unwrap();
        assert_eq!(calls.recv_timeout(Duration::from_secs(3)).unwrap(), 3);
        let mut fd = libc::pollfd {
            fd: pipe.fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        assert_eq!(unsafe { libc::poll(&mut fd, 1, 3000) }, 1);
        assert_eq!(worker.take(), Some(3));
        assert_eq!(worker.take(), None);
    }
}
