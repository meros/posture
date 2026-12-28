//! Follows the state of every module, for the bar and the panel of one
//! process. Everything is pushed: the state file and the log by a watch on
//! their directory, a unit by systemd's signals.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime};

use posture_base_core::service::{Changes, Observed};
use posture_base_core::spawn::{Timeout, spawn_work};
use posture_base_core::watch::{self, Monitors};
use posture_system::systemd::{Verb, start_together};

use crate::describe::{Command, Module, Source};
use crate::job::{self, Job};
use crate::state::{State, Status};
use crate::unit;

/// A page that is opened again within this does not refresh again.
const REFRESH_REST: Duration = Duration::from_secs(10);
/// The longest wait for a state to grow old. The timer stands still while the
/// computer sleeps, so a long one is aimed again on the way.
const AGE_CHECK: Duration = Duration::from_secs(3600);

/// The modules of this process.
pub struct Modules(Vec<Rc<Live>>);

/// One module and how it is now.
pub struct Live {
    pub module: &'static Module,
    state: Observed<State>,
    job: Observed<Job>,
    refreshed: Cell<Option<Instant>>,
    ageing: Timeout,
    /// What keeps the watches alive.
    monitors: RefCell<Vec<Monitors>>,
    unit: RefCell<Option<unit::Follow>>,
}

impl Modules {
    pub fn start(modules: &'static [Module]) -> Rc<Modules> {
        Rc::new(Modules(modules.iter().map(Live::start).collect()))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Rc<Live>> {
        self.0.iter()
    }
}

impl Live {
    fn start(module: &'static Module) -> Rc<Live> {
        let live = Rc::new(Live {
            module,
            state: Observed::new(State::default()),
            job: Observed::new(Job::None),
            refreshed: Cell::new(None),
            ageing: Timeout::new(),
            monitors: RefCell::default(),
            unit: RefCell::default(),
        });
        match &module.source {
            Source::File(path) => {
                live.read_file();
                let weak = Rc::downgrade(&live);
                let monitor = watch::files(std::slice::from_ref(path), move || {
                    if let Some(live) = weak.upgrade() {
                        live.read_file();
                    }
                });
                live.monitors.borrow_mut().push(monitor);
            }
            Source::Unit(unit) => {
                let weak = Rc::downgrade(&live);
                let name = unit.name().to_string();
                let follow = unit::follow(unit, move |load, active| {
                    if let Some(live) = weak.upgrade() {
                        live.state
                            .set_if_changed(State::of_unit(&name, load, active));
                    }
                });
                live.unit.replace(Some(follow));
            }
        }
        if live.has_commands() {
            live.follow_log();
        }
        live
    }

    fn has_commands(&self) -> bool {
        let mut actions = self.module.actions.values();
        actions.any(|a| matches!(a.command, Command::Run(_)))
    }

    fn follow_log(self: &Rc<Self>) {
        let log = job::log_path(self.module.id);
        if let Err(e) = job::make_log_dir(&log) {
            log::warn!("module {}: {e}", self.module.id);
        }
        let weak = Rc::downgrade(self);
        let monitor = watch::files(&[log], move || {
            if let Some(live) = weak.upgrade() {
                live.read_job();
            }
        });
        self.monitors.borrow_mut().push(monitor);
        self.read_job();
    }

    fn read_job(self: &Rc<Self>) {
        let (id, live) = (self.module.id, self.clone());
        spawn_work(
            move || job::read(id),
            move |job| {
                live.job.set_if_changed(job);
            },
        );
    }

    fn read_file(self: &Rc<Self>) {
        let Source::File(path) = &self.module.source else {
            return;
        };
        let (mut state, written) = State::read(self.module.id, path);
        self.ageing.cancel();
        if let (Some(limit), Some(written)) = (self.module.stale_after_s, written) {
            let limit = Duration::from_secs(limit);
            // A file from the future is as new as can be.
            let age = SystemTime::now()
                .duration_since(written)
                .unwrap_or_default();
            state = state.aged(age, limit);
            if let Some(left) = limit.checked_sub(age).filter(|left| !left.is_zero()) {
                let weak = Rc::downgrade(self);
                self.ageing.arm(left.min(AGE_CHECK), move || {
                    if let Some(live) = weak.upgrade() {
                        live.read_file();
                    }
                });
            }
        }
        self.state.set_if_changed(state);
    }

    /// Called when the state or the job has changed.
    pub fn state_changes(&self) -> &Changes {
        self.state.changes()
    }

    pub fn job_changes(&self) -> &Changes {
        self.job.changes()
    }

    pub fn state(&self) -> State {
        self.state.with(Clone::clone)
    }

    pub fn job(&self) -> Job {
        self.job.with(Clone::clone)
    }

    /// Whether the bar has something to show.
    pub fn in_bar(&self) -> bool {
        let idle = self.state.with(|s| s.status == Status::Idle);
        crate::is_on(self.module.id) && (self.module.always_visible || !idle)
    }

