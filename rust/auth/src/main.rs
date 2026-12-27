mod polkit;
mod prompt;

use anyhow::{Result, ensure};
use gtk::{gio, glib, prelude::*};
use polkit::{Outcome, Reply, Request, Session};
use prompt::Prompt;
use std::{
    cell::{Cell, RefCell},
    env, fs,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::PathBuf,
    rc::Rc,
};

thread_local! {
    static ACTIVE:RefCell<Option<Rc<Dialog>>>=const{RefCell::new(None)};
    static OPENING:Cell<bool>=const{Cell::new(false)};
    static SEQUENCE:Cell<u64>=const{Cell::new(0)};
}

struct Dialog {
    serial: u64,
    request: Request,
    reply: RefCell<Reply>,
    session: RefCell<Option<Session>>,
    handler: RefCell<Option<gio::CancelledHandlerId>>,
    waiting: Cell<bool>,
    closed: Cell<bool>,
    view: Prompt,
}

fn cancel(serial: Option<u64>) {
    let active = ACTIVE.with(|slot| slot.borrow().clone());
    if let Some(dialog) = active
        && serial.is_none_or(|id| id == dialog.serial)
    {
        dialog.finish(Outcome::Cancelled);
    }
}

fn begin(request: Request, mut reply: Reply) {
    // A second request must never steal focus or reuse another conversation's response.
    if ACTIVE.with(|slot| slot.borrow().is_some()) || OPENING.with(|pending| pending.replace(true))
    {
        return;
    }
    let accounts = request
        .accounts
        .iter()
        .map(|user| user.name.as_str())
        .collect::<Vec<_>>();
    let result = Prompt::new(&request.message, &request.action, &accounts);
    OPENING.with(|pending| pending.set(false));
    let Ok(view) = result else {
        reply.complete(Outcome::Denied);
        return;
    };
    let serial = SEQUENCE.with(|n| {
        n.set(n.get().wrapping_add(1));
        n.get()
    });
    let dialog = Rc::new(Dialog {
        serial,
        request,
        reply: RefCell::new(reply),
        session: RefCell::default(),
        handler: RefCell::default(),
        waiting: Cell::new(false),
        closed: Cell::new(false),
        view,
    });
    ACTIVE.with(|slot| slot.replace(Some(dialog.clone())));
    dialog.present();
}

