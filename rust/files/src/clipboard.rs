//! Exchange file lists with Wayland clients. Plain text can never initiate a file operation.
use super::*;
use changes::{Progress, problem};
use local::{Identity, Item};
use std::{
    io,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

const COPIED: &str = "x-special/gnome-copied-files";
const URIS: &str = "text/uri-list";
const LIMIT: usize = 1 << 20;
const CLIPBOARD_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone)]
struct Source {
    path: PathBuf,
    id: Option<Identity>,
}

enum TransferOutcome {
    Done(PathBuf),
    Conflict(Identity),
}

pub struct Offer {
    provider: gdk::ContentProvider,
    list: Vec<Source>,
    moving: bool,
}

fn source(file: &gio::File) -> Result<Source, String> {
    let path = file
        .path()
        .filter(|_| file.is_native())
        .ok_or("Choose local or mounted files.")?;
    if path.file_name().is_none() {
        return Err("Choose named items inside the folder.".into());
    }
    Ok(Source { path, id: None })
}

fn parse(data: &[u8], kind: &str) -> Result<(Vec<Source>, bool), String> {
    if data.len() > LIMIT || data.contains(&0) {
        return Err("Invalid or oversized clipboard data.".into());
    }
    let mut lines = std::str::from_utf8(data)
        .map_err(|_| "Invalid file list.")?
        .lines();
    let moving = if kind == COPIED {
        match lines.next() {
            Some("copy") => false,
            Some("cut") => true,
            _ => return Err("Unknown clipboard action.".into()),
        }
    } else if kind == URIS {
        false
    } else {
        return Err("Expected a file list.".into());
    };
    let mut selected = Vec::new();
    for line in lines.filter(|s| !s.is_empty() && !s.starts_with('#')) {
        if selected.len() >= 10_000
            || !line.starts_with("file:///")
            || line.chars().any(char::is_control)
        {
            return Err("Paste up to 10,000 local items at once.".into());
        }
        selected.push(source(&gio::File::for_uri(line))?);
    }
    if selected.is_empty() {
        return Err("No file selected.".into());
    }
    Ok((selected, moving))
}

async fn receive(clipboard: &gdk::Clipboard) -> Result<(Vec<Source>, bool), String> {
    let started = Instant::now();
    let (input, mime) = clipboard
        .read_future(&[COPIED, URIS], catalog::LOW)
        .await
        .map_err(|_| "Copy files before pasting.")?;
    let mut data = vec![];
    while data.len() <= LIMIT {
        let chunk = input
            .read_bytes_future(32 << 10, catalog::LOW)
            .await
            .map_err(|e| e.message().to_owned())?;
        if chunk.is_empty() {
            break;
        }
        data.extend_from_slice(&chunk);
    }
    let (mut list, moving) = parse(&data, &mime)?;
    if moving {
        // A path from another window can change while the Move prompt is open.
        // Check it on the worker and keep the original clipboard deadline.
        list = gio::spawn_blocking(move || {
            for item in &mut list {
                if started.elapsed() >= CLIPBOARD_TIMEOUT {
                    return Err("Clipboard transfer timed out.".to_owned());
                }
                item.id = Some(
                    Identity::read(&item.path)
                        .map_err(|e| format!("{}\n{e}", item.path.display()))?,
                );
            }
            Ok(list)
        })
        .await
        .map_err(|_| "File check stopped.")??;
    }
    Ok((list, moving))
}

fn provider(rows: &[Rc<Entry>], moving: bool) -> Result<Offer, String> {
    if rows.is_empty() || rows.len() > 10_000 {
        return Err("Select between 1 and 10,000 items.".into());
    }
    let mut paths = Vec::new();
    let mut files = Vec::new();
    let mut uris = String::new();
    for entry in rows {
        let mut src = source(&entry.file)?;
        src.id = entry.id;
        paths.push(src);
        uris.push_str(&entry.file.uri());
        uris.push_str("\r\n");
        if uris.len() > LIMIT - 8 {
            return Err("The file list exceeds 1 MiB.".into());
        }
        files.push(entry.file.clone());
    }
    let action = if moving { "cut" } else { "copy" };
    let clip = format!(
        "{action}\n{}",
        uris.trim_end_matches("\r\n").replace("\r\n", "\n")
    );
    let provider = gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_bytes(COPIED, &glib::Bytes::from_owned(clip.into_bytes())),
        gdk::ContentProvider::for_bytes(URIS, &glib::Bytes::from_owned(uris.into_bytes())),
        gdk::ContentProvider::for_value(&gdk::FileList::from_array(&files).to_value()),
    ]);
    Ok(Offer {
        provider,
        list: paths,
        moving,
    })
}

