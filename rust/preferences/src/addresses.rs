//! Edit only the selected address family of an existing NetworkManager profile.
use crate::{
    config,
    connections::{fields, nmcli, profile_list},
    services,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{glib, prelude::*};
use std::{collections::BTreeMap, net::IpAddr, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Address {
    method: String,
    addresses: String,
    gateway: String,
    dns: String,
    ignore_dns: bool,
}

fn parse_ip(text: &str, v6: bool) -> Result<IpAddr> {
    let ip: IpAddr = text.trim().parse().context("Enter a valid IP address.")?;
    ensure!(
        ip.is_ipv6() == v6 && !ip.is_unspecified() && !ip.is_multicast(),
        "Check address type and IP version."
    );
    Ok(ip)
}

fn list(text: &str, v6: bool, prefix: bool) -> Result<String> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    ensure!(
        text.len() <= 4096,
        "Use the external editor for long lists."
    );
    text.split(',')
        .map(|raw| {
            if !prefix {
                return Ok(parse_ip(raw, v6)?.to_string());
            }
            let (ip, bits) = raw
                .trim()
                .split_once('/')
                .context("Include a network prefix such as /24 or /64.")?;
            let bits: u8 = bits.parse().context("Invalid prefix length.")?;
            ensure!(
                bits > 0 && bits <= if v6 { 128 } else { 32 },
                "Invalid network prefix length."
            );
            Ok(format!("{}/{bits}", parse_ip(ip, v6)?))
        })
        .collect::<Result<Vec<_>>>()
        .map(|values| values.join(","))
}

impl Address {
    fn checked(mut self, v6: bool) -> Result<Self> {
        ensure!(
            matches!(self.method.as_str(), "auto" | "manual"),
            "This addressing method needs the external editor."
        );
        self.addresses = list(&self.addresses, v6, true)?;
        ensure!(
            self.method == "auto" || !self.addresses.is_empty(),
            "Manual addressing requires an address and prefix."
        );
        if !self.gateway.trim().is_empty() {
            self.gateway = parse_ip(&self.gateway, v6)?.to_string();
            ensure!(
                !self.addresses.is_empty(),
                "Enter a static address for the gateway or leave the gateway empty."
            );
        } else {
            self.gateway.clear();
        }
        self.dns = list(&self.dns, v6, false)?;
        Ok(self)
    }

    fn parse(raw: &str, family: &str) -> Result<Self> {
        let mut data = BTreeMap::new();
        for line in raw.lines().filter(|l| !l.is_empty()) {
            let (key, value) = line
                .split_once(':')
                .context("Unexpected NetworkManager profile format.")?;
            let value = value.trim();
            ensure!(
                data.insert(key, if value == "--" { "" } else { value })
                    .is_none(),
                "Use the external editor for repeated fields."
            );
        }
        let get = |name: &str| {
            data.get(format!("{family}.{name}").as_str())
                .copied()
                .with_context(|| format!("Missing {family} {name}"))
        };
        let dns = get("ignore-auto-dns")?;
        ensure!(matches!(dns, "yes" | "no"), "Unknown automatic DNS policy.");
        Self {
            method: get("method")?.into(),
            addresses: get("addresses")?.into(),
            gateway: get("gateway")?.into(),
            dns: get("dns")?.into(),
            ignore_dns: dns == "yes",
        }
        .checked(family == "ipv6")
    }
}

#[derive(Clone)]
struct Profile {
    id: String,
    title: String,
    family: &'static str,
}

impl Profile {
    async fn read(&self) -> Result<Address> {
        let options = ["method", "addresses", "gateway", "dns", "ignore-auto-dns"]
            .map(|key| format!("{}.{key}", self.family))
            .join(",");
        let text = nmcli(
            &[
                "-t",
                "-e",
                "no",
                "-m",
                "multiline",
                "-f",
                &options,
                "connection",
                "show",
                "uuid",
                &self.id,
            ],
            4,
        )
        .await?;
        Address::parse(&text, self.family)
    }

    async fn save(&self, before: &Address, after: &Address) -> Result<()> {
        ensure!(before != after, "The profile is unchanged.");
        ensure!(
            &self.read().await? == before,
            "This profile changed elsewhere. Refresh before saving."
        );
        let mut args = vec![
            "connection".to_owned(),
            "modify".into(),
            "uuid".into(),
            self.id.clone(),
        ];
        for (key, old, value) in [
            ("method", &before.method, &after.method),
            ("addresses", &before.addresses, &after.addresses),
            ("gateway", &before.gateway, &after.gateway),
            ("dns", &before.dns, &after.dns),
        ] {
            if old != value {
                args.extend([format!("{}.{key}", self.family), value.clone()]);
            }
        }
        if before.ignore_dns != after.ignore_dns {
            args.extend([
                format!("{}.ignore-auto-dns", self.family),
                if after.ignore_dns {
                    "yes".into()
                } else {
                    "no".into()
                },
            ]);
        }
        nmcli(&args.iter().map(String::as_str).collect::<Vec<_>>(), 10).await?;
        ensure!(
            &self.read().await? == after,
            "NetworkManager returned different values. Refresh and check the profile."
        );
        Ok(())
    }
}

fn profiles(text: &str) -> Vec<Profile> {
    let mut items = Vec::new();
    for line in text.lines() {
        let fields = fields(line);
        let [id, kind, _, _, name] = fields.as_slice() else {
            continue;
        };
        if !glib::uuid_string_is_valid(id)
            || !matches!(
                kind.as_str(),
                "ethernet"
                    | "802-3-ethernet"
                    | "wifi"
                    | "802-11-wireless"
                    | "gsm"
                    | "cdma"
                    | "vpn"
                    | "wireguard"
            )
        {
            continue;
        }
        // Leave the family visible even when a long profile name is ellipsized.
        for (family, version) in [("ipv4", "IPv4"), ("ipv6", "IPv6")] {
            items.push(Profile {
                id: id.clone(),
                title: format!("{version} · {name} · {kind} · {}", &id[..8]),
                family,
            });
        }
    }
    items
}

type Key = (String, &'static str);
pub(super) type Drafts = BTreeMap<Key, (Address, Address)>;

#[derive(Clone)]
struct Pending {
    ui: Model,
    id: Key,
    original: Address,
}

impl Pending {
    fn change(&self, edit: impl FnOnce(&mut Address)) {
        let mut drafts = self.ui.profile_drafts.borrow_mut();
        let (_, draft) = drafts
            .entry(self.id.clone())
            .or_insert_with(|| (self.original.clone(), self.original.clone()));
        edit(draft);
        if *draft == self.original {
            drafts.remove(&self.id);
        }
    }
}

fn edit(ui: &Model, area: &gtk::Box, profile: Profile, current: Address) {
    let key = (profile.id.clone(), profile.family);
    let (before, draft) = ui
        .profile_drafts
        .borrow()
        .get(&key)
        .cloned()
        .unwrap_or_else(|| (current.clone(), current.clone()));
    if before != current {
        area.append(&ui::label(
            "The saved profile changed elsewhere. Discard edits and refresh before continuing.",
            "danger",
        ));
    }
    area.append(&ui::label(&profile.title, "heading"));
    let method = ui::dropdown(
        &["Automatic", "Manual"],
        usize::from(draft.method == "manual"),
    );
    method.set_widget_name("ip-method");
    ui::row(
        area,
        "Addressing",
        "Automatic permits additional manual addresses.",
        &method,
    );
    let field = |name: &str, title: &str, hint: &str, value: &str| {
        let entry = gtk::Entry::builder().text(value).width_chars(20).build();
        entry.set_widget_name(name);
        entry.update_property(&[gtk::accessible::Property::Label(title)]);
        ui::row(area, title, hint, &entry);
        entry
    };
    let addresses = field(
        "ip-addresses",
        "Addresses",
        "Comma-separated addresses with prefix lengths.",
        &draft.addresses,
    );
    let gateway = field(
        "ip-gateway",
        "Gateway",
        "Optional route for a static address.",
        &draft.gateway,
    );
    let dns = field(
        "ip-dns",
        "DNS servers",
        "Separate addresses with commas.",
        &draft.dns,
    );
    let ignore = gtk::CheckButton::with_label("Ignore automatically supplied DNS servers");
    ignore.set_widget_name("ip-ignore-dns");
    ignore.set_active(draft.ignore_dns);
    let pending = Pending {
        ui: ui.clone(),
        id: key.clone(),
        original: before.clone(),
    };
    let watch = pending.clone();
    method.connect_selected_notify(move |widget| {
        watch.change(|d| {
            d.method = if widget.selected() == 0 {
                "auto"
            } else {
                "manual"
            }
            .into()
        });
    });
    for (index, widget) in [&addresses, &gateway, &dns].into_iter().enumerate() {
        let watch = pending.clone();
        widget.connect_changed(move |entry| {
            watch.change(|d| match index {
                0 => d.addresses = entry.text().into(),
                1 => d.gateway = entry.text().into(),
                _ => d.dns = entry.text().into(),
            });
        });
    }
    ignore.connect_toggled(move |widget| pending.change(|d| d.ignore_dns = widget.is_active()));
    area.append(&ignore);
    let save = gtk::Button::with_label("Save profile");
    save.set_widget_name("ip-save");
    area.append(&save);
    let editor = ui.clone();
    let weak = area.downgrade();
    save.connect_clicked(move |_| {
        let Some(body) = weak.upgrade().filter(|b| b.is_sensitive()) else {
            return;
        };
        let next = Address {
            method: if method.selected() == 0 {
                "auto".into()
            } else {
                "manual".into()
            },
            addresses: addresses.text().into(),
            gateway: gateway.text().into(),
            dns: dns.text().into(),
            ignore_dns: ignore.is_active(),
        };
        let after = match next.clone().checked(profile.family == "ipv6") {
            Ok(value) => value,
            Err(error) => {
                editor.note(&error.to_string(), true);
                return;
            }
        };
        let (editor, profile, before, weak) = (
            editor.clone(),
            profile.clone(),
            before.clone(),
            weak.clone(),
        );
        let key = key.clone();
        body.set_sensitive(false);
        glib::spawn_future_local(async move {
            let result = profile.save(&before, &after).await;
            if result.is_ok() {
                let mut drafts = editor.profile_drafts.borrow_mut();
                if drafts.get(&key).is_some_and(|(_, draft)| *draft == next) {
                    drafts.remove(&key);
                }
            }
            let Some(body) = weak.upgrade().filter(|b| b.root().is_some()) else {
                return;
            };
            body.set_sensitive(true);
            match result {
                Ok(()) => {
                    ui::empty(&body);
                    edit(&editor, &body, profile, after);
                    editor.note(
                        "Profile saved. Reconnect when ready to use the new settings.",
                        false,
                    );
                }
                Err(error) => editor.note(&error.to_string(), true),
            }
        });
    });
}

fn open(ui: &Model, host: &gtk::Box, profile: Profile) {
    ui::empty(host);
    ui.note("", false);
    let body = ui::vbox(6);
    host.append(&body);
    let weak = body.downgrade();
    let editor = ui.clone();
    services::load(&body, async move {
        let result = profile.read().await;
        let Some(body) = weak.upgrade().filter(|b| b.root().is_some()) else {
            return;
        };
        match result {
            Ok(data) => edit(&editor, &body, profile, data),
            Err(error) => body.append(&ui::label(&error.to_string(), "muted")),
        }
    });
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "IP & DNS",
        "Save profile updates only the selected IP version. It does not reconnect. Unsaved fields stay in this window.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Saved connections",
        "Use Network to activate a profile or open the advanced editor.",
        &ui::button("Network", move || editor.go("Network")),
    );
    if !config::in_session() {
        area.append(&ui::label("Profiles are unavailable in previews.", "muted"));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Discard IP edits and refresh", move || {
        editor.profile_drafts.borrow_mut().clear();
        editor.refresh();
    });
    refresh.set_widget_name("ip-refresh");
    area.append(&refresh);
    let editor = ui.clone();
    let weak = area.downgrade();
    services::load(area, async move {
        let result = profile_list().await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        let items = match result {
            Ok(list) => Rc::new(profiles(&list)),
            Err(e) => {
                area.append(&ui::label(&e.to_string(), "danger"));
                return;
            }
        };
        if items.is_empty() {
            area.append(&ui::label("No supported saved profiles.", "muted"));
            return;
        }
        let menu = ui::dropdown(
            &items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
            0,
        );
        menu.set_widget_name("ip-profile");
        ui::row(
            &area,
            "Profile and IP version",
            "Each profile shows the first eight characters of its UUID.",
            &menu,
        );
        let host = ui::vbox(6);
        area.append(&host);
        open(&editor, &host, items[0].clone());
        menu.connect_selected_notify(move |m| {
            if let Some(profile) = items.get(m.selected() as usize) {
                open(&editor, &host, profile.clone());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_each_family_before_editing_saved_profiles() {
        assert_eq!(
            list("192.0.2.5/24, 192.0.2.9/24", false, true).unwrap(),
            "192.0.2.5/24,192.0.2.9/24"
        );
        assert_eq!(
            list("2001:db8::1/64", true, true).unwrap(),
            "2001:db8::1/64"
        );
        for value in [
            "::1/24",
            "127.0.0.1/33",
            "host/16",
            "203.0.113.4",
            "224.0.0.1/32",
            "--",
        ] {
            assert!(list(value, false, true).is_err());
        }
        assert!(list("192.0.2.1", true, false).is_err());
        assert!(list("2001:db8::1/129", true, true).is_err());
        assert!(profiles("unknown:ethernet:::example").is_empty());
        for kind in ["802-3-ethernet", "wifi", "wireguard", "vpn", "gsm", "cdma"] {
            let list = profiles(&format!(
                "12345678-abcd-1234-5678-123456789abc:{kind}:::test\\:network"
            ));
            assert_eq!(list.len(), 2);
            assert!(list[0].title.starts_with("IPv4 · test:network"));
            assert!(list[1].title.starts_with("IPv6 · test:network"));
        }
    }
}
