//! Main desktop preferences. All edits stay local until Apply.
use crate::{
    appearance, config, shortcuts, theme,
    ui::{self, Model},
};
use gtk::{cairo, gdk, glib, prelude::*};
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc, time::Instant};

fn number_options(values: &[u32], suffix: &str) -> Vec<(Value, String)> {
    values
        .iter()
        .map(|&n| (json!(n), format!("{n} {suffix}")))
        .collect()
}

fn titlebar(ui: &Model, area: &gtk::Box) -> gtk::DropDown {
    ui.choice(
        area,
        "/title_bar",
        "Title bar",
        "Compact and Thin 3D add controls to tiles, tabs and stacks.",
        &[
            ("standard", "Standard"),
            ("compact", "Compact"),
            ("thin_3d", "Thin 3D"),
        ],
    )
}

pub fn layout(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Window layout",
        "Choose how new windows share an empty workspace.",
    );
    let current = ui.state.borrow();
    let layouts = [
        ("tabbed", "Tabbed"),
        ("stacked", "Stacked"),
        ("horizontal", "Horizontal tiles"),
        ("vertical", "Vertical tiles"),
    ];
    ui.choose(
        area,
        "/default_layout",
        "Default layout",
        "Occupied workspaces keep their current layout.",
        current["default_layout"].clone(),
        layouts
            .iter()
            .map(|(id, name)| (json!(id), name.to_string()))
            .collect(),
    );
    titlebar(ui, area).set_widget_name("title-bar-style");
    ui.number(
        area,
        "/tab_height",
        "Title height",
        "Choose 18 to 48 px. Thin 3D limits the height to 24 px.",
        (current["tab_height"].as_i64().unwrap_or(20) as i32, 18, 48),
    );
    let mut resolutions = vec![(Value::Null, "Automatic · Native".to_string())];
    for (w, h) in [
        (1280, 720),
        (1024, 768),
        (1280, 800),
        (1366, 768),
        (1440, 900),
        (1600, 900),
        (1920, 1080),
        (1920, 1200),
        (2560, 1080),
        (2560, 1440),
        (3440, 1440),
        (3840, 2160),
    ] {
        resolutions.push((json!([w, h]), format!("{w} × {h}")));
    }
    let saved = ui.get("/login_size", Value::Null);
    if !resolutions.iter().any(|(v, _)| v == &saved) {
        resolutions.push((saved.clone(), format!("{} × {}", saved[0], saved[1])));
    }
    let display = &current["outputs"][0];
    let current_size = format!("{} × {}", display["width"], display["height"]);
    let hint = if config::preview() {
        format!("Preview resolution is {current_size}.")
    } else {
        format!("Currently {current_size}. Takes effect at next login.")
    };
    ui.choose(
        area,
        "/login_size",
        "Login resolution",
        &hint,
        Value::Null,
        resolutions,
    )
    .set_widget_name("login-resolution");
    ui.choose(
        area,
        "/software_renderer",
        "Renderer",
        "Automatic uses a supported GPU and falls back to the CPU when necessary.",
        json!(false),
        vec![
            (json!(false), "Automatic · GPU first".into()),
            (json!(true), "CPU · Pixman".into()),
        ],
    )
    .set_widget_name("login-renderer");
    if current["xwayland_configured"] == true {
        ui.switch(
            area,
            "/wayland_only",
            "Wayland only",
            "Disable XWayland at the next login. Legacy applications may stop working.",
            false,
        );
    }
    drop(current);
    crate::workspaces::section(ui, area);
    let open = ui::button(
        "Edit shortcuts",
        glib::clone!(
            #[strong]
            ui,
            move || ui.go("Shortcuts")
        ),
    );
    ui::row(
        area,
        "Keyboard shortcuts",
        "Change the keys you use most often.",
        &open,
    );
    shortcuts::summary(ui, area);
}

pub fn paint(cr: &cairo::Context, color: &str) {
    let [r, g, b] = theme::rgb(color).map(|v| f64::from(v) / 255.);
    cr.set_source_rgb(r, g, b);
}

pub fn rect(cr: &cairo::Context, color: &str, x: f64, y: f64, w: f64, h: f64, r: f64) {
    if w <= 0. || h <= 0. {
        return;
    }
    let r = r.min(w * 0.5).min(h * 0.5);
    cr.new_sub_path();
    for (x, y, a) in [
        (x + w - r, y + r, -1.),
        (x + w - r, y + h - r, 0.),
        (x + r, y + h - r, 1.),
        (x + r, y + r, 2.),
    ] {
        cr.arc(
            x,
            y,
            r,
            a * std::f64::consts::FRAC_PI_2,
            (a + 1.) * std::f64::consts::FRAC_PI_2,
        );
    }
    cr.close_path();
    paint(cr, color);
    let _ = cr.fill();
}

fn mix(a: [u8; 3], b: [u8; 3], amount: u16) -> [u8; 3] {
    std::array::from_fn(|i| {
        ((u16::from(a[i]) * (100 - amount) + u16::from(b[i]) * amount + 50) / 100) as u8
    })
}

fn block(cr: &cairo::Context, color: [u8; 3], x: f64, y: f64, w: f64, h: f64) {
    let [r, g, b] = color.map(|v| f64::from(v) / 255.);
    cr.set_source_rgb(r, g, b);
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
}

