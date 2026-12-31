#[path = "../../application.rs"]
mod application;
mod browser;
mod controls;
mod export;
mod local;
mod shapes;

use gtk::{cairo::ImageSurface, gdk, gio, glib, prelude::*};
use picklede_pic::{Size, Stamp, decode};
use shapes::{Layout, MAX_EDITS, MAX_POINTS, Mark, Point, Tool, View};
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
    format: image::ImageFormat,
    size: Size,
    pixels: ImageSurface,
    marks: Vec<Mark>,
    redo: Vec<Mark>,
    undo_limit: usize,
    undo_floor: usize,
    zoom: Option<f64>,
    pan: Point,
}

fn undo_limit(options: &serde_json::Value) -> usize {
    options["pic_undo"]
        .as_u64()
        .filter(|n| (1..=MAX_EDITS as u64).contains(n))
        .map_or(MAX_EDITS, |n| n as usize)
}

impl Document {
    fn step(&mut self, forward: bool) -> bool {
        let (source, target) = if forward {
            (&mut self.redo, &mut self.marks)
        } else if self.marks.len() > self.undo_floor {
            (&mut self.marks, &mut self.redo)
        } else {
            return false;
        };
        let Some(op) = source.pop() else {
            return false;
        };
        let geometry = matches!(op.tool, Tool::Crop | Tool::Rotate);
        target.push(op);
        if geometry {
            self.reset_view();
        }
        true
    }

    fn layout(&self) -> Layout {
        Layout::after(self.size, &self.marks)
    }

    fn view(&self, canvas: &gtk::DrawingArea) -> View {
        self.layout()
            .view((canvas.width(), canvas.height()), self.zoom, self.pan)
    }

    fn reset_view(&mut self) {
        self.zoom = None;
        self.pan = (0., 0.);
    }

    fn push(&mut self, mark: Mark) -> bool {
        if !mark.valid() {
            return true;
        }
        if self.marks.len() >= MAX_EDITS
            || self.marks.iter().map(|m| m.points.len()).sum::<usize>() + mark.points.len()
                > MAX_POINTS
        {
            return false;
        }
        if matches!(mark.tool, Tool::Crop | Tool::Rotate) {
            self.reset_view();
        }
        self.marks.push(mark);
        // Older marks still render and export. A new branch cannot make them undoable again.
        self.undo_floor = self
            .undo_floor
            .max(self.marks.len().saturating_sub(self.undo_limit));
        self.redo.clear();
        true
    }
}

