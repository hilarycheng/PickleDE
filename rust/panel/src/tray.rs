//! StatusNotifier watcher, host and DBusMenu consumer. No polling or shell evaluation.
use crate::{
    App, WeakApp,
    bus::{BUS_PATH, DBUS, PROPERTIES, query, send},
    config::{self, Item},
    display::Point,
    feed::plain,
    icon::Pixels,
    input::{LEFT, MIDDLE, RIGHT},
    model::{Chip, Glyph, Model, Target, Tone},
};
use cairo::ImageSurface;
use gio::{DBusConnection, DBusSignalFlags, SignalSubscription};
use glib::{Variant, VariantDict, variant::ToVariant};
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const ROOT: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const XML: &str = r#"<node>
<interface name="org.kde.StatusNotifierWatcher">
 <method name="RegisterStatusNotifierItem"><arg type="s" direction="in"/></method>
 <method name="RegisterStatusNotifierHost"><arg type="s" direction="in"/></method>
 <property name="RegisteredStatusNotifierItems" type="as" access="read"/>
 <property name="IsStatusNotifierHostRegistered" type="b" access="read"/>
 <property name="ProtocolVersion" type="i" access="read"/>
 <signal name="StatusNotifierItemRegistered"><arg type="s"/></signal>
 <signal name="StatusNotifierItemUnregistered"><arg type="s"/></signal>
 <signal name="StatusNotifierHostRegistered"/>
</interface>
</node>"#;

type MenuActions = Vec<(u32, i32)>;
#[derive(Default)]
pub struct Tray {
    enabled: bool,
    generation: u64,
    next_id: u32,
    watch: Option<Watcher>,
    items: BTreeMap<u32, Entry>,
    actions: MenuActions,
    menu_epoch: u64,
}
struct Watcher {
    bus: DBusConnection,
    object: Option<gio::RegistrationId>,
    name: Option<gio::OwnerId>,
    _subscriptions: Vec<SignalSubscription>,
    primary: bool,
}
impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(id) = self.name.take() {
            gio::bus_unown_name(id);
        }
        if let Some(id) = self.object.take() {
            let _ = self.bus.unregister_object(id);
        }
    }
}
struct Entry {
    name: String,
    owner: String,
    path: String,
    menu: Option<String>,
    menu_only: bool,
    pending: bool,
    changed: bool,
    serial: u64,
    chip: Option<Chip>,
}
impl Entry {
    fn address(&self) -> String {
        format!("{}{}", self.name, self.path)
    }
}
fn address(raw: &str, sender: &str) -> Option<(String, String)> {
    let (name, path) = match raw.find('/') {
        Some(0) => (sender, raw),
        Some(at) => raw.split_at(at),
        None => (raw, "/StatusNotifierItem"),
    };
    if !gio::dbus_is_name(name)
        || name == DBUS
        || path.len() > 1024
        || !Variant::is_object_path(path)
    {
        return None;
    }
    Some((name.to_string(), path.to_string()))
}

