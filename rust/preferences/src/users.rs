//! Local accounts through AccountsService. The system owns authorization and passwords.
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
use std::time::Duration;
const NAME: &str = "org.freedesktop.Accounts";
const ROOT: &str = "/org/freedesktop/Accounts";
const USER: &str = "org.freedesktop.Accounts.User";
fn uid() -> u64 {
    // getuid has no arguments or preconditions.
    u64::from(unsafe { libc::getuid() })
}

async fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Option<&Variant>,
    write: bool,
) -> Result<Variant> {
    let flags = if write {
        gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION
    } else {
        gio::DBusCallFlags::NONE
    };
    bus.call_future(
        Some(NAME),
        path,
        interface,
        method,
        args,
        None,
        flags,
        if write { 30000 } else { 3500 },
    )
    .await
    .context(if write {
        "Account change was not confirmed. Check permissions and refresh."
    } else {
        "AccountsService is unavailable or the account changed."
    })
}
#[derive(Clone, PartialEq, Debug)]
struct User {
    path: ObjectPath,
    uid: u64,
    login: String,
    real: String,
    admin: bool,
    locked: bool,
    can_unlock: bool,
}
async fn user(bus: &gio::DBusConnection, path: ObjectPath) -> Result<Option<User>> {
    ensure!(
        path.starts_with("/org/freedesktop/Accounts/User"),
        "Invalid account path."
    );
    let (fields,) = call(
        bus,
        &path,
        "org.freedesktop.DBus.Properties",
        "GetAll",
        Some(&(USER,).to_variant()),
        false,
    )
    .await?
    .get::<(Properties,)>()
    .context("Invalid account details.")?;
    let flag = |key: &str| fields.get(key).and_then(|v| v.get::<bool>());
    if flag("SystemAccount") != Some(false) || flag("LocalAccount") != Some(true) {
        return Ok(None);
    }
    let role = fields
        .get("AccountType")
        .and_then(|v| v.get::<i32>())
        .context("Missing account type.")?;
    ensure!(matches!(role, 0 | 1), "Unrecognized account type.");
    let read = |key: &str| fields.get(key).and_then(Variant::str).map(str::to_owned);
    let uid = fields
        .get("Uid")
        .and_then(|v| v.get::<u64>())
        .context("Missing account identifier.")?;
    if uid == 0 {
        return Ok(None);
    }
    let item = User {
        path,
        uid,
        login: read("UserName").context("Missing login name.")?,
        real: read("RealName").unwrap_or_default(),
        admin: role == 1,
        locked: flag("Locked").context("Missing account lock status.")?,
        can_unlock: fields.get("PasswordMode").and_then(|v| v.get::<i32>()) == Some(0),
    };
    Ok(Some(item))
}

async fn list(bus: &gio::DBusConnection) -> Result<Vec<User>> {
    let (mut paths,) = call(bus, ROOT, NAME, "ListCachedUsers", None, false)
        .await?
        .get::<(Vec<ObjectPath>,)>()
        .context("Invalid account list.")?;
    if let Ok(response) = call(
        bus,
        ROOT,
        NAME,
        "FindUserById",
        Some(&(uid() as i64,).to_variant()),
        false,
    )
    .await
        && let Some((path,)) = response.get::<(ObjectPath,)>()
        && !paths.contains(&path)
    {
        paths.push(path);
    }
    let mut users = Vec::new();
    for path in paths {
        if let Some(record) = user(bus, path).await? {
            users.push(record);
        }
    }
    users.sort_by_key(|u| (u.uid != uid(), u.login.to_lowercase()));
    Ok(users)
}
fn valid_login(value: &str) -> bool {
    (1..=32).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}
fn valid_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 160
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | ','))
}

