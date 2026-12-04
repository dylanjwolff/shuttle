use rand::rngs::OsRng;
use rand::RngCore;
use shuttle_engine::scheduler::Scheduler;
use shuttle_engine::{config, Config, PortfolioRunner, Runner};

#[cfg(feature = "annotation")]
use crate::AnnotationScheduler;
use crate::{
    DfsScheduler, PctScheduler, RandomScheduler, ReplayScheduler, RoundRobinScheduler,
    UncontrolledNondeterminismCheckScheduler, UrwRandomScheduler,
};

/// Run the given function for `iterations` iterations under the scheduler named by
/// `config().scheduler`, or a uniformly random (URW) scheduler if it is unset. How the
/// configuration changes this and the other `check*` functions is described in the `shuttle`
/// crate's documentation, under "Choosing a scheduler and running a test".
pub fn check<F>(f: F, iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    check_with_seed(f, OsRng.next_u64(), iterations);
}

/// Like [`check`], but the random schedulers (URW, random and PCT, including both of those in a
/// portfolio) start from `seed`, so a run can be repeated, or the seeds can come from a library
/// such as proptest. DFS and round-robin don't use a seed, and ignore it.
pub fn check_with_seed<F>(f: F, seed: u64, iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    check_with_config(f, config().clone(), seed, iterations);
}

/// Like [`check_with_seed`], but with `config` in place of [`config()`]. For harnesses such as
/// `shuttle-tokio` that have their own default `Config`, and apply the environment to it with
/// [`Config::with_env_overrides`].
#[doc(hidden)]
pub fn check_with_config<F>(f: F, config: Config, seed: u64, iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    if let Some(path) = &config.trace_file {
        let path = path.clone();
        return replay_trace_file(f, &path, config);
    }

    let iterations = self::iterations(&config, iterations);
    let depth = config.pct_max_depth.unwrap_or(3);
    // The `new_from_seed` constructors replace `seed` with `config().random_seed` if it is set.
    // Names are matched in lowercase, so the documented `SHUTTLE_SCHEDULER=PCT` works too.
    let name = config.scheduler.as_deref().unwrap_or("urw").to_ascii_lowercase();
    if name == "portfolio" {
        let mut runner = PortfolioRunner::new(true, config);
        runner.add(RandomScheduler::new_from_seed(seed, iterations));
        runner.add(PctScheduler::new_from_seed(seed, depth, iterations));
        runner.run(f);
        return;
    }
    let scheduler: Box<dyn Scheduler + Send> = match name.as_str() {
        "urw" => Box::new(UrwRandomScheduler::new_from_seed(seed, iterations)),
        "random" => Box::new(RandomScheduler::new_from_seed(seed, iterations)),
        "pct" => Box::new(PctScheduler::new_from_seed(seed, depth, iterations)),
        // Tests may use `shuttle::rand`, so DFS must allow random data.
        "dfs" => Box::new(DfsScheduler::new(Some(iterations), true)),
        "round_robin" => Box::new(RoundRobinScheduler::new(iterations)),
        _ => match crate::registry::find(&name) {
            Some(custom) => (custom.build)(&config, seed, iterations),
            None => panic!("unknown scheduler {name:?}"),
        },
    };
    Runner::new(scheduler, config).run(f);
}

/// The iteration count to run: as many as possible if `config` has a time limit (which then stops
/// the run), else `config.iterations`, else `given`.
fn iterations(config: &Config, given: usize) -> usize {
    if config.max_time.is_some() {
        usize::MAX
    } else {
        config.iterations.unwrap_or(given)
    }
}

/// Check that `function`, which runs the `kind` scheduler, can run under `config`.
///
/// # Panics
///
/// Panics if `config.scheduler` names a different scheduler, because the test would otherwise
/// silently run under a scheduler the user didn't ask for.
fn assert_scheduler_matches(config: &Config, function: &str, kind: &str) {
    // With `trace_file` set, the function replays that schedule and runs no scheduler.
    if config.trace_file.is_some() {
        return;
    }
    if let Some(chosen) = config
        .scheduler
        .as_deref()
        .filter(|chosen| !chosen.eq_ignore_ascii_case(kind))
    {
        panic!(
            "`{function}` runs the `{}` scheduler, but the `scheduler` key \
             (`SHUTTLE_SCHEDULER` or `shuttle.toml`) asks for `{}`. Unset it, set it to `{}`, or \
             use `check`, which runs the scheduler it names.",
            kind, chosen, kind,
        );
    }
}

/// Replay the schedule in `path` (`config.trace_file`) in place of the scheduler.
fn replay_trace_file<F>(f: F, path: &std::path::Path, mut config: Config)
where
    F: Fn() + Send + Sync + 'static,
{
    // Don't print the schedule on failure; it is already in a file.
    config.failure_persistence = shuttle_engine::FailurePersistence::None;
    let scheduler = ReplayScheduler::new_from_file(path).expect("could not read schedule file");
    Runner::new(scheduler, config).run(f);
}

/// Run `scheduler` with `config`, or replay `config.trace_file` in its place if it is set.
fn run<F, S>(f: F, scheduler: S, config: Config)
where
    F: Fn() + Send + Sync + 'static,
    S: Scheduler + 'static,
{
    match config.trace_file.clone() {
        Some(path) => replay_trace_file(f, &path, config),
        None => {
            Runner::new(scheduler, config).run(f);
        }
    }
}

