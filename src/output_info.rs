//! Logical output metadata for layer-shell clients using xdg-output.
use crate::{ServerState, output_size};
use smithay::reexports::{
    wayland_protocols::xdg::xdg_output::zv1::server::{
        zxdg_output_manager_v1::{self as manager, ZxdgOutputManagerV1 as Manager},
        zxdg_output_v1::{self as output, ZxdgOutputV1 as Output},
    },
    wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
        protocol::wl_output::WlOutput,
    },
};

pub struct LogicalOutput {
    index: usize,
    output: WlOutput,
    logical: Output,
}

impl ServerState {
    pub fn output_info(&mut self) {
        self.logical_outputs
            .retain(|o| o.index < self.desktop.visible.len() && o.logical.is_alive());
        for item in &self.logical_outputs {
            item.send(self);
        }
    }
}

impl LogicalOutput {
    fn send(&self, state: &ServerState) {
        let (x, y) = state.desktop.origin(self.index);
        self.logical.logical_position(x, y);
        let (width, height) = output_size();
        self.logical.logical_size(width, height);
        if self.logical.version() < 3 || self.output.version() < 2 || !self.output.is_alive() {
            self.logical.done();
        } else {
            self.output.done();
        }
    }
}

pub fn publish(handle: &DisplayHandle) {
    handle.create_global::<ServerState, Manager, _>(3, ());
}

impl GlobalDispatch<Manager, ()> for ServerState {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<Manager>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        init.init(resource, ());
    }
}
impl Dispatch<Manager, ()> for ServerState {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Manager,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let manager::Request::GetXdgOutput { id, output } = request {
            let logical = init.init(id, ());
            let Some(&(index, _)) = state.bound_outputs.iter().find(|(_, o)| o == &output) else {
                return;
            };
            if logical.version() >= 2 {
                let name = if state.native {
                    "LEASE-1".into()
                } else {
                    format!("HEADLESS-{}", index + 1)
                };
                // Waybar 0.9.24 strips the parenthesized connector to derive its output identifier.
                let description = format!("PickleDE output {} ({name})", index + 1);
                logical.name(name);
                logical.description(description);
            }
            let item = LogicalOutput {
                index,
                output,
                logical,
            };
            item.send(state);
            state.logical_outputs.push(item);
        }
    }
}
impl Dispatch<Output, ()> for ServerState {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &Output,
        _: output::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
    fn destroyed(
        state: &mut Self,
        _: smithay::reexports::wayland_server::backend::ClientId,
        output: &Output,
        _: &(),
    ) {
        state.logical_outputs.retain(|o| o.logical != *output);
    }
}