impl Dialog {
    fn present(self: &Rc<Self>) {
        if let Some(source) = &self.request.cancel {
            let serial = self.serial;
            // GCancellable may run in another thread. Send only a request number to the UI context.
            let handle = source.connect_cancelled(move |_| {
                glib::idle_add_once(move || cancel(Some(serial)));
            });
            self.handler.replace(handle);
            if source.is_cancelled() {
                self.finish(Outcome::Cancelled);
                return;
            }
        }
        let dialog = self;
        let controls = &self.view;
        controls.window.connect_close_request(glib::clone!(
            #[weak]
            dialog,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                dialog.finish(Outcome::Cancelled);
                glib::Propagation::Stop
            }
        ));
        let seen = Cell::new(false);
        controls.window.connect_is_active_notify(glib::clone!(
            #[weak]
            dialog,
            move |win| {
                if win.is_active() {
                    seen.set(true);
                } else if seen.get() {
                    dialog.finish(Outcome::Cancelled);
                }
            }
        ));
        let cancel = gio::SimpleAction::new("cancel", None);
        cancel.connect_activate(glib::clone!(
            #[weak]
            dialog,
            move |_, _| dialog.finish(Outcome::Cancelled)
        ));
        controls.window.add_action(&cancel);
        if let Some(app) = controls.window.application() {
            app.set_accels_for_action("win.cancel", &["Escape"]);
        }
        controls.cancel.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| dialog.finish(Outcome::Cancelled)
        ));
        controls.submit.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| dialog.accept()
        ));
        controls.secret.connect_activate(glib::clone!(
            #[weak]
            dialog,
            move |_| dialog.accept()
        ));
        controls.window.present();
        if self.request.accounts.len() == 1 {
            self.start(0);
        }
    }

    fn accept(self: &Rc<Self>) {
        if self.closed.get() || !self.view.window.is_active() {
            return;
        }
        if self
            .request
            .cancel
            .as_ref()
            .is_some_and(|c| c.is_cancelled())
        {
            self.finish(Outcome::Cancelled);
            return;
        }
        let session = self.session.borrow().clone();
        if let Some(session) = session {
            if !self.waiting.replace(false) {
                return;
            }
            self.view.submit.set_sensitive(false);
            self.view.secret.set_sensitive(false);
            session.answer(&self.view.secret);
        } else {
            self.start(self.view.account.selected() as usize);
        }
    }

    fn start(self: &Rc<Self>, index: usize) {
        if self.closed.get() || self.session.borrow().is_some() {
            return;
        }
        let Some(session) = Session::new(&self.request, index) else {
            self.finish(Outcome::Denied);
            return;
        };
        self.view.selected(&self.request.accounts[index].name);
        self.session.replace(Some(session.clone()));
        let weak = Rc::downgrade(self);
        session
            .object()
            .connect_local("request", false, move |args| {
                let dialog = weak.upgrade()?;
                if !dialog.closed.get() {
                    dialog.waiting.set(true);
                    dialog.view.request(
                        args.get(1)
                            .and_then(|v| v.get::<&str>().ok())
                            .unwrap_or("Response"),
                    );
                }
                None
            });
        for (signal, error) in [("show-error", true), ("show-info", false)] {
            let weak = Rc::downgrade(self);
            session.object().connect_local(signal, false, move |args| {
                let dialog = weak.upgrade()?;
                if !dialog.closed.get() {
                    dialog.view.message(
                        args.get(1)
                            .and_then(|v| v.get::<&str>().ok())
                            .unwrap_or_default(),
                        error,
                    );
                }
                None
            });
        }
        let weak = Rc::downgrade(self);
        session
            .object()
            .connect_local("completed", false, move |args| {
                let dialog = weak.upgrade()?;
                dialog.session.take();
                let granted = args.get(1).and_then(|v| v.get::<bool>().ok()) == Some(true);
                let cancelled = dialog
                    .request
                    .cancel
                    .as_ref()
                    .is_some_and(|c| c.is_cancelled());
                dialog.finish(if cancelled {
                    Outcome::Cancelled
                } else if granted {
                    Outcome::Authorized
                } else {
                    Outcome::Denied
                });
                None
            });
        session.start();
    }

    fn finish(&self, outcome: Outcome) {
        if self.closed.replace(true) {
            return;
        }
        self.view.clear();
        if let Some(source) = &self.request.cancel
            && let Some(handler) = self.handler.take()
        {
            source.disconnect_cancelled(handler);
        }
        let pending = self.session.take();
        if let Some(session) = pending {
            session.cancel();
        }
        self.view.window.destroy();
        self.reply.borrow_mut().complete(outcome);
        ACTIVE.with(|slot| slot.take());
    }
}

fn login() -> bool {
    if env::var("PICKLEDE_SESSION").as_deref() != Ok("1")
        || env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
    {
        return false;
    }
    let (Some(root), Ok(display)) = (env::var_os("XDG_RUNTIME_DIR"), env::var("WAYLAND_DISPLAY"))
    else {
        return false;
    };
    let root = PathBuf::from(root);
    if !root.is_absolute() || display.is_empty() || display.contains('/') {
        return false;
    }
    let uid = unsafe { libc::getuid() };
    uid != 0
        && uid == unsafe { libc::geteuid() }
        && [display.clone(), format!("{display}.ctl")]
            .iter()
            .all(|name| {
                fs::symlink_metadata(root.join(name))
                    .is_ok_and(|info| info.uid() == uid && info.file_type().is_socket())
            })
}

fn run() -> Result<()> {
    if env::args_os().len() == 2
        && env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check"))
    {
        polkit::check()?;
        return Ok(());
    }
    ensure!(
        env::args_os().len() == 1 && login(),
        "Authentication requires a PickleDE login"
    );
    ensure!(
        unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } == 0,
        "Cannot disable agent core dumps"
    );
    let _registration = polkit::register()?;
    let run = glib::MainLoop::new(None, false);
    for signal in [libc::SIGTERM, libc::SIGINT] {
        let quit = run.clone();
        glib::unix_signal_add_local_once(signal, move || {
            cancel(None);
            quit.quit();
        });
    }
    run.run();
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("picklede-auth: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
