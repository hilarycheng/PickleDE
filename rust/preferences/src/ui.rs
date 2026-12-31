use crate::{appearance, config, pages, panel, shortcuts, startup, system, theme};
use anyhow::Result;
use gtk::{Align, Orientation, gdk, gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};

pub type Model = Rc<Editor>;

pub struct Editor {
    pub draft: RefCell<Value>,
    pub saved: RefCell<Value>,
    pub state: RefCell<Value>,
    pub changes: RefCell<appearance::Changes>,
    pub shared: RefCell<crate::shared::Changes>,
    pub profile_drafts: RefCell<crate::addresses::Drafts>,
    pub default_type: std::cell::Cell<usize>,
    pub window: glib::WeakRef<gtk::ApplicationWindow>,
    // The Layout page owns the form. Dropping the page releases its widgets.
    pub workspace_form: RefCell<Option<std::rc::Weak<dyn Fn() -> bool>>>,
    stack: glib::WeakRef<gtk::Stack>,
    message: gtk::Label,
    style: gtk::CssProvider,
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(Orientation::Vertical, spacing)
}
pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(Orientation::Horizontal, spacing)
}
pub fn label(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    if !class.is_empty() {
        label.add_css_class(class);
    }
    label
}

pub fn icon(name: &str, title: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(name);
    button.set_tooltip_text(Some(title));
    button.update_property(&[gtk::accessible::Property::Label(title)]);
    button.add_css_class("icon");
    button
}

pub fn button(text: &str, call: impl Fn() + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    button.connect_clicked(move |_| call());
    button
}

pub fn row(
    area: &gtk::Box,
    title: &str,
    detail: &str,
    control: &impl IsA<gtk::Widget>,
) -> gtk::Box {
    let row = hbox(12);
    row.add_css_class("pref-row");
    let words = vbox(3);
    words.set_hexpand(true);
    words.set_valign(Align::Center);
    let caption = label(title, "heading");
    caption.set_mnemonic_widget(Some(control));
    words.append(&caption);
    if !detail.is_empty() {
        let note = label(detail, "muted");
        note.set_max_width_chars(84);
        words.append(&note);
    }
    control.set_valign(Align::Center);
    row.append(&words);
    row.append(control);
    area.append(&row);
    row
}

pub fn heading(area: &gtk::Box, title: &str, detail: &str) {
    let name = label(title, "headline");
    area.append(&name);
    if !detail.is_empty() {
        let note = label(detail, "hint");
        note.set_margin_bottom(5);
        area.append(&note);
    }
}

pub fn dropdown(names: &[&str], selected: usize) -> gtk::DropDown {
    let list = gtk::DropDown::from_strings(names);
    list.set_selected(selected as u32);
    // The popup's custom labels do not supply text to GTK's search filter.
    list.set_expression(Some(gtk::StringObject::this_expression("string")));
    // GTK 4.12 added substring matching. Keep prefix search on older builds.
    if list.has_property("search-match-mode") {
        list.set_property("search-match-mode", gtk::StringFilterMatchMode::Substring);
    }
    list.set_enable_search(names.len() > 7);
    let factory = gtk::SignalListItemFactory::new();
    let min_chars = names
        .iter()
        .map(|s| s.chars().count())
        .max()
        .unwrap_or_default()
        .min(12) as i32;
    factory.connect_setup(move |_, obj| {
        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
        let text = gtk::Label::builder()
            .width_chars(min_chars)
            .max_width_chars(18)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.)
            .build();
        item.set_child(Some(&text));
    });
    factory.connect_bind(|_, obj| {
        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
        if let (Some(child), Some(value)) = (
            item.child().and_downcast::<gtk::Label>(),
            item.item().and_downcast::<gtk::StringObject>(),
        ) {
            child.set_label(&value.string());
            child.set_tooltip_text(Some(&value.string()));
        }
    });
    list.set_factory(Some(&factory));
    list
}

pub fn empty(area: &gtk::Box) {
    while let Some(widget) = area.first_child() {
        area.remove(&widget);
    }
}

pub fn load_style(provider: &gtk::CssProvider, colors: &theme::Colors) {
    let [base, text, accent, surface] = colors;
    provider.load_from_data(
        &include_str!("style.css")
            .replace("BASE", base)
            .replace("INK", text)
            .replace("ACCENT", accent)
            .replace("SURFACE", surface)
            .replace("CONTRAST", theme::contrast(accent)),
    );
}

