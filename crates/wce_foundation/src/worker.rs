//! One computation on a thread of its own, its result taken when it is done: the editor polls it every frame, or waits for it (scripts).
//! It is made from what it needs, taken when it is asked for (owned copies, shared blocks), and a worker let go is one whose result is
//! not wanted any more. Many small jobs in priority order are [`crate::jobs`]'s.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::time::Duration;

/// A computation on its own thread.
pub struct Worker<T> {
    rx: Receiver<T>,
}

/// What a worker gave so far.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll<T> {
    Running,
    Done(T),

    /// It stopped without a result (it panicked): the log has why.
    Failed,
}

/// Counts a worker of a group down however it ends: a panic too.
struct Counted(Option<&'static AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        if let Some(n) = self.0 {
            n.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl<T: Send + 'static> Worker<T> {
    /// Starts `work` on a thread named `name`.
    pub fn spawn(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Self {
        Self::start(None, name, work)
    }

    /// The same, counted in `running` for as long as it runs.
    pub fn spawn_in(running: &'static AtomicUsize, name: &str, work: impl FnOnce() -> T + Send + 'static) -> Self {
        Self::start(Some(running), name, work)
    }

    fn start(running: Option<&'static AtomicUsize>, name: &str, work: impl FnOnce() -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        if let Some(n) = running {
            n.fetch_add(1, Ordering::SeqCst);
        }

        // Dropped with the closure when no thread starts.
        let counted = Counted(running);
        let spawned = std::thread::Builder::new().name(name.to_owned()).spawn(move || {
            let _counted = counted;
            let _ = tx.send(work());
        });
        if let Err(err) = spawned {
            crate::log::warn(format!("{name}: no thread: {err}"));
        }

        Self { rx }
    }

    /// Waits for it to end.
    pub fn wait(&self) -> Poll<T> {
        self.rx.recv().map_or(Poll::Failed, Poll::Done)
    }

    /// Waits for it to end, up to `max`.
    pub fn wait_for(&self, max: Duration) -> Poll<T> {
        match self.rx.recv_timeout(max) {
            Ok(v) => Poll::Done(v),
            Err(RecvTimeoutError::Timeout) => Poll::Running,
            Err(RecvTimeoutError::Disconnected) => Poll::Failed,
        }
    }

    pub fn poll(&self) -> Poll<T> {
        match self.rx.try_recv() {
            Ok(v) => Poll::Done(v),
            Err(TryRecvError::Empty) => Poll::Running,
            Err(TryRecvError::Disconnected) => Poll::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_then_nothing_more() {
        let w = Worker::spawn("test", || 7);
        assert_eq!(w.wait(), Poll::Done(7));
        assert_eq!(w.wait(), Poll::Failed);
    }

    #[test]
    fn a_panic_is_a_failure_and_is_counted_down() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let w: Worker<()> = Worker::spawn_in(&RUNNING, "test panic", || panic!("on purpose"));
        assert_eq!(w.wait(), Poll::Failed);
        while RUNNING.load(Ordering::SeqCst) > 0 {
            std::thread::yield_now();
        }
    }

    #[test]
    fn still_running_after_the_wait() {
        let (tx, rx) = channel::<()>();
        let w = Worker::spawn("test wait", move || rx.recv().is_ok());
        assert_eq!(w.wait_for(Duration::from_millis(5)), Poll::Running);
        drop(tx);
        assert_eq!(w.wait(), Poll::Done(false));
    }
}
