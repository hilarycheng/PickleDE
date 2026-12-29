//! Connect once through NetworkManager. Credentials never enter a command line or desktop file.
use crate::{
    config,
    services::{self, Properties},
    ui::{self, Model},
};
use anyhow::{Context, Result, bail, ensure};
use gtk::{
    gio,
    glib::{self, Variant, variant::ObjectPath},
    prelude::*,
};
use std::{collections::BTreeMap, rc::Rc, time::Duration};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIFI: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";

pub(super) async fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<&Variant>,
    write: bool,
) -> Result<Variant> {
    let mut flags = gio::DBusCallFlags::NO_AUTO_START;
    if write {
        flags |= gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION;
    }
    bus.call_future(Some(NM),path,interface,method,args,None,flags, if write {25000} else {3000})
        .await.map_err(|_|anyhow::anyhow!(if write {
            "NetworkManager did not accept this request. Check permissions, authentication and device status."
        } else { "NetworkManager is unavailable or the device changed. Refresh and try again." }))
}

pub(super) async fn properties(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
) -> Result<Properties> {
    call(
        bus,
        path,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&(interface,).to_variant()),
        false,
    )
    .await?
    .get::<(Properties,)>()
    .map(|v| v.0)
    .context("Invalid network device reply.")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Security {
    Open,
    Personal,
    Sae,
    Specialist,
}

#[derive(Clone)]
struct Network {
    device: ObjectPath,
    path: ObjectPath,
    interface: String,
    name: String,
    ssid: Vec<u8>,
    security: Security,
    strength: u8,
    connected: bool,
}

impl Network {
    fn hidden(&self) -> bool {
        // NetworkManager uses "/" when no visible access point is specified.
        self.path.as_str() == "/"
    }
}

fn identity(props: &Properties) -> Option<(Vec<u8>, Security)> {
    let ssid = props.get("Ssid")?.get::<Vec<u8>>()?;
    if ssid.is_empty() || ssid.len() > 32 {
        return None;
    }
    let flags = props.get("Flags")?.get::<u32>()?;
    let protocols = props.get("WpaFlags")?.get::<u32>()? | props.get("RsnFlags")?.get::<u32>()?;
    let security = if protocols & 0x400 != 0 {
        Security::Sae
    } else if protocols & 0x100 != 0 {
        Security::Personal
    } else if flags & 1 == 0 && protocols == 0 {
        Security::Open
    } else {
        Security::Specialist
    };
    Some((ssid, security))
}

#[derive(Clone, Copy, PartialEq)]
struct Switches {
    network: bool,
    hardware: bool,
    enabled: bool,
}

impl Switches {
    fn read(props: &Properties) -> Option<Self> {
        Some(Self {
            network: props.get("NetworkingEnabled")?.get()?,
            hardware: props.get("WirelessHardwareEnabled")?.get()?,
            enabled: props.get("WirelessEnabled")?.get()?,
        })
    }

    fn active(self) -> bool {
        self.network && self.hardware && self.enabled
    }

    async fn toggle(self, bus: &gio::DBusConnection) -> Result<()> {
        let service = services::Service {
            name: NM,
            path: ROOT,
            interface: NM,
        };
        ensure!(
            self.network && self.hardware && Self::read(&service.read(bus).await?) == Some(self),
            "Wi-Fi status changed. Refresh before trying again."
        );
        service
            .set(bus, "WirelessEnabled", (!self.enabled).to_variant())
            .await?;
        let expected = Self {
            enabled: !self.enabled,
            ..self
        };
        ensure!(
            Self::read(&service.read(bus).await?) == Some(expected),
            "Could not verify the Wi-Fi switch. Check the adapter and refresh."
        );
        Ok(())
    }

