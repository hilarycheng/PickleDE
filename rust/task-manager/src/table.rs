//! Each row holds a single index. GTK shares eight renderers across all processes.
use crate::{
    charts::amount,
    palette::Palette,
    samples::{System, Task, Tasks},
};
use gtk::{glib, pango, prelude::*};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    collections::HashMap,
    fs,
    rc::Rc,
};

const HEADINGS: [&str; 8] = [
    "Name", "PID", "User", "State", "CPU", "Memory", "Read/s", "Write/s",
];
const WIDTHS: [i32; 8] = [165, 80, 108, 108, 90, 114, 108, 108];

pub struct Table {
    view: gtk::TreeView,
    store: gtk::ListStore,
    pub search: gtk::SearchEntry,
    mine: gtk::CheckButton,
    pub end: gtk::Button,
    count: gtk::Label,
    pub status: gtk::Label,
    tasks: RefCell<Tasks>,
    users: HashMap<u32, String>,
    rows: RefCell<Vec<i32>>,
    selected: Cell<Option<(i32, u64)>>,
    sort: Cell<(usize, bool)>,
    updating: Cell<bool>,
    total: Cell<u64>,
    accent: Cell<gtk::gdk::RGBA>,
}

impl Table {
    pub fn new(page: &gtk::Box, theme: Palette) -> Rc<Self> {
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search name, PID or user")
            .hexpand(true)
            .tooltip_text("Search processes  ·  Ctrl+F")
            .build();
        search.connect_changed(|input| {
            if input.text().chars().count() > 128 {
                input.delete_text(128, -1);
            }
        });
        let mine = gtk::CheckButton::with_label("My processes");
        let end = gtk::Button::with_label("End task");
        end.add_css_class("danger");
        end.set_sensitive(false);
        let preview = std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some();
        end.set_tooltip_text(Some(if preview {
            "Preview is read only"
        } else {
            "Request termination of a process you own"
        }));
        let filters = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        filters.append(&search);
        filters.append(&mine);
        filters.append(&end);
        page.append(&filters);

        let store = gtk::ListStore::new(&[u32::static_type()]);
        let view = gtk::TreeView::with_model(&store);
        view.set_enable_search(false);
        view.set_fixed_height_mode(true);
        let scroll = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .hexpand(true)
            .build();
        page.append(&scroll);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 14);
        footer.add_css_class("caption");
        let count = gtk::Label::new(None);
        let status = gtk::Label::builder()
            .hexpand(true)
            .xalign(0.)
            .ellipsize(pango::EllipsizeMode::End)
            .build();
        footer.append(&count);
        footer.append(&status);
        footer.append(&gtk::Label::new(Some(if preview {
            "Preview   ·   Read only"
        } else {
            "Memory shows RSS"
        })));
        page.append(&footer);

