//! Live output controls for PulseAudio and PipeWire's PulseAudio interface.
use crate::{
    config,
    ui::{self, Model},
};
use gtk::{glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::{null, null_mut},
    rc::Rc,
};

type Ptr = *mut c_void;
type Success = unsafe extern "C" fn(Ptr, c_int, Ptr);
type SinkCallback = unsafe extern "C" fn(Ptr, *const Sink, c_int, Ptr);
const READY: c_int = 4;
const NO_AUTOSPAWN: u32 = 1;
const SINK_AND_SERVER: u32 = 1 | (1 << 7);
const NORMAL: u32 = 65_536;

// Stable public pa_sink_info prefix through mute. Pulse owns the strings.
#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}
#[repr(C)]
struct ChannelMap {
    channels: u8,
    positions: [c_int; 32],
}
#[repr(C)]
#[derive(Clone, Copy)]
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
    fn pa_glib_mainloop_new(context: Ptr) -> Ptr;
    fn pa_glib_mainloop_get_api(mainloop: Ptr) -> Ptr;
    fn pa_glib_mainloop_free(mainloop: Ptr);
}
#[link(name = "pulse")]
unsafe extern "C" {
    fn pa_context_new(api: Ptr, name: *const c_char) -> Ptr;
    fn pa_context_connect(ctx: Ptr, server: *const c_char, flags: u32, spawn: Ptr) -> c_int;
    fn pa_context_get_state(ctx: Ptr) -> c_int;
    fn pa_context_disconnect(ctx: Ptr);
    fn pa_context_unref(ctx: Ptr);
    fn pa_context_set_state_callback(
        ctx: Ptr,
        cb: Option<unsafe extern "C" fn(Ptr, Ptr)>,
        data: Ptr,
    );
    fn pa_context_set_subscribe_callback(
        ctx: Ptr,
        cb: Option<unsafe extern "C" fn(Ptr, u32, u32, Ptr)>,
        data: Ptr,
    );
    fn pa_context_subscribe(ctx: Ptr, mask: u32, cb: Option<Success>, data: Ptr) -> Ptr;
    fn pa_context_get_sink_info_by_name(
        ctx: Ptr,
        name: *const c_char,
        cb: SinkCallback,
        data: Ptr,
    ) -> Ptr;
    fn pa_context_get_sink_info_list(ctx: Ptr, cb: SinkCallback, data: Ptr) -> Ptr;
    fn pa_context_set_default_sink(ctx: Ptr, name: *const c_char, cb: Success, data: Ptr) -> Ptr;
    fn pa_context_set_sink_volume_by_index(
        ctx: Ptr,
        index: u32,
        volume: *const Volume,
        cb: Success,
        data: Ptr,
    ) -> Ptr;
    fn pa_context_set_sink_mute_by_index(
        ctx: Ptr,
        index: u32,
        mute: c_int,
        cb: Success,
        data: Ptr,
    ) -> Ptr;
    fn pa_cvolume_scale(volume: *mut Volume, max: u32) -> *mut Volume;
    fn pa_operation_unref(operation: Ptr);
}

#[derive(Clone)]
struct Output {
    index: u32,
    name: CString,
    label: String,
    volume: Volume,
    muted: bool,
}

impl Volume {
    fn percent(&self) -> u32 {
        let max = self.values[..usize::from(self.channels)]
            .iter()
            .copied()
            .max()
            .unwrap_or(0);
        ((u64::from(max) * 100 + u64::from(NORMAL / 2)) / u64::from(NORMAL)) as u32
    }

    fn scaled(mut self, percent: u32) -> Self {
        let peak = (percent.min(100) * NORMAL + 50) / 100;
        // SAFETY: The server supplied a valid channel count. Scale preserves balance.
        unsafe { pa_cvolume_scale(&mut self, peak) };
        self
    }
}

struct Mixer {
    output: gtk::DropDown,
    level: gtk::Scale,
    value: gtk::Label,
    mute: gtk::Switch,
    status: gtk::Label,
    mainloop: Cell<Ptr>,
    context: Cell<Ptr>,
    updating: Cell<bool>,
    reading: Cell<bool>,
    dirty: Cell<bool>,
    write_failed: Cell<bool>,
    writes: Cell<usize>,
    queued: Cell<Option<(u32, Volume)>>,
    default: Cell<u32>,
    outputs: RefCell<Vec<Output>>,
    incoming: RefCell<Vec<Output>>,
}

