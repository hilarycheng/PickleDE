//! Bounded requests for pages that use system services on demand.
use crate::config;
use anyhow::{Context, Result, ensure};
use gtk::{gio, glib, prelude::*};
use std::{collections::BTreeMap, time::Duration};

pub type Properties = BTreeMap<String, glib::Variant>;
const PROPS: &str = "org.freedesktop.DBus.Properties";

pub async fn system() -> Result<gio::DBusConnection> {
    ensure!(
        config::in_session(),
        "Open this page in a PickleDE login session."
    );
    let bus = glib::future_with_timeout(
        Duration::from_secs(3),
        gio::bus_get_future(gio::BusType::System),
    )
    .await
    .context("The system bus timed out.")?
    .context("System bus unavailable.")?;
    bus.set_exit_on_close(false);
    Ok(bus)
}

#[derive(Clone, Copy)]
pub struct Service {
    pub name: &'static str,
    pub path: &'static str,
    pub interface: &'static str,
}

impl Service {
    pub async fn read(&self, bus: &gio::DBusConnection) -> Result<Properties> {
        let reply = bus
            .call_future(
                Some(self.name),
                self.path,
                PROPS,
                "GetAll",
                Some(&(self.interface,).to_variant()),
                None,
                // These systemd services normally exit between requests.
                if matches!(
                    self.name,
                    "org.freedesktop.timedate1"
                        | "org.freedesktop.hostname1"
                        | "org.freedesktop.locale1"
                ) {
                    gio::DBusCallFlags::NONE
                } else {
                    gio::DBusCallFlags::NO_AUTO_START
                },
                3000,
            )
            .await?;
        let (props,) = reply
            .get::<(Properties,)>()
            .context("Invalid service reply.")?;
        Ok(props)
    }

    pub async fn request(
        &self,
        bus: &gio::DBusConnection,
        method: &str,
        args: &glib::Variant,
    ) -> Result<()> {
        bus.call_future(
            Some(self.name),
            self.path,
            self.interface,
            method,
            Some(args),
            None,
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            25_000,
        )
        .await
        .context("The system did not accept the change. Check permissions and refresh.")?;
        Ok(())
    }

    pub async fn set(
        &self,
        bus: &gio::DBusConnection,
        key: &str,
        value: glib::Variant,
    ) -> Result<()> {
        bus.call_future(
            Some(self.name),
            self.path,
            PROPS,
            "Set",
            Some(&(self.interface, key, value).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START | gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            25000,
        )
        .await
        .context("The service did not accept the change. Check permissions and refresh.")?;
        Ok(())
    }
}

// Cancelling GIO's pipe read alone leaves the child running. Stop it when a page
// drops its pending read or a timeout expires. Confirmed actions use independent tasks.
pub async fn output(
    child: &gio::Subprocess,
) -> Result<(Option<glib::GString>, Option<glib::GString>), glib::Error> {
    struct Pending<'a>(Option<&'a gio::Subprocess>);
    impl Drop for Pending<'_> {
        fn drop(&mut self) {
            if let Some(child) = self.0 {
                child.force_exit();
            }
        }
    }
    let mut pending = Pending(Some(child));
    let reply = child.communicate_utf8_future(None).await?;
    pending.0 = None;
    Ok(reply)
}

pub fn load(area: &gtk::Box, request: impl Future<Output = ()> + 'static) {
    let handle = glib::spawn_future_local(request);
    area.connect_unmap(move |_| handle.abort());
}
