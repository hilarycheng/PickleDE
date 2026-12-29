use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
#[ignore = "Requires private audio card fixtures"]
fn audio_profiles() {
    let (_app, _bus, ui, win) = providers::session("Sound");
    let home = glib::home_dir();
    let tool = home.join("bin/pactl");
    assert!(!tool.exists());
    fs::write(
        &tool,
        r#"#!/usr/bin/python3 -I
from pathlib import Path
import json,sys
home=Path.home()
assert sys.argv[1:3]==['--server','unix:'+str(home)+'/no-audio']
args=sys.argv[3:]
active=home/'card'
if args==['--format=json','list','cards']:
    print(json.dumps([{'name':'fixture','index':12,'active_profile':active.read_text(),'profiles':{
        'analog':{'description':'Speakers','available':True},
        'digital':{'description':'Headset','available':'yes'},
        'off':{'description':'Missing','available':'no'}}}] if active.exists() else []))
elif args==['set-card-profile','12','digital']:
    if (home/'profile-denied').exists():sys.exit(1)
    active.write_text('digital')
else:sys.exit(2)
"#,
    )
    .unwrap();
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
    let press = |name: &str| find::<gtk::Button>(&win, name).emit_clicked();
    let visible = |name: &str| child(win.upcast_ref(), name).is_some_and(|w| w.is_sensitive());
    let message = || find::<gtk::Label>(&win, "settings-message").text();
    let choice = || find::<gtk::DropDown>(&win, "profile-choice-12");
    let ready = || visible("profile-save-12");
    press("open-profiles");
    wait_until(|| visible("profiles-empty"));
    fs::write(home.join("card"), "analog").unwrap();
    press("profiles-refresh");
    wait_until(ready);
    assert_eq!(choice().model().unwrap().n_items(), 2);
    choice().set_selected(1);
    fs::write(home.join("card"), "digital").unwrap();
    press("profile-save-12");
    wait_until(|| ready() && message().contains("changed"));
    fs::write(home.join("card"), "analog").unwrap();
    fs::write(home.join("profile-denied"), "").unwrap();
    press("profiles-refresh");
    wait_until(ready);
    choice().set_selected(1);
    press("profile-save-12");
    wait_until(|| ready() && message().contains("audio request"));
    assert_eq!(choice().selected(), 0);
    fs::remove_file(home.join("profile-denied")).unwrap();
    choice().set_selected(1);
    press("profile-save-12");
    wait_until(|| ready() && message().contains("activated"));
    assert_eq!(choice().selected(), 1);
    assert_eq!(fs::read_to_string(home.join("card")).unwrap(), "digital");
    ui.go("Desktop");
    win.close();
    pump();
    fs::remove_file(&tool).unwrap();
}
