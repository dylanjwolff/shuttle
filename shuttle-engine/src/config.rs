use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Configuration parameters for Shuttle
///
/// # Setting the configuration from a file or the environment
///
/// [`config()`] is the configuration that Shuttle's `check` functions run with: [`Config::new`],
/// with the keys set in a TOML file and in environment variables replacing its fields. Each key
/// is a field name below, except where the field says otherwise. Each layer overrides the one
/// before it:
/// 1. The value from code: [`Config::new`]'s defaults, or the `Config` given to
///    [`Config::with_env_overrides`].
/// 2. A TOML file, if there is one. By default this is `shuttle.toml` in the current directory
///    (the package root under `cargo test`). A non-empty `SHUTTLE_CONFIG_FILE` names another file,
///    which must then exist.
/// 3. Environment variables, named `SHUTTLE_<KEY>`, for example `SHUTTLE_RANDOM_SEED=42`. Empty ones
///    count as unset.
///
/// These two are equivalent:
///
/// ```toml
/// # shuttle.toml
/// random_seed = 42
/// max_steps = "continue:10000"
/// silence_warnings = true
/// ```
///
/// ```text
/// SHUTTLE_RANDOM_SEED=42 SHUTTLE_MAX_STEPS=continue:10000 SHUTTLE_SILENCE_WARNINGS=1
/// ```
///
/// Values are converted by the `config` crate: for example, a flag (a `bool` field) can be `true`,
/// `1`, `yes` or `on`, and `false`, `0`, `no` or `off`. A value that can't be converted makes
/// Shuttle panic.
///
/// [`config()`] is read once and cached, so changing an environment variable while a process runs
/// has no effect. The one exception is `SHUTTLE_ANNOTATION_FILE`, which is read again each time
/// (see [`annotation_file`](Config::annotation_file)).
///
/// Keys that Shuttle doesn't know are ignored, in the file as well as in the environment, so check
/// the spelling of keys in `shuttle.toml`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Config {
    /// Stack size allocated for each thread
    pub stack_size: usize,

    /// How to persist schedules when a test fails
    ///
    /// The key is `none`, `print`, `file`, or `file:<dir>` for files in `<dir>`. The `trace_dir`
    /// key (`SHUTTLE_TRACE_DIR`) also sets `file:<dir>`, unless `failure_persistence` is set in the
    /// same file or the environment.
    pub failure_persistence: FailurePersistence,

    /// Maximum number of steps a single iteration of a test can take, and how to react when the
    /// limit is reached
    ///
    /// The key is a number of steps to fail after, `continue:<steps>` to continue after that many
    /// steps instead, or `none`.
    pub max_steps: MaxSteps,

    /// Time limit for an entire test. If set, calls to [`crate::runtime::runner::Runner::run`] will return when the time
    /// limit is exceeded or the [`Scheduler`](crate::scheduler::Scheduler) chooses to stop (e.g.,
    /// by hitting its maximum number of iterations), whichever comes first. This time limit will
    /// not abort a currently running test iteration; the limit is only checked between iterations.
    ///
    /// The key is `timeout_secs` (`SHUTTLE_TIMEOUT_SECS`), a number of seconds. With a time limit,
    /// the `check` functions run as many iterations as fit in it.
    #[serde(rename = "timeout_secs", with = "seconds")]
    pub max_time: Option<std::time::Duration>,

    /// Whether to silence warnings about Shuttle behaviors that may miss bugs or introduce false
    /// positives:
    /// 1. Unsound implementation of `atomic` may miss bugs
    /// 2. `lazy_static` values are dropped at the end of an execution
    pub silence_warnings: bool,

    /// Whether to call the `Span::record()` method to update the step count (`i`) of the `Span`
    /// containing the `TaskId` and the current step count for the given `TaskId`.
    /// If `false`, this `Span` will look like this: `step{task=1}`, and if `true`, this `Span`
    /// will look something like this: `step{task=1 i=3 i=9 i=12}`, or, if a `Subscriber` which
    /// overwrites on calls to `span.record()` is used, something like this:
    /// ```text
    /// step{task=1 i=3}
    /// step{task=1 i=9}
    /// step{task=1 i=12}
    /// ```
    /// The reason this is a config option is that the most popular tracing `Subscriber`s, ie
    /// `tracing_subscriber::fmt`, appends to the span on calls to `record()` (instead of
    /// overwriting), which results in traces which are hard to read if the task is scheduled more
    /// than a few times.
    /// Thus: set `record_steps_in_span` to `true` if you want "append behavior", or if you are using
    /// a `Subscriber` which overwrites on calls to `record()` and want to display the current step
    /// count.
    pub record_steps_in_span: bool,

    /// The config to define how to handle ungraceful shutdowns, ie. when the test panics.
    ///
    /// Its fields are keys of their own: `immediately_return_on_panic` and
    /// `continuation_function_behavior` (`drop` or `leak`).
    #[serde(flatten)]
    pub ungraceful_shutdown_config: UngracefulShutdownConfig,

    /// Capture each task's backtrace and show it in failure messages. This is costly, so use it only
    /// when debugging.
    pub capture_backtrace: bool,

    /// Seed for the random, PCT and URW schedulers, replacing any seed given in code. TOML integers
    /// are signed, so in a file, put seeds above `i64::MAX` in quotes.
    pub random_seed: Option<u64>,

    /// Where an `AnnotationScheduler` writes its output, `annotated.json` if unset.
    ///
    /// Unlike the other keys, `SHUTTLE_ANNOTATION_FILE` is read again each time an
    /// `AnnotationScheduler` writes its output, so it can be changed while the process runs. When it
    /// isn't set, this field's value is used. All `AnnotationScheduler`s write to this one path, so
    /// if several write to the same file, for example in tests that run in parallel, only the last
    /// output is kept.
    pub annotation_file: Option<PathBuf>,

    /// A file the random scheduler writes each iteration's seed to.
    pub always_persist_seed: Option<PathBuf>,

    /// For the `check` functions: the number of iterations, replacing the count given in code.
    pub iterations: Option<usize>,

    /// For `check`: the name of the scheduler to run, `urw` if unset. The built-in ones are `urw`,
    /// `random`, `pct`, `dfs`, `round_robin` and `portfolio` (which runs `random` and `pct` in
    /// parallel); others can be registered as a `shuttle::scheduler::CustomScheduler`. Names are
    /// matched in any case. The other `check_*` functions panic if it names a different scheduler
    /// than theirs, unless `trace_file` is set.
    pub scheduler: Option<String>,

    /// For the `check` functions: the depth for the PCT scheduler, replacing the depth given in
    /// code (3 for `check`).
    pub pct_max_depth: Option<usize>,

    /// For the `check` functions: replay the schedule in this file instead of exploring. Failure
    /// persistence is turned off while replaying, since the schedule is already in a file.
    pub trace_file: Option<PathBuf>,

    /// For `shuttle-tokio` tests: install a tracing subscriber that discards all output.
    pub hide_trace: bool,

    /// For `shuttle-tokio`: the maximum number of ticks a `tokio::time::Interval` produces,
    /// unlimited (`usize::MAX`) by default.
    pub interval_ticks: usize,

    /// The keys Shuttle doesn't know, for custom schedulers to read with [`Config::get`].
    #[serde(flatten, skip_serializing)]
    extra: std::collections::HashMap<String, ::config::Value>,
}

