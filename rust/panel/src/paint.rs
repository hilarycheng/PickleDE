//! Measure with the same Pango layout used for drawing. A narrow panel keeps
//! actions reachable by moving the lowest-priority readings into an overflow menu.
use crate::{
    config::{Border, Config, Item::*, Style},
    glyph::{icon, round},
    model::{Chip, Glyph, Model, Target, Tone},
};
pub mod calendar;
use cairo::{Context, Format, ImageSurface};
use pangocairo::{
    functions as pc,
    pango::{self, FontDescription, SCALE},
};
use std::{cell::Cell, collections::HashMap, f64::consts::TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bar,
    Dock,
    Tip,
    Menu,
    Calendar,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Node {
    pub chip: Chip,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    font: i32,
    bold: bool,
    pad: i32,
    chart: i32,
    icon: i32,
    hot: bool,
    pub(crate) scroll: Option<u32>,
}

impl Node {
    fn pixels_match(&self, other: &Self) -> bool {
        // Tooltip content and overflow actions have no pixels on the panel itself.
        self.x == other.x
            && self.y == other.y
            && self.w == other.w
            && self.h == other.h
            && self.font == other.font
            && self.bold == other.bold
            && self.pad == other.pad
            && self.chart == other.chart
            && self.icon == other.icon
            && self.hot == other.hot
            && self.scroll == other.scroll
            && self.chip.target == other.chip.target
            && self.chip.text == other.chip.text
            && self.chip.glyph == other.chip.glyph
            && self.chip.tone == other.chip.tone
            && self.chip.chart == other.chip.chart
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scene {
    pub kind: Kind,
    pub w: i32,
    pub h: i32,
    pub nodes: Vec<Node>,
    pub overflow: Vec<Chip>,
}
impl Scene {
    fn page_entries(&self, start: usize) -> Vec<Chip> {
        let available = self.nodes.len() - 2;
        let mut entries = Vec::with_capacity(self.nodes.len());
        let end = start + available;
        let prev = if start == 0 {
            Tone::Muted
        } else {
            Tone::Accent
        };
        let next = if end == self.overflow.len() {
            Tone::Muted
        } else {
            Tone::Accent
        };
        entries.push(Chip::new(
            Target::Page(-1),
            "↑  Previous",
            "",
            Glyph::None,
            prev,
        ));
        entries.extend_from_slice(&self.overflow[start..end]);
        entries.push(Chip::new(
            Target::Page(1),
            format!("↓  More   {}–{} of {}", start + 1, end, self.overflow.len()),
            "",
            Glyph::None,
            next,
        ));
        entries
    }
    pub fn paginate(&mut self, start: usize) {
        for (entry, node) in self.page_entries(start).into_iter().zip(&mut self.nodes) {
            node.icon = if entry.glyph == Glyph::None { 0 } else { 16 };
            node.chip = entry;
        }
    }
    pub fn constrain_menu(&mut self, max_height: i32) {
        if self.kind != Kind::Menu || self.h <= max_height || self.nodes.len() < 4 {
            return;
        }
        let row = self.nodes[0].h;
        let count = ((max_height - 10) / row).max(3) as usize;
        self.overflow = self.nodes.iter().map(|n| n.chip.clone()).collect();
        self.nodes.truncate(count);
        self.h = self.nodes.len() as i32 * row + 10;
        self.paginate(0);
    }
    pub fn hit(&self, x: f64, y: f64) -> Option<&Chip> {
        self.nodes
            .iter()
            .find(|n| {
                x >= n.x as f64
                    && y >= n.y as f64
                    && x < (n.x + n.w) as f64
                    && y < (n.y + n.h) as f64
            })
            .map(|n| &n.chip)
    }

    pub fn highlight(&mut self, hot: Option<Target>) {
        for node in &mut self.nodes {
            node.hot = !matches!(
                node.chip.target,
                Target::CalendarLabel | Target::HolidayHeading | Target::HolidayName
            ) && Some(node.chip.target) == hot;
        }
    }

    // Both the last presented scene and the selected buffer can lag the model.
    // Merge old and new columns before repainting the reusable SHM buffer.
    pub fn damage(&self, last: Option<&Self>) -> Option<(i32, i32)> {
        let Some(old) = last else {
            return Some((0, self.w));
        };
        if self.kind != old.kind
            || self.w != old.w
            || self.h != old.h
            || self.nodes.len() != old.nodes.len()
        {
            return Some((0, self.w));
        }
        let (mut lo, mut hi) = (self.w, 0);
        for (a, b) in self.nodes.iter().zip(&old.nodes) {
            if !a.pixels_match(b) {
                lo = lo.min(a.x.min(b.x));
                hi = hi.max((a.x + a.w).max(b.x + b.w));
            }
        }
        // A vertical slice through a navigation button also cuts through six rows of digits.
        // Repaint the small calendar as a unit so glyph edges match after buffer reuse.
        if lo < hi && self.kind == Kind::Calendar {
            return Some((0, self.w));
        }
        (lo < hi).then_some((lo, hi))
    }
}

pub struct Text {
    layout: pango::Layout,
    widths: HashMap<(i32, bool), HashMap<String, i32>>,
    cached: usize,
    current: Cell<(i32, bool)>,
    digits: pango::AttrList,
    numeric: Cell<bool>,
}

impl Text {
    pub fn new() -> cairo::Result<Self> {
        let image = ImageSurface::create(Format::ARgb32, 1, 1)?;
        let c = Context::new(&image)?;
        let digits = pango::AttrList::new();
        digits.insert(pango::AttrFontFeatures::new("tnum=1"));
        Ok(Self {
            digits,
            numeric: Cell::new(false),
            layout: pc::create_layout(&c),
            widths: HashMap::new(),
            cached: 0,
            current: Cell::new((0, false)),
        })
    }
    fn setup(&self, text: &str, font: i32, bold: bool, max: i32, multi: bool) {
        if self.current.replace((font, bold)) != (font, bold) {
            let mut f = FontDescription::new();
            f.set_family("Inter, Cantarell, sans-serif");
            f.set_absolute_size((font * SCALE) as f64);
            f.set_weight(if bold {
                pango::Weight::Semibold
            } else {
                pango::Weight::Medium
            });
            self.layout.set_font_description(Some(&f));
        }
        self.layout
            .set_width(if max > 0 { max * SCALE } else { -1 });
        // A positive cap also bounds feeds containing many short paragraphs.
        self.layout.set_height(if multi { 400 * SCALE } else { -1 });
        self.layout.set_ellipsize(if max > 0 {
            pango::EllipsizeMode::End
        } else {
            pango::EllipsizeMode::None
        });
        self.layout.set_wrap(pango::WrapMode::WordChar);
        self.layout.set_spacing(if multi { 3 * SCALE } else { 0 });
        self.layout.set_single_paragraph_mode(!multi);
        let numeric = !multi && text.bytes().any(|b| b.is_ascii_digit());
        if self.numeric.replace(numeric) != numeric {
            self.layout.set_attributes(numeric.then_some(&self.digits));
        }
        self.layout.set_text(text);
    }
    fn width(&mut self, text: &str, font: i32, bold: bool) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let key = (font, bold);
        if let Some(&w) = self.widths.get(&key).and_then(|items| items.get(text)) {
            return w;
        }
        self.setup(text, font, bold, -1, false);
        let width = self.layout.pixel_size().0;
        if self.cached >= 384 {
            self.widths.clear();
            self.cached = 0;
        }
        self.widths
            .entry(key)
            .or_default()
            .insert(text.to_owned(), width);
        self.cached += 1;
        width
    }

    fn measure(&mut self, mut chip: Chip, cfg: &Config, stage: i32, width: i32) -> Node {
        let dense = cfg.dense;
        let slim = cfg.style == Style::Compact;
        let studio = cfg.style == Style::Studio;
        let item = if let Target::Widget(i) = chip.target {
            Some(i)
        } else {
            None
        };
        let mut icon = if chip.glyph == Glyph::None {
            0
        } else {
            cfg.icon
        };
        let mut pad = match chip.target {
            Target::Tray(_) => cfg.tray_spacing / 2 + 1,
            Target::Workspace(_) => {
                if dense {
                    6
                } else {
                    8
                }
            }
            _ if slim => 5,
            _ if item == Some(Clock) => 12,
            _ if studio && dense => 8,
            _ => 9,
        };
        let chart_slot = cfg.charts && matches!(item, Some(Cpu | Load | Ram | Memory | Gpu | Disk));
        let mut chart = if chip.chart.is_empty() && !chart_slot {
            0
        } else if dense {
            if width >= 1640 { 36 } else { 21 }
        } else if studio {
            40
        } else {
            30
        };
        if stage >= 1 {
            pad = pad.min(if dense { 3 } else { 5 });
            chart = chart.min(24);
        }
        if stage >= 2 {
            pad = pad.min(3);
            if !chip.text.is_empty()
                && matches!(
                    item,
                    Some(
                        Clock
                            | Cpu
                            | Disk
                            | Ram
                            | Traffic
                            | Load
                            | Storage
                            | Gpu
                            | Temp
                            | Memory
                            | Weather
                            | Ping
                            | Codex
                            | Tibo
                            | Volume
                    )
                )
            {
                icon = 0;
            }
            chart = chart.min(18);
            if matches!(item, Some(Network)) && icon != 0 {
                chip.text.clear();
            }
        }
        if stage >= 3 {
            if item == Some(Clock) {
                chip.text = chip
                    .text
                    .split_whitespace()
                    .next_back()
                    .unwrap_or("")
                    .to_owned();
            }
            if matches!(item, Some(Start | Settings | Power | Audio | Bluetooth)) && icon != 0 {
                chip.text.clear();
            }
            if item == Some(Tibo) && chip.text.contains('●') {
                chip.text = "Tibo ●".into();
            }
            if item == Some(Codex) {
                chip.text = chip.text.replace("Codex ", "");
            }
        }
        if stage >= 4 {
            if item == Some(Radio) && icon != 0 {
                chip.text.clear();
            }
            chart = 0;
            pad = pad.min(2);
            icon = icon.min(16);
        }
        let font = if stage >= 4 {
            cfg.font.min(12)
        } else {
            cfg.font
        };
        // Keep the source reading intact for tooltips and the overflow menu.
        if matches!(
            item,
            Some(
                Cpu | Load
                    | Gpu
                    | Ram
                    | Disk
                    | Battery
                    | Backlight
                    | Volume
                    | Audio
                    | Codex
                    | Network
            )
        ) && chip.text.split_whitespace().next_back() == Some("100%")
        {
            chip.text.pop();
            if matches!(item, Some(Cpu | Load | Gpu | Ram | Disk)) {
                chip.tone = Tone::Alert;
            }
        }
        if item == Some(Temp)
            && chip.text.ends_with("°C")
            && chip.text.trim_end_matches("°C").len() >= 3
        {
            chip.text.pop();
        }
        let bold = matches!(chip.tone, Tone::Active | Tone::Launch | Tone::Alert)
            || matches!(item, Some(Clock | Cpu | Ram | Disk | Codex));
        let max_text = match item {
            // The clock falls back to time only on crowded panels. Never truncate its time.
            Some(Clock) => i32::MAX,
            Some(Radio) if stage >= 3 => 88,
            Some(Radio) if dense => 128,
            Some(Tibo | Codex | Media | Radio) => {
                if dense {
                    112
                } else {
                    210
                }
            }
            Some(Network) => 130,
            Some(Traffic | Storage) => {
                if stage == 0 {
                    165
                } else {
                    118
                }
            }
            _ => 240,
        };
        // Size numeric slots from typical readings, including the alert weight.
        let slot = match item {
            Some(Cpu | Ram | Disk) if !chip.text.contains(' ') => "99%",
            Some(Network) if chip.text.ends_with('%') || chip.text == "100" => "99%",
            Some(Cpu | Load) => "CPU 99%",
            Some(Gpu) => "GPU 99%",
            Some(Ram) => "RAM 99%",
            Some(Disk) => "Disk 99%",
            Some(Battery | Backlight | Volume) => "99%",
            Some(Audio) if chip.text.starts_with("Audio ") => "Audio 99%",
            Some(Audio) if !chip.text.is_empty() => "99%",
            Some(Temp) => "99°C",
            Some(Memory) => "999/999G",
            Some(Ping) => "999ms",
            Some(Traffic | Storage) => "↓999M ↑999M",
            Some(Weather) => "99.9°C/99%",
            Some(Codex) if !dense && chip.text.contains('(') => "Codex (99%), B: 99:99",
            Some(Codex) if stage < 3 => "Codex 99%",
            Some(Codex) => "99%",
            Some(Tibo) if dense || stage >= 3 => "Tibo ● ⚠",
            _ => "",
        };
        let text = if item == Some(Weather) {
            self.width(slot, font, true)
                .max(self.width(&chip.text, font, bold))
                .min(max_text)
        } else if item == Some(Tibo) && !dense && stage < 3 {
            max_text
        } else if slot.is_empty() {
            self.width(&chip.text, font, bold).min(max_text)
        } else {
            if matches!(item, Some(Audio | Volume)) && chip.text.ends_with("Muted") {
                chip.text = chip.text.replace("Muted", "Off");
            }
            self.width(slot, font, true)
                .max(self.width(slot, font, false))
        };
        let scroll = (item == Some(Radio)
            && chip.tone == Tone::Active
            && text > 0
            && self.width(&chip.text, font, bold) > text)
            .then_some(0);
        if item == Some(Radio) && stage < 2 {
            pad = pad.max(11);
        }
        let gap = if icon > 0 && text > 0 { 5 } else { 0 };
        let content = if chart > 0 { chart + 6 } else { 0 };
        let width = (pad * 2 + text + icon + gap + content).max(
            if matches!(chip.target, Target::Workspace(_)) {
                17
            } else {
                12
            },
        );
        Node {
            chip,
            x: 0,
            y: 0,
            w: width,
            h: cfg.height,
            font,
            bold,
            pad,
            chart,
            icon,
            hot: false,
            scroll,
        }
    }

    pub fn bar(&mut self, model: &Model, width: i32, height: i32) -> Scene {
        let cfg = &model.cfg;
        let edge = (cfg.radius / 2).max(5) + cfg.stroke;
        let mut overflow = Vec::new();
        let mut stage = 0;
        let (mut lanes, gap) = loop {
            let gap = if stage > 0 {
                1
            } else if cfg.style == Style::Studio {
                3
            } else {
                2
            };
            let lanes = [0, 1, 2].map(|i| {
                model
                    .row(i)
                    .into_iter()
                    .map(|chip| self.measure(chip, cfg, stage, width))
                    .collect::<Vec<Node>>()
            });
            let used = lanes.iter().flatten().map(|node| node.w + gap).sum::<i32>();
            if used <= width - edge * 2 || stage >= 4 {
                break (lanes, gap);
            }
            stage += 1;
        };
        let avail = (width - 2 * edge).max(1);
        let mut used = lanes.iter().flatten().map(|n| n.w + gap).sum::<i32>();
        if used > avail {
            let more = self.measure(
                Chip::new(
                    Target::More,
                    "…",
                    "More indicators",
                    Glyph::None,
                    Tone::Accent,
                ),
                cfg,
                3,
                width,
            );
            if avail >= more.w {
                lanes[2].insert(0, more.clone());
                used += more.w + gap;
            }
            while used > avail {
                let next = lanes
                    .iter()
                    .enumerate()
                    .flat_map(|(row, nodes)| {
                        nodes.iter().enumerate().map(move |(i, n)| (row, i, n))
                    })
                    .filter(|(_, _, n)| n.chip.target != Target::More)
                    .min_by_key(|(_, _, n)| match n.chip.target {
                        Target::Widget(Power | Settings) => 9,
                        Target::Share => 8,
                        Target::Workspace(_) if n.chip.tone == Tone::Active => 7,
                        Target::Widget(Clock) => 6,
                        Target::Widget(Volume | Audio | Start) => 5,
                        Target::Widget(Codex | Tibo) => 4,
                        Target::Tray(_) => 3,
                        _ => 1,
                    })
                    .map(|(l, i, _)| (l, i));
                let Some((row, i)) = next else {
                    break;
                };
                let node = lanes[row].remove(i);
                used -= node.w + gap;
                overflow.push(node.chip);
            }
        }
        let [left, center, right] = lanes
            .each_ref()
            .map(|s| s.iter().map(|n| n.w + gap).sum::<i32>());
        let r = width - edge - right;
        let middle = ((width - center) / 2).clamp(edge + left, (r - center).max(edge + left));
        let mut nodes = Vec::new();
        for (mut row, mut x) in lanes.into_iter().zip([edge, middle, r]) {
            for mut n in row.drain(..) {
                n.x = x;
                n.h = height;
                x += n.w + gap;
                nodes.push(n);
            }
        }
        Scene {
            kind: Kind::Bar,
            w: width,
            h: height,
            nodes,
            overflow,
        }
    }

    pub fn tip(&self, cfg: &Config, text: &str, max: i32) -> Scene {
        let font = cfg.font.clamp(11, 17);
        self.setup(text, font, false, (max - 24).clamp(1, 480), true);
        let (w, h) = self.layout.pixel_size();
        let (w, h) = ((w + 24).min(max), h + 16);
        let chip = Chip::new(Target::More, text, "", Glyph::None, Tone::Normal);
        let node = Node {
            chip,
            x: 0,
            y: 0,
            w,
            h,
            font,
            bold: false,
            pad: 12,
            chart: 0,
            icon: 0,
            hot: false,
            scroll: None,
        };
        Scene {
            kind: Kind::Tip,
            w,
            h,
            nodes: vec![node],
            overflow: vec![],
        }
    }

    pub fn menu(&mut self, cfg: &Config, items: Vec<Chip>, max: i32) -> Scene {
        let font = cfg.font.clamp(11, 17);
        let item_height = font + 18;
        // Programme titles arrive after the station menu is mapped.
        let w = if items
            .iter()
            .any(|item| matches!(item.target, Target::Station(_)))
        {
            460.min(max)
        } else {
            (items
                .iter()
                .map(|chip| self.width(&chip.text, font, false))
                .max()
                .unwrap_or_default()
                + 54)
                .clamp(128, 400)
                .min(max)
        };
        let h = items.len() as i32 * item_height + 10;
        let nodes = items
            .into_iter()
            .enumerate()
            .map(|(i, chip)| {
                let icon = if chip.glyph == Glyph::None { 0 } else { 16 };
                Node {
                    chip,
                    x: 5,
                    y: 5 + i as i32 * item_height,
                    w: w - 10,
                    h: item_height,
                    font,
                    bold: false,
                    pad: 9,
                    chart: 0,
                    icon,
                    hot: false,
                    scroll: None,
                }
            })
            .collect();
        Scene {
            kind: Kind::Menu,
            w,
            h,
            nodes,
            overflow: vec![],
        }
    }
}

pub fn dock(model: &Model, w: i32, h: i32) -> Scene {
    let slot = (w - 16) / 5;
    let nodes = model
        .shortcuts()
        .into_iter()
        .enumerate()
        .map(|(i, chip)| Node {
            x: 8 + i as i32 * slot,
            y: 5,
            w: slot,
            h: h - 10,
            font: model.cfg.font,
            bold: false,
            pad: 0,
            chart: 0,
            icon: (slot - 12).max(12).min(h - 14),
            chip,
            hot: false,
            scroll: None,
        })
        .collect();
    Scene {
        kind: Kind::Dock,
        w,
        h,
        nodes,
        overflow: vec![],
    }
}

fn rgb(c: &Context, rgb: u32, a: f64) {
    c.set_source_rgba(
        (rgb >> 16) as f64 / 255.,
        ((rgb >> 8) & 255) as f64 / 255.,
        (rgb & 255) as f64 / 255.,
        a,
    );
}

fn chart(
    c: &Context,
    samples: &[u8],
    (x, y, w, h): (f64, f64, f64, f64),
    color: u32,
    classic: bool,
) -> cairo::Result<()> {
    let Some(&last) = samples.last() else {
        return Ok(());
    };
    let point = |j: usize, v: u8| {
        (
            x + w - (samples.len() - 1 - j) as f64 * w / 23.,
            y + h - h * v.min(100) as f64 / 100.,
        )
    };
    if classic {
        for (i, &v) in samples.iter().enumerate() {
            let (px, py) = point(i, v);
            rgb(c, if v >= 90 { 0xec6267 } else { color }, 0.84);
            c.rectangle(px, py, 1., (y + h - py).max(1.));
            c.fill()?;
        }
        return Ok(());
    }
    c.set_line_join(cairo::LineJoin::Round);
    c.set_line_cap(cairo::LineCap::Round);
    rgb(c, color, 0.18);
    c.set_line_width(1.);
    c.move_to(x, y + h);
    c.line_to(x + w, y + h);
    c.stroke()?;
    let first = point(0, samples[0]);
    c.move_to(first.0, first.1);
    for (i, &v) in samples.iter().enumerate().skip(1) {
        let (px, py) = point(i, v);
        c.line_to(px, py);
    }
    rgb(c, color, 0.92);
    c.set_line_width(1.5);
    c.stroke_preserve()?;
    c.line_to(x + w, y + h + 1.);
    c.line_to(first.0, y + h + 1.);
    c.close_path();
    rgb(c, color, 0.14);
    c.fill()?;
    let (px, py) = point(samples.len() - 1, last);
    c.arc(px, py, 1.7, 0., TAU);
    rgb(c, color, 1.);
    c.fill()
}

impl Text {
    pub fn draw(
        &self,
        c: &Context,
        scene: &Scene,
        cfg: &Config,
        dirty: (i32, i32),
        icons: &HashMap<u32, ImageSurface>,
    ) -> cairo::Result<()> {
        let [bg, ink, accent, _] = cfg.palette;
        let (w, h) = (scene.w as f64, scene.h as f64);
        let (lo, hi) = dirty;
        let top = scene.kind == Kind::Bar;
        let dock = scene.kind == Kind::Dock;
        let calendar = scene.kind == Kind::Calendar;
        let (stroke, radius) = if top {
            (cfg.stroke as f64, cfg.radius as f64)
        } else if dock {
            (1., 20.)
        } else {
            (1., if calendar { 15. } else { 9. })
        };
        c.save()?;
        c.rectangle(lo as f64, 0., (hi - lo) as f64, h);
        c.clip();
        c.set_operator(cairo::Operator::Clear);
        c.paint()?;
        c.set_operator(cairo::Operator::Over);
        round(c, 0., 0., w, h, radius);
        rgb(c, bg, if dock { 0.93 } else { 1. });
        c.fill()?;
        if stroke > 0. {
            c.save()?;
            if top {
                match cfg.border {
                    Border::Dotted => {
                        c.set_dash(&[1., stroke + 2.], 0.);
                        c.set_line_cap(cairo::LineCap::Round);
                    }
                    Border::Dashed => c.set_dash(&[5., 4.], 0.),
                    _ => {}
                }
            }
            let double = top && cfg.border == Border::Double;
            let line = if double { stroke / 3. } else { stroke };
            rgb(
                c,
                if dock { ink } else { accent },
                if dock {
                    0.18
                } else if top {
                    1.
                } else {
                    0.5
                },
            );
            c.set_line_width(line);
            for j in 0..if double { 2 } else { 1 } {
                let inset = line / 2. + 2. * j as f64 * line;
                round(
                    c,
                    inset,
                    inset,
                    w - inset * 2.,
                    h - inset * 2.,
                    (radius - inset).max(0.),
                );
                c.stroke()?;
            }
            c.restore()?;
        }
        let light = ((bg >> 16) * 299 + ((bg >> 8) & 255) * 587 + (bg & 255) * 114) > 128000;
        for node in &scene.nodes {
            if node.x >= hi || node.x + node.w <= lo {
                continue;
            }
            let chip = &node.chip;
            let (x, y, width, height) =
                (node.x as f64, node.y as f64, node.w as f64, node.h as f64);
            let holiday = matches!(chip.target, Target::Holiday(_));
            let heading = chip.target == Target::HolidayHeading;
            let name = chip.target == Target::HolidayName;
            let middle = y
                + height / 2.
                + if holiday || name {
                    -2.
                } else if heading {
                    2.
                } else {
                    0.
                };
            let bottom_padding = if top { 3. + stroke } else { 1. };
            let launch = chip.tone == Tone::Launch;
            let active = chip.tone == Tone::Active;
            let tray = matches!(chip.target, Target::Tray(_));
            let filled = top
                && cfg.style == Style::Studio
                && !matches!(
                    chip.target,
                    Target::Workspace(_) | Target::Tray(_) | Target::Widget(Settings)
                );
            let color = match chip.tone {
                Tone::Launch => bg,
                Tone::Accent | Tone::Active => accent,
                Tone::Alert => {
                    if light {
                        0xb12e34
                    } else {
                        0xff8189
                    }
                }
                Tone::Good => {
                    if light {
                        0x196941
                    } else {
                        0x79d6ac
                    }
                }
                Tone::Warning => {
                    if light {
                        0x916117
                    } else {
                        0xf4ca7a
                    }
                }
                _ => ink,
            };
            let tip = scene.kind == Kind::Tip;
            let alpha = if chip.tone == Tone::Muted { 0.6 } else { 1. };
            let r = if calendar && launch {
                height / 2.
            } else if dock {
                15.
            } else if chip.target == Target::Widget(Clock) {
                12.
            } else if cfg.style == Style::Compact {
                5.
            } else {
                7.
            };
            if heading {
                round(c, x, y, width, h - y - x, 10.);
                rgb(c, accent, 0.10);
                c.fill()?;
            }
            if !tip && (node.hot || filled || active || launch) {
                let pad = bottom_padding;
                round(
                    c,
                    x + 0.5,
                    y + pad + 0.5,
                    width - 1.,
                    height - pad * 2. - 1.,
                    r,
                );
                let tint =
                    launch || active || node.hot || matches!(chip.target, Target::Widget(Power));
                let opacity = if launch {
                    if node.hot { 0.8 } else { 1. }
                } else if node.hot {
                    0.23
                } else if active {
                    0.17
                } else if tint {
                    0.13
                } else {
                    0.07
                };
                rgb(c, if tint { accent } else { ink }, opacity);
                c.fill_preserve()?;
                if node.hot {
                    rgb(c, if launch { bg } else { accent }, 0.64);
                    c.set_line_width(1.);
                    c.stroke()?;
                } else {
                    c.new_path();
                }
            }
            c.save()?;
            c.rectangle(x, y, width, height);
            c.clip();
            if holiday {
                rgb(c, if launch { bg } else { accent }, 1.);
                c.arc(x + width / 2., y + height - 5.5, 1.8, 0., TAU);
                c.fill()?;
            }
            if chip.target == Target::RadioVolume {
                for (label, center) in [
                    ("−", x + 24.),
                    (chip.text.as_str(), x + width / 2.),
                    ("+", x + width - 24.),
                ] {
                    let button = label != chip.text;
                    if button {
                        round(c, center - 18., middle - 12., 36., 24., 6.);
                        rgb(c, accent, 0.18);
                        c.fill()?;
                    }
                    self.setup(
                        label,
                        if button { node.font + 4 } else { node.font },
                        true,
                        if button {
                            36
                        } else {
                            (width as i32 - 94).max(1)
                        },
                        false,
                    );
                    let (tw, th) = self.layout.pixel_size();
                    rgb(c, if button { accent } else { ink }, 1.);
                    c.move_to(
                        (center - f64::from(tw) / 2.).round(),
                        (middle - f64::from(th) / 2.).round(),
                    );
                    pc::show_layout(c, &self.layout);
                }
                c.restore()?;
                continue;
            }
            let mut cursor = x + node.pad as f64;
            if node.icon > 0 {
                let mut icon_size = (node.icon as f64).min(height - 4.);
                if chip.text.is_empty() {
                    cursor = x + (width - icon_size) / 2.;
                }
                let mut icon_color = if filled && !launch && !tray {
                    accent
                } else {
                    color
                };
                if dock && cfg.dock == Some(true) {
                    let Target::Shortcut(i) = chip.target else {
                        unreachable!()
                    };
                    const COLORS: [u32; 5] = [0x6364ce, 0x22575d, 0x347eca, 0xb44d88, 0x586574];
                    rgb(c, COLORS[i], 1.);
                    round(
                        c,
                        cursor,
                        middle - icon_size / 2.,
                        icon_size,
                        icon_size,
                        icon_size * 0.27,
                    );
                    c.fill()?;
                    cursor += icon_size * 0.17;
                    icon_size *= 0.66;
                    icon_color = 0xffffff;
                }
                if let Glyph::Tray(id, _) = chip.glyph
                    && let Some(image) = icons.get(&id)
                {
                    let scale = icon_size / f64::from(image.width().max(image.height()));
                    c.save()?;
                    c.translate(
                        cursor + (icon_size - f64::from(image.width()) * scale) / 2.,
                        middle - f64::from(image.height()) * scale / 2.,
                    );
                    c.scale(scale, scale);
                    c.set_source_surface(image, 0., 0.)?;
                    c.paint()?;
                    c.restore()?;
                } else {
                    rgb(c, icon_color, alpha);
                    icon(
                        c,
                        chip.glyph,
                        cursor,
                        (middle - icon_size / 2.).round(),
                        icon_size,
                    )?;
                }
                cursor += icon_size + 5.;
            }
            let mut end = x + width - node.pad as f64;
            if heading || name {
                cursor += 12.;
                end -= 12.;
            }
            if node.chart > 0 {
                let chart_h = (height - 12. - stroke * 2.).clamp(5., 15.);
                let start = end - node.chart as f64 - 1.;
                chart(
                    c,
                    &chip.chart,
                    (
                        start,
                        middle - chart_h / 2.,
                        node.chart as f64 - 1.,
                        chart_h,
                    ),
                    if chip.tone == Tone::Alert {
                        color
                    } else {
                        accent
                    },
                    cfg.style == Style::Classic,
                )?;
                end = start - 5.;
            }
            if !chip.text.is_empty() && end > cursor {
                let numeric = scene.kind == Kind::Bar
                    && matches!(
                        chip.target,
                        Target::Widget(
                            Cpu | Load
                                | Ram
                                | Disk
                                | Gpu
                                | Temp
                                | Battery
                                | Backlight
                                | Audio
                                | Volume
                                | Network
                                | Memory
                                | Ping
                                | Traffic
                                | Storage
                                | Weather
                                | Codex
                        )
                    );
                let mut label = chip.text.as_str();
                // Keep each direction and name anchored while its number changes.
                if numeric {
                    let draw = |text: &str, edge: f64, right: bool| {
                        self.setup(text, node.font, node.bold, -1, false);
                        let (w, h) = self.layout.pixel_size();
                        let x = if right { edge - f64::from(w) } else { edge };
                        rgb(c, color, alpha);
                        c.move_to(x.round(), (middle - f64::from(h) / 2.).round());
                        pc::show_layout(c, &self.layout);
                        f64::from(w)
                    };
                    if matches!(chip.target, Target::Widget(Traffic | Storage))
                        && let Some((down, up)) =
                            label.strip_prefix('↓').and_then(|v| v.split_once(" ↑"))
                    {
                        let mid = (cursor + end) / 2.;
                        draw("↓", cursor, false);
                        draw(down, mid - 1., true);
                        cursor = mid + 1.;
                        cursor += draw("↑", cursor, false);
                        label = up;
                    } else if let Some((prefix, value)) = label.split_once(' ')
                        && matches!(prefix, "CPU" | "RAM" | "GPU" | "Disk" | "Audio" | "Codex")
                        && !value.contains(' ')
                    {
                        cursor += draw(prefix, cursor, false);
                        label = value;
                    }
                }
                let max = ((end - cursor).ceil() as i32).max(1);
                if let Some(offset) = node.scroll {
                    // Move whole shaped glyph runs, keeping the icon and hit area fixed.
                    self.setup(label, node.font, node.bold, -1, false);
                    let (tw, th) = self.layout.pixel_size();
                    let period = tw + 28;
                    let shift = (offset % (period as u32 + 20)).saturating_sub(20) as f64;
                    c.rectangle(cursor, y, end - cursor, height);
                    c.clip();
                    rgb(c, color, alpha);
                    for start in [cursor - shift, cursor - shift + f64::from(period)] {
                        if start < end {
                            c.move_to(start.round(), (middle - f64::from(th) / 2.).round());
                            pc::show_layout(c, &self.layout);
                        }
                    }
                    c.restore()?;
                    continue;
                }
                self.setup(label, node.font, node.bold, max, tip || name);
                if name {
                    self.layout.set_height(-2);
                }
                let (tw, th) = self.layout.pixel_size();
                let left = if matches!(chip.target, Target::Workspace(_))
                    || (calendar && node.y != scene.nodes[0].y && !heading && !name)
                    || matches!(chip.target, Target::Month(_))
                {
                    x + (width - tw as f64) / 2.
                } else if numeric {
                    end - tw as f64
                } else {
                    cursor
                };
                rgb(c, color, alpha);
                c.move_to(left.round(), (middle - th as f64 / 2.).round());
                pc::show_layout(c, &self.layout);
            }
            c.restore()?;
        }
        c.restore()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Reading;
    use serde_json::json;

    #[test]
    fn a_large_clock_shows_the_full_time_at_every_density() {
        let cfg = Config::parse(&json!({"panel":{"font_size":28}}));
        let mut text = Text::new().unwrap();
        for stage in 0..=4 {
            let chip = Chip::new(
                Target::Widget(Clock),
                "Wed 2026-09-30   23:58:59",
                "",
                Glyph::Clock,
                Tone::Normal,
            );
            let n = text.measure(chip, &cfg, stage, 1366);
            let available = n.w - 2 * n.pad - n.icon - if n.icon > 0 { 5 } else { 0 };
            assert!(n.chip.text.ends_with("23:58:59"));
            assert!(text.width(&n.chip.text, n.font, n.bold) <= available);
        }
    }

    #[test]
    fn weather_fits_decimal_temperatures_and_full_humidity() {
        let cfg = Config::parse(&json!({"panel":{"font_size":28}}));
        let mut text = Text::new().unwrap();
        for stage in 0..=4 {
            for label in ["14.1°C/72%", "-14.1°C/100%"] {
                let chip = Chip::new(
                    Target::Widget(Weather),
                    label,
                    "",
                    Glyph::Moon,
                    Tone::Normal,
                );
                let n = text.measure(chip, &cfg, stage, 1366);
                let available = n.w - 2 * n.pad - n.icon - if n.icon > 0 { 5 } else { 0 };
                assert_eq!(n.chip.text, label);
                assert!(text.width(label, n.font, n.bold) <= available);
            }
        }
    }

    #[test]
    fn live_monitor_updates_keep_hitboxes_icons_and_charts_fixed() {
        for style in ["studio", "compact", "classic"] {
            let cfg = Config::parse(
                &json!({"panel":{"workspace_only":true,"style":style,"monitors":
                ["tibo","codex","network","disk","gpu","cpu","temperature","memory","ping","volume","weather"]}}),
            );
            let mut model = Model::new(cfg.clone());
            model.samples();
            model.update_clock();
            let mut text = Text::new().unwrap();
            for width in [1920, 1366] {
                let mut baseline = None;
                for (pct, ping, rate, temp, mem) in [
                    (3, "3.2ms", "↓0B ↑1K", "8°C", "8.2/32G"),
                    (99, "98ms", "↓999M ↑999M", "99°C", "31/32G"),
                    (100, "120ms", "↓1.0G ↑268M", "100°C", "32/32G"),
                    (1, "— ms", "↓1K ↑1K", "42°C", "7.1/32G"),
                ] {
                    model.set(
                        Load,
                        Reading::new(format!("CPU {pct}%"), format!("{pct}%"), Glyph::Processor)
                            .level(pct),
                    );
                    model.set(
                        Gpu,
                        Reading::new(format!("GPU {pct}%"), "gpu", Glyph::Display).level(pct),
                    );
                    model.set(Memory, Reading::new(mem, "ram", Glyph::Ram).level(pct));
                    model.set(
                        Codex,
                        Reading::new(format!("Codex {pct}%"), "usage", Glyph::None),
                    );
                    model.set(
                        Volume,
                        Reading::new(format!("{pct}%"), "volume", Glyph::Speaker),
                    );
                    for (item, label, glyph) in [
                        (Traffic, rate, Glyph::Wired),
                        (Storage, rate, Glyph::Disk),
                        (Ping, ping, Glyph::Speed),
                        (Temp, temp, Glyph::Thermometer),
                    ] {
                        model.set(item, Reading::new(label, label, glyph));
                    }
                    let scene = text.bar(&model, width, cfg.height);
                    let geometry: Vec<_> = scene
                        .nodes
                        .iter()
                        .map(|n| (n.chip.target, n.x, n.w, n.icon, n.chart, n.font))
                        .collect();
                    assert_eq!(
                        &geometry,
                        baseline.get_or_insert_with(|| geometry.clone()),
                        "{style} {width} {pct}"
                    );
                    if width == 1920 {
                        assert!(scene.overflow.is_empty());
                        for item in [
                            Load, Ping, Traffic, Storage, Gpu, Memory, Temp, Volume, Codex,
                        ] {
                            let n = scene
                                .nodes
                                .iter()
                                .find(|n| n.chip.target == Target::Widget(item))
                                .unwrap();
                            let available = n.w
                                - 2 * n.pad
                                - n.icon
                                - if n.icon > 0 { 5 } else { 0 }
                                - if n.chart > 0 { n.chart + 6 } else { 0 };
                            assert!(
                                text.width(&n.chip.text, n.font, n.bold) <= available,
                                "{style} {:?} {}",
                                item,
                                n.chip.text
                            );
                            if item == Ping {
                                assert_eq!(n.chip.text, ping);
                            }
                            if item == Load && pct == 100 {
                                assert_eq!(n.chip.text, "CPU 100");
                                assert_eq!(n.chip.tone, Tone::Alert);
                                assert_eq!(model.detail(&n.chip), "100%");
                            }
                        }
                    }
                }
            }
        }
    }

    fn cpu_ns() -> u64 {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes one initialized timespec.
        assert_eq!(
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) },
            0
        );
        t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
    }

    #[test]
    #[ignore = "release profiling with simulated readings"]
    fn profile() {
        let cfg = Config::parse(
            &json!({"panel":{"workspace_only":true,"style":"studio","monitors":
            ["tibo","codex","network","disk","gpu","cpu","temperature","memory","ping","volume","weather"]}}),
        );
        let mut model = Model::new(cfg.clone());
        model.samples();
        model.update_clock();
        let image = ImageSurface::create(Format::ARgb32, 1920, cfg.height).unwrap();
        let ctx = Context::new(&image).unwrap();
        let mut text = Text::new().unwrap();
        let icons = HashMap::new();
        for varying in [false, true] {
            for _ in 0..24 {
                model.set(
                    Load,
                    Reading::new("CPU 12%", "CPU", Glyph::Processor).level(12),
                );
                model.set(Memory, Reading::new("8.2/32G", "RAM", Glyph::Ram).level(26));
            }
            let mut previous = text.bar(&model, 1920, cfg.height);
            text.draw(&ctx, &previous, &cfg, (0, 1920), &icons).unwrap();
            let mut redraws = 0;
            let mut frames = 0;
            let now = cpu_ns();
            for i in 0..600 {
                let n = if varying {
                    (i * 13 % 61 + 10) as u8
                } else {
                    12
                };
                let cpu = Reading::new(
                    format!("CPU {n}%"),
                    format!("Pressure {i}"),
                    Glyph::Processor,
                )
                .level(n);
                let ram = Reading::new("8.2/32G", format!("Cached {i}"), Glyph::Ram).level(26);
                if model.set(Load, cpu) | model.set(Memory, ram) {
                    redraws += 1;
                    let scene = text.bar(&model, 1920, cfg.height);
                    if let Some(damage) = scene.damage(Some(&previous)) {
                        frames += 1;
                        text.draw(&ctx, &scene, &cfg, damage, &icons).unwrap();
                    }
                    previous = scene;
                }
            }
            let elapsed = cpu_ns() - now;
            println!(
                "600 samples changing={varying} redraws={redraws} frames={frames} CPU={:.3} ms",
                elapsed as f64 / 1_000_000.
            );
            if varying {
                assert_eq!(frames, 600);
            } else {
                assert_eq!((redraws, frames), (0, 0));
            }
        }
    }
}
