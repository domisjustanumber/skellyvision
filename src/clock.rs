//! Host clocks. The device clock of the bridge is a monotonic clock in nanoseconds (spec
//! section 6): CLOCK_MONOTONIC on Linux, QueryPerformanceCounter (QPC) on Windows. On macOS only the
//! receiver runs. It uses CLOCK_UPTIME_RAW, because CLOCK_MONOTONIC has steps of 1 us there.

#[cfg(all(target_os = "linux", feature = "rockchip"))]
pub(crate) use imp::clock_ns;
pub use imp::{monotonic_ns, sleep_until_ns};
#[cfg(windows)]
pub use imp::{qpc_frequency, qpc_to_ns};
#[cfg(unix)]
pub use imp::{realtime_ns, realtime_to_monotonic};

#[cfg(unix)]
mod imp {
    #[cfg(not(target_os = "macos"))]
    const MONOTONIC: libc::clockid_t = libc::CLOCK_MONOTONIC;
    #[cfg(target_os = "macos")]
    const MONOTONIC: libc::clockid_t = libc::CLOCK_UPTIME_RAW;

    /// The monotonic clock of the host, in nanoseconds.
    pub fn monotonic_ns() -> u64 {
        clock_ns(MONOTONIC)
    }

    /// CLOCK_REALTIME, in nanoseconds.
    pub fn realtime_ns() -> u64 {
        clock_ns(libc::CLOCK_REALTIME)
    }

    /// The time of a clock now, in nanoseconds.
    pub fn clock_ns(id: libc::clockid_t) -> u64 {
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

    /// Sleeps until `monotonic_ns` reaches `deadline_ns`. Returns at once if it has passed. macOS
    /// has no `clock_nanosleep`.
    #[cfg(target_os = "macos")]
    pub fn sleep_until_ns(deadline_ns: u64) {
        while let Some(left) = deadline_ns.checked_sub(monotonic_ns()).filter(|n| *n > 0) {
            std::thread::sleep(std::time::Duration::from_nanos(left));
        }
    }

    /// Sleeps until CLOCK_MONOTONIC reaches `deadline_ns`. Returns at once if it has passed.
    #[cfg(not(target_os = "macos"))]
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
}

#[cfg(windows)]
mod imp {
    use std::sync::OnceLock;
    use std::time::Duration;

    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
        TIMER_ALL_ACCESS, WaitForSingleObject,
    };

    /// The QPC ticks in one second. Windows fixes it at boot.
    pub fn qpc_frequency() -> u64 {
        static F: OnceLock<u64> = OnceLock::new();
        *F.get_or_init(|| {
            let mut f = 0i64;
            // SAFETY: QueryPerformanceFrequency writes one i64. It cannot fail on Windows XP
            // and later.
            let _ = unsafe { QueryPerformanceFrequency(&mut f) };
            f.max(1) as u64
        })
    }

    /// QPC ticks to nanoseconds.
    pub fn qpc_to_ns(ticks: u64) -> u64 {
        let f = qpc_frequency();
        (ticks as u128 * 1_000_000_000 / f as u128) as u64
    }

    /// QueryPerformanceCounter, in nanoseconds. Media Foundation stamps samples on the same
    /// clock, in 100 ns units.
    pub fn monotonic_ns() -> u64 {
        let mut t = 0i64;
        // SAFETY: QueryPerformanceCounter writes one i64.
        let _ = unsafe { QueryPerformanceCounter(&mut t) };
        qpc_to_ns(t.max(0) as u64)
    }

    /// One high-resolution waitable timer for each thread (Windows 10 1803 and later).
    struct Timer(HANDLE);

    impl Drop for Timer {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateWaitableTimerExW.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    thread_local! {
        static TIMER: Option<Timer> = {
            // SAFETY: no name and no security attributes.
            unsafe {
                CreateWaitableTimerExW(
                    None,
                    None,
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS.0,
                )
            }
            .ok()
            .map(Timer)
        };
    }

    /// The last part of a wait is a spin, because a timer can wake up late by about 0.5 ms.
    const SPIN_NS: u64 = 300_000;

    /// Sleeps until the QPC clock reaches `deadline_ns`. Returns at once if it has passed.
    pub fn sleep_until_ns(deadline_ns: u64) {
        let now = monotonic_ns();
        if deadline_ns <= now {
            return;
        }
        let wait = deadline_ns - now;
        if wait > SPIN_NS {
            let coarse = wait - SPIN_NS;
            let waited = TIMER.with(|t| match t {
                Some(t) => {
                    // A negative due time is relative, in 100 ns units.
                    let due = -((coarse / 100) as i64).max(1);
                    // SAFETY: a live timer handle; no completion routine.
                    unsafe {
                        SetWaitableTimer(t.0, &due, 0, None, None, false).is_ok()
                            && WaitForSingleObject(t.0, INFINITE).0 == 0
                    }
                }
                None => false,
            });
            if !waited {
                std::thread::sleep(Duration::from_nanos(coarse));
            }
        }
        while monotonic_ns() < deadline_ns {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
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
