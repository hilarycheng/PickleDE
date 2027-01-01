//! One searchable GTK list for application, placement, window and session actions.
use crate::{
    apps, control,
    menu::{Action, Choice, Screen},
    power::{Operation, Power},
    read_config,
};
use anyhow::Result;
use gtk::{gdk, gio, glib, prelude::*};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn colors(opts: &Value) -> [String; 4] {
    let catalog: Value = serde_json::from_str(include_str!("../../../session/themes.json"))
        .expect("packaged palettes");
    let name = opts["theme"].as_str().unwrap_or("Cinder");
    for value in [&catalog[name], &opts["custom_themes"][name]] {
        if let Ok(colors) = serde_json::from_value::<[String; 4]>(value.clone())
            && colors
                .iter()
                .all(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return colors;
        }
    }
    ["1c1a19", "f6f1e9", "e6b786", "39322e"].map(str::to_owned)
}

pub(super) fn apply_style() {
    let opts = read_config("desktop.json")
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let [base, text, accent, surface] = colors(&opts);
    let provider = gtk::CssProvider::new();
    provider.load_from_data(
        &include_str!("style.css")
            .replace("BASE", &base)
            .replace("INK", &text)
            .replace("ACCENT", &accent)
            .replace("SURFACE", &surface),
    );
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().unwrap(),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

fn score(choice: &Choice, query: &str, parts: &[&str], fuzzy: bool) -> Option<u8> {
    score_text(&choice.label, &choice.search, query, parts, fuzzy)
}

fn score_text(label: &str, search: &str, query: &str, parts: &[&str], fuzzy: bool) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let title = label.to_lowercase();
    if title == query {
        return Some(0);
    }
    if title.starts_with(query) {
        return Some(1);
    }
    if title.contains(query) {
        return Some(2);
    }
    if parts.iter().all(|word| search.contains(word)) {
        return Some(3);
    }
    if fuzzy && parts.len() == 1 {
        let mut available = title.chars();
        if query.chars().all(|c| available.any(|t| t == c)) {
            return Some(4);
        }
    }
    None
}

fn label(class: &str) -> gtk::Label {
    let w = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.)
        .build();
    w.add_css_class(class);
    w
}

fn factory(apps: bool, selection: gtk::SingleSelection) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let last_pointer = Rc::new(Cell::new(None));
    factory.connect_setup(move |_, obj| {
        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let image = gtk::Image::builder().pixel_size(27).build();
        image.set_size_request(27, 27);
        if apps {
            crate::app_icons::watch(item, &image);
        }
        line.append(&image);
        let words = gtk::Box::new(gtk::Orientation::Vertical, 1);
        words.set_hexpand(true);
        words.append(&label("match"));
        words.append(&label("muted"));
        line.append(&words);
        // GTK single-click mode selects rows during layout under a stationary cursor.
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak]
            item,
            #[weak]
            selection,
            #[strong]
            last_pointer,
            move |controller, _, _| {
                let Some(event) = controller.current_event() else {
                    return;
                };
                let pos = event.position();
                if event.event_type() != gdk::EventType::MotionNotify
                    || pos.is_none()
                    || last_pointer.replace(pos) == pos
                {
                    return;
                }
                if item.position() != gtk::INVALID_LIST_POSITION {
                    selection.set_selected(item.position());
                }
            }
        ));
        line.add_controller(motion);
        let click = gtk::GestureClick::new();
        click.set_button(1);
        click.connect_released(glib::clone!(
            #[weak]
            item,
            move |gesture, n, _, _| {
                if n == 1
                    && item.position() != gtk::INVALID_LIST_POSITION
                    && let Some(list) = gesture
                        .widget()
                        .and_then(|w| w.ancestor(gtk::ListView::static_type()))
                {
                    list.emit_by_name::<()>("activate", &[&item.position()]);
                }
            }
        ));
        line.add_controller(click);
        item.set_child(Some(&line));
    });
    factory.connect_bind(|_, obj| {
        let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
        let value = item.item().and_downcast::<glib::BoxedAnyObject>().unwrap();
        let choice = value.borrow::<Choice>();
        let line = item.child().unwrap();
        let words = line.last_child().unwrap();
        let image = line.first_child().and_downcast::<gtk::Image>().unwrap();
        if matches!(choice.action, Action::Desktop(_)) {
            image.clear();
        } else {
            image.set_from_gicon(&choice.icon);
        }
        words
            .first_child()
            .and_downcast::<gtk::Label>()
            .unwrap()
            .set_label(&choice.label);
        words
            .last_child()
            .and_downcast::<gtk::Label>()
            .unwrap()
            .set_label(&choice.detail);
    });
    factory
}

