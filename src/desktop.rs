use crate::{
    ServerState, output_size,
    space::Space,
    tree::{Id, Rect, Scene},
};
use smithay::backend::{allocator::Fourcc, renderer::Offscreen};
use smithay::reexports::wayland_server::{Resource, protocol::wl_output};

use std::time::{Duration, Instant};

pub const MAX_OUTPUTS: usize = 4;

#[derive(Clone, Copy)]
struct OutputPreview {
    token: u64,
    previous: bool,
    expires: Instant,
}
struct SettingsReturn {
    editor: Id,
    workspace: usize,
    focus: Option<Id>,
}

pub struct Desktop {
    pub spaces: [Space; 10],
    pub active: usize,
    pub visible: Vec<usize>,
    pub assigned: [usize; 10],
    pub vertical: bool,
    preview: Option<OutputPreview>,
    settings_return: Option<SettingsReturn>,
    pub app_keys: std::collections::BTreeMap<Id, String>,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            spaces: Default::default(),
            active: 0,
            visible: vec![0],
            assigned: [0; 10],
            vertical: false,
            preview: None,
            settings_return: None,
            app_keys: Default::default(),
        }
    }
}

impl Desktop {
    pub fn current(&self) -> &Space {
        &self.spaces[self.active]
    }
    pub fn current_mut(&mut self) -> &mut Space {
        &mut self.spaces[self.active]
    }
    // Activation is visual state only. Never infer seat or clipboard ownership from it.
    pub fn keep_activation(
        &self,
        id: Id,
        rules: &[crate::placement::Rule],
        app: impl FnOnce() -> String,
    ) -> bool {
        if !self
            .spaces
            .iter()
            .enumerate()
            .any(|(index, space)| space.focus == Some(id) && !self.visible.contains(&index))
        {
            return false;
        }
        let app = self.app_keys.get(&id).cloned().unwrap_or_else(app);
        !app.is_empty()
            && rules
                .iter()
                .find(|r| r.matches(&app))
                .is_some_and(|r| r.focus_policy == crate::config::FocusPolicy::KeepActive)
    }

    pub fn locate(&self, id: Id) -> Option<usize> {
        self.spaces.iter().position(|space| space.contains(id))
    }
    pub fn recall_settings(&mut self, id: Id, workspace: usize) {
        let origin = SettingsReturn {
            editor: id,
            workspace: self.active,
            focus: self.current().focus,
        };
        self.spaces[workspace].reveal(id);
        self.select(id);
        if origin.workspace != self.active {
            self.settings_return = Some(origin);
        }
    }

    pub fn unmap(&mut self, id: Id) {
        self.app_keys.remove(&id);
        let focused = self.current().focus == Some(id);
        for space in &mut self.spaces {
            // Remove the dialog while its parent link is still available.
            if space.contains(id) {
                space.remove(id);
            }
            space
                .transient_for
                .retain(|&child, parent| child != id && *parent != id);
        }
        if let Some(origin) = self.settings_return.take_if(|r| r.editor == id)
            && focused
        {
            self.switch(origin.workspace);
            if let Some(previous) = origin.focus
                && self.current().contains(previous)
                && !self.current().hidden(previous)
                && self.current().fullscreen.is_none()
            {
                self.current_mut().select(previous);
            }
        }
    }
    pub fn select(&mut self, id: Id) {
        if let Some(ws) = self.locate(id) {
            self.switch(ws);
            // Clicking a visible neighbor of a regional fullscreen window restores tiling.
            if self.current().fullscreen.is_some_and(|owner| owner != id) {
                self.current_mut().fullscreen = None;
            }
            self.current_mut().select(id);
            self.manual_focus();
        }
    }

    // Only explicit navigation cancels a return. Temporary child dialogs can take focus.
    pub fn manual_focus(&mut self) {
        let Some(origin) = &self.settings_return else {
            return;
        };
        let mut focus = self.current().focus;
        while let Some(id) = focus {
            if id == origin.editor {
                return;
            }
            focus = self.current().transient_for.get(&id).copied();
        }
        self.settings_return = None;
    }

