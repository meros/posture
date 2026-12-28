//! The state of a systemd unit, pushed. systemd signals a property's change
//! once somebody has subscribed, so nothing here polls.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use glib::prelude::*;
use glib::variant::ObjectPath;

use posture_system::systemd::{Manager, Unit};

const SYSTEMD: &str = "org.freedesktop.systemd1";
const UNIT: &str = "org.freedesktop.systemd1.Unit";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TIMEOUT_MS: i32 = 5_000;

/// Follows one unit until it is dropped.
pub(crate) struct Follow(#[allow(dead_code)] Rc<()>);

/// Call `on_state` with the unit's `LoadState` and `ActiveState`, now and on
/// every change. Empty strings when systemd cannot be asked.
pub(crate) fn follow(unit: &Unit, on_state: impl Fn(&str, &str) + 'static) -> Follow {
    let alive = Rc::new(());
    let weak = Rc::downgrade(&alive);
    let unit = unit.clone();
    glib::spawn_future_local(async move {
        if let Err(e) = run(&unit, &weak, &on_state).await {
            log::warn!("module: {}: {e}", unit.name());
            if weak.strong_count() > 0 {
                on_state("", "");
            }
        }
    });
    Follow(alive)
}

async fn run(
    unit: &Unit,
    alive: &Weak<()>,
    on_state: &impl Fn(&str, &str),
) -> Result<(), glib::Error> {
    let bus = gio::bus_get_future(match unit.manager() {
        Manager::User => gio::BusType::Session,
        Manager::System => gio::BusType::System,
    })
    .await?;
    let manager = "/org/freedesktop/systemd1";
    let interface = "org.freedesktop.systemd1.Manager";
    call(&bus, manager, interface, "Subscribe", None).await?;
    // Loading it gives a path also for a unit that does not run, and for one
    // that does not exist, whose LoadState then says so.
    let name = (unit.name(),).to_variant();
    let path = call(&bus, manager, interface, "LoadUnit", Some(&name))
        .await?
        .child_value(0)
        .get::<ObjectPath>()
        .ok_or_else(|| glib::Error::new(gio::IOErrorEnum::InvalidData, "no path for the unit"))?;

    // Signals only raise a flag, so a burst is one read.
    let (changed, changes) = async_wake();
    let _subscription = bus.subscribe_to_signal(
        Some(SYSTEMD),
        Some(PROPERTIES),
        Some("PropertiesChanged"),
        Some(path.as_str()),
        None,
        gio::DBusSignalFlags::NONE,
        move |_| changed(),
    );
    loop {
        let load = property(&bus, path.as_str(), "LoadState").await?;
        let active = property(&bus, path.as_str(), "ActiveState").await?;
        if alive.strong_count() == 0 {
            return Ok(());
        }
        on_state(&load, &active);
        changes.wait().await;
    }
}

async fn property(
    bus: &gio::DBusConnection,
    path: &str,
    name: &str,
) -> Result<String, glib::Error> {
    let args = (UNIT, name).to_variant();
    let answer = call(bus, path, PROPERTIES, "Get", Some(&args)).await?;
    let value = answer.child_value(0).as_variant();
    Ok(value.and_then(|v| v.get::<String>()).unwrap_or_default())
}

async fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<&glib::Variant>,
) -> Result<glib::Variant, glib::Error> {
    bus.call_future(
        Some(SYSTEMD),
        path,
        interface,
        method,
        args,
        None,
        gio::DBusCallFlags::NONE,
        TIMEOUT_MS,
    )
    .await
}

/// A flag to raise from a callback, and the wait for it.
struct Wake {
    raised: Cell<bool>,
    waker: Cell<Option<std::task::Waker>>,
}

fn async_wake() -> (impl Fn() + 'static, Rc<Wake>) {
    let wake = Rc::new(Wake {
        raised: Cell::new(false),
        waker: Cell::new(None),
    });
    let raise = wake.clone();
    let raise = move || {
        raise.raised.set(true);
        if let Some(waker) = raise.waker.take() {
            waker.wake();
        }
    };
    (raise, wake)
}

impl Wake {
    async fn wait(&self) {
        std::future::poll_fn(|cx| {
            if self.raised.replace(false) {
                return std::task::Poll::Ready(());
            }
            self.waker.set(Some(cx.waker().clone()));
            std::task::Poll::Pending
        })
        .await;
    }
}
