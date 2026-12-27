// Read only counters and process names. Never read process arguments or environments.
#define _GNU_SOURCE
#include "task-samples.h"

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <inttypes.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/pidfd.h>
#include <sys/stat.h>
#include <unistd.h>

static double rate(guint64 value, guint64 before, double seconds) {
    return seconds > 0 && value >= before ? (value - before) / seconds : -1;
}

static void cpu_totals(SystemSample *s, const char *line) {
    guint64 ticks[8] = {0};
    const char *p = line + 4;
    for (int i = 0; i < 8; ++i) {
        char *end;
        ticks[i] = g_ascii_strtoull(p, &end, 10);
        if (end == p && i < 4)
            return;
        p = end;
    }
    // Guest time is already included in the user and nice counters.
    for (int i = 0; i < 8; ++i)
        s->ticks += ticks[i];
    s->idle = ticks[3] + ticks[4];
}

static void memory(SystemSample *s) {
    FILE *f = fopen("/proc/meminfo", "re");
    if (!f)
        return;
    char line[256];
    gboolean available = FALSE;
    while (fgets(line, sizeof line, f)) {
        char key[32];
        guint64 kib;
        if (sscanf(line, "%31[^:]: %" SCNu64, key, &kib) != 2)
            continue;
        if (!strcmp(key, "MemTotal"))
            s->total = kib * 1024;
        else if (!strcmp(key, "MemAvailable")) {
            s->available = kib * 1024;
            available = TRUE;
        } else if (!strcmp(key, "SwapTotal"))
            s->swap = kib * 1024;
        else if (!strcmp(key, "SwapFree"))
            s->swap_free = kib * 1024;
    }
    fclose(f);
    if (available && s->total && s->available <= s->total)
        s->ram = 100. * (s->total - s->available) / s->total;
}

static void disk_totals(SystemSample *s) {
    FILE *f = fopen("/proc/diskstats", "re");
    if (!f)
        return;
    char line[1024], disk[96], path[128];
    while (fgets(line, sizeof line, f)) {
        guint64 in, out;
        if (sscanf(line, "%*u %*u %95s %*s %*s %" SCNu64 " %*s %*s %*s %" SCNu64,
                   disk, &in, &out) != 3)
            continue;
        // Count each underlying drive once. Skip partitions, loop and stacked devices.
        g_snprintf(path, sizeof path, "/sys/block/%s/device", disk);
        if (access(path, F_OK) != 0)
            continue;
        s->read_bytes += in * 512;
        s->write_bytes += out * 512;
        s->disk = TRUE;
    }
    fclose(f);
}

static void network_totals(SystemSample *s) {
    FILE *f = fopen("/proc/net/dev", "re");
    if (!f)
        return;
    char line[1024];
    while (fgets(line, sizeof line, f)) {
        char *start = strchr(line, ':');
        if (!start)
            continue;
        *start++ = '\0';
        guint64 in, out;
        if (strcmp(g_strstrip(line), "lo") &&
            sscanf(start, "%" SCNu64 " %*s %*s %*s %*s %*s %*s %*s %" SCNu64, &in, &out) == 2) {
            s->rx_bytes += in;
            s->tx_bytes += out;
            s->network = TRUE;
        }
    }
    fclose(f);
}

void system_sample(SystemSample *s, const SystemSample *prev) {
    *s = (SystemSample){.time = g_get_monotonic_time(), .cpu = -1, .ram = -1,
                       .reads = -1, .writes = -1, .rx = -1, .tx = -1};
    FILE *f = fopen("/proc/stat", "re");
    if (f) {
        char line[512];
        if (fgets(line, sizeof line, f) && g_str_has_prefix(line, "cpu "))
            cpu_totals(s, line);
        while (fgets(line, sizeof line, f) && g_str_has_prefix(line, "cpu"))
            ++s->cores;
        fclose(f);
    }
    memory(s);
    disk_totals(s);
    network_totals(s);
    if (!prev)
        return;
    if (prev->ticks && s->ticks > prev->ticks && s->idle >= prev->idle) {
        guint64 elapsed = s->ticks - prev->ticks;
        s->cpu = 100. * (elapsed - MIN(s->idle - prev->idle, elapsed)) / elapsed;
    }
    double seconds = (s->time - prev->time) / 1e6;
    if (s->disk && prev->disk) {
        s->reads = rate(s->read_bytes, prev->read_bytes, seconds);
        s->writes = rate(s->write_bytes, prev->write_bytes, seconds);
    }
    if (s->network && prev->network) {
        s->rx = rate(s->rx_bytes, prev->rx_bytes, seconds);
        s->tx = rate(s->tx_bytes, prev->tx_bytes, seconds);
    }
}

static gboolean read_file(int dir, const char *name, char *buf, size_t size) {
    int fd = openat(dir, name, O_RDONLY | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0)
        return FALSE;
    ssize_t len = read(fd, buf, size - 1);
    close(fd);
    if (len <= 0)
        return FALSE;
    buf[len] = '\0';
    return TRUE;
}

