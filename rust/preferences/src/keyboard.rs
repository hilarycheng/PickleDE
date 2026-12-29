//! Select the active XKB layout without replacing input method entries.
use crate::{
    shared::{self, Field},
    ui::{self, Model},
};
use gtk::prelude::*;

const INPUT: &str = "org.gnome.desktop.input-sources";
const KEYBOARD: &str = "org.gnome.desktop.peripherals.keyboard";
type Sources = Vec<(String, String)>;

fn choices(rules: &str) -> Vec<(String, String)> {
    let valid = |s: &str| {
        !s.is_empty()
            && s.len() <= 512
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    };
    let mut section = "";
    let mut out = Vec::new();
    for line in rules.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('!') {
            section = header.trim();
            continue;
        }
        let Some((name, text)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        if !valid(name) {
            continue;
        }
        let (id, title) = match section {
            "layout" => (name.to_owned(), text.trim()),
            "variant" => {
                let Some((layout, title)) = text.trim().split_once(':') else {
                    continue;
                };
                if !valid(layout) {
                    continue;
                }
                (format!("{layout}+{name}"), title.trim())
            }
            _ => continue,
        };
        if !title.is_empty() {
            let label = format!("{title}  ·  {id}");
            out.push((id, label));
        }
    }
    out.sort_unstable_by(|a, b| a.1.cmp(&b.1));
    out
}

// Match the bridge, including a current index pointing to a non-XKB source.
fn slot(sources: &Sources, current: usize) -> Option<usize> {
    let start = current.min(sources.len());
    (start..sources.len())
        .chain(0..start)
        .find(|&i| sources[i].0 == "xkb")
}

fn selected(sources: &Sources, current: usize, id: &str) -> Sources {
    let mut next = sources.clone();
    if let Some(at) = slot(sources, current) {
        if let Some(other) = sources
            .iter()
            .position(|(kind, name)| kind == "xkb" && name == id)
        {
            next.swap(at, other);
        } else {
            next[at].1 = id.to_owned();
        }
    } else if id != "us" {
        next.push(("xkb".to_owned(), id.to_owned()));
    }
    next
}

fn layout(ui: &Model, area: &gtk::Box) -> Option<()> {
    let field = Field::read(ui, INPUT, "sources")?;
    let sources = field.value.get::<Sources>()?;
    let current = Field::read(ui, INPUT, "current")
        .and_then(|key| key.value.get::<u32>())
        .unwrap_or(0) as usize;
    let active = slot(&sources, current).map_or("us", |i| sources[i].1.as_str());
    let rules = std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").ok()?;
    let mut items = choices(&rules);
    if items.is_empty() {
        return None;
    }
    let index = items
        .iter()
        .position(|(id, _)| id == active)
        .unwrap_or_else(|| {
            items.push((active.to_owned(), format!("Current  ·  {active}")));
            items.len() - 1
        });
    let picker = ui::dropdown(
        &items
            .iter()
            .map(|(_, label)| label.as_str())
            .collect::<Vec<_>>(),
        index,
    );
    picker.set_widget_name("keyboard-layout");
    picker.set_sensitive(field.writable);
    picker.update_property(&[gtk::accessible::Property::Label("Keyboard layout")]);
    ui::row(
        area,
        "Active layout",
        if field.writable {
            "Change the active XKB layout. Choosing another configured layout swaps the two."
        } else {
            "The input source list is read-only."
        },
        &picker,
    );
    let editor = ui.clone();
    picker.connect_selected_notify(move |menu| {
        if let Some((id, _)) = items.get(menu.selected() as usize) {
            field.change(&editor, selected(&sources, current, id));
        }
    });
    Some(())
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Keyboard",
        "Apply saves the layout and key repeat settings. Existing input methods, XKB options and shortcuts stay intact.",
    );
    if layout(ui, area).is_none() {
        area.append(&ui::label(
            "Layout selection needs the input source schema and the installed XKB layout list.",
            "muted",
        ));
    }
    shared::toggle(
        ui,
        area,
        KEYBOARD,
        "repeat",
        "Repeat keys",
        "Repeat a key when held down.",
    );
    shared::number(
        ui,
        area,
        KEYBOARD,
        "delay",
        "Initial delay",
        "Milliseconds before repeating.",
        (0, 10_000, 10),
    );
    shared::number(
        ui,
        area,
        KEYBOARD,
        "repeat-interval",
        "Repeat interval",
        "Milliseconds between repeats. A shorter interval is faster.",
        (4, 1_000, 1),
    );
    for (target, detail) in [
        ("Input Method", "Manage Fcitx5 and test typing."),
        ("Shortcuts", "Edit desktop key combinations."),
    ] {
        let editor = ui.clone();
        ui::row(
            area,
            target,
            detail,
            &ui::button("Open", move || editor.go(target)),
        );
    }
    ui.action(
        area,
        "Other input sources",
        "Manage additional input sources in the optional system editor.",
        "Open editor",
        &["picklede-tools", "system-panel", "keyboard"],
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_layouts_and_variants_only() {
        let choices = choices(
            "! model\n pc105  Model\n! layout\n us  English (US)\n ! variant\n intl us: International\n invalid unknown\n /path us: Invalid\n bad ../x: Invalid\n! option\n opt  Other",
        );
        assert_eq!(
            choices.iter().map(|i| i.0.as_str()).collect::<Vec<_>>(),
            ["us", "us+intl"]
        );
    }
    #[test]
    fn layouts_preserve_non_keyboard_entries_and_wrap() {
        let xkb = |v: &str| ("xkb".to_owned(), v.to_owned());
        let ime = ("ibus".to_owned(), "cangjie".to_owned());
        let sources = vec![xkb("gb"), ime.clone(), xkb("us")];
        assert_eq!(slot(&sources, 1), Some(2));
        assert_eq!(slot(&sources, 99), Some(0));
        assert_eq!(
            selected(&sources, 1, "gb"),
            [xkb("us"), ime.clone(), xkb("gb")]
        );
        assert_eq!(
            selected(&sources, 2, "de+neo"),
            [xkb("gb"), ime.clone(), xkb("de+neo")]
        );
        assert_eq!(selected(&vec![ime.clone()], 0, "fr"), [ime, xkb("fr")]);
        assert!(selected(&vec![], 0, "us").is_empty());
    }
}
