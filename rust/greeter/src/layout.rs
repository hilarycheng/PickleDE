use crate::{App, Menu};
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Control {
    Session,
    Other,
    Users,
    User,
    Password,
    Login,
    Radio,
    Power,
    Row(usize),
    Cancel,
    Confirm,
}
use Control::*;
pub type Rect = [f64; 4];
pub struct Layout {
    pub scale: f64,
    pub w: f64,
    pub h: f64,
    pub x: f64,
    pub y: f64,
    pub items: Vec<(Control, Rect)>,
}
impl Layout {
    pub fn new(a: &App) -> Self {
        let (w, h) = (a.size.0 as f64, a.size.1 as f64);
        let scale = (a.cfg["scale"].as_f64().unwrap() / 100.)
            .min(h / 560.)
            .min(w / 460.);
        let (w, h) = (w / scale, h / scale);
        let x = (w - 360.) / 2.;
        let extra = if a.other { 66. } else { 0. };
        let y = (h - 385. - extra) / 2. - 6.;
        let mut items = vec![(Session, [x, y + 90., 360., 44.])];
        if a.users.len() > 1 {
            items.push((Users, [x + 258., y + 174., 102., 34.]));
        } else if a.users.is_empty() && !a.account().is_empty() {
            items.push((Other, [x + 258., y + 174., 102., 34.]));
        }
        if a.other {
            items.push((User, [x, y + 239., 360., 42.]))
        }
        items.push((Password, [x, y + 244. + extra, 360., 44.]));
        items.push((Login, [x, y + 341. + extra, 360., 44.]));
        if a.cfg["radio"] == true {
            items.push((Radio, [24., h - 60., 142., 42.]))
        }
        items.push((Power, [w - 144., h - 60., 120., 42.]));
        match a.menu {
            Menu::Sessions | Menu::Users | Menu::Power => {
                let power = a.menu == Menu::Power;
                let n = if a.menu == Menu::Users {
                    a.users.len()
                } else if power {
                    a.ops.len()
                } else {
                    a.sessions.len()
                };
                let start = if a.menu == Menu::Users {
                    if let Row(i) = a.focus { (i / 7) * 7 } else { 0 }
                } else {
                    0
                };
                for i in start..n.min(start + 7) {
                    items.push((
                        Row(i),
                        if power {
                            [w - 296., h - 75. - 54. * (n - i) as f64, 272., 54.]
                        } else {
                            [x, y + 146. + 44. * (i - start) as f64, 360., 44.]
                        },
                    ))
                }
            }
            Menu::Confirm(_) => {
                items.push((Cancel, [x + 20., h / 2. + 15., 152., 44.]));
                items.push((Confirm, [x + 188., h / 2. + 15., 152., 44.]));
            }
            Menu::None => (),
        }
        Self {
            scale,
            w,
            h,
            x,
            y,
            items,
        }
    }
    pub fn rect(&self, c: Control) -> Rect {
        self.items.iter().find(|(k, _)| *k == c).unwrap().1
    }
    pub fn hit(&self, a: &App, (px, py): (f64, f64)) -> Option<Control> {
        let (px, py) = (px / self.scale, py / self.scale);
        self.items
            .iter()
            .rev()
            .find(|(k, [x, y, w, h])| {
                a.active(*k) && px >= *x && px < x + w && py >= *y && py < y + h
            })
            .map(|(k, _)| *k)
    }
}
