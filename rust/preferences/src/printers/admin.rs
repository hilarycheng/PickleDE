//! Local print queue administration through the system's CUPS polkit helper.
use super::*;
const HELPER: &str = "org.opensuse.CupsPkHelper.Mechanism";

fn driverless(url: &str) -> bool {
    url.len() <= 1024
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        && glib::Uri::parse(url, glib::UriFlags::NONE).is_ok_and(|uri| {
            matches!(uri.scheme().as_str(), "ipp" | "ipps")
                && uri.host().is_some_and(|s| !s.is_empty())
                && uri.userinfo().is_none()
                && uri.port() != 0
                && uri.fragment().is_none()
                && uri.query().is_none()
                && uri.path().starts_with('/')
        })
}
async fn local() -> Result<gio::DBusConnection> {
    let server = cups("lpstat", &["-H"]).await?;
    ensure!(
        matches!(
            server.trim(),
            "localhost:631"
                | "127.0.0.1:631"
                | "[::1]:631"
                | "/var/run/cups/cups.sock"
                | "/run/cups/cups.sock"
        ),
        "Use the remote server's administrator to manage these queues."
    );
    services::system().await
}
async fn request(bus: &gio::DBusConnection, method: &str, args: glib::Variant) -> Result<()> {
    let (failure,) = bus
        .call_future(
            Some(HELPER),
            "/",
            HELPER,
            method,
            Some(&args),
            None,
            gio::DBusCallFlags::ALLOW_INTERACTIVE_AUTHORIZATION,
            30000,
        )
        .await
        .context(
            "Queue change not confirmed. Check cups-pk-helper and authorization, then refresh.",
        )?
        .get::<(String,)>()
        .context("Unexpected response from the print service.")?;
    ensure!(
        failure.is_empty(),
        "CUPS rejected the change. Check the queue, permissions and printer availability."
    );
    Ok(())
}

pub(super) async fn add(name: &str, url: &str) -> Result<&'static str> {
    ensure!(
        valid_name(name) && name.as_bytes()[0].is_ascii_alphanumeric(),
        "Start the queue name with a letter or digit. Use letters, digits, dashes, dots or underscores."
    );
    ensure!(
        driverless(url),
        "Enter an ipp:// or ipps:// printer address without credentials, query or fragment."
    );
    let bus = local().await?;
    ensure!(
        !printers()
            .await?
            .iter()
            .any(|q| q.name.eq_ignore_ascii_case(name)),
        "This queue already exists. Choose a new name."
    );
    request(
        &bus,
        "PrinterAdd",
        (name, url, "everywhere", name, "").to_variant(),
    )
    .await?;
    let partial = "Queue creation requested. Check its status before trying again.";
    ensure!(
        printers()
            .await
            .context(partial)?
            .iter()
            .any(|q| q.name == name),
        partial
    );
    request(&bus, "PrinterSetEnabled", (name, true).to_variant())
        .await
        .context("Queue created. Check permissions to enable it.")?;
    request(&bus, "PrinterSetAcceptJobs", (name, true, "").to_variant())
        .await
        .context("Queue created. Check permissions to accept jobs.")?;
    let queue = printers()
        .await
        .context(partial)?
        .into_iter()
        .find(|q| q.name == name)
        .context(partial)?;
    ensure!(
        !queue.status.starts_with("disabled"),
        "Queue created but still disabled. Refresh and check the printer."
    );
    ensure!(
        cups("lpstat", &["-a", name])
            .await
            .context(partial)?
            .starts_with(&format!("{name} accepting requests")),
        "Queue created. CUPS did not confirm it is accepting jobs."
    );
    Ok("Printer added and accepting jobs.")
}

pub(super) async fn remove(queue: &Queue) -> Result<&'static str> {
    ensure!(
        valid_name(&queue.name),
        "Use the CUPS administrator for this queue."
    );
    let bus = local().await?;
    ensure!(
        printers().await?.contains(queue),
        "Queue status changed. Refresh before removing the printer."
    );
    let pending = cups("lpstat", &["-W", "not-completed", "-o", &queue.name]).await?;
    ensure!(
        pending.trim().is_empty(),
        "This queue still has pending jobs. Finish or cancel them before removal."
    );
    request(&bus, "PrinterDelete", (&queue.name,).to_variant()).await?;
    ensure!(
        !printers()
            .await?
            .iter()
            .any(|q| q.name.eq_ignore_ascii_case(&queue.name)),
        "Queue removal was not confirmed. Refresh to check the printer."
    );
    Ok("Printer queue removed.")
}

pub(super) fn form(ui: &Model, area: &gtk::Box, queues: &[Queue]) {
    let expander = gtk::Expander::new(Some("Add or remove a local print queue"));
    let body = ui::vbox(6);
    body.append(&ui::label("These changes affect every local user and may require authorization. Use a trusted driverless IPP Everywhere printer.","muted"));
    let entry = |title: &str, name: &str, example: &str| {
        let input = gtk::Entry::builder()
            .width_chars(22)
            .placeholder_text(example)
            .build();
        input.set_widget_name(name);
        input.update_property(&[gtk::accessible::Property::Label(title)]);
        ui::row(&body, title, "", &input);
        input
    };
    let name = entry("New queue", "printer-name", "Office");
    let address = entry(
        "Printer address",
        "printer-uri",
        "ipps://printer.local/ipp/print",
    );
    let (editor, weak) = (ui.clone(), area.downgrade());
    let add = ui::button("Add printer", move || {
        if let Some(parent) = weak.upgrade() {
            perform(
                &editor,
                &parent,
                Action::Add(name.text().trim().into(), address.text().trim().into()),
            );
        }
    });
    add.set_widget_name("printer-add");
    body.append(&add);
    if !queues.is_empty() {
        body.append(&ui::label(
            "Remove a queue for all local users. Check your default printer after removal.",
            "muted",
        ));
        let remove = entry(
            "Type the exact queue name",
            "printer-confirm-remove",
            "Queue to remove",
        );
        let (editor, weak, list) = (ui.clone(), area.downgrade(), queues.to_vec());
        let button = ui::button("Remove queue", move || {
            let Some(queue) = list.iter().find(|q| q.name == remove.text().as_str()) else {
                editor.note("Type the exact name of a queue shown above.", true);
                return;
            };
            if let Some(parent) = weak.upgrade() {
                perform(&editor, &parent, Action::Remove(queue.clone()));
            }
        });
        button.set_widget_name("printer-remove");
        button.add_css_class("destructive-action");
        body.append(&button);
    }
    expander.set_widget_name("printer-manage");
    expander.set_child(Some(&body));
    area.append(&expander);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_printer_addresses_to_ipp() {
        assert!(driverless("ipps://printer.local/ipp/print"));
        assert!(driverless("ipp://192.0.2.1:631/printers/example"));
        for url in [
            "file:///etc/hosts",
            "ipp://user:secret@host/path",
            "ipp:///queue",
            "ipp://host/path?secret",
            "https://host/path",
            "usb://Device/Queue",
        ] {
            assert!(!driverless(url));
        }
    }
}
