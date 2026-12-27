use crate::ipc::Endpoint;
use anyhow::{Context, Result, bail, ensure};
use gio::{DBusCallFlags, DBusConnection, DBusNodeInfo};
use glib::{Variant, prelude::*};
use serde::Deserialize;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    rc::Rc,
};

const SERVICE: &str = "org.gnome.Mutter.DisplayConfig";
const OBJECT: &str = "/org/gnome/Mutter/DisplayConfig";
const XML: &str = r#"<node>
<interface name="org.gnome.Mutter.DisplayConfig">
  <method name="GetCurrentState">
    <arg direction="out" type="u"/>
    <arg direction="out" type="a((ssss)a(siiddada{sv})a{sv})"/>
    <arg direction="out" type="a(iiduba(ssss)a{sv})"/>
    <arg direction="out" type="a{sv}"/>
  </method>
  <method name="ApplyMonitorsConfig">
    <arg type="u"/><arg type="u"/><arg type="a(iiduba(ssa{sv}))"/><arg type="a{sv}"/>
  </method>
  <signal name="MonitorsChanged"/>
  <property name="ApplyMonitorsConfigAllowed" type="b" access="read"/>
  <property name="NightLightSupported" type="b" access="read"/>
</interface>
</node>"#;
type Properties = BTreeMap<String, Variant>;
type Logical = (i32, i32, f64, u32, bool, Vec<(String, String, Properties)>);

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Head {
    x: i32,
    y: i32,
    #[serde(default = "width")]
    width: i32,
    #[serde(default = "height")]
    height: i32,
}
fn width() -> i32 {
    1280
}
fn height() -> i32 {
    720
}

fn geometry(outputs: &Value) -> Result<Vec<Head>> {
    let heads: Vec<Head> = serde_json::from_value(outputs.clone())?;
    ensure!(
        (1..=4).contains(&heads.len())
            && heads
                .iter()
                .all(|h| (1..=65535).contains(&h.width) && (1..=65535).contains(&h.height)),
        "Invalid outputs"
    );
    Ok(heads)
}

fn describe(heads: &[Head], serial: u32) -> Variant {
    let mut monitors = Vec::new();
    let mut logical = Vec::new();
    for (i, h) in heads.iter().enumerate() {
        let id = i + 1;
        let spec = (
            format!("HEADLESS-{id}"),
            "PickleDE",
            "Virtual",
            id.to_string(),
        );
        let mode = (
            format!("{}x{}@60", h.width, h.height),
            h.width,
            h.height,
            60.0,
            1.0,
            vec![1.0],
            Properties::from([
                ("is-current".into(), true.to_variant()),
                ("is-preferred".into(), true.to_variant()),
            ]),
        );
        monitors.push((
            spec.clone(),
            vec![mode],
            Properties::from([(
                "display-name".into(),
                format!("Virtual output {id}").to_variant(),
            )]),
        ));
        logical.push((h.x, h.y, 1.0, 0_u32, i == 0, vec![spec], Properties::new()));
    }
    (
        serial,
        monitors,
        logical,
        Properties::from([
            ("layout-mode".into(), 1_u32.to_variant()),
            ("supports-mirroring".into(), false.to_variant()),
        ]),
    )
        .to_variant()
}

fn arrangement(logical: &[Logical], width: i32, height: i32) -> Result<&'static str> {
    ensure!(
        (1..=4).contains(&logical.len()),
        "Expected one to four outputs"
    );
    let mode = format!("{width}x{height}@60");
    let mut positions = BTreeMap::new();
    for (x, y, scale, rotation, primary, monitors) in logical {
        ensure!(
            monitors.len() == 1 && *scale == 1. && *rotation == 0,
            "Mirroring, scaling and rotation are unavailable"
        );
        let (name, requested, options) = &monitors[0];
        ensure!(
            *requested == mode && options.is_empty(),
            "Unsupported mode or properties"
        );
        positions.insert(name.as_str(), (*x, *y, *primary));
    }
    for (direction, dx, dy) in [("horizontal", width, 0), ("vertical", 0, height)] {
        if (0..logical.len() as i32).all(|i| {
            positions.get(format!("HEADLESS-{}", i + 1).as_str()) == Some(&(i * dx, i * dy, i == 0))
        }) {
            return Ok(direction);
        }
    }
    bail!("Outputs require a contiguous row or column in connector order");
}

fn output_file() -> PathBuf {
    glib::user_config_dir().join("picklede/outputs.json")
}

pub async fn restore(ctl: &Endpoint) -> Result<()> {
    let path = output_file();
    if !path.is_file() {
        return Ok(());
    }
    let (count, direction): (u8, String) = serde_json::from_slice(&crate::read_config(&path)?)?;
    ensure!(
        (1..=4).contains(&count) && matches!(direction.as_str(), "horizontal" | "vertical"),
        "Invalid saved output layout"
    );
    ctl.send(&format!("outputs {count} {direction}")).await?;
    Ok(())
}

pub struct Displays {
    bus: DBusConnection,
    ctl: Rc<Endpoint>,
    heads: RefCell<Vec<Head>>,
    serial: Cell<u32>,
    requests: futures_util::lock::Mutex<()>,
    pending: Cell<bool>,
}

