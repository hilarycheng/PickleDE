//! Delegate archive formats, encryption prompts and progress to File Roller.
use super::*;
use changes::{problem, prompt};
use local::Item;
use std::{ffi::OsString, fs, os::unix::fs::DirBuilderExt};

fn stem(name: &str) -> Option<&str> {
    let lower = name.to_ascii_lowercase();
    [".tar.gz", ".tgz", ".zip"]
        .into_iter()
        .find(|ext| lower.ends_with(ext))
        .map(|ext| &name[..name.len() - ext.len()])
        .filter(|s| !matches!(*s, "" | "." | ".."))
}

impl Pane {
    pub fn archive(self: &Rc<Self>, extract: bool) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let rows = self.selected();
        let dir = self.folder.borrow().clone();
        let Some(folder) = dir
            .path()
            .filter(|_| dir.is_native() && !dir.equal(&catalog::trash()))
        else {
            self.message("Choose items in a local folder outside Trash.");
            return;
        };
        let initial = if extract {
            let [row] = rows.as_slice() else {
                self.message("Select one ZIP or TAR.GZ archive.");
                return;
            };
            let Some(name) = stem(&row.name).filter(|_| row.regular && !row.link) else {
                self.message("Select a local ZIP or TAR.GZ file.");
                return;
            };
            Some(name.to_string())
        } else {
            if rows.is_empty() || rows.iter().any(|r| r.link || !(r.regular || r.folder)) {
                self.message(
                    "Select files or folders to compress. Leave symbolic links unselected.",
                );
                return;
            }
            None
        };
        let Some(tool) = glib::find_program_in_path("file-roller") else {
            problem(
                &owner,
                "Archive Manager unavailable",
                "Install File Roller for ZIP and TAR.GZ support. Your files are unchanged.",
            );
            return;
        };
        let sources = match rows
            .iter()
            .map(|r| Item::selected(r))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(items) => items,
            Err(e) => {
                self.message(&e);
                return;
            }
        };
        if sources
            .iter()
            .map(|i| i.path.as_os_str().len() + 1)
            .sum::<usize>()
            > 512 << 10
        {
            self.message("Too many paths at once. Try a smaller selection.");
            return;
        }
        let pane = self.clone();
        glib::spawn_future_local(async move {
            let dest = if let Some(name) = initial {
                let Some(name) = prompt(&owner, "Extract to New Folder", &name, false).await else {
                    return;
                };
                match local::named(&folder, &name) {
                    Ok(path) => Some(path),
                    Err(e) => {
                        problem(&owner, "Invalid folder name", &e.to_string());
                        return;
                    }
                }
            } else {
                None
            };
            let target = dest.clone();
            let validated = gio::spawn_blocking(move || {
                for source in &sources {
                    source.id.check(&source.path)?;
                }
                if let Some(target) = target {
                    fs::DirBuilder::new().mode(0o700).create(target)?;
                }
                Ok::<_, std::io::Error>(sources)
            })
            .await;
            let sources = match validated {
                Ok(Ok(items)) => items,
                Ok(Err(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    problem(
                        &owner,
                        "That name is in use",
                        "Choose a new folder name. The existing item is unchanged.",
                    );
                    return;
                }
                Ok(Err(e)) => {
                    problem(&owner, "Cannot start archive operation", &e.to_string());
                    return;
                }
                Err(_) => {
                    pane.message("Archive operation stopped.");
                    return;
                }
            };
            let mut args = vec![tool.into_os_string()];
            if let Some(dest) = dest.as_ref() {
                let mut option = OsString::from("--extract-to=");
                option.push(dest);
                args.push(option);
            } else {
                args.push("--add".into());
                let mut option = OsString::from("--default-dir=");
                option.push(&folder);
                args.push(option);
            }
            args.extend(sources.into_iter().map(|i| i.path.into_os_string()));
            let argv = args.iter().map(OsString::as_os_str).collect::<Vec<_>>();
            let child = match gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_SILENCE) {
                Ok(child) => child,
                Err(e) => {
                    problem(&owner, "Cannot start Archive Manager", e.message());
                    return;
                }
            };
            // An existing instance can accept the request and return immediately.
            // Its exit status is not a receipt for the output.
            pane.message("Sent to Archive Manager. Check the output in this folder.");
            let weak = Rc::downgrade(&owner);
            drop(owner);
            drop(pane);
            if let Err(e) = child.wait_check_future().await
                && let Some(owner) = weak.upgrade()
            {
                problem(&owner, "Archive Manager stopped", e.message());
            }
        });
    }
}
