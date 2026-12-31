"""Keep the inherited CPU even when a library resets its worker affinity."""
import ctypes as c
import errno
import os


def lock_cpu():
    allowed = os.sched_getaffinity(0)
    if len(allowed) != 1:
        raise RuntimeError(f"SP12: expected one logical CPU, got {allowed}")
    # Mesa's disk cache worker restores all online CPUs after taskset.
    # Only the disposable test process and its descendants inherit this filter.
    lib = c.CDLL("libseccomp.so.2")
    lib.seccomp_init.restype = c.c_void_p
    syscall = lib.seccomp_syscall_resolve_name(b"sched_setaffinity")
    allow = 0x7fff0000  # SCMP_ACT_ALLOW
    deny = 0x00050000 | errno.EPERM  # SCMP_ACT_ERRNO(EPERM)
    context = c.c_void_p(lib.seccomp_init(allow))
    if not context or syscall < 0:
        raise RuntimeError("SP12: cannot create affinity filter")
    try:
        if lib.seccomp_rule_add(context, deny, syscall, 0) or lib.seccomp_load(context):
            raise RuntimeError("SP12: cannot lock affinity")
    finally:
        lib.seccomp_release(context)
    return allowed
