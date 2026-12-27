// Loaded only by the Waybar process that uses PickleDE's managed profile.
#include <gtk/gtk.h>
#include <string.h>

// Keep only the last sixteen visible readings. No sampler, file access or timer.
static gboolean charts;
static guint dense_width;
typedef struct {
    guint8 values[16];
    guint count;
    guint width;
    gboolean ratio;
} Chart;

static void reading(GtkLabel *label, GParamSpec *spec, gpointer data) {
    (void)spec;
    Chart *chart = data;
    const gchar *text = gtk_label_get_text(label);
    while (*text && !g_ascii_isdigit(*text)) {
        if (*text == '%' || *text == '/')
            return;
        ++text;
    }
    if (!*text)
        return;
    gchar *end = NULL;
    double value = g_ascii_strtod(text, &end);
    if (chart->ratio) {
        if (*end != '/')
            return;
        double total = g_ascii_strtod(end + 1, &end);
        if (!(total > 0))
            return;
        value = value * 100 / total;
    } else if (*end != '%') {
        return;
    }
    if (!(value >= 0 && value <= 100))
        return;
    if (chart->count == G_N_ELEMENTS(chart->values)) {
        memmove(chart->values, chart->values + 1, sizeof(chart->values) - 1);
        chart->count--;
    }
    chart->values[chart->count++] = (guint8)(value + 0.5);
    gtk_widget_queue_draw(GTK_WIDGET(label));
}

// The IPC text keeps its bracket notation. Shade the active number for graphical panels.
static void workspace_label(GtkLabel *label, GParamSpec *spec, gpointer data) {
    (void)spec;
    (void)data;
    const gchar *text = gtk_label_get_text(label);
    const gchar *start = strchr(text, '[');
    const gchar *end = start ? strchr(start, ']') : NULL;
    PangoAttrList *attrs = pango_attr_list_new();
    if (start && end) {
        const gchar *positions[] = {start, end};
        for (guint i = 0; i < G_N_ELEMENTS(positions); i++) {
            PangoAttribute *bracket = pango_attr_foreground_alpha_new(1);
            bracket->start_index = positions[i] - text;
            bracket->end_index = bracket->start_index + 1;
            pango_attr_list_insert(attrs, bracket);
        }
        PangoAttribute *bold = pango_attr_weight_new(PANGO_WEIGHT_BOLD);
        bold->start_index = start - text + 1;
        bold->end_index = end - text;
        pango_attr_list_insert(attrs, bold);
    }
    gtk_label_set_attributes(label, attrs);
    pango_attr_list_unref(attrs);
}

// Use the current palette even when the user changes the panel independently.
static GdkRGBA detail_color(GtkWidget *widget) {
    GtkStyleContext *style = gtk_widget_get_style_context(widget);
    GdkRGBA ink, color;
    gtk_style_context_get_color(style, gtk_style_context_get_state(style), &ink);
    if (!gtk_style_context_lookup_color(style, "picklede_accent", &color))
        color = ink;
    const gchar *name = gtk_widget_get_name(widget);
    gboolean dark = ink.red * .30 + ink.green * .59 + ink.blue * .11 > .5;
    const gchar *tone = NULL;
    if (g_str_equal(name, "cpu") || g_str_equal(name, "custom-cpu_stats"))
        tone = dark ? "#69dcc3" : "#087362";
    if (g_str_equal(name, "memory") || g_str_equal(name, "custom-memory_info"))
        tone = dark ? "#b9aeff" : "#6552ad";
    if (tone) {
        GdkRGBA tint;
        gdk_rgba_parse(&tint, tone);
        color.red = tint.red * .86 + color.red * .14;
        color.green = tint.green * .86 + color.green * .14;
        color.blue = tint.blue * .86 + color.blue * .14;
    }
    return color;
}

