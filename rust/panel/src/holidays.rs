//! Optional 1823 calendar. Only opening the clock requests an update.
mod ical;
#[cfg(test)]
mod tests;

use crate::{App, config, paint::Kind};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
    rc::Rc,
    time::{Duration, SystemTime},
};

const SOURCE: &str = "https://www.1823.gov.hk/common/ical/en.ics";
const LIMIT: usize = 256 * 1024;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
type Days = BTreeMap<(i32, i32, i32), String>;

#[derive(Clone, Default)]
pub enum Schedule {
    #[default]
    Loading,
    Unavailable,
    Dates {
        days: Rc<Days>,
        saved: bool,
    },
}

#[derive(Default)]
pub struct Feed {
    state: Schedule,
    busy: bool,
    checked: Option<SystemTime>,
}

fn fresh(stamp: SystemTime) -> bool {
    stamp.elapsed().is_ok_and(|age| age < DAY)
}

fn read_cache(dir: &Path) -> Option<(Days, SystemTime)> {
    if !fs::symlink_metadata(dir).ok()?.is_dir() {
        return None;
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(dir.join("en.ics"))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > LIMIT as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    Some((ical::parse(&bytes)?, meta.modified().ok()?))
}

fn download() -> Option<Vec<u8>> {
    // Respect the HTTPS route on desktops that also set a general SOCKS proxy.
    let proxy = match ureq::Proxy::try_from_env() {
        Some(default) if !default.is_no_proxy(&SOURCE.parse().ok()?) => {
            let https = ["https_proxy", "HTTPS_PROXY"]
                .into_iter()
                .filter_map(|key| std::env::var(key).ok())
                .find(|url| !url.is_empty());
            let route = match https {
                Some(url) => ureq::Proxy::new(&url).ok()?,
                None => default,
            };
            match route.protocol() {
                ureq::ProxyProtocol::Http | ureq::ProxyProtocol::Https => Some(route),
                _ => return None,
            }
        }
        _ => None,
    };
    let agent = ureq::Agent::config_builder()
        .proxy(proxy)
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(12)))
        .timeout_connect(Some(Duration::from_secs(5)))
        .user_agent("PickleDE Calendar")
        .accept_encoding("identity")
        .build()
        .new_agent();
    let mut response = agent
        .get(SOURCE)
        .header("Accept", "text/calendar")
        .call()
        .inspect_err(|_| eprintln!("picklede-panel: 1823 holiday request failed"))
        .ok()?;
    if response.status() != 200 {
        return None;
    }
    response
        .body_mut()
        .with_config()
        .limit(LIMIT as u64)
        .read_to_vec()
        .inspect_err(|_| eprintln!("picklede-panel: incomplete 1823 response"))
        .ok()
}

struct Check {
    checked: SystemTime,
    days: Option<Days>,
}

fn refresh(dir: &Path, fetch: impl FnOnce() -> Option<Vec<u8>>) -> Option<Check> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .ok()?;
    let calendar = dir.join("en.ics");
    if !fs::symlink_metadata(dir).ok()?.is_dir()
        || fs::symlink_metadata(&calendar).is_ok_and(|meta| !meta.is_file())
    {
        return None;
    }
    // Claim an attempt before connecting. Restarts and other panels share the same daily limit.
    let mut stamp = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(dir.join("last-check"))
        .ok()?;
    stamp.try_lock().ok()?;
    let meta = stamp.metadata().ok()?;
    if !meta.is_file() || meta.nlink() != 1 {
        return None;
    }
    let checked = meta.modified().ok()?;
    if meta.len() != 0 && fresh(checked) {
        // Reopening after a failed attempt must not postpone tomorrow's retry.
        return Some(Check {
            checked,
            days: None,
        });
    }
    stamp.write_all(b"1").ok()?;
    let checked = stamp.metadata().ok()?.modified().ok()?;
    let days = fetch().and_then(|bytes| {
        let dates = ical::parse(&bytes)?;
        // GLib replaces the old file atomically. An invalid response never reaches the cache.
        glib::file_set_contents(calendar, &bytes).ok()?;
        Some(dates)
    });
    Some(Check { checked, days })
}

impl App {
    fn show_holidays(&mut self) {
        if self.model.cfg.hk_holidays
            && self
                .screen
                .set_holidays(self.holidays.state.clone(), self.model.cfg.font)
        {
            self.redraw();
        }
    }

    pub fn open_holidays(&mut self) {
        if !self.model.cfg.hk_holidays || self.screen.popup() != Some(Kind::Calendar) {
            return;
        }
        self.show_holidays();
        if self.holidays.busy || self.holidays.checked.is_some_and(fresh) {
            return;
        }
        self.holidays.busy = true;
        let weak = self.weak.clone();
        glib::spawn_future_local(async move {
            let dir = glib::user_cache_dir().join("picklede/1823");
            let path = dir.clone();
            let cache = gio::spawn_blocking(move || read_cache(&path))
                .await
                .ok()
                .flatten();
            {
                let Some(rc) = weak.upgrade() else { return };
                let mut app = rc.borrow_mut();
                app.holidays.busy = false;
                if !app.model.cfg.hk_holidays || app.screen.popup() != Some(Kind::Calendar) {
                    return;
                }
                if let Some((days, modified)) = cache {
                    let saved = !fresh(modified);
                    app.holidays.state = Schedule::Dates {
                        days: Rc::new(days),
                        saved,
                    };
                    app.holidays.checked = Some(modified);
                    app.show_holidays();
                    if !saved {
                        return;
                    }
                }
                if !config::live() {
                    if matches!(app.holidays.state, Schedule::Loading) {
                        app.holidays.state = Schedule::Unavailable;
                        app.show_holidays();
                    }
                    return;
                }
                app.holidays.busy = true;
            }
            let result = gio::spawn_blocking(move || refresh(&dir, download)).await;
            let Some(rc) = weak.upgrade() else { return };
            let mut app = rc.borrow_mut();
            app.holidays.busy = false;
            if !app.model.cfg.hk_holidays {
                return;
            }
            let check = result.ok().flatten();
            app.holidays.checked = check.as_ref().map(|c| c.checked);
            if let Some(days) = check.and_then(|c| c.days) {
                app.holidays.state = Schedule::Dates {
                    days: Rc::new(days),
                    saved: false,
                };
            } else if let Schedule::Dates { saved, .. } = &mut app.holidays.state {
                *saved = true;
            } else {
                app.holidays.state = Schedule::Unavailable;
            }
            app.show_holidays();
        });
    }
}
