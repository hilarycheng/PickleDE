// PickleDE Task Manager is a separate GTK process. Closing its window stops all sampling.
#define _GNU_SOURCE
#include "task-samples.h"

#include <errno.h>
#include <gtk/gtk.h>
#include <gdk/gdkwayland.h>
#include <math.h>
#include <pwd.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

enum { NAME, PID, USER, STATE, CPU, RAM, READS, WRITES, COLUMNS };
enum { PROCESSOR, MEMORY, DISK, NETWORK, METRICS };
#define HISTORY 60
#define APP_ID "org.picklede.TaskManager"

typedef struct {
    GtkWidget *window, *stack, *table, *search, *mine, *end, *count, *status, *pause, *caption;
    GtkWidget *overlay, *prompt;
    GtkWidget *tiles[METRICS], *charts[METRICS];
    GtkTreeViewColumn *columns[COLUMNS];
    GtkCssProvider *style;
    GtkListStore *store;
    GPtrArray *visible;
    GHashTable *users;
    TaskList list;
    SystemSample samples[HISTORY];
    guint rows, used, head, timer, interval;
    int sort;
    gboolean reverse, updating, performance;
    pid_t selected;
    guint64 selected_start;
    GdkRGBA bg, fg, accent, muted, second;
} Manager;

static const char *metrics[] = {"CPU", "Memory", "Disk I/O", "Network"};
static const char *headings[] = {"Name", "PID", "User", "State", "CPU", "Memory", "Read/s", "Write/s"};

static GdkRGBA blend(GdkRGBA a, GdkRGBA b, double t) {
    return (GdkRGBA){a.red + t * (b.red - a.red), a.green + t * (b.green - a.green),
                     a.blue + t * (b.blue - a.blue), 1.};
}

static const char *state_name(char code) {
    switch (code) {
    case 'R': return "Running";
    case 'S': return "Sleeping";
    case 'D': return "I/O wait";
    case 'I': return "Idle";
    case 'T': case 't': return "Stopped";
    case 'Z': return "Zombie";
    case 'X': return "Exited";
    default: return "Other";
    }
}

static const char *owner(Manager *m, uid_t uid) {
    return g_hash_table_lookup(m->users, GUINT_TO_POINTER(uid));
}

static const char *display_name(const Task *task) {
    return !strcmp(task->name, "picklede-task-m") && task->pid == getpid() ? "PickleDE Task Manager" : task->name;
}

static void load_users(Manager *m) {
    // Avoid network directory lookups during table rendering.
    FILE *input = fopen("/etc/passwd", "re");
    if (!input)
        return;
    struct passwd *entry;
    while ((entry = fgetpwent(input)))
        g_hash_table_insert(m->users, GUINT_TO_POINTER(entry->pw_uid),
                            g_utf8_make_valid(entry->pw_name, -1));
    fclose(input);
}

static const char *amount(double value, char buf[32]) {
    static const char *units[] = {"B", "KiB", "MiB", "GiB", "TiB"};
    if (value < 0)
        return "—";
    guint unit = 0;
    while (unit < G_N_ELEMENTS(units) - 1 && value >= 1024) {
        value /= 1024.;
        ++unit;
    }
    g_snprintf(buf, 32, unit && value < 100 ? "%.1f %s" : "%.0f %s", value, units[unit]);
    return buf;
}

static SystemSample *latest(Manager *m) {
    return &m->samples[(m->head + HISTORY - 1) % HISTORY];
}

static const char *field(Manager *m, Task *task, int index, char buf[32]) {
    switch (index) {
    case NAME: return display_name(task);
    case PID: g_snprintf(buf, 32, "%d", task->pid); break;
    case USER:
        if (owner(m, task->uid))
            return owner(m, task->uid);
        g_snprintf(buf, 32, "%u", task->uid);
        break;
    case STATE: return state_name(task->state);
    case CPU:
        if (task->cpu < 0)
            return "—";
        g_snprintf(buf, 32, "%.1f%%", task->cpu);
        break;
    case RAM: return amount(task->rss, buf);
    case READS: return amount(task->reads, buf);
    case WRITES: return amount(task->writes, buf);
    }
    return buf;
}

static Task *row_at(Manager *m, GtkTreeIter *iter) {
    guint i;
    gtk_tree_model_get(GTK_TREE_MODEL(m->store), iter, 0, &i, -1);
    return i < m->visible->len ? g_ptr_array_index(m->visible, i) : NULL;
}

static void cell(GtkTreeViewColumn *column, GtkCellRenderer *renderer, GtkTreeModel *model,
                 GtkTreeIter *iter, gpointer data) {
    (void)model;
    Manager *m = data;
    Task *task = row_at(m, iter);
    if (!task)
        return;
    int k = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(column), "field"));
    char buf[32];
    g_object_set(renderer, "text", field(m, task, k, buf), NULL);
    if (k == CPU || k == RAM) {
        double fraction = k == CPU ? MAX(task->cpu, 0.) / 100. :
                          (double)task->rss / MAX(latest(m)->total, 1);
        GdkRGBA color = m->accent;
        color.alpha = .035 + MIN(.31, sqrt(fraction) * .65);
        g_object_set(renderer, "cell-background-rgba", &color, NULL);
    }
}

