use super::*;
use cairo::{Context, Format, ImageSurface};
use layout::{Control::*, Rect};
use pangocairo::{
    functions as pc,
    pango::{self, FontDescription, SCALE},
};
use std::{f64::consts::FRAC_PI_2, fs::File};
#[allow(dead_code)]
#[path = "../../panel/src/icon.rs"]
mod icon;

pub fn clock(v: &Value) -> String {
    let fmt = match if v["clock"] == "follow" {
        &v["panel"]
    } else {
        &v["clock"]
    }
    .as_str()
    {
        Some("short") => "%H:%M",
        Some("date") => "%a %Y-%m-%d   %H:%M",
        Some("off") => return String::new(),
        _ => "%a %Y-%m-%d   %H:%M:%S",
    };
    glib::DateTime::now_local()
        .and_then(|t| t.format(fmt))
        .map(|x| x.to_string())
        .unwrap_or_default()
}
type Color = [u8; 3];
fn color(c: &Context, [r, g, b]: Color, alpha: f64) {
    c.set_source_rgba(r as f64 / 255., g as f64 / 255., b as f64 / 255., alpha)
}
fn round(c: &Context, [x, y, w, h]: Rect, r: f64) {
    c.new_sub_path();
    for (i, (cx, cy)) in [
        (x + w - r, y + r),
        (x + w - r, y + h - r),
        (x + r, y + h - r),
        (x + r, y + r),
    ]
    .into_iter()
    .enumerate()
    {
        c.arc(cx, cy, r, (i as f64 - 1.) * FRAC_PI_2, i as f64 * FRAC_PI_2);
    }
    c.close_path()
}
fn pad([x, y, w, h]: Rect, p: f64) -> Rect {
    [x - p, y - p, w + 2. * p, h + 2. * p]
}
pub fn paint(a: &App) -> Result<File> {
    let (width, height) = a.size;
    let f = File::from(unsafe {
        std::os::fd::OwnedFd::from_raw_fd({
            let fd = libc::memfd_create(c"login".as_ptr(), libc::MFD_CLOEXEC);
            ensure!(fd >= 0);
            fd
        })
    });
    f.set_len((width * height * 4).into())?;
    let mem = unsafe { memmap2::MmapMut::map_mut(&f)? };
    let image = ImageSurface::create_for_data(
        mem,
        Format::ARgb32,
        width as i32,
        height as i32,
        width as i32 * 4,
    )?;
    let c = Context::new(&image)?;
    let l = Layout::new(a);
    let (x, y, w, h) = (l.x, l.y, l.w, l.h);
    c.scale(l.scale, l.scale);
    let [base, ink, key, surface] = [0, 1, 2, 3].map(|i| config::rgb(&a.cfg, i));
    let dark = base[0] as u32 * 299 + base[1] as u32 * 587 + base[2] as u32 * 114 < 128000;
    let error = if dark { [255, 158, 143] } else { [157, 30, 30] };
    let muted = [0, 1, 2].map(|i| ((ink[i] as u16 * 7 + base[i] as u16 * 3) / 10) as u8);
    let card = [0, 1, 2].map(|i| ((surface[i] as u16 * 2 + base[i] as u16 * 3) / 5) as u8);
    let solid = a.cfg["wallpaper"] == "solid";
    color(&c, base, if solid { 1. } else { 0.52 });
    c.paint()?;
    if !solid {
        color(&c, base, 0.91);
        round(
            &c,
            [x - 24., y - 16., 408., if a.other { 485. } else { 420. }],
            16.,
        );
        c.fill()?;
    }
    let layout = pc::create_layout(&c);
    let text = |s: &str, [tx, ty, tw, th]: Rect, size: f64, col: Color, align: i32| {
        let mut font = FontDescription::new();
        font.set_family("Inter, Cantarell, sans-serif");
        font.set_absolute_size(size * SCALE as f64);
        font.set_weight(if size >= 16. {
            pango::Weight::Semibold
        } else {
            pango::Weight::Medium
        });
        layout.set_font_description(Some(&font));
        layout.set_single_paragraph_mode(true);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_width((tw * SCALE as f64) as i32);
        layout.set_alignment(match align {
            1 => pango::Alignment::Center,
            2 => pango::Alignment::Right,
            _ => pango::Alignment::Left,
        });
        layout.set_text(s);
        let (_, lh) = layout.pixel_size();
        color(&c, col, 1.);
        c.move_to(tx, (ty + (th - lh as f64) / 2.).round());
        pc::show_layout(&c, &layout);
    };
    let button = |k: Control, r: Rect, fill: Color| -> Result<()> {
        round(&c, r, 8.);
        color(&c, fill, 1.);
        c.fill_preserve()?;
        color(&c, ink, 0.16);
        c.set_line_width(1.);
        c.stroke()?;
        if a.focus == k {
            round(&c, pad(r, 3.), 10.);
            color(
                &c,
                if k == Password && a.error.starts_with("Incorrect") {
                    error
                } else {
                    key
                },
                1.,
            );
            c.set_line_width(2.);
            c.stroke()?;
        }
        Ok(())
    };
    let greeting = a.cfg["greeting"].as_str().unwrap().trim();
    text(
        greeting,
        [
            26.,
            14.,
            w - if a.clock.is_empty() { 52. } else { 288. },
            32.,
        ],
        17.,
        ink,
        0,
    );
    text(&a.clock, [w - 254., 14., 228., 32.], 16., ink, 2);
    text("Sign in", [x, y, 360., 32.], 25., ink, 1);
    text(
        "Choose your desktop and log in.",
        [x, y + 34., 360., 23.],
        14.,
        muted,
        1,
    );
    text("Desktop session", [x, y + 65., 360., 20.], 13., ink, 0);
    button(Session, l.rect(Session), card)?;
    text(
        a.sessions
            .get(a.index)
            .map_or("No supported session", |s| &s.name),
        [x + 14., y + 90., 306., 44.],
        15.,
        ink,
        0,
    );
    color(&c, ink, 1.);
    c.set_line_width(1.7);
    c.move_to(x + 331., y + 110.);
    c.rel_line_to(5., 5.);
    c.rel_line_to(5., -5.);
    c.stroke()?;
    color(&c, ink, 0.14);
    c.rectangle(x, y + 155., 360., 1.);
    c.fill()?;
    color(&c, surface, 1.);
    round(&c, [x, y + 169., 44., 44.], 22.);
    c.fill()?;
    color(&c, key, 1.);
    c.arc(x + 22., y + 186., 4.4, 0., std::f64::consts::TAU);
    c.stroke()?;
    c.arc(
        x + 22.,
        y + 201.,
        8.,
        std::f64::consts::PI,
        std::f64::consts::TAU,
    );
    c.stroke()?;
    text(
        if a.other { "Other user" } else { a.account() },
        [x + 56., y + 169., 190., 44.],
        17.,
        ink,
        0,
    );
    if a.users.len() > 1 {
        button(Users, l.rect(Users), base)?;
        text("Users ▾", l.rect(Users), 13., ink, 1);
    } else if a.users.is_empty() && !a.account().is_empty() {
        button(Other, l.rect(Other), base)?;
        text(
            if a.other { "Cancel" } else { "Other user" },
            l.rect(Other),
            13.,
            muted,
            1,
        )
    }
    // Use the painted layout for selection offsets. The secret never enters Pango.
    let cursor = |control, value: &str, r: Rect| -> Result<()> {
        if a.focus != control || a.menu != Menu::None || a.attempt.is_some() {
            return Ok(());
        }
        let x_at = |byte: usize| {
            let index = if control == Password {
                a.secret
                    .text()
                    .get(..byte)
                    .map_or(value.len(), |s| s.chars().count() * "•".len())
            } else {
                byte
            };
            let x = if value.is_empty() {
                0.
            } else {
                layout.cursor_pos(index.min(value.len()) as i32).0.x() as f64 / SCALE as f64
            };
            r[0] + x.clamp(0., r[2] - 2.)
        };
        let (x1, x2) = if a.edit.field == Some(control) {
            (x_at(a.edit.anchor), x_at(a.edit.cursor))
        } else {
            let end = x_at(if control == Password {
                a.secret.text().len()
            } else {
                value.len()
            });
            (end, end)
        };
        color(&c, key, if x1 == x2 { 1. } else { 0.35 });
        c.rectangle(
            x1.min(x2),
            r[1] + (r[3] - 20.) / 2.,
            (x1 - x2).abs().max(1.5),
            20.,
        );
        c.fill()?;
        Ok(())
    };
    if a.other {
        text("Username", [x, y + 216., 360., 20.], 13., ink, 0);
        button(User, l.rect(User), card)?;
        text(
            if a.username.is_empty() {
                "Enter username"
            } else {
                &a.username
            },
            [x + 13., y + 239., 334., 42.],
            15.,
            if a.username.is_empty() { muted } else { ink },
            0,
        );
        cursor(User, &a.username, [x + 13., y + 239., 334., 42.])?;
    }
    let mut field = l.rect(Password);
    let py = field[1];
    text("Password", [x, py - 25., 360., 20.], 13., ink, 0);
    if let Some(t) = a.bounce {
        field[0] += [-8., 7., -5., 3.][(t.elapsed().as_millis() / 95).min(3) as usize]
    }
    button(Password, field, card)?;
    let mask = "•".repeat(a.secret.count().min(32));
    text(
        if mask.is_empty() {
            "Enter password"
        } else {
            &mask
        },
        pad(field, -12.),
        15.,
        if mask.is_empty() { muted } else { ink },
        0,
    );
    cursor(Password, &mask, pad(field, -12.))?;
    if a.caps {
        text("⇪  Caps Lock is on", [x, py + 48., 360., 20.], 13., key, 0)
    }
    let status = if a.attempt.is_some() {
        "Signing in…"
    } else if !a.error.is_empty() {
        a.error
    } else if !a.caps {
        "Press Enter to sign in"
    } else {
        ""
    };
    text(
        status,
        [x, py + if a.caps { 69. } else { 59. }, 360., 22.],
        13.,
        if a.error.is_empty() { muted } else { error },
        0,
    );
    button(Login, l.rect(Login), key)?;
    text("Log in   →", l.rect(Login), 16., base, 1);
    if a.cfg["radio"] == true {
        button(Radio, l.rect(Radio), card)?;
        text(
            if a.playing {
                "■   Radio · Stop"
            } else {
                "▷   Radio · Play"
            },
            l.rect(Radio),
            15.,
            ink,
            1,
        );
        text(
            radio::name(&a.cfg),
            [178., h - 60., w - 336., 42.],
            13.,
            ink,
            0,
        );
    }
    button(Power, l.rect(Power), card)?;
    text("Power   ⌃", [w - 116., h - 60., 86., 42.], 15., ink, 1);
    color(&c, ink, 1.);
    c.set_line_width(1.8);
    c.arc(w - 122., h - 39., 7., -0.9, 4.04);
    c.stroke()?;
    c.move_to(w - 122., h - 48.);
    c.rel_line_to(0., 9.);
    c.stroke()?;
    match a.menu {
        Menu::None => (),
        Menu::Confirm(op) => {
            color(&c, [0; 3], 0.55);
            c.paint()?;
            round(&c, [x, h / 2. - 78., 360., 156.], 12.);
            color(&c, base, 1.);
            c.fill()?;
            let name = power::power_row(op).0;
            text(
                &format!("{name}?"),
                [x + 20., h / 2. - 62., 320., 32.],
                19.,
                ink,
                0,
            );
            text(
                if op == Operation::Suspend {
                    "Put this computer to sleep."
                } else {
                    "All users will be signed out."
                },
                [x + 20., h / 2. - 29., 320., 24.],
                14.,
                muted,
                0,
            );
            for (k, label, col, fg) in
                [(Cancel, "Cancel", surface, ink), (Confirm, name, key, base)]
            {
                button(k, l.rect(k), col)?;
                text(label, l.rect(k), 15., fg, 1)
            }
        }
        Menu::Power | Menu::Sessions | Menu::Users => {
            let p = a.menu == Menu::Power;
            let first = l.items.iter().find(|(k, _)| matches!(k, Row(_))).unwrap();
            let mut r = first.1;
            r[3] *= if a.menu == Menu::Users {
                l.items.iter().filter(|(k, _)| matches!(k, Row(_))).count()
            } else if p {
                a.ops.len()
            } else {
                a.sessions.len()
            } as f64;
            color(&c, ink, 0.23);
            round(&c, pad(r, 9.), 11.);
            c.fill()?;
            color(&c, card, 1.);
            round(&c, pad(r, 8.), 10.);
            c.fill()?;
            for &(k, [rx, ry, rw, rh]) in &l.items {
                let Row(i) = k else { continue };
                if k == a.focus {
                    color(&c, surface, 1.);
                    round(&c, [rx, ry, rw, rh], 6.);
                    c.fill()?
                }
                if p {
                    let (title, detail, symbol) = power::power_row(a.ops[i]);
                    let sub = if a.ops[i] == Operation::Suspend {
                        "status"
                    } else {
                        "actions"
                    };
                    if let Some(icon) = icon::Pixels::named(
                        &format!("/usr/share/icons/Adwaita/symbolic/{sub}/{symbol}.svg"),
                        "",
                        20,
                    )
                    .and_then(|p| p.surface())
                    {
                        color(&c, key, 1.);
                        c.mask_surface(&icon, rx + 12., ry + 17.)?;
                    }
                    text(title, [rx + 44., ry + 6., rw - 48., 22.], 15., ink, 0);
                    text(
                        if a.ops[i] == Operation::Suspend {
                            "Put this computer to sleep"
                        } else {
                            detail
                        },
                        [rx + 44., ry + 28., rw - 48., 20.],
                        12.,
                        muted,
                        0,
                    );
                } else {
                    text(
                        if a.menu == Menu::Users {
                            &a.users[i]
                        } else {
                            &a.sessions[i].name
                        },
                        [rx + 14., ry, rw - 28., rh],
                        15.,
                        if k == a.focus { key } else { ink },
                        0,
                    )
                }
            }
        }
    }
    if let Some(root) = &a.root {
        use serde_json::json;
        let mut items = serde_json::Map::new();
        for &(k, r) in &l.items {
            items.insert(
                format!("{k:?}"),
                json!(r.map(|n| (n * l.scale).round() as i32)),
            );
        }
        if root.join("stress").exists() {
            use std::io::Write;
            let time = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_millis();
            let mut edge = None;
            let mut login = None;
            let mut caps = 0;
            image.with_data(|bytes| {
                let pixel = |px: usize, py: usize| {
                    let i = (py * width as usize + px) * 4;
                    [bytes[i + 2], bytes[i + 1], bytes[i]]
                };
                let left = x as usize;
                let row = (py + 22.) as usize;
                edge = (left - 18..left + 18).find(|&i| pixel(i, row) == error);
                login = (left - 18..left + 18)
                    .find(|&i| pixel(i, (l.rect(Login)[1] + 22.) as usize) == key);
                for j in py as usize + 48..py as usize + 68 {
                    for i in left..left + 150 {
                        if pixel(i, j) == key {
                            caps += 1;
                        }
                    }
                }
            })?;
            let mut log = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(root.join("frames"))?;
            writeln!(
                log,
                "{}",
                json!({"time":time,"edge":edge,"login":login,"caps":caps,"bounce":a.bounce.is_some(),"buffers":a.buffers,"error":a.error})
            )?;
            if root.join("sample").exists() {
                let mut sockets = 0;
                let mut fds = 0;
                for fd in std::fs::read_dir("/proc/self/fd")? {
                    fds += 1;
                    if std::fs::read_link(fd?.path())?
                        .to_string_lossy()
                        .starts_with("socket:")
                    {
                        sockets += 1
                    }
                }
                let data = json!({"fds":fds,"sockets":sockets,"smaps":std::fs::read_to_string("/proc/self/smaps_rollup")?});
                std::fs::write(root.join("sample.tmp"), data.to_string())?;
                std::fs::remove_file(root.join("sample"))?;
                std::fs::rename(root.join("sample.tmp"), root.join("stats"))?;
            }
        }
        let data = json!({"visible_users":a.users,"size":a.size,"items":items,"menu":format!("{:?}",a.menu),"focus":format!("{:?}",a.focus),
            "caps":a.caps,"other":a.other,"empty":mask.is_empty(),"bounce":a.bounce.is_some(),"error":a.error,"index":a.index,
            "clock":a.clock,"playing":a.playing,"busy":a.attempt.is_some(),"ready":a.job.is_none(),"entries":a.sessions.len()});
        std::fs::write(root.join("state.tmp"), data.to_string())?;
        std::fs::rename(root.join("state.tmp"), root.join("state.json"))?;
    }
    Ok(f)
}
