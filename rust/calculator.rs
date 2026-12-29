//! The Calculator key only launches known programs. User data never supplies a command line.
pub const PROVIDERS: &[(&str, &str)] = &[
    ("mate-calc", "MATE Calculator"),
    ("gnome-calculator", "GNOME Calculator"),
    ("qalculate-gtk", "Qalculate! GTK"),
    ("galculator", "Galculator"),
];

pub fn choose(preference: Option<&str>, available: impl Fn(&str) -> bool) -> Option<&'static str> {
    PROVIDERS.iter().find_map(|&(tool, _)| {
        (preference.is_none_or(|name| name == tool) && available(tool)).then_some(tool)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn automatic_explicit_missing_and_unknown_calculators() {
        assert_eq!(choose(None, |_| true), Some("mate-calc"));
        assert_eq!(
            choose(None, |name| name == "gnome-calculator"),
            Some("gnome-calculator")
        );
        assert_eq!(choose(Some("galculator"), |_| true), Some("galculator"));
        assert_eq!(
            choose(Some("mate-calc"), |name| name == "gnome-calculator"),
            None
        );
        assert_eq!(choose(Some("sh -c echo"), |_| true), None);
        assert_eq!(choose(None, |_| false), None);
    }
}