impl Pane {
    pub fn copy_selection(&self, moving: bool) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        if moving && self.folder.borrow().equal(&catalog::trash()) {
            self.message("Use Restore for items in Trash.");
            return;
        }
        let selected = self.selected();
        let offer = match provider(&selected, moving) {
            Ok(o) => o,
            Err(e) => {
                self.message(&e);
                return;
            }
        };
        if let Err(e) = self.root.clipboard().set_content(Some(&offer.provider)) {
            self.message(&e.to_string());
            return;
        }
        owner.offer.replace(Some(offer));
        let action = if moving { "move" } else { "copy" };
        self.message(&format!(
            "{} selected for {action}   ·   Paste with Ctrl + V",
            selected.len()
        ));
    }

    pub fn paste(self: &Rc<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let dest = self.folder.borrow().clone();
        let clipboard = self.root.clipboard();
        if let Some(offer) = owner.offer.borrow().as_ref()
            && clipboard.content().as_ref() == Some(&offer.provider)
        {
            self.start(
                offer.list.clone(),
                dest,
                offer.moving,
                Some(offer.provider.clone()),
            );
            return;
        }
        owner.offer.take();
        let pane = self.clone();
        glib::spawn_future_local(async move {
            let result = glib::future_with_timeout(CLIPBOARD_TIMEOUT, receive(&clipboard))
                .await
                .unwrap_or_else(|_| Err("Clipboard transfer timed out.".into()));
            if !pane.folder.borrow().equal(&dest) {
                return;
            }
            let (list, moving) = match result {
                Ok(result) => result,
                Err(e) => {
                    pane.message(&e);
                    return;
                }
            };
            if moving {
                let ask = gtk::AlertDialog::builder()
                    .message("Move files from another application?")
                    .detail(if let [one] = list.as_slice() {
                        let name = one.path.file_name().unwrap_or_default().to_string_lossy();
                        format!(
                            "Move “{}” to {}?",
                            name.replace(char::is_control, "�"),
                            dest.parse_name()
                        )
                    } else {
                        format!("{} items will move to {}.", list.len(), dest.parse_name())
                    })
                    .buttons(["Cancel", "Move Here"])
                    .cancel_button(0)
                    .default_button(0)
                    .build();
                if ask.choose_future(Some(&owner.window)).await != Ok(1) {
                    return;
                }
            }
            pane.start(list, dest, moving, None);
        });
    }

    fn start(
        self: &Rc<Self>,
        sources: Vec<Source>,
        dest: gio::File,
        moving: bool,
        own: Option<gdk::ContentProvider>,
    ) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let Some(folder) = dest.path().filter(|_| dest.is_native()) else {
            self.message("Choose a local destination or a mounted folder.");
            return;
        };
        if dest.equal(&catalog::trash()) || dest.has_prefix(&catalog::trash()) {
            self.message("Use Delete to move items to Trash.");
            return;
        }
        let title = if moving {
            "Moving files"
        } else {
            "Copying files"
        };
        let Some(progress) = Progress::begin(&owner, title, sources.len()) else {
            return;
        };
        let pane = self.clone();
        glib::spawn_future_local(async move {
            let mut error = None;
            let mut last = None;
            let mut skipped = 0;
            'files: for mut source in sources {
                let mut both = false;
                loop {
                    let job = transfer::Job {
                        cancel: progress.cancel.clone(),
                        count: progress.counter.clone(),
                    };
                    let item = source.clone();
                    let target = folder.clone();
                    let result = gio::spawn_blocking(move || {
                        let id = match item.id {
                            Some(id) => id,
                            None => Identity::read(&item.path)?,
                        };
                        let selected = Item {
                            path: item.path,
                            id,
                        };
                        match job.transfer(&selected, &target, moving, both) {
                            Ok(path) => Ok(TransferOutcome::Done(path)),
                            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && !both => {
                                Ok(TransferOutcome::Conflict(id))
                            }
                            Err(e) => Err(e),
                        }
                    })
                    .await
                    .unwrap_or_else(|_| Err(io::Error::other("File operation stopped.")));
                    match result {
                        Ok(TransferOutcome::Done(path)) => {
                            last = Some(path);
                            progress.counter.files.fetch_add(1, Relaxed);
                            break;
                        }
                        Ok(TransferOutcome::Conflict(id)) => {
                            // Keep Both must retry the same file, even for an external copy.
                            source.id = Some(id);
                            let name = source
                                .path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy();
                            let ask = gtk::AlertDialog::builder()
                                .message("That name is already in use")
                                .detail(format!(
                                    "{}\nKeep both files with different names, or skip this item.",
                                    name
                                ))
                                .buttons(["Cancel", "Skip", "Keep Both"])
                                .cancel_button(0)
                                .default_button(0)
                                .build();
                            progress.panel.present();
                            match ask.choose_future(Some(&progress.panel)).await {
                                Ok(2) => both = true,
                                Ok(1) => {
                                    skipped += 1;
                                    break;
                                }
                                _ => {
                                    progress.cancel.cancel();
                                    break 'files;
                                }
                            }
                        }
                        Err(e) => {
                            error = Some(format!("{}\n{e}", source.path.display()));
                            break 'files;
                        }
                    }
                }
            }
            let done = progress.counter.files.load(Relaxed);
            let cancelled = progress.cancel.is_cancelled();
            drop(progress);
            let clipboard = pane.root.clipboard();
            if moving
                && done > 0
                && let Some(offer) = own
                && clipboard.content().as_ref() == Some(&offer)
            {
                let _ = clipboard.set_content(gdk::ContentProvider::NONE);
                owner.offer.take();
            }
            if let Some(path) = last {
                pane.show_file(gio::File::for_path(path));
            }
            if cancelled || error.is_some() {
                let headline = if cancelled {
                    "Transfer cancelled"
                } else {
                    "Transfer stopped"
                };
                let why = if cancelled {
                    String::new()
                } else {
                    error.unwrap_or_default()
                };
                problem(
                    &owner,
                    headline,
                    &format!("{done} completed   ·   {skipped} skipped\n{why}"),
                );
            } else if skipped > 0 {
                problem(
                    &owner,
                    "Transfer complete",
                    &format!("{done} completed   ·   {skipped} skipped"),
                );
            }
        });
    }
}

