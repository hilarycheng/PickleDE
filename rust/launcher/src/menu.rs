//! Menus carry structured actions. Window titles and clipboard previews are never interpreted as commands.
use crate::{
    apps,
    power::{Access, Operation},
    query,
};
use anyhow::{Result, ensure};
use gtk::gio;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    Apps,
    Workspace,
    Windows,
    Power,
    ConfirmLogout,
    ConfirmPower(Operation),
    Clipboard,
    Search,
    Matches(String),
    Place(Vec<String>),
}

#[derive(Clone)]
pub enum Action {
    Run(gio::AppInfo),
    Open(Screen),
    Command(Vec<String>),
    Power(Operation),
    Back,
}

pub struct Choice {
    pub label: String,
    pub detail: String,
    pub icon: gio::Icon,
    pub action: Action,
    pub search: String,
}

pub fn symbol(name: &str) -> gio::Icon {
    use gtk::prelude::*;
    gio::ThemedIcon::new(name).upcast()
}

fn choice(
    name: impl Into<String>,
    detail: impl Into<String>,
    icon: &str,
    action: Action,
) -> Choice {
    let (label, detail) = (name.into(), detail.into());
    let search = format!("{label} {detail}").to_lowercase();
    Choice {
        label,
        detail,
        icon: symbol(icon),
        action,
        search,
    }
}

fn command(args: &[&str]) -> Action {
    Action::Command(args.iter().map(|s| s.to_string()).collect())
}