#define CMP(a,b) (((a) > (b)) - ((a) < (b)))
static gint compare(gconstpointer left, gconstpointer right, gpointer data) {
    const Task *a = *(Task *const *)left, *b = *(Task *const *)right;
    Manager *m = data;
    int order = 0;
    switch (m->sort) {
    case NAME: order = g_ascii_strcasecmp(display_name(a), display_name(b)); break;
    case PID: order = CMP(a->pid, b->pid); break;
    case USER:
        order = g_strcmp0(owner(m, a->uid), owner(m, b->uid));
        if (!order)
            order = CMP(a->uid, b->uid);
        break;
    case STATE: order = strcmp(state_name(a->state), state_name(b->state)); break;
    case CPU: order = CMP(a->cpu, b->cpu); break;
    case RAM: order = CMP(a->rss, b->rss); break;
    case READS: order = CMP(a->reads, b->reads); break;
    case WRITES: order = CMP(a->writes, b->writes); break;
    }
    if (!order)
        return CMP(a->pid, b->pid);
    return m->reverse ? -order : order;
}

static Task *selected(Manager *m) {
    Task *t = g_hash_table_lookup(m->list.tasks, GINT_TO_POINTER(m->selected));
    return t && t->start == m->selected_start ? t : NULL;
}

static void selection_changed(GtkTreeSelection *selection, gpointer data) {
    Manager *m = data;
    if (m->updating)
        return;
    GtkTreeIter iter;
    Task *t = gtk_tree_selection_get_selected(selection, NULL, &iter) ? row_at(m, &iter) : NULL;
    m->selected = t ? t->pid : 0;
    m->selected_start = t ? t->start : 0;
    gtk_widget_set_sensitive(m->end, task_can_end(t));
    if (!t)
        gtk_label_set_text(GTK_LABEL(m->status), "");
    else {
        char text[192];
        g_snprintf(text, sizeof text, "%s   ·   PID %d%s", display_name(t), t->pid,
                   task_can_end(t) ? "" : "   ·   Read only");
        gtk_label_set_text(GTK_LABEL(m->status), text);
    }
}

static gboolean contains(const char *text, const char *query) {
    if (!text)
        return FALSE;
    for (; *text; ++text)
        if (!g_ascii_strncasecmp(text, query, strlen(query)))
            return TRUE;
    return FALSE;
}

// Rows store only indices. GTK reuses the renderers for the visible part of the list.
static void populate(Manager *m) {
    const char *search = gtk_entry_get_text(GTK_ENTRY(m->search));
    uid_t uid = getuid();
    gboolean mine = gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(m->mine));
    Task *chosen = selected(m);
    g_ptr_array_set_size(m->visible, 0);
    GHashTableIter it;
    gpointer value;
    g_hash_table_iter_init(&it, m->list.tasks);
    while (g_hash_table_iter_next(&it, NULL, &value)) {
        Task *t = value;
        if (mine && t->uid != uid)
            continue;
        char id[32], user[32];
        if (*search && !contains(display_name(t), search) && !contains(field(m, t, USER, user), search) &&
            !strstr(field(m, t, PID, id), search))
            continue;
        g_ptr_array_add(m->visible, t);
    }
    g_ptr_array_sort_with_data(m->visible, compare, m);
    GtkTreeSelection *sel = gtk_tree_view_get_selection(GTK_TREE_VIEW(m->table));
    m->updating = TRUE;
    GtkTreeIter row;
    guint n = m->visible->len;
    if (m->rows > n && gtk_tree_model_iter_nth_child(GTK_TREE_MODEL(m->store), &row, NULL, n))
        while (gtk_list_store_remove(m->store, &row)) {}
    for (guint i = m->rows; i < n; ++i)
        gtk_list_store_insert_with_values(m->store, &row, -1, 0, i, -1);
    m->rows = n;
    guint at;
    if (chosen && g_ptr_array_find(m->visible, chosen, &at)) {
        GtkTreePath *path = gtk_tree_path_new_from_indices((int)at, -1);
        if (!gtk_tree_selection_path_is_selected(sel, path))
            gtk_tree_selection_select_path(sel, path);
        gtk_tree_path_free(path);
        gtk_widget_set_sensitive(m->end, task_can_end(chosen));
    } else {
        gtk_tree_selection_unselect_all(sel);
        if (m->selected)
            gtk_label_set_text(GTK_LABEL(m->status), chosen ? "" : "Process exited");
        m->selected = 0;
        gtk_widget_set_sensitive(m->end, FALSE);
    }
    m->updating = FALSE;
    guint total = g_hash_table_size(m->list.tasks);
    char label[72];
    if (!n && total)
        g_snprintf(label, sizeof label, "No matches   ·   %u processes", total);
    else if (n != total)
        g_snprintf(label, sizeof label, "%u of %u processes", n, total);
    else
        g_snprintf(label, sizeof label, "%u processes", n);
    gtk_label_set_text(GTK_LABEL(m->count), label);
    gtk_widget_queue_draw(m->table);
}

static void filter_changed(GtkWidget *widget, gpointer data) {
    (void)widget;
    populate(data);
}

static void sort_table(GtkTreeViewColumn *column, gpointer data) {
    Manager *m = data;
    int field_index = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(column), "field"));
    gtk_tree_view_column_set_sort_indicator(m->columns[m->sort], FALSE);
    m->reverse = field_index == m->sort ? !m->reverse : field_index >= CPU;
    m->sort = field_index;
    gtk_tree_view_column_set_sort_order(column, m->reverse ? GTK_SORT_DESCENDING : GTK_SORT_ASCENDING);
    gtk_tree_view_column_set_sort_indicator(column, TRUE);
    populate(m);
}

static double metric(const SystemSample *s, int k, int channel) {
    switch (k) {
    case PROCESSOR: return s->cpu;
    case MEMORY: return s->ram;
    case DISK: return channel ? s->writes : s->reads;
    default: return channel ? s->tx : s->rx;
    }
}

static void ink(cairo_t *c, GdkRGBA color, double opacity) {
    cairo_set_source_rgba(c, color.red, color.green, color.blue, opacity);
}