std::thread_local! {
    pub static UNGRACEFUL_SHUTDOWN_CONFIG: Cell<UngracefulShutdownConfig> = const { Cell::new(UngracefulShutdownConfig::new()) };
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
/// What to do with what the unfinished tasks of a failed execution leave behind: the functions of
/// the tasks that never ran, and the futures of the future tasks that are waiting to be polled.
/// The stacks of a failed execution's other unfinished tasks are always leaked, and its task-local
/// values and statics are always dropped. Panics while dropping any of them are ignored, so that
/// the failure is what gets reported.
///
/// Modelled as a non-exhaustive enum because there are a couple of unimplemented behaviors, such as
/// returning the continuation function, or sending the function to a "sacrificial" thread to be dropped
pub enum ContinuationFunctionBehavior {
    /// Drop them, each on its task's own stack and as that task.
    Drop,
    /// Leak them.
    Leak,
}

impl ContinuationFunctionBehavior {
    /// Create a new default `ContinuationFunctionBehavior`
    pub const fn new() -> Self {
        // This is the default because most Shuttle tests are not written in a "collect" mode, meaning
        // the volume of leaks is low, and because we already default to leaking the continuation itself (via
        // `force_reset`), which is a much bigger memory leak.
        Self::Leak
    }

    /// Whether this leaks what it applies to, rather than dropping it.
    pub(crate) const fn leaks(self) -> bool {
        match self {
            Self::Drop => false,
            Self::Leak => true,
        }
    }
}

impl Default for ContinuationFunctionBehavior {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
/// The config to define how to handle ungraceful shutdowns, ie. when the test panics.
pub struct UngracefulShutdownConfig {
    /// By default (when this is `false`) when a task panics we will serialize the schedule, then
    /// continue scheduling until the panicking task has fully unwound its stack, and only then return.
    /// This is somewhat wasteful, and also exposes us to more chances of having the entire test abort,
    /// as we are running test code with `std::thread::panicking` (thus a second panic will be an abort).
    /// Setting this to `true` will cause scheduling to stop as soon as a task panics. Note that the chance of
    /// an abort (after serializing the schedule) is still present, as we will resume the unwind, and may panic
    /// while calling drop handlers.
    pub immediately_return_on_panic: bool,

    /// What to do with the functions of a failed execution's tasks that never ran, and with the
    /// futures of its future tasks that are waiting to be polled (see
    /// [`ContinuationFunctionBehavior`]).
    pub continuation_function_behavior: ContinuationFunctionBehavior,
}

impl UngracefulShutdownConfig {
    /// Create a new default `UngracefulShutdownConfig`
    pub const fn new() -> Self {
        Self {
            immediately_return_on_panic: false,
            continuation_function_behavior: ContinuationFunctionBehavior::new(),
        }
    }
}

impl Default for UngracefulShutdownConfig {
    fn default() -> Self {
        Self::new()
    }
}

/// The step bound of the default configuration.
pub(crate) const DEFAULT_MAX_STEPS: usize = 1_000_000;

impl Config {
    /// Create a new default configuration
    pub fn new() -> Self {
        Self {
            // 2 MiB, the same as a thread from `std::thread::spawn`, so that code under test runs
            // out of stack where it would on a std thread.
            stack_size: 2 * 1024 * 1024,
            failure_persistence: FailurePersistence::Print,
            max_steps: MaxSteps::FailAfter(DEFAULT_MAX_STEPS),
            max_time: None,
            silence_warnings: false,
            record_steps_in_span: false,
            ungraceful_shutdown_config: UngracefulShutdownConfig::default(),
            capture_backtrace: false,
            random_seed: None,
            annotation_file: None,
            always_persist_seed: None,
            iterations: None,
            scheduler: None,
            pct_max_depth: None,
            trace_file: None,
            hide_trace: false,
            interval_ticks: usize::MAX,
            extra: Default::default(),
        }
    }

    /// The value of `key`, a key Shuttle doesn't use itself, converted to `T`. This is how a custom
    /// scheduler reads its own settings: `[my_scheduler]` with `depth = 3` in `shuttle.toml`, or
    /// `SHUTTLE_MY_SCHEDULER__DEPTH=3`, is `get::<MyArgs>("my_scheduler")`. `None` if `key` isn't
    /// set.
    ///
    /// # Panics
    ///
    /// Panics if the value of `key` can't be converted to `T`.
    pub fn get<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        let value = self.extra.get(key)?.clone();
        Some(
            value
                .try_deserialize()
                .unwrap_or_else(|err| panic!("invalid Shuttle configuration for `{key}`: {err}")),
        )
    }

    /// This configuration with the keys set in the settings file and in `SHUTTLE_*` environment
    /// variables replacing its fields (see [`Config`]). Fields whose keys aren't set keep their
    /// value.
    ///
    /// # Panics
    ///
    /// Panics if the settings file can't be read (including a file named by `SHUTTLE_CONFIG_FILE`
    /// that doesn't exist) or parsed, or if it or an environment variable has a value that is not
    /// valid.
    pub fn with_env_overrides(self) -> Self {
        let (path, required) = config_file();
        self.layered(&path, required, None).unwrap_or_else(|err| {
            // The value could come from the file or from the environment, so name both.
            panic!(
                "invalid Shuttle configuration (from {} and the `SHUTTLE_*` environment variables): {err}",
                path.display()
            )
        })
    }

    /// This configuration, then the file at `path`, then the environment. `env` replaces the
    /// process environment when it is `Some`, so tests don't depend on it.
    fn layered(
        self,
        path: &Path,
        required: bool,
        env: Option<::config::Map<String, String>>,
    ) -> Result<Self, ::config::ConfigError> {
        let user = merged(path, required, env)?;
        let mut builder = ::config::Config::builder()
            .add_source(::config::Config::try_from(&self)?)
            .add_source(user.clone());
        // `trace_dir` is `file:<dir>`, unless `failure_persistence` is set too.
        if let Ok(dir) = user.get::<Option<PathBuf>>("trace_dir") {
            let dir = dir.filter(|dir| !dir.as_os_str().is_empty());
            if let (Some(dir), Err(_)) = (dir, user.get::<::config::Value>("failure_persistence")) {
                builder = builder.set_override("failure_persistence", format!("file:{}", dir.display()))?;
            }
        }
        builder.build()?.try_deserialize()
    }
}

/// The configuration that Shuttle's `check` functions run with: [`Config::new`] with the settings
/// file and the `SHUTTLE_*` environment variables applied (see [`Config`]). It is read the first
/// time this is called and cached after that.
///
/// # Panics
///
/// Panics as [`Config::with_env_overrides`] does.
pub fn config() -> &'static Config {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    CONFIG.get_or_init(|| Config::new().with_env_overrides())
}

