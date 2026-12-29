//! Bluetooth management. BlueZ owns radio state and pairing records.
use crate::{
    config,
    services::{self, Properties},
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{
    gio,
    glib::{self, Variant, variant::ObjectPath},
    prelude::*,
};
use std::{collections::BTreeMap, time::Duration};

mod agent;

const NAME: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
type Objects = BTreeMap<ObjectPath, BTreeMap<String, Properties>>;

#[derive(Clone, PartialEq)]
struct Radio {
    path: ObjectPath,
    powered: bool,
    busy: bool,
}

#[derive(Clone, PartialEq)]
struct Device {
    path: ObjectPath,
    adapter: ObjectPath,
    address: String,
    name: String,
    paired: bool,
    connected: bool,
    blocked: bool,
}

fn flag(data: &Properties, key: &str) -> Option<bool> {
    data.get(key)?.get::<bool>()
}

fn devices(data: &Objects) -> (Vec<Radio>, Vec<Device>) {
    let mut radios = Vec::new();
    let mut found = Vec::new();
    for (path, object) in data {
        if !path.starts_with("/org/bluez/") {
            continue;
        }
        if let Some(adapter) = object.get(ADAPTER)
            && let Some(powered) = flag(adapter, "Powered")
        {
            let busy = data.values().filter_map(|o| o.get(DEVICE)).any(|d| {
                d.get("Adapter")
                    .and_then(|v| v.get::<ObjectPath>())
                    .as_ref()
                    == Some(path)
                    && flag(d, "Connected") != Some(false)
            });
            radios.push(Radio {
                path: path.clone(),
                powered,
                busy,
            });
        }
        if let Some(item) = object.get(DEVICE)
            && let Some(adapter) = item.get("Adapter").and_then(|v| v.get::<ObjectPath>())
            && data.get(&adapter).is_some_and(|o| o.contains_key(ADAPTER))
            && let Some(address) = item.get("Address").and_then(Variant::str)
            && let Some(paired) = flag(item, "Paired")
            && let Some(connected) = flag(item, "Connected")
        {
            let name = item
                .get("Alias")
                .or_else(|| item.get("Name"))
                .and_then(Variant::str)
                .unwrap_or(address);
            found.push(Device {
                path: path.clone(),
                adapter,
                address: address.into(),
                name: name
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(100)
                    .collect(),
                paired,
                connected,
                blocked: flag(item, "Blocked").unwrap_or(true),
            });
        }
    }
    (radios, found)
}

// Discovery and the temporary pairing agent belong to this private bus connection.
// Losing the page drops the connection even if the action is still pending.
struct Link {
    bus: gio::DBusConnection,
    owner: String,
}
impl Drop for Link {
    fn drop(&mut self) {
        self.bus.close(gio::Cancellable::NONE, |_| {});
    }
}
impl Link {
    async fn open() -> Result<Self> {
        ensure!(config::in_session(), "Open this page in PickleDE.");
        let address =
            gio::dbus_address_get_for_bus_sync(gio::BusType::System, gio::Cancellable::NONE)?;
        let bus = glib::future_with_timeout(
            Duration::from_secs(3),
            gio::DBusConnection::for_address_future(
                &address,
                gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None,
            ),
        )
        .await
        .context("Bluetooth service timed out.")??;
        bus.set_exit_on_close(false);
        let (owner,) = bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "GetNameOwner",
                Some(&(NAME,).to_variant()),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                3000,
            )
            .await
            .context("BlueZ is unavailable. Check the Bluetooth service.")?
            .get::<(String,)>()
            .context("Invalid BlueZ owner.")?;
        Ok(Self { bus, owner })
    }
    async fn call(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        args: Option<&Variant>,
    ) -> Result<Variant> {
        self.bus
            .call_future(
                Some(&self.owner),
                path,
                interface,
                method,
                args,
                None,
                gio::DBusCallFlags::NO_AUTO_START
                    | gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                if method == "Pair" { 60000 } else { 5000 },
            )
            .await
            .context("BlueZ could not complete the request. Check permissions and device status.")
    }
    async fn list(&self) -> Result<(Vec<Radio>, Vec<Device>)> {
        let (objects,) = self
            .call(
                "/",
                "org.freedesktop.DBus.ObjectManager",
                "GetManagedObjects",
                None,
            )
            .await?
            .get::<(Objects,)>()
            .context("Invalid Bluetooth device list.")?;
        Ok(devices(&objects))
    }
}

#[derive(Clone)]
enum Action {
    Power(Radio),
    Scan(Radio),
    Pair(Device),
    Forget(Device),
}

