//! The timers of the blocking waits that take a timeout: `Condvar::wait_timeout`, `Receiver::recv_timeout` and
//! `thread::park_timeout`.

use shuttle_engine::runtime::execution::ExecutionState;
use shuttle_engine::time::{async_sleep, Instant, Sleep};
use std::future::Future;
use std::pin::Pin;
use std::task::Context;
use std::time::Duration;

/// The timer of a timed wait of the current thread, built on Shuttle's time model.
///
/// The timer wakes the thread with the thread's own waker when the clock reaches its deadline, so while it waits for
/// whatever else may end the wait, the thread is in the sleeping state (see [`WaitTimer::sleep`]), which any waker
/// ends, rather than blocked. The primitive the thread waits on still makes it runnable as it would for an untimed
/// wait. Dropping the timer cancels it.
#[derive(Debug)]
pub(crate) struct WaitTimer {
    sleep: Sleep,
    // Whether the wait timed out as soon as it started, which a zero `dur` does, or a wait during teardown.
    expired_at_start: bool,
}

impl WaitTimer {
    /// Starts a timer for `dur` from now. This is no scheduling point, except during teardown, when the timer has
    /// already expired (see `Sleep`'s `poll`).
    pub(crate) fn start(dur: Duration) -> Self {
        let mut sleep = async_sleep(dur);
        let waker = ExecutionState::with(|state| state.current().waker());
        let expired_at_start = Pin::new(&mut sleep).poll(&mut Context::from_waker(&waker)).is_ready();
        Self {
            sleep,
            expired_at_start,
        }
    }

    /// Whether the clock has reached the deadline.
    pub(crate) fn expired(&self) -> bool {
        self.expired_at_start || self.sleep.is_elapsed()
    }

    /// The instant at which the timer expires.
    pub(crate) fn deadline(&self) -> Instant {
        self.sleep.deadline()
    }

    /// Puts the current thread to sleep until the timer, or anything else, wakes it. The caller then switches.
    pub(crate) fn sleep(&self) {
        ExecutionState::with(|state| state.current_mut().sleep());
    }
}