fn border_colors(colors: &theme::Colors, style: &str, focused: bool) -> Option<[[u8; 3]; 2]> {
    if style == "none" || (style == "focused" && !focused) {
        return None;
    }
    let color = if focused {
        theme::rgb(&colors[2])
    } else {
        mix(theme::rgb(&colors[0]), theme::rgb(&colors[1]), 35)
    };
    Some(if style == "thin_3d" {
        [mix(color, [255; 3], 25), mix(color, [0; 3], 35)]
    } else {
        [color; 2]
    })
}

// Match the compositor's 30 ms steps. The last frame is always fully visible.
fn opening_ease(elapsed: u64, duration: u64) -> f64 {
    if elapsed >= duration {
        return 0.;
    }
    let remaining = 1. - (elapsed / 30 * 30) as f32 / duration as f32;
    f64::from(remaining * remaining)
}

const PREVIEW_PANEL: f64 = 28.;

fn preview_label(cr: &cairo::Context, colors: &theme::Colors, name: &str, x: f64, y: f64) {
    let [_, text, accent, _] = colors;
    paint(cr, accent);
    cr.set_line_width(1.3);
    if name == "Terminal" {
        cr.move_to(x + 1., y - 4.);
        cr.line_to(x + 5., y);
        cr.line_to(x + 1., y + 4.);
        cr.move_to(x + 6., y + 4.);
        cr.line_to(x + 11., y + 4.);
    } else {
        cr.rectangle(x + 1., y - 5., 9., 10.);
        for dy in [-2., 1.] {
            cr.move_to(x + 3., y + dy);
            cr.line_to(x + 8., y + dy);
        }
    }
    let _ = cr.stroke();
    paint(cr, text);
    cr.move_to(x + 17., y + 4.);
    let _ = cr.show_text(name);
}

fn draw_preview(
    cr: &cairo::Context,
    opts: &Value,
    colors: &theme::Colors,
    w: f64,
    h: f64,
    single: bool,
    ease: f64,
) {
    let [base, text, accent, surface] = colors;
    let effects = &opts["effects"];
    let px = |key: &str| effects[key].as_f64().unwrap_or(0.);
    let style = config::border_style(effects);
    let outer = if single && effects["smart_gaps"] == true {
        0.
    } else {
        px("outer_gap")
    };
    let inner = if single { 0. } else { px("inner_gap") };
    let content = w - 2. * outer - inner;
    let left = if single {
        content
    } else {
        (content * 0.5).floor()
    };
    let top = PREVIEW_PANEL + outer;
    let height = h - top - outer;
    let header = match opts["title_bar"].as_str() {
        Some("compact") => opts["tab_height"].as_f64().unwrap_or(20.),
        Some("thin_3d") => opts["tab_height"].as_f64().unwrap_or(20.).min(24.),
        _ => 0.,
    }
    .min((height - 1.).max(0.));

    // The sample uses logical pixels for both window gaps and frame widths.
    block(cr, theme::rgb(surface), 0., 0., w, h);
    block(
        cr,
        mix(theme::rgb(base), theme::rgb(text), 6),
        0.,
        0.,
        w,
        PREVIEW_PANEL,
    );
    rect(cr, accent, 7., 4., 21., 20., 5.);
    cr.set_font_size(12.);
    paint(cr, theme::contrast(accent).trim_start_matches('#'));
    cr.move_to(14., 18.);
    let _ = cr.show_text("1");
    paint(cr, text);
    cr.move_to(36., 18.);
    let _ = cr.show_text("2    3");
    cr.move_to(w - 54., 18.);
    let _ = cr.show_text("12:45");
    for i in 0..if single { 1 } else { 2 } {
        let focused = single || i == 1;
        let name = if i == 0 { "Terminal" } else { "Editor" };
        let x = if i == 0 { outer } else { outer + left + inner };
        let width = if i == 0 { left } else { content - left };
        let y = top + header;
        let body = height - header;
        if width < 1. || body < 1. {
            continue;
        }
        let _ = cr.save();
        cr.rectangle(x, top, width, height);
        cr.clip();
        cr.set_font_size(11.);
        if header > 0. {
            let color = theme::rgb(base);
            let color = if focused {
                mix(color, theme::rgb(accent), 14)
            } else {
                color
            };
            block(cr, color, x, top, width, header);
            if opts["title_bar"] == "thin_3d" {
                block(cr, mix(color, [255; 3], 26), x, top, width, 1.);
            }
            if width >= 96. {
                let middle = top + (header * 0.5).floor();
                preview_label(cr, colors, name, x + 8., middle);
                if width > 115. {
                    let end = x + width - 9.;
                    cr.rectangle(end - 25., middle - 3., 7., 7.);
                    cr.move_to(end - 7., middle - 3.);
                    cr.line_to(end, middle + 4.);
                    cr.move_to(end - 7., middle + 4.);
                    cr.line_to(end, middle - 3.);
                    let _ = cr.stroke();
                }
            }
        }
        let border = if style == "none" {
            0.
        } else {
            px("border")
                .clamp(1., 6.)
                .min(((width.min(body) - 1.) * 0.5).floor())
        };
        if let Some([light, dark]) = border_colors(colors, style, focused) {
            block(cr, light, x, y, width, border);
            block(cr, light, x, y + border, border, body - 2. * border);
            block(cr, dark, x, y + body - border, width, border);
            block(
                cr,
                dark,
                x + width - border,
                y + border,
                border,
                body - 2. * border,
            );
        }

        // Clip only the opening client. Headers and borders stay in their final positions.
        let (x, y) = (x + border, y + border);
        let (width, body) = (width - 2. * border, body - 2. * border);
        cr.rectangle(x, y, width, body);
        cr.clip();
        if focused && ease > 0. {
            match effects["animation"].as_str() {
                Some("reveal") => {
                    let n =
                        f64::from((width.min(body).min(800.) as f32 * 0.06 * ease as f32).ceil())
                            .min(((width.min(body) - 1.) / 2.).floor());
                    cr.rectangle(x + n, y + n, width - 2. * n, body - 2. * n);
                    cr.clip();
                }
                Some("slide_up") => {
                    let dy = f64::from((body.min(420.) as f32 * 0.1 * ease as f32).ceil());
                    cr.translate(0., dy.min(body - 1.))
                }
                _ => {}
            }
        }
        block(cr, theme::rgb(base), x, y, width, body);
        if header == 0. {
            preview_label(cr, colors, name, x + 14., y + 18.);
        }
        let start = if header == 0. { 37. } else { 16. };
        let lines = if i == 0 {
            [0.38, 0.67, 0.29, 0.71, 0.5]
        } else {
            [0.53, 0.36, 0.72, 0.61, 0.27]
        };
        for (j, scale) in lines.iter().enumerate() {
            rect(
                cr,
                if j == 0 { accent } else { surface },
                x + 14.,
                y + start + j as f64 * 13.,
                (width - 28.) * scale,
                4.,
                2.,
            );
        }
        let _ = cr.restore();
    }
}

