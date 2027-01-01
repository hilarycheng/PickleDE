//! Bounded notification lifecycle. The user's timeout takes precedence over app requests.
use crate::{
    icon::Pixels,
    preview::{self, Preview},
};
use glib::{Variant, VariantDict};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const VISIBLE: usize = 4;
const CAPACITY: usize = 24;
const MAX_MESSAGE: usize = preview::MAX_BYTES + 64 * 1024;
pub const EXPIRED: u32 = 1;
pub const DISMISSED: u32 = 2;
pub const WITHDRAWN: u32 = 3;
pub const DROPPED: u32 = 4;

pub struct Action {
    pub key: String,
    pub title: String,
}
pub enum Icon {
    Raw(Variant),
    Name(String),
}
impl Icon {
    pub fn decode(self) -> Option<Pixels> {
        match self {
            Self::Name(name) => {
                let path = if name.starts_with("file:") || name.starts_with('/') {
                    preview::local_path(&name)?.to_str()?.to_owned()
                } else {
                    name
                };
                Pixels::named(&path, "", 80)
            }
            Self::Raw(v) => {
                let w = v.child_value(0).get::<i32>()?;
                let h = v.child_value(1).get::<i32>()?;
                let pitch = v.child_value(2).get::<i32>()?;
                let alpha = v.child_value(3).get::<bool>()?;
                let bits = v.child_value(4).get::<i32>()?;
                let channels = v.child_value(5).get::<i32>()?;
                if bits != 8 || channels != if alpha { 4 } else { 3 } {
                    return None;
                }
                let data = v.child_value(6);
                Pixels::rgba(w, h, pitch, channels, data.fixed_array::<u8>().ok()?)
            }
        }
    }
}

pub struct Data {
    pub app: String,
    pub title: String,
    pub body: String,
    pub urgent: bool,
    pub default: bool,
    pub actions: Vec<Action>,
    pub screenshot: bool,
    pub saved: Option<std::path::PathBuf>,
    icon: Option<Icon>,
    preview: Option<Preview>,
    retained: usize,
    pub value: Option<i32>,
}

fn clean(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|&c| c == '\n' || !c.is_control())
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}
fn body(value: &str) -> String {
    let raw = clean(value, 4096);
    let mut plain = if raw.contains(['<', '&']) {
        pangocairo::pango::parse_markup(&raw, '\0')
            .map(|(_, text, _)| text.to_string())
            .unwrap_or(raw)
    } else {
        raw
    };
    // Cap paragraph count as well as bytes. Wrapping is further constrained by the layout.
    if let Some((index, _)) = plain.match_indices('\n').nth(4) {
        plain.truncate(index);
        plain.push('…');
    }
    plain
}
impl Data {
    pub fn large_attachment(&self) -> bool {
        self.retained >= 1024 * 1024
    }

    pub fn take_media(&mut self) -> (Option<Icon>, Option<Preview>) {
        self.retained = 0;
        (self.icon.take(), self.preview.take())
    }

