use std::{
    io,
    mem::{offset_of, size_of},
    os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd},
};

use smithay::{
    backend::input::{ButtonState, KeyState},
    input::keyboard::Keycode,
    reexports::rustix::{
        fs::{FileType, OFlags, fcntl_getfl, fstat, major, minor},
        io::{Errno, read},
        ioctl::{self, Getter, Updater},
    },
};

use crate::{ServerState, output_size};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const SYN_REPORT: u16 = 0;
const SYN_DROPPED: u16 = 3;
const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const KEY_A: u16 = 30;
const BTN_LEFT: u16 = 0x110;
const BTN_TASK: u16 = 0x117;

const EVENT_SIZE: usize = size_of::<libc::input_event>();
const TYPE_OFFSET: usize = offset_of!(libc::input_event, type_);
const CODE_OFFSET: usize = offset_of!(libc::input_event, code);
const VALUE_OFFSET: usize = offset_of!(libc::input_event, value);
const READ_SIZE: usize = EVENT_SIZE * 64;
const BITMAP_WORD_BITS: usize = libc::c_ulong::BITS as usize;
const KEY_BITMAP_WORDS: usize = 768 / BITMAP_WORD_BITS;

const GET_VERSION: ioctl::Opcode = ioctl::opcode::read::<i32>(b'E', 0x01);
const GET_EVENT_BITS: ioctl::Opcode = ioctl::opcode::read::<[libc::c_ulong; 1]>(b'E', 0x20);
const GET_KEY_BITS: ioctl::Opcode =
    ioctl::opcode::read::<[libc::c_ulong; KEY_BITMAP_WORDS]>(b'E', 0x21);
const GET_REL_BITS: ioctl::Opcode = ioctl::opcode::read::<[libc::c_ulong; 1]>(b'E', 0x22);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DeviceKind {
    Keyboard,
    Pointer,
}

fn duplicate_input(fd: i32) -> io::Result<OwnedFd> {
    // fcntl validates the numeric descriptor before ownership is constructed.
    let duplicate = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if duplicate < 0 {
        return Err(io::Error::last_os_error());
    }
    // A successful F_DUPFD_CLOEXEC returns a fresh descriptor owned by this process.
    let duplicate = unsafe { OwnedFd::from_raw_fd(duplicate) };
    // F_DUPFD_CLOEXEC protects only the copy. Keep the inherited descriptor out
    // of applications, plugins and XWayland without changing shared status flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(duplicate)
}

pub(super) fn inherited_device(fd: i32, kind: DeviceKind) -> io::Result<OwnedFd> {
    let fd = duplicate_input(fd)?;
    let stat = fstat(&fd)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::CharacterDevice
        || major(stat.st_rdev) != 13
        || minor(stat.st_rdev) < 64
    {
        return Err(io::Error::other(
            "native input requires an inherited evdev descriptor",
        ));
    }
    let flags = fcntl_getfl(&fd)?;
    let access = flags & OFlags::ACCMODE;
    if !flags.contains(OFlags::NONBLOCK) || (access != OFlags::RDONLY && access != OFlags::RDWR) {
        return Err(io::Error::other(
            "native input requires a readable nonblocking descriptor",
        ));
    }
    // EVIOCGVERSION writes exactly one initialized Linux int.
    let version = unsafe { ioctl::ioctl(&fd, Getter::<GET_VERSION, i32>::new()) }?;
    if version != 0x010001 {
        return Err(io::Error::other("unsupported evdev protocol version"));
    }
    let events = bitmap::<GET_EVENT_BITS, 1>(fd.as_fd())?;
    let keys = bitmap::<GET_KEY_BITS, KEY_BITMAP_WORDS>(fd.as_fd())?;
    let supported = match kind {
        DeviceKind::Keyboard => bit(&events, EV_KEY) && bit(&keys, KEY_A),
        DeviceKind::Pointer => {
            let relative = bitmap::<GET_REL_BITS, 1>(fd.as_fd())?;
            bit(&events, EV_KEY)
                && bit(&events, EV_REL)
                && bit(&keys, BTN_LEFT)
                && bit(&relative, REL_X)
                && bit(&relative, REL_Y)
        }
    };
    if !supported {
        return Err(io::Error::other(
            "evdev descriptor lacks the requested input capabilities",
        ));
    }
    Ok(fd)
}

#[test]
fn input_descriptors_are_private_across_exec() {
    use smithay::reexports::rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};
    use std::os::fd::AsRawFd;

    let (source, _writer) = io::pipe().unwrap();
    fcntl_setfd(&source, FdFlags::empty()).unwrap();
    let status = fcntl_getfl(&source).unwrap();
    let copy = duplicate_input(source.as_raw_fd()).unwrap();
    for fd in [source.as_fd(), copy.as_fd()] {
        assert!(fcntl_getfd(fd).unwrap().contains(FdFlags::CLOEXEC));
        assert_eq!(fcntl_getfl(fd).unwrap(), status);
    }
}

fn bitmap<const COMMAND: ioctl::Opcode, const N: usize>(
    fd: BorrowedFd<'_>,
) -> io::Result<[libc::c_ulong; N]> {
    // EVIOCGBIT may write fewer bytes than requested, so the entire buffer starts initialized.
    // Linux represents these bitmaps as native unsigned-long words, including on big-endian systems.
    let mut bits = [0; N];
    // Private callers pair each read-only opcode with its exact bitmap buffer size.
    unsafe { ioctl::ioctl(fd, Updater::<COMMAND, [libc::c_ulong; N]>::new(&mut bits)) }?;
    Ok(bits)
}

