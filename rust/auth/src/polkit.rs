//! Minimal bindings to the installed libpolkit-agent and libpolkit-gobject runtime ABIs.
//! libpolkit handles D-Bus registration, policy, authentication and its own trusted helper.
use anyhow::{Result, bail, ensure};
use gio::ffi::{GAsyncReadyCallback, GAsyncResult, GCancellable};
use glib::{
    ffi::{GError, GList, GType, gboolean, gpointer},
    gobject_ffi as object,
    translate::{from_glib_full, from_glib_none},
};
use gtk::{gio, glib, prelude::*};
use std::{
    ffi::{CStr, CString, c_char},
    ptr::{null, null_mut},
};

type Object = *mut object::GObject;
type Text = *const c_char;

// Debian's runtime packages supply the versioned sonames without the development symlinks.
#[link(
    name = "libpolkit-agent-1.so.0",
    kind = "dylib",
    modifiers = "+verbatim"
)]
unsafe extern "C" {
    fn polkit_agent_listener_get_type() -> GType;
    fn polkit_agent_listener_register(
        listener: Object,
        flags: u32,
        subject: Object,
        path: Text,
        cancel: *mut GCancellable,
        error: *mut *mut GError,
    ) -> gpointer;
    fn polkit_agent_listener_unregister(handle: gpointer);
    fn polkit_agent_session_get_type() -> GType;
    fn polkit_agent_session_new(identity: Object, cookie: Text) -> Object;
    fn polkit_agent_session_initiate(session: Object);
    fn polkit_agent_session_response(session: Object, response: Text);
    fn polkit_agent_session_cancel(session: Object);
}

#[link(
    name = "libpolkit-gobject-1.so.0",
    kind = "dylib",
    modifiers = "+verbatim"
)]
unsafe extern "C" {
    fn polkit_unix_session_new_for_process_sync(
        pid: i32,
        cancel: *mut GCancellable,
        error: *mut *mut GError,
    ) -> Object;
    fn polkit_unix_user_get_type() -> GType;
    fn polkit_unix_user_get_uid(user: Object) -> i32;
    fn polkit_unix_user_get_name(user: Object) -> Text;
    fn polkit_error_quark() -> glib::ffi::GQuark;
}

type Begin = unsafe extern "C" fn(
    Object,
    Text,
    Text,
    Text,
    Object,
    Text,
    *mut GList,
    *mut GCancellable,
    GAsyncReadyCallback,
    gpointer,
);
type Finish = unsafe extern "C" fn(Object, *mut GAsyncResult, *mut *mut GError) -> gboolean;

// Only the public vfunc prefix of PolkitAgentListenerClass is written.
// GType allocates the complete parent size, including the reserved ABI slots.
#[repr(C)]
struct ListenerClass {
    parent: object::GObjectClass,
    start: Option<Begin>,
    finish: Option<Finish>,
}

unsafe extern "C" fn class_init(class: gpointer, _: gpointer) {
    unsafe {
        let class = class.cast::<ListenerClass>();
        (*class).start = Some(begin);
        (*class).finish = Some(finish);
    }
}

pub fn check() -> Result<object::GTypeQuery> {
    // GType metadata only. Never contact the authority in dependency checks.
    let mut info = object::GTypeQuery {
        type_: 0,
        type_name: null(),
        class_size: 0,
        instance_size: 0,
    };
    unsafe {
        object::g_type_query(polkit_agent_listener_get_type(), &mut info);
        ensure!(
            info.type_ != 0
                && info.class_size as usize >= size_of::<ListenerClass>()
                && info.instance_size as usize >= size_of::<object::GObject>()
                && polkit_agent_session_get_type() != 0
                && polkit_unix_user_get_type() != 0,
            "Unsupported polkit agent library"
        );
    }
    Ok(info)
}

pub struct Registration {
    handle: gpointer,
    _listener: glib::Object,
    _subject: glib::Object,
}

impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            polkit_agent_listener_unregister(self.handle);
        }
    }
}

fn release_error(error: *mut GError) {
    if !error.is_null() {
        unsafe {
            glib::ffi::g_error_free(error);
        }
    }
}

