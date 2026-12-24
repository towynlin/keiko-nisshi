//! Idle exit (`IDLE_EXIT`). Fly's own auto-stop would stop the machine before a
//! scheduled push is due, so the server decides: it exits once it is idle and no push
//! is pending, and Fly starts it again on the next connection.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);

struct State {
    handshakes: usize,
    connections: usize,
    /// When a connection last opened or closed, or a push went out.
    last: Instant,
}

/// Open connections and handshakes, and when the server was last in use.
pub struct Activity(Mutex<State>);

impl Default for Activity {
    fn default() -> Self {
        Self(Mutex::new(State {
            handshakes: 0,
            connections: 0,
            last: Instant::now(),
        }))
    }
}

/// Counts one connection until dropped.
pub struct Active(Arc<Activity>);

/// Counts one handshake until dropped.
pub struct Handshake(Arc<Activity>);

impl Activity {
    pub fn begin(self: &Arc<Self>) -> Active {
        let mut s = self.0.lock().unwrap();
        s.connections += 1;
        s.last = Instant::now();
        Active(self.clone())
    }

    /// Blocks the idle exit while open, but doesn't restart the idle period: health
    /// checks connect every few seconds and never finish a handshake.
    pub fn handshake(self: &Arc<Self>) -> Handshake {
        self.0.lock().unwrap().handshakes += 1;
        Handshake(self.clone())
    }

    /// Restarts the idle period.
    pub fn touch(&self) {
        self.0.lock().unwrap().last = Instant::now();
    }

    /// Nothing open, and not in use for at least `after`.
    pub fn idle_for(&self, after: Duration) -> bool {
        let s = self.0.lock().unwrap();
        s.handshakes == 0 && s.connections == 0 && s.last.elapsed() >= after
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let mut s = self.0.0.lock().unwrap();
        s.connections -= 1;
        s.last = Instant::now();
    }
}

impl Drop for Handshake {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().handshakes -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_connections_are_not_idle() {
        let a = Arc::new(Activity::default());
        assert!(a.idle_for(Duration::ZERO));
        assert!(!a.idle_for(Duration::from_secs(60)));
        let one = a.begin();
        let two = a.begin();
        drop(one);
        assert!(!a.idle_for(Duration::ZERO));
        drop(two);
        assert!(a.idle_for(Duration::ZERO));
    }

    #[test]
    fn handshakes_block_idle_without_restarting_it() {
        const SHORT: Duration = Duration::from_millis(20);
        let a = Arc::new(Activity::default());
        std::thread::sleep(SHORT);
        let handshake = a.handshake();
        assert!(!a.idle_for(SHORT));
        drop(handshake);
        assert!(a.idle_for(SHORT));
    }

    #[test]
    fn touch_restarts_the_idle_period() {
        const LONG: Duration = Duration::from_secs(60);
        let a = Activity::default();
        a.0.lock().unwrap().last -= LONG;
        assert!(a.idle_for(LONG));
        a.touch();
        assert!(!a.idle_for(LONG));
    }
}