impl Default for Config {
    fn default() -> Self {
        Self::new()
    }
}

/// Specifies how to persist schedules when a Shuttle test fails
///
/// By default, schedules are printed to stdout/stderr, and can be replayed using `replay`.
/// Optionally, they can instead be persisted to a file and replayed using `replay_from_file`,
/// which can be useful if the schedule is too large to conveniently include in a call to
/// `replay`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FailurePersistence {
    /// Do not persist failing schedules
    None,
    /// Print failing schedules to stdout/stderr
    Print,
    /// Persist schedules as files in the given directory, or the current directory if None.
    File(Option<std::path::PathBuf>),
}

/// Specifies an upper bound on the number of steps a single iteration of a Shuttle test can take,
/// and how to react when the bound is reached.
///
/// A "step" is an atomic region (all the code between two yieldpoints). For example, all the
/// (non-concurrency-operation) code between acquiring and releasing a `Mutex` is a single step.
/// Shuttle can bound the maximum number of steps a single test iteration can take to prevent
/// infinite loops. If the bound is hit, the test can either fail (`FailAfter`) or continue to the
/// next iteration (`ContinueAfter`).
///
/// The steps bound can be used to protect against livelock and fairness issues. For example, if a
/// thread is waiting for another thread to make progress, but the chosen `Scheduler` never
/// schedules that thread, a livelock occurs and the test will not terminate without a step bound.
///
/// By default, Shuttle fails a test after 1,000,000 steps.
///
/// The bound applies to the destructors that run when an execution is torn down too, whose
/// scheduling points count as steps: a destructor that spins fails the test. Under `ContinueAfter`,
/// they get at least the default 1,000,000 steps, because teardown cannot stop and continue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MaxSteps {
    /// Do not enforce any bound on the maximum number of steps
    None,
    /// Fail the test (by panicking) after the given number of steps
    FailAfter(usize),
    /// When the given number of steps is reached, stop the current iteration of the test and
    /// begin a new iteration
    ContinueAfter(usize),
}

