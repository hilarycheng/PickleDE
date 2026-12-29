//! Locale choices shared by the Settings draft and the login handoff.
pub fn canonical(value: &str) -> Option<String> {
    if value.len() > 80 {
        return None;
    }
    let (locale, modifier) = value.split_once('@').map_or((value, ""), |(l, m)| (l, m));
    let (base, codeset) = locale.split_once('.')?;
    let simple = |value: &str| {
        value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if !(codeset.eq_ignore_ascii_case("utf8") || codeset.eq_ignore_ascii_case("utf-8"))
        || !base.split('_').all(|s| !s.is_empty() && simple(s))
        || !simple(modifier)
        || (value.contains('@') && modifier.is_empty())
    {
        return None;
    }
    let suffix = if modifier.is_empty() {
        String::new()
    } else {
        format!("@{modifier}")
    };
    Some(format!("{base}.UTF-8{suffix}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accept_only_utf8_locale_identifiers() {
        assert_eq!(canonical("zh_HK.utf8").as_deref(), Some("zh_HK.UTF-8"));
        assert_eq!(canonical("C.UTF-8").as_deref(), Some("C.UTF-8"));
        assert_eq!(
            canonical("ca_ES.utf8@valencia").as_deref(),
            Some("ca_ES.UTF-8@valencia")
        );
        for bad in [
            "C",
            "en_US.ISO8859-1",
            "",
            ".UTF-8",
            "../../en.utf8",
            "a:b.utf8",
            "en_US.utf8@",
            "zh_HK.UTF-8\n",
        ] {
            assert!(canonical(bad).is_none());
        }
    }
}
