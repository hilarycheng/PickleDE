//! A grabbed panel popup belongs to the layer surface that received the pointer press.
use super::*;

impl Screen {
    pub fn open_calendar(&mut self, p: Point, cfg: &Config, serial: u32) {
        let Some(head) = self.heads.get(&p.head) else {
            return;
        };
        let Some((width, bar_height)) = head.bar.size else {
            return;
        };
        let height = head.height / head.scale - bar_height - 12;
        let (w, h) = Calendar::size(cfg.font, width - 12, height, cfg.hk_holidays);
        if w < 120 || h < 96 {
            return;
        }
        let Some(month) = glib::DateTime::now_local()
            .ok()
            .and_then(|now| Calendar::new(&now))
        else {
            return;
        };
        self.open_grabbed(p, serial, month.scene(w, h, cfg.font), Some(month));
    }

    pub fn open_radio_menu(&mut self, p: Point, cfg: &Config, serial: u32, items: Vec<Chip>) {
        let Some(head) = self.heads.get(&p.head) else {
            return;
        };
        let Some((width, bar_height)) = head.bar.size else {
            return;
        };
        let mut scene = self.text.menu(cfg, items, (width - 12).max(1));
        scene.constrain_menu(head.height / head.scale - bar_height - 12);
        self.open_grabbed(p, serial, scene, None);
    }

    fn open_grabbed(&mut self, p: Point, serial: u32, scene: Scene, month: Option<Calendar>) {
        let head = &self.heads[&p.head];
        let Some((width, bar_height)) = head.bar.size else {
            return;
        };
        let (w, h) = (scene.w, scene.h);
        let item = if month.is_some() {
            Item::Clock
        } else {
            Item::Radio
        };
        let owner = self
            .popup
            .take()
            .filter(|old| old.head == p.head && p.kind == Kind::Menu)
            .map(|old| Box::new(old.strip));
        let parent = owner.as_deref().unwrap_or(&head.bar);
        let Some(role) = parent.layer() else { return };
        let wire = &self.wire;
        let surface = wire.compositor.create_surface(&wire.queue, ());
        let shell = wire.desktop.get_xdg_surface(&surface, &wire.queue, ());
        let pos = wire.desktop.create_positioner(&wire.queue, ());
        pos.set_size(w, h);
        let center = parent
            .scene
            .as_ref()
            .and_then(|s| {
                s.nodes
                    .iter()
                    .find(|n| n.chip.target == Target::Widget(item))
            })
            .map_or(p.x as i32, |n| n.x + n.w / 2);
        let x = if owner.is_some() {
            0
        } else {
            (center - w / 2).clamp(6, (width - w - 6).max(6))
        };
        pos.set_anchor_rect(x, 0, 1, if owner.is_some() { 1 } else { bar_height });
        pos.set_anchor(xdg_positioner::Anchor::BottomLeft);
        pos.set_gravity(xdg_positioner::Gravity::BottomRight);
        pos.set_offset(0, 6);
        pos.set_constraint_adjustment(
            xdg_positioner::ConstraintAdjustment::SlideX
                | xdg_positioner::ConstraintAdjustment::SlideY,
        );
        // The compositor handles outside clicks without a screen-sized input layer.
        let popup = shell.get_popup(None, &pos, &wire.queue, ());
        role.get_popup(&popup);
        popup.grab(&wire.seat, serial);
        pos.destroy();
        surface.commit();
        self.popup = Some(Popup {
            head: p.head,
            strip: Strip::empty(
                surface,
                Role::Grabbed {
                    shell,
                    popup,
                    month,
                    _owner: owner,
                },
            ),
            scene,
            offset: 0,
        });
    }

    pub fn update_calendar(&mut self, cfg: &Config, target: Option<Target>) -> bool {
        self.change_calendar(cfg.font, |month| match target {
            Some(Target::Month(step)) => month.navigate(step),
            Some(Target::Holiday(day)) => month.select(day),
            None => glib::DateTime::now_local().is_ok_and(|now| month.refresh(&now)),
            _ => false,
        })
    }

    pub fn set_holidays(&mut self, schedule: crate::holidays::Schedule, font: i32) -> bool {
        self.change_calendar(font, |month| {
            month.holidays = Some(schedule);
            true
        })
    }

    fn change_calendar(&mut self, font: i32, change: impl FnOnce(&mut Calendar) -> bool) -> bool {
        let Some(view) = &mut self.popup else {
            return false;
        };
        let Role::Grabbed {
            month: Some(month), ..
        } = &mut view.strip.role
        else {
            return false;
        };
        let changed = change(month);
        if changed {
            view.scene = month.scene(view.scene.w, view.scene.h, font);
        }
        changed
    }
}
impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Screen {
    fn event(
        _: &mut Self,
        base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}
impl Dispatch<xdg_surface::XdgSurface, ()> for Screen {
    fn event(
        s: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event
            && let Some(view) = &mut s.popup
            && matches!(&view.strip.role, Role::Grabbed { shell, .. } if shell == surface)
        {
            surface.ack_configure(serial);
            view.strip.resize(view.scene.w as u32, view.scene.h as u32);
            s.events.push(Input::Draw);
        }
    }
}
impl Dispatch<xdg_popup::XdgPopup, ()> for Screen {
    fn event(
        s: &mut Self,
        surface: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, xdg_popup::Event::PopupDone)
            && s.popup.as_ref().is_some_and(
                |view| matches!(&view.strip.role, Role::Grabbed { popup, .. } if popup == surface),
            )
        {
            s.dismiss();
            s.events.push(Input::Draw);
        }
    }
}
delegate_noop!(Screen:ignore xdg_positioner::XdgPositioner);
