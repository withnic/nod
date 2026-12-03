//! Clock abstraction and pure UNIX-seconds -> RFC3339 formatting.
//!
//! Core never reads the system time directly (`SystemTime::now` is banned by
//! `clippy.toml`). Infra provides `SystemClock`; tests use [`FakeClock`].

use std::sync::atomic::{AtomicI64, Ordering};

/// Source of the current time in UNIX seconds (UTC).
pub trait Clock: Send + Sync {
    fn now_unix(&self) -> i64;
}

/// Deterministic clock for tests. Time only moves when told to.
#[derive(Debug, Default)]
pub struct FakeClock {
    now: AtomicI64,
}

impl FakeClock {
    pub fn new(now_unix: i64) -> Self {
        Self {
            now: AtomicI64::new(now_unix),
        }
    }

    pub fn set(&self, now_unix: i64) {
        self.now.store(now_unix, Ordering::SeqCst);
    }

    pub fn advance(&self, secs: i64) {
        self.now.fetch_add(secs, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now_unix(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }
}

/// Formats UNIX seconds as an RFC3339 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
pub fn unix_to_rfc3339(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year,
        month,
        day,
        secs_of_day / 3_600,
        (secs_of_day % 3_600) / 60,
        secs_of_day % 60
    )
}

/// Days since 1970-01-01 -> (year, month, day) in the proleptic Gregorian calendar.
/// Howard Hinnant's `civil_from_days` algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_epoch() {
        assert_eq!(unix_to_rfc3339(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn formats_known_timestamps() {
        assert_eq!(unix_to_rfc3339(1_735_689_600), "2025-01-01T00:00:00Z");
        assert_eq!(unix_to_rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(unix_to_rfc3339(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(unix_to_rfc3339(4_102_444_799), "2099-12-31T23:59:59Z");
    }

    #[test]
    fn formats_before_epoch() {
        assert_eq!(unix_to_rfc3339(-1), "1969-12-31T23:59:59Z");
    }

    #[test]
    fn fake_clock_moves_only_when_told() {
        let clock = FakeClock::new(100);
        assert_eq!(clock.now_unix(), 100);
        clock.advance(604_800);
        assert_eq!(clock.now_unix(), 604_900);
        clock.set(5);
        assert_eq!(clock.now_unix(), 5);
    }
}
