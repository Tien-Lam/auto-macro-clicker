//! Ends a read at once when the user stops the macro or it takes too long.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub const TIME_LIMIT: Duration = Duration::from_secs(10);

/// Why a read must end now, if it must.
pub fn stop_reason(deadline: Instant, cancelled: &dyn Fn() -> bool) -> Option<&'static str> {
    if cancelled() {
        Some("text reading cancelled")
    } else if Instant::now() >= deadline {
        Some("text reading took too long; select a smaller area")
    } else {
        None
    }
}

/// Runs `work` on its own thread and leaves it behind as soon as `stop` gives a
/// reason, so that stopping never waits for a slow step. `work` is told to stop
/// too, and what it still returns is dropped.
pub fn stoppable<T: Send + 'static>(
    work: impl FnOnce(&dyn Fn() -> bool) -> Result<T, String> + Send + 'static,
    stop: &dyn Fn() -> Option<&'static str>,
) -> Result<T, String> {
    let stopped = Arc::new(AtomicBool::new(false));
    let told = stopped.clone();
    let (sender, result) = mpsc::channel();
    thread::Builder::new()
        .name("text-preparation".into())
        .spawn(move || {
            let _ = sender.send(work(&|| told.load(Ordering::Relaxed)));
        })
        .map_err(|error| format!("text reading failed: {error}"))?;
    loop {
        if let Some(reason) = stop() {
            stopped.store(true, Ordering::Relaxed);
            return Err(reason.into());
        }
        match result.recv_timeout(Duration::from_millis(5)) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("text reading ended unexpectedly".into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stopping_does_not_wait_for_slow_preparation() {
        let start = Instant::now();
        let (sender, told) = mpsc::channel();
        let slow = move |stopped: &dyn Fn() -> bool| {
            thread::sleep(Duration::from_secs(2)); // A step that never looks.
            let _ = sender.send(stopped());
            Ok(())
        };
        let stop = || (start.elapsed() > Duration::from_millis(50)).then_some("cancelled");
        assert_eq!(stoppable(slow, &stop), Err("cancelled".into()));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(told.recv().unwrap());

        assert_eq!(stoppable(|_| Ok(7), &|| None), Ok(7));
        assert_eq!(
            stoppable::<()>(|_| Err("too large".into()), &|| None),
            Err("too large".into())
        );
        let now = Instant::now();
        assert!(stop_reason(now, &|| false).unwrap().contains("too long"));
        assert!(stop_reason(now, &|| true).unwrap().contains("cancelled"));
        assert!(stop_reason(now + TIME_LIMIT, &|| false).is_none());
    }
}
