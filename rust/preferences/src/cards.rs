//! Explicit card profile switching through the PulseAudio compatibility service.
use crate::{
    config,
    microphones::pactl,
    services,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{glib, prelude::*};
use serde_json::Value;

#[derive(Clone, PartialEq, Debug)]
struct Card {
    index: u32,
    name: String,
    description: String,
    active: String,
    choices: Vec<(String, String)>,
}

fn available(data: &Value) -> bool {
    match &data["available"] {
        Value::Bool(b) => *b,
        Value::String(s) => matches!(s.as_str(), "yes" | "unknown"),
        Value::Null => true,
        _ => false,
    }
}
impl Card {
    fn parse(data: &Value) -> Option<Self> {
        let name = data["name"].as_str()?;
        let active = data["active_profile"]
            .as_str()
            .or_else(|| data["active_profile"]["name"].as_str())?;
        let mut choices = Vec::new();
        let mut add = |id: &str, info: &Value| {
            if !info.is_object()
                || !available(info)
                || id.is_empty()
                || id.starts_with('-')
                || id.chars().any(char::is_control)
            {
                return;
            }
            choices.push((id.into(), info["description"].as_str().unwrap_or(id).into()));
        };
        match &data["profiles"] {
            Value::Object(map) => {
                for (id, info) in map {
                    add(id, info);
                }
            }
            Value::Array(values) => {
                for info in values {
                    if let Some(id) = info["name"].as_str() {
                        add(id, info);
                    }
                }
            }
            _ => return None,
        }
        Some(Self {
            index: data["index"].as_u64()?.try_into().ok()?,
            name: name.into(),
            description: data["properties"]["device.description"]
                .as_str()
                .unwrap_or(name)
                .into(),
            active: active.into(),
            choices,
        })
    }
    async fn select(&self, id: &str) -> Result<()> {
        ensure!(
            self.active != id && self.choices.iter().any(|(name, _)| name == id),
            "Select a different, available profile."
        );
        ensure!(
            list().await?.contains(self),
            "The audio card changed. Refresh before switching."
        );
        pactl(&["set-card-profile", &self.index.to_string(), id]).await?;
        ensure!(
            list()
                .await?
                .iter()
                .any(|c| c.name == self.name && c.active == id),
            "The profile change was not confirmed. Refresh and check the device."
        );
        Ok(())
    }
}

async fn list() -> Result<Vec<Card>> {
    let text = pactl(&["--format=json", "list", "cards"]).await?;
    let cards: Vec<Value> = serde_json::from_str(&text).context("Unsupported audio card list.")?;
    let items = cards.iter().filter_map(Card::parse).collect::<Vec<_>>();
    ensure!(
        cards.is_empty() || !items.is_empty(),
        "No readable audio profiles. Use your system audio mixer."
    );
    Ok(items)
}

fn show(ui: &Model, area: &gtk::Box, card: Card) {
    area.append(&ui::label(&card.description, "heading"));
    area.append(&ui::label(
        &format!("Current profile  ·  {}", card.active),
        "muted",
    ));
    if card.choices.is_empty() {
        area.append(&ui::label("No available profiles.", "muted"));
        return;
    }
    let selected = card
        .choices
        .iter()
        .position(|(key, _)| *key == card.active)
        .unwrap_or(0);
    let menu = ui::dropdown(
        &card
            .choices
            .iter()
            .map(|(_, title)| title.as_str())
            .collect::<Vec<_>>(),
        selected,
    );
    menu.set_widget_name(&format!("profile-choice-{}", card.index));
    menu.update_property(&[gtk::accessible::Property::Label(&card.description)]);
    let line = ui::hbox(8);
    line.append(&menu);
    let button = gtk::Button::with_label("Use profile");
    button.set_widget_name(&format!("profile-save-{}", card.index));
    line.append(&button);
    area.append(&line);
    let editor = ui.clone();
    let weak = area.downgrade();
    button.connect_clicked(move |b| {
        if !b.is_sensitive() {
            return;
        }
        let Some((id, _)) = card.choices.get(menu.selected() as usize) else {
            return;
        };
        let Some(body) = weak.upgrade() else { return };
        let (editor, weak, card, id) = (editor.clone(), weak.clone(), card.clone(), id.clone());
        body.set_sensitive(false);
        glib::spawn_future_local(async move {
            let result = card.select(&id).await;
            if weak.upgrade().is_some_and(|a| a.root().is_some()) {
                editor.refresh();
                match result {
                    Ok(()) => editor.note("Audio profile activated.", false),
                    Err(error) => editor.note(&error.to_string(), true),
                }
            }
        });
    });
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Audio Profiles",
        "Switching a card profile can disconnect playback or microphones immediately. Finish calls and recordings first.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Playback devices",
        "Return to Sound to check the new outputs.",
        &ui::button("Sound", move || editor.go("Sound")),
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Audio profiles are unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("profiles-refresh");
    area.append(&refresh);
    let weak = area.downgrade();
    let editor = ui.clone();
    services::load(area, async move {
        let result = list().await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        match result {
            Ok(items) => {
                if items.is_empty() {
                    let message = ui::label("No audio cards found.", "muted");
                    message.set_widget_name("profiles-empty");
                    area.append(&message);
                }
                for card in items {
                    show(&editor, &area, card);
                }
            }
            Err(error) => area.append(&ui::label(&error.to_string(), "muted")),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn include_only_usable_profiles() {
        let mut value = json!({"index":2,"name":"test","profiles":{"stereo":{"available":true},"mono":{"available":"no"},"other":{"available":false}},"active_profile":"stereo"});
        let first = Card::parse(&value).unwrap();
        assert_eq!(first.choices, vec![("stereo".into(), "stereo".into())]);
        value["profiles"] =
            json!([{"name":"stereo","available":"unknown"},{"name":"hdmi","available":"yes"}]);
        value["active_profile"] = json!({"name":"stereo"});
        assert_eq!(Card::parse(&value).unwrap().choices.len(), 2);
    }
}
