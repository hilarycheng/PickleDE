//! Show a snapshot on request. Never move a button under the pointer when a banner arrives.
use crate::ui;
use anyhow::{Context, Result};
use gtk::{gio, glib, prelude::*};

type Item = (u32, u64, String, String, String, bool, Vec<String>);
const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const INTERFACE: &str = "org.picklede.NotificationCenter";

async fn current() -> Result<(gio::DBusConnection, String, Vec<Item>)> {
    let bus = gio::bus_get_future(gio::BusType::Session).await?;
    // Address subsequent actions to the same daemon even if the service restarts.
    let (owner,) = bus
        .call_future(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetNameOwner",
            Some(&(SERVICE,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
        )
        .await?
        .get::<(String,)>()
        .context("No notification service")?;
    let (items,) = bus
        .call_future(
            Some(&owner),
            PATH,
            INTERFACE,
            "List",
            None,
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
        )
        .await?
        .get::<(Vec<Item>,)>()
        .context("Invalid notification list")?;
    Ok((bus, owner, items))
}

fn load(list: &gtk::Box) {
    ui::empty(list);
    let pending = ui::label("Checking notifications…", "muted");
    list.append(&pending);
    let weak = list.downgrade();
    glib::spawn_future_local(async move {
        let result = current().await;
        let Some(list) = weak.upgrade() else { return };
        if pending.parent().is_none() {
            return;
        }
        let Ok((bus, owner, items)) = result else {
            pending.set_text("Notification service unavailable.");
            return;
        };
        if items.is_empty() {
            pending.set_text("No active notifications.");
            return;
        }
        list.remove(&pending);
        for (id, revision, app, title, body, default, actions) in items {
            let card = ui::vbox(4);
            card.add_css_class("card");
            if !app.is_empty() {
                card.append(&ui::label(&app, "muted"));
            }
            card.append(&ui::label(&title, "heading"));
            if !body.is_empty() {
                card.append(&ui::label(&body, ""));
            }
            let buttons = gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .min_children_per_line(1)
                .max_children_per_line(4)
                .build();
            let add = |label: &str, index: i32| {
                let (bus, owner, weak) = (bus.clone(), owner.clone(), list.downgrade());
                let button = ui::button(label, move || {
                    let Some(list) = weak.upgrade() else { return };
                    list.set_sensitive(false);
                    let (bus, owner) = (bus.clone(), owner.clone());
                    glib::spawn_future_local(async move {
                        let result = bus
                            .call_future(
                                Some(&owner),
                                PATH,
                                INTERFACE,
                                "Respond",
                                Some(&(id, revision, index).to_variant()),
                                None,
                                gio::DBusCallFlags::NO_AUTO_START,
                                1500,
                            )
                            .await;
                        list.set_sensitive(true);
                        load(&list);
                        if result.is_err() {
                            list.prepend(&ui::label(
                                "Action unavailable. Check the updated notification.",
                                "muted",
                            ));
                        }
                    });
                });
                if let Some(caption) = button.child().and_downcast::<gtk::Label>() {
                    caption.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    caption.set_max_width_chars(28);
                }
                buttons.insert(&button, -1);
            };
            if default && actions.is_empty() {
                add("Open", -1);
            } else if default {
                add("Default", -1);
            }
            for (i, label) in actions.iter().enumerate() {
                add(label, i as i32);
            }
            add("Dismiss", -2);
            card.append(&buttons);
            list.append(&card);
        }
    });
}

pub fn section(area: &gtk::Box) {
    let list = ui::vbox(6);
    let weak = list.downgrade();
    let refresh = ui::button("Refresh", move || {
        if let Some(list) = weak.upgrade() {
            load(&list);
        }
    });
    ui::row(
        area,
        "Notification Center",
        "Banners let clicks pass through. Use these controls for active notifications.",
        &refresh,
    );
    area.append(&list);
    load(&list);
}
