use super::*;
use glib::variant::ObjectPath;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const NAME: &str = "org.freedesktop.Accounts";
const USER: &str = "org.freedesktop.Accounts.User";
const ROOT: &str = "/org/freedesktop/Accounts";

#[derive(Clone)]
struct Record {
    id: u64,
    login: &'static str,
    name: Rc<RefCell<String>>,
    admin: Rc<Cell<bool>>,
    locked: Rc<Cell<bool>>,
    local: bool,
}
impl Record {
    fn new(id: u64, login: &'static str, admin: bool) -> Self {
        Self {
            id,
            login,
            name: Rc::new(RefCell::new(login.to_owned())),
            admin: Rc::new(Cell::new(admin)),
            locked: Rc::default(),
            local: true,
        }
    }
    fn path(&self) -> ObjectPath {
        ObjectPath::try_from(format!("{ROOT}/User{}", self.id)).unwrap()
    }
    fn props(&self) -> services::Properties {
        services::Properties::from([
            ("Uid".into(), self.id.to_variant()),
            ("UserName".into(), self.login.to_variant()),
            ("RealName".into(), self.name.borrow().as_str().to_variant()),
            ("LocalAccount".into(), self.local.to_variant()),
            ("SystemAccount".into(), false.to_variant()),
            ("Locked".into(), self.locked.get().to_variant()),
            (
                "AccountType".into(),
                i32::from(self.admin.get()).to_variant(),
            ),
            ("PasswordMode".into(), 0i32.to_variant()),
        ])
    }
}

#[test]
#[ignore = "Requires the disposable AccountsService bus and fake users"]
fn local_accounts() {
    let (_app, bus, ui, win) = providers::session("Users");
    let press = |id: &str| find::<gtk::Button>(&win, id).emit_clicked();
    let visible = |id: &str| child(win.upcast_ref(), id).is_some_and(|w| w.is_sensitive());
    let message = || find::<gtk::Label>(&win, "settings-message").text();
    wait_until(|| visible("users-unavailable"));
    claim(&bus, NAME);
    let info=gio::DBusNodeInfo::for_xml(r#"<node>
      <interface name="org.freedesktop.Accounts">
        <method name="ListCachedUsers"><arg type="ao" direction="out"/></method>
        <method name="FindUserById"><arg type="x" direction="in"/><arg type="o" direction="out"/></method>
        <method name="CreateUser"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="i" direction="in"/><arg type="o" direction="out"/></method>
      </interface>
      <interface name="org.freedesktop.Accounts.User">
        <method name="SetLocked"><arg type="b" direction="in"/></method>
        <method name="SetAccountType"><arg type="i" direction="in"/></method>
        <method name="SetRealName"><arg type="s" direction="in"/></method>
      </interface>
    </node>"#).unwrap();
    let me = Record::new(u64::from(unsafe { libc::getuid() }), "current", false);
    let guest = Record::new(9000001, "other", true);
    let mut remote = Record::new(9000002, "remote", false);
    remote.local = false;
    let new = Record::new(9000003, "fixture", false);
    let created = Rc::new(Cell::new(false));
    let denied = Rc::new(Cell::new(true));
    let manager = bus
        .register_object(ROOT, &info.lookup_interface(NAME).unwrap())
        .method_call(glib::clone!(
            #[strong]
            me,
            #[strong]
            guest,
            #[strong]
            remote,
            #[strong]
            new,
            #[strong]
            created,
            move |_, _, _, _, method, args, call| {
                match method {
                    "ListCachedUsers" => {
                        let mut paths = vec![guest.path(), remote.path()];
                        if created.get() {
                            paths.push(new.path());
                        }
                        call.return_value(Some(&(paths,).to_variant()));
                    }
                    "FindUserById" => {
                        assert_eq!(args.child_get::<i64>(0), me.id as i64);
                        call.return_value(Some(&(me.path(),).to_variant()));
                    }
                    "CreateUser" => {
                        assert_eq!(args.child_get::<String>(0), new.login);
                        assert_eq!(args.child_get::<i32>(2), 0);
                        *new.name.borrow_mut() = args.child_get::<String>(1);
                        created.set(true);
                        call.return_value(Some(&(new.path(),).to_variant()));
                    }
                    _ => panic!("unexpected account action"),
                }
            }
        ))
        .build()
        .unwrap();
    let mut registered = vec![manager];
    for item in [me.clone(), guest.clone(), remote, new] {
        let path = item.path();
        let data = item.clone();
        registered.push(properties(
            &bus,
            &path,
            USER,
            move || data.props(),
            |_, _| false,
        ));
        let guard = denied.clone();
        registered.push(
            bus.register_object(&path, &info.lookup_interface(USER).unwrap())
                .method_call(move |_, _, _, _, method, args, call| {
                    if guard.get() {
                        call.return_dbus_error(
                            "org.freedesktop.Accounts.Error.PermissionDenied",
                            "Denied",
                        );
                        return;
                    }
                    match method {
                        "SetRealName" => *item.name.borrow_mut() = args.child_get::<String>(0),
                        "SetLocked" => item.locked.set(args.child_get::<bool>(0)),
                        "SetAccountType" => item.admin.set(args.child_get::<i32>(0) == 1),
                        _ => panic!("unexpected local account action"),
                    }
                    call.return_value(None);
                })
                .build()
                .unwrap(),
        );
    }
    let ready = || visible("user-save-9000001");
    let confirm = || find::<gtk::CheckButton>(&win, "user-confirm-9000001").set_active(true);
    let save = || {
        find::<gtk::Entry>(&win, "user-name-9000001").set_text("新名稱");
        press("user-save-9000001");
    };
    press("users-refresh");
    wait_until(ready);
    assert!(visible(&format!("user-name-{}", me.id)));
    assert!(child(win.upcast_ref(), &format!("user-role-{}", me.id)).is_none());
    assert!(child(win.upcast_ref(), "user-name-9000002").is_none());
    confirm();
    assert!(!visible("user-access-9000001") && !visible("user-role-9000001"));
    save();
    wait_until(|| ready() && message().contains("permissions"));
    assert_eq!(&*guest.name.borrow(), "other");
    denied.set(false);
    me.admin.set(true);
    *guest.name.borrow_mut() = "External".into();
    save();
    wait_until(|| ready() && message().contains("changed"));
    assert_eq!(&*guest.name.borrow(), "External");
    save();
    wait_until(|| ready() && message().contains("updated"));
    assert_eq!(&*guest.name.borrow(), "新名稱");
    confirm();
    assert!(visible("user-role-9000001"));
    press("user-role-9000001");
    wait_until(|| ready() && !guest.admin.get());
    for locked in [true, false] {
        confirm();
        press("user-access-9000001");
        wait_until(|| ready() && guest.locked.get() == locked);
    }
    let create = |login: &str| {
        find::<gtk::Expander>(&win, "users-new").set_expanded(true);
        find::<gtk::Entry>(&win, "users-login").set_text(login);
        find::<gtk::Entry>(&win, "users-full").set_text("Private Fixture");
        press("users-create");
    };
    create("-invalid");
    wait_until(|| ready() && message().contains("valid"));
    assert!(!created.get());
    create("fixture");
    wait_until(|| visible("user-save-9000003") && message().contains("created"));
    assert!(created.get());
    ui.go("Desktop");
    win.close();
    pump();
    for id in registered {
        bus.unregister_object(id).unwrap();
    }
}
