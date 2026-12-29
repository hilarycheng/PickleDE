use crate::shapes::{Layout, Mark, paint_marks};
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
        return Err("Source changed. Reopen it before copying or saving.".into());
    }
    let layout = Layout::after(loaded.size, marks);
    let size = layout.output();
    let source = loaded.pixels.into_inner();
    let canvas = if layout.turns == 0 && loaded.size == size {
        // The worker owns a fresh decode. Drawing onto it saves one full-size pixel allocation.
        let cr = Context::new(&source).map_err(problem)?;
        paint_marks(&cr, marks, None).map_err(problem)?;
        source
    } else {
        let surface =
            ImageSurface::create(cairo::Format::ARgb32, size.0, size.1).map_err(problem)?;
        let cr = Context::new(&surface).map_err(problem)?;
        layout
            .view(size, None, (0., 0.))
            .paint(&cr, loaded.size, &source, marks, None)
            .map_err(problem)?;
        surface
    };
    let pixels =
        gdk::pixbuf_get_from_surface(&canvas, 0, 0, size.0, size.1).ok_or("Cannot export image")?;
    drop(canvas);
    pixels
        .save_to_bufferv("png", &[("compression", "1")])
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

pub fn save(path: &Path, png: &[u8]) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("png"))
    {
        return Err("Use a .png file name".into());
    }
    let dir = path.parent().ok_or("Choose a local folder")?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(problem)?;
    file.write_all(png).map_err(problem)?;
    file.as_file().sync_all().map_err(problem)?;
    // Save As never replaces an existing file, including the source or a symlink to it.
    file.persist_noclobber(path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            "That name already exists. Choose a new PNG name.".to_owned()
        } else {
            problem(e)
        }
    })?;
    Ok(())
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
