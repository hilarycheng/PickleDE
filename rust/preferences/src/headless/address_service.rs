use super::*;
use std::fs;

pub(super) fn check(ui: &ui::Model, win: &gtk::ApplicationWindow) {
    let home = glib::home_dir();
    let nmcli = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap()).join("bin/nmcli");
    assert_eq!(glib::find_program_in_path("nmcli").unwrap(), nmcli);
    fs::write(
        &nmcli,
        r#"#!/usr/bin/python3 -I
import json, sys
from pathlib import Path
home=Path.home()
uid='12345678-abcd-1234-5678-abcdef012345'
args=sys.argv[5:]
if args[-2:]==['connection','show']:
    print(uid+':ethernet:::Office')
elif args[-4:]==['connection','show','uuid',uid]:
    options=args[args.index('-f')+1].split(',')
    family=options[0].split('.')[0]
    path=home/family
    profile=json.loads(path.read_text()) if path.exists() else {}
    if (home/'stale').exists():
        profile[family+'.dns']='2001:db8::50' if family=='ipv6' else '192.0.2.50'
    for name in options:
        default={'method':'auto','ignore-auto-dns':'no'}.get(name.split('.')[1],'--')
        print(name+':'+profile.get(name,default))
elif args[:4]==['connection','modify','uuid',uid]:
    if (home/'reject').exists():
        sys.exit('Permission denied')
    changes=dict(zip(args[4::2],args[5::2],strict=True))
    family=args[4].split('.')[0]
    assert all(k.startswith(family+'.') for k in changes)
    path=home/family
    profile=json.loads(path.read_text()) if path.exists() else {}
    profile.update(changes)
    path.write_text(json.dumps(profile))
    with (home/'writes').open('a') as output:
        print(json.dumps(changes),file=output)
else:
    sys.exit(2)
"#,
    )
    .unwrap();

    let press = |id: &str| find::<gtk::Button>(win, id).emit_clicked();
    let message = || find::<gtk::Label>(win, "settings-message").text();
    let ready = || child(win.upcast_ref(), "ip-save").is_some_and(|w| w.is_sensitive());
    let entry = |id: &str| find::<gtk::Entry>(win, id);
    ui.go("Network");
    press("open-ip");
    wait_until(ready);
    find::<gtk::DropDown>(win, "ip-method").set_selected(1);
    entry("ip-addresses").set_text("192.0.2.17/33");
    press("ip-save");
    assert!(message().contains("prefix"));
    entry("ip-addresses").set_text("192.0.2.17/24");
    entry("ip-gateway").set_text("192.0.2.1");
    entry("ip-dns").set_text("2001:db8::1");
    press("ip-save");
    assert!(message().contains("version"));
    entry("ip-dns").set_text("192.0.2.7, 192.0.2.8");
    find::<gtk::CheckButton>(win, "ip-ignore-dns").set_active(true);
    ui.go("System");
    ui.go("IP & DNS");
    wait_until(ready);
    assert_eq!(entry("ip-dns").text(), "192.0.2.7, 192.0.2.8");
    assert!(find::<gtk::CheckButton>(win, "ip-ignore-dns").is_active());
    fs::write(home.join("reject"), "").unwrap();
    press("ip-save");
    wait_until(|| ready() && message().contains("permission"));
    fs::remove_file(home.join("reject")).unwrap();
    fs::write(home.join("stale"), "").unwrap();
    press("ip-save");
    wait_until(|| ready() && message().contains("changed elsewhere"));
    fs::remove_file(home.join("stale")).unwrap();
    assert!(!home.join("writes").exists());
    press("ip-save");
    wait_until(|| ready() && message().contains("Profile saved"));
    assert_eq!(entry("ip-dns").text(), "192.0.2.7,192.0.2.8");
    assert!(!home.join("ipv6").exists());
    find::<gtk::DropDown>(win, "ip-profile").set_selected(1);
    wait_until(ready);
    assert!(entry("ip-addresses").text().is_empty());
    entry("ip-dns").set_text("2001:db8::5");
    press("ip-save");
    wait_until(|| ready() && message().contains("Profile saved"));
    let log = fs::read_to_string(home.join("writes")).unwrap();
    let changes = log
        .lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        changes,
        vec![
            json!({"ipv4.method":"manual","ipv4.addresses":"192.0.2.17/24","ipv4.gateway":"192.0.2.1","ipv4.dns":"192.0.2.7,192.0.2.8","ipv4.ignore-auto-dns":"yes"}),
            json!({"ipv6.dns":"2001:db8::5"})
        ]
    );
    assert!(ui.profile_drafts.borrow().is_empty());
    press("ip-refresh");
    wait_until(ready);
    assert_eq!(entry("ip-gateway").text(), "192.0.2.1");
    assert_eq!(find::<gtk::DropDown>(win, "ip-method").selected(), 1);
    ui.go("System");
}
