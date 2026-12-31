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

/// A focus preference may be set independently of the launch destination.
pub struct AppRule {
    pub workspace: Option<usize>,
    pub monitor: Option<String>,
    pub children: bool,
    pub lock: bool,
    pub focus_policy: Option<FocusPolicy>,
    pub follow_on_launch: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum FocusPolicy {
    #[default]
    Default,
    KeepActive,
}

impl FocusPolicy {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "default" => Some(Self::Default),
            "keep-active" => Some(Self::KeepActive),
            _ => None,
        }
    }
}

impl AppRule {
    pub fn parse(value: &Value) -> Option<Self> {
        let mut placement = value.clone();
        let follow_on_launch = match placement
            .as_object_mut()
            .and_then(|m| m.remove("follow_on_launch"))
        {
            Some(v) => v.as_bool()?,
            None => false,
        };
        let focus_policy = match placement
            .as_object_mut()
            .and_then(|m| m.remove("focus_policy"))
        {
            Some(v) => Some(FocusPolicy::parse(v.as_str()?)?),
            None => None,
        };
        if !follow_on_launch
            && focus_policy.is_some()
            && placement.as_object().is_some_and(|m| m.is_empty())
        {
            return Some(Self {
                workspace: None,
                monitor: None,
                children: true,
                lock: false,
                focus_policy,
                follow_on_launch: false,
            });
        }
        let dest = Destination::parse(&placement)?;
        Some(Self {
            workspace: dest.workspace,
            monitor: dest.monitor,
            children: dest.children,
            lock: dest.lock,
            follow_on_launch,
            focus_policy,
        })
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
