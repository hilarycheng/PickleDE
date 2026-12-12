use std::{
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    time::{Duration, Instant},
};

use smithay::reexports::{
    drm::{
        self,
        buffer::{Buffer, DrmFourcc},
        control::{
            self, Device, Event, Mode, ModeFlags, PageFlipFlags, connector, crtc,
            dumbbuffer::DumbBuffer, framebuffer,
        },
    },
    rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        fs::{OFlags, fcntl_getfl},
    },
};

use crate::{damage::Damage, output_size};
use smithay::utils::{Physical, Rectangle};

struct Card(OwnedFd);

impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl drm::Device for Card {}
impl Device for Card {}

pub(super) struct NativeOutput {
    output: DrmOutput,
    presenter: Presenter,
}

impl NativeOutput {
    pub(super) fn from_stdin() -> io::Result<Self> {
        // The caller supplies an exclusive, trusted lease; get_lease cannot prove its origin.
        let card = Card(io::stdin().as_fd().try_clone_to_owned()?);
        let lease = control::get_lease(&card)?;
        if lease.connectors.len() != 1 || lease.crtcs.len() != 1 {
            return Err(io::Error::other(
                "native output requires one leased connector and CRTC",
            ));
        }
        let connector = lease.connectors[0];
        let crtc = lease.crtcs[0];
        let info = card.get_connector(connector, false)?;
        if info.state() != connector::State::Connected {
            return Err(io::Error::other("leased connector is not connected"));
        }
        let current = card.get_crtc(crtc)?;
        if current.mode().is_some() || current.framebuffer().is_some() {
            return Err(io::Error::other("refusing an active CRTC"));
        }
        if let Some(encoder) = info.current_encoder()
            && card.get_encoder(encoder)?.crtc().is_some()
        {
            return Err(io::Error::other("refusing an active connector"));
        }
        let resources = card.resource_handles()?;
        let mut compatible = false;
        for encoder in info.encoders() {
            let encoder = card.get_encoder(*encoder)?;
            if encoder.crtc().is_none()
                && resources
                    .filter_crtcs(encoder.possible_crtcs())
                    .contains(&crtc)
            {
                compatible = true;
                break;
            }
        }
        if !compatible {
            return Err(io::Error::other("no idle encoder supports the leased CRTC"));
        }
        let mode = info
            .modes()
            .iter()
            .copied()
            .find(|mode| {
                let sync_flags =
                    ModeFlags::PHSYNC | ModeFlags::NHSYNC | ModeFlags::PVSYNC | ModeFlags::NVSYNC;
                let (width, height) = output_size();
                mode.size() == (width as u16, height as u16)
                    && mode.vrefresh() == 60
                    && mode.vscan() <= 1
                    && (mode.flags() - sync_flags).is_empty()
                    && mode.clock() != 0
                    && u64::from(mode.clock()) * 1_000
                        == u64::from(mode.hsync().2) * u64::from(mode.vsync().2) * 60
            })
            .ok_or_else(|| {
                io::Error::other(
                    "leased connector lacks the configured progressive mode at exactly 60 Hz",
                )
            })?;

        if !fcntl_getfl(&card)?.contains(OFlags::NONBLOCK) {
            return Err(io::Error::other(
                "native output requires a nonblocking lease descriptor",
            ));
        }
        let mut output = DrmOutput {
            card,
            connector,
            crtc,
            mode,
            buffers: Vec::with_capacity(2),
            activated: false,
        };
        let (width, height) = output_size();
        for _ in 0..2 {
            let buffer = output.card.create_dumb_buffer(
                (width as u32, height as u32),
                DrmFourcc::Xrgb8888,
                32,
            )?;
            let framebuffer = match output.card.add_framebuffer(&buffer, 24, 32) {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    if let Err(cleanup) = output.card.destroy_dumb_buffer(buffer) {
                        eprintln!("Failed to release native buffer: {cleanup}");
                    }
                    return Err(error);
                }
            };
            output.buffers.push(ScanoutBuffer {
                buffer,
                framebuffer,
                stale: Damage::full((width, height)),
            });
        }
        Ok(Self {
            output,
            presenter: Presenter::default(),
        })
    }

    pub(super) fn present(
        &mut self,
        pixels: &[u8],
        changed: &[Rectangle<i32, Physical>],
    ) -> io::Result<()> {
        // The front buffer cannot be written until the next flip completes.
        // Remember everything each buffer missed since its last successful upload.
        for slot in &mut self.output.buffers {
            for &region in changed {
                slot.stale.add(region);
            }
        }
        self.presenter.present(&mut self.output, pixels)
    }
}

