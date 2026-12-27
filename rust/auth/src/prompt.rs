//! Lazy GTK UI. No display connection or desktop settings changes are needed at agent startup.
use anyhow::Result;
use gtk::{gdk, gio, glib, prelude::*};
use serde_json::Value;
use std::{cell::OnceCell, fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt};

const ID: &str = "org.picklede.Authentication";
thread_local! { static APP:OnceCell<(gtk::Application,gtk::CssProvider)>=const{OnceCell::new()}; }

fn palette() -> [String; 4] {
    let path = glib::user_config_dir().join("picklede/desktop.json");
    let opts: Value = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()
        .filter(|f| f.metadata().is_ok_and(|m| m.is_file() && m.len() <= 65536))
        .and_then(|file| serde_json::from_reader(file.take(65537)).ok())
        .unwrap_or_default();
    let catalog: Value = serde_json::from_str(include_str!("../../../session/themes.json"))
        .expect("packaged themes");
    let key = opts["theme"].as_str().unwrap_or("Cinder");
    for candidate in [&catalog[key], &opts["custom_themes"][key]] {
        if let Ok(colors) = serde_json::from_value::<[String; 4]>(candidate.clone())
            && colors
                .iter()
                .all(|color| color.len() == 6 && color.bytes().all(|v| v.is_ascii_hexdigit()))
            && lightness(&colors[0]).abs_diff(lightness(&colors[1])) >= 90
        {
            return colors;
        }
    }
    ["1c1a19", "f6f1e9", "e6b786", "39322e"].map(str::to_owned)
}