        let users = fs::read_to_string("/etc/passwd")
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let mut fields = line.split(':');
                let user = fields.next()?;
                Some((fields.nth(1)?.parse().ok()?, user.to_owned()))
            })
            .collect();
        let this = Rc::new(Self {
            view,
            store,
            search,
            mine,
            end,
            count,
            status,
            users,
            tasks: RefCell::default(),
            rows: RefCell::default(),
            selected: Cell::new(None),
            sort: Cell::new((5, true)),
            updating: Cell::new(false),
            total: Cell::new(1),
            accent: Cell::new(theme.accent),
        });
        this.columns();
        this.search.connect_search_changed(glib::clone!(
            #[weak]
            this,
            move |_| this.populate()
        ));
        this.mine.connect_toggled(glib::clone!(
            #[weak]
            this,
            move |_| this.populate()
        ));
        this.view.selection().connect_changed(glib::clone!(
            #[weak]
            this,
            move |selection| {
                if this.updating.get() {
                    return;
                }
                let key = selection.selected().and_then(|(model, iter)| {
                    let row = model.get::<u32>(&iter, 0) as usize;
                    let pid = *this.rows.borrow().get(row)?;
                    let start = this.tasks.borrow().rows.get(&pid)?.start;
                    Some((pid, start))
                });
                this.selected.set(key);
                this.selection_status();
            }
        ));
        this
    }

    fn columns(self: &Rc<Self>) {
        for (k, title) in HEADINGS.iter().enumerate() {
            let numeric = k == 1 || k >= 4;
            let align = if numeric { 1. } else { 0. };
            let column = gtk::TreeViewColumn::builder()
                .title(*title)
                .sizing(gtk::TreeViewColumnSizing::Fixed)
                .fixed_width(WIDTHS[k])
                .min_width(62)
                .expand(k == 0)
                .resizable(true)
                .clickable(true)
                .alignment(align)
                .build();
            let cell = gtk::CellRendererText::builder()
                .height(32)
                .xpad(10)
                .ellipsize(pango::EllipsizeMode::End)
                .xalign(align)
                .weight(if k == 0 { 500 } else { 400 })
                .build();
            gtk::TreeViewColumn::pack_start(&column, &cell, true);
            let weak = Rc::downgrade(self);
            column.set_cell_data_func(&cell, move |_, cell, model, iter| {
                let Some(table) = weak.upgrade() else { return };
                let row = model.get::<u32>(iter, 0) as usize;
                let Some(&pid) = table.rows.borrow().get(row) else {
                    return;
                };
                let tasks = table.tasks.borrow();
                let Some(task) = tasks.rows.get(&pid) else {
                    return;
                };
                let label = table.field(task, k);
                cell.set_property("text", label.as_ref());
                if k == 4 || k == 5 {
                    let fraction = if k == 4 {
                        task.cpu.max(0.) / 100.
                    } else {
                        task.rss as f64 / table.total.get() as f64
                    };
                    let mut color = table.accent.get();
                    color.set_alpha(0.035 + (fraction.sqrt() as f32 * 0.65).min(0.31));
                    cell.set_cell_background_rgba(Some(&color));
                }
            });
            column.set_sort_indicator(k == 5);
            column.set_sort_order(gtk::SortType::Descending);
            let weak = Rc::downgrade(self);
            column.connect_clicked(move |column| {
                let Some(table) = weak.upgrade() else { return };
                let (old, reverse) = table.sort.get();
                if let Some(previous) = table.view.column(old as i32) {
                    previous.set_sort_indicator(false);
                }
                let descending = if old == k { !reverse } else { k >= 4 };
                table.sort.set((k, descending));
                column.set_sort_indicator(true);
                column.set_sort_order(if descending {
                    gtk::SortType::Descending
                } else {
                    gtk::SortType::Ascending
                });
                table.populate();
            });
            self.view.append_column(&column);
        }
    }

    fn field<'a>(&'a self, task: &'a Task, k: usize) -> Cow<'a, str> {
        match k {
            0 => task.display_name().into(),
            1 => task.pid.to_string().into(),
            2 => self
                .users
                .get(&task.uid)
                .map(|name| name.as_str().into())
                .unwrap_or_else(|| task.uid.to_string().into()),
            3 => task.state_name().into(),
            4 if task.cpu < 0. => "—".into(),
            4 => format!("{:.1}%", task.cpu).into(),
            5 => amount(task.rss as f64).into(),
            _ => amount(task.rates[k - 6]).into(),
        }
    }

    pub fn selected(&self) -> Option<Task> {
        let (pid, start) = self.selected.get()?;
        self.tasks
            .borrow()
            .rows
            .get(&pid)
            .filter(|task| task.start == start)
            .cloned()
    }

    fn selection_status(&self) {
        let Some(task) = self.selected() else {
            self.end.set_sensitive(false);
            self.status.set_text("");
            return;
        };
        let can_end = task.can_end();
        self.end.set_sensitive(can_end);
        self.status.set_text(&format!(
            "{}   ·   PID {}   ·   Parent {}{}",
            task.display_name(),
            task.pid,
            task.parent,
            if can_end { "" } else { "   ·   Read only" }
        ));
    }

    fn populate(&self) {
        self.updating.set(true);
        let (column, desc) = self.sort.get();
        let mine = self.mine.is_active();
        let uid = rustix::process::getuid().as_raw();
        let query = self.search.text().to_lowercase();
        let old = self.rows.borrow().len();
        let selected = self.selected();
        let total = self.tasks.borrow().rows.len();
        let n = {
            let tasks = self.tasks.borrow();
            let mut rows = self.rows.borrow_mut();
            rows.clear();
            for task in tasks.rows.values() {
                if mine && task.uid != uid {
                    continue;
                }
                if !query.is_empty()
                    && !(0..=2).any(|k| self.field(task, k).to_lowercase().contains(&query))
                {
                    continue;
                }
                rows.push(task.pid);
            }
            rows.sort_unstable_by(|a, b| {
                let a = &tasks.rows[a];
                let b = &tasks.rows[b];
                let order = match column {
                    0 => a
                        .display_name()
                        .bytes()
                        .map(|c| c.to_ascii_lowercase())
                        .cmp(b.display_name().bytes().map(|c| c.to_ascii_lowercase())),
                    1 => a.pid.cmp(&b.pid),
                    2 => self
                        .users
                        .get(&a.uid)
                        .cmp(&self.users.get(&b.uid))
                        .then(a.uid.cmp(&b.uid)),
                    3 => a.state_name().cmp(b.state_name()),
                    4 => a.cpu.total_cmp(&b.cpu),
                    5 => a.rss.cmp(&b.rss),
                    _ => a.rates[column - 6].total_cmp(&b.rates[column - 6]),
                };
                (if desc { order.reverse() } else { order }).then(a.pid.cmp(&b.pid))
            });
            rows.len()
        };
        if old > n
            && let Some(iter) = self.store.iter_nth_child(None, n as i32)
        {
            while self.store.remove(&iter) {}
        }
        for index in old..n {
            self.store.insert_with_values(None, &[(0, &(index as u32))]);
        }
        let selection = self.view.selection();
        if let Some(pos) = selected
            .as_ref()
            .and_then(|t| self.rows.borrow().iter().position(|&i| i == t.pid))
        {
            let path = gtk::TreePath::from_indices(&[pos as i32]);
            if !selection.path_is_selected(&path) {
                selection.select_path(&path);
            }
            self.end
                .set_sensitive(selected.is_some_and(|task| task.can_end()));
        } else {
            selection.unselect_all();
            if self.selected.take().is_some() {
                self.status.set_text(if selected.is_some() {
                    ""
                } else {
                    "Process exited"
                });
            }
            self.end.set_sensitive(false);
        }
        self.updating.set(false);
        let count = if n == 0 && total > 0 {
            format!("No matches   ·   {total} processes")
        } else if n != total {
            format!("{n} of {total} processes")
        } else {
            format!("{n} processes")
        };
        self.count.set_text(&count);
        self.view.queue_draw();
    }

    pub fn sample(&self, system: &System) {
        self.total.set(system.total.max(1));
        if self.tasks.borrow_mut().sample(system).is_err() {
            self.status.set_text("Cannot read /proc");
        } else {
            self.populate();
        }
    }

    pub fn focus(&self) {
        self.view.grab_focus();
    }

    pub fn update_theme(&self, theme: Palette) {
        self.accent.set(theme.accent);
        self.view.queue_draw();
    }
}