// Keep related controls in one card. Each pair stacks when the window gets narrow.
fn window_group(area: &gtk::Box, title: &str) -> (gtk::Box, gtk::Box, gtk::Box) {
    let card = ui::vbox(6);
    card.add_css_class("card");
    card.add_css_class("window-group");
    if !title.is_empty() {
        card.append(&ui::label(title, "accent"));
    }
    let pair = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(2)
        .column_spacing(20)
        .row_spacing(8)
        .homogeneous(true)
        .build();
    let left = ui::vbox(0);
    let right = ui::vbox(0);
    pair.insert(&left, -1);
    pair.insert(&right, -1);
    card.append(&pair);
    area.append(&card);
    (card, left, right)
}

pub fn desktop(ui: &Model, area: &gtk::Box) {
    ui::heading(area, "Window appearance", "");
    let hint = ui::label("Preview two tiles. The right window has focus.", "hint");
    hint.set_margin_bottom(5);
    area.append(&hint);
    let picture = gtk::DrawingArea::builder()
        .content_height(188)
        .hexpand(true)
        .build();
    picture.set_widget_name("desktop-preview");
    let single = gtk::ToggleButton::with_label("One window");
    single.set_widget_name("preview-single");
    single.set_tooltip_text(Some("Switch between one and two tiles in the preview."));
    let play = gtk::Button::with_label("Play");
    play.set_widget_name("preview-opening");
    play.set_tooltip_text(Some("Preview the selected opening animation."));
    play.update_property(&[gtk::accessible::Property::Label(
        "Preview opening animation",
    )]);
    let reset = ui::button(
        "Reset",
        glib::clone!(
            #[strong]
            ui,
            move || {
                ui.set("/effects", Value::Null);
                ui.set("/title_bar", Value::Null);
                ui.set("/gaming_mode", Value::Null);
                ui.refresh();
            }
        ),
    );
    reset.set_widget_name("reset-windows");
    reset.update_property(&[gtk::accessible::Property::Label("Reset window settings")]);
    reset.set_tooltip_text(Some(
        "Reset borders, spacing, title bars, animations and gaming mode.",
    ));
    let ease = Rc::new(Cell::new(0.));
    let colors = ui.colors();
    picture.set_draw_func(glib::clone!(
        #[strong]
        ui,
        #[strong]
        ease,
        #[strong]
        single,
        move |_, cr, w, h| {
            draw_preview(
                cr,
                &ui.draft.borrow(),
                &colors,
                w as f64,
                h as f64,
                single.is_active(),
                ease.get(),
            );
        }
    ));
    single.connect_toggled(glib::clone!(
        #[weak]
        picture,
        move |button| {
            hint.set_label(if button.is_active() {
                "Preview one tile. Toggle Smart gaps to compare screen edges."
            } else {
                "Preview two tiles. The right window has focus."
            });
            picture.queue_draw();
        }
    ));
    area.append(&picture);
    let tools = ui::hbox(8);
    tools.set_halign(gtk::Align::Center);
    tools.append(&single);
    tools.append(&play);
    tools.append(&reset);
    area.append(&tools);

    let pixels = |parent: &gtk::Box, key, name, min, max| {
        let field = ui.number(parent, key, name, "", (min, min, max));
        field.set_width_chars(2);
        field.set_numeric(true);
        field.set_tooltip_text(Some(&format!("{min} to {max} pixels")));
        field.connect_value_changed(glib::clone!(
            #[weak]
            picture,
            move |_| picture.queue_draw()
        ));
        if let Some(row) = field.parent().and_downcast::<gtk::Box>() {
            row.append(&ui::label("px", "muted"));
        }
        field
    };
    let (borders, style_area, width_area) = window_group(area, "");
    borders.set_widget_name("window-borders");
    let style = ui.choose(
        &style_area,
        "/effects/border_style",
        "Window border",
        "",
        json!(config::border_style(&ui.draft.borrow()["effects"])),
        config::BORDER_STYLES
            .iter()
            .map(|&(id, name)| (json!(id), name.to_owned()))
            .collect(),
    );
    let width = pixels(&width_area, "/effects/border", "Border width", 1, 6);
    width_area.set_sensitive(style.selected() != 0);
    style.connect_selected_notify(glib::clone!(
        #[strong]
        ui,
        #[weak]
        picture,
        #[weak]
        width_area,
        #[weak]
        width,
        move |style| {
            let active = style.selected() != 0;
            width_area.set_sensitive(active);
            if active {
                ui.set("/effects/border", json!(width.value_as_int()));
            }
            picture.queue_draw();
        }
    ));

    let (gaps, inner, outer) = window_group(area, "Window spacing");
    gaps.set_widget_name("window-spacing");
    pixels(&inner, "/effects/inner_gap", "Between windows", 0, 48);
    pixels(&outer, "/effects/outer_gap", "Screen edges", 0, 48);
    ui.switch(
        &gaps,
        "/effects/smart_gaps",
        "Smart gaps",
        "Remove screen edge gaps when only one tile is visible.",
        false,
    )
    .connect_active_notify(glib::clone!(
        #[weak]
        picture,
        move |_| picture.queue_draw()
    ));

    titlebar(ui, area).connect_selected_notify(glib::clone!(
        #[weak]
        picture,
        move |_| picture.queue_draw()
    ));
    let (_, motion, speed) = window_group(area, "");
    let animation = ui.choice(
        &motion,
        "/effects/animation",
        "Opening animation",
        "",
        &[
            ("off", "Off"),
            ("reveal", "Reveal"),
            ("slide_up", "Slide up"),
        ],
    );
    let duration = ui.choose(
        &speed,
        "/effects/duration_ms",
        "Animation speed",
        "",
        json!(120),
        number_options(&[80, 120, 180], "ms"),
    );
    play.set_sensitive(animation.selected() != 0);
    duration.set_sensitive(animation.selected() != 0);
    animation.connect_selected_notify(glib::clone!(
        #[weak]
        picture,
        #[weak]
        play,
        #[strong]
        ease,
        move |a| {
            play.set_sensitive(a.selected() != 0 && ease.get() == 0.);
            duration.set_sensitive(a.selected() != 0);
            picture.queue_draw();
        }
    ));
    play.connect_clicked(glib::clone!(
        #[strong]
        ui,
        #[weak]
        picture,
        #[weak]
        animation,
        move |play| {
            if ease.get() > 0. || animation.selected() == 0 {
                return;
            }
            let duration = ui
                .get("/effects/duration_ms", json!(120))
                .as_u64()
                .unwrap_or(120);
            let started = Instant::now();
            play.set_sensitive(false);
            ease.set(1.);
            picture.queue_draw();
            picture.add_tick_callback(glib::clone!(
                #[strong]
                ease,
                #[weak]
                play,
                #[weak]
                animation,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move |view, _| {
                    let enabled = animation.selected() != 0;
                    let value = if enabled {
                        opening_ease(started.elapsed().as_millis() as u64, duration)
                    } else {
                        0.
                    };
                    if ease.replace(value) != value {
                        view.queue_draw();
                    }
                    if value == 0. {
                        play.set_sensitive(enabled);
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                }
            ));
        }
    ));
    ui.switch(
        area,
        "/gaming_mode",
        "Gaming mode",
        "Pause background drawing and opening effects during fullscreen.",
        false,
    );
    let panel = ui::button(
        "Edit panel",
        glib::clone!(
            #[strong]
            ui,
            move || ui.go("Panel")
        ),
    );
    ui::row(
        area,
        "Panel widgets",
        "Arrange the panel and choose system monitors.",
        &panel,
    );
}

fn swatch(colors: &theme::Colors, name: &str) -> gtk::Box {
    let tile = ui::vbox(4);
    let strip = gtk::DrawingArea::builder()
        .content_width(118)
        .content_height(46)
        .hexpand(true)
        .build();
    let colors = colors.clone();
    strip.set_draw_func(move |_, cr, w, h| {
        let w = w as f64;
        let h = h as f64;
        rect(cr, &colors[0], 0., 0., w, h, 7.);
        rect(cr, &colors[3], 7., 7., w - 14., h - 14., 5.);
        rect(cr, &colors[1], 15., 14., w * 0.32, 5., 2.);
        rect(cr, &colors[1], 15., 24., w * 0.48, 5., 2.);
        rect(cr, &colors[2], w - 34., 11., 22., h - 22., 4.);
    });
    tile.append(&strip);
    let name = gtk::Label::builder()
        .label(name)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .max_width_chars(15)
        .build();
    tile.append(&name);
    tile
}

fn thumbnail(key: &str) -> Option<gdk::Texture> {
    let path = config::prefix()
        .join("wallpapers")
        .join(format!("{key}.svg"));
    // Rasterize at thumbnail size, never keep a gallery of full desktop images.
    let image = gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, 336, 189, true).ok()?;
    Some(gdk::Texture::for_pixbuf(&image))
}