    pub fn read(args: &Variant) -> Option<(u32, Self)> {
        if args.type_().as_str() != "(susssasa{sv}i)" || args.size() > MAX_MESSAGE {
            return None;
        }
        let string = |i, cap| clean(args.child_value(i).str().unwrap_or_default(), cap);
        let id = args.child_value(1).get::<u32>()?;
        let app = string(0, 80);
        let mut title = string(3, 300).replace('\n', " ");
        if title.is_empty() {
            title = if app.is_empty() {
                "Notification".into()
            } else {
                app.clone()
            };
        }
        let body = body(args.child_value(4).str()?);
        let mut actions = vec![];
        let mut default = false;
        let items = args.child_value(5);
        for i in (0..items.n_children().saturating_sub(1).min(128)).step_by(2) {
            let key = items.child_value(i).get::<String>()?;
            let title = clean(items.child_value(i + 1).str()?, 80).replace('\n', " ");
            if key == "default" {
                default = true;
            } else if !key.is_empty() && key.len() <= 256 && !title.is_empty() && actions.len() < 6
            {
                actions.push(Action { key, title });
            }
        }
        let hints = VariantDict::new(Some(&args.child_value(6)));
        let urgent = hints.lookup::<u8>("urgency").ok().flatten() == Some(2);
        let value = hints
            .lookup::<i32>("value")
            .ok()
            .flatten()
            .filter(|v| (0..=100).contains(v));
        let raw = |key: &str, limit: usize| {
            hints
                .lookup_value(key, None)
                .filter(|v| v.type_().as_str() == "(iiibiiay)" && v.size() <= limit + 64)
        };
        let path = ["image-path", "image_path"]
            .into_iter()
            .find_map(|key| hints.lookup::<String>(key).ok().flatten())
            .filter(|s| !s.is_empty() && s.len() <= 4096);
        let preview = ["image-data", "image_data"]
            .into_iter()
            .find_map(|key| raw(key, preview::MAX_BYTES))
            .map(Preview::Raw)
            .or_else(|| {
                path.as_deref()
                    .and_then(preview::local_path)
                    .map(Preview::File)
            });
        let icon = Some(string(2, 4096))
            .filter(|s| !s.is_empty())
            .map(Icon::Name)
            .or_else(|| raw("icon_data", 1024 * 1024).map(Icon::Raw))
            .or_else(|| path.filter(|s| !s.contains(['/', ':'])).map(Icon::Name))
            .or_else(|| {
                hints
                    .lookup::<String>("desktop-entry")
                    .ok()
                    .flatten()
                    .filter(|s| s.len() <= 4096 && !s.is_empty())
                    .map(Icon::Name)
            });
        // A child variant can retain the entire serialized D-Bus message.
        let retained =
            if matches!(preview, Some(Preview::Raw(_))) || matches!(icon, Some(Icon::Raw(_))) {
                args.size()
            } else {
                0
            };
        let screenshot = hints.lookup::<bool>("x-picklede-screenshot").ok().flatten() == Some(true);
        let saved = match &preview {
            Some(Preview::File(path))
                if screenshot
                    && app == "PickleDE"
                    && default
                    && {
                        let keys = actions.iter().map(|a| a.key.as_str());
                        keys.clone().eq(["copy", "open", "folder"])
                            || keys.clone().eq(["copy", "open", "markup", "folder"])
                            || keys.eq(["copy", "open", "markup", "folder", "trash"])
                    }
                    && crate::screenshot::valid_path(path, &body) =>
            {
                Some(path.clone())
            }
            _ => None,
        };
        Some((
            id,
            Self {
                app,
                title,
                body,
                urgent,
                default,
                actions,
                screenshot,
                saved,
                icon,
                preview,
                retained,
                value,
            },
        ))
    }
}

pub struct Notice {
    pub id: u32,
    pub revision: u64,
    pub data: Data,
    pub image: Option<cairo::ImageSurface>,
    pub preview: Option<cairo::ImageSurface>,
    pub deadline: Option<Instant>,
    pub remaining: Option<Duration>,
    pub visible: bool,
}
impl Notice {
    pub fn show(&mut self, timeout: u64, now: Instant) {
        if !self.visible {
            self.visible = true;
            let timeout = if self.data.saved.is_some() {
                10000
            } else {
                timeout
            };
            self.deadline = (timeout != 0).then(|| now + Duration::from_millis(timeout));
        }
    }
    pub fn hover(&mut self, inside: bool, now: Instant) {
        if self.data.saved.is_none() || !self.visible {
            return;
        }
        if inside {
            if let Some(end) = self.deadline.take() {
                self.remaining = Some(end.saturating_duration_since(now));
            }
        } else if let Some(left) = self.remaining.take() {
            self.deadline = Some(now + left);
        }
    }
    pub fn hide(&mut self) {
        self.remaining = None;
        self.visible = false;
        self.deadline = None;
    }
}

