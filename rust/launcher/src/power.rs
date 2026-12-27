//! Power actions are available only in the direct login. Keep authorization
//! and the logind request on one bus connection, even across the screen lock.
use anyhow::{Context, Result, bail, ensure};
use gio::{DBusCallFlags, DBusConnection};
use glib::{VariantTy, future_with_timeout, timeout_future, variant::ToVariant};
use serde_json::Value;
use std::{collections::BTreeMap, env, time::Duration};

// Use the same bounded, inode-pinned compositor channel as the sleep inhibitor.
// Only the query and command parts of the shared endpoint are needed here.
#[path = "../../settings/src/ipc.rs"]
#[allow(dead_code)]
mod ipc;

const LOGIN: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const AUTHORITY: &str = "org.freedesktop.PolicyKit1.Authority";
const AUTH_MS: i32 = 120_000;
const LOCK_LIMIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Suspend,
    Restart,
    ShutDown,
}

impl Operation {
    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "suspend" => Self::Suspend,
            "restart" => Self::Restart,
            "shutdown" => Self::ShutDown,
            _ => bail!("Expected suspend, restart or shutdown."),
        })
    }

    fn methods(self) -> (&'static str, &'static str) {
        match self {
            Self::Suspend => ("CanSuspend", "Suspend"),
            Self::Restart => ("CanReboot", "Reboot"),
            Self::ShutDown => ("CanPowerOff", "PowerOff"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Allowed,
    Challenge,
}

pub fn login(state: &Value) -> bool {
    env::var("PICKLEDE_SESSION").as_deref() == Ok("1")
        && env::var_os("PICKLEDE_PREVIEW_DIR").is_none()
        && state["backend"] == "direct"
        && state["locked"] != true
}

pub struct Power {
    bus: DBusConnection,
    ctl: ipc::Endpoint,
    pub available: Vec<(Operation, Access)>,
}

impl Power {
    pub async fn discover(state: &Value) -> Result<Self> {
        ensure!(login(state), "Open the power menu in a PickleDE login.");
        let ctl = ipc::Endpoint::from_env()?;
        let bus = gio::bus_get_future(gio::BusType::System).await?;
        bus.set_exit_on_close(false);
        let mut power = Self {
            bus,
            ctl,
            available: Vec::new(),
        };
        for op in [Operation::Suspend, Operation::Restart, Operation::ShutDown] {
            if let Ok(access) = power.access(op).await {
                power.available.push((op, access));
            }
        }
        Ok(power)
    }

    async fn access(&self, op: Operation) -> Result<Access> {
        let reply = self
            .bus
            .call_future(
                Some(LOGIN),
                PATH,
                MANAGER,
                op.methods().0,
                None,
                Some(VariantTy::new("(s)")?),
                DBusCallFlags::NO_AUTO_START,
                500,
            )
            .await?;
        match reply.child_value(0).str() {
            Some("yes") => Ok(Access::Allowed),
            Some("challenge") => Ok(Access::Challenge),
            _ => bail!("This power action is unavailable."),
        }
    }

    async fn verify_session(&self) -> Result<()> {
        ensure!(
            login(&self.ctl.query().await?),
            "This login is no longer active."
        );
        Ok(())
    }

    // An interactive Suspend after locking would put the authorization
    // prompt behind the locker. Ask first and let logind verify the result.
    async fn authorize_suspend(&self) -> Result<()> {
        let unique = self
            .bus
            .unique_name()
            .context("The system bus disconnected.")?;
        let subject = (
            "system-bus-name",
            BTreeMap::from([("name", unique.as_str().to_variant())]),
        );
        let request = (
            subject,
            "org.freedesktop.login1.suspend",
            BTreeMap::<String, String>::new(),
            1u32,
            "",
        )
            .to_variant();
        let reply = self
            .bus
            .call_future(
                Some("org.freedesktop.PolicyKit1"),
                "/org/freedesktop/PolicyKit1/Authority",
                AUTHORITY,
                "CheckAuthorization",
                Some(&request),
                Some(VariantTy::new("((bba{ss}))")?),
                DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
                AUTH_MS,
            )
            .await?;
        ensure!(
            reply.child_value(0).child_value(0).get::<bool>() == Some(true),
            "Suspend authorization was cancelled or denied."
        );
        ensure!(
            self.access(Operation::Suspend).await? == Access::Allowed,
            "Suspend still requires authentication. The screen remains unlocked."
        );
        Ok(())
    }

    async fn lock(&self) -> Result<()> {
        ensure!(
            self.ctl.send("lock-session").await? == "ok",
            "Lock request failed."
        );
        let mut locking = false;
        loop {
            let state = self.ctl.query().await?;
            if state["locked"] == true {
                if state["lock_confirmed"] == true {
                    return Ok(());
                }
                locking = true;
            } else {
                ensure!(!locking && login(&state), "Screen lock cancelled.");
            }
            timeout_future(Duration::from_millis(40)).await;
        }
    }

    pub async fn execute(&self, op: Operation) -> Result<()> {
        ensure!(
            self.available.iter().any(|(action, _)| *action == op),
            "This power action is unavailable."
        );
        self.verify_session().await?;
        let access = self.access(op).await?;
        let interactive = op != Operation::Suspend;
        let flags = if interactive {
            DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION
        } else {
            if access == Access::Challenge {
                self.authorize_suspend().await?;
            }
            DBusCallFlags::NONE
        };
        self.verify_session().await?;
        if op == Operation::Suspend {
            future_with_timeout(LOCK_LIMIT, self.lock())
                .await
                .context("Screen lock timed out. Suspend cancelled.")??;
        }
        ensure!(self.ctl.current(), "The login changed.");
        self.bus
            .call_future(
                Some(LOGIN),
                PATH,
                MANAGER,
                op.methods().1,
                Some(&(interactive,).to_variant()),
                Some(VariantTy::new("()")?),
                flags,
                AUTH_MS,
            )
            .await?;
        Ok(())
    }
}
