use rand::Rng;
use shuttle::sync::{Condvar, Mutex};
use shuttle::{check_dfs, check_random, replay, thread};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use test_log::test;

#[test]
fn notify_one() {
    check_dfs(
        || {
            let lock = Arc::new(Mutex::new(false));
            let cond = Arc::new(Condvar::new());

            {
                let lock = Arc::clone(&lock);
                let cond = Arc::clone(&cond);
                thread::spawn(move || {
                    let mut guard = lock.lock().unwrap();
                    while !*guard {
                        guard = cond.wait(guard).unwrap();
                    }
                });
            }

            *lock.lock().unwrap() = true;
            // Note: it's valid to signal a condvar while not holding the corresponding lock
            cond.notify_one();
        },
        None,
    )
}

#[test]
fn notify_one_while() {
    check_dfs(
        || {
            let lock = Arc::new(Mutex::new(false));
            let cond = Arc::new(Condvar::new());

            {
                let lock = Arc::clone(&lock);
                let cond = Arc::clone(&cond);
                thread::spawn(move || {
                    let guard = lock.lock().unwrap();
                    let guard = cond.wait_while(guard, |flag| !*flag).unwrap();
                    assert!(*guard);
                });
            }

            *lock.lock().unwrap() = true;
            // Note: it's valid to signal a condvar while not holding the corresponding lock
            cond.notify_one();
        },
        None,
    )
}

fn two_workers<F>(signal_thread: F)
where
    F: Fn(Arc<Condvar>),
{
    let lock = Arc::new(Mutex::new(false));
    let cond = Arc::new(Condvar::new());

    for _ in 0..2 {
        let lock = Arc::clone(&lock);
        let cond = Arc::clone(&cond);
        thread::spawn(move || {
            let mut guard = lock.lock().unwrap();
            while !*guard {
                guard = cond.wait(guard).unwrap();
            }
        });
    }

    *lock.lock().unwrap() = true;
    signal_thread(cond);
}

#[test]
fn notify_all() {
    check_dfs(|| two_workers(|cond| cond.notify_all()), None)
}

#[test]
fn multiple_notify_one() {
    check_dfs(
        || {
            two_workers(|cond| {
                cond.notify_one();
                cond.notify_one();
            })
        },
        None,
    )
}

#[test]
#[should_panic(expected = "deadlock")]
fn notify_one_deadlock() {
    check_dfs(
        || {
            two_workers(|cond| {
                cond.notify_one();
                // only one signal, so there exists an execution where the second worker is never woken
            })
        },
        None,
    )
}

#[test]
fn notify_one_all() {
    check_dfs(
        || {
            two_workers(|cond| {
                cond.notify_one();
                cond.notify_all();
            })
        },
        None,
    )
}

#[test]
fn notify_all_one() {
    check_dfs(
        || {
            two_workers(|cond| {
                cond.notify_all();
                cond.notify_one();
            })
        },
        None,
    )
}

#[test]
#[should_panic(expected = "found the failing execution")]
fn notify_one_order() {
    check_dfs(
        || {
            // All the complexity in this test is to arrange a specific order of threads arriving in the
            // waiters queue for `cond`. We arrange for Thread 1 to always be the first thread to wait
            // on `cond`, but for both threads to be waiting on `cond` before we call `cond.notify_one`.
            // Therefore, either thread should be eligible to wake up, and if Thread 2 wakes up, it can
            // cause the assertion in this test to fail.
            //
            // This test does not fail in Loom, because its Condvar impl always chooses the first waiter
            // to unblock, which is not a guarantee Condvar provides.

            // The actual lock and condvar we care about
            let lock = Arc::new(Mutex::new(0u8));
            let cond = Arc::new(Condvar::new());

            // Auxiliary cond used to sequence the threads in the desired way
            let sequencer_cond = Arc::new(Condvar::new());

            // Thread 1
            {
                let lock = Arc::clone(&lock);
                let cond = Arc::clone(&cond);
                let sequencer_cond = Arc::clone(&sequencer_cond);
                thread::spawn(move || {
                    let mut guard = lock.lock().unwrap();
                    while *guard != 1 {
                        guard = sequencer_cond.wait(guard).unwrap();
                    }
                    *guard = 2;
                    sequencer_cond.notify_all();

                    while *guard < 5 {
                        guard = cond.wait(guard).unwrap();
                    }
                    *guard = 10;
                });
            }

            // Thread 2
            {
                let lock = Arc::clone(&lock);
                let cond = Arc::clone(&cond);
                let sequencer_cond = Arc::clone(&sequencer_cond);
                thread::spawn(move || {
                    let mut guard = lock.lock().unwrap();
                    while *guard != 3 {
                        guard = sequencer_cond.wait(guard).unwrap();
                    }
                    *guard = 4;
                    sequencer_cond.notify_all();

                    while *guard < 5 {
                        guard = cond.wait(guard).unwrap();
                    }
                    *guard = 20;
                });
            }

            // Thread 0
            let mut guard = lock.lock().unwrap();
            *guard = 1;
            sequencer_cond.notify_all();
            while *guard != 2 {
                guard = sequencer_cond.wait(guard).unwrap();
            }
            *guard = 3;
            sequencer_cond.notify_all();
            while *guard != 4 {
                guard = sequencer_cond.wait(guard).unwrap();
            }
            *guard = 5;

            // At this point we are guaranteed that both Thread 1 and Thread 2 are waiting on `cond`,
            // and that Thread 1 was the first thread to enter the waiter queue. If we haven't
            // implemented `notify_one` correctly, it might always wake Thread 1.
            cond.notify_one();

            drop(guard);

            // Check whether Thread 2 was woken
            assert_ne!(*lock.lock().unwrap(), 20, "found the failing execution");

            // Not necessary for the test; just prevent deadlock
            cond.notify_one();
        },
        None,
    )
}

