//! Versioned, fixed-width metadata shared by the compositor and the diagnostic reader.
pub const HELLO: &[u8] = b"PGT1\n";
pub const SIZE: usize = 16;

// Wire layout (little endian): monotonic microseconds, CRTC, sequence, operation, slot.
// Never put a client identifier, key, texture, title, path or pixel in this stream.
macro_rules! operations {
    ($($op:ident => $name:literal),+ $(,)?) => {
        #[repr(u8)]
        #[allow(dead_code)]
        pub enum Op { $($op),+ }
        #[allow(dead_code)]
        pub const NAMES: &[&str] = &[$($name),+];
    };
}

operations! {
    SurfaceCommit => "surface-commit",
    BufferDestroyed => "client-buffer-destroyed",
    ImportStart => "dmabuf-import-begin",
    Imported => "dmabuf-import-ok",
    ImportFailed => "dmabuf-import-failed",
    Pixman => "pixman-begin",
    Gles => "gles-begin",
    Rendered => "scene-finish",
    PixmanWait => "pixman-wait-done",
    SwapBegin => "egl-swap-begin",
    Swapped => "egl-swap-ok",
    HostSubmit => "host-shm-submit",
    HostRelease => "host-shm-release",
    ScanoutBegin => "scanout-compose-begin",
    ScanoutReady => "scanout-compose-ready",
    SetCrtc => "modeset-begin",
    ModeReady => "modeset-ok",
    PageFlip => "flip-begin",
    Queued => "flip-queued",
    Complete => "flip-complete",
    Reusable => "scanout-slot-reusable",
    Deferred => "scanout-deferred",
    Timeout => "flip-timeout",
    Invalidated => "scanout-invalidated",
    Recover => "renderer-recovery",
}