#[derive(Clone)]
enum Edit {
    Name(String),
    Lock,
    Role,
}
async fn change(original: &User, edit: Edit) -> Result<()> {
    let bus = services::system().await?;
    let current = glib::future_with_timeout(Duration::from_secs(8), list(&bus))
        .await
        .context("Account lookup timed out.")??;
    ensure!(
        current.contains(original),
        "This account changed. Refresh before saving."
    );
    let mut next = original.clone();
    let (method, params) = match edit {
        Edit::Name(value) => {
            ensure!(
                valid_name(&value) && value != original.real,
                "Enter a different display name without colons or commas."
            );
            next.real = value.clone();
            ("SetRealName", (value,).to_variant())
        }
        Edit::Lock | Edit::Role => {
            ensure!(
                original.uid != uid(),
                "Other administrators manage your own role and access."
            );
            if original.admin && !original.locked {
                ensure!(
                    current
                        .iter()
                        .any(|u| u.admin && !u.locked && u.uid != original.uid),
                    "Keep at least one enabled administrator."
                );
            }
            if matches!(edit, Edit::Lock) {
                ensure!(
                    !original.locked || original.can_unlock,
                    "Set a regular password in the system account tool before unlocking."
                );
                next.locked = !original.locked;
                ("SetLocked", (next.locked,).to_variant())
            } else {
                next.admin = !original.admin;
                ("SetAccountType", (i32::from(next.admin),).to_variant())
            }
        }
    };
    call(&bus, &original.path, USER, method, Some(&params), true).await?;
    ensure!(
        user(&bus, original.path.clone()).await?.as_ref() == Some(&next),
        "The updated account details were not confirmed. Refresh and check."
    );
    Ok(())
}

async fn create(login: &str, real: &str) -> Result<()> {
    ensure!(
        valid_name(real) && valid_login(login),
        "Enter a valid display name and a login of up to 32 lowercase letters, digits, hyphens or underscores. Start with a letter."
    );
    let bus = services::system().await?;
    let (path,) = call(
        &bus,
        ROOT,
        NAME,
        "CreateUser",
        Some(&(login, real, 0_i32).to_variant()),
        true,
    )
    .await?
    .get::<(ObjectPath,)>()
    .context("Check whether the account was created before trying again.")?;
    let created = user(&bus, path)
        .await?
        .context("Refresh and check the new local account.")?;
    ensure!(
        created.login == login && !created.admin,
        "Check the new account's login and type."
    );
    Ok(())
}

fn perform(
    ui: &Model,
    area: &gtk::Box,
    feedback: &'static str,
    operation: impl Future<Output = Result<()>> + 'static,
) {
    if area.root().is_none() || !area.is_sensitive() {
        return;
    }
    area.set_sensitive(false);
    let (weak, editor) = (area.downgrade(), ui.clone());
    glib::spawn_future_local(async move {
        let result = operation.await;
        if weak.upgrade().is_some_and(|a| a.root().is_some()) {
            editor.refresh();
            match result {
                Ok(()) => editor.note(feedback, false),
                Err(error) => editor.note(&error.to_string(), true),
            }
        }
    });
}
fn entry(area: &gtk::Box, key: &str, title: &str, text: &str) -> gtk::Entry {
    let input = gtk::Entry::builder().text(text).width_chars(24).build();
    input.set_widget_name(key);
    input.update_property(&[gtk::accessible::Property::Label(title)]);
    ui::row(area, title, "", &input);
    input
}

