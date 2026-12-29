//! The launcher searches local desktop entries. No external search provider is started.
use crate::{
    config,
    ui::{self, Model},
};
use gtk::{gio, prelude::*};
use serde_json::{Value, json};

fn include(ui: &Model, area: &gtk::Box, id: &str) {
    ui::empty(area);
    let hidden = config::strings(&ui.draft.borrow()["search_hidden"]);
    let visible = gtk::Switch::builder()
        .active(!hidden.iter().any(|s| s == id))
        .build();
    visible.set_widget_name("search-include");
    let (editor, app) = (ui.clone(), id.to_owned());
    visible.connect_active_notify(move |toggle| {
        let mut updated = editor.get("/search_hidden", json!([]));
        config::toggle(&mut updated, &app, !toggle.is_active());
        if updated.as_array().is_some_and(Vec::is_empty) {
            updated = Value::Null;
        }
        editor.set("/search_hidden", updated);
    });
    ui::row(area, "Show in launcher", id, &visible);
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Search",
        "PickleDE searches local application names and desktop IDs. Apply changes, then reopen the launcher or placement picker. No remote search provider runs.",
    );
    ui.switch(
        area,
        "/search_descriptions",
        "Match descriptions",
        "Include descriptions supplied by desktop entries.",
        true,
    );
    ui.switch(
        area,
        "/search_keywords",
        "Match keywords",
        "Include advertised keywords and generic names.",
        true,
    );
    let mut apps = gio::AppInfo::all()
        .into_iter()
        .filter(|app| app.should_show())
        .filter_map(|app| {
            let id = app.id()?.to_string();
            Some((format!("{}  ·  {id}", app.display_name()), id))
        })
        .collect::<Vec<_>>();
    apps.sort_by_cached_key(|(title, _)| title.to_lowercase());
    if !apps.is_empty() {
        let menu = ui::dropdown(
            &apps
                .iter()
                .map(|(title, _)| title.as_str())
                .collect::<Vec<_>>(),
            0,
        );
        menu.set_widget_name("search-app");
        menu.update_property(&[gtk::accessible::Property::Label("Application")]);
        area.append(&menu);
        let host = ui::vbox(6);
        area.append(&host);
        include(ui, &host, &apps[0].1);
        let editor = ui.clone();
        menu.connect_selected_notify(move |menu| {
            if let Some((_, id)) = apps.get(menu.selected() as usize) {
                include(&editor, &host, id);
            }
        });
    } else {
        area.append(&ui::label("No visible desktop entries found.", "muted"));
    }
    let editor = ui.clone();
    let reset = ui::button("Show all applications", move || {
        editor.set("/search_hidden", Value::Null);
        editor.refresh();
    });
    reset.set_widget_name("search-restore");
    ui::row(
        area,
        "Hidden results",
        "Hiding an app leaves it installed and keeps shortcuts and default file handlers intact.",
        &reset,
    );
}
