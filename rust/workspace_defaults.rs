//! Application destinations shared by Settings and the compositor.
use serde_json::Value;

pub const LIMIT: usize = 128;

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 256
        && id.trim() == id
        && !id.contains('*')
        && !id.chars().any(char::is_control)
}

#[derive(Debug, PartialEq)]
pub struct Destination {
    pub workspace: Option<usize>,
    pub monitor: Option<String>,
    pub children: bool,
    pub lock: bool,
}

impl Destination {
    // Existing numeric entries keep their original workspace and profile output.
    pub fn parse(value: &Value) -> Option<Self> {
        let mut dest = Self {
            workspace: None,
            monitor: None,
            children: true,
            lock: false,
        };
        let workspace = if let Some(fields) = value.as_object() {
            for (key, field) in fields {
                match key.as_str() {
                    "workspace" => (),
                    "monitor" => {
                        let name = field.as_str()?;
                        if name.is_empty()
                            || name.len() > 128
                            || !name
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                        {
                            return None;
                        }
                        dest.monitor = Some(name.to_owned());
                    }
                    "children" => dest.children = field.as_bool()?,
                    "lock" => dest.lock = field.as_bool()?,
                    _ => return None,
                }
            }
            fields.get("workspace")
        } else {
            Some(value)
        };
        if let Some(ws) = workspace {
            let n = ws.as_u64()?;
            if !(1..=10).contains(&n) {
                return None;
            }
            dest.workspace = Some(n as usize);
        }
        (dest.workspace.is_some() || dest.monitor.is_some()).then_some(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_and_independent_destinations() {
        assert_eq!(
            Destination::parse(&json!(10)),
            Some(Destination {
                workspace: Some(10),
                monitor: None,
                children: true,
                lock: false
            })
        );
        assert_eq!(
            Destination::parse(&json!({"monitor":"DP-2","children":false,"lock":true})),
            Some(Destination {
                workspace: None,
                monitor: Some("DP-2".into()),
                children: false,
                lock: true
            })
        );
        for bad in [
            json!(0),
            json!(11),
            json!({}),
            json!({"lock":true}),
            json!({"workspace":0,"monitor":"DP-1"}),
            json!({"monitor":""}),
            json!({"monitor":"bad/name"}),
            json!({"workspace":1,"children":1}),
            json!({"workspace":2,"lock":"true"}),
            json!({"workspace":3,"region":"left"}),
        ] {
            assert!(Destination::parse(&bad).is_none(), "{bad}");
        }
    }
}
