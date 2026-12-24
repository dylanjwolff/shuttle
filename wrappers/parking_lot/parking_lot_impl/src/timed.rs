//! The timed requests of the raw locks (`lock_api`'s `RawMutexTimed`, `RawRwLockTimed` and `RawRwLockUpgradeTimed`),
//! on Shuttle's time model.

use shuttle::future::batch_semaphore::Acquire;
use shuttle::time::Sleep;
use std::future::Future;
use std::pin::pin;
use std::task::Poll;
use std::thread;

/// The duration type of the timed requests, as in `parking_lot`.
pub(crate) type Duration = std::time::Duration;

/// The instant type of the timed requests. `parking_lot`'s is `std::time::Instant`. Under Shuttle, a test reads the
/// time with `shuttle::time::Instant`, which Shuttle's time model drives, so the timed requests take that.
pub(crate) type Instant = shuttle::time::Instant;

/// Waits for `acquire` until `timeout` completes, as the blocking requests wait for it with no timeout. Returns whether
/// it was granted. If both have completed by then, the request is granted. Otherwise, dropping the request withdraws
/// it, and any permits it held before (as in an upgrade) stay held.
pub(crate) fn acquire_before(acquire: Acquire<'_>, timeout: Sleep) -> bool {
    let mut acquire = pin!(acquire);
    let mut timeout = pin!(timeout);
    let granted = shuttle::future::block_on(std::future::poll_fn(|cx| {
        if let Poll::Ready(result) = acquire.as_mut().poll(cx) {
            return Poll::Ready(Some(result));
        }
        timeout.as_mut().poll(cx).map(|()| None)
    }));
    match granted {
        Some(result) => {
            result.unwrap_or_else(|_| {
                if !thread::panicking() {
                    unreachable!()
                }
            });
            true
        }
        None => false,
    }
}
