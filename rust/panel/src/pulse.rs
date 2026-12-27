//! Subscribe to the default PulseAudio output using the panel's existing main context.
//! No subprocess, timer or new thread is needed while the server is connected.
use crate::{
    WeakApp,
    config::Item,
    model::{Glyph, Reading, Tone},
};
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::null_mut,
};

type Handle = *mut c_void;
type Success = Option<unsafe extern "C" fn(Handle, c_int, Handle)>;
const READY: c_int = 4;
const NO_AUTOSPAWN: u32 = 1;
const NORMAL: u32 = 1 << 16;
const SERVER: u32 = 7;
const SINK: u32 = 0;

// Public ABI prefix of pa_sink_info, through the mute field.
#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}
#[repr(C)]
struct ChannelMap {
    channels: u8,
    map: [c_int; 32],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Volume {
    channels: u8,
    values: [u32; 32],
}
#[repr(C)]
struct Sink {
    name: *const c_char,
    index: u32,
    description: *const c_char,
    sample: SampleSpec,
    channels: ChannelMap,
    owner: u32,
    volume: Volume,
    mute: c_int,
}

#[link(name = "pulse-mainloop-glib")]
unsafe extern "C" {
    fn pa_glib_mainloop_new(context: Handle) -> Handle;
    fn pa_glib_mainloop_get_api(loop_: Handle) -> Handle;
    fn pa_glib_mainloop_free(loop_: Handle);
}
#[link(name = "pulse")]
unsafe extern "C" {
    fn pa_context_new(api: Handle, name: *const c_char) -> Handle;
    fn pa_context_connect(ctx: Handle, server: *const c_char, flags: u32, api: Handle) -> c_int;
    fn pa_context_disconnect(ctx: Handle);
    fn pa_context_unref(ctx: Handle);
    fn pa_context_get_state(ctx: Handle) -> c_int;
    fn pa_context_set_state_callback(
        ctx: Handle,
        callback: Option<unsafe extern "C" fn(Handle, Handle)>,
        data: Handle,
    );
    fn pa_context_set_subscribe_callback(
        ctx: Handle,
        callback: Option<unsafe extern "C" fn(Handle, u32, u32, Handle)>,
        data: Handle,
    );
    fn pa_context_subscribe(ctx: Handle, mask: u32, callback: Success, data: Handle) -> Handle;
    fn pa_context_get_sink_info_by_name(
        ctx: Handle,
        name: *const c_char,
        callback: unsafe extern "C" fn(Handle, *const Sink, c_int, Handle),
        data: Handle,
    ) -> Handle;
    fn pa_operation_unref(op: Handle);
    fn pa_cvolume_max(volume: *const Volume) -> u32;
    fn pa_cvolume_scale(volume: *mut Volume, max: u32) -> *mut Volume;
    fn pa_context_set_sink_volume_by_name(
        ctx: Handle,
        name: *const c_char,
        volume: *const Volume,
        callback: Success,
        data: Handle,
    ) -> Handle;
    fn pa_context_set_sink_mute_by_name(
        ctx: Handle,
        name: *const c_char,
        mute: c_int,
        callback: Success,
        data: Handle,
    ) -> Handle;
}

pub struct Pulse {
    mainloop: Handle,
    ctx: Handle,
    listener: Box<Listener>,
}
struct Listener {
    weak: WeakApp,
    volume: Volume,
    mute: bool,
    failed: bool,
}

impl Pulse {
    pub fn new(weak: WeakApp) -> Option<Self> {
        // SAFETY: Pulse dispatches on the same GLib context as the owner. Only
        // the stable Box pointer crosses FFI. Drop disconnects before freeing it.
        unsafe {
            let mainloop = pa_glib_mainloop_new(null_mut());
            if mainloop.is_null() {
                return None;
            }
            let ctx = pa_context_new(
                pa_glib_mainloop_get_api(mainloop),
                c"PickleDE Panel".as_ptr(),
            );
            if ctx.is_null() {
                pa_glib_mainloop_free(mainloop);
                return None;
            }
            let mut listener = Box::new(Listener {
                weak,
                volume: Volume::default(),
                mute: false,
                failed: false,
            });
            pa_context_set_state_callback(
                ctx,
                Some(state),
                (&mut *listener as *mut Listener).cast(),
            );
            if pa_context_connect(ctx, std::ptr::null(), NO_AUTOSPAWN, null_mut()) < 0 {
                listener.failed = true;
            }
            Some(Self {
                mainloop,
                ctx,
                listener,
            })
        }
    }

