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
#include <sys/socket.h>
#include <sys/syscall.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <unistd.h>
#include <wayland-client.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#ifdef TEST_VIRGL
#include <virtgpu_drm.h>
#endif
#include "xdg-shell.h"
#ifdef TEST_DIRECT
#include "pointer-constraints-unstable-v1.h"
#include "relative-pointer-unstable-v1.h"
static struct zwp_pointer_constraints_v1 *constraints;
static struct zwp_relative_pointer_manager_v1 *relative_manager;
static unsigned absolute_motions;
static wl_fixed_t pointer_x, pointer_y;
static uint32_t pointer_serial;
#endif

static void failed(const char *expr, int line) {
    fprintf(stderr, "Virtual seat failure at %d (%s), errno %d\n", line, expr, errno);
    exit(1);
}
#define CHECK(test) do { if (!(test)) failed(#test, __LINE__); } while (0)

static struct wl_compositor *compositor;
static struct wl_shm *shm;
static struct xdg_wm_base *shell;
static struct wl_seat *seat;
static int configured, entered, keys;
static unsigned pressed, released;

static void global(void *data, struct wl_registry *r, uint32_t name, const char *type, uint32_t version) {
    if (!strcmp(type, "wl_compositor"))
        compositor = wl_registry_bind(r, name, &wl_compositor_interface, 3);
    if (!strcmp(type, "wl_shm"))
        shm = wl_registry_bind(r, name, &wl_shm_interface, 1);
    if (!strcmp(type, "wl_seat"))
        seat = wl_registry_bind(r, name, &wl_seat_interface, 3);
    if (!strcmp(type, "xdg_wm_base"))
        shell = wl_registry_bind(r, name, &xdg_wm_base_interface, 1);
#ifdef TEST_DIRECT
    if (!strcmp(type, zwp_pointer_constraints_v1_interface.name))
        constraints = wl_registry_bind(r, name, &zwp_pointer_constraints_v1_interface, 1);
    if (!strcmp(type, zwp_relative_pointer_manager_v1_interface.name))
        relative_manager = wl_registry_bind(r, name, &zwp_relative_pointer_manager_v1_interface, 1);
#endif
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
                          wl_fixed_t x, wl_fixed_t y) {
#ifdef TEST_DIRECT
    pointer_serial = serial;
#endif
}
static void pointer_leave(void *d, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {}
static void motion(void *d, struct wl_pointer *p, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
#ifdef TEST_DIRECT
    absolute_motions++;
    pointer_x = x;
    pointer_y = y;
    if (wl_fixed_to_int(x) > 0 && wl_fixed_to_int(y) > 0) moved++;
#else
    if (wl_fixed_to_int(x) == 12 && wl_fixed_to_int(y) == 7) moved++;
#endif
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

#ifdef TEST_DIRECT
#include "direct.h"
#else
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

#endif
// Read the active KMS framebuffer, independently of the compositor's screenshot path.
static void verify_pixels(int drm, unsigned id, const uint32_t *expected, unsigned left, unsigned top) {
    drmModeFB2Ptr frame = drmModeGetFB2(drm, id);
#ifdef TEST_DIRECT
    CHECK(frame && frame->width==mode_width && frame->height==mode_height && frame->handles[0]);
    CHECK(frame->pitches[0]>=mode_width*4 && frame->offsets[0]==0);
#else
    CHECK(frame && frame->width == 1280 && frame->height == 720 && frame->handles[0]);
    CHECK(frame->pitches[0] >= 1280 * 4 && frame->offsets[0] == 0);
#endif
    uint64_t offset;
#ifdef TEST_VIRGL
    // A 3D resource lives on the virtual GPU. Synchronize its guest backing before mapping.
    uint32_t handle = frame->handles[0];
    struct drm_virtgpu_3d_transfer_from_host transfer = {
        .bo_handle = handle,
        .box = {.w = frame->width, .h = frame->height, .d = 1},
    };
    struct drm_virtgpu_3d_wait wait = {.handle = handle};
    struct drm_virtgpu_map map = {.handle = handle};
    CHECK(drmIoctl(drm, DRM_IOCTL_VIRTGPU_TRANSFER_FROM_HOST, &transfer) == 0);
    CHECK(drmIoctl(drm, DRM_IOCTL_VIRTGPU_WAIT, &wait) == 0);
    CHECK(drmIoctl(drm, DRM_IOCTL_VIRTGPU_MAP, &map) == 0);
    offset = map.offset;
#else
    CHECK(drmModeMapDumbBuffer(drm, frame->handles[0], &offset) == 0);
#endif
    size_t bytes = frame->pitches[0] * frame->height;
    void *image = mmap(NULL, bytes, PROT_READ, MAP_SHARED, drm, offset);
    CHECK(image != MAP_FAILED);
    CHECK(left + 64 <= frame->width && top + 64 <= frame->height);
    for (unsigned y = top; y < top + 64; y++) {
        const uint32_t *row = (const uint32_t *)((const char *)image + y * frame->pitches[0]);
        for (unsigned x = left; x < left + 64; x++) {
            uint32_t color = expected[(y - top) * 64 + x - left];
            if ((row[x] & 0xffffff) != color) {
                const uint32_t *opposite = (const uint32_t *)((const char *)image +
                    (frame->height - 1 - y) * frame->pitches[0]);
                fprintf(stderr, "KMS mismatch at (%u,%u): expected %06x, got %06x, mirrored Y %06x, X %06x, XY %06x\n",
                    x, y, color, row[x] & 0xffffff, opposite[x] & 0xffffff,
                    row[frame->width - 1 - x] & 0xffffff, opposite[frame->width - 1 - x] & 0xffffff);
                failed("KMS scanout pixel", __LINE__);
            }
        }
    }
    CHECK(munmap(image, bytes) == 0);
    CHECK(drmCloseBufferHandle(drm, frame->handles[0]) == 0);
    drmModeFreeFB2(frame);
}

#ifdef TEST_DIRECT
static void test_corner_clicks(struct wl_display *client, struct wl_surface *surface,
                               struct wl_pointer *pointer, int mouse, int drm, uint32_t crtc) {
    // Give each physical corner a distinct target and the cursor a unique 5x5 marker.
    const uint32_t colors[] = {0xd12b19, 0x11a85e, 0x266bdb, 0xfac43a};
    const uint32_t ink = 0xf034dc;
    unsigned w = mode_width, h = mode_height;
    CHECK(w >= 128 && h >= 128 && w <= 8192 && h <= 8192);
    int fd = memfd_create("corner-targets", MFD_CLOEXEC);
    int bytes = (w * h + 25) * 4;
    CHECK(fd >= 0 && ftruncate(fd, bytes) == 0);
    uint32_t *data = mmap(NULL, bytes, PROT_WRITE | PROT_READ, MAP_SHARED, fd, 0);
    CHECK(data != MAP_FAILED);
    for (unsigned i = 0; i < 4; i++) {
        unsigned left = i & 1 ? w - 64 : 0, top = i & 2 ? h - 64 : 0;
        for (unsigned y = 0; y < 64; y++)
            for (unsigned x = 0; x < 64; x++)
                data[(top + y) * w + left + x] = colors[i];
    }
    for (unsigned i = 0; i < 25; i++) data[w * h + i] = 0xff000000 | ink;
    CHECK(munmap(data, bytes) == 0);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, bytes);
    struct wl_buffer *targets = wl_shm_pool_create_buffer(pool, 0, w, h, w * 4, WL_SHM_FORMAT_XRGB8888);
    struct wl_buffer *marker = wl_shm_pool_create_buffer(pool, w * h * 4, 5, 5, 20, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    close(fd);
    struct wl_surface *cursor = wl_compositor_create_surface(compositor);
    CHECK(pointer_serial && cursor && marker && targets);
    wl_pointer_set_cursor(pointer, pointer_serial, cursor, 2, 2);
    wl_surface_attach(cursor, marker, 0, 0);
    wl_surface_damage(cursor, 0, 0, 5, 5);
    wl_surface_commit(cursor);
    wl_surface_attach(surface, targets, 0, 0);
    wl_surface_damage(surface, 0, 0, w, h);
    wl_surface_commit(surface);
    CHECK(wl_display_roundtrip(client) >= 0);
    for (unsigned i = 0; i < 4; i++) {
        int sx = i & 1 ? 1 : -1, sy = i & 2 ? 1 : -1;
        int left = i & 1 ? (int)w - 64 : 0, top = i & 2 ? (int)h - 64 : 0;
        // Clip at the display edge, then move inside the target before clicking.
        unsigned motions = absolute_motions;
        send_input(mouse, EV_REL, REL_X, sx * 5000);
        send_input(mouse, EV_REL, REL_Y, sy * 5000);
        send_input(mouse, EV_SYN, SYN_REPORT, 0);
        await_event(client, &absolute_motions, motions, "missing corner motion");
        unsigned before = released;
        unsigned previous = next_flip(drm, crtc, 0);
        send_input(mouse, EV_REL, REL_X, -sx * 12);
        send_input(mouse, EV_REL, REL_Y, -sy * 10);
        send_input(mouse, EV_KEY, BTN_LEFT, 1);
        send_input(mouse, EV_SYN, SYN_REPORT, 0);
        send_input(mouse, EV_KEY, BTN_LEFT, 0);
        send_input(mouse, EV_SYN, SYN_REPORT, 0);
        await_event(client, &released, before, "missing corner click");
        CHECK(released == before + 1 && pressed == released);
        int x = wl_fixed_to_int(pointer_x) - left, y = wl_fixed_to_int(pointer_y) - top;
        CHECK(x >= 2 && x < 62 && y >= 2 && y < 62);
        uint32_t expected[64 * 64];
        for (int j = 0; j < 64 * 64; j++) expected[j] = colors[i];
        for (int dy = -2; dy <= 2; dy++)
            for (int dx = -2; dx <= 2; dx++)
                expected[(y + dy) * 64 + x + dx] = ink;
        verify_pixels(drm, next_flip(drm, crtc, previous), expected, left, top);
    }
    wl_pointer_set_cursor(pointer, pointer_serial, NULL, 0, 0);
    wl_surface_destroy(cursor);
    wl_buffer_destroy(marker);
    wl_buffer_destroy(targets);
    fprintf(stderr, "Virtual KMS four-corner click and cursor alignment PASS\n");
}
#endif

static void test(void) {
#ifdef TEST_VIRGL
    int dma=open("/virtio_dma_buf.ko",O_RDONLY|O_CLOEXEC);
    CHECK(dma>=0 && syscall(SYS_finit_module,dma,"",0)==0);
    close(dma);
    int module=open("/virtio_gpu.ko",O_RDONLY|O_CLOEXEC);
#else
    int module = open("/vkms.ko", O_RDONLY | O_CLOEXEC);
#endif
    CHECK(module >= 0 && syscall(SYS_finit_module, module, "", 0) == 0);
    close(module);
    for(int i=0;i<500 && access("/dev/dri/card0",F_OK);i++)usleep(20000);
    int drm = open("/dev/dri/card0", O_RDWR | O_CLOEXEC);
    CHECK(drm >= 0);
    drmVersionPtr version = drmGetVersion(drm);
#ifdef TEST_VIRGL
    CHECK(version && !strcmp(version->name, "virtio_gpu"));
    // Virgl advertises the host llvmpipe name. Test the guest DMA-BUF path explicitly.
    setenv("PICKLEDE_RENDERER","gles",1);
    CHECK(mkdir("/dev/shm",01777)==0 || errno==EEXIST);
#else
    CHECK(version && !strcmp(version->name, "vkms"));
#endif
    drmModeResPtr res = drmModeGetResources(drm);
    CHECK(res && res->count_crtcs == 1 && res->count_connectors == 1);
    uint32_t ids[] = {res->connectors[0], res->crtcs[0]};
    drmModeConnectorPtr conn = drmModeGetConnector(drm, ids[0]);
    CHECK(conn && conn->connection == DRM_MODE_CONNECTED);
#ifdef TEST_DIRECT
    CHECK(drmDropMaster(drm)==0);
    int lease=drm;
    for (int i=0; i<conn->count_modes; i++) {
        if (conn->modes[i].type & DRM_MODE_TYPE_PREFERRED) {
            mode_width=conn->modes[i].hdisplay;
            mode_height=conn->modes[i].vdisplay;
            break;
        }
    }
    CHECK(mode_width>0 && mode_height>0);
    fprintf(stderr,"Expected native mode %dx%d\n",mode_width,mode_height);
#else
    uint32_t lessee;
    int lease = drmModeCreateLease(drm, ids, 2, O_CLOEXEC, &lessee);
    CHECK(lease >= 0 && fcntl(lease, F_SETFL, O_NONBLOCK) == 0);
    fprintf(stderr, "Virtual KMS lease %u established\n", lessee);
#endif
    int kbd, mouse;
    int keyboard_fd = device(0, &kbd), pointer_fd = device(1, &mouse);
    CHECK(keyboard_fd >= 0 && pointer_fd >= 0);
    setenv("XDG_RUNTIME_DIR", "/run", 1);
    setenv("XDG_CONFIG_HOME", "/run", 1);
#ifdef TEST_DIRECT
    launch_seat(keyboard_fd,pointer_fd);
#endif
#ifdef TEST_LOGIN
    // Reproduce a crashed login without using any host sockets or display devices.
    struct sockaddr_un stale = {.sun_family = AF_UNIX, .sun_path = "/run/picklede-0.ctl"};
    int abandoned = socket(AF_UNIX, SOCK_STREAM, 0);
    CHECK(abandoned >= 0);
    CHECK(bind(abandoned, (struct sockaddr *)&stale, sizeof stale) == 0);
    CHECK(close(abandoned) == 0);
#endif
    pid_t pid = fork();
    CHECK(pid >= 0);
    if (!pid) {
#ifdef TEST_LOGIN
        setenv("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/no-session-bus", 1);
        setenv("SWAYSOCK", "/run/missing-sway", 1);
        setenv("PICKLEDE_SESSION", "1", 1);
        setenv("WAYLAND_DISPLAY", "picklede-0", 1);
        setenv("DISPLAY", ":41", 1);
        execl("/opt/PickleDE/bin/picklede-session", "picklede-session", "--login", (char *)NULL);
#elif defined(TEST_DIRECT)
        execl("/picklede", "picklede", "--serve", "--direct", (char *)NULL);
#else
        char keyboard[16], pointer[16];
        snprintf(keyboard,sizeof keyboard,"%d",keyboard_fd);
        snprintf(pointer,sizeof pointer,"%d",pointer_fd);
        CHECK(dup2(lease, STDIN_FILENO) == 0);
        execl("/picklede", "picklede", "--serve", "--drm-lease-stdin",
              "--keyboard-fd", keyboard, "--pointer-fd", pointer, (char *)NULL);
#endif
        _exit(127);
    }
    for (int i=0; i<1000 && access("/run/picklede-0", F_OK); i++) {
        CHECK(waitpid(pid, NULL, WNOHANG) == 0);
        usleep(40000);
    }
    struct wl_display *client = wl_display_connect("picklede-0");
    CHECK(client);
#ifndef TEST_DIRECT
    // The original descriptors came through exec without close-on-exec.
    check_input_flags(pid, keyboard_fd);
    check_input_flags(pid, pointer_fd);
    fprintf(stderr, "Virtual evdev descriptors marked close-on-exec\n");
#endif
    struct wl_registry *globals = wl_display_get_registry(client);
    wl_registry_add_listener(globals, &registry_listener, NULL);
    CHECK(wl_display_roundtrip(client) >= 0 && compositor && seat && shm && shell);
    wl_keyboard_add_listener(wl_seat_get_keyboard(seat), &keyboard_listener, NULL);
    struct wl_pointer *pointer = wl_seat_get_pointer(seat);
    CHECK(pointer && wl_pointer_add_listener(pointer, &pointer_listener, NULL) == 0);
    struct wl_surface *surface = wl_compositor_create_surface(compositor);
    struct xdg_surface *xdg = xdg_wm_base_get_xdg_surface(shell, surface);
    xdg_surface_add_listener(xdg, &xdg_listener, NULL);
    xdg_surface_get_toplevel(xdg);
    wl_surface_commit(surface);
    CHECK(wl_display_roundtrip(client) >= 0 && configured);
#ifdef TEST_DIRECT
    unsigned first=next_flip(lease,ids[1],0);
#else
    unsigned first = framebuffer(lease, ids[1]);
#endif
    int pixels = memfd_create("guest-window", MFD_CLOEXEC);
    uint32_t expected[64*64] = {0};
    const int size = sizeof expected;
    CHECK(pixels >= 0 && ftruncate(pixels, 7*size) == 0);
    // Distinct corners detect either reflection and a half-turn on the first full frame.
    expected[0] = 0xd12b19;
    expected[63] = 0x11a85e;
    expected[63 * 64] = 0x266bdb;
    expected[64 * 64 - 1] = 0xfac43a;
    CHECK(pwrite(pixels, expected, size, 0) == size);
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, pixels, 7*size);
    struct wl_buffer *buffer = wl_shm_pool_create_buffer(pool,0,64,64,256,WL_SHM_FORMAT_XRGB8888);
    wl_surface_attach(surface, buffer, 0, 0);
    wl_surface_damage(surface, 0, 0, 64, 64);
    wl_surface_commit(surface);
    CHECK(wl_display_roundtrip(client) >= 0);
#ifdef TEST_DIRECT
    unsigned second=next_flip(lease,ids[1],first);
#else
    unsigned second = framebuffer(lease, ids[1]);
#endif
    CHECK(first != second);
    fprintf(stderr, "Virtual KMS page flip %u -> %u\n", first, second);
    verify_pixels(drm, second, expected, 0, 0);
    fprintf(stderr, "Virtual KMS four-corner orientation PASS\n");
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
#ifdef TEST_DIRECT
        unsigned current=next_flip(lease,ids[1],i%2?second:first);
#else
        unsigned current = framebuffer(lease, ids[1]);
#endif
        CHECK(current == (i % 2 ? first : second));
        verify_pixels(drm, current, expected, 0, 0);
    }
    fprintf(stderr, "Virtual KMS retained four single and two paired updates across both buffers\n");
#ifdef TEST_DIRECT
    // Direct mode centres the cursor on the native monitor.
    send_input(mouse, EV_REL, REL_X, -5000);
    send_input(mouse, EV_REL, REL_Y, -5000);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    usleep(100000);
    CHECK(wl_display_roundtrip(client) >= 0);
#endif
    send_input(mouse, EV_REL, REL_X, 12);
    send_input(mouse, EV_REL, REL_Y, 7);
    send_input(mouse, EV_KEY, BTN_LEFT, 1);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    send_input(mouse, EV_KEY, BTN_LEFT, 0);
    send_input(mouse, EV_SYN, SYN_REPORT, 0);
    for (int i=0; i<100 && !(entered && pressed && released && moved); i++) {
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
#ifdef TEST_DIRECT
    test_pointer_lock(client, surface, pointer, mouse);
    test_corner_clicks(client, surface, pointer, mouse, drm, ids[1]);
#endif
#ifdef TEST_VIRGL
    char display[16];
    snprintf(display,sizeof display,":%d",1000+(pid%20000));
    pid_t gl=fork();
    CHECK(gl>=0);
    if(!gl){
        execl("/dri3","dri3",display,(char *)NULL);
        _exit(127);
    }
    int code;
    CHECK(waitpid(gl,&code,0)==gl && WIFEXITED(code) && WEXITSTATUS(code)==0);
#endif
#ifdef TEST_LOGIN
    pid_t logout = fork();
    CHECK(logout >= 0);
    if (!logout) {
        setenv("WAYLAND_DISPLAY", "picklede-0", 1);
        execl("/picklede", "picklede", "--ctl", "logout", (char *)NULL);
        _exit(127);
    }
    int logout_status;
    CHECK(waitpid(logout, &logout_status, 0) == logout);
    CHECK(WIFEXITED(logout_status) && WEXITSTATUS(logout_status) == 0);
    fprintf(stderr, "PickleDE session login and confirmed logout PASS\n");
#else
    CHECK(kill(pid,SIGTERM)==0);
#endif
    int status;
    CHECK(waitpid(pid,&status,0)==pid && WIFEXITED(status) && WEXITSTATUS(status)==0);
    drmModeCrtcPtr after = drmModeGetCrtc(lease, ids[1]);
    CHECK(after && !after->mode_valid && !after->buffer_id);
    CHECK(access("/run/picklede-0", F_OK) != 0);
}

int main(void) {
    // Never run the device fixture as a regular host process.
    if (getpid() != 1 || !getenv("PICKLEDE_TEST_GUEST") || (access("/vkms.ko", R_OK) && access("/virtio_gpu.ko", R_OK)))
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
