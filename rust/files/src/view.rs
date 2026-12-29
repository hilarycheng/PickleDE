//! Recycled file rows and tiles share the same multi-selection.
use super::*;
use gtk::pango::EllipsizeMode;

fn column(text: &str, width: i32, align: f32) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_ellipsize(EllipsizeMode::End);
    label.set_xalign(align);
    if width == 0 {
        label.set_hexpand(true);
    } else {
        label.set_size_request(width, -1);
    }
    label
}

fn make_item(pane: &Pane, object: &glib::Object, icons: bool) {
    let item = object.downcast_ref::<gtk::ListItem>().unwrap();
    let row = gtk::Box::new(
        if icons {
            gtk::Orientation::Vertical
        } else {
            gtk::Orientation::Horizontal
        },
        if icons { 5 } else { 10 },
    );
    row.add_css_class(if icons { "tile" } else { "file" });
    let image = gtk::Image::new();
    row.append(&image);
    let name = column("", 0, if icons { 0.5 } else { 0. });
    if icons {
        name.set_max_width_chars(20);
        name.set_wrap(true);
        name.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        name.set_lines(2);
        name.set_justify(gtk::Justification::Center);
    }
    if !icons {
        name.set_ellipsize(EllipsizeMode::Middle);
    }
    name.set_has_tooltip(true);
    name.connect_query_tooltip(|name, _, _, _, tooltip| {
        if !name.layout().is_ellipsized() {
            return false;
        }
        tooltip.set_text(Some(&name.text()));
        true
    });
    row.append(&name);
    if !icons {
        let mut header = pane.columns.first_child().unwrap();
        for (width, align) in [(96, 1.), (100, 0.), (166, 0.)] {
            header = header.next_sibling().unwrap();
            let label = column("", width, align);
            label.add_css_class("minor");
            header
                .bind_property("visible", &label, "visible")
                .sync_create()
                .build();
            row.append(&label);
        }
    }
    item.set_child(Some(&row));
}

