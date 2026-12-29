//! On-demand PulseAudio controls for inputs. No audio stream is opened.
use crate::{
    config, services,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::{env, ffi::OsStr, time::Duration};
const NORMAL: u32 = 65536;

pub(super) async fn pactl(args: &[&str]) -> Result<String> {
    ensure!(
        config::in_session(),
        "Audio controls require a PickleDE session."
    );
    let server = env::var("PULSE_SERVER")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("unix:{}/pulse/native", glib::user_runtime_dir().display()));
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    );
    launcher.setenv("LC_ALL", "C.UTF-8", true);
    launcher.setenv("LANGUAGE", "C", true);
    let mut cmd = vec!["pactl", "--server", &server];
    cmd.extend_from_slice(args);
    let child = launcher
        .spawn(&cmd.into_iter().map(OsStr::new).collect::<Vec<_>>())
        .context("Install pulseaudio-utils for microphone and card controls.")?;
    let Ok(done) =
        glib::future_with_timeout(Duration::from_secs(4), child.communicate_utf8_future(None))
            .await
    else {
        child.force_exit();
        anyhow::bail!("The audio service timed out. Refresh to check device status.");
    };
    let (out, _) = done?;
    ensure!(
        child.is_successful(),
        "Could not complete the audio request. Check PipeWire or PulseAudio and refresh."
    );
    Ok(out.unwrap_or_default().trim().into())
}

#[derive(Debug, Clone, PartialEq)]
struct Source {
    index: u32,
    name: String,
    title: String,
    muted: bool,
    volume: Vec<u32>,
}
impl Source {
    fn parse(item: &Value) -> Option<Self> {
        let name = item["name"].as_str()?;
        if item["properties"]["device.class"] == "monitor"
            || name.ends_with(".monitor")
            || name.is_empty()
            || name.starts_with('-')
        {
            return None;
        }
        let volume = item["channel_map"]
            .as_str()?
            .split(',')
            .map(|channel| {
                item["volume"][channel.trim()]["value"]
                    .as_u64()?
                    .try_into()
                    .ok()
            })
            .collect::<Option<Vec<u32>>>()?;
        if !(1..=32).contains(&volume.len()) {
            return None;
        }
        Some(Self {
            index: item["index"].as_u64()?.try_into().ok()?,
            name: name.into(),
            title: item["description"].as_str().unwrap_or(name).into(),
            muted: item["mute"].as_bool()?,
            volume,
        })
    }
    fn peak(&self) -> u32 {
        self.volume.iter().copied().max().unwrap_or(0)
    }
    fn percent(&self) -> u32 {
        ((u64::from(self.peak()) * 100 + 32768) / 65536) as u32
    }
    fn scale(&self, percent: u32) -> Vec<u32> {
        let target = (percent.min(100) * NORMAL + 50) / 100;
        let peak = u64::from(self.peak());
        self.volume
            .iter()
            .map(|&v| {
                if peak == 0 {
                    target
                } else {
                    ((u64::from(v) * u64::from(target) + peak / 2) / peak) as u32
                }
            })
            .collect()
    }
}

async fn inputs() -> Result<(Vec<Source>, String)> {
    let raw = pactl(&["--format=json", "list", "sources"]).await?;
    let values: Vec<Value> =
        serde_json::from_str(&raw).context("The audio service returned an invalid source list.")?;
    let items = values.iter().filter_map(Source::parse).collect::<Vec<_>>();
    let selected = if items.is_empty() {
        String::new()
    } else {
        pactl(&["get-default-source"]).await?
    };
    Ok((items, selected))
}

#[derive(Clone, Copy)]
enum Action {
    Default,
    Mute,
    Level(u32),
}
async fn set(source: &Source, action: Action, default: &str) -> Result<()> {
    let (latest, current) = inputs().await?;
    ensure!(
        latest.contains(source) && default == current,
        "Audio inputs changed. Refresh before continuing."
    );
    let id = source.index.to_string();
    match action {
        Action::Default => {
            pactl(&["set-default-source", &source.name]).await?;
        }
        Action::Mute => {
            pactl(&["set-source-mute", &id, if source.muted { "0" } else { "1" }]).await?;
        }
        Action::Level(percent) => {
            let levels = source
                .scale(percent)
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>();
            let mut args = vec!["set-source-volume", id.as_str()];
            args.extend(levels.iter().map(String::as_str));
            pactl(&args).await?;
        }
    }
    let (after, selected) = inputs().await?;
    let updated = after
        .iter()
        .find(|s| s.index == source.index && s.name == source.name)
        .context("Input disconnected. Refresh to check.")?;
    ensure!(
        match action {
            Action::Default => selected == source.name,
            Action::Mute => updated.muted != source.muted,
            Action::Level(level) => updated.percent().abs_diff(level) <= 1,
        },
        "The server returned a different setting. Refresh to check the microphone."
    );
    Ok(())
}