    pub fn switch(&mut self, ws: usize) {
        if self.active != ws {
            self.settings_return = None;
            self.current_mut().finish_switch();
        }
        self.visible[self.assigned[ws]] = ws;
        self.active = ws;
    }
    pub fn move_to(&mut self, ws: usize) -> Result<(), &'static str> {
        let current = self.current_mut();
        let id = current.focus.ok_or("no focused window")?;
        self.transfer(id, ws);
        Ok(())
    }

    pub fn transfer(&mut self, id: Id, ws: usize) {
        let Some(source) = self.locate(id) else {
            return;
        };
        if ws != source {
            self.settings_return.take_if(|r| r.editor == id);
            let (left, right) = self.spaces.split_at_mut(ws.max(source));
            if ws > source {
                left[source].transfer(id, &mut right[0])
            } else {
                right[0].transfer(id, &mut left[ws])
            }
        }
    }
    pub fn move_workspace(&mut self, ws: usize, head: usize) {
        let old = self.assigned[ws];
        if head == old {
            return;
        }
        let displaced = self.visible[head];
        if self.visible[old] == ws {
            self.assigned[displaced] = old;
            self.visible[old] = displaced;
        }
        self.assigned[ws] = head;
        self.visible[head] = ws;
        if self.active == displaced && !self.visible.contains(&displaced) {
            self.active = ws;
        }
    }
    fn count(&mut self, count: usize, additions: Vec<usize>) {
        for ws in additions {
            self.assigned[ws] = self.visible.len();
            self.visible.push(ws);
        }
        self.visible.truncate(count);
        for head in &mut self.assigned {
            if *head >= count {
                *head = 0
            }
        }
        self.switch(self.active);
    }
    pub fn origin(&self, index: usize) -> (i32, i32) {
        let (width, height) = output_size();
        if self.vertical {
            (0, height * index as i32)
        } else {
            (width * index as i32, 0)
        }
    }
    pub fn size(&self) -> (i32, i32) {
        let (x, y) = self.origin(self.visible.len() - 1);
        let (width, height) = output_size();
        (x + width, y + height)
    }
    pub fn scene(&self, areas: &[Rect], placement: &crate::placement::Placement) -> Scene {
        let mut result = Scene::default();
        let size = output_size();
        for (index, ws) in self.visible.iter().enumerate() {
            let area = if self.spaces[*ws].fullscreen.is_some() {
                Rect::from_size(size.into())
            } else {
                areas[index]
            };
            let space = &self.spaces[*ws];
            let mut scene = space.scene(area);
            if let Some(owner) = space.fullscreen.or(space.maximized)
                && let Some(region) = placement.group(owner).and_then(|group| group.region)
                && region.size != size.into()
            {
                // Use the original layout so neighbors never expand into the protected region.
                let outside = |id, rect| {
                    let bounds = placement.group(id).and_then(|g| g.region).unwrap_or(rect);
                    id != owner && !bounds.overlaps(region)
                };
                let background = space.regular_scene(areas[index]);
                // Restore neighboring tiles before adding the floating layer exactly once.
                scene.windows.truncate(1);
                scene
                    .windows
                    .extend(background.windows.into_iter().filter(|&(id, r)| {
                        (space.fullscreen.is_none() && space.floating(id)) || outside(id, r)
                    }));
                scene.headers.extend(
                    background
                        .headers
                        .into_iter()
                        .filter(|&(id, r, _)| outside(id, r)),
                );
            }
            let offset = smithay::utils::Point::from(self.origin(index));
            for (id, mut rect) in scene.windows {
                rect.loc += offset;
                result.windows.push((id, rect));
            }
            for (id, mut rect, selected) in scene.headers {
                rect.loc += offset;
                result.headers.push((id, rect, selected));
            }
        }
        result
    }
}

