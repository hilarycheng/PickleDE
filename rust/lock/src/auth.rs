//! A single hidden PAM prompt. The lock surface never receives a successful result
//! unless PAM consumed a password and verified this process's real user.
use libc::{c_char, c_int, c_void};
use memmap2::MmapMut;
use std::{ffi::CStr, io, ptr};
use zeroize::Zeroize;

const LIMIT: usize = 512;

pub struct Secret {
    bytes: MmapMut,
    size: usize,
}

impl Secret {
    pub fn new() -> io::Result<Self> {
        let bytes = MmapMut::map_anon(LIMIT + 1)?;
        bytes.lock()?;
        Ok(Self { bytes, size: 0 })
    }

    pub fn clear(&mut self) {
        self.bytes[..].zeroize();
        self.size = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    pub fn push(&mut self, c: char) -> bool {
        if c.is_control() || self.size + c.len_utf8() > LIMIT {
            return false;
        }
        self.size += c.encode_utf8(&mut self.bytes[self.size..]).len();
        true
    }

    pub fn pop(&mut self) {
        let mut pos = self.size;
        while pos > 0 {
            pos -= 1;
            if self.bytes[pos] & 0xc0 != 0x80 {
                break;
            }
        }
        self.bytes[pos..self.size].zeroize();
        self.size = pos;
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
        // Unmapping also releases the mlock.
    }
}

#[repr(C)]
struct Message {
    kind: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    answer: *mut c_char,
    code: c_int,
}

#[repr(C)]
struct Conversation {
    callback: unsafe extern "C" fn(
        c_int,
        *const *const Message,
        *mut *mut Response,
        *mut c_void,
    ) -> c_int,
    data: *mut c_void,
}

#[link(name = "libpam.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const Conversation,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_get_item(handle: *mut c_void, item: c_int, value: *mut *const c_void) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_USER: c_int = 2;
const PAM_DISALLOW_NULL_AUTHTOK: c_int = 1;

struct Attempt {
    password: Secret,
    prompted: bool,
}

// Linux-PAM provides an array of message pointers and takes ownership of the
// calloc-allocated reply. Never show or log arbitrary module messages.
unsafe extern "C" fn respond(
    count: c_int,
    messages: *const *const Message,
    out: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if !(1..=32).contains(&count) || messages.is_null() || out.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    let attempt = unsafe { &mut *data.cast::<Attempt>() };
    let messages = unsafe { std::slice::from_raw_parts(messages, count as usize) };
    let mut prompt = None;
    for (index, ptr) in messages.iter().enumerate() {
        let Some(message) = (unsafe { ptr.as_ref() }) else {
            return PAM_CONV_ERR;
        };
        match message.kind {
            PAM_PROMPT_ECHO_OFF
                if !attempt.prompted && prompt.is_none() && !attempt.password.is_empty() =>
            {
                prompt = Some(index)
            }
            PAM_ERROR_MSG | PAM_TEXT_INFO => (),
            _ => return PAM_CONV_ERR,
        }
    }
    let reply = unsafe { libc::calloc(messages.len(), size_of::<Response>()) }.cast::<Response>();
    if reply.is_null() {
        return PAM_CONV_ERR;
    }
    if let Some(index) = prompt {
        let password = unsafe {
            libc::strndup(
                attempt.password.bytes.as_ptr().cast(),
                attempt.password.size,
            )
        };
        attempt.password.clear();
        if password.is_null() {
            unsafe { libc::free(reply.cast()) };
            return PAM_CONV_ERR;
        }
        attempt.prompted = true;
        unsafe { (*reply.add(index)).answer = password };
    }
    unsafe { *out = reply };
    0
}

// This token can only be constructed inside the authentication module.
pub struct Verified(());

pub fn authenticate(password: Secret) -> Option<Verified> {
    let mut attempt = Attempt {
        password,
        prompted: false,
    };
    let conv = Conversation {
        callback: respond,
        data: ptr::from_mut(&mut attempt).cast(),
    };
    let mut user = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut result = ptr::null_mut();
    let mut buf = vec![0u8; 16384];
    // The NSS name remains valid in buf through pam_end. Use the real UID, never $USER.
    unsafe {
        let uid = libc::getuid();
        if libc::getpwuid_r(
            uid,
            user.as_mut_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            &mut result,
        ) != 0
            || result.is_null()
            || (*result).pw_uid != uid
            || (*result).pw_name.is_null()
        {
            return None;
        }
        let name = CStr::from_ptr((*result).pw_name);
        let mut handle = ptr::null_mut();
        if name.is_empty() || pam_start(c"login".as_ptr(), name.as_ptr(), &conv, &mut handle) != 0 {
            return None;
        }
        let mut status = pam_authenticate(handle, PAM_DISALLOW_NULL_AUTHTOK);
        let prompted = attempt.prompted;
        attempt.password.clear();
        if status == 0 && prompted {
            status = pam_acct_mgmt(handle, 0);
        }
        let mut authenticated = ptr::null();
        let success = prompted
            && status == 0
            && pam_get_item(handle, PAM_USER, &mut authenticated) == 0
            && !authenticated.is_null()
            && CStr::from_ptr(authenticated.cast()) == name;
        if pam_end(handle, status) == 0 && success {
            Some(Verified(()))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_is_bounded_and_erased() {
        let mut value = Secret::new().unwrap();
        value.pop();
        assert!(!value.push('\0'));
        assert!(value.push('ø'));
        assert!(value.push('🧊'));
        value.pop();
        assert_eq!(value.size, 2);
        assert!(value.bytes[value.size..].iter().all(|&v| v == 0));
        for _ in 2..LIMIT {
            assert!(value.push('x'));
        }
        assert!(!value.push('a'));
        value.clear();
        assert!(value.bytes.iter().all(|&v| v == 0));
    }

    #[test]
    fn refuse_unexpected_or_repeated_prompts() {
        let mut attempt = Attempt {
            password: Secret::new().unwrap(),
            prompted: false,
        };
        let data = ptr::from_mut(&mut attempt).cast();
        let mut response = ptr::null_mut();
        let hidden = Message {
            kind: PAM_PROMPT_ECHO_OFF,
            text: ptr::null(),
        };
        let echoed = Message {
            kind: 2,
            text: ptr::null(),
        };
        let prompt = [ptr::from_ref(&hidden), ptr::from_ref(&hidden)];
        let invalid = [ptr::from_ref(&echoed)];
        unsafe {
            assert_eq!(
                respond(1, prompt.as_ptr(), &mut response, data),
                PAM_CONV_ERR
            );
            assert!(attempt.password.push('x'));
            assert_eq!(
                respond(2, prompt.as_ptr(), &mut response, data),
                PAM_CONV_ERR
            );
            assert_eq!(
                respond(1, invalid.as_ptr(), &mut response, data),
                PAM_CONV_ERR
            );
            assert!(response.is_null());
            assert_eq!(respond(1, prompt.as_ptr(), &mut response, data), 0);
            assert!(attempt.password.is_empty());
            assert!(attempt.prompted);
            libc::free((*response).answer.cast());
            libc::free(response.cast());
            response = ptr::null_mut();
            assert_eq!(
                respond(1, prompt.as_ptr(), &mut response, data),
                PAM_CONV_ERR
            );
        }
    }
}