static void text(cairo_t *c, const char *str, double x, double y, int size, GdkRGBA color, gboolean bold) {
    cairo_select_font_face(c, "Inter", CAIRO_FONT_SLANT_NORMAL, bold ? CAIRO_FONT_WEIGHT_BOLD : CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(c, size);
    ink(c, color, 1.);
    cairo_move_to(c, x, y);
    cairo_show_text(c, str);
}

static void trend(Manager *m, cairo_t *c, int k, double x, double y, double w, double h, gboolean large) {
    int channels = k < DISK ? 1 : 2;
    double max = k < DISK ? 100. : 1024.;
    if (k >= DISK) {
        for (guint i = 0; i < m->used; ++i)
            for (int j = 0; j < channels; ++j)
                max = MAX(max, metric(&m->samples[i], k, j) * 1.08);
    }
    if (large) {
        if (k >= DISK) {
            char scale[56], buf[32];
            g_snprintf(scale, sizeof scale, "Scale   %s/s", amount(max, buf));
            cairo_text_extents_t bounds;
            cairo_set_font_size(c, 12);
            cairo_text_extents(c, scale, &bounds);
            text(c, scale, x + w - bounds.x_advance, 28, 12, m->muted, FALSE);
        }
        ink(c, m->fg, .09);
        cairo_set_line_width(c, 1.);
        for (int i = 0; i <= 4; ++i) {
            double at = y + floor(h * i / 4.) + .5;
            cairo_move_to(c, x, at);
            cairo_line_to(c, x + w, at);
        }
        for (int i = 0; i <= 6; ++i) {
            double at = x + floor(w * i / 6.) + .5;
            cairo_move_to(c, at, y);
            cairo_line_to(c, at, y + h);
        }
        cairo_stroke(c);
    }
    for (int j = 0; j < channels; ++j) {
        GdkRGBA color = j ? m->second : m->accent;
        gboolean begun = FALSE;
        double first = 0, last = 0;
        cairo_set_line_join(c, CAIRO_LINE_JOIN_ROUND);
        cairo_set_line_cap(c, CAIRO_LINE_CAP_ROUND);
        cairo_set_line_width(c, large ? 2. : 1.6);
        for (guint i = 0; i <= m->used; ++i) {
            guint id = (m->head + HISTORY - m->used + i) % HISTORY;
            double n = i == m->used ? -1 : metric(&m->samples[id], k, j);
            if (n < 0) {
                if (begun) {
                    ink(c, color, .95);
                    cairo_stroke_preserve(c);
                    cairo_line_to(c, last, y + h);
                    cairo_line_to(c, first, y + h);
                    cairo_close_path(c);
                    ink(c, color, large ? .11 : .18);
                    cairo_fill(c);
                    begun = FALSE;
                }
                continue;
            }
            guint span = MAX(8U, m->used);
            double px = x + w * (span - m->used + i) / (span - 1.);
            double py = y + h - h * n / max;
            if (!begun) {
                first = px;
                cairo_move_to(c, px, py);
                begun = TRUE;
            }
            cairo_line_to(c, px, py);
            last = px;
        }
    }
}

static gboolean draw_metric(GtkWidget *area, cairo_t *cr, gpointer data) {
    Manager *m = data;
    if (!m->used)
        return FALSE;
    int k = GPOINTER_TO_INT(g_object_get_data(G_OBJECT(area), "metric"));
    gboolean large = m->charts[k] == area;
    SystemSample *s = latest(m);
    int w = gtk_widget_get_allocated_width(area), h = gtk_widget_get_allocated_height(area);
    gtk_render_background(gtk_widget_get_style_context(area), cr, 0, 0, w, h);
    double a = metric(s, k, 0), b = metric(s, k, 1);
    char primary[64] = "—", left[80] = "", right[80] = "", buf[32], aux[32];
    if (a >= 0 && b >= 0) {
        if (k < DISK)
            g_snprintf(primary, sizeof primary, "%.1f%%", a);
        else
            g_snprintf(primary, sizeof primary, "%s/s", amount(a + b, buf));
    }
    const double pad = large ? 20 : 15;
    text(cr, metrics[k], pad, pad + 8, large ? 15 : 13, large ? m->fg : m->muted, TRUE);
    text(cr, primary, pad, pad + (large ? 43 : 34), large ? 29 : 20, m->fg, TRUE);
    if (!large) {
        const double x = k < DISK ? 101 : 138;
        if (w > x + 40)
            trend(m, cr, k, x, 16, w - x - pad, h - 32, FALSE);
        return FALSE;
    }
    trend(m, cr, k, pad, 81, w - 2 * pad, h - 131, TRUE);
    if (k == PROCESSOR) {
        g_snprintf(left, sizeof left, "%u logical processors", s->cores);
        g_strlcpy(right, "0 – 100%", sizeof right);
    } else if (k == MEMORY && s->ram >= 0) {
        char swap[80] = "Swap off";
        if (s->swap && s->swap_free <= s->swap)
            g_snprintf(swap, sizeof swap, "Swap   %s of %s", amount(s->swap - s->swap_free, buf),
                       amount(s->swap, aux));
        cairo_text_extents_t bounds;
        cairo_set_font_size(cr, 12);
        cairo_text_extents(cr, swap, &bounds);
        text(cr, swap, w - pad - bounds.x_advance, 28, 12, m->muted, FALSE);
        g_snprintf(left, sizeof left, "%s of %s used", amount(s->total - s->available, buf),
                   amount(s->total, aux));
        g_snprintf(right, sizeof right, "%s available", amount(s->available, buf));
    } else if (k >= DISK) {
        g_snprintf(left, sizeof left, "%s   %s%s", k == DISK ? "Read" : "Receive",
                   amount(a, buf), a >= 0 ? "/s" : "");
        g_snprintf(right, sizeof right, "%s   %s%s", k == DISK ? "Write" : "Send",
                   amount(b, buf), b >= 0 ? "/s" : "");
    }
    text(cr, left, pad, h - 19, 13, m->accent, FALSE);
    cairo_text_extents_t size;
    cairo_text_extents(cr, right, &size);
    text(cr, right, w - size.x_advance - pad, h - 19, 13, k >= DISK ? m->second : m->muted, FALSE);
    return FALSE;
}

static GtkWidget *meters(Manager *m, gboolean large) {
    GtkWidget *grid = gtk_grid_new();
    gtk_grid_set_column_homogeneous(GTK_GRID(grid), TRUE);
    gtk_grid_set_row_homogeneous(GTK_GRID(grid), TRUE);
    gtk_grid_set_column_spacing(GTK_GRID(grid), 10);
    gtk_grid_set_row_spacing(GTK_GRID(grid), 10);
    GtkWidget **areas = large ? m->charts : m->tiles;
    for (int k = 0; k < METRICS; ++k) {
        GtkWidget *area = areas[k] = gtk_drawing_area_new();
        gtk_widget_set_name(area, "metric");
        gtk_widget_set_size_request(area, large ? 330 : 160, large ? 164 : 68);
        gtk_widget_set_hexpand(area, TRUE);
        gtk_widget_set_vexpand(area, large);
        atk_object_set_name(gtk_widget_get_accessible(area), metrics[k]);
        g_object_set_data(G_OBJECT(area), "metric", GINT_TO_POINTER(k));
        g_signal_connect(area, "draw", G_CALLBACK(draw_metric), m);
        gtk_grid_attach(GTK_GRID(grid), area, large ? k % 2 : k, large ? k / 2 : 0, 1, 1);
    }
    return grid;
}

static void update_caption(Manager *m) {
    char caption[128];
    g_snprintf(caption, sizeof caption, "%u of %d samples   ·   Disk and network show combined transfer rates.",
               m->used, HISTORY);
    gtk_label_set_text(GTK_LABEL(m->caption), caption);
}

static void sample(Manager *m) {
    SystemSample *s = &m->samples[m->head];
    system_sample(s, m->used ? latest(m) : NULL);
    m->head = (m->head + 1) % HISTORY;
    m->used = MIN(HISTORY, m->used + 1);
    if (!m->performance) {
        if (task_list_sample(&m->list, s))
            populate(m);
        else
            gtk_label_set_text(GTK_LABEL(m->status), "Cannot read /proc");
    } else if (m->used < HISTORY || m->head == 0)
        update_caption(m);
    for (int i = 0; i < METRICS; ++i)
        gtk_widget_queue_draw(m->performance ? m->charts[i] : m->tiles[i]);
}

static gboolean tick(gpointer data) {
    sample(data);
    return G_SOURCE_CONTINUE;
}

static void schedule(Manager *m) {
    if (m->timer) {
        g_source_remove(m->timer);
        m->timer = 0;
    }
    if (!gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(m->pause)))
        m->timer = g_timeout_add(m->interval * 1000, tick, m);
}