fn clean(text: &str) -> String {
    text.chars()
        .take(256)
        .map(|c| {
            if c == '\0' {
                '␀'
            } else if c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn windows(state: &Value) -> Vec<Choice> {
    let active = &state["active"];
    let focused = state["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|ws| &ws["id"] == active)
        .and_then(|ws| ws["focus"].as_u64());
    let mut windows = state["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["app_id"] != crate::ID)
        .collect::<Vec<_>>();
    windows.sort_by_key(|w| {
        (
            w["id"].as_u64() == focused,
            &w["workspace"] != active,
            w["workspace"].as_u64(),
            w["id"].as_u64(),
        )
    });
    windows
        .into_iter()
        .filter_map(|w| {
            let id = w["id"].as_u64()?.to_string();
            let app = clean(w["app_id"].as_str().unwrap_or_default());
            let title = clean(w["title"].as_str().unwrap_or_default());
            let title = if title.is_empty() {
                if app.is_empty() {
                    "Untitled".into()
                } else {
                    app.clone()
                }
            } else {
                title
            };
            let mut context = vec![format!("Workspace {}", w["workspace"].as_u64()? % 10)];
            if w["scratchpad"] == true {
                context.push("Scratchpad".into());
            }
            if !app.is_empty() && !title.eq_ignore_ascii_case(&app) {
                context.push(app);
            }
            context.push(format!("#{id}"));
            Some(choice(
                title,
                context.join("  ·  "),
                "focus-windows-symbolic",
                command(&["focus", "window", &id]),
            ))
        })
        .collect()
}

fn workspaces(state: &Value, place: bool) -> Vec<Choice> {
    (1..=10)
        .map(|n| {
            let occupied = state["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|w| {
                    w["workspace"] == n && w["scratchpad"] != true && w["app_id"] != crate::ID
                })
                .count();
            let mut detail = match occupied {
                0 => "Empty".into(),
                1 => "1 window".into(),
                _ => format!("{occupied} windows"),
            };
            if state["active"] == n {
                detail = "Current  ·  ".to_string() + &detail;
            }
            let action = if place {
                Action::Open(Screen::Place(vec![format!("workspace={n}")]))
            } else {
                command(&["workspace", &n.to_string()])
            };
            choice(
                format!("Workspace {}", n % 10),
                detail,
                "view-grid-symbolic",
                action,
            )
        })
        .collect()
}

fn placement(state: &Value, options: &[String]) -> Vec<Choice> {
    let next = |value: &str| {
        let mut args = options.to_vec();
        args.push(value.into());
        Action::Open(Screen::Place(args))
    };
    match options.len() {
        0 => workspaces(state, true),
        1 => {
            let mut choices = vec![choice(
                "Keep assignment",
                "Use the workspace’s display",
                "video-display-symbolic",
                next(""),
            )];
            for output in state["outputs"].as_array().into_iter().flatten() {
                if let Some(id) = output["id"].as_u64() {
                    choices.push(choice(
                        format!("Output {id}"),
                        format!("{} × {}", output["width"], output["height"]),
                        "video-display-symbolic",
                        next(&format!("output={id}")),
                    ));
                }
            }
            choices
        }
        2 => {
            let mut choices = vec![choice(
                "Workspace",
                "Use the current layout",
                "view-grid-symbolic",
                next(""),
            )];
            let head = &state["outputs"][0];
            let width = head["width"].as_i64().unwrap_or(1280);
            let height = head["height"].as_i64().unwrap_or(720);
            let half = width / 2;
            let halves =
                serde_json::json!({"left":[0,0,half,height],"right":[half,0,width-half,height]});
            for (name, value) in state["regions"]
                .as_object()
                .unwrap_or_else(|| halves.as_object().unwrap())
            {
                if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    continue;
                }
                let label = if halves.get(name) == Some(value) {
                    if name == "left" {
                        "Left half".into()
                    } else {
                        "Right half".into()
                    }
                } else {
                    format!("Region {name}")
                };
                choices.push(choice(
                    label,
                    "Use part of the display",
                    "view-dual-symbolic",
                    next(&format!("region={name}")),
                ));
            }
            choices.push(choice(
                "Floating",
                "Open above tiles",
                "window-new-symbolic",
                next("floating"),
            ));
            choices.push(choice(
                "Fullscreen",
                "Use the entire display",
                "view-fullscreen-symbolic",
                next("fullscreen"),
            ));
            choices
        }
        3 => vec![
            choice(
                "Keep together",
                "Keep related windows in this location",
                "changes-prevent-symbolic",
                next("lock"),
            ),
            choice(
                "Allow moves",
                "Start here without locking the group",
                "changes-allow-symbolic",
                next(""),
            ),
        ],
        _ => apps::entries(),
    }
}

fn clipboard(query_text: Option<&str>) -> Result<Vec<Choice>> {
    let data = if let Some(text) = query_text {
        ensure!(
            !text.is_empty()
                && !text.contains(['\r', '\n', '\0'])
                && text.len() <= 8192 - "clipboard search ".len(),
            "Enter a shorter search without line breaks."
        );
        query(&["clipboard", "search", text])?
    } else {
        query(&["clipboard"])?
    };
    let mut choices = data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item["id"].as_u64()?.to_string();
            let title = clean(item["preview"].as_str()?);
            Some(choice(
                title,
                format!("Clipboard item {id}"),
                "edit-paste-symbolic",
                command(&["clipboard", "restore", &id]),
            ))
        })
        .collect::<Vec<_>>();
    if query_text.is_none() && !choices.is_empty() {
        choices.push(choice(
            "Search full text",
            "Search beyond these previews  ·  Ctrl+F",
            "system-search-symbolic",
            Action::Open(Screen::Search),
        ));
    }
    Ok(choices)
}

impl Screen {
    pub fn confirmation(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::ConfirmPower(op) => Some((
                power_row(*op).2,
                match op {
                    Operation::Suspend => "Your apps will stay open. Unlock the screen to resume.",
                    _ => "Save your work first. All users will be signed out.",
                },
            )),
            Self::ConfirmLogout => Some((
                "system-log-out-symbolic",
                "Save your work first. Your applications will close.",
            )),
            _ => None,
        }
    }

    pub fn title(&self) -> &'static str {
        match self {
            Self::Apps => "Applications",
            Self::Windows => "Windows",
            Self::Workspace => "Workspaces",
            Self::Clipboard => "Clipboard",
            Self::Power => "Session",
            Self::ConfirmLogout => "Log out of PickleDE?",
            Self::ConfirmPower(Operation::Suspend) => "Suspend this computer?",
            Self::ConfirmPower(Operation::Restart) => "Restart this computer?",
            Self::ConfirmPower(Operation::ShutDown) => "Shut down this computer?",
            Self::Search => "Search clipboard text",
            Self::Matches(_) => "Clipboard matches",
            Self::Place(options) => match options.len() {
                0 => "Choose a workspace",
                1 => "Choose a display",
                2 => "Window placement",
                3 => "Related windows",
                _ => "Choose an application",
            },
        }
    }
    pub fn choices(
        &self,
        state: &Value,
        session: bool,
        available: &[(Operation, Access)],
    ) -> Result<Vec<Choice>> {
        Ok(match self {
            Self::Apps => apps::entries(),
            Self::Workspace => workspaces(state, false),
            Self::Windows => windows(state),
            Self::Place(options) => placement(state, options),
            Self::Power if !session && crate::preview_pipe().is_some() => vec![choice(
                "Close Preview",
                "Close the preview and discard its temporary settings",
                "window-close-symbolic",
                command(&["exec", "picklede-launcher", "--close-preview"]),
            )],
            Self::Power => {
                let mut rows = vec![
                    choice(
                        "Lock",
                        "Lock this session",
                        "system-lock-screen-symbolic",
                        command(&["lock-session"]),
                    ),
                    choice(
                        "Allow sharing",
                        "Allow screen sharing requests",
                        "video-display-symbolic",
                        command(&["share", "start"]),
                    ),
                    choice(
                        "Stop sharing",
                        "Revoke active screen sharing",
                        "media-playback-stop-symbolic",
                        command(&["share", "stop"]),
                    ),
                ];
                if session {
                    rows.push(choice(
                        "Log out",
                        "Review before closing this session",
                        "system-log-out-symbolic",
                        Action::Open(Self::ConfirmLogout),
                    ));
                    for &(op, access) in available {
                        let (label, detail, icon) = power_row(op);
                        rows.push(choice(
                            label,
                            if access == Access::Challenge {
                                "Authentication required"
                            } else {
                                detail
                            },
                            icon,
                            Action::Open(Self::ConfirmPower(op)),
                        ));
                    }
                }
                rows
            }
            Self::ConfirmPower(op) if session => {
                let mut rows = vec![choice(
                    "Cancel",
                    "Leave the computer running",
                    "go-previous-symbolic",
                    Action::Back,
                )];
                if available.iter().any(|(action, _)| action == op) {
                    let (label, detail, icon) = power_row(*op);
                    rows.push(choice(label, detail, icon, Action::Power(*op)));
                }
                rows
            }
            Self::ConfirmLogout if session => vec![
                choice(
                    "Cancel",
                    "Keep this session open",
                    "go-previous-symbolic",
                    Action::Back,
                ),
                choice(
                    "Log out now",
                    "End this PickleDE session",
                    "system-log-out-symbolic",
                    command(&["logout"]),
                ),
            ],
            Self::ConfirmLogout | Self::ConfirmPower(_) | Self::Search => Vec::new(),
            Self::Clipboard => clipboard(None)?,
            Self::Matches(text) => clipboard(Some(text))?,
        })
    }
}

