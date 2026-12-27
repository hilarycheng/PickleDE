//! Event-driven Bluetooth and media widgets. Never start an absent system daemon.
use crate::{
    WeakApp,
    config::Item::{Bluetooth, Media},
    input::{LEFT, MIDDLE, RIGHT},
    model::{Glyph, Model, Reading, Tone},
};
use gio::{BusType, DBusCallFlags, DBusConnection, DBusSignalFlags, SignalSubscription};
use glib::{
    Variant,
    variant::{ObjectPath, ToVariant},
};
use std::{collections::HashMap, time::Duration};

pub const DBUS: &str = "org.freedesktop.DBus";
pub const BUS_PATH: &str = "/org/freedesktop/DBus";
pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const OBJECTS: &str = "org.freedesktop.DBus.ObjectManager";
const BLUEZ: &str = "org.bluez";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const MPRIS: &str = "/org/mpris/MediaPlayer2";
const PREFIX: &str = "org.mpris.MediaPlayer2.";
type Properties = HashMap<String, Variant>;

pub async fn query(
    bus: &DBusConnection,
    name: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<Variant>,
) -> Option<Variant> {
    bus.call_future(
        Some(name),
        path,
        iface,
        method,
        args.as_ref(),
        None,
        DBusCallFlags::NO_AUTO_START,
        1500,
    )
    .await
    .ok()
}
pub fn send(
    bus: &DBusConnection,
    name: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<Variant>,
) {
    bus.call(
        Some(name),
        path,
        iface,
        method,
        args.as_ref(),
        None,
        DBusCallFlags::NO_AUTO_START,
        1500,
        gio::Cancellable::NONE,
        |_| {},
    );
}

#[derive(Default)]
pub struct Devices {
    generation: u64,
    active: (bool, bool),
    session: Option<DBusConnection>,
    player: Option<String>,
    pending: [bool; 2],
    changed: [bool; 2],
    signals: Vec<SignalSubscription>,
}

impl Devices {
    pub fn configure(&mut self, model: &mut Model, weak: WeakApp) {
        let active = (model.cfg.has(Media), model.cfg.has(Bluetooth));
        if active == self.active {
            return;
        }
        let generation = self.generation + 1;
        *self = Self {
            generation,
            active,
            ..Self::default()
        };
        if active.1 {
            model.set(Bluetooth, bluetooth(None));
        }
        for (enabled, bus_type) in [(active.0, BusType::Session), (active.1, BusType::System)] {
            if !enabled {
                continue;
            }
            let weak = weak.clone();
            glib::MainContext::default().spawn_local(async move {
                let Ok(connection) = gio::bus_get_future(bus_type).await else {
                    return;
                };
                // Optional media and Bluetooth providers must not terminate the panel.
                connection.set_exit_on_close(false);
                let Some(rc) = weak.upgrade() else {
                    return;
                };
                let mut app = rc.borrow_mut();
                if app.bus.generation != generation {
                    return;
                }
                app.bus
                    .observe(weak, connection, bus_type == BusType::System);
            });
        }
    }

    fn observe(&mut self, weak: WeakApp, bus: DBusConnection, bt: bool) {
        if !bt {
            self.session = Some(bus.clone());
        }
        for (from, interface, member, arg) in if bt {
            [
                (Some(BLUEZ), OBJECTS, None, None),
                (Some(BLUEZ), PROPERTIES, Some("PropertiesChanged"), None),
                (Some(DBUS), DBUS, Some("NameOwnerChanged"), Some(BLUEZ)),
            ]
        } else {
            [
                (None, PROPERTIES, Some("PropertiesChanged"), Some(PLAYER)),
                (Some(DBUS), DBUS, Some("NameOwnerChanged"), None),
                (None, "", None, None),
            ]
        } {
            if interface.is_empty() {
                continue;
            }
            let weak = weak.clone();
            self.signals.push(bus.subscribe_to_signal(
                from,
                Some(interface),
                member,
                None,
                arg,
                DBusSignalFlags::NONE,
                move |signal| {
                    match signal.signal_name {
                        "NameOwnerChanged" if !bt => {
                            if !signal
                                .parameters
                                .try_child_value(0)
                                .is_some_and(|arg| arg.str().is_some_and(|s| s.starts_with(PREFIX)))
                            {
                                return;
                            }
                        }
                        "PropertiesChanged" => {
                            let Some(changes) = signal
                                .parameters
                                .try_child_value(1)
                                .and_then(|v| v.get::<Properties>())
                            else {
                                return;
                            };
                            let keys = if bt {
                                &["Connected", "Powered", "Alias"][..]
                            } else {
                                &["Metadata", "PlaybackStatus"][..]
                            };
                            if !keys.iter().any(|s| changes.contains_key(*s)) {
                                return;
                            }
                        }
                        _ => {}
                    }
                    if let Some(rc) = weak.upgrade() {
                        rc.borrow_mut()
                            .bus
                            .refresh(weak.clone(), signal.connection.clone(), bt);
                    }
                },
            ));
        }
        self.refresh(weak, bus, bt);
    }

