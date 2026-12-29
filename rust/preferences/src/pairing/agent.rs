//! A non-default Agent1 is reachable only during a user-initiated pairing.
use super::*;
use std::{cell::RefCell, rc::Rc};

const PATH: &str = "/org/picklede/Preferences/Pairing";
const INTERFACE: &str = "org.bluez.Agent1";
const MANAGER: &str = "org.bluez.AgentManager1";
const XML: &str = r#"<node>
<interface name="org.bluez.Agent1">
  <method name="Release"/>
  <method name="Cancel"/>
  <method name="RequestPinCode"><arg type="o" direction="in"/><arg type="s" direction="out"/></method>
  <method name="DisplayPinCode"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
  <method name="RequestPasskey"><arg type="o" direction="in"/><arg type="u" direction="out"/></method>
  <method name="DisplayPasskey"><arg type="o" direction="in"/><arg type="u" direction="in"/><arg type="q" direction="in"/></method>
  <method name="RequestConfirmation"><arg type="o" direction="in"/><arg type="u" direction="in"/></method>
  <method name="RequestAuthorization"><arg type="o" direction="in"/></method>
  <method name="AuthorizeService"><arg type="o" direction="in"/><arg type="s" direction="in"/></method>
</interface>
</node>"#;

type Request = Rc<RefCell<Option<gio::DBusMethodInvocation>>>;

fn reject(request: &Request) {
    if let Some(call) = request.borrow_mut().take() {
        call.return_dbus_error("org.bluez.Error.Rejected", "Pairing was declined.");
    }
}

fn answer(method: &str, value: &str) -> Option<Variant> {
    match method {
        "RequestPinCode"
            if (1..=16).contains(&value.len())
                && value.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            Some((value,).to_variant())
        }
        "RequestPasskey"
            if (1..=6).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Some((value.parse::<u32>().ok()?,).to_variant())
        }
        "RequestConfirmation" | "RequestAuthorization" | "AuthorizeService" => {
            Some(().to_variant())
        }
        _ => None,
    }
}

fn prompt(area: &gtk::Box, method: &str, args: &Variant, request: &Request) {
    ui::empty(area);
    let message = match method {
        "RequestPinCode" => "Enter the device PIN (1–16 letters or digits).".into(),
        "RequestPasskey" => "Enter the passkey from the device (up to six digits).".into(),
        "RequestConfirmation" => format!(
            "Does the device show this code?  {:06}",
            args.child_get::<u32>(1)
        ),
        "RequestAuthorization" => "Allow this device to pair without a code?".into(),
        "AuthorizeService" => format!("Allow Bluetooth service {}?", args.child_get::<String>(1)),
        _ => {
            reject(request);
            return;
        }
    };
    let label = ui::label(&message, "heading");
    label.set_widget_name("pairing-question");
    area.append(&label);
    let input = gtk::PasswordEntry::new();
    input.set_widget_name("pairing-code");
    if matches!(method, "RequestPinCode" | "RequestPasskey") {
        input.update_property(&[gtk::accessible::Property::Label("Bluetooth pairing code")]);
        area.append(&input);
        input.grab_focus();
    }
    let buttons = ui::hbox(8);
    for (name, title, yes) in [
        ("pairing-deny", "Reject", false),
        ("pairing-accept", "Confirm", true),
    ] {
        let (method, weak, entry, pending) = (
            method.to_owned(),
            area.downgrade(),
            input.clone(),
            request.clone(),
        );
        let button = ui::button(title, move || {
            let Some(area) = weak.upgrade().filter(|a| a.is_mapped()) else {
                return;
            };
            if yes {
                let Some(value) = answer(&method, &entry.text()) else {
                    entry.add_css_class("error");
                    return;
                };
                if let Some(call) = pending.borrow_mut().take() {
                    call.return_value(Some(&value));
                }
            } else {
                reject(&pending);
            }
            entry.set_text("");
            ui::empty(&area);
        });
        button.set_widget_name(name);
        buttons.append(&button);
    }
    area.append(&buttons);
}

struct Agent<'a> {
    link: &'a Link,
    id: Option<gio::RegistrationId>,
    pending: Request,
}
impl Drop for Agent<'_> {
    fn drop(&mut self) {
        reject(&self.pending);
        if let Some(id) = self.id.take() {
            let _ = self.link.bus.unregister_object(id);
        }
        // The dedicated Link closes after this request. BlueZ removes the agent on disconnect.
    }
}

pub(super) async fn pair(link: &Link, device: &Device, area: &gtk::Box) -> Result<()> {
    let node = gio::DBusNodeInfo::for_xml(XML)?;
    let interface = node
        .lookup_interface(INTERFACE)
        .context("Invalid pairing agent interface.")?;
    let pending = Request::default();
    let current = pending.clone();
    let owner = link.owner.clone();
    let selected = device.path.clone();
    let weak = area.downgrade();
    let id = link
        .bus
        .register_object(PATH, &interface)
        .method_call(move |_, sender, _, _, method, args, call| {
            let Some(area) = weak
                .upgrade()
                .filter(|a| a.is_mapped() && sender == Some(owner.as_str()))
            else {
                call.return_dbus_error("org.bluez.Error.Rejected", "This pairing is unavailable.");
                return;
            };
            if matches!(method, "Release" | "Cancel") {
                reject(&current);
                ui::empty(&area);
                call.return_value(None);
                return;
            }
            if args.child_get::<ObjectPath>(0) != selected || current.borrow().is_some() {
                call.return_dbus_error("org.bluez.Error.Rejected", "Unexpected pairing request.");
                return;
            }
            if matches!(method, "DisplayPinCode" | "DisplayPasskey") {
                let code = if method == "DisplayPinCode" {
                    args.child_get::<String>(1)
                } else {
                    format!("{:06}", args.child_get::<u32>(1))
                };
                ui::empty(&area);
                area.append(&ui::label(
                    &format!("Type {code} on the device."),
                    "heading",
                ));
                call.return_value(None);
            } else {
                current.replace(Some(call));
                prompt(&area, method, &args, &current);
            }
        })
        .build()?;
    let _agent = Agent {
        link,
        id: Some(id),
        pending,
    };
    let path = ObjectPath::try_from(PATH)?;
    link.call(
        "/org/bluez",
        MANAGER,
        "RegisterAgent",
        Some(&(path.clone(), "KeyboardDisplay").to_variant()),
    )
    .await?;
    let result = link.call(&device.path, DEVICE, "Pair", None).await;
    let _ = link
        .call(
            "/org/bluez",
            MANAGER,
            "UnregisterAgent",
            Some(&(path,).to_variant()),
        )
        .await;
    result.context("Pairing was cancelled or failed. Check the device and try again.")?;
    ensure!(
        link.list().await?.1.iter().any(|d| d.path == device.path
            && d.adapter == device.adapter
            && d.address == device.address
            && d.paired),
        "BlueZ did not confirm the pairing. Refresh and check the device."
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_private_codes_and_unsupported_prompts() {
        assert_eq!(
            answer("RequestPasskey", "001234").unwrap().get::<(u32,)>(),
            Some((1234,))
        );
        assert_eq!(
            answer("RequestPinCode", "0123").unwrap().get::<(String,)>(),
            Some(("0123".into(),))
        );
        for input in ["", "1234567", "20a", "-1", "1.2"] {
            assert!(answer("RequestPasskey", input).is_none());
        }
        for input in ["", "01234567890123456", "a b"] {
            assert!(answer("RequestPinCode", input).is_none());
        }
        assert!(answer("Unknown", "").is_none());
    }
}
