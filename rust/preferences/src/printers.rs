//! CUPS is queried only while the user visits Printers or requests an action.
use crate::{
    config, services,
    ui::{self, Model},
};
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{ffi::OsStr, time::Duration};

mod admin;

async fn cups(command: &str, args: &[&str]) -> Result<String> {
    ensure!(
        config::in_session(),
        "Printing requires a PickleDE session."
    );
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE,
    );
    launcher.setenv("LC_ALL", "C.UTF-8", true);
    launcher.setenv("LANGUAGE", "C", true);
    let argv = std::iter::once(command)
        .chain(args.iter().copied())
        .map(OsStr::new)
        .collect::<Vec<_>>();
    let process = launcher
        .spawn(&argv)
        .context("Install cups-client to manage printers.")?;
    let Ok(reply) = glib::future_with_timeout(
        Duration::from_secs(6),
        process.communicate_utf8_future(None),
    )
    .await
    else {
        process.force_exit();
        anyhow::bail!("CUPS timed out. Check the print service and refresh.");
    };
    let (output, error) = reply?;
    let text = output.unwrap_or_default();
    let reason = error.unwrap_or_default();
    if command == "lpstat"
        && [text.trim(), reason.trim()].iter().any(|s| {
            matches!(
                *s,
                "lpstat: No destinations added."
                    | "no system default destination"
                    | "lpstat: No destinations added"
            )
        })
    {
        return Ok(String::new());
    }
    ensure!(
        process.is_successful(),
        "The CUPS request failed. Check the server, queue and your permissions."
    );
    Ok(text.into())
}

#[derive(Debug, Clone, PartialEq)]
struct Queue {
    name: String,
    status: String,
}
#[derive(Debug, Clone, PartialEq)]
struct Job {
    id: String,
    details: String,
}

fn valid_name(name: &str) -> bool {
    (1..=127).contains(&name.len())
        && !name.starts_with('-')
        && !name.eq_ignore_ascii_case("all")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}
fn queues(text: &str) -> Result<Vec<Queue>> {
    let mut items = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(char::is_whitespace) {
            if let Some(Queue { status, .. }) = items.last_mut() {
                status.push(' ');
                status.extend(line.trim().chars().take(160));
            }
            continue;
        }
        let content = line
            .strip_prefix("printer ")
            .context("CUPS returned an unfamiliar queue status.")?;
        let (name, status) = content
            .split_once(' ')
            .context("Incomplete CUPS printer status.")?;
        ensure!(
            !name.is_empty() && !status.trim().is_empty(),
            "Incomplete CUPS printer status."
        );
        items.push(Queue {
            name: name.to_owned(),
            status: status.trim().chars().take(200).collect(),
        });
    }
    Ok(items)
}
fn jobs(text: &str) -> Result<Vec<Job>> {
    text.lines()
        .filter(|s| !s.trim().is_empty())
        .map(|line| {
            let (id, details) = line
                .split_once(char::is_whitespace)
                .context("Invalid CUPS job status.")?;
            let (queue, number) = id
                .rsplit_once('-')
                .context("Invalid CUPS job identifier.")?;
            ensure!(
                valid_name(queue)
                    && number.parse::<u32>().is_ok_and(|n| n > 0)
                    && number.bytes().all(|b| b.is_ascii_digit()),
                "Unsupported CUPS job identifier."
            );
            Ok(Job {
                id: id.into(),
                details: details.split_whitespace().collect::<Vec<_>>().join(" "),
            })
        })
        .collect()
}
async fn printers() -> Result<Vec<Queue>> {
    queues(&cups("lpstat", &["-p"]).await?)
}
async fn default_name() -> Result<String> {
    let response = cups("lpstat", &["-d"]).await?;
    let content = response.trim();
    if content.is_empty() {
        return Ok(String::new());
    }
    let value = content
        .strip_prefix("system default destination: ")
        .or_else(|| content.strip_prefix("default destination: "))
        .context("Unable to determine the default printer.")?;
    Ok(value.into())
}
async fn own_jobs() -> Result<Vec<Job>> {
    jobs(&cups("lpstat", &["-W", "not-completed", "-u"]).await?)
}

#[derive(Clone)]
enum Action {
    Add(String, String),
    Remove(Queue),
    Default(String, String),
    Cancel(Job),
}
async fn apply(action: Action) -> Result<&'static str> {
    match action {
        Action::Add(name, url) => admin::add(&name, &url).await,
        Action::Remove(queue) => admin::remove(&queue).await,
        Action::Default(name, previous) => {
            ensure!(
                valid_name(&name)
                    && printers().await?.iter().any(|q| q.name == name)
                    && default_name().await? == previous,
                "Printers changed. Refresh before setting the default."
            );
            cups("lpoptions", &["-d", &name]).await?;
            ensure!(
                default_name().await? == name,
                "CUPS did not confirm your default printer. Check LPDEST or PRINTER."
            );
            Ok("Default printer updated for your account.")
        }
        Action::Cancel(job) => {
            ensure!(
                own_jobs().await?.contains(&job),
                "The job changed or finished. Refresh before cancelling."
            );
            cups("cancel", &[&job.id]).await?;
            ensure!(
                !own_jobs().await?.iter().any(|j| j.id == job.id),
                "CUPS still lists this job. Refresh to check cancellation."
            );
            Ok("Job no longer pending.")
        }
    }
}

