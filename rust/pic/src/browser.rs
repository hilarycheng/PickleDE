//! One active decode and the newest pending request. Folder indexing is deferred to first use.
use super::*;
use std::{fs, path::Path, time::Duration};

pub struct Request {
    pub path: PathBuf,
    pub refine: Option<Size>,
}

#[derive(Default)]
pub struct Queue {
    pub busy: Cell<bool>,
    pub pending: RefCell<Option<Request>>,
    pub replacing: Cell<bool>,
    pub resize: RefCell<Option<glib::SourceId>>,
    reclaim: RefCell<Option<glib::SourceId>>,
    pub files: RefCell<Vec<PathBuf>>,
    // The first navigation may arrive before this file has decoded.
    origin: RefCell<Option<PathBuf>>,
    pub cursor: Cell<usize>,
    scanning: Cell<bool>,
    steps: Cell<isize>,
    action: Cell<u64>,
    version: Cell<u64>,
}

impl Queue {
    // Keep the folder index, but cancel earlier navigation when the user
    // acts on the visible picture before the first scan has finished.
    pub(super) fn keep_current(&self) {
        self.action.set(self.action.get().wrapping_add(1));
        self.steps.set(0);
    }

    pub fn reset(&self, path: &Path) {
        self.version.set(self.version.get().wrapping_add(1));
        self.keep_current();
        self.files.take();
        self.origin.replace(Some(path.to_owned()));
        self.cursor.set(0);
        self.scanning.set(false);
    }
}

fn siblings(path: &Path) -> Result<Vec<PathBuf>, String> {
    let folder = path.parent().ok_or("No parent folder")?;
    let mut files = Vec::new();
    let mut budget = 8usize << 20;
    for (i, item) in fs::read_dir(folder).map_err(|e| e.to_string())?.enumerate() {
        if i >= 100_000 {
            return Err("Folder is too large to index. Use Open Image.".into());
        }
        let Ok(entry) = item else { continue };
        let next = entry.path();
        if !picklede_pic::supported(&next)
            || entry.file_name().as_encoded_bytes().starts_with(b".")
            || !entry.file_type().is_ok_and(|k| k.is_file())
        {
            continue;
        }
        budget = budget
            .checked_sub(next.as_os_str().len() + std::mem::size_of::<PathBuf>())
            .ok_or("Folder index exceeds 8 MiB. Use Open Image.")?;
        files.push(next);
    }
    if !files.iter().any(|v| v == path) {
        files.push(path.to_owned())
    }
    // Fold each basename once on the worker. Only paths survive the sort.
    let mut keyed: Vec<_> = files
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let key = name.replace(char::is_control, "�").to_lowercase();
            (path, key)
        })
        .collect();
    keyed.sort_unstable_by(|(a, ka), (b, kb)| {
        picklede_pic::filename_order(ka, kb).then_with(|| a.cmp(b))
    });
    Ok(keyed.into_iter().map(|(path, _)| path).collect())
}

impl Viewer {
    pub(super) fn navigate(self: &Rc<Self>, delta: isize) {
        if self.copying.get() || self.gesture.get().is_some() {
            return;
        }
        let action = self.queue.action.get();
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            if action != viewer.queue.action.get()
                || !viewer.confirm_discard().await
                || action != viewer.queue.action.get()
            {
                return;
            }
            viewer
                .queue
                .steps
                .set(viewer.queue.steps.get().saturating_add(delta));
            if viewer.queue.files.borrow().is_empty() {
                // An earlier folder's frame can still be on screen during Open.
                let Some(path) = viewer.queue.origin.borrow().clone() else {
                    viewer.queue.steps.set(0);
                    return;
                };
                if viewer.queue.scanning.replace(true) {
                    return;
                }
                let version = viewer.queue.version.get();
                let request = path.clone();
                let result = gio::spawn_blocking(move || siblings(&request)).await;
                if viewer.queue.version.get() != version {
                    return;
                }
                viewer.queue.scanning.set(false);
                let files = match result.unwrap_or_else(|_| Err("Folder scan stopped".into())) {
                    Ok(files) => files,
                    Err(e) => {
                        viewer.queue.steps.set(0);
                        viewer.message.set_text(&e);
                        return;
                    }
                };
                viewer
                    .queue
                    .cursor
                    .set(files.iter().position(|p| p == &path).unwrap_or_default());
                viewer.queue.files.replace(files);
                viewer.queue.origin.take();
            }
            let files = viewer.queue.files.borrow();
            let next = viewer.queue.steps.take();
            if next == 0 {
                return;
            }
            if files.len() < 2 {
                viewer.message.set_text("No other images in this folder");
                return;
            }
            let index = (viewer.queue.cursor.get() as isize)
                .saturating_add(next)
                .rem_euclid(files.len() as isize) as usize;
            viewer.queue.cursor.set(index);
            viewer.load(files[index].clone(), None);
        });
    }

    pub(super) fn release_pixels(self: &Rc<Self>) {
        #[cfg(target_env = "gnu")]
        {
            if let Some(id) = self.queue.reclaim.take() {
                id.remove()
            }
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local_once(Duration::from_millis(300), move || {
                let Some(viewer) = weak.upgrade() else { return };
                viewer.queue.reclaim.take();
                if !viewer.queue.busy.get()
                    && !viewer.copying.get()
                    && viewer.gesture.get().is_none()
                {
                    // Full-size GdkPixbuf and Cairo conversion buffers can remain in worker arenas.
                    // SAFETY: glibc accepts a padding size and handles concurrent allocations.
                    unsafe {
                        libc::malloc_trim(0);
                    }
                }
            });
            self.queue.reclaim.replace(Some(id));
        }
    }

    pub(super) fn sharpen(self: &Rc<Self>) {
        if let Some(id) = self.queue.resize.take() {
            id.remove()
        }
        if self.queue.replacing.get() {
            return;
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(100), move || {
            let Some(viewer) = weak.upgrade() else { return };
            viewer.queue.resize.take();
            if viewer.queue.replacing.get() {
                return;
            }
            let image = viewer.image.borrow();
            let Some(doc) = image.as_ref() else { return };
            let scale = doc.view(&viewer.canvas).scale.min(1.);
            let dw = (scale * doc.size.0 as f64).ceil() as i32;
            let dh = (scale * doc.size.1 as f64).ceil() as i32;
            if dw > doc.pixels.width() + 1
                || dh > doc.pixels.height() + 1
                || (scale == 1. && (doc.pixels.width(), doc.pixels.height()) != doc.size)
                || (doc.zoom.is_none() && dw * 2 < doc.pixels.width())
            {
                viewer.load(doc.path.clone(), Some((dw, dh)));
            }
        });
        self.queue.resize.replace(Some(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_navigation_filters_and_orders_siblings_without_following_links() {
        let dir = tempfile::tempdir().unwrap();
        let files = [
            "a.png",
            "B.JPG",
            "c.bmp",
            ".hidden.png",
            "notes.md",
            "圖10.jpg",
            "圖2.jpg",
        ];
        for name in files {
            fs::write(dir.path().join(name), b"x").unwrap();
        }
        let source = dir.path().join("a.png");
        fs::create_dir(dir.path().join("folder.png")).unwrap();
        std::os::unix::fs::symlink(&source, dir.path().join("link.gif")).unwrap();
        let list = siblings(&source).unwrap();
        assert_eq!(
            list,
            ["a.png", "B.JPG", "c.bmp", "圖2.jpg", "圖10.jpg"].map(|n| dir.path().join(n))
        );
        assert_eq!(siblings(&dir.path().join(".hidden.png")).unwrap().len(), 6);
    }
}
