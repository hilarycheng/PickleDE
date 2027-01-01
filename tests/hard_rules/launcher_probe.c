// Observe the stock release binary in a private Wayland session. No timers in the app.
#define _GNU_SOURCE
#include <gtk/gtk.h>
#include <gio/gdesktopappinfo.h>
#include <dlfcn.h>
#include <unistd.h>
#include <time.h>

#define NEXT(fn) ((typeof(&fn))dlsym(RTLD_NEXT, #fn))
static gboolean launcher, initial;
static typeof(&execvp) real_execvp;
static GtkWidget *input, *list;

static void mark(const char *name) {
    if (launcher)
        fprintf(stderr, "probe %ld %s %d\n", g_get_monotonic_time(), name, getpid());
}

__attribute__((constructor)) static void start(void) {
    real_execvp = NEXT(execvp);
    char path[4096] = {};
    readlink("/proc/self/exe", path, sizeof path - 1);
    launcher = g_str_has_suffix(path, "/picklede-launcher");
    mark("loader");
}

// Separate input delivery and fork from executable/library loading. Between
// fork and exec the child must avoid stdio, allocation and loader lookups.
int execvp(const char *file, char *const argv[]) {
    if (!strcmp(file, "picklede-launcher")) {
        struct timespec t;
        clock_gettime(CLOCK_MONOTONIC, &t);
        unsigned long long us = t.tv_sec * 1000000ULL + t.tv_nsec / 1000;
        char line[] = "exec 00000000000000000000\n";
        for (int i = sizeof(line) - 3; i >= 5; --i) {
            line[i] = '0' + us % 10;
            us /= 10;
        }
        ssize_t written = write(STDERR_FILENO, line, sizeof(line) - 1);
        (void)written;
    }
    return real_execvp(file, argv);
}

int g_application_run(GApplication *app, int argc, char **argv) {
    mark("run");
    return NEXT(g_application_run)(app, argc, argv);
}

void gtk_widget_add_css_class(GtkWidget *widget, const char *name) {
    if (name && !strcmp(name, "launcher"))
        mark("style");
    NEXT(gtk_widget_add_css_class)(widget, name);
}

void gtk_widget_set_name(GtkWidget *widget, const char *name) {
    if (name && !strcmp(name, "launcher-search"))
        input = widget;
    if (name && !strcmp(name, "launcher-list"))
        list = widget;
    NEXT(gtk_widget_set_name)(widget, name);
}

GList *g_app_info_get_all(void) {
    mark("catalog");
    GList *apps = NEXT(g_app_info_get_all)();
    mark("loaded");
    return apps;
}

void g_list_store_splice(GListStore *store, guint pos, guint removed, gpointer *rows, guint n) {
    if (launcher && list && n) {
        GtkSelectionModel *selection = gtk_list_view_get_model(GTK_LIST_VIEW(list));
        if (gtk_single_selection_get_model(GTK_SINGLE_SELECTION(selection)) == G_LIST_MODEL(store))
            mark(removed ? "filter" : "results");
    }
    NEXT(g_list_store_splice)(store, pos, removed, rows, n);
}

