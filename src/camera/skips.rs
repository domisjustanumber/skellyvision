//! The frames that a camera skips: how many are missing between two frames, and when to log them.
//!
//! A frame that is lost between the camera and the bridge leaves a gap in the sequence numbers. The
//! Linux driver discards a damaged frame itself, or gives it to the bridge with an error flag and
//! the bridge discards it. Each of the two leaves a gap, so the gap counts them all.

use std::time::{Duration, Instant};

/// The shortest time between two log lines about skipped frames of one camera.
const LOG_INTERVAL: Duration = Duration::from_secs(10);

/// Counts the gaps in the sequence numbers of one stream. Each new stream needs a new counter.
#[derive(Debug, Default)]
pub struct SkipCounter {
    last: Option<u64>,
}

impl SkipCounter {
    /// The number of frames missing between the last frame and this one. The driver has a 32-bit
    /// sequence number. It can restart in a stream, for example after the computer sleeps: a
    /// step back is a restart, not a gap.
    pub fn add(&mut self, sequence: u64) -> u64 {
        let Some(last) = self.last.replace(sequence) else {
            return 0;
        };
        let step = (sequence as u32).wrapping_sub(last as u32) as i32;
        (i64::from(step) - 1).max(0) as u64
    }
}

/// Collects the skipped frames, and limits the log to one line for each [`LOG_INTERVAL`].
#[derive(Debug, Default)]
pub struct SkipLog {
    skipped: u64,
    frames: u64,
    logged: Option<Instant>,
}

impl SkipLog {
    /// Adds one frame and the frames skipped before it. When a log line is due, returns the
    /// skipped frames and all frames since the last line.
    pub fn add(&mut self, skipped: u64, now: Instant) -> Option<(u64, u64)> {
        self.skipped += skipped;
        self.frames += skipped + 1;
        let due = self
            .logged
            .is_none_or(|t| now.duration_since(t) >= LOG_INTERVAL);
        if self.skipped == 0 || !due {
            return None;
        }
        self.logged = Some(now);
        Some((
            std::mem::take(&mut self.skipped),
            std::mem::take(&mut self.frames),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(sequences: &[u64]) -> u64 {
        let mut c = SkipCounter::default();
        sequences.iter().map(|s| c.add(*s)).sum()
    }

    #[test]
    fn a_gap_counts_each_missing_frame() {
        assert_eq!(count(&[0, 1, 2, 3]), 0);
        assert_eq!(count(&[0, 1, 3, 4, 7]), 3);
    }

    #[test]
    fn the_first_frame_of_a_stream_is_not_a_gap() {
        assert_eq!(count(&[5, 6]), 0);
        assert_eq!(count(&[5, 7]), 1);
    }

    #[test]
    fn a_restart_or_a_wrap_of_the_sequence_is_not_a_gap() {
        assert_eq!(count(&[500, 501, 0, 1, 3]), 1);
        // A step back below the first sequence number of the stream, as the V4L2 module gives it.
        assert_eq!(count(&[500, u64::from(u32::MAX - 4), 1 << 32]), 4);
        assert_eq!(count(&[u64::from(u32::MAX), 0, 2]), 1);
    }

    #[test]
    fn the_log_has_the_first_skip_at_once_and_then_one_line_for_each_interval() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut l = SkipLog::default();
        assert_eq!(l.add(0, at(0)), None);
        assert_eq!(l.add(2, at(10)), Some((2, 4)));
        // Two minutes at 100 fps, with one skipped frame in each second.
        let lines: Vec<_> = (1..=12_000u64)
            .filter_map(|i| l.add(u64::from(i % 100 == 0), at(10 + i * 10)))
            .collect();
        assert_eq!(lines, vec![(10, 1010); 12]);
    }

    #[test]
    fn a_camera_with_no_skips_gives_no_line() {
        let t0 = Instant::now();
        let mut l = SkipLog::default();
        assert!((0..100).all(|i| l.add(0, t0 + Duration::from_secs(i)).is_none()));
    }
}