    fn show(self, ui: &Model, area: &gtk::Box, bus: gio::DBusConnection) {
        if !self.network || !self.hardware {
            let reason = if !self.network {
                "NetworkManager has networking disabled. Enable networking before using Wi-Fi."
            } else {
                "The hardware switch is blocking Wi-Fi. Check the adapter and refresh."
            };
            let status = ui::label(reason, "muted");
            status.set_widget_name("wifi-blocked");
            area.append(&status);
            return;
        }
        let (action, note) = if self.enabled {
            (
                "Turn off Wi-Fi",
                "Turning it off disconnects all Wi-Fi connections on this computer immediately.",
            )
        } else {
            (
                "Turn on Wi-Fi",
                "Turning it on can reconnect saved networks automatically.",
            )
        };
        let toggle = gtk::Button::with_label(action);
        toggle.set_widget_name("wifi-power");
        let editor = ui.clone();
        let content = area.downgrade();
        toggle.connect_clicked(move |button| {
            let Some(page) = content.upgrade() else {
                return;
            };
            page.set_sensitive(false);
            let weak = button.downgrade();
            let bus = bus.clone();
            let editor = editor.clone();
            glib::spawn_future_local(async move {
                let result = self.toggle(&bus).await;
                if weak.upgrade().is_some_and(|b| b.root().is_some()) {
                    editor.refresh();
                    match result {
                        Ok(()) => editor.note(
                            if self.enabled {
                                "Wi-Fi turned off."
                            } else {
                                "Wi-Fi turned on."
                            },
                            false,
                        ),
                        Err(e) => editor.note(&e.to_string(), true),
                    }
                }
            });
        });
        ui::row(
            area,
            if self.enabled {
                "Wi-Fi is on"
            } else {
                "Wi-Fi is off"
            },
            note,
            &toggle,
        );
    }
}

struct Snapshot {
    switches: Option<Switches>,
    radios: Vec<(ObjectPath, String)>,
    networks: Vec<Network>,
}

