mod export;
mod shapes;

use gtk::{cairo::ImageSurface, gdk, gio, glib, prelude::*};
use picklede_pic::{Size, Stamp, decode};
use shapes::{Mark, Point, View};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const APP_ID: &str = "org.picklede.Pic";

struct Document {
    path: PathBuf,
    stamp: Stamp,
    size: Size,
    pixels: ImageSurface,
    marks: Vec<Mark>,
}

struct Viewer {
    window: gtk::ApplicationWindow,
    canvas: gtk::DrawingArea,
    message: gtk::Label,
    image: RefCell<Option<Document>>,
    gesture: Cell<Option<Point>>,
    markup: Cell<bool>,
    copying: Cell<bool>,
    cancel: RefCell<Arc<AtomicBool>>,
}

impl Viewer {
    fn build(app: &gtk::Application, markup: bool) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title("Pickle Pic")
            .default_width(960)
            .default_height(640)
            .decorated(false)
            .build();
        let canvas = gtk::DrawingArea::builder()
            .vexpand(true)
            .hexpand(true)
            .build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let message = gtk::Label::new(Some("Opening image…"));
        message.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        column.append(&canvas);
        column.append(&message);
        window.set_child(Some(&column));
        let viewer = Rc::new(Self {
            window,
            canvas,
            message,
            image: RefCell::default(),
            gesture: Cell::default(),
            markup: Cell::new(markup),
            copying: Cell::default(),
            cancel: RefCell::default(),
        });
        viewer.connect();
        viewer
    }

    fn open(self: &Rc<Self>, path: PathBuf) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel
            .replace(cancel.clone())
            .store(true, Ordering::Relaxed);
        let bound = (self.canvas.width().max(960), self.canvas.height().max(640));
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let requested = path.clone();
            let ticket = cancel.clone();
            let result =
                gio::spawn_blocking(move || decode(&requested, Some(bound), &ticket)).await;
            let Some(viewer) = weak.upgrade().filter(|_| !cancel.load(Ordering::Relaxed)) else {
                return;
            };
            match result.unwrap_or_else(|_| Err("Image loader stopped".into())) {
                Ok(frame) => {
                    viewer.window.set_title(Some(&format!(
                        "{} — Pickle Pic",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    )));
                    viewer.message.set_text(&format!(
                        "{} × {}    Ctrl+C   Copy Image",
                        frame.size.0, frame.size.1
                    ));
                    viewer.image.replace(Some(Document {
                        path,
                        stamp: frame.stamp,
                        size: frame.size,
                        pixels: frame.pixels.into_inner(),
                        marks: Vec::new(),
                    }));
                    viewer.canvas.queue_draw();
                }
                Err(error) => viewer.message.set_text(&error),
            }
        });
    }

    fn connect(self: &Rc<Self>) {
        self.canvas.set_draw_func(glib::clone!(
            #[weak(rename_to = viewer)]
            self,
            move |_, cr, width, height| {
                if let Some(doc) = viewer.image.borrow().as_ref() {
                    let view = View::fit((width, height), doc.size);
                    if let Err(error) = view.paint(cr, doc.size, &doc.pixels, &doc.marks) {
                        viewer.message.set_text(&error.to_string());
                    }
                }
            }
        ));
        let drag = gtk::GestureDrag::new();
        drag.connect_drag_begin(glib::clone!(
            #[weak(rename_to = viewer)]
            self,
            move |_, x, y| viewer.gesture.set(Some((x, y)))
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak(rename_to = viewer)]
            self,
            move |_, dx, dy| {
                let Some(start) = viewer.gesture.take() else {
                    return;
                };
                if let Some(doc) = viewer
                    .image
                    .borrow_mut()
                    .as_mut()
                    .filter(|_| viewer.markup.get())
                {
                    let view = View::fit((viewer.canvas.width(), viewer.canvas.height()), doc.size);
                    doc.marks.push(Mark {
                        from: view.image_point(start),
                        to: view.image_point((start.0 + dx, start.1 + dy)),
                        width: 6.,
                        color: [240, 147, 43],
                    });
                    viewer.canvas.queue_draw();
                }
            }
        ));
        self.canvas.add_controller(drag);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = viewer)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                if state.contains(gdk::ModifierType::CONTROL_MASK) && key == gdk::Key::c {
                    viewer.copy();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            }
        ));
        self.window.add_controller(keys);
    }

    fn copy(self: &Rc<Self>) {
        let image = self.image.borrow();
        let Some(doc) = image.as_ref() else { return };
        if self.copying.replace(true) {
            return;
        }
        let (path, stamp, marks) = (doc.path.clone(), doc.stamp, doc.marks.clone());
        let weak = Rc::downgrade(self);
        self.message.set_text("Copying…");
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                export::flatten(&path, stamp, &marks).and_then(|png| export::copy(&png))
            })
            .await
            .unwrap_or_else(|_| Err("Image export stopped".into()));
            if let Some(viewer) = weak.upgrade() {
                viewer.copying.set(false);
                viewer
                    .message
                    .set_text(result.err().as_deref().unwrap_or("Image copied"));
            }
        });
    }
}

fn main() -> glib::ExitCode {
    glib::set_application_name("Pickle Pic");
    glib::set_prgname(Some(APP_ID));
    let mut args = std::env::args_os().skip(1).peekable();
    let markup = args.next_if(|arg| arg == "--markup").is_some();
    args.next_if(|arg| arg == "--");
    let image = args.next().map(PathBuf::from);
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let current = Rc::new(RefCell::new(None::<Rc<Viewer>>));
    let active = current.clone();
    app.connect_activate(move |app| {
        let viewer = Viewer::build(app, markup);
        viewer.window.present();
        if let Some(path) = image.as_ref() {
            viewer.open(path.clone());
        }
        active.replace(Some(viewer));
    });
    app.connect_shutdown(move |_| {
        if let Some(viewer) = current.take() {
            viewer.cancel.borrow().store(true, Ordering::Relaxed);
        }
    });
    app.run_with_args(&[APP_ID])
}