impl Tray {
    pub fn configure(
        &mut self,
        model: &mut Model,
        icons: &mut HashMap<u32, ImageSurface>,
        weak: WeakApp,
    ) {
        let enabled = config::live() && model.cfg.has(Item::Tray);
        if enabled == self.enabled {
            return;
        }
        self.enabled = enabled;
        self.generation += 1;
        self.watch = None;
        self.items.clear();
        self.cancel_menu();
        model.tray.clear();
        icons.clear();
        if !enabled {
            return;
        }
        let generation = self.generation;
        glib::MainContext::default().spawn_local(async move {
            let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
                return;
            };
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let mut app = rc.borrow_mut();
            if app.tray.generation != generation {
                return;
            }
            if let Err(e) = app.tray.start(bus, weak) {
                eprintln!("picklede-panel: tray: {e}");
            }
        });
    }

    fn start(&mut self, bus: DBusConnection, weak: WeakApp) -> Result<(), crate::Error> {
        bus.set_exit_on_close(false);
        let info = gio::DBusNodeInfo::for_xml(XML)?
            .lookup_interface(WATCHER)
            .ok_or("missing watcher interface")?;
        let methods = weak.clone();
        let properties = weak.clone();
        let object = bus
            .register_object(ROOT, &info)
            .method_call(move |conn, sender, _, _, method, args, reply| {
                let Some(sender) = sender else {
                    reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Missing sender",
                    );
                    return;
                };
                let Some(raw) = args.child_value(0).get::<String>() else {
                    reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Missing address",
                    );
                    return;
                };
                match method {
                    "RegisterStatusNotifierItem" => {
                        if let Some((name, path)) = address(&raw, sender) {
                            Self::introduce(
                                methods.clone(),
                                conn,
                                name,
                                path,
                                Some(sender.to_string()),
                            );
                            reply.return_value(None);
                        } else {
                            reply.return_dbus_error(
                                "org.freedesktop.DBus.Error.InvalidArgs",
                                "Invalid item address",
                            );
                        }
                    }
                    "RegisterStatusNotifierHost" => {
                        let _ = conn.emit_signal(
                            None,
                            ROOT,
                            WATCHER,
                            "StatusNotifierHostRegistered",
                            None,
                        );
                        reply.return_value(None);
                    }
                    _ => reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.UnknownMethod",
                        "Unknown method",
                    ),
                }
            })
            .property(move |_, _, _, _, name| match name {
                "RegisteredStatusNotifierItems" => properties
                    .upgrade()
                    .map(|rc| {
                        rc.borrow()
                            .tray
                            .items
                            .values()
                            .map(Entry::address)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                    .to_variant(),
                "IsStatusNotifierHostRegistered" => true.to_variant(),
                _ => 0i32.to_variant(),
            })
            .build()?;

        let mut subscriptions = vec![];
        let notify = weak.clone();
        subscriptions.push(bus.subscribe_to_signal(
            Some(DBUS),
            Some(DBUS),
            Some("NameOwnerChanged"),
            Some(BUS_PATH),
            None,
            DBusSignalFlags::NONE,
            move |s| {
                let Some((name, old, new)) = s.parameters.get::<(String, String, String)>() else {
                    return;
                };
                if old.is_empty() || old == new {
                    return;
                }
                if let Some(app) = notify.upgrade() {
                    app.borrow_mut()
                        .remove_entries(|e| e.name == name || e.owner == name);
                }
            },
        ));
        for (interface, arg) in [(ITEM, None), (PROPERTIES, Some(ITEM))] {
            let notify = weak.clone();
            subscriptions.push(bus.subscribe_to_signal(
                None,
                Some(interface),
                None,
                None,
                arg,
                DBusSignalFlags::NONE,
                move |s| {
                    if let Some(rc) = notify.upgrade() {
                        let mut app = rc.borrow_mut();
                        if let Some((&id, _)) = app
                            .tray
                            .items
                            .iter()
                            .find(|(_, e)| e.owner == s.sender_name && e.path == s.object_path)
                        {
                            app.tray.refresh(id, notify.clone());
                        }
                    }
                },
            ));
        }
        let external = weak.clone();
        subscriptions.push(bus.subscribe_to_signal(
            Some(WATCHER),
            Some(WATCHER),
            None,
            Some(ROOT),
            None,
            DBusSignalFlags::NONE,
            move |s| {
                let Some(rc) = external.upgrade() else {
                    return;
                };
                if !rc.borrow().tray.watch.as_ref().is_some_and(|w| !w.primary) {
                    return;
                }
                let Some((raw,)) = s.parameters.get::<(String,)>() else {
                    return;
                };
                if s.signal_name == "StatusNotifierItemRegistered" {
                    if let Some((name, path)) = address(&raw, "") {
                        Self::introduce(external.clone(), s.connection.clone(), name, path, None);
                    }
                } else if s.signal_name == "StatusNotifierItemUnregistered" {
                    rc.borrow_mut()
                        .remove_entries(|entry| entry.address() == raw);
                }
            },
        ));

        let primary = weak.clone();
        // GIO passes a null connection on disconnect. Use the shared session
        // connection API, whose name-lost callback accepts that case.
        let name = gio::bus_own_name(
            gio::BusType::Session,
            WATCHER,
            gio::BusNameOwnerFlags::NONE,
            |_, _| {},
            move |conn, _| {
                if let Some(rc) = primary.upgrade()
                    && let Some(watch) = &mut rc.borrow_mut().tray.watch
                {
                    watch.primary = true;
                    let _ =
                        conn.emit_signal(None, ROOT, WATCHER, "StatusNotifierHostRegistered", None);
                }
            },
            move |conn, _| {
                let Some(rc) = weak.upgrade() else {
                    return;
                };
                if let Some(watch) = &mut rc.borrow_mut().tray.watch {
                    watch.primary = false;
                }
                let Some(conn) = conn else {
                    rc.borrow_mut().remove_entries(|_| true);
                    return;
                };
                let external = weak.clone();
                glib::MainContext::default().spawn_local(async move {
                    if let Some(unique) = conn.unique_name() {
                        send(
                            &conn,
                            WATCHER,
                            ROOT,
                            WATCHER,
                            "RegisterStatusNotifierHost",
                            Some((unique.as_str(),).to_variant()),
                        );
                    }
                    if let Some((value,)) = query(
                        &conn,
                        WATCHER,
                        ROOT,
                        PROPERTIES,
                        "Get",
                        Some((WATCHER, "RegisteredStatusNotifierItems").to_variant()),
                    )
                    .await
                    .and_then(|v| v.get::<(Variant,)>())
                    {
                        for raw in value
                            .get::<Vec<String>>()
                            .unwrap_or_default()
                            .into_iter()
                            .take(64)
                        {
                            if let Some((name, path)) = address(&raw, "") {
                                Self::introduce(external.clone(), conn.clone(), name, path, None);
                            }
                        }
                    }
                });
            },
        );
        self.watch = Some(Watcher {
            bus,
            object: Some(object),
            name: Some(name),
            _subscriptions: subscriptions,
            primary: false,
        });
        Ok(())
    }

    fn introduce(
        weak: WeakApp,
        bus: DBusConnection,
        name: String,
        path: String,
        sender: Option<String>,
    ) {
        glib::MainContext::default().spawn_local(async move {
            let Some((owner,)) = query(
                &bus,
                DBUS,
                BUS_PATH,
                DBUS,
                "GetNameOwner",
                Some((&name,).to_variant()),
            )
            .await
            .and_then(|v| v.get::<(String,)>()) else {
                return;
            };
            if sender.as_ref().is_some_and(|s| *s != owner) {
                return;
            }
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let mut app = rc.borrow_mut();
            let tray = &mut app.tray;
            if tray.watch.is_none()
                || tray.items.len() >= 64
                || tray
                    .items
                    .values()
                    .any(|e| e.owner == owner && e.path == path)
            {
                return;
            }
            tray.next_id = tray.next_id.wrapping_add(1);
            let id = tray.next_id;
            let entry = Entry {
                name,
                owner,
                path,
                menu: None,
                menu_only: false,
                pending: false,
                changed: false,
                serial: 0,
                chip: None,
            };
            tray.announce("StatusNotifierItemRegistered", &entry);
            tray.items.insert(id, entry);
            tray.refresh(id, weak);
        });
    }

    fn announce(&self, signal: &str, item: &Entry) {
        if let Some(w) = self.watch.as_ref().filter(|w| w.primary) {
            let _ = w.bus.emit_signal(
                None,
                ROOT,
                WATCHER,
                signal,
                Some(&(item.address(),).to_variant()),
            );
        }
    }

    fn refresh(&mut self, id: u32, weak: WeakApp) {
        let Some(entry) = self.items.get_mut(&id) else {
            return;
        };
        if entry.pending {
            entry.changed = true;
            return;
        }
        let Some(watch) = &self.watch else {
            return;
        };
        entry.pending = true;
        entry.changed = false;
        let bus = watch.bus.clone();
        let owner = entry.owner.clone();
        let path = entry.path.clone();
        glib::MainContext::default().spawn_local(async move {
            glib::timeout_future(Duration::from_millis(40)).await;
            let reply = query(
                &bus,
                &owner,
                &path,
                PROPERTIES,
                "GetAll",
                Some((ITEM,).to_variant()),
            )
            .await;
            let properties = reply
                .and_then(|v| v.try_child_value(0))
                .filter(|v| v.type_().as_str() == "a{sv}");
            let size = if let Some(rc) = weak.upgrade() {
                rc.borrow().model.cfg.icon * 2
            } else {
                return;
            };
            let update = if let Some(properties) = properties {
                gio::spawn_blocking(move || ItemData::read(&properties, size))
                    .await
                    .ok()
            } else {
                None
            };
            let Some(rc) = weak.upgrade() else {
                return;
            };
            let mut app = rc.borrow_mut();
            let Some(entry) = app.tray.items.get_mut(&id) else {
                return;
            };
            let again = entry.changed;
            entry.pending = false;
            if let Some(update) = update {
                entry.serial += 1;
                entry.menu = update.path;
                entry.menu_only = update.menu_only;
                entry.chip = if update.passive {
                    None
                } else {
                    Some(Chip::new(
                        Target::Tray(id),
                        "",
                        update.tip,
                        Glyph::Tray(id, entry.serial),
                        update.tone,
                    ))
                };
                if let Some(image) = update.pixels.and_then(Pixels::surface) {
                    app.icons.insert(id, image);
                } else {
                    app.icons.remove(&id);
                }
                app.update_tray();
            }
            if again {
                app.tray.refresh(id, weak);
            }
        });
    }
    pub fn cancel_menu(&mut self) {
        self.menu_epoch = self.menu_epoch.wrapping_add(1);
        self.actions.clear();
    }

    pub fn click(
        &mut self,
        id: u32,
        point: Point,
        (x, y): (i32, i32),
        button: u32,
        scroll: i32,
        weak: WeakApp,
    ) {
        self.cancel_menu();
        let (Some(entry), Some(watch)) = (self.items.get(&id), &self.watch) else {
            return;
        };
        let bus = watch.bus.clone();
        if scroll != 0 {
            send(
                &bus,
                &entry.owner,
                &entry.path,
                ITEM,
                "Scroll",
                Some((-120 * scroll, "vertical").to_variant()),
            );
            return;
        }
        if (button == RIGHT || (button == LEFT && entry.menu_only))
            && let Some(menu) = entry.menu.clone()
        {
            let owner = entry.owner.clone();
            let epoch = self.menu_epoch;
            glib::MainContext::default().spawn_local(async move {
                let _ = query(
                    &bus,
                    &owner,
                    &menu,
                    MENU,
                    "AboutToShow",
                    Some((0i32,).to_variant()),
                )
                .await;
                let fields = vec![
                    "label",
                    "type",
                    "visible",
                    "enabled",
                    "toggle-state",
                    "children-display",
                ];
                let args = (0i32, 3i32, fields).to_variant();
                let layout = query(&bus, &owner, &menu, MENU, "GetLayout", Some(args))
                    .await
                    .and_then(|v| v.try_child_value(1));
                let mut chips = vec![];
                let mut actions = vec![];
                if let Some(layout) = layout {
                    flatten(&layout, id, 0, &mut chips, &mut actions);
                }
                let Some(rc) = weak.upgrade() else {
                    return;
                };
                let mut app = rc.borrow_mut();
                if app.model.state.locked
                    || app.tray.menu_epoch != epoch
                    || !app.tray.items.contains_key(&id)
                {
                    return;
                }
                if chips.is_empty() {
                    // Some items advertise a menu path but implement only ContextMenu.
                    let item = &app.tray.items[&id];
                    send(
                        &bus,
                        &owner,
                        &item.path,
                        ITEM,
                        "ContextMenu",
                        Some((x, y).to_variant()),
                    );
                    return;
                }
                app.tray.actions = actions;
                let cfg = app.model.cfg.clone();
                app.screen.show(point, &cfg, None, chips);
                app.flush();
            });
        } else {
            let method = match button {
                LEFT if !entry.menu_only => "Activate",
                MIDDLE => "SecondaryActivate",
                RIGHT | LEFT => "ContextMenu",
                _ => return,
            };
            send(
                &bus,
                &entry.owner,
                &entry.path,
                ITEM,
                method,
                Some((x, y).to_variant()),
            );
        }
    }
    pub fn activate(&mut self, choice: usize) {
        if let Some((id, action)) = self.actions.get(choice)
            && let Some(item) = self.items.get(id)
            && let (Some(watch), Some(path)) = (&self.watch, &item.menu)
        {
            let stamp = (glib::monotonic_time() / 1000) as u32;
            send(
                &watch.bus,
                &item.owner,
                path,
                MENU,
                "Event",
                Some((*action, "clicked", 0i32.to_variant(), stamp).to_variant()),
            );
        }
        self.cancel_menu();
    }
}

