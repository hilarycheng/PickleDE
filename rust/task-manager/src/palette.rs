use gtk::gdk::RGBA;
use serde_json::Value;
use std::{fs, io::Read, path::Path};

const THEMES: &str = include_str!("../../../session/themes.json");

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub base: RGBA,
    pub ink: RGBA,
    pub accent: RGBA,
    pub muted: RGBA,
    pub second: RGBA,
    pub warning: RGBA,
}

fn read(path: &Path) -> Option<Value> {
    if !path.is_file() {
        return None;
    }
    let mut raw = Vec::new();
    fs::File::open(path)
        .ok()?
        .take(65537)
        .read_to_end(&mut raw)
        .ok()?;
    if raw.len() > 65536 {
        return None;
    }
    serde_json::from_slice(&raw).ok()
}

fn color(hex: &str) -> Option<RGBA> {
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let rgb = u32::from_str_radix(hex, 16).ok()?;
    let byte = |shift: u32| ((rgb >> shift) & 255) as f32 / 255.;
    Some(RGBA::new(byte(16), byte(8), byte(0), 1.))
}

fn selected(options: &Value) -> Option<[RGBA; 3]> {
    let name = options.get("theme")?.as_str()?;
    let stock = serde_json::from_str::<Value>(THEMES).ok()?;
    let values = options["custom_themes"]
        .get(name)
        .or_else(|| stock.get(name))?
        .as_array()?;
    let [base, ink, accent, selection] = values.as_slice() else {
        return None;
    };
    color(selection.as_str()?)?;
    Some([
        color(base.as_str()?)?,
        color(ink.as_str()?)?,
        color(accent.as_str()?)?,
    ])
}

impl Palette {
    pub fn load(path: &Path) -> Self {
        let [base, ink, accent] = read(path).as_ref().and_then(selected).unwrap_or_else(|| {
            std::env::var("PICKLEDE_TASK_COLORS")
                .ok()
                .and_then(|v| {
                    let mut colors = v.split_ascii_whitespace();
                    Some([
                        color(colors.next()?.strip_prefix('#')?)?,
                        color(colors.next()?.strip_prefix('#')?)?,
                        color(colors.next()?.strip_prefix('#')?)?,
                    ])
                })
                .unwrap_or_else(|| selected(&serde_json::json!({"theme":"Harbour"})).unwrap())
        });
        let dark = base.red() + base.green() * 2. + base.blue() < 2.;
        let blend = |a: f32, b: f32| a + (b - a) * 0.68;
        let muted = RGBA::new(
            blend(base.red(), ink.red()),
            blend(base.green(), ink.green()),
            blend(base.blue(), ink.blue()),
            1.,
        );
        let mut second = color(if dark { "92b9ff" } else { "3856a4" }).unwrap();
        if (accent.red() - second.red()).abs()
            + (accent.green() - second.green()).abs()
            + (accent.blue() - second.blue()).abs()
            < 0.48
        {
            second = color(if dark { "ffbd85" } else { "964512" }).unwrap();
        }
        let warning = color(if dark { "ffa096" } else { "a83232" }).unwrap();
        Self {
            base,
            ink,
            accent,
            muted,
            second,
            warning,
        }
    }

    pub fn css(self) -> String {
        format!(
            "@define-color base {}; @define-color ink {}; @define-color muted {}; @define-color accent {}; @define-color warn {}; {}",
            self.base,
            self.ink,
            self.muted,
            self.accent,
            self.warning,
            include_str!("style.css")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn stock_and_custom_colors_are_validated() {
        let stock = serde_json::from_str::<Value>(THEMES).unwrap();
        for name in stock.as_object().unwrap().keys() {
            assert!(selected(&json!({"theme":name})).is_some());
        }
        let mut custom =
            json!({"theme":"New","custom_themes":{"New":["203952","ECE4F6","843456","321248"]}});
        assert_eq!(selected(&custom).unwrap()[2], color("843456").unwrap());
        custom["custom_themes"]["New"][1] = "fff};bad".into();
        assert!(selected(&custom).is_none());
    }
}