#[derive(Default)]
pub struct Queue {
    items: VecDeque<Notice>,
    next: u32,
    revision: u64,
}
impl Queue {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn push(&mut self, replace: u32, mut data: Data) -> (u32, Option<u32>) {
        self.revision = self.revision.wrapping_add(1);
        let previous = self.items.iter().position(|item| item.id == replace);
        // Bound the raw backlog even when two decoders are busy. Keep text and controls.
        if data.retained > 0
            && data.retained
                + self
                    .items
                    .iter()
                    .filter(|n| n.id != replace)
                    .map(|n| n.data.retained)
                    .sum::<usize>()
                > 2 * MAX_MESSAGE
        {
            if matches!(data.preview, Some(Preview::Raw(_))) {
                data.preview = None;
            }
            if matches!(data.icon, Some(Icon::Raw(_))) {
                data.icon = None;
            }
            data.retained = 0;
        }
        let id = if previous.is_some() {
            replace
        } else {
            loop {
                self.next = self.next.wrapping_add(1).max(1);
                if self.get(self.next).is_none() {
                    break self.next;
                }
            }
        };
        let item = Notice {
            id,
            data,
            image: None,
            preview: None,
            visible: false,
            deadline: None,
            remaining: None,
            revision: self.revision,
        };
        let mut dropped = None;
        if let Some(index) = previous {
            self.items[index] = item;
        } else {
            if self.items.len() >= CAPACITY {
                dropped = self.items.pop_front().map(|row| row.id);
            }
            self.items.push_back(item);
        }
        (id, dropped)
    }