static gboolean draw_mark(GtkWidget *widget, cairo_t *cr, gpointer data) {
    (void)data;
    const gchar *name = gtk_widget_get_name(widget);
    gboolean settings = g_str_equal(name, "custom-settings");
    gboolean power = g_str_equal(name, "custom-power");
    gboolean button = settings || power;
    int w = gtk_widget_get_allocated_width(widget);
    int h = gtk_widget_get_allocated_height(widget);
    GtkStyleContext *style = gtk_widget_get_style_context(widget);
    GdkRGBA color = detail_color(widget);
    cairo_save(cr);
    if (button) {
        // Keep the original label and accessible text for text and mixed modes.
        if (g_strcmp0(gtk_label_get_text(GTK_LABEL(widget)), settings ? "⚙" : "⏻")) {
            cairo_restore(cr);
            return FALSE;
        }
        GtkBorder gap;
        gtk_style_context_get_margin(style, gtk_style_context_get_state(style), &gap);
        int bw = MAX(1, w - gap.left - gap.right);
        int bh = MAX(1, h - gap.top - gap.bottom);
        gtk_render_background(style, cr, gap.left, gap.top, bw, bh);
        gtk_render_frame(style, cr, gap.left, gap.top, bw, bh);
        gtk_style_context_get_color(style, gtk_style_context_get_state(style), &color);
        int x, y, tw, th;
        pango_layout_get_pixel_size(gtk_label_get_layout(GTK_LABEL(widget)), &tw, &th);
        gtk_label_get_layout_offsets(GTK_LABEL(widget), &x, &y);
        double size = CLAMP(th * .85, 10, MAX(10, MIN(h - 2, w - 2)));
        cairo_translate(cr, x + tw * .5, h * .5);
        cairo_scale(cr, size / 16., size / 16.);
    } else {
        cairo_translate(cr, g_str_equal(name, "clock") ? 18 : 16, h * .5);
    }
    gdk_cairo_set_source_rgba(cr, &color);
    cairo_set_line_width(cr, 1.5);
    cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
    cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
    if (power) {
        cairo_arc(cr, 0, .5, 5.5, -.93, G_PI + .93);
        cairo_move_to(cr, 0, -6.5);
        cairo_line_to(cr, 0, -.5);
    } else if (settings) {
        cairo_arc(cr, 0, 0, 2, 0, 2 * G_PI);
        cairo_new_sub_path(cr);
        for (int i = 0; i < 6; i++) {
            cairo_line_to(cr, -1.1, -6.5);
            cairo_line_to(cr, 1.1, -6.5);
            cairo_line_to(cr, 1.65, -5);
            cairo_line_to(cr, 3.5, -3.95);
            cairo_rotate(cr, G_PI / 3);
        }
        cairo_close_path(cr);
    } else if (g_str_equal(name, "clock")) {
        cairo_arc(cr, 0, 0, 6, 0, 2 * G_PI);
        cairo_move_to(cr, 0, -3.4);
        cairo_line_to(cr, 0, 0);
        cairo_line_to(cr, 2.6, 1.5);
    } else if (g_str_equal(name, "cpu")) {
        cairo_rectangle(cr, -4.5, -4.5, 9, 9);
        cairo_rectangle(cr, -1.5, -1.5, 3, 3);
        for (int i = 0; i < 4; i++) {
            for (int x = -3; x <= 3; x += 3) {
                cairo_move_to(cr, x, -4.5);
                cairo_line_to(cr, x, -6.5);
            }
            cairo_rotate(cr, G_PI_2);
        }
    } else if (g_str_equal(name, "memory")) {
        cairo_rectangle(cr, -6.5, -4, 13, 7);
        for (int x = -3; x <= 3; x += 3) {
            cairo_move_to(cr, x, -1.5);
            cairo_line_to(cr, x, .5);
        }
        for (int x = -5; x <= 5; x += 2) {
            cairo_move_to(cr, x, 3);
            cairo_line_to(cr, x, 5);
        }
    } else {
        cairo_rectangle(cr, -6, -5, 12, 10);
        cairo_move_to(cr, -5, .5);
        cairo_line_to(cr, 5, .5);
        cairo_move_to(cr, 2, 2.7);
        cairo_line_to(cr, 3.4, 2.7);
    }
    cairo_stroke(cr);
    cairo_restore(cr);
    return button;
}