    /// The actions that can be taken now, by name. A file says which. For a
    /// unit it follows from whether it runs.
    pub fn available(&self) -> Vec<&'static str> {
        let actions = &self.module.actions;
        self.state.with(|state| match &self.module.source {
            Source::File(_) => state
                .actions
                .iter()
                .filter_map(|name| Some(actions.get_key_value(name)?.0.as_str()))
                .collect(),
            Source::Unit(_) => actions
                .iter()
                .filter(|(_, a)| fits(&a.command, state.status))
                .map(|(name, _)| name.as_str())
                .collect(),
        })
    }

    /// The page opened: bring the state up to date.
    pub fn refresh(self: &Rc<Self>) {
        self.read_file();
        if self.has_commands() {
            self.read_job();
        }
        let Some(command) = &self.module.refresh else {
            return;
        };
        let now = Instant::now();
        if self
            .refreshed
            .get()
            .is_some_and(|at| now - at < REFRESH_REST)
        {
            return;
        }
        self.refreshed.set(Some(now));
        let id = self.module.id;
        spawn_work(
            move || match command {
                Command::Run(argv) => job::refresh(id, argv),
                Command::Units(units, verb) => start_together(units, *verb),
            },
            move |result| {
                if let Err(e) = result {
                    log::warn!("module {id}: refresh: {e}");
                }
            },
        );
    }

    /// Take the action `name`, and say when it has begun or why it has not.
    pub fn act(self: &Rc<Self>, name: &str, done: impl FnOnce(Result<(), String>) + 'static) {
        let Some((name, action)) = self.module.actions.get_key_value(name) else {
            return done(Err(format!("There is no action called {name}.")));
        };
        let (id, live) = (self.module.id, self.clone());
        spawn_work(
            move || match &action.command {
                Command::Run(argv) => job::start(id, name, argv),
                Command::Units(units, verb) => start_together(units, *verb),
            },
            move |result| {
                if let Err(e) = &result {
                    log::warn!("module {id}: {name}: {e}");
                }
                if matches!(action.command, Command::Run(_)) {
                    live.read_job();
                }
                done(result);
            },
        );
    }
}

/// Whether `command` makes sense for a unit in `status`.
fn fits(command: &Command, status: Status) -> bool {
    match command {
        Command::Units(_, Verb::Start) => {
            matches!(status, Status::Stopped | Status::Failed)
        }
        Command::Units(_, Verb::Stop) => matches!(status, Status::Idle | Status::Working),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::describe::parse;

    /// Let the main loop run until `ready`, for at most five seconds.
    fn wait(what: &str, ready: impl Fn() -> bool) {
        let context = glib::MainContext::default();
        let end = Instant::now() + Duration::from_secs(5);
        while !ready() {
            assert!(Instant::now() < end, "never happened: {what}");
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn describe(id: &str, text: serde_json::Value) -> &'static Module {
        Box::leak(Box::new(parse(id, &text.to_string()).unwrap()))
    }

    /// One test, because the watches need the one main context.
    #[test]
    fn a_state_file_is_followed_from_before_it_exists() {
        let dir = std::env::temp_dir().join(format!("posture-module-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("state.json");
        let live = Live::start(describe(
            "m",
            serde_json::json!({
                "version": 1, "id": "m", "title": "M", "stale_after_s": 3600,
                "state": { "file": file },
                "actions": { "go": { "label": "Go", "start": "m.service" } }
            }),
        ));
        assert_eq!(live.state().status, Status::Unknown);
        assert!(live.available().is_empty());

        // As a script writes it: beside it, then renamed over it.
        let write = |text: &str| {
            std::fs::write(dir.join("tmp"), text).unwrap();
            std::fs::rename(dir.join("tmp"), &file).unwrap();
        };
        write(r#"{"status":"ready","actions":["go","rm -rf"]}"#);
        wait("the new file is read", || {
            live.state().status == Status::Ready
        });
        assert_eq!(live.available(), ["go"], "only what the description has");
        assert!(live.in_bar());

        write(r#"{"status":"idle"}"#);
        wait("the replaced file is read", || {
            live.state().status == Status::Idle
        });
        assert!(!live.in_bar());

        write("nonsense");
        wait("a broken file is unknown", || {
            live.state().status == Status::Unknown
        });

        write(r#"{"status":"idle"}"#);
        let old = SystemTime::now() - Duration::from_secs(7200);
        std::fs::File::open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        wait("an old file is a warning", || {
            live.state().status == Status::Warning
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_unit_offers_what_changes_it() {
        let start = Command::Units(vec![], Verb::Start);
        let stop = Command::Units(vec![], Verb::Stop);
        assert!(fits(&start, Status::Stopped) && !fits(&stop, Status::Stopped));
        assert!(fits(&stop, Status::Idle) && !fits(&start, Status::Idle));
        assert!(fits(&start, Status::Failed));
        assert!(!fits(&start, Status::Unknown) && !fits(&stop, Status::Unknown));
        assert!(fits(&Command::Run(vec![]), Status::Unknown));
    }
}
