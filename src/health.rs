//! Session-only recovery. Reuse the compositor's existing idle tick and child reaper.
use crate::{
    ServerState,
    config::{Plugin, argv},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    os::unix::process::ExitStatusExt,
    path::Path,
    process::ExitStatus,
    time::{Duration, Instant},
};

const RETRIES: [u64; 3] = [1, 2, 4];
const STABLE: Duration = Duration::from_secs(60);
const SERVICES: [&str; 7] = [
    "bar",
    "notifications",
    "settings",
    "authentication",
    "rfkill",
    "screencast",
    "input-method",
];

fn supervised(name: &str, command: &str) -> bool {
    let expected = match name {
        "bar" => "picklede-panel",
        "notifications" => "picklede-notifications",
        "settings" => "picklede-settings",
        _ => return false,
    };
    argv(command).is_ok_and(|args| {
        Path::new(&args[0])
            .file_name()
            .is_some_and(|s| s == expected)
    })
}

#[derive(Default)]
pub struct Health {
    issues: BTreeMap<String, Issue>,
}

#[derive(Default)]
struct Issue {
    attempts: usize,
    started: Option<Instant>,
    due: Option<Instant>,
    reason: String,
}

impl Issue {
    fn schedule(&mut self, now: Instant) {
        if self
            .started
            .take()
            .is_some_and(|start| now.saturating_duration_since(start) >= STABLE)
        {
            self.attempts = 0;
        }
        self.due = RETRIES
            .get(self.attempts)
            .map(|seconds| now + Duration::from_secs(*seconds));
    }
}

impl Health {
    pub fn clear(&mut self, name: &str) {
        self.issues.remove(name);
    }

    pub fn launch_failed(&mut self, name: &str) {
        if SERVICES.contains(&name) {
            let issue = self.issues.entry(name.into()).or_default();
            issue.reason = "launch".into();
            issue.due = None;
            issue.started = None;
        }
    }

    pub fn exited(&mut self, name: &str, command: &str, status: ExitStatus) {
        if !SERVICES.contains(&name) {
            return;
        }
        if status.success()
            || matches!(
                status.signal(),
                Some(nix::libc::SIGTERM | nix::libc::SIGINT)
            )
        {
            self.issues.remove(name);
            return;
        }
        let issue = self.issues.entry(name.into()).or_default();
        issue.reason = status.to_string();
        if std::env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
            && std::env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
            && supervised(name, command)
        {
            issue.schedule(Instant::now());
        }
    }
}

impl ServerState {
    pub fn session_health(&self) -> String {
        let now = Instant::now();
        let mut services = serde_json::Map::new();
        for name in SERVICES {
            let Some(command) = self.config.plugins.get(name) else {
                continue;
            };
            let running = self.plugins.contains_key(name);
            let issue = self.health.issues.get(name);
            let due = issue.and_then(|i| i.due);
            let status = if running {
                "running"
            } else if due.is_some() {
                "waiting"
            } else if issue.is_some() {
                "failed"
            } else {
                "stopped"
            };
            let binary = argv(command).ok().and_then(|args| {
                let name = Path::new(&args[0]).file_name()?.to_str()?;
                // Never expose private plugin paths or arguments in diagnostics.
                matches!(
                    name,
                    "picklede-panel"
                        | "picklede-notifications"
                        | "picklede-settings"
                        | "gsd-rfkill"
                        | "picklede-auth"
                        | "polkit-mate-authentication-agent-1"
                        | "polkit-gnome-authentication-agent-1"
                        | "xdg-desktop-portal-wlr"
                        | "fcitx5"
                )
                .then(|| name.to_owned())
            });
            let attempts = issue
                .filter(|i| i.started.is_none_or(|t| now.duration_since(t) < STABLE))
                .map_or(0, |i| i.attempts);
            services.insert(
                name.into(),
                json!({
                    "status":status, "binary":binary, "attempts":attempts,
                    "reason":issue.filter(|_| !running).map(|i| i.reason.as_str()),
                    "can_retry":!running && due.is_none(),
                    "can_restart":running && supervised(name, command),
                }),
            );
        }
        let x11 = self.x11.status();
        services.insert(
            "xwayland".into(),
            json!({
                "status":x11, "can_retry":x11=="failed", "binary":"Xwayland",
            }),
        );
        json!({"services":services, "max_retries":RETRIES.len()}).to_string()
    }