static gboolean draw_trend(GtkWidget *widget, cairo_t *cr, const Chart *chart) {
    GdkRGBA ink = detail_color(widget);
    double right = gtk_widget_get_allocated_width(widget) - (chart->width > 32 ? 10 : 5);
    double left = right - chart->width;
    double height = gtk_widget_get_allocated_height(widget);
    double bottom = height * .5 + 6;
    if (left < 0 || height < 14)
        return FALSE;
    cairo_save(cr);
    cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
    cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
    const guint8 current = chart->values[chart->count - 1];
    if (current >= 90)
        gdk_rgba_parse(&ink, ink.green > .55 ? "#ff8668" : "#ba351c");
    if (chart->count == 1) {
        // A single reading is a gauge. Never manufacture a history at login.
        cairo_set_line_width(cr, 3);
        cairo_set_source_rgba(cr, ink.red, ink.green, ink.blue, .18);
        cairo_move_to(cr, left, height / 2);
        cairo_line_to(cr, right, height / 2);
        cairo_stroke(cr);
        gdk_cairo_set_source_rgba(cr, &ink);
        cairo_move_to(cr, left, height / 2);
        cairo_line_to(cr, left + chart->width * current / 100., height / 2);
        cairo_stroke(cr);
    } else {
        double step = chart->width / (chart->count - 1.);
        double y = bottom - chart->values[0] * .12;
        cairo_move_to(cr, left, y);
        for (guint i = 1; i < chart->count; i++) {
            double x = left + i * step;
            double next = bottom - chart->values[i] * .12;
            cairo_curve_to(cr, x - .58 * step, y, x - .42 * step, next, x, next);
            y = next;
        }
        cairo_set_line_width(cr, 1.6);
        gdk_cairo_set_source_rgba(cr, &ink);
        cairo_stroke_preserve(cr);
        cairo_line_to(cr, right, bottom + 1);
        cairo_line_to(cr, left, bottom + 1);
        cairo_close_path(cr);
        cairo_set_source_rgba(cr, ink.red, ink.green, ink.blue, .14);
        cairo_fill(cr);
        cairo_arc(cr, right, y, 1.9, 0, 2 * G_PI);
        gdk_cairo_set_source_rgba(cr, &ink);
        cairo_fill(cr);
    }
    cairo_restore(cr);
    return FALSE;
}

static gboolean draw_chart(GtkWidget *widget, cairo_t *cr, gpointer data) {
    Chart *chart = data;
    if (!chart->count)
        return FALSE;
    if (chart->width)
        return draw_trend(widget, cr, chart);
    const gint height = gtk_widget_get_allocated_height(widget);
    const gint right = gtk_widget_get_allocated_width(widget) - 5;
    const gint extent = MIN(height - 7, 16);
    if (extent < 3 || right < 32)
        return FALSE;
    gint baseline = (height + extent) / 2;
    GdkRGBA color;
    GtkStyleContext *style = gtk_widget_get_style_context(widget);
    gtk_style_context_get_color(style, gtk_style_context_get_state(style), &color);
    cairo_save(cr);
    // The empty part of the chart remains neutral until Waybar supplies more readings.
    cairo_set_source_rgba(cr, color.red, color.green, color.blue, 0.12);
    cairo_rectangle(cr, right - 32, baseline - extent, 32, extent);
    cairo_fill(cr);
    for (guint i = 0; i < chart->count; ++i) {
        gint value = chart->values[i];
        gint bar = MAX(1, (value * extent + 50) / 100);
        if (value >= 90)
            cairo_set_source_rgb(cr, 0.95, 0.36, 0.28);
        else
            cairo_set_source_rgba(cr, color.red, color.green, color.blue, 0.86);
        cairo_rectangle(cr, right - (chart->count - i) * 2, baseline - bar, 2, bar);
        cairo_fill(cr);
    }
    cairo_restore(cr);
    return FALSE;
}