struct Picker {
    state: Value,
    session: bool,
    power: RefCell<Option<Rc<Power>>>,
    busy: Cell<bool>,
    confirmation: Option<gtk::Box>,
    page: RefCell<Screen>,
    history: RefCell<Vec<Screen>>,
    all: RefCell<Vec<glib::BoxedAnyObject>>,
    catalog: RefCell<Option<apps::Catalog>>,
    page_size: Cell<usize>,
    model: gio::ListStore,
    selection: gtk::SingleSelection,
    input: glib::WeakRef<gtk::Entry>,
    list: glib::WeakRef<gtk::ListView>,
    window: glib::WeakRef<gtk::ApplicationWindow>,
    back: glib::WeakRef<gtk::Button>,
    title: gtk::Label,
    hint: gtk::Label,
    count: gtk::Label,
    message: gtk::Label,
}

impl Picker {
    fn entries(&self, next: &Screen) -> Result<Vec<glib::BoxedAnyObject>> {
        let service = self.power.borrow();
        let available = service.as_ref().map_or(&[][..], |p| p.available.as_slice());
        Ok(next
            .choices(&self.state, self.session, available)?
            .into_iter()
            .map(glib::BoxedAnyObject::new)
            .collect())
    }

    // Keep Lock, sharing and logout available while logind answers.
    fn discover_power(self: &Rc<Self>) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            let result = glib::future_with_timeout(
                std::time::Duration::from_secs(2),
                Power::discover(&view.state),
            )
            .await;
            let Some(input) = view.input.upgrade() else {
                return;
            };
            if let Ok(Ok(service)) = result {
                view.power.replace(Some(Rc::new(service)));
            }
            let page = view.page.borrow().clone();
            if !matches!(page, Screen::Power | Screen::ConfirmPower(_)) {
                return;
            }
            let Ok(entries) = view.entries(&page) else {
                return;
            };
            let unavailable = matches!(page, Screen::ConfirmPower(_)) && entries.len() < 2;
            let selected = view.selection.selected();
            view.all.replace(entries);
            view.filter(&input.text());
            view.select(selected);
            if unavailable
                || view
                    .power
                    .borrow()
                    .as_ref()
                    .is_none_or(|p| p.available.is_empty())
            {
                view.message("System power controls are unavailable.", true);
            }
        });
    }

    fn execute_power(self: &Rc<Self>, op: Operation) {
        if !self.session || *self.page.borrow() != Screen::ConfirmPower(op) || self.busy.get() {
            return;
        }
        let Some(service) = self.power.borrow().clone() else {
            return;
        };
        let Some(window) = self.window.upgrade() else {
            return;
        };
        self.busy.set(true);
        let hold = window.application().map(|app| app.hold());
        // Leave room for the authorization agent. Losing focus must not stop
        // the request when the agent or the screen locker becomes active.
        window.set_visible(false);
        let view = self.clone();
        glib::spawn_future_local(async move {
            let _hold = hold;
            let result = service.execute(op).await;
            view.busy.set(false);
            match result {
                Ok(()) => window.close(),
                Err(e) => {
                    view.select(0);
                    view.message(&format!("{e:#}"), true);
                    window.present();
                }
            }
        });
    }

    fn page(&self, next: Screen, push: bool) -> Result<()> {
        let entries = if next == Screen::Apps {
            self.catalog.replace(Some(apps::Catalog::load()));
            Vec::new()
        } else {
            self.entries(&next)?
        };
        let old = self.page.replace(next.clone());
        if push {
            self.history.borrow_mut().push(old);
        }
        self.all.replace(entries);
        self.title.set_label(next.title());
        let Some(input) = self.input.upgrade() else {
            return Ok(());
        };
        self.back
            .upgrade()
            .unwrap()
            .set_visible(!self.history.borrow().is_empty());
        input.set_max_length(if next == Screen::Search { 8192 } else { 256 });
        let confirm = next.confirmation();
        input.set_editable(confirm.is_none());
        input.set_visible(confirm.is_none());
        if let Some(card) = &self.confirmation {
            card.set_visible(confirm.is_some());
            let list = self.list.upgrade().unwrap();
            if let Some((icon, detail)) = confirm {
                list.remove_css_class("session");
                list.add_css_class("confirmation");
                self.title.set_label("Session");
                while let Some(child) = card.first_child() {
                    card.remove(&child);
                }
                let image = gtk::Image::from_icon_name(icon);
                image.set_pixel_size(52);
                image.add_css_class("accent");
                let title = gtk::Label::new(Some(next.title()));
                title.add_css_class("question");
                let summary = gtk::Label::new(Some(detail));
                summary.set_wrap(true);
                summary.set_justify(gtk::Justification::Center);
                card.append(&image);
                card.append(&title);
                card.append(&summary);
            } else {
                list.remove_css_class("confirmation");
                list.add_css_class("session");
            }
        }
        input.set_placeholder_text(Some(match next {
            Screen::Search => "Type text and press Enter",
            Screen::Apps => "Search names or keywords",
            Screen::Clipboard => "Filter previews or press Ctrl+F",
            Screen::Windows => "Search windows or workspaces",
            _ => "Filter choices",
        }));
        self.hint.set_label(if next == Screen::Search {
            "Enter to search   ·   Esc to close"
        } else if confirm.is_some() {
            "↑ ↓  Move     Enter  Choose     Esc  Cancel"
        } else {
            "↑ ↓  Move     Enter  Choose     Esc  Close"
        });
        if input.text().is_empty() {
            self.filter("");
        } else {
            input.set_text("");
        }
        if confirm.is_some() {
            self.list.upgrade().unwrap().grab_focus();
        } else {
            input.grab_focus();
        }
        Ok(())
    }

    fn message(&self, msg: &str, error: bool) {
        if error {
            self.message.add_css_class("danger");
        } else {
            self.message.remove_css_class("danger");
        }
        self.message.set_label(msg);
        self.message.set_visible(!msg.is_empty());
    }
    fn report(&self, result: Result<()>) {
        if let Err(error) = result {
            self.message(&format!("{error:#}"), true);
        }
    }

    fn filter(&self, text: &str) {
        let page = self.page.borrow();
        let apps =
            matches!(&*page, Screen::Apps) || matches!(&*page,Screen::Place(opts) if opts.len()==4);
        let query = text.trim().to_lowercase();
        let parts = query.split_whitespace().collect::<Vec<_>>();
        if *page == Screen::Apps {
            let mut active = self.catalog.borrow_mut();
            let Some(catalog) = active.as_mut() else {
                return;
            };
            catalog.filter(&query, |name, search, q| {
                score_text(name, search, q, &parts, true)
            });
            let total = catalog.len();
            drop(active);
            self.show_apps(0, self.page_size.get());
            self.count.set_label(&if total == 1 {
                "1 result".to_owned()
            } else {
                format!("{total} results")
            });
            self.message(
                if total == 0 {
                    "No matches. Try a shorter search."
                } else {
                    ""
                },
                false,
            );
            if total > 0 {
                self.select(0);
            }
            return;
        }
        let mut matches = self
            .all
            .borrow()
            .iter()
            .filter_map(|row| {
                Some((
                    score(&row.borrow::<Choice>(), &query, &parts, apps)?,
                    row.clone(),
                ))
            })
            .collect::<Vec<_>>();
        if !query.is_empty() {
            matches.sort_by_key(|m| m.0);
        }
        let entries = matches.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
        self.model.splice(0, self.model.n_items(), &entries);
        self.count.set_label(&if entries.len() == 1 {
            "1 result".to_owned()
        } else {
            format!("{} results", entries.len())
        });
        self.count
            .set_visible(*page != Screen::Search && page.confirmation().is_none());
        if entries.is_empty() {
            self.message(
                match *page {
                    Screen::Search => "Search the full text of saved clipboard items.",
                    Screen::Clipboard if text.is_empty() => "Clipboard history is empty.",
                    Screen::Windows if text.is_empty() => "No open windows.",
                    Screen::Matches(_) if text.is_empty() => "No matches. Go back to search again.",
                    _ => "No matches. Try a shorter search.",
                },
                false,
            );
        } else {
            self.message("", false);
            self.select(0);
        }
    }

    fn show_apps(&self, start: usize, count: usize) {
        let rows = {
            let active = self.catalog.borrow();
            let Some(catalog) = active.as_ref() else {
                return;
            };
            catalog
                .rows(start, count)
                .map(|[id, label, detail, _]| {
                    glib::BoxedAnyObject::new(Choice {
                        label: label.clone(),
                        detail: detail.clone(),
                        icon: crate::menu::symbol("application-x-executable-symbolic"),
                        action: Action::Desktop(id.clone()),
                        search: String::new(),
                    })
                })
                .collect::<Vec<_>>()
        };
        if start == 0 || !rows.is_empty() {
            self.model.splice(
                start as u32,
                if start == 0 { self.model.n_items() } else { 0 },
                &rows,
            );
        }
    }

    fn more(&self) {
        self.show_apps(self.model.n_items() as usize, self.page_size.get());
    }

    fn select(&self, n: u32) {
        if n >= self.model.n_items() {
            return;
        }
        self.selection.set_selected(n);
        if let Some(list) = self.list.upgrade() {
            let _ = gtk::prelude::WidgetExt::activate_action(
                &list,
                "list.scroll-to-item",
                Some(&n.to_variant()),
            );
        }
    }
    fn step(&self, delta: i64) {
        let loaded = self.model.n_items() as usize;
        let total = self
            .catalog
            .borrow()
            .as_ref()
            .map_or(loaded, apps::Catalog::len) as i64;
        if total > 0 {
            let next = (self.selection.selected() as i64 + delta).rem_euclid(total) as usize;
            if next >= loaded {
                self.show_apps(loaded, (next + 1 - loaded).max(self.page_size.get()));
            }
            self.select(next as u32);
        }
    }
    fn previous(&self) {
        let prior = self.history.borrow_mut().pop();
        if let Some(page) = prior {
            self.report(self.page(page, false));
        }
    }

    fn choose(self: &Rc<Self>, index: u32) -> Result<()> {
        if self.busy.get() {
            return Ok(());
        }
        if *self.page.borrow() == Screen::Search {
            let Some(input) = self.input.upgrade() else {
                return Ok(());
            };
            let query = input.text().trim().to_owned();
            if !query.is_empty() {
                self.page(Screen::Matches(query), true)?;
            }
            return Ok(());
        }
        let Some(row) = self
            .model
            .item(index)
            .and_downcast::<glib::BoxedAnyObject>()
        else {
            return Ok(());
        };
        let action = row.borrow::<Choice>().action.clone();
        match action {
            Action::Open(page) => return self.page(page, true),
            Action::Back if !self.history.borrow().is_empty() => {
                self.previous();
                return Ok(());
            }
            Action::Back => (),
            Action::Power(op) => {
                self.execute_power(op);
                return Ok(());
            }
            Action::Command(args) => {
                control(&args)?;
            }
            Action::Desktop(id) => apps::launch_id(&id)?,
            Action::Run(app) => {
                let page = self.page.borrow();
                let opts = if let Screen::Place(args) = &*page {
                    Some(args.as_slice())
                } else {
                    None
                };
                apps::launch(&app, opts)?;
            }
        }
        if let Some(win) = self.window.upgrade() {
            win.close();
        }
        Ok(())
    }
}