/// From "Operating Systems: Three Easy Pieces", Figure 30.8.
/// Demonstrates why a waiter needs to check the condition in a `while` loop, not an if.
/// http://pages.cs.wisc.edu/~remzi/OSTEP/threads-cv.pdf
fn producer_consumer_broken1() {
    let lock = Arc::new(Mutex::new(()));
    let cond = Arc::new(Condvar::new());
    let count = Arc::new(AtomicUsize::new(0));

    // Two consumers
    for _ in 0..2 {
        let lock = Arc::clone(&lock);
        let cond = Arc::clone(&cond);
        let count = Arc::clone(&count);
        thread::spawn(move || {
            for _ in 0..2 {
                let mut guard = lock.lock().unwrap();
                if count.load(Ordering::SeqCst) == 0 {
                    guard = cond.wait(guard).unwrap();
                }
                // get()
                assert_eq!(count.load(Ordering::SeqCst), 1, "nothing to get");
                count.store(0, Ordering::SeqCst);
                cond.notify_one();
                drop(guard); // explicit unlock to match the book
            }
        });
    }

    // One producer
    for _ in 0..2 {
        let mut guard = lock.lock().unwrap();
        if count.load(Ordering::SeqCst) == 1 {
            guard = cond.wait(guard).unwrap();
        }
        // put()
        assert_eq!(count.load(Ordering::SeqCst), 0, "no space to put");
        count.store(1, Ordering::SeqCst);
        cond.notify_one();
        drop(guard);
    }
}

#[test]
#[should_panic]
fn check_producer_consumer_broken1() {
    check_random(producer_consumer_broken1, 5000)
}

#[ignore = "replay mechanism is broken because the schedule is not emitted in the panic output. reintroduce once replay mechanism is fixed."]
#[test]
#[should_panic(expected = "nothing to get")]
fn replay_producer_consumer_broken1() {
    replay(
        producer_consumer_broken1,
        "910216c5ebeace8f90be89c601804082124090024901",
    )
}

/// From "Operating Systems: Three Easy Pieces", Figure 30.10. Like `producer_consumer_broken1`, but
/// with a while loop, not an if.
/// Demonstrates why one condvar is not sufficient for a concurrent queue.
/// http://pages.cs.wisc.edu/~remzi/OSTEP/threads-cv.pdf
fn producer_consumer_broken2() {
    let lock = Arc::new(Mutex::new(()));
    let cond = Arc::new(Condvar::new());
    let count = Arc::new(AtomicUsize::new(0));

    // Two consumers
    for _ in 0..2 {
        let lock = Arc::clone(&lock);
        let cond = Arc::clone(&cond);
        let count = Arc::clone(&count);
        thread::spawn(move || {
            for _ in 0..1 {
                let mut guard = lock.lock().unwrap();
                while count.load(Ordering::SeqCst) == 0 {
                    guard = cond.wait(guard).unwrap();
                }
                // get()
                assert_eq!(count.load(Ordering::SeqCst), 1, "nothing to get");
                count.store(0, Ordering::SeqCst);
                cond.notify_one();
                drop(guard);
            }
        });
    }

    // One producer
    for _ in 0..2 {
        let mut guard = lock.lock().unwrap();
        while count.load(Ordering::SeqCst) == 1 {
            guard = cond.wait(guard).unwrap();
        }
        // put()
        assert_eq!(count.load(Ordering::SeqCst), 0, "no space to put");
        count.store(1, Ordering::SeqCst);
        cond.notify_one();
        drop(guard);
    }
}