fn preview_wallpaper(ui: &Model, picture: &gtk::Picture) {
    let value = ui.get(
        "/wallpaper",
        if config::preview() {
            json!("follow")
        } else {
            Value::Null
        },
    );
    let key = match value.as_str() {
        Some("follow") if theme::dark(&ui.colors()) => "nightfall",
        Some("follow") => "daybreak",
        None | Some("solid") => {
            picture.set_visible(false);
            return;
        }
        Some(key) => key,
    };
    if picture.widget_name() != key || picture.paintable().is_none() {
        picture.set_widget_name(key);
        picture.set_paintable(thumbnail(key).as_ref());
    }
    picture.set_visible(picture.paintable().is_some());
}

pub fn themes(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Themes",
        "Choose a palette to preview it. Apply saves it across the desktop.",
    );
    let preview = gtk::Picture::new();
    preview.set_size_request(168, 95);
    preview.set_halign(gtk::Align::Center);
    preview.set_can_shrink(true);
    preview.set_content_fit(gtk::ContentFit::Contain);
    preview_wallpaper(ui, &preview);
    area.append(&preview);
    appearance::follow_switch(ui, area);
    let filter = ui::hbox(8);
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Find a theme")
        .hexpand(true)
        .build();
    let tone = ui::dropdown(&["All", "Dark", "Light", "Custom"], 0);
    filter.append(&search);
    filter.append(&tone);
    area.append(&filter);
    let actions = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .min_children_per_line(1)
        .max_children_per_line(3)
        .build();
    let profile = gtk::CheckButton::with_label(theme::PROFILE);
    let save = gtk::Button::with_label("Edit a copy");
    let delete = gtk::Button::with_label("Delete theme");
    delete.add_css_class("destructive-action");
    actions.insert(&profile, -1);
    actions.insert(&save, -1);
    actions.insert(&delete, -1);
    area.append(&actions);
    let editor = ui::vbox(7);
    editor.add_css_class("card");
    editor.set_visible(false);
    let name = gtk::Entry::builder()
        .placeholder_text("Theme name")
        .max_length(40)
        .build();
    editor.append(&name);
    let mut controls = Vec::new();
    for title in ["Background", "Text", "Accent", "Selection"] {
        let color = gtk::ColorDialogButton::new(Some(
            gtk::ColorDialog::builder().with_alpha(false).build(),
        ));
        ui::row(&editor, title, "", &color);
        controls.push(color);
    }
    let tools = ui::hbox(8);
    let use_theme = gtk::Button::with_label("Use theme");
    let cancel = ui::button(
        "Cancel",
        glib::clone!(
            #[weak]
            editor,
            move || editor.set_visible(false)
        ),
    );
    tools.append(&cancel);
    tools.append(&use_theme);
    editor.append(&tools);
    area.append(&editor);
    save.connect_clicked(glib::clone!(
        #[strong]
        ui,
        #[weak]
        name,
        #[weak]
        editor,
        #[strong]
        controls,
        move |_| {
            let chosen = ui.get("/theme", json!("Desktop"));
            let title = chosen.as_str().unwrap_or("Desktop");
            name.set_text(
                &if ui.draft.borrow()["custom_themes"].get(title).is_some() {
                    title.to_string()
                } else {
                    format!("{title} copy")
                },
            );
            for (button, hex) in controls.iter().zip(ui.colors()) {
                if let Ok(color) = gdk::RGBA::parse(format!("#{hex}")) {
                    button.set_rgba(&color);
                }
            }
            editor.set_visible(true);
            name.grab_focus();
        }
    ));
    use_theme.connect_clicked(glib::clone!(
        #[strong]
        ui,
        #[weak]
        name,
        move |_| {
            let name = name.text().trim().to_string();
            let palette: Vec<_> = controls
                .iter()
                .map(|c| {
                    let color = c.rgba();
                    let [r, g, b] = [color.red(), color.green(), color.blue()]
                        .map(|v| (v * 255.).round() as u8);
                    format!("{r:02x}{g:02x}{b:02x}")
                })
                .collect();
            let mut next = ui.draft.borrow().clone();
            if next["theme"] != name && next["custom_themes"].get(&name).is_some() {
                ui.note(
                    "A theme already uses that name. Choose a different name.",
                    true,
                );
                return;
            }
            next["custom_themes"][&name] = json!(palette);
            next["theme"] = json!(name);
            if let Err(e) = theme::validate(&next) {
                ui.report(Err(e));
                return;
            }
            ui.draft.replace(next);
            ui.restyle();
            ui.refresh();
            ui.note("Theme selected. Apply to save.", false);
        }
    ));
    delete.connect_clicked(glib::clone!(
        #[strong]
        ui,
        move |_| {
            let mut opts = ui.draft.borrow_mut();
            let name = opts["theme"].as_str().unwrap_or_default().to_string();
            if let Some(colors) = opts["custom_themes"].as_object_mut() {
                colors.remove(&name);
            }
            if opts["panel"]["theme"] == name
                && let Some(panel) = opts["panel"].as_object_mut()
            {
                panel.remove("theme");
            }
            opts.as_object_mut().unwrap().remove("theme");
            drop(opts);
            ui.restyle();
            ui.refresh();
            ui.note("Theme removed. Apply to save.", false);
        }
    ));
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(6)
        .column_spacing(5)
        .row_spacing(6)
        .build();
    let mut entries = Vec::new();
    let active = ui.get("/theme", Value::Null);
    delete.set_visible(
        active
            .as_str()
            .is_some_and(|name| ui.draft.borrow()["custom_themes"].get(name).is_some()),
    );
    profile.set_active(active.is_null());
    profile.connect_toggled(glib::clone!(
        #[strong]
        ui,
        #[weak]
        delete,
        #[weak]
        preview,
        move |button| {
            if button.is_active() {
                ui.set("/theme", Value::Null);
                ui.restyle();
                preview_wallpaper(&ui, &preview);
                delete.set_visible(false);
            }
        }
    ));
    for (name, palette) in theme::available(&ui.draft.borrow()) {
        let check = gtk::CheckButton::new();
        check.set_group(Some(&profile));
        check.set_child(Some(&swatch(&palette, &name)));
        check.set_widget_name(&format!("theme-{name}"));
        check.add_css_class("swatch");
        check.set_tooltip_text(Some(&name));
        check.update_property(&[gtk::accessible::Property::Label(&name)]);
        check.set_active(active == name);
        let custom = ui.draft.borrow()["custom_themes"].get(&name).is_some();
        let choice = name.clone();
        check.connect_toggled(glib::clone!(
            #[strong]
            ui,
            #[weak]
            delete,
            #[weak]
            preview,
            move |c| {
                if c.is_active() {
                    ui.set("/theme", json!(choice));
                    ui.restyle();
                    preview_wallpaper(&ui, &preview);
                    delete.set_visible(custom);
                }
            }
        ));
        grid.insert(&check, -1);
        entries.push((
            check.parent().unwrap(),
            name.to_lowercase(),
            theme::dark(&palette),
            custom,
        ));
    }
    area.append(&grid);
    let empty = ui::label("No matching themes.", "muted");
    empty.set_visible(false);
    area.append(&empty);
    let filter = glib::clone!(
        #[weak]
        search,
        #[weak]
        tone,
        #[weak]
        empty,
        move || {
            let query = search.text().to_lowercase();
            let mut found = false;
            for (tile, name, dark, custom) in &entries {
                let matches = name.contains(&query)
                    && match tone.selected() {
                        1 => *dark,
                        2 => !*dark,
                        3 => *custom,
                        _ => true,
                    };
                tile.set_visible(matches);
                found |= matches;
            }
            empty.set_visible(!found);
        }
    );
    search.connect_search_changed(glib::clone!(
        #[strong]
        filter,
        move |_| filter()
    ));
    tone.connect_selected_notify(move |_| filter());
}

