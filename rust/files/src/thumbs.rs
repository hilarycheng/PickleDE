//! Only decode mapped local images. GTK also binds offscreen rows to estimate size.
use super::*;
use std::{
    collections::VecDeque,
    fs::File,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const LIMIT: usize = 96; // At most 96 × 144 × 144 × 4 bytes of cached pixels.

#[derive(Clone, PartialEq, Eq)]
struct Key {
    path: PathBuf,
    id: local::Identity,
    size: i32,
}

struct Slot {
    icon: glib::WeakRef<gtk::Image>,
    key: Key,
    drawn: Cell<bool>,
}

impl Slot {
    fn clear(&self) {
        if self.drawn.replace(false)
            && let Some(icon) = self.icon.upgrade()
        {
            icon.set_icon_name(Some("image-x-generic"));
        }
    }
    fn draw(&self, texture: Option<&gdk::MemoryTexture>) {
        if let Some(icon) = self.icon.upgrade() {
            if let Some(texture) = texture {
                icon.set_paintable(Some(texture));
            }
            self.drawn.set(true);
        }
    }
}

#[derive(Default)]
pub struct Page {
    bound: RefCell<Vec<Rc<Slot>>>,
    pending: RefCell<Option<(gdk::FrameClock, glib::SignalHandlerId)>>,
    cancel: RefCell<Arc<AtomicBool>>,
}

impl Page {
    pub fn stop(&self) {
        if let Some((clock, id)) = self.pending.take() {
            clock.disconnect(id);
        }
        self.cancel.borrow().store(true, Ordering::Relaxed);
    }

    pub fn unbind(&self, icon: &gtk::Image) {
        self.bound
            .borrow_mut()
            .retain(|slot| slot.icon.upgrade().is_some_and(|image| image != *icon));
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Pane {
    pub fn thumbnail_events(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.scroll.connect_unmap(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.thumbs.stop();
                for slot in pane.thumbs.bound.borrow().iter() {
                    slot.clear();
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.scroll.connect_map(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.request_images();
            }
        });
        for adjust in [self.scroll.vadjustment(), self.scroll.hadjustment()] {
            let weak = Rc::downgrade(self);
            adjust.connect_value_changed(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.request_images();
                }
            });
            let weak = Rc::downgrade(self);
            adjust.connect_changed(move |_| {
                if let Some(pane) = weak.upgrade() {
                    pane.request_images();
                }
            });
        }
    }

    pub fn thumbnail(self: &Rc<Self>, icon: &gtk::Image, entry: &Entry, size: i32) {
        if !entry.file.is_native()
            || !entry.regular
            || entry.link
            || entry.bytes > 64 << 20
            || entry.icon() != "image-x-generic"
        {
            return;
        }
        let (Some(path), Some(id)) = (entry.file.path(), entry.id) else {
            return;
        };
        if !picklede_pic::supported(&path) {
            return;
        }
        self.thumbs.bound.borrow_mut().push(Rc::new(Slot {
            icon: icon.downgrade(),
            key: Key { path, id, size },
            drawn: Cell::new(false),
        }));
        self.request_images();
    }

    pub fn request_images(self: &Rc<Self>) {
        if self.thumbs.pending.borrow().is_some()
            || self.thumbs.bound.borrow().is_empty()
            || !self.scroll.is_mapped()
        {
            return;
        }
        let Some(clock) = self.scroll.frame_clock() else {
            return;
        };
        let weak = Rc::downgrade(self);
        // Row bindings can precede their allocation, especially during a refresh.
        // Wait for this frame's layout, even when the scroll range hasn't changed.
        let handler = clock.connect_after_paint(move |clock| {
            let Some(pane) = weak.upgrade() else { return };
            if let Some((_, id)) = pane.thumbs.pending.take() {
                clock.disconnect(id);
            }
            if pane.ready() && pane.scroll.is_mapped() {
                pane.visible_images();
            }
        });
        clock.request_phase(gdk::FrameClockPhase::AFTER_PAINT);
        self.thumbs.pending.replace(Some((clock, handler)));
    }

    fn visible_images(&self) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let cache = &owner.images;
        let stop = Arc::new(AtomicBool::new(false));
        self.thumbs
            .cancel
            .replace(stop.clone())
            .store(true, Ordering::Relaxed);
        let mut queue = cache.queue.borrow_mut();
        queue.retain(|(_, cancel)| !cancel.load(Ordering::Relaxed));
        for slot in self.thumbs.bound.borrow().iter() {
            let Some(icon) = slot.icon.upgrade() else {
                continue;
            };
            let visible = icon.is_mapped()
                && icon.compute_bounds(&self.scroll).is_some_and(|r| {
                    r.y() < self.scroll.height() as f32
                        && r.y() + r.height() > 0.
                        && r.x() < self.scroll.width() as f32
                        && r.x() + r.width() > 0.
                });
            if !visible {
                slot.clear();
            } else if !slot.drawn.get() {
                queue.push_back((Rc::downgrade(slot), stop.clone()));
            }
        }
        drop(queue);
        owner.load_next_image();
    }
}

