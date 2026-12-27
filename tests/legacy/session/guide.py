"""On-demand GTK views for the first login and keyboard shortcuts."""
import json
import subprocess as sp
import sys

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Gdk, GdkPixbuf, Gio, GLib, Gtk

MEDIA_KEYS = {"xf86audioraisevolume": "Volume Up", "xf86audiolowervolume": "Volume Down", "xf86audiomute": "Mute"}
MODIFIERS = ("Super", "Ctrl", "Alt", "Shift")
FUNCTION_KEYS = tuple(f"f{i}" for i in range(1, 13))
KEYS = (
    *"abcdefghijklmnopqrstuvwxyz", *"0123456789", *FUNCTION_KEYS, *MEDIA_KEYS,
    "space", "tab", "return", "escape", "print", "left", "right", "up", "down",
    "home", "end", "backspace", "delete", "minus", "comma", "period", "slash",
)


def pretty(chord):
    names = {**MEDIA_KEYS, "return": "Enter", "escape": "Esc", "minus": "−", "comma": ",", "period": ".", "slash": "/"}
    return " + ".join(names.get(part, part.capitalize()) for part in chord.split("+"))


def inventory(ctl):
    data = json.loads(ctl("shortcuts"))
    if not isinstance(data, dict) or not all(isinstance(data.get(k), list) for k in ("actions", "reserved", "system")):
        raise ValueError("Keyboard shortcuts are unavailable in this session.")
    return data


def conflict(data, changes, source, target):
    if target == source:
        return ""
    if not target.startswith(("Super+", "Ctrl+", "Alt+")) and target.split("+")[-1] not in (*FUNCTION_KEYS, *MEDIA_KEYS, "print"):
        return "Add Super, Ctrl or Alt to keep normal typing available."
    if target in data["system"]:
        return "GNOME already uses this shortcut."
    for item in data["actions"]:
        key = item["key"]
        if key != source and target in (key, changes.get(key)):
            return f"Already assigned to {item['title']}. Choose another shortcut."
    if target in data["reserved"]:
        return "This shortcut belongs to the desktop or your current profile."
    return ""


def label(value, style=None, **options):
    widget = Gtk.Label(label=value, xalign=0, **options)
    if style:
        widget.add_css_class(style)
    return widget


