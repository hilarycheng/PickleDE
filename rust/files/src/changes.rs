//! Confirm file changes in the originating window. Only active work owns a timer.
use super::*;
use local::Item;
use std::{
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

pub async fn prompt(owner: &Browser, title: &str, initial: &str, stem: bool) -> Option<String> {
    let dialog = gtk::Window::builder()
        .title(title)
        .transient_for(&owner.window)
        .modal(true)
        .destroy_with_parent(true)
        .default_width(406)
        .resizable(false)
        .build();
    let layout = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(17)
        .margin_bottom(17)
        .margin_start(17)
        .margin_end(17)
        .spacing(14)
        .build();
    let input = gtk::Entry::builder()
        .text(initial)
        .activates_default(true)
        .build();
    input.update_property(&[gtk::accessible::Property::Label(title)]);
    layout.append(&input);
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    actions.set_halign(gtk::Align::End);
    let reject = gtk::Button::with_label("Cancel");
    let accept = gtk::Button::with_label(title);
    accept.add_css_class("suggested-action");
    actions.append(&reject);
    actions.append(&accept);
    layout.append(&actions);
    dialog.set_child(Some(&layout));
    dialog.set_default_widget(Some(&accept));
    let (tx, rx) = futures_channel::oneshot::channel();
    let reply = Rc::new(RefCell::new(Some(tx)));
    let send = reply.clone();
    accept.connect_clicked(move |_| {
        if let Some(tx) = send.take() {
            let _ = tx.send(true);
        }
    });
    let send = reply.clone();
    reject.connect_clicked(move |_| {
        if let Some(tx) = send.take() {
            let _ = tx.send(false);
        }
    });
    let send = reply.clone();
    dialog.connect_hide(move |_| {
        if let Some(tx) = send.take() {
            let _ = tx.send(false);
        }
    });
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape {
            if let Some(tx) = reply.take() {
                let _ = tx.send(false);
            }
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    dialog.add_controller(keys);
    dialog.present();
    input.grab_focus();
    let end = if stem {
        Path::new(initial)
            .file_stem()
            .and_then(OsStr::to_str)
            .map(|v| v.chars().count() as i32)
            .unwrap_or(-1)
    } else {
        -1
    };
    input.select_region(0, end);
    let accepted = rx.await.unwrap_or(false);
    let text = input.text().to_string();
    dialog.destroy();
    accepted.then_some(text)
}

pub fn problem(owner: &Browser, title: &str, detail: &str) {
    gtk::AlertDialog::builder()
        .message(title)
        .detail(detail)
        .buttons(["Close"])
        .build()
        .show(Some(&owner.window));
}

#[derive(Clone, Default)]
pub struct Counter {
    pub files: Arc<AtomicU64>,
    pub bytes: Arc<AtomicU64>,
}

pub struct Progress {
    pub cancel: gio::Cancellable,
    pub counter: Counter,
    owner: Rc<Browser>,
    pub panel: gtk::Window,
    timer: Option<glib::SourceId>,
}
impl Progress {
    pub fn begin(owner: &Rc<Browser>, title: &str, total: usize) -> Option<Self> {
        if owner.work.borrow().is_some() {
            return None;
        }
        let cancel = gio::Cancellable::new();
        owner.work.replace(Some(cancel.clone()));
        let panel = gtk::Window::builder()
            .transient_for(&owner.window)
            .modal(true)
            .destroy_with_parent(true)
            .title(title)
            .default_width(370)
            .resizable(false)
            .build();
        let layout = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .margin_start(17)
            .margin_end(17)
            .margin_top(18)
            .margin_bottom(18)
            .build();
        let gauge = gtk::ProgressBar::new();
        let caption = gtk::Label::new(None);
        let stop = gtk::Button::with_label("Cancel");
        layout.append(&caption);
        layout.append(&gauge);
        layout.append(&stop);
        panel.set_child(Some(&layout));
        let signal = cancel.clone();
        stop.connect_clicked(move |b| {
            signal.cancel();
            b.set_sensitive(false);
        });
        let signal = cancel.clone();
        panel.connect_close_request(move |_| {
            signal.cancel();
            glib::Propagation::Stop
        });
        let keys = gtk::EventControllerKey::new();
        let signal = cancel.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                signal.cancel();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        panel.add_controller(keys);
        let counter = Counter::default();
        let reach = counter.clone();
        let signal = cancel.clone();
        let dialog = panel.clone();
        let timer = glib::timeout_add_local(Duration::from_millis(180), move || {
            let done = reach.files.load(Relaxed);
            let bytes = reach.bytes.load(Relaxed);
            if signal.is_cancelled() {
                caption.set_text("Cancelling…");
                stop.set_sensitive(false);
            } else {
                let suffix = if bytes > 0 {
                    format!("   ·   {}", glib::format_size(bytes))
                } else {
                    String::new()
                };
                caption.set_text(&format!("{done} of {total} completed{suffix}"));
            }
            if total <= 1 {
                gauge.pulse();
            } else {
                gauge.set_fraction(done as f64 / total as f64);
            }
            if !dialog.is_visible() {
                dialog.present();
            }
            glib::ControlFlow::Continue
        });
        Some(Self {
            cancel,
            counter,
            owner: owner.clone(),
            panel,
            timer: Some(timer),
        })
    }
}
impl Drop for Progress {
    fn drop(&mut self) {
        if let Some(id) = self.timer.take() {
            id.remove();
        }
        self.panel.destroy();
        self.owner.work.take();
    }
}

impl Pane {
    pub fn choose_name(self: &Rc<Self>, create: bool) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let Some(folder) = self.folder.borrow().path() else {
            self.message("Choose a local or mounted folder.");
            return;
        };
        if self.folder.borrow().equal(&catalog::trash()) {
            self.message("Restore the file or choose a different folder first.");
            return;
        }
        let (title, initial, source, stem) = if create {
            ("New Folder", "New Folder".into(), None, false)
        } else {
            let selected = self.selected();
            let [entry] = selected.as_slice() else {
                self.message("Select one item to rename.");
                return;
            };
            let item = match Item::selected(entry) {
                Ok(i) => i,
                Err(e) => {
                    self.message(&e);
                    return;
                }
            };
            let Some(name) = item.path.file_name().and_then(OsStr::to_str) else {
                self.message("The original name is not valid UTF-8.");
                return;
            };
            ("Rename", name.to_owned(), Some(item), !entry.folder)
        };
        let pane = self.clone();
        glib::spawn_future_local(async move {
            let Some(name) = prompt(&owner, title, &initial, stem).await else {
                return;
            };
            let target = match local::named(&folder, &name) {
                Ok(p) => p,
                Err(e) => {
                    problem(&owner, "Invalid name", &e.to_string());
                    return;
                }
            };
            let result = gio::spawn_blocking(move || {
                if let Some(item) = source {
                    local::rename(&item, &target)?;
                } else {
                    fs::create_dir(&target)?;
                }
                Ok::<_, io::Error>(target)
            })
            .await
            .unwrap_or_else(|_| Err(io::Error::other("Operation stopped.")));
            match result {
                Ok(path) => pane.show_file(gio::File::for_path(path)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => problem(
                    &owner,
                    "That name is in use",
                    "Choose another name. The existing item is unchanged.",
                ),
                Err(e) => problem(&owner, "Could not save the name", &e.to_string()),
            }
        });
    }

    pub fn show_file(self: &Rc<Self>, file: gio::File) {
        if file
            .parent()
            .is_some_and(|p| p.equal(&*self.folder.borrow()))
        {
            self.end_search();
            self.preferred.replace(Some(file));
            self.reload();
        }
    }

    pub fn remove_selected(self: &Rc<Self>, permanent: bool) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        if self.folder.borrow().equal(&catalog::trash()) {
            self.message("Use the system Trash service to manage discarded files.");
            return;
        }
        let items = match self
            .selected()
            .iter()
            .map(|e| Item::selected(e))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(items) if items.is_empty() => {
                self.message("Select the items to remove.");
                return;
            }
            Ok(items) => items,
            Err(e) => {
                self.message(&e);
                return;
            }
        };
        let title = if permanent {
            "Permanently delete the selection?"
        } else {
            "Move the selection to Trash?"
        };
        let action = if permanent {
            "Delete Permanently"
        } else {
            "Move to Trash"
        };
        let mut detail = format!("{} selected", items.len());
        for item in items.iter().take(4) {
            detail.push_str(&format!("\n{}", item.path.display()));
        }
        if items.len() > 4 {
            detail.push_str("\n…");
        }
        if permanent {
            detail.push_str("\nThis includes folder contents and cannot be undone.");
        }
        let pane = self.clone();
        glib::spawn_future_local(async move {
            let dialog = gtk::AlertDialog::builder()
                .message(title)
                .detail(detail)
                .buttons(["Cancel", action])
                .cancel_button(0)
                .default_button(0)
                .build();
            if dialog.choose_future(Some(&owner.window)).await != Ok(1) {
                return;
            }
            let Some(progress) = Progress::begin(&owner, action, items.len()) else {
                return;
            };
            let cancel = progress.cancel.clone();
            let count = progress.counter.clone();
            let result = gio::spawn_blocking(move || {
                for item in &items {
                    local::remove(item, permanent, &cancel)?;
                    count.files.fetch_add(1, Relaxed);
                }
                Ok::<_, io::Error>(())
            })
            .await
            .unwrap_or_else(|_| Err(io::Error::other("Operation stopped.")));
            let done = progress.counter.files.load(Relaxed);
            drop(progress);
            pane.reload();
            if let Err(e) = result {
                let detail = if permanent {
                    format!("{e}\n{done} items completed. A folder may be partially deleted.")
                } else {
                    format!(
                        "{e}\n{done} items moved to Trash. No permanent deletion was attempted."
                    )
                };
                problem(&owner, "File operation stopped", &detail);
            }
        });
    }
}
