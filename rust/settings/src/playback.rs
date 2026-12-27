use crate::pulse::*;
use anyhow::Result;
use gio::prelude::*;
use glib::{SourceId, timeout_add_local_once};
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, c_int},
    path::PathBuf,
    ptr,
    rc::{Rc, Weak},
    time::Duration,
};

pub struct Playback {
    path: PathBuf,
    _monitor: gio::FileMonitor,
    pending: Cell<bool>,
    client: RefCell<Option<Rc<Client>>>,
}

impl Playback {
    pub fn watch() -> Result<Rc<Self>> {
        let path = glib::user_config_dir().join("picklede/desktop.json");
        let file = gio::File::for_path(&path);
        let monitor = file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE)?;
        let playback = Rc::new(Self {
            path,
            _monitor: monitor.clone(),
            pending: Cell::new(false),
            client: RefCell::default(),
        });
        let weak = Rc::downgrade(&playback);
        monitor.connect_changed(move |_, _, _, _| {
            let Some(playback) = weak.upgrade() else {
                return;
            };
            if !playback.pending.replace(true) {
                // Atomic saves and a rejected reload can generate several file events.
                timeout_add_local_once(Duration::from_millis(250), move || playback.apply());
            }
        });
        playback.apply();
        Ok(playback)
    }

    fn apply(&self) {
        self.pending.set(false);
        let enabled = self.path.is_file()
            && crate::read_config(&self.path)
                .and_then(|bytes| Ok(serde_json::from_slice::<serde_json::Value>(&bytes)?))
                .is_ok_and(|options| options["follow_output"] == true);
        if !enabled {
            self.client.take();
        } else if self.client.borrow().is_none() {
            self.client.replace(Client::start());
        }
    }
}

// All libpulse callbacks run synchronously on the default GLib context. The Rc has a
// stable address. Drop detaches the callbacks and disconnects before releasing that address.
struct Client {
    weak: Weak<Client>,
    mainloop: Ptr,
    context: Cell<Ptr>,
    refresh: RefCell<Option<SourceId>>,
    retry: RefCell<Option<SourceId>>,
    delay: Cell<u64>,
}

impl Client {
    fn start() -> Option<Rc<Self>> {
        let mainloop = unsafe { pa_glib_mainloop_new(ptr::null_mut()) };
        if mainloop.is_null() {
            return None;
        }
        let client = Rc::new_cyclic(|weak| Self {
            weak: weak.clone(),
            mainloop,
            context: Cell::new(ptr::null_mut()),
            refresh: RefCell::default(),
            retry: RefCell::default(),
            delay: Cell::new(1),
        });
        client.connect();
        Some(client)
    }

    fn data(&self) -> Ptr {
        ptr::from_ref(self).cast_mut().cast()
    }

    fn disconnect(&self) {
        if let Some(timer) = self.refresh.take() {
            timer.remove();
        }
        let c = self.context.replace(ptr::null_mut());
        if !c.is_null() {
            unsafe {
                pa_context_set_state_callback(c, None, ptr::null_mut());
                pa_context_set_subscribe_callback(c, None, ptr::null_mut());
                pa_context_disconnect(c);
                pa_context_unref(c);
            }
        }
    }

    fn connect(&self) {
        self.disconnect();
        unsafe {
            let context = pa_context_new(
                pa_glib_mainloop_get_api(self.mainloop),
                c"PickleDE Settings".as_ptr(),
            );
            if !context.is_null() {
                self.context.set(context);
                pa_context_set_state_callback(context, Some(state), self.data());
                if pa_context_connect(context, ptr::null(), NO_AUTOSPAWN, ptr::null_mut()) == 0 {
                    return;
                }
            }
        }
        self.reconnect();
    }

    fn reconnect(&self) {
        if self.retry.borrow().is_some() {
            return;
        }
        let delay = self.delay.get();
        self.delay.set((delay * 2).min(30));
        let weak = self.weak.clone();
        self.retry.replace(Some(timeout_add_local_once(
            Duration::from_secs(delay),
            move || {
                if let Some(client) = weak.upgrade() {
                    client.retry.take();
                    client.connect();
                }
            },
        )));
    }