pub fn number(s: &str, limit: usize) -> Result<usize, &'static str> {
    s.parse::<usize>()
        .ok()
        .filter(|n| *n > 0 && *n <= limit)
        .map(|n| n - 1)
        .ok_or("number out of range")
}

impl ServerState {
    pub fn outputs(&mut self, count: usize, vertical: bool) -> Result<(), String> {
        #[cfg(feature = "standalone")]
        if self.direct.as_ref().is_some_and(|d| count != d.count()) {
            return Err("the output count follows connected displays".into());
        }
        if !(1..=MAX_OUTPUTS).contains(&count) || (self.native && count != 1) {
            return Err("expected 1 to 4 virtual outputs or one native output".into());
        }
        // Check every requested output before reallocating buffers or revoking a stream.
        let needed = count.saturating_sub(self.desktop.visible.len());
        let additions: Vec<_> = (0..self.desktop.spaces.len())
            .filter(|ws| !self.desktop.visible.contains(ws))
            .filter(|ws| {
                !self
                    .placement
                    .groups
                    .values()
                    .any(|g| g.output_lock && g.workspace == *ws)
            })
            .take(needed)
            .collect();
        if additions.len() != needed {
            return Err("not enough workspaces without output locks".into());
        }
        let (width, height) = output_size();
        let size = if vertical {
            (width, count as i32 * height)
        } else {
            (count as i32 * width, height)
        };
        if self.desktop.size() != size {
            self.revoke_sharing();
            self.frame_damage = None;
            if self.gpu.is_none() && self.framebuffer.width() > 1 {
                self.framebuffer = self
                    .renderer
                    .create_buffer(Fourcc::Argb8888, size.into())
                    .map_err(|e| e.to_string())?;
            }
        }
        // Hotplug and explicit output changes supersede an older confirmation dialog.
        self.desktop.preview = None;
        self.desktop.count(count, additions);
        // A disconnected connector must not pin its fallback workspace to another monitor.
        let names: Vec<_> = (0..count).map(|i| self.output_name(i)).collect();
        for group in self.placement.groups.values_mut() {
            if group
                .locked_monitor
                .as_ref()
                .is_some_and(|name| *name != names[self.desktop.assigned[group.workspace]])
            {
                group.output_lock = false;
                group.locked_monitor = None;
            }
        }
        self.desktop.vertical = vertical;
        self.output_info();
        while self.globals.len() < count {
            self.globals.push(
                self.handle
                    .create_global::<Self, wl_output::WlOutput, _>(4, self.globals.len()),
            );
        }
        while self.globals.len() > count {
            self.handle
                .remove_global::<Self>(self.globals.pop().unwrap());
        }
        self.bound_outputs
            .retain(|(i, o)| *i < count && o.is_alive());
        for (index, output) in &self.bound_outputs {
            let (x, y) = self.desktop.origin(*index);
            output.geometry(
                x,
                y,
                0,
                0,
                wl_output::Subpixel::Unknown,
                "PickleDE".into(),
                self.output_model().into(),
                wl_output::Transform::Normal,
            );
            self.send_mode(output, *index);
            if output.version() >= 2 {
                output.done()
            }
        }
        let p = self
            .host
            .as_ref()
            .and_then(|host| host.pointer_on(size))
            .map(Into::into)
            .unwrap_or_else(|| self.pointer.current_location());
        self.pointer_motion(
            (p.x.min((size.0 - 1) as f64), p.y.min((size.1 - 1) as f64)).into(),
            self.started.elapsed().as_millis() as u32,
        );
        self.repaint = true;
        Ok(())
    }

    pub fn previewing_outputs(&self) -> bool {
        self.desktop.preview.is_some()
    }

    pub fn restore_outputs(&mut self) -> Result<(), String> {
        if let Some(trial) = self.desktop.preview {
            self.outputs(self.desktop.visible.len(), trial.previous)?;
        }
        Ok(())
    }