fn power_row(op: Operation) -> (&'static str, &'static str, &'static str) {
    match op {
        Operation::Suspend => (
            "Suspend",
            "Lock the screen and sleep",
            "weather-clear-night-symbolic",
        ),
        Operation::Restart => (
            "Restart",
            "Close applications and restart",
            "system-reboot-symbolic",
        ),
        Operation::ShutDown => (
            "Shut Down",
            "Close applications and power off",
            "system-shutdown-symbolic",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn windows_disambiguate_duplicates_and_place_focus_last() {
        let state = json!({"active":2,"workspaces":[{"id":2,"focus":3}],
            "windows":[{"id":3,"workspace":2},{"id":4,"workspace":2,"title":"IDE\n\t Project\u{0}"},{"id":8,"workspace":10,"title":"IDE Project","scratchpad":true}]});
        let rows = windows(&state);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].label, "IDE Project␀");
        assert_eq!(rows[1].detail, "Workspace 0  ·  Scratchpad  ·  #8");
        assert!(matches!(&rows[2].action,Action::Command(cmd) if cmd==&["focus","window","3"]));
    }
    #[test]
    fn placement_keeps_workspace_and_filters_invalid_regions() {
        let state = json!({"outputs":[{"id":2,"width":801,"height":600}],
            "regions":{"right":[400,0,401,600],"left":[0,0,400,600],"a lock":[],"lab":[0,0,100,100]}});
        let mut options = Vec::new();
        for action in ["Workspace 0", "Output 2", "Right half", "Keep together"] {
            let selected = placement(&state, &options);
            assert!(!selected.iter().any(|r| r.label.contains("a lock")));
            let Some(Action::Open(Screen::Place(next))) = selected
                .into_iter()
                .find(|r| r.label == action)
                .map(|r| r.action)
            else {
                panic!("Missing {action}")
            };
            options = next;
        }
        assert_eq!(
            options,
            ["workspace=10", "output=2", "region=right", "lock"]
        );
    }
    #[test]
    fn logout_needs_a_confirmed_login_session() {
        let choices = |screen: Screen, session| screen.choices(&Value::Null, session, &[]).unwrap();
        assert_eq!(choices(Screen::Power, false).len(), 3);
        assert!(choices(Screen::ConfirmLogout, false).is_empty());
        let confirm = choices(Screen::ConfirmLogout, true);
        assert!(matches!(confirm[0].action, Action::Back));
        assert!(matches!(&confirm[1].action,Action::Command(cmd) if cmd==&["logout"]));
    }

    #[test]
    fn power_actions_need_a_login_and_a_second_selection() {
        let available = [
            (Operation::Suspend, Access::Allowed),
            (Operation::Restart, Access::Challenge),
            (Operation::ShutDown, Access::Allowed),
        ];
        let menu = Screen::Power
            .choices(&Value::Null, true, &available)
            .unwrap();
        assert!(
            !menu
                .iter()
                .any(|row| matches!(row.action, Action::Power(_)))
        );
        for (op, access) in available {
            let page = Screen::ConfirmPower(op);
            let open = menu
                .iter()
                .find(|row| matches!(&row.action, Action::Open(s) if *s == page))
                .unwrap();
            assert_eq!(
                open.detail == "Authentication required",
                access == Access::Challenge
            );
            assert!(
                page.choices(&Value::Null, false, &available)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(page.choices(&Value::Null, true, &[]).unwrap().len(), 1);
            let confirm = page.choices(&Value::Null, true, &available).unwrap();
            assert!(matches!(confirm[0].action, Action::Back));
            assert!(matches!(confirm[1].action, Action::Power(selected) if selected == op));
        }
    }
}
