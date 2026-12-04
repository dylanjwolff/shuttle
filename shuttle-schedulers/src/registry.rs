use shuttle_engine::scheduler::Scheduler;
use shuttle_engine::Config;

/// A scheduler that the `scheduler` key of the configuration (`SHUTTLE_SCHEDULER`) can name, in
/// addition to Shuttle's own. Register one with `inventory::submit!`:
///
/// ```ignore
/// shuttle::inventory::submit!(shuttle::scheduler::CustomScheduler {
///     name: "my_scheduler",
///     build: |config, seed, iterations| Box::new(MyScheduler::new(config.get("my_scheduler"), seed, iterations)),
/// });
/// ```
///
/// `build` gets the configuration (where [`Config::get`] reads the scheduler's own keys), the seed,
/// and the number of iterations to run.
#[derive(Debug)]
pub struct CustomScheduler {
    /// The name the `scheduler` key uses.
    pub name: &'static str,
    /// Build the scheduler.
    pub build: fn(&Config, u64, usize) -> Box<dyn Scheduler + Send>,
}

inventory::collect!(CustomScheduler);

/// The custom scheduler registered as `name`, if there is one.
pub(crate) fn find(name: &str) -> Option<&'static CustomScheduler> {
    inventory::iter::<CustomScheduler>().find(|scheduler| scheduler.name == name)
}