// Keep the monitor's original tooltip, click action and warning classes.
static void dense_summary(GtkLabel *label, GParamSpec *spec, gpointer unused) {
    (void)spec;
    (void)unused;
    const gchar *name = gtk_widget_get_name(GTK_WIDGET(label));
    const gchar *text = gtk_label_get_text(label);
    if (g_str_equal(name, "custom-tibo")) {
        if (!g_str_has_prefix(text, "Tibo ● ") && !g_str_has_prefix(text, "Tibo ○ "))
            return;
        g_autofree gchar *status = g_utf8_substring(text, 0, 6);
        g_autofree gchar *summary = g_strconcat(status, g_str_has_suffix(text, " ⚠") ? " ⚠" : "", NULL);
        if (!g_str_equal(text, summary))
            gtk_label_set_text(label, summary);
    } else if (g_str_equal(name, "custom-codex")) {
        const gchar *quota = g_str_has_prefix(text, "Codex (") ? text + strlen("Codex (") : NULL;
        const gchar *end = quota ? strchr(quota, ')') : NULL;
        if (!end || end == quota)
            return;
        g_autofree gchar *value = g_strndup(quota, end - quota);
        g_autofree gchar *summary = g_markup_printf_escaped("Codex <b>%s</b>", value);
        gtk_label_set_markup(label, summary);
    } else {
        // The CPU helper sends busy, wait and pressure on one line. Keep the busy span.
        const gchar *end = strchr(text, '%');
        if (!end || !end[1])
            return;
        const gchar *markup = gtk_label_get_label(label);
        const gchar *start = strstr(markup, "<span foreground=");
        if (gtk_label_get_use_markup(label) && g_str_has_prefix(markup, "<span>") && start) {
            const gchar *value = strchr(start, '>');
            const gchar *stop = value ? strstr(value, "%</span>") : NULL;
            if (stop) {
                ++value;
                const gchar *digits = value;
                while (digits < stop && *digits == ' ')
                    ++digits;
                g_autofree gchar *shortened = g_strdup_printf("%.*s%.*s</span></span>",
                    (int)(value - markup), markup, (int)(stop + 1 - digits), digits);
                if (pango_parse_markup(shortened, -1, 0, NULL, NULL, NULL, NULL)) {
                    gtk_label_set_markup(label, shortened);
                    return;
                }
            }
        }
        g_autofree gchar *busy = g_strndup(text, end + 1 - text);
        gtk_label_set_text(label, busy);
    }
}

// Bound the summaries on small displays. The monitor keeps its full tooltip and command.
static void fit_monitor(GtkLabel *label, const gchar *name) {
    static const struct { const gchar *id; gint chars; } limits[] = {
        {"custom-tibo", 7}, {"custom-codex", 10}, {"custom-eno1_io", 14},
        {"custom-md_io", 14}, {"custom-amdgpu", 11}, {"custom-cpu_stats", 10},
        {"custom-cpu_temp", 6}, {"custom-memory_info", 12}, {"custom-ping", 8},
        {"custom-volume", 6}, {"custom-weather", 8},
    };
    for (guint i = 0; i < G_N_ELEMENTS(limits); i++) {
        if (!g_str_equal(name, limits[i].id))
            continue;
        gint count = limits[i].chars;
        if (dense_width < 1120)
            count = MAX(3, count - 4);
        else if (dense_width > 1380)
            count += 3;
        gtk_label_set_ellipsize(label, PANGO_ELLIPSIZE_END);
        gtk_label_set_width_chars(label, -1);
        gtk_label_set_max_width_chars(label, count);
        return;
    }
}

static void add_chart(GtkWidget *label, gboolean studio, gboolean compact) {
    const gchar *name = gtk_widget_get_name(label);
    gboolean ratio = g_str_equal(name, "custom-memory_info");
    if (!ratio && !g_str_equal(name, "cpu") && !g_str_equal(name, "memory") &&
        !g_str_equal(name, "disk") && !g_str_equal(name, "custom-cpu_stats") &&
        !g_str_equal(name, "custom-amdgpu"))
        return;
    Chart *chart = g_new0(Chart, 1);
    chart->ratio = ratio;
    gboolean small = dense_width && dense_width < 1640;
    chart->width = small ? 21 : compact ? 28 : studio ? 40 : 0;
    g_object_set_data_full(G_OBJECT(label), "picklede-chart", chart, g_free);
    GtkCssProvider *padding = gtk_css_provider_new();
    const gchar *css = small ? "* { padding-right: 30px; }" :
                       compact ? "* { padding-right: 38px; }" :
                       studio ? "* { padding-right: 57px; }" : "* { padding-right: 42px; }";
    gtk_css_provider_load_from_data(padding, css, -1, NULL);
    gtk_style_context_add_provider(gtk_widget_get_style_context(label),
        GTK_STYLE_PROVIDER(padding), GTK_STYLE_PROVIDER_PRIORITY_USER + 1);
    g_object_unref(padding);
    g_signal_connect(label, "notify::label", G_CALLBACK(reading), chart);
    g_signal_connect_after(label, "draw", G_CALLBACK(draw_chart), chart);
    reading(GTK_LABEL(label), NULL, chart);
}

static guint delay_ms;
static guint timer;
static gboolean delay_elapsed;
static GtkWidget *active;
static GtkWidget *popup;