    pub fn get(&self, id: u32) -> Option<&Notice> {
        self.items.iter().find(|n| n.id == id)
    }
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Notice> {
        self.items.iter_mut()
    }
    pub fn remove(&mut self, id: u32) -> bool {
        self.items
            .iter()
            .position(|n| n.id == id)
            .and_then(|index| self.items.remove(index))
            .is_some()
    }
    pub fn next_deadline(&self) -> Option<Instant> {
        self.items.iter().filter_map(|n| n.deadline).min()
    }
    pub fn expire(&mut self, now: Instant) -> Vec<u32> {
        let mut ids = vec![];
        self.items.retain(|n| {
            if n.deadline.is_some_and(|t| t <= now) {
                ids.push(n.id);
                false
            } else {
                true
            }
        });
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::variant::ToVariant;
    use std::collections::HashMap;
    pub fn sample(requested: i32) -> Data {
        let hints = HashMap::from([("urgency", 2u8.to_variant()), ("value", 73i32.to_variant())]);
        let params = (
            "Example",
            0u32,
            "",
            "Reminder",
            "<b>Build</b> done",
            vec!["default", "Open", "mute", "Mute", "unpaired"],
            hints,
            requested,
        )
            .to_variant();
        Data::read(&params).unwrap().1
    }
    #[test]
    fn saved_screenshot_pauses_only_its_remaining_time() {
        let now = Instant::now();
        let mut queue = Queue::default();
        let mut data = sample(0);
        data.saved = Some("capture.png".into());
        let (id, _) = queue.push(0, data);
        let item = queue.items.front_mut().unwrap();
        item.show(3000, now);
        assert_eq!(item.deadline, Some(now + Duration::from_secs(10)));
        item.hover(true, now + Duration::from_secs(3));
        item.hover(true, now + Duration::from_secs(15));
        assert_eq!(item.deadline, None);
        item.hover(false, now + Duration::from_secs(18));
        assert_eq!(item.deadline, Some(now + Duration::from_secs(25)));
        assert!(queue.expire(now + Duration::from_secs(24)).is_empty());
        assert_eq!(queue.expire(now + Duration::from_secs(25)), vec![id]);
    }

    #[test]
    fn replacement_resets_timeout_and_keeps_id() {
        let now = Instant::now();
        let mut queue = Queue::default();
        let (id, _) = queue.push(0, sample(0));
        assert_ne!(id, 0);
        let item = queue.items.front_mut().unwrap();
        assert!(item.data.default && item.data.urgent);
        assert_eq!(item.data.actions[0].key, "mute");
        assert_eq!(item.data.value, Some(73));
        assert_eq!(item.data.body, "Build done");
        item.show(5000, now);
        assert_eq!(queue.next_deadline(), Some(now + Duration::from_secs(5)));
        assert!(queue.expire(now + Duration::from_secs(4)).is_empty());
        assert_eq!(queue.push(id, sample(7)), (id, None));
        queue
            .items
            .front_mut()
            .unwrap()
            .show(3000, now + Duration::from_secs(4));
        assert_eq!(queue.expire(now + Duration::from_secs(7)), vec![id]);
        assert!(queue.get(id).is_none());
    }
    #[test]
    fn until_dismissed_and_bounded_backlog() {
        let mut queue = Queue::default();
        let (id, _) = queue.push(0, sample(1));
        queue.items.front_mut().unwrap().show(0, Instant::now());
        assert!(queue.next_deadline().is_none());
        for _ in 1..CAPACITY {
            assert!(queue.push(0, sample(0)).1.is_none());
        }
        assert_eq!(queue.push(0, sample(0)).1, Some(id));
        assert!(!queue.remove(id));
        assert_eq!(queue.items.len(), CAPACITY);
    }
    #[test]
    fn invalid_image_stride_is_rejected() {
        let malformed = (640, 480, 0, true, 8, 4, vec![0u8; 12]).to_variant();
        assert!(Icon::Raw(malformed).decode().is_none());
    }

    fn attachment(icon: &str, key: &str, hint: Variant) -> Data {
        let args = (
            "Example",
            0u32,
            icon,
            "Title",
            "Body",
            Vec::<String>::new(),
            HashMap::from([(key, hint)]),
            -1,
        )
            .to_variant();
        Data::read(&args).unwrap().1
    }

    #[test]
    fn image_hints_are_separate_from_application_identity() {
        let raw = (2, 1, 6, false, 8, 3, vec![0u8; 6]).to_variant();
        for key in ["image-data", "image_data"] {
            let mut data = attachment("example-icon", key, raw.clone());
            let (icon, preview) = data.take_media();
            assert!(matches!(icon, Some(Icon::Name(s)) if s == "example-icon"));
            assert!(matches!(preview, Some(Preview::Raw(_))));
            assert_eq!(data.retained, 0);
            assert!(matches!(data.take_media(), (None, None)));
        }
        for key in ["image-path", "image_path"] {
            let data = attachment("example-icon", key, "file:///tmp/photo.png".to_variant());
            assert!(matches!(data.icon, Some(Icon::Name(s)) if s == "example-icon"));
            assert!(
                matches!(data.preview, Some(Preview::File(p)) if p == std::path::Path::new("/tmp/photo.png"))
            );
            let data = attachment("", key, "https://invalid/image.png".to_variant());
            assert!(data.icon.is_none() && data.preview.is_none());
        }
        let data = attachment("", "icon_data", raw);
        assert!(matches!(data.icon, Some(Icon::Raw(_))) && data.preview.is_none());
        let data = attachment("", "image-path", "dialog-information".to_variant());
        assert!(matches!(data.icon, Some(Icon::Name(_))) && data.preview.is_none());
    }

    #[test]
    fn only_large_inline_media_requests_reclamation() {
        let mut data = attachment("", "image-path", "file:///tmp/photo.png".to_variant());
        assert!(!data.large_attachment());
        data.retained = 1024 * 1024 - 1;
        assert!(!data.large_attachment());
        data.retained += 1;
        assert!(data.large_attachment());
        data.take_media();
        assert!(!data.large_attachment());
    }

    #[test]
    fn raw_backlog_keeps_text_and_releases_its_budget_on_replacement() {
        let image = || {
            let mut data = attachment(
                "example",
                "image-data",
                (1, 1, 3, false, 8, 3, vec![0u8; 3]).to_variant(),
            );
            data.retained = MAX_MESSAGE;
            data
        };
        let mut queue = Queue::default();
        let (first, _) = queue.push(0, image());
        queue.push(0, image());
        let (third, _) = queue.push(0, image());
        let item = &queue.get(third).unwrap().data;
        assert!(item.preview.is_none() && item.icon.is_some());
        assert_eq!(item.title, "Title");
        queue.push(first, sample(0));
        queue.push(third, image());
        assert!(queue.get(third).unwrap().data.preview.is_some());
    }
}
