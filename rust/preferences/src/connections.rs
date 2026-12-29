//! System-managed connections. Opening a page reads metadata only.
use crate::{
    config,
    ui::{self, Model},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use gtk::{
    gio,
    glib::{self, Variant, variant::ObjectPath},
    prelude::*,
};
use std::{collections::HashMap, ffi::OsStr, time::Duration};

#[derive(Clone, Copy)]
pub enum Service {
    Network,
    Tunnels,
    Bluetooth,
}

#[derive(Clone, Debug, PartialEq)]
enum Target {
    Profile {
        uuid: String,
        active_path: Option<String>,
    },
    Paired {
        path: ObjectPath,
        connected: bool,
    },
}

struct Item {
    name: String,
    icon: &'static str,
    detail: String,
    target: Target,
    enabled: bool,
}

struct Snapshot {
    status: String,
    items: Vec<Item>,
}

fn concise(text: &str) -> String {
    text.split_whitespace()
        .take(60)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(240)
        .collect()
}

fn service_error(service: &str, raw: &str) -> anyhow::Error {
    let text = concise(raw);
    let lower = text.to_ascii_lowercase();
    let says = |terms: &[&str]| terms.iter().any(|s| lower.contains(s));
    if says(&[
        "accessdenied",
        "notallowed",
        "notauthorized",
        "not authorized",
        "permission denied",
        "insufficient privileges",
    ]) {
        anyhow!(
            "{service} denied permission. Check your account permissions and the authentication agent."
        )
    } else if says(&["secret", "password"]) {
        anyhow!("{service} needs credentials. Update the saved connection in the external editor.")
    } else if says(&["serviceunknown", "namehasnoowner", "not running"]) {
        anyhow!("{service} is unavailable. Check that the service is running.")
    } else if text.is_empty() {
        anyhow!("{service} did not complete the request.")
    } else {
        anyhow!("{service} · {text}")
    }
}

// Never request secrets or pass profile names to the command line.
pub(super) async fn nmcli(args: &[&str], seconds: u32) -> Result<String> {
    ensure!(
        !config::preview(),
        "Network changes are unavailable in a preview."
    );
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    launcher.setenv("LC_ALL", "C.UTF-8", true);
    launcher.setenv("LANGUAGE", "C", true);
    let timeout = seconds.to_string();
    let mut argv = vec!["nmcli", "-c", "no", "-w", &timeout];
    argv.extend_from_slice(args);
    let args = argv.into_iter().map(OsStr::new).collect::<Vec<_>>();
    let process = launcher
        .spawn(&args)
        .context("Install NetworkManager and nmcli to manage connections.")?;
    let result = glib::future_with_timeout(
        Duration::from_secs(seconds as u64 + 2),
        process.communicate_utf8_future(None),
    )
    .await;
    let Ok(output) = result else {
        process.force_exit();
        bail!("NetworkManager timed out. Refresh to check the connection.");
    };
    let (stdout, stderr) = output?;
    if !process.is_successful() {
        return Err(service_error(
            "NetworkManager",
            stderr.as_deref().unwrap_or_default(),
        ));
    }
    Ok(stdout.unwrap_or_default().into())
}

// nmcli's escaped table format quotes colons and backslashes with a backslash.
pub(super) fn fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut part = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ':' => fields.push(std::mem::take(&mut part)),
            '\\' => part.push(chars.next().unwrap_or('\\')),
            other => part.push(other),
        }
    }
    fields.push(part);
    fields
}

fn profiles(text: &str, permissions: &str) -> Result<Snapshot> {
    let permission = permissions
        .lines()
        .find_map(|l| l.strip_prefix("org.freedesktop.NetworkManager.network-control:"));
    let mut items = Vec::new();
    for line in text.lines().filter(|l| !l.is_empty()) {
        let parts = fields(line);
        let [uuid, kind, path, device, name] = parts.as_slice() else {
            bail!("NetworkManager returned an invalid profile list.");
        };
        if kind == "loopback" || device == "lo" {
            continue;
        }
        ensure!(
            glib::uuid_string_is_valid(uuid),
            "NetworkManager returned an invalid profile ID."
        );
        let active_path = if path.is_empty() || path == "--" {
            None
        } else {
            ensure!(
                path.strip_prefix("/org/freedesktop/NetworkManager/ActiveConnection/")
                    .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())),
                "NetworkManager returned an invalid active connection."
            );
            Some(path.clone())
        };
        let (kind, icon) = match kind.as_str() {
            "ethernet" | "802-3-ethernet" => ("Ethernet", "network-wired-symbolic"),
            "wifi" | "802-11-wireless" => ("Wi-Fi", "network-wireless-symbolic"),
            "vpn" => ("VPN", "network-vpn-symbolic"),
            "wireguard" => ("WireGuard", "network-vpn-symbolic"),
            "gsm" | "cdma" => ("Mobile", "network-cellular-symbolic"),
            other => (other, "network-wired-symbolic"),
        };
        let mut detail = format!(
            "{kind}  ·  {}",
            if active_path.is_some() {
                "Active"
            } else {
                "Saved"
            }
        );
        if !device.is_empty() && device != "--" {
            detail.push_str(&format!("  ·  {device}"));
        }
        items.push(Item {
            name: name.clone(),
            icon,
            detail,
            enabled: permission != Some("no"),
            target: Target::Profile {
                uuid: uuid.clone(),
                active_path,
            },
        });
    }
    let status = match permission {
        Some("no") => "NetworkManager allows viewing only. Your account cannot switch connections.",
        Some("auth") => "NetworkManager may ask you to authenticate.",
        _ if items.is_empty() => "No saved connections available.",
        _ => "Changes take effect immediately. NetworkManager may switch to another saved profile.",
    };
    Ok(Snapshot {
        status: status.into(),
        items,
    })
}