impl Mixer {
    fn data(&self) -> Ptr {
        std::ptr::from_ref(self).cast_mut().cast()
    }

    fn connect(self: &Rc<Self>) {
        self.disconnect();
        self.unavailable("Connecting to audio…");
        // SAFETY: Only the mapped GTK card owns the callback target. Its Rc address
        // stays fixed. Pulse dispatches on GTK's main thread until disconnect.
        unsafe {
            let ml = pa_glib_mainloop_new(null_mut());
            self.mainloop.set(ml);
            if !ml.is_null() {
                let ctx = pa_context_new(pa_glib_mainloop_get_api(ml), c"PickleDE Sound".as_ptr());
                self.context.set(ctx);
                if !ctx.is_null() {
                    pa_context_set_state_callback(ctx, Some(state), self.data());
                    if pa_context_connect(ctx, null(), NO_AUTOSPAWN, null_mut()) >= 0 {
                        return;
                    }
                }
            }
        }
        self.unavailable("Audio service unavailable. Refresh to retry.");
    }

    fn disconnect(&self) {
        let ctx = self.context.replace(null_mut());
        let ml = self.mainloop.replace(null_mut());
        // SAFETY: Disable persistent callbacks and cancel all pending operations
        // before releasing the callback target or the GLib main loop adapter.
        unsafe {
            if !ctx.is_null() {
                pa_context_set_state_callback(ctx, None, null_mut());
                pa_context_set_subscribe_callback(ctx, None, null_mut());
                pa_context_disconnect(ctx);
                pa_context_unref(ctx);
            }
            if !ml.is_null() {
                pa_glib_mainloop_free(ml);
            }
        }
        self.writes.set(0);
        self.queued.take();
        self.reading.set(false);
        self.dirty.set(false);
        self.write_failed.set(false);
        self.incoming.borrow_mut().clear();
    }

    fn unavailable(&self, text: &str) {
        self.updating.set(true);
        self.outputs.borrow_mut().clear();
        self.output.set_model(Some(&gtk::StringList::new(&[])));
        self.output.set_sensitive(false);
        self.set_values(None);
        self.status.set_label(text);
        self.updating.set(false);
    }

    fn observe(&self, op: Ptr) -> bool {
        if op.is_null() {
            self.unavailable("Could not read audio devices. Refresh to retry.");
            return false;
        }
        // SAFETY: Pulse retains the operation through its asynchronous callback.
        unsafe { pa_operation_unref(op) };
        true
    }

    fn refresh(&self) {
        if self.writes.get() != 0 || self.reading.replace(true) {
            self.dirty.set(true);
            return;
        }
        self.dirty.set(false);
        self.default.set(u32::MAX);
        self.incoming.borrow_mut().clear();
        // SAFETY: Only called from a ready Pulse context callback.
        self.observe(unsafe {
            pa_context_get_sink_info_by_name(
                self.context.get(),
                c"@DEFAULT_SINK@".as_ptr(),
                current,
                self.data(),
            )
        });
    }

