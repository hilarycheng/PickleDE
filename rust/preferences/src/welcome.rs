//! First login guide. Completion is scoped to a PickleDE account, activation to a display.
use crate::{
    appearance, config,
    pages::{paint, rect},
    shortcuts, theme, ui,
};
use gtk::{gdk, glib, prelude::*};
use serde_json::Value;
use std::{cell::Cell, rc::Rc};

fn picture(index: usize, colors: theme::Colors) -> gtk::DrawingArea {
    let art = gtk::DrawingArea::builder()
        .content_width(255)
        .content_height(250)
        .vexpand(true)
        .valign(gtk::Align::Center)
        .build();
    art.set_draw_func(move |_, cr, width, height| {
        let [base, text, key, surface] = &colors;
        cr.scale(width as f64 / 255., height as f64 / 250.);
        rect(cr, surface, 0., 0., 255., 250., 18.);
        rect(cr, base, 15., 32., 225., 183., 11.);
        rect(cr, key, 25., 44., 20., 6., 3.);
        for i in 0..3 {
            rect(cr, surface, 49. + (i as f64) * 14., 44., 11., 6., 3.);
        }
        for i in 0..3 {
            rect(cr, text, 195. + (i as f64) * 12., 44., 6., 6., 3.);
        }
        match index {
            0 => {
                rect(cr, surface, 32., 68., 191., 123., 9.);
                rect(cr, base, 40., 78., 175., 24., 5.);
                rect(cr, key, 48., 86., 46., 7., 3.);
                for i in 0..3 {
                    let y = 111. + 22. * i as f64;
                    rect(cr, if i == 0 { key } else { text }, 48., y, 13., 13., 3.);
                    rect(cr, text, 70., y + 4., [95., 72., 110.][i], 5., 2.);
                }
            }
            1 => {
                for (i, (x, y, w, h)) in [
                    (25., 65., 96., 137.),
                    (129., 65., 101., 67.),
                    (129., 140., 101., 62.),
                ]
                .into_iter()
                .enumerate()
                {
                    rect(cr, if i == 0 { key } else { surface }, x, y, w, h, 6.);
                    rect(
                        cr,
                        if i == 0 { base } else { text },
                        x + 10.,
                        y + 10.,
                        34.,
                        6.,
                        3.,
                    );
                    for j in 0..if i == 0 { 6 } else { 2 } {
                        rect(
                            cr,
                            base,
                            x + 10.,
                            y + 27. + 11. * j as f64,
                            if j % 2 == 0 { 70. } else { 53. },
                            4.,
                            2.,
                        );
                    }
                }
            }
            _ => {
                cr.set_font_size(12.);
                for (i, key_label) in ["Super", "Ctrl", "Alt", "Shift"].iter().enumerate() {
                    let x = 25. + 52. * i as f64;
                    rect(cr, if i == 0 { key } else { surface }, x, 74., 48., 37., 5.);
                    paint(cr, if i == 0 { base } else { text });
                    cr.move_to(x + 7., 97.);
                    let _ = cr.show_text(key_label);
                }
                for i in 0..6 {
                    rect(cr, surface, 25. + 35. * i as f64, 117., 30., 29., 5.);
                }
                rect(cr, key, 50., 153., 155., 33., 6.);
                paint(cr, base);
                cr.move_to(110., 174.);
                let _ = cr.show_text("Space");
            }
        }
    });
    art
}