static void interval_changed(GtkComboBox *combo, gpointer data) {
    Manager *m = data;
    int index = gtk_combo_box_get_active(combo);
    m->interval = index == 0 ? 1 : index == 2 ? 5 : 2;
    schedule(m);
}

static void pause_changed(GtkToggleButton *button, gpointer data) {
    Manager *m = data;
    gboolean paused = gtk_toggle_button_get_active(button);
    gtk_button_set_label(GTK_BUTTON(button), paused ? "Resume" : "Pause");
    if (!paused)
        sample(m);
    schedule(m);
}

static void tab_changed(GtkStack *stack, GParamSpec *spec, gpointer data) {
    (void)spec;
    Manager *m = data;
    m->performance = !g_strcmp0(gtk_stack_get_visible_child_name(stack), "performance");
    if (m->performance)
        update_caption(m);
    if (!m->performance && m->timer)
        sample(m);
}

static void dismiss(Manager *m) {
    gtk_widget_destroy(m->prompt);
    m->prompt = NULL;
    gtk_widget_set_sensitive(gtk_bin_get_child(GTK_BIN(m->overlay)), TRUE);
    if (!m->performance)
        gtk_widget_grab_focus(m->table);
}

// Keep confirmation inside the window, even when a compositor fixes transient window sizes.
static void prompt(Manager *m, const char *title, const char *detail, GtkWidget *accept) {
    m->prompt = gtk_event_box_new();
    gtk_widget_set_name(m->prompt, "shade");
    GtkWidget *card = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
    gtk_widget_set_name(card, "prompt");
    gtk_widget_set_halign(card, GTK_ALIGN_CENTER);
    gtk_widget_set_valign(card, GTK_ALIGN_CENTER);
    atk_object_set_role(gtk_widget_get_accessible(card), ATK_ROLE_ALERT);
    atk_object_set_name(gtk_widget_get_accessible(card), title);
    GtkWidget *heading = gtk_label_new(title);
    gtk_widget_set_name(heading, "heading");
    gtk_label_set_xalign(GTK_LABEL(heading), 0.f);
    gtk_box_pack_start(GTK_BOX(card), heading, FALSE, FALSE, 0);
    GtkWidget *body = gtk_label_new(detail);
    gtk_label_set_xalign(GTK_LABEL(body), 0.f);
    gtk_label_set_line_wrap(GTK_LABEL(body), TRUE);
    gtk_label_set_max_width_chars(GTK_LABEL(body), 48);
    gtk_box_pack_start(GTK_BOX(card), body, FALSE, FALSE, 0);
    GtkWidget *buttons = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_widget_set_margin_top(buttons, 10);
    gtk_box_pack_end(GTK_BOX(card), buttons, FALSE, FALSE, 0);
    if (accept)
        gtk_box_pack_end(GTK_BOX(buttons), accept, FALSE, FALSE, 0);
    GtkWidget *cancel = gtk_button_new_with_label(accept ? "Cancel" : "Close");
    gtk_box_pack_end(GTK_BOX(buttons), cancel, FALSE, FALSE, 0);
    g_signal_connect_swapped(cancel, "clicked", G_CALLBACK(dismiss), m);
    gtk_container_add(GTK_CONTAINER(m->prompt), card);
    gtk_widget_set_sensitive(gtk_bin_get_child(GTK_BIN(m->overlay)), FALSE);
    gtk_overlay_add_overlay(GTK_OVERLAY(m->overlay), m->prompt);
    gtk_widget_show_all(m->prompt);
    gtk_widget_grab_focus(cancel);
}