static void dismiss(void) {
    delay_elapsed = FALSE;
    if (timer) {
        g_source_remove(timer);
        timer = 0;
    }
    if (popup)
        gtk_widget_hide(popup);
}

static void leave(GtkWidget *target, gpointer unused) {
    (void)unused;
    if (active == target) {
        dismiss();
        GtkWidget *owner = GTK_IS_LABEL(target) ? gtk_widget_get_parent(target) : target;
        if (owner)
            gtk_style_context_remove_class(gtk_widget_get_style_context(owner), "picklede-hover");
        active = NULL;
    }
}

// Older Waybar versions use the visible glyph as the tooltip for static actions.
static gchar *description(GtkWidget *target) {
    const gchar *name = gtk_widget_get_name(target);
    if (g_str_equal(name, "custom-start"))
        return g_strdup("Applications • Right-click for placement");
    if (g_str_equal(name, "custom-settings"))
        return g_strdup("Settings • Right-click for GNOME Settings");
    if (g_str_equal(name, "custom-power"))
        return g_strdup("Session");
    if (g_str_equal(name, "custom-workspace"))
        return g_strdup("Switch workspace • Right-click to find a window");
    if (g_str_has_prefix(name, "sway-workspace-"))
        return g_markup_printf_escaped("Workspace %s", name + strlen("sway-workspace-"));

    gchar *markup = gtk_widget_get_tooltip_markup(target);
    if (markup && *markup)
        return markup;
    g_free(markup);
    if (g_str_equal(name, "clock")) {
        // Some Waybar releases supply the clock text only during a native tooltip query.
        const gchar *label = gtk_label_get_text(GTK_LABEL(target));
        GDateTime *now = g_date_time_new_now_local();
        gchar *text = g_date_time_format(now, strchr(label, '-') ? "%F | %H:%M" : "%F");
        g_date_time_unref(now);
        return text;
    }
    return NULL;
}

static void set_text(GtkWidget *label, const gchar *markup) {
    if (pango_parse_markup(markup, -1, 0, NULL, NULL, NULL, NULL))
        gtk_label_set_markup(GTK_LABEL(label), markup);
    else
        gtk_label_set_text(GTK_LABEL(label), markup);
}

static gboolean show_tip(gpointer unused) {
    (void)unused;
    timer = 0;
    if (!active || !gtk_widget_get_mapped(active))
        return G_SOURCE_REMOVE;
    delay_elapsed = TRUE;
    GtkWidget *bar = gtk_widget_get_toplevel(active);
    GdkRectangle anchor;
    if (!gtk_widget_translate_coordinates(active, bar, 0, 0, &anchor.x, &anchor.y))
        return G_SOURCE_REMOVE;
    g_autofree gchar *text = description(active);
    if (!text || !*text)
        return G_SOURCE_REMOVE;

    // Reuse one popup to avoid allocating another GTK window on every visit.
    if (popup && gtk_window_get_transient_for(GTK_WINDOW(popup)) != GTK_WINDOW(bar))
        gtk_widget_destroy(popup);
    if (!popup) {
        popup = gtk_window_new(GTK_WINDOW_POPUP);
        gtk_widget_set_name(popup, "picklede-tooltip");
        GdkVisual *visual = gdk_screen_get_rgba_visual(gtk_widget_get_screen(bar));
        if (visual)
            gtk_widget_set_visual(popup, visual);
        gtk_window_set_transient_for(GTK_WINDOW(popup), GTK_WINDOW(bar));
        gtk_window_set_type_hint(GTK_WINDOW(popup), GDK_WINDOW_TYPE_HINT_TOOLTIP);
        // GTK 3 adds a destroy handler on every show of a generic top-level window.
        // Identify the reused popup as a tooltip before its first accessibility event.
        AtkObject *accessible = gtk_widget_get_accessible(popup);
        if (accessible)
            atk_object_set_role(accessible, ATK_ROLE_TOOL_TIP);
        gtk_window_set_accept_focus(GTK_WINDOW(popup), FALSE);
        gtk_window_set_resizable(GTK_WINDOW(popup), FALSE);
        GtkWidget *label = gtk_label_new(NULL);
        gtk_label_set_line_wrap(GTK_LABEL(label), TRUE);
        gtk_label_set_line_wrap_mode(GTK_LABEL(label), PANGO_WRAP_WORD_CHAR);
        gtk_label_set_max_width_chars(GTK_LABEL(label), 68);
        gtk_container_add(GTK_CONTAINER(popup), label);
        gtk_widget_show(label);
        gtk_window_set_destroy_with_parent(GTK_WINDOW(popup), TRUE);
        g_signal_connect(popup, "destroy", G_CALLBACK(gtk_widget_destroyed), &popup);
    }
    GtkWidget *label = gtk_bin_get_child(GTK_BIN(popup));
    set_text(label, text);
    gtk_widget_realize(popup);

    // Keep the pointer on the bar. Flip and slide inside the current output at either edge.
    anchor.width = gtk_widget_get_allocated_width(active);
    anchor.y = 0;
    anchor.height = gtk_widget_get_allocated_height(bar);
    gint width;
    gtk_widget_get_preferred_width(label, NULL, &width);
    gint margin = width / 2 + 9;
    gint edge = gtk_widget_get_allocated_width(bar) - margin;
    if (edge >= margin)
        anchor.x = CLAMP(anchor.x + anchor.width / 2, margin, edge) - anchor.width / 2;
    GdkWindow *surface = gtk_widget_get_window(popup);
    gdk_window_set_pass_through(surface, TRUE);
    gdk_window_move_to_rect(surface, &anchor, GDK_GRAVITY_SOUTH, GDK_GRAVITY_NORTH,
                            GDK_ANCHOR_FLIP_Y | GDK_ANCHOR_SLIDE_X, 0, 5);
    gtk_widget_show(popup);
    return G_SOURCE_REMOVE;
}

