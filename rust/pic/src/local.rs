//! Explicit file actions. Never change a stored desktop override or delete instead of Trash.
use super::*;
use std::path::Path;

fn desktop_allows_wallpaper() -> Result<(), String> {
    if std::env::var("PICKLEDE_SESSION").as_deref() != Ok("1")
        || std::env::var_os("PICKLEDE_PREVIEW_DIR").is_some()
    {
        return Err("Open the picture in a PickleDE login to set the wallpaper.".into());
    }
    let config = glib::user_config_dir().join("picklede/desktop.json");
    if config.try_exists().map_err(|e| e.to_string())? {
        let settings = application::options(&config).ok_or("Cannot read desktop settings")?;
        if !settings["wallpaper"].is_null() {
            return Err("Choose Settings → Wallpaper → Use system wallpaper first.".into());
        }
    }
    Ok(())
}

struct Background {
    schema: gio::SettingsSchema,
    changes: Vec<(&'static str, String, String)>,
}

impl Background {
    fn prepare(doc: &Document) -> Result<Self, String> {
        desktop_allows_wallpaper()?;
        if !doc.marks.is_empty() {
            return Err("Save and reopen the edited PNG to use it as wallpaper.".into());
        }
        if doc.stamp.bytes > 32 << 20
            || doc.size.0.max(doc.size.1) > 8192
            || doc.size.0 * doc.size.1 > 16_777_216
        {
            return Err(
                "Wallpaper limit is 32 MiB, 8,192 pixels per side and 16,777,216 pixels.".into(),
            );
        }
        if doc.path.to_str().is_none_or(|v| v.len() >= 4096) {
            return Err("Choose a shorter local path with a UTF-8 name.".into());
        }
        let kind = match doc.format {
            image::ImageFormat::Jpeg => "jpeg",
            image::ImageFormat::Png => "png",
            image::ImageFormat::WebP => "webp",
            _ => {
                return Err("Save and reopen a PNG for wallpaper. JPEG and WebP also work.".into());
            }
        };
        if !gtk::gdk_pixbuf::Pixbuf::formats()
            .iter()
            .any(|f| !f.is_disabled() && f.name().as_deref() == Some(kind))
        {
            return Err(format!(
                "No system {kind} loader. Save and reopen a PNG for wallpaper."
            ));
        }
        let schema = gio::SettingsSchemaSource::default()
            .and_then(|s| s.lookup("org.gnome.desktop.background", true))
            .ok_or("The desktop background schema is not installed.")?;
        let uri = gio::File::for_path(&doc.path).uri().to_string();
        let prefs = gio::Settings::new_full(&schema, gio::SettingsBackend::NONE, None);
        let mut changes = Vec::new();
        for (key, value) in [
            ("picture-uri", uri.as_str()),
            ("picture-uri-dark", uri.as_str()),
            ("picture-options", "zoom"),
        ] {
            if key == "picture-uri-dark" && !schema.has_key(key) {
                continue;
            }
            if !schema.has_key(key)
                || !prefs.is_writable(key)
                || !schema.key(key).range_check(&value.to_variant())
            {
                return Err("Wallpaper settings are missing or read-only.".into());
            }
            changes.push((key, prefs.string(key).to_string(), value.to_owned()));
        }
        Ok(Self { schema, changes })
    }

    fn apply(self, path: &Path, stamp: Stamp) -> Result<(), String> {
        desktop_allows_wallpaper()?;
        if !stamp.matches(path) {
            return Err("File changed. Reopen it first.".into());
        }
        let settings = || gio::Settings::new_full(&self.schema, gio::SettingsBackend::NONE, None);
        let prefs = settings();
        prefs.delay();
        for (key, before, after) in &self.changes {
            if prefs.string(key).as_str() != before || !prefs.is_writable(key) {
                return Err("Wallpaper settings changed. Try again.".into());
            }
            prefs.set_string(key, after).map_err(|e| e.to_string())?;
        }
        prefs.apply();
        gio::Settings::sync();
        let current = settings();
        if !self
            .changes
            .iter()
            .all(|(key, _, after)| current.string(key).as_str() == after)
        {
            return Err("Wallpaper preferences could not be verified.".into());
        }
        Ok(())
    }
}

impl Viewer {
    pub(super) fn wallpaper(self: &Rc<Self>) {
        let image = self.image.borrow();
        let Some(doc) = image.as_ref() else { return };
        let settings = match Background::prepare(doc) {
            Ok(value) => value,
            Err(error) => {
                self.message.set_text(&error);
                return;
            }
        };
        let path = doc.path.clone();
        let stamp = doc.stamp;
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            let dialog = gtk::AlertDialog::builder().message("Set as wallpaper?")
                .detail("Use this file for shared light and dark wallpapers. Keep the original file in place.")
                .buttons(["Cancel","Set Wallpaper"]).cancel_button(0).default_button(0).build();
            if dialog.choose_future(Some(&viewer.window)).await == Ok(1) {
                match settings.apply(&path, stamp) {
                    Ok(()) => viewer.message.set_text("Wallpaper settings saved"),
                    Err(reason) => viewer.message.set_text(&reason),
                }
            }
        });
    }

    pub(super) fn trash(self: &Rc<Self>) {
        let image = self.image.borrow();
        let Some(doc) = image.as_ref() else { return };
        let (path, stamp) = (doc.path.clone(), doc.stamp);
        let viewer = self.clone();
        glib::spawn_future_local(async move {
            let detail = format!(
                "{}\nThis closes the picture and discards unsaved edits.",
                path.display()
            );
            let dialog = gtk::AlertDialog::builder()
                .message("Move the original file to Trash?")
                .detail(detail)
                .buttons(["Cancel", "Move to Trash"])
                .cancel_button(0)
                .default_button(0)
                .build();
            if dialog.choose_future(Some(&viewer.window)).await != Ok(1) {
                return;
            }
            if !stamp.matches(&path) {
                viewer.message.set_text("File changed. Reopen it first.");
                return;
            }
            viewer.window.set_sensitive(false);
            match gio::File::for_path(path)
                .trash_future(glib::Priority::DEFAULT)
                .await
            {
                Ok(()) => {
                    viewer.exported.set(true);
                    viewer.window.close();
                }
                Err(error) => {
                    viewer.window.set_sensitive(true);
                    viewer
                        .message
                        .set_text(&format!("Could not move to Trash. {error}"));
                }
            }
        });
    }
}
