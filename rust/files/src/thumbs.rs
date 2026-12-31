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

mod disk;

const SIDE: i32 = 96;
const LIMIT: usize = 96; // 3.375 MiB of decoded pixels at most.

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
            key: Key {
                path,
                id,
                size: size.clamp(1, SIDE),
            },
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
    secret: Arc<std::sync::OnceLock<Option<disk::Secret>>>,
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
            let hit = items
                .iter()
                .position(|(key, _)| *key == slot.key)
                .and_then(|i| items.remove(i))
                .and_then(|(_, texture)| texture);
            let secret = cache.secret.clone();
            cache.busy.set(true);
            let weak = Rc::downgrade(self);
            let key = slot.key.clone();
            glib::spawn_future_local(async move {
                let flag = stop.clone();
                let cached = hit.is_some();
                let data = gio::spawn_blocking(move || {
                    let file = pin(&key)?;
                    if cached {
                        return Some(None);
                    }
                    let secret = secret.get_or_init(disk::key).as_ref();
                    decode(&key, &file, &flag, secret).map(Some)
                })
                .await;
                let Some(owner) = weak.upgrade() else { return };
                let cache = &owner.images;
                cache.busy.set(false);
                if !stop.load(Ordering::Relaxed)
                    && let Some(slot) = target.upgrade()
                {
                    let texture = match data {
                        Ok(Some(None)) => hit,
                        Ok(Some(Some(pixels))) => Some(pixels.texture()),
                        _ => None,
                    };
                    slot.draw(texture.as_ref());
                    let mut items = cache.items.borrow_mut();
                    if texture.is_some() {
                        items.push_front((slot.key.clone(), texture));
                    }
                    items.truncate(LIMIT);
                }
                owner.load_next_image();
            });
            break;
        }
    }
}

// Pin a regular file before passing it to Pickle Pic's bounded, cancellable decoder.
fn pin(key: &Key) -> Option<File> {
    key.id.check(&key.path).ok()?;
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&key.path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 64 << 20 || !key.id.matches(&meta) {
        return None;
    }
    Some(file)
}

fn decode(
    key: &Key,
    input: &File,
    cancel: &AtomicBool,
    secret: Option<&disk::Secret>,
) -> Option<Pixels> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let store = secret.and_then(|s| disk::Store::open(s, key));
    if let Some(pixels) = store.as_ref().and_then(disk::Store::read) {
        key.id.check(&key.path).ok()?;
        return Some(pixels);
    }
    let pinned = PathBuf::from(format!("/proc/self/fd/{}", input.as_raw_fd()));
    let frame = picklede_pic::decode(&pinned, Some((key.size, key.size)), cancel).ok()?;
    key.id.check(&key.path).ok()?;
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let image = frame.pixels.into_inner();
    let (w, h) = (image.width(), image.height());
    if !(1..=SIDE).contains(&w) || !(1..=SIDE).contains(&h) || image.stride() != w * 4 {
        return None;
    }
    let opaque = image.format() == gtk::cairo::Format::Rgb24;
    let mut rgba = image.take_data().ok()?.as_ref().to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        let [a, r, g, b] = u32::from_ne_bytes(pixel.try_into().ok()?).to_be_bytes();
        pixel.copy_from_slice(&[r, g, b, if opaque { 255 } else { a }]);
    }
    let pixels = Pixels { w, h, rgba };
    if let Some(store) = store {
        store.write(&pixels);
    }
    Some(pixels)
}

struct Pixels {
    w: i32,
    h: i32,
    rgba: Vec<u8>,
}

impl Pixels {
    fn texture(self) -> gdk::MemoryTexture {
        gdk::MemoryTexture::new(
            self.w,
            self.h,
            gdk::MemoryFormat::R8g8b8a8Premultiplied,
            &glib::Bytes::from_owned(self.rgba),
            self.w as usize * 4,
        )
    }
    fn pack(&self) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        image_webp::WebPEncoder::new(&mut out)
            .encode(
                &self.rgba,
                self.w as u32,
                self.h as u32,
                image_webp::ColorType::Rgba8,
            )
            .ok()?;
        Some(out)
    }
    fn unpack(bytes: &[u8]) -> Option<Self> {
        let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).ok()?;
        let (w, h) = decoder.dimensions();
        if !(1..=SIDE as u32).contains(&w)
            || !(1..=SIDE as u32).contains(&h)
            || decoder.is_animated()
        {
            return None;
        }
        decoder.set_memory_limit(1 << 20);
        let mut rgba = vec![0; decoder.output_buffer_size()?];
        decoder.read_image(&mut rgba).ok()?;
        if !decoder.has_alpha() {
            rgba = rgba
                .chunks_exact(3)
                .flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255])
                .collect();
        }
        Some(Self {
            w: w as i32,
            h: h as i32,
            rgba,
        })
    }
}

impl Browser {
    pub fn clear_thumbnails(self: &Rc<Self>) {
        self.images.items.borrow_mut().clear();
        for (_, flag) in self.images.queue.borrow_mut().drain(..) {
            flag.store(true, Ordering::Relaxed);
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(disk::clear).await;
            if let Some(owner) = weak.upgrade() {
                match result {
                    Ok(Ok(())) => changes::problem(
                        &owner,
                        "Thumbnail cache cleared",
                        "Open folders keep their visible previews.",
                    ),
                    _ => changes::problem(
                        &owner,
                        "Could not clear the cache",
                        "Wait for image loading to finish and try again.",
                    ),
                }
            }
        });
    }
}
