use crate::shapes::{Mark, View};
use gtk::{
    cairo::{self, Context, ImageSurface},
    gdk,
};
use picklede_pic::{Stamp, decode};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
};

fn problem(err: impl std::fmt::Display) -> String {
    err.to_string()
}

pub fn flatten(path: &Path, expected: Stamp, marks: &[Mark]) -> Result<Vec<u8>, String> {
    let loaded = decode(path, None, &AtomicBool::new(false))?;
    if loaded.stamp != expected {
        return Err("Source changed. Reopen it before copying.".into());
    }
    let size = loaded.size;
    let canvas = ImageSurface::create(cairo::Format::ARgb32, size.0, size.1).map_err(problem)?;
    let cr = Context::new(&canvas).map_err(problem)?;
    View::fit(size, size)
        .paint(&cr, size, &loaded.pixels.into_inner(), marks)
        .map_err(problem)?;
    drop(cr);
    let pixels =
        gdk::pixbuf_get_from_surface(&canvas, 0, 0, size.0, size.1).ok_or("Cannot export image")?;
    drop(canvas);
    pixels
        .save_to_bufferv("png", &[("compression", "2")])
        .map_err(problem)
}

pub fn copy(png: &[u8]) -> Result<(), String> {
    if png.len() > 16 << 20 {
        return Err("Clipboard limit is 16 MiB. Save a PNG instead.".into());
    }
    // Let the compositor own the selection after the last viewer window closes.
    let cmd = std::env::current_exe()
        .map_err(problem)?
        .with_file_name("picklede");
    let mut child = Command::new(cmd)
        .args(["--ctl", "clipboard", "png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(problem)?;
    let result = child.stdin.take().unwrap().write_all(png);
    let status = child.wait().map_err(problem)?;
    result.map_err(problem)?;
    if status.success() {
        Ok(())
    } else {
        Err("PickleDE could not copy the image".into())
    }
}