struct ScanoutBuffer {
    buffer: DumbBuffer,
    framebuffer: framebuffer::Handle,
    stale: Damage,
}

struct DrmOutput {
    card: Card,
    connector: connector::Handle,
    crtc: crtc::Handle,
    mode: Mode,
    buffers: Vec<ScanoutBuffer>,
    activated: bool,
}

trait Scanout {
    fn upload(&mut self, index: usize, pixels: &[u8]) -> io::Result<()>;
    fn activate(&mut self, index: usize) -> io::Result<()>;
    fn queue_flip(&mut self, index: usize) -> io::Result<()>;
    fn wait_for_flip(&mut self) -> io::Result<()>;
}

#[derive(Default)]
struct Presenter {
    front: Option<usize>,
    uncertain: bool,
}

impl Presenter {
    fn present(&mut self, output: &mut impl Scanout, pixels: &[u8]) -> io::Result<()> {
        if self.uncertain {
            return Err(io::Error::other(
                "native presentation failed; buffer ownership is unknown",
            ));
        }
        let next = self.front.map_or(0, |front| 1 - front);
        output.upload(next, pixels)?;
        // Fail closed after submission errors: either buffer could be in scanout.
        self.uncertain = true;
        if self.front.is_none() {
            output.activate(next)?;
        } else {
            output.queue_flip(next)?;
            output.wait_for_flip()?;
        }
        self.front = Some(next);
        self.uncertain = false;
        Ok(())
    }
}

impl Scanout for DrmOutput {
    fn upload(&mut self, index: usize, pixels: &[u8]) -> io::Result<()> {
        let slot = &mut self.buffers[index];
        if slot.stale.as_slice().is_empty() {
            return Ok(());
        }
        let buffer = &mut slot.buffer;
        let pitch = buffer.pitch() as usize;
        let mut mapping = self.card.map_dumb_buffer(buffer)?;
        let (width, height) = output_size();
        for &dirty in slot.stale.as_slice() {
            copy_rows(
                pixels,
                width as usize,
                height as usize,
                pitch,
                &mut mapping,
                dirty,
            )?;
        }
        slot.stale = Damage::default();
        Ok(())
    }

    fn activate(&mut self, index: usize) -> io::Result<()> {
        self.card.set_crtc(
            self.crtc,
            Some(self.buffers[index].framebuffer),
            (0, 0),
            &[self.connector],
            Some(self.mode),
        )?;
        self.activated = true;
        Ok(())
    }

    fn queue_flip(&mut self, index: usize) -> io::Result<()> {
        self.card.page_flip(
            self.crtc,
            self.buffers[index].framebuffer,
            PageFlipFlags::EVENT,
            None,
        )
    }

    fn wait_for_flip(&mut self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "native page flip timed out",
                ));
            }
            let timeout = Timespec::try_from(deadline.saturating_duration_since(Instant::now()))
                .map_err(io::Error::other)?;
            let mut fds = [PollFd::new(&self.card, PollFlags::IN)];
            match poll(&mut fds, Some(&timeout)) {
                Err(error) if error == smithay::reexports::rustix::io::Errno::INTR => continue,
                Err(error) => return Err(error.into()),
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "native page flip timed out",
                    ));
                }
                Ok(_) => {}
            }
            if fds[0]
                .revents()
                .intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL)
            {
                return Err(io::Error::other("native DRM event source disconnected"));
            }
            let events = match self.card.receive_events() {
                Ok(events) => events,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let mut received = false;
            for event in events {
                received = true;
                if matches!(event, Event::PageFlip(event) if event.crtc == self.crtc) {
                    return Ok(());
                }
            }
            if !received {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "native DRM event stream ended",
                ));
            }
        }
    }
}