impl Serialize for FailurePersistence {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_str("none"),
            Self::Print => serializer.serialize_str("print"),
            Self::File(None) => serializer.serialize_str("file"),
            Self::File(Some(dir)) => serializer.serialize_str(&format!("file:{}", dir.display())),
        }
    }
}

impl<'de> Deserialize<'de> for FailurePersistence {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "none" => Ok(Self::None),
            "print" => Ok(Self::Print),
            "file" => Ok(Self::File(None)),
            _ => match value.strip_prefix("file:") {
                Some(dir) => Ok(Self::File(Some(dir.into()))),
                None => Err(serde::de::Error::custom(format!(
                    "{value:?} is not `none`, `print`, `file` or `file:<dir>`"
                ))),
            },
        }
    }
}

impl Serialize for MaxSteps {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => serializer.serialize_str("none"),
            Self::FailAfter(steps) => serializer.serialize_u64(*steps as u64),
            Self::ContinueAfter(steps) => serializer.serialize_str(&format!("continue:{steps}")),
        }
    }
}

impl<'de> Deserialize<'de> for MaxSteps {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        let (continue_after, steps) = match value.strip_prefix("continue:") {
            Some(steps) => (true, steps),
            None if value == "none" => return Ok(Self::None),
            None => (false, value.as_str()),
        };
        let steps = steps.parse().map_err(|_| {
            serde::de::Error::custom(format!(
                "{value:?} is not a number of steps, `continue:<steps>` or `none`"
            ))
        })?;
        Ok(if continue_after {
            Self::ContinueAfter(steps)
        } else {
            Self::FailAfter(steps)
        })
    }
}