def keyboard_editor(area, opts, ctl, status, update_summary):
    """Keep edits local until the surrounding Settings window applies them."""
    data = inventory(ctl)
    changes = dict(opts.get("keyboard_shortcuts", {}))
    pages = Gtk.Stack(hhomogeneous=False, vhomogeneous=False)
    area.append(pages)
    listing = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    pages.add_named(listing, "list")
    toolbar = Gtk.Box(spacing=8)
    search = Gtk.SearchEntry(placeholder_text="Search actions or keys", hexpand=True)
    search.set_name("shortcut-search")
    reset = Gtk.Button(label="Restore defaults", tooltip_text="Restore every PickleDE keyboard shortcut")
    reset.set_name("shortcut-reset-all")
    toolbar.append(search)
    toolbar.append(reset)
    listing.append(toolbar)
    groups = {}
    controls = {}
    missing = label("", "dim-label", wrap=True)
    listing.append(missing)
    empty = label("No matching shortcuts.", "dim-label")
    listing.append(empty)
    editor = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)
    editor.add_css_class("pref-row")
    pages.add_named(editor, "edit")
    title = label("", "heading", wrap=True)
    editor.append(title)
    original = label("", "dim-label", wrap=True)
    editor.append(original)
    editor.append(label("Choose the modifiers and a key.", wrap=True))
    modifiers = Gtk.Box(spacing=6)
    buttons = {}
    for name in MODIFIERS:
        toggle = Gtk.ToggleButton(label=name)
        toggle.set_name("shortcut-" + name.lower())
        buttons[name] = toggle
        modifiers.append(toggle)
    editor.append(modifiers)
    key_row = Gtk.Box(spacing=12)
    key = Gtk.DropDown.new_from_strings([pretty(symbol) for symbol in KEYS])
    key.set_name("shortcut-key")
    key.update_property([Gtk.AccessibleProperty.LABEL], ["Key"])
    key_row.append(key)
    preview = label("", "key-preview", hexpand=True, wrap=True)
    key_row.append(preview)
    editor.append(key_row)
    feedback = label("", "dim-label", wrap=True)
    feedback.set_name("shortcut-feedback")
    editor.append(feedback)
    actions = Gtk.Box(spacing=8)
    cancel = Gtk.Button(label="Cancel")
    default = Gtk.Button(label="Use default")
    use = Gtk.Button(label="Use shortcut")
    use.set_name("shortcut-use")
    use.add_css_class("suggested-action")
    actions.append(default)
    actions.append(Gtk.Box(hexpand=True))
    actions.append(cancel)
    actions.append(use)
    editor.append(actions)
    editing = None

    def search_text(value):
        return "".join(value.casefold().replace("+", "").split())

    def refresh(*_):
        term = search_text(search.get_text())
        any_match = False
        for _, (header, box) in groups.items():
            header.set_visible(False)
            box.set_visible(False)
        for item in data["actions"]:
            source = item["key"]
            row, button, badge = controls[source]
            current = changes.get(source, source)
            button.set_label(pretty(current))
            button.set_tooltip_text("Edit " + item["title"])
            system = source in data["system"] or current in data["system"]
            button.set_sensitive(not system or source in changes)
            badge.set_label("GNOME override" if system else "Changed" if source in changes else "")
            badge.set_visible(bool(badge.get_label()))
            match = any(term in search_text(field)
                        for field in (item["title"], item["group"], pretty(current), current))
            row.set_visible(match)
            if match:
                any_match = True
                for widget in groups[item["group"]]:
                    widget.set_visible(True)
        empty.set_visible(not any_match)
        reset.set_sensitive(bool(changes))
        unknown = changes.keys() - controls.keys()
        missing.set_visible(bool(unknown))
        if unknown:
            missing.set_text("Some shortcuts no longer match this profile. Restore defaults to clear those changes.")
        update_summary(changes)

    def changed():
        refresh()
        status.set_text("Press Apply to save keyboard shortcuts.")

    def restore(*_):
        changes.clear()
        changed()

    def selected():
        return "+".join([name for name, toggle in buttons.items() if toggle.get_active()] + [KEYS[key.get_selected()]])

    def check(*_):
        if not editing:
            return
        target = selected()
        reason = conflict(data, changes, editing, target)
        if editing in data["system"] and target != editing:
            reason = "GNOME controls this action. You can restore its default here."
        use.set_sensitive(not reason)
        preview.set_text(pretty(target))
        feedback.set_text(reason or "Available")
        feedback.set_opacity(1.0 if reason else 0.82)

    def edit(_, item):
        nonlocal editing
        editing = item["key"]
        current = changes.get(editing, editing).split("+")
        title.set_text(item["title"])
        original.set_text("Default   " + pretty(editing))
        for name, toggle in buttons.items():
            toggle.set_active(name in current[:-1])
        key.set_selected(KEYS.index(current[-1]) if current[-1] in KEYS else KEYS.index(editing.split("+")[-1]))
        check()
        pages.set_visible_child_name("edit")
        buttons["Super"].grab_focus()

    def leave(*_):
        nonlocal editing
        editing = None
        pages.set_visible_child_name("list")
        search.grab_focus()

    def choose(_, restore_one=False):
        if not restore_one and not use.get_sensitive():
            return
        target = editing if restore_one else selected()
        if target == editing:
            changes.pop(editing, None)
        else:
            changes[editing] = target
        leave()
        changed()

    for item in data["actions"]:
        group, source = item["group"], item["key"]
        if group not in groups:
            header = label(group, "heading", margin_top=4)
            box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
            box.add_css_class("key-group")
            groups[group] = header, box
            listing.append(header)
            listing.append(box)
        line = Gtk.Box(spacing=8)
        line.append(label(item["title"], hexpand=True, wrap=True))
        badge = label("", "dim-label")
        line.append(badge)
        shortcut = Gtk.Button()
        shortcut.set_name("binding-" + source)
        shortcut.add_css_class("editor-link")
        shortcut.connect("clicked", edit, item)
        line.append(shortcut)
        groups[group][1].append(line)
        controls[source] = line, shortcut, badge

    reset.connect("clicked", restore)
    search.connect("search-changed", refresh)
    for toggle in buttons.values():
        toggle.connect("toggled", check)
    key.connect("notify::selected", check)
    cancel.connect("clicked", leave)
    default.connect("clicked", choose, True)
    use.connect("clicked", choose)
    refresh()

    def collect(new):
        if editing:
            raise ValueError("Choose Use shortcut or Cancel before applying changes.")
        if changes:
            if changes != opts.get("keyboard_shortcuts", {}):
                current = inventory(ctl)
                active = {row["key"] for row in current["actions"]}
                for source, target in changes.items():
                    if source not in active:
                        raise ValueError("The shortcut profile changed. Reopen Settings or restore defaults.")
                    if source in current["system"] and opts.get("keyboard_shortcuts", {}).get(source) != target:
                        raise ValueError("GNOME now controls this shortcut. Reopen Settings to review it.")
                    reason = conflict(current, changes, source, target)
                    if reason:
                        raise ValueError(reason)
            new["keyboard_shortcuts"] = changes.copy()
        else:
            new.pop("keyboard_shortcuts", None)

    return collect