static void startup_apps(GtkButton *button, gpointer data) {
    (void)button;
    Manager *m = data;
    GError *error = NULL;
    if (!g_spawn_command_line_async("picklede-preferences --startup-apps", &error)) {
        prompt(m, "Cannot open Startup apps", error->message, NULL);
        g_error_free(error);
    }
}

typedef struct {
    Manager *manager;
    Task task;
    int fd;
} EndRequest;

static void release_request(gpointer data) {
    EndRequest *request = data;
    close(request->fd);
    g_free(request);
}

static void confirm_end(GtkButton *button, gpointer data) {
    (void)button;
    EndRequest *request = data;
    Manager *m = request->manager;
    const char *message = task_end(request->fd, &request->task) == 0 ?
                          "End request sent" : "Process changed or permission denied";
    dismiss(m);
    gtk_label_set_text(GTK_LABEL(m->status), message);
}

static void end_selected(GtkButton *button, gpointer data) {
    (void)button;
    Manager *m = data;
    Task *task = selected(m);
    int fd = task_open(task);
    if (fd < 0) {
        gtk_label_set_text(GTK_LABEL(m->status), errno == ESRCH ? "Process changed or exited" :
                           "Cannot safely end this process");
        return;
    }
    EndRequest *request = g_new(EndRequest, 1);
    *request = (EndRequest){m, *task, fd};
    char title[160];
    g_snprintf(title, sizeof title, "End “%s” (PID %d)?", task->name, task->pid);
    GtkWidget *accept = gtk_button_new_with_label("End task");
    gtk_widget_set_name(accept, "end");
    g_object_set_data_full(G_OBJECT(accept), "request", request, release_request);
    g_signal_connect(accept, "clicked", G_CALLBACK(confirm_end), request);
    prompt(m, title, "This sends a termination request. You may lose unsaved work.", accept);
}

static GtkWidget *process_table(Manager *m) {
    static const int widths[] = {165, 78, 105, 103, 88, 114, 106, 106};
    m->store = gtk_list_store_new(1, G_TYPE_UINT);
    m->table = gtk_tree_view_new_with_model(GTK_TREE_MODEL(m->store));
    GtkTreeView *view = GTK_TREE_VIEW(m->table);
    gtk_tree_view_set_fixed_height_mode(view, TRUE);
    gtk_tree_view_set_enable_search(view, FALSE);
    m->sort = RAM;
    m->reverse = TRUE;
    for (int k = 0; k < COLUMNS; ++k) {
        GtkCellRenderer *renderer = gtk_cell_renderer_text_new();
        g_object_set(renderer, "height", 32, "xpad", 12, "ellipsize", PANGO_ELLIPSIZE_END,
                     "xalign", k >= CPU || k == PID ? 1.f : 0.f,
                     "weight", k == NAME ? PANGO_WEIGHT_MEDIUM : PANGO_WEIGHT_NORMAL, NULL);
        GtkTreeViewColumn *col = m->columns[k] = gtk_tree_view_column_new();
        gtk_tree_view_column_set_title(col, headings[k]);
        gtk_tree_view_column_set_sizing(col, GTK_TREE_VIEW_COLUMN_FIXED);
        gtk_tree_view_column_set_fixed_width(col, widths[k]);
        gtk_tree_view_column_set_min_width(col, 62);
        gtk_tree_view_column_set_expand(col, k == NAME);
        gtk_tree_view_column_set_resizable(col, TRUE);
        gtk_tree_view_column_set_clickable(col, TRUE);
        gtk_tree_view_column_set_alignment(col, k >= CPU || k == PID ? 1.f : 0.f);
        gtk_tree_view_column_pack_start(col, renderer, TRUE);
        g_object_set_data(G_OBJECT(col), "field", GINT_TO_POINTER(k));
        gtk_tree_view_column_set_cell_data_func(col, renderer, cell, m, NULL);
        gtk_tree_view_append_column(view, col);
        g_signal_connect(col, "clicked", G_CALLBACK(sort_table), m);
    }
    gtk_tree_view_column_set_sort_order(m->columns[RAM], GTK_SORT_DESCENDING);
    gtk_tree_view_column_set_sort_indicator(m->columns[RAM], TRUE);
    g_signal_connect(gtk_tree_view_get_selection(view), "changed", G_CALLBACK(selection_changed), m);
    GtkWidget *scroll = gtk_scrolled_window_new(NULL, NULL);
    gtk_container_add(GTK_CONTAINER(scroll), m->table);
    return scroll;
}