fn account(ui: &Model, area: &gtk::Box, record: User, has_other_admin: bool) {
    let card = ui::vbox(6);
    card.add_css_class("card");
    let id = record.uid;
    let who = if id == uid() { " (you)" } else { "" };
    let role = if record.admin {
        "Administrator"
    } else {
        "Standard user"
    };
    let state = if record.locked { "Locked" } else { "Enabled" };
    card.append(&ui::label(
        &format!("{}{who}  ·  {role}  ·  {state}", record.login),
        "heading",
    ));
    let name = entry(
        &card,
        &format!("user-name-{id}"),
        "Display name",
        &record.real,
    );
    let (editor, weak, original) = (ui.clone(), area.downgrade(), record.clone());
    let save = ui::button("Save name", move || {
        let Some(body) = weak.upgrade() else { return };
        let (record, value) = (original.clone(), name.text().trim().to_owned());
        perform(&editor, &body, "Display name updated.", async move {
            change(&record, Edit::Name(value)).await
        });
    });
    save.set_widget_name(&format!("user-save-{id}"));
    card.append(&save);
    if id != uid() {
        let check = gtk::CheckButton::with_label("Allow a role or access change for this account");
        check.set_widget_name(&format!("user-confirm-{id}"));
        card.append(&check);
        let line = ui::hbox(6);
        let safe = !record.admin || record.locked || has_other_admin;
        for (key, title, edit, allowed) in [
            (
                "access",
                if record.locked {
                    "Unlock account"
                } else {
                    "Lock account"
                },
                Edit::Lock,
                safe && (!record.locked || record.can_unlock),
            ),
            (
                "role",
                if record.admin {
                    "Make standard"
                } else {
                    "Make administrator"
                },
                Edit::Role,
                safe,
            ),
        ] {
            let (editor, weak, original) = (ui.clone(), area.downgrade(), record.clone());
            let button = ui::button(title, move || {
                let Some(body) = weak.upgrade() else { return };
                let (record, edit) = (original.clone(), edit.clone());
                perform(&editor, &body, "Account updated.", async move {
                    change(&record, edit).await
                });
            });
            button.set_widget_name(&format!("user-{key}-{id}"));
            button.set_sensitive(false);
            let control = button.clone();
            check.connect_toggled(move |toggle| {
                control.set_sensitive(allowed && toggle.is_active())
            });
            line.append(&button);
        }
        if !safe {
            card.append(&ui::label(
                "Keep at least one enabled administrator.",
                "muted",
            ));
        }
        if record.locked && !record.can_unlock {
            card.append(&ui::label(
                "Set a regular password in the system account tool before unlocking.",
                "muted",
            ));
        }
        card.append(&line);
    }
    area.append(&card);
}

fn add(ui: &Model, area: &gtk::Box) {
    let expander = gtk::Expander::new(Some("Add a standard local account"));
    expander.set_widget_name("users-new");
    let group = ui::vbox(6);
    group.append(&ui::label("Create requires authorization. Complete password setup with the system account tool before first use.","muted"));
    let login = entry(&group, "users-login", "Login name", "");
    let full = entry(&group, "users-full", "Display name", "");
    let (editor, weak) = (ui.clone(), area.downgrade());
    let button = ui::button("Create standard account", move || {
        let Some(body) = weak.upgrade() else { return };
        let (name, real) = (login.text(), full.text());
        perform(
            &editor,
            &body,
            "Standard account created. Complete password setup before use.",
            async move { create(name.trim(), real.trim()).await },
        );
    });
    button.set_widget_name("users-create");
    group.append(&button);
    expander.set_child(Some(&group));
    area.append(&expander);
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Users",
        "AccountsService lists cached local accounts. Changes take effect immediately and can require administrator approval. Locking does not end an existing session.",
    );
    if !config::in_session() {
        area.append(&ui::label("Accounts are unavailable in previews.", "muted"));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("users-refresh");
    area.append(&refresh);
    let (weak, editor) = (area.downgrade(), ui.clone());
    services::load(area, async move {
        let result = async {
            let bus = services::system().await?;
            glib::future_with_timeout(Duration::from_secs(8), list(&bus))
                .await
                .context("Account lookup timed out.")?
        }
        .await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        match result {
            Ok(users) => {
                if users.is_empty() {
                    area.append(&ui::label("No cached local accounts.", "muted"));
                }
                for record in &users {
                    let other = users
                        .iter()
                        .any(|u| u.uid != record.uid && u.admin && !u.locked);
                    account(&editor, &area, record.clone(), other);
                }
                add(&editor, &area);
            }
            Err(error) => {
                let status = ui::label(&error.to_string(), "muted");
                status.set_widget_name("users-unavailable");
                area.append(&status);
            }
        }
        editor.action(
            &area,
            "System account tools",
            "Manage passwords and advanced settings in the external account editor.",
            "Open",
            &["picklede-tools", "system-panel", "system", "users"],
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_account_fields() {
        assert!(valid_name("陳小明"));
        assert!(valid_login("user-test_2"));
        for bad in ["", "root:name", "line\nbreak", "a,b"] {
            assert!(!valid_name(bad));
        }
        for bad in ["-test", "User", "12user", "name:test", "user@example", ""] {
            assert!(!valid_login(bad));
        }
    }
}