    fn refresh(&mut self, weak: WeakApp, bus: DBusConnection, bt: bool) {
        let idx = usize::from(bt);
        if self.pending[idx] {
            self.changed[idx] = true;
            return;
        }
        self.pending[idx] = true;
        let generation = self.generation;
        glib::MainContext::default().spawn_local(async move {
            glib::timeout_future(Duration::from_millis(120)).await;
            if let Some(rc) = weak.upgrade() {
                let mut app = rc.borrow_mut();
                if app.bus.generation != generation {
                    return;
                }
                app.bus.changed[idx] = false;
            } else {
                return;
            }
            let (player, reading) = if bt {
                let reply = query(&bus, BLUEZ, "/", OBJECTS, "GetManagedObjects", None).await;
                (None, Some(bluetooth(reply)))
            } else {
                media(&bus).await
            };
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let mut app = rc.borrow_mut();
            if app.bus.generation != generation {
                return;
            }
            app.bus.pending[idx] = false;
            if !bt {
                app.bus.player = player;
            }
            let changed = if let Some(reading) = reading {
                app.model.set(if bt { Bluetooth } else { Media }, reading)
            } else {
                app.model.readings.remove(&Media).is_some()
            };
            if changed {
                app.redraw();
            } else {
                app.refresh_hover();
            }
            // A device can disconnect or another player can take over during a query.
            if app.bus.changed[idx] {
                app.bus.refresh(weak, bus, bt);
            }
        });
    }

    pub fn control(&self, button: u32, scroll: i32) {
        let (Some(bus), Some(player)) = (&self.session, &self.player) else {
            return;
        };
        let command = match (scroll, button) {
            (0, LEFT) => "PlayPause",
            (1, _) | (0, RIGHT) => "Next",
            (-1, _) | (0, MIDDLE) => "Previous",
            _ => return,
        };
        send(bus, player, MPRIS, PLAYER, command, None);
    }
}

fn property<'a>(props: &'a Properties, key: &str) -> &'a str {
    props.get(key).and_then(Variant::str).unwrap_or("")
}

fn bluetooth(reply: Option<Variant>) -> Reading {
    type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;
    let mut has_adapter = false;
    let mut powered = false;
    let mut names = vec![];
    if let Some((items,)) = reply.and_then(|v| v.get::<(Objects,)>()) {
        for object in items.values() {
            if let Some(adapter) = object.get("org.bluez.Adapter1") {
                has_adapter = true;
                powered |= adapter.get("Powered").and_then(Variant::get::<bool>) == Some(true);
            }
            if let Some(device) = object.get("org.bluez.Device1")
                && device.get("Connected").and_then(Variant::get::<bool>) == Some(true)
            {
                names.push(
                    property(device, "Alias")
                        .chars()
                        .take(80)
                        .collect::<String>(),
                );
            }
        }
    }
    let (text, tip, tone) = if !has_adapter {
        ("".into(), "Bluetooth unavailable".into(), Tone::Muted)
    } else if !powered {
        ("".into(), "Bluetooth off".into(), Tone::Muted)
    } else if names.is_empty() {
        (
            "".into(),
            "Bluetooth on · No devices connected".into(),
            Tone::Normal,
        )
    } else {
        names.sort();
        (
            names.len().to_string(),
            format!("Connected devices\n{}", names.join("\n")),
            Tone::Accent,
        )
    };
    Reading::new(text, tip, Glyph::Bluetooth).tone(tone)
}

async fn media(bus: &DBusConnection) -> (Option<String>, Option<Reading>) {
    let mut best = (None, None);
    let Some((mut players,)) = query(bus, DBUS, BUS_PATH, DBUS, "ListNames", None)
        .await
        .and_then(|v| v.get::<(Vec<String>,)>())
    else {
        return best;
    };
    players.retain(|name| name.starts_with(PREFIX));
    players.sort();
    for name in players.into_iter().take(16) {
        let Some((properties,)) = query(
            bus,
            &name,
            MPRIS,
            PROPERTIES,
            "GetAll",
            Some((PLAYER,).to_variant()),
        )
        .await
        .and_then(|v| v.get::<(Properties,)>()) else {
            continue;
        };
        let status = property(&properties, "PlaybackStatus");
        if status == "Stopped" {
            continue;
        }
        let metadata = properties
            .get("Metadata")
            .and_then(Variant::get::<Properties>)
            .unwrap_or_default();
        let title = property(&metadata, "xesam:title");
        let title = if title.is_empty() {
            name.trim_start_matches(PREFIX)
        } else {
            title
        };
        let artist = metadata
            .get("xesam:artist")
            .and_then(Variant::get::<Vec<String>>)
            .unwrap_or_default()
            .join(", ");
        let label = if title.chars().count() > 28 {
            format!("{}…", title.chars().take(27).collect::<String>())
        } else {
            title.into()
        };
        let tip = format!("{status} · {title}\n{artist}\nClick to play or pause · Scroll to skip");
        let tone = if status == "Playing" {
            Tone::Accent
        } else {
            Tone::Muted
        };
        best = (
            Some(name),
            Some(Reading::new(label, tip, Glyph::Music).tone(tone)),
        );
        if tone == Tone::Accent {
            break;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bluetooth_counts_only_connected_devices() {
        let adapter = HashMap::from([("Powered".to_string(), true.to_variant())]);
        let connected = HashMap::from([
            ("Connected".to_string(), true.to_variant()),
            ("Alias".into(), "Headset".to_variant()),
        ]);
        let items = HashMap::from([
            (
                ObjectPath::try_from("/hci0").unwrap(),
                HashMap::from([("org.bluez.Adapter1", adapter)]),
            ),
            (
                ObjectPath::try_from("/hci0/headset").unwrap(),
                HashMap::from([("org.bluez.Device1", connected)]),
            ),
        ]);
        let reading = bluetooth(Some((items,).to_variant()));
        assert_eq!(reading.label, "1");
        assert!(reading.tip.contains("Headset"));
        assert_eq!(bluetooth(None).tone, Tone::Muted);
    }
}