impl Editor {
    pub fn get(&self, key: &str, default: Value) -> Value {
        self.draft.borrow().pointer(key).cloned().unwrap_or(default)
    }

    pub fn set(&self, key: &str, value: Value) {
        let mut opts = self.draft.borrow_mut();
        let parts = key.strip_prefix('/').expect("absolute option path");
        if let Some((section, field)) = parts.split_once('/') {
            if value.is_null() {
                if let Some(group) = opts.get_mut(section).and_then(Value::as_object_mut) {
                    group.remove(field);
                    if group.is_empty() {
                        opts.as_object_mut().unwrap().remove(section);
                    }
                }
            } else {
                opts[section][field] = value;
            }
        } else if value.is_null() {
            opts.as_object_mut().unwrap().remove(parts);
        } else {
            opts[parts] = value;
        }
    }

    pub fn note(&self, text: &str, error: bool) {
        if error {
            self.message.add_css_class("danger");
        } else {
            self.message.remove_css_class("danger");
        }
        self.message.set_label(text);
        self.message.set_visible(!text.is_empty());
    }
    pub fn report(&self, result: Result<()>) {
        if let Err(e) = result {
            self.note(&format!("{e:#}"), true);
        }
    }
    pub fn go(&self, name: &str) {
        if let Some(stack) = self.stack.upgrade() {
            stack.set_visible_child_name(name);
        }
    }
    pub fn colors(&self) -> theme::Colors {
        theme::selected(&self.draft.borrow(), appearance::light())
    }
    pub fn restyle(&self) {
        load_style(&self.style, &self.colors());
    }

    pub fn choose(
        self: &Rc<Self>,
        area: &gtk::Box,
        key: &'static str,
        title: &str,
        detail: &str,
        default: Value,
        values: Vec<(Value, String)>,
    ) -> gtk::DropDown {
        let current = self.get(key, default);
        let index = values.iter().position(|(v, _)| *v == current).unwrap_or(0);
        let menu = dropdown(
            &values.iter().map(|v| v.1.as_str()).collect::<Vec<_>>(),
            index,
        );
        menu.set_widget_name(key.trim_start_matches('/'));
        let ui = self.clone();
        menu.connect_selected_notify(move |m| {
            if let Some((value, _)) = values.get(m.selected() as usize) {
                ui.set(key, value.clone());
            }
        });
        row(area, title, detail, &menu);
        menu
    }

    pub fn choice(
        self: &Rc<Self>,
        area: &gtk::Box,
        key: &'static str,
        title: &str,
        detail: &str,
        items: &[(&str, &str)],
    ) -> gtk::DropDown {
        let values = items
            .iter()
            .map(|&(id, title)| (json!(id), title.to_owned()))
            .collect();
        self.choose(area, key, title, detail, json!(items[0].0), values)
    }

    pub fn switch(
        self: &Rc<Self>,
        area: &gtk::Box,
        key: &'static str,
        title: &str,
        detail: &str,
        default: bool,
    ) -> gtk::Switch {
        let toggle = gtk::Switch::builder()
            .active(self.get(key, json!(default)) == true)
            .build();
        toggle.set_widget_name(key.trim_start_matches('/'));
        let ui = self.clone();
        toggle.connect_active_notify(move |w| ui.set(key, w.is_active().into()));
        row(area, title, detail, &toggle);
        toggle
    }

    pub fn number(
        self: &Rc<Self>,
        area: &gtk::Box,
        key: &'static str,
        title: &str,
        detail: &str,
        range: (i32, i32, i32),
    ) -> gtk::SpinButton {
        let (initial, min, max) = range;
        let field = gtk::SpinButton::with_range(min as f64, max as f64, 1.);
        field.set_value(
            self.get(key, json!(initial))
                .as_f64()
                .unwrap_or(initial as f64),
        );
        field.set_widget_name(key.trim_start_matches('/'));
        let ui = self.clone();
        field.connect_value_changed(move |w| ui.set(key, json!(w.value_as_int())));
        row(area, title, detail, &field);
        field
    }

