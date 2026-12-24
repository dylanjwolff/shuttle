//! The timed requests of `Mutex` and `RwLock` (`try_lock_for`, `try_read_for`, `try_upgrade_for`, ...) time out under
//! Shuttle's time model. Under the default time model, a timer fires only once no thread can run, so in these tests a
//! request times out when the thread holding the lock waits for the requester.

use shuttle::time::{Duration, Instant, get_time_model};
use shuttle::{check_dfs, thread};
use shuttle_parking_lot_impl::{Mutex, RwLock, RwLockUpgradableReadGuard};
use std::sync::Arc;

/// Whether any timer is still registered with the time model.
fn timer_registered() -> bool {
    get_time_model().borrow_mut().advance_to_next_deadline()
}

/// Runs `request` on another thread while the current one holds a lock, and waits for it. Returns what the request
/// returned, and how long it took.
fn while_held<T: Send + 'static>(request: impl FnOnce() -> T + Send + 'static) -> (T, Duration) {
    thread::spawn(move || {
        let start = Instant::now();
        let result = request();
        (result, start.elapsed())
    })
    .join()
    .unwrap()
}

mod mutex {
    use super::*;

    #[test]
    fn try_lock_for_times_out_while_the_lock_is_held() {
        check_dfs(
            || {
                let lock = Arc::new(Mutex::new(0));
                let _guard = lock.lock();
                let other = lock.clone();
                let (locked, elapsed) = while_held(move || other.try_lock_for(Duration::from_millis(10)).is_some());
                assert!(!locked);
                assert_eq!(elapsed, Duration::from_millis(10));
                assert!(!timer_registered());
            },
            None,
        )
    }

    #[test]
    fn try_lock_until_times_out_while_the_lock_is_held() {
        check_dfs(
            || {
                let lock = Arc::new(Mutex::new(0));
                let _guard = lock.lock();
                let other = lock.clone();
                let deadline = Instant::now() + Duration::from_millis(10);
                let (locked, _) = while_held(move || other.try_lock_until(deadline).is_some());
                assert!(!locked);
                assert_eq!(Instant::now(), deadline);
            },
            None,
        )
    }

    #[test]
    fn try_lock_for_gets_a_free_lock_at_once() {
        check_dfs(
            || {
                let lock = Mutex::new(0);
                let start = Instant::now();
                assert!(lock.try_lock_for(Duration::ZERO).is_some());
                assert_eq!(start.elapsed(), Duration::ZERO);
            },
            None,
        )
    }

    /// A lock released before the deadline is granted, and the timer released.
    #[test]
    fn try_lock_for_gets_the_lock_released_before_the_deadline() {
        check_dfs(
            || {
                let lock = Arc::new(Mutex::new(0));
                let guard = lock.lock();
                let waiter = {
                    let lock = lock.clone();
                    thread::spawn(move || {
                        *lock
                            .try_lock_for(Duration::from_secs(10))
                            .expect("the lock is released in time") += 1;
                        assert!(!timer_registered());
                    })
                };
                drop(guard);
                waiter.join().unwrap();
                assert_eq!(*lock.lock(), 1);
            },
            None,
        )
    }

    /// A request that timed out leaves the queue, so the lock can be taken again.
    #[test]
    fn the_lock_is_free_after_a_timed_out_request() {
        check_dfs(
            || {
                let lock = Arc::new(Mutex::new(0));
                let guard = lock.lock();
                let other = lock.clone();
                let (locked, _) = while_held(move || other.try_lock_for(Duration::from_millis(10)).is_some());
                assert!(!locked);
                drop(guard);
                assert!(lock.try_lock().is_some());
            },
            None,
        )
    }
}

mod rwlock {
    use super::*;

