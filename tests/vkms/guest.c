// Guest PID 1 for the headless virtual KMS acceptance test.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/uinput.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wayland-client.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include "xdg-shell.h"

static void failed(const char *expr, int line) {
    fprintf(stderr, "Virtual seat failure at %d (%s), errno %d\n", line, expr, errno);
    exit(1);
}
#define CHECK(test) do { if (!(test)) failed(#test, __LINE__); } while (0)

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct xdg_wm_base *shell;
static struct wl_seat *seat;
static int configured, entered, pressed, released, keys;

static void global(void *data, struct wl_registry *r, uint32_t name, const char *type, uint32_t version) {
    if (!strcmp(type, "wl_compositor"))
        compositor = wl_registry_bind(r, name, &wl_compositor_interface, 3);
    if (!strcmp(type, "wl_shm"))
        shm = wl_registry_bind(r, name, &wl_shm_interface, 1);
    if (!strcmp(type, "wl_seat"))
        seat = wl_registry_bind(r, name, &wl_seat_interface, 3);
    if (!strcmp(type, "xdg_wm_base"))
        shell = wl_registry_bind(r, name, &xdg_wm_base_interface, 1);
}
static void removed(void *d, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener registry_listener = {global, removed};

static void configure(void *d, struct xdg_surface *s, uint32_t serial) {
    xdg_surface_ack_configure(s, serial);
    configured++;
}
static const struct xdg_surface_listener xdg_listener = {configure};
static void map_key(void *d, struct wl_keyboard *k, uint32_t fmt, int fd, uint32_t size) {
    close(fd);
}
static void focus(void *d, struct wl_keyboard *k, uint32_t serial, struct wl_surface *s, struct wl_array *a) {
    entered++;
}
static void leave(void *d, struct wl_keyboard *k, uint32_t serial, struct wl_surface *s) {}
static void key(void *d, struct wl_keyboard *k, uint32_t serial, uint32_t time, uint32_t code, uint32_t down) {
    CHECK(code == KEY_A && down == (keys == 0));
    keys++;
}
static void mods(void *d, struct wl_keyboard *k, uint32_t serial, uint32_t a, uint32_t b, uint32_t c, uint32_t g) {}
static const struct wl_keyboard_listener keyboard_listener = {
    .keymap=map_key, .enter=focus, .leave=leave, .key=key, .modifiers=mods
};

static int moved;
static void pointer_enter(void *d, struct wl_pointer *p, uint32_t serial, struct wl_surface *s,
                          wl_fixed_t x, wl_fixed_t y) {}
static void pointer_leave(void *d, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {}
static void motion(void *d, struct wl_pointer *p, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
    if (wl_fixed_to_int(x) == 12 && wl_fixed_to_int(y) == 7) moved++;
}
static void button(void *d, struct wl_pointer *p, uint32_t serial, uint32_t time, uint32_t code, uint32_t down) {
    CHECK(code == BTN_LEFT);
    if (down) pressed++;
    else released++;
}
static const struct wl_pointer_listener pointer_listener = {
    .enter=pointer_enter, .leave=pointer_leave, .motion=motion, .button=button
};

static int device(int mouse, int *writer) {
    int fd = open("/dev/uinput", O_WRONLY | O_NONBLOCK | O_CLOEXEC);
    CHECK(fd >= 0);
    CHECK(ioctl(fd, UI_SET_EVBIT, EV_KEY) == 0);
    CHECK(ioctl(fd, UI_SET_KEYBIT, mouse ? BTN_LEFT : KEY_A) == 0);
    if (mouse) {
        CHECK(ioctl(fd, UI_SET_EVBIT, EV_REL) == 0);
        CHECK(ioctl(fd, UI_SET_RELBIT, REL_X) == 0);
        CHECK(ioctl(fd, UI_SET_RELBIT, REL_Y) == 0);
    }
    struct uinput_setup setup = {.id.bustype = BUS_VIRTUAL};
    snprintf(setup.name, sizeof setup.name, "PickleDE guest %s", mouse ? "mouse" : "keyboard");
    CHECK(ioctl(fd, UI_DEV_SETUP, &setup) == 0);
    CHECK(ioctl(fd, UI_DEV_CREATE) == 0);
    *writer = fd;
    for (int tries=0; tries<40; tries++) {
        for (int i=0; i<16; i++) {
            char path[64], name[128] = {0};
            snprintf(path, sizeof path, "/dev/input/event%d", i);
            int input = open(path, O_RDONLY | O_NONBLOCK);
            if (input < 0) continue;
            if (ioctl(input, EVIOCGNAME(sizeof name), name) > 0 && !strcmp(name, setup.name))
                return input;
            close(input);
        }
        usleep(25000);
    }
    return -1;
}

static void send_input(int fd, int type, int code, int value) {
    struct input_event event = {.type=type, .code=code, .value=value};
    CHECK(write(fd, &event, sizeof event) == sizeof event);
}

static void check_input_flags(pid_t server, int fd) {
    char path[64], line[128];
    snprintf(path, sizeof path, "/proc/%d/fdinfo/%d", server, fd);
    FILE *info = fopen(path, "r");
    CHECK(info);
    unsigned flags = 0;
    while (fgets(line, sizeof line, info))
        if (sscanf(line, "flags: %o", &flags) == 1) break;
    fclose(info);
    CHECK((flags & O_CLOEXEC) && (flags & O_NONBLOCK));
}

static unsigned framebuffer(int lease, uint32_t crtc) {
    drmModeCrtcPtr state = drmModeGetCrtc(lease, crtc);
    CHECK(state && state->mode_valid && state->width == 1280 && state->height == 720);
    unsigned id = state->buffer_id;
    CHECK(id != 0);
    drmModeFreeCrtc(state);
    return id;
}

// Read the pixels scanned out by vkms, independently of the compositor's screenshot path.
static void verify_pixels(int drm, unsigned id, const uint32_t *expected) {
    drmModeFB2Ptr frame = drmModeGetFB2(drm, id);
    CHECK(frame && frame->width == 1280 && frame->height == 720 && frame->handles[0]);
    CHECK(frame->pitches[0] >= 1280 * 4 && frame->offsets[0] == 0);
    uint64_t offset;
    CHECK(drmModeMapDumbBuffer(drm, frame->handles[0], &offset) == 0);
    size_t bytes = frame->pitches[0] * frame->height;
    void *image = mmap(NULL, bytes, PROT_READ, MAP_SHARED, drm, offset);
    CHECK(image != MAP_FAILED);
    for (int y = 0; y < 64; y++) {
        const uint32_t *row = (const uint32_t *)((const char *)image + y * frame->pitches[0]);
        for (int x = 0; x < 64; x++)
            CHECK((row[x] & 0xffffff) == expected[y * 64 + x]);
    }
    CHECK(munmap(image, bytes) == 0);
    CHECK(drmCloseBufferHandle(drm, frame->handles[0]) == 0);
    drmModeFreeFB2(frame);
}

static void test(void) {
    int module = open("/vkms.ko", O_RDONLY | O_CLOEXEC);
    CHECK(module >= 0 && syscall(SYS_finit_module, module, "", 0) == 0);
    close(module);
    int drm = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    CHECK(drm >= 0);
    drmVersionPtr version = drmGetVersion(drm);
    CHECK(version && !strcmp(version->name, "vkms"));
    drmModeResPtr res = drmModeGetResources(drm);
    CHECK(res && res->count_crtcs == 1 && res->count_connectors == 1);
    uint32_t ids[] = {res->connectors[0], res->crtcs[0]}, lessee;
    drmModeConnectorPtr conn = drmModeGetConnector(drm, ids[0]);
    CHECK(conn && conn->connection == DRM_MODE_CONNECTED);
    int lease = drmModeCreateLease(drm, ids, 2, O_CLOEXEC, &lessee);
    CHECK(lease >= 0 && fcntl(lease, F_SETFL, O_NONBLOCK) == 0);
    fprintf(stderr, "Virtual KMS lease %u established\n", lessee);
    int kbd, mouse;
    int keyboard_fd = device(0, &kbd), pointer_fd = device(1, &mouse);
    CHECK(keyboard_fd >= 0 && pointer_fd >= 0);
    setenv("XDG_RUNTIME_DIR", "/run", 1);
    setenv("XDG_CONFIG_HOME", "/run", 1);
    pid_t pid = fork();
    CHECK(pid >= 0);
    if (!pid) {
        char keyboard[16], pointer[16];
        snprintf(keyboard,sizeof keyboard,"%d",keyboard_fd);
        snprintf(pointer,sizeof pointer,"%d",pointer_fd);
        CHECK(dup2(lease, STDIN_FILENO) == 0);
        execl("/picklede", "picklede", "--serve", "--drm-lease-stdin",
              "--keyboard-fd", keyboard, "--pointer-fd", pointer, (char *)NULL);
        _exit(127);
    }
    for (int i=0; i<250 && access("/run/picklede-0", F_OK); i++) {
        CHECK(waitpid(pid, NULL, WNOHANG) == 0);
        usleep(40000);
    }
    struct wl_display *client = wl_display_connect("picklede-0");
    CHECK(client);
    // The original descriptors came through exec without close-on-exec.
    check_input_flags(pid, keyboard_fd);
    check_input_flags(pid, pointer_fd);
    fprintf(stderr, "Virtual evdev descriptors marked close-on-exec\n");
    struct wl_registry *globals = wl_display_get_registry(client);
    wl_registry_add_listener(globals, &registry_listener, NULL);
    CHECK(wl_display_roundtrip(client) >= 0 && compositor && seat && shm && shell);
    wl_keyboard_add_listener(wl_seat_get_keyboard(seat), &keyboard_listener, NULL);
    wl_pointer_add_listener(wl_seat_get_pointer(seat), &pointer_listener, NULL);
    struct wl_surface *surface = wl_compositor_create_surface(compositor);
    struct xdg_surface *xdg = xdg_wm_base_get_xdg_surface(shell, surface);
    xdg_surface_add_listener(xdg, &xdg_listener, NULL);
    xdg_surface_get_toplevel(xdg);
    wl_surface_commit(surface);
    CHECK(wl_display_roundtrip(client) >= 0 && configured);
    unsigned first = framebuffer(lease, ids[1]);
    int pixels = memfd_create("guest-window", MFD_CLOEXEC);
    uint32_t expected[64*64] = {0};
    const int size = sizeof expected;
    CHECK(pixels >= 0 && ftruncate(pixels, 7*size) == 0);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, pixels, 7*size);
    struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool,0,64,64,256,WL_SHM_FORMAT_XRGB8888);
    wl_surface_attach(surface, buffer, 0, 0);
    wl_surface_damage(surface, 0, 0, 64, 64);
    wl_surface_commit(surface);
    CHECK(wl_display_roundtrip(client) >= 0);
    unsigned second = framebuffer(lease, ids[1]);
    CHECK(first != second);
    fprintf(stderr, "Virtual 1280x720 page flip %u -> %u\n", first, second);
    for (int i = 1; i <= 6; i++) {
        int x = i * 9, y = i <= 4 ? i * 13 : i;
        expected[y*64+x] = (0x35180e * i) & 0xffffff;
        if (i > 4)
            expected[(63-y)*64 + (63-x)] = 0x123504 * i;
        CHECK(pwrite(pixels, expected, size, i * size) == size);
        struct wl_buffer *next = wl_shm_pool_create_buffer(pool, i*size, 64, 64, 256, WL_SHM_FORMAT_XRGB8888);
        wl_surface_attach(surface, next, 0, 0);
        wl_surface_damage(surface, x, y, 1, 1);
        if (i > 4)
            wl_surface_damage(surface, 63-x, 63-y, 1, 1);
        wl_surface_commit(surface);
        CHECK(wl_display_roundtrip(client) >= 0);
        unsigned current = framebuffer(lease, ids[1]);
        CHECK(current == (i % 2 ? first : second));
        verify_pixels(drm, current, expected);
    }
    fprintf(stderr, "Virtual KMS retained four single and two paired updates across both buffers\n");
    send_input(mouse, EV_REL, REL_X, 12);
    send_input(mouse, EV_REL, REL_Y, 7);
    send_input(mouse, EV_KEY, BTN_LEFT, 1);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    send_input(mouse, EV_KEY, BTN_LEFT, 0);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    for (int i=0; i<20 && !entered; i++) {
        usleep(30000);
        CHECK(wl_display_roundtrip(client) >= 0);
    }
    CHECK(moved && entered && pressed && released);
    send_input(kbd, EV_KEY, KEY_A, 1);
    send_input(kbd, EV_SYN, SYN_REPORT, 0);
    send_input(kbd, EV_KEY, KEY_A, 0);
    send_input(kbd, EV_SYN, SYN_REPORT, 0);
    for (int i=0; i<20 && keys<2; i++) {
        usleep(30000);
        CHECK(wl_display_roundtrip(client) >= 0);
    }
    CHECK(keys == 2);
    fprintf(stderr, "Virtual evdev motion, click, focus and key events delivered\n");
    CHECK(kill(pid,SIGTERM)==0);
    int status;
    CHECK(waitpid(pid,&status,0)==pid && WIFEXITED(status) && WEXITSTATUS(status)==0);
    drmModeCrtcPtr after = drmModeGetCrtc(lease, ids[1]);
    CHECK(after && !after->mode_valid && !after->buffer_id);
    CHECK(access("/run/picklede-0", F_OK) != 0);
}

