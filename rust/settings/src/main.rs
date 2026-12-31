mod catalog;
mod display;
mod ipc;
mod playback;
mod portal;
mod power;
mod prefs;
mod pulse;

use anyhow::{Result, ensure};
use gio::{DBusCallFlags, DBusConnection, DBusConnectionFlags};
use glib::{MainLoop, future_with_timeout, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::Path,
    rc::Rc,
    time::Duration,
};

fn read_config(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.is_file(), "Expected a regular settings file");
    let mut data = Vec::new();
    fs::File::open(path)?.take(65537).read_to_end(&mut data)?;
    ensure!(data.len() <= 65536, "Settings file exceeds 64 KiB");
    Ok(data)
}

async fn connect_bus(which: gio::BusType) -> Result<DBusConnection> {
    let address = gio::dbus_address_get_for_bus_sync(which, gio::Cancellable::NONE)?;
    let flags =
        DBusConnectionFlags::AUTHENTICATION_CLIENT | DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
    let bus = future_with_timeout(
        Duration::from_secs(2),
        DBusConnection::for_address_future(&address, flags, None),
    )
    .await??;
    bus.set_exit_on_close(false);
    Ok(bus)
}

// Only the compositor can assign the session X display. Never copy inherited
// DISPLAY or unrelated desktop sockets into activation requests.
#[derive(Default)]
struct Activation {
    bus: RefCell<Option<DBusConnection>>,
    display: RefCell<Option<String>>,
    pending: Cell<bool>,
}

fn x11_display(event: &serde_json::Value) -> Option<&str> {
    if event["locked"] == true {
        return None;
    }
    let value = event.get("x11_display")?;
    if value.is_null() {
        return Some("");
    }
    let name = value.as_str()?;
    let number = name.strip_prefix(':')?;
    (number.len() <= 10
        && number.bytes().all(|c| c.is_ascii_digit())
        && number.parse::<u32>().is_ok())
    .then_some(name)
}

impl Activation {
    fn update(self: &Rc<Self>, event: &serde_json::Value) {
        if let Some(name) = x11_display(event)
            && self.display.borrow().as_deref() != Some(name)
        {
            self.display.replace(Some(name.to_owned()));
            self.schedule();
        }
    }

    fn schedule(self: &Rc<Self>) {
        let Some(bus) = self.bus.borrow().clone() else {
            return;
        };
        if self.pending.replace(true) {
            return;
        }
        let state = self.clone();
        glib::spawn_future_local(async move {
            // Serialize disconnect/reconnect so a slow user bus cannot overwrite a newer display.
            loop {
                let current = state.display.borrow().clone();
                if let Some(name) = current.as_deref() {
                    activate(&bus, Some(name)).await;
                }
                if *state.display.borrow() == current {
                    break;
                }
            }
            state.pending.set(false);
        });
    }
}

async fn activate(bus: &DBusConnection, display: Option<&str>) {
    let values: BTreeMap<_, _> = if let Some(name) = display {
        BTreeMap::from([("DISPLAY", name.to_owned())])
    } else {
        [
            "WAYLAND_DISPLAY",
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_TYPE",
            "XDG_SESSION_DESKTOP",
            "DESKTOP_SESSION",
        ]
        .into_iter()
        .filter_map(|name| Some((name, env::var(name).ok()?)))
        .collect()
    };
    // D-Bus has no unset operation. An empty DISPLAY clears the old endpoint.
    let (method, list) = if display == Some("") {
        ("UnsetEnvironment", vec!["DISPLAY".to_owned()])
    } else {
        (
            "SetEnvironment",
            values
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>(),
        )
    };
    let activation = bus
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "UpdateActivationEnvironment",
            Some(&(values,).to_variant()),
            None,
            DBusCallFlags::NO_AUTO_START,
            2000,
        )
        .await;
    if let Err(error) = &activation {
        eprintln!("picklede-settings: activation: {error}");
    }
    // The user service manager is optional on private seats.
    let manager = bus
        .call_future(
            Some("org.freedesktop.systemd1"),
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
            method,
            Some(&(list,).to_variant()),
            None,
            DBusCallFlags::NO_AUTO_START,
            2000,
        )
        .await;
    if display.is_none() && activation.is_ok() && manager.is_ok() {
        portal::check(bus).await;
    }
}

