//! Read-only file windows. All public positions are byte offsets, never character counts.
use encoding_rs::{BIG5, UTF_8, UTF_16BE, UTF_16LE};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

pub mod compare;
pub mod review;
pub mod search;
pub mod selection;
pub mod watch;
pub mod wrap;

pub const WINDOW: usize = 65536;
pub const ROWS: usize = 40;
pub const HEX_ROWS: usize = 32;
pub type Result<T> = io::Result<T>;
pub fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Encoding {
    Utf8,
    Le,
    Be,
    Big5,
}
impl Encoding {
    pub fn detect(bytes: &[u8]) -> Self {
        if bytes.starts_with(&[255, 254]) {
            Self::Le
        } else if bytes.starts_with(&[254, 255]) {
            Self::Be
        } else {
            Self::Utf8
        }
    }
    pub fn decode(self, bytes: &[u8]) -> String {
        let codec = match self {
            Self::Utf8 => UTF_8,
            Self::Le => UTF_16LE,
            Self::Be => UTF_16BE,
            Self::Big5 => BIG5,
        };
        codec.decode_without_bom_handling(bytes).0.into_owned()
    }
    pub fn encode(self, value: &str) -> Result<Vec<u8>> {
        Ok(match self {
            Self::Utf8 => value.as_bytes().to_vec(),
            Self::Le => value.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            Self::Be => value.encode_utf16().flat_map(u16::to_be_bytes).collect(),
            Self::Big5 => {
                let (bytes, _, err) = BIG5.encode(value);
                if err {
                    return Err(invalid("Not representable in Big5"));
                }
                bytes.into_owned()
            }
        })
    }
    pub fn width(self) -> usize {
        if matches!(self, Self::Le | Self::Be) {
            2
        } else {
            1
        }
    }
    pub fn endings(self, bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
        let width = self.width();
        bytes
            .chunks_exact(width)
            .enumerate()
            .filter_map(move |(i, c)| {
                let yes = match self {
                    Self::Le => c == [10, 0],
                    Self::Be => c == [0, 10],
                    _ => c == [10],
                };
                yes.then_some((i + 1) * width)
            })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub identity: (u64, u64),
    pub len: u64,
    pub modified: SystemTime,
}
impl Stamp {
    fn of(f: &File) -> Result<Self> {
        let m = f.metadata()?;
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (m.dev(), m.ino())
        };
        #[cfg(windows)]
        let identity = {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::*;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // The live file owns the handle throughout the synchronous call.
            if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
                return Err(io::Error::last_os_error());
            }
            (
                info.dwVolumeSerialNumber as u64,
                (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64,
            )
        };
        Ok(Self {
            identity,
            len: m.len(),
            modified: m.modified()?,
        })
    }
    pub fn change(&self, next: &Self) -> &'static str {
        if self.identity != next.identity {
            "Replaced"
        } else if next.len < self.len {
            "Truncated"
        } else if self.len < next.len {
            "Appended"
        } else {
            "Modified"
        }
    }
}
pub struct Source {
    pub path: PathBuf,
    pub stamp: Stamp,
    file: File,
}
impl Source {
    pub fn open(path: &Path) -> Result<Self> {
        if !fs::metadata(path)?.is_file() {
            return Err(invalid("Choose a regular file"));
        }
        let mut options = File::options();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY);
        }
        let file = options.open(path)?;
        if !file.metadata()?.is_file() {
            return Err(invalid("Not a regular file"));
        }
        Ok(Self {
            path: path.to_owned(),
            stamp: Stamp::of(&file)?,
            file,
        })
    }
    pub fn verify(&self) -> Result<()> {
        if Self::open(&self.path)?.stamp != self.stamp {
            return Err(invalid("Source changed. Refresh before continuing."));
        }
        Ok(())
    }
    pub fn read(&mut self, offset: u64, count: usize) -> Result<Vec<u8>> {
        if count > WINDOW * 2 + 8 {
            return Err(invalid("Read window too large"));
        }
        let len = self.stamp.len.saturating_sub(offset).min(count as u64);
        if len == 0 {
            return Ok(Vec::new());
        }
        let mut buf = vec![0; len as usize];
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(&mut buf)?;
        Ok(buf)
    }
    pub fn tail(&mut self, encoding: Encoding, rows: usize) -> Result<u64> {
        let start = self.stamp.len.saturating_sub(WINDOW as u64) & !1;
        let data = self.read(start, WINDOW + 2)?;
        let ends = encoding
            .endings(&data)
            .filter(|&n| n < data.len())
            .collect::<Vec<_>>();
        Ok(if ends.len() < rows {
            start
        } else {
            start + ends[ends.len() - rows] as u64
        })
    }
    pub fn move_lines(&mut self, at: u64, delta: i32, enc: Encoding) -> Result<u64> {
        let width = enc.width() as u64;
        let pos = at - at % width;
        if delta >= 0 {
            let bytes = self.read(pos, WINDOW)?;
            let step = enc
                .endings(&bytes)
                .nth(delta.saturating_sub(1) as usize)
                .unwrap_or(bytes.len());
            return Ok(pos + step as u64);
        }
        let start = pos.saturating_sub(WINDOW as u64);
        let bytes = self.read(start, (pos - start) as usize)?;
        let ends = enc
            .endings(&bytes)
            .filter(|&n| n < bytes.len())
            .collect::<Vec<_>>();
        Ok(
            if let Some(i) = ends.len().checked_sub(delta.unsigned_abs() as usize) {
                start + ends[i] as u64
            } else {
                start
            },
        )
    }
    pub fn lines(&mut self, at: u64, enc: Encoding) -> Result<Vec<(u64, String)>> {
        let at = at.min(self.stamp.len);
        let start = at.saturating_sub(4) & !1;
        let bytes = self.read(start, WINDOW + 8)?;
        let mut first = (at - start) as usize;
        match enc {
            Encoding::Le | Encoding::Be => {
                first &= !1;
                if first >= 2 && first + 2 <= bytes.len() {
                    let pair = bytes[first..first + 2].try_into().unwrap();
                    let v = if enc == Encoding::Le {
                        u16::from_le_bytes(pair)
                    } else {
                        u16::from_be_bytes(pair)
                    };
                    if (0xdc00..=0xdfff).contains(&v) {
                        first -= 2;
                    }
                }
            }
            Encoding::Utf8 => {
                while first > 0 && bytes.get(first).is_some_and(|v| v & 0xc0 == 0x80) {
                    first -= 1;
                }
            }
            Encoding::Big5 => {
                if first > 0
                    && first < bytes.len()
                    && bytes[first - 1] >= 0x81
                    && !enc.decode(&bytes[first - 1..=first]).contains('�')
                {
                    first -= 1
                }
            }
        }
        let buf = &bytes[first..];
        let mut from = 0;
        let mut rows = Vec::new();
        for end in enc
            .endings(buf)
            .chain(std::iter::once(buf.len()))
            .take(ROWS)
        {
            if from == buf.len() {
                break;
            }
            let raw = &buf[from..end];
            let mut text = enc
                .decode(raw)
                .trim_end_matches(['\r', '\n'])
                .replace('\0', "␀");
            if rows.is_empty() && start + first as u64 == 0 && text.starts_with('\u{feff}') {
                text.remove(0);
            }
            if text.chars().count() > 512 {
                text = text.chars().take(512).collect();
                text.push('…');
            }
            rows.push((start + (first + from) as u64, text));
            from = end;
        }
        Ok(rows)
    }
}

pub fn offset(input: &str) -> Result<u64> {
    let s = input.trim();
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)
    } else {
        s.parse()
    }
    .map_err(|_| invalid("Enter a decimal or hexadecimal offset"))
}

pub fn hex(at: u64, bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = format!("{at:016X}  ");
    for i in 0..16 {
        if let Some(byte) = bytes.get(i) {
            let _ = write!(text, "{byte:02X} ");
        } else {
            text.push_str("   ");
        }
    }
    text.push(' ');
    for &b in bytes {
        text.push(if (32..127).contains(&b) {
            b as char
        } else {
            '.'
        });
    }
    text
}
