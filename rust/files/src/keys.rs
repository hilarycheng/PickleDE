use super::*;

#[derive(Clone, Copy)]
pub enum Action {
    Back,
    Forward,
    Up,
    Home,
    Address,
    Refresh,
    Search,
    Hidden,
    Details,
    Order(Sort),
    Icons,
    Split,
    Switch,
    ZoomIn,
    ZoomOut,
    NewTab,
    Close,
    NextTab,
    PrevTab,
    Sidebar,
    Preview,
    Open,
    OpenWith,
    Compare,
    Properties,
    Terminal,
    CopyPath,
    Menu,
    Compress,
    Extract,
    CopyFiles,
    CutFiles,
    Paste,
    Create,
    Rename,
    Trash,
    Restore,
    Delete,
}

impl Pane {
    pub fn perform(self: &Rc<Self>, action: Action) {
        use Action::*;
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        if owner.work.borrow().is_some() {
            return;
        }
        if !self.ready()
            && matches!(
                action,
                Create
                    | Rename
                    | Trash
                    | Restore
                    | Delete
                    | CopyFiles
                    | CutFiles
                    | Paste
                    | Compress
                    | Extract
            )
        {
            return;
        }
        match action {
            Open => self.open(self.selection.selection().minimum()),
            OpenWith => self.open_with(),
            Compare => self.compare(),
            Properties => self.properties(),
            Terminal => self.terminal(),
            CopyPath => self.copy_path(),
            Menu => owner.actions.popup(),
            Compress => self.archive(false),
            Extract => self.archive(true),
            CopyFiles => self.copy_selection(false),
            CutFiles => self.copy_selection(true),
            Paste => self.paste(),
            Create => self.choose_name(true),
            Rename => self.choose_name(false),
            Trash => self.remove_selected(false),
            Restore => self.restore(),
            Delete => self.remove_selected(true),
            Back => self.travel(Travel::Back),
            Forward => self.travel(Travel::Forward),
            Up => self.travel(Travel::Visit),
            Home => self.visit(gio::File::for_path(glib::home_dir())),
            Address => self.edit_path(),
            Refresh => self.reload(),
            Search => self.find(),
            Hidden => self.set_view(View {
                hidden: !self.view.get().hidden,
                ..self.view.get()
            }),
            Order(sort) => {
                let mut view = self.view.get();
                view.reverse = sort == view.sort && !view.reverse;
                view.sort = sort;
                self.set_view(view);
            }
            Details | Icons => self.set_view(View {
                icons: matches!(action, Icons),
                ..self.view.get()
            }),
            Split => owner.split(),
            Switch => {
                if let Some(tab) = owner.tab()
                    && tab.second.borrow().is_some()
                {
                    tab.right.set(!tab.right.get());
                    tab.current().focus();
                    owner.update();
                }
            }
            ZoomIn | ZoomOut => self.zoom(matches!(action, ZoomIn)),
            NewTab => owner.open_tab(self.folder.borrow().clone()),
            Close => {
                if let Some(n) = owner.book.current_page() {
                    owner.close(n)
                }
            }
            NextTab | PrevTab => {
                if let Some(n) = owner.book.current_page() {
                    let len = owner.book.n_pages();
                    let step = if matches!(action, NextTab) {
                        1
                    } else {
                        len - 1
                    };
                    owner.book.set_current_page(Some((n + step) % len));
                }
            }
            Sidebar => {
                owner.automatic_sidebar.set(false);
                owner.sidebar.set_visible(!owner.sidebar.is_visible());
            }
            Preview => self.preview(),
        }
    }