impl Displays {
    pub async fn start(ctl: Rc<Endpoint>, bus: DBusConnection) -> Result<Rc<Self>> {
        let node = DBusNodeInfo::for_xml(XML)?;
        let api = node
            .lookup_interface(SERVICE)
            .context("Missing DisplayConfig interface")?;
        let display = Rc::new(Self {
            bus,
            ctl,
            heads: RefCell::default(),
            serial: Cell::new(0),
            requests: futures_util::lock::Mutex::new(()),
            pending: Cell::new(false),
        });
        let weak = Rc::downgrade(&display);
        display
            .bus
            .register_object(OBJECT, &api)
            .property(|_, _, _, _, property| {
                (property == "ApplyMonitorsConfigAllowed").to_variant()
            })
            .method_call(move |_, _, _, _, method, args, invocation| {
                let Some(display) = weak.upgrade() else {
                    invocation
                        .return_dbus_error("org.freedesktop.DBus.Error.Failed", "Session ended");
                    return;
                };
                let read = method == "GetCurrentState";
                glib::spawn_future_local(async move {
                    let _guard = display.requests.lock().await;
                    match display.request(read, args).await {
                        Ok(state) => invocation.return_value(state.as_ref()),
                        Err(error) => {
                            let message = error.to_string();
                            let code = if message.eq_ignore_ascii_case("session locked") {
                                "org.freedesktop.DBus.Error.AccessDenied"
                            } else {
                                "org.freedesktop.DBus.Error.Failed"
                            };
                            invocation.return_dbus_error(code, &message);
                        }
                    }
                });
            })
            .build()?;
        let reply = display
            .bus
            .call_future(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "RequestName",
                Some(&(SERVICE, 4_u32).to_variant()),
                None,
                DBusCallFlags::NONE,
                2000,
            )
            .await;
        if !matches!(reply, Ok(ref value) if matches!(value.get::<(u32,)>(),Some((1 | 4,)))) {
            // A late ownership reply must not reserve the name after startup fails.
            let _ = display.bus.close_future().await;
            bail!("DisplayConfig is unavailable");
        }
        Ok(display)
    }

    // Watch events may predate the latest D-Bus request. Recheck with the compositor.
    pub fn notify(self: &Rc<Self>, snapshot: &Value) {
        let Some(outputs) = snapshot.get("outputs") else {
            return;
        };
        if geometry(outputs).is_ok_and(|heads| *self.heads.borrow() == heads)
            || self.pending.replace(true)
        {
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let _guard = this.requests.lock().await;
            this.pending.set(false);
            if let Err(error) = this.update().await
                && !error.to_string().eq_ignore_ascii_case("session locked")
            {
                eprintln!("picklede-settings: outputs: {error}");
            }
        });
    }

    async fn update(&self) -> Result<()> {
        let state = self.ctl.query().await?;
        ensure!(state["locked"] != true, "Session locked");
        let heads = geometry(&state["outputs"])?;
        if *self.heads.borrow() != heads {
            self.heads.replace(heads);
            self.serial.set(self.serial.get().wrapping_add(1));
            self.bus
                .emit_signal(None, OBJECT, SERVICE, "MonitorsChanged", None)?;
        }
        Ok(())
    }

    async fn request(&self, read: bool, args: Variant) -> Result<Option<Variant>> {
        self.update().await?;
        if read {
            return Ok(Some(describe(&self.heads.borrow(), self.serial.get())));
        }
        let (serial, method, logical, properties) = args
            .get::<(u32, u32, Vec<Logical>, Properties)>()
            .context("Invalid output configuration")?;
        ensure!(
            serial == self.serial.get()
                && method <= 2
                && properties
                    .get("layout-mode")
                    .is_none_or(|mode| mode.get::<u32>() == Some(1)),
            "Unsupported or stale monitor configuration"
        );
        let first = self.heads.borrow()[0].clone();
        let direction = arrangement(&logical, first.width, first.height)?;
        if method == 0 {
            return Ok(None);
        }
        let count = logical.len();
        let path = output_file();
        let pending = if method == 2 {
            let dir = path.parent().context("Invalid outputs directory")?;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut temp, &(count, direction))?;
            temp.flush()?;
            Some(temp)
        } else {
            None
        };
        self.ctl
            .send(&format!("outputs {count} {direction}"))
            .await?;
        if let Some(temp) = pending {
            temp.persist(path)?;
        }
        self.update().await?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_has_exact_display_config_signature() {
        let heads =
            geometry(&serde_json::json!([{"x":0,"y":0,"width":1920,"height":1080}])).unwrap();
        let result = describe(&heads, 2);
        assert_eq!(
            result.type_().as_str(),
            "(ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv})"
        );
        assert!(result.to_string().contains("1920x1080@60"));
        DBusNodeInfo::for_xml(XML).unwrap();
    }
    #[test]
    fn outputs_validate_before_change() {
        let head = |id: i32, x, y| {
            (
                x,
                y,
                1.,
                0,
                id == 1,
                vec![(
                    format!("HEADLESS-{id}"),
                    "1280x720@60".into(),
                    Properties::new(),
                )],
            )
        };
        let primary = head(1, 0, 0);
        assert_eq!(
            arrangement(&[head(2, 0, 720), primary.clone()], 1280, 720).unwrap(),
            "vertical"
        );
        assert_eq!(
            arrangement(&[primary.clone(), head(2, 1280, 0)], 1280, 720).unwrap(),
            "horizontal"
        );
        assert!(arrangement(&[primary.clone(), head(2, 1279, 0)], 1280, 720).is_err());
        assert!(arrangement(&[primary.clone(), primary], 1280, 720).is_err());
        assert!(arrangement(&[], 1280, 720).is_err());
    }
}