def illustration(page, colors, scale):
    """Size each diagram for this display without retaining oversized textures."""
    base, ink, accent, surface = ("#" + c for c in colors)
    svg = [f'<svg xmlns="http://www.w3.org/2000/svg" width="640" height="680" viewBox="0 0 320 340">']

    def box(x, y, w, h, radius, color, opacity=1):
        svg.append(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{radius}" '
                   f'fill="{color}" opacity="{opacity}"/>')

    def path(line, color, width, opacity=1):
        svg.append(f'<path d="{line}" fill="none" stroke="{color}" stroke-width="{width}" '
                   f'stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}"/>')

    box(0, 0, 320, 340, 22, surface)
    for i in range(4):
        radius = 80 + 32 * i
        svg.append(f'<circle cx="270" cy="22" r="{radius}" fill="none" stroke="{accent}" opacity=".13"/>')
    box(27, 61, 266, 220, 14, base, .28)
    box(27, 53, 266, 220, 14, base)
    box(41, 66, 238, 23, 7, ink, .075)
    box(48, 73, 28, 9, 4, accent)
    for i in range(3):
        box(83 + 10 * i, 74, 6, 6, 3, ink, .52)
    box(148, 75, 24, 4, 2, ink, .6)
    for i in range(3):
        box(242 + 11 * i, 74, 7, 7, 3, ink, .74)
    if page == 0:
        box(61, 113, 198, 134, 11, ink, .08)
        box(73, 126, 174, 28, 7, base)
        svg.append(f'<circle cx="88" cy="139" r="5" fill="none" stroke="{accent}" stroke-width="2"/>')
        path("M92 143l4 4", accent, 2)
        path("M106 135v10", accent, 1.6)
        for i, length in enumerate((70, 90, 53)):
            y = 163 + 23 * i
            if i == 0:
                box(73, y, 174, 23, 5, accent, .2)
            box(80, y + 5, 12, 12, 3, accent if not i else ink, 1 if not i else .5)
            box(102, y + 9, length, 4, 2, ink, .8 if not i else .36)
        path("M227 170v7h-9m3-3-3 3 3 3", accent, 1.8)
    elif page == 1:
        for x, y, w, h, active in [(41, 102, 129, 156, True), (179, 102, 100, 73, False),
                                    (179, 184, 100, 74, False)]:
            box(x, y, w, h, 8, accent if active else ink, .16 if active else .08)
            box(x + 8, y + 10, 7, 7, 3, accent if active else ink, 1 if active else .6)
            box(x + 21, y + 12, 27, 3, 1, ink, .45)
            box(x + 9, y + 26, w - 18, 1, 0, ink, .14)
        for i, length in enumerate((59, 80, 64, 93, 35, 77)):
            box(56, 151 + i * 13, length, 4, 2, accent if i in (0, 4) else ink, .72 if i in (0, 4) else .21)
        path("M193 157l16-10 14 5 23-16 16 9", accent, 2.5)
        for i in range(3):
            box(191 + i * 27, 222, 21, 18, 4, ink, .27)
    else:
        for i, width in enumerate((202, 173, 205)):
            y = 113 + i * 48
            box(54, y, 212, 39, 7, ink, .08)
            box(65, y + 14, 11, 11, 4, accent if i == 1 else ink, .72)
            box(85, y + 17, width - 137, 5, 2, ink, .57)
            for j in range(2):
                x = 205 + 26 * j
                box(x, y + 9, 21, 21, 5, accent if i == 1 else ink, .94 if i == 1 else .18)
                path(f"M{x+7} {y+19}h7m-3.5 -3.5v7", base if i == 1 else ink, 1.8)
    svg.append("</svg>")
    loader = GdkPixbuf.PixbufLoader.new_with_type("svg")
    loader.set_size(400 * scale, 425 * scale)
    loader.write("".join(svg).encode())
    loader.close()
    return Gdk.Texture.new_for_pixbuf(loader.get_pixbuf())