    fn start_service(&mut self, name: &str, automatic: bool) -> Result<(), String> {
        if self.shell.locked {
            return Err("session locked".into());
        }
        if !SERVICES.contains(&name) || !self.config.plugins.contains_key(name) {
            return Err("service is not configured".into());
        }
        if self.plugins.contains_key(name) {
            return Err("service is already running".into());
        }
        if let Some(issue) = self.health.issues.get_mut(name) {
            if automatic {
                issue.attempts += 1;
                issue.due = None;
                issue.started = Some(Instant::now());
            } else if issue.due.is_some() {
                return Err("automatic retry pending".into());
            }
        }
        let command = &self.config.plugins[name];
        let args = argv(command)?;
        let child = self.launch(&args).map_err(|_| {
            self.health.launch_failed(name);
            "could not start the configured service".to_owned()
        })?;
        self.plugins.insert(
            name.into(),
            Plugin {
                command: command.clone(),
                child,
            },
        );
        if !automatic {
            self.health.issues.remove(name);
        }
        Ok(())
    }

    pub fn restart_service(&mut self, name: &str) -> Result<(), String> {
        if self.shell.locked {
            return Err("session locked".into());
        }
        if !self
            .config
            .plugins
            .get(name)
            .is_some_and(|cmd| supervised(name, cmd))
        {
            return Err("service does not support restart".into());
        }
        // Replace only the managed child.
        self.plugins.remove(name).ok_or("service is not running")?;
        self.health.issues.remove(name);
        self.start_service(name, false)
    }

    pub fn retry_service(&mut self, name: &str) -> Result<(), String> {
        self.start_service(name, false)
    }

    pub fn recover_services(&mut self, now: Instant) {
        if self.shell.locked || self.health.issues.is_empty() {
            return;
        }
        let mut changed = false;
        for name in ["bar", "notifications", "settings"] {
            if self
                .health
                .issues
                .get(name)
                .and_then(|i| i.due)
                .is_some_and(|due| due <= now)
            {
                match self.start_service(name, true) {
                    Ok(()) => changed = true,
                    Err(error) => eprintln!("plugin {name}: {error}"),
                }
            }
        }
        if changed {
            self.publish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_retries_reset_only_after_a_stable_run() {
        let mut issue = Issue::default();
        let mut now = Instant::now();
        for delay in [1, 2, 4] {
            issue.schedule(now);
            assert_eq!(issue.due, Some(now + Duration::from_secs(delay)));
            now = issue.due.take().unwrap();
            issue.started = Some(now);
            issue.attempts += 1;
            now += Duration::from_secs(1);
        }
        issue.schedule(now);
        assert!(issue.due.is_none());
        issue.started = Some(now);
        now += STABLE;
        issue.schedule(now);
        assert_eq!(issue.attempts, 0);
        assert_eq!(issue.due, Some(now + Duration::from_secs(1)));
    }

    #[test]
    fn automatic_recovery_excludes_custom_commands_and_sensitive_services() {
        assert!(supervised("bar", "/opt/PickleDE/bin/picklede-panel"));
        assert!(supervised("notifications", "picklede-notifications"));
        assert!(supervised("settings", "picklede-settings"));
        for (name, command) in [
            ("bar", "sh -c waybar"),
            ("authentication", "picklede-notifications"),
            ("screencast", "xdg-desktop-portal-wlr"),
            ("other", "picklede-panel"),
            ("bar", "custom-waybar"),
        ] {
            assert!(!supervised(name, command));
        }
    }
}