pub(super) async fn profile_list() -> Result<String> {
    nmcli(
        &[
            "-t",
            "-e",
            "yes",
            "-f",
            "UUID,TYPE,ACTIVE-PATH,DEVICE,NAME",
            "connection",
            "show",
        ],
        4,
    )
    .await
}

type Properties = HashMap<String, Variant>;
type Objects = HashMap<ObjectPath, HashMap<String, Properties>>;
const BLUEZ: &str = "org.bluez";
const DEVICE: &str = "org.bluez.Device1";
const ADAPTER: &str = "org.bluez.Adapter1";

fn flag(properties: &Properties, key: &str) -> bool {
    properties
        .get(key)
        .and_then(Variant::get::<bool>)
        .unwrap_or(false)
}

fn paired(objects: Objects) -> Snapshot {
    let mut items = Vec::new();
    let adapters = objects
        .values()
        .filter_map(|interfaces| interfaces.get(ADAPTER))
        .collect::<Vec<_>>();
    for (path, interfaces) in &objects {
        let Some(device) = interfaces.get(DEVICE) else {
            continue;
        };
        if !flag(device, "Paired") || !path.starts_with("/org/bluez/") {
            continue;
        }
        let Some(connected) = device.get("Connected").and_then(Variant::get::<bool>) else {
            continue;
        };
        let text = |key: &str| {
            device
                .get(key)
                .and_then(Variant::str)
                .filter(|s| !s.is_empty())
        };
        let address = text("Address").unwrap_or("Paired device");
        let name = text("Alias").or_else(|| text("Name")).unwrap_or(address);
        let adapter = device
            .get("Adapter")
            .and_then(Variant::get::<ObjectPath>)
            .and_then(|id| objects.get(&id))
            .and_then(|o| o.get(ADAPTER));
        let powered = adapter.is_some_and(|a| flag(a, "Powered"));
        let blocked = flag(device, "Blocked");
        let state = if connected {
            "Connected"
        } else if blocked {
            "Blocked"
        } else if !powered {
            "Adapter off"
        } else {
            "Paired"
        };
        let mut detail = format!("{state}  ·  {address}");
        if let Some(battery) = interfaces
            .get("org.bluez.Battery1")
            .and_then(|p| p.get("Percentage"))
            .and_then(Variant::get::<u8>)
            .filter(|value| *value <= 100)
        {
            detail.push_str(&format!("  ·  {battery}% battery"));
        }
        items.push(Item {
            name: concise(name),
            icon: "bluetooth-symbolic",
            detail,
            enabled: connected || (powered && !blocked),
            target: Target::Paired {
                path: path.clone(),
                connected,
            },
        });
    }
    let status = if adapters.is_empty() {
        "No Bluetooth adapter found."
    } else if !adapters.iter().any(|a| flag(a, "Powered")) {
        "Bluetooth is off. Turn on an adapter in Bluetooth settings."
    } else if items.is_empty() {
        "No paired devices. Pair one in Bluetooth settings."
    } else {
        "Changes take effect immediately. Refresh to check device status."
    };
    Snapshot {
        status: status.into(),
        items,
    }
}

async fn bluez() -> Result<(gio::DBusConnection, Snapshot)> {
    ensure!(!config::preview(), "Bluetooth is unavailable in a preview.");
    let bus = glib::future_with_timeout(
        Duration::from_secs(4),
        gio::bus_get_future(gio::BusType::System),
    )
    .await
    .context("Bluetooth service timed out.")?
    .context("Bluetooth needs the system bus.")?;
    bus.set_exit_on_close(false);
    let reply = bus
        .call_future(
            Some(BLUEZ),
            "/",
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            4000,
        )
        .await
        .map_err(|e| service_error("BlueZ", e.message()))?;
    let (objects,) = reply
        .get::<(Objects,)>()
        .context("BlueZ returned an invalid device list.")?;
    Ok((bus, paired(objects)))
}