static GtkWidget *processes(Manager *m) {
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
    gtk_box_pack_start(GTK_BOX(box), meters(m, FALSE), FALSE, FALSE, 0);
    GtkWidget *filters = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 16);
    m->search = gtk_search_entry_new();
    gtk_entry_set_placeholder_text(GTK_ENTRY(m->search), "Search name, PID or user");
    gtk_entry_set_max_length(GTK_ENTRY(m->search), 128);
    gtk_widget_set_tooltip_text(m->search, "Search processes  ·  Ctrl+F");
    gtk_box_pack_start(GTK_BOX(filters), m->search, TRUE, TRUE, 0);
    m->mine = gtk_check_button_new_with_label("My processes");
    gtk_box_pack_start(GTK_BOX(filters), m->mine, FALSE, FALSE, 0);
    m->end = gtk_button_new_with_label("End task");
    gtk_widget_set_name(m->end, "end");
    gtk_widget_set_sensitive(m->end, FALSE);
    gtk_widget_set_tooltip_text(m->end, g_getenv("PICKLEDE_PREVIEW_DIR") ?
        "Preview is read only" : "Request termination of a process you own");
    gtk_box_pack_end(GTK_BOX(filters), m->end, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), filters, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), process_table(m), TRUE, TRUE, 0);
    GtkWidget *footer = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 16);
    gtk_widget_set_name(footer, "footer");
    m->count = gtk_label_new(NULL);
    m->status = gtk_label_new(NULL);
    gtk_label_set_ellipsize(GTK_LABEL(m->status), PANGO_ELLIPSIZE_END);
    gtk_label_set_xalign(GTK_LABEL(m->status), 0.f);
    gtk_box_pack_start(GTK_BOX(footer), m->count, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(footer), m->status, TRUE, TRUE, 0);
    gtk_box_pack_end(GTK_BOX(footer), gtk_label_new(g_getenv("PICKLEDE_PREVIEW_DIR") ?
        "Preview   ·   Read only" : "Memory shows RSS"), FALSE, FALSE, 0);
    gtk_box_pack_end(GTK_BOX(box), footer, FALSE, FALSE, 0);
    g_signal_connect(m->search, "search-changed", G_CALLBACK(filter_changed), m);
    g_signal_connect(m->mine, "toggled", G_CALLBACK(filter_changed), m);
    g_signal_connect(m->end, "clicked", G_CALLBACK(end_selected), m);
    return box;
}

static GtkWidget *toolbar(Manager *m) {
    GtkWidget *bar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    GtkWidget *tabs = gtk_stack_switcher_new();
    gtk_stack_switcher_set_stack(GTK_STACK_SWITCHER(tabs), GTK_STACK(m->stack));
    gtk_box_pack_start(GTK_BOX(bar), tabs, FALSE, FALSE, 0);
    GtkWidget *startup = gtk_button_new_with_label("Startup apps  ↗");
    gtk_widget_set_name(startup, "startup");
    gtk_widget_set_tooltip_text(startup, "Manage startup applications in PickleDE Settings");
    gtk_box_pack_start(GTK_BOX(bar), startup, FALSE, FALSE, 0);
    GtkWidget *refresh = gtk_button_new_from_icon_name("view-refresh-symbolic", GTK_ICON_SIZE_BUTTON);
    gtk_widget_set_tooltip_text(refresh, "Refresh now  ·  F5");
    atk_object_set_name(gtk_widget_get_accessible(refresh), "Refresh now");
    gtk_box_pack_end(GTK_BOX(bar), refresh, FALSE, FALSE, 0);
    m->pause = gtk_toggle_button_new_with_label("Pause");
    gtk_widget_set_size_request(m->pause, 88, -1);
    gtk_box_pack_end(GTK_BOX(bar), m->pause, FALSE, FALSE, 0);
    GtkWidget *speed = gtk_combo_box_text_new();
    gtk_widget_set_tooltip_text(speed, "Update interval");
    atk_object_set_name(gtk_widget_get_accessible(speed), "Update interval");
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(speed), "1 second");
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(speed), "2 seconds");
    gtk_combo_box_text_append_text(GTK_COMBO_BOX_TEXT(speed), "5 seconds");
    gtk_combo_box_set_active(GTK_COMBO_BOX(speed), 1);
    m->interval = 2;
    gtk_box_pack_end(GTK_BOX(bar), speed, FALSE, FALSE, 0);
    g_signal_connect(speed, "changed", G_CALLBACK(interval_changed), m);
    g_signal_connect(m->pause, "toggled", G_CALLBACK(pause_changed), m);
    g_signal_connect_swapped(refresh, "clicked", G_CALLBACK(sample), m);
    g_signal_connect(startup, "clicked", G_CALLBACK(startup_apps), m);
    return bar;
}

static gboolean key_pressed(GtkWidget *window, GdkEventKey *key, gpointer data) {
    Manager *m = data;
    if (m->prompt) {
        if (key->keyval != GDK_KEY_Escape)
            return FALSE;
        dismiss(m);
        return TRUE;
    }
    if (key->keyval == GDK_KEY_F5) {
        sample(m);
        return TRUE;
    }
    if ((key->state & gtk_accelerator_get_default_mod_mask()) == GDK_CONTROL_MASK) {
        if (key->keyval == GDK_KEY_f) {
            gtk_stack_set_visible_child_name(GTK_STACK(m->stack), "processes");
            gtk_widget_grab_focus(m->search);
            gtk_editable_select_region(GTK_EDITABLE(m->search), 0, -1);
            return TRUE;
        }
        if (key->keyval == GDK_KEY_w) {
            gtk_window_close(GTK_WINDOW(window));
            return TRUE;
        }
    }
    return FALSE;
}

