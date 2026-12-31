//! Directory notifications survive a log being renamed and created again.
use super::*;

#[cfg(target_os = "linux")]
pub struct Watch(File);
#[cfg(target_os = "linux")]
impl Watch {
    pub fn new(dir: &Path) -> Result<Self> {
        use std::{
            ffi::CString,
            os::{
                fd::{AsRawFd, FromRawFd},
                unix::ffi::OsStrExt,
            },
        };
        let path = CString::new(dir.as_os_str().as_bytes())?;
        // Own the descriptor immediately so every later error closes it.
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let mask = libc::IN_MODIFY
            | libc::IN_ATTRIB
            | libc::IN_MOVE
            | libc::IN_DELETE
            | libc::IN_CREATE
            | libc::IN_DELETE_SELF
            | libc::IN_MOVE_SELF;
        if unsafe { libc::inotify_add_watch(file.as_raw_fd(), path.as_ptr(), mask) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(file))
    }
    pub fn changed(&mut self) -> Result<bool> {
        match self.0.read(&mut [0; 16384]) {
            Ok(n) => Ok(n != 0),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(e) => Err(e),
        }
    }
}
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::*, Storage::FileSystem::*, System::Threading::WaitForSingleObject,
};
#[cfg(windows)]
pub struct Watch(HANDLE);
#[cfg(windows)]
impl Watch {
    pub fn new(dir: &Path) -> Result<Self> {
        use std::os::windows::ffi::OsStrExt;
        let path = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let mask =
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
        // The path remains allocated until Windows returns the notification handle.
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 0, mask) };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }
    pub fn changed(&mut self) -> Result<bool> {
        match unsafe { WaitForSingleObject(self.0, 0) } {
            WAIT_TIMEOUT => Ok(false),
            WAIT_OBJECT_0 if unsafe { FindNextChangeNotification(self.0) } != 0 => Ok(true),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
#[cfg(windows)]
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}
