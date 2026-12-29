//! Optional provider status. Only providers already running on this session bus are queried.
use crate::{
    config,
    services::{self, Properties},
    ui::{self, Model},
};
use anyhow::{Context, Result};
use gtk::{
    gio,
    glib::{self, variant::ObjectPath},
    prelude::*,
};
use std::{collections::BTreeMap, time::Duration};
const GOA: &str = "org.gnome.OnlineAccounts";
const ACCOUNT: &str = "org.gnome.OnlineAccounts.Account";
type Accounts = BTreeMap<ObjectPath, BTreeMap<String, Properties>>;

async fn active() -> Result<Accounts> {
    let bus = glib::future_with_timeout(
        Duration::from_secs(3),
        gio::bus_get_future(gio::BusType::Session),
    )
    .await
    .context("Session bus timed out.")??;
    bus.set_exit_on_close(false);
    let (data,)=bus.call_future(Some(GOA),"/org/gnome/OnlineAccounts","org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",None,None,gio::DBusCallFlags::NO_AUTO_START,3000).await
        .context("No compatible account service responded. Open an installed provider editor to sign in.")?
        .get::<(Accounts,)>().context("Unexpected account provider response.")?;
    Ok(data)
}

fn summary(interfaces: &BTreeMap<String, Properties>) -> Option<(String, String)> {
    let fields = interfaces.get(ACCOUNT)?;
    let provider = fields
        .get("ProviderName")
        .and_then(|v| v.str())
        .unwrap_or("Account");
    let display = fields
        .get("PresentationIdentity")
        .and_then(|v| v.str())
        .unwrap_or("Identity unavailable");
    let flag = |name: &str| fields.get(name).and_then(|v| v.get::<bool>()) == Some(true);
    let mut detail = Vec::new();
    if flag("AttentionNeeded") {
        detail.push("Sign-in required");
    }
    if flag("IsLocked") {
        detail.push("Managed account");
    }
    for service in [
        "Mail",
        "Calendar",
        "Contacts",
        "Files",
        "Photos",
        "Music",
        "Ticketing",
    ] {
        if interfaces.contains_key(&format!("{GOA}.{service}"))
            && !flag(&format!("{service}Disabled"))
        {
            detail.push(service);
        }
    }
    if detail.is_empty() {
        detail.push("No supported services reported");
    }
    let title = format!("{provider}  ·  {display}")
        .chars()
        .filter(|c| !c.is_control())
        .take(150)
        .collect();
    Some((title, detail.join("  ·  ")))
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Online Accounts",
        "Review services reported by a running account provider. Authentication and account changes stay with the provider. PickleDE does not request credentials.",
    );
    ui.action(
        area,
        "Provider settings",
        "Use the optional GNOME Online Accounts editor for sign-in and synchronization.",
        "Open editor",
        &["picklede-tools", "system-panel", "online-accounts"],
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Account details are unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let button = ui::button("Refresh", move || editor.refresh());
    button.set_widget_name("online-refresh");
    area.append(&button);
    let status = ui::label("Checking compatible providers…", "muted");
    status.set_widget_name("online-status");
    area.append(&status);
    let weak = area.downgrade();
    services::load(area, async move {
        let result = active().await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        match result {
            Ok(records) => {
                let mut found = 0;
                for fields in records.values() {
                    if let Some((title, detail)) = summary(fields) {
                        let card = ui::vbox(4);
                        card.add_css_class("card");
                        let name = ui::label(&title, "heading");
                        name.set_widget_name("online-name");
                        card.append(&name);
                        let info = ui::label(&detail, "muted");
                        info.set_widget_name("online-features");
                        card.append(&info);
                        area.append(&card);
                        found += 1;
                    }
                }
                status.set_label(if found == 0 {
                    "No accounts reported."
                } else {
                    "Connected provider  ·  GNOME Online Accounts"
                });
            }
            Err(error) => status.set_label(&error.to_string()),
        }
    });
}
