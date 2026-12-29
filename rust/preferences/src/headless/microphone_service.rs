use super::*;
use std::process::Command;

#[test]
#[ignore = "Requires a private PulseAudio server with only silent virtual inputs"]
fn microphones() {
    let server = env::var("PULSE_SERVER").unwrap();
    let root = glib::home_dir();
    assert_eq!(server, format!("unix:{}/pulse/native", root.display()));
    let (_app, _bus, ui, win) = providers::session("Sound");
    let pulse = |args: &[&str]| {
        let output = Command::new("pactl")
            .args(["--server", &server])
            .args(args)
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", args);
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    };
    let mic = "picklede_sound_mic";
    let second = "picklede_second";
    let sink = pulse(&["get-default-sink"]);
    let initial = pulse(&["get-sink-volume", &sink]);
    assert_eq!(pulse(&["get-default-source"]), mic);
    let module = pulse(&[
        "load-module",
        "module-null-source",
        "source_name=picklede_second",
        "channels=2",
    ]);
    pulse(&["set-source-volume", second, "40%", "20%"]);
    pulse(&["set-source-mute", second, "0"]);
    let index = |name: &str| {
        let list = pulse(&["list", "short", "sources"]);
        list.lines()
            .find(|l| l.split_whitespace().nth(1) == Some(name))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    };
    let id = index(second);
    let monitor = index(&format!("{sink}.monitor"));
    let action = |verb: &str| format!("mic-{verb}-{id}");
    let press = |name: &str| find::<gtk::Button>(&win, name).emit_clicked();
    let loaded = || child(win.upcast_ref(), &action("level")).is_some_and(|w| w.is_sensitive());
    let message = || find::<gtk::Label>(&win, "settings-message").text();
    press("open-microphones");
    wait_until(loaded);
    assert!(child(win.upcast_ref(), &format!("mic-level-{monitor}")).is_none());
    let spin = || find::<gtk::SpinButton>(&win, &action("level"));
    assert_eq!(spin().value_as_int(), 40);
    spin().set_value(60.);
    press(&action("apply"));
    wait_until(|| loaded() && message().contains("updated"));
    let levels = pulse(&["get-source-volume", second]);
    assert!(levels.contains("60%") && levels.contains("30%"), "{levels}");
    press(&action("mute"));
    wait_until(|| loaded() && message().contains("updated"));
    assert_eq!(pulse(&["get-source-mute", second]), "Mute: yes");
    press(&action("default"));
    wait_until(|| loaded() && message().contains("updated"));
    assert_eq!(pulse(&["get-default-source"]), second);
    pulse(&["set-source-mute", second, "0"]);
    press(&action("mute"));
    wait_until(|| loaded() && message().contains("changed"));
    assert_eq!(pulse(&["get-source-mute", second]), "Mute: no");
    pulse(&["unload-module", &module]);
    press("mic-refresh");
    let primary = index(mic);
    wait_until(|| child(win.upcast_ref(), &format!("mic-level-{primary}")).is_some());
    assert!(!loaded());
    assert_eq!(pulse(&["get-default-sink"]), sink);
    assert_eq!(pulse(&["get-sink-volume", &sink]), initial);
    ui.go("Desktop");
    win.close();
    pump();
}