#[test]
#[should_panic]
fn check_producer_consumer_broken2() {
    check_random(producer_consumer_broken2, 5000)
}

#[test]
#[should_panic(expected = "deadlock")]
fn replay_producer_consumer_broken2() {
    replay(
        producer_consumer_broken2,
        "910216ecb398839dced5e6b501002488240080a42801",
    )
}

/// From "Operating Systems: Three Easy Pieces", Figure 30.12. Like `producer_consumer_broken2`, but
/// uses separate condvars for "empty" and "full".
/// http://pages.cs.wisc.edu/~remzi/OSTEP/threads-cv.pdf
#[test]
fn producer_consumer_correct() {
    // Has been tested with check_dfs, but that's really slow
    check_random(
        || {
            let lock = Arc::new(Mutex::new(()));
            let is_empty = Arc::new(Condvar::new()); // count == 0
            let is_full = Arc::new(Condvar::new()); // count == 1
            let count = Arc::new(AtomicUsize::new(0));

            // Two consumers
            for _ in 0..2 {
                let lock = Arc::clone(&lock);
                let is_empty = Arc::clone(&is_empty);
                let is_full = Arc::clone(&is_full);
                let count = Arc::clone(&count);
                thread::spawn(move || {
                    for _ in 0..1 {
                        let mut guard = lock.lock().unwrap();
                        while count.load(Ordering::SeqCst) == 0 {
                            guard = is_full.wait(guard).unwrap();
                        }
                        // get()
                        assert_eq!(count.load(Ordering::SeqCst), 1, "nothing to get");
                        count.store(0, Ordering::SeqCst);
                        is_empty.notify_one();
                        drop(guard);
                    }
                });
            }

            // One producer
            for _ in 0..2 {
                let mut guard = lock.lock().unwrap();
                while count.load(Ordering::SeqCst) == 1 {
                    guard = is_empty.wait(guard).unwrap();
                }
                // put()
                assert_eq!(count.load(Ordering::SeqCst), 0, "no space to put");
                count.store(1, Ordering::SeqCst);
                is_full.notify_one();
                drop(guard);
            }
        },
        20000,
    )
}

#[test]
fn producer_consumer_random() {
    check_random(
        move || {
            let mut rng = shuttle::rand::thread_rng();

            let num_producers = 1 + rng.gen::<usize>() % 3;
            let num_consumers = 1 + rng.gen::<usize>() % 3;
            // make events divisible evenly across both the producers and consumers
            let num_events = (num_producers * num_consumers) * (1 + rng.gen::<usize>() % 4);

            let lock = Arc::new(Mutex::new(()));
            let is_empty = Arc::new(Condvar::new()); // count == 0
            let is_full = Arc::new(Condvar::new()); // count == 1
            let count = Arc::new(AtomicUsize::new(0));

            let consumers = (0..num_consumers)
                .map(|_| {
                    let lock = Arc::clone(&lock);
                    let is_empty = Arc::clone(&is_empty);
                    let is_full = Arc::clone(&is_full);
                    let count = Arc::clone(&count);
                    thread::spawn(move || {
                        let events = num_events / num_consumers;
                        for _ in 0..events {
                            let mut guard = lock.lock().unwrap();
                            while count.load(Ordering::SeqCst) == 0 {
                                guard = is_full.wait(guard).unwrap();
                            }
                            // get()
                            assert_eq!(count.load(Ordering::SeqCst), 1, "nothing to get");
                            count.store(0, Ordering::SeqCst);
                            is_empty.notify_one();
                            drop(guard);
                        }
                    })
                })
                .collect::<Vec<_>>();

            let producers = (0..num_producers)
                .map(|_| {
                    let lock = Arc::clone(&lock);
                    let is_empty = Arc::clone(&is_empty);
                    let is_full = Arc::clone(&is_full);
                    let count = Arc::clone(&count);
                    thread::spawn(move || {
                        let events = num_events / num_producers;
                        for _ in 0..events {
                            let mut guard = lock.lock().unwrap();
                            while count.load(Ordering::SeqCst) == 1 {
                                guard = is_empty.wait(guard).unwrap();
                            }
                            // put()
                            assert_eq!(count.load(Ordering::SeqCst), 0, "no space to put");
                            count.store(1, Ordering::SeqCst);
                            is_full.notify_one();
                            drop(guard);
                        }
                    })
                })
                .collect::<Vec<_>>();

            for consumer in consumers {
                consumer.join().unwrap();
            }
            for producer in producers {
                producer.join().unwrap();
            }
        },
        5000,
    )
}

