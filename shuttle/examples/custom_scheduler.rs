//! A scheduler defined outside Shuttle, with its own setting, chosen through the configuration.
//!
//! ```text
//! SHUTTLE_SCHEDULER=by_age cargo run --release --example custom_scheduler
//! SHUTTLE_SCHEDULER=by_age SHUTTLE_BY_AGE__NEWEST_FIRST=true cargo run --release --example custom_scheduler
//! ```
//!
//! or in `shuttle.toml`:
//!
//! ```toml
//! scheduler = "by_age"
//!
//! [by_age]
//! newest_first = true
//! ```

use shuttle::scheduler::{CustomScheduler, Schedule, Scheduler, Task, TaskId};

/// The settings of `ByAge`, read from the `by_age` key.
#[derive(Debug, Default, serde::Deserialize)]
struct ByAgeSettings {
    newest_first: bool,
}

/// Always runs the oldest runnable task, or the newest.
#[derive(Debug)]
struct ByAge {
    settings: ByAgeSettings,
    iterations_left: usize,
}

impl Scheduler for ByAge {
    fn new_execution(&mut self) -> Option<Schedule> {
        self.iterations_left = self.iterations_left.checked_sub(1)?;
        Some(Schedule::new(0))
    }

    fn next_task(&mut self, runnable: &[&Task], _current: Option<TaskId>, _is_yielding: bool) -> Option<TaskId> {
        let ids = runnable.iter().map(|task| task.id());
        if self.settings.newest_first {
            ids.max()
        } else {
            ids.min()
        }
    }

    fn next_u64(&mut self) -> u64 {
        0
    }
}

shuttle::inventory::submit!(CustomScheduler {
    name: "by_age",
    build: |config, _seed, iterations| {
        Box::new(ByAge {
            settings: config.get("by_age").unwrap_or_default(),
            iterations_left: iterations,
        })
    },
});

fn main() {
    shuttle::check(
        || {
            shuttle::thread::spawn(|| println!("a"));
            shuttle::thread::spawn(|| println!("b"));
            shuttle::thread::yield_now();
            println!("main");
        },
        1,
    );
}