/// Prefix for every Shuttle environment variable.
const ENV_PREFIX: &str = "SHUTTLE";

/// Environment variable that names the settings file, in place of the default.
const CONFIG_FILE_ENV: &str = "SHUTTLE_CONFIG_FILE";

/// Settings file that is used when `SHUTTLE_CONFIG_FILE` is not set. It is optional.
const DEFAULT_CONFIG_FILE: &str = "shuttle.toml";

/// The settings file to read, and whether it must exist.
fn config_file() -> (PathBuf, bool) {
    match std::env::var_os(CONFIG_FILE_ENV).filter(|path| !path.is_empty()) {
        Some(path) => (path.into(), true),
        None => (DEFAULT_CONFIG_FILE.into(), false),
    }
}

/// The settings file at `path` and then the environment, merged but not yet deserialized. `env`
/// replaces the process environment when it is `Some`.
fn merged(
    path: &Path,
    required: bool,
    env: Option<::config::Map<String, String>>,
) -> Result<::config::Config, ::config::ConfigError> {
    ::config::Config::builder()
        .add_source(
            ::config::File::from(path)
                .format(::config::FileFormat::Toml)
                .required(required),
        )
        // No separator: `SHUTTLE_MAX_STEPS` maps to `max_steps`, as the keys are flat. No
        // `try_parsing`: it would read seeds above `i64::MAX` as `f64` and lose precision.
        .add_source(
            ::config::Environment::with_prefix(ENV_PREFIX)
                .prefix_separator("_")
                // `SHUTTLE_MY_SCHEDULER__DEPTH` is `my_scheduler.depth`, for keys read with `get`.
                .separator("__")
                .ignore_empty(true)
                .source(env),
        )
        .build()
}

/// `max_time` as the `timeout_secs` key: a number of seconds.
mod seconds {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::Duration;