async fn run(action: Action, status: &gtk::Label, prompt: &gtk::Box) -> Result<&'static str> {
    let link = Link::open().await?;
    let (radios, items) = link.list().await?;
    let stale = "Bluetooth devices changed. Refresh before continuing.";
    match action {
        Action::Power(radio) => {
            ensure!(
                radios.contains(&radio) && (!radio.powered || !radio.busy),
                stale
            );
            link.call(
                &radio.path,
                "org.freedesktop.DBus.Properties",
                "Set",
                Some(&(ADAPTER, "Powered", (!radio.powered).to_variant()).to_variant()),
            )
            .await?;
            ensure!(
                link.list()
                    .await?
                    .0
                    .iter()
                    .any(|r| r.path == radio.path && r.powered != radio.powered),
                "Adapter power change was not confirmed. Refresh to check."
            );
            Ok("Adapter power changed.")
        }
        Action::Scan(radio) => {
            ensure!(radios.contains(&radio) && radio.powered, stale);
            link.call(&radio.path, ADAPTER, "StartDiscovery", None)
                .await?;
            status.set_label("Scanning for nearby devices for eight seconds…");
            glib::timeout_future(Duration::from_secs(8)).await;
            link.call(&radio.path, ADAPTER, "StopDiscovery", None)
                .await?;
            Ok("Scan complete.")
        }
        Action::Pair(device) => {
            ensure!(
                items.contains(&device)
                    && !device.paired
                    && !device.blocked
                    && radios.iter().any(|r| r.powered && r.path == device.adapter),
                stale
            );
            status.set_label(&format!(
                "Pairing with {}  ·  {}",
                device.name, device.address
            ));
            agent::pair(&link, &device, prompt).await?;
            Ok("Pairing confirmed by BlueZ.")
        }
        Action::Forget(device) => {
            ensure!(
                items.contains(&device) && device.paired && !device.connected,
                stale
            );
            link.call(
                &device.adapter,
                ADAPTER,
                "RemoveDevice",
                Some(&(device.path.clone(),).to_variant()),
            )
            .await?;
            ensure!(
                !link
                    .list()
                    .await?
                    .1
                    .iter()
                    .any(|d| d.adapter == device.adapter
                        && d.address == device.address
                        && d.paired),
                "The device still appears paired. Refresh and check."
            );
            Ok("Device forgotten.")
        }
    }
}

fn start(ui: &Model, area: &gtk::Box, action: Action) {
    if area.root().is_none() {
        return;
    }
    ui::empty(area);
    let status = ui::label("Checking device…", "muted");
    status.set_widget_name("pairing-progress");
    area.append(&status);
    let prompt = ui::vbox(6);
    area.append(&prompt);
    if matches!(action, Action::Scan(_) | Action::Pair(_)) {
        let editor = ui.clone();
        let cancel = ui::button("Stop and refresh", move || editor.refresh());
        cancel.set_widget_name("pairing-stop");
        area.append(&cancel);
    }
    let weak = area.downgrade();
    let editor = ui.clone();
    services::load(area, async move {
        let result = run(action, &status, &prompt).await;
        if weak.upgrade().is_some_and(|b| b.root().is_some()) {
            editor.refresh();
            match result {
                Ok(message) => editor.note(message, false),
                Err(error) => editor.note(&error.to_string(), true),
            }
        }
    });
}

fn show(ui: &Model, area: &gtk::Box, radios: Vec<Radio>, devices: Vec<Device>) {
    if radios.is_empty() {
        area.append(&ui::label("No Bluetooth adapter found.", "muted"));
        return;
    }
    let button = |title: &str, name: &str, action: Action| {
        let editor = ui.clone();
        let weak = area.downgrade();
        let b = ui::button(title, move || {
            if let Some(parent) = weak.upgrade() {
                start(&editor, &parent, action.clone());
            }
        });
        b.set_widget_name(name);
        b
    };
    for radio in radios {
        let power = button(
            if radio.powered { "Turn off" } else { "Turn on" },
            "pairing-power",
            Action::Power(radio.clone()),
        );
        power.set_sensitive(!radio.powered || !radio.busy);
        let hint = if radio.busy {
            "Disconnect devices before turning off."
        } else if radio.powered {
            "On"
        } else {
            "Off"
        };
        let controls = ui::hbox(6);
        controls.append(&power);
        if radio.powered {
            controls.append(&button("Scan", "pairing-scan", Action::Scan(radio.clone())));
        }
        ui::row(
            area,
            &format!(
                "Adapter {}",
                radio.path.rsplit('/').next().unwrap_or_default()
            ),
            hint,
            &controls,
        );
        for device in devices.iter().filter(|d| d.adapter == radio.path) {
            let note = if device.connected {
                "Connected"
            } else if device.blocked {
                "Blocked"
            } else if device.paired {
                "Paired"
            } else {
                "Nearby"
            };
            let details = format!("{note}  ·  {}", device.address);
            if device.paired && !device.connected {
                let forget = button("Forget", "pairing-forget", Action::Forget(device.clone()));
                forget.set_sensitive(false);
                let check = gtk::CheckButton::with_label("Remove pairing");
                check.set_widget_name("pairing-confirm-forget");
                let b = forget.clone();
                check.connect_toggled(move |toggle| b.set_sensitive(toggle.is_active()));
                let controls = ui::hbox(6);
                controls.append(&check);
                controls.append(&forget);
                ui::row(area, &device.name, &details, &controls);
            } else if !device.paired && !device.blocked && radio.powered {
                let pair = button("Pair", "pairing-begin", Action::Pair(device.clone()));
                ui::row(area, &device.name, &details, &pair);
            } else {
                ui::row(area, &device.name, &details, &ui::label(note, "muted"));
            }
        }
    }
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Bluetooth Devices",
        "Scan only when ready. Disconnect devices before removing a saved pairing.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Paired devices",
        "Use Bluetooth for connections.",
        &ui::button("Bluetooth", move || editor.go("Bluetooth")),
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Bluetooth devices are unavailable in preview.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("pairing-refresh");
    area.append(&refresh);
    let body = ui::vbox(6);
    area.append(&body);
    let weak = body.downgrade();
    let editor = ui.clone();
    services::load(&body, async move {
        let result = async { Link::open().await?.list().await }.await;
        let Some(body) = weak.upgrade().filter(|b| b.root().is_some()) else {
            return;
        };
        match result {
            Ok((radios, devices)) => show(&editor, &body, radios, devices),
            Err(error) => body.append(&ui::label(&error.to_string(), "muted")),
        }
    });
}
