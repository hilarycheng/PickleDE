use gio::{DBusCallFlags, DBusConnection};
use glib::variant::ToVariant;
use std::path::Path;
#[path = "../../power_menu.rs"]
mod shared;
pub use shared::{Operation, power_row};

#[derive(PartialEq, Debug)]
enum Access {
    Yes,
    Challenge,
    No,
    Unavailable,
}
fn access(value: &str) -> Access {
    match value {
        "yes" => Access::Yes,
        "challenge" => Access::Challenge,
        "no" => Access::No,
        _ => Access::Unavailable,
    }
}
pub fn request(root: Option<&Path>, confirm: Option<Operation>) -> Vec<Operation> {
    let bus = if root.is_none() {
        gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()
    } else {
        None
    };
    let call = |bus: &DBusConnection, method: &str, execute: bool| {
        bus.call_sync(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
            method,
            execute.then(|| (false,).to_variant()).as_ref(),
            None,
            DBusCallFlags::NO_AUTO_START,
            600,
            gio::Cancellable::NONE,
        )
        .ok()
    };
    let mut available = vec![];
    for op in shared::ORDER {
        if confirm.is_some_and(|x| x != op) {
            continue;
        }
        let (query, method) = op.methods();
        let value = if let Some(root) = root {
            std::fs::read_to_string(root.join(query)).ok()
        } else {
            bus.as_ref()
                .and_then(|b| call(b, query, false))
                .and_then(|v| v.get::<(String,)>().map(|x| x.0))
        };
        if access(value.as_deref().unwrap_or("")) != Access::Yes {
            continue;
        }
        if confirm.is_some() {
            if let Some(root) = root {
                if std::fs::write(root.join("power.action"), method).is_err() {
                    continue;
                }
            } else if bus.as_ref().and_then(|b| call(b, method, true)).is_none() {
                continue;
            }
        }
        available.push(op);
    }
    available
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revoke() {
        let d = tempfile::tempdir().unwrap();
        let r = Some(d.path());
        for (k, a) in [
            ("CanReboot", "yes"),
            ("CanSuspend", "challenge"),
            ("CanPowerOff", "no"),
        ] {
            std::fs::write(d.path().join(k), a).unwrap()
        }
        assert_eq!(request(r, None), [Operation::Restart]);
        std::fs::write(d.path().join("CanReboot"), "na").unwrap();
        assert!(request(r, Some(Operation::Restart)).is_empty());
        assert!(!d.path().join("power.action").exists());
        assert_ne!(access("challenge"), access("no"));
    }
}