    pub fn expire_outputs(&mut self, now: Instant) {
        if self
            .desktop
            .preview
            .is_some_and(|trial| trial.expires <= now)
            && let Err(error) = self.restore_outputs()
        {
            eprintln!("PickleDE: failed to restore output arrangement: {error}");
        }
    }

    pub fn desktop_command(&mut self, words: &[&str]) -> Result<bool, String> {
        let n = self.desktop.visible.len();
        let previous = self.desktop.visible.clone();
        match words {
            ["switch", direction @ ("next" | "previous")] => {
                let held = self.keyboard.modifier_state().alt;
                self.desktop
                    .current_mut()
                    .switch_recent(*direction == "previous", held)?;
                self.desktop.manual_focus();
            }
            ["workspace", w] => self.desktop.switch(number(w, 10)?),
            ["move", "workspace", w] => self.move_unlocked(number(w, 10)?)?,
            ["move", "output", i] => self.move_unlocked(self.desktop.visible[number(i, n)?])?,
            ["workspace", "output", i] => {
                let head = number(i, n)?;
                if !self.can_exchange(self.desktop.active, head) {
                    return Err("output locked".into());
                }
                self.desktop.move_workspace(self.desktop.active, head)
            }
            ["focus", "output", i] => self.desktop.switch(self.desktop.visible[number(i, n)?]),
            ["focus", "window", value] => {
                let id = value.parse::<Id>().map_err(|_| "invalid window ID")?;
                let ws = self.desktop.locate(id).ok_or("unknown window ID")?;
                if ws != self.desktop.active
                    && self
                        .windows
                        .iter()
                        .any(|(window, top)| *window == id && Self::settings_window(top))
                {
                    self.desktop.recall_settings(id, ws);
                } else {
                    self.desktop.spaces[ws].reveal(id);
                    self.desktop.select(id);
                }
            }
            [
                "outputs",
                "preview",
                count,
                axis @ ("horizontal" | "vertical"),
                id,
            ] => {
                let token = id.parse::<u64>().map_err(|_| "invalid preview ID")?;
                let previous = self.desktop.vertical;
                let vertical = *axis == "vertical";
                if token == 0
                    || n < 2
                    || number(count, MAX_OUTPUTS)? + 1 != n
                    || previous == vertical
                {
                    return Err("the display arrangement changed or is unavailable".into());
                }
                if self.previewing_outputs() || self.access.enabled {
                    return Err("finish the current display preview or screen sharing first".into());
                }
                self.outputs(n, vertical)?;
                self.desktop.preview = Some(OutputPreview {
                    token,
                    previous,
                    expires: Instant::now() + Duration::from_secs(15),
                });
            }
            ["outputs", action @ ("keep" | "revert"), id] => {
                self.expire_outputs(Instant::now());
                let token = id.parse::<u64>().map_err(|_| "invalid preview ID")?;
                if self
                    .desktop
                    .preview
                    .is_none_or(|p| p.token != token || p.expires <= Instant::now())
                {
                    return Err("the display preview is no longer active".into());
                }
                if *action == "keep" {
                    self.desktop.preview = None;
                } else {
                    self.restore_outputs()?;
                }
            }
            ["outputs", count] => {
                self.outputs(number(count, MAX_OUTPUTS)? + 1, self.desktop.vertical)?
            }
            ["outputs", count, axis @ ("horizontal" | "vertical")] => {
                self.outputs(number(count, MAX_OUTPUTS)? + 1, *axis == "vertical")?
            }
            _ => return Ok(false),
        }
        self.focus_after_navigation(&previous);
        Ok(true)
    }

    pub(super) fn focus_after_navigation(&mut self, previous: &[usize]) {
        let switched = previous != self.desktop.visible;
        if switched {
            // Axis, relative motion and buttons can follow a shortcut in the same
            // device batch. Rebuild hit targets before returning to the input loop.
            self.update_tiles();
            self.update_views();
            self.clip_titles();
        }
        self.focus_window();
        if switched {
            self.refresh_input_focus(true);
        }
    }
}
