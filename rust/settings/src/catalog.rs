// Publish a single bounded snapshot on the private display socket. No persistent files.
#[path = "../../app_catalog.rs"]
mod shared;

use gio::prelude::*;
use std::{
    cell::{Cell, RefCell},
    fs,
    os::unix::{fs::FileTypeExt, net::UnixStream},
    rc::Rc,
    time::Duration,
};

#[derive(Default)]
struct Cache {
    snapshot: RefCell<Option<glib::Bytes>>,
    running: Cell<bool>,
    dirty: Cell<bool>,
}

impl Cache {
    fn refresh(self: &Rc<Self>) {
        self.snapshot.take();
        self.dirty.set(true);
        if self.running.replace(true) {
            return;
        }
        let cache = self.clone();
        glib::spawn_future_local(async move {
            while cache.dirty.replace(false) {
                // AppInfo::all also rearms the GIO change notification.
                let next = gio::spawn_blocking(|| shared::encode(&shared::scan()))
                    .await
                    .ok()
                    .flatten();
                if !cache.dirty.get() {
                    cache.snapshot.replace(next.map(glib::Bytes::from_owned));
                }
            }
            cache.running.set(false);
        });
    }
}

pub fn start() -> Option<(gio::SocketService, gio::AppInfoMonitor)> {
    let path = shared::endpoint()?;
    if let Ok(meta) = path.symlink_metadata() {
        if !meta.file_type().is_socket()
            || UnixStream::connect(&path).err()?.kind() != std::io::ErrorKind::ConnectionRefused
        {
            return None;
        }
        fs::remove_file(&path).ok()?;
    }
    let service = gio::SocketService::new();
    service
        .add_address(
            &gio::UnixSocketAddress::new(&path),
            gio::SocketType::Stream,
            gio::SocketProtocol::Default,
            None::<&glib::Object>,
        )
        .ok()?;
    let cache = Rc::new(Cache::default());
    let monitor = gio::AppInfoMonitor::get();
    let owner = cache.clone();
    monitor.connect_changed(move |_| owner.refresh());
    cache.refresh();
    let busy = Rc::new(Cell::new(0u8));
    service.connect_incoming(move |_, conn, _| {
        if busy.get() >= 4 {
            return true;
        }
        let Some(data) = cache.snapshot.borrow().clone() else {
            return true;
        };
        let busy = busy.clone();
        busy.set(busy.get() + 1);
        let conn = conn.clone();
        glib::spawn_future_local(async move {
            let _ = glib::future_with_timeout(
                Duration::from_millis(250),
                conn.output_stream()
                    .write_all_future(data, glib::Priority::DEFAULT),
            )
            .await;
            busy.set(busy.get() - 1);
        });
        true
    });
    Some((service, monitor))
}