async fn display_service(
    ctl: Rc<ipc::Endpoint>,
    activation: Rc<Activation>,
) -> Result<Rc<display::Displays>> {
    if let Err(error) = display::restore(&ctl).await {
        eprintln!("picklede-settings: saved layout: {error}");
    }
    let bus = connect_bus(gio::BusType::Session).await?;
    if env::var_os("PICKLEDE_PREVIEW_DIR").is_none_or(|v| v.is_empty()) {
        activation.bus.replace(Some(bus.clone()));
        activation.schedule();
        let initial = bus.clone();
        glib::spawn_future_local(async move { activate(&initial, None).await });
    }
    display::Displays::start(ctl, bus).await
}

fn main() -> Result<()> {
    let ctl = Rc::new(ipc::Endpoint::from_env()?);
    let main_loop = MainLoop::new(None, false);
    let _catalog = catalog::start();
    let quit = {
        let ctl = ctl.clone();
        let event_loop = main_loop.clone();
        move || {
            if !ctl.current() {
                event_loop.quit();
            }
        }
    };
    let monitor = ctl.monitor(quit.clone()).ok();
    let fallback = monitor.is_none().then(|| {
        glib::timeout_add_seconds_local(1, move || {
            quit();
            glib::ControlFlow::Continue
        })
    });
    let prefs = prefs::Settings::new(ctl.clone());
    prefs.request(true);
    let activation = Rc::new(Activation::default());
    let displays = Rc::new(RefCell::new(None));
    let power = Rc::new(RefCell::new(None));
    let mut _playback = None;
    if env::var("PICKLEDE_SESSION").as_deref() == Ok("1") {
        if env::var_os("PICKLEDE_PREVIEW_DIR").is_none_or(|v| v.is_empty()) {
            match playback::Playback::watch() {
                Ok(service) => _playback = Some(service),
                Err(error) => eprintln!("picklede-settings: playback: {error}"),
            }
        }
        let owner = displays.clone();
        let display_ctl = ctl.clone();
        let session = activation.clone();
        glib::spawn_future_local(async move {
            match display_service(display_ctl, session).await {
                Ok(service) => *owner.borrow_mut() = Some(service),
                Err(error) => eprintln!("picklede-settings: DisplayConfig: {error}"),
            }
        });
        let owner = power.clone();
        let power_ctl = ctl.clone();
        let power_prefs = prefs.clone();
        glib::spawn_future_local(async move {
            match power::start(power_ctl, power_prefs).await {
                Ok(service) => *owner.borrow_mut() = Some(service),
                Err(error) => eprintln!("picklede-settings: login: {error}"),
            }
        });
    }
    let event_loop = main_loop.clone();
    glib::spawn_future_local(async move {
        ctl.watch(|event| {
            activation.update(&event);
            prefs.update(&event);
            if let Some(display) = displays.borrow().as_ref() {
                display.notify(&event);
            }
        })
        .await;
        event_loop.quit();
    });
    main_loop.run();
    if let Some(source) = fallback {
        source.remove();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn activation_only_accepts_local_numeric_displays() {
        assert_eq!(x11_display(&json!({"x11_display": ":17"})), Some(":17"));
        assert_eq!(x11_display(&json!({"x11_display": null})), Some(""));
        assert_eq!(
            x11_display(&json!({"locked": true, "x11_display": null})),
            None
        );
        assert_eq!(x11_display(&json!({"locked": true})), None);
        for bad in [
            "",
            "17",
            ":",
            ":+7",
            ":3.0",
            "host:3",
            ":1\n",
            ":4294967296",
            ":３",
        ] {
            assert_eq!(x11_display(&json!({"x11_display": bad})), None);
        }
    }
}
