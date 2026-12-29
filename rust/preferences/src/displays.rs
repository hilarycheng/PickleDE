//! Live arrangement changes have their own confirmation, independent of Apply.
use crate::{
    config,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{glib, prelude::*};
use serde_json::Value;
use std::{
    cell::RefCell,
    io::Write,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Layout {
    count: usize,
    vertical: bool,
}

fn layout(state: &Value) -> Result<Layout> {
    let outputs = state["outputs"]
        .as_array()
        .context("Output list unavailable")?;
    ensure!((1..=4).contains(&outputs.len()), "Unsupported output count");
    let vertical = outputs
        .get(1)
        .is_some_and(|o| o["y"].as_i64().unwrap_or(0) > 0);
    let width = outputs[0]["width"]
        .as_u64()
        .context("Missing output width")?;
    let height = outputs[0]["height"]
        .as_u64()
        .context("Missing output height")?;
    ensure!(
        width > 0 && height > 0 && width <= i32::MAX as u64 && height <= i32::MAX as u64,
        "Invalid output size"
    );
    for (i, output) in outputs.iter().enumerate() {
        let i = i as u64;
        let (x, y) = if vertical {
            (0, i * height)
        } else {
            (i * width, 0)
        };
        ensure!(
            output["x"] == x
                && output["y"] == y
                && output["width"] == width
                && output["height"] == height,
            "Only a contiguous row or column of equal logical outputs is supported"
        );
    }
    Ok(Layout {
        count: outputs.len(),
        vertical,
    })
}

fn saved(path: &Path) -> Result<Option<Vec<u8>>> {
    ensure!(
        !path.is_symlink(),
        "The saved display layout is a symbolic link"
    );
    let data = config::regular(path)?;
    if let Some(bytes) = data.as_ref() {
        let (n, axis): (u8, String) =
            serde_json::from_slice(bytes).context("Invalid saved output layout")?;
        ensure!(
            (1..=4).contains(&n) && matches!(axis.as_str(), "horizontal" | "vertical"),
            "Unknown saved output layout"
        );
    }
    Ok(data)
}

struct Preview {
    id: String,
    old: Option<Vec<u8>>,
    original: Layout,
    axis: &'static str,
    timer: Option<glib::SourceId>,
}

impl Preview {
    fn start(original: Layout) -> Result<Self> {
        let old = saved(&config::root().join("outputs.json"))?;
        let axis = if original.vertical {
            "horizontal"
        } else {
            "vertical"
        };
        let id = glib::monotonic_time().to_string();
        config::ctl(&["outputs", "preview", &original.count.to_string(), axis, &id])?;
        Ok(Self {
            id,
            old,
            original,
            axis,
            timer: None,
        })
    }

    fn keep(&mut self) -> Result<()> {
        let path = config::root().join("outputs.json");
        let mut temp = tempfile::NamedTempFile::new_in(config::root())?;
        serde_json::to_writer(&mut temp, &(self.original.count, self.axis))?;
        temp.flush()?;
        ensure!(
            saved(&path)? == self.old,
            "The saved arrangement changed in another editor"
        );
        config::ctl(&["outputs", "keep", &self.id])?;
        self.id.clear();
        let result = if self.old.is_none() {
            temp.persist_noclobber(&path)
        } else {
            temp.persist(&path)
        };
        if let Err(error) = result {
            let axis = if self.original.vertical {
                "vertical"
            } else {
                "horizontal"
            };
            config::ctl(&["outputs", &self.original.count.to_string(), axis])
                .context("Could not save or restore the display arrangement")?;
            return Err(error).context("Could not save the display arrangement");
        }
        Ok(())
    }

    fn revert(&mut self) -> Result<()> {
        if !self.id.is_empty() {
            let id = std::mem::take(&mut self.id);
            config::ctl(&["outputs", "revert", &id])?;
        }
        Ok(())
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        let _ = self.revert();
    }
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Displays",
        "Preview the arrangement for 15 seconds. Keep saves it separately from Apply. Leaving this page cancels the preview.",
    );
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("display-refresh");
    ui::row(
        area,
        "Connected displays",
        "The first output stays primary. All displays share the login resolution.",
        &refresh,
    );
    let state = match config::query(&["query"]) {
        Ok(state) => state,
        Err(e) => {
            area.append(&ui::label(&e.to_string(), "danger"));
            return;
        }
    };
    let current = match layout(&state) {
        Ok(layout) => layout,
        Err(e) => {
            area.append(&ui::label(&e.to_string(), "muted"));
            return;
        }
    };
    for output in state["outputs"].as_array().unwrap() {
        let text = format!(
            "Display {}   ·   {} × {}   ·   Position {}, {}",
            output["id"], output["width"], output["height"], output["x"], output["y"]
        );
        area.append(&ui::label(&text, "heading"));
    }
    let editor = ui.clone();
    ui::row(
        area,
        "Login resolution",
        "Set the resolution for your next login. Rotation, mirroring and independent scaling are unavailable.",
        &ui::button("Layout", move || editor.go("Layout")),
    );
    if current.count == 1 {
        area.append(&ui::label(
            "Connect another display to change the arrangement.",
            "muted",
        ));
        return;
    }
    if state["sharing"] == true || (!config::in_session() && !config::preview()) {
        area.append(&ui::label(
            "Arrangement changes require a PickleDE session with screen sharing off.",
            "muted",
        ));
        return;
    }
    let active = Rc::new(RefCell::new(None::<Preview>));
    let controls = ui::hbox(8);
    let countdown = ui::label("Restoring in 15 seconds", "heading");
    countdown.set_hexpand(true);
    controls.append(&countdown);
    for (label, name, keep) in [
        ("Revert", "display-revert", false),
        ("Keep", "display-keep", true),
    ] {
        let editor = ui.clone();
        let active = active.clone();
        let button = ui::button(label, move || {
            let Some(mut preview) = active.take() else {
                return;
            };
            let result = if keep {
                preview.keep()
            } else {
                preview.revert()
            };
            drop(preview);
            editor.refresh();
            match result {
                Ok(()) if keep => editor.note("Display arrangement saved.", false),
                Ok(()) => editor.note("Previous display arrangement restored.", false),
                Err(e) => editor.note(&format!("{e:#}"), true),
            }
        });
        button.set_widget_name(name);
        controls.append(&button);
    }
    controls.set_visible(false);
    let start = gtk::Button::with_label(if current.vertical {
        "Preview row"
    } else {
        "Preview column"
    });
    start.set_widget_name("display-preview");
    ui::row(
        area,
        "Current arrangement",
        if current.vertical {
            "Column, top to bottom"
        } else {
            "Row, left to right"
        },
        &start,
    );
    area.append(&controls);
    let trial = active.clone();
    let again = start.downgrade();
    let row = controls.downgrade();
    let check = refresh.downgrade();
    area.connect_unmap(move |_| {
        if trial.take().is_some() {
            if let Some(button) = again.upgrade() {
                button.set_sensitive(true);
            }
            if let Some(button) = check.upgrade() {
                button.set_sensitive(true);
            }
            if let Some(controls) = row.upgrade() {
                controls.set_visible(false);
            }
        }
    });
    let editor = ui.clone();
    start.connect_clicked(move |button| {
        if active.borrow().is_some() {
            return;
        }
        let mut preview = match Preview::start(current) {
            Ok(value) => value,
            Err(error) => {
                editor.note(&format!("{error:#}"), true);
                return;
            }
        };
        button.set_sensitive(false);
        refresh.set_sensitive(false);
        controls.set_visible(true);
        editor.note("", false);
        let deadline = Instant::now() + Duration::from_secs(15);
        let active_weak = Rc::downgrade(&active);
        let label = countdown.downgrade();
        let model = Rc::downgrade(&editor);
        preview.timer = Some(glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(active) = active_weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let left = deadline
                .saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil() as u64;
            if left == 0 {
                if let Some(mut trial) = active.take() {
                    trial.timer.take();
                    let _ = trial.revert();
                }
                if let Some(editor) = model.upgrade() {
                    editor.refresh();
                    editor.note(
                        "Display preview expired. Check the current arrangement.",
                        false,
                    );
                }
                return glib::ControlFlow::Break;
            }
            if let Some(label) = label.upgrade() {
                label.set_label(&format!("Restoring in {left} seconds"));
            }
            glib::ControlFlow::Continue
        }));
        active.replace(Some(preview));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_existing_equal_contiguous_outputs_can_be_previewed() {
        let mut state = json!({"outputs":[{"width":800,"height":600,"x":0,"y":0},{"width":800,"height":600,"x":800,"y":0}]});
        assert!(!layout(&state).unwrap().vertical);
        state["outputs"][1]["x"] = 0.into();
        assert!(layout(&state).is_err());
        state["outputs"][1]["y"] = 600.into();
        assert!(layout(&state).unwrap().vertical);
        state["outputs"][1]["height"] = 480.into();
        assert!(layout(&state).is_err());
        assert!(layout(&json!({"outputs":[]})).is_err());
    }
}
