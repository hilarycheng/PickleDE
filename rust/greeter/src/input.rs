use super::*;
use layout::Control::*;
use xkbcommon::xkb::keysyms::*;
#[derive(Default)]
pub struct Edit {
    pub field: Option<Control>,
    pub cursor: usize,
    pub anchor: usize,
    clipboard: String,
    undo: Vec<String>,
    redo: Vec<String>,
}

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
        self.edit = Edit::default();
        self.error = "";
        self.bounce = None;
        self.expiry = None;
        self.dirty = true;
    }
    pub fn close(&mut self) {
        self.focus = match self.menu {
            Menu::Users => Password,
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
        if self.focus != k {
            self.edit.field = None;
        }
        self.focus = k;
        self.dirty = true;
        match k {
            Session if !self.sessions.is_empty() => {
                self.menu = Menu::Sessions;
                self.focus = Row(self.index)
            }
            Users if self.users.len() > 1 => {
                self.menu = Menu::Users;
                self.focus = Row(self
                    .users
                    .iter()
                    .position(|n| n == self.account())
                    .unwrap_or(0));
            }
            Row(i) if self.menu == Menu::Users => {
                self.reset();
                self.cfg["account"] = serde_json::json!(self.users[i]);
                self.close();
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
    pub fn key(&mut self, sym: u32, ch: Option<char>, ctrl: bool, shift: bool) {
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
        if self.menu == Menu::Users
            && let Row(i) = self.focus
            && matches!(sym, KEY_Up | KEY_Down)
        {
            let n = self.users.len();
            self.focus = Row((i + if sym == KEY_Up { n - 1 } else { 1 }) % n);
            return;
        }
        if matches!(self.focus, User | Password)
            && !matches!(
                sym,
                KEY_Tab | KEY_ISO_Left_Tab | KEY_Up | KEY_Down | KEY_Return | KEY_KP_Enter
            )
        {
            self.edit_key(sym, ch, ctrl, shift);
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
                self.edit.field = None;
                self.focus = keys[(i + if back { keys.len() - 1 } else { 1 }) % keys.len()];
            }
            KEY_Return | KEY_KP_Enter => match self.focus {
                Password => self.begin(),
                User => {
                    self.edit.field = None;
                    self.focus = Password;
                }
                k => self.activate(k),
            },
            KEY_space if !matches!(self.focus, Password | User) => self.activate(self.focus),
            _ => (),
        }
    }

    #[allow(non_upper_case_globals)]
    fn edit_key(&mut self, sym: u32, ch: Option<char>, ctrl: bool, shift: bool) {
        let public = self.focus == User;
        let s = if public {
            self.username.as_str()
        } else {
            self.secret.text()
        };
        let e = &mut self.edit;
        if e.field != Some(self.focus) || e.cursor > s.len() || e.anchor > s.len() {
            e.field = Some(self.focus);
            e.cursor = s.len();
            e.anchor = s.len();
        }
        let pos = e.cursor;
        let mut lo = pos.min(e.anchor);
        let mut hi = pos.max(e.anchor);
        let previous = || {
            let mut it = s[..pos].char_indices().rev().peekable();
            if !ctrl {
                return it.next().map_or(0, |x| x.0);
            }
            while it.peek().is_some_and(|(_, c)| !c.is_alphanumeric()) {
                it.next();
            }
            let mut i = 0;
            while let Some((n, c)) = it.next() {
                if !c.is_alphanumeric() {
                    break;
                }
                i = n;
            }
            i
        };
        let next = || {
            let mut it = s[pos..].char_indices().peekable();
            if !ctrl {
                return it.nth(1).map_or(s.len(), |x| pos + x.0);
            }
            while it.peek().is_some_and(|(_, c)| !c.is_alphanumeric()) {
                it.next();
            }
            while it.peek().is_some_and(|(_, c)| c.is_alphanumeric()) {
                it.next();
            }
            it.next().map_or(s.len(), |x| pos + x.0)
        };
        let key = if (65..=90).contains(&sym) {
            sym + 32
        } else {
            sym
        };
        let cut = (ctrl && key == KEY_x) || (shift && key == KEY_Delete);
        if ctrl && key == KEY_a {
            e.anchor = 0;
            e.cursor = s.len();
            return;
        }
        if cut || (ctrl && matches!(key, KEY_c | KEY_Insert)) {
            if !public || lo == hi {
                return;
            }
            e.clipboard = s[lo..hi].to_owned();
            if !cut {
                return;
            }
        }
        if ctrl && key == KEY_z {
            if public {
                let (from, to) = if shift {
                    (&mut e.redo, &mut e.undo)
                } else {
                    (&mut e.undo, &mut e.redo)
                };
                if let Some(value) = from.pop() {
                    to.push(std::mem::replace(&mut self.username, value));
                    e.cursor = self.username.len();
                    e.anchor = e.cursor;
                    self.secret.clear();
                }
            }
            return;
        }
        let mut bytes = [0; 4];
        let value: &str = match key {
            KEY_Home | KEY_End | KEY_Left | KEY_Right => {
                e.cursor = match key {
                    KEY_Home => 0,
                    KEY_End => s.len(),
                    KEY_Left if !shift && lo != hi => lo,
                    KEY_Right if !shift && lo != hi => hi,
                    KEY_Left => previous(),
                    _ => next(),
                };
                if !shift {
                    e.anchor = e.cursor;
                }
                return;
            }
            KEY_v if ctrl => &e.clipboard,
            KEY_Insert if shift => &e.clipboard,
            KEY_BackSpace => {
                if hi == lo {
                    lo = previous();
                }
                ""
            }
            KEY_Delete | KEY_x if cut => "",
            KEY_Delete => {
                if hi == lo {
                    hi = next();
                }
                ""
            }
            _ if !ctrl && ch.is_some_and(|c| !c.is_control()) => {
                ch.unwrap().encode_utf8(&mut bytes)
            }
            _ => return,
        };
        if s.len() - (hi - lo) + value.len() > if public { 64 } else { 512 } {
            return;
        }
        if public {
            if e.undo.len() >= 32 {
                e.undo.remove(0);
            }
            e.undo.push(self.username.clone());
            e.redo.clear();
            self.username.replace_range(lo..hi, value);
            self.secret.clear();
        } else {
            self.secret.replace(lo, hi, value);
        }
        e.cursor = lo + value.len();
        e.anchor = e.cursor;
        self.error = "";
        self.bounce = None;
        self.expiry = Some(Instant::now() + Duration::from_secs(30));
    }
}