static void changed(GtkWidget *target, GParamSpec *spec, gpointer unused) {
    (void)spec;
    (void)unused;
    if (target == active && delay_elapsed) {
        // A monitor may send its first details after the pointer has stopped moving.
        if (!popup || !gtk_widget_get_visible(popup)) {
            show_tip(NULL);
            return;
        }
        g_autofree gchar *text = description(target);
        if (!text || !*text) {
            gtk_widget_hide(popup);
            return;
        }
        GtkWidget *label = gtk_bin_get_child(GTK_BIN(popup));
        GtkRequisition before, after;
        gtk_widget_get_preferred_size(label, NULL, &before);
        set_text(label, text);
        gtk_widget_get_preferred_size(label, NULL, &after);
        // A mapped Wayland popup keeps its original geometry until it is positioned again.
        if (before.width != after.width || before.height != after.height) {
            dismiss();
            show_tip(NULL);
        }
    }
}

static void disable_native(GtkWidget *widget, GParamSpec *spec, gpointer unused) {
    (void)spec;
    (void)unused;
    if (gtk_widget_get_has_tooltip(widget))
        gtk_widget_set_has_tooltip(widget, FALSE);
}

static gboolean pointer_event(GtkWidget *owner, GdkEvent *event, gpointer target) {
    switch (event->type) {
    case GDK_ENTER_NOTIFY:
    case GDK_MOTION_NOTIFY:
        if (active != target) {
            if (active)
                leave(active, NULL);
            active = target;
            // Waybar 0.9 replaces label classes when a new monitor reading arrives.
            gtk_style_context_add_class(gtk_widget_get_style_context(owner), "picklede-hover");
            if (delay_ms)
                timer = g_timeout_add(delay_ms, show_tip, NULL);
        }
        break;
    case GDK_LEAVE_NOTIFY:
        if (event->crossing.detail != GDK_NOTIFY_INFERIOR)
            leave(target, NULL);
        break;
    case GDK_BUTTON_PRESS:
    case GDK_SCROLL:
        dismiss();
        break;
    default:
        break;
    }
    return GDK_EVENT_PROPAGATE;
}

