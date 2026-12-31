// Only the thumbnail worker accesses the private database. No filenames or image metadata enter SQL.
use super::{Key, Pixels};
use miniz_oxide::{deflate::compress_to_vec_zlib, inflate::decompress_to_vec_zlib_with_limit};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    fs::{self, File},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
const MAX_PAGES: i64 = 32768;
const MAX_BLOB: usize = 48 * 1024;
const TTL: i64 = 30 * 86400;

// The cache format discourages casual extraction. It does not provide secrecy.
// Delta coding keeps literal RGBA out of uncompressed DEFLATE blocks too.
fn encode(pixels: &Pixels) -> Option<Vec<u8>> {
    let mut seed = [0; 8];
    SystemRandom::new().fill(&mut seed).ok()?;
    let mut raw = seed.to_vec();
    raw.extend([pixels.w as u8, pixels.h as u8]);
    let mut last = seed[0];
    for &v in &pixels.rgba {
        raw.push(v.wrapping_sub(last));
        last = v;
    }
    Some(compress_to_vec_zlib(&raw, 3))
}

fn decode_blob(blob: &[u8]) -> Option<Pixels> {
    let side = super::SIDE as usize;
    let mut raw = decompress_to_vec_zlib_with_limit(blob, 10 + side * side * 4).ok()?;
    let (header, rgba) = raw.split_at_mut_checked(10)?;
    let (w, h) = (header[8] as usize, header[9] as usize);
    if !(1..=side).contains(&w) || !(1..=side).contains(&h) || rgba.len() != w * h * 4 {
        return None;
    }
    let mut last = header[0];
    for v in rgba.iter_mut() {
        last = last.wrapping_add(*v);
        *v = last;
    }
    Some(Pixels {
        w: w as i32,
        h: h as i32,
        rgba: rgba.to_vec(),
    })
}

fn directory() -> PathBuf {
    gtk::glib::user_cache_dir().join("picklede/thumbnails")
}

fn private_file(dir: &Path) -> std::io::Result<File> {
    use std::io::{Error, ErrorKind};
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = dir.symlink_metadata()?;
    let user = rustix::process::geteuid().as_raw();
    if !meta.is_dir() || meta.uid() != user || meta.mode() & 0o077 != 0 {
        return Err(Error::from(ErrorKind::PermissionDenied));
    }
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(dir.join("v1.sqlite"))?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != user || m.nlink() != 1 || m.mode() & 0o077 != 0 {
        return Err(Error::from(ErrorKind::PermissionDenied));
    }
    file.try_lock()?;
    Ok(file)
}

pub(super) fn clear() -> std::io::Result<()> {
    let dir = directory();
    let _lock = private_file(&dir)?;
    fs::remove_file(dir.join("v1.sqlite"))
}

pub(super) struct Store {
    db: Connection,
    _lock: File,
    id: [u8; 32],
    now: i64,
}