fn controls(ui: &Model, area: &gtk::Box, source: Source, default: &str) {
    let card = ui::vbox(6);
    card.add_css_class("card");
    let active = source.name == default;
    let select = gtk::Button::with_label(if active {
        "Default input"
    } else {
        "Use as default"
    });
    select.set_sensitive(!active);
    let state = if source.muted { "Muted" } else { "Input on" };
    ui::row(
        &card,
        &source.title,
        &format!("{state}  ·  {}%  ·  {}", source.percent(), source.name),
        &select,
    );
    let line = ui::hbox(6);
    let level = gtk::SpinButton::with_range(0., 100., 1.);
    level.set_widget_name(&format!("mic-level-{}", source.index));
    level.set_value(source.percent().min(100).into());
    level.update_property(&[gtk::accessible::Property::Label("Input volume percentage")]);
    let apply = gtk::Button::with_label("Set volume");
    let mute = gtk::Button::with_label(if source.muted { "Unmute" } else { "Mute" });
    line.append(&level);
    line.append(&ui::label("%", "muted"));
    line.append(&apply);
    line.append(&mute);
    card.append(&line);
    area.append(&card);
    for (button, name, action) in [
        (select, "default", Action::Default),
        (apply, "apply", Action::Level(0)),
        (mute, "mute", Action::Mute),
    ] {
        button.set_widget_name(&format!("mic-{name}-{}", source.index));
        let (editor, weak, input, level, default) = (
            ui.clone(),
            area.downgrade(),
            source.clone(),
            level.clone(),
            default.to_owned(),
        );
        button.connect_clicked(move |b| {
            if !b.is_sensitive() {
                return;
            }
            let Some(body) = weak.upgrade() else { return };
            let op = match action {
                Action::Level(_) => Action::Level(level.value_as_int() as u32),
                other => other,
            };
            let (editor, weak, input, default) =
                (editor.clone(), weak.clone(), input.clone(), default.clone());
            body.set_sensitive(false);
            glib::spawn_future_local(async move {
                let result = set(&input, op, &default).await;
                if weak.upgrade().is_some_and(|a| a.root().is_some()) {
                    editor.refresh();
                    match result {
                        Ok(()) => editor.note("Microphone updated.", false),
                        Err(error) => editor.note(&error.to_string(), true),
                    }
                }
            });
        });
    }
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Microphones",
        "Use as default, Mute and Set volume take effect immediately. This page never records sound.",
    );
    let editor = ui.clone();
    ui::row(
        area,
        "Output devices",
        "Use Sound for speakers and headphones.",
        &ui::button("Sound", move || editor.go("Sound")),
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Audio inputs are unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("mic-refresh");
    area.append(&refresh);
    let editor = ui.clone();
    let weak = area.downgrade();
    services::load(area, async move {
        let result = inputs().await;
        let Some(area) = weak.upgrade().filter(|a| a.root().is_some()) else {
            return;
        };
        match result {
            Ok((items, selected)) => {
                if items.is_empty() {
                    area.append(&ui::label("No input devices found.", "muted"));
                }
                for source in items {
                    controls(&editor, &area, source, &selected);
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
    fn input_level_preserves_channel_order_balance_and_excludes_monitors() {
        let mut data = json!({"name":"mic","index":5,"mute":false,"channel_map":"right,left",
            "volume":{"left":{"value":1000},"right":{"value":2000}}});
        let mut input = Source::parse(&data).unwrap();
        assert_eq!(input.scale(50), [32768, 16384]);
        input.volume.fill(0);
        assert_eq!(input.scale(125), [65536, 65536]);
        data["properties"] = json!({"device.class":"monitor"});
        assert!(Source::parse(&data).is_none());
        data["properties"] = json!({});
        data["name"] = json!("sink.monitor");
        assert!(Source::parse(&data).is_none());
        data["name"] = json!("speaker");
        data["channel_map"] = json!("missing");
        assert!(Source::parse(&data).is_none());
    }
}
