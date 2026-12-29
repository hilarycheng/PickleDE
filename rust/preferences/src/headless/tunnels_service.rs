use super::*;
use std::fs;

pub(super) fn check(ui: &ui::Model, win: &gtk::ApplicationWindow) {
    let home = glib::home_dir();
    let nmcli = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap()).join("bin/nmcli");
    assert_eq!(glib::find_program_in_path("nmcli").unwrap(), nmcli);
    fs::write(&nmcli,r#"#!/usr/bin/python3 -I
from pathlib import Path
import sys
home=Path.home()
args=sys.argv[5:]
vpn='12345678-abcd-1234-5678-abcdef012345'
if args[-2:]==['device','status']:
    print("eth0:ethernet:connected")
    if (home/'modem').exists(): print("wwan0:gsm:disconnected")
elif args[-2:]==['general','permissions']:
    print("org.freedesktop.NetworkManager.network-control:yes")
elif args[-2:]==['connection','show']:
    print('12345678-abcd-1234-5678-abcdef012346:ethernet:::Office')
    if (home/'vpn').exists():
        status='/org/freedesktop/NetworkManager/ActiveConnection/7:tun0' if (home/'tunnel').exists() else ':'
        print(vpn+':vpn:'+status+':Fixture')
    if (home/'mobile').exists(): print((home/'mobile').read_text()+':gsm:::Mobile')
elif args[:5]==['connection','import','type','openvpn','file']:
    assert args[5]==str(home/'test.ovpn')
    if not (home/'allow-import').exists(): sys.exit('fixture-private-data')
    (home/'vpn').touch()
elif args[:4]==['connection','add','type','gsm']:
    assert args[4:-1]==['ifname','*','autoconnect','no','gsm.apn','data.example','gsm.home-only','yes','connection.metered','yes','connection.uuid']
    (home/'mobile').write_text(args[-1])
elif args==['connection','up','uuid',vpn]:
    (home/'tunnel').touch()
elif args==['connection','down','apath','/org/freedesktop/NetworkManager/ActiveConnection/7']:
    (home/'tunnel').unlink()
else: sys.exit(2)
"#).unwrap();
    let press = |id: &str| find::<gtk::Button>(win, id).emit_clicked();
    let message = || find::<gtk::Label>(win, "settings-message").text();
    let ready = || child(win.upcast_ref(), "tunnels-refresh").is_some_and(|w| w.is_sensitive());
    let visible = |name| child(win.upcast_ref(), name).is_some_and(|w| w.is_sensitive());
    let status = || find::<gtk::Label>(win, "mobile-status").text();
    ui.go("Network");
    press("open-tunnels");
    wait_until(|| ready() && status().contains("No mobile"));
    assert!(!visible("tunnels-connect"));
    press("mobile-save");
    wait_until(|| ready() && message().contains("access point"));
    let path = home.join("test.ovpn");
    fs::write(&path, "fixture").unwrap();
    find::<gtk::Entry>(win, "vpn-value").set_text(path.to_str().unwrap());
    press("vpn-save");
    wait_until(|| ready() && message().contains("import failed"));
    assert!(!message().contains("fixture-private-data"));
    fs::write(home.join("allow-import"), "").unwrap();
    press("vpn-save");
    wait_until(|| visible("tunnels-connect") && message().contains("New profile"));
    assert!(!home.join("tunnel").exists());
    press("tunnels-connect");
    wait_until(|| visible("tunnels-disconnect"));
    assert!(home.join("tunnel").exists());
    press("tunnels-disconnect");
    wait_until(|| visible("tunnels-connect"));
    assert!(!home.join("tunnel").exists());
    fs::write(home.join("modem"), "").unwrap();
    find::<gtk::Entry>(win, "mobile-value").set_text("data.example");
    press("mobile-save");
    wait_until(|| {
        ready() && status().contains("Mobile device detected") && message().contains("New profile")
    });
    assert!(glib::uuid_string_is_valid(
        &fs::read_to_string(home.join("mobile")).unwrap()
    ));
    assert!(!home.join("tunnel").exists());
    ui.go("System");
}
