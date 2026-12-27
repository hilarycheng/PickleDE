// Follow the session's default output on the settings service's GLib main context.
#include <glib.h>
#include <pulse/glib-mainloop.h>
#include <pulse/pulseaudio.h>

static pa_glib_mainloop *loop;
static pa_context *client;
static guint refresh, reconnect, delay;

static void release(pa_operation *op) {
    if (op)
        pa_operation_unref(op);
}

static gboolean flag(pa_proplist *props, const char *key) {
    const char *value = pa_proplist_gets(props, key);
    return g_strcmp0(value, "true") == 0 || g_strcmp0(value, "1") == 0;
}

static void playback(pa_context *c, const pa_sink_input_info *stream, int end, void *data) {
    uint32_t target = GPOINTER_TO_UINT(data);
    if (end || !stream || refresh || stream->sink == target || stream->client == PA_INVALID_INDEX)
        return;
    // Avoid breaking filter chains, monitoring connections and encoded streams.
    pa_proplist *props = stream->proplist;
    const char *role = props ? pa_proplist_gets(props, PA_PROP_MEDIA_ROLE) : NULL;
    if (!props || (stream->format && !pa_format_info_is_pcm(stream->format)) ||
        (role && g_ascii_strcasecmp(role, "filter") == 0) ||
        g_strcmp0(pa_proplist_gets(props, PA_PROP_DEVICE_CLASS), "filter") == 0 ||
        pa_proplist_contains(props, "node.link-group") ||
        flag(props, "node.virtual") || flag(props, "stream.capture.sink") ||
        flag(props, "node.dont-move") || flag(props, "stream.dont-move"))
        return;
    // The server enforces any remaining move restrictions. Never retry a rejected move in a loop.
    release(pa_context_move_sink_input_by_index(c, stream->index, target, NULL, NULL));
}

static void output(pa_context *c, const pa_sink_info *sink, int end, void *unused) {
    (void)unused;
    if (!end && sink && !refresh && g_strcmp0(sink->name, "auto_null") != 0)
        release(pa_context_get_sink_input_info_list(c, playback, GUINT_TO_POINTER(sink->index)));
}

static gboolean check_output(gpointer unused) {
    (void)unused;
    refresh = 0;
    if (pa_context_get_state(client) == PA_CONTEXT_READY)
        release(pa_context_get_sink_info_by_name(client, "@DEFAULT_SINK@", output, NULL));
    return G_SOURCE_REMOVE;
}

static void schedule(void) {
    // Coalesce hotplug events and give the session manager time to restore its routing.
    if (!refresh)
        refresh = g_timeout_add(150, check_output, NULL);
}

static void changed(pa_context *c, pa_subscription_event_type_t event, uint32_t index, void *unused) {
    (void)c;
    (void)index;
    (void)unused;
    unsigned facility = event & PA_SUBSCRIPTION_EVENT_FACILITY_MASK;
    unsigned type = event & PA_SUBSCRIPTION_EVENT_TYPE_MASK;
    // Ignore volume changes and notifications from our own stream moves.
    if (facility == PA_SUBSCRIPTION_EVENT_SERVER ||
        (facility == PA_SUBSCRIPTION_EVENT_SINK && type != PA_SUBSCRIPTION_EVENT_CHANGE) ||
        (facility == PA_SUBSCRIPTION_EVENT_SINK_INPUT && type == PA_SUBSCRIPTION_EVENT_NEW))
        schedule();
}

static gboolean connect_server(gpointer unused);

static void retry(void) {
    if (!reconnect) {
        reconnect = g_timeout_add_seconds(delay, connect_server, NULL);
        delay = MIN(30, delay * 2);
    }
}

static void state_changed(pa_context *c, void *unused) {
    (void)unused;
    pa_context_state_t state = pa_context_get_state(c);
    if (state == PA_CONTEXT_READY) {
        delay = 1;
        pa_context_set_subscribe_callback(c, changed, NULL);
        release(pa_context_subscribe(c, PA_SUBSCRIPTION_MASK_SERVER | PA_SUBSCRIPTION_MASK_SINK |
                                    PA_SUBSCRIPTION_MASK_SINK_INPUT, NULL, NULL));
        schedule();
    } else if (state == PA_CONTEXT_FAILED || state == PA_CONTEXT_TERMINATED) {
        retry();
    }
}

static void disconnect_server(void) {
    g_clear_handle_id(&refresh, g_source_remove);
    if (client) {
        pa_context_set_state_callback(client, NULL, NULL);
        pa_context_set_subscribe_callback(client, NULL, NULL);
        pa_context_disconnect(client);
        pa_context_unref(client);
        client = NULL;
    }
}

static gboolean connect_server(gpointer unused) {
    (void)unused;
    reconnect = 0;
    disconnect_server();
    client = pa_context_new(pa_glib_mainloop_get_api(loop), "PickleDE Settings");
    if (client) {
        pa_context_set_state_callback(client, state_changed, NULL);
        if (pa_context_connect(client, NULL, PA_CONTEXT_NOAUTOSPAWN, NULL) == 0)
            return G_SOURCE_REMOVE;
    }
    retry();
    return G_SOURCE_REMOVE;
}

void picklede_follow_output(int enabled) {
    if (enabled && !loop) {
        loop = pa_glib_mainloop_new(NULL);
        delay = 1;
        connect_server(NULL);
    } else if (!enabled && loop) {
        g_clear_handle_id(&reconnect, g_source_remove);
        disconnect_server();
        pa_glib_mainloop_free(loop);
        loop = NULL;
    }
}