static gboolean parse_task(Task *task, char *stat) {
    // The comm field may contain whitespace, newlines and closing parentheses.
    char *name = strchr(stat, '('), *last = strrchr(stat, ')');
    if (!name || !last || last <= name || last[1] != ' ')
        return FALSE;
    *last = '\0';
    ++name;
    for (char *p = name; *p; ++p)
        if (g_ascii_iscntrl(*p))
            *p = ' ';
    if (g_utf8_validate(name, -1, NULL))
        g_strlcpy(task->name, name, sizeof task->name);
    else {
        g_autofree char *clean = g_utf8_make_valid(name, -1);
        g_strlcpy(task->name, clean, sizeof task->name);
    }
    const char *end;
    if (!g_utf8_validate(task->name, -1, &end))
        task->name[end - task->name] = '\0';
    guint64 user, kernel;
    gint64 pages;
    if (sscanf(last + 2, "%c %d %*s %*s %*s %*s %*s %*s %*s %*s %*s "
               "%" SCNu64 " %" SCNu64 " %*s %*s %*s %*s %*s %*s "
               "%" SCNu64 " %*s %" SCNd64,
               &task->state, &task->parent, &user, &kernel, &task->start, &pages) != 6)
        return FALSE;
    task->ticks = user + kernel;
    task->rss = (guint64)MAX(pages, 0) * (guint64)getpagesize();
    return TRUE;
}

static gboolean read_task(pid_t pid, Task *task, gboolean include_io) {
    char path[48], buf[2048];
    struct stat info;
    g_snprintf(path, sizeof path, "/proc/%d", pid);
    int fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0)
        return FALSE;
    *task = (Task){.pid = pid, .cpu = -1, .reads = -1, .writes = -1, .current = TRUE};
    gboolean valid = fstat(fd, &info) == 0 && read_file(fd, "stat", buf, sizeof buf) &&
                     parse_task(task, buf);
    if (valid) {
        task->uid = info.st_uid;
        if (include_io && read_file(fd, "io", buf, sizeof buf)) {
            const char *r = strstr(buf, "\nread_bytes: ");
            const char *w = strstr(buf, "\nwrite_bytes: ");
            if (r && w) {
                task->read_bytes = g_ascii_strtoull(r + 13, NULL, 10);
                task->write_bytes = g_ascii_strtoull(w + 14, NULL, 10);
                task->has_io = TRUE;
            }
        }
    }
    close(fd);
    return valid;
}

static void task_delta(Task *next, const Task *old, guint64 ticks, double elapsed) {
    if (next->start != old->start)
        return;
    if (ticks && next->ticks >= old->ticks)
        next->cpu = MIN(100., 100. * (next->ticks - old->ticks) / ticks);
    if (next->has_io && old->has_io) {
        next->reads = rate(next->read_bytes, old->read_bytes, elapsed);
        next->writes = rate(next->write_bytes, old->write_bytes, elapsed);
    }
}

gboolean task_list_sample(TaskList *list, const SystemSample *now) {
    DIR *dir = opendir("/proc");
    if (!dir)
        return FALSE;
    guint64 ticks = now->ticks > list->ticks && list->ticks ? now->ticks - list->ticks : 0;
    double elapsed = (now->time - list->time) / 1e6;
    struct dirent *entry;
    while ((entry = readdir(dir))) {
        if (!g_ascii_isdigit(entry->d_name[0]))
            continue;
        pid_t pid = atoi(entry->d_name);
        Task next;
        if (!read_task(pid, &next, TRUE))
            continue;
        Task *record = g_hash_table_lookup(list->tasks, GINT_TO_POINTER(pid));
        if (record)
            task_delta(&next, record, ticks, elapsed);
        else {
            record = g_new(Task, 1);
            g_hash_table_insert(list->tasks, GINT_TO_POINTER(pid), record);
        }
        *record = next;
    }
    closedir(dir);
    GHashTableIter it;
    gpointer value;
    g_hash_table_iter_init(&it, list->tasks);
    while (g_hash_table_iter_next(&it, NULL, &value)) {
        Task *task = value;
        if (!task->current)
            g_hash_table_iter_remove(&it);
        else
            task->current = FALSE;
    }
    list->time = now->time;
    list->ticks = now->ticks;
    return TRUE;
}

// Never send a numeric PID signal after displaying a confirmation dialog.
gboolean task_can_end(const Task *task) {
    static const char *const protected[] = {
        "picklede", "picklede-sessio", "picklede-task-m", "sway", "swaylock",
        "systemd", "dbus-daemon", "dbus-broker", "Xwayland"
    };
    if (!task || task->pid <= 1 || task->pid == getpid() || task->pid == getppid() ||
        task->uid == 0 || task->uid != getuid() || task->state == 'Z' || task->state == 'X' ||
        g_getenv("PICKLEDE_PREVIEW_DIR"))
        return FALSE;
    for (guint i = 0; i < G_N_ELEMENTS(protected); ++i)
        if (!strcmp(task->name, protected[i]))
            return FALSE;
    return TRUE;
}

static gboolean same_task(const Task *task) {
    Task current;
    if (!read_task(task->pid, &current, FALSE) || current.start != task->start ||
        strcmp(current.name, task->name)) {
        errno = ESRCH;
        return FALSE;
    }
    if (!task_can_end(&current)) {
        errno = EPERM;
        return FALSE;
    }
    return TRUE;
}

int task_open(const Task *task) {
    if (!task_can_end(task)) {
        errno = EPERM;
        return -1;
    }
    int fd = pidfd_open(task->pid, 0);
    if (fd >= 0 && !same_task(task)) {
        int failure = errno;
        close(fd);
        errno = failure;
        return -1;
    }
    return fd;
}

int task_end(int fd, const Task *task) {
    return same_task(task) ? pidfd_send_signal(fd, SIGTERM, NULL, 0) : -1;
}