static void palette(Manager *m) {
    GtkStyleContext *context = gtk_widget_get_style_context(m->window);
    if (gtk_style_context_lookup_color(context, "picklede_base", &m->bg) &&
        gtk_style_context_lookup_color(context, "picklede_text", &m->fg) &&
        gtk_style_context_lookup_color(context, "picklede_accent", &m->accent))
        return;
    const char *colors = g_getenv("PICKLEDE_TASK_COLORS");
    g_auto(GStrv) parts = g_strsplit(colors ? colors : "", " ", 3);
    if (g_strv_length(parts) != 3 || !gdk_rgba_parse(&m->bg, parts[0]) ||
        !gdk_rgba_parse(&m->fg, parts[1]) || !gdk_rgba_parse(&m->accent, parts[2])) {
        gdk_rgba_parse(&m->bg, "#122330");
        gdk_rgba_parse(&m->fg, "#ffffff");
        gdk_rgba_parse(&m->accent, "#65cabe");
    }
}

static void appearance(GtkSettings *settings, GParamSpec *property, gpointer data) {
    (void)settings;
    (void)property;
    Manager *m = data;
    palette(m);
    gboolean dark = m->bg.red + 2. * m->bg.green + m->bg.blue < 2.;
    m->muted = blend(m->bg, m->fg, .68);
    gdk_rgba_parse(&m->second, dark ? "#92b9ff" : "#3856a4");
    if (fabs(m->accent.red - m->second.red) + fabs(m->accent.green - m->second.green) +
        fabs(m->accent.blue - m->second.blue) < .48)
        gdk_rgba_parse(&m->second, dark ? "#ffbd85" : "#964512");
    g_autofree char *bg = gdk_rgba_to_string(&m->bg);
    g_autofree char *fg = gdk_rgba_to_string(&m->fg);
    g_autofree char *accent = gdk_rgba_to_string(&m->accent);
    g_autofree char *muted = gdk_rgba_to_string(&m->muted);
    g_autofree char *css = g_strdup_printf(
        "@define-color base %s; @define-color ink %s; @define-color accent %s;"
        "@define-color soft %s; @define-color warning %s;"
        "@define-color surface mix(@base, @ink, 0.055);"
        "@define-color line mix(@base, @ink, 0.13);"
        "window, dialog, headerbar, menu, popover, .background {background: @base; color: @ink;}"
        "window {font-size: 10pt;}"
        "window > decoration {margin: 2px; padding: 0; border: none; border-radius: 5px;"
        " box-shadow: 0 0 0 1px @line;}"
        "window.tiled > decoration, window.tiled-top > decoration, window.maximized > decoration,"
        " window.fullscreen > decoration"
        " {margin: 0; border-radius: 0; box-shadow: none;}"
        "headerbar {padding: 0 8px; min-height: 32px; border: none; box-shadow: none;}"
        "headerbar .title {font-weight: bold; font-size: 11pt;}"
        "button, entry {color: @ink; background: @surface; border: 1px solid @line;"
        " border-radius: 7px; padding: 3px 12px; min-height: 27px; box-shadow: none;"
        " text-shadow: none; -gtk-icon-shadow: none;}"
        "button.image-button {padding: 3px 7px;} headerbar button {min-height: 22px; padding: 2px 7px; border: none; background: transparent;}"
        "#startup {color: @soft; border-color: transparent; background: transparent;}"
        "button:hover, #startup:hover, menuitem:hover {background: mix(@base, @accent, 0.14); color: @ink;}"
        "button:checked {background: mix(@base, @accent, 0.17); color: @accent;"
        " border-color: alpha(@accent, 0.46); font-weight: bold;}"
        "entry:focus {border-color: alpha(@accent, 0.75);}"
        "entry selection {background: @accent; color: @base;}"
        "checkbutton {color: @ink;} checkbutton check:checked {background: @accent; color: @base;}"
        "#end:not(:disabled) {background: alpha(@warning, 0.10); color: @warning; border-color: alpha(@warning, 0.35);}"
        "#end:not(:disabled):hover {background: @warning; color: @base;}"
        "#shade {background-color: rgba(0,0,0,0.43);}"
        "#prompt {background: @base; border: 1px solid @line; border-radius: 12px; padding: 24px;"
        " box-shadow: 0 6px 24px rgba(0,0,0,0.30);}"
        "#heading {font-size: 13pt; font-weight: bold;}"
        "checkbutton check {background: @surface; border-color: alpha(@ink, 0.42); box-shadow: none;}"
        "button:disabled {color: alpha(@ink, 0.42);}"
        "#metric {background-color: @surface; border-radius: 10px;}"
        "treeview.view {background: @base; color: @ink; -GtkTreeView-vertical-separator: 0;}"
        "treeview.view:hover {background: @surface;}"
        "treeview.view:selected {background: mix(@base, @accent, 0.28); color: @ink;}"
        "treeview header button {background: @surface; color: @soft; padding: 4px 11px;"
        " border-width: 0 1px 1px 0; border-radius: 0; font-size: 9.5pt; font-weight: bold;}"
        "treeview header button:hover {color: @accent; background: @line;}"
        "#footer, #caption {color: @soft; font-size: 9.5pt;}"
        "scrolledwindow undershoot, scrolledwindow overshoot {background: transparent;}"
        "scrollbar, scrollbar trough {background: transparent;}"
        "scrollbar slider {background: alpha(@ink, 0.26);}",
        bg, fg, accent, muted, dark ? "#ffa096" : "#a83232");
    gtk_css_provider_load_from_data(m->style, css, -1, NULL);
    gtk_widget_queue_draw(m->window);
}

