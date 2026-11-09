//! Thread priority and precise waiting. The only place in the engine that uses `unsafe`.
//!
//! * macOS: a real-time time-constraint policy (1 ms period), falling back to the QoS class
//!   `USER_INTERACTIVE`. The real-time policy is what makes sub-millisecond wake-ups possible.
//! * Windows: 1 ms timer resolution (`timeBeginPeriod`) and `THREAD_PRIORITY_TIME_CRITICAL`.
//! * Anything else: reported as unsupported; the engine still works.
//!
//! The Windows branch is compiled and type-checked in CI but could not be run while this
//! was written (no Windows machine). Treat it as unverified until the Windows CI job and a
//! real Windows run have exercised it.

use std::time::Duration;

use hs_clock::{Clock, MonoTime};

/// What happened when the engine asked the OS for more priority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PriorityOutcome {
    Applied(&'static str),
    Failed(String),
    Unsupported,
}

/// Restores OS settings changed by [`raise_current_thread`] when dropped.
#[derive(Debug)]
pub struct PriorityGuard {
    #[cfg(windows)]
    timer_period_set: bool,
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code, deprecated)] // libc marks the Mach structs deprecated in favour of `mach2`
pub fn raise_current_thread() -> (PriorityGuard, PriorityOutcome) {
    // First choice: a real-time (time-constraint) policy, the mechanism pro-audio apps use.
    // Measured on an Apple-silicon Mac: wake-up error after a 1 ms sleep went from p99 about
    // 2 ms (QoS class only) to p99 about 30 us. The numbers are the engine's period (1 ms),
    // the CPU it expects to use per period, and the deadline within which it must run.
    // SAFETY: plain FFI calls that only change the scheduling policy of the calling thread;
    // `policy` outlives the call and its size matches THREAD_TIME_CONSTRAINT_POLICY_COUNT.
    let realtime = unsafe {
        let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
        if libc::mach_timebase_info(&mut timebase) != 0 || timebase.numer == 0 {
            Err("mach_timebase_info failed".to_owned())
        } else {
            let to_abs = |us: u64| {
                u32::try_from(us * 1000 * u64::from(timebase.denom) / u64::from(timebase.numer))
                    .unwrap_or(u32::MAX)
            };
            let mut policy = libc::thread_time_constraint_policy {
                period: to_abs(1000),
                computation: to_abs(300),
                constraint: to_abs(600),
                preemptible: 1,
            };
            let rc = libc::thread_policy_set(
                libc::pthread_mach_thread_np(libc::pthread_self()),
                libc::THREAD_TIME_CONSTRAINT_POLICY as u32,
                std::ptr::addr_of_mut!(policy).cast(),
                libc::THREAD_TIME_CONSTRAINT_POLICY_COUNT,
            );
            if rc == 0 {
                Ok(())
            } else {
                Err(format!("thread_policy_set returned {rc}"))
            }
        }
    };
    if realtime.is_ok() {
        return (
            PriorityGuard {},
            PriorityOutcome::Applied("macOS real-time thread policy"),
        );
    }

    // Fallback: the highest QoS class a normal process may use. Less precise.
    // SAFETY: plain FFI call that only changes the scheduling class of the calling thread.
    let rc = unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0)
    };
    let outcome = if rc == 0 {
        PriorityOutcome::Applied("macOS QoS user-interactive (real-time policy refused)")
    } else {
        PriorityOutcome::Failed(format!(
            "real-time policy refused ({}), QoS returned {rc}",
            realtime.err().unwrap_or_default()
        ))
    };
    (PriorityGuard {}, outcome)
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub fn raise_current_thread() -> (PriorityGuard, PriorityOutcome) {
    use windows_sys::Win32::Media::{timeBeginPeriod, TIMERR_NOERROR};
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
    };
    // SAFETY: both calls only affect timer resolution and the calling thread's priority.
    let timer_ok = unsafe { timeBeginPeriod(1) } == TIMERR_NOERROR;
    let priority_ok =
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) } != 0;
    let outcome = match (timer_ok, priority_ok) {
        (true, true) => PriorityOutcome::Applied("Windows 1 ms timer, time-critical priority"),
        (true, false) => PriorityOutcome::Failed("could not set thread priority".into()),
        (false, true) => PriorityOutcome::Failed("could not set 1 ms timer resolution".into()),
        (false, false) => PriorityOutcome::Failed("neither timer nor priority could be set".into()),
    };
    (
        PriorityGuard {
            timer_period_set: timer_ok,
        },
        outcome,
    )
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn raise_current_thread() -> (PriorityGuard, PriorityOutcome) {
    (PriorityGuard {}, PriorityOutcome::Unsupported)
}

#[cfg(windows)]
impl Drop for PriorityGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        if self.timer_period_set {
            // SAFETY: matches the successful `timeBeginPeriod(1)` above.
            unsafe { windows_sys::Win32::Media::timeEndPeriod(1) };
        }
    }
}

/// Result of [`wait_until`].
#[derive(Debug, PartialEq, Eq)]
pub enum Woken<T> {
    /// The target time was reached.
    Time,
    /// A message arrived first.
    Message(T),
    /// The sender side is gone.
    Closed,
}

/// How [`wait_until`] waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitMode {
    /// Block on the channel until the target. A command wakes it immediately; the wake-up at
    /// the target may be late by the OS timer slack (a millisecond or more). For idle time.
    Idle,
    /// Sleep with `thread::sleep` in slices and poll the channel in between, then busy-wait
    /// the last `spin`. A command is noticed within one slice. For the playing state, where
    /// wake-up precision matters more than command latency.
    Timed { spin: Duration },
}

/// Longest `thread::sleep` slice in [`WaitMode::Timed`]. Bounds how long a command waits.
const SLICE: Duration = Duration::from_micros(500);

/// Wait until `target` on `clock`, or until a message arrives.
///
/// Never returns [`Woken::Time`] before `target`.
///
/// Why not `recv_timeout` while playing: on macOS it parks on a timer that the OS is free
/// to coalesce, and the engine measured gaps of 5-7 ms between ticks with it. `thread::sleep`
/// on a real-time thread wakes within tens of microseconds.
pub fn wait_until<T>(
    clock: &dyn Clock,
    target: MonoTime,
    mode: WaitMode,
    rx: &crossbeam_channel::Receiver<T>,
) -> Woken<T> {
    use crossbeam_channel::{RecvTimeoutError, TryRecvError};
    match mode {
        WaitMode::Idle => loop {
            let now = clock.now();
            if now >= target {
                return Woken::Time;
            }
            let wait = Duration::from_nanos(target.as_nanos() - now.as_nanos());
            match rx.recv_timeout(wait) {
                Ok(message) => return Woken::Message(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Woken::Closed,
            }
        },
        WaitMode::Timed { spin } => {
            let spin_ns = u64::try_from(spin.as_nanos()).unwrap_or(u64::MAX);
            loop {
                match rx.try_recv() {
                    Ok(message) => return Woken::Message(message),
                    Err(TryRecvError::Disconnected) => return Woken::Closed,
                    Err(TryRecvError::Empty) => {}
                }
                let now = clock.now();
                if now >= target {
                    return Woken::Time;
                }
                let remaining = target.as_nanos() - now.as_nanos();
                let sleepable = remaining.saturating_sub(spin_ns);
                if sleepable > 0 {
                    std::thread::sleep(Duration::from_nanos(sleepable).min(SLICE));
                } else {
                    std::hint::spin_loop();
                }
            }
        }
    }
}
