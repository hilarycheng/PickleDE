//! PulseAudio's stable client ABI, shared by PulseAudio and pipewire-pulse.
use std::ffi::{c_char, c_int, c_void};

pub type Ptr = *mut c_void;
type State = unsafe extern "C" fn(Ptr, Ptr);
type Changed = unsafe extern "C" fn(Ptr, u32, u32, Ptr);
type Success = unsafe extern "C" fn(Ptr, c_int, Ptr);
type SinkInfo = unsafe extern "C" fn(Ptr, *const Sink, c_int, Ptr);
type StreamInfo = unsafe extern "C" fn(Ptr, *const SinkInput, c_int, Ptr);

pub const READY: c_int = 4;
pub const FAILED: c_int = 5;
pub const TERMINATED: c_int = 6;
pub const NO_AUTOSPAWN: u32 = 1;
pub const SINK: u32 = 0;
pub const SINK_INPUT: u32 = 2;
pub const SERVER: u32 = 7;
pub const CHANGE: u32 = 0x10;
pub const NEW: u32 = 0;
pub const MASK: u32 = (1 << SINK) | (1 << SINK_INPUT) | (1 << SERVER);

// Prefixes through the last field read by the client. libpulse owns all nested pointers.
#[repr(C)]
pub struct Sink {
    pub name: *const c_char,
    pub index: u32,
}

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
struct Volume {
    channels: u8,
    values: [u32; 32],
}

#[repr(C)]
pub struct SinkInput {
    pub index: u32,
    name: *const c_char,
    owner_module: u32,
    pub client: u32,
    pub sink: u32,
    sample_spec: SampleSpec,
    channel_map: ChannelMap,
    volume: Volume,
    buffer_usec: u64,
    sink_usec: u64,
    resample_method: *const c_char,
    driver: *const c_char,
    mute: c_int,
    pub proplist: Ptr,
    corked: c_int,
    has_volume: c_int,
    volume_writable: c_int,
    pub format: Ptr,
}

#[link(name = "pulse-mainloop-glib")]
unsafe extern "C" {
    pub fn pa_glib_mainloop_new(context: Ptr) -> Ptr;
    pub fn pa_glib_mainloop_get_api(mainloop: Ptr) -> Ptr;
    pub fn pa_glib_mainloop_free(mainloop: Ptr);
}

#[link(name = "pulse")]
unsafe extern "C" {
    pub fn pa_context_new(api: Ptr, name: *const c_char) -> Ptr;
    pub fn pa_context_unref(context: Ptr);
    pub fn pa_context_connect(context: Ptr, server: *const c_char, flags: u32, spawn: Ptr)
    -> c_int;
    pub fn pa_context_disconnect(context: Ptr);
    pub fn pa_context_get_state(context: Ptr) -> c_int;
    pub fn pa_context_set_state_callback(context: Ptr, cb: Option<State>, data: Ptr);
    pub fn pa_context_set_subscribe_callback(context: Ptr, cb: Option<Changed>, data: Ptr);
    pub fn pa_context_subscribe(context: Ptr, mask: u32, cb: Option<Success>, data: Ptr) -> Ptr;
    pub fn pa_context_get_sink_info_by_name(
        context: Ptr,
        name: *const c_char,
        cb: SinkInfo,
        data: Ptr,
    ) -> Ptr;
    pub fn pa_context_get_sink_input_info_list(context: Ptr, cb: StreamInfo, data: Ptr) -> Ptr;
    pub fn pa_context_move_sink_input_by_index(
        context: Ptr,
        index: u32,
        target: u32,
        cb: Option<Success>,
        data: Ptr,
    ) -> Ptr;
    pub fn pa_format_info_is_pcm(format: Ptr) -> c_int;
    pub fn pa_proplist_gets(props: Ptr, key: *const c_char) -> *const c_char;
    pub fn pa_proplist_contains(props: Ptr, key: *const c_char) -> c_int;
    pub fn pa_operation_unref(op: Ptr);
}