pub fn show(app: &gtk::Application, opts: &Value, automatic: bool) {
    let win = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Welcome to PickleDE")
        .default_width(800)
        .default_height(560)
        .build();
    win.add_css_class("guide");
    let colors = theme::selected(opts, appearance::light());
    let style = gtk::CssProvider::new();
    ui::load_style(&style, &colors);
    gtk::style_context_add_provider_for_display(
        &gdk::Display::default().unwrap(),
        &style,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let data = config::query(&["shortcuts"]).unwrap_or_default();
    let chord = |source: &str| {
        data["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|action| action["key"] == source)
            .and_then(|item| item["current"].as_str())
            .filter(|key| {
                !data["system"]
                    .as_array()
                    .is_some_and(|keys| keys.iter().any(|s| s == key))
            })
    };
    let header = gtk::HeaderBar::builder().show_title_buttons(false).build();
    header.set_title_widget(Some(&ui::label("PickleDE", "heading")));
    let skip = gtk::Button::with_label("Skip");
    skip.set_widget_name("welcome-skip");
    let close = ui::icon("window-close-symbolic", "Close");
    header.pack_start(&skip);
    header.pack_end(&close);
    win.set_titlebar(Some(&header));
    let root = ui::vbox(12);
    root.set_margin_top(12);
    root.set_margin_bottom(20);
    root.set_margin_start(24);
    root.set_margin_end(24);
    win.set_child(Some(&root));
    let stack = gtk::Stack::builder().vexpand(true).build();
    if matches!(
        opts["effects"]["animation"].as_str(),
        Some("reveal" | "slide_up")
    ) {
        stack.set_transition_type(gtk::StackTransitionType::SlideLeftRight);
        stack.set_transition_duration(140);
    }
    root.append(&stack);
    let choices = [
        (
            "GET STARTED",
            "Welcome to PickleDE",
            "Open the launcher, type an app name and press Enter. Switch workspaces from the panel.",
            vec![
                (
                    "Open launcher",
                    if chord("Super+p").is_some() {
                        "Super+p"
                    } else {
                        "Super+d"
                    },
                ),
                ("Terminal", "Super+return"),
                (
                    "Settings",
                    if chord("Super+Ctrl+space").is_some() {
                        "Super+Ctrl+space"
                    } else {
                        "Super+Alt+space"
                    },
                ),
            ],
        ),
        (
            "WINDOWS",
            "Arrange your windows",
            "Tiles share space automatically. Tabs show one window at a time. Floating windows move freely.",
            vec![
                ("Toggle split", "Super+e"),
                ("Tabs", "Super+w"),
                ("Toggle floating", "Super+Shift+space"),
                ("Fullscreen", "Super+f"),
            ],
        ),
        (
            "SHORTCUTS",
            "Make it yours",
            "Edit shortcuts in Settings and customize application colors.",
            vec![
                ("Task Manager", "Ctrl+Shift+escape"),
                ("Find a window", "Super+tab"),
                ("Clipboard history", "Super+c"),
                ("Switch windows", "Alt+tab"),
            ],
        ),
    ];
    let mut art = Vec::new();
    let initial_follow = opts["gtk_palette"] == true;
    let follow = gtk::Switch::builder()
        .active(initial_follow)
        .sensitive(appearance::available())
        .build();
    follow.set_widget_name("welcome-follow-gtk");
    for (i, (kicker, title, note, keys)) in choices.into_iter().enumerate() {
        let layout = ui::hbox(22);
        let pic = picture(i, colors.clone());
        layout.append(&pic);
        art.push(pic);
        let words = ui::vbox(10);
        words.set_hexpand(true);
        words.set_valign(gtk::Align::Center);
        words.append(&ui::label(kicker, "accent"));
        words.append(&ui::label(title, "headline"));
        words.append(&ui::label(note, "muted"));
        for (label, key) in keys {
            if let Some(mapped) = chord(key) {
                let line = ui::hbox(6);
                let title = ui::label(label, "");
                title.set_hexpand(true);
                line.append(&title);
                line.append(&ui::label(&shortcuts::pretty(mapped), "keycap"));
                words.append(&line);
            }
        }
        if i == 2 {
            ui::row(
                &words,
                "Follow PickleDE",
                "Use this palette for GTK apps on this account.",
                &follow,
            );
        }
        let scroll = gtk::ScrolledWindow::builder()
            .child(&words)
            .hexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        layout.append(&scroll);
        stack.add_named(&layout, Some(&i.to_string()));
    }
    let warning = ui::label("", "danger");
    warning.set_visible(false);
    root.append(&warning);
    let footer = ui::hbox(8);
    root.append(&footer);
    let progress = ui::label("1 of 3", "muted");
    progress.set_hexpand(true);
    footer.append(&progress);
    let back = gtk::Button::with_label("Back");
    back.set_widget_name("welcome-back");
    let finish = gtk::Button::with_label("Finish");
    finish.set_widget_name("welcome-finish");
    let next = gtk::Button::with_label("Next");
    next.set_widget_name("welcome-next");
    next.add_css_class("suggested-action");
    footer.append(&back);
    footer.append(&finish);
    footer.append(&next);
    let current = Rc::new(Cell::new(0u8));
    let display = glib::clone!(
        #[strong]
        current,
        #[weak]
        stack,
        #[weak]
        progress,
        #[weak]
        skip,
        #[weak]
        next,
        #[weak]
        finish,
        #[weak]
        back,
        move |i: u8| {
            current.set(i);
            stack.set_visible_child_name(&i.to_string());
            progress.set_label(&format!("{} of 3", i + 1));
            skip.set_visible(i != 2);
            finish.set_visible(i == 2);
            back.set_visible(i > 0);
            next.set_label(if i == 2 {
                "Configure shortcuts"
            } else {
                "Next"
            });
            next.grab_focus();
        }
    );
    display(0);
    back.connect_clicked(glib::clone!(
        #[strong]
        current,
        #[strong]
        display,
        move |_| display(current.get().saturating_sub(1))
    ));
    let complete = glib::clone!(
        #[weak]
        win,
        #[weak]
        warning,
        move |keys: bool| {
            let result = (|| -> anyhow::Result<()> {
                let before = config::read()?;
                if follow.is_active() != initial_follow
                    && follow.is_active() != (before["gtk_palette"] == true)
                {
                    let mut after = before.clone();
                    appearance::set_follow(&mut after, follow.is_active());
                    appearance::remember(&before, &mut after);
                    config::apply(&before, &after, &Default::default(), &Default::default())?;
                }
                if keys {
                    config::launch(&["picklede-preferences", "--shortcuts"])?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                warning.set_label(&e.to_string());
                warning.set_visible(true);
            } else {
                win.close();
            }
        }
    );
    finish.connect_clicked(glib::clone!(
        #[strong]
        complete,
        move |_| complete(false)
    ));
    next.connect_clicked(move |_| {
        if current.get() == 2 {
            complete(true)
        } else {
            display(current.get() + 1)
        }
    });
    for button in [skip, close] {
        button.connect_clicked(glib::clone!(
            #[weak]
            win,
            move |_| win.close()
        ));
    }
    win.connect_close_request(move |_| {
        if automatic
            && let Err(error) = config::write(&config::root().join("welcome-v1"), b"completed\n")
        {
            eprintln!("Could not save welcome completion: {error}");
        }
        glib::Propagation::Proceed
    });
    win.connect_realize(move |window| {
        if let Some(surface) = window.surface() {
            surface.connect_layout(glib::clone!(
                #[strong]
                art,
                #[weak]
                progress,
                move |_, w, h| {
                    for pic in &art {
                        pic.set_visible(w >= 700 && h >= 460);
                    }
                    progress.set_visible(w >= 500);
                }
            ));
        }
    });
    win.present();
}