fn lightness(hex: &str) -> u32 {
    let [_, r, g, b] = u32::from_str_radix(hex, 16)
        .unwrap_or_default()
        .to_be_bytes();
    (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000
}

fn application() -> Result<gtk::Application> {
    APP.with(|slot| {
        if slot.get().is_none() {
            gdk::set_allowed_backends("wayland");
            gtk::init()?;
            let app = gtk::Application::builder()
                .application_id(ID)
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            app.register(gio::Cancellable::NONE)?;
            let style = gtk::CssProvider::new();
            let Some(display) = gdk::Display::default() else {
                anyhow::bail!("No Wayland display")
            };
            gtk::style_context_add_provider_for_display(
                &display,
                &style,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            let _ = slot.set((app, style));
        }
        let (app, style) = slot.get().expect("registered application");
        let [base, text, mut accent, _] = palette();
        if lightness(&base).abs_diff(lightness(&accent)) < 45 {
            accent = text.clone();
        }
        let contrast = if lightness(&accent) > 128 {
            "#111111"
        } else {
            "#ffffff"
        };
        style.load_from_data(
            &include_str!("style.css")
                .replace("BASE", &base)
                .replace("INK", &text)
                .replace("ACCENT", &accent)
                .replace("CONTRAST", contrast),
        );
        Ok(app.clone())
    })
}

fn clean(text: &str) -> String {
    text.chars().filter(|c|!matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .map(|c|if c.is_control(){' '}else{c}).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(clean(text))
        .xalign(0.)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label
}

pub struct Prompt {
    pub window: gtk::ApplicationWindow,
    pub account: gtk::DropDown,
    pub secret: gtk::PasswordEntry,
    pub submit: gtk::Button,
    pub cancel: gtk::Button,
    challenge: gtk::Label,
    detail: gtk::Label,
    selectors: gtk::Box,
    identity: gtk::Label,
}

impl Prompt {
    pub fn new(title: &str, action: &str, users: &[&str]) -> Result<Self> {
        anyhow::ensure!(!users.is_empty(), "No account was offered");
        let app = application()?;
        let window = gtk::ApplicationWindow::builder()
            .application(&app)
            .title("PickleDE Authentication")
            .default_width(480)
            .default_height(360)
            .decorated(false)
            .build();
        window.add_css_class("agent");
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let lock = gtk::Image::builder()
            .icon_name("changes-prevent-symbolic")
            .pixel_size(26)
            .build();
        lock.add_css_class("accent");
        header.append(&lock);
        header.append(&label("Authentication required", "headline"));
        root.append(&header);
        let context = gtk::Box::new(gtk::Orientation::Vertical, 7);
        context.append(&label(title, ""));
        context.append(&label(action, "secondary"));
        let scroll = gtk::ScrolledWindow::builder()
            .child(&context)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        root.append(&scroll);
        let selectors = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        selectors.append(&label("Account", ""));
        let accounts = users.iter().map(|s| clean(s)).collect::<Vec<_>>();
        let account =
            gtk::DropDown::from_strings(&accounts.iter().map(|s| s.as_str()).collect::<Vec<_>>());
        account.set_hexpand(true);
        selectors.append(&account);
        selectors.set_visible(users.len() > 1);
        root.append(&selectors);
        let identity = label(&format!("Account    {}", accounts[0]), "identity");
        identity.set_visible(users.len() == 1);
        root.append(&identity);
        let detail = label("", "secondary");
        detail.set_visible(false);
        root.append(&detail);
        let challenge = label("", "");
        challenge.set_visible(false);
        root.append(&challenge);
        let secret = gtk::PasswordEntry::builder()
            .show_peek_icon(false)
            .visible(false)
            .sensitive(false)
            .build();
        challenge.set_mnemonic_widget(Some(&secret));
        root.append(&secret);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label("Cancel");
        let submit = gtk::Button::with_label("Continue");
        submit.add_css_class("suggested-action");
        buttons.append(&cancel);
        buttons.append(&submit);
        root.append(&buttons);
        window.set_child(Some(&root));
        Ok(Self {
            window,
            account,
            secret,
            submit,
            cancel,
            challenge,
            detail,
            selectors,
            identity,
        })
    }

    pub fn selected(&self, user: &str) {
        self.selectors.set_visible(false);
        self.identity
            .set_label(&format!("Account    {}", clean(user)));
        self.identity.set_visible(true);
        self.submit.set_label("Authenticate");
        self.submit.set_sensitive(false);
    }

    pub fn message(&self, notice: &str, error: bool) {
        self.detail.set_label(&clean(notice));
        self.detail.set_visible(!notice.is_empty());
        if error {
            self.detail.add_css_class("error");
        } else {
            self.detail.remove_css_class("error");
        }
    }

    pub fn request(&self, challenge: &str) {
        self.challenge.set_label(&clean(challenge));
        self.challenge.set_visible(true);
        self.secret.set_text("");
        self.secret.set_sensitive(true);
        self.secret.set_visible(true);
        self.submit.set_sensitive(true);
        self.secret.grab_focus();
    }

    pub fn clear(&self) {
        self.secret.set_text("");
        self.secret.set_sensitive(false);
        self.submit.set_sensitive(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_messages_and_drop_direction_overrides() {
        assert_eq!(clean("\u{202e}Example\n  request\u{0}"), "Example request");
    }
    #[test]
    #[ignore = "UI mock only. Requires an isolated Wayland compositor and private bus."]
    fn mock_widgets_without_authentication() {
        use std::{
            env,
            path::PathBuf,
            time::{Duration, Instant},
        };
        let dir = PathBuf::from(env::var_os("PICKLEDE_PREVIEW_DIR").unwrap())
            .canonicalize()
            .unwrap();
        assert!(dir.starts_with("/tmp") && dir != std::path::Path::new("/tmp"));
        for key in [
            "XDG_RUNTIME_DIR",
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
        ] {
            assert!(
                PathBuf::from(env::var_os(key).unwrap())
                    .canonicalize()
                    .unwrap()
                    .starts_with(&dir)
            );
        }
        assert_eq!(env::var("GSETTINGS_BACKEND").unwrap(), "memory");
        assert!(env::var_os("DISPLAY").is_none() && env::var_os("PICKLEDE_SESSION").is_none());
        assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
        assert!(dir.join("picklede-0.ctl").exists());
        assert!(
            env::var("DBUS_SESSION_BUS_ADDRESS")
                .unwrap()
                .starts_with(&format!("unix:path={}", dir.display()))
        );
        assert_eq!(
            env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(),
            format!("unix:path={}/nosys", dir.display())
        );
        assert!(!dir.join("nosys").exists());
        let dialog = Prompt::new(
            "Preview only. No real request is active.",
            "org.picklede.Mock",
            &["sample", "example"],
        )
        .unwrap();
        dialog.window.present();
        assert!(!dialog.secret.is_visible() && !dialog.secret.shows_peek_icon());
        dialog.account.set_selected(1);
        dialog.selected("example");
        dialog.message("Mock conversation", false);
        dialog.request("Test input");
        assert!(dialog.secret.is_visible() && dialog.submit.is_sensitive());
        let stop = Instant::now() + Duration::from_millis(350);
        while Instant::now() < stop {
            glib::MainContext::default().iteration(false);
            std::thread::sleep(Duration::from_millis(2));
        }
        dialog.clear();
        assert!(!dialog.submit.is_sensitive() && !dialog.secret.is_sensitive());
        dialog.window.destroy();
    }
}
