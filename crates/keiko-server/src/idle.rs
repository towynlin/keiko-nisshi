//! Idle exit (`IDLE_EXIT`). Fly's own auto-stop would stop the machine before a
//! scheduled push is due, so the server decides: it exits once it is idle and no push
//! is pending, and Fly starts it again on the next connection.

use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);

/// Open connections, and when that last changed.
pub struct Activity(Mutex<(usize, Instant)>);

impl Default for Activity {
    fn default() -> Self {
        Self(Mutex::new((0, Instant::now())))
    }
}

/// Counts one connection until dropped.
pub struct Active<'a>(&'a Activity);

impl Activity {
    pub fn begin(&self) -> Active<'_> {
        let mut s = self.0.lock().unwrap();
        *s = (s.0 + 1, Instant::now());
        Active(self)
    }

    /// No open connection for at least `after`.
    pub fn idle_for(&self, after: Duration) -> bool {
        let s = self.0.lock().unwrap();
        s.0 == 0 && s.1.elapsed() >= after
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        let mut s = self.0.0.lock().unwrap();
        *s = (s.0 - 1, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_connections_are_not_idle() {
        let a = Activity::default();
        assert!(a.idle_for(Duration::ZERO));
        assert!(!a.idle_for(Duration::from_secs(60)));
        let one = a.begin();
        let two = a.begin();
        drop(one);
        assert!(!a.idle_for(Duration::ZERO));
        drop(two);
        assert!(a.idle_for(Duration::ZERO));
    }
}