impl Drop for DrmOutput {
    fn drop(&mut self) {
        if self.activated
            && let Err(error) = self.card.set_crtc(self.crtc, None, (0, 0), &[], None)
        {
            eprintln!("Failed to disable native output: {error}");
        }
        for buffer in self.buffers.drain(..) {
            if let Err(error) = self.card.destroy_framebuffer(buffer.framebuffer) {
                eprintln!("Failed to release native framebuffer: {error}");
            }
            if let Err(error) = self.card.destroy_dumb_buffer(buffer.buffer) {
                eprintln!("Failed to release native buffer: {error}");
            }
        }
    }
}

fn copy_rows(
    pixels: &[u8],
    width: usize,
    height: usize,
    pitch: usize,
    target: &mut [u8],
    dirty: Rectangle<i32, Physical>,
) -> io::Result<()> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid native framebuffer dimensions or pitch",
        )
    };
    let row = width.checked_mul(4).ok_or_else(invalid)?;
    let packed = row.checked_mul(height).ok_or_else(invalid)?;
    let mapped = pitch.checked_mul(height).ok_or_else(invalid)?;
    if width == 0 || height == 0 || row > pitch || pixels.len() != packed || target.len() < mapped {
        return Err(invalid());
    }
    let screen = Rectangle::from_size(
        (
            i32::try_from(width).map_err(|_| invalid())?,
            i32::try_from(height).map_err(|_| invalid())?,
        )
            .into(),
    );
    let area = dirty.intersection(screen).ok_or_else(invalid)?;
    let start = area.loc.y as usize;
    let end = start + area.size.h as usize;
    let left = area.loc.x as usize * 4;
    let right = left + area.size.w as usize * 4;
    if pitch == row && right - left == row {
        target[start * row..end * row].copy_from_slice(&pixels[start * row..end * row]);
        return Ok(());
    }
    for y in start..end {
        target[y * pitch + left..y * pitch + right]
            .copy_from_slice(&pixels[y * row + left..y * row + right]);
        // The initial upload covers the entire screen. Only clear row padding.
        if pitch != row && area == screen {
            target[y * pitch + row..(y + 1) * pitch].fill(0);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call {
        Upload(usize),
        Activate(usize),
        Flip(usize),
        Wait,
    }

    #[derive(Default)]
    struct MockScanout {
        calls: Vec<Call>,
        fail: Option<Call>,
    }

    impl MockScanout {
        fn call(&mut self, call: Call) -> io::Result<()> {
            self.calls.push(call);
            if self.fail == Some(call) {
                Err(io::Error::other("simulated scanout failure"))
            } else {
                Ok(())
            }
        }
    }

    impl Scanout for MockScanout {
        fn upload(&mut self, index: usize, _: &[u8]) -> io::Result<()> {
            self.call(Call::Upload(index))
        }
        fn activate(&mut self, index: usize) -> io::Result<()> {
            self.call(Call::Activate(index))
        }
        fn queue_flip(&mut self, index: usize) -> io::Result<()> {
            self.call(Call::Flip(index))
        }
        fn wait_for_flip(&mut self) -> io::Result<()> {
            self.call(Call::Wait)
        }
    }

    #[test]
    fn separated_updates_leave_intervening_scanout_pixels_and_padding_intact() {
        let size = (8, 8);
        let pixels = [0xee; 256];
        for pitch in [32, 40] {
            let mut target = vec![0x11; pitch * 8];
            let mut stale = Damage::default();
            for origin in [(0, 1), (7, 6), (0, 1)] {
                stale.add(Rectangle::new(origin.into(), (1, 1).into()));
            }
            for &area in stale.as_slice() {
                copy_rows(&pixels, size.0, size.1, pitch, &mut target, area).unwrap();
            }
            let mut expected = vec![0x11; pitch * 8];
            expected[pitch..pitch + 4].fill(0xee);
            expected[6 * pitch + 28..6 * pitch + 32].fill(0xee);
            assert_eq!(target, expected);
        }
    }

    #[test]
    fn presentation_alternates_only_after_completion() {
        let mut presenter = Presenter::default();
        let mut output = MockScanout::default();
        for _ in 0..3 {
            presenter.present(&mut output, &[]).unwrap();
        }
        assert_eq!(
            output.calls,
            [
                Call::Upload(0),
                Call::Activate(0),
                Call::Upload(1),
                Call::Flip(1),
                Call::Wait,
                Call::Upload(0),
                Call::Flip(0),
                Call::Wait,
            ]
        );
        assert_eq!(presenter.front, Some(0));
    }

    #[test]
    fn submission_failures_prevent_buffer_reuse() {
        for failure in [Call::Activate(0), Call::Flip(1), Call::Wait] {
            let mut presenter = Presenter::default();
            let mut output = MockScanout::default();
            if failure != Call::Activate(0) {
                presenter.present(&mut output, &[]).unwrap();
            }
            let previous = presenter.front;
            output.fail = Some(failure);
            assert!(presenter.present(&mut output, &[]).is_err());
            assert_eq!(presenter.front, previous);
            let calls = output.calls.clone();
            assert!(presenter.present(&mut output, &[]).is_err());
            assert_eq!(output.calls, calls);
        }
    }

    #[test]
    fn copy_respects_pitch_and_rejects_invalid_lengths_before_writing() {
        let pixels: Vec<u8> = (1..=16).collect();
        let mut target = [99; 24];
        let full = Rectangle::from_size((2, 2).into());
        copy_rows(&pixels, 2, 2, 12, &mut target, full).unwrap();
        assert_eq!(&target[..8], &pixels[..8]);
        assert_eq!(&target[8..12], &[0; 4]);
        assert_eq!(&target[12..20], &pixels[8..]);
        assert_eq!(&target[20..], &[0; 4]);
        for (width, height, pitch, length) in
            [(2, 2, 4, 24), (2, 2, 12, 23), (usize::MAX, 2, 12, 24)]
        {
            let mut invalid = vec![99; length];
            assert!(copy_rows(&pixels, width, height, pitch, &mut invalid, full).is_err());
            assert_eq!(invalid, vec![99; length]);
        }
    }

    #[test]
    fn partial_uploads_touch_only_clipped_pixels_and_keep_padding_intact() {
        let pixels: Vec<u8> = (1..=48).collect();
        for pitch in [16, 24] {
            let mut target = vec![99; pitch * 3];
            let dirty = Rectangle::new((2, 1).into(), (10, 20).into());
            copy_rows(&pixels, 4, 3, pitch, &mut target, dirty).unwrap();
            let mut expected = vec![99; pitch * 3];
            for y in 1..3 {
                expected[y * pitch + 8..y * pitch + 16]
                    .copy_from_slice(&pixels[y * 16 + 8..y * 16 + 16]);
            }
            assert_eq!(target, expected);
            let band = Rectangle::new((-3, -2).into(), (8, 3).into());
            copy_rows(&pixels, 4, 3, pitch, &mut target, band).unwrap();
            expected[..16].copy_from_slice(&pixels[..16]);
            assert_eq!(target, expected);
            let outside = Rectangle::new((4, 0).into(), (2, 1).into());
            assert!(copy_rows(&pixels, 4, 3, pitch, &mut target, outside).is_err());
            assert_eq!(target, expected);
        }
    }
}