#[derive(Default)]
pub struct Cache {
    queue: RefCell<VecDeque<(Weak<Slot>, Arc<AtomicBool>)>>,
    items: RefCell<VecDeque<(Key, Option<gdk::MemoryTexture>)>>,
    busy: Cell<bool>,
}

impl Browser {
    fn load_next_image(self: &Rc<Self>) {
        let cache = &self.images;
        if cache.busy.get() {
            return;
        }
        while let Some((target, stop)) = cache.queue.borrow_mut().pop_front() {
            if stop.load(Ordering::Relaxed) {
                continue;
            }
            let Some(slot) = target.upgrade() else {
                continue;
            };
            let mut items = cache.items.borrow_mut();
            if let Some(i) = items.iter().position(|(key, _)| *key == slot.key) {
                let hit = items.remove(i).unwrap();
                slot.draw(hit.1.as_ref());
                items.push_front(hit);
                continue;
            }
            cache.busy.set(true);
            let weak = Rc::downgrade(self);
            let key = slot.key.clone();
            glib::spawn_future_local(async move {
                let flag = stop.clone();
                let data = gio::spawn_blocking(move || decode(&key, &flag)).await;
                let Some(owner) = weak.upgrade() else { return };
                let cache = &owner.images;
                cache.busy.set(false);
                if !stop.load(Ordering::Relaxed)
                    && let Some(slot) = target.upgrade()
                {
                    let texture = data.ok().flatten().and_then(texture);
                    slot.draw(texture.as_ref());
                    let mut items = cache.items.borrow_mut();
                    items.push_front((slot.key.clone(), texture));
                    items.truncate(LIMIT);
                }
                owner.load_next_image();
            });
            break;
        }
    }
}

// Pin a regular file before passing it to Pickle Pic's bounded, cancellable decoder.
fn decode(key: &Key, cancel: &AtomicBool) -> Option<picklede_pic::Frame> {
    key.id.check(&key.path).ok()?;
    let input = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&key.path)
        .ok()?;
    if !input.metadata().ok()?.is_file() {
        return None;
    }
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", input.as_raw_fd()));
    let frame = picklede_pic::decode(&pinned, Some((key.size, key.size)), cancel).ok()?;
    key.id.check(&key.path).ok()?;
    Some(frame)
}

fn texture(frame: picklede_pic::Frame) -> Option<gdk::MemoryTexture> {
    let image = frame.pixels.into_inner();
    let (width, height, stride) = (image.width(), image.height(), image.stride() as usize);
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    let bytes = glib::Bytes::from_owned(image.take_data().ok()?);
    Some(gdk::MemoryTexture::new(
        width, height, format, &bytes, stride,
    ))
}