    pub fn action(
        self: &Rc<Self>,
        area: &gtk::Box,
        title: &str,
        detail: &str,
        label: &str,
        args: &'static [&'static str],
    ) {
        let ui = self.clone();
        let launch = button(label, move || ui.report(config::launch(args)));
        let missing = if glib::find_program_in_path(config::program(args[0])).is_none() {
            Some(args[0])
        } else if let ["picklede-tools", "system-panel", panel, ..] = args {
            let (fallback, choices) = match *panel {
                "network" | "wifi" => (
                    "nm-connection-editor",
                    "GNOME Control Center or NetworkManager's connection editor",
                ),
                "bluetooth" => ("blueman-manager", "GNOME Control Center or Blueman"),
                "sound" => ("pavucontrol", "GNOME Control Center or pavucontrol"),
                _ => ("gnome-control-center", "GNOME Control Center"),
            };
            ["gnome-control-center", fallback]
                .iter()
                .all(|name| glib::find_program_in_path(name).is_none())
                .then_some(choices)
        } else {
            None
        };
        launch.set_sensitive(!config::preview() && missing.is_none());
        let reason = if config::preview() {
            " Unavailable in a preview.".into()
        } else if let Some(tool) = missing {
            format!(" Install {tool} to use this action.")
        } else {
            String::new()
        };
        row(area, title, &format!("{detail}{reason}"), &launch);
    }

    pub fn refresh(self: &Rc<Self>) {
        let Some(stack) = self.stack.upgrade() else {
            return;
        };
        let Some(child) = stack.visible_child().and_downcast::<gtk::ScrolledWindow>() else {
            return;
        };
        let Some(page) = stack.visible_child_name() else {
            return;
        };
        let area = vbox(9);
        area.set_margin_top(14);
        area.set_margin_start(16);
        area.set_margin_end(16);
        area.set_margin_bottom(14);
        child.set_child(Some(&area));
        child.vadjustment().set_value(0.);
        self.note("", false);
        match page.as_str() {
            "Layout" => pages::layout(self, &area),
            "Desktop" => pages::desktop(self, &area),
            "Displays" => crate::displays::page(self, &area),
            "Themes" => pages::themes(self, &area),
            "Wallpaper" => pages::wallpaper(self, &area),
            "GTK & GNOME" => appearance::page(self, &area),
            "Login Screen" => crate::login_screen::page(self, &area),
            "Panel" => panel::page(self, &area),
            "Applets" => startup::page(self, &area, true),
            "Startup apps" => startup::page(self, &area, false),
            "Clipboard" => pages::clipboard(self, &area),
            "Notifications" => pages::notifications(self, &area),
            "Power & Lock" => crate::power::page(self, &area),
            "Date & Time" => crate::clock::time(self, &area),
            "System" => crate::clock::about(self, &area),
            "Color & Tablets" => crate::hardware::page(self, &area),
            "Search" => crate::search::page(self, &area),
            "Online Accounts" => crate::online::page(self, &area),
            "Sharing" => crate::sharing::page(self, &area),
            "Accessibility" => crate::accessibility::page(self, &area),
            "Privacy" => crate::privacy::page(self, &area),
            "App Permissions" => crate::permissions::page(self, &area),
            "Users" => crate::users::page(self, &area),
            "Region & Language" => crate::region::page(self, &area),
            "Printers" => crate::printers::page(self, &area),
            "Audio Profiles" => crate::cards::page(self, &area),
            "Microphones" => crate::microphones::page(self, &area),
            "Bluetooth Devices" => crate::pairing::page(self, &area),
            "VPN & Mobile" => crate::tunnels::page(self, &area),
            "Proxy" => crate::proxy::page(self, &area),
            "IP & DNS" => crate::addresses::page(self, &area),
            "Wi-Fi" => crate::wireless::page(self, &area),
            "Default Apps" => crate::defaults::page(self, &area),
            "Sound" => system::sound(self, &area),
            "Network" => system::network(self, &area),
            "Bluetooth" => system::bluetooth(self, &area),
            "Input Method" => system::input(self, &area),
            "Mouse & Touchpad" => crate::peripherals::pointer(self, &area),
            "Keyboard" => crate::keyboard::page(self, &area),
            "Shortcuts" => shortcuts::page(self, &area),
            "Session health" => system::health(self, &area),
            _ => {}
        }
    }

    pub fn save(self: &Rc<Self>) {
        if let Some(win) = self.window.upgrade() {
            gtk::prelude::GtkWindowExt::set_focus(&win, gtk::Widget::NONE);
        }
        let form = self
            .workspace_form
            .borrow()
            .as_ref()
            .and_then(std::rc::Weak::upgrade);
        if let Some(stage) = form
            && !stage()
        {
            return;
        }
        let before = self.saved.borrow().clone();
        let mut after = self.draft.borrow().clone();
        appearance::remember(&before, &mut after);
        let pointer_changed = self.shared.borrow().keys().any(|(schema, _)| {
            matches!(
                *schema,
                "org.gnome.desktop.peripherals.mouse" | "org.gnome.desktop.peripherals.touchpad"
            )
        });
        let result = config::apply(
            &before,
            &after,
            &self.changes.borrow(),
            &self.shared.borrow(),
        );
        match result {
            Ok(()) => {
                self.draft.replace(after.clone());
                self.saved.replace(after);
                self.changes.borrow_mut().clear();
                self.shared.borrow_mut().clear();
                if let Ok(state) = config::query(&["query"]) {
                    self.state.replace(state);
                }
                self.restyle();
                let current = self.stack.upgrade().and_then(|s| s.visible_child_name());
                if matches!(
                    current.as_deref(),
                    Some(
                        "Shortcuts"
                            | "GTK & GNOME"
                            | "Mouse & Touchpad"
                            | "Keyboard"
                            | "Power & Lock"
                            | "Proxy"
                            | "Search"
                            | "Accessibility"
                            | "Privacy"
                            | "Region & Language"
                            | "System"
                    )
                ) {
                    self.refresh();
                }
                let text = if config::preview() {
                    "Applied to this preview."
                } else if pointer_changed {
                    "Preferences saved. Use Check devices in Mouse & Touchpad to verify hardware support."
                } else if [
                    "login_size",
                    "language_locale",
                    "formats_locale",
                    "applications",
                    "applets",
                    "applet_apps",
                    "wayland_only",
                    "software_renderer",
                ]
                .iter()
                .any(|k| before[*k] != self.saved.borrow()[*k])
                {
                    "Saved. Login settings take effect at the next sign-in."
                } else {
                    "Changes applied."
                };
                self.note(text, false);
            }
            Err(error) => self.note(&format!("{error:#}"), true),
        }
    }
}