struct Viewer {
    window: gtk::ApplicationWindow,
    canvas: gtk::DrawingArea,
    message: gtk::Label,
    last_caption: RefCell<String>,
    notice: gtk::Label,
    header: gtk::Box,
    title: gtk::Label,
    exported: Cell<bool>,
    _monitor: application::PaletteWatch,
    image: RefCell<Option<Document>>,
    queue: browser::Queue,
    gesture: Cell<Option<(Point, Point)>>,
    draft: RefCell<Option<Mark>>,
    tool: Cell<Tool>,
    width: Cell<f64>,
    color: Cell<[u8; 3]>,
    text: gtk::Entry,
    edit_bar: gtk::ScrolledWindow,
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
        window.add_css_class("pickle");
        let monitor = application::style(
            &window,
            "window.pickle .canvas { background-color: @base; }",
        );
        let canvas = gtk::DrawingArea::builder()
            .vexpand(true)
            .hexpand(true)
            .build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        canvas.add_css_class("canvas");
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        let handle = gtk::WindowHandle::new();
        handle.set_child(Some(&header));
        // A wide toolbar must not set the canvas minimum during a resize or fullscreen exit.
        let header_view = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .kinetic_scrolling(false)
            .child(&handle)
            .build();
        column.append(&header_view);
        let message = gtk::Label::new(Some("Open an image with Ctrl+O"));
        message.add_css_class("status");
        message.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let edit_bar = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        edit_bar.set_visible(markup);
        column.append(&edit_bar);
        let area = gtk::Overlay::new();
        area.set_child(Some(&canvas));
        let notice = gtk::Label::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .justify(gtk::Justification::Center)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(58)
            .margin_start(24)
            .margin_end(24)
            .visible(false)
            .build();
        area.add_overlay(&notice);
        column.append(&area);
        column.append(&message);
        window.set_child(Some(&column));
        let viewer = Rc::new(Self {
            window,
            canvas,
            message,
            last_caption: RefCell::default(),
            notice,
            header,
            title: gtk::Label::builder()
                .hexpand(true)
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::Middle)
                .label("Pickle Pic")
                .build(),
            exported: Cell::new(false),
            _monitor: monitor,
            image: RefCell::default(),
            queue: browser::Queue::default(),
            gesture: Cell::default(),
            draft: RefCell::default(),
            tool: Cell::default(),
            width: Cell::new(6.),
            color: Cell::new([240, 147, 43]),
            text: gtk::Entry::builder()
                .placeholder_text("Annotation")
                .width_chars(8)
                .max_width_chars(24)
                .max_length(256)
                .build(),
            edit_bar,
            markup: Cell::new(markup),
            copying: Cell::default(),
            cancel: RefCell::default(),
        });
        viewer.controls();
        if markup {
            viewer.edit_controls();
        }
        viewer.connect();
        viewer
    }

    fn open(self: &Rc<Self>, path: PathBuf) {
        let absolute = std::path::absolute(&path).unwrap_or(path);
        self.queue.reset(&absolute);
        self.load(absolute, None);
    }

    fn load(self: &Rc<Self>, path: PathBuf, refine: Option<Size>) {
        if refine.is_none() {
            self.draft.take();
            self.gesture.set(None);
            self.queue.replacing.set(true);
            self.canvas.set_sensitive(false);
            self.notice.set_visible(false);
            self.message.set_text("Opening image…");
        }
        self.queue
            .pending
            .replace(Some(browser::Request { path, refine }));
        self.cancel.borrow().store(true, Ordering::Relaxed);
        self.start_load();
    }

    fn start_load(self: &Rc<Self>) {
        let size = (self.canvas.width(), self.canvas.height());
        // The first Wayland configure can tile the window far beyond its default size.
        // Leave the latest request queued until the canvas has an allocation.
        if self.queue.busy.get() || size.0 <= 0 || size.1 <= 0 {
            return;
        }
        let Some(browser::Request { path, refine }) = self.queue.pending.take() else {
            return;
        };
        let bound = refine.unwrap_or_else(|| {
            // When tiled across the display only the bars separate a screenshot
            // from actual size. Bound the extra area and let Cairo scale just once.
            let screen = self
                .window
                .surface()
                .and_then(|s| s.display().monitor_at_surface(&s))
                .map(|m| m.geometry());
            if let Some(rect) = screen {
                let extra = rect.height() - size.1;
                if rect.width() == size.0
                    && (1..=180).contains(&extra)
                    && extra <= size.1 / 5
                    && i64::from(extra) * i64::from(size.0) <= 640 * 1024
                {
                    return (size.0, rect.height());
                }
            }
            size
        });
        let refine = refine.is_some();
        self.queue.busy.set(true);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel
            .replace(cancel.clone())
            .store(true, Ordering::Relaxed);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let requested = path.clone();
            let ticket = cancel.clone();
            let result =
                gio::spawn_blocking(move || decode(&requested, Some(bound), &ticket)).await;
            let Some(viewer) = weak.upgrade() else { return };
            viewer.queue.busy.set(false);
            if cancel.load(Ordering::Relaxed) {
                viewer.start_load();
                return;
            }
            viewer.release_pixels();
            if !refine {
                viewer.queue.replacing.set(false);
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .replace(char::is_control, "�");
                viewer.title.set_text(&name);
                viewer.title.set_tooltip_text(Some(&name));
                viewer
                    .window
                    .set_title(Some(&format!("{name} — Pickle Pic")));
                viewer.canvas.set_sensitive(true);
                viewer.canvas.grab_focus();
            }
            match result.unwrap_or_else(|_| Err("Image loader stopped".into())) {
                Ok(frame) if refine => {
                    if let Some(doc) = viewer.image.borrow_mut().as_mut()
                        && doc.path == path
                    {
                        if frame.stamp == doc.stamp && frame.size == doc.size {
                            doc.pixels = frame.pixels.into_inner();
                            viewer.canvas.queue_draw();
                        } else {
                            viewer
                                .message
                                .set_text("The file changed. Reopen it to see the new image.");
                        }
                    }
                }
                Ok(frame) => {
                    viewer.exported.set(false);
                    viewer.image.replace(Some(Document {
                        path,
                        stamp: frame.stamp,
                        format: frame.format,
                        size: frame.size,
                        pixels: frame.pixels.into_inner(),
                        marks: Vec::new(),
                        redo: Vec::new(),
                        undo_floor: 0,
                        undo_limit: undo_limit(
                            &application::options(
                                &glib::user_config_dir().join("picklede/desktop.json"),
                            )
                            .unwrap_or_default(),
                        ),
                        zoom: None,
                        pan: (0., 0.),
                    }));
                    viewer.caption();
                    viewer.sharpen();
                }
                Err(error) if !refine => {
                    // A failed sibling must never leave Copy or Trash targeting the last frame.
                    viewer.image.take();
                    viewer.canvas.queue_draw();
                    viewer.notice.set_text(&format!(
                        "Could not open {}\n\n{error}\n\n←  Previous image     Next image  →\nCtrl+O  Open another file",
                        viewer.title.text()
                    ));
                    viewer.notice.set_visible(true);
                    viewer.message.set_text("Image unavailable");
                }
                Err(error) => viewer.message.set_text(&error),
            }
        });
    }

    fn toggle_markup(self: &Rc<Self>) {
        let on = !self.markup.get();
        self.markup.set(on);
        if on && self.edit_bar.child().is_none() {
            self.edit_controls();
        }
        self.edit_bar
            .set_visible(on && !self.window.is_fullscreen());
        self.draft.take();
        self.gesture.set(None);
        self.canvas
            .set_cursor_from_name(Some(if on { "crosshair" } else { "grab" }));
        self.canvas.grab_focus();
        self.canvas.queue_draw();
    }

    fn edit_controls(self: &Rc<Self>) {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        bar.add_css_class("bar");
        self.edit_bar.set_child(Some(&bar));
        let tools = gtk::DropDown::from_strings(&Tool::TOOLS.map(Tool::name));
        tools.set_tooltip_text(Some("Drawing tool"));
        tools.update_property(&[gtk::accessible::Property::Label("Drawing tool")]);
        tools.connect_selected_notify(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            move |menu| {
                let Some(&tool) = Tool::TOOLS.get(menu.selected() as usize) else {
                    return;
                };
                viewer.tool.set(tool);
                viewer.text.set_visible(tool == Tool::Text);
                if tool == Tool::Text {
                    viewer.text.grab_focus();
                } else {
                    viewer.canvas.grab_focus();
                }
                viewer.message.set_text(match tool {
                    Tool::Redact => {
                        "Opaque black • Drag to hide content. Only exported PNGs are redacted."
                    }
                    Tool::Eraser => "Erase annotations • To remove an opaque redaction, use Undo.",
                    Tool::Text => {
                        "Type in the annotation box and click on the image to place text."
                    }
                    Tool::Crop => "Drag to crop the image. Undo restores the previous bounds.",
                    _ => "Drag on the image to draw • Ctrl+Z to undo • Ctrl+C to copy",
                });
            }
        ));
        bar.append(&tools);
        self.text.set_visible(false);
        self.text
            .set_tooltip_text(Some("Text to place on the image"));
        self.text.connect_activate(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            move |_| {
                viewer.canvas.grab_focus();
            }
        ));
        bar.append(&self.text);
        let dialog = gtk::ColorDialog::builder()
            .with_alpha(false)
            .title("Stroke color")
            .build();
        let color = gtk::ColorDialogButton::new(Some(dialog));
        color.set_tooltip_text(Some("Stroke color"));
        color.set_rgba(&gdk::RGBA::new(240. / 255., 147. / 255., 43. / 255., 1.));
        color.connect_rgba_notify(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            move |color| {
                let c = color.rgba();
                viewer
                    .color
                    .set([c.red(), c.green(), c.blue()].map(|n| (n * 255.).round() as u8));
            }
        ));
        bar.append(&color);
        let width = gtk::SpinButton::with_range(1., 64., 1.);
        width.set_value(self.width.get());
        width.set_tooltip_text(Some("Line width in image pixels"));
        width.update_property(&[gtk::accessible::Property::Label("Line width in pixels")]);
        width.connect_value_changed(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            move |control| viewer.width.set(control.value())
        ));
        bar.append(&width);
        let unit = gtk::Label::new(Some("px"));
        unit.set_visible(self.canvas.width() >= 410);
        bar.append(&unit);
        self.canvas
            .connect_resize(move |_, w, _| unit.set_visible(w >= 410));
        for (icon, hint, forward) in [
            ("edit-undo-symbolic", "Undo  Ctrl+Z", false),
            ("edit-redo-symbolic", "Redo  Ctrl+Y", true),
        ] {
            let button = application::button(icon, hint);
            button.connect_clicked(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_| viewer.history(forward)
            ));
            bar.append(&button);
        }
    }

    fn history(self: &Rc<Self>, forward: bool) {
        if self.queue.replacing.get() {
            return;
        }
        self.queue.keep_current();
        self.draft.take();
        self.gesture.set(None);
        if self
            .image
            .borrow_mut()
            .as_mut()
            .is_some_and(|doc| doc.step(forward))
        {
            self.exported.set(false);
        }
        self.caption();
        self.sharpen();
    }

    fn caption(self: &Rc<Self>) {
        self.canvas.queue_draw();
        // Wait for a pause in editing, undo or zoom before releasing render scratch space.
        self.release_pixels();
        if let Some(doc) = self.image.borrow().as_ref() {
            let (w, h) = doc.layout().output();
            let total = self.queue.files.borrow().len();
            let position = if total > 1 {
                format!("{} / {total}    ·    ", self.queue.cursor.get() + 1)
            } else {
                String::new()
            };
            let count = doc.marks.len();
            let label = if count == 1 { "edit" } else { "edits" };
            let caption = format!(
                "{position}{w} × {h}    ·    {:.0}%    ·    {count} {label}",
                doc.view(&self.canvas).scale * 100.
            );
            self.message.set_text(&caption);
            self.last_caption.replace(caption);
        }
    }

    fn edit(self: &Rc<Self>, mark: Mark) {
        if self.queue.replacing.get() {
            return;
        }
        let geometry = matches!(mark.tool, Tool::Crop | Tool::Rotate);
        self.exported.set(false);
        if self
            .image
            .borrow_mut()
            .as_mut()
            .is_some_and(|d| !d.push(mark))
        {
            self.message
                .set_text("Edit limit reached. Save a new PNG before continuing.");
            self.canvas.queue_draw();
        } else {
            self.caption();
            if geometry {
                self.sharpen();
            }
        }
    }

    fn move_pointer(&self, dx: f64, dy: f64) {
        let Some((start, pan)) = self.gesture.get() else {
            return;
        };
        if let Some(doc) = self.image.borrow_mut().as_mut() {
            if let Some(mark) = self.draft.borrow_mut().as_mut() {
                mark.update(
                    doc.view(&self.canvas)
                        .image_point((start.0 + dx, start.1 + dy)),
                );
            } else {
                doc.pan = (pan.0 + dx, pan.1 + dy);
                doc.pan = doc.view(&self.canvas).pan;
            }
            self.canvas.queue_draw();
        }
    }

    fn drag_controls(self: &Rc<Self>) {
        self.canvas.set_focusable(true);
        self.canvas.set_cursor_from_name(Some(if self.markup.get() {
            "crosshair"
        } else {
            "grab"
        }));
        for button in [1, 2] {
            let drag = gtk::GestureDrag::new();
            drag.set_button(button);
            drag.connect_drag_begin(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_, x, y| {
                    viewer.canvas.grab_focus();
                    let image = viewer.image.borrow();
                    let Some(doc) = image.as_ref() else { return };
                    let view = doc.view(&viewer.canvas);
                    viewer.queue.keep_current();
                    viewer.gesture.set(Some(((x, y), view.pan)));
                    if button == 1 && viewer.markup.get() {
                        let mut mark = Mark::new(
                            viewer.tool.get(),
                            view.image_point((x, y)),
                            viewer.width.get(),
                            viewer.color.get(),
                        );
                        if mark.tool == Tool::Text {
                            mark.text = viewer.text.text().to_string();
                        }
                        viewer.draft.replace(Some(mark));
                    }
                }
            ));
            drag.connect_drag_update(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_, dx, dy| viewer.move_pointer(dx, dy)
            ));
            drag.connect_cancel(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_, _| {
                    viewer.draft.take();
                    viewer.gesture.set(None);
                    viewer.canvas.queue_draw();
                }
            ));
            drag.connect_drag_end(glib::clone!(
                #[weak(rename_to=viewer)]
                self,
                move |_, dx, dy| {
                    viewer.move_pointer(dx, dy);
                    viewer.gesture.set(None);
                    if let Some(mark) = viewer.draft.take() {
                        viewer.edit(mark);
                    } else {
                        viewer.release_pixels();
                    }
                }
            ));
            self.canvas.add_controller(drag);
        }
    }

    fn connect(self: &Rc<Self>) {
        self.canvas.connect_resize(glib::clone!(
            #[weak(rename_to=viewer)]
            self,
            move |_, _, _| {
                viewer.start_load();
                viewer.sharpen();
                // Fit follows the available height. Preserve any tips, errors or export status.
                if !viewer.queue.replacing.get()
                    && viewer.message.text().as_str() == viewer.last_caption.borrow().as_str()
                {
                    viewer.caption();
                } else {
                    viewer.release_pixels();
                }
            }
        ));
        self.canvas.set_draw_func(glib::clone!(
            #[weak(rename_to = viewer)]
            self,
            move |canvas, cr, _, _| {
                if let Some(doc) = viewer.image.borrow().as_ref() {
                    let view = doc.view(canvas);
                    if let Err(error) = view.paint(
                        cr,
                        doc.size,
                        &doc.pixels,
                        &doc.marks,
                        viewer.draft.borrow().as_ref(),
                    ) {
                        viewer.message.set_text(&error.to_string());
                    }
                }
            }
        ));
        self.drag_controls();
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = viewer)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| viewer.command(key, state)
        ));
        self.window.add_controller(keys);
    }

    fn export(self: &Rc<Self>, destination: Option<PathBuf>) {
        if self.queue.replacing.get() {
            return;
        }
        if self.gesture.get().is_some() {
            self.message
                .set_text("Finish the current stroke before exporting");
            return;
        }
        let image = self.image.borrow();
        let Some(doc) = image.as_ref() else { return };
        if self.copying.replace(true) {
            return;
        }
        let (path, stamp, marks) = (doc.path.clone(), doc.stamp, doc.marks.clone());
        let weak = Rc::downgrade(self);
        let save = destination.is_some();
        self.window.set_sensitive(false);
        self.message
            .set_text(if save { "Saving…" } else { "Copying…" });
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                export::flatten(&path, stamp, &marks).and_then(|png| match destination {
                    Some(out) => export::save(&out, &png),
                    None => export::copy(&png),
                })
            })
            .await
            .unwrap_or_else(|_| Err("Image export stopped".into()));
            if let Some(viewer) = weak.upgrade() {
                viewer.copying.set(false);
                viewer.release_pixels();
                viewer.window.set_sensitive(true);
                viewer.canvas.grab_focus();
                match result {
                    Ok(()) => {
                        viewer.exported.set(true);
                        viewer.message.set_text(if save {
                            "Saved a new PNG"
                        } else {
                            "Image copied"
                        });
                    }
                    Err(error) => viewer.message.set_text(&error),
                }
            }
        });
    }
}

