//! User-initiated actions on active notifications and verified saved screenshots.
use crate::{Error, PATH, Target, WeakApp};
use gio::prelude::*;

const INTERFACE: &str = "org.picklede.NotificationCenter";
const XML: &str = r#"<node>
 <interface name="org.picklede.NotificationCenter">
  <method name="List"><arg type="a(utsssbas)" direction="out"/></method>
  <method name="Respond">
   <arg type="u" direction="in"/><arg type="t" direction="in"/>
   <arg type="i" direction="in"/>
  </method>
  <method name="ListSaved"><arg type="a(stttxx)" direction="out"/></method>
  <method name="RespondSaved">
   <arg type="(stttxx)" direction="in"/>
   <arg type="s" direction="in"/>
  </method>
 </interface>
</node>"#;

// A session bus name alone does not identify the installed Settings client.
fn settings(bus: &gio::DBusConnection, sender: Option<&str>) -> Option<()> {
    let (pid,) = bus
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            Some(&(sender?,).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            500,
            gio::Cancellable::NONE,
        )
        .ok()?
        .get::<(u32,)>()?;
    let expected = std::env::current_exe()
        .ok()?
        .with_file_name("picklede-preferences");
    (std::fs::read_link(format!("/proc/{pid}/exe")).ok()? == expected).then_some(())
}

pub fn register(bus: &gio::DBusConnection, weak: WeakApp) -> Result<gio::RegistrationId, Error> {
    let info = gio::DBusNodeInfo::for_xml(XML)?
        .lookup_interface(INTERFACE)
        .ok_or("missing notification center interface")?;
    Ok(bus
        .register_object(PATH, &info)
        .method_call(move |bus, sender, _, _, method, args, reply| {
            if settings(&bus, sender).is_none() {
                reply.return_dbus_error(
                    "org.freedesktop.DBus.Error.AccessDenied",
                    "Requires PickleDE Settings",
                );
                return;
            }
            // Screenshot inventory is read from disk only on demand, independent
            // of the passive banner queue. Never block its display thread.
            if method == "ListSaved" {
                glib::MainContext::default().spawn_local(async move {
                    let items = gio::spawn_blocking(crate::screenshot::saved_list).await;
                    match items {
                        Ok(items) => reply.return_value(Some(&(items,).to_variant())),
                        Err(_) => reply.return_dbus_error(
                            "org.freedesktop.DBus.Error.Failed",
                            "Could not list screenshots",
                        ),
                    }
                });
                return;
            }
            if method == "RespondSaved" {
                let Some((item, action)) = args.get::<(crate::screenshot::Saved, String)>() else {
                    reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Invalid screenshot identity",
                    );
                    return;
                };
                if !matches!(
                    action.as_str(),
                    "copy" | "open" | "markup" | "folder" | "trash"
                ) {
                    reply.return_dbus_error(
                        "org.freedesktop.DBus.Error.InvalidArgs",
                        "Unknown screenshot action",
                    );
                    return;
                }
                glib::MainContext::default().spawn_local(async move {
                    let result = gio::spawn_blocking(move || {
                        crate::screenshot::saved_action(&item, &action)
                    })
                    .await;
                    if matches!(result, Ok(true)) {
                        reply.return_value(None);
                    } else {
                        reply.return_dbus_error(
                            "org.freedesktop.DBus.Error.Failed",
                            "Screenshot changed or action unavailable",
                        );
                    }
                });
                return;
            }
            let Some(rc) = weak.upgrade() else {
                reply.return_dbus_error("org.freedesktop.DBus.Error.NoReply", "Service closed");
                return;
            };
            let mut app = rc.borrow_mut();
            if method == "List" {
                let items = app
                    .queue
                    .iter_mut()
                    .filter(|n| n.visible)
                    .map(|n| {
                        let d = &n.data;
                        (
                            n.id,
                            n.revision,
                            d.app.as_str(),
                            d.title.as_str(),
                            d.body.as_str(),
                            d.default,
                            d.actions
                                .iter()
                                .map(|a| a.title.as_str())
                                .collect::<Vec<_>>(),
                        )
                    })
                    .collect::<Vec<_>>();
                reply.return_value(Some(&(items,).to_variant()));
                return;
            }
            // Never apply a stale button to a replacement notification.
            if method == "Respond"
                && let Some((id, revision, index)) = args.get::<(u32, u64, i32)>()
                && let Some(n) = app.queue.get(id)
                && n.visible
                && n.revision == revision
            {
                let target = match index {
                    -2 => Some(Target::Close),
                    -1 if n.data.default => Some(Target::Body),
                    i if (i as usize) < n.data.actions.len() => Some(Target::Action(i as usize)),
                    _ => None,
                };
                if let Some(target) = target {
                    app.click(id, target);
                    reply.return_value(None);
                    return;
                }
            }
            reply.return_dbus_error(
                "org.freedesktop.DBus.Error.InvalidArgs",
                "Notification changed or expired",
            );
        })
        .build()?)
}