pub const SECTIONS: &[(&str, &str)] = &[
    ("Layout", "view-grid-symbolic"),
    ("Desktop", "video-display-symbolic"),
    ("Themes", "applications-graphics-symbolic"),
    ("Wallpaper", "image-x-generic-symbolic"),
    ("GTK & GNOME", "preferences-desktop-font-symbolic"),
    ("Panel", "view-more-horizontal-symbolic"),
    ("Applets", "application-x-addon-symbolic"),
    ("Notifications", "preferences-system-notifications-symbolic"),
    ("Displays", "computer-symbolic"),
    ("Color & Tablets", "preferences-color-symbolic"),
    ("Mouse & Touchpad", "input-mouse-symbolic"),
    ("Keyboard", "input-keyboard-symbolic"),
    ("Input Method", "input-keyboard-symbolic"),
    (
        "Shortcuts",
        "preferences-desktop-keyboard-shortcuts-symbolic",
    ),
    ("Printers", "printer-symbolic"),
    ("Network", "network-wired-symbolic"),
    ("Wi-Fi", "network-wireless-symbolic"),
    ("IP & DNS", "network-wired-symbolic"),
    ("Proxy", "network-server-symbolic"),
    ("VPN & Mobile", "network-vpn-symbolic"),
    ("Bluetooth", "bluetooth-symbolic"),
    ("Bluetooth Devices", "bluetooth-symbolic"),
    ("Sharing", "network-transmit-receive-symbolic"),
    ("Sound", "audio-volume-high-symbolic"),
    ("Microphones", "audio-input-microphone-symbolic"),
    ("Audio Profiles", "audio-card-symbolic"),
    ("Default Apps", "application-x-executable-symbolic"),
    ("Search", "system-search-symbolic"),
    ("Startup apps", "system-run-symbolic"),
    ("Clipboard", "edit-paste-symbolic"),
    ("App Permissions", "changes-prevent-symbolic"),
    ("Online Accounts", "goa-panel-symbolic"),
    ("System", "computer-symbolic"),
    ("Power & Lock", "battery-symbolic"),
    ("Date & Time", "preferences-system-time-symbolic"),
    ("Region & Language", "preferences-desktop-locale-symbolic"),
    ("Users", "system-users-symbolic"),
    ("Privacy", "security-high-symbolic"),
    (
        "Accessibility",
        "preferences-desktop-accessibility-symbolic",
    ),
    ("Session health", "utilities-system-monitor-symbolic"),
    ("Login Screen", "system-lock-screen-symbolic"),
];