fn bit(bits: &[libc::c_ulong], code: u16) -> bool {
    let code = usize::from(code);
    bits.get(code / BITMAP_WORD_BITS)
        .is_some_and(|word| *word & ((1 as libc::c_ulong) << (code % BITMAP_WORD_BITS)) != 0)
}

pub(super) struct Reader {
    kind: DeviceKind,
    dx: i64,
    dy: i64,
}

impl Reader {
    pub(super) fn new(kind: DeviceKind) -> Self {
        Self { kind, dx: 0, dy: 0 }
    }

    pub(super) fn read_ready(
        &mut self,
        fd: BorrowedFd<'_>,
        state: &mut ServerState,
    ) -> io::Result<()> {
        let mut bytes = [0; READ_SIZE];
        let count = match read(fd, &mut bytes[..]) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "native input disconnected",
                ));
            }
            Ok(count) => count,
            Err(Errno::AGAIN | Errno::INTR) => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        self.process_records(&bytes[..count], state)
    }

    // Errors are fatal: continuing after lost or malformed events could leave input state inconsistent.
    pub(super) fn process_records(
        &mut self,
        bytes: &[u8],
        state: &mut ServerState,
    ) -> io::Result<()> {
        if bytes.len() > READ_SIZE || !bytes.len().is_multiple_of(EVENT_SIZE) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid native input record batch",
            ));
        }
        // Kernel timestamp layouts vary; delivery uses the compositor's monotonic clock.
        let time = state.started.elapsed().as_millis() as u32;
        if !bytes.is_empty() {
            state.activity()
        }
        for record in bytes.chunks_exact(EVENT_SIZE) {
            let event =
                u16::from_ne_bytes(record[TYPE_OFFSET..TYPE_OFFSET + 2].try_into().unwrap());
            let code = u16::from_ne_bytes(record[CODE_OFFSET..CODE_OFFSET + 2].try_into().unwrap());
            let value =
                i32::from_ne_bytes(record[VALUE_OFFSET..VALUE_OFFSET + 4].try_into().unwrap());
            match (event, code) {
                (EV_SYN, SYN_DROPPED) => {
                    self.dx = 0;
                    self.dy = 0;
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "evdev events were dropped; restart required",
                    ));
                }
                (EV_SYN, SYN_REPORT) => self.flush_motion(state, time),
                (EV_REL, REL_X | REL_Y) if self.kind == DeviceKind::Pointer => {
                    let delta = if code == REL_X {
                        &mut self.dx
                    } else {
                        &mut self.dy
                    };
                    *delta = delta.checked_add(i64::from(value)).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "native pointer delta overflow")
                    })?;
                }
                (EV_KEY, _) => {
                    self.flush_motion(state, time);
                    let keyboard = self.kind == DeviceKind::Keyboard
                        && ((1..=0xff).contains(&code) || (0x160..=0x2ff).contains(&code));
                    let pointer =
                        self.kind == DeviceKind::Pointer && (BTN_LEFT..=BTN_TASK).contains(&code);
                    if !keyboard && !pointer {
                        continue;
                    }
                    let pressed = match value {
                        0 => false,
                        1 => true,
                        2 => continue,
                        _ => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "invalid native key state",
                            ));
                        }
                    };
                    if keyboard {
                        state.keyboard_key(
                            Keycode::from(u32::from(code) + 8),
                            if pressed {
                                KeyState::Pressed
                            } else {
                                KeyState::Released
                            },
                            time,
                        );
                    } else {
                        state.pointer_button(
                            u32::from(code),
                            if pressed {
                                ButtonState::Pressed
                            } else {
                                ButtonState::Released
                            },
                            time,
                        );
                    }
                }
                // shortcut: absolute motion, scrolling, and other device classes need separate acceptance tests.
                _ => {}
            }
        }
        Ok(())
    }

    fn flush_motion(&mut self, state: &mut ServerState, time: u32) {
        if self.dx == 0 && self.dy == 0 {
            return;
        }
        // shortcut: this minimal relative pointer path has no acceleration profile.
        let current = state.pointer.current_location();
        let (width, height) = output_size();
        let x = (current.x + std::mem::take(&mut self.dx) as f64).clamp(0.0, f64::from(width - 1));
        let y = (current.y + std::mem::take(&mut self.dy) as f64).clamp(0.0, f64::from(height - 1));
        state.pointer_motion((x, y).into(), time);
    }
}

#[cfg(test)]
pub(super) fn encode_event(event: u16, code: u16, value: i32) -> Vec<u8> {
    let mut bytes = vec![0; EVENT_SIZE];
    bytes[TYPE_OFFSET..TYPE_OFFSET + 2].copy_from_slice(&event.to_ne_bytes());
    bytes[CODE_OFFSET..CODE_OFFSET + 2].copy_from_slice(&code.to_ne_bytes());
    bytes[VALUE_OFFSET..VALUE_OFFSET + 4].copy_from_slice(&value.to_ne_bytes());
    bytes
}