impl App {
    fn remove_entries(&mut self, remove: impl Fn(&Entry) -> bool) {
        let ids: Vec<u32> = self
            .tray
            .items
            .iter()
            .filter(|(_, e)| remove(e))
            .map(|(&i, _)| i)
            .collect();
        if ids.is_empty() {
            return;
        }
        for id in ids {
            if let Some(entry) = self.tray.items.remove(&id) {
                self.tray.announce("StatusNotifierItemUnregistered", &entry);
                self.icons.remove(&id);
                if self.tray.actions.iter().any(|&(i, _)| i == id) {
                    self.clear_popup();
                }
            }
        }
        self.update_tray();
    }
    fn update_tray(&mut self) {
        self.model.tray = self
            .tray
            .items
            .values()
            .filter_map(|e| e.chip.clone())
            .collect();
        self.redraw();
    }
}

fn text(dict: &VariantDict, name: &str) -> String {
    dict.lookup_value(name, None)
        .and_then(|v| v.str().map(str::to_owned))
        .unwrap_or_default()
}
struct ItemData {
    passive: bool,
    path: Option<String>,
    menu_only: bool,
    tip: String,
    tone: Tone,
    pixels: Option<Pixels>,
}
impl ItemData {
    fn read(value: &Variant, size: i32) -> Self {
        let dict = VariantDict::new(Some(value));
        let status = text(&dict, "Status");
        let passive = status == "Passive";
        let attention = status == "NeedsAttention";
        let tone = if attention {
            Tone::Warning
        } else {
            Tone::Normal
        };
        let path = Some(text(&dict, "Menu")).filter(|s| Variant::is_object_path(s) && s != "/");
        let menu_only = dict
            .lookup::<bool>("ItemIsMenu")
            .ok()
            .flatten()
            .unwrap_or(false);
        let mut tip = String::new();
        if let Some(t) = dict.lookup_value("ToolTip", None)
            && t.type_().as_str() == "(sa(iiay)ss)"
        {
            for i in [2, 3] {
                if let Some(s) = t.child_value(i).str().filter(|s| !s.is_empty()) {
                    if !tip.is_empty() {
                        tip.push('\n');
                    }
                    tip.push_str(&plain(s));
                }
            }
        }
        if tip.is_empty() {
            tip = ["Title", "Id", "IconName"]
                .into_iter()
                .map(|key| text(&dict, key))
                .find(|s| !s.is_empty())
                .unwrap_or_else(|| "Tray item".into());
        }
        tip = tip.chars().take(2048).collect();
        let load = |prefix: &str| {
            dict.lookup_value(&format!("{prefix}Pixmap"), None)
                .and_then(|v| Pixels::pixmap(&v, size))
                .or_else(|| {
                    Pixels::named(
                        &text(&dict, &format!("{prefix}Name")),
                        &text(&dict, "IconThemePath"),
                        size,
                    )
                })
        };
        let pixels = if passive {
            None
        } else {
            attention
                .then(|| load("AttentionIcon"))
                .flatten()
                .or_else(|| load("Icon"))
        };
        Self {
            passive,
            path,
            menu_only,
            tip,
            tone,
            pixels,
        }
    }
}