int main(void) {
    // Never run the device fixture as a regular host process.
    if (getpid() != 1 || !getenv("PICKLEDE_TEST_GUEST") || access("/vkms.ko", R_OK))
        return 2;
    if (mount("devtmpfs","/dev","devtmpfs",0,NULL) != 0) return 3;
    int serial = open("/dev/ttyS0", O_RDWR);
    if (serial < 0) return 4;
    for (int i=0; i<3; i++) dup2(serial,i);
    CHECK(mount("proc","/proc","proc",0,NULL) == 0);
    CHECK(mount("sysfs","/sys","sysfs",0,NULL) == 0);
    FILE *vendor = fopen("/sys/class/dmi/id/sys_vendor","r");
    char name[64];
    CHECK(vendor && fgets(name,sizeof name,vendor) && !strcmp(name,"QEMU\n"));
    pid_t worker = fork();
    CHECK(worker >= 0);
    if (!worker) {
        test();
        _exit(0);
    }
    int status;
    if (waitpid(worker,&status,0)==worker && WIFEXITED(status) && WEXITSTATUS(status)==0)
        fprintf(stderr, "PickleDE virtual seat PASS\n");
    else
        fprintf(stderr, "PickleDE virtual seat FAILED\n");
    reboot(RB_POWER_OFF);
    return 1;
}
