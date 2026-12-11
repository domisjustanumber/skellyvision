//! Host clocks. The device clock of the bridge is CLOCK_MONOTONIC in nanoseconds (spec
//! section 6).

/// CLOCK_MONOTONIC, in nanoseconds.
pub fn monotonic_ns() -> u64 {
    clock_ns(libc::CLOCK_MONOTONIC)
}

/// CLOCK_REALTIME, in nanoseconds.
pub fn realtime_ns() -> u64 {
    clock_ns(libc::CLOCK_REALTIME)
}

fn clock_ns(id: libc::clockid_t) -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid timespec for the kernel to write.
    unsafe { libc::clock_gettime(id, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Converts a CLOCK_REALTIME instant from the recent past (for example a kernel receive
/// timestamp from `SO_TIMESTAMPNS`) to CLOCK_MONOTONIC. The offset between the two clocks is
/// read now, between two monotonic reads, so the error is the time between the reads.
pub fn realtime_to_monotonic(realtime_ns: u64) -> u64 {
    let m0 = monotonic_ns();
    let r = self::realtime_ns();
    let m1 = monotonic_ns();
    let mono_at_r = m0 / 2 + m1 / 2;
    let offset = mono_at_r as i128 - r as i128;
    (realtime_ns as i128 + offset).max(0) as u64
}

/// Sleeps until CLOCK_MONOTONIC reaches `deadline_ns`. Returns at once if it has passed.
pub fn sleep_until_ns(deadline_ns: u64) {
    let ts = libc::timespec {
        tv_sec: (deadline_ns / 1_000_000_000) as libc::time_t,
        tv_nsec: (deadline_ns % 1_000_000_000) as libc::c_long,
    };
    loop {
        // SAFETY: valid timespec; the remain pointer may be null with TIMER_ABSTIME.
        let r = unsafe {
            libc::clock_nanosleep(
                libc::CLOCK_MONOTONIC,
                libc::TIMER_ABSTIME,
                &ts,
                std::ptr::null_mut(),
            )
        };
        if r != libc::EINTR {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn realtime_converts_to_monotonic() {
        let m = monotonic_ns();
        let r = realtime_ns();
        let back = realtime_to_monotonic(r);
        assert!((back as i64 - m as i64).abs() < 5_000_000);
    }

    #[test]
    fn sleep_until_waits() {
        let t0 = monotonic_ns();
        sleep_until_ns(t0 + 2_000_000);
        assert!(monotonic_ns() >= t0 + 2_000_000);
    }
}