impl Pane {
    pub fn attach_drag(self: &Rc<Self>, item: &gtk::ListItem) {
        let row = item.child().unwrap();
        let source = gtk::DragSource::new();
        // Only advertise Copy. A receiver must never remove our source after an asynchronous paste.
        source.set_actions(gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        let slot = item.downgrade();
        source.connect_prepare(move |_, _, _| {
            let pane = weak.upgrade()?;
            if !pane.ready() {
                return None;
            }
            let pos = slot.upgrade()?.position();
            if !pane.selection.is_selected(pos) {
                pane.selection.select_item(pos, true);
            }
            let offer = provider(&pane.selected(), false)
                .map_err(|e| pane.message(&e))
                .ok()?;
            let content = offer.provider.clone();
            pane.owner.upgrade()?.drag.replace(Some(offer));
            Some(content)
        });
        let weak = Rc::downgrade(self);
        source.connect_drag_end(move |_, _, _| {
            if let Some(owner) = weak.upgrade().and_then(|pane| pane.owner.upgrade()) {
                owner.drag.take();
            }
        });
        row.add_controller(source);
        self.attach_drop(&row, Some(item.downgrade()));
    }

    fn drop_folder(&self, slot: Option<&glib::WeakRef<gtk::ListItem>>) -> gio::File {
        slot.and_then(|s| s.upgrade())
            .and_then(|i| self.entry(i.position()))
            .filter(|v| v.folder)
            .map(|v| v.file.clone())
            .unwrap_or_else(|| self.folder.borrow().clone())
    }

    pub fn attach_drop(
        self: &Rc<Self>,
        widget: &gtk::Widget,
        slot: Option<glib::WeakRef<gtk::ListItem>>,
    ) {
        let receiver = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        // Update only when the target changes. Never inspect the payload or scan a folder on hover.
        let weak = Rc::downgrade(self);
        let item = slot.clone();
        receiver.connect_current_drop_notify(move |target| {
            let (Some(pane), Some(widget)) = (weak.upgrade(), target.widget()) else {
                return;
            };
            // A row can lose the drag while its containing list still accepts it.
            let entered = target.current_drop().is_some();
            if item.is_none() {
                pane.drop_inside_list.set(entered);
            }
            if !entered {
                widget.remove_css_class("copy-folder");
                if !pane.drop_inside_list.get() {
                    pane.root.remove_css_class("receiving");
                    pane.drop_hint.set_visible(false);
                    return;
                }
            }
            if !pane.ready()
                || pane
                    .owner
                    .upgrade()
                    .is_none_or(|o| o.work.borrow().is_some())
            {
                return;
            }
            let dir = pane.drop_folder(item.as_ref().filter(|_| entered));
            let trash = catalog::trash();
            if dir.equal(&trash) || dir.has_prefix(&trash) {
                pane.drop_hint
                    .set_text("Use Delete to move items to Trash.");
            } else if !dir.is_native() {
                pane.drop_hint
                    .set_text("Choose a local destination or a mounted folder.");
            } else {
                if !dir.equal(&*pane.folder.borrow()) {
                    widget.add_css_class("copy-folder");
                }
                pane.root.add_css_class("receiving");
                pane.drop_hint
                    .set_text(&format!("Copy to {}", dir.parse_name()));
            }
            pane.drop_hint.set_visible(true);
        });
        let weak = Rc::downgrade(self);
        receiver.connect_drop(move |target, value, _, _| {
            let Some(pane) = weak.upgrade() else {
                return false;
            };
            let Some(owner) = pane.owner.upgrade() else {
                return false;
            };
            if !pane.ready() || owner.work.borrow().is_some() {
                return false;
            }
            let dir = pane.drop_folder(slot.as_ref());
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            let files = files.files();
            if files.is_empty() || files.len() > 10_000 {
                return false;
            }
            let Ok(mut items) = files.iter().map(source).collect::<Result<Vec<_>, _>>() else {
                pane.message("Drop files from a local or mounted folder.");
                return false;
            };
            if target.current_drop().is_some_and(|d| d.drag().is_some())
                && let Some(saved) = owner.drag.borrow().as_ref()
                && saved
                    .list
                    .iter()
                    .map(|s| &s.path)
                    .eq(items.iter().map(|s| &s.path))
            {
                items = saved.list.clone();
            }
            pane.activate();
            pane.start(items, dir, false, None);
            true
        });
        widget.add_controller(receiver);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_distinguishes_cut_and_copy_and_rejects_unknown_inputs() {
        let (rows, moving) = parse(b"cut\nfile:///tmp/One%20Two", COPIED).unwrap();
        assert!(moving);
        assert_eq!(rows[0].path, PathBuf::from("/tmp/One Two"));
        assert!(
            !parse(b"# a comment\r\nfile:///tmp/source\r\n", URIS)
                .unwrap()
                .1
        );
        for bad in [
            "",
            "execute\nfile:///tmp/name",
            "copy\n/tmp",
            "copy\nfile://server/tmp",
            "cut\nhttps://example.invalid/",
        ] {
            assert!(parse(bad.as_bytes(), COPIED).is_err());
        }
        assert!(parse(&vec![b'a'; LIMIT + 1], URIS).is_err());
    }
}
