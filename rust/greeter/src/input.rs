use super::*;
use layout::Control::*;
use xkbcommon::xkb::keysyms::*;
impl App {
    pub fn account(&self) -> &str {
        self.cfg["account"].as_str().unwrap()
    }
    pub fn active(&self, k: Control) -> bool {
        match self.menu {
            Menu::None => !matches!(k, Row(_) | Confirm | Cancel),
            Menu::Confirm(_) => matches!(k, Confirm | Cancel),
            _ => matches!(k, Row(_)),
        }
    }
    pub fn reset(&mut self) {
        if let Some(mut t) = self.attempt.take() {
            t.cancel()
        }
        self.secret.clear();
        self.error = "";
        self.bounce = None;
        self.expiry = None;
        self.dirty = true;
    }
    pub fn close(&mut self) {
        self.focus = match self.menu {
            Menu::Sessions => Session,
            Menu::Power | Menu::Confirm(_) => Power,
            _ => self.focus,
        };
        self.menu = Menu::None;
        self.dirty = true;
    }
    fn begin(&mut self) {
        let user = if self.other {
            &self.username
        } else {
            self.account()
        }
        .to_owned();
        if !config::user(&user) {
            self.error = "Enter a valid username.";
            self.focus = User;
            return;
        }
        if self.secret.count() == 0 {
            self.focus = Password;
            self.error = "Enter your password.";
            return;
        }
        let Some(session) = self.sessions.get(self.index).cloned() else {
            self.error = "No supported session installed.";
            self.secret.clear();
            return;
        };
        let connect = || -> Result<_> {
            let (path, uid) = if let Some(root) = &self.root {
                (root.join("greetd.sock"), unsafe { libc::getuid() })
            } else {
                (std::env::var("GREETD_SOCK")?.into(), 0)
            };
            auth::Attempt::begin(UnixStream::connect(path)?, uid, &user, session)
        };
        match connect() {
            Ok(t) => {
                self.attempt = Some(t);
                self.error = "";
                self.expiry = None;
            }
            Err(_) => {
                self.reset();
                self.error = "Login service unavailable."
            }
        }
    }
    pub fn activate(&mut self, k: Control) {
        if self.attempt.is_some() || !self.active(k) {
            return;
        }
        self.focus = k;
        self.dirty = true;
        match k {
            Session if !self.sessions.is_empty() => {
                self.menu = Menu::Sessions;
                self.focus = Row(self.index)
            }
            Other => {
                self.reset();
                self.other = !self.other;
                self.username.clear();
                self.focus = if self.other { User } else { Password }
            }
            Login => self.begin(),
            Power => self.worker(Job::Power(None)),
            Radio => self.worker(Job::Radio(if self.playing { b'S' } else { b'P' })),
            Row(i) if self.menu == Menu::Sessions => {
                self.index = i;
                self.close();
                self.focus = Password;
            }
            Row(i) => {
                self.menu = Menu::Confirm(self.ops[i]);
                self.focus = Cancel;
            }
            Cancel => self.close(),
            Confirm => {
                if let Menu::Confirm(op) = self.menu {
                    self.close();
                    self.reset();
                    self.worker(Job::Power(Some(op)));
                }
            }
            _ => (),
        }
    }
    #[allow(non_upper_case_globals)]
    pub fn key(&mut self, sym: u32, ch: Option<char>, shift: bool) {
        self.dirty = true;
        if sym == KEY_Escape {
            self.pending_menu = false;
            if self.menu != Menu::None {
                self.close()
            } else {
                self.reset();
                if self.focus == User {
                    self.username.clear()
                }
            }
            return;
        }
        if self.attempt.is_some() {
            return;
        }
        match sym {
            KEY_Tab | KEY_ISO_Left_Tab | KEY_Up | KEY_Down | KEY_Left | KEY_Right => {
                let l = Layout::new(self);
                let keys: Vec<_> = l
                    .items
                    .iter()
                    .map(|(k, _)| *k)
                    .filter(|k| self.active(*k))
                    .collect();
                let i = keys
                    .iter()
                    .position(|k| *k == self.focus)
                    .unwrap_or_default();
                let back = shift || matches!(sym, KEY_ISO_Left_Tab | KEY_Up | KEY_Left);
                self.focus = keys[(i + if back { keys.len() - 1 } else { 1 }) % keys.len()];
            }
            KEY_Return | KEY_KP_Enter => match self.focus {
                Password => self.begin(),
                User => self.focus = Password,
                k => self.activate(k),
            },
            KEY_space if !matches!(self.focus, Password | User) => self.activate(self.focus),
            _ if matches!(self.focus, Password | User) => {
                if sym != KEY_BackSpace && ch.is_none_or(char::is_control) {
                    return;
                }
                self.error = "";
                self.bounce = None;
                self.expiry = Some(Instant::now() + Duration::from_secs(30));
                if self.focus == User {
                    self.secret.clear();
                    if sym == KEY_BackSpace {
                        self.username.pop();
                    } else if self.username.len() < 64 {
                        self.username.push(ch.unwrap())
                    }
                } else if sym == KEY_BackSpace {
                    self.secret.pop()
                } else {
                    self.secret.push(ch.unwrap())
                }
            }
            _ => (),
        }
    }
}