    fn apply(&self) {
        self.reading.set(false);
        if self.dirty.get() || self.writes.get() != 0 {
            self.refresh();
            return;
        }
        let incoming = self.incoming.take();
        if incoming.is_empty() {
            self.unavailable("No audio outputs found. Connect a device to continue.");
            return;
        }
        let changed = !self
            .outputs
            .borrow()
            .iter()
            .map(|s| (&s.name, &s.label))
            .eq(incoming.iter().map(|s| (&s.name, &s.label)));
        let selected = incoming.iter().position(|s| s.index == self.default.get());
        self.updating.set(true);
        if changed {
            let names = incoming
                .iter()
                .map(|s| s.label.as_str())
                .collect::<Vec<_>>();
            self.output.set_model(Some(&gtk::StringList::new(&names)));
            self.output.set_enable_search(names.len() > 7);
        }
        self.output.set_sensitive(true);
        self.output
            .set_selected(selected.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
        self.set_values(selected.map(|i| &incoming[i]));
        self.outputs.replace(incoming);
        self.status.set_label(if self.write_failed.get() {
            "Could not change the selected output. Check the device and try again."
        } else if selected.is_some() {
            "Output changes take effect immediately."
        } else {
            "Choose an output device."
        });
        self.updating.set(false);
    }

    fn set_values(&self, output: Option<&Output>) {
        self.level.set_sensitive(output.is_some());
        self.mute.set_sensitive(output.is_some());
        self.output
            .set_tooltip_text(output.map(|s| s.label.as_str()));
        self.mute.set_active(output.is_some_and(|s| s.muted));
        let percent = output.map(|s| s.volume.percent());
        self.level.set_value(f64::from(percent.unwrap_or(0)));
        self.value
            .set_label(&percent.map_or_else(|| "—".into(), |p| format!("{p}%")));
    }

    fn selected(&self) -> Option<Output> {
        if self.updating.get() || self.context.get().is_null() {
            return None;
        }
        self.outputs
            .borrow()
            .get(self.output.selected() as usize)
            .cloned()
    }

    fn write(&self, op: Ptr) {
        if self.observe(op) {
            self.writes.set(self.writes.get() + 1);
        }
    }

    fn volume(&self, index: u32, value: Volume) {
        // Coalesce a fast slider drag. Never redirect a pending write after a device change.
        if self.writes.get() != 0 {
            self.queued.set(Some((index, value)));
            return;
        }
        // SAFETY: The connected server copies the volume before returning.
        self.write(unsafe {
            pa_context_set_sink_volume_by_index(
                self.context.get(),
                index,
                &value,
                written,
                self.data(),
            )
        });
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        self.disconnect();
    }
}

// SAFETY: These callbacks share a stable Mixer allocation for one connection.
// The GTK widgets and all interior state are confined to the default GLib context.
unsafe extern "C" fn state(ctx: Ptr, data: Ptr) {
    let mixer = unsafe { &*data.cast::<Mixer>() };
    match unsafe { pa_context_get_state(ctx) } {
        READY => unsafe {
            pa_context_set_subscribe_callback(ctx, Some(changed), data);
            mixer.observe(pa_context_subscribe(ctx, SINK_AND_SERVER, None, null_mut()));
            mixer.refresh();
        },
        5 | 6 => mixer.unavailable("Audio service unavailable. Refresh to retry."),
        _ => {}
    }
}

unsafe extern "C" fn changed(_: Ptr, _: u32, _: u32, data: Ptr) {
    unsafe { &*data.cast::<Mixer>() }.refresh();
}

unsafe extern "C" fn current(ctx: Ptr, info: *const Sink, end: c_int, data: Ptr) {
    let mixer = unsafe { &*data.cast::<Mixer>() };
    if end != 0 {
        // An output can disappear between the default lookup and enumeration.
        mixer.observe(unsafe { pa_context_get_sink_info_list(ctx, collect, data) });
    } else if let Some(info) = unsafe { info.as_ref() } {
        mixer.default.set(info.index);
    }
}

unsafe extern "C" fn collect(_: Ptr, info: *const Sink, end: c_int, data: Ptr) {
    let mixer = unsafe { &*data.cast::<Mixer>() };
    if end < 0 {
        mixer.unavailable("Could not list outputs. Refresh to retry.");
    } else if end > 0 {
        mixer.apply();
    } else if let Some(sink) = unsafe { info.as_ref() }
        && !sink.name.is_null()
        && (1..=32).contains(&sink.volume.channels)
    {
        let name = unsafe { CStr::from_ptr(sink.name) }.to_owned();
        let label = if sink.description.is_null() {
            name.to_string_lossy().into_owned()
        } else {
            unsafe { CStr::from_ptr(sink.description) }
                .to_string_lossy()
                .into_owned()
        };
        mixer.incoming.borrow_mut().push(Output {
            index: sink.index,
            name,
            label,
            volume: sink.volume,
            muted: sink.mute != 0,
        });
    }
}

unsafe extern "C" fn written(_: Ptr, success: c_int, data: Ptr) {
    let mixer = unsafe { &*data.cast::<Mixer>() };
    mixer.writes.set(mixer.writes.get().saturating_sub(1));
    mixer.write_failed.set(success == 0);
    if mixer.writes.get() == 0 {
        if let Some((index, volume)) = mixer.queued.take() {
            mixer.volume(index, volume);
        } else {
            mixer.refresh();
        }
    }
}

pub fn controls(_ui: &Model, area: &gtk::Box) {
    build(area);
}

fn build(area: &gtk::Box) -> Rc<Mixer> {
    let card = ui::vbox(10);
    card.add_css_class("card");
    let devices = ui::hbox(10);
    let output = ui::dropdown(&["Output device"], 0);
    output.set_widget_name("sound-output");
    output.set_hexpand(true);
    let caption = ui::label("Output device", "heading");
    caption.set_mnemonic_widget(Some(&output));
    devices.append(&caption);
    devices.append(&output);
    let retry = ui::icon("view-refresh-symbolic", "Refresh audio devices");
    retry.set_widget_name("sound-refresh");
    devices.append(&retry);
    card.append(&devices);
    let row = ui::hbox(10);
    let level = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0., 100., 1.);
    level.set_widget_name("sound-volume");
    level.set_hexpand(true);
    level.set_draw_value(false);
    level.set_round_digits(0);
    let label = ui::label("Volume", "heading");
    label.set_mnemonic_widget(Some(&level));
    row.append(&label);
    row.append(&level);
    let value = ui::label("—", "accent");
    value.set_width_chars(4);
    row.append(&value);
    let mute = gtk::Switch::new();
    mute.set_widget_name("sound-mute");
    mute.set_valign(gtk::Align::Center);
    let label = ui::label("Mute", "");
    label.set_mnemonic_widget(Some(&mute));
    row.append(&label);
    row.append(&mute);
    card.append(&row);
    let status = ui::label("", "muted");
    status.set_widget_name("sound-status");
    card.append(&status);