def welcome(ctl, colors, mark_complete, motion):
    app = Gtk.Application(application_id="org.picklede.Welcome", flags=Gio.ApplicationFlags.NON_UNIQUE)

    def build(application):
        win = Gtk.ApplicationWindow(application=application, title="Welcome to PickleDE",
                                    default_width=800, default_height=560)
        provider = Gtk.CssProvider()
        base, ink, accent, surface = ("#" + color for color in colors)
        provider.load_from_data(f"""
            window, headerbar {{ color: {ink}; background: {base}; }}
            window {{ font-family: 'Inter', 'Cantarell', sans-serif; font-size: 11pt; }}
            headerbar {{ min-height: 34px; box-shadow: none; border: none; padding: 0 10px; }}
            .brand {{ font-weight: 700; font-size: 1.03em; }}
            .kicker {{ color: {accent}; font-size: 0.8em; font-weight: 700; letter-spacing: 1.6px; }}
            .headline {{ font-size: 1.86em; font-weight: 750; }}
            .description {{ opacity: 0.8; }}
            .keychip {{ padding: 5px 9px; border-radius: 7px; background: {surface};
                         color: {ink}; font-weight: 650; font-size: 0.92em; }}
            .tour-row {{ padding: 7px 0; border-bottom: 1px solid alpha({ink},.09); }}
            button {{ color: {ink}; background: {surface}; padding: 9px 18px; border-radius: 9px;
                      border: none; box-shadow: none; font-weight: 600; }}
            button.flat {{ background: transparent; padding: 3px 12px; }}
            headerbar button {{ min-height: 22px; margin: 0; }}
            button:hover {{ background: alpha({accent},.18); }}
            button.suggested-action {{ background: {accent}; color: {base}; }}
            button.suggested-action:hover {{ background: mix({accent},{ink},.15); }}
            .step {{ background: alpha({ink},.18); border-radius: 4px; }}
            .step.active {{ background: {accent}; }}
        """.encode())
        Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), provider,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
        try:
            data = inventory(ctl)
        except (ValueError, OSError, sp.SubprocessError):
            data = {"actions": [], "system": []}
        keys = {item["key"]: item["current"] for item in data["actions"] if item["current"] not in data["system"]}
        tools = ("Click a CPU or RAM indicator on Waybar to open Task Manager."
                 if "Ctrl+Shift+escape" in keys else "You can restore the defaults at any time.")
        pages = [
            ("GET STARTED", "Welcome to PickleDE",
             "Type an app name in Fuzzel and press Enter to open it. Use Waybar to switch workspaces.",
             [("Open Fuzzel", "Super+p" if "Super+p" in keys else "Super+d"), ("Open a terminal", "Super+return"), ("Settings", "Super+Ctrl+space" if "Super+Ctrl+space" in keys else "Super+Alt+space")]),
            ("WINDOWS", "Arrange your windows",
             "Tiles share space automatically. Tabs show one window at a time. Floating windows move freely.",
             [("Toggle split" if "Super+b" in keys else "Horizontal tiles", "Super+e"), ("Tabs", "Super+w"), ("Toggle floating", "Super+Shift+space"),
              ("Fullscreen", "Super+f")]),
            ("SHORTCUTS", "Make it yours",
             "Choose your own keys in Settings. " + tools,
             [("Task Manager", "Ctrl+Shift+escape"), ("Find a window", "Super+tab"),
              ("Clipboard history", "Super+c"), ("Switch windows", "Alt+tab")]),
        ]
        header = Gtk.HeaderBar(show_title_buttons=False)
        header.set_title_widget(label("PickleDE", "brand"))
        skip = Gtk.Button(label="Skip", name="welcome-skip")
        skip.add_css_class("flat")
        header.pack_start(skip)
        close = Gtk.Button(icon_name="window-close-symbolic", tooltip_text="Close")
        close.add_css_class("flat")
        header.pack_end(close)
        win.set_titlebar(header)
        root = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12, margin_start=32, margin_end=32,
                       margin_top=8, margin_bottom=24)
        win.set_child(root)
        stack = Gtk.Stack(vexpand=True)
        if motion:
            stack.set_transition_type(Gtk.StackTransitionType.SLIDE_LEFT_RIGHT)
            stack.set_transition_duration(140)
        root.append(stack)
        pictures = []
        for index, (kicker, title, copy, shortcuts) in enumerate(pages):
            page = Gtk.Box(spacing=32)
            try:
                image = illustration(index, colors, min(2, win.get_scale_factor()))
                picture = Gtk.Picture(paintable=image, can_shrink=True)
                picture.set_content_fit(Gtk.ContentFit.CONTAIN)
                picture.set_valign(Gtk.Align.CENTER)
                picture.set_size_request(282, 300)
                page.append(picture)
                pictures.append(picture)
            except GLib.Error:
                pass
            info = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, valign=Gtk.Align.CENTER, spacing=9, hexpand=True)
            info.append(label(kicker, "kicker"))
            info.append(label(title, "headline", wrap=True))
            info.append(label(copy, "description", wrap=True, max_width_chars=43, margin_bottom=8))
            rows = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
            for action, original in shortcuts:
                if original not in keys:
                    continue
                row = Gtk.Box(spacing=6)
                row.add_css_class("tour-row")
                row.append(label(action, hexpand=True, wrap=True))
                row.append(label(pretty(keys[original]), "keychip", wrap=True))
                rows.append(row)
            info.append(rows)
            scroll = Gtk.ScrolledWindow(hexpand=True, hscrollbar_policy=Gtk.PolicyType.NEVER)
            scroll.set_child(info)
            page.append(scroll)
            stack.add_named(page, str(index))
        warning = label("", "description", wrap=True, visible=False)
        root.append(warning)
        footer = Gtk.Box(spacing=9)
        root.append(footer)
        dots = Gtk.Box(spacing=5, valign=Gtk.Align.CENTER)
        footer.append(dots)
        indicators = []
        for _ in pages:
            dot = Gtk.Box(height_request=6)
            dot.add_css_class("step")
            dots.append(dot)
            indicators.append(dot)
        number = label("", "description", hexpand=True, margin_start=4)
        footer.append(number)
        back = Gtk.Button(label="Back", name="welcome-back")
        back.add_css_class("flat")
        finish = Gtk.Button(label="Finish", name="welcome-finish")
        forward = Gtk.Button(name="welcome-next")
        forward.add_css_class("suggested-action")
        footer.append(back)
        footer.append(finish)
        footer.append(forward)
        current = 0

        def adapt(_, width, height):
            for picture in pictures:
                picture.set_visible(width >= 700 and height >= 460)
            number.set_visible(width >= 560)
            dots.set_visible(width >= 490)

        win.connect("realize", lambda w: w.get_surface().connect("layout", adapt))

        def show(index):
            nonlocal current
            current = index
            stack.set_visible_child_name(str(current))
            number.set_text(f"{current + 1} of {len(pages)}")
            final = current + 1 == len(pages)
            for i, dot in enumerate(indicators):
                dot.set_size_request(23 if i == current else 7, 6)
                if i == current:
                    dot.add_css_class("active")
                else:
                    dot.remove_css_class("active")
            skip.set_visible(not final)
            back.set_visible(current > 0)
            finish.set_visible(final)
            forward.set_label("Configure shortcuts" if final else "Next")
            forward.grab_focus()

        def complete(_, shortcuts=False):
            if shortcuts:
                try:
                    sp.Popen(["picklede-preferences", "--shortcuts"], close_fds=True)
                except OSError as error:
                    warning.set_text(str(error))
                    warning.set_visible(True)
                    return True
            try:
                mark_complete()
            except OSError as error:
                # A read-only home must never trap the user in the guide.
                print(f"Could not save welcome completion: {error}", file=sys.stderr)
            win.destroy()
            return True

        skip.connect("clicked", complete)
        close.connect("clicked", complete)
        finish.connect("clicked", complete)
        back.connect("clicked", lambda _: show(current - 1))
        forward.connect("clicked", lambda button: show(current + 1) if current + 1 < len(pages) else complete(button, True))
        win.connect("close-request", complete)
        show(0)
        win.set_default_widget(forward)
        win.present()

    app.connect("activate", build)
    return app.run(["picklede-preferences"])