fn icon(name: &str, tips: &str) -> gtk::Button {
    let button = gtk::Button::from_icon_name(name);
    button.set_tooltip_text(Some(tips));
    button.update_property(&[gtk::accessible::Property::Label(tips)]);
    button
}

pub fn show(app: &gtk::Application, state: Value, initial: Screen, session: bool) {
    let power = session && matches!(initial, Screen::Power | Screen::ConfirmPower(_));
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("PickleDE Launcher")
        .default_width(600)
        .default_height(if power { 470 } else { 500 })
        .decorated(false)
        .build();
    window.add_css_class("launcher");
    apply_style();
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    window.set_child(Some(&root));
    let head = gtk::Box::new(gtk::Orientation::Vertical, 10);
    head.add_css_class("head");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let back = icon("go-previous-symbolic", "Back");
    let title = label("heading");
    title.set_hexpand(true);
    let close = icon("window-close-symbolic", "Close");
    line.append(&back);
    line.append(&title);
    line.append(&close);
    head.append(&line);
    let input = gtk::Entry::builder()
        .primary_icon_name("system-search-symbolic")
        .hexpand(true)
        .max_length(8192)
        .input_hints(gtk::InputHints::NO_SPELLCHECK | gtk::InputHints::PRIVATE)
        .build();
    input.set_widget_name("launcher-search");
    head.append(&input);
    let confirmation = power.then(|| {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 9);
        card.add_css_class("review");
        head.append(&card);
        card
    });
    let message = gtk::Label::builder()
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    message.add_css_class("muted");
    head.append(&message);
    root.append(&head);
    let model = gio::ListStore::new::<glib::BoxedAnyObject>();
    let selection = gtk::SingleSelection::new(Some(model.clone()));
    let list = gtk::ListView::new(
        Some(selection.clone()),
        Some(factory(initial == Screen::Apps, selection.clone())),
    );
    list.set_widget_name("launcher-list");
    list.set_single_click_activate(false);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    root.append(&scroll);
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("footer");
    let hint = label("muted");
    hint.set_hexpand(true);
    let count = label("muted");
    footer.append(&hint);
    footer.append(&count);
    root.append(&footer);

    let view = Rc::new(Picker {
        window: window.downgrade(),
        back: back.downgrade(),
        title,
        count,
        hint,
        message,
        model,
        selection,
        input: input.downgrade(),
        list: list.downgrade(),
        page: RefCell::new(initial.clone()),
        history: RefCell::default(),
        all: RefCell::default(),
        catalog: RefCell::default(),
        // The default 500px picker fits six 53px rows and part of the seventh.
        page_size: Cell::new(7),
        state,
        session,
        power: RefCell::default(),
        busy: Cell::new(false),
        confirmation,
    });
    if initial == Screen::Apps {
        let adjustment = scroll.vadjustment();
        adjustment.connect_value_changed(glib::clone!(
            #[weak]
            view,
            move |adj| {
                if adj.value() > 0. && adj.value() + adj.page_size() >= adj.upper() - 1. {
                    view.more();
                }
            }
        ));
        adjustment.connect_changed(glib::clone!(
            #[weak]
            view,
            #[weak]
            list,
            move |_| {
                // During allocation GTK can report the previous, provisional row height.
                glib::idle_add_local_once(glib::clone!(
                    #[weak]
                    view,
                    #[weak]
                    list,
                    move || {
                        let Some(row) = list.first_child() else {
                            return;
                        };
                        let Some(adj) = list.vadjustment() else {
                            return;
                        };
                        let h = row.allocated_height();
                        if h <= 0 || adj.page_size() <= 0. {
                            return;
                        }
                        let page = (adj.page_size() / h as f64).ceil() as usize;
                        view.page_size.set(page.max(1));
                        let loaded = view.model.n_items() as usize;
                        if loaded < page {
                            view.show_apps(loaded, page - loaded);
                        }
                    }
                ));
            }
        ));
    }
    close.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| window.close()
    ));
    back.connect_clicked(glib::clone!(
        #[strong]
        view,
        move |_| view.previous()
    ));
    input.connect_changed(glib::clone!(
        #[strong]
        view,
        move |input| view.filter(&input.text())
    ));
    input.connect_activate(glib::clone!(
        #[strong]
        view,
        move |_| view.report(view.choose(view.selection.selected()))
    ));
    list.connect_activate(glib::clone!(
        #[strong]
        view,
        move |_, index| view.report(view.choose(index))
    ));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let preedit = Rc::new(Cell::new(false));
    if let Some(text) = input.delegate().and_downcast::<gtk::Text>() {
        text.connect_preedit_changed(glib::clone!(
            #[strong]
            preedit,
            move |_, value| preedit.set(!value.is_empty())
        ));
    }
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        window,
        #[weak]
        input,
        #[strong]
        view,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, mods| {
            if preedit.get() {
                return glib::Propagation::Proceed;
            }
            match key {
                gdk::Key::Escape => window.close(),
                gdk::Key::Return | gdk::Key::KP_Enter
                    if view.page.borrow().confirmation().is_some() =>
                {
                    view.report(view.choose(view.selection.selected()))
                }
                gdk::Key::Down | gdk::Key::KP_Down | gdk::Key::Tab => view.step(1),
                gdk::Key::Up | gdk::Key::KP_Up | gdk::Key::ISO_Left_Tab => view.step(-1),
                gdk::Key::Page_Down => view.step(7),
                gdk::Key::Page_Up => view.step(-7),
                gdk::Key::Left if mods.contains(gdk::ModifierType::ALT_MASK) => view.previous(),
                gdk::Key::BackSpace
                    if input.text().is_empty() && !view.history.borrow().is_empty() =>
                {
                    view.previous()
                }
                gdk::Key::f
                    if mods.contains(gdk::ModifierType::CONTROL_MASK)
                        && *view.page.borrow() == Screen::Clipboard =>
                {
                    let text = input.text();
                    view.report(view.page(Screen::Search, true));
                    input.set_text(&text);
                    input.set_position(-1);
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }
    ));
    window.add_controller(keys);
    let active = Cell::new(false);
    let observer = Rc::downgrade(&view);
    window.connect_is_active_notify(move |win| {
        if win.is_active() {
            active.set(true);
        } else if active.get() && !observer.upgrade().is_some_and(|v| v.busy.get()) {
            win.close();
        }
    });
    view.report(view.page(initial, false));
    if power {
        if view.page.borrow().confirmation().is_some() {
            view.message("Checking power options…", false);
        }
        view.discover_power();
    }
    window.present();
    if view.page.borrow().confirmation().is_none() {
        input.grab_focus();
    } else {
        list.grab_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette_accepts_only_hex_rgb() {
        let mut config = serde_json::json!({"theme":"local","custom_themes":{"local":["ff5500","000000","113355","0000cc"]}});
        assert_eq!(colors(&config)[0], "ff5500");
        config["custom_themes"]["local"][0] = "// bad".into();
        assert_eq!(colors(&config), colors(&Value::Null));
    }
    #[test]
    fn fuzzy_only_for_app_names() {
        let item = Choice {
            label: "Text Editor".into(),
            search: "text editor plain text".into(),
            icon: crate::menu::symbol("text-x-generic"),
            detail: String::new(),
            action: Action::Back,
        };
        assert_eq!(score(&item, "editor", &["editor"], true), Some(2));
        assert_eq!(
            score(&item, "plain text", &["plain", "text"], true),
            Some(3)
        );
        assert_eq!(score(&item, "txted", &["txted"], true), Some(4));
        assert_eq!(score(&item, "txted", &["txted"], false), None);
    }
}
