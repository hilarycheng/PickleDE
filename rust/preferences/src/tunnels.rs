//! Prepare VPN and mobile profiles without starting a connection.
use crate::{
    config,
    connections::{self, fields, nmcli, profile_list},
    services,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{collections::BTreeSet, path::Path};

fn ids(text: &str, kind: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let parts = fields(line);
            let [id, ty, _, _, _] = parts.as_slice() else {
                return None;
            };
            (kind == ty && glib::uuid_string_is_valid(id)).then(|| id.clone())
        })
        .collect()
}

fn apn_valid(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 100
        && value.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

async fn prepare(vpn: bool, value: &str) -> Result<()> {
    ensure!(
        config::in_session(),
        "Use these actions in a PickleDE session."
    );
    if vpn {
        let path = Path::new(value);
        ensure!(
            path.is_absolute()
                && path.extension().is_some_and(|e| e == "ovpn")
                && path
                    .symlink_metadata()
                    .is_ok_and(|info| info.is_file() && (1..=1_048_576).contains(&info.len())),
            "Choose a local .ovpn file up to 1 MiB."
        );
        let before = ids(&profile_list().await?, "vpn");
        nmcli(
            &["connection", "import", "type", "openvpn", "file", value],
            15,
        )
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "OpenVPN import failed. Check the file, NetworkManager VPN plugin and permissions."
            )
        })?;
        let after = ids(
            &profile_list()
                .await
                .context("Refresh to verify the imported profile.")?,
            "vpn",
        );
        ensure!(
            after.difference(&before).count() == 1,
            "Refresh and check the imported profiles before trying again."
        );
    } else {
        ensure!(
            apn_valid(value),
            "Enter the access point name from your mobile carrier."
        );
        let id = glib::uuid_string_random();
        nmcli(
            &[
                "connection",
                "add",
                "type",
                "gsm",
                "ifname",
                "*",
                "autoconnect",
                "no",
                "gsm.apn",
                value,
                "gsm.home-only",
                "yes",
                "connection.metered",
                "yes",
                "connection.uuid",
                &id,
            ],
            15,
        )
        .await?;
        let after = ids(
            &profile_list()
                .await
                .context("Refresh to verify the new mobile profile.")?,
            "gsm",
        );
        ensure!(
            after.contains(id.as_str()),
            "Refresh and check saved mobile profiles before trying again."
        );
    }
    Ok(())
}

fn form(ui: &Model, area: &gtk::Box, vpn: bool) {
    let (name, caption, hint, button) = if vpn {
        (
            "vpn",
            "OpenVPN file",
            "Choose a trusted local .ovpn file. NetworkManager can save credentials supplied by this file.",
            "Import profile",
        )
    } else {
        (
            "mobile",
            "Carrier APN",
            "Create a metered profile with roaming and automatic connections disabled.",
            "Create profile",
        )
    };
    let group = ui::vbox(6);
    let row = ui::hbox(6);
    let field = gtk::Entry::builder()
        .hexpand(true)
        .width_chars(16)
        .max_length(if vpn { 4096 } else { 100 })
        .build();
    field.set_widget_name(&format!("{name}-value"));
    field.update_property(&[gtk::accessible::Property::Label(caption)]);
    row.append(&field);
    if vpn {
        let choose = gtk::Button::with_label("Browse…");
        let parent = ui.window.clone();
        let weak = field.downgrade();
        let editor = ui.clone();
        choose.connect_clicked(move |_| {
            let Some(parent) = parent.upgrade() else {
                return;
            };
            let filter = gtk::FileFilter::new();
            filter.add_pattern("*.ovpn");
            let dialog = gtk::FileDialog::builder()
                .title("Choose an OpenVPN profile")
                .default_filter(&filter)
                .build();
            let (editor, weak) = (editor.clone(), weak.clone());
            dialog.open(Some(&parent), gio::Cancellable::NONE, move |result| {
                let Some(field) = weak.upgrade().filter(|w| w.root().is_some()) else {
                    return;
                };
                match result {
                    Ok(file) => match file
                        .path()
                        .and_then(|p| p.into_os_string().into_string().ok())
                    {
                        Some(path) => field.set_text(&path),
                        None => editor.note("Choose a local file with a UTF-8 path.", true),
                    },
                    Err(error) if error.matches(gtk::DialogError::Dismissed) => {}
                    Err(_) => editor.note(
                        "Could not open the file picker. Enter a local path instead.",
                        true,
                    ),
                }
            });
        });
        row.append(&choose);
    }
    let submit = gtk::Button::with_label(button);
    submit.set_widget_name(&format!("{name}-save"));
    row.append(&submit);
    ui::row(&group, caption, hint, &ui::label("", "muted"));
    group.append(&row);
    area.append(&group);
    let editor = ui.clone();
    let weak = area.downgrade();
    submit.connect_clicked(move |_| {
        let Some(page) = weak.upgrade().filter(|w| w.is_sensitive()) else {
            return;
        };
        let value = field.text();
        page.set_sensitive(false);
        let (editor, weak) = (editor.clone(), weak.clone());
        glib::spawn_future_local(async move {
            let result = prepare(vpn, &value).await;
            let Some(page) = weak.upgrade().filter(|w| w.root().is_some()) else {
                return;
            };
            page.set_sensitive(true);
            match result {
                Ok(()) => {
                    editor.refresh();
                    editor.note("New profile found. Choose Connect when ready.", false);
                }
                Err(error) => editor.note(&error.to_string(), true),
            }
        });
    });
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "VPN & Mobile",
        "Use saved profiles for VPN, WireGuard or mobile data. Connect and Disconnect affect the current network immediately.",
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Network profiles are unavailable in previews.",
            "muted",
        ));
        return;
    }
    connections::controls(ui, area, connections::Service::Tunnels);
    form(ui, area, true);
    let status = ui::label("Checking mobile devices…", "muted");
    status.set_widget_name("mobile-status");
    area.append(&status);
    services::load(area, async move {
        let result = nmcli(
            &[
                "-t",
                "-e",
                "yes",
                "-f",
                "DEVICE,TYPE,STATE",
                "device",
                "status",
            ],
            4,
        )
        .await;
        let found = result.as_deref().is_ok_and(|text| {
            text.lines().any(|line| {
                fields(line)
                    .get(1)
                    .is_some_and(|v| matches!(v.as_str(), "gsm" | "cdma" | "wwan"))
            })
        });
        status.set_label(if found {
            "Mobile device detected. Check your carrier's data charges before connecting."
        } else if result.is_err() {
            "Cannot check mobile devices. Check NetworkManager."
        } else {
            "No mobile device detected. A compatible modem and ModemManager are needed to connect."
        });
    });
    form(ui, area, false);
    let editor = ui.clone();
    ui::row(
        area,
        "Other connection types",
        "Use Network for advanced tools and IP settings.",
        &ui::button("Network", move || editor.go("Network")),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_carrier_and_profile_identity() {
        for value in ["data", "example-1.mobile", "carrier.example.net"] {
            assert!(apn_valid(value));
        }
        for value in [
            "",
            "-bad",
            "data..example",
            "data@host",
            "apn:foo",
            "data test",
            "carrier.",
            "*",
        ] {
            assert!(!apn_valid(value));
        }
        assert_eq!(ids("12345678-abcd-1234-5678-abcdef012345:vpn:::Test\\:Work\nbad:vpn:::Unknown\n12345678-abcd-1234-5678-abcdef012346:gsm:::Other","vpn").len(),1);
    }
}