#[test]
fn notify_one_timeout() {
    // The waiter can't time out: under the default time model, its timer fires only once no thread can run.
    check_dfs(
        || {
            let lock = Arc::new(Mutex::new(false));
            let cond = Arc::new(Condvar::new());

            {
                let lock = Arc::clone(&lock);
                let cond = Arc::clone(&cond);
                thread::spawn(move || {
                    let mut guard = lock.lock().unwrap();
                    while !*guard {
                        guard = cond.wait_timeout(guard, Duration::from_secs(10)).unwrap().0;
                    }
                });
            }

            *lock.lock().unwrap() = true;
            // Note: it's valid to signal a condvar while not holding the corresponding lock
            cond.notify_one();
        },
        None,
    )
}

#[test]
fn notify_one_while_timeout() {
    // As in `notify_one_timeout`, the waiter can't time out.
    check_dfs(
        || {
            let lock = Arc::new(Mutex::new(false));
            let cond = Arc::new(Condvar::new());

            {
                let lock = Arc::clone(&lock);
                let cond = Arc::clone(&cond);
                thread::spawn(move || {
                    let guard = lock.lock().unwrap();
                    let (guard, timeout) = cond
                        .wait_timeout_while(guard, Duration::from_secs(10), |flag| !*flag)
                        .unwrap();
                    assert!(*guard);
                    assert!(!timeout.timed_out());
                });
            }

            *lock.lock().unwrap() = true;
            // Note: it's valid to signal a condvar while not holding the corresponding lock
            cond.notify_one();
        },
        None,
    )
}

/// `wait_timeout` and `wait_timeout_while` time out under Shuttle's time model.
mod timeout {
    use super::*;
    use shuttle::scheduler::RandomScheduler;
    use shuttle::time::constant_stepped::ConstantSteppedTimeModel;
    use shuttle::time::{get_time_model, Instant};
    use shuttle::{future, Config, Runner};
    use std::sync::atomic::AtomicBool;
    use std::task::Poll;
    use test_log::test;

    /// Whether any timer is still registered with the time model.
    fn timer_registered() -> bool {
        get_time_model().borrow_mut().advance_to_next_deadline()
    }

    #[test]
    fn times_out_when_nobody_notifies() {
        check_dfs(
            || {
                let lock = Mutex::new(());
                let cond = Condvar::new();
                let start = Instant::now();
                let (_guard, result) = cond
                    .wait_timeout(lock.lock().unwrap(), Duration::from_millis(10))
                    .unwrap();
                assert!(result.timed_out());
                assert_eq!(start.elapsed(), Duration::from_millis(10));
                assert!(!timer_registered());
            },
            None,
        )
    }

    #[test]
    fn zero_duration_times_out_at_once() {
        check_dfs(
            || {
                let lock = Mutex::new(());
                let cond = Condvar::new();
                let start = Instant::now();
                let (_guard, result) = cond.wait_timeout(lock.lock().unwrap(), Duration::ZERO).unwrap();
                assert!(result.timed_out());
                assert_eq!(start.elapsed(), Duration::ZERO);
            },
            None,
        )
    }

    /// A notification that arrives before the timer fires ends the wait, and releases the timer.
    #[test]
    fn notification_before_the_deadline_wins() {
        check_dfs(
            || {
                let lock = Arc::new(Mutex::new(false));
                let cond = Arc::new(Condvar::new());
                let waiter = {
                    let (lock, cond) = (lock.clone(), cond.clone());
                    thread::spawn(move || {
                        let mut guard = lock.lock().unwrap();
                        while !*guard {
                            let (next, result) = cond.wait_timeout(guard, Duration::from_secs(10)).unwrap();
                            assert!(!result.timed_out());
                            guard = next;
                        }
                        assert!(!timer_registered());
                    })
                };
                *lock.lock().unwrap() = true;
                cond.notify_one();
                waiter.join().unwrap();
            },
            None,
        )
    }