    let mixer = Rc::new(Mixer {
        output,
        level,
        value,
        mute,
        status,
        mainloop: Cell::default(),
        context: Cell::default(),
        updating: Cell::new(false),
        reading: Cell::new(false),
        dirty: Cell::new(false),
        write_failed: Cell::new(false),
        writes: Cell::new(0),
        queued: Cell::new(None),
        default: Cell::new(u32::MAX),
        outputs: RefCell::default(),
        incoming: RefCell::default(),
    });
    if config::preview() {
        mixer.unavailable("Preview only. Your audio settings stay unchanged.");
        retry.set_sensitive(false);
    } else {
        mixer.unavailable("Connecting to audio…");
        card.connect_map(glib::clone!(
            #[strong]
            mixer,
            move |_| mixer.connect()
        ));
        card.connect_unmap(glib::clone!(
            #[strong]
            mixer,
            move |_| mixer.disconnect()
        ));
        retry.connect_clicked(glib::clone!(
            #[weak]
            mixer,
            move |_| mixer.connect()
        ));
        mixer.output.connect_selected_notify(glib::clone!(
            #[weak]
            mixer,
            move |_| {
                let Some(sink) = mixer.selected() else { return };
                mixer.updating.set(true);
                mixer.set_values(Some(&sink));
                mixer.updating.set(false);
                // SAFETY: Pulse copies the selected sink name. No stream or source is moved.
                mixer.write(unsafe {
                    pa_context_set_default_sink(
                        mixer.context.get(),
                        sink.name.as_ptr(),
                        written,
                        mixer.data(),
                    )
                });
            }
        ));
        mixer.mute.connect_active_notify(glib::clone!(
            #[weak]
            mixer,
            move |toggle| {
                let Some(sink) = mixer.selected() else { return };
                // SAFETY: The sink index belongs to this context.
                mixer.write(unsafe {
                    pa_context_set_sink_mute_by_index(
                        mixer.context.get(),
                        sink.index,
                        toggle.is_active().into(),
                        written,
                        mixer.data(),
                    )
                });
            }
        ));
        mixer.level.connect_value_changed(glib::clone!(
            #[weak]
            mixer,
            move |scale| {
                let Some(sink) = mixer.selected() else { return };
                let level = scale.value().round() as u32;
                mixer.value.set_label(&format!("{level}%"));
                mixer.volume(sink.index, sink.volume.scaled(level));
            }
        ));
    }
    area.append(&card);
    mixer
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        env,
        path::PathBuf,
        process::Command,
        time::{Duration, Instant},
    };

    #[test]
    fn volume_respects_balance_and_normal_range() {
        let mut stereo = Volume {
            channels: 2,
            values: [0; 32],
        };
        stereo.values[..2].copy_from_slice(&[NORMAL / 2, NORMAL / 4]);
        assert_eq!(stereo.percent(), 50);
        assert_eq!(stereo.scaled(75).values[..2], [49_152, 24_576]);
        assert_eq!(stereo.scaled(135).percent(), 100);
        assert_eq!(stereo.scaled(0).scaled(37).percent(), 37);
    }

    #[track_caller]
    fn wait(ready: impl Fn() -> bool) {
        let context = glib::MainContext::default();
        let limit = Instant::now() + Duration::from_secs(4);
        while !ready() {
            assert!(
                Instant::now() < limit,
                "private audio state did not converge"
            );
            for _ in 0..32 {
                if !context.iteration(false) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "Requires a private PickleDE compositor and two disposable PulseAudio null sinks"]
    fn private_sound_controls() {
        let runtime = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").unwrap())
            .canonicalize()
            .unwrap();
        assert!(
            runtime.starts_with("/tmp")
                && runtime
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("sound-")
        );
        assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "picklede-0");
        assert_eq!(env::var("GDK_BACKEND").unwrap(), "wayland");
        assert!(env::var_os("DISPLAY").is_none() && !config::preview());
        let server = env::var("PULSE_SERVER").unwrap();
        assert_eq!(server, format!("unix:{}/pulse/native", runtime.display()));
        let pactl = |args: &[&str]| {
            let result = Command::new("pactl")
                .args(["--server", &server])
                .args(args)
                .env("LC_ALL", "C")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        let sinks = pactl(&["list", "short", "sinks"]);
        let hdmi = "picklede_sound_hdmi";
        let line = "picklede_sound_line";
        assert_eq!(sinks.lines().count(), 2);
        for name in [hdmi, line] {
            assert!(
                sinks
                    .lines()
                    .any(|s| s.split_whitespace().nth(1) == Some(name)
                        && s.contains("module-null-sink.c"))
            );
        }
        let input = pactl(&["get-default-source"]);
        assert_eq!(input, "picklede_sound_mic");
        let source = pactl(&["get-source-volume", &input]);
        pactl(&["set-default-sink", hdmi]);
        pactl(&["set-sink-volume", hdmi, "39%"]);
        pactl(&["set-sink-volume", line, "30%", "15%"]);
        pactl(&["set-sink-mute", line, "0"]);
        let app_volume = || {
            let streams: serde_json::Value =
                serde_json::from_str(&pactl(&["--format=json", "list", "sink-inputs"])).unwrap();
            assert_eq!(streams.as_array().unwrap().len(), 1);
            assert!(streams[0]["volume"].is_object());
            streams[0]["volume"].clone()
        };
        let app = app_volume();

        gtk::init().unwrap();
        let area = ui::vbox(8);
        let mixer = build(&area);
        let win = gtk::Window::builder().child(&area).build();
        win.present();
        wait(|| mixer.outputs.borrow().len() == 2 && mixer.value.text() == "39%");
        assert_eq!(pactl(&["get-default-sink"]), hdmi);
        let index = mixer
            .outputs
            .borrow()
            .iter()
            .position(|s| s.name.as_bytes() == line.as_bytes())
            .unwrap();
        mixer.output.set_selected(index as u32);
        wait(|| mixer.writes.get() == 0 && !mixer.reading.get() && mixer.value.text() == "30%");
        assert_eq!(pactl(&["get-default-sink"]), line);
        for percent in 31..=70 {
            mixer.level.set_value(percent as f64);
        }
        mixer.mute.set_active(true);
        wait(|| mixer.writes.get() == 0 && !mixer.reading.get() && mixer.value.text() == "70%");
        let volume = pactl(&["get-sink-volume", line]);
        assert!(volume.contains("70%") && volume.contains("35%"), "{volume}");
        assert_eq!(pactl(&["get-sink-mute", line]), "Mute: yes");
        assert!(pactl(&["get-sink-volume", hdmi]).contains("39%"));
        assert_eq!(app_volume(), app);
        assert_eq!(pactl(&["get-default-source"]), input);
        assert_eq!(pactl(&["get-source-volume", &input]), source);

        pactl(&["set-sink-mute", line, "0"]);
        pactl(&["set-sink-volume", line, "24%"]);
        wait(|| !mixer.mute.is_active() && mixer.value.text() == "24%");
        pactl(&["set-default-sink", hdmi]);
        wait(|| mixer.value.text() == "39%" && mixer.output.selected() != index as u32);
        let module = pactl(&[
            "load-module",
            "module-null-sink",
            "sink_name=picklede_sound_usb",
        ]);
        wait(|| mixer.outputs.borrow().len() == 3);
        pactl(&["unload-module", &module]);
        wait(|| mixer.outputs.borrow().len() == 2);
        win.set_visible(false);
        wait(|| mixer.context.get().is_null());
        win.present();
        wait(|| !mixer.context.get().is_null() && mixer.output.is_sensitive());
        let weak = Rc::downgrade(&mixer);
        drop(mixer);
        win.set_child(gtk::Widget::NONE);
        drop(area);
        win.close();
        drop(win);
        wait(|| weak.upgrade().is_none());
    }
}