fn matches_section(name: &str, text: &str) -> bool {
    let keywords = match name {
        "Mouse & Touchpad" => "trackpad pointer acceleration scroll",
        "Keyboard" => "xkb typing layout repeat",
        "Input Method" => "fcitx ime language",
        "Shortcuts" => "hotkeys keybindings",
        "Power & Lock" => "battery suspend screen saver idle",
        "Displays" => "screens monitors arrangement",
        "Color & Tablets" => "icc colord stylus wacom",
        "Region & Language" => "locale formats",
        "Date & Time" => "timezone ntp",
        "Wi-Fi" => "wifi wireless",
        "IP & DNS" => "ethernet address ipv4 ipv6",
        "VPN & Mobile" => "modem wwan broadband",
        "Bluetooth Devices" => "pairing",
        "Default Apps" => "applications file associations mime calculator",
        "App Permissions" => "applications portals",
        "Microphones" => "recording audio input",
        "Sound" => "speaker volume output",
        "Panel" => "radio after logout account lingering background playback widgets",
        "Layout" => {
            "workspaces tiling multitasking desktop default placement window rules applications children focus policy keep active"
        }
        "Notifications" => "notification center alerts dismiss",
        "GTK & GNOME" => "fonts cursor",
        "Accessibility" => "universal access contrast",
        "Printers" => "cups printing",
        "System" => {
            "about hostname fans fan speed rpm sensors cooling gpu reset amdgpu fault diagnostics recording reports"
        }
        "Users" => "accounts",
        "Login Screen" => "greeting session radio clock login",
        _ => "",
    };
    let terms = format!("{} {keywords}", name.to_lowercase());
    text.to_lowercase()
        .split_whitespace()
        .all(|word| terms.contains(word))
}