    fn schedule(&self) {
        if self.refresh.borrow().is_some() {
            return;
        }
        let weak = self.weak.clone();
        self.refresh.replace(Some(timeout_add_local_once(
            Duration::from_millis(150),
            move || {
                let Some(client) = weak.upgrade() else { return };
                client.refresh.take();
                let c = client.context.get();
                unsafe {
                    if !c.is_null() && pa_context_get_state(c) == READY {
                        release(pa_context_get_sink_info_by_name(
                            c,
                            c"@DEFAULT_SINK@".as_ptr(),
                            output,
                            client.data(),
                        ));
                    }
                }
            },
        )));
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(timer) = self.retry.take() {
            timer.remove();
        }
        self.disconnect();
        unsafe {
            pa_glib_mainloop_free(self.mainloop);
        }
    }
}

unsafe fn release(op: Ptr) {
    if !op.is_null() {
        unsafe {
            pa_operation_unref(op);
        }
    }
}

unsafe extern "C" fn state(c: Ptr, data: Ptr) {
    unsafe {
        let client = &*data.cast::<Client>();
        match pa_context_get_state(c) {
            READY => {
                client.delay.set(1);
                pa_context_set_subscribe_callback(c, Some(changed), data);
                release(pa_context_subscribe(c, MASK, None, ptr::null_mut()));
                client.schedule();
            }
            FAILED | TERMINATED => client.reconnect(),
            _ => {}
        }
    }
}

unsafe extern "C" fn changed(_: Ptr, event: u32, _: u32, data: Ptr) {
    // Ignore volume changes and notifications from our own stream moves.
    let kind = event & 0x30;
    let relevant = match event & 0x0f {
        SERVER => true,
        SINK => kind != CHANGE,
        SINK_INPUT => kind == NEW,
        _ => false,
    };
    if relevant {
        unsafe {
            (&*data.cast::<Client>()).schedule();
        }
    }
}

unsafe extern "C" fn output(c: Ptr, info: *const Sink, end: c_int, data: Ptr) {
    unsafe {
        if end != 0 || info.is_null() || (&*data.cast::<Client>()).refresh.borrow().is_some() {
            return;
        }
        let sink = &*info;
        if !sink.name.is_null() && CStr::from_ptr(sink.name) != c"auto_null" {
            // libpulse delivers the sink index unchanged to each stream callback.
            release(pa_context_get_sink_input_info_list(
                c,
                stream,
                ptr::without_provenance_mut(sink.index as usize),
            ));
        }
    }
}

unsafe extern "C" fn stream(c: Ptr, info: *const SinkInput, end: c_int, data: Ptr) {
    if end != 0 || info.is_null() {
        return;
    }
    let target = data.addr() as u32;
    unsafe {
        let stream = &*info;
        let props = stream.proplist;
        if stream.client == u32::MAX
            || stream.sink == target
            || props.is_null()
            || (!stream.format.is_null() && pa_format_info_is_pcm(stream.format) == 0)
        {
            return;
        }
        let property = |key: &CStr| {
            let value = pa_proplist_gets(props, key.as_ptr());
            if value.is_null() {
                b"".as_slice()
            } else {
                CStr::from_ptr(value).to_bytes()
            }
        };
        // Leave signal processing chains and virtual monitoring connections alone.
        if property(c"media.role").eq_ignore_ascii_case(b"filter")
            || property(c"device.class") == b"filter"
            || pa_proplist_contains(props, c"node.link-group".as_ptr()) != 0
            || [
                c"node.virtual",
                c"stream.capture.sink",
                c"node.dont-move",
                c"stream.dont-move",
            ]
            .iter()
            .any(|key| matches!(property(key), b"true" | b"1"))
        {
            return;
        }
        release(pa_context_move_sink_input_by_index(
            c,
            stream.index,
            target,
            None,
            ptr::null_mut(),
        ));
    }
}