/// Run the given function under a *uniformly* random scheduler for some number of iterations.
/// Each iteration will run a (potentially) different randomized schedule.
pub fn check_urw<F>(f: F, iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    let config = config().clone();
    assert_scheduler_matches(&config, "check_urw", "urw");
    let iterations = self::iterations(&config, iterations);
    run(f, UrwRandomScheduler::new(iterations), config);
}

/// Run the given function under a randomized concurrency scheduler for some number of iterations.
/// Each iteration will run a (potentially) different randomized schedule.
pub fn check_random<F>(f: F, iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    let config = config().clone();
    assert_scheduler_matches(&config, "check_random", "random");
    let iterations = self::iterations(&config, iterations);
    run(f, RandomScheduler::new(iterations), config);
}

/// Run function `f` using `RandomScheduler` initialized with the provided `seed` for the given
/// `iterations`.
/// This makes generating the random seed for each execution independent from `RandomScheduler`.
/// Therefore, this can be used with a library (like proptest) that takes care of generating the
/// random seeds.
pub fn check_random_with_seed<F>(f: F, seed: u64, iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    let config = config().clone();
    assert_scheduler_matches(&config, "check_random_with_seed", "random");
    let iterations = self::iterations(&config, iterations);
    // `new_from_seed` replaces `seed` with the `random_seed` setting if it is set.
    run(f, RandomScheduler::new_from_seed(seed, iterations), config);
}

/// Run the given function under a PCT concurrency scheduler for some number of iterations at the
/// given depth. Each iteration will run a (potentially) different randomized schedule.
pub fn check_pct<F>(f: F, iterations: usize, depth: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    let config = config().clone();
    assert_scheduler_matches(&config, "check_pct", "pct");
    let iterations = self::iterations(&config, iterations);
    let depth = config.pct_max_depth.unwrap_or(depth);
    run(f, PctScheduler::new(depth, iterations), config);
}

/// Run the given function under a depth-first-search scheduler until all interleavings have been
/// explored (but if the max_iterations bound is provided, stop after that many iterations).
pub fn check_dfs<F>(f: F, max_iterations: Option<usize>)
where
    F: Fn() + Send + Sync + 'static,
{
    let config = config().clone();
    assert_scheduler_matches(&config, "check_dfs", "dfs");
    run(
        f,
        DfsScheduler::new(config.iterations.or(max_iterations), false),
        config,
    );
}

/// Run the given function under a scheduler that checks whether the function
/// contains randomness which is not controlled by Shuttle.
/// Each iteration will check a different random schedule and replay that schedule once.
pub fn check_uncontrolled_nondeterminism<F>(f: F, max_iterations: usize)
where
    F: Fn() + Send + Sync + 'static,
{
    let config = config().clone();
    assert_scheduler_matches(&config, "check_uncontrolled_nondeterminism", "random");
    let max_iterations = iterations(&config, max_iterations);
    let scheduler = UncontrolledNondeterminismCheckScheduler::new(RandomScheduler::new(max_iterations));
    run(f, scheduler, config);
}

/// Run the given function according to a given encoded schedule, usually produced as the output of
/// a failing Shuttle test case.
///
/// This function allows deterministic replay of a failing schedule, as long as `f` contains no
/// non-determinism other than that introduced by scheduling.
///
/// This is a convenience function for constructing a [`Runner`] that uses
/// [`ReplayScheduler::new_from_encoded`].
pub fn replay<F>(f: F, encoded_schedule: &str)
where
    F: Fn() + Send + Sync + 'static,
{
    let scheduler = ReplayScheduler::new_from_encoded(encoded_schedule);
    let runner = Runner::new(scheduler, Default::default());
    runner.run(f);
}

/// Run the given function according to a schedule saved in the given file, usually produced as the
/// output of a failing Shuttle test case.
///
/// This function allows deterministic replay of a failing schedule, as long as `f` contains no
/// non-determinism other than that introduced by scheduling.
///
/// This is a convenience function for constructing a [`Runner`] that uses
/// [`ReplayScheduler::new_from_file`].
pub fn replay_from_file<F, P>(f: F, path: P)
where
    F: Fn() + Send + Sync + 'static,
    P: AsRef<std::path::Path>,
{
    let scheduler = ReplayScheduler::new_from_file(path).expect("could not load schedule from file");
    let runner = Runner::new(scheduler, Default::default());
    runner.run(f);
}

/// Run the given function according to a given encoded schedule, while recording an annotated
/// schedule, for use with the Shuttle Explorer extension.
///
/// This function allows deterministic replay of a failing schedule, as long as `f` contains no
/// non-determinism other than that introduced by scheduling.
///
/// This is a convenience function for constructing a [`Runner`] that uses
/// an [`AnnotationScheduler`] wrapping a replay scheduler created with
/// [`ReplayScheduler::new_from_encoded`].
#[cfg(feature = "annotation")]
pub fn annotate_replay<F>(f: F, encoded_schedule: &str)
where
    F: Fn() + Send + Sync + 'static,
{
    let scheduler_inner = ReplayScheduler::new_from_encoded(encoded_schedule);
    let scheduler = AnnotationScheduler::new(scheduler_inner);
    let runner = Runner::new(scheduler, Default::default());
    runner.run(f);
}