    pub(super) fn serialize<S: Serializer>(value: &Option<Duration>, serializer: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(duration) => serializer.serialize_some(&duration.as_secs_f64()),
            None => serializer.serialize_none(),
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Duration>, D::Error> {
        Option::<f64>::deserialize(deserializer)?
            .map(|secs| {
                Duration::try_from_secs_f64(secs)
                    .map_err(|_| serde::de::Error::custom(format!("{secs} is not a number of seconds")))
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// `base` with only `vars` as the environment, and no settings file.
    fn with_env(base: Config, vars: &[(&str, &str)]) -> Result<Config, ::config::ConfigError> {
        let env = vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        base.layered(Path::new("does-not-exist.toml"), false, Some(env))
    }

    #[test]
    fn unset_keys_keep_the_value_from_code() {
        let mut base = Config::new();
        base.max_steps = MaxSteps::FailAfter(10_000_000);
        base.failure_persistence = FailurePersistence::File(Some("/code".into()));
        base.max_time = Some(Duration::from_millis(1500));
        base.random_seed = Some(u64::MAX);
        base.scheduler = Some("round_robin".into());
        base.ungraceful_shutdown_config.continuation_function_behavior = ContinuationFunctionBehavior::Drop;
        let config = with_env(base, &[]).unwrap();
        assert_eq!(config.max_steps, MaxSteps::FailAfter(10_000_000));
        assert_eq!(
            config.failure_persistence,
            FailurePersistence::File(Some("/code".into()))
        );
        assert_eq!(config.max_time, Some(Duration::from_millis(1500)));
        assert_eq!(config.random_seed, Some(u64::MAX));
        assert_eq!(config.scheduler.as_deref(), Some("round_robin"));
        assert!(!config.ungraceful_shutdown_config.continuation_function_behavior.leaks());
        assert_eq!(config.stack_size, Config::new().stack_size);
    }

    #[test]
    fn file_and_env_set_fields_and_env_wins() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shuttle.toml");
        std::fs::write(
            &path,
            "max_steps = \"continue:10\"\nsilence_warnings = true\nscheduler = \"PCT\"\niterations = 7",
        )
        .unwrap();
        let env = [
            ("SHUTTLE_ITERATIONS", "20"),
            ("SHUTTLE_TIMEOUT_SECS", "0.5"),
            ("SHUTTLE_RANDOM_SEED", "18446744073709551615"),
            ("SHUTTLE_HIDE_TRACE", "yes"),
        ];
        let env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let config = Config::new().layered(&path, true, Some(env)).unwrap();
        assert_eq!(config.max_steps, MaxSteps::ContinueAfter(10));
        assert!(config.silence_warnings);
        assert!(config.hide_trace);
        assert_eq!(config.scheduler.as_deref(), Some("PCT"));
        assert_eq!(config.iterations, Some(20));
        assert_eq!(config.max_time, Some(Duration::from_millis(500)));
        assert_eq!(config.random_seed, Some(u64::MAX));
    }

    #[test]
    fn max_steps_and_failure_persistence_keys() {
        let max_steps = |v| with_env(Config::new(), &[("SHUTTLE_MAX_STEPS", v)]).map(|c| c.max_steps);
        assert_eq!(max_steps("7").unwrap(), MaxSteps::FailAfter(7));
        assert_eq!(max_steps("continue:7").unwrap(), MaxSteps::ContinueAfter(7));
        assert_eq!(max_steps("none").unwrap(), MaxSteps::None);
        assert!(max_steps("continue").is_err());

        let persistence = |vars: &[(&str, &str)]| with_env(Config::new(), vars).unwrap().failure_persistence;
        assert_eq!(
            persistence(&[("SHUTTLE_FAILURE_PERSISTENCE", "none")]),
            FailurePersistence::None
        );
        assert_eq!(
            persistence(&[("SHUTTLE_TRACE_DIR", "/x")]),
            FailurePersistence::File(Some("/x".into()))
        );
        assert_eq!(
            persistence(&[("SHUTTLE_TRACE_DIR", "/x"), ("SHUTTLE_FAILURE_PERSISTENCE", "print")]),
            FailurePersistence::Print
        );
    }
}
