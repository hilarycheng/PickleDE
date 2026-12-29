//! Shared proxy policy for applications that honor desktop proxy settings.
use crate::{
    shared::{self, Changes, Field},
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{glib, prelude::*};
use std::net::IpAddr;

const ROOT: &str = "org.gnome.system.proxy";
const HTTP: &str = "org.gnome.system.proxy.http";
const SCHEMES: [(&str, &str); 4] = [
    ("HTTP", HTTP),
    ("HTTPS", "org.gnome.system.proxy.https"),
    ("FTP", "org.gnome.system.proxy.ftp"),
    ("SOCKS", "org.gnome.system.proxy.socks"),
];
const MODES: [&str; 3] = ["none", "auto", "manual"];

fn host(value: &str) -> bool {
    if value.parse::<IpAddr>().is_ok() {
        return true;
    }
    !value.is_empty()
        && value.len() <= 253
        && value.trim_end_matches('.').split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}
fn bypass(value: &str) -> bool {
    if let Some((ip, bits)) = value.split_once('/') {
        return ip.parse::<IpAddr>().is_ok_and(|addr| {
            bits.parse::<u8>()
                .is_ok_and(|n| n <= if addr.is_ipv6() { 128 } else { 32 })
        });
    }
    host(
        value
            .strip_prefix("*.")
            .or_else(|| value.strip_prefix('.'))
            .unwrap_or(value),
    )
}
fn pac(url: &str) -> bool {
    !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && glib::Uri::parse(url, glib::UriFlags::NONE).is_ok_and(|uri| {
            matches!(uri.scheme().as_str(), "http" | "https")
                && uri.userinfo().is_none()
                && uri.host().is_some_and(|s| host(&s))
                && uri.port() != 0
        })
}

fn authentication() -> bool {
    shared::settings(HTTP)
        .and_then(|s| {
            s.settings_schema()?
                .has_key("use-authentication")
                .then(|| s.boolean("use-authentication"))
        })
        .unwrap_or(true)
}

pub fn validate(changes: &Changes) -> Result<()> {
    if !changes.keys().any(|(name, _)| name.starts_with(ROOT)) {
        return Ok(());
    }
    let read = |name: &'static str, key: &'static str| {
        if let Some((_, value)) = changes.get(&(name, key)) {
            return Some(value.clone());
        }
        let s = shared::settings(name)?;
        s.settings_schema()?.has_key(key).then(|| s.value(key))
    };
    let mode = read(ROOT, "mode")
        .and_then(|v| v.get::<String>())
        .context("Missing proxy mode.")?;
    if mode == "auto" || changes.contains_key(&(ROOT, "autoconfig-url")) {
        let url = read(ROOT, "autoconfig-url")
            .and_then(|v| v.get::<String>())
            .context("Missing proxy URL preference.")?;
        ensure!(
            (url.is_empty() && mode != "auto") || pac(&url),
            "Enter an HTTP or HTTPS proxy configuration URL without credentials."
        );
    }
    if let Some((_, value)) = changes.get(&(ROOT, "ignore-hosts")) {
        ensure!(
            value
                .get::<Vec<String>>()
                .is_some_and(|v| v.iter().all(|s| bypass(s))),
            "Check the proxy exceptions. Use hosts, domains or IP networks."
        );
    }
    let mut available = false;
    for (protocol, name) in SCHEMES {
        let changed = changes.keys().any(|(id, _)| *id == name);
        if !changed && mode != "manual" {
            continue;
        }
        ensure!(
            !changed || name != HTTP || !authentication(),
            "Use the authenticated proxy editor to change this HTTP endpoint."
        );
        let Some(value) = read(name, "host").and_then(|v| v.get::<String>()) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        ensure!(
            host(&value),
            "{protocol} needs a host name or IP address without credentials."
        );
        ensure!(
            read(name, "port")
                .and_then(|v| v.get::<i32>())
                .is_some_and(|v| (1..=65535).contains(&v)),
            "Enter a valid port for {protocol}."
        );
        available = true;
    }
    ensure!(
        mode != "manual" || available,
        "Set a host and port for at least one manual proxy."
    );
    Ok(())
}

fn text(ui: &Model, area: &gtk::Box, key: &'static str, title: &str, detail: &str) {
    let Some(field) = Field::read(ui, ROOT, key) else {
        area.append(&ui::label(&format!("{title} is unavailable."), "muted"));
        return;
    };
    let entry = gtk::Entry::builder()
        .width_chars(26)
        .max_length(4096)
        .build();
    entry.set_widget_name(key);
    entry.update_property(&[gtk::accessible::Property::Label(title)]);
    entry.set_sensitive(field.writable);
    if key == "ignore-hosts" {
        if let Some(values) = field.value.get::<Vec<String>>() {
            entry.set_text(&values.join(", "));
        }
    } else if let Some(url) = field.value.str() {
        if url.is_empty() || pac(url) {
            entry.set_text(url);
        } else {
            entry.set_placeholder_text(Some("Existing address hidden"));
        }
    }
    let editor = ui.clone();
    entry.connect_changed(move |e| {
        let value = e.text();
        if key == "ignore-hosts" {
            let hosts = value
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            field.change(&editor, hosts);
        } else {
            field.change(&editor, value.trim());
        }
    });
    ui::row(area, title, detail, &entry);
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Proxy",
        "Apply changes for applications using desktop proxy settings. Other applications may have their own preferences.",
    );
    let Some(field) = Field::read(ui, ROOT, "mode") else {
        area.append(&ui::label(
            "Install the desktop proxy schemas to use this page.",
            "muted",
        ));
        return;
    };
    let Some(index) = MODES
        .iter()
        .position(|&mode| field.value.str() == Some(mode))
    else {
        area.append(&ui::label("Unsupported proxy mode.", "muted"));
        return;
    };
    let menu = ui::dropdown(&["Off", "Automatic", "Manual"], index);
    menu.set_widget_name("proxy-mode");
    menu.set_sensitive(field.writable);
    let editor = ui.clone();
    menu.connect_selected_notify(move |m| {
        if let Some(&mode) = MODES.get(m.selected() as usize) {
            field.change(&editor, mode);
        }
    });
    ui::row(
        area,
        "Proxy mode",
        "Automatic uses the configuration URL. Manual uses the hosts below.",
        &menu,
    );
    text(
        ui,
        area,
        "autoconfig-url",
        "Configuration URL",
        "Use a trusted HTTP or HTTPS address without credentials.",
    );
    for (protocol, name) in SCHEMES {
        if name == HTTP && authentication() {
            area.append(&ui::label("HTTP authentication is enabled or unavailable. Manage this endpoint in the authenticated proxy editor.","muted"));
            continue;
        }
        let (Some(server), Some(port)) =
            (Field::read(ui, name, "host"), Field::read(ui, name, "port"))
        else {
            area.append(&ui::label(
                &format!("{protocol} settings unavailable."),
                "muted",
            ));
            continue;
        };
        let (Some(host), Some(number)) = (server.value.str(), port.value.get::<i32>()) else {
            continue;
        };
        let address = gtk::Entry::builder()
            .width_chars(18)
            .max_length(253)
            .text(host)
            .sensitive(server.writable)
            .build();
        let spin = gtk::SpinButton::with_range(0., 65535., 1.);
        spin.set_value(number.into());
        spin.set_sensitive(port.writable);
        let fields = ui::hbox(6);
        for (widget, part) in [
            (address.upcast_ref::<gtk::Widget>(), "host"),
            (spin.upcast_ref::<gtk::Widget>(), "port"),
        ] {
            widget.set_widget_name(&format!("proxy-{protocol}-{part}"));
            widget.update_property(&[gtk::accessible::Property::Label(&format!(
                "{protocol} {part}"
            ))]);
            fields.append(widget);
        }
        let editor = ui.clone();
        address.connect_changed(move |e| server.change(&editor, e.text().trim()));
        let editor = ui.clone();
        spin.connect_value_changed(move |s| port.change(&editor, s.value_as_int()));
        ui::row(
            area,
            protocol,
            "Host and port. Clear the host to disable.",
            &fields,
        );
    }
    text(
        ui,
        area,
        "ignore-hosts",
        "Exceptions",
        "Separate hosts, wildcard domains or IP networks with commas.",
    );
    let editor = ui.clone();
    let reset = ui::button("Discard proxy edits", move || {
        editor
            .shared
            .borrow_mut()
            .retain(|(name, _), _| !name.starts_with(ROOT));
        editor.refresh();
    });
    reset.set_widget_name("proxy-discard");
    area.append(&reset);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_endpoints_and_exceptions() {
        for name in ["localhost", "test.example", "127.0.0.1", "2001:db8::1"] {
            assert!(host(name));
        }
        for name in [
            "",
            "http://host",
            "user@host",
            "a..test",
            "host:8000",
            "a b",
        ] {
            assert!(!host(name));
        }
        for name in ["*.example.org", "::1", "192.0.2.0/24", "2001:db8::/64"] {
            assert!(bypass(name));
        }
        assert!(!bypass("192.0.2.0/64"));
        assert!(pac("https://example.org/autoconfig.pac"));
        for url in [
            "https://user:secret@example.org/config",
            "data:text/plain,value",
            "file:///tmp/proxy",
            "https://",
        ] {
            assert!(!pac(url));
        }
    }
}