    pub fn disconnected(&self) -> bool {
        self.listener.failed
    }

    pub fn refresh(&mut self) {
        // SAFETY: The callback data is valid until this context disconnects.
        unsafe {
            if pa_context_get_state(self.ctx) == READY {
                request(self.ctx, (&mut *self.listener as *mut Listener).cast());
            }
        }
    }

    pub fn adjust(&mut self, step: i32) {
        // SAFETY: The context and volume belong to this live instance. Pulse copies request data.
        unsafe {
            if pa_context_get_state(self.ctx) != READY || self.listener.volume.channels == 0 {
                return;
            }
            if step == 0 {
                self.listener.mute = !self.listener.mute;
                release(pa_context_set_sink_mute_by_name(
                    self.ctx,
                    c"@DEFAULT_SINK@".as_ptr(),
                    self.listener.mute.into(),
                    None,
                    null_mut(),
                ));
            } else {
                let volume = &mut self.listener.volume;
                let old = pa_cvolume_max(volume) as i64;
                let change = (i64::from(step.abs()) * i64::from(NORMAL) + 50) / 100
                    * i64::from(step.signum());
                let next = (old + change).clamp(
                    0,
                    if step > 0 {
                        i64::from(NORMAL).max(old)
                    } else {
                        old
                    },
                );
                if !pa_cvolume_scale(volume, next as u32).is_null() {
                    release(pa_context_set_sink_volume_by_name(
                        self.ctx,
                        c"@DEFAULT_SINK@".as_ptr(),
                        volume,
                        None,
                        null_mut(),
                    ));
                }
            }
        }
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        // SAFETY: No callbacks are dispatched after the context has been disconnected.
        unsafe {
            pa_context_set_state_callback(self.ctx, None, null_mut());
            pa_context_set_subscribe_callback(self.ctx, None, null_mut());
            pa_context_disconnect(self.ctx);
            pa_context_unref(self.ctx);
            pa_glib_mainloop_free(self.mainloop);
        }
    }
}

unsafe fn release(operation: Handle) {
    if !operation.is_null() {
        unsafe { pa_operation_unref(operation) };
    }
}

unsafe fn request(ctx: Handle, user: Handle) {
    unsafe {
        release(pa_context_get_sink_info_by_name(
            ctx,
            c"@DEFAULT_SINK@".as_ptr(),
            received,
            user,
        ));
    }
}

unsafe extern "C" fn state(ctx: Handle, user: Handle) {
    unsafe {
        match pa_context_get_state(ctx) {
            READY => {
                pa_context_set_subscribe_callback(ctx, Some(changed), user);
                release(pa_context_subscribe(
                    ctx,
                    (1 << SINK) | (1 << SERVER),
                    None,
                    null_mut(),
                ));
                request(ctx, user);
            }
            5 | 6 => {
                (*user.cast::<Listener>()).failed = true;
            }
            _ => {}
        }
    }
}

unsafe extern "C" fn changed(ctx: Handle, event: u32, _index: u32, user: Handle) {
    if event & 0x0f == SERVER || event & 0x30 == 0x20 {
        // A new default sink may have different channels or volume.
        unsafe {
            (*user.cast::<Listener>()).volume = Volume::default();
        }
    }
    unsafe {
        request(ctx, user);
    }
}

unsafe extern "C" fn received(_ctx: Handle, sink: *const Sink, end: c_int, user: Handle) {
    if end < 0 {
        // SAFETY: Pulse supplies the same callback data while the listener is alive.
        let listener = unsafe { &mut *user.cast::<Listener>() };
        listener.volume = Volume::default();
        if let Some(rc) = listener.weak.upgrade()
            && let Ok(mut app) = rc.try_borrow_mut()
        {
            let reading = Reading::new("—", "Audio unavailable", Glyph::Mute).tone(Tone::Muted);
            if app.model.set(Item::Audio, reading.clone()) | app.model.set(Item::Volume, reading) {
                app.redraw();
            }
        }
        return;
    }
    if end != 0 || sink.is_null() {
        return;
    }
    // SAFETY: These borrowed fields are valid during this callback only.
    let (sink, listener) = unsafe { (&*sink, &mut *user.cast::<Listener>()) };
    if sink.volume.channels == 0 || sink.volume.channels > 32 {
        return;
    }
    listener.volume = sink.volume;
    listener.mute = sink.mute != 0;
    let Some(app) = listener.weak.upgrade() else {
        return;
    };
    let Ok(mut app) = app.try_borrow_mut() else {
        return;
    };
    let desc = if sink.description.is_null() {
        "Audio".into()
    } else {
        unsafe { CStr::from_ptr(sink.description) }.to_string_lossy()
    };
    let pct =
        (unsafe { pa_cvolume_max(&sink.volume) } as f64 * 100. / NORMAL as f64).round() as u32;
    let label = if listener.mute {
        "Muted".into()
    } else {
        format!("{pct}%")
    };
    let tip = format!(
        "{desc}\nVolume   {pct}%{}\nScroll to adjust by {}% · Right-click to mute",
        if listener.mute { " · Muted" } else { "" },
        app.model.cfg.step
    );
    let glyph = if listener.mute {
        Glyph::Mute
    } else {
        Glyph::Speaker
    };
    let tone = if listener.mute {
        Tone::Muted
    } else {
        Tone::Normal
    };
    let value = Reading::new(label, tip, glyph).tone(tone);
    if app.model.set(Item::Audio, value.clone()) | app.model.set(Item::Volume, value) {
        app.redraw();
    } else {
        app.refresh_hover();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{App, config::Config, display::Screen};
    use std::{
        env,
        process::Command,
        time::{Duration, Instant},
    };

    #[test]
    #[ignore = "requires two named null sinks in a private temporary PulseAudio server"]
    fn virtual_audio() {
        let home = env::var("HOME").unwrap();
        assert!(
            home.starts_with("/tmp/") && env::var("WAYLAND_DISPLAY").as_deref() == Ok("picklede-0")
        );
        for key in ["XDG_RUNTIME_DIR", "PICKLEDE_PREVIEW_DIR"] {
            assert_eq!(env::var(key).unwrap(), home);
        }
        let socket = format!("unix:{home}/audio.sock");
        assert_eq!(env::var("PULSE_SERVER").unwrap(), socket);
        let pactl = |args: &[&str]| {
            let result = Command::new("pactl")
                .arg("--server")
                .arg(&socket)
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap()
        };
        let sinks = pactl(&["list", "short", "sinks"]);
        assert_eq!(sinks.lines().count(), 2);
        assert!(
            sinks
                .lines()
                .all(|line| line.contains("module-null-sink.c") && line.contains("panel_test_"))
        );
        pactl(&["set-sink-volume", "panel_test_hdmi", "39%"]);
        pactl(&["set-sink-volume", "panel_test_lineout", "18%"]);
        pactl(&["set-default-sink", "panel_test_hdmi"]);
        let cfg = Config::parse(&serde_json::Value::Null);
        let (screen, _queue) = Screen::open(&cfg).unwrap();
        let app = App::new(cfg, screen, glib::MainLoop::new(None, false), None);
        app.borrow_mut().pulse = Pulse::new(std::rc::Rc::downgrade(&app));
        let wait = |expected: &str| {
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                let context = glib::MainContext::default();
                while context.pending() {
                    context.iteration(false);
                }
                let label = app
                    .borrow()
                    .model
                    .readings
                    .get(&Item::Audio)
                    .map(|r| r.label.clone());
                if label.as_deref() == Some(expected) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "wanted {expected}, received {label:?}"
                );
                std::thread::sleep(Duration::from_millis(12));
            }
        };
        let adjust = |step| app.borrow_mut().pulse.as_mut().unwrap().adjust(step);
        wait("39%");
        adjust(5);
        wait("44%");
        adjust(-2);
        wait("42%");
        adjust(0);
        wait("Muted");
        adjust(0);
        wait("42%");
        pactl(&["set-default-sink", "panel_test_lineout"]);
        wait("18%");
        adjust(1);
        wait("19%");
        pactl(&["set-default-sink", "panel_test_hdmi"]);
        wait("42%");
    }
}