impl Service {
    async fn load(self) -> Result<Snapshot> {
        match self {
            Self::Network | Self::Tunnels => {
                let mut list = profile_list().await?;
                if matches!(self, Self::Tunnels) {
                    list = list
                        .lines()
                        .filter(|line| {
                            fields(line).get(1).is_some_and(|kind| {
                                matches!(kind.as_str(), "vpn" | "wireguard" | "gsm" | "cdma")
                            })
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                }
                let permissions = nmcli(&["-t", "general", "permissions"], 3)
                    .await
                    .unwrap_or_default();
                profiles(&list, &permissions)
            }
            Self::Bluetooth => Ok(bluez().await?.1),
        }
    }
}

impl Target {
    fn active(&self) -> bool {
        match self {
            Self::Profile { active_path, .. } => active_path.is_some(),
            Self::Paired { connected, .. } => *connected,
        }
    }

    fn ensure_current(&self, latest: Snapshot) -> Result<()> {
        ensure!(
            latest.items.iter().any(|i| i.enabled && i.target == *self),
            "The connection changed. Review its current status before trying again."
        );
        Ok(())
    }

    async fn change(&self) -> Result<()> {
        match self {
            Self::Profile { uuid, active_path } => {
                // Recheck the UUID and exact active path before changing any connection.
                self.ensure_current(profiles(&profile_list().await?, "")?)?;
                match active_path {
                    Some(path) => nmcli(&["connection", "down", "apath", path], 15).await?,
                    None => nmcli(&["connection", "up", "uuid", uuid], 30).await?,
                };
            }
            Self::Paired { path, connected } => {
                let (bus, latest) = bluez().await?;
                self.ensure_current(latest)?;
                let operation = if *connected { "Disconnect" } else { "Connect" };
                bus.call_future(
                    Some(BLUEZ),
                    path,
                    DEVICE,
                    operation,
                    None,
                    None,
                    gio::DBusCallFlags::NO_AUTO_START
                        | gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                    25000,
                )
                .await
                .map_err(|e| service_error("BlueZ", e.message()))?;
            }
        }
        Ok(())
    }
}

pub fn controls(ui: &Model, area: &gtk::Box, service: Service) {
    let (prefix, title) = match service {
        Service::Network => ("network", "Saved connections"),
        Service::Tunnels => ("tunnels", "Saved VPN and mobile profiles"),
        Service::Bluetooth => ("bluetooth", "Paired devices"),
    };
    let title_row = ui::hbox(8);
    let heading = ui::label(title, "heading");
    heading.set_hexpand(true);
    title_row.append(&heading);
    let refresh = ui::button(
        "Refresh",
        glib::clone!(
            #[strong]
            ui,
            move || ui.refresh()
        ),
    );
    refresh.set_widget_name(&format!("{prefix}-refresh"));
    refresh.set_sensitive(false);
    title_row.append(&refresh);
    area.append(&title_row);
    let status = ui::label("Checking connections…", "muted");
    status.set_widget_name(&format!("{prefix}-status"));
    area.append(&status);
    if config::preview() {
        status.set_label("Preview only. Your devices stay unchanged.");
        return;
    }
    let cards = ui::vbox(6);
    area.append(&cards);
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let result = service.load().await;
        if cards.root().is_none() {
            return;
        }
        refresh.set_sensitive(true);
        let mut snapshot = match result {
            Ok(s) => s,
            Err(error) => {
                status.set_label(&error.to_string());
                status.add_css_class("danger");
                return;
            }
        };
        status.set_label(&snapshot.status);
        snapshot
            .items
            .sort_by_cached_key(|entry| (!entry.target.active(), entry.name.to_lowercase()));
        let mut rows = Vec::new();
        let filter = gtk::SearchEntry::builder()
            .placeholder_text(format!("Search {}", title.to_lowercase()))
            .build();
        if snapshot.items.len() > 8 {
            cards.append(&filter);
        }
        for item in snapshot.items {
            let active = item.target.active();
            let verb = if active { "Disconnect" } else { "Connect" };
            let button = gtk::Button::with_label(verb);
            button.set_widget_name(&format!("{prefix}-{}", verb.to_ascii_lowercase()));
            button.set_sensitive(item.enabled);
            button.update_property(&[gtk::accessible::Property::Label(&format!(
                "{verb} {}",
                item.name
            ))]);
            let row = ui::row(&cards, &item.name, &item.detail, &button);
            let icon = gtk::Image::from_icon_name(item.icon);
            icon.add_css_class(if active { "accent" } else { "muted" });
            row.prepend(&icon);
            if let Target::Profile { uuid, .. } = &item.target {
                row.set_tooltip_text(Some(&format!("Profile ID  ·  {uuid}")));
            }
            rows.push((format!("{} {}", item.name, item.detail).to_lowercase(), row));
            let target = item.target;
            button.connect_clicked(glib::clone!(
                #[weak]
                cards,
                #[weak]
                status,
                #[weak]
                refresh,
                #[strong]
                ui,
                move |button| {
                    if !button.is_sensitive() || cards.root().is_none() {
                        return;
                    }
                    cards.set_sensitive(false);
                    refresh.set_sensitive(false);
                    status.set_label(if active {
                        "Disconnecting…"
                    } else {
                        "Connecting…"
                    });
                    status.add_css_class("accent");
                    let target = target.clone();
                    let ui = ui.clone();
                    glib::spawn_future_local(async move {
                        let result = target.change().await;
                        if cards.root().is_none() {
                            return;
                        }
                        ui.refresh();
                        match result {
                            Ok(()) => ui.note(
                                if active {
                                    "Disconnected."
                                } else {
                                    "Connected."
                                },
                                false,
                            ),
                            Err(error) => ui.note(&error.to_string(), true),
                        }
                    });
                }
            ));
        }
        filter.connect_search_changed(move |entry| {
            let query = entry.text().trim().to_lowercase();
            for (text, row) in &rows {
                row.set_visible(text.contains(&query));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const WIFI: &str = "12345678-abcd-1234-5678-abcdef012345";
    const PROFILE: &str = "12345678-abcd-1234-5678-abcdef012345:wifi:/org/freedesktop/NetworkManager/ActiveConnection/4:wlp1s0:Home\\:5G\\\\B";

    #[test]
    fn profile_identity_and_permissions() {
        let list = profiles(PROFILE, "").unwrap();
        let row = &list.items[0];
        assert_eq!(row.name, "Home:5G\\B");
        assert!(row.enabled);
        assert_eq!(
            row.target,
            Target::Profile {
                uuid: WIFI.into(),
                active_path: Some("/org/freedesktop/NetworkManager/ActiveConnection/4".into()),
            }
        );
        let changed = PROFILE.replace("/4:", "/6:");
        assert!(
            row.target
                .ensure_current(profiles(&changed, "").unwrap())
                .is_err()
        );
        let denied =
            profiles(PROFILE, "org.freedesktop.NetworkManager.network-control:no").unwrap();
        assert!(!denied.items[0].enabled);
        assert!(row.target.ensure_current(denied).is_err());
        let inactive = profiles(&format!("{WIFI}:vpn:::Home"), "").unwrap();
        assert!(!inactive.items[0].target.active());
        assert!(profiles(&format!("{WIFI}:vpn:wrong::Home"), "").is_err());
        assert!(profiles("injected:wifi:::Home", "").is_err());
        assert!(
            profiles("x:loopback:/tmp:lo:loopback", "")
                .unwrap()
                .items
                .is_empty()
        );
    }

    #[test]
    fn never_display_credentials_from_service_errors() {
        let detail = service_error("NetworkManager", "Secrets unavailable (password=private)");
        assert!(!detail.to_string().contains("private"));
        let auth = service_error("BlueZ", "org.bluez.Error.NotAuthorized");
        assert!(auth.to_string().contains("permission"));
    }

    #[test]
    fn ignore_unpaired_devices_and_disabled_adapters() {
        let adapter = ObjectPath::try_from("/org/bluez/hci0").unwrap();
        let path = ObjectPath::try_from("/org/bluez/hci0/dev_DE_MO").unwrap();
        let mut objects = Objects::from([
            (
                adapter.clone(),
                HashMap::from([(
                    ADAPTER.into(),
                    Properties::from([("Powered".into(), false.to_variant())]),
                )]),
            ),
            (
                path.clone(),
                HashMap::from([(
                    DEVICE.into(),
                    Properties::from([
                        ("Adapter".into(), adapter.to_variant()),
                        ("Connected".into(), false.to_variant()),
                        ("Paired".into(), false.to_variant()),
                    ]),
                )]),
            ),
        ]);
        assert!(paired(objects.clone()).items.is_empty());
        objects
            .get_mut(&path)
            .unwrap()
            .get_mut(DEVICE)
            .unwrap()
            .insert("Paired".into(), true.to_variant());
        let blocked = paired(objects.clone());
        assert_eq!(blocked.items.len(), 1);
        assert!(!blocked.items[0].enabled);
        objects
            .get_mut(&adapter)
            .unwrap()
            .get_mut(ADAPTER)
            .unwrap()
            .insert("Powered".into(), true.to_variant());
        let on = paired(objects.clone());
        assert!(on.items[0].enabled);
        objects
            .get_mut(&path)
            .unwrap()
            .get_mut(DEVICE)
            .unwrap()
            .insert("Connected".into(), true.to_variant());
        assert!(on.items[0].target.ensure_current(paired(objects)).is_err());
    }
}
