//! System clock: the only place that reads the wall-clock time.

use std::time::{SystemTime, UNIX_EPOCH};

use nod_core::shared::clock::Clock;

/// [`Clock`] backed by [`SystemTime::now`] (UNIX seconds, UTC).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_unix(&self) -> i64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            // A clock set before 1970 yields a negative timestamp.
            Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_a_plausible_current_time() {
        // 2024-01-01T00:00:00Z; any machine running these tests is later.
        assert!(SystemClock.now_unix() > 1_704_067_200);
    }
}