pub fn wallpaper(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Desktop wallpaper",
        "Follow desktop pairs dark palettes with Nightfall and light palettes with Daybreak.",
    );
    let current = ui.get(
        "/wallpaper",
        if config::preview() {
            json!("follow")
        } else {
            Value::Null
        },
    );
    let follow = gtk::CheckButton::with_label("Follow desktop");
    for (id, title) in [
        (Value::Null, "Use system wallpaper"),
        (json!("follow"), "Follow desktop"),
        (json!("solid"), "Solid theme color · lowest memory use"),
    ] {
        if config::preview() && id.is_null() {
            continue;
        }
        let check = if id == "follow" {
            follow.clone()
        } else {
            let choice = gtk::CheckButton::with_label(title);
            choice.set_group(Some(&follow));
            choice
        };
        check.set_active(id == current);
        check.connect_toggled(glib::clone!(
            #[strong]
            ui,
            move |c| if c.is_active() {
                ui.set("/wallpaper", id.clone());
            }
        ));
        area.append(&check);
    }
    let cards = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(1)
        .max_children_per_line(2)
        .column_spacing(12)
        .build();
    for (key, label) in [
        ("nightfall", "Nightfall"),
        ("daybreak", "Daybreak"),
        ("starlight", "Starlight"),
        ("milkyway", "Milky Way"),
        ("aurora", "Aurora"),
        ("moonlight", "Moonlight"),
        ("chillhills", "Chill Hills"),
        ("oceanbreeze", "Ocean Breeze"),
    ] {
        let check = gtk::CheckButton::new();
        check.set_group(Some(&follow));
        check.set_widget_name(key);
        check.add_css_class("swatch");
        let image = ui::vbox(8);
        let picture = gtk::Picture::new();
        picture.set_paintable(thumbnail(key).as_ref());
        picture.set_can_shrink(true);
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_size_request(168, 95);
        image.append(&picture);
        image.append(&gtk::Label::new(Some(label)));
        check.set_child(Some(&image));
        check.set_active(current == key);
        check.connect_toggled(glib::clone!(
            #[strong]
            ui,
            move |c| if c.is_active() {
                ui.set("/wallpaper", json!(key));
            }
        ));
        cards.insert(&check, -1);
    }
    area.append(&cards);
}