static gboolean mapped(GSignalInvocationHint *hint, guint count, const GValue *values, gpointer unused) {
    (void)hint;
    (void)count;
    (void)unused;
    GtkWidget *target = g_value_get_object(values);
    GtkWidget *parent = gtk_widget_get_parent(target);
    if (!parent || g_object_get_data(G_OBJECT(target), "picklede-wired"))
        return TRUE;
    GtkWidget *owner;
    if (GTK_IS_LABEL(target) && GTK_IS_EVENT_BOX(parent))
        owner = parent;
    else if ((GTK_IS_BUTTON(target) && g_str_equal(gtk_widget_get_name(parent), "workspaces")) ||
             (GTK_IS_EVENT_BOX(target) && g_str_equal(gtk_widget_get_name(parent), "tray")))
        owner = target;
    else
        return TRUE;
    GtkWidget *bar = gtk_widget_get_toplevel(owner);
    if (!GTK_IS_WINDOW(bar) || !g_str_equal(gtk_widget_get_name(bar), "waybar"))
        return TRUE;
    g_object_set_data(G_OBJECT(target), "picklede-wired", GINT_TO_POINTER(1));
    if (GTK_IS_LABEL(target)) {
        GtkStyleContext *style = gtk_widget_get_style_context(bar);
        gboolean studio = gtk_style_context_has_class(style, "picklede-studio");
        gboolean compact = gtk_style_context_has_class(style, "picklede-compact");
        const gchar *name = gtk_widget_get_name(target);
        if (dense_width && (g_str_equal(name, "custom-tibo") || g_str_equal(name, "custom-codex") ||
                            g_str_equal(name, "custom-cpu_stats"))) {
            gtk_label_set_width_chars(GTK_LABEL(target), -1);
            g_signal_connect(target, "notify::label", G_CALLBACK(dense_summary), NULL);
            dense_summary(GTK_LABEL(target), NULL, NULL);
        }
        if (dense_width && dense_width < 1640)
            fit_monitor(GTK_LABEL(target), name);
        if (charts)
            add_chart(target, studio, compact);
        if ((studio || compact) && g_str_equal(name, "custom-workspace")) {
            g_signal_connect(target, "notify::label", G_CALLBACK(workspace_label), NULL);
            workspace_label(GTK_LABEL(target), NULL, NULL);
        }
        if (studio && (g_str_equal(name, "clock") || g_str_equal(name, "cpu") ||
                       g_str_equal(name, "memory") || g_str_equal(name, "disk") ||
                       g_str_equal(name, "custom-power") || g_str_equal(name, "custom-settings")))
            g_signal_connect(target, "draw", G_CALLBACK(draw_mark), NULL);
    }
    gtk_widget_add_events(owner, GDK_ENTER_NOTIFY_MASK | GDK_LEAVE_NOTIFY_MASK | GDK_POINTER_MOTION_MASK |
                                 GDK_BUTTON_PRESS_MASK | GDK_SCROLL_MASK | GDK_SMOOTH_SCROLL_MASK);
    g_signal_connect_object(owner, "event", G_CALLBACK(pointer_event), target, 0);
    g_signal_connect(target, "unmap", G_CALLBACK(leave), NULL);
    g_signal_connect(target, "destroy", G_CALLBACK(leave), NULL);
    g_signal_connect(target, "notify::tooltip-markup", G_CALLBACK(changed), NULL);
    g_signal_connect(target, "notify::has-tooltip", G_CALLBACK(disable_native), NULL);
    disable_native(target, NULL, NULL);
    return TRUE;
}

G_MODULE_EXPORT void gtk_module_init(gint *argc, gchar ***argv) {
    (void)argc;
    (void)argv;
    const gchar *value = g_getenv("PICKLEDE_TOOLTIP_DELAY");
    if (!value)
        return;
    delay_ms = (guint)g_ascii_strtoull(value, NULL, 10);
    charts = g_strcmp0(g_getenv("PICKLEDE_CHARTS"), "1") == 0;
    g_unsetenv("PICKLEDE_CHARTS");
    const gchar *width = g_getenv("PICKLEDE_DENSE_WIDTH");
    dense_width = width ? (guint)g_ascii_strtoull(width, NULL, 10) : 0;
    g_unsetenv("PICKLEDE_DENSE_WIDTH");
    // Button actions and monitor commands inherit the original GTK module list.
    const gchar *modules = g_getenv("GTK_MODULES");
    const gchar *prior = modules ? strchr(modules, ':') : NULL;
    if (prior)
        g_setenv("GTK_MODULES", prior + 1, TRUE);
    else
        g_unsetenv("GTK_MODULES");
    g_unsetenv("PICKLEDE_TOOLTIP_DELAY");
    gpointer klass = g_type_class_ref(GTK_TYPE_WIDGET);
    g_signal_add_emission_hook(g_signal_lookup("map", GTK_TYPE_WIDGET), 0, mapped, NULL, NULL);
    g_type_class_unref(klass);
}
