mod auth;
#[allow(dead_code)]
mod config;
mod input;
mod layout;
mod power;
mod radio;
mod security;
mod sessions;
mod view;
use anyhow::{Result, ensure};
use layout::{Control, Layout};
use power::Operation;
use serde_json::Value;
use std::{
    os::{
        fd::{AsFd, AsRawFd, FromRawFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_pointer, wl_registry, wl_seat,
        wl_shm, wl_shm_pool, wl_surface,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1 as shell, zwlr_layer_surface_v1 as role,
};
use xkbcommon::xkb;

#[derive(PartialEq, Debug, Clone, Copy)]
enum Menu {
    None,
    Sessions,
    Users,
    Power,
    Confirm(Operation),
}
enum Job {
    Power(Option<Operation>),
    Radio(u8),
}
enum Response {
    Power(bool, Vec<Operation>),
    Radio(Option<bool>),
}
struct App {
    size: (u32, u32),
    dirty: bool,
    ready: bool,
    buffers: usize,
    keyboard: Option<xkb::State>,
    caps: bool,
    mouse: (f64, f64),
    pressed: Option<Control>,
    root: Option<PathBuf>,
    cfg: Value,
    sessions: Vec<sessions::Session>,
    index: usize,
    focus: Control,
    menu: Menu,
    other: bool,
    username: String,
    users: Vec<String>,
    edit: input::Edit,
    secret: auth::Secret,
    attempt: Option<auth::Attempt>,
    expiry: Option<Instant>,
    bounce: Option<Instant>,
    error: &'static str,
    ops: Vec<Operation>,
    playing: bool,
    job: Option<mpsc::Receiver<Response>>,
    pending_menu: bool,
    clock: String,
    done: bool,
    closed: bool,
}
impl App {
    fn worker(&mut self, job: Job) {
        if self.job.is_some() {
            return;
        }
        self.pending_menu = matches!(job, Job::Power(None));
        let root = self.root.clone();
        let cfg = self.cfg.clone();
        let (tx, rx) = mpsc::channel();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let response = match job {
                Job::Power(op) => {
                    Response::Power(op.is_none(), power::request(root.as_deref(), op))
                }
                Job::Radio(op) => Response::Radio(radio::request(root.as_deref(), &cfg, op).ok()),
            };
            let _ = tx.send(response);
        });
    }
    fn update(&mut self) {
        if let Some(rx) = &self.job {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => (),
                result => {
                    self.job = None;
                    self.dirty = true;
                    match result {
                        Ok(Response::Power(true, ops))
                            if self.pending_menu && self.focus == Control::Power =>
                        {
                            if ops.is_empty() {
                                self.error = "Power options unavailable."
                            } else {
                                self.ops = ops;
                                self.menu = Menu::Power;
                                self.focus = Control::Row(0)
                            }
                        }
                        Ok(Response::Power(false, ops)) if ops.is_empty() => {
                            self.error = "Power action denied."
                        }
                        Ok(Response::Radio(Some(playing))) => {
                            self.playing = playing;
                            self.error = ""
                        }
                        Ok(Response::Radio(None)) => {
                            self.playing = false;
                            self.error = "Radio unavailable."
                        }
                        _ => (),
                    }
                    self.pending_menu = false;
                }
            }
        }
        if let Some(t) = self.attempt.as_mut() {
            match t.poll(&mut self.secret, |s| {
                sessions::list(self.root.as_deref()).contains(s)
            }) {
                Ok(auth::Reply::Pending) => (),
                Ok(auth::Reply::Started) => {
                    self.attempt = None;
                    self.done = true;
                }
                result => {
                    self.reset();
                    self.focus = Control::Password;
                    if result.is_ok() {
                        self.error = "Incorrect password. Try again.";
                        if self.cfg["motion"] == true {
                            self.bounce = Some(Instant::now())
                        }
                    } else {
                        self.error = "Login interrupted. Try again."
                    }
                }
            }
        }
        if self.expiry.is_some_and(|t| Instant::now() >= t) {
            self.reset()
        }
        if let Some(t) = self.bounce {
            self.dirty = true;
            if t.elapsed().as_millis() >= 380 {
                self.bounce = None
            }
        }
        let clock = view::clock(&self.cfg);
        if clock != self.clock {
            self.clock = clock;
            self.dirty = true
        }
    }
}
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(App: ignore wl_compositor::WlCompositor);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: ignore wl_shm_pool::WlShmPool);
delegate_noop!(App: ignore wl_seat::WlSeat);
delegate_noop!(App: ignore wl_surface::WlSurface);
delegate_noop!(App: ignore shell::ZwlrLayerShellV1);
macro_rules! dispatch{
    ($m:ident,$ty:ident,$a:ident,$obj:ident,$e:ident,$code:block)=>{
        impl Dispatch<$m::$ty,()> for App{
            fn event($a:&mut Self,$obj:&$m::$ty,$e:$m::Event,_:&(),_:&Connection,_:&QueueHandle<Self>)$code
        }
    }
}
dispatch!(role, ZwlrLayerSurfaceV1, a, s, e, {
    match e {
        role::Event::Configure {
            serial,
            width,
            height,
        } => {
            s.ack_configure(serial);
            a.size = (width, height);
            a.dirty = true
        }
        role::Event::Closed => a.closed = true,
        _ => (),
    }
});
dispatch!(wl_buffer, WlBuffer, a, b, _e, {
    a.buffers -= 1;
    b.destroy();
});
dispatch!(wl_callback, WlCallback, a, _s, _e, {
    a.ready = true;
});
dispatch!(wl_keyboard, WlKeyboard, a, _s, e, {
    match e {
        wl_keyboard::Event::Keymap {
            fd,
            size,
            format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
        } if (1..=16777216).contains(&size) => {
            let ctx = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
            a.keyboard = unsafe {
                xkb::Keymap::new_from_fd(
                    &ctx,
                    fd,
                    size as usize,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                )
            }
            .ok()
            .flatten()
            .map(|k| xkb::State::new(&k));
        }
        wl_keyboard::Event::Modifiers {
            mods_depressed,
            mods_latched,
            mods_locked,
            group,
            ..
        } => {
            if let Some(k) = a.keyboard.as_mut() {
                k.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                a.caps = k.mod_name_is_active(xkb::MOD_NAME_CAPS, xkb::STATE_MODS_LOCKED);
                a.dirty = true;
            }
        }
        wl_keyboard::Event::Leave { .. } => {
            a.reset();
            a.close();
        }
        wl_keyboard::Event::Key {
            key,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } => {
            if let Some(k) = &a.keyboard {
                let code = xkb::Keycode::new(key + 8);
                if ![xkb::MOD_NAME_ALT, xkb::MOD_NAME_LOGO]
                    .iter()
                    .any(|n| k.mod_name_is_active(n, xkb::STATE_MODS_EFFECTIVE))
                {
                    a.key(
                        k.key_get_one_sym(code).raw(),
                        char::from_u32(k.key_get_utf32(code)),
                        k.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE),
                        k.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE),
                    )
                }
            }
        }
        _ => (),
    }
});
dispatch!(wl_pointer, WlPointer, a, _s, e, {
    match e {
        wl_pointer::Event::Enter {
            surface_x,
            surface_y,
            ..
        }
        | wl_pointer::Event::Motion {
            surface_x,
            surface_y,
            ..
        } => a.mouse = (surface_x, surface_y),
        wl_pointer::Event::Leave { .. } => a.pressed = None,
        wl_pointer::Event::Button {
            button: 272,
            state: WEnum::Value(state),
            ..
        } => {
            let hit = Layout::new(a).hit(a, a.mouse);
            if state == wl_pointer::ButtonState::Pressed {
                a.pressed = hit;
                a.pending_menu = false;
                if hit.is_none() {
                    a.close()
                }
            } else if let Some(k) = a.pressed.take()
                && hit == Some(k)
            {
                a.activate(k)
            }
        }
        _ => (),
    }
});
fn main() -> Result<()> {
    ensure!(unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) } == 0);
    let root = security::fixture()?;
    let mut cfg: Value = serde_json::from_str(&std::env::var("PICKLEDE_LOGIN_VIEW")?)?;
    ensure!(config::valid(&cfg));
    let sessions = sessions::list(root.as_deref());
    let index = sessions
        .iter()
        .position(|s| s.id == cfg["session"])
        .unwrap_or(0);
    let mut users = Vec::new();
    if let Some(names) = cfg["visible_users"].as_array() {
        let available: Vec<String> = if let Some(dir) = &root {
            std::fs::read(dir.join("accounts.json"))
                .ok()
                .and_then(|data| serde_json::from_slice(&data).ok())
                .unwrap_or_default()
        } else {
            config::accounts()
        };
        for name in names.iter().filter_map(Value::as_str) {
            if available.iter().any(|n| n == name) && !users.iter().any(|n| n == name) {
                users.push(name.to_owned());
            }
        }
        cfg["account"] = serde_json::json!(users.first().map(String::as_str).unwrap_or(""));
    }
    let other = cfg["account"] == "";
    let mut a = App {
        size: (0, 0),
        dirty: true,
        ready: true,
        buffers: 0,
        keyboard: None,
        caps: false,
        mouse: (0., 0.),
        pressed: None,
        root,
        cfg,
        sessions,
        index,
        focus: if other {
            Control::User
        } else {
            Control::Password
        },
        menu: Menu::None,
        other,
        username: String::new(),
        users,
        edit: input::Edit::default(),
        secret: auth::Secret::new()?,
        attempt: None,
        expiry: None,
        bounce: None,
        error: "",
        ops: vec![],
        playing: false,
        job: None,
        pending_menu: false,
        clock: String::new(),
        done: false,
        closed: false,
    };
    let conn = Connection::from_socket(unsafe { UnixStream::from_raw_fd(0) })?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn)?;
    let q = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&q, 1..=4, ())?;
    let shm: wl_shm::WlShm = globals.bind(&q, 1..=1, ())?;
    let seat: wl_seat::WlSeat = globals.bind(&q, 1..=5, ())?;
    let shell: shell::ZwlrLayerShellV1 = globals.bind(&q, 1..=4, ())?;
    let _keyboard = seat.get_keyboard(&q, ());
    let _pointer = seat.get_pointer(&q, ());
    let surface = compositor.create_surface(&q, ());
    let layer = shell.get_layer_surface(
        &surface,
        None,
        shell::Layer::Overlay,
        "picklede-greeter".into(),
        &q,
        (),
    );
    layer.set_anchor(role::Anchor::all());
    layer.set_size(0, 0);
    layer.set_keyboard_interactivity(role::KeyboardInteractivity::Exclusive);
    surface.commit();
    if a.cfg["radio"] == true {
        a.worker(Job::Radio(b'?'))
    }
    loop {
        queue.dispatch_pending(&mut a)?;
        a.update();
        if a.done {
            return Ok(());
        }
        ensure!(!a.closed);
        if a.ready && a.dirty && a.size.0 > 0 {
            let (w, h) = (a.size.0 as i32, a.size.1 as i32);
            ensure!((1..=3840).contains(&w) && (1..=2160).contains(&h));
            let file = view::paint(&a)?;
            let pool = shm.create_pool(file.as_fd(), w * h * 4, &q, ());
            let buffer = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, &q, ());
            a.buffers += 1;
            pool.destroy();
            surface.attach(Some(&buffer), 0, 0);
            surface.damage(0, 0, w, h);
            surface.frame(&q, ());
            surface.commit();
            a.ready = false;
            a.dirty = false;
        }
        conn.flush()?;
        let Some(read) = queue.prepare_read() else {
            continue;
        };
        let wait = if a.bounce.is_some() || a.job.is_some() {
            16
        } else if a.clock.is_empty() && a.expiry.is_none() && a.attempt.is_none() {
            -1
        } else {
            1000
        };
        let mut fds = [
            conn.as_fd().as_raw_fd(),
            a.attempt.as_ref().map_or(-1, |x| x.socket.as_raw_fd()),
        ]
        .map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, wait) };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e.into());
            }
        }
        if fds[0].revents != 0 {
            match read.read() {
                Ok(_) => (),
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    ()
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

#[cfg(test)]
mod login_rules {
    use super::config::{defaults, valid};
    use serde_json::{Value, json};

    #[test]
    fn gr05_visible_users_round_trip_without_mode_or_default_user() {
        for users in [json!([]), json!(["fixture"]), json!(["fixture", "second"])] {
            let mut v = defaults();
            v["visible_users"] = users.clone();
            assert!(valid(&v));
            let restored: Value = serde_json::from_slice(&serde_json::to_vec(&v).unwrap()).unwrap();
            assert_eq!(restored["visible_users"], users);
            for bad in [json!("root"), json!(["*"]), json!(["../etc"]), json!([42])] {
                v["visible_users"] = bad;
                assert!(!valid(&v));
            }
        }
    }
}