fn main() -> glib::ExitCode {
    // glibc can raise its dynamic mmap threshold after the first large image. Subsequent
    // decoding then holds multi-megabyte temporary buffers in the worker arena after zoom.
    #[cfg(target_env = "gnu")]
    if std::env::var_os("GLIBC_TUNABLES").is_none()
        && !std::env::vars_os().any(|(key, _)| key.as_encoded_bytes().starts_with(b"MALLOC_"))
    {
        // SAFETY: configure only this viewer, before GTK or worker threads start.
        // An unsupported allocation policy can be ignored without affecting decoding.
        unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
        }
    }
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

#[test]
fn undo_keeps_applied_marks_and_never_reopens_the_old_branch() {
    use serde_json::json;
    assert_eq!(undo_limit(&json!({})), 1024);
    assert_eq!(undo_limit(&json!({"pic_undo":1025})), 1024);
    let file = tempfile::NamedTempFile::new().unwrap();
    let mut doc = Document {
        path: file.path().into(),
        stamp: file.as_file().metadata().unwrap().into(),
        format: image::ImageFormat::Png,
        size: (2, 3),
        pixels: ImageSurface::create(gtk::cairo::Format::ARgb32, 2, 3).unwrap(),
        marks: vec![],
        redo: vec![],
        undo_floor: 0,
        undo_limit: undo_limit(&json!({"pic_undo":2})),
        zoom: None,
        pan: (0., 0.),
    };
    let rotate = || Mark::new(Tool::Rotate, (0., 0.), 1., [0; 3]);
    let pixels = doc.pixels.to_raw_none();
    for _ in 0..3 {
        assert!(doc.push(rotate()));
    }
    assert!(doc.step(false) && doc.step(false));
    assert!(!doc.step(false));
    assert_eq!(doc.marks.len(), 1);
    assert!(doc.step(true));
    assert!(doc.push(rotate()));
    assert!(!doc.step(true));
    assert!(doc.step(false) && doc.step(false));
    assert!(doc.push(rotate()));
    assert!(doc.step(false));
    assert!(!doc.step(false));
    assert_eq!(doc.marks.len(), 1);
    assert_eq!(doc.pixels.to_raw_none(), pixels);
    for _ in 1..1024 {
        assert!(doc.push(rotate()));
    }
    assert!(!doc.push(rotate()));
}