    #[test]
    fn try_write_for_times_out_while_a_reader_holds_the_lock() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let _reader = lock.read();
                let other = lock.clone();
                let (locked, elapsed) = while_held(move || other.try_write_for(Duration::from_millis(10)).is_some());
                assert!(!locked);
                assert_eq!(elapsed, Duration::from_millis(10));
                assert!(!timer_registered());
            },
            None,
        )
    }

    #[test]
    fn try_write_until_times_out_while_a_reader_holds_the_lock() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let _reader = lock.read();
                let other = lock.clone();
                let deadline = Instant::now() + Duration::from_millis(10);
                let (locked, _) = while_held(move || other.try_write_until(deadline).is_some());
                assert!(!locked);
            },
            None,
        )
    }

    #[test]
    fn try_read_for_times_out_while_a_writer_holds_the_lock() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let _writer = lock.write();
                let other = lock.clone();
                let (locked, elapsed) = while_held(move || other.try_read_for(Duration::from_millis(10)).is_some());
                assert!(!locked);
                assert_eq!(elapsed, Duration::from_millis(10));
            },
            None,
        )
    }

    #[test]
    fn try_read_until_gets_the_lock_while_another_reader_holds_it() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let _reader = lock.read();
                let other = lock.clone();
                let deadline = Instant::now() + Duration::from_millis(10);
                let (locked, elapsed) = while_held(move || other.try_read_until(deadline).is_some());
                assert!(locked);
                assert_eq!(elapsed, Duration::ZERO);
            },
            None,
        )
    }

    #[test]
    fn try_upgradable_read_for_times_out_while_another_upgradable_reader_holds_the_lock() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let _upgradable = lock.upgradable_read();
                let other = lock.clone();
                let (locked, elapsed) =
                    while_held(move || other.try_upgradable_read_for(Duration::from_millis(10)).is_some());
                assert!(!locked);
                assert_eq!(elapsed, Duration::from_millis(10));
            },
            None,
        )
    }

    #[test]
    fn try_upgradable_read_until_gets_the_lock_while_a_reader_holds_it() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let _reader = lock.read();
                let other = lock.clone();
                let deadline = Instant::now() + Duration::from_millis(10);
                let (locked, _) = while_held(move || other.try_upgradable_read_until(deadline).is_some());
                assert!(locked);
            },
            None,
        )
    }

    /// An upgrade that times out keeps the upgradable read, which can still upgrade once the reader is gone.
    #[test]
    fn try_upgrade_for_times_out_while_a_reader_holds_the_lock_and_keeps_the_upgradable_read() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let reader = lock.read();
                let other = lock.clone();
                let ((), elapsed) = while_held(move || {
                    let upgradable = other.upgradable_read();
                    let upgradable = RwLockUpgradableReadGuard::try_upgrade_for(upgradable, Duration::from_millis(10))
                        .expect_err("a reader holds the lock");
                    assert_eq!(*upgradable, 0);
                    // Another reader can still join, as alongside any upgradable read.
                    assert!(other.try_read().is_some());
                    drop(upgradable);
                });
                assert_eq!(elapsed, Duration::from_millis(10));
                drop(reader);
                let upgradable = lock.upgradable_read();
                *RwLockUpgradableReadGuard::upgrade(upgradable) += 1;
                assert_eq!(*lock.read(), 1);
            },
            None,
        )
    }

    #[test]
    fn try_upgrade_until_gets_the_lock_once_the_reader_leaves() {
        check_dfs(
            || {
                let lock = Arc::new(RwLock::new(0));
                let reader = lock.read();
                let upgrader = {
                    let lock = lock.clone();
                    thread::spawn(move || {
                        let upgradable = lock.upgradable_read();
                        let deadline = Instant::now() + Duration::from_secs(10);
                        let mut writer = RwLockUpgradableReadGuard::try_upgrade_until(upgradable, deadline)
                            .expect("the reader leaves in time");
                        *writer += 1;
                    })
                };
                drop(reader);
                upgrader.join().unwrap();
                assert_eq!(*lock.read(), 1);
            },
            None,
        )
    }
}