impl Pane {
    fn factory(self: &Rc<Self>, icons: bool) -> gtk::SignalListItemFactory {
        let factory = gtk::SignalListItemFactory::new();
        let weak = Rc::downgrade(self);
        factory.connect_setup(move |_, o| {
            if let Some(pane) = weak.upgrade() {
                make_item(&pane, o, icons);
                pane.attach_drag(o.downcast_ref::<gtk::ListItem>().unwrap());
            }
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, object| {
            let Some(pane) = weak.upgrade() else { return };
            let item = object.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(entry) = pane.entry(item.position()) else {
                return;
            };
            let row = item.child().unwrap();
            row.set_widget_name(&format!("entry-{}", item.position()));
            let icon = row.first_child().and_downcast::<gtk::Image>().unwrap();
            let label = icon.next_sibling().and_downcast::<gtk::Label>().unwrap();
            icon.set_icon_name(Some(entry.icon()));
            let size = if icons { pane.view.get().size } else { 22 };
            icon.set_pixel_size(size);
            pane.thumbnail(&icon, &entry, size);
            label.set_text(&entry.name);
            if icons {
                row.set_size_request(size.max(124), -1);
            } else {
                let mut column = label;
                for text in [entry.size(), entry.kind().to_owned(), entry.date()] {
                    column = column.next_sibling().and_downcast::<gtk::Label>().unwrap();
                    column.set_text(&text);
                }
            }
        });
        let weak = Rc::downgrade(self);
        factory.connect_unbind(move |_, object| {
            let Some(pane) = weak.upgrade() else { return };
            let item = object.downcast_ref::<gtk::ListItem>().unwrap();
            let icon = item
                .child()
                .unwrap()
                .first_child()
                .and_downcast::<gtk::Image>()
                .unwrap();
            pane.thumbs.unbind(&icon);
            icon.clear();
        });
        factory
    }

    pub fn rebuild(self: &Rc<Self>) {
        let view = self.view.get();
        self.columns.set_visible(!view.icons);
        self.columns();
        let factory = self.factory(view.icons);
        let weak = Rc::downgrade(self);
        let widget: gtk::Widget = if view.icons {
            let grid = gtk::GridView::new(Some(self.selection.clone()), Some(factory));
            grid.set_min_columns(1);
            grid.set_max_columns(16);
            grid.connect_activate(move |_, i| {
                if let Some(pane) = weak.upgrade() {
                    pane.open(i)
                }
            });
            grid.upcast()
        } else {
            let list = gtk::ListView::new(Some(self.selection.clone()), Some(factory));
            list.connect_activate(move |_, i| {
                if let Some(pane) = weak.upgrade() {
                    pane.open(i)
                }
            });
            list.upcast()
        };
        widget.add_css_class("listing");
        self.attach_drop(&widget, None);
        self.scroll.set_child(Some(&widget));
    }

    fn columns(self: &Rc<Self>) {
        while let Some(c) = self.columns.first_child() {
            self.columns.remove(&c);
        }
        let view = self.view.get();
        for (text, sort, width, minimum) in [
            ("Name", Sort::Name, 0, 0),
            ("Size", Sort::Size, 96, 400),
            ("Type", Sort::Type, 100, 710),
            ("Modified", Sort::Modified, 166, 570),
        ] {
            let title = if sort == view.sort {
                format!("{}  {}", text, if view.reverse { "↓" } else { "↑" })
            } else {
                text.to_owned()
            };
            let button = gtk::Button::new();
            button.set_child(Some(&column(
                &title,
                0,
                if sort == Sort::Size { 1. } else { 0. },
            )));
            button.set_hexpand(width == 0);
            if width != 0 {
                button.set_size_request(width, -1);
                pane::show_above(&self.available, &button, minimum);
            }
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.perform(Action::Order(sort));
                }
            });
            self.columns.append(&button);
        }
    }

    pub fn selected(&self) -> Vec<Rc<Entry>> {
        let chosen = self.selection.selection();
        let rows = self.items.borrow();
        (0..chosen.size() as u32)
            .filter_map(|i| rows.get(chosen.nth(i) as usize).cloned())
            .collect()
    }

    pub fn select(&self, index: u32) {
        if index >= self.model.n_items() {
            return;
        }
        self.selection.select_item(index, true);
        if let Some(w) = self.scroll.child() {
            let _ = gtk::prelude::WidgetExt::activate_action(
                &w,
                "list.scroll-to-item",
                Some(&index.to_variant()),
            );
        }
    }

    pub fn entry(&self, index: u32) -> Option<Rc<Entry>> {
        self.items.borrow().get(index as usize).cloned()
    }
    pub fn focus(&self) {
        let Some(view) = self.scroll.child() else {
            return;
        };
        let selected = self.selection.selection();
        if selected.size() == 1 {
            // Restore GTK's keyboard position and Shift range anchor after replacing the model.
            let index = selected.minimum();
            let mut child = view.first_child();
            while let Some(item) = child {
                if item.state_flags().contains(gtk::StateFlags::SELECTED) && item.grab_focus() {
                    let _ = gtk::prelude::WidgetExt::activate_action(
                        &view,
                        "list.select-item",
                        Some(&(index, false, false).to_variant()),
                    );
                    return;
                }
                child = item.next_sibling();
            }
        }
        view.grab_focus();
    }

    pub fn set_view(self: &Rc<Self>, view: View) {
        if self.view.get() == view {
            return;
        }
        self.view.set(view);
        self.rebuild();
        self.populate(None, false);
        self.focus();
        if let Some(owner) = self.owner.upgrade() {
            owner.released_listing(self.items.borrow().len());
            match Preferences::save(&owner.file, &self.folder.borrow(), view) {
                Ok(views) => {
                    owner.prefs.replace(views);
                }
                Err(e) => self.message(&format!("View changed here only. {e}")),
            }
        }
    }

    pub fn zoom(self: &Rc<Self>, larger: bool) {
        let mut view = self.view.get();
        view.icons = true;
        view.size = (view.size + if larger { 16 } else { -16 }).clamp(32, 144);
        self.set_view(view);
    }

    pub fn populate(&self, preferred: Option<&gio::File>, monitor: bool) {
        let mut chosen = std::collections::HashSet::new();
        if let Some(f) = preferred {
            chosen.insert(f.uri());
        } else {
            for entry in self.selected() {
                chosen.insert(entry.file.uri());
            }
        }
        self.filter_changed.set(false);
        let rows = catalog::displayed(&self.rows.borrow(), self.view.get(), &self.search.text());
        let mut positions = Vec::new();
        if !chosen.is_empty() {
            for (i, row) in rows.iter().enumerate() {
                if chosen.contains(&row.file.uri()) {
                    positions.push(i as u32);
                }
            }
        }
        // Preserve GTK's scroll anchor and bound thumbnails outside the changed range.
        let previous = self.items.replace(rows.clone());
        let (start, tail) = if monitor {
            let start = previous
                .iter()
                .zip(&rows)
                .take_while(|(a, b)| a.unchanged(b))
                .count();
            let tail = previous[start..]
                .iter()
                .rev()
                .zip(rows[start..].iter().rev())
                .take_while(|(a, b)| a.unchanged(b))
                .count();
            (start, tail)
        } else {
            (0, 0)
        };
        let remove = previous.len() - start - tail;
        drop(previous);
        // Replacing a focused row clears GTK's keyboard cursor. Only restore it if
        // it was in view, so scrolling away or typing in an entry takes priority.
        let refocus = monitor
            && positions.len() == 1
            && (start..rows.len() - tail).contains(&(positions[0] as usize))
            && self
                .scroll
                .child()
                .and_then(|w| w.focus_child())
                .and_then(|w| w.compute_bounds(&self.scroll))
                .is_some_and(|b| b.y() >= 0. && b.y() + b.height() <= self.scroll.height() as f32);
        let names = rows[start..rows.len() - tail]
            .iter()
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>();
        if remove != 0 || !names.is_empty() {
            self.model.splice(start as u32, remove as u32, &names);
        }
        if let Some(first) = positions.first() {
            if monitor {
                self.selection.select_item(*first, true);
                if refocus {
                    self.focus();
                }
            } else {
                self.select(*first);
            }
            if positions.len() > 1 {
                let set = gtk::Bitset::new_empty();
                for index in positions {
                    set.add(index);
                }
                self.selection.set_selection(&set, &set);
            }
        }
        self.summary();
    }

    pub fn summary(&self) {
        let count = self.model.n_items();
        let selected = self.selection.selection().size();
        let mut status = format!("{count} item{}", if count == 1 { "" } else { "s" });
        if selected > 0 {
            status.push_str(&format!("   ·   {selected} selected"));
        }
        if !self.search.text().is_empty() {
            status.push_str("   ·   Filtered");
        }
        let view = self.view.get();
        if view.sort != Sort::Name || view.reverse {
            status.push_str(&format!(
                "   ·   {:?} {}",
                view.sort,
                if view.reverse { "↓" } else { "↑" }
            ));
        }
        if view.hidden {
            status.push_str("   ·   Showing hidden files");
        }
        self.message(&status);
    }
}
