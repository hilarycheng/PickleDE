// Included only by the virtual login-seat guest, after its PID 1 and QEMU checks.
#include <sys/stat.h>
#include <sys/sysmacros.h>
static unsigned mode_width, mode_height;
static void udev_fixture(int fd, const char *kind) {
    struct stat st;
    CHECK(fstat(fd, &st) == 0);
    char path[128];
    snprintf(path, sizeof path, "/run/udev/data/c%u:%u", major(st.st_rdev), minor(st.st_rdev));
    FILE *out = fopen(path,"w");
    CHECK(out);
    fprintf(out, "I:1000\nE:ID_INPUT=1\nE:ID_INPUT_%s=1\nE:ID_SEAT=seat0\n",kind);
    CHECK(fclose(out) == 0);
    close(fd);
}

static void launch_seat(int keyboard_fd, int pointer_fd) {
    udev_fixture(keyboard_fd, "KEYBOARD");
    udev_fixture(pointer_fd, "MOUSE");
    setenv("SEATD_VTBOUND","0",1);
    setenv("LIBSEAT_BACKEND","seatd",1);
    setenv("SEATD_SOCK","/run/seatd.sock",1);
    setenv("HOME","/run",1);
    setenv("PATH","/bin:/usr/bin:/",1);
    setenv("XKB_CONFIG_ROOT","/usr/share/X11/xkb",1);
    pid_t server=fork();
    CHECK(server >= 0);
    if (!server) {
        execl("/seatd", "seatd", "-l", "info", (char *)NULL);
        _exit(127);
    }
    for(int i=0;i<200 && access("/run/seatd.sock",F_OK);i++) {
        CHECK(waitpid(server,NULL,WNOHANG)==0);
        usleep(10000);
    }
    CHECK(access("/run/seatd.sock",F_OK)==0);
}

static unsigned next_flip(int fd, uint32_t crtc, unsigned old) {
    for(int i=0;i<250;i++) {
        drmModeCrtcPtr state=drmModeGetCrtc(fd,crtc);
        if (state && state->mode_valid && state->buffer_id && state->buffer_id!=old) {
            CHECK(state->width==mode_width && state->height==mode_height);
            unsigned id=state->buffer_id;
            drmModeFreeCrtc(state);
            return id;
        }
        if(state) drmModeFreeCrtc(state);
        usleep(10000);
    }
    failed("timed out waiting for page flip",__LINE__);
    return 0;
}

static unsigned locks, unlocks, relative_motions;
static wl_fixed_t delta_x, delta_y, raw_x, raw_y;

static void locked(void *data, struct zwp_locked_pointer_v1 *lock) {
    CHECK(locks == unlocks);
    locks++;
}

static void unlocked(void *data, struct zwp_locked_pointer_v1 *lock) {
    CHECK(locks == unlocks + 1);
    unlocks++;
}

static void relative_motion(void *data, struct zwp_relative_pointer_v1 *pointer,
                            uint32_t hi, uint32_t lo, wl_fixed_t dx, wl_fixed_t dy,
                            wl_fixed_t dx_raw, wl_fixed_t dy_raw) {
    CHECK(hi || lo);
    delta_x = dx;
    delta_y = dy;
    raw_x = dx_raw;
    raw_y = dy_raw;
    relative_motions++;
}

static const struct zwp_relative_pointer_v1_listener relative_listener = {
    .relative_motion = relative_motion
};
static const struct zwp_locked_pointer_v1_listener lock_listener = {
    .locked = locked, .unlocked = unlocked
};

static void await_event(struct wl_display *client, const unsigned *count, unsigned previous,
                        const char *event) {
    for (int i = 0; i < 100 && *count == previous; i++) {
        usleep(20000);
        CHECK(wl_display_roundtrip(client) >= 0);
    }
    if (*count <= previous) failed(event, __LINE__);
}

static void check_locked_motion(struct wl_display *client, int mouse, int sign) {
    // Both axes exceed the 64x64 client. Raw motion must survive edge clipping.
    unsigned before = absolute_motions, relative_before = relative_motions;
    send_input(mouse, EV_REL, REL_X, sign * 768);
    send_input(mouse, EV_REL, REL_Y, -sign * 384);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    await_event(client, &relative_motions, relative_before, "missing relative motion");
    CHECK(wl_display_roundtrip(client) >= 0);
    CHECK(locks == unlocks + 1 && absolute_motions == before);
    CHECK(sign * delta_x > 0 && sign * delta_y < 0);
    CHECK(sign * raw_x > wl_fixed_from_int(64) && sign * raw_y < -wl_fixed_from_int(64));
}

static void test_pointer_lock(struct wl_display *client, struct wl_surface *surface,
                              struct wl_pointer *pointer, int mouse) {
    CHECK(relative_manager && constraints);
    struct zwp_relative_pointer_v1 *relative =
        zwp_relative_pointer_manager_v1_get_relative_pointer(relative_manager, pointer);
    CHECK(relative && zwp_relative_pointer_v1_add_listener(relative, &relative_listener, NULL) == 0);
    struct zwp_locked_pointer_v1 *lock = zwp_pointer_constraints_v1_lock_pointer(
        constraints, surface, pointer, NULL, ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT);
    CHECK(lock && zwp_locked_pointer_v1_add_listener(lock, &lock_listener, NULL) == 0);
    await_event(client, &locks, 0, "pointer lock not activated");
    check_locked_motion(client, mouse, 1);

    // Exclude the cursor, then reactivate the same persistent lock on commit.
    struct wl_region *region = wl_compositor_create_region(compositor);
    CHECK(region);
    zwp_locked_pointer_v1_set_region(lock, region);
    wl_surface_commit(surface);
    await_event(client, &unlocks, 0, "pointer remained locked outside its region");
    wl_region_add(region, 0, 0, 64, 64);
    zwp_locked_pointer_v1_set_region(lock, region);
    wl_region_destroy(region);
    wl_surface_commit(surface);
    await_event(client, &locks, 1, "persistent pointer lock not reactivated");
    check_locked_motion(client, mouse, -1);

    zwp_locked_pointer_v1_destroy(lock);
    zwp_relative_pointer_v1_destroy(relative);
    zwp_pointer_constraints_v1_destroy(constraints);
    zwp_relative_pointer_manager_v1_destroy(relative_manager);
    CHECK(wl_display_roundtrip(client) >= 0);
    unsigned before = absolute_motions;
    wl_fixed_t old_x = pointer_x;
    int direction = old_x < wl_fixed_from_int(32) ? 1 : -1;
    send_input(mouse, EV_REL, REL_X, direction * 4);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    await_event(client, &absolute_motions, before, "normal pointer motion did not resume");
    CHECK(direction * (pointer_x - old_x) > 0);
    fprintf(stderr, "Virtual persistent pointer lock, relative motion and release PASS\n");
}
