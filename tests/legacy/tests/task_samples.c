// Exercise Linux sampling without opening a display or touching existing applications.
#include "../session/task-samples.c"
#include <sys/wait.h>

static void counters(void) {
    SystemSample total = {0};
    cpu_totals(&total, "cpu  55 3 12 100 20 4 1 5 123 456");
    g_assert_cmpuint(total.ticks, ==, 200);
    g_assert_cmpuint(total.idle, ==, 120);
    g_assert_cmpfloat(rate(900, 300, 2), ==, 300.);
    g_assert_cmpfloat(rate(1, 5, 1), ==, -1.);
    g_assert_cmpfloat(rate(2, 1, 0), ==, -1.);
    Task old = {.ticks = 12, .start = 10, .has_io = TRUE, .read_bytes = 110, .write_bytes = 90};
    Task next = {.ticks = 24, .start = 10, .has_io = TRUE, .read_bytes = 150, .write_bytes = 89};
    task_delta(&next, &old, 200, 2.);
    g_assert_cmpfloat(next.cpu, ==, 6.);
    g_assert_cmpfloat(next.reads, ==, 20.);
    g_assert_cmpfloat(next.writes, ==, -1.);
    next.start++;
    next.cpu = next.reads = -1.;
    task_delta(&next, &old, 200, 2.);
    g_assert_cmpfloat(next.cpu, ==, -1.);
    g_assert_cmpfloat(next.reads, ==, -1.);
}

static void names(void) {
    Task task;
    char line[] = "100 (A ) name\n(b) S 103 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24";
    g_assert_true(parse_task(&task, line));
    g_assert_cmpstr(task.name, ==, "A ) name (b");
    g_assert_cmpint(task.state, ==, 'S');
    g_assert_cmpint(task.parent, ==, 103);
    g_assert_cmpuint(task.ticks, ==, 29);
    g_assert_cmpuint(task.start, ==, 22);
    g_assert_cmpuint(task.rss, ==, 24U * getpagesize());
    char broken[] = "10 (truncated) R 1";
    g_assert_false(parse_task(&task, broken));
    char invalid[] = "100 (\xff) R 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21";
    g_assert_true(parse_task(&task, invalid));
    g_assert_true(g_utf8_validate(task.name, -1, NULL));
    char long_name[320];
    g_snprintf(long_name, sizeof long_name, "100 (%094d€) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21", 0);
    g_assert_true(parse_task(&task, long_name));
    g_assert_true(g_utf8_validate(task.name, -1, NULL));
    g_assert_cmpuint(strlen(task.name), ==, 94);
}

static void snapshots(void) {
    g_assert_false(task_can_end(NULL));
    g_assert_cmpint(task_open(NULL), ==, -1);
    g_assert_cmpint(errno, ==, EPERM);
    SystemSample first, second;
    system_sample(&first, NULL);
    g_assert_cmpfloat(first.cpu, ==, -1.);
    g_assert_cmpfloat(first.reads, ==, -1.);
    g_assert_cmpfloat(first.rx, ==, -1.);
    g_assert_cmpuint(first.cores, >, 0);
    g_assert_cmpuint(first.total, >, 0);
    g_assert_cmpfloat(first.ram, >=, 0.);
    g_assert_cmpfloat(first.ram, <=, 100.);
    TaskList list = {.tasks = g_hash_table_new_full(g_direct_hash, g_direct_equal, NULL, g_free)};
    g_assert_true(task_list_sample(&list, &first));
    Task *self = g_hash_table_lookup(list.tasks, GINT_TO_POINTER(getpid()));
    g_assert_nonnull(self);
    g_assert_cmpint(self->parent, ==, getppid());
    g_assert_false(task_can_end(self));
    g_assert_cmpint(task_open(self), ==, -1);
    g_hash_table_insert(list.tasks, GINT_TO_POINTER(-1), g_new0(Task, 1));
    g_usleep(30000);
    system_sample(&second, &first);
    g_assert_true(task_list_sample(&list, &second));
    g_assert_false(g_hash_table_contains(list.tasks, GINT_TO_POINTER(-1)));
    self = g_hash_table_lookup(list.tasks, GINT_TO_POINTER(getpid()));
    g_assert_nonnull(self);
    if (second.ticks > first.ticks)
        g_assert_cmpfloat(self->cpu, >=, 0.);
    if (self->has_io) {
        g_assert_cmpfloat(self->reads, >=, 0.);
        g_assert_cmpfloat(self->writes, >=, 0.);
    }
    g_hash_table_unref(list.tasks);
}

static void end_fixture(void) {
    if (!getuid() || g_getenv("PICKLEDE_PREVIEW_DIR")) {
        g_test_skip("End task requires an unprivileged, non-preview test process");
        return;
    }
    int pipefd[2];
    g_assert_cmpint(pipe(pipefd), ==, 0);
    pid_t pid = fork();
    g_assert_cmpint(pid, >=, 0);
    if (pid == 0) {
        close(pipefd[1]);
        char byte;
        ssize_t count = read(pipefd[0], &byte, 1);
        _exit(count != 0);
    }
    close(pipefd[0]);
    Task fixture;
    g_assert_true(read_task(pid, &fixture, FALSE));
    g_assert_true(task_can_end(&fixture));
    Task protected = fixture;
    protected.uid = 0;
    g_assert_false(task_can_end(&protected));
    protected = fixture;
    g_strlcpy(protected.name, "picklede", sizeof protected.name);
    g_assert_false(task_can_end(&protected));
    g_setenv("PICKLEDE_PREVIEW_DIR", "/preview", TRUE);
    g_assert_false(task_can_end(&fixture));
    g_unsetenv("PICKLEDE_PREVIEW_DIR");
    Task changed = fixture;
    changed.start++;
    g_assert_cmpint(task_open(&changed), ==, -1);
    int fd = task_open(&fixture);
    g_assert_cmpint(fd, >=, 0);
    g_assert_cmpint(task_end(fd, &changed), ==, -1);
    g_assert_cmpint(waitpid(pid, NULL, WNOHANG), ==, 0);
    g_assert_cmpint(task_end(fd, &fixture), ==, 0);
    int status;
    g_assert_cmpint(waitpid(pid, &status, 0), ==, pid);
    g_assert_true(WIFSIGNALED(status));
    g_assert_cmpint(WTERMSIG(status), ==, SIGTERM);
    g_assert_cmpint(task_end(fd, &fixture), ==, -1);
    close(fd);
    close(pipefd[1]);
}

int main(int argc, char **argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/task-manager/counters", counters);
    g_test_add_func("/task-manager/names", names);
    g_test_add_func("/task-manager/snapshots", snapshots);
    g_test_add_func("/task-manager/end-fixture", end_fixture);
    return g_test_run();
}