    fn key(self: &Rc<Self>, key: gdk::Key, mods: gdk::ModifierType) -> bool {
        use Action::*;
        use gdk::{Key as K, ModifierType as M};
        let ctrl = mods.contains(M::CONTROL_MASK);
        let shift = mods.contains(M::SHIFT_MASK);
        let alt = mods.contains(M::ALT_MASK);
        if mods.intersects(M::SUPER_MASK | M::META_MASK) {
            return false;
        }
        if self
            .owner
            .upgrade()
            .and_then(|owner| gtk::prelude::GtkWindowExt::focus(&owner.window))
            .and_then(|w| w.ancestor(gtk::Popover::static_type()))
            .is_some()
        {
            return false;
        }
        let editing = if let Some(owner) = self.owner.upgrade() {
            gtk::prelude::GtkWindowExt::focus(&owner.window)
                .is_some_and(|w| w.is_ancestor(&self.address) || w.is_ancestor(&self.search))
        } else {
            return false;
        };
        let action = match (ctrl, alt, shift, key.to_lower()) {
            (false, false, false, K::Escape) => return self.cancel_entry(),
            (true, false, false, K::l) | (false, true, false, K::d) => Address,
            (true, false, false, K::f) => Search,
            (true, false, false, K::t) => NewTab,
            (true, false, false, K::w) => Close,
            (true, false, false, K::Tab | K::Page_Down) => NextTab,
            (true, false, true, K::ISO_Left_Tab | K::Tab) | (true, false, false, K::Page_Up) => {
                PrevTab
            }
            (false, true, false, K::Left) => Back,
            (false, true, false, K::Right) => Forward,
            (false, true, false, K::Up) => Up,
            (false, true, false, K::Home) => Home,
            (false, false, false, K::F5) | (true, false, false, K::r) => Refresh,
            _ if editing => return false,
            (false, true, false, K::Return | K::KP_Enter) => Properties,
            (true, false, true, K::c) => CopyPath,
            (true, false, true, K::r) => Restore,
            (true, false, true, K::t) => Terminal,
            (true, false, false, K::o) => OpenWith,
            (false, false, true, K::F10) | (false, false, false, K::Menu) => Menu,
            (true, false, false, K::c) => CopyFiles,
            (true, false, false, K::x) => CutFiles,
            (true, false, false, K::v) => Paste,
            (true, false, true, K::n) => Create,
            (false, false, false, K::F2) => Rename,
            (false, false, false, K::Delete | K::KP_Delete) => Trash,
            (false, false, true, K::Delete | K::KP_Delete) => Delete,
            (false, false, false, K::Return | K::KP_Enter) => {
                let on_list = self
                    .owner
                    .upgrade()
                    .and_then(|owner| gtk::prelude::GtkWindowExt::focus(&owner.window))
                    .is_some_and(|widget| widget.is_ancestor(&self.scroll));
                let selected = self.selection.selection();
                if !on_list || selected.size() != 1 {
                    return false;
                }
                self.open(selected.minimum());
                return true;
            }
            (true, false, false, K::a) => {
                self.selection.select_all();
                return true;
            }
            (false, false, false, K::BackSpace) => Back,
            (false, false, false, K::F3) => Split,
            (false, false, false, K::F6) => Switch,
            (false, false, false, K::space) => Preview,
            (true, false, false, K::h) => Hidden,
            (true, false, false, K::_1) => Details,
            (true, false, false, K::_2) => Icons,
            (true, false, _, K::plus | K::equal | K::KP_Add) => ZoomIn,
            (true, false, false, K::minus | K::KP_Subtract) => ZoomOut,
            _ => return false,
        };
        self.perform(action);
        true
    }
}

impl Browser {
    pub fn tool(
        self: &Rc<Self>,
        bar: &gtk::Box,
        icon: &str,
        label: &str,
        action: Action,
    ) -> gtk::Button {
        let widget = button(icon, label);
        let weak = Rc::downgrade(self);
        widget.connect_clicked(move |_| {
            if let Some(owner) = weak.upgrade()
                && let Some(pane) = owner.pane()
            {
                pane.perform(action)
            }
        });
        bar.append(&widget);
        widget
    }

    pub fn commands(self: &Rc<Self>, bar: &gtk::Box, width: &gtk::Adjustment) {
        use Action::*;
        self.tool(
            bar,
            "sidebar-show-symbolic",
            "Show or hide Quick Access",
            Sidebar,
        );
        self.tool(bar, "tab-new-symbolic", "New tab   Ctrl + T", NewTab);
        bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        self.tool(
            bar,
            "folder-new-symbolic",
            "New folder   Ctrl + Shift + N",
            Create,
        );
        let edits = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        pane::show_above(width, &edits, 620);
        bar.append(&edits);
        self.tool(&edits, "document-edit-symbolic", "Rename   F2", Rename);
        self.tool(
            &edits,
            "user-trash-symbolic",
            "Move to Trash   Delete",
            Trash,
        );
        edits.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        self.tool(&edits, "edit-cut-symbolic", "Cut   Ctrl + X", CutFiles);
        self.tool(&edits, "edit-copy-symbolic", "Copy   Ctrl + C", CopyFiles);
        self.tool(&edits, "edit-paste-symbolic", "Paste   Ctrl + V", Paste);
        let space = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        space.set_hexpand(true);
        bar.append(&space);
        let views = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        pane::show_above(width, &views, 416);
        bar.append(&views);
        self.tool(&views, "view-list-symbolic", "Details   Ctrl + 1", Details);
        self.tool(&views, "view-grid-symbolic", "Icons   Ctrl + 2", Icons);
        let split = self.tool(
            bar,
            "view-dual-symbolic",
            "Dual Pane (F3)   ·   Switch panes (F6)\nDrag to copy. To move, use Cut and Paste.",
            Split,
        );
        let contents = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        contents.append(&gtk::Image::from_icon_name("view-dual-symbolic"));
        let caption = gtk::Label::new(Some("Dual Pane"));
        pane::show_above(width, &caption, 720);
        contents.append(&caption);
        split.set_child(Some(&contents));
        self.tool(
            bar,
            "view-reveal-symbolic",
            "Show hidden files   Ctrl + H",
            Hidden,
        );

        self.menu(bar);
        let close = button("window-close-symbolic", "Close window");
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(owner) = weak.upgrade() {
                owner.window.close()
            }
        });
        bar.append(&close);

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, mods| {
            if let Some(owner) = weak.upgrade()
                && let Some(pane) = owner.pane()
                && pane.key(key, mods)
            {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.window.add_controller(keys);
    }
}
