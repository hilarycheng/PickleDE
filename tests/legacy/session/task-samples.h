// Linux counters shared by the two Task Manager views.
#pragma once

#include <glib.h>
#include <sys/types.h>

typedef struct {
    pid_t pid, parent;
    uid_t uid;
    char name[96], state;
    guint64 start, ticks, rss, read_bytes, write_bytes;
    double cpu, reads, writes;
    gboolean has_io, current;
} Task;

typedef struct {
    gint64 time;
    guint64 ticks, idle, total, available, swap, swap_free;
    guint64 read_bytes, write_bytes, rx_bytes, tx_bytes;
    unsigned cores;
    gboolean disk, network;
    double cpu, ram, reads, writes, rx, tx;
} SystemSample;

typedef struct {
    GHashTable *tasks;
    gint64 time;
    guint64 ticks;
} TaskList;

void system_sample(SystemSample *out, const SystemSample *previous);
gboolean task_list_sample(TaskList *list, const SystemSample *now);
gboolean task_can_end(const Task *task);
int task_open(const Task *task);
int task_end(int fd, const Task *task);