fn perform(ui: &Model, area: &gtk::Box, action: Action) {
    if !area.is_sensitive() || area.root().is_none() {
        return;
    }
    area.set_sensitive(false);
    let (weak, editor) = (area.downgrade(), ui.clone());
    glib::spawn_future_local(async move {
        let result = apply(action).await;
        if weak.upgrade().is_some_and(|a| a.root().is_some()) {
            editor.refresh();
            match result {
                Ok(message) => editor.note(message, false),
                Err(error) => editor.note(&error.to_string(), true),
            }
        }
    });
}

fn button(ui: &Model, area: &gtk::Box, id: &str, title: &str, action: Action) -> gtk::Button {
    let (weak, editor) = (area.downgrade(), ui.clone());
    let control = ui::button(title, move || {
        if let Some(parent) = weak.upgrade() {
            perform(&editor, &parent, action.clone());
        }
    });
    control.set_widget_name(id);
    control
}

fn show(
    ui: &Model,
    area: &gtk::Box,
    items: Vec<Queue>,
    default: Result<String>,
    pending: Result<Vec<Job>>,
) {
    let status = match &default {
        Ok(name) if name.is_empty() => "No default printer.".into(),
        Ok(name) => format!("Default printer  ·  {name}"),
        Err(error) => error.to_string(),
    };
    let summary = ui::label(&status, "heading");
    summary.set_widget_name("printer-default");
    area.append(&summary);
    if items.is_empty() {
        area.append(&ui::label("No printers configured.", "muted"));
    }
    for queue in &items {
        let change = button(
            ui,
            area,
            &format!("printer-use-{}", queue.name),
            "Use as default",
            Action::Default(
                queue.name.clone(),
                default.as_deref().unwrap_or_default().into(),
            ),
        );
        change.set_sensitive(
            valid_name(&queue.name) && default.as_ref().is_ok_and(|v| *v != queue.name),
        );
        ui::row(area, &queue.name, &queue.status, &change);
    }
    admin::form(ui, area, &items);
    area.append(&ui::label("Your pending jobs", "heading"));
    let pending = match pending {
        Ok(jobs) => jobs,
        Err(error) => {
            area.append(&ui::label(&error.to_string(), "muted"));
            return;
        }
    };
    if pending.is_empty() {
        area.append(&ui::label("No pending jobs.", "muted"));
    }
    for job in pending {
        let cancel = button(
            ui,
            area,
            &format!("printer-cancel-{}", job.id),
            "Cancel job",
            Action::Cancel(job.clone()),
        );
        cancel.set_sensitive(false);
        let confirm = gtk::CheckButton::with_label("Confirm");
        confirm.set_widget_name(&format!("printer-confirm-{}", job.id));
        let control = cancel.clone();
        confirm.connect_toggled(move |b| control.set_sensitive(b.is_active()));
        let actions = ui::hbox(6);
        actions.append(&confirm);
        actions.append(&cancel);
        ui::row(area, &job.id, &job.details, &actions);
    }
}

pub fn page(ui: &Model, area: &gtk::Box) {
    ui::heading(
        area,
        "Printers",
        "Check CUPS queues and your own print jobs. Actions take effect immediately.",
    );
    if !config::in_session() {
        area.append(&ui::label(
            "Print services are unavailable in previews.",
            "muted",
        ));
        return;
    }
    let editor = ui.clone();
    let refresh = ui::button("Refresh", move || editor.refresh());
    refresh.set_widget_name("printer-refresh");
    area.append(&refresh);
    let body = ui::vbox(8);
    area.append(&body);
    let status = ui::label("Checking print queues…", "muted");
    status.set_widget_name("printer-status");
    body.append(&status);
    let (weak, editor) = (body.downgrade(), ui.clone());
    services::load(&body, async move {
        let items = match printers().await {
            Ok(items) => items,
            Err(error) => {
                status.set_label(&error.to_string());
                return;
            }
        };
        let default = default_name().await;
        let pending = own_jobs().await;
        if let Some(body) = weak.upgrade().filter(|a| a.root().is_some()) {
            ui::empty(&body);
            show(&editor, &body, items, default, pending);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_queues_jobs_and_guard_actions() {
        let list=queues("printer Desk-1 is idle. enabled since Fri\nprinter Office disabled since Mon\n\tPrinter offline\n").unwrap();
        assert_eq!(list.len(), 2);
        assert!(list[1].status.contains("offline"));
        assert!(queues("scheduler unavailable").is_err());
        assert_eq!(
            jobs("Desk-1-154 test 2048 Mon").unwrap()[0].id,
            "Desk-1-154"
        );
        for id in [
            "-a test",
            "invalid test",
            "Desk-0 test",
            "Desk-bad test",
            "all-1 test",
        ] {
            assert!(jobs(id).is_err());
        }
        for name in [
            "",
            "all",
            "-a",
            "job/id",
            "printer name",
            "#bad",
            "test@server",
        ] {
            assert!(!valid_name(name));
        }
    }
}
