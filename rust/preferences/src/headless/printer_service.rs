use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
#[ignore = "Requires a disposable CUPS client fixture"]
fn printer_queues() {
    let (_app, bus, ui, win) = providers::session("Desktop");
    let home = glib::home_dir();
    let log = home.join("cups-requests");
    let tools = ["lpstat", "lpoptions", "cancel"];
    for name in tools {
        let path = home.join("bin").join(name);
        assert!(!path.exists());
        fs::write(
            &path,
            r#"#!/usr/bin/python3 -I
from pathlib import Path
import sys
home=Path.home()
command=Path(sys.argv[0]).name
args=sys.argv[1:]
with (home/'cups-requests').open('a') as output:
    print(command,*args,file=output)
default=home/'printer-choice'
job=home/'queued-job'
if command=='lpstat':
    if (home/'no-service').exists():sys.exit('server unavailable')
    if args==['-p']:
        if (home/'empty-printers').exists():sys.exit('lpstat: No destinations added.')
        print('printer Office is idle. enabled since Mon')
        print('printer Desk-1 disabled since Fri\n\tPrinter offline')
        if (home/'new-printer').exists():print('printer Laser is idle. enabled since Fri')
    elif args==['-H']:print('print.example:631' if (home/'remote').exists() else 'localhost:631')
    elif args==['-a','Laser']:
        if (home/'new-printer').read_text()=='accepting':print('Laser accepting requests since Fri')
    elif args==['-W','not-completed','-o','Laser']:
        if (home/'shared-job').exists():print('Laser-40 other 4096 Mon')
    elif args==['-d']:
        if default.exists():print('system default destination: '+default.read_text())
        else:print('no system default destination')
    elif args==['-W','not-completed','-u']:
        if job.exists():print('Desk-1-42   fixture   2048   '+job.read_text())
    else:sys.exit(2)
elif (home/'cups-denied').exists():sys.exit('permission denied')
elif command=='lpoptions' and args==['-d','Office']:default.write_text('Office')
elif command=='cancel' and args==['Desk-1-42']:job.unlink()
else:sys.exit(2)
"#,
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let visible = |name: &str| child(win.upcast_ref(), name).is_some_and(|w| w.is_sensitive());
    let press = |name: &str| find::<gtk::Button>(&win, name).emit_clicked();
    let message = || find::<gtk::Label>(&win, "settings-message").text();
    let default = || find::<gtk::Label>(&win, "printer-default").text();
    let ready = || visible("printer-default");
    let confirm = || find::<gtk::CheckButton>(&win, "printer-confirm-Desk-1-42").set_active(true);
    ui.go("System");
    pump();
    assert!(!log.exists());
    fs::write(home.join("no-service"), "").unwrap();
    ui.go("Printers");
    wait_until(|| {
        find::<gtk::Label>(&win, "printer-status")
            .text()
            .contains("failed")
    });
    fs::remove_file(home.join("no-service")).unwrap();
    fs::write(home.join("empty-printers"), "").unwrap();
    press("printer-refresh");
    wait_until(ready);
    assert!(default().contains("No default"));
    assert!(!visible("printer-use-Office"));
    fs::remove_file(home.join("empty-printers")).unwrap();
    fs::write(home.join("queued-job"), "Mon").unwrap();
    fs::write(home.join("cups-denied"), "").unwrap();
    press("printer-refresh");
    wait_until(|| visible("printer-use-Office"));
    assert!(!visible("printer-cancel-Desk-1-42"));
    press("printer-use-Office");
    wait_until(|| ready() && message().contains("permissions"));
    assert!(default().contains("No default"));
    fs::remove_file(home.join("cups-denied")).unwrap();
    press("printer-use-Office");
    wait_until(|| ready() && default().contains("Office"));
    assert!(!visible("printer-use-Office"));
    confirm();
    fs::write(home.join("queued-job"), "Tue").unwrap();
    press("printer-cancel-Desk-1-42");
    wait_until(|| ready() && message().contains("changed"));
    assert!(home.join("queued-job").exists());
    confirm();
    press("printer-cancel-Desk-1-42");
    wait_until(|| ready() && message().contains("no longer pending"));
    assert!(!home.join("queued-job").exists());
    assert!(!visible("printer-confirm-Desk-1-42"));
    let helper = "org.opensuse.CupsPkHelper.Mechanism";
    claim(&bus, helper);
    let info=gio::DBusNodeInfo::for_xml(r#"<node><interface name="org.opensuse.CupsPkHelper.Mechanism">
        <method name="PrinterAdd"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
        <method name="PrinterSetEnabled"><arg type="s" direction="in"/><arg type="b" direction="in"/><arg type="s" direction="out"/></method>
        <method name="PrinterSetAcceptJobs"><arg type="s" direction="in"/><arg type="b" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
        <method name="PrinterDelete"><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
    </interface></node>"#).unwrap();
    let root = home.clone();
    let service = bus
        .register_object("/", &info.lookup_interface(helper).unwrap())
        .method_call(move |_, _, _, _, method, args, call| {
            assert_eq!(args.child_get::<String>(0), "Laser");
            let queue = root.join("new-printer");
            match method {
                "PrinterAdd" => {
                    assert_eq!(args.child_get::<String>(1), "ipps://printer.test/ipp/print");
                    assert_eq!(args.child_get::<String>(2), "everywhere");
                    if root.join("pk-denied").exists() {
                        call.return_dbus_error(
                            "org.opensuse.CupsPkHelper.Mechanism.NotPrivileged",
                            "Denied",
                        );
                        return;
                    }
                    fs::write(&queue, "creating").unwrap();
                }
                "PrinterSetEnabled" => {
                    assert!(args.child_get::<bool>(1));
                    assert_eq!(fs::read_to_string(&queue).unwrap(), "creating");
                    fs::write(&queue, "enabled").unwrap();
                }
                "PrinterSetAcceptJobs" => {
                    assert!(args.child_get::<bool>(1));
                    assert_eq!(fs::read_to_string(&queue).unwrap(), "enabled");
                    fs::write(&queue, "accepting").unwrap();
                }
                "PrinterDelete" => fs::remove_file(queue).unwrap(),
                _ => panic!("unexpected administration call"),
            }
            call.return_value(Some(&("",).to_variant()));
        })
        .build()
        .unwrap();
    let expand = || find::<gtk::Expander>(&win, "printer-manage").set_expanded(true);
    let add = |value: &str| {
        expand();
        find::<gtk::Entry>(&win, "printer-name").set_text(value);
        find::<gtk::Entry>(&win, "printer-uri").set_text("ipps://printer.test/ipp/print");
        press("printer-add");
    };
    let remove = |name: &str| {
        expand();
        find::<gtk::Entry>(&win, "printer-confirm-remove").set_text(name);
        press("printer-remove");
    };
    add("office");
    wait_until(|| ready() && message().contains("already exists"));
    fs::write(home.join("remote"), "").unwrap();
    add("Laser");
    wait_until(|| ready() && message().contains("remote"));
    fs::remove_file(home.join("remote")).unwrap();
    fs::write(home.join("pk-denied"), "").unwrap();
    add("Laser");
    wait_until(|| ready() && message().contains("authorization"));
    assert!(!home.join("new-printer").exists());
    fs::remove_file(home.join("pk-denied")).unwrap();
    add("Laser");
    wait_until(|| visible("printer-use-Laser") && message().contains("accepting jobs"));
    remove("laser");
    assert!(message().contains("exact name"));
    fs::write(home.join("shared-job"), "").unwrap();
    remove("Laser");
    wait_until(|| ready() && message().contains("pending jobs"));
    assert!(home.join("new-printer").exists());
    fs::remove_file(home.join("shared-job")).unwrap();
    remove("Laser");
    wait_until(|| ready() && message().contains("removed"));
    assert!(!visible("printer-use-Laser"));
    bus.unregister_object(service).unwrap();
    ui.go("Desktop");
    let requests = fs::read_to_string(&log).unwrap();
    pump();
    assert_eq!(fs::read_to_string(&log).unwrap(), requests);
    assert_eq!(requests.matches("cancel Desk-1-42").count(), 1);
    win.close();
    pump();
    for name in tools {
        fs::remove_file(home.join("bin").join(name)).unwrap();
    }
}