static void app_identity(GtkWidget *widget, gpointer data) {
    (void)data;
    GdkWindow *window = gtk_widget_get_window(widget);
    if (GDK_IS_WAYLAND_WINDOW(window))
        gdk_wayland_window_set_application_id(window, APP_ID);
}

static gboolean pulse_icon(GtkWidget *widget, cairo_t *cr, gpointer data) {
    Manager *m = data;
    cairo_translate(cr, 0, (gtk_widget_get_allocated_height(widget) - 22) * .5);
    ink(cr, m->accent, 1.);
    cairo_set_line_width(cr, 2.);
    cairo_set_line_join(cr, CAIRO_LINE_JOIN_ROUND);
    cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND);
    cairo_move_to(cr, 1, 12);
    cairo_line_to(cr, 6, 12);
    cairo_line_to(cr, 9, 4);
    cairo_line_to(cr, 13, 18);
    cairo_line_to(cr, 16, 10);
    cairo_line_to(cr, 21, 10);
    cairo_stroke(cr);
    return FALSE;
}

static void activate(GtkApplication *app, gpointer data) {
    Manager *m = data;
    if (m->window) {
        gtk_window_present(GTK_WINDOW(m->window));
        return;
    }
    load_users(m);
    m->window = gtk_application_window_new(app);
    m->style = gtk_css_provider_new();
    gtk_style_context_add_provider_for_screen(gdk_screen_get_default(), GTK_STYLE_PROVIDER(m->style),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    GtkSettings *settings = gtk_widget_get_settings(m->window);
    appearance(settings, NULL, m);
    g_signal_connect_after(settings, "notify::gtk-theme-name", G_CALLBACK(appearance), m);
    gtk_window_set_title(GTK_WINDOW(m->window), "Task Manager");
    gtk_window_set_icon_name(GTK_WINDOW(m->window), "utilities-system-monitor");
    gtk_window_set_default_size(GTK_WINDOW(m->window), 1040, 680);
    GtkWidget *header = gtk_header_bar_new();
    gtk_header_bar_set_title(GTK_HEADER_BAR(header), "Task Manager");
    gtk_header_bar_set_has_subtitle(GTK_HEADER_BAR(header), FALSE);
    gtk_header_bar_set_show_close_button(GTK_HEADER_BAR(header), TRUE);
    GtkWidget *icon = gtk_drawing_area_new();
    gtk_widget_set_size_request(icon, 22, 22);
    gtk_widget_set_margin_start(icon, 9);
    g_signal_connect(icon, "draw", G_CALLBACK(pulse_icon), m);
    gtk_header_bar_pack_start(GTK_HEADER_BAR(header), icon);
    gtk_window_set_titlebar(GTK_WINDOW(m->window), header);
    GtkWidget *content = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
    gtk_container_set_border_width(GTK_CONTAINER(content), 10);
    m->overlay = gtk_overlay_new();
    gtk_container_add(GTK_CONTAINER(m->window), m->overlay);
    gtk_container_add(GTK_CONTAINER(m->overlay), content);
    m->stack = gtk_stack_new();
    gtk_stack_add_titled(GTK_STACK(m->stack), processes(m), "processes", "Processes");
    GtkWidget *charts = gtk_box_new(GTK_ORIENTATION_VERTICAL, 12);
    gtk_box_pack_start(GTK_BOX(charts), meters(m, TRUE), TRUE, TRUE, 0);
    m->caption = gtk_label_new(NULL);
    gtk_widget_set_name(m->caption, "caption");
    gtk_label_set_xalign(GTK_LABEL(m->caption), 0.f);
    gtk_box_pack_end(GTK_BOX(charts), m->caption, FALSE, FALSE, 0);
    gtk_stack_add_titled(GTK_STACK(m->stack), charts, "performance", "Performance");
    gtk_box_pack_start(GTK_BOX(content), toolbar(m), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(content), m->stack, TRUE, TRUE, 0);
    g_signal_connect(m->window, "realize", G_CALLBACK(app_identity), NULL);
    g_signal_connect(m->window, "key-press-event", G_CALLBACK(key_pressed), m);
    g_signal_connect(m->stack, "notify::visible-child-name", G_CALLBACK(tab_changed), m);
    gtk_widget_show_all(m->window);
    gtk_widget_grab_focus(m->search);
    sample(m);
    schedule(m);
}

int main(int argc, char **argv) {
    g_set_application_name("Task Manager");
    g_set_prgname(APP_ID);
    // Multiple preview compositors may share the same session bus.
    const char *display = g_getenv("WAYLAND_DISPLAY");
    g_autofree char *id = g_strdup_printf(APP_ID ".d%08x", g_str_hash(display ? display : ""));
    GtkApplication *app = gtk_application_new(id, (GApplicationFlags)0);
    Manager m = {0};
    m.list.tasks = g_hash_table_new_full(g_direct_hash, g_direct_equal, NULL, g_free);
    m.users = g_hash_table_new_full(g_direct_hash, g_direct_equal, NULL, g_free);
    m.visible = g_ptr_array_new();
    g_signal_connect(app, "activate", G_CALLBACK(activate), &m);
    int result = g_application_run(G_APPLICATION(app), argc, argv);
    if (m.timer)
        g_source_remove(m.timer);
    if (m.style) {
        g_signal_handlers_disconnect_by_data(gtk_settings_get_default(), &m);
        g_object_unref(m.style);
    }
    g_clear_object(&m.store);
    g_object_unref(app);
    g_hash_table_unref(m.list.tasks);
    g_hash_table_unref(m.users);
    g_ptr_array_unref(m.visible);
    return result;
}