impl Store {
    pub(super) fn open(source: &Key) -> Option<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        Self::at(&directory(), source, now)
    }

    fn at(dir: &Path, source: &Key, now: i64) -> Option<Self> {
        let lock = private_file(dir).ok()?;
        if lock.metadata().ok()?.len() > 128 << 20 {
            return None;
        }
        let path = dir.join("v1.sqlite");
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .ok()?;
        db.busy_timeout(Duration::ZERO).ok()?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA temp_store=MEMORY;
          PRAGMA page_size=4096; PRAGMA journal_mode=MEMORY; PRAGMA cache_size=-512; PRAGMA mmap_size=0;").ok()?;
        let page: i64 = db.query_row("PRAGMA page_size", [], |r| r.get(0)).ok()?;
        if page != 4096 {
            return None;
        }
        db.pragma_update(None, "max_page_count", MAX_PAGES).ok()?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS previews(id BLOB PRIMARY KEY, used INTEGER NOT NULL, sealed BLOB NOT NULL);
            CREATE INDEX IF NOT EXISTS recent ON previews(used);").ok()?;
        db.execute("DELETE FROM previews WHERE rowid IN (SELECT rowid FROM previews WHERE used <= ? ORDER BY used LIMIT 64)",[now-TTL]).ok()?;
        let mut hash = digest::Context::new(&digest::SHA256);
        hash.update(b"thumbnail-id-v2");
        hash.update(source.path.as_os_str().as_encoded_bytes());
        hash.update(format!("\0{:?}:{}", source.id, source.size).as_bytes());
        let id = hash.finish().as_ref().try_into().ok()?;
        Some(Self {
            db,
            _lock: lock,
            id,
            now,
        })
    }

    pub(super) fn read(&self) -> Option<Pixels> {
        let (data, used): (Vec<u8>, i64) = self
            .db
            .query_row(
                "SELECT sealed,used FROM previews WHERE id=? AND used>? AND length(sealed)<=?",
                params![self.id, self.now - TTL, MAX_BLOB],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()?;
        let image = decode_blob(&data)?;
        // Coalesce repeated hits while scrolling, without a timer or an unbounded queue.
        if used < self.now - 60 {
            self.db
                .execute(
                    "UPDATE previews SET used=? WHERE id=?",
                    params![self.now, self.id],
                )
                .ok()?;
        }
        Some(image)
    }

    pub(super) fn write(&self, pixels: &Pixels) -> Option<()> {
        let sealed = encode(pixels)?;
        if sealed.len() > MAX_BLOB {
            return None;
        }
        for _ in 0..2 {
            let result = self.db.execute(
                "INSERT OR REPLACE INTO previews VALUES (?,?,?)",
                params![self.id, self.now, sealed],
            );
            match result {
                Ok(_) => return Some(()),
                Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull) => {
                    self.db.execute("DELETE FROM previews WHERE rowid IN (SELECT rowid FROM previews ORDER BY used LIMIT 64)",[]).ok()?;
                }
                _ => return None,
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::Identity;
    fn source(root: &Path) -> Key {
        let path = root.join("private-image-name.jpg");
        fs::write(&path, b"EXIF GPS location").unwrap();
        Key {
            id: Identity::read(&path).unwrap(),
            path,
            size: 96,
        }
    }
    fn image() -> Pixels {
        Pixels {
            w: 96,
            h: 48,
            rgba: [50, 20, 1, 255].repeat(96 * 48),
        }
    }

    #[test]
    fn database_and_dump_contain_no_clear_image_path_or_secret() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("cache");
        let src = source(root.path());
        let clock = 4_000_000;
        let store = Store::at(&dir, &src, clock).unwrap();
        let image = image();
        store.write(&image).unwrap();
        let bytes = || {
            store
                .db
                .query_row("SELECT sealed FROM previews", [], |r| {
                    r.get::<_, Vec<u8>>(0)
                })
                .unwrap()
        };
        let old = bytes();
        assert!(Pixels::unpack(&old).is_none());
        store.write(&image).unwrap();
        assert_ne!(old, bytes());
        let decoded = store.read().unwrap();
        assert_eq!((decoded.w, decoded.h), (96, 48));
        assert_eq!(decoded.rgba, image.rgba);
        assert_eq!(
            store
                .db
                .query_row("PRAGMA max_page_count", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            32768
        );
        let db = fs::read(dir.join("v1.sqlite")).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(
            dir.join("v1.sqlite").metadata().unwrap().mode() & 0o777,
            0o600
        );
        for marker in [
            b"private-image-name".as_slice(),
            b"EXIF",
            b"WEBP",
            b"RIFF",
            &image.rgba[..64],
        ] {
            assert!(!db.windows(marker.len()).any(|w| w == marker));
        }
        drop(store);
        let mut other = src.clone();
        other.size = 48;
        assert!(Store::at(&dir, &other, clock).unwrap().read().is_none());
        let store = Store::at(&dir, &src, clock).unwrap();
        assert!(store.read().is_some());
        let mut corrupt = old;
        corrupt[16] ^= 1;
        store
            .db
            .execute("UPDATE previews SET sealed=?", [corrupt])
            .unwrap();
        assert!(store.read().is_none());
    }

    #[test]
    fn expired_replaced_or_inaccessible_sources_never_return_old_pixels() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("cache");
        let mut src = source(root.path());
        Store::at(&dir, &src, 0).unwrap().write(&image()).unwrap();
        assert!(Store::at(&dir, &src, 86400).unwrap().read().is_some());
        assert!(Store::at(&dir, &src, 31 * 86400).unwrap().read().is_none());
        Store::at(&dir, &src, 31 * 86400)
            .unwrap()
            .write(&image())
            .unwrap();
        fs::rename(&src.path, root.path().join("moved")).unwrap();
        assert!(super::super::pin(&src).is_none());
        std::os::unix::fs::symlink(root.path().join("moved"), &src.path).unwrap();
        src.id = Identity::read(&src.path).unwrap();
        assert!(super::super::pin(&src).is_none());
        fs::remove_file(&src.path).unwrap();
        fs::write(&src.path, b"changed").unwrap();
        src.id = Identity::read(&src.path).unwrap();
        assert!(Store::at(&dir, &src, 31 * 86400).unwrap().read().is_none());
    }

    #[test]
    fn page_pressure_removes_old_rows_and_never_grows_past_cap() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("cache");
        let src = source(root.path());
        let mut store = Store::at(&dir, &src, 1).unwrap();
        store.db.pragma_update(None, "max_page_count", 12).unwrap();
        for i in 0..500_i64 {
            store.id[..8].copy_from_slice(&i.to_le_bytes());
            store.now = i;
            store.write(&image()).unwrap();
        }
        assert!(store.read().is_some());
        store.id[..8].fill(0);
        assert!(store.read().is_none());
        assert!(dir.join("v1.sqlite").metadata().unwrap().len() <= 12 * 4096);
    }

    #[test]
    fn keyless_pixels_reject_oversized_or_invalid_data() {
        let bomb = compress_to_vec_zlib(&vec![0; 1024 * 1024], 1);
        assert!(decode_blob(&bomb).is_none());
        let mut bad = image();
        bad.w = 0;
        assert!(decode_blob(&encode(&bad).unwrap()).is_none());
        bad.w = 96;
        bad.rgba.pop();
        assert!(decode_blob(&encode(&bad).unwrap()).is_none());
    }

    #[test]
    fn no_secret_decodes_without_a_disk_cache_and_memory_has_a_fixed_ceiling() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("source.webp");
        fs::write(&path, image().pack().unwrap()).unwrap();
        let src = Key {
            id: Identity::read(&path).unwrap(),
            path,
            size: 48,
        };
        let input = super::super::pin(&src).unwrap();
        let frame = super::super::decode(&src, &input, &false.into(), None).unwrap();
        assert_eq!((frame.w, frame.h), (48, 24));
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
        assert!(super::super::SIDE <= 96);
        assert!(super::super::LIMIT * (super::super::SIDE as usize).pow(2) * 4 <= 4 * 1024 * 1024);
    }
}