fn listener() -> Result<glib::Object> {
    let info = check()?;
    unsafe {
        let kind = object::g_type_register_static_simple(
            info.type_,
            c"PickleDEAuthenticationListener".as_ptr(),
            info.class_size,
            Some(class_init),
            info.instance_size,
            None,
            0,
        );
        ensure!(kind != 0, "Cannot create polkit listener class");
        let raw = object::g_object_new_with_properties(kind, 0, null_mut(), null());
        ensure!(!raw.is_null(), "Cannot create polkit listener");
        Ok(from_glib_full(raw))
    }
}

pub fn register() -> Result<Registration> {
    let listener = listener()?;
    unsafe {
        let mut error = null_mut();
        let subject =
            polkit_unix_session_new_for_process_sync(libc::getpid(), null_mut(), &mut error);
        if subject.is_null() {
            release_error(error);
            bail!("No login session available for authentication");
        }
        let subject: glib::Object = from_glib_full(subject);
        // Flags NONE keeps callbacks on the registering thread's GLib main context.
        let handle = polkit_agent_listener_register(
            listener.as_ptr(),
            0,
            subject.as_ptr(),
            c"/org/picklede/Authentication".as_ptr(),
            null_mut(),
            &mut error,
        );
        if handle.is_null() {
            release_error(error);
            bail!("Cannot register a polkit agent for this login");
        }
        Ok(Registration {
            handle,
            _listener: listener,
            _subject: subject,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Authorized,
    Denied,
    Cancelled,
}

// Keep one GTask for the whole interaction. GLib dispatches its callback back to the original context.
pub struct Reply(Option<glib::Object>);
impl Reply {
    pub fn complete(&mut self, outcome: Outcome) {
        let Some(task) = self.0.take() else { return };
        unsafe {
            let task = task.as_ptr().cast::<gio::ffi::GTask>();
            match outcome {
                Outcome::Authorized => gio::ffi::g_task_return_boolean(task, 1),
                Outcome::Denied | Outcome::Cancelled => {
                    let cancelled = outcome == Outcome::Cancelled;
                    let message = if cancelled {
                        c"Authentication cancelled"
                    } else {
                        c"Authentication failed"
                    };
                    let error = glib::ffi::g_error_new_literal(
                        polkit_error_quark(),
                        i32::from(cancelled),
                        message.as_ptr(),
                    );
                    gio::ffi::g_task_return_error(task, error);
                }
            }
        }
    }
}
impl Drop for Reply {
    fn drop(&mut self) {
        self.complete(Outcome::Cancelled);
    }
}

pub struct Account {
    pub name: String,
    uid: i32,
    identity: glib::Object,
}

pub struct Request {
    pub action: String,
    pub message: String,
    pub accounts: Vec<Account>,
    pub cancel: Option<gio::Cancellable>,
    cookie: CString,
}

unsafe fn label(ptr: Text) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

unsafe fn accounts(mut node: *mut GList) -> Vec<Account> {
    let mut users = Vec::new();
    let user_type = unsafe { polkit_unix_user_get_type() };
    while !node.is_null() {
        let identity = unsafe { (*node).data.cast::<object::GObject>() };
        node = unsafe { (*node).next };
        if identity.is_null()
            || unsafe { object::g_type_check_instance_is_a(identity.cast(), user_type) } == 0
        {
            continue;
        }
        let uid = unsafe { polkit_unix_user_get_uid(identity) };
        if uid < 0 || users.iter().any(|user: &Account| user.uid == uid) {
            continue;
        }
        let name = unsafe { label(polkit_unix_user_get_name(identity)) };
        if name.is_empty() {
            continue;
        }
        users.push(Account {
            name,
            uid,
            identity: unsafe { from_glib_none(identity) },
        });
    }
    let uid = unsafe { libc::getuid() };
    users.sort_by_key(|user| user.uid as u32 != uid);
    users
}

unsafe extern "C" fn begin(
    listener: Object,
    action: Text,
    message: Text,
    _icon: Text,
    _details: Object,
    cookie: Text,
    identities: *mut GList,
    cancellable: *mut GCancellable,
    callback: GAsyncReadyCallback,
    data: gpointer,
) {
    // The cancellable is handled explicitly so cancellation is reported in the polkit error domain.
    let task = unsafe { gio::ffi::g_task_new(listener, null_mut(), callback, data) };
    let reply = Reply(Some(unsafe {
        from_glib_full(task.cast::<object::GObject>())
    }));
    if cookie.is_null() || action.is_null() || identities.is_null() {
        return;
    }
    let cancel: Option<gio::Cancellable> = unsafe { from_glib_none(cancellable) };
    if cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
        return;
    }
    let accounts = unsafe { accounts(identities) };
    if accounts.is_empty() {
        return;
    }
    let request = Request {
        action: unsafe { label(action) },
        message: unsafe { label(message) },
        accounts,
        cancel,
        cookie: unsafe { CStr::from_ptr(cookie) }.to_owned(),
    };
    crate::begin(request, reply);
}

unsafe extern "C" fn finish(
    listener: Object,
    result: *mut GAsyncResult,
    error: *mut *mut GError,
) -> gboolean {
    if result.is_null() || unsafe { gio::ffi::g_task_is_valid(result.cast(), listener.cast()) } == 0
    {
        return 0;
    }
    unsafe { gio::ffi::g_task_propagate_boolean(result.cast(), error) }
}

#[derive(Clone)]
pub struct Session(glib::Object);
impl Session {
    pub fn new(request: &Request, index: usize) -> Option<Self> {
        let account = request.accounts.get(index)?;
        let raw =
            unsafe { polkit_agent_session_new(account.identity.as_ptr(), request.cookie.as_ptr()) };
        if raw.is_null() {
            None
        } else {
            Some(Self(unsafe { from_glib_full(raw) }))
        }
    }
    pub fn object(&self) -> &glib::Object {
        &self.0
    }
    pub fn start(&self) {
        unsafe {
            polkit_agent_session_initiate(self.0.as_ptr());
        }
    }
    pub fn cancel(&self) {
        unsafe {
            polkit_agent_session_cancel(self.0.as_ptr());
        }
    }
    pub fn answer(&self, entry: &gtk::PasswordEntry) {
        // Borrow GTK's protected entry buffer only during the synchronous libpolkit call.
        // No Rust String, clipboard, environment variable, argument or log contains a response.
        unsafe {
            let text = gtk::ffi::gtk_editable_get_text(entry.as_ptr().cast());
            polkit_agent_session_response(self.0.as_ptr(), text);
        }
        entry.set_text("");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_listener_rejects_an_empty_request_without_registering() {
        // Exercise the class ABI and a local GTask only. No identities, cookie or system bus.
        unsafe extern "C" fn done(source: Object, result: *mut GAsyncResult, data: gpointer) {
            unsafe {
                let mut error = null_mut();
                let ok = finish(source, result, &mut error);
                *data.cast::<bool>() = ok == 0
                    && !error.is_null()
                    && (*error).domain == polkit_error_quark()
                    && (*error).code == 1;
                release_error(error);
            }
        }
        let context = glib::MainContext::new();
        context
            .with_thread_default(|| unsafe {
                let listener = listener().unwrap();
                let class = (*listener.as_ptr())
                    .g_type_instance
                    .g_class
                    .cast::<ListenerClass>();
                assert_eq!((*class).finish.unwrap() as usize, finish as Finish as usize);
                let mut cancelled = false;
                (*class).start.unwrap()(
                    listener.as_ptr(),
                    null(),
                    null(),
                    null(),
                    null_mut(),
                    null(),
                    null_mut(),
                    null_mut(),
                    Some(done),
                    std::ptr::addr_of_mut!(cancelled).cast(),
                );
                while context.pending() {
                    context.iteration(false);
                }
                assert!(cancelled);
            })
            .unwrap();
    }
    #[test]
    fn local_tasks_complete_once_and_default_to_cancellation() {
        for result in [Some(Outcome::Authorized), Some(Outcome::Denied), None] {
            unsafe {
                // This is a local GLib callback test. No agent or authentication session is created.
                let task = gio::ffi::g_task_new(null_mut(), null_mut(), None, null_mut());
                let mut reply = Reply(Some(from_glib_none(task.cast::<object::GObject>())));
                if let Some(result) = result {
                    reply.complete(result);
                    reply.complete(Outcome::Cancelled);
                }
                drop(reply);
                let mut error = null_mut();
                let ok = gio::ffi::g_task_propagate_boolean(task, &mut error);
                assert_eq!(ok != 0, result == Some(Outcome::Authorized));
                if !error.is_null() {
                    assert_eq!((*error).domain, polkit_error_quark());
                    assert_eq!((*error).code, i32::from(result.is_none()));
                    release_error(error);
                }
                object::g_object_unref(task.cast());
            }
        }
    }
}