fn flatten(
    node: &Variant,
    id: u32,
    depth: usize,
    chips: &mut Vec<Chip>,
    actions: &mut MenuActions,
) {
    if node.type_().as_str() != "(ia{sv}av)" || depth > 4 || actions.len() >= 64 {
        return;
    }
    let props = VariantDict::new(Some(&node.child_value(1)));
    if props.lookup::<bool>("visible").ok().flatten() == Some(false)
        || props.lookup::<bool>("enabled").ok().flatten() == Some(false)
    {
        return;
    }
    let children = node.child_value(2);
    let label = text(&props, "label")
        .replace("__", "\u{1f}")
        .replace('_', "")
        .replace('\u{1f}', "_");
    if !label.is_empty() && children.n_children() == 0 && text(&props, "type") != "separator" {
        let mark = if props.lookup::<i32>("toggle-state").ok().flatten() == Some(1) {
            "✓ "
        } else {
            ""
        };
        let prefix = "  ".repeat(depth.saturating_sub(1));
        let caption = format!(
            "{prefix}{mark}{}",
            label.chars().take(100).collect::<String>()
        );
        let Some(action) = node.child_value(0).get::<i32>() else {
            return;
        };
        chips.push(Chip::new(
            Target::Option(actions.len()),
            caption,
            "",
            Glyph::None,
            Tone::Normal,
        ));
        actions.push((id, action));
    }
    for child in children.iter().take(64) {
        if let Some(node) = child.as_variant() {
            flatten(&node, id, depth + 1, chips, actions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_and_private_menu_actions() {
        assert_eq!(
            address("/foo", ":1.20"),
            Some((":1.20".into(), "/foo".into()))
        );
        assert_eq!(
            address("org.example.Tray", ":1.20"),
            Some(("org.example.Tray".into(), "/StatusNotifierItem".into()))
        );
        assert!(address("not valid", "").is_none());
        assert!(address("org.example.Tray/../../", "").is_none());
        let menu_item = |i: i32, label: &str, enabled: bool| {
            (
                i,
                HashMap::from([
                    ("label", label.to_variant()),
                    ("enabled", enabled.to_variant()),
                ]),
                Vec::<Variant>::new(),
            )
                .to_variant()
        };
        let value = (
            0i32,
            HashMap::<String, Variant>::new(),
            vec![
                menu_item(1, "_Open", true),
                menu_item(2, "Hidden", false),
                menu_item(3, "_Quit", true),
            ],
        )
            .to_variant();
        let (mut chips, mut actions) = (vec![], vec![]);
        flatten(&value, 11, 0, &mut chips, &mut actions);
        assert_eq!(chips[0].text, "Open");
        assert_eq!(actions, vec![(11, 1), (11, 3)]);
    }
}

#[cfg(test)]
mod private_bus {
    use super::*;
    use crate::{config::Config, display::Screen, paint::Kind};
    use std::{
        cell::{Cell, RefCell},
        env,
        rc::Rc,
        time::Instant,
    };

    const ITEM_XML: &str = r#"<node><interface name="org.kde.StatusNotifierItem">
       <property name="Status" type="s" access="read"/>
       <property name="Title" type="s" access="read"/>
       <property name="Menu" type="o" access="read"/>
       <property name="IconPixmap" type="a(iiay)" access="read"/>
       <method name="Activate"><arg type="i"/><arg type="i"/></method>
       <method name="Scroll"><arg type="i"/><arg type="s"/></method>
       <signal name="NewStatus"><arg type="s"/></signal>
    </interface></node>"#;
    const MENU_XML: &str = r#"<node><interface name="com.canonical.dbusmenu">
        <method name="AboutToShow"><arg type="i"/><arg type="b" direction="out"/></method>
        <method name="GetLayout">
          <arg type="i"/><arg type="i"/><arg type="as"/>
          <arg type="u" direction="out"/><arg type="(ia{sv}av)" direction="out"/>
        </method>
        <method name="Event"><arg type="i"/><arg type="s"/><arg type="v"/><arg type="u"/></method>
    </interface></node>"#;

    #[test]
    #[ignore = "private session bus and isolated PickleDE --serve required"]
    fn status_and_menu() {
        let home = env::var("HOME").unwrap();
        assert!(
            home.starts_with("/tmp/picklede-panel-test.")
                && env::var("WAYLAND_DISPLAY").as_deref() == Ok("picklede-0")
        );
        for key in ["XDG_RUNTIME_DIR", "PICKLEDE_PREVIEW_DIR"] {
            assert_eq!(env::var(key).unwrap(), home);
        }
        assert!(
            env::var("DBUS_SESSION_BUS_ADDRESS")
                .unwrap()
                .starts_with("unix:path=/tmp/")
        );
        let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).unwrap();
        let methods = Rc::new(RefCell::new(vec![]));
        let passive = Rc::new(Cell::new(false));
        let status = passive.clone();
        let actions = methods.clone();
        let info = gio::DBusNodeInfo::for_xml(ITEM_XML)
            .unwrap()
            .lookup_interface(ITEM)
            .unwrap();
        let icon_id = bus
            .register_object("/Example", &info)
            .method_call(move |_, _, _, _, name, args, reply| {
                actions.borrow_mut().push((name.to_owned(), args));
                reply.return_value(None);
            })
            .property(move |_, _, _, _, name| match name {
                "Status" => if status.get() { "Passive" } else { "Active" }.to_variant(),
                "Title" => "Test item".to_variant(),
                "IconPixmap" => vec![(4i32, 4i32, vec![255u8; 64])].to_variant(),
                _ => glib::variant::ObjectPath::try_from("/Menu")
                    .unwrap()
                    .to_variant(),
            })
            .build()
            .unwrap();
        let actions = methods.clone();
        let info = gio::DBusNodeInfo::for_xml(MENU_XML)
            .unwrap()
            .lookup_interface(MENU)
            .unwrap();
        let menu_id = bus
            .register_object("/Menu", &info)
            .method_call(move |_, _, _, _, name, args, reply| match name {
                "AboutToShow" => reply.return_value(Some(&(false,).to_variant())),
                "GetLayout" => {
                    let leaf = (
                        7i32,
                        HashMap::from([("label", "_Open".to_variant())]),
                        Vec::<Variant>::new(),
                    )
                        .to_variant();
                    let result =
                        (1u32, (0i32, HashMap::<String, Variant>::new(), vec![leaf])).to_variant();
                    reply.return_value(Some(&result));
                }
                _ => {
                    actions.borrow_mut().push((name.to_owned(), args));
                    reply.return_value(None);
                }
            })
            .build()
            .unwrap();
        let cfg = Config::parse(&serde_json::Value::Null);
        let (screen, mut queue) = Screen::open(&cfg).unwrap();
        let app = App::new(cfg, screen, glib::MainLoop::new(None, false), None);
        app.borrow_mut()
            .tray
            .start(bus.clone(), Rc::downgrade(&app))
            .unwrap();
        let mut wait = |condition: &dyn Fn() -> bool| {
            let context = glib::MainContext::default();
            let deadline = Instant::now() + Duration::from_secs(4);
            while !condition() {
                assert!(Instant::now() < deadline, "private tray timed out");
                while context.pending() {
                    context.iteration(false);
                }
                let mut a = app.borrow_mut();
                let original = a.screen.pointer_at;
                queue.roundtrip(&mut a.screen).unwrap();
                a.screen.pointer_at = original;
                a.screen.events.clear();
                a.paint();
                std::thread::sleep(Duration::from_millis(12));
            }
        };
        wait(&|| app.borrow().tray.watch.as_ref().is_some_and(|w| w.primary));
        send(
            &bus,
            WATCHER,
            ROOT,
            WATCHER,
            "RegisterStatusNotifierItem",
            Some(("/Example",).to_variant()),
        );
        wait(&|| app.borrow().model.tray.len() == 1);
        let entry = app.borrow().model.tray[0].clone();
        assert_eq!(entry.tip, "Test item");
        assert_eq!(app.borrow().icons.len(), 1);
        let position = app.borrow().screen.point_for(entry.target);
        assert!(position.is_some());
        app.borrow_mut().motion(position);
        app.borrow_mut().click(LEFT, 0, 0);
        app.borrow_mut().click(0, -1, 0);
        app.borrow_mut().click(RIGHT, 0, 0);
        wait(&|| app.borrow().screen.popup() == Some(Kind::Menu));
        assert_eq!(app.borrow().tray.actions.len(), 1);
        app.borrow_mut().tray.activate(0);
        wait(&|| methods.borrow().len() == 3);
        let values = methods.borrow();
        assert_eq!(values[0].0, "Activate");
        assert_eq!(values[1].0, "Scroll");
        assert_eq!(
            values[1].1.get::<(i32, String)>(),
            Some((120, "vertical".into()))
        );
        assert_eq!(values[2].0, "Event");
        assert_eq!(values[2].1.child_value(0).get::<i32>(), Some(7));
        passive.set(true);
        bus.emit_signal(
            None,
            "/Example",
            ITEM,
            "NewStatus",
            Some(&("Passive",).to_variant()),
        )
        .unwrap();
        wait(&|| app.borrow().model.tray.is_empty());
        assert!(app.borrow().icons.is_empty());
        bus.unregister_object(icon_id).unwrap();
        bus.unregister_object(menu_id).unwrap();
    }
}
