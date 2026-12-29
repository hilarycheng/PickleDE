//! Save a personal Ethernet profile. Activating it remains a separate action.
use crate::{
    connections,
    services::{self, Properties},
    ui::{self, Model},
    wireless::{call, properties},
};
use anyhow::{Context, Result, ensure};
use gtk::{
    glib::{self, variant::ObjectPath},
    prelude::*,
};
use std::collections::BTreeMap;

type Settings = BTreeMap<String, Properties>;
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const UNVERIFIED: &str =
    "Could not verify the saved profile. Refresh and check saved connections before retrying.";

fn profile(interface: &str, name: &str) -> Result<Settings> {
    ensure!(
        !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control),
        "Choose a profile name of up to 128 bytes without control characters."
    );
    let user = glib::user_name();
    let user = user
        .to_str()
        .filter(|s| !s.is_empty() && !s.contains(':') && !s.chars().any(char::is_control))
        .context("Could not identify your account for a private connection.")?;
    let ip = Properties::from([("method".into(), "auto".to_variant())]);
    let connection = Properties::from([
        ("id".into(), name.to_variant()),
        ("uuid".into(), glib::uuid_string_random().to_variant()),
        ("type".into(), "802-3-ethernet".to_variant()),
        ("interface-name".into(), interface.to_variant()),
        ("autoconnect".into(), false.to_variant()),
        (
            "permissions".into(),
            vec![format!("user:{user}:")].to_variant(),
        ),
    ]);
    Ok(Settings::from([
        ("connection".into(), connection),
        ("802-3-ethernet".into(), Properties::new()),
        ("ipv4".into(), ip.clone()),
        ("ipv6".into(), ip),
    ]))
}

async fn create(interface: &str, device: &str, address: &str, name: &str) -> Result<()> {
    let bus = services::system().await?;
    let settings = profile(interface, name)?;
    for line in connections::profile_list()
        .await?
        .lines()
        .filter(|l| !l.is_empty())
    {
        let fields = connections::fields(line);
        ensure!(
            fields.len() == 5,
            "Refresh to check the saved profile names."
        );
        ensure!(
            fields[4] != name,
            "A profile with that name already exists. Choose another name."
        );
    }
    let info = properties(&bus, device, DEVICE).await?;
    ensure!(
        info.get("Managed").and_then(|v| v.get::<bool>()) == Some(true)
            && info.get("DeviceType").and_then(|v| v.get::<u32>()) == Some(1)
            && info.get("Interface").and_then(|v| v.str()) == Some(interface)
            && info
                .get("HwAddress")
                .and_then(|v| v.str())
                .is_some_and(|s| s.eq_ignore_ascii_case(address)),
        "Ethernet device changed or is no longer managed. Refresh and try again."
    );
    let (saved,) = call(
        &bus,
        "/org/freedesktop/NetworkManager/Settings",
        SETTINGS,
        "AddConnection",
        Some(&(&settings,).to_variant()),
        true,
    )
    .await?
    .get::<(ObjectPath,)>()
    .context(UNVERIFIED)?;
    let (actual,) = call(
        &bus,
        &saved,
        "org.freedesktop.NetworkManager.Settings.Connection",
        "GetSettings",
        None,
        false,
    )
    .await
    .context(UNVERIFIED)?
    .get::<(Settings,)>()
    .context(UNVERIFIED)?;
    ensure!(
        settings.iter().all(
            |(group, fields)| actual.get(group).is_some_and(|saved| fields
                .iter()
                .all(|(key, value)| saved.get(key) == Some(value)))
        ),
        UNVERIFIED
    );
    Ok(())
}

pub fn form(ui: &Model, card: &gtk::Box, interface: &str, device: &str, address: &str) {
    if !device
        .strip_prefix("/org/freedesktop/NetworkManager/Devices/")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        || interface.is_empty()
        || interface.len() > 15
        || interface
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | ':' | '*'))
        || address.is_empty()
    {
        card.append(&ui::label(
            "Refresh to identify this Ethernet device before adding a profile.",
            "muted",
        ));
        return;
    }
    let expand = gtk::Expander::builder().label("New wired profile").build();
    expand.set_widget_name("wired-new");
    let fields = ui::vbox(6);
    let name = gtk::Entry::builder()
        .text(format!("Wired {interface}"))
        .max_length(128)
        .build();
    name.set_widget_name("wired-name");
    name.update_property(&[gtk::accessible::Property::Label("Profile name")]);
    fields.append(&ui::label("Profile name", "heading"));
    fields.append(&name);
    fields.append(&ui::label("Only for your account. IPv4, IPv6 and DNS are automatic. This will not connect or enable automatic connection.", "muted"));
    let buttons = ui::hbox(8);
    let cancel = gtk::Button::with_label("Cancel");
    cancel.set_widget_name("wired-cancel");
    let save = gtk::Button::with_label("Save profile");
    save.set_widget_name("wired-save");
    buttons.append(&cancel);
    buttons.append(&save);
    fields.append(&buttons);
    expand.set_child(Some(&fields));
    card.append(&expand);

    let weak = expand.downgrade();
    let reset = name.clone();
    let initial = name.text();
    cancel.connect_clicked(move |_| {
        if let Some(expand) = weak.upgrade() {
            reset.set_text(&initial);
            expand.set_expanded(false);
        }
    });
    let target = (interface.to_owned(), device.to_owned(), address.to_owned());
    let weak = card.downgrade();
    let editor = ui.clone();
    save.connect_clicked(move |button| {
        let Some(card) = weak
            .upgrade()
            .filter(|w| w.root().is_some() && button.is_sensitive())
        else {
            return;
        };
        card.set_sensitive(false);
        let (interface, device, address) = target.clone();
        let (editor, name) = (editor.clone(), name.text());
        glib::spawn_future_local(async move {
            let result = create(&interface, &device, &address, name.trim()).await;
            if card.root().is_none() {
                return;
            }
            card.set_sensitive(true);
            match result {
                Ok(()) => {
                    editor.refresh();
                    editor.note("Wired profile saved. Choose Connect when ready.", false);
                }
                Err(error) => editor.note(&error.to_string(), true),
            }
        });
    });
}