    /// A notifier that sleeps past the waiter's deadline fires the waiter's timer. Whether the waiter then sees the
    /// timeout or the notification depends on the schedule, and Shuttle explores both.
    #[test]
    fn sleeping_notifier_races_the_timeout() {
        let outcomes = Arc::new(std::sync::Mutex::new(std::collections::HashSet::new()));
        let seen = outcomes.clone();
        check_dfs(
            move || {
                let lock = Arc::new(Mutex::new(false));
                let cond = Arc::new(Condvar::new());
                let waiter = {
                    let (lock, cond) = (lock.clone(), cond.clone());
                    thread::spawn(move || {
                        let start = Instant::now();
                        let (guard, result) = cond
                            .wait_timeout_while(lock.lock().unwrap(), Duration::from_millis(10), |done| !*done)
                            .unwrap();
                        // `wait_timeout_while` reports a timeout only if the condition still holds.
                        assert_eq!(result.timed_out(), !*guard);
                        if result.timed_out() {
                            assert!(start.elapsed() >= Duration::from_millis(10));
                        }
                        result.timed_out()
                    })
                };
                thread::sleep(Duration::from_millis(20));
                *lock.lock().unwrap() = true;
                cond.notify_one();
                seen.lock().unwrap().insert(waiter.join().unwrap());
            },
            None,
        );
        assert_eq!(*outcomes.lock().unwrap(), [false, true].into());
    }

    /// Of two waiters and one `notify_one`, one gets the notification and the other times out.
    #[test]
    fn one_notification_for_two_timed_waiters() {
        // Random rather than DFS, which never leaves the spin loop below.
        check_random(
            || {
                let lock = Arc::new(Mutex::new(0));
                let cond = Arc::new(Condvar::new());
                let waiters = (0..2)
                    .map(|_| {
                        let (lock, cond) = (lock.clone(), cond.clone());
                        thread::spawn(move || {
                            let mut guard = lock.lock().unwrap();
                            *guard += 1;
                            let (_guard, result) = cond.wait_timeout(guard, Duration::from_millis(10)).unwrap();
                            result.timed_out()
                        })
                    })
                    .collect::<Vec<_>>();
                // Notify once both are waiting.
                while *lock.lock().unwrap() < 2 {
                    thread::yield_now();
                }
                cond.notify_one();
                let timed_out = waiters.into_iter().map(|w| w.join().unwrap()).filter(|&t| t).count();
                assert_eq!(timed_out, 1);
            },
            1000,
        )
    }

    #[test]
    fn wait_timeout_while_times_out_while_the_condition_holds() {
        check_dfs(
            || {
                let lock = Mutex::new(false);
                let cond = Condvar::new();
                let start = Instant::now();
                let (guard, result) = cond
                    .wait_timeout_while(lock.lock().unwrap(), Duration::from_millis(10), |done| !*done)
                    .unwrap();
                assert!(result.timed_out());
                assert!(!*guard);
                assert_eq!(start.elapsed(), Duration::from_millis(10));
            },
            None,
        )
    }

    /// Under a stepped time model, the timeout fires even while another thread keeps running.
    #[test]
    fn times_out_while_another_thread_spins_under_a_stepped_model() {
        let time_model = ConstantSteppedTimeModel::new(std::time::Duration::from_millis(1));
        Runner::new_with_time_model(RandomScheduler::new(10), time_model, Config::new()).run(|| {
            let done = Arc::new(AtomicBool::new(false));
            let spinner = {
                let done = done.clone();
                thread::spawn(move || {
                    while !done.load(Ordering::SeqCst) {
                        thread::yield_now();
                    }
                })
            };
            let lock = Mutex::new(());
            let cond = Condvar::new();
            let (_guard, result) = cond
                .wait_timeout(lock.lock().unwrap(), Duration::from_millis(10))
                .unwrap();
            assert!(result.timed_out());
            done.store(true, Ordering::SeqCst);
            spinner.join().unwrap();
        });
    }

    /// A timed wait in the poll of a future, inside `block_on`, also times out.
    #[test]
    fn times_out_inside_a_poll() {
        check_dfs(
            || {
                future::block_on(std::future::poll_fn(|_| {
                    let lock = Mutex::new(());
                    let cond = Condvar::new();
                    let (_guard, result) = cond
                        .wait_timeout(lock.lock().unwrap(), Duration::from_millis(10))
                        .unwrap();
                    assert!(result.timed_out());
                    Poll::Ready(())
                }))
            },
            None,
        )
    }
}