pub fn clipboard(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Clipboard history",
        "Super + C opens saved entries. Each can use up to 4 MiB. The oldest expire first.",
    );
    let limit = ui.number(
        area,
        "/clipboard_mib",
        "History limit (MiB)",
        "Set to zero and apply to clear and turn off history.",
        (16, 0, 16),
    );
    let items = ui.number(
        area,
        "/clipboard_items",
        "Maximum entries",
        "Keep between 1 and 256 entries within the memory limit.",
        (32, 1, 256),
    );
    items.set_sensitive(limit.value() > 0.);
    let enabled = gtk::Switch::builder().active(limit.value() > 0.).build();
    ui::row(
        area,
        "Save clipboard history",
        "Turning this off keeps the current selection available.",
        &enabled,
    );
    let previous = std::cell::Cell::new(if limit.value() > 0. {
        limit.value()
    } else {
        16.
    });
    enabled.connect_active_notify(glib::clone!(
        #[weak]
        limit,
        move |switch| {
            if switch.is_active() && limit.value() == 0. {
                limit.set_value(previous.get());
            } else if !switch.is_active() && limit.value() > 0. {
                previous.set(limit.value());
                limit.set_value(0.);
            }
        }
    ));
    let images = gtk::Switch::builder()
        .active(ui.draft.borrow()["clipboard_text_only"] != true)
        .sensitive(limit.value() > 0.)
        .build();
    ui::row(
        area,
        "Keep images",
        "Turn off and apply to remove saved images.",
        &images,
    );
    images.connect_active_notify(glib::clone!(
        #[strong]
        ui,
        move |w| ui.set("/clipboard_text_only", json!(!w.is_active()))
    ));
    limit.connect_value_changed(move |f| {
        enabled.set_active(f.value() > 0.);
        images.set_sensitive(f.value() > 0.);
        items.set_sensitive(f.value() > 0.);
    });
    let data = config::query(&["clipboard", "usage"]).unwrap_or_default();
    let count = data["count"].as_u64().unwrap_or_default();
    let cap = data["limit_bytes"].as_u64().unwrap_or_default() / 1_048_576;
    let desc = if data.is_null() {
        "History usage is unavailable.".into()
    } else if cap == 0 {
        "History is off.".into()
    } else {
        format!(
            "{count} entries  ·  {} of {cap} MiB",
            glib::format_size_full(
                data["bytes"].as_u64().unwrap_or_default(),
                glib::FormatSizeFlags::IEC_UNITS
            )
        )
    };
    let refresh = ui::button(
        "Refresh",
        glib::clone!(
            #[strong]
            ui,
            move || ui.refresh()
        ),
    );
    ui::row(area, "Current session", &desc, &refresh);
    let group = ui::hbox(6);
    let ask = gtk::Button::with_label("Clear history…");
    ask.set_sensitive(count > 0);
    let confirm = ui::button(
        "Clear now",
        glib::clone!(
            #[strong]
            ui,
            move || match config::ctl(&["clipboard", "clear"]) {
                Ok(_) => ui.refresh(),
                Err(e) => ui.report(Err(e)),
            }
        ),
    );
    confirm.add_css_class("destructive-action");
    confirm.set_visible(false);
    let cancel = ui::button(
        "Cancel",
        glib::clone!(
            #[strong]
            ui,
            move || ui.refresh()
        ),
    );
    cancel.set_visible(false);
    group.append(&ask);
    group.append(&confirm);
    group.append(&cancel);
    ask.connect_clicked(move |a| {
        cancel.set_width_request(a.allocated_width());
        a.set_visible(false);
        confirm.set_visible(true);
        cancel.set_visible(true);
        cancel.grab_focus();
    });
    ui::row(
        area,
        "Clear saved entries",
        "You can still paste the current selection.",
        &group,
    );
    ui::heading(
        area,
        "Pickle Pic",
        "These settings apply when you open an image.",
    );
    ui.number(
        area,
        "/pic_undo",
        "Undo history",
        "Keep 1 to 1,024 edits available for undo.",
        (1024, 1, 1024),
    );
}

