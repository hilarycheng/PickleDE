use crate::{ipc::Endpoint, prefs::Settings};
use anyhow::{Context, Result, ensure};
use gio::{DBusCallFlags, DBusConnection, DBusSignalFlags, prelude::*};
use glib::{VariantTy, future_with_timeout, timeout_future, variant::Handle};
use std::{
    cell::{Cell, RefCell},
    os::fd::OwnedFd,
    rc::Rc,
    time::{Duration, Instant},
};

const LOGIN: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SLEEP_LIMIT: Duration = Duration::from_secs(3);

struct Power {
    ctl: Rc<Endpoint>,
    prefs: Rc<Settings>,
    bus: DBusConnection,
    inhibitor: RefCell<Option<OwnedFd>>,
    generation: Cell<u64>,
}

impl Power {
    async fn inhibit(&self) -> Result<()> {
        if self.inhibitor.borrow().is_some() {
            return Ok(());
        }
        let generation = self.generation.get();
        let request = ("sleep", "PickleDE", "Lock before sleep", "delay").to_variant();
        let (reply, fds) = self
            .bus
            .call_with_unix_fd_list_future(
                Some(LOGIN),
                PATH,
                MANAGER,
                "Inhibit",
                Some(&request),
                Some(VariantTy::new("(h)")?),
                DBusCallFlags::NONE,
                2000,
                gio::UnixFDList::NONE,
            )
            .await?;
        let (Handle(index),) = reply.get::<(Handle,)>().context("Invalid logind reply")?;
        let fds = fds.context("Missing logind descriptor")?;
        ensure!(
            (0..fds.length()).contains(&index),
            "Invalid logind descriptor"
        );
        if self.generation.get() == generation {
            self.inhibitor.replace(Some(fds.get(index)?));
        }
        Ok(())
    }

    async fn confirm_lock(&self, generation: u64) -> Result<()> {
        let mut state = self.ctl.query().await?;
        if state["locked"] != true && generation == self.generation.get() {
            self.ctl.send("lock-session").await?;
            state = self.ctl.query().await?;
        }
        while generation == self.generation.get()
            && !(state["locked"] == true && state["lock_confirmed"] == true)
        {
            timeout_future(Duration::from_millis(50)).await;
            state = self.ctl.query().await?;
        }
        Ok(())
    }

    async fn sleep(&self, generation: u64, preparing: bool, start: Instant) -> Result<()> {
        if !preparing {
            self.prefs.request(true);
            return self.inhibit().await;
        }
        // Keep the inhibitor until logind's own deadline if lock confirmation fails.
        future_with_timeout(
            SLEEP_LIMIT.saturating_sub(start.elapsed()),
            self.confirm_lock(generation),
        )
        .await??;
        ensure!(start.elapsed() < SLEEP_LIMIT, "Late lock confirmation");
        if generation == self.generation.get() {
            self.inhibitor.take();
        }
        Ok(())
    }
}

pub async fn start(ctl: Rc<Endpoint>, prefs: Rc<Settings>) -> Result<gio::SignalSubscription> {
    let bus = crate::connect_bus(gio::BusType::System).await?;
    let power = Rc::new(Power {
        ctl,
        prefs,
        bus,
        inhibitor: RefCell::default(),
        generation: Cell::new(0),
    });
    let handler = power.clone();
    let signals = power.bus.subscribe_to_signal(
        Some(LOGIN),
        Some(MANAGER),
        Some("PrepareForSleep"),
        Some(PATH),
        None,
        DBusSignalFlags::NONE,
        move |event| {
            if let Some((preparing,)) = event.parameters.get::<(bool,)>() {
                let handler = handler.clone();
                let generation = handler.generation.get().wrapping_add(1);
                handler.generation.set(generation);
                let start = Instant::now();
                glib::spawn_future_local(async move {
                    if let Err(error) = handler.sleep(generation, preparing, start).await {
                        eprintln!("picklede-settings: sleep: {error}");
                    }
                });
            }
        },
    );
    if let Err(error) = power.inhibit().await {
        eprintln!("picklede-settings: logind: {error}");
    }
    Ok(signals)
}