static void painted(GdkFrameClock *clock, GtkWindow *window) {
    static gboolean searched;
    GtkWidget *focus = gtk_window_get_focus(window);
    if (!input || !list || !focus || !gtk_widget_is_ancestor(focus, input))
        return;
    guint n = g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
    const char *query = gtk_editable_get_text(GTK_EDITABLE(input));
    // Observe only the disposable launcher's synthetic input, never another entry.
    if (n && g_object_get_data(G_OBJECT(window), "observe-selection")) {
        GtkWidget *row = gtk_widget_get_first_child(list);
        GtkWidget *line = row ? gtk_widget_get_first_child(row) : NULL;
        GtkWidget *title = line ? gtk_widget_get_first_child(gtk_widget_get_last_child(line)) : NULL;
        GtkWidget *third = row ? gtk_widget_get_next_sibling(row) : NULL;
        if (third) third = gtk_widget_get_next_sibling(third);
        graphene_rect_t box;
        int y = third && gtk_widget_compute_bounds(third, GTK_WIDGET(window), &box)
            ? (int)(box.origin.y + box.size.height / 2) : -1;
        if (GTK_IS_LABEL(title)) {
            GtkSingleSelection *model = GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
            fprintf(stderr, "selection|%u|%d|%s|%s\n", gtk_single_selection_get_selected(model),
                    y, query, gtk_label_get_text(GTK_LABEL(title)));
        }
    }
    if (!initial && !*query && n) {
        // Check rendered labels, not a placeholder or the logical catalog length.
        GtkWidget *row = gtk_widget_get_first_child(list);
        if (!row || !gtk_widget_get_mapped(row)) return;
        GtkWidget *line = gtk_widget_get_first_child(row);
        if (!line) return;
        GtkWidget *title = gtk_widget_get_first_child(gtk_widget_get_last_child(line));
        if (GTK_IS_LABEL(title) && !strcmp(gtk_label_get_text(GTK_LABEL(title)), "Zebra")) {
            g_atomic_int_set(&initial, TRUE);
            mark("recent");
            return;
        }
        if (!GTK_IS_LABEL(title) || strcmp(gtk_label_get_text(GTK_LABEL(title)), "Example 0000"))
            return;
        graphene_rect_t a, b;
        GtkWidget *second = gtk_widget_get_next_sibling(row);
        if (!second || !gtk_widget_compute_bounds(row, list, &a) ||
            !gtk_widget_compute_bounds(second, list, &b)) {
            mark("offscreen");
            return;
        }
        int height = b.origin.y - a.origin.y;
        int page = gtk_widget_get_height(gtk_widget_get_parent(list));
        if (height <= 0 || page <= 0 || n != (page + height - 1) / height) {
            fprintf(stderr, "unexpected first page: rows=%u height=%d page=%d\n", n, height, page);
            mark("offscreen");
        }
        g_atomic_int_set(&initial, TRUE);
        mark("paint");
    } else if (!searched && !strcmp(query, "z") && n == 1) {
        GtkWidget *row = gtk_widget_get_first_child(list);
        if (!row || !gtk_widget_get_mapped(row)) return;
        GtkWidget *line = gtk_widget_get_first_child(row);
        if (!line) return;
        GtkWidget *title = gtk_widget_get_first_child(gtk_widget_get_last_child(line));
        if (!GTK_IS_LABEL(title) || strcmp(gtk_label_get_text(GTK_LABEL(title)), "Zebra")) return;
        searched = TRUE;
        mark("updated");
    }
}

void gtk_window_present(GtkWindow *window) {
    g_autofree char *flag = g_build_filename(g_get_home_dir(), "observe-selection", NULL);
    if (launcher && g_file_test(flag, G_FILE_TEST_EXISTS))
        g_object_set_data(G_OBJECT(window), "observe-selection", GINT_TO_POINTER(1));
    mark("present");
    NEXT(gtk_window_present)(window);
    mark("shown");
    if (launcher)
        g_signal_connect_object(gtk_widget_get_frame_clock(GTK_WIDGET(window)), "after-paint",
                                G_CALLBACK(painted), window, G_CONNECT_AFTER);
}

// Fail if app icons are requested before the first focused text frame.
void gtk_image_set_from_gicon(GtkImage *image, GIcon *icon) {
    if (launcher && !initial && icon && gtk_widget_get_ancestor(GTK_WIDGET(image), GTK_TYPE_LIST_VIEW))
        mark("early_icon");
    NEXT(gtk_image_set_from_gicon)(image, icon);
}

GDesktopAppInfo *g_desktop_app_info_new(const char *id) {
    if (launcher && !g_atomic_int_get(&initial))
        mark("early_icon");
    return NEXT(g_desktop_app_info_new)(id);
}

void gtk_image_set_from_paintable(GtkImage *image, GdkPaintable *paintable) {
    static gboolean painted_icon;
    if (launcher && paintable && gtk_widget_get_ancestor(GTK_WIDGET(image), GTK_TYPE_LIST_VIEW)) {
        if (!initial)
            mark("early_icon");
        else if (!painted_icon) {
            painted_icon = TRUE;
            mark("icon");
        }
    }
    NEXT(gtk_image_set_from_paintable)(image, paintable);
}