async fn available(bus: &gio::DBusConnection) -> Result<Snapshot> {
    let (devices,) = call(bus, ROOT, NM, "GetDevices", None, false)
        .await?
        .get::<(Vec<ObjectPath>,)>()
        .context("Invalid device list.")?;
    let switches = properties(bus, ROOT, NM)
        .await
        .ok()
        .as_ref()
        .and_then(Switches::read);
    let mut radios = Vec::new();
    let mut networks = Vec::new();
    for device in devices {
        let Ok(info) = properties(bus, &device, DEVICE).await else {
            continue;
        };
        if info.get("DeviceType").and_then(|v| v.get::<u32>()) != Some(2)
            || info.get("Managed").and_then(|v| v.get::<bool>()) != Some(true)
        {
            continue;
        }
        let Some(name) = info
            .get("Interface")
            .and_then(|v| v.str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        radios.push((device.clone(), name.to_owned()));
        if switches.is_some_and(|s| !s.active()) {
            continue;
        }
        let radio = properties(bus, &device, WIFI).await?;
        let active = radio
            .get("ActiveAccessPoint")
            .and_then(|v| v.get::<ObjectPath>());
        for path in radio
            .get("AccessPoints")
            .and_then(|v| v.get::<Vec<ObjectPath>>())
            .unwrap_or_default()
        {
            if path.as_str() == "/" {
                continue;
            }
            let Ok(props) = properties(bus, &path, AP).await else {
                continue;
            };
            let Some((ssid, security)) = identity(&props) else {
                continue;
            };
            let title = String::from_utf8_lossy(&ssid).replace(char::is_control, "�");
            let strength = props
                .get("Strength")
                .and_then(|v| v.get::<u8>())
                .unwrap_or(0)
                .min(100);
            networks.push(Network {
                connected: active.as_ref() == Some(&path),
                device: device.clone(),
                interface: name.to_owned(),
                path,
                ssid,
                security,
                strength,
                name: format!("{title}  ·  {name}"),
            });
        }
    }
    networks.sort_by_key(|n| std::cmp::Reverse((n.connected, n.strength)));
    let mut unique = Vec::new();
    for net in networks {
        if !unique.iter().any(|item: &Network| {
            item.device == net.device && item.ssid == net.ssid && item.security == net.security
        }) {
            unique.push(net);
        }
    }
    Ok(Snapshot {
        switches,
        radios,
        networks: unique,
    })
}

fn request(net: &Network, password: &str) -> Result<Variant> {
    ensure!(!net.connected, "This network is already connected.");
    let mut connection = BTreeMap::from([
        (
            "connection",
            Properties::from([
                ("id".into(), net.name.to_variant()),
                ("type".into(), "802-11-wireless".to_variant()),
                ("autoconnect".into(), false.to_variant()),
            ]),
        ),
        (
            "802-11-wireless",
            Properties::from([
                ("ssid".into(), net.ssid.to_variant()),
                ("mode".into(), "infrastructure".to_variant()),
            ]),
        ),
    ]);
    if net.hidden() {
        ensure!(
            (1..=32).contains(&net.ssid.len()) && !net.ssid.iter().any(u8::is_ascii_control),
            "Enter a hidden network name of 1 to 32 bytes without control characters."
        );
        connection
            .get_mut("802-11-wireless")
            .unwrap()
            .insert("hidden".into(), true.to_variant());
    }
    match net.security {
        Security::Specialist => bail!("Use the external editor for this security type."),
        Security::Open => ensure!(password.is_empty(), "Open networks do not need a password."),
        Security::Sae | Security::Personal => {
            let sae = net.security == Security::Sae;
            ensure!(
                if sae {
                    (1..=63).contains(&password.len())
                } else {
                    (8..=63).contains(&password.len())
                        || (password.len() == 64 && password.bytes().all(|v| v.is_ascii_hexdigit()))
                },
                "Check the Wi-Fi password length."
            );
            connection.insert(
                "802-11-wireless-security",
                Properties::from([
                    (
                        "key-mgmt".into(),
                        (if sae { "sae" } else { "wpa-psk" }).to_variant(),
                    ),
                    ("psk".into(), password.to_variant()),
                    ("psk-flags".into(), 2u32.to_variant()),
                ]),
            );
            if net.hidden() && !sae {
                connection
                    .get_mut("802-11-wireless-security")
                    .unwrap()
                    .insert("proto".into(), vec!["rsn"].to_variant());
            }
        }
    }
    let options = Properties::from([("persist".into(), "volatile".to_variant())]);
    Ok((connection, &net.device, &net.path, options).to_variant())
}

async fn join(bus: &gio::DBusConnection, net: Network, args: Variant) -> Result<()> {
    let radio = properties(bus, &net.device, DEVICE).await?;
    ensure!(
        radio.get("DeviceType").and_then(|v| v.get::<u32>()) == Some(2)
            && radio.get("Managed").and_then(|v| v.get::<bool>()) == Some(true)
            && radio.get("Interface").and_then(|v| v.str()) == Some(net.interface.as_str()),
        "The Wi-Fi adapter changed. Refresh before connecting."
    );
    if !net.hidden() {
        let latest = properties(bus, &net.path, AP).await?;
        ensure!(
            identity(&latest) == Some((net.ssid, net.security)),
            "The Wi-Fi network changed. Refresh before connecting."
        );
    }
    let reply = call(
        bus,
        ROOT,
        NM,
        "AddAndActivateConnection2",
        Some(&args),
        true,
    )
    .await?;
    drop(args);
    let (_, active, _) = reply
        .get::<(ObjectPath, ObjectPath, Properties)>()
        .context("Could not verify the connection.")?;
    let end = std::time::Instant::now() + Duration::from_secs(18);
    loop {
        let props = properties(bus, &active, ACTIVE).await?;
        match props.get("State").and_then(|v| v.get::<u32>()) {
            Some(2) => {
                ensure!(
                    props
                        .get("Devices")
                        .and_then(|v| v.get::<Vec<ObjectPath>>())
                        .is_some_and(|devices| devices.contains(&net.device)),
                    "Could not verify the connected Wi-Fi adapter. Refresh to check its status."
                );
                return Ok(());
            }
            Some(3 | 4) => bail!("Connection failed. Check credentials and network availability."),
            _ if std::time::Instant::now() >= end => {
                bail!("Connection is still pending. Refresh to check its status.")
            }
            _ => glib::timeout_future(Duration::from_millis(400)).await,
        }
    }
}

fn controls(ui: &Model, area: &gtk::Box, bus: gio::DBusConnection, snapshot: Snapshot) {
    if let Some(switches) = snapshot.switches {
        if !snapshot.radios.is_empty() || !switches.network || !switches.hardware {
            switches.show(ui, area, bus.clone());
            if !switches.active() {
                return;
            }
        }
    } else if !snapshot.radios.is_empty() {
        area.append(&ui::label(
            "The Wi-Fi switch is unavailable. Check NetworkManager and refresh.",
            "muted",
        ));
    }
    if snapshot.radios.is_empty() {
        area.append(&ui::label(
            "No managed Wi-Fi adapter is available. Check NetworkManager and the wireless switch.",
            "muted",
        ));
        return;
    }
    let scan = gtk::Button::with_label("Scan");
    scan.set_widget_name("wifi-scan");
    let radios = Rc::new(snapshot.radios);
    let scan_radios = radios.clone();
    let link = bus.clone();
    let editor = ui.clone();
    scan.connect_clicked(move |button| {
        button.set_sensitive(false);
        let (weak, radios, link, editor) = (
            button.downgrade(),
            scan_radios.clone(),
            link.clone(),
            editor.clone(),
        );
        glib::spawn_future_local(async move {
            let mut accepted = 0;
            for (radio, _) in radios.iter() {
                if call(
                    &link,
                    radio,
                    WIFI,
                    "RequestScan",
                    Some(&(Properties::new(),).to_variant()),
                    true,
                )
                .await
                .is_ok()
                {
                    accepted += 1;
                }
            }
            if let Some(button) = weak.upgrade().filter(|w| w.root().is_some()) {
                button.set_sensitive(true);
                if accepted == radios.len() {
                    editor.note(
                        "Scan requested. Refresh in a few seconds to see results.",
                        false,
                    );
                } else {
                    editor.note(
                        "A scan was refused or is already in progress. Check Wi-Fi and refresh.",
                        true,
                    );
                }
            }
        });
    });
    ui::row(
        area,
        "Find networks",
        "Request a new scan from NetworkManager.",
        &scan,
    );
    let mut networks = snapshot.networks;
    if networks.is_empty() {
        area.append(&ui::label(
            "No visible Wi-Fi networks. Turn on wireless or request a scan.",
            "muted",
        ));
    }
    for (device, interface) in radios.iter() {
        networks.push(Network {
            device: device.clone(),
            path: ObjectPath::try_from("/").unwrap(),
            interface: interface.clone(),
            name: format!("Hidden · {interface}"),
            ssid: Vec::new(),
            security: Security::Personal,
            strength: 0,
            connected: false,
        });
    }
    let networks = Rc::new(networks);
    let names = networks.iter().map(|n| n.name.as_str()).collect::<Vec<_>>();
    let menu = ui::dropdown(&names, 0);
    menu.set_widget_name("wifi-network");
    ui::row(
        area,
        "Available networks",
        "Select a visible network or enter a hidden name on a specific adapter.",
        &menu,
    );
    let info = ui::label("", "muted");
    info.set_widget_name("wifi-info");
    area.append(&info);
    let hidden = ui::vbox(6);
    let ssid = gtk::Entry::builder().placeholder_text("SSID").build();
    ssid.set_widget_name("wifi-hidden-name");
    ui::row(
        &hidden,
        "Network name",
        "Enter the exact name, including spaces.",
        &ssid,
    );
    let security = ui::dropdown(&["WPA2 personal", "WPA3 personal", "Open, unencrypted"], 0);
    security.set_widget_name("wifi-hidden-security");
    ui::row(
        &hidden,
        "Security",
        "Choose the protection used by this network.",
        &security,
    );
    area.append(&hidden);
    let password = gtk::PasswordEntry::builder()
        .placeholder_text("Wi-Fi password")
        .show_peek_icon(true)
        .build();
    password.set_widget_name("wifi-password");
    password.update_property(&[gtk::accessible::Property::Label("Wi-Fi password")]);
    area.append(&password);
    let connect = gtk::Button::with_label("Connect once");
    connect.set_widget_name("wifi-connect");
    let rows = networks.clone();
    let action = connect.downgrade();
    let entry = password.clone();
    let secret = password.clone();
    security.connect_selected_notify(move |choice| {
        secret.set_text("");
        secret.set_visible(choice.selected() != 2);
    });
    let secret = password.clone();
    ssid.connect_changed(move |_| secret.set_text(""));
    let name = ssid.clone();
    let protection = security.clone();
    let selected = move |m: &gtk::DropDown| {
        entry.set_text("");
        let Some(button) = action.upgrade() else {
            return;
        };
        let Some(net) = rows.get(m.selected() as usize) else {
            button.set_sensitive(false);
            return;
        };
        hidden.set_visible(net.hidden());
        name.set_text("");
        protection.set_selected(0);
        if net.hidden() {
            entry.set_visible(true);
            button.set_sensitive(true);
            info.set_label(&format!(
                "Hidden network on {}. Connecting can broadcast the network name to nearby devices.",
                net.interface
            ));
            return;
        }
        let detail = match net.security {
            Security::Open => "Open, unencrypted",
            Security::Personal => "WPA personal",
            Security::Sae => "WPA3 personal",
            Security::Specialist => "Use a system editor for this security type",
        };
        entry.set_visible(
            !net.connected && matches!(net.security, Security::Personal | Security::Sae),
        );
        button.set_sensitive(!net.connected && net.security != Security::Specialist);
        let state = if net.connected {
            "   ·   Connected"
        } else {
            ""
        };
        info.set_label(&format!(
            "{}   ·   {}%   ·   {detail}{state}",
            net.name, net.strength
        ));
    };
    selected(&menu);
    menu.connect_selected_notify(selected);
    let editor = ui.clone();
    let container = area.downgrade();
    connect.connect_clicked(move |button| {
        let Some(mut net) = networks.get(menu.selected() as usize).cloned() else {
            return;
        };
        if net.hidden() {
            net.ssid = ssid.text().as_bytes().to_vec();
            net.security = match security.selected() {
                0 => Security::Personal,
                1 => Security::Sae,
                2 => Security::Open,
                _ => return,
            };
        }
        let args = request(&net, &password.text());
        password.set_text("");
        let args = match args {
            Ok(value) => value,
            Err(error) => {
                editor.note(&error.to_string(), true);
                return;
            }
        };
        let Some(body) = container.upgrade() else {
            return;
        };
        body.set_sensitive(false);
        editor.note("Waiting for NetworkManager…", false);
        let (weak, editor, bus) = (button.downgrade(), editor.clone(), bus.clone());
        services::load(&body, async move {
            let result = join(&bus, net, args).await;
            if weak.upgrade().is_some_and(|b| b.root().is_some()) {
                editor.refresh();
                match result {
                    Ok(()) => editor.note(
                        "Wi-Fi connected. The temporary profile ends on disconnect.",
                        false,
                    ),
                    Err(e) => editor.note(&e.to_string(), true),
                }
            }
        });
    });
    area.append(&connect);
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Wi-Fi",
        "Connect once creates a temporary profile and can interrupt another connection. Use Network for saved and enterprise profiles.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Saved connections",
        "View and disconnect existing profiles.",
        &ui::button("Network", move || editor.go("Network")),
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Wi-Fi devices are unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("wifi-refresh");
    area.append(&refresh);
    let body = ui::vbox(8);
    area.append(&body);
    let editor = ui.clone();
    let status = ui::label("Checking Wi-Fi…", "muted");
    status.set_widget_name("wifi-status");
    body.append(&status);
    services::load(area, async move {
        let Ok(bus) = services::system().await else {
            status.set_label("Wi-Fi needs the system bus.");
            return;
        };
        match glib::future_with_timeout(Duration::from_secs(8), available(&bus)).await {
            Ok(Ok(devices)) => {
                status.set_visible(false);
                controls(&editor, &body, bus, devices);
            }
            Ok(Err(error)) => status.set_label(&error.to_string()),
            Err(_) => status.set_label("The network list timed out. Try refreshing."),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_open_and_enterprise_networks_stay_distinct() {
        let mut props = Properties::from([
            ("Ssid".into(), b"Fixture".as_slice().to_variant()),
            ("Flags".into(), 1u32.to_variant()),
            ("RsnFlags".into(), 0x100u32.to_variant()),
            ("WpaFlags".into(), 0u32.to_variant()),
        ]);
        let (ssid, security) = identity(&props).unwrap();
        assert_eq!(security, Security::Personal);
        let mut net = Network {
            device: ObjectPath::try_from("/device").unwrap(),
            path: ObjectPath::try_from("/point").unwrap(),
            interface: "test0".into(),
            name: "Example".into(),
            ssid,
            security,
            strength: 90,
            connected: false,
        };
        assert!(request(&net, "short").is_err());
        let payload = request(&net, "mock-value").unwrap();
        assert_eq!(payload.type_().as_str(), "(a{sa{sv}}ooa{sv})");
        let details = payload.child_get::<BTreeMap<String, Properties>>(0);
        assert_eq!(
            details["802-11-wireless-security"]["psk-flags"].get::<u32>(),
            Some(2)
        );
        assert_eq!(
            payload.child_get::<Properties>(3)["persist"].str(),
            Some("volatile")
        );
        props.insert("RsnFlags".into(), 0x200u32.to_variant());
        net.security = identity(&props).unwrap().1;
        assert_eq!(net.security, Security::Specialist);
        assert!(request(&net, "mock-value").is_err());
        props.insert("RsnFlags".into(), 0x400u32.to_variant());
        assert_eq!(identity(&props).unwrap().1, Security::Sae);
        props.insert("RsnFlags".into(), 0u32.to_variant());
        props.insert("Flags".into(), 0u32.to_variant());
        net.security = identity(&props).unwrap().1;
        assert_eq!(net.security, Security::Open);
        assert!(request(&net, "").is_ok());
        assert!(request(&net, "mock-value").is_err());
        net.path = ObjectPath::try_from("/").unwrap();
        net.ssid.clear();
        assert!(request(&net, "").is_err());
        net.ssid = vec![b'X'; 32];
        let open = request(&net, "")
            .unwrap()
            .child_get::<BTreeMap<String, Properties>>(0);
        assert!(!open.contains_key("802-11-wireless-security"));
        assert_eq!(open["802-11-wireless"]["hidden"].get::<bool>(), Some(true));
        net.security = Security::Sae;
        let sae = request(&net, "mock-value")
            .unwrap()
            .child_get::<BTreeMap<String, Properties>>(0);
        assert_eq!(
            sae["802-11-wireless-security"]["key-mgmt"].str(),
            Some("sae")
        );
    }
}