pub fn show(
    app: &gtk::Application,
    state: Value,
    opts: Value,
    target: &str,
    display: &str,
) -> Model {
    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("PickleDE Settings")
        .default_width(980)
        .default_height(680)
        .build();
    win.add_css_class("preferences");
    let bar = gtk::HeaderBar::builder().show_title_buttons(false).build();
    bar.set_margin_top(12);
    bar.set_margin_start(12);
    bar.set_margin_end(12);
    win.set_titlebar(Some(&bar));
    let close = icon("window-close-symbolic", "Close");
    close.connect_clicked(glib::clone!(
        #[weak]
        win,
        move |_| win.close()
    ));
    let size = icon("window-maximize-symbolic", "Maximize");
    size.set_widget_name("settings-size");
    size.connect_clicked(glib::clone!(
        #[weak]
        win,
        move |_| {
            if win.is_maximized() {
                win.unmaximize()
            } else {
                win.maximize()
            }
        }
    ));
    win.connect_maximized_notify(glib::clone!(
        #[weak]
        size,
        move |win| {
            let max = win.is_maximized();
            size.set_icon_name(if max {
                "window-restore-symbolic"
            } else {
                "window-maximize-symbolic"
            });
            size.set_tooltip_text(Some(if max { "Restore" } else { "Maximize" }));
        }
    ));
    let guide = gtk::Button::with_label("Welcome");
    guide.set_widget_name("welcome-guide");
    bar.pack_start(&close);
    bar.pack_start(&size);
    bar.pack_start(&guide);
    let title = label("PickleDE Settings", "heading");
    bar.set_title_widget(Some(&title));
    let save = gtk::Button::with_label("Apply");
    save.set_widget_name("settings-apply");
    save.set_tooltip_text(Some("Apply changes · Ctrl + Enter"));
    save.add_css_class("suggested-action");
    bar.pack_end(&save);
    let sections: &'static [(&str, &str)] = if config::in_session() && state["backend"] == "direct"
    {
        SECTIONS
    } else {
        &SECTIONS[..SECTIONS.len() - 1]
    };
    let target = if target == "Login Screen" && sections.len() != SECTIONS.len() {
        "Layout"
    } else {
        target
    };
    let compact = dropdown(&sections.iter().map(|&(n, _)| n).collect::<Vec<_>>(), 0);
    compact.update_property(&[gtk::accessible::Property::Label("Settings section")]);
    let content = hbox(0);
    content.set_margin_start(12);
    content.set_margin_end(12);
    content.set_margin_bottom(12);
    win.set_child(Some(&content));
    let nav = vbox(4);
    let side = vbox(8);
    side.add_css_class("rail");
    side.set_visible(false);
    side.set_width_request(207);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Find a setting")
        .build();
    search.set_widget_name("section-filter");
    search.update_property(&[gtk::accessible::Property::Label("Find a setting")]);
    side.append(&search);
    let results = gtk::ScrolledWindow::builder()
        .child(&nav)
        .vexpand(true)
        .propagate_natural_width(true)
        .hscrollbar_policy(gtk::PolicyType::External)
        .build();
    side.append(&results);
    content.append(&side);
    let right = vbox(0);
    right.set_hexpand(true);
    content.append(&right);
    let message = label("", "message");
    message.set_widget_name("settings-message");
    message.set_visible(false);
    right.append(&message);
    let stack = gtk::Stack::builder()
        .vhomogeneous(false)
        .hhomogeneous(false)
        .vexpand(true)
        .build();
    stack.set_widget_name("section-stack");
    right.append(&stack);
    let style = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().unwrap(),
        &style,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let ui = Rc::new(Editor {
        draft: RefCell::new(opts.clone()),
        saved: RefCell::new(opts),
        state: RefCell::new(state),
        changes: RefCell::new(appearance::Changes::default()),
        shared: RefCell::default(),
        profile_drafts: RefCell::default(),
        default_type: std::cell::Cell::default(),
        style,
        message,
        stack: stack.downgrade(),
        window: win.downgrade(),
        workspace_form: RefCell::default(),
    });
    ui.restyle();
    let mut captions = Vec::new();
    let mut links: Vec<gtk::ToggleButton> = Vec::new();
    for (i, &(name, symbol)) in sections.iter().enumerate() {
        if let Some(group) = match name {
            "Layout" => Some("Desktop"),
            "Displays" => Some("Devices"),
            "Network" => Some("Connections"),
            "Sound" => Some("Audio"),
            "Default Apps" => Some("Applications"),
            "System" => Some("System"),
            _ => None,
        } {
            let caption = label(&group.to_uppercase(), "category");
            if i > 0 {
                caption.set_margin_top(10);
            }
            nav.append(&caption);
            captions.push(caption);
        }
        let link = gtk::ToggleButton::new();
        link.set_group(links.first());
        let line = hbox(10);
        line.append(&gtk::Image::from_icon_name(symbol));
        line.append(&label(name, ""));
        link.set_child(Some(&line));
        link.connect_clicked(glib::clone!(
            #[strong]
            ui,
            move |_| ui.go(name)
        ));
        nav.append(&link);
        links.push(link);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        stack.add_named(&scroll, Some(name));
    }
    let empty = label("No matching settings", "muted");
    empty.set_widget_name("section-empty");
    empty.set_visible(false);
    nav.append(&empty);
    let filters = links.clone();
    search.connect_changed(move |field| {
        let text = field.text();
        for caption in &captions {
            caption.set_visible(text.trim().is_empty());
        }
        let mut matched = false;
        for ((name, _), link) in sections.iter().zip(&filters) {
            let show = matches_section(name, &text);
            matched |= show;
            link.set_visible(show);
        }
        empty.set_visible(!matched);
        results.vadjustment().set_value(0.);
    });
    search.connect_activate(glib::clone!(
        #[strong]
        ui,
        move |field| {
            let text = field.text();
            if !text.trim().is_empty()
                && let Some((name, _)) = sections.iter().find(|(n, _)| matches_section(n, &text))
            {
                field.set_text("");
                ui.go(name);
            }
        }
    ));
    let find = gio::SimpleAction::new("find", None);
    find.connect_activate(glib::clone!(
        #[weak]
        search,
        #[weak]
        compact,
        move |_, _| {
            if search.is_mapped() {
                search.grab_focus();
                search.select_region(0, -1);
            } else {
                compact.grab_focus();
                compact.activate();
            }
        }
    ));
    win.add_action(&find);
    app.set_accels_for_action("win.find", &["<Control>f"]);
    if config::preview() {
        let preview = label("Preview session\nChanges clear on exit.", "muted");
        preview.set_vexpand(true);
        preview.set_valign(Align::End);
        nav.append(&preview);
    }
    let initial = sections
        .iter()
        .position(|&(name, _)| name == target)
        .unwrap_or(0);
    links[initial].set_active(true);
    compact.set_selected(initial as u32);
    ui.go(target);
    compact.connect_selected_notify(glib::clone!(
        #[strong]
        ui,
        move |menu| {
            if let Some(&(name, _)) = sections.get(menu.selected() as usize) {
                ui.go(name);
            }
        }
    ));
    stack.connect_visible_child_name_notify(glib::clone!(
        #[strong]
        ui,
        #[strong]
        compact,
        move |stack| {
            if let Some(name) = stack.visible_child_name()
                && let Some(i) = sections.iter().position(|&(n, _)| name == n)
            {
                links[i].set_active(true);
                compact.set_selected(i as u32);
                for &(old, _) in sections {
                    if old != name
                        && let Some(scroll) = stack
                            .child_by_name(old)
                            .and_downcast::<gtk::ScrolledWindow>()
                    {
                        scroll.set_child(gtk::Widget::NONE);
                    }
                }
                ui.refresh();
            }
        }
    ));
    win.connect_realize(glib::clone!(
        #[weak]
        side,
        #[weak]
        bar,
        #[weak]
        guide,
        move |win| {
            if let Some(surface) = win.surface() {
                surface.connect_layout(glib::clone!(
                    #[strong]
                    title,
                    #[strong]
                    compact,
                    #[weak]
                    side,
                    #[weak]
                    bar,
                    #[weak]
                    guide,
                    move |_, width, _| {
                        let wide = width >= 770;
                        side.set_visible(wide);
                        guide.set_visible(width >= 560);
                        let target: &gtk::Widget = if wide {
                            title.upcast_ref()
                        } else {
                            compact.upcast_ref()
                        };
                        if bar.title_widget().as_ref() != Some(target) {
                            bar.set_title_widget(Some(target));
                        }
                    }
                ));
            }
        }
    ));
    guide.connect_clicked(glib::clone!(
        #[strong]
        ui,
        move |_| ui.report(config::launch(&["picklede-preferences", "--welcome"]))
    ));
    save.connect_clicked(glib::clone!(
        #[strong]
        ui,
        move |_| ui.save()
    ));
    let apply = gio::SimpleAction::new("apply", None);
    apply.connect_activate(glib::clone!(
        #[strong]
        ui,
        move |_, _| ui.save()
    ));
    let quit = gio::SimpleAction::new("close", None);
    quit.connect_activate(glib::clone!(
        #[weak]
        win,
        move |_, _| win.close()
    ));
    win.add_action(&apply);
    win.add_action(&quit);
    app.set_accels_for_action("win.apply", &["<Control>Return"]);
    app.set_accels_for_action("win.close", &["Escape", "<Control>w"]);
    if let Some(bus) = app.dbus_connection() {
        let subscription = bus.subscribe_to_signal(
            None,
            Some(crate::APP),
            None,
            Some(crate::OBJECT),
            Some(display),
            gio::DBusSignalFlags::NONE,
            glib::clone!(
                #[strong]
                ui,
                move |signal| {
                    if let Some((_, _, name)) = crate::LINKS
                        .iter()
                        .find(|(_, s, _)| signal.signal_name == *s)
                    {
                        ui.go(name);
                    }
                }
            ),
        );
        win.connect_destroy(move |_| {
            let _keep_until_destroy = &subscription;
        });
    }
    ui.refresh();
    win.present();
    ui
}