pub fn notifications(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Notifications",
        "Click a notification to open it or use the top-right close button to dismiss it.",
    );
    let banner = ui::vbox(5);
    banner.add_css_class("card");
    let title = ui::hbox(8);
    let caption = ui::label("PickleDE", "heading");
    caption.set_hexpand(true);
    title.append(&gtk::Image::from_icon_name("dialog-information-symbolic"));
    title.append(&caption);
    title.append(&gtk::Image::from_icon_name("window-close-symbolic"));
    banner.append(&title);
    banner.append(&ui::label("Preview of a desktop notification.", "muted"));
    area.append(&banner);
    ui.choice(
        area,
        "/notifications/position",
        "Position",
        "Choose a corner or the center.",
        &[
            ("top-right", "Top right"),
            ("top-center", "Top center"),
            ("top-left", "Top left"),
            ("bottom-right", "Bottom right"),
            ("bottom-center", "Bottom center"),
            ("bottom-left", "Bottom left"),
        ],
    );
    let mut timeouts: Vec<_> = [5, 3, 8, 12]
        .iter()
        .map(|s| (json!(s * 1000), format!("{s} seconds")))
        .collect();
    timeouts.push((json!(0), "Until dismissed".into()));
    ui.choose(
        area,
        "/notifications/timeout",
        "Hide after",
        "Choose when notifications disappear.",
        json!(5000),
        timeouts,
    );
    ui.choose(
        area,
        "/notifications/font",
        "Font size",
        "Notification text.",
        json!(11),
        number_options(&[11, 10, 12, 13, 14], "pt"),
    );
    ui.choose(
        area,
        "/notifications/width",
        "Width",
        "Notification width in pixels.",
        json!(364),
        number_options(&[364, 300, 420], "px"),
    );
    ui.choose(
        area,
        "/notifications/radius",
        "Corner radius",
        "Choose a square or rounded shape.",
        json!(10),
        number_options(&[10, 0, 6, 16], "px"),
    );
    ui.switch(
        area,
        "/notifications/motion",
        "Animation",
        "Animate new notifications.",
        true,
    );
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    const BASE: u32 = 0x203040;
    const ACCENT: u32 = 0xf08020;
    const DESK: u32 = 0x556070;

    fn preview(opts: &Value, single: bool, ease: f64) -> impl Fn(usize, usize) -> u32 + use<> {
        let colors = ["203040", "e0e0e0", "f08020", "556070"].map(String::from);
        let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 384, 188).unwrap();
        draw_preview(
            &cairo::Context::new(&surface).unwrap(),
            opts,
            &colors,
            384.,
            188.,
            single,
            ease,
        );
        let stride = surface.stride() as usize;
        let pixels = surface.data().unwrap().to_vec();
        move |x, y| {
            let index = y * stride + x * 4;
            u32::from_ne_bytes(pixels[index..index + 4].try_into().unwrap()) & 0xffffff
        }
    }

    #[test]
    fn frame_pixels_match_legacy_and_explicit_modes() {
        let mut opts = json!({"effects":{"border":3, "inner_gap":12, "outer_gap":8}});
        let sample = |opts: &Value| preview(opts, false, 0.);
        let pixel = sample(&opts);
        assert_eq!(pixel(8, 50), DESK);
        assert_eq!(pixel(11, 50), BASE);
        assert_eq!(pixel(198, 50), ACCENT);
        assert_eq!(pixel(200, 50), ACCENT);
        assert_eq!(pixel(201, 50), BASE);
        opts["effects"]["border_style"] = json!("none");
        let pixel = sample(&opts);
        for x in 198..376 {
            assert_eq!(pixel(x, 36), BASE);
            assert_eq!(pixel(x, 179), BASE);
        }
        assert_eq!(pixel(185, 50), BASE);
        assert!((186..198).all(|x| pixel(x, 50) == DESK));
        assert!((376..384).all(|x| pixel(x, 50) == DESK));
        opts["effects"]["border_style"] = json!("all");
        opts["effects"]["border"] = json!(0);
        let pixel = sample(&opts);
        assert_eq!(pixel(8, 50), 0x636e78);
        assert_eq!(pixel(198, 50), ACCENT);
        assert_eq!(pixel(199, 50), BASE);
        opts["effects"]["border_style"] = json!("thin_3d");
        opts["effects"]["border"] = json!(6);
        let pixel = sample(&opts);
        assert_eq!(pixel(8, 50), 0x8a929a);
        assert_eq!(pixel(185, 50), 0x40484e);
        assert_eq!(pixel(214, 36), 0xf4a058);
        assert_eq!(pixel(203, 50), 0xf4a058);
        assert_eq!(pixel(204, 50), BASE);
        assert_eq!(pixel(214, 179), 0x9c5315);
        assert_eq!(pixel(370, 50), 0x9c5315);
    }

    #[test]
    fn smart_gaps_opening_and_headers_use_client_bounds() {
        let mut opts = json!({"effects":{"outer_gap":8,"smart_gaps":true,"animation":"reveal"}});
        assert_eq!(preview(&opts, false, 0.)(0, 28), DESK);
        assert_eq!(preview(&opts, true, 0.)(0, 28), BASE);
        let reveal = preview(&opts, true, 1.);
        assert_eq!(reveal(0, 50), DESK);
        assert_eq!(reveal(10, 50), BASE);
        opts["effects"]["animation"] = json!("slide_up");
        let slide = preview(&opts, true, 1.);
        assert_eq!(slide(0, 43), DESK);
        assert_eq!(slide(0, 44), BASE);
        opts["effects"]["border_style"] = json!("all");
        opts["title_bar"] = json!("thin_3d");
        opts["tab_height"] = json!(36);
        let framed = preview(&opts, true, 1.);
        assert_ne!(framed(0, 51), ACCENT);
        assert_eq!(framed(0, 52), ACCENT);
        assert_eq!(framed(1, 53), DESK);
        assert_eq!(preview(&opts, true, 0.)(1, 53), BASE);
        for duration in [80, 120, 180] {
            assert_eq!(opening_ease(0, duration), 1.);
            assert_eq!(opening_ease(29, duration), 1.);
            assert!(opening_ease(30, duration) < 1.);
            assert!(opening_ease(duration - 1, duration) > 0.);
            assert_eq!(opening_ease(duration, duration), 0.);
        }
        assert_eq!(opening_ease(60, 120), 0.25);
    }
}
