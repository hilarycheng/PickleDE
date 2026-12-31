// Resolve only visible app icons after GTK has painted their text.
use crate::menu::{Action, Choice};
use gtk::{gdk, gio, glib, prelude::*};
use std::{cell::RefCell, rc::Rc};

fn identity(item: &gtk::ListItem) -> Option<String> {
    let row = item.item()?.downcast::<glib::BoxedAnyObject>().ok()?;
    match &row.borrow::<Choice>().action {
        Action::Desktop(id) => Some(id.clone()),
        _ => None,
    }
}

async fn texture(id: String, display: gdk::Display, scale: i32) -> Option<gdk::Texture> {
    // The worker does not retain an image, list item or window.
    let name = gio::spawn_blocking(move || {
        gio::DesktopAppInfo::new(&id)?
            .icon()?
            .to_string()
            .map(|v| v.to_string())
    })
    .await
    .ok()??;
    let icon = gio::Icon::for_string(&name).ok()?;
    let theme = gtk::IconTheme::for_display(&display);
    let source = theme
        .lookup_by_gicon(
            &icon,
            27,
            scale,
            gtk::TextDirection::None,
            gtk::IconLookupFlags::empty(),
        )
        .file()?;
    let input = source.read_future(glib::Priority::LOW).await.ok()?;
    let pixbuf =
        gtk::gdk_pixbuf::Pixbuf::from_stream_at_scale_future(&input, 27 * scale, 27 * scale, true)
            .await
            .ok()?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

#[derive(Default)]
struct Load {
    id: Option<String>,
    task: Option<glib::JoinHandle<()>>,
}
impl Load {
    fn cancel(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.id = None;
    }
}

pub fn watch(item: &gtk::ListItem, image: &gtk::Image) {
    let pending = Rc::new(RefCell::new(Load::default()));
    let signal = Rc::new(RefCell::new(None));
    image.connect_map(glib::clone!(
        #[weak]
        item,
        #[strong]
        signal,
        #[strong]
        pending,
        move |image| {
            let Some(clock) = image.frame_clock() else {
                return;
            };
            let handler = clock.connect_after_paint(glib::clone!(
                #[weak]
                image,
                #[weak]
                item,
                #[strong]
                pending,
                move |_| {
                    let mut load = pending.borrow_mut();
                    let Some(scroll) = image.ancestor(gtk::ScrolledWindow::static_type()) else {
                        return;
                    };
                    if !image
                        .compute_bounds(&scroll)
                        .is_some_and(|r| r.y() < scroll.height() as f32 && r.y() + r.height() > 0.)
                    {
                        if load.id.is_some() {
                            load.cancel();
                            image.clear();
                        }
                        return;
                    }
                    let Some(id) = identity(&item) else { return };
                    if load.id.as_ref() == Some(&id) {
                        return;
                    }
                    load.cancel();
                    load.id = Some(id.clone());
                    let scale = image.scale_factor();
                    let display = image.display();
                    let target = image.downgrade();
                    let owner = item.downgrade();
                    load.task = Some(glib::MainContext::default().spawn_local_with_priority(
                        glib::Priority::LOW,
                        async move {
                            if let Some(icon) = texture(id.clone(), display, scale).await
                                && let Some(image) = target.upgrade()
                                && image.is_mapped()
                                && owner.upgrade().as_ref().and_then(identity) == Some(id)
                            {
                                image.set_paintable(Some(&icon));
                            }
                        },
                    ));
                }
            ));
            signal.replace(Some((clock, handler)));
        }
    ));
    item.connect_item_notify(glib::clone!(
        #[strong]
        pending,
        move |_| pending.borrow_mut().cancel()
    ));
    image.connect_unmap(move |image| {
        if let Some((clock, handler)) = signal.take() {
            clock.disconnect(handler);
        }
        pending.borrow_mut().cancel();
        image.clear();
    });
}
